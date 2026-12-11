//! Claude Code hooks in the user's ~/.claude/settings.json. Only the "hooks"
//! member is rewritten; every other byte of the file is left as the user wrote it.
use super::{
    fs::{Dir, R},
    hooks::cli,
};
use jarvis_line_native::claude_settings;
use serde_json::{json, Value};
use std::{io, path::Path};
const FILE: &str = "settings.json";
const UNREADABLE: &str = "Could not read Claude Code settings.json; leaving it unchanged.";
fn command(bin: &Path, event: &str) -> Value {
    json!({"command":format!("{} claude-hook {event}",cli(bin))})
}
pub(super) fn installed(h: &Path, bin: &Path) -> R<bool> {
    let Some((dir, _)) = Dir::home(h)?.dir(".claude", false)? else {
        return Ok(false);
    };
    let Some((raw, _)) = dir.read(FILE)? else {
        return Ok(false);
    };
    Ok(serde_json::from_slice::<Value>(&raw)
        .is_ok_and(|v| claude_settings::installed(&v, |e| command(bin, e))))
}

pub(super) fn edit(h: &Path, bin: &Path, add: bool) -> R<usize> {
    let directory = Dir::home(h)?.dir(".claude", add)?;
    if let Some((dir, _)) = &directory {
        Dir::lock(&dir.0)?;
    }
    // The explicit disconnect also applies to a transcript-only integration.
    // Hold the same directory lock across hook changes and setting persistence.
    let enabled = jarvis_line_native::integrations::enabled(&super::load_config()?, "claude");
    if !add && enabled {
        super::patch_config(&json!({"integration_claude_enabled":false}))?;
    }
    let count = if let Some((dir, _)) = &directory {
        edit_hooks(dir, bin, add)?
    } else {
        0
    };
    if add && !enabled {
        super::patch_config(&json!({"integration_claude_enabled":true}))?;
    }
    Ok(count)
}

// Full app removal only owns hooks from this installation. An unrelated user's
// existing Claude dotfile (including a symlink) must not block a Codex uninstall.
pub(super) fn remove_for_uninstall(h: &Path, bin: &Path) -> R<usize> {
    let Ok(Some((dir, _))) = Dir::home(h)?.dir(".claude", false) else {
        return Ok(0);
    };
    Dir::lock(&dir.0)?;
    let Ok(Some((raw, _))) = dir.read(FILE) else {
        return Ok(0);
    };
    let Ok(doc) = serde_json::from_slice::<Value>(&raw) else {
        return Ok(0);
    };
    if !claude_settings::has_owned(&doc, |e| command(bin, e)) {
        return Ok(0);
    }
    edit_hooks(&dir, bin, false)
}

fn edit_hooks(dir: &Dir, bin: &Path, add: bool) -> R<usize> {
    let original = dir.read(FILE)?.map(|v| v.0);
    if original.is_none() && !add {
        return Ok(0);
    }
    let text = match &original {
        Some(b) => std::str::from_utf8(b).map_err(|_| UNREADABLE)?,
        None => "{}",
    };
    let (count, next) = claude_settings::splice(text, |e| command(bin, e), add)?;
    let Some(next) = next else {
        return Ok(count);
    };
    if dir.read(FILE)?.map(|v| v.0) != original {
        return Err("Claude Code settings changed; retry.".into());
    }
    if let (true, Some(b)) = (add, &original) {
        match dir.private("settings.json.jarvis-line.bak", b) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e.to_string()),
            _ => (),
        }
    }
    dir.replace(FILE, next.as_bytes())?;
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bin() -> &'static Path {
        Path::new("/opt/Jarvis Line/bin")
    }
    fn install(text: &str) -> String {
        claude_settings::splice(text, |e| command(bin(), e), true)
            .unwrap()
            .1
            .unwrap()
    }
    fn remove(text: &str) -> (usize, String) {
        let (n, out) = claude_settings::splice(text, |e| command(bin(), e), false).unwrap();
        (n, out.unwrap())
    }

    #[test]
    fn install_touches_only_the_hooks_member() {
        let original = "{\n    \"zeta\": 1,\n    \"model\": \"x\",  \"env\": {\"B\": \"2\", \"A\": \"1\"}\n}\n";
        let next = install(original);
        let (head, tail) = original.rsplit_once("\n}").unwrap();
        assert!(next.starts_with(head) && next.ends_with(&format!("\n}}{tail}")));
        let v: Value = serde_json::from_str(&next).unwrap();
        for (event, timeout) in [("SessionStart", 30), ("Stop", 10), ("PermissionRequest", 5)] {
            let hook = &v["hooks"][event][0]["hooks"][0];
            assert_eq!(hook["timeout"], timeout);
            assert_eq!(
                hook["command"],
                format!("'/opt/Jarvis Line/bin/jarvis-line' claude-hook {event}")
            );
        }
        // A second install has nothing to change.
        assert!(claude_settings::splice(&next, |e| command(bin(), e), true)
            .unwrap()
            .1
            .is_none());
        assert!(install("{}").starts_with("{\n  \"hooks\": {"));
    }

    #[test]
    fn uninstall_keeps_other_hooks_and_settings() {
        let original = r#"{"hooks":{"Stop":[{"matcher":"","hooks":[{"type":"command","command":"say done"}]}],
            "PreToolUse":[{"matcher":"Bash","hooks":[{"type":"command","command":"lint"}]}]},"theme":"dark"}"#;
        let installed = install(original);
        let v: Value = serde_json::from_str(&installed).unwrap();
        assert_eq!(v["hooks"]["Stop"].as_array().unwrap().len(), 2);
        assert!(claude_settings::installed(&v, |e| command(bin(), e)));
        let (count, removed) = remove(&installed);
        assert_eq!(count, 3);
        let after: Value = serde_json::from_str(&removed).unwrap();
        assert_eq!(after, serde_json::from_str::<Value>(original).unwrap());
        assert!(removed.ends_with(",\"theme\":\"dark\"}"));
    }

    #[test]
    fn unreadable_settings_are_refused() {
        for text in [
            "{ // comment\n}",
            "[]",
            r#"{"hooks":[]}"#,
            r#"{"hooks":{"Stop":{}}}"#,
        ] {
            assert!(
                claude_settings::splice(text, |e| command(bin(), e), true).is_err(),
                "{text}"
            );
        }
    }
}
