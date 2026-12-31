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
    fn editable(config: Value) -> Self {
        let rt = Self::new(config);
        let file = rt.0.join(if cfg!(target_os = "linux") {
            ".config/jarvis-line/config.json"
        } else {
            "Library/Application Support/Jarvis Line/config.json"
        });
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::rename(rt.0.join(".codex/hooks/jarvis_line_config.json"), file).unwrap();
        rt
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
fn automatic_instructions_are_session_only_and_scoped_to_the_assistant() {
    let rt = Runtime::new(json!({
        "integration_claude_enabled":true,
        "integration_codex_instruction_mode":"automatic",
        "integration_claude_instruction_mode":"automatic",
        "speech_profiles":[
            {"agent":"codex","language":"Turkish","pinned":true,"style":"Warm","instructions":"Kısa konuş."},
            {"agent":"codex","language":"English","instructions":"Old language."},
            {"agent":"claude","language":"French","pinned":true,"style":"Formal","instructions":"Deux mots."}
        ]
    }));
    let payload = event(
        "SessionStart",
        json!({"source":"startup","private":"Hidden input"}),
    );
    for (args, lang, style, note, other) in [
        (
            &["session-start"][..],
            "Turkish",
            "Warm",
            "Kısa konuş.",
            "Deux mots.",
        ),
        (
            &["claude-hook", "SessionStart"][..],
            "French",
            "Formal",
            "Deux mots.",
            "Kısa konuş.",
        ),
    ] {
        let output = rt.run(args, Some(&payload));
        assert!(output.status.success() && output.stderr.is_empty());
        let msg: Value =
            serde_json::from_slice(&output.stdout).expect("one SessionStart JSON response");
        let hook = &msg["hookSpecificOutput"];
        assert_eq!(hook["hookEventName"], "SessionStart");
        let body = hook["additionalContext"].as_str().unwrap();
        for expected in [lang, style, note, "Jarvis line:", "exactly one"] {
            assert!(body.contains(expected), "{expected}");
        }
        for unexpected in [other, "Old language.", "Hidden input", SESSION, "<!--"] {
            assert!(!body.contains(unexpected), "{unexpected}");
        }
    }
    rt.hook("PermissionRequest", &event("PermissionRequest", json!({})));
    rt.hook("Stop", &event("Stop", json!({})));
    rt.hook("SessionStart", "not-json");
    rt.hook(
        "SessionStart",
        &event("SessionStart", json!({"agent_id":"child"})),
    );
    assert!(rt.jobs().is_empty());
    assert!(!rt.0.join(".codex/AGENTS.md").exists());
    assert!(!rt.0.join(".claude/CLAUDE.md").exists());
}

#[test]
fn instructions_require_opt_in_and_enabled_spoken_updates() {
    for extra in [
        json!({"integration_codex_instruction_mode":"manual"}),
        json!({"integration_codex_instruction_mode":"off"}),
        json!({"integration_codex_enabled":false}),
        json!({"speech_enabled":false}),
        json!({"integration_codex_speak_mode":"requests_only"}),
        json!({"speak_mode":"off"}),
        json!({"speech_profiles":[{"agent":"codex","language":"Turkish","instructions":"<invalid>"}]}),
    ] {
        let mut cfg = json!({"integration_codex_instruction_mode":"automatic"});
        cfg.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let rt = Runtime::new(cfg);
        let out = rt.run(&["session-start"], None);
        assert!(out.status.success() && out.stdout.is_empty());
    }
}

#[test]
fn manual_stop_blocks_automatic_context_until_listening_resumes() {
    let rt = Runtime::new(json!({
        "integration_claude_enabled":true,
        "integration_codex_instruction_mode":"automatic",
        "integration_claude_instruction_mode":"automatic"
    }));
    let payload = event("SessionStart", json!({"source":"resume"}));
    let hooks = [
        &["session-start"][..],
        &["plugin-hook", "SessionStart"][..],
        &["claude-hook", "SessionStart"][..],
    ];
    assert!(rt.run(&["stop"], None).status.success());
    for args in hooks {
        let out = rt.run(args, Some(&payload));
        assert!(out.status.success() && out.stdout.is_empty(), "{args:?}");
    }
    assert!(rt.run(&["session-start"], None).stdout.is_empty());
    let mut state = rt.json(STATE);
    assert!(state["__watcher__"].is_null());
    for agent in ["codex", "claude"] {
        assert_eq!(state["__speech_hooks__"][agent]["sent"], false);
    }
    // Retire the test consumer just as a real worker would when stopped.
    state.as_object_mut().unwrap().remove("__audio_worker__");
    fs::write(rt.0.join(".codex/hooks").join(STATE), state.to_string()).unwrap();
    assert!(rt.run(&["start"], None).status.success());
    let current = || {
        let cfg = json!({"integration_codex_instruction_mode":"automatic",
            "integration_claude_enabled":true,"integration_claude_instruction_mode":"automatic"});
        jarvis_line_native::integrations::speech_hook_status(&rt.json(STATE), &cfg)
    };
    for agent in ["codex", "claude"] {
        assert_ne!(current()[agent]["current_session"], true);
    }
    for args in [hooks[0], hooks[2]] {
        let out = rt.run(args, Some(&payload));
        assert!(out.status.success() && !out.stdout.is_empty(), "{args:?}");
    }
    assert!(rt
        .run(&["watcher", "--stop-speaking"], None)
        .status
        .success());
    for (agent, args) in [("codex", hooks[0]), ("claude", hooks[2])] {
        assert_eq!(current()[agent]["current_session"], true);
        assert!(rt.run(args, Some(&payload)).stdout.is_empty());
        assert_eq!(current()[agent]["current_session"], true);
        assert_eq!(current()[agent]["sent"], false);
    }
}

#[test]
fn codex_starts_once_before_the_first_transcript_and_respects_opt_out() {
    let payload = event("SessionStart", json!({"source":"startup"}));
    for enabled in [false, true] {
        let rt = Runtime::new(json!({"integration_codex_enabled":enabled}));
        let call = || {
            let out = rt.run(&["session-start"], Some(&payload));
            assert!(out.status.success() && out.stdout.is_empty());
            rt.json(STATE)["__watcher__"]["pid"].clone()
        };
        let pid = call();
        assert_eq!(pid.is_number(), enabled);
        assert_eq!(call(), pid);
    }
    let rt = Runtime::new(json!({}));
    fs::write(rt.0.join(".codex/hooks/jarvis_line_config.json"), "{").unwrap();
    let out = rt.run(&["session-start"], Some(&payload));
    assert!(out.status.success() && out.stdout.is_empty() && out.stderr.is_empty());
    assert!(rt.json(STATE)["__watcher__"].is_null());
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
    let rt = Runtime::editable(json!({}));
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
    let rt = Runtime::editable(json!({"speak_mode":"final_only"}));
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
    let rt = Runtime::editable(json!({}));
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
    let rt = Runtime::editable(json!({"integration_claude_enabled":true}));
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
    let rt = Runtime::editable(json!({}));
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

#[test]
fn only_unchanged_resumed_sessions_avoid_reinjecting_the_profile() {
    let mut cfg = json!({"integration_claude_enabled":true,"integration_codex_instruction_mode":"automatic","integration_claude_instruction_mode":"automatic","line_language":"Turkish"});
    let rt = Runtime::new(cfg.clone());
    let call = |args: &[&str], source: &str| {
        let out = rt.run(
            args,
            Some(&event(
                "SessionStart",
                json!({"source":source,"irrelevant":"Secret model data"}),
            )),
        );
        assert!(out.status.success() && out.stderr.is_empty());
        String::from_utf8(out.stdout).unwrap()
    };
    let codex = &["session-start"][..];
    let claude = &["claude-hook", "SessionStart"][..];
    for args in [codex, claude] {
        assert!(call(args, "startup").contains("Turkish"));
        assert!(call(args, "resume").is_empty());
        assert!(call(args, "compact").contains("Turkish"));
    }
    cfg["line_language"] = "English".into();
    fs::write(
        rt.0.join(".codex/hooks/jarvis_line_config.json"),
        cfg.to_string(),
    )
    .unwrap();
    for args in [codex, claude] {
        let changed = call(args, "resume");
        assert!(
            changed.contains("English")
                && changed.contains("earlier")
                && !changed.contains("Turkish")
        );
        assert!(call(args, "resume").is_empty());
        assert!(call(args, "clear").contains("English"));
    }
    let state = rt.json(STATE);
    for agent in ["codex", "claude"] {
        assert!(state["__speech_hooks__"][agent]["session_ms"].is_number());
    }
    let stamps = state["__speech_sessions__"].to_string();
    for secret in [SESSION, "Secret model data", "English", "Turkish", "/work"] {
        assert!(!stamps.contains(secret));
    }
    cfg["integration_codex_instruction_mode"] = "off".into();
    fs::write(
        rt.0.join(".codex/hooks/jarvis_line_config.json"),
        cfg.to_string(),
    )
    .unwrap();
    assert!(call(codex, "resume").is_empty());
    assert!(call(codex, "startup").is_empty());
}

#[test]
fn claude_stop_only_reads_an_explicit_summary_even_with_old_preferences() {
    let rt = Runtime::new(json!({"integration_claude_enabled":true, "speak_without_prefix":true}));
    for msg in [
        "This is the first sentence.",
        "<!--\nJarvis line: Hidden.\n-->",
        "~~~sh\nJarvis line: Example.\n~~~",
    ] {
        rt.hook(
            "Stop",
            &event("Stop", json!({"last_assistant_message":msg})),
        );
    }
    assert!(rt.lines().is_empty());
    let payload = event(
        "Stop",
        json!({"last_assistant_message":"Private details.\nJarvis line: Two tests passed."}),
    );
    for _ in 0..2 {
        rt.hook("Stop", &payload);
    }
    assert_eq!(rt.lines(), ["Two tests passed."]);
    assert!(!rt.json(QUEUE).to_string().contains("Private details"));
}

#[test]
fn missing_cwd_cannot_rebind_a_cached_project_to_changed_rules() {
    let mut cfg = json!({"integration_claude_enabled":true,"tts":"command","command":["/usr/bin/true","{text}"],
        "fallback_tts":null,"final_chime_enabled":false,"warm_tts":false,
        "project_rules":[{"path":"/example-private","mode":"final_only"}]});
    let rt = Runtime::new(cfg.clone());
    let stop = |cwd: Option<&str>, line: &str| {
        let mut payload = json!({"session_id":SESSION,"hook_event_name":"Stop",
            "last_assistant_message":format!("Jarvis line: {line}")});
        if let Some(path) = cwd {
            payload["cwd"] = path.into();
        }
        rt.hook("Stop", &payload.to_string());
    };
    let latest = || {
        rt.json("jarvis_line_latest_messages.json")["sessions"][format!("claude:{SESSION}")]
            ["latest"]
            .clone()
    };
    let save = |cfg: &Value| {
        let hooks = rt.0.join(".codex/hooks");
        fs::write(hooks.join("next"), cfg.to_string()).unwrap();
        fs::rename(hooks.join("next"), hooks.join("jarvis_line_config.json")).unwrap();
    };
    stop(Some("/example-private/sub"), "Observed.");
    let parent = latest()["project_id"].clone();
    assert!(parent.is_string());
    stop(None, "Original rules.");
    assert_eq!(rt.jobs().last().unwrap()["project_id"], parent);
    let cached = latest();
    assert_eq!(cached["jarvis_line"], "Original rules.");
    cfg["project_rules"]
        .as_array_mut()
        .unwrap()
        .push(json!({"path":"/example-private/sub","mode":"off"}));
    save(&cfg);
    let before = rt.jobs();
    stop(None, "Stale.");
    stop(None, "Still stale.");
    assert_eq!(rt.jobs(), before);
    assert_eq!(latest(), cached);
    stop(Some("/example-private/sub"), "Muted.");
    stop(None, "Still muted.");
    assert_eq!(rt.jobs(), before);
    stop(Some("/example-private/ok"), "Allowed.");
    assert_eq!(rt.lines().last().unwrap(), "Allowed.");
    assert!(!latest().to_string().contains("example-private"));
    assert!(!rt.json(QUEUE).to_string().contains("example-private"));
    let cache = "jarvis_line_latest_messages.json";
    let mut corrupted = rt.json(cache);
    corrupted["sessions"][format!("claude:{SESSION}")]["latest"]["project_id"] =
        "0".repeat(32).into();
    fs::write(rt.0.join(".codex/hooks").join(cache), corrupted.to_string()).unwrap();
    let before = rt.jobs();
    stop(None, "Unknown project.");
    assert_eq!(rt.jobs(), before);
    cfg["project_rules"] = json!([]);
    save(&cfg);
    stop(None, "No rules.");
    assert_eq!(rt.lines().last().unwrap(), "No rules.");
    cfg["project_rules"] = json!([{"path":"/example-private","mode":"off"}]);
    save(&cfg);
    let before = rt.jobs();
    stop(None, "No cached revision.");
    assert_eq!(rt.jobs(), before);
}

#[test]
fn cached_codex_final_without_cwd_must_not_revive_a_stale_project() {
    let mut cfg = json!({"integration_codex_enabled":true,"tts":"command","command":["/usr/bin/true","{text}"],
        "fallback_tts":null,"final_chime_enabled":false,"warm_tts":false,"dedupe_window_seconds":0,
        "project_rules":[{"path":"/example-private","mode":"final_only"}]});
    let rt = Runtime::new(cfg.clone());
    let notify = |event: Value| {
        assert!(rt
            .run(&["notify"], Some(&event.to_string()))
            .status
            .success())
    };
    notify(
        json!({"type":"agent-turn-complete","thread-id":SESSION,"cwd":"/example-private/sub","last-assistant-message":"Jarvis line: Original."}),
    );
    let before = rt.jobs();
    assert_eq!(before.len(), 1);
    assert!(before[0]["project_id"].is_string());
    cfg["project_rules"]
        .as_array_mut()
        .unwrap()
        .push(json!({"path":"/example-private/sub","mode":"off"}));
    fs::write(
        rt.0.join(".codex/hooks/jarvis_line_config.json"),
        cfg.to_string(),
    )
    .unwrap();
    notify(json!({"type":"agent-turn-complete","thread-id":SESSION}));
    assert_eq!(rt.jobs(), before);
}

#[test]
fn codex_notify_requires_verified_cwd_only_when_project_rules_exist() {
    let mut cfg = json!({"integration_codex_enabled":true,"tts":"command","command":["/usr/bin/true","{text}"],
        "fallback_tts":null,"final_chime_enabled":false,"warm_tts":false,
        "project_rules":[{"path":"/muted","mode":"off"}]});
    let rt = Runtime::new(cfg.clone());
    let notify = |cwd: Option<&str>, line: &str| {
        let mut payload = json!({"type":"agent-turn-complete","thread-id":SESSION,
            "last-assistant-message":format!("Jarvis line: {line}")});
        if let Some(path) = cwd {
            payload["cwd"] = path.into();
        }
        assert!(rt
            .run(&["notify"], Some(&payload.to_string()))
            .status
            .success());
    };
    let latest = || rt.json("jarvis_line_latest_messages.json");
    notify(None, "Unknown.");
    assert_eq!((rt.jobs().len(), !latest().is_null()), (0, false));
    notify(Some("/allowed"), "Known.");
    assert_eq!(rt.lines(), ["Known."]);
    let cached = latest();
    notify(Some("relative"), "Invalid.");
    assert_eq!(rt.lines(), ["Known."]);
    assert_eq!(latest(), cached);
    let sessions = rt.0.join(".codex/sessions");
    fs::create_dir_all(&sessions).unwrap();
    let log = sessions.join(format!("rollout-{SESSION}.jsonl"));
    append(
        &log,
        json!({"type":"session_meta","payload":{"id":SESSION,"source":"vscode","cwd":"/allowed"}}),
    );
    notify(None, "From transcript.");
    assert_eq!(rt.lines(), ["From transcript."]);
    append(
        &log,
        json!({"type":"turn_context","payload":{"cwd":"/muted/sub"}}),
    );
    notify(None, "Muted.");
    assert_eq!(rt.lines(), ["From transcript."]);
    cfg["project_rules"] = json!([]);
    let unrestricted = Runtime::new(cfg);
    let event = json!({"type":"agent-turn-complete","thread-id":SESSION,
        "last-assistant-message":"Jarvis line: No rules."});
    assert!(unrestricted
        .run(&["notify"], Some(&event.to_string()))
        .status
        .success());
    assert_eq!(unrestricted.lines(), ["No rules."]);
}
