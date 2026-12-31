//! A manual update uses only the public, stable Jarvis Line release. The user
//! confirms the version before we fetch its asset and verify its GitHub digest.
use semver::Version;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{self, Read},
    path::Path,
    process::{Command, Stdio},
};
#[cfg(windows)]
use std::{os::windows::process::CommandExt, path::PathBuf};

type Outcome<T> = Result<T, String>;
const CURRENT: &str = env!("JARVIS_VERSION");
#[path = "../../../native/src/release_feed.rs"]
mod feed;
use feed::platform_release;
const PREFIX: &str = if cfg!(windows) {
    "windows-v"
} else {
    "macos-v"
};
const API: &str = "https://api.github.com/repos/reitenji/jarvis-line/releases?per_page=50";
const ORIGIN: &str = "https://github.com/reitenji/jarvis-line/releases/download";
const LIMIT: u64 = 256 * 1024 * 1024;

pub fn newer(tag: &str) -> bool {
    Version::parse(tag).is_ok_and(|v| {
        v.pre.is_empty() && v.build.is_empty() && v > Version::parse(CURRENT).unwrap()
    })
}

fn artifact(release: &Value, chosen: &str, file: &str) -> Outcome<(u64, String)> {
    if !newer(chosen)
        || release["tag_name"] != format!("{PREFIX}{chosen}")
        || release["draft"] != false
        || release["prerelease"] != false
    {
        return Err("The public release changed. Check for updates again.".into());
    }
    let mut items = release["assets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|asset| asset["name"] == file);
    let asset = items
        .next()
        .ok_or("The package is not available yet. Please check again later.")?;
    if items.next().is_some()
        || asset["state"] != "uploaded"
        || asset["browser_download_url"] != format!("{ORIGIN}/{PREFIX}{chosen}/{file}")
    {
        return Err("Unexpected release asset.".into());
    }
    let size = asset["size"]
        .as_u64()
        .filter(|n| (1..=LIMIT).contains(n))
        .ok_or("Invalid package size.")?;
    let hash = asset["digest"]
        .as_str()
        .and_then(|s| s.strip_prefix("sha256:"))
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or("The package has no verifiable digest.")?;
    Ok((size, hash.to_ascii_lowercase()))
}

#[cfg(windows)]
fn system(tool: &str) -> Outcome<Command> {
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
    let mut dir = [0u16; 512];
    // SAFETY: the buffer is writable and the given size is in UTF-16 code units.
    let count = unsafe { GetSystemDirectoryW(dir.as_mut_ptr(), dir.len() as u32) } as usize;
    if count == 0 || count >= dir.len() {
        return Err("Cannot locate Windows system tools.".into());
    }
    let path = PathBuf::from(String::from_utf16_lossy(&dir[..count]));
    let mut c = Command::new(path.join(tool));
    c.creation_flags(0x08000000);
    Ok(c)
}

fn curl(seconds: &str, size: u64) -> Outcome<Command> {
    #[cfg(windows)]
    let mut cmd = system("curl.exe")?;
    #[cfg(target_os = "macos")]
    let mut cmd = Command::new("/usr/bin/curl");
    cmd.args([
        "--disable",
        "--fail",
        "--silent",
        "--location",
        "--max-redirs",
        "5",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--max-time",
        seconds,
        "--max-filesize",
        &size.to_string(),
        "--user-agent",
        "Jarvis-Line-Desktop",
    ])
    .stdin(Stdio::null())
    .stderr(Stdio::null());
    Ok(cmd)
}

fn metadata() -> Outcome<Value> {
    let data = curl("15", 4 * 1024 * 1024)?
        .arg(API)
        .output()
        .map_err(|e| e.to_string())?;
    if !data.status.success() {
        return Err("Could not check GitHub. Check your connection and try again.".into());
    }
    let feed = serde_json::from_slice(&data.stdout).map_err(|_| "Invalid release response.")?;
    platform_release(&feed, PREFIX)
        .cloned()
        .ok_or_else(|| "No stable release found for this platform.".into())
}

pub fn check() -> Outcome<Value> {
    let release = metadata()?;
    let tag = release["tag_name"]
        .as_str()
        .and_then(|s| s.strip_prefix(PREFIX))
        .filter(|s| Version::parse(s).is_ok_and(|v| v.pre.is_empty() && v.build.is_empty()))
        .ok_or("Invalid release tag.")?;
    if release["prerelease"] != false || release["draft"] != false {
        return Err("No public stable release available.".into());
    }
    if newer(tag) {
        artifact(&release, tag, package())?;
    }
    Ok(json!({"latest":tag,"available":newer(tag)}))
}

fn verify(package: &Path, size: u64, hash: &str) -> Outcome<()> {
    let mut file = fs::File::open(package).map_err(|e| e.to_string())?;
    let mut digest = Sha256::new();
    let mut read = 0;
    let mut buf = [0u8; 65536];
    loop {
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        read += n as u64;
        if read > size {
            break;
        }
        digest.update(&buf[..n]);
    }
    let actual = digest
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    if read != size || actual != hash {
        return Err("The downloaded package failed verification. Nothing was installed.".into());
    }
    Ok(())
}

pub fn install(chosen: &str, pause: impl FnOnce() -> Outcome<()>) -> Outcome<Value> {
    let file = package();
    let (size, hash) = artifact(&metadata()?, chosen, file)?;
    let work = tempfile::Builder::new()
        .prefix("JarvisUpdate-")
        .tempdir()
        .map_err(|e| e.to_string())?;
    let path = work.path().join(file);
    let status = curl("180", size)?
        .arg("--output")
        .arg(&path)
        .arg(format!("{ORIGIN}/{PREFIX}{chosen}/{file}"))
        .status()
        .map_err(|e| e.to_string())?;
    if !status.success() {
        return Err("Download failed. Your installation is unchanged.".into());
    }
    verify(&path, size, &hash)?;
    install_package(work, &path, chosen, pause)
}

#[cfg(windows)]
const MSI: &str = "JarvisLine-Windows-x64-Setup.msi";
#[cfg(windows)]
const ZIP: &str = "JarvisLine-windows-x86_64.zip";
#[cfg(windows)]
fn package() -> &'static str {
    match (env::var_os("LOCALAPPDATA"), env::current_exe()) {
        (Some(root), Ok(exe)) => windows_package(Path::new(&root), &exe),
        _ => ZIP,
    }
}

#[cfg(windows)]
fn windows_package(root: &Path, exe: &Path) -> &'static str {
    // Compare path components. The joined suffix uses '/', while Windows
    // normally returns '\' and can include a verbatim drive prefix.
    fn normalized(path: &Path) -> Option<PathBuf> {
        let text = path.to_str()?.to_ascii_lowercase();
        if let Some(unc) = text.strip_prefix(r"\\?\unc\") {
            return Some(PathBuf::from(format!(r"\\{unc}")));
        }
        Some(PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text)))
    }
    let installed = root.join("Programs/Jarvis Line/JarvisLine.exe");
    if root.is_absolute()
        && normalized(&installed)
            .zip(normalized(exe))
            .is_some_and(|(a, b)| a == b)
    {
        MSI
    } else {
        ZIP
    }
}

fn validate_executables(root: &Path, required: &[&str]) -> Outcome<()> {
    for file in required {
        let usable = root.join(file).symlink_metadata().is_ok_and(|m| {
            #[cfg(target_os = "macos")]
            {
                use std::os::unix::fs::PermissionsExt;
                if m.permissions().mode() & 0o111 == 0 {
                    return false;
                }
            }
            m.is_file() && m.len() > 0
        });
        if !usable {
            return Err(format!("The update is missing a usable {file}."));
        }
    }
    Ok(())
}

pub fn instructions() -> &'static str {
    #[cfg(windows)]
    if package() == MSI {
        return "Finish Windows Setup and reopen Jarvis Line within 24 hours to restore the previous listening state. Your settings and voices stay in place.";
    }
    #[cfg(windows)]
    {
        "Disconnect direct hooks before updating. The new copy opens in a separate folder with the same listening state. Reconnect hooks there."
    }
    #[cfg(target_os = "macos")]
    {
        "Jarvis Line will verify the download, replace this app and reopen with the same listening state. Your settings and voices stay in place."
    }
}

#[cfg(windows)]
fn portable_entry(name: &str) -> Outcome<PathBuf> {
    let rest = name
        .strip_prefix("JarvisLine-windows-x86_64/")
        .ok_or("Unexpected package layout.")?;
    if rest.contains(['\\', ':', '\0']) || rest.split('/').any(|s| s.ends_with([' ', '.'])) {
        return Err("Unsafe package path.".into());
    }
    let path = Path::new(rest);
    if !path
        .components()
        .all(|c| matches!(c, std::path::Component::Normal(_)))
    {
        return Err("Unsafe package path.".into());
    }
    Ok(path.into())
}

#[cfg(windows)]
fn extract(path: &Path, root: &Path) -> Outcome<()> {
    let fail = |e: io::Error| e.to_string();
    let mut archive =
        zip::ZipArchive::new(fs::File::open(path).map_err(fail)?).map_err(|e| e.to_string())?;
    let mut remaining = LIMIT * 4;
    for i in 0..archive.len() {
        let mut item = archive.by_index(i).map_err(|e| e.to_string())?;
        let dest = root.join(portable_entry(&item.name().map_err(|e| e.to_string())?)?);
        if item.is_symlink() || item.enclosed_name().is_none() {
            return Err("Unsafe ZIP entry.".into());
        }
        if item.is_dir() {
            fs::create_dir_all(&dest).map_err(fail)?;
            continue;
        }
        let size = item.size();
        remaining = remaining.checked_sub(size).ok_or("Package too large.")?;
        fs::create_dir_all(dest.parent().ok_or("Missing ZIP directory.")?).map_err(fail)?;
        let mut out = fs::File::create_new(&dest).map_err(fail)?;
        if io::copy(&mut item.by_ref().take(size + 1), &mut out).map_err(fail)? != size {
            return Err("Unexpected ZIP entry size.".into());
        }
    }
    validate_executables(root, &["JarvisLine.exe", "bin/jarvis-line.exe"])
}

#[cfg(windows)]
fn publish(app: &Path, dest: &Path) -> io::Result<()> {
    // The portable installer always targets a fresh sibling directory.
    fs::rename(app, dest)
}

#[cfg(target_os = "macos")]
fn publish(app: &Path, dest: &Path) -> io::Result<()> {
    use std::{
        ffi::{CString, c_char, c_int, c_uint},
        os::unix::ffi::OsStrExt,
    };

    unsafe extern "C" {
        fn renamex_np(from: *const c_char, to: *const c_char, flags: c_uint) -> c_int;
    }
    const RENAME_SWAP: c_uint = 0x00000002;
    let from = CString::new(app.as_os_str().as_bytes())?;
    let to = CString::new(dest.as_os_str().as_bytes())?;
    // Exchange both bundles atomically on the same volume. A crash between
    // separate renames would leave the installed app path empty.
    // SAFETY: Both NUL-terminated path buffers live for the entire call.
    if unsafe { renamex_np(from.as_ptr(), to.as_ptr(), RENAME_SWAP) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

// A successful spawn does not guarantee that the platform loader or GPUI
// initialized. Keep the original staged through the first seconds of startup.
// MSI has its own transaction and runs outside this path.
fn launch_desktop(cmd: &mut Command) -> io::Result<()> {
    let mut child = cmd.spawn()?;
    for _ in 0..15 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        match child.try_wait() {
            Ok(Some(status)) => {
                return Err(io::Error::other(format!(
                    "The new app exited during startup ({status})."
                )));
            }
            Ok(None) => {}
            // An unknown process state cannot safely be treated as a dead app.
            Err(_) => return Ok(()),
        }
    }
    Ok(())
}

fn activate(
    mut staging: tempfile::TempDir,
    app: &Path,
    dest: &Path,
    launch: impl FnOnce() -> io::Result<()>,
) -> Outcome<()> {
    publish(app, dest).map_err(|e| format!("Could not put the update in place. {e}"))?;
    // Until launch or rollback succeeds, staging can hold the original Mac app.
    staging.disable_cleanup(cfg!(target_os = "macos"));
    let result = launch();
    if result.is_err()
        && let Err(error) = publish(dest, app)
    {
        #[cfg(target_os = "macos")]
        return Err(format!(
            "Could not restore the previous app. It is preserved at {}. {error}",
            app.display()
        ));
        #[cfg(windows)]
        return Err(format!(
            "Could not open the new copy. Move {} before retrying. {error}",
            dest.display()
        ));
    }
    staging.disable_cleanup(false);
    result
        .map_err(|e| format!("Could not open the update. The previous copy is still in place. {e}"))
}

#[cfg(windows)]
fn install_package(
    work: tempfile::TempDir,
    path: &Path,
    chosen: &str,
    pause: impl FnOnce() -> Outcome<()>,
) -> Outcome<Value> {
    if path.file_name().is_some_and(|s| s == MSI) {
        let mut cmd = system("msiexec.exe")?;
        pause()?;
        cmd.arg("/i")
            .arg(path)
            .arg("/norestart")
            .spawn()
            .map_err(|e| e.to_string())?;
        // Windows Installer still needs the downloaded file after this process exits.
        let _ = work.keep();
    } else {
        let exe = env::current_exe().map_err(|e| e.to_string())?;
        let parent = exe
            .parent()
            .and_then(Path::parent)
            .ok_or("Move the portable folder to a writable location.")?;
        let dest = parent.join(format!("JarvisLine-{chosen}-windows-x86_64"));
        if dest.try_exists().map_err(|e| e.to_string())? {
            return Err(
                "The new version folder already exists. Open that copy or move it first.".into(),
            );
        }
        let staging = tempfile::Builder::new()
            .prefix("JarvisUpdate-")
            .tempdir_in(parent)
            .map_err(|e| e.to_string())?;
        let app = staging.path().join("app");
        extract(path, &app)?;
        pause()?;
        activate(staging, &app, &dest, || {
            launch_desktop(Command::new(dest.join("JarvisLine.exe")).current_dir(&dest))
        })?;
    }
    Ok(json!({"started":true}))
}

#[cfg(target_os = "macos")]
fn package() -> &'static str {
    "JarvisLine-macOS.dmg"
}

#[cfg(target_os = "macos")]
fn install_package(
    work: tempfile::TempDir,
    path: &Path,
    chosen: &str,
    pause: impl FnOnce() -> Outcome<()>,
) -> Outcome<Value> {
    fn run(cmd: &mut Command) -> Outcome<()> {
        if cmd.output().map_err(|e| e.to_string())?.status.success() {
            Ok(())
        } else {
            Err("macOS could not stage or verify the update. Check the app location and permissions.".into())
        }
    }
    let exe = env::current_exe().map_err(|e| e.to_string())?;
    let old = exe
        .ancestors()
        .nth(3)
        .filter(|p| p.ends_with("Jarvis Line.app") && exe.ends_with("Contents/MacOS/JarvisLine"))
        .ok_or("Move Jarvis Line.app to Applications first.")?;
    let parent = old.parent().ok_or("Cannot locate Applications.")?;
    let staging = tempfile::Builder::new()
        .prefix(".JarvisUpdate-")
        .tempdir_in(parent)
        .map_err(|_| "Move Jarvis Line.app to a writable Applications folder first.")?;
    let app = staging.path().join("Jarvis Line.app");
    let mount = work.path().join("image");
    fs::create_dir(&mount).map_err(|e| e.to_string())?;
    run(Command::new("/usr/bin/hdiutil")
        .args(["attach", "-quiet", "-readonly", "-nobrowse", "-mountpoint"])
        .arg(&mount)
        .arg(path))?;
    let copied = run(Command::new("/usr/bin/ditto")
        .arg(mount.join("Jarvis Line.app"))
        .arg(&app));
    if let Err(e) = run(Command::new("/usr/bin/hdiutil").arg("detach").arg(&mount)) {
        // Never attempt to clean up a directory containing a mounted volume.
        let _ = work.keep();
        return Err(e);
    }
    copied?;
    run(Command::new("/usr/bin/codesign")
        .args([
            "--verify",
            "--deep",
            "--strict",
            "-R",
            r#"=identifier "dev.jarvisline.manager""#,
        ])
        .arg(&app))?;
    let version = Command::new("/usr/libexec/PlistBuddy")
        .args(["-c", "Print :CFBundleShortVersionString"])
        .arg(app.join("Contents/Info.plist"))
        .output()
        .map_err(|e| e.to_string())?;
    if !version.status.success() || String::from_utf8_lossy(&version.stdout).trim() != chosen {
        return Err("The app version does not match the release.".into());
    }
    validate_executables(
        &app,
        &[
            "Contents/MacOS/JarvisLine",
            "Contents/Resources/runtime/bin/jarvis-line",
            "Contents/Resources/runtime/bin/jarvis-play",
        ],
    )?;
    pause()?;
    activate(staging, &app, old, || {
        // Launch Services would re-activate the still-running old instance.
        launch_desktop(Command::new(old.join("Contents/MacOS/JarvisLine")).current_dir(parent))
    })?;
    Ok(json!({"started":true}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn early_exit_is_a_failed_launch_even_when_the_loader_succeeds() {
        let mut cmd = Command::new(env::current_exe().unwrap());
        cmd.arg("--list")
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        cmd.creation_flags(0x08000000);
        let err = launch_desktop(&mut cmd).unwrap_err();
        assert!(err.to_string().contains("exited during startup"));
    }

    #[test]
    fn failed_launch_rolls_back_and_allows_retry() {
        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("new version");
        #[cfg(target_os = "macos")]
        {
            fs::create_dir(&dest).unwrap();
            fs::write(dest.join("version"), "old").unwrap();
        }
        for fail in [true, false] {
            let staging = tempfile::tempdir_in(tmp.path()).unwrap();
            let app = staging.path().join("app");
            fs::create_dir(&app).unwrap();
            fs::write(app.join("version"), "new").unwrap();
            let result = activate(staging, &app, &dest, || {
                assert_eq!(fs::read_to_string(dest.join("version")).unwrap(), "new");
                #[cfg(target_os = "macos")]
                assert_eq!(fs::read_to_string(app.join("version")).unwrap(), "old");
                if fail {
                    Err(io::Error::other("launch failed"))
                } else {
                    Ok(())
                }
            });
            assert_eq!(result.is_err(), fail);
            assert!(!app.parent().unwrap().exists());
            #[cfg(windows)]
            assert_eq!(dest.exists(), !fail);
            #[cfg(target_os = "macos")]
            assert_eq!(
                fs::read_to_string(dest.join("version")).unwrap(),
                if fail { "old" } else { "new" }
            );
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn failed_swap_back_preserves_previous_app() {
        let tmp = tempfile::tempdir().unwrap();
        let staging = tempfile::tempdir_in(tmp.path()).unwrap();
        let app = staging.path().join("app");
        let dest = tmp.path().join("installed");
        fs::create_dir(&app).unwrap();
        fs::create_dir(&dest).unwrap();
        fs::write(dest.join("version"), "old").unwrap();
        let error = activate(staging, &app, &dest, || {
            fs::remove_dir(&dest)?;
            Err(io::Error::other("launch failed"))
        })
        .unwrap_err();
        assert!(error.contains(&app.display().to_string()));
        assert_eq!(fs::read_to_string(app.join("version")).unwrap(), "old");
    }

    #[cfg(windows)]
    #[test]
    fn never_replace_an_existing_portable_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let staging = tempfile::tempdir_in(tmp.path()).unwrap();
        let app = staging.path().join("app");
        let dest = tmp.path().join("existing");
        fs::create_dir(&app).unwrap();
        fs::create_dir(&dest).unwrap();
        fs::write(dest.join("version"), "original").unwrap();
        assert!(activate(staging, &app, &dest, || panic!("unexpected launch")).is_err());
        assert_eq!(
            fs::read_to_string(dest.join("version")).unwrap(),
            "original"
        );
    }

    #[cfg(windows)]
    #[test]
    fn select_msi_only_for_the_installer_location() {
        assert_eq!(
            windows_package(
                Path::new(r"\\server\Profiles\Local"),
                Path::new(r"\\?\UNC\server\Profiles\Local\Programs\Jarvis Line\JarvisLine.exe"),
            ),
            MSI
        );
        let local = Path::new(r"C:\Users\Test User\AppData\Local");
        for path in [
            r"C:\Users\Test User\AppData\Local\Programs\Jarvis Line\JarvisLine.exe",
            r"c:\users\Test User\AppData\Local\PROGRAMS/Jarvis Line\jarvisline.EXE",
            r"\\?\C:\Users\Test User\AppData\Local\Programs\Jarvis Line\JarvisLine.exe",
        ] {
            assert_eq!(windows_package(local, Path::new(path)), MSI, "{path}");
        }
        for path in [
            r"C:\Users\Test User\AppData\Local\Programs\Jarvis Line Portable\JarvisLine.exe",
            r"D:\Users\Test User\AppData\Local\Programs\Jarvis Line\JarvisLine.exe",
            r"C:\Users\Test User\AppData\Local\Programs\Jarvis Line\Other.exe",
        ] {
            assert_eq!(windows_package(local, Path::new(path)), ZIP, "{path}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn portable_zip_requires_nonempty_runtime_and_keeps_hidden_files() {
        use std::io::Write;
        use zip::{ZipWriter, write::SimpleFileOptions};
        for runtime in ["", "runtime"] {
            let tmp = tempfile::tempdir().unwrap();
            let archive = tmp.path().join(ZIP);
            let mut zip = ZipWriter::new(fs::File::create_new(&archive).unwrap());
            let options = SimpleFileOptions::default();
            zip.add_directory("JarvisLine-windows-x86_64/", options)
                .unwrap();
            let marker = ".jarvis-line-native-plugin-hook";
            for (file, data) in [
                ("JarvisLine.exe", "app"),
                ("bin/jarvis-line.exe", runtime),
                (marker, ""),
            ] {
                zip.start_file(format!("JarvisLine-windows-x86_64/{file}"), options)
                    .unwrap();
                zip.write_all(data.as_bytes()).unwrap();
            }
            zip.finish().unwrap();
            let output = tmp.path().join("extract");
            let result = extract(&archive, &output);
            assert_eq!(result.is_ok(), !runtime.is_empty(), "{result:?}");
            assert!(output.join(marker).is_file());
        }
    }

    #[test]
    fn platform_feed_skips_unrelated_unpublished_and_older_releases() {
        let item = |tag: &str| json!({"tag_name":tag,"draft":false,"prerelease":false});
        let mut draft = item("macos-v90.0.0");
        draft["draft"] = true.into();
        let mut preview = item("macos-v80.0.0");
        preview["prerelease"] = true.into();
        let feed = json!([
            item("windows-v99.0.0"),
            item("linux-v70.0.0"),
            draft,
            preview,
            item("macos-v3.1.0"),
            item("macos-v3.0.0"),
            item("macos-v4.0.0-rc.1"),
            item("v9.9.9"),
            item("macos-v3.0.1+dev")
        ]);
        assert_eq!(
            platform_release(&feed, "macos-v").unwrap()["tag_name"],
            "macos-v3.1.0"
        );
        assert_eq!(
            platform_release(&feed, "windows-v").unwrap()["tag_name"],
            "windows-v99.0.0"
        );
        assert!(platform_release(&json!([item("v1.4.0")]), "macos-v").is_none());
    }

    #[test]
    fn only_new_stable_semver_versions_can_install() {
        assert!(!newer(CURRENT));
        for tag in [
            "1.1.0",
            "1.2.0-dev.9",
            "900.0.1-rc.1",
            "9.0.0+build",
            "3.0.0/../../a",
            "v3.1.2",
        ] {
            assert!(!newer(tag));
        }
        assert!(newer("100.0.0"));
    }

    #[test]
    fn refuse_replaced_or_unverified_downloads() {
        let tag = "100.0.0";
        let file = "JarvisLine-Windows-x64-Setup.msi";
        let digest = "0".repeat(64);
        let asset = json!({"state":"uploaded","name":file,"size":85,
            "browser_download_url":format!("{ORIGIN}/{PREFIX}{tag}/{file}"),
            "digest":format!("sha256:{digest}")});
        let mut release = json!({"tag_name":format!("{PREFIX}100.0.0"),"draft":false,"prerelease":false,"assets":[asset]});
        assert_eq!(artifact(&release, tag, file), Ok((85, digest)));
        let mut duplicate = release.clone();
        duplicate["assets"]
            .as_array_mut()
            .unwrap()
            .push(release["assets"][0].clone());
        assert!(artifact(&duplicate, tag, file).is_err());
        assert!(artifact(&release, "100.0.1", file).is_err());
        for key in ["draft", "prerelease"] {
            release[key] = true.into();
            assert!(artifact(&release, tag, file).is_err());
            release[key] = false.into();
        }
        for (key, value) in [
            ("size", json!(0)),
            ("size", json!(999_999_999)),
            ("browser_download_url", json!("https://example.com/other")),
            ("digest", json!("sha256:")),
            ("state", json!("pending")),
        ] {
            let mut invalid = release.clone();
            invalid["assets"][0][key] = value;
            assert!(artifact(&invalid, tag, file).is_err());
        }
    }

    #[test]
    fn reject_wrong_size_and_wrong_hash() {
        let tmp = tempfile::NamedTempFile::new().unwrap();
        fs::write(tmp.path(), b"abc").unwrap();
        let digest = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert!(verify(tmp.path(), 3, digest).is_ok());
        assert!(verify(tmp.path(), 4, digest).is_err());
        fs::write(tmp.path(), b"abd").unwrap();
        assert!(verify(tmp.path(), 3, digest).is_err());
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "set JARVIS_TEST_PORTABLE_ZIP to the verified Windows ZIP"]
    fn extract_release_archive() {
        let archive =
            PathBuf::from(env::var_os("JARVIS_TEST_PORTABLE_ZIP").expect("portable package"));
        let stage = tempfile::tempdir().unwrap();
        extract(&archive, stage.path()).unwrap();
        assert!(
            stage
                .path()
                .join("codex-plugin/.agents/plugins/marketplace.json")
                .is_file()
        );
    }

    #[cfg(windows)]
    #[test]
    fn reject_unsafe_paths() {
        assert!(portable_entry("JarvisLine-windows-x86_64/bin/jarvis-line.exe").is_ok());
        for path in [
            "other/bin",
            "JarvisLine-windows-x86_64/../temp",
            "JarvisLine-windows-x86_64//bin",
            "JarvisLine-windows-x86_64/C:foo",
            "JarvisLine-windows-x86_64/dir\\escape",
        ] {
            assert!(portable_entry(path).is_err());
        }
    }
}
