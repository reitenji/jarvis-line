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
fn legacy_settings_remain_read_only_until_reviewed_migration() {
    let h = Home::new();
    let h = &h.0;
    let hooks = h.join(".codex/hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    let prev = hooks.join("kokoro_tts_config.json");
    let raw = br#"{"custom":"kept","speech_enabled":false}"#;
    std::fs::write(&prev, raw).unwrap();
    assert_eq!(storage::read(h, true).unwrap().0["tts"], "kokoro");
    assert!(storage::save(h, &json!({"speed":1.25}), None, false).is_err());
    assert_eq!(std::fs::read(&prev).unwrap(), raw);
    assert!(!prev.is_symlink());
    assert!(!storage::support(h).join("config.json").exists());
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
    assert!(storage::read(h, false).is_err());
    assert!(p.exists());
}
#[test]
fn config_fails_closed_and_preserves_neighboring_user_files() {
    let h = Home::new();
    let h = &h.0;
    storage::save(h, &json!({"answer":7}), None, false).unwrap();
    let support = storage::support(h);
    let user = support.join("my-notes");
    std::fs::write(&user, b"personal").unwrap();
    std::fs::rename(support.join("config.json"), support.join("saved")).unwrap();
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

#[test]
fn failed_commit_rolls_back_bytes_and_inodes_but_never_clobbers_a_later_writer() {
    use super::{fs::Dir, transaction::Changes};
    use std::os::unix::fs::MetadataExt;
    for concurrent in [false, true] {
        let h = Home::new();
        let dir = Dir::home(&h.0).unwrap();
        let first = h.0.join("config.json");
        std::fs::write(&first, b"original").unwrap();
        let inode = first.metadata().unwrap().ino();
        let mut changes = Changes::default();
        changes
            .write(&dir, "config.json.setup.bak", None, b"original")
            .unwrap();
        changes
            .write(
                &dir,
                "config.json",
                storage::file_id(&dir, "config.json").unwrap(),
                b"new",
            )
            .unwrap();
        changes.write(&dir, "hooks.json", None, b"pending").unwrap();
        let result = changes.commit_with(|| {
            assert_eq!(std::fs::read(&first).unwrap(), b"new");
            if concurrent {
                std::fs::write(&first, b"later").unwrap();
            }
            Err("injected late failure".to_string())
        });
        assert!(result.is_err());
        assert!(!h.0.join("hooks.json").exists());
        if concurrent {
            assert_eq!(std::fs::read(&first).unwrap(), b"later");
            assert_eq!(
                std::fs::read(h.0.join("config.json.setup.bak")).unwrap(),
                b"original"
            );
            assert!(std::fs::read_dir(&h.0).unwrap().flatten().any(|e| e
                .metadata()
                .unwrap()
                .ino()
                == inode
                && std::fs::read(e.path()).unwrap() == b"original"));
        } else {
            assert_eq!(first.metadata().unwrap().ino(), inode);
            assert_eq!(std::fs::read(&first).unwrap(), b"original");
            assert_eq!(std::fs::read_dir(&h.0).unwrap().count(), 1);
        }
    }
}

#[test]
fn rollback_cannot_restore_a_redirect_substituted_for_the_original() {
    use super::{fs::Dir, transaction::Changes};
    use std::{fs, os::unix::fs::symlink};
    let h = Home::new();
    let d = Dir::home(&h.0).unwrap();
    let config = h.0.join("config.json");
    fs::write(&config, b"original").unwrap();
    let mut changes = Changes::default();
    changes
        .write(
            &d,
            "config.json",
            storage::file_id(&d, "config.json").unwrap(),
            b"pending",
        )
        .unwrap();
    let moved = h.0.join("moved");
    let other = h.0.join("other");
    let result = changes.commit_with(|| {
        let tmp = fs::read_dir(&h.0)
            .unwrap()
            .flatten()
            .find(|f| f.path() != config)
            .unwrap()
            .path();
        fs::rename(&tmp, &moved).unwrap();
        fs::write(&other, b"unrelated").unwrap();
        symlink(&other, &tmp).unwrap();
        Err("late failure".to_string())
    });
    assert!(result.unwrap_err().contains("Could not restore"));
    assert!(!config.is_symlink());
    assert_eq!(fs::read(&moved).unwrap(), b"original");
    assert_eq!(fs::read(&other).unwrap(), b"unrelated");
}

#[test]
fn stale_snapshot_rejects_swapped_equal_bytes_and_new_destinations() {
    use super::{fs::Dir, transaction::Changes};
    for exists in [false, true] {
        let h = Home::new();
        let dir = Dir::home(&h.0).unwrap();
        let path = h.0.join("hooks.json");
        if exists {
            std::fs::write(&path, b"prior").unwrap();
        }
        let mut changes = Changes::default();
        changes.write(&dir, "config.json", None, b"staged").unwrap();
        changes
            .write(
                &dir,
                "hooks.json",
                storage::file_id(&dir, "hooks.json").unwrap(),
                b"next",
            )
            .unwrap();
        if exists {
            std::fs::rename(&path, h.0.join("old")).unwrap();
        }
        std::fs::write(&path, b"prior").unwrap();
        assert!(changes.commit().is_err());
        assert!(!h.0.join("config.json").exists());
        assert_eq!(std::fs::read(&path).unwrap(), b"prior");
    }
}

#[test]
fn alias_replacement_before_or_during_commit_preserves_original_and_later_edit() {
    use super::transaction::Changes;
    use std::{
        fs,
        os::unix::fs::{symlink, MetadataExt},
    };
    for scenario in ["before", "during", "same_target", "second"] {
        let tmp = Home::new();
        let h = &tmp.0;
        storage::save(h, &json!({"volume":0.25}), None, false).unwrap();
        let d = storage::support(h);
        let hooks = h.join(".codex/hooks");
        fs::create_dir_all(&hooks).unwrap();
        let link = hooks.join("jarvis_line_config.json");
        symlink(d.join("config.json"), &link).unwrap();
        let state = || {
            ["config.json", storage::MARKER].map(|name| {
                let p = d.join(name);
                (p.metadata().unwrap().ino(), fs::read(p).unwrap())
            })
        };
        let before = state();
        let mut changes = Changes::default();
        storage::stage(&mut changes, h, &json!({"volume":0.5}), None, false).unwrap();
        let replace = || {
            if scenario == "second" {
                symlink(h.join("other"), hooks.join("kokoro_tts_config.json")).unwrap();
                return;
            }
            fs::rename(&link, h.join("earlier")).unwrap();
            symlink(
                if scenario == "same_target" {
                    d.join("config.json")
                } else {
                    h.join("other")
                },
                &link,
            )
            .unwrap();
        };
        if scenario == "before" {
            replace();
        }
        assert!(
            changes
                .commit_with(|| {
                    if scenario != "before" {
                        replace();
                    }
                    Ok(())
                })
                .is_err(),
            "{scenario}"
        );
        assert_eq!(before, state());
        if scenario == "second" {
            assert_eq!(
                fs::read_link(hooks.join("kokoro_tts_config.json")).unwrap(),
                h.join("other")
            );
        } else if scenario != "same_target" {
            assert_eq!(fs::read_link(&link).unwrap(), h.join("other"));
        }
    }
}

#[test]
fn a_replaced_parent_cannot_receive_or_hide_a_pending_save() {
    use super::{fs::Dir, transaction::Changes};
    let h = Home::new();
    let folder = h.0.join("settings");
    std::fs::create_dir(&folder).unwrap();
    let d = Dir::home(&folder).unwrap();
    let mut changes = Changes::default();
    changes.write(&d, "config.json", None, b"staged").unwrap();
    std::fs::rename(&folder, h.0.join("original")).unwrap();
    std::fs::create_dir(&folder).unwrap();
    assert!(changes.commit().is_err());
    assert!(!folder.join("config.json").exists());
    assert_eq!(std::fs::read_dir(h.0.join("original")).unwrap().count(), 0);
}

#[test]
fn checking_a_custom_library_preserves_its_receipt() {
    let h = Home::new();
    let h = &h.0;
    let root = storage::support(h);
    storage::save(
        h,
        &json!({"voice_library":{"link":{"engine":"piper","model":h.join("local.onnx")}}}),
        None,
        false,
    )
    .unwrap();
    let docs = ["config.json", ".app-owned-settings.json"];
    let read = || docs.map(|p| std::fs::read(root.join(p)).unwrap());
    let original = read();
    assert_eq!(
        storage::read(h, false).unwrap().0["voice_library"]["link"]["engine"],
        "piper"
    );
    assert_eq!(original, read());
}
