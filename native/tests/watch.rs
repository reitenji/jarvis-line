#![cfg(unix)]
use serde_json::{json, Value};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant, SystemTime};

struct Runtime(PathBuf);
impl Runtime {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir_all(root.path().join(".codex/sessions")).unwrap();
        fs::create_dir_all(root.path().join(".codex/hooks")).unwrap();
        Self(root.keep()) // Drop stops the watcher before removing its home.
    }
    fn cli(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_jarvis-line"))
            .args(args)
            .env_clear()
            .env("HOME", &self.0)
            .env("PATH", self.0.join("no-programs"))
            .output()
            .unwrap()
    }
    fn json(&self, file: &str) -> Value {
        fs::read(self.0.join(".codex/hooks").join(file))
            .ok()
            .and_then(|v| serde_json::from_slice(&v).ok())
            .unwrap_or(Value::Null)
    }
    fn hook(&self, payload: Value) -> Output {
        let mut child = Command::new(env!("CARGO_BIN_EXE_jarvis-line"))
            .args(["plugin-hook", "PermissionRequest"])
            .env_clear()
            .env("HOME", &self.0)
            .env("PATH", self.0.join("empty"))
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
        child.wait_with_output().unwrap()
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        let _ = self.cli(&["stop"]);
        let _ = fs::remove_dir_all(&self.0);
    }
}
#[track_caller]
fn wait(mut f: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(8);
    while !f() {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for native watcher"
        );
        std::thread::sleep(Duration::from_millis(30));
    }
}
fn append(path: &Path, line: &str) {
    let mut out = OpenOptions::new()
        .append(true)
        .create(true)
        .open(path)
        .unwrap();
    writeln!(out,"{}",json!({"type":"response_item","payload":{"type":"message","role":"assistant","phase":"final","content":format!("Private transcript body.\nJarvis line: {line}")}})).unwrap();
}

#[test]
fn update_handoff_respects_a_later_stop_and_never_changes_preferences() {
    let rt = Runtime::new();
    let state = ".jarvis_line_state.json";
    let file =
        rt.0.join(".codex/sessions/rollout-00000000-aaaa-aaaa-aaaa-000000000001.jsonl");
    append(&file, "old");
    let cfg = rt.0.join(".codex/hooks/jarvis_line_config.json");
    let prefs = json!({"tts":"piper","snooze_until_ms":4102444800000_i64}).to_string();
    fs::write(&cfg, &prefs).unwrap();
    let run = |args: &[&str]| {
        let out = rt.cli(args);
        assert!(out.status.success(), "{args:?}: {out:?}");
    };
    let pause = ["watcher", "--pause-for-update", env!("CARGO_PKG_VERSION")];
    let resume = ["watcher", "--resume-after-update"];
    run(&["start"]);
    wait(|| rt.json(state)["__watcher__"]["pid"].is_number());
    run(&pause);
    let inspect = rt.cli(&["setup", "inspect", "--json", "--with-status"]);
    let view: Value = serde_json::from_slice(&inspect.stdout).unwrap();
    assert_eq!(view["status"]["resume_update"], true);
    assert_eq!(view["current"]["snooze_until_ms"], 4102444800000_i64);
    run(&resume);
    wait(|| {
        rt.json(state)["__watcher__"]["pid"].is_number()
            && rt.json(state)["__runtime__"]["stopped"] == false
    });
    let pid = rt.json(state)["__watcher__"]["pid"].clone();
    run(&resume);
    assert_eq!(rt.json(state)["__watcher__"]["pid"], pid);
    run(&["watcher", "--pause-for-update", "9.0.0"]);
    run(&resume);
    assert_eq!(rt.json(state)["__runtime__"]["stopped"], true);
    run(&["watcher", "--rollback-update", "9.0.0"]);
    assert_eq!(rt.json(state)["__runtime__"]["stopped"], false);
    run(&pause);
    run(&pause);
    run(&resume);
    assert_eq!(rt.json(state)["__runtime__"]["stopped"], true);
    run(&["start"]);
    run(&pause);
    run(&["stop"]);
    run(&resume);
    run(&pause);
    run(&resume);
    assert_eq!(rt.json(state)["__runtime__"]["stopped"], true);
    assert_eq!(fs::read_to_string(cfg).unwrap(), prefs);
}

#[test]
fn two_live_sessions_resume_without_replaying_delivered_records() {
    let rt = Runtime::new();
    let state = ".jarvis_line_state.json";
    let queue = "jarvis_line_audio_queue.json";
    let dir = rt.0.join(".codex/sessions");
    let a = dir.join("rollout-00000000-aaaa-aaaa-aaaa-000000000001.jsonl");
    let b = dir.join("rollout-00000000-bbbb-bbbb-bbbb-000000000002.jsonl");
    append(&a, "old");
    append(&b, "old");
    // A live owned worker record prevents playback. This fixture inspects producer admission only.
    fs::write(rt.0.join(".codex/hooks").join(state),json!({"__audio_worker__":{"pid":std::process::id(),"instance":"test-consumer","mode":"audio","heartbeat_ts_ms":SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_millis()}}).to_string()).unwrap();
    assert!(rt.cli(&["start"]).status.success());
    wait(|| {
        rt.json(state)["__watch_offsets__"]
            .as_object()
            .is_some_and(|v| v.len() == 2)
    });
    append(&a, "first");
    append(&b, "second");
    wait(|| {
        rt.json(queue)["jobs"]
            .as_array()
            .is_some_and(|v| v.len() == 2)
    });
    let jobs = rt.json(queue)["jobs"].clone();
    assert!(jobs
        .as_array()
        .unwrap()
        .iter()
        .any(|j| j["jarvis_line"] == "first"
            && j["session_key"] == "codex:00000000-aaaa-aaaa-aaaa-000000000001"));
    assert!(jobs
        .as_array()
        .unwrap()
        .iter()
        .any(|j| j["jarvis_line"] == "second"
            && j["session_key"] == "codex:00000000-bbbb-bbbb-bbbb-000000000002"));
    assert!(!rt.json(state).to_string().contains("Private transcript"));
    let latest = "jarvis_line_latest_messages.json";
    let untouched =
        rt.json(latest)["sessions"]["codex:00000000-bbbb-bbbb-bbbb-000000000002"].clone();
    let partial=br#"{"type":"response_item","payload":{"type":"message","role":"assistant","phase":"final","content":"Jarvis line: across "#;
    OpenOptions::new()
        .append(true)
        .open(&a)
        .unwrap()
        .write_all(partial)
        .unwrap();
    assert!(rt.cli(&["stop"]).status.success());
    wait(|| rt.json(state)["__watcher__"].is_null());
    // Simulate a drained consumer that exited, including removal of its owned record.
    let mut s = rt.json(state);
    s.as_object_mut().unwrap().remove("__audio_worker__");
    fs::write(rt.0.join(".codex/hooks").join(state), s.to_string()).unwrap();
    fs::write(rt.0.join(".codex/hooks").join(queue), r#"{"jobs":[]}"#).unwrap();
    fs::write(
        rt.0.join(".codex/hooks/jarvis_line_config.json"),
        r#"{"speech_enabled":false}"#,
    )
    .unwrap();
    OpenOptions::new()
        .append(true)
        .open(&a)
        .unwrap()
        .write_all(b"restart\"}}\n")
        .unwrap();
    assert!(rt.cli(&["restart"]).status.success());
    wait(|| !rt.json(state)["__watcher__"].is_null());
    wait(|| {
        rt.json(latest)["sessions"]["codex:00000000-aaaa-aaaa-aaaa-000000000001"]["latest"]
            ["jarvis_line"]
            == "across restart"
    });
    assert_eq!(
        rt.json(latest)["sessions"]["codex:00000000-bbbb-bbbb-bbbb-000000000002"],
        untouched
    );
    assert_eq!(rt.json(queue)["jobs"], json!([]));
    assert!(rt.cli(&["stop"]).status.success());
    wait(|| rt.json(state)["__watcher__"].is_null());
}

#[test]
fn input_cancellation_and_permission_hooks_share_the_consumer_contract() {
    let rt = Runtime::new();
    let hooks = rt.0.join(".codex/hooks");
    let state = ".jarvis_line_state.json";
    let queue = "jarvis_line_audio_queue.json";
    let ts = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_millis();
    fs::write(hooks.join(state),json!({"__audio_worker__":{"pid":std::process::id(),"mode":"audio","instance":"fake-consumer","heartbeat_ts_ms":ts}}).to_string()).unwrap();
    fs::write(
        hooks.join("jarvis_line_config.json"),
        r#"{"attention_enabled":true}"#,
    )
    .unwrap();
    let id = "00000000-1111-2222-3333-000000000001";
    let path = rt.0.join(format!(".codex/sessions/rollout-{id}.jsonl"));
    let mut f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .unwrap();
    assert!(rt.cli(&["session-start"]).status.success());
    wait(|| {
        rt.json(state)["__watch_offsets__"]
            .as_object()
            .is_some_and(|m| m.len() == 1)
    });
    let ask = json!({"type":"response_item","payload":{"type":"function_call","name":"request_user_input","call_id":"abc","arguments":json!({"questions":[{"header":"Release","question":"token=private_fixture"}]}).to_string()}});
    writeln!(f, "{ask}").unwrap();
    wait(|| rt.json(queue)["jobs"][0]["attention_type"] == "input_required");
    let job = rt.json(queue)["jobs"][0].clone();
    assert_eq!(job["correlation_token"], "ba7816bf8f01cfea4141");
    assert_eq!(job["jarvis_line"], "Your input is needed: Release.");
    writeln!(f,"{}",json!({"type":"response_item","payload":{"type":"function_call_output","call_id":"unrelated"}})).unwrap();
    let end = f.metadata().unwrap().len();
    wait(|| {
        rt.json(state)["__watch_offsets__"]
            .as_object()
            .unwrap()
            .values()
            .any(|v| v["offset"] == end)
    });
    assert_eq!(rt.json(queue)["jobs"], json!([job]));
    writeln!(f,"{}",json!({"type":"response_item","payload":{"type":"function_call_output","call_id":"abc","output":"private_fixture"}})).unwrap();
    wait(|| rt.json(queue)["jobs"] == json!([]));
    use sha2::{Digest, Sha256};
    let cancel = hex::encode(Sha256::digest(format!(
        "codex:{id}\0input_required\0ba7816bf8f01cfea4141"
    )));
    assert!(rt.json(queue)["attention_cancellations"][&cancel[..24]].is_number());
    let mut permission = json!({"hook_event_name":"PermissionRequest","session_id":id,"tool_name":"Bash","tool_input":{"command":"git push origin private_fixture"},"approvals_reviewer":"auto_review"});
    assert!(rt.hook(permission.clone()).status.success());
    assert_eq!(rt.json(queue)["jobs"], json!([]));
    permission["approvals_reviewer"] = "user".into();
    let output = rt.hook(permission.clone());
    assert!(output.status.success() && output.stdout.is_empty() && output.stderr.is_empty());
    assert_eq!(
        rt.json(queue)["jobs"][0]["jarvis_line"],
        "Permission is needed to push changes to the remote repository."
    );
    let before = rt.json(queue);
    assert!(rt.hook(permission).status.success());
    assert_eq!(rt.json(queue), before);
    assert!(!before.to_string().contains("private_fixture"));
    assert!(rt.cli(&["stop"]).status.success());
    wait(|| rt.json(state)["__watcher__"].is_null());
}

#[test]
fn notify_uses_cached_final_only_for_an_unambiguous_session() {
    let rt = Runtime::new();
    let hooks = rt.0.join(".codex/hooks");
    let a = "00000000-aaaa-aaaa-aaaa-000000000001";
    let b = "00000000-bbbb-bbbb-bbbb-000000000002";
    let path = |id: &str| rt.0.join(format!("rollout-{id}.jsonl"));
    let key = format!("codex:{b}");
    let ts = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_millis();
    let owner = json!({"pid":std::process::id(),"instance":"test-consumer","heartbeat_ts_ms":ts,"mode":"audio"});
    fs::write(
        hooks.join(".jarvis_line_state.json"),
        json!({"__audio_worker__":owner,"__watcher__":owner}).to_string(),
    )
    .unwrap();
    fs::write(hooks.join("jarvis_line_latest_messages.json"), json!({"sessions":{(&key):{"latest_final":{"session_key":key,"phase":"final","jarvis_line":"Only B","updated_ts_ms":ts}}}}).to_string()).unwrap();
    let notify = |env_id: &str, mut v: Value| {
        v["type"] = "agent-turn-complete".into();
        let out = Command::new(env!("CARGO_BIN_EXE_jarvis-line"))
            .env_clear()
            .env("HOME", &rt.0)
            .env("PATH", "")
            .env("CODEX_THREAD_ID", env_id)
            .args(["notify", &v.to_string()])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    };
    let queue = "jarvis_line_audio_queue.json";
    for (env_id, v) in [
        (a, json!({"transcript_path":path(b)})),
        (a, json!({"thread-id":b})),
        (b, json!({"thread-id":b,"session_id":a})),
        (
            b,
            json!({"session":{"file":path(b)},"conversation":{"file":path(a)}}),
        ),
    ] {
        notify(env_id, v);
        assert!(
            rt.json(queue)["jobs"].is_null(),
            "ambiguous notification admitted"
        );
    }
    notify(
        b,
        json!({"session_id":b.to_uppercase(),"session":{"path":path(b)}}),
    );
    assert_eq!(rt.json(queue)["jobs"][0]["jarvis_line"], "Only B");
}

#[test]
fn native_emit_and_notify_deduplicate_through_the_same_state() {
    let rt = Runtime::new();
    let hooks = rt.0.join(".codex/hooks");
    fs::write(
        hooks.join("jarvis_line_config.json"),
        json!({
            "message_template":"{assistant} in {project}: {line}"
        })
        .to_string(),
    )
    .unwrap();
    let state = ".jarvis_line_state.json";
    let ts = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_millis();
    fs::write(hooks.join(state),json!({"__audio_worker__":{"pid":std::process::id(),"mode":"audio","instance":"test-consumer","heartbeat_ts_ms":ts}}).to_string()).unwrap();
    let id = "00000000-1111-2222-3333-000000000001";
    assert_eq!(
        rt.cli(&[
            "emit",
            "--source",
            "__runtime__",
            "--session",
            "x",
            "--phase",
            "final",
            "--line",
            "bad"
        ])
        .status
        .code(),
        Some(2)
    );
    let res = rt.cli(&[
        "emit",
        "--source",
        "codex",
        "--session",
        id,
        "--phase",
        "final",
        "--line",
        "Done.",
        "--text",
        "private_fixture",
    ]);
    assert!(res.status.success() && String::from_utf8_lossy(&res.stdout).contains("Queued"));
    let queue = rt.json("jarvis_line_audio_queue.json");
    assert_eq!(queue["jobs"][0]["jarvis_line"], "Codex: Done.");
    let notify = json!({"type":"agent-turn-complete","thread-id":id,"last-assistant-message":"Jarvis line: Done."});
    assert!(rt.cli(&["notify", &notify.to_string()]).status.success());
    assert_eq!(rt.json("jarvis_line_audio_queue.json"), queue);
    assert!(!rt
        .json("jarvis_line_latest_messages.json")
        .to_string()
        .contains("private_fixture"));
}

#[test]
fn irrelevant_records_share_a_heartbeat_checkpoint() {
    use std::os::unix::fs::MetadataExt;
    let rt = Runtime::new();
    let hooks = rt.0.join(".codex/hooks");
    let state = ".jarvis_line_state.json";
    fs::write(
        hooks.join("jarvis_line_config.json"),
        r#"{"speech_enabled":false}"#,
    )
    .unwrap();
    let key = "codex:00000000-1111-2222-3333-000000000001";
    let path =
        rt.0.join(".codex/sessions/rollout-00000000-1111-2222-3333-000000000001.jsonl");
    fs::write(&path, b"").unwrap();
    assert!(rt.cli(&["start"]).status.success());
    wait(|| {
        rt.json(state)["__watch_offsets__"]
            .as_object()
            .is_some_and(|v| !v.is_empty())
    });
    let mut last = hooks.join(state).metadata().unwrap().ino();
    let start = Instant::now();
    let lines=concat!(r#"{"type":"event_msg","payload":{"type":"token_count"}}"#,"\n",
        r#"{"type":"response_item","payload":{"type":"function_call_output","call_id":"ordinary-tool"}}"#,"\n").repeat(1024);
    fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap()
        .write_all(lines.as_bytes())
        .unwrap();
    append(&path, "barrier");
    let mut changes = 0;
    wait(|| {
        let current = hooks.join(state).metadata().unwrap().ino();
        if current != last {
            last = current;
            changes += 1;
        }
        rt.json("jarvis_line_latest_messages.json")["sessions"][key]["latest"]["jarvis_line"]
            == "barrier"
    });
    // Polling samples atomic state replacements; only heartbeats and the barrier should appear.
    assert!(
        changes <= 3 + start.elapsed().as_secs() * 2,
        "{changes} state changes"
    );
    assert!(rt.json("jarvis_line_audio_queue.json")["attention_cancellations"].is_null());
    let mut f = OpenOptions::new().append(true).open(&path).unwrap();
    writeln!(
        f,
        r#"{{"type":"event_msg","payload":{{"type":"token_count"}}}}"#
    )
    .unwrap();
    let end = f.metadata().unwrap().len();
    wait(|| {
        rt.json(state)["__watch_offsets__"]
            .as_object()
            .unwrap()
            .values()
            .any(|v| v["offset"] == end)
    });
    assert!(rt.cli(&["stop"]).status.success());
    wait(|| rt.json(state)["__watcher__"].is_null());
}
