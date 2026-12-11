use native_windows_gui as nwg;
use std::{cell::Cell, collections::HashMap, mem, ptr, rc::Rc};
use winapi::shared::windef::{HDC, HFONT, HWND, RECT};
use winapi::um::{dwmapi::DwmSetWindowAttribute, wingdi::*, winuser::*};

pub const BG: u32 = 0x181a1f;
pub const HEADER: u32 = 0x1c2026;
pub const SIDE: u32 = 0x0e1116;
pub const STROKE: u32 = 0x373d48;
pub const TEXT: u32 = 0xedf1f5;
pub const MUTED: u32 = 0xb3becd;
pub const GOLD: u32 = 0xe5dbc1;
pub const CYAN: u32 = 0x74c6ef;
pub const BADGE: u32 = 0x2c343e;
pub const ACTIVE: u32 = 0x264c75;
const RULE: u32 = 0x292e36;
pub const WINDOW_WIDTH: i32 = 920;
pub const WINDOW_HEIGHT: i32 = 800;
pub const HEADER_HEIGHT: i32 = 74;
pub const FOOTER_TOP: i32 = 719;
pub const VOICE_TEST_X: i32 = 694;
pub const VOICE_TEST_Y: i32 = 628;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    General,
    Speech,
    Voice,
    Updates,
    Reliability,
    Codex,
    Advanced,
}

#[derive(Clone, Copy)]
pub enum ButtonKind {
    Nav(Page, char),
    Action,
    Primary,
    Header,
    Light(u32, char),
}

pub struct Palette {
    pub page: Rc<Cell<Page>>,
    pub labels: HashMap<HWND, (u32, u32)>,
    pub buttons: HashMap<HWND, ButtonKind>,
    pub glyph_font: HFONT,
}

fn rgb(v: u32) -> u32 {
    ((v & 255) << 16) | (v & 0xff00) | (v >> 16)
}
fn rect(x: i32, y: i32, w: i32, h: i32) -> RECT {
    RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}
fn scale(n: i32, dpi: u32) -> i32 {
    (n * dpi as i32 + 48) / 96
}
pub fn compact(n: i32) -> i32 {
    (n * 826 + 500) / 1000
}
pub fn pixel(n: i32, dpi: u32) -> i32 {
    scale(compact(n), dpi)
}
fn scaled(r: [i32; 4], dpi: u32) -> RECT {
    let [x, y, w, h] = r.map(|n| pixel(n, dpi));
    rect(x, y, w, h)
}

unsafe fn fill(dc: HDC, r: &RECT, c: u32) {
    SetDCBrushColor(dc, rgb(c));
    FillRect(dc, r, GetStockObject(DC_BRUSH as i32) as _);
}
unsafe fn rounded(dc: HDC, r: &RECT, radius: i32, color: u32, outline: u32) {
    let background = rgb(GetPixel(dc, r.left, r.top));
    SelectObject(dc, GetStockObject(DC_BRUSH as i32));
    SelectObject(dc, GetStockObject(DC_PEN as i32));
    SetDCBrushColor(dc, rgb(color));
    SetDCPenColor(dc, rgb(outline));
    RoundRect(dc, r.left, r.top, r.right, r.bottom, radius, radius);
    // GDI rounds corners on whole pixels. Cover only the corner arcs with a
    // one-pixel coverage ramp so small fields and switches render smoothly.
    let radius = (radius.min(r.right - r.left).min(r.bottom - r.top) as f32 * 0.5).max(0.);
    for y in 0..radius.ceil() as i32 {
        for x in 0..radius.ceil() as i32 {
            let distance = (radius - x as f32 - 0.5).hypot(radius - y as f32 - 0.5);
            if distance < radius - 1.5 || distance > radius + 0.5 {
                continue;
            }
            let outer = blend(background, outline, radius + 0.5 - distance);
            let ink = rgb(blend(outer, color, radius - 0.5 - distance));
            for (u, v) in [
                (r.left + x, r.top + y),
                (r.right - 1 - x, r.top + y),
                (r.left + x, r.bottom - 1 - y),
                (r.right - 1 - x, r.bottom - 1 - y),
            ] {
                SetPixelV(dc, u, v, ink);
            }
        }
    }
}
unsafe fn text(dc: HDC, value: &str, r: &mut RECT, align: u32, color: u32) {
    if value.is_empty() {
        return;
    }
    let chars: Vec<u16> = value.encode_utf16().collect();
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, rgb(color));
    DrawTextW(
        dc,
        chars.as_ptr(),
        chars.len() as i32,
        r,
        align | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
    );
}
unsafe fn caption(hwnd: HWND) -> String {
    let mut chars = vec![0; GetWindowTextLengthW(hwnd) as usize + 1];
    let n = GetWindowTextW(hwnd, chars.as_mut_ptr(), chars.len() as i32);
    String::from_utf16_lossy(&chars[..n.max(0) as usize])
}
unsafe fn backdrop(hwnd: HWND, dc: HDC, page: Page) {
    let saved = SaveDC(dc);
    let dpi = GetDpiForWindow(hwnd).max(96);
    let mut client = mem::zeroed();
    GetClientRect(hwnd, &mut client);
    let dx = client.right - pixel(WINDOW_WIDTH, dpi);
    let dy = client.bottom - pixel(WINDOW_HEIGHT, dpi);
    let area = |coords| {
        let mut r = scaled(coords, dpi);
        let (ox, oy) = crate::window::offset(r.left, r.top, dpi, dx, dy);
        OffsetRect(&mut r, ox, oy);
        r
    };
    let line = |y, color| fill(dc, &area([254, y, 619, 1]), color);
    fill(dc, &client, BG);
    let top = pixel(HEADER_HEIGHT, dpi);
    let bottom = pixel(FOOTER_TOP, dpi) + dy;
    fill(dc, &rect(0, 0, client.right, top), HEADER);
    fill(dc, &rect(0, top, pixel(219, dpi), bottom - top), SIDE);
    fill(dc, &rect(pixel(218, dpi), top, 1, bottom - top), STROKE);
    fill(dc, &rect(0, top, client.right, 1), STROKE);
    fill(dc, &rect(0, bottom, client.right, 1), STROKE);
    rounded(
        dc,
        &area([20, 12, 49, 49]),
        scale(10, dpi),
        0x2b323a,
        0x55534d,
    );
    waveform_mark(dc, &area([32, 24, 25, 25]), 0x2b323a, CYAN);
    let (sections, rows): (&[i32], &[i32]) = match page {
        Page::Voice => (&[193, 411, 616], &[246, 299, 468, 524, 677]),
        Page::Speech => (&[193, 524], &[249, 301, 352, 403, 454, 576, 627, 678]),
        Page::General => (&[193, 373, 540], &[249, 309, 441, 489, 595, 646, 699]),
        Page::Updates => (&[193, 373, 567], &[249, 309, 442, 515, 625, 697]),
        Page::Reliability => (&[193, 411, 563], &[249, 299, 350, 466, 613, 657]),
        Page::Codex => (&[193, 373, 556], &[322]),
        Page::Advanced => (&[193, 373], &[250, 305, 531]),
    };
    for &y in sections {
        line(y, STROKE);
    }
    for &y in rows {
        line(y, RULE);
    }
    RestoreDC(dc, saved);
}

fn blend(bg: u32, fg: u32, amount: f32) -> u32 {
    let channel = |shift: u32| {
        let start = ((bg >> shift) & 255) as f32;
        let end = ((fg >> shift) & 255) as f32;
        (start + (end - start) * amount.clamp(0.0, 1.0)).round() as u32
    };
    channel(16) << 16 | channel(8) << 8 | channel(0)
}

unsafe fn waveform_mark(dc: HDC, bounds: &RECT, base: u32, ink: u32) {
    let side = (bounds.right - bounds.left).min(bounds.bottom - bounds.top);
    let unit = side as f32 / 22.;
    let center = side as f32 / 2.;
    for y in 0..side {
        for x in 0..side {
            let px = x as f32 + 0.5 - center;
            let py = y as f32 + 0.5 - center;
            let mut coverage = 0.8 * unit + 0.5 - (px.hypot(py) - 9.2 * unit).abs();
            for (i, height) in [1.4, 3.2, 4.4, 2.8, 1.6].iter().enumerate() {
                let dx = px - (i as f32 - 2.) * 2.45 * unit;
                let dy = (py.abs() - height * unit).max(0.);
                coverage = coverage.max(0.65 * unit + 0.5 - dx.hypot(dy));
            }
            SetPixelV(
                dc,
                bounds.left + x,
                bounds.top + y,
                rgb(blend(base, ink, coverage)),
            );
        }
    }
}

// Rasterize the small circles and marks together so they stay smooth at fractional DPI.
unsafe fn window_light(item: &DRAWITEMSTRUCT, color: u32, mark: char, dpi: u32) {
    let r = item.rcItem;
    fill(item.hDC, &r, HEADER);
    let unit = dpi as f32 / 96.;
    let radius = 7.25 * unit;
    let half = (radius + 2.5 * unit).ceil() as i32;
    let side = 2 * half;
    let mut pt = mem::zeroed();
    GetCursorPos(&mut pt);
    ScreenToClient(item.hwndItem, &mut pt);
    let focus = item.itemState & ODS_FOCUS != 0;
    let hover = PtInRect(&r, pt) != 0;
    let pressed = item.itemState & ODS_SELECTED != 0;
    let face = if pressed {
        blend(color, SIDE, 0.22)
    } else {
        color
    };
    let mut pixels = Vec::with_capacity((side * side) as usize);
    for y in 0..side {
        for x in 0..side {
            let px = (x - half) as f32 + 0.5;
            let py = (y - half) as f32 + 0.5;
            let distance = px.hypot(py);
            let mut base = HEADER;
            if focus {
                base = blend(base, MUTED, unit - (distance - radius - 1.6 * unit).abs());
            }
            let edge = blend(face, SIDE, 0.28);
            base = blend(base, edge, radius + 0.5 - distance);
            base = blend(
                base,
                blend(
                    face,
                    0xffffff,
                    (0.035 - py / radius * 0.035).clamp(0., 0.07),
                ),
                radius - 0.7 * unit + 0.5 - distance,
            );
            let (mut a, mut b) = (px.abs(), py.abs());
            if mark == '×' {
                a = (px + py).abs() * std::f32::consts::FRAC_1_SQRT_2;
                b = (px - py).abs() * std::f32::consts::FRAC_1_SQRT_2;
            }
            let bar = |along: f32, across: f32| (along - 2.8 * unit).max(0.).hypot(across);
            let mut stroke = bar(a, b);
            if mark != '−' {
                stroke = stroke.min(bar(b, a));
            }
            let ink = blend(face, 0x1e232b, if hover || focus { 0.94 } else { 0.64 });
            pixels.push(blend(base, ink, 0.7 * unit + 0.5 - stroke));
        }
    }
    let mut info: BITMAPINFO = mem::zeroed();
    info.bmiHeader.biSize = mem::size_of::<BITMAPINFOHEADER>() as u32;
    info.bmiHeader.biWidth = side;
    info.bmiHeader.biHeight = -side;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    SetDIBitsToDevice(
        item.hDC,
        (r.left + r.right) / 2 - half,
        (r.top + r.bottom) / 2 - half,
        side as u32,
        side as u32,
        0,
        0,
        0,
        side as u32,
        pixels.as_ptr() as _,
        &info,
        DIB_RGB_COLORS,
    );
}

unsafe fn draw_button(item: &DRAWITEMSTRUCT, kind: ButtonKind, page: Page, icons: HFONT) {
    let dc = item.hDC;
    let saved = SaveDC(dc);
    let dpi = GetDpiForWindow(item.hwndItem).max(96);
    let r = item.rcItem;
    let down = item.itemState & ODS_SELECTED != 0;
    let disabled = item.itemState & ODS_DISABLED != 0;
    let focused = item.itemState & (ODS_FOCUS | ODS_NOFOCUSRECT) == ODS_FOCUS;
    let (parent, bg, edge, ink) = match kind {
        ButtonKind::Light(color, symbol) => {
            window_light(item, color, symbol, dpi);
            RestoreDC(dc, saved);
            return;
        }
        ButtonKind::Nav(p, _) if p == page => (SIDE, ACTIVE, 0x406484, TEXT),
        ButtonKind::Nav(_, _) => (SIDE, SIDE, SIDE, MUTED),
        ButtonKind::Primary => (BG, 0x74bfe9, 0x86c9ef, 0x0e2331),
        ButtonKind::Header => (HEADER, HEADER, HEADER, CYAN),
        ButtonKind::Action => (BG, 0x20262d, 0x293039, CYAN),
    };
    let bounds = RECT {
        left: r.left + 1,
        top: r.top + 1,
        right: r.right - 1,
        bottom: r.bottom - 1,
    };
    fill(dc, &r, parent);
    rounded(
        dc,
        &bounds,
        scale(12, dpi),
        if disabled {
            BADGE
        } else if down {
            0x38516a
        } else {
            bg
        },
        if disabled {
            STROKE
        } else if focused {
            CYAN
        } else {
            edge
        },
    );
    let label = caption(item.hwndItem);
    let mut tr = r;
    let align = if let ButtonKind::Nav(_, glyph) = kind {
        SelectObject(dc, icons as _);
        let mut ir = rect(
            r.left + scale(9, dpi),
            r.top,
            scale(28, dpi),
            r.bottom - r.top,
        );
        text(dc, &glyph.to_string(), &mut ir, DT_CENTER, ink);
        tr.left += scale(42, dpi);
        DT_LEFT
    } else if matches!(kind, ButtonKind::Header) {
        SelectObject(dc, icons as _);
        text(
            dc,
            "\u{e72c}",
            &mut tr,
            DT_CENTER,
            if disabled { MUTED } else { CYAN },
        );
        RestoreDC(dc, saved);
        return;
    } else {
        DT_CENTER
    };
    SelectObject(dc, SendMessageW(item.hwndItem, WM_GETFONT, 0, 0) as _);
    text(
        dc,
        &label,
        &mut tr,
        align,
        if disabled {
            0x818994
        } else if down {
            TEXT
        } else {
            ink
        },
    );
    RestoreDC(dc, saved);
}

pub fn owner_draw(button: &nwg::Button) {
    unsafe {
        let hwnd = button.handle.hwnd().unwrap();
        let style = GetWindowLongW(hwnd, GWL_STYLE);
        SetWindowLongW(
            hwnd,
            GWL_STYLE,
            (style & !(BS_TYPEMASK as i32)) | BS_OWNERDRAW as i32,
        );
    }
}

pub fn light_hover(button: &nwg::Button) -> Result<nwg::RawEventHandler, nwg::NwgError> {
    let tracking = Cell::new(false);
    nwg::bind_raw_event_handler(&button.handle, 0x10020, move |hwnd, msg, _, _| unsafe {
        match msg {
            WM_MOUSEMOVE if !tracking.get() => {
                let mut event = TRACKMOUSEEVENT {
                    cbSize: mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                tracking.set(TrackMouseEvent(&mut event) != 0);
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            WM_MOUSELEAVE => {
                tracking.set(false);
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            _ => {}
        }
        None
    })
}

pub fn bind(window: &nwg::Window, palette: Palette) -> Result<nwg::RawEventHandler, nwg::NwgError> {
    bind_surface(window, palette, backdrop)
}

pub fn bind_assistant(
    window: &nwg::Window,
    palette: Palette,
) -> Result<nwg::RawEventHandler, nwg::NwgError> {
    unsafe fn background(hwnd: HWND, dc: HDC, _: Page) {
        let mut client = mem::zeroed();
        GetClientRect(hwnd, &mut client);
        fill(dc, &client, BG);
    }
    bind_surface(window, palette, background)
}

fn bind_surface(
    window: &nwg::Window,
    palette: Palette,
    paint: unsafe fn(HWND, HDC, Page),
) -> Result<nwg::RawEventHandler, nwg::NwgError> {
    unsafe {
        let dark: i32 = 1;
        DwmSetWindowAttribute(window.handle.hwnd().unwrap(), 20, &dark as *const _ as _, 4);
    }
    nwg::bind_raw_event_handler(&window.handle, 0x10015, move |hwnd, msg, w, l| unsafe {
        match msg {
            WM_ERASEBKGND => Some(1),
            WM_PAINT => {
                let mut ps = mem::zeroed();
                let dc = BeginPaint(hwnd, &mut ps);
                paint(hwnd, dc, palette.page.get());
                EndPaint(hwnd, &ps);
                Some(0)
            }
            WM_PRINTCLIENT => {
                paint(hwnd, w as HDC, palette.page.get());
                Some(0)
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLORBTN | WM_CTLCOLORLISTBOX | WM_CTLCOLOREDIT => {
                let (fg, bg) = palette
                    .labels
                    .get(&(l as HWND))
                    .copied()
                    .unwrap_or((TEXT, BG));
                let dc = w as HDC;
                SetTextColor(dc, rgb(fg));
                SetBkColor(dc, rgb(bg));
                SetDCBrushColor(dc, rgb(bg));
                Some(GetStockObject(DC_BRUSH as i32) as isize)
            }
            WM_DRAWITEM if l != 0 => {
                let item = &*(l as *const DRAWITEMSTRUCT);
                let kind = palette.buttons.get(&item.hwndItem)?;
                draw_button(item, *kind, palette.page.get(), palette.glyph_font);
                Some(1)
            }
            _ => None,
        }
    })
}

pub fn repaint(window: &nwg::Window) {
    unsafe {
        RedrawWindow(
            window.handle.hwnd().unwrap(),
            ptr::null(),
            ptr::null_mut(),
            RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_ERASE,
        );
    }
}

fn paint_input(
    handle: &nwg::ControlHandle,
    draw: impl Fn(HWND, HDC, RECT, u32) + 'static,
) -> Result<nwg::RawEventHandler, nwg::NwgError> {
    nwg::bind_raw_event_handler(handle, 0x10027, move |hwnd, msg, w, _| unsafe {
        match msg {
            WM_ENABLE | WM_SETFOCUS | WM_KILLFOCUS | BM_SETCHECK => {
                InvalidateRect(hwnd, ptr::null(), 0);
                None
            }
            WM_ERASEBKGND => Some(1),
            WM_PAINT | WM_PRINTCLIENT => {
                let mut ps = mem::zeroed();
                let dc = if msg == WM_PAINT {
                    BeginPaint(hwnd, &mut ps)
                } else {
                    w as HDC
                };
                let mut client = mem::zeroed();
                GetClientRect(hwnd, &mut client);
                let saved = SaveDC(dc);
                fill(dc, &client, BG);
                draw(hwnd, dc, client, GetDpiForWindow(hwnd).max(96));
                RestoreDC(dc, saved);
                if msg == WM_PAINT {
                    EndPaint(hwnd, &ps);
                }
                Some(0)
            }
            _ => None,
        }
    })
}

pub fn style_status(
    status: &nwg::Label,
    locale: crate::view::Locale,
) -> Result<nwg::RawEventHandler, nwg::NwgError> {
    let listening = locale.t("Listening", "Oturumlar izleniyor");
    paint_input(&status.handle, move |hwnd, dc, client, dpi| unsafe {
        fill(dc, &client, HEADER);
        let value = caption(hwnd);
        let chars: Vec<u16> = value.encode_utf16().collect();
        SelectObject(dc, SendMessageW(hwnd, WM_GETFONT, 0, 0) as _);
        let mut ext = mem::zeroed();
        GetTextExtentPoint32W(dc, chars.as_ptr(), chars.len() as i32, &mut ext);
        let height = scale(26, dpi);
        let width = (ext.cx + scale(39, dpi)).min(client.right);
        let y = (client.bottom - height) / 2;
        let left = client.right - width;
        rounded(
            dc,
            &rect(left, y, width, height),
            scale(10, dpi),
            BADGE,
            BADGE,
        );
        let dot = scale(11, dpi);
        let icon_x = left + scale(10, dpi);
        let icon_y = (client.bottom - dot) / 2;
        let icon = if value == listening { CYAN } else { MUTED };
        rounded(dc, &rect(icon_x, icon_y, dot, dot), dot, icon, icon);
        let inset = scale(2, dpi);
        rounded(
            dc,
            &rect(
                icon_x + inset,
                icon_y + inset,
                dot - 2 * inset,
                dot - 2 * inset,
            ),
            dot - 2 * inset,
            BADGE,
            BADGE,
        );
        let middle = scale(3, dpi);
        let mut tr = rect(left + scale(27, dpi), y, width - scale(32, dpi), height);
        if value == listening {
            rounded(
                dc,
                &rect(
                    icon_x + (dot - middle) / 2,
                    icon_y + (dot - middle) / 2,
                    middle,
                    middle,
                ),
                middle,
                icon,
                icon,
            );
        } else {
            fill(
                dc,
                &rect(
                    icon_x + scale(4, dpi),
                    icon_y + scale(4, dpi),
                    scale(3, dpi),
                    scale(3, dpi),
                ),
                MUTED,
            );
        }
        text(dc, &value, &mut tr, DT_LEFT, MUTED);
    })
}

pub fn style_switch(toggle: &nwg::CheckBox) -> Result<nwg::RawEventHandler, nwg::NwgError> {
    unsafe fn draw(hwnd: HWND, dc: HDC, bounds: RECT, dpi: u32) {
        let enabled = IsWindowEnabled(hwnd) != 0;
        let checked = SendMessageW(hwnd, BM_GETCHECK, 0, 0) == BST_CHECKED as isize;
        let height = scale(19, dpi);
        let width = scale(33, dpi);
        let x = (bounds.right - width) / 2;
        let y = (bounds.bottom - height) / 2;
        let base = if enabled && checked {
            0x3087b8
        } else {
            0x424852
        };
        let edge = if GetFocus() == hwnd { CYAN } else { base };
        rounded(dc, &rect(x, y, width, height), height, base, edge);
        let pad = scale(2, dpi);
        let size = height - pad * 2;
        let origin = if checked {
            x + width - pad - size
        } else {
            x + pad
        };
        let knob = if enabled { TEXT } else { MUTED };
        rounded(dc, &rect(origin, y + pad, size, size), size, knob, knob);
    }
    paint_input(&toggle.handle, |h, d, r, p| unsafe { draw(h, d, r, p) })
}

pub fn style_volume(volume: &nwg::TrackBar) -> Result<nwg::RawEventHandler, nwg::NwgError> {
    unsafe fn draw(hwnd: HWND, dc: HDC, bounds: RECT, dpi: u32) {
        use winapi::um::commctrl::{TBM_GETCHANNELRECT, TBM_GETTHUMBRECT};
        let mut channel: RECT = mem::zeroed();
        let mut thumb: RECT = mem::zeroed();
        SendMessageW(hwnd, TBM_GETCHANNELRECT, 0, &mut channel as *mut _ as isize);
        SendMessageW(hwnd, TBM_GETTHUMBRECT, 0, &mut thumb as *mut _ as isize);
        let cx = (thumb.left + thumb.right) / 2;
        let cy = bounds.bottom / 2;
        let h = scale(5, dpi);
        let left = channel.left.min(cx);
        let right = channel.right.max(cx);
        let active = if IsWindowEnabled(hwnd) != 0 {
            CYAN
        } else {
            MUTED
        };
        rounded(dc, &rect(left, cy - h / 2, right - left, h), h, RULE, RULE);
        if cx > left {
            rounded(dc, &rect(left, cy - h / 2, cx - left, h), h, active, active);
        }
        let diameter = scale(15, dpi);
        let edge = if GetFocus() == hwnd { CYAN } else { TEXT };
        rounded(
            dc,
            &rect(cx - diameter / 2, cy - diameter / 2, diameter, diameter),
            diameter,
            TEXT,
            edge,
        );
    }
    paint_input(&volume.handle, |h, d, r, p| unsafe { draw(h, d, r, p) })
}

pub fn style_picker(picker: &crate::view::Picker) -> Result<nwg::RawEventHandler, nwg::NwgError> {
    nwg::bind_raw_event_handler(&picker.handle, 0x10016, move |hwnd, msg, w, _| unsafe {
        if msg != WM_PAINT && msg != WM_PRINTCLIENT {
            return None;
        }
        let mut ps = mem::zeroed();
        let dc = if msg == WM_PAINT {
            BeginPaint(hwnd, &mut ps)
        } else {
            w as HDC
        };
        let saved = SaveDC(dc);
        let dpi = GetDpiForWindow(hwnd).max(96);
        let mut r = mem::zeroed();
        GetClientRect(hwnd, &mut r);
        fill(dc, &r, BG);
        rounded(
            dc,
            &r,
            scale(12, dpi),
            0x1e242b,
            if GetFocus() == hwnd { CYAN } else { 0x20262c },
        );
        let mut value = r;
        value.left += scale(12, dpi);
        value.right -= scale(30, dpi);
        SelectObject(dc, SendMessageW(hwnd, WM_GETFONT, 0, 0) as _);
        text(
            dc,
            &caption(hwnd),
            &mut value,
            DT_LEFT,
            if IsWindowEnabled(hwnd) != 0 {
                CYAN
            } else {
                MUTED
            },
        );
        let cx = r.right - scale(15, dpi);
        let cy = r.bottom / 2;
        let step = scale(3, dpi);
        let pen = CreatePen(
            PS_SOLID as i32,
            scale(2, dpi),
            rgb(if IsWindowEnabled(hwnd) == 0 {
                MUTED
            } else {
                CYAN
            }),
        );
        let old = SelectObject(dc, pen as _);
        for dir in [-1, 1] {
            MoveToEx(dc, cx - step, cy + dir * scale(2, dpi), ptr::null_mut());
            LineTo(dc, cx, cy + dir * (scale(2, dpi) + step));
            LineTo(dc, cx + step, cy + dir * scale(2, dpi));
        }
        SelectObject(dc, old);
        DeleteObject(pen as _);
        RestoreDC(dc, saved);
        if msg == WM_PAINT {
            EndPaint(hwnd, &ps);
        }
        Some(0)
    })
}
