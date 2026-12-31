//! No production resolver, CLI subprocess, speech engine, real download or hook installer.
use super::super::{agent, hooks, io, models, setup, store::Paths};
use serde_json::json;
use std::{fs, path::Path};

fn fixture() -> (tempfile::TempDir, Paths) {
    let temp = tempfile::tempdir().unwrap();
    let p = Paths {
        home: temp.path().join("Profile"),
        local: temp.path().join("LocalAppData"),
    };
    (temp, p)
}

#[test]
fn claude_install_and_remove_only_own_exec_form_hooks() {
    use super::super::{claude, commands};
    let (temp, paths) = fixture();
    let bin = temp.path().join("Jarvis ' A & B").join("bin");
    let other = temp.path().join("another").join("bin");
    let dir = paths.home.join(".claude");
    let file = dir.join("settings.json");
    let operation = |op, bin: &Path| commands::execute(&paths, bin, &[op, "claude"]);
    assert_eq!(operation("uninstall", &bin).unwrap(), 0);
    assert!(!paths.home.exists());
    fs::create_dir_all(&dir).unwrap();
    let before = r#"{"model":"opus", "env" : {"OTHER":"untouched"}, "hooks":{"Stop":[{"hooks":[{"type":"command","command":"another.exe"}]}]}}"#;
    fs::write(&file, before).unwrap();
    paths
        .save(
            &json!({"integration_codex_enabled":false,"tts":"system"}),
            None,
            false,
        )
        .unwrap();
    operation("install", &bin).unwrap();
    let installed = fs::read_to_string(&file).unwrap();
    assert!(installed.contains(r#""env" : {"OTHER":"untouched"}"#));
    let settings = io::obj(installed.as_bytes()).unwrap();
    for event in ["SessionStart", "Stop", "PermissionRequest"] {
        let hook = &settings["hooks"][event].as_array().unwrap().last().unwrap()["hooks"][0];
        assert_eq!(hook["command"], json!(bin.join("jarvis-line.exe")));
        assert_eq!(hook["args"], json!(["claude-hook", event]));
        assert!(hook.get("shell").is_none());
    }
    assert_eq!(
        fs::read(dir.join("settings.json.jarvis-line.bak")).unwrap(),
        before.as_bytes()
    );
    let report = claude::snapshot(&paths, &bin).unwrap();
    assert_eq!(report["claude"]["registered"], true);
    assert_eq!(report["claude"]["enabled"], true);
    assert_eq!(report["codex"]["enabled"], false);
    assert!(!paths.codex().join("hooks.json").exists());
    operation("install", &bin).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), installed);
    commands::execute(&paths, &other, &["uninstall", "claude", "--if-owned"]).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), installed);
    assert_eq!(
        paths.effective().unwrap()["integration_claude_enabled"],
        true
    );
    operation("uninstall", &bin).unwrap();
    operation("uninstall", &bin).unwrap();
    assert_eq!(
        io::obj(&fs::read(&file).unwrap()).unwrap(),
        io::obj(before.as_bytes()).unwrap()
    );
    assert_eq!(
        paths.effective().unwrap()["integration_claude_enabled"],
        false
    );
    assert_eq!(
        paths.effective().unwrap()["integration_codex_enabled"],
        false
    );
    assert_eq!(paths.effective().unwrap()["tts"], "system");
}

#[test]
fn claude_msi_removal_ignores_foreign_settings_and_leaves_speech_preferences() {
    use super::super::{claude, commands};
    let (temp, paths) = fixture();
    let bin = temp.path().join("bin");
    let cleanup = || commands::execute(&paths, &bin, &["uninstall", "claude", "--if-owned"]);
    let dir = paths.home.join(".claude");
    let file = dir.join("settings.json");
    fs::create_dir_all(&dir).unwrap();
    for text in ["malformed", r#"{"model":"opus"}"#] {
        fs::write(&file, text).unwrap();
        cleanup().unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), text);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        assert!(!paths.primary().exists());
    }
    commands::execute(&paths, &bin, &["install", "claude"]).unwrap();
    let user_config = fs::read(paths.primary()).unwrap();
    cleanup().unwrap();
    cleanup().unwrap();
    assert_eq!(
        claude::snapshot(&paths, &bin).unwrap()["claude"]["registered"],
        false
    );
    assert_eq!(fs::read(paths.primary()).unwrap(), user_config);
    assert_eq!(io::obj(&fs::read(file).unwrap()).unwrap()["model"], "opus");
}

#[test]
fn claude_refuses_malformed_or_linked_settings_and_invalid_patches() {
    use super::super::{claude, commands};
    let (temp, paths) = fixture();
    let dir = paths.home.join(".claude");
    fs::create_dir_all(&dir).unwrap();
    let file = dir.join("settings.json");
    let bin = temp.path().join("bin");
    for s in ["not json", "[]", r#"{"hooks":{"Stop":true}}"#] {
        fs::write(&file, s).unwrap();
        assert!(commands::execute(&paths, &bin, &["install", "claude"]).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), s);
        assert!(!paths.primary().exists());
    }
    fs::write(&file, "{}").unwrap();
    fs::hard_link(&file, temp.path().join("unrelated.json")).unwrap();
    assert!(commands::execute(&paths, &bin, &["install", "claude"]).is_err());
    assert_eq!(fs::read_to_string(&file).unwrap(), "{}");
    assert!(claude::patch(
        &paths,
        &bin,
        &json!({"codex":{"subagents":false},"claude":{"registered":true}})
    )
    .is_err());
    assert!(!paths.primary().exists());
}

#[test]
fn claude_preferences_roundtrip_independently_and_instructions_are_read_only() {
    use super::super::claude;
    let (temp, paths) = fixture();
    let bin = temp.path().join("bin");
    agent::instructions(&paths, "print", &["claude", "--language", "English"]).unwrap();
    let initial = claude::snapshot(&paths, &bin).unwrap();
    assert_eq!(initial["claude"]["enabled"], false);
    assert_eq!(initial["codex"]["enabled"], true);
    assert_eq!(initial["codex"]["subagents"], false);
    assert_eq!(initial["claude"]["subagents"], false);
    assert!(!paths.home.exists());
    let prefs = json!({"codex":{"subagents":false,"speak_mode":"off"},"claude":{"enabled":true,"speak_mode":"final_only","subagents":true}});
    let updated = claude::patch(&paths, &bin, &prefs).unwrap();
    let stored = paths.raw().unwrap().0;
    let activation = jarvis_line_native::integrations::active_since(&stored, "claude", false);
    assert!(activation > 0);
    assert_eq!(
        jarvis_line_native::integrations::active_since(&stored, "claude", true),
        activation
    );
    assert_eq!(
        jarvis_line_native::integrations::active_since(&stored, "codex", false),
        0
    );
    assert_eq!(updated["codex"]["subagents"], false);
    assert_eq!(updated["codex"]["speak_mode"], "off");
    assert_eq!(updated["claude"]["registered"], false);
    assert_eq!(updated["claude"]["speak_mode"], "final_only");
    assert_eq!(updated["claude"]["subagents"], true);
    assert_eq!(updated, claude::snapshot(&paths, &bin).unwrap());
    assert!(!paths.home.join(".claude").exists());
    super::super::commands::execute(&paths, &bin, &["uninstall", "claude", "--if-owned"]).unwrap();
    assert_eq!(updated, claude::snapshot(&paths, &bin).unwrap());
    super::super::commands::execute(&paths, &bin, &["uninstall", "claude"]).unwrap();
    assert_eq!(
        claude::snapshot(&paths, &bin).unwrap()["claude"]["enabled"],
        false
    );
    assert!(!paths.home.join(".claude").exists());
}
fn plan(tts: &str) -> serde_json::Value {
    json!({"version":1,"tts":tts,"language":"English","agent_target":"codex","instruction_scope":"global","speak_mode":"final_only","start_runtime":false,"test_voice":false,"install_codex_hook":false})
}
#[test]
fn connecting_codex_after_claude_setup_enables_only_codex() {
    let (dir, p) = fixture();
    let bin = dir.path().join("bin");
    let mut request = plan("system");
    request["agent_target"] = "claude".into();
    request["install_claude_hook"] = true.into();
    request["instruction_mode"] = "automatic".into();
    request["profile_voice"] = json!({"tts":"system","system_voice":null});
    let (code, result) = setup::apply(&p, &bin, Ok(request));
    assert_eq!(code, 0, "{result}");
    let before = p.effective().unwrap();
    assert_eq!(before["integration_codex_enabled"], false);
    hooks::commit(&p, io::Changes::default(), "codex", true).unwrap();
    let after = p.effective().unwrap();
    assert_eq!(after["integration_codex_enabled"], true);
    assert_eq!(after["integration_claude_enabled"], true);
    assert_eq!(after["speech_profiles"], before["speech_profiles"]);
}
#[test]
fn setup_claude_requires_explicit_opt_in_and_matching_target() {
    let (temp, paths) = fixture();
    let bin = temp.path().join("bin");
    let settings = paths.home.join(".claude/settings.json");
    let mut request = plan("system");
    request["install_claude_hook"] = true.into();
    assert_eq!(setup::apply(&paths, &bin, Ok(request.clone())).0, 2);
    assert!(!paths.home.exists());
    request["agent_target"] = "claude".into();
    request["install_claude_hook"] = false.into();
    let (status, report) = setup::apply(&paths, &bin, Ok(request.clone()));
    assert_eq!(status, 0, "{report}");
    assert_eq!(report["instruction"]["filename"], "CLAUDE.md");
    assert!(!settings.exists());
    request["install_claude_hook"] = true.into();
    let (status, report) = setup::apply(&paths, &bin, Ok(request));
    assert_eq!(status, 0, "{report}");
    let steps = report["steps"].as_array().unwrap();
    assert!(steps
        .iter()
        .any(|s| s["name"] == "claude_hook" && s["ok"] == true));
    let health = &steps.last().unwrap()["result"]["result"];
    assert_eq!(health["claude_hook_installed"], true);
    assert_eq!(health["codex_hook_installed"], false);
    assert_eq!(
        paths.effective().unwrap()["integration_claude_enabled"],
        true
    );
    assert!(settings.exists());
    assert!(!paths.codex().join("hooks.json").exists());
}
#[test]
fn maintenance_controls_round_trip_and_reject_unknown_options() {
    let (temp, paths) = fixture();
    let bin = temp.path().join("bin");
    let options = json!({
        "update_check_enabled": false, "update_check_interval_hours": 48,
        "cleanup_enabled": true, "cleanup_interval_hours": 168
    });
    let mut packet = plan("system");
    packet["maintenance"] = options.clone();
    let (status, response) = setup::apply(&paths, &bin, Ok(packet.clone()));
    assert_eq!(status, 0, "{response}");
    assert_eq!(
        setup::inspect(&paths, &bin, None).unwrap()["current"]["maintenance"],
        options
    );
    let saved = paths.raw().unwrap().0;
    packet["maintenance"]["command"] = "invalid".into();
    let (status, _) = setup::apply(&paths, &bin, Ok(packet));
    assert_ne!(status, 0);
    assert_eq!(paths.raw().unwrap().0, saved);
}
#[test]
fn inspect_and_rejected_apply_never_create_a_profile() {
    let (dir, p) = fixture();
    let bin = dir.path().join("bin");
    let s = setup::inspect(&p, &bin, None).unwrap();
    assert_eq!(s["environment"]["platform"], "Windows");
    assert_eq!(s["needs_setup"], true);
    assert_eq!(s["backend_options"].as_array().unwrap().len(), 5);
    for v in [json!({}), plan("macos"), plan("piper")] {
        let (n, v) = setup::apply(&p, &bin, Ok(v));
        assert_ne!(n, 0);
        assert_eq!(v["ok"], false);
    }
    assert!(models::install(&p, "piper", false).is_err());
    assert!(!p.home.exists());
    assert!(!p.local.exists());
}
#[test]
fn update_repo_rejection_preserves_windows_settings() {
    let (_dir, p) = fixture();
    fs::create_dir_all(p.hooks()).unwrap();
    let raw = br#"{"update_git_repo":"https://fixture@example.invalid/repo"}"#;
    fs::create_dir_all(p.settings_dir()).unwrap();
    fs::write(p.primary(), raw).unwrap();
    assert!(p.effective().unwrap()["update_git_repo"].is_null());
    let error = p.save(&json!({"volume":0.5}), None, true).unwrap_err();
    assert!(error.contains("update_git_repo"));
    assert!(!error.contains("fixture"));
    assert_eq!(fs::read(p.primary()).unwrap(), raw);
    assert!(!p.primary().with_extension("json.setup.bak").exists());
    p.save(&json!({"update_git_repo":null}), None, false)
        .unwrap();
    assert!(p.raw().unwrap().0["update_git_repo"].is_null());
}
#[test]
fn sparse_legacy_settings_backup_and_effective_defaults_are_distinct() {
    let (_dir, p) = fixture();
    fs::create_dir_all(p.hooks()).unwrap();
    let legacy = br#"{"tts":"system","my_private_setting":{"enabled":true}}"#;
    fs::write(p.legacy(), legacy).unwrap();
    assert!(p.effective().unwrap()["max_queue_size"].is_number());
    assert!(!p.primary().exists());
    assert!(p.save(&json!({"volume":0.3}), None, false).is_err());
    let result = crate::transition::migrate_fixture(&p.dirs()).unwrap();
    p.save(&json!({"volume":0.3}), None, false).unwrap();
    let (raw, _) = p.raw().unwrap();
    assert_eq!(raw["my_private_setting"]["enabled"], true);
    assert!(raw.get("max_queue_size").is_none());
    assert_eq!(fs::read(p.legacy()).unwrap(), legacy);
    assert_eq!(
        fs::read(
            p.dirs()
                .layout
                .backups()
                .join(result["backup"].as_str().unwrap())
        )
        .unwrap(),
        legacy
    );
    assert!(p.save(&json!({}), Some(&json!({})), true).is_err());
    assert_eq!(p.raw().unwrap().0, raw);
    let original = fs::read(p.primary()).unwrap();
    assert!(p.save(&raw, Some(&raw), true).unwrap());
    assert_eq!(
        fs::read(p.primary().with_extension("json.setup.bak")).unwrap(),
        original
    );
}
#[test]
fn setup_command_backend_writes_once_without_launch_or_hook() {
    let (dir, p) = fixture();
    let bin = dir.path().join("runtime/bin");
    let exe = dir.path().join("silent.exe");
    fs::write(&exe, b"fixture; never executed").unwrap();
    p.save(
        &json!({"tts":"command","command":[exe,"{text}"],"my_setting":47}),
        None,
        false,
    )
    .unwrap();
    let (n, v) = setup::apply(&p, &bin, Ok(plan("command")));
    assert_eq!(n, 0, "{v}");
    let names: Vec<_> = v["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["config_backup", "config_write", "doctor"]);
    assert_eq!(p.effective().unwrap()["my_setting"], 47);
    assert!(v["instruction"]["text"]
        .as_str()
        .unwrap()
        .contains("English"));
    assert!(!p.codex().join("AGENTS.md").exists());
    assert!(!p.codex().join("hooks.json").exists());
    assert!(!p.hooks().join(".jarvis_line_state.json").exists());
}

#[test]
fn desktop_inspect_reads_sparse_and_legacy_audio_settings() {
    let (dir, p) = fixture();
    let bin = dir.path().join("bin");
    let snapshot = || setup::inspect(&p, &bin, Some("English")).unwrap();
    let defaults = snapshot();
    assert_eq!(defaults["current"]["volume_percent"], 70);
    assert_eq!(defaults["current"]["final_chime_enabled"], true);
    assert_eq!(defaults["current"]["speech_enabled"], true);
    assert_eq!(defaults["current"]["quiet_hours"], "");
    assert_eq!(defaults["current"]["max_spoken_chars"], 240);
    assert_eq!(defaults["current"]["chime_volume_percent"], 100);
    assert_eq!(defaults["speech_enabled"], true);
    fs::create_dir_all(p.hooks()).unwrap();
    fs::write(p.legacy(), br#"{"volume":"0.375","line_language":"Turkish","speech_enabled":false,"final_chime_enabled":false}"#).unwrap();
    let existing = snapshot();
    assert_eq!(existing["current"]["line_language"], "Turkish");
    assert_eq!(existing["current"]["tts"], "kokoro");
    assert_eq!(existing["current"]["volume_percent"], 38);
    assert_eq!(existing["current"]["final_chime_enabled"], false);
    assert_eq!(existing["speech_enabled"], false);
}

#[test]
fn desktop_conditional_inspection_is_read_only_on_a_fresh_profile() {
    let (dir, p) = fixture();
    let args = [
        "setup",
        "inspect",
        "--language",
        "English",
        "--json",
        "--with-status",
        "--known-catalog",
        "stale",
    ];
    assert_eq!(
        super::super::commands::execute(&p, dir.path(), &args).unwrap(),
        0
    );
    assert!(!p.home.exists());
}

#[test]
fn desktop_poll_reads_live_changes_and_rechecks_a_changed_voice_file() {
    let (dir, p) = fixture();
    let model = dir.path().join("test.onnx");
    p.save(
        &json!({"tts":"system", "piper_model_path":model, "volume":0.2}),
        Some(&json!({})),
        false,
    )
    .unwrap();
    let inspect = |known| setup::desktop(&p, dir.path(), Some("English"), known).unwrap();
    let first = inspect(None);
    assert_eq!(first["backend_options"].as_array().unwrap().len(), 5);
    let known = first["catalog"].as_str().unwrap();
    p.save(&json!({"volume":0.4}), None, false).unwrap();
    fs::create_dir_all(p.logs().unwrap()).unwrap();
    fs::write(p.logs().unwrap().join("jarvis_line_trace.jsonl"), r#"{"message_id":"private","event":"completed","phase":"final_answer","ts_ms":42,"text":"private"}"#).unwrap();
    let poll = inspect(Some(known));
    assert!(poll.get("backend_options").is_none());
    assert_eq!(poll["current"]["volume_percent"], 40);
    assert_eq!(
        poll["status"]["last_delivery"],
        json!({"phase":"final","state":"completed"})
    );
    fs::write(model, b"changed file").unwrap();
    let changed = inspect(Some(known));
    assert_ne!(changed["catalog"], known);
    assert_eq!(changed["backend_options"].as_array().unwrap().len(), 5);
}

#[test]
fn desktop_status_uses_the_reviewed_fixture_runtime() {
    let (dir, p) = fixture();
    let runtime = p.runtime().unwrap();
    fs::create_dir_all(&runtime).unwrap();
    let state = json!({
        "__runtime__": {"stopped": true, "silence_before_ms": 1234},
        "__watcher__": {"pid": 0},
        "__audio_worker__": {"pid": 0}
    });
    fs::write(runtime.join(".jarvis_line_state.json"), state.to_string()).unwrap();
    fs::write(
        runtime.join("jarvis_line_audio_queue.json"),
        json!({"jobs":[{"fixture":true}]}).to_string(),
    )
    .unwrap();
    let result = super::super::commands::runtime_status(&p, dir.path(), &json!({})).unwrap();
    assert_eq!(result["watcher"]["stopped"], true);
    assert_eq!(result["queue_jobs"], 1);
    assert_eq!(result["watcher"]["ok"], false);
    assert_eq!(result["audio_worker"]["running"], false);
    // Status must not rewrite the fixture state.
    assert_eq!(
        io::obj(&fs::read(runtime.join(".jarvis_line_state.json")).unwrap()).unwrap(),
        state
    );
}

#[test]
fn desktop_apply_edits_volume_and_chime_in_one_config_write() {
    let (dir, p) = fixture();
    let bin = dir.path().join("bin");
    let exe = dir.path().join("silent.exe");
    fs::write(&exe, b"fixture; never executed").unwrap();
    let original = json!({"tts":"command","command":[exe,"{text}"],"volume":0.375,"speech_enabled":false,"keep":17});
    p.save(&original, Some(&json!({})), false).unwrap();
    let saved_before = fs::read(p.primary()).unwrap();
    let saved_json = io::obj(&saved_before).unwrap();
    for (key, value) in original.as_object().unwrap() {
        assert_eq!(saved_json[key], *value, "{key}");
    }
    let mut request = plan("command");
    request["volume_percent"] = 38.into();
    request["final_chime_enabled"] = false.into();
    let (code, result) = setup::apply(&p, &bin, Ok(request.clone()));
    assert_eq!(code, 0, "{result}");
    let after = p.raw().unwrap().0;
    assert_eq!(after["volume"], 0.375);
    assert_eq!(after["final_chime_enabled"], false);
    assert_eq!(after["speech_enabled"], false);
    assert_eq!(after["keep"], 17);
    assert_eq!(
        fs::read(p.primary().with_extension("json.setup.bak")).unwrap(),
        saved_before
    );
    request["volume_percent"] = 12.into();
    request["speak_mode"] = "commentary_and_final".into();
    let (code, result) = setup::apply(&p, &bin, Ok(request));
    assert_eq!(code, 0, "{result}");
    assert_eq!(p.raw().unwrap().0["volume"], 0.12);
    assert_eq!(p.raw().unwrap().0["speech_enabled"], true);
}

#[test]
fn desktop_speech_preferences_round_trip_independently_through_disk() {
    let (dir, p) = fixture();
    let bin = dir.path().join("bin");
    let exe = dir.path().join("silent.exe");
    fs::write(&exe, b"fixture; never executed").unwrap();
    let original = json!({"tts":"command","command":[exe,"{text}"],"final_chime_volume":0.375,
        "volume":0.875,"keep":{"custom":true}});
    p.save(&original, None, false).unwrap();
    let mut request = plan("command");
    request["speech_enabled"] = false.into();
    request["quiet_hours"] = "21:30-07:10".into();
    request["max_spoken_chars"] = 205.into();
    request["chime_volume_percent"] = 38.into();
    let (code, result) = setup::apply(&p, &bin, Ok(request.clone()));
    assert_eq!(code, 0, "{result}");
    let cfg = p.raw().unwrap().0;
    assert_eq!(cfg["speech_enabled"], false);
    assert_eq!(cfg["speak_mode"], "final_only");
    assert_eq!(cfg["quiet_hours"], "21:30-07:10");
    assert_eq!(cfg["max_spoken_chars"], 205);
    assert_eq!(cfg["final_chime_volume"], 0.375);
    assert_eq!(cfg["volume"], 0.875);
    assert_eq!(cfg["keep"], original["keep"]);
    let current = &setup::inspect(&p, &bin, None).unwrap()["current"];
    for key in [
        "speech_enabled",
        "quiet_hours",
        "max_spoken_chars",
        "chime_volume_percent",
    ] {
        assert_eq!(current[key], request[key]);
    }
    request["quiet_hours"] = "".into();
    request["chime_volume_percent"] = 15.into();
    request["speak_mode"] = "off".into();
    request["speech_enabled"] = true.into();
    let (code, result) = setup::apply(&p, &bin, Ok(request));
    assert_eq!(code, 0, "{result}");
    let cfg = p.raw().unwrap().0;
    assert_eq!(cfg["speech_enabled"], true);
    assert_eq!(cfg["speak_mode"], "off");
    assert!(cfg["quiet_hours"].is_null());
    assert_eq!(cfg["final_chime_volume"], 0.15);
}

#[test]
fn advanced_edits_keep_existing_command_forms_and_store_reviewed_argv() {
    let (dir, p) = fixture();
    let bin = dir.path().join("bin");
    let old = r#"previous tool --text "{text}""#;
    p.save(
        &json!({"tts":"system","command":old, "custom":42}),
        None,
        false,
    )
    .unwrap();
    let mut request = plan("system");
    request["command_editor"] = old.into();
    request["max_queue_size"] = 12.into();
    request["speak_without_prefix"] = true.into();
    let apply = |request| setup::apply(&p, &bin, Ok(request));
    let (code, result) = apply(request.clone());
    assert_eq!(code, 0, "{result}");
    assert_eq!(p.raw().unwrap().0["command"], old);
    let before = fs::read(p.primary()).unwrap();
    for invalid in ["tool {text}", r#"["relative.exe","{text}"]"#] {
        request["command_editor"] = invalid.into();
        let (code, result) = apply(request.clone());
        assert_ne!(code, 0, "{result}");
        assert_eq!(fs::read(p.primary()).unwrap(), before);
    }
    let exe = dir.path().join("custom voice.exe");
    fs::write(&exe, b"fixture; never executed").unwrap();
    let args = json!([exe, "{text_json}", "--literal", "$token; &"]);
    request["tts"] = "command".into();
    request["command_editor"] = args.to_string().into();
    let (code, result) = apply(request.clone());
    assert_eq!(code, 0, "{result}");
    let cfg = p.raw().unwrap().0;
    assert_eq!(cfg["command"], args);
    assert_eq!(cfg["custom"], 42);
    let current = &setup::inspect(&p, &bin, None).unwrap()["current"];
    for key in ["max_queue_size", "speak_without_prefix", "command_editor"] {
        assert_eq!(current[key], request[key]);
    }
    request["command_editor"] = "".into();
    request["tts"] = "system".into();
    let (code, result) = apply(request);
    assert_eq!(code, 0, "{result}");
    assert_eq!(p.raw().unwrap().0["command"], json!([]));
}

#[test]
fn desktop_apply_rejects_invalid_audio_settings_before_writing() {
    let (dir, p) = fixture();
    for (key, value) in [
        ("volume_percent", json!(-1)),
        ("volume_percent", json!(101)),
        ("volume_percent", json!(1.5)),
        ("volume_percent", json!(null)),
        ("final_chime_enabled", json!(0)),
        ("chime_volume_percent", json!(101)),
        ("speech_enabled", json!("yes")),
        ("max_spoken_chars", json!(-1)),
        ("quiet_hours", json!(false)),
        ("quiet_hours", json!("23:00-09:60")),
        ("max_queue_size", json!(0)),
        ("speak_without_prefix", json!(1)),
        ("command_editor", json!({})),
    ] {
        let mut request = plan("system");
        request[key] = value;
        let (code, result) = setup::apply(&p, dir.path(), Ok(request));
        assert_eq!(code, 2, "{result}");
        assert!(result["error"].as_str().unwrap().contains(key));
        assert!(!p.primary().exists());
    }
}
#[test]
fn uninstall_keeps_ambiguous_and_foreign_hooks() {
    let (dir, p) = fixture();
    let bin = dir.path().join("someone's bundle/bin");
    fs::create_dir_all(p.codex()).unwrap();
    let command = hooks::cmd(&bin, "session-start").unwrap();
    assert!(command.contains("someone''s bundle"));
    let foreign = json!({"type":"command","command":"other.exe"});
    let overridden = json!({"type":"command","command":command,"commandWindows":"other.exe"});
    let file = p.codex().join("hooks.json");
    fs::write(&file,io::bytes(&json!({"untouched":7,"hooks":{"SessionStart":[{"matcher":"","hooks":[foreign,overridden,{"type":"command","command":command,"timeout":30}]}]}}))).unwrap();
    assert!(hooks::registered(&p, &bin, "SessionStart").unwrap());
    assert_eq!(hooks::edit(&p, &bin, false).unwrap(), 1);
    let left = io::obj(&fs::read(file).unwrap()).unwrap();
    assert_eq!(left["untouched"], 7);
    assert_eq!(
        left["hooks"]["SessionStart"][0]["hooks"],
        json!([foreign, overridden])
    );
}
#[test]
fn unowned_files_and_hardlinked_config_are_untouched() {
    let (dir, p) = fixture();
    assert!(super::super::commands::execute(
        &p,
        dir.path(),
        &["voice", "uninstall", "piper", "--json"]
    )
    .unwrap_err()
    .contains("--yes"));
    assert!(!p.local.exists());
    let root = p.voices().join("Piper");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("mine.txt"), b"do not remove").unwrap();
    assert!(models::install(&p, "piper", true).is_err());
    assert!(models::remove(&p, "piper").is_err());
    assert_eq!(fs::read(root.join("mine.txt")).unwrap(), b"do not remove");
    fs::create_dir_all(p.hooks()).unwrap();
    let neighbor = dir.path().join("neighbor.json");
    fs::write(&neighbor, b"{}").unwrap();
    fs::create_dir_all(p.settings_dir()).unwrap();
    fs::hard_link(&neighbor, p.primary()).unwrap();
    assert!(p.save(&json!({"tts":"system"}), None, false).is_err());
    assert_eq!(fs::read(neighbor).unwrap(), b"{}");
}
#[test]
fn instructions_keep_unrelated_crlf_and_never_sync_without_consent() {
    let (dir, p) = fixture();
    let md = dir.path().join("AGENTS.md");
    fs::write(&md, b"# My instructions\r\n").unwrap();
    let path = md.to_str().unwrap();
    agent::instructions(
        &p,
        "install",
        &["codex", "--path", path, "--no-sync-config"],
    )
    .unwrap();
    let before = fs::read(&md).unwrap();
    assert!(before.starts_with(b"# My instructions\r\n"));
    agent::instructions(
        &p,
        "install",
        &["codex", "--path", path, "--no-sync-config"],
    )
    .unwrap();
    assert_eq!(fs::read(&md).unwrap(), before);
    assert!(!p.home.exists());
    assert!(io::read(Path::new("relative/path")).is_err());
}

#[test]
fn invalid_settings_leave_windows_connections_and_setup_untouched() {
    use super::super::commands;
    let (temp, p) = fixture();
    let bin = temp.path().join("bin");
    fs::create_dir_all(p.hooks()).unwrap();
    let file = p.home.join(".claude/settings.json");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, b"{}").unwrap();
    let codex = p.codex().join("hooks.json");
    let original = io::bytes(
        &json!({"hooks":{"SessionStart":[{"hooks":[{"command":hooks::cmd(&bin,"session-start").unwrap()}]}]}}),
    );
    fs::write(&codex, &original).unwrap();
    fs::create_dir_all(p.settings_dir()).unwrap();
    fs::write(p.primary(), b"{} bad").unwrap();
    for action in ["install", "uninstall"] {
        for agent in ["claude", "codex"] {
            assert!(commands::execute(&p, &bin, &[action, agent]).is_err());
            assert_eq!(fs::read(&file).unwrap(), b"{}");
            assert_eq!(fs::read(&codex).unwrap(), original);
        }
    }
    let mut request = plan("system");
    request["agent_target"] = "claude".into();
    request["install_claude_hook"] = true.into();
    assert_ne!(setup::apply(&p, &bin, Ok(request)).0, 0);
    assert_eq!(fs::read(&file).unwrap(), b"{}");
    assert!(!file.with_extension("json.jarvis-line.bak").exists());
    assert_eq!(fs::read(p.primary()).unwrap(), b"{} bad");
}

#[test]
fn failed_hook_or_config_publication_rolls_back_only_our_changes() {
    use super::super::commands;
    let (temp, p) = fixture();
    let bin = temp.path().join("bin");
    p.save(&json!({"integration_claude_enabled":true}), None, false)
        .unwrap();
    let previous = fs::read(p.primary()).unwrap();
    let file = p.home.join(".claude/settings.json");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, b"not json").unwrap();
    assert!(commands::execute(&p, &bin, &["uninstall", "claude"]).is_err());
    assert_eq!(fs::read(p.primary()).unwrap(), previous);
    let backup = file.with_extension("json.bak");
    let mut changes = io::Changes::default();
    changes.write(&backup, None, b"saved").unwrap();
    changes.write(&file, Some(b"not json"), b"{}").unwrap();
    changes.write(&p.primary(), Some(&previous), b"{}").unwrap();
    let active = io::source(&p.primary()).unwrap().unwrap();
    assert!(changes.commit().is_err());
    drop(active);
    assert!(!backup.exists());
    assert_eq!(fs::read(&file).unwrap(), b"not json");
    assert_eq!(fs::read(p.primary()).unwrap(), previous);
}

#[test]
fn fresh_store_is_local_only_and_changed_claims_or_dual_sources_block_saves() {
    let (_dir, p) = fixture();
    p.save(&json!({"tts":"system","speech_enabled":false}), None, false)
        .unwrap();
    assert_eq!(p.primary(), p.local.join("Jarvis Line/config.json"));
    assert!(!p.hooks().exists());
    assert_eq!(p.raw().unwrap().0["speech_enabled"], false);
    fs::create_dir_all(p.hooks()).unwrap();
    fs::write(p.legacy(), b"{}").unwrap();
    assert!(p.raw().is_err());
    fs::remove_file(p.legacy()).unwrap();
    fs::write(p.primary(), b"{}").unwrap();
    assert!(p.raw().is_err());
    assert!(p.save(&json!({"volume":0.1}), None, false).is_err());
    assert_eq!(fs::read(p.primary()).unwrap(), b"{}");
}

#[test]
fn managed_storage_creates_a_private_tree_without_changing_an_existing_parent() {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Security::*;
    let (_tmp, p) = fixture();
    fs::create_dir_all(&p.local).unwrap();
    let acl = |path: &Path| {
        let wide = path
            .as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<_>>();
        let mut descriptor = [0usize; 512];
        let mut length = 0;
        let ptr = descriptor.as_mut_ptr().cast();
        let mut control = 0;
        let mut revision = 0;
        let mut present = 0;
        let mut defaulted = 0;
        let mut dacl = std::ptr::null_mut();
        unsafe {
            assert_ne!(
                GetFileSecurityW(
                    wide.as_ptr(),
                    DACL_SECURITY_INFORMATION,
                    ptr,
                    std::mem::size_of_val(&descriptor) as u32,
                    &mut length
                ),
                0
            );
            assert_ne!(
                GetSecurityDescriptorControl(ptr, &mut control, &mut revision),
                0
            );
            assert_ne!(
                GetSecurityDescriptorDacl(ptr, &mut present, &mut dacl, &mut defaulted),
                0
            );
            assert!(present != 0 && !dacl.is_null());
            (control & SE_DACL_PROTECTED != 0, (*dacl).AceCount)
        }
    };
    let previous = acl(&p.local);
    p.save(&json!({"tts":"system"}), None, false).unwrap();
    assert_eq!(acl(&p.local), previous);
    assert_eq!(acl(&p.settings_dir()), (true, 1));
    let voices = p.dirs().ensure(crate::location::Area::Voices).unwrap();
    let (custom, created) = voices.child("Custom", true).unwrap();
    assert!(created);
    assert_eq!(acl(&custom.path), (true, 1));
    io::require_private(&custom.path, true).unwrap();
    let output = custom.path.join("member");
    let file = crate::location::managed::create(&custom, "member").unwrap();
    drop(file);
    assert_eq!(acl(&output), (true, 1));
    io::require_private(&output, false).unwrap();
    assert!(crate::location::managed::create(&custom, "member").is_err());
    let inherited = custom.path.join("inherited");
    fs::write(&inherited, b"fixture").unwrap();
    assert_eq!(acl(&inherited).1, 1);
    assert!(io::require_private(&output, true).is_err());
    if previous.1 > 1 {
        assert!(io::require_private(&p.local, true).is_err());
    }
    assert_eq!(acl(&p.local), previous);
}
