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
fn playback_picker_saves_an_endpoint_id_and_restores_the_selection_after_reordering() {
    let (mut cx, win) = open(Page::Voice);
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

#[test]
fn shortcuts_work_before_the_first_click() {
    let (mut cx, win) = open(Page::General);
    press(
        &mut cx,
        win,
        if cfg!(target_os = "macos") {
            "cmd-2"
        } else {
            "ctrl-2"
        },
    );
    assert_eq!(win.read_with(&cx, |v, _| v.page).unwrap(), Page::Speech);
}

#[test]
fn picker_keys_preview_then_commit_one_choice() {
    let (mut cx, win) = open(Page::Speech);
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
    let (mut cx, win) = open(Page::Speech);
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
    let (mut cx, win) = open(Page::Integrations);
    win.update(&mut cx, |v, _, _| {
        // Block execution even if a regression bypasses the confirmation dialog.
        v.pending = Some(Action::Inspect);
        v.integrations.values["claude"]["enabled"] = json!(true);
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
        assert_eq!(v.page, Page::Integrations);
        assert!(v.overlay.is_none());
        assert!(v.integrations.dirty());
        assert!(v.queued.is_none());
    })
    .unwrap();
}

#[test]
fn returning_to_a_picker_keeps_keyboard_focus() {
    let (mut cx, win) = open(Page::Speech);
    win.update(&mut cx, |v, w, cx| {
        w.focus(
            &v.keyboard.picker_handle(Form::Settings, "speak_mode", cx),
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
    }
}

#[cfg(debug_assertions)]
#[test]
fn tray_actions_fit_short_displays() {
    use gpui::{VisualTestContext, px, size};
    for (width, height) in [(302., 390.), (368., 454.)] {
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
    let (mut cx, win) = open(Page::Speech);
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
    let (mut cx, win) = open(Page::Speech);
    win.update(&mut cx, |v, w, cx| {
        w.focus(
            &v.keyboard.picker_handle(Form::Settings, "speak_mode", cx),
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
            "cmd-4"
        } else {
            "ctrl-4"
        },
    );
    assert_eq!(win.read_with(&cx, |v, _| v.page).unwrap(), Page::Updates);
}
