//! Non-recursive maintenance of allowlisted artifacts in private runtime directories.
use super::*;
use std::ffi::{CStr, CString};
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, IntoRawFd};
use std::os::unix::fs::MetadataExt;

const TYPES: [&str; 4] = [
    "generated_audio",
    "rotated_logs",
    "runtime_temp",
    "stale_locks",
];
const STATE: &str = ".jarvis_line_cleanup_state.json";

pub(crate) fn cleanup_state() -> Result<Value> {
    files::read(files::RUNTIME, STATE)?
        .map(bounded)
        .transpose()
        .map(Option::unwrap_or_default)
}
const COUNTS: [&str; 6] = [
    "eligible_files",
    "eligible_bytes",
    "removed_files",
    "removed_bytes",
    "skipped_files",
    "error_count",
];
fn scan_dir(dir: &File, mut visit: impl FnMut(&CStr) -> Result<()>) -> Result<()> {
    let fd = dir.try_clone()?.into_raw_fd();
    let dp = unsafe { libc::fdopendir(fd) };
    if dp.is_null() {
        let e = io::Error::last_os_error();
        unsafe {
            libc::close(fd);
        }
        return Err(e);
    }
    let result = (|| {
        loop {
            let e = unsafe { libc::readdir(dp) };
            if e.is_null() {
                break;
            }
            let name = unsafe { CStr::from_ptr((*e).d_name.as_ptr()) };
            if !matches!(name.to_bytes(), b"." | b"..") {
                visit(name)?;
            }
        }
        Ok(())
    })();
    unsafe {
        libc::closedir(dp);
    }
    result
}
fn stat(d: &File, name: &CStr) -> Result<libc::stat> {
    let mut info = std::mem::MaybeUninit::uninit();
    if unsafe {
        libc::fstatat(
            d.as_raw_fd(),
            name.as_ptr(),
            info.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    } < 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { info.assume_init() })
}
fn bounded(f: File) -> Result<Value> {
    let mut data = vec![];
    f.take(4097).read_to_end(&mut data)?;
    if data.len() > 4096 {
        return Ok(Value::Null);
    }
    Ok(serde_json::from_slice(&data).unwrap_or_default())
}
fn abandoned(d: &File, name: &CStr, now: i64) -> Result<bool> {
    let lock = files::open_at(d, name, libc::O_RDONLY | libc::O_DIRECTORY)?;
    let mut owner_only = true;
    let mut count = 0;
    scan_dir(&lock, |n| {
        count += 1;
        owner_only &= n == c"owner.json";
        Ok(())
    })?;
    if count != 1 || !owner_only {
        return Ok(false);
    }
    let info = stat(&lock, c"owner.json")?;
    if info.st_mode & libc::S_IFMT != libc::S_IFREG || info.st_size > 4096 {
        return Ok(false);
    }
    let f = files::open_at(&lock, c"owner.json", libc::O_RDONLY)?;
    if !f.metadata()?.is_file() {
        return Ok(false);
    }
    let rec = bounded(f)?;
    if rec.as_object().is_none_or(|o| o.len() != 2) {
        return Ok(false);
    }
    let Some(pid) = rec["pid"]
        .as_i64()
        .and_then(|p| i32::try_from(p).ok())
        .filter(|&p| p > 0)
    else {
        return Ok(false);
    };
    if !rec["created_ts"]
        .as_i64()
        .is_some_and(|t| t > 0 && t < now - 3600)
    {
        return Ok(false);
    }
    Ok(unsafe { libc::kill(pid, 0) } < 0
        && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH))
}
fn candidate(name: &str, generated: bool) -> Option<(usize, i64)> {
    if generated {
        return (name.starts_with("kokoro_") || name.starts_with("jarvis_line_"))
            .then_some((0, 600));
    }
    if matches!(
        name,
        "jarvis_line_watcher.log.1" | "jarvis_line_audio_worker.log.1"
    ) {
        return Some((1, 7 * 86400));
    }
    if matches!(
        name,
        ".jarvis_line.lock.d" | ".jarvis_line_audio.lock.d" | ".jarvis_line_trace.lock.d"
    ) {
        return Some((3, 3600));
    }
    jarvis_line_native::paths::runtime_write(name).then_some((2, 3600))
}
fn bytes(mut n: f64) -> String {
    for unit in ["B", "KB", "MB", "GB", "TB"] {
        if n < 1024. || unit == "TB" {
            return if unit == "B" {
                format!("{n:.0} B")
            } else {
                format!("{n:.1} {unit}")
            };
        }
        n /= 1024.;
    }
    unreachable!()
}
fn timestamp(ts: Option<i64>) -> String {
    let Some(ts) = ts else { return "never".into() };
    let mut t = std::mem::MaybeUninit::uninit();
    if unsafe { libc::gmtime_r(&ts, t.as_mut_ptr()) }.is_null() {
        return "unknown".into();
    }
    let t = unsafe { t.assume_init() };
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        i64::from(t.tm_year) + 1900,
        t.tm_mon + 1,
        t.tm_mday,
        t.tm_hour,
        t.tm_min,
        t.tm_sec
    )
}
const LOCK: &CStr = c".jarvis_line_cleanup.lock.d";
struct Lock {
    hooks: File,
    dir: File,
    owner: File,
}
impl Lock {
    fn acquire(now: i64) -> Result<Option<Self>> {
        let hooks = files::directory(files::RUNTIME, true)?;
        if unsafe { libc::mkdirat(hooks.as_raw_fd(), LOCK.as_ptr(), 0o700) } < 0 {
            let e = io::Error::last_os_error();
            if e.kind() != io::ErrorKind::AlreadyExists {
                return Err(e);
            }
            if abandoned(&hooks, LOCK, now)? {
                return Err(io::Error::other("abandoned cleanup lock"));
            }
            return Ok(None);
        }
        let dir = files::open_at(&hooks, LOCK, libc::O_DIRECTORY)?;
        let owner = match files::open_at(
            &dir,
            c"owner.json",
            libc::O_CREAT | libc::O_EXCL | libc::O_WRONLY,
        ) {
            Ok(f) => f,
            Err(e) => {
                if same(&dir.metadata()?, &stat(&hooks, LOCK)?) {
                    unsafe {
                        libc::unlinkat(hooks.as_raw_fd(), LOCK.as_ptr(), libc::AT_REMOVEDIR);
                    }
                }
                return Err(e);
            }
        };
        let mut lock = Self { hooks, dir, owner };
        writeln!(
            lock.owner,
            "{}",
            json!({"pid":std::process::id(),"created_ts":now})
        )?;
        lock.owner.sync_all()?;
        Ok(Some(lock))
    }
}
fn same(meta: &std::fs::Metadata, s: &libc::stat) -> bool {
    i128::from(meta.dev()) == i128::from(s.st_dev) && i128::from(meta.ino()) == i128::from(s.st_ino)
}
impl Drop for Lock {
    fn drop(&mut self) {
        let release = || -> Result<()> {
            if !same(&self.dir.metadata()?, &stat(&self.hooks, LOCK)?)
                || !same(&self.owner.metadata()?, &stat(&self.dir, c"owner.json")?)
            {
                return Ok(());
            }
            if unsafe { libc::unlinkat(self.dir.as_raw_fd(), c"owner.json".as_ptr(), 0) } == 0
                && same(&self.dir.metadata()?, &stat(&self.hooks, LOCK)?)
            {
                unsafe {
                    libc::unlinkat(self.hooks.as_raw_fd(), LOCK.as_ptr(), libc::AT_REMOVEDIR);
                }
            }
            Ok(())
        };
        let _ = release();
    }
}
fn move_exclusive(d: &File, from: &CStr, to: &CStr) -> Result<()> {
    #[cfg(target_os = "macos")]
    let n = unsafe {
        libc::renameatx_np(
            d.as_raw_fd(),
            from.as_ptr(),
            d.as_raw_fd(),
            to.as_ptr(),
            libc::RENAME_EXCL,
        )
    };
    #[cfg(target_os = "linux")]
    let n = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            d.as_raw_fd(),
            from.as_ptr(),
            d.as_raw_fd(),
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    return Err(io::Error::other("exclusive rename unavailable"));
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    if n < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}
fn remove_file(d: &File, name: &CStr, orig: &libc::stat) -> Result<()> {
    // Claim first; re-check the claimed inode before unlinking a name which may
    // have been replaced during the scan. Never overwrite a new name on rollback.
    let tmp = CString::new(format!(
        ".jl-cleanup-{}-{}.claim",
        std::process::id(),
        orig.st_ino
    ))?;
    move_exclusive(d, name, &tmp)?;
    let removed = (|| {
        let v = stat(d, &tmp)?;
        if v.st_dev != orig.st_dev
            || v.st_ino != orig.st_ino
            || v.st_mode != orig.st_mode
            || v.st_uid != orig.st_uid
            || v.st_nlink != 1
            || v.st_size != orig.st_size
            || v.st_mtime != orig.st_mtime
            || v.st_mtime_nsec != orig.st_mtime_nsec
        {
            return Err(io::Error::other("changed candidate"));
        }
        if unsafe { libc::unlinkat(d.as_raw_fd(), tmp.as_ptr(), 0) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    })();
    if removed.is_err() {
        move_exclusive(d, &tmp, name)?;
    }
    removed
}
pub(super) fn run(args: &[OsString]) -> Result<u8> {
    let a = Args::parse(args, &["--json"], &[])?;
    let delete = match a.pos.as_slice() {
        ["status"] => false,
        ["run"] => true,
        _ => return Err(invalid("expected status or run")),
    };
    let mut counts = [[0u64; 6]; 4];
    let mut errors = vec![];
    let now = files::now_ms() / 1000;
    let mut op_errors = 0;
    let lock = if delete {
        match Lock::acquire(now) {
            Ok(v) => v,
            Err(_) => {
                op_errors += 1;
                errors.push(json!({"category":"cleanup","name":".jarvis_line_cleanup.lock.d"}));
                None
            }
        }
    } else {
        None
    };
    let busy = delete && lock.is_none() && op_errors == 0;
    use crate::location::{Area, Dirs};
    let native = Dirs::current()
        .and_then(|d| d.native())
        .map_err(io::Error::other)?;
    let locations = if native {
        [Area::Runtime, Area::Logs]
    } else {
        [Area::OldAudio, Area::Legacy]
    };
    for path in locations {
        let generated = path == Area::OldAudio;
        if delete && lock.is_none() {
            break;
        }
        let result = files::dir(path).and_then(|d| {
            scan_dir(&d, |name| {
                let Some((k, age)) = name.to_str().ok().and_then(|s| candidate(s, generated))
                else {
                    return Ok(());
                };
                if native && k != 2 && ((path == Area::Logs) != (k == 1)) {
                    return Ok(());
                }
                let outcome = (|| {
                    let m = stat(&d, name)?;
                    let expected = if k == 3 { libc::S_IFDIR } else { libc::S_IFREG };
                    if generated
                        || (k == 2 && m.st_mode & 0o7777 != 0o600)
                        || m.st_mode & libc::S_IFMT != expected
                        || m.st_uid != unsafe { libc::geteuid() }
                        || (k != 3 && (m.st_nlink != 1 || m.st_mode & 0o022 != 0))
                    {
                        counts[k][4] += 1;
                        return Ok(());
                    }
                    if now.saturating_sub(m.st_mtime) <= age
                        || (k == 3 && !abandoned(&d, name, now)?)
                    {
                        return Ok(());
                    }
                    counts[k][0] += 1;
                    if k != 3 {
                        counts[k][1] = counts[k][1].saturating_add(m.st_size.max(0) as u64);
                    }
                    if delete {
                        if k == 3 {
                            return Err(io::Error::other("stale owner requires recovery"));
                        }
                        remove_file(&d, name, &m)?;
                        counts[k][2] += 1;
                        counts[k][3] = counts[k][3].saturating_add(m.st_size.max(0) as u64);
                    }
                    Ok::<_, io::Error>(())
                })();
                if let Err(e) = outcome {
                    if e.kind() == io::ErrorKind::NotFound {
                        counts[k][4] += 1
                    } else {
                        counts[k][5] += 1;
                        if errors.len() < 50 {
                            errors.push(json!({"category":TYPES[k],"name":"unreadable entry"}));
                        }
                    }
                }
                Ok(())
            })
        });
        if let Err(e) = result {
            if e.kind() != io::ErrorKind::NotFound {
                for &k in if generated { &[0][..] } else { &[1, 2, 3][..] } {
                    counts[k][5] += 1;
                    if errors.len() < 50 {
                        errors.push(json!({"category":TYPES[k],"name":if generated{"generated"}else{"hooks"}}));
                    }
                }
            }
        }
    }
    if !delete || lock.is_some() {
        match crate::location::scratch::sweep(
            &crate::location::active_path(Area::Runtime).map_err(io::Error::other)?,
            delete,
        ) {
            Ok((n, size)) => {
                counts[0][0] += n;
                counts[0][1] = counts[0][1].saturating_add(size);
                if delete {
                    counts[0][2] += n;
                    counts[0][3] = counts[0][3].saturating_add(size)
                }
            }
            Err(_) => {
                counts[0][5] += 1;
                errors.push(json!({"category":"generated_audio","name":"private jobs"}));
            }
        }
    }
    let prev = cleanup_state().unwrap_or_default();
    let mut ts = prev["last_success_ts"].as_i64().filter(|v| *v > 0);
    if let Some(lock) = lock.as_ref().filter(|_| counts.iter().all(|c| c[5] == 0)) {
        let state = json!({"last_attempt_ts":prev["last_attempt_ts"].as_u64().unwrap_or(0),"last_success_ts":now});
        if files::replace(&lock.hooks, STATE, &serde_json::to_vec(&state)?).is_ok() {
            ts = Some(now)
        } else {
            op_errors += 1;
            errors.push(json!({"category":"cleanup","name":STATE}));
        }
    }
    let mode = if delete { "run" } else { "status" };
    let mut r = json!({"mode":mode,"categories":{},"errors":errors,"already_running":busy,"last_success_at":ts});
    for (j, field) in COUNTS.iter().enumerate() {
        r[*field] = json!(counts.iter().fold(0u64, |t, c| t.saturating_add(c[j])));
        for (i, name) in TYPES.iter().enumerate() {
            r["categories"][*name][*field] = json!(counts[i][j]);
        }
    }
    r["error_count"] = json!(r["error_count"].as_u64().unwrap_or(0) + op_errors);
    if a.flag("--json") {
        println!("{r}");
    } else {
        println!("Jarvis Line cleanup {mode}");
        if busy {
            println!("Cleanup already running; no action taken.");
        } else {
            println!(
                "Eligible: {} files\nReclaimable: {}",
                r["eligible_files"],
                bytes(r["eligible_bytes"].as_f64().unwrap_or(0.))
            );
            if delete {
                println!(
                    "Removed: {} files\nReclaimed: {}",
                    r["removed_files"],
                    bytes(r["removed_bytes"].as_f64().unwrap_or(0.))
                );
            }
            println!(
                "Skipped: {} files\nErrors: {}",
                r["skipped_files"], r["error_count"]
            );
        }
        for e in errors {
            println!(
                "Error: {}/{}",
                e["category"].as_str().unwrap_or("cleanup"),
                e["name"].as_str().unwrap_or("unknown")
            );
        }
        println!("Last successful cleanup: {}", timestamp(ts));
    }
    Ok(if r["error_count"] == 0 { 0 } else { 1 })
}
