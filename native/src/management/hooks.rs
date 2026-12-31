use super::{
    fs::{Dir, R},
    storage,
    transaction::Changes,
};
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

pub(super) fn quote(s: &str) -> String {
    if !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_@%+=:,./-".contains(&b))
    {
        s.into()
    } else {
        format!("'{}'", s.replace('\'', "'\"'\"'"))
    }
}
pub(super) fn cli(bin: &Path) -> String {
    quote(&bin.join("jarvis-line").to_string_lossy())
}
const EVENTS: [(&str, &str, i32); 2] = [
    ("SessionStart", "session-start", 30),
    ("PermissionRequest", "permission-request", 5),
];
fn owned(hook: &Value, bin: &Path, event: &str, command: &str) -> bool {
    let Some(fields) = hook.as_object() else {
        return false;
    };
    if hook.get("type").is_some_and(|v| v != "command")
        || fields
            .keys()
            .any(|k| !["type", "command", "timeout"].contains(&k.as_str()))
    {
        return false;
    }
    let new = format!("{} {command}", cli(bin));
    let old = format!(
        "{} -I -B -m {}",
        quote(&bin.join("python3").to_string_lossy()),
        if event == "SessionStart" {
            "jarvis_line.watcher --launch"
        } else {
            "jarvis_line.codex_hook"
        }
    );
    hook["command"] == new || hook["command"] == old
}
fn eligible(group: &Value) -> bool {
    group.is_object() && group.get("matcher").is_none_or(|v| v == "") && group["hooks"].is_array()
}
pub(super) fn installed(h: &Path, bin: &Path) -> R<bool> {
    let Some((dir, _)) = Dir::home(h)?.dir(".codex", false)? else {
        return Ok(false);
    };
    let Some((raw, _)) = dir.read("hooks.json")? else {
        return Ok(false);
    };
    let v = storage::object(&raw)?;
    Ok(v["hooks"]["SessionStart"].as_array().is_some_and(|a| {
        a.iter().any(|g| {
            eligible(g)
                && g["hooks"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|x| owned(x, bin, EVENTS[0].0, EVENTS[0].1))
        })
    }))
}
fn mutate(v: &mut Value, bin: &Path, add: bool) -> R<usize> {
    if v.get("hooks").is_none() {
        v["hooks"] = json!({})
    }
    let events = v["hooks"]
        .as_object_mut()
        .ok_or("Cannot verify Codex hooks; file left unchanged.")?;
    let mut count = 0;
    for (event, cmd, timeout) in EVENTS {
        if !events.contains_key(event) {
            if !add {
                continue;
            }
            events.insert(event.into(), json!([]));
        }
        let Some(groups) = events.get_mut(event).and_then(Value::as_array_mut) else {
            if add {
                return Err(format!("invalid Codex hook list for {event}"));
            }
            continue;
        };
        if add {
            let h =
                json!({"type":"command","command":format!("{} {cmd}",cli(bin)),"timeout":timeout});
            let mut found = false;
            for g in groups.iter_mut().filter(|g| eligible(g)) {
                if let Some(x) = g["hooks"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .find(|x| owned(x, bin, event, cmd))
                {
                    *x = h.clone();
                    found = true;
                    break;
                }
            }
            if !found {
                groups.push(json!({"matcher":"","hooks":[h]}))
            }
        } else {
            let before = groups.len();
            groups.retain_mut(|g| {
                if !eligible(g) {
                    return true;
                }
                let hooks = g["hooks"].as_array_mut().unwrap();
                let len = hooks.len();
                hooks.retain(|x| !owned(x, bin, event, cmd));
                let removed = len - hooks.len();
                count += removed;
                removed == 0
                    || !hooks.is_empty()
                    || g.as_object()
                        .unwrap()
                        .keys()
                        .any(|k| k != "matcher" && k != "hooks")
            });
            if groups.is_empty() && before > 0 {
                events.remove(event);
            }
        }
    }
    Ok(count)
}
pub(super) fn success(mut cmd: Command, timeout: u64) -> R<()> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    let deadline = Instant::now() + Duration::from_secs(timeout);
    loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(s) if s.success() => return Ok(()),
            Some(s) => return Err(format!("Child command failed ({s})")),
            None if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Child command timed out".into());
            }
            None => thread::sleep(Duration::from_millis(20)),
        }
    }
}
fn codex(h: &Path) -> Option<PathBuf> {
    let mut options = vec![];
    for base in [PathBuf::from("/Applications"), h.join("Applications")] {
        for path in [
            "Codex.app/Contents/Resources/codex",
            "ChatGPT.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS/codex",
        ] {
            options.push(base.join(path))
        }
    }
    if let Some(p) = std::env::var_os("PATH") {
        options.extend(
            std::env::split_paths(&p)
                .filter(|p| p.is_absolute())
                .map(|p| p.join("codex")),
        )
    }
    options.into_iter().find(|p| {
        p.metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    })
}
fn executable(h: &Path) -> R<PathBuf> {
    codex(h).ok_or_else(|| "Codex was not found. Install the Codex desktop app or CLI and retry, or turn off hook installation and runtime startup for now.".into())
}
pub(super) fn preflight(h: &Path, bin: &Path) -> R<()> {
    if let Some((dir, _)) = Dir::home(h)?.dir(".codex", false)? {
        if let Some((bytes, _)) = dir.read("hooks.json")? {
            let mut doc = storage::object(&bytes)
                .map_err(|_| "Could not read Codex hooks.json. No settings changed.")?;
            mutate(&mut doc, bin, true)?;
        }
        crate::codex_features::parse(dir.read("config.toml")?.as_ref().map(|(v, _)| v.as_slice()))?;
    }
    executable(h).map(drop)
}
pub(super) fn connect(h: &Path, bin: &Path, agent: &str, add: bool) -> R<usize> {
    storage::preflight(h)?;
    let mut changes = Changes::default();
    if jarvis_line_native::integrations::enabled(&storage::read(h, false)?.0, agent) != add {
        storage::stage(
            &mut changes,
            h,
            &json!({(format!("integration_{agent}_enabled")):add}),
            None,
            false,
        )?;
    }
    let count = stage(&mut changes, h, bin, agent, add)?;
    changes.commit_with(|| {
        storage::preflight(h)?;
        if jarvis_line_native::integrations::enabled(&storage::read(h, false)?.0, agent) != add {
            return Err("Assistant settings changed. Retry.".into());
        }
        Ok(())
    })?;
    Ok(count)
}
pub(super) fn edit(h: &Path, bin: &Path, add: bool) -> R<usize> {
    let mut changes = Changes::default();
    let count = stage(&mut changes, h, bin, "codex", add)?;
    changes.commit()?;
    Ok(count)
}
pub(super) fn stage(
    changes: &mut Changes,
    h: &Path,
    bin: &Path,
    agent: &str,
    add: bool,
) -> R<usize> {
    match agent {
        "claude" => return super::claude::stage(changes, h, bin, add),
        "antigravity" => return super::antigravity::stage(changes, h, bin, add),
        "codex" => (),
        _ => return Err("Unknown assistant".into()),
    }
    let Some((dir, _)) = Dir::home(h)?.dir(".codex", add)? else {
        return Ok(0);
    };
    Dir::lock(&dir.0)?;
    let (original, before) = storage::snapshot(&dir, "hooks.json")?;
    let mut hooks = match &original {
        Some(b) => storage::object(b)
            .map_err(|_| "Could not read Codex hooks.json; leaving it unchanged.")?,
        None => json!({}),
    };
    let count = mutate(&mut hooks, bin, add)?;
    if add {
        let (raw, previous) = storage::snapshot(&dir, "config.toml")?;
        if let Some(toml) =
            crate::codex_features::candidate(&executable(h)?, raw.as_deref(), |cmd| {
                success(cmd, 15).map_err(|_| "Could not enable the Codex hooks feature.".into())
            })?
        {
            changes.write(&dir, "config.toml", previous, &toml)?;
        }
    }
    if add || count != 0 {
        changes.hooks(
            &dir,
            "hooks.json",
            before,
            &storage::bytes(&hooks),
            original.as_deref().filter(|_| add),
        )?;
    }
    Ok(count)
}
