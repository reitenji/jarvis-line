//! Antigravity hooks in the user's ~/.gemini/config/hooks.json. That file maps a
//! hook name to its events; other commands can share the same event list.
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

fn handler(bin: &Path, event: &str, timeout: i32) -> Value {
    let command = format!("{} antigravity-hook {event}", cli(bin));
    json!({"type":"command","command":command,"timeout":timeout})
}

// Reconstruct the exact generated handler, even if the app has since moved.
fn owned(h: &Value, event: &str, timeout: i32) -> bool {
    let Some(words) = h["command"].as_str().and_then(shlex::split) else {
        return false;
    };
    let Some(path) = words.first().map(Path::new).filter(|p| p.is_absolute()) else {
        return false;
    };
    path.parent()
        .is_some_and(|bin| *h == handler(bin, event, timeout))
}

fn mutate(doc: &mut Value, bin: &Path, add: bool) -> R<usize> {
    let hooks = doc.as_object_mut().ok_or(UNREADABLE)?;
    let mut group = hooks.get(NAME).cloned().unwrap_or_else(|| json!({}));
    let mut count = 0;
    for (event, timeout) in EVENTS {
        let Some(list) = group.get_mut(event).and_then(Value::as_array_mut) else {
            continue;
        };
        let before = list.len();
        list.retain(|h| !owned(h, event, timeout));
        count += before - list.len();
        if before > 0 && list.is_empty() {
            group.as_object_mut().unwrap().remove(event);
        }
    }
    if add {
        if count == 0 && group != json!({}) {
            return Err("An unrelated Antigravity hook is already named jarvis-line.".into());
        }
        for (event, timeout) in EVENTS {
            group
                .as_object_mut()
                .ok_or(UNREADABLE)?
                .entry(event)
                .or_insert_with(|| json!([]))
                .as_array_mut()
                .ok_or(UNREADABLE)?
                .push(handler(bin, event, timeout));
        }
    } else if count == 0 {
        return Ok(0);
    }
    if group == json!({}) {
        hooks.remove(NAME);
    } else {
        hooks.insert(NAME.into(), group);
    }
    Ok(if add { 0 } else { count })
}

pub(super) fn installed(h: &Path, bin: &Path) -> R<bool> {
    let Some((dir, _)) = Dir::home(h)?.walk(&HOME, false)? else {
        return Ok(false);
    };
    let Some((raw, _)) = dir.read(FILE)? else {
        return Ok(false);
    };
    Ok(serde_json::from_slice::<Value>(&raw).is_ok_and(|v| {
        EVENTS.into_iter().all(|(event, timeout)| {
            v[NAME][event]
                .as_array()
                .is_some_and(|list| list.contains(&handler(bin, event, timeout)))
        })
    }))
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
    fn refresh_and_removal_preserve_other_commands_in_the_same_group() {
        let other = json!({"type":"command","command":"./local.sh"});
        let mut doc = json!({});
        mutate(&mut doc, bin(), true).unwrap();
        doc[NAME]["Stop"]
            .as_array_mut()
            .unwrap()
            .push(other.clone());
        doc[NAME]["Other"] = json!([other]);
        let moved = Path::new("/new/bin");
        assert_eq!(mutate(&mut doc, moved, true), Ok(0));
        assert!(doc[NAME]["Stop"].as_array().unwrap().contains(&other));
        assert_eq!(mutate(&mut doc, moved, false), Ok(2));
        assert_eq!(doc, json!({NAME:{"Stop":[other],"Other":[other]}}));
    }

    #[test]
    fn a_foreign_entry_with_the_same_name_is_left_alone() {
        let foreign = json!({NAME:{"Stop":[{"type":"command","timeout":10,
            "command":"/opt/bin/jarvis-line antigravity-hook Stop && ./mine.sh"}]}});
        let mut doc = foreign.clone();
        assert!(mutate(&mut doc, bin(), true).is_err());
        assert_eq!(mutate(&mut doc, bin(), false), Ok(0));
        assert_eq!(doc, foreign);
        assert!(mutate(&mut json!([]), bin(), true).is_err());
    }
}
