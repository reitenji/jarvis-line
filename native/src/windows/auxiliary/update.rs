use super::*;
use std::{
    io::Read,
    os::windows::process::CommandExt,
    process::{Command, Stdio},
};

const HINT: &str = "Open https://github.com/reitenji/jarvis-line/releases and download the Windows MSI for an installed copy or the ZIP for a portable copy.";
#[path = "../../release_feed.rs"]
mod feed;
const API: &str = "https://api.github.com/repos/reitenji/jarvis-line/releases?per_page=50";
fn version(s: &str) -> Option<[u64; 3]> {
    let fields: Vec<_> = s
        .strip_prefix('v')
        .unwrap_or(s)
        .split('.')
        .map(|n| {
            (!n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
                .then(|| n.parse().ok())
                .flatten()
        })
        .collect::<Option<_>>()?;
    fields.try_into().ok()
}
fn latest() -> Result<[u64; 3]> {
    let dir = managed::system_dir().map_err(io::Error::other)?;
    // Absolute OS binary, fixed destination, no shell, curlrc, proxy, or user URLs.
    let mut child = Command::new(dir.join("curl.exe"))
        .creation_flags(0x08000000)
        .current_dir(&dir)
        .args([
            "--disable",
            "--globoff",
            "--proto",
            "=https",
            "--proxy",
            "",
            "--silent",
            "--fail",
            "--max-time",
            "8",
            "--max-filesize",
            "4194304",
            API,
        ])
        .env_clear()
        .env(
            "SystemRoot",
            dir.parent()
                .ok_or_else(|| io::Error::other("missing Windows directory"))?,
        )
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut body = vec![];
    let read = child
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("missing response"))?
        .take(4194305)
        .read_to_end(&mut body);
    if read.is_err() || body.len() > 4194304 {
        let _ = child.kill();
    }
    let ok = child.wait()?.success();
    read?;
    if !ok || body.len() > 4194304 {
        return Err(io::Error::other("release unavailable"));
    }
    let releases: Value = serde_json::from_slice(&body)?;
    let v = feed::platform_release(&releases, "windows-v")
        .ok_or_else(|| io::Error::other("no Windows release"))?;
    if !v["assets"].as_array().is_some_and(|a| {
        a.iter()
            .any(|v| v["name"] == "JarvisLine-windows-x86_64.zip")
    }) {
        return Err(io::Error::other("no Windows archive in this release"));
    }
    v["tag_name"]
        .as_str()
        .and_then(|t| t.strip_prefix("windows-v"))
        .and_then(version)
        .ok_or_else(|| io::Error::other("unsupported release tag"))
}

pub(super) fn release() -> Result<String> {
    let [major, minor, patch] = latest()?;
    Ok(format!("{major}.{minor}.{patch}"))
}

pub(super) fn status(tag: &str) -> Option<Value> {
    let latest = version(tag)?;
    Some(json!({"latest":tag,"available":latest > version(env!("JARVIS_VERSION"))?}))
}

pub(super) fn run(rest: &[OsString]) -> Result<u8> {
    let Some((action, rest)) = rest.split_first() else {
        println!("{HINT}");
        return Ok(0);
    };
    match action.to_str() {
        Some("check") if rest.is_empty() || rest == [OsString::from("--json")] => {
            let current = env!("JARVIS_VERSION");
            let structured = !rest.is_empty();
            if !structured {
                println!("Current version: {current}");
            }
            let Ok(v) = super::maintenance::manual() else {
                if structured {
                    println!(
                        "{}",
                        json!({"error":"Could not verify the latest Windows release."})
                    );
                } else {
                    println!("Could not verify the latest Windows archive.\n{HINT}");
                }
                return Ok(1);
            };
            let available = v["available"] == true;
            if structured {
                println!("{v}");
                return Ok(0);
            }
            println!("Latest version: {}", v["latest"].as_str().unwrap());
            if available {
                println!("Update available.\n{HINT}");
                Ok(10)
            } else {
                println!("Jarvis Line is up to date.");
                Ok(0)
            }
        }
        Some("install" | "apply") if rest.is_empty() => {
            println!("{HINT}");
            Ok(1)
        }
        Some("configure") => {
            let a = Args::parse(rest, &[], &["--enabled", "--interval-hours"])?;
            if !a.pos.is_empty() || a.opts.is_empty() {
                return Err(invalid("expected update settings"));
            }
            let mut patch = json!({});
            if let Some(value) = a.opts.get("--enabled") {
                patch["update_check_enabled"] = match *value {
                    "true" => true,
                    "false" => false,
                    _ => return Err(invalid("expected boolean")),
                }
                .into();
            }
            if a.flag("--interval-hours") {
                let n = a.int("--interval-hours", 0)?;
                if n < 1 {
                    return Err(invalid("invalid interval"));
                }
                patch["update_check_interval_hours"] = n.into();
            }
            super::super::patch_config(&patch).map_err(io::Error::other)?;
            println!("Updated update-check settings.");
            Ok(0)
        }
        _ => Err(invalid("invalid update arguments")),
    }
}
