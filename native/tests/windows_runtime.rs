//! Runs the Windows supervisor/worker protocol with real subprocesses and a silent sink.
//! Only the OS playback device is excluded. No installed profile is opened.
use serde_json::{json, Value};
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
    time::{Duration, Instant},
};

fn profile_home() -> Result<PathBuf, String> {
    std::env::var_os("JL_WINDOWS_TEST_PROFILE")
        .map(PathBuf::from)
        .ok_or("fixture home missing".into())
}
fn load_config() -> Result<Value, String> {
    serde_json::from_slice(&fs::read(profile_home()?.join("config")).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())
}
fn plugin_event_unclaimed(event: &str) -> Result<bool, String> {
    Ok(std::env::var("JL_WINDOWS_TEST_CLAIMED_EVENT").as_deref() != Ok(event))
}

#[allow(dead_code)] // This harness exercises runtime dispatch without the management CLI.
#[path = "../src/windows/runtime.rs"]
mod runtime;

fn subprocess(_: &Path, mode: &str) -> Command {
    let mut cmd = Command::new(std::env::current_exe().unwrap());
    cmd.args(["--exact", "runtime_process"])
        .env("JL_WINDOWS_TEST_ARGS", json!([mode]).to_string());
    cmd
}
fn fixture_command(root: &Path, args: &[&str]) -> Command {
    let mut cmd = subprocess(root, "");
    cmd.env("JL_WINDOWS_TEST_PROFILE", root)
        .env("JL_WINDOWS_TEST_ARGS", json!(args).to_string())
        .env_remove("JARVIS_LINE_INSTANCE");
    cmd
}
fn captured(root: &Path, args: &[&str]) {
    let mut cmd = fixture_command(root, args);
    let (send, recv) = std::sync::mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let _ = send.send(cmd.output());
    });
    let out = recv
        .recv_timeout(Duration::from_secs(12))
        .unwrap_or_else(|_| panic!("{args:?} did not close its captured output"))
        .unwrap();
    assert!(out.status.success(), "{args:?}: {out:?}");
}
struct StopOnDrop(Command);
impl Drop for StopOnDrop {
    fn drop(&mut self) {
        let _ = self.0.output();
    }
}
fn silent_config() -> Value {
    json!({"tts":"command","command":[std::env::current_exe().unwrap(),"--exact","runtime_process","--skip","{text}"],
        "command_env":{"JL_WINDOWS_TEST_ARGS":"[\"sink\"]"}, "warm_tts":false,"speak_mode":"both","final_chime_enabled":false,
        "attention_enabled":true,"audio_worker_idle_exit_seconds":3})
}
#[test]
fn retention_on_adapter_write() {
    // The harness uses the Windows store even on Unix; also exercise the native Unix store.
    for shim in [true, false] {
        if !shim && !cfg!(unix) {
            continue;
        }
        let home = tempfile::tempdir().unwrap();
        let root = home.path();
        let hooks = root.join(".codex/hooks");
        fs::create_dir_all(&hooks).unwrap();
        fs::write(root.join("config"), "{}").unwrap();
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis();
        // Reserve the consumer so the test only writes files and never starts playback.
        fs::write(
            hooks.join(".jarvis_line_state.json"),
            json!({"__audio_worker__":{
                "pid":std::process::id(),"instance":"fixture","mode":"audio","heartbeat_ts_ms":ts
            }})
            .to_string(),
        )
        .unwrap();
        let latest = hooks.join("jarvis_line_latest_messages.json");
        let queue = hooks.join("jarvis_line_audio_queue.json");
        let old = json!({"jarvis_line":"old line","updated_ts_ms":ts,"text":"sample body"});
        fs::write(
            &latest,
            json!({"sessions":{"old":{"latest":old,"latest_final":old}}}).to_string(),
        )
        .unwrap();
        fs::write(
            &queue,
            json!({"jobs":[{"session_key":"old","message_id":"old","phase":"final",
            "jarvis_line":"old line","enqueued_ts_ms":ts,"text":"sample body"}],"marker":42})
            .to_string(),
        )
        .unwrap();
        let emit = |line: &str| {
            let args = [
                "emit",
                "--source",
                "fixture",
                "--session",
                "new",
                "--phase",
                "final",
                "--line",
                line,
            ];
            let mut cmd = if shim {
                fixture_command(root, &args)
            } else {
                let mut cmd = Command::new(env!("CARGO_BIN_EXE_jarvis-line"));
                cmd.env_clear().env("HOME", root).args(args);
                cmd
            };
            let out = cmd.output().unwrap();
            assert!(out.status.success(), "{out:?}");
        };
        let read = |p: &Path| serde_json::from_slice::<Value>(&fs::read(p).unwrap()).unwrap();
        emit("first line");
        let cache = read(&latest);
        for field in ["latest", "latest_final"] {
            let entry = &cache["sessions"]["old"][field];
            assert_eq!(entry["jarvis_line"], "old line");
            assert!(entry.get("text").is_none());
        }
        let q = read(&queue);
        assert_eq!(q["marker"], 42);
        let jobs = q["jobs"].as_array().unwrap();
        assert_eq!(jobs.len(), 2);
        assert!(jobs
            .iter()
            .any(|j| j["message_id"] == "old" && j["jarvis_line"] == "old line"));
        assert!(jobs.iter().all(|j| j.get("text").is_none()));
        fs::File::create(&latest)
            .unwrap()
            .set_len(16 * 1024 * 1024 + 1)
            .unwrap();
        emit("second line");
        let cache = read(&latest);
        assert_eq!(cache["sessions"].as_object().unwrap().len(), 1);
        assert_eq!(
            cache["sessions"]["fixture:new"]["latest"]["jarvis_line"],
            "second line"
        );
        assert_eq!(read(&queue)["marker"], 42);
    }
}

#[test]
fn retention_on_windows_watcher_startup() {
    let home = tempfile::tempdir().unwrap();
    let hooks = home.path().join(".codex/hooks");
    fs::create_dir_all(&hooks).unwrap();
    let cache = hooks.join("jarvis_line_latest_messages.json");
    let queue = hooks.join("jarvis_line_audio_queue.json");
    let old = json!({"jarvis_line":"keep","text":"sample body"});
    for oversized in [false, true] {
        fs::write(&queue, json!({"jobs":[old],"marker":42}).to_string()).unwrap();
        fs::write(
            &cache,
            json!({"sessions":{"old":{"latest":old,"latest_final":old}}}).to_string(),
        )
        .unwrap();
        if oversized {
            fs::OpenOptions::new()
                .write(true)
                .open(&cache)
                .unwrap()
                .set_len(16 * 1024 * 1024 + 1)
                .unwrap();
        }
        // A missing explicit transcript ends dispatch immediately after watcher initialization.
        let path = home.path().join("missing.jsonl");
        let out = fixture_command(
            home.path(),
            &["watcher", "--watch-file", path.to_str().unwrap()],
        )
        .output()
        .unwrap();
        assert!(!out.status.success());
        let read = |p: &Path| serde_json::from_slice::<Value>(&fs::read(p).unwrap()).unwrap();
        assert_eq!(
            read(&queue),
            json!({"jobs":[{"jarvis_line":"keep"}],"marker":42})
        );
        let entry = json!({"jarvis_line":"keep"});
        assert_eq!(
            read(&cache),
            if oversized {
                json!({"sessions":{}})
            } else {
                json!({"sessions":{"old":{"latest":entry,"latest_final":entry}}})
            }
        );
    }
}
#[test]
fn direct_hooks_silence_only_the_matching_plugin_event_before_runtime_storage() {
    let root = tempfile::tempdir().unwrap();
    for args in [
        &["plugin-hook", "SessionStart"][..],
        &["plugin-hook", "--if-unclaimed", "SessionStart"][..],
        &["plugin-hook", "--if-unclaimed", "PermissionRequest"][..],
    ] {
        let out = fixture_command(root.path(), args)
            .env("JL_WINDOWS_TEST_CLAIMED_EVENT", args.last().unwrap())
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        assert!(!root.path().join(".codex").exists());
    }
    // A configuration failure in plugin mode must leave the Codex event unblocked.
    let invalid_home = root.path().join("invalid");
    fs::write(&invalid_home, b"not a profile directory").unwrap();
    let out = fixture_command(
        &invalid_home,
        &["plugin-hook", "--if-unclaimed", "PermissionRequest"],
    )
    .output()
    .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(out.stderr.is_empty());
}
#[test]
fn runtime_process() {
    let Ok(words) = std::env::var("JL_WINDOWS_TEST_ARGS") else {
        return;
    };
    let args: Vec<String> = serde_json::from_str(&words).unwrap();
    if args[0] == "sink" || args[0] == "failing-sink" {
        use io::Write;
        fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(profile_home().unwrap().join("sink"))
            .unwrap()
            .write_all(format!("{}\n", std::env::args().next_back().unwrap()).as_bytes())
            .unwrap();
        if args[0] == "failing-sink" {
            std::process::exit(7);
        }
        return;
    }
    let args: Vec<_> = args.into_iter().map(Into::into).collect();
    assert_eq!(
        runtime::dispatch(&args, Path::new("."), subprocess),
        Some(ExitCode::SUCCESS)
    );
}
#[test]
fn fallback_only_before_playback_keeps_one_job_outcome() {
    for (primary, fallback, mode, sink, outcome) in [
        ("piper", " ComMand ", "direct", "sink", "completed"),
        ("command", "piper", "direct", "failing-sink", "failed"),
        ("command", "piper", "file", "failing-sink", "completed"),
    ] {
        let home = tempfile::tempdir().unwrap();
        let root = home.path();
        let mut cfg = silent_config();
        cfg["tts"] = primary.into();
        cfg["fallback_tts"] = fallback.into();
        cfg["command_mode"] = mode.into();
        cfg["piper_model_path"] = json!(root.join("missing-voice.onnx"));
        cfg["command_env"]["JL_WINDOWS_TEST_ARGS"] = json!([sink]).to_string().into();
        if primary == "command" {
            // A muted Piper succeeds silently. Only a failed file generator may use it.
            cfg["volume"] = 0.into();
        }
        fs::write(root.join("config"), cfg.to_string()).unwrap();
        let _stop = StopOnDrop(fixture_command(root, &["stop"]));
        captured(
            root,
            &[
                "emit",
                "--source",
                "codex",
                "--session",
                "test",
                "--phase",
                "final",
                "--line",
                "Fallback sample.",
            ],
        );
        let trace = root.join(".codex/hooks/jarvis_line_trace.jsonl");
        let end = Instant::now() + Duration::from_secs(12);
        let events = loop {
            let events: Vec<Value> = fs::read_to_string(&trace)
                .unwrap_or_default()
                .lines()
                .filter_map(|s| serde_json::from_str(s).ok())
                .collect();
            if events
                .iter()
                .any(|e| e["event"] == "completed" || e["event"] == "failed")
            {
                break events;
            }
            assert!(Instant::now() < end, "no terminal event for {primary}");
            std::thread::sleep(Duration::from_millis(25));
        };
        let playback: Vec<_> = events
            .iter()
            .filter(|e| {
                matches!(
                    e["event"].as_str(),
                    Some("speaking" | "completed" | "failed")
                )
            })
            .collect();
        assert_eq!(playback.len(), 2, "{events:?}");
        assert_eq!(playback[0]["event"], "speaking");
        assert_eq!(playback[1]["event"], outcome, "{events:?}");
        assert!(playback[0]["message_id"].is_string());
        assert_eq!(playback[0]["message_id"], playback[1]["message_id"]);
        assert_eq!(
            fs::read_to_string(root.join("sink")).unwrap(),
            "Fallback sample.\n"
        );
    }
}
#[test]
fn queue_preview_remains_one_plain_row() {
    let home = tempfile::tempdir().unwrap();
    let hooks = home.path().join(".codex/hooks");
    fs::create_dir_all(&hooks).unwrap();
    let queue = json!({"jobs":[{"phase":"fi\nnal","message_id":"id\t1","jarvis_line":"sample\u{202e}line"}]});
    fs::write(
        hooks.join("jarvis_line_audio_queue.json"),
        queue.to_string(),
    )
    .unwrap();
    let out = fixture_command(home.path(), &["queue", "status"])
        .env("RUST_TEST_NOCAPTURE", "1")
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .any(|s| s == "- fi\u{fffd}nal id\u{fffd}1 sample\u{fffd}line"));
}

#[test]
fn parallel_sessions_deliver_once_and_stop_preserves_pending_jobs() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    let hooks = root.join(".codex/hooks");
    let dir = root.join(".codex/sessions/2026/12/08");
    fs::create_dir_all(&dir).unwrap();
    let cli = |args: &[&str]| fixture_command(root, args);
    let run = |args: &[&str]| captured(root, args);
    let _stop = StopOnDrop(cli(&["stop"]));
    let until = |check: &dyn Fn() -> bool| {
        let deadline = Instant::now() + Duration::from_secs(12);
        while !check() {
            assert!(Instant::now() < deadline, "timed out awaiting runtime");
            std::thread::sleep(Duration::from_millis(30));
        }
    };
    let mut cfg = silent_config();
    cfg["audio_worker_idle_exit_seconds"] = 60.into();
    fs::write(root.join("config"), cfg.to_string()).unwrap();
    let files = [
        "00000000-0000-4000-8000-000000000001",
        "00000000-0000-4000-8000-000000000002",
    ]
    .map(|id| dir.join(format!("rollout-{id}.jsonl")));
    for path in &files {
        fs::write(path, b"").unwrap()
    }
    run(&["start"]);
    let log = hooks.join("jarvis_line_watcher.log");
    until(&|| {
        fs::read_to_string(&log)
            .unwrap_or_default()
            .matches("watch-add ")
            .count()
            >= 2
    });
    // Capture the first emit before the watcher can start an audio worker itself.
    // Both resident processes must outlive their caller without keeping its pipes open.
    run(&[
        "emit",
        "--source",
        "codex",
        "--session",
        "gamma",
        "--phase",
        "final",
        "--line",
        "captured",
    ]);
    for (path, line) in files.iter().zip(["first", "second"]) {
        fs::write(path,format!("{}\n",json!({"type":"response_item","payload":{"role":"assistant","type":"message","phase":"final_answer","content":[{"type":"output_text","text":format!("Jarvis line: {line}")}]}}))).unwrap();
    }
    let a = cli(&[
        "emit",
        "--source",
        "codex",
        "--session",
        "alpha",
        "--phase",
        "commentary",
        "--line",
        "third",
    ])
    .spawn()
    .unwrap();
    let b = cli(&[
        "emit",
        "--source",
        "codex",
        "--session",
        "beta",
        "--phase",
        "final",
        "--line",
        "fourth",
    ])
    .spawn()
    .unwrap();
    for mut child in [a, b] {
        assert!(child.wait().unwrap().success())
    }
    let sink = root.join("sink");
    until(&|| {
        fs::read_to_string(&sink)
            .unwrap_or_default()
            .lines()
            .count()
            >= 5
    });
    let state_path = hooks.join(".jarvis_line_state.json");
    let owner = || {
        serde_json::from_slice::<Value>(&fs::read(&state_path).unwrap()).unwrap()
            ["__audio_worker__"]["instance"]
            .clone()
    };
    let id = owner();
    assert!(id.is_string());
    run(&["audio-worker"]);
    assert_eq!(
        owner(),
        id,
        "parallel foreground worker must not steal the active lease"
    );
    let mut stale = cli(&["audio-worker"]);
    stale.env("JARVIS_LINE_INSTANCE", "00000000000000000000000000000000");
    assert!(stale.output().unwrap().status.success());
    assert_eq!(owner(), id);

    // Hold the actual cross-process playback lock while a prompt is queued then cancelled.
    let audio = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(hooks.join(".jarvis_line_audio.lock"))
        .unwrap();
    audio.lock().unwrap();
    let append = |p: &Path, v: Value| {
        use io::Write;
        writeln!(fs::OpenOptions::new().append(true).open(p).unwrap(), "{v}").unwrap();
    };
    append(
        &files[0],
        json!({"type":"response_item","payload":{"type":"function_call","name":"request_user_input","call_id":"prompt-one",
        "arguments":json!({"questions":[{"header":"Choice","question":"Which option?"}]}).to_string()}}),
    );
    let trace = hooks.join("jarvis_line_trace.jsonl");
    let seen = |name: &str| {
        fs::read_to_string(&trace)
            .unwrap_or_default()
            .lines()
            .filter_map(|s| serde_json::from_str::<Value>(s).ok())
            .any(|v| v["event"] == name && v["phase"] == "attention")
    };
    until(&|| seen("queued"));
    append(
        &files[0],
        json!({"type":"response_item","payload":{"type":"function_call_output","call_id":"prompt-one"}}),
    );
    until(&|| seen("cancelled"));
    let q = hooks.join("jarvis_line_audio_queue.json");
    let db = || serde_json::from_slice::<Value>(&fs::read(&q).unwrap()).unwrap();
    until(&|| {
        !db()["attention_cancellations"]
            .as_object()
            .is_none_or(|v| v.is_empty())
    });
    drop(audio);
    append(
        &files[1],
        json!({"type":"response_item","timestamp":"2000-01-01T00:00:00Z",
        "payload":{"role":"assistant","type":"message","phase":"final_answer","text":"Jarvis line: stale"}}),
    );
    let size = files[1].metadata().unwrap().len();
    until(&|| {
        serde_json::from_slice::<Value>(&fs::read(&state_path).unwrap()).unwrap()
            ["__watch_offsets__"]
            .as_object()
            .is_some_and(|o| o.values().any(|v| v["offset"] == size))
    });
    run(&[
        "emit",
        "--source",
        "codex",
        "--session",
        "beta",
        "--phase",
        "final",
        "--line",
        "fourth",
    ]);
    run(&["stop"]);
    let mut rows: Vec<_> = fs::read_to_string(&sink)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect();
    rows.sort();
    assert_eq!(rows, ["captured", "first", "fourth", "second", "third"]);
    let state: Value =
        serde_json::from_slice(&fs::read(hooks.join(".jarvis_line_state.json")).unwrap()).unwrap();
    assert!(state["__watcher__"].is_null() && state["__audio_worker__"].is_null());
    assert_eq!(state["__runtime__"]["stopped"], true);
    let pending = json!({"jobs":[{"message_id":"keep"}]});
    fs::write(&q, pending.to_string()).unwrap();
    run(&["audio-worker"]);
    assert_eq!(fs::read_to_string(q).unwrap(), pending.to_string());
}

#[test]
fn crashed_watcher_recovers_without_losing_or_replaying_a_record() {
    use io::Write;
    for scenario in ["before", "queued", "claimed", "cleared", "expired"] {
        let home = tempfile::tempdir().unwrap();
        let root = home.path();
        let cli = |args: &[&str]| fixture_command(root, args);
        let run = |args: &[&str]| captured(root, args);
        let _stop = StopOnDrop(cli(&["stop"]));
        let sessions = root.join(".codex/sessions");
        fs::create_dir_all(&sessions).unwrap();
        let file = sessions.join("rollout-00000000-0000-4000-8000-000000000001.jsonl");
        let append = |payload: Value| {
            writeln!(
                fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&file)
                    .unwrap(),
                "{}",
                json!({"type":"response_item","payload":payload})
            )
            .unwrap();
        };
        let mut cfg = silent_config();
        cfg["dedupe_window_seconds"] = 0.into();
        cfg["audio_worker_idle_exit_seconds"] = 0.1.into();
        fs::write(root.join("config"), cfg.to_string()).unwrap();
        if scenario == "expired" {
            append(
                json!({"type":"function_call","name":"request_user_input","call_id":"old-input",
                "arguments":json!({"questions":[{"header":"Choice","question":"Which option?"}]}).to_string()}),
            );
        } else {
            // A subsequent commentary must not evict a pending final from this session.
            append(
                json!({"type":"message","role":"assistant","phase":"final_answer","text":"Jarvis line: first"}),
            );
        }
        let args = [
            "watcher",
            "--watch-file",
            file.to_str().unwrap(),
            "--read-existing",
        ];
        let mut watcher = cli(&args)
            .env(
                "JL_TEST_WATCH_QUEUE_CRASH",
                if scenario == "before" {
                    "before"
                } else {
                    "after"
                },
            )
            .spawn()
            .unwrap();
        let limit = Instant::now() + Duration::from_secs(10);
        let exit = loop {
            if let Some(code) = watcher.try_wait().unwrap() {
                break code;
            }
            if Instant::now() >= limit {
                watcher.kill().unwrap();
                watcher.wait().unwrap();
                panic!("watcher missed {scenario} fault")
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(exit.code(), Some(86), "{scenario}");
        let hooks = root.join(".codex/hooks");
        let queue = hooks.join("jarvis_line_audio_queue.json");
        let state = hooks.join(".jarvis_line_state.json");
        let read = |p: &Path| serde_json::from_slice::<Value>(&fs::read(p).unwrap()).unwrap();
        let before = read(&state);
        assert!(
            before["__watch_offsets__"]
                .as_object()
                .unwrap()
                .values()
                .all(|p| p["offset"] == 0),
            "{scenario}: a checkpoint must never precede durable admission"
        );
        if scenario != "before" {
            let mut q = read(&queue);
            assert!(
                q["watch_handoff"]["id"].is_string()
                    && before["__watch_applied__"] != q["watch_handoff"]["id"]
            );
            if scenario == "expired" {
                assert_eq!(q["jobs"][0]["attention_type"], "input_required");
                q["watch_handoff"]["ts"] = 1.into();
                q["jobs"][0]["enqueued_ts_ms"] = 1.into();
                q["jobs"][0]["expires_ts_ms"] = 1.into();
                fs::write(&queue, q.to_string()).unwrap();
            }
            let receipt = q["watch_handoff"].clone();
            if scenario == "cleared" {
                run(&["queue", "clear"])
            } else if scenario != "queued" {
                run(&["audio-worker"])
            }
            assert_eq!(
                read(&queue)["watch_handoff"],
                receipt,
                "{scenario} lost the handoff"
            );
            assert_eq!(
                read(&queue)["jobs"].as_array().unwrap().len(),
                usize::from(scenario == "queued")
            );
            // A process with the wrong published PID must not apply even a valid receipt.
            let snap = fs::read(&state).unwrap();
            assert!(cli(&args)
                .env(
                    "JARVIS_LINE_INSTANCE",
                    before["__watcher__"]["instance"].as_str().unwrap()
                )
                .output()
                .unwrap()
                .status
                .success());
            assert_eq!(
                fs::read(&state).unwrap(),
                snap,
                "stale process changed state"
            );
        }
        append(
            json!({"type":"message","role":"assistant","phase":"commentary","text":"Jarvis line: barrier"}),
        );
        run(&["start"]);
        let sink = root.join("sink");
        let limit = Instant::now() + Duration::from_secs(10);
        while !fs::read_to_string(&sink)
            .unwrap_or_default()
            .lines()
            .any(|l| l == "barrier")
        {
            assert!(
                Instant::now() < limit,
                "{scenario}: fresh watcher never reached barrier"
            );
            std::thread::sleep(Duration::from_millis(25));
        }
        run(&["stop"]);
        let mut rows: Vec<_> = fs::read_to_string(sink)
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect();
        rows.sort();
        assert_eq!(
            rows,
            if matches!(scenario, "before" | "claimed" | "queued") {
                vec!["barrier", "first"]
            } else {
                vec!["barrier"]
            },
            "{scenario}"
        );
    }
}
