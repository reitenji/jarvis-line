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
fn plan(tts: &str) -> serde_json::Value {
    json!({"version":1,"tts":tts,"language":"English","agent_target":"codex","instruction_scope":"global","speak_mode":"final_only","start_runtime":false,"test_voice":false,"install_codex_hook":false})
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
    p.save(&json!({"volume":0.3}), None, false).unwrap();
    let (raw, _) = p.raw().unwrap();
    assert_eq!(raw["my_private_setting"]["enabled"], true);
    assert!(raw.get("max_queue_size").is_none());
    assert_eq!(fs::read(p.legacy()).unwrap(), legacy);
    assert_eq!(
        fs::read(p.legacy().with_extension("json.migrated.bak")).unwrap(),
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
    fs::write(p.hooks().join("jarvis_line_trace.jsonl"), r#"{"message_id":"private","event":"completed","phase":"final_answer","ts_ms":42,"text":"private"}"#).unwrap();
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
fn desktop_apply_edits_volume_and_chime_in_one_config_write() {
    let (dir, p) = fixture();
    let bin = dir.path().join("bin");
    let exe = dir.path().join("silent.exe");
    fs::write(&exe, b"fixture; never executed").unwrap();
    let original = json!({"tts":"command","command":[exe,"{text}"],"volume":0.375,"speech_enabled":false,"keep":17});
    p.save(&original, Some(&json!({})), false).unwrap();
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
        io::obj(&fs::read(p.primary().with_extension("json.setup.bak")).unwrap()).unwrap(),
        original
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
