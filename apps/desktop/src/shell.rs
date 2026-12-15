//! The native tray outlives all GPUI windows. Only user requests open a window.
use crate::{runtime::Action, ui::Desktop};
use async_channel::Sender;
use gpui::{
    AnyWindowHandle, App, AppContext, Bounds, DisplayId, Entity, Global, Pixels, QuitMode, Size,
    TitlebarOptions, Window, WindowBounds, WindowKind, WindowOptions, px, size,
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tray_icon::{
    Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem},
};

mod hotkey;
mod placement;
#[cfg(windows)]
#[path = "shell/windows.rs"]
mod platform;
#[cfg(target_os = "macos")]
#[path = "shell/macos.rs"]
mod platform;
#[cfg(all(feature = "visual-tests", target_os = "macos"))]
pub(crate) use platform::start_policy;

enum Request {
    Playback(Option<u32>),
    ShortcutBusy,
    Toggle(tray_icon::Rect),
    Settings(SettingsSource),
    Listen,
    Test,
    Quit,
}

enum SettingsSource {
    Startup,
    Reopen,
    Tray,
}

impl SettingsSource {
    fn display(
        self,
        panel: Option<DisplayId>,
        tray: impl FnOnce() -> Option<DisplayId>,
    ) -> Option<DisplayId> {
        match self {
            Self::Tray => panel.or_else(tray),
            Self::Startup | Self::Reopen => panel,
        }
    }
}

struct Tray {
    icon: TrayIcon,
    settings: MenuItem,
    listen: MenuItem,
}

struct Shell {
    tray: Option<Tray>,
    listening: Option<bool>,
    taskbar: bool,
    // Keep the draft and any ongoing actions alive when Settings is closed.
    desktop: Entity<Desktop>,
    settings: Option<AnyWindowHandle>,
    settings_opening: bool,
    panel: Option<AnyWindowHandle>,
    panel_opening: bool,
    blurred: Option<Instant>,
}

impl Global for Shell {}

pub fn run() {
    let tray_only = std::env::args_os().skip(1).any(|arg| arg == "--tray");
    let (tx, rx) = async_channel::unbounded();
    #[cfg(windows)]
    if platform::reopened(&tx, tray_only) {
        return;
    }

    let app = gpui_platform::application().with_quit_mode(QuitMode::Explicit);
    let taskbar = platform::load_taskbar();
    #[cfg(target_os = "macos")]
    let app = platform::start_policy(app, taskbar);
    let reopen = tx.clone();
    app.on_reopen(move |cx| {
        if cx.has_global::<Shell>() {
            let _ = reopen.try_send(Request::Settings(SettingsSource::Reopen));
        }
    });
    app.run(move |cx| {
        let mut tray_error = None;
        let tray = match Tray::new(tx.clone()) {
            Ok(tray) => Some(tray),
            Err(error) => {
                eprintln!("Could not create the Jarvis Line tray icon: {error}");
                if tray_only {
                    cx.quit();
                    return;
                }
                cx.set_quit_mode(QuitMode::LastWindowClosed);
                tray_error = Some(format!(
                    "Tray unavailable. Closing Settings will quit Jarvis Line. {error}"
                ));
                None
            }
        };
        let desktop = cx.new(|cx| Desktop::new(false, cx));
        if let Some(error) = tray_error {
            desktop.update(cx, |app, _| app.message(error, true));
        }
        cx.set_global(Shell {
            tray,
            listening: None,
            taskbar,
            desktop,
            settings: None,
            settings_opening: false,
            panel: None,
            panel_opening: false,
            blurred: None,
        });
        if !std::env::args_os().any(|arg| arg == "--runtime") {
            #[cfg(windows)]
            hotkey::install(tx);
            #[cfg(target_os = "macos")]
            hotkey::install(tx, cx);
        }
        cx.on_window_closed(|cx, id| {
            let shell = cx.global_mut::<Shell>();
            if shell.panel.is_some_and(|w| w.window_id() == id) {
                shell.panel = None;
            }
            if shell.settings.is_some_and(|w| w.window_id() == id) {
                shell.settings = None;
            }
        })
        .detach();
        cx.observe_keystrokes(|event, window, cx| {
            if event.keystroke.key == "escape"
                && cx
                    .global::<Shell>()
                    .panel
                    .is_some_and(|panel| panel.window_id() == window.window_handle().window_id())
            {
                close(window, cx);
            }
        })
        .detach();
        cx.spawn(async move |cx| {
            while let Ok(request) = rx.recv().await {
                cx.update(|cx| match request {
                    Request::Playback(minutes) => {
                        let desktop = cx.global::<Shell>().desktop.clone();
                        desktop.update(cx, |app, cx| app.interrupt(minutes, cx));
                    }
                    Request::ShortcutBusy => {
                        let desktop = cx.global::<Shell>().desktop.clone();
                        desktop.update(cx, |app, cx| {
                            app.shortcut_busy = true;
                            app.message(
                                "Shortcut unavailable. Use Stop speaking in the tray menu.",
                                true,
                            );
                            cx.notify();
                        });
                    }
                    Request::Toggle(rect) => toggle(rect, cx),
                    Request::Settings(source) => cx.defer(move |cx| show_settings(source, cx)),
                    Request::Test => dispatch(Action::TestVoice, cx),
                    Request::Listen => {
                        if let Some(on) = cx.global::<Shell>().listening {
                            dispatch(Action::Listen(!on), cx);
                        }
                    }
                    Request::Quit => quit(cx),
                });
            }
        })
        .detach();
        schedule_refresh(cx);
        if !tray_only {
            show_settings(SettingsSource::Startup, cx);
        }
    });
}

fn dispatch(action: Action, cx: &mut App) {
    let desktop = cx.global::<Shell>().desktop.clone();
    desktop.update(cx, |view, cx| view.dispatch(action, cx));
}

pub fn refresh_tray(cx: &mut App) {
    dispatch(Action::Inspect, cx);
}

pub fn sync_panel(data: &serde_json::Value, cx: &mut App) {
    if let Some(handle) = cx
        .try_global::<Shell>()
        .and_then(|s| s.panel)
        .and_then(|p| p.downcast::<Desktop>())
    {
        let _ = handle.update(cx, |view, _, cx| view.sync_snapshot(data.clone(), cx));
    }
}

fn marker_active(path: &std::path::Path) -> bool {
    path.symlink_metadata().is_ok_and(|m| {
        m.is_file()
            && m.len() == 4
            && m.modified()
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age < Duration::from_secs(90))
    })
}

fn schedule_refresh(cx: &App) {
    // The audio worker owns this short-lived marker. Never start a CLI process
    // to animate the waveform. No filesystem polling while both views are closed.
    if let Some(marker) = std::env::home_dir().map(|p| p.join(".codex/hooks/.jarvis-speaking")) {
        cx.spawn(async move |cx| {
            loop {
                let open = cx.update(|cx| {
                    let s = cx.global::<Shell>();
                    s.panel.is_some() || s.settings.is_some()
                });
                if open {
                    let path = marker.clone();
                    let active = cx
                        .background_spawn(async move { marker_active(&path) })
                        .await;
                    cx.update(|cx| {
                        let s = cx.global::<Shell>();
                        let desktop = s.desktop.clone();
                        let panel = s.panel.and_then(|w| w.downcast::<Desktop>());
                        desktop.update(cx, |view, cx| view.set_speaking(active, cx));
                        if let Some(panel) = panel {
                            let _ = panel.update(cx, |view, _, cx| view.set_speaking(active, cx));
                        }
                    });
                }
                cx.background_executor()
                    .timer(Duration::from_millis(if open { 160 } else { 1000 }))
                    .await;
            }
        })
        .detach();
    }
    cx.spawn(async |cx| {
        let mut last = Instant::now();
        loop {
            cx.background_executor()
                .timer(Duration::from_secs(10))
                .await;
            cx.update(|cx| {
                // The main desktop exists before the first window is opened.
                // Keep its native menu in sync even with --tray or all windows closed.
                let s = cx.global::<Shell>();
                if s.settings.is_some()
                    || s.panel.is_some()
                    || last.elapsed() >= Duration::from_secs(60)
                {
                    last = Instant::now();
                    refresh_tray(cx);
                }
            });
        }
    })
    .detach();
    // The native runtime owns the schedule. Stagger its tick and the UI refresh
    // so an in-flight read cannot starve maintenance.
    cx.spawn(async |cx| {
        cx.background_executor().timer(Duration::from_secs(5)).await;
        loop {
            cx.update(|cx| dispatch(Action::Maintenance, cx));
            cx.background_executor()
                .timer(Duration::from_secs(60))
                .await;
        }
    })
    .detach();
}

pub fn settings(cx: &mut App) {
    // A panel click comes from inside a GPUI window update. Release that
    // borrow before removing the popup and activating Settings.
    cx.defer(|cx| show_settings(SettingsSource::Tray, cx));
}

fn settings_min_size(available: Size<Pixels>) -> Size<Pixels> {
    // GPUI caps centered windows to the work area. The native resize minimum
    // must not grow them back beyond it on small or high-DPI displays.
    size(px(700.), px(565.)).min(&available)
}

fn show_settings(source: SettingsSource, cx: &mut App) {
    // Keep the new Settings window on the same monitor as its launcher.
    let panel = cx.global::<Shell>().panel;
    let panel_display = panel.and_then(|panel| {
        panel
            .update(cx, |_, window, cx| {
                let display = window.display(cx);
                window.remove_window();
                display.map(|display| display.id())
            })
            .ok()
            .flatten()
    });
    if !matches!(source, SettingsSource::Startup) {
        dispatch(Action::Inspect, cx);
    }
    if let Some(handle) = cx.global::<Shell>().settings
        && handle
            .update(cx, |_, window, cx| platform::activate(window, cx))
            .is_ok()
    {
        return;
    }
    if cx.global::<Shell>().settings_opening {
        return;
    }
    cx.global_mut::<Shell>().settings_opening = true;
    let display_id = source.display(panel_display, || {
        let icon = &cx.global::<Shell>().tray.as_ref()?.icon;
        platform::anchor(icon, icon.rect()?, cx).map(|(id, _)| id)
    });
    let bounds = Bounds::centered(display_id, size(px(824.), px(696.)), cx);
    let options = WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some("Jarvis Line".into()),
            appears_transparent: cfg!(windows),
            ..Default::default()
        }),
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        display_id,
        window_min_size: Some(settings_min_size(bounds.size)),
        is_minimizable: !cfg!(windows),
        ..Default::default()
    };
    let task = cx.open_window(options, |window, cx| {
        let shell = cx.global_mut::<Shell>();
        shell.settings = Some(window.window_handle());
        let desktop = shell.desktop.clone();
        #[cfg(windows)]
        if !shell.taskbar {
            window.defer(cx, |window, cx| {
                if let Err(error) = platform::set_style(window, false) {
                    let desktop = cx.global::<Shell>().desktop.clone();
                    desktop.update(cx, |view, cx| {
                        view.message(format!("Unable to apply taskbar preference. {error}"), true);
                        cx.notify()
                    });
                }
            });
        }
        desktop
    });
    cx.spawn(async move |cx| {
        let result = task.await;
        cx.update(|cx| {
            cx.global_mut::<Shell>().settings_opening = false;
            #[cfg(target_os = "macos")]
            if result.is_ok() {
                // Read live preference: the user can toggle while a window opens.
                platform::apply(shows_taskbar(cx), cx);
            }
            if let Err(error) = result {
                eprintln!("Unable to open Jarvis Line settings: {error}");
                tray_message("Settings failed · Retry", cx);
                if cx.global::<Shell>().tray.is_none() {
                    cx.quit();
                }
            }
        });
    })
    .detach();
    #[cfg(target_os = "macos")]
    cx.activate(true);
}

fn toggle(rect: tray_icon::Rect, cx: &mut App) {
    if let Some(panel) = cx.global::<Shell>().panel
        && panel
            .update(cx, |_, window, _| window.remove_window())
            .is_ok()
    {
        return;
    }
    let shell = cx.global_mut::<Shell>();
    // Clicking the tray while a panel is active may send blur before mouse-up.
    if shell.panel_opening
        || shell
            .blurred
            .take()
            .is_some_and(|when| when.elapsed() < Duration::from_millis(300))
    {
        return;
    }
    shell.panel_opening = true;
    let tray = cx
        .global::<Shell>()
        .tray
        .as_ref()
        .expect("tray event requires a tray");
    let (display_id, bounds) = placement::panel(&tray.icon, rect, cx);
    let options = WindowOptions {
        kind: WindowKind::PopUp,
        titlebar: None,
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        display_id,
        is_movable: false,
        is_minimizable: false,
        is_resizable: false,
        ..Default::default()
    };
    let task = cx.open_window(options, |window, cx| {
        cx.global_mut::<Shell>().panel = Some(window.window_handle());
        cx.new(|cx| {
            cx.observe_window_activation(window, |_, window, cx| {
                if !window.is_window_active() {
                    cx.global_mut::<Shell>().blurred = Some(Instant::now());
                    window.remove_window();
                }
            })
            .detach();
            Desktop::new(true, cx)
        })
    });
    cx.spawn(async move |cx| {
        let result = task.await;
        cx.update(|cx| cx.global_mut::<Shell>().panel_opening = false);
        if let Err(error) = result {
            eprintln!("Unable to open the Jarvis Line quick panel: {error}");
            cx.update(|cx| tray_message("Panel failed · Open settings", cx));
        }
    })
    .detach();
}

pub fn close(window: &mut Window, _cx: &mut App) {
    window.remove_window();
}

pub fn quit(cx: &mut App) {
    cx.quit();
}

pub fn shows_taskbar(cx: &App) -> bool {
    cx.try_global::<Shell>().is_none_or(|s| s.taskbar)
}

pub fn has_tray(cx: &App) -> bool {
    cx.try_global::<Shell>()
        .is_none_or(|shell| shell.tray.is_some())
}

pub fn set_taskbar(show: bool, window: &mut Window, cx: &mut App) -> Result<(), String> {
    platform::save_taskbar(show, window, cx)?;
    cx.global_mut::<Shell>().taskbar = show;
    Ok(())
}

fn tray_message(label: &str, cx: &App) {
    if let Some(tray) = cx.try_global::<Shell>().and_then(|s| s.tray.as_ref()) {
        tray.settings.set_text(label);
        if let Err(error) = tray.icon.set_tooltip(Some(label)) {
            eprintln!("Could not update the tray tooltip: {error}");
        }
    }
}

pub fn report_runtime_error(action: &Action, cx: &App) {
    let label = match action {
        Action::Listen(true) => "Start failed · Open settings",
        Action::Listen(false) => "Stop failed · Open settings",
        Action::TestVoice => "Voice test failed · Open settings",
        Action::Inspect => "Runtime unavailable · Open settings",
        _ => "Action failed · Open settings",
    };
    tray_message(label, cx);
}

pub fn clear_runtime_error(cx: &App) {
    tray_message("Open Jarvis Line", cx);
}

fn listen_label(on: Option<bool>) -> (&'static str, bool) {
    match on {
        Some(true) => ("Stop listening", true),
        Some(false) => ("Start listening", true),
        None => ("Runtime unavailable", false),
    }
}

pub fn set_listening(on: Option<bool>, cx: &mut App) {
    if !cx.has_global::<Shell>() {
        return;
    }
    let shell = cx.global_mut::<Shell>();
    if shell.listening == on && on.is_some() {
        return;
    }
    let recovered = shell.listening.is_none() && on.is_some();
    shell.listening = on;
    if let Some(tray) = &shell.tray {
        let (label, enabled) = listen_label(on);
        tray.listen.set_text(label);
        tray.listen.set_enabled(enabled);
    }
    if recovered {
        clear_runtime_error(cx);
    }
}

impl Tray {
    fn new(tx: Sender<Request>) -> Result<Self, Box<dyn std::error::Error>> {
        let listen = MenuItem::with_id("listen", "Listening status…", false, None);
        let settings = MenuItem::with_id("settings", "Open Jarvis Line", true, None);
        let menu = Menu::with_items(&[
            &settings,
            &PredefinedMenuItem::separator(),
            &listen,
            &MenuItem::with_id("silence", "Stop speaking", true, None),
            &MenuItem::with_id("snooze15", "Pause for 15 minutes", true, None),
            &MenuItem::with_id("snooze30", "Pause for 30 minutes", true, None),
            &MenuItem::with_id("snooze60", "Pause for 1 hour", true, None),
            &MenuItem::with_id("resume", "Resume speech", true, None),
            &PredefinedMenuItem::separator(),
            &MenuItem::with_id("test", "Test voice", true, None),
            &PredefinedMenuItem::separator(),
            &MenuItem::with_id("quit", "Quit manager", true, None),
        ])?;
        let builder = TrayIconBuilder::new()
            .with_tooltip("Jarvis Line")
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_menu_on_right_click(true);
        #[cfg(target_os = "macos")]
        let builder = builder.with_icon_templated(waveform()?);
        #[cfg(windows)]
        // GPUI loads resource 1 for the window and taskbar. Use that same
        // multi-resolution application icon for the notification area.
        let builder = builder.with_icon(Icon::from_resource(1, None)?);
        let icon = builder.build()?;
        let menu_tx = tx.clone();
        let _ = MenuEvent::set_event_handler(Some(Arc::new(move |event| {
            let request = match event.id.0.as_str() {
                "settings" => Request::Settings(SettingsSource::Tray),
                "listen" => Request::Listen,
                "silence" => Request::Playback(None),
                "snooze15" => Request::Playback(Some(15)),
                "snooze30" => Request::Playback(Some(30)),
                "snooze60" => Request::Playback(Some(60)),
                "resume" => Request::Playback(Some(0)),
                "test" => Request::Test,
                "quit" => Request::Quit,
                _ => return,
            };
            let _ = menu_tx.try_send(request);
        })));
        TrayIconEvent::set_event_handler(Some(move |event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                rect,
                ..
            } = event
            {
                let _ = tx.try_send(Request::Toggle(rect));
            }
        }));
        Ok(Self {
            icon,
            settings,
            listen,
        })
    }
}

// Keep the Mac menu bar's original template waveform for system tinting.
#[cfg(target_os = "macos")]
fn waveform() -> Result<Icon, tray_icon::BadIcon> {
    let mut rgba = Vec::with_capacity(32 * 32 * 4);
    for y in 0..32 {
        for x in 0..32 {
            let distance = [4., 8., 13., 7., 4.]
                .iter()
                .enumerate()
                .map(|(i, &half_height)| {
                    let dx = x as f32 + 0.5 - (4. + 6. * i as f32);
                    let dy = ((y as f32 + 0.5 - 16.).abs() - half_height).max(0.);
                    dx.hypot(dy)
                })
                .fold(f32::INFINITY, f32::min);
            let alpha = (255. * (2.4 - distance).clamp(0., 1.)) as u8;
            rgba.extend([76, 183, 248, alpha]);
        }
    }
    Icon::from_rgba_with_scale(rgba, 32, 32, 2.)
}

#[cfg(test)]
mod tests {
    #[test]
    fn waveform_only_detects_a_fresh_worker_marker() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join(".jarvis-speaking");
        assert!(!super::marker_active(&p));
        std::fs::write(&p, b"JL1\n").unwrap();
        assert!(super::marker_active(&p));
        let file = std::fs::File::options().write(true).open(&p).unwrap();
        file.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(120))
            .unwrap();
        assert!(!super::marker_active(&p));
    }
    use super::*;

    #[test]
    fn settings_follow_the_panel_or_tray_menu_but_not_an_unrelated_launch() {
        let panel = Some(DisplayId::new(1));
        let tray = Some(DisplayId::new(2));
        assert_eq!(SettingsSource::Tray.display(panel, || tray), panel);
        assert_eq!(SettingsSource::Tray.display(None, || tray), tray);
        assert_eq!(SettingsSource::Tray.display(None, || None), None);
        assert_eq!(SettingsSource::Startup.display(None, || tray), None);
        assert_eq!(SettingsSource::Reopen.display(None, || tray), None);
    }

    #[test]
    fn settings_minimum_fits_the_selected_work_area() {
        for (available, minimum) in [
            ((824., 696.), (700., 565.)),
            ((824., 512.), (700., 512.)),
            ((650., 696.), (650., 565.)),
            ((640., 440.), (640., 440.)),
        ] {
            assert_eq!(
                settings_min_size(size(px(available.0), px(available.1))),
                size(px(minimum.0), px(minimum.1)),
            );
        }
    }

    #[test]
    fn an_unavailable_runtime_cannot_leave_an_active_tray_action() {
        assert_eq!(listen_label(Some(true)), ("Stop listening", true));
        assert_eq!(listen_label(Some(false)), ("Start listening", true));
        assert_eq!(listen_label(None), ("Runtime unavailable", false));
    }
}
