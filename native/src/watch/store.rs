use serde_json::{json, Value};
use std::fs::{File, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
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
        let hooks = crate::location::runtime()?;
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
        let Ok(logs) = crate::location::logs(&self.hooks) else {
            return;
        };
        let path = logs.join("jarvis_line_watcher.log");
        let _ = crate::runtime_log::append(
            &path,
            &format!(
                "{} {event} session={}\n",
                now() / 1000,
                super::digest(&[key], 12)
            ),
        );
    }
    fn read(path: &Path) -> io::Result<Value> {
        let flags = libc::O_NONBLOCK | libc::O_NOFOLLOW;
        let f = OpenOptions::new()
            .read(true)
            .custom_flags(flags)
            .open(path)?;
        let m = f.metadata()?;
        const MAX: u64 = 16 * 1024 * 1024;
        if !m.is_file() {
            return Err(invalid());
        }
        if m.len() > MAX {
            return Err(ErrorKind::FileTooLarge.into());
        }
        let mut bytes = Vec::new();
        f.take(MAX + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX {
            return Err(ErrorKind::FileTooLarge.into());
        }
        let v: Value = serde_json::from_slice(&bytes)?;
        if !v.is_object() {
            return Err(invalid());
        }
        Ok(v)
    }
    pub fn load(&self, name: &str) -> io::Result<Value> {
        match Self::read(&self.hooks.join(name)) {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(json!({})),
            r => r,
        }
    }
    pub fn config(&self) -> io::Result<Value> {
        crate::management::load_config().map_err(io::Error::other)
    }
    pub fn save(&self, name: &str, value: &Value) -> io::Result<()> {
        let mut tmp = crate::runtime_log::temporary(&self.hooks)?;
        {
            let mut writer = io::BufWriter::new(&mut tmp);
            serde_json::to_writer(&mut writer, value)?;
            writer.write_all(b"\n")?;
            writer.flush()?;
        }
        tmp.persist(self.hooks.join(name))
            .map(|_| ())
            .map_err(|e| e.error)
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
