//! Claude Code uses exec-form hooks with an explicit argv. Do not reuse Codex's
//! PowerShell command strings: Claude's default shell can also be Git Bash.
use super::{
    hooks,
    io::{self, R},
    store::Paths,
};
use jarvis_line_native::{claude_settings, integrations};
use serde_json::{json, Value};
use std::path::Path;

fn executable(bin: &Path) -> R<String> {
    let exe = bin.join("jarvis-line.exe");
    io::validate(&exe)?;
    let path = exe.to_str().ok_or("Invalid Windows executable path.")?;
    // Even exec form supports Claude's path placeholders.
    if path.contains("${") {
        return Err(
            "A Claude Code path placeholder cannot be used in the installation path.".into(),
        );
    }
    Ok(path.strip_prefix(r"\\?\").unwrap_or(path).to_owned())
}

fn command(exe: &str, event: &str) -> Value {
    json!({"command":exe,"args":["claude-hook",event]})
}

pub(super) fn registered(p: &Paths, bin: &Path) -> R<bool> {
    let Some(raw) = io::read(&p.home.join(".claude/settings.json"))? else {
        return Ok(false);
    };
    let exe = executable(bin)?;
    Ok(claude_settings::installed(&io::obj(&raw)?, |e| {
        command(&exe, e)
    }))
}

pub(super) fn snapshot(p: &Paths, bin: &Path) -> R<Value> {
    // A broken third-party settings file must not take the other provider
    // offline. Explicit install/uninstall still returns the validation error.
    let codex = ["SessionStart", "PermissionRequest"]
        .iter()
        .all(|event| hooks::registered(p, bin, event).unwrap_or(false));
    Ok(integrations::snapshot(
        &p.effective()?,
        codex,
        registered(p, bin).unwrap_or(false),
    ))
}

pub(super) fn patch(p: &Paths, bin: &Path, input: &Value) -> R<Value> {
    let edits = integrations::patch(input)?;
    if edits != json!({}) {
        p.save(&edits, None, false)?;
    }
    snapshot(p, bin)
}

pub(super) fn preflight(p: &Paths, bin: &Path) -> R<()> {
    let exe = executable(bin)?;
    if let Some(bytes) = io::read(&p.home.join(".claude/settings.json"))? {
        let text =
            std::str::from_utf8(&bytes).map_err(|_| "Claude Code settings.json must be UTF-8.")?;
        claude_settings::splice(text, |event| command(&exe, event), true)?;
    }
    Ok(())
}
pub(super) fn install(p: &Paths, bin: &Path) -> R<()> {
    edit(p, bin, Operation::Install).map(|_| ())
}

pub(super) fn uninstall(p: &Paths, bin: &Path, if_owned: bool) -> R<usize> {
    edit(
        p,
        bin,
        if if_owned {
            Operation::Cleanup
        } else {
            Operation::Disconnect
        },
    )
}

#[derive(PartialEq)]
enum Operation {
    Install,
    Disconnect,
    Cleanup,
}

fn edit(p: &Paths, bin: &Path, operation: Operation) -> R<usize> {
    if operation != Operation::Cleanup {
        p.preflight()?;
    }
    let mut changes = io::Changes::default();
    let count = stage_edit(&mut changes, p, bin, &operation)?;
    if operation == Operation::Cleanup {
        changes.commit()?;
    } else {
        super::hooks::commit(p, changes, "claude", operation == Operation::Install)?;
    }
    Ok(count)
}

pub(super) fn stage(changes: &mut io::Changes, p: &Paths, bin: &Path) -> R<usize> {
    stage_edit(changes, p, bin, &Operation::Install)
}
fn stage_edit(changes: &mut io::Changes, p: &Paths, bin: &Path, operation: &Operation) -> R<usize> {
    let dir = p.home.join(".claude");
    let path = dir.join("settings.json");
    let exe = executable(bin)?;
    let install = *operation == Operation::Install;
    // MSI cleanup owns only this executable's hooks. Do not create a lock,
    // backup or profile for users of another installation or a linked file.
    if *operation == Operation::Cleanup {
        let Ok(Some(raw)) = io::read(&path) else {
            return Ok(0);
        };
        if !io::obj(&raw).is_ok_and(|v| claude_settings::has_owned(&v, |e| command(&exe, e))) {
            return Ok(0);
        }
    }
    if !changes.hook_lock(&dir, &path, install)? {
        return Ok(0);
    }
    let raw = io::read(&path)?;
    let text = std::str::from_utf8(raw.as_deref().unwrap_or(b"{}"))
        .map_err(|_| "Claude Code settings.json must be UTF-8. No changes were made.")?;
    let (removed, next) = claude_settings::splice(text, |event| command(&exe, event), install)?;
    if !install && removed == 0 {
        return Ok(0);
    }
    if let Some(next) = next {
        if let Some(original) = &raw {
            let backup = dir.join("settings.json.jarvis-line.bak");
            if io::read(&backup)?.is_none() {
                changes.write(&backup, None, original)?;
            }
        }
        changes.write(&path, raw.as_deref(), next.as_bytes())?;
    }
    Ok(removed)
}
