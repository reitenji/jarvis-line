use serde_json::{json, Value};
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub(super) const STATE: &str = ".jarvis_line_state.json";
pub(super) const QUEUE: &str = "jarvis_line_audio_queue.json";
pub(super) const LATEST: &str = "jarvis_line_latest_messages.json";
pub(super) fn invalid() -> io::Error {
    io::Error::new(ErrorKind::InvalidData, "invalid watcher runtime data")
}
pub(super) fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
pub(super) fn nonce() -> io::Result<String> {
    let mut random = [0; 16];
    File::open("/dev/urandom")?.read_exact(&mut random)?;
    Ok(random.iter().map(|b| format!("{b:02x}")).collect())
}
pub(super) struct Store {
    pub home: PathBuf,
    pub hooks: PathBuf,
}
impl Store {
    pub fn open() -> io::Result<Self> {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .ok_or_else(invalid)?;
        let codex = home.join(".codex");
        let hooks = codex.join("hooks");
        for path in [&codex, &hooks] {
            match DirBuilder::new().mode(0o700).create(path) {
                Err(e) if e.kind() == ErrorKind::AlreadyExists => (),
                other => other?,
            }
            let meta = path.symlink_metadata()?;
            if !meta.is_dir()
                || meta.uid() != unsafe { libc::geteuid() }
                || meta.mode() & 0o022 != 0
            {
                return Err(invalid());
            }
        }
        Ok(Self { home, hooks })
    }
    pub fn lock(&self) -> io::Result<File> {
        let f = OpenOptions::new()
            .create(true)
            .append(true)
            .read(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(self.hooks.join(".jarvis_line.lock"))?;
        let m = f.metadata()?;
        if !m.is_file() || m.nlink() != 1 || m.uid() != unsafe { libc::geteuid() } {
            return Err(invalid());
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
                return Ok(f);
            }
            let err = io::Error::last_os_error();
            if !matches!(err.kind(), ErrorKind::Interrupted | ErrorKind::WouldBlock)
                || Instant::now() >= deadline
            {
                return Err(err);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    pub fn log(&self, event: &str, key: &str) {
        let path = self.hooks.join("jarvis_line_watcher.log");
        if path
            .symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.len() >= 2 * 1024 * 1024)
        {
            let _ = fs::rename(&path, self.hooks.join("jarvis_line_watcher.log.1"));
        }
        if let Ok(mut f) = OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
        {
            if f.metadata().is_ok_and(|m| {
                m.is_file() && m.nlink() == 1 && m.uid() == unsafe { libc::geteuid() }
            }) {
                let _ = writeln!(
                    f,
                    "{} {event} session={}",
                    now() / 1000,
                    super::digest(&[key], 12)
                );
            }
        }
    }
    fn read(path: &Path, config: bool) -> io::Result<Value> {
        let flags = libc::O_NONBLOCK | if config { 0 } else { libc::O_NOFOLLOW };
        let f = OpenOptions::new()
            .read(true)
            .custom_flags(flags)
            .open(path)?;
        let m = f.metadata()?;
        const MAX: u64 = 16 * 1024 * 1024;
        if !m.is_file() || m.len() > MAX {
            return Err(invalid());
        }
        let mut bytes = Vec::new();
        f.take(MAX + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX {
            return Err(invalid());
        }
        let v: Value = serde_json::from_slice(&bytes)?;
        if !v.is_object() {
            return Err(invalid());
        }
        Ok(v)
    }
    pub fn load(&self, name: &str) -> io::Result<Value> {
        match Self::read(&self.hooks.join(name), false) {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(json!({})),
            r => r,
        }
    }
    // Called with the runtime lock held. Old releases stored whole message bodies.
    pub fn scrub_legacy(&self) -> io::Result<()> {
        for name in [LATEST, QUEUE] {
            if name == LATEST
                && self
                    .hooks
                    .join(name)
                    .symlink_metadata()
                    .is_ok_and(|m| m.is_file() && m.len() > 16 * 1024 * 1024)
            {
                self.save(name, &json!({"sessions":{}}))?;
                continue;
            }
            let mut value = self.load(name)?;
            let mut changed = false;
            let mut scrub = |entry: &mut Value| {
                if let Some(fields) = entry.as_object_mut() {
                    changed |= fields.remove("text").is_some();
                }
            };
            if name == LATEST {
                if let Some(sessions) = value["sessions"].as_object_mut() {
                    for slot in sessions.values_mut() {
                        for field in ["latest", "latest_final"] {
                            if let Some(entry) = slot.get_mut(field) {
                                scrub(entry)
                            }
                        }
                    }
                }
            } else if let Some(jobs) = value["jobs"].as_array_mut() {
                jobs.iter_mut().for_each(scrub)
            }
            if changed {
                self.save(name, &value)?;
            }
        }
        Ok(())
    }
    #[cfg(target_os = "linux")]
    pub fn config(&self) -> io::Result<Value> {
        crate::management::stored_config().map_err(io::Error::other)
    }
    #[cfg(not(target_os = "linux"))]
    pub fn config(&self) -> io::Result<Value> {
        for path in [
            self.home
                .join("Library/Application Support/Jarvis Line/config.json"),
            self.hooks.join("jarvis_line_config.json"),
            self.hooks.join("kokoro_tts_config.json"),
        ] {
            match Self::read(&path, true) {
                Err(e) if e.kind() == ErrorKind::NotFound && !path.is_symlink() => continue,
                r => return r,
            }
        }
        Ok(json!({}))
    }
    pub fn save(&self, name: &str, value: &Value) -> io::Result<()> {
        let tmp = self.hooks.join(format!(".watch-{}.tmp", nonce()?));
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        let result = (|| {
            serde_json::to_writer(&mut f, value)?;
            f.write_all(b"\n")?;
            fs::rename(&tmp, self.hooks.join(name))
        })();
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result
    }
    pub fn state(&self) -> io::Result<Value> {
        let s = self.load(STATE)?;
        for k in [
            "__runtime__",
            "__approval_contexts__",
            "__watch_offsets__",
            "__watcher__",
            "__audio_worker__",
        ] {
            if !s[k].is_null() && !s[k].is_object() {
                return Err(invalid());
            }
        }
        Ok(s)
    }
}
