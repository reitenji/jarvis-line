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
        .env("HOME", home)
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_DATA_HOME")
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
