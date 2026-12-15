//! Antigravity hooks in the user's ~/.gemini/config/hooks.json. That file maps a
//! hook name to its events; Jarvis Line owns only the entry named after it.
use super::{
    fs::{Dir, R},
    hooks::cli,
    storage,
};
use serde_json::{json, Value};
use std::{io, path::Path};

const HOME: [&str; 2] = [".gemini", "config"];
const FILE: &str = "hooks.json";
const NAME: &str = "jarvis-line";
const EVENTS: [(&str, i32); 2] = [("Stop", 10), ("PostInvocation", 5)];
const UNREADABLE: &str = "Could not read Antigravity hooks.json; leaving it unchanged.";

fn command(bin: &Path, event: &str) -> String {
    format!("{} antigravity-hook {event}", cli(bin))
}
fn entry(bin: &Path) -> Value {
    let mut hook = json!({});
    for (event, timeout) in EVENTS {
        hook[event] = json!([{"type":"command","command":command(bin, event),"timeout":timeout}]);
    }
    hook
}
// A previous install may have run from another location.
fn owned(hook: &Value) -> usize {
    EVENTS
        .iter()
        .flat_map(|(event, _)| hook[*event].as_array().into_iter().flatten())
        .filter(|h| {
            h["command"]
                .as_str()
                .is_some_and(|c| c.contains("jarvis-line") && c.contains(" antigravity-hook "))
        })
        .count()
}
fn mutate(doc: &mut Value, bin: &Path, add: bool) -> R<usize> {
    let hooks = doc.as_object_mut().ok_or(UNREADABLE)?;
    if add {
        if hooks
            .get(NAME)
            .is_some_and(|h| owned(h) == 0 && *h != json!({}))
        {
            return Err("An unrelated Antigravity hook is already named jarvis-line.".into());
        }
        hooks.insert(NAME.into(), entry(bin));
        return Ok(0);
    }
    match hooks.get(NAME).map(owned) {
        Some(count) if count > 0 => {
            hooks.remove(NAME);
            Ok(count)
        }
        _ => Ok(0),
    }
}

pub(super) fn installed(h: &Path, bin: &Path) -> R<bool> {
    let Some((dir, _)) = Dir::home(h)?.walk(&HOME, false)? else {
        return Ok(false);
    };
    let Some((raw, _)) = dir.read(FILE)? else {
        return Ok(false);
    };
    Ok(serde_json::from_slice::<Value>(&raw).is_ok_and(|v| v[NAME] == entry(bin)))
}

pub(super) fn edit(h: &Path, bin: &Path, add: bool) -> R<usize> {
    let directory = Dir::home(h)?.walk(&HOME, add)?;
    if let Some((dir, _)) = &directory {
        Dir::lock(&dir.0)?;
    }
    let enabled = jarvis_line_native::integrations::enabled(&super::load_config()?, "antigravity");
    if !add && enabled {
        super::patch_config(&json!({"integration_antigravity_enabled":false}))?;
    }
    let count = match &directory {
        Some((dir, _)) => edit_hooks(dir, bin, add)?,
        None => 0,
    };
    if add && !enabled {
        super::patch_config(&json!({"integration_antigravity_enabled":true}))?;
    }
    Ok(count)
}

/// App removal disconnects the hooks without rewriting settings that are about to be deleted.
pub(super) fn remove_for_uninstall(h: &Path, bin: &Path) -> R<usize> {
    let Ok(Some((dir, _))) = Dir::home(h)?.walk(&HOME, false) else {
        return Ok(0);
    };
    Dir::lock(&dir.0)?;
    edit_hooks(&dir, bin, false).or(Ok(0))
}

fn edit_hooks(dir: &Dir, bin: &Path, add: bool) -> R<usize> {
    let original = dir.read(FILE)?.map(|v| v.0);
    let mut doc = match &original {
        Some(b) => storage::object(b).map_err(|_| UNREADABLE)?,
        None if add => json!({}),
        None => return Ok(0),
    };
    let before = doc.clone();
    let count = mutate(&mut doc, bin, add)?;
    if doc == before {
        return Ok(count);
    }
    if dir.read(FILE)?.map(|v| v.0) != original {
        return Err("Antigravity hooks changed; retry.".into());
    }
    if let (true, Some(b)) = (add, &original) {
        match dir.private("hooks.json.jarvis-line.bak", b) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e.to_string()),
            _ => (),
        }
    }
    dir.replace(FILE, &storage::bytes(&doc))?;
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bin() -> &'static Path {
        Path::new("/opt/Jarvis Line/bin")
    }

    #[test]
    fn only_the_named_entry_is_added_and_removed() {
        let other = json!({"lint":{"PostToolUse":[{"matcher":"run_command","hooks":[{"command":"./lint.sh"}]}]}});
        let mut doc = other.clone();
        assert_eq!(mutate(&mut doc, bin(), true), Ok(0));
        assert_eq!(doc["lint"], other["lint"]);
        assert_eq!(
            doc[NAME]["Stop"][0]["command"],
            "'/opt/Jarvis Line/bin/jarvis-line' antigravity-hook Stop"
        );
        assert_eq!(doc[NAME]["PostInvocation"][0]["timeout"], 5);
        // A refresh from a moved app replaces the old commands.
        let moved = doc.clone();
        assert_eq!(
            mutate(
                &mut doc,
                Path::new("/Applications/Jarvis Line.app/bin"),
                true
            ),
            Ok(0)
        );
        assert_ne!(doc, moved);
        assert_eq!(mutate(&mut doc, bin(), false), Ok(2));
        assert_eq!(doc, other);
        assert_eq!(mutate(&mut doc, bin(), false), Ok(0));
    }

    #[test]
    fn a_foreign_entry_with_the_same_name_is_left_alone() {
        let foreign = json!({NAME:{"Stop":[{"command":"./mine.sh"}]}});
        let mut doc = foreign.clone();
        assert!(mutate(&mut doc, bin(), true).is_err());
        assert_eq!(mutate(&mut doc, bin(), false), Ok(0));
        assert_eq!(doc, foreign);
        assert!(mutate(&mut json!([]), bin(), true).is_err());
    }
}
