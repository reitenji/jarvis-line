#![cfg(unix)]
use std::{
    fs,
    os::unix::fs::{symlink, PermissionsExt},
    path::Path,
    process::{Command, Output},
};

fn run(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_jarvis-line"))
        .args(args)
        .current_dir(home)
        .env_clear()
        .env("PATH", home)
        .env("HOME", home)
        .env("CODEX_HOME", home.join(".codex"))
        .output()
        .unwrap()
}

#[test]
fn relocated_cli_has_no_interpreter_fallback() {
    let t = tempfile::tempdir().unwrap();
    let h = t.path();
    let bin = h.join(if cfg!(target_os = "macos") {
        "Relocated App.app/Contents/Resources/runtime/bin"
    } else {
        "Relocated Archive/bin"
    });
    fs::create_dir_all(&bin).unwrap();
    let cli = bin.join("jarvis-line");
    fs::copy(env!("CARGO_BIN_EXE_jarvis-line"), &cli).unwrap();
    for name in ["python", "python3", "python3.11"] {
        let p = bin.join(name);
        fs::write(&p, "#!/bin/sh\ntouch \"$HOME/interpreter-used\"\nexit 97\n").unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o700)).unwrap();
    }
    for args in [
        &["-V"][..],
        &["--help"],
        &["config", "contract"],
        &["queue", "status"],
        &["instructions", "print", "claude", "--language", "French"],
        &["setup", "inspect", "--json"],
    ] {
        let r = Command::new(&cli)
            .env_clear()
            .env("HOME", h)
            .env("PATH", &bin)
            .args(args)
            .output()
            .unwrap();
        assert!(r.status.success(), "{args:?}: {r:?}");
    }
    assert!(!h.join("interpreter-used").exists());
}

#[test]
fn instructions_are_manual_unless_requested_and_updates_are_scoped() {
    let t = tempfile::tempdir().unwrap();
    let h = t.path();
    let f = h.join("AGENTS.md");
    let print = run(h, &["instructions", "print", "--language", "Turkish"]);
    assert!(print.status.success());
    assert!(String::from_utf8(print.stdout).unwrap().contains("Turkish"));
    assert!(!f.exists());
    fs::write(&f, b"User notes\r\n").unwrap();
    fs::set_permissions(&f, fs::Permissions::from_mode(0o640)).unwrap();
    for _ in 0..2 {
        assert!(run(h, &["instructions", "install", "--no-sync-config"])
            .status
            .success());
    }
    assert!(run(
        h,
        &[
            "instructions",
            "install",
            "--no-sync-config",
            "--replace",
            "--language",
            "Dutch"
        ]
    )
    .status
    .success());
    let text = fs::read_to_string(&f).unwrap();
    assert!(text.starts_with("User notes\r\n"));
    assert_eq!(text.matches("<!-- jarvis-line:begin -->").count(), 1);
    assert!(text.contains("Dutch"));
    assert!(!text.replace("\r\n", "").contains('\n'));
    assert_eq!(
        fs::metadata(&f).unwrap().permissions().mode() & 0o777,
        0o640
    );
    assert!(run(h, &["instructions", "doctor"]).status.success());
    symlink(&f, h.join("link")).unwrap();
    assert!(!run(
        h,
        &[
            "instructions",
            "install",
            "--no-sync-config",
            "--replace",
            "--path",
            "link"
        ]
    )
    .status
    .success());
    assert_eq!(fs::read_to_string(&f).unwrap(), text);
}

#[test]
fn native_profiles_restore_the_selected_settings() {
    let t = tempfile::tempdir().unwrap();
    let h = t.path();
    for args in [
        &["config", "set", "volume", "0.42"][..],
        &["config", "profile", "save", "quiet"],
        &["config", "prefix", "add", "Progress:"],
        &["config", "set", "volume", "0.2"],
        &["config", "profile", "use", "quiet"],
    ] {
        let out = run(h, args);
        assert!(out.status.success(), "{args:?}: {out:?}");
    }
    assert_eq!(run(h, &["config", "get", "volume"]).stdout, b"0.42\n");
    let prefixes = run(h, &["config", "prefix", "list"]);
    assert!(!String::from_utf8(prefixes.stdout)
        .unwrap()
        .contains("Progress:"));
    assert!(!run(h, &["config", "set", "volume", "4"]).status.success());
    assert!(!h.join("AGENTS.md").exists());
}

#[test]
fn invalid_args_do_not_succeed_or_reach_any_interpreter() {
    let t = tempfile::tempdir().unwrap();
    for args in [
        &["no-such-command"][..],
        &["plugin-hook", "Other"],
        &["plugin-hook", "SessionStart", "extra"],
        &["instructions", "print", "--language", "en"],
        &["instructions", "print", "--language", "English\nInjected"],
        &["tts", "render"],
    ] {
        assert!(!run(t.path(), args).status.success(), "{args:?}");
    }
}

#[test]
fn unchanged_instructions_preserve_the_selected_language() {
    let t = tempfile::tempdir().unwrap();
    let h = t.path();
    let installed = run(h, &["instructions", "install", "--language", "Turkish"]);
    assert!(installed.status.success(), "{installed:?}");
    let read = || run(h, &["config", "get", "line_language"]).stdout;
    let original = read();
    assert!(String::from_utf8_lossy(&original).contains("Turkish"));
    let contents = fs::read(h.join("AGENTS.md")).unwrap();
    assert!(run(h, &["instructions", "install"]).status.success());
    assert_eq!(contents, fs::read(h.join("AGENTS.md")).unwrap());
    assert_eq!(read(), original);
}

#[test]
fn instruction_sync_checks_config_first_and_preserves_implicit_language() {
    let dir = tempfile::tempdir().unwrap();
    let h = dir.path();
    let hooks = h.join(".codex/hooks");
    fs::create_dir_all(&hooks).unwrap();
    let cfg = hooks.join("jarvis_line_config.json");
    fs::write(&cfg, b"{").unwrap();
    for _ in 0..2 {
        assert!(!run(h, &["instructions", "install"]).status.success());
        assert!(!h.join("AGENTS.md").exists());
    }
    let clean = tempfile::tempdir().unwrap();
    let h = clean.path();
    assert!(run(h, &["config", "set", "line_language", "Turkish"])
        .status
        .success());
    assert!(run(h, &["instructions", "install"]).status.success());
    assert!(fs::read_to_string(h.join("AGENTS.md"))
        .unwrap()
        .contains("Turkish"));
    assert!(
        String::from_utf8_lossy(&run(h, &["config", "get", "line_language"]).stdout)
            .contains("Turkish")
    );
}
