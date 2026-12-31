use super::{
    io::{self, R},
    store::Paths,
};
use serde_json::{json, Value};
use std::os::windows::process::CommandExt;
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};
const EVENTS: [(&str, &str, i32); 2] = [
    ("SessionStart", "session-start", 30),
    ("PermissionRequest", "permission-request", 5),
];
pub fn ps_quote(s: &str) -> R<String> {
    if s.chars()
        .any(|c| c.is_control() || matches!(c, '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{201b}'))
    {
        return Err("Cannot quote this Windows executable path safely".into());
    }
    Ok(format!("'{}'", s.replace('\'', "''")))
}
pub fn cmd(bin: &Path, mode: &str) -> R<String> {
    if !bin.is_absolute() {
        return Err("Cannot install a relative hook".into());
    }
    let exe = bin.join("jarvis-line.exe");
    let s = exe.to_str().ok_or("Invalid executable path")?;
    Ok(format!(
        "& {} {mode}",
        ps_quote(s.strip_prefix(r"\\?\").unwrap_or(s))?
    ))
}
fn eligible(g: &Value) -> bool {
    g.is_object() && g.get("matcher").is_none_or(|m| m == "") && g["hooks"].is_array()
}
fn own(h: &Value, command: &str) -> bool {
    h.as_object().is_some_and(|m| {
        m.keys()
            .all(|k| matches!(k.as_str(), "type" | "timeout" | "command"))
    }) && h.get("type").is_none_or(|t| t == "command")
        && h["command"] == command
}
pub fn registered(p: &Paths, bin: &Path, event: &str) -> R<bool> {
    let (_, mode, _) = EVENTS
        .iter()
        .find(|x| x.0 == event)
        .ok_or("Unknown hook event")?;
    let command = cmd(bin, mode)?;
    let Some(b) = io::read(&p.codex().join("hooks.json"))? else {
        return Ok(false);
    };
    let v = io::obj(&b)?;
    let Some(ev) = v.get("hooks") else {
        return Ok(false);
    };
    let ev = ev.as_object().ok_or("Malformed Codex hooks")?;
    let Some(groups) = ev.get(event) else {
        return Ok(false);
    };
    for g in groups.as_array().ok_or("Malformed Codex hook list")? {
        if eligible(g)
            && g["hooks"]
                .as_array()
                .unwrap()
                .iter()
                .any(|x| own(x, &command))
        {
            return Ok(true);
        }
    }
    Ok(false)
}
fn change(v: &mut Value, bin: &Path, install: bool) -> R<usize> {
    if v.get("hooks").is_none() {
        v["hooks"] = json!({})
    }
    let ev = v["hooks"]
        .as_object_mut()
        .ok_or("Cannot verify Codex hooks; left unchanged.")?;
    let mut count = 0;
    for (event, mode, timeout) in EVENTS {
        let command = cmd(bin, mode)?;
        if !ev.contains_key(event) {
            if !install {
                continue;
            }
            ev.insert(event.into(), json!([]));
        }
        let groups = ev
            .get_mut(event)
            .unwrap()
            .as_array_mut()
            .ok_or("Malformed Codex hook list")?;
        if install {
            let desired = json!({"type":"command","command":command,"timeout":timeout});
            let mut found = false;
            for g in groups.iter_mut().filter(|g| eligible(g)) {
                if let Some(h) = g["hooks"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .find(|h| own(h, &command))
                {
                    *h = desired.clone();
                    found = true;
                    break;
                }
            }
            if !found {
                groups.push(json!({"matcher":"","hooks":[desired]}))
            }
        } else {
            let before = groups.len();
            groups.retain_mut(|g| {
                if !eligible(g) {
                    return true;
                }
                let hs = g["hooks"].as_array_mut().unwrap();
                let n = hs.len();
                hs.retain(|h| !own(h, &command));
                let removed = n - hs.len();
                count += removed;
                removed == 0
                    || !hs.is_empty()
                    || g.as_object()
                        .unwrap()
                        .keys()
                        .any(|k| k != "hooks" && k != "matcher")
            });
            if before > 0 && groups.is_empty() {
                ev.remove(event);
            }
        }
    }
    Ok(count)
}
fn codex(p: &Paths) -> R<PathBuf> {
    let mut roots = vec![p.local.join("Microsoft/WindowsApps")];
    if let Some(path) = std::env::var_os("PATH") {
        roots.extend(std::env::split_paths(&path).filter(|d| d.is_absolute()))
    }
    let exe = roots
        .into_iter()
        .map(|d| d.join("codex.exe"))
        .find(|f| f.is_file());
    exe.ok_or("Codex was not found. Install the Codex desktop app or CLI and retry, or turn off hook installation and runtime startup for now.".into())
}
pub(super) fn preflight(p: &Paths, bin: &Path) -> R<()> {
    let original = io::read(&p.codex().join("hooks.json"))?;
    let mut hooks = io::obj(original.as_deref().unwrap_or(b"{}"))?;
    change(&mut hooks, bin, true)?;
    crate::codex_features::parse(io::read(&p.codex().join("config.toml"))?.as_deref())?;
    codex(p).map(drop)
}
fn run_feature(mut cmd: Command) -> R<()> {
    let mut c = cmd
        .creation_flags(0x08000000) // CREATE_NO_WINDOW
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        match c.try_wait().map_err(|e| e.to_string())? {
            Some(s) if s.success() => break,
            Some(_) => return Err("Could not enable the Codex hooks feature.".into()),
            None if Instant::now() >= deadline => {
                let _ = c.kill();
                let _ = c.wait();
                return Err("Codex feature update timed out".into());
            }
            None => std::thread::sleep(Duration::from_millis(25)),
        }
    }
    Ok(())
}
pub(super) fn commit(p: &Paths, changes: io::Changes, agent: &str, enabled: bool) -> R<()> {
    if jarvis_line_native::integrations::enabled(&p.effective()?, agent) != enabled {
        p.save_with(
            changes,
            &json!({(format!("integration_{agent}_enabled")):enabled}),
            None,
            false,
        )?;
    } else {
        changes.commit()?;
    }
    Ok(())
}
pub fn edit(p: &Paths, bin: &Path, install: bool) -> R<usize> {
    p.preflight()?;
    let mut changes = io::Changes::default();
    let count = stage(&mut changes, p, bin, install)?;
    if install || count != 0 {
        commit(p, changes, "codex", install)?;
    }
    Ok(count)
}
pub(super) fn stage(changes: &mut io::Changes, p: &Paths, bin: &Path, install: bool) -> R<usize> {
    let dir = p.codex();
    let path = dir.join("hooks.json");
    if !changes.hook_lock(&dir, &path, install)? {
        return Ok(0);
    }
    let raw = io::read(&path)?;
    let mut v = raw
        .as_deref()
        .map(io::obj)
        .transpose()?
        .unwrap_or_else(|| json!({}));
    let n = change(&mut v, bin, install)?;
    if install {
        let config = dir.join("config.toml");
        let old = io::read(&config)?;
        if let Some(next) =
            crate::codex_features::candidate(&codex(p)?, old.as_deref(), run_feature)?
        {
            changes.write(&config, old.as_deref(), &next)?;
        }
        if let Some(b) = &raw {
            let backup = dir.join("hooks.json.jarvis-line.bak");
            if io::read(&backup)?.is_none() {
                changes.write(&backup, None, b)?
            }
        }
    }
    if install || n != 0 {
        changes.write(&path, raw.as_deref(), &io::bytes(&v))?;
    }
    Ok(n)
}
