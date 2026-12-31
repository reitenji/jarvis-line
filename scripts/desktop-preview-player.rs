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
    use objc2_foundation::{
        NSData, NSDate, NSError, NSObject, NSObjectProtocol, NSRunLoop, NSString,
    };
    use std::{
        io::Read,
        sync::atomic::{AtomicU8, Ordering},
        time::{Duration, Instant},
    };

    const PENDING: u8 = 1;
    const BEFORE: u8 = 2;
    const AFTER: u8 = 3;
    const LIMIT: usize = 96_000 * 2 * 60 + 4096;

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

    fn read_wave(mut reader: impl Read) -> Option<Vec<u8>> {
        let mut header = [0; 12];
        reader.read_exact(&mut header).ok()?;
        let size = (u32::from_le_bytes(header[4..8].try_into().ok()?) as usize).checked_add(8)?;
        if !(44..=LIMIT).contains(&size) || &header[..4] != b"RIFF" || &header[8..] != b"WAVE" {
            return None;
        }
        let mut bytes = vec![0; size];
        bytes[..header.len()].copy_from_slice(&header);
        reader.read_exact(&mut bytes[header.len()..]).ok()?;
        // The worker closes stdin immediately after one complete RIFF frame.
        match reader.read_exact(&mut [0]) {
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => Some(bytes),
            _ => None,
        }
    }

    pub fn play(reader: impl Read, validate: bool, device: Option<&str>, volume: f32) -> u8 {
        let Some(input) = read_wave(reader) else {
            return BEFORE;
        };
        let data = NSData::from_vec(input);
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
            let wanted = device.map(NSString::from_str);
            if let Some(uid) = wanted.as_deref() {
                // AVAudioPlayer.currentDevice is an output device UID on macOS.
                // Refuse a missing or rejected route before calling play.
                player.setCurrentDevice(Some(uid));
            }
            let route_matches = || {
                wanted
                    .as_deref()
                    .is_none_or(|uid| player.currentDevice().as_deref() == Some(uid))
            };
            player.setVolume(volume);
            if !player.prepareToPlay() || !route_matches() {
                return BEFORE;
            }
            let object = JarvisPlaybackDelegate::alloc().set_ivars(AtomicU8::new(PENDING));
            let done: Retained<JarvisPlaybackDelegate> = msg_send![super(object), init];
            player.setDelegate(Some(ProtocolObject::from_ref(&*done)));
            if !player.play() {
                player.setDelegate(None);
                return BEFORE;
            }
            let deadline = Instant::now() + Duration::from_secs_f64(duration + 5.);
            let run_loop = NSRunLoop::currentRunLoop();
            while done.ivars().load(Ordering::Acquire) == PENDING
                && Instant::now() < deadline
                && route_matches()
            {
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

    #[cfg(test)]
    fn silent_wav() -> Vec<u8> {
        // 100 ms of silent PCM at 8 kHz, 16 bits per sample.
        let mut wav = b"RIFF\x64\x06\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\x40\x06\0\0".to_vec();
        wav.resize(44 + 1600, 0);
        wav
    }

    #[test]
    fn verifies_mono_wav_without_playback() {
        let mut wav = silent_wav();
        autoreleasepool(|_| {
            assert_eq!(play(&wav[..], true, None, 1.), 0);
            assert_eq!(play(&wav[..22], true, None, 1.), BEFORE);
            wav[0] = 0;
            assert_eq!(play(&wav[..], true, None, 1.), BEFORE);
        });
    }

    #[test]
    fn accepts_one_wave_from_file_or_fragmented_stream() {
        let mut wav = silent_wav();
        let mut file = tempfile::tempfile().unwrap();
        std::io::Write::write_all(&mut file, &wav).unwrap();
        std::io::Seek::rewind(&mut file).unwrap();
        autoreleasepool(|_| {
            assert_eq!(play(file, true, None, 1.), 0);
            let fragments = (&wav[..5]).chain(&wav[5..89]).chain(&wav[89..]);
            assert_eq!(play(fragments, true, None, 1.), 0);
            assert_eq!(play(&wav[..wav.len() - 1], true, None, 1.), BEFORE);
            wav.push(0);
            assert_eq!(
                play(&wav[..], true, None, 1.),
                BEFORE,
                "extra bytes after RIFF"
            );
            wav.pop();
            wav[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
            assert_eq!(play(&wav[..], true, None, 1.), BEFORE, "oversize RIFF");
        });
    }
}

#[cfg(any(target_os = "macos", test))]
fn options(args: &[std::ffi::OsString]) -> Option<(bool, Option<&str>, f32)> {
    match args {
        [] => Some((false, None, 1.)),
        [flag] if flag == "--validate" => Some((true, None, 1.)),
        [flag, uid, rest @ ..] if flag == "--output-device" => {
            let id = uid.to_str()?;
            let volume = match rest {
                [] => 1.,
                [flag, value] if flag == "--volume" => value.to_str()?.parse::<f32>().ok()?,
                _ => return None,
            };
            (!id.trim().is_empty()
                && id.len() <= 1024
                && !id.chars().any(char::is_control)
                && (0.0..=1.0).contains(&volume))
            .then_some((false, Some(id), volume))
        }
        _ => None,
    }
}

#[cfg(target_os = "macos")]
fn main() -> std::process::ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let Some((validate, device, volume)) = options(&args) else {
        return 2.into();
    };
    objc2::rc::autoreleasepool(|_| mac::play(std::io::stdin().lock(), validate, device, volume))
        .into()
}

#[cfg(not(target_os = "macos"))]
fn main() {
    // Only macOS packages use this helper.
}

#[test]
fn explicit_device_requires_exactly_one_valid_uid() {
    use std::ffi::OsString;
    assert_eq!(options(&[]), Some((false, None, 1.0)));
    assert_eq!(options(&["--validate".into()]), Some((true, None, 1.0)));
    assert_eq!(
        options(&["--output-device".into(), "Audio 2".into()]),
        Some((false, Some("Audio 2"), 1.0))
    );
    assert_eq!(
        options(&[
            "--output-device".into(),
            "Audio 2".into(),
            "--volume".into(),
            "0.25".into()
        ]),
        Some((false, Some("Audio 2"), 0.25))
    );
    for args in [
        vec!["--output-device"],
        vec!["--output-device", " "],
        vec!["--output-device", "bad\nuid"],
        vec!["--output-device", "id", "--volume", "2.0"],
        vec!["--output-device", "id", "--volume", "NaN"],
        vec!["--output-device", "id", "--volume", "-0.5"],
        vec!["--validate", "x"],
    ] {
        assert!(options(&args.into_iter().map(OsString::from).collect::<Vec<_>>()).is_none());
    }
}
