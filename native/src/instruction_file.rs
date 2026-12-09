use crate::queue_cli::open_at;
use std::ffi::{CStr, CString};
use std::fs::{File, Metadata};
use std::io::{self, ErrorKind, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::{ffi::OsStrExt, fs::MetadataExt};
use std::path::{Component, Path};
use std::time::{SystemTime, UNIX_EPOCH};

fn directory(path: &Path, create: bool) -> io::Result<File> {
    let path = std::path::absolute(path)?;
    #[cfg(target_os = "macos")]
    let path = {
        let mut path = path;
        for alias in ["/var", "/tmp"] {
            if let Ok(rest) = path.strip_prefix(alias) {
                let real = Path::new("/private").join(&alias[1..]);
                if std::fs::read_link(alias).is_ok_and(|p| Path::new("/").join(p) == real) {
                    path = real.join(rest);
                }
                break;
            }
        }
        path
    };
    let mut dir = File::open("/")?;
    for component in path.components() {
        match component {
            Component::RootDir | Component::CurDir => continue,
            Component::Normal(part) => {
                let name = CString::new(part.as_bytes())?;
                let open = || open_at(&dir, &name, libc::O_RDONLY | libc::O_DIRECTORY);
                dir = match open() {
                    Err(e) if create && e.kind() == ErrorKind::NotFound => {
                        if unsafe { libc::mkdirat(dir.as_raw_fd(), name.as_ptr(), 0o700) } < 0 {
                            let err = io::Error::last_os_error();
                            if err.kind() != ErrorKind::AlreadyExists {
                                return Err(err);
                            }
                        }
                        open()?
                    }
                    result => result?,
                };
            }
            _ => {
                return Err(io::Error::other(
                    "instruction path must not use parent traversal",
                ))
            }
        }
    }
    Ok(dir)
}

fn read(dir: &File, name: &CStr) -> io::Result<Option<(String, Metadata)>> {
    let f = match open_at(dir, name, libc::O_RDONLY) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        r => r?,
    };
    let m = f.metadata()?;
    if !m.is_file() || m.uid() != unsafe { libc::geteuid() } {
        return Err(io::Error::other("expected an owned regular file"));
    }
    let mut s = String::new();
    f.take(4 * 1024 * 1024 + 1).read_to_string(&mut s)?;
    if s.len() > 4 * 1024 * 1024 {
        return Err(io::Error::other("instruction file too large"));
    }
    Ok(Some((s, m)))
}

#[path = "instruction_merge.rs"]
mod text;
use text::merge;

pub fn install(path: &Path, snippet: &str, replace: bool) -> io::Result<bool> {
    let dir = directory(
        path.parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new(".")),
        true,
    )?;
    let name = CString::new(
        path.file_name()
            .ok_or_else(|| io::Error::other("expected filename"))?
            .as_bytes(),
    )?;
    let original = read(&dir, &name)?;
    let old = original.as_ref().map_or("", |(s, _)| s);
    let new = merge(old, snippet, replace)?;
    if new == old {
        return Ok(false);
    }
    let temp = CString::new(format!(
        ".jarvis-instructions-{}-{}.tmp",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_nanos()
    ))?;
    let mut f = open_at(&dir, &temp, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL)?;
    let fd = dir.as_raw_fd();
    let result = (|| {
        f.write_all(new.as_bytes())?;
        if let Some((_, m)) = &original {
            if unsafe { libc::fchmod(f.as_raw_fd(), (m.mode() & 0o777) as libc::mode_t) } < 0 {
                return Err(io::Error::last_os_error());
            }
        }
        f.sync_all()?;
        let rc = if let Some((s, m)) = original {
            let current = read(&dir, &name)?;
            if !current.is_some_and(|(text, n)| {
                text == s && n.ino() == m.ino() && n.dev() == m.dev() && n.mode() == m.mode()
            }) {
                return Err(io::Error::other("file changed while updating; retry"));
            }
            unsafe { libc::renameat(fd, temp.as_ptr(), fd, name.as_ptr()) }
        } else {
            unsafe { libc::linkat(fd, temp.as_ptr(), fd, name.as_ptr(), 0) }
        };
        if rc < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(true)
        }
    })();
    unsafe {
        libc::unlinkat(fd, temp.as_ptr(), 0);
    }
    result
}
