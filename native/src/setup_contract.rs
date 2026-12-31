//! Reviewed setup request shared by the packaged native CLIs.
use serde_json::{json, Value};
type R<T> = Result<T, String>;
const TARGETS: [&str; 5] = ["agents", "codex", "claude", "gemini", "antigravity"];
pub(crate) const MODES: [&str; 3] = ["final_only", "commentary_and_final", "off"];
pub(crate) const BACKENDS: [&str; 5] = ["kokoro", "system", "macos", "command", "piper"];
#[path = "setup_language.rs"]
mod names;
pub(crate) use names::language;
#[cfg(any(windows, target_os = "macos"))]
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
                "instruction_mode",
                "profile_voice",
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
    if p.get("profile_voice").is_some() || p.get("instruction_mode").is_some() {
        let mode = p["instruction_mode"].as_str().unwrap_or_default();
        let agent = p["agent_target"].as_str().unwrap_or_default();
        let profile =
            json!([{"agent":agent, "language":p["language"], "voice":p["profile_voice"]}]);
        if !matches!(mode, "automatic" | "manual" | "off")
            || (agent == "antigravity" && (cfg!(windows) || mode != "manual"))
            || (mode != "manual" && p["instruction_scope"] != "global")
            || p["profile_voice"]["tts"] != p["tts"]
            || !crate::speech_profiles::valid(&profile)
        {
            return Err("Invalid assistant voice or instruction mode.".into());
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

// Guided desktop setup owns one assistant. Only a fresh installation also
// needs playback defaults. A CLI plan without a profile keeps the legacy path.
pub(crate) fn apply_profile(cfg: &mut Value, p: &Value, existing: Option<&Value>) -> R<()> {
    let Some(voice) = p.get("profile_voice") else {
        return Ok(());
    };
    let agent = p["agent_target"].as_str().ok_or("Missing assistant")?;
    let lang = p["language"].as_str().ok_or("Missing language")?;
    if let Some(saved) = existing {
        *cfg = saved.clone();
    } else {
        cfg.as_object_mut()
            .unwrap()
            .extend(voice.as_object().ok_or("Missing voice")?.clone());
        if agent != "codex" {
            cfg["integration_codex_enabled"] = false.into();
        }
    }
    crate::speech_profiles::pin_voice(cfg, agent, lang, voice)?;
    // Re-running guided setup needs fresh evidence even for the same voice.
    cfg[format!("integration_{agent}_delivery_since_ms")] = (std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64)
        .into();
    if agent != "antigravity" {
        cfg[format!("integration_{agent}_instruction_mode")] = p["instruction_mode"].clone();
    }
    Ok(())
}

pub(crate) fn sample(p: &Value) -> &'static str {
    if p.get("profile_voice").is_some() {
        crate::speech_profiles::sample(p["language"].as_str().unwrap_or_default())
    } else {
        "This is a voice preview."
    }
}
