#![cfg(unix)]
//! Claude Code integration: lifecycle hooks, the transcript watcher and the settings installer.
use serde_json::{json, Value};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant, SystemTime};

const STATE: &str = ".jarvis_line_state.json";
const QUEUE: &str = "jarvis_line_audio_queue.json";
const SESSION: &str = "0a1b2c3d-1111-4222-8333-444455556666";

struct Runtime(PathBuf);
impl Runtime {
    fn new(config: Value) -> Self {
        let root = tempfile::tempdir().unwrap().keep();
        let hooks = root.join(".codex/hooks");
        fs::create_dir_all(&hooks).unwrap();
        fs::write(hooks.join("jarvis_line_config.json"), config.to_string()).unwrap();
        // A live worker record keeps queued jobs unplayed so the test can inspect them.
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_millis();
        fs::write(
            hooks.join(STATE),
            json!({"__audio_worker__":{"pid":std::process::id(),"instance":"test-consumer","mode":"audio","heartbeat_ts_ms":now}}).to_string(),
        )
        .unwrap();
        Self(root) // Drop stops the watcher before removing its home.
    }
    fn run(&self, args: &[&str], stdin: Option<&str>) -> Output {
        let mut child = Command::new(env!("CARGO_BIN_EXE_jarvis-line"))
            .args(args)
            .env_clear()
            .env("HOME", &self.0)
            .env("PATH", self.0.join("no-programs"))
            .current_dir(&self.0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(stdin.unwrap_or("").as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    }
    /// A hook must succeed silently: stdout can reach the model and exit 2 would block it.
    #[track_caller]
    fn hook(&self, event: &str, payload: &str) {
        let out = self.run(&["claude-hook", event], Some(payload));
        assert!(out.status.success(), "{out:?}");
        assert!(out.stdout.is_empty() && out.stderr.is_empty(), "{out:?}");
    }
    fn json(&self, file: &str) -> Value {
        fs::read(self.0.join(".codex/hooks").join(file))
            .ok()
            .and_then(|v| serde_json::from_slice(&v).ok())
            .unwrap_or(Value::Null)
    }
    fn jobs(&self) -> Vec<Value> {
        self.json(QUEUE)["jobs"]
            .as_array()
            .cloned()
            .unwrap_or_default()
    }
    fn lines(&self) -> Vec<String> {
        self.jobs()
            .iter()
            .map(|j| j["jarvis_line"].as_str().unwrap_or("").to_owned())
            .collect()
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        let _ = self.run(&["stop"], None);
        let _ = fs::remove_dir_all(&self.0);
    }
}
#[track_caller]
fn wait(mut f: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !f() {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for the watcher"
        );
        std::thread::sleep(Duration::from_millis(30));
    }
}
fn append(path: &Path, record: Value) {
    let mut out = OpenOptions::new()
        .append(true)
        .create(true)
        .open(path)
        .unwrap();
    writeln!(out, "{record}").unwrap();
}
fn reply(stop: &str, block: Value) -> Value {
    json!({"type":"assistant","sessionId":SESSION,"isSidechain":false,"timestamp":"2026-12-12T10:00:00.000Z",
        "message":{"role":"assistant","model":"claude-test","content":[block],"stop_reason":stop}})
}
fn text(stop: &str, body: &str) -> Value {
    reply(stop, json!({"type":"text","text":body}))
}
fn event(name: &str, extra: Value) -> String {
    let mut p = json!({"session_id":SESSION,"hook_event_name":name,"cwd":"/work",
        "transcript_path":format!("/home/.claude/projects/-work/{SESSION}.jsonl")});
    p.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    p.to_string()
}

#[test]
fn session_hook_starts_a_watcher_for_a_transcript_that_does_not_exist_yet() {
    let rt = Runtime::new(
        json!({"integration_claude_enabled":true,"speak_mode":"both","attention_enabled":true,"dedupe_window_seconds":0}),
    );
    let key = format!("claude:{SESSION}");
    rt.hook(
        "SessionStart",
        &event("SessionStart", json!({"source":"startup"})),
    );
    wait(|| rt.json(STATE)["__watcher__"]["pid"].is_number());
    assert!(rt.json(STATE)["__runtime__"]["active_thread_ids"][SESSION].is_number());

    let project = rt.0.join(".claude/projects/-work");
    fs::create_dir_all(project.join(SESSION).join("subagents")).unwrap();
    let transcript = project.join(format!("{SESSION}.jsonl"));
    append(
        &transcript,
        json!({"type":"queue-operation","operation":"enqueue","sessionId":SESSION}),
    );
    wait(|| {
        rt.json(STATE)["__watch_offsets__"]
            .as_object()
            .is_some_and(|v| v.len() == 1)
    });
    // Delegated agents write below the session directory and are never tailed.
    append(
        &project.join(SESSION).join("subagents/agent-a1.jsonl"),
        text("end_turn", "Jarvis line: Subtask finished."),
    );

    append(
        &transcript,
        text(
            "tool_use",
            "Private reasoning.\nJarvis line: Running the tests.",
        ),
    );
    wait(|| rt.lines() == ["Running the tests."]);
    let job = &rt.jobs()[0];
    assert_eq!(job["session_key"], key);
    assert_eq!(job["phase"], "commentary");
    assert!(!rt.json(QUEUE).to_string().contains("Private reasoning"));

    append(
        &transcript,
        reply(
            "tool_use",
            json!({"type":"tool_use","id":"toolu_ask","name":"AskUserQuestion","input":{"questions":[
                {"header":"Release","question":"Ship it today?","multiSelect":false,"options":[{"label":"Yes"}]}]}}),
        ),
    );
    wait(|| {
        rt.jobs()
            .iter()
            .any(|j| j["attention_type"] == "input_required")
    });
    assert!(rt.lines().iter().any(|l| l.contains("Ship it today?")));
    append(
        &transcript,
        json!({"type":"user","sessionId":SESSION,"message":{"role":"user","content":[
            {"type":"tool_result","tool_use_id":"toolu_ask","content":"Yes"}]}}),
    );
    wait(|| rt.jobs().iter().all(|j| j["attention_type"].is_null()));

    append(
        &transcript,
        text("end_turn", "Summary.\n\nJarvis line: All tests pass."),
    );
    wait(|| rt.lines().contains(&"All tests pass.".to_owned()));
    let finals = |rt: &Runtime| {
        rt.jobs()
            .iter()
            .filter(|j| j["phase"] == "final" && j["session_key"] == key)
            .count()
    };
    assert_eq!(finals(&rt), 1);
    // The Stop hook reports the same reply; it must not be announced twice.
    rt.hook(
        "Stop",
        &event(
            "Stop",
            json!({"stop_hook_active":false,"last_assistant_message":"Summary.\n\nJarvis line: All tests pass."}),
        ),
    );
    assert_eq!(finals(&rt), 1);
    assert!(!rt.lines().iter().any(|l| l.contains("Subtask")));
}

#[test]
fn hooks_speak_without_a_transcript_and_ignore_what_they_do_not_own() {
    let rt = Runtime::new(json!({"integration_claude_enabled":true}));
    let key = format!("claude:{SESSION}");
    let done = json!({"last_assistant_message":"Done.\n\n`Jarvis line: The change is shipped.`"});

    // Nothing here may queue speech or fail the hook.
    rt.hook("Stop", "not json");
    rt.hook("Stop", &event("SessionStart", json!({})));
    let mut delegated = done.clone();
    delegated["agent_id"] = "agent-a1".into();
    rt.hook("Stop", &event("Stop", delegated));
    rt.hook(
        "Stop",
        &event("Stop", json!({"last_assistant_message":"No marker."})),
    );
    let push = json!({"tool_name":"Bash","tool_input":{"command":"git push origin main"},"permission_mode":"default"});
    rt.hook(
        "PermissionRequest",
        &event("PermissionRequest", push.clone()),
    );
    assert!(rt.jobs().is_empty());

    rt.hook("Stop", &event("Stop", done));
    let jobs = rt.jobs();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0]["session_key"], key);
    assert_eq!(jobs[0]["phase"], "final");
    assert_eq!(jobs[0]["jarvis_line"], "The change is shipped.");

    // Attention alerts are opt-in and never carry the command itself.
    fs::write(
        rt.0.join(".codex/hooks/jarvis_line_config.json"),
        json!({"attention_enabled":true,"integration_claude_enabled":true}).to_string(),
    )
    .unwrap();
    rt.hook("PermissionRequest", &event("PermissionRequest", push));
    let question = json!({"tool_name":"AskUserQuestion","tool_input":{"questions":[{"question":"Which one?"}]}});
    rt.hook("PermissionRequest", &event("PermissionRequest", question));
    let alerts: Vec<_> = rt
        .jobs()
        .into_iter()
        .filter(|j| j["phase"] == "attention")
        .collect();
    assert_eq!(alerts.len(), 1);
    assert_eq!(alerts[0]["attention_type"], "permission_request");
    assert_eq!(
        alerts[0]["jarvis_line"],
        "Permission is needed to push changes to the remote repository."
    );
    assert!(!rt.json(QUEUE).to_string().contains("origin"));
}

#[test]
fn install_and_uninstall_edit_only_the_hooks_in_claude_settings() {
    let rt = Runtime::new(json!({}));
    let settings = rt.0.join(".claude/settings.json");
    let text = |p: &Path| fs::read_to_string(p).unwrap();

    // Without Claude Code settings there is nothing to remove and nothing is created.
    assert!(rt.run(&["uninstall", "claude"], None).status.success());
    assert!(!rt.0.join(".claude").exists());

    fs::create_dir_all(rt.0.join(".claude")).unwrap();
    let original = "{\n  \"theme\": \"dark\",\n  \"model\": \"opus\"\n}\n";
    fs::write(&settings, original).unwrap();
    let out = rt.run(&["install", "claude"], None);
    assert!(out.status.success(), "{out:?}");
    let installed = text(&settings);
    assert!(
        installed.starts_with("{\n  \"theme\": \"dark\",\n  \"model\": \"opus\",\n  \"hooks\": {")
    );
    let v: Value = serde_json::from_str(&installed).unwrap();
    for name in ["SessionStart", "Stop", "PermissionRequest"] {
        let command = v["hooks"][name][0]["hooks"][0]["command"].as_str().unwrap();
        assert!(
            command.ends_with(&format!("jarvis-line claude-hook {name}")),
            "{command}"
        );
    }
    assert_eq!(
        text(&rt.0.join(".claude/settings.json.jarvis-line.bak")),
        original
    );
    let doctor = rt.run(&["doctor", "--json"], None);
    let report: Value = serde_json::from_slice(&doctor.stdout).unwrap();
    assert_eq!(report["claude_hook_installed"], true);
    assert_eq!(report["codex_hook_installed"], false);

    // Refreshing is idempotent, and removal leaves the user's own settings in place.
    assert!(rt.run(&["install", "claude"], None).status.success());
    assert_eq!(text(&settings), installed);
    let out = rt.run(&["uninstall", "claude"], None);
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "Removed 3 Claude Code hook(s)."
    );
    let after: Value = serde_json::from_str(&text(&settings)).unwrap();
    assert_eq!(after, json!({"theme":"dark","model":"opus","hooks":{}}));

    fs::write(&settings, "{ not json").unwrap();
    assert!(!rt.run(&["install", "claude"], None).status.success());
    assert_eq!(text(&settings), "{ not json");
}

#[test]
fn disabled_hook_drains_large_input_without_starting_the_watcher() {
    let rt = Runtime::new(json!({}));
    let before = rt.json(STATE);
    // More than the pipe buffer so the writer is still sending when the CLI starts.
    let data = event(
        "Stop",
        json!({"last_assistant_message":"Jarvis line: Silence.", "padding":"x".repeat(768 * 1024)}),
    );
    rt.hook("Stop", &data);
    assert!(rt.jobs().is_empty());
    assert_eq!(rt.json(STATE), before);
}

#[test]
fn consent_and_source_preferences_are_independent_and_apply_to_live_hooks() {
    let rt = Runtime::new(json!({"speak_mode":"final_only"}));
    let msg = event(
        "Stop",
        json!({"last_assistant_message":"Jarvis line: First."}),
    );
    rt.hook("Stop", &msg);
    assert!(rt.jobs().is_empty());
    let patch = |v: Value| {
        let out = rt.run(
            &["integrations", "patch", "--stdin", "--json"],
            Some(&v.to_string()),
        );
        assert!(out.status.success(), "{out:?}");
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    let state =
        patch(json!({"claude":{"enabled":true,"subagents":true,"speak_mode":"final_only"}}));
    assert_eq!(state["claude"]["registered"], false);
    assert_eq!(state["codex"]["speak_mode"], "inherit");
    rt.hook("Stop", &msg);
    let child = event(
        "Stop",
        json!({"agent_id":"a1","last_assistant_message":"Jarvis line: Child."}),
    );
    rt.hook("Stop", &child);
    assert_eq!(rt.lines(), ["First.", "Child."]);
    assert_eq!(
        rt.jobs()[1]["session_key"],
        format!("claude:{SESSION}/agent:agent-a1")
    );
    let out = rt.run(&["uninstall", "claude"], None);
    assert!(out.status.success(), "{out:?}");
    rt.hook(
        "Stop",
        &event(
            "Stop",
            json!({"last_assistant_message":"Jarvis line: Disabled."}),
        ),
    );
    assert_eq!(rt.lines(), ["First.", "Child."]);
    let bad = rt.run(
        &["integrations", "patch", "--stdin", "--json"],
        Some(r#"{"claude":{"registered":true}}"#),
    );
    assert!(!bad.status.success());
}

#[test]
fn codex_status_survives_unrelated_symlinked_claude_settings() {
    let rt = Runtime::new(json!({}));
    fs::create_dir_all(rt.0.join(".claude")).unwrap();
    fs::write(rt.0.join("settings-target"), "{}").unwrap();
    std::os::unix::fs::symlink(
        rt.0.join("settings-target"),
        rt.0.join(".claude/settings.json"),
    )
    .unwrap();
    let out = rt.run(&["doctor", "--json"], None);
    assert!(out.status.success(), "{out:?}");
    let state: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(state["claude_hook_installed"], false);
}

#[test]
fn claude_init_writes_the_requested_agents_instruction_file() {
    let rt = Runtime::new(json!({}));
    let out = rt.run(
        &[
            "init",
            "--claude",
            "--write-instructions",
            "--language",
            "English",
        ],
        None,
    );
    assert!(out.status.success(), "{out:?}");
    assert!(rt.0.join("CLAUDE.md").is_file());
    assert!(!rt.0.join("AGENTS.md").exists());
}

#[test]
fn disconnect_applies_to_a_running_watcher_while_codex_keeps_speaking() {
    let rt = Runtime::new(json!({"integration_claude_enabled":true}));
    let codex_dir = rt.0.join(".codex/sessions");
    let project = rt.0.join(".claude/projects/demo");
    fs::create_dir_all(&codex_dir).unwrap();
    fs::create_dir_all(&project).unwrap();
    let codex = codex_dir.join("bbbbbbbb-1111-4222-8333-444455556666.jsonl");
    let claude = project.join(format!("{SESSION}.jsonl"));
    fs::write(&codex, b"").unwrap();
    fs::write(&claude, b"").unwrap();
    rt.hook("SessionStart", &event("SessionStart", json!({})));
    wait(|| {
        rt.json(STATE)["__watch_offsets__"]
            .as_object()
            .is_some_and(|v| v.len() == 2)
    });
    append(&claude, text("end_turn", "Jarvis line: Claude first."));
    wait(|| rt.lines().contains(&"Claude first.".to_owned()));
    assert!(rt.run(&["uninstall", "claude"], None).status.success());
    append(
        &claude,
        text("end_turn", "Jarvis line: No longer connected."),
    );
    append(
        &codex,
        json!({"type":"response_item","payload":{"role":"assistant","type":"message","phase":"final_answer","content":[{"type":"output_text","text":"Jarvis line: Codex second."}]}}),
    );
    wait(|| rt.lines().contains(&"Codex second.".to_owned()));
    assert_eq!(rt.lines(), ["Claude first.", "Codex second."]);
}

#[test]
fn codex_notify_observes_the_child_session_preference() {
    let rt = Runtime::new(json!({}));
    let sessions = rt.0.join(".codex/sessions");
    fs::create_dir_all(&sessions).unwrap();
    let transcript = sessions.join(format!("rollout-{SESSION}.jsonl"));
    append(
        &transcript,
        json!({"type":"session_meta","payload":{
            "id":SESSION, "source":{"subagent":{"thread_spawn":{"parent_thread_id":"parent"}}}
        }}),
    );
    let notification = json!({"type":"agent-turn-complete","thread-id":SESSION,
        "last-assistant-message":"Jarvis line: Delegated final."})
    .to_string();
    assert!(rt.run(&["notify"], Some(&notification)).status.success());
    assert!(rt.jobs().is_empty());
    let patch = r#"{"codex":{"subagents":true}}"#;
    assert!(rt
        .run(&["integrations", "patch", "--stdin", "--json"], Some(patch))
        .status
        .success());
    assert!(rt.run(&["notify"], Some(&notification)).status.success());
    assert_eq!(rt.lines(), ["Delegated final."]);
}
