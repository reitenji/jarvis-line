use gpui::{ActivationPolicy, App, Bounds, DisplayId, Pixels, Window, point, px, size};
use objc2_foundation::{MainThreadMarker, NSRect, NSUserDefaults, ns_string};

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGDisplayBounds(id: u32) -> NSRect;
}

pub(super) fn anchor(
    tray: &tray_icon::TrayIcon,
    _rect: tray_icon::Rect,
    cx: &App,
) -> Option<(DisplayId, Bounds<Pixels>)> {
    let button = tray.ns_status_item()?.button(MainThreadMarker::new()?)?;
    let frame = button.window()?.frame();
    let x = frame.origin.x + frame.size.width / 2.;
    let y = f64::from(cx.primary_display()?.bounds().size.height.as_f32())
        - frame.origin.y
        - frame.size.height / 2.;
    // AppKit reports a global origin at bottom left. GPUI on Mac uses
    // per-display logical coordinates starting at the selected display's top.
    for display in cx.displays() {
        // SAFETY: GPUI Mac display identifiers are CGDirectDisplayID values.
        let screen = unsafe { CGDisplayBounds(u64::from(display.id()) as u32) };
        let left = x - screen.origin.x;
        let top = y - screen.origin.y;
        if (0.0..screen.size.width).contains(&left) && (0.0..screen.size.height).contains(&top) {
            let icon = Bounds::centered_at(
                point(px(left as f32), px(top as f32)),
                size(px(frame.size.width as f32), px(frame.size.height as f32)),
            );
            return Some((display.id(), icon));
        }
    }
    None
}

pub(super) fn activate(window: &Window, cx: &App) {
    cx.activate(true);
    window.activate_window();
}

pub(crate) fn start_policy(app: gpui::Application, show: bool) -> gpui::Application {
    // Avoid registering as a regular Dock app before the first window opens.
    if show {
        app
    } else {
        app.with_windowing(gpui::WindowingRequest::Headless)
    }
}

pub(super) fn apply(show: bool, cx: &mut App) {
    cx.set_activation_policy(if show {
        ActivationPolicy::Regular
    } else {
        ActivationPolicy::Accessory
    });
}

pub(super) fn load_taskbar() -> bool {
    let defaults = NSUserDefaults::standardUserDefaults();
    let key = ns_string!("showDockIcon");
    defaults.objectForKey(key).is_none() || defaults.boolForKey(key)
}

pub(super) fn save_taskbar(show: bool, _window: &Window, cx: &mut App) -> Result<(), String> {
    NSUserDefaults::standardUserDefaults().setBool_forKey(show, ns_string!("showDockIcon"));
    apply(show, cx);
    if show {
        cx.activate(true);
    }
    Ok(())
}

/// Install once at window creation, behind the GPUI surface. Leave the
/// standard blurred material in place when the OS has no glass class.
pub(crate) fn glass_backdrop(window: &Window, quick: bool) {
    use objc2::{
        msg_send,
        rc::Retained,
        runtime::{AnyClass, AnyObject},
    };
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Some(class) = AnyClass::get(c"NSGlassEffectView") else {
        return;
    };
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    // SAFETY: GPUI calls the window constructor on the main thread. The
    // borrowed AppKit view is valid for this call. Its superview retains
    // the new sibling. No GPUI child is moved and no pointer escapes.
    unsafe {
        let surface = handle.ns_view.cast::<AnyObject>().as_ptr();
        let parent: *mut AnyObject = msg_send![surface, superview];
        if parent.is_null() {
            return;
        }
        let mut frame: NSRect = msg_send![surface, frame];
        // Cover the widest sidebar and the rounded seam, not the opaque page.
        if !quick {
            frame.size.width = 210.;
        }
        let glass: Retained<AnyObject> = msg_send![class, new];
        // The rail already has a contrast scrim. Let the system refract the
        // backdrop once, without a second regular glass tint over it.
        let _: () = msg_send![&*glass, setStyle: 1_isize]; // NSGlassEffectViewStyleClear
        let _: () = msg_send![&*glass, setFrame: frame];
        let _: () = msg_send![&*glass, setCornerRadius: 18.0_f64];
        const WIDTH: usize = 2;
        const HEIGHT: usize = 16;
        let mask = if quick { WIDTH | HEIGHT } else { HEIGHT };
        let _: () = msg_send![&*glass, setAutoresizingMask: mask];
        let _: () =
            msg_send![parent, addSubview: &*glass, positioned: -1_isize, relativeTo: surface];
    }
    window.set_background_appearance(gpui::WindowBackgroundAppearance::Transparent);
}
