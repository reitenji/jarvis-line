#[cfg(windows)]
use super::fresh;
use super::store::{invalid, LATEST};
use super::{
    candidates, digest, live, now, read_file, recent, session_key, spawn, stopped, Store, AUDIO,
    QUEUE, STATE, WINDOW,
};
use jarvis_line_native::integrations::{self, rules};
use jarvis_line_native::queue::{jarvis_queue_v1, Job};
use serde_json::{json, Value};
use std::{io, path::Path};

pub(super) enum Action {
    Speak {
        phase: String,
        line: String,
        kind: Option<&'static str>,
        token: Option<String>,
    },
    Cancel(String),
    Reviewer(String),
}
fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}
pub(super) fn safe_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}
pub(super) fn norm(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}
fn reviewer(s: &str) -> bool {
    matches!(s, "user" | "auto_review" | "guardian_subagent")
}
pub(super) fn token(v: &Value) -> Option<String> {
    let s: String = norm(v.as_str()?).chars().take(1024).collect();
    (!s.is_empty()).then(|| digest(&[&s], 20))
}
fn priority(phase: &str) -> u8 {
    match phase {
        "attention" => 2,
        "final" | "final_answer" | "final_response" | "final-response" => 1,
        _ => 0,
    }
}
fn collect(v: &Value, parts: &mut Vec<String>) {
    match v {
        Value::String(s) => parts.push(s.clone()),
        Value::Array(a) => a.iter().for_each(|v| collect(v, parts)),
        Value::Object(_)
            if (v["role"].is_null() || v["role"] == "assistant")
                && (v["type"].is_null() || matches!(text(v, "type"), "output_text" | "text")) =>
        {
            collect(&v["text"], parts);
            collect(&v["content"], parts);
            collect(&v["value"], parts)
        }
        _ => (),
    }
}
// Only a visible, explicitly marked status is a spoken summary. Older
// settings may still contain speak_without_prefix. Never read prose for it.
pub(super) fn select(body: &str, cfg: &Value) -> Option<String> {
    let prefixes: Vec<&str> = match &cfg["line_prefixes"] {
        Value::Array(a) if !a.is_empty() => a.iter().filter_map(Value::as_str).collect(),
        Value::String(s) if !s.is_empty() => s.split(',').map(str::trim).collect(),
        _ => vec!["Jarvis line:"],
    };
    let mut fence: Option<(&str, usize)> = None;
    let mut hidden = false;
    let mut best = None;
    for raw in body.lines() {
        let line = raw.trim_start();
        if !hidden && (raw.starts_with("    ") || raw.starts_with('\t')) {
            continue;
        }
        let block = line.trim_start_matches(['>', ' ', '\t']);
        let prefix = &line[..line.len() - block.len()];
        if prefix
            .rsplit('>')
            .next()
            .is_some_and(|indent| indent.contains('\t') || indent.len() >= 4)
        {
            continue;
        }
        let quote_depth = || prefix.matches('>').count();
        if let Some((marker, depth)) = fence {
            // A quoted example of the delimiter must not end the surrounding sample.
            if block.starts_with(marker)
                && block.trim_end().bytes().all(|b| b == marker.as_bytes()[0])
                && quote_depth() == depth
            {
                fence = None;
            }
            continue;
        }
        if !hidden && (block.starts_with("```") || block.starts_with("~~~")) {
            let len = block
                .bytes()
                .take_while(|b| *b == block.as_bytes()[0])
                .count();
            fence = Some((&block[..len], quote_depth()));
            continue;
        }
        if hidden || line.contains("<!--") {
            hidden = line
                .rfind("<!--")
                .is_some_and(|start| !line[start..].contains("-->"))
                || (hidden && !line.contains("-->"));
            continue;
        }
        // Claude may emphasize, quote or wrap a marker in inline code.
        let plain = line.trim_start_matches(|c: char| c.is_whitespace() || "*_`>".contains(c));
        for (rank, prefix) in prefixes.iter().enumerate().rev() {
            if prefix.is_empty() || best.is_some_and(|(r, _)| r > rank) {
                continue;
            }
            for candidate in [line, plain] {
                if candidate
                    .get(..prefix.len())
                    .is_some_and(|v| v.eq_ignore_ascii_case(prefix))
                {
                    let text = candidate[prefix.len()..]
                        .trim_matches(|c: char| c.is_whitespace() || "*_`".contains(c));
                    if !text.is_empty() {
                        best = Some((rank, text));
                        break;
                    }
                }
            }
        }
    }
    // Only publish knows which assistant owns this line.
    best.map(|(_, s)| norm(s))
}
pub(super) fn spoken(phase: &str, line: String) -> Action {
    Action::Speak {
        phase: phase.into(),
        line,
        kind: None,
        token: None,
    }
}
fn assistant(v: &Value, cfg: &Value) -> Option<Action> {
    let p = &v["payload"];
    let (m, default_phase) = if v["type"] == "response_item" {
        (p, "final")
    } else if p["type"] == "agent_message" {
        (p, "commentary")
    } else if p["type"] == "task_complete" {
        return Some(spoken(
            "final_answer",
            select(text(p, "last_agent_message"), cfg)?,
        ));
    } else {
        let m = [&v["message"], &v["item"]]
            .into_iter()
            .find(|m| m["role"] == "assistant" || m["type"] == "message")?;
        (m, "final")
    };
    if !m.is_object()
        || integrations::codex_agent_input(m)
        || (!m["role"].is_null() && m["role"] != "assistant")
        || !matches!(text(m, "type"), "" | "agent_message" | "message")
    {
        return None;
    }
    let mut body = Vec::new();
    for k in ["content", "text", "message", "output_text"] {
        collect(&m[k], &mut body)
    }
    let phase = [m, v]
        .into_iter()
        .map(|r| text(r, "phase").trim())
        .find(|s| !s.is_empty())
        .unwrap_or(default_phase);
    Some(spoken(phase, select(&body.join("\n"), cfg)?))
}
fn answered_question(message: &Value) -> Option<Action> {
    let part = message["content"].get(0)?;
    if part["type"] != "input_text" {
        return None;
    }
    let body = text(part, "text")
        .trim()
        .strip_prefix("<send_user_message_question_reply>")?
        .strip_suffix("</send_user_message_question_reply>")?;
    if body.len() > 65536 {
        return None;
    }
    let items: Value = serde_json::from_str(body).ok()?;
    let key: Value = serde_json::from_str(items.get(0)?["questionItemId"].as_str()?).ok()?;
    if key.get(0)? != "request_user_input_async" {
        return None;
    }
    token(key.get(1)?).map(Action::Cancel)
}

pub(super) fn accepts_output(
    origin: &mut integrations::CodexOrigin,
    v: &Value,
    a: &Action,
) -> bool {
    match a {
        Action::Speak {
            line,
            phase,
            kind: None,
            ..
        } if priority(phase) == 1 => origin.accepts_summary(v, line),
        _ => true,
    }
}

pub(super) fn action(v: &Value, cfg: &Value) -> Option<Action> {
    let p = &v["payload"];
    if v["type"] == "turn_context" {
        let r = text(p, "approvals_reviewer");
        return reviewer(r).then(|| Action::Reviewer(r.into()));
    }
    if v["type"] == "response_item" {
        if p["type"] == "message" && p["role"] == "user" {
            return answered_question(p);
        }
        if matches!(
            text(p, "type"),
            "function_call_output" | "custom_tool_call_output"
        ) {
            // An async prompt is acknowledged immediately. Its later user reply
            // carries the original call id and cancels any still-pending audio.
            let output = text(p, "output").trim();
            if output.len() <= 128
                && output.starts_with('{')
                && serde_json::from_str::<Value>(output)
                    .is_ok_and(|v| v == json!({"accepted":true}))
            {
                return None;
            }
            return token(&p["call_id"]).map(Action::Cancel);
        }
        if p["type"] == "function_call"
            && matches!(
                text(p, "name"),
                "request_user_input" | "request_user_input_async"
            )
        {
            let args = text(p, "arguments");
            if args.len() > 32768 {
                return None;
            }
            let a: Value = serde_json::from_str(args).ok()?;
            let mut q = a["questions"].get(0)?;
            let title;
            if p["name"] == "request_user_input_async" {
                title = json!({"question":text(q,"title")});
                q = &title;
            }
            if a["autoResolutionMs"].as_f64().is_some_and(|n| n > 0.0)
                || (text(q, "question").trim().is_empty() && text(q, "header").trim().is_empty())
            {
                return None;
            }
            return Some(Action::Speak {
                phase: "attention".into(),
                line: super::attention::input(cfg, "codex", q),
                kind: Some("input_required"),
                token: token(&p["call_id"]),
            });
        }
    }
    assistant(v, cfg)
}
#[cfg(unix)]
pub(super) fn fresh(event: &Value, cutoff: i64) -> bool {
    let Some(s) = event["timestamp"].as_str() else {
        return false;
    };
    // Codex emits RFC3339. Never recover an undated or malformed historical line.
    if !s.is_ascii() || s.len() < 20 {
        return false;
    }
    let Ok(base) = std::ffi::CString::new(&s[..19]) else {
        return false;
    };
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let end = unsafe { libc::strptime(base.as_ptr(), c"%Y-%m-%dT%H:%M:%S".as_ptr(), &mut tm) };
    if end.is_null() || unsafe { *end } != 0 {
        return false;
    }
    let rest = &s[19..];
    let tail = rest
        .trim_start_matches('.')
        .trim_start_matches(|c: char| c.is_ascii_digit());
    let offset = if matches!(tail, "Z" | "+00:00") {
        0
    } else {
        if tail.len() != 6
            || !matches!(tail.as_bytes()[0], b'+' | b'-')
            || tail.as_bytes()[3] != b':'
        {
            return false;
        }
        let (Ok(h), Ok(m)) = (tail[1..3].parse::<i64>(), tail[4..6].parse::<i64>()) else {
            return false;
        };
        if h > 23 || m > 59 {
            return false;
        }
        (h * 3600 + m * 60) * if tail.starts_with('-') { -1 } else { 1 }
    };
    let sec = unsafe { libc::timegm(&mut tm) } as i64;
    let millis = rest.strip_prefix('.').map_or(0, |digits| {
        digits
            .bytes()
            .take(3)
            .take_while(u8::is_ascii_digit)
            .zip([100, 10, 1])
            .map(|(c, place)| i64::from(c - b'0') * place)
            .sum()
    });
    (sec - offset) * 1000 + millis >= cutoff
}

pub(super) fn prune(v: &mut Value, field: Option<&str>, cut: i64, max: usize) {
    if let Some(o) = v.as_object_mut() {
        let ts = |v: &Value| field.map_or(v, |k| &v[k]).as_i64().unwrap_or(0);
        o.retain(|_, v| ts(v) >= cut);
        if o.len() > max {
            let mut ranks: Vec<_> = o.iter().map(|(k, v)| (ts(v), k.clone())).collect();
            ranks.sort();
            for (_, k) in &ranks[..ranks.len() - max] {
                o.remove(k);
            }
        }
    }
}
fn scheduled(jobs: &mut Vec<Value>, job: Value, limit: usize, ts: i64) -> io::Result<bool> {
    if jobs.len() >= 4096 || jobs.iter().any(|j| !j.is_object()) {
        return Err(invalid());
    }
    jobs.push(job);
    let new = jobs.last().unwrap();
    let rows: Vec<_> = jobs
        .iter()
        .map(|j| Job {
            enqueued: j["enqueued_ts_ms"].as_i64().unwrap_or(0),
            expires: j["expires_ts_ms"].as_i64().unwrap_or(0),
            priority: priority(text(j, "phase")),
            same_session: (j["session_key"] == new["session_key"]) as u8,
            // Match the worker's (session, message) identity even for reused IDs.
            same_message: (j["session_key"] == new["session_key"]
                && j["message_id"] == new["message_id"]) as u8,
            same_attention: (j["attention_type"] == new["attention_type"]) as u8,
        })
        .collect();
    let mut keep = vec![0; rows.len()];
    let mut selected = 0;
    let n = unsafe {
        jarvis_queue_v1(
            rows.as_ptr(),
            rows.len(),
            0,
            ts,
            1,
            ts - 90_000,
            limit,
            keep.as_mut_ptr(),
            &mut selected,
        )
    };
    if n < 0 {
        return Err(invalid());
    }
    let kept = &keep[..n as usize];
    let admitted = kept.contains(&(jobs.len() - 1));
    *jobs = kept.iter().map(|&i| jobs[i].take()).collect();
    Ok(admitted)
}

#[test]
fn overlapping_finals_supersede_only_work_from_the_same_session() {
    // Simulate adapter-local IDs. Hold the consumer while both assistants
    // publish many turns using the same two session names.
    let sessions = ["codex:alpha", "claude:alpha", "codex:beta", "claude:beta"];
    let mut pending = Vec::new();
    for turn in 0..24 {
        let now = 1_000_000 + turn * 1000;
        for phase in ["commentary", "final", "final"] {
            for key in sessions {
                let job = json!({"session_key":key,"message_id":format!("{phase}-{turn}"),
                    "phase":phase,"enqueued_ts_ms":now});
                scheduled(&mut pending, job, 8, now).unwrap();
            }
        }
        assert_eq!(pending.len(), sessions.len(), "turn {turn}");
        for (job, key) in pending.iter().zip(sessions) {
            assert_eq!(job["session_key"], key);
            assert_eq!(job["message_id"], format!("final-{turn}"));
        }
    }
}

// Published in the same atomic replacement as the job. The worker may drain the
// queue before the watcher restarts, so the receipt must live outside "jobs".
pub(super) fn recover_handoff(store: &Store, s: &mut Value) -> io::Result<()> {
    let q = store.load(QUEUE)?;
    if apply_handoff(&q, s)? {
        store.save(STATE, s)?;
    }
    Ok(())
}
fn apply_handoff(q: &Value, s: &mut Value) -> io::Result<bool> {
    let r = &q["watch_handoff"];
    if r.is_null() || s["__watch_applied__"] == r["id"] {
        return Ok(false);
    }
    let mark = r["mark"]
        .as_str()
        .filter(|v| v.len() == 32 && v.bytes().all(|c| c.is_ascii_hexdigit()))
        .ok_or_else(invalid)?;
    let key = r["session_key"]
        .as_str()
        .filter(|v| !v.is_empty() && !v.starts_with("__"))
        .ok_or_else(invalid)?;
    let pos = &r["position"];
    let ts = r["ts"].as_i64().ok_or_else(invalid)?;
    if !["dev", "ino", "offset"].iter().all(|k| pos[*k].is_u64()) || !r["id"].is_string() {
        return Err(invalid());
    }
    s["__watch_applied__"] = r["id"].clone();
    let old = &s["__watch_offsets__"][mark];
    if old["dev"] == pos["dev"]
        && old["ino"] == pos["ino"]
        && old["offset"].as_u64() > pos["offset"].as_u64()
    {
        return Ok(true);
    }
    s["__watch_offsets__"][mark] = pos.clone();
    // A notify or hook may already have recorded a newer message while we were down.
    if !r["last_phase"].is_null() && s[key]["last_ts_ms"].as_i64().is_none_or(|t| t < ts) {
        s[key] = json!({"last_line_hash":r["last_line_hash"],"last_phase":r["last_phase"],"last_ts_ms":ts,"last_subagent":r["last_subagent"]});
    }
    if let Some(input) = r["input"].as_str() {
        if r["cancel"] == true {
            if let Some(inputs) = s["__watch_inputs__"].as_object_mut() {
                if inputs
                    .get(input)
                    .and_then(Value::as_i64)
                    .is_some_and(|t| t <= ts)
                {
                    inputs.remove(input);
                }
            }
        } else if ts >= now() - 30_000
            && q["attention_cancellations"][input]
                .as_i64()
                .is_none_or(|t| t < ts)
        {
            let inputs = &mut s["__watch_inputs__"];
            if !inputs.is_object() {
                *inputs = json!({});
            }
            prune(inputs, None, now() - 30_000, 63);
            inputs[input] = ts.into();
        }
    }
    Ok(true)
}

fn already_published(q: &Value, s: &Value, mark: Option<&str>, id: &str) -> bool {
    mark.is_some_and(|m| {
        let r = &q["watch_handoff"];
        let pos = &s["__watch_offsets__"][m];
        r["mark"] == m
            && r["message_id"] == id
            && ["dev", "ino", "offset"]
                .iter()
                .all(|k| r["position"][*k] == pos[*k])
    })
}

fn receipt(
    q: &mut Value,
    s: &mut Value,
    mark: Option<&str>,
    key: &str,
    id: &str,
    input: Option<&str>,
    cancel: bool,
) {
    let Some(mark) = mark else { return };
    let pos = &s["__watch_offsets__"][mark];
    let tag = digest(
        &[
            mark,
            &pos["dev"].to_string(),
            &pos["ino"].to_string(),
            &pos["offset"].to_string(),
            id,
        ],
        32,
    );
    let mut r = json!({"id":tag,"message_id":id,"mark":mark,"position":pos,"ts":q["updated_ts_ms"],"session_key":key,"input":input,"cancel":cancel});
    if !cancel {
        r["last_phase"] = s[key]["last_phase"].clone();
        r["last_subagent"] = s[key]["last_subagent"].clone();
        r["last_line_hash"] = s[key]["last_line_hash"].clone();
    }
    q["watch_handoff"] = r;
    s["__watch_applied__"] = tag.into();
}

// Hook deliveries have no watcher offset, but still need child policy at playback.
#[derive(Default)]
pub(super) struct Origin<'a> {
    mark: Option<&'a str>,
    final_id: Option<String>,
    child: bool,
    project: Option<String>,
    unverified_project: bool,
    folder: Option<String>,
    role: Option<&'static str>,
    observed_ms: Option<i64>,
}

impl<'a> Origin<'a> {
    pub(super) fn record(
        mark: &'a str,
        child: bool,
        project: Option<String>,
        observed_ms: i64,
    ) -> Self {
        Self {
            mark: Some(mark),
            final_id: None,
            child,
            project,
            unverified_project: false,
            folder: None,
            role: None,
            observed_ms: Some(observed_ms),
        }
    }
    pub(super) fn with_role(mut self, role: Option<&'static str>) -> Self {
        self.role = role;
        self
    }
    /// Only explicit project announcements or templates include a folder in queued text.
    pub(super) fn in_folder(mut self, cwd: Option<&Path>) -> Self {
        self.unverified_project = cwd.is_none();
        self.folder = rules::folder(cwd);
        self
    }
    pub(super) fn hook(cfg: &Value, payload: &Value) -> Self {
        Self {
            project: rules::project(cfg, rules::cwd(payload)),
            folder: rules::folder(rules::cwd(payload)),
            role: rules::speakers::role(payload),
            observed_ms: Some(now()),
            ..Self::default()
        }
    }
    pub(super) fn hook_from(cfg: &Value, payload: &Value, child: bool) -> Self {
        Self {
            child,
            ..Self::hook(cfg, payload)
        }
    }
    pub(super) fn claude_hook(store: &Store, key: &str, cfg: &Value, payload: &Value) -> Self {
        let mut origin = Self::hook_from(cfg, payload, super::claude_events::hook_child(payload));
        if rules::cwd(payload).is_none()
            && cfg["project_rules"]
                .as_array()
                .is_some_and(|v| !v.is_empty())
        {
            // Do not open any file path supplied by a hook. A prior transcript
            // observation may already have linked this session to a rule.
            origin.unverified_project = true;
            if let Ok(cache) = store.load(LATEST) {
                let entry = &cache["sessions"][key]["latest"];
                let ts = now();
                if entry["session_key"] == key
                    && entry["updated_ts_ms"]
                        .as_i64()
                        .is_some_and(|at| (ts - WINDOW..=ts).contains(&at))
                {
                    origin.restore_project(cfg, entry);
                }
            }
        }
        origin
    }

    fn restore_project(&mut self, cfg: &Value, entry: &Value) {
        if cfg["project_rules"]
            .as_array()
            .is_some_and(|r| !r.is_empty())
        {
            self.unverified_project = rules::check_queued_project(cfg, entry).is_err();
            if !self.unverified_project {
                self.project = entry["project_id"].as_str().map(str::to_owned);
            }
        }
    }
}

pub(super) fn finish(
    store: &Store,
    bin: &Path,
    s: &mut Value,
    key: &str,
    a: Action,
    cfg: &Value,
    origin: Origin<'_>,
) -> io::Result<bool> {
    if stopped(s) {
        return Ok(false);
    }
    let updates_state = !matches!(a, Action::Speak { .. });
    let queued = publish(store, s, key, a, cfg, &origin)?;
    if origin.mark.is_some() || queued || updates_state {
        store.save(STATE, s)?;
    }
    if queued {
        match spawn(store, s, bin, AUDIO) {
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => (),
            r => r?,
        }
    }
    Ok(queued)
}
pub(super) fn publish(
    store: &Store,
    s: &mut Value,
    key: &str,
    a: Action,
    cfg: &Value,
    origin: &Origin<'_>,
) -> io::Result<bool> {
    let (child, mark) = (origin.child, origin.mark);
    let ts = now();
    let (phase, line, kind, token) = match a {
        Action::Reviewer(r) => {
            let c = &mut s["__approval_contexts__"];
            c[key] = json!({"approvals_reviewer":r,"updated_ts_ms":ts});
            prune(c, Some("updated_ts_ms"), ts - WINDOW, 64);
            return Ok(false);
        }
        Action::Cancel(token) => {
            let (mut q, _) = store.load_for_update(QUEUE)?;
            let hash = digest(&[key, "input_required", &token], 24);
            if already_published(&q, s, mark, &hash) {
                apply_handoff(&q, s)?;
                return Ok(false);
            }
            if let Some(jobs) = q["jobs"].as_array_mut() {
                jobs.retain(|j| {
                    !(j["session_key"] == key
                        && j["attention_type"] == "input_required"
                        && j["correlation_token"] == token)
                })
            }
            let c = &mut q["attention_cancellations"];
            if !c.is_object() {
                *c = json!({})
            }
            prune(c, None, ts - 90_000, 63);
            c[&hash] = ts.into();
            if let Some(inputs) = s["__watch_inputs__"].as_object_mut() {
                inputs.remove(&hash);
            }
            q["updated_ts_ms"] = ts.into();
            super::trace_event(
                &store.hooks,
                "cancelled",
                Some(
                    &json!({"session_key":key,"phase":"attention","attention_type":"input_required"}),
                ),
                json!({}),
            );
            receipt(&mut q, s, mark, key, &hash, Some(&hash), true);
            return store.save(QUEUE, &q).map(|_| false);
        }
        Action::Speak {
            phase,
            line,
            kind,
            token,
        } => (phase, line, kind, token),
    };
    let mut trace_job = json!({"session_key":key, "phase":phase, "attention_type":kind,
        "subagent":child, "enqueued_ts_ms":origin.observed_ms.unwrap_or(ts)});
    let max = rules::spoken_limit(cfg, &trace_job);
    let line = integrations::limit_line(&norm(&line), max);
    if line.is_empty() {
        return Ok(false);
    }
    if let Some(id) = &origin.project {
        trace_job["project_id"] = id.as_str().into();
    }
    let skipped = |reason| {
        let mut meta = rules::details(cfg, &trace_job, reason);
        meta["message_id"] = digest(&["skip", key, &phase, &ts.to_string(), &line], 20).into();
        super::trace_event(&store.hooks, "skipped", Some(&trace_job), meta);
        Ok(false)
    };
    // A new cache write would bless a stale match for the next cwd-less hook.
    let project_revision = rules::project_revision(cfg);
    if origin.unverified_project && project_revision.is_some() {
        return skipped("project_rules_changed");
    }
    let decision = rules::check(cfg, &trace_job, ts);
    // Never cache a line from a disabled provider or an excluded subagent.
    if let Err(reason @ ("assistant_disabled" | "subagent_disabled")) = decision {
        return skipped(reason);
    }
    // A retransmitted final must not refresh the cache, even after the worker exits.
    let queue = if let Some(id) = &origin.final_id {
        let (q, _) = store.load_for_update(QUEUE)?;
        if super::jobs::already_claimed(&q, key, id, ts)
            || q["jobs"].as_array().is_some_and(|jobs| {
                jobs.iter()
                    .any(|job| job["session_key"] == key && job["message_id"] == *id)
            })
        {
            return Ok(false);
        }
        Some(q)
    } else {
        None
    };
    if kind.is_none() {
        let (mut cache, _) = store.load_for_update(LATEST)?;
        if !cache["sessions"].is_object() {
            cache["sessions"] = json!({})
        }
        let sessions = cache["sessions"].as_object_mut().unwrap();
        let slot = sessions.entry(key).or_insert_with(|| json!({}));
        if !slot.is_object() {
            *slot = json!({})
        }
        let mut entry = json!({"session_key":key,"phase":phase,"jarvis_line":line,"updated_ts_ms":ts,"message_id":digest(&[key,&phase,"",&line],20)});
        if decision.is_err() {
            entry["muted"] = true.into();
        }
        if child {
            entry["subagent"] = true.into();
        }
        if let Some(id) = &origin.project {
            entry["project_id"] = id.as_str().into();
        }
        if let Some(revision) = &project_revision {
            entry["project_revision"] = revision.as_str().into();
        }
        slot["latest"] = entry.clone();
        if priority(&phase) == 1 {
            slot["latest_final"] = entry
        }
        super::retention::bound_latest(sessions, ts);
        cache["updated_ts_ms"] = ts.into();
        store.save(LATEST, &cache)?;
    }
    if let Err(reason) = decision {
        return skipped(reason);
    }
    let template = cfg["message_template"]
        .as_str()
        .filter(|v| !v.is_empty())
        .unwrap_or("{line}");
    // Keep a single copy of the spoken text. Byte ranges let playback recheck
    // a changed summary limit without counting template labels or suffixes.
    let mut ranges = Vec::new();
    let line = if template == "{line}" {
        line.clone()
    } else {
        if template.contains('\0') || line.contains('\0') {
            return Ok(false);
        }
        // NUL cannot occur in a spoken template or a working folder name.
        let layout = norm(&rules::render(
            template,
            "\0",
            key,
            origin.folder.as_deref(),
        ));
        let mut parts = layout.split('\0');
        let mut rendered = parts.next().unwrap().to_owned();
        for part in parts {
            let start = rendered.len();
            rendered.push_str(&line);
            ranges.push([start, rendered.len()]);
            rendered.push_str(part);
            if rendered.len() > 16 * 1024 {
                return Ok(false);
            }
        }
        rendered
    };
    if cfg["repeat_window_seconds"].as_i64().unwrap_or(0) > 0
        && rules::repeated(
            s,
            cfg,
            &json!({"session_key":key,"jarvis_line":line,"subagent":child}),
            ts,
        )
    {
        return skipped("repeat");
    }
    let identity = kind.map_or_else(|| phase.clone(), |k| format!("attention:{k}"));
    let prev = &s[key];
    let debounce = cfg["dedupe_window_seconds"].as_f64().unwrap_or(
        if phase == "commentary" && cfg["repeat_window_seconds"].is_null() {
            20.0
        } else {
            2.0
        },
    ) * 1000.0;
    let line_hash = digest(&[&line], 32);
    let previous_ms = prev["last_ts_ms"].as_i64().unwrap_or(0);
    // The admission debounce includes pending jobs. A cancelled or muted job
    // from the previous listening interval must not suppress the next retry.
    if (prev["last_text"] == line || prev["last_line_hash"] == line_hash)
        && (prev["last_subagent"] == true) == child
        && (prev["last_phase"] == identity
            || priority(&phase) == 1 && priority(text(prev, "last_phase")) == 1)
        && previous_ms
            >= integrations::active_since(
                cfg,
                integrations::source_of_key(key).unwrap_or("manual"),
                child || key.contains("/agent:"),
            )
        && ts.saturating_sub(previous_ms) < debounce as i64
    {
        return skipped("debounced");
    }
    let mut q = match queue {
        Some(q) => q,
        None => store.load_for_update(QUEUE)?.0,
    };
    // A new publication of identical words is a new message. Replaying the
    // same watcher offset after a crash must still produce the same id.
    let publication = mark.map_or_else(
        || ts.to_string(),
        |m| {
            let pos = &s["__watch_offsets__"][m];
            format!("{}:{}:{}", pos["dev"], pos["ino"], pos["offset"])
        },
    );
    let publication = if child {
        format!("child:{publication}")
    } else {
        publication
    };
    let id = origin
        .final_id
        .clone()
        .unwrap_or_else(|| digest(&[key, &phase, kind.unwrap_or(""), &line, &publication], 20));
    if already_published(&q, s, mark, &id) {
        apply_handoff(&q, s)?;
        return Ok(false);
    }
    if origin.final_id.is_none() && super::jobs::already_claimed(&q, key, &id, ts) {
        return Ok(false);
    }
    let mut job = json!({"message_id":id,"session_key":key,"phase":phase,"jarvis_line":line,
        "enqueued_ts_ms":trace_job["enqueued_ts_ms"]});
    if template != "{line}" && kind.is_none() {
        job["summary_ranges"] = json!(ranges);
    }
    // A manual emit can use an assistant's name. Only watchers and live
    // hooks have an observation time and can confirm a real completion.
    if origin.observed_ms.is_some() && priority(&phase) == 1 && !child && !key.contains("/agent:") {
        job["assistant_update"] = true.into();
    }
    if let Some(revision) = project_revision {
        job["project_revision"] = revision.into();
    }
    if let Some(id) = &origin.project {
        job["project_id"] = id.as_str().into();
    }
    if child {
        job["subagent"] = true.into();
    }
    if let Some(assistant) = integrations::source_of_key(key) {
        if rules::speakers::mode(cfg, assistant) != "off" {
            if let Some(role) = origin.role.filter(|_| child || key.contains("/agent:")) {
                job["speaker_role"] = role.into();
            }
        }
        if jarvis_line_native::speech_profiles::project_announcement(cfg, assistant) != "off"
            && !template.contains("{project}")
        {
            if let Some(folder) = origin.folder.as_deref() {
                job["speaker_project"] = folder.into();
            }
        }
    }
    if let Some(k) = kind {
        job["attention_type"] = k.into();
        job["correlation_token"] = json!(token);
        job["expires_ts_ms"] = (ts + 30_000).into();
    }
    if q["jobs"].is_null() {
        q["jobs"] = json!([]);
    }
    if !scheduled(
        q["jobs"].as_array_mut().ok_or_else(invalid)?,
        job,
        cfg["max_queue_size"]
            .as_u64()
            .filter(|n| *n > 0)
            .unwrap_or(8) as usize,
        ts,
    )? {
        return skipped("queue_full");
    }
    q["updated_ts_ms"] = ts.into();
    s.as_object_mut()
        .unwrap()
        .retain(|k, v| k.starts_with("__") || v["last_ts_ms"].as_i64().unwrap_or(0) >= ts - WINDOW);
    s[key] = json!({"last_line_hash":line_hash,"last_phase":identity,"last_ts_ms":ts,"last_subagent":child});
    let input = token
        .as_deref()
        .filter(|_| kind == Some("input_required"))
        .map(|t| digest(&[key, "input_required", t], 24));
    if let Some(hash) = &input {
        let inputs = &mut s["__watch_inputs__"];
        if !inputs.is_object() {
            *inputs = json!({})
        }
        prune(inputs, None, ts - 30_000, 63);
        inputs[hash] = ts.into();
    }
    receipt(&mut q, s, mark, key, &id, input.as_deref(), false);
    store.save(QUEUE, &q)?;
    store.log("queued-audio", key);
    let mut meta = rules::details(cfg, &trace_job, "allowed");
    meta["message_id"] = id.into();
    super::trace_event(&store.hooks, "queued", Some(&trace_job), meta);
    Ok(true)
}
/// Hook delivery may lag the corresponding transcript. Use the same activation
/// boundary on both paths before touching the latest-message cache. Providers
/// that omit the optional timestamp still use the time of receipt.
pub(super) fn hook_current(cfg: &Value, source: &str, child: bool, payload: &Value) -> bool {
    if payload["timestamp"].is_null() {
        return true;
    }
    let cutoff = integrations::transcript_since(cfg, source, child, now());
    cutoff == 0 || fresh(payload, cutoff)
}

fn codex_hook_origin(
    store: &Store,
    state: &Value,
    cfg: &Value,
    key: &str,
    payload: &Value,
) -> Option<Origin<'static>> {
    if stopped(state) || !integrations::enabled(cfg, "codex") {
        return None;
    }
    let mut origin = Origin::hook(cfg, payload);
    // A known folder outside every rule is different from an unknown folder.
    let needs_cwd = rules::cwd(payload).is_none()
        && cfg["project_rules"]
            .as_array()
            .is_some_and(|v| !v.is_empty());
    origin.unverified_project = needs_cwd;
    origin.child =
        !payload["agent_id"].is_null() || integrations::codex_child_source(&payload["source"]);
    if let Some(id) = key.strip_prefix("codex:") {
        for path in candidates(store, state, Some(id))
            .into_iter()
            .filter(|p| session_key(p) == key)
            .take(2)
        {
            let Ok(mut f) = read_file(&path) else {
                continue;
            };
            let header = integrations::CodexOrigin::header(&mut f).ok()?;
            origin.child |= header.is_child();
            origin.role = header.role().or(origin.role);
            if origin.folder.is_none() {
                origin.folder = rules::folder(header.cwd());
            }
            if needs_cwd && origin.project.is_none() {
                use std::io::{Seek, SeekFrom};
                f.seek(SeekFrom::End(0)).ok()?;
                let recent = rules::recent_cwd_or(&mut f, false, header.cwd()).ok()?;
                if let Some(cwd) = recent.as_deref() {
                    origin.folder = rules::folder(Some(cwd));
                    origin.project = rules::project(cfg, Some(cwd));
                    origin.unverified_project = false;
                }
            }
        }
    }
    ((!origin.child || integrations::subagents(cfg, "codex"))
        && hook_current(cfg, "codex", origin.child, payload))
    .then_some(origin)
}
pub(super) fn permission(store: &Store, bin: &Path, p: &Value) -> io::Result<()> {
    let id = text(p, "session_id");
    if p["hook_event_name"] != "PermissionRequest" || !safe_id(id) {
        return Ok(());
    }
    let s = store.state()?;
    let cfg = super::update::listening_config(store, rules::runtime_cutoff(&s))?;
    let wants_permission =
        |child| integrations::request_enabled(&cfg, "codex", "permission_request", child);
    if cfg["speech_enabled"] == false
        || !(wants_permission(false)
            || (integrations::subagents(&cfg, "codex") && wants_permission(true)))
    {
        return Ok(());
    }
    let key = format!("codex:{id}");
    let Some(origin) = codex_hook_origin(store, &s, &cfg, &key, p) else {
        return Ok(());
    };
    if !wants_permission(origin.child) {
        return Ok(());
    }
    let cached = &s["__approval_contexts__"][&key];
    let mut r = [
        &p["approval_context"]["approvals_reviewer"],
        &p["approval_context"]["approvalsReviewer"],
        &p["approvals_reviewer"],
        &p["approvalsReviewer"],
    ]
    .into_iter()
    .filter_map(Value::as_str)
    .map(|v| v.trim().to_lowercase())
    .find(|v| reviewer(v));
    if r.is_none() && cached["updated_ts_ms"].as_i64().unwrap_or(0) >= now() - WINDOW {
        r = cached["approvals_reviewer"]
            .as_str()
            .filter(|v| reviewer(v))
            .map(str::to_owned)
    }
    if r.is_none() {
        'files: for path in candidates(store, &s, Some(id)).into_iter().take(2) {
            if let Ok((start, buf)) = read_file(&path).and_then(|f| recent(&f, 2 * 1024 * 1024)) {
                for raw in buf
                    .split(|b| *b == b'\n')
                    .skip(usize::from(start != 0))
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                {
                    if let Ok(v) = serde_json::from_slice::<Value>(raw) {
                        if v["type"] == "turn_context" {
                            r = v["payload"]["approvals_reviewer"]
                                .as_str()
                                .map(str::to_owned);
                            break 'files;
                        }
                    }
                }
            }
        }
    }
    if matches!(r.as_deref(), Some("auto_review" | "guardian_subagent")) {
        return Ok(());
    }
    let _lock = store.lock()?;
    let mut s = store.state()?;
    finish(
        store,
        bin,
        &mut s,
        &key,
        Action::Speak {
            phase: "attention".into(),
            line: super::attention::permission(&cfg, "codex", p),
            kind: Some("permission_request"),
            token: None,
        },
        &cfg,
        origin,
    )
    .map(|_| ())
}

pub(super) fn emit(store: &Store, bin: &Path, args: &[&str]) -> io::Result<()> {
    use std::io::Read;
    let bad = || io::Error::new(io::ErrorKind::InvalidInput, "invalid event");
    let bytes = if args == ["--stdin"] {
        let mut bytes = Vec::new();
        io::stdin().lock().take(65537).read_to_end(&mut bytes)?;
        bytes
    } else {
        let mut p = json!({"version":1});
        let mut i = args.iter();
        while let Some(arg) = i.next() {
            let (arg, value) = if let Some(pair) = arg.split_once('=') {
                pair
            } else {
                (*arg, *i.next().ok_or_else(bad)?)
            };
            let k = match arg {
                "--source" => "source",
                "--session" => "session_id",
                "--phase" => "phase",
                "--line" => "line",
                "--attention-type" => "attention_type",
                "--text" => "text",
                _ => return Err(bad()),
            };
            p[k] = value.into();
        }
        serde_json::to_vec(&p)?
    };
    let mut out = vec![0; 65536];
    let n = unsafe {
        jarvis_line_native::event::jarvis_event_v1(
            bytes.as_ptr(),
            bytes.len(),
            out.as_mut_ptr(),
            out.len(),
        )
    };
    if n <= 0 {
        return Err(bad());
    }
    let v: Value = serde_json::from_slice(&out[..n as usize])?;
    let source = v["source"].as_str().ok_or_else(bad)?;
    let key = format!("{source}:{}", text(&v, "session_id"));
    let a = Action::Speak {
        phase: text(&v, "phase").into(),
        line: text(&v, "line").into(),
        kind: match text(&v, "attention_type") {
            "input_required" => Some("input_required"),
            "permission_request" => Some("permission_request"),
            _ => None,
        },
        token: None,
    };
    let cfg = store.config()?;
    let _lock = store.lock()?;
    let mut s = store.state()?;
    let queued = finish(store, bin, &mut s, &key, a, &cfg, Origin::default())?;
    if queued {
        println!("Queued Jarvis Line event for {source}.")
    } else {
        println!("Accepted Jarvis Line event for {source}; runtime policy skipped playback.")
    }
    Ok(())
}
pub(super) fn notify(store: &Store, bin: &Path, v: &Value) -> io::Result<()> {
    let stop = v["hook_event_name"] == "Stop";
    if stop
        && (v["session_id"].as_str().is_none()
            || text(v, "last_assistant_message").trim().is_empty())
    {
        return Ok(());
    }
    let kind = ["hook_event_name", "event", "type"]
        .iter()
        .find_map(|k| v[*k].as_str())
        .unwrap_or("")
        .to_lowercase()
        .replace('_', "-");
    if !stop
        && !matches!(
            kind.as_str(),
            "agent-turn-complete" | "assistant-turn-complete" | "turn-complete"
        )
        && v["notification_type"] != "turn_complete"
    {
        return Ok(());
    }
    let mut key = None;
    let mut agree = |candidate: String| key.get_or_insert_with(|| candidate.clone()) == &candidate;
    let env = std::env::var("CODEX_THREAD_ID").ok();
    for id in ["thread-id", "thread_id", "session_id", "sessionId"]
        .iter()
        .filter_map(|k| v.get(*k))
        .filter(|id| !id.is_null())
        .map(Value::as_str)
        .chain(env.as_deref().map(Some))
    {
        let Some(id) = id else { return Ok(()) };
        let candidate = session_key(Path::new(id));
        if id.len() != 36
            || !candidate.starts_with("codex:")
            || candidate.len() != 42
            || !agree(candidate)
        {
            return Ok(());
        }
    }
    let keys = [
        "session_file",
        "session_path",
        "sessionFile",
        "sessionPath",
        "transcript_path",
        "transcriptPath",
        "conversation_file",
        "conversationFile",
    ];
    for (object, nested) in [
        (v, false),
        (&v["session"], true),
        (&v["conversation"], true),
    ] {
        for field in keys
            .iter()
            .copied()
            .chain(["path", "file"].into_iter().filter(|_| nested))
        {
            let Some(value) = object.get(field).filter(|p| !p.is_null()) else {
                continue;
            };
            let Some(path) = value.as_str().map(Path::new) else {
                return Ok(());
            };
            if !path.is_absolute()
                || !path.extension().is_some_and(|ext| ext == "jsonl")
                || !agree(session_key(path))
            {
                return Ok(());
            }
        }
    }
    let Some(key) = key else {
        return Ok(());
    };
    let mut phase = "final_answer";
    for field in ["message_phase", "phase"] {
        if let Some(value) = v.get(field) {
            phase = value.as_str().unwrap_or("");
            if priority(phase) != 1 {
                return Ok(());
            }
        }
    }
    // A completion may also contain user input. Prefer a single answer field.
    let message = if stop {
        v.get("last_assistant_message")
    } else {
        [
            "last-assistant-message",
            "last_assistant_message",
            "last_agent_message",
            "agent_message",
            "message",
            "content",
            "text",
        ]
        .iter()
        .find_map(|k| v.get(*k))
    };
    // The session cache proves neither the turn nor pending delivery. Leave
    // bodyless notifications to the transcript watcher, even for a recent final.
    let Some(message) = message else {
        return Ok(());
    };
    let mut parts = Vec::new();
    collect(message, &mut parts);
    let body = parts.join("\n");
    if body.trim().is_empty() {
        return Ok(());
    }
    let s = store.state()?;
    let cfg = super::update::listening_config(store, rules::runtime_cutoff(&s))?;
    let Some(mut origin) = codex_hook_origin(store, &s, &cfg, &key, v) else {
        return Ok(());
    };
    if let Some(line) = select(&body, &cfg) {
        // Stop and notify can name the same turn with different phase aliases.
        let mut turn_id = None;
        for turn in ["turn-id", "turn_id", "turnId"]
            .iter()
            .filter_map(|k| v.get(*k))
            .filter(|v| !v.is_null())
        {
            let Some(turn) = turn
                .as_str()
                .filter(|id| !id.trim().is_empty() && id.len() <= 128)
            else {
                return Ok(());
            };
            if *turn_id.get_or_insert(turn) != turn {
                return Ok(());
            }
        }
        let role = if origin.child { "child" } else { "main" };
        origin.final_id = turn_id.map(|id| digest(&[&key, "codex-final", role, id], 20));
        let a = spoken(phase, line);
        let _lock = store.lock()?;
        let mut s = store.state()?;
        finish(store, bin, &mut s, &key, a, &cfg, origin)?;
        if !live(&s[super::WATCH]) {
            drop(_lock);
            super::launch(store, bin, false)?;
        }
    }
    Ok(())
}

#[test]
fn only_final_output_can_match_a_completion_and_only_in_its_own_turn() {
    let mut origin = integrations::CodexOrigin::default();
    let mut accept = |v: Value| {
        assert!(origin.accepts(&v, false));
        let output = action(&v, &json!({})).expect("marked output");
        accepts_output(&mut origin, &v, &output)
    };
    let line = "Jarvis line: Finished.";
    let complete = |id: &str| {
        json!({"type":"event_msg","payload":{
        "type":"task_complete","turn_id":id,"last_agent_message":line}})
    };
    // A progress update can be muted while the same words are valid as a final.
    assert!(accept(json!({"type":"event_msg","payload":{
        "type":"agent_message","message":line,"phase":"commentary"}})));
    assert!(accept(complete("first")));
    assert!(!accept(complete("first")));
    assert!(accept(complete("second")));
    assert!(!accept(complete("second")));
}

#[test]
fn async_question_waits_for_a_real_reply_and_never_reads_answer_options() {
    let cfg = json!({"line_language":"Turkish"});
    let event = |payload| action(&json!({"type":"response_item","payload":payload}), &cfg);
    let ask = |title: &str| {
        event(
            json!({"type":"function_call","name":"request_user_input_async","call_id":"call_123",
        "arguments":json!({"questions":[{"title":title,"options":["private choice"]}]}).to_string()}),
        )
    };
    let Some(Action::Speak {
        line,
        kind: Some("input_required"),
        token: Some(t),
        ..
    }) = ask("Hangi ses?")
    else {
        panic!("missing question");
    };
    assert_eq!(line, "Yanıtınız gerekiyor: Hangi ses?");
    let long = format!(
        "{}Son kararı şimdi verelim mi?",
        "Önce değişiklikleri inceleyelim. ".repeat(10)
    );
    let Some(Action::Speak { line, .. }) = ask(&long) else {
        panic!()
    };
    assert_eq!(line, format!("Yanıtınız gerekiyor: {long}"));
    let Some(Action::Speak { line, .. }) = ask(&format!("{long} token=private")) else {
        panic!()
    };
    assert_eq!(line, "Devam etmek için yanıtınız gerekiyor.");
    let Some(Action::Speak { line, .. }) = ask("token=private") else {
        panic!("missing safe alert")
    };
    assert_eq!(line, "Devam etmek için yanıtınız gerekiyor.");
    assert!(event(
        json!({"type":"function_call_output","call_id":"call_123","output":"{\"accepted\":true}"})
    )
    .is_none());
    let reply = json!([{"questionItemId":json!(["request_user_input_async","call_123",0]).to_string(),"answer":"private answer"}]);
    let reply =
        format!("<send_user_message_question_reply>\n{reply}\n</send_user_message_question_reply>");
    let msg = |role: &str, text: &str| {
        event(json!({"type":"message","role":role,"content":[{"type":"input_text","text":text}]}))
    };
    assert!(msg("assistant", &reply).is_none());
    assert!(msg("user", "normal chat").is_none());
    let Some(Action::Cancel(answer)) = msg("user", &reply) else {
        panic!("missing cancellation")
    };
    assert_eq!(answer, t);
}

#[test]
fn response_item_uses_envelope_phase_before_legacy_final() {
    let mut event = json!({"type":"response_item","payload":{
        "type":"message","role":"assistant","text":"Jarvis line: Checking."}});
    let phase = |v: &Value| match action(v, &json!({})) {
        Some(Action::Speak { phase, .. }) => phase,
        _ => panic!("expected marked assistant message"),
    };
    assert_eq!(phase(&event), "final");
    event["phase"] = json!("commentary");
    assert_eq!(phase(&event), "commentary");
    event["payload"]["phase"] = json!("");
    assert_eq!(phase(&event), "commentary");
    event["payload"]["phase"] = json!("final_answer");
    assert_eq!(phase(&event), "final_answer");
    for blank in [json!(""), json!(null), json!("  ")] {
        for key in ["message", "item"] {
            assert_eq!(
                phase(
                    &json!({"phase":"commentary",key:{"role":"assistant","phase":blank,"text":"Jarvis line: Working."}})
                ),
                "commentary"
            );
        }
        assert_eq!(
            phase(
                &json!({"phase":"commentary","payload":{"type":"agent_message","phase":blank,"message":"Jarvis line: Working."}})
            ),
            "commentary"
        );
    }
}

#[test]
fn only_an_explicit_visible_summary_is_spoken() {
    let cfg = json!({"speak_without_prefix":true});
    let speak = |body: &str| {
        let v = json!({"type":"response_item","payload":{"type":"message","role":"assistant","phase":"final_answer","content":[{"type":"output_text","text":body}]}});
        match action(&v, &cfg) {
            Some(Action::Speak { line, .. }) => Some(line),
            _ => None,
        }
    };
    for msg in [
        "Ordinary first sentence. More details.",
        "Jarvis line: ",
        "<!--\nJarvis line: Hidden.\n-->",
        "~~~txt\nJarvis line: Example.\n~~~",
        "````md\n```example\nJarvis line: Nested sample.\n```\n````",
        "> ```md\n> Jarvis line: Quoted sample.\n> ```",
        "    Jarvis line: Indented example.",
        "**Jarvis line:**",
    ] {
        assert_eq!(speak(msg), None, "{msg}");
    }
    for fence in ["~~~", "```"] {
        for (outer, inner) in [("", "> "), ("> ", ""), ("> ", ">> "), ("> ", ">     ")] {
            let sample = format!(
                "{outer}{fence}md\n{inner}{fence}\n{outer}Jarvis line: Example.\n{outer}{fence}"
            );
            assert_eq!(speak(&sample), None, "{sample}");
            assert_eq!(
                speak(&format!("{sample}\nJarvis line: Done.")).as_deref(),
                Some("Done.")
            );
        }
    }
    assert_eq!(speak("> `Jarvis line: Ready.`").as_deref(), Some("Ready."));
    assert_eq!(
        speak("Setup notes. More details.\nJarvis line: All checks passed.").as_deref(),
        Some("All checks passed.")
    );
    assert_eq!(
        speak("````md\n```\n`````\n**Jarvis line:** All checks passed.").as_deref(),
        Some("All checks passed.")
    );
    assert!(action(&json!({"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"tool_result","text":"Jarvis line: Tool output."}]}}),&cfg).is_none());
}

#[test]
fn queue_pressure_cannot_claim_a_dropped_update_was_queued() {
    let mut jobs =
        vec![json!({"session_key":"a","message_id":"1","phase":"final","enqueued_ts_ms":10})];
    let progress =
        json!({"session_key":"b","message_id":"2","phase":"commentary","enqueued_ts_ms":11});
    assert!(!scheduled(&mut jobs, progress.clone(), 1, 11).unwrap());
    assert_eq!(jobs[0]["session_key"], "a");
    assert!(scheduled(&mut jobs, progress, 2, 12).unwrap());
    assert_eq!(jobs.len(), 2);
}
