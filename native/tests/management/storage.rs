use super::{hooks, storage};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;
struct Home(PathBuf);
impl Home {
    fn new() -> Self {
        let out = Command::new("/usr/bin/mktemp").arg("-d").output().unwrap();
        assert!(out.status.success());
        Self(String::from_utf8(out.stdout).unwrap().trim().into())
    }
}
impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
#[test]
fn moves_legacy_settings_with_private_byte_backup_and_never_claims_them() {
    let h = Home::new();
    let h = &h.0;
    let hooks = h.join(".codex/hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    let prev = hooks.join("kokoro_tts_config.json");
    let raw = br#"{"custom":"kept","speech_enabled":false}"#;
    std::fs::write(&prev, raw).unwrap();
    assert_eq!(storage::read(h, true).unwrap().0["tts"], "kokoro");
    storage::save(h, &json!({"speed":1.25}), None, false).unwrap();
    assert_eq!(
        std::fs::read(prev.with_extension("json.migrated.bak")).unwrap(),
        raw
    );
    assert_eq!(
        std::fs::read_link(&prev).unwrap(),
        storage::support(h).join("config.json")
    );
    assert_eq!(
        storage::read(h, true).unwrap().0,
        json!({"custom":"kept","speech_enabled":false,"speed":1.25})
    );
    assert!(storage::cleanup(h, false).unwrap().is_empty());
    assert!(prev.is_file());
}
#[test]
fn exported_marker_is_python_compatible_and_user_changes_are_not_removed() {
    let h = Home::new();
    let h = &h.0;
    storage::prepare(h).unwrap();
    assert!(!storage::support(h).join("config.json").exists());
    storage::save(h, &json!({"user_option":"retain"}), None, false).unwrap();
    let p = storage::support(h).join("config.json");
    let mark = storage::support(h).join(".app-owned-settings.json");
    let m: Value = serde_json::from_slice(&std::fs::read(mark).unwrap()).unwrap();
    let id = m["files"]["config.json"].as_str().unwrap();
    let digest = Command::new("/usr/bin/shasum")
        .args(["-a", "256"])
        .arg(&p)
        .output()
        .unwrap();
    assert!(id.ends_with(
        String::from_utf8(digest.stdout)
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap()
    ));
    assert_eq!(storage::read(h, false).unwrap().0["tts"], "system");
    std::fs::write(&p, b"{}").unwrap();
    assert!(storage::cleanup(h, false).unwrap().is_empty());
    assert!(p.exists());
}
#[test]
fn config_fails_closed_and_clean_uninstall_preserves_user_files() {
    let h = Home::new();
    let h = &h.0;
    storage::save(h, &json!({"answer":7}), None, false).unwrap();
    let support = storage::support(h);
    let user = support.join("my-notes");
    std::fs::write(&user, b"personal").unwrap();
    assert_eq!(storage::cleanup(h, false).unwrap(), vec!["config.json"]);
    assert_eq!(std::fs::read(&user).unwrap(), b"personal");
    std::os::unix::fs::symlink(&user, support.join("config.json")).unwrap();
    assert!(storage::save(h, &json!({}), None, false).is_err());
    assert_eq!(std::fs::read(&user).unwrap(), b"personal");
}
#[test]
fn uninstall_disconnects_only_exact_owned_hooks() {
    let h = Home::new();
    let h = &h.0;
    let bin = Path::new("/Moved App.app/Contents/Resources/runtime/bin");
    let d = h.join(".codex");
    std::fs::create_dir(&d).unwrap();
    let path = d.join("hooks.json");
    let ours = format!("{} session-start", hooks::cli(bin));
    let legacy = format!(
        "{} -I -B -m jarvis_line.codex_hook",
        hooks::quote(&bin.join("python3").to_string_lossy())
    );
    let annotated = json!({"command":ours,"owner":"user"});
    let other = json!({"command":"/foreign/runtime/bin/jarvis-line session-start"});
    let v = json!({"owner":"personal","hooks":{"SessionStart":[{"hooks":[{"command":ours},annotated,other]},{"matcher":"custom","hooks":[{"command":ours}]}],"PermissionRequest":[{"metadata":4,"hooks":[{"command":legacy}]}]}});
    std::fs::write(&path, v.to_string()).unwrap();
    assert!(hooks::installed(h, bin).unwrap());
    assert_eq!(hooks::edit(h, bin, false).unwrap(), 2);
    let after: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(after["owner"], "personal");
    assert_eq!(
        after["hooks"]["SessionStart"][0]["hooks"],
        json!([annotated, other])
    );
    assert_eq!(
        after["hooks"]["SessionStart"][1],
        v["hooks"]["SessionStart"][1]
    );
    assert_eq!(
        after["hooks"]["PermissionRequest"],
        json!([{"metadata":4,"hooks":[]}])
    );
    assert_eq!(hooks::edit(h, bin, false).unwrap(), 0);
}
