//! Preserve unrelated Claude settings while managing this installation's three hooks.
use serde_json::{json, value::RawValue, Value};
use std::collections::BTreeMap;
type R<T> = Result<T, String>;
const EVENTS: [(&str, i32); 3] = [("SessionStart", 30), ("Stop", 10), ("PermissionRequest", 5)];
const UNREADABLE: &str = "Could not read Claude Code settings.json; leaving it unchanged.";

fn owned(hook: &Value, expected: &Value) -> bool {
    hook.get("type").is_none_or(|v| v == "command")
        && hook["command"] == expected["command"]
        && hook.get("args") == expected.get("args")
}
fn has(groups: &Value, expected: &Value) -> bool {
    groups.as_array().is_some_and(|a| {
        a.iter().any(|g| {
            g["hooks"]
                .as_array()
                .is_some_and(|h| h.iter().any(|x| owned(x, expected)))
        })
    })
}
fn mutate(hooks: &mut Value, command: &impl Fn(&str) -> Value, add: bool) -> R<usize> {
    let events = hooks.as_object_mut().ok_or(UNREADABLE)?;
    let mut count = 0;
    for (event, timeout) in EVENTS {
        let expected = command(event);
        if add {
            let groups = events.entry(event).or_insert_with(|| json!([]));
            let mut fresh = expected.clone();
            fresh["type"] = "command".into();
            fresh["timeout"] = timeout.into();
            let list = groups
                .as_array_mut()
                .ok_or_else(|| format!("invalid Claude Code hook list for {event}"))?;
            match list
                .iter_mut()
                .filter_map(|g| g.get_mut("hooks").and_then(Value::as_array_mut))
                .flatten()
                .find(|x| owned(x, &expected))
            {
                Some(existing) => *existing = fresh,
                None => list.push(json!({"hooks":[fresh]})),
            }
            continue;
        }
        let Some(list) = events.get_mut(event).and_then(Value::as_array_mut) else {
            continue;
        };
        let had_groups = !list.is_empty();
        list.retain_mut(|g| {
            let Some(handlers) = g.get_mut("hooks").and_then(Value::as_array_mut) else {
                return true;
            };
            let before = handlers.len();
            handlers.retain(|x| !owned(x, &expected));
            count += before - handlers.len();
            // Keep a group that still holds someone else's hook or setting.
            before == handlers.len()
                || !handlers.is_empty()
                || g.as_object()
                    .is_some_and(|o| o.keys().any(|k| k != "matcher" && k != "hooks"))
        });
        if had_groups && list.is_empty() {
            events.remove(event);
        }
    }
    Ok(count)
}

/// Apply `edit` to the "hooks" member and return the new document, or None when nothing changed.
pub fn splice(
    text: &str,
    command: impl Fn(&str) -> Value,
    add: bool,
) -> R<(usize, Option<String>)> {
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
    let count = mutate(&mut hooks, &command, add)?;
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

pub fn has_owned(settings: &Value, command: impl Fn(&str) -> Value) -> bool {
    EVENTS
        .iter()
        .any(|(event, _)| has(&settings["hooks"][event], &command(event)))
}
pub fn installed(settings: &Value, command: impl Fn(&str) -> Value) -> bool {
    EVENTS
        .iter()
        .all(|(event, _)| has(&settings["hooks"][event], &command(event)))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn command(event: &str) -> Value {
        json!({"command":"jarvis line","args":["claude-hook",event]})
    }
    #[test]
    fn exec_hooks_match_their_argv_and_preserve_foreign_groups() {
        let before = r#"{"theme":"a", "hooks":{"SessionStart":["unknown",{},{"hooks":[{"type":"command","command":"jarvis line","args":["someone-else"]}]}],"Stop":[]}}"#;
        let (_, out) = splice(before, command, true).unwrap();
        let raw = out.unwrap();
        let mut doc: Value = serde_json::from_str(&raw).unwrap();
        assert!(installed(&doc, command));
        doc["hooks"]["Stop"] = json!([]);
        assert!(!installed(&doc, command));
        let (count, out) = splice(&raw, command, false).unwrap();
        let reduced: Value = serde_json::from_str(&out.unwrap()).unwrap();
        assert_eq!(count, 3);
        assert_eq!(
            reduced["hooks"]["SessionStart"],
            serde_json::from_str::<Value>(before).unwrap()["hooks"]["SessionStart"]
        );
        assert_eq!(reduced["theme"], "a");
        let incomplete = r#"{"hooks":{"SessionStart":[]}}"#;
        assert!(splice(incomplete, command, false).unwrap().1.is_none());
    }
}
