use super::platform;
use gpui::{App, Bounds, DisplayId, Pixels, point, px, size};
use tray_icon::{Rect, TrayIcon};

pub(super) fn panel(tray: &TrayIcon, rect: Rect, cx: &App) -> (Option<DisplayId>, Bounds<Pixels>) {
    if let Some((id, x, y)) = platform::anchor(tray, rect, cx)
        && let Some(display) = cx.find_display(id)
    {
        return (Some(id), place(display.visible_bounds(), x, y));
    }
    (None, Bounds::centered(None, size(px(368.), px(454.)), cx))
}

fn place(work: Bounds<Pixels>, x: f32, y: f32) -> Bounds<Pixels> {
    let left = work.origin.x.as_f32();
    let top = work.origin.y.as_f32();
    let right = left + work.size.width.as_f32();
    let bottom = top + work.size.height.as_f32();
    let width = 368f32.min(right - left);
    let height = 454f32.min(bottom - top);
    let inset_x = 8f32.min((right - left - width) * 0.5);
    let inset_y = 8f32.min((bottom - top - height) * 0.5);
    let origin_x = if x < left {
        left + inset_x
    } else if x > right {
        right - width - inset_x
    } else {
        x - width / 2.
    };
    let origin_y = if x < left || x > right {
        y - height / 2.
    } else if y < top + (bottom - top) / 2. {
        y.max(top) + inset_y
    } else {
        y.min(bottom) - height - inset_y
    };
    let clamp = |origin: f32, min: f32, max: f32| px(origin.clamp(min, max.max(min)));
    Bounds::new(
        point(
            clamp(origin_x, left + inset_x, right - width - inset_x),
            clamp(origin_y, top + inset_y, bottom - height - inset_y),
        ),
        size(px(width), px(height)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monitor_left_of_primary_and_bottom_taskbar() {
        let screen = Bounds::new(point(px(-1920.), px(0.)), size(px(1920.), px(1040.)));
        let bounds = place(screen, -20., 1060.);
        assert_eq!(bounds.origin, point(px(-376.), px(578.)));
        assert_eq!(bounds.size, size(px(368.), px(454.)));
    }

    #[test]
    fn top_menu_bar_and_left_taskbar() {
        let screen = Bounds::new(point(px(40.), px(24.)), size(px(1400.), px(880.)));
        assert_eq!(place(screen, 850., 10.).origin, point(px(666.), px(32.)));
        assert_eq!(place(screen, 20., 500.).origin, point(px(48.), px(273.)));
    }

    #[test]
    fn never_clamp_against_an_inverted_range() {
        let screen = Bounds::new(point(px(-100.), px(-440.)), size(px(302.), px(413.)));
        assert_eq!(place(screen, -98., -22.), screen);
    }
}
