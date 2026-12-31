//! XDG bases can be outside HOME. Open each directory without following links.
use rustix::fs::{mkdirat, openat, Mode, OFlags};
use std::fs::File;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

pub enum Base {
    Config,
    Data,
    State,
    Cache,
}
impl Base {
    pub fn path(&self, home: &Path) -> PathBuf {
        let (key, default) = match self {
            Self::Config => ("XDG_CONFIG_HOME", ".config"),
            Self::Data => ("XDG_DATA_HOME", ".local/share"),
            Self::State => ("XDG_STATE_HOME", ".local/state"),
            Self::Cache => ("XDG_CACHE_HOME", ".cache"),
        };
        std::env::var_os(key)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home.join(default))
    }
}
pub fn data_dir(home: &Path) -> PathBuf {
    Base::Data.path(home).join("jarvis-line")
}
pub fn config_dir(home: &Path) -> PathBuf {
    Base::Config.path(home).join("jarvis-line")
}

pub fn open_base(home: &Path, kind: Base, create: bool) -> io::Result<Option<File>> {
    let path = kind.path(home);
    let deny = || io::Error::new(io::ErrorKind::PermissionDenied, "Unsafe XDG directory");
    if !path.is_absolute()
        || path.parent().is_none()
        || path.components().any(|p| p == Component::ParentDir)
    {
        return Err(deny());
    }
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let uid = unsafe { libc::geteuid() };
    let mut dir = File::open("/")?;
    let mut parts = path.components().skip(1).peekable();
    while let Some(part) = parts.next() {
        let Component::Normal(n) = part else {
            return Err(deny());
        };
        let fd = match openat(&dir, n, flags, Mode::empty()) {
            Err(rustix::io::Errno::NOENT) if create => {
                match mkdirat(&dir, n, Mode::RWXU) {
                    Ok(_) | Err(rustix::io::Errno::EXIST) => (),
                    Err(e) => return Err(e.into()),
                }
                openat(&dir, n, flags, Mode::empty())?
            }
            Err(rustix::io::Errno::NOENT) => return Ok(None),
            other => other?,
        };
        dir = File::from(fd);
        let m = dir.metadata()?;
        let ancestor = parts.peek().is_some();
        let trusted_parent = ancestor && m.uid() == 0;
        if !(m.uid() == uid || trusted_parent)
            || (m.mode() & 0o022 != 0 && !(trusted_parent && m.mode() & 0o1000 != 0))
        {
            return Err(deny());
        }
    }
    Ok(Some(dir))
}
