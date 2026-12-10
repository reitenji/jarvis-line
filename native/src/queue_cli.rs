use serde_json::Value;
use std::env;
use std::ffi::{CStr, CString, OsString};
use std::fs::{File, OpenOptions};
use std::io::{self, BufReader, ErrorKind, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

const QUEUE: &CStr = c"jarvis_line_audio_queue.json";
const LOCK: &CStr = c".jarvis_line.lock";
const DIR: libc::c_int = libc::O_RDONLY | libc::O_DIRECTORY;

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, message)
}

pub(crate) fn open_at(dir: &File, name: &CStr, flags: libc::c_int) -> io::Result<File> {
    let flags = flags | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY;
    let fd = unsafe { libc::openat(dir.as_raw_fd(), name.as_ptr(), flags, 0o600 as libc::c_uint) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { File::from_raw_fd(fd) })
}

fn hooks_dir(create: bool) -> io::Result<File> {
    let home = env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| invalid("HOME must be an absolute directory"))?;
    let mut dir = OpenOptions::new()
        .read(true)
        .custom_flags(DIR | libc::O_NOFOLLOW)
        .open(home)?;
    for name in [c".codex", c"hooks"] {
        dir = match open_at(&dir, name, DIR) {
            Err(e) if create && e.kind() == ErrorKind::NotFound => {
                if unsafe { libc::mkdirat(dir.as_raw_fd(), name.as_ptr(), 0o700) } < 0 {
                    let e = io::Error::last_os_error();
                    if e.kind() != ErrorKind::AlreadyExists {
                        return Err(e);
                    }
                }
                open_at(&dir, name, DIR)?
            }
            result => result?,
        };
        let meta = dir.metadata()?;
        if meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o022 != 0 {
            return Err(invalid("unsafe queue directory ownership or permissions"));
        }
    }
    Ok(dir)
}

fn regular(dir: &File, name: &CStr, flags: libc::c_int) -> io::Result<File> {
    let file = open_at(dir, name, flags)?;
    let meta = file.metadata()?;
    // A lock-free reader may already hold the old, now-unlinked queue inode.
    if !meta.is_file()
        || meta.nlink() > 1
        || (name == LOCK && meta.nlink() == 0)
        || meta.uid() != unsafe { libc::geteuid() }
    {
        return Err(invalid("expected an owned regular queue or lock file"));
    }
    Ok(file)
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

fn display_field(v: &Value) -> io::Result<String> {
    Ok(match v {
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => jarvis_line_native::queue::display_field(s),
        _ => return Err(invalid("expected a scalar queue job field")),
    })
}

fn status() -> io::Result<()> {
    let file = hooks_dir(false).and_then(|d| regular(&d, QUEUE, libc::O_RDONLY));
    let queue = match file {
        Ok(file) => serde_json::from_reader::<_, Value>(BufReader::new(file)).ok(),
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::PermissionDenied) => None,
        Err(e) => return Err(e),
    };
    let jobs = match &queue {
        Some(q) => q
            .as_object()
            .ok_or_else(|| invalid("expected a queue object"))?
            .get("jobs"),
        None => None,
    };
    let jobs = match jobs.filter(|v| truthy(v)) {
        None => &[][..],
        Some(v) => v
            .as_array()
            .ok_or_else(|| invalid("expected an array of jobs"))?
            .as_slice(),
    };
    let mut out = io::stdout().lock();
    writeln!(out, "Jarvis Line queue\njobs: {}", jobs.len())?;
    for job in jobs {
        if !job.is_object() {
            return Err(invalid("expected a queue job object"));
        }
        let line = &job["jarvis_line"];
        let line = if truthy(line) {
            display_field(line)?
        } else {
            String::new()
        };
        writeln!(
            out,
            "- {} {} {}",
            display_field(&job["phase"])?,
            display_field(&job["message_id"])?,
            line
        )?;
    }
    Ok(())
}

fn replace_queue(dir: &File) -> io::Result<()> {
    let mut empty = serde_json::json!({});
    match regular(dir, QUEUE, libc::O_RDONLY) {
        Ok(f) => {
            let mut bytes = Vec::new();
            f.take(16 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
            if bytes.len() > 16 * 1024 * 1024 {
                return Err(invalid("oversized queue"));
            }
            if let Ok(Value::Object(mut queue)) = serde_json::from_slice(&bytes) {
                for key in ["watch_handoff", "attention_cancellations"] {
                    if let Some(value) = queue.remove(key) {
                        empty[key] = value;
                    }
                }
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => (),
        Err(e) => return Err(e),
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?;
    let name = CString::new(format!(
        ".jarvis_line_audio_queue.json.{}.{}.tmp",
        std::process::id(),
        now.as_nanos()
    ))
    .unwrap();
    let mut tmp = open_at(dir, &name, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL)?;
    let fd = dir.as_raw_fd();
    let result = (|| {
        empty["jobs"] = serde_json::json!([]);
        empty["updated_ts_ms"] = serde_json::json!(now.as_millis());
        serde_json::to_writer_pretty(&mut tmp, &empty)?;
        tmp.write_all(b"\n")?;
        tmp.sync_all()?;
        if unsafe { libc::renameat(fd, name.as_ptr(), fd, QUEUE.as_ptr()) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    })();
    if result.is_err() {
        unsafe {
            libc::unlinkat(fd, name.as_ptr(), 0);
        }
    }
    result
}

fn clear() -> io::Result<ExitCode> {
    let dir = hooks_dir(true)?;
    // Keep this inode (and fd) for the whole atomic replacement, like Python's
    // flock context manager. Closing it releases the lock; never unlink it.
    let lock = regular(&dir, LOCK, libc::O_RDWR | libc::O_CREAT | libc::O_APPEND)?;
    loop {
        if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
            break;
        }
        let e = io::Error::last_os_error();
        if e.kind() == ErrorKind::WouldBlock {
            writeln!(io::stderr().lock(), "The runtime queue is busy; try again.")?;
            return Ok(ExitCode::FAILURE);
        }
        if e.kind() != ErrorKind::Interrupted {
            return Err(e);
        }
    }
    replace_queue(&dir)?;
    drop(lock);
    writeln!(io::stdout().lock(), "Cleared Jarvis Line queue.")?;
    Ok(ExitCode::SUCCESS)
}

/// Arguments after `queue`; all other forms belong to the existing CLI parser.
pub fn run(args: &[OsString]) -> Option<ExitCode> {
    let [subcommand] = args else { return None };
    let result = match subcommand.to_str()? {
        "status" => status().map(|_| ExitCode::SUCCESS),
        "clear" => clear(),
        _ => return None,
    };
    Some(match result {
        Ok(code) => code,
        Err(e) => {
            eprintln!("Jarvis Line queue: {e}");
            ExitCode::FAILURE
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaves_help_and_nonstandard_forms_to_the_launcher() {
        for args in [
            &[][..],
            &["--help"],
            &["clear", "--help"],
            &["status", "extra"],
            &["peek"],
        ] {
            assert!(run(&args.iter().map(OsString::from).collect::<Vec<_>>()).is_none());
        }
    }
}
