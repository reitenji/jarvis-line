use super::{Desktop, Form, Intent, controls::*, state::value_label};
use crate::{
    runtime::{self, Action, backup},
    shell,
};
use gpui::{Context, Div, PathPromptOptions, div, prelude::*, px, rgb};
use serde_json::{Value, json};

#[derive(Debug, Clone, Copy)]
pub(super) enum Choice {
    Import,
    Folder,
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
            self.picker(cx,Form::Settings,"quiet_hours","Quiet hours"),
            self.picker(cx,Form::Settings,"game_mode","Game mode"),
            hint("Only allowed attention alerts can play in game mode. Full screen turns it on automatically.").py_2(),
            self.picker(cx,Form::Settings,"repeat_window_seconds","Skip repeated lines"),
            setting("Stop speaking",if self.shortcut_busy{"Shortcut unavailable"}else if cfg!(target_os="macos"){"⌘ Option J"}else{"Ctrl + Alt + J"},self.button(cx,"stop-speech","Stop now",Intent::Silence)),
        ])
    }
    pub(super) fn desktop_settings(&self, cx: &Context<Self>) -> Div {
        self.block("Backup",vec![
            setting("Portable settings","Review imported changes before applying.",row().child(self.button(cx,"backup-in","Import",Intent::Import)).child(self.button(cx,"backup-out","Export",Intent::Export))),
            hint("Includes speech defaults, appearance and maintenance. Assistant profiles, models, devices, paths, hooks and commands stay here.").py_2(),
        ])
    }
    pub(super) fn output_name(&self, selected: &Value) -> Option<&str> {
        if selected.as_str()?.is_empty() {
            self.devices
                .as_array()
                .and_then(|rows| rows.iter().find(|row| row["is_default"] == true))
                .and_then(|row| row["name"].as_str())
                .or(Some("System default"))
        } else {
            self.devices
                .as_array()?
                .iter()
                .find(|v| v["id"] == *selected)
                .and_then(|v| v["name"].as_str())
        }
    }

    pub(super) fn output_label(&self, selected: &Value) -> &str {
        self.output_name(selected)
            .unwrap_or(if self.devices.is_array() {
                "Device unavailable"
            } else {
                "Not checked"
            })
    }

    pub(super) fn output_options(&self) -> Vec<Value> {
        let label = match self.output_name(&json!("")) {
            Some(name) if name != "System default" => format!("System default · {name}"),
            _ => "System default".to_string(),
        };
        let mut options = vec![json!({"id":"","name":label})];
        options.extend(
            self.devices
                .as_array()
                .into_iter()
                .flatten()
                .filter(|v| v["id"].as_str().is_some_and(|s| !s.is_empty()))
                .cloned(),
        );
        options
    }

    pub(super) fn output_setting(&self, cx: &Context<Self>) -> Div {
        let options = self.output_options();
        let selected = &self.prefs.values["output_device"];
        let name = self.output_label(selected);
        setting(
            "Output device",
            if selected == "" && name != "System default" {
                "Follows system default"
            } else if self.output_name(selected).is_some() {
                ""
            } else if !self.devices.is_array() {
                "Refresh to check the selected output."
            } else {
                "Reconnect the device or select another output."
            },
            self.button(
                cx,
                "output_device",
                name,
                Intent::ShowOptions(Form::Settings, "output_device", "Output device", options),
            )
            .max_w(gpui::px(240.))
            .gap_2()
            .child(div().text_color(rgb(self.palette.muted)).child("▾"))
            .overflow_hidden()
            .aria_label(gpui::SharedString::from(format!("Output device, {name}")))
            .track_focus(&self.keyboard.picker_handle(
                Form::Settings,
                "output_device",
                cx,
            )),
        )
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
                "Assistant rules".to_owned()
            } else {
                value_label("speak_mode", &rule["mode"])
            };
            let volume = rule["volume_percent"]
                .as_u64()
                .map(|v| format!("{v}%"))
                .unwrap_or("Assistant volume".into());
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
                            // Only a new inspection can renew the tray's listener timestamp.
                            view.dispatch(Action::Inspect, cx);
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

// Diagnostics publish only 12-character, hashed session identifiers. Older
// records can be missing a hash: never show a raw session name or path.
fn activity_session(item: &Value) -> String {
    match item["source"].as_str() {
        Some("manual") => return "No chat".into(),
        Some("codex" | "claude" | "antigravity") => {}
        _ => return "Chat unknown".into(),
    }
    item["session_id"]
        .as_str()
        .filter(|id| {
            id.len() == 12
                && id
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
        .map(|id| format!("Chat {id}"))
        .unwrap_or_else(|| "Chat unknown".into())
}
fn activity_time(item: &Value, now: u64) -> String {
    let Some(time) = item["updated_ts_ms"]
        .as_u64()
        .filter(|t| *t > 0 && *t <= now)
    else {
        return "Time unknown".into();
    };
    match (now - time) / 1000 {
        n @ 0..60 => format!("{n}s ago"),
        n @ 60..3600 => format!("{}m ago", n / 60),
        n @ 3600..86_400 => format!("{}h ago", n / 3600),
        n => format!("{}d ago", n / 86_400),
    }
}
fn activity_outcome(item: &Value) -> &'static str {
    match item["state"].as_str() {
        Some("completed") => "Playback finished",
        Some("speaking") => "Playback started",
        Some("queued") => "Queued",
        Some("received") => "Received",
        Some("skipped") => "Skipped",
        Some("failed") => "Failed",
        Some("expired") => "Expired",
        Some("cancelled") => "Cancelled",
        _ => "Unknown",
    }
}

fn activity_reason(item: &Value) -> String {
    match item["reason"].as_str() {
        Some("allowed") => "Allowed by settings".to_owned(),
        Some("repeat") => "Repeated line".into(),
        Some("speak_mode") => "Excluded by speech mode".into(),
        Some("debounced") => "Duplicate update".into(),
        Some("queue_full") => "Queue full · higher priority updates kept".into(),
        Some("volume") => "Volume is zero".into(),
        Some("audio_device_unavailable") => "Selected device disconnected".into(),
        Some("invalid_output_device") => "Choose a different output device".into(),
        Some("external_player_output_unsupported") => {
            "External player controls its own output".into()
        }
        Some("assistant_disabled") => "Assistant switched off".into(),
        Some("subagent_disabled") => "Subagent updates switched off".into(),
        Some("model_unavailable") => "Voice files unavailable".into(),
        Some("local_time_unavailable") => "Could not check local time".into(),
        Some("auto_review" | "guardian_subagent") => "Automatic review excluded".into(),
        Some("attention_disabled") => "Attention alerts switched off".into(),
        Some("project_muted") => "Project volume is zero".into(),
        Some("project_rules_changed") => "Could not verify project rules".into(),
        Some("game_mode") => "Game mode allows attention alerts only".into(),
        Some("snoozed") => "Speech temporarily paused".into(),
        Some("retired" | "runtime_stopped") => "Listening stopped".into(),
        Some("stopped") => "Stopped by user".into(),
        Some("quiet_hours" | "quiet_day") => "Quiet schedule".into(),
        Some("expired") => "Update expired".into(),
        Some("cancelled") => "Playback cancelled".into(),
        Some("empty_line") => "No spoken summary".into(),
        Some("speech_disabled") => "Speech is off".into(),
        _ => "Reason unknown".into(),
    }
}

pub(super) fn decision(item: &Value, p: super::theme::Palette, compact: bool) -> Div {
    let origin = match item["source"].as_str() {
        Some("codex") => "Codex",
        Some("claude") => "Claude Code",
        Some("manual") => "Manual",
        Some("antigravity") => "Antigravity",
        _ => "Source unknown",
    };
    let phase = match item["phase"].as_str() {
        Some("final") => "Final answer",
        Some("commentary") => "Progress",
        Some("attention") => "Attention",
        _ => "Speech",
    };
    let regular = item["state"] == "completed" && item["reason"] == "allowed";
    let mut details = Vec::new();
    if !regular {
        details.push(activity_reason(item));
    }
    if let Some(rule @ ("global" | "assistant" | "project")) = item["rule"].as_str() {
        details.push(format!("{rule} rule"))
    }
    if !regular
        && matches!(
            item["setting"].as_str(),
            Some(
                "off" | "final_only" | "commentary_only" | "commentary_and_final" | "requests_only"
            )
        )
    {
        details.push(value_label("speak_mode", &item["setting"]))
    }
    if item["subagent"] == true {
        details.push("Subagent".into())
    }
    if item["assistant_voice"] == true {
        details.push("Custom voice".into())
    }
    if matches!(
        item["backend"].as_str(),
        Some("system" | "macos" | "kokoro" | "piper" | "command")
    ) {
        details.push(value_label("tts", &item["backend"]));
    }
    let (ink, bg) = match item["state"].as_str() {
        Some("completed") => (p.green, p.success),
        Some("failed" | "expired") => (p.red, p.sidebar),
        Some("queued" | "speaking") => (p.accent, p.selected),
        _ => (p.muted, p.surface),
    };
    let status = hint(activity_outcome(item))
        .opacity(1.)
        .flex_shrink_0()
        .text_color(rgb(ink))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .bg(rgb(bg))
        .px_2()
        .py(px(2.))
        .rounded(px(6.));
    let stamp = activity_time(item, runtime::millis());
    let mut session = activity_session(item);
    if regular && !details.is_empty() {
        session.push_str(" · ");
        session.push_str(&details.join(" · "));
        details.clear();
    }
    let chat = hint(session)
        .text_color(rgb(p.muted))
        .opacity(1.)
        .font_family(if cfg!(windows) { "Consolas" } else { "Menlo" });
    let time = hint(stamp).text_color(rgb(p.muted)).opacity(1.);
    row()
        .items_stretch()
        .gap(px(if compact { 8. } else { 14. }))
        .child(
            col()
                .flex_shrink_0()
                .w(px(if compact { 55. } else { 76. }))
                .pt_3()
                .child(time),
        )
        .child(
            col()
                .items_center()
                .gap_1()
                .pt(px(18.))
                .child(div().size(px(9.)).rounded_full().bg(rgb(ink)))
                .child(div().w(px(1.)).flex_1().bg(rgb(p.outline))),
        )
        .child(
            col()
                .flex_1()
                .min_w_0()
                .gap(px(3.))
                .py_3()
                .child(
                    row()
                        .items_start()
                        .child(
                            col()
                                .flex_1()
                                .min_w_0()
                                .gap(px(3.))
                                .child(heading(format!("{origin} · {phase}")))
                                .child(chat),
                        )
                        .child(status),
                )
                .when(!details.is_empty(), |c| c.child(hint(details.join(" · ")))),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn activity_labels_distinguish_chats_without_exposing_raw_session_ids() {
        let a = json!({"source":"codex","session_id":"ab123456cdef","updated_ts_ms":1000,"state":"completed"});
        let b = json!({"source":"codex","session_id":"bb123456cdef","updated_ts_ms":2000,"state":"skipped"});
        assert_ne!(activity_session(&a), activity_session(&b));
        assert_eq!(
            activity_session(&json!({"source":"codex","session_id":"/private/session.jsonl"})),
            "Chat unknown"
        );
        assert_eq!(activity_session(&json!({"source":"manual"})), "No chat");
        assert_eq!(activity_time(&a, 3000), "2s ago");
        assert_eq!(activity_time(&b, 1000), "Time unknown");
        assert_eq!(activity_outcome(&a), "Playback finished");
        assert_eq!(
            activity_outcome(&json!({"state":"speaking"})),
            "Playback started"
        );
        assert_eq!(
            activity_session(&json!({"source":"other","session_id":"ab123456cdef"})),
            "Chat unknown"
        );
        assert_eq!(activity_outcome(&b), "Skipped");
    }
    #[test]
    fn activity_distinguishes_unverified_project_rules_from_a_muted_project() {
        let mut item = json!({
            "source": "codex", "state": "skipped", "reason": "project_rules_changed",
            "session_id": "/private/fixture/chat.jsonl"
        });
        // Missing project context and a rule change share the same reason.
        for cwd in [Value::Null, json!("/private/fixture")] {
            item["cwd"] = cwd;
            assert_eq!(activity_outcome(&item), "Skipped");
            assert_eq!(activity_session(&item), "Chat unknown");
            assert_eq!(activity_reason(&item), "Could not verify project rules");
        }
        item["reason"] = "project_muted".into();
        assert_eq!(activity_reason(&item), "Project volume is zero");
    }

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
