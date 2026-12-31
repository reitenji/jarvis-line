pub mod audio_output;
pub mod chime;
pub mod claude_settings;
pub mod discovery;
pub mod event;
pub mod integrations;
#[cfg(target_os = "linux")]
pub mod linux_paths;
pub mod paths;
pub mod playback_marker;
pub mod queue;
pub mod speech_profiles;
pub mod tail;
mod transcript;
#[cfg(any(unix, windows))]
pub mod voices;

#[no_mangle]
pub extern "C" fn jarvis_line_abi_version() -> u32 {
    1
}

/// Current resident bytes (not peak or virtual size); zero means unavailable.
#[cfg(target_os = "macos")]
#[no_mangle]
pub extern "C" fn jarvis_resident_bytes_v1(pid: i32) -> u64 {
    if pid <= 0 {
        return 0;
    }
    let mut info = std::mem::MaybeUninit::<libc::proc_taskinfo>::uninit();
    let size = std::mem::size_of::<libc::proc_taskinfo>() as i32;
    // proc_pidinfo initializes the entire structure only on a full-size result.
    let n = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTASKINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    if n == size {
        unsafe { info.assume_init().pti_resident_size }
    } else {
        0
    }
}

#[cfg(target_os = "linux")]
#[no_mangle]
pub extern "C" fn jarvis_resident_bytes_v1(pid: i32) -> u64 {
    if pid <= 0 {
        return 0;
    }
    std::fs::read_to_string(format!("/proc/{pid}/status"))
        .ok()
        .and_then(|s| {
            s.lines()
                .find_map(|l| l.strip_prefix("VmRSS:"))
                .and_then(|v| v.trim().strip_suffix(" kB"))?
                .trim()
                .parse::<u64>()
                .ok()
        })
        .and_then(|kb| kb.checked_mul(1024))
        .unwrap_or(0)
}

#[cfg(all(test, any(target_os = "macos", target_os = "linux")))]
#[test]
fn reads_current_resident_bytes() {
    assert_eq!(jarvis_resident_bytes_v1(-1), 0);
    assert!(jarvis_resident_bytes_v1(std::process::id() as i32) > 0);
}
