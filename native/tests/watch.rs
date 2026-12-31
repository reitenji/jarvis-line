#![cfg(unix)]
mod support;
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
fn automatic_session_context_is_silent_and_only_the_assistant_reply_is_queued() {
    let rt = Runtime::new();
    let state = ".jarvis_line_state.json";
    let hooks = rt.0.join(".codex/hooks");
    let file =
        rt.0.join(".codex/sessions/rollout-00000000-aaaa-aaaa-aaaa-000000000001.jsonl");
    fs::write(
        hooks.join("jarvis_line_config.json"),
        json!({
            "integration_codex_instruction_mode":"automatic",
            "speech_profiles":[{"agent":"codex","language":"Turkish","pinned":true,"style":"Warm"}]
        })
        .to_string(),
    )
    .unwrap();
    let ts = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_millis();
    fs::write(hooks.join(state),json!({"__audio_worker__":{"pid":std::process::id(),"instance":"test-consumer","mode":"audio","heartbeat_ts_ms":ts}}).to_string()).unwrap();
    append(&file, "old");
    let out = rt.cli(&["session-start"]);
    let response: Value = serde_json::from_slice(&out.stdout).unwrap();
    let context = &response["hookSpecificOutput"]["additionalContext"];
    assert!(context.as_str().unwrap().contains("Turkish"));
    wait(|| {
        rt.json(state)["__watch_offsets__"]
            .as_object()
            .is_some_and(|v| v.len() == 1)
    });
    let mut stream = OpenOptions::new().append(true).open(&file).unwrap();
    writeln!(stream,"{}",json!({"type":"response_item","payload":{"type":"message","role":"developer","content":context}})).unwrap();
    append(&file, "Testler geçti.");
    let queue = "jarvis_line_audio_queue.json";
    wait(|| rt.json(queue)["jobs"][0]["jarvis_line"] == "Testler geçti.");
    assert_eq!(rt.json(queue)["jobs"].as_array().unwrap().len(), 1);
}

#[test]
fn listener_status_separates_a_user_stop_from_waiting_for_the_first_chat() {
    let rt = Runtime::new();
    let runtime = support::layout(&rt.0).runtime;
    let state = || {
        serde_json::from_slice::<Value>(&fs::read(runtime.join(".jarvis_line_state.json")).unwrap())
            .unwrap()
    };
    let status = || {
        let out = rt.cli(&["setup", "inspect", "--json", "--with-status"]);
        assert!(
            out.status.success(),
            "inspect failed ({}): {}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
        let snapshot: Value = serde_json::from_slice(&out.stdout).unwrap();
        snapshot["status"]["watcher"].clone()
    };
    assert_eq!(status()["stopped"], false);
    assert!(rt.cli(&["start"]).status.success());
    assert_eq!(status()["ok"], true);
    assert!(rt.cli(&["restart"]).status.success());
    assert!(state()["__runtime__"]["silence_before_ms"].is_null());
    assert!(rt.cli(&["stop"]).status.success());
    let stopped = status();
    assert_eq!(stopped["stopped"], true);
    assert_eq!(stopped["ok"], false);
    assert!(rt.cli(&["restart"]).status.success());
    assert!(state()["__runtime__"]["silence_before_ms"].is_number());
}

#[test]
fn resuming_skips_paused_replies_in_both_new_and_checkpointed_sessions() {
    let rt = Runtime::new();
    let state = ".jarvis_line_state.json";
    let latest = "jarvis_line_latest_messages.json";
    let ids = [
        "00000000-aaaa-aaaa-aaaa-000000000001",
        "00000000-bbbb-bbbb-bbbb-000000000002",
    ];
    let paths = ids.map(|id| rt.0.join(format!(".codex/sessions/rollout-{id}.jsonl")));
    fs::write(
        rt.0.join(".codex/hooks/jarvis_line_config.json"),
        r#"{"speech_enabled":false}"#,
    )
    .unwrap();
    fs::write(&paths[0], "{}\n").unwrap();
    let tracked = || {
        rt.json(state)["__watch_offsets__"]
            .as_object()
            .map_or(0, |m| m.len())
    };
    assert!(rt.cli(&["start"]).status.success());
    wait(|| tracked() == 1);
    assert!(rt.cli(&["stop"]).status.success());
    wait(|| rt.json(state)["__watcher__"].is_null());
    let stamp = Command::new("/bin/date")
        .args(["-u", "+%Y-%m-%dT%H:%M:%SZ"])
        .output()
        .unwrap();
    assert!(stamp.status.success());
    let stamp = std::str::from_utf8(&stamp.stdout).unwrap().trim();
    let record = json!({"timestamp":stamp,"type":"response_item","payload":{
        "type":"message","role":"assistant","phase":"final","content":"Jarvis line: While paused."}});
    for p in &paths {
        let mut file = OpenOptions::new()
            .append(true)
            .create(true)
            .open(p)
            .unwrap();
        writeln!(file, "{record}").unwrap();
    }
    assert!(rt.cli(&["start"]).status.success());
    wait(|| tracked() == 2);
    let caught_up = || {
        let snapshot = rt.json(state);
        let offsets = snapshot["__watch_offsets__"].as_object().unwrap();
        paths.iter().all(|path| {
            offsets
                .values()
                .any(|v| v["offset"] == path.metadata().unwrap().len())
        })
    };
    wait(caught_up);
    assert!(!rt.json(latest).to_string().contains("While paused."));
    // A write from the stopped interval can also reach an already open file late.
    let mut file = OpenOptions::new().append(true).open(&paths[1]).unwrap();
    writeln!(file, "{record}").unwrap();
    let delayed = json!({"hook_event_name":"Stop","session_id":ids[0],"timestamp":stamp,
        "last_assistant_message":"Jarvis line: Delayed hook."});
    assert!(rt.cli(&["notify", &delayed.to_string()]).status.success());
    wait(caught_up);
    assert!(!rt.json(latest).to_string().contains("While paused."));
    assert!(!rt.json(latest).to_string().contains("Delayed hook."));
    for id in &ids {
        assert!(rt.json(latest)["sessions"][format!("codex:{id}")].is_null());
    }
    append(&paths[0], "After resume.");
    wait(|| rt.json(latest)["sessions"][format!("codex:{}", ids[0])]["latest"]["muted"] == true);
    assert!(!rt.json(latest).to_string().contains("After resume."));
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
    fs::write(rt.0.join(".codex/hooks/jarvis_line_config.json"),
        r#"{"tts":"command","command":["/usr/bin/true","{text}"],"warm_tts":false,"final_chime_enabled":false,"fallback_tts":null}"#).unwrap();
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
    // An update, unlike a user stop, keeps the in-flight record eligible.
    assert!(rt
        .cli(&["watcher", "--pause-for-update", env!("CARGO_PKG_VERSION")])
        .status
        .success());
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
    assert!(rt
        .cli(&["watcher", "--resume-after-update"])
        .status
        .success());
    wait(|| !rt.json(state)["__watcher__"].is_null());
    wait(|| {
        rt.json(latest)["sessions"]["codex:00000000-aaaa-aaaa-aaaa-000000000001"]["latest"]["muted"]
            == true
    });
    let cached = rt.json(latest);
    assert_eq!(
        cached["sessions"]["codex:00000000-aaaa-aaaa-aaaa-000000000001"]["latest_final"]["muted"],
        true
    );
    assert!(!cached.to_string().contains("across restart"));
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
    let full = format!(
        "{}Choose a voice?",
        "Check your previous selection. ".repeat(12)
    );
    let ask = json!({"type":"response_item","payload":{"type":"function_call","name":"request_user_input_async","call_id":"call_qa","arguments":json!({"questions":[{"title":full,"options":["private_fixture"]}]}).to_string()}});
    let ack = json!({"type":"response_item","payload":{"type":"function_call_output","call_id":"call_qa","output":"{\"accepted\":true}"}});
    writeln!(f, "{ask}\n{ack}").unwrap();
    let end = f.metadata().unwrap().len();
    wait(|| {
        rt.json(state)["__watch_offsets__"]
            .as_object()
            .unwrap()
            .values()
            .any(|v| v["offset"] == end)
    });
    assert_eq!(
        rt.json(queue)["jobs"][0]["jarvis_line"],
        format!("Your input is needed: {full}")
    );
    let answers = json!([{"questionItemId":json!(["request_user_input_async","call_qa",0]).to_string(),"answer":"private_fixture"}]);
    let reply = format!(
        "<send_user_message_question_reply>\n{answers}\n</send_user_message_question_reply>"
    );
    writeln!(f,"{}",json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":reply}]}})).unwrap();
    wait(|| rt.json(queue)["jobs"] == json!([]));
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
fn notify_never_replays_a_cached_final_across_worker_restarts() {
    let rt = Runtime::new();
    let sink = rt.0.join("spoken");
    fs::write(
        rt.0.join(".codex/hooks/jarvis_line_config.json"),
        json!({
            "tts":"command","fallback_tts":null,"final_chime_enabled":false,"warm_tts":false,
            "command":["/bin/sh","-c",r#"printf '%s\n' "$2" >> "$1""#,"sink",sink,"{text}"],
            "audio_worker_idle_exit_seconds":0.05, "integration_codex_speak_mode":"final_only",
            "dedupe_window_seconds":0,"repeat_window_seconds":0
        })
        .to_string(),
    )
    .unwrap();
    let a = "00000000-aaaa-aaaa-aaaa-000000000001";
    let b = "00000000-bbbb-bbbb-bbbb-000000000002";
    let send = |id: &str, turn: &str, mut event: Value| {
        event["type"] = "agent-turn-complete".into();
        event["thread-id"] = id.into();
        event["turn-id"] = turn.into();
        let out = rt.cli(&["notify", &event.to_string()]);
        assert!(out.status.success(), "{out:?}");
    };
    let latest = "jarvis_line_latest_messages.json";
    let queue = "jarvis_line_audio_queue.json";
    let idle = || rt.json(".jarvis_line_state.json")["__audio_worker__"].is_null();
    for (i, (id, turn)) in [(a, "first"), (b, "first"), (a, "second")]
        .into_iter()
        .enumerate()
    {
        send(
            id,
            turn,
            json!({"last-assistant-message":"Jarvis line: Done."}),
        );
        wait(idle);
        let expected = "Done.\n".repeat(i + 1);
        assert_eq!(fs::read_to_string(&sink).unwrap(), expected);
        let cache = rt.json(latest);
        assert!(
            cache["sessions"][format!("codex:{id}")]["latest_final"]["updated_ts_ms"].is_number()
        );
        let before = rt.json(queue);
        for event in [
            json!({"phase":"commentary"}),
            json!({}),
            json!({"phase":"final"}),
        ] {
            send(id, turn, event);
            wait(idle);
            assert_eq!(
                fs::read_to_string(&sink).unwrap(),
                expected,
                "cached final replayed"
            );
            assert_eq!(
                rt.json(latest),
                cache,
                "a bodyless notice refreshed the cache"
            );
            assert_eq!(rt.json(queue), before, "a bodyless notice published a job");
        }
    }
}

#[test]
fn notify_requires_a_marked_answer_and_an_unambiguous_session() {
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
    for (env_id, mut event) in [
        (a, json!({"transcript_path":path(b)})),
        (a, json!({"thread-id":b})),
        (b, json!({"thread-id":b,"session_id":a})),
        (
            b,
            json!({"session":{"file":path(b)},"conversation":{"file":path(a)}}),
        ),
    ] {
        event["last-assistant-message"] = "Jarvis line: Wrong session.".into();
        notify(env_id, event);
        assert!(
            rt.json(queue)["jobs"].is_null(),
            "ambiguous notification admitted"
        );
    }
    // A session match alone cannot prove that the cached answer belongs to a new turn.
    for payload in [
        json!({"thread-id":b,"last-assistant-message":"Done.","content":[{"type":"input_text","text":"Jarvis line: Example."}]}),
        json!({"thread-id":b,"content":[{"type":"input_text","text":"Jarvis line: Example."}]}),
        json!({"thread-id":b,"last-assistant-message":""}),
        json!({"thread-id":b,"phase":"final","message_phase":"commentary","last-assistant-message":"Jarvis line: Conflict."}),
        json!({"session_id":b.to_uppercase(),"session":{"path":path(b)}}),
        json!({"thread-id":b,"phase":"commentary","last-assistant-message":"Jarvis line: Progress."}),
        json!({"thread-id":b,"message_phase":"commentary","last-assistant-message":"Jarvis line: Progress."}),
        json!({"thread-id":b,"message":{"role":"user","text":"Jarvis line: Example."}}),
    ] {
        notify(b, payload);
        assert!(
            rt.json(queue)["jobs"].is_null(),
            "unexpected job {:?}",
            rt.json(queue)["jobs"]
        );
    }
    notify(
        b,
        json!({"session_id":b.to_uppercase(),"session":{"path":path(b)},
            "last-assistant-message":"Jarvis line: New B."}),
    );
    assert_eq!(rt.json(queue)["jobs"][0]["jarvis_line"], "New B.");
}

#[test]
fn codex_stop_and_turn_complete_share_only_the_marked_summary() {
    let rt = Runtime::new();
    let hooks = rt.0.join(".codex/hooks");
    fs::write(
        hooks.join("jarvis_line_config.json"),
        json!({"speak_without_prefix":true,"dedupe_window_seconds":10}).to_string(),
    )
    .unwrap();
    let owner = json!({"pid":std::process::id(),"instance":"test-consumer","heartbeat_ts_ms":SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_millis(),"mode":"audio"});
    fs::write(
        hooks.join(".jarvis_line_state.json"),
        json!({"__audio_worker__":owner,"__watcher__":owner}).to_string(),
    )
    .unwrap();
    let id = "00000000-1111-2222-3333-000000000001";
    let body = "Private words stay here.\nJarvis line: The tests passed.";
    let notify = |v: Value| {
        assert!(rt.cli(&["notify", &v.to_string()]).status.success());
    };
    let queue = "jarvis_line_audio_queue.json";
    for bad in [
        json!({"hook_event_name":"Stop","session_id":id,"message":"Wrong field."}),
        json!({"hook_event_name":"Stop","session_id":id,"last_assistant_message":body,"agent_id":"child"}),
        json!({"hook_event_name":"Stop","session_id":id,"last_assistant_message":body,"thread-id":"00000000-1111-2222-3333-000000000002"}),
        json!({"hook_event_name":"PreToolUse","session_id":id,"last_assistant_message":body}),
    ] {
        notify(bad);
    }
    assert!(rt.json(queue)["jobs"].is_null());
    notify(
        json!({"hook_event_name":"Stop","session_id":id,"last_assistant_message":"An ordinary answer."}),
    );
    assert!(rt.json(queue)["jobs"].is_null());
    let stop = json!({"hook_event_name":"Stop","session_id":id,"last_assistant_message":body});
    notify(stop.clone());
    let first = rt.json(queue);
    assert_eq!(first["jobs"][0]["jarvis_line"], "The tests passed.");
    assert!(!first.to_string().contains("Private"));
    notify(json!({"type":"agent-turn-complete","thread-id":id,"last-assistant-message":body}));
    notify(stop);
    assert_eq!(rt.json(queue), first);

    // The consumer is parked. Neither the Stop mirror nor malformed aliases
    // may replace a pending final or refresh its cache with different words.
    notify(
        json!({"type":"agent-turn-complete","thread-id":id,"turn-id":"private-turn",
        "last-assistant-message":"Jarvis line: Pending."}),
    );
    let latest = "jarvis_line_latest_messages.json";
    let pending = rt.json(queue);
    let cached = rt.json(latest);
    assert_eq!(pending["jobs"][0]["jarvis_line"], "Pending.");
    for record in [&pending, &cached, &rt.json(".jarvis_line_state.json")] {
        assert!(!record.to_string().contains("private-turn"));
    }
    for event in [
        json!({"hook_event_name":"Stop","session_id":id,"turn_id":"private-turn",
            "phase":"final","last_assistant_message":"Jarvis line: Changed."}),
        json!({"type":"agent-turn-complete","thread-id":id,"turn-id":"other","turnId":"conflict",
            "last-assistant-message":"Jarvis line: Changed."}),
        json!({"type":"agent-turn-complete","thread-id":id,"turn-id":" ",
            "last-assistant-message":"Jarvis line: Changed."}),
    ] {
        notify(event);
        assert_eq!(rt.json(queue), pending);
        assert_eq!(rt.json(latest), cached);
    }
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
fn idle_watcher_recovers_a_queue_before_its_next_persisted_heartbeat() {
    let rt = Runtime::new();
    let hooks = rt.0.join(".codex/hooks");
    let state = ".jarvis_line_state.json";
    let queue = "jarvis_line_audio_queue.json";
    let path =
        rt.0.join(".codex/sessions/rollout-00000000-1111-2222-3333-000000000001.jsonl");
    fs::write(&path, b"").unwrap();
    fs::write(
        hooks.join(state),
        br#"{"__watch_offsets__":{"expired":{"updated_ts_ms":0}}}"#,
    )
    .unwrap();
    fs::write(
        hooks.join("jarvis_line_config.json"),
        br#"{"tts":"command","command":["/usr/bin/true"],"warm_tts":false,"final_chime_enabled":false}"#,
    )
    .unwrap();
    assert!(rt.cli(&["start"]).status.success());
    wait(|| {
        let s = rt.json(state);
        s["__watcher__"]["heartbeat_ts_ms"].is_number()
            && s["__watch_offsets__"]["expired"].is_null()
    });
    let beat = rt.json(state)["__watcher__"]["heartbeat_ts_ms"]
        .as_i64()
        .unwrap();
    // An expired job has no audible side effects and must still wake the
    // recovery path on the next maintenance pass, not at the next heartbeat.
    fs::write(
        hooks.join(queue),
        br#"{"jobs":[{"enqueued_ts_ms":1,"expires_ts_ms":2}]}"#,
    )
    .unwrap();
    wait(|| rt.json(queue)["jobs"] == json!([]));
    assert_eq!(rt.json(state)["__watcher__"]["heartbeat_ts_ms"], beat);
    assert!(rt.cli(&["stop"]).status.success());
    wait(|| {
        let s = rt.json(state);
        s["__watcher__"].is_null() && s["__audio_worker__"].is_null()
    });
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
        let cache = rt.json("jarvis_line_latest_messages.json");
        assert!(!cache.to_string().contains("barrier"));
        cache["sessions"][key]["latest"]["muted"] == true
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

#[test]
fn only_real_marked_finals_verify_delivery_and_stale_or_failed_audio_does_not() {
    let rt = Runtime::new();
    let hooks = rt.0.join(".codex/hooks");
    let path =
        rt.0.join(".codex/sessions/rollout-00000000-aaaa-aaaa-aaaa-000000000001.jsonl");
    let sink = rt.0.join("recorded");
    let mut cfg = json!({"tts":"command","command":["/bin/sh","-c",r#"printf '%s\n' "$2" >> "$1""#,"sink",sink,"{text}"],
        "speak_mode":"final_only","speech_enabled":true,"fallback_tts":null,"final_chime_enabled":false,
        "repeat_window_seconds":30,"warm_tts":false});
    let write = |cfg: &Value| {
        let tmp = hooks.join("new-config");
        fs::write(&tmp, cfg.to_string()).unwrap();
        fs::rename(tmp, hooks.join("jarvis_line_config.json")).unwrap();
    };
    write(&cfg);
    let state = || rt.json(".jarvis_line_state.json");
    let reported = || {
        let out = rt.cli(&["setup", "inspect", "--json", "--with-status"]);
        assert!(out.status.success(), "{out:?}");
        let result: Value = serde_json::from_slice(&out.stdout).unwrap();
        result["status"]["speech_hooks"]["codex"].clone()
    };
    let caught_up = || {
        state()["__watch_offsets__"]
            .as_object()
            .is_some_and(|entries| {
                entries
                    .values()
                    .any(|v| v["offset"] == path.metadata().unwrap().len())
            })
    };
    fs::write(&path, "{}\n").unwrap();
    assert!(rt.cli(&["start"]).status.success());
    wait(caught_up);
    let unmarked = json!({"type":"response_item","payload":{"type":"message","role":"assistant","phase":"final_answer","content":"Silent reply."}});
    writeln!(
        OpenOptions::new().append(true).open(&path).unwrap(),
        "{unmarked}"
    )
    .unwrap();
    wait(caught_up);
    assert!(!sink.exists());
    assert!(reported()["outcome"].is_null());
    append(&path, "First summary.");
    wait(|| state()["__speech_hooks__"]["codex"]["outcome"] == "completed");
    let confirmed = reported();
    assert_eq!(confirmed["outcome"], "completed");
    append(&path, "First summary.");
    wait(caught_up);
    assert_eq!(reported(), confirmed);
    assert_eq!(fs::read_to_string(&sink).unwrap(), "First summary.\n");
    cfg["output_device"] = "missing-output-fixture".into();
    write(&cfg);
    append(&path, "Unavailable output.");
    wait(|| state()["__speech_hooks__"]["codex"]["outcome"] == "device_unavailable");
    assert_eq!(reported()["outcome"], "device_unavailable");
    assert!(rt.cli(&["stop"]).status.success());
    wait(|| state()["__watcher__"].is_null());
    cfg["output_device"] = "".into();
    write(&cfg);
    append(&path, "While stopped.");
    assert!(rt.cli(&["start"]).status.success());
    wait(caught_up);
    assert!(reported()["outcome"].is_null());
    append(&path, "After restart.");
    wait(|| state()["__speech_hooks__"]["codex"]["outcome"] == "completed");
    assert_eq!(reported()["outcome"], "completed");
    assert_eq!(
        fs::read_to_string(sink).unwrap(),
        "First summary.\nAfter restart.\n"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn stop_speaking_cancels_current_and_pending_work_without_owning_preferences() {
    use std::os::unix::fs::{symlink, MetadataExt};
    let rt = Runtime::new();
    let hooks = rt.0.join(".codex/hooks");
    let stream =
        rt.0.join(".codex/sessions/rollout-00000000-aaaa-aaaa-aaaa-000000000010.jsonl");
    fs::write(&stream, "{}\n").unwrap();
    let dir = rt.0.join("Library/Application Support/Jarvis Line");
    fs::create_dir_all(&dir).unwrap();
    let meta = dir.metadata().unwrap();
    let marker = dir.join(".app-owned-settings.json");
    let record = json!({"created":true, "directory": format!("{}:{}:directory",meta.dev()+1,meta.ino()), "files":{}});
    fs::write(&marker, record.to_string()).unwrap();
    let sink = rt.0.join("attempted");
    let config = dir.join("config.json");
    let cfg = json!({"tts":"command","speak_mode":"final_only","final_chime_enabled":false,"fallback_tts":null,
        "command":["/bin/sh","-c",r#"printf '%s\n' "$2" >> "$1"; if [ "$2" = "First." ]; then exec /bin/sleep 15; fi"#,"sink",sink,"{text}"]});
    fs::write(&config, cfg.to_string()).unwrap();
    let alias = hooks.join("jarvis_line_config.json");
    symlink(&config, &alias).unwrap();
    let verify_guard = || {
        let out = rt.cli(&["config", "set", "custom_probe", "81"]);
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("ownership"));
    };
    verify_guard();
    // A broken receipt must not launch speech. Stop remains usable even here.
    assert!(rt.cli(&["watcher", "--stop-speaking"]).status.success());
    assert!(!rt.cli(&["config", "get"]).status.success());
    assert!(!sink.exists());
    // From here exercise cancellation with a valid but unclaimed user file.
    let unowned = json!({"created":false, "directory": format!("{}:{}:directory",meta.dev(),meta.ino()),"files":{}});
    fs::write(&marker, unowned.to_string()).unwrap();
    let state = || rt.json(".jarvis_line_state.json");
    let caught = || {
        state()["__watch_offsets__"].as_object().is_some_and(|m| {
            m.values()
                .any(|v| v["offset"] == stream.metadata().unwrap().len())
        })
    };
    assert!(rt.cli(&["start"]).status.success());
    wait(caught);
    let watcher = state()["__watcher__"]["instance"].clone();
    append(&stream, "First.");
    wait(|| sink.exists());
    append(&stream, "Already queued.");
    wait(|| {
        rt.json("jarvis_line_audio_queue.json")["jobs"]
            .as_array()
            .is_some_and(|q| !q.is_empty())
    });
    let stamp = Command::new("/bin/date")
        .args(["-u", "+%Y-%m-%dT%H:%M:%SZ"])
        .output()
        .unwrap();
    let stop = rt.cli(&["watcher", "--stop-speaking"]);
    assert!(
        stop.status.success(),
        "{}",
        String::from_utf8_lossy(&stop.stderr)
    );
    let change: Value = serde_json::from_slice(&stop.stdout).unwrap();
    assert!(change["silence_before_ms"].as_i64().unwrap() > 0);
    assert_eq!(
        change["silence_before_ms"],
        state()["__runtime__"]["silence_before_ms"]
    );
    wait(|| state()["__speech_hooks__"]["codex"]["outcome"] == "cancelled");
    assert!(!hooks.join(".jarvis-speaking").exists());
    let record_at_stop = json!({"timestamp":std::str::from_utf8(&stamp.stdout).unwrap().trim(),"type":"response_item","payload":{
        "type":"message","role":"assistant","phase":"final","content":"Jarvis line: Arrived late."}});
    writeln!(
        OpenOptions::new().append(true).open(&stream).unwrap(),
        "{record_at_stop}"
    )
    .unwrap();
    append(&stream, "Afterwards.");
    wait(|| caught() && state()["__speech_hooks__"]["codex"]["outcome"] == "completed");
    assert_eq!(fs::read_to_string(&sink).unwrap(), "First.\nAfterwards.\n");
    assert_eq!(state()["__watcher__"]["instance"], watcher);
    assert_eq!(fs::read_to_string(&marker).unwrap(), unowned.to_string());
    fs::write(&marker, record.to_string()).unwrap();
    verify_guard();
    assert_eq!(fs::read_to_string(marker).unwrap(), record.to_string());
    assert_eq!(fs::read_to_string(&config).unwrap(), cfg.to_string());
    assert_eq!(fs::read_link(alias).unwrap(), config);
}

#[test]
fn stop_speaking_interrupts_a_preview_without_starting_a_listener() {
    let rt = Runtime::new();
    let hooks = rt.0.join(".codex/hooks");
    let started = rt.0.join("preview");
    let config = hooks.join("jarvis_line_config.json");
    let cfg = json!({"tts":"command","fallback_tts":null,
        "command":["/bin/sh","-c",r#"echo started > "$1"; exec /bin/sleep 10"#,"preview",started,"{text}"]});
    fs::write(&config, cfg.to_string()).unwrap();
    let mut preview = Command::new(env!("CARGO_BIN_EXE_jarvis-line"))
        .args(["tts", "test", "--text", "Preview only."])
        .env_clear()
        .env("HOME", &rt.0)
        .env("PATH", rt.0.join("empty"))
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    wait(|| started.exists());
    assert!(rt.cli(&["watcher", "--stop-speaking"]).status.success());
    wait(|| preview.try_wait().unwrap().is_some());
    let result = preview.wait_with_output().unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("stopped"));
    assert!(!hooks.join(".jarvis-speaking").exists());
    assert!(rt.json(".jarvis_line_state.json")["__watcher__"].is_null());
    assert_eq!(fs::read_to_string(config).unwrap(), cfg.to_string());
}

#[test]
fn late_codex_header_gates_children_on_start_restart_and_stop() {
    use std::os::unix::fs::MetadataExt;
    let rt = Runtime::new();
    let hooks = rt.0.join(".codex/hooks");
    let sink = rt.0.join("spoken");
    let configure = |children: bool| {
        let cfg = json!({"tts":"command","final_chime_enabled":false,"fallback_tts":null,
            "command":["/bin/sh","-c",r#"printf '%s\n' "$2" >> "$1""#,"silent",sink,"{text}"],
            "integration_codex_subagents":children,"dedupe_window_seconds":0});
        fs::write(hooks.join("pending"), cfg.to_string()).unwrap();
        fs::rename(hooks.join("pending"), hooks.join("jarvis_line_config.json")).unwrap();
    };
    let session = |id: &str, source: &str| {
        let file = rt.0.join(format!(".codex/sessions/rollout-{id}.jsonl"));
        let header = json!({"type":"session_meta","payload":{"id":id,"source":source}});
        let blank = json!({"type":"session_meta","payload":{"id":id,"source":"   "}});
        let null = json!({"type":"session_meta","payload":{"id":id,"source":{"subagent":null}}});
        fs::write(&file, format!("\n{{}}\n{blank}\n{null}\n{header}\n")).unwrap();
        file
    };
    let id = "00000000-1111-2222-3333-000000000003";
    let child = session(id, "subagent");
    let late_id = "00000000-1111-2222-3333-000000000004";
    let late =
        rt.0.join(format!(".codex/sessions/rollout-{late_id}.jsonl"));
    let old = json!({"type":"response_item","payload":{"role":"assistant","type":"message","phase":"final"}});
    let header = json!({"type":"session_meta","payload":{"id":late_id,"source":"subagent"}});
    fs::write(&late, format!("{old}\n{}{header}\n", "{}\n".repeat(127))).unwrap();
    let main = session("00000000-1111-2222-3333-000000000001", "cli");
    let state = || rt.json(".jarvis_line_state.json");
    let caught = || {
        state()["__watch_offsets__"].as_object().is_some_and(|m| {
            [&main, &child].iter().all(|path| {
                let meta = path.metadata().unwrap();
                m.values()
                    .any(|v| v["ino"] == meta.ino() && v["offset"] == meta.len())
            })
        })
    };
    let spoken = || fs::read_to_string(&sink).unwrap_or_default();
    configure(false);
    let mut previous = Value::Null;
    for (cmd, text) in [("start", "Muted first."), ("restart", "Muted later.")] {
        assert!(rt.cli(&[cmd]).status.success());
        wait(|| {
            caught()
                && state()["__watcher__"]["instance"].is_string()
                && state()["__watcher__"]["instance"] != previous
        });
        previous = state()["__watcher__"]["instance"].clone();
        append(&late, text);
        append(&child, text);
        wait(caught);
        for session_id in [id, late_id] {
            let stop = json!({"hook_event_name":"Stop","session_id":session_id,"last_assistant_message":"Jarvis line: Muted hook."});
            assert!(rt.cli(&["notify", &stop.to_string()]).status.success());
        }
        assert!(!rt
            .json("jarvis_line_latest_messages.json")
            .to_string()
            .contains("Muted"));
        assert!(rt.json("jarvis_line_audio_queue.json")["jobs"]
            .as_array()
            .is_none_or(Vec::is_empty));
        assert!(spoken().is_empty());
    }
    append(&main, "Main.");
    wait(|| caught() && spoken().contains("Main."));
    configure(true);
    append(&child, "Allowed.");
    wait(|| caught() && spoken().contains("Allowed."));
    assert_eq!(spoken(), "Main.\nAllowed.\n");
    assert_eq!(state()[format!("codex:{id}")]["last_subagent"], true);
}

#[test]
fn codex_internal_mail_is_never_a_parent_reply_and_live_toggles_apply_per_session() {
    two_chats(false);
}
#[test]
fn migrated_chats_do_not_cross_play_or_duplicate_and_exclude_old_consumers() {
    two_chats(true);
}
fn two_chats(migrated: bool) {
    use std::os::unix::fs::MetadataExt;
    let rt = Runtime::new();
    let old = rt.0.join(".codex/hooks");
    let layout = support::layout(&rt.0);
    let hooks = if migrated {
        layout.runtime.clone()
    } else {
        old.clone()
    };
    let config = if migrated {
        layout.settings()
    } else {
        old.join("jarvis_line_config.json")
    };
    if migrated {
        fs::write(
            old.join("jarvis_line_config.json"),
            br#"{"tts":"system","speech_enabled":false}"#,
        )
        .unwrap();
        let o = rt.cli(&["storage", "migrate", "--preview"]);
        let preview: Value = serde_json::from_slice(&o.stdout).unwrap();
        let result = rt.cli(&[
            "storage",
            "migrate",
            "--apply",
            preview["proof"].as_str().unwrap(),
        ]);
        assert!(result.status.success(), "{result:?}");
    }
    let read = |file: &str| {
        fs::read(hooks.join(file))
            .ok()
            .and_then(|v| serde_json::from_slice::<Value>(&v).ok())
            .unwrap_or_default()
    };
    let sessions = rt.0.join(".codex/sessions");
    let sink = rt.0.join("spoken");
    let configure = |mode: &str, children: bool| {
        let cfg = json!({"tts":"command","final_chime_enabled":false,"fallback_tts":null,
            "command":["/bin/sh","-c",r#"printf '%s\n' "$2" >> "$1""#,"silent",sink,"{text}"],
            "integration_codex_speak_mode":mode,"integration_codex_subagents":children,"dedupe_window_seconds":0});
        fs::write(hooks.join("pending"), cfg.to_string()).unwrap();
        fs::rename(hooks.join("pending"), &config).unwrap();
    };
    let log = |n, source: Value| {
        let id = format!("00000000-1111-2222-3333-{n:012}");
        let path = sessions.join(format!("rollout-{id}.jsonl"));
        fs::write(
            &path,
            format!(
                "{}\n",
                json!({"type":"session_meta","payload":{"id":id,"source":source}})
            ),
        )
        .unwrap();
        path
    };
    let a = log(1, json!("vscode"));
    let b = log(2, json!("vscode"));
    let child = log(
        3,
        json!({"subagent":{"thread_spawn":{"parent_thread_id":"00000000-1111-2222-3333-000000000001"}}}),
    );
    let row = |file: &Path, record: Value| {
        writeln!(
            OpenOptions::new().append(true).open(file).unwrap(),
            "{record}"
        )
        .unwrap()
    };
    let reply = |file: &Path, phase: &str, text: &str| {
        row(
            file,
            json!({"type":"response_item","payload":{
        "type":"message","role":"assistant","phase":phase,"content":[{"type":"output_text","text":text}]}}),
        )
    };
    let forwarded = json!({"type":"response_item","payload":{"type":"agent_message","author":"/root/helper","recipient":"/root",
        "content":[{"type":"input_text","text":"Message Type: FINAL_ANSWER\nTask name: /root\nSender: /root/helper\nPayload:\nJarvis line: Internal only."}]}});
    let state = || read(".jarvis_line_state.json");
    let caught = || {
        state()["__watch_offsets__"].as_object().is_some_and(|m| {
            [&a, &b, &child].iter().all(|f| {
                let s = f.metadata().unwrap();
                m.values()
                    .any(|p| p["ino"] == s.ino() && p["offset"] == s.len())
            })
        })
    };
    let spoken = || {
        let mut lines: Vec<String> = fs::read_to_string(&sink)
            .unwrap_or_default()
            .lines()
            .map(String::from)
            .collect();
        lines.sort();
        lines
    };
    configure("final_only", false);
    assert!(rt.cli(&["start"]).status.success());
    wait(caught);
    let watcher = state()["__watcher__"]["instance"].clone();
    if migrated {
        let lock = fs::File::open(old.join(".jarvis_line.lock")).unwrap();
        assert!(lock.try_lock().is_err(), "legacy watcher could start");
        assert!(!rt
            .cli(&["storage", "rollback", "--preview"])
            .status
            .success());
    }
    row(&a, forwarded.clone());
    reply(&b, "commentary", "Jarvis line: Muted progress.");
    reply(&a, "commentary", "Plain status.");
    reply(&b, "final_answer", "Wrong line: No marker.");
    reply(&a, "final_answer", "Plain reply.");
    append(&child, "Muted child.");
    wait(caught);
    assert!(spoken().is_empty());
    assert!(state()["__speech_hooks__"]["codex"]["outcome"].is_null());
    assert!(read("jarvis_line_audio_queue.json")["jobs"]
        .as_array()
        .is_none_or(Vec::is_empty));
    assert!(!read("jarvis_line_latest_messages.json")
        .to_string()
        .contains("Internal only."));
    row(
        &a,
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"one"}}),
    );
    append(&a, "Parent A.");
    append(&b, "Parent B.");
    wait(|| caught() && spoken().len() >= 2);
    // A completion mirror is the same turn, independent of the user's debounce.
    let complete = |id: &str| {
        row(
            &a,
            json!({"type":"event_msg","payload":{"type":"task_complete","turn_id":id,"last_agent_message":"Jarvis line: Parent A."}}),
        )
    };
    complete("one");
    wait(caught);
    assert_eq!(spoken(), ["Parent A.", "Parent B."]);
    row(
        &a,
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"two"}}),
    );
    complete("two");
    wait(|| caught() && spoken().len() >= 3);
    assert_eq!(spoken(), ["Parent A.", "Parent A.", "Parent B."]);
    configure("commentary_and_final", true);
    row(&b, forwarded);
    append(&child, "Child.");
    reply(&a, "commentary", "Jarvis line: Progress.");
    wait(|| caught() && spoken().len() >= 5);
    configure("final_only", false);
    append(&child, "Off again.");
    reply(&b, "commentary", "Jarvis line: Off again.");
    wait(caught);
    assert_eq!(
        spoken(),
        ["Child.", "Parent A.", "Parent A.", "Parent B.", "Progress."]
    );
    assert_eq!(state()["__watcher__"]["instance"], watcher);
    if migrated {
        assert!(layout.logs.join("jarvis_line_trace.jsonl").is_file());
        for n in [
            "jarvis_line_audio_queue.json",
            "jarvis_line_trace.jsonl",
            "jarvis_line_latest_messages.json",
        ] {
            assert!(!old.join(n).exists())
        }
        assert!(!hooks.join("jarvis_line_trace.jsonl").exists());
        assert!(rt.cli(&["stop"]).status.success());
    }
}

#[test]
fn a_late_completion_after_watcher_restart_does_not_repeat_the_final() {
    restart_with_mirror(false);
}

#[test]
fn a_mirrored_final_after_restart_keeps_its_turn_without_storing_raw_ids() {
    restart_with_mirror(true);
}

fn restart_with_mirror(with_turn: bool) {
    let rt = Runtime::new();
    let hooks = rt.0.join(".codex/hooks");
    let path =
        rt.0.join(".codex/sessions/rollout-00000000-aaaa-aaaa-aaaa-000000000011.jsonl");
    let sink = rt.0.join("spoken");
    fs::write(
        hooks.join("jarvis_line_config.json"),
        json!({"tts":"command","final_chime_enabled":false,
        "dedupe_window_seconds":0,"fallback_tts":null,
        "command":["/bin/sh","-c",r#"printf '%s\n' "$2" >> "$1""#,"sink",sink,"{text}"]})
        .to_string(),
    )
    .unwrap();
    fs::write(&path, "{}\n").unwrap();
    let state = || rt.json(".jarvis_line_state.json");
    let caught = || {
        state()["__watch_offsets__"].as_object().is_some_and(|m| {
            m.values()
                .any(|p| p["offset"] == path.metadata().unwrap().len())
        })
    };
    assert!(rt.cli(&["start"]).status.success());
    wait(caught);
    let first = state()["__watcher__"]["instance"].clone();
    if with_turn {
        let mut out = OpenOptions::new().append(true).open(&path).unwrap();
        let start = json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"private-turn-72"}});
        let first = json!({"type":"event_msg","payload":{"type":"agent_message","phase":"final_answer","message":"Jarvis line: Already spoken."}});
        writeln!(out, "{start}\n{first}").unwrap();
    } else {
        append(&path, "Already spoken.");
    }
    wait(|| caught() && state()["__speech_hooks__"]["codex"]["outcome"] == "completed");
    assert!(rt.cli(&["restart"]).status.success());
    wait(|| {
        state()["__watcher__"]["instance"].is_string()
            && state()["__watcher__"]["instance"] != first
    });
    if with_turn {
        assert!(!state().to_string().contains("private-turn-72"));
        append(&path, "Already spoken.");
        wait(caught);
    }
    let echo = json!({"type":"event_msg","payload":{"type":"task_complete","last_agent_message":"Jarvis line: Already spoken."}});
    writeln!(
        OpenOptions::new().append(true).open(&path).unwrap(),
        "{echo}"
    )
    .unwrap();
    wait(caught);
    append(&path, "Next reply.");
    wait(|| {
        fs::read_to_string(&sink)
            .unwrap_or_default()
            .contains("Next reply.")
    });
    assert_eq!(
        fs::read_to_string(&sink).unwrap(),
        "Already spoken.\nNext reply.\n"
    );
    assert!(!state()["__watch_offsets__"]
        .to_string()
        .contains("Next reply."));
}

#[test]
fn interrupt_during_playback_reports_cancellation_and_resume_only_allows_new_work() {
    let rt = Runtime::new();
    let hooks = rt.0.join(".codex/hooks");
    let stream =
        rt.0.join(".codex/sessions/rollout-00000000-aaaa-aaaa-aaaa-000000000009.jsonl");
    fs::write(&stream, "{}\n").unwrap();
    let started = rt.0.join("started");
    let sink = rt.0.join("played");
    let mut cfg = json!({"tts":"command","speak_mode":"final_only","final_chime_enabled":false,"fallback_tts":null,
        "command":["/bin/sh","-c",r#"echo start > "$1"; exec /bin/sleep 12"#,"slow",started,"{text}"]});
    let save = |v: &Value| {
        let tmp = hooks.join("pending");
        fs::write(&tmp, v.to_string()).unwrap();
        fs::rename(tmp, hooks.join("jarvis_line_config.json")).unwrap();
    };
    let now = || {
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64
    };
    let state = || rt.json(".jarvis_line_state.json");
    let offset = || {
        state()["__watch_offsets__"].as_object().is_some_and(|u| {
            u.values()
                .any(|it| it["offset"] == stream.metadata().unwrap().len())
        })
    };
    let status = || {
        let out = rt.cli(&["setup", "inspect", "--json", "--with-status"]);
        let view: Value = serde_json::from_slice(&out.stdout).unwrap();
        view["status"]["speech_hooks"]["codex"]["outcome"].clone()
    };
    save(&cfg);
    assert!(rt.cli(&["start"]).status.success());
    wait(offset);
    append(&stream, "Cancel this.");
    wait(|| started.is_file());
    cfg["silence_before_ms"] = now().into();
    save(&cfg);
    wait(|| state()["__speech_hooks__"]["codex"]["outcome"] == "cancelled");
    assert_eq!(status(), "cancelled");
    cfg["command"] = json!([
        "/bin/sh",
        "-c",
        r#"printf '%s\n' "$2" >> "$1""#,
        "sink",
        sink,
        "{text}"
    ]);
    cfg["snooze_until_ms"] = (now() + 60_000).into();
    save(&cfg);
    append(&stream, "Skip while paused.");
    wait(offset);
    assert!(!sink.exists());
    cfg["snooze_until_ms"] = 0.into();
    cfg["silence_before_ms"] = now().into();
    save(&cfg);
    assert!(status().is_null());
    append(&stream, "A new result.");
    wait(|| state()["__speech_hooks__"]["codex"]["outcome"] == "completed");
    assert_eq!(status(), "completed");
    assert_eq!(fs::read_to_string(sink).unwrap(), "A new result.\n");
}

#[test]
fn interleaved_chats_keep_distinct_delivery_results_without_exposing_transcripts() {
    let rt = Runtime::new();
    let hooks = rt.0.join(".codex/hooks");
    let sessions = rt.0.join(".codex/sessions");
    let a = sessions.join("rollout-00000000-aaaa-aaaa-aaaa-000000000001.jsonl");
    let b = sessions.join("rollout-00000000-bbbb-bbbb-bbbb-000000000002.jsonl");
    let sink = rt.0.join("recorded");
    fs::write(&a, "{}\n").unwrap();
    fs::write(&b, "{}\n").unwrap();
    fs::write(hooks.join("jarvis_line_config.json"),
        json!({"tts":"command","command":["/bin/sh","-c","printf '%s\\n' \"$2\" >> \"$1\"","sink",sink,"{text}"],
            "speak_mode":"final_only","speech_enabled":true,"integration_codex_enabled":true,
            "repeat_window_seconds":30,"fallback_tts":null,"final_chime_enabled":false,
            "game_mode":"off","warm_tts":false}).to_string()).unwrap();
    let played = || {
        fs::read_to_string(&sink)
            .unwrap_or_default()
            .lines()
            .count()
    };
    let snapshot = || {
        let out = rt.cli(&["diagnostics", "snapshot", "--json"]);
        assert!(out.status.success(), "{out:?}");
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    assert!(rt.cli(&["start"]).status.success());
    wait(|| {
        rt.json(".jarvis_line_state.json")["__watch_offsets__"]
            .as_object()
            .is_some_and(|m| m.len() == 2)
    });
    append(&a, "Identical summary.");
    wait(|| {
        played() == 1
            && snapshot()["deliveries"]
                .as_array()
                .unwrap()
                .iter()
                .any(|d| d["state"] == "completed")
    });
    append(&a, "Identical summary.");
    append(&b, "Identical summary.");
    writeln!(OpenOptions::new().append(true).open(&b).unwrap(), "{}", json!({
        "type":"response_item","payload":{"type":"message","role":"assistant","phase":"commentary",
        "content":"Private transcript body.\nJarvis line: Filtered progress."}
    })).unwrap();
    wait(|| {
        let snap = snapshot();
        let rows = snap["deliveries"].as_array().unwrap();
        played() == 2
            && rows.iter().filter(|d| d["state"] == "completed").count() == 2
            && rows
                .iter()
                .any(|d| d["state"] == "skipped" && d["reason"] == "speak_mode")
            && rows.iter().any(|d| {
                d["state"] == "skipped" && (d["reason"] == "repeat" || d["reason"] == "debounced")
            })
    });
    let snap = snapshot();
    let rows = snap["deliveries"].as_array().unwrap();
    let finals = rows
        .iter()
        .filter(|d| d["state"] == "completed")
        .collect::<Vec<_>>();
    assert_eq!(finals.len(), 2);
    assert_ne!(finals[0]["session_id"], finals[1]["session_id"]);
    assert!(finals
        .iter()
        .all(|d| d["session_id"].as_str().is_some_and(|id| id.len() == 12)));
    assert!(!snap.to_string().contains("Identical summary"));
    assert!(!snap.to_string().contains("Private transcript body"));
    assert!(!snap.to_string().contains("rollout-"));
    assert_eq!(
        fs::read_to_string(&sink).unwrap(),
        "Identical summary.\nIdentical summary.\n"
    );
}

#[test]
fn failed_spawn_keeps_the_manual_stop_and_resume_intent() {
    let rt = Runtime::new();
    let incomplete = rt.0.join("manager-only");
    fs::copy(env!("CARGO_BIN_EXE_jarvis-line"), &incomplete).unwrap();
    let runtime = support::layout(&rt.0).runtime;
    let state = runtime.join(".jarvis_line_state.json");
    assert!(rt.cli(&["stop"]).status.success());
    for update in [false, true] {
        let mut before: Value = serde_json::from_slice(&fs::read(&state).unwrap()).unwrap();
        assert_eq!(before["__runtime__"]["stopped"], true);
        if update {
            before["__runtime__"]["resume_update"] =
                json!({"version":"9.0.0","from":env!("CARGO_PKG_VERSION")});
            fs::write(&state, before.to_string()).unwrap();
        }
        let result = Command::new(&incomplete)
            .arg("start")
            .env_clear()
            .env("HOME", &rt.0)
            .output()
            .unwrap();
        assert!(!result.status.success());
        assert_eq!(
            serde_json::from_slice::<Value>(&fs::read(&state).unwrap()).unwrap(),
            before
        );
    }
}

#[test]
fn mirrored_finals_are_delivered_once_per_turn_and_session_with_zero_debounce() {
    use jarvis_line_native::integrations::rules::trace_identity;
    use std::os::unix::fs::MetadataExt;

    let rt = Runtime::new();
    let hooks = rt.0.join(".codex/hooks");
    let sink = rt.0.join("spoken");
    fs::write(
        hooks.join("jarvis_line_config.json"),
        json!({
            "tts":"command", "fallback_tts":null, "final_chime_enabled":false,
            "command":["/bin/sh","-c",r#"printf '%s\n' "$2" >> "$1""#,"sink",sink,"{text}"],
            "dedupe_window_seconds":0, "repeat_window_seconds":0,
            "integration_codex_speak_mode":"final_only", "integration_codex_subagents":false
        })
        .to_string(),
    )
    .unwrap();
    let session = |id: &str| {
        let path = rt.0.join(format!(".codex/sessions/rollout-{id}.jsonl"));
        let header = json!({"type":"session_meta","payload":{"id":id,"source":"vscode"}});
        fs::write(&path, format!("{header}\n")).unwrap();
        let mut meta = json!({});
        trace_identity(&mut meta, &json!({"session_key":format!("codex:{id}")}));
        (path, meta["session_id"].as_str().unwrap().to_owned())
    };
    let (a, aid) = session("00000000-aaaa-aaaa-aaaa-000000000001");
    let (b, bid) = session("00000000-bbbb-bbbb-bbbb-000000000002");
    assert_ne!(aid, bid);
    let caught = || {
        rt.json(".jarvis_line_state.json")["__watch_offsets__"]
            .as_object()
            .is_some_and(|offsets| {
                [&a, &b].iter().all(|path| {
                    let stat = path.metadata().unwrap();
                    offsets
                        .values()
                        .any(|p| p["ino"] == stat.ino() && p["offset"] == stat.len())
                })
            })
    };
    let deliveries = |event: &str| {
        let mut ids: Vec<_> = fs::read_to_string(hooks.join("jarvis_line_trace.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|row| row["event"] == event)
            .map(|row| row["session_id"].as_str().unwrap().to_owned())
            .collect();
        ids.sort();
        ids
    };
    assert!(rt.cli(&["start"]).status.success());
    wait(caught);
    let mut expected = Vec::new();
    for turn in ["first", "shared", "last"] {
        let line = "Jarvis line: Same result.";
        let start = json!({"type":"event_msg","payload":{"type":"task_started","turn_id":turn}});
        let agent = json!({"type":"event_msg","payload":{"type":"agent_message",
            "phase":"final_answer","message":line}});
        let response = json!({"type":"response_item","payload":{"type":"message",
            "role":"assistant","phase":"final_answer","content":line}});
        let done = json!({"type":"event_msg","payload":{"type":"task_complete",
            "turn_id":turn,"last_agent_message":line}});
        let mut out = OpenOptions::new().append(true).open(&a).unwrap();
        writeln!(out, "{start}\n{agent}").unwrap();
        expected.push(aid.clone());
        if turn == "shared" {
            let mut other = OpenOptions::new().append(true).open(&b).unwrap();
            writeln!(other, "{start}\n{response}\n{agent}\n{done}").unwrap();
            expected.push(bid.clone());
        }
        writeln!(out, "{response}\n{done}").unwrap();
        expected.sort();
        // A newer final can replace pending work in its own chat. Finish each turn first.
        wait(|| caught() && deliveries("completed").len() >= expected.len());
        assert_eq!(deliveries("queued"), expected);
        assert_eq!(deliveries("completed"), expected);
        assert_eq!(
            fs::read_to_string(&sink).unwrap(),
            "Same result.\n".repeat(expected.len())
        );
    }
}

#[test]
fn queued_project_permission_is_rechecked_after_waiting_for_audio() {
    for removed_exception in [true, false] {
        let rt = Runtime::new();
        let hooks = rt.0.join(".codex/hooks");
        let file =
            rt.0.join(".codex/sessions/rollout-00000000-aaaa-aaaa-aaaa-000000000003.jsonl");
        let sink = rt.0.join("played");
        let mut cfg = json!({"tts":"command","command":["/bin/sh","-c",r#"printf '%s\n' "$2" >> "$1""#,"sink",sink,"{text}"],
            "fallback_tts":null,"warm_tts":false,"final_chime_enabled":false,"speak_mode":"final_only"});
        let muted = json!({"path":"/private-fixture","mode":"off"});
        if removed_exception {
            cfg["project_rules"] =
                json!([muted,{"path":"/private-fixture/sub","mode":"final_only"}]);
        }
        let save = |v: &Value| {
            let tmp = hooks.join("pending");
            fs::write(&tmp, v.to_string()).unwrap();
            fs::rename(tmp, hooks.join("jarvis_line_config.json")).unwrap();
        };
        save(&cfg);
        fs::write(
            &file,
            "{\"type\":\"turn_context\",\"payload\":{\"cwd\":\"/private-fixture/sub\"}}\n",
        )
        .unwrap();
        let state = || rt.json(".jarvis_line_state.json");
        let outcome = || state()["__speech_hooks__"]["codex"]["outcome"].clone();
        let claimed = |count: usize| {
            rt.json("jarvis_line_audio_queue.json")["recent_claims"]
                .as_array()
                .is_some_and(|a| a.len() == count)
        };
        let audio = fs::File::create(hooks.join(".jarvis_line_audio.lock")).unwrap();
        audio.lock().unwrap();
        assert!(rt.cli(&["start"]).status.success());
        wait(|| {
            state()["__watch_offsets__"]
                .as_object()
                .is_some_and(|m| m.len() == 1)
        });
        append(&file, "Pending.");
        wait(|| claimed(1));
        cfg["project_rules"] = json!([muted]);
        save(&cfg);
        if !removed_exception {
            // Permission must be checked even while another session holds the lock.
            wait(|| !outcome().is_null());
        }
        drop(audio);
        wait(|| !outcome().is_null());
        assert_eq!(outcome(), "muted", "removed_exception={removed_exception}");
        assert!(!sink.exists());
        let trace = || fs::read_to_string(hooks.join("jarvis_line_trace.jsonl")).unwrap();
        wait(|| trace().contains("project_rules_changed"));
        let log = trace();
        let queued = log
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .find(|row| row["event"] == "queued")
            .unwrap();
        assert_eq!(queued["project"], removed_exception);
        assert!(!log.contains("private-fixture"));
        assert!(!log.contains("speaking") && !log.contains("completed"));

        let audio = fs::File::open(hooks.join(".jarvis_line_audio.lock")).unwrap();
        audio.lock().unwrap();
        writeln!(
            OpenOptions::new().append(true).open(&file).unwrap(),
            "{}",
            json!({"type":"turn_context","payload":{"cwd":"/permitted-fixture"}})
        )
        .unwrap();
        append(&file, "Permitted.");
        wait(|| claimed(2));
        save(&cfg);
        drop(audio);
        wait(|| outcome() == "completed");
        assert_eq!(fs::read_to_string(&sink).unwrap(), "Permitted.\n");
    }
}

#[test]
fn notify_delivers_each_explicit_turn_once_across_worker_restarts() {
    for zero in [true, false] {
        let rt = Runtime::new();
        let sink = rt.0.join("spoken");
        let mut config = json!({
            "tts":"command","fallback_tts":null,"final_chime_enabled":false,"warm_tts":false,
            "command":["/bin/sh","-c",r#"printf '%s\n' "$2" >> "$1""#,"sink",sink,"{text}"],
            "audio_worker_idle_exit_seconds":0.05, "integration_codex_speak_mode":"final_only"
        });
        if zero {
            config["dedupe_window_seconds"] = 0.into();
            config["repeat_window_seconds"] = 0.into();
        }
        fs::write(
            rt.0.join(".codex/hooks/jarvis_line_config.json"),
            config.to_string(),
        )
        .unwrap();
        let a = "00000000-aaaa-aaaa-aaaa-000000000001";
        let b = "00000000-bbbb-bbbb-bbbb-000000000002";
        let queue = "jarvis_line_audio_queue.json";
        let latest = "jarvis_line_latest_messages.json";
        for (i, (id, turn, count)) in [
            (a, "first", 1),
            (b, "first", 2),
            (a, "first", 2),
            (a, "second", 3),
        ]
        .into_iter()
        .enumerate()
        {
            if !zero && i == 2 {
                std::thread::sleep(Duration::from_millis(2150));
            }
            let before = (rt.json(queue), rt.json(latest));
            let event = json!({"type":"agent-turn-complete","thread-id":id,"turn-id":turn,
                "last-assistant-message":"Jarvis line: Done."});
            let out = rt.cli(&["notify", &event.to_string()]);
            assert!(out.status.success(), "{out:?}");
            wait(|| rt.json(".jarvis_line_state.json")["__audio_worker__"].is_null());
            assert_eq!(
                fs::read_to_string(&sink).unwrap(),
                "Done.\n".repeat(count),
                "zero={zero} step={i}"
            );
            if i == 2 {
                assert_eq!(
                    (rt.json(queue), rt.json(latest)),
                    before,
                    "duplicate rewrote queue or cache"
                );
            }
        }
    }
}

#[test]
fn project_proof_watcher_requires_known_cwd() {
    project_proof(false, false);
}

#[test]
fn project_proof_watcher_cannot_reuse_header_across_gap() {
    project_proof(true, false);
}

#[test]
fn project_proof_stop_cannot_reuse_header_across_gap() {
    project_proof(true, true);
}

fn project_proof(gap: bool, stop: bool) {
    let rt = Runtime::new();
    let hooks = rt.0.join(".codex/hooks");
    let sink = rt.0.join("played");
    let cfg = json!({"tts":"command","command":["/bin/sh","-c",r#"printf '%s\n' "$2" >> "$1""#,"sink",sink,"{text}"],
        "fallback_tts":null,"warm_tts":false,"final_chime_enabled":false,"speak_mode":"final_only",
        "project_rules":[{"path":"/muted","mode":"off"}]});
    fs::write(hooks.join("jarvis_line_config.json"), cfg.to_string()).unwrap();
    let id = "00000000-aaaa-aaaa-aaaa-000000000009";
    let file = rt.0.join(format!(".codex/sessions/rollout-{id}.jsonl"));
    let mut header = json!({"type":"session_meta","payload":{"id":id,"source":"vscode"}});
    if gap {
        header["payload"]["cwd"] = "/allowed".into();
    }
    let mut f = OpenOptions::new()
        .append(true)
        .create(true)
        .open(&file)
        .unwrap();
    writeln!(f, "{header}").unwrap();
    if gap {
        writeln!(
            f,
            "{}",
            json!({"type":"turn_context","payload":{"cwd":"/muted/sub"}})
        )
        .unwrap();
        writeln!(f, "{}", json!({"type":"response_item","payload":{"type":"function_call_output","output":"x".repeat(256 * 1024)}})).unwrap();
    }
    assert!(rt.cli(&["start"]).status.success());
    wait(|| {
        rt.json(".jarvis_line_state.json")["__watch_offsets__"]
            .as_object()
            .is_some_and(|map| {
                map.values()
                    .any(|v| v["offset"] == file.metadata().unwrap().len())
            })
    });
    let send = |line: &str| {
        if stop {
            let payload = json!({"hook_event_name":"Stop","session_id":id,"last_assistant_message":format!("Jarvis line: {line}")});
            assert!(rt.cli(&["notify", &payload.to_string()]).status.success());
        } else {
            append(&file, line);
        }
    };
    let trace = || fs::read_to_string(hooks.join("jarvis_line_trace.jsonl")).unwrap_or_default();
    send("Blocked.");
    wait(|| trace().contains("\"skipped\"") || trace().contains("\"completed\""));
    assert!(trace().contains("project_rules_changed"));
    assert!(!trace().contains("\"queued\"") && !sink.exists());
    assert!(
        rt.json("jarvis_line_latest_messages.json")["sessions"][format!("codex:{id}")].is_null()
    );
    writeln!(
        f,
        "{}",
        json!({"type":"turn_context","payload":{"cwd":"/allowed"}})
    )
    .unwrap();
    send("Known.");
    wait(|| fs::read_to_string(&sink).unwrap_or_default() == "Known.\n");
}

#[test]
fn project_only_watcher_announces_folder_changes_without_speaker_or_paths() {
    let rt = Runtime::new();
    let sink = rt.0.join("spoken");
    fs::write(rt.0.join(".codex/hooks/jarvis_line_config.json"), json!({
        "tts":"command", "fallback_tts":null,"warm_tts":false,"final_chime_enabled":false,
        "command":["/bin/sh","-c",r#"printf '%s\n' "$2" >> "$1""#,"sink",sink,"{text}"],
        "integration_codex_announce_speaker":"off","integration_codex_announce_project":"on_change",
        "integration_codex_speak_mode":"final_only", "game_mode":"off"
    }).to_string()).unwrap();
    let session = |id: &str, folder: &str| {
        let path = rt.0.join(format!(".codex/sessions/rollout-{id}.jsonl"));
        let header = json!({"type":"session_meta","payload":{"id":id,"source":"vscode","cwd":rt.0.join(folder)}});
        fs::write(&path, format!("{header}\n")).unwrap();
        path
    };
    let a = session("00000000-aaaa-aaaa-aaaa-000000000001", "sample-one");
    let b = session("00000000-bbbb-bbbb-bbbb-000000000002", "sample-one");
    let c = session("00000000-cccc-cccc-cccc-000000000003", "sample-two");
    assert!(rt.cli(&["start"]).status.success());
    wait(|| {
        rt.json(".jarvis_line_state.json")["__watch_offsets__"]
            .as_object()
            .is_some_and(|rows| rows.len() == 3)
    });
    for (i, (session, text)) in [
        (&a, "First."),
        (&b, "Second."),
        (&c, "Third."),
        (&a, "Fourth."),
    ]
    .iter()
    .enumerate()
    {
        append(session, text);
        wait(|| {
            fs::read_to_string(&sink)
                .unwrap_or_default()
                .lines()
                .count()
                > i
        });
    }
    assert_eq!(
        fs::read_to_string(sink).unwrap(),
        "sample one. First.\nSecond.\nsample two. Third.\nsample one. Fourth.\n"
    );
}
