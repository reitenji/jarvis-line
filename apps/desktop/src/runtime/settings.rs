//! Translate the compact desktop form into the native CLI's reviewed setup request or
//! a minimal settings patch. Neither operation writes a user file from the GUI.
use super::{Assistant, Result, Value, json};

const SCHEDULE: [&str; 4] = [
    "cleanup_enabled",
    "cleanup_interval_hours",
    "update_check_enabled",
    "update_check_interval_hours",
];
const EXTRAS: [&str; 9] = [
    "maintenance",
    "speech_enabled",
    "quiet_hours",
    "max_queue_size",
    "max_spoken_chars",
    "speak_without_prefix",
    "volume_percent",
    "chime_volume_percent",
    "final_chime_enabled",
];

pub(super) fn normalize(report: &mut Value, cfg: &Value) -> Result<()> {
    if report["current"].is_object() {
        crate::desktop_settings::populate(&mut report["current"], cfg);
    }
    let current = report["current"]
        .as_object_mut()
        .ok_or("Missing setup settings")?;
    for (key, default) in [
        ("speech_enabled", json!(true)),
        ("max_queue_size", json!(8)),
        ("max_spoken_chars", json!(240)),
        ("speak_without_prefix", json!(false)),
        ("final_chime_enabled", json!(true)),
    ] {
        current.insert(key.into(), cfg.get(key).cloned().unwrap_or(default));
    }
    for (key, field, default) in [
        ("volume", "volume_percent", 0.7),
        ("final_chime_volume", "chime_volume_percent", 1.),
    ] {
        let level = cfg[key]
            .as_f64()
            .or_else(|| cfg[key].as_str()?.parse().ok())
            .filter(|n| (0.0..=1.0).contains(n))
            .unwrap_or(default);
        current.insert(field.into(), json!((100. * level).round() as u8));
    }
    current.insert(
        "quiet_hours".into(),
        cfg["quiet_hours"].as_str().unwrap_or("").into(),
    );
    let editor = match &cfg["command"] {
        Value::String(s) => s.clone(),
        Value::Array(a) if !a.is_empty() => cfg["command"].to_string(),
        _ => String::new(),
    };
    current.insert("command_editor".into(), editor.into());
    let mut schedule = json!({});
    for key in SCHEDULE {
        schedule[key] = cfg.get(key).cloned().unwrap_or_else(|| {
            if key.ends_with("_enabled") {
                true.into()
            } else {
                24.into()
            }
        });
    }
    current.insert("maintenance".into(), schedule);
    report["speech_enabled"] = report["current"]["speech_enabled"].clone();
    Ok(())
}

// A baseline enables a three-way merge. If an external edit conflicts with a local
// edit, prompt for a fresh review instead of silently picking either value.
pub(super) fn changes(request: &Value, live: &Value) -> Result<Value> {
    let (before, draft) = if let Some(before) = request.get("before") {
        if !before.is_object() {
            return Err("Missing the original settings.".into());
        }
        (before, &request["changes"])
    } else {
        (live, request)
    };
    diff(before, draft, live)
}
fn diff(before: &Value, draft: &Value, live: &Value) -> Result<Value> {
    let mut result = json!({});
    for (key, value) in draft.as_object().ok_or("Expected settings")? {
        if value == &before[key] || value == &live[key] {
            continue;
        }
        if matches!(key.as_str(), "maintenance" | "codex" | "claude") {
            let inner = diff(&before[key], value, &live[key])?;
            if inner != json!({}) {
                result[key] = inner;
            }
        } else if live[key] != before[key] {
            return Err("Settings changed elsewhere. Refresh and review your edits.".into());
        } else {
            result[key] = value.clone();
        }
    }
    Ok(result)
}

pub(super) fn merge(current: &Value, edit: &Value) -> Value {
    let mut draft = current.clone();
    for (k, v) in edit.as_object().into_iter().flatten() {
        if k == "maintenance" {
            for (key, value) in v.as_object().into_iter().flatten() {
                draft[k][key] = value.clone();
            }
        } else {
            draft[k] = v.clone();
        }
    }
    draft
}

fn valid_hours(value: &str) -> bool {
    let clock = |s: &str| {
        s.split_once(':').is_some_and(|(h, m)| {
            h.parse::<u8>().is_ok_and(|h| h < 24) && m.parse::<u8>().is_ok_and(|m| m < 60)
        })
    };
    value.is_empty()
        || value
            .split_once('-')
            .is_some_and(|(a, b)| clock(a) && clock(b))
}

fn command(text: &str) -> Result<Value> {
    if text.trim().is_empty() {
        return Ok(json!([]));
    }
    let args: Value =
        serde_json::from_str(text).map_err(|_| "Use a JSON array of command arguments.")?;
    let row = args
        .as_array()
        .ok_or("Expected a JSON array of command arguments.")?;
    if !row
        .iter()
        .all(|v| v.as_str().is_some_and(|s| !s.contains('\0')))
    {
        return Err("Each command argument must be a string.".into());
    }
    if let Some(program) = row.first().and_then(Value::as_str) {
        let file = std::path::Path::new(program);
        if !file.is_absolute()
            || !file.is_file()
            || cfg!(windows)
                && !file
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        {
            return Err("Choose an existing executable by its full path.".into());
        }
    }
    Ok(args)
}

pub(super) fn patch(edit: &Value) -> Result<Value> {
    let mut out = json!({});
    for (key, value) in edit.as_object().ok_or("Expected a settings object")? {
        let key = key.as_str();
        match key {
            "maintenance" => {
                for (field, v) in value.as_object().ok_or("Invalid schedule")? {
                    let allowed = match field.as_str() {
                        "cleanup_enabled" | "update_check_enabled" => v.is_boolean(),
                        "cleanup_interval_hours" => matches!(v.as_u64(), Some(24 | 168)),
                        "update_check_interval_hours" => v.as_u64().is_some_and(|h| h > 0),
                        _ => false,
                    };
                    if !allowed {
                        return Err("Invalid schedule preference.".into());
                    }
                    out[field] = v.clone();
                }
            }
            "volume_percent" | "chime_volume_percent" => {
                let n = value
                    .as_u64()
                    .filter(|n| *n <= 100)
                    .ok_or("Volume must be between 0 and 100.")?;
                let name = if key == "volume_percent" {
                    "volume"
                } else {
                    "final_chime_volume"
                };
                out[name] = json!(n as f64 / 100.);
            }
            "command_editor" => out["command"] = command(value.as_str().ok_or("Invalid command")?)?,
            "quiet_hours" if value.is_null() || value.as_str().is_some_and(valid_hours) => {
                out[key] = if value == "" {
                    Value::Null
                } else {
                    value.clone()
                }
            }
            "line_language"
                if value.as_str().is_some_and(|s| {
                    !s.trim().is_empty()
                        && s.chars().count() <= 80
                        && s.chars().all(|c| c.is_alphabetic() || " -'’()".contains(c))
                }) =>
            {
                out[key] = value.clone()
            }
            "max_spoken_chars" if value.is_u64() => out[key] = value.clone(),
            "max_queue_size" if value.as_u64().is_some_and(|n| n > 0) => out[key] = value.clone(),
            "speech_enabled"
            | "final_chime_enabled"
            | "attention_enabled"
            | "speak_without_prefix"
                if value.is_boolean() =>
            {
                out[key] = value.clone()
            }
            "speak_mode"
                if matches!(
                    value.as_str(),
                    Some("final_only" | "commentary_and_final" | "off")
                ) =>
            {
                out[key] = value.clone()
            }
            "tts"
                if matches!(
                    value.as_str(),
                    Some("system" | "macos" | "command" | "piper" | "kokoro")
                ) =>
            {
                out[key] = value.clone()
            }
            key if crate::desktop_settings::valid(key, value) => out[key] = value.clone(),
            _ => return Err(format!("Unsupported setting or invalid value for {key}.")),
        }
    }
    Ok(out)
}

// A Save operation can reuse guided setup for selecting a managed voice,
// but must never inherit installation or hook choices from a profile.
pub(super) fn preferences_only(draft: &Value) -> Value {
    let mut prefs = json!({});
    for key in EXTRAS.into_iter().chain([
        "command_editor",
        "line_language",
        "tts",
        "speak_mode",
        "attention_enabled",
    ]) {
        if let Some(v) = draft.get(key) {
            prefs[key] = v.clone();
        }
    }
    prefs
}

pub(super) fn integration_edits(request: &Value, current: &Value) -> Result<Value> {
    let edit = changes(request, current)?;
    for (assistant, fields) in edit.as_object().ok_or("Missing integration choices.")? {
        if !matches!(assistant.as_str(), "codex" | "claude") {
            return Err("Unknown integration.".into());
        }
        for (key, value) in fields.as_object().ok_or("Invalid integration settings.")? {
            let valid = match key.as_str() {
                "enabled" | "subagents" => value.is_boolean(),
                "speak_mode" => matches!(
                    value.as_str(),
                    Some("inherit" | "off" | "final_only" | "commentary_and_final")
                ),
                _ => false,
            };
            if !valid {
                return Err("Unsupported integration setting.".into());
            }
        }
    }
    Ok(edit)
}

// Only replay values visible in Setup. Ordinary settings such as the command,
// volumes and cleanup schedule may have changed since the assistant opened.
pub(super) fn reviewed(request: &Value, current: &Value) -> Result<Value> {
    let mut review = json!({});
    for key in ["line_language", "tts", "speak_mode", "attention_enabled"] {
        if current[key] != request["before"][key] && current[key] != request[key] {
            return Err(
                "Settings changed elsewhere. Reopen Setup Assistant and review your choices."
                    .into(),
            );
        }
        review[key] = request[key].clone();
    }
    for key in [
        "agent_target",
        "instruction_scope",
        "project_path",
        "start_runtime",
        "test_voice",
        "install_codex_hook",
        "install_claude_hook",
        "install_kokoro",
        "install_piper",
        "accept_kokoro_license",
        "accept_piper_license",
    ] {
        if let Some(value) = request.get(key) {
            review[key] = value.clone();
        }
    }
    // Windows setup may derive this from speak_mode if not explicitly supplied.
    // Never unmute a profile just because a new engine was selected.
    review["speech_enabled"] = current["speech_enabled"].clone();
    Ok(review)
}

pub(super) fn make_plan(request: &Value, windows: bool) -> Result<Value> {
    let target = Assistant::setup_target(request)?;
    let mut plan = json!({
        "version":1,"agent_target":target.id(),
        "language":request.get("language").unwrap_or(&request["line_language"]),
        "tts":request["tts"], "speak_mode":request["speak_mode"],
        "attention_enabled":request["attention_enabled"],
        "instruction_scope":request.get("instruction_scope").cloned().unwrap_or(json!("global"))
    });
    if plan["instruction_scope"] == "project" {
        let dir = request["project_path"]
            .as_str()
            .filter(|p| std::path::Path::new(p).is_absolute())
            .ok_or("Choose a project folder first.")?;
        plan["project_path"] = dir.into();
    }
    for name in [
        "start_runtime",
        "test_voice",
        "install_codex_hook",
        "install_claude_hook",
        "install_kokoro",
        "install_piper",
        "accept_kokoro_license",
        "accept_piper_license",
    ] {
        let flag = request
            .get(name)
            .map_or(Some(false), Value::as_bool)
            .ok_or("Invalid setup choice")?;
        plan[name] = flag.into();
    }
    for assistant in [Assistant::Codex, Assistant::Claude] {
        if assistant != target && plan[assistant.hook_key()] == true {
            return Err(
                "The selected hooks do not match the assistant. Review setup again.".into(),
            );
        }
    }
    for id in ["piper", "kokoro"] {
        let download = plan[format!("install_{id}")] == true;
        if download != (plan[format!("accept_{id}_license")] == true)
            || download && (plan["tts"] != id || plan["language"] != "English")
        {
            return Err("Review and accept the license for the selected English voice.".into());
        }
    }
    if windows {
        for name in EXTRAS.into_iter().chain(["command_editor"]) {
            if let Some(v) = request.get(name) {
                plan[name] = if name == "quiet_hours" && v.is_null() {
                    "".into()
                } else {
                    v.clone()
                };
            }
        }
    }
    Ok(plan)
}

// The Windows voice API validates the original voice snapshot as well as the patch.
// Do the same for the macOS adapter before passing a restricted config patch.
pub(super) fn voice_request(input: &Value, inventory: &Value) -> Result<Value> {
    let current = &inventory["values"];
    if input.get("before").is_some_and(|s| s != current)
        || input.get("tts").is_some_and(|s| s != &inventory["tts"])
    {
        return Err("Voice settings changed. Review the current options first.".into());
    }
    let fields = input.get("changes").unwrap_or(input);
    let mut patch = json!({});
    for (k, v) in fields.as_object().ok_or("Expected voice preferences.")? {
        if current.get(k) == Some(v) {
            continue;
        }
        if current.get(k).is_none()
            || !inventory["options"][k]
                .as_array()
                .is_some_and(|opts| opts.contains(v))
        {
            return Err(format!("Unsupported value for {k}."));
        }
        patch[k] = v.clone();
    }
    Ok(json!({"tts":inventory["tts"],"before":current,"changes":patch}))
}

pub(super) fn mac_extras(request: &Value) -> Result<Value> {
    let mut edit = json!({});
    for key in EXTRAS.into_iter().chain(["command_editor"]) {
        if let Some(value) = request.get(key) {
            edit[key] = value.clone();
        }
    }
    patch(&edit)
}
