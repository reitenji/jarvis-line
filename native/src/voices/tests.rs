use super::{append, chunks, lock_directory, synthesize, synthesize_in, write_wav, MODEL, VOCAB};
use serde_json::json;

#[test]
fn warm_only_the_selected_model_once_per_change() {
    let mut last = super::WarmVoice::default();
    let mut cfg = json!({"tts":"piper","piper_model_path":"one","warm_tts":true});
    assert!(last.changed(&cfg));
    cfg["volume"] = 0.5.into();
    assert!(!last.changed(&cfg));
    cfg["piper_model_path"] = "two".into();
    assert!(last.changed(&cfg));
    cfg["tts"] = "kokoro".into();
    assert!(last.changed(&cfg));
    cfg["speech_enabled"] = false.into();
    assert!(!last.changed(&cfg));
    assert!(!last.enabled());
    cfg["speech_enabled"] = true.into();
    cfg["tts"] = "system".into();
    assert!(!last.changed(&cfg));
    cfg["tts"] = "piper".into();
    cfg["warm_tts"] = false.into();
    assert!(!last.changed(&cfg));
}

#[test]
fn failed_synthesis_preserves_existing_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("output.wav");
    std::fs::write(&path, b"previous").unwrap();
    assert!(synthesize(&json!({"tts":"system"}), "Ready.", &path).is_err());
    assert_eq!(std::fs::read(path).unwrap(), b"previous");
}

#[test]
fn audio_cap_includes_sentence_pause_and_never_partially_appends() {
    let mut pcm = vec![0; 8_000 * 60 - 1];
    assert!(append(&mut pcm, &[0.1], 8_000, 1.0, true).is_err());
    assert_eq!(pcm.len(), 8_000 * 60 - 1);
    append(&mut pcm, &[0.1], 8_000, 1.0, false).unwrap();
    assert!(append(&mut pcm, &[0.1], 8_000, 1.0, false).is_err());
}

#[test]
fn reported_espeak_directory_may_have_a_trailing_separator_but_not_a_different_path() {
    assert!(super::phonemes::same_data_path(
        c"/runtime/share/espeak-ng-data",
        c"/runtime/share/espeak-ng-data/"
    ));
    assert!(!super::phonemes::same_data_path(
        c"/runtime/share/espeak-ng-data",
        c"/tmp/espeak-ng-data/"
    ));
    assert!(!super::phonemes::same_data_path(
        c"/runtime/share/espeak-ng-data",
        c"/runtime/share/espeak-ng-data/../elsewhere/"
    ));
}

#[test]
fn model_path_overrides_never_use_the_working_directory() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(super::configured(tmp.path(), &json!("relative.onnx")).is_err());
    assert!(super::configured(tmp.path(), &json!("~/../other/model.onnx")).is_err());
    assert_eq!(
        super::configured(tmp.path(), &json!("~/models/a.onnx")).unwrap(),
        Some(tmp.path().join("models/a.onnx"))
    );
}

#[test]
fn invalid_output_tensors_leave_pcm_untouched() {
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let mut pcm = vec![9];
        assert!(append(&mut pcm, &[0.25, bad], 22050, 0.7, true).is_err());
        assert_eq!(pcm, [9]);
    }
}

#[test]
fn invalid_style_is_rejected_before_mixing_even_at_zero_weight() {
    let mut mixed = ndarray::Array3::zeros((510, 1, 256));
    let mut style = mixed.clone();
    style[[509, 0, 201]] = f32::INFINITY;
    assert!(super::add_style(&mut mixed, style.view(), 0.).is_err());
    assert!(mixed.iter().all(|&n| n == 0.));
}

#[cfg(unix)]
#[test]
fn library_paths_cannot_escape_the_runtime() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("runtime");
    std::fs::create_dir_all(root.join("lib")).unwrap();
    let external = tmp.path().join("outside");
    std::fs::write(&external, b"inert fixture").unwrap();
    std::os::unix::fs::symlink(external, root.join("lib/speech")).unwrap();
    assert!(super::runtime::asset(&root, "lib/speech").is_err());
}

#[cfg(target_os = "linux")]
#[test]
fn managed_directory_walk_rejects_redirected_ancestors() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(tmp.path().join("outside/Piper")).unwrap();
    std::fs::create_dir(tmp.path().join("jarvis-line")).unwrap();
    std::os::unix::fs::symlink(
        tmp.path().join("outside"),
        tmp.path().join("jarvis-line/Voices"),
    )
    .unwrap();
    assert!(super::lock_below_base(std::fs::File::open(tmp.path()).unwrap(), "Piper").is_err());
}

#[test]
fn vocabulary_and_style_context_match_v1() {
    let vocab: std::collections::HashMap<char, i64> = serde_json::from_str(VOCAB).unwrap();
    assert_eq!(vocab.get(&'ᵻ'), Some(&177));
    assert_eq!(vocab.get(&'\''), None);
    let long = "ɪ".repeat(1023);
    let parts = chunks(&long);
    assert_eq!(
        parts.iter().map(|s| s.chars().count()).collect::<Vec<_>>(),
        [510, 510, 3]
    );
    assert_eq!(parts.concat(), long);
}

#[test]
fn managed_voice_cannot_be_removed_during_render() {
    let home = tempfile::tempdir().unwrap();
    let voice = home.path().join("Voices/Piper");
    std::fs::create_dir_all(voice.join("models")).unwrap();
    let guard = lock_directory(&voice).unwrap();
    #[cfg(unix)]
    {
        use rustix::fs::{flock, FlockOperation::NonBlockingLockExclusive};
        let writer = std::fs::File::open(&voice).unwrap();
        assert_eq!(
            flock(&writer, NonBlockingLockExclusive),
            Err(rustix::io::Errno::WOULDBLOCK)
        );
        drop(guard);
        flock(&writer, NonBlockingLockExclusive).unwrap();
    }
    #[cfg(windows)]
    {
        let moved = home.path().join("old");
        assert!(std::fs::rename(&voice, &moved).is_err());
        drop(guard);
        std::fs::rename(voice, moved).unwrap();
    }
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "requires VOICE_TEST_RUNTIME and VOICE_TEST_PIPER_MODEL; run in isolation"]
fn piper_memory_soak() {
    let root = std::path::PathBuf::from(std::env::var_os("VOICE_TEST_RUNTIME").unwrap());
    let cfg = json!({"tts":"piper","warm_tts":true,"piper_length_scale":1.25,
        "piper_model_path":std::env::var("VOICE_TEST_PIPER_MODEL").unwrap()});
    let lines = [
        "Done.",
        "Both test samples have finished.",
        "The new release is ready for testing on your computer.",
        "All tests passed. The release is now available.",
    ];
    const MIB: u64 = 1024 * 1024;
    let mut samples = Vec::with_capacity(500);
    for i in 0..500 {
        let wav = synthesize_in(&root, &cfg, lines[i % lines.len()], false).unwrap();
        assert!(wav.len() > 44);
        drop(wav);
        let rss = crate::jarvis_resident_bytes_v1(std::process::id() as i32);
        assert!(
            rss > 0 && rss < 512 * MIB,
            "render {i}: {rss} resident bytes"
        );
        samples.push(rss);
    }
    // Compare equal windows after the allocator has seen each phrase many times.
    let median = |window: &mut [u64]| *window.select_nth_unstable(window.len() / 2).1;
    let warm = median(&mut samples[100..200]);
    let end = median(&mut samples[400..]);
    let mut usage = std::mem::MaybeUninit::uninit();
    // SAFETY: getrusage initializes the structure on success. Darwin reports bytes.
    let peak = unsafe {
        assert_eq!(libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()), 0);
        usage.assume_init().ru_maxrss as u64
    };
    eprintln!(
        "Piper RSS MiB: warm={}, end={}, peak={}",
        warm / MIB,
        end / MIB,
        peak / MIB
    );
    assert!(peak > 0 && peak < 512 * MIB, "peak exceeded worker budget");
    assert!(end <= warm + 64 * MIB, "sustained Piper RSS growth");
}

#[test]
#[ignore = "requires staged native libraries, local verified models and a new output directory"]
fn real_models_render_with_tempo_and_volume() {
    use std::path::PathBuf;
    let path = |name: &str| {
        PathBuf::from(std::env::var_os(name).unwrap_or_else(|| panic!("Set {name} for this test")))
    };
    let out = path("VOICE_TEST_OUTPUT");
    let runtime = path("VOICE_TEST_RUNTIME");
    let engine = std::env::var("VOICE_TEST_ENGINE").unwrap_or_else(|_| "both".into());
    assert!(
        matches!(engine.as_str(), "piper" | "kokoro" | "both"),
        "Choose piper, kokoro or both"
    );
    std::fs::create_dir(&out).unwrap();
    for name in ["kokoro", "piper"] {
        if engine != "both" && engine != name {
            continue;
        }
        let (expected, rate, base) = if name == "kokoro" {
            let dir = path("VOICE_TEST_KOKORO_DIR");
            let model = dir.join("kokoro-v1.0.onnx");
            let cfg =
                json!({"tts":name,"model_path":model,"voices_path":dir.join("voices-v1.0.bin")});
            (model, 24000, cfg)
        } else {
            let model = path("VOICE_TEST_PIPER_MODEL");
            let cfg = json!({"tts":name,"piper_model_path":model});
            (model, 22050, cfg)
        };
        let mut results = Vec::new();
        for (label, volume) in [
            ("normal", 0.8),
            ("warm", 0.8),
            ("fast", 0.8),
            ("quiet", 0.2),
        ] {
            let mut cfg = base.clone();
            if label == "fast" {
                cfg["speed"] = json!(1.5);
                cfg["piper_length_scale"] = json!(0.8);
            }
            let keep = name == "kokoro" || label != "quiet";
            cfg["warm_tts"] = json!(keep);
            cfg["volume"] = json!(volume);
            let wav = out.join(format!("{name}-{label}.wav"));
            let started = std::time::Instant::now();
            let bytes = synthesize_in(&runtime, &cfg, "The native voice check is complete.", false)
                .unwrap();
            let elapsed = started.elapsed();
            let cached = MODEL.lock().unwrap();
            assert_eq!(
                cached.as_ref().map(|(key, _)| key.0.clone()),
                keep.then(|| expected.canonicalize().unwrap())
            );
            drop(cached);
            let mut selection = super::WarmVoice::default();
            selection.changed(&cfg);
            assert_eq!(selection.after_job(), keep);
            if keep {
                selection.changed(&json!({"tts":"piper","piper_model_path":"other.onnx"}));
                assert!(!selection.after_job());
                assert!(selection.changed(&cfg));
            }
            write_wav(&wav, &bytes).unwrap();
            assert_eq!(std::fs::read(&wav).unwrap(), bytes);
            let mut audio = hound::WavReader::new(std::io::Cursor::new(bytes)).unwrap();
            assert_eq!(
                (
                    audio.spec().sample_rate,
                    audio.spec().channels,
                    audio.spec().bits_per_sample
                ),
                (rate, 1, 16)
            );
            let samples: Vec<_> = audio.samples::<i16>().collect::<Result<_, _>>().unwrap();
            let rms = (samples.iter().map(|&s| (s as f64).powi(2)).sum::<f64>()
                / samples.len() as f64)
                .sqrt();
            assert!(samples.len() > rate as usize / 4 && rms > 20.);
            eprintln!(
                "{name} {label}: {} frames at {rate} Hz; RMS {rms:.1}; render {elapsed:.2?}",
                samples.len()
            );
            results.push((samples.len(), rms));
        }
        assert!(results[2].0 < results[0].0);
        assert!((0.18..0.32).contains(&(results[3].1 / results[0].1)));
    }
}
#[test]
fn playback_preroll_preserves_every_speech_sample() {
    let samples = [123i16, -77, 0, 300];
    for rate in [22_050, 24_000] {
        for cold in [false, true] {
            let bytes = super::encode_pcm(rate, &samples, cold).unwrap();
            let mut wav = hound::WavReader::new(std::io::Cursor::new(bytes)).unwrap();
            let decoded: Vec<i16> = wav.samples().collect::<Result<_, _>>().unwrap();
            let prefix = if cold { (rate * 3 / 4) as usize } else { 0 };
            assert_eq!(decoded.len(), prefix + samples.len());
            assert!(decoded[..prefix].iter().all(|&v| v == 0));
            assert_eq!(&decoded[prefix..], &samples);
        }
    }
}
