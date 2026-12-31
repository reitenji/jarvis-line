#![cfg(unix)]

use std::fs;
use std::io::Write;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::PathBuf;
use std::process::{Command, Stdio};

// A concurrent fork can inherit the open writer of a freshly staged executable (ETXTBSY).
static BUNDLE: std::sync::Mutex<()> = std::sync::Mutex::new(());
struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let tmp = Command::new("mktemp").arg("-d").output().unwrap();
        assert!(tmp.status.success());
        let root = PathBuf::from(String::from_utf8(tmp.stdout).unwrap().trim_end());
        let bin = root.join("moved bundle/bin");
        fs::create_dir_all(&bin).unwrap();
        fs::create_dir(root.join(".codex")).unwrap();
        fs::copy(env!("CARGO_BIN_EXE_jarvis-line"), bin.join("plugin-entry")).unwrap();
        let downstream = bin.join("jarvis-line");
        fs::write(
            &downstream,
            br#"#!/bin/sh
printf '%s\n' "$@" > "$HOME/argv"
/bin/cat > "$HOME/input"
echo private
echo private >&2
exit 37
"#,
        )
        .unwrap();
        fs::set_permissions(downstream, fs::Permissions::from_mode(0o755)).unwrap();
        Self(root)
    }

    fn fire(&self, event: &str, codex_home: &str) -> Option<(String, Vec<u8>)> {
        let mut child = Command::new(self.0.join("moved bundle/bin/plugin-entry"))
            .args(["plugin-hook", event])
            .current_dir(&self.0)
            .env_clear()
            .env("HOME", &self.0)
            .env("CODEX_HOME", codex_home)
            .env("PATH", &self.0)
            .env("PYTHONPATH", "untrusted")
            .env("PYTHONHOME", "untrusted")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // A veto may close the pipe before we write the fixture.
        let _ = child.stdin.take().unwrap().write_all(b"private\0payload\n");
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success());
        assert!(output.stdout.is_empty() && output.stderr.is_empty());
        let argv = self.0.join("argv");
        if !argv.exists() {
            return None;
        }
        let recorded = fs::read_to_string(&argv).unwrap();
        fs::remove_file(argv).unwrap();
        let input = self.0.join("input");
        let payload = fs::read(&input).unwrap();
        fs::remove_file(input).unwrap();
        Some((recorded, payload))
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn only_the_permission_worker_receives_input() {
    let _bundle = BUNDLE.lock().unwrap();
    let f = Fixture::new();
    assert_eq!(
        f.fire("SessionStart", ""),
        Some(("session-start\n".into(), vec![]))
    );
    symlink(f.0.join(".codex"), f.0.join("alias")).unwrap();
    assert_eq!(
        f.fire("PermissionRequest", "alias"),
        Some((
            "permission-request\n".into(),
            b"private\0payload\n".to_vec()
        ))
    );
    assert_eq!(f.fire("SessionStart", "."), None);
    let bin = f.0.join("moved bundle/bin");
    fs::rename(bin.join("jarvis-line"), f.0.join("jarvis-line")).unwrap();
    symlink(f.0.join("jarvis-line"), bin.join("python3.11")).unwrap();
    assert_eq!(f.fire("PermissionRequest", ""), None);
}

#[test]
fn defers_registered_or_uncertain_events_without_editing_configuration() {
    let _bundle = BUNDLE.lock().unwrap();
    let f = Fixture::new();
    let config = f.0.join(".codex/hooks.json");
    let legacy = r#"{"hooks":{"SessionStart":[{"hooks":[{"command":"python '/old path/jarvis_line_watcher.py'"}]}]}}"#;
    fs::write(&config, legacy).unwrap();
    assert_eq!(f.fire("SessionStart", ""), None);
    assert!(f.fire("PermissionRequest", "").is_some());
    assert_eq!(fs::read_to_string(&config).unwrap(), legacy);
    let inline = f.0.join(".codex/config.toml");
    let policy = "[[hooks.PermissionRequest]]\n[[hooks.PermissionRequest.hooks]]\ncommand = \"'/old path/python' -m jarvis_line.codex_hook\"\n";
    fs::write(&inline, policy).unwrap();
    assert_eq!(f.fire("PermissionRequest", ""), None);
    assert_eq!(fs::read_to_string(&inline).unwrap(), policy);
    let new = "[[hooks.PermissionRequest]]\n[[hooks.PermissionRequest.hooks]]\ncommand = \"'/app with spaces/jarvis-line' permission-request\"\n";
    fs::write(&inline, new).unwrap();
    assert_eq!(f.fire("PermissionRequest", ""), None);
    for bad in [
        "{",
        r#"{"hooks":{"SessionStart":[{}]}}"#,
        r#"{"hooks":{"SessionStart":[{"hooks":[{"command":"echo 'oops"}]}]}}"#,
    ] {
        fs::write(&config, bad).unwrap();
        assert_eq!(f.fire("SessionStart", ""), None);
    }
    fs::write(&config, format!("{{}}{}", " ".repeat(1024 * 1024 - 2))).unwrap();
    assert!(f.fire("SessionStart", "").is_some());
    fs::OpenOptions::new()
        .append(true)
        .open(&config)
        .unwrap()
        .write_all(b" ")
        .unwrap();
    assert_eq!(f.fire("SessionStart", ""), None);
    fs::remove_file(&config).unwrap();
    fs::create_dir(config).unwrap();
    assert_eq!(f.fire("SessionStart", ""), None);
}

#[test]
fn plugin_only_relays_opted_in_session_instructions_when_unclaimed() {
    let _bundle = BUNDLE.lock().unwrap();
    let f = Fixture::new();
    let runtime = f.0.join("moved bundle");
    let cli = runtime.join("bin/jarvis-line");
    fs::copy(env!("CARGO_BIN_EXE_jarvis-line"), &cli).unwrap();
    fs::write(runtime.join(".jarvis-line-native-plugin-hook"), "").unwrap();
    let hooks = f.0.join(".codex/hooks");
    fs::create_dir_all(&hooks).unwrap();
    let fire = || {
        let out = Command::new("/bin/sh")
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../plugins/jarvis-line/hooks/dispatch.sh"
            ))
            .arg("SessionStart")
            .env_clear()
            .env("HOME", &f.0)
            .env("JARVIS_LINE_PLUGIN_CLI", &cli)
            .current_dir(&f.0)
            .output()
            .unwrap();
        assert!(out.status.success() && out.stderr.is_empty());
        out.stdout
    };
    let settings = hooks.join("jarvis_line_config.json");
    fs::write(&settings, "{}").unwrap();
    assert!(fire().is_empty());
    fs::write(
        &settings,
        r#"{"integration_codex_instruction_mode":"automatic","line_language":"Turkish"}"#,
    )
    .unwrap();
    let response: serde_json::Value = serde_json::from_slice(&fire()).unwrap();
    assert_eq!(
        response["hookSpecificOutput"]["hookEventName"],
        "SessionStart"
    );
    assert!(response["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap()
        .contains("Turkish"));
    fs::write(
        f.0.join(".codex/hooks.json"),
        r#"{"hooks":{"SessionStart":[{"hooks":[{"command":"jarvis-line session-start"}]}]}}"#,
    )
    .unwrap();
    assert!(fire().is_empty());
}
