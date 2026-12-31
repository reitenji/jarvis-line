#![cfg(unix)]

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    path::PathBuf,
    process::{Child, Command},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const STATE: &str = ".jarvis_line_state.json";
const QUEUE: &str = "jarvis_line_audio_queue.json";
const TRACE: &str = "jarvis_line_trace.jsonl";
const NONCE: &str = "0123456789abcdef0123456789abcdef";
fn trace_id(id: &str) -> String {
    hex::encode(Sha256::digest(id.as_bytes()))[..20].to_string()
}

struct Runtime {
    home: tempfile::TempDir,
    hooks: PathBuf,
    sink: PathBuf,
}
impl Runtime {
    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let hooks = home.path().join(".codex/hooks");
        fs::create_dir_all(&hooks).unwrap();
        File::create(hooks.join(".jarvis_line.lock")).unwrap();
        let sink = home.path().join("played");
        let cfg = json!({"tts":"command","command":["/bin/sh","-c","printf '%s\\n' \"$2\" >> \"$1\"","sink",sink,"{text}"],
            "fallback_tts":null,"warm_tts":false,"final_chime_enabled":false,"attention_enabled":true,
            "speak_mode":"commentary_and_final","audio_worker_idle_exit_seconds":0.05});
        fs::write(hooks.join("jarvis_line_config.json"), cfg.to_string()).unwrap();
        Self { home, hooks, sink }
    }
    fn read(&self, name: &str) -> Value {
        serde_json::from_slice(&fs::read(self.hooks.join(name)).unwrap()).unwrap()
    }
    fn write(&self, name: &str, v: Value) {
        fs::write(self.hooks.join(name), v.to_string()).unwrap();
    }
    fn spawn(&self, published_nonce: &str) -> Child {
        let lock = File::open(self.hooks.join(".jarvis_line.lock")).unwrap();
        lock.lock().unwrap();
        let local = self.home.path().join("jarvis-line");
        let child = Command::new(if local.exists() {
            local
        } else {
            PathBuf::from(env!("CARGO_BIN_EXE_jarvis-line"))
        })
        .arg("audio-worker")
        .env_clear()
        .env("HOME", self.home.path())
        .env("PATH", "")
        .env("JARVIS_LINE_INSTANCE", NONCE)
        .spawn()
        .unwrap();
        self.write(STATE,json!({"untouched":17,"__audio_worker__":{"pid":child.id(),"instance":published_nonce,"mode":"audio"}}));
        child
    }
    fn drain(&self) {
        let mut child = self.spawn(NONCE);
        let end = Instant::now() + Duration::from_secs(30);
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                assert!(status.success(), "{status}");
                break;
            }
            if Instant::now() >= end {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("worker did not drain before deadline");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    fn finish(&self) {
        self.drain();
        assert_eq!(self.read(STATE), json!({"untouched":17}));
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}
fn job(session: &str, id: &str, phase: &str, text: &str, ts: u64) -> Value {
    json!({"session_key":session,"message_id":id,"phase":phase,"jarvis_line":text,"enqueued_ts_ms":ts})
}

#[test]
fn file_mode_player_gates_delivery_and_repeat_history() {
    let fake = |exit: &str| {
        json!([
            "/bin/sh",
            "-c",
            r#"/usr/bin/cmp -s "$WAV" "$2" || exit 2; printf player >> "$SINK"; exit "$1""#,
            "fixture",
            exit,
            "{output}"
        ])
    };
    for (player, expected) in [
        (None, "missing_player"),
        (Some(json!([])), "missing_player"),
        (Some(json!("  ")), "missing_player"),
        (Some(json!([" ", "{output}"])), "missing_player"),
        (Some(fake("0")), "completed"),
        (Some(fake("1")), "command_failed"),
    ] {
        let rt = Runtime::new();
        let file = "jarvis_line_config.json";
        let mut cfg = rt.read(file);
        cfg["command_mode"] = json!("file");
        cfg["repeat_window_seconds"] = json!(30);
        cfg["integration_codex_enabled"] = json!(true);
        cfg["audio_worker_max_rss_mb"] = json!(0);
        cfg["command_retries"] = json!(1);
        cfg["fallback_tts"] = json!("invalid-fixture-provider");
        let wav = rt.home.path().join("fixture.wav");
        let mut writer = hound::WavWriter::create(
            &wav,
            hound::WavSpec {
                channels: 1,
                sample_rate: 8000,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )
        .unwrap();
        writer.write_sample(0i16).unwrap();
        writer.finalize().unwrap();
        cfg["command_env"] = json!({"SINK":rt.sink, "WAV":wav});
        cfg["command"] = json!([
            "/bin/sh",
            "-c",
            r#"printf '%s\n' "$1" >> "$SINK"; /bin/cat "$WAV" > "$2""#,
            "fixture",
            "{text}",
            "{output}"
        ]);
        let success = expected == "completed";
        if let Some(p) = player {
            cfg["player"] = p;
        }
        rt.write(file, cfg);
        let mut first = job("codex:fixture", "one", "final", "sample", now());
        first["assistant_update"] = json!(true);
        let mut jobs = vec![first.clone()];
        if success {
            first["message_id"] = json!("two");
            jobs.push(first);
        }
        rt.write(QUEUE, json!({"jobs":jobs}));
        rt.drain();
        let state = rt.read(STATE);
        let receipt = &state["__speech_hooks__"]["codex"];
        let log = fs::read_to_string(rt.hooks.join(TRACE)).unwrap();
        assert_eq!(
            receipt["outcome"],
            if success { "completed" } else { "failed" },
            "{log}"
        );
        assert_eq!(receipt["played_ms"].is_number(), success);
        assert_eq!(state["__spoken__"].is_object(), success);
        assert_eq!(log.matches("\"completed\"").count(), usize::from(success));
        if expected != "missing_player" {
            assert_eq!(fs::read_to_string(&rt.sink).unwrap(), "sample\nplayer");
            assert!(log.contains(if success {
                "\"repeat\""
            } else {
                "\"command_failed\""
            }));
        } else {
            assert!(!rt.sink.exists());
            assert!(!log.contains("\"speaking\"") && log.contains("\"missing_player\""));
        }
    }
}

#[test]
fn file_mode_output_must_exist_and_be_nonempty_and_regular_before_player() {
    for (render, reason) in [
        (r#": > "$1""#, "invalid_command_output"),
        (r#"/bin/mv "$1" "$1.missing""#, "invalid_command_output"),
        (
            r#"/bin/mv "$1" "$1.saved" && /bin/mkdir "$1""#,
            "invalid_command_output",
        ),
        (
            r#"/bin/mv "$1" "$1.saved" && /bin/ln -s "$2" "$1""#,
            "invalid_command_output",
        ),
        (
            r#"printf fixture > "$1" && /bin/mv "$2.muted" "$2""#,
            "speech_disabled",
        ),
    ] {
        let rt = Runtime::new();
        let file = "jarvis_line_config.json";
        let mut cfg = rt.read(file);
        cfg["command_mode"] = json!("file");
        cfg["command"] = json!([
            "/bin/sh",
            "-c",
            render,
            "fixture",
            "{output}",
            rt.hooks.join(file)
        ]);
        cfg["player"] = json!([
            "/bin/sh",
            "-c",
            r#"printf player >> "$1""#,
            "fixture",
            rt.sink
        ]);
        cfg["fallback_tts"] = json!("invalid-fixture-provider");
        cfg["repeat_window_seconds"] = json!(30);
        cfg["audio_worker_max_rss_mb"] = json!(0);
        cfg["integration_codex_enabled"] = json!(true);
        cfg["temp_dir"] = json!(rt.home.path());
        cfg["delete_after_play"] = json!(false);
        let mut muted = cfg.clone();
        muted["speech_enabled"] = json!(false);
        rt.write(&format!("{file}.muted"), muted);
        rt.write(file, cfg);
        let mut first = job("codex:fixture", "one", "final", "sample", now());
        first["assistant_update"] = json!(true);
        rt.write(QUEUE, json!({"jobs":[first]}));
        rt.drain();
        let state = rt.read(STATE);
        let receipt = &state["__speech_hooks__"]["codex"];
        let log = fs::read_to_string(rt.hooks.join(TRACE)).unwrap();
        assert!(!rt.sink.exists(), "{render}: {log}");
        assert!(
            log.contains(reason) && !log.contains("\"completed\""),
            "{log}"
        );
        assert!(receipt["played_ms"].is_null() && state["__spoken__"].is_null());
        assert_eq!(
            receipt["outcome"],
            if reason == "speech_disabled" {
                "muted"
            } else {
                "failed"
            }
        );
    }
}

fn exercise(rounds: usize, sessions: usize) {
    let rt = Runtime::new();
    // Cross the real rotation threshold before the first event, with valid complete records.
    fs::write(
        rt.hooks.join(TRACE),
        "{\"event\":\"seed\"}\n".repeat(17_000),
    )
    .unwrap();
    let mut expected = Vec::new();
    for r in 0..rounds {
        let ts = now();
        let ids: Vec<_> = (0..sessions)
            .map(|i| format!("private-session-{}", (r + i) % sessions))
            .collect();
        let id = format!("final-{r}");
        let line = |i: usize| format!("private-line-{r}-{i}");
        let mut jobs = Vec::new();
        for (i, s) in ids.iter().enumerate() {
            jobs.push(job(s, &id, "final", "obsolete", ts));
            jobs.push(job(s, &id, "final", &line(i), ts));
        }
        jobs.push(job(&ids[0], "stale", "final", "stale", ts - 100_000));
        let mut expired = job(&ids[0], "expired", "final", "expired", ts);
        expired["expires_ts_ms"] = ts.into();
        jobs.push(expired);
        let mut attention = job(&ids[0], "cancel", "attention", "cancelled", ts);
        attention["attention_type"] = "input_required".into();
        attention["correlation_token"] = "token".into();
        jobs.push(attention);
        jobs.push(job(&ids[0], "comment", "commentary", "comment done", ts));
        let key = hex::encode(Sha256::digest(format!("{}\0input_required\0token", ids[0])));
        rt.write(
            QUEUE,
            json!({"jobs":jobs,"attention_cancellations":{(&key[..24]):ts},"keep":42}),
        );
        rt.finish();
        // The cancelled attention claim set last_session to ids[0]. Equal-time finals
        // prefer another session, then FIFO; commentary follows all finals.
        expected.push(line(1));
        expected.push(line(0));
        expected.extend((2..sessions).map(line));
        expected.push("comment done".into());
        assert_eq!(
            fs::read_to_string(&rt.sink)
                .unwrap()
                .lines()
                .collect::<Vec<_>>(),
            expected
        );
        let q = rt.read(QUEUE);
        assert_eq!(q["jobs"], json!([]));
        assert_eq!(q["keep"], 42);
        assert_eq!(q["last_session_key"], ids[0]);
        let trace = fs::read_to_string(rt.hooks.join(TRACE)).unwrap();
        assert!(trace.len() < 257 * 1024);
        assert!(!trace.contains("private-session") && !trace.contains("private-line"));
        let events: Vec<Value> = trace
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        let current: Vec<_> = events
            .iter()
            .rev()
            .take_while(|e| e["event"] != "worker_started")
            .collect();
        assert_eq!(
            current.iter().filter(|e| e["event"] == "completed").count(),
            sessions + 1
        );
        assert_eq!(
            current
                .iter()
                .filter(|e| e["event"] == "cancelled" && e["message_id"] == trace_id("cancel"))
                .count(),
            1
        );
    }
    let drained = fs::read(rt.hooks.join(QUEUE)).unwrap();
    rt.finish();
    assert_eq!(fs::read(rt.hooks.join(QUEUE)).unwrap(), drained);
    assert_eq!(
        fs::read_to_string(rt.sink)
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        expected
    );
}

#[test]
fn malformed_entries_do_not_block_other_sessions() {
    let rt = Runtime::new();
    let ts = now();
    let first = job("a", "one", "final", "first", ts);
    let second = job("b", "two", "final", "second", ts);
    let mut bad_expiry = first.clone();
    bad_expiry["expires_ts_ms"] = "broken".into();
    let mut bad_time = second.clone();
    bad_time["enqueued_ts_ms"] = json!({});
    rt.write(
        QUEUE,
        json!({"jobs":[first, null, second, bad_time, bad_expiry], "keep":42}),
    );
    rt.finish();
    assert_eq!(fs::read_to_string(&rt.sink).unwrap(), "first\nsecond\n");
    let queue = rt.read(QUEUE);
    assert_eq!(queue["jobs"], json!([]));
    assert_eq!(queue["keep"], 42);
}

#[test]
fn memory_handoff_finishes_each_line_once_without_a_watcher() {
    let rt = Runtime::new();
    let config = "jarvis_line_config.json";
    let mut cfg = rt.read(config);
    cfg["audio_worker_max_rss_mb"] = json!(0.01);
    rt.write(config, cfg);
    let ts = now();
    let a = job("alpha", "shared", "final", "first", ts);
    let b = job("beta", "shared", "final", "second", ts);
    let c = job("alpha", "third", "commentary", "third", ts);
    rt.write(QUEUE, json!({"jobs":[a, b, c], "keep":42}));
    // Hold the first playback open while a late publication of its ID arrives.
    let audio = File::create(rt.hooks.join(".jarvis_line_audio.lock")).unwrap();
    audio.lock().unwrap();
    let mut first = rt.spawn(NONCE);
    let deadline = Instant::now() + Duration::from_secs(12);
    let wait = |ready: &mut dyn FnMut() -> bool| {
        while !ready() {
            assert!(Instant::now() < deadline, "handoff timed out");
            std::thread::sleep(Duration::from_millis(15));
        }
    };
    wait(&mut || rt.read(QUEUE)["jobs"].as_array().unwrap().len() == 2);
    let mut q = rt.read(QUEUE);
    q["jobs"].as_array_mut().unwrap().push(a);
    rt.write(QUEUE, q);
    drop(audio);
    wait(&mut || first.try_wait().unwrap().is_some());
    assert!(first.wait().unwrap().success());
    wait(&mut || rt.read(STATE)["__audio_worker__"].is_null());
    assert_eq!(rt.read(STATE), json!({"untouched":17}));
    assert_eq!(rt.read(QUEUE)["jobs"], json!([]));
    assert_eq!(rt.read(QUEUE)["keep"], 42);
    assert_eq!(
        fs::read_to_string(&rt.sink).unwrap(),
        "first\nsecond\nthird\n"
    );
    let log = fs::read_to_string(rt.hooks.join(TRACE)).unwrap();
    assert_eq!(log.matches("worker_started").count(), 3);
    assert_eq!(log.matches("completed").count(), 3);
}

#[test]
fn quick_multi_session() {
    exercise(2, 4);
}
#[test]
#[ignore = "extended native worker soak for scheduled Unix CI"]
fn extended_multi_session() {
    exercise(32, 16);
}

#[test]
fn unpublished_worker_does_not_adopt_or_drain_another_instance() {
    let rt = Runtime::new();
    let queue = json!({"jobs":[job("private","one","final","do not play",now())]});
    rt.write(QUEUE, queue.clone());
    let mut child = rt.spawn("different-published-instance");
    assert!(child.wait().unwrap().success());
    assert_eq!(rt.read(QUEUE), queue);
    assert_eq!(
        rt.read(STATE)["__audio_worker__"]["instance"],
        "different-published-instance"
    );
    assert!(!rt.sink.exists());
    assert!(!rt.hooks.join(TRACE).exists());
}

#[test]
fn replacement_worker_drains_only_unclaimed_jobs_after_interruption() {
    let rt = Runtime::new();
    let ts = now();
    let pending = job("second", "two", "final", "second only", ts);
    rt.write(
        QUEUE,
        json!({"jobs":[job("first","one","final","first",ts),pending]}),
    );
    let audio = File::create(rt.hooks.join(".jarvis_line_audio.lock")).unwrap();
    audio.lock().unwrap();
    let mut child = rt.spawn(NONCE);
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end && rt.read(QUEUE)["jobs"].as_array().unwrap().len() == 2 {
        std::thread::sleep(Duration::from_millis(10));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    drop(audio);
    assert_eq!(rt.read(QUEUE)["jobs"], json!([pending]));
    assert!(!rt.sink.exists());
    rt.finish();
    assert_eq!(fs::read_to_string(rt.sink).unwrap(), "second only\n");
}

#[test]
fn speaker_switches_only_after_playback_not_after_a_cancelled_claim() {
    let rt = Runtime::new();
    let config = "jarvis_line_config.json";
    let mut cfg = rt.read(config);
    cfg["audio_worker_idle_exit_seconds"] = 1.into();
    cfg["integration_codex_announce_speaker"] = "on_change".into();
    cfg["integration_codex_subagents"] = true.into();
    rt.write(config, cfg);
    let a = "codex:secret-session-a";
    let b = "codex:secret-session-b";
    let mut child = rt.spawn(NONCE);
    for (n, (session, line)) in [
        (a, "One."),
        (a, "Two."),
        (b, "Cancel."),
        (a, "Three."),
        (b, "Reviewed."),
        (a, "Done."),
    ]
    .into_iter()
    .enumerate()
    {
        let ts = now();
        let id = format!("step-{n}");
        let mut item = job(
            session,
            &id,
            if n == 2 { "attention" } else { "final" },
            line,
            ts,
        );
        if session == b {
            item["subagent"] = true.into();
            item["speaker_role"] = "reviewer".into();
        }
        let mut q = json!({});
        if n == 2 {
            item["attention_type"] = "input_required".into();
            item["correlation_token"] = "token".into();
            let key = hex::encode(Sha256::digest(format!("{b}\0input_required\0token")));
            q["attention_cancellations"][&key[..24]] = ts.into();
        }
        q["jobs"] = json!([item]);
        {
            let lock = File::open(rt.hooks.join(".jarvis_line.lock")).unwrap();
            lock.lock().unwrap();
            rt.write(QUEUE, q);
        }
        let timeout = Instant::now() + Duration::from_secs(6);
        loop {
            let log = fs::read_to_string(rt.hooks.join(TRACE)).unwrap_or_default();
            if log
                .lines()
                .filter_map(|r| serde_json::from_str::<Value>(r).ok())
                .any(|event| {
                    event["message_id"] == trace_id(&id)
                        && event["event"] == if n == 2 { "cancelled" } else { "completed" }
                })
            {
                break;
            }
            assert!(Instant::now() < timeout, "{id}: {log}");
            std::thread::sleep(Duration::from_millis(12));
        }
    }
    assert!(child.wait().unwrap().success());
    assert_eq!(
        fs::read_to_string(&rt.sink).unwrap(),
        "Codex 1. One.\nTwo.\nThree.\nCodex, reviewer 2. Reviewed.\nCodex 1. Done.\n"
    );
    assert!(!rt.read(STATE).to_string().contains("secret-session"));
    assert!(!fs::read_to_string(rt.hooks.join(TRACE))
        .unwrap()
        .contains("secret-session"));
}

// Use a private copy of the executable so the bundled player can only be our silent sink.
#[cfg(target_os = "macos")]
#[test]
fn notification_routes_reach_the_worker_and_never_speak_chime_only_text() {
    use std::os::unix::fs::PermissionsExt;
    for (mode, voice, tone) in [
        ("voice", true, None),
        ("chime:glass", false, Some("glass")),
        ("both:tap", true, Some("tap")),
        ("off", false, None),
    ] {
        let rt = Runtime::new();
        let exe = rt.home.path().join("jarvis-line");
        fs::copy(env!("CARGO_BIN_EXE_jarvis-line"), &exe).unwrap();
        let player = rt.home.path().join("jarvis-play");
        fs::write(&player, "#!/bin/sh\n/bin/cat >> \"$HOME/tones\"\n").unwrap();
        fs::set_permissions(&player, fs::Permissions::from_mode(0o700)).unwrap();
        let file = "jarvis_line_config.json";
        let mut cfg = rt.read(file);
        if mode == "off" {
            cfg["attention_enabled"] = false.into()
        } else {
            cfg["integration_codex_notifications"] = json!({"questions":mode});
        }
        rt.write(file, cfg);
        let mut question = job(
            "codex:notify",
            "one",
            "attention",
            "Synthetic question?",
            now(),
        );
        question["attention_type"] = "input_required".into();
        rt.write(QUEUE, json!({"jobs":[question]}));
        rt.drain();
        let bytes = fs::read(rt.home.path().join("tones")).unwrap_or_default();
        assert_eq!(bytes.len(), tone.map_or(0, |_| 17324), "{mode}");
        if let Some(tone) = tone {
            assert!(
                bytes == jarvis_line_native::chime::render(tone, 1.),
                "{mode}"
            );
        }
        assert_eq!(
            fs::read_to_string(&rt.sink).unwrap_or_default(),
            if voice { "Synthetic question?\n" } else { "" },
            "{mode}"
        );
    }
}

#[cfg(target_os = "macos")]
#[test]
fn preview_chime_uses_only_the_reviewed_output_without_changing_settings_or_speaking() {
    use std::{io::Write, os::unix::fs::PermissionsExt, process::Stdio};
    let rt = Runtime::new();
    let home = rt.home.path();
    let exe = home.join("jarvis-line");
    fs::copy(env!("CARGO_BIN_EXE_jarvis-line"), &exe).unwrap();
    let player = home.join("jarvis-play");
    fs::write(&player, "#!/bin/sh\n/bin/cat > \"$HOME/tones\"\n").unwrap();
    fs::set_permissions(&player, fs::Permissions::from_mode(0o700)).unwrap();
    let file = "jarvis_line_config.json";
    let mut cfg = rt.read(file);
    cfg["final_chime_volume"] = json!(0.5);
    rt.write(file, cfg.clone());
    let play = |tone: &str, device: &str, ok: bool| {
        let before = fs::read(rt.hooks.join(file)).unwrap();
        let mut child = Command::new(&exe)
            .env_clear()
            .env("HOME", home)
            .env("PATH", "")
            .args(["voice", "library", "--stdin"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let request = json!({"op":"preview_chime","tone":tone,"reviewed_output":device});
        child
            .stdin
            .take()
            .unwrap()
            .write_all(request.to_string().as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert_eq!(
            out.status.success(),
            ok,
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let wav = home.join("tones");
        assert_eq!(wav.exists(), ok);
        if ok {
            assert!(fs::read(&wav).unwrap() == jarvis_line_native::chime::render(tone, 0.5));
            fs::remove_file(wav).unwrap();
        }
        assert!(!rt.sink.exists() && !rt.hooks.join(QUEUE).exists());
        assert_eq!(before, fs::read(rt.hooks.join(file)).unwrap());
    };
    for tone in jarvis_line_native::speech_profiles::TONES {
        play(tone, "", true);
    }
    play("unknown", "", false);
    play("tap", "old", false);
    cfg["speech_enabled"] = false.into();
    rt.write(file, cfg.clone());
    play("tap", "", false);
    cfg["speech_enabled"] = true.into();
    cfg["final_chime_volume"] = json!(0.0);
    rt.write(file, cfg);
    play("tap", "", false);
}

#[test]
fn delivered_summary_budget_excludes_speaker_project_and_prompt() {
    let rt = Runtime::new();
    let file = "jarvis_line_config.json";
    let mut cfg = rt.read(file);
    cfg["integration_codex_max_spoken_chars"] = 120.into();
    cfg["integration_codex_announce_speaker"] = "every_update".into();
    cfg["integration_codex_announce_project"] = "every_update".into();
    rt.write(file, cfg);
    let question = format!(
        "Yanıtınız gerekiyor: {}Devam edelim mi?",
        "Önce değişiklikleri inceleyin. ".repeat(8)
    );
    for (i, (phase, text, expected)) in [
        ("final", "ğ".repeat(120), "ğ".repeat(120)),
        (
            "commentary",
            "ş".repeat(121),
            format!("{}…", "ş".repeat(119)),
        ),
        ("attention", question.clone(), question),
    ]
    .into_iter()
    .enumerate()
    {
        let mut j = job("codex:session", &format!("case-{i}"), phase, &text, now());
        j["speaker_project"] = "Delta".into();
        if phase == "attention" {
            j["attention_type"] = "input_required".into();
        }
        rt.write(QUEUE, json!({"jobs":[j]}));
        rt.drain();
        let played = fs::read_to_string(&rt.sink).unwrap();
        assert_eq!(
            played.lines().last().unwrap(),
            format!("Codex 1, Delta. {expected}")
        );
        assert_eq!(played.lines().count(), i + 1);
    }
}
