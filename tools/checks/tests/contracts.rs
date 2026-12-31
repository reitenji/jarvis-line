use serde_json::Value;
use std::{fs, path::Path};

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
}
fn json(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

#[test]
fn plugin_registration_points_at_the_shipped_hooks_and_setup_skill() {
    let market = json(&root().join(".agents/plugins/marketplace.json"));
    let entry = &market["plugins"][0];
    let dir = root().join(entry["source"]["path"].as_str().unwrap());
    let manifest = json(&dir.join("plugin.json"));
    assert_eq!(manifest["name"], entry["name"]);
    let ext = &manifest["extensions"]["com.openai"];
    assert!(dir.join(ext["onboardingSkill"].as_str().unwrap()).is_file());
    let hooks = json(&dir.join(ext["hooks"].as_str().unwrap()));
    assert_eq!(hooks["hooks"].as_object().unwrap().len(), 2);
    for event in ["SessionStart", "PermissionRequest"] {
        let hook = &hooks["hooks"][event][0]["hooks"][0];
        assert_eq!(
            hook["commandWindows"],
            format!("& (Join-Path $env:PLUGIN_ROOT 'hooks/dispatch.ps1') {event}")
        );
        assert_eq!(
            hook["command"],
            format!("/bin/sh \"${{PLUGIN_ROOT}}/hooks/dispatch.sh\" {event}")
        );
    }
}

#[test]
fn external_workflow_actions_are_pinned_and_no_step_uses_the_old_cli() {
    for file in fs::read_dir(root().join(".github/workflows")).unwrap() {
        let file = file.unwrap().path();
        let workflow = fs::read_to_string(&file).unwrap();
        for line in workflow.lines() {
            let line = line.trim_start().trim_start_matches("- ");
            if let Some(action) = line.strip_prefix("uses: ") {
                let reference = action.split_whitespace().next().unwrap();
                if !reference.starts_with("./") {
                    let (_, sha) = reference.split_once('@').expect("unversioned action");
                    assert!(
                        sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit()),
                        "{reference}"
                    );
                }
            }
            assert!(
                ![
                    "actions/setup-python",
                    "python scripts/",
                    "python3 -",
                    "pip install",
                    "pytest"
                ]
                .iter()
                .any(|s| line.contains(s)),
                "obsolete workflow dependency: {file:?}"
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn shell_adapter_only_forwards_events_to_a_marked_runtime() {
    use std::{
        io::Write,
        os::unix::fs::PermissionsExt,
        process::{Command, Stdio},
    };
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let runtime = home.join("moved bundle");
    let bin = runtime.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let cli = bin.join("jarvis-line");
    fs::write(&cli, "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$HOME/args\"\n/bin/cat > \"$HOME/input\"\necho private >&2\nexit 37\n").unwrap();
    fs::set_permissions(&cli, fs::Permissions::from_mode(0o700)).unwrap();
    let fire = |event: &str| {
        let mut child = Command::new("/bin/sh")
            .arg(root().join("plugins/jarvis-line/hooks/dispatch.sh"))
            .arg(event)
            .env_clear()
            .env("HOME", home)
            .env("JARVIS_LINE_PLUGIN_CLI", &cli)
            .env("PATH", "")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let _ = child.stdin.take().unwrap().write_all(b"private fixture");
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success() && output.stdout.is_empty() && output.stderr.is_empty());
    };
    fire("SessionStart");
    assert!(!home.join("args").exists());
    fs::write(runtime.join(".jarvis-line-native-plugin-hook"), "").unwrap();
    fire("SessionStart");
    assert_eq!(
        fs::read_to_string(home.join("args")).unwrap(),
        "plugin-hook\nSessionStart\n"
    );
    assert_eq!(fs::read(home.join("input")).unwrap(), b"private fixture");
    fire("PermissionRequest");
    assert_eq!(
        fs::read_to_string(home.join("args")).unwrap(),
        "plugin-hook\nPermissionRequest\n"
    );
    assert_eq!(fs::read(home.join("input")).unwrap(), b"private fixture");
}

#[cfg(windows)]
#[test]
fn windows_adapter_only_dispatches_to_a_marked_runtime() {
    use std::{
        env,
        io::Write,
        path::PathBuf,
        process::{Command, Stdio},
    };

    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let local = home.join("Local App Data");
    let installed = local.join("Programs/Jarvis Line");
    let portable = home.join("Portable 'Jarvis' & Voice");
    let exe = |dir: &Path| dir.join("bin/jarvis-line.exe");
    let marker = |dir: &Path| dir.join(".jarvis-line-native-plugin-hook");
    let install_receipt = exe(&installed).with_extension("receipt");
    let portable_receipt = exe(&portable).with_extension("receipt");
    let fixture = home.join("fixture.exe");
    let compile = Command::new(env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
        .arg(root().join("tools/checks/tests/fixtures/windows_hook_cli.rs"))
        .arg("-o")
        .arg(&fixture)
        .output()
        .unwrap();
    assert!(
        compile.status.success(),
        "{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let source_plugin = root().join("plugins/jarvis-line");
    let plugin = home.join("Plugin 'with' spaces & punctuation");
    fs::create_dir_all(plugin.join("hooks")).unwrap();
    fs::copy(
        source_plugin.join("hooks/dispatch.ps1"),
        plugin.join("hooks/dispatch.ps1"),
    )
    .unwrap();
    let hooks = json(&source_plugin.join("hooks/hooks.json"));
    let powershell = PathBuf::from(env::var_os("SystemRoot").unwrap())
        .join("System32/WindowsPowerShell/v1.0/powershell.exe");
    let input = "{\"prompt\":\"İzin? café 🎧\"}\r\n".as_bytes();
    let fire = |event: &str, override_cli: Option<&Path>| {
        let command = hooks["hooks"][event][0]["hooks"][0]["commandWindows"]
            .as_str()
            .unwrap();
        // Some Windows hosts use a console encoding with a byte-order mark.
        let command =
            format!("[Console]::InputEncoding = [Text.UTF8Encoding]::new($true); {command}");
        let mut ps = Command::new(&powershell);
        ps.args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            &command,
        ])
        .current_dir(home)
        .env("PLUGIN_ROOT", &plugin)
        .env("USERPROFILE", home)
        .env("APPDATA", home)
        .env("LOCALAPPDATA", &local)
        .env_remove("JARVIS_LINE_PLUGIN_CLI");
        if let Some(path) = override_cli {
            ps.env("JARVIS_LINE_PLUGIN_CLI", path);
        }
        let mut child = ps
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input).unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(
            out.status.success() && out.stdout.is_empty() && out.stderr.is_empty(),
            "unexpected hook output: {out:?}"
        );
    };
    fire("SessionStart", None);
    fs::create_dir_all(installed.join("bin")).unwrap();
    fs::copy(&fixture, exe(&installed)).unwrap();
    fire("PermissionRequest", None);
    assert!(!install_receipt.exists(), "unmarked runtime was invoked");

    fs::write(marker(&installed), []).unwrap();
    fire("SessionStart", None);
    assert_eq!(
        fs::read(&install_receipt).unwrap(),
        [
            b"plugin-hook\n--if-unclaimed\nSessionStart\n\n".as_slice(),
            input
        ]
        .concat()
    );
    fs::remove_file(&install_receipt).unwrap();

    fs::create_dir_all(portable.join("bin")).unwrap();
    fs::copy(&fixture, exe(&portable)).unwrap();
    fs::write(marker(&portable), []).unwrap();
    let relative = exe(&portable).strip_prefix(home).unwrap().to_owned();
    fire("PermissionRequest", Some(&relative));
    assert!(
        !install_receipt.exists() && !portable_receipt.exists(),
        "relative override accepted or used default"
    );
    let missing = home.join("Missing/bin/jarvis-line.exe");
    fire("PermissionRequest", Some(&missing));
    assert!(!install_receipt.exists(), "missing override used default");

    fire("PermissionRequest", Some(&exe(&portable)));
    let expected = [
        b"plugin-hook\n--if-unclaimed\nPermissionRequest\n\n".as_slice(),
        input,
    ]
    .concat();
    assert_eq!(fs::read(&portable_receipt).unwrap(), expected);
    assert!(!install_receipt.exists());
}
