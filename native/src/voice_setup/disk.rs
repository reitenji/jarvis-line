//! All managed mutations are relative to opened, non-redirected directories.
use rustix::fs::{self, AtFlags, FileType, Mode, OFlags};
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

pub const MARK: &str = ".jarvis-line-owned";
pub fn data_path(h: &Path) -> PathBuf {
    #[cfg(target_os = "linux")]
    return jarvis_line_native::linux_paths::data_dir(h);
    #[cfg(not(target_os = "linux"))]
    h.join("Library/Application Support/Jarvis Line")
}
pub fn bad(s: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s.into())
}
pub fn home() -> io::Result<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| bad("Missing absolute HOME"))
}
pub fn opt<T>(r: io::Result<T>) -> io::Result<Option<T>> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}
fn dir_flags() -> OFlags {
    OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC
}
pub fn child(d: &File, n: &OsStr) -> io::Result<File> {
    let f = File::from(fs::openat(d, n, dir_flags(), Mode::empty())?);
    let m = f.metadata()?;
    if m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o022 != 0 {
        return Err(bad("Unsafe voice directory ownership or permissions"));
    }
    Ok(f)
}
pub fn make(d: &File, n: &str) -> io::Result<File> {
    fs::mkdirat(d, n, Mode::RWXU)?;
    child(d, n.as_ref())
}
pub fn ensure(d: &File, n: &str, create: bool) -> io::Result<(File, bool)> {
    match opt(child(d, n.as_ref()))? {
        Some(f) => Ok((f, false)),
        None if create => match make(d, n) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                Ok((child(d, n.as_ref())?, false))
            }
            other => other.map(|f| (f, true)),
        },
        None => Err(io::ErrorKind::NotFound.into()),
    }
}
pub fn root() -> io::Result<File> {
    Ok(fs::open(home()?, dir_flags(), Mode::empty())?.into())
}
pub struct VoiceLock<'a>(&'a File);
pub fn exclusive(d: &File) -> io::Result<VoiceLock<'_>> {
    fs::flock(d, fs::FlockOperation::NonBlockingLockExclusive)?;
    Ok(VoiceLock(d))
}
impl Drop for VoiceLock<'_> {
    fn drop(&mut self) {
        // A fork/dup can outlive our descriptor. End the transaction now even
        // if another reference to the same open file description remains.
        while fs::flock(self.0, fs::FlockOperation::Unlock) == Err(rustix::io::Errno::INTR) {}
    }
}
#[cfg(target_os = "linux")]
pub fn support(create: bool) -> io::Result<File> {
    use jarvis_line_native::linux_paths::{open_base, Base};
    let d = open_base(&home()?, Base::Data, create)?.ok_or(io::ErrorKind::NotFound)?;
    Ok(ensure(&d, "jarvis-line", create)?.0)
}
#[cfg(not(target_os = "linux"))]
pub fn support(create: bool) -> io::Result<File> {
    let mut d = root()?;
    for n in ["Library", "Application Support", "Jarvis Line"] {
        d = ensure(&d, n, create)?.0;
    }
    Ok(d)
}
pub fn regular(d: &File, n: &OsStr) -> io::Result<File> {
    let f = File::from(fs::openat(
        d,
        n,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC | OFlags::NOCTTY,
        Mode::empty(),
    )?);
    let m = f.metadata()?;
    if !m.is_file() || m.nlink() != 1 || m.uid() != unsafe { libc::geteuid() } {
        return Err(bad("Refusing linked, unowned or non-regular voice file"));
    }
    Ok(f)
}
pub fn source(p: &Path) -> io::Result<File> {
    Ok(model_file(p, None)?.0)
}
pub fn model_file(p: &Path, managed: Option<(u64, u64)>) -> io::Result<(File, bool)> {
    let h = home()?;
    #[cfg(target_os = "linux")]
    let (base, mut d) = {
        let data = data_path(&h);
        if p.starts_with(data.join("Voices")) {
            (data, support(false)?)
        } else {
            (h, root()?)
        }
    };
    #[cfg(not(target_os = "linux"))]
    let (base, mut d) = (h, root()?);
    let rel = p
        .strip_prefix(&base)
        .map_err(|_| bad("Model must be under HOME or managed Voices"))?;
    let mut in_managed = false;
    let mut parts = rel.components().peekable();
    while let Some(part) = parts.next() {
        let Component::Normal(n) = part else {
            return Err(bad("Unsafe model path"));
        };
        if parts.peek().is_none() {
            return Ok((regular(&d, n)?, in_managed));
        }
        d = child(&d, n)?;
        if managed.is_some() && !in_managed {
            let m = d.metadata()?;
            in_managed = managed == Some((m.dev(), m.ino()));
        }
    }
    Err(bad("Missing model path"))
}
pub fn new_file(d: &File, n: &str) -> io::Result<File> {
    Ok(fs::openat(
        d,
        n,
        OFlags::RDWR | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::RUSR | Mode::WUSR,
    )?
    .into())
}
fn identity(d: &File, label: &str) -> io::Result<String> {
    let m = d.metadata()?;
    Ok(format!("jarvis-line:1:{label}:{}:{}\n", m.dev(), m.ino()))
}
pub fn mark(d: &File, label: &str) -> io::Result<()> {
    let mut f = new_file(d, MARK)?;
    f.write_all(identity(d, label)?.as_bytes())?;
    f.sync_all()
}
pub fn marked(d: &File, label: &str) -> io::Result<()> {
    let mut s = String::new();
    regular(d, MARK.as_ref())?
        .take(256)
        .read_to_string(&mut s)?;
    if s != identity(d, label)? {
        return Err(bad("Voice ownership marker does not match this directory"));
    }
    Ok(())
}
pub fn names(d: &File) -> io::Result<Vec<OsString>> {
    let mut names = Vec::new();
    for e in fs::Dir::read_from(d)? {
        let e = e?;
        let n = e.file_name().to_bytes();
        if n != b"." && n != b".." {
            names.push(OsStr::from_bytes(n).to_owned());
        }
    }
    Ok(names)
}
pub fn same(d: &File, n: &OsStr, f: &File) -> io::Result<()> {
    let st = fs::statat(d, n, AtFlags::SYMLINK_NOFOLLOW)?;
    let m = f.metadata()?;
    if st.st_ino as u64 != m.ino() || st.st_dev as u64 != m.dev() {
        return Err(bad("Voice directory changed; retry"));
    }
    Ok(())
}
// Tree is either private staging or a preflighted, marked voice retired under lock.
pub fn discard(parent: &File, name: &OsStr, d: &File, dev: u64) -> io::Result<()> {
    same(parent, name, d)?;
    if d.metadata()?.dev() != dev {
        return Err(bad("Refusing to cross a mounted voice directory"));
    }
    for n in names(d)? {
        let st = fs::statat(d, &n, AtFlags::SYMLINK_NOFOLLOW)?;
        if FileType::from_raw_mode(st.st_mode) == FileType::Directory {
            let sub = child(d, &n)?;
            discard(d, &n, &sub, dev)?;
        } else {
            fs::unlinkat(d, &n, AtFlags::empty())?;
        }
    }
    same(parent, name, d)?;
    fs::unlinkat(parent, name, AtFlags::REMOVEDIR)?;
    Ok(())
}
pub fn temp_name() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    format!(
        ".voice-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    )
}

pub fn publish(parent: &File, src: &str, dst: &str, swap: bool) -> io::Result<()> {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        let flags = if swap {
            fs::RenameFlags::EXCHANGE
        } else {
            fs::RenameFlags::NOREPLACE
        };
        fs::renameat_with(parent, src, parent, dst, flags)?;
        Ok(())
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = (parent, src, dst, swap);
        Err(io::ErrorKind::Unsupported.into())
    }
}
