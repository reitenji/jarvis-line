use super::*;
use serde_json::{json, Value};
use std::io::Write;

fn job(key: &str, phase: &str) -> Value {
    json!({"session_key": key, "phase": phase, "jarvis_line": "Private sample",
        "enqueued_ts_ms": 1000})
}

#[test]
fn a_timer_discards_the_backlog_and_a_stop_has_an_inclusive_cutoff() {
    let mut cfg = json!({"snooze_until_ms": 2000, "attention_enabled": true});
    assert_eq!(
        super::super::transcript_since(&cfg, "codex", false, 1999),
        0
    );
    assert_eq!(
        super::super::transcript_since(&cfg, "codex", false, 2000),
        2000
    );
    for phase in ["attention", "commentary", "final"] {
        let j = job("codex:user", phase);
        assert_eq!(check(&cfg, &j, 1500), Err("snoozed"));
        assert_eq!(check(&cfg, &j, 2100), Err("snoozed"));
    }
    let mut j = job("codex:user", "final");
    j["enqueued_ts_ms"] = 2000.into();
    assert_eq!(check(&cfg, &j, 2000), Ok(()));
    cfg["silence_before_ms"] = 2000.into();
    assert_eq!(check(&cfg, &j, 2000), Err("stopped"));
    j["enqueued_ts_ms"] = 2001.into();
    assert_eq!(check(&cfg, &j, 2002), Ok(()));
    assert_eq!(super::super::active_since(&cfg, "codex", false), 2001);
}

#[test]
fn game_mode_only_allows_opted_in_attention() {
    let mut cfg = json!({"game_mode":"on","speak_mode":"both"});
    assert_eq!(
        check(&cfg, &job("codex:x", "final"), 1000),
        Err("game_mode")
    );
    assert_eq!(
        check(&cfg, &job("codex:x", "commentary"), 1000),
        Err("game_mode")
    );
    let attention = job("codex:x", "attention");
    assert_eq!(check(&cfg, &attention, 1000), Err("attention_disabled"));
    cfg["attention_enabled"] = true.into();
    assert_eq!(check(&cfg, &attention, 1000), Ok(()));
    cfg["speech_enabled"] = false.into();
    assert_eq!(check(&cfg, &attention, 1000), Err("speech_disabled"));
    assert!(game_active(&json!({"game_mode":"auto"}), || true));
    assert!(!game_active(&json!({"game_mode":"off"}), || panic!(
        "unexpected probe"
    )));
    assert!(!game_active(&json!({}), || panic!("unexpected probe")));
}

#[test]
fn project_inheritance_respects_component_boundaries_and_assistant_limits() {
    let base = std::env::temp_dir().join("private-project");
    let child = base.join("nested");
    let mut cfg = json!({"speak_mode":"final_only", "volume":0.9, "project_rules":[
        {"path": child, "mode":"commentary_and_final","volume_percent":31},
        {"path": base, "mode":"off"}]});
    let mut j = job("codex:private", "commentary");
    assert_eq!(
        project(&cfg, Some(&base.with_file_name("private-project-other"))),
        None
    );
    let key = project(&cfg, Some(&child.join("src"))).unwrap();
    j["project_id"] = key.into();
    assert!(!j.to_string().contains("private-project"));
    assert_eq!(check(&cfg, &j, 1000), Ok(()));
    let mut effective = cfg.clone();
    apply_output(&mut effective, &j);
    assert_eq!(effective["volume"], 0.31);
    let meta = details(&cfg, &j, "allowed");
    assert_eq!(meta["setting"], "commentary_and_final");
    assert_eq!(meta["rule"], "project");
    assert_eq!(meta["source"], "codex");
    assert_eq!(meta["phase"], "commentary");
    assert!(!meta.to_string().to_lowercase().contains("private"));
    cfg["integration_codex_speak_mode"] = "final_only".into();
    assert_eq!(check(&cfg, &j, 1000), Err("speak_mode"));
    cfg["integration_codex_speak_mode"] = "inherit".into();
    cfg["speak_mode"] = "off".into();
    assert_eq!(check(&cfg, &j, 1000), Err("speak_mode"));
    cfg["speak_mode"] = "both".into();
    cfg["project_rules"][0]["volume_percent"] = 0.into();
    assert_eq!(check(&cfg, &j, 1000), Err("project_muted"));
    j["project_id"] = project(&cfg, Some(&base)).unwrap().into();
    assert_eq!(check(&cfg, &j, 1000), Err("speak_mode"));
}

#[test]
fn transcript_context_survives_resume_without_following_copied_headers() {
    let path = std::env::temp_dir().join("project");
    let mut file = tempfile::tempfile().unwrap();
    let header =
        json!({"type":"session_meta","payload":{"cwd":path,"id":"child","source":"subagent"}});
    writeln!(file, "{header}").unwrap();
    writeln!(
        file,
        "{}",
        json!({"type":"session_meta","payload":{"cwd":path.join("parent")}})
    )
    .unwrap();
    let mut origin = super::super::CodexOrigin::from_file(&mut file).unwrap();
    assert_eq!(origin.cwd(), Some(path.as_path()));
    origin.accepts(&json!({"type":"event_msg","payload":{"type":"thread_settings_applied","thread_id":"child"}}), true);
    let live = path.join("live");
    origin.accepts(&json!({"type":"turn_context","payload":{"cwd":live}}), true);
    assert_eq!(origin.cwd(), Some(live.as_path()));
}

#[test]
fn voice_overrides_are_private_and_cannot_enable_an_assistant_or_a_child() {
    let model = std::env::temp_dir().join("private-model.onnx");
    let mut cfg = json!({"tts":"kokoro", "claude_piper_model":model, "codex_piper_model":""});
    let j = job("claude:private", "final_answer");
    assert_eq!(check(&cfg, &j, 1000), Err("assistant_disabled"));
    cfg["integration_claude_enabled"] = true.into();
    assert_eq!(
        check(&cfg, &job("claude:abc/agent:agent-private", "final"), 1000),
        Err("subagent_disabled")
    );
    apply_output(&mut cfg, &job("codex:x", "final"));
    assert_eq!(cfg["tts"], "kokoro");
    apply_output(&mut cfg, &j);
    assert_eq!(cfg["tts"], "piper");
    assert_eq!(cfg["piper_model_path"], json!(model));
    let meta = details(&cfg, &j, "allowed");
    assert_eq!(meta["phase"], "final");
    assert_eq!(meta["assistant_voice"], true);
    assert!(!meta.to_string().contains("private"));
}

#[test]
fn repeat_window_is_per_session_cross_phase_and_bounded_by_success() {
    let mut state = json!({});
    let cfg = json!({"repeat_window_seconds":5});
    let first = job("codex:x", "commentary");
    let matching = job("codex:x", "final");
    assert!(!repeated(&state, &cfg, &matching, 2100));
    remember(&mut state, &cfg, &first, 2000);
    assert!(repeated(&state, &cfg, &matching, 6999));
    assert!(!repeated(&state, &cfg, &matching, 7000));
    assert!(!repeated(&state, &cfg, &job("claude:x", "final"), 2001));
    assert!(!repeated(
        &state,
        &json!({"repeat_window_seconds":0}),
        &matching,
        2001
    ));
    assert!(!state.to_string().contains("Private"));
    assert!(!state.to_string().contains("codex:x"));
}

#[test]
fn playback_marker_never_writes_over_unrelated_content() {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join(".jarvis-speaking");
    {
        let _marker = Speaking::start(temp.path());
        assert!(file.is_file());
    }
    assert!(!file.exists());
    std::fs::write(&file, b"JL1\n").unwrap();
    drop(Speaking::start(temp.path()));
    assert!(!file.exists(), "recovered after a crashed worker");
    std::fs::write(&file, b"unrelated").unwrap();
    drop(Speaking::start(temp.path()));
    assert_eq!(std::fs::read(file).unwrap(), b"unrelated");
}

#[test]
fn diagnostics_do_not_forward_arbitrary_fields_from_a_queued_document() {
    let mut meta = json!({});
    trace_identity(
        &mut meta,
        &json!({"session_key":"private-adapter:private-session",
        "message_id":"/private/document","phase":"private-phase","attention_type":"private-alert"}),
    );
    assert_eq!(meta["source"], "manual");
    assert!(!meta.to_string().contains("private"));
}

#[cfg(windows)]
#[test]
fn windows_projects_accept_verbatim_paths_and_component_case_variants() {
    let cfg = json!({"project_rules":[{"path":r"C:\MyRepo","mode":"off"}]});
    let id = project(&cfg, Some(Path::new(r"\\?\C:\myrepo\src"))).unwrap();
    assert_eq!(project(&cfg, Some(Path::new("c:/MyRepo/"))), Some(id));
    assert_eq!(project(&cfg, Some(Path::new("c:/MyRepo/../other"))), None);
}

#[test]
fn a_connector_between_labels_needs_both_values() {
    let template = "{assistant} in {project}: {line}";
    for (key, folder, expected) in [
        ("claude:x", None, "Claude: Done."),
        ("custom:x", Some("app"), "app: Done."),
        ("custom:x", None, "Done."),
    ] {
        assert_eq!(render(template, "Done.", key, folder), expected);
    }
    assert_eq!(
        render(
            "{project} avec {assistant}: {line}",
            "Fini.",
            "codex:x",
            None
        ),
        "Codex: Fini."
    );
}

#[test]
fn template_names_the_assistant_and_the_working_folder() {
    let key = "claude:0a1b2c3d-1111-4222-8333-444455556666";
    let t = "{assistant} in {project}: {line}";
    assert_eq!(
        render(t, "Tests pass.", key, Some("jarvis line")),
        "Claude in jarvis line: Tests pass."
    );
    assert_eq!(render("{line}", "Tests pass.", key, None), "Tests pass.");
    assert_eq!(
        render("Jarvis says: {line}", "Done.", "codex:x", None),
        "Jarvis says: Done."
    );
    // A value that is unknown takes its separator with it.
    assert_eq!(render("{project}: {line}", "Done.", key, None), "Done.");
    assert_eq!(
        render("{assistant} ({project}) - {line}", "Done.", key, None),
        "Claude Done."
    );
    assert_eq!(
        render("{assistant}, {line}", "Done.", "custom:session", None),
        "Done."
    );
    assert_eq!(
        render("{line} from {assistant}", "Done.", "antigravity:x", None),
        "Done. from Antigravity"
    );
    // Placeholders written by the agent are spoken as they are, and other braces survive.
    assert_eq!(
        render("{project}: {line}", "Use {project} here.", key, Some("app")),
        "app: Use {project} here."
    );
    assert_eq!(
        render("{unknown} {line}", "Done.", key, None),
        "{unknown} Done."
    );
}

#[test]
fn folder_is_a_spoken_name_and_never_a_path() {
    use std::path::Path;
    assert_eq!(
        folder(Some(Path::new("/Users/me/dev/jarvis-line"))).as_deref(),
        Some("jarvis line")
    );
    assert_eq!(
        folder(Some(Path::new("/srv/my_app.web/"))).as_deref(),
        Some("my app web")
    );
    assert_eq!(folder(Some(Path::new("/"))), None);
    assert_eq!(folder(None), None);
    let long = format!("/work/{}", "a".repeat(90));
    assert_eq!(folder(Some(Path::new(&long))).unwrap().len(), 48);
}
