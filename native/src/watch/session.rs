//! Shared SessionStart dispatch. Persist only session and profile digests, never the hook body.
use super::{digest, events, now, stopped, Store, STATE};
use jarvis_line_native::integrations;
use serde_json::{json, Value};
use std::io::{self, IsTerminal, Read};

pub(crate) fn input() -> Value {
    let stdin = io::stdin();
    if stdin.is_terminal() {
        return Value::Null;
    }
    let mut bytes = Vec::new();
    if stdin
        .lock()
        .take(1_048_577)
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() > 1_048_576
    {
        return Value::Null;
    }
    let Ok(p) = serde_json::from_slice::<Value>(&bytes) else {
        return Value::Null;
    };
    if p["hook_event_name"] != "SessionStart" {
        return Value::Null;
    }
    let Some(id) = p["session_id"].as_str().filter(|id| events::safe_id(id)) else {
        return Value::Null;
    };
    let source = if p["source"] == "resume" {
        "resume"
    } else {
        "startup"
    };
    json!({"hook_event_name":"SessionStart","source":source,"session_id":id})
}

const RETAIN_MS: i64 = 30 * 86_400_000;

fn unchanged(entry: &Value, fingerprint: &str, stamp: i64) -> bool {
    entry["profile"] == fingerprint
        && entry["ms"]
            .as_i64()
            .is_some_and(|t| (0..RETAIN_MS).contains(&stamp.saturating_sub(t)))
}

#[test]
fn old_or_invalid_timestamps_do_not_suppress_delivery() {
    let stamp = RETAIN_MS + 100;
    for ms in [json!(99), json!(100), json!(stamp + 1), Value::Null] {
        assert!(!unchanged(&json!({"profile":"abc","ms":ms}), "abc", stamp));
    }
    assert!(unchanged(
        &json!({"profile":"abc","ms":stamp}),
        "abc",
        stamp
    ));
}

pub(super) fn send(store: &Store, cfg: &Value, agent: &str, p: &Value) -> io::Result<()> {
    let _lock = store.lock()?;
    let mut state = store.state()?;
    let context = if stopped(&state) {
        None
    } else {
        integrations::session_context(cfg, agent)
    };
    let Some(session) = p["session_id"].as_str() else {
        if let Some(text) = context {
            integrations::write_context(&text);
        }
        return Ok(());
    };
    let key = digest(&[agent, session, p["agent_id"].as_str().unwrap_or("")], 32);
    let stamp = now();
    let entries = &mut state["__speech_sessions__"];
    if !entries.is_object() {
        *entries = json!({});
    }
    // A normal resume can retain instructions without sending them again.
    let has_context = context.is_some();
    let mut emit = false;
    if let Some(text) = context {
        let fingerprint = digest(&[&text], 32);
        // A resume keeps prior developer context. Compaction, clear and forks can lose it.
        if p["source"] != "resume" || !unchanged(&entries[&key], &fingerprint, stamp) {
            integrations::write_context(&text);
            emit = true;
        }
        entries[&key] = json!({"profile":fingerprint,"ms":stamp});
    } else if let Some(entries) = entries.as_object_mut() {
        entries.remove(&key);
    }
    events::prune(entries, Some("ms"), stamp - RETAIN_MS, 512);
    let hooks = &mut state["__speech_hooks__"];
    if !hooks.is_object() {
        *hooks = json!({});
    }
    if !hooks[agent].is_object() {
        hooks[agent] = json!({});
    }
    hooks[agent]["session_ms"] = stamp.into();
    hooks[agent]["sent"] = emit.into();
    hooks[agent]["has_context"] = has_context.into();
    store.save(STATE, &state)
}
