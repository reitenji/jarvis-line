use super::*;

pub fn marketplace(dir: &Path) -> Result<()> {
    let source = Path::new(ROOT);
    for section in [".agents/plugins/marketplace.json", "plugins/jarvis-line"] {
        for entry in WalkDir::new(source.join(section)) {
            let entry = entry?;
            if entry.file_type().is_dir() {
                continue;
            }
            let name = entry.path().strip_prefix(source)?;
            let delivered = dir.join(name);
            ensure!(
                fs::symlink_metadata(&delivered).is_ok_and(|m| m.is_file()),
                "missing marketplace file {}",
                name.display()
            );
            ensure!(
                fs::read(&delivered)? == fs::read(entry.path())?,
                "marketplace file differs: {}",
                name.display()
            );
        }
    }
    Ok(())
}

fn output(c: &mut Command) -> Result<String> {
    let (ok, out, err) = capture(c, &[], 60)?;
    ensure!(ok, "{:?} {:?}: {err} {out}", c.get_program(), c.get_args());
    Ok(out)
}

pub fn inspect(mount: &Path, plist: &Path) -> Result<()> {
    let app = mount.join("Jarvis Line.app");
    let mut count = 0;
    for entry in fs::read_dir(mount)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() && entry.path().extension() == Some("app".as_ref()) {
            count += 1;
        }
    }
    ensure!(
        count == 1 && app.is_dir(),
        "expected exactly one Jarvis Line.app"
    );
    output(
        Command::new("/usr/bin/codesign")
            .args(["--verify", "--deep", "--strict"])
            .arg(&app),
    )?;
    let runtime = app.join("Contents/Resources/runtime");
    ensure!(
        runtime.join("licenses/desktop/notices.zip").is_file(),
        "Missing GPUI notices"
    );
    output(
        Command::new("/usr/bin/lipo")
            .arg(app.join("Contents/MacOS/JarvisLine"))
            .args(["-verify_arch", "arm64"]),
    )?;
    marketplace(&runtime.join("codex-plugin"))?;
    for name in [".jarvis-line-bundled", ".jarvis-line-native-plugin-hook"] {
        ensure!(runtime.join(name).is_file(), "missing {name}");
    }
    let notices = fs::metadata(runtime.join("licenses/native/metadata.json"))?;
    ensure!(
        notices.is_file() && notices.len() > 0,
        "missing native license metadata"
    );
    let arch = output(Command::new("/usr/bin/uname").arg("-m"))?;
    let cli = runtime.join("bin/jarvis-line");
    for name in [
        "bin/jarvis-line",
        "bin/jarvis-play",
        "lib/libonnxruntime.dylib",
        "lib/libespeak-ng.dylib",
    ] {
        let file = runtime.join(name);
        output(
            Command::new("/usr/bin/lipo")
                .arg(&file)
                .args(["-verify_arch", arch.trim()]),
        )?;
        output(
            Command::new("/usr/bin/codesign")
                .args(["--verify", "--strict"])
                .arg(file),
        )?;
    }
    for entry in WalkDir::new(&runtime) {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_lowercase();
        ensure!(
            !super::portable::interpreter(&name),
            "interpreter content: {}",
            entry.path().display()
        );
    }
    ensure!(
        !output(Command::new("/usr/bin/otool").arg("-L").arg(&cli))?
            .to_lowercase()
            .contains("python"),
        "linked interpreter"
    );
    let version = output(
        Command::new("/usr/libexec/PlistBuddy")
            .args(["-c", "Print :CFBundleShortVersionString"])
            .arg(plist),
    )?;
    ensure!(
        Home::new(&cli)?.run(&["-V"], None)?.trim() == format!("jarvis-line {}", version.trim()),
        "CLI/app version mismatch"
    );
    let mut home = Home::new(&cli)?;
    home.system_path = true;
    setup::verify(&home)?;
    setup::sessions(&Home::new(&cli)?)?;
    let keys = [
        "JARVIS_TEST_KOKORO_MODEL",
        "JARVIS_TEST_KOKORO_VOICES",
        "JARVIS_TEST_PIPER_MODEL",
    ];
    if keys
        .iter()
        .any(|k| env::var_os(k).is_some_and(|p| !p.is_empty()))
    {
        let paths = keys.map(|k| {
            env::var_os(k)
                .filter(|x| !x.is_empty())
                .map(PathBuf::from)
                .with_context(|| format!("missing {k}"))
        });
        let [m, v, p] = paths;
        models::native(&Home::new(&cli)?, &m?, &v?, &p?)?;
    }
    Ok(())
}
