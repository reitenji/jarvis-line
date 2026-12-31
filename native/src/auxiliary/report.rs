use super::*;
use std::collections::BTreeMap;

fn warnings(cfg: &Value, tts: &str) -> Vec<String> {
    let mut out = vec![];
    if !matches!(tts, "system" | "macos" | "command" | "piper" | "kokoro") {
        return vec!["unknown tts backend".into()];
    }
    for key in [
        "fallback_playback_mode",
        "lang",
        "macos_rate",
        "macos_voice",
        "model_path",
        "playback_mode",
        "speed",
        "system_rate",
        "system_voice",
        "voice",
        "voices_path",
    ] {
        let owner = if key.starts_with("macos_") {
            "macos"
        } else if key.starts_with("system_") {
            "system"
        } else {
            "kokoro"
        };
        if tts != owner && cfg.get(key).is_some() {
            out.push(format!("{key} is ignored by {tts}"));
        }
    }
    let lang = cfg["lang"].as_str().unwrap_or("");
    let line_lang = cfg["line_language"]
        .as_str()
        .unwrap_or("English")
        .trim()
        .to_lowercase();
    let turkish = matches!(line_lang.as_str(), "turkish" | "tr");
    let english = matches!(line_lang.as_str(), "english" | "en" | "");
    if tts == "kokoro" {
        if !matches!(lang, "" | "en-us" | "en-gb" | "fr-fr" | "it" | "ja" | "cmn") {
            out.push("kokoro lang is not in supported language list".into());
        }
        if turkish {
            out.push("line_language is Turkish but kokoro does not support Turkish; use command/Edge/OpenAI/custom TTS".into());
        } else if english && !matches!(lang, "en-us" | "en-gb") {
            out.push("line_language is English but kokoro lang is not en-us/en-gb".into());
        }
    } else if tts == "piper" && !english {
        out.push("the verified Piper voice supports English only".into());
    }
    out
}
fn duration(s: &str) -> Option<i64> {
    let s = s.trim().to_lowercase();
    let (v, n) = if let Some(x) = s.strip_suffix('h') {
        (x, 3600.)
    } else if let Some(x) = s.strip_suffix('m') {
        (x, 60.)
    } else {
        (s.strip_suffix('s').unwrap_or(&s), 1.)
    };
    let v = v.parse::<f64>().ok()? * n;
    v.is_finite().then_some(v as i64)
}
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::String(s) => !s.is_empty(),
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}
#[cfg(unix)]
fn release() -> String {
    let mut data = std::mem::MaybeUninit::<libc::utsname>::uninit();
    if unsafe { libc::uname(data.as_mut_ptr()) } != 0 {
        return "unknown".into();
    }
    unsafe { std::ffi::CStr::from_ptr((*data.as_ptr()).release.as_ptr()) }
        .to_string_lossy()
        .into_owned()
}
#[cfg(windows)]
fn release() -> &'static str {
    "unknown"
}
pub(super) fn run(args: &[OsString]) -> Result<()> {
    let a = Args::parse(
        args,
        &["--full"],
        &["--output", "--since", "--max-log-bytes"],
    )?;
    if !a.pos.is_empty() {
        return Err(invalid("unexpected argument"));
    }
    let bytes = a.int("--max-log-bytes", 5_000_000)?.max(0) as u64;
    if bytes > 16 * 1024 * 1024 {
        return Err(invalid("log cap exceeds 16 MiB"));
    }
    let since = a.opts.get("--since").and_then(|s| duration(s));
    let count = (!a.flag("--full")).then_some(80);
    let (watch, wm) = logs::log(logs::WATCH, count, bytes, since, false)?;
    let (audio, am) = logs::log(logs::AUDIO, count, bytes, since, false)?;
    let cfg = files::config()?;
    let tts = cfg["tts"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("kokoro");
    let queue = files::object(files::RUNTIME, files::QUEUE)?.unwrap_or_default();
    let jobs = queue["jobs"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let mut phases = BTreeMap::from([
        ("attention", 0),
        ("commentary", 0),
        ("final", 0),
        ("other", 0),
    ]);
    for job in jobs {
        *phases
            .entry(
                job["phase"]
                    .as_str()
                    .filter(|p| matches!(*p, "attention" | "commentary" | "final"))
                    .unwrap_or("other"),
            )
            .or_default() += 1;
    }
    let latest = "jarvis_line_latest_messages.json";
    let sessions = match files::read(files::RUNTIME, latest)? {
        Some(f) if f.metadata()?.len() > 16 * 1024 * 1024 => Value::Null,
        _ => json!(files::object(files::RUNTIME, latest)?
            .as_ref()
            .and_then(|v| v["sessions"].as_object())
            .map_or(0, |s| s.len())),
    };
    let summary = json!({"platform":{"system":match std::env::consts::OS{"macos"=>"Darwin","linux"=>"Linux","windows"=>"Windows",s=>s},"release":release(),"python":null},
        "selected_tts":if matches!(tts,"macos"|"system"|"command"|"kokoro"|"piper"){tts}else{"unknown"},
        "queue_jobs":jobs.len(),"cached_sessions":sessions,"config_warnings":warnings(&cfg,tts),
        "report":{"full_logs":count.is_none(),"max_log_bytes":bytes,"since_seconds":since},
        "logs":{"watcher":wm,"audio_worker":am}});
    let speak_mode = cfg["speak_mode"]
        .as_str()
        .filter(|mode| matches!(*mode, "final_only" | "commentary_and_final" | "off"))
        .unwrap_or("default/other");
    let config = json!({"command_configured":truthy(&cfg["command"]),"player_configured":truthy(&cfg["player"]),
        "speak_mode":speak_mode});
    let mut text="## Jarvis Line Support Report\n\nReview this report before posting it to a public issue.\n".to_owned();
    for (title, value) in [
        ("Summary", summary),
        ("Config Summary", config),
        ("Queue Summary", json!({"phases":phases})),
        (
            "Latest Message Summary",
            json!({"cached_sessions":sessions}),
        ),
    ] {
        text.push_str(&format!(
            "\n### {title}\n\n```json\n{}\n```\n",
            serde_json::to_string_pretty(&value)?
        ));
    }
    for (name, lines) in [("Watcher Log", watch), ("Audio Worker Log", audio)] {
        text.push_str(&format!(
            "\n### {name}\n\n```text\n{}\n```\n",
            if lines.is_empty() { "(empty)" } else { &lines }
        ));
    }
    if let Some(path) = a.opts.get("--output") {
        files::write_report(Path::new(path), &text)?;
        #[cfg(unix)]
        println!("Wrote support report: {path}\nNext: review this markdown, then paste the relevant parts into your issue.");
        #[cfg(windows)]
        println!("Wrote support report. Review it before sharing.");
    } else {
        println!("{text}");
    }
    Ok(())
}
