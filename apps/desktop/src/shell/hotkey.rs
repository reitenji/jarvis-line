//! One reserved chord, registered only by the running desktop manager.
//! No event tap, keyboard hook or focus change is needed.
use super::{Request, Sender};

#[cfg(windows)]
pub(super) fn install(tx: Sender<Request>) {
    use std::ptr::null_mut;
    use windows_sys::Win32::UI::{
        Input::KeyboardAndMouse::{
            MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey, VK_J,
        },
        WindowsAndMessaging::{GetMessageW, MSG, WM_HOTKEY},
    };
    const ID: i32 = 0x4a;
    std::thread::spawn(move || {
        // A portable update can overlap the old manager for a few seconds.
        for attempt in 0..=6 {
            // SAFETY: a null HWND binds this chord to this worker's message queue.
            if unsafe {
                RegisterHotKey(
                    null_mut(),
                    ID,
                    MOD_CONTROL | MOD_ALT | MOD_NOREPEAT,
                    VK_J.into(),
                )
            } != 0
            {
                let mut msg = MSG::default();
                // SAFETY: msg is writable and registration stays on this thread.
                while unsafe { GetMessageW(&mut msg, null_mut(), WM_HOTKEY, WM_HOTKEY) } > 0 {
                    if msg.message == WM_HOTKEY
                        && msg.wParam == ID as usize
                        && tx.try_send(Request::Playback(None)).is_err()
                    {
                        break;
                    }
                }
                unsafe {
                    UnregisterHotKey(null_mut(), ID);
                }
                return;
            }
            if attempt < 6 {
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
        }
        let _ = tx.try_send(Request::ShortcutBusy);
    });
}

#[cfg(target_os = "macos")]
mod carbon {
    use super::*;
    use std::{ffi::c_void, ptr::null_mut, sync::OnceLock};
    type Handle = *mut c_void;
    #[repr(C)]
    #[derive(Clone, Copy, PartialEq)]
    struct Chord {
        signature: u32,
        id: u32,
    }
    #[repr(C)]
    struct Event {
        class: u32,
        kind: u32,
    }
    const CHORD: Chord = Chord {
        signature: u32::from_be_bytes(*b"Jrvs"),
        id: 1,
    };
    const PRESSED: Event = Event {
        class: u32::from_be_bytes(*b"keyb"),
        kind: 5,
    };
    const NOT_HANDLED: i32 = -9874;
    static SENDER: OnceLock<Sender<Request>> = OnceLock::new();

    #[link(name = "Carbon", kind = "framework")]
    unsafe extern "C" {
        fn GetApplicationEventTarget() -> Handle;
        fn InstallEventHandler(
            target: Handle,
            callback: extern "C" fn(Handle, Handle, Handle) -> i32,
            count: u32,
            types: *const Event,
            context: Handle,
            out: *mut Handle,
        ) -> i32;
        fn RegisterEventHotKey(
            key: u32,
            modifiers: u32,
            id: Chord,
            target: Handle,
            options: u32,
            out: *mut Handle,
        ) -> i32;
        fn GetEventParameter(
            event: Handle,
            name: u32,
            kind: u32,
            actual: *mut u32,
            size: u32,
            used: *mut u32,
            out: Handle,
        ) -> i32;
    }

    extern "C" fn pressed(_: Handle, event: Handle, _: Handle) -> i32 {
        let mut id = Chord {
            signature: 0,
            id: 0,
        };
        // SAFETY: Carbon provides a live event. The destination has the C layout of EventHotKeyID.
        let err = unsafe {
            GetEventParameter(
                event,
                u32::from_be_bytes(*b"----"),
                u32::from_be_bytes(*b"hkid"),
                null_mut(),
                size_of::<Chord>() as u32,
                null_mut(),
                (&raw mut id).cast(),
            )
        };
        if err != 0 || id != CHORD {
            return NOT_HANDLED;
        }
        if let Some(tx) = SENDER.get() {
            let _ = tx.try_send(Request::Playback(None));
        }
        0
    }

    pub(super) fn install(tx: Sender<Request>, cx: &gpui::App) {
        if SENDER.set(tx.clone()).is_err() {
            return;
        }
        // SAFETY: on the application thread. The callback and sender live for the
        // application's lifetime. No borrowed GPUI or user state crosses the ABI.
        let installed = unsafe {
            InstallEventHandler(
                GetApplicationEventTarget(),
                pressed,
                1,
                &PRESSED,
                null_mut(),
                null_mut(),
            ) == 0
        };
        cx.spawn(async move |cx| {
            for attempt in 0..=6 {
                if !installed {
                    break;
                }
                let mut handle = null_mut();
                // SAFETY: J (ANSI 0x26), Command and Option. Carbon owns the registration.
                if unsafe {
                    RegisterEventHotKey(
                        0x26,
                        (1 << 8) | (1 << 11),
                        CHORD,
                        GetApplicationEventTarget(),
                        0,
                        &mut handle,
                    )
                } == 0
                {
                    return;
                }
                if attempt < 6 {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(500))
                        .await;
                }
            }
            let _ = tx.try_send(Request::ShortcutBusy);
        })
        .detach();
    }
}
#[cfg(target_os = "macos")]
pub(super) fn install(tx: Sender<Request>, cx: &gpui::App) {
    carbon::install(tx, cx)
}
