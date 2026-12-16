use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Page {
    #[default]
    General,
    Speech,
    Voice,
    Updates,
    Reliability,
    Advanced,
    Integrations,
    Setup,
    Review,
    Complete,
    Models,
    Library,
    Storage,
}

impl Page {
    pub const NAV: [Self; 7] = [
        Self::General,
        Self::Speech,
        Self::Voice,
        Self::Updates,
        Self::Reliability,
        Self::Advanced,
        Self::Integrations,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Speech => "Speech",
            Self::Voice => "Voice",
            Self::Updates => "Updates",
            Self::Reliability => "Reliability",
            Self::Advanced => "Advanced",
            Self::Integrations => "Integrations",
            Self::Setup => "Setup Assistant",
            Self::Review => "Review setup",
            Self::Complete => "Connect your session",
            Self::Models => "Voice options",
            Self::Library => "Voice Library",
            Self::Storage => "Storage review",
        }
    }
    pub fn parent(self) -> Self {
        match self {
            Self::Setup | Self::Review | Self::Complete => Self::General,
            Self::Models | Self::Library => Self::Voice,
            Self::Storage => Self::Reliability,
            _ => self,
        }
    }
}

#[derive(Default)]
pub struct Draft {
    pub before: Value,
    pub values: Value,
    latest: Value,
}

// Preserve the original values *only* for fields the user is still editing.
// Replacing the baseline on every poll would hide conflicting external edits.
fn merge(old: &Value, draft: &Value, incoming: &Value) -> (Value, Value) {
    if old == draft || incoming == draft {
        return (incoming.clone(), incoming.clone());
    }
    if let (Some(a), Some(b), Some(c)) = (old.as_object(), draft.as_object(), incoming.as_object())
    {
        let mut result = c.clone();
        let mut baseline = c.clone();
        for (key, value) in b {
            let prior = a.get(key).unwrap_or(&Value::Null);
            if value != prior {
                let (before, edit) = merge(prior, value, &incoming[key]);
                baseline.insert(key.clone(), before);
                result.insert(key.clone(), edit);
            }
        }
        (Value::Object(baseline), Value::Object(result))
    } else {
        (old.clone(), draft.clone())
    }
}
impl Draft {
    pub fn refresh(&mut self, settings: &Value) {
        (self.before, self.values) = merge(&self.before, &self.values, settings);
        self.latest = settings.clone();
    }
    pub fn saved(&mut self, submitted: &Value) {
        // A delayed file picker can finish after Apply was queued.
        // Only acknowledge values that were actually sent to the CLI.
        self.before = submitted["changes"].clone();
        self.latest = self.before.clone();
    }
    pub fn dirty(&self) -> bool {
        self.before != self.values
    }
    pub fn revert(&mut self) {
        self.before = self.latest.clone();
        self.values = self.latest.clone();
    }
    pub fn patch(&self) -> Value {
        json!({"before":self.before,"changes":self.values})
    }
}

pub fn value_label(key: &str, value: &Value) -> String {
    if key == "output_device" {
        return value["name"]
            .as_str()
            .unwrap_or("System default")
            .to_owned();
    }
    if let Some(n) = value.as_u64() {
        return match key {
            "repeat_window_seconds" if n == 0 => "Off".into(),
            "repeat_window_seconds" => format!("{n} seconds"),
            "cleanup_interval_hours" | "update_check_interval_hours" => match n {
                24 => "Daily".into(),
                168 => "Weekly".into(),
                _ => format!("Every {n} hours"),
            },
            "max_spoken_chars" => format!("{n} characters"),
            "max_queue_size" => format!("{n} lines"),
            "volume_percent" | "chime_volume_percent" => format!("{n}%"),
            _ => n.to_string(),
        };
    }
    if key == "speed" {
        return format!("{value}×");
    }
    if value.is_null() {
        if matches!(key, "language" | "engine" | "name") {
            return "All".into();
        }
        return if matches!(key, "system_voice" | "system_rate") {
            "System default"
        } else {
            "None"
        }
        .into();
    }
    if key == "piper_length_scale" {
        return format!("{value}×");
    }
    match value.as_str().unwrap_or_default() {
        "" if key == "quiet_hours" => "Off",
        "system" if key == "desktop_theme" => "System",
        "dark" if key == "desktop_theme" => "Dark",
        "light" if key == "desktop_theme" => "Light",
        "on" if key == "game_mode" => "Always",
        "auto" if key == "game_mode" => "Full screen",
        "system" if cfg!(windows) => "Windows voice",
        "system" => "System voice",
        "macos" => "macOS say",
        "piper" => "Piper",
        "kokoro" => "Kokoro",
        "en-gb" if key == "lang" => "English (UK)",
        "en-us" if key == "lang" => "English (US)",
        "command" => "Custom command",
        "inherit" => "Use global mode",
        "codex" if key == "agent_target" => "Codex",
        "claude" if key == "agent_target" => "Claude Code",
        "antigravity" if key == "agent_target" => "Antigravity",
        "final_only" => "Completions only",
        "commentary_and_final" => "Progress and completions",
        "off" => "Off",
        "bm_george" => "George",
        "bm_lewis" => "Lewis",
        "bm_george:70,bm_lewis:30" => "George + Lewis",
        "project" => "Project",
        "global" => "Global",
        other => other,
    }
    .to_string()
}

pub fn setup_defaults(current: &Value) -> Value {
    let mut form = json!({});
    for key in ["line_language", "tts", "speak_mode", "attention_enabled"] {
        form[key] = current[key].clone();
    }
    form["before"] = form.clone();
    form["agent_target"] = json!("codex");
    form["instruction_scope"] = json!("global");
    for key in [
        "start_runtime",
        "test_voice",
        "install_codex_hook",
        "install_claude_hook",
        "install_antigravity_hook",
    ] {
        form[key] = json!(false);
    }
    form
}

pub fn setup_request(form: &Value, missing: Option<&str>, accepted: bool) -> Result<Value, String> {
    if form["instruction_scope"] == "project"
        && form["project_path"].as_str().is_none_or(str::is_empty)
    {
        return Err("Choose the folder that contains your project.".into());
    }
    let mut request = form.clone();
    for model in ["piper", "kokoro"] {
        let install = missing == Some(model) && form["tts"] == model;
        if install && !accepted {
            return Err("Review and accept the voice license to download this model.".into());
        }
        request[format!("install_{model}")] = json!(install);
        request[format!("accept_{model}_license")] = json!(install && accepted);
    }
    Ok(request)
}

pub fn release_text(result: &Value) -> String {
    let Some(tag) = result["latest"].as_str() else {
        return "Check for updates".into();
    };
    if crate::updater::newer(tag) {
        format!("Version {tag} available")
    } else if tag == env!("CARGO_PKG_VERSION") {
        "Up to date".into()
    } else {
        "Ahead of the public release".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn external_changes_and_unsaved_nested_preferences_survive_refresh() {
        let mut form = Draft::default();
        form.refresh(&json!({"tts":"piper","maintenance":{"updates":true,"interval":24}}));
        form.values["maintenance"]["interval"] = json!(48);
        form.refresh(&json!({"tts":"system","maintenance":{"updates":false,"interval":12}}));
        assert_eq!(form.patch()["before"]["maintenance"]["interval"], 24);
        assert_eq!(form.patch()["before"]["maintenance"]["updates"], false);
        assert_eq!(
            form.values,
            json!({"tts":"system","maintenance":{"updates":false,"interval":48}})
        );
        form.revert();
        assert!(!form.dirty());
        assert_eq!(form.values["maintenance"]["interval"], 12);
    }
    #[test]
    fn queued_save_keeps_later_edits() {
        let mut draft = Draft::default();
        draft.refresh(&json!({"volume_percent":70, "speech_enabled":true}));
        draft.values["volume_percent"] = json!(30);
        let submitted = draft.patch();
        draft.values["volume_percent"] = json!(50);
        draft.saved(&submitted);
        draft.refresh(&json!({"volume_percent":30,"speech_enabled":false}));
        assert_eq!(
            draft.values,
            json!({"volume_percent":50,"speech_enabled":false})
        );
        assert!(draft.dirty());
        assert_eq!(draft.patch()["before"]["volume_percent"], 30);
    }

    #[test]
    fn setup_does_not_replay_hidden_preferences() {
        let form = setup_defaults(
            &json!({"tts":"system","volume_percent":70,"speech_enabled":true,
            "command_editor":"old command","maintenance":{"update_check_enabled":true}}),
        );
        let request = setup_request(&form, None, false).unwrap();
        for key in [
            "speech_enabled",
            "command_editor",
            "volume_percent",
            "maintenance",
        ] {
            assert_eq!(request.get(key), None, "{key}");
        }
    }
    #[test]
    fn setup_requires_choice_and_consent_for_one_model() {
        let mut form = setup_defaults(&json!({"tts":"piper"}));
        assert!(setup_request(&form, Some("piper"), false).is_err());
        let plan = setup_request(&form, Some("piper"), true).unwrap();
        assert_eq!(plan["install_piper"], true);
        for key in [
            "install_kokoro",
            "accept_kokoro_license",
            "install_codex_hook",
            "install_claude_hook",
            "start_runtime",
            "test_voice",
        ] {
            assert_eq!(plan[key], false);
        }
        form["instruction_scope"] = json!("project");
        assert!(setup_request(&form, None, false).is_err());
    }
    #[test]
    fn update_status_labels_public_version_separately_from_local_build() {
        assert_eq!(
            release_text(&json!({"latest":env!("CARGO_PKG_VERSION"),"available":false})),
            "Up to date"
        );
        assert_eq!(
            release_text(&json!({"latest":"99.0.0","available":true})),
            "Version 99.0.0 available"
        );
        assert_eq!(
            release_text(&json!({"latest":"1.0.0"})),
            "Ahead of the public release"
        );
        assert_eq!(release_text(&Value::Null), "Check for updates");
    }
}
