use super::{Desktop, Form, Intent, controls::*, state::value_label};
use crate::{
    runtime::{self, Action, backup},
    shell,
};
use gpui::{Context, Div, PathPromptOptions, prelude::*};
use serde_json::{Value, json};
use std::path::Path;

#[derive(Debug, Clone, Copy)]
pub(super) enum Choice {
    Import,
    Folder,
    Model(&'static str),
}
#[derive(Debug, Clone, Copy)]
pub(super) enum ProjectEdit {
    Mode,
    Volume,
    Remove,
}

pub(super) fn shorten(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    format!(
        "{}…{}",
        s.chars().take(max / 2).collect::<String>(),
        s.chars()
            .skip(s.chars().count() - max / 2)
            .collect::<String>()
    )
}

impl Desktop {
    pub(super) fn focus_settings(&self, cx: &Context<Self>) -> Div {
        self.block("Focus",vec![
            self.picker(cx,Form::Settings,"game_mode","Game mode"),
            hint("Only allowed attention alerts can play in game mode. Full screen turns it on automatically.").py_2(),
            self.picker(cx,Form::Settings,"repeat_window_seconds","Skip repeated lines"),
            setting("Stop speaking",if self.shortcut_busy{"Shortcut unavailable"}else if cfg!(target_os="macos"){"⌘ Option J"}else{"Ctrl + Alt + J"},self.button(cx,"stop-speech","Stop now",Intent::Silence)),
        ])
    }
    pub(super) fn desktop_settings(&self, cx: &Context<Self>) -> Div {
        self.block("Desktop",vec![
            self.picker(cx,Form::Settings,"desktop_theme","Appearance"),
            setting("Portable settings","Review imported changes before applying.",row().child(self.button(cx,"backup-in","Import",Intent::Import)).child(self.button(cx,"backup-out","Export",Intent::Export))),
            hint("Includes speech, appearance and maintenance. Devices, paths, engines, hooks and commands stay on this computer.").py_2(),
        ])
    }
    pub(super) fn output_settings(&self, cx: &Context<Self>) -> Div {
        let mut options = vec![json!({"id":"","name":"System default"})];
        options.extend(
            self.devices
                .as_array()
                .into_iter()
                .flatten()
                .filter(|v| v["id"].as_str().is_some_and(|s| !s.is_empty()))
                .cloned(),
        );
        let selected = &self.prefs.values["output_device"];
        let name = if selected.as_str().unwrap_or("").is_empty() {
            "System default"
        } else {
            options
                .iter()
                .find(|v| v["id"] == *selected)
                .and_then(|v| v["name"].as_str())
                .unwrap_or("Device unavailable")
        };
        let mut rows=vec![
            setting("Output device","",self.button(cx,"output_device",shorten(name,30),Intent::ShowOptions(Form::Settings,"output_device","Output device",options)).track_focus(&self.keyboard.picker_handle(Form::Settings,"output_device",cx))),
            hint("A local .onnx voice overrides the engine for that assistant. Keep its .onnx.json file alongside it.").py_2()
        ];
        let engine = value_label("tts", &self.prefs.values["tts"]);
        for (key, title) in [
            ("codex_piper_model", "Codex"),
            ("claude_piper_model", "Claude Code"),
        ] {
            let path = self.prefs.values[key].as_str().unwrap_or_default();
            let model = Path::new(path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&engine);
            rows.push(setting(
                title,
                shorten(model, 32),
                row()
                    .child(self.button(cx, key, "Choose…", Intent::Browse(Choice::Model(key))))
                    .when(!path.is_empty(), |r| {
                        r.child(self.button(
                            cx,
                            format!("clear-{key}"),
                            "Reset",
                            Intent::Select(Form::Settings, key, json!("")),
                        ))
                    }),
            ));
        }
        self.block("Output and assistant voices", rows)
    }
    pub(super) fn projects(&self, cx: &Context<Self>) -> Div {
        let mut rows = vec![setting(
            "Project rules",
            "Choose a folder, then click the mode and volume to cycle through options.",
            self.button(
                cx,
                "project-folder",
                "Add folder…",
                Intent::Browse(Choice::Folder),
            ),
        )];
        for (i, rule) in self.prefs.values["project_rules"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            let mode = if rule["mode"] == "inherit" {
                "Default mode".to_owned()
            } else {
                value_label("speak_mode", &rule["mode"])
            };
            let volume = rule["volume_percent"]
                .as_u64()
                .map(|v| format!("{v}%"))
                .unwrap_or("Default volume".into());
            let button = |key: &str, label: String, op| {
                self.button(cx, format!("rule-{key}-{i}"), label, Intent::Project(i, op))
            };
            rows.push(
                col()
                    .gap_2()
                    .py_3()
                    .child(hint(shorten(rule["path"].as_str().unwrap_or(""), 60)))
                    .child(
                        row()
                            .flex_wrap()
                            .child(button("mode", mode, ProjectEdit::Mode))
                            .child(button("volume", volume, ProjectEdit::Volume))
                            .child(button("remove", "Remove".into(), ProjectEdit::Remove)),
                    ),
            );
        }
        self.block("Projects", rows)
    }
    pub(super) fn edit_project(&mut self, index: usize, edit: ProjectEdit) {
        let Some(rules) = self.prefs.values["project_rules"].as_array_mut() else {
            return;
        };
        let Some(rule) = rules.get_mut(index) else {
            return;
        };
        match edit {
            ProjectEdit::Remove => {
                rules.remove(index);
            }
            ProjectEdit::Mode => {
                rule["mode"] = match rule["mode"].as_str() {
                    Some("inherit") => "final_only",
                    Some("final_only") => "commentary_and_final",
                    Some("commentary_and_final") => "off",
                    _ => "inherit",
                }
                .into()
            }
            ProjectEdit::Volume => match rule["volume_percent"].as_u64() {
                Some(100..) => {
                    rule.as_object_mut().unwrap().remove("volume_percent");
                }
                v => rule["volume_percent"] = json!((v.unwrap_or_default() / 25 + 1) * 25),
            },
        }
    }
    fn apply_selection(&mut self, kind: Choice, value: Value) -> Result<(), String> {
        let draft = &mut self.prefs.values;
        match kind {
            Choice::Import => {
                *draft = backup::stage(draft, &value);
                self.message(
                    "Settings loaded. Apply to save or Revert to discard.",
                    false,
                );
            }
            Choice::Model(key) => draft[key] = value,
            Choice::Folder => {
                let mut rules = draft["project_rules"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                rules.push(json!({"path":value,"mode":"inherit"}));
                let rules = Value::Array(rules);
                if !crate::desktop_settings::valid("project_rules", &rules) {
                    return Err("Choose a new folder. Up to 64 rules are supported.".into());
                }
                draft["project_rules"] = rules;
            }
        }
        Ok(())
    }
    pub(super) fn browse(&mut self, kind: Choice, cx: &mut Context<Self>) {
        let folder = matches!(kind, Choice::Folder);
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: !folder,
            directories: folder,
            multiple: false,
            prompt: Some(
                match kind {
                    Choice::Folder => "Choose folder",
                    Choice::Import => "Import settings",
                    Choice::Model(_) => "Choose Piper model",
                }
                .into(),
            ),
        });
        cx.spawn(async move |this, cx| {
            let result = match selection.await {
                Ok(Ok(Some(mut paths))) if !paths.is_empty() => {
                    let path = paths.remove(0);
                    cx.background_spawn(async move {
                        match kind {
                            Choice::Import => backup::import(&path),
                            Choice::Model(_)
                                if path.extension().is_none_or(|e| e != "onnx")
                                    || !path.is_file()
                                    || !path.with_extension("onnx.json").is_file() =>
                            {
                                Err("Select an .onnx voice with a matching .onnx.json file.".into())
                            }
                            Choice::Folder if !path.is_dir() => {
                                Err("Choose an existing folder.".into())
                            }
                            _ => Ok(json!(path)),
                        }
                    })
                    .await
                }
                Ok(Ok(_)) => return,
                _ => Err("Could not open the file picker.".into()),
            };
            let _ = this.update(cx, |view, cx| {
                if let Err(e) = result.and_then(|v| view.apply_selection(kind, v)) {
                    view.message(e, true)
                }
                cx.notify();
            });
        })
        .detach()
    }
    pub(super) fn export(&self, cx: &mut Context<Self>) {
        let settings = self.prefs.values.clone();
        let selection = cx.prompt_for_new_path(
            &std::env::home_dir().unwrap_or_default(),
            Some("Jarvis-Line-settings.json"),
        );
        cx.spawn(async move |this, cx| {
            let result = match selection.await {
                Ok(Ok(Some(path))) => {
                    cx.background_spawn(async move { backup::export(&path, &settings) })
                        .await
                }
                Ok(Ok(None)) => return,
                _ => Err("Could not open the file picker.".into()),
            };
            let _ = this.update(cx, |view, cx| {
                match result {
                    Ok(()) => view.message("Portable settings exported.", false),
                    Err(e) => view.message(e, true),
                }
                cx.notify();
            });
        })
        .detach()
    }
    pub(crate) fn interrupt(&mut self, minutes: Option<u32>, cx: &mut Context<Self>) {
        if !self.online || self.info["config_exists"] != true {
            self.message("Connect to a configured runtime first.", true);
            cx.notify();
            return;
        }
        let work = cx.background_spawn(async move { runtime::execute(Action::Interrupt(minutes)) });
        let owner = cx.entity();
        cx.spawn(async move |_, cx| {
            let result = work.await;
            owner.update(cx, |view, cx| {
                match result {
                    Ok(changes) => {
                        view.info["current"] = backup::stage(&view.info["current"], &changes);
                        view.prefs.refresh(&view.info["current"]);
                        view.message(
                            match minutes {
                                Some(0) => "Speech resumed.",
                                Some(_) => "Speech paused.",
                                None => "Speech stopped.",
                            },
                            false,
                        );
                        if view.quick {
                            shell::refresh_tray(cx);
                        } else {
                            shell::sync_panel(&view.info, cx);
                        }
                    }
                    Err(e) => view.message(e, true),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

pub(super) fn decision(item: &Value) -> Div {
    let origin = match item["source"].as_str() {
        Some("codex") => "Codex",
        Some("claude") => "Claude Code",
        Some("manual") => "Preview",
        _ => "Jarvis Line",
    };
    let phase = match item["phase"].as_str() {
        Some("final") => "Final answer",
        Some("commentary") => "Progress",
        Some("attention") => "Attention",
        _ => "Speech",
    };
    let reason = match item["reason"].as_str() {
        Some("allowed") => "Allowed by settings".to_owned(),
        Some("repeat") => "Repeated line".into(),
        Some("speak_mode") => "Excluded by speech mode".into(),
        Some("debounced") => "Replaced by a newer update".into(),
        Some("audio_device_unavailable") => "Selected device disconnected".into(),
        Some("invalid_output_device") => "Choose a different output device".into(),
        Some("external_player_output_unsupported") => {
            "External player controls its own output".into()
        }
        Some("assistant_disabled") => "Assistant switched off".into(),
        Some("subagent_disabled") => "Subagent updates switched off".into(),
        Some("attention_disabled") => "Attention alerts switched off".into(),
        Some("project_muted") => "Project volume is zero".into(),
        Some("game_mode") => "Game mode allows attention alerts only".into(),
        Some("snoozed") => "Speech temporarily paused".into(),
        Some("retired" | "runtime_stopped") => "Listening stopped".into(),
        Some("stopped") => "Stopped by user".into(),
        Some("quiet_hours" | "quiet_day") => "Quiet schedule".into(),
        Some(other) => other.replace('_', " "),
        _ => "No reason recorded".into(),
    };
    let mut details = vec![reason];
    if let Some(rule) = item["rule"].as_str() {
        details.push(format!("{rule} rule"))
    }
    if item["setting"].is_string() {
        details.push(value_label("speak_mode", &item["setting"]))
    }
    if item["subagent"] == true {
        details.push("Subagent".into())
    }
    if item["assistant_voice"] == true {
        details.push("Custom voice".into())
    }
    if item["backend"].is_string() {
        details.push(value_label("tts", &item["backend"]));
    }
    setting(
        format!("{origin} · {phase}"),
        details.join(" · "),
        hint(
            item["state"]
                .as_str()
                .unwrap_or("Unknown")
                .replace('_', " "),
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn project_edits_are_staged_and_can_be_cleared() {
        let mut view = Desktop::default();
        let path = json!(std::env::temp_dir());
        view.apply_selection(Choice::Folder, path.clone()).unwrap();
        assert!(view.apply_selection(Choice::Folder, path).is_err());
        for _ in 0..4 {
            view.edit_project(0, ProjectEdit::Mode);
        }
        for _ in 0..5 {
            view.edit_project(0, ProjectEdit::Volume);
        }
        assert_eq!(view.prefs.values["project_rules"][0]["mode"], "inherit");
        assert!(
            view.prefs.values["project_rules"][0]
                .get("volume_percent")
                .is_none()
        );
        view.edit_project(0, ProjectEdit::Remove);
        assert_eq!(view.prefs.values["project_rules"], json!([]));
    }
}
