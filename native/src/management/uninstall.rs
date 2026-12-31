use super::{fs::R, health, hooks, storage};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

fn bundle(bin: &Path) -> R<()> {
    let app = bin
        .ancestors()
        .nth(4)
        .ok_or("Run Uninstall from the signed macOS app.")?;
    if !cfg!(target_os = "macos")
        || !bin.is_absolute()
        || app.extension().is_none_or(|x| x != "app")
        || bin != app.join("Contents/Resources/runtime/bin")
        || !bin.parent().unwrap().join(".jarvis-line-bundled").is_file()
        || bin.canonicalize().map_err(|e| e.to_string())? != bin
    {
        return Err("Run Uninstall from the signed macOS app.".into());
    }
    let mut verify = Command::new("/usr/bin/codesign");
    verify
        .args([
            "--verify",
            "--strict",
            "-R",
            "=identifier \"dev.jarvisline.manager\"",
        ])
        .arg(app);
    hooks::success(verify, 30).map_err(|_| "Run Uninstall from the signed macOS app.".into())
}
fn executable(pid: i32) -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        extern "C" {
            fn proc_pidpath(pid: i32, buffer: *mut libc::c_void, buffersize: u32) -> i32;
        }
        let mut buf = [0u8; 4096];
        let len = unsafe { proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
        if len <= 0 {
            return None;
        }
        use std::os::unix::ffi::OsStrExt;
        Some(PathBuf::from(std::ffi::OsStr::from_bytes(
            &buf[..buf.iter().position(|x| *x == 0)?],
        )))
    }
    #[cfg(not(target_os = "macos"))]
    {
        std::fs::read_link(format!("/proc/{pid}/exe")).ok()
    }
}
fn ours(h: &Path, bin: &Path, key: &str, record: &Value) -> R<bool> {
    let Some(pid) = record["pid"]
        .as_i64()
        .and_then(|v| i32::try_from(v).ok())
        .filter(|&p| p > 0)
    else {
        return Ok(false);
    };
    if unsafe { libc::kill(pid, 0) } != 0 {
        if std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
            return Ok(false);
        }
        return Err("Cannot verify runtime ownership.".into());
    }
    let out = Command::new("/bin/ps")
        .args(["-ww", "-o", "command=", "-p", &pid.to_string()])
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err("Cannot verify runtime ownership. Retry.".into());
    }
    let line = String::from_utf8_lossy(&out.stdout);
    let line = line.trim();
    let runtime = bin.parent().ok_or("Invalid bundle")?;
    let package = runtime.join("lib/python3.11/site-packages/jarvis_line");
    let (mode, cmd, script, flags) = if key == "__watcher__" {
        (
            "supervisor",
            "watch-sessions",
            "watcher.py",
            " --watch-sessions",
        )
    } else {
        ("audio", "audio-worker", "audio_worker.py", "")
    };
    let cli = bin.join("jarvis-line");
    let identity = executable(pid);
    let native = line == format!("{} {cmd}", cli.display())
        && record["mode"] == mode
        && identity
            .as_ref()
            .is_some_and(|exe| cli.canonicalize().is_ok_and(|path| path == *exe));
    let legacy = [
        bin.join("python3"),
        storage::support(h).join("Voices/Kokoro/venv/bin/python"),
        h.join(".jarvis-line/tts/kokoro-venv/bin/python"),
    ]
    .into_iter()
    .any(|p| {
        line == format!(
            "{} -I -B {}{flags}",
            p.display(),
            package.join(script).display()
        ) && identity
            .as_ref()
            .is_some_and(|exe| p.canonicalize().is_ok_and(|path| path == *exe))
    });
    if !native && !legacy {
        if line.contains(&*runtime.to_string_lossy())
            || identity.as_ref().is_some_and(|p| p.starts_with(runtime))
        {
            return Err("Unrecognized app runtime. Stop it and retry.".into());
        }
        return Ok(false);
    }
    if !record["instance"].as_str().is_some_and(|s| {
        s.len() == 32
            && s.bytes()
                .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
    }) {
        return Err("Pre-upgrade app runtime is still active. Stop it and retry.".into());
    }
    Ok(true)
}
fn retire(h: &Path, bin: &Path) -> R<()> {
    let Some(folder) =
        crate::location::Dirs::at(h).folder(crate::location::Area::Runtime, false)?
    else {
        return Ok(());
    };
    let dir = folder.dir;
    if dir.read(health::STATE)?.is_none() {
        return Ok(());
    }
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        let lock = dir.lock_file(".jarvis_line.lock")?;
        let Some((b, _)) = dir.read(health::STATE)? else {
            return Ok(());
        };
        let mut s = storage::object(&b)?;
        let mut pending = false;
        let mut changed = false;
        for key in ["__watcher__", "__audio_worker__"] {
            if s[key].is_object() && ours(h, bin, key, &s[key])? {
                pending = true;
                if s[key]["retiring"] != true {
                    s[key]["retiring"] = true.into();
                    changed = true
                }
            }
        }
        if changed {
            dir.replace(health::STATE, &storage::bytes(&s))?
        }
        drop(lock);
        if !pending {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(
                "App runtime is finishing its current job. Retry Uninstall after it exits.".into(),
            );
        }
        std::thread::sleep(Duration::from_millis(150))
    }
}
pub(super) fn run(h: &Path, bin: &Path, flags: &[&str]) -> i32 {
    let mut done = vec![];
    let r = (|| -> R<()> {
        if !flags.contains(&"--yes") {
            return Err("Confirmation required: pass --yes.".into());
        }
        let keep = !flags.contains(&"--remove-voices");
        if !keep && flags.contains(&"--keep-voices") {
            return Err("Choose one download retention option.".into());
        }
        bundle(bin)?;
        storage::read(h, false)?;
        let count = super::claude::remove_for_uninstall(h, bin)?
            + super::antigravity::remove_for_uninstall(h, bin)?
            + hooks::edit(h, bin, false)?;
        done.push(format!("Disconnected {count} app hooks."));
        retire(h, bin)?;
        if !keep {
            done.extend(crate::voice_setup::remove_for_app()?);
        }
        done.push("Settings, backups and personal voices kept.".into());
        Ok(())
    })();
    let ok = r.is_ok();
    if let Err(e) = r {
        done.push(e)
    }
    let detail = done.join(" ");
    if flags.contains(&"--json") {
        println!("{}", json!({"version":1,"ok":ok,"detail":detail}))
    } else {
        println!("{detail}")
    }
    if ok {
        0
    } else {
        1
    }
}
