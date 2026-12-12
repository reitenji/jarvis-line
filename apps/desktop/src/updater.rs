//! A manual update uses only the public, stable Jarvis Line release. The user
//! confirms the version before we fetch its asset and verify its GitHub digest.
use semver::Version;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::Read,
    path::Path,
    process::{Command, Stdio},
};
#[cfg(windows)]
use std::{os::windows::process::CommandExt, path::PathBuf};

type Outcome<T> = Result<T, String>;
const CURRENT: &str = env!("CARGO_PKG_VERSION");
const API: &str = "https://api.github.com/repos/reitenji/jarvis-line/releases/latest";
const ORIGIN: &str = "https://github.com/reitenji/jarvis-line/releases/download";
const LIMIT: u64 = 256 * 1024 * 1024;

pub fn newer(tag: &str) -> bool {
    Version::parse(tag).is_ok_and(|v| {
        v.pre.is_empty() && v.build.is_empty() && v > Version::parse(CURRENT).unwrap()
    })
}

fn artifact(release: &Value, chosen: &str, file: &str) -> Outcome<(u64, String)> {
    if !newer(chosen)
        || release["tag_name"] != format!("v{chosen}")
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
        || asset["browser_download_url"] != format!("{ORIGIN}/v{chosen}/{file}")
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
    let data = curl("15", 512 * 1024)?
        .arg(API)
        .output()
        .map_err(|e| e.to_string())?;
    if !data.status.success() {
        return Err("Could not check GitHub. Check your connection and try again.".into());
    }
    serde_json::from_slice(&data.stdout).map_err(|_| "Invalid release response.".into())
}

pub fn check() -> Outcome<Value> {
    let release = metadata()?;
    let tag = release["tag_name"]
        .as_str()
        .and_then(|s| s.strip_prefix('v'))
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
        .arg(format!("{ORIGIN}/v{chosen}/{file}"))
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
    let installed = env::var_os("LOCALAPPDATA")
        .map(|root| PathBuf::from(root).join("Programs/Jarvis Line/JarvisLine.exe"));
    match (installed, env::current_exe()) {
        (Some(a), Ok(b))
            if a.to_string_lossy()
                .eq_ignore_ascii_case(&b.to_string_lossy()) =>
        {
            MSI
        }
        _ => ZIP,
    }
}

pub fn instructions() -> &'static str {
    #[cfg(windows)]
    if package() == MSI {
        return "After verification, listening will pause and Jarvis Line will close. Finish Windows Setup, then reopen Jarvis Line and resume listening. Your settings stay in place.";
    }
    #[cfg(windows)]
    {
        "Disconnect direct hooks in this copy before updating. After verification, listening pauses and the new copy opens in a separate folder. Reconnect hooks there and resume listening."
    }
    #[cfg(target_os = "macos")]
    {
        "After verification, listening will pause. Jarvis Line will replace this app and reopen. Resume listening in the new version. Your settings stay in place."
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
    use std::io;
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
    for file in ["JarvisLine.exe", "bin/jarvis-line.exe"] {
        if !root.join(file).is_file() {
            return Err("Incomplete portable package.".into());
        }
    }
    Ok(())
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
        extract(path, staging.path())?;
        pause()?;
        fs::rename(staging.path(), &dest).map_err(|e| e.to_string())?;
        Command::new(dest.join("JarvisLine.exe"))
            .current_dir(dest)
            .spawn()
            .map_err(|e| e.to_string())?;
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
    let backup = staging.path().join("Previous.app");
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
    pause()?;
    fs::rename(old, &backup).map_err(|e| e.to_string())?;
    // Retain the backup if a rollback itself fails.
    let stage = staging.keep();
    let replace = fs::rename(&app, old)
        .map_err(|e| e.to_string())
        .and_then(|_| {
            // Launch the verified executable directly. Launch Services would
            // otherwise try to re-activate the still-running old instance.
            let opened = Command::new(old.join("Contents/MacOS/JarvisLine"))
                .current_dir(parent)
                .spawn()
                .map(|_| ())
                .map_err(|e| e.to_string());
            if opened.is_err() {
                fs::rename(old, &app).map_err(|e| e.to_string())?;
            }
            opened
        });
    if replace.is_err() {
        fs::rename(&backup, old)
            .map_err(|_| format!("The previous app was preserved in {}.", stage.display()))?;
    }
    let _ = fs::remove_dir_all(&stage);
    replace?;
    Ok(json!({"started":true}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
            "browser_download_url":format!("https://github.com/reitenji/jarvis-line/releases/download/v{tag}/{file}"),
            "digest":format!("sha256:{digest}")});
        let mut release =
            json!({"tag_name":"v100.0.0","draft":false,"prerelease":false,"assets":[asset]});
        assert_eq!(artifact(&release, tag, file), Ok((85, digest)));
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
