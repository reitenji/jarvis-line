//! Draw sample windows to an offscreen texture. No hooks, speech, network or profile access.
use super::{Desktop, setup_defaults, state::Page};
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
        visual.debug_bounds("summary-wave").unwrap().size.height
    };
    let idle = heights(&mut cx);
    win.update(&mut cx, |view, _, cx| view.set_speaking(true, cx))
        .unwrap();
    let start = heights(&mut cx);
    cx.executor().advance_clock(Duration::from_millis(175));
    let next = heights(&mut cx);
    assert_ne!(start, next);
    cx.simulate_window_visibility_change(win.into(), WindowVisibility::Hidden);
    assert_eq!(heights(&mut cx), idle);
    cx.simulate_window_visibility_change(win.into(), WindowVisibility::Visible);
    assert_ne!(heights(&mut cx), idle);
    win.update(&mut cx, |view, _, cx| view.set_speaking(false, cx))
        .unwrap();
    assert_eq!(heights(&mut cx), idle);
}

#[cfg(all(test, debug_assertions))]
#[test]
fn tray_themes_fit_with_alerts_and_playback_controls() {
    use gpui::{TestAppContext, VisualTestContext};
    for (width, height) in [(302., 390.), (368., 454.)] {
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
                    "snooze-controls",
                    "quick-notice",
                    "playback-controls",
                    "tray-actions",
                ] {
                    let bounds = visual.debug_bounds(name).expect("visible controls");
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
        info: json!({
            "runtime_version":env!("CARGO_PKG_VERSION"),"config_exists":true,
            "backend_options":[{"id":"system","available":true},{"id":"piper","ready":true,"available":true},{"id":"kokoro","requires_install":true}],
            "current":{"tts":"piper","speech_enabled":true,"attention_enabled":true,"volume_percent":70,"chime_volume_percent":50,"speak_mode":"final_only","line_language":"English","final_chime_enabled":true,"quiet_hours":"","max_queue_size":8,"max_spoken_chars":240,
              "desktop_theme":"system","game_mode":"off","repeat_window_seconds":0,"snooze_until_ms":0,
              "output_device":"","codex_piper_model":"","claude_piper_model":"","project_rules":[],
              "maintenance":{"update_check_enabled":true,"cleanup_enabled":true,"update_check_interval_hours":24,"cleanup_interval_hours":24}},
            "ui_options":{"line_language":["English","Turkish"],"quiet_hours":[null,"22:00-08:00"],"max_spoken_chars":[120,240,300],"max_queue_size":[4,8,16],"update_check_interval_hours":[6,24],"cleanup_interval_hours":[24,168]},
            "status":{"watcher":{"ok":true},"audio_worker":{"idle_ok":true},"queue_jobs":0,"codex_hook_installed":true,"speaking":false}
        }),
        devices: json!([{"id":"fixture-speaker","name":"Speakers"}]),
        release: json!({"latest":env!("CARGO_PKG_VERSION"),"available":false}),
        diagnostic: json!({"health":"Healthy","deliveries":[
            {"phase":"final","source":"codex","state":"Completed","backend":"Piper","reason":"allowed","setting":"final_only"},
            {"phase":"commentary","source":"codex","state":"Skipped","reason":"speak_mode","setting":"final_only"}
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
        {"id":"one","name":"Vishal · High","engine":"piper","managed":true,"installed":true,"active":true,"ready":true,"size":64000000,"language":"English"},
        {"id":"two","name":"Kokoro v1.0","engine":"kokoro","managed":true,"installable":true,"language":"English"}
    ]});
    app.library.data["items"][0]["download_bytes"] = json!(64700000);
    app.library.data["items"][1]["download_bytes"] = json!(353746785);
    app.library.catalog = std::env::args_os().any(|a| a == "--catalog");
    app.prefs.refresh(&app.info["current"]);
    app.integrations.refresh(&json!({
        "codex":{"registered":true,"enabled":true,"speak_mode":"inherit","subagents":false},
        "claude":{"registered":false,"enabled":false,"speak_mode":"inherit","subagents":false}
    }));
    app.setup = setup_defaults(&app.prefs.values);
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

pub fn render() {
    let flag = |name: &str| std::env::args_os().skip(3).any(|arg| arg == name);
    let compact = flag("--compact");
    let end = flag("--end");
    let claude = flag("--claude");
    let kokoro = flag("--kokoro");
    let external = flag("--external");
    let theme = if flag("--light") { "light" } else { "dark" };
    let speaking = flag("--speaking");
    let snoozed = flag("--snoozed");
    let update = flag("--update");
    let error = flag("--error");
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
            cx.spawn(async move |cx| {
                for (page, quick) in Page::NAV
                    .into_iter()
                    .chain([Page::Setup, Page::Review, Page::Models,Page::Library])
                    .map(|page| (page, false))
                    .chain([(Page::General, true)])
                {
                    let extent = match (quick, compact) {
                        (true, true) => size(px(302.), px(390.)),
                        (true, false) => size(px(368.), px(454.)),
                        (false, true) => size(px(640.), px(440.)),
                        (false, false) => size(px(824.), px(696.)),
                    };
                    let name = if quick { "Quick" } else { page.name() };
                    let window = cx
                        .open_window(
                            WindowOptions {
                                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                                    Default::default(),
                                    extent,
                                ))),
                                titlebar: None,
                                kind: WindowKind::PopUp,
                                show: false,
                                focus: false,
                                ..Default::default()
                            },
                            move |_, cx| {
                                cx.new(|_| {
                                    let mut view = fixture(page, quick);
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
                                    view.prefs.refresh(&view.info["current"]);
                                    if quick && error {
                                        view.message("Unable to start the voice worker. Try again from Settings.", true);
                                    }
                                    if claude {
                                        view.setup["agent_target"] = "claude".into();
                                        view.setup["install_claude_hook"] = true.into();
                                    }
                                    view
                                })
                            },
                        )
                        .await
                        .expect("Create offscreen window");
                    #[cfg(target_os = "macos")]
                    cx.update(|cx| assert_eq!(cx.graphical_environment().is_none(), hide));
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
