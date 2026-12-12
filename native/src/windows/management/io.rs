//! Pin the directory chain against renames while accessing user-owned data.
use serde_json::Value;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::{
    ffi::{OsStrExt, OsStringExt},
    fs::{MetadataExt, OpenOptionsExt},
    io::AsRawHandle,
};
use std::path::{Component, Path, PathBuf, Prefix};
use std::time::{Duration, Instant};

pub type R<T> = Result<T, String>;
const REPARSE: u32 = 0x400;
const OPEN_REPARSE: u32 = 0x00200000;
const DIR: u32 = 0x02000000;
const DIRECTORY_READ: u32 = 0x80 | 0x01; // READ_ATTRIBUTES and LIST_DIRECTORY participate in share checks.
use windows_sys::Win32::Storage::FileSystem::{
    FileDispositionInfo, GetFileInformationByHandle, SetFileInformationByHandle,
    BY_HANDLE_FILE_INFORMATION as Info, FILE_DISPOSITION_INFO,
};
#[link(name = "kernel32")]
extern "system" {
    fn GetSystemDirectoryW(buf: *mut u16, len: u32) -> u32;
}
pub fn known(local: bool) -> R<PathBuf> {
    let p = jarvis_line_native::voices::windows_known_folder(local)?;
    validate(&p)?;
    Ok(p)
}
pub fn system_dir() -> R<PathBuf> {
    let mut b = [0u16; 32768];
    let n = unsafe { GetSystemDirectoryW(b.as_mut_ptr(), b.len() as u32) } as usize;
    if n == 0 || n >= b.len() {
        return Err("Cannot locate Windows system directory".into());
    }
    let p = PathBuf::from(OsString::from_wide(&b[..n]));
    validate(&p)?;
    Ok(p)
}
pub(super) fn validate(p: &Path) -> R<()> {
    if !p.is_absolute()||!p.components().next().is_some_and(|c|matches!(c,Component::Prefix(x) if matches!(x.kind(),Prefix::Disk(_)|Prefix::VerbatimDisk(_)))){return Err("Expected a local, absolute drive path".into())}
    for c in p.components() {
        match c {
            Component::ParentDir | Component::CurDir => {
                return Err("Unsafe relative path component".into())
            }
            Component::Normal(s) => safe_name(s)?,
            _ => (),
        }
    }
    Ok(())
}
fn safe_name(s: &OsStr) -> R<()> {
    let name = s.to_str().ok_or("Invalid Windows path")?;
    let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    if name.is_empty()
        || name.ends_with([' ', '.'])
        || name.contains([':', '/', '\\', '*', '?', '"', '<', '>', '|'])
        || name.chars().any(char::is_control)
        || matches!(
            stem.as_str(),
            "CON" | "NUL" | "PRN" | "AUX" | "CONIN$" | "CONOUT$"
        )
        || ["COM", "LPT"].iter().any(|p| {
            stem.strip_prefix(p)
                .is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit())
        })
    {
        return Err("Unsafe Windows path component".into());
    }
    Ok(())
}
pub struct Guard {
    _handles: Vec<File>,
}
pub fn guard(p: &Path, create: bool) -> R<Option<Guard>> {
    validate(p)?;
    let mut chain = p.ancestors().collect::<Vec<_>>();
    chain.reverse();
    let mut handles = Vec::new();
    for dir in chain {
        let open = || {
            OpenOptions::new()
                .access_mode(DIRECTORY_READ)
                .share_mode(3)
                .custom_flags(DIR | OPEN_REPARSE)
                .open(dir)
        };
        let f = match open() {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                if !create {
                    return Ok(None);
                }
                match fs::create_dir(dir) {
                    Ok(()) => (),
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
                    Err(e) => return Err(e.to_string()),
                };
                open().map_err(|e| e.to_string())?
            }
            Err(e) => return Err(e.to_string()),
        };
        let m = f.metadata().map_err(|e| e.to_string())?;
        if !m.is_dir() || m.file_attributes() & REPARSE != 0 {
            return Err(format!("Refusing redirected directory: {}", dir.display()));
        }
        handles.push(f)
    }
    Ok(Some(Guard { _handles: handles }))
}
fn info(f: &File) -> R<Info> {
    let mut i = Info::default();
    if unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut i) } == 0 {
        return Err(io::Error::last_os_error().to_string());
    }
    Ok(i)
}
pub(super) fn regular(f: &File) -> R<()> {
    let i = info(f)?;
    if !f.metadata().map_err(|e| e.to_string())?.is_file()
        || i.nNumberOfLinks != 1
        || i.dwFileAttributes & REPARSE != 0
    {
        return Err("Refusing a linked or nonregular file".into());
    }
    Ok(())
}
pub fn source(p: &Path) -> R<Option<File>> {
    validate(p)?;
    let Some(_dir) = guard(p.parent().ok_or("Missing parent")?, false)? else {
        return Ok(None);
    };
    let f = match OpenOptions::new()
        .read(true)
        .share_mode(1)
        .custom_flags(OPEN_REPARSE)
        .open(p)
    {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        r => r.map_err(|e| e.to_string())?,
    };
    regular(&f)?;
    Ok(Some(f))
}
pub fn read(p: &Path) -> R<Option<Vec<u8>>> {
    let Some(f) = source(p)? else { return Ok(None) };
    let mut b = vec![];
    f.take(32 * 1024 * 1024 + 1)
        .read_to_end(&mut b)
        .map_err(|e| e.to_string())?;
    if b.len() > 32 * 1024 * 1024 {
        return Err("File exceeds management read limit".into());
    }
    Ok(Some(b))
}
pub fn lock(p: &Path) -> R<File> {
    lock_for(p, Duration::from_secs(5))
}
pub fn lock_for(p: &Path, wait: Duration) -> R<File> {
    let until = Instant::now() + wait;
    loop {
        match OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .custom_flags(OPEN_REPARSE)
            .open(p)
        {
            Ok(f) => {
                regular(&f)?;
                return Ok(f);
            }
            Err(e) if e.raw_os_error() == Some(32) && Instant::now() < until => {
                std::thread::sleep(Duration::from_millis(30))
            }
            Err(e) => return Err(format!("Cannot lock settings: {e}")),
        }
    }
}
pub fn publish(p: &Path, expected: Option<&[u8]>, data: &[u8]) -> R<()> {
    let _dir = guard(p.parent().ok_or("Missing parent")?, true)?;
    let mut t = tempfile::NamedTempFile::new_in(p.parent().unwrap()).map_err(|e| e.to_string())?;
    t.write_all(data)
        .and_then(|_| t.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    if read(p)?.as_deref() != expected {
        return Err("File changed; retry without overwriting it".into());
    }
    let Some(old) = expected else {
        t.persist_noclobber(p).map_err(|e| e.to_string())?;
        return Ok(());
    };
    if old == data {
        return Ok(());
    }
    // ReplaceFileW retains the existing DACL and streams. Keep any concurrently
    // edited original (including on partial OS failure) in the recovery folder.
    use windows_sys::Win32::Storage::FileSystem::ReplaceFileW;
    let dir = tempfile::tempdir_in(p.parent().unwrap())
        .map_err(|e| e.to_string())?
        .keep();
    let backup = dir.join("original");
    let tmp = t.into_temp_path();
    let staged = tmp.keep().map_err(|e| e.to_string())?;
    let wide = |p: &Path| {
        p.as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<_>>()
    };
    let (dst, src, bak) = (wide(p), wide(&staged), wide(&backup));
    let mut delays = [10, 20, 40, 80, 160].into_iter();
    loop {
        if unsafe {
            ReplaceFileW(
                dst.as_ptr(),
                src.as_ptr(),
                bak.as_ptr(),
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        } != 0
        {
            break;
        }
        let e = io::Error::last_os_error();
        // A worker can have the settings open without delete sharing.
        // Only retry an untouched replacement, never a partial swap or new edit.
        if matches!(e.raw_os_error(), Some(5 | 32 | 33)) {
            if let Some(ms) = delays.next() {
                std::thread::sleep(Duration::from_millis(ms));
                if matches!(fs::symlink_metadata(&backup), Err(err) if err.kind() == io::ErrorKind::NotFound)
                    && read(p).ok().flatten().as_deref() == Some(old)
                    && read(&staged).ok().flatten().as_deref() == Some(data)
                {
                    continue;
                }
            }
        }
        let _ = fs::remove_file(&staged);
        let _ = fs::remove_dir(&dir);
        return Err(format!(
            "Replacement failed: {e}; inspect {} for the original",
            dir.display()
        ));
    }
    retire_file(&backup, |f| {
        let mut b = Vec::with_capacity(old.len());
        f.take(old.len() as u64 + 1)
            .read_to_end(&mut b)
            .map_err(|e| e.to_string())?;
        if b != old {
            return Err(format!("Concurrent edit preserved at {}", backup.display()));
        }
        Ok(())
    })?;
    fs::remove_dir(dir).map_err(|e| e.to_string())?;
    Ok(())
}
pub fn bytes(v: &Value) -> Vec<u8> {
    let mut b = serde_json::to_vec_pretty(v).unwrap();
    b.push(b'\n');
    b
}
pub fn obj(b: &[u8]) -> R<Value> {
    // Some Windows editors prepend a UTF-8 BOM. Strip it only for parsing
    // so stale-write checks and migration backups retain the original bytes.
    let b = b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(b);
    let v: Value = serde_json::from_slice(b).map_err(|e| e.to_string())?;
    if !v.is_object() {
        return Err("Expected a JSON object".into());
    }
    Ok(v)
}
pub fn dir_id(p: &Path) -> R<String> {
    let guard = guard(p, false)?.ok_or("Missing managed directory")?;
    file_id(guard._handles.last().unwrap())
}
pub fn file_id(f: &File) -> R<String> {
    let i = info(f)?;
    if i.nFileIndexHigh == 0 && i.nFileIndexLow == 0 {
        return Err("Filesystem does not supply stable file identities".into());
    }
    Ok(format!(
        "{}:{}:{}",
        i.dwVolumeSerialNumber, i.nFileIndexHigh, i.nFileIndexLow
    ))
}

// Verification and deletion use the same exclusive file handle. A replacement
// cannot be removed by racing a successful model hash check.
pub fn retire_file(path: &Path, check: impl FnOnce(&mut File) -> R<()>) -> R<()> {
    let _dir = guard(path.parent().ok_or("Missing parent")?, false)?.ok_or("Missing parent")?;
    let mut f = OpenOptions::new()
        .access_mode(0x80000000 | 0x10000)
        .share_mode(0)
        .custom_flags(OPEN_REPARSE)
        .open(path)
        .map_err(|e| e.to_string())?;
    regular(&f)?;
    check(&mut f)?;
    let disposition = FILE_DISPOSITION_INFO { DeleteFile: 1 };
    if unsafe {
        SetFileInformationByHandle(
            f.as_raw_handle(),
            FileDispositionInfo,
            (&disposition as *const FILE_DISPOSITION_INFO).cast(),
            std::mem::size_of_val(&disposition) as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error().to_string());
    }
    Ok(())
}
