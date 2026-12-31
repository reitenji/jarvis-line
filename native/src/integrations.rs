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

pub fn spoken_limit(cfg: &Value, source: &str) -> usize {
    SOURCES
        .contains(&source)
        .then(|| setting(cfg, source, "max_spoken_chars").as_u64())
        .flatten()
        .filter(|&n| n <= 16384)
        .or_else(|| cfg["max_spoken_chars"].as_u64())
        .unwrap_or(240) as usize
}

pub fn limit_line(line: &str, max: usize) -> String {
    if max > 0 && line.chars().nth(max).is_some() {
        format!(
            "{}…",
            line.chars().take(max - 1).collect::<String>().trim_end()
        )
    } else {
        line.to_owned()
    }
}

pub fn subagents(cfg: &Value, source: &str) -> bool {
    setting(cfg, source, "subagents").as_bool().unwrap_or(false)
}

pub fn request_enabled(cfg: &Value, source: &str, kind: &str, child: bool) -> bool {
    if let Some(events) = child
        .then(|| crate::speech_profiles::subagent_events(cfg, source))
        .flatten()
    {
        let name = match kind {
            "permission_request" => "permissions",
            "input_required" => "questions",
            _ => return false,
        };
        return events.iter().any(|e| e == name);
    }
    let enabled = local_mode(cfg, source) == "requests_only"
        || setting(cfg, source, "attention_enabled")
            .as_bool()
            .unwrap_or(cfg["attention_enabled"] == true);
    enabled
        && match setting(cfg, source, "request_kind").as_str() {
            None | Some("both") => true,
            Some(selected) => selected == kind,
        }
}

fn local_mode<'a>(cfg: &'a Value, source: &str) -> &'a str {
    setting(cfg, source, "speak_mode")
        .as_str()
        .unwrap_or("inherit")
}

fn event_mode<'a>(cfg: &'a Value, source: &str, child: bool) -> &'a str {
    if let Some(events) = child
        .then(|| crate::speech_profiles::subagent_events(cfg, source))
        .flatten()
    {
        let has = |name: &str| events.iter().any(|e| e == name);
        return match (has("progress"), has("results")) {
            (true, true) => "commentary_and_final",
            (true, false) => "commentary_only",
            (false, true) => "final_only",
            (false, false) if events.is_empty() => "off",
            _ => "requests_only",
        };
    }
    local_mode(cfg, source)
}

pub fn speech_mode<'a>(cfg: &'a Value, source: &str) -> &'a str {
    speech_mode_for(cfg, source, false)
}

pub fn speech_mode_for<'a>(cfg: &'a Value, source: &str, child: bool) -> &'a str {
    let global = cfg["speak_mode"].as_str().unwrap_or("final_only");
    if ["off", "silent", "disabled"]
        .iter()
        .any(|s| global.trim().eq_ignore_ascii_case(s))
    {
        return "off";
    }
    match event_mode(cfg, source, child) {
        mode @ ("final_only"
        | "commentary_only"
        | "commentary_and_final"
        | "requests_only"
        | "off") => mode,
        _ => global,
    }
}

/// Only send the selected profile to an assistant that opted into SessionStart instructions.
pub fn session_context(cfg: &Value, source: &str) -> Option<String> {
    use crate::speech_profiles;
    if !matches!(source, "codex" | "claude")
        || setting(cfg, source, "instruction_mode") != "automatic"
        || !enabled(cfg, source)
        || cfg["speech_enabled"] == false
        || matches!(speech_mode(cfg, source), "off" | "requests_only")
        || cfg
            .get("speech_profiles")
            .is_some_and(|profiles| !speech_profiles::valid(profiles))
    {
        return None;
    }
    if !speech_profiles::valid_language(speech_profiles::language(cfg, source)) {
        return None;
    }
    Some(speech_profiles::instruction_text(cfg, source, false))
}

/// Expose only the known timestamps and outcome, never the rest of the runtime state.
pub fn speech_hook_status(state: &Value, cfg: &Value) -> Value {
    let mut report = json!({});
    for agent in SOURCES {
        let entry = &state["__speech_hooks__"][agent];
        for field in ["session_ms", "played_ms"] {
            if let Some(ms) = entry[field].as_u64() {
                report[agent][field] = ms.into();
            }
        }
        if let Some(sent) = entry["sent"].as_bool() {
            report[agent]["sent"] = sent.into();
        }
        let session_since = setting(cfg, agent, "delivery_since_ms")
            .as_i64()
            .unwrap_or(0)
            .max(
                setting(cfg, agent, "enabled_since_ms")
                    .as_i64()
                    .unwrap_or(0),
            );
        let since = active_since(cfg, agent, false)
            .max(rules::runtime_cutoff(state).saturating_add(1))
            .max(session_since);
        if entry["session_ms"]
            .as_i64()
            .is_some_and(|ms| ms > 0 && ms >= session_since)
            && (setting(cfg, agent, "instruction_mode") != "automatic"
                || entry["has_context"] != false)
        {
            report[agent]["current_session"] = true.into();
        }
        if let (
            Some(
                outcome @ ("completed" | "failed" | "cancelled" | "device_unavailable"
                | "model_unavailable" | "muted"),
            ),
            Some(queued),
            Some(at),
        ) = (
            entry["outcome"].as_str(),
            entry["observed_ms"].as_i64(),
            entry["outcome_ms"].as_i64(),
        ) {
            // Stop Speaking cancels an older job. The cancellation itself
            // is fresh, but the old job can never confirm playback.
            let cancelled =
                outcome == "cancelled" && queued >= session_since && at >= since.saturating_sub(1);
            if queued > 0 && at >= queued && (queued >= since || cancelled) {
                report[agent]["outcome"] = outcome.into();
                report[agent]["outcome_ms"] = at.into();
            }
        }
    }
    report
}

pub fn write_context(context: &str) {
    use std::io::Write;
    let response = json!({"hookSpecificOutput":{
        "hookEventName":"SessionStart",
        "additionalContext":context
    }});
    let _ = writeln!(io::stdout().lock(), "{response}");
}

/// Exact, nonnegative timestamps written by speech activation and guided setup.
/// Uninstall ownership checks may recognize only these internal fields.
pub fn is_activation_stamp(key: &str, value: &Value) -> bool {
    value.as_i64().is_some_and(|n| n >= 0)
        && SOURCES.iter().any(|source| {
            [
                "enabled_since_ms",
                "delivery_since_ms",
                "subagents_since_ms",
            ]
            .iter()
            .any(|suffix| key == format!("integration_{source}_{suffix}"))
        })
}

/// Exclude backlog accumulated while a provider or its child sessions were muted.
pub fn stamp_activation(previous: &Value, next: &mut Value, now_ms: i64) {
    for source in SOURCES {
        // Pin the old effective project choice before a speaker edit can change it.
        let project = format!("integration_{source}_announce_project");
        if previous[&project] == true
            && next[&project] == true
            && setting(previous, source, "announce_speaker")
                != setting(next, source, "announce_speaker")
        {
            next[&project] = crate::speech_profiles::project_announcement(previous, source).into();
        }
        let muted = |cfg: &Value, child| {
            cfg["speech_enabled"] == false || speech_mode_for(cfg, source, child) == "off"
        };
        if enabled(next, source)
            && (!enabled(previous, source)
                || (muted(previous, false) && !muted(next, false))
                || setting(previous, source, "notifications")
                    != setting(next, source, "notifications"))
        {
            next[format!("integration_{source}_enabled_since_ms")] = now_ms.into();
        }
        let profile = crate::speech_profiles::selected;
        let language = crate::speech_profiles::language;
        if setting(previous, source, "notifications") != setting(next, source, "notifications")
            || profile(previous, source) != profile(next, source)
            || ["progress", "results", "questions", "permissions"]
                .iter()
                .any(|event| {
                    crate::speech_profiles::event_profile(previous, source, event)
                        != crate::speech_profiles::event_profile(next, source, event)
                })
            || language(previous, source) != language(next, source)
            || setting(previous, source, "instruction_mode")
                != setting(next, source, "instruction_mode")
            || crate::speech_profiles::assistant_boost(previous, source)
                != crate::speech_profiles::assistant_boost(next, source)
            || setting(previous, source, "volume_percent")
                != setting(next, source, "volume_percent")
            || speech_mode(previous, source) != speech_mode(next, source)
            || previous["output_device"] != next["output_device"]
            || (profile(next, source)["voice"].is_null()
                && [
                    "tts",
                    "system_voice",
                    "macos_voice",
                    "voice",
                    "piper_model_path",
                    "model_path",
                    "command",
                ]
                .iter()
                .any(|k| previous[*k] != next[*k]))
        {
            next[format!("integration_{source}_delivery_since_ms")] = now_ms.into();
        }
        if subagents(next, source)
            && (!subagents(previous, source)
                || (muted(previous, true) && !muted(next, true))
                || setting(previous, source, "subagent_events")
                    != setting(next, source, "subagent_events"))
        {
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
                    Some(
                        "inherit"
                            | "final_only"
                            | "commentary_only"
                            | "commentary_and_final"
                            | "requests_only"
                            | "off"
                    )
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

/// Directed agent messages are inbox copies, even in the parent's transcript.
/// A child's own assistant output is governed by that session's opt-in.
pub fn codex_agent_input(item: &Value) -> bool {
    item["type"] == "agent_message"
        && (!item["author"].is_null()
            || !item["recipient"].is_null()
            || item["content"]
                .as_array()
                .is_some_and(|parts| parts.iter().any(|part| part["type"] == "input_text")))
}

/// Source of a Codex transcript. A fork's first header identifies the child.
/// Additional headers and messages may be a verbatim copy of its parent's run.
#[derive(Default)]
pub struct CodexOrigin {
    classified: bool,
    role: Option<&'static str>,
    child_id: Option<String>,
    history: bool,
    live_boundary: bool,
    cwd: Option<PathBuf>,
    turn_hash: Option<String>,
    last_summary: Option<String>,
}

impl CodexOrigin {
    fn turn_id(record: &Value) -> Option<&str> {
        record["payload"]["turn_id"]
            .as_str()
            .or_else(|| record["turn_id"].as_str())
            .filter(|id| !id.is_empty() && id.len() <= 128)
    }

    fn observe(&mut self, record: &Value) {
        let p = &record["payload"];
        let started = record["type"] == "session_meta"
            || (record["type"] == "event_msg" && p["type"] == "task_started");
        if started
            || record["type"] == "turn_context"
            || (record["type"] == "response_item" && p["role"] == "user")
        {
            // The user prompt can follow task_started without repeating its ID.
            let id = Self::turn_id(record);
            if started || id.is_some() || self.last_summary.is_some() {
                self.turn_hash = id.map(|v| rules::hash(v.as_bytes()));
            }
            self.last_summary = None;
        }
        if record["type"] == "session_meta" {
            if !self.classified {
                let source = &p["source"];
                let child = codex_child_source(source);
                // Blank or unrecognized structured sources cannot establish a parent session.
                self.classified = child || source.as_str().is_some_and(|s| !s.trim().is_empty());
                self.cwd = rules::cwd(p).map(Path::to_owned);
                if child {
                    self.role = rules::speakers::role(p);
                    self.child_id = Some(p["id"].as_str().unwrap_or("").to_owned());
                }
            } else if !self.live_boundary && self.child_id.is_some() {
                // A second header is copied history until a child-specific live marker.
                self.history = true;
            }
        } else if record["type"] == "turn_context" && !self.history {
            self.cwd = rules::cwd(p).map(Path::to_owned);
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

    /// Match different representations of one final, never two ordinary
    /// messages of the same kind. Only the fingerprint goes to disk.
    pub fn accepts_summary(&mut self, record: &Value, summary: &str) -> bool {
        let hash = rules::hash(summary.as_bytes());
        let p = &record["payload"];
        let completion = p["type"] == "task_complete";
        if let Some(id) = Self::turn_id(record) {
            self.turn_hash = Some(rules::hash(id.as_bytes()));
        }
        let previous = self.last_summary.as_ref();
        let Some(id) = self.turn_hash.as_deref() else {
            // Legacy transcripts lack turn IDs. Only match a completion echo.
            let echo = completion && previous == Some(&hash);
            self.last_summary = Some(hash);
            return !echo;
        };
        let completed = rules::hash(format!("{hash}:{id}").as_bytes());
        let agent = rules::hash(format!("agent:{completed}").as_bytes());
        let response = rules::hash(format!("response:{completed}").as_bytes());
        if completion {
            let echo = previous.is_some_and(|last| {
                last == &hash || last == &completed || last == &agent || last == &response
            });
            self.last_summary = Some(completed);
            return !echo;
        }
        let (current, mirror) = if record["type"] == "response_item" {
            (response, agent)
        } else if p["type"] == "agent_message" {
            (agent, response)
        } else {
            self.last_summary = Some(hash);
            return true;
        };
        if previous == Some(&completed) || previous == Some(&mirror) {
            return false;
        }
        self.last_summary = Some(current);
        true
    }

    pub fn summary_hash(&self) -> Option<&str> {
        self.last_summary.as_deref()
    }

    pub fn checkpoint_summary(&self, checkpoint: &mut Value) {
        if let Some(hash) = self.summary_hash() {
            checkpoint["summary_hash"] = hash.into();
        }
        if let Some(turn) = &self.turn_hash {
            checkpoint["turn_hash"] = turn.as_str().into();
        }
    }

    /// Both fingerprints belong to the same file and offset. Never persist a turn ID.
    pub fn restore_summary(&mut self, checkpoint: &Value) {
        let digest = |key: &str| {
            checkpoint[key]
                .as_str()
                .filter(|s| s.len() == 32 && s.bytes().all(|c| c.is_ascii_hexdigit()))
                .map(str::to_owned)
        };
        self.last_summary = digest("summary_hash");
        self.turn_hash = digest("turn_hash");
    }

    pub fn role(&self) -> Option<&'static str> {
        self.role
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
    // The first sourced session header owns the transcript. Old logs can start
    // directly with assistant output, but blank lines and placeholders prove nothing.
    fn first_header(reader: &mut impl BufRead) -> io::Result<Self> {
        let mut prefix = reader.take(16 * 1024 * 1024);
        let mut buf = Vec::new();
        let mut origin = Self::default();
        const HEADER_ROWS: usize = 128;
        const LEGACY_ROWS: usize = 1024;
        let mut only_legacy = true;
        for row in 0..LEGACY_ROWS {
            if prefix.limit() == 0 || (row >= HEADER_ROWS && !only_legacy) {
                break;
            }
            buf.clear();
            if prefix.read_until(b'\n', &mut buf)? == 0 {
                return Ok(origin);
            }
            let Ok(record) = serde_json::from_slice::<Value>(&buf) else {
                only_legacy = false;
                continue;
            };
            if row < HEADER_ROWS
                && (record["type"] == "session_meta" || record["type"] == "turn_context")
            {
                origin.observe(&record);
                if origin.classified {
                    return Ok(origin);
                }
            }
            // Beyond the header window, require a pure legacy output stream all
            // the way to EOF. An old reply alone is never proof of a main session.
            let p = &record["payload"];
            only_legacy &= (record["type"] == "response_item"
                && p["type"] == "message"
                && p["role"] == "assistant")
                || (record["type"] == "event_msg"
                    && (p["type"] == "agent_message" || p["type"] == "task_complete"));
        }
        if only_legacy && prefix.limit() > 0 && prefix.fill_buf()?.is_empty() {
            return Ok(origin);
        }
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Codex header search limit reached",
        ))
    }

    pub fn header(file: &mut File) -> io::Result<Self> {
        let position = file.stream_position()?;
        file.rewind()?;
        let result = Self::first_header(&mut BufReader::new(&mut *file));
        file.seek(SeekFrom::Start(position))?;
        result
    }

    /// Recover origin state before a resumed tail; preserve the tail's byte offset.
    pub fn from_file(file: &mut File) -> io::Result<Self> {
        let offset = file.stream_position()?;
        file.rewind()?;
        let result: io::Result<Self> = (|| {
            let mut reader = BufReader::new((&mut *file).take(offset));
            let mut state = Self::first_header(&mut reader)?;
            let mut buf = Vec::new();
            // Metadata may contain large instructions. Keep allocations bounded even
            // for oversized data/tool records in the inherited part of the transcript.
            const LIMIT: u64 = 16 * 1024 * 1024;
            while state.is_child() && !state.live_boundary {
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
                if buf.windows(12).any(|w| w == b"session_meta")
                    || buf.windows(23).any(|w| w == b"thread_settings_applied")
                {
                    if let Ok(v) = serde_json::from_slice(&buf) {
                        state.observe(&v)
                    }
                }
            }
            Ok(state)
        })();
        file.seek(SeekFrom::Start(offset))?;
        let mut state = result?;
        if !state.history && offset > 0 {
            state.cwd = rules::recent_cwd_or(file, false, state.cwd())?;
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
    fn codex_final_mirrors_are_one_reply_in_either_order() {
        let start = json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"one"}});
        let agent =
            json!({"type":"event_msg","payload":{"type":"agent_message","phase":"final_answer"}});
        let response = json!({"type":"response_item","payload":{"type":"message","role":"assistant","phase":"final_answer"}});
        let done = json!({"type":"event_msg","payload":{"type":"task_complete","turn_id":"one"}});
        for order in [
            [&agent, &response, &done],
            [&response, &agent, &done],
            [&done, &agent, &response],
            [&done, &response, &agent],
            [&agent, &done, &response],
            [&response, &done, &agent],
        ] {
            let mut origin = CodexOrigin::default();
            assert!(origin.accepts(&start, false));
            let prompt = json!({"type":"response_item","payload":{"type":"message","role":"user"}});
            assert!(origin.accepts(&prompt, false));
            for (index, record) in order.into_iter().enumerate() {
                assert!(origin.accepts(record, false));
                assert_eq!(origin.accepts_summary(record, "Finished."), index == 0);
            }
            assert!(!origin.accepts_summary(&done, "Finished."));
        }
    }

    #[test]
    fn codex_final_mirrors_require_matching_text_and_turn() {
        let agent = json!({"type":"event_msg","payload":{"type":"agent_message","turn_id":"one"}});
        let response = json!({"type":"response_item","payload":{"type":"message","role":"assistant","turn_id":"two"}});
        let mut origin = CodexOrigin::default();
        assert!(origin.accepts_summary(&agent, "Finished."));
        assert!(origin.accepts_summary(&agent, "Finished."));
        assert!(origin.accepts_summary(&response, "Finished."));
        assert!(origin.accepts_summary(&response, "Finished."));
        let mut agent = agent;
        agent["payload"]["turn_id"] = "two".into();
        assert!(origin.accepts_summary(&agent, "Other."));
        assert!(!origin.accepts_summary(&response, "Other."));
        let header = json!({"type":"session_meta","payload":{"id":"other"}});
        assert!(origin.accepts(&header, false));
        assert!(origin.accepts_summary(&response, "Other."));
    }

    #[test]
    fn codex_final_mirror_when_restarted_before_the_first_reply() {
        let mut origin = CodexOrigin::default();
        origin.observe(
            &json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"turn-secret"}}),
        );
        let mut checkpoint = json!({});
        origin.checkpoint_summary(&mut checkpoint);
        assert!(!checkpoint.to_string().contains("turn-secret"));
        let mut resumed = CodexOrigin::default();
        resumed.restore_summary(&checkpoint);
        let a = json!({"type":"event_msg","payload":{"type":"agent_message"}});
        let b = json!({"type":"response_item","payload":{"type":"message"}});
        assert!(resumed.accepts_summary(&a, "Done."));
        assert!(!resumed.accepts_summary(&b, "Done."));
        resumed.observe(
            &json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"next"}}),
        );
        assert!(resumed.accepts_summary(&b, "Done."));
    }

    #[test]
    fn codex_final_mirror_after_checkpoint_uses_only_a_hash() {
        let agent = json!({"type":"event_msg","payload":{"type":"agent_message","turn_id":"one"}});
        let response = json!({"type":"response_item","payload":{"type":"message","role":"assistant","turn_id":"one"}});
        let mut origin = CodexOrigin::default();
        assert!(origin.accepts_summary(&agent, "Finished."));
        let hash = origin.summary_hash().unwrap();
        assert_eq!(hash.len(), 32);
        assert!(hash.bytes().all(|b| b.is_ascii_hexdigit()));
        let mut resumed = CodexOrigin::default();
        resumed.restore_summary(&json!({"summary_hash":hash}));
        assert!(!resumed.accepts_summary(&response, "Finished."));
    }

    #[test]
    fn late_codex_header_preserves_role_position_and_history() {
        let child = json!({"type":"session_meta","payload":{"id":"child","source":{"subagent":{"thread_spawn":{"agent_role":"reviewer"}}}}});
        let parent = json!({"type":"session_meta","payload":{"id":"parent","source":"cli"}});
        for prefix in [
            "\n",
            "{}\n",
            "{\"type\":\"session_meta\",\"payload\":{}}\n",
            "{\"type\":\"session_meta\",\"payload\":{\"source\":\"   \"}}\n",
            "{\"type\":\"session_meta\",\"payload\":{\"source\":{\"subagent\":null}}}\n",
            "{\"type\":\"response_item\",\"payload\":{\"role\":\"user\"}}\n",
        ] {
            let mut file = tempfile::tempfile().unwrap();
            writeln!(file, "{prefix}{child}\n{parent}").unwrap();
            let offset = file.stream_position().unwrap();
            let header = CodexOrigin::header(&mut file).unwrap();
            assert_eq!(file.stream_position().unwrap(), offset);
            assert!(header.is_child());
            assert_eq!(header.role(), Some("reviewer"));
            let mut resumed = CodexOrigin::from_file(&mut file).unwrap();
            assert_eq!(file.stream_position().unwrap(), offset);
            assert_eq!(resumed.role(), header.role());
            assert!(!resumed.accepts(&Value::Null, true));
        }
    }

    #[test]
    fn late_codex_header_never_treats_an_output_prefix_as_proof_of_origin() {
        let old = json!({"type":"response_item","payload":{"role":"assistant","type":"message","phase":"final"}});
        for source in ["cli", "subagent"] {
            let header = json!({"type":"session_meta","payload":{"id":"id","source":source}});
            let mut file = tempfile::tempfile().unwrap();
            writeln!(file, "{old}\n{}{header}", "{}\n".repeat(126)).unwrap();
            assert_eq!(
                CodexOrigin::header(&mut file).unwrap().is_child(),
                source == "subagent"
            );
            assert_eq!(
                CodexOrigin::from_file(&mut file).unwrap().is_child(),
                source == "subagent"
            );
        }
        let header = json!({"type":"session_meta","payload":{"id":"id","source":"subagent"}});
        for prefix in [
            format!("{old}\n{}", "{}\n".repeat(127)),
            format!("{old}\n").repeat(128),
            format!("{old}\n").repeat(200),
        ] {
            let mut file = tempfile::tempfile().unwrap();
            writeln!(file, "{prefix}{header}").unwrap();
            let offset = file.stream_position().unwrap();
            assert!(CodexOrigin::header(&mut file).is_err());
            assert!(CodexOrigin::from_file(&mut file).is_err());
            assert_eq!(file.stream_position().unwrap(), offset);
        }
    }

    #[test]
    fn late_codex_header_limits_unclassified_prefix_without_rejecting_legacy_logs() {
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(&b"{}\n".repeat(128)).unwrap();
        let offset = file.stream_position().unwrap();
        assert!(CodexOrigin::header(&mut file).is_err());
        assert!(CodexOrigin::from_file(&mut file).is_err());
        assert_eq!(file.stream_position().unwrap(), offset);

        let mut legacy = tempfile::tempfile().unwrap();
        let reply = json!({"type":"response_item","payload":{"role":"assistant","type":"message","phase":"final"}});
        legacy
            .write_all(format!("{reply}\n").repeat(200).as_bytes())
            .unwrap();
        assert!(CodexOrigin::from_file(&mut legacy)
            .unwrap()
            .accepts(&reply, false));
        legacy
            .write_all(format!("{reply}\n").repeat(825).as_bytes())
            .unwrap();
        assert!(CodexOrigin::header(&mut legacy).is_err());
        assert!(CodexOrigin::from_file(&mut legacy).is_err());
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
