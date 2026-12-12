//! Auto mode is a geometry heuristic. No screenshots, titles, app names or
//! process enumeration. Do no work when the user leaves auto mode disabled.
#[cfg(any(windows, target_os = "macos"))]
pub(super) fn active() -> bool {
    use std::{
        sync::Mutex,
        time::{Duration, Instant},
    };
    static LAST: Mutex<Option<(Instant, bool)>> = Mutex::new(None);
    let Ok(mut last) = LAST.lock() else {
        return false;
    };
    if let Some((t, active)) = *last {
        if t.elapsed() < Duration::from_millis(350) {
            return active;
        }
    }
    let active = foreground_fills_display();
    *last = Some((Instant::now(), active));
    active
}

#[cfg(not(any(windows, target_os = "macos")))]
pub(super) fn active() -> bool {
    false
}

#[cfg(windows)]
fn foreground_fills_display() -> bool {
    #[repr(C)]
    #[derive(Default)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }
    #[repr(C)]
    struct Info {
        size: u32,
        monitor: Rect,
        work: Rect,
        flags: u32,
    }
    #[repr(C)]
    #[derive(Default)]
    struct Point {
        x: i32,
        y: i32,
    }
    #[link(name = "user32")]
    extern "system" {
        fn GetForegroundWindow() -> usize;
        fn GetShellWindow() -> usize;
        fn GetDesktopWindow() -> usize;
        fn GetClientRect(hwnd: usize, rect: *mut Rect) -> i32;
        fn ClientToScreen(hwnd: usize, origin: *mut Point) -> i32;
        fn MonitorFromWindow(hwnd: usize, flags: u32) -> usize;
        fn GetMonitorInfoW(monitor: usize, info: *mut Info) -> i32;
    }
    // SAFETY: the stack structures have the Win32 ABI and remain valid for
    // each synchronous call. No window or monitor handle escapes this scope.
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd == 0 || hwnd == GetShellWindow() || hwnd == GetDesktopWindow() {
            return false;
        }
        let mut info: Info = std::mem::zeroed();
        info.size = std::mem::size_of::<Info>() as u32;
        let mut client = Rect::default();
        let mut origin = Point::default();
        if GetMonitorInfoW(MonitorFromWindow(hwnd, 0), &mut info) == 0
            || GetClientRect(hwnd, &mut client) == 0
            || ClientToScreen(hwnd, &mut origin) == 0
        {
            return false;
        }
        let m = info.monitor;
        origin.x <= m.left
            && origin.y <= m.top
            && origin.x.saturating_add(client.right) >= m.right
            && origin.y.saturating_add(client.bottom) >= m.bottom
    }
}

#[cfg(target_os = "macos")]
fn foreground_fills_display() -> bool {
    type CF = *const std::ffi::c_void;
    #[repr(C)]
    #[derive(Default)]
    struct Rect {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    }
    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        static kCGWindowLayer: CF;
        static kCGWindowBounds: CF;
        fn CGWindowListCopyWindowInfo(options: u32, relative_to: u32) -> CF;
        fn CGRectMakeWithDictionaryRepresentation(dict: CF, rect: *mut Rect) -> bool;
        fn CGGetActiveDisplayList(max: u32, displays: *mut u32, count: *mut u32) -> i32;
        fn CGDisplayBounds(display: u32) -> Rect;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFArrayGetCount(array: CF) -> isize;
        fn CFArrayGetValueAtIndex(array: CF, index: isize) -> CF;
        fn CFDictionaryGetValue(dict: CF, key: CF) -> CF;
        fn CFNumberGetValue(number: CF, kind: isize, value: *mut i32) -> u8;
        fn CFRelease(value: CF);
    }
    // SAFETY: dictionaries and their layer/bounds values are borrowed only
    // while the copied array is retained. CGRect uses doubles on 64-bit macOS.
    unsafe {
        // OnScreenOnly | ExcludeDesktopElements. First normal layer is frontmost.
        let windows = CGWindowListCopyWindowInfo(1 | 16, 0);
        if windows.is_null() {
            return false;
        }
        let mut front = Rect::default();
        for i in 0..CFArrayGetCount(windows) {
            let window = CFArrayGetValueAtIndex(windows, i);
            let layer = CFDictionaryGetValue(window, kCGWindowLayer);
            let mut n = 0;
            if layer.is_null() || CFNumberGetValue(layer, 3, &mut n) == 0 || n != 0 {
                continue;
            }
            let bounds = CFDictionaryGetValue(window, kCGWindowBounds);
            if !bounds.is_null() && CGRectMakeWithDictionaryRepresentation(bounds, &mut front) {
                break;
            }
        }
        CFRelease(windows);
        let mut displays = [0; 32];
        let mut count = 0;
        front.width > 0.0
            && CGGetActiveDisplayList(displays.len() as u32, displays.as_mut_ptr(), &mut count) == 0
            && displays.iter().take(count as usize).any(|&display| {
                let screen = CGDisplayBounds(display);
                front.x <= screen.x
                    && front.y <= screen.y
                    && front.x + front.width >= screen.x + screen.width
                    && front.y + front.height >= screen.y + screen.height
            })
    }
}
