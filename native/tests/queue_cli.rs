#![cfg(unix)]
mod support;
use serde_json::{json, Value};
use std::{
    fs::{self, File},
    io::{self, Read},
    os::unix::{
        fs::{symlink, MetadataExt},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Command, Output},
    time::{SystemTime, UNIX_EPOCH},
};

struct Queue {
    home: tempfile::TempDir,
    path: PathBuf,
    lock: PathBuf,
}
impl Queue {
    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join(".codex/hooks");
        Self {
            home,
            path: dir.join("jarvis_line_audio_queue.json"),
            lock: dir.join(".jarvis_line.lock"),
        }
    }
    fn dir(&self) -> &Path {
        self.path.parent().unwrap()
    }
    fn command(&self, op: &str) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_jarvis-line"));
        c.env_clear()
            .env("HOME", self.home.path())
            .env("PATH", "")
            .env("CODEX_HOME", self.home.path().join("decoy"))
            .args(["queue", op]);
        c
    }
    fn run(&self, op: &str) -> Output {
        self.command(op).output().unwrap()
    }
    fn write(&self, value: Value) {
        fs::create_dir_all(self.dir()).unwrap();
        fs::write(&self.path, value.to_string()).unwrap();
    }
}

fn output(o: Output, code: i32, stdout: &str, stderr: &str) {
    assert_eq!(o.status.code(), Some(code), "{o:?}");
    assert_eq!(String::from_utf8(o.stdout).unwrap(), stdout);
    assert_eq!(String::from_utf8(o.stderr).unwrap(), stderr);
}
const CLEARED: &str = "Cleared Jarvis Line queue.\n";

#[test]
fn status_keeps_each_job_on_one_inert_line() {
    let q = Queue::new();
    q.write(json!({"jobs":[{"phase":"fi\nnal","message_id":"id\t1","jarvis_line":"café\u{202e}end\u{0085}"}]}));
    let out = q.run("status");
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert_eq!(stdout.lines().count(), 3);
    assert!(stdout.contains("café"));
    assert!(!stdout.contains(['\t', '\u{202e}', '\u{0085}']));
}

#[test]
fn status_formats_jobs_without_creating_or_changing_state() {
    let q = Queue::new();
    let empty = "Jarvis Line queue\njobs: 0\n";
    output(q.run("status"), 0, empty, "");
    assert!(!q.home.path().join(".codex").exists());
    let pair = "\u{fc}\u{1f305}";
    q.write(
        json!({"jobs":[{"phase":"final","message_id":"id 1","jarvis_line":pair.repeat(41)},
        {"jarvis_line":null},{"phase":"attention","message_id":42,"jarvis_line":false}]}),
    );
    let before = fs::read(&q.path).unwrap();
    output(
        q.run("status"),
        0,
        &format!(
            "Jarvis Line queue\njobs: 3\n- final id 1 {}\n- None None \n- attention 42 \n",
            pair.repeat(40)
        ),
        "",
    );
    assert_eq!(fs::read(&q.path).unwrap(), before);
    assert!(!q.lock.exists());
    fs::write(&q.path, b"{bad").unwrap();
    output(q.run("status"), 0, empty, "");
    assert!(!q.home.path().join("decoy").exists());
}

#[test]
fn clear_uses_a_stable_nonblocking_lock_and_atomically_replaces_the_queue() {
    let mut q = Queue::new();
    let runtime = support::layout(q.home.path()).runtime;
    q.path = runtime.join("jarvis_line_audio_queue.json");
    q.lock = runtime.join(".jarvis_line.lock");
    // Verify that private modes do not depend on a restrictive caller umask.
    let mut c = q.command("clear");
    unsafe {
        c.pre_exec(|| {
            libc::umask(0);
            Ok(())
        });
    }
    output(c.output().unwrap(), 0, CLEARED, "");
    assert_eq!(q.lock.metadata().unwrap().mode() & 0o777, 0o600);
    assert_eq!(q.path.metadata().unwrap().mode() & 0o777, 0o600);
    let cancelled =
        json!({"claimed":SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis()});
    let claim = json!([cancelled["claimed"], "e0ff32dac83d15acc3324ffa9ec94aa2"]);
    q.write(json!({"jobs":[{"phase":"final"}],"obsolete_key":true,"watch_handoff":{"offset":123},"attention_cancellations":cancelled,
        "recent_claims":[claim,[1,"e0ff32dac83d15acc3324ffa9ec94aa2"],[cancelled["claimed"],"private"]]}));
    let lock = File::open(&q.lock).unwrap();
    lock.try_lock().unwrap();
    let mut old = File::open(&q.path).unwrap();
    let original = fs::read(&q.path).unwrap();
    output(
        q.run("clear"),
        1,
        "",
        "The runtime queue is busy; try again.\n",
    );
    output(
        q.run("status"),
        0,
        "Jarvis Line queue\njobs: 1\n- final None \n",
        "",
    );
    assert_eq!(fs::read(&q.path).unwrap(), original);
    lock.unlock().unwrap();
    let now = || {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64
    };
    let start = now();
    output(q.run("clear"), 0, CLEARED, "");
    let bytes = fs::read(&q.path).unwrap();
    let value: Value = serde_json::from_slice(&bytes).unwrap();
    let ts = value["updated_ts_ms"].as_u64().unwrap();
    assert!((start..=now()).contains(&ts));
    let expected = json!({"jobs":[],"updated_ts_ms":ts,"watch_handoff":{"offset":123},"attention_cancellations":cancelled,"recent_claims":[claim]});
    assert_eq!(
        bytes,
        format!("{}\n", serde_json::to_string_pretty(&expected).unwrap()).as_bytes()
    );
    let mut retained = Vec::new();
    old.read_to_end(&mut retained).unwrap();
    assert_eq!(retained, original);
    assert_ne!(
        old.metadata().unwrap().ino(),
        q.path.metadata().unwrap().ino()
    );
    assert_eq!(
        lock.metadata().unwrap().ino(),
        q.lock.metadata().unwrap().ino()
    );
    assert_eq!(fs::read_dir(q.dir()).unwrap().count(), 2);
}

#[test]
fn refuses_redirected_queue_lock_and_directories() {
    let q = Queue::new();
    fs::create_dir_all(q.dir()).unwrap();
    let target = q.home.path().join("outside");
    let original = br#"{"jobs":[{"jarvis_line":"not for display"}]}"#;
    fs::write(&target, original).unwrap();
    for path in [&q.path, &q.lock] {
        symlink(&target, path).unwrap();
        assert_eq!(q.run("clear").status.code(), Some(1));
        assert!(path.is_symlink());
        assert!(!String::from_utf8(q.run("status").stdout)
            .unwrap()
            .contains("not for display"));
        assert_eq!(fs::read(&target).unwrap(), original);
        fs::remove_file(path).unwrap();
        if q.lock.exists() {
            fs::remove_file(&q.lock).unwrap();
        }
    }
    fs::hard_link(&target, &q.path).unwrap();
    assert_eq!(q.run("clear").status.code(), Some(1));
    assert_eq!(
        q.path.metadata().unwrap().ino(),
        target.metadata().unwrap().ino()
    );
    assert!(!String::from_utf8(q.run("status").stdout)
        .unwrap()
        .contains("not for display"));
    fs::remove_file(&q.path).unwrap();
    assert!(Command::new("mkfifo")
        .arg(&q.path)
        .status()
        .unwrap()
        .success());
    for op in ["status", "clear"] {
        assert_eq!(q.run(op).status.code(), Some(1));
    }
    fs::remove_file(&q.path).unwrap();
    fs::remove_file(&q.lock).unwrap();
    let outside = q.home.path().join("outside-dir");
    fs::create_dir(&outside).unwrap();
    for path in [q.dir(), q.dir().parent().unwrap()] {
        fs::remove_dir(path).unwrap();
        symlink(&outside, path).unwrap();
        assert_eq!(q.run("clear").status.code(), Some(1));
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
        fs::remove_file(path).unwrap();
    }
}

#[test]
fn failed_write_keeps_original_and_releases_lock() {
    let q = Queue::new();
    q.write(json!({"jobs":[{"phase":"keep"}]}));
    let original = fs::read(&q.path).unwrap();
    let mut c = q.command("clear");
    unsafe {
        c.pre_exec(|| {
            let limit = libc::rlimit {
                rlim_cur: 1,
                rlim_max: 1,
            };
            if libc::setrlimit(libc::RLIMIT_FSIZE, &limit) != 0
                || libc::signal(libc::SIGXFSZ, libc::SIG_IGN) == libc::SIG_ERR
            {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let o = c.output().unwrap();
    assert_eq!(o.status.code(), Some(1), "{o:?}");
    assert!(o.stdout.is_empty() && !String::from_utf8_lossy(&o.stderr).contains("busy"));
    assert_eq!(fs::read(&q.path).unwrap(), original);
    assert_eq!(fs::read_dir(q.dir()).unwrap().count(), 2);
    File::open(q.lock).unwrap().try_lock().unwrap();
}
