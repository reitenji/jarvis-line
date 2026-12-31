#import <Foundation/Foundation.h>
#import <CoreAudio/CoreAudio.h>
#import <CoreAudio/AudioHardwareTapping.h>
#import <CoreAudio/CATapDescription.h>
#import <libproc.h>
#import <stdatomic.h>
#import <unistd.h>
#import "DuckingGain.h"

// Version the consent scope, not the app release. Never import it with voice profiles.
static CFStringRef const duckingKey = CFSTR("audioDuckingEnabledV1");

bool JLRememberedDucking(void) {
    if (![NSBundle.mainBundle.bundleIdentifier isEqualToString:@"dev.jarvisline.manager"]) return false;
    CFPropertyListRef value = CFPreferencesCopyValue(duckingKey, kCFPreferencesCurrentApplication,
                                                     kCFPreferencesCurrentUser, kCFPreferencesCurrentHost);
    bool enabled = value == kCFBooleanTrue;
    if (value) CFRelease(value);
    return enabled;
}

bool JLRememberDucking(bool enabled) {
    if (![NSBundle.mainBundle.bundleIdentifier isEqualToString:@"dev.jarvisline.manager"]) return false;
    CFPreferencesSetValue(duckingKey, enabled ? kCFBooleanTrue : kCFBooleanFalse,
                          kCFPreferencesCurrentApplication, kCFPreferencesCurrentUser, kCFPreferencesCurrentHost);
    return CFPreferencesSynchronize(kCFPreferencesCurrentApplication, kCFPreferencesCurrentUser,
                                    kCFPreferencesCurrentHost);
}

// Return codes shared with ducking.rs. The callback is polled on the control thread.
enum { Failed = 2, Done, NoSources, Unsupported, DifferentOutput, CleanupFailed };
typedef int (*Tick)(const void *, bool);

typedef struct {
    double rate;
    JLLevel level;
    _Atomic bool live, speaking, heard, invalid, closing;
    _Atomic unsigned buffers;
} Mixer;

static bool stereo(const AudioBufferList *list) {
    if (!list || !list->mNumberBuffers || list->mNumberBuffers > 2) return false;
    for (unsigned i = 0; i < list->mNumberBuffers; i++) {
        const AudioBuffer *b = &list->mBuffers[i];
        if (!b->mData || b->mNumberChannels != 2 / list->mNumberBuffers ||
            b->mDataByteSize != list->mBuffers[0].mDataByteSize ||
            !b->mDataByteSize || b->mDataByteSize % (sizeof(float)*b->mNumberChannels)) return false;
    }
    return true;
}

static OSStatus render(AudioDeviceID dev, const AudioTimeStamp *now,
                       const AudioBufferList *in, const AudioTimeStamp *at,
                       AudioBufferList *out, const AudioTimeStamp *when, void *ctx) {
    Mixer *m = ctx;
    if (m->closing) return noErr;
    if (!stereo(in) || !stereo(out)) { m->invalid = true; return noErr; }
    unsigned si = in->mBuffers[0].mNumberChannels, so = out->mBuffers[0].mNumberChannels;
    unsigned n = in->mBuffers[0].mDataByteSize / (sizeof(float) * si);
    if (n > 8192 || out->mBuffers[0].mDataByteSize != n * so * sizeof(float)) {
        m->invalid = true;
        return noErr;
    }
    const float *src[] = {in->mBuffers[0].mData, (float *)in->mBuffers[2-si].mData + si-1};
    float *dst[] = {out->mBuffers[0].mData, (float *)out->mBuffers[2-so].mData + so-1};
    bool live = m->live, speaking = m->speaking, signal = false;
    for (unsigned i = 0; i < n; i++) {
        float gain = live ? JLAdvance(&m->level, speaking, m->rate) : 0;
        for (int c = 0; c < 2; c++) {
            float x = src[c][i*si];
            if (!isfinite(x)) { m->invalid = true; x = 0; }
            signal |= fabsf(x) > 0.0001f;
            dst[c][i*so] = fmaxf(-1, fminf(1, x * gain));
        }
    }
    if (signal) m->heard = true;
    m->buffers++;
    return noErr;
}

static bool readValue(AudioObjectID obj, UInt32 key, void *dst, UInt32 size) {
    AudioObjectPropertyAddress a = {key, kAudioObjectPropertyScopeGlobal, 0};
    UInt32 bytes = size;
    return !AudioObjectGetPropertyData(obj, &a, 0, NULL, &bytes, dst) && bytes == size;
}

static bool jarvis(const char *name) {
    return !strcmp(name, "jarvis-play") || !strcmp(name, "jarvis-line") ||
           !strcmp(name, "JarvisLine");
}

// afplay, say and custom players can belong to the speech worker.
static bool otherApp(pid_t pid) {
    for (int i = 0; i < 16 && pid > 1; i++) {
        struct proc_bsdinfo info = {0};
        if (pid == getpid() ||
            proc_pidinfo(pid, PROC_PIDTBSDINFO, 0, &info, sizeof(info)) != sizeof(info) ||
            info.pbi_uid != getuid() || jarvis(info.pbi_name) || jarvis(info.pbi_comm)) return false;
        pid = info.pbi_ppid;
    }
    return pid == 1;
}

static NSArray<NSNumber *> *sources(void) {
    AudioObjectPropertyAddress a = {kAudioHardwarePropertyProcessObjectList, kAudioObjectPropertyScopeGlobal, 0};
    AudioObjectID ids[1024];
    UInt32 size = sizeof(ids);
    if (AudioObjectGetPropertyData(kAudioObjectSystemObject, &a, 0, NULL, &size, ids) ||
        size > sizeof(ids) || size % sizeof(*ids)) return nil;
    NSMutableArray *apps = [NSMutableArray array];
    for (unsigned i = 0; i < size / sizeof(*ids); i++) {
        pid_t pid;
        if (readValue(ids[i], kAudioProcessPropertyPID, &pid, sizeof(pid)) && otherApp(pid))
            [apps addObject:@(ids[i])];
    }
    return apps;
}

static AudioObjectID defaultOutput(void) {
    AudioObjectID d = 0;
    return readValue(kAudioObjectSystemObject, kAudioHardwarePropertyDefaultOutputDevice, &d, sizeof(d)) ? d : 0;
}

static bool stream(AudioObjectID device, UInt32 scope, double rate) {
    AudioObjectPropertyAddress a = {kAudioDevicePropertyStreams, scope, 0};
    AudioStreamID id;
    UInt32 size = sizeof(id);
    AudioStreamBasicDescription f;
    return !AudioObjectGetPropertyData(device, &a, 0, NULL, &size, &id) && size == sizeof(id) &&
           readValue(id, kAudioStreamPropertyVirtualFormat, &f, sizeof(f)) &&
           f.mFormatID == kAudioFormatLinearPCM && (f.mFormatFlags & kAudioFormatFlagIsFloat) &&
           f.mSampleRate == rate && f.mBitsPerChannel == 32 && f.mChannelsPerFrame == 2;
}

static bool sameOutput(AudioObjectID d, double rate) {
    AudioObjectPropertyAddress a = {kAudioDevicePropertyStreams, kAudioDevicePropertyScopeInput, 0};
    UInt32 size;
    Float64 current;
    return d && d == defaultOutput() &&
           readValue(d, kAudioDevicePropertyNominalSampleRate, &current, sizeof(current)) && current == rate &&
           !AudioObjectGetPropertyDataSize(d, &a, 0, NULL, &size) && !size;
}

API_AVAILABLE(macos(14.2))
static uint8_t run(NSString *output, const void *ctx, Tick tick, bool *clean) {
    AudioObjectID d = defaultOutput(), tap = 0, aggregate = 0;
    AudioDeviceIOProcID proc = NULL;
    bool started = false;
    Float64 rate;
    CFStringRef uid = NULL;
    if (!d || !readValue(d, kAudioDevicePropertyNominalSampleRate, &rate, sizeof(rate)) ||
        !(rate >= 22050 && rate <= 192000) || !sameOutput(d, rate) ||
        !stream(d, kAudioDevicePropertyScopeOutput, rate) ||
        !readValue(d, kAudioDevicePropertyDeviceUID, &uid, sizeof(uid)) || !uid) return Unsupported;
    NSString *device = CFBridgingRelease(uid);
    if (output.length && ![device isEqualToString:output]) return DifferentOutput;
    NSArray *apps = sources();
    if (!apps) return Failed;
    if (!apps.count) return NoSources;
    CATapDescription *desc = [[CATapDescription alloc] initWithProcesses:apps andDeviceUID:device withStream:0];
    desc.name = @"Jarvis Line Ducking";
    desc.privateTap = YES;
    if (@available(macOS 26.0, *)) desc.processRestoreEnabled = NO;
    desc.muteBehavior = CATapUnmuted;
    if (!desc || desc.exclusive || !desc.processes.count || tick(ctx, false) < 0) return Failed;
    Mixer *m = calloc(1, sizeof(*m));
    if (!m) return Failed;
    m->rate = rate;
    @try {
        if (AudioHardwareCreateProcessTap(desc, &tap)) return Failed;
        NSDictionary *options = @{
            @kAudioAggregateDeviceNameKey: @"Jarvis Line Ducking",
            @kAudioAggregateDeviceUIDKey: NSUUID.UUID.UUIDString,
            @kAudioAggregateDeviceIsPrivateKey: @YES,
            @kAudioAggregateDeviceIsStackedKey: @NO,
            @kAudioAggregateDeviceMainSubDeviceKey: device,
            @kAudioAggregateDeviceSubDeviceListKey: @[@{@kAudioSubDeviceUIDKey: device}],
            @kAudioAggregateDeviceTapAutoStartKey: @NO,
            @kAudioAggregateDeviceTapListKey: @[@{@kAudioSubTapUIDKey: desc.UUID.UUIDString,
                                                 @kAudioSubTapDriftCompensationKey: @NO}]
        };
        if (AudioHardwareCreateAggregateDevice((__bridge CFDictionaryRef)options, &aggregate)) return Failed;
        usleep(180000);
        if (!sameOutput(d, rate) || !stream(aggregate, kAudioDevicePropertyScopeInput, rate) ||
            !stream(aggregate, kAudioDevicePropertyScopeOutput, rate)) return Unsupported;
        if (tick(ctx, false) < 0) return Done;
        if (AudioDeviceCreateIOProcID(aggregate, render, m, &proc) ||
            tick(ctx, false) < 0 || AudioDeviceStart(aggregate, proc)) return Failed;
        started = true;
        unsigned previous = 0;
        for (unsigned i = 0; ; i++) @autoreleasepool {
            int speech = tick(ctx, m->live);
            if (speech < 0) return Done;
            if (m->invalid || d != defaultOutput()) return Failed;
            m->speaking = speech > 0;
            // Probe without muting first. Silence is not proof of permission.
            bool engage = !m->live && m->heard;
            if (engage || i % 10 == 0) {
                if (!sameOutput(d, rate)) return Failed;
                if (i % 10 == 0) {
                    if (m->live && previous == m->buffers) return Failed;
                    previous = m->buffers;
                }
                NSArray *next = sources();
                if (!next) return Failed;
                if (!next.count) return NoSources;
                if (engage || ![apps isEqualToArray:next]) {
                    desc.processes = next;
                    desc.muteBehavior = (engage || m->live) ? CATapMutedWhenTapped : CATapUnmuted;
                    AudioObjectPropertyAddress a = {kAudioTapPropertyDescription, kAudioObjectPropertyScopeGlobal, 0};
                    if (tick(ctx, m->live) < 0) return Done;
                    if (AudioObjectSetPropertyData(tap, &a, 0, NULL, sizeof(desc), &desc)) return Failed;
                    apps = next;
                    if (engage) m->live = true;
                }
            }
            usleep(40000);
        }
    } @finally {
        m->closing = true;
        *clean = false;
        if (started) AudioDeviceStop(aggregate, proc);
        bool detached = !proc || !AudioDeviceDestroyIOProcID(aggregate, proc);
        bool removed = !aggregate || !AudioHardwareDestroyAggregateDevice(aggregate);
        bool released = !tap || !AudioHardwareDestroyProcessTap(tap);
        // Never free the callback state while Core Audio may still hold its address.
        if (detached) free(m);
        *clean = detached && removed && released;
    }
}

uint8_t JLRunDucking(const uint8_t *output, size_t len, const void *ctx, Tick tick) {
    @autoreleasepool {
        if (@available(macOS 14.2, *)) {
            NSString *uid = [[NSString alloc] initWithBytes:output length:len encoding:NSUTF8StringEncoding];
            AudioObjectID original = defaultOutput();
            if (!uid || !original) return Failed;
            // An empty client list is normal between apps. Never tap an empty list.
            for (;;) @autoreleasepool {
                if (tick(ctx, false) < 0) return Done;
                if (defaultOutput() != original) return Failed;
                bool clean = true;
                uint8_t result;
                @try { result = run(uid, ctx, tick, &clean); }
                @catch (NSException *exception) { result = Failed; }
                if (!clean) return CleanupFailed;
                if (result != NoSources) return result;
                usleep(250000);
            }
        }
        return Unsupported;
    }
}
