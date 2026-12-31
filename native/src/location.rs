//! Resolve live storage once per operation. Never guess between two active stores.
//! An explicit transition is the only way to redirect an existing runtime.
use jarvis_line_native::paths::{settings_object, Layout};
use serde_json::Value;
use std::{
    fs::File,
    io,
    path::{Path, PathBuf},
};

#[cfg(unix)]
use crate::management::fs::Dir;
#[cfg(windows)]
use crate::windows::io as win;

pub mod managed;
pub mod scratch;
pub type R<T> = Result<T, String>;
pub const SWITCH: &str = ".storage-layout.json";
pub const STATE: &str = ".jarvis_line_state.json";
pub const QUEUE: &str = "jarvis_line_audio_queue.json";
pub const WITNESS: &str = ".storage-runtime.json";
pub const INCOMPLETE: &str =
    "Storage transition incomplete or changed. Keep listening stopped and verify the backup.";
#[derive(Clone, Copy, PartialEq)]
pub enum Area {
    Config,
    Legacy,
    Runtime,
    Logs,
    Cache,
    Backups,
    Voices,
    #[cfg(unix)]
    OldAudio,
}

pub struct Folder {
    #[cfg(unix)]
    pub dir: Dir,
    #[cfg(windows)]
    _guard: win::Guard,
    pub path: PathBuf,
}
impl Folder {
    // Children used for managed storage have a single generated component.
    pub fn child(&self, name: &str, create: bool) -> R<(Self, bool)> {
        if name.is_empty()
            || name.len() > 128
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
            || matches!(name, "." | "..")
        {
            return Err("Invalid data directory name".into());
        }
        let path = self.path.join(name);
        #[cfg(unix)]
        {
            let (dir, created) = self
                .dir
                .dir(name, create)?
                .ok_or("Missing managed directory")?;
            dir.check_path()?;
            Ok((Self { path, dir }, created))
        }
        #[cfg(windows)]
        {
            let created = if create {
                match win::create_private(&path) {
                    Ok(()) => true,
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => false,
                    Err(e) => return Err(e.to_string()),
                }
            } else {
                false
            };
            let g = win::guard(&path, false)?.ok_or("Missing managed directory")?;
            Ok((Self { path, _guard: g }, created))
        }
    }
    pub fn sync(&self) -> R<()> {
        #[cfg(unix)]
        self.dir.0.sync_all().map_err(|e| e.to_string())?;
        Ok(())
    }
    pub fn rename_child(&self, from: &str, to: &str) -> R<()> {
        #[cfg(unix)]
        crate::voice_setup::disk::publish(&self.dir.0, from, to, false)
            .map_err(|e| e.to_string())?;
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStrExt;
            use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
            let wide = |name: &str| {
                self.path
                    .join(name)
                    .as_os_str()
                    .encode_wide()
                    .chain(Some(0))
                    .collect::<Vec<_>>()
            };
            // MOVEFILE_WRITE_THROUGH, without REPLACE_EXISTING.
            if unsafe { MoveFileExW(wide(from).as_ptr(), wide(to).as_ptr(), 8) } == 0 {
                return Err(io::Error::last_os_error().to_string());
            }
        }
        Ok(())
    }
    pub fn read(&self, name: &str) -> R<Option<Vec<u8>>> {
        #[cfg(unix)]
        return self.dir.read(name).map(|r| r.map(|(b, _)| b));
        #[cfg(windows)]
        return win::read(&self.path.join(name));
    }
    pub fn id(&self) -> R<String> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            self.dir.check_path()?;
            let m = self.dir.0.metadata().map_err(|e| e.to_string())?;
            Ok(format!("{}:{}", m.dev(), m.ino()))
        }
        #[cfg(windows)]
        win::dir_id(&self.path)
    }
    fn control(&self, name: &str) -> R<bool> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let m = self
                .path
                .join(name)
                .symlink_metadata()
                .map_err(|_| INCOMPLETE)?;
            Ok(m.is_file()
                && m.uid() == unsafe { libc::geteuid() }
                && m.nlink() == 1
                && m.mode() & 0o022 == 0)
        }
        #[cfg(windows)]
        return Ok(win::source(&self.path.join(name))?.is_some());
    }
    pub fn exists(&self, name: &str) -> R<bool> {
        match self.path.join(name).symlink_metadata() {
            Ok(_) => Ok(true),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e.to_string()),
        }
    }
    pub fn old_stamp(&self, name: &str) -> R<Option<String>> {
        #[cfg(unix)]
        return crate::management::transaction::entry(&self.dir, name);
        #[cfg(windows)]
        return self.stamp(name);
    }
    pub fn stamp(&self, name: &str) -> R<Option<String>> {
        #[cfg(unix)]
        return crate::management::storage::file_id(&self.dir, name);
        #[cfg(windows)]
        {
            use sha2::{Digest, Sha256};
            let path = self.path.join(name);
            let Some(f) = win::source(&path)? else {
                return Ok(None);
            };
            let raw = win::read(&path)?.ok_or(INCOMPLETE)?;
            Ok(Some(format!(
                "{}:{}",
                win::file_id(&f)?,
                hex::encode(Sha256::digest(raw))
            )))
        }
    }
    // The retired store is immutable. Check file identity and modification time
    // without hashing a whole retired transcript on every watcher poll.
    pub fn generation(&self) -> R<Value> {
        let mut out = vec![];
        for n in [STATE, QUEUE] {
            if !self.exists(n)? {
                out.push(Value::Null);
                continue;
            }
            if !self.control(n)? {
                return Err(INCOMPLETE.into());
            }
            let m = self
                .path
                .join(n)
                .symlink_metadata()
                .map_err(|_| INCOMPLETE)?;
            #[cfg(unix)]
            let id = {
                use std::os::unix::fs::MetadataExt;
                format!("{}:{}", m.dev(), m.ino())
            };
            #[cfg(windows)]
            let id = win::file_id(&win::source(&self.path.join(n))?.ok_or(INCOMPLETE)?)?;
            let time = m
                .modified()
                .map_err(|_| INCOMPLETE)?
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|_| INCOMPLETE)?
                .as_nanos();
            out.push(serde_json::json!([id, m.len(), time.to_string()]));
        }
        Ok(Value::Array(out))
    }
    pub fn json(&self, name: &str) -> R<Option<Value>> {
        self.read(name)?.as_deref().map(settings_object).transpose()
    }
    pub fn lock(&self, name: &str) -> R<File> {
        #[cfg(unix)]
        let f = self.dir.lock_now(name)?;
        #[cfg(windows)]
        let f = win::lock_for(&self.path.join(name), std::time::Duration::ZERO)?;
        Ok(f)
    }
}

pub struct Dirs {
    pub home: PathBuf,
    pub layout: Layout,
}
impl Dirs {
    pub fn current() -> R<Self> {
        #[cfg(unix)]
        let home = crate::management::storage::home()?;
        #[cfg(windows)]
        let home = crate::windows::profile_home()?;
        Ok(Self {
            home,
            layout: Layout::current()?,
        })
    }
    #[cfg(unix)]
    pub fn at(home: &Path) -> Self {
        Self {
            home: home.to_owned(),
            layout: Layout::for_home(home),
        }
    }
    #[cfg(windows)]
    pub fn store(&self) -> R<crate::windows::store::Paths> {
        Ok(crate::windows::store::Paths {
            home: self.home.clone(),
            local: self.layout.config.parent().ok_or(INCOMPLETE)?.to_path_buf(),
        })
    }
    pub fn settings(&self) -> R<(Value, Option<PathBuf>)> {
        #[cfg(unix)]
        return crate::management::storage::read(&self.home, false);
        #[cfg(windows)]
        return self.store()?.raw();
    }
    pub fn path(&self, area: Area) -> PathBuf {
        match area {
            Area::Config => self.layout.config.clone(),
            Area::Legacy => self.home.join(".codex/hooks"),
            #[cfg(unix)]
            Area::OldAudio => self.home.join(".jarvis-line/tts/generated"),
            Area::Runtime => self.layout.runtime.clone(),
            Area::Logs => self.layout.logs.clone(),
            Area::Cache => self.layout.cache.clone(),
            Area::Backups => self.layout.backups(),
            Area::Voices => self.layout.voices(),
        }
    }
    pub fn open(&self, area: Area, create: bool) -> R<Option<Folder>> {
        let path = self.path(area);
        #[cfg(unix)]
        {
            let home = &self.home;
            #[cfg(target_os = "linux")]
            let parent = {
                use jarvis_line_native::linux_paths::{open_base, Base};
                let base = match area {
                    Area::Legacy | Area::OldAudio => None,
                    Area::Runtime | Area::Logs => Some(Base::State),
                    Area::Cache => Some(Base::Cache),
                    Area::Config => Some(Base::Config),
                    Area::Backups | Area::Voices => Some(Base::Data),
                };
                if let Some(base) = base {
                    let parent = base.path(home);
                    let Some(fd) = open_base(home, base, create).map_err(|e| e.to_string())? else {
                        return Ok(None);
                    };
                    Dir(fd, parent)
                } else {
                    Dir::home(home)?
                }
            };
            #[cfg(not(target_os = "linux"))]
            let parent = Dir::home(home)?;
            let rel = path.strip_prefix(&parent.1).map_err(|_| INCOMPLETE)?;
            let parts = rel
                .iter()
                .map(|s| s.to_str().ok_or(INCOMPLETE))
                .collect::<Result<Vec<_>, _>>()?;
            let Some((dir, _)) = parent.walk(&parts, create)? else {
                return Ok(None);
            };
            dir.check_path()?;
            Ok(Some(Folder { dir, path }))
        }
        #[cfg(windows)]
        Ok(win::guard_below(&path, create, Some(&self.layout.data))?
            .map(|g| Folder { path, _guard: g }))
    }
    pub fn ensure(&self, area: Area) -> R<Folder> {
        self.open(area, true)?.ok_or(INCOMPLETE.into())
    }
    pub fn switch(&self) -> R<Option<Value>> {
        let valid_digest = |v: &Value| {
            v.as_str().is_some_and(|s| {
                s.len() == 64
                    && s.bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            })
        };
        let backup_matches = |v: &Value| {
            v["backup"]
                .as_str()
                .and_then(|n| n.strip_prefix("settings-"))
                .and_then(|s| s.strip_suffix(".bak"))
                .and_then(|s| s.split_once('-'))
                .is_some_and(|(time, id)| {
                    time.parse::<u64>().is_ok()
                        && v["proof"].as_str().and_then(|p| p.get(..16)) == Some(id)
                })
        };
        let config = self.open(Area::Config, false)?;
        let marker = config
            .as_ref()
            .map(|d| d.json(SWITCH))
            .transpose()?
            .flatten();
        let runtime = self.open(Area::Runtime, false)?;
        let witness = runtime
            .as_ref()
            .map(|d| d.json(WITNESS))
            .transpose()?
            .flatten();
        match (&marker, &witness) {
            (None, None) => {
                if let Some(active) = runtime.as_ref() {
                    if active.exists(STATE)? || active.exists(QUEUE)? {
                        if let Some(old) = self.open(Area::Legacy, false)? {
                            if old.exists(STATE)?
                                || old.exists(QUEUE)?
                                || old.exists(".jarvis_line.lock")?
                            {
                                return Err(INCOMPLETE.into());
                            }
                        }
                    }
                }
            }
            (Some(v), Some(w))
                if v == w
                    && v["version"] == 1
                    && matches!(v["mode"].as_str(), Some("native" | "legacy"))
                    && v["runtime"] == runtime.as_ref().unwrap().id()?
                    && v["settings"] == config.as_ref().unwrap().id()?
                    && valid_digest(&v["proof"])
                    && valid_digest(&v["sha256"])
                    && backup_matches(v)
                    && (v.get("previous") == Some(&Value::Null)
                        || valid_digest(&v["previous"]))
                    && v["phase"] == "complete"
                    && config.as_ref().unwrap().control("config.json")?
                    && runtime.as_ref().unwrap().control(STATE)?
                    && runtime.as_ref().unwrap().control(QUEUE)? =>
            {
                let old = self.open(Area::Legacy, false)?.ok_or(INCOMPLETE)?;
                if v["legacy"] != old.id()? {
                    return Err(INCOMPLETE.into());
                }
                let idle = if v["mode"] == "native" {
                    &old
                } else {
                    if !old.control(STATE)? || !old.control(QUEUE)? {
                        return Err(INCOMPLETE.into());
                    }
                    runtime.as_ref().unwrap()
                };
                if v["idle"] != idle.generation()? {
                    return Err(INCOMPLETE.into());
                }
            }
            _ => return Err(INCOMPLETE.into()),
        }
        Ok(marker)
    }
    #[cfg(unix)]
    pub fn managed_models(&self) -> R<bool> {
        Ok(cfg!(target_os = "linux") || self.switch()?.is_some() || self.native()?)
    }
    pub fn native(&self) -> R<bool> {
        if let Some(record) = self.switch()? {
            return Ok(record["mode"] == "native");
        }
        let Some(legacy) = self.open(Area::Legacy, false)? else {
            return Ok(true);
        };
        for n in [
            STATE,
            QUEUE,
            ".jarvis_line.lock",
            ".jarvis_line_audio.lock",
            "jarvis_line_config.json",
            "kokoro_tts_config.json",
            "jarvis_line_profiles.json",
            "jarvis_line_latest_messages.json",
            "jarvis_line_trace.jsonl",
            "jarvis_line_watcher.log",
            "jarvis_line_audio_worker.log",
            ".jarvis_line_cleanup_state.json",
        ] {
            if legacy.exists(n)? {
                if let Some(d) = self.open(Area::Runtime, false)? {
                    if d.exists(STATE)? || d.exists(QUEUE)? {
                        return Err(INCOMPLETE.into());
                    }
                }
                return Ok(false);
            }
        }
        Ok(true)
    }
    pub fn active(&self, area: Area) -> R<Area> {
        Ok(
            if matches!(area, Area::Runtime | Area::Logs) && !self.native()? {
                Area::Legacy
            } else {
                area
            },
        )
    }
    #[cfg(unix)]
    pub fn folder(&self, area: Area, create: bool) -> R<Option<Folder>> {
        self.open(self.active(area)?, create)
    }
}

pub fn runtime() -> io::Result<PathBuf> {
    let dirs = Dirs::current().map_err(io::Error::other)?;
    let d = dirs
        .ensure(dirs.active(Area::Runtime).map_err(io::Error::other)?)
        .map_err(io::Error::other)?;
    Ok(d.path)
}
pub fn logs(runtime: &Path) -> io::Result<PathBuf> {
    let dirs = Dirs::current().map_err(io::Error::other)?;
    if runtime != dirs.layout.runtime {
        return Ok(runtime.to_owned());
    }
    Ok(dirs.ensure(Area::Logs).map_err(io::Error::other)?.path)
}

pub fn active_path(area: Area) -> R<PathBuf> {
    let dirs = Dirs::current()?;
    Ok(dirs.path(dirs.active(area)?))
}
#[cfg(unix)]
pub fn handle(area: Area, create: bool) -> io::Result<File> {
    Dirs::current()
        .and_then(|d| d.folder(area, create))
        .map_err(io::Error::other)?
        .map(|d| d.dir.0)
        .ok_or(io::ErrorKind::NotFound.into())
}

/// Check the actual destination volume, including room for the journal and metadata.
/// Every later write can still fail if a competing process consumes the free space.
pub fn space(path: &Path, needed: u64) -> R<()> {
    #[cfg(unix)]
    return space_at(&Dir::home(path)?.0, needed);
    #[cfg(windows)]
    {
        let avail = {
            use std::os::windows::ffi::OsStrExt;
            use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
            let mut bytes = 0;
            let wide: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
            if unsafe {
                GetDiskFreeSpaceExW(
                    wide.as_ptr(),
                    &mut bytes,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            } == 0
            {
                return Err("Cannot check free disk space".into());
            }
            bytes
        };
        check_space(avail, needed)
    }
}
#[cfg(unix)]
pub fn space_at(directory: &File, needed: u64) -> R<()> {
    let info = rustix::fs::fstatvfs(directory).map_err(|e| e.to_string())?;
    check_space(
        (info.f_bavail as u64).saturating_mul(info.f_frsize as u64),
        needed,
    )
}
pub fn required_bytes(needed: u64) -> u64 {
    needed.saturating_add(4 * 1024 * 1024)
}
fn check_space(avail: u64, needed: u64) -> R<()> {
    if avail < required_bytes(needed) {
        return Err("Not enough free space. No files were replaced.".into());
    }
    Ok(())
}

// New consumers share locks on the retired store. An older executable asks
// for exclusive access to the same files and cannot start a second consumer.
pub fn retired_guard() -> R<Vec<File>> {
    let dirs = Dirs::current()?;
    let Some(route) = dirs.switch()? else {
        return Ok(vec![]);
    };
    let area = if route["mode"] == "native" {
        Area::Legacy
    } else {
        Area::Runtime
    };
    let dir = dirs.open(area, false)?.ok_or(INCOMPLETE)?;
    let mut held = Vec::new();
    for name in [".jarvis_line.lock", ".jarvis_line_audio.lock"] {
        #[cfg(unix)]
        let f = dir.dir.lock_handle(name, false)?;
        #[cfg(windows)]
        let f = win::source(&dir.path.join(name))?.ok_or(INCOMPLETE)?;
        f.try_lock_shared()
            .map_err(|_| "Another runtime owns the retired store.")?;
        held.push(f);
    }
    if dirs.switch()?.as_ref() != Some(&route) {
        return Err(INCOMPLETE.into());
    }
    Ok(held)
}
