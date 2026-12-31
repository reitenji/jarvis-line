use super::*;
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub(super) fn install_hint() -> &'static str {
    if cfg!(target_os = "macos") {
        "Next: Update the app using the latest Jarvis Line DMG."
    } else {
        "Next: Stop the runtime and replace the full native archive for your platform from GitHub Releases."
    }
}

// Network helpers run without shell/config/credential helpers. Bound both their
// output and lifetime, including git's HTTPS child.
fn fetch(cmd: &mut Command) -> Option<Vec<u8>> {
    let mut child = cmd
        .current_dir("/")
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", "/var/empty")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ALLOW_PROTOCOL", "https")
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let result = (|| {
        let mut stream = child.stdout.take()?;
        let fd = stream.as_raw_fd();
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
            return None;
        }
        let stop = Instant::now() + Duration::from_secs(8);
        let mut out = Vec::new();
        let mut buf = [0; 8192];
        while Instant::now() < stop {
            match stream.read(&mut buf) {
                Ok(0) => {
                    if let Some(s) = child.try_wait().ok()? {
                        return s.success().then_some(out);
                    }
                }
                Ok(n) => {
                    if out.len() + n > 1_048_576 {
                        return None;
                    }
                    out.extend_from_slice(&buf[..n]);
                    continue;
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
                    ) => {}
                _ => return None,
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        None
    })();
    if result.is_none() && child.try_wait().ok().flatten().is_none() {
        unsafe {
            libc::kill(-(child.id() as i32), libc::SIGKILL);
        }
        let _ = child.wait();
    }
    result
}
fn version(s: &str) -> Option<([u64; 3], u8, u64)> {
    let s = s.strip_prefix('v').unwrap_or(s);
    let split = s
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(s.len());
    let parts = s[..split]
        .split('.')
        .map(|p| p.parse().ok())
        .collect::<Option<Vec<_>>>()?;
    let [a, b, c] = parts.as_slice() else {
        return None;
    };
    let pre = &s[split..];
    let (rank, n) = if pre.is_empty() {
        (9, 0)
    } else {
        ["a", "b", "rc"]
            .iter()
            .enumerate()
            .find_map(|(i, p)| Some((i as u8, pre.strip_prefix(p)?.parse().ok()?)))?
    };
    Some(([*a, *b, *c], rank, n))
}
pub(super) fn configure(args: &[OsString]) -> Result<u8> {
    let a = Args::parse(
        args,
        &[],
        &[
            "--source",
            "--enabled",
            "--interval-hours",
            "--git-repo",
            "--git-ref",
        ],
    )?;
    if !a.pos.is_empty() {
        return Err(invalid("unexpected update argument"));
    }
    let mut edit = json!({});
    for (flag, v) in &a.opts {
        match *flag {
            "--source" if *v == "git" => edit["update_source"] = json!(v),
            "--enabled" if matches!(*v, "false" | "true") => {
                edit["update_check_enabled"] = json!(*v == "true")
            }
            "--interval-hours" => edit["update_check_interval_hours"] = json!(a.int(flag, 0)?),
            "--git-ref" => edit["update_git_ref"] = json!(v),
            "--git-repo" => edit["update_git_repo"] = json!(v),
            _ => return Err(invalid("invalid update option")),
        }
    }
    crate::management::patch_config(&edit).map_err(io::Error::other)?;
    println!("Updated update-check settings.");
    Ok(0)
}
fn latest_tag(refs: &str, platform: &str) -> Option<String> {
    let prefix = format!("{platform}-v");
    refs.lines()
        .filter_map(|line| {
            let (_, tag) = line.split_once("\trefs/tags/")?;
            let number = tag.strip_prefix(&prefix)?;
            let parsed = version(number)?;
            (parsed.1 == 9).then_some((parsed, number))
        })
        .max()
        .map(|(_, tag)| tag.to_owned())
}

#[test]
fn separate_native_release_tags() {
    let refs = "a\trefs/tags/macos-v2.3.0\nb\trefs/tags/linux-v1.8.0\nc\trefs/tags/v9.9.9\nd\trefs/tags/linux-v1.9.0rc1";
    assert_eq!(latest_tag(refs, "macos").as_deref(), Some("2.3.0"));
    assert_eq!(latest_tag(refs, "linux").as_deref(), Some("1.8.0"));
}

pub(super) fn check(args: &[OsString]) -> Result<u8> {
    let a = Args::parse(args, &[], &["--source", "--repo"])?;
    if !a.pos.is_empty() || !matches!(a.opts.get("--source"), None | Some(&"git")) {
        return Err(invalid("invalid update arguments"));
    }
    let cfg = crate::management::stored_config().map_err(io::Error::other)?;
    let repo = if let Some(repo) = a.opts.get("--repo") {
        crate::update_settings::validate_repo(repo).map(|()| *repo)
    } else {
        crate::update_settings::validate_repo_setting(&cfg).map(|()| {
            cfg["update_git_repo"]
                .as_str()
                .unwrap_or("https://github.com/reitenji/jarvis-line.git")
        })
    };
    let repo = match repo {
        Ok(repo) => repo,
        Err(message) => {
            println!("{message}");
            return Ok(1);
        }
    };
    let latest =
        fetch(Command::new("/usr/bin/git").args(["ls-remote", "--tags", "--refs", "--", repo]))
            .and_then(|b| latest_tag(std::str::from_utf8(&b).ok()?, std::env::consts::OS));
    let Some(latest) = latest else {
        println!("Could not check for updates.\nNext: check your network or set `update_git_repo` to a publicly readable HTTPS repository.");
        return Ok(1);
    };
    let current = env!("JARVIS_VERSION");
    // Checking a legacy source must not migrate or rewrite its settings file.
    if cfg["update_source"] != "pypi" {
        crate::management::patch_config(&json!({"last_update_check_ts":files::now_ms()/1000}))
            .map_err(io::Error::other)?;
    }
    println!("Current version: {current}\nLatest version: {latest}");
    if version(&latest) > version(current) {
        println!("Update available.\n{}", install_hint());
        Ok(10)
    } else {
        println!("Jarvis Line is up to date.");
        Ok(0)
    }
}
