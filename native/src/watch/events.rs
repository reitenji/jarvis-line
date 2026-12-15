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
fn trim(s: &str, cfg: &Value) -> String {
    let line = norm(s);
    let max = cfg["max_spoken_chars"].as_u64().unwrap_or(240);
    if max > 0 && line.chars().count() as u64 > max {
        format!(
            "{}…",
            line.chars()
                .take(max as usize - 1)
                .collect::<String>()
                .trim_end()
        )
    } else {
        line
    }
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
        Value::Object(_) => {
            collect(&v["text"], parts);
            if v["type"].is_null()
                || matches!(text(v, "type"), "input_text" | "output_text" | "text")
            {
                collect(&v["content"], parts);
                collect(&v["value"], parts)
            }
        }
        _ => (),
    }
}
fn marked(body: &str, cfg: &Value) -> Option<String> {
    let prefixes: Vec<&str> = match &cfg["line_prefixes"] {
        Value::Array(a) if !a.is_empty() => a.iter().filter_map(Value::as_str).collect(),
        Value::String(s) if !s.is_empty() => s.split(',').map(str::trim).collect(),
        _ => vec!["Jarvis line:"],
    };
    for prefix in prefixes.into_iter().rev().filter(|s| !s.is_empty()) {
        for line in body.trim().lines().rev() {
            if line
                .get(..prefix.len())
                .is_some_and(|v| v.eq_ignore_ascii_case(prefix))
            {
                let s = line[prefix.len()..].trim();
                if !s.is_empty() {
                    return Some(trim(s, cfg));
                }
            }
        }
    }
    None
}
pub(super) fn select(body: &str, cfg: &Value) -> Option<String> {
    if let Some(line) = marked(body, cfg) {
        return Some(line);
    }
    if cfg["speak_without_prefix"] != true {
        return None;
    }
    let visible = body.split("```").step_by(2).collect::<Vec<_>>().join(" ");
    let mut spoken = String::new();
    for line in visible.lines().map(str::trim) {
        if line.is_empty()
            || ["::", "{", "}", "[", "]"]
                .iter()
                .any(|p| line.starts_with(p))
        {
            continue;
        }
        let line = line.trim_start_matches(['-', '*', '•']).trim();
        if line.to_ascii_lowercase().starts_with("skills used:")
            || line.to_ascii_lowercase().starts_with("jarvis line:")
        {
            continue;
        }
        for word in line
            .split_whitespace()
            .filter(|s| !s.starts_with("https://") && !s.starts_with("http://"))
        {
            if !spoken.is_empty() {
                spoken.push(' ')
            }
            spoken.push_str(&word.replace('`', ""));
            if word.ends_with(['!', '?', '.']) {
                return Some(trim(&spoken, cfg));
            }
        }
        if spoken.chars().count() >= 80 {
            break;
        }
    }
    (!spoken.is_empty()).then(|| trim(&spoken, cfg))
}
fn spoken(phase: &str, line: String) -> Action {
    Action::Speak {
        phase: phase.into(),
        line,
        kind: None,
        token: None,
    }
}
fn assistant(v: &Value, cfg: &Value) -> Option<Action> {
    let p = &v["payload"];
    let (m, phase) = if v["type"] == "response_item" {
        (p, text(p, "phase"))
    } else if p["type"] == "agent_message" {
        (
            p,
            p["phase"]
                .as_str()
                .or(v["phase"].as_str())
                .unwrap_or("commentary"),
        )
    } else if p["type"] == "task_complete" {
        return Some(spoken(
            "final_answer",
            marked(text(p, "last_agent_message"), cfg)?,
        ));
    } else {
        let m = [&v["message"], &v["item"]]
            .into_iter()
            .find(|m| m["role"] == "assistant" || m["type"] == "message")?;
        (m, text(m, "phase"))
    };
    if !m.is_object()
        || (!m["role"].is_null() && m["role"] != "assistant")
        || !matches!(text(m, "type"), "" | "agent_message" | "message")
    {
        return None;
    }
    let mut body = Vec::new();
    for k in ["content", "text", "message", "output_text"] {
        collect(&m[k], &mut body)
    }
    Some(spoken(
        if phase.is_empty() { "final" } else { phase },
        select(&body.join("\n"), cfg)?,
    ))
}
pub(super) fn action(v: &Value, cfg: &Value) -> Option<Action> {
    let p = &v["payload"];
    if v["type"] == "turn_context" {
        let r = text(p, "approvals_reviewer");
        return reviewer(r).then(|| Action::Reviewer(r.into()));
    }
    if v["type"] == "response_item" {
        if matches!(
            text(p, "type"),
            "function_call_output" | "custom_tool_call_output"
        ) {
            return token(&p["call_id"]).map(Action::Cancel);
        }
        if p["type"] == "function_call" && p["name"] == "request_user_input" {
            let args = text(p, "arguments");
            if args.len() > 32768 {
                return None;
            }
            let a: Value = serde_json::from_str(args).ok()?;
            let q = a["questions"].get(0)?;
            if a["autoResolutionMs"].as_f64().is_some_and(|n| n > 0.0)
                || (text(q, "question").trim().is_empty() && text(q, "header").trim().is_empty())
            {
                return None;
            }
            return Some(Action::Speak {
                phase: "attention".into(),
                line: super::attention::input(cfg, q),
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

fn prune(v: &mut Value, field: Option<&str>, cut: i64, max: usize) {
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
fn scheduled(jobs: &mut Vec<Value>, job: Value, limit: usize, ts: i64) -> io::Result<()> {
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
    *jobs = keep[..n as usize].iter().map(|&i| jobs[i].take()).collect();
    Ok(())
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
        s[key] = json!({"last_line_hash":r["last_line_hash"],"last_phase":r["last_phase"],"last_ts_ms":ts});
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
        r["last_line_hash"] = s[key]["last_line_hash"].clone();
    }
    q["watch_handoff"] = r;
    s["__watch_applied__"] = tag.into();
}

// Hook deliveries have no watcher offset, but still need child policy at playback.
#[derive(Default)]
pub(super) struct Origin<'a> {
    mark: Option<&'a str>,
    child: bool,
    project: Option<String>,
    folder: Option<String>,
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
            child,
            project,
            folder: None,
            observed_ms: Some(observed_ms),
        }
    }
    /// The working folder is spoken only through the message template; it is never stored.
    pub(super) fn in_folder(mut self, cwd: Option<&Path>) -> Self {
        self.folder = rules::folder(cwd);
        self
    }
    pub(super) fn hook(cfg: &Value, payload: &Value) -> Self {
        Self {
            project: rules::project(cfg, rules::cwd(payload)),
            folder: rules::folder(rules::cwd(payload)),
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
        let mut origin = Self::hook(cfg, payload);
        if rules::cwd(payload).is_none()
            && cfg["project_rules"]
                .as_array()
                .is_some_and(|v| !v.is_empty())
        {
            // Do not open any file path supplied by a hook. A prior transcript
            // observation may already have linked this session to a rule.
            if let Ok(cache) = store.load(LATEST) {
                let entry = &cache["sessions"][key]["latest"];
                if entry["session_key"] == key
                    && entry["updated_ts_ms"]
                        .as_i64()
                        .is_some_and(|ts| ts >= now() - WINDOW)
                {
                    origin.project = cached_project(entry);
                }
            }
        }
        origin
    }
}

fn cached_project(entry: &Value) -> Option<String> {
    entry["project_id"]
        .as_str()
        .filter(|id| id.len() == 32 && id.bytes().all(|c| c.is_ascii_hexdigit()))
        .map(str::to_owned)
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
fn publish(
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
    let line = trim(&line, cfg);
    if line.is_empty() {
        return Ok(false);
    }
    let mut trace_job = json!({"session_key":key, "phase":phase, "attention_type":kind,
        "subagent":child, "enqueued_ts_ms":origin.observed_ms.unwrap_or(ts)});
    if let Some(id) = &origin.project {
        trace_job["project_id"] = id.as_str().into();
    }
    let skipped = |reason| {
        let mut meta = rules::details(cfg, &trace_job, reason);
        meta["message_id"] = digest(&["skip", key, &phase, &ts.to_string(), &line], 20).into();
        super::trace_event(&store.hooks, "skipped", Some(&trace_job), meta);
        Ok(false)
    };
    let decision = rules::check(cfg, &trace_job, ts);
    // Never cache a line from a disabled provider or an excluded subagent.
    if let Err(reason @ ("assistant_disabled" | "subagent_disabled")) = decision {
        return skipped(reason);
    }
    if kind.is_none() {
        let (mut cache, _) = store.load_for_update(LATEST)?;
        if !cache["sessions"].is_object() {
            cache["sessions"] = json!({})
        }
        let sessions = cache["sessions"].as_object_mut().unwrap();
        sessions.retain(|_, v| v["latest"]["updated_ts_ms"].as_i64().unwrap_or(0) >= ts - WINDOW);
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
        slot["latest"] = entry.clone();
        if priority(&phase) == 1 {
            slot["latest_final"] = entry
        }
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
    let line = trim(
        &rules::render(template, &line, key, origin.folder.as_deref()),
        cfg,
    );
    if cfg["repeat_window_seconds"].as_i64().unwrap_or(0) > 0
        && rules::repeated(s, cfg, &json!({"session_key":key,"jarvis_line":line}), ts)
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
    let (mut q, _) = store.load_for_update(QUEUE)?;
    // A new publication of identical words is a new message. Replaying the
    // same watcher offset after a crash must still produce the same id.
    let publication = mark.map_or_else(
        || ts.to_string(),
        |m| {
            let pos = &s["__watch_offsets__"][m];
            format!("{}:{}:{}", pos["dev"], pos["ino"], pos["offset"])
        },
    );
    let id = digest(&[key, &phase, kind.unwrap_or(""), &line, &publication], 20);
    if already_published(&q, s, mark, &id) {
        apply_handoff(&q, s)?;
        return Ok(false);
    }
    if super::jobs::already_claimed(&q, key, &id, ts) {
        return Ok(false);
    }
    let mut job = json!({"message_id":id,"session_key":key,"phase":phase,"jarvis_line":line,
        "enqueued_ts_ms":trace_job["enqueued_ts_ms"]});
    if let Some(id) = &origin.project {
        job["project_id"] = id.as_str().into();
    }
    if child {
        job["subagent"] = true.into();
    }
    if let Some(k) = kind {
        if let ("input_required", Some(token)) = (k, token.as_deref()) {
            let inputs = &mut s["__watch_inputs__"];
            if !inputs.is_object() {
                *inputs = json!({})
            }
            prune(inputs, None, ts - 30_000, 63);
            inputs[digest(&[key, k, token], 24)] = ts.into();
        }
        job["attention_type"] = k.into();
        job["correlation_token"] = json!(token);
        job["expires_ts_ms"] = (ts + 30_000).into();
    }
    if q["jobs"].is_null() {
        q["jobs"] = json!([]);
    }
    scheduled(
        q["jobs"].as_array_mut().ok_or_else(invalid)?,
        job,
        cfg["max_queue_size"]
            .as_u64()
            .filter(|n| *n > 0)
            .unwrap_or(8) as usize,
        ts,
    )?;
    q["updated_ts_ms"] = ts.into();
    s.as_object_mut()
        .unwrap()
        .retain(|k, v| k.starts_with("__") || v["last_ts_ms"].as_i64().unwrap_or(0) >= ts - WINDOW);
    s[key] = json!({"last_line_hash":line_hash,"last_phase":identity,"last_ts_ms":ts});
    let input = token
        .as_deref()
        .filter(|_| kind == Some("input_required"))
        .map(|t| digest(&[key, "input_required", t], 24));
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
    cfg: &Value,
    key: &str,
    payload: &Value,
) -> io::Result<Option<Origin<'static>>> {
    if !integrations::enabled(cfg, "codex") {
        return Ok(None);
    }
    let mut origin = Origin::hook(cfg, payload);
    origin.child =
        !payload["agent_id"].is_null() || integrations::codex_child_source(&payload["source"]);
    if let Some(id) = key.strip_prefix("codex:") {
        for path in candidates(store, &store.state()?, Some(id))
            .into_iter()
            .filter(|p| session_key(p) == key)
            .take(2)
        {
            let Ok(mut f) = read_file(&path) else {
                continue;
            };
            let Ok(header) = integrations::CodexOrigin::header(&mut f) else {
                continue;
            };
            origin.child |= header.is_child();
            if origin.folder.is_none() {
                origin.folder = rules::folder(header.cwd());
            }
            if origin.project.is_none()
                && rules::cwd(payload).is_none()
                && cfg["project_rules"]
                    .as_array()
                    .is_some_and(|v| !v.is_empty())
            {
                use std::io::{Seek, SeekFrom};
                let recent = f
                    .seek(SeekFrom::End(0))
                    .ok()
                    .and_then(|_| rules::recent_cwd(&mut f, false).ok().flatten());
                origin.project = rules::project(cfg, recent.as_deref().or(header.cwd()));
            }
        }
    }
    Ok(((!origin.child || integrations::subagents(cfg, "codex"))
        && hook_current(cfg, "codex", origin.child, payload))
    .then_some(origin))
}
pub(super) fn permission(store: &Store, bin: &Path, p: &Value) -> io::Result<()> {
    let id = text(p, "session_id");
    if p["hook_event_name"] != "PermissionRequest" || !safe_id(id) {
        return Ok(());
    }
    let cfg = store.config()?;
    if cfg["attention_enabled"] != true || cfg["speech_enabled"] == false {
        return Ok(());
    }
    let key = format!("codex:{id}");
    let Some(origin) = codex_hook_origin(store, &cfg, &key, p)? else {
        return Ok(());
    };
    let s = store.state()?;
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
            line: super::attention::permission(&cfg, p),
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
    let kind = ["hook_event_name", "event", "type"]
        .iter()
        .find_map(|k| v[*k].as_str())
        .unwrap_or("")
        .to_lowercase()
        .replace('_', "-");
    if !matches!(
        kind.as_str(),
        "agent-turn-complete" | "assistant-turn-complete" | "turn-complete"
    ) && v["notification_type"] != "turn_complete"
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
    let cfg = store.config()?;
    let Some(mut origin) = codex_hook_origin(store, &cfg, &key, v)? else {
        return Ok(());
    };
    let mut parts = Vec::new();
    for k in [
        "last-assistant-message",
        "last_agent_message",
        "agent_message",
        "message",
        "content",
        "text",
    ] {
        collect(&v[k], &mut parts)
    }
    let body = parts.join("\n");
    let phase = v["phase"]
        .as_str()
        .or(v["message_phase"].as_str())
        .unwrap_or("final_answer");
    let a = if !body.trim().is_empty() {
        if priority(phase) != 1 {
            return Ok(());
        }
        marked(&body, &cfg).map(|line| spoken(phase, line))
    } else {
        let start = now();
        loop {
            let latest = store.load(LATEST)?;
            let entry = &latest["sessions"][&key]["latest_final"];
            let child = origin.child || entry["subagent"] == true;
            let since = jarvis_line_native::integrations::active_since(&cfg, "codex", child);
            if entry["session_key"] == key
                && entry["muted"] != true
                && priority(text(entry, "phase")) == 1
                && entry["updated_ts_ms"].as_i64().unwrap_or(0) >= since.max(start - 30_000)
            {
                origin.child = child;
                if origin.project.is_none() && rules::cwd(v).is_none() {
                    origin.project = cached_project(entry);
                }
                break Some(spoken(
                    text(entry, "phase"),
                    text(entry, "jarvis_line").into(),
                ));
            }
            if now() - start >= 2500 {
                break None;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    };
    if let Some(a) = a {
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
