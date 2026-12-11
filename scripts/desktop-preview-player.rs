//! Stream a single mono WAV from the packaged Rust worker into AVFAudio.
//! Exit 2 permits file fallback. Once playback has begun, exit 3 prevents replay.

#[cfg(target_os = "macos")]
mod mac {
    use objc2::{
        AnyThread, DefinedClass, define_class, msg_send,
        rc::{Retained, autoreleasepool},
        runtime::ProtocolObject,
    };
    use objc2_avf_audio::{AVAudioPlayer, AVAudioPlayerDelegate};
    use objc2_foundation::{NSData, NSDate, NSError, NSObject, NSObjectProtocol, NSRunLoop};
    use std::{
        io::Read,
        sync::atomic::{AtomicU8, Ordering},
        time::{Duration, Instant},
    };

    const PENDING: u8 = 1;
    const BEFORE: u8 = 2;
    const AFTER: u8 = 3;
    const LIMIT: u64 = 96_000 * 2 * 60 + 4096;

    define_class!(
        // SAFETY: NSObject permits subclassing. All delegate state is atomic.
        #[unsafe(super = NSObject)]
        #[ivars = AtomicU8]
        struct JarvisPlaybackDelegate;

        unsafe impl NSObjectProtocol for JarvisPlaybackDelegate {}

        // SAFETY: Both selectors and argument types follow AVAudioPlayerDelegate.
        unsafe impl AVAudioPlayerDelegate for JarvisPlaybackDelegate {
            #[unsafe(method(audioPlayerDidFinishPlaying:successfully:))]
            fn finish(&self, _player: &AVAudioPlayer, ok: bool) {
                self.ivars()
                    .store(if ok { 0 } else { AFTER }, Ordering::Release);
            }

            #[unsafe(method(audioPlayerDecodeErrorDidOccur:error:))]
            fn failed(&self, _player: &AVAudioPlayer, _error: Option<&NSError>) {
                self.ivars().store(AFTER, Ordering::Release);
            }
        }
    );

    pub fn play(reader: impl Read, validate: bool) -> u8 {
        let mut input = Vec::new();
        if reader.take(LIMIT + 1).read_to_end(&mut input).is_err()
            || !(44..=LIMIT as usize).contains(&input.len())
            || &input[..4] != b"RIFF"
            || &input[8..12] != b"WAVE"
        {
            return BEFORE;
        }
        let data = NSData::with_bytes(&input);
        // SAFETY: The NSData owns the bytes and the initialized player is used
        // only on this thread. Keep its weak delegate alive until detached.
        unsafe {
            let Ok(player) = AVAudioPlayer::initWithData_error(AVAudioPlayer::alloc(), &data)
            else {
                return BEFORE;
            };
            let duration = player.duration();
            if player.numberOfChannels() != 1 || !(duration > 0. && duration <= 61.) {
                return BEFORE;
            }
            if validate {
                return 0;
            }
            let object = JarvisPlaybackDelegate::alloc().set_ivars(AtomicU8::new(PENDING));
            let done: Retained<JarvisPlaybackDelegate> = msg_send![super(object), init];
            player.setDelegate(Some(ProtocolObject::from_ref(&*done)));
            if !player.prepareToPlay() || !player.play() {
                player.setDelegate(None);
                return BEFORE;
            }
            let deadline = Instant::now() + Duration::from_secs_f64(duration + 5.);
            let run_loop = NSRunLoop::currentRunLoop();
            while done.ivars().load(Ordering::Acquire) == PENDING && Instant::now() < deadline {
                autoreleasepool(|_| {
                    run_loop.runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.05))
                });
            }
            player.setDelegate(None);
            player.stop();
            if done.ivars().load(Ordering::Acquire) == 0 {
                0
            } else {
                AFTER
            }
        }
    }

    #[test]
    fn verifies_mono_wav_without_playback() {
        // 100 ms of silent PCM at 8 kHz, 16 bits per sample.
        let mut wav = b"RIFF\x64\x06\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\x40\x06\0\0".to_vec();
        wav.resize(44 + 1600, 0);
        autoreleasepool(|_| {
            assert_eq!(play(&wav[..], true), 0);
            assert_eq!(play(&wav[..22], true), BEFORE);
            wav[0] = 0;
            assert_eq!(play(&wav[..], true), BEFORE);
        });
    }
}

#[cfg(target_os = "macos")]
fn main() -> std::process::ExitCode {
    let mut args = std::env::args_os().skip(1);
    let validate = match args.next() {
        None => false,
        Some(arg) if arg == "--validate" && args.next().is_none() => true,
        _ => return 2.into(),
    };
    objc2::rc::autoreleasepool(|_| mac::play(std::io::stdin().lock(), validate)).into()
}

#[cfg(not(target_os = "macos"))]
fn main() {
    // Only macOS packages use this helper.
}
