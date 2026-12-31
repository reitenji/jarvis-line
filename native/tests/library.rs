#![cfg(unix)]
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
fn call(home: &Path, request: Value, ok: bool) -> Value {
    let mut proc = Command::new(env!("CARGO_BIN_EXE_jarvis-line"))
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", home)
        .args(["voice", "library", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    proc.stdin
        .take()
        .unwrap()
        .write_all(request.to_string().as_bytes())
        .unwrap();
    let out = proc.wait_with_output().unwrap();
    assert_eq!(
        out.status.success(),
        ok,
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    if ok {
        serde_json::from_slice(&out.stdout).unwrap()
    } else {
        Value::Null
    }
}
#[test]
fn catalog_is_read_only_and_never_accepts_an_incomplete_local_voice() {
    let temp = tempfile::tempdir().unwrap();
    let h = temp.path();
    let inventory = call(h, json!({"op":"list"}), true);
    assert_eq!(inventory["items"].as_array().unwrap().len(), 2);
    assert_eq!(inventory["bytes"], 0);
    assert_eq!(fs::read_dir(h).unwrap().count(), 0);
    let file = h.join("custom.onnx");
    fs::write(&file, b"example").unwrap();
    call(
        h,
        json!({"op":"import","engine":"piper","model":file}),
        false,
    );
    call(h, json!({"op":"activate","id":"missing"}), false);
    call(h, json!({"op":"forget","id":"piper"}), false);
    assert_eq!(fs::read(&file).unwrap(), b"example");
    assert_eq!(fs::read_dir(h).unwrap().count(), 1);
}

#[test]
fn linked_piper_protection_follows_primary_fallback_and_assistant() {
    let temp = tempfile::tempdir().unwrap();
    let h = temp.path();
    let model = h.join("voice.onnx");
    let bank = model.with_extension("onnx.json");
    fs::write(&model, b"not loaded while browsing").unwrap();
    fs::write(
        &bank,
        br#"{"num_speakers":1,"phoneme_type":"espeak","espeak":{"voice":"tr"}}"#,
    )
    .unwrap();
    let config = h.join(".codex/hooks/jarvis_line_config.json");
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    for (field, value) in [
        ("tts", json!("piper")),
        ("fallback_tts", json!("piper")),
        ("codex_piper_model", json!(model)),
        ("claude_piper_model", json!(model)),
        (
            "speech_profiles",
            json!([{"agent":"claude","language":"Turkish","voice":{"tts":"piper","piper_model_path":model,"piper_length_scale":1.25,"piper_managed":false}}]),
        ),
    ] {
        let mut cfg = json!({"tts":"system","piper_model_path":model,"piper_length_scale":1.25});
        cfg[field] = value;
        fs::write(&config, cfg.to_string()).unwrap();
        let inventory = call(h, json!({"op":"list"}), true);
        let row = inventory["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["managed"] == false)
            .unwrap();
        assert_eq!(row["language"], "Turkish");
        assert_eq!(row["profile"], json!({"piper_length_scale":1.25}));
        assert_eq!(row["removable"], false);
        call(h, json!({"op":"forget","id":row["id"]}), false);
        assert_eq!(fs::read_to_string(&config).unwrap(), cfg.to_string());
    }
}

#[test]
fn missing_link_cannot_fall_back_to_another_speaker() {
    use sha2::{Digest, Sha256};
    let temp = tempfile::tempdir().unwrap();
    let h = temp.path();
    let model = h.join("gone.onnx");
    let pair = json!([model, model.with_extension("onnx.json")]);
    let id = hex::encode(Sha256::digest(pair.to_string()))[..24].to_owned();
    let sink = h.join("fallback-ran");
    let config = h.join(".codex/hooks/jarvis_line_config.json");
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    let mut cfg = json!({"tts":"command","command":["/usr/bin/touch",sink],"fallback_tts":"command",
        "speech_enabled":true,"final_chime_enabled":false,"line_language":"English",
        "voice_library":{(id):{"engine":"piper","origin":"linked","model":model}},
        "speech_profiles":[{"agent":"codex","language":"English","voice":{
            "tts":"piper","piper_model_path":model,"piper_length_scale":1.25,"piper_managed":false}}]});
    let check = |cfg: &Value, agent: &str| {
        fs::write(&config, cfg.to_string()).unwrap();
        Command::new(env!("CARGO_BIN_EXE_jarvis-line"))
            .env_clear()
            .env("HOME", h)
            .env("TMPDIR", h)
            .args(["tts", "test", "--assistant", agent])
            .output()
            .unwrap()
    };
    let result = check(&cfg, "codex");
    assert!(!sink.exists(), "Tried to speak using a substitute");
    assert!(
        !result.status.success()
            && String::from_utf8_lossy(&result.stderr).contains("model_unavailable"),
        "{result:?}"
    );
    cfg["fallback_tts"] = Value::Null;
    let control = check(&cfg, "claude");
    assert!(control.status.success() && sink.exists(), "{control:?}");
}

#[test]
fn saved_preview_uses_its_own_level_and_never_overrides_global_speech_off() {
    let dir = tempfile::tempdir().unwrap();
    let h = dir.path();
    let hooks = h.join(".codex/hooks");
    fs::create_dir_all(&hooks).unwrap();
    let sink = h.join("silent-output");
    let mut cfg = json!({"volume":0,"integration_codex_volume_percent":65,"tts":"command",
        "command":["/bin/sh","-c","echo preview >> \"$1\"","sink",sink,"{text}"],"warm_tts":false,
        "speech_enabled":true,"speak_mode":"final_only","fallback_tts":null,"final_chime_enabled":false});
    let save =
        |cfg: &Value| fs::write(hooks.join("jarvis_line_config.json"), cfg.to_string()).unwrap();
    save(&cfg);
    call(
        h,
        json!({"op":"preview_saved","sample_text":"Muted manual."}),
        false,
    );
    assert!(!sink.exists());
    let input = json!({"op":"preview_saved","assistant":"codex","sample_text":"Private test.","reviewed_output":""});
    call(h, input.clone(), true);
    cfg["speech_enabled"] = false.into();
    save(&cfg);
    call(h, input, false);
    assert_eq!(fs::read_to_string(sink).unwrap(), "preview\n");
}

#[test]
fn saved_assistant_preview_rechecks_the_inherited_command_without_disclosing_it() {
    let dir = tempfile::tempdir().unwrap();
    let h = dir.path();
    let hooks = h.join(".codex/hooks");
    fs::create_dir_all(&hooks).unwrap();
    let sink = h.join("silent-output");
    let mut cfg = json!({"tts":"command","command":["/bin/sh","-c","echo \"$2\" >> \"$1\"","sink",sink,"{text}"],
       "line_language":"English","volume":0.34,"warm_tts":false,"speech_enabled":true,
       "speak_mode":"final_only","fallback_tts":null,"final_chime_enabled":false});
    let review = jarvis_line_native::speech_profiles::reviewed_assistant(
        &json!({"tts":"command","command_editor":cfg["command"].to_string()}),
        "English",
        Some(34),
        "off",
    );
    let input = json!({"op":"preview_saved","assistant":"codex","sample_text":"Reviewed sample.",
        "reviewed_output":"","reviewed_assistant":review});
    let manual = json!({"op":"preview_saved","sample_text":"Manual sample.","reviewed_output":"",
        "reviewed_default":{"voice":jarvis_line_native::speech_profiles::default_preview_id(&cfg),
            "tts":"command","language":"English","volume_percent":34}});
    for req in [&input, &manual] {
        assert!(!req.to_string().contains("/bin/sh"));
    }
    let save = |c: &Value| fs::write(hooks.join("jarvis_line_config.json"), c.to_string()).unwrap();
    let mut changed = cfg.clone();
    changed["command"][3] = "other-sink".into();
    save(&changed);
    call(h, input.clone(), false);
    call(h, manual.clone(), false);
    cfg["volume"] = 0.9.into();
    save(&cfg);
    call(h, input.clone(), false);
    call(h, manual.clone(), false);
    assert!(!sink.exists());
    cfg["volume"] = 0.34.into();
    cfg["integration_claude_volume_percent"] = 85.into();
    save(&cfg);
    call(h, input, true);
    call(h, manual, true);
    assert_eq!(
        fs::read_to_string(sink).unwrap(),
        "Reviewed sample.\nManual sample.\n"
    );
}

#[test]
fn saved_previews_bind_the_file_player_but_ignore_an_unused_direct_player() {
    use jarvis_line_native::speech_profiles::{default_preview_id, reviewed_assistant};
    let dir = tempfile::tempdir().unwrap();
    let h = dir.path();
    let hooks = h.join(".codex/hooks");
    fs::create_dir_all(&hooks).unwrap();
    let sink = h.join("silent-counter");
    let player = |id: &str| {
        json!([
            "/bin/sh",
            "-c",
            "test -s \"$1\" && echo \"$2\" >> \"$3\"",
            "player",
            "{output}",
            id,
            sink
        ])
    };
    let mut cfg = json!({
        "tts":"command","command_mode":"file","player":player("A"),
        "command":["/bin/sh","-c","echo producer >> \"$2\"; if test -n \"$1\"; then printf x > \"$1\"; fi","producer","{output}",sink,"{text}"],
        "line_language":"English","volume":0.34,"warm_tts":false,"speech_enabled":true,
        "speak_mode":"final_only","fallback_tts":null,"final_chime_enabled":false
    });
    let requests = |cfg: &Value| {
        let current = json!({"tts":"command","command_editor":cfg["command"].to_string(),
            "preview_voice":default_preview_id(cfg)});
        let assistant = reviewed_assistant(&current, "English", Some(34), "off");
        assert_eq!(
            assistant,
            reviewed_assistant(cfg, "English", Some(34), "off")
        );
        let manual = json!({"voice":current["preview_voice"],"tts":"command","language":"English","volume_percent":34});
        [
            json!({"op":"preview_saved","sample_text":"Synthetic.","reviewed_output":"","reviewed_default":manual}),
            json!({"op":"preview_saved","assistant":"codex","sample_text":"Synthetic.","reviewed_output":"","reviewed_assistant":assistant}),
        ]
    };
    let save =
        |cfg: &Value| fs::write(hooks.join("jarvis_line_config.json"), cfg.to_string()).unwrap();
    let old = requests(&cfg);
    cfg["player"] = player("B");
    save(&cfg);
    for req in old {
        assert!(!req.to_string().contains("/bin/sh"));
        call(h, req, false);
    }
    assert!(!sink.exists());
    let reviewed = requests(&cfg);
    cfg["integration_claude_volume_percent"] = 52.into();
    save(&cfg);
    for req in reviewed.clone() {
        call(h, req, true);
    }
    assert_eq!(
        fs::read_to_string(&sink).unwrap(),
        "producer\nB\nproducer\nB\n"
    );
    cfg["command_mode"] = "play".into();
    save(&cfg);
    for req in reviewed {
        call(h, req, false);
    }
    let direct = requests(&cfg);
    cfg["player"] = player("A");
    save(&cfg);
    for req in direct {
        call(h, req, true);
    }
    assert_eq!(
        fs::read_to_string(sink).unwrap(),
        "producer\nB\nproducer\nB\nproducer\nproducer\n"
    );
}
