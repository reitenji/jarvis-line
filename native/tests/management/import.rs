use super::{fs, json, run, tempdir, value, Path, Value};
use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
use std::path::PathBuf;

const SOURCE: &str = "Library/Application Support/Jarvis Line";
const TARGET: &str = "Library/Application Support/Jarvis Line Import";
const MARKER: &str = ".app-owned-settings.json";

fn source(home: &Path, raw: &[u8]) -> PathBuf {
    let d = home.join(SOURCE);
    fs::create_dir_all(&d).unwrap();
    fs::set_permissions(&d, fs::Permissions::from_mode(0o700)).unwrap();
    let file = d.join("config.json");
    fs::write(&file, raw).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
    file
}

fn preview(h: &Path) -> std::process::Output {
    run(h, &["config", "import-preferences", "--preview"], b"")
}
fn stage(h: &Path, proof: &str) -> std::process::Output {
    run(h, &["config", "import-preferences", "--stage", proof], b"")
}

#[test]
fn only_reviewed_preferences_survive_a_save_in_an_isolated_home() {
    let tmp = tempdir().unwrap();
    let h = tmp.path().canonicalize().unwrap();
    let raw = json!({
        "tts":"command", "command":["/private/secret","{text}"], "speech_enabled":true,
        "line_language":"Turkish", "volume":0.45,"quiet_hours":"23:00-07:00",
        "integration_codex_speak_mode":"final_only","integration_codex_subagents":false,
        "integration_codex_enabled":true,"integration_codex_instruction_mode":"automatic",
        "integration_codex_announce_project":true, "speak_without_prefix":true,
        "project_rules":[{"path":"/private/secret","mode":"off"}],
        "api_key":"secret","update_index_url":"secret","debug_content_logging":true,
        "speech_profiles":[
            {"agent":"codex","language":"Turkish","pinned":true,"instructions":"secret",
             "style":"Warm","voice":{"tts":"system","system_voice":"Sample Voice"}},
            {"agent":"codex","language":"English","event":"progress","voice":{"tts":"piper",
             "piper_managed":true,"piper_length_scale":1.0,"piper_model_path":"/private/secret.onnx"}},
            {"agent":"claude","language":"English","voice":{"tts":"piper",
             "piper_managed":true,"piper_length_scale":1.0,"piper_model_path":"/private/secret.onnx"}}
        ]
    });
    let file = source(&h, raw.to_string().as_bytes());
    let old = h.join(SOURCE).join(MARKER);
    let receipt = br#"{"created":true,"directory":"99:71:directory","files":{}}"#;
    fs::write(&old, receipt).unwrap();
    let hooks = h.join(".codex/hooks");
    fs::create_dir_all(&hooks).unwrap();
    let alias = hooks.join("jarvis_line_config.json");
    symlink(&file, &alias).unwrap();
    fs::write(hooks.join("jarvis_line_profiles.json"), b"secret").unwrap();
    let fingerprint = |p: &Path| {
        let m = p.metadata().unwrap();
        (m.ino(), m.ctime(), m.ctime_nsec(), fs::read(p).unwrap())
    };
    let before = (fingerprint(&file), fingerprint(&old));
    let plan = value(preview(&h), 0);
    assert!(!h.join(TARGET).exists());
    assert_eq!(plan["staged"], false);
    assert_eq!(plan["active"], false);
    assert_eq!(plan["source"], format!("~/{SOURCE}/config.json"));
    assert_eq!(plan["target"], format!("~/{TARGET}/config.json"));
    assert_eq!(plan["input_fields"], raw.as_object().unwrap().len());
    assert_eq!(plan["imported_fields"], 6);
    assert_eq!(plan["excluded_categories"]["commands"], 1);
    assert_eq!(
        plan["excluded_categories"]
            .as_object()
            .unwrap()
            .values()
            .map(|v| v.as_u64().unwrap())
            .sum::<u64>(),
        plan["excluded_fields"].as_u64().unwrap()
    );
    assert_eq!(
        plan["categories"]
            .as_object()
            .unwrap()
            .values()
            .map(|v| v.as_u64().unwrap())
            .sum::<u64>(),
        6
    );
    assert_eq!(
        plan["profiles"],
        json!({"total":2,"system_voices":1,"instructions_omitted":1,"model_voices_omitted":2})
    );
    let proof = plan["proof"].as_str().unwrap();
    assert!(!stage(&h, "wrong").status.success());
    assert!(!h.join(TARGET).exists());
    let success = value(stage(&h, proof), 0);
    assert_eq!(success["staged"], true);
    assert_eq!(success["active"], false);
    for report in [&plan, &success] {
        for private in ["secret", "Sample Voice", "Turkish", h.to_str().unwrap()] {
            assert!(!report.to_string().contains(private));
        }
    }
    let dest = h.join(TARGET);
    let new = dest.join("config.json");
    assert_eq!(dest.metadata().unwrap().mode() & 0o7777, 0o700);
    for f in [&new, &dest.join(MARKER)] {
        let m = fs::symlink_metadata(f).unwrap();
        assert!(m.is_file());
        assert_eq!(m.mode() & 0o7777, 0o600);
        assert_eq!(m.nlink(), 1);
    }
    assert_eq!(fs::read_dir(&dest).unwrap().count(), 2);
    assert_ne!(
        file.metadata().unwrap().ino(),
        new.metadata().unwrap().ino()
    );
    let staged: Value = serde_json::from_slice(&fs::read(&new).unwrap()).unwrap();
    assert!(!staged.to_string().contains("secret"));
    assert_eq!(staged["speech_enabled"], false);
    assert_eq!(staged["tts"], "system");
    assert_eq!(staged["integration_codex_enabled"], false);
    assert_eq!(staged["integration_codex_subagents"], false);
    assert_eq!(staged["integration_codex_speak_mode"], "final_only");
    assert_eq!(staged["speech_profiles"][0]["style"], "Warm");
    assert_eq!(
        staged["speech_profiles"][0]["voice"]["system_voice"],
        "Sample Voice"
    );
    assert!(staged["speech_profiles"][1].get("voice").is_none());
    assert_eq!(staged["speech_profiles"][1]["agent"], "claude");
    assert_eq!(staged["speech_profiles"].as_array().unwrap().len(), 2);
    for k in [
        "command",
        "project_rules",
        "debug_content_logging",
        "speak_without_prefix",
        "integration_codex_instruction_mode",
        "integration_codex_announce_project",
        "update_index_url",
    ] {
        assert!(staged.get(k).is_none());
    }
    let marker: Value = serde_json::from_slice(&fs::read(dest.join(MARKER)).unwrap()).unwrap();
    assert_eq!(marker["files"].as_object().unwrap().len(), 1);
    assert!(marker["files"]["config.json"]
        .as_str()
        .unwrap()
        .starts_with(&format!(
            "{}:{}:",
            new.metadata().unwrap().dev(),
            new.metadata().unwrap().ino()
        )));
    assert!(!stage(&h, proof).status.success());
    // A stale ownership record remains readable only through the explicit import review.
    assert!(!run(&h, &["config", "get", "tts"], b"").status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(&file).unwrap()).unwrap()["tts"],
        "command"
    );
    assert!(!run(&h, &["config", "patch"], br#"{"volume":0.5}"#)
        .status
        .success());
    // Move only the generated pair into a second, disposable HOME for the save.
    let other = tempdir().unwrap();
    let copy = other.path().join(SOURCE);
    fs::create_dir_all(copy.parent().unwrap()).unwrap();
    fs::rename(dest, &copy).unwrap();
    let reopen = || value(run(other.path(), &["config", "get"], b""), 0);
    assert_eq!(reopen()["volume"], 0.45);
    assert!(
        run(other.path(), &["config", "patch"], br#"{"volume":0.3}"#)
            .status
            .success()
    );
    let saved = reopen();
    assert_eq!(saved["volume"], 0.3);
    assert_eq!(saved["line_language"], "Turkish");
    assert_eq!(saved["speech_profiles"], staged["speech_profiles"]);
    assert_eq!((fingerprint(&file), fingerprint(&old)), before);
    assert_eq!(fs::read_link(alias).unwrap(), file);
    assert_eq!(
        fs::read(hooks.join("jarvis_line_profiles.json")).unwrap(),
        b"secret"
    );
}

#[test]
fn imported_identity_survives_saves_with_a_canonical_alias_and_only_portable_preferences_reimport()
{
    use sha2::{Digest, Sha256};
    let seed = tempdir().unwrap();
    let seed = seed.path().canonicalize().unwrap();
    source(&seed, br#"{"volume":0.4,"line_language":"English"}"#);
    let proof = value(preview(&seed), 0);
    value(stage(&seed, proof["proof"].as_str().unwrap()), 0);

    let home = tempdir().unwrap();
    let h = home.path().canonicalize().unwrap();
    let dir = h.join(SOURCE);
    fs::create_dir_all(dir.parent().unwrap()).unwrap();
    fs::rename(seed.join(TARGET), &dir).unwrap();
    let cfg = dir.join("config.json");
    let hooks = h.join(".codex/hooks");
    fs::create_dir_all(&hooks).unwrap();
    let link = hooks.join("jarvis_line_config.json");
    symlink(&cfg, &link).unwrap();
    let alias_id = fs::symlink_metadata(&link).unwrap().ino();
    let legacy = hooks.join("jarvis_line_profiles.json");
    fs::write(&legacy, b"personal").unwrap();

    // These choices are made after the import, never taken from the old paths.
    let choices = json!({
        "project_rules":[{"path":h.join("private"),"mode":"off"}],
        "speech_profiles":[{"agent":"codex","language":"English","voice":{
            "tts":"piper","piper_managed":false,"piper_length_scale":1.0,
            "piper_model_path":h.join("selected.onnx")}}]
    });
    for patch in [&choices, &json!({"volume":0.25})] {
        let out = run(&h, &["config", "patch"], patch.to_string().as_bytes());
        assert!(out.status.success(), "{out:?}");
        let saved = value(run(&h, &["config", "get"], b""), 0);
        assert_eq!(saved["project_rules"], choices["project_rules"]);
        assert_eq!(saved["speech_profiles"], choices["speech_profiles"]);
        assert_eq!(saved["speech_enabled"], false);
        let m = cfg.metadata().unwrap();
        let hash = hex::encode(Sha256::digest(fs::read(&cfg).unwrap()));
        let id = format!("{}:{}:{hash}", m.dev(), m.ino());
        let doc: Value = serde_json::from_slice(&fs::read(dir.join(MARKER)).unwrap()).unwrap();
        assert_eq!(doc["files"], json!({"config.json":id}));
    }

    // A remount does not authorize in-place repair in a legacy layout.
    let old = super::ownership::changed_device(&dir);
    let original = fs::read(&cfg).unwrap();
    assert!(!run(&h, &["config", "recover-ownership", "--check"], b"")
        .status
        .success());
    assert!(!run(&h, &["config", "patch"], br#"{"volume":0.7}"#)
        .status
        .success());
    let review = value(preview(&h), 0);
    let proof = review["proof"].as_str().unwrap();
    value(stage(&h, proof), 0);
    let copy = h.join(TARGET).join("config.json");
    let bytes = fs::read(&copy).unwrap();
    let settings: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(settings["volume"], 0.25);
    assert_eq!(settings["speech_enabled"], false);
    assert!(settings.get("project_rules").is_none());
    assert!(settings["speech_profiles"][0].get("voice").is_none());
    assert!(!stage(&h, proof).status.success());
    assert_eq!(fs::read(copy).unwrap(), bytes);
    assert_eq!(fs::read(&cfg).unwrap(), original);
    assert_eq!(fs::read(dir.join(MARKER)).unwrap(), old);
    assert_eq!(fs::symlink_metadata(&link).unwrap().ino(), alias_id);
    assert_eq!(fs::read_link(link).unwrap(), cfg);
    assert_eq!(fs::read(legacy).unwrap(), b"personal");
}

#[test]
fn invalid_ambiguous_and_oversized_settings_never_produce_a_preview() {
    let tmp = tempdir().unwrap();
    let h = tmp.path().canonicalize().unwrap();
    for raw in [
        r#"{"volume":0.2,"secret":"#,
        r#"{"secret":1}"#,
        r#"["secret"]"#,
        r#"{"format":2,"volume":0.2}"#,
        r#"{"volume":1.01}"#,
        r#"{"volume":0.2,"\u0076olume":0.4}"#,
        r#"{"quiet_hours":"23:00-27:00"}"#,
        r#"{"volume":0.5,"line_language":"../secret"}"#,
        r#"{"integration_codex_subagents":1}"#,
        r#"{"speech_profiles":[{"agent":"codex","language":"English","agent":"claude"}]}"#,
        r#"{"speech_profiles":[{"agent":"codex","language":"English","command":["secret"]}]}"#,
        r#"{"speech_profiles":[{"agent":"codex","language":"English","voice":{"tts":"system","system_voice":"/secret"}}]}"#,
        r#"{"speech_profiles":[{"agent":"codex","language":"English"},{"agent":"codex","language":"english"}]}"#,
        &json!({"volume":0.4,"secret":"a".repeat(64*1024)}).to_string(),
    ] {
        let file = source(&h, raw.as_bytes());
        let out = preview(&h);
        assert_eq!(out.status.code(), Some(1), "{raw:.100}");
        assert!(out.stdout.is_empty());
        assert!(!String::from_utf8_lossy(&out.stderr).contains("secret"));
        assert_eq!(fs::read(file).unwrap(), raw.as_bytes());
        assert!(!h.join(TARGET).exists());
    }
}

#[test]
fn source_identity_and_bytes_must_match_including_omitted_values() {
    let tmp = tempdir().unwrap();
    let h = tmp.path().canonicalize().unwrap();
    let raw = br#"{"volume":0.4,"secret":"key: \"value\""}"#;
    let file = source(&h, raw);
    let plan = value(preview(&h), 0);
    let proof = plan["proof"].as_str().unwrap();
    fs::write(&file, br#"{"volume":0.4,"secret":"changed"}"#).unwrap();
    assert!(!stage(&h, proof).status.success());
    source(&h, raw);
    let plan = value(preview(&h), 0);
    fs::rename(&file, h.join("original")).unwrap();
    source(&h, raw);
    assert!(!stage(&h, plan["proof"].as_str().unwrap()).status.success());
    let plan = value(preview(&h), 0);
    fs::rename(h.join(SOURCE), h.join("moved")).unwrap();
    fs::create_dir(h.join(SOURCE)).unwrap();
    fs::set_permissions(h.join(SOURCE), fs::Permissions::from_mode(0o700)).unwrap();
    fs::rename(h.join("moved/config.json"), &file).unwrap();
    assert!(!stage(&h, plan["proof"].as_str().unwrap()).status.success());
    assert!(!h.join(TARGET).exists());
    assert_eq!(fs::read(file).unwrap(), raw);
}

#[test]
fn redirected_nonprivate_or_legacy_only_sources_are_rejected() {
    for mode in [
        "file",
        "directory",
        "library",
        "alias-home",
        "hardlink",
        "readable",
        "writable",
        "legacy-only",
    ] {
        let tmp = tempdir().unwrap();
        let h = tmp.path().canonicalize().unwrap();
        let file = source(&h, br#"{"volume":0.3}"#);
        let plan = value(preview(&h), 0);
        let saved = h.join("saved");
        let mut path = h.clone();
        match mode {
            "file" | "directory" | "library" => {
                let original = match mode {
                    "file" => file.clone(),
                    "directory" => h.join(SOURCE),
                    _ => h.join("Library"),
                };
                fs::rename(&original, &saved).unwrap();
                symlink(&saved, original).unwrap();
            }
            "alias-home" => {
                symlink(&h, &saved).unwrap();
                path = saved;
            }
            "hardlink" => fs::hard_link(&file, &saved).unwrap(),
            "readable" => fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap(),
            "writable" => {
                fs::set_permissions(h.join(SOURCE), fs::Permissions::from_mode(0o777)).unwrap()
            }
            _ => {
                let old = h.join(".codex/hooks");
                fs::create_dir_all(&old).unwrap();
                fs::rename(&file, old.join("jarvis_line_config.json")).unwrap();
            }
        }
        assert!(!preview(&path).status.success(), "{mode}");
        assert!(
            !stage(&path, plan["proof"].as_str().unwrap())
                .status
                .success(),
            "{mode}"
        );
        assert!(!h.join(TARGET).exists(), "{mode}");
    }
}

#[test]
fn never_replace_an_existing_or_redirected_destination() {
    for mode in ["file", "dir", "link", "dangling"] {
        let tmp = tempdir().unwrap();
        let h = tmp.path().canonicalize().unwrap();
        let file = source(&h, br#"{"volume":0.5}"#);
        let plan = value(preview(&h), 0);
        let dest = h.join(TARGET);
        match mode {
            "file" => fs::write(&dest, b"existing").unwrap(),
            "dir" => fs::create_dir(&dest).unwrap(),
            "link" => symlink(h.join(SOURCE), &dest).unwrap(),
            _ => symlink(h.join("missing"), &dest).unwrap(),
        }
        let identity = fs::symlink_metadata(&dest).unwrap().ino();
        assert!(!stage(&h, plan["proof"].as_str().unwrap()).status.success());
        assert!(!preview(&h).status.success());
        assert_eq!(fs::symlink_metadata(&dest).unwrap().ino(), identity);
        assert_eq!(fs::read(file).unwrap(), br#"{"volume":0.5}"#);
        assert!(!h.join(SOURCE).join(MARKER).exists());
    }
}

#[test]
fn concurrent_imports_publish_one_complete_pair_and_leave_the_old_directory_alone() {
    let tmp = tempdir().unwrap();
    let h = tmp.path().canonicalize().unwrap();
    let file = source(&h, br#"{"volume":0.2}"#);
    let plan = value(preview(&h), 0);
    let proof = plan["proof"].as_str().unwrap();
    let winners = std::thread::scope(|scope| {
        let one = scope.spawn(|| stage(&h, proof));
        let two = scope.spawn(|| stage(&h, proof));
        [one.join().unwrap(), two.join().unwrap()]
            .iter()
            .filter(|out| out.status.success())
            .count()
    });
    assert_eq!(winners, 1);
    assert_eq!(fs::read_dir(h.join(TARGET)).unwrap().count(), 2);
    assert_eq!(fs::read_dir(h.join(SOURCE)).unwrap().count(), 1);
    assert_eq!(fs::read(file).unwrap(), br#"{"volume":0.2}"#);
    assert!(!h.join(".codex").exists());
}
