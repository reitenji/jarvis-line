#![cfg(unix)]

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    os::unix::fs::symlink,
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant, UNIX_EPOCH},
};

const PRIVATE: &str = "private-fixture-marker";
struct Fixture {
    home: tempfile::TempDir,
    hooks: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let hooks = home.path().join(".codex/hooks");
        fs::create_dir_all(&hooks).unwrap();
        Self { home, hooks }
    }
    fn command(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_jarvis-line"));
        cmd.env_clear()
            .env("HOME", self.home.path())
            .env("PATH", "")
            .current_dir(self.home.path());
        cmd
    }
    fn run(&self, args: &[&str], code: i32) -> String {
        let out = self.command().args(args).output().unwrap();
        assert!(!String::from_utf8_lossy(&out.stderr).contains(PRIVATE));
        let stdout = String::from_utf8(out.stdout).unwrap();
        assert!(!stdout.contains(PRIVATE));
        assert_eq!(out.status.code(), Some(code), "{args:?}");
        stdout
    }
    fn write(&self, name: &str, data: Value) {
        fs::write(self.hooks.join(name), data.to_string()).unwrap();
    }
}

#[test]
fn desktop_maintenance_reads_the_clock_without_scanning_or_changing_files() {
    let f = Fixture::new();
    let schedule = || -> Value {
        serde_json::from_str(&f.run(&["maintenance", "status", "--json"], 0)).unwrap()
    };
    let idle = json!({"cleanup_due":false,"update_due":false});
    assert_eq!(schedule(), idle);
    let config = "jarvis_line_config.json";
    let state = ".jarvis_line_cleanup_state.json";
    let now = std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    f.write(
        config,
        json!({"tts":"system", "cleanup_interval_hours":168, "last_update_check_ts":now,
        "command_env":{"TOKEN":PRIVATE}}),
    );
    f.write(state, json!({"last_success_ts":now - 48 * 3600}));
    // Any attempt to inventory the generated folder would hit an unsafe link.
    symlink(&f.hooks, f.home.path().join(".jarvis-line")).unwrap();
    assert_eq!(schedule(), idle);
    f.write(config, json!({"tts":"system","update_check_enabled":false}));
    assert_eq!(schedule(), json!({"cleanup_due":true,"update_due":false}));
    f.write(config, json!({"tts":"system","cleanup_enabled":false}));
    assert_eq!(
        schedule(),
        json!({"cleanup_due":false,"update_due":true,"official_release":true})
    );
    f.write(
        config,
        json!({"tts":"system","update_git_repo":"https://example.org/repo.git"}),
    );
    assert_eq!(
        schedule(),
        json!({"cleanup_due":true,"update_due":true,"official_release":false})
    );
    f.write(
        config,
        json!({"tts":"system","cleanup_enabled":false,"update_check_enabled":false}),
    );
    assert_eq!(schedule(), idle);
    assert_eq!(fs::read_dir(&f.hooks).unwrap().count(), 2);
    assert!(!f.home.path().join("Library").exists());
}

#[test]
fn reports_and_snapshots_only_disclose_allowlisted_fields() {
    let f = Fixture::new();
    f.write(
        "jarvis_line_config.json",
        json!({"speak_mode":PRIVATE,"tts":PRIVATE,"command":[PRIVATE]}),
    );
    f.write(
        "jarvis_line_audio_queue.json",
        json!({"jobs":[{"phase":PRIVATE,"jarvis_line":PRIVATE},{"phase":"final"}]}),
    );
    let mid = "4a".repeat(10);
    f.write(
        "jarvis_line_trace.jsonl",
        json!({"event":"failed","message_id":mid,"ts_ms":123,"text":PRIVATE}),
    );
    fs::write(
        f.hooks.join("jarvis_line_watcher.log"),
        format!("1 job-done duration_ms=21 phase=final line={PRIVATE}\n2 {PRIVATE}\n"),
    )
    .unwrap();

    let snapshot: Value =
        serde_json::from_str(&f.run(&["diagnostics", "snapshot", "--json"], 0)).unwrap();
    assert_eq!(
        snapshot["queue"]["phase_counts"],
        json!({"final":1,"unknown":1})
    );
    assert_eq!(
        snapshot["deliveries"][0]["message_id"],
        &hex::encode(Sha256::digest(mid.as_bytes()))[..12]
    );
    assert!(!snapshot.to_string().contains(&mid));

    let report = f.run(&["support-report", "--full"], 0);
    assert!(report.contains(r#""speak_mode": "default/other""#));
    assert!(report.contains(r#""selected_tts": "unknown""#));
    assert!(report.contains(r#""other": 1"#) && report.contains(r#""final": 1"#));
    assert!(report.contains("1 job-done\n[details omitted]"));
    assert!(!report.contains("duration_ms") && !report.contains(&mid));
    f.run(&["support-report", "--full", "--output", "report.md"], 0);
    assert_eq!(
        fs::read_to_string(f.home.path().join("report.md"))
            .unwrap()
            .trim_end(),
        report.trim_end()
    );
    f.write(
        "jarvis_line_config.json",
        json!({"speak_mode":"commentary_and_final"}),
    );
    assert!(f
        .run(&["support-report"], 0)
        .contains(r#""speak_mode": "commentary_and_final""#));
}

#[test]
fn cleanup_skips_unsafe_targets_and_respects_a_live_owner() {
    let f = Fixture::new();
    let outside = f.home.path().join("outside");
    // This fixture specifically exercises the pre-transition cleanup layout.
    f.write(
        ".jarvis_line_state.json",
        json!({"__runtime__":{"stopped":true}}),
    );
    let generated = f.home.path().join(".jarvis-line/tts/generated");
    fs::create_dir_all(&generated).unwrap();
    fs::write(&outside, PRIVATE).unwrap();
    let link = generated.join("kokoro_alias");
    symlink(&outside, &link).unwrap();
    let nested = generated.join("jarvis_line_directory");
    fs::create_dir(&nested).unwrap();
    fs::write(nested.join("keep"), PRIVATE).unwrap();
    let unrelated = f.hooks.join("another.log.1");
    let old = f.hooks.join("jarvis_line_audio_worker.log.1");
    for p in [&outside, &unrelated, &old] {
        let file = fs::File::options()
            .append(true)
            .create(true)
            .open(p)
            .unwrap();
        if p != &outside {
            (&file).write_all(b"old").unwrap();
        }
        file.set_modified(UNIX_EPOCH + Duration::from_secs(1))
            .unwrap();
    }
    let call = |action: &str| -> Value {
        serde_json::from_str(&f.run(&["cleanup", action, "--json"], 0)).unwrap()
    };
    let status = call("status");
    assert_eq!(status["eligible_files"], 1);
    assert_eq!(status["categories"]["generated_audio"]["skipped_files"], 2);
    assert_eq!(fs::read(&old).unwrap(), b"old");
    let lock = f.hooks.join(".jarvis_line_cleanup.lock.d");
    fs::create_dir(&lock).unwrap();
    let owner = lock.join("owner.json");
    let record = json!({"pid":std::process::id(),"created_ts":1}).to_string();
    fs::write(&owner, &record).unwrap();
    assert_eq!(call("run")["already_running"], true);
    assert_eq!(fs::read_to_string(&owner).unwrap(), record);
    assert!(old.exists());
    fs::remove_file(owner).unwrap();
    fs::remove_dir(&lock).unwrap();
    let done = call("run");
    assert_eq!(done["removed_files"], 1);
    assert_eq!(done["removed_bytes"], 3);
    assert!(!old.exists() && !lock.exists());
    assert_eq!(call("run")["removed_files"], 0);
    assert_eq!(fs::read_link(link).unwrap(), outside);
    assert_eq!(fs::read_to_string(outside).unwrap(), PRIVATE);
    assert_eq!(fs::read_to_string(nested.join("keep")).unwrap(), PRIVATE);
    assert_eq!(fs::read(unrelated).unwrap(), b"old");
}

#[test]
fn support_report_refuses_a_symlink_output_without_replacing_it() {
    let f = Fixture::new();
    let target = f.home.path().join("private-file");
    fs::write(&target, PRIVATE).unwrap();
    let link = f.home.path().join("report.md");
    symlink(&target, &link).unwrap();
    f.run(&["support-report", "--output", "report.md"], 1);
    assert_eq!(fs::read_link(link).unwrap(), target);
    assert_eq!(fs::read_to_string(target).unwrap(), PRIVATE);
}

#[test]
#[ignore = "local cold-process latency benchmark; not a CI timing gate"]
fn attention_hook_latency_and_privacy() {
    let f = Fixture::new();
    f.write(
        "jarvis_line_config.json",
        json!({"attention_enabled":true,"speech_enabled":true,
        "speak_mode":"final_only","line_language":"English","debug_content_logging":false}),
    );
    f.write(
        ".jarvis_line_state.json",
        json!({"__runtime__":{"stopped":true}}),
    );
    let payload = json!({"session_id":"benchmark-session","hook_event_name":"PermissionRequest",
        "tool_name":"exec_command","tool_input":{"command":format!("curl https://example.test/items?token={PRIVATE}")}}).to_string();
    let mut samples = Vec::new();
    for _ in 0..30 {
        let start = Instant::now();
        let mut child = f
            .command()
            .arg("permission-request")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(payload.as_bytes())
            .unwrap();
        while child.try_wait().unwrap().is_none() {
            if start.elapsed() >= Duration::from_secs(5) {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("permission hook timed out");
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        let out = child.wait_with_output().unwrap();
        samples.push(start.elapsed());
        assert!(out.status.success() && out.stdout.is_empty() && out.stderr.is_empty());
    }
    let state: Value =
        serde_json::from_slice(&fs::read(f.hooks.join(".jarvis_line_state.json")).unwrap())
            .unwrap();
    assert!(state.get("__audio_worker__").is_none());
    for entry in fs::read_dir(&f.hooks).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() {
            assert!(!String::from_utf8_lossy(&fs::read(path).unwrap()).contains(PRIVATE));
        }
    }
    samples.sort_unstable();
    let p95 = samples[28]; // nearest rank: ceil(0.95 * 30)
    eprintln!(
        "runs=30 median={:?} p95={p95:?}",
        (samples[14] + samples[15]) / 2
    );
    assert!(p95 < Duration::from_millis(150));
}
