#![cfg(unix)]
//! Antigravity integration: the Stop and PostInvocation hooks and the hooks.json installer.
use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::time::SystemTime;

const QUEUE: &str = "jarvis_line_audio_queue.json";
const ID: &str = "0a1b2c3d-1111-4222-8333-444455556666";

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
            hooks.join(".jarvis_line_state.json"),
            json!({"__audio_worker__":{"pid":std::process::id(),"instance":"test-consumer","mode":"audio","heartbeat_ts_ms":now}}).to_string(),
        )
        .unwrap();
        Self(root)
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
    fn run(&self, args: &[&str], stdin: &str) -> Output {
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
            .write_all(stdin.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    }
    /// Antigravity parses hook output strictly: always an empty JSON object, never a failure.
    #[track_caller]
    fn hook(&self, event: &str, payload: &str) {
        let out = self.run(&["antigravity-hook", event], payload);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout), "{}\n", "{out:?}");
        assert!(out.stderr.is_empty(), "{out:?}");
    }
    fn logs(&self, id: &str) -> PathBuf {
        let dir = self
            .0
            .join(".gemini/antigravity-cli/brain")
            .join(id)
            .join(".system_generated/logs");
        fs::create_dir_all(&dir).unwrap();
        dir
    }
    fn write(&self, id: &str, records: &[Value]) {
        let body: String = records.iter().map(|r| format!("{r}\n")).collect();
        fs::write(self.logs(id).join("transcript_full.jsonl"), body).unwrap();
    }
    fn event(&self, name: &str, id: &str, extra: Value) -> String {
        let mut p = json!({"conversationId":id,"rootConversationId":ID,"hookEventName":name,"cwd":"/work",
            "transcriptPath":self.logs(id).join("transcript_full.jsonl")});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        p.to_string()
    }
    fn jobs(&self) -> Vec<Value> {
        fs::read(self.0.join(".codex/hooks").join(QUEUE))
            .ok()
            .and_then(|v| serde_json::from_slice::<Value>(&v).ok())
            .and_then(|v| v["jobs"].as_array().cloned())
            .unwrap_or_default()
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        let _ = self.run(&["stop"], "");
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn user() -> Value {
    json!({"type":"USER_INPUT","status":"DONE","source":"USER_EXPLICIT","content":"Do the work."})
}
fn planner(content: &str, calls: Value) -> Value {
    json!({"type":"PLANNER_RESPONSE","status":"DONE","source":"MODEL","content":content,"tool_calls":calls})
}
fn finished() -> Value {
    json!({"terminationReason":"NO_TOOL_CALL","fullyIdle":true})
}

#[test]
fn stop_speaks_the_final_reply_from_the_transcript() {
    let rt = Runtime::new(json!({"integration_antigravity_enabled":true}));
    rt.write(
        ID,
        &[
            user(),
            planner("Private body.\nJarvis line: The build is green.", json!([])),
        ],
    );

    // None of these may queue speech, and all must still answer with an empty object.
    rt.hook("Stop", "not json");
    rt.hook("Stop", &rt.event("PostInvocation", ID, finished()));
    rt.hook(
        "Stop",
        &rt.event("Stop", ID, json!({"terminationReason":"USER_CANCELED"})),
    );
    rt.hook("PostInvocation", &rt.event("PostInvocation", ID, json!({})));
    let child = "9f8e7d6c-1111-4222-8333-444455556666";
    rt.write(
        child,
        &[user(), planner("Jarvis line: Subtask done.", json!([]))],
    );
    rt.hook("Stop", &rt.event("Stop", child, finished()));
    let mut elsewhere: Value = serde_json::from_str(&rt.event("Stop", ID, finished())).unwrap();
    fs::write(
        rt.0.join("transcript.jsonl"),
        planner("Jarvis line: Planted.", json!([])).to_string(),
    )
    .unwrap();
    elsewhere["transcriptPath"] = json!(rt.0.join("transcript.jsonl"));
    rt.hook("Stop", &elsewhere.to_string());
    assert!(rt.jobs().is_empty());

    rt.hook("Stop", &rt.event("Stop", ID, finished()));
    let jobs = rt.jobs();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0]["session_key"], format!("antigravity:{ID}"));
    assert_eq!(jobs[0]["phase"], "final");
    assert_eq!(jobs[0]["jarvis_line"], "The build is green.");
    assert!(!fs::read_to_string(rt.0.join(".codex/hooks").join(QUEUE))
        .unwrap()
        .contains("Private body"));
}

#[test]
fn progress_needs_commentary_mode_and_a_reply_that_called_tools() {
    let rt = Runtime::new(
        json!({"integration_antigravity_enabled":true,"dedupe_window_seconds":0,
        "integration_antigravity_speak_mode":"commentary_and_final"}),
    );
    let tool = json!({"type":"GENERIC","status":"DONE","source":"MODEL","content":"ok"});
    rt.write(
        ID,
        &[
            user(),
            planner(
                "Jarvis line: Running the tests.",
                json!([{"name":"run_command","args":{}}]),
            ),
            tool,
        ],
    );
    rt.hook(
        "PostInvocation",
        &rt.event("PostInvocation", ID, json!({"invocationNum":0})),
    );
    // A Stop that finds only a progress reply has no final line to speak.
    rt.hook("Stop", &rt.event("Stop", ID, finished()));
    let jobs = rt.jobs();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0]["phase"], "commentary");
    assert_eq!(jobs[0]["jarvis_line"], "Running the tests.");
}

#[test]
fn project_can_enable_progress_when_the_assistant_inherits() {
    let rt = Runtime::new(json!({"integration_antigravity_enabled":true,
        "speak_mode":"final_only","project_rules":[{"path":"/work","mode":"commentary_and_final"}]}));
    rt.write(
        ID,
        &[
            user(),
            planner("Jarvis line: Testing.", json!([{"name":"run_command"}])),
        ],
    );
    rt.hook(
        "PostInvocation",
        &rt.event("PostInvocation", ID, json!({"cwd":"/elsewhere"})),
    );
    assert!(rt.jobs().is_empty());
    rt.hook("PostInvocation", &rt.event("PostInvocation", ID, json!({})));
    assert_eq!(rt.jobs().len(), 1);
}

#[test]
fn a_disabled_integration_stays_silent_but_still_answers() {
    let rt = Runtime::new(json!({}));
    rt.write(ID, &[user(), planner("Jarvis line: Done.", json!([]))]);
    rt.hook("Stop", &rt.event("Stop", ID, finished()));
    assert!(rt.jobs().is_empty());
}

#[test]
fn install_and_uninstall_manage_one_named_entry() {
    let rt = Runtime::editable(json!({}));
    let file = rt.0.join(".gemini/config/hooks.json");
    let read = || serde_json::from_str::<Value>(&fs::read_to_string(&file).unwrap()).unwrap();
    assert!(rt.run(&["uninstall", "antigravity"], "").status.success());
    assert!(!rt.0.join(".gemini").exists());

    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let other = json!({"lint":{"PostToolUse":[{"matcher":"run_command","hooks":[{"command":"./lint.sh"}]}]}});
    fs::write(&file, other.to_string()).unwrap();
    let out = rt.run(&["install", "antigravity"], "");
    assert!(out.status.success(), "{out:?}");
    let doc = read();
    assert_eq!(doc["lint"], other["lint"]);
    for event in ["Stop", "PostInvocation"] {
        let command = doc["jarvis-line"][event][0]["command"].as_str().unwrap();
        assert!(
            command.ends_with(&format!("jarvis-line antigravity-hook {event}")),
            "{command}"
        );
    }
    let report = rt.run(&["integrations", "get", "--json"], "");
    let report: Value = serde_json::from_slice(&report.stdout).unwrap();
    assert_eq!(
        report["antigravity"],
        json!({"enabled":true,"registered":true,"speak_mode":"inherit","subagents":false})
    );

    let out = rt.run(&["uninstall", "antigravity"], "");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "Removed 2 Antigravity hook(s)."
    );
    assert_eq!(read(), other);
    let report = rt.run(&["integrations", "get", "--json"], "");
    let report: Value = serde_json::from_slice(&report.stdout).unwrap();
    assert_eq!(report["antigravity"]["enabled"], false);

    fs::write(&file, "{ not json").unwrap();
    assert!(!rt.run(&["install", "antigravity"], "").status.success());
    assert_eq!(fs::read_to_string(&file).unwrap(), "{ not json");
}

#[test]
fn setup_plan_accepts_antigravity_only_as_its_own_target() {
    let rt = Runtime::new(json!({}));
    let printed = rt.run(
        &[
            "instructions",
            "print",
            "antigravity",
            "--language",
            "English",
        ],
        "",
    );
    assert!(printed.status.success(), "{printed:?}");
    assert!(String::from_utf8_lossy(&printed.stdout).contains("Jarvis line:"));
    let plan = json!({"version":1,"tts":"system","speak_mode":"off","language":"English",
        "agent_target":"codex","instruction_scope":"project","start_runtime":false,
        "install_antigravity_hook":true});
    let out = rt.run(&["setup", "apply", "--stdin", "--json"], &plan.to_string());
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["ok"], false);
    assert_eq!(
        report["error"],
        "Antigravity hook installation requires the antigravity target"
    );
    assert!(!rt.0.join(".gemini").exists());
}

#[test]
fn message_template_can_name_the_assistant_and_project() {
    let rt = Runtime::new(json!({"integration_antigravity_enabled":true,
        "message_template":"{assistant} in {project}: {line}"}));
    rt.write(
        ID,
        &[
            user(),
            planner("Jarvis line: The build is green.", json!([])),
        ],
    );
    let mut stop = finished();
    stop["cwd"] = "/Users/me/dev/my-app".into();
    rt.hook("Stop", &rt.event("Stop", ID, stop));
    let jobs = rt.jobs();
    assert_eq!(jobs.len(), 1);
    assert_eq!(
        jobs[0]["jarvis_line"],
        "Antigravity in my app: The build is green."
    );
    assert!(!fs::read_to_string(rt.0.join(".codex/hooks").join(QUEUE))
        .unwrap()
        .contains("/Users/me"));
}
