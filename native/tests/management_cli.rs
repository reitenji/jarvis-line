#![cfg(target_os = "macos")]
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Output, Stdio},
};
use tempfile::tempdir;

#[path = "management/import.rs"]
mod import;
#[path = "management/ownership.rs"]
mod ownership;

fn run(h: &Path, args: &[&str], input: &[u8]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_jarvis-line"))
        .args(args)
        .env_clear()
        .env("HOME", h)
        .env("PATH", "/usr/bin:/bin")
        .current_dir(h)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    child.wait_with_output().unwrap()
}
fn value(o: Output, code: i32) -> Value {
    assert_eq!(o.status.code(), Some(code), "{o:?}");
    serde_json::from_slice(&o.stdout).unwrap()
}
#[test]
fn desktop_inspection_combines_live_status_and_only_the_editable_settings() {
    let dir = tempdir().unwrap();
    let h = dir.path();
    let inspect = |args: &[&str]| value(run(h, args, b""), 0);
    let desktop = || {
        inspect(&[
            "setup",
            "inspect",
            "--language",
            "English",
            "--json",
            "--with-status",
        ])
    };
    let fresh = desktop();
    assert_eq!(fresh["config_exists"], false);
    assert_eq!(fresh["current"]["volume_percent"], 70);
    assert_eq!(fresh["runtime_version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(fresh["status"], inspect(&["doctor", "--json"]));
    assert_eq!(fs::read_dir(h).unwrap().count(), 0);

    let hooks = h.join(".codex/hooks");
    fs::create_dir_all(&hooks).unwrap();
    let file = hooks.join("jarvis_line_config.json");
    let profile = json!({
        "tts":"command", "command":["/bin/echo", "{text}"], "custom_secret":"not-for-the-ui",
        "line_language":"Turkish", "volume":"0.35", "final_chime_volume":0.2,
        "integration_codex_enabled":false,"integration_claude_enabled":true,
        "speech_enabled":false, "cleanup_interval_hours":168, "desktop_theme":"dark"
    })
    .to_string();
    fs::write(&file, &profile).unwrap();
    fs::write(
        hooks.join(".jarvis_line_state.json"),
        json!({
            "__watcher__":{"pid":std::process::id()}, "__audio_worker__":{"pid":-1}
        })
        .to_string(),
    )
    .unwrap();
    let plain = inspect(&["setup", "inspect", "--json", "--language", "English"]);
    assert!(plain.get("status").is_none());
    assert!(plain["current"].get("command_editor").is_none());
    let view = desktop();
    assert_eq!(view["status"], inspect(&["doctor", "--json"]));
    assert_eq!(view["status"]["watcher"]["ok"], true);
    assert_eq!(
        view["status"]["assistant_updates"],
        json!({"codex":false,"claude":true,"antigravity":false})
    );
    assert_eq!(view["status"]["audio_worker"]["running"], false);
    assert_eq!(view["environment"], plain["environment"]);
    assert_eq!(view["backend_options"], plain["backend_options"]);
    assert_eq!(view["current"]["line_language"], "Turkish");
    assert_eq!(
        view["current"]["maintenance"]["cleanup_interval_hours"],
        168
    );
    assert_eq!(view["current"]["desktop_theme"], "dark");
    assert_eq!(view["current"]["volume_percent"], 35);
    assert_eq!(view["current"]["chime_volume_percent"], 20);
    assert_eq!(
        view["current"]["command_editor"],
        r#"["/bin/echo","{text}"]"#
    );
    assert_eq!(view["speech_enabled"], false);
    assert!(!view.to_string().contains("not-for-the-ui"));
    assert_eq!(fs::read_to_string(&file).unwrap(), profile);

    fs::write(&file, br#"{"tts":"system","volume":0,"quiet_hours":null}"#).unwrap();
    let changed = inspect(&["setup", "inspect", "--json", "--with-status"]);
    assert_eq!(changed["current"]["tts"], "system");
    assert_eq!(changed["current"]["volume_percent"], 0);
    assert_eq!(changed["current"]["quiet_hours"], "");
    assert_eq!(changed["current"]["command_editor"], "");
    assert_eq!(changed["speech_enabled"], true);
}

#[test]
fn assistant_delivery_preferences_are_independent_and_validated() {
    let dir = tempdir().unwrap();
    let h = dir.path();
    let patch = |data: Value| run(h, &["config", "patch"], data.to_string().as_bytes());
    let settings = json!({
        "integration_codex_instruction_mode":"automatic",
        "integration_claude_instruction_mode":"off",
        "integration_codex_speak_mode":"requests_only",
        "integration_codex_announce_speaker":"on_change",
        "integration_codex_announce_project":true,
        "integration_claude_announce_speaker":"every_update",
        "integration_claude_announce_project":false,
        "integration_codex_subagents":true,
        "integration_codex_volume_percent":40,
        "integration_codex_voice_boost":"strong",
        "integration_claude_voice_boost":"normal",
        "integration_codex_attention_enabled":false,
        "integration_claude_speak_mode":"final_only",
        "integration_claude_subagents":false,
        "integration_claude_volume_percent":80,
        "integration_claude_attention_enabled":true
    });
    assert!(patch(settings.clone()).status.success());
    assert!(
        !patch(json!({"integration_codex_announce_speaker":"sometimes"}))
            .status
            .success()
    );
    assert!(!patch(json!({"integration_codex_announce_project":"yes"}))
        .status
        .success());
    assert!(!patch(json!({"integration_codex_instruction_mode":"bad"}))
        .status
        .success());
    assert!(!patch(json!({"integration_codex_voice_boost":"extra"}))
        .status
        .success());
    assert!(!patch(json!({"integration_codex_volume_percent":101}))
        .status
        .success());
    assert!(
        !patch(json!({"integration_claude_attention_enabled":"yes"}))
            .status
            .success()
    );
    let report = value(
        run(h, &["setup", "inspect", "--json", "--with-status"], b""),
        0,
    );
    for (key, expected) in settings.as_object().unwrap() {
        match key.as_str() {
            "integration_codex_announce_project" => assert_eq!(report["current"][key], "on_change"),
            "integration_claude_announce_project" => assert_eq!(report["current"][key], "off"),
            _ => assert_eq!(&report["current"][key], expected, "{key}"),
        }
    }
}

#[test]
fn independent_project_mode_roundtrips_without_enabling_old_hidden_names() {
    let dir = tempdir().unwrap();
    let h = dir.path();
    let patch = |d: Value| {
        assert!(run(h, &["config", "patch"], d.to_string().as_bytes())
            .status
            .success())
    };
    let current = || {
        value(
            run(h, &["setup", "inspect", "--json", "--with-status"], b""),
            0,
        )["current"]
            .clone()
    };
    let project = "integration_codex_announce_project";
    let speaker = "integration_codex_announce_speaker";
    patch(json!({(project):true,(speaker):"off"}));
    assert_eq!(current()[project], "off");
    patch(json!({(speaker):"on_change"}));
    assert_eq!(current()[project], "off");
    patch(json!({(project):"every_update",(speaker):"off"}));
    assert_eq!(current()[project], "every_update");
    assert_eq!(current()[speaker], "off");
    patch(json!({(speaker):"every_update",(project):"on_change"}));
    assert_eq!(current()[project], "on_change");
    assert_eq!(current()[speaker], "every_update");
}

#[test]
fn speech_profiles_persist_across_cli_restarts_and_reject_invalid_edits() {
    let dir = tempdir().unwrap();
    let h = dir.path();
    let rows = json!([
        {"agent":"codex","language":"Turkish","pinned":true,"voice":{"tts":"system","system_voice":"Yelda"},"style":"Warm","instructions":"Use short sentences."},
        {"agent":"codex","language":"English","style":"Formal"},
        {"agent":"claude","language":"Turkish","style":"Witty"},
        {"agent":"codex","event":"questions","language":"Turkish","voice":{"tts":"system","system_voice":"Yelda"}},
        {"agent":"codex","event":"results","language":"English","voice":{"tts":"system","system_voice":"Ava"}}
    ]);
    let patch = |data: Value| run(h, &["config", "patch"], data.to_string().as_bytes());
    let inspect = || {
        value(
            run(h, &["setup", "inspect", "--json", "--with-status"], b""),
            0,
        )["current"]["speech_profiles"]
            .clone()
    };
    assert!(patch(json!({"tts":"system","speech_profiles":rows}))
        .status
        .success());
    assert_eq!(inspect(), rows);
    assert!(!patch(json!({"speech_profiles":[rows[3],rows[3]]}))
        .status
        .success());
    assert_eq!(inspect(), rows);
    assert!(!patch(json!({"speech_profiles":[rows[0],rows[0]]}))
        .status
        .success());
    assert_eq!(inspect(), rows);
    assert!(patch(json!({"speech_profiles":[]})).status.success());
    assert_eq!(inspect(), json!([]));
    assert!(!h.join("AGENTS.md").exists());
}

#[test]
fn legacy_index_is_ignored_without_migrating_settings() {
    use std::net::TcpListener;
    let dir = tempdir().unwrap();
    let h = dir.path();
    let support = h.join("Library/Application Support/Jarvis Line");
    fs::create_dir_all(&support).unwrap();
    let config = support.join("config.json");
    let index = TcpListener::bind("127.0.0.1:0").unwrap();
    index.set_nonblocking(true).unwrap();
    let original = json!({"update_source":"pypi", "update_index_url":format!("http://{}", index.local_addr().unwrap()),
        "update_git_repo":"file:///not-an-https-repo", "update_git_ref":"release-branch"}).to_string();
    fs::write(&config, &original).unwrap();
    let effective = value(run(h, &["config", "get"], b""), 0);
    assert_eq!(effective["update_source"], "git");
    assert_eq!(effective["update_git_ref"], "release-branch");
    assert!(effective["update_git_repo"].is_null());
    assert!(effective.get("update_index_url").is_none());
    let check = run(h, &["update", "check"], b"");
    assert_eq!(check.status.code(), Some(1));
    assert!(String::from_utf8(check.stdout)
        .unwrap()
        .contains("update_git_repo"));
    for args in [
        &["update", "check", "--source", "pypi"][..],
        &["update", "check", "--index-url", "http://localhost"],
        &["update", "configure", "--source", "pypi"],
        &["update", "apply", "--source", "pypi"],
        &["config", "set", "update_source", "pypi"],
    ] {
        assert!(!run(h, args, b"").status.success(), "{args:?}");
    }
    assert_eq!(
        index.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    assert_eq!(fs::read_to_string(config).unwrap(), original);
}

#[test]
fn update_repo_is_checked_before_persistence_and_use() {
    let dir = tempdir().unwrap();
    let h = dir.path();
    let support = h.join("Library/Application Support/Jarvis Line");
    fs::create_dir_all(&support).unwrap();
    let config = support.join("config.json");
    let public = "https://example.org/team/repo.git";
    let private = "https://example.invalid/repo.git?token=benign-marker";
    let patch = json!({"update_git_repo":private}).to_string();
    assert!(run(h, &["update", "configure", "--git-repo", public], b"")
        .status
        .success());
    let original = fs::read(&config).unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&original).unwrap()["update_git_repo"],
        public
    );
    for (args, input) in [
        (&["update", "configure", "--git-repo", private][..], ""),
        (&["config", "set", "update_git_repo", private], ""),
        (&["config", "patch"], patch.as_str()),
        (&["update", "check", "--repo", private], ""),
    ] {
        let out = run(h, args, input.as_bytes());
        assert!(!out.status.success());
        let output = [out.stdout, out.stderr].concat();
        let message = String::from_utf8(output).unwrap();
        if args.starts_with(&["update", "configure"]) {
            assert!(message.contains("operation failed"));
        } else {
            assert!(message.contains("update_git_repo"));
        }
        assert!(!message.contains("benign-marker"));
        assert_eq!(fs::read(&config).unwrap(), original);
    }

    // A pre-existing user file can still be sanitized. Modifying an owned file
    // out of band is a different case (covered by storage_layout).
    let user = tempdir().unwrap();
    let h = user.path();
    let support = h.join("Library/Application Support/Jarvis Line");
    fs::create_dir_all(&support).unwrap();
    let config = support.join("config.json");
    fs::write(&config, &patch).unwrap();
    assert!(value(run(h, &["config", "get", "update_git_repo"], b""), 0).is_null());
    for args in [&["update", "check"][..], &["config", "set", "volume", "1"]] {
        let out = run(h, args, b"");
        assert!(!out.status.success());
        assert!(!String::from_utf8([out.stdout, out.stderr].concat())
            .unwrap()
            .contains("benign-marker"));
        assert_eq!(fs::read_to_string(&config).unwrap(), patch);
    }
    assert!(run(h, &["config", "set", "update_git_repo", "null"], b"")
        .status
        .success());
    assert!(
        serde_json::from_slice::<Value>(&fs::read(config).unwrap()).unwrap()["update_git_repo"]
            .is_null()
    );
}

#[test]
fn guided_setup_rejects_an_untrusted_voice_or_unavailable_hook_before_writing() {
    let dir = tempdir().unwrap();
    let h = dir.path();
    let plan = json!({"version":1,"tts":"system","speak_mode":"final_only","language":"English",
        "profile_voice":{"tts":"system","system_voice":null},"agent_target":"codex",
        "instruction_scope":"global","instruction_mode":"automatic","start_runtime":false});
    for (change, code) in [
        (json!({"agent_target":"antigravity"}), 2),
        (json!({"instruction_mode":"sometimes"}), 2),
        (json!({"instruction_scope":"project"}), 2),
        (
            json!({"profile_voice":{"tts":"system","system_voice":"Ava","command":["anything"]}}),
            2,
        ),
        (
            json!({"tts":"piper","profile_voice":{"tts":"piper","piper_managed":false,
            "piper_model_path":"/not-in-library.onnx","piper_length_scale":1.0}}),
            1,
        ),
    ] {
        let mut request = plan.clone();
        request
            .as_object_mut()
            .unwrap()
            .extend(change.as_object().unwrap().clone());
        assert_eq!(
            value(
                run(
                    h,
                    &["setup", "apply", "--stdin", "--json", "--managed"],
                    &serde_json::to_vec(&request).unwrap()
                ),
                code
            )["ok"],
            false
        );
        assert!(!h
            .join("Library/Application Support/Jarvis Line/config.json")
            .exists());
        assert!(!h.join(".codex/hooks.json").exists());
    }
}

#[test]
fn guided_setup_rejects_removed_system_voices_and_broken_hooks_before_any_write() {
    let dir = tempdir().unwrap();
    let home = dir.path();
    let config = home.join("Library/Application Support/Jarvis Line/config.json");
    let hooks = home.join(".codex/hooks.json");
    let mut plan = json!({"version":1,"tts":"system","speak_mode":"final_only","language":"English",
        "profile_voice":{"tts":"system","system_voice":"Missing-test-voice-93c1"},"agent_target":"codex",
        "instruction_scope":"global","instruction_mode":"automatic","install_codex_hook":true,"start_runtime":false});
    let apply = |p: &Value| {
        run(
            home,
            &["setup", "apply", "--stdin", "--json", "--managed"],
            &serde_json::to_vec(p).unwrap(),
        )
    };
    let missing = value(apply(&plan), 1);
    assert!(missing["error"].as_str().unwrap().contains("voice"));
    assert!(!config.exists() && !hooks.exists());
    fs::create_dir_all(hooks.parent().unwrap()).unwrap();
    fs::write(&hooks, br#"{"hooks":{"SessionStart":false}}"#).unwrap();
    plan["profile_voice"]["system_voice"] = Value::Null;
    assert_eq!(value(apply(&plan), 1)["ok"], false);
    assert!(!config.exists());
    assert_eq!(
        fs::read_to_string(&hooks).unwrap(),
        r#"{"hooks":{"SessionStart":false}}"#
    );
    plan["install_codex_hook"] = false.into();
    let mut other = plan.clone();
    other["agent_target"] = "claude".into();
    other["install_claude_hook"] = true.into();
    let file = home.join(".claude/settings.json");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, b"not-json").unwrap();
    assert_eq!(value(apply(&other), 1)["ok"], false);
    assert!(!config.exists());
    assert_eq!(fs::read(&file).unwrap(), b"not-json");
    let file = home.join(".gemini/config/hooks.json");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, b"not-json").unwrap();
    other["agent_target"] = "antigravity".into();
    other["instruction_mode"] = "manual".into();
    other["install_claude_hook"] = false.into();
    other["install_antigravity_hook"] = true.into();
    assert_eq!(value(apply(&other), 1)["ok"], false);
    assert!(!config.exists());
    assert_eq!(fs::read(&file).unwrap(), b"not-json");
    fs::write(&hooks, b"not-json").unwrap();
    let inspected = value(
        run(home, &["setup", "inspect", "--json", "--with-status"], b""),
        0,
    );
    assert_eq!(inspected["status"]["codex_hook_installed"], false);
    assert_eq!(inspected["status"]["codex_hook_error"], true);
    assert_eq!(value(apply(&plan), 0)["ok"], true);
    assert_eq!(fs::read(hooks).unwrap(), b"not-json");
}

#[test]
fn guided_profile_setup_saves_the_reviewed_voice_and_never_overwrites_another_assistant() {
    let dir = tempdir().unwrap();
    let h = dir.path();
    let mock = h.join("Applications/Codex.app/Contents/Resources/codex");
    fs::create_dir_all(mock.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink("/usr/bin/true", mock).unwrap();
    let config = h.join("Library/Application Support/Jarvis Line/config.json");
    let read = || serde_json::from_slice::<Value>(&fs::read(&config).unwrap()).unwrap();
    let apply = |plan: &Value| {
        value(
            run(
                h,
                &["setup", "apply", "--stdin", "--json", "--managed"],
                &serde_json::to_vec(plan).unwrap(),
            ),
            0,
        )
    };
    let out = Command::new("/usr/bin/say")
        .args(["-v", "?"])
        .output()
        .unwrap();
    let list = String::from_utf8_lossy(&out.stdout);
    let installed = list.lines().find_map(|line| {
        Some(
            line.split_once('#')?
                .0
                .trim()
                .rsplit_once(char::is_whitespace)?
                .0
                .trim(),
        )
    });
    let mut plan = json!({"version":1,"tts":"system","speak_mode":"final_only","language":"Turkish",
        "profile_voice":{"tts":"system","system_voice":installed},"agent_target":"codex",
        "instruction_scope":"global","instruction_mode":"automatic","start_runtime":false,
        "install_codex_hook":true});
    assert_eq!(apply(&plan)["ok"], true);
    let mut cfg = read();
    assert!(h.join(".codex/hooks.json").is_file());
    assert!(!h.join(".codex/AGENTS.md").exists());
    assert_eq!(cfg["integration_codex_instruction_mode"], "automatic");
    assert_eq!(cfg["speech_profiles"][0]["voice"], plan["profile_voice"]);
    assert!(
        jarvis_line_native::integrations::session_context(&cfg, "codex")
            .unwrap()
            .contains("Turkish")
    );
    cfg["speech_profiles"][0]["style"] = "Warm".into();
    cfg["speech_profiles"][0]["instructions"] = "Keep it short.".into();
    cfg["speech_enabled"] = false.into();
    cfg["integration_codex_request_kind"] = "input_required".into();
    let original = cfg.clone();
    assert!(run(h, &["config", "patch"], cfg.to_string().as_bytes())
        .status
        .success());
    plan["install_codex_hook"] = false.into();
    plan["agent_target"] = "claude".into();
    plan["language"] = "English".into();
    plan["profile_voice"]["system_voice"] = Value::Null;
    plan["instruction_mode"] = "manual".into();
    assert_eq!(apply(&plan)["ok"], true);
    let cfg = read();
    for key in [
        "tts",
        "system_voice",
        "line_language",
        "integration_codex_request_kind",
        "speech_enabled",
        "integration_codex_instruction_mode",
    ] {
        assert_eq!(cfg[key], original[key], "{key}");
    }
    assert_eq!(cfg["speech_profiles"][0], original["speech_profiles"][0]);
    let other = &cfg["speech_profiles"][1];
    assert_eq!(other["agent"], "claude");
    assert_eq!(other["voice"], plan["profile_voice"]);
    assert!(!h.join(".claude/CLAUDE.md").exists());
    plan["agent_target"] = "codex".into();
    plan["language"] = "Turkish".into();
    plan["profile_voice"]["system_voice"] = Value::Null;
    assert_eq!(apply(&plan)["ok"], true);
    let cfg = read();
    assert_eq!(cfg["speech_profiles"].as_array().unwrap().len(), 2);
    assert_eq!(cfg["speech_profiles"][0]["style"], "Warm");
    assert_eq!(cfg["speech_profiles"][0]["instructions"], "Keep it short.");
    assert_eq!(cfg["speech_profiles"][0]["voice"], plan["profile_voice"]);
    assert_eq!(cfg["speech_profiles"][1], *other);
}

#[test]
fn gui_plan_keeps_custom_settings_and_never_writes_agent_instructions() {
    let dir = tempdir().unwrap();
    let h = dir.path();
    let support = h.join("Library/Application Support/Jarvis Line");
    fs::create_dir_all(&support).unwrap();
    let config = support.join("config.json");
    let original =
        br#"{"tts":"system","system_voice":"Daniel","custom_other":{"secret":"fixture"}}"#;
    fs::write(&config, original).unwrap();
    let inspect = value(
        run(
            h,
            &["setup", "inspect", "--json", "--language", "Turkish"],
            b"",
        ),
        0,
    );
    assert_eq!(inspect["language"], "Turkish");
    assert_eq!(inspect["needs_setup"], false);
    assert_eq!(inspect["current"]["tts"], "system");
    let plan = json!({"version":1,"tts":"system","speak_mode":"off","language":"German","agent_target":"claude","instruction_scope":"project","start_runtime":false,"attention_enabled":true});
    let out = value(
        run(
            h,
            &["setup", "apply", "--stdin", "--json", "--managed"],
            &serde_json::to_vec(&plan).unwrap(),
        ),
        0,
    );
    assert_eq!(out["ok"], true);
    assert_eq!(out["instruction"]["filename"], "CLAUDE.md");
    assert!(out["instruction"]["text"]
        .as_str()
        .unwrap()
        .contains("written in German."));
    assert!(!h.join("CLAUDE.md").exists());
    assert!(!h.join(".codex").exists());
    assert_eq!(
        fs::read(support.join("config.json.setup.bak")).unwrap(),
        original
    );
    let cfg: Value = serde_json::from_slice(&fs::read(config).unwrap()).unwrap();
    assert_eq!(cfg["speech_enabled"], false);
    assert_eq!(cfg["system_voice"], "Daniel");
    assert_eq!(cfg["custom_other"]["secret"], "fixture");
    assert_eq!(
        out["steps"].as_array().unwrap().last().unwrap()["status"],
        "healthy-for-requested-scope"
    );
    let doctor = value(run(h, &["doctor", "--json"], b""), 0);
    assert_eq!(doctor["selected_tts"], "system");
    assert_eq!(doctor["audio_worker"]["idle_ok"], true);
    let done = run(h, &["config", "set", "attention_enabled", "false"], b"");
    assert!(done.status.success());
    assert_eq!(done.stdout, b"Set attention_enabled = False\n");
    assert_eq!(
        value(run(h, &["config", "get", "attention_enabled"], b""), 0),
        false
    );
    assert!(String::from_utf8(run(h, &["status"], b"").stdout)
        .unwrap()
        .contains("speak_mode: off"));
}
#[test]
fn invalid_reviewed_plans_and_unsigned_uninstall_have_no_side_effects() {
    let dir = tempdir().unwrap();
    let h = dir.path();
    let base = json!({"version":1,"language":"English","tts":"piper","agent_target":"codex","instruction_scope":"global","speak_mode":"final_only","install_piper":true});
    for bytes in [
        serde_json::to_vec(&base).unwrap(),
        vec![b' '; 65537],
        b"not JSON".to_vec(),
        vec![0xff],
    ] {
        let err = value(
            run(
                h,
                &["setup", "apply", "--stdin", "--json", "--managed"],
                &bytes,
            ),
            2,
        );
        assert_eq!(err["version"], 1);
        assert_eq!(err["ok"], false);
        assert!(err["error"].is_string());
    }
    assert_eq!(fs::read_dir(h).unwrap().count(), 0);
    let hooks = h.join(".codex");
    fs::create_dir(&hooks).unwrap();
    let original = b"{\"hooks\":{},\"user\":true}";
    fs::write(hooks.join("hooks.json"), original).unwrap();
    for args in [
        &["voice", "uninstall-app", "--json"][..],
        &["voice", "uninstall-app", "--yes", "--json"],
    ] {
        let denied = value(run(h, args, b""), 1);
        assert_eq!(denied["ok"], false);
        assert!(!denied["detail"].as_str().unwrap().is_empty());
    }
    assert_eq!(fs::read(hooks.join("hooks.json")).unwrap(), original);
}

#[test]
fn malformed_speech_switch_never_enables_playback() {
    let dir = tempdir().unwrap();
    let h = dir.path();
    let get = || value(run(h, &["config", "get", "speech_enabled"], b""), 0);
    assert!(run(h, &["config", "set", "speech_enabled", "false"], b"")
        .status
        .success());
    for invalid in ["null", "off", "1"] {
        assert!(!run(h, &["config", "set", "speech_enabled", invalid], b"")
            .status
            .success());
        assert_eq!(get(), false);
    }
    let legacy = tempdir().unwrap();
    let hooks = legacy.path().join(".codex/hooks");
    fs::create_dir_all(&hooks).unwrap();
    let path = hooks.join("jarvis_line_config.json");
    fs::write(&path, r#"{"speech_enabled":null}"#).unwrap();
    assert_eq!(
        value(
            run(legacy.path(), &["config", "get", "speech_enabled"], b""),
            0
        ),
        false
    );
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        r#"{"speech_enabled":null}"#
    );
}

fn no_start_plan() -> Value {
    json!({"version":1,"tts":"system","speak_mode":"final_only","language":"English",
        "profile_voice":{"tts":"system","system_voice":null},"agent_target":"claude",
        "instruction_scope":"global","instruction_mode":"automatic","start_runtime":false,
        "install_claude_hook":true})
}

#[test]
fn onboarding_opt_out_blocks_sessions_until_explicit_start() {
    let home = tempdir().unwrap();
    let h = home.path();
    let apply = || {
        value(
            run(
                h,
                &["setup", "apply", "--stdin", "--json", "--managed"],
                no_start_plan().to_string().as_bytes(),
            ),
            0,
        )
    };
    let status = || value(run(h, &["doctor", "--json"], b""), 0);
    assert_eq!(apply()["ok"], true);
    assert_eq!(status()["watcher"]["stopped"], true);
    assert_eq!(status()["claude_hook_installed"], true);
    // Replace even the pinned voice with a file-only sink before submitting finals.
    let sink = h.join("synthetic-output");
    let patch = json!({"tts":"command","speech_profiles":[],
        "command":["/bin/sh","-c",r#"printf '%s\n' "$2" >> "$1""#,"sink",sink,"{text}"],
        "game_mode":"off", "fallback_tts":null,"warm_tts":false,"final_chime_enabled":false});
    let out = run(h, &["config", "patch"], patch.to_string().as_bytes());
    assert!(out.status.success(), "{out:?}");
    let final_reply = |id: &str, line: &str| {
        let event = json!({"session_id":id,"hook_event_name":"Stop","last_assistant_message":format!("Jarvis line: {line}")});
        let out = run(h, &["claude-hook", "Stop"], event.to_string().as_bytes());
        assert!(out.status.success() && out.stdout.is_empty());
    };
    for id in ["stopped-1", "stopped-2"] {
        let event = json!({"session_id":id,"hook_event_name":"SessionStart","source":"startup"});
        let out = run(
            h,
            &["claude-hook", "SessionStart"],
            event.to_string().as_bytes(),
        );
        assert!(out.status.success() && out.stdout.is_empty());
        final_reply(id, "Do not replay.");
    }
    let st = status();
    assert!(st["watcher"]["pid"].is_null());
    assert_eq!(st["queue_jobs"], 0);
    assert_eq!(st["speech_hooks"]["claude"]["sent"], false);
    assert!(!sink.exists());
    assert!(run(h, &["start"], b"").status.success());
    let event = json!({"session_id":"fresh","hook_event_name":"SessionStart","source":"startup"});
    let first = run(
        h,
        &["claude-hook", "SessionStart"],
        event.to_string().as_bytes(),
    );
    final_reply("fresh", "Fresh only.");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
    let mut result = status();
    while result["speech_hooks"]["claude"]["outcome"] != "completed"
        && std::time::Instant::now() < deadline
    {
        std::thread::sleep(std::time::Duration::from_millis(40));
        result = status();
    }
    assert!(run(h, &["stop"], b"").status.success());
    // Stop requests retirement. Both owners still need the runtime lock to
    // clear their records before setup can take its non-blocking lock.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
    loop {
        let stopped = status();
        if stopped["watcher"]["pid"].is_null() && stopped["audio_worker"]["pid"].is_null() {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "runtime did not retire"
        );
        std::thread::sleep(std::time::Duration::from_millis(40));
    }
    assert!(!first.stdout.is_empty());
    assert_eq!(result["speech_hooks"]["claude"]["outcome"], "completed");
    assert_eq!(fs::read_to_string(sink).unwrap(), "Fresh only.\n");
    assert_eq!(apply()["ok"], true);
    assert_eq!(status()["watcher"]["stopped"], true);
}

#[test]
fn onboarding_preserves_existing_listener_preference_and_refuses_damaged_state() {
    for stopped in [Some(true), Some(false), None] {
        let dir = tempdir().unwrap();
        let h = dir.path();
        let root = h.join("Library/Application Support/Jarvis Line");
        let state = root.join("Runtime/.jarvis_line_state.json");
        fs::create_dir_all(state.parent().unwrap()).unwrap();
        let before = match stopped {
            Some(stopped) => json!({"__runtime__":{"stopped":stopped,"updated_ts_ms":17}}),
            None => json!({"__runtime__":"bad"}),
        };
        fs::write(&state, before.to_string()).unwrap();
        let out = run(
            h,
            &["setup", "apply", "--stdin", "--json", "--managed"],
            no_start_plan().to_string().as_bytes(),
        );
        assert_eq!(out.status.success(), stopped.is_some(), "{out:?}");
        assert_eq!(fs::read_to_string(state).unwrap(), before.to_string());
        assert_eq!(h.join(".claude/settings.json").exists(), stopped.is_some());
        assert_eq!(root.join("config.json").exists(), stopped.is_some());
        if stopped == Some(false) {
            let st = value(run(h, &["doctor", "--json"], b""), 0);
            assert_eq!(st["watcher"]["waiting"], true);
        }
    }
}

#[test]
fn onboarding_codex_opt_out_suppresses_two_synthetic_session_starts() {
    let home = tempdir().unwrap();
    let h = home.path();
    // Invoke the same SessionStart entry point as a registered hook without
    // discovering or invoking any locally installed Codex executable.
    let plan = json!({"version":1,"tts":"system","speak_mode":"final_only","language":"English",
        "profile_voice":{"tts":"system","system_voice":null},"agent_target":"codex",
        "instruction_scope":"global","instruction_mode":"automatic","start_runtime":false,
        "install_codex_hook":false});
    assert_eq!(
        value(
            run(
                h,
                &["setup", "apply", "--stdin", "--json", "--managed"],
                plan.to_string().as_bytes()
            ),
            0
        )["ok"],
        true
    );
    let sessions = h.join(".codex/sessions");
    fs::create_dir_all(&sessions).unwrap();
    for id in [
        "00000000-aaaa-aaaa-aaaa-000000000001",
        "00000000-bbbb-bbbb-bbbb-000000000002",
    ] {
        let event = json!({"session_id":id,"hook_event_name":"SessionStart","source":"startup"});
        let out = run(h, &["session-start"], event.to_string().as_bytes());
        assert!(out.status.success() && out.stdout.is_empty());
        fs::write(sessions.join(format!("rollout-{id}.jsonl")), format!("{}\n",json!({
            "type":"response_item","payload":{"type":"message","role":"assistant","phase":"final",
            "content":"Jarvis line: Earlier."}
        }))).unwrap();
        let st = value(run(h, &["doctor", "--json"], b""), 0);
        assert_eq!(st["watcher"]["stopped"], true);
        assert!(st["watcher"]["pid"].is_null());
        assert_eq!(st["queue_jobs"], 0);
        assert_eq!(st["speech_hooks"]["codex"]["sent"], false);
        assert_ne!(st["speech_hooks"]["codex"]["current_session"], true);
    }
}

#[test]
fn onboarding_opt_out_preserves_a_live_watcher_and_fails_closed_under_lock() {
    for busy in [true, false] {
        let home = tempdir().unwrap();
        let h = home.path();
        let root = h.join("Library/Application Support/Jarvis Line");
        let runtime = root.join("Runtime");
        fs::create_dir_all(&runtime).unwrap();
        let file = fs::File::create(runtime.join(".jarvis_line.lock")).unwrap();
        if busy {
            file.try_lock().unwrap();
        }
        let state = runtime.join(".jarvis_line_state.json");
        let before = json!({"__watcher__":{"pid":std::process::id(),"instance":"fixture"}});
        fs::write(&state, before.to_string()).unwrap();
        let out = run(
            h,
            &["setup", "apply", "--stdin", "--json", "--managed"],
            no_start_plan().to_string().as_bytes(),
        );
        assert_eq!(out.status.success(), !busy, "{out:?}");
        assert_eq!(fs::read_to_string(state).unwrap(), before.to_string());
        assert_eq!(h.join(".claude/settings.json").exists(), !busy);
        assert_eq!(root.join("config.json").exists(), !busy);
    }
}

#[test]
fn onboarding_first_connection_after_saving_preferences_is_still_opt_in() {
    let home = tempdir().unwrap();
    let h = home.path();
    assert!(run(h, &["config", "patch"], br#"{"tts":"system"}"#)
        .status
        .success());
    let apply = || {
        value(
            run(
                h,
                &["setup", "apply", "--stdin", "--json", "--managed"],
                no_start_plan().to_string().as_bytes(),
            ),
            0,
        )
    };
    assert_eq!(apply()["ok"], true);
    let st = value(run(h, &["doctor", "--json"], b""), 0);
    assert_eq!(st["watcher"]["stopped"], true);
    // A legacy registration with no explicit stop is armed for session launch.
    let state = h.join("Library/Application Support/Jarvis Line/Runtime/.jarvis_line_state.json");
    fs::write(&state, "{}").unwrap();
    assert_eq!(apply()["ok"], true);
    let st = value(run(h, &["doctor", "--json"], b""), 0);
    assert_eq!(st["watcher"]["waiting"], true);
    assert_eq!(fs::read_to_string(state).unwrap(), "{}");
}

#[test]
fn onboarding_failed_registration_does_not_publish_a_staged_stop_or_settings() {
    let home = tempdir().unwrap();
    let h = home.path();
    let settings = h.join(".claude/settings.json");
    fs::create_dir_all(h.join(".claude/settings.json.jarvis-line.bak")).unwrap();
    fs::write(&settings, b"{}").unwrap();
    let out = run(
        h,
        &["setup", "apply", "--stdin", "--json", "--managed"],
        no_start_plan().to_string().as_bytes(),
    );
    assert!(!out.status.success());
    assert_eq!(fs::read(settings).unwrap(), b"{}");
    let root = h.join("Library/Application Support/Jarvis Line");
    assert!(!root.join("config.json").exists());
    assert!(!root.join("Runtime/.jarvis_line_state.json").exists());
    assert!(!root.join("Runtime").exists());
}

#[test]
fn onboarding_existing_preferences_without_direct_hooks_still_require_start() {
    let home = tempdir().unwrap();
    let h = home.path();
    assert!(run(
        h,
        &["config", "patch"],
        br#"{"tts":"system","speech_enabled":false}"#
    )
    .status
    .success());
    let mut plan = no_start_plan();
    plan["agent_target"] = "codex".into();
    plan["instruction_mode"] = "off".into();
    plan["install_claude_hook"] = false.into();
    for _ in 0..2 {
        assert_eq!(
            value(
                run(
                    h,
                    &["setup", "apply", "--stdin", "--json", "--managed"],
                    plan.to_string().as_bytes()
                ),
                0
            )["ok"],
            true
        );
        let st = value(run(h, &["doctor", "--json"], b""), 0);
        assert_eq!(st["watcher"]["stopped"], true);
        assert_eq!(st["watcher"]["waiting"], false);
        assert!(!h.join(".codex").exists() && !h.join(".claude").exists());
    }
}
