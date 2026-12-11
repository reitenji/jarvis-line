use native_windows_gui as nwg;
use std::{cell::Cell, collections::HashMap, mem, ptr, rc::Rc};
use winapi::shared::windef::{HDC, HFONT, HWND, RECT};
use winapi::um::{dwmapi::DwmSetWindowAttribute, wingdi::*, winuser::*};

pub const BG: u32 = 0x181b20;
pub const HEADER: u32 = 0x1e232b;
pub const SIDE: u32 = 0x101318;
pub const CARD: u32 = 0x242b35;
pub const STROKE: u32 = 0x3a444f;
pub const TEXT: u32 = 0xedf1f5;
pub const MUTED: u32 = 0xb3becd;
pub const GOLD: u32 = 0xe5dbc1;
pub const CYAN: u32 = 0x74c6ef;
pub const BADGE: u32 = 0x2c343e;
pub const ACTIVE: u32 = 0x284d72;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    General,
    Speech,
    Voice,
    Codex,
}

#[derive(Clone, Copy)]
pub enum ButtonKind {
    Nav(Page, char),
    Action,
    Primary,
    Header,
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
fn scaled(r: [i32; 4], dpi: u32) -> RECT {
    let [x, y, w, h] = r.map(|n| scale(n, dpi));
    rect(x, y, w, h)
}

unsafe fn fill(dc: HDC, r: &RECT, c: u32) {
    SetDCBrushColor(dc, rgb(c));
    FillRect(dc, r, GetStockObject(DC_BRUSH as i32) as _);
}
unsafe fn rounded(dc: HDC, r: &RECT, radius: i32, color: u32, outline: u32) {
    SelectObject(dc, GetStockObject(DC_BRUSH as i32));
    SelectObject(dc, GetStockObject(DC_PEN as i32));
    SetDCBrushColor(dc, rgb(color));
    SetDCPenColor(dc, rgb(outline));
    RoundRect(dc, r.left, r.top, r.right, r.bottom, radius, radius);
}
unsafe fn text(dc: HDC, value: &str, r: &mut RECT, align: u32, color: u32) {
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
    let area = |r| scaled(r, dpi);
    let line = |x, y, w| fill(dc, &area([x, y, w, 1]), STROKE);
    let card = |r| rounded(dc, &area(r), scale(16, dpi), CARD, STROKE);
    let mut client = mem::zeroed();
    GetClientRect(hwnd, &mut client);
    fill(dc, &client, BG);
    fill(dc, &area([0, 0, 920, 88]), HEADER);
    fill(dc, &area([0, 89, 204, 421]), SIDE);
    fill(dc, &area([203, 89, 1, 421]), STROKE);
    line(0, 88, 920);
    line(0, 510, 920);
    rounded(
        dc,
        &area([24, 16, 56, 56]),
        scale(15, dpi),
        0x2b323a,
        0x55534d,
    );
    rounded(dc, &area([34, 26, 36, 36]), scale(36, dpi), CYAN, CYAN);
    rounded(
        dc,
        &area([37, 29, 30, 30]),
        scale(30, dpi),
        0x2b323a,
        0x2b323a,
    );
    for (i, height) in [6, 13, 19, 12, 7].into_iter().enumerate() {
        rounded(
            dc,
            &area([42 + 4 * i as i32, 44 - height / 2, 3, height]),
            scale(3, dpi),
            CYAN,
            CYAN,
        );
    }
    rounded(dc, &area([610, 28, 172, 34]), scale(26, dpi), BADGE, BADGE);
    match page {
        Page::General => {
            card([236, 178, 648, 96]);
            card([236, 295, 648, 161]);
        }
        Page::Speech => {
            line(236, 207, 648);
            line(236, 280, 648);
            line(236, 385, 648);
        }
        Page::Voice => {
            line(236, 207, 648);
            line(236, 277, 648);
            line(236, 347, 648);
            line(236, 410, 648);
        }
        Page::Codex => {
            line(236, 207, 648);
            line(236, 309, 648);
            line(236, 406, 648);
        }
    }
    RestoreDC(dc, saved);
}

unsafe fn draw_button(item: &DRAWITEMSTRUCT, kind: ButtonKind, page: Page, icons: HFONT) {
    let dc = item.hDC;
    let saved = SaveDC(dc);
    let dpi = GetDpiForWindow(item.hwndItem).max(96);
    let r = item.rcItem;
    let down = item.itemState & ODS_SELECTED != 0;
    let disabled = item.itemState & ODS_DISABLED != 0;
    let (parent, bg, edge, ink) = match kind {
        ButtonKind::Nav(p, _) if p == page => (SIDE, ACTIVE, 0x406484, TEXT),
        ButtonKind::Nav(_, _) => (SIDE, SIDE, SIDE, MUTED),
        ButtonKind::Primary => (BG, 0x326aa1, 0x457bad, TEXT),
        ButtonKind::Header => (HEADER, HEADER, HEADER, CYAN),
        ButtonKind::Action => (BG, 0x253648, 0x3e5162, TEXT),
    };
    let bounds = RECT {
        left: r.left + 1,
        top: r.top + 1,
        right: r.right - 1,
        bottom: r.bottom - 1,
    };
    fill(
        dc,
        &r,
        if matches!(kind, ButtonKind::Action | ButtonKind::Primary) && page == Page::General {
            CARD
        } else {
            parent
        },
    );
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
        if disabled { STROKE } else { edge },
    );
    let label = caption(item.hwndItem);
    let mut tr = r;
    let align = if let ButtonKind::Nav(_, glyph) = kind {
        SelectObject(dc, icons as _);
        let mut ir = rect(
            r.left + scale(12, dpi),
            r.top,
            scale(28, dpi),
            r.bottom - r.top,
        );
        text(dc, &glyph.to_string(), &mut ir, DT_CENTER, ink);
        tr.left += scale(53, dpi);
        DT_LEFT
    } else {
        DT_CENTER
    };
    SelectObject(dc, SendMessageW(item.hwndItem, WM_GETFONT, 0, 0) as _);
    text(
        dc,
        &label,
        &mut tr,
        align,
        if disabled { 0x95a0ad } else { ink },
    );
    if item.itemState & ODS_FOCUS != 0 {
        let focus = RECT {
            left: r.left + 4,
            top: r.top + 4,
            right: r.right - 4,
            bottom: r.bottom - 4,
        };
        DrawFocusRect(dc, &focus);
    }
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

pub fn bind(window: &nwg::Window, palette: Palette) -> Result<nwg::RawEventHandler, nwg::NwgError> {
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
                backdrop(hwnd, dc, palette.page.get());
                EndPaint(hwnd, &ps);
                Some(0)
            }
            WM_PRINTCLIENT => {
                backdrop(hwnd, w as HDC, palette.page.get());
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
            0x202932,
            if GetFocus() == hwnd { CYAN } else { STROKE },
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
        let mut arrow = r;
        arrow.left = r.right - scale(34, dpi);
        text(dc, "⌄", &mut arrow, DT_CENTER, CYAN);
        RestoreDC(dc, saved);
        if msg == WM_PAINT {
            EndPaint(hwnd, &ps);
        }
        Some(0)
    })
}
