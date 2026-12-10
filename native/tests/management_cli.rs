#![cfg(target_os = "macos")]
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Output, Stdio},
};
use tempfile::tempdir;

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
