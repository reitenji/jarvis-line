use super::{fs, json, run, tempdir, value, Path, Value};
use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
use std::path::PathBuf;

const MARKER: &str = ".app-owned-settings.json";

fn saved(h: &Path) -> PathBuf {
    assert!(run(
        h,
        &["config", "patch"],
        br#"{"volume":0.25,"line_language":"Turkish"}"#
    )
    .status
    .success());
    h.join("Library/Application Support/Jarvis Line")
}
pub(super) fn changed_device(dir: &Path) -> Vec<u8> {
    let marker = dir.join(MARKER);
    let mut m: Value = serde_json::from_slice(&fs::read(&marker).unwrap()).unwrap();
    let old = dir.metadata().unwrap().dev() + 1;
    let rebase = |id: &mut Value| {
        *id = format!("{old}:{}", id.as_str().unwrap().split_once(':').unwrap().1).into()
    };
    rebase(&mut m["directory"]);
    for id in m["files"].as_object_mut().unwrap().values_mut() {
        rebase(id)
    }
    let raw = serde_json::to_vec(&m).unwrap();
    fs::write(&marker, &raw).unwrap();
    raw
}
fn check(h: &Path) -> std::process::Output {
    run(h, &["config", "recover-ownership", "--check"], b"")
}
fn apply(h: &Path, token: &str) -> std::process::Output {
    run(h, &["config", "recover-ownership", "--apply", token], b"")
}

#[test]
fn device_change_requires_explicit_proof_then_save_survives_reopen() {
    let tmp = tempdir().unwrap();
    let h = tmp.path();
    let d = saved(h);
    let raw = changed_device(&d);
    let config = d.join("config.json");
    let contents = fs::read(&config).unwrap();
    fs::write(d.join("profiles.json"), b"{}").unwrap();
    let patch = || run(h, &["config", "patch"], br#"{"volume":0.45}"#);
    assert!(!patch().status.success());
    let result = value(check(h), 0);
    let proof = result["proof"].as_str().unwrap();
    assert!(!apply(h, "wrong").status.success());
    assert_eq!(fs::read(d.join(MARKER)).unwrap(), raw);
    assert_eq!(fs::read_dir(&d).unwrap().count(), 3);
    let applied = value(apply(h, proof), 0);
    let backup = d.join(applied["backup"].as_str().unwrap());
    assert_eq!(fs::read(&backup).unwrap(), raw);
    assert_eq!(backup.metadata().unwrap().mode() & 0o077, 0);
    assert_eq!(fs::read(&config).unwrap(), contents);
    assert!(!apply(h, proof).status.success());
    assert!(patch().status.success());
    let reopened = value(run(h, &["config", "get"], b""), 0);
    assert_eq!(reopened["volume"], 0.45);
    assert_eq!(reopened["line_language"], "Turkish");
    let after: Value = serde_json::from_slice(&fs::read(d.join(MARKER)).unwrap()).unwrap();
    assert_eq!(after["files"].as_object().unwrap().len(), 1);
    assert!(after["files"]["config.json"].is_string());
}

#[test]
fn unsafe_or_ambiguous_proof_never_extends_ownership() {
    for case in [
        "corrupt",
        "wrong_dir",
        "unknown",
        "missing",
        "inconsistent",
        "bad_hash",
        "same_bytes",
        "symlink",
        "linked",
        "redirect",
        "permissions",
        "marker_link",
        "changed",
        "directory_link",
        "duplicate",
    ] {
        let tmp = tempdir().unwrap();
        let h = tmp.path();
        let d = saved(h);
        let raw = changed_device(&d);
        let marker = d.join(MARKER);
        let config = d.join("config.json");
        let other = h.join("other");
        let mut m: Value = serde_json::from_slice(&raw).unwrap();
        match case {
            "corrupt" => fs::write(&marker, b"{").unwrap(),
            "duplicate" => fs::write(
                &marker,
                format!(
                    r#"{{"created":false,{}"#,
                    &String::from_utf8(raw).unwrap()[1..]
                ),
            )
            .unwrap(),
            "same_bytes" => {
                fs::rename(&config, &other).unwrap();
                fs::copy(&other, &config).unwrap();
            }
            "symlink" | "marker_link" | "directory_link" => {
                let path = match case {
                    "symlink" => &config,
                    "marker_link" => &marker,
                    _ => &d,
                };
                fs::rename(path, &other).unwrap();
                symlink(&other, path).unwrap();
            }
            "redirect" => {
                fs::create_dir_all(h.join(".codex/hooks")).unwrap();
                symlink(&config, h.join(".codex/hooks/jarvis_line_config.json")).unwrap();
            }
            "linked" => fs::hard_link(&config, &other).unwrap(),
            "permissions" => {
                fs::set_permissions(&config, fs::Permissions::from_mode(0o666)).unwrap()
            }
            "changed" => fs::write(&config, b"{}").unwrap(),
            _ => {
                match case {
                    "wrong_dir" => m["directory"] = "123:99:directory".into(),
                    "unknown" => m["files"]["../other"] = "invalid".into(),
                    "missing" => m["files"] = json!({}),
                    "inconsistent" => {
                        m["files"]["config.json"] = format!(
                            "{}:{}",
                            d.metadata().unwrap().dev(),
                            m["files"]["config.json"]
                                .as_str()
                                .unwrap()
                                .split_once(':')
                                .unwrap()
                                .1
                        )
                        .into()
                    }
                    "bad_hash" => m["files"]["config.json"] = "1:1:invalid".into(),
                    _ => unreachable!(),
                }
                fs::write(&marker, serde_json::to_vec(&m).unwrap()).unwrap();
            }
        }
        let before = (fs::read(&marker).unwrap(), fs::read(&config).unwrap());
        assert!(!check(h).status.success(), "{case}");
        assert!(!apply(h, "stale").status.success(), "{case}");
        assert_eq!(
            (fs::read(&marker).unwrap(), fs::read(&config).unwrap()),
            before,
            "{case}"
        );
    }
}

#[test]
fn alias_cannot_claim_an_unowned_or_replaced_config() {
    for scenario in [
        "unowned", "edited", "replaced", "missing", "second", "redirect", "linked",
    ] {
        let tmp = tempdir().unwrap();
        let h = tmp.path();
        let d = saved(h);
        let marker = d.join(MARKER);
        let cfg = d.join("config.json");
        let hooks = h.join(".codex/hooks");
        fs::create_dir_all(&hooks).unwrap();
        let link = hooks.join("jarvis_line_config.json");
        symlink(
            if scenario == "redirect" {
                h.join("other")
            } else {
                cfg.clone()
            },
            &link,
        )
        .unwrap();
        match scenario {
            "unowned" => {
                let mut m: Value = serde_json::from_slice(&fs::read(&marker).unwrap()).unwrap();
                m["files"] = json!({});
                fs::write(&marker, m.to_string()).unwrap();
            }
            "edited" => fs::write(&cfg, br#"{"personal":true}"#).unwrap(),
            "replaced" | "missing" => {
                fs::rename(&cfg, h.join("original")).unwrap();
                if scenario == "replaced" {
                    fs::copy(h.join("original"), &cfg).unwrap();
                }
            }
            "second" => symlink(h.join("other"), hooks.join("kokoro_tts_config.json")).unwrap(),
            "linked" => fs::hard_link(&cfg, h.join("other")).unwrap(),
            _ => (),
        }
        let before = (
            fs::read(&marker).unwrap(),
            fs::read(&cfg).ok(),
            fs::read_link(&link).unwrap(),
        );
        let patch = run(h, &["config", "patch"], br#"{"volume":0.7}"#);
        assert_eq!(fs::read(&marker).unwrap(), before.0, "{scenario}");
        assert_eq!(fs::read_link(&link).unwrap(), before.2);
        if scenario == "unowned" {
            assert!(patch.status.success());
        } else {
            assert!(!patch.status.success(), "{scenario}");
            assert_eq!(fs::read(&cfg).ok(), before.1);
        }
    }
}

#[test]
fn a_second_regular_legacy_file_cannot_replace_a_recorded_primary_or_become_a_link() {
    let tmp = tempdir().unwrap();
    let h = tmp.path();
    let d = saved(h);
    let hooks = h.join(".codex/hooks");
    fs::create_dir_all(&hooks).unwrap();
    let legacy = hooks.join("jarvis_line_config.json");
    fs::write(&legacy, br#"{"personal":true}"#).unwrap();
    let state = || {
        [d.join("config.json"), d.join(MARKER), legacy.clone()]
            .map(|p| (p.symlink_metadata().unwrap().ino(), fs::read(p).unwrap()))
    };
    let before = state();
    assert!(!run(h, &["config", "patch"], br#"{"volume":0.9}"#)
        .status
        .success());
    assert_eq!(state(), before);
    assert!(!legacy.is_symlink());
    assert_eq!(fs::read_dir(hooks).unwrap().count(), 1);
}

#[test]
fn proof_expires_on_concurrent_edit_or_replacement() {
    for update in ["marker", "file", "backup"] {
        let tmp = tempdir().unwrap();
        let h = tmp.path();
        let d = saved(h);
        let raw = changed_device(&d);
        let checked = value(check(h), 0);
        let token = checked["proof"].as_str().unwrap();
        let marker = d.join(MARKER);
        let config = d.join("config.json");
        match update {
            "file" => fs::write(&config, b"{}").unwrap(),
            "backup" => fs::write(d.join(checked["backup"].as_str().unwrap()), b"other").unwrap(),
            _ => {
                fs::rename(&marker, h.join("old")).unwrap();
                fs::write(&marker, &raw).unwrap()
            }
        }
        let before = fs::read(&config).unwrap();
        assert!(!apply(h, token).status.success(), "{update}");
        assert_eq!(fs::read(&marker).unwrap(), raw);
        assert_eq!(fs::read(&config).unwrap(), before);
    }
}

#[test]
fn invalid_config_preflight_leaves_connect_disconnect_and_setup_untouched() {
    for (agent, folder, file) in [
        ("claude", ".claude", "settings.json"),
        ("codex", ".codex", "hooks.json"),
    ] {
        for action in ["install", "uninstall", "setup"] {
            let tmp = tempdir().unwrap();
            let h = tmp.path();
            let d = saved(h);
            if agent == "codex" {
                let mock = h.join("Applications/Codex.app/Contents/Resources/codex");
                fs::create_dir_all(mock.parent().unwrap()).unwrap();
                symlink("/usr/bin/true", mock).unwrap();
            }
            let root = h.join(folder);
            fs::create_dir_all(&root).unwrap();
            let hooks = root.join(file);
            fs::write(&hooks, br#"{"hooks":{}}"#).unwrap();
            if action == "uninstall" {
                assert!(run(h, &["install", agent], b"").status.success());
            }
            changed_device(&d);
            let snapshot = || {
                let mut files = vec![];
                for base in [&root, &d] {
                    for entry in fs::read_dir(base).unwrap() {
                        let p = entry.unwrap().path();
                        files.push((p.clone(), p.metadata().unwrap().ino(), fs::read(p).ok()));
                    }
                }
                files.sort();
                files
            };
            let before = snapshot();
            let output = if action == "setup" {
                let plan = json!({"version":1,"tts":"system","speak_mode":"final_only","language":"English",
                    "profile_voice":{"tts":"system","system_voice":null},"agent_target":agent,
                    "instruction_scope":"global","instruction_mode":"automatic",(format!("install_{agent}_hook")):true,"start_runtime":false});
                run(
                    h,
                    &["setup", "apply", "--stdin", "--json", "--managed"],
                    plan.to_string().as_bytes(),
                )
            } else {
                run(h, &[action, agent], b"")
            };
            assert!(!output.status.success(), "{agent} {action}");
            assert!(snapshot() == before, "{agent} {action} changed files");
        }
    }
}

#[test]
fn failed_disconnect_does_not_disable_transcript_integration() {
    let tmp = tempdir().unwrap();
    let h = tmp.path();
    let d = saved(h);
    assert!(run(h, &["install", "claude"], b"").status.success());
    let config = d.join("config.json");
    let before = fs::read(&config).unwrap();
    fs::write(h.join(".claude/settings.json"), b"{").unwrap();
    assert!(!run(h, &["uninstall", "claude"], b"").status.success());
    assert_eq!(fs::read(config).unwrap(), before);
}

#[test]
fn hook_backup_failure_does_not_commit_setup_or_change_feature_settings() {
    for (agent, folder, file) in [
        ("codex", ".codex", "hooks.json"),
        ("claude", ".claude", "settings.json"),
    ] {
        let tmp = tempdir().unwrap();
        let h = tmp.path();
        let d = saved(h);
        let config = d.join("config.json");
        let receipt = d.join(MARKER);
        let before = (fs::read(&config).unwrap(), fs::read(&receipt).unwrap());
        let root = h.join(folder);
        fs::create_dir_all(&root).unwrap();
        let hooks = root.join(file);
        let features = root.join("config.toml");
        let original = b"# preserve me\n[features]\nhooks = false\n";
        fs::write(&features, original).unwrap();
        fs::write(&hooks, b"{}").unwrap();
        fs::create_dir(root.join(format!("{file}.jarvis-line.bak"))).unwrap();
        let mock = h.join("Applications/Codex.app/Contents/Resources/codex");
        fs::create_dir_all(mock.parent().unwrap()).unwrap();
        symlink("/usr/bin/true", mock).unwrap();
        let plan = json!({"version":1,"tts":"system","speak_mode":"final_only","language":"English",
            "profile_voice":{"tts":"system","system_voice":null},"agent_target":agent,
            "instruction_scope":"global","instruction_mode":"automatic",(format!("install_{agent}_hook")):true,"start_runtime":false});
        let result = value(
            run(
                h,
                &["setup", "apply", "--stdin", "--json", "--managed"],
                plan.to_string().as_bytes(),
            ),
            1,
        );
        assert!(result["steps"]
            .as_array()
            .unwrap()
            .iter()
            .all(|s| s["name"] != "config_write" || s["ok"] == false));
        assert_eq!(
            (fs::read(&config).unwrap(), fs::read(&receipt).unwrap()),
            before
        );
        assert!(!d.join("config.json.setup.bak").exists());
        assert_eq!(fs::read_dir(&d).unwrap().count(), 2);
        assert_eq!(fs::read(hooks).unwrap(), b"{}");
        assert_eq!(fs::read(features).unwrap(), original);
    }
}

#[test]
fn all_recorded_files_must_match_even_when_config_is_intact() {
    let tmp = tempdir().unwrap();
    let h = tmp.path();
    let d = saved(h);
    assert!(run(h, &["config", "profile", "save", "one"], b"")
        .status
        .success());
    let profiles = d.join("profiles.json");
    let bytes = fs::read(&profiles).unwrap();
    let receipt = changed_device(&d);
    let checked = value(check(h), 0);
    fs::write(&profiles, b"{}").unwrap();
    assert!(!check(h).status.success());
    assert!(!apply(h, checked["proof"].as_str().unwrap())
        .status
        .success());
    assert_eq!(fs::read(d.join(MARKER)).unwrap(), receipt);
    fs::write(&profiles, &bytes).unwrap();
    let checked = value(check(h), 0);
    assert!(apply(h, checked["proof"].as_str().unwrap())
        .status
        .success());
    assert_eq!(fs::read(profiles).unwrap(), bytes);
}

#[test]
fn malformed_matching_directory_receipts_block_ordinary_saves_and_hook_writes() {
    for case in ["hash", "name", "duplicate", "device"] {
        let tmp = tempdir().unwrap();
        let h = tmp.path();
        let d = saved(h);
        let receipt = d.join(MARKER);
        let config = d.join("config.json");
        let original = fs::read(&config).unwrap();
        let mut m: Value = serde_json::from_slice(&fs::read(&receipt).unwrap()).unwrap();
        let id = m["files"]["config.json"].as_str().unwrap().to_owned();
        match case {
            "hash" => {
                m["files"]["config.json"] = format!("{}:bad", id.rsplit_once(':').unwrap().0).into()
            }
            "name" => m["files"]["another.json"] = id.into(),
            "device" => {
                m["files"]["config.json"] = format!(
                    "{}:{}",
                    d.metadata().unwrap().dev() + 1,
                    id.split_once(':').unwrap().1
                )
                .into()
            }
            _ => (),
        }
        let mut raw = m.to_string();
        if case == "duplicate" {
            raw.insert_str(1, r#""created":false,"#);
        }
        fs::write(&receipt, &raw).unwrap();
        assert!(
            !run(h, &["install", "claude"], b"").status.success(),
            "{case}"
        );
        assert!(
            !run(h, &["config", "patch"], br#"{"volume":0.2}"#)
                .status
                .success(),
            "{case}"
        );
        assert_eq!(fs::read(&config).unwrap(), original);
        assert_eq!(fs::read(&receipt).unwrap(), raw.as_bytes());
        assert!(!h.join(".claude/settings.json").exists());
    }
}
