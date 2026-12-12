use super::platform;
use gpui::{App, Bounds, DisplayId, Pixels, Size, point, px, size};
use tray_icon::{Rect, TrayIcon};

fn panel_size() -> Size<Pixels> {
    size(px(368.), px(454.))
}

pub(super) fn panel(tray: &TrayIcon, rect: Rect, cx: &App) -> (Option<DisplayId>, Bounds<Pixels>) {
    if let Some((id, icon)) = platform::anchor(tray, rect, cx)
        && let Some(display) = cx.find_display(id)
    {
        return (Some(id), place(display.visible_bounds(), icon));
    }
    (None, Bounds::centered(None, panel_size(), cx))
}

fn place(work: Bounds<Pixels>, icon: Bounds<Pixels>) -> Bounds<Pixels> {
    let extent = panel_size().min(&work.size);
    let gap = px(8.);
    let inset = point(
        gap.min((work.size.width - extent.width) * 0.5),
        gap.min((work.size.height - extent.height) * 0.5),
    );
    let min = work.origin + inset;
    let max = (point(work.right() - extent.width, work.bottom() - extent.height) - inset).max(&min);

    // An auto-hidden bar or Windows overflow flyout can put the icon inside
    // the work area. Clear the entire icon, moving sideways on short screens.
    let above = icon.top() - gap - extent.height;
    let below = icon.bottom() + gap;
    let left = icon.left() - gap - extent.width;
    let right = icon.right() + gap;
    let center = icon.center();
    let side_bar = center.x < work.left() || center.x >= work.right();
    let need_side = icon.intersects(&work) && above < min.y && below > max.y;
    let mut origin = Bounds::centered_at(center, extent).origin;
    if side_bar || (need_side && (left >= min.x || right <= max.x)) {
        origin.x = if center.x < work.center().x {
            right
        } else {
            left
        };
    } else {
        origin.y = if center.y < work.center().y {
            below
        } else {
            above
        };
    }
    Bounds::new(origin.clamp(&min, &max), extent)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn icon(x: f32, y: f32) -> Bounds<Pixels> {
        Bounds::centered_at(point(px(x), px(y)), size(px(24.), px(32.)))
    }

    #[test]
    fn overflow_icons_inside_the_work_area_keep_a_gap() {
        let screen = Bounds::new(point(px(0.), px(0.)), size(px(1280.), px(800.)));
        let bottom = icon(1120., 690.);
        assert_eq!(place(screen, bottom).bottom(), bottom.top() - px(8.));
        let top = icon(240., 38.);
        assert_eq!(place(screen, top).top(), top.bottom() + px(8.));
    }

    #[test]
    fn a_short_screen_opens_beside_an_overflow_icon_if_possible() {
        let screen = Bounds::new(point(px(0.), px(0.)), size(px(960.), px(500.)));
        let right = icon(888., 420.);
        assert_eq!(place(screen, right).right(), right.left() - px(8.));
        let left = icon(72., 420.);
        assert_eq!(place(screen, left).left(), left.right() + px(8.));
    }

    #[test]
    fn monitor_left_of_primary_and_bottom_taskbar() {
        let screen = Bounds::new(point(px(-1920.), px(0.)), size(px(1920.), px(1040.)));
        let bounds = place(screen, icon(-20., 1060.));
        assert_eq!(bounds.origin, point(px(-376.), px(578.)));
        assert_eq!(bounds.size, size(px(368.), px(454.)));
    }

    #[test]
    fn top_menu_bar_and_left_taskbar() {
        let screen = Bounds::new(point(px(40.), px(24.)), size(px(1400.), px(880.)));
        let menu = Bounds::centered_at(point(px(850.), px(10.)), size(px(24.), px(20.)));
        assert_eq!(place(screen, menu).origin, point(px(666.), px(32.)));
        assert_eq!(
            place(screen, icon(20., 500.)).origin,
            point(px(48.), px(273.))
        );
    }

    #[test]
    fn right_taskbar_on_a_fractional_display_above_the_primary() {
        let screen = Bounds::new(point(px(320.5), px(-853.5)), size(px(1280.), px(853.5)));
        assert_eq!(
            place(screen, icon(1620., -80.)).origin,
            point(px(1224.5), px(-462.))
        );
    }

    #[test]
    fn never_clamp_against_an_inverted_range() {
        let screen = Bounds::new(point(px(-100.), px(-440.)), size(px(302.), px(413.)));
        assert_eq!(place(screen, icon(-98., -22.)), screen);
    }
}
