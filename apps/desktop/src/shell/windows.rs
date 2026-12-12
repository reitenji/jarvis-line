use super::{Request, SettingsSource};
use gpui::{App, Bounds, DisplayId, Pixels, Window, point, px, size};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::PathBuf,
    ptr,
};
use windows_sys::Win32::{
    Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HWND, POINT, SetLastError, WAIT_OBJECT_0},
    Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromPoint},
    System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForSingleObject},
    UI::{
        HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
        WindowsAndMessaging::*,
    },
};

// Only coordinate copies launched from this executable in this desktop session.
// A normal second launch wakes the existing app; --tray never takes focus.
pub(super) fn reopened(tx: &async_channel::Sender<Request>, tray_only: bool) -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let mut hasher = DefaultHasher::new();
    exe.to_string_lossy().to_lowercase().hash(&mut hasher);
    let name: Vec<_> = format!("Local\\JarvisLine.Gpui.{:016x}\0", hasher.finish())
        .encode_utf16()
        .collect();
    // SAFETY: the event name is terminated; inheritability and security use
    // system defaults. The owned handle lives through the blocking wait.
    let (event, existing) = unsafe {
        let raw = CreateEventW(ptr::null(), 0, 0, name.as_ptr());
        if raw.is_null() {
            return false;
        }
        let existing = GetLastError() == ERROR_ALREADY_EXISTS;
        (OwnedHandle::from_raw_handle(raw), existing)
    };
    if existing {
        return tray_only || unsafe { SetEvent(event.as_raw_handle()) != 0 };
    }
    let tx = tx.clone();
    std::thread::spawn(move || {
        while unsafe { WaitForSingleObject(event.as_raw_handle(), INFINITE) == WAIT_OBJECT_0 } {
            if tx
                .try_send(Request::Settings(SettingsSource::Reopen))
                .is_err()
            {
                break;
            }
        }
    });
    false
}

fn hwnd(window: &Window) -> Result<HWND, String> {
    let handle = HasWindowHandle::window_handle(window).map_err(|error| error.to_string())?;
    match handle.as_raw() {
        RawWindowHandle::Win32(handle) => Ok(handle.hwnd.get() as HWND),
        _ => Err("Could not find the Windows settings window.".into()),
    }
}

pub(super) fn activate(window: &Window, _cx: &App) {
    if let Ok(handle) = hwnd(window) {
        // Only bring the program forward in response to a user request. Do not
        // synthesize keystrokes to bypass the OS's foreground-window policy.
        unsafe {
            if IsIconic(handle) != 0 {
                ShowWindow(handle, SW_RESTORE);
            }
            SetForegroundWindow(handle);
        }
    }
}

pub(super) fn anchor(
    _tray: &tray_icon::TrayIcon,
    rect: tray_icon::Rect,
    _cx: &App,
) -> Option<(DisplayId, Bounds<Pixels>)> {
    if rect.size.width == 0 || rect.size.height == 0 {
        return None;
    }
    // MonitorFromPoint takes physical virtual-desktop coordinates. Select
    // the monitor before converting the icon's edges to logical pixels.
    let x = rect.position.x + f64::from(rect.size.width) * 0.5;
    let y = rect.position.y + f64::from(rect.size.height) * 0.5;
    let monitor = unsafe {
        MonitorFromPoint(
            POINT {
                x: x.floor() as i32,
                y: y.floor() as i32,
            },
            MONITOR_DEFAULTTONEAREST,
        )
    };
    if monitor.is_null() {
        return None;
    }
    let (mut dpi_x, mut dpi_y) = (96, 96);
    if unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) } < 0
        || dpi_x == 0
        || dpi_y == 0
    {
        return None;
    }
    Some((
        DisplayId::new(monitor as u64),
        logical_icon(rect, dpi_x, dpi_y),
    ))
}

fn logical_icon(rect: tray_icon::Rect, dpi_x: u32, dpi_y: u32) -> Bounds<Pixels> {
    // Match GPUI's visible_bounds, including the virtual desktop origin.
    let scale_x = dpi_x as f32 / 96.;
    let scale_y = dpi_y as f32 / 96.;
    Bounds::new(
        point(
            px(rect.position.x as f32 / scale_x),
            px(rect.position.y as f32 / scale_y),
        ),
        size(
            px(rect.size.width as f32 / scale_x),
            px(rect.size.height as f32 / scale_y),
        ),
    )
}

fn preference() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|base| base.is_absolute())
        .map(|base| base.join("Jarvis Line/hide-taskbar"))
}

pub(super) fn load_taskbar(_cx: &mut App) -> bool {
    preference().is_none_or(|path| !path.exists())
}

pub(super) fn save_taskbar(show: bool, window: &Window, _cx: &mut App) -> Result<(), String> {
    let path = preference().ok_or("Local app data is unavailable.")?;
    let previous = !path.exists();
    set_style(window, show)?;
    let result = if show {
        match std::fs::remove_file(&path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            other => other,
        }
    } else {
        std::fs::create_dir_all(path.parent().unwrap()).and_then(
            |_| match std::fs::File::create_new(&path) {
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(()),
                other => other.map(drop),
            },
        )
    };
    result.map_err(|error| {
        let _ = set_style(window, previous);
        error.to_string()
    })
}

pub(super) fn set_style(window: &Window, show: bool) -> Result<(), String> {
    let handle = hwnd(window)?;
    // SAFETY: handle belongs to the current GPUI window on the UI thread.
    unsafe {
        let current = GetWindowLongW(handle, GWL_EXSTYLE) as u32;
        let desired = if show {
            (current & !WS_EX_TOOLWINDOW) | WS_EX_APPWINDOW
        } else {
            (current & !WS_EX_APPWINDOW) | WS_EX_TOOLWINDOW
        };
        if current == desired {
            return Ok(());
        }
        let visible = IsWindowVisible(handle) != 0;
        if visible {
            ShowWindow(handle, SW_HIDE);
        }
        SetLastError(0);
        let ok = SetWindowLongW(handle, GWL_EXSTYLE, desired as i32) != 0 || GetLastError() == 0;
        let result = if ok
            && SetWindowPos(
                handle,
                ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            ) != 0
        {
            Ok(())
        } else {
            let error = io::Error::last_os_error();
            SetWindowLongW(handle, GWL_EXSTYLE, current as i32);
            Err(error.to_string())
        };
        if visible {
            ShowWindow(handle, SW_SHOW);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tray_icon::dpi::{PhysicalPosition, PhysicalSize};

    #[test]
    fn mixed_dpi_scales_the_whole_tray_rect_from_the_virtual_desktop_origin() {
        for dpi in [96, 120, 144, 168, 192] {
            let scale = f64::from(dpi) / 96.;
            let rect = tray_icon::Rect {
                position: PhysicalPosition::new(-220. * scale, -40. * scale),
                size: PhysicalSize::new((24. * scale) as u32, (32. * scale) as u32),
            };
            let expected = Bounds::new(point(px(-220.), px(-40.)), size(px(24.), px(32.)));
            assert_eq!(logical_icon(rect, dpi, dpi), expected);
        }
    }
}
