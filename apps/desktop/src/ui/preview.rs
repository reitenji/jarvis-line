//! Manual previews use the existing playback policy. No draft edits or listener changes.
mod editor;
use super::{
    Desktop, Intent, Overlay,
    controls::*,
    icons,
    state::{Page, value_label},
};
use crate::{
    runtime::{self, Action},
    speech_profiles::{self, PREVIEW_CHANGED, SAMPLE_LIMIT},
};
use editor::Editor;
use gpui::{Context, Div, FocusHandle, KeyDownEvent, Window, prelude::*, px, rgb};
use serde_json::{Value, json};

const LOADING: &str = "Checking saved settings… You can edit the sample while you wait.";
const MISSING_MODEL: &str = "This model is unavailable. Check the files in Voice Library.";
const CHANGED_OUTPUT: &str = "Output changed. Reopen Test voice to review the new device.";

#[cfg(all(test, feature = "visual-tests"))]
impl Sample {
    pub(super) fn reviewed_source(&self) -> Option<&str> {
        self.request["assistant"].as_str()
    }
}

pub(super) struct Sample {
    request: Value,
    submitted: bool,
    title: String,
    label: String,
    output_device: Value,
    volume: Option<u64>,
    original: &'static str,
    pub(super) editor: Editor,
    reset: FocusHandle,
    play: FocusHandle,
}

impl Desktop {
    pub(crate) fn review_default(&mut self, cx: &mut Context<Self>) {
        self.review_sample(json!({"op":"preview_saved"}), cx);
    }

    fn default_review(&self) -> Value {
        let cfg = &self.info["current"];
        json!({"voice":cfg["preview_voice"],"tts":cfg["tts"],
            "language":cfg["line_language"],"volume_percent":cfg["volume_percent"]})
    }

    fn saved_test_voice(&self, id: &str) -> &Value {
        let cfg = &self.info["current"];
        let saved = &speech_profiles::selected(cfg, id)["voice"];
        let initial = &self.profile_voices["initial"][id];
        if saved.is_object() { saved } else { initial }
    }

    pub(super) fn saved_test_label(&self, id: &str) -> &'static str {
        self.voice_test_label(self.saved_test_voice(id))
    }

    pub(super) fn voice_test_label(&self, voice: &Value) -> &'static str {
        if self.model_row(voice).is_some_and(|m| m["ready"] == false) {
            "View sample"
        } else {
            self.test_label()
        }
    }

    fn assistant_review(&self, id: &str) -> (&Value, Value) {
        let cfg = &self.info["current"];
        let voice = self.saved_test_voice(id);
        let level = cfg[format!("integration_{id}_volume_percent")]
            .as_u64()
            .or_else(|| cfg["volume_percent"].as_u64());
        let identity = speech_profiles::reviewed_assistant(
            if voice.is_object() { voice } else { cfg },
            speech_profiles::language(cfg, id),
            level,
            speech_profiles::assistant_boost(cfg, id),
        );
        (voice, identity)
    }

    pub(super) fn review_sample(&mut self, mut request: Value, cx: &mut Context<Self>) {
        if !self.online || self.overlay.is_some() || (self.busy() && !self.overview_read()) {
            return;
        }
        let cfg = &self.info["current"];
        let default_lang = cfg["line_language"].as_str().unwrap_or("English");
        let mut volume = cfg["volume_percent"].as_u64();
        let mut title = "Manual voice".to_owned();
        let (voice, language) = if request["op"] == "preview" {
            let Some(model) = self.library.data["items"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|m| m["id"] == request["id"] && m["ready"] == true)
            else {
                return self.message("Refresh the library and choose an available voice.", true);
            };
            let profile = request.get("profile").unwrap_or(&model["profile"]);
            let lang = profile["lang"]
                .as_str()
                .and_then(|s| speech_profiles::model_language(s).ok())
                .or_else(|| model["language"].as_str())
                .unwrap_or(default_lang);
            let mut label = super::library::label(model);
            if let Some(name) = profile["voice"].as_str() {
                label.push_str(&format!(" · {name}"));
            }
            title = "Library voice".into();
            (label, lang)
        } else if request["op"] == "preview_voice" {
            title = "Selected voice".into();
            if request["volume_percent"].is_number() {
                volume = request["volume_percent"].as_u64();
            }
            (
                self.voice_label(&request["voice"]),
                request["language"].as_str().unwrap_or(default_lang),
            )
        } else if let Some(id) = request["assistant"].as_str() {
            let (voice, reviewed) = self.assistant_review(id);
            volume = reviewed["volume_percent"].as_u64();
            title = match id {
                "claude" => "Claude Code",
                "antigravity" => "Antigravity",
                _ => "Codex",
            }
            .into();
            let label = if voice.is_object() {
                self.voice_label(voice)
            } else {
                value_label("tts", &cfg["tts"])
            };
            let language = speech_profiles::language(cfg, id);
            request["reviewed_assistant"] = reviewed;
            (label, language)
        } else {
            request["reviewed_default"] = self.default_review();
            (value_label("tts", &cfg["tts"]), default_lang)
        };
        let boost = request
            .get("voice_boost")
            .unwrap_or(&request["reviewed_assistant"]["voice_boost"]);
        if matches!(boost.as_str(), Some("normal" | "strong")) {
            title.push_str(&format!(
                " · Voice Boost: {}",
                value_label("voice_boost", boost)
            ));
        }
        let original = speech_profiles::sample(language);
        let label = if voice.split(" · ").any(|part| part == language) {
            voice
        } else {
            format!("{voice} · {language}")
        };
        self.overlay = Some(Overlay::Sample(Box::new(Sample {
            request,
            submitted: false,
            title,
            label,
            output_device: cfg["output_device"].clone(),
            volume,
            original,
            editor: Editor::new(original, cx),
            reset: cx.focus_handle().tab_stop(true),
            play: cx.focus_handle().tab_stop(true),
        })));
        cx.notify();
    }

    pub(super) fn sample(&self) -> Option<&Sample> {
        match &self.overlay {
            Some(Overlay::Sample(p)) => Some(p),
            _ => None,
        }
    }

    pub(super) fn manual_label(&self) -> &'static str {
        match (self.preview_gate().is_some(), self.quick) {
            (true, true) => "View sample",
            (true, false) => "View manual sample",
            (false, true) => "Test manual…",
            (false, false) => "Test manual voice…",
        }
    }

    pub(super) fn test_label(&self) -> &'static str {
        if self.preview_gate().is_some() {
            "View sample"
        } else {
            "Test voice…"
        }
    }

    pub(super) fn manual_sample_open(&self) -> bool {
        self.sample()
            .is_some_and(|p| p.request.get("reviewed_default").is_some())
    }

    pub(super) fn chime_gate(&self) -> Option<&'static str> {
        self.preview_gate().or_else(|| {
            (self.info["current"]["chime_volume_percent"] == 0)
                .then_some("Raise Chime volume in Settings → Sound to preview.")
        })
    }
    pub(super) fn preview_gate(&self) -> Option<&'static str> {
        let saved = &self.info["current"];
        if !self.online {
            return Some("Reconnect the runtime to test a voice.");
        }
        if self.sample().is_some() && self.busy() {
            return Some(LOADING);
        }
        if !self.snapshot_fresh(runtime::millis()) || saved["speech_enabled"].is_null() {
            return Some("Refresh saved settings before testing.");
        }
        if ["speech_enabled", "speak_mode", "output_device"]
            .iter()
            .any(|&k| self.prefs.values[k] != saved[k])
        {
            return Some("Apply or revert your playback changes before testing.");
        }
        if saved["speech_enabled"] == false {
            return Some(super::notice::SPEECH_OFF);
        }
        if self
            .sample()
            .is_some_and(|p| p.output_device != saved["output_device"])
        {
            return Some(CHANGED_OUTPUT);
        }
        if self.output_unchecked() {
            return Some("Output not checked. Refresh devices in Settings before testing.");
        }
        if self.output_name(&saved["output_device"]).is_none() {
            return Some("Reconnect the saved output or choose another device in Settings.");
        }
        if saved["snooze_until_ms"]
            .as_u64()
            .is_some_and(|ms| ms > runtime::millis())
        {
            return Some("Speech is paused. Resume before testing.");
        }
        if matches!(
            saved["speak_mode"].as_str(),
            Some("off" | "requests_only" | "commentary_only")
        ) {
            return Some("Choose a default mode with final summaries in Settings, then apply it.");
        }
        if saved["game_mode"] == "on" {
            return Some("Game mode is on. Change it in Settings before testing.");
        }
        if let Some(p) = self.sample() {
            if p.submitted && self.error {
                match self.notice.as_str() {
                    PREVIEW_CHANGED => return Some(PREVIEW_CHANGED),
                    CHANGED_OUTPUT => return Some(CHANGED_OUTPUT),
                    _ => {}
                }
            }
            let voice = match p.request["assistant"].as_str() {
                Some(id) => {
                    let (voice, reviewed) = self.assistant_review(id);
                    if p.request["reviewed_assistant"] != reviewed {
                        return Some(PREVIEW_CHANGED);
                    }
                    voice
                }
                None if p.request["op"] == "preview_saved"
                    && p.request["reviewed_default"] != self.default_review() =>
                {
                    return Some(PREVIEW_CHANGED);
                }
                None => &p.request["voice"],
            };
            if self.model_row(voice).is_some_and(|m| m["ready"] == false) {
                return Some(MISSING_MODEL);
            }
            if p.request["op"] == "preview_saved"
                && ["tts", "line_language", "volume_percent"]
                    .iter()
                    .any(|&k| self.prefs.values[k] != saved[k])
            {
                return Some("Apply or revert your default voice changes before testing.");
            }
            if p.volume == Some(0) {
                return Some("The voice volume is zero. Raise it before testing.");
            }
        }
        None
    }

    pub(super) fn play_sample(&mut self, cx: &mut Context<Self>) {
        if self.preview_gate().is_some() {
            return;
        }
        let keep_open = self.manual_sample_open();
        let Some(Overlay::Sample(sample)) = &mut self.overlay else {
            return;
        };
        if !sample.editor.ready() {
            return;
        }
        // Freeze the reviewed text for this play. Later edits belong to the next one.
        let mut request = sample.request.clone();
        request["reviewed_output"] = sample.output_device.clone();
        request["sample_text"] = sample.editor.text.clone().into();
        if keep_open {
            sample.submitted = true;
        } else {
            self.overlay = None;
        }
        self.dispatch(Action::PreviewVoice(request), cx);
    }

    pub(super) fn reset_sample(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Overlay::Sample(p)) = &mut self.overlay {
            p.editor.reset(p.original, window, cx);
        }
    }

    pub(super) fn sample_key(
        &mut self,
        event: &KeyDownEvent,
        primary: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let gate = self.preview_gate();
        let Some(Overlay::Sample(sample)) = &mut self.overlay else {
            return false;
        };
        let m = event.keystroke.modifiers;
        if event.keystroke.key == "tab" && !m.alt && !m.platform && !m.control {
            let mut stops = vec![
                self.keyboard.dialog().unwrap(),
                sample.editor.focus.clone(),
                sample.reset.clone(),
            ];
            if gate.is_none() && sample.editor.ready() {
                stops.push(sample.play.clone());
            } else if gate.is_some()
                && !matches!(gate, Some(CHANGED_OUTPUT | PREVIEW_CHANGED | LOADING))
                && self.page != Page::Sound
                && !self.library.profile.dirty()
            {
                stops.push(self.keyboard.other_dialog_button.clone().unwrap());
            }
            let at = stops.iter().position(|c| c.is_focused(window)).unwrap_or(0);
            let next = (at + if m.shift { stops.len() - 1 } else { 1 }) % stops.len();
            window.focus(&stops[next], cx);
            true
        } else {
            sample.editor.key(event, primary, window, cx)
        }
    }

    pub(super) fn preview_panel(&self, p: &Sample, cx: &Context<Self>) -> Div {
        let gate = self.preview_gate();
        let playing = p.submitted
            && matches!(
                self.queued.as_ref().or(self.pending.as_ref()),
                Some(Action::PreviewVoice(_))
            );
        let note = p.editor.warning().or(gate).or_else(|| {
            (p.submitted && self.error).then_some(if self.private_notice {
                "Preview failed. Close the preview to see error details."
            } else {
                self.notice.as_str()
            })
        });
        let output = self.output_label(&p.output_device);
        let volume = p.volume.map(|n| format!(" · {n}%")).unwrap_or_default();
        let actions = row()
            .pt_3()
            .border_t_1()
            .border_color(rgb(self.palette.line))
            .flex_wrap()
            .justify_end()
            .child(
                self.button(cx, "reset-sample", "Reset text", Intent::ResetSample)
                    .border_0()
                    .bg(gpui::transparent_black())
                    .text_color(rgb(self.palette.accent))
                    .track_focus(&p.reset),
            )
            .when(
                gate.is_some()
                    && !matches!(gate, Some(CHANGED_OUTPUT | PREVIEW_CHANGED | LOADING))
                    && self.page != Page::Sound
                    && !self.library.profile.dirty(),
                |r| {
                    r.child(
                        self.button(
                            cx,
                            "sample-settings",
                            if gate == Some(MISSING_MODEL) {
                                "Voice Library"
                            } else {
                                "Settings"
                            },
                            Intent::Navigate(if gate == Some(MISSING_MODEL) {
                                Page::Library
                            } else {
                                Page::Sound
                            }),
                        )
                        .when_some(self.keyboard.other_dialog_button.clone(), |el, h| {
                            el.track_focus(&h)
                        }),
                    )
                },
            )
            .when(gate.is_none() && p.editor.ready(), |r| {
                r.child(
                    self.primary(cx, "play-sample", "Play sample", Intent::PlaySample)
                        .flex_row_reverse()
                        .gap_1()
                        .child(icons::quick(icons::Quick::Play, 0xffffff))
                        .debug_selector(|| "play-sample".into())
                        .track_focus(&p.play),
                )
            });
        col()
            .gap_3()
            .child(
                row()
                    .pb_3()
                    .border_b_1()
                    .border_color(rgb(self.palette.line))
                    .child(icons::navigation(Page::Speech, self.palette.accent))
                    .child(
                        heading(format!(
                            "{} · {}",
                            if p.submitted {
                                "Test voice"
                            } else {
                                self.test_label().trim_end_matches('…')
                            },
                            p.title
                        ))
                        .text_size(px(18.))
                        .flex_1()
                        .min_w_0(),
                    )
                    .child(
                        self.button(cx, "cancel", "×", Intent::Cancel)
                            .aria_label("Close preview")
                            .rounded_full()
                            .border_0()
                            .px_0()
                            .size(px(30.))
                            .text_size(px(19.))
                            .when_some(self.keyboard.dialog(), |el, h| el.track_focus(&h)),
                    ),
            )
            .child(
                col().gap_1().child(heading(p.label.clone())).child(
                    row()
                        .gap_1()
                        .child(icons::quick(icons::Quick::Output, self.palette.muted))
                        .child(
                            hint(format!("{output}{volume}"))
                                .opacity(1.)
                                .text_color(rgb(self.palette.muted))
                                .flex_1()
                                .min_w_0(),
                        ),
                ),
            )
            .child(
                row()
                    .justify_between()
                    .child(heading("Sample text"))
                    .child(hint(format!(
                        "{} / {SAMPLE_LIMIT}",
                        p.editor.text.chars().count()
                    ))),
            )
            .child(p.editor.render(self.palette, cx))
            .child(if playing {
                hint("Playing sample… You can edit the text for the next play.")
            } else if let Some(problem) = note {
                hint(problem)
                    .opacity(1.)
                    .text_color(rgb(self.palette.amber))
            } else if p.submitted {
                hint("Preview finished. Edit the text or play it again.")
            } else {
                hint("Plays once. Text stays here and listening stays unchanged.")
            })
            .child(actions)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preview() -> Desktop {
        let mut view = Desktop {
            online: true,
            inspected_ms: Some(runtime::millis()),
            info: json!({
                "status":{"watcher":{"ok":true}},
                "current":{"speech_enabled":true,"speak_mode":"final_only","tts":"system",
                    "line_language":"English","volume_percent":60,"output_device":"a"}
            }),
            ..Desktop::default()
        };
        view.prefs.refresh(&view.info["current"]);
        view
    }

    #[test]
    fn named_output_needs_a_checked_inventory_but_default_does_not() {
        let mut view = preview();
        assert_eq!(view.test_label(), "View sample");
        assert!(view.preview_gate().unwrap().contains("Refresh"));
        view.devices = json!([]);
        assert!(view.preview_gate().unwrap().contains("Reconnect"));
        view.devices = json!([{"id":"a","name":"Speakers"}]);
        assert_eq!(view.preview_gate(), None);
        view.devices = Value::Null;
        view.info["current"]["output_device"] = "".into();
        view.prefs.refresh(&view.info["current"]);
        assert_eq!(view.preview_gate(), None);
    }

    #[cfg(feature = "visual-tests")]
    #[test]
    fn manual_preview_keeps_edits_and_requires_an_explicit_replay() {
        let mut cx = gpui::TestAppContext::single();
        let win = cx.add_window(|_, _| preview());
        win.update(&mut cx, |v, w, cx| {
            v.devices = json!([{"id":"a","name":"Speakers"}]);
            v.page = Page::Settings;
            v.handle(Intent::TestDefault, w, cx);
            let Some(Overlay::Sample(p)) = &mut v.overlay else {
                panic!()
            };
            p.editor.reset("Birinci örnek.", w, cx);
            v.pending = Some(Action::Inspect); // Hold requests locally, without audio.
            v.handle(Intent::PlaySample, w, cx);
            assert_eq!(
                v.sample().expect("keep the preview open").editor.text,
                "Birinci örnek."
            );
            let Some(Overlay::Sample(p)) = &mut v.overlay else {
                panic!()
            };
            p.editor.reset("İkinci örnek.", w, cx);
            v.handle(Intent::PlaySample, w, cx);
            let Some(Action::PreviewVoice(first)) = v.queued.take() else {
                panic!()
            };
            assert_eq!(first["sample_text"], "Birinci örnek.");
            v.received(Action::PreviewVoice(first), Value::Null, cx);
            assert_eq!(v.sample().unwrap().editor.text, "İkinci örnek.");
            assert!(v.queued.is_none() && !v.current_dirty());
            for _ in 0..2 {
                v.handle(Intent::PlaySample, w, cx);
                let Some(Action::PreviewVoice(req)) = v.queued.take() else {
                    panic!()
                };
                assert_eq!(req["sample_text"], "İkinci örnek.");
                assert_eq!(req["reviewed_output"], "a");
                v.received(Action::PreviewVoice(req), Value::Null, cx);
                assert!(v.queued.is_none());
            }
            v.info["current"]["speech_enabled"] = false.into();
            v.prefs.refresh(&v.info["current"]);
            v.handle(Intent::PlaySample, w, cx);
            assert!(v.queued.is_none());
            assert_eq!(v.sample().unwrap().editor.text, "İkinci örnek.");
            v.handle(Intent::Cancel, w, cx);
            assert!(v.sample().is_none() && !v.current_dirty());
        })
        .unwrap();
    }

    #[cfg(feature = "visual-tests")]
    #[test]
    fn manual_preview_checks_the_latest_saved_audio_without_an_assistant() {
        let mut cx = gpui::TestAppContext::single();
        let win = cx.add_window(|_, _| preview());
        win.update(&mut cx, |v, w, cx| {
            v.devices = json!([{"id":"a","name":"Speakers"}]);
            let raw = json!({
                "tts":"system","system_voice":"Ava","command":"private command",
                "speech_profiles":[{
                    "agent":"claude","language":"English","instructions":"private notes"
                }]
            });
            crate::desktop_settings::populate(&mut v.info["current"], &raw);
            let before = v.info["current"].clone();
            v.prefs.refresh(&before);
            v.handle(Intent::TestDefault, w, cx);
            v.pending = Some(Action::Inspect);
            for (key, replacement) in [
                ("volume_percent", json!(90)),
                ("line_language", json!("Turkish")),
                ("system_voice", json!("Yelda")),
            ] {
                let mut changed = before.clone();
                if key == "system_voice" {
                    let mut other = raw.clone();
                    other[key] = replacement;
                    crate::desktop_settings::populate(&mut changed, &other);
                } else {
                    changed[key] = replacement;
                }
                v.prefs.refresh(&changed);
                v.info["current"] = changed;
                v.handle(Intent::PlaySample, w, cx);
                assert!(v.queued.is_none(), "{key}");
                assert_eq!(v.preview_gate(), Some(PREVIEW_CHANGED));
            }
            v.info["current"] = before;
            v.info["current"]["integration_codex_volume_percent"] = 42.into();
            v.prefs.refresh(&v.info["current"]);
            v.handle(Intent::PlaySample, w, cx);
            let Some(Action::PreviewVoice(req)) = v.queued.take() else {
                panic!()
            };
            assert!(req.get("assistant").is_none());
            assert_eq!(req["reviewed_default"]["volume_percent"], 60);
            assert!(!req.to_string().contains("private"));
        })
        .unwrap();
    }

    #[cfg(feature = "visual-tests")]
    #[test]
    fn player_change_requires_refresh_and_new_consent_for_both_saved_previews() {
        let mut cx = gpui::TestAppContext::single();
        for (page, test, id, refresh) in [
            (
                Page::Advanced,
                Intent::TestDefault,
                "/reviewed_default/voice",
                Action::Devices,
            ),
            (
                Page::Speech,
                Intent::TestAssistant(runtime::Assistant::Codex),
                "/reviewed_assistant/voice/id",
                Action::ProfileVoices,
            ),
        ] {
            let win = cx.add_window(|_, _| preview());
            win.update(&mut cx, |v, w, cx| {
                v.page = page;
                v.pending = Some(Action::Inspect); // Capture requests without launching the CLI.
                let snapshot = |player: &str| {
                    let mut info = v.info.clone();
                    let cfg = json!({"tts":"command","command_mode":"file",
                        "command":"fixture-producer","player":player});
                    info["current"]["tts"] = "command".into();
                    info["current"]["command_editor"] = cfg["command"].clone();
                    crate::desktop_settings::populate(&mut info["current"], &cfg);
                    info
                };
                let a = snapshot("fixture-player-a");
                let b = snapshot("fixture-player-b");
                let key = "/current/preview_voice";
                assert_ne!(a.pointer(key), b.pointer(key));
                v.received(Action::Inspect, a.clone(), cx);
                v.handle(test.clone(), w, cx);
                v.handle(Intent::PlaySample, w, cx);
                let Some(Action::PreviewVoice(old)) = v.queued.take() else {
                    panic!()
                };
                assert_eq!(old.pointer(id), a.pointer(key));
                assert_ne!(old.pointer(id), b.pointer(key));
                // Native rejects this stale identity before the next periodic inspection.
                v.message(PREVIEW_CHANGED.to_owned(), true);
                assert!(v.error && v.queued.is_none());
                if page == Page::Advanced {
                    assert!(v.manual_sample_open());
                    assert_eq!(v.preview_gate(), Some(PREVIEW_CHANGED));
                    v.handle(Intent::PlaySample, w, cx);
                    assert!(v.queued.is_none());
                } else {
                    assert!(v.sample().is_none());
                }
                assert!(
                    v.notice.split_once("Refresh").is_some_and(|(why, next)| why
                        .contains("player")
                        && next.contains("Test voice")),
                    "{}",
                    v.notice
                );
                assert_eq!(v.error_copy, v.notice);
                assert!(!v.notice.contains("fixture-"));
                v.handle(Intent::Cancel, w, cx);

                v.handle(test.clone(), w, cx);
                assert_eq!(v.sample().unwrap().request.pointer(id), a.pointer(key));
                v.handle(Intent::Cancel, w, cx);
                assert!(v.queued.is_none());
                v.handle(Intent::Run(v.refresh_action()), w, cx);
                assert_eq!(v.queued.take(), Some(refresh.clone()));
                v.received(refresh.clone(), json!({"devices":[],"initial":{}}), cx);
                v.received(Action::Inspect, b.clone(), cx);
                v.handle(test.clone(), w, cx);
                assert_eq!(v.sample().unwrap().request.pointer(id), b.pointer(key));
                v.handle(Intent::Cancel, w, cx);
                assert!(v.queued.is_none() && v.sample().is_none());
                v.handle(test.clone(), w, cx);
                assert!(v.queued.is_none());
                v.handle(Intent::PlaySample, w, cx);
                let Some(Action::PreviewVoice(new)) = v.queued.take() else {
                    panic!()
                };
                assert_eq!(new.pointer(id), b.pointer(key));
                assert!(!new.to_string().contains("fixture-"));
                v.handle(Intent::Cancel, w, cx);
                v.handle(Intent::PlaySample, w, cx);
                assert!(v.queued.is_none());
            })
            .unwrap();
        }
    }

    #[cfg(feature = "visual-tests")]
    #[test]
    fn inherited_preview_uses_only_the_displayed_voice_and_level() {
        let mut cx = gpui::TestAppContext::single();
        let win = cx.add_window(|_, _| preview());
        win.update(&mut cx, |v, w, cx| {
            v.devices = json!([{"id":"a","name":"Speakers"}]);
            v.info["current"]["command_editor"] = "private executable".into();
            v.info["current"]["speech_profiles"] = json!([{
                "agent":"codex","language":"English","instructions":"private directions"
            }]);
            for voice in [
                json!({"tts":"piper","piper_model_path":"/fixture/a.onnx",
                    "piper_length_scale":1.25,"piper_managed":true}),
                json!({"tts":"kokoro","model_path":"/fixture/b.onnx","voices_path":"/fixture/b.bin",
                    "lang":"en-gb","voice":"bm_george","speed":1.08}),
                json!({"tts":"system","system_voice":null}),
                json!({"tts":"command"}),
            ] {
                v.info["current"]["tts"] = voice["tts"].clone();
                v.profile_voices["initial"]["codex"] = if voice["tts"] == "command" {
                    Value::Null
                } else {
                    voice.clone()
                };
                v.prefs.refresh(&v.info["current"]);
                v.pending = Some(Action::Inspect);
                v.handle(Intent::TestAssistant(runtime::Assistant::Codex), w, cx);
                v.handle(Intent::PlaySample, w, cx);
                let Some(Action::PreviewVoice(req)) = v.queued.take() else {
                    panic!()
                };
                let reviewed = &req["reviewed_assistant"];
                assert_eq!(reviewed["voice"]["tts"], voice["tts"]);
                assert_eq!(reviewed["volume_percent"], 60);
                assert!(!req.to_string().contains("private"));
                if voice["tts"] == "kokoro" {
                    assert_eq!(reviewed["voice"]["bank"], voice["voices_path"]);
                }
                if voice["tts"] == "piper" {
                    assert_eq!(reviewed["voice"]["model"], voice["piper_model_path"]);
                }
            }
        })
        .unwrap();
    }

    #[cfg(feature = "visual-tests")]
    #[test]
    fn saved_assistant_preview_binds_only_reviewed_audio() {
        let mut cx = gpui::TestAppContext::single();
        let win = cx.add_window(|_, _| preview());
        win.update(&mut cx, |v, w, cx| {
            v.devices = json!([{"id":"a","name":"Speakers"}]);
            let current = &mut v.info["current"];
            current["integration_codex_volume_percent"] = 20.into();
            current["integration_codex_voice_boost"] = "off".into();
            current["speech_profiles"] = json!([
                {"agent":"codex","pinned":true,"language":"Turkish","instructions":"private notes",
                 "voice":{"tts":"system","system_voice":"Yelda"}},
                {"agent":"claude","language":"English"}
            ]);
            let before = current.clone();
            v.prefs.refresh(&before);
            v.handle(Intent::TestAssistant(runtime::Assistant::Codex), w, cx);
            v.pending = Some(Action::Inspect);
            for (path, replacement) in [
                ("/speech_profiles/0/voice/system_voice", json!("Ava")),
                ("/speech_profiles/0/language", json!("English")),
                ("/integration_codex_volume_percent", json!(90)),
                ("/integration_codex_voice_boost", json!("strong")),
            ] {
                let mut changed = before.clone();
                *changed.pointer_mut(path).unwrap() = replacement;
                v.prefs.refresh(&changed);
                v.info["current"] = changed;
                v.handle(Intent::PlaySample, w, cx);
                assert!(v.queued.is_none(), "{path}");
                assert_eq!(v.preview_gate(), Some(PREVIEW_CHANGED));
                assert_eq!(
                    v.sample().unwrap().editor.text,
                    speech_profiles::sample("Turkish")
                );
            }
            v.info["current"] = before;
            v.info["current"]["speech_profiles"][1]["language"] = "French".into();
            v.prefs.refresh(&v.info["current"]);
            v.handle(Intent::PlaySample, w, cx);
            let Some(Action::PreviewVoice(request)) = v.queued.take() else {
                panic!()
            };
            assert_eq!(request["sample_text"], speech_profiles::sample("Turkish"));
            assert_eq!(
                request["reviewed_assistant"],
                json!({
                    "voice":{"tts":"system","system_voice":"Yelda"},
                    "language":"Turkish","volume_percent":20
                })
            );
            assert!(!request.to_string().contains("private notes"));
        })
        .unwrap();
    }

    #[cfg(feature = "visual-tests")]
    #[test]
    fn a_new_saved_output_cannot_play_the_reviewed_sample_even_with_the_same_label() {
        let mut cx = gpui::TestAppContext::single();
        let win = cx.add_window(|_, _| preview());
        win.update(&mut cx, |v, w, cx| {
            v.devices = json!([{"id":"a","name":"Speakers"},{"id":"b","name":"Speakers"}]);
            v.handle(Intent::TestDefault, w, cx);
            let Some(Overlay::Sample(sample)) = &mut v.overlay else {
                panic!()
            };
            sample.editor.reset("Keep this sentence.", w, cx);
            v.info["current"]["output_device"] = "b".into();
            v.prefs.refresh(&v.info["current"]);
            v.pending = Some(Action::Inspect); // Capture any submission without invoking the CLI.
            v.handle(Intent::PlaySample, w, cx);
            assert!(v.queued.is_none());
            assert!(v.preview_gate().unwrap().contains("changed"));
            assert_eq!(v.sample().unwrap().editor.text, "Keep this sentence.");
            v.info["current"]["output_device"] = "a".into();
            v.prefs.refresh(&v.info["current"]);
            assert_eq!(v.preview_gate(), None);
            v.devices = Value::Null;
            v.handle(Intent::PlaySample, w, cx);
            assert!(v.queued.is_none());
            assert_eq!(v.sample().unwrap().editor.text, "Keep this sentence.");
        })
        .unwrap();
    }

    #[cfg(feature = "visual-tests")]
    #[test]
    fn a_resumed_preview_does_not_inherit_the_playback_shortcut_focus() {
        use gpui::{AppContext, InputEvent, KeyUpEvent, Keystroke};
        let mut cx = gpui::TestAppContext::single();
        let win = cx.add_window(|_, _| preview());
        win.update(&mut cx, |v, w, cx| {
            v.devices = json!([{"id":"a","name":"Speakers"}]);
            v.info["current"]["snooze_until_ms"] = u64::MAX.into();
            v.handle(Intent::TestDefault, w, cx);
            v.pending = Some(Action::Inspect);
        })
        .unwrap();
        let press = |cx: &mut gpui::TestAppContext, key: &'static str| {
            cx.update_window(win.into(), |_, w, cx| {
                w.draw(cx).clear(cx);
                let key = Keystroke::parse(key).unwrap();
                w.dispatch_keystroke(key.clone(), cx);
                w.dispatch_event(KeyUpEvent { keystroke: key }.to_platform_input(), cx);
            })
            .unwrap();
        };
        press(&mut cx, "shift-tab");
        win.update(&mut cx, |v, w, cx| {
            assert!(
                v.keyboard
                    .other_dialog_button
                    .as_ref()
                    .unwrap()
                    .is_focused(w)
            );
            v.info["current"]["snooze_until_ms"] = 0.into();
            assert!(v.preview_gate().is_none());
            cx.notify();
        })
        .unwrap();
        press(&mut cx, "enter");
        win.update(&mut cx, |v, _, _| {
            assert!(v.queued.is_none());
            assert!(v.sample().is_some());
        })
        .unwrap();
    }
}
