#![cfg(unix)]
use serde_json::{json, Value};
use std::{
    fs,
    io::{Seek, Write},
    os::unix::fs::symlink,
    path::PathBuf,
    process::{Command, Output},
};

struct Fixture {
    _root: tempfile::TempDir,
    home: PathBuf,
    config: PathBuf,
    data: PathBuf,
    state: PathBuf,
    cache: PathBuf,
    logs: PathBuf,
    hooks: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        fs::create_dir(&home).unwrap();
        let hooks = home.join(".codex/hooks");
        #[cfg(target_os = "macos")]
        let (config, data, state, cache, logs) = {
            let base = home.join("Library/Application Support/Jarvis Line");
            (
                base.clone(),
                base.clone(),
                base,
                home.join("Library/Caches/Jarvis Line"),
                home.join("Library/Logs/Jarvis Line"),
            )
        };
        #[cfg(target_os = "linux")]
        let (config, data, state, cache, logs) = {
            let d = |name: &str| root.path().join(name).join("jarvis-line");
            (
                d("cfg"),
                d("data"),
                d("state"),
                d("cache"),
                d("state").join("Logs"),
            )
        };
        Self {
            _root: root,
            home,
            config,
            data,
            state,
            cache,
            logs,
            hooks,
        }
    }
    fn cmd(&self) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_jarvis-line"));
        c.env_clear()
            .env("HOME", &self.home)
            .env("PATH", "/usr/bin:/bin")
            .current_dir(&self.home);
        for (k, n) in [
            ("CONFIG", "cfg"),
            ("DATA", "data"),
            ("STATE", "state"),
            ("CACHE", "cache"),
        ] {
            c.env(format!("XDG_{k}_HOME"), self._root.path().join(n));
        }
        c
    }
    fn run(&self, args: &[&str], data: &[u8]) -> Output {
        let mut c = self.cmd();
        if !data.is_empty() {
            // An invalid storage layout can reject the command before it reads stdin.
            let mut input = tempfile::tempfile_in(self._root.path()).unwrap();
            input.write_all(data).unwrap();
            input.rewind().unwrap();
            c.stdin(input);
        }
        c.args(args).output().unwrap()
    }
    fn query(&self, args: &[&str]) -> Value {
        let o = self.run(args, b"");
        assert!(o.status.success(), "{args:?}: {o:?}");
        serde_json::from_slice(&o.stdout).unwrap()
    }
    fn patch(&self, data: Value) {
        let o = self.run(&["config", "patch"], data.to_string().as_bytes());
        assert!(o.status.success(), "{o:?}");
    }
    fn file(&self) -> PathBuf {
        self.config.join("config.json")
    }
}

#[test]
fn platform_paths_are_pure_and_settings_survive_reopen() {
    let f = Fixture::new();
    let p = f.query(&["storage", "paths", "--json"]);
    for (name, expected) in [
        ("config", f.file()),
        ("active_config", f.file()),
        ("voices", f.data.join("Voices")),
        ("backups", f.data.join("Backups")),
        ("runtime", f.state.join("Runtime")),
        ("logs", f.logs.clone()),
        ("cache", f.cache.clone()),
    ] {
        assert_eq!(p[name], json!(expected), "{name}");
    }
    assert_eq!(fs::read_dir(&f.home).unwrap().count(), 0);
    assert_eq!(fs::read_dir(f._root.path()).unwrap().count(), 1);
    f.patch(json!({"tts":"system","speech_enabled":false,"volume":0.43}));
    let cfg = f.query(&["config", "get"]);
    assert_eq!(cfg["volume"], 0.43);
    assert_eq!(cfg["speech_enabled"], false);
    assert!(!f.data.join("Voices").exists());
}

#[test]
fn never_choose_between_two_settings_or_fall_back_after_losing_the_primary() {
    for problem in [
        "two_legacy",
        "two_primary",
        "dangling",
        "missing",
        "redirect",
        "duplicate",
        "edited",
        "invalid_marker",
    ] {
        let f = Fixture::new();
        fs::create_dir_all(&f.hooks).unwrap();
        let a = f.hooks.join("jarvis_line_config.json");
        let b = f.hooks.join("kokoro_tts_config.json");
        let old = br#"{"tts":"command","speech_enabled":true,"secret":"private-fixture"}"#;
        if !matches!(
            problem,
            "two_legacy" | "dangling" | "redirect" | "duplicate"
        ) {
            f.patch(json!({"tts":"system","speech_enabled":false}));
        }
        match problem {
            "two_legacy" => {
                fs::write(&a, old).unwrap();
                fs::write(&b, b"{}").unwrap()
            }
            "two_primary" => fs::write(&a, old).unwrap(),
            "dangling" => symlink(f.file(), &a).unwrap(),
            "missing" => {
                fs::remove_file(f.file()).unwrap();
                fs::write(&a, old).unwrap()
            }
            "redirect" => {
                fs::write(&b, old).unwrap();
                symlink(&b, &a).unwrap()
            }
            "duplicate" => fs::write(
                &a,
                br#"{"speech_enabled":false,"speech_\u0065nabled":true}"#,
            )
            .unwrap(),
            "edited" => fs::write(f.file(), old).unwrap(),
            _ => fs::write(f.config.join(".app-owned-settings.json"), b"{}").unwrap(),
        }
        let snapshot = || {
            [
                a.clone(),
                b.clone(),
                f.file(),
                f.config.join(".app-owned-settings.json"),
            ]
            .map(|p| (fs::read_link(&p).ok(), fs::read(&p).ok()))
        };
        let before = snapshot();
        for args in [
            &["config", "get"][..],
            &["setup", "inspect", "--json"],
            &["support-report"],
            &["watcher", "--launch"],
            &["config", "patch"],
        ] {
            let result = f.run(
                args,
                if args == ["config", "patch"] {
                    b"{}"
                } else {
                    b""
                },
            );
            assert!(!result.status.success(), "{problem} {args:?} {result:?}");
            assert!(!String::from_utf8_lossy(&result.stdout).contains("private-fixture"));
            assert_eq!(before, snapshot(), "{problem} {args:?}");
        }
    }
}

const STATE: &str = ".jarvis_line_state.json";
const QUEUE: &str = "jarvis_line_audio_queue.json";

fn read_json(path: &std::path::Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}
impl Fixture {
    fn runtime(&self) -> PathBuf {
        self.state.join("Runtime")
    }
    fn legacy() -> Self {
        let f = Self::new();
        fs::create_dir_all(&f.hooks).unwrap();
        fs::write(f.hooks.join(STATE),br#"{"__runtime__":{"stopped":true,"silence_before_ms":123},"__watch_offsets__":{"old-chat":{}}}"#).unwrap();
        fs::write(f.hooks.join(QUEUE), br#"{"jobs":[]}"#).unwrap();
        fs::write(
            f.hooks.join("jarvis_line_latest_messages.json"),
            br#"{"sessions":{"s":{"latest":{"jarvis_line":"private-fixture"}}}}"#,
        )
        .unwrap();
        fs::write(f.home.join(".codex/hooks.json"), b"unrelated").unwrap();
        f.patch(json!({"tts":"system","volume":0.4,"speech_enabled":true,
            "line_language":"Turkish","integration_codex_enabled":true,"project_rules":[{"mode":"off","path":f.home.join("private-fixture")}]}));
        f
    }
    fn preview(&self, op: &str) -> String {
        let v = self.query(&["storage", op, "--preview"]);
        assert!(!v.to_string().contains("private-fixture"));
        assert_eq!(v["applied"], false);
        v["proof"].as_str().unwrap().into()
    }
    fn apply(&self, op: &str, token: &str) -> Value {
        self.query(&["storage", op, "--apply", token])
    }
}

#[test]
fn a_clean_home_writes_only_native_runtime_paths() {
    let f = Fixture::new();
    f.patch(json!({"tts":"system","speech_enabled":false}));
    f.query(&["watcher", "--stop-speaking"]);
    assert!(f.runtime().join(STATE).is_file());
    assert!(!f.hooks.exists());
    assert!(!f.data.join("Voices").exists());
}

#[test]
fn reviewed_switch_and_rollback_are_silent_and_preserve_both_revisions() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::legacy();
    let original = fs::read(f.file()).unwrap();
    let before = fs::read(f.hooks.join(STATE)).unwrap();
    let preview = f.preview("migrate");
    let estimate = f.query(&["storage", "migrate", "--preview"]);
    assert!(estimate["required_bytes"].as_u64().unwrap_or_default() > original.len() as u64);
    assert!(!f.runtime().exists());
    assert!(!f.data.join("Backups").exists());
    assert_eq!(fs::read(f.file()).unwrap(), original);
    let report = f.apply("migrate", &preview);
    assert!(report["applied"] == true);
    assert!(!report.to_string().contains("private-fixture"));
    let backup = f
        .data
        .join("Backups")
        .join(report["backup"].as_str().unwrap());
    assert_eq!(fs::read(&backup).unwrap(), original);
    assert_eq!(
        backup.metadata().unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        f.runtime().metadata().unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert!(f.query(&["doctor", "--json"])["watcher"]["stopped"] == true);
    let current = f.query(&["config", "get"]);
    assert_eq!(current["speech_enabled"], false);
    assert_eq!(current["line_language"], "Turkish");
    assert_eq!(current["project_rules"][0]["mode"], "off");
    assert!(!f
        .runtime()
        .join("jarvis_line_latest_messages.json")
        .exists());
    let st = read_json(&f.runtime().join(STATE));
    assert!(st["__runtime__"]["silence_before_ms"].as_i64().unwrap() >= 123);
    assert!(!st.to_string().contains("old-chat"));
    assert_eq!(read_json(&f.runtime().join(QUEUE))["jobs"], json!([]));
    assert!(!f
        .run(&["storage", "migrate", "--apply", &preview], b"")
        .status
        .success());
    f.query(&["watcher", "--stop-speaking"]);
    assert_eq!(fs::read(f.hooks.join(STATE)).unwrap(), before);
    assert_eq!(
        fs::read(f.home.join(".codex/hooks.json")).unwrap(),
        b"unrelated"
    );
    f.patch(json!({"volume":0.25,"speech_enabled":true}));
    let latest = fs::read(f.file()).unwrap();
    let rollback = f.preview("rollback");
    let report = f.apply("rollback", &rollback);
    let saved = f
        .data
        .join("Backups")
        .join(report["backup"].as_str().unwrap());
    assert_eq!(fs::read(saved).unwrap(), latest);
    assert_eq!(fs::read(backup).unwrap(), original);
    let cfg = f.query(&["config", "get"]);
    assert_eq!(cfg["speech_enabled"], false);
    assert_eq!(cfg["volume"], 0.25);
    let old = f.query(&["watcher", "--stop-speaking"]);
    assert_eq!(
        old["silence_before_ms"],
        read_json(&f.hooks.join(STATE))["__runtime__"]["silence_before_ms"]
    );
    assert!(read_json(&f.hooks.join(STATE))["__runtime__"]["stopped"] == true);
}

#[test]
fn replaced_empty_destination_expires_the_review_before_writing() {
    use std::os::unix::fs::DirBuilderExt;
    for area in ["Runtime", "Backups", "Config"] {
        let f = Fixture::new();
        fs::create_dir_all(&f.hooks).unwrap();
        let source = f.hooks.join("jarvis_line_config.json");
        fs::write(&source, br#"{"volume":0.3}"#).unwrap();
        let target = match area {
            "Runtime" => f.runtime(),
            "Backups" => f.data.join(area),
            _ => f.config.clone(),
        };
        let create = || {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&target)
                .unwrap()
        };
        create();
        let proof = f.preview("migrate");
        fs::rename(&target, target.with_extension("old")).unwrap();
        create();
        let output = f.run(&["storage", "migrate", "--apply", &proof], b"");
        assert!(!output.status.success(), "{area}");
        assert!(fs::read_dir(&target).unwrap().next().is_none(), "{area}");
        assert_eq!(fs::read(&source).unwrap(), br#"{"volume":0.3}"#);
        assert_ne!(f.preview("migrate"), proof);
        assert!(!f.file().exists());
    }
}

#[test]
fn no_switch_on_stale_review_busy_state_queue_redirect_or_existing_target() {
    for problem in [
        "new_config",
        "new_queue",
        "live",
        "state_lock",
        "audio_lock",
        "trace_lock",
        "symlink",
        "existing",
        "malformed",
    ] {
        let f = Fixture::legacy();
        let token = f.preview("migrate");
        let mut held = None;
        match problem {
            "new_config" => f.patch(json!({"volume":0.3})),
            "new_queue" => fs::write(
                f.hooks.join(QUEUE),
                br#"{"jobs":[{"jarvis_line":"private-fixture"}]}"#,
            )
            .unwrap(),
            "live" => fs::write(
                f.hooks.join(STATE),
                json!({"__watcher__":{"pid":std::process::id()}}).to_string(),
            )
            .unwrap(),
            "malformed" => fs::write(f.hooks.join(QUEUE), b"{").unwrap(),
            "symlink" => {
                fs::create_dir_all(&f.state).unwrap();
                symlink(&f.hooks, f.runtime()).unwrap()
            }
            "existing" => {
                fs::create_dir_all(f.runtime()).unwrap();
                fs::write(f.runtime().join("mine"), b"keep").unwrap()
            }
            _ => {
                let file = fs::File::create(f.hooks.join(match problem {
                    "state_lock" => ".jarvis_line.lock",
                    "audio_lock" => ".jarvis_line_audio.lock",
                    _ => ".jarvis_line_trace.lock",
                }))
                .unwrap();
                file.try_lock().unwrap();
                held = Some(file);
            }
        }
        let before = fs::read(f.file()).unwrap();
        let result = f.run(&["storage", "migrate", "--apply", &token], b"");
        assert!(!result.status.success(), "{problem} {result:?}");
        assert_eq!(fs::read(f.file()).unwrap(), before);
        assert!(!f.config.join(".storage-layout.json").exists());
        if problem == "existing" {
            assert_eq!(fs::read(f.runtime().join("mine")).unwrap(), b"keep");
        }
        drop(held)
    }
}

#[test]
fn after_cutover_missing_or_replaced_records_cannot_reopen_legacy_data() {
    for case in [
        "switch",
        "witness",
        "state",
        "queue",
        "config",
        "legacy",
        "retired_started",
        "mixed",
        "both_records",
        "settings_replaced",
        "missing_backup",
        "truncated_proof",
    ] {
        let f = Fixture::legacy();
        let proof = f.preview("migrate");
        f.apply("migrate", &proof);
        let side = f.runtime().join(".storage-runtime.json");
        let route = f.config.join(".storage-layout.json");
        match case {
            "switch" => fs::remove_file(route).unwrap(),
            "witness" => fs::remove_file(side).unwrap(),
            "state" => fs::remove_file(f.runtime().join(STATE)).unwrap(),
            "queue" => fs::remove_file(f.runtime().join(QUEUE)).unwrap(),
            "config" => {
                fs::remove_file(f.file()).unwrap();
                fs::write(f.hooks.join("jarvis_line_config.json"), b"{}").unwrap()
            }
            "legacy" => {
                fs::rename(&f.hooks, f.home.join("prior")).unwrap();
                fs::create_dir(&f.hooks).unwrap()
            }
            "retired_started" => {
                fs::write(f.hooks.join(STATE), br#"{"__runtime__":{"stopped":false}}"#).unwrap()
            }
            "mixed" => {
                let mut changed = read_json(&side);
                changed["mode"] = "legacy".into();
                fs::write(side, changed.to_string()).unwrap()
            }
            "missing_backup" | "truncated_proof" => {
                let mut v = read_json(&side);
                if case == "missing_backup" {
                    v.as_object_mut().unwrap().remove("backup");
                } else {
                    v["sha256"] = "a".into();
                }
                for p in [side, route] {
                    fs::write(p, v.to_string()).unwrap()
                }
            }
            "both_records" => {
                fs::remove_file(route).unwrap();
                fs::remove_file(side).unwrap()
            }
            _ => {
                let src = fs::read(f.file()).unwrap();
                fs::rename(f.file(), f.home.join("prior")).unwrap();
                fs::write(f.file(), src).unwrap()
            }
        }
        for args in [
            &["config", "get"][..],
            &["setup", "inspect", "--json"],
            &["config", "patch"],
        ] {
            let result = f.run(args, b"{}");
            assert!(!result.status.success(), "{case} {args:?} {result:?}");
        }
    }
}

#[test]
fn migration_preserves_only_recent_claim_hashes_and_never_adopts_external_settings() {
    let f = Fixture::new();
    fs::create_dir_all(&f.hooks).unwrap();
    let src = f.hooks.join("jarvis_line_config.json");
    let bytes = br#"{"tts":"system","speech_enabled":true,"volume":0.27}"#;
    fs::write(&src, bytes).unwrap();
    let profiles = br#"{"sample":{"tts":"system","volume":0.27}}"#;
    fs::write(f.hooks.join("jarvis_line_profiles.json"), profiles).unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let valid = "ab".repeat(16);
    fs::write(f.hooks.join(QUEUE),json!({"jobs":[],"recent_claims":[[now,valid],[now-91_000,"e1".repeat(16)],[now,"private-fixture"]],"last_session_key":"private-fixture"}).to_string()).unwrap();
    let proof = f.preview("migrate");
    f.apply("migrate", &proof);
    assert_eq!(
        read_json(&f.runtime().join(QUEUE))["recent_claims"],
        json!([[now, valid]])
    );
    assert!(!read_json(&f.runtime().join(QUEUE))
        .to_string()
        .contains("private-fixture"));
    assert_eq!(fs::read(f.config.join("profiles.json")).unwrap(), profiles);
    f.patch(json!({"volume":0.29}));
    assert_eq!(fs::read(src).unwrap(), bytes);
    assert!(!f.config.join(".app-owned-settings.json").exists());
    assert_eq!(f.query(&["config", "get"])["volume"], 0.29);
    fs::remove_file(f.file()).unwrap();
    assert!(!f.run(&["config", "get"], b"").status.success());
}

#[test]
fn native_models_and_reports_ignore_unselected_legacy_paths_and_text() {
    let f = Fixture::legacy();
    let pending = f.preview("migrate");
    f.apply("migrate", &pending);
    f.patch(json!({"tts":"kokoro","model_path":null,"voices_path":null}));
    let prefs = f.query(&["config", "contract"]);
    assert_eq!(
        prefs["defaults"]["model_path"],
        json!(f.data.join("Voices/Kokoro/models/kokoro-v1.0.onnx"))
    );
    fs::create_dir_all(&f.logs).unwrap();
    fs::write(
        f.logs.join("jarvis_line_watcher.log"),
        "42 watch-start private-fixture\n",
    )
    .unwrap();
    fs::write(
        f.hooks.join("jarvis_line_watcher.log"),
        "43 watch-stop old-fixture\n",
    )
    .unwrap();
    let report = f.run(&["support-report", "--full"], b"");
    assert!(report.status.success());
    let text = String::from_utf8(report.stdout).unwrap();
    assert!(text.contains("42 watch-start"));
    assert!(
        !text.contains("private-fixture")
            && !text.contains("old-fixture")
            && !text.contains(f.home.to_str().unwrap())
    );
    assert!(!f.data.join("Voices").exists());
}

#[test]
fn file_mode_player_is_required_on_selection_and_save() {
    let f = Fixture::new();
    f.patch(json!({"tts":"command","command":["/usr/bin/true"],"command_mode":"play"}));
    let original = fs::read(f.file()).unwrap();
    let select = f.run(&["tts", "use", "command", "--mode", "file"], b"");
    assert!(
        !select.status.success() && String::from_utf8_lossy(&select.stderr).contains("--player"),
        "{select:?}"
    );
    for player in [
        json!(null),
        json!([]),
        json!(" "),
        json!("'' {output}"),
        json!([" ", "{output}"]),
    ] {
        let edit = json!({"command_mode":"file","player":player});
        let out = f.run(&["config", "patch"], edit.to_string().as_bytes());
        assert!(
            !out.status.success() && String::from_utf8_lossy(&out.stderr).contains("player"),
            "{out:?}"
        );
        assert_eq!(fs::read(f.file()).unwrap(), original);
    }
    assert!(f
        .run(&["tts", "test", "--text", "fixture"], b"")
        .status
        .success());
    assert!(f
        .run(
            &[
                "tts",
                "use",
                "command",
                "--mode",
                "file",
                "--player",
                "/usr/bin/true {output}"
            ],
            b""
        )
        .status
        .success());
}

#[test]
fn file_mode_player_blocks_invalid_legacy_preview_before_synthesis() {
    for player in [None, Some(json!([])), Some(json!(" ")), Some(json!(["\t"]))] {
        let f = Fixture::new();
        fs::create_dir_all(&f.config).unwrap();
        let note = f.home.join("called");
        let mut cfg = json!({"tts":"command","command_mode":"file","fallback_tts":null,
            "command":["/bin/sh","-c",r#"printf called > "$1""#,"fixture",note]});
        if let Some(p) = player {
            cfg["player"] = p;
        }
        fs::write(f.file(), cfg.to_string()).unwrap();
        let out = f.run(&["tts", "test", "--text", "fixture"], b"");
        assert!(
            !out.status.success() && String::from_utf8_lossy(&out.stderr).contains("player"),
            "{out:?}"
        );
        assert!(!note.exists());
        f.patch(json!({"speech_enabled":false}));
        assert_eq!(read_json(&f.file())["speech_enabled"], false);
    }
}

#[test]
fn file_mode_uses_a_private_disposable_job_and_keeps_only_explicit_exports() {
    let f = Fixture::new();
    let scratch = f._root.path().join("tmp");
    fs::create_dir(&scratch).unwrap();
    let note = f.home.join("path");
    let kept = f.home.join("outputs");
    let call = || {
        f.cmd()
            .env("TMPDIR", &scratch)
            .args(["tts", "test", "--text", "fixture"])
            .output()
            .unwrap()
    };
    // The silent fixture writes a known payload and records the requested path.
    f.patch(json!({"tts":"command","command_mode":"file","fallback_tts":null,"delete_after_play":true,
        "command":["/bin/sh","-c",r#"printf fixture > "$1" && printf '%s' "$1" > "$2""#,"fixture","{output}",note,"{text}"],"player":["/bin/sh","-c",r#"test -s "$1""#,"fixture","{output}"]}));
    let out = call();
    assert!(out.status.success(), "{out:?}");
    let path = || PathBuf::from(fs::read_to_string(&note).unwrap());
    assert!(path().starts_with(&scratch));
    assert_ne!(path().parent(), Some(scratch.as_path()));
    assert!(!path().parent().unwrap().exists());
    assert!(!f.home.join(".jarvis-line").exists());
    f.patch(json!({"delete_after_play":false,"temp_dir":kept}));
    assert!(call().status.success());
    assert!(path().starts_with(&kept));
    assert_eq!(fs::read(path()).unwrap(), b"fixture");
    assert!(f
        .cmd()
        .env("TMPDIR", &scratch)
        .args(["cleanup", "run", "--json"])
        .output()
        .unwrap()
        .status
        .success());
    f.query(&["cleanup", "run", "--json"]);
    assert!(path().is_file());
}

#[test]
fn snapshots_neither_overwrite_the_catalog_nor_reactivate_legacy_profiles() {
    let f = Fixture::legacy();
    let old = f.hooks.join("jarvis_line_profiles.json");
    let sample=br#"{"before":{"tts":"system","volume":0.2,"speech_enabled":false,"voice_library":{"obsolete":{"engine":"piper"}}}}"#;
    fs::write(&old, sample).unwrap();
    f.apply("migrate", &f.preview("migrate"));
    let library = json!({"current":{"engine":"piper","model":f.home.join("retained.onnx")}});
    f.patch(json!({"voice_library":library}));
    assert!(f
        .run(&["config", "profile", "use", "before"], b"")
        .status
        .success());
    let cfg = f.query(&["config", "get"]);
    assert_eq!(cfg["voice_library"], library);
    assert_eq!(cfg["volume"], 0.2);
    assert!(f
        .run(&["config", "profile", "save", "current"], b"")
        .status
        .success());
    let p = f.config.join("profiles.json");
    assert!(read_json(&p)["current"].get("voice_library").is_none());
    fs::rename(&p, f.config.join("set-aside")).unwrap();
    assert!(!f
        .run(&["config", "profile", "use", "before"], b"")
        .status
        .success());
    assert_eq!(fs::read(old).unwrap(), sample);
    assert_eq!(f.query(&["config", "get"])["voice_library"], library);
}

#[test]
fn malformed_or_conflicting_snapshots_block_a_switch_before_any_user_data_moves() {
    for conflict in [true, false] {
        let f = Fixture::legacy();
        let original = fs::read(f.file()).unwrap();
        let file = f.config.join("profiles.json");
        if conflict {
            fs::write(&file, br#"{"test":{"volume":0.4}}"#).unwrap();
            fs::write(
                f.hooks.join("jarvis_line_profiles.json"),
                br#"{"test":{"volume":0.6}}"#,
            )
            .unwrap();
        } else {
            fs::write(&file, b"{").unwrap();
        }
        assert!(!f
            .run(&["storage", "migrate", "--preview"], b"")
            .status
            .success());
        assert_eq!(fs::read(f.file()).unwrap(), original);
        assert!(!f.data.join("Backups").exists());
    }
}

// The synthetic command can outlive the interrupted CLI and its temporary home.
const LEASE_WAITER: &str = r#"
printf '%s' "$1" > "$2" || exit 1
remaining=$4
while [ -d "${3%/*}" ] && [ ! -f "$3" ]; do
    [ "$remaining" -gt 0 ] || exit 124
    remaining=$((remaining - 1))
    /bin/sleep 0.03 || exit 1
done
"#;

#[test]
fn lease_waiter_exits_when_its_directory_disappears_or_the_gate_never_opens() {
    use std::time::Duration;
    let poll = |ready: &mut dyn FnMut() -> bool| {
        (0..150).any(|_| {
            std::thread::sleep(Duration::from_millis(10));
            ready()
        })
    };
    for (remove_dir, limit) in [(true, "300"), (false, "3")] {
        let f = Fixture::new();
        let note = f._root.path().join("ready");
        let gate = f.home.join("release");
        let mut waiter = Command::new("/bin/sh")
            .args(["-c", LEASE_WAITER, "fixture", "started"])
            .arg(&note)
            .arg(&gate)
            .arg(limit)
            .spawn()
            .unwrap();
        let started = poll(&mut || note.is_file());
        if remove_dir {
            fs::remove_dir(&f.home).unwrap();
        }
        if !poll(&mut || waiter.try_wait().unwrap().is_some()) {
            // Release and reap even a regressed waiter before failing.
            fs::create_dir_all(&f.home).unwrap();
            fs::write(&gate, []).unwrap();
            if !poll(&mut || waiter.try_wait().unwrap().is_some()) {
                waiter.kill().unwrap();
            }
            waiter.wait().unwrap();
            panic!("lease waiter stayed alive (remove_dir={remove_dir})");
        }
        assert!(started);
        let expected = if remove_dir { 0 } else { 124 };
        assert_eq!(waiter.wait().unwrap().code(), Some(expected));
    }
}

#[test]
fn cleanup_uses_the_job_lease_and_leaves_other_audio_and_live_jobs_alone() {
    use std::time::{Duration, SystemTime};
    let f = Fixture::new();
    let scratch = f._root.path().join("system-temp");
    fs::create_dir(&scratch).unwrap();
    let note = f.home.join("job-output");
    let gate = f.home.join("release");
    f.patch(
        json!({"tts":"command","command_mode":"file","fallback_tts":null,"delete_after_play":true,
        "command":["/bin/sh","-c",LEASE_WAITER,
                     "fixture","{output}",note,gate,"300","{text}"],"player":["/usr/bin/true"]}),
    );
    let run = |op: &str| {
        let out = f
            .cmd()
            .env("TMPDIR", &scratch)
            .args(["cleanup", op, "--json"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        serde_json::from_slice::<Value>(&out.stdout).unwrap()["categories"]["generated_audio"]
            .clone()
    };
    let mut process = f
        .cmd()
        .env("TMPDIR", &scratch)
        .args(["tts", "test", "--text", "fixture"])
        .spawn()
        .unwrap();
    for _ in 0..180 {
        if note.metadata().is_ok_and(|m| m.len() > 0) {
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    let path = PathBuf::from(fs::read_to_string(&note).unwrap());
    let job = path.parent().unwrap();
    let old = SystemTime::now() - Duration::from_secs(700);
    let age = |p: &std::path::Path| fs::File::open(p).unwrap().set_modified(old).unwrap();
    let lease = job.join(".lease");
    if !lease.exists() {
        fs::write(&gate, []).unwrap();
        let _ = process.wait();
        panic!("untracked disposable directory");
    }
    age(&path);
    age(&lease);
    assert_eq!(run("run")["removed_files"], 0);
    assert!(path.is_file());
    // Interrupt only our isolated non-audio CLI, then release its silent child.
    process.kill().unwrap();
    let _ = process.wait();
    fs::write(gate, []).unwrap();
    let extra = job.join("personal.txt");
    fs::write(&extra, b"preserve").unwrap();
    assert_eq!(run("run")["removed_files"], 0);
    assert!(extra.is_file() && path.is_file());
    fs::remove_file(extra).unwrap();
    let link = job.join("unexpected");
    symlink(&note, &link).unwrap();
    assert_eq!(run("run")["removed_files"], 0);
    fs::remove_file(link).unwrap();
    assert_eq!(run("status")["eligible_files"], 1);
    assert!(path.is_file());
    assert_eq!(run("run")["removed_files"], 1);
    assert!(!job.exists());
    assert!(note.is_file());
}

#[test]
fn editing_legacy_inputs_requires_a_reviewed_transition_and_never_redirects_them() {
    for filename in ["jarvis_line_config.json", "kokoro_tts_config.json"] {
        let f = Fixture::new();
        fs::create_dir_all(&f.hooks).unwrap();
        let config = f.hooks.join(filename);
        let before = br#"{"tts":"system","volume":0.61,"speech_enabled":false}"#;
        fs::write(&config, before).unwrap();
        let snapshots = f.hooks.join("jarvis_line_profiles.json");
        let original = br#"{"work":{"volume":0.32}}"#;
        fs::write(&snapshots, original).unwrap();
        let active = || f.query(&["storage", "paths", "--json"])["active_config"].clone();
        assert_eq!(active(), json!(config));
        for args in [
            &["config", "patch"][..],
            &["config", "profile", "save", "work"],
            &["migrate-config", "--remove-legacy"],
        ] {
            assert!(!f.run(args, br#"{"volume":0.2}"#).status.success());
            assert!(!f.file().exists());
            assert!(!f.config.join("profiles.json").exists());
        }
        for agent in ["codex", "claude", "antigravity"] {
            for action in ["install", "uninstall"] {
                let o = f.run(&[action, agent], b"");
                assert!(!o.status.success(), "{action} {agent}: {o:?}");
                for path in [
                    ".codex/hooks.json",
                    ".codex/config.toml",
                    ".claude/settings.json",
                    ".gemini/config/hooks.json",
                ] {
                    assert!(
                        !f.home.join(path).exists(),
                        "{action} {agent} touched {path}"
                    );
                }
                assert_eq!(fs::read(&config).unwrap(), before);
                assert!(!f.file().exists());
            }
        }
        f.apply("migrate", &f.preview("migrate"));
        assert_eq!(active(), json!(f.file()));
        f.patch(json!({"volume":0.25}));
        assert_eq!(fs::read(&config).unwrap(), before);
        assert!(!config.is_symlink());
        assert_eq!(fs::read(snapshots).unwrap(), original);
        assert_eq!(read_json(&f.file())["volume"], 0.25);
    }
}

#[test]
fn recorded_profiles_must_match_before_use_edit_or_transition() {
    for missing in [false, true] {
        let f = Fixture::legacy();
        assert!(f
            .run(&["config", "profile", "save", "original"], b"")
            .status
            .success());
        let profiles = f.config.join("profiles.json");
        let marker = f.config.join(".app-owned-settings.json");
        let settings = fs::read(f.file()).unwrap();
        let owner = fs::read(&marker).unwrap();
        fs::rename(&profiles, f.home.join("safe")).unwrap();
        if !missing {
            fs::write(&profiles, br#"{"original":{"tts":"system","volume":0.1}}"#).unwrap();
        }
        let before = fs::read(&profiles).ok();
        for args in [
            &["storage", "migrate", "--preview"][..],
            &["config", "profile", "use", "original"],
            &["config", "profile", "save", "new"],
        ] {
            assert!(!f.run(args, b"").status.success(), "{missing:?} {args:?}");
            assert_eq!(fs::read(f.file()).unwrap(), settings);
            assert_eq!(fs::read(&marker).unwrap(), owner);
            assert_eq!(fs::read(&profiles).ok(), before);
        }
    }
}

#[test]
fn only_private_expired_writes_in_runtime_and_logs_are_cleanup_candidates() {
    use std::time::{Duration, SystemTime};
    let f = Fixture::new();
    f.patch(json!({"speech_enabled":false}));
    let old = SystemTime::now() - Duration::from_secs(3700);
    let mut keep = Vec::new();
    let mut remove = Vec::new();
    for dir in [
        f.runtime(),
        f.logs.clone(),
        f.config.clone(),
        f.cache.clone(),
        f.data.join("Voices"),
        f.data.join("Backups"),
        f.hooks.clone(),
    ] {
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join(".jl-write-91c430491a154da2bf3b766e0260ba28.tmp");
        use std::os::unix::fs::PermissionsExt;
        let expired = fs::File::create(&file).unwrap();
        expired
            .set_permissions(fs::Permissions::from_mode(0o600))
            .unwrap();
        expired.set_modified(old).unwrap();
        if dir == f.logs || dir == f.runtime() {
            remove.push(file)
        } else {
            keep.push(file)
        }
    }
    for name in [
        ".jarvis_line_config.json.user.tmp",
        ".jl-write-mine.tmp",
        "notes.tmp",
        "config.json",
        ".jl-write-91c430491a154da2bf3b766e0260ba2Z.tmp",
    ] {
        let file = f.runtime().join(name);
        let created = fs::File::create(&file).unwrap();
        if !name.ends_with("Z.tmp") {
            created.set_modified(old).unwrap()
        }
        keep.push(file);
    }
    let alias = f
        .logs
        .join(".jl-write-aa100911321fe01788310efbaf6559d8.tmp");
    fs::hard_link(&keep[0], &alias).unwrap();
    keep.push(alias);
    let symlink_path = f
        .runtime()
        .join(".jl-write-33801faaba261428f1a438ebafbb8822.tmp");
    symlink(&keep[0], &symlink_path).unwrap();
    keep.push(symlink_path);
    let before = f.query(&["cleanup", "status", "--json"]);
    assert_eq!(before["categories"]["runtime_temp"]["eligible_files"], 2);
    assert!(remove.iter().all(|file| file.exists()));
    let after = f.query(&["cleanup", "run", "--json"]);
    assert_eq!(after["categories"]["runtime_temp"]["removed_files"], 2);
    assert!(remove.iter().all(|file| !file.exists()));
    assert!(keep.iter().all(|file| file.exists()));
}

#[test]
fn a_private_job_never_recursively_removes_files_from_a_custom_command() {
    let f = Fixture::new();
    let temp = f._root.path().join("temp");
    fs::create_dir(&temp).unwrap();
    let note = f.home.join("path");
    f.patch(json!({"tts":"command","command_mode":"file","fallback_tts":null,"delete_after_play":true,
        "command":["/bin/sh","-c",r#"printf fixture > "$1"; printf '%s' "$1" > "$2"; printf keep > "$1.note""#,"fixture","{output}",note,"{text}"],"player":["/bin/sh","-c",r#"test -s "$1""#,"fixture","{output}"]}));
    let out = f
        .cmd()
        .env("TMPDIR", &temp)
        .args(["tts", "test", "--text", "fixture"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let path = fs::read_to_string(&note).unwrap();
    assert!(!PathBuf::from(&path).exists());
    assert_eq!(fs::read(format!("{path}.note")).unwrap(), b"keep");
}

#[test]
fn migration_refuses_shared_backup_and_runtime_destinations_without_chmod() {
    use std::os::unix::fs::PermissionsExt;
    for shared in ["backup", "runtime"] {
        let f = Fixture::legacy();
        let dir = if shared == "backup" {
            f.data.join("Backups")
        } else {
            f.runtime()
        };
        fs::create_dir_all(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        let before = fs::read(f.file()).unwrap();
        let preview = f.run(&["storage", "migrate", "--preview"], b"");
        assert!(!preview.status.success(), "{shared}");
        assert_eq!(fs::read(f.file()).unwrap(), before);
        assert_eq!(
            fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o755
        );
        assert_eq!(fs::read_dir(dir).unwrap().count(), 0);
    }
}
