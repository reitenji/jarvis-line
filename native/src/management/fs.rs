use std::ffi::{CStr, CString, OsStr, OsString};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub(super) type R<T> = Result<T, String>;
pub(super) struct Dir(pub File);
fn cv(v: i32) -> io::Result<i32> {
    if v < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(v)
    }
}
fn name(s: &str) -> CString {
    assert!(!s.is_empty() && s != "." && s != ".." && !s.contains('/'));
    CString::new(s).unwrap()
}
fn missing<T>(r: io::Result<T>) -> R<Option<T>> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}
impl Dir {
    pub fn home(path: &Path) -> R<Self> {
        if !path.is_absolute() {
            return Err("HOME must be absolute".into());
        }
        OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(path)
            .map(Self)
            .map_err(|e| e.to_string())
    }
    fn openat(&self, n: &CStr, flags: i32) -> io::Result<File> {
        let fd = cv(unsafe {
            libc::openat(
                self.0.as_raw_fd(),
                n.as_ptr(),
                flags | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK,
                0o600 as libc::c_uint,
            )
        })?;
        Ok(unsafe { File::from_raw_fd(fd) })
    }
    pub fn dir(&self, n: &str, create: bool) -> R<Option<(Self, bool)>> {
        let n = name(n);
        let mut created = false;
        if create {
            match cv(unsafe { libc::mkdirat(self.0.as_raw_fd(), n.as_ptr(), 0o700) }) {
                Ok(_) => created = true,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
                Err(e) => return Err(e.to_string()),
            }
        }
        let Some(dir) = missing(self.openat(&n, libc::O_RDONLY | libc::O_DIRECTORY))? else {
            return Ok(None);
        };
        let meta = dir.metadata().map_err(|e| e.to_string())?;
        if meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o022 != 0 {
            return Err("Unsafe directory owner or permissions".into());
        }
        Ok(Some((Self(dir), created)))
    }
    pub fn walk(&self, parts: &[&str], create: bool) -> R<Option<(Self, bool)>> {
        let mut cur = Self(self.0.try_clone().map_err(|e| e.to_string())?);
        let mut created = false;
        for p in parts {
            let Some(child) = cur.dir(p, create)? else {
                return Ok(None);
            };
            (cur, created) = child;
        }
        Ok(Some((cur, created)))
    }
    pub fn lock(f: &File) -> R<()> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            match cv(unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) }) {
                Ok(_) => return Ok(()),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => (),
                Err(e)
                    if e.kind() == io::ErrorKind::WouldBlock
                        && std::time::Instant::now() < deadline =>
                {
                    std::thread::sleep(std::time::Duration::from_millis(20))
                }
                Err(e) => return Err(format!("Settings or runtime busy: {e}")),
            }
        }
    }
    pub fn lock_file(&self, n: &str) -> R<File> {
        let f = self
            .openat(&name(n), libc::O_RDWR | libc::O_CREAT)
            .map_err(|e| e.to_string())?;
        Self::regular(&f)?;
        Self::lock(&f)?;
        Ok(f)
    }
    fn regular(f: &File) -> R<std::fs::Metadata> {
        let m = f.metadata().map_err(|e| e.to_string())?;
        if !m.is_file() || m.uid() != unsafe { libc::geteuid() } || m.nlink() != 1 {
            return Err("Refusing unowned, linked or non-regular file".into());
        }
        Ok(m)
    }
    pub fn read(&self, n: &str) -> R<Option<(Vec<u8>, std::fs::Metadata)>> {
        let Some(f) = missing(self.openat(&name(n), libc::O_RDONLY))? else {
            return Ok(None);
        };
        let m = Self::regular(&f)?;
        let mut bytes = Vec::new();
        f.take(32 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > 32 * 1024 * 1024 {
            return Err(format!("File too large: {n}"));
        }
        Ok(Some((bytes, m)))
    }
    pub fn link(&self, n: &str) -> R<Option<PathBuf>> {
        let mut buf = vec![0u8; 4096];
        let v = unsafe {
            libc::readlinkat(
                self.0.as_raw_fd(),
                name(n).as_ptr(),
                buf.as_mut_ptr().cast(),
                buf.len(),
            )
        };
        if v < 0 {
            let e = io::Error::last_os_error();
            return match e.raw_os_error() {
                Some(libc::EINVAL | libc::ENOENT) => Ok(None),
                _ => Err(e.to_string()),
            };
        }
        if v as usize == buf.len() {
            return Err("Link too long".into());
        }
        buf.truncate(v as usize);
        Ok(Some(OsString::from_vec(buf).into()))
    }
    pub fn unlink(&self, n: &str, dir: bool) -> io::Result<()> {
        cv(unsafe {
            libc::unlinkat(
                self.0.as_raw_fd(),
                name(n).as_ptr(),
                if dir { libc::AT_REMOVEDIR } else { 0 },
            )
        })
        .map(|_| ())
    }
    fn rename(&self, src: &str, dst: &str) -> R<()> {
        cv(unsafe {
            libc::renameat(
                self.0.as_raw_fd(),
                name(src).as_ptr(),
                self.0.as_raw_fd(),
                name(dst).as_ptr(),
            )
        })
        .map(|_| ())
        .map_err(|e| e.to_string())
    }
    pub fn private(&self, n: &str, bytes: &[u8]) -> io::Result<()> {
        let mut f = self.openat(&name(n), libc::O_CREAT | libc::O_EXCL | libc::O_WRONLY)?;
        let res = f.write_all(bytes).and_then(|_| f.sync_all());
        if res.is_err() {
            let _ = self.unlink(n, false);
        }
        res
    }
    fn temp() -> String {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        format!(
            ".jarvis-line.{}.{}.tmp",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        )
    }
    pub fn replace(&self, n: &str, bytes: &[u8]) -> R<()> {
        let tmp = Self::temp();
        self.private(&tmp, bytes).map_err(|e| e.to_string())?;
        let r = self.rename(&tmp, n);
        if r.is_err() {
            let _ = self.unlink(&tmp, false);
        }
        r
    }
    pub fn redirect(&self, n: &str, target: &OsStr) -> R<()> {
        let tmp = Self::temp();
        let dest = CString::new(target.as_bytes()).map_err(|e| e.to_string())?;
        cv(unsafe { libc::symlinkat(dest.as_ptr(), self.0.as_raw_fd(), name(&tmp).as_ptr()) })
            .map_err(|e| e.to_string())?;
        let r = self.rename(&tmp, n);
        if r.is_err() {
            let _ = self.unlink(&tmp, false);
        }
        r
    }
}
