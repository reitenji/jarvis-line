//! Reviewed setup request shared by the packaged native CLIs.
use serde_json::{json, Value};
type R<T> = Result<T, String>;
const TARGETS: [&str; 5] = ["agents", "codex", "claude", "gemini", "antigravity"];
pub(crate) const MODES: [&str; 3] = ["final_only", "commentary_and_final", "off"];
pub(crate) const BACKENDS: [&str; 5] = ["kokoro", "system", "macos", "command", "piper"];
#[path = "setup_language.rs"]
mod names;
pub(crate) use names::language;
#[cfg(windows)]
pub(crate) fn valid_quiet_hours(value: &str) -> bool {
    fn clock(s: &str) -> bool {
        s.trim().split_once(':').is_some_and(|(h, m)| {
            h.parse::<u8>().is_ok_and(|hour| hour < 24)
                && m.parse::<u8>().is_ok_and(|minute| minute < 60)
        })
    }
    value.is_empty()
        || value
            .split_once('-')
            .is_some_and(|(a, b)| clock(a) && clock(b))
}
pub(crate) fn plan(mut p: Value) -> R<Value> {
    let obj = p.as_object().ok_or("setup plan must be an object")?;
    let bools = [
        "attention_enabled",
        "install_kokoro",
        "accept_kokoro_license",
        "install_piper",
        "accept_piper_license",
        "install_codex_hook",
        "install_claude_hook",
        "install_antigravity_hook",
        "start_runtime",
        "test_voice",
    ];
    if let Some(k) = obj.keys().find(|k| {
        !bools.contains(&k.as_str())
            && !(cfg!(windows)
                && matches!(
                    k.as_str(),
                    "volume_percent"
                        | "chime_volume_percent"
                        | "final_chime_enabled"
                        | "speech_enabled"
                        | "max_spoken_chars"
                        | "quiet_hours"
                        | "maintenance"
                        | "max_queue_size"
                        | "speak_without_prefix"
                        | "command_editor"
                ))
            && ![
                "version",
                "language",
                "tts",
                "speak_mode",
                "agent_target",
                "instruction_scope",
                "project_path",
            ]
            .contains(&k.as_str())
    }) {
        return Err(format!("unknown field: {k}"));
    }
    if p["version"] != 1 {
        return Err("unsupported setup plan version".into());
    }
    #[cfg(windows)]
    {
        if let Some(maintenance) = obj.get("maintenance") {
            let fields = maintenance
                .as_object()
                .ok_or("maintenance must be an object")?;
            for (key, value) in fields {
                let valid = match key.as_str() {
                    "update_check_enabled" | "cleanup_enabled" => value.is_boolean(),
                    "update_check_interval_hours" => value.as_u64().is_some_and(|n| n > 0),
                    "cleanup_interval_hours" => matches!(value.as_u64(), Some(24 | 168)),
                    _ => false,
                };
                if !valid {
                    return Err(format!("Invalid maintenance setting {key}"));
                }
            }
        }
        for key in ["volume_percent", "chime_volume_percent"] {
            if obj
                .get(key)
                .is_some_and(|v| v.as_u64().is_none_or(|n| n > 100))
            {
                return Err(format!("{key} must be a whole number between 0 and 100"));
            }
        }
        for key in [
            "final_chime_enabled",
            "speech_enabled",
            "speak_without_prefix",
        ] {
            if obj.get(key).is_some_and(|v| !v.is_boolean()) {
                return Err(format!("{key} must be boolean"));
            }
        }
        if obj.get("max_spoken_chars").is_some_and(|v| !v.is_u64()) {
            return Err("max_spoken_chars must be a nonnegative whole number".into());
        }
        if obj
            .get("max_queue_size")
            .is_some_and(|v| v.as_u64().unwrap_or(0) == 0)
        {
            return Err("max_queue_size must be a positive whole number".into());
        }
        if obj.get("command_editor").is_some_and(|v| !v.is_string()) {
            return Err("command_editor must be a string".into());
        }
        if obj
            .get("quiet_hours")
            .is_some_and(|v| !v.as_str().is_some_and(valid_quiet_hours))
        {
            return Err(
                "quiet_hours must be an empty string or a time range such as 22:00-08:00".into(),
            );
        }
    }
    p["language"] = language(p["language"].as_str().unwrap_or(""))?.into();
    for (k, opts) in [
        ("tts", &BACKENDS[..]),
        ("speak_mode", &MODES[..]),
        ("agent_target", &TARGETS[..]),
        ("instruction_scope", &["project", "global"][..]),
    ] {
        if !p[k].as_str().is_some_and(|s| opts.contains(&s)) {
            let val = p[k]
                .as_str()
                .map(|s| format!("'{s}'"))
                .unwrap_or_else(|| match &p[k] {
                    Value::Null => "None".into(),
                    Value::Bool(true) => "True".into(),
                    Value::Bool(false) => "False".into(),
                    v => v.to_string(),
                });
            return Err(format!("invalid {k}: {val}"));
        }
    }
    for k in bools {
        if p.get(k).is_none() {
            p[k] = json!(k == "start_runtime")
        } else if !p[k].is_boolean() {
            return Err(format!("{k} must be boolean"));
        }
    }
    if p["install_piper"] != p["accept_piper_license"] {
        return Err("Piper installation and explicit license acceptance must agree".into());
    }
    if p["install_piper"] == true && (p["tts"] != "piper" || p["language"] != "English") {
        return Err("verified Piper install requires English and the piper backend".into());
    }
    if p["install_kokoro"] == true && (p["tts"] != "kokoro" || p["language"] != "English") {
        return Err("verified Kokoro install requires English and the kokoro backend".into());
    }
    if p["install_kokoro"] != p["accept_kokoro_license"] {
        return Err(if p["install_kokoro"] == true {
            "Kokoro installation requires explicit license acceptance"
        } else {
            "Kokoro license acceptance requires an installation request"
        }
        .into());
    }
    if p["install_codex_hook"] == true && p["agent_target"] != "codex" {
        return Err("Codex hook installation requires the codex target".into());
    }
    if p["install_claude_hook"] == true && p["agent_target"] != "claude" {
        return Err("Claude Code hook installation requires the claude target".into());
    }
    if p["install_antigravity_hook"] == true {
        if cfg!(windows) {
            return Err("Antigravity hook installation is not available on Windows yet".into());
        }
        if p["agent_target"] != "antigravity" {
            return Err("Antigravity hook installation requires the antigravity target".into());
        }
    }
    if !p["project_path"].is_null() {
        if p["project_path"].as_str().is_none_or(|s| s.contains('\0')) {
            return Err("project_path must be a safe string or null".into());
        }
        if p["instruction_scope"] == "global" {
            return Err("global instruction scope cannot include project_path".into());
        }
    }
    Ok(p)
}
