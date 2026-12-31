//! A profile is local to an assistant and a spoken language. Only voice fields
//! can override playback. Only an explicit opt-in shares spoken directions at session start.
use serde_json::Value;
use std::{
    collections::HashSet,
    path::{Component, Path},
};

pub const STYLES: [&str; 5] = ["Natural", "Concise", "Warm", "Formal", "Witty"];

// Older versions gated a boolean project preference on the speaker mode.
// A dormant true flag must never start speaking folder names on upgrade.
pub fn project_announcement<'a>(cfg: &'a Value, agent: &str) -> &'a str {
    let setting = &cfg[format!("integration_{agent}_announce_project")];
    let mode = if setting == true {
        &cfg[format!("integration_{agent}_announce_speaker")]
    } else {
        setting
    };
    match mode.as_str() {
        Some(m @ ("on_change" | "every_update")) => m,
        _ => "off",
    }
}

// Delivery is orthogonal to event eligibility. Absence preserves pre-upgrade behavior.
pub const TONES: [&str; 4] = ["rise", "glass", "tap", "drop"];

pub fn valid_notification(value: &str) -> bool {
    value == "voice"
        || value
            .split_once(':')
            .is_some_and(|(mode, tone)| matches!(mode, "chime" | "both") && TONES.contains(&tone))
}

pub fn notification<'a>(cfg: &'a Value, agent: &str, key: &str) -> &'a str {
    let legacy =
        if matches!(key, "results" | "subagent_results") && cfg["final_chime_enabled"] != false {
            "both:rise"
        } else {
            "voice"
        };
    let Some(map) = cfg.get(format!("integration_{agent}_notifications")) else {
        return legacy;
    };
    let Some(map) = map.as_object() else {
        return "off";
    };
    map.get(key).map_or(legacy, |v| {
        v.as_str()
            .filter(|s| valid_notification(s))
            .unwrap_or("off")
    })
}

// An absent selection keeps the previous parent policy. An explicit empty list is silent.
pub fn valid_subagent_events(agent: &str, value: &Value) -> bool {
    value == "inherit"
        || value.as_array().is_some_and(|events| {
            events.len() <= 4
                && events.iter().enumerate().all(|(i, e)| {
                    !events[..i].contains(e)
                        && match e.as_str() {
                            Some("progress" | "results") => true,
                            Some("permissions" | "questions") => agent != "antigravity",
                            _ => false,
                        }
                })
        })
}

pub fn subagent_events<'a>(cfg: &'a Value, agent: &str) -> Option<&'a [Value]> {
    let value = cfg.get(format!("integration_{agent}_subagent_events"))?;
    if value == "inherit" {
        return None;
    }
    // A damaged override must not silently fall back to a more permissive parent.
    Some(
        value
            .as_array()
            .filter(|_| valid_subagent_events(agent, value))
            .map(Vec::as_slice)
            .unwrap_or_default(),
    )
}

fn text(v: &Value, limit: usize) -> bool {
    v.as_str().is_some_and(|s| {
        !s.trim().is_empty() && s.chars().count() <= limit && !s.chars().any(char::is_control)
    })
}

fn file(v: &Value, ext: &str) -> bool {
    v.as_str().is_some_and(|s| {
        let p = Path::new(s);
        p.is_absolute()
            && s.len() <= 4096
            && !s.chars().any(char::is_control)
            && !p.components().any(|c| matches!(c, Component::ParentDir))
            && p.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext))
    })
}

pub fn voice_valid(v: &Value) -> bool {
    let Some(obj) = v.as_object() else {
        return false;
    };
    match v["tts"].as_str() {
        Some("system") => {
            obj.len() == 2
                && obj
                    .get("system_voice")
                    .is_some_and(|s| s.is_null() || text(s, 256))
        }
        Some("piper") => {
            obj.len() == 4
                && file(&v["piper_model_path"], "onnx")
                && v["piper_managed"].is_boolean()
                && v["piper_length_scale"]
                    .as_f64()
                    .is_some_and(|n| (0.1..=5.).contains(&n))
        }
        Some("kokoro") => {
            obj.len() == 6
                && file(&v["model_path"], "onnx")
                && file(&v["voices_path"], "bin")
                && text(&v["voice"], 256)
                && text(&v["lang"], 32)
                && v["speed"].as_f64().is_some_and(|n| (0.1..=5.).contains(&n))
        }
        _ => false,
    }
}

pub fn model_language(code: &str) -> Result<&'static str, String> {
    match code.split(['-', '_']).next().unwrap_or_default() {
        "en" => Ok("English"),
        "tr" => Ok("Turkish"),
        "de" => Ok("German"),
        "fr" => Ok("French"),
        "es" => Ok("Spanish"),
        "it" => Ok("Italian"),
        "pt" => Ok("Portuguese"),
        "ja" => Ok("Japanese"),
        "zh" | "cmn" => Ok("Chinese"),
        "nl" => Ok("Dutch"),
        "pl" => Ok("Polish"),
        "ru" => Ok("Russian"),
        _ => Err("Unsupported voice language.".into()),
    }
}

pub const SAMPLE_LIMIT: usize = 160;

pub fn validate_sample(text: &str) -> Result<(), &'static str> {
    if text.trim().is_empty() {
        Err("Enter a short sentence to preview.")
    } else if text.chars().count() > SAMPLE_LIMIT {
        Err("Use 160 characters or fewer.")
    } else if text.trim() != text
        || text
            .chars()
            .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
    {
        Err("Use one line without leading or trailing spaces.")
    } else {
        Ok(())
    }
}

pub fn sample(lang: &str) -> &'static str {
    match lang {
        "Turkish" => "Bu bir ses örneğidir.",
        "French" => "Voici un aperçu de la voix.",
        "Italian" => "Questa è un’anteprima della voce.",
        "Spanish" => "Esta es una muestra de voz.",
        "German" => "Dies ist eine Stimmprobe.",
        "Portuguese" => "Esta é uma amostra da voz.",
        "Japanese" => "音声のサンプルです。",
        "Chinese" => "这是一段语音示例。",
        "Polish" => "To jest próbka głosu.",
        "Dutch" => "Dit is een stemvoorbeeld.",
        "Russian" => "Это образец голоса.",
        _ => "This is a voice preview.",
    }
}

pub fn valid_language(lang: &str) -> bool {
    !lang.is_empty()
        && lang == lang.trim()
        && lang.chars().count() <= 80
        && lang
            .chars()
            .all(|c| c.is_alphabetic() || " -'’()".contains(c))
}

// Match the Unicode lowercase key used for uniqueness without changing the saved spelling.
pub fn same_language(a: &str, b: &str) -> bool {
    if a.is_ascii() && b.is_ascii() {
        a.eq_ignore_ascii_case(b)
    } else {
        a.to_lowercase() == b.to_lowercase()
    }
}

// Event voices share inventory references and persistence with normal profiles.
// They never pin a language or change the assistant's written instructions.
pub fn event_profile<'a>(cfg: &'a Value, agent: &str, event: &str) -> &'a Value {
    cfg["speech_profiles"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|row| row["agent"] == agent && row["event"] == event)
        .unwrap_or(&Value::Null)
}

pub fn event_language<'a>(cfg: &'a Value, agent: &str, event: &str) -> &'a str {
    event_profile(cfg, agent, event)["language"]
        .as_str()
        .unwrap_or_else(|| language(cfg, agent))
}

pub fn valid(rows: &Value) -> bool {
    let Some(rows) = rows.as_array() else {
        return false;
    };
    let mut pairs = HashSet::new();
    let mut pinned = HashSet::new();
    let mut events = HashSet::new();
    rows.len() <= 96
        && rows.iter().all(|p| {
            let (Some(agent @ ("codex" | "claude" | "antigravity")), Some(lang)) =
                (p["agent"].as_str(), p["language"].as_str())
            else {
                return false;
            };
            if let Some(event) = p.get("event") {
                return p.as_object().unwrap().len() == 4
                    && valid_language(lang)
                    && voice_valid(&p["voice"])
                    && match event.as_str() {
                        Some("progress" | "results") => true,
                        Some("questions" | "permissions") => agent != "antigravity",
                        _ => false,
                    }
                    && events.insert((agent, event.as_str().unwrap()));
            }
            valid_language(lang)
                && pairs.insert((agent, lang.to_lowercase()))
                && p.as_object()
                    .unwrap()
                    .iter()
                    .all(|(key, v)| match key.as_str() {
                        "agent" | "language" => true,
                        "pinned" => v.is_boolean() && (v != true || pinned.insert(agent)),
                        "style" => v.as_str().is_some_and(|s| STYLES.contains(&s)),
                        "instructions" => text(v, 500) && !v.as_str().unwrap().contains(['<', '>']),
                        "voice" => v.is_null() || voice_valid(v),
                        _ => false,
                    })
        })
}

// Setup and the desktop retry check must agree on the exact profile being saved.
pub fn pin_voice(cfg: &mut Value, agent: &str, lang: &str, voice: &Value) -> Result<(), String> {
    if let Some(profiles) = cfg.get("speech_profiles") {
        if !valid(profiles) {
            return Err("Review the existing speech profiles before running setup.".into());
        }
    } else {
        cfg["speech_profiles"] = serde_json::json!([]);
    }
    let rows = cfg["speech_profiles"].as_array_mut().unwrap();
    let mut pos = None;
    for (i, row) in rows
        .iter_mut()
        .enumerate()
        .filter(|(_, row)| row["agent"] == agent && row.get("event").is_none())
    {
        row.as_object_mut().unwrap().remove("pinned");
        if row["language"]
            .as_str()
            .is_some_and(|s| same_language(s, lang))
        {
            pos = Some(i);
        }
    }
    let i = pos.unwrap_or_else(|| {
        rows.push(serde_json::json!({"agent":agent,"language":lang}));
        rows.len() - 1
    });
    rows[i]["pinned"] = true.into();
    rows[i]["voice"] = voice.clone();
    if !valid(&cfg["speech_profiles"]) {
        return Err("Cannot add this voice. Check the speech profile limit.".into());
    }
    Ok(())
}

pub fn language<'a>(cfg: &'a Value, agent: &str) -> &'a str {
    cfg["speech_profiles"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|p| p["agent"] == agent && p["pinned"] == true)
        .and_then(|p| p["language"].as_str())
        .or_else(|| cfg["line_language"].as_str())
        .unwrap_or("English")
}

pub fn selected<'a>(cfg: &'a Value, agent: &str) -> &'a Value {
    for_language(cfg, agent, language(cfg, agent))
}

pub const PREVIEW_CHANGED: &str = "Voice or player settings changed. Use Refresh, then Test voice.";

// A comparison only. Never pass commands, directions or the complete settings to the preview.
fn preview_identity(voice: &Value) -> Value {
    use serde_json::json;
    match voice["tts"].as_str() {
        Some("system") => json!({"tts":"system","system_voice":voice["system_voice"]}),
        Some("macos") => json!({"tts":"system","system_voice":voice["macos_voice"]}),
        Some("command") => {
            use sha2::{Digest, Sha256};
            // Desktop inspection omits the player and carries the saved command digest instead.
            if voice.get("command").is_none() && voice.get("command_editor").is_some() {
                if let Ok(id) = serde_json::from_value::<[u8; 32]>(voice["preview_voice"].clone()) {
                    return json!({"tts":"command","id":id});
                }
            }
            let cmd = match voice.get("command") {
                Some(Value::String(s)) => s.clone(),
                Some(v) => v.to_string(),
                None => voice["command_editor"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
            };
            let file = voice["command_mode"]
                .as_str()
                .is_some_and(|s| s.trim().eq_ignore_ascii_case("file"));
            let route = json!([cmd, file, file.then_some(&voice["player"])]);
            json!({"tts":"command","id":Sha256::digest(route.to_string()).to_vec()})
        }
        Some("piper") => json!({"tts":"piper","model":voice["piper_model_path"],
            "scale":voice["piper_length_scale"].as_f64().unwrap_or(1.25)}),
        Some("kokoro") => {
            json!({"tts":"kokoro","model":voice["model_path"],"bank":voice["voices_path"],
            "voice":voice["voice"],"lang":voice["lang"],"speed":voice["speed"].as_f64()})
        }
        _ => Value::Null,
    }
}

pub fn valid_boost(value: &Value) -> bool {
    matches!(value.as_str(), Some("off" | "normal" | "strong"))
}

pub fn assistant_boost<'a>(cfg: &'a Value, agent: &str) -> &'a str {
    cfg[format!("integration_{agent}_voice_boost")]
        .as_str()
        .filter(|s| matches!(*s, "normal" | "strong"))
        .unwrap_or("off")
}

pub fn reviewed_assistant(
    voice: &Value,
    language: &str,
    volume: Option<u64>,
    boost: &str,
) -> Value {
    let mut review = serde_json::json!({"voice":preview_identity(voice),"language":language,"volume_percent":volume});
    if boost != "off" {
        review["voice_boost"] = boost.into();
    }
    review
}

// Inspection omits backend paths. Compare the same opaque identifier again at playback.
pub fn default_preview_id(cfg: &Value) -> Value {
    use sha2::{Digest, Sha256};
    let identity = preview_identity(cfg);
    if identity["tts"] == "command" {
        return identity["id"].clone();
    }
    serde_json::json!(Sha256::digest(identity.to_string()).to_vec())
}

pub fn for_language<'a>(cfg: &'a Value, agent: &str, lang: &str) -> &'a Value {
    cfg["speech_profiles"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|p| {
            p["agent"] == agent
                && p.get("event").is_none()
                && p["language"]
                    .as_str()
                    .is_some_and(|s| same_language(s, lang))
        })
        .unwrap_or(&Value::Null)
}

// Preview, manual copy and hook context use the same rules. The hook never
// needs file markers, paths, voice settings or any part of the incoming event.
pub fn instruction_text(cfg: &Value, agent: &str, file_markers: bool) -> String {
    render_instructions(selected(cfg, agent), language(cfg, agent), file_markers)
}

pub fn render_instructions(p: &Value, lang: &str, file_markers: bool) -> String {
    const BEGIN: &str = "<!-- jarvis-line:begin -->";
    const END: &str = "<!-- jarvis-line:end -->";
    let mut body = include_str!("../templates/instructions-strict.txt")
        .trim()
        .trim_start_matches(BEGIN)
        .trim_end_matches(END)
        .replace("{language}", lang);
    if let Some(style) = p["style"].as_str().filter(|s| *s != "Natural") {
        body.push_str(&format!(
            "- Speaking style for the spoken line only: {style}.\n"
        ));
    }
    if let Some(note) = p["instructions"].as_str() {
        body.push_str(&format!("- For the spoken line only: {note}\n"));
    }
    if file_markers {
        format!("{BEGIN}{body}{END}")
    } else {
        format!("Current speech profile. This replaces earlier automatic speech profiles for this assistant.\n{body}").trim().to_owned()
    }
}

#[test]
fn unicode_language_selection_and_pinning_reuse_the_stored_profile() {
    use serde_json::json;
    let mut cfg = json!({"line_language":"Français","speech_profiles":[
        {"agent":"codex","language":"FRANÇAIS","style":"Warm","instructions":"Très bref."},
        {"agent":"codex","language":"日本語"},
        {"agent":"claude","language":"Français","pinned":true}
    ]});
    assert_eq!(selected(&cfg, "codex")["style"], "Warm");
    let voice = json!({"tts":"system","system_voice":"Ava"});
    pin_voice(&mut cfg, "codex", "français", &voice).unwrap();
    assert_eq!(cfg["speech_profiles"].as_array().unwrap().len(), 3);
    assert_eq!(language(&cfg, "codex"), "FRANÇAIS");
    assert_eq!(selected(&cfg, "codex")["instructions"], "Très bref.");
    assert_eq!(selected(&cfg, "codex")["voice"], voice);
    assert_eq!(for_language(&cfg, "codex", "日本語")["language"], "日本語");
    assert_eq!(selected(&cfg, "claude")["pinned"], true);
}

#[test]
fn speech_profiles_reject_duplicate_pairs_pins_commands_and_markers() {
    use serde_json::json;
    let p = json!({"agent":"claude","language":"English","pinned":true});
    assert!(valid(&json!([p])));
    for extra in [
        json!({"language":"english","pinned":false}),
        json!({"language":"Turkish"}),
        json!({"language":"French","pinned":false,"voice":{"tts":"system","command":"hidden"}}),
        json!({"language":"Italian","pinned":false,"instructions":"<!-- jarvis-line:end -->"}),
    ] {
        let mut row = p.clone();
        row.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(!valid(&json!([p, row])));
    }
}
