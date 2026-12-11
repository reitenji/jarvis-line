use crate::{theme, view::Locale};
use native_windows_gui as nwg;
use std::{
    cell::{Cell, RefCell},
    mem, ptr,
    rc::Rc,
    time::Instant,
};
use winapi::shared::windef::{HDC, HMONITOR, HWND, POINT, RECT};
use winapi::um::{dwmapi::DwmSetWindowAttribute, shellapi::*, wingdi::*, winuser::*};

pub const TOGGLE: u32 = WM_APP + 40;
pub const COMMAND: u32 = WM_APP + 41;
pub const TEST: usize = 101;
pub const LISTEN: usize = 102;
pub const RESTART: usize = 103;
pub const ATTENTION: usize = 104;
pub const SETTINGS: usize = 105;
pub const HOOK: usize = 106;
pub const QUIT: usize = 107;
pub const REFRESH: usize = 108;
pub const REPAIR: usize = 109;
pub const STOP: usize = 110;
const VOICE: usize = 201;
const MODE: usize = 202;
const STATUS: usize = 203;
const WATCHER: usize = 204;
const WORKER: usize = 205;
const QUEUE: usize = 206;
const WIDTH: i32 = 420;
const HEIGHT: i32 = 502;
const BASE: u32 = 0x1a1d23;
const CARD: u32 = 0x262c35;
const HEADER: u32 = 0x20252c;
const BORDER: u32 = 0x414a56;
const BADGE: u32 = 0x313943;
const DI_NORMAL: u32 = 3;
const CLI_MANIFEST: &str = include_str!("../../../native/Cargo.toml");

#[link(name = "shcore")]
extern "system" {
    fn GetDpiForMonitor(monitor: HMONITOR, kind: i32, dpi_x: *mut u32, dpi_y: *mut u32) -> i32;
}

fn version_line() -> String {
    let version = CLI_MANIFEST.split_once("[package]").and_then(|(_, table)| {
        table
            .lines()
            .map(str::trim)
            .take_while(|line| !line.starts_with('['))
            .find_map(|line| line.strip_prefix("version = \"")?.strip_suffix('"'))
    });
    let app = concat!("App v", env!("CARGO_PKG_VERSION"));
    version.map_or_else(
        || app.to_owned(),
        |cli| format!("{app} · jarvis-line {cli}"),
    )
}

#[derive(Default)]
pub struct PanelState {
    pub voice: String,
    pub mode: String,
    pub watcher: String,
    pub worker: String,
    pub queue: String,
    pub attention: bool,
    pub running: bool,
    pub available: bool,
    pub busy: bool,
    pub hooked: bool,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
fn rgb(c: u32) -> u32 {
    (c & 255) << 16 | (c & 0xff00) | (c >> 16)
}
type BoxRect = [i32; 4];
fn px(x: i32, scale: f32) -> i32 {
    (x as f32 * scale).round() as i32
}
fn rect([x, y, w, h]: BoxRect, scale: f32) -> RECT {
    RECT {
        left: px(x, scale),
        top: px(y, scale),
        right: px(x + w, scale),
        bottom: px(y + h, scale),
    }
}

fn placement(icon: BoxRect, work: BoxRect, size: [i32; 2], gap: i32) -> [i32; 2] {
    let [l, t, r, b] = work;
    let [w, h] = size;
    let [il, it, ir, ib] = icon;
    let (x, y) = if ir <= l {
        (l + gap, ib - h / 2)
    } else if il >= r {
        (r - gap - w, ib - h / 2)
    } else if ib <= t {
        (ir - w, t + gap)
    } else {
        (ir - w, it - gap - h)
    };
    [x.clamp(l, (r - w).max(l)), y.clamp(t, (b - h).max(t))]
}

unsafe fn icon_rect(manager: HWND) -> RECT {
    let mut id: NOTIFYICONIDENTIFIER = mem::zeroed();
    id.cbSize = mem::size_of_val(&id) as u32;
    id.hWnd = manager;
    id.uID = 1;
    let mut r = mem::zeroed();
    if Shell_NotifyIconGetRect(&id, &mut r) < 0 {
        let mut p = POINT { x: 0, y: 0 };
        GetCursorPos(&mut p);
        r = RECT {
            left: p.x,
            top: p.y,
            right: p.x + 1,
            bottom: p.y + 1,
        };
    }
    r
}

unsafe fn surface(dc: HDC, r: &RECT, fill: u32, stroke: u32, radius: i32) {
    SelectObject(dc, GetStockObject(DC_BRUSH as i32));
    SelectObject(dc, GetStockObject(DC_PEN as i32));
    SetDCBrushColor(dc, rgb(fill));
    SetDCPenColor(dc, rgb(stroke));
    RoundRect(dc, r.left, r.top, r.right, r.bottom, radius, radius);
}

struct Control {
    hwnd: HWND,
    bounds: BoxRect,
    font: usize,
    ink: u32,
    background: u32,
}
struct Content {
    controls: Vec<Control>,
    fonts: RefCell<Vec<nwg::Font>>,
    scale: Cell<f32>,
    running: Cell<bool>,
    badge_width: Cell<i32>,
    manager: HWND,
    loc: Locale,
}
impl Content {
    fn layout(&self, scale: f32) -> Result<(), nwg::NwgError> {
        if (scale - self.scale.get()).abs() < 0.001 {
            return Ok(());
        }
        let mut fonts = Vec::new();
        // NWG converts its logical font size to system-DPI pixels itself.
        let logical_scale = scale / nwg::scale_factor().max(1.0) as f32;
        for (face, size, weight) in [
            ("Segoe UI", 13, 400),
            ("Segoe UI", 14, 600),
            ("Segoe UI", 16, 650),
            ("Segoe UI", 21, 650),
            ("Segoe UI", 12, 500),
            ("Segoe MDL2 Assets", 14, 400),
            ("Segoe MDL2 Assets", 18, 400),
        ] {
            let mut f = nwg::Font::default();
            nwg::Font::builder()
                .family(face)
                .size_absolute(px(size, logical_scale).max(1) as u32)
                .weight(weight)
                .build(&mut f)?;
            fonts.push(f);
        }
        unsafe {
            for c in &self.controls {
                let r = rect(c.bounds, scale);
                SetWindowPos(
                    c.hwnd,
                    ptr::null_mut(),
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                SendMessageW(c.hwnd, WM_SETFONT, fonts[c.font].handle as usize, 1);
            }
        }
        self.fonts.replace(fonts);
        self.scale.set(scale);
        Ok(())
    }
    unsafe fn glyph(&self, dc: HDC, code: u16, mut bounds: RECT, color: u32) {
        let large = matches!(code, 0xe72c | 0xe713)
            && bounds.right - bounds.left >= px(21, self.scale.get());
        SelectObject(
            dc,
            self.fonts.borrow()[if large { 6 } else { 5 }].handle as _,
        );
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, rgb(color));
        DrawTextW(
            dc,
            &code,
            1,
            &mut bounds,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
    }
    unsafe fn draw(&self, dc: HDC) {
        let s = self.scale.get();
        let paint = |r, c, edge, corner| surface(dc, &rect(r, s), c, edge, px(corner, s));
        paint([0, 0, WIDTH, HEIGHT], BASE, BORDER, 10);
        paint([1, 1, WIDTH - 2, 81], HEADER, HEADER, 9);
        paint([1, 81, WIDTH - 2, 1], 0x3c525e, 0x3c525e, 0);
        for r in [
            [14, 96, 392, 64],
            [14, 172, 392, 84],
            [14, 268, 392, 52],
            [14, 332, 392, 112],
        ] {
            paint(r, CARD, BORDER, 13);
        }
        paint([18, 15, 52, 52], 0x2c3238, 0x57564f, 12);
        let mut icon = SendMessageW(self.manager, WM_GETICON, ICON_SMALL as usize, 0);
        if icon == 0 {
            icon = GetClassLongPtrW(self.manager, GCLP_HICON) as isize;
        }
        if icon != 0 {
            DrawIconEx(
                dc,
                px(24, s),
                px(21, s),
                icon as _,
                px(40, s),
                px(40, s),
                0,
                ptr::null_mut(),
                DI_NORMAL,
            );
        }
        paint([206, 18, self.badge_width.get(), 25], BADGE, BADGE, 25);
        self.glyph(
            dc,
            if self.running.get() { 0xe73e } else { 0xe769 },
            rect([211, 18, 19, 25], s),
            if self.running.get() {
                theme::CYAN
            } else {
                theme::MUTED
            },
        );
        let tile = 0x38414c;
        let ink = if self.running.get() {
            theme::CYAN
        } else {
            theme::MUTED
        };
        paint([26, 108, 39, 39], tile, tile, 12);
        paint([31, 113, 29, 29], ink, ink, 29);
        paint([34, 116, 23, 23], tile, tile, 23);
        for (i, height) in [5, 10, 15, 9, 5].into_iter().enumerate() {
            paint(
                [38 + i as i32 * 3, 128 - height / 2, 2, height],
                ink,
                ink,
                2,
            );
        }
        paint([1, 458, 418, 1], BORDER, BORDER, 0);
        for (i, code) in [0xe7b3, 0xe950, 0xe8fd].into_iter().enumerate() {
            self.glyph(
                dc,
                code,
                rect([21, 180 + i as i32 * 23, 19, 21], s),
                theme::CYAN,
            );
        }
        paint([24, 279, 28, 28], 0x34404b, 0x34404b, 8);
        self.glyph(dc, 0xe7ed, rect([25, 279, 26, 28], s), theme::GOLD);
        self.glyph(dc, 0xe9e9, rect([22, 338, 20, 23], s), theme::GOLD);
    }
    unsafe fn button(&self, item: &DRAWITEMSTRUCT) {
        let r = item.rcItem;
        let dc = item.hDC;
        let id = item.CtlID as usize;
        let disabled = item.itemState & ODS_DISABLED != 0;
        let down = item.itemState & ODS_SELECTED != 0;
        let focused = item.itemState & ODS_FOCUS != 0;
        let footer = matches!(id, SETTINGS | QUIT);
        let flat = footer || id == REFRESH;
        let parent = if footer {
            BASE
        } else if id == REFRESH {
            HEADER
        } else {
            CARD
        };
        SetDCBrushColor(dc, rgb(parent));
        FillRect(dc, &r, GetStockObject(DC_BRUSH as i32) as _);
        let mut bounds = r;
        InflateRect(&mut bounds, -1, -1);
        if !flat || down || focused {
            let color = if disabled {
                0x2d333b
            } else if down {
                0x385369
            } else if id == TEST {
                0x326ba3
            } else if flat {
                parent
            } else {
                0x324151
            };
            surface(
                dc,
                &bounds,
                color,
                if focused {
                    theme::CYAN
                } else if flat {
                    color
                } else {
                    0x435569
                },
                px(9, self.scale.get()),
            );
        }
        let mut title = [0u16; 100];
        let n = GetWindowTextW(item.hwndItem, title.as_mut_ptr(), title.len() as i32);
        let caption = match id {
            TEST => wide(self.loc.t("Test", "Dene")),
            QUIT => wide(self.loc.t("Quit", "Çıkış")),
            HOOK => wide(self.loc.t("Install hook", "Kanca kur")),
            _ => title[..n as usize].to_vec(),
        };
        let n = caption
            .iter()
            .position(|c| *c == 0)
            .unwrap_or(caption.len()) as i32;
        SelectObject(dc, self.fonts.borrow()[1].handle as _);
        SetBkMode(dc, TRANSPARENT as i32);
        let color = if disabled {
            0x9ba5af
        } else if id == QUIT {
            theme::GOLD
        } else if flat {
            theme::CYAN
        } else {
            theme::TEXT
        };
        SetTextColor(dc, rgb(color));
        let mut tr = r;
        let code = match id {
            TEST => 0xe767,
            LISTEN => 0xe768,
            STOP => 0xe71a,
            RESTART | REFRESH => 0xe72c,
            REPAIR => 0xe90f,
            HOOK => 0xe71b,
            SETTINGS => 0xe713,
            _ => 0,
        };
        if code != 0 {
            let icon = px(
                if matches!(id, REFRESH | SETTINGS) {
                    22
                } else {
                    16
                },
                self.scale.get(),
            );
            let gap = px(6, self.scale.get());
            let mut text_size = mem::zeroed();
            GetTextExtentPoint32W(dc, caption.as_ptr(), n, &mut text_size);
            let text_width = if id == REFRESH { 0 } else { text_size.cx + gap };
            // Prefer the complete native label when a translation fills its button.
            if text_width + icon + px(8, self.scale.get()) > r.right {
                DrawTextW(
                    dc,
                    caption.as_ptr(),
                    n,
                    &mut tr,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                );
                return;
            }
            let left = ((r.right - icon - text_width) / 2).max(2);
            self.glyph(
                dc,
                code,
                RECT {
                    left,
                    right: left + icon,
                    top: r.top,
                    bottom: r.bottom,
                },
                color,
            );
            if id == REFRESH {
                return;
            }
            tr.left = left + icon + gap;
            tr.right = r.right - px(2, self.scale.get());
            SelectObject(dc, self.fonts.borrow()[1].handle as _);
        }
        DrawTextW(
            dc,
            caption.as_ptr(),
            n,
            &mut tr,
            (if code == 0 { DT_CENTER } else { DT_LEFT })
                | DT_VCENTER
                | DT_SINGLELINE
                | DT_END_ELLIPSIS
                | DT_NOPREFIX,
        );
    }
}

pub struct Panel {
    window: nwg::Window,
    content: Rc<Content>,
    handlers: Vec<nwg::RawEventHandler>,
    tray_dismiss: Rc<Cell<Option<Instant>>>,
}
impl Drop for Panel {
    fn drop(&mut self) {
        for h in self.handlers.drain(..) {
            let _ = nwg::unbind_raw_event_handler(&h);
        }
    }
}

impl Panel {
    pub fn new(manager: HWND, loc: Locale) -> Result<Self, nwg::NwgError> {
        let mut window = nwg::Window::default();
        nwg::Window::builder()
            .title("Jarvis Line quick panel")
            .size((WIDTH, HEIGHT))
            .flags(nwg::WindowFlags::POPUP)
            .ex_flags(WS_EX_TOOLWINDOW)
            .build(&mut window)?;
        let hwnd = window.handle.hwnd().unwrap();
        let mut controls = Vec::new();
        let mut child = |id: usize,
                         name: &str,
                         bounds: BoxRect,
                         font: usize,
                         ink: u32,
                         bg: u32,
                         style: u32,
                         is_button: bool|
         -> Result<HWND, nwg::NwgError> {
            let h = unsafe {
                CreateWindowExW(
                    0,
                    wide(if is_button { "BUTTON" } else { "STATIC" }).as_ptr(),
                    wide(name).as_ptr(),
                    WS_CHILD | WS_VISIBLE | style,
                    0,
                    0,
                    1,
                    1,
                    hwnd,
                    id as _,
                    ptr::null_mut(),
                    ptr::null_mut(),
                )
            };
            if h.is_null() {
                return Err(nwg::NwgError::control_create(
                    "Could not create a quick panel control",
                ));
            }
            controls.push(Control {
                hwnd: h,
                bounds,
                font,
                ink,
                background: bg,
            });
            Ok(h)
        };
        let mut label = |id, name: &str, bounds, font, ink, bg, align| {
            child(
                id,
                name,
                bounds,
                font,
                ink,
                bg,
                align | SS_CENTERIMAGE | SS_NOPREFIX | SS_ENDELLIPSIS,
                false,
            )
        };
        label(
            0,
            "Jarvis Line",
            [85, 13, 121, 31],
            3,
            theme::TEXT,
            HEADER,
            SS_LEFT,
        )?;
        label(
            0,
            &version_line(),
            [86, 45, 237, 25],
            0,
            theme::MUTED,
            HEADER,
            SS_LEFT,
        )?;
        label(
            STATUS,
            "…",
            [230, 19, 81, 23],
            1,
            theme::CYAN,
            BADGE,
            SS_LEFT,
        )?;
        label(
            VOICE,
            "…",
            [78, 103, 209, 25],
            2,
            theme::TEXT,
            CARD,
            SS_LEFT,
        )?;
        label(MODE, "", [78, 129, 212, 24], 0, theme::MUTED, CARD, SS_LEFT)?;
        for (i, (id, name)) in [
            (WATCHER, loc.t("Watcher", "Oturum takibi")),
            (WORKER, loc.t("Audio worker", "Ses işleyicisi")),
            (QUEUE, loc.t("Queue", "Kuyruk")),
        ]
        .iter()
        .enumerate()
        {
            let y = 180 + i as i32 * 23;
            label(0, name, [46, y, 135, 21], 1, theme::MUTED, CARD, SS_LEFT)?;
            label(*id, "—", [186, y, 204, 21], 1, theme::TEXT, CARD, SS_RIGHT)?;
        }
        label(
            0,
            loc.t("Attention alerts", "Dikkat uyarıları"),
            [62, 274, 245, 23],
            1,
            theme::TEXT,
            CARD,
            SS_LEFT,
        )?;
        label(
            0,
            loc.t(
                "Speak questions and permission requests",
                "Soru ve izin isteklerini seslendir",
            ),
            [62, 296, 264, 18],
            4,
            theme::MUTED,
            CARD,
            SS_LEFT,
        )?;
        label(
            0,
            loc.t("Controls", "Denetimler"),
            [49, 338, 160, 23],
            1,
            theme::GOLD,
            CARD,
            SS_LEFT,
        )?;
        label(
            0,
            "Jarvis Line Manager",
            [16, 469, 170, 24],
            4,
            theme::MUTED,
            BASE,
            SS_LEFT,
        )?;
        for (id, name, r) in [
            (REFRESH, loc.t("Refresh", "Yenile"), [324, 21, 76, 34]),
            (TEST, loc.t("Test voice", "Sesi dene"), [299, 112, 94, 33]),
            (LISTEN, loc.t("Start", "Başlat"), [26, 366, 112, 29]),
            (STOP, loc.t("Stop", "Durdur"), [148, 366, 112, 29]),
            (
                RESTART,
                loc.t("Restart", "Yeniden başlat"),
                [270, 366, 123, 29],
            ),
            (REPAIR, loc.t("Repair", "Onar"), [26, 402, 177, 30]),
            (
                HOOK,
                loc.t("Connect Codex", "Codex’i bağla"),
                [211, 402, 182, 30],
            ),
            (SETTINGS, loc.t("Settings", "Ayarlar"), [251, 463, 104, 34]),
            (QUIT, loc.t("Quit manager", "Çıkış"), [358, 463, 51, 34]),
        ] {
            child(
                id,
                name,
                r,
                1,
                theme::TEXT,
                CARD,
                WS_TABSTOP | BS_OWNERDRAW,
                true,
            )?;
        }
        let toggle = child(
            ATTENTION,
            loc.t("Attention alerts", "Dikkat uyarıları"),
            [338, 277, 54, 34],
            0,
            theme::TEXT,
            CARD,
            WS_TABSTOP | BS_AUTOCHECKBOX,
            true,
        )?;
        let content = Rc::new(Content {
            controls,
            fonts: RefCell::default(),
            scale: Cell::new(0.),
            running: Cell::new(false),
            badge_width: Cell::new(100),
            manager,
            loc,
        });
        content.layout(unsafe { GetDpiForWindow(hwnd).max(96) as f32 / 96. })?;
        let tray_dismiss = Rc::new(Cell::new(None));
        let c = Rc::clone(&content);
        let last = Rc::clone(&tray_dismiss);
        let main_handler =
            nwg::bind_raw_event_handler(&window.handle, 0x10050, move |h, msg, wp, lp| unsafe {
                match msg {
                    WM_PRINTCLIENT => {
                        c.draw(wp as HDC);
                        Some(0)
                    }
                    WM_PAINT => {
                        let mut p = mem::zeroed();
                        let dc = BeginPaint(h, &mut p);
                        c.draw(dc);
                        EndPaint(h, &p);
                        Some(0)
                    }
                    WM_ERASEBKGND => Some(1),
                    WM_CTLCOLORSTATIC => {
                        let item = c.controls.iter().find(|ctrl| ctrl.hwnd == lp as HWND)?;
                        let dc = wp as HDC;
                        SetBkColor(dc, rgb(item.background));
                        SetTextColor(dc, rgb(item.ink));
                        SetDCBrushColor(dc, rgb(item.background));
                        Some(GetStockObject(DC_BRUSH as i32) as isize)
                    }
                    WM_DRAWITEM if lp != 0 => {
                        c.button(&*(lp as *const DRAWITEMSTRUCT));
                        Some(1)
                    }
                    WM_CLOSE => {
                        ShowWindow(h, SW_HIDE);
                        Some(0)
                    }
                    WM_ACTIVATE if wp & 0xffff == WA_INACTIVE as usize => {
                        if IsWindowVisible(h) != 0 {
                            let mut p = POINT { x: 0, y: 0 };
                            GetCursorPos(&mut p);
                            if PtInRect(&icon_rect(manager), p) != 0
                                && GetAsyncKeyState(VK_LBUTTON) < 0
                            {
                                last.set(Some(Instant::now()));
                            }
                            ShowWindow(h, SW_HIDE);
                        }
                        None
                    }
                    WM_COMMAND => {
                        let id = wp & 0xffff;
                        if id == IDCANCEL as usize {
                            ShowWindow(h, SW_HIDE);
                            return Some(0);
                        }
                        if id == IDOK as usize {
                            let target = GetFocus();
                            if !target.is_null()
                                && IsChild(h, target) != 0
                                && IsWindowEnabled(target) != 0
                            {
                                PostMessageW(target, BM_CLICK, 0, 0);
                            }
                            return Some(0);
                        }
                        if (TEST..=STOP).contains(&id)
                            && wp >> 16 == BN_CLICKED as usize
                            && IsWindowEnabled(GetDlgItem(h, id as i32)) != 0
                        {
                            PostMessageW(manager, COMMAND, id, 0);
                            return Some(0);
                        }
                        None
                    }
                    _ => None,
                }
            })?;
        let s = Rc::clone(&content);
        let check_handler = nwg::bind_raw_event_handler(
            &nwg::ControlHandle::Hwnd(toggle),
            0x10051,
            move |h, msg, wp, _| unsafe {
                if !matches!(msg, WM_PAINT | WM_PRINTCLIENT) {
                    return None;
                }
                let mut ps = mem::zeroed();
                let dc = if msg == WM_PAINT {
                    BeginPaint(h, &mut ps)
                } else {
                    wp as HDC
                };
                let scale = s.scale.get();
                let on = SendMessageW(h, BM_GETCHECK, 0, 0) == BST_CHECKED as isize;
                surface(dc, &rect([0, 0, 54, 34], scale), CARD, CARD, 0);
                let enabled = IsWindowEnabled(h) != 0;
                let color = if on && enabled { 0x36749a } else { 0x424b57 };
                surface(
                    dc,
                    &rect([2, 5, 50, 24], scale),
                    color,
                    if GetFocus() == h { theme::CYAN } else { color },
                    px(24, scale),
                );
                surface(
                    dc,
                    &rect([if on { 29 } else { 5 }, 8, 20, 18], scale),
                    if enabled { theme::TEXT } else { theme::MUTED },
                    color,
                    px(21, scale),
                );
                if msg == WM_PAINT {
                    EndPaint(h, &ps);
                }
                Some(0)
            },
        )?;
        unsafe {
            let rounded = 2u32;
            DwmSetWindowAttribute(hwnd, 33, &rounded as *const _ as _, 4);
        }
        let panel = Self {
            window,
            content,
            handlers: vec![main_handler, check_handler],
            tray_dismiss,
        };
        panel.update(&PanelState {
            busy: true,
            ..PanelState::default()
        });
        Ok(panel)
    }
    fn hwnd(&self) -> HWND {
        self.window.handle.hwnd().unwrap()
    }
    pub fn visible(&self) -> bool {
        unsafe { IsWindowVisible(self.hwnd()) != 0 }
    }
    pub fn hide(&self) {
        unsafe {
            ShowWindow(self.hwnd(), SW_HIDE);
        }
    }
    pub fn toggle(&self) {
        self.show_or_hide(false);
    }
    pub fn toggle_from_keyboard(&self) {
        self.show_or_hide(true);
    }
    fn show_or_hide(&self, keyboard: bool) {
        if self.visible() {
            self.hide();
            return;
        }
        if self
            .tray_dismiss
            .take()
            .is_some_and(|t| t.elapsed().as_millis() < 450)
        {
            return;
        }
        unsafe {
            let h = self.hwnd();
            let icon = icon_rect(self.content.manager);
            let monitor = MonitorFromRect(&icon, MONITOR_DEFAULTTONEAREST);
            let mut mi: MONITORINFO = mem::zeroed();
            mi.cbSize = mem::size_of_val(&mi) as u32;
            if GetMonitorInfoW(monitor, &mut mi) == 0 {
                return;
            }
            let work = mi.rcWork;
            let (mut dpi_x, mut dpi_y) = (0, 0);
            if GetDpiForMonitor(monitor, 0, &mut dpi_x, &mut dpi_y) < 0 {
                dpi_x = GetDpiForWindow(self.content.manager);
            }
            let mut scale = dpi_x.max(96) as f32 / 96.;
            scale = scale
                .min((work.right - work.left - 8).max(1) as f32 / WIDTH as f32)
                .min((work.bottom - work.top - 8).max(1) as f32 / HEIGHT as f32);
            if self.content.layout(scale).is_err() {
                return;
            }
            let size = [px(WIDTH, scale), px(HEIGHT, scale)];
            let [x, y] = placement(
                [icon.left, icon.top, icon.right, icon.bottom],
                [work.left, work.top, work.right, work.bottom],
                size,
                px(8, scale),
            );
            SetWindowPos(h, HWND_TOPMOST, x, y, size[0], size[1], SWP_SHOWWINDOW);
            SetForegroundWindow(h);
            SetFocus(if keyboard {
                GetDlgItem(h, REFRESH as i32)
            } else {
                h
            });
            RedrawWindow(
                h,
                ptr::null(),
                ptr::null_mut(),
                RDW_INVALIDATE | RDW_ALLCHILDREN,
            );
        }
    }
    pub fn update(&self, state: &PanelState) {
        self.content.running.set(state.running);
        let h = self.hwnd();
        let l = self.content.loc;
        let status = if !state.available && state.busy {
            l.t("Loading…", "Yükleniyor…")
        } else if !state.available {
            l.t("Unavailable", "Kullanılamıyor")
        } else if state.running {
            l.t("Live", "Etkin")
        } else {
            l.t("Stopped", "Durdu")
        };
        unsafe {
            let label = GetDlgItem(h, STATUS as i32);
            let dc = GetDC(label);
            let mut size = mem::zeroed();
            let units = wide(status);
            let old_font = SelectObject(dc, self.content.fonts.borrow()[1].handle as _);
            GetTextExtentPoint32W(dc, units.as_ptr(), (units.len() - 1) as i32, &mut size);
            SelectObject(dc, old_font);
            ReleaseDC(label, dc);
            let scale = self.content.scale.get();
            let width = (size.cx as f32 / scale).ceil() as i32 + 2;
            self.content.badge_width.set(width + 30);
            let r = rect([230, 19, width, 23], scale);
            SetWindowPos(
                label,
                ptr::null_mut(),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
            for (id, text) in [
                (STATUS, status),
                (VOICE, &state.voice),
                (MODE, &state.mode),
                (WATCHER, &state.watcher),
                (WORKER, &state.worker),
                (QUEUE, &state.queue),
            ] {
                SetWindowTextW(
                    GetDlgItem(h, id as i32),
                    wide(if text.is_empty() { "—" } else { text }).as_ptr(),
                );
            }
            for (id, enabled) in [
                (TEST, state.available),
                (LISTEN, state.available && !state.running),
                (STOP, state.running),
                (RESTART, state.available),
                (ATTENTION, state.available),
                (HOOK, state.available && !state.hooked),
                (REPAIR, state.available),
                (REFRESH, true),
            ] {
                EnableWindow(GetDlgItem(h, id as i32), (enabled && !state.busy) as i32);
            }
            let hook = GetDlgItem(h, HOOK as i32);
            ShowWindow(hook, if state.hooked { SW_HIDE } else { SW_SHOWNA });
            let r = rect(
                [26, 402, if state.hooked { 367 } else { 177 }, 30],
                self.content.scale.get(),
            );
            SetWindowPos(
                GetDlgItem(h, REPAIR as i32),
                ptr::null_mut(),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            let switch = GetDlgItem(h, ATTENTION as i32);
            SendMessageW(switch, BM_SETCHECK, state.attention as usize, 0);
            RedrawWindow(
                h,
                ptr::null(),
                ptr::null_mut(),
                RDW_INVALIDATE | RDW_ALLCHILDREN,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::placement;
    #[test]
    fn left_taskbar_on_negative_monitor() {
        assert_eq!(
            placement([-1280, 702, -1232, 726], [-1232, 0, 0, 768], [430, 470], 8),
            [-1224, 298]
        );
    }
    #[test]
    fn right_taskbar_clamps_to_work_area() {
        assert_eq!(
            placement([1872, 1020, 1920, 1044], [0, 0, 1872, 1080], [430, 470], 8),
            [1434, 610]
        );
    }
    #[test]
    fn top_taskbar_opens_down() {
        assert_eq!(
            placement([1500, 0, 1528, 40], [0, 40, 1920, 1080], [430, 470], 8),
            [1098, 48]
        );
    }
}
