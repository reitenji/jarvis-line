//! On-demand, read-only account check. The caller never accepts or changes hook trust.
use super::{Command, Path, PathBuf, Stdio, Value, Write, json};
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::{
    io::{BufRead, BufReader, Read},
    sync::mpsc,
    time::Duration,
};

fn executable() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    for app in ["ChatGPT", "Codex"] {
        let path = PathBuf::from(format!(
            "/Applications/{app}.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS/codex"
        ));
        if path.is_file() {
            return Some(path);
        }
    }
    std::env::split_paths(&std::env::var_os("PATH")?)
        .filter(|p| p.is_absolute())
        .map(|dir| dir.join(if cfg!(windows) { "codex.exe" } else { "codex" }))
        .find(|p| p.is_file())
}

pub(super) fn summary(result: &Value, cli: &Path) -> Option<Value> {
    let entry = result["data"].as_array()?.first()?;
    if entry["errors"].as_array().is_some_and(|a| !a.is_empty()) {
        return None;
    }
    let hooks = entry["hooks"].as_array()?;
    let raw = cli.to_str()?;
    let exe = raw.strip_prefix(r"\\?\").unwrap_or(raw);
    let direct = super::shell_quote(exe, cfg!(windows)).ok()?;
    let status = |event: &str, cmd: &str| {
        let commands = [
            format!("{exe} {cmd}"),
            format!("{direct} {cmd}"),
            format!("& {direct} {cmd}"),
        ];
        let mut candidates = hooks.iter().filter(|h| h["eventName"] == event);
        // Direct registrations take precedence, even when still awaiting review.
        let owned = candidates
            .clone()
            .find(|h| h["pluginId"].is_null() && commands.iter().any(|c| h["command"] == *c));
        let Some(h) =
            owned.or_else(|| candidates.find(|h| h["pluginId"] == "jarvis-line@jarvis-line"))
        else {
            return ("missing", "not found".to_owned());
        };
        let (state, label) = if h["enabled"] == false {
            ("disabled", "disabled")
        } else {
            match h["trustStatus"].as_str() {
                Some("trusted") => ("trusted", "trusted"),
                Some("modified") => ("modified", "review changes"),
                Some("untrusted") => ("untrusted", "review required"),
                _ => ("unknown", "unknown"),
            }
        };
        (
            state,
            if h["pluginId"].is_string() {
                format!("{label} (plugin)")
            } else {
                label.to_owned()
            },
        )
    };
    let (session, start) = status("sessionStart", "session-start");
    let (permission, request) = status("permissionRequest", "permission-request");
    Some(json!({"session":session,"permission":permission,
        "summary":format!("SessionStart · {start}   /   PermissionRequest · {request}")}))
}

fn exchange(mut out: impl Write, input: impl Read, home: &Path) -> Option<Value> {
    let mut lines = BufReader::new(input.take(4 * 1024 * 1024)).lines();
    let mut request = |id: u8, method: &str, params: Value| -> Option<Value> {
        if id == 2 {
            writeln!(out, "{}", json!({"method":"initialized"})).ok()?;
        }
        writeln!(out, "{}", json!({"method":method,"id":id,"params":params})).ok()?;
        for line in &mut lines {
            let msg: Value = serde_json::from_str(&line.ok()?).ok()?;
            if msg["id"] == id {
                return msg.get("result").cloned();
            }
        }
        None
    };
    request(
        1,
        "initialize",
        json!({"clientInfo":{"name":"jarvis_line","version":env!("CARGO_PKG_VERSION")},"capabilities":{"experimentalApi":true}}),
    )?;
    request(2, "hooks/list", json!({"cwds":[home]}))
}

pub(super) fn check(cli: &Path) -> Option<Value> {
    let home = std::env::home_dir()?;
    let mut cmd = Command::new(executable()?);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    let mut child = cmd
        .arg("app-server")
        .current_dir(&home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let out = child.stdin.take()?;
    let input = child.stdout.take()?;
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let _ = tx.send(exchange(out, input, &home));
    });
    let result = rx.recv_timeout(Duration::from_secs(6)).ok().flatten();
    let _ = child.kill();
    let _ = child.wait();
    summary(&result?, cli)
}
