//! Draw sample windows to an offscreen texture. No hooks, speech, network or profile access.
use super::{Desktop, setup_defaults, state::Page};
use gpui::{Bounds, WindowBounds, WindowKind, WindowOptions, prelude::*, px, size};
use serde_json::json;

#[cfg(test)]
mod keyboard_tests;

fn fixture(page: Page, quick: bool) -> Desktop {
    let mut app = Desktop {
        page,
        quick,
        online: true,
        info: json!({
            "runtime_version":env!("CARGO_PKG_VERSION"),"config_exists":true,
            "backend_options":[{"id":"system","available":true},{"id":"piper","ready":true,"available":true},{"id":"kokoro","requires_install":true}],
            "current":{"tts":"piper","speech_enabled":true,"attention_enabled":true,"volume_percent":70,"chime_volume_percent":50,"speak_mode":"final_only","line_language":"English","final_chime_enabled":true,"quiet_hours":"","max_queue_size":8,"max_spoken_chars":240,
              "maintenance":{"update_check_enabled":true,"cleanup_enabled":true,"update_check_interval_hours":24,"cleanup_interval_hours":24}},
            "ui_options":{"line_language":["English","Turkish"],"quiet_hours":[null,"22:00-08:00"],"max_spoken_chars":[120,240,300],"max_queue_size":[4,8,16],"update_check_interval_hours":[6,24],"cleanup_interval_hours":[24,168]},
            "status":{"watcher":{"ok":true},"audio_worker":{"idle_ok":true},"queue_jobs":0,"codex_hook_installed":true}
        }),
        release: json!({"latest":env!("CARGO_PKG_VERSION"),"available":false}),
        diagnostic: json!({"health":"Healthy","deliveries":[{"phase":"Final","state":"Completed","backend":"Piper"}]}),
        ..Default::default()
    };
    app.prefs.refresh(&app.info["current"]);
    app.integrations.refresh(&json!({
        "codex":{"registered":true,"enabled":true,"speak_mode":"inherit","subagents":false},
        "claude":{"registered":false,"enabled":false,"speak_mode":"inherit","subagents":false}
    }));
    app.setup = setup_defaults(&app.prefs.values);
    app
}

pub fn render() {
    let compact = std::env::args_os().skip(3).any(|arg| arg == "--compact");
    let claude = std::env::args_os().skip(3).any(|arg| arg == "--claude");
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
    gpui_platform::application()
        .with_quit_mode(gpui::QuitMode::Explicit)
        .run(move |cx| {
            cx.spawn(async move |cx| {
                for (page, quick) in Page::NAV
                    .into_iter()
                    .chain([Page::Setup, Page::Review])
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
