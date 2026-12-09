use super::*;
use std::ffi::{CStr, CString};
use std::fs::{File, OpenOptions};
use std::io::Read;
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::PathBuf;

pub(super) const HOOKS: &str = ".codex/hooks";
pub(super) const QUEUE: &str = "jarvis_line_audio_queue.json";
pub(super) fn home() -> Result<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| io::Error::other("missing home"))
}
pub(super) fn open_at(dir: &File, name: &CStr, flags: i32) -> Result<File> {
    let fd = unsafe {
        libc::openat(
            dir.as_raw_fd(),
            name.as_ptr(),
            flags | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC | libc::O_NOCTTY,
            0o600 as libc::c_uint,
        )
    };
    if fd < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(unsafe { File::from_raw_fd(fd) })
    }
}
pub(super) fn dir(relative: &str) -> Result<File> {
    directory(relative, false)
}
pub(super) fn directory(relative: &str, create: bool) -> Result<File> {
    let mut dir = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(home()?)?;
    for component in relative.split('/') {
        let name = CString::new(component)?;
        dir = match open_at(&dir, &name, libc::O_DIRECTORY | libc::O_RDONLY) {
            Err(e) if create && e.kind() == io::ErrorKind::NotFound => {
                if unsafe { libc::mkdirat(dir.as_raw_fd(), name.as_ptr(), 0o700) } < 0 {
                    let e = io::Error::last_os_error();
                    if e.kind() != io::ErrorKind::AlreadyExists {
                        return Err(e);
                    }
                }
                open_at(&dir, &name, libc::O_DIRECTORY | libc::O_RDONLY)?
            }
            r => r?,
        };
        let m = dir.metadata()?;
        if m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o022 != 0 {
            return Err(io::Error::other("unsafe directory"));
        }
    }
    Ok(dir)
}
fn regular(dir: &File, name: &str, flags: i32) -> Result<File> {
    let file = open_at(dir, &CString::new(name)?, flags)?;
    let m = file.metadata()?;
    if !m.is_file() || m.uid() != unsafe { libc::geteuid() } || m.nlink() > 1 {
        return Err(io::Error::other("unsafe file"));
    }
    Ok(file)
}
pub(super) fn read(directory: &str, name: &str) -> Result<Option<File>> {
    match dir(directory).and_then(|d| regular(&d, name, libc::O_RDONLY)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        r => r.map(Some),
    }
}
pub(super) fn object(directory: &str, name: &str) -> Result<Option<Value>> {
    let Some(file) = read(directory, name)? else {
        return Ok(None);
    };
    const MAX: u64 = 16 * 1024 * 1024;
    if file.metadata()?.len() > MAX {
        return Err(io::Error::other("oversized data"));
    }
    let mut data = Vec::new();
    file.take(MAX + 1).read_to_end(&mut data)?;
    if data.len() as u64 > MAX {
        return Err(io::Error::other("oversized data"));
    }
    Ok(Some(serde_json::from_slice(&data).unwrap_or(Value::Null)))
}
#[cfg(target_os = "linux")]
pub(super) fn config() -> Result<Value> {
    crate::management::load_config().map_err(io::Error::other)
}
#[cfg(not(target_os = "linux"))]
pub(super) fn config() -> Result<Value> {
    if cfg!(target_os = "macos") {
        if let Some(v) = object("Library/Application Support/Jarvis Line", "config.json")? {
            return Ok(v);
        }
    }
    for name in ["jarvis_line_config.json", "kokoro_tts_config.json"] {
        if let Some(v) = object(HOOKS, name)? {
            return Ok(v);
        }
    }
    Ok(json!({}))
}
pub(super) fn clear_trace() -> Result<()> {
    let d = match dir(HOOKS) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        r => r?,
    };
    let lock = regular(&d, ".jarvis_line_trace.lock", libc::O_RDWR | libc::O_CREAT)?;
    if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } < 0 {
        return Err(io::Error::last_os_error());
    }
    let name = c"jarvis_line_trace.jsonl";
    match regular(&d, "jarvis_line_trace.jsonl", libc::O_RDONLY) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        r => drop(r?),
    }
    if unsafe { libc::unlinkat(d.as_raw_fd(), name.as_ptr(), 0) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
pub(super) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

pub(super) fn write_report(path: &Path, text: &str) -> Result<()> {
    use std::os::unix::ffi::OsStrExt;
    use std::path::Component;
    let parent = path
        .parent()
        .ok_or_else(|| invalid("missing output path"))?;
    let mut d = File::open(if path.is_absolute() { "/" } else { "." })?;
    for c in parent.components() {
        let name = match c {
            Component::RootDir | Component::CurDir => continue,
            Component::Normal(s) => CString::new(s.as_bytes())?,
            _ => return Err(invalid("parent traversal not supported")),
        };
        d = match open_at(&d, &name, libc::O_DIRECTORY) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                if unsafe { libc::mkdirat(d.as_raw_fd(), name.as_ptr(), 0o700) } < 0 {
                    return Err(io::Error::last_os_error());
                }
                open_at(&d, &name, libc::O_DIRECTORY)?
            }
            r => r?,
        }
    }
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| invalid("invalid filename"))?;
    replace(&d, name, text.as_bytes())
}
pub(super) fn replace(d: &File, name: &str, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    match regular(d, name, libc::O_RDONLY) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        r => drop(r?),
    }
    let name = CString::new(name)?;
    let tmp = CString::new(format!(
        ".jarvis-report.{}.{}.tmp",
        std::process::id(),
        now_ms()
    ))?;
    let mut f = open_at(d, &tmp, libc::O_CREAT | libc::O_EXCL | libc::O_WRONLY)?;
    let result = (|| {
        f.write_all(bytes)?;
        f.sync_all()?;
        if unsafe { libc::renameat(d.as_raw_fd(), tmp.as_ptr(), d.as_raw_fd(), name.as_ptr()) } < 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    })();
    if result.is_err() {
        unsafe {
            libc::unlinkat(d.as_raw_fd(), tmp.as_ptr(), 0);
        }
    }
    result
}
pub(super) fn prune(keep: impl Fn(&Value) -> bool) -> Result<usize> {
    let d = match dir(HOOKS) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(0),
        r => r?,
    };
    let lock = regular(&d, ".jarvis_line.lock", libc::O_CREAT | libc::O_RDWR)?;
    if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } < 0 {
        return Err(io::Error::last_os_error());
    }
    let f = match regular(&d, QUEUE, libc::O_RDONLY) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(0),
        r => r?,
    };
    let mut b = Vec::new();
    f.take(16 * 1024 * 1024 + 1).read_to_end(&mut b)?;
    if b.len() > 16 * 1024 * 1024 {
        return Err(io::Error::other("oversized queue"));
    }
    let mut q: Value = serde_json::from_slice(&b)?;
    let Some(jobs) = q["jobs"].as_array_mut() else {
        return Ok(0);
    };
    let before = jobs.len();
    jobs.retain(keep);
    let removed = before - jobs.len();
    if removed > 0 {
        q["updated_ts_ms"] = json!(now_ms());
        replace(&d, QUEUE, &serde_json::to_vec(&q)?)?;
    }
    Ok(removed)
}
