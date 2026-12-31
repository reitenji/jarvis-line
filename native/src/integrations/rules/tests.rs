use super::*;
use serde_json::{json, Value};
use std::io::Write;

fn job(key: &str, phase: &str) -> Value {
    json!({"session_key": key, "phase": phase, "jarvis_line": "Private sample",
        "enqueued_ts_ms": 1000})
}

#[test]
fn restarting_listening_expires_old_audio_and_preserves_a_later_stop() {
    let state = json!({"__runtime__":{"silence_before_ms":1000}});
    let mut cfg = json!({});
    let mut reply = job("codex:one", "final");
    apply_runtime_cutoff(&mut cfg, runtime_cutoff(&state));
    assert_eq!(check(&cfg, &reply, 1010), Err("stopped"));
    reply["enqueued_ts_ms"] = 1001.into();
    assert!(check(&cfg, &reply, 1010).is_ok());
    cfg["silence_before_ms"] = 1005.into();
    apply_runtime_cutoff(&mut cfg, runtime_cutoff(&state));
    assert_eq!(check(&cfg, &reply, 1010), Err("stopped"));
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
    let mut child = matching.clone();
    child["subagent"] = true.into();
    assert!(!repeated(&state, &cfg, &child, 2100));
    remember(&mut state, &cfg, &child, 2200);
    assert!(repeated(&state, &cfg, &child, 7000));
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
    trace_identity(&mut meta, &json!({"message_id":"private-external-id"}));
    assert!(!meta.to_string().contains("private"));
    assert_eq!(meta["message_id"].as_str().unwrap().len(), 20);
    let original = "0baffbeef00112233445";
    trace_identity(&mut meta, &json!({"message_id":original}));
    assert_eq!(meta["message_id"], original);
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

#[test]
fn speech_profiles_route_by_assistant_and_language_and_keep_fallbacks() {
    let path = std::env::temp_dir().join("other.onnx");
    let cfg = json!({"tts":"kokoro","line_language":"English","codex_piper_model":path,
    "speech_profiles":[
      {"agent":"codex","language":"Turkish","pinned":true,"voice":{"tts":"system","system_voice":"Yelda"},"style":"Warm","instructions":"Keep this private."},
      {"agent":"codex","language":"English","voice":{"tts":"system","system_voice":"Daniel"}},
      {"agent":"claude","language":"English","voice":{"tts":"system","system_voice":"Ava"}}
    ]});
    let codex = job("codex:one", "final_answer");
    let details = details(&cfg, &codex, "allowed");
    assert_eq!(details["backend"], "system");
    assert_eq!(details["assistant_voice"], true);
    assert!(!details.to_string().contains("private"));
    for (agent, voice) in [("codex:one", "Yelda"), ("claude:two", "Ava")] {
        let mut current = cfg.clone();
        apply_output(&mut current, &job(agent, "final_answer"));
        assert_eq!(current["system_voice"], voice);
    }
    let mut current = cfg.clone();
    current["speech_profiles"][0]["pinned"] = false.into();
    apply_output(&mut current, &codex);
    assert_eq!(current["system_voice"], "Daniel");
    let mut current = cfg.clone();
    current["speech_profiles"][0]["voice"] = json!({"tts":"command","command":"invalid"});
    apply_output(&mut current, &codex);
    assert_eq!(current["tts"], "piper");
    let mut system = cfg.clone();
    system["system_voice"] = "Yelda".into();
    system["speech_profiles"][0]["voice"]["system_voice"] = Value::Null;
    apply_output(&mut system, &codex);
    assert_eq!(system["tts"], "system");
    assert!(system["system_voice"].is_null());

    let mut manual = cfg.clone();
    apply_output(&mut manual, &job("manual", "final_answer"));
    assert_eq!(manual["tts"], "kokoro");
}

#[test]
fn independent_speech_events_follow_the_assistant_and_child_settings() {
    for agent in ["codex", "claude"] {
        for mask in 0..16 {
            let mode = match mask & 3 {
                0 if mask == 0 => "off",
                0 => "requests_only",
                1 => "commentary_only",
                2 => "final_only",
                _ => "commentary_and_final",
            };
            let kind = match mask & 12 {
                4 => "permission_request",
                8 => "input_required",
                _ => "both",
            };
            let mut cfg = json!({"integration_claude_enabled":true,"speak_mode":"final_only"});
            cfg[format!("integration_{agent}_speak_mode")] = mode.into();
            cfg[format!("integration_{agent}_request_kind")] = kind.into();
            cfg[format!("integration_{agent}_attention_enabled")] = (mask & 12 != 0).into();
            for (bit, phase, request) in [
                (1, "commentary", ""),
                (2, "final_answer", ""),
                (4, "attention", "permission_request"),
                (8, "attention", "input_required"),
            ] {
                let mut j = job(&format!("{agent}:one"), phase);
                j["attention_type"] = request.into();
                let expected = mask & bit != 0;
                assert_eq!(
                    check(&cfg, &j, 1000).is_ok(),
                    expected,
                    "{agent} {mask} {bit}"
                );
                j["session_key"] = format!("{agent}:one/agent:b").into();
                cfg[format!("integration_{agent}_subagents")] = false.into();
                assert_eq!(check(&cfg, &j, 1000), Err("subagent_disabled"));
                cfg[format!("integration_{agent}_subagents")] = true.into();
                assert_eq!(check(&cfg, &j, 1000).is_ok(), expected);
            }
        }
    }
}

#[test]
fn progress_only_cannot_reenable_project_finals_or_unknown_alerts() {
    let folder = std::env::temp_dir().join("progress-only");
    let mut cfg = json!({"integration_codex_speak_mode":"commentary_only",
        "integration_codex_request_kind":"input_required","attention_enabled":true,
        "project_rules":[{"path":folder, "mode":"final_only"}]});
    let mut j = job("codex:one", "commentary");
    j["project_id"] = project(&cfg, Some(&folder)).unwrap().into();
    assert_eq!(check(&cfg, &j, 1000), Err("speak_mode"));
    j["phase"] = "final".into();
    assert_eq!(check(&cfg, &j, 1000), Err("speak_mode"));
    cfg["project_rules"][0]["mode"] = "commentary_and_final".into();
    assert_eq!(check(&cfg, &j, 1000), Err("speak_mode"));
    j["phase"] = "attention".into();
    assert_eq!(check(&cfg, &j, 1000), Err("attention_disabled"));
    j["attention_type"] = "input_required".into();
    assert_eq!(check(&cfg, &j, 1000), Ok(()));
    cfg["speak_mode"] = "off".into();
    assert_eq!(check(&cfg, &j, 1000), Err("speak_mode"));
}

#[test]
fn assistant_requests_only_is_scoped_and_respects_mute_and_children() {
    let mut cfg = json!({"integration_codex_speak_mode":"requests_only","integration_claude_enabled":true, "integration_codex_volume_percent":35});
    let request = job("codex:a", "attention");
    assert_eq!(check(&cfg, &request, 1000), Ok(()));
    for phase in ["commentary", "final_answer"] {
        assert_eq!(check(&cfg, &job("codex:a", phase), 1000), Err("speak_mode"));
    }
    assert_eq!(
        check(&cfg, &job("claude:a", "attention"), 1000),
        Err("attention_disabled")
    );
    assert_eq!(check(&cfg, &job("claude:a", "final_answer"), 1000), Ok(()));
    let child = job("codex:a/agent:b", "attention");
    assert_eq!(check(&cfg, &child, 1000), Err("subagent_disabled"));
    cfg["integration_codex_subagents"] = true.into();
    assert_eq!(check(&cfg, &child, 1000), Ok(()));
    cfg["integration_codex_speak_mode"] = "final_only".into();
    cfg["integration_codex_attention_enabled"] = true.into();
    assert!(check(&cfg, &request, 1000).is_ok());
    cfg["attention_enabled"] = true.into();
    cfg["integration_codex_attention_enabled"] = false.into();
    assert_eq!(check(&cfg, &request, 1000), Err("attention_disabled"));
    cfg["integration_codex_speak_mode"] = "requests_only".into();
    cfg["speech_enabled"] = false.into();
    assert_eq!(check(&cfg, &request, 1000), Err("speech_disabled"));
    apply_output(&mut cfg, &request);
    assert_eq!(cfg["volume"], 0.35);
}

#[test]
fn delivery_status_uses_only_real_assistant_jobs_and_no_message_text() {
    let mut state = json!({});
    let job =
        json!({"session_key":"codex:secret-key","phase":"final","jarvis_line":"Secret speech"});
    assert!(remember(&mut state, &json!({}), &job, 12345));
    assert_eq!(state["__speech_hooks__"]["codex"]["played_ms"], 12345);
    assert!(!state.to_string().contains("secret-key"));
    assert!(!state.to_string().contains("Secret speech"));
    assert!(!remember(
        &mut state,
        &json!({}),
        &json!({"phase":"final"}),
        12346
    ));
}

#[test]
fn independent_announcements_follow_audible_speaker_and_project_changes() {
    for speaker in ["off", "on_change", "every_update"] {
        for project in ["off", "on_change", "every_update"] {
            let cfg = json!({"integration_codex_announce_speaker":speaker,"integration_codex_announce_project":project});
            let mut state = json!({});
            for (i, (key, folder, changed_voice, changed_project)) in [
                ("codex:a", "Delta", true, true),
                ("codex:a", "Delta", false, false),
                ("codex:b", "Delta", true, false),
                ("codex:b", "Orbit", false, true),
                ("codex:b", "Orbit", false, false),
            ]
            .into_iter()
            .enumerate()
            {
                let mut j = job(key, "final");
                j["speaker_project"] = folder.into();
                let say_voice =
                    speaker == "every_update" || (speaker == "on_change" && changed_voice);
                let say_project =
                    project == "every_update" || (project == "on_change" && changed_project);
                let name = if key == "codex:a" {
                    "Codex 1"
                } else {
                    "Codex 2"
                };
                let lead = match (say_voice, say_project) {
                    (true, true) => format!("{name}, {folder}. "),
                    (true, false) => format!("{name}. "),
                    (false, true) => format!("{folder}. "),
                    _ => String::new(),
                };
                for _ in 0..2 {
                    assert_eq!(
                        spoken_update(&state, &cfg, &j),
                        format!("{lead}Private sample"),
                        "{speaker} {project} {i}"
                    );
                }
                remember(&mut state, &cfg, &j, 1000 + i as i64);
                assert!(!state.to_string().contains(folder));
            }
        }
    }
}

#[test]
fn independent_project_never_repeats_a_template_or_reads_paths() {
    let mut cfg = json!({"integration_codex_announce_project":"every_update"});
    let mut j = job("codex:a", "final");
    for bad in ["", "../private", r"C:\private", "bad\nname"] {
        j["speaker_project"] = bad.into();
        assert_eq!(spoken_update(&json!({}), &cfg, &j), "Private sample");
    }
    j["speaker_project"] = "Delta".into();
    assert_eq!(spoken_update(&json!({}), &cfg, &j), "Delta. Private sample");
    cfg["message_template"] = "{project}: {line}".into();
    assert_eq!(spoken_update(&json!({}), &cfg, &j), "Private sample");
    cfg["message_template"] = "{line}".into();
    cfg["integration_codex_max_spoken_chars"] = 15.into();
    assert_eq!(spoken_update(&json!({}), &cfg, &j), "Delta. Private sample");
}

#[test]
fn speaker_changes_follow_successful_audio_across_agents_not_submissions() {
    let mut cfg = json!({"integration_codex_announce_speaker":"on_change", "integration_claude_announce_speaker":"every_update"});
    let a = job("codex:private-first", "final");
    let mut b = job("codex:private-second", "commentary");
    b["subagent"] = true.into();
    b["speaker_role"] = "reviewer".into();
    b["speaker_project"] = "Example".into();
    let c = job("claude:private-third/agent:agent-ab1", "attention");
    let mut state = json!({});
    assert_eq!(spoken_update(&state, &cfg, &a), "Codex 1. Private sample");
    remember(&mut state, &cfg, &a, 1001);
    assert_eq!(spoken_update(&state, &cfg, &a), "Private sample");
    remember(&mut state, &cfg, &a, 1002);
    // Preparing B's speech and then cancelling it never changes the last audible speaker.
    assert_eq!(
        spoken_update(&state, &cfg, &b),
        "Codex, reviewer 2. Private sample"
    );
    assert_eq!(spoken_update(&state, &cfg, &a), "Private sample");
    remember(&mut state, &cfg, &b, 1003);
    assert_eq!(spoken_update(&state, &cfg, &a), "Codex 1. Private sample");
    remember(&mut state, &cfg, &a, 1004);
    for n in 0..2 {
        assert_eq!(
            spoken_update(&state, &cfg, &c),
            "Claude, agent 3. Private sample"
        );
        remember(&mut state, &cfg, &c, 1005 + n);
    }
    cfg["integration_codex_announce_project"] = true.into();
    assert_eq!(
        spoken_update(&state, &cfg, &b),
        "Codex, reviewer 2, Example. Private sample"
    );
    cfg["integration_codex_announce_speaker"] = "off".into();
    assert_eq!(spoken_update(&state, &cfg, &b), "Private sample");
    remember(&mut state, &cfg, &b, 1007);
    assert!(!state.to_string().contains("private-"));
    assert!(!state.to_string().contains("Private sample"));
    assert!(!state.to_string().contains("Example"));
    assert_eq!(spoken_update(&state, &json!({}), &a), "Private sample");
    assert_eq!(
        spoken_update(&state, &cfg, &job("manual", "final")),
        "Private sample"
    );
}

#[test]
fn speaker_roles_are_local_and_never_use_a_supplied_name_or_path() {
    let mut cfg = json!({"integration_codex_announce_speaker":"every_update","integration_codex_announce_project":true,
        "speech_profiles":[{"agent":"codex","language":"Turkish","pinned":true}]});
    let mut b = job("codex:private", "final");
    b["subagent"] = true.into();
    assert_eq!(
        spoken_update(&json!({}), &cfg, &job("codex:private", "final")),
        "Kodeks 1 konuşuyor. Private sample"
    );
    b["speaker_role"] = "private role".into();
    b["speaker_project"] = "/private/folder".into();
    assert_eq!(
        spoken_update(&json!({}), &cfg, &b),
        "Kodeks, ajan 1 konuşuyor. Private sample"
    );
    b["speaker_role"] = "reviewer".into();
    assert_eq!(
        spoken_update(&json!({}), &cfg, &b),
        "Kodeks, inceleyici 1 konuşuyor. Private sample"
    );
    cfg["message_template"] = "{assistant} in {project}: {line}".into();
    b["speaker_project"] = "Project".into();
    b["jarvis_line"] = "Codex in Project: Tests passed.".into();
    let text = spoken_update(&json!({}), &cfg, &b);
    assert_eq!(text.matches("Codex").count(), 1);
    assert_eq!(text.matches("Project").count(), 1);
    assert!(text.contains("inceleyici"));
    assert!(text.contains("Tests passed."));
    cfg["max_spoken_chars"] = 10.into();
    b["jarvis_line"] = "Tests OK.".into();
    assert_eq!(
        spoken_update(&json!({}), &cfg, &b),
        "inceleyici 1 konuşuyor. Tests OK."
    );
}

#[test]
fn only_an_observed_primary_completion_can_verify_speech() {
    let mut state = json!({});
    let cfg = json!({});
    for (key, phase, observed) in [
        ("codex:private", "final", false),
        ("codex:private", "commentary", true),
        ("codex:private", "attention", true),
        ("manual:test", "final", true),
        ("claude:first/agent:second", "final", true),
    ] {
        let mut event = job(key, phase);
        event["assistant_update"] = observed.into();
        remember(&mut state, &cfg, &event, 1090);
        assert!(super::super::speech_hook_status(&state, &cfg)["codex"]["outcome"].is_null());
        assert!(super::super::speech_hook_status(&state, &cfg)["claude"]["outcome"].is_null());
    }
    let mut event = job("codex:private", "final_answer");
    event["assistant_update"] = true.into();
    event["subagent"] = true.into();
    remember(&mut state, &cfg, &event, 1100);
    assert!(super::super::speech_hook_status(&state, &cfg)["codex"]["outcome"].is_null());
    event["subagent"] = false.into();
    remember(&mut state, &cfg, &event, 1150);
    let report = super::super::speech_hook_status(&state, &cfg);
    assert_eq!(report["codex"]["outcome"], "completed");
    assert_eq!(report["codex"]["outcome_ms"], 1150);
    assert!(!report.to_string().contains("private"));
    assert!(!report.to_string().contains("Private sample"));
    remember(&mut state, &json!({"volume":0}), &event, 1200);
    assert_eq!(
        super::super::speech_hook_status(&state, &cfg)["codex"]["outcome"],
        "muted"
    );
}

#[test]
fn completion_status_is_scoped_and_expired_by_pause_stop_and_profile_changes() {
    let mut state = json!({});
    let cfg = json!({"integration_claude_enabled":true});
    let mut event = job("codex:one", "final");
    event["assistant_update"] = true.into();
    remember(&mut state, &cfg, &event, 1100);
    let status =
        |s: &Value, c: &Value| super::super::speech_hook_status(s, c)["codex"]["outcome"].clone();
    assert!(!failed_delivery(&mut state, &event, "repeat", 1110));
    assert_eq!(status(&state, &cfg), "completed");
    assert!(failed_delivery(
        &mut state,
        &event,
        "audio_device_unavailable",
        1120
    ));
    assert_eq!(status(&state, &cfg), "device_unavailable");
    assert!(failed_delivery(&mut state, &event, "cancelled", 1130));
    assert_eq!(status(&state, &cfg), "cancelled");
    assert!(failed_delivery(
        &mut state,
        &event,
        "private device error",
        1140
    ));
    assert_eq!(status(&state, &cfg), "failed");
    assert!(!state.to_string().contains("private device error"));
    remember(&mut state, &cfg, &event, 1150);
    for edited in [
        json!({"snooze_until_ms":1001}),
        json!({"silence_before_ms":1000}),
        json!({"integration_codex_enabled_since_ms":1001}),
    ] {
        assert!(status(&state, &edited).is_null());
    }
    let mut next = cfg.clone();
    crate::speech_profiles::pin_voice(
        &mut next,
        "claude",
        "English",
        &json!({"tts":"system","system_voice":null}),
    )
    .unwrap();
    super::super::stamp_activation(&cfg, &mut next, 1200);
    assert_eq!(status(&state, &next), "completed");
    crate::speech_profiles::pin_voice(
        &mut next,
        "codex",
        "Turkish",
        &json!({"tts":"system","system_voice":null}),
    )
    .unwrap();
    super::super::stamp_activation(&cfg, &mut next, 1200);
    assert!(status(&state, &next).is_null());
    state["__runtime__"]["silence_before_ms"] = 1000.into();
    assert!(status(&state, &cfg).is_null());
    state["__speech_hooks__"]["codex"]["outcome"] = "secret".into();
    assert!(!super::super::speech_hook_status(&state, &cfg)
        .to_string()
        .contains("secret"));
}

#[test]
fn muted_output_is_blocked_before_chime_or_fallback() {
    let mut cfg = json!({"volume":0.7, "tts":"system","fallback_tts":"command",
        "integration_codex_volume_percent":0});
    let mut reply = job("codex:one", "final");
    assert_eq!(check(&cfg, &reply, 1001), Err("volume"));
    assert!(is_skip("volume"));
    assert!(check(&cfg, &job("manual", "final"), 1001).is_ok());
    let folder = std::env::temp_dir().join("synthetic-volume-policy");
    cfg["project_rules"] = json!([{"path":folder, "mode":"inherit","volume_percent":30}]);
    reply["project_id"] = project(&cfg, Some(&folder)).unwrap().into();
    assert!(check(&cfg, &reply, 1001).is_ok());
    cfg["project_rules"][0]["volume_percent"] = 0.into();
    assert_eq!(check(&cfg, &reply, 1001), Err("project_muted"));
    cfg["volume"] = 0.into();
    assert_eq!(check(&cfg, &job("manual", "final"), 1001), Err("volume"));
}

#[test]
fn cross_product_authorizes_only_the_selected_assistant_project_and_event() {
    const PROGRESS: u8 = 1;
    const FINAL: u8 = 2;
    const REQUEST: u8 = 4;
    const ALL: u8 = PROGRESS | FINAL | REQUEST;
    let folder = std::env::temp_dir().join("synthetic-policy-matrix");
    let mut cfg = json!({
        "attention_enabled": true, "game_mode": "off",
        "project_rules": [{"path": folder, "mode": "inherit"}]
    });
    let id = project(&cfg, Some(&folder.join("nested"))).unwrap();
    let mut cases = 0;
    for agent in ["codex", "claude", "antigravity"] {
        let mut events = Vec::new();
        for (phase, bit) in [
            ("commentary", PROGRESS),
            ("final_answer", FINAL),
            ("attention", REQUEST),
        ] {
            for (suffix, flag) in [("", false), ("", true), ("/agent:child", false)] {
                let mut j = job(&format!("{agent}:main{suffix}"), phase);
                j["project_id"] = id.clone().into();
                j["subagent"] = flag.into();
                j["attention_type"] = "input_required".into();
                events.push((j, bit, flag || !suffix.is_empty()));
            }
        }
        for (global, default) in [
            ("off", 0),
            ("final_only", FINAL | REQUEST),
            ("commentary_only", PROGRESS | REQUEST),
            ("commentary_and_final", ALL),
        ] {
            cfg["speak_mode"] = global.into();
            for (project_mode, scope, muted) in [
                ("inherit", None, false),
                ("off", Some(0), false),
                ("final_only", Some(FINAL | REQUEST), false),
                ("commentary_and_final", Some(ALL), false),
                ("inherit", None, true),
            ] {
                cfg["project_rules"][0]["mode"] = project_mode.into();
                cfg["project_rules"][0]["volume_percent"] = Value::from(if muted { 0 } else { 65 });
                for (local, profile) in [
                    ("inherit", None),
                    ("off", Some(0)),
                    ("requests_only", Some(REQUEST)),
                    ("final_only", Some(FINAL | REQUEST)),
                    ("commentary_only", Some(PROGRESS | REQUEST)),
                    ("commentary_and_final", Some(ALL)),
                ] {
                    cfg[format!("integration_{agent}_speak_mode")] = local.into();
                    // Explicit scopes intersect. Only a fully inherited mode uses the default.
                    let allowed = match (scope, profile) {
                        (Some(p), Some(a)) => p & a,
                        _ => scope.or(profile).unwrap_or(default),
                    };
                    for gates in 0..16 {
                        let speech = gates & 1 != 0;
                        let enabled = gates & 2 != 0;
                        let stopped = gates & 4 != 0;
                        let children = gates & 8 != 0;
                        cfg["speech_enabled"] = speech.into();
                        cfg[format!("integration_{agent}_enabled")] = enabled.into();
                        cfg[format!("integration_{agent}_subagents")] = children.into();
                        cfg["silence_before_ms"] = Value::from(if stopped { 1000 } else { 999 });
                        let open = speech && enabled && !stopped && !muted && default != 0;
                        for &(ref event, bit, child) in &events {
                            let expected = open && (!child || children) && allowed & bit != 0;
                            let actual = check(&cfg, event, 1010);
                            assert_eq!(
                                actual.is_ok(), expected,
                                "{global} {project_mode} muted={muted} {local} {gates:04b} {event} {actual:?}"
                            );
                            cases += 1;
                        }
                    }
                }
            }
        }
        cfg[format!("integration_{agent}_enabled")] = false.into();
    }
    assert_eq!(cases, 51_840);
}

#[test]
fn pause_restart_and_late_cancellation_do_not_replay_or_hide_a_fresh_final() {
    let mut cfg = json!({"repeat_window_seconds": 5});
    let mut state = json!({});
    let mut paused = job("codex:one", "final");
    paused["assistant_update"] = true.into();
    assert_eq!(check(&cfg, &paused, 1000), Ok(()));

    cfg["snooze_until_ms"] = 1200.into();
    let reason = check(&cfg, &paused, 1100).unwrap_err();
    assert_eq!(reason, "snoozed");
    assert!(failed_delivery(&mut state, &paused, reason, 1100));
    assert_eq!(check(&cfg, &paused, 1200), Err("snoozed"));

    let mut queued = paused.clone();
    queued["enqueued_ts_ms"] = 1200.into();
    assert_eq!(check(&cfg, &queued, 1200), Ok(()));
    state["__runtime__"]["silence_before_ms"] = 1200.into();
    apply_runtime_cutoff(&mut cfg, runtime_cutoff(&state));
    let reason = check(&cfg, &queued, 1201).unwrap_err();
    assert_eq!(reason, "stopped");

    let mut fresh = queued.clone();
    fresh["enqueued_ts_ms"] = 1201.into();
    assert_eq!(check(&cfg, &fresh, 1201), Ok(()));
    assert!(failed_delivery(&mut state, &queued, reason, 1202));
    let report = super::super::speech_hook_status(&state, &cfg);
    assert_eq!(report["codex"]["outcome"], "cancelled");
    assert!(report["codex"]["played_ms"].is_null());
    assert!(!repeated(&state, &cfg, &fresh, 1202));

    assert!(remember(&mut state, &cfg, &fresh, 1203));
    assert!(!failed_delivery(&mut state, &queued, "cancelled", 1204));
    let report = super::super::speech_hook_status(&state, &cfg);
    assert_eq!(report["codex"]["outcome"], "completed");
    assert_eq!(report["codex"]["outcome_ms"], 1203);
    assert!(repeated(&state, &cfg, &fresh, 1204));
}

#[test]
fn live_marker_links_only_a_locked_job_to_the_activity_hash() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(".jarvis-speaking");
    for key in [
        "codex:private-a",
        "claude:private-b",
        "antigravity:private-c",
    ] {
        let item = job(key, "final");
        let mut meta = json!({});
        trace_identity(&mut meta, &item);
        let guard = Speaking::for_job(dir.path(), &item);
        let safe = std::fs::read_to_string(&file).unwrap();
        assert_eq!(
            safe,
            format!(
                "JL2 {} {}\n",
                meta["source"].as_str().unwrap(),
                meta["session_id"].as_str().unwrap()
            )
        );
        assert!(matches!(
            File::open(&file).unwrap().try_lock(),
            Err(std::fs::TryLockError::WouldBlock)
        ));
        drop(guard);
        assert!(!file.exists());
        std::fs::write(&file, safe).unwrap();
    }
    let guard = Speaking::for_job(dir.path(), &job("private", "final"));
    assert_eq!(std::fs::read(&file).unwrap(), b"JL1\n");
    drop(guard);
    std::fs::write(&file, b"JL2 codex PRIVATE_DATA\n").unwrap();
    drop(Speaking::for_job(dir.path(), &job("codex:test", "final")));
    assert_eq!(std::fs::read(&file).unwrap(), b"JL2 codex PRIVATE_DATA\n");
}

#[test]
fn spoken_length_rechecks_queued_audio_and_preserves_manual_samples() {
    let cfg = json!({"max_spoken_chars":240,"integration_codex_max_spoken_chars":9,"integration_codex_announce_speaker":"every_update"});
    let mut a = job("codex:one", "final");
    assert_eq!(spoken_update(&json!({}), &cfg, &a), "Codex 1. Private…");
    a["jarvis_line"] = "Ready".into();
    assert_eq!(spoken_update(&json!({}), &cfg, &a), "Codex 1. Ready");
    for key in ["claude:two", "manual:three"] {
        assert_eq!(
            spoken_update(&json!({}), &cfg, &job(key, "final")),
            "Private sample"
        );
    }
}

#[test]
fn subagent_event_overrides_are_independent_and_still_obey_mutes() {
    let mut checked = 0;
    for (id, limit) in [("codex", 16), ("claude", 16), ("antigravity", 4)] {
        let key = |name: &str| format!("integration_{id}_{name}");
        let types = [
            (1, "progress", "commentary", ""),
            (2, "results", "final", ""),
            (4, "permissions", "attention", "permission_request"),
            (8, "questions", "attention", "input_required"),
        ];
        for main in 0..limit {
            let mut cfg = json!({"speak_mode":"final_only"});
            cfg[key("enabled")] = true.into();
            cfg[key("subagents")] = true.into();
            cfg[key("speak_mode")] = match main & 3 {
                0 if main == 0 => "off",
                0 => "requests_only",
                1 => "commentary_only",
                2 => "final_only",
                _ => "commentary_and_final",
            }
            .into();
            cfg[key("attention_enabled")] = (main & 12 != 0).into();
            cfg[key("request_kind")] = match main & 12 {
                4 => "permission_request",
                8 => "input_required",
                _ => "both",
            }
            .into();
            for child in 0..limit {
                cfg[key("subagent_events")] = json!(types
                    .iter()
                    .filter(|(bit, ..)| child & bit != 0)
                    .map(|t| t.1)
                    .collect::<Vec<_>>());
                for (bit, _, phase, kind) in types.into_iter().filter(|t| t.0 < limit) {
                    for is_child in [false, true] {
                        let mut event = job(&format!("{id}:sample"), phase);
                        event["attention_type"] = kind.into();
                        event["subagent"] = is_child.into();
                        let wanted = if is_child { child } else { main };
                        assert_eq!(
                            check(&cfg, &event, 1001).is_ok(),
                            wanted & bit != 0,
                            "{id} main={main} child={child} is_child={is_child} bit={bit}"
                        );
                        checked += 1;
                    }
                }
            }
        }
    }
    assert_eq!(checked, 4160);
    let child = job("claude:one/agent:x", "final");
    let cfg = json!({"integration_claude_enabled":true,"integration_claude_subagents":true,
        "integration_claude_speak_mode":"off","integration_claude_subagent_events":["results"]});
    assert!(check(&cfg, &child, 1001).is_ok());
    assert_eq!(details(&cfg, &child, "allowed")["setting"], "final_only");
    for (key, v) in [
        ("speech_enabled", json!(false)),
        ("speak_mode", json!("off")),
        ("integration_claude_enabled", json!(false)),
        ("integration_claude_subagents", json!(false)),
        (
            "integration_claude_subagent_events",
            json!(["results", "unknown"]),
        ),
        ("integration_claude_subagent_events", Value::Null),
        ("snooze_until_ms", json!(1200)),
    ] {
        let mut muted = cfg.clone();
        muted[key] = v;
        assert!(check(&muted, &child, 1001).is_err(), "{key}");
    }
}

#[test]
fn subagent_events_never_revive_a_muted_project_or_old_job() {
    let folder = std::env::temp_dir().join("child-policy");
    let mut cfg = json!({"integration_codex_subagents":true, "integration_codex_speak_mode":"off",
        "integration_codex_subagent_events":["progress","results"],"project_rules":[{"path":folder,"mode":"final_only"}]});
    let mut event = job("codex:test", "commentary");
    event["subagent"] = true.into();
    event["project_id"] = project(&cfg, Some(&folder)).unwrap().into();
    assert_eq!(check(&cfg, &event, 1010), Err("speak_mode"));
    event["phase"] = "final".into();
    assert!(check(&cfg, &event, 1010).is_ok());
    cfg["project_rules"][0]["mode"] = "off".into();
    assert!(check(&cfg, &event, 1010).is_err());
    cfg["project_rules"][0]["mode"] = "inherit".into();
    let mut next = cfg.clone();
    next["integration_codex_subagent_events"] = json!(["results"]);
    super::super::stamp_activation(&cfg, &mut next, 1020);
    assert_eq!(check(&next, &event, 1030), Err("expired"));
    event["enqueued_ts_ms"] = 1030.into();
    assert!(check(&next, &event, 1030).is_ok());
}

#[test]
fn subagent_only_unmute_rejects_backlog_even_with_main_silent() {
    let cfg = json!({"integration_codex_speak_mode":"off","integration_codex_subagents":true,
        "integration_codex_subagent_events":["results"]});
    for (key, muted) in [
        ("speech_enabled", json!(false)),
        ("speak_mode", json!("off")),
    ] {
        let mut before = cfg.clone();
        before[key] = muted;
        let mut next = cfg.clone();
        super::super::stamp_activation(&before, &mut next, 1010);
        let mut child = job("codex:child", "final");
        child["subagent"] = true.into();
        assert_eq!(check(&next, &child, 1011), Err("expired"), "{key}");
        child["enqueued_ts_ms"] = 1011.into();
        assert!(check(&next, &child, 1011).is_ok());
    }
}

#[test]
fn event_voice_routes_only_the_requested_assistant_and_kind() {
    let mut cfg = json!({"line_language":"English","speech_profiles":[
        {"agent":"codex","event":"questions","language":"Turkish","voice":{"tts":"system","system_voice":"Yelda"}},
        {"agent":"codex","event":"permissions","language":"Turkish","voice":{"tts":"system","system_voice":"Permission"}},
        {"agent":"codex","event":"progress","language":"English","voice":{"tts":"system","system_voice":"Progress"}},
        {"agent":"codex","language":"English","pinned":true,"voice":{"tts":"system","system_voice":"Ava"}},
        {"agent":"claude","language":"English","pinned":true,"voice":{"tts":"system","system_voice":"Claude"}}
    ]});
    for (key, phase, kind, name) in [
        ("codex:a", "attention", "input_required", "Yelda"),
        (
            "codex:a/agent:b",
            "attention",
            "permission_request",
            "Permission",
        ),
        ("codex:a", "commentary", "", "Progress"),
        ("codex:a", "final_answer", "input_required", "Ava"),
        ("codex:preview", "", "", "Ava"),
        ("claude:a", "attention", "input_required", "Claude"),
    ] {
        let mut effective = cfg.clone();
        let mut j = job(key, phase);
        j["attention_type"] = kind.into();
        apply_output(&mut effective, &j);
        assert_eq!(effective["system_voice"], name);
        assert_eq!(details(&cfg, &j, "test")["backend"], "system");
    }
    let pinned = crate::speech_profiles::selected(&cfg, "codex").clone();
    let entry = json!({"agent":"codex","event":"results","language":"English","voice":{"tts":"kokoro","model_path":std::env::temp_dir().join("a.onnx"),"voices_path":std::env::temp_dir().join("a.bin"),"voice":"af_heart","lang":"en","speed":1.0}});
    cfg["speech_profiles"]
        .as_array_mut()
        .unwrap()
        .push(entry.clone());
    assert_eq!(crate::speech_profiles::selected(&cfg, "codex"), &pinned);
    assert_eq!(
        details(&cfg, &job("codex:a", "final"), "test")["backend"],
        "kokoro"
    );
    let mut dup = entry.clone();
    dup["language"] = "French".into();
    assert!(!crate::speech_profiles::valid(&json!([entry, dup])));
    for key in ["pinned", "instructions", "style"] {
        let mut bad = entry.clone();
        bad[key] = json!(true);
        assert!(!crate::speech_profiles::valid(&json!([bad])));
    }
    crate::speech_profiles::pin_voice(&mut cfg, "codex", "Turkish", &pinned["voice"]).unwrap();
    assert_eq!(cfg["speech_profiles"][0]["voice"]["system_voice"], "Yelda");
}

#[test]
fn notification_policy_rejects_corrupt_modes_and_muted_chimes() {
    let mut cfg = json!({"integration_codex_notifications":{"results":"chime:glass"},"final_chime_volume":0.0});
    let j = job("codex:one", "final");
    assert_eq!(check(&cfg, &j, 1001), Err("volume"));
    cfg["final_chime_volume"] = 1.into();
    assert_eq!(check(&cfg, &j, 1001), Ok(()));
    cfg["integration_codex_notifications"]["results"] = "bad".into();
    assert!(check(&cfg, &j, 1001).is_err());
}

#[test]
fn notification_modes_follow_event_and_never_reenable_disabled_events() {
    for (phase, kind, key) in [
        ("commentary", "", "progress"),
        ("final_answer", "", "results"),
        ("attention", "input_required", "questions"),
        ("attention", "permission_request", "permissions"),
    ] {
        let mut j = job("codex:test", phase);
        j["attention_type"] = kind.into();
        let mut cfg = json!({"attention_enabled":true,"speak_mode":"commentary_and_final","integration_codex_subagents":true,"integration_codex_notifications":{}});
        assert_eq!(
            notification(&cfg, &j).tone,
            (key == "results").then_some("rise")
        );
        cfg["final_chime_enabled"] = false.into();
        assert!(notification(&cfg, &j).tone.is_none());
        for (choice, voice, tone) in [
            ("voice", true, None),
            ("chime:glass", false, Some("glass")),
            ("both:drop", true, Some("drop")),
        ] {
            cfg["integration_codex_notifications"][key] = choice.into();
            assert_eq!(notification(&cfg, &j), Notification { voice, tone });
            assert!(check(&cfg, &j, 1001).is_ok());
            let mut child = j.clone();
            child["subagent"] = true.into();
            assert_eq!(
                notification(&cfg, &child),
                Notification {
                    voice: true,
                    tone: None
                }
            );
            cfg["integration_codex_notifications"][format!("subagent_{key}")] = "chime:tap".into();
            assert_eq!(
                notification(&cfg, &child),
                Notification {
                    voice: false,
                    tone: Some("tap")
                }
            );
            cfg["integration_codex_notifications"]
                .as_object_mut()
                .unwrap()
                .remove(&format!("subagent_{key}"));
            let mut next = cfg.clone();
            next["integration_codex_notifications"][key] = "both:rise".into();
            super::super::stamp_activation(&cfg, &mut next, 1002);
            assert_eq!(check(&next, &j, 1003), Err("expired"));
            cfg["integration_codex_speak_mode"] = "off".into();
            assert!(check(&cfg, &j, 1001).is_err());
            cfg["integration_codex_speak_mode"] = "inherit".into();
        }
    }
}

#[test]
fn speaker_and_project_do_not_spend_the_summary_budget() {
    let cfg = json!({"integration_codex_max_spoken_chars":5,
        "integration_codex_announce_speaker":"on_change","integration_codex_announce_project":"on_change"});
    let mut state = json!({});
    for (phase, kind, expected) in [
        ("commentary", "", "Doğr…"),
        ("final", "", "Doğr…"),
        ("attention", "input_required", "Doğrulama"),
        ("attention", "permission_request", "Doğrulama"),
    ] {
        let mut entry = job("codex:a", phase);
        entry["jarvis_line"] = "Doğrulama".into();
        entry["speaker_project"] = "Delta".into();
        entry["attention_type"] = kind.into();
        assert_eq!(
            spoken_update(&json!({}), &cfg, &entry),
            format!("Codex 1, Delta. {expected}")
        );
        remember(&mut state, &cfg, &entry, 1000);
        assert_eq!(spoken_update(&state, &cfg, &entry), expected);
    }
}

#[test]
fn malformed_template_ranges_fall_back_to_the_plain_limit() {
    let mut entry = job("codex:a", "final");
    entry["jarvis_line"] = "İşlem tamamlandı".into();
    for ranges in [
        json!([[1, 4]]),
        json!([[0, 999]]),
        json!([[0, 4], [2, 6]]),
        json!([[3, 0]]),
    ] {
        entry["summary_ranges"] = ranges;
        assert_eq!(
            spoken_update(&json!({}), &json!({"max_spoken_chars":4}), &entry),
            "İşl…"
        );
    }
}

#[test]
fn voice_boost_is_scoped_to_the_selected_assistant_and_survives_preview() {
    let cfg = json!({"integration_codex_voice_boost":"strong",
        "integration_claude_voice_boost":"normal","integration_antigravity_voice_boost":"invalid",
        "integration_codex_volume_percent":0});
    let mut active = cfg.clone();
    apply_output(&mut active, &job("codex:one", "final"));
    assert_eq!(active["voice_boost"], "strong");
    assert_eq!(active["volume"], 0.0);
    apply_output(&mut active, &job("manual", "final"));
    assert_eq!(active["voice_boost"], "strong");
    apply_output(&mut active, &job("claude:two", "commentary"));
    assert_eq!(active["voice_boost"], "normal");
    apply_output(&mut active, &job("antigravity:three", "final"));
    assert_eq!(active["voice_boost"], "off");
}
