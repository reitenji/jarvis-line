//! Claude Code hooks in the user's ~/.claude/settings.json. Only the "hooks"
//! member is rewritten; every other byte of the file is left as the user wrote it.
use super::{
    fs::{Dir, R},
    hooks::cli,
};
use serde_json::{json, value::RawValue, Value};
use std::collections::BTreeMap;
use std::{io, path::Path};

const FILE: &str = "settings.json";
const EVENTS: [(&str, i32); 3] = [("SessionStart", 30), ("Stop", 10), ("PermissionRequest", 5)];
const UNREADABLE: &str = "Could not read Claude Code settings.json; leaving it unchanged.";

fn command(bin: &Path, event: &str) -> String {
    format!("{} claude-hook {event}", cli(bin))
}
fn owned(hook: &Value, bin: &Path, event: &str) -> bool {
    hook.get("type").is_none_or(|v| v == "command") && hook["command"] == command(bin, event)
}
fn has(groups: &Value, bin: &Path, event: &str) -> bool {
    groups.as_array().is_some_and(|a| {
        a.iter().any(|g| {
            g["hooks"]
                .as_array()
                .is_some_and(|h| h.iter().any(|x| owned(x, bin, event)))
        })
    })
}
fn mutate(hooks: &mut Value, bin: &Path, add: bool) -> R<usize> {
    let events = hooks.as_object_mut().ok_or(UNREADABLE)?;
    let mut count = 0;
    for (event, timeout) in EVENTS {
        if add {
            let groups = events.entry(event).or_insert_with(|| json!([]));
            let fresh = json!({"type":"command","command":command(bin, event),"timeout":timeout});
            let list = groups
                .as_array_mut()
                .ok_or_else(|| format!("invalid Claude Code hook list for {event}"))?;
            match list
                .iter_mut()
                .filter_map(|g| g["hooks"].as_array_mut())
                .flatten()
                .find(|x| owned(x, bin, event))
            {
                Some(existing) => *existing = fresh,
                None => list.push(json!({"hooks":[fresh]})),
            }
            continue;
        }
        let Some(list) = events.get_mut(event).and_then(Value::as_array_mut) else {
            continue;
        };
        list.retain_mut(|g| {
            let Some(handlers) = g["hooks"].as_array_mut() else {
                return true;
            };
            let before = handlers.len();
            handlers.retain(|x| !owned(x, bin, event));
            count += before - handlers.len();
            // Keep a group that still holds someone else's hook or setting.
            before == handlers.len()
                || !handlers.is_empty()
                || g.as_object()
                    .is_some_and(|o| o.keys().any(|k| k != "matcher" && k != "hooks"))
        });
        if list.is_empty() {
            events.remove(event);
        }
    }
    Ok(count)
}

/// Apply `edit` to the "hooks" member and return the new document, or None when nothing changed.
fn splice(text: &str, edit: impl FnOnce(&mut Value) -> R<usize>) -> R<(usize, Option<String>)> {
    let members: BTreeMap<String, &RawValue> =
        serde_json::from_str(text).map_err(|_| UNREADABLE)?;
    // Raw members borrow from `text`, so their addresses give exact byte ranges.
    let span = |r: &RawValue| {
        let start = r.get().as_ptr() as usize - text.as_ptr() as usize;
        start..start + r.get().len()
    };
    let current = members.get("hooks").copied();
    let mut hooks: Value = match current {
        Some(r) => serde_json::from_str(r.get()).map_err(|_| UNREADABLE)?,
        None => json!({}),
    };
    let before = hooks.clone();
    let count = edit(&mut hooks)?;
    if hooks == before {
        return Ok((count, None));
    }
    let body = serde_json::to_string_pretty(&hooks)
        .map_err(|e| e.to_string())?
        .replace('\n', "\n  ");
    let out = match (current, members.values().map(|r| span(r).end).max()) {
        (Some(r), _) => {
            let s = span(r);
            format!("{}{body}{}", &text[..s.start], &text[s.end..])
        }
        (None, Some(end)) => format!("{},\n  \"hooks\": {body}{}", &text[..end], &text[end..]),
        (None, None) => format!("{{\n  \"hooks\": {body}\n}}\n"),
    };
    // Never publish a document that the next reader could not parse.
    match serde_json::from_str::<Value>(&out) {
        Ok(v) if v["hooks"] == hooks => Ok((count, Some(out))),
        _ => Err(UNREADABLE.into()),
    }
}

pub(super) fn installed(h: &Path, bin: &Path) -> R<bool> {
    let Some((dir, _)) = Dir::home(h)?.dir(".claude", false)? else {
        return Ok(false);
    };
    let Some((raw, _)) = dir.read(FILE)? else {
        return Ok(false);
    };
    Ok(serde_json::from_slice::<Value>(&raw)
        .is_ok_and(|v| has(&v["hooks"][EVENTS[0].0], bin, EVENTS[0].0)))
}

pub(super) fn edit(h: &Path, bin: &Path, add: bool) -> R<usize> {
    let Some((dir, _)) = Dir::home(h)?.dir(".claude", add)? else {
        return Ok(0);
    };
    Dir::lock(&dir.0)?;
    let original = dir.read(FILE)?.map(|v| v.0);
    if original.is_none() && !add {
        return Ok(0);
    }
    let text = match &original {
        Some(b) => std::str::from_utf8(b).map_err(|_| UNREADABLE)?,
        None => "{}",
    };
    let (count, next) = splice(text, |hooks| mutate(hooks, bin, add))?;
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
        splice(text, |h| mutate(h, bin(), true)).unwrap().1.unwrap()
    }
    fn remove(text: &str) -> (usize, String) {
        let (n, out) = splice(text, |h| mutate(h, bin(), false)).unwrap();
        (n, out.unwrap())
    }

    #[test]
    fn install_touches_only_the_hooks_member() {
        let original = "{\n    \"zeta\": 1,\n    \"model\": \"x\",  \"env\": {\"B\": \"2\", \"A\": \"1\"}\n}\n";
        let next = install(original);
        let (head, tail) = original.rsplit_once("\n}").unwrap();
        assert!(next.starts_with(head) && next.ends_with(&format!("\n}}{tail}")));
        let v: Value = serde_json::from_str(&next).unwrap();
        for (event, timeout) in EVENTS {
            let hook = &v["hooks"][event][0]["hooks"][0];
            assert_eq!(hook["timeout"], timeout);
            assert_eq!(
                hook["command"],
                format!("'/opt/Jarvis Line/bin/jarvis-line' claude-hook {event}")
            );
        }
        // A second install has nothing to change.
        assert!(splice(&next, |h| mutate(h, bin(), true))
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
        assert!(has(&v["hooks"]["SessionStart"], bin(), "SessionStart"));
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
            assert!(splice(text, |h| mutate(h, bin(), true)).is_err(), "{text}");
        }
    }
}
