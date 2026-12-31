#[path = "management/antigravity.rs"]
mod antigravity;
#[path = "management/claude.rs"]
mod claude;
#[path = "management/extra.rs"]
mod extra;
#[path = "management/fs.rs"]
pub(crate) mod fs;
#[path = "management/health.rs"]
mod health;
#[path = "management/hooks.rs"]
mod hooks;
#[path = "management/setup.rs"]
mod setup;
#[path = "management/storage.rs"]
pub(crate) mod storage;
#[cfg(all(test, target_os = "macos"))]
#[path = "../tests/management/storage.rs"]
mod storage_tests;
#[path = "management/transaction.rs"]
pub(crate) mod transaction;
#[path = "management/uninstall.rs"]
mod uninstall;
use fs::R;
use serde_json::{json, Value};
use std::ffi::OsString;
use std::io::Read;
use std::path::Path;
use std::process::ExitCode;

pub(crate) fn config_catalog() -> R<Value> {
    #[allow(unused_mut)]
    let mut doc: Value = serde_json::from_str(include_str!("management/config-contract.json"))
        .map_err(|e| e.to_string())?;
    #[cfg(target_os = "linux")]
    {
        let p = &mut doc["contract"]["backends"]["piper"];
        let modes = ["playback_mode", "fallback_playback_mode"];
        p["ignores"]
            .as_array_mut()
            .unwrap()
            .retain(|k| !k.as_str().is_some_and(|s| modes.contains(&s)));
        p["supports"]
            .as_array_mut()
            .unwrap()
            .extend(modes.map(Value::from));
        p["description"] =
            "Verified local English Piper voice. Streams to the Linux audio player by default."
                .into();
    }
    Ok(doc)
}
pub fn stored_config() -> Result<Value, String> {
    storage::read(&storage::home()?, false).map(|(raw, _)| raw)
}
pub(crate) fn save_library(raw: &Value, updated: &Value) -> R<()> {
    storage::save(&storage::home()?, updated, Some(raw), false).map(drop)
}

pub fn load_config() -> Result<Value, String> {
    let home = storage::home()?;
    effective_config(&home).map(|(v, _)| v)
}

fn effective_config(home: &Path) -> R<(Value, bool)> {
    let (raw, source) = storage::read(home, true)?;
    let backend = raw["tts"].as_str().unwrap_or("kokoro");
    let mut config = storage::preset(home, backend)?;
    config
        .as_object_mut()
        .unwrap()
        .extend(raw.as_object().unwrap().clone());
    // Missing legacy preferences inherit defaults, malformed explicit consent does not.
    if raw.get("speech_enabled").is_some_and(|v| !v.is_boolean()) {
        config["speech_enabled"] = false.into();
    }
    crate::legacy_voice::apply(home, &mut config);
    if config["tts"] == "piper"
        && config["piper_model_path"].is_null()
        && config["piper_managed"] != true
        && !crate::location::Dirs::at(home).managed_models()?
    {
        config["piper_model_path"] =
            json!(home.join(".jarvis-line/tts/piper-models/en_GB-jarvis-high.onnx"));
    }
    crate::update_settings::effective(&mut config);
    Ok((config, source.is_some()))
}
pub fn patch_config(edits: &Value) -> Result<(), String> {
    crate::update_settings::validate_edit(edits)?;
    storage::save(&storage::home()?, edits, None, false).map(|_| ())
}
pub fn prepare_voice_support() -> Result<(), String> {
    storage::prepare(&storage::home()?)
}

fn due(now: u64, then: u64, hours: u64) -> bool {
    then == 0 || then > now || now.saturating_sub(then) >= hours.max(1).saturating_mul(3600)
}

#[test]
fn update_and_cleanup_obey_scheduled_intervals() {
    assert!(!due(86_400, 86_399, 24));
    assert!(due(86_401, 1, 24));
    assert!(due(86_400, 0, 24));
    assert!(!due(86_400, 1, 168));
}

// A desktop tick needs only the two clocks, not a voice probe or file inventory.
fn maintenance_status(h: &Path) -> R<Value> {
    let (cfg, source) = storage::read(h, false)?;
    let mut report = json!({"cleanup_due":false, "update_due":false});
    if source.is_none() {
        return Ok(report);
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_secs();
    if cfg.get("cleanup_enabled").is_none_or(|v| v == true) {
        let state = crate::auxiliary::cleanup_state().map_err(|e| e.to_string())?;
        report["cleanup_due"] = due(
            now,
            state["last_success_ts"].as_u64().unwrap_or(0),
            cfg["cleanup_interval_hours"].as_u64().unwrap_or(24),
        )
        .into();
    }
    if cfg.get("update_check_enabled").is_none_or(|v| v == true)
        && due(
            now,
            cfg["last_update_check_ts"].as_u64().unwrap_or(0),
            cfg["update_check_interval_hours"].as_u64().unwrap_or(24),
        )
    {
        crate::update_settings::validate_repo_setting(&cfg)?;
        report["update_due"] = true.into();
        report["official_release"] = cfg["update_git_repo"]
            .as_str()
            .is_none_or(|r| r == "https://github.com/reitenji/jarvis-line.git")
            .into();
    }
    Ok(report)
}

fn input(limit: u64) -> R<Vec<u8>> {
    let mut b = vec![];
    std::io::stdin()
        .lock()
        .take(limit + 1)
        .read_to_end(&mut b)
        .map_err(|e| e.to_string())?;
    if b.len() as u64 > limit {
        return Err("input exceeds 64 KiB".into());
    }
    Ok(b)
}
fn show(v: &Value) {
    println!("{}", serde_json::to_string_pretty(v).unwrap())
}
fn config_value(s: &str) -> Value {
    match s.to_ascii_lowercase().as_str() {
        "true" => return true.into(),
        "false" => return false.into(),
        "null" | "none" => return Value::Null,
        _ => {}
    }
    if (s.starts_with('[') && s.ends_with(']')) || (s.starts_with('{') && s.ends_with('}')) {
        if let Ok(v) = serde_json::from_str(s) {
            return v;
        }
    }
    if s.contains(',') {
        return json!(s
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>());
    }
    if s.contains('.') {
        if let Ok(n) = s.trim().parse::<f64>() {
            if n.is_finite() {
                return json!(n);
            }
        }
    } else if let Ok(n) = s.trim().parse::<i64>() {
        return json!(n);
    }
    s.into()
}
fn repr(v: &Value) -> String {
    match v {
        Value::String(s) => format!(
            "'{}'",
            s.replace('\\', "\\\\")
                .replace('\'', "\\'")
                .replace('\n', "\\n")
                .replace('\r', "\\r")
                .replace('\t', "\\t")
        ),
        Value::Array(a) => format!("[{}]", a.iter().map(repr).collect::<Vec<_>>().join(", ")),
        Value::Object(o) => format!(
            "{{{}}}",
            o.iter()
                .map(|(k, v)| format!("{}: {}", repr(&json!(k)), repr(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        _ => health::py(v),
    }
}
fn set(key: &str, s: &str) -> R<i32> {
    let h = storage::home()?;
    let (raw, src) = storage::read(&h, false)?;
    let cfg = load_config()?;
    let id = health::backend(&cfg);
    let data = storage::catalog(&h)?;
    let supports = &data["contract"]["backends"][id]["supports"];
    if supports
        .as_array()
        .is_some_and(|a| !a.contains(&json!(key)))
        && !(id == "command" && (key.starts_with("custom_") || key.starts_with("backend_")))
    {
        println!("{key} is not supported by {id}.\nUse `jarvis-line tts capabilities` to see supported settings.");
        return Ok(1);
    }
    let mut v = config_value(s);
    crate::update_settings::validate_edit(&json!({key: &v}))?;
    let invalid = match key {
        "cleanup_enabled" if !v.is_boolean() => Some("expected true or false."),
        "cleanup_interval_hours" if !matches!(v.as_i64(), Some(24 | 168)) => {
            Some("expected 24 or 168.")
        }
        "volume" | "final_chime_volume"
            if !v.as_f64().is_some_and(|n| (0.0..=1.0).contains(&n)) =>
        {
            Some("expected a number from 0.0 to 1.0.")
        }
        _ => None,
    };
    if let Some(e) = invalid {
        println!("Invalid value for {key}: {e}");
        return Ok(1);
    }
    if key == "final_chime_volume" {
        v = json!(v.as_f64().unwrap())
    }
    // Never persist effective-only legacy voice adaptation or materialize unrelated defaults.
    let mut next = if src.is_some() {
        raw.clone()
    } else {
        data["contract"]["defaults"].clone()
    };
    next[key] = v.clone();
    storage::save(&h, &next, Some(&raw), false)?;
    println!("Set {key} = {}", repr(&v));
    Ok(0)
}
fn config(args: &[&str]) -> Option<R<i32>> {
    match args {
        ["set", key, value] => return Some(set(key, value)),
        #[cfg(target_os = "macos")]
        ["import-preferences", "--preview"] | ["import-preferences", "--stage", _] => {
            return Some((|| {
                show(&storage::import::run(
                    &storage::home()?,
                    args.get(2).copied(),
                )?);
                Ok(0)
            })())
        }
        ["recover-ownership", "--check"] | ["recover-ownership", "--apply", _] => {
            return Some((|| {
                show(&storage::recover(&storage::home()?, args.get(2).copied())?);
                Ok(0)
            })())
        }
        ["patch"] => {
            return Some((|| {
                let v = jarvis_line_native::paths::settings_object(&input(65536)?)?;
                patch_config(&v)?;
                Ok(0)
            })())
        }
        ["get"] | ["get", _] | ["contract"] | ["defaults"] | ["schema"] => (),
        ["defaults" | "schema", "kokoro" | "command" | "macos" | "system" | "piper"] => (),
        _ => return None,
    }
    Some((|| {
        let h = storage::home()?;
        let data = storage::catalog(&h)?;
        let c = &data["contract"];
        match args {
            ["get"] => show(&load_config()?),
            ["get", k] => println!("{}", load_config()?[*k]),
            ["defaults"] => show(&data["presets"]),
            ["defaults", k] => show(&data["presets"][*k]),
            ["contract"] => {
                let mut v = c.clone();
                let primary = storage::support(&h).join("config.json");
                // The contract advertises the source path, not the user's settings.
                let p = storage::read(&h, false)?
                    .1
                    .unwrap_or_else(|| primary.clone());
                v["config_paths"] = json!([primary, p]);
                show(&v);
            }
            _ => {
                let mut all = json!({});
                for (id, b) in c["backends"].as_object().unwrap() {
                    let mut fields = json!({});
                    for f in b["supports"].as_array().unwrap() {
                        let k = f.as_str().unwrap();
                        fields[k] = c["fields"].get(k).cloned().unwrap_or_else(
                            || json!({"type":"unknown","description":"Backend-specific setting."}),
                        );
                    }
                    all[id] = json!({"description":b["description"],"supports":fields,"ignores":b["ignores"]});
                }
                show(if args.len() == 1 { &all } else { &all[args[1]] });
            }
        }
        Ok(0)
    })())
}
pub fn run(args: &[OsString], bin_dir: &Path) -> Option<ExitCode> {
    let words = args
        .iter()
        .map(|s| s.to_str())
        .collect::<Option<Vec<_>>>()?;
    let result = match &words[..] {
        ["integrations", "get", "--json"] | ["integrations", "patch", "--stdin", "--json"] => {
            (|| {
                let h = storage::home()?;
                if words[1] == "patch" {
                    let data: Value =
                        serde_json::from_slice(&input(65536)?).map_err(|e| e.to_string())?;
                    patch_config(&jarvis_line_native::integrations::patch(&data)?)?;
                }
                let cfg = load_config()?;
                let mut report = jarvis_line_native::integrations::snapshot(
                    &cfg,
                    hooks::installed(&h, bin_dir).unwrap_or(false),
                    claude::installed(&h, bin_dir).unwrap_or(false),
                );
                report["antigravity"] = jarvis_line_native::integrations::entry(
                    &cfg,
                    "antigravity",
                    antigravity::installed(&h, bin_dir).unwrap_or(false),
                );
                show(&report);
                Ok(0)
            })()
        }
        ["config", rest @ ..] => config(rest).or_else(|| extra::run(&words, bin_dir))?,
        ["maintenance", "status", "--json"] => storage::home()
            .and_then(|h| maintenance_status(&h))
            .map(|status| {
                show(&status);
                0
            }),
        ["setup", "inspect", flags @ ..] => {
            let (mut json, mut with_status, mut lang) = (false, false, None);
            let mut flags = flags.iter().copied();
            while let Some(flag) = flags.next() {
                match flag {
                    "--json" if !json => json = true,
                    "--language" if lang.is_none() => lang = Some(flags.next()?),
                    "--with-status" if !with_status => with_status = true,
                    _ => return None,
                }
            }
            if !json {
                return None;
            }
            storage::home().and_then(|h| setup::inspect(&h, bin_dir, lang, with_status))
        }
        ["setup", "apply", flags @ ..]
            if flags
                .iter()
                .all(|f| matches!(*f, "--json" | "--stdin" | "--managed")) =>
        {
            if !flags.contains(&"--json") || !flags.contains(&"--stdin") {
                println!(
                    "{}",
                    json!({"version":1,"ok":false,"error":"setup apply requires --stdin --json"})
                );
                Ok(2)
            } else {
                storage::home().and_then(|h| setup::apply(&h, bin_dir))
            }
        }
        ["voice", "uninstall-app", flags @ ..]
            if flags.iter().all(|f| {
                matches!(*f, "--json" | "--yes" | "--keep-voices" | "--remove-voices")
            }) =>
        {
            storage::home().map(|h| uninstall::run(&h, bin_dir, flags))
        }
        ["status"] => storage::home().and_then(|h| health::status(&h)),
        ["doctor", flags @ ..] if flags.iter().all(|f| matches!(*f, "--json" | "--fix")) => {
            storage::home().and_then(|h| {
                health::doctor(
                    &h,
                    bin_dir,
                    flags.contains(&"--json"),
                    flags.contains(&"--fix"),
                )
            })
        }
        [mode @ ("start" | "stop" | "restart")] => {
            storage::home().and_then(|h| health::runtime(&h, bin_dir, mode, false))
        }
        [mode @ ("start" | "restart"), "--test"] => {
            storage::home().and_then(|h| health::runtime(&h, bin_dir, mode, true))
        }
        [op @ ("install" | "uninstall"), "codex"] => (|| {
            let count = hooks::connect(&storage::home()?, bin_dir, "codex", *op == "install")?;
            if *op == "install" {
                println!("Installed or refreshed Codex SessionStart and PermissionRequest hooks.")
            } else {
                println!("Removed {count} Codex hook(s).")
            }
            Ok(0)
        })(),
        [op @ ("install" | "uninstall"), "antigravity"] => (|| {
            let count =
                hooks::connect(&storage::home()?, bin_dir, "antigravity", *op == "install")?;
            if *op == "install" {
                println!("Installed or refreshed Antigravity Stop and PostInvocation hooks.")
            } else {
                println!("Removed {count} Antigravity hook(s).")
            }
            Ok(0)
        })(),
        [op @ ("install" | "uninstall"), "claude"] => (|| {
            let count = hooks::connect(&storage::home()?, bin_dir, "claude", *op == "install")?;
            if *op == "install" {
                println!("Installed or refreshed Claude Code SessionStart, Stop and PermissionRequest hooks.")
            } else {
                println!("Removed {count} Claude Code hook(s).")
            }
            Ok(0)
        })(),
        _ => extra::run(&words, bin_dir)?,
    };
    Some(match result {
        Ok(n) => ExitCode::from(n as u8),
        Err(msg) => {
            eprintln!("Jarvis Line: {msg}");
            ExitCode::FAILURE
        }
    })
}
