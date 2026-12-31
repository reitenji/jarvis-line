//! Shared by hook admission and the playback guards on both platforms.
//! Resolve transcript metadata lexically, never by opening a reported cwd.
use super::{active_since, enabled, event_mode, source_of_key, subagents};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Component, Path, PathBuf},
};

mod fullscreen;
pub mod speakers;
pub use speakers::spoken_update;
#[cfg(test)]
mod tests;

fn field<'a>(v: &'a Value, name: &str) -> &'a str {
    v[name].as_str().unwrap_or_default()
}

pub fn cwd(v: &Value) -> Option<&Path> {
    let path = Path::new(v["cwd"].as_str()?);
    (path.is_absolute() && path.as_os_str().len() <= 32768).then_some(path)
}

pub fn recent_cwd(file: &mut File, claude: bool) -> io::Result<Option<PathBuf>> {
    recent_cwd_or(file, claude, None)
}

pub fn recent_cwd_or(
    file: &mut File,
    claude: bool,
    header: Option<&Path>,
) -> io::Result<Option<PathBuf>> {
    let end = file.stream_position()?;
    let start = end.saturating_sub(256 * 1024);
    file.seek(SeekFrom::Start(start))?;
    let mut buf = vec![0; (end - start) as usize];
    let result = file.read_exact(&mut buf);
    file.seek(SeekFrom::Start(end))?;
    result?;
    let mut lines = buf.split(|b| *b == b'\n');
    if start != 0 {
        lines.next();
    }
    for line in lines.rev() {
        let Ok(text) = std::str::from_utf8(line) else {
            continue;
        };
        if !claude
            && text.contains("thread_settings_applied")
            && serde_json::from_str::<Value>(text).is_ok_and(|v| {
                v["type"] == "event_msg" && v["payload"]["type"] == "thread_settings_applied"
            })
        {
            // Older turns can belong to a copied parent transcript.
            break;
        }
        if !text.contains(if claude { "\"cwd\"" } else { "turn_context" }) {
            continue;
        }
        let Ok(v) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        if !claude && v["type"] == "turn_context" {
            return Ok(cwd(&v["payload"]).map(Path::to_owned));
        }
        if claude {
            if let Some(path) = cwd(&v) {
                return Ok(Some(path.to_owned()));
            }
        }
    }
    // A skipped prefix can hide a newer turn than the session header.
    Ok(if start == 0 {
        header.map(Path::to_owned)
    } else {
        None
    })
}

fn normal(path: &Path) -> Option<PathBuf> {
    #[cfg(windows)]
    let windows = {
        let value = path.to_str()?.replace('/', "\\").to_lowercase();
        value
            .strip_prefix(r"\\?\unc\")
            .map(|s| format!(r"\\{s}"))
            .unwrap_or_else(|| value.strip_prefix(r"\\?\").unwrap_or(&value).to_owned())
    };
    #[cfg(windows)]
    let path = Path::new(&windows);
    if !path.is_absolute() {
        return None;
    }
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                result.pop();
            }
            Component::CurDir => (),
            _ => result.push(component),
        }
    }
    Some(result)
}

pub(super) fn hash(bytes: &[u8]) -> String {
    hex::encode(&Sha256::digest(bytes)[..16])
}

/// A speakable name for the session's working folder: its last component only,
/// never the path. Separators that a voice would spell out become spaces.
pub fn folder(cwd: Option<&Path>) -> Option<String> {
    let name = cwd?.file_name()?.to_str()?;
    let spoken: String = name
        .chars()
        .map(|c| {
            if c.is_control() || "-_.".contains(c) {
                ' '
            } else {
                c
            }
        })
        .collect();
    let spoken = spoken.split_whitespace().collect::<Vec<_>>().join(" ");
    (!spoken.is_empty()).then(|| spoken.chars().take(48).collect())
}

fn assistant_name(key: &str) -> &'static str {
    match source_of_key(key) {
        Some("codex") => "Codex",
        Some("claude") => "Claude",
        Some("antigravity") => "Antigravity",
        _ => "",
    }
}

/// Fill `{assistant}`, `{project}` and `{line}` in the user's message template.
/// An unknown value leaves no stray separator, and text inside the line is never expanded.
pub fn render(template: &str, line: &str, key: &str, folder: Option<&str>) -> String {
    let assistant = assistant_name(key);
    let mut out = String::new();
    let mut dropped = false;
    let mut previous_label = false;
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        let (before, tail) = rest.split_at(start);
        let (name, value) = [
            ("{assistant}", assistant),
            ("{project}", folder.unwrap_or("")),
            ("{line}", line),
        ]
        .into_iter()
        .find(|(name, _)| tail.starts_with(name))
        .unwrap_or(("{", "{"));
        rest = &tail[name.len()..];
        // Words linking two labels (e.g. "in") belong to the pair, in any language.
        let label = matches!(name, "{assistant}" | "{project}");
        let linked = previous_label && label && before.contains(char::is_alphabetic);
        previous_label = label;
        if linked && value.is_empty() {
            continue;
        }
        // Drop the separator that followed a value we could not fill.
        out.push_str(if dropped && linked {
            ""
        } else if dropped {
            before.trim_start_matches(|c: char| c.is_whitespace() || ":,;-–—|/·)]".contains(c))
        } else {
            before
        });
        dropped = value.is_empty();
        if dropped {
            let kept = out
                .trim_end_matches(|c: char| c.is_whitespace() || "([".contains(c))
                .len();
            out.truncate(kept);
            if !out.is_empty() {
                out.push(' ');
            }
        }
        out.push_str(value);
    }
    out.push_str(if dropped {
        rest.trim_start_matches(|c: char| c.is_whitespace() || ":,;-–—|/·)]".contains(c))
    } else {
        rest
    });
    out.trim().to_owned()
}

/// Only the fingerprint of an explicitly configured directory goes to disk.
pub fn project(cfg: &Value, cwd: Option<&Path>) -> Option<String> {
    let rules = cfg["project_rules"].as_array().filter(|a| !a.is_empty())?;
    let path = normal(cwd?)?;
    let best = rules
        .iter()
        .filter_map(|r| normal(Path::new(r["path"].as_str()?)))
        .filter(|p| path.starts_with(p))
        .max_by_key(|p| p.components().count())?;
    Some(hash(best.as_os_str().as_encoded_bytes()))
}

/// An unmatched folder can become muted while waiting. Never store its path.
/// Missing and empty rule lists are equivalent, including for older queues.
pub fn project_revision(cfg: &Value) -> Option<String> {
    let rows = cfg["project_rules"].as_array()?;
    (!rows.is_empty()).then(|| hash(cfg["project_rules"].to_string().as_bytes()))
}

pub fn check_queued_project(cfg: &Value, job: &Value) -> Result<(), &'static str> {
    // Direct voice samples have neither a session nor a queue message ID.
    if job.get("session_key").is_some() || job.get("message_id").is_some() {
        let current = project_revision(cfg);
        if job["project_revision"].as_str() != current.as_deref()
            || job.get("project_id").is_some() && matching(cfg, job).is_none()
        {
            return Err("project_rules_changed");
        }
    }
    Ok(())
}

fn matching<'a>(cfg: &'a Value, job: &Value) -> Option<&'a Value> {
    let key = job["project_id"].as_str()?;
    cfg["project_rules"].as_array()?.iter().find(|rule| {
        normal(Path::new(field(rule, "path")))
            .is_some_and(|p| hash(p.as_os_str().as_encoded_bytes()) == key)
    })
}

fn model<'a>(cfg: &'a Value, source: &str) -> Option<&'a str> {
    let path = match source {
        "codex" => cfg["codex_piper_model"].as_str()?,
        "claude" => cfg["claude_piper_model"].as_str()?,
        _ => return None,
    };
    (Path::new(path).is_absolute() && path.to_ascii_lowercase().ends_with(".onnx")).then_some(path)
}

fn event_kind(job: &Value) -> &'static str {
    let raw = field(job, "phase");
    match phase(raw) {
        "attention" => match field(job, "attention_type") {
            "permission_request" => "permissions",
            "input_required" => "questions",
            _ => "",
        },
        "final" => "results",
        _ if matches!(raw, "commentary" | "progress") => "progress",
        _ => "", // Previews have no phase and always use the assistant's own voice.
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Notification<'a> {
    pub voice: bool,
    pub tone: Option<&'a str>,
}

pub fn notification<'a>(cfg: &'a Value, job: &Value) -> Notification<'a> {
    let kind = event_kind(job);
    let agent = source(job);
    let child = job["subagent"] == true || field(job, "session_key").contains("/agent:");
    let child_key;
    let key = if child {
        child_key = format!("subagent_{kind}");
        &child_key
    } else {
        kind
    };
    let value = crate::speech_profiles::notification(cfg, agent, key);
    Notification {
        voice: value == "voice" || value.starts_with("both:"),
        tone: value.split_once(':').map(|(_, tone)| tone),
    }
}

/// Questions and permissions are bounded by their input adapters, independently of summaries.
pub fn spoken_limit(cfg: &Value, job: &Value) -> usize {
    match event_kind(job) {
        "questions" | "permissions" => 0,
        _ => super::spoken_limit(cfg, source(job)),
    }
}

fn profile_voice<'a>(
    cfg: &'a Value,
    src: &str,
    job: &Value,
) -> Option<&'a serde_json::Map<String, Value>> {
    let profiles = &cfg["speech_profiles"];
    if src == "manual" || !crate::speech_profiles::valid(profiles) {
        return None;
    }
    crate::speech_profiles::event_profile(cfg, src, event_kind(job))["voice"]
        .as_object()
        .or_else(|| crate::speech_profiles::selected(cfg, src)["voice"].as_object())
}

pub fn apply_output(cfg: &mut Value, job: &Value) {
    let src = source(job);
    if let Some(voice) = profile_voice(cfg, src, job).cloned() {
        cfg.as_object_mut().unwrap().extend(voice);
    } else if let Some(path) = model(cfg, src) {
        cfg["piper_model_path"] = path.into();
        cfg["tts"] = "piper".into();
    }
    // A manual preview may already carry its reviewed assistant settings.
    if src != "manual" {
        cfg["voice_boost"] = crate::speech_profiles::assistant_boost(cfg, src).into();
    }
    if let Some(percent) = volume_percent(cfg, src, matching(cfg, job)) {
        cfg["volume"] = (percent as f64 / 100.0).into();
    }
}

fn volume_percent(cfg: &Value, src: &str, project: Option<&Value>) -> Option<u64> {
    project
        .and_then(|p| p["volume_percent"].as_u64())
        .or_else(|| cfg[format!("integration_{src}_volume_percent")].as_u64())
        .filter(|p| *p <= 100)
}

fn source(job: &Value) -> &'static str {
    match source_of_key(field(job, "session_key")) {
        Some("codex") => "codex",
        Some("claude") => "claude",
        Some("antigravity") => "antigravity",
        _ => "manual",
    }
}

fn phase(name: &str) -> &'static str {
    match name.trim().to_ascii_lowercase().as_str() {
        "attention" => "attention",
        "final" | "final_answer" | "final_response" | "final-response" => "final",
        _ => "commentary",
    }
}

/// Identity shared across queue, playback, and terminal trace events. Queue
/// documents may also contain identifiers from older, less strict adapters.
pub fn trace_identity(meta: &mut Value, job: &Value) {
    meta["source"] = source(job).into();
    meta["phase"] = phase(field(job, "phase")).into();
    if let Some(kind @ ("permission_request" | "input_required")) = job["attention_type"].as_str() {
        meta["attention_type"] = kind.into();
    }
    if let Some(id) = job["message_id"].as_str().filter(|s| !s.is_empty()) {
        meta["message_id"] = if id.len() == 20
            && id
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        {
            id.into()
        } else {
            hash(id.as_bytes())[..20].into()
        };
    }
    if let Some(id) = job["session_key"].as_str().filter(|s| !s.is_empty()) {
        meta["session_id"] = hash(id.as_bytes())[..12].into();
    }
}

fn mode(name: &str) -> &'static str {
    match name.trim().to_ascii_lowercase().as_str() {
        "off" | "silent" | "disabled" => "off",
        "both" | "commentary_and_final" | "all" => "commentary_and_final",
        "commentary_only" | "commentary" => "commentary_only",
        _ => "final_only",
    }
}

fn setting(
    cfg: &Value,
    src: &str,
    project: Option<&Value>,
    child: bool,
) -> (&'static str, &'static str) {
    let global = mode(field(cfg, "speak_mode"));
    if global == "off" {
        return ("global", "off");
    }
    let assistant = if src == "manual" {
        "inherit"
    } else {
        event_mode(cfg, src, child)
    };
    let local = project.and_then(|p| p["mode"].as_str());
    match (assistant, local) {
        ("off", _) => ("assistant", "off"),
        (_, Some("off")) => ("project", "off"),
        ("requests_only", _) => ("assistant", "requests_only"),
        ("commentary_only", Some("final_only")) => ("project", "requests_only"),
        ("commentary_only", _) => ("assistant", "commentary_only"),
        ("final_only", _) => ("assistant", "final_only"),
        (_, Some("final_only")) => ("project", "final_only"),
        (_, Some("commentary_and_final")) => ("project", "commentary_and_final"),
        ("commentary_and_final", _) => ("assistant", "commentary_and_final"),
        _ => ("global", global),
    }
}

pub fn is_skip(reason: &str) -> bool {
    matches!(
        reason,
        "retired"
            | "speech_disabled"
            | "speak_mode"
            | "quiet_hours"
            | "quiet_day"
            | "attention_disabled"
            | "snoozed"
            | "stopped"
            | "repeat"
            | "game_mode"
            | "project_muted"
            | "project_rules_changed"
            | "volume"
            | "assistant_disabled"
            | "subagent_disabled"
            | "model_unavailable"
            | "audio_device_unavailable"
            | "invalid_output_device"
            | "external_player_output_unsupported"
            | "local_time_unavailable"
    )
}

pub fn details(cfg: &Value, job: &Value, reason: &str) -> Value {
    let src = source(job);
    let project = matching(cfg, job);
    let child = job["subagent"] == true || field(job, "session_key").contains("/agent:");
    let (rule, setting) = setting(cfg, src, project, child);
    let voice = profile_voice(cfg, src, job);
    let backend = if !notification(cfg, job).voice {
        "chime"
    } else if let Some(voice) = voice {
        voice["tts"].as_str().unwrap()
    } else if model(cfg, src).is_some() {
        "piper"
    } else {
        match field(cfg, "tts").trim().to_ascii_lowercase().as_str() {
            "system" => "system",
            "macos" => "macos",
            "piper" => "piper",
            "command" => "command",
            _ => "kokoro",
        }
    };
    json!({"source":src, "phase":phase(field(job,"phase")), "setting":setting, "rule":rule, "subagent":child, "backend":backend,
        "reason":reason,"project":project.is_some(),"assistant_voice":voice.is_some() || model(cfg,src).is_some()})
}

fn game_active(cfg: &Value, probe: impl FnOnce() -> bool) -> bool {
    cfg["game_mode"] == "on" || (cfg["game_mode"] == "auto" && probe())
}

pub fn stopped(s: &Value) -> bool {
    !matches!(
        s["__runtime__"]["stopped"],
        Value::Null | Value::Bool(false)
    )
}

pub fn runtime_cutoff(state: &Value) -> i64 {
    state["__runtime__"]["silence_before_ms"]
        .as_i64()
        .unwrap_or(0)
}

/// Merge the listening interval with Stop Speaking in memory, never in user preferences.
pub fn apply_runtime_cutoff(cfg: &mut Value, cutoff: i64) {
    if cutoff > cfg["silence_before_ms"].as_i64().unwrap_or(0) {
        cfg["silence_before_ms"] = cutoff.into();
    }
}

pub(super) fn resume_at(cfg: &Value, observed_ms: i64) -> i64 {
    let stop = cfg["silence_before_ms"]
        .as_i64()
        .filter(|v| *v > 0)
        .map_or(0, |v| v.saturating_add(1));
    stop.max(
        cfg["snooze_until_ms"]
            .as_i64()
            .filter(|v| *v <= observed_ms)
            .unwrap_or(0),
    )
}

pub fn check(cfg: &Value, job: &Value, now: i64) -> Result<(), &'static str> {
    let src = source(job);
    let child = job["subagent"] == true || field(job, "session_key").contains("/agent:");
    if src != "manual" {
        if !enabled(cfg, src) {
            return Err("assistant_disabled");
        }
        if child && !subagents(cfg, src) {
            return Err("subagent_disabled");
        }
    }
    if cfg["speech_enabled"] == false {
        return Err("speech_disabled");
    }
    let enqueued = job["enqueued_ts_ms"]
        .as_i64()
        .or_else(|| field(job, "enqueued_ts_ms").trim().parse().ok())
        .unwrap_or(0);
    let until = cfg["snooze_until_ms"].as_i64().unwrap_or(0);
    if until > 0 && (now < until || enqueued < until) {
        return Err("snoozed");
    }
    let stop = cfg["silence_before_ms"].as_i64().unwrap_or(0);
    if stop > 0 && enqueued <= stop {
        return Err("stopped");
    }
    if src != "manual" && enqueued < active_since(cfg, src, child) {
        return Err("expired");
    }
    let p = phase(field(job, "phase"));
    if p == "attention" && !super::request_enabled(cfg, src, field(job, "attention_type"), child) {
        return Err("attention_disabled");
    }
    let project = matching(cfg, job);
    let (_, mode) = setting(cfg, src, project, child);
    if matches!(
        (mode, p),
        ("off", _)
            | ("requests_only", "final" | "commentary")
            | ("final_only", "commentary")
            | ("commentary_only", "final")
    ) {
        return Err("speak_mode");
    }
    if project.is_some_and(|p| p["volume_percent"] == 0) {
        return Err("project_muted");
    }
    let alert = notification(cfg, job);
    if !alert.voice {
        if alert.tone.is_none() {
            return Err("speak_mode");
        }
        if cfg.get("final_chime_volume").is_some_and(|v| {
            v.as_f64()
                .or_else(|| v.as_str()?.parse().ok())
                .is_none_or(|n| !(n > 0. && n <= 1.))
        }) {
            return Err("volume");
        }
    }
    // Gate every backend (including fallback and the final chime) before playback.
    if volume_percent(cfg, src, project).map_or_else(
        || {
            cfg["volume"]
                .as_f64()
                .or_else(|| cfg["volume"].as_str()?.trim().parse().ok())
                .is_some_and(|v| v <= 0.0)
        },
        |percent| percent == 0,
    ) {
        return Err("volume");
    }
    quiet(cfg)?;
    if p != "attention" && game_active(cfg, fullscreen::active) {
        return Err("game_mode");
    }
    Ok(())
}

fn repeat_key(job: &Value) -> String {
    let session = field(job, "session_key");
    let line = field(job, "jarvis_line").trim();
    let role = if job["subagent"] == true {
        "child\0"
    } else {
        ""
    };
    hash(format!("{session}\0{role}{line}").as_bytes())
}

fn window(cfg: &Value) -> i64 {
    match cfg["repeat_window_seconds"].as_i64() {
        Some(s @ (5 | 15 | 30 | 60)) => s * 1000,
        _ => 0,
    }
}

pub fn repeated(state: &Value, cfg: &Value, job: &Value, now: i64) -> bool {
    let span = window(cfg);
    span > 0
        && state["__spoken__"][repeat_key(job)]
            .as_i64()
            .is_some_and(|t| (0..span).contains(&now.saturating_sub(t)))
}

fn receipt<'a>(state: &'a mut Value, assistant: &str) -> &'a mut Value {
    let hooks = &mut state["__speech_hooks__"];
    if !hooks.is_object() {
        *hooks = json!({});
    }
    if !hooks[assistant].is_object() {
        hooks[assistant] = json!({});
    }
    &mut hooks[assistant]
}

fn delivery(state: &mut Value, job: &Value, outcome: &str, now: i64) -> bool {
    let agent = source(job);
    if agent == "manual"
        || job["assistant_update"] != true
        || phase(field(job, "phase")) != "final"
        || job["subagent"] == true
        || field(job, "session_key").contains("/agent:")
    {
        return false;
    }
    let Some(queued) = job["enqueued_ts_ms"]
        .as_i64()
        .filter(|t| *t > 0 && *t <= now)
    else {
        return false;
    };
    let entry = receipt(state, agent);
    if entry["observed_ms"].as_i64().is_some_and(|t| t > queued) {
        return false;
    }
    entry["observed_ms"] = queued.into();
    entry["outcome"] = outcome.into();
    entry["outcome_ms"] = now.into();
    true
}

/// Failure metadata is independent of replay suppression. Never store error
/// text, command lines, session IDs, or audio device names in a receipt.
pub fn failed_delivery(state: &mut Value, job: &Value, reason: &str, now: i64) -> bool {
    let outcome = match reason {
        "model_unavailable" => "model_unavailable",
        "audio_device_unavailable"
        | "invalid_output_device"
        | "external_player_output_unsupported" => "device_unavailable",
        "cancelled" | "stopped" => "cancelled",
        "repeat" | "expired" | "retired" | "debounced" => return false,
        "volume" => "muted",
        r if is_skip(r) => "muted",
        _ => "failed",
    };
    delivery(state, job, outcome, now)
}

/// Only completed playback is remembered, never failed, queued or muted lines.
pub fn remember(state: &mut Value, cfg: &Value, job: &Value, now: i64) -> bool {
    let assistant = source(job);
    if assistant != "manual" && notification(cfg, job).voice {
        speakers::remember(state, cfg, job, now);
        receipt(state, assistant)["played_ms"] = now.into();
        let muted = cfg["volume"]
            .as_f64()
            .or_else(|| cfg["volume"].as_str()?.parse().ok())
            .is_some_and(|v| v <= 0.);
        delivery(state, job, if muted { "muted" } else { "completed" }, now);
    }
    if window(cfg) == 0 {
        return assistant != "manual";
    }
    let history = &mut state["__spoken__"];
    if !history.is_object() {
        *history = json!({});
    }
    let entries = history.as_object_mut().unwrap();
    entries.retain(|_, v| {
        v.as_i64()
            .is_some_and(|t| (0..60_000).contains(&now.saturating_sub(t)))
    });
    if entries.len() > 256 {
        entries.clear();
    } else if entries.len() == 256 {
        if let Some(oldest) = entries
            .iter()
            .min_by_key(|(_, t)| t.as_i64())
            .map(|(k, _)| k.clone())
        {
            entries.remove(&oldest);
        }
    }
    entries.insert(repeat_key(job), now.into());
    true
}

fn quiet(cfg: &Value) -> Result<(), &'static str> {
    // SAFETY: localtime_r writes the caller's tm; read only on success.
    let tm = unsafe {
        let t = libc::time(std::ptr::null_mut());
        let mut tm = std::mem::MaybeUninit::<libc::tm>::uninit();
        #[cfg(unix)]
        let failed = libc::localtime_r(&t, tm.as_mut_ptr()).is_null();
        #[cfg(windows)]
        let failed = libc::localtime_s(tm.as_mut_ptr(), &t) != 0;
        if failed {
            return Err("local_time_unavailable");
        }
        tm.assume_init()
    };
    let day = (tm.tm_wday + 6) % 7;
    let named = [
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
        "sunday",
    ][day as usize];
    let quiet = |s: &str| s.trim().eq_ignore_ascii_case(named) || s.trim() == day.to_string();
    if cfg["quiet_days"].as_array().is_some_and(|a| {
        a.iter()
            .any(|x| x.as_i64() == Some(day as i64) || x.as_str().is_some_and(quiet))
    }) || field(cfg, "quiet_days").split(',').any(quiet)
    {
        return Err("quiet_day");
    }
    fn minutes(s: &str) -> Option<i64> {
        let (h, m) = s.trim().split_once(':')?;
        h.trim()
            .parse::<i64>()
            .ok()?
            .checked_mul(60)?
            .checked_add(m.trim().parse().ok()?)
    }
    if let Some((a, b)) = field(cfg, "quiet_hours").split_once('-') {
        if let (Some(a), Some(b)) = (minutes(a), minutes(b)) {
            let now = i64::from(tm.tm_hour * 60 + tm.tm_min);
            if (a <= b && (a..b).contains(&now)) || (a > b && (now >= a || now < b)) {
                return Err("quiet_hours");
            }
        }
    }
    Ok(())
}

/// Created under the exclusive audio lock. A crash may leave the marker behind.
/// An unrelated file or link must never block audio or be opened for output.
pub struct Speaking(Option<(PathBuf, File)>);
impl Speaking {
    pub fn start(hooks: &Path) -> Self {
        Self::publish(hooks, b"JL1\n")
    }

    pub fn for_job(hooks: &Path, job: &Value) -> Self {
        let agent = source(job);
        let key = field(job, "session_key");
        if agent == "manual" || !key.split_once(':').is_some_and(|(_, id)| !id.is_empty()) {
            return Self::start(hooks);
        }
        let id = hash(key.as_bytes());
        Self::publish(hooks, format!("JL2 {agent} {}\n", &id[..12]).as_bytes())
    }

    fn publish(hooks: &Path, bytes: &[u8]) -> Self {
        let path = hooks.join(".jarvis-speaking");
        let create = || -> io::Result<File> {
            if Self::ours(&path) {
                fs::remove_file(&path)?;
            }
            let mut file = tempfile::NamedTempFile::new_in(hooks)?;
            file.write_all(bytes)?;
            // Hold the lease before the atomic rename. A crashed chat marker
            // cannot identify a speaker, even before the next worker starts.
            if bytes.starts_with(b"JL2 ") {
                // Windows locks are mandatory. Leave other handles readable.
                #[cfg(windows)]
                file.as_file().try_lock_shared()?;
                #[cfg(unix)]
                file.as_file().try_lock()?;
            }
            file.persist_noclobber(&path).map_err(|e| e.error)
        };
        Self(create().ok().map(|file| (path, file)))
    }

    fn ours(path: &Path) -> bool {
        use crate::playback_marker::Playback;
        let Ok(meta) = path.symlink_metadata() else {
            return false;
        };
        if !meta.is_file() || meta.len() > 32 {
            return false;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if meta.nlink() != 1 {
                return false;
            }
        }
        let mut opts = File::options();
        opts.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            opts.custom_flags(0x00200000); // FILE_FLAG_OPEN_REPARSE_POINT
        }
        let Ok(file) = opts.open(path) else {
            return false;
        };
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if !file
                .metadata()
                .is_ok_and(|m| m.is_file() && m.file_attributes() & 0x400 == 0)
            {
                return false;
            }
        }
        let mut buf = Vec::new();
        file.take(33).read_to_end(&mut buf).is_ok() && Playback::parse(&buf).is_some()
    }
}
impl Drop for Speaking {
    fn drop(&mut self) {
        if let Some((path, _file)) = &self.0 {
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                let (Ok(open), Ok(current)) = (_file.metadata(), path.symlink_metadata()) else {
                    return;
                };
                if (open.dev(), open.ino()) != (current.dev(), current.ino()) {
                    return;
                }
            }
            if Self::ours(path) {
                let _ = fs::remove_file(path);
            }
        }
    }
}
