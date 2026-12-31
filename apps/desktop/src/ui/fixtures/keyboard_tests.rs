//! Exercise real GPUI event delivery on a test platform. No native window or runtime.
use super::{Desktop, Page, fixture};
use crate::runtime::Action;
use crate::ui::{Form, Intent};
use gpui::{AppContext, InputEvent, KeyUpEvent, Keystroke, TestAppContext, WindowHandle};
use serde_json::json;

fn open(page: Page) -> (TestAppContext, WindowHandle<Desktop>) {
    let mut cx = TestAppContext::single();
    let window = cx.add_window(move |_, _| fixture(page, false));
    draw(&mut cx, window);
    (cx, window)
}

fn draw(cx: &mut TestAppContext, win: WindowHandle<Desktop>) {
    cx.run_until_parked();
    cx.update_window(win.into(), |_, w, cx| w.draw(cx).clear(cx))
        .unwrap();
}

fn press(cx: &mut TestAppContext, win: WindowHandle<Desktop>, key: &'static str) {
    let key = Keystroke::parse(key).unwrap();
    cx.update_window(win.into(), |_, window, cx| {
        window.dispatch_keystroke(key.clone(), cx);
        window.dispatch_event(KeyUpEvent { keystroke: key }.to_platform_input(), cx);
    })
    .unwrap();
    draw(cx, win)
}

fn picker(cx: &mut TestAppContext, win: WindowHandle<Desktop>) {
    win.update(cx, |v, w, cx| {
        let action = Intent::ShowOptions(
            Form::Settings,
            "speak_mode",
            "Speak mode",
            v.choices(Form::Settings, "speak_mode"),
        );
        v.handle(action, w, cx);
    })
    .unwrap();
    draw(cx, win)
}

#[test]
fn transfer_notice_is_once_per_open_and_never_queues_speech_or_a_selection() {
    let (mut cx, win) = open(Page::General);
    win.update(&mut cx, |v,w,cx| {
        v.info["config_exists"] = true.into();
        v.online=true;
        v.library.check_previous=true;
        v.quick=true;
        assert!(v.transfer_request().is_none());
        v.quick=false;
        v.pending=Some(Action::Integrations);
        assert!(v.transfer_request().is_none());
        v.pending=None;
        let before=v.prefs.values.clone();
        let req=v.transfer_request().unwrap();
        assert_eq!(req,Action::Library(json!({"op":"migrate_previous","startup":true})));
        assert!(v.transfer_request().is_none());
        let report=json!({"migration_version":1,"migration_notice":"e".repeat(64),"previous":[
            {"directory":"piper-vishal","engine":"piper","status":"copied"},
            {"directory":"kokoro-models","engine":"kokoro","status":"bank_mismatch","referenced":true}
        ]});
        v.pending=Some(Action::Inspect);
        v.library_received(req,report.clone(),cx);
        assert_eq!(v.library.transfer_summary().as_deref(),Some("Piper copied · Kokoro needs attention"));
        assert_eq!(v.prefs.values,before);
        assert!(v.queued.is_none());
        v.handle(Intent::Navigate(Page::Library),w,cx);
        assert_eq!(v.page, Page::Library);
        assert_eq!(v.queued.take(), Some(Action::Library(json!({"op":"list","include_previous":true}))));
        let mut ready=report;
        ready["items"]=json!([]);
        ready["previous"][1]["status"]="replacement".into();
        v.library_received(Action::Library(json!({"op":"list","include_previous":true})),ready.clone(),cx);
        assert_eq!(v.library.transfer_summary().as_deref(),Some("Piper copied · Kokoro installed"));
        assert!(v.queued.is_none());
        assert_eq!(v.prefs.values,before);
        ready["migration_notice"]=serde_json::Value::Null;
        v.library_received(Action::Library(json!({"op":"ack_previous"})),ready,cx);
        assert!(v.library.transfer_summary().is_none());
        assert_eq!(v.library.data["previous"].as_array().unwrap().len(),2);
        assert!(!v.library.show_previous);
        v.handle(Intent::TogglePrevious,w,cx);
        assert!(v.library.show_previous);
        assert!(v.queued.is_none());
        assert_eq!(v.prefs.values,before);
    }).unwrap();
    draw(&mut cx, win);
}

#[test]
fn copy_error_uses_the_private_test_clipboard_and_keeps_the_error_visible() {
    let (mut cx, win) = open(Page::Settings);
    let shortcut = if cfg!(target_os = "macos") {
        "cmd-c"
    } else {
        "ctrl-c"
    };
    for (message, public) in [
        ("speech_disabled", true),
        ("secret /Users/test/chats private words", false),
    ] {
        win.update(&mut cx, |v, _, cx| {
            v.message(message.to_owned(), true);
            cx.notify()
        })
        .unwrap();
        draw(&mut cx, win);
        press(&mut cx, win, shortcut);
        win.update(&mut cx, |v, _, cx| {
            let text = cx.read_from_clipboard().unwrap().text().unwrap();
            assert!(v.error && !v.notice.is_empty());
            if public {
                assert!(text.contains("speech_disabled") && text.contains("Settings"));
                assert!(v.notice.contains("Apply"));
            } else {
                assert!(
                    !text.contains("private")
                        && !text.contains("secret")
                        && !text.contains("/Users")
                );
                assert!(!text.contains("speech_disabled"));
            }
        })
        .unwrap();
    }
}

#[test]
fn playback_picker_saves_an_endpoint_id_and_restores_the_selection_after_reordering() {
    let (mut cx, win) = open(Page::Settings);
    let select = |cx: &mut TestAppContext, reverse: bool| {
        win.update(cx, |v, w, cx| {
            let mut outputs = vec![
                json!({"id":"","name":"System default"}),
                json!({"id":"usb-1","name":"USB"}),
                json!({"id":"usb-2","name":"USB (2)"}),
            ];
            if reverse {
                outputs.swap(1, 2);
            }
            v.handle(
                Intent::ShowOptions(Form::Settings, "output_device", "Output device", outputs),
                w,
                cx,
            );
        })
        .unwrap();
        draw(cx, win);
    };
    select(&mut cx, false);
    press(&mut cx, win, "down");
    press(&mut cx, win, "enter");
    let current = |cx: &TestAppContext| {
        win.read_with(cx, |v, _| v.prefs.values["output_device"].clone())
            .unwrap()
    };
    assert_eq!(current(&cx), "usb-1");
    select(&mut cx, true);
    press(&mut cx, win, "enter");
    assert_eq!(current(&cx), "usb-1");
    win.update(&mut cx, |v, w, cx| v.handle(Intent::Revert, w, cx))
        .unwrap();
    assert_eq!(current(&cx), "");
}

#[test]
fn first_setup_offers_a_complete_connection_and_localized_voice_without_file_edits() {
    let (mut cx, win) = open(Page::General);
    win.update(&mut cx, |v, w, cx| {
        v.pending = Some(Action::Inspect);
        v.info["config_exists"] = false.into();
        v.info["current"]["tts"] = "system".into();
        v.info["status"]["codex_hook_installed"] = false.into();
        v.show_page(Page::Setup, cx);
        assert_eq!(v.queued, Some(Action::ProfileVoices));
        assert_eq!(v.setup["agent_target"], "codex");
        assert_eq!(v.setup["install_codex_hook"], true);
        assert_eq!(v.setup["start_runtime"], false);
        assert_eq!(v.setup["test_voice"], false);
        assert!(v.setup_effects().contains("Register hooks"));
        assert!(v.setup_effects().contains("Listener unchanged"));
        assert!(v.setup_effects().contains("No sample"));
        assert_eq!(v.setup["instruction_mode"], "automatic");
        assert!(!v.choices(Form::Setup, "voice").is_empty());
        v.select(Form::Setup, "agent_target", json!("claude"));
        assert_eq!(v.setup["install_codex_hook"], false);
        assert_eq!(v.setup["install_claude_hook"], true);
        assert_eq!(v.setup["instruction_mode"], "automatic");
        v.select(Form::Setup, "line_language", json!("Turkish"));
        let voices = v.choices(Form::Setup, "voice");
        assert_eq!(voices[1]["system_voice"], "Yelda");
        v.select(Form::Setup, "voice", voices[1].clone());
        assert_eq!(v.setup["voice"]["system_voice"], "Yelda");
        assert_eq!(v.setup["tts"], "system");
        v.select(Form::Setup, "test_voice", true.into());
        v.queued = None;
        v.handle(Intent::FinishSetup, w, cx);
        let Some(crate::ui::Overlay::Confirm(_, _, Action::Setup(request))) = &v.overlay else {
            panic!("missing review")
        };
        assert_eq!(request["test_voice"], false);
        assert_eq!(v.setup["test_voice"], true);
        assert!(v.queued.is_none());
        v.handle(Intent::Cancel, w, cx);
        if !cfg!(windows) {
            v.select(Form::Setup, "agent_target", json!("antigravity"));
            assert_eq!(v.setup["instruction_mode"], "manual");
            assert_eq!(v.setup["install_claude_hook"], false);
        }
        assert!(!v.prefs.dirty());
    })
    .unwrap();
}

#[test]
fn rerunning_setup_uses_the_assistants_pinned_voice_and_preserves_manual_preferences() {
    let (mut cx, win) = open(Page::General);
    win.update(&mut cx, |v, _, cx| {
        v.pending = Some(Action::Inspect);
        v.info["current"]["speech_profiles"] = json!([
          {"agent":"claude","language":"Turkish","pinned":true,"voice":{"tts":"system","system_voice":"Yelda"},"instructions":"Turkish only."},
          {"agent":"claude","language":"English","voice":{"tts":"system","system_voice":"Ava"},"style":"Warm","instructions":"Use short sentences."}
        ]);
        v.show_page(Page::Setup,cx);
        v.select(Form::Setup,"agent_target",json!("claude"));
        assert_eq!(v.setup["instruction_mode"],"manual");
        assert_eq!(v.setup["start_runtime"],false);
        assert_eq!(v.setup["install_claude_hook"],false);
        assert_eq!(v.setup["line_language"],"Turkish");
        assert_eq!(v.setup["voice"]["system_voice"],"Yelda");
        v.select(Form::Setup,"line_language",json!("English"));
        assert_eq!(v.setup["voice"]["system_voice"],"Ava");
        let manual = v.setup_instructions();
        assert!(manual.contains("<!-- jarvis-line:begin -->"));
        assert!(manual.contains("Warm") && manual.contains("Use short sentences."));
        assert!(!manual.contains("Turkish"));
        v.select(Form::Setup,"instruction_scope",json!("project"));
        v.select(Form::Setup,"instruction_mode",json!("automatic"));
        assert_eq!(v.setup["instruction_scope"],"global");
        let automatic = v.setup_instructions();
        assert!(automatic.contains("Use short sentences.") && !automatic.contains("<!--"));
        v.select(Form::Setup,"instruction_mode",json!("off"));
        assert!(v.setup_instructions().is_empty());
        assert_eq!(v.setup["before"]["speech_profiles"],v.info["current"]["speech_profiles"]);
    }).unwrap();
}

#[test]
fn setup_only_requests_a_license_for_the_selected_download() {
    let mut app = fixture(Page::Setup, false);
    let path = std::env::temp_dir();
    app.profile_voices["items"] = json!([
        {"engine":"piper","ready":true,"language":"Turkish","managed":false,
         "model":path.join("linked.onnx"),"profile":{"piper_length_scale":1.25}},
        {"engine":"piper","ready":false,"language":"English","managed":true,"installable":true,
         "model":path.join("download.onnx"),"profile":{"piper_length_scale":1.25}}
    ]);
    let choices = app.choices(Form::Setup, "voice");
    let download = choices.iter().find(|v| v["piper_managed"] == true).unwrap();
    app.select(Form::Setup, "voice", download.clone());
    assert_eq!(app.missing_model(), Some("piper"));
    assert!(app.setup_effects().contains("Download model"));
    app.accepted_license = true;
    app.select(Form::Setup, "line_language", json!("Turkish"));
    assert!(!app.accepted_license);
    let choices = app.choices(Form::Setup, "voice");
    assert!(!choices.iter().any(|v| v["piper_managed"] == true));
    let linked = choices
        .iter()
        .find(|v| v["piper_managed"] == false)
        .unwrap();
    app.select(Form::Setup, "voice", linked.clone());
    assert_eq!(app.missing_model(), None);
    assert!(!app.setup_effects().contains("Download model"));
    assert_eq!(app.setup["tts"], "piper");
    assert_eq!(app.setup["line_language"], "Turkish");
}

#[test]
fn completed_setup_refreshes_registered_connections_before_the_speech_shortcut() {
    let (mut cx, win) = open(Page::Review);
    win.update(&mut cx, |v, _, cx| {
        v.pending = Some(Action::Inspect);
        v.setup["agent_target"] = "claude".into();
        v.received(Action::Setup(v.setup.clone()), json!({"ok":true}), cx);
        assert_eq!(v.queued, Some(Action::Integrations));
        assert_eq!(v.speaker, "claude");
        assert_eq!(v.page, Page::Complete);
    })
    .unwrap();
}

#[test]
#[cfg(debug_assertions)]
fn connection_step_prioritizes_the_next_action_on_small_displays() {
    use crate::runtime::Assistant;
    use gpui::{VisualTestContext, px, size};
    let mut cx = TestAppContext::single();
    let win = cx.open_window(size(px(640.), px(440.)), |_, _| {
        let mut v = fixture(Page::Complete, false);
        v.setup["agent_target"] = "codex".into();
        v.hook_review = json!({"session":"untrusted"});
        v
    });
    draw(&mut cx, win);
    let mut visual = VisualTestContext::from_window(win.into(), &cx);
    let step = visual.debug_bounds("setup-next").expect("recheck");
    assert!(step.bottom() <= px(440.) && step.right() <= px(640.));
    assert!(visual.debug_bounds("setup-preview").is_none());
    win.update(&mut cx, |v, w, cx| {
        v.handle(Intent::ConnectionDetails(Assistant::Codex), w, cx);
    })
    .unwrap();
    draw(&mut cx, win);
    assert!(visual.debug_bounds("setup-preview").is_some());
}

#[test]
fn setup_requires_fresh_consent_when_switching_assistants() {
    let (mut cx, win) = open(Page::Review);
    win.update(&mut cx, |v, w, cx| {
        v.pending = Some(Action::Inspect);
        v.select(Form::Setup, "install_codex_hook", json!(true));
        v.select(Form::Setup, "agent_target", json!("claude"));
        assert_eq!(v.setup["install_codex_hook"], false);
        assert_eq!(v.setup["install_claude_hook"], false);
        v.select(Form::Setup, "install_claude_hook", json!(true));
        v.handle(Intent::FinishSetup, w, cx);
        assert!(matches!(v.overlay, Some(crate::ui::Overlay::Confirm(..))));
        assert!(v.queued.is_none());
    })
    .unwrap();
    draw(&mut cx, win);
    press(&mut cx, win, "escape");
    win.update(&mut cx, |v, w, cx| {
        assert!(v.overlay.is_none() && v.queued.is_none());
        v.handle(Intent::FinishSetup, w, cx);
    })
    .unwrap();
    draw(&mut cx, win);
    press(&mut cx, win, "tab");
    press(&mut cx, win, "enter");
    win.update(&mut cx, |v, _, _| {
        let Some(Action::Setup(data)) = &v.queued else {
            panic!("expected reviewed plan")
        };
        assert_eq!(data["agent_target"], "claude");
        assert_eq!(data["install_claude_hook"], true);
        v.select(Form::Setup, "agent_target", json!("codex"));
        assert_eq!(v.setup["install_claude_hook"], false);
    })
    .unwrap();
}

#[cfg(debug_assertions)]
#[test]
fn completed_setup_stops_asking_for_a_new_chat_and_honors_a_later_mute() {
    let (mut cx, win) = open(Page::Complete);
    let mut visual = gpui::VisualTestContext::from_window(win.into(), &cx);
    for (state, speech, finished) in [
        ("failed", true, false),
        ("completed", true, true),
        ("completed", false, false),
    ] {
        win.update(&mut cx, |v, _, cx| {
            v.info["current"]["speech_enabled"] = speech.into();
            v.info["status"]["speech_hooks"]["codex"] = json!({"current_session":true,
                "outcome":state,"outcome_ms":crate::runtime::millis()-1500});
            cx.notify();
        })
        .unwrap();
        draw(&mut cx, win);
        assert_eq!(visual.debug_bounds("setup-incomplete").is_none(), finished);
        assert_eq!(visual.debug_bounds("setup-finished").is_some(), finished);
    }
}

#[test]
fn speech_shortcut_loads_assistant_voices_before_the_first_click() {
    let (mut cx, win) = open(Page::General);
    win.update(&mut cx, |v, _, _| v.pending = Some(Action::Inspect))
        .unwrap();
    press(
        &mut cx,
        win,
        if cfg!(target_os = "macos") {
            "cmd-2"
        } else {
            "ctrl-2"
        },
    );
    win.read_with(&cx, |v, _| {
        assert_eq!(v.page, Page::Speech);
        assert_eq!(v.queued, Some(Action::ProfileVoices));
        assert_eq!(Page::Settings.parent(), Page::Settings);
        assert_eq!(Page::Models.parent(), Page::Library);
        assert_eq!(Page::Library.parent(), Page::Library);
        assert!(Page::NAV.contains(&Page::Settings) && Page::NAV.contains(&Page::Library));
        for page in Page::NAV {
            assert_eq!(page.parent(), page);
        }
    })
    .unwrap();
}

#[test]
fn saved_speech_gate_wins_until_apply_and_reinspection() {
    let (mut cx, win) = open(Page::Settings);
    win.update(&mut cx, |v, _, cx| {
        v.info["current"]["speech_enabled"] = false.into();
        v.prefs.refresh(&v.info["current"]);
        assert_eq!(v.status(), "Speech off");
        assert!(v.running());
        v.select(Form::Settings, "speech_enabled", true.into());
        assert!(v.current_dirty());
        assert_eq!(v.status(), "Speech off");
        let mut saved = v.info.clone();
        saved["current"]["speech_enabled"] = true.into();
        v.prefs.saved(&v.prefs.patch());
        v.message("speech_disabled", true);
        v.quick = true; // Inspect must not update a real tray.
        v.received(Action::Inspect, saved, cx);
        assert_eq!(v.status(), "Listening");
        assert!(!v.current_dirty() && !v.error);
    })
    .unwrap();
}

#[test]
fn review_precedes_every_preview_and_only_play_can_submit_the_visible_sentence() {
    let (mut cx, win) = open(Page::Speech);
    win.update(&mut cx, |v, w, cx| {
        v.integrations.before["codex"]["enabled"] = false.into();
        v.info["current"]["speech_enabled"] = false.into();
        v.prefs.refresh(&v.info["current"]);
        v.handle(Intent::TestDefault, w, cx);
        assert!(v.sample().is_some());
        v.handle(Intent::PlaySample, w, cx);
        assert!(v.pending.is_none() && v.queued.is_none() && !v.current_dirty());
        v.select(Form::Settings, "speech_enabled", true.into());
        v.handle(Intent::TestDefault, w, cx);
        assert!(v.preview_gate().is_some());
        v.handle(Intent::Cancel, w, cx);
        v.info["current"]["speech_enabled"] = true.into();
        v.prefs.refresh(&v.info["current"]);
        v.prefs.revert();
        assert!(v.preview_gate().is_none());
        v.handle(
            Intent::TestDraft(
                json!({"tts":"system","system_voice":"Yelda"}),
                "Turkish".into(),
                json!(45),
                json!("strong"),
            ),
            w,
            cx,
        );
        assert_eq!(v.sample().unwrap().editor.text, "Bu bir ses örneğidir.");
        assert!(v.pending.is_none() && v.queued.is_none());
    })
    .unwrap();
    draw(&mut cx, win);
    press(&mut cx, win, "tab");
    press(
        &mut cx,
        win,
        if cfg!(target_os = "macos") {
            "cmd-a"
        } else {
            "ctrl-a"
        },
    );
    win.update(&mut cx, |v, w, cx| {
        use gpui::EntityInputHandler;
        v.replace_text_in_range(None, "", w, cx);
        v.handle(Intent::PlaySample, w, cx);
        assert!(v.pending.is_none() && v.sample().is_some());
        v.replace_text_in_range(None, "Hızlı bir deneme.", w, cx);
        v.pending = Some(Action::Inspect);
        v.handle(Intent::PlaySample, w, cx);
        let Some(Action::PreviewVoice(payload)) = &v.queued else {
            panic!("missing reviewed sample")
        };
        assert_eq!(payload["sample_text"], "Hızlı bir deneme.");
        assert_eq!(payload["volume_percent"], 45);
        assert_eq!(payload["voice_boost"], "strong");
        assert_eq!(payload["language"], "Turkish");
        assert_eq!(payload["voice"]["system_voice"], "Yelda");
        assert!(v.sample().is_none() && !v.current_dirty());
        assert_eq!(v.integrations.before["codex"]["enabled"], false);
    })
    .unwrap();
}

#[test]
fn manual_sample_stays_visible_through_playback_and_error_until_closed() {
    use gpui::VisualTestContext;
    let (mut cx, win) = open(Page::Settings);
    win.update(&mut cx, |v, w, cx| {
        v.pending = Some(Action::Inspect); // Prevent real playback.
        v.handle(Intent::TestDefault, w, cx);
    })
    .unwrap();
    draw(&mut cx, win);
    press(&mut cx, win, "tab");
    cx.simulate_input(win.into(), "Deneme metni.");
    draw(&mut cx, win);
    let mut visual = VisualTestContext::from_window(win.into(), &cx);
    for failed in [false, true] {
        let play = visual.debug_bounds("play-sample").unwrap();
        visual.simulate_click(play.center(), Default::default());
        draw(&mut cx, win);
        assert!(visual.debug_bounds("options-panel").is_some());
        assert!(visual.debug_bounds("play-sample").is_none());
        win.update(&mut cx, |v, _, cx| {
            let action = v.queued.take().unwrap();
            assert!(matches!(&action, Action::PreviewVoice(req) if req["sample_text"] == "Deneme metni."));
            if failed {
                v.message("audio_lock", true);
            } else {
                v.received(action, json!(null), cx);
            }
            assert_eq!(v.sample().unwrap().editor.text, "Deneme metni.");
            cx.notify();
        })
        .unwrap();
        draw(&mut cx, win);
        assert!(visual.debug_bounds("play-sample").is_some());
    }
    press(&mut cx, win, "escape");
    win.read_with(&cx, |v, _| {
        assert!(v.sample().is_none() && v.queued.is_none());
        assert!(v.error && v.error_copy.contains("audio_lock"));
    })
    .unwrap();
}

#[test]
fn preview_escape_discards_text_and_a_changed_gate_blocks_a_queued_click() {
    let (mut cx, win) = open(Page::General);
    win.update(&mut cx, |v, w, cx| {
        v.handle(Intent::TestDefault, w, cx);
        assert!(v.pending.is_none());
    })
    .unwrap();
    draw(&mut cx, win);
    press(&mut cx, win, "escape");
    win.update(&mut cx, |v, w, cx| {
        assert!(v.overlay.is_none() && v.pending.is_none());
        v.handle(Intent::TestDefault, w, cx);
        v.info["current"]["speech_enabled"] = false.into();
        v.handle(Intent::PlaySample, w, cx);
        assert!(v.pending.is_none() && v.queued.is_none() && v.preview_gate().is_some());
    })
    .unwrap();
}

#[test]
fn typing_selection_composition_reset_and_limits_never_trigger_speech() {
    use gpui::EntityInputHandler;
    let (mut cx, win) = open(Page::General);
    win.update(&mut cx, |v, w, cx| v.handle(Intent::TestDefault, w, cx))
        .unwrap();
    draw(&mut cx, win);
    press(&mut cx, win, "tab");
    cx.simulate_input(win.into(), "Kısa test");
    draw(&mut cx, win);
    win.update(&mut cx, |v, w, cx| {
        assert_eq!(v.sample().unwrap().editor.text, "Kısa test");
        v.replace_text_in_range(Some(0..9), "🌍 Merhaba", w, cx);
        assert_eq!(v.selected_text_range(false, w, cx).unwrap().range, 10..10);
        v.replace_and_mark_text_in_range(Some(3..10), "世界", Some(2..2), w, cx);
        assert_eq!(v.marked_text_range(w, cx), Some(3..5));
        v.handle(Intent::PlaySample, w, cx);
        assert!(v.pending.is_none());
        v.replace_text_in_range(None, "こんにちは", w, cx);
        assert_eq!(v.sample().unwrap().editor.text, "🌍 こんにちは");
        v.replace_text_in_range(None, &"a".repeat(161), w, cx);
        v.handle(Intent::PlaySample, w, cx);
        assert_eq!(v.sample().unwrap().editor.text, "🌍 こんにちは");
        assert!(v.pending.is_none());
        v.handle(Intent::ResetSample, w, cx);
        assert_eq!(
            v.sample().unwrap().editor.text,
            crate::speech_profiles::sample("English")
        );
    })
    .unwrap();
    press(&mut cx, win, "enter");
    assert!(
        win.read_with(&cx, |v, _| v.pending.is_none() && v.sample().is_some())
            .unwrap()
    );
    press(&mut cx, win, "escape");
    assert!(
        win.read_with(&cx, |v, _| v.pending.is_none() && v.overlay.is_none())
            .unwrap()
    );
}

#[test]
fn assistant_and_library_samples_preserve_saved_choices_and_request_scope() {
    use crate::runtime::Assistant;
    let (mut cx, win) = open(Page::Speech);
    win.update(&mut cx,|v,w,cx|{
        v.info["current"]["speech_profiles"]=json!([{"agent":"codex","pinned":true,"language":"Turkish",
            "voice":{"tts":"system","system_voice":"Yelda"},"instructions":"private notes"}]);
        v.prefs.refresh(&v.info["current"]);
        let saved=v.prefs.values.clone();
        for (action,lang,op) in [
            (Intent::TestAssistant(Assistant::Codex),"Turkish","preview_saved"),
            (Intent::TestAssistant(Assistant::Claude),"English","preview_saved"),
            (Intent::TestModel(json!({"op":"preview","id":"one"})),"English","preview"),
        ]{
            v.pending=Some(Action::Inspect);
            v.handle(action,w,cx);
            let sample=crate::speech_profiles::sample(lang);
            assert_eq!(v.sample().unwrap().editor.text,sample);
            assert!(v.queued.is_none());
            v.handle(Intent::PlaySample,w,cx);
            let Some(Action::PreviewVoice(req))=v.queued.take() else {panic!()};
            assert_eq!(req["sample_text"],sample);
            assert_eq!(req["op"],op);
            assert_eq!(req["reviewed_output"],saved["output_device"]);
            assert!(req.get("reviewed_output").is_some());
            assert!(!req.to_string().contains("private notes"));
        }
        assert_eq!(v.prefs.values,saved);
    }).unwrap();
}

#[test]
fn manual_defaults_save_without_editing_assistant_events() {
    let (mut cx, win) = open(Page::Advanced);
    win.update(&mut cx, |v, w, cx| v.handle(Intent::ToggleManual, w, cx))
        .unwrap();
    draw(&mut cx, win);
    for (field, key) in [("tts", "end"), ("line_language", "end")] {
        win.update(&mut cx, |v, w, cx| {
            w.focus(&v.keyboard.picker_handle(Form::Settings, field, cx), cx);
        })
        .unwrap();
        draw(&mut cx, win);
        press(&mut cx, win, "enter");
        press(&mut cx, win, key);
        press(&mut cx, win, "enter");
    }
    win.update(&mut cx, |v, w, cx| {
        v.pending = Some(Action::Inspect);
        v.handle(Intent::Save, w, cx);
        let Some(Action::Save(request)) = &v.queued else {
            panic!("expected a shared speech settings request")
        };
        assert_eq!(
            request["changes"]["speak_mode"],
            request["before"]["speak_mode"]
        );
        assert_eq!(request["changes"]["tts"], "system");
        assert_eq!(request["changes"]["line_language"], "Turkish");
    })
    .unwrap();
}

#[test]
fn picker_keys_preview_then_commit_one_choice() {
    let (mut cx, win) = open(Page::Settings);
    picker(&mut cx, win);
    press(&mut cx, win, "down");
    assert!(!win.read_with(&cx, |v, _| v.prefs.dirty()).unwrap());
    press(&mut cx, win, "enter");
    win.read_with(&cx, |v, _| {
        assert_eq!(v.prefs.values["speak_mode"], json!("commentary_and_final"));
        assert!(v.overlay.is_none());
    })
    .unwrap();
}

#[test]
fn escape_in_picker_preserves_settings() {
    let (mut cx, win) = open(Page::Settings);
    picker(&mut cx, win);
    press(&mut cx, win, "end");
    press(&mut cx, win, "escape");
    win.read_with(&cx, |v, _| {
        assert!(v.overlay.is_none());
        assert!(!v.prefs.dirty());
    })
    .unwrap();
}

#[test]
fn saving_claude_opt_in_focuses_cancel_and_keeps_the_draft() {
    let (mut cx, win) = open(Page::Speech);
    win.update(&mut cx, |v, _, _| {
        // Block execution even if a regression bypasses the confirmation dialog.
        v.pending = Some(Action::Inspect);
        v.prefs.values["integration_claude_enabled"] = json!(true);
    })
    .unwrap();
    press(
        &mut cx,
        win,
        if cfg!(target_os = "macos") {
            "cmd-s"
        } else {
            "ctrl-s"
        },
    );
    win.read_with(&cx, |v, _| {
        assert!(matches!(v.overlay, Some(crate::ui::Overlay::Confirm(..))));
        assert!(v.queued.is_none());
    })
    .unwrap();
    press(
        &mut cx,
        win,
        if cfg!(target_os = "macos") {
            "cmd-1"
        } else {
            "ctrl-1"
        },
    );
    press(&mut cx, win, "enter");
    win.read_with(&cx, |v, _| {
        assert_eq!(v.page, Page::Speech);
        assert!(v.overlay.is_none());
        assert!(v.prefs.dirty());
        assert!(v.queued.is_none());
    })
    .unwrap();
}

#[test]
fn returning_to_a_picker_keeps_keyboard_focus() {
    let (mut cx, win) = open(Page::Sound);
    win.update(&mut cx, |v, w, cx| {
        w.focus(
            &v.keyboard
                .picker_handle(Form::Settings, "output_device", cx),
            cx,
        );
    })
    .unwrap();
    draw(&mut cx, win);
    press(&mut cx, win, "enter");
    assert!(win.read_with(&cx, |v, _| v.overlay.is_some()).unwrap());
    press(&mut cx, win, "escape");
    press(&mut cx, win, "enter");
    assert!(win.read_with(&cx, |v, _| v.overlay.is_some()).unwrap());
}

#[test]
fn tab_reveals_offscreen_controls_in_both_directions() {
    use gpui::{px, size};
    let mut cx = TestAppContext::single();
    let win = cx.open_window(size(px(640.), px(440.)), |_, _| {
        fixture(Page::Speech, false)
    });
    draw(&mut cx, win);
    let offset = |cx: &TestAppContext| {
        win.read_with(cx, |v, _| v.keyboard.content.offset().y)
            .unwrap()
    };
    for _ in 0..30 {
        press(&mut cx, win, "tab");
        if offset(&cx) < px(0.) {
            break;
        }
    }
    assert!(offset(&cx) < px(0.));
    for _ in 0..30 {
        press(&mut cx, win, "shift-tab");
        if offset(&cx) == px(0.) {
            break;
        }
    }
    assert_eq!(offset(&cx), px(0.));
}

#[test]
fn long_pages_are_reachable_and_navigation_resets_scroll() {
    use gpui::{px, size};
    let mut cx = TestAppContext::single();
    let win = cx.open_window(size(px(640.), px(440.)), |_, _| {
        fixture(Page::Speech, false)
    });
    draw(&mut cx, win);
    let offset = |cx: &TestAppContext| {
        win.read_with(cx, |v, _| v.keyboard.content.offset().y)
            .unwrap()
    };
    press(&mut cx, win, "pagedown");
    assert!(offset(&cx) < px(0.));
    press(&mut cx, win, "home");
    assert_eq!(offset(&cx), px(0.));
    press(&mut cx, win, "end");
    assert!(offset(&cx) < px(0.));
    press(
        &mut cx,
        win,
        if cfg!(target_os = "macos") {
            "cmd-1"
        } else {
            "ctrl-1"
        },
    );
    assert_eq!(offset(&cx), px(0.));
}

#[cfg(debug_assertions)]
#[test]
fn setup_actions_stay_visible_while_scrolling() {
    use gpui::{VisualTestContext, px, size};
    for page in [Page::Setup, Page::Review] {
        let mut cx = TestAppContext::single();
        let win = cx.open_window(size(px(640.), px(440.)), move |_, _| fixture(page, false));
        draw(&mut cx, win);
        let mut visual = VisualTestContext::from_window(win.into(), &cx);
        let buttons = visual.debug_bounds("setup-actions").expect("setup buttons");
        assert!(
            buttons.bottom() <= px(440.) && buttons.right() <= px(640.),
            "{buttons:?}"
        );
        press(&mut cx, win, "end");
        assert_eq!(visual.debug_bounds("setup-actions"), Some(buttons));
        let effects = visual
            .debug_bounds("setup-effects")
            .expect("visible setup effects");
        assert!(effects.right() <= buttons.left() && effects.bottom() <= px(440.));
        press(&mut cx, win, "home");
        assert_eq!(visual.debug_bounds("setup-effects"), Some(effects));
        let steps = visual.debug_bounds("setup-progress").unwrap();
        assert!(steps.right() <= px(640.) && steps.bottom() < effects.top());
    }
}

#[cfg(debug_assertions)]
#[test]
fn tray_actions_fit_short_displays() {
    use gpui::{VisualTestContext, px, size};
    for (width, height) in [(302., 352.), (368., 352.), (302., 390.), (368., 454.)] {
        let mut cx = TestAppContext::single();
        let win = cx.open_window(size(px(width), px(height)), |_, _| {
            let mut view = fixture(Page::General, true);
            view.message(
                "Unable to start the voice worker. Try again from Settings.",
                true,
            );
            view
        });
        draw(&mut cx, win);
        let mut visual = VisualTestContext::from_window(win.into(), &cx);
        let buttons = visual.debug_bounds("tray-actions").expect("tray footer");
        assert!(
            buttons.bottom() <= px(height) && buttons.right() <= px(width),
            "{buttons:?}"
        );
    }
}

#[test]
fn tab_moves_between_picker_and_close_without_changing_settings() {
    let (mut cx, win) = open(Page::Settings);
    picker(&mut cx, win);
    press(&mut cx, win, "down");
    press(&mut cx, win, "tab");
    press(&mut cx, win, "enter");
    win.read_with(&cx, |v, _| {
        assert!(v.overlay.is_none());
        assert!(!v.prefs.dirty());
    })
    .unwrap();
}

#[test]
fn a_shortcut_after_leaving_a_focused_picker_still_works() {
    let (mut cx, win) = open(Page::Sound);
    win.update(&mut cx, |v, w, cx| {
        w.focus(
            &v.keyboard
                .picker_handle(Form::Settings, "output_device", cx),
            cx,
        );
    })
    .unwrap();
    draw(&mut cx, win);
    press(
        &mut cx,
        win,
        if cfg!(target_os = "macos") {
            "cmd-1"
        } else {
            "ctrl-1"
        },
    );
    press(
        &mut cx,
        win,
        if cfg!(target_os = "macos") {
            "cmd-3"
        } else {
            "ctrl-3"
        },
    );
    assert_eq!(win.read_with(&cx, |v, _| v.page).unwrap(), Page::Updates);
}

#[test]
fn instruction_modes_are_per_assistant_and_not_copied_with_the_voice() {
    let (mut cx, win) = open(Page::Speech);
    win.update(&mut cx, |v, _, _| {
        let key = "integration_codex_instruction_mode";
        let other = "integration_claude_instruction_mode";
        assert_eq!(
            v.choices(Form::Settings, key),
            [json!("manual"), json!("automatic"), json!("off")]
        );
        v.select(Form::Settings, key, json!("automatic"));
        v.select(Form::Speaker, "agent_target", json!("claude"));
        v.select(Form::Settings, other, json!("off"));
        v.select(Form::Speaker, "copy_from", json!("codex"));
        assert_eq!(v.prefs.values[key], "automatic");
        assert_eq!(v.prefs.values[other], "off");
        v.prefs.revert();
        assert_eq!(v.prefs.values[key], "manual");
    })
    .unwrap();
}

#[test]
fn speech_profiles_switch_save_and_revert_without_crossing_assistants() {
    let (mut cx, win) = open(Page::Speech);
    let form = Form::Speaker;
    win.update(&mut cx, |v, _, _| {
        v.select(form, "profile_language", json!("Turkish"));
        v.select(
            form,
            "voice",
            json!({"tts":"system","system_voice":"Yelda"}),
        );
        v.select(form, "style", json!("Warm"));
        v.select(form, "instructions", json!("Use short sentences."));
        v.select(form, "profile_language", json!("English"));
        assert_ne!(v.form(form)["voice"]["system_voice"], "Yelda");
        v.select(form, "style", json!("Formal"));
        v.select(form, "agent_target", json!("claude"));
        assert!(v.form(form)["style"].is_null());
        v.select(form, "style", json!("Witty"));
        v.select(form, "agent_target", json!("codex"));
        assert_eq!(v.form(form)["style"], "Formal");
        v.select(form, "profile_language", json!("Turkish"));
        assert_eq!(v.form(form)["voice"]["system_voice"], "Yelda");
        assert_eq!(v.form(form)["style"], "Warm");
        assert_eq!(v.form(form)["instructions"], "Use short sentences.");
        v.prefs.refresh(&v.info["current"]);
        assert_eq!(v.form(form)["style"], "Warm");
    })
    .unwrap();
    draw(&mut cx, win);
    win.update(&mut cx, |v, w, cx| {
        v.pending = Some(Action::Inspect);
        v.handle(Intent::Save, w, cx);
        let Some(Action::Save(data)) = v.queued.take() else {
            panic!("missing profile edit")
        };
        let rows = &data["changes"]["speech_profiles"];
        assert!(crate::speech_profiles::valid(rows));
        assert_eq!(rows.as_array().unwrap().len(), 3);
        v.prefs.saved(&data);
        v.select(form, "profile_language", json!("English"));
        v.handle(Intent::Revert, w, cx);
        assert_eq!(v.form(form)["style"], "Warm");
        v.handle(Intent::ResetProfile, w, cx);
        assert_eq!(v.form(form)["style"], "Formal");
        assert_eq!(
            crate::speech_profiles::selected(&v.prefs.values, "claude")["style"],
            "Witty"
        );
    })
    .unwrap();
}

#[test]
fn speech_profile_picker_prioritizes_language_and_preserves_other_models() {
    let (mut cx, win) = open(Page::Speech);
    win.update(&mut cx, |v, w, cx| {
        let model = std::env::temp_dir().join("sample.onnx");
        v.profile_voices["items"] = json!([{"engine":"piper","managed":false,"model":model,"ready":true,"language":"English","profile":{"piper_length_scale":1.25}}]);
        w.focus(&v.keyboard.picker_handle(Form::Speaker,"voice",cx),cx);
    }).unwrap();
    draw(&mut cx, win);
    for key in ["enter", "home", "down", "down", "enter"] {
        press(&mut cx, win, key);
    }
    win.update(&mut cx, |v, _, _| {
        assert_eq!(v.form(Form::Speaker)["voice"]["tts"], "piper");
        v.select(Form::Settings, "tts", json!("system"));
        v.select(Form::Settings, "line_language", json!("Turkish"));
        assert_eq!(v.form(Form::Speaker)["voice"]["tts"], "piper");
        v.select(Form::Speaker, "profile_language", json!("Turkish"));
        let choices = v.choices(Form::Speaker, "voice");
        assert_eq!(choices[1]["system_voice"], "Yelda");
        assert_eq!(choices[2]["tts"], "piper");
        v.select(Form::Speaker, "voice", choices[2].clone());
        assert_eq!(v.form(Form::Speaker)["language"], "Turkish");
        v.select(
            Form::Speaker,
            "instructions",
            json!("Avoid technical terms."),
        );
        v.select(Form::Speaker, "instructions", json!("one\ntwo"));
        assert!(v.error);
        assert_eq!(
            v.form(Form::Speaker)["instructions"],
            "Avoid technical terms."
        );
        v.select(Form::Speaker, "profile_language", json!("English"));
        assert_eq!(v.form(Form::Speaker)["voice"]["tts"], "piper");
    })
    .unwrap();
}

#[test]
fn a_linked_model_without_language_keeps_the_active_assistant_language() {
    let (mut cx, win) = open(Page::Speech);
    win.update(&mut cx, |v, w, cx| {
        v.select(Form::Speaker,"profile_language", json!("Turkish"));
        let model = std::env::temp_dir().join("private.onnx");
        v.pending = Some(Action::Inspect);
        v.handle(Intent::AssignVoice(json!({"engine":"piper","model":model,
            "language":"Unknown","ready":true,"managed":false,"profile":{"piper_length_scale":1.0}})), w, cx);
        assert_eq!(v.form(Form::Speaker)["language"], "Turkish");
        assert_eq!(v.form(Form::Speaker)["voice"]["piper_model_path"], json!(model));
    }).unwrap();
}

#[test]
fn copy_profile_is_a_snapshot_without_speech_permissions() {
    let (mut cx, win) = open(Page::Speech);
    win.update(&mut cx, |v, _, _| {
        let form = Form::Speaker;
        v.select(form, "profile_language", json!("Turkish"));
        v.select(
            form,
            "voice",
            json!({"tts":"system","system_voice":"Yelda"}),
        );
        v.select(form, "style", json!("Warm"));
        v.select(form, "instructions", json!("Use short phrases."));
        v.select(Form::Settings, "integration_codex_subagents", json!(true));
        v.select(form, "agent_target", json!("claude"));
        v.select(form, "copy_from", json!("codex"));
        assert_eq!(v.form(form)["language"], "Turkish");
        assert_eq!(v.form(form)["voice"]["system_voice"], "Yelda");
        assert_eq!(v.form(form)["instructions"], "Use short phrases.");
        assert_ne!(v.prefs.values["integration_claude_subagents"], true);
        assert_ne!(v.integrations.values["claude"]["enabled"], true);
        v.select(form, "style", json!("Formal"));
        v.select(form, "agent_target", json!("codex"));
        assert_eq!(v.form(form)["style"], "Warm");
    })
    .unwrap();
}

#[test]
fn picker_preserves_the_page_and_outside_click_dismisses_it() {
    use gpui::{VisualTestContext, point, px, size};
    let mut cx = TestAppContext::single();
    let win = cx.open_window(size(px(640.), px(440.)), |_, _| {
        fixture(Page::Speech, false)
    });
    draw(&mut cx, win);
    win.update(&mut cx, |v, w, cx| {
        let form = Form::Speaker;
        v.handle(
            Intent::ShowOptions(form, "voice", "Voice and model", v.choices(form, "voice")),
            w,
            cx,
        );
    })
    .unwrap();
    draw(&mut cx, win);
    let mut visual = VisualTestContext::from_window(win.into(), &cx);
    assert!(visual.debug_bounds("active-settings-page").is_some());
    let panel = visual.debug_bounds("options-panel").unwrap();
    assert!(panel.top() >= px(0.) && panel.bottom() <= px(440.));
    visual.simulate_click(point(px(44.), px(125.)), Default::default());
    draw(&mut cx, win);
    win.read_with(&cx, |v, _| {
        assert!(v.overlay.is_none());
        assert_eq!(v.page, Page::Speech);
        assert!(!v.prefs.dirty());
    })
    .unwrap();
}

#[test]
#[cfg(debug_assertions)]
fn long_device_choices_can_be_read_and_reached_without_hover_or_motion() {
    use gpui::{VisualTestContext, px, size};
    let mut cx = TestAppContext::single();
    cx.update(|app| app.set_reduce_motion(true));
    let win = cx.open_window(size(px(640.), px(440.)), |_, _| {
        fixture(Page::Settings, false)
    });
    win.update(&mut cx, |v, w, cx| {
        let mut choices = vec![json!({"id":"","name":"System default"})];
        for i in 1..=10 {
            choices.push(json!({"id":format!("out-{i}"), "name":format!(
                "Professional studio monitor with multi-channel USB audio, monitor pair number {i}"
            )}));
        }
        v.handle(
            Intent::ShowOptions(Form::Settings, "output_device", "Output device", choices),
            w,
            cx,
        );
    })
    .unwrap();
    draw(&mut cx, win);
    press(&mut cx, win, "end");
    draw(&mut cx, win);
    let mut visual = VisualTestContext::from_window(win.into(), &cx);
    let panel = visual.debug_bounds("options-panel").unwrap();
    let item = visual.debug_bounds("picker-cursor").unwrap();
    assert!(
        item.size.height > px(36.)
            && item.top() >= panel.top()
            && item.bottom() <= panel.bottom()
            && item.right() <= panel.right()
            && panel.bottom() <= px(440.),
        "{item:?} in {panel:?}"
    );
    press(&mut cx, win, "escape");
    assert!(!win.read_with(&cx, |v, _| v.prefs.dirty()).unwrap());
}

#[test]
fn hovering_a_long_voice_moves_the_full_name_and_leaving_resets_it() {
    use gpui::{VisualTestContext, point, px, size};
    let mut cx = TestAppContext::single();
    let win=cx.open_window(size(px(824.),px(696.)),|_,_|{
        let mut v=fixture(Page::Speech,false);
        v.profile_voices["initial"]["codex"]=json!({"tts":"system","system_voice":"An exceptionally long name for a particular professional recording of a synthetic voice"});
        v
    });
    draw(&mut cx, win);
    let mut visual = VisualTestContext::from_window(win.into(), &cx);
    let clip = visual.debug_bounds("name-clip").unwrap();
    let line = visual.debug_bounds("name-line").unwrap();
    assert!(
        line.size.width > clip.size.width,
        "{line:?} within {clip:?}"
    );
    visual.simulate_mouse_move(clip.center(), None, Default::default());
    draw(&mut cx, win);
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(3));
    draw(&mut cx, win);
    assert!(visual.debug_bounds("name-line").unwrap().left() < line.left());
    visual.simulate_mouse_move(point(px(10.), px(12.)), None, Default::default());
    draw(&mut cx, win);
    assert_eq!(
        visual.debug_bounds("name-line").unwrap().left(),
        line.left()
    );
}

#[test]
fn speaker_options_are_per_assistant_and_copying_a_voice_keeps_projects_private() {
    let (mut cx, win) = open(Page::Speech);
    win.update(&mut cx, |v, _, _| {
        let announce = "integration_codex_announce_speaker";
        let project = "integration_codex_announce_project";
        assert_eq!(
            v.choices(Form::Settings, announce),
            [json!("off"), json!("on_change"), json!("every_update")]
        );
        assert_eq!(v.prefs.values[announce], "off");
        assert_eq!(v.prefs.values[project], "off");
        assert_eq!(
            v.choices(Form::Settings, project),
            v.choices(Form::Settings, announce)
        );
        v.select(Form::Settings, project, json!("every_update"));
        assert_eq!(v.prefs.values[announce], "off");
        v.select(Form::Settings, announce, json!("on_change"));
        v.select(Form::Speaker, "agent_target", json!("claude"));
        v.select(Form::Speaker, "copy_from", json!("codex"));
        assert_eq!(v.prefs.values["integration_claude_announce_speaker"], "off");
        assert_eq!(v.prefs.values["integration_claude_announce_project"], "off");
        assert_eq!(v.prefs.values[announce], "on_change");
        assert_eq!(v.prefs.values[project], "every_update");
        v.prefs.revert();
        assert_eq!(v.prefs.values[announce], "off");
        assert_eq!(v.prefs.values[project], "off");
    })
    .unwrap();
}

#[test]
fn reviewed_voice_files_require_the_chosen_operation_and_cancel_without_writing() {
    use crate::ui::Overlay;
    let (mut cx, win) = open(Page::Library);
    for (op, word) in [("copy", "Copy"), ("import", "Link"), ("relink", "Relink")] {
        win.update(&mut cx,|v,_,cx|{
            let action=Action::Library(json!({"op":"review","intent":op,"id":"original","model":"/fixture/voice.onnx","engine":"piper"}));
            v.pending=Some(Action::Inspect);
            v.library_received(action,json!({"proof":"f".repeat(64),"bytes":65000000}),cx);
            v.pending=None;
            assert!(v.queued.is_none());
            let Some(Overlay::Confirm(title,body,Action::Library(request)))=&v.overlay else{panic!("missing review")};
            assert!(title.contains(word) && body.contains("65.0 MB"));
            assert_eq!(request["op"],op);
            assert_eq!(request["proof"],"f".repeat(64));
            assert_eq!(request["model"],"/fixture/voice.onnx");
            assert_eq!(request["id"],"original");
        }).unwrap();
        draw(&mut cx, win);
        press(&mut cx, win, "escape");
        win.update(&mut cx, |v, _, _| {
            assert!(v.overlay.is_none() && v.pending.is_none() && v.queued.is_none());
            assert_eq!(v.page, Page::Library);
        })
        .unwrap();
    }
}

#[test]
fn linked_and_copied_voices_have_distinct_names_in_the_assistant_picker() {
    let (mut cx, win) = open(Page::Speech);
    win.update(&mut cx,|v,_,_|{
        let model=|dir:&str|format!("/fixture/{dir}/model.onnx");
        let item=|dir:&str|json!({"name":"My voice","engine":"piper","managed":false,"origin":dir,"model":model(dir),"ready":true,"language":"English","profile":{"piper_length_scale":1.0}});
        v.profile_voices["items"]=json!([item("linked"),item("copy")]);
        let label=|dir:&str|v.voice_label(&json!({"tts":"piper","piper_model_path":model(dir)}));
        assert!(label("linked").contains("Linked"));
        assert!(label("copy").contains("Copy"));
        assert!(label("copy").contains("My voice"));
    }).unwrap();
}

#[test]
fn stopped_listener_takes_precedence_over_a_muted_speech_gate() {
    let mut v = fixture(Page::General, false);
    v.info["status"]["watcher"] = json!({"ok":false,"stopped":true});
    v.info["current"]["speech_enabled"] = false.into();
    assert_eq!(v.status(), "Stopped");
}

#[test]
fn inspect_failure_must_not_report_a_running_listener() {
    let mut v = fixture(Page::General, false);
    v.inspect_failed = true;
    assert_eq!(v.status(), "Offline");
}

#[test]
fn stale_readiness_is_never_reported_as_listening() {
    let mut v = fixture(Page::General, false);
    v.inspected_ms = Some(crate::runtime::millis() - 91_000);
    assert_eq!(v.status(), "Status unknown");
    assert_eq!(v.listener_action().0, "Refresh");
    assert_eq!(v.listener_status(), "Unknown");
}

#[test]
fn tray_and_overview_use_the_same_live_switches_even_with_pending_edits() {
    for quick in [true, false] {
        let mut v = fixture(Page::General, quick);
        v.info["status"]["assistant_updates"] =
            json!({"codex":false,"claude":false,"antigravity":false});
        assert_eq!(v.status(), "Assistants muted");
        v.info["status"]["assistant_updates"]["claude"] = true.into();
        assert_eq!(v.status(), "Listening");
        v.info["status"]["watcher"] = json!({});
        assert_eq!(v.status(), "Status unknown");
        assert_eq!(v.listener_action().0, "Refresh");
    }
}

#[test]
fn missing_and_future_inspections_cannot_claim_live_status() {
    let mut v = fixture(Page::Reliability, false);
    v.inspected_ms = Some(crate::runtime::millis() + 60_000);
    assert_eq!(v.status(), "Status unknown");
    v.inspected_ms = None;
    assert_eq!(v.status(), "Status unknown");
}

#[test]
fn incomplete_playback_settings_and_failed_panel_refresh_cannot_claim_listening() {
    for key in ["speech_enabled", "speak_mode"] {
        let mut view = fixture(Page::General, false);
        view.info["current"][key] = serde_json::Value::Null;
        assert_eq!(view.status(), "Status unknown");
    }
    let mut cx = TestAppContext::single();
    let win = cx.add_window(|_, _| fixture(Page::General, true));
    win.update(&mut cx, |view, _, cx| {
        view.pending = Some(Action::Inspect);
        view.sync_snapshot(serde_json::Value::Null, cx);
        assert_eq!(view.status(), "Offline");
        assert_eq!(view.listener_action().0, "Refresh");
    })
    .unwrap();
}

#[cfg(debug_assertions)]
#[test]
fn activity_refresh_does_not_keep_stale_rows_or_move_focus() {
    let (mut cx, win) = open(Page::Reliability);
    let mut visual = gpui::VisualTestContext::from_window(win.into(), &cx);
    press(&mut cx, win, "tab");
    let focus = win.update(&mut cx, |_, w, cx| w.focused(cx)).unwrap();
    for offset in [-31_000_i64, 10_000, -600, 0] {
        win.update(&mut cx, |v, _, cx| {
            let stamp = crate::runtime::millis().saturating_add_signed(offset);
            let data = if offset == 0 { serde_json::Value::Null } else {
                json!({"generated_at_ms":stamp, "deliveries":[{"state":"speaking","source":"codex"}]})
            };
            v.received(Action::Diagnostics, data, cx);
            cx.notify();
        }).unwrap();
        draw(&mut cx, win);
        assert_eq!(
            visual.debug_bounds("activity-unknown").is_some(),
            offset != -600
        );
        assert_eq!(
            visual.debug_bounds("activity-history").is_some(),
            offset == -600
        );
        assert_eq!(
            win.update(&mut cx, |_, w, cx| w.focused(cx)).unwrap(),
            focus
        );
    }
}

#[test]
fn activity_reads_the_runtime_and_history_together() {
    let mut v = fixture(Page::Reliability, false);
    assert_eq!(v.refresh_action(), Action::Inspect);
    assert!(v.refresh_activity(true));
    assert!(!v.refresh_activity(false));
    v.quick = true;
    assert!(!v.refresh_activity(true));
    v.quick = false;
    v.queued = Some(Action::Devices);
    assert!(!v.refresh_activity(true));
    v.queued = None;
    v.page = Page::General;
    assert!(!v.refresh_activity(true));
    v.pending = Some(Action::Diagnostics);
    assert!(!v.busy());
}

#[test]
fn missing_queue_and_worker_are_unknown_on_both_surfaces() {
    for quick in [true, false] {
        let mut v = fixture(Page::Reliability, quick);
        assert_eq!(v.queue_status(), "Empty");
        assert_eq!(v.worker_status(), "Idle");
        v.info["status"]["queue_jobs"] = serde_json::Value::Null;
        v.info["status"]["audio_worker"] = serde_json::Value::Null;
        assert_eq!(v.queue_status(), "Unknown");
        assert_eq!(v.worker_status(), "Unknown");
    }
}

#[cfg(debug_assertions)]
#[test]
fn compact_home_and_library_show_the_selected_profile_and_first_model() {
    use gpui::{VisualTestContext, px, size};
    for (page, name) in [(Page::General, "saved-codex"), (Page::Library, "model-one")] {
        let mut cx = TestAppContext::single();
        let win = cx.open_window(size(px(640.), px(440.)), move |_, _| fixture(page, false));
        draw(&mut cx, win);
        let mut visual = VisualTestContext::from_window(win.into(), &cx);
        let item = visual.debug_bounds(name).expect(name);
        assert!(
            item.right() <= px(640.) && item.bottom() <= px(440.),
            "{name} {item:?}"
        );
    }
}

#[test]
fn absent_model_paths_cannot_match_an_incomplete_voice() {
    let mut v = fixture(Page::Speech, false);
    v.profile_voices["items"] = json!([{"engine":"piper","ready":true}]);
    assert!(
        v.model_row(&json!({"tts":"system","system_voice":"Ava"}))
            .is_none()
    );
    assert!(v.model_row(&json!({"tts":"piper"})).is_none());
    assert!(
        v.model_row(&json!({"tts":"kokoro","model_path":null}))
            .is_none()
    );
}

#[cfg(debug_assertions)]
#[test]
fn saved_voices_are_visible_together_without_scrolling() {
    use gpui::{VisualTestContext, px, size};
    // Also exercise the content height left by the 62-point Windows title bar on macOS.
    let compact_height = if cfg!(windows) { 440. } else { 378. };
    for (width, height) in [(640., compact_height), (640., 440.), (824., 696.)] {
        let mut cx = TestAppContext::single();
        let win = cx.open_window(size(px(width), px(height)), |_, _| {
            let mut view = fixture(Page::General, false);
            super::installed_profiles(&mut view);
            view
        });
        draw(&mut cx, win);
        let mut visual = VisualTestContext::from_window(win.into(), &cx);
        for name in [
            "saved-codex",
            "overview-delivery-codex",
            "saved-claude",
            "overview-delivery-claude",
        ] {
            let row = visual.debug_bounds(name).expect(name);
            assert!(
                row.left() >= px(0.)
                    && row.right() <= px(width)
                    && row.top() >= px(0.)
                    && row.bottom() <= px(height),
                "{name} outside {width}×{height}: {row:?}"
            );
        }
    }
}

#[cfg(debug_assertions)]
#[test]
fn long_saved_voice_names_fit_the_overview_and_assignment_target_without_hover() {
    use gpui::{VisualTestContext, px, size};
    for (page, selector) in [
        (Page::General, "overview-voice-codex"),
        (Page::Library, "library-voice-label"),
    ] {
        let mut cx = TestAppContext::single();
        let win = cx.open_window(size(px(640.),px(440.)), move |_, _| {
            let mut v = fixture(page,false);
            v.info["current"]["output_device"] = json!("fixture-speaker");
            v.devices[0]["name"] = json!("Professional Studio Monitor with multiple channels and an unusually long interface name");
            v.info["current"]["speech_profiles"] = json!([{"agent":"codex","language":"English","pinned":true,
                "voice":{"tts":"system","system_voice":"Professional Studio Monitor · English (United Kingdom) · Extended high quality voice 2026"}}]);
            v
        });
        draw(&mut cx, win);
        let mut visual = VisualTestContext::from_window(win.into(), &cx);
        let b = visual.debug_bounds(selector).expect(selector);
        let viewport = visual.debug_bounds("active-settings-page").unwrap();
        assert!(
            b.top() >= viewport.top()
                && b.bottom() <= viewport.bottom()
                && b.left() >= viewport.left()
                && b.right() <= viewport.right(),
            "{selector} {b:?} outside visible content {viewport:?}"
        );
        if page == Page::General {
            let edit = visual.debug_bounds("overview-edit-codex").unwrap();
            assert!(
                edit.top() >= viewport.top()
                    && edit.bottom() <= b.top()
                    && edit.right() <= viewport.right(),
                "Edit {edit:?}; label {b:?}"
            );
            let out = visual.debug_bounds("saved-output").unwrap();
            assert!(
                out.size.height > px(30.)
                    && out.bottom() < b.top()
                    && out.top() >= viewport.top()
                    && out.right() <= viewport.right(),
                "{out:?}"
            );
        }
        assert!(
            b.size.height > px(30.) && b.bottom() <= px(440.) && b.right() <= px(640.),
            "{selector} {b:?}"
        );
    }
}

#[test]
fn library_target_shows_only_the_saved_voice_for_the_chosen_language() {
    let mut v = fixture(Page::Library, false);
    super::installed_profiles(&mut v);
    let codex = crate::runtime::Assistant::Codex;
    let claude = crate::runtime::Assistant::Claude;
    assert_eq!(
        v.saved_voice_label(codex),
        "English · Kokoro v1.0 · bf_emma"
    );
    assert_eq!(
        v.saved_voice_label(claude),
        "English · Piper · Vishal · High"
    );
    v.info["current"]["speech_profiles"][0]["pinned"] = false.into();
    v.info["current"]["speech_profiles"][1]["pinned"] = true.into();
    assert!(v.saved_voice_label(codex).starts_with("Turkish · "));
    assert!(!v.saved_voice_label(codex).contains("bf_emma"));
}

#[test]
fn a_missing_voice_keeps_its_identity_in_the_library_without_a_loaded_picker() {
    let mut v = fixture(Page::Library, false);
    super::installed_profiles(&mut v);
    v.profile_voices = json!({});
    let codex = crate::runtime::Assistant::Codex;
    let voice = v.saved_voice_label(codex);
    assert_eq!(voice, "English · Kokoro v1.0 · bf_emma");
    v.library.data["items"][1]["ready"] = false.into();
    let lost = v.saved_voice_label(codex);
    assert!(
        lost.contains("Unavailable") && lost.contains("bf_emma"),
        "{lost}"
    );
    v.library.data["items"][1]["bank"] = "unrelated".into();
    assert!(!v.saved_voice_label(codex).contains("Unavailable"));
}

#[cfg(debug_assertions)]
#[test]
fn quick_panel_shows_a_recovery_action_without_stale_controls() {
    use gpui::{VisualTestContext, px, size};
    for offline in [true, false] {
        let mut cx = TestAppContext::single();
        let win = cx.open_window(size(px(302.), px(390.)), |_, _| {
            let mut v = fixture(Page::General, true);
            v.info["status"]["queue_jobs"] = 2.into();
            v.inspected_ms = None;
            v.online = !offline;
            v.inspect_failed = offline;
            v
        });
        draw(&mut cx, win);
        let mut visual = VisualTestContext::from_window(win.into(), &cx);
        let note = visual
            .debug_bounds("quick-unverified")
            .expect("explain the missing status");
        let next = visual
            .debug_bounds("quick-refresh")
            .expect("visible refresh");
        assert!(note.top() < px(85.) && note.bottom() <= next.top());
        assert!(next.bottom() <= px(390.) && next.right() <= px(302.));
        for hidden in [
            "stop-active-speech",
            "quick-output",
            "switch-quick-codex",
            "snooze-controls",
        ] {
            assert!(visual.debug_bounds(hidden).is_none(), "{hidden}");
        }
    }
}

#[cfg(debug_assertions)]
#[test]
fn quick_panel_prioritizes_an_output_fix_but_keeps_stop_first() {
    use gpui::{VisualTestContext, px, size};
    let mut cx = TestAppContext::single();
    let win = cx.open_window(size(px(302.), px(390.)), |_, _| {
        let mut v = fixture(Page::General, true);
        v.info["current"]["output_device"] = json!("detached");
        v.prefs.refresh(&v.info["current"]);
        v
    });
    let mut visual = VisualTestContext::from_window(win.into(), &cx);
    for (devices, queued, action) in [
        (json!([]), 0, "saved-output-unavailable"),
        (json!([]), 1, "stop-active-speech"),
        (json!(null), 0, "saved-output"),
        (
            json!([{"id":"detached","name":"Speakers"}]),
            0,
            "saved-output",
        ),
    ] {
        win.update(&mut cx, |v, _, cx| {
            v.devices = devices;
            v.info["status"]["queue_jobs"] = queued.into();
            cx.notify();
        })
        .unwrap();
        draw(&mut cx, win);
        let b = visual.debug_bounds(action).expect(action);
        assert!(
            b.bottom() <= px(390.) && b.left() >= px(0.) && b.right() <= px(302.),
            "{action}: {b:?}"
        );
        assert_eq!(
            visual.debug_bounds("stop-active-speech").is_some(),
            queued > 0
        );
    }
}

#[cfg(debug_assertions)]
#[test]
fn sidebar_fits_at_the_size_breakpoints() {
    use gpui::{VisualTestContext, px, size};
    for (w, h) in [
        (520., 380.),
        (520., 390.),
        (640., 420.),
        (640., 424.),
        (640., 440.),
        (700., 565.),
        (720., 540.),
        (720., 600.),
        (820., 565.),
        (824., 696.),
    ] {
        let mut cx = TestAppContext::single();
        let win = cx.open_window(size(px(w), px(h)), |_, _| fixture(Page::General, false));
        draw(&mut cx, win);
        let mut visual = VisualTestContext::from_window(win.into(), &cx);
        let mut bottom = px(0.);
        for page in [
            "nav-Overview",
            "nav-Assistants",
            "nav-Voice Library",
            "nav-Activity",
            "nav-Updates",
            "nav-Settings",
        ] {
            let b = visual.debug_bounds(page).unwrap();
            assert!(
                b.top() >= bottom && b.bottom() <= px(h) && b.size.height >= px(30.),
                "{w}×{h} {page:?}: {b:?} after {bottom:?}"
            );
            bottom = b.bottom();
        }
        if let Some(b) = visual.debug_bounds("nav-version") {
            assert!(
                b.top() >= bottom && b.bottom() <= px(h),
                "{w}×{h} footer {b:?} after {bottom:?}"
            );
        }
    }
}

#[test]
fn output_readout_never_treats_an_unchecked_or_disconnected_device_as_ready() {
    let mut v = fixture(Page::General, false);
    assert_eq!(v.saved_output(), Some("System default"));
    v.info["current"]["output_device"] = json!("fixture-speaker");
    v.prefs.values["output_device"] = json!("");
    assert_eq!(v.saved_output(), Some("Speakers"));
    v.devices = json!(null);
    assert_eq!(v.saved_output(), Some("Not checked"));
    v.devices = json!([]);
    assert_eq!(v.saved_output(), None);
}

#[cfg(debug_assertions)]
#[test]
fn playback_never_promotes_a_recent_chat_to_the_live_source() {
    use gpui::{VisualTestContext, px, size};
    for quick in [false, true] {
        let mut cx = TestAppContext::single();
        let viewport = if quick {
            size(px(302.), px(390.))
        } else {
            size(px(640.), px(440.))
        };
        let win = cx.open_window(viewport, |_, _| {
            let mut v = fixture(Page::General, quick);
            v.info["status"]["speaking"] = true.into();
            v.diagnostic["deliveries"][0]["state"] = json!("speaking");
            v
        });
        draw(&mut cx, win);
        let mut visual = VisualTestContext::from_window(win.into(), &cx);
        assert!(visual.debug_bounds("playback-source-unknown").is_some());
        assert!(visual.debug_bounds("saved-output").is_some());
        win.update(&mut cx, |v, _, cx| {
            v.info["status"]["speaking"] = false.into();
            v.info["current"]["output_device"] = json!("gone");
            cx.notify();
        })
        .unwrap();
        draw(&mut cx, win);
        assert!(visual.debug_bounds("playback-source-unknown").is_none());
        assert!(visual.debug_bounds("saved-output-unavailable").is_some());
        if !quick {
            assert!(visual.debug_bounds("overview-playback").is_some());
        }
        win.update(&mut cx, |v, _, cx| {
            v.inspected_ms = None;
            cx.notify();
        })
        .unwrap();
        draw(&mut cx, win);
        assert!(visual.debug_bounds("saved-output-unavailable").is_none());
    }
}

#[test]
fn preview_waits_for_current_settings_and_a_known_disconnected_output() {
    let mut v = fixture(Page::Settings, false);
    v.info["current"]["output_device"] = json!("detached");
    v.prefs.refresh(&v.info["current"]);
    assert!(v.preview_gate().is_some_and(|s| s.contains("output")));
    v.devices = json!([{"id":"detached", "name":"Speakers"}]);
    assert_eq!(v.preview_gate(), None);
    v.inspected_ms = Some(crate::runtime::millis() - 91_000);
    assert!(v.preview_gate().is_some_and(|s| s.contains("Refresh")));
}

#[test]
fn library_assignment_opens_only_the_target_voice_draft_and_preserves_saved_overview() {
    use crate::runtime::Assistant;
    let (mut cx, win) = open(Page::Library);
    win.update(&mut cx, |v, w, cx| {
        super::installed_profiles(v);
        v.prefs.refresh(&v.info["current"]);
        let saved = v.info["current"].clone();
        let codex = v.saved_profile_summary(Assistant::Codex);
        let claude = v.saved_profile_summary(Assistant::Claude);
        assert!(codex.0.contains("Kokoro") && codex.0.contains("bf_emma"));
        assert!(codex.1.contains("Final summaries") && !codex.1.contains("Permissions"));
        assert!(claude.0.contains("Piper") && claude.0.contains("English"));
        let mut model = v.library.data["items"][1].clone();
        model["language"] = json!("Turkish");
        v.pending = Some(Action::Inspect);
        v.section = crate::ui::ProfileSection::Instructions;
        v.handle(Intent::LibraryTarget(Assistant::Claude), w, cx);
        v.handle(Intent::AssignVoice(model), w, cx);
        assert_eq!(v.page, Page::Speech, "{}", v.notice);
        assert!(!v.error, "{}", v.notice);
        assert_eq!(v.section, crate::ui::ProfileSection::Voice);
        assert_eq!(v.form(Form::Speaker)["agent"], "claude");
        assert_eq!(v.form(Form::Speaker)["language"], "Turkish");
        assert_eq!(v.form(Form::Speaker)["voice"]["tts"], "kokoro");
        assert_eq!(v.saved_profile_summary(Assistant::Claude), claude);
        assert_eq!(v.saved_profile_summary(Assistant::Codex), codex);
        assert_eq!(v.info["current"], saved);
        assert_eq!(v.prefs.values["tts"], "system");
        assert!(v.prefs.dirty());
    })
    .unwrap();
}

#[cfg(debug_assertions)]
#[test]
fn compact_setup_discloses_effects_beside_apply_even_with_an_error() {
    use gpui::{VisualTestContext, px, size};
    let mut cx = TestAppContext::single();
    let win = cx.open_window(size(px(640.), px(440.)), |_, _| {
        let mut v = fixture(Page::Review, false);
        v.info["config_exists"] = false.into();
        v.begin_setup();
        v.setup["test_voice"] = true.into();
        v.setup["start_runtime"] = true.into();
        v.message("Choose another output in Settings.", true);
        v
    });
    draw(&mut cx, win);
    let mut visual = VisualTestContext::from_window(win.into(), &cx);
    let effects = visual.debug_bounds("setup-effects").unwrap();
    let access = visual.debug_bounds("review-connection").unwrap();
    assert!(
        access.bottom() <= effects.top() && access.right() <= px(640.),
        "{access:?} {effects:?}"
    );
    let buttons = visual.debug_bounds("setup-actions").unwrap();
    assert!(effects.bottom() <= px(440.) && effects.right() <= px(640.));
    assert!(buttons.bottom() <= px(440.) && buttons.right() <= px(640.));
    assert!(effects.bottom() <= buttons.top() || effects.right() <= buttons.left());
}

#[cfg(debug_assertions)]
#[test]
fn queued_speech_can_be_stopped_before_playback_on_desktop_and_tray() {
    use gpui::{VisualTestContext, px, size};
    for (quick, width, height) in [(false, 640., 440.), (true, 302., 390.)] {
        let mut cx = TestAppContext::single();
        let win = cx.open_window(size(px(width), px(height)), move |_, _| {
            let mut v = fixture(Page::Reliability, quick);
            v.info["status"]["queue_jobs"] = 2.into();
            v
        });
        draw(&mut cx, win);
        let mut visual = VisualTestContext::from_window(win.into(), &cx);
        let stop = visual
            .debug_bounds("stop-active-speech")
            .expect("Stop speaking");
        assert!(stop.bottom() <= px(height) && stop.right() <= px(width));
        win.update(&mut cx, |v, _, cx| {
            v.info["status"]["queue_jobs"] = 0.into();
            cx.notify();
        })
        .unwrap();
        draw(&mut cx, win);
        assert!(visual.debug_bounds("stop-active-speech").is_none());
        win.update(&mut cx, |v, _, cx| {
            v.set_playback(Some(crate::playback_marker::Playback::Anonymous), cx)
        })
        .unwrap();
        draw(&mut cx, win);
        assert!(visual.debug_bounds("stop-active-speech").is_some());
    }
}

#[cfg(debug_assertions)]
#[test]
fn setup_license_review_reveals_terms_without_granting_consent_or_starting_work() {
    use gpui::{VisualTestContext, px, size};
    let mut cx = TestAppContext::single();
    let win = cx.open_window(size(px(640.), px(440.)), |_, _| {
        let mut v = fixture(Page::Review, false);
        let package = v.library.data["items"][1].clone();
        let voice = crate::runtime::model_voice(&package).unwrap();
        v.profile_voices["items"] = json!([package]);
        v.select(Form::Setup, "voice", voice);
        v
    });
    draw(&mut cx, win);
    let mut visual = VisualTestContext::from_window(win.into(), &cx);
    win.update(&mut cx, |v, w, cx| {
        assert_eq!(v.missing_model(), Some("kokoro"));
        v.handle(Intent::FinishSetup, w, cx);
        assert!(!v.accepted_license && !v.error && v.queued.is_none() && v.pending.is_none());
        assert!(
            v.keyboard
                .picker_handle(Form::Setup, "license", cx)
                .is_focused(w)
        );
    })
    .unwrap();
    draw(&mut cx, win);
    let terms = visual.debug_bounds("voice-terms").unwrap();
    let bounds = visual.debug_bounds("active-settings-page").unwrap();
    assert!(
        terms.top() >= bounds.top() && terms.bottom() <= bounds.bottom(),
        "{terms:?} {bounds:?}"
    );
}

#[test]
fn a_missing_linked_voice_cannot_play_and_tray_activity_preserves_the_open_sample() {
    let (mut cx, win) = open(Page::Speech);
    win.update(&mut cx,|v,_,cx| {
        let missing=json!({"engine":"piper","ready":false,"origin":"linked","model":"/fixture/missing.onnx"});
        v.profile_voices["items"]=json!([missing]);
        v.info["current"]["speech_profiles"]=json!([{"agent":"codex","language":"English","pinned":true,
            "voice":{"tts":"piper","piper_model_path":"/fixture/missing.onnx"}}]);
        v.prefs.refresh(&v.info["current"]);
        assert_eq!(v.saved_test_label("codex"),"View sample");
        v.review_sample(json!({"op":"preview_saved","assistant":"codex"}),cx);
        assert!(v.preview_gate().is_some_and(|msg|msg.contains("Voice Library")));
        v.open_from_tray(Page::Reliability,cx);
        v.open_from_tray(Page::Settings,cx);
        assert!(v.sample().is_some());
        assert_eq!(v.page,Page::Speech);
        assert!(v.pending.is_none() && v.queued.is_none());
    }).unwrap();
}

#[cfg(debug_assertions)]
#[test]
fn overview_prioritizes_the_control_that_can_restore_speech() {
    use gpui::VisualTestContext;
    let (mut cx, win) = open(Page::General);
    let mut visual = VisualTestContext::from_window(win.into(), &cx);
    for (key, selector) in [
        ("resume", "overview-resume"),
        ("playback", "overview-playback"),
        ("connections", "overview-connections"),
        ("listen", "overview-listen"),
    ] {
        win.update(&mut cx, |v, _, cx| {
            v.info["current"]["snooze_until_ms"] = if key == "resume" {
                (crate::runtime::millis() + 90_000).into()
            } else {
                0.into()
            };
            v.info["current"]["speech_enabled"] = (key != "playback").into();
            v.info["status"]["assistant_updates"] =
                json!({"codex":key!="connections","claude":false,"antigravity":false});
            v.info["status"]["watcher"]["stopped"] = (key == "listen").into();
            cx.notify();
        })
        .unwrap();
        draw(&mut cx, win);
        assert!(visual.debug_bounds(selector).is_some(), "{key}");
        assert!(visual.debug_bounds("overview-manage").is_none(), "{key}");
        if key == "connections" {
            assert!(visual.debug_bounds("saved-codex").is_some());
            assert!(visual.debug_bounds("overview-delivery-codex").is_none());
        }
    }
}

#[test]
fn a_valid_update_check_shows_the_check_time_without_writing_preferences() {
    let (mut cx, win) = open(Page::Updates);
    win.update(&mut cx, |v, _, cx| {
        let before = v.prefs.values.clone();
        let start = crate::runtime::millis();
        v.received(
            Action::CheckUpdate,
            json!({"latest":env!("CARGO_PKG_VERSION")}),
            cx,
        );
        assert!(v.release["checked_ms"].as_u64().unwrap() >= start);
        v.received(Action::Maintenance, json!({"release":null}), cx);
        assert!(v.release["checked_ms"].as_u64().unwrap() >= start);
        assert_eq!(v.prefs.values, before);
    })
    .unwrap();
}

#[test]
fn review_unsaved_preferences_before_start_but_never_block_stop() {
    let (mut cx, win) = open(Page::General);
    win.update(&mut cx, |v, _, cx| {
        v.info["status"]["watcher"]["stopped"] = true.into();
        v.prefs.values["speech_enabled"] = false.into();
        assert!(v.prefs.dirty());
        assert!(matches!(
            v.listener_action().1,
            Intent::Navigate(Page::Settings)
        ));
        v.pending = Some(Action::Inspect);
        v.dispatch(Action::Listen(true), cx);
        assert!(v.queued.is_none());
        v.info["status"]["watcher"]["stopped"] = false.into();
        v.info["status"]["watcher"]["ok"] = true.into();
        assert!(matches!(
            v.listener_action().1,
            Intent::Run(Action::Listen(false))
        ));
        v.dispatch(Action::Listen(false), cx);
        assert!(matches!(v.queued, Some(Action::Listen(false))));
    })
    .unwrap();
}

#[cfg(debug_assertions)]
mod connections {
    use super::*;
    use crate::{runtime::Assistant, ui::Overlay};
    use gpui::{VisualTestContext, px, size};

    fn window(registered: bool) -> (TestAppContext, WindowHandle<Desktop>) {
        let mut cx = TestAppContext::single();
        let win = cx.open_window(size(px(640.), px(440.)), move |_, _| {
            let mut v = fixture(Page::Speech, false);
            v.info["status"]["codex_hook_installed"] = registered.into();
            // Capture approvals in the queue without starting the runtime.
            v.pending = Some(Action::Inspect);
            v.integrations.refresh(&json!({
                "codex":{"registered":registered,"enabled":registered},
                "claude":{"registered":false,"enabled":false},
                "antigravity":{"registered":true,"enabled":true}
            }));
            v
        });
        VisualTestContext::from_window(win.into(), &cx).simulate_accessibility_activation();
        draw(&mut cx, win);
        (cx, win)
    }

    fn tab_to(
        cx: &mut TestAppContext,
        win: WindowHandle<Desktop>,
        key: &'static str,
        id: &str,
    ) -> String {
        let target = format!("{:?}", gpui::ElementId::Name(id.to_owned().into()));
        for _ in 0..40 {
            press(cx, win, key);
            let tree: serde_json::Value = win
                .update(cx, |_, w, _| {
                    serde_json::from_str(&w.debug_a11y_tree_json().unwrap()).unwrap()
                })
                .unwrap();
            if let Some(focus) = tree["gpui_focus"].as_str() {
                let node = &tree["nodes"][focus];
                if node["element_id"] == target {
                    return node["aria"]["label"].as_str().unwrap().to_owned();
                }
            }
        }
        panic!("Cannot reach {id} with {key}");
    }

    #[test]
    fn overview_actions_during_read_by_keyboard_keep_the_review_local() {
        for id in ["assistant-codex", "sample-codex"] {
            let (mut cx, win) = open(Page::General);
            win.update(&mut cx, |v, _, _| {
                super::super::installed_profiles(v);
                v.prefs.refresh(&v.info["current"]);
                v.pending = Some(Action::ProfileVoices);
            })
            .unwrap();
            VisualTestContext::from_window(win.into(), &cx).simulate_accessibility_activation();
            draw(&mut cx, win);
            tab_to(&mut cx, win, "tab", id);
            press(&mut cx, win, "enter");
            win.read_with(&cx, |v, _| {
                assert_eq!(v.pending, Some(Action::ProfileVoices));
                assert!(v.queued.is_none());
                if id == "sample-codex" {
                    assert_eq!(v.sample().unwrap().reviewed_source(), Some("codex"));
                } else {
                    assert_eq!(v.page, Page::Speech);
                }
            })
            .unwrap();
        }
    }

    #[test]
    fn quick_output_scrolls_slowly_only_while_hovered() {
        let mut cx = TestAppContext::single();
        let win = cx.open_window(size(px(302.), px(390.)), |_, _| {
            let mut v = fixture(Page::General, true);
            v.info["current"]["output_device"] = json!("fixture-speaker");
            v.devices[0]["name"] = json!("Professional Studio Monitor · English (United Kingdom) · Extended high quality voice 2026");
            v
        });
        let mut visual = VisualTestContext::from_window(win.into(), &cx);
        visual.simulate_accessibility_activation();
        draw(&mut cx, win);
        let clip = visual.debug_bounds("name-clip").unwrap();
        let x = visual.debug_bounds("name-line").unwrap().left();
        assert!(visual.debug_bounds("name-rest").is_some());
        visual.simulate_mouse_move(clip.center(), None, Default::default());
        draw(&mut cx, win);
        let mut advance = |ms| {
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(ms));
            draw(&mut cx, win);
            x - visual.debug_bounds("name-line").unwrap().left()
        };
        assert_eq!(advance(400), px(0.));
        let moved = advance(1100);
        assert!((px(27.)..=px(29.)).contains(&moved), "{moved:?}");
        let end = advance(60000);
        assert!(end > moved);
        assert_eq!(advance(1000), end);
        visual.simulate_mouse_move(gpui::point(px(2.), px(2.)), None, Default::default());
        draw(&mut cx, win);
        assert_eq!(visual.debug_bounds("name-line").unwrap().left(), x);
        assert!(visual.debug_bounds("name-rest").is_some());
        cx.update(|app| app.set_reduce_motion(true));
        visual.simulate_mouse_move(clip.center(), None, Default::default());
        draw(&mut cx, win);
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(2));
        draw(&mut cx, win);
        assert_eq!(visual.debug_bounds("name-line").unwrap().left(), x);
        assert!(visual.debug_bounds("name-rest").is_some());
    }

    #[test]
    fn quick_output_reveals_full_device_by_keyboard() {
        let mut cx = TestAppContext::single();
        let win = cx.open_window(size(px(302.), px(390.)), |_, _| {
            let mut v = fixture(Page::General, true);
            v.info["current"]["output_device"] = json!("fixture-speaker");
            v.devices[0]["name"] = json!("Professional Studio Monitor · English (United Kingdom) · Extended high quality voice 2026");
            v
        });
        let mut visual = VisualTestContext::from_window(win.into(), &cx);
        visual.simulate_accessibility_activation();
        draw(&mut cx, win);
        let height = visual.debug_bounds("saved-output").unwrap().size.height;
        assert_eq!(
            tab_to(&mut cx, win, "tab", "saved-output-value"),
            "Output: Professional Studio Monitor · English (United Kingdom) · Extended high quality voice 2026"
        );
        assert!(visual.debug_bounds("saved-output").unwrap().size.height > height);
        assert!(visual.debug_bounds("tray-actions").unwrap().bottom() <= px(390.));
        press(&mut cx, win, "tab");
        assert_eq!(
            visual.debug_bounds("saved-output").unwrap().size.height,
            height
        );
    }

    #[test]
    fn codex_review_discloses_both_effects_and_requires_explicit_approval() {
        for (registered, operation, effect) in
            [(false, "Register", "turn on"), (true, "Remove", "turn off")]
        {
            let (mut cx, win) = window(registered);
            if registered {
                tab_to(&mut cx, win, "tab", "connection-details-codex");
                press(&mut cx, win, "enter");
            }
            let expected = Action::Connect(Assistant::Codex, !registered);
            for exit in ["escape", "enter", "tab"] {
                tab_to(&mut cx, win, "tab", "connect-codex");
                press(&mut cx, win, "enter");
                win.read_with(&cx, |v, _| {
                    let Some(Overlay::Confirm(title, text, action)) = &v.overlay else {
                        panic!("missing review")
                    };
                    assert!(
                        title.contains("Codex")
                            && text.contains(operation)
                            && text.contains("/hooks"),
                        "{text}"
                    );
                    assert!(
                        text.contains(effect) && text.contains("spoken updates"),
                        "{text}"
                    );
                    assert_eq!(action, &expected);
                    assert!(v.queued.is_none());
                })
                .unwrap();
                press(&mut cx, win, exit);
                if exit == "tab" {
                    press(&mut cx, win, "enter");
                }
                win.read_with(&cx, |v, _| {
                    assert!(v.overlay.is_none());
                    assert_eq!(v.queued.as_ref(), (exit == "tab").then_some(&expected));
                    assert!(!v.integrations.dirty());
                })
                .unwrap();
            }
        }
    }

    #[test]
    fn assistant_tabs_keep_speech_and_connection_controls_scoped() {
        let (mut cx, win) = window(true);
        for agent in [Assistant::Codex, Assistant::Claude, Assistant::Antigravity] {
            let id = agent.id();
            tab_to(&mut cx, win, "tab", &format!("tab-{id}"));
            press(&mut cx, win, "enter");
            win.read_with(&cx, |v, _| {
                assert_eq!(v.assistant(), agent);
                assert!(!v.prefs.dirty());
                assert!(v.queued.is_none());
            })
            .unwrap();
            for control in [
                format!("switch-integration_{id}_enabled"),
                format!("connection-details-{id}"),
            ] {
                assert!(
                    tab_to(&mut cx, win, "tab", &control).contains(agent.label()),
                    "{control}"
                );
            }
            press(&mut cx, win, "enter");
            assert!(
                win.read_with(&cx, |v, _| v.connection_details == Some(agent))
                    .unwrap()
            );
            assert!(tab_to(&mut cx, win, "tab", &format!("connect-{id}")).contains(agent.label()));
            tab_to(
                &mut cx,
                win,
                "shift-tab",
                &format!("connection-details-{id}"),
            );
            press(&mut cx, win, "enter");
        }
    }

    #[test]
    fn keyboard_keeps_the_section_when_comparing_assistants() {
        let (mut cx, win) = window(true);
        for (target, section, agent) in [
            (
                "section-style",
                crate::ui::ProfileSection::Style,
                Assistant::Codex,
            ),
            (
                "tab-claude",
                crate::ui::ProfileSection::Style,
                Assistant::Claude,
            ),
            (
                "section-events",
                crate::ui::ProfileSection::Events,
                Assistant::Claude,
            ),
            (
                "tab-codex",
                crate::ui::ProfileSection::Events,
                Assistant::Codex,
            ),
        ] {
            tab_to(&mut cx, win, "tab", target);
            press(&mut cx, win, "enter");
            win.read_with(&cx, |v, _| {
                assert_eq!(v.section, section);
                assert_eq!(v.assistant(), agent);
                assert!(!v.prefs.dirty());
            })
            .unwrap();
        }
    }

    #[test]
    fn muted_assistant_toggle_only_stages_the_selected_switch() {
        let (mut cx, win) = window(true);
        tab_to(&mut cx, win, "tab", "switch-integration_codex_enabled");
        press(&mut cx, win, "enter");
        win.read_with(&cx, |v, _| {
            assert_eq!(v.prefs.values["integration_codex_enabled"], false);
            assert_eq!(v.pending_scope(), ["Codex"]);
            assert!(v.queued.is_none());
        })
        .unwrap();
    }
}

#[cfg(debug_assertions)]
#[test]
fn overview_calls_out_hook_errors_and_separates_each_saved_preview() {
    use gpui::{VisualTestContext, px, size};
    let mut cx = TestAppContext::single();
    let win = cx.open_window(size(px(640.), px(440.)), |_, _| {
        let mut v = fixture(Page::General, false);
        super::installed_profiles(&mut v);
        v.hook_review = json!({"session":"untrusted"});
        v
    });
    draw(&mut cx, win);
    let mut visual = VisualTestContext::from_window(win.into(), &cx);
    for [voice, status, edit, sample] in [
        [
            "overview-voice-codex",
            "overview-delivery-codex",
            "overview-edit-codex",
            "sample-codex",
        ],
        [
            "overview-voice-claude",
            "overview-delivery-claude",
            "overview-edit-claude",
            "sample-claude",
        ],
    ] {
        let [voice, status, edit, sample] =
            [voice, status, edit, sample].map(|key| visual.debug_bounds(key).unwrap());
        assert!(edit.bottom() <= voice.top() && sample.bottom() <= voice.top());
        assert!(voice.bottom() < status.top());
    }
    for item in ["attention-needed", "sample-codex", "sample-claude"] {
        let b = visual.debug_bounds(item).expect(item);
        assert!(
            b.bottom() <= px(440.) && b.right() <= px(640.),
            "{item}: {b:?}"
        );
    }
}

#[cfg(debug_assertions)]
#[test]
fn first_screen_exposes_listening_choice_above_footer() {
    use gpui::{VisualTestContext, px, size};
    let mut cx = TestAppContext::single();
    let win = cx.open_window(
        size(px(640.), px(if cfg!(windows) { 440. } else { 390. })),
        |_, _| fixture(Page::Setup, false),
    );
    draw(&mut cx, win);
    let mut visual = VisualTestContext::from_window(win.into(), &cx);
    let toggle = visual.debug_bounds("setup-listening").unwrap();
    let preview = visual.debug_bounds("setup-preview-choice").unwrap();
    assert!(
        preview.bottom() <= visual.debug_bounds("setup-footer").unwrap().top(),
        "{preview:?}"
    );
    assert!(toggle.bottom() <= visual.debug_bounds("setup-footer").unwrap().top());
}

#[cfg(debug_assertions)]
#[test]
fn speaker_changes_without_an_idle_gap_follow_the_worker_only() {
    use crate::playback_marker::Playback;
    use gpui::{VisualTestContext, px, size};
    for quick in [false, true] {
        let mut cx = TestAppContext::single();
        let win = cx.open_window(
            if quick {
                size(px(302.), px(390.))
            } else {
                size(px(640.), px(440.))
            },
            move |_, _| {
                let mut v = fixture(Page::General, quick);
                super::installed_profiles(&mut v);
                v
            },
        );
        for source in [Some("Codex"), Some("Claude Code"), None] {
            let active = source.map_or(Playback::Anonymous, |name| {
                Playback::Chat(name, *b"123456789abc")
            });
            win.update(&mut cx, |v, _, cx| v.set_playback(Some(active), cx))
                .unwrap();
            let color = win.read_with(&cx, |d, _| d.speaker_ink(false)).unwrap();
            assert_eq!(
                color,
                match source {
                    Some("Codex") => 0x99e0ff,
                    Some("Claude Code") => 0xffbe92,
                    _ => crate::ui::signal::BRIGHT,
                }
            );
            draw(&mut cx, win);
            let mut visual = VisualTestContext::from_window(win.into(), &cx);
            assert_eq!(
                visual.debug_bounds("playback-source-live").is_some(),
                source.is_some()
            );
            assert_eq!(
                visual.debug_bounds("playback-source-unknown").is_some(),
                source.is_none()
            );
            if !quick {
                for (id, name) in [
                    ("playing-codex", "Codex"),
                    ("playing-claude", "Claude Code"),
                ] {
                    assert_eq!(
                        visual.debug_bounds(id).is_some(),
                        source == Some(name),
                        "{id}"
                    );
                }
            }
        }
        win.update(&mut cx, |v, _, cx| v.set_playback(None, cx))
            .unwrap();
        draw(&mut cx, win);
        let mut visual = VisualTestContext::from_window(win.into(), &cx);
        assert!(
            visual.debug_bounds("playback-source-live").is_none()
                && visual.debug_bounds("playback-source-unknown").is_none()
        );
    }
}

#[cfg(debug_assertions)]
#[test]
fn overview_click_reviews_only_the_chosen_assistant_without_queuing_audio() {
    use gpui::{VisualTestContext, px, size};
    for (name, expected) in [("sample-codex", "codex"), ("sample-claude", "claude")] {
        let mut cx = TestAppContext::single();
        let win = cx.open_window(size(px(640.), px(440.)), |_, _| {
            let mut v = fixture(Page::General, false);
            super::installed_profiles(&mut v);
            v
        });
        draw(&mut cx, win);
        let before = win
            .read_with(&cx, |v, _| v.info["current"].clone())
            .unwrap();
        let mut visual = VisualTestContext::from_window(win.into(), &cx);
        let button = visual.debug_bounds(name).expect(name);
        visual.simulate_click(button.center(), Default::default());
        draw(&mut cx, win);
        win.read_with(&cx, |v, _| {
            assert_eq!(v.sample().unwrap().reviewed_source(), Some(expected));
            assert!(v.queued.is_none());
            assert_eq!(v.info["current"], before);
        })
        .unwrap();
    }
}

#[cfg(debug_assertions)]
#[test]
fn window_buttons_fit_before_navigation_and_never_cover_quick_controls() {
    use gpui::{VisualTestContext, px, size};
    for (w, h, quick) in [(640., 440., false), (824., 696., false), (302., 390., true)] {
        let mut cx = TestAppContext::single();
        let win = cx.open_window(size(px(w), px(h)), move |_, _| {
            fixture(Page::General, quick)
        });
        draw(&mut cx, win);
        let mut visual = VisualTestContext::from_window(win.into(), &cx);
        let mut right = px(0.);
        for id in ["caption-close", "caption-minimize", "caption-zoom"] {
            let item = visual.debug_bounds(id);
            if quick {
                assert!(item.is_none());
                continue;
            }
            let rect = item.expect(id);
            assert!(
                rect.left() >= right && rect.size.width >= px(24.) && rect.size.height >= px(24.)
            );
            assert!(rect.bottom() <= visual.debug_bounds("jarvis-brand-mark").unwrap().top());
            right = rect.right();
        }
        assert!(right <= px(100.));
    }
}

#[cfg(debug_assertions)]
#[test]
fn consistency_preview_across_saved_and_library_voices_respects_speech_gate() {
    use gpui::{VisualTestContext, px, size};
    for (page, id) in [
        (Page::Library, "library-sample-one"),
        (Page::General, "sample-codex"),
    ] {
        for enabled in [false, true] {
            let mut cx = TestAppContext::single();
            let win = cx.open_window(size(px(640.), px(440.)), move |_, _| {
                let mut v = fixture(page, false);
                super::installed_profiles(&mut v);
                v.info["current"]["speech_enabled"] = json!(enabled);
                v.prefs.refresh(&v.info["current"]);
                v
            });
            draw(&mut cx, win);
            let mut visual = VisualTestContext::from_window(win.into(), &cx);
            let action = visual.debug_bounds(id).expect(id);
            assert!(action.bottom() <= px(440.) && action.right() <= px(640.));
            visual.simulate_click(action.center(), Default::default());
            draw(&mut cx, win);
            win.read_with(&cx, |v, _| {
                assert!(v.sample().is_some() && v.queued.is_none() && v.pending.is_none());
                assert_eq!(v.preview_gate().is_none(), enabled);
            })
            .unwrap();
            let mut visual = VisualTestContext::from_window(win.into(), &cx);
            assert_eq!(visual.debug_bounds("play-sample").is_some(), enabled);
            press(&mut cx, win, "escape");
            win.read_with(&cx, |v, _| {
                assert!(v.sample().is_none() && v.page == page && v.queued.is_none())
            })
            .unwrap();
        }
    }
}

#[cfg(debug_assertions)]
#[test]
fn consistency_detail_pages_start_with_a_return_action() {
    use gpui::{VisualTestContext, px, size};
    for page in [Page::Storage, Page::Models] {
        let mut cx = TestAppContext::single();
        let win = cx.open_window(size(px(640.), px(440.)), move |_, _| fixture(page, false));
        draw(&mut cx, win);
        let mut visual = VisualTestContext::from_window(win.into(), &cx);
        let back = visual.debug_bounds("detail-back").unwrap();
        let viewport = visual.debug_bounds("active-settings-page").unwrap();
        assert!(back.top() >= viewport.top() && back.bottom() <= viewport.top() + px(42.));
    }
}

#[cfg(debug_assertions)]
mod ux12 {
    use super::*;
    use gpui::{VisualTestContext, px, size};
    fn screen(page: Page, width: f32, quick: bool) -> (TestAppContext, WindowHandle<Desktop>) {
        let mut c = TestAppContext::single();
        let w = c.open_window(
            size(px(width), px(if quick { 390. } else { 440. })),
            move |_, _| {
                let mut v = fixture(page, quick);
                super::super::installed_profiles(&mut v);
                v.prefs.refresh(&v.info["current"]);
                v
            },
        );
        draw(&mut c, w);
        (c, w)
    }
    fn tree(c: &mut TestAppContext, w: WindowHandle<Desktop>) -> serde_json::Value {
        draw(c, w);
        let raw = c
            .update_window(w.into(), |_, win, _| win.debug_a11y_tree_json().unwrap())
            .unwrap();
        serde_json::from_str(&raw).unwrap()
    }
    #[test]
    fn volume_exposes_current_value() {
        let (mut c, w) = screen(Page::Advanced, 640., false);
        w.update(&mut c, |v, _, cx| {
            v.manual_options = true;
            cx.notify();
        })
        .unwrap();
        VisualTestContext::from_window(w.into(), &c).simulate_accessibility_activation();
        for level in [70, 75] {
            if level == 75 {
                w.update(&mut c, |v, _, cx| {
                    v.select(Form::Settings, "volume_percent", json!(level));
                    cx.notify();
                })
                .unwrap();
            }
            let data = tree(&mut c, w);
            assert!(
                data["nodes"]
                    .as_object()
                    .unwrap()
                    .values()
                    .any(|n| n["aria"]["label"] == "Default volume"
                        && n["aria"]["value"] == format!("{level}%"))
            );
        }
    }
    #[test]
    fn current_speaker_has_the_visible_short_identity_only() {
        for quick in [true, false] {
            let (mut c, w) = screen(Page::General, if quick { 302. } else { 640. }, quick);
            VisualTestContext::from_window(w.into(), &c).simulate_accessibility_activation();
            for name in ["Codex", "Claude Code"] {
                w.update(&mut c, |v, _, cx| {
                    v.set_playback(
                        Some(crate::playback_marker::Playback::Chat(
                            name,
                            *b"123456789abc",
                        )),
                        cx,
                    )
                })
                .unwrap();
                let data = tree(&mut c, w);
                let labels = data["nodes"]
                    .as_object()
                    .unwrap()
                    .values()
                    .filter_map(|n| n["aria"]["label"].as_str())
                    .filter(|s| s.contains("123456"))
                    .collect::<Vec<_>>();
                assert_eq!(labels.len(), 1);
                assert!(labels[0].contains(name));
                assert_eq!(labels[0].contains("789abc"), !quick);
            }
            w.update(&mut c, |v, _, cx| v.set_playback(None, cx))
                .unwrap();
            assert!(!tree(&mut c, w).to_string().contains("123456789abc"));
        }
    }
    #[test]
    fn activity_first_load_has_no_moving_storage_action() {
        let (mut c, w) = screen(Page::Reliability, 640., false);
        let mut vis = VisualTestContext::from_window(w.into(), &c);
        vis.simulate_accessibility_activation();
        let diag = w
            .update(&mut c, |v, _, cx| {
                v.pending = Some(Action::Inspect);
                cx.notify();
                v.diagnostic.take()
            })
            .unwrap();
        assert!(!tree(&mut c, w).to_string().contains("Review storage"));
        w.update(&mut c, |v, _, cx| {
            v.pending = None;
            v.diagnostic = diag;
            cx.notify()
        })
        .unwrap();
        assert!(tree(&mut c, w).to_string().contains("Review storage"));
    }
    #[test]
    fn narrow_views_keep_model_and_sample_inside_content() {
        for (page, label, button) in [
            (Page::General, "overview-voice-codex", "sample-codex"),
            (Page::Library, "library-voice-label", "library-sample-one"),
        ] {
            let (c, w) = screen(page, 320., false);
            let mut vis = VisualTestContext::from_window(w.into(), &c);
            for id in [label, button] {
                let b = vis.debug_bounds(id).expect(id);
                assert!(
                    b.size.width > px(30.) && b.left() >= px(0.) && b.right() <= px(320.),
                    "{id} {b:?}"
                );
            }
        }
    }
    #[test]
    fn filtered_list() {
        let (mut c, w) = screen(Page::Library, 640., false);
        w.update(&mut c, |v, _, cx| {
            let mut m = v.library.data["items"][0].clone();
            let mut a = vec![v.library.data["items"][1].clone()];
            for i in 0..25 {
                m["id"] = json!(format!("long-{i}"));
                m["name"] = json!(format!("Model {i}"));
                a.push(m.clone());
            }
            v.library.data["items"] = json!(a);
            v.library.filter = json!({"engine":"piper"});
            v.library.show_filters = true;
            cx.notify();
        })
        .unwrap();
        draw(&mut c, w);
        for _ in 0..4 {
            press(&mut c, w, "pagedown");
        }
        let pos = w
            .read_with(&c, |v, _| v.keyboard.content.offset().y)
            .unwrap();
        assert!(pos < px(-100.));
        w.update(&mut c, |v, _, cx| {
            let m = v.library.data["items"][8].clone();
            v.library_received(
                Action::Library(json!({"op":"options","id":m["id"]})),
                json!({"row":m,"options":{}}),
                cx,
            );
            cx.notify();
        })
        .unwrap();
        draw(&mut c, w);
        draw(&mut c, w);
        let detail = w
            .read_with(&c, |v, _| v.keyboard.content.offset().y)
            .unwrap();
        w.update(&mut c, |v, win, cx| v.handle(Intent::LibraryBack, win, cx))
            .unwrap();
        draw(&mut c, w);
        w.read_with(&c, |v, _| {
            assert_eq!(detail, px(0.));
            assert!(v.library.show_filters && v.library.rows().count() == 25);
            assert_eq!(v.keyboard.content.offset().y, pos);
        })
        .unwrap();
    }
}

mod ux13 {
    use super::*;
    use gpui::{VisualTestContext, px, size};
    fn tree(cx: &mut TestAppContext, w: WindowHandle<Desktop>) -> serde_json::Value {
        draw(cx, w);
        let raw = cx
            .update_window(w.into(), |_, win, _| win.debug_a11y_tree_json().unwrap())
            .unwrap();
        serde_json::from_str(&raw).unwrap()
    }
    fn current(d: &serde_json::Value) -> &str {
        d["nodes"][d["gpui_focus"].as_str().unwrap()]["aria"]["label"]
            .as_str()
            .unwrap_or("")
    }
    #[test]
    fn voice_controls_have_one_clear_scope() {
        for (page, quick, present, absent) in [
            (Page::General, true, "Mute all", "Attention alerts"),
            (
                Page::General,
                false,
                "Edit voice and events for Codex",
                "Test manual voice",
            ),
            (Page::Settings, false, "Appearance", "Audio enabled"),
            (Page::Sound, false, "Audio enabled", "Attention alerts"),
            (Page::Speech, false, "Voice Library", "Download voices"),
            (
                Page::Speech,
                false,
                "Final summaries",
                "Default request alerts",
            ),
            (Page::Speech, false, "Announce project", "Check approval"),
        ] {
            let mut cx = TestAppContext::single();
            let win = cx.open_window(size(px(824.), px(696.)), move |_, _| {
                let mut v = fixture(page, quick);
                super::super::installed_profiles(&mut v);
                v.prefs.refresh(&v.info["current"]);
                if present == "Final summaries" {
                    v.section = crate::ui::ProfileSection::Events;
                }
                v
            });
            VisualTestContext::from_window(win.into(), &cx).simulate_accessibility_activation();
            let data = tree(&mut cx, win);
            let labels = data["nodes"]
                .as_object()
                .unwrap()
                .values()
                .filter_map(|node| node["aria"]["label"].as_str())
                .collect::<Vec<_>>();
            assert!(
                labels.iter().any(|l| l.contains(present)),
                "{page:?} missing {present}"
            );
            assert!(
                !labels.iter().any(|l| l.contains(absent)),
                "{page:?} repeated {absent}"
            );
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn ducking_requires_confirmation_from_the_sound_page() {
        use crate::ducking::Stage;
        let mut cx = TestAppContext::single();
        let w = cx.open_window(size(px(640.), px(440.)), |_, _| {
            let mut v = fixture(Page::Sound, false);
            v.info["runtime_dir"] = json!("/test/ducking");
            v
        });
        VisualTestContext::from_window(w.into(), &cx).simulate_accessibility_activation();
        draw(&mut cx, w);
        press(&mut cx, w, "f6");
        for _ in 0..8 {
            if current(&tree(&mut cx, w)) == "Audio ducking" {
                break;
            }
            press(&mut cx, w, "tab");
        }
        assert_eq!(current(&tree(&mut cx, w)), "Audio ducking");
        press(&mut cx, w, "space");
        let stage = |cx: &TestAppContext| w.read_with(cx, |v, _| v.ducking.stage).unwrap();
        assert_eq!(stage(&cx), Stage::Review);
        press(&mut cx, w, "tab");
        assert_eq!(current(&tree(&mut cx, w)), "Enable ducking");
        press(&mut cx, w, "tab");
        assert_eq!(current(&tree(&mut cx, w)), "Cancel");
        press(&mut cx, w, "enter");
        assert_eq!(stage(&cx), Stage::Off);
        w.update(&mut cx, |v, win, cx| {
            v.handle(Intent::Ducking, win, cx);
            v.handle(Intent::ConfirmDucking, win, cx);
            assert_eq!(v.ducking.stage, Stage::Starting);
            assert!(v.ducking.poll());
            assert_eq!(v.ducking.stage, Stage::Unavailable);
            assert!(v.ducking.requested());
            v.handle(Intent::Ducking, win, cx);
            assert!(!v.ducking.requested());
            assert_eq!(v.ducking.stage, Stage::Off);
        })
        .unwrap();
    }

    #[test]
    fn bypass_sidebar_reaches_content_and_respects_modal() {
        let (mut cx, w) = open(Page::Sound);
        VisualTestContext::from_window(w.into(), &cx).simulate_accessibility_activation();
        draw(&mut cx, w);
        press(&mut cx, w, "f6");
        assert_eq!(current(&tree(&mut cx, w)), "Audio enabled");
        press(&mut cx, w, "tab");
        assert!(current(&tree(&mut cx, w)).starts_with("Output device"));
        press(&mut cx, w, "enter");
        let before = tree(&mut cx, w);
        assert!(before.to_string().contains("ListBox"));
        press(&mut cx, w, "f6");
        assert_eq!(current(&tree(&mut cx, w)), current(&before));
        press(&mut cx, w, "escape");
        assert!(current(&tree(&mut cx, w)).starts_with("Output device"));
        press(&mut cx, w, "shift-f6");
        assert_eq!(current(&tree(&mut cx, w)), "Back to Overview");
    }
    #[test]
    fn page_title_and_live_feedback_preserve_focus() {
        for quick in [false, true] {
            let mut cx = TestAppContext::single();
            let w = cx.open_window(
                size(px(if quick { 302. } else { 640. }), px(440.)),
                move |_, _| fixture(Page::General, quick),
            );
            VisualTestContext::from_window(w.into(), &cx).simulate_accessibility_activation();
            draw(&mut cx, w);
            press(&mut cx, w, "tab");
            let d = tree(&mut cx, w);
            let title = if quick { "Quick controls" } else { "Overview" };
            assert_eq!(d["frame"]["window_title"], format!("{title} — Jarvis Line"));
            for (message, error) in [
                ("Checking settings", false),
                ("Failed to check", true),
                ("Settings saved", false),
            ] {
                w.update(&mut cx, |v, _, cx| {
                    v.message(message, error);
                    cx.notify()
                })
                .unwrap();
                let after = tree(&mut cx, w);
                assert_eq!(current(&after), current(&d));
                let nodes = after["nodes"]
                    .as_object()
                    .unwrap()
                    .values()
                    .filter(|n| n["aria"]["label"] == message)
                    .collect::<Vec<_>>();
                assert_eq!(nodes.len(), 1);
                assert_eq!(
                    nodes[0]["aria"]["role"],
                    if error { "Alert" } else { "Status" }
                );
                assert_eq!(nodes[0]["aria"]["value"], message);
            }
        }
    }
    #[test]
    fn automatic_error_feedback_does_not_repeat_runtime_details() {
        let (mut c, w) = open(Page::Reliability);
        VisualTestContext::from_window(w.into(), &c).simulate_accessibility_activation();
        w.update(&mut c, |v, _, cx| {
            v.message("private-fixture".to_string(), true);
            cx.notify()
        })
        .unwrap();
        let d = tree(&mut c, w);
        let alert = d["nodes"]
            .as_object()
            .unwrap()
            .values()
            .find(|n| n["aria"]["role"] == "Alert")
            .unwrap();
        assert_eq!(
            alert["aria"]["value"],
            "Request failed. Review the error in Settings."
        );
        assert!(!alert.to_string().contains("private-fixture"));
    }
    #[test]
    fn approval_recheck_explains_where_to_review_without_granting_access() {
        let (mut c, w) = open(Page::General);
        VisualTestContext::from_window(w.into(), &c).simulate_accessibility_activation();
        for state in ["untrusted", "modified", "disabled"] {
            w.update(&mut c, |v, _, cx| {
                super::super::installed_profiles(v);
                v.hook_review = json!({"session":state});
                cx.notify();
            })
            .unwrap();
            let d = tree(&mut c, w);
            assert!(d["nodes"].as_object().unwrap().values().any(|n| {
                n["aria"]["label"].as_str().is_some_and(|s| {
                    s.contains("Check again")
                        && s.contains("/hooks in Codex")
                        && s.contains("trust")
                })
            }));
            w.read_with(&c, |v, _| {
                assert!(
                    v.pending.is_none() && v.queued.is_none() && v.hook_review["session"] == state
                )
            })
            .unwrap();
        }
    }

    #[test]
    fn attention_names_the_affected_assistant_and_current_blocker() {
        let mut v = fixture(Page::General, false);
        super::super::installed_profiles(&mut v);
        assert_eq!(v.attention(), None, "no event yet is not an error");
        v.info["status"]["claude_hook_error"] = true.into();
        v.hook_review = json!({"session":"untrusted"});
        assert_eq!(
            v.attention().as_deref(),
            Some("Codex · Approval needed  +1")
        );
        v.info["status"]["assistant_updates"]["claude"] = false.into();
        v.info["status"]["claude_hook_error"] = false.into();
        assert_eq!(v.attention().as_deref(), Some("Codex · Approval needed"));
        v.hook_review = json!({"session":"trusted"});
        assert_eq!(v.attention(), None);
        let mut panel = fixture(Page::General, true);
        panel.info = v.info.clone();
        panel.sync_panel_context(&v);
        assert_eq!(panel.attention(), v.attention());
        v.info["status"]["assistant_updates"]["claude"] = true.into();
        v.info["status"]["speech_hooks"]["codex"] = json!({"current_session":true,"outcome":"completed","outcome_ms":crate::runtime::millis()-1});
        v.info["status"]["speech_hooks"]["claude"] = json!({"current_session":true,"outcome":"device_unavailable","outcome_ms":crate::runtime::millis()-1});
        assert_eq!(v.attention().as_deref(), Some("Claude Code · Check output"));
        v.info["status"]["assistant_updates"]["claude"] = false.into();
        assert_eq!(v.attention(), None);
    }

    #[test]
    fn first_reply_exercise_requires_an_eligible_chat_and_never_plays_a_sample() {
        let (mut c, w) = open(Page::Complete);
        let mut visual = VisualTestContext::from_window(w.into(), &c);
        for (trust, speech, observed, result, show) in [
            ("untrusted", true, false, "", false),
            ("trusted", false, false, "", false),
            ("trusted", true, false, "", true),
            ("trusted", true, true, "", true),
            ("trusted", true, true, "failed", false),
            ("trusted", true, true, "completed", false),
        ] {
            w.update(&mut c, |v, _, cx| {
                v.setup["agent_target"] = "codex".into();
                v.setup["instruction_mode"] = "automatic".into();
                v.hook_review = json!({"session": trust});
                v.info["current"]["speech_enabled"] = speech.into();
                v.info["status"]["speech_hooks"]["codex"] = json!({
                    "current_session": observed,
                    "outcome": result,
                    "outcome_ms": crate::runtime::millis() - 100
                });
                cx.notify();
            })
            .unwrap();
            draw(&mut c, w);
            assert_eq!(
                visual.debug_bounds("setup-first-reply").is_some(),
                show,
                "{trust}, {speech}, {observed}, {result}"
            );
            w.read_with(&c, |v, _| {
                assert!(v.pending.is_none() && v.queued.is_none() && v.sample().is_none())
            })
            .unwrap();
        }
    }

    #[test]
    fn legacy_global_mute_has_one_reversible_control() {
        for enabled in [true, false] {
            let mut v = fixture(Page::Settings, false);
            v.info["current"]["speech_enabled"] = enabled.into();
            v.info["current"]["speak_mode"] = "off".into();
            v.prefs.refresh(&v.info["current"]);
            assert!(v.speech_off());
            assert!(
                v.readiness_copy(crate::ui::Readiness::SpeechOff)
                    .1
                    .contains("Audio enabled")
            );
            v.select(Form::Settings, "speech_enabled", json!(true));
            assert_eq!(v.prefs.values["speak_mode"], "final_only");
            assert_eq!(v.prefs.values["speech_enabled"], true);
            assert_eq!(v.prefs.values["integration_claude_enabled"], false);
            v.select(Form::Settings, "speech_enabled", json!(false));
            assert!(!v.prefs.dirty());
        }
    }

    #[test]
    fn approval_button_waits_for_the_read_to_finish() {
        let (mut cx, win) = open(Page::General);
        VisualTestContext::from_window(win.into(), &cx).simulate_accessibility_activation();
        for loading in [true, false] {
            win.update(&mut cx, |v, _, cx| {
                super::super::installed_profiles(v);
                v.hook_review = json!({"session":"untrusted"});
                v.pending = loading.then_some(Action::ProfileVoices);
                cx.notify()
            })
            .unwrap();
            let d = tree(&mut cx, win);
            let button = d["nodes"].as_object().unwrap().values().any(|n| {
                n["aria"]["role"] == "Button"
                    && n["aria"]["label"]
                        .as_str()
                        .is_some_and(|s| s.contains("Check again"))
            });
            assert_eq!(button, !loading);
        }
    }

    #[test]
    fn approval_prompt_does_not_return_when_delivery_evidence_expires() {
        for page in [Page::General, Page::Speech] {
            let (mut c, w) = open(page);
            VisualTestContext::from_window(w.into(), &c).simulate_accessibility_activation();
            for receipt in [
                json!({"current_session":true}),
                json!({}),
                json!({"current_session":true}),
                json!({}),
            ] {
                w.update(&mut c, |v, _, cx| {
                    super::super::installed_profiles(v);
                    v.info["status"]["speech_hooks"]["codex"] = receipt;
                    v.prefs.refresh(&v.info["current"]);
                    cx.notify()
                })
                .unwrap();
                let d = tree(&mut c, w).to_string();
                assert!(
                    !d.contains("Check approval") && !d.contains("Approval needed"),
                    "{page:?}"
                );
            }
            if page == Page::Speech {
                w.update(&mut c, |v, _, cx| {
                    v.connection_details = Some(crate::runtime::Assistant::Codex);
                    cx.notify()
                })
                .unwrap();
                assert!(tree(&mut c, w).to_string().contains("Check approval"));
            }
        }
    }
}

#[test]
fn volume_bar_steps_and_cancel_keep_the_same_draft_semantics() {
    use gpui::{MouseButton, VisualTestContext, point, px, size};
    let mut c = TestAppContext::single();
    let w = c.open_window(size(px(824.), px(696.)), |_, _| {
        fixture(Page::Advanced, false)
    });
    draw(&mut c, w);
    w.update(&mut c, |v, win, cx| v.handle(Intent::ToggleManual, win, cx))
        .unwrap();
    draw(&mut c, w);
    let mut v = VisualTestContext::from_window(w.into(), &c);
    let b = v.debug_bounds("meter-volume_percent").unwrap();
    let at = |i: usize| point(b.left() + px(6. * i as f32 + 2.), b.center().y);
    for i in 0..20 {
        v.simulate_click(at(i), Default::default());
        draw(&mut c, w);
        w.read_with(&c, |s, _| {
            assert_eq!(s.prefs.values["volume_percent"], (i + 1) * 5);
            assert!(s.queued.is_none() && s.pending.is_none());
        })
        .unwrap();
    }
    for end in [at(3), point(px(1.), px(1.))] {
        v.simulate_mouse_down(at(0), MouseButton::Left, Default::default());
        v.simulate_mouse_move(end, Some(MouseButton::Left), Default::default());
        v.simulate_mouse_up(end, MouseButton::Left, Default::default());
        draw(&mut c, w);
        w.read_with(&c, |s, _| assert_eq!(s.prefs.values["volume_percent"], 100))
            .unwrap();
    }
}

#[test]
fn assistant_selection_is_immediate_and_motion_can_reverse() {
    use gpui::{VisualTestContext, px, size};
    use std::time::Duration;
    for (page, width) in [(Page::Speech, 824.), (Page::Library, 640.)] {
        let mut cx = TestAppContext::single();
        let w = cx.open_window(size(px(width), px(440.)), move |_, _| {
            let mut view = fixture(page, false);
            super::installed_profiles(&mut view);
            view
        });
        draw(&mut cx, w);
        let mut visual = VisualTestContext::from_window(w.into(), &cx);
        let click = |id: &'static str, cx: &mut TestAppContext, v: &mut VisualTestContext| {
            let point = v.debug_bounds(id).expect(id).center();
            v.simulate_click(point, Default::default());
            draw(cx, w);
        };
        let position = |cx: &TestAppContext| {
            w.read_with(cx, |d, _| d.glide.as_ref().map(|g| g.position))
                .unwrap()
        };
        click("tab-claude", &mut cx, &mut visual);
        assert_eq!(
            w.read_with(&cx, |d, _| d.assistant().id()).unwrap(),
            "claude"
        );
        assert_eq!(position(&cx), Some(0.));
        cx.executor().advance_clock(Duration::from_millis(50));
        draw(&mut cx, w);
        let mid = position(&cx).unwrap();
        assert!(0. < mid && mid < 1.);
        click("tab-codex", &mut cx, &mut visual);
        assert_eq!(position(&cx), Some(mid));
        cx.executor().advance_clock(Duration::from_millis(200));
        draw(&mut cx, w);
        assert!(position(&cx).is_none());
        cx.update(|app| app.set_reduce_motion(true));
        click("tab-claude", &mut cx, &mut visual);
        assert!(position(&cx).is_none());
        assert_eq!(
            w.read_with(&cx, |d, _| d.assistant().id()).unwrap(),
            "claude"
        );
    }
}

#[test]
fn glass_motion_tracks_real_clicks_and_stops() {
    use gpui::{VisualTestContext, WindowVisibility, px, size};
    use std::time::Duration;
    let mut cx = TestAppContext::single();
    let w = cx.open_window(size(px(824.), px(696.)), |_, _| {
        fixture(Page::General, false)
    });
    let mut v = VisualTestContext::from_window(w.into(), &cx);
    draw(&mut cx, w);
    let mut click = |key: &'static str, cx: &mut TestAppContext| {
        let center = v.debug_bounds(key).expect(key).center();
        v.simulate_click(center, Default::default());
        draw(cx, w);
    };
    let moving = |cx: &TestAppContext| w.read_with(cx, |d, _| d.glide.is_some()).unwrap();
    assert!(!moving(&cx));
    let mut probe = VisualTestContext::from_window(w.into(), &cx);
    let top = probe.debug_bounds("nav-Overview").unwrap().origin.y;
    let end = probe.debug_bounds("nav-Updates").unwrap().origin.y;
    click("nav-Updates", &mut cx);
    assert_eq!(
        probe.debug_bounds("moving-selection").unwrap().origin.y,
        top
    );
    cx.executor().advance_clock(Duration::from_millis(60));
    draw(&mut cx, w);
    let y = probe.debug_bounds("moving-selection").unwrap().origin.y;
    assert!(top < y && y < end);
    click("nav-Settings", &mut cx);
    click("nav-Sound", &mut cx);
    click("switch-speech_enabled", &mut cx);
    let value = |cx: &TestAppContext| {
        w.read_with(cx, |d, _| d.prefs.values["speech_enabled"] == true)
            .unwrap()
    };
    let first = value(&cx);
    cx.executor().advance_clock(Duration::from_millis(45));
    draw(&mut cx, w);
    let before = w
        .read_with(&cx, |d, _| d.glide.as_ref().unwrap().position)
        .unwrap();
    assert!(before > 0. && before < 1.);
    click("switch-speech_enabled", &mut cx);
    assert_ne!(first, value(&cx));
    assert!(
        (w.read_with(&cx, |d, _| d.glide.as_ref().unwrap().position)
            .unwrap()
            - before)
            .abs()
            < 0.01
    );
    cx.executor().advance_clock(Duration::from_millis(200));
    draw(&mut cx, w);
    assert!(!moving(&cx));
    click("nav-Overview", &mut cx); // Back to Updates
    assert_eq!(w.read_with(&cx, |d, _| d.page).unwrap(), Page::Updates);
    click("nav-Overview", &mut cx);
    assert!(moving(&cx));
    cx.simulate_window_visibility_change(w.into(), WindowVisibility::Hidden);
    draw(&mut cx, w);
    assert!(!moving(&cx));
    cx.simulate_window_visibility_change(w.into(), WindowVisibility::Visible);
    cx.update(|app| app.set_reduce_motion(true));
    click("nav-Settings", &mut cx);
    click("nav-Sound", &mut cx);
    click("switch-speech_enabled", &mut cx);
    assert!(!moving(&cx));
    assert_eq!(first, value(&cx));
}

#[test]
fn navigating_during_page_reads_keeps_the_last_destination() {
    let (mut cx, win) = open(Page::Speech);
    let mut visual = gpui::VisualTestContext::from_window(win.into(), &cx);
    win.update(&mut cx, |v, _, _| v.pending = Some(Action::ProfileVoices))
        .unwrap();
    press(
        &mut cx,
        win,
        if cfg!(target_os = "macos") {
            "cmd-1"
        } else {
            "ctrl-1"
        },
    );
    assert_eq!(win.read_with(&cx, |v, _| v.page).unwrap(), Page::General);
    let mut click = |id: &'static str| {
        let center = visual.debug_bounds(id).unwrap().center();
        visual.simulate_click(center, Default::default());
        draw(&mut cx, win);
        win.read_with(&cx, |v, _| {
            assert_eq!(v.pending, Some(Action::ProfileVoices));
            (v.page, v.queued.clone())
        })
        .unwrap()
    };
    assert_eq!(click("nav-Settings"), (Page::Settings, None));
    assert_eq!(click("nav-Sound"), (Page::Sound, Some(Action::Devices)));
    assert_eq!(click("nav-Overview"), (Page::General, None));
    assert_eq!(click("nav-Assistants"), (Page::Speech, None));
    assert_eq!(click("nav-Overview"), (Page::General, None));
}

#[test]
fn navigating_during_page_reads_never_replaces_user_work() {
    let (mut cx, w) = open(Page::Speech);
    w.update(&mut cx, |v, win, cx| {
        for action in [
            Action::Save(json!({})),
            Action::Download("fixture".into()),
            Action::Library(json!({"op":"copy"})),
            Action::PreviewVoice(json!({})),
            Action::Listen(true),
        ] {
            for (pending, queued) in [
                (action.clone(), None),
                (Action::Inspect, Some(action.clone())),
            ] {
                v.pending = Some(pending.clone());
                v.queued = queued.clone();
                v.handle(Intent::Navigate(Page::General), win, cx);
                assert_eq!(v.page, Page::Speech);
                assert_eq!(v.pending, Some(pending));
                assert_eq!(v.queued, queued);
            }
        }
        v.pending = Some(Action::Inspect);
        v.queued = Some(Action::ProfileVoices);
        v.handle(Intent::Navigate(Page::Sound), win, cx);
        assert_eq!(v.queued, Some(Action::Devices));
        v.handle(Intent::Navigate(Page::General), win, cx);
        assert_eq!(v.queued, None);
    })
    .unwrap()
}

#[test]
fn plain_t_has_no_theme_binding() {
    let (mut cx, win) = open(Page::Advanced);
    let theme = |cx: &TestAppContext| {
        win.read_with(cx, |v, _| v.prefs.values["desktop_theme"].clone())
            .unwrap()
    };
    for name in ["system", "dark", "light"] {
        win.update(&mut cx, |v, _, _| {
            v.prefs.values["desktop_theme"] = json!(name)
        })
        .unwrap();
        press(&mut cx, win, "t");
        assert_eq!(theme(&cx), name);
    }
}

#[cfg(debug_assertions)]
#[test]
fn overview_actions_during_reads_open_once_without_scheduling_audio() {
    for id in ["overview-edit-codex", "sample-codex"] {
        for read in [Action::ProfileVoices, Action::Devices, Action::Integrations] {
            let (mut cx, win) = open(Page::Speech);
            win.update(&mut cx, |v, _, _| {
                super::installed_profiles(v);
                v.prefs.refresh(&v.info["current"]);
                v.pending = Some(read.clone());
            })
            .unwrap();
            press(
                &mut cx,
                win,
                if cfg!(target_os = "macos") {
                    "cmd-1"
                } else {
                    "ctrl-1"
                },
            );
            let mut vis = gpui::VisualTestContext::from_window(win.into(), &cx);
            let center = vis.debug_bounds(id).unwrap().center();
            vis.simulate_click(center, Default::default());
            draw(&mut cx, win);
            win.update(&mut cx, |v, w, cx| {
                assert_eq!(v.pending.as_ref(), Some(&read));
                if id == "overview-edit-codex" {
                    assert_eq!(v.page, Page::Speech);
                    assert_eq!(v.assistant().id(), "codex");
                    assert_eq!(
                        v.queued,
                        (read != Action::ProfileVoices).then_some(Action::ProfileVoices)
                    );
                } else {
                    assert_eq!(v.sample().unwrap().reviewed_source(), Some("codex"));
                    assert!(v.preview_gate().is_some());
                    v.handle(Intent::PlaySample, w, cx);
                    assert!(v.sample().is_some() && v.queued.is_none());
                    v.pending = None;
                    assert_eq!(v.preview_gate(), None);
                    assert!(v.sample().is_some() && v.queued.is_none());
                }
            })
            .unwrap();
        }
    }
}

#[test]
fn page_and_dialog_motion_follow_input_without_replaying_on_refresh() {
    use gpui::{VisualTestContext, px, size};
    use std::time::Duration;
    let mut cx = TestAppContext::single();
    let w = cx.open_window(size(px(824.), px(696.)), |_, _| {
        fixture(Page::General, false)
    });
    let mut v = VisualTestContext::from_window(w.into(), &cx);
    let advance = |cx: &mut TestAppContext, ms| {
        cx.executor().advance_clock(Duration::from_millis(ms));
        draw(cx, w);
    };
    draw(&mut cx, w);
    advance(&mut cx, 350);
    let click = |v: &mut VisualTestContext, id: &'static str| {
        let center = v.debug_bounds(id).unwrap().center();
        v.simulate_click(center, Default::default());
    };
    click(&mut v, "nav-Settings");
    draw(&mut cx, w);
    let switch = |v: &mut VisualTestContext| v.debug_bounds("switch-taskbar").unwrap().origin.y;
    let first = switch(&mut v);
    advance(&mut cx, 75);
    let mid = switch(&mut v);
    advance(&mut cx, 230);
    let end = switch(&mut v);
    assert!(
        first > mid && mid > end,
        "expected a downward navigation to settle from below"
    );
    w.update(&mut cx, |d, _, cx| {
        d.info["status"]["queue_jobs"] = json!(2);
        cx.notify()
    })
    .unwrap();
    draw(&mut cx, w);
    assert_eq!(switch(&mut v), end);
    picker(&mut cx, w);
    let dialog = |v: &mut VisualTestContext| v.debug_bounds("options-panel").unwrap().top();
    let opened = dialog(&mut v);
    advance(&mut cx, 250);
    assert!(opened > dialog(&mut v));
    press(&mut cx, w, "escape");
    assert!(v.debug_bounds("options-panel").is_none());
    press(
        &mut cx,
        w,
        if cfg!(target_os = "macos") {
            "cmd-1"
        } else {
            "ctrl-1"
        },
    );
    press(
        &mut cx,
        w,
        if cfg!(target_os = "macos") {
            "cmd-7"
        } else {
            "ctrl-7"
        },
    );
    assert_eq!(switch(&mut v), end);
    click(&mut v, "nav-Overview");
    draw(&mut cx, w);
    cx.update(|app| app.set_reduce_motion(true));
    click(&mut v, "nav-Settings");
    draw(&mut cx, w);
    assert_eq!(switch(&mut v), end);
}

#[cfg(debug_assertions)]
#[test]
fn seamless_page_reversal_preserves_the_presented_offset() {
    use gpui::VisualTestContext;
    let (mut cx, w) = open(Page::General);
    let mut v = VisualTestContext::from_window(w.into(), &cx);
    let click = |cx: &mut TestAppContext, v: &mut VisualTestContext, id: &'static str| {
        let center = v.debug_bounds(id).unwrap().center();
        v.simulate_click(center, Default::default());
        draw(cx, w);
    };
    let advance = |cx: &mut TestAppContext, ms| {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(ms));
        draw(cx, w);
    };
    let y = |v: &mut VisualTestContext| v.debug_bounds("switch-taskbar").unwrap().top();
    advance(&mut cx, 400);
    click(&mut cx, &mut v, "nav-Settings");
    advance(&mut cx, 70);
    let mid = y(&mut v);
    click(&mut cx, &mut v, "nav-Overview");
    click(&mut cx, &mut v, "nav-Settings");
    assert_eq!(
        y(&mut v),
        mid,
        "rapid reversals must not replay the full entrance"
    );
    advance(&mut cx, 350);
    assert!(y(&mut v) < mid);
}

#[cfg(debug_assertions)]
#[test]
fn seamless_card_uses_the_clicked_assistant() {
    use gpui::{VisualTestContext, px, size};
    for (width, height) in [(824., 696.), (640., 440.)] {
        let mut cx = TestAppContext::single();
        let w = cx.open_window(size(px(width), px(height)), |_, _| {
            let mut d = fixture(Page::General, false);
            super::installed_profiles(&mut d);
            d.prefs.refresh(&d.info["current"]);
            d.pending = Some(Action::ProfileVoices);
            d
        });
        let mut v = VisualTestContext::from_window(w.into(), &cx);
        let step = |cx: &mut TestAppContext, ms| {
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(ms));
            draw(cx, w)
        };
        draw(&mut cx, w);
        step(&mut cx, 400);
        let source = v.debug_bounds("saved-codex").unwrap();
        let center = v.debug_bounds("overview-edit-codex").unwrap().center();
        v.simulate_click(center, Default::default());
        draw(&mut cx, w);
        assert_eq!(w.read_with(&cx, |d, _| d.page).unwrap(), Page::Speech);
        let top = |v: &mut VisualTestContext| v.debug_bounds("tab-codex").unwrap().top();
        let start = top(&mut v);
        assert!(v.debug_bounds("heading-motion").unwrap().bottom() < start);
        assert!(
            (start - source.top()).abs() < px(16.),
            "editor should open from the card {start:?} {source:?}"
        );
        step(&mut cx, 80);
        let mid = top(&mut v);
        assert!(v.debug_bounds("moving-selection").is_some());
        step(&mut cx, 250);
        assert!(v.debug_bounds("moving-selection").is_none());
        assert!(start > mid && mid > top(&mut v));
    }
}

#[cfg(debug_assertions)]
#[test]
fn seamless_mouse_dialog_returns_only_an_inert_shell() {
    use gpui::{VisualTestContext, point, px, size};
    let mut cx = TestAppContext::single();
    let w = cx.open_window(size(px(824.), px(696.)), |_, _| {
        let mut d = fixture(Page::General, false);
        super::installed_profiles(&mut d);
        d.prefs.refresh(&d.info["current"]);
        d.pending = Some(Action::ProfileVoices);
        d
    });
    let mut v = VisualTestContext::from_window(w.into(), &cx);
    let step = |cx: &mut TestAppContext, ms| {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(ms));
        draw(cx, w)
    };
    draw(&mut cx, w);
    step(&mut cx, 400);
    let trigger = v.debug_bounds("sample-codex").unwrap().center();
    v.simulate_click(trigger, Default::default());
    draw(&mut cx, w);
    let opened = v.debug_bounds("options-panel").unwrap();
    let pane = v.debug_bounds("active-settings-page").unwrap();
    assert!(
        (opened.center().x - pane.center().x).abs() <= px(1.),
        "{opened:?} outside {pane:?}"
    );
    for delta in [16, 32, 32, 64, 80] {
        step(&mut cx, delta);
        let frame = v.debug_bounds("options-panel").unwrap();
        assert_eq!(frame.size, opened.size);
        assert_eq!(frame.left(), opened.left());
        assert!((frame.top() - opened.top()).abs() <= px(9.));
    }
    step(&mut cx, 280);
    v.simulate_click(point(px(32.), px(300.)), Default::default());
    draw(&mut cx, w);
    assert!(v.debug_bounds("options-panel").is_none());
    assert!(v.debug_bounds("return-shell").is_some());
    assert!(
        w.read_with(&cx, |d, _| d.overlay.is_none() && d.queued.is_none())
            .unwrap()
    );
    step(&mut cx, 165);
    assert!(v.debug_bounds("return-shell").is_none());
}

#[cfg(debug_assertions)]
#[test]
fn quiet_overview_only_collapses_healthy_idle_diagnostics() {
    use gpui::VisualTestContext;
    let (mut cx, win) = open(Page::General);
    let mut v = VisualTestContext::from_window(win.into(), &cx);
    for (jobs, idle, compact) in [
        (json!(0), true, true),
        (json!(3), true, false),
        (json!(null), true, false),
        (json!(0), false, false),
    ] {
        win.update(&mut cx, |d, _, cx| {
            d.info["status"]["queue_jobs"] = jobs;
            d.info["status"]["audio_worker"] = if idle {
                json!({"idle_ok":true})
            } else {
                json!({})
            };
            cx.notify();
        })
        .unwrap();
        draw(&mut cx, win);
        assert_eq!(v.debug_bounds("quiet-route").is_some(), compact);
        assert!(v.debug_bounds("saved-output").is_some());
    }
}

#[cfg(debug_assertions)]
#[test]
fn assistant_channels_follow_the_available_workspace() {
    use gpui::{VisualTestContext, px, size};
    for (w, h, paired) in [(640., 440., false), (720., 600., true), (824., 696., true)] {
        let mut cx = TestAppContext::single();
        let win = cx.open_window(size(px(w), px(h)), |_, _| {
            let mut d = fixture(Page::General, false);
            super::installed_profiles(&mut d);
            d
        });
        draw(&mut cx, win);
        let mut v = VisualTestContext::from_window(win.into(), &cx);
        let a = v.debug_bounds("saved-codex").unwrap();
        let b = v.debug_bounds("saved-claude").unwrap();
        assert!(
            if paired {
                a.right() < b.left() && a.top() == b.top()
            } else {
                a.bottom() <= b.top()
            },
            "{a:?} {b:?}"
        );
        for (area, keys) in [
            (
                a,
                [
                    "sample-codex",
                    "overview-edit-codex",
                    "overview-voice-codex",
                    "overview-delivery-codex",
                ],
            ),
            (
                b,
                [
                    "sample-claude",
                    "overview-edit-claude",
                    "overview-voice-claude",
                    "overview-delivery-claude",
                ],
            ),
        ] {
            for key in keys {
                let c = v.debug_bounds(key).unwrap();
                assert!(
                    c.left() >= area.left()
                        && c.right() <= area.right()
                        && c.bottom() <= area.bottom(),
                    "{key} {c:?} {area:?}"
                );
            }
        }
    }
}

#[test]
fn page_reads_preserve_viewport_and_attention_opens_overview() {
    use gpui::VisualTestContext;
    let (mut cx, w) = open(Page::Speech);
    let mut probe = VisualTestContext::from_window(w.into(), &cx);
    let bounds = probe.debug_bounds("active-settings-page").unwrap();
    w.update(&mut cx, |v, _, cx| {
        super::installed_profiles(v);
        v.info["status"]["assistant_updates"]["claude"] = false.into();
        v.info["status"]["codex_hook_error"] = true.into();
        v.pending = Some(Action::ProfileVoices);
        cx.notify();
    })
    .unwrap();
    draw(&mut cx, w);
    assert_eq!(probe.debug_bounds("active-settings-page").unwrap(), bounds);
    let pt = probe.debug_bounds("review-assistants").unwrap().center();
    probe.simulate_click(pt, Default::default());
    draw(&mut cx, w);
    w.read_with(&cx, |v, _| {
        assert_eq!(v.page, Page::General);
        assert_eq!(v.pending, Some(Action::ProfileVoices));
        assert_ne!(v.queued, Some(Action::CheckHooks));
        assert!(v.hook_review.is_null());
    })
    .unwrap();
}

#[test]
fn language_picker_opens_with_languages_beyond_the_first_two_and_preserves_selection() {
    let (mut cx, win) = open(Page::Speech);
    win.update(&mut cx, |v, w, cx| {
        v.profile_voices["languages"]["Extra"] = json!("French");
        w.focus(
            &v.keyboard
                .picker_handle(Form::Speaker, "profile_language", cx),
            cx,
        );
    })
    .unwrap();
    draw(&mut cx, win);
    press(&mut cx, win, "enter");
    win.read_with(&cx, |v, _| {
        let Some(crate::ui::Overlay::Options(picker)) = &v.overlay else {
            panic!("expected a language picker")
        };
        assert!(picker.options.contains(&json!("French")));
        assert_eq!(picker.options, v.choices(Form::Speaker, "profile_language"));
    })
    .unwrap();
    press(&mut cx, win, "escape");
    win.read_with(&cx, |v, _| assert!(!v.prefs.dirty()))
        .unwrap();
}

#[test]
fn settings_window_scroll_limits_wheel_bursts_without_losing_small_movements() {
    use gpui::{ScrollDelta, ScrollEvent, VisualTestContext, point, px, size};
    for page in [Page::Speech, Page::Settings, Page::Advanced, Page::Library] {
        let mut cx = TestAppContext::single();
        let win = cx.open_window(size(px(640.), px(440.)), |_, _| fixture(page, false));
        draw(&mut cx, win);
        let content = win
            .read_with(&cx, |v, _| v.keyboard.content.clone())
            .unwrap();
        let mut visual = VisualTestContext::from_window(win.into(), &cx);
        let mut send = |delta| {
            visual.simulate_event(ScrollEvent {
                position: content.bounds().center(),
                delta,
                ..Default::default()
            });
            draw(&mut cx, win);
            -content.offset().y
        };
        let pixels = |x, y| ScrollDelta::Pixels(point(px(x), px(y)));
        let limit = content.max_offset().y;
        let fine = send(pixels(0., -2.));
        let horizontal = send(pixels(-60., 0.));
        let wheel = send(ScrollDelta::Lines(point(0., -8.)));
        let fast = send(pixels(0., -200.));
        if page == Page::Speech {
            assert!(limit > px(60.));
        }
        assert_eq!(fine, px(2.).min(limit));
        assert_eq!(
            horizontal, fine,
            "{page:?} horizontal scroll moved the page"
        );
        assert!(
            wheel - fine <= px(24.) && fast - wheel <= px(28.),
            "{page:?}"
        );
        if limit > px(60.) {
            assert!(wheel > fine && fast > wheel);
            assert!(send(pixels(0., 30.)) < fast);
        }
    }
}

#[test]
fn small_dialog_scroll_stays_in_the_list_and_preserves_fine_control() {
    use gpui::{ScrollDelta, ScrollEvent, ScrollSource, VisualTestContext, point, px, size};
    let mut cx = TestAppContext::single();
    let win = cx.open_window(size(px(640.), px(440.)), |_, _| {
        fixture(Page::Speech, false)
    });
    draw(&mut cx, win);
    win.update(&mut cx, |v, w, cx| {
        v.handle(
            Intent::ShowOptions(
                Form::Speaker,
                "voice",
                "Voice and model",
                (0..80)
                    .map(|i| json!({"tts":"system","system_voice":format!("Voice {i}")}))
                    .collect(),
            ),
            w,
            cx,
        );
    })
    .unwrap();
    draw(&mut cx, win);
    let mut visual = VisualTestContext::from_window(win.into(), &cx);
    let (list, background) = win
        .read_with(&cx, |v, _| {
            let Some(crate::ui::Overlay::Options(picker)) = &v.overlay else {
                panic!("missing list")
            };
            (picker.scroll.clone(), v.keyboard.content.clone())
        })
        .unwrap();
    let at = list.bounds().center();
    let page = background.offset();
    let y = list.bounds().top();
    let start = list.offset().y;
    visual.simulate_event(ScrollEvent {
        position: at,
        delta: ScrollDelta::Pixels(point(px(0.), px(-4.))),
        ..Default::default()
    });
    draw(&mut cx, win);
    assert_eq!(list.offset().y, start - px(4.));
    let first = list.offset().y;
    visual.simulate_event(ScrollEvent {
        position: at,
        delta: ScrollDelta::Pixels(point(px(0.), px(-200.))),
        ..Default::default()
    });
    draw(&mut cx, win);
    let jump = first - list.offset().y;
    assert!(
        jump > px(0.) && jump <= list.bounds().size.height * 0.25,
        "jump {jump:?} in {:?}, popup shift {:?}, page shift {:?}",
        list.bounds(),
        list.bounds().top() - y,
        background.offset() - page
    );
    assert!(jump >= px(34.) && jump <= px(56.), "picker moved {jump:?}");
    let before_burst = list.offset().y;
    for _ in 0..6 {
        visual.simulate_event(ScrollEvent {
            position: at,
            delta: ScrollDelta::Pixels(point(px(0.), px(-24.))),
            ..Default::default()
        });
    }
    draw(&mut cx, win);
    let burst = before_burst - list.offset().y;
    assert!(
        burst >= px(102.) && burst <= px(144.),
        "burst moved {burst:?}"
    );
    let last = list.offset().y;
    visual.simulate_event(ScrollEvent {
        position: at,
        delta: ScrollDelta::Pixels(point(px(-37.), px(0.))),
        ..Default::default()
    });
    draw(&mut cx, win);
    assert_eq!(list.offset().y, last);
    visual.simulate_event(ScrollEvent {
        position: at,
        source: ScrollSource::Pointer,
        delta: ScrollDelta::Lines(point(0., -8.)),
        ..Default::default()
    });
    draw(&mut cx, win);
    let down = last - list.offset().y;
    assert!(down >= px(34.) && down <= px(56.));
    visual.simulate_event(ScrollEvent {
        position: at,
        delta: ScrollDelta::Lines(point(0., 1.)),
        ..Default::default()
    });
    draw(&mut cx, win);
    let up = list.offset().y - (last - down);
    assert!(up >= px(24.) && up <= px(32.));
    list.set_offset(point(px(0.), -list.max_offset().y));
    visual.simulate_event(ScrollEvent {
        position: at,
        delta: ScrollDelta::Pixels(point(px(0.), px(-80.))),
        ..Default::default()
    });
    draw(&mut cx, win);
    assert_eq!(list.bounds().top(), y);
    assert_eq!(background.offset(), page);
    press(&mut cx, win, "home");
    assert_eq!(list.offset().y, px(0.));
    let grip = point(list.bounds().right() + px(5.), y + px(8.));
    let end = point(grip.x - px(78.), list.bounds().bottom());
    visual.simulate_mouse_down(grip, gpui::MouseButton::Left, Default::default());
    draw(&mut cx, win);
    visual.simulate_mouse_move(end, gpui::MouseButton::Left, Default::default());
    draw(&mut cx, win);
    assert_eq!(list.offset().y, -list.max_offset().y);
    visual.simulate_mouse_up(end, gpui::MouseButton::Left, Default::default());
    visual.simulate_mouse_move(grip, None, Default::default());
    draw(&mut cx, win);
    assert_eq!(list.offset().y, -list.max_offset().y);
    assert_eq!(background.offset(), page);
    win.read_with(&cx, |d, _| assert!(d.overlay.is_some() && !d.prefs.dirty()))
        .unwrap();
    press(&mut cx, win, "escape");
    win.read_with(&cx, |v, _| assert!(!v.prefs.dirty() && v.overlay.is_none()))
        .unwrap();
}

#[test]
fn long_confirmation_scroll_is_bounded_and_reopens_at_the_top() {
    use gpui::{ScrollDelta, ScrollEvent, VisualTestContext, point, px, size};
    let mut cx = TestAppContext::single();
    let win = cx.open_window(size(px(640.), px(440.)), |_, _| {
        fixture(Page::Speech, false)
    });
    draw(&mut cx, win);
    let mut visual = VisualTestContext::from_window(win.into(), &cx);
    for _ in 0..2 {
        win.update(&mut cx, |v, w, cx| {
            v.handle(
                Intent::Confirm("Review".into(), "Test item\n".repeat(70), Action::Inspect),
                w,
                cx,
            );
        })
        .unwrap();
        draw(&mut cx, win);
        let sheet = win.read_with(&cx, |v, _| v.keyboard.sheet.clone()).unwrap();
        assert_eq!(sheet.offset().y, px(0.));
        visual.simulate_event(ScrollEvent {
            position: sheet.bounds().center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(-500.))),
            ..Default::default()
        });
        draw(&mut cx, win);
        assert!(
            sheet.offset().y < px(0.) && -sheet.offset().y <= px(16.),
            "sheet moved {:?}",
            sheet.offset().y
        );
        press(&mut cx, win, "escape");
    }
}

#[test]
fn scope_follows_the_edited_assistant_across_tabs_and_shared_edits() {
    let mut v = fixture(Page::Speech, false);
    super::installed_profiles(&mut v);
    v.prefs.refresh(&v.info["current"]);
    let original = v.prefs.before.clone();
    v.select(Form::Speaker, "profile_language", json!("Turkish"));
    assert_eq!(v.pending_scope(), ["Codex"]);
    v.speaker = "claude".into();
    assert_eq!(v.pending_scope(), ["Codex"]);
    assert_eq!(v.field(Form::Speaker, "profile_language"), "English");
    v.select(Form::Speaker, "progress", json!(true));
    assert_eq!(v.pending_scope(), ["Codex", "Claude Code"]);
    assert_eq!(
        v.prefs.values["integration_codex_speak_mode"],
        original["integration_codex_speak_mode"]
    );
    v.select(Form::Settings, "volume_percent", json!(55));
    assert_eq!(v.pending_scope(), ["Codex", "Claude Code", "Settings"]);
    v.page = Page::Settings;
    v.prefs.revert();
    assert!(v.pending_scope().is_empty());
    v.select(Form::Settings, "integration_claude_enabled", json!(false));
    assert_eq!(v.pending_scope(), ["Claude Code"]);
    assert!(v.prefs.dirty());
}

#[test]
fn scope_fallback_does_not_guess_from_equal_levels_or_omit_global_mute() {
    let mut v = fixture(Page::Settings, false);
    super::installed_profiles(&mut v);
    v.prefs.refresh(&v.info["current"]);
    assert_eq!(
        v.prefs.values["integration_codex_volume_percent"],
        v.prefs.values["volume_percent"]
    );
    let volume = v.default_scope("volume_percent");
    assert!(volume.contains("Claude Code") && !volume.contains("Codex"));
    v.select(Form::Settings, "speak_mode", "off".into());
    assert!(v.default_scope("speak_mode").contains("all assistants"));
    v.info["default_users"] = serde_json::Value::Null;
    assert!(!v.default_scope("volume_percent").contains("Codex"));
}

#[test]
fn assistant_first_navigation_and_independent_speech_settings() {
    assert_eq!(
        Page::NAV.map(Page::name).to_vec(),
        vec![
            "Overview",
            "Assistants",
            "Voice Library",
            "Activity",
            "Updates",
            "Settings"
        ]
    );
    let mut v = fixture(Page::Speech, false);
    let key = "integration_codex_max_spoken_chars";
    assert!(v.choices(Form::Settings, key).contains(&json!(180)));
    v.select(Form::Settings, key, json!(180));
    v.select(Form::Settings, "integration_codex_enabled", json!(false));
    assert_eq!(v.pending_scope(), ["Codex"]);
    assert_eq!(v.prefs.values["integration_claude_max_spoken_chars"], 240);
    assert_eq!(v.prefs.values["speech_enabled"], true);
}

#[test]
fn voice_boost_keyboard_and_draft_preview_stay_with_the_current_assistant() {
    let (mut cx, win) = open(Page::Speech);
    let key = "integration_codex_voice_boost";
    win.update(&mut cx, |v, w, cx| {
        super::installed_profiles(v);
        v.prefs.refresh(&v.info["current"]);
        w.focus(&v.keyboard.picker_handle(Form::Settings, key, cx), cx)
    })
    .unwrap();
    draw(&mut cx, win);
    for k in ["enter", "down", "enter"] {
        press(&mut cx, win, k);
    }
    win.read_with(&cx, |v, _| {
        assert!(v.overlay.is_none());
        assert_eq!(v.prefs.values[key], "strong");
        assert_eq!(v.prefs.values["integration_claude_voice_boost"], "off");
        assert_eq!(v.pending_scope(), ["Codex"]);
    })
    .unwrap();
    let mut visual = gpui::VisualTestContext::from_window(win.into(), &cx);
    let button = visual.debug_bounds("voice-preview").unwrap();
    visual.simulate_click(button.center(), Default::default());
    win.update(&mut cx, |v, w, cx| {
        assert!(v.sample().is_some() && v.queued.is_none());
        v.pending = Some(Action::Inspect);
        v.handle(Intent::PlaySample, w, cx);
        let Some(Action::PreviewVoice(payload)) = &v.queued else {
            panic!("no sample request")
        };
        assert_eq!(payload["voice_boost"], "strong");
    })
    .unwrap();
}

#[test]
fn spoken_length_keyboard_picker_changes_only_the_current_assistant() {
    let (mut cx, win) = open(Page::Speech);
    let key = "integration_codex_max_spoken_chars";
    win.update(&mut cx, |v, w, cx| {
        v.handle(Intent::Section(crate::ui::ProfileSection::Events), w, cx);
        w.focus(&v.keyboard.picker_handle(Form::Settings, key, cx), cx)
    })
    .unwrap();
    draw(&mut cx, win);
    for k in ["enter", "up", "enter"] {
        press(&mut cx, win, k);
    }
    win.read_with(&cx, |v, _| {
        assert!(v.overlay.is_none());
        assert_eq!(v.prefs.values[key], 180);
        assert_eq!(v.prefs.values["integration_claude_max_spoken_chars"], 240);
        assert_eq!(v.prefs.values["max_spoken_chars"], 240);
        assert_eq!(v.pending_scope(), ["Codex"]);
    })
    .unwrap();
}

#[test]
fn claude_confirmation_follows_the_draft_when_switching_pages() {
    let (mut cx, win) = open(Page::Settings);
    win.update(&mut cx, |v, w, cx| {
        v.pending = Some(Action::Inspect);
        v.select(Form::Settings, "integration_claude_enabled", true.into());
        v.select(
            Form::Settings,
            "integration_codex_max_spoken_chars",
            180.into(),
        );
        v.handle(
            Intent::Confirm(
                "Connect".into(),
                "".into(),
                Action::Connect(crate::runtime::Assistant::Codex, true),
            ),
            w,
            cx,
        );
        assert!(v.overlay.is_none() && v.queued.is_none());
        v.handle(Intent::Save, w, cx);
        assert!(matches!(
            v.overlay,
            Some(crate::ui::Overlay::Confirm(_, _, Action::Save(_)))
        ));
        assert!(v.queued.is_none());
        v.handle(Intent::Approve, w, cx);
        let Some(Action::Save(data)) = &v.queued else {
            panic!("expected one settings request")
        };
        assert_eq!(data["changes"]["integration_codex_max_spoken_chars"], 180);
        assert_eq!(data["changes"]["integration_claude_enabled"], true);
        assert_eq!(
            data["changes"]["speech_enabled"],
            data["before"]["speech_enabled"]
        );
    })
    .unwrap();
}

#[cfg(debug_assertions)]
#[test]
fn profile_sections_open_in_place_and_keep_approval_next_to_its_action() {
    use gpui::{VisualTestContext, px, size};
    for (w, h) in [(824., 696.), (640., 440.)] {
        let mut cx = TestAppContext::single();
        let win = cx.open_window(size(px(w), px(h)), |_, _| {
            let mut d = fixture(Page::Speech, false);
            super::installed_profiles(&mut d);
            d.prefs.refresh(&d.info["current"]);
            d
        });
        draw(&mut cx, win);
        let mut v = VisualTestContext::from_window(win.into(), &cx);
        let volume = v
            .debug_bounds("meter-integration_codex_volume_percent")
            .unwrap();
        assert!(v.debug_bounds("notify/progress").is_none());
        assert!(volume.bottom() < px(h));
        assert!(v.debug_bounds("approval-action").is_none());
        for name in [
            "announce-speaker",
            "announce-project",
            "voice-preview",
            "voice-boost",
        ] {
            let rect = v.debug_bounds(name).unwrap();
            assert!(
                rect.top() >= px(0.) && rect.right() <= px(w) && rect.bottom() <= px(h),
                "{rect:?}"
            );
        }
        for (tab, target) in [
            ("section-style", "speaking-style"),
            ("section-instructions", "profile-rules"),
            ("section-events", "notify/progress"),
            ("section-voice", "announce-project"),
        ] {
            let button = v.debug_bounds(tab).unwrap();
            v.simulate_click(button.center(), Default::default());
            draw(&mut cx, win);
            let field = v.debug_bounds(target).unwrap();
            assert!(
                field.top() >= button.bottom() && field.bottom() <= px(h),
                "{tab} {field:?}"
            );
            if tab == "section-events" {
                let master = v
                    .debug_bounds("switch-integration_codex_subagents")
                    .unwrap();
                assert_eq!(master.center().x, field.center().x);
                assert_eq!(
                    master.center().y,
                    v.debug_bounds("subagents-title").unwrap().center().y
                );
            }
            win.read_with(&cx, |d, _| assert!(!d.prefs.dirty()))
                .unwrap();
        }
        win.update(&mut cx, |d, _, cx| {
            d.hook_review = json!({"session":"modified"});
            cx.notify();
        })
        .unwrap();
        draw(&mut cx, win);
        let status = v.debug_bounds("approval-state").unwrap();
        let button = v.debug_bounds("approval-action").unwrap();
        assert!(button.left() >= status.right() && button.left() - status.right() <= px(16.));
        assert!(button.top() <= status.center().y && button.bottom() >= status.center().y);
    }
}

#[cfg(debug_assertions)]
#[test]
fn subagent_columns_fit_and_clicks_are_scoped() {
    use gpui::{VisualTestContext, px, size};
    let mut cx = TestAppContext::single();
    let win = cx.open_window(size(px(824.), px(696.)), |_, _| {
        let mut d = fixture(Page::Speech, false);
        super::installed_profiles(&mut d);
        d.info["current"]["integration_codex_subagents"] = true.into();
        d.prefs.refresh(&d.info["current"]);
        d
    });
    draw(&mut cx, win);
    let mut v = VisualTestContext::from_window(win.into(), &cx);
    let pos = v.debug_bounds("section-events").unwrap().center();
    v.simulate_click(pos, Default::default());
    draw(&mut cx, win);
    let master = v
        .debug_bounds("switch-integration_codex_subagents")
        .unwrap();
    assert_eq!(
        master.center().x,
        v.debug_bounds("notify/subagent_progress")
            .unwrap()
            .center()
            .x
    );
    for (a, b) in [
        ("notify/progress", "notify/subagent_progress"),
        ("notify/results", "notify/subagent_results"),
        ("notify/permissions", "notify/subagent_permissions"),
        ("notify/questions", "notify/subagent_questions"),
    ] {
        let main = v.debug_bounds(a).unwrap();
        let child = v.debug_bounds(b).unwrap();
        assert_eq!(main.top(), child.top());
        assert!(
            main.right() < child.left() && child.right() < px(824.) && child.bottom() <= px(684.),
            "{child:?}"
        );
    }
    let progress = v.debug_bounds("notify/subagent_progress").unwrap().center();
    v.simulate_click(progress, Default::default());
    draw(&mut cx, win);
    v.simulate_keystrokes("down enter");
    draw(&mut cx, win);
    win.read_with(&cx, |d, _| {
        assert_eq!(
            d.prefs.values["integration_codex_subagent_events"],
            json!(["progress", "results"])
        );
        assert_eq!(
            d.prefs.values["integration_codex_speak_mode"],
            d.prefs.before["integration_codex_speak_mode"]
        );
        assert_eq!(d.pending_scope(), ["Codex"]);
    })
    .unwrap();
    let toggle = v
        .debug_bounds("switch-integration_codex_subagents")
        .unwrap()
        .center();
    v.simulate_click(toggle, Default::default());
    draw(&mut cx, win);
    assert!(v.debug_bounds("notify/subagent_progress").is_none());
    assert_eq!(
        toggle,
        v.debug_bounds("switch-integration_codex_subagents")
            .unwrap()
            .center()
    );
    win.read_with(&cx, |d, _| {
        assert_eq!(
            d.prefs.values["integration_codex_subagent_events"],
            json!(["progress", "results"])
        )
    })
    .unwrap();
}

#[test]
fn the_default_route_tracks_the_os_without_pinning_a_device() {
    let mut v = fixture(Page::General, true);
    v.devices =
        json!([{"id":"first","name":"Speakers"},{"id":"usb","name":"USB Audio","is_default":true}]);
    assert_eq!(v.saved_output(), Some("USB Audio"));
    assert_eq!(v.output_label(&json!("first")), "Speakers");
    v.devices[1]["is_default"] = false.into();
    v.devices[0]["is_default"] = true.into();
    assert_eq!(v.saved_output(), Some("Speakers"));
    assert_eq!(v.info["current"]["output_device"], "");
    v.devices = json!([]);
    assert_eq!(v.saved_output(), Some("System default"));
}

#[cfg(debug_assertions)]
#[test]
fn quick_settings_only_offer_connected_assistants_and_the_live_output() {
    use gpui::{VisualTestContext, px, size};
    let mut cx = TestAppContext::single();
    let win = cx.open_window(size(px(368.), px(352.)), |_, _| {
        fixture(Page::General, true)
    });
    let mut visual = VisualTestContext::from_window(win.into(), &cx);
    draw(&mut cx, win);
    assert!(visual.debug_bounds("quick-manual-voice").is_none());
    assert!(visual.debug_bounds("quick-sample").is_none());
    assert!(visual.debug_bounds("switch-quick-codex").is_some());
    assert!(visual.debug_bounds("switch-quick-claude").is_none());
    let output = visual
        .debug_bounds("saved-output")
        .expect("output selector");
    visual.simulate_click(output.center(), Default::default());
    draw(&mut cx, win);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(250));
    draw(&mut cx, win);
    let dialog = visual.debug_bounds("options-panel").expect("output picker");
    assert!(
        dialog.left() >= px(0.) && dialog.right() <= px(368.),
        "{dialog:?}"
    );
    win.read_with(&cx, |v, _| {
        let Some(crate::ui::Overlay::Options(picker)) = &v.overlay else {
            panic!()
        };
        assert_eq!(picker.options[0]["id"], "");
        assert_eq!(picker.options[1]["id"], "fixture-speaker");
    })
    .unwrap();
    press(&mut cx, win, "escape");
    win.read_with(&cx, |v, _| assert!(!v.prefs.dirty() && v.overlay.is_none()))
        .unwrap();
}

#[test]
fn panel_writes_only_the_requested_field_and_keeps_claude_opt_in() {
    use crate::runtime::Assistant;
    let mut cx = TestAppContext::single();
    let win = cx.add_window(|_, _| fixture(Page::General, true));
    draw(&mut cx, win);
    win.update(&mut cx,|v,w,cx|{
        let initial=v.info["current"].clone();
        // Hold the read in flight to inspect the submitted write without launching a CLI.
        v.pending=Some(Action::Inspect);
        v.handle(Intent::QuickSpeech(Assistant::Codex,false),w,cx);
        assert_eq!(v.queued.take(),Some(Action::Save(json!({"before":{"integration_codex_enabled":true},"changes":{"integration_codex_enabled":false}}))));
        v.handle(Intent::QuickSpeech(Assistant::Claude,true),w,cx);
        assert!(v.queued.is_none() && v.overlay.is_none());
        v.info["status"]["claude_hook_installed"]=true.into();
        v.handle(Intent::QuickSpeech(Assistant::Claude,true),w,cx);
        assert!(matches!(&v.overlay,Some(crate::ui::Overlay::Confirm(_,_,Action::Save(_)))));
        assert!(v.queued.is_none());
        v.handle(Intent::Cancel,w,cx);
        let device=v.output_options()[1].clone();
        v.handle(Intent::Select(Form::Settings,"output_device",device.clone()),w,cx);
        assert_eq!(v.queued.take(),Some(Action::Save(json!({"before":{"output_device":""},"changes":{"output_device":"fixture-speaker"}}))));
        v.devices=json!([]);
        v.handle(Intent::Select(Form::Settings,"output_device",device),w,cx);
        assert!(v.queued.is_none());
        v.inspected_ms=None;
        v.handle(Intent::QuickSpeech(Assistant::Codex,false),w,cx);
        assert!(v.queued.is_none());
        assert_eq!(initial,v.info["current"]);
        assert!(!v.prefs.dirty());
    }).unwrap();
}

#[cfg(all(target_os = "macos", debug_assertions))]
#[test]
fn tray_follows_actual_content_without_moving_the_menu_anchor() {
    use gpui::{VisualTestContext, px, size};
    let mut cx = TestAppContext::single();
    let win = cx.open_window(size(px(368.), px(352.)), |_, _| {
        fixture(Page::General, true)
    });
    let mut visual = VisualTestContext::from_window(win.into(), &cx);
    let mut heights = vec![];
    for (count, stopped) in [(1, false), (2, false), (3, false), (2, true), (1, false)] {
        win.update(&mut cx, |v, _, cx| {
            v.info["status"]["claude_hook_installed"] = (count >= 2).into();
            v.info["status"]["antigravity_hook_installed"] = (count >= 3).into();
            v.info["status"]["watcher"]["stopped"] = stopped.into();
            cx.notify();
        })
        .unwrap();
        draw(&mut cx, win);
        let bounds = cx.update_window(win.into(), |_, w, _| w.bounds()).unwrap();
        let footer = visual.debug_bounds("tray-actions").unwrap();
        assert!(
            (bounds.size.height - footer.bottom()).abs() <= px(1.),
            "{bounds:?} {footer:?}"
        );
        assert_eq!(bounds.top(), px(0.));
        assert_eq!(bounds.size.width, px(368.));
        heights.push(bounds.size.height);
    }
    assert!(
        heights[0] < heights[1]
            && heights[1] < heights[2]
            && heights[3] < heights[1]
            && heights[0] == heights[4],
        "{heights:?}"
    );
    assert!(
        heights[1] <= px(306.) && heights[3] <= px(266.),
        "{heights:?}"
    );
}

#[cfg(debug_assertions)]
#[test]
fn activity_limits_rows_and_scrolls_faster_than_settings() {
    use gpui::{ScrollDelta, ScrollEvent, VisualTestContext, point, px, size};
    let mut cx = TestAppContext::single();
    let win = cx.open_window(size(px(640.), px(440.)), |_, _| {
        let mut v = fixture(Page::Reliability, false);
        let entry = v.diagnostic["deliveries"][0].clone();
        v.diagnostic["deliveries"] = json!(vec![entry; 100]);
        v
    });
    let mut visual = VisualTestContext::from_window(win.into(), &cx);
    draw(&mut cx, win);
    let content = win
        .read_with(&cx, |v, _| v.keyboard.content.clone())
        .unwrap();
    let mut send = |x, y| {
        visual.simulate_event(ScrollEvent {
            position: content.bounds().center(),
            delta: ScrollDelta::Pixels(point(px(x), px(y))),
            ..Default::default()
        });
        draw(&mut cx, win);
        -content.offset().y
    };
    assert_eq!(send(0., -2.), px(2.));
    assert_eq!(send(-90., 0.), px(2.));
    let fast = send(0., -200.);
    assert!(fast > px(45.) && fast <= px(66.), "{fast:?}");
    send(0., 200.);
    let history = visual.debug_bounds("activity-history").unwrap();
    let btn = visual.debug_bounds("toggle-activity-history").unwrap();
    visual.simulate_click(btn.center(), Default::default());
    draw(&mut cx, win);
    let expanded = visual.debug_bounds("activity-history").unwrap();
    let growth = expanded.size.height - history.size.height;
    assert!(growth > px(300.) && growth < px(1200.), "{growth:?}");
    visual.simulate_click(btn.center(), Default::default());
    draw(&mut cx, win);
    assert_eq!(
        visual.debug_bounds("activity-history").unwrap().size,
        history.size
    );
}

#[cfg(debug_assertions)]
#[test]
fn quick_opens_in_place_without_exposing_pending_or_stale_actions() {
    use gpui::{VisualTestContext, px, size};
    for count in 0..=3 {
        let mut cx = TestAppContext::single();
        let mut settings = fixture(Page::Settings, false);
        settings.info["status"]["claude_hook_installed"] = (count >= 2).into();
        settings.info["status"]["antigravity_hook_installed"] = (count >= 3).into();
        settings.info["status"]["speaking"] = true.into();
        settings.info["status"]["queue_jobs"] = 3.into();
        settings.prefs.values["desktop_theme"] = "dark".into();
        settings.info["current"]["desktop_theme"] = "light".into();
        if count == 0 {
            settings.inspected_ms = Some(crate::runtime::millis() - 91_000);
        }
        let live = settings.info.clone();
        let win = cx.open_window(size(px(368.), px(352.)), move |_, _| {
            let mut panel = Desktop {
                quick: true,
                pending: Some(Action::Inspect),
                ..Default::default()
            };
            panel.sync_panel_context(&settings);
            panel
        });
        draw(&mut cx, win);
        let mut visual = VisualTestContext::from_window(win.into(), &cx);
        let initial = visual.debug_bounds("tray-actions").unwrap();
        assert!(
            visual.debug_bounds("quick-unverified").is_none(),
            "no separate loading page"
        );
        assert!(visual.debug_bounds("quick-opening").is_some());
        assert_eq!(visual.debug_bounds("opening-codex").is_some(), count > 0);
        assert_eq!(visual.debug_bounds("opening-claude").is_some(), count >= 2);
        for id in [
            "switch-listener",
            "stop-active-speech",
            "switch-quick-codex",
            "quick-refresh",
            "saved-output",
            "snooze-controls",
            "speaking-wave",
        ] {
            assert!(
                visual.debug_bounds(id).is_none(),
                "{id} available before validation"
            );
        }
        win.update(&mut cx, |v, _, cx| {
            assert!(
                !v.snapshot_fresh(crate::runtime::millis())
                    && !v.speaking()
                    && !v.quick_can_save(cx)
            );
            assert!(!v.prefs.dirty());
            if count > 0 {
                assert_eq!(v.prefs.values["desktop_theme"], "light");
            }
            v.pending = None;
            let mut live = live;
            live["status"]["queue_jobs"] = 0.into();
            v.received(Action::Inspect, live, cx);
            cx.notify();
        })
        .unwrap();
        draw(&mut cx, win);
        assert!(visual.debug_bounds("quick-opening").is_none());
        assert!(visual.debug_bounds("switch-quick-codex").is_some());
        if count > 0 {
            let end = visual.debug_bounds("tray-actions").unwrap();
            assert!(
                (end.top() - initial.top()).abs() <= px(1.),
                "{count} {initial:?} {end:?}"
            );
        }
    }
}

#[test]
fn event_voice_picker_keeps_the_marker_language_and_saves_only_a_complete_choice() {
    let (mut cx, win) = open(Page::Speech);
    let form = Form::Speaker;
    let key = "event/questions";
    win.update(&mut cx,|v,w,cx|{
        super::installed_profiles(v);
        v.prefs.refresh(&v.info["current"]);
        assert_eq!(v.assistant().id(),"codex");
        assert_eq!(v.field(form,"profile_language"),"English");
        v.handle(Intent::OpenPicker(form,key,"Questions"),w,cx);
        assert!(matches!(&v.overlay,Some(crate::ui::Overlay::Options(p)) if p.options.contains(&json!("Turkish"))));
    }).unwrap();
    draw(&mut cx, win);
    for round in 0..2 {
        if round == 1 {
            win.update(&mut cx, |v, w, cx| {
                v.handle(Intent::OpenPicker(form, key, "Questions"), w, cx)
            })
            .unwrap();
            draw(&mut cx, win);
        }
        press(&mut cx, win, "end");
        press(&mut cx, win, "enter");
        win.read_with(&cx,|v,_|{
            assert!(!v.prefs.dirty());
            assert!(matches!(&v.overlay,Some(crate::ui::Overlay::Options(p)) if p.options.len()==1+usize::from(cfg!(target_os="macos")) && p.options.last().unwrap()["voice"]["system_voice"]=="Yelda"));
        }).unwrap();
        press(&mut cx, win, "end");
        press(&mut cx, win, if round == 0 { "escape" } else { "enter" });
    }
    win.update(&mut cx, |v, _, _| {
        assert_eq!(v.pending_scope(), ["Codex"]);
        let pending = v.prefs.values.clone();
        assert_eq!(v.field(form, "voice")["tts"], "kokoro");
        assert_eq!(v.field(form, key)["language"], "Turkish");
        assert!(v.field(form, "event/permissions").is_null());
        v.prefs = Default::default();
        v.prefs.refresh(&pending);
        assert_eq!(v.field(form, key)["voice"]["system_voice"], "Yelda");
        v.select(form, "profile_language", "Turkish".into());
        v.select(
            form,
            "voice",
            json!({"tts":"system","system_voice":"Other"}),
        );
        assert_eq!(v.field(form, key)["voice"]["system_voice"], "Yelda");
        v.select(form, key, serde_json::Value::Null);
        assert!(v.field(form, key).is_null());
        assert_eq!(v.field(form, "voice")["system_voice"], "Other");
    })
    .unwrap();
}

#[test]
fn updates_badge_only_for_a_confirmed_newer_stable_version() {
    use gpui::VisualTestContext;
    let (mut cx, win) = open(Page::General);
    let mut visual = VisualTestContext::from_window(win.into(), &cx);
    for (tag, shown) in [
        ("", false),
        ("9.0.0-beta.1", false),
        ("9.0.0", true),
        ("1.0.0", false),
    ] {
        win.update(&mut cx, |v, _, cx| {
            v.received(Action::Maintenance, json!({"release":{"latest":tag}}), cx);
            cx.notify();
        })
        .unwrap();
        draw(&mut cx, win);
        assert!(visual.debug_bounds("nav-Updates").is_some());
        assert_eq!(visual.debug_bounds("update-badge").is_some(), shown);
    }
    assert_eq!(Page::Updates.parent(), Page::Updates);
}

#[test]
fn settings_sidebar_opens_four_sections_and_keeps_the_draft() {
    use gpui::{VisualTestContext, px, size};
    for (width, height) in [(640., 440.), (824., 696.)] {
        let mut cx = TestAppContext::single();
        cx.update(|app| app.set_reduce_motion(true));
        let w = cx.open_window(size(px(width), px(height)), |_, _| {
            fixture(Page::General, false)
        });
        draw(&mut cx, w);
        let mut v = VisualTestContext::from_window(w.into(), &cx);
        let mut click = |id: &'static str, cx: &mut TestAppContext| {
            let b = v.debug_bounds(id).expect(id);
            assert!(b.bottom() <= px(height) && b.left() >= px(0.), "{id}");
            v.simulate_click(b.center(), Default::default());
            draw(cx, w);
        };
        click("nav-Settings", &mut cx);
        click("nav-Sound", &mut cx);
        click("switch-speech_enabled", &mut cx);
        click("nav-Focus & Projects", &mut cx);
        click("nav-Advanced", &mut cx);
        click("nav-Settings", &mut cx);
        click("nav-Overview", &mut cx);
        w.read_with(&cx, |d, _| {
            assert_eq!(d.page, Page::General);
            assert!(d.prefs.dirty());
            assert_eq!(d.prefs.values["speech_enabled"], false);
            assert!(!d.flow.animating());
        })
        .unwrap();
    }
}

#[test]
fn settings_rail_slides_once_and_returns_to_the_origin() {
    use gpui::VisualTestContext;
    use std::time::Duration;
    let (mut cx, w) = open(Page::Updates);
    let mut v = VisualTestContext::from_window(w.into(), &cx);
    let tick = |cx: &mut TestAppContext, ms| {
        cx.executor().advance_clock(Duration::from_millis(ms));
        draw(cx, w)
    };
    tick(&mut cx, 400);
    let start = v.debug_bounds("nav-Settings").unwrap().center();
    v.simulate_click(start, Default::default());
    draw(&mut cx, w);
    let x = |v: &mut VisualTestContext| v.debug_bounds("nav-Sound").unwrap().left();
    let first = x(&mut v);
    tick(&mut cx, 62);
    let mid = x(&mut v);
    tick(&mut cx, 240);
    let end = x(&mut v);
    assert!(first > mid && mid >= end, "{first:?} {mid:?} {end:?}");
    let back = v.debug_bounds("nav-Overview").unwrap().center();
    v.simulate_click(back, Default::default());
    tick(&mut cx, 300);
    w.read_with(&cx, |d, _| assert_eq!(d.page, Page::Updates))
        .unwrap();
}

#[cfg(debug_assertions)]
#[test]
fn resizing_stays_continuous_across_the_old_density_boundaries() {
    use gpui::{VisualTestContext, px, size};
    let geometry = |w, h| {
        let mut cx = TestAppContext::single();
        let win = cx.open_window(size(px(w), px(h)), |_, _| fixture(Page::Speech, false));
        draw(&mut cx, win);
        let mut v = VisualTestContext::from_window(win.into(), &cx);
        [
            "heading-motion",
            "jarvis-brand-mark",
            "tab-codex",
            "section-events",
        ]
        .map(|key| v.debug_bounds(key).unwrap())
    };
    for ((w, h), (x, y)) in [((824., 600.), (824., 599.)), ((720., 696.), (719., 696.))] {
        for (a, b) in geometry(w, h).iter().zip(geometry(x, y)) {
            assert!(
                (a.left() - b.left()).abs() <= px(2.)
                    && (a.top() - b.top()).abs() <= px(2.)
                    && (a.bottom() - b.bottom()).abs() <= px(2.),
                "{a:?} {b:?}"
            );
        }
    }
}

#[test]
fn chime_picker_requires_a_tone_and_escape_keeps_the_original_choice() {
    let (mut cx, win) = open(Page::Speech);
    let key = "notify/questions";
    for cancel in [true, false] {
        win.update(&mut cx, |v, w, cx| {
            v.handle(Intent::OpenPicker(Form::Speaker, key, "Questions"), w, cx);
        })
        .unwrap();
        draw(&mut cx, win);
        for k in ["home", "down", "down", "enter"] {
            press(&mut cx, win, k);
        }
        win.read_with(&cx,|d,_|{
   assert!(!d.prefs.dirty());
   assert!(matches!(&d.overlay,Some(crate::ui::Overlay::Options(p)) if p.options.contains(&json!("chime:glass"))));
 }).unwrap();
        press(&mut cx, win, "down");
        win.update(&mut cx, |d, _, _| d.pending = Some(Action::Inspect))
            .unwrap();
        press(&mut cx, win, "space");
        win.read_with(&cx, |d,_| {
            assert!(d.overlay.is_some() && !d.prefs.dirty());
            assert!(matches!(&d.queued,Some(Action::PreviewVoice(r)) if r["op"]=="preview_chime" && r["tone"]=="glass"));
        }).unwrap();
        press(&mut cx, win, if cancel { "escape" } else { "enter" });
        win.read_with(&cx, |d, _| {
            assert!(d.overlay.is_none());
            assert_eq!(d.prefs.dirty(), !cancel);
            assert!(d.queued.is_none());
            if !cancel {
                assert_eq!(d.notification_choice("questions"), "chime:glass");
            }
        })
        .unwrap();
    }
}

#[cfg(debug_assertions)]
#[test]
fn chime_clicks_preview_without_committing_and_respect_muted_audio() {
    use gpui::{VisualTestContext, px, size};
    let mut cx = TestAppContext::single();
    let win = cx.open_window(size(px(640.), px(440.)), |_, _| {
        fixture(Page::Speech, false)
    });
    draw(&mut cx, win);
    win.update(&mut cx, |d, w, cx| {
        d.pending = Some(Action::Inspect);
        d.handle(
            Intent::Select(Form::Speaker, "notify/subagent_questions", json!("both")),
            w,
            cx,
        );
    })
    .unwrap();
    draw(&mut cx, win);
    let mut v = VisualTestContext::from_window(win.into(), &cx);
    for (i, tone) in ["drop", "glass", "rise", "tap"].into_iter().enumerate() {
        let pos = v
            .debug_bounds(
                [
                    "preview-tone-0",
                    "preview-tone-1",
                    "preview-tone-2",
                    "preview-tone-3",
                ][i],
            )
            .unwrap();
        assert!(pos.top() > px(0.) && pos.bottom() <= px(440.));
        v.simulate_click(pos.center(), Default::default());
        draw(&mut cx, win);
        win.update(&mut cx, |d, _, _| {
            assert!(!d.prefs.dirty() && d.overlay.is_some());
            let Some(Action::PreviewVoice(req)) = d.queued.take() else {
                panic!("no preview for {tone}")
            };
            assert_eq!(
                req,
                json!({"op":"preview_chime","tone":tone,"reviewed_output":""})
            );
        })
        .unwrap();
        draw(&mut cx, win);
    }
    win.update(&mut cx, |d, _, _| {
        d.info["current"]["chime_volume_percent"] = json!(0)
    })
    .unwrap();
    draw(&mut cx, win);
    let pos = v.debug_bounds("preview-tone-1").unwrap();
    v.simulate_click(pos.center(), Default::default());
    press(&mut cx, win, "space");
    win.read_with(&cx, |d, _| {
        assert!(d.queued.is_none() && !d.prefs.dirty() && d.overlay.is_some())
    })
    .unwrap();
}

#[cfg(debug_assertions)]
#[test]
fn event_controls_hold_full_size_while_the_label_column_has_room() {
    use gpui::{VisualTestContext, px, size};
    for (w, h) in [(824., 696.), (700., 599.), (640., 440.)] {
        for children in [false, true] {
            let mut cx = TestAppContext::single();
            let win = cx.open_window(size(px(w), px(h)), |_, _| {
                let mut d = fixture(Page::Speech, false);
                d.info["current"]["integration_codex_subagents"] = children.into();
                d.prefs.refresh(&d.info["current"]);
                d.section = crate::ui::ProfileSection::Events;
                d
            });
            draw(&mut cx, win);
            let mut v = VisualTestContext::from_window(win.into(), &cx);
            let tab = v.debug_bounds("tab-codex").unwrap();
            let voice = v.debug_bounds("event/progress").unwrap();
            let mode = v.debug_bounds("notify/progress").unwrap();
            assert_eq!(mode.size.width, px(90.));
            assert_eq!(tab.size.height, px(48.));
            assert_eq!(v.debug_bounds("nav-Overview").unwrap().size.height, px(55.));
            if !children || w >= 700. {
                assert_eq!(voice.size.width, px(182.));
            }
            assert!(voice.right() < mode.left() && mode.right() < px(w));
            if children {
                let sub = v.debug_bounds("notify/subagent_progress").unwrap();
                assert!(mode.right() < sub.left() && sub.right() < px(w));
            }
            assert!(v.debug_bounds("nav-Settings").unwrap().bottom() <= px(h));
        }
    }
}

#[cfg(debug_assertions)]
#[test]
fn stable_resize_keeps_dialog_inside_page_and_sidebar_fixed() {
    use gpui::{VisualTestContext, px, size};
    let mut nav = None;
    let mut edit_size = None;
    for width in [824., 704., 703., 700., 640.] {
        let mut cx = TestAppContext::single();
        let w = cx.open_window(size(px(width), px(599.)), |_, _| {
            fixture(Page::General, false)
        });
        draw(&mut cx, w);
        let mut v = VisualTestContext::from_window(w.into(), &cx);
        let item = v.debug_bounds("nav-Overview").unwrap();
        assert_eq!(*nav.get_or_insert(item), item, "sidebar width {width}");
        if width >= 700. {
            let edit = v.debug_bounds("overview-edit-codex").unwrap();
            assert_eq!(*edit_size.get_or_insert(edit.size), edit.size);
        }
        picker(&mut cx, w);
        let pane = v.debug_bounds("active-settings-page").unwrap();
        let panel = v.debug_bounds("options-panel").unwrap();
        assert!(
            (panel.center().x - pane.center().x).abs() <= px(1.),
            "{width} {panel:?} in {pane:?}"
        );
        assert!(panel.left() >= pane.left() + px(16.) && panel.right() <= pane.right() - px(16.));
        assert_eq!(v.debug_bounds("nav-Overview").unwrap(), item);
    }
}

#[cfg(debug_assertions)]
#[test]
fn sidebar_keeps_all_slots_stationary_through_native_resize() {
    use gpui::{VisualTestContext, px, size};
    for page in [Page::Speech, Page::Sound] {
        let mut expected = None;
        for (width, height) in [(824., 696.), (824., 600.), (700., 565.), (700., 512.)] {
            let mut cx = TestAppContext::single();
            let w = cx.open_window(size(px(width), px(height)), |_, _| fixture(page, false));
            draw(&mut cx, w);
            let mut v = VisualTestContext::from_window(w.into(), &cx);
            let names = if page == Page::Speech {
                [
                    "jarvis-brand-mark",
                    "nav-Overview",
                    "nav-Assistants",
                    "nav-Voice Library",
                    "nav-Activity",
                    "nav-Updates",
                    "nav-Settings",
                ]
            } else {
                [
                    "jarvis-brand-mark",
                    "nav-Overview",
                    "nav-Settings",
                    "nav-Sound",
                    "nav-Focus & Projects",
                    "nav-Advanced",
                    "nav-Advanced",
                ]
            };
            let slots = names.map(|name| v.debug_bounds(name).unwrap());
            assert_eq!(*expected.get_or_insert(slots), slots, "height {height}");
        }
    }
}

#[cfg(debug_assertions)]
#[test]
fn short_options_stay_next_to_their_control_and_clear_the_rail() {
    use gpui::{VisualTestContext, px, size};
    for (width, height) in [(824., 696.), (700., 565.), (640., 440.)] {
        let mut cx = TestAppContext::single();
        cx.update(|app| app.set_reduce_motion(true));
        let win = cx.open_window(size(px(width), px(height)), |_, _| {
            let mut d = fixture(Page::Speech, false);
            d.section = crate::ui::ProfileSection::Events;
            d
        });
        draw(&mut cx, win);
        let mut v = VisualTestContext::from_window(win.into(), &cx);
        let button = v.debug_bounds("notify/progress").unwrap();
        v.simulate_click(button.center(), Default::default());
        draw(&mut cx, win);
        let popup = v.debug_bounds("options-panel").unwrap();
        assert!(
            popup.size.width <= px(320.) && popup.left() > px(110.) && popup.right() < px(width),
            "{popup:?}"
        );
        assert!(popup.top() >= px(8.) && popup.bottom() <= px(height - 8.));
        let gap = (button.top() - popup.bottom()).max(popup.top() - button.bottom());
        assert!(gap >= px(4.) && gap <= px(12.), "{popup:?} near {button:?}");
        press(&mut cx, win, "escape");
        assert!(v.debug_bounds("options-panel").is_none());
        assert_eq!(v.debug_bounds("notify/progress").unwrap(), button);
    }
}

#[cfg(debug_assertions)]
#[test]
fn event_steps_show_the_language_and_preserve_the_original_on_cancel() {
    use gpui::{VisualTestContext, px, size};
    for (key, title) in [
        ("event/questions", "Questions"),
        ("event/permissions", "Permission requests"),
    ] {
        let mut cx = TestAppContext::single();
        cx.update(|a| a.set_reduce_motion(true));
        let win = cx.open_window(size(px(640.), px(440.)), |_, _| {
            let mut d = fixture(Page::Speech, false);
            super::installed_profiles(&mut d);
            if key == "event/questions" {
                d.info["ui_options"]["line_language"] = json!([
                    "English", "French", "Spanish", "Italian", "Japanese", "Chinese", "German",
                    "Polish", "Greek", "Turkish"
                ]);
            }
            d.section = crate::ui::ProfileSection::Events;
            d.prefs.refresh(&d.info["current"]);
            d
        });
        draw(&mut cx, win);
        let mut v = VisualTestContext::from_window(win.into(), &cx);
        win.update(&mut cx, |d, w, cx| {
            d.handle(Intent::OpenPicker(Form::Speaker, key, title), w, cx)
        })
        .unwrap();
        draw(&mut cx, win);
        let first = v.debug_bounds("options-panel").unwrap();
        assert!(first.top() >= px(8.) && first.bottom() <= px(432.));
        let step = v.debug_bounds("step-language").expect("first step");
        assert!(step.right() < v.debug_bounds("step-voice").unwrap().left());
        press(&mut cx, win, "end");
        press(&mut cx, win, "enter");
        assert!(v.debug_bounds("step-language-Turkish").is_some());
        assert!(v.debug_bounds("step-voice-current").is_some());
        assert_eq!(
            first.size.width,
            v.debug_bounds("options-panel").unwrap().size.width
        );
        win.read_with(&cx, |d, _| {
            assert!(matches!(&d.overlay, Some(crate::ui::Overlay::Options(p)) if p.name==title))
        })
        .unwrap();
        press(&mut cx, win, "escape");
        win.read_with(&cx, |d, _| assert!(!d.prefs.dirty() && d.overlay.is_none()))
            .unwrap();
    }
}

#[cfg(debug_assertions)]
#[test]
fn direct_chime_changes_only_the_sound_in_the_clicked_column() {
    use gpui::{VisualTestContext, px, size};
    let mut cx = TestAppContext::single();
    cx.update(|a| a.set_reduce_motion(true));
    let win = cx.open_window(size(px(700.), px(565.)), |_, _| {
        let mut d = fixture(Page::Speech, false);
        d.info["current"]["integration_codex_subagents"] = true.into();
        d.prefs.refresh(&d.info["current"]);
        d.section = crate::ui::ProfileSection::Events;
        d.select(Form::Speaker, "notify/progress", json!("chime:glass"));
        d.select(
            Form::Speaker,
            "notify/subagent_progress",
            json!("both:rise"),
        );
        d.info["current"] = d.prefs.values.clone();
        d.prefs.refresh(&d.info["current"]);
        d
    });
    draw(&mut cx, win);
    let mut v = VisualTestContext::from_window(win.into(), &cx);
    for (name, key) in [
        ("tone-progress", "notify/progress"),
        ("tone-subagent_progress", "notify/subagent_progress"),
    ] {
        let button = v.debug_bounds(name).expect("visible sound button");
        let mode = v.debug_bounds(key).unwrap();
        assert_eq!(button.center().x, mode.center().x);
        assert!(button.top() > mode.bottom());
        v.simulate_click(button.center(), Default::default());
        draw(&mut cx, win);
        assert!(v.debug_bounds("preview-tone-0").is_some());
        win.read_with(&cx, |d, _| {
            assert!(!d.prefs.dirty() && d.queued.is_none() && d.pending.is_none())
        })
        .unwrap();
        if key == "notify/progress" {
            press(&mut cx, win, "escape");
        } else {
            press(&mut cx, win, "home");
            press(&mut cx, win, "enter");
        }
    }
    win.read_with(&cx, |d, _| {
        assert_eq!(d.notification_choice("progress"), "chime:glass");
        assert_eq!(d.notification_choice("subagent_progress"), "both:drop");
        assert!(d.queued.is_none() && d.pending.is_none());
    })
    .unwrap();
}

#[cfg(debug_assertions)]
#[test]
fn language_step_can_be_revisited_without_closing_or_applying() {
    use crate::ui::Overlay;
    use gpui::{VisualTestContext, px, size};
    for (key, title) in [
        ("event/questions", "Questions"),
        ("event/permissions", "Permission requests"),
        ("event/progress", "Progress"),
        ("event/results", "Final summaries"),
    ] {
        let mut cx = TestAppContext::single();
        cx.update(|app| app.set_reduce_motion(true));
        let win = cx.open_window(size(px(640.), px(440.)), |_, _| {
            let mut d = fixture(Page::Speech, false);
            super::installed_profiles(&mut d);
            d.section = crate::ui::ProfileSection::Events;
            d.prefs.refresh(&d.info["current"]);
            d
        });
        draw(&mut cx, win);
        let mut v = VisualTestContext::from_window(win.into(), &cx);
        win.update(&mut cx, |d, w, cx| {
            d.handle(Intent::OpenPicker(Form::Speaker, key, title), w, cx)
        })
        .unwrap();
        draw(&mut cx, win);
        for method in ["click", "left", "tab"] {
            press(&mut cx, win, "end");
            press(&mut cx, win, "enter");
            let back = v.debug_bounds("step-language-Turkish").unwrap();
            match method {
                "click" => {
                    v.simulate_click(back.center(), Default::default());
                    draw(&mut cx, win);
                }
                "left" => press(&mut cx, win, "left"),
                _ => {
                    press(&mut cx, win, "shift-tab");
                    press(&mut cx, win, "enter");
                }
            }
            assert!(
                v.debug_bounds("step-language").is_some(),
                "{method} did not return to languages"
            );
            win.read_with(&cx, |d, _| {
                assert!(!d.prefs.dirty() && d.pending.is_none() && d.queued.is_none());
                let Some(Overlay::Options(p)) = &d.overlay else {
                    panic!("picker closed")
                };
                assert_eq!((p.key, p.name), (key, title));
                assert_eq!(p.options[p.cursor], "Turkish");
            })
            .unwrap();
        }
        for k in ["home", "down", "enter"] {
            press(&mut cx, win, k);
        }
        assert!(v.debug_bounds("step-language-English").is_some());
        press(&mut cx, win, "enter");
        win.read_with(&cx, |d, _| {
            assert!(d.overlay.is_none());
            assert_eq!(d.field(Form::Speaker, key)["language"], "English");
        })
        .unwrap();
    }
}

#[cfg(debug_assertions)]
#[test]
fn connection_toggle_stays_under_pointer_and_second_click_only_closes_details() {
    use crate::runtime::Assistant;
    use gpui::{VisualTestContext, px, size};
    for (width, height) in [(824., 696.), (640., 440.), (700., 565.)] {
        for agent in [Assistant::Codex, Assistant::Claude, Assistant::Antigravity] {
            let mut cx = TestAppContext::single();
            cx.update(|app| app.set_reduce_motion(true));
            let win = cx.open_window(size(px(width), px(height)), |_, _| {
                let mut view = fixture(Page::Speech, false);
                super::installed_profiles(&mut view);
                let id = agent.id();
                view.speaker = id.into();
                view.info["status"][format!("{id}_hook_installed")] = true.into();
                view.info["current"][format!("integration_{id}_enabled")] = true.into();
                view.prefs.refresh(&view.info["current"]);
                view
            });
            let mut v = VisualTestContext::from_window(win.into(), &cx);
            draw(&mut cx, win);
            let before = v.debug_bounds("connection-toggle").unwrap();
            v.simulate_click(before.center(), Default::default());
            draw(&mut cx, win);
            win.read_with(&cx, |d, _| assert_eq!(d.connection_details, Some(agent)))
                .unwrap();
            let after = v.debug_bounds("connection-toggle").unwrap();
            let disconnect = v.debug_bounds("connection-action").unwrap();
            v.simulate_click(before.center(), Default::default());
            draw(&mut cx, win);
            win.read_with(&cx, |d, _| {
                assert!(
                    d.overlay.is_none() && d.queued.is_none(),
                    "{agent:?} at {width}: {before:?} -> {after:?}, Disconnect {disconnect:?}"
                );
                assert!(d.connection_details.is_none());
            })
            .unwrap();
            assert_eq!(before, after);
            assert!(disconnect.top() >= after.bottom());
        }
    }
}

#[cfg(all(debug_assertions, target_os = "macos"))]
#[test]
fn picker_sorts_names_and_offers_read_and_speak_only_as_an_explicit_default() {
    use crate::ui::Overlay;
    use gpui::VisualTestContext;
    let (mut cx, win) = open(Page::Speech);
    let mut v = VisualTestContext::from_window(win.into(), &cx);
    let key = "event/questions";
    win.update(&mut cx,|d,w,cx|{
        d.info["ui_options"]["line_language"]=json!(["Turkish","French","English"]);
        d.profile_voices=json!({"items":[],"system":["Zeynep","Ava","ayla"],"languages":{"Zeynep":"Turkish","ayla":"Turkish","Ava":"English"}});
        d.handle(Intent::OpenPicker(Form::Speaker,key,"Questions"),w,cx);
        let Some(Overlay::Options(p))=&d.overlay else{panic!()};
        assert_eq!(p.options,vec![json!(null), json!("English"),json!("French"),json!("Turkish")]);
    }).unwrap();
    draw(&mut cx, win);
    assert!(v.debug_bounds("read-speak-note").is_none());
    press(&mut cx, win, "end");
    press(&mut cx, win, "enter");
    assert!(v.debug_bounds("read-speak-note").is_some());
    win.read_with(&cx, |d, _| {
        let Some(Overlay::Options(p)) = &d.overlay else {
            panic!()
        };
        assert_eq!(
            p.options
                .iter()
                .map(|row| row["voice"]["system_voice"].clone())
                .collect::<Vec<_>>(),
            vec![json!(null), json!("ayla"), json!("Zeynep")]
        );
        assert_eq!(d.event_label(&p.options[0]), "Read & Speak (Default)");
        assert!(!d.prefs.dirty());
    })
    .unwrap();
    press(&mut cx, win, "home");
    press(&mut cx, win, "enter");
    win.read_with(&cx,|d,_|{
        assert_eq!(d.field(Form::Speaker,key),&json!({"agent":"codex","event":"questions","language":"Turkish","voice":{"tts":"system","system_voice":null}}));
        assert!(crate::speech_profiles::valid(&d.prefs.values["speech_profiles"]));
        assert!(d.field(Form::Speaker,"event/results").is_null());
    }).unwrap();
}

#[test]
fn picker_single_letters_cycle_scroll_and_never_apply_on_their_own() {
    use crate::ui::Overlay;
    let (mut cx, win) = open(Page::Speech);
    win.update(&mut cx, |d, w, cx| {
        let mut names = vec![
            "Samantha".to_string(),
            "Serena".into(),
            "Ava".into(),
            "Özge".into(),
        ];
        names.extend((0..24).map(|i| format!("B{i}")));
        d.profile_voices = json!({"system":names});
        d.handle(
            Intent::OpenPicker(Form::Speaker, "voice", "Voice model"),
            w,
            cx,
        );
    })
    .unwrap();
    draw(&mut cx, win);
    for (key, expected) in [
        ("s", "Samantha"),
        ("shift-s", "Serena"),
        ("s", "Samantha"),
        ("a", "Ava"),
        ("x", "Ava"),
        ("ö", "Özge"),
    ] {
        press(&mut cx, win, key);
        win.read_with(&cx, |d, _| {
            let Some(Overlay::Options(p)) = &d.overlay else {
                panic!()
            };
            assert_eq!(p.options[p.cursor]["system_voice"], expected);
            if expected == "Samantha" {
                assert!(p.scroll.offset().y < gpui::px(0.));
            }
            assert!(!d.prefs.dirty() && d.queued.is_none());
        })
        .unwrap();
    }
    press(&mut cx, win, "escape");
    win.read_with(&cx, |d, _| assert!(!d.prefs.dirty()))
        .unwrap();
}

#[test]
fn picker_single_letter_follows_visible_names_across_language_and_voice_steps() {
    let (mut cx, win) = open(Page::Speech);
    let form = Form::Speaker;
    let key = "event/questions";
    win.update(&mut cx, |d, w, cx| {
        d.handle(Intent::OpenPicker(form, key, "Questions"), w, cx)
    })
    .unwrap();
    draw(&mut cx, win);
    for k in ["t", "enter", "y", "enter"] {
        press(&mut cx, win, k);
    }
    win.read_with(&cx, |d, _| {
        assert!(d.overlay.is_none());
        assert_eq!(d.field(form, key)["language"], "Turkish");
        assert_eq!(d.field(form, key)["voice"]["system_voice"], "Yelda");
        assert!(d.queued.is_none());
    })
    .unwrap();
}
