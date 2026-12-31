// Offline test. Run with clang -fobjc-arc -framework CoreAudio -framework Foundation DuckingTests.m -o /tmp/jl-duck-test
#import <libproc.h>
#import <assert.h>
#import <unistd.h>
#import <string.h>
static int process(int pid, int flavor, uint64_t arg, void *dst, int size) {
    struct proc_bsdinfo *p = dst;
    if (pid == 700005) return 0;
    p->pbi_uid = getuid();
    p->pbi_ppid = pid == 700003 ? 700002 : 1;
    strcpy(p->pbi_name, pid == 700002 ? "jarvis-line" : pid == 700004 ? "jarvis-play" : "afplay");
    return sizeof(*p);
}
#define proc_pidinfo process
#import "Ducking.m"
#undef proc_pidinfo

int main(void) {
    assert(!otherApp(getpid()));
    assert(otherApp(700001));
    assert(!otherApp(700002));
    assert(!otherApp(700003)); // afplay started by Jarvis
    assert(!otherApp(700004));
    assert(!otherApp(700005));
    for (int hz = 44100; hz <= 192000; hz = hz == 44100 ? 48000 : hz * 2) {
        JLLevel level = {0};
        float previous = 1;
        for (int i = 0; i < hz * 3; i++) {
            float g = JLAdvance(&level, i < hz, hz);
            assert(g >= 0.31621f && g <= 1 && fabsf(g - previous) < 0.00008);
            assert(i < hz ? g <= previous : g >= previous);
            if (i >= hz*45/100 && i < hz) assert(fabsf(20*log10f(g) + 10) < .001);
            if (i > hz*5/2+1) assert(g == 1);
            previous = g;
        }
        for (int i = 0; i < 40000; i++) {
            float g = JLAdvance(&level, (i/8000)%2, hz);
            assert(fabsf(g - previous) < 0.00008);
            previous = g;
        }
    }
    Mixer mixer = {.rate = 48000};
    float samples[4] = {0}, left[2] = {0}, right[2] = {0};
    AudioBufferList in = {1, {{2, sizeof(samples), samples}}};
    struct { UInt32 count; AudioBuffer channels[2]; } split = {
        2, {{1, sizeof(left), left}, {1, sizeof(right), right}}
    };
    AudioBufferList *out = (AudioBufferList *)&split;
    render(0, NULL, &in, NULL, out, NULL, &mixer);
    assert(!mixer.heard && !mixer.invalid);
    samples[0] = .5; samples[1] = -.25;
    render(0, NULL, &in, NULL, out, NULL, &mixer);
    assert(mixer.heard && !left[0] && !right[0]); // no duplicate during probe
    mixer.live = true;
    render(0, NULL, &in, NULL, out, NULL, &mixer);
    assert(left[0] == .5 && right[0] == -.25);
    mixer.speaking = true;
    for (int i = 0; i < 12000; i++) render(0, NULL, &in, NULL, out, NULL, &mixer);
    assert(fabsf(left[0] - .158114f) < .00001 && right[0] == -left[0]/2);
    assert(!mixer.invalid);
    in.mBuffers[0].mDataByteSize--;
    render(0, NULL, &in, NULL, out, NULL, &mixer);
    assert(mixer.invalid);
    puts("PASS: process exclusions, gain at four rates, retrigger, silence, probe, stereo and invalid input");
}
