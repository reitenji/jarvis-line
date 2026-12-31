//! Windows resident runtime. A kernel lock is the lifetime authority; a PID alone never is.
#[path = "../watch/attention.rs"]
mod attention;
#[path = "runtime/audio.rs"]
mod audio;
#[path = "../watch/claude_events.rs"]
mod claude_events;
#[path = "../watch/events.rs"]
mod events;
#[path = "runtime/integration.rs"]
mod integration;
#[path = "../worker/jobs.rs"]
pub(crate) mod jobs;
#[cfg(windows)]
#[path = "runtime/resident.rs"]
mod resident;
#[path = "../watch/retention.rs"]
mod retention;
#[path = "../watch/session.rs"]
mod session;
#[path = "../watch/update.rs"]
mod update;
use integration::Source;
use integrations::rules::{self, stopped};
use jarvis_line_native::integrations;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{self, ErrorKind, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
const STATE: &str = ".jarvis_line_state.json";
const QUEUE: &str = "jarvis_line_audio_queue.json";
const WATCH: &str = "__watcher__";
const AUDIO: &str = "__audio_worker__";
const WINDOW: i64 = 8 * 3600 * 1000;
const MAX: u64 = 16 * 1024 * 1024;
const POLL: Duration = Duration::from_millis(80);
mod store {
    pub(super) const LATEST: &str = "jarvis_line_latest_messages.json";
    pub(super) fn invalid() -> std::io::Error {
        super::invalid("invalid runtime event")
    }
}
fn invalid(s: &'static str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, s)
}
pub(super) fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
fn digest(parts: &[&str], n: usize) -> String {
    hex::encode(Sha256::digest(parts.join("\0")))[..n.min(64)].to_owned()
}
fn nonce() -> io::Result<String> {
    let mut buf = [0u8; 16];
    #[cfg(windows)]
    {
        #[link(name = "bcrypt")]
        extern "system" {
            fn BCryptGenRandom(handle: usize, buf: *mut u8, n: u32, flags: u32) -> i32;
        }
        if unsafe { BCryptGenRandom(0, buf.as_mut_ptr(), 16, 2) } != 0 {
            return Err(io::Error::other("nonce unavailable"));
        }
    }
    #[cfg(unix)]
    File::open("/dev/urandom")?.read_exact(&mut buf)?;
    Ok(buf.iter().map(|v| format!("{v:02x}")).collect())
}
fn reparse(m: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        m.file_attributes() & 0x400 != 0
    }
    #[cfg(unix)]
    {
        m.is_symlink()
    }
}
fn regular(path: &Path, open: &mut OpenOptions, lock: bool) -> io::Result<File> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        open.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
        if lock {
            open.share_mode(3);
        } // Never share delete on an ownership lock.
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let _ = lock;
        open.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .mode(0o600);
    }
    let f = open.open(path)?;
    let m = f.metadata()?;
    if !m.is_file() || reparse(&m) {
        return Err(invalid("not a regular runtime file"));
    }
    #[cfg(windows)]
    crate::managed_io::regular(&f).map_err(io::Error::other)?;
    Ok(f)
}
fn lock(path: &Path, timeout: Duration) -> io::Result<File> {
    let f = regular(
        path,
        OpenOptions::new().read(true).write(true).create(true),
        true,
    )?;
    let deadline = Instant::now() + timeout;
    loop {
        match f.try_lock() {
            Ok(()) => {
                #[cfg(windows)]
                crate::managed_io::regular(&f).map_err(io::Error::other)?;
                if f.metadata()?.len() == 0 {
                    f.set_len(1)?
                }
                return Ok(f);
            }
            Err(fs::TryLockError::WouldBlock) if Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(10))
            }
            Err(e) => return Err(e.into()),
        }
    }
}
fn read_file(p: &Path) -> io::Result<File> {
    regular(p, OpenOptions::new().read(true), false)
}
fn read_json(path: &Path) -> io::Result<Option<Value>> {
    let f = match read_file(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        r => r?,
    };
    if f.metadata()?.len() > MAX {
        return Err(ErrorKind::FileTooLarge.into());
    }
    let mut buf = Vec::new();
    f.take(MAX + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > MAX {
        return Err(ErrorKind::FileTooLarge.into());
    }
    let v: Value = serde_json::from_slice(&buf)?;
    if !v.is_object() {
        return Err(invalid("invalid runtime document"));
    }
    Ok(Some(v))
}
fn save(v: &Value, path: &Path, _: &Path) -> io::Result<()> {
    let mut f = crate::runtime_log::temporary(path.parent().ok_or_else(store::invalid)?)?;
    {
        let mut writer = io::BufWriter::new(&mut f);
        serde_json::to_writer(&mut writer, v)?;
        writer.flush()?;
    }
    // On Windows a reader without FILE_SHARE_DELETE can briefly prevent
    // replacement. Retry the same complete file within the current state lock.
    // Never remove or truncate the last good copy, even on a permanent error.
    #[cfg(windows)]
    for ms in [10, 20, 40, 80, 160] {
        match f.persist(path) {
            Ok(_) => return Ok(()),
            Err(e) if matches!(e.error.raw_os_error(), Some(5 | 32 | 33)) => {
                f = e.file;
                thread::sleep(Duration::from_millis(ms));
            }
            Err(e) => return Err(e.error),
        }
    }
    f.persist(path).map(|_| ()).map_err(|e| e.error)
}
type Driver = fn(&Path, &str) -> Command;
#[cfg(all(test, windows))]
#[test]
fn linked_runtime_state_is_refused_without_reading_sentinel() {
    let dir = tempfile::tempdir().unwrap();
    let sentinel = dir.path().join("foreign-state.json");
    let state = dir.path().join(STATE);
    let bytes = br#"{"private_fixture":"must_not_be_read"}"#;
    fs::write(&sentinel, bytes).unwrap();
    fs::hard_link(&sentinel, &state).unwrap();
    assert!(read_json(&state).is_err());
    assert_eq!(fs::read(&sentinel).unwrap(), bytes);
}

#[cfg(all(test, windows))]
#[test]
fn linked_runtime_locks_are_refused_before_initializing_sentinel() {
    let dir = tempfile::tempdir().unwrap();
    for name in [
        ".jarvis_line.lock",
        ".jarvis_line_watcher.owner",
        ".jarvis_line_worker.owner",
    ] {
        let sentinel = dir.path().join(format!("foreign{name}"));
        let link = dir.path().join(name);
        // An empty file would otherwise be mutated by lock initialization.
        fs::write(&sentinel, b"").unwrap();
        fs::hard_link(&sentinel, &link).unwrap();
        assert!(lock(&link, Duration::ZERO).is_err(), "{name}");
        assert_eq!(fs::read(&sentinel).unwrap(), b"", "{name}");
    }
}

#[cfg(all(test, windows))]
#[test]
fn transient_state_reader_does_not_retire_the_watcher() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(STATE);
    let old = json!({"offset":32});
    let next = json!({"offset":64});
    save(&old, &path, dir.path()).unwrap();
    // A short-lived reader can deny delete sharing during atomic replacement.
    let file = OpenOptions::new()
        .read(true)
        .share_mode(3)
        .open(&path)
        .unwrap();
    let reader = thread::spawn(move || {
        thread::sleep(Duration::from_millis(100));
        drop(file)
    });
    let result = save(&next, &path, dir.path());
    reader.join().unwrap();
    result.unwrap();
    assert_eq!(read_json(&path).unwrap(), Some(next));
}
struct Store {
    home: PathBuf,
    hooks: PathBuf,
    driver: Driver,
}
fn launcher(_: &Path, mode: &str) -> Command {
    let mut c = Command::new(std::env::current_exe().expect("running executable"));
    c.arg(mode);
    c
}
impl Store {
    fn open(driver: Driver) -> io::Result<Self> {
        let home = super::profile_home().map_err(io::Error::other)?;
        if !home.is_absolute() {
            return Err(invalid("absolute profile required"));
        }
        let hooks = super::runtime_folder()?;
        Ok(Self {
            home,
            hooks,
            driver,
        })
    }
    fn load(&self, name: &str) -> io::Result<Value> {
        Ok(read_json(&self.hooks.join(name))?.unwrap_or_else(|| json!({})))
    }
    fn save(&self, name: &str, v: &Value) -> io::Result<()> {
        #[cfg(test)]
        let crash_at = |stage: &str| {
            if name == QUEUE
                && v["jobs"].as_array().is_some_and(|j| !j.is_empty())
                && std::env::var("JL_TEST_WATCH_QUEUE_CRASH").as_deref() == Ok(stage)
            {
                std::process::exit(86);
            }
        };
        #[cfg(test)]
        crash_at("before");
        save(v, &self.hooks.join(name), &self.hooks)?;
        #[cfg(test)]
        crash_at("after");
        Ok(())
    }
    fn state(&self) -> io::Result<Value> {
        let s = self.load(STATE)?;
        for k in [
            WATCH,
            AUDIO,
            "__runtime__",
            "__approval_contexts__",
            "__watch_offsets__",
        ] {
            if !s[k].is_null() && !s[k].is_object() {
                return Err(invalid("invalid owner state"));
            }
        }
        Ok(s)
    }
    fn config(&self) -> io::Result<Value> {
        super::load_config().map_err(io::Error::other)
    }
    fn lock(&self) -> io::Result<File> {
        lock(
            &self.hooks.join(".jarvis_line.lock"),
            Duration::from_secs(5),
        )
    }
    fn lease(&self, key: &str) -> io::Result<File> {
        lock(
            &self.hooks.join(if key == WATCH {
                ".jarvis_line_watcher.owner"
            } else {
                ".jarvis_line_worker.owner"
            }),
            Duration::ZERO,
        )
    }
    fn log(&self, event: &str, key: &str) {
        let Ok(logs) = super::log_folder(&self.hooks) else {
            return;
        };
        let _ = append_log(
            &logs.join("jarvis_line_watcher.log"),
            &format!("{} {event} {}\n", now(), digest(&[key], 12)),
        );
    }
}
use crate::runtime_log::append as append_log;
fn trace_event(hooks: &Path, event: &str, job: Option<&Value>, mut meta: Value) {
    if let Ok(_l) = lock(
        &hooks.join(".jarvis_line_trace.lock"),
        Duration::from_millis(200),
    ) {
        meta["event"] = event.into();
        meta["ts_ms"] = now().into();
        if let Some(j) = job {
            rules::trace_identity(&mut meta, j);
        }
        let Ok(logs) = super::log_folder(hooks) else {
            return;
        };
        let _ = append_log(&logs.join("jarvis_line_trace.jsonl"), &format!("{meta}\n"));
    }
}
pub fn with_runtime_lock<T>(f: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
    let s = Store::open(launcher)?;
    let _lock = s.lock()?;
    f()
}
fn owned(s: &Value, k: &str, id: &str) -> bool {
    s[k]["pid"] == std::process::id() && s[k]["instance"] == id
}
fn active(s: &Value, k: &str, id: &str) -> bool {
    owned(s, k, id) && !stopped(s) && s[k]["retiring"] != true
}
fn live(record: &Value) -> bool {
    let Some(pid) = record["pid"]
        .as_u64()
        .and_then(|x| u32::try_from(x).ok())
        .filter(|v| *v > 0)
    else {
        return false;
    };
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn OpenProcess(access: u32, inherit: i32, pid: u32) -> usize;
            fn WaitForSingleObject(h: usize, ms: u32) -> u32;
            fn CloseHandle(h: usize) -> i32;
        }
        unsafe {
            let h = OpenProcess(0x100000, 0, pid);
            if h == 0 {
                return false;
            }
            let running = WaitForSingleObject(h, 0) == 258;
            CloseHandle(h);
            running
        }
    }
    #[cfg(unix)]
    {
        unsafe { libc::kill(pid as i32, 0) == 0 }
    }
}
fn reserved(st: &Store, s: &Value, k: &str) -> io::Result<bool> {
    match st.lease(k) {
        Err(e) if e.kind() == ErrorKind::WouldBlock => Ok(true),
        Err(e) => Err(e),
        Ok(_) => Ok(live(&s[k])
            && (s[k]["native_lease"] != true
                || s[k]["starting"] == true
                    && (0..5000).contains(
                        &now().saturating_sub(s[k]["heartbeat_ts_ms"].as_i64().unwrap_or_default()),
                    ))),
    }
}
pub fn data_in_use(hooks: &Path) -> io::Result<bool> {
    let state = read_json(&hooks.join(STATE))?.unwrap_or(Value::Null);
    Ok([WATCH, AUDIO].iter().any(|key| live(&state[*key])))
}
pub fn idle_data_lock(hooks: &Path) -> io::Result<Vec<File>> {
    let state_lock = lock(&hooks.join(".jarvis_line.lock"), Duration::from_secs(5))?;
    if data_in_use(hooks)? {
        return Err(io::Error::other(
            "Stop listening and wait for playback to finish first.",
        ));
    }
    let mut held = vec![state_lock];
    for name in [
        ".jarvis_line_watcher.owner",
        ".jarvis_line_worker.owner",
        ".jarvis_line_audio.lock",
    ] {
        let path = hooks.join(name);
        if path.try_exists()? {
            held.push(lock(&path, Duration::ZERO)?);
        }
    }
    Ok(held)
}
/// Inspect the already-selected account and runtime directory. Re-resolving
/// known folders here could inspect a different account or storage route.
#[cfg(windows)]
pub(super) fn status(home: &Path, hooks: &Path) -> io::Result<Value> {
    crate::managed_io::validate(home).map_err(io::Error::other)?;
    let _directory = crate::managed_io::guard(hooks, false)
        .map_err(io::Error::other)?
        .ok_or(ErrorKind::NotFound)?;
    let st = Store {
        home: home.to_path_buf(),
        hooks: hooks.to_path_buf(),
        driver: launcher,
    };
    let _l = st.lock()?;
    let mut s = st.state()?;
    for k in [WATCH, AUDIO] {
        if !reserved(&st, &s, k)? {
            s.as_object_mut().unwrap().remove(k);
        }
    }
    Ok(s)
}
fn spawn(st: &Store, s: &mut Value, bin: &Path, k: &str) -> io::Result<()> {
    if stopped(s) || reserved(st, s, k)? {
        return Ok(());
    }
    let id = nonce()?;
    let (mode, arg) = if k == WATCH {
        ("supervisor", "watch-sessions")
    } else {
        ("audio", "audio-worker")
    };
    let mut cmd = (st.driver)(bin, arg);
    cmd.env("JARVIS_LINE_INSTANCE", &id);
    #[cfg(windows)]
    let pid = resident::spawn(&cmd)?;
    #[cfg(not(windows))]
    let pid = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?
        .id();
    s[k] = json!({"pid":pid,"instance":id,"mode":mode,"started_ts":now()/1000,"heartbeat_ts_ms":now(),"starting":true,"native_lease":true});
    st.save(STATE, s)
}
enum Exit {
    Done,
    Recycle,
}
fn owner(
    st: &Store,
    bin: &Path,
    k: &str,
    mut run: impl FnMut(&str) -> io::Result<Exit>,
) -> io::Result<()> {
    let (id, _lease) = {
        let _l = st.lock()?;
        let mut s = st.state()?;
        if stopped(&s) {
            return Ok(());
        }
        let id = match std::env::var("JARVIS_LINE_INSTANCE") {
            Ok(id)
                if id.len() == 32
                    && id.bytes().all(|c| c.is_ascii_hexdigit())
                    && active(&s, k, &id) =>
            {
                id
            }
            Ok(_) => return Ok(()),
            Err(_) => {
                if reserved(st, &s, k)? {
                    return Ok(());
                }
                nonce()?
            }
        };
        let lease = match st.lease(k) {
            Err(e) if e.kind() == ErrorKind::WouldBlock => return Ok(()),
            r => r?,
        };
        s[k] = json!({"pid":std::process::id(),"instance":id,"mode":if k==WATCH{"supervisor"}else{"audio"},"started_ts":now()/1000,"heartbeat_ts_ms":now(),"native_lease":true});
        st.save(STATE, &s)?;
        (id, lease)
    };
    loop {
        let result = run(&id);
        let _l = st.lock()?;
        let mut s = st.state()?;
        let pending = result.is_ok()
            && k == AUDIO
            && active(&s, k, &id)
            && st.load(QUEUE)?["jobs"]
                .as_array()
                .is_some_and(|q| !q.is_empty());
        let recycle = matches!(result, Ok(Exit::Recycle));
        if pending && !recycle {
            continue;
        }
        if owned(&s, k, &id) {
            s.as_object_mut().unwrap().remove(k);
            if !pending {
                st.save(STATE, &s)?
            }
        }
        // Release the lifetime lease before launching, still under the state lock.
        drop(_lease);
        if pending {
            if let Err(err) = spawn(st, &mut s, bin, AUDIO) {
                s.as_object_mut().unwrap().remove(AUDIO);
                st.save(STATE, &s)?;
                return Err(err);
            }
        }
        drop(_l);
        if recycle {
            trace_event(
                &st.hooks,
                "worker_rss_exit",
                None,
                json!({"pid":std::process::id()}),
            );
        }
        return result.map(|_| ());
    }
}
fn launch(st: &Store, bin: &Path, explicit: bool) -> io::Result<()> {
    launch_checked(st, bin, explicit, None)
}
fn launch_checked(
    st: &Store,
    bin: &Path,
    explicit: bool,
    restore: Option<&[&str]>,
) -> io::Result<()> {
    st.config()?;
    let _l = st.lock()?;
    let mut s = st.state()?;
    if let Some(args) = restore {
        if !update::pending(&s, args.first().copied(), now()) {
            return Ok(());
        }
    }
    if stopped(&s) {
        if !explicit {
            return Ok(());
        }
        if reserved(st, &s, WATCH)? || reserved(st, &s, AUDIO)? {
            return Err(io::Error::other("previous runtime is retiring"));
        }
        update::enable(&mut s, now());
        st.save(STATE, &s)?;
    }
    spawn(st, &mut s, bin, WATCH)
}
fn stop(st: &Store, target: Option<&str>) -> io::Result<()> {
    {
        let _l = st.lock()?;
        let mut s = st.state()?;
        if target.is_some()
            && (stopped(&s) || !reserved(st, &s, WATCH)? || s[WATCH]["retiring"] == true)
        {
            if update::clear(&mut s) {
                st.save(STATE, &s)?;
            }
            return Ok(());
        }
        update::pause(&mut s, target, now());
        for k in [WATCH, AUDIO] {
            if s[k].is_object() {
                s[k]["retiring"] = true.into()
            }
        }
        st.save(STATE, &s)?;
    }
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        {
            let _l = st.lock()?;
            let mut s = st.state()?;
            let mut pending = false;
            for k in [WATCH, AUDIO] {
                if s[k].is_null() {
                    continue;
                }
                if reserved(st, &s, k)? {
                    pending = true
                } else {
                    s.as_object_mut().unwrap().remove(k);
                }
            }
            if !pending {
                return st.save(STATE, &s);
            }
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(ErrorKind::TimedOut, "runtime is retiring"));
        }
        thread::sleep(POLL)
    }
}
fn session_key(p: &Path) -> String {
    let name = p.file_name().unwrap_or_default().as_encoded_bytes();
    for id in name.windows(36).rev() {
        if id.iter().enumerate().all(|(i, c)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                *c == b'-'
            } else {
                c.is_ascii_hexdigit()
            }
        }) {
            return format!("codex:{}", String::from_utf8_lossy(id).to_ascii_lowercase());
        }
    }
    // Nonstandard filenames must still obey the Codex speech policy without
    // exposing the absolute path in the queue and session cache.
    format!("codex:file-{}", digest(&[&p.to_string_lossy()], 32))
}
fn candidates(st: &Store, _: &Value, only: Option<&str>) -> Vec<PathBuf> {
    let root = st.home.join(".codex/sessions");
    discover(&root, only, 32)
}
fn discover(root: &Path, only: Option<&str>, depth: u32) -> Vec<PathBuf> {
    let Ok(base) = root.canonicalize() else {
        return vec![];
    };
    let ids: Vec<_> = only.into_iter().collect();
    let mut paths = Vec::new();
    jarvis_line_native::discovery::walk(
        root,
        &ids,
        if only.is_some() {
            f64::INFINITY
        } else {
            (now() - WINDOW) as f64 / 1000.0
        },
        &mut 100_000,
        depth,
        &mut |p, t, _| {
            if let Ok(p) = p.canonicalize() {
                if p.starts_with(&base) {
                    paths.push((t, p))
                }
            }
            true
        },
    );
    paths.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    paths.into_iter().take(256).map(|(_, p)| p).collect()
}
fn recent(f: &File, limit: usize) -> io::Result<(u64, Vec<u8>)> {
    let mut f = f.try_clone()?;
    let end = f.metadata()?.len();
    let start = end.saturating_sub(limit as u64);
    f.seek(SeekFrom::Start(start))?;
    let mut bytes = vec![0; (end - start) as usize];
    f.read_exact(&mut bytes)?;
    Ok((start, bytes))
}
fn identity(f: &File) -> io::Result<(u64, u64)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let m = f.metadata()?;
        Ok((m.dev(), m.ino()))
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
        };
        let mut data = BY_HANDLE_FILE_INFORMATION::default();
        if unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut data) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok((
            u64::from(data.dwVolumeSerialNumber),
            u64::from(data.nFileIndexHigh) << 32 | u64::from(data.nFileIndexLow),
        ))
    }
}
#[cfg(unix)]
fn fresh(v: &Value, cut: i64) -> bool {
    events::fresh(v, cut)
}
#[cfg(windows)]
fn fresh(v: &Value, cut: i64) -> bool {
    let Some(d) = v["timestamp"]
        .as_str()
        .and_then(|s| s.parse::<toml::value::Datetime>().ok())
    else {
        return false;
    };
    let (Some(date), Some(time), Some(offset)) = (d.date, d.time, d.offset) else {
        return false;
    };
    let offset = match offset {
        toml::value::Offset::Z => 0,
        toml::value::Offset::Custom { minutes } => i64::from(minutes) * 60,
    };
    extern "C" {
        fn _mkgmtime64(tm: *mut libc::tm) -> i64;
    }
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    tm.tm_year = i32::from(date.year) - 1900;
    tm.tm_mon = i32::from(date.month) - 1;
    tm.tm_mday = date.day.into();
    tm.tm_hour = time.hour.into();
    tm.tm_min = time.minute.into();
    let Some(second) = time.second else {
        return false;
    };
    tm.tm_sec = second.into();
    let t = unsafe { _mkgmtime64(&mut tm) };
    t >= 0 && (t - offset) * 1000 + i64::from(time.nanosecond.unwrap_or(0) / 1_000_000) >= cut
}
#[cfg(all(windows, test))]
#[test]
fn timestamp_cutoff_preserves_rfc3339_precision() {
    let check = |value, cut| fresh(&serde_json::json!({"timestamp":value}), cut);
    assert!(check("2026-01-01T00:00:00Z", 1_767_225_600_000));
    assert!(!check("2026-01-01T00:00:00Z", 1_767_225_600_001));
    assert!(check("2026-01-01T01:00:00.123+01:00", 1_767_225_600_123));
    assert!(!check("2026-01-01T00:00Z", 0));
}

type ObservedAction = (
    u64,
    events::Action,
    Option<PathBuf>,
    Option<&'static str>,
    Option<String>,
);
struct Session {
    file: File,
    key: String,
    source: Source,
    mark: String,
    ids: (u64, u64),
    offset: u64,
    initial_end: u64,
    discard: bool,
    pending: Vec<u8>,
}
impl Session {
    fn open(
        p: &Path,
        s: &Value,
        existing: bool,
        key: String,
        mut source: Source,
    ) -> io::Result<Self> {
        let mut file = read_file(p)?;
        let ids = identity(&file)?;
        let mark = digest(&[&p.to_string_lossy()], 32);
        let old = &s["__watch_offsets__"][&mark];
        let end = file.metadata()?.len();
        let resume = old["dev"] == ids.0
            && old["ino"] == ids.1
            && old["offset"].as_u64().is_some_and(|x| x <= end);
        let (offset, discard) = if resume {
            (old["offset"].as_u64().unwrap(), old["discard"] == true)
        } else if existing {
            (0, false)
        } else {
            // Recover only a fresh eligible final line on initial attachment. A partial
            // final record must be read from its beginning after its newline arrives.
            let (start, b) = recent(&file, 256 * 1024)?;
            let last = b.iter().rposition(|v| *v == b'\n');
            let complete = last.map_or(0, |i| i + 1);
            if complete == 0 && start != 0 {
                (end, true)
            } else {
                let resume = source.recovery_start(&b[..complete], start == 0);
                (start + resume as u64, false)
            }
        };
        file.seek(SeekFrom::Start(offset))?;
        source.resume(&mut file, resume.then_some(old))?;
        Ok(Self {
            file,
            key,
            source,
            mark,
            ids,
            offset,
            initial_end: end,
            discard,
            pending: vec![],
        })
    }
    fn checkpoint(&self, s: &mut Value) {
        self.checkpoint_at(
            s,
            self.offset - self.pending.len() as u64,
            self.discard,
            self.source.summary_hash(),
        );
    }
    fn checkpoint_at(&self, s: &mut Value, offset: u64, discard: bool, summary: Option<&str>) {
        let checkpoint = &mut s["__watch_offsets__"][&self.mark];
        *checkpoint = json!({"dev":self.ids.0,"ino":self.ids.1,"offset":offset,"discard":discard,"updated_ts_ms":now()});
        if let Some(hash) = summary {
            checkpoint["summary_hash"] = hash.into();
        }
    }
    fn poll(&mut self, cfg: &Value) -> io::Result<Option<Vec<ObservedAction>>> {
        let mut chunk = [0u8; 16384];
        let n = self.file.read(&mut chunk)?;
        if n == 0 {
            return Ok(None);
        }
        let mut actions = Vec::new();
        for part in chunk[..n].split_inclusive(|b| *b == b'\n') {
            self.offset += part.len() as u64;
            if self.pending.len() + part.len() > 1024 * 1024 {
                self.pending.clear();
                self.discard = true
            }
            if !self.discard {
                self.pending.extend_from_slice(part)
            }
            if part.last() == Some(&b'\n') {
                if !self.discard {
                    if let Ok(v) = serde_json::from_slice::<Value>(&self.pending) {
                        let backfill = self.offset - (self.pending.len() as u64) < self.initial_end;
                        if let Some(a) = self.source.action(&v, cfg, backfill) {
                            actions.push((
                                self.offset,
                                a,
                                self.source.cwd().map(Path::to_owned),
                                self.source.role(&v),
                                self.source.summary_hash().map(str::to_owned),
                            ))
                        }
                    }
                }
                self.pending.clear();
                self.discard = false;
            }
        }
        Ok(Some(actions))
    }
}
fn supervise(
    st: &Store,
    bin: &Path,
    id: &str,
    file: Option<&Path>,
    existing: bool,
) -> io::Result<()> {
    let cutoff;
    {
        let _lock = st.lock()?;
        let mut state = st.state()?;
        if !active(&state, WATCH, id) {
            return Ok(());
        }
        cutoff = rules::runtime_cutoff(&state);
        st.scrub_legacy()?;
        events::recover_handoff(st, &mut state)?;
    }
    let mut sessions = BTreeMap::<PathBuf, Session>::new();
    let mut scan = None;
    let mut beat = None;
    let mut warm = jarvis_line_native::voices::WarmVoice::default();
    loop {
        let mut busy = false;
        if scan.is_none_or(|t: Instant| t.elapsed() >= Duration::from_secs(2)) {
            let snap = st.state()?;
            if !active(&snap, WATCH, id) {
                return Ok(());
            }
            let paths = integration::transcripts(st, &st.config()?, file)?;
            sessions.retain(|p, h| {
                paths.contains_key(p)
                    && read_file(p).is_ok_and(|f| {
                        identity(&f).ok() == Some(h.ids)
                            && f.metadata().is_ok_and(|m| m.len() >= h.offset)
                    })
            });
            for (p, (key, source)) in paths {
                if sessions.contains_key(&p) {
                    continue;
                }
                // Reading a long fork's metadata must not block the queue or a hook.
                let h = match Session::open(&p, &snap, existing, key, source) {
                    Ok(v) => v,
                    Err(e) if file.is_some() => return Err(e),
                    Err(_) => continue,
                };
                let _l = st.lock()?;
                let mut s = st.state()?;
                if !active(&s, WATCH, id) {
                    return Ok(());
                }
                h.checkpoint(&mut s);
                st.save(STATE, &s)?;
                st.log("watch-add", &h.key);
                sessions.insert(p, h);
            }
            scan = Some(Instant::now());
        }
        if beat.is_none_or(|t: Instant| t.elapsed() >= Duration::from_secs(1)) {
            let _l = st.lock()?;
            let mut s = st.state()?;
            if !active(&s, WATCH, id) {
                return Ok(());
            }
            s[WATCH]["heartbeat_ts_ms"] = now().into();
            if let Some(o) = s["__watch_offsets__"].as_object_mut() {
                o.retain(|_, v| v["updated_ts_ms"].as_i64().unwrap_or(0) >= now() - WINDOW)
            }
            st.save(STATE, &s)?;
            let preheat = st.config().is_ok_and(|cfg| warm.changed(&cfg));
            if st.load(QUEUE)?["jobs"]
                .as_array()
                .is_some_and(|a| !a.is_empty())
            {
                spawn(st, &mut s, bin, AUDIO)?
            } else if preheat {
                let _ = spawn(st, &mut s, bin, AUDIO);
            }
            beat = Some(Instant::now());
        }
        for h in sessions.values_mut() {
            if h.file.metadata()?.len() == h.offset {
                continue;
            }
            let observed_ms = now();
            let cfg = update::listening_config(st, cutoff)?;
            let Some(actions) = h.poll(&cfg)? else {
                continue;
            };
            busy = true;
            let _l = st.lock()?;
            let mut s = st.state()?;
            if !active(&s, WATCH, id) {
                return Ok(());
            }
            for (offset, a, cwd, role, summary) in actions {
                let project = rules::project(&cfg, cwd.as_deref());
                if let events::Action::Cancel(t) = &a {
                    if s["__watch_inputs__"][digest(&[&h.key, "input_required", t], 24)].is_null() {
                        continue;
                    }
                }
                // Admission publishes the job and its recovery receipt together before saving this offset.
                h.checkpoint_at(&mut s, offset, false, summary.as_deref());
                let origin =
                    events::Origin::record(&h.mark, h.source.is_child(), project, observed_ms)
                        .in_folder(cwd.as_deref())
                        .with_role(role);
                events::finish(st, bin, &mut s, &h.key, a, &cfg, origin)?;
            }
            h.checkpoint(&mut s);
            st.save(STATE, &s)?;
        }
        if !busy {
            thread::sleep(POLL)
        }
    }
}
fn stop_blocks_playback(state: &Value, preview_after_stop: Option<i64>) -> bool {
    stopped(state)
        && !preview_after_stop
            .is_some_and(|stamp| state["__runtime__"]["updated_ts_ms"].as_i64() == Some(stamp))
}

#[test]
fn stopped_runtime_allows_a_new_manual_sample_until_the_next_stop() {
    let state = json!({"__runtime__": {"stopped": true, "updated_ts_ms": 42}});
    assert!(stop_blocks_playback(&state, None));
    assert!(!stop_blocks_playback(&state, Some(42)));
    assert!(stop_blocks_playback(&state, Some(41)));
}

fn guard(
    st: &Store,
    id: Option<&str>,
    j: &Value,
    preview_after_stop: Option<i64>,
) -> io::Result<(Value, Value)> {
    let mut cfg = st.config()?;
    let _l = st.lock()?;
    let s = st.state()?;
    if stop_blocks_playback(&s, preview_after_stop) || id.is_some_and(|id| !active(&s, AUDIO, id)) {
        return Err(io::Error::other("retired"));
    }
    if id.is_some() {
        rules::apply_runtime_cutoff(&mut cfg, rules::runtime_cutoff(&s));
        if rules::repeated(&s, &cfg, j, now()) {
            return Err(io::Error::other("repeat"));
        }
        let exp = jobs::timestamp(&j["expires_ts_ms"])?;
        if exp != 0 && exp <= now() || jobs::timestamp(&j["enqueued_ts_ms"])? < now() - 90_000 {
            return Err(io::Error::other("expired"));
        }
        if jobs::priority(jobs::field(j, "phase")) == 2
            && jobs::cancelled(&st.load(QUEUE)?, j, now())
        {
            return Err(io::Error::other("cancelled"));
        }
    }
    drop(_l);
    jobs::policy_for_job(&cfg, j, now()).map_err(io::Error::other)?;
    Ok((cfg, s))
}
fn play(st: &Store, id: Option<&str>, j: &Value, preview: Option<&Value>) -> io::Result<()> {
    // A manually requested sample can play after Stop. A subsequent Stop
    // cancels that sample as usual, including while it waits for the audio lock.
    let preview_after_stop = if preview.is_some() && id.is_none() {
        let _lock = st.lock()?;
        let state = st.state()?;
        state["__runtime__"]["updated_ts_ms"]
            .as_i64()
            .filter(|_| stopped(&state))
    } else {
        None
    };
    let check = || guard(st, id, j, preview_after_stop);
    let tone = preview.and_then(|_| j["preview_chime"].as_str());
    let g = || {
        let (live, _) = check()?;
        if let Some(reviewed) = preview.filter(|_| tone.is_some()) {
            if live["output_device"] != reviewed["output_device"]
                || live["final_chime_volume"] != reviewed["final_chime_volume"]
            {
                return Err(io::Error::other("preview_output_changed"));
            }
        }
        Ok(())
    };
    let path = st.hooks.join(".jarvis_line_audio.lock");
    let _audio = loop {
        g()?;
        match lock(&path, Duration::from_millis(100)) {
            Err(e) if e.kind() == ErrorKind::WouldBlock && tone.is_none() => continue,
            r => break r?,
        }
    };
    if let (Some(tone), Some(cfg)) = (tone, preview) {
        g()?;
        return audio::chime(cfg, tone, &g);
    }
    let (mut cfg, state) = check()?;
    rules::apply_output(&mut cfg, j);
    let cfg = preview.unwrap_or(&cfg);
    let text = jobs::field(j, "jarvis_line");
    if text.trim().is_empty() || text.len() > 16384 || text.contains('\0') {
        return Err(invalid("invalid speech text"));
    }
    let alert = rules::notification(cfg, j);
    let voice = preview.is_some() || alert.voice;
    if voice {
        super::playback_check(cfg, cfg["tts"].as_str().unwrap_or("system"))
            .map_err(|_| invalid("model_unavailable"))?;
    }
    let live_guard = || {
        let (current, _) = check()?;
        if id.is_some() && rules::notification(&current, j) != alert {
            return Err(invalid("expired"));
        }
        Ok(())
    };
    let _speaking = if id.is_some() && preview.is_none() {
        rules::Speaking::for_job(&st.hooks, j)
    } else {
        rules::Speaking::start(&st.hooks)
    };
    if id.is_some() {
        let mut meta = rules::details(cfg, j, "allowed");
        meta["queue_delay_ms"] = now()
            .saturating_sub(jobs::timestamp(&j["enqueued_ts_ms"]).unwrap_or_default())
            .max(0)
            .into();
        trace_event(&st.hooks, "speaking", Some(j), meta);
        if let Some(tone) = alert.tone {
            if let Err(err) = audio::chime(cfg, tone, &live_guard) {
                if !voice {
                    return Err(err);
                }
                trace_event(&st.hooks, "chime_failed", Some(j), json!({}));
            }
        }
    }
    if voice {
        live_guard()?;
        let text = rules::spoken_update(&state, cfg, j);
        audio::speak(cfg, &text, &live_guard)?;
    }
    if let Some(id) = id {
        // A history write failure cannot retroactively fail an audible line.
        let _ = (|| -> io::Result<()> {
            let _lock = st.lock()?;
            let mut state = st.state()?;
            if active(&state, AUDIO, id) && rules::remember(&mut state, cfg, j, now()) {
                st.save(STATE, &state)?;
            }
            Ok(())
        })();
    }
    Ok(())
}
pub fn test_speech(cfg: &Value, text: &str) -> Result<(), String> {
    preview_job(cfg, serde_json::json!({"jarvis_line":text}))
}

pub fn test_chime(cfg: &Value, tone: &str) -> Result<(), String> {
    preview_job(cfg, serde_json::json!({"preview_chime":tone}))
}

fn preview_job(cfg: &Value, mut job: Value) -> Result<(), String> {
    job["phase"] = "final".into();
    job["enqueued_ts_ms"] = now().into();
    let st = Store::open(launcher).map_err(|e| e.to_string())?;
    play(&st, None, &job, Some(cfg)).map_err(|e| e.to_string())
}
fn drain(st: &Store, id: &str) -> io::Result<Exit> {
    let mut startup = true;
    let mut last = Instant::now();
    let mut next = last;
    let mut idle = 60.;
    let mut over_rss = false;
    let mut warm = jarvis_line_native::voices::WarmVoice::default();
    let mut resident = false;
    let queue = st.hooks.join(QUEUE);
    let state = st.hooks.join(STATE);
    let revision = |p: &Path| {
        let m = fs::metadata(p).ok()?;
        Some((m.len(), m.modified().ok()?, m.created().ok()))
    };
    let revisions = || (revision(&queue), revision(&state));
    loop {
        let mut preheat = None;
        let (job, before) = {
            let _l = st.lock()?;
            let mut s = st.state()?;
            if !active(&s, AUDIO, id) {
                return Ok(Exit::Done);
            }
            if Instant::now() >= next {
                let cfg = st.config()?;
                idle = cfg["audio_worker_idle_exit_seconds"]
                    .as_f64()
                    .unwrap_or(60.)
                    .max(0.);
                let watching = s[WATCH]["heartbeat_ts_ms"]
                    .as_i64()
                    .is_some_and(|t| (0..30_000).contains(&now().saturating_sub(t)));
                if !watching {
                    warm = Default::default();
                }
                if watching && warm.changed(&cfg) {
                    preheat = Some(cfg.clone());
                } else if !warm.enabled() || !watching {
                    jarvis_line_native::voices::release_session();
                    resident = false;
                }
                if resident && watching {
                    idle = 0.;
                }
                let limit = cfg["audio_worker_max_rss_mb"].as_f64().unwrap_or(512.);
                over_rss |= limit > 0. && audio::rss() as f64 > limit * 1048576.;
                s[AUDIO]["heartbeat_ts_ms"] = now().into();
                st.save(STATE, &s)?;
                next = Instant::now() + Duration::from_secs(5);
            }
            if over_rss && !startup {
                return Ok(Exit::Recycle);
            }
            let job = jobs::claim(&queue, &st.hooks, now())?;
            let before = job.is_none().then(revisions);
            (job, before)
        };
        if let Some(j) = job {
            startup = false;
            let res = play(st, Some(id), &j, None);
            resident = warm.after_job();
            let error = res.err().map(|e| e.to_string());
            if let Some(reason) = error.as_deref().filter(|_| j["assistant_update"] == true) {
                let _ = (|| -> io::Result<()> {
                    let _lock = st.lock()?;
                    let mut state = st.state()?;
                    if active(&state, AUDIO, id)
                        && rules::failed_delivery(&mut state, &j, reason, now())
                    {
                        st.save(STATE, &state)?;
                    }
                    Ok(())
                })();
            }
            let (name, meta) = match error.as_deref() {
                None => ("completed", json!({})),
                Some("cancelled") => ("cancelled", json!({"reason":"cancelled"})),
                Some("expired") => ("expired", json!({"reason":"expired"})),
                Some(reason) if rules::is_skip(reason) => (
                    "skipped",
                    rules::details(&st.config().unwrap_or_default(), &j, reason),
                ),
                // Never log device, process or filesystem errors containing private data.
                _ => ("failed", json!({"reason":"playback_failed"})),
            };
            trace_event(&st.hooks, name, Some(&j), meta);
            last = Instant::now();
            next = last;
        } else if over_rss {
            return Ok(Exit::Recycle);
        } else if idle > 0. && last.elapsed().as_secs_f64() >= idle {
            return Ok(Exit::Done);
        } else if let Some(cfg) = preheat {
            startup = false;
            resident =
                if super::playback_check(&cfg, cfg["tts"].as_str().unwrap_or("system")).is_ok() {
                    jarvis_line_native::voices::warm(&cfg)
                } else {
                    jarvis_line_native::voices::release_session();
                    false
                };
            next = Instant::now();
        } else {
            startup = false;
            loop {
                thread::sleep(POLL);
                if Instant::now() >= next
                    || idle > 0. && last.elapsed().as_secs_f64() >= idle
                    || Some(revisions()) != before
                {
                    break;
                }
            }
        }
    }
}
pub fn run(args: &[OsString], bin: &Path) -> Option<ExitCode> {
    dispatch(args, bin, launcher)
}
pub(super) fn dispatch(args: &[OsString], bin: &Path, driver: Driver) -> Option<ExitCode> {
    let a: Vec<_> = args.iter().map(|s| s.to_str().unwrap_or("")).collect();
    if let ["claude-hook", event @ ("SessionStart" | "Stop" | "PermissionRequest")] = a.as_slice() {
        // Claude's exit status controls the requesting tool. Never block a user
        // action or write tool input to stdout/stderr, including on malformed input.
        let _ = integration::hook(bin, driver, event, io::stdin().lock());
        return Some(ExitCode::SUCCESS);
    }
    if a == ["native-play", "--stdin"] {
        return Some(if audio::native_play().is_ok() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        });
    }
    let plugin_event = match a.as_slice() {
        ["plugin-hook", e] | ["plugin-hook", "--if-unclaimed", e]
            if matches!(*e, "SessionStart" | "PermissionRequest") =>
        {
            Some(*e)
        }
        _ => None,
    };
    if plugin_event.is_some_and(|e| !super::plugin_event_unclaimed(e).unwrap_or(false)) {
        return Some(ExitCode::SUCCESS);
    }
    if (plugin_event.is_some()
        || matches!(a.as_slice(), ["session-start"] | ["permission-request"]))
        && super::load_config().is_ok_and(|cfg| !integrations::enabled(&cfg, "codex"))
    {
        return Some(ExitCode::SUCCESS);
    }
    let mode = match a.as_slice() {
        ["start"]
        | ["start", "--test"]
        | ["restart"]
        | ["restart", "--test"]
        | ["stop"]
        | ["audio-worker"]
        | ["emit", ..] => a[0],
        ["watcher", "--pause-for-update", _] => "pause-update",
        ["watcher", "--resume-after-update"] | ["watcher", "--rollback-update", _] => {
            "restore-update"
        }
        ["watcher", "--launch"] | ["session-start"] => "launch",
        ["watch-sessions"]
        | ["watch-sessions", "--read-existing"]
        | ["watcher", "--watch-sessions"]
        | ["watcher", "--watch-sessions", "--read-existing"]
        | ["watcher", "--watch-file", _]
        | ["watcher", "--watch-file", _, "--read-existing"] => "watch",
        _ if plugin_event == Some("SessionStart") => "launch",
        _ if plugin_event == Some("PermissionRequest") => "permission",
        ["notify"] | ["notify", _] | ["watcher", "--notify"] | ["watcher", "--notify", _] => {
            "notify"
        }
        ["permission-request"] => "permission",
        ["queue", "status"] => "queue-status",
        ["queue", "clear"] => "queue-clear",
        _ => return None,
    };
    let res = (|| -> io::Result<()> {
        let st = Store::open(driver)?;
        match mode {
            "start" | "restart" => {
                if mode == "restart" {
                    stop(&st, Some(env!("CARGO_PKG_VERSION")))?
                }
                launch(&st, bin, true)?;
                if a.last() == Some(&"--test") {
                    test_speech(&st.config()?, "This is a voice preview.")
                        .map_err(io::Error::other)?
                }
                Ok(())
            }
            "launch" => {
                launch(&st, bin, false)?;
                if a == ["session-start"] || plugin_event == Some("SessionStart") {
                    if let Ok(cfg) = st.config() {
                        session::send(&st, &cfg, "codex", &session::input())?;
                    }
                }
                Ok(())
            }
            "stop" => stop(&st, None),
            "pause-update" => stop(&st, Some(a[2])),
            "restore-update" => launch_checked(&st, bin, true, Some(&a[2..])),
            "watch" => owner(&st, bin, WATCH, |id| {
                supervise(
                    &st,
                    bin,
                    id,
                    (a.get(1) == Some(&"--watch-file")).then(|| Path::new(&args[2])),
                    a.last() == Some(&"--read-existing"),
                )
                .map(|_| Exit::Done)
            }),
            "audio-worker" => owner(&st, bin, AUDIO, |id| drain(&st, id)),
            "emit" => events::emit(&st, bin, &a[1..]),
            "queue-status" | "queue-clear" => {
                let _lock = st.lock()?;
                let mut q = st.load(QUEUE)?;
                if mode == "queue-clear" {
                    q = jobs::cleared(q, now());
                    st.save(QUEUE, &q)?;
                    println!("Cleared Jarvis Line queue.")
                } else {
                    let jobs = q["jobs"].as_array().map(Vec::as_slice).unwrap_or(&[]);
                    println!("Jarvis Line queue\njobs: {}", jobs.len());
                    for j in jobs {
                        println!(
                            "- {} {} {}",
                            jarvis_line_native::queue::display_field(jobs::field(j, "phase")),
                            jarvis_line_native::queue::display_field(jobs::field(j, "message_id")),
                            jarvis_line_native::queue::display_field(jobs::field(j, "jarvis_line"))
                        )
                    }
                }
                Ok(())
            }
            _ => {
                let limit = if mode == "notify" { 1024 * 1024 } else { 65536 };
                let mut b = Vec::new();
                if let ["notify", v] | ["watcher", "--notify", v] = a.as_slice() {
                    if v.len() > limit {
                        return Ok(());
                    }
                    b.extend_from_slice(v.as_bytes())
                } else {
                    io::stdin()
                        .lock()
                        .take(limit as u64 + 1)
                        .read_to_end(&mut b)?;
                }
                if b.len() > limit {
                    return Ok(());
                }
                let Ok(v) = serde_json::from_slice(&b) else {
                    return Ok(());
                };
                if mode == "notify" {
                    events::notify(&st, bin, &v)
                } else {
                    events::permission(&st, bin, &v)
                }
            }
        }
    })();
    Some(match res {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) if plugin_event.is_some() => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Windows runtime: {}", e.kind());
            ExitCode::from(if e.kind() == ErrorKind::InvalidInput {
                2
            } else {
                1
            })
        }
    })
}

#[test]
fn runtime_rotation_bounds_metadata_and_refuses_linked_files() {
    let tmp = tempfile::tempdir().unwrap();
    let log = tmp.path().join("jarvis_line_watcher.log");
    let trace = tmp.path().join("jarvis_line_trace.jsonl");
    let previous = tmp.path().join("jarvis_line_watcher.log.1");
    fs::write(&log, b"old\n".repeat(512 * 1024)).unwrap();
    append_log(&log, "next\n").unwrap();
    assert_eq!(fs::metadata(&previous).unwrap().len(), 2 * 1024 * 1024);
    assert_eq!(fs::read(&log).unwrap(), b"next\n");
    fs::write(&trace, b"old\n".repeat(64 * 1024)).unwrap();
    append_log(&trace, "new\n").unwrap();
    let lines = fs::read(&trace).unwrap();
    assert!(lines.starts_with(b"old\n") && lines.ends_with(b"new\n"));
    assert!(lines.len() <= 128 * 1024 + 4);
    fs::hard_link(&trace, tmp.path().join("another")).unwrap();
    assert!(append_log(&trace, "must not write\n").is_err());
    assert_eq!(fs::read(&trace).unwrap(), lines);
}
