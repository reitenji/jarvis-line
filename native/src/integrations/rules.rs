//! Shared by hook admission and the playback guards on both platforms.
//! Resolve transcript metadata lexically, never by opening a reported cwd.
use super::{active_since, enabled, local_mode, source_of_key, subagents};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Component, Path, PathBuf},
};

mod fullscreen;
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
        if !text.contains("\"cwd\"") {
            continue;
        }
        let Ok(v) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        let path = if claude {
            cwd(&v)
        } else if v["type"] == "turn_context" {
            cwd(&v["payload"])
        } else {
            None
        };
        if let Some(path) = path {
            return Ok(Some(path.into()));
        }
    }
    Ok(None)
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

fn hash(bytes: &[u8]) -> String {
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

/// Fill `{assistant}`, `{project}` and `{line}` in the user's message template.
/// An unknown value leaves no stray separator, and text inside the line is never expanded.
pub fn render(template: &str, line: &str, key: &str, folder: Option<&str>) -> String {
    let assistant = match source_of_key(key) {
        Some("codex") => "Codex",
        Some("claude") => "Claude",
        Some("antigravity") => "Antigravity",
        _ => "",
    };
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

pub fn apply_output(cfg: &mut Value, job: &Value) {
    if let Some(path) = model(cfg, source(job)) {
        cfg["piper_model_path"] = path.into();
        cfg["tts"] = "piper".into();
    }
    if let Some(percent) = matching(cfg, job)
        .and_then(|p| p["volume_percent"].as_u64())
        .filter(|p| *p <= 100)
    {
        cfg["volume"] = (percent as f64 / 100.0).into();
    }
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
        meta["message_id"] = if id.len() <= 128
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            id.into()
        } else {
            hash(id.as_bytes()).into()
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

fn setting(cfg: &Value, src: &str, project: Option<&Value>) -> (&'static str, &'static str) {
    let global = mode(field(cfg, "speak_mode"));
    if global == "off" {
        return ("global", "off");
    }
    let assistant = if src == "manual" {
        "inherit"
    } else {
        local_mode(cfg, src)
    };
    let local = project.and_then(|p| p["mode"].as_str());
    match (assistant, local) {
        ("off", _) => ("assistant", "off"),
        (_, Some("off")) => ("project", "off"),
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
            | "assistant_disabled"
            | "subagent_disabled"
            | "audio_device_unavailable"
            | "invalid_output_device"
            | "external_player_output_unsupported"
            | "local_time_unavailable"
    )
}

pub fn details(cfg: &Value, job: &Value, reason: &str) -> Value {
    let src = source(job);
    let project = matching(cfg, job);
    let (rule, setting) = setting(cfg, src, project);
    let child = job["subagent"] == true || field(job, "session_key").contains("/agent:");
    let backend = if model(cfg, src).is_some() {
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
        "reason":reason,"project":project.is_some(),"assistant_voice":model(cfg,src).is_some()})
}

fn game_active(cfg: &Value, probe: impl FnOnce() -> bool) -> bool {
    cfg["game_mode"] == "on" || (cfg["game_mode"] == "auto" && probe())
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
    if p == "attention" && cfg["attention_enabled"] != true {
        return Err("attention_disabled");
    }
    let project = matching(cfg, job);
    let (_, mode) = setting(cfg, src, project);
    if matches!(
        (mode, p),
        ("off", _) | ("final_only", "commentary") | ("commentary_only", "final")
    ) {
        return Err("speak_mode");
    }
    if project.is_some_and(|p| p["volume_percent"] == 0) {
        return Err("project_muted");
    }
    quiet(cfg)?;
    if p != "attention" && game_active(cfg, fullscreen::active) {
        return Err("game_mode");
    }
    Ok(())
}

fn repeat_key(job: &Value) -> String {
    hash(
        format!(
            "{}\0{}",
            field(job, "session_key"),
            field(job, "jarvis_line").trim()
        )
        .as_bytes(),
    )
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

/// Only completed playback is remembered, never failed, queued or muted lines.
pub fn remember(state: &mut Value, cfg: &Value, job: &Value, now: i64) -> bool {
    if window(cfg) == 0 {
        return false;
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
pub struct Speaking(Option<PathBuf>);
impl Speaking {
    pub fn start(hooks: &Path) -> Self {
        let path = hooks.join(".jarvis-speaking");
        let create = || -> io::Result<()> {
            if Self::ours(&path) {
                fs::remove_file(&path)?;
            }
            let mut file = tempfile::NamedTempFile::new_in(hooks)?;
            file.write_all(b"JL1\n")?;
            file.persist_noclobber(&path).map_err(|e| e.error)?;
            Ok(())
        };
        Self(create().ok().map(|_| path))
    }
    fn ours(path: &Path) -> bool {
        path.symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.len() == 4)
            && fs::read(path).is_ok_and(|b| b == b"JL1\n")
    }
}
impl Drop for Speaking {
    fn drop(&mut self) {
        if let Some(path) = &self.0 {
            if Self::ours(path) {
                let _ = fs::remove_file(path);
            }
        }
    }
}
