use std::ffi::{CStr, CString, OsString};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub(super) type R<T> = Result<T, String>;
pub(crate) struct Dir(pub File, pub PathBuf);
const READ_LIMIT: u64 = 32 * 1024 * 1024;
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
            .map(|file| Self(file, path.to_owned()))
            .map_err(|e| e.to_string())
    }
    pub fn duplicate(&self) -> R<Self> {
        Ok(Self(
            self.0.try_clone().map_err(|e| e.to_string())?,
            self.1.clone(),
        ))
    }
    pub fn check_path(&self) -> R<()> {
        let open = self.0.metadata().map_err(|e| e.to_string())?;
        let at_path = std::fs::symlink_metadata(&self.1).map_err(|e| e.to_string())?;
        if !at_path.is_dir()
            || open.uid() != unsafe { libc::geteuid() }
            || open.mode() & 0o022 != 0
            || (open.dev(), open.ino()) != (at_path.dev(), at_path.ino())
        {
            return Err("Directory changed during save. Retry.".into());
        }
        Ok(())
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
        let path = self.1.join(n);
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
        Ok(Some((Self(dir, path), created)))
    }
    pub fn walk(&self, parts: &[&str], create: bool) -> R<Option<(Self, bool)>> {
        let mut cur = self.duplicate()?;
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
    pub fn lock_handle(&self, n: &str, create: bool) -> R<File> {
        let f = self
            .openat(
                &name(n),
                libc::O_RDWR | if create { libc::O_CREAT } else { 0 },
            )
            .map_err(|e| e.to_string())?;
        Self::regular(&f)?;
        Ok(f)
    }
    pub fn lock_file(&self, n: &str) -> R<File> {
        let f = self.lock_handle(n, true)?;
        Self::lock(&f)?;
        Ok(f)
    }
    pub fn lock_now(&self, n: &str) -> R<File> {
        let f = self.lock_handle(n, true)?;
        f.try_lock()
            .map_err(|_| "Storage busy. Stop listening and retry.")?;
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
        self.read_limited(n, READ_LIMIT)
    }
    pub fn read_limited(&self, n: &str, limit: u64) -> R<Option<(Vec<u8>, std::fs::Metadata)>> {
        let Some(f) = missing(self.openat(&name(n), libc::O_RDONLY))? else {
            return Ok(None);
        };
        Self::read_opened(&f, n, limit).map(Some)
    }
    pub(super) fn read_runtime(&self, n: &str) -> R<Option<Vec<u8>>> {
        let Some(f) = missing(self.openat(&name(n), libc::O_RDONLY))? else {
            return Ok(None);
        };
        self.read_runtime_opened(&f, n).map(Some)
    }
    fn read_runtime_opened(&self, f: &File, n: &str) -> R<Vec<u8>> {
        Self::read_opened(f, n, READ_LIMIT)
            .or_else(|err| {
                // An atomic publish can retire the open inode before either metadata check.
                if !f.metadata().is_ok_and(|m| {
                    m.is_file() && m.uid() == unsafe { libc::geteuid() } && m.nlink() == 0
                }) {
                    return Err(err);
                }
                self.read(n)?.ok_or(err)
            })
            .map(|(bytes, _)| bytes)
    }
    fn read_opened(f: &File, n: &str, limit: u64) -> R<(Vec<u8>, std::fs::Metadata)> {
        let m = Self::regular(f)?;
        if m.len() > limit {
            return Err(format!("File too large: {n}"));
        }
        let mut bytes = Vec::new();
        f.take(limit + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() as u64 > limit {
            return Err(format!("File too large: {n}"));
        }
        let after = Self::regular(f)?;
        if m.len() != bytes.len() as u64
            || m.len() != after.len()
            || (m.ctime(), m.ctime_nsec()) != (after.ctime(), after.ctime_nsec())
        {
            return Err(format!("{n} changed while reading. Retry."));
        }
        Ok((bytes, m))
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
    pub fn temp() -> String {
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
}

#[cfg(test)]
mod tests {
    use super::super::health::STATE;
    use super::*;

    #[test]
    fn runtime_reopens_a_retired_inode_but_strict_reads_refuse_it() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = Dir::home(tmp.path()).unwrap();
        dir.private(STATE, b"old").unwrap();
        let old = dir.openat(&name(STATE), libc::O_RDONLY).unwrap();
        dir.replace(STATE, b"current").unwrap();
        assert_eq!(old.metadata().unwrap().nlink(), 0);
        assert!(Dir::read_opened(&old, STATE, READ_LIMIT).is_err());
        assert_eq!(dir.read_runtime_opened(&old, STATE).unwrap(), b"current");
    }

    #[test]
    fn runtime_refuses_missing_or_linked_replacements() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = Dir::home(tmp.path()).unwrap();
        assert!(dir.read_runtime(STATE).unwrap().is_none());
        dir.private(STATE, b"old").unwrap();
        let old = dir.openat(&name(STATE), libc::O_RDONLY).unwrap();
        dir.unlink(STATE, false).unwrap();
        assert!(dir.read_runtime_opened(&old, STATE).is_err());
        dir.private("other", b"other").unwrap();
        let path = tmp.path().join(STATE);
        std::os::unix::fs::symlink("other", &path).unwrap();
        assert!(dir.read_runtime_opened(&old, STATE).is_err());
        dir.unlink(STATE, false).unwrap();
        std::fs::hard_link(tmp.path().join("other"), &path).unwrap();
        assert!(dir.read_runtime_opened(&old, STATE).is_err());
        assert!(dir.read_runtime(STATE).is_err());
    }
}
