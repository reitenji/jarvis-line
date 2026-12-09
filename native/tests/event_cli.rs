use serde_json::{json, Value};
use std::{
    io::Write,
    process::{Command, Output, Stdio},
};

fn check(input: &[u8]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_jarvis-line"))
        .args(["check-event", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn check_event_returns_only_a_bounded_private_receipt() {
    let event = json!({"version":1,"source":" Private Adapter ","session_id":" private-session ",
        "phase":"Attention","attention_type":"Input-Required","line":"private spoken text","text":"private body"});
    let mut raw = serde_json::to_vec(&event).unwrap();
    raw.resize(65536, b' ');
    let out = check(&raw);
    assert!(out.status.success() && out.stderr.is_empty(), "{out:?}");
    assert_eq!(
        serde_json::from_slice::<Value>(&out.stdout).unwrap(),
        json!({"ok":true,"version":1,"phase":"attention","attention_type":"input_required"})
    );
    raw.push(b' ');
    let mut bad = vec![
        raw,
        vec![0xff],
        b"[]".to_vec(),
        vec![b'{'; 2000],
        [event.to_string().as_bytes(), b"private"].concat(),
    ];
    let mut missing = event.clone();
    missing.as_object_mut().unwrap().remove("version");
    bad.push(serde_json::to_vec(&missing).unwrap());
    for (key, v) in [
        ("line", json!(["private"])),
        ("text", false.into()),
        ("version", true.into()),
        ("version", "private".into()),
        ("phase", "private".into()),
        ("session_id", json!([])),
    ] {
        let mut input = event.clone();
        input[key] = v;
        bad.push(serde_json::to_vec(&input).unwrap());
    }
    for input in bad {
        let out = check(&input);
        assert_eq!(out.status.code(), Some(2), "{out:?}");
        assert!(out.stdout.is_empty());
        assert!(!String::from_utf8_lossy(&out.stderr)
            .to_lowercase()
            .contains("private"));
        assert_eq!(
            serde_json::from_slice::<Value>(&out.stderr).unwrap()["ok"],
            false
        );
    }
}
