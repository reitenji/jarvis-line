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
// TOKEN_USER points into the caller's buffer. Keep it alive for all SID comparisons.
fn current_user(info: &mut [usize; 64]) -> io::Result<windows_sys::Win32::Security::PSID> {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    use windows_sys::Win32::{
        Security::*,
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };
    let mut raw = std::ptr::null_mut();
    let mut read = 0;
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw) == 0 {
            return Err(io::Error::last_os_error());
        }
        let token = OwnedHandle::from_raw_handle(raw);
        if GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            info.as_mut_ptr().cast(),
            std::mem::size_of_val(info) as u32,
            &mut read,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok((*info.as_ptr().cast::<TOKEN_USER>()).User.Sid)
    }
}

// Only an effective single allow entry for this user is a private target.
// Check the open object, including inheritance for files created below it.
pub fn require_private(path: &Path, dir: bool) -> R<()> {
    use windows_sys::Win32::{Security::*, Storage::FileSystem::READ_CONTROL};
    const DENY: &str = "Cannot verify private Windows storage permissions.";
    const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;
    let file = OpenOptions::new()
        .access_mode(READ_CONTROL | 0x80)
        .share_mode(3)
        .custom_flags(DIR | OPEN_REPARSE)
        .open(path)
        .map_err(|_| DENY)?;
    let meta = file.metadata().map_err(|_| DENY)?;
    if meta.is_dir() != dir || meta.file_attributes() & REPARSE != 0 {
        return Err(DENY.into());
    }
    let mut info = [0usize; 64];
    let user = current_user(&mut info).map_err(|_| DENY)?;
    let mut descriptor = [0usize; 512];
    let ptr = descriptor.as_mut_ptr().cast();
    let (mut present, mut defaulted, mut length) = (0, 0, 0);
    let (mut acl, mut owner, mut ace) = (
        std::ptr::null_mut(),
        std::ptr::null_mut(),
        std::ptr::null_mut(),
    );
    // The kernel fills a bounded, aligned descriptor. Validate each pointer and
    // the ACE layout before reading the SID embedded in the single allow entry.
    unsafe {
        if GetKernelObjectSecurity(
            file.as_raw_handle(),
            DACL_SECURITY_INFORMATION | OWNER_SECURITY_INFORMATION,
            ptr,
            std::mem::size_of_val(&descriptor) as u32,
            &mut length,
        ) == 0
            || GetSecurityDescriptorOwner(ptr, &mut owner, &mut defaulted) == 0
            || owner.is_null()
            || EqualSid(owner, user) == 0
            || GetSecurityDescriptorDacl(ptr, &mut present, &mut acl, &mut defaulted) == 0
            || present == 0
            || acl.is_null()
            || IsValidAcl(acl) == 0
            || (*acl).AceCount != 1
            || GetAce(acl, 0, &mut ace) == 0
            || ace.is_null()
        {
            return Err(DENY.into());
        }
        let header = &*ace.cast::<ACE_HEADER>();
        let inherit = OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE;
        let flags = u32::from(header.AceFlags);
        if header.AceType != ACCESS_ALLOWED_ACE_TYPE
            || flags & INHERIT_ONLY_ACE != 0
            || (dir && flags & inherit != inherit)
            || usize::from(header.AceSize)
                != std::mem::offset_of!(ACCESS_ALLOWED_ACE, SidStart) + GetLengthSid(user) as usize
            || EqualSid(
                std::ptr::addr_of_mut!((*ace.cast::<ACCESS_ALLOWED_ACE>()).SidStart).cast(),
                user,
            ) == 0
        {
            return Err(DENY.into());
        }
    }
    Ok(())
}

// Elevated processes can default to group ownership. Supply the user SID at
// creation, without taking ownership of any existing file or directory.
fn create_with_private_acl<T>(
    p: &Path,
    directory: bool,
    create: impl FnOnce(*const u16, &windows_sys::Win32::Security::SECURITY_ATTRIBUTES) -> io::Result<T>,
) -> io::Result<T> {
    use windows_sys::Win32::{Security::*, Storage::FileSystem::FILE_ALL_ACCESS};
    let mut info = [0usize; 64];
    let user = current_user(&mut info)?;
    let mut acl_storage = [0u32; 64];
    let acl = acl_storage.as_mut_ptr().cast::<ACL>();
    let mut descriptor = SECURITY_DESCRIPTOR::default();
    let ptr = std::ptr::from_mut(&mut descriptor).cast();
    let attrs = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: ptr,
        bInheritHandle: 0,
    };
    let wide = p
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect::<Vec<_>>();
    unsafe {
        if InitializeAcl(
            acl,
            std::mem::size_of_val(&acl_storage) as u32,
            ACL_REVISION,
        ) == 0
            || AddAccessAllowedAceEx(
                acl,
                ACL_REVISION,
                if directory {
                    OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE
                } else {
                    0
                },
                FILE_ALL_ACCESS,
                user,
            ) == 0
            || InitializeSecurityDescriptor(ptr, 1) == 0
            || SetSecurityDescriptorOwner(ptr, user, 0) == 0
            || SetSecurityDescriptorDacl(ptr, 1, acl, 0) == 0
            || SetSecurityDescriptorControl(ptr, SE_DACL_PROTECTED, SE_DACL_PROTECTED) == 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    create(wide.as_ptr(), &attrs)
}

pub fn create_private(p: &Path) -> io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::CreateDirectoryW;
    create_with_private_acl(p, true, |path, attrs| {
        if unsafe { CreateDirectoryW(path, attrs) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    })
}

pub fn create_private_file(p: &Path) -> io::Result<File> {
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::{
        Foundation::{GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE},
        Storage::FileSystem::{
            CreateFileW, CREATE_NEW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_DELETE, FILE_SHARE_READ,
            FILE_SHARE_WRITE,
        },
    };
    create_with_private_acl(p, false, |path, attrs| {
        let handle = unsafe {
            CreateFileW(
                path,
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                attrs,
                CREATE_NEW,
                FILE_ATTRIBUTE_NORMAL,
                std::ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        Ok(unsafe { File::from_raw_handle(handle) })
    })
}
pub fn guard(p: &Path, create: bool) -> R<Option<Guard>> {
    guard_below(p, create, None)
}
pub fn guard_below(p: &Path, create: bool, managed: Option<&Path>) -> R<Option<Guard>> {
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
                match if managed.is_some_and(|root| dir.starts_with(root)) {
                    create_private(dir)
                } else {
                    fs::create_dir(dir)
                } {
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
pub(crate) fn regular(f: &File) -> R<()> {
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
    jarvis_line_native::paths::settings_object(b)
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

// Hold hook-directory handles and locks through the last settings write.
// Roll back via the existing checked ReplaceFileW and exclusive delete paths.
#[derive(Default)]
pub(crate) struct Changes {
    locks: Vec<(Guard, File)>,
    files: Vec<Edit>,
}
struct Edit {
    path: PathBuf,
    before: Option<Vec<u8>>,
    after: Vec<u8>,
    id: Option<String>,
}
fn identity(path: &Path) -> R<Option<String>> {
    source(path)?.as_ref().map(file_id).transpose()
}
impl Changes {
    pub fn hook_lock(&mut self, dir: &Path, file: &Path, add: bool) -> R<bool> {
        let Some(parent) = guard(dir, add)? else {
            return Ok(false);
        };
        if !add && source(file)?.is_none() {
            return Ok(false);
        }
        self.locks
            .push((parent, lock(&dir.join(".jarvis-line-hooks.lock"))?));
        Ok(true)
    }
    pub fn write(&mut self, path: &Path, old: Option<&[u8]>, data: &[u8]) -> R<()> {
        let id = identity(path)?;
        if read(path)?.as_deref() != old {
            return Err("Settings changed. Retry.".into());
        }
        if old != Some(data) {
            self.files.push(Edit {
                path: path.to_owned(),
                before: old.map(<[u8]>::to_vec),
                after: data.to_vec(),
                id,
            });
        }
        Ok(())
    }
    pub fn commit(self) -> R<()> {
        self.commit_with(|| Ok(()))
    }
    pub fn commit_with(mut self, verify: impl FnOnce() -> R<()>) -> R<()> {
        let mut applied = 0;
        let result = (|| {
            for edit in &mut self.files {
                edit.apply()?;
                applied += 1;
            }
            verify()
        })();
        if let Err(mut error) = result {
            for edit in self.files[..applied].iter().rev() {
                if let Err(e) = edit.undo() {
                    error = format!("{error}. Could not restore {}: {e}", edit.path.display());
                }
            }
            return Err(error);
        }
        Ok(())
    }
}
impl Edit {
    fn apply(&mut self) -> R<()> {
        if identity(&self.path)? != self.id {
            return Err("Settings file replaced. Retry.".into());
        }
        publish(&self.path, self.before.as_deref(), &self.after)?;
        self.id = identity(&self.path)?;
        Ok(())
    }
    fn undo(&self) -> R<()> {
        if let Some(old) = &self.before {
            if identity(&self.path)? != self.id {
                return Err("Kept a newer file.".into());
            }
            return publish(&self.path, Some(&self.after), old);
        }
        retire_file(&self.path, |f| {
            let mut bytes = vec![];
            f.take(self.after.len() as u64 + 1)
                .read_to_end(&mut bytes)
                .map_err(|e| e.to_string())?;
            if bytes != self.after || Some(file_id(f)?) != self.id {
                return Err("Kept a newer file.".into());
            }
            Ok(())
        })
    }
}
