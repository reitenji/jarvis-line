//! Draw sample windows to an offscreen texture. No hooks, speech, network or profile access.
use super::{Desktop, state::Page};
use gpui::{Bounds, WindowBounds, WindowKind, WindowOptions, prelude::*, px, size};
use serde_json::json;

#[cfg(test)]
mod keyboard_tests;

#[test]
fn theme_previews_are_local_and_revert_to_saved_colors() {
    use gpui::TestAppContext;
    let mut cx = TestAppContext::single();
    let dark = |quick| {
        let mut view = fixture(Page::Advanced, quick);
        view.info["current"]["desktop_theme"] = "dark".into();
        view.prefs.refresh(&view.info["current"]);
        view
    };
    let settings = cx.open_window(size(px(640.), px(440.)), |_, _| dark(false));
    let tray = cx.open_window(size(px(302.), px(390.)), |_, _| dark(true));
    let render = |cx: &mut TestAppContext, win: gpui::WindowHandle<Desktop>| {
        cx.update_window(win.into(), |_, w, cx| w.draw(cx).clear(cx))
            .unwrap();
        win.read_with(cx, |view, _| view.palette).unwrap()
    };
    let initial = render(&mut cx, settings);
    settings
        .update(&mut cx, |view, _, cx| {
            view.select(super::Form::Settings, "desktop_theme", "light".into());
            cx.notify();
        })
        .unwrap();
    assert_ne!(render(&mut cx, settings), initial);
    assert_eq!(render(&mut cx, tray), initial);
    settings
        .update(&mut cx, |view, w, cx| {
            view.handle(super::Intent::Revert, w, cx)
        })
        .unwrap();
    assert_eq!(render(&mut cx, settings), initial);
}

#[cfg(all(test, debug_assertions))]
#[test]
fn waveform_moves_only_during_visible_playback() {
    use gpui::{TestAppContext, VisualTestContext, WindowVisibility};
    use std::time::Duration;
    let mut cx = TestAppContext::single();
    let win = cx.open_window(size(px(824.), px(696.)), |_, _| {
        fixture(Page::General, false)
    });
    let mut visual = VisualTestContext::from_window(win.into(), &cx);
    let mut heights = |cx: &mut TestAppContext| {
        cx.update_window(win.into(), |_, w, cx| w.draw(cx).clear(cx))
            .unwrap();
        let icon = visual
            .debug_bounds("jarvis-brand-mark")
            .expect("Original Jarvis icon");
        assert_eq!(icon.size, size(px(38.), px(38.)));
        visual.debug_bounds("summary-wave").map(|b| b.size.height)
    };
    let idle = heights(&mut cx);
    assert!(idle.is_none(), "An idle player must not show a signal");
    win.update(&mut cx, |view, _, cx| {
        view.set_playback(Some(crate::playback_marker::Playback::Anonymous), cx)
    })
    .unwrap();
    let start = heights(&mut cx);
    cx.executor().advance_clock(Duration::from_millis(175));
    let next = heights(&mut cx);
    assert_ne!(start, next);
    cx.simulate_window_visibility_change(win.into(), WindowVisibility::Hidden);
    let hidden = heights(&mut cx);
    assert!(!win.read_with(&cx, |view, _| view.animate_wave).unwrap());
    cx.simulate_window_visibility_change(win.into(), WindowVisibility::Visible);
    assert_ne!(heights(&mut cx), idle);
    cx.update(|app| app.set_reduce_motion(true));
    let reduced = heights(&mut cx);
    assert!(reduced.is_some());
    assert_eq!(reduced, hidden);
    cx.executor().advance_clock(Duration::from_millis(175));
    assert_eq!(heights(&mut cx), reduced);
    assert!(
        win.read_with(&cx, |view, _| view.speaking() && !view.animate_wave)
            .unwrap()
    );
    cx.update(|app| app.set_reduce_motion(false));
    win.update(&mut cx, |view, _, cx| view.set_playback(None, cx))
        .unwrap();
    assert_eq!(heights(&mut cx), idle);
}

#[cfg(all(test, debug_assertions))]
#[test]
fn tray_themes_fit_with_alerts_and_playback_controls() {
    use gpui::{TestAppContext, VisualTestContext};
    for (width, height) in [(302., 352.), (368., 352.), (302., 390.), (368., 454.)] {
        for theme in ["light", "dark"] {
            for speaking in [true, false] {
                let mut cx = TestAppContext::single();
                let win = cx.open_window(size(px(width), px(height)), move |_, _| {
                    let mut view = fixture(Page::General, true);
                    view.info["current"]["desktop_theme"] = theme.into();
                    view.info["current"]["speak_mode"] = "commentary_and_final".into();
                    view.info["status"]["speaking"] = speaking.into();
                    if !speaking {
                        view.info["current"]["snooze_until_ms"] =
                            (crate::runtime::millis() + 1_800_000).into();
                    }
                    view.prefs.refresh(&view.info["current"]);
                    view.message(
                        "Unable to start the voice worker. Try again from Settings.",
                        true,
                    );
                    view
                });
                cx.update_window(win.into(), |_, w, cx| w.draw(cx).clear(cx))
                    .unwrap();
                let mut visual = VisualTestContext::from_window(win.into(), &cx);
                let icon = visual
                    .debug_bounds("jarvis-brand-mark")
                    .expect("Original Jarvis icon");
                assert_eq!(icon.size, size(px(38.), px(38.)));
                assert_eq!(visual.debug_bounds("speaking-wave").is_some(), speaking);
                let mut previous = px(0.);
                for name in [
                    "quick-output",
                    "switch-quick-codex",
                    "snooze-controls",
                    "quick-notice",
                    "tray-actions",
                ] {
                    let bounds = visual.debug_bounds(name).expect(name);
                    assert!(
                        bounds.top() >= previous
                            && bounds.bottom() <= px(height)
                            && bounds.left() >= px(0.)
                            && bounds.right() <= px(width),
                        "{theme} {width} {name} {bounds:?} after {previous:?}"
                    );
                    previous = bounds.bottom();
                }
                win.read_with(&cx, |view, _| {
                    assert_eq!(
                        view.palette,
                        super::theme::Palette::resolve(Some(theme), Default::default())
                    );
                    assert!(!view.prefs.dirty());
                })
                .unwrap();
            }
        }
    }
}

fn fixture(page: Page, quick: bool) -> Desktop {
    let mut app = Desktop {
        page,
        quick,
        online: true,
        inspected_ms: Some(crate::runtime::millis()),
        info: json!({
            "runtime_version":env!("CARGO_PKG_VERSION"),"config_exists":true,
            "backend_options":[{"id":"system","available":true},{"id":"piper","ready":true,"available":true},{"id":"kokoro","requires_install":true}],
            "current":{"tts":"piper","speech_enabled":true,"attention_enabled":true,"volume_percent":70,"chime_volume_percent":50,"speak_mode":"final_only","line_language":"English","final_chime_enabled":true,"quiet_hours":"","max_queue_size":8,"max_spoken_chars":240,
              "desktop_theme":"system","game_mode":"off","repeat_window_seconds":0,"snooze_until_ms":0,
              "output_device":"","codex_piper_model":"","claude_piper_model":"","speech_profiles":[],"project_rules":[],
              "maintenance":{"update_check_enabled":true,"cleanup_enabled":true,"update_check_interval_hours":24,"cleanup_interval_hours":24}},
            "ui_options":{"line_language":["English","Turkish"],"quiet_hours":[null,"22:00-08:00"],"max_spoken_chars":[120,180,240,300],"max_queue_size":[4,8,16],"update_check_interval_hours":[6,24],"cleanup_interval_hours":[24,168]},
            "status":{"watcher":{"ok":true},"audio_worker":{"idle_ok":true},"queue_jobs":0,"codex_hook_installed":true,"speaking":false}
        }),
        speaker: json!("codex"),
        profile_voices: json!({"system":["Ava","Yelda"],"languages":{"Ava":"English","Yelda":"Turkish"}}),
        devices: json!([{"id":"fixture-speaker","name":"Speakers"}]),
        storage: json!({"eligible_files":0,"eligible_bytes":0}),
        release: json!({"latest":env!("CARGO_PKG_VERSION"),"available":false,"checked_ms":crate::runtime::millis()-120_000}),
        diagnostic: json!({"health":"healthy","generated_at_ms":crate::runtime::millis(),"deliveries":[
            {"phase":"final","source":"codex","state":"completed","session_id":"222222222222","updated_ts_ms":crate::runtime::millis()-2000,"backend":"piper","reason":"allowed","setting":"final_only"},
            {"phase":"final","source":"codex","state":"completed","session_id":"111111111111","updated_ts_ms":crate::runtime::millis()-4000,"backend":"piper","reason":"allowed","setting":"final_only"},
            {"phase":"commentary","source":"codex","state":"skipped","session_id":"222222222222","updated_ts_ms":crate::runtime::millis()-9000,"reason":"speak_mode","setting":"final_only"}
        ]}),
        ..Default::default()
    };
    app.voices = json!({
        "tts":"piper","model_name":"en_GB-jarvis-high.onnx","length_scale":1.25,
        "values":{"voice":"bm_george:70,bm_lewis:30","speed":1.08,"lang":"en-gb","warm_tts":true,"warm_tts_text":"Ready.","system_rate":200,"fallback_tts":null},
        "options":{"voice":["bm_george","bm_lewis"],"speed":[1.0,1.08],"lang":["en-gb","en-us"],"warm_tts_text":["Ready.","Speech ready."],"system_rate":[180,200],"fallback_tts":[null,"system"]},
        "models":[{"id":"kokoro","installed":false,"installable":true},{"id":"piper","installed":false,"installable":true}]
    });
    app.voice.refresh(&app.voices["values"]);
    app.library.data = json!({"bytes":64000000,"items":[
        {"id":"one","name":"Vishal · High","engine":"piper","managed":true,"installed":true,"active":true,"ready":true,"size":64000000,"language":"English","model":super::profiles::fixture_voice_path("/fixture/vishal.onnx"),"profile":{"piper_length_scale":1.25}},
        {"id":"two","name":"Kokoro v1.0","engine":"kokoro","managed":true,"installable":true,"language":"English","model":super::profiles::fixture_voice_path("/fixture/kokoro-v1.0.onnx"),"bank":super::profiles::fixture_voice_path("/fixture/voices.bin"),"profile":{"voice":"bf_emma","lang":"en-gb","speed":1.0}}
    ]});
    app.library.data["items"][0]["download_bytes"] = json!(64700000);
    app.library.data["items"][1]["download_bytes"] = json!(353746785);
    app.library.catalog = std::env::args_os().any(|a| a == "--catalog");
    let saved = app.info["current"].clone();
    app.info["default_users"] = crate::desktop_settings::default_users(&saved);
    crate::desktop_settings::populate(&mut app.info["current"], &saved);
    app.prefs.refresh(&app.info["current"]);
    app.integrations.refresh(&json!({
        "codex":{"registered":true,"enabled":true,"speak_mode":"inherit","subagents":false},
        "claude":{"registered":false,"enabled":false,"speak_mode":"inherit","subagents":false}
    }));
    app.begin_setup();
    app
}

#[test]
fn piper_never_offers_kokoro_or_system_fields_even_when_the_catalog_contains_them() {
    use super::Form;
    let mut view = fixture(Page::Models, false);
    for key in ["lang", "speed", "voice", "warm_tts_text", "system_rate"] {
        assert!(view.choices(Form::Voice, key).is_empty());
    }
    assert_eq!(view.choices(Form::Voice, "fallback_tts").len(), 2);
    view.select(Form::Voice, "warm_tts", false.into());
    view.select(Form::Settings, "tts", "kokoro".into());
    assert!(view.error);
    assert_eq!(view.prefs.values["tts"], "piper");
    view.voice.revert();
    view.voices["tts"] = "kokoro".into();
    assert_eq!(view.choices(Form::Voice, "lang").len(), 2);
    assert!(view.choices(Form::Voice, "system_rate").is_empty());
}

fn installed_profiles(view: &mut Desktop) {
    let items = &mut view.library.data["items"];
    items[0]["active"] = false.into();
    items[0]["assigned"] = true.into();
    items[1]["installed"] = true.into();
    items[1]["assigned"] = true.into();
    items[1]["ready"] = true.into();
    items[1]["installable"] = false.into();
    items[1]["size"] = 353746785.into();
    view.profile_voices["items"] = items.clone();
    let piper = crate::runtime::library_voice(&items[0]).unwrap();
    let kokoro = crate::runtime::library_voice(&items[1]).unwrap();
    view.library.data["bytes"] = 417746785.into();
    view.info["backend_options"][2] = json!({"id":"kokoro","available":true,"ready":true});
    let cfg = &mut view.info["current"];
    cfg["tts"] = "system".into();
    view.voices["tts"] = "system".into();
    cfg["speech_profiles"] = json!([
        {"agent":"codex","language":"English","pinned":true,"voice":kokoro},
        {"agent":"codex","language":"Turkish","voice":{"tts":"system","system_voice":"Yelda"}},
        {"agent":"claude","language":"English","pinned":true,"voice":piper}
    ]);
    cfg["integration_claude_enabled"] = true.into();
    cfg["integration_codex_attention_enabled"] = false.into();
    cfg["integration_codex_voice_boost"] = "normal".into();
    let users = crate::desktop_settings::default_users(&json!({
        "speech_profiles":cfg["speech_profiles"],
        "integration_codex_speak_mode":"final_only","integration_codex_volume_percent":70,
        "integration_codex_attention_enabled":false
    }));
    view.info["default_users"] = users;
    view.info["status"]["assistant_updates"] =
        json!({"codex":true,"claude":true,"antigravity":false});
    view.info["status"]["claude_hook_installed"] = true.into();
    view.integrations.refresh(&json!({
        "codex":{"registered":true,"enabled":true},
        "claude":{"registered":true,"enabled":true},
        "antigravity":{"registered":false,"enabled":false}
    }));
}

pub fn render() {
    let flag = |name: &str| std::env::args_os().skip(3).any(|arg| arg == name);
    let sample_state = flag("--sample-state");
    let migration = flag("--migration");
    let preview = flag("--sample-preview");
    let unavailable = flag("--unavailable") || flag("--missing-link");
    let missing_output = flag("--unavailable");
    let muted = flag("--muted");
    let compact = flag("--compact");
    let picker = flag("--picker");
    let automatic = flag("--automatic");
    let announcements = flag("--announcements");
    let conflict = flag("--conflict");
    let end = flag("--end");
    let claude = flag("--claude");
    let child_events = flag("--child-events");
    let show_events = child_events || flag("--speak-events") || (picker && flag("--length"));
    let show_style = flag("--speaking-style");
    let name_modes = flag("--name-modes");
    let speech_only = flag("--speech-only");
    let kokoro = flag("--kokoro");
    let external = flag("--external");
    let theme = if flag("--light") { "light" } else { "dark" };
    let duet = flag("--two-chats");
    let unplugged = flag("--output-lost");
    let unchecked = flag("--unchecked-output");
    let reduced = flag("--reduced-motion");
    let speaking = flag("--speaking") || duet;
    let snoozed = flag("--snoozed");
    let update = flag("--update");
    let error = flag("--error");
    let profiles = flag("--profiles");
    let single = flag("--single-approval");
    let denied = flag("--approval-needed");
    let quick_only = flag("--quick-only");
    let stopped = flag("--stopped");
    let stale = flag("--stale");
    let offline = flag("--offline");
    let queued = flag("--queued");
    let long = flag("--long");
    let edits = flag("--draft-scope");
    let details = flag("--details");
    let permission = flag("--permission");
    let opt_in = flag("--opt-in");
    let approved = flag("--approved");
    let focused = flag("--focused");
    let loading = flag("--loading");
    let empty = flag("--empty");
    let download = flag("--download");
    let other_language = profiles && flag("--other-language");
    let agents_muted = flag("--assistants-muted");
    let output = std::path::PathBuf::from(
        std::env::args_os()
            .nth(2)
            .expect("Output directory required"),
    );
    std::fs::create_dir(&output).expect("Choose an unused output directory");
    let log = output.join("render-error.log");
    std::panic::set_hook(Box::new(move |info| {
        use std::io::Write;
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log)
        {
            let _ = writeln!(file, "{info}");
        }
    }));
    let app = gpui_platform::application();
    #[cfg(target_os = "macos")]
    let hide = flag("--hide-dock");
    #[cfg(target_os = "macos")]
    let app = crate::shell::start_policy(app, !hide);
    app
        .with_quit_mode(gpui::QuitMode::Explicit)
        .run(move |cx| {
            if reduced {
                cx.set_reduce_motion(true);
            }
            cx.spawn(async move |cx| {
                for (page, quick) in Page::NAV
                    .into_iter()
                    .chain([Page::Sound,Page::Focus,Page::Advanced,Page::Setup, Page::Review, Page::Complete, Page::Models, Page::Storage])
                    .map(|page| (page, false))
                    .chain([(Page::General, true)])
                {
                    if quick_only && !quick { continue; }
                    if flag("--sound-only") && page!=Page::Sound {continue;}
                    if flag("--settings-only") && page.parent()!=Page::Settings {continue;}
                    if flag("--activity-only") && (quick || page != Page::Reliability) {continue;}
                    if speech_only && page!=Page::Speech { continue; }
                    if migration && (quick || !matches!(page, Page::General | Page::Library)) {
                        continue;
                    }
                    let extent = match (quick, compact) {
                        (true, true) => size(px(302.), px(352.)),
                        (true, false) => size(px(368.), px(352.)),
                        (false, true) => size(px(640.), px(440.)),
                        (false, false) => size(px(824.), px(696.)),
                    };
                    let extent=if !quick && flag("--middle") {size(px(719.),px(599.))}else{extent};
                    let name = if quick { "Quick" } else { page.name() };
                    let window = cx
                        .open_window(
                            WindowOptions {
                                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                                    Default::default(),
                                    extent,
                                ))),
                                #[cfg(target_os = "macos")]
                                window_background: gpui::WindowBackgroundAppearance::Blurred,
                                titlebar: None,
                                kind: WindowKind::PopUp,
                                show: false,
                                focus: false,
                                ..Default::default()
                            },
                            move |_window, cx| {
                                #[cfg(target_os = "macos")]
                                crate::shell::glass_backdrop(_window,quick);
                                cx.new(|cx| {
                                    let mut view = fixture(page, quick);
                                    #[cfg(target_os = "macos")]
                                    if page == Page::Sound && flag("--ducking-review") {
                                        view.ducking.toggle();
                                    }
                                    let setup = matches!(page,Page::Setup | Page::Review | Page::Complete);
                                    if matches!(page,Page::Setup | Page::Review | Page::Complete) {
                                        view.info["config_exists"] = false.into();
                                        view.info["current"]["tts"] = "system".into();
                                        view.info["status"]["codex_hook_installed"] = false.into();
                                        view.begin_setup();
                                        view.setup["start_runtime"]=opt_in.into();
                                        view.setup["test_voice"]=opt_in.into();
                                        if download && page!=Page::Complete {
                                            let package=view.library.data["items"][1].clone();
                                            view.profile_voices["items"]=json!([package]);
                                            let voice=crate::runtime::model_voice(&package).unwrap();
                                            view.select(super::Form::Setup,"voice",voice);
                                        }
                                        view.info["status"]["watcher"]=json!({"ok":opt_in && page==Page::Complete,"stopped":!opt_in || page!=Page::Complete});
                                        view.setup["advanced"] = announcements.into();
                                        if claude {
                                            view.select(super::Form::Setup,"agent_target",json!("claude"));
                                        }
                                        if page==Page::Complete {
                                            let agent=if claude {"claude"}else{"codex"};
                                            view.info["config_exists"]=true.into();
                                            view.info["status"][format!("{agent}_hook_installed")]=true.into();
                                            view.integrations.refresh(&json!({(agent):{"registered":true,"enabled":true}}));
                                            if announcements {
                                                view.info["status"]["speech_hooks"][agent]=json!({"current_session":true,"session_ms":crate::runtime::millis()-62_000,"sent":true,"outcome":"completed","outcome_ms":crate::runtime::millis()-2_000});
                                            } else if error {
                                                view.info["status"]["speech_hooks"][agent]=json!({"current_session":true,"outcome":"device_unavailable","outcome_ms":crate::runtime::millis()-2_000});
                                            } else if !claude && approved {
                                                view.hook_review=json!({"session":"trusted"});
                                            } else if !claude {
                                                view.hook_review=json!({"session":"untrusted","summary":"SessionStart · review required"});
                                            }
                                        }
                                        if conflict {
                                            view.profile_voices["account_rules"]=json!({"codex":{"file":"AGENTS.md","languages":["English"]}});
                                        }
                                        if automatic {
                                            view.select(super::Form::Setup,"line_language",json!("Turkish"));
                                        }
                                    }
                                    if page == Page::Speech {
                                        view.info["current"]["speech_profiles"] = json!([{
                                            "agent":"codex","language":"Turkish","pinned":true,
                                            "voice":{"tts":"system","system_voice":if cfg!(target_os = "macos") && (picker || compact) { None } else { Some("Yelda") }},
                                            "style":"Warm","instructions":"Use short sentences and address me by name."
                                        }]);
                                        if announcements {
                                            view.section = super::ProfileSection::Events;
                                            view.info["current"]["integration_codex_announce_speaker"] = json!("on_change");
                                            view.info["current"]["integration_codex_subagents"] = true.into();
                                        }
                                        if conflict {
                                            view.profile_voices["account_rules"]=json!({"codex":{"file":"AGENTS.md","languages":["English"]}});
                                            view.info["current"]["speech_profiles"][0]["voice"]["system_voice"]=json!("Ava");
                                        }
                                        if automatic {
                                            view.info["current"]["integration_codex_instruction_mode"] = json!("automatic");
                                            view.section = super::ProfileSection::Instructions;
                                        }
                                        view.prefs.refresh(&view.info["current"]);
                                    }
                                    if announcements && page==Page::Speech {
                                        let now=crate::runtime::millis();
                                        view.info["status"]["speech_hooks"]=json!({"codex":{"session_ms":now-62_000,"current_session":true,"sent":true,"played_ms":now-10_000,"outcome":"completed","outcome_ms":now-10_000}});
                                        view.connection_details=Some(crate::runtime::Assistant::Codex);
                                        view.hook_review=json!({"session":"trusted","permission":"modified","summary":"SessionStart · trusted   /   PermissionRequest · review changes"});
                                    }
                                    if external {
                                        view.info["backend_options"][2] = json!({"id":"kokoro","available":true,"ready":true});
                                    }
                                    if kokoro {
                                        view.info["current"]["tts"] = "kokoro".into();
                                        view.voices["tts"] = "kokoro".into();
                                        view.info["backend_options"][2] = json!({"id":"kokoro","available":true,"ready":true});
                                        view.voices["models"][0] = json!({"id":"kokoro","installed":true,"removable":false});
                                    }
                                    if update {
                                        view.release = json!({"latest":"1.4.0","available":true});
                                    }
                                    view.info["current"]["desktop_theme"] = theme.into();
                                    view.info["status"]["speaking"] = speaking.into();
                                    if snoozed {
                                        view.info["current"]["snooze_until_ms"] = (crate::runtime::millis() + 900_000).into();
                                    }
                                    if end {
                                        let path = if cfg!(windows) { r"C:\Projects\Sample app" } else { "/Projects/Sample app" };
                                        view.info["current"]["project_rules"] = json!([
                                            {"path":path,"mode":"commentary_and_final"}
                                        ]);
                                    }
                                    if sample_state {
                                        view.info["current"]["tts"] = "system".into();
                                        view.voices["tts"] = "system".into();
                                        view.info["current"]["integration_codex_enabled"] = false.into();
                                        view.info["current"]["integration_codex_speak_mode"] = "final_only".into();
                                        view.info["backend_options"][1]=json!({"id":"piper","requires_install":true});
                                        view.library.data["items"][0]["installed"]=false.into();
                                        view.library.data["items"][0]["active"]=false.into();
                                        view.library.data["items"][0]["ready"]=false.into();
                                        view.library.data["bytes"]=0.into();
                                        view.library.data["previous"]=json!([
                                            {"engine":"piper","directory":"piper-vishal","status":"verified",
                                              "pair":{"engine":"piper","model":"example.onnx","previous_proof":"fixture"}},
                                            {"engine":"kokoro","directory":"kokoro-models","status":"bank_mismatch"}
                                        ]);
                                        let mut links = view.integrations.values.clone();
                                        links["codex"]["enabled"]=false.into();
                                        view.integrations.refresh(&links);
                                    }
                                    if migration {
                                        view.info["current"]["tts"]="system".into();
                                        view.info["status"]["watcher"]["ok"]=false.into();
                                        view.library.data["migration_version"]=1.into();
                                        view.library.data["migration_notice"]=json!("e".repeat(64));
                                        view.library.data["voices_root"]=json!("~/Library/Application Support/Jarvis Line/Voices");
                                        view.library.data["previous"]=json!([
                                            {"engine":"piper","directory":"piper-vishal","status":"copied"},
                                            {"engine":"kokoro","directory":"kokoro-models","status":"bank_mismatch","referenced":true}
                                        ]);
                                        view.library.data["items"][0]["installed"]=true.into();
                                        view.library.data["items"][0]["ready"]=true.into();
                                        view.library.data["items"][0]["active"]=false.into();
                                        view.library.data["items"][0]["size"]=63521547.into();
                                        view.library.data["bytes"]=63521547.into();
                                        if kokoro {
                                            view.library.data["previous"][1]["status"]="replacement".into();
                                            let model=&mut view.library.data["items"][1];
                                            model["installed"]=true.into();
                                            model["installable"]=false.into();
                                            model["ready"]=true.into();
                                            model["size"]=353746785.into();
                                            view.library.data["bytes"]=417268332.into();
                                        }
                                    }
                                    if profiles && !setup {
                                        installed_profiles(&mut view);
                                        if name_modes && page==Page::Speech {
                                            view.info["current"]["integration_codex_announce_speaker"]="on_change".into();
                                            view.info["current"]["integration_codex_announce_project"]="every_update".into();
                                        }
                                        if show_events {view.section=super::ProfileSection::Events;}
                                        if show_style {view.section=super::ProfileSection::Style;}
                                        if child_events {
                                            let cfg=&mut view.info["current"];
                                            cfg["integration_codex_subagents"]=true.into();
                                            cfg["integration_codex_subagent_events"]=json!(["results","questions"]);
                                            cfg["integration_codex_speak_mode"]="commentary_and_final".into();
                                            cfg["integration_codex_attention_enabled"]=true.into();
                                            cfg["integration_codex_request_kind"]="permission_request".into();
                                        }
                                        if denied {view.hook_review=json!({"session":"untrusted"});}
                                        if single {
                                            view.info["status"]["assistant_updates"]["claude"]=false.into();
                                            view.info["current"]["integration_claude_enabled"]=false.into();
                                            view.integrations.before["claude"]["enabled"]=false.into();
                                            view.integrations.values["claude"]["enabled"]=false.into();
                                        }
                                    }
                                    if page==Page::Speech && claude {view.speaker="claude".into();}
                                    if other_language && !setup {
                                        view.info["current"]["speech_profiles"][0]["pinned"]=false.into();
                                        view.info["current"]["speech_profiles"][1]["pinned"]=true.into();
                                    }
                                    if agents_muted && !setup {
                                        for a in super::profiles::assistants() {
                                            let id=a.id();
                                            view.info["status"]["assistant_updates"][id]=false.into();
                                            view.integrations.before[id]["enabled"]=false.into();
                                            view.integrations.values[id]["enabled"]=false.into();
                                        }
                                    }
                                    if permission && !setup {
                                        view.hook_review=json!({"session":"untrusted","permission":"modified","summary":"SessionStart · review required"});
                                    }
                                    if unavailable && !setup {
                                        view.library.data["items"]=json!([
                                            {"id":"linked","name":"Original files","engine":"piper","origin":"linked","status":"unavailable","model":"/fixture/missing/model.onnx","pair_id":"a".repeat(64),"installed":true,"assigned":true,"ready":false,"language":"English","size":0},
                                            {"id":"copied","name":"Private pair","engine":"piper","origin":"copy","model":"/fixture/private/model.onnx","profile":{"piper_length_scale":1.25},"status":"ready","installed":true,"ready":true,"language":"English","size":64000000}
                                        ]);
                                        view.profile_voices["items"]=view.library.data["items"].clone();
                                        if missing_output {
                                            view.info["current"]["output_device"]="unplugged".into();
                                        }
                                        view.info["current"]["speech_profiles"]=json!([{"agent":"codex","language":"English","pinned":true,"voice":{"tts":"piper","piper_model_path":"/fixture/missing/model.onnx","piper_managed":false,"piper_length_scale":1.25}}]);
                                        view.info["status"]["speech_hooks"]["codex"]=json!({"current_session":true,"outcome":"model_unavailable","outcome_ms":crate::runtime::millis()-2000});
                                    }
                                    if long && !setup {
                                        let name = "Professional Studio Monitor · English (United Kingdom) · Extended high quality voice 2026";
                                        view.library.data["items"][0]["name"]=name.into();
                                        view.voices["model_name"]=name.into();
                                        view.devices[0]["name"]=name.into();
                                        view.info["current"]["output_device"]="fixture-speaker".into();
                                        view.info["current"]["speech_profiles"]=json!([{"agent":"codex","language":"English","pinned":true,"voice":{"tts":"system","system_voice":name}}]);
                                        view.profile_voices["system"]=json!([name,"Ava","Yelda"]);
                                        view.profile_voices["languages"][name]="English".into();
                                    }
                                    if details && page==Page::Library {
                                        let item=view.library.data["items"][0].clone();
                                        view.library_received(crate::runtime::Action::Library(json!({"op":"options"})),json!({"row":item,"options":{}}),cx);
                                    }
                                    if details && page==Page::Storage {
                                        view.storage=json!({"eligible_files":12,"eligible_bytes":21766400});
                                    }
                                    if queued && !setup {
                                        view.info["status"]["queue_jobs"]=2.into();
                                        view.info["status"]["audio_worker"]=json!({"running":true});
                                        view.diagnostic["deliveries"][0]["state"]="queued".into();
                                        view.diagnostic["deliveries"][1]["state"]="speaking".into();
                                        view.diagnostic["deliveries"][1]["source"]="antigravity".into();
                                        view.diagnostic["deliveries"][1]["session_id"]=serde_json::Value::Null;
                                    }
                                    if duet && !setup {
                                        view.playback=crate::playback_marker::Playback::parse(b"JL2 codex 111111111111\n");
                                        view.info["status"]["audio_worker"]=json!({"running":true});
                                        view.info["status"]["queue_jobs"]=1.into();
                                        view.info["status"]["speech_hooks"]["codex"]=json!({"current_session":true});
                                        view.diagnostic["deliveries"][0]["state"]="queued".into();
                                        view.diagnostic["deliveries"][1]["state"]="speaking".into();
                                    }
                                    if unchecked && !setup {
                                        view.info["current"]["output_device"]="fixture-speaker".into();
                                        view.devices=serde_json::Value::Null;
                                    }
                                    if unplugged && !setup {
                                        view.info["current"]["output_device"]="removed-speaker".into();
                                        view.diagnostic["deliveries"][0]["state"]="failed".into();
                                        view.diagnostic["deliveries"][0]["reason"]="audio_device_unavailable".into();
                                    }
                                    if stopped {
                                        view.info["status"]["watcher"]=json!({"ok":false,"stopped":true});
                                    }
                                    if stale {
                                        view.inspected_ms=Some(crate::runtime::millis()-91_000);
                                        view.diagnostic["generated_at_ms"]=(crate::runtime::millis()-91_000).into();
                                    }
                                    if offline {
                                        view.inspect_failed=true;
                                        view.online=false;
                                        view.message("Unable to check the runtime. Retry to get the latest status.",true);
                                    }
                                    if muted {
                                        view.info["current"]["speech_enabled"] = false.into();
                                    }
                                    if empty {
                                        view.diagnostic["deliveries"]=json!([]);
                                        view.library.data=json!({"items":[],"bytes":0});
                                        view.info["current"]["tts"]="system".into();
                                        view.voices["tts"]="system".into();
                                    }
                                    if loading {
                                        view.diagnostic=serde_json::Value::Null;
                                        view.storage=serde_json::Value::Null;
                                        view.library.data=serde_json::Value::Null;
                                        view.integrations=Default::default();
                                        view.pending=Some(crate::runtime::Action::Inspect);
                                    }
                                    view.prefs.refresh(&view.info["current"]);
                                    if edits && !quick {
                                        if page==Page::Speech || page==Page::Settings {
                                            view.select(super::Form::Speaker,"progress",true.into());
                                            if page==Page::Settings {view.select(super::Form::Settings,"volume_percent",50.into());}
                                            view.select(super::Form::Settings,"integration_codex_max_spoken_chars",180.into());
                                        }
                                    }
                                    if page==Page::Reliability && flag("--activity-only") {
                                        let events=view.diagnostic["deliveries"].as_array().unwrap().clone();
                                        view.diagnostic["deliveries"]=serde_json::Value::Array(events.into_iter().cycle().take(12).enumerate().map(|(i,mut event)| {
                                            event["updated_ts_ms"]=(crate::runtime::millis()-2000-5000*i as u64).into();
                                            event
                                        }).collect());
                                        view.history_expanded=flag("--expanded");
                                    }
                                    if (quick || page==Page::Sound) && flag("--auto-device") {
                                        view.devices=json!([{"id":"fixture-speaker","name":"MacBook Pro Speakers","is_default":true},{"id":"usb","name":"USB Headset"}]);
                                    }
                                    if quick && flag("--all-connected") {
                                        view.info["status"]["antigravity_hook_installed"]=true.into();
                                    }
                                    if picker && quick {
                                        view.overlay=super::keyboard::Picker::new(&view,super::Form::Settings,"output_device","Output device",view.output_options(),&view.info["current"]["output_device"]).map(super::Overlay::Options);
                                    }
                                    if picker && long && page==Page::Sound {
                                        let mut options=vec![json!({"id":"","name":"System default"})];
                                        options.extend(view.devices.as_array().into_iter().flatten().cloned());
                                        view.overlay=super::keyboard::Picker::new(&view,super::Form::Settings,"output_device","Output device",options,&view.info["current"]["output_device"]).map(super::Overlay::Options);
                                    }
                                    if picker && page==Page::Speech {
                                        let form=super::Form::Speaker;
                                        let (form,key,title)=if flag("--length") {(super::Form::Settings,"integration_codex_max_spoken_chars","Summary length")}else{(form,"voice","Voice and model")};
                                        let options=view.choices(form,key);
                                        view.overlay=super::keyboard::Picker::new(&view,form,key,title,options,view.field(form,key)).map(super::Overlay::Options);
                                    }
                                    if preview && !quick {
                                        if page==Page::Speech {
                                            view.review_sample(json!({"op":"preview_saved","assistant":"codex"}),cx);
                                        } else if page==Page::General {
                                            view.review_default(cx);
                                        }
                                    }
                                    if error && !quick {
                                        if page==Page::Reliability {
                                            view.diagnostic=serde_json::Value::Null;
                                        } else if page==Page::Updates {
                                            view.release=serde_json::Value::Null;
                                            view.message("Could not check for updates. Try again.",true);
                                        } else if page!=Page::Complete {
                                            view.message(if muted { "speech_disabled" } else { "device_unavailable" }, true);
                                        }
                                    }
                                    if flag("--question-picker") && page==Page::Speech {
                                        let key="event/questions";
                                        let form=super::Form::Speaker;
                                        if flag("--long") {view.info["ui_options"]["line_language"]=json!(["English","Turkish","French","Italian","Japanese","Chinese","German","Greek","Polish","Spanish","Finnish","Dutch"]);}
                                        let options=if flag("--question-model") {view.event_voices("questions",&json!("Turkish"))} else {view.choices(form,key)};
                                        view.overlay=super::keyboard::Picker::new(&view,form,key,"Questions",options,view.field(form,key)).map(super::Overlay::Options);
                                    }
                                    if flag("--new-release") {view.release=json!({"latest":"9.0.0","checked_ms":crate::runtime::millis()});}
                                    if flag("--event-voices") && page==Page::Speech {
                                        for event in ["questions","permissions"] {
                                            let key=if event=="questions"{"event/questions"}else{"event/permissions"};
                                            view.select(super::Form::Speaker,event,json!(true));
                                            view.select(super::Form::Speaker,key,view.event_voices(event,&json!("Turkish"))[0].clone());
                                        }
                                        view.info["current"]=view.prefs.values.clone();
                                        view.prefs.refresh(&view.info["current"]);
                                    }
                                    if show_events && page==Page::Speech && flag("--alerts") {
                                        let form=super::Form::Speaker;
                                        view.select(form,"notify/permissions",json!("chime:tap"));
                                        view.select(form,"notify/questions",json!("chime:glass"));
                                        view.info["current"]=view.prefs.values.clone();
                                        view.prefs.refresh(&view.info["current"]);
                                        if flag("--sound-choice") || flag("--mode-choice"){
                                            let key="notify/questions";
                                            let options=if flag("--mode-choice"){view.choices(form,key)}else{crate::speech_profiles::TONES.iter().map(|tone|json!(format!("chime:{tone}"))).collect()};
                                            let current=view.notification_selected(key,&options).unwrap();
                                            view.overlay=super::keyboard::Picker::new(&view,form,key,if flag("--mode-choice"){"Questions"}else{"Chime only"},options,&current).map(super::Overlay::Options);
                                        }
                                    }
                                    if quick && loading {
                                        let mut panel=Desktop{quick:true,pending:Some(crate::runtime::Action::Inspect),..Default::default()};
                                        if !empty {panel.sync_panel_context(&view);}
                                        view=panel;
                                    }
                                    if quick && error {
                                        view.message("Unable to start the voice worker. Try again from Settings.", true);
                                    }
                                    view
                                })
                            },
                        )
                        .await
                        .expect("Create offscreen window");
                    #[cfg(target_os = "macos")]
                    cx.update(|cx| assert_eq!(cx.graphical_environment().is_none(), hide));
                    #[cfg(target_os="macos")]
                    if quick {
                        // AppKit applies the measured menu size on the next event loop turn.
                        let before=cx.update(|cx| cx.update_window(window.into(),|_,w,cx|{
                            let top=w.bounds().top();
                            w.draw(cx).clear(cx);
                            top
                        }).unwrap());
                        cx.background_executor().timer(std::time::Duration::from_millis(100)).await;
                        cx.update(|cx| cx.update_window(window.into(),|_,w,_|{
                            assert!((w.bounds().top()-before).abs()<=px(1.),"menu moved from {before:?} to {:?}",w.bounds());
                            assert_eq!(w.bounds().size,w.viewport_size());
                        }).unwrap());
                    }
                    // Windows defers its initial placement for a hidden HWND.
                    #[cfg(windows)]
                    {
                        cx.update(|cx| {
                            cx.update_window(window.into(), |_, window, _| window.resize(extent))
                                .expect("Size offscreen window");
                        });
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(100))
                            .await;
                    }
                    cx.update(|cx| {
                        cx.update_window(window.into(), |_, window, cx| {
                            window.draw(cx).clear(cx);
                            if end && !quick {
                                window.dispatch_keystroke(gpui::Keystroke::parse("end").unwrap(), cx);
                                window.draw(cx).clear(cx);
                            }
                            if focused {
                                window.dispatch_keystroke(gpui::Keystroke::parse("tab").unwrap(),cx);
                                window.draw(cx).clear(cx);
                            }
                            let frame = window.render_to_image().expect("Render offscreen");
                            frame
                                .save(output.join(format!("{name}.png")))
                                .expect("Save rendered window");
                            window.remove_window();
                        })
                        .expect("Access offscreen window");
                    });
                }
                cx.update(|cx| cx.quit());
            })
            .detach();
        })
}
