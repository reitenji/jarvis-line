use crate::theme::{
    pixel, Page, FOOTER_TOP, HEADER_HEIGHT, VOICE_TEST_X, VOICE_TEST_Y, WINDOW_HEIGHT, WINDOW_WIDTH,
};
use crate::view::Locale;
use native_windows_gui as nwg;
use std::{cell::Cell, mem, ptr, rc::Rc};
use winapi::shared::windef::{HICON, HWND, POINT, RECT};
use winapi::um::{shellapi::*, winuser::*};

const TRAY: u32 = WM_APP + 34;
const LAYOUT: u32 = WM_APP + 35;
pub const OPEN_WINDOW: u32 = WM_APP + 36;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

// Scope shortcut activation to this exact installation, including portable copies.
fn instance_property() -> Option<Vec<u16>> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hash = DefaultHasher::new();
    std::env::current_exe()
        .ok()?
        .to_string_lossy()
        .to_lowercase()
        .hash(&mut hash);
    Some(wide(&format!("JarvisLine.Window.{:016x}", hash.finish())))
}
pub fn activate_existing(show_settings: bool) -> bool {
    let Some(key) = instance_property() else {
        return false;
    };
    unsafe {
        let class = wide("NativeWindowsGuiWindow");
        let mut after = ptr::null_mut();
        loop {
            after = FindWindowExW(ptr::null_mut(), after, class.as_ptr(), ptr::null());
            if after.is_null() {
                return false;
            }
            if !GetPropW(after, key.as_ptr()).is_null() {
                if !show_settings {
                    return true;
                }
                let mut pid = 0;
                GetWindowThreadProcessId(after, &mut pid);
                AllowSetForegroundWindow(pid);
                return PostMessageW(after, OPEN_WINDOW, 0, 0) != 0;
            }
        }
    }
}

pub fn offset(x: i32, y: i32, dpi: u32, dx: i32, dy: i32) -> (i32, i32) {
    if y < pixel(HEADER_HEIGHT, dpi) {
        (if x >= pixel(480, dpi) { dx } else { 0 }, 0)
    } else if y >= pixel(FOOTER_TOP, dpi) {
        (if x >= pixel(600, dpi) { dx } else { 0 }, dy)
    } else {
        (
            if x >= pixel(205, dpi) { dx / 2 } else { 0 },
            (dy / 4).min(pixel(48, dpi)),
        )
    }
}

pub fn show_taskbar(window: &nwg::Window, show: bool) {
    let hwnd = window.handle.hwnd().unwrap();
    unsafe {
        let style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        let new = if show {
            (style & !WS_EX_TOOLWINDOW) | WS_EX_APPWINDOW
        } else {
            (style & !WS_EX_APPWINDOW) | WS_EX_TOOLWINDOW
        };
        if style == new {
            return;
        }
        let visible = IsWindowVisible(hwnd) != 0;
        if visible {
            ShowWindow(hwnd, SW_HIDE);
        }
        SetWindowLongW(hwnd, GWL_EXSTYLE, new as i32);
        SetWindowPos(
            hwnd,
            ptr::null_mut(),
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
        if visible {
            ShowWindow(hwnd, SW_SHOW);
        }
    }
}

unsafe fn tray_data(hwnd: HWND, icon: HICON) -> NOTIFYICONDATAW {
    let mut data: NOTIFYICONDATAW = mem::zeroed();
    data.cbSize = mem::size_of_val(&data) as u32;
    data.hWnd = hwnd;
    data.uID = 1;
    data.hIcon = icon;
    data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
    data.uCallbackMessage = TRAY;
    for (slot, unit) in data.szTip.iter_mut().zip("Jarvis Line".encode_utf16()) {
        *slot = unit;
    }
    data
}

unsafe fn add_icon(data: &mut NOTIFYICONDATAW) -> bool {
    if Shell_NotifyIconW(NIM_ADD, data) == 0 {
        return false;
    }
    *data.u.uVersion_mut() = NOTIFYICON_VERSION_4;
    Shell_NotifyIconW(NIM_SETVERSION, data);
    true
}

pub fn remove_icon(hwnd: HWND) {
    unsafe {
        Shell_NotifyIconW(NIM_DELETE, &mut tray_data(hwnd, ptr::null_mut()));
    }
}

unsafe fn tray_menu(hwnd: HWND, runtime: HWND, test: HWND, loc: Locale) -> i32 {
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return 0;
    }
    let item = |id, label: &str, enabled| {
        let flags = if enabled {
            MF_STRING
        } else {
            MF_STRING | MF_GRAYED
        };
        AppendMenuW(menu, flags, id, wide(label).as_ptr());
    };
    item(1, loc.t("Open Jarvis Line", "Jarvis Line’ı aç"), true);
    AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
    let mut chars = [0u16; 128];
    let n = GetWindowTextW(runtime, chars.as_mut_ptr(), chars.len() as i32);
    item(
        2,
        &String::from_utf16_lossy(&chars[..n as usize]),
        IsWindowEnabled(runtime) != 0,
    );
    item(
        3,
        loc.t("Test voice", "Sesi dene"),
        IsWindowEnabled(test) != 0,
    );
    AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
    item(4, loc.t("Quit manager", "Yöneticiden çık"), true);
    let mut id: NOTIFYICONIDENTIFIER = mem::zeroed();
    id.cbSize = mem::size_of_val(&id) as u32;
    id.hWnd = hwnd;
    id.uID = 1;
    let mut icon_rect: RECT = mem::zeroed();
    let mut point: POINT = mem::zeroed();
    if Shell_NotifyIconGetRect(&id, &mut icon_rect) >= 0 {
        point.x = icon_rect.right;
        point.y = icon_rect.top;
    } else {
        GetCursorPos(&mut point);
    }
    // The popup needs a foreground owner for keyboard input and click-away dismissal.
    // A zero-size tool window lets the manager stay hidden or behind other apps.
    let owner = CreateWindowExW(
        WS_EX_TOOLWINDOW,
        wide("STATIC").as_ptr(),
        wide("Jarvis Line menu").as_ptr(),
        WS_POPUP,
        point.x,
        point.y,
        0,
        0,
        ptr::null_mut(),
        ptr::null_mut(),
        ptr::null_mut(),
        ptr::null_mut(),
    );
    if owner.is_null() {
        DestroyMenu(menu);
        return 0;
    }
    ShowWindow(owner, SW_SHOWNOACTIVATE);
    SetForegroundWindow(owner);
    let choice = TrackPopupMenuEx(
        menu,
        TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON,
        point.x,
        point.y,
        owner,
        ptr::null_mut(),
    );
    DestroyMenu(menu);
    PostMessageW(owner, WM_NULL, 0, 0);
    DestroyWindow(owner);
    if choice == 0 {
        Shell_NotifyIconW(NIM_SETFOCUS, &mut tray_data(hwnd, ptr::null_mut()));
    }
    choice
}

pub fn bind(
    w: &nwg::Window,
    icon: HICON,
    test: HWND,
    runtime: HWND,
    locale: Locale,
    header_buttons: [HWND; 4],
    page: Rc<Cell<Page>>,
) -> Result<nwg::RawEventHandler, nwg::NwgError> {
    let hwnd = w.handle.hwnd().unwrap();
    let mut children = Vec::new();
    let taskbar_created = unsafe {
        let mut child = GetWindow(hwnd, GW_CHILD);
        while !child.is_null() {
            let mut r: RECT = mem::zeroed();
            GetWindowRect(child, &mut r);
            let mut p = POINT {
                x: r.left,
                y: r.top,
            };
            ScreenToClient(hwnd, &mut p);
            children.push((child, p));
            child = GetWindow(child, GW_HWNDNEXT);
        }
        let name: Vec<u16> = "TaskbarCreated\0".encode_utf16().collect();
        RegisterWindowMessageW(name.as_ptr())
    };
    let hidden = Cell::new(false);
    let was_zoomed = Cell::new(false);
    let registered = Cell::new(unsafe { add_icon(&mut tray_data(hwnd, icon)) });
    let menu_open = Cell::new(false);
    if let Some(key) = instance_property() {
        unsafe {
            SetPropW(hwnd, key.as_ptr(), 1usize as _);
        }
    }
    nwg::bind_raw_event_handler(&w.handle, 0x10019, move |hwnd, msg, wp, lp| unsafe {
        let mut data = tray_data(hwnd, icon);
        let restore = || {
            if hidden.replace(false) || IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
                ShowWindow(
                    hwnd,
                    if was_zoomed.get() {
                        SW_MAXIMIZE
                    } else {
                        SW_RESTORE
                    },
                );
            }
            SetForegroundWindow(GetLastActivePopup(hwnd));
        };
        match msg {
            WM_SYSCOMMAND if wp & 0xfff0 == SC_CLOSE => {
                PostMessageW(hwnd, WM_SYSCOMMAND, SC_MINIMIZE, 0);
                Some(0)
            }
            WM_SYSCOMMAND if wp & 0xfff0 == SC_MINIMIZE => {
                was_zoomed.set(IsZoomed(hwnd) != 0);
                if !registered.get() && !add_icon(&mut data) {
                    return None;
                }
                registered.set(true);
                hidden.set(true);
                ShowWindow(hwnd, SW_HIDE);
                Some(0)
            }
            OPEN_WINDOW => {
                restore();
                Some(0)
            }
            TRAY if IsWindowEnabled(hwnd) == 0 => {
                SetForegroundWindow(GetLastActivePopup(hwnd));
                Some(0)
            }
            TRAY => {
                let event = (lp as u32) & 0xffff;
                if matches!(event, NIN_SELECT | NIN_KEYSELECT) {
                    PostMessageW(
                        hwnd,
                        crate::panel::TOGGLE,
                        (event == NIN_KEYSELECT) as usize,
                        0,
                    );
                } else if event == WM_CONTEXTMENU && !menu_open.replace(true) {
                    let command = tray_menu(hwnd, runtime, test, locale);
                    menu_open.set(false);
                    match command {
                        1 => restore(),
                        2 | 3 => {
                            let button = if command == 2 { runtime } else { test };
                            PostMessageW(
                                hwnd,
                                WM_COMMAND,
                                GetDlgCtrlID(button) as usize & 0xffff,
                                button as isize,
                            );
                        }
                        4 => {
                            PostMessageW(hwnd, WM_CLOSE, 0, 0);
                        }
                        _ => {}
                    }
                }
                Some(0)
            }
            m if m != 0 && m == taskbar_created => {
                registered.set(add_icon(&mut data));
                if !registered.get() && hidden.get() {
                    restore();
                }
                Some(0)
            }
            WM_DESTROY => {
                remove_icon(hwnd);
                None
            }
            WM_GETMINMAXINFO if lp != 0 => {
                let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                let mut info: MONITORINFO = mem::zeroed();
                info.cbSize = mem::size_of_val(&info) as u32;
                if GetMonitorInfoW(monitor, &mut info) == 0 {
                    return None;
                }
                let bounds = &mut *(lp as *mut MINMAXINFO);
                bounds.ptMaxPosition = POINT {
                    x: info.rcWork.left - info.rcMonitor.left,
                    y: info.rcWork.top - info.rcMonitor.top,
                };
                bounds.ptMaxSize = POINT {
                    x: info.rcWork.right - info.rcWork.left,
                    y: info.rcWork.bottom - info.rcWork.top,
                };
                Some(0)
            }
            WM_NCHITTEST => {
                let mut pt = POINT {
                    x: lp as i16 as i32,
                    y: (lp >> 16) as i16 as i32,
                };
                for button in header_buttons {
                    let mut r: RECT = mem::zeroed();
                    GetWindowRect(button, &mut r);
                    if PtInRect(&r, pt) != 0 {
                        return Some(HTCLIENT as isize);
                    }
                }
                ScreenToClient(hwnd, &mut pt);
                if pt.y >= 0 && pt.y < pixel(HEADER_HEIGHT, GetDpiForWindow(hwnd)) {
                    Some(HTCAPTION as isize)
                } else {
                    None
                }
            }
            WM_SIZE if wp != SIZE_MINIMIZED => {
                SendMessageW(hwnd, LAYOUT, 0, 0);
                None
            }
            LAYOUT => {
                let mut client: RECT = mem::zeroed();
                GetClientRect(hwnd, &mut client);
                let dpi = GetDpiForWindow(hwnd).max(96);
                let dx = client.right - pixel(WINDOW_WIDTH, dpi);
                let dy = client.bottom - pixel(WINDOW_HEIGHT, dpi);
                for &(child, pos) in &children {
                    let (x, y) = if child == test && page.get() == Page::Voice {
                        (pixel(VOICE_TEST_X, dpi), pixel(VOICE_TEST_Y, dpi))
                    } else {
                        (pos.x, pos.y)
                    };
                    let (ox, oy) = offset(x, y, dpi, dx, dy);
                    SetWindowPos(
                        child,
                        ptr::null_mut(),
                        x + ox,
                        y + oy,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
                InvalidateRect(hwnd, ptr::null(), 0);
                Some(0)
            }
            _ => None,
        }
    })
}
pub fn layout(w: &nwg::Window) {
    unsafe {
        SendMessageW(w.handle.hwnd().unwrap(), LAYOUT, 0, 0);
    }
}
