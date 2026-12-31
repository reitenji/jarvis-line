#![cfg(target_os = "macos")]

use serde_json::{json, Value};
use std::{
    fs,
    os::unix::fs::{symlink, MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    process::{Command, Output},
};

const CLI: &str = env!("CARGO_BIN_EXE_jarvis-line");
const SUPPORT: &str = "Library/Application Support/Jarvis Line";

fn run(bin: &Path, home: &Path, args: &[&str]) -> Output {
    Command::new(bin)
        .env_clear()
        .env("HOME", home)
        .env("PATH", "")
        .args(args)
        .output()
        .unwrap()
}
fn successful_json(out: Output) -> Value {
    assert!(out.status.success(), "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}
fn stage(runtime: &Path) -> PathBuf {
    let cli = runtime.join("bin/jarvis-line");
    fs::create_dir_all(cli.parent().unwrap()).unwrap();
    fs::copy(CLI, &cli).unwrap();
    cli
}
fn marked(dir: &Path, label: &str) {
    fs::create_dir(dir).unwrap();
    let st = dir.metadata().unwrap();
    fs::write(
        dir.join(".jarvis-line-owned"),
        format!("jarvis-line:1:{label}:{}:{}\n", st.dev(), st.ino()),
    )
    .unwrap();
}

#[test]
fn external_model_checks_refuse_unsafe_paths_before_selection() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let home = base.join("home");
    let runtime = base.join("runtime");
    let cli = stage(&runtime);
    for name in [
        "lib/libonnxruntime.dylib",
        "lib/libespeak-ng.dylib",
        "share/espeak-ng-data/phondata",
    ] {
        let p = runtime.join(name);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, b"").unwrap();
    }
    let support = home.join(SUPPORT);
    fs::create_dir_all(&support).unwrap();
    let path = home.join("model.onnx");
    let bank = home.join("voices.bin");
    let config = support.join("config.json");
    let original = json!({"tts":"system","model_path":path,"voices_path":bank}).to_string();
    fs::write(&config, &original).unwrap();
    fs::write(bank, b"not a style bank").unwrap();
    let outside = base.join("outside");
    fs::write(&outside, b"not an ONNX model").unwrap();
    let rejects = || {
        for args in [&["kokoro", "status"][..], &["tts", "use", "kokoro"]] {
            let o = run(&cli, &home, args);
            assert_eq!(o.status.code(), Some(1), "{o:?}");
            assert!(!String::from_utf8_lossy(&o.stderr).contains("Missing bundled"));
        }
        assert_eq!(fs::read_to_string(&config).unwrap(), original);
    };
    symlink(&outside, &path).unwrap();
    rejects();
    fs::remove_file(&path).unwrap();
    fs::hard_link(outside, &path).unwrap();
    rejects();
    fs::remove_file(&path).unwrap();
    fs::write(&path, b"model").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o666)).unwrap();
    rejects();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(
        run(&cli, &home, &["tts", "use", "kokoro"]).status.code(),
        Some(1)
    );
    assert_eq!(fs::read_to_string(config).unwrap(), original);
}

#[test]
fn voice_cli_preserves_unowned_files_and_round_trips_the_gui_inventory() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let cmd = |args: &[&str]| run(Path::new(CLI), home, args);
    let inventory = successful_json(cmd(&["voice", "list", "--json"]));
    let models = inventory["models"].as_array().unwrap();
    assert_eq!(
        models
            .iter()
            .map(|m| m["id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["kokoro", "piper"]
    );
    assert!(models.iter().all(|m| m["installed"] == false));
    for args in [["piper", "install"], ["kokoro", "download"]] {
        assert_eq!(cmd(&args).status.code(), Some(2));
    }
    assert!(!home.join("Library").exists());
    assert!(
        String::from_utf8_lossy(&cmd(&["tts", "capabilities", "piper"]).stdout)
            .contains("supports:")
    );
    let voices = home.join(SUPPORT).join("Voices");
    let piper = voices.join("Piper");
    fs::create_dir_all(&piper).unwrap();
    let personal = piper.join("personal");
    fs::write(&personal, b"mine").unwrap();
    assert!(!cmd(&["voice", "uninstall", "piper", "--yes", "--json"])
        .status
        .success());
    let kokoro = voices.join("Kokoro");
    symlink(&piper, &kokoro).unwrap();
    assert!(!cmd(&["kokoro", "download", "--accept-license", "--force"])
        .status
        .success());
    assert!(kokoro.is_symlink());
    fs::remove_file(&kokoro).unwrap();
    marked(&kokoro, "Kokoro");
    marked(&kokoro.join("models"), "kokoro/models");
    marked(&kokoro.join("venv"), "kokoro/venv");
    let unknown = kokoro.join("venv/personal");
    fs::write(&unknown, b"mine").unwrap();
    // The fresh Kokoro preset now points to the installed directory. Never remove an active pair.
    let uninstall = ["voice", "uninstall", "kokoro", "--yes", "--json"];
    assert!(!cmd(&uninstall).status.success());
    assert!(kokoro.join("models").exists());
    fs::write(
        home.join(SUPPORT).join("config.json"),
        br#"{"tts":"system"}"#,
    )
    .unwrap();
    let result = successful_json(cmd(&uninstall));
    assert!(result["detail"].as_str().unwrap().contains("preserved"));
    assert!(!kokoro.join("models").exists());
    for p in [personal, unknown] {
        assert_eq!(fs::read(p).unwrap(), b"mine");
    }
}

#[test]
fn signed_app_uninstall_preserves_unowned_models_settings_and_neighbors() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let home = base.join("home");
    let app = base.join("Fixture.app");
    let contents = app.join("Contents");
    let runtime = contents.join("Resources/runtime");
    let cli = stage(&runtime);
    fs::write(runtime.join(".jarvis-line-bundled"), b"").unwrap();
    fs::create_dir(contents.join("MacOS")).unwrap();
    fs::copy("/usr/bin/true", contents.join("MacOS/Fixture")).unwrap();
    fs::write(
        contents.join("Info.plist"),
        r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>dev.jarvisline.manager</string>
<key>CFBundleExecutable</key><string>Fixture</string>
<key>CFBundleVersion</key><string>1</string>
<key>CFBundlePackageType</key><string>APPL</string></dict></plist>"#,
    )
    .unwrap();
    let signed = Command::new("/usr/bin/codesign")
        .args(["--force", "--sign", "-"])
        .arg(app)
        .output()
        .unwrap();
    assert!(signed.status.success(), "{signed:?}");
    let support = home.join(SUPPORT);
    let voices = support.join("Voices");
    let piper = voices.join("Piper");
    fs::create_dir_all(&piper).unwrap();
    let mine = piper.join("personal");
    fs::write(&mine, b"not an owned voice").unwrap();
    let kok = voices.join("Kokoro");
    marked(&kok, "Kokoro");
    marked(&kok.join("models"), "kokoro/models");
    let config = support.join("config.json");
    let original = br#"{"tts":"system","preserve":"user config"}"#;
    fs::write(&config, original).unwrap();
    let neighbor = support.join("user-file");
    fs::write(&neighbor, b"keep").unwrap();
    let mut args = vec!["voice", "uninstall-app", "--yes", "--json", "--keep-voices"];
    assert_eq!(successful_json(run(&cli, &home, &args))["ok"], true);
    assert!(kok.exists());
    args.pop();
    assert_eq!(successful_json(run(&cli, &home, &args))["ok"], true);
    assert!(
        kok.exists(),
        "Uninstall keeps downloads unless explicitly requested"
    );
    let custom = voices.join("Custom");
    fs::create_dir_all(&custom).unwrap();
    fs::write(custom.join("personal"), b"never removed").unwrap();
    args.push("--remove-voices");
    assert_eq!(successful_json(run(&cli, &home, &args))["ok"], true);
    assert!(!kok.exists());
    assert_eq!(fs::read(custom.join("personal")).unwrap(), b"never removed");
    assert_eq!(fs::read(mine).unwrap(), b"not an owned voice");
    assert_eq!(fs::read(config).unwrap(), original);
    assert_eq!(fs::read(neighbor).unwrap(), b"keep");

    let secondary = base.join("second");
    fs::create_dir(&secondary).unwrap();
    let input = base.join("settings-input");
    fs::write(
        &input,
        br#"{"tts":"system","speech_enabled":false,"volume":0.74}"#,
    )
    .unwrap();
    let patch = Command::new(&cli)
        .env_clear()
        .env("HOME", &secondary)
        .args(["config", "patch"])
        .stdin(fs::File::open(&input).unwrap())
        .output()
        .unwrap();
    assert!(patch.status.success(), "{patch:?}");
    let folder = secondary.join(SUPPORT);
    let docs =
        || ["config.json", ".app-owned-settings.json"].map(|n| fs::read(folder.join(n)).unwrap());
    let before = docs();
    assert_eq!(successful_json(run(&cli, &secondary, &args))["ok"], true);
    assert_eq!(
        docs(),
        before,
        "Removing unused downloads must preserve settings"
    );
}
