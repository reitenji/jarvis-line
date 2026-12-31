//! Runs the Windows supervisor/worker protocol with real subprocesses and a silent sink.
//! Only the OS playback device is excluded. No installed profile is opened.
use serde_json::{json, Value};
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
    time::{Duration, Instant},
};

// This protocol harness has no native model store. Never open account files.
struct AudioJob(tempfile::TempDir);
impl AudioJob {
    fn new() -> io::Result<Self> {
        tempfile::tempdir().map(Self)
    }
    fn path(&self) -> &Path {
        self.0.path()
    }
    fn track(&self, file: &fs::File, _: &Path) -> io::Result<()> {
        file.metadata().map(drop)
    }
}
fn playback_check(cfg: &Value, backend: &str) -> Result<bool, String> {
    if cfg["tts"] == "command" && backend == "piper" {
        fs::write(profile_home()?.join("fallback-probe"), b"attempted")
            .map_err(|e| e.to_string())?;
        return Err("Fixture has no model".into());
    }
    if cfg.get("voice_library").is_some() {
        return Err("No voice library in the protocol harness".into());
    }
    Ok(false)
}
fn profile_home() -> Result<PathBuf, String> {
    std::env::var_os("JL_WINDOWS_TEST_PROFILE")
        .map(PathBuf::from)
        .ok_or("fixture home missing".into())
}
// Exercise the existing legacy-directory protocol without resolving any real known folders.
fn runtime_folder() -> io::Result<PathBuf> {
    let home = profile_home().map_err(io::Error::other)?;
    let hooks = home.join(".codex/hooks");
    for dir in [home.join(".codex"), hooks.clone()] {
        match fs::create_dir(&dir) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
            r => r?,
        }
        if !dir.symlink_metadata()?.is_dir() {
            return Err(io::Error::other("unsafe runtime directory"));
        }
    }
    Ok(hooks)
}
fn log_folder(dir: &Path) -> io::Result<PathBuf> {
    Ok(dir.to_owned())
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

#[cfg(windows)]
#[allow(dead_code)]
#[path = "../src/windows/management/io.rs"]
mod settings_io;
#[cfg(windows)]
use settings_io as managed_io;
#[path = "../src/runtime_log.rs"]
mod runtime_log;

#[cfg(windows)]
#[test]
fn settings_save_survives_a_brief_worker_read_and_rejects_stale_edits() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config");
    let old = br#"{"volume":10}"#;
    let next = br#"{"volume":20}"#;
    fs::write(&path, old).unwrap();
    let file = settings_io::source(&path).unwrap().unwrap();
    let reader = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        drop(file);
    });
    let result = settings_io::publish(&path, Some(old), next);
    reader.join().unwrap();
    result.unwrap();
    assert!(settings_io::publish(&path, Some(old), b"{}").is_err());
    let held = settings_io::source(&path).unwrap().unwrap();
    assert!(settings_io::publish(&path, Some(next), b"{}").is_err());
    drop(held);
    assert_eq!(fs::read(&path).unwrap(), next);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

fn subprocess(_: &Path, mode: &str) -> Command {
    let mut cmd = Command::new(std::env::current_exe().unwrap());
    // Serial libtest prefixes the JSON line with its progress label. Keep the child format stable.
    cmd.args(["--exact", "runtime_process", "--test-threads", "2"])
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
/// Keep the queue available for inspection without starting a watcher or an audio worker.
fn hold_owners(root: &Path) -> PathBuf {
    let hooks = root.join(".codex/hooks");
    fs::create_dir_all(&hooks).unwrap();
    let owner = json!({"pid":std::process::id()});
    fs::write(
        hooks.join(".jarvis_line_state.json"),
        json!({"__audio_worker__":owner,"__watcher__":owner}).to_string(),
    )
    .unwrap();
    hooks
}

fn silent_config() -> Value {
    json!({"tts":"command","command":[std::env::current_exe().unwrap(),"--exact","runtime_process","--skip","{text}"],
        "command_env":{"JL_WINDOWS_TEST_ARGS":"[\"sink\"]"}, "warm_tts":false,"speak_mode":"both","final_chime_enabled":false,
        "attention_enabled":true,"audio_worker_idle_exit_seconds":3})
}

fn claude_event(root: &Path, event: &str, payload: Value) {
    use std::{io::Write, process::Stdio};
    let mut command = fixture_command(root, &["claude-hook", event]);
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.to_string().as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{out:?}");
}

#[test]
fn windows_automatic_instructions_only_reach_unclaimed_session_hooks() {
    use std::{io::Write, process::Stdio};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    hold_owners(root);
    fs::write(
        root.join("config"),
        json!({
            "integration_claude_enabled":true,
            "integration_codex_instruction_mode":"automatic",
            "integration_claude_instruction_mode":"automatic",
            "speech_profiles":[{"agent":"claude","language":"French","pinned":true,"style":"Warm"}]
        })
        .to_string(),
    )
    .unwrap();
    for (args, expected) in [
        (&["session-start"][..], "English"),
        (
            &["plugin-hook", "--if-unclaimed", "SessionStart"][..],
            "English",
        ),
        (&["claude-hook", "SessionStart"][..], "French"),
    ] {
        let mut child = fixture_command(root, args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        if args[0] == "claude-hook" {
            child
                .stdin
                .take()
                .unwrap()
                .write_all(br#"{"hook_event_name":"SessionStart","session_id":"abc"}"#)
                .unwrap();
        }
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success());
        let stdout = String::from_utf8(out.stdout).unwrap();
        let context = stdout
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .collect::<Vec<_>>();
        assert_eq!(context.len(), 1, "{stdout}");
        assert!(context[0]["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap()
            .contains(expected));
    }
    let out = fixture_command(root, &["plugin-hook", "SessionStart"])
        .env("JL_WINDOWS_TEST_CLAIMED_EVENT", "SessionStart")
        .output()
        .unwrap();
    assert!(!String::from_utf8(out.stdout)
        .unwrap()
        .contains("additionalContext"));
}

#[test]
fn claude_hooks_ignore_untrusted_and_non_opted_in_payloads() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let stop = json!({"hook_event_name":"Stop","session_id":"alpha","last_assistant_message":"Jarvis line: ignored"});
    fs::write(root.join("config"), silent_config().to_string()).unwrap();
    claude_event(root, "Stop", stop.clone());
    claude_event(
        root,
        "SessionStart",
        json!({"hook_event_name":"SessionStart","session_id":"alpha"}),
    );
    let mut cfg = silent_config();
    cfg["integration_claude_enabled"] = true.into();
    fs::write(root.join("config"), cfg.to_string()).unwrap();
    claude_event(root, "PermissionRequest", stop.clone());
    claude_event(
        root,
        "Stop",
        json!({"session_id":"../escape","hook_event_name":"Stop","last_assistant_message":"Jarvis line: ignore"}),
    );
    claude_event(
        root,
        "Stop",
        json!({"session_id":"alpha","agent_id":"child","hook_event_name":"Stop","last_assistant_message":"Jarvis line: ignore"}),
    );
    assert!(!root.join(".codex/hooks/.jarvis_line_state.json").exists());
    assert!(!root.join("sink").exists());
}

#[test]
fn claude_permission_delivery_respects_global_and_source_mutes() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let dir = root.join(".codex/hooks");
    fs::create_dir_all(&dir).unwrap();
    let _stop = StopOnDrop(fixture_command(root, &["stop"]));
    let event = json!({"session_id":"alpha","hook_event_name":"PermissionRequest","tool_name":"Bash",
        "tool_input":{"command":"git push private-project-name"}});
    let mut cfg = silent_config();
    cfg["integration_claude_enabled"] = true.into();
    cfg["integration_claude_speak_mode"] = "commentary_and_final".into();
    for (k, v) in [
        ("speech_enabled", json!(false)),
        ("speak_mode", json!("off")),
        ("integration_claude_speak_mode", json!("off")),
        ("attention_enabled", json!(false)),
    ] {
        let mut muted = cfg.clone();
        muted[k] = v;
        fs::write(root.join("config"), muted.to_string()).unwrap();
        claude_event(root, "PermissionRequest", event.clone());
        assert!(!root.join("sink").exists(), "{k}");
        assert!(
            !fs::read_to_string(dir.join("jarvis_line_watcher.log"))
                .unwrap_or_default()
                .contains("queued-audio"),
            "{k}"
        );
    }
    fs::write(root.join("config"), cfg.to_string()).unwrap();
    claude_event(root, "PermissionRequest", event);
    let until = Instant::now() + Duration::from_secs(12);
    let spoken = loop {
        if let Ok(lines) = fs::read_to_string(root.join("sink")) {
            if !lines.trim().is_empty() {
                break lines;
            }
        }
        assert!(Instant::now() < until, "missing permission notification");
        std::thread::sleep(Duration::from_millis(30));
    };
    assert_eq!(spoken.lines().count(), 1);
    assert!(!spoken.contains("private-project-name"));
}

#[test]
fn disabled_codex_does_not_start_the_watcher_for_hooks() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(
        root.join("config"),
        json!({"integration_codex_enabled":false,"integration_claude_enabled":true}).to_string(),
    )
    .unwrap();
    for args in [
        &["session-start"][..],
        &["plugin-hook", "SessionStart"],
        &["permission-request"],
    ] {
        captured(root, args);
    }
    assert!(!root.join(".codex").exists());
}

#[test]
fn codex_notify_preserves_child_policy_from_hook_or_transcript() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    let hooks = hold_owners(root);
    let id = "00000000-aaaa-aaaa-aaaa-000000000001";
    let notify = |source: Value, line: &str| {
        let mut event = json!({"type":"agent-turn-complete","thread-id":id,"source":source});
        if !line.is_empty() {
            event["last-assistant-message"] = format!("Jarvis line: {line}").into();
        }
        let out = fixture_command(root, &["notify", &event.to_string()])
            .env_remove("CODEX_THREAD_ID")
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    };
    let config = root.join("config");
    let queue = hooks.join("jarvis_line_audio_queue.json");
    let read = |p: &Path| serde_json::from_slice::<Value>(&fs::read(p).unwrap()).unwrap();
    fs::write(&config, silent_config().to_string()).unwrap();
    notify(json!("subagent"), "muted");
    assert!(!queue.exists());
    let mut cfg = silent_config();
    cfg["integration_codex_subagents"] = true.into();
    // An empty follow-up can only resolve its origin from the latest-message cache.
    cfg["speech_enabled"] = false.into();
    fs::write(&config, cfg.to_string()).unwrap();
    notify(json!("subagent"), "cached child");
    fs::write(&config, silent_config().to_string()).unwrap();
    notify(Value::Null, "");
    assert!(!queue.exists());
    cfg["speech_enabled"] = true.into();
    fs::write(&config, cfg.to_string()).unwrap();
    notify(json!({"subagent":{"thread_spawn":{}}}), "explicit child");
    assert_eq!(read(&queue)["jobs"][0]["subagent"], true);

    let sessions = root.join(".codex/sessions");
    fs::create_dir_all(&sessions).unwrap();
    let header = json!({"type":"session_meta","payload":{"id":id,"source":"subagent"}});
    fs::write(
        sessions.join(format!("rollout-{id}.jsonl")),
        format!("{header}\n"),
    )
    .unwrap();
    notify(Value::Null, "transcript child");
    let jobs = read(&queue);
    let job = jobs["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|j| j["jarvis_line"] == "transcript child")
        .unwrap();
    assert_eq!(job["subagent"], true);
    let cache = read(&hooks.join("jarvis_line_latest_messages.json"));
    assert_eq!(
        cache["sessions"][format!("codex:{id}")]["latest_final"]["subagent"],
        true
    );
}

#[test]
fn claude_and_codex_live_sessions_obey_independent_modes_and_subagents() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    let _stop = StopOnDrop(fixture_command(root, &["stop"]));
    let mut cfg = silent_config();
    cfg["speak_mode"] = "final_only".into();
    cfg["integration_claude_enabled"] = true.into();
    cfg["integration_claude_speak_mode"] = "commentary_and_final".into();
    cfg["integration_claude_subagents"] = true.into();
    cfg["integration_codex_subagents"] = false.into();
    fs::write(root.join("config"), cfg.to_string()).unwrap();
    let project = root.join(".claude/projects/project");
    fs::create_dir_all(project.join("alpha/subagents")).unwrap();
    let codex = root.join(".codex/sessions");
    fs::create_dir_all(&codex).unwrap();
    let main = project.join("alpha.jsonl");
    let child = project.join("alpha/subagents/agent-child.jsonl");
    let fork = codex.join("rollout-00000000-0000-4000-8000-000000000001.jsonl");
    let parent = codex.join("rollout-00000000-0000-4000-8000-000000000002.jsonl");
    for p in [&main, &child, &fork, &parent] {
        fs::write(p, "").unwrap();
    }
    let log = root.join(".codex/hooks/jarvis_line_watcher.log");
    let sink = root.join("sink");
    let wait_for = |path: &Path, needle: &str, count: usize| {
        let until = Instant::now() + Duration::from_secs(16);
        while fs::read_to_string(path)
            .unwrap_or_default()
            .matches(needle)
            .count()
            < count
        {
            assert!(
                Instant::now() < until,
                "timeout waiting for {needle}, sink {:?}, log {:?}",
                fs::read_to_string(&sink),
                fs::read_to_string(&log)
            );
            std::thread::sleep(Duration::from_millis(40));
        }
    };
    claude_event(
        root,
        "SessionStart",
        json!({"hook_event_name":"SessionStart","session_id":"alpha"}),
    );
    wait_for(&log, "watch-add ", 4);
    let assistant = |text: &str, reason: &str, side: bool| json!({"type":"assistant","isSidechain":side,"message":{"role":"assistant","model":"claude","stop_reason":reason,"content":[{"type":"text","text":format!("Jarvis line: {text}")}]}});
    let codex_line = |text: &str, phase: &str| json!({"type":"response_item","payload":{"role":"assistant","type":"message","phase":phase,"content":[{"type":"output_text","text":format!("Jarvis line: {text}")}]}});
    fs::write(
        &main,
        format!("{}\n", assistant("progress", "tool_use", false)),
    )
    .unwrap();
    wait_for(&sink, "progress", 1);
    fs::write(
        &child,
        format!("{}\n", assistant("delegated", "end_turn", true)),
    )
    .unwrap();
    wait_for(&sink, "delegated", 1);
    let meta = json!({"type":"session_meta","payload":{"id":"child","source":{"subagent":{"thread_spawn":{"parent_thread_id":"parent"}}}}});
    fs::write(
        &fork,
        format!("{meta}\n{}\n", codex_line("muted fork", "final_answer")),
    )
    .unwrap();
    fs::write(
        &parent,
        format!(
            "{}\n{}\n",
            codex_line("muted commentary", "commentary"),
            codex_line("codex completion", "final_answer")
        ),
    )
    .unwrap();
    wait_for(&sink, "codex completion", 1);
    let mut f = fs::OpenOptions::new().append(true).open(&main).unwrap();
    use std::io::Write;
    writeln!(f, "{}", assistant("claude completion", "end_turn", false)).unwrap();
    wait_for(&sink, "claude completion", 1);
    let stop = json!({"hook_event_name":"Stop","session_id":"alpha","last_assistant_message":"Jarvis line: claude completion"});
    claude_event(root, "Stop", stop);
    claude_event(
        root,
        "Stop",
        json!({"hook_event_name":"Stop","session_id":"beta","last_assistant_message":"Jarvis line: hook delivery"}),
    );
    wait_for(&sink, "hook delivery", 1);
    let spoken = fs::read_to_string(&sink).unwrap();
    assert_eq!(spoken.matches("claude completion").count(), 1, "{spoken}");
    assert!(!spoken.contains("muted"), "{spoken}");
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
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let mut cached = old.clone();
    cached["updated_ts_ms"] = json!(ts);
    for oversized in [false, true] {
        fs::write(&queue, json!({"jobs":[old],"marker":42}).to_string()).unwrap();
        fs::write(
            &cache,
            json!({"sessions":{"old":{"latest":cached,"latest_final":cached},"undated":{"latest":old}}}).to_string(),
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
        let entry = json!({"jarvis_line":"keep","updated_ts_ms":ts});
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
    if args[0] == "slow-sink" {
        let root = profile_home().unwrap();
        fs::write(root.join("started"), b"").unwrap();
        std::thread::sleep(Duration::from_secs(10));
        fs::write(root.join("finished"), b"").unwrap();
        return;
    }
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
fn memory_handoff_replaces_windows_owner_with_pending_jobs() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    let hooks = root.join(".codex/hooks");
    fs::create_dir_all(&hooks).unwrap();
    let mut cfg = silent_config();
    cfg["audio_worker_max_rss_mb"] = json!(0.01);
    cfg["audio_worker_idle_exit_seconds"] = json!(0.05);
    fs::write(root.join("config"), cfg.to_string()).unwrap();
    let _stop = StopOnDrop(fixture_command(root, &["stop"]));
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis();
    let queue = hooks.join("jarvis_line_audio_queue.json");
    let jobs: Vec<_> = ["first", "second", "third"]
        .iter()
        .map(|line| {
            json!({"session_key":line,"message_id":"shared","phase":"final",
            "jarvis_line":line,"enqueued_ts_ms":ts})
        })
        .collect();
    fs::write(&queue, json!({"jobs":jobs}).to_string()).unwrap();
    captured(root, &["audio-worker"]);
    wait_until_ready(|| {
        decisions(root)
            .iter()
            .filter(|e| e["event"] == "worker_rss_exit")
            .count()
            == 3
    });
    assert_eq!(
        fs::read_to_string(root.join("sink")).unwrap(),
        "first\nsecond\nthird\n"
    );
    let exits: std::collections::HashSet<_> = decisions(root)
        .into_iter()
        .filter(|e| e["event"] == "worker_rss_exit")
        .filter_map(|e| e["pid"].as_u64())
        .collect();
    assert_eq!(exits.len(), 3, "the same process drained the queue");
}

#[test]
fn fallback_only_before_playback_keeps_one_job_outcome() {
    for (primary, fallback, mode, sink, outcome) in [
        ("piper", " ComMand ", "direct", "sink", "completed"),
        ("command", "piper", "direct", "failing-sink", "failed"),
        ("command", "piper", "file", "failing-sink", "skipped"),
    ] {
        let home = tempfile::tempdir().unwrap();
        let root = home.path();
        let mut cfg = silent_config();
        cfg["tts"] = primary.into();
        cfg["fallback_tts"] = fallback.into();
        cfg["command_mode"] = mode.into();
        cfg["piper_model_path"] = json!(root.join("missing-voice.onnx"));
        cfg["command_env"]["JL_WINDOWS_TEST_ARGS"] = json!([sink]).to_string().into();
        // Zero volume now prevents admission. Observe fallback with the test-only probe.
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
            if events.iter().any(|e| {
                matches!(
                    e["event"].as_str(),
                    Some("completed" | "failed" | "skipped")
                )
            }) {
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
                    Some("speaking" | "completed" | "failed" | "skipped")
                )
            })
            .collect();
        assert_eq!(playback.len(), 2, "{events:?}");
        assert_eq!(playback[0]["event"], "speaking");
        assert_eq!(playback[1]["event"], outcome, "{events:?}");
        assert_eq!(
            root.join("fallback-probe").exists(),
            mode == "file",
            "{events:?}"
        );
        if mode == "file" {
            assert_eq!(playback[1]["reason"], "model_unavailable", "{events:?}");
        }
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
    let until = |step: &str, check: &dyn Fn() -> bool| {
        let deadline = Instant::now() + Duration::from_secs(12);
        while !check() {
            if Instant::now() >= deadline {
                let log = |name: &str| fs::read_to_string(hooks.join(name)).unwrap_or_default();
                panic!(
                    "timeout during {step}. Fixture output {:?}, trace {}, watcher {}, worker {}, state {}",
                    fs::read_to_string(root.join("sink")),
                    log("jarvis_line_trace.jsonl"),
                    log("jarvis_line_watcher.log"),
                    log("jarvis_line_audio_worker.log"),
                    log(".jarvis_line_state.json")
                );
            }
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
    until("watcher initialization", &|| {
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
    until("concurrent delivery", &|| {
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
    until("attention admission", &|| seen("queued"));
    append(
        &files[0],
        json!({"type":"response_item","payload":{"type":"function_call_output","call_id":"prompt-one"}}),
    );
    until("attention cancellation", &|| seen("cancelled"));
    let q = hooks.join("jarvis_line_audio_queue.json");
    let db = || serde_json::from_slice::<Value>(&fs::read(&q).unwrap()).unwrap();
    until("cancellation persistence", &|| {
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
    until("stale line cursor", &|| {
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

fn wait_until_ready(condition: impl Fn() -> bool) {
    let limit = Instant::now() + Duration::from_secs(12);
    while !condition() {
        assert!(Instant::now() < limit, "runtime event did not arrive");
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn decisions(root: &Path) -> Vec<Value> {
    fs::read_to_string(root.join(".codex/hooks/jarvis_line_trace.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

#[test]
fn update_handoff_only_resumes_a_previously_running_watcher() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    let _stop = StopOnDrop(fixture_command(root, &["stop"]));
    fs::create_dir_all(root.join(".codex/sessions")).unwrap();
    fs::write(root.join("config"), silent_config().to_string()).unwrap();
    let state = || -> Value {
        serde_json::from_slice(
            &fs::read(root.join(".codex/hooks/.jarvis_line_state.json")).unwrap(),
        )
        .unwrap()
    };
    let pause = ["watcher", "--pause-for-update", env!("CARGO_PKG_VERSION")];
    let resume = ["watcher", "--resume-after-update"];
    captured(root, &["start"]);
    captured(root, &["restart"]);
    assert!(state()["__runtime__"]["silence_before_ms"].is_null());
    captured(root, &pause);
    captured(root, &resume);
    assert_eq!(state()["__runtime__"]["stopped"], false);
    assert!(state()["__watcher__"]["pid"].is_number());
    captured(root, &pause);
    captured(root, &pause);
    captured(root, &resume);
    assert_eq!(state()["__runtime__"]["stopped"], true);
    captured(root, &["start"]);
    captured(root, &pause);
    captured(root, &["stop"]);
    captured(root, &resume);
    assert_eq!(state()["__runtime__"]["stopped"], true);
    captured(root, &["restart"]);
    assert!(state()["__runtime__"]["silence_before_ms"].is_number());
}

#[test]
fn delivery_rules_follow_each_transcript_record_and_redact_project_paths() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    let _stop = StopOnDrop(fixture_command(root, &["stop"]));
    let private = root.join("private-folder");
    let mut cfg = silent_config();
    cfg["integration_claude_enabled"] = true.into();
    cfg["project_rules"] = json!([{"path":private,"mode":"off"}]);
    fs::write(root.join("config"), cfg.to_string()).unwrap();
    let sessions = root.join(".codex/sessions");
    let project = root.join(".claude/projects/example");
    fs::create_dir_all(&sessions).unwrap();
    fs::create_dir_all(&project).unwrap();
    let codex = sessions.join("rollout-00000000-0000-4000-8000-000000000001.jsonl");
    let claude = project.join("example.jsonl");
    let header = json!({"type":"session_meta","payload":{"cwd":private.join("nested")}});
    fs::write(&codex, format!("{header}\n")).unwrap();
    fs::write(&claude, "").unwrap();
    captured(root, &["start"]);
    let hooks = root.join(".codex/hooks");
    wait_until_ready(|| {
        fs::read_to_string(hooks.join("jarvis_line_watcher.log"))
            .unwrap_or_default()
            .matches("watch-add ")
            .count()
            == 2
    });
    use io::Write;
    let mut out = fs::OpenOptions::new().append(true).open(codex).unwrap();
    let reply = |s: &str| json!({"type":"response_item","payload":{"type":"message","role":"assistant","phase":"final_answer","text":format!("Jarvis line: {s}")}});
    let context = json!({"type":"turn_context","payload":{"cwd":root}});
    writeln!(
        out,
        "{}\n{context}\n{}",
        reply("private-codex"),
        reply("accepted")
    )
    .unwrap();
    let record = json!({"type":"assistant","cwd":private,"message":{"role":"assistant","stop_reason":"end_turn",
        "content":[{"type":"text","text":"Jarvis line: private-claude"}]}});
    fs::write(claude, format!("{record}\n")).unwrap();
    wait_until_ready(|| {
        let events = decisions(root);
        events.iter().any(|v| v["event"] == "completed")
            && events.iter().filter(|v| v["event"] == "skipped").count() == 2
    });
    assert_eq!(fs::read_to_string(root.join("sink")).unwrap(), "accepted\n");
    // A legacy hook without cwd must not bypass the rule from its transcript.
    claude_event(
        root,
        "Stop",
        json!({"session_id":"example","hook_event_name":"Stop",
        "last_assistant_message":"Jarvis line: private-claude"}),
    );
    let events = decisions(root);
    assert_eq!(
        events
            .iter()
            .filter(|v| v["event"] == "skipped" && v["source"] == "claude")
            .count(),
        2
    );
    for src in ["codex", "claude"] {
        assert!(events.iter().any(|v| v["source"] == src
            && v["event"] == "skipped"
            && v["reason"] == "speak_mode"
            && v["message_id"].is_string()
            && v["setting"] == "off"
            && v["phase"] == "final"
            && v["rule"] == "project"));
    }
    assert!(!json!(events).to_string().contains("private-"));
    assert!(!fs::read_to_string(hooks.join(".jarvis_line_state.json"))
        .unwrap()
        .contains("accepted"));
    for name in [
        "jarvis_line_audio_queue.json",
        ".jarvis_line_state.json",
        "jarvis_line_latest_messages.json",
    ] {
        assert!(!fs::read_to_string(hooks.join(name))
            .unwrap()
            .contains("private-folder"));
    }
}

#[test]
fn delivery_rules_interrupt_a_running_job_and_discard_older_queued_jobs() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    let _stop = StopOnDrop(fixture_command(root, &["stop"]));
    let mut cfg = silent_config();
    cfg["command_env"]["JL_WINDOWS_TEST_ARGS"] = json!(["slow-sink"]).to_string().into();
    fs::write(root.join("config"), cfg.to_string()).unwrap();
    let emit = |id: &str| {
        captured(
            root,
            &[
                "emit",
                "--source",
                "codex",
                "--session",
                id,
                "--phase",
                "final",
                "--line",
                "test",
            ],
        )
    };
    emit("active");
    let marker = root.join(".codex/hooks/.jarvis-speaking");
    wait_until_ready(|| root.join("started").exists() && marker.exists());
    emit("queued");
    cfg = silent_config();
    cfg["silence_before_ms"] = json!(std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis());
    let path = root.join("config");
    #[cfg(windows)]
    settings_io::publish(
        &path,
        Some(&fs::read(&path).unwrap()),
        &serde_json::to_vec(&cfg).unwrap(),
    )
    .unwrap();
    #[cfg(not(windows))]
    {
        let mut f = tempfile::NamedTempFile::new_in(root).unwrap();
        serde_json::to_writer(&mut f, &cfg).unwrap();
        f.persist(path).unwrap();
    }
    wait_until_ready(|| {
        decisions(root)
            .iter()
            .filter(|v| v["reason"] == "stopped")
            .count()
            == 2
    });
    assert!(!marker.exists());
    assert!(!root.join("finished").exists());
    assert!(!root.join("sink").exists());
    emit("fresh");
    wait_until_ready(|| root.join("sink").is_file());
}

#[test]
fn late_hook_payloads_cannot_bypass_silence_and_fresh_retries_still_work() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    let hooks = hold_owners(root);
    let mut cfg = silent_config();
    cfg["integration_claude_enabled"] = true.into();
    cfg["silence_before_ms"] = 1_767_225_600_123_i64.into();
    fs::write(root.join("config"), cfg.to_string()).unwrap();
    let queue = hooks.join("jarvis_line_audio_queue.json");
    let publish = |timestamp: Value| {
        let event = json!({"type":"agent-turn-complete","thread-id":"00000000-aaaa-aaaa-aaaa-000000000001",
            "last-assistant-message":"Jarvis line: sample one","timestamp":timestamp});
        let out = fixture_command(root, &["notify", &event.to_string()])
            .env_remove("CODEX_THREAD_ID")
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        claude_event(
            root,
            "Stop",
            json!({"hook_event_name":"Stop","session_id":"alpha","last_assistant_message":"Jarvis line: sample two","timestamp":timestamp}),
        );
    };
    publish(json!("2026-01-01T01:00:00.123+01:00"));
    assert!(
        !queue.exists(),
        "hook data from before Stop entered the queue"
    );
    cfg["snooze_until_ms"] = 1_767_225_600_900_i64.into();
    fs::write(root.join("config"), cfg.to_string()).unwrap();
    publish(json!("2026-01-01T00:00:00.899Z"));
    assert!(
        !queue.exists(),
        "hook data from the snooze interval entered the queue"
    );
    assert!(!hooks.join("jarvis_line_latest_messages.json").exists());
    publish(Value::Null);
    let q: Value = serde_json::from_slice(&fs::read(&queue).unwrap()).unwrap();
    assert_eq!(q["jobs"].as_array().unwrap().len(), 2);
}

#[test]
fn the_first_new_line_after_stop_can_repeat_a_cancelled_job() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    let hooks = hold_owners(root);
    let mut cfg = silent_config();
    cfg["dedupe_window_seconds"] = 60.into();
    fs::write(root.join("config"), cfg.to_string()).unwrap();
    let emit = || {
        captured(
            root,
            &[
                "emit",
                "--source",
                "codex",
                "--session",
                "one",
                "--phase",
                "final",
                "--line",
                "same line",
            ],
        )
    };
    emit();
    let queue = hooks.join("jarvis_line_audio_queue.json");
    let read = || serde_json::from_slice::<Value>(&fs::read(&queue).unwrap()).unwrap();
    let cut = read()["jobs"][0]["enqueued_ts_ms"].as_i64().unwrap();
    cfg["silence_before_ms"] = cut.into();
    fs::write(root.join("config"), cfg.to_string()).unwrap();
    emit();
    assert!(
        read()["jobs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|j| j["enqueued_ts_ms"].as_i64().unwrap() > cut),
        "older cancelled work prevented a fresh retry"
    );
}

#[test]
fn delivery_rules_debounce_successes_across_phases_but_isolate_sessions() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    let _stop = StopOnDrop(fixture_command(root, &["stop"]));
    let mut cfg = silent_config();
    cfg["repeat_window_seconds"] = 60.into();
    cfg["dedupe_window_seconds"] = 0.into();
    fs::write(root.join("config"), cfg.to_string()).unwrap();
    let emit = |id: &str, phase: &str| {
        captured(
            root,
            &[
                "emit",
                "--source",
                "codex",
                "--session",
                id,
                "--phase",
                phase,
                "--line",
                "same line",
            ],
        )
    };
    emit("one", "commentary");
    wait_until_ready(|| decisions(root).iter().any(|v| v["event"] == "completed"));
    emit("one", "final");
    wait_until_ready(|| decisions(root).iter().any(|v| v["reason"] == "repeat"));
    emit("two", "final");
    wait_until_ready(|| {
        decisions(root)
            .iter()
            .filter(|v| v["event"] == "completed")
            .count()
            == 2
    });
    assert_eq!(
        fs::read_to_string(root.join("sink")).unwrap(),
        "same line\nsame line\n"
    );
}

#[test]
fn speaker_and_project_follow_live_windows_records_and_child_roles() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    let _stop = StopOnDrop(fixture_command(root, &["stop"]));
    let mut cfg = silent_config();
    cfg["integration_codex_subagents"] = true.into();
    cfg["integration_codex_announce_speaker"] = "on_change".into();
    cfg["integration_codex_announce_project"] = true.into();
    cfg["integration_claude_enabled"] = true.into();
    cfg["message_template"] = "{line}".into();
    fs::write(root.join("config"), cfg.to_string()).unwrap();
    let sessions = root.join(".codex/sessions");
    fs::create_dir_all(&sessions).unwrap();
    let a = sessions.join("rollout-00000000-0000-4000-8000-000000000101.jsonl");
    let b = sessions.join("rollout-00000000-0000-4000-8000-000000000102.jsonl");
    let cwd = root.join("private-parent").join("sample-project");
    let main = json!({"type":"session_meta","payload":{"cwd":cwd}});
    let child = json!({"type":"session_meta","payload":{"id":"child","cwd":cwd,
        "source":{"subagent":{"thread_spawn":{"agent_role":"reviewer","agent_nickname":"private name"}}}}});
    fs::write(&a, format!("{main}\n")).unwrap();
    fs::write(&b, format!("{child}\n")).unwrap();
    captured(root, &["start"]);
    let hooks = root.join(".codex/hooks");
    wait_until_ready(|| {
        fs::read_to_string(hooks.join("jarvis_line_watcher.log"))
            .unwrap_or_default()
            .matches("watch-add ")
            .count()
            == 2
    });
    let mut lines = String::new();
    for (path, text, expected) in [
        (&a, "First.", "Codex 1, sample project. First."),
        (&a, "Second.", "Second."),
        (&b, "Reviewed.", "Codex, reviewer 2. Reviewed."),
        (&a, "Done.", "Codex 1. Done."),
    ] {
        use io::Write;
        let mut output = fs::OpenOptions::new().append(true).open(path).unwrap();
        let record = json!({"type":"response_item","payload":{"type":"message","phase":"final_answer","role":"assistant","text":format!("Jarvis line: {text}")}});
        writeln!(output, "{record}").unwrap();
        lines.push_str(expected);
        lines.push('\n');
        wait_until_ready(|| {
            fs::read_to_string(root.join("sink"))
                .unwrap_or_default()
                .contains(text)
        });
        assert_eq!(fs::read_to_string(root.join("sink")).unwrap(), lines);
    }
    cfg["message_template"] = "{assistant} in {project}: {line}".into();
    fs::write(root.join("config"), cfg.to_string()).unwrap();
    claude_event(
        root,
        "Stop",
        json!({"session_id":"other","hook_event_name":"Stop","cwd":cwd,
        "last_assistant_message":"Jarvis line: Complete."}),
    );
    wait_until_ready(|| {
        fs::read_to_string(root.join("sink"))
            .unwrap_or_default()
            .contains("Complete.")
    });
    assert_eq!(
        fs::read_to_string(root.join("sink")).unwrap(),
        format!("{lines}Claude in sample project: Complete.\n")
    );
    assert!(!json!(decisions(root)).to_string().contains("private"));
}
