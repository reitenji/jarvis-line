//! Preferences shared by the desktop adapter and the local CLI.
use serde_json::Value;

use serde_json::json;
use std::collections::HashSet;
use std::path::{Component, Path};

pub fn defaults() -> Value {
    let mut fields = json!({
        "desktop_theme":"system",
        "game_mode":"off",
        "repeat_window_seconds":0,
        "snooze_until_ms":0,
        "silence_before_ms":0,
        "output_device":"",
        "codex_piper_model":"",
        "claude_piper_model":"",
        "speech_profiles":[],
        "integration_codex_instruction_mode":"manual",
        "integration_claude_instruction_mode":"manual",
        "project_rules":[]
    });
    for agent in ["codex", "claude", "antigravity"] {
        fields[format!("integration_{agent}_enabled")] = (agent == "codex").into();
        fields[format!("integration_{agent}_max_spoken_chars")] = 240.into();
        fields[format!("integration_{agent}_announce_speaker")] = "off".into();
        fields[format!("integration_{agent}_announce_project")] = "off".into();
        fields[format!("integration_{agent}_speak_mode")] = "inherit".into();
        fields[format!("integration_{agent}_attention_enabled")] = false.into();
        if agent != "antigravity" {
            fields[format!("integration_{agent}_request_kind")] = "both".into();
        }
        fields[format!("integration_{agent}_notifications")] = json!({});
        fields[format!("integration_{agent}_subagents")] = false.into();
        fields[format!("integration_{agent}_subagent_events")] = "inherit".into();
        fields[format!("integration_{agent}_voice_boost")] = "off".into();
        fields[format!("integration_{agent}_volume_percent")] = 70.into();
    }
    fields
}

// The desktop includes this module for validation; only the CLI builds the report.
#[allow(dead_code)]
pub fn populate(current: &mut Value, cfg: &Value) {
    current["preview_voice"] = crate::speech_profiles::default_preview_id(cfg);
    for (k, default) in defaults().as_object().unwrap() {
        if let Some(agent) = k
            .strip_prefix("integration_")
            .and_then(|k| k.strip_suffix("_announce_project"))
        {
            current[k] = crate::speech_profiles::project_announcement(cfg, agent).into();
            continue;
        }
        if k.ends_with("_speak_mode") && (cfg[k].is_null() || cfg[k] == "inherit") {
            current[k] = current["speak_mode"].clone();
            continue;
        }
        if k.ends_with("_subagent_events") && cfg.get(k).is_some_and(|v| !valid(k, v)) {
            current[k] = json!([]);
            continue;
        }
        let default = if k.ends_with("_max_spoken_chars") {
            current
                .get("max_spoken_chars")
                .filter(|v| v.is_u64())
                .unwrap_or(default)
        } else if k.ends_with("_attention_enabled") {
            &current["attention_enabled"]
        } else if k.ends_with("_volume_percent") {
            &current["volume_percent"]
        } else {
            default
        };
        current[k] = cfg
            .get(k)
            .filter(|v| valid(k, v))
            .unwrap_or(default)
            .clone();
    }
}

fn absolute(s: &str) -> bool {
    let p = Path::new(s);
    p.is_absolute()
        && s.len() <= 4096
        && !s.chars().any(char::is_control)
        && !p.components().any(|c| matches!(c, Component::ParentDir))
}

fn rules(value: &Value) -> bool {
    let Some(rows) = value.as_array() else {
        return false;
    };
    let mut seen = HashSet::new();
    rows.len() <= 64
        && rows.iter().all(|rule| {
            let Some(path) = rule["path"].as_str() else {
                return false;
            };
            let norm = if cfg!(windows) {
                path.replace('/', "\\").to_lowercase()
            } else {
                path.to_owned()
            };
            absolute(path)
                && seen.insert(std::path::PathBuf::from(norm))
                && matches!(
                    rule["mode"].as_str(),
                    Some("inherit" | "final_only" | "commentary_and_final" | "off")
                )
                && rule
                    .get("volume_percent")
                    .is_none_or(|v| v.as_u64().is_some_and(|n| n <= 100))
                && rule.as_object().is_some_and(|obj| {
                    obj.keys()
                        .all(|s| matches!(s.as_str(), "path" | "mode" | "volume_percent"))
                })
        })
}
pub fn valid(key: &str, v: &Value) -> bool {
    match key {
        "game_mode" => matches!(v.as_str(), Some("auto" | "off" | "on")),
        "desktop_theme" => matches!(v.as_str(), Some("system" | "light" | "dark")),
        "output_device" => v.as_str().is_some_and(|s| {
            (s.is_empty() || !s.trim().is_empty())
                && s.len() <= 1024
                && !s.chars().any(char::is_control)
        }),
        "codex_piper_model" | "claude_piper_model" => v.as_str().is_some_and(|s| {
            s.is_empty()
                || (absolute(s)
                    && Path::new(s)
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("onnx")))
        }),
        "repeat_window_seconds" => matches!(v.as_u64(), Some(0 | 5 | 15 | 30 | 60)),
        "snooze_until_ms" | "silence_before_ms" => v
            .as_i64()
            .is_some_and(|n| (0..=253_402_300_799_999).contains(&n)),
        "speech_profiles" => crate::speech_profiles::valid(v),
        "integration_codex_instruction_mode" | "integration_claude_instruction_mode" => {
            matches!(v.as_str(), Some("manual" | "automatic" | "off"))
        }
        _ if key.starts_with("integration_") => {
            let Some((agent, field)) = key["integration_".len()..].split_once('_') else {
                return false;
            };
            matches!(agent, "codex" | "claude" | "antigravity")
                && match field {
                    "speak_mode" => matches!(
                        v.as_str(),
                        Some(
                            "inherit"
                                | "final_only"
                                | "commentary_only"
                                | "commentary_and_final"
                                | "requests_only"
                                | "off"
                        )
                    ),
                    "notifications" => v.as_object().is_some_and(|map| {
                        map.iter().all(|(key, value)| {
                            let kind = key.strip_prefix("subagent_").unwrap_or(key);
                            (matches!(kind, "results" | "progress")
                                || agent != "antigravity"
                                    && matches!(kind, "permissions" | "questions"))
                                && value
                                    .as_str()
                                    .is_some_and(crate::speech_profiles::valid_notification)
                        })
                    }),
                    "subagent_events" => crate::speech_profiles::valid_subagent_events(agent, v),
                    "request_kind" if agent != "antigravity" => matches!(
                        v.as_str(),
                        Some("both" | "permission_request" | "input_required")
                    ),
                    "announce_project" if v.is_boolean() => true,
                    "announce_speaker" | "announce_project" => {
                        matches!(v.as_str(), Some("off" | "on_change" | "every_update"))
                    }
                    "enabled" | "subagents" | "attention_enabled" => v.is_boolean(),
                    "max_spoken_chars" => matches!(v.as_u64(), Some(0..=16384)),
                    "voice_boost" => crate::speech_profiles::valid_boost(v),
                    "volume_percent" => v.as_u64().is_some_and(|n| n <= 100),
                    _ => false,
                }
        }
        "project_rules" => rules(v),
        _ => false,
    }
}

#[test]
fn project_settings_require_unique_absolute_roots_and_known_options() {
    let root = std::env::temp_dir();
    let row = json!({"path":root,"mode":"inherit","volume_percent":65});
    assert!(valid("project_rules", &json!([row])));
    assert!(!valid("project_rules", &json!([row, row])));
    assert!(!valid(
        "project_rules",
        &json!([{"path":root,"mode":"off","command":true}])
    ));
    assert!(!valid(
        "project_rules",
        &json!([{"path":root,"mode":"inherit","volume_percent":101}])
    ));
    for (key, v) in defaults().as_object().unwrap() {
        assert!(valid(key, v), "{key}");
    }
}

#[allow(dead_code)]
// Report links to defaults before populate resolves them. Never send paths,
// commands, profile text or editable values in this metadata.
pub fn default_users(cfg: &Value) -> Value {
    let profiles_ok = crate::speech_profiles::valid(&cfg["speech_profiles"]);
    let mut users = json!({});
    for key in [
        "tts",
        "line_language",
        "volume_percent",
        "speak_mode",
        "attention_enabled",
    ] {
        users[key] = ["codex", "claude", "antigravity"]
            .into_iter()
            .filter(|&id| {
                let field = |k: &str| &cfg[format!("integration_{id}_{k}")];
                let profile = crate::speech_profiles::selected(cfg, id);
                match key {
                    "line_language" => profile["pinned"] != true,
                    "tts" => {
                        !(profiles_ok && profile["voice"].is_object()
                            || (id != "antigravity"
                                && cfg[format!("{id}_piper_model")].as_str().is_some_and(|p| {
                                    Path::new(p).is_absolute()
                                        && p.to_ascii_lowercase().ends_with(".onnx")
                                })))
                    }
                    "speak_mode" => field(key).is_null() || field(key) == "inherit",
                    "attention_enabled" => {
                        id != "antigravity"
                            && !field(key).is_boolean()
                            && !matches!(
                                field("speak_mode").as_str(),
                                Some("off" | "requests_only")
                            )
                    }
                    _ => !field(key).as_u64().is_some_and(|v| v <= 100),
                }
            })
            .map(Value::from)
            .collect::<Vec<_>>()
            .into();
    }
    users
}

#[test]
fn scope_distinguishes_an_explicit_value_from_an_equal_default() {
    let cfg = json!({
        "line_language":"English","volume_percent":70,"speak_mode":"final_only","attention_enabled":true,
        "integration_codex_volume_percent":70,"integration_claude_speak_mode":"final_only",
        "integration_codex_speak_mode":"inherit","integration_codex_attention_enabled":true,
        "speech_profiles":[{"agent":"codex","language":"English","pinned":true,
                            "voice":{"tts":"system","system_voice":null}}],
        "claude_piper_model":std::env::temp_dir().join("old.onnx")
    });
    let users = default_users(&cfg);
    assert_eq!(users["volume_percent"], json!(["claude", "antigravity"]));
    assert_eq!(users["speak_mode"], json!(["codex", "antigravity"]));
    assert_eq!(users["attention_enabled"], json!(["claude"]));
    assert_eq!(users["line_language"], json!(["claude", "antigravity"]));
    assert_eq!(users["tts"], json!(["antigravity"]));
}

#[test]
fn assistant_limits_reload_legacy_and_explicit_values() {
    let cfg = json!({"integration_codex_enabled":false,"integration_claude_enabled":true,"integration_claude_max_spoken_chars":120});
    let mut current = json!({"max_spoken_chars":300});
    populate(&mut current, &cfg);
    assert_eq!(current["integration_codex_enabled"], false);
    assert_eq!(current["integration_claude_enabled"], true);
    assert_eq!(current["integration_codex_max_spoken_chars"], 300);
    assert_eq!(current["integration_claude_max_spoken_chars"], 120);
    assert_eq!(current["integration_antigravity_enabled"], false);
    assert!(!valid("integration_claude_enabled", &json!("yes")));
    assert!(!valid("integration_codex_max_spoken_chars", &json!(16385)));
}

#[test]
fn voice_boost_defaults_off_and_accepts_only_named_levels() {
    for agent in ["codex", "claude", "antigravity"] {
        let key = format!("integration_{agent}_voice_boost");
        assert_eq!(defaults()[&key], "off");
        for level in ["off", "normal", "strong"] {
            assert!(valid(&key, &json!(level)));
        }
        assert!(!valid(&key, &json!(true)));
        assert!(!valid(&key, &json!("max")));
    }
}
