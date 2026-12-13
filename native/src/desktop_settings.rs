//! Preferences shared by the desktop adapter and the local CLI.
use serde_json::Value;

use serde_json::json;
use std::collections::HashSet;
use std::path::{Component, Path};

pub fn defaults() -> Value {
    json!({
        "desktop_theme":"system",
        "game_mode":"off",
        "repeat_window_seconds":0,
        "snooze_until_ms":0,
        "silence_before_ms":0,
        "output_device":"",
        "codex_piper_model":"",
        "claude_piper_model":"",
        "project_rules":[]
    })
}

// The desktop includes this module for validation; only the CLI builds the report.
#[allow(dead_code)]
pub fn populate(current: &mut Value, cfg: &Value) {
    for (k, default) in defaults().as_object().unwrap() {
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
