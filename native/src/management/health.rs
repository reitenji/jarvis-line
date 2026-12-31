use super::{fs::R, hooks, storage};
use crate::auxiliary::process_running as live;
use serde_json::{json, Value};
use std::{
    ffi::OsString,
    path::Path,
    process::{Command, ExitCode},
};
pub(super) const STATE: &str = ".jarvis_line_state.json";
const QUEUE: &str = "jarvis_line_audio_queue.json";
const CACHE: &str = "jarvis_line_latest_messages.json";
pub(super) fn file(h: &Path, n: &str) -> R<Option<Vec<u8>>> {
    let Some(dir) = crate::location::Dirs::at(h).folder(crate::location::Area::Runtime, false)?
    else {
        return Ok(None);
    };
    match n {
        STATE | QUEUE | CACHE => dir.dir.read_runtime(n),
        _ => dir.read(n),
    }
}
pub(super) fn state(h: &Path) -> R<Value> {
    file(h, STATE)?
        .map(|v| storage::object(&v))
        .unwrap_or_else(|| Ok(json!({})))
}
pub(super) fn child(bin: &Path, args: &[&str], timeout: u64) -> R<()> {
    let mut c = Command::new(bin.join("jarvis-line"));
    c.args(args);
    hooks::success(c, timeout)
}
pub(super) fn watch(bin: &Path, mode: &str) -> R<()> {
    if crate::watch::run(&[OsString::from(mode)], bin) == Some(ExitCode::SUCCESS) {
        Ok(())
    } else {
        Err(format!("Watcher {mode} failed"))
    }
}
#[test]
fn a_protected_process_is_alive_but_an_invalid_pid_is_not() {
    assert!(live(&json!(1)));
    for pid in [0_i64, -1, i64::MAX, 2_000_000_001] {
        assert!(!live(&json!(pid)));
    }
}
pub(super) fn backend(c: &Value) -> &str {
    c["tts"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("kokoro")
}
pub(super) fn truth(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
        Value::Number(n) => n.as_f64() != Some(0.),
    }
}
pub(super) fn py(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::String(s) => s.clone(),
        _ => v.to_string(),
    }
}
pub(super) fn ready(id: &str, c: &Value) -> (bool, String) {
    match id {
        "kokoro" | "piper" => match crate::voice_setup::ready(id, c) {
            Ok(()) => (true, "ready".into()),
            Err(e) => (false, e),
        },
        #[cfg(target_os = "linux")]
        "system" if cfg!(target_os = "linux") => match crate::system_speech::linux_engine() {
            Ok(path) => (true, path.into()),
            Err(reason) => (false, reason.into()),
        },
        "macos" | "system" => {
            if cfg!(target_os = "macos") && Path::new("/usr/bin/say").is_file() {
                (true, "say".into())
            } else {
                (false, "macOS say missing".into())
            }
        }
        "command" => (
            truth(&c["command"]),
            "Uses the existing reviewed custom command.".into(),
        ),
        _ => (false, "unknown tts backend".into()),
    }
}
fn warnings(data: &Value, c: &Value) -> Vec<String> {
    let id = backend(c);
    let caps = &data["contract"]["backends"][id];
    if caps.is_null() {
        return vec!["unknown tts backend".into()];
    }
    let mut out = vec![];
    for k in caps["ignores"].as_array().unwrap() {
        let k = k.as_str().unwrap();
        if c.get(k).is_some() {
            out.push(format!("{k} is ignored by {id}"))
        }
    }
    let lang = c["lang"].as_str().unwrap_or("");
    if id == "kokoro"
        && !lang.is_empty()
        && !["en-us", "en-gb", "fr-fr", "it", "ja", "cmn"].contains(&lang)
    {
        out.push("kokoro lang is not in supported language list".into())
    }
    let line = c["line_language"]
        .as_str()
        .unwrap_or("English")
        .trim()
        .to_lowercase();
    let en = matches!(line.as_str(), "en" | "english" | "");
    if !en && id == "piper" && !crate::library::profile_matches(c, id, &line) {
        out.push("the verified Piper voice supports English only".into())
    }
    if matches!(line.as_str(), "turkish" | "tr") && id == "kokoro" {
        out.push("line_language is Turkish but kokoro does not support Turkish; use command/Edge/OpenAI/custom TTS".into())
    }
    if en && id == "kokoro" && !matches!(lang, "en-us" | "en-gb") {
        out.push("line_language is English but kokoro lang is not en-us/en-gb".into())
    }
    out
}

// Setup and health must describe the same profile even if a save races the poll.
pub(super) struct Inspection {
    pub(super) config: Value,
    pub(super) exists: bool,
    pub(super) catalog: Value,
    pub(super) kokoro: (bool, String),
    pub(super) piper: (bool, String),
    pub(super) system: (bool, String),
}
pub(super) fn inspect(h: &Path) -> R<Inspection> {
    let (config, exists) = super::effective_config(h)?;
    Ok(Inspection {
        exists,
        catalog: storage::catalog(h)?,
        kokoro: ready("kokoro", &config),
        piper: ready("piper", &config),
        system: ready("system", &config),
        config,
    })
}
pub(super) fn snapshot(h: &Path, bin: &Path) -> R<Value> {
    snapshot_for(h, bin, &inspect(h)?)
}
pub(super) fn session_launch_enabled(cfg: &Value, registered: [&R<bool>; 3]) -> bool {
    jarvis_line_native::integrations::SOURCES
        .into_iter()
        .zip(registered)
        .any(|(agent, hook)| {
            matches!(hook, Ok(true)) && jarvis_line_native::integrations::enabled(cfg, agent)
        })
}
pub(super) fn snapshot_for(h: &Path, bin: &Path, view: &Inspection) -> R<Value> {
    let cfg = &view.config;
    let state = state(h)?;
    let stopped = jarvis_line_native::integrations::rules::stopped(&state);
    let watcher = &state["__watcher__"]["pid"];
    let audio = &state["__audio_worker__"]["pid"];
    let queue = file(h, QUEUE)?;
    let jobs = queue
        .as_deref()
        .and_then(|b| serde_json::from_slice::<Value>(b).ok())
        .and_then(|v| v["jobs"].as_array().map(Vec::len))
        .unwrap_or(0);
    let running = live(audio);
    let idle =
        !running && jobs == 0 && cfg["audio_worker_idle_exit_seconds"].as_f64().unwrap_or(0.) > 0.;
    let (kokoro, ref k) = view.kokoro;
    let (piper, ref p) = view.piper;
    let (system, ref s) = view.system;
    let warnings = warnings(&view.catalog, cfg);
    let codex = hooks::installed(h, bin);
    let claude = super::claude::installed(h, bin);
    let antigravity = super::antigravity::installed(h, bin);
    let active = !stopped && live(watcher);
    let waiting = !stopped
        && !active
        && (state["__runtime__"]["stopped"] == false
            || session_launch_enabled(cfg, [&codex, &claude, &antigravity]));
    let cli = bin.join("jarvis-line");
    let mut updates = json!({});
    for source in jarvis_line_native::integrations::SOURCES {
        updates[source] = jarvis_line_native::integrations::enabled(cfg, source).into();
    }
    Ok(
        json!({"assistant_updates":updates,"speech_hooks":jarvis_line_native::integrations::speech_hook_status(&state,cfg),"resume_update": crate::watch::resume_pending(&state),
        "config":view.exists,"hooks_json":h.join(".codex/hooks.json").exists(),"codex_hook_error":codex.is_err(),"codex_hook_installed":codex.unwrap_or(false),"antigravity_hook_error":antigravity.is_err(),"antigravity_hook_installed":antigravity.unwrap_or(false),"claude_hook_error":claude.is_err(),"claude_hook_installed":claude.unwrap_or(false),
        "watcher_script":cli.is_file(),"audio_worker_script":cli.is_file(),"kokoro":{"ok":kokoro,"detail":k},"piper":{"ok":piper,"detail":p},
        "system_tts":{"ok":system,"detail":s},"macos_say":{"ok":system && !cfg!(target_os="linux")},"command_tts":{"ok":truth(&cfg["command"]) && warnings.is_empty()},
        "watcher":{"stopped":stopped,"ok":active,"waiting":waiting,"pid":watcher},"audio_worker":{"ok":running||idle,"running":running,"idle_ok":idle,"pid":audio},
        "queue":queue.is_some(),"queue_jobs":jobs,"latest_cache":crate::location::Dirs::at(h).folder(crate::location::Area::Runtime,false)?.is_some_and(|d|d.path.join(CACHE).is_file()),"selected_tts":backend(cfg),"warnings":warnings}),
    )
}
pub(super) fn runtime(h: &Path, bin: &Path, mode: &str, test: bool) -> R<i32> {
    if mode != "start" {
        watch(bin, "stop")?;
        println!("Stop requested. New launches are disabled.");
        let s = state(h)?;
        let mut pending = vec![];
        for (key, label) in [
            ("__watcher__", "watcher"),
            ("__audio_worker__", "audio_worker"),
        ] {
            let r = &s[key];
            if r.is_object() {
                pending.push(format!(
                    "{label} ({}, pid={})",
                    if r["instance"].is_string() {
                        "pending"
                    } else {
                        "unverified legacy"
                    },
                    py(&r["pid"])
                ))
            }
        }
        if !pending.is_empty() {
            println!("Awaiting shutdown: {}\nA job already claimed may still play. Hung or pre-upgrade processes are not force-stopped.",pending.join(", "))
        }
        println!("Next: run `jarvis-line start` to start it again.");
    }
    if mode != "stop" {
        let ok = watch(bin, "start");
        println!(
            "Selected TTS: {}\nConfig written: {}\nWatcher launch: {}",
            backend(&super::load_config()?),
            storage::support(h).join("config.json").display(),
            if ok.is_ok() { "OK" } else { "FAILED (1)" }
        );
        ok?;
        if test {
            child(
                bin,
                &["tts", "test", "--text", "This is a voice preview."],
                90,
            )?
        }
    }
    Ok(0)
}
pub(super) fn status(h: &Path) -> R<i32> {
    let (c, _) = super::effective_config(h)?;
    let s = state(h)?;
    let w = &s["__watcher__"]["pid"];
    let a = &s["__audio_worker__"]["pid"];
    let rss = if live(a) {
        Command::new("/bin/ps")
            .args(["-o", "rss=", "-p", &py(a)])
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .and_then(|s| s.trim().parse::<f64>().ok())
            .map(|v| format!("{:.1}", v / 1024.))
    } else {
        None
    };
    let q = file(h, QUEUE)?.and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    let jobs = q
        .as_ref()
        .and_then(|v| v["jobs"].as_array())
        .map_or(0, Vec::len);
    let cache = match file(h, CACHE)? {
        Some(b) if b.len() > 16 * 1024 * 1024 => "n/a".into(),
        other => other
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .and_then(|v| v["sessions"].as_object().map(|o| o.len()))
            .unwrap_or(0)
            .to_string(),
    };
    println!("Jarvis Line status\ntts: {}\nwatcher: {} {}\naudio_worker: {} {}\naudio_worker_rss_mb: {}\naudio_worker_idle_exit_seconds: {}\naudio_worker_max_rss_mb: {}\nqueue_jobs: {jobs}\ncached_sessions: {cache}\nspeak_mode: {}",backend(&c),if !jarvis_line_native::integrations::rules::stopped(&s) && live(w){"running"}else{"stopped"},py(w),if live(a){"running"}else{"stopped"},py(a),rss.as_deref().unwrap_or("n/a"),py(c.get("audio_worker_idle_exit_seconds").unwrap_or(&json!(60))),py(c.get("audio_worker_max_rss_mb").unwrap_or(&json!(512))),c["speak_mode"].as_str().unwrap_or("final_only"));
    Ok(0)
}
pub(super) fn doctor(h: &Path, bin: &Path, as_json: bool, fix: bool) -> R<i32> {
    let mut v = snapshot(h, bin)?;
    if as_json {
        super::show(&v);
        return Ok(0);
    }
    fn check(ok: bool, label: &str, detail: &str) {
        println!(
            "[{}] {label}{}{}",
            if ok { "OK" } else { "WARN" },
            if detail.is_empty() { "" } else { " - " },
            detail
        )
    }
    println!("Jarvis Line doctor");
    for (field, label, path) in [
        (
            "config",
            "config",
            storage::read(h, false)?
                .1
                .unwrap_or_else(|| storage::support(h).join("config.json")),
        ),
        (
            "hooks_json",
            "Codex hooks.json",
            h.join(".codex/hooks.json"),
        ),
    ] {
        check(v[field] == true, label, &path.to_string_lossy())
    }
    check(
        v["codex_hook_installed"] == true,
        "Jarvis Line Codex hook",
        "",
    );
    check(
        v["claude_hook_installed"] == true,
        "Jarvis Line Claude Code hook",
        "",
    );
    check(
        v["antigravity_hook_installed"] == true,
        "Jarvis Line Antigravity hook",
        "",
    );
    for (field, label) in [
        ("watcher_script", "watcher script"),
        ("audio_worker_script", "audio worker script"),
    ] {
        check(
            v[field] == true,
            label,
            &bin.join("jarvis-line").to_string_lossy(),
        )
    }
    for (field, label) in [
        ("kokoro", "kokoro"),
        ("piper", "piper"),
        ("system_tts", "system TTS fallback"),
        ("macos_say", "macOS say fallback"),
    ] {
        check(
            v[field]["ok"] == true,
            label,
            v[field]["detail"].as_str().unwrap_or(""),
        )
    }
    if fix
        && (v["watcher"]["ok"] != true
            || v["audio_worker"]["running"] != true && v["queue_jobs"] != 0)
    {
        watch(bin, "session-start")?;
        v = snapshot(h, bin)?
    }
    check(
        v["watcher"]["ok"] == true,
        "watcher process",
        &format!("pid={}", py(&v["watcher"]["pid"])),
    );
    check(
        v["audio_worker"]["ok"] == true,
        "audio worker process",
        &format!(
            "{}pid={} queue_jobs={}",
            if v["audio_worker"]["idle_ok"] == true {
                "idle/stopped "
            } else {
                ""
            },
            py(&v["audio_worker"]["pid"]),
            v["queue_jobs"]
        ),
    );
    for (field, label, name) in [
        ("queue", "audio queue", QUEUE),
        ("latest_cache", "latest message cache", CACHE),
    ] {
        check(
            v[field] == true,
            label,
            &crate::location::active_path(crate::location::Area::Runtime)?
                .join(name)
                .to_string_lossy(),
        )
    }
    println!("Selected TTS: {}", py(&v["selected_tts"]));
    let warnings = v["warnings"].as_array().unwrap();
    if !warnings.is_empty() {
        println!("Config warnings:");
        for w in warnings {
            println!("- {}", py(w))
        }
        println!("Next: fix warnings with `jarvis-line config set ...` or switch TTS presets.")
    } else if v["watcher"]["ok"] != true || v["audio_worker"]["ok"] != true {
        println!("Next: run `jarvis-line doctor --fix` to restart the runtime.")
    } else {
        println!("Next: Jarvis Line is healthy. Use `jarvis-line tts test` to test speech.")
    }
    Ok(0)
}
