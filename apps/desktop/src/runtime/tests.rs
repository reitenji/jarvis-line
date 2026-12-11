use super::*;
use settings::{changes, make_plan, normalize, patch, voice_request};

/// Run against an extracted preview to detect drift between the bundled CLI
/// and the data the UI expects. Only issue read-only commands.
#[test]
#[ignore = "set JARVIS_DESKTOP_TEST_CLI to the packaged runtime"]
fn packaged_runtime_reports_desktop_state() {
    let exe = PathBuf::from(std::env::var_os("JARVIS_DESKTOP_TEST_CLI").expect("packaged CLI"));
    assert!(exe.is_absolute() && exe.is_file());
    let cli = Runtime(exe);
    for _ in 0..2 {
        let report = cli.execute(Action::Inspect).expect("read desktop status");
        assert!(report["runtime_version"].is_string());
        assert!(report["current"]["line_language"].is_string());
        assert!(report["current"]["volume_percent"].is_number());
        assert!(report["status"]["queue_jobs"].is_number());
        assert!(
            report["backend_options"]
                .as_array()
                .is_some_and(|arr| { arr.iter().any(|item| item["id"] == "piper") })
        );
    }
    let voices = cli
        .execute(Action::VoiceOptions)
        .expect("read voice settings");
    assert!(voices["values"].is_object());
    let status = cli.execute(Action::Diagnostics).expect("read diagnostics");
    assert!(status["deliveries"].is_array());
    let files = cli
        .execute(Action::Storage(false))
        .expect("inspect storage");
    assert!(files["eligible_files"].is_number());
    let script = cli
        .execute(Action::PluginSetup)
        .expect("locate marketplace");
    assert!(
        script
            .as_str()
            .unwrap()
            .contains("codex plugin marketplace add")
    );
    let text = cli
        .execute(Action::Instructions("English".into()))
        .expect("read instructions");
    assert!(text.as_str().unwrap().contains("Jarvis line:"));
}

fn draft() -> Value {
    json!({
        "line_language":"English","tts":"system","speak_mode":"final_only",
        "speech_enabled":true,"attention_enabled":false,"quiet_hours":"",
        "max_spoken_chars":240,"max_queue_size":8,"speak_without_prefix":false,
        "command_editor":"","volume_percent":70,"final_chime_enabled":true,
        "chime_volume_percent":20,"maintenance":{"update_check_enabled":false,
        "update_check_interval_hours":48,"cleanup_enabled":true,"cleanup_interval_hours":168}
    })
}

#[test]
fn reviewed_setup_never_defaults_to_side_effects() {
    let mut request = draft();
    request["tts"] = "piper".into();
    for windows in [false, true] {
        let plan = make_plan(&request, windows).unwrap();
        for key in [
            "install_codex_hook",
            "start_runtime",
            "test_voice",
            "install_piper",
            "accept_piper_license",
            "install_kokoro",
            "accept_kokoro_license",
        ] {
            assert_eq!(plan[key], false, "{key}");
        }
        assert_eq!(plan["agent_target"], "codex");
        assert_eq!(plan["language"], "English");
        assert_eq!(plan["instruction_scope"], "global");
        assert_eq!(plan.get("maintenance").is_some(), windows);
        assert_eq!(plan.get("line_language"), None);
    }
    request["install_piper"] = true.into();
    assert!(make_plan(&request, true).is_err());
    request["accept_piper_license"] = true.into();
    assert!(make_plan(&request, true).is_ok());
    request["install_codex_hook"] = true.into();
    let mut expected = draft();
    expected["tts"] = "piper".into();
    assert_eq!(settings::preferences_only(&request), expected);
    request["tts"] = "kokoro".into();
    assert!(make_plan(&request, false).is_err());
}

#[test]
fn saving_a_single_edit_preserves_unrelated_concurrent_changes() {
    let before = draft();
    let mut new = before.clone();
    new["volume_percent"] = 33.into();
    new["maintenance"]["cleanup_enabled"] = false.into();
    let mut live = before.clone();
    live["maintenance"]["update_check_enabled"] = true.into();
    live["line_language"] = "Italian".into();
    let edit = changes(&json!({"before":before,"changes":new}), &live).unwrap();
    assert_eq!(
        patch(&edit).unwrap(),
        json!({"volume":0.33,"cleanup_enabled":false})
    );
    live["volume_percent"] = 15.into();
    assert!(changes(&json!({"before":before,"changes":new}), &live).is_err());
}

#[test]
fn reject_unreviewed_or_invalid_settings() {
    for bad in [
        json!({"install_piper":true}),
        json!({"start_runtime":true}),
        json!({"install_codex_hook":true}),
        json!({"volume_percent":101}),
        json!({"command_editor":"cmd /c x"}),
        json!({"maintenance":{"junk":false}}),
        json!({"quiet_hours":"26:00-04:00"}),
        json!({"max_queue_size":0}),
    ] {
        assert!(patch(&bad).is_err(), "{bad}");
    }
}

#[test]
fn mac_config_and_windows_inspect_share_controls() {
    let mut view = json!({"version":1, "config_exists":true,"current":{
        "tts":"system","line_language":"English","attention_enabled":false,"speak_mode":"final_only"
    }});
    normalize(
        &mut view,
        &json!({"volume":0.7,"speech_enabled":true,"final_chime_volume":0.2,
        "update_check_enabled":false,"update_check_interval_hours":48,
        "cleanup_enabled":true,"cleanup_interval_hours":168}),
    )
    .unwrap();
    assert_eq!(view["current"], draft());
    let off = json!({"quiet_hours":null});
    assert_eq!(make_plan(&off, true).unwrap()["quiet_hours"], "");
    assert_eq!(patch(&off).unwrap(), off);
    assert_eq!(
        patch(&json!({"quiet_hours":"","chime_volume_percent":0})).unwrap(),
        json!({"quiet_hours":null,"final_chime_volume":0.0})
    );
}

#[test]
fn voice_edits_check_prior_values_and_limit_options() {
    let inv = json!({"tts":"system","values":{"system_rate":0,"fallback_tts":null},
        "options":{"system_rate":[0,1],"fallback_tts":[null,"piper"]}});
    let req = voice_request(&json!({"system_rate":1}), &inv).unwrap();
    assert_eq!(req["changes"], json!({"system_rate":1}));
    assert_eq!(req["before"], inv["values"]);
    assert!(voice_request(&json!({"fallback_tts":"command"}), &inv).is_err());
    assert!(voice_request(&json!({"before":{},"changes":{"system_rate":1}}), &inv).is_err());
}

#[test]
fn update_exit_code_ten_is_only_success_for_an_available_release() {
    assert_eq!(
        parse_mac_update(
            "Current version: 1.0.0\nLatest version: 1.1.0\nUpdate available.\n",
            10
        )
        .unwrap(),
        json!({"latest":"1.1.0","available":true})
    );
    assert_eq!(
        parse_mac_update("Latest version: 1.1.0\n", 0).unwrap()["available"],
        false
    );
    assert!(parse_mac_update("Could not check for updates.", 1).is_err());
    assert!(parse_mac_update("bad output", 0).is_err());
}

#[test]
fn paths_in_setup_commands_are_quoted_as_one_argument() {
    assert_eq!(shell_quote("/a/b'c $x", false).unwrap(), "'/a/b'\\''c $x'");
    assert_eq!(shell_quote("D:\\a b's", true).unwrap(), "'D:\\a b''s'");
    assert!(shell_quote("D:\\a b’s", true).is_err());
}

#[test]
fn shared_catalog_reuses_only_matching_voice_data() {
    let mut cache = Catalog::default();
    let mut initial = json!({"catalog":"a","backend_options":[{"id":"system"}],
        "environment":{"system_tts_ready":true},"current":{"speech_enabled":false}});
    cache.refresh(&mut initial).unwrap();
    let mut next = json!({"catalog":"a","current":{"speech_enabled":true}});
    cache.refresh(&mut next).unwrap();
    assert_eq!(next["backend_options"], initial["backend_options"]);
    assert_eq!(next["environment"], initial["environment"]);
    assert_eq!(next["current"]["speech_enabled"], true);
    assert!(cache.refresh(&mut json!({"catalog":"b"})).is_err());
}

#[test]
fn invalid_actions_and_relative_runtime_paths_are_rejected_before_invocation() {
    let runtime = Runtime(PathBuf::new());
    for action in [
        Action::Recover("--other".into()),
        Action::File("../../file".into()),
        Action::Download("system".into()),
        Action::RemoveVoice("command".into()),
    ] {
        let error = runtime.execute(action).unwrap_err();
        assert!(!error.contains("start the speech runtime"));
    }
    let exe = std::env::current_exe().unwrap();
    let relative = ["--runtime".into(), "runtime.exe".into()];
    assert!(resolve(&exe, relative.into_iter()).is_err());
    let absolute = ["--runtime".into(), exe.clone().into_os_string()];
    assert_eq!(resolve(&exe, absolute.into_iter()).unwrap(), exe);
}

#[test]
fn update_and_cleanup_obey_scheduled_intervals() {
    assert!(!due(86_400, 86_399, 24));
    assert!(due(86_401, 1, 24));
    assert!(due(86_400, 0, 24));
    assert!(!due(86_400, 1, 168));
}
