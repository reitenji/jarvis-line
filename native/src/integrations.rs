//! Speech policy for the two desktop integrations. Persist individual fields so
//! an atomic config patch cannot overwrite another provider's concurrent edit.
use serde_json::{json, Value};
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
pub mod rules;

pub const SOURCES: [&str; 3] = ["codex", "claude", "antigravity"];

fn setting<'a>(cfg: &'a Value, source: &str, name: &str) -> &'a Value {
    &cfg[format!("integration_{source}_{name}")]
}

pub fn enabled(cfg: &Value, source: &str) -> bool {
    setting(cfg, source, "enabled")
        .as_bool()
        .unwrap_or(source == "codex")
}

pub fn subagents(cfg: &Value, source: &str) -> bool {
    setting(cfg, source, "subagents").as_bool().unwrap_or(false)
}

fn local_mode<'a>(cfg: &'a Value, source: &str) -> &'a str {
    setting(cfg, source, "speak_mode")
        .as_str()
        .unwrap_or("inherit")
}

pub fn speech_mode<'a>(cfg: &'a Value, source: &str) -> &'a str {
    let global = cfg["speak_mode"].as_str().unwrap_or("final_only");
    if ["off", "silent", "disabled"]
        .iter()
        .any(|s| global.trim().eq_ignore_ascii_case(s))
    {
        return "off";
    }
    match local_mode(cfg, source) {
        mode @ ("final_only" | "commentary_and_final" | "off") => mode,
        _ => global,
    }
}

/// Exclude backlog accumulated while a provider or its child sessions were muted.
pub fn stamp_activation(previous: &Value, next: &mut Value, now_ms: i64) {
    for source in SOURCES {
        let muted =
            |cfg: &Value| cfg["speech_enabled"] == false || speech_mode(cfg, source) == "off";
        if enabled(next, source)
            && (!enabled(previous, source) || (muted(previous) && !muted(next)))
        {
            next[format!("integration_{source}_enabled_since_ms")] = now_ms.into();
        }
        if !subagents(previous, source) && subagents(next, source) {
            next[format!("integration_{source}_subagents_since_ms")] = now_ms.into();
        }
    }
}
pub fn active_since(cfg: &Value, source: &str, child: bool) -> i64 {
    transcript_since(cfg, source, child, i64::MAX)
}

/// While snoozed, route fresh records through admission for the muted trace.
/// Once the timer ends, reject late writes dating from the silent interval.
pub fn transcript_since(cfg: &Value, source: &str, child: bool, observed_ms: i64) -> i64 {
    let start = setting(cfg, source, "enabled_since_ms")
        .as_i64()
        .unwrap_or(0)
        .max(rules::resume_at(cfg, observed_ms));
    if child {
        start.max(
            setting(cfg, source, "subagents_since_ms")
                .as_i64()
                .unwrap_or(0),
        )
    } else {
        start
    }
}
pub fn snapshot(cfg: &Value, codex_registered: bool, claude_registered: bool) -> Value {
    let mut result = json!({});
    for (name, registered) in SOURCES
        .into_iter()
        .zip([codex_registered, claude_registered])
    {
        result[name] = json!({"enabled": enabled(cfg,name), "subagents":subagents(cfg,name),
            "speak_mode":local_mode(cfg,name), "registered":registered});
    }
    result
}

/// One assistant's settings as reported by `integrations get`.
pub fn entry(cfg: &Value, name: &str, registered: bool) -> Value {
    json!({"enabled": enabled(cfg,name), "subagents":subagents(cfg,name),
        "speak_mode":local_mode(cfg,name), "registered":registered})
}

pub fn patch(input: &Value) -> Result<Value, String> {
    let mut edits = json!({});
    for (source, fields) in input.as_object().ok_or("Expected an integrations object")? {
        if !SOURCES.contains(&source.as_str()) {
            return Err(format!("Unknown assistant: {source}"));
        }
        for (name, value) in fields
            .as_object()
            .ok_or("Expected a settings object for each assistant")?
        {
            let valid = match name.as_str() {
                "enabled" | "subagents" => value.is_boolean(),
                "speak_mode" => matches!(
                    value.as_str(),
                    Some("inherit" | "final_only" | "commentary_and_final" | "off")
                ),
                _ => false,
            };
            if !valid {
                return Err(format!("Invalid integration setting: {source}.{name}"));
            }
            edits[format!("integration_{source}_{name}")] = value.clone();
        }
    }
    Ok(edits)
}

pub fn codex_child_source(source: &Value) -> bool {
    source == "subagent" || source.get("subagent").is_some_and(|value| !value.is_null())
}

/// Source of a Codex transcript. A fork's first header identifies the child.
/// Additional headers and messages may be a verbatim copy of its parent's run.
#[derive(Default)]
pub struct CodexOrigin {
    classified: bool,
    child_id: Option<String>,
    history: bool,
    live_boundary: bool,
    cwd: Option<PathBuf>,
}

impl CodexOrigin {
    fn observe(&mut self, record: &Value) {
        let p = &record["payload"];
        if record["type"] == "session_meta" {
            if !self.classified {
                self.classified = true;
                self.cwd = rules::cwd(p).map(Path::to_owned);
                if codex_child_source(&p["source"]) {
                    self.child_id = Some(p["id"].as_str().unwrap_or("").to_owned());
                }
            } else if !self.live_boundary && self.child_id.is_some() {
                // A second header is copied history until a child-specific live marker.
                self.history = true;
            }
        } else if record["type"] == "turn_context" && !self.history {
            if let Some(path) = rules::cwd(p) {
                self.cwd = Some(path.to_owned());
            }
        } else if record["type"] == "event_msg"
            && p["type"] == "thread_settings_applied"
            && self
                .child_id
                .as_deref()
                .is_some_and(|id| !id.is_empty() && p["thread_id"] == id)
        {
            self.history = false;
            self.live_boundary = true;
        }
    }

    pub fn accepts(&mut self, record: &Value, include_subagents: bool) -> bool {
        self.observe(record);
        self.child_id.is_none() || (include_subagents && !self.history)
    }

    pub fn is_child(&self) -> bool {
        self.child_id.is_some()
    }
    pub fn cwd(&self) -> Option<&Path> {
        self.cwd.as_deref()
    }
    pub fn child_header(file: &mut File) -> io::Result<bool> {
        Ok(Self::header(file)?.is_child())
    }
    pub fn header(file: &mut File) -> io::Result<Self> {
        let position = file.stream_position()?;
        file.rewind()?;
        let mut first = Vec::new();
        let result =
            BufReader::new((&mut *file).take(16 * 1024 * 1024)).read_until(b'\n', &mut first);
        file.seek(SeekFrom::Start(position))?;
        result?;
        let mut origin = Self::default();
        if let Ok(v) = serde_json::from_slice(&first) {
            origin.observe(&v);
        }
        Ok(origin)
    }

    /// Recover origin state before a resumed tail; preserve the tail's byte offset.
    pub fn from_file(file: &mut File) -> io::Result<Self> {
        let offset = file.stream_position()?;
        file.rewind()?;
        let result: io::Result<Self> = (|| {
            let mut state = Self::default();
            let mut reader = BufReader::new((&mut *file).take(offset));
            let mut buf = Vec::new();
            // Metadata may contain large instructions. Keep allocations bounded even
            // for oversized data/tool records in the inherited part of the transcript.
            const LIMIT: u64 = 16 * 1024 * 1024;
            loop {
                buf.clear();
                let n = (&mut reader).take(LIMIT).read_until(b'\n', &mut buf)?;
                if n == 0 {
                    break;
                }
                if buf.last() != Some(&b'\n') {
                    if n as u64 == LIMIT {
                        reader.skip_until(b'\n')?;
                        continue;
                    }
                    break;
                }
                if !state.classified
                    || buf.windows(12).any(|w| w == b"session_meta")
                    || buf.windows(23).any(|w| w == b"thread_settings_applied")
                {
                    if let Ok(v) = serde_json::from_slice(&buf) {
                        state.observe(&v)
                    }
                }
                if state.child_id.is_none() || state.live_boundary {
                    break;
                }
            }
            Ok(state)
        })();
        file.seek(SeekFrom::Start(offset))?;
        let mut state = result?;
        // Most sessions are long: recover the current turn from a bounded tail
        // and otherwise retain the first session header's working directory.
        if !state.history && offset > 0 {
            if let Some(path) = rules::recent_cwd(file, false)? {
                state.cwd = Some(path);
            }
        }
        Ok(state)
    }
}

pub fn source_of_key(key: &str) -> Option<&str> {
    let (source, _) = key.split_once(':')?;
    SOURCES.contains(&source).then_some(source)
}
fn safe_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}
fn claude_id(session: &str, agent: Option<&str>) -> Option<String> {
    if !safe_id(session) {
        return None;
    }
    let mut key = format!("claude:{}", session.to_ascii_lowercase());
    if let Some(id) = agent {
        let id = id.strip_prefix("agent-").unwrap_or(id);
        if !safe_id(id) {
            return None;
        }
        key.push_str("/agent:agent-");
        key.push_str(id);
    }
    Some(key)
}
pub fn claude_key(root: &std::path::Path, path: &std::path::Path) -> Option<(String, bool)> {
    let rel = path.strip_prefix(root).ok()?;
    let components: Vec<_> = rel.iter().map(|c| c.to_str()).collect::<Option<_>>()?;
    match components.as_slice() {
        [_, file] => Some((claude_id(file.strip_suffix(".jsonl")?, None)?, false)),
        [_, session, "subagents", file] => {
            let agent = file.strip_suffix(".jsonl")?.strip_prefix("agent-")?;
            Some((claude_id(session, Some(agent))?, true))
        }
        _ => None,
    }
}
/// Antigravity names a delegated conversation by its own ID and its root's.
pub fn antigravity_hook_key(p: &Value) -> Option<(String, bool)> {
    let id = p["conversationId"].as_str().filter(|id| safe_id(id))?;
    let child = p["rootConversationId"]
        .as_str()
        .is_some_and(|root| !root.eq_ignore_ascii_case(id));
    Some((format!("antigravity:{}", id.to_ascii_lowercase()), child))
}
pub fn claude_hook_key(p: &Value) -> Option<String> {
    let agent = match p.get("agent_id") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_str()?),
    };
    claude_id(p["session_id"].as_str()?, agent)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn providers_have_independent_settings_and_global_off_wins() {
        let mut cfg = json!({"speak_mode":"final_only"});
        assert!(enabled(&cfg, "codex"));
        assert!(!enabled(&cfg, "claude"));
        assert!(!subagents(&cfg, "codex"));
        assert!(!subagents(&cfg, "claude"));
        let edit =
            patch(&json!({"claude":{"enabled":true,"speak_mode":"commentary_and_final"}})).unwrap();
        cfg.as_object_mut()
            .unwrap()
            .extend(edit.as_object().unwrap().clone());
        assert_eq!(speech_mode(&cfg, "codex"), "final_only");
        assert_eq!(speech_mode(&cfg, "claude"), "commentary_and_final");
        assert_eq!(snapshot(&cfg, false, true)["claude"]["registered"], true);
        cfg["speak_mode"] = "off".into();
        assert_eq!(speech_mode(&cfg, "claude"), "off");
        for bad in [
            json!({"claude":{"registered":true}}),
            json!({"other":{}}),
            json!({"claude":{"enabled":"true"}}),
            json!({"codex":{"speak_mode":"sometimes"}}),
        ] {
            assert!(patch(&bad).is_err());
        }
    }

    #[test]
    fn fork_history_is_not_live_child_speech_even_after_reattach() {
        let child = json!({"type":"session_meta","payload":{"id":"child","source":{"subagent":{"thread_spawn":{"parent_thread_id":"parent"}}}}});
        let parent = json!({"type":"session_meta","payload":{"id":"parent","source":"cli"}});
        let final_line = json!({"type":"response_item","payload":{"phase":"final_answer"}});
        let marker = json!({"type":"event_msg","payload":{"type":"thread_settings_applied","thread_id":"child"}});
        let mut file = tempfile::tempfile().unwrap();
        for v in [&child, &parent, &final_line] {
            writeln!(&mut file, "{v}").unwrap();
        }
        let offset = file.stream_position().unwrap();
        let mut origin = CodexOrigin::from_file(&mut file).unwrap();
        assert_eq!(file.stream_position().unwrap(), offset);
        assert!(!origin.accepts(&final_line, true));
        origin.accepts(&marker, true);
        assert!(!origin.accepts(&final_line, false));
        assert!(origin.accepts(&final_line, true));
        let mut legacy = CodexOrigin::default();
        assert!(legacy.accepts(&final_line, false));
    }
}

#[cfg(test)]
mod routing_tests {
    use super::*;
    #[test]
    fn claude_nested_paths_match_hook_keys_without_cross_agent_collisions() {
        let root = std::path::Path::new("projects");
        let child =
            claude_key(root, &root.join("example/parent/subagents/agent-ab7.jsonl")).unwrap();
        assert_eq!(child, (String::from("claude:parent/agent:agent-ab7"), true));
        assert_eq!(
            claude_hook_key(&json!({"session_id":"parent","agent_id":"ab7"})).as_deref(),
            Some(child.0.as_str())
        );
        assert!(claude_key(root, &root.join("example/parent/backup/agent-ab7.jsonl")).is_none());
        assert!(claude_hook_key(&json!({"session_id":"parent","agent_id":"../ab7"})).is_none());
    }
    #[test]
    fn speech_unmute_marks_only_affected_providers_and_keeps_child_cutoffs() {
        let mut cfg = json!({"integration_claude_enabled":true, "integration_claude_subagents":true,
            "integration_antigravity_enabled":true,
            "integration_claude_subagents_since_ms":500, "integration_codex_speak_mode":"off"});
        let old = cfg.clone();
        cfg["integration_codex_speak_mode"] = "inherit".into();
        stamp_activation(&old, &mut cfg, 1000);
        assert_eq!(active_since(&cfg, "codex", false), 1000);
        assert_eq!(active_since(&cfg, "claude", false), 0);
        assert_eq!(active_since(&cfg, "claude", true), 500);

        for (key, muted) in [
            ("speech_enabled", json!(false)),
            ("speak_mode", json!("off")),
        ] {
            let mut old = cfg.clone();
            old[key] = muted;
            let mut next = cfg.clone();
            stamp_activation(&old, &mut next, 2000);
            for source in SOURCES {
                assert_eq!(active_since(&next, source, false), 2000);
                assert_eq!(active_since(&next, source, true), 2000);
            }
            let mut edit = next.clone();
            edit["speed"] = 1.2.into();
            stamp_activation(&next, &mut edit, 3000);
            assert_eq!(active_since(&edit, "codex", false), 2000);
        }
    }
    #[test]
    fn reenable_marks_only_the_transition_to_enabled() {
        let previous = json!({});
        let mut next = json!({"integration_claude_enabled":true});
        stamp_activation(&previous, &mut next, 1000);
        let old = next.clone();
        next["integration_claude_subagents"] = true.into();
        stamp_activation(&old, &mut next, 2000);
        assert_eq!(active_since(&next, "claude", false), 1000);
        assert_eq!(active_since(&next, "claude", true), 2000);
        assert_eq!(active_since(&next, "codex", false), 0);
    }
}
