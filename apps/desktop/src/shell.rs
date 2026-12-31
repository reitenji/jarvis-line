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
pub(crate) use platform::{glass_backdrop, start_policy};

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
                    Request::Test => preview(cx),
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

pub fn panel_open(cx: &App) -> bool {
    cx.try_global::<Shell>()
        .is_some_and(|shell| shell.panel.is_some())
}

pub fn settings_editing(cx: &App) -> bool {
    cx.try_global::<Shell>()
        .is_some_and(|shell| shell.desktop.read(cx).editing_settings())
}

pub fn settings_open(cx: &App) -> bool {
    cx.try_global::<Shell>()
        .is_some_and(|shell| shell.settings.is_some())
}

pub fn sync_panel(data: &serde_json::Value, settings: &Desktop, cx: &mut App) {
    if let Some(handle) = cx
        .try_global::<Shell>()
        .and_then(|s| s.panel)
        .and_then(|p| p.downcast::<Desktop>())
    {
        let _ = handle.update(cx, |view, _, cx| {
            view.sync_panel_context(settings);
            view.sync_snapshot(data.clone(), cx)
        });
    }
}

// Never infer an active speaker from the newest entry in Activity. Accept
// a chat only while its worker owns the lock on this exact marker.
pub(crate) fn playback(path: &std::path::Path) -> Option<crate::playback_marker::Playback> {
    use crate::playback_marker::Playback;
    use std::io::Read;
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file()
        || !(4..=32).contains(&meta.len())
        || meta.modified().ok()?.elapsed().ok()? >= Duration::from_secs(90)
    {
        return None;
    }
    let mut opts = std::fs::File::options();
    opts.read(true);
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // Darwin O_NOFOLLOW | O_NONBLOCK. Never follow a swapped link or block on a FIFO.
        opts.custom_flags(0x100 | 0x4);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.custom_flags(0x00200000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    let mut file = opts.open(path).ok()?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        let opened = file.metadata().ok()?;
        if !opened.is_file() || opened.file_attributes() & 0x400 != 0 || opened.len() != meta.len()
        {
            return None;
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let opened = file.metadata().ok()?;
        if opened.nlink() != 1 || (meta.dev(), meta.ino()) != (opened.dev(), opened.ino()) {
            return None;
        }
    }
    let mut data = [0; 32];
    file.read_exact(&mut data[..meta.len() as usize]).ok()?;
    let active = Playback::parse(&data[..meta.len() as usize])?;
    if matches!(active, Playback::Chat(..)) {
        #[cfg(windows)]
        let lease = file.try_lock();
        #[cfg(unix)]
        let lease = file.try_lock_shared();
        if !matches!(lease, Err(std::fs::TryLockError::WouldBlock)) {
            return None;
        }
    }
    Some(active)
}

fn schedule_refresh(cx: &App) {
    // The audio worker owns this short-lived marker. Never start a CLI process
    // to animate the waveform. Only opt-in ducking checks playback with both views closed.
    cx.spawn(async move |cx| {
        loop {
            let marker = cx.update(|cx| {
                #[cfg(target_os = "macos")]
                if cx.global::<Shell>().desktop.read(cx).ducking.needs_poll() {
                    let desktop = cx.global::<Shell>().desktop.clone();
                    desktop.update(cx, |view, cx| {
                        if view.ducking.poll() {
                            cx.notify();
                        }
                    });
                }
                let s = cx.global::<Shell>();
                if s.panel.is_some() || s.settings.is_some() {
                    s.desktop.read(cx).speaking_marker()
                } else {
                    None
                }
            });
            let open = marker.is_some();
            if let Some(path) = marker {
                let check = path.clone();
                let active = cx.background_spawn(async move { playback(&check) }).await;
                cx.update(|cx| {
                    let s = cx.global::<Shell>();
                    let desktop = s.desktop.clone();
                    let panel = s.panel.and_then(|w| w.downcast::<Desktop>());
                    if desktop.read(cx).speaking_marker().as_ref() != Some(&path) {
                        return;
                    }
                    desktop.update(cx, |view, cx| view.set_playback(active, cx));
                    if let Some(panel) = panel {
                        let _ = panel.update(cx, |view, _, cx| view.set_playback(active, cx));
                    }
                });
            }
            cx.background_executor()
                .timer(Duration::from_millis(if open { 160 } else { 1000 }))
                .await;
        }
    })
    .detach();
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

pub fn preview(cx: &mut App) {
    cx.defer(|cx| {
        show_settings(SettingsSource::Tray, cx);
        let desktop = cx.global::<Shell>().desktop.clone();
        desktop.update(cx, |view, cx| view.review_default(cx));
    });
}

pub fn settings(cx: &mut App) {
    // A panel click comes from inside a GPUI window update. Release that
    // borrow before removing the popup and activating Settings.
    cx.defer(|cx| show_settings(SettingsSource::Tray, cx));
}

pub fn settings_page(page: crate::ui::Page, cx: &mut App) {
    cx.defer(move |cx| {
        show_settings(SettingsSource::Tray, cx);
        let desktop = cx.global::<Shell>().desktop.clone();
        desktop.update(cx, |view, cx| view.open_from_tray(page, cx));
    });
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
        #[cfg(target_os = "macos")]
        window_background: gpui::WindowBackgroundAppearance::Blurred,
        #[cfg(windows)]
        window_background: gpui::WindowBackgroundAppearance::MicaBackdrop,
        titlebar: Some(TitlebarOptions {
            title: Some("Jarvis Line".into()),
            appears_transparent: true,
            traffic_light_position: Some(gpui::point(px(16.), px(11.))),
        }),
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        display_id,
        window_min_size: Some(settings_min_size(bounds.size)),
        is_minimizable: true,
        ..Default::default()
    };
    let task = cx.open_window(options, |window, cx| {
        #[cfg(target_os = "macos")]
        platform::glass_backdrop(window, false);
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
    let panel = cx.new(|cx| {
        let mut panel = Desktop::new(true, cx);
        panel.sync_panel_context(cx.global::<Shell>().desktop.read(cx));
        panel
    });
    #[cfg(target_os = "macos")]
    {
        // Coalesce a fast inspection with the first frame. If the runtime
        // is slow, show the safe opening state instead of blocking the tray.
        let (ready, wait) = async_channel::bounded::<()>(1);
        let subscription = cx.observe(&panel, move |view, cx| {
            if !view.read(cx).inspecting() {
                ready.close();
            }
        });
        let deadline = cx.background_executor().timer(Duration::from_millis(200));
        let signal = wait.clone();
        let timeout = cx.spawn(async move |_| {
            deadline.await;
            wait.close();
        });
        cx.spawn(async move |cx| {
            let _ = signal.recv().await;
            drop((subscription, timeout));
            cx.update(|cx| open_panel(rect, panel, cx));
        })
        .detach();
    }
    #[cfg(not(target_os = "macos"))]
    open_panel(rect, panel, cx);
}

fn open_panel(rect: tray_icon::Rect, panel: Entity<Desktop>, cx: &mut App) {
    let tray = cx
        .global::<Shell>()
        .tray
        .as_ref()
        .expect("tray event requires a tray");
    let (display_id, bounds) = placement::panel(&tray.icon, rect, cx);
    let options = WindowOptions {
        #[cfg(target_os = "macos")]
        window_background: gpui::WindowBackgroundAppearance::Blurred,
        // On macOS, prepaint queues the content-sized resize. Keep the
        // provisional frame offscreen until that resize has been queued.
        #[cfg(target_os = "macos")]
        show: false,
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
        #[cfg(target_os = "macos")]
        platform::glass_backdrop(window, true);
        cx.global_mut::<Shell>().panel = Some(window.window_handle());
        panel.update(cx, |_, cx| {
            cx.observe_window_activation(window, |_, window, cx| {
                if !window.is_window_active() {
                    cx.global_mut::<Shell>().blurred = Some(Instant::now());
                    window.remove_window();
                }
            })
            .detach();
        });
        panel
    });
    cx.spawn(async move |cx| {
        let result = task.await;
        #[cfg(target_os = "macos")]
        if let Ok(handle) = &result {
            let _ = handle.update(cx, |_, window, _| window.activate_window());
        }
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
        Action::PreviewVoice(_) => "Voice test failed · Open settings",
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
            &MenuItem::with_id("test", "Review voice sample…", true, None),
            &PredefinedMenuItem::separator(),
            &MenuItem::with_id("quit", "Quit manager", true, None),
        ])?;
        let builder = TrayIconBuilder::new()
            .with_tooltip("Jarvis Line")
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_menu_on_right_click(true);
        #[cfg(target_os = "macos")]
        let builder = builder.with_icon_templated(tray_mark()?);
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

// Use a separate monochrome silhouette for macOS menu bar tinting.
#[cfg(target_os = "macos")]
fn tray_mark() -> Result<Icon, tray_icon::BadIcon> {
    let bytes = include_bytes!("../../macos/JarvisLine/Resources/TrayMark.png");
    let image = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .expect("valid embedded menu bar icon")
        .into_rgba8();
    Icon::from_rgba_with_scale(image.into_raw(), 32, 32, 2.)
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn template_mark_fits_the_16_point_menu_bar_slot() {
    let pixels = image::load_from_memory(include_bytes!(
        "../../macos/JarvisLine/Resources/TrayMark.png"
    ))
    .unwrap()
    .into_rgba8();
    assert_eq!(pixels.dimensions(), (32, 32));
    assert!(pixels.pixels().any(|p| p[3] == 255));
    assert!(pixels.pixels().any(|p| p[3] == 0));
    assert!(pixels.pixels().all(|p| p.0[0..3] == [0, 0, 0]));
}

#[cfg(test)]
mod tests {
    #[test]
    fn waveform_only_detects_a_fresh_worker_marker() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join(".jarvis-speaking");
        assert!(!super::playback(&p).is_some());
        std::fs::write(&p, b"JL1\n").unwrap();
        assert!(super::playback(&p).is_some());
        let file = std::fs::File::options().write(true).open(&p).unwrap();
        file.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(120))
            .unwrap();
        assert!(!super::playback(&p).is_some());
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

#[cfg(all(test, target_os = "macos"))]
#[test]
fn stale_chat_marker_without_active_lock_is_not_speaking() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join(".jarvis-speaking");
    std::fs::write(&path, b"oops").unwrap();
    assert_eq!(playback(&path), None);
    let bytes = b"JL2 codex 123456789abc\n";
    std::fs::write(&path, bytes).unwrap();
    assert_eq!(playback(&path), None);
    let lease = std::fs::File::open(&path).unwrap();
    lease.try_lock().unwrap();
    assert_eq!(
        playback(&path),
        Some(crate::playback_marker::Playback::Chat(
            "Codex",
            *b"123456789abc"
        ))
    );
    drop(lease);
    assert_eq!(playback(&path), None);
    let link = temp.path().join("link");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    assert_eq!(playback(&link), None);
}
