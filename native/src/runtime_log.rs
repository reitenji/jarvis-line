//! The watcher is the sole log writer. Trace callers hold the runtime trace lock.
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::Path,
};

pub fn temporary(parent: &Path) -> io::Result<tempfile::NamedTempFile> {
    tempfile::Builder::new()
        .prefix(jarvis_line_native::paths::WRITE_PREFIX)
        .rand_bytes(32)
        .suffix(".tmp")
        .tempfile_in(parent)
}
fn checked(path: &Path, create: bool) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).append(true).create(create);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let f = options.open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let m = f.metadata()?;
        if !m.is_file()
            || m.nlink() != 1
            || m.uid() != unsafe { libc::geteuid() }
            || m.mode() & 0o022 != 0
        {
            return Err(io::Error::other("Unsafe log file"));
        }
    }
    #[cfg(windows)]
    crate::managed_io::regular(&f).map_err(io::Error::other)?;
    Ok(f)
}
pub fn append(path: &Path, line: &str) -> io::Result<()> {
    let mut f = checked(path, true)?;
    let len = f.metadata()?.len();
    if path.ends_with("jarvis_line_trace.jsonl") {
        if len >= 256 * 1024 {
            f.seek(SeekFrom::End(-131072))?;
            let mut tail = Vec::new();
            f.take(131072).read_to_end(&mut tail)?;
            let start = tail
                .iter()
                .position(|b| *b == b'\n')
                .map_or(tail.len(), |i| i + 1);
            let mut next = temporary(
                path.parent()
                    .ok_or_else(|| io::Error::other("Missing log directory"))?,
            )?;
            next.write_all(&tail[start..])?;
            next.write_all(line.as_bytes())?;
            next.persist(path).map_err(|e| e.error)?;
            return Ok(());
        }
    } else if len >= 2 * 1024 * 1024 {
        let previous = path.with_extension("log.1");
        match checked(&previous, false) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => (),
        }
        drop(f);
        fs::rename(path, previous)?;
        f = checked(path, true)?;
    }
    f.write_all(line.as_bytes())
}
