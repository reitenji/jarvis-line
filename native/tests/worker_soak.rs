#![cfg(unix)]

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    path::PathBuf,
    process::{Child, Command},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const STATE: &str = ".jarvis_line_state.json";
const QUEUE: &str = "jarvis_line_audio_queue.json";
const TRACE: &str = "jarvis_line_trace.jsonl";
const NONCE: &str = "0123456789abcdef0123456789abcdef";

struct Runtime {
    home: tempfile::TempDir,
    hooks: PathBuf,
    sink: PathBuf,
}
impl Runtime {
    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let hooks = home.path().join(".codex/hooks");
        fs::create_dir_all(&hooks).unwrap();
        File::create(hooks.join(".jarvis_line.lock")).unwrap();
        let sink = home.path().join("played");
        let cfg = json!({"tts":"command","command":["/bin/sh","-c","printf '%s\\n' \"$2\" >> \"$1\"","sink",sink,"{text}"],
            "fallback_tts":null,"warm_tts":false,"final_chime_enabled":false,"attention_enabled":true,
            "speak_mode":"commentary_and_final","audio_worker_idle_exit_seconds":0.05});
        fs::write(hooks.join("jarvis_line_config.json"), cfg.to_string()).unwrap();
        Self { home, hooks, sink }
    }
    fn read(&self, name: &str) -> Value {
        serde_json::from_slice(&fs::read(self.hooks.join(name)).unwrap()).unwrap()
    }
    fn write(&self, name: &str, v: Value) {
        fs::write(self.hooks.join(name), v.to_string()).unwrap();
    }
    fn spawn(&self, published_nonce: &str) -> Child {
        let lock = File::open(self.hooks.join(".jarvis_line.lock")).unwrap();
        lock.lock().unwrap();
        let child = Command::new(env!("CARGO_BIN_EXE_jarvis-line"))
            .arg("audio-worker")
            .env_clear()
            .env("HOME", self.home.path())
            .env("PATH", "")
            .env("JARVIS_LINE_INSTANCE", NONCE)
            .spawn()
            .unwrap();
        self.write(STATE,json!({"untouched":17,"__audio_worker__":{"pid":child.id(),"instance":published_nonce,"mode":"audio"}}));
        child
    }
    fn finish(&self) {
        let mut child = self.spawn(NONCE);
        let end = Instant::now() + Duration::from_secs(30);
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                assert!(status.success(), "{status}");
                break;
            }
            if Instant::now() >= end {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("worker did not drain before deadline");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(self.read(STATE), json!({"untouched":17}));
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}
fn job(session: &str, id: &str, phase: &str, text: &str, ts: u64) -> Value {
    json!({"session_key":session,"message_id":id,"phase":phase,"jarvis_line":text,"enqueued_ts_ms":ts})
}

fn exercise(rounds: usize, sessions: usize) {
    let rt = Runtime::new();
    // Cross the real rotation threshold before the first event, with valid complete records.
    fs::write(
        rt.hooks.join(TRACE),
        "{\"event\":\"seed\"}\n".repeat(17_000),
    )
    .unwrap();
    let mut expected = Vec::new();
    for r in 0..rounds {
        let ts = now();
        let ids: Vec<_> = (0..sessions)
            .map(|i| format!("private-session-{}", (r + i) % sessions))
            .collect();
        let id = format!("final-{r}");
        let line = |i: usize| format!("private-line-{r}-{i}");
        let mut jobs = Vec::new();
        for (i, s) in ids.iter().enumerate() {
            jobs.push(job(s, &id, "final", "obsolete", ts));
            jobs.push(job(s, &id, "final", &line(i), ts));
        }
        jobs.push(job(&ids[0], "stale", "final", "stale", ts - 100_000));
        let mut expired = job(&ids[0], "expired", "final", "expired", ts);
        expired["expires_ts_ms"] = ts.into();
        jobs.push(expired);
        let mut attention = job(&ids[0], "cancel", "attention", "cancelled", ts);
        attention["attention_type"] = "input_required".into();
        attention["correlation_token"] = "token".into();
        jobs.push(attention);
        jobs.push(job(&ids[0], "comment", "commentary", "comment done", ts));
        let key = hex::encode(Sha256::digest(format!("{}\0input_required\0token", ids[0])));
        rt.write(
            QUEUE,
            json!({"jobs":jobs,"attention_cancellations":{(&key[..24]):ts},"keep":42}),
        );
        rt.finish();
        // The cancelled attention claim set last_session to ids[0]. Equal-time finals
        // prefer another session, then FIFO; commentary follows all finals.
        expected.push(line(1));
        expected.push(line(0));
        expected.extend((2..sessions).map(line));
        expected.push("comment done".into());
        assert_eq!(
            fs::read_to_string(&rt.sink)
                .unwrap()
                .lines()
                .collect::<Vec<_>>(),
            expected
        );
        let q = rt.read(QUEUE);
        assert_eq!(q["jobs"], json!([]));
        assert_eq!(q["keep"], 42);
        assert_eq!(q["last_session_key"], ids[0]);
        let trace = fs::read_to_string(rt.hooks.join(TRACE)).unwrap();
        assert!(trace.len() < 257 * 1024);
        assert!(!trace.contains("private-session") && !trace.contains("private-line"));
        let events: Vec<Value> = trace
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        let current: Vec<_> = events
            .iter()
            .rev()
            .take_while(|e| e["event"] != "worker_started")
            .collect();
        assert_eq!(
            current.iter().filter(|e| e["event"] == "completed").count(),
            sessions + 1
        );
        assert_eq!(
            current
                .iter()
                .filter(|e| e["event"] == "cancelled" && e["message_id"] == "cancel")
                .count(),
            1
        );
    }
    let drained = fs::read(rt.hooks.join(QUEUE)).unwrap();
    rt.finish();
    assert_eq!(fs::read(rt.hooks.join(QUEUE)).unwrap(), drained);
    assert_eq!(
        fs::read_to_string(rt.sink)
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        expected
    );
}

#[test]
fn malformed_entries_do_not_block_other_sessions() {
    let rt = Runtime::new();
    let ts = now();
    let first = job("a", "one", "final", "first", ts);
    let second = job("b", "two", "final", "second", ts);
    let mut bad_expiry = first.clone();
    bad_expiry["expires_ts_ms"] = "broken".into();
    let mut bad_time = second.clone();
    bad_time["enqueued_ts_ms"] = json!({});
    rt.write(
        QUEUE,
        json!({"jobs":[first, null, second, bad_time, bad_expiry], "keep":42}),
    );
    rt.finish();
    assert_eq!(fs::read_to_string(&rt.sink).unwrap(), "first\nsecond\n");
    let queue = rt.read(QUEUE);
    assert_eq!(queue["jobs"], json!([]));
    assert_eq!(queue["keep"], 42);
}

#[test]
fn memory_handoff_finishes_each_line_once_without_a_watcher() {
    let rt = Runtime::new();
    let config = "jarvis_line_config.json";
    let mut cfg = rt.read(config);
    cfg["audio_worker_max_rss_mb"] = json!(0.01);
    rt.write(config, cfg);
    let ts = now();
    let a = job("alpha", "shared", "final", "first", ts);
    let b = job("beta", "shared", "final", "second", ts);
    let c = job("alpha", "third", "commentary", "third", ts);
    rt.write(QUEUE, json!({"jobs":[a, b, c], "keep":42}));
    // Hold the first playback open while a late publication of its ID arrives.
    let audio = File::create(rt.hooks.join(".jarvis_line_audio.lock")).unwrap();
    audio.lock().unwrap();
    let mut first = rt.spawn(NONCE);
    let deadline = Instant::now() + Duration::from_secs(12);
    let wait = |ready: &mut dyn FnMut() -> bool| {
        while !ready() {
            assert!(Instant::now() < deadline, "handoff timed out");
            std::thread::sleep(Duration::from_millis(15));
        }
    };
    wait(&mut || rt.read(QUEUE)["jobs"].as_array().unwrap().len() == 2);
    let mut q = rt.read(QUEUE);
    q["jobs"].as_array_mut().unwrap().push(a);
    rt.write(QUEUE, q);
    drop(audio);
    wait(&mut || first.try_wait().unwrap().is_some());
    assert!(first.wait().unwrap().success());
    wait(&mut || rt.read(STATE)["__audio_worker__"].is_null());
    assert_eq!(rt.read(STATE), json!({"untouched":17}));
    assert_eq!(rt.read(QUEUE)["jobs"], json!([]));
    assert_eq!(rt.read(QUEUE)["keep"], 42);
    assert_eq!(
        fs::read_to_string(&rt.sink).unwrap(),
        "first\nsecond\nthird\n"
    );
    let log = fs::read_to_string(rt.hooks.join(TRACE)).unwrap();
    assert_eq!(log.matches("worker_started").count(), 3);
    assert_eq!(log.matches("completed").count(), 3);
}

#[test]
fn quick_multi_session() {
    exercise(2, 4);
}
#[test]
#[ignore = "extended native worker soak for scheduled Unix CI"]
fn extended_multi_session() {
    exercise(32, 16);
}

#[test]
fn unpublished_worker_does_not_adopt_or_drain_another_instance() {
    let rt = Runtime::new();
    let queue = json!({"jobs":[job("private","one","final","do not play",now())]});
    rt.write(QUEUE, queue.clone());
    let mut child = rt.spawn("different-published-instance");
    assert!(child.wait().unwrap().success());
    assert_eq!(rt.read(QUEUE), queue);
    assert_eq!(
        rt.read(STATE)["__audio_worker__"]["instance"],
        "different-published-instance"
    );
    assert!(!rt.sink.exists());
    assert!(!rt.hooks.join(TRACE).exists());
}

#[test]
fn replacement_worker_drains_only_unclaimed_jobs_after_interruption() {
    let rt = Runtime::new();
    let ts = now();
    let pending = job("second", "two", "final", "second only", ts);
    rt.write(
        QUEUE,
        json!({"jobs":[job("first","one","final","first",ts),pending]}),
    );
    let audio = File::create(rt.hooks.join(".jarvis_line_audio.lock")).unwrap();
    audio.lock().unwrap();
    let mut child = rt.spawn(NONCE);
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end && rt.read(QUEUE)["jobs"].as_array().unwrap().len() == 2 {
        std::thread::sleep(Duration::from_millis(10));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    drop(audio);
    assert_eq!(rt.read(QUEUE)["jobs"], json!([pending]));
    assert!(!rt.sink.exists());
    rt.finish();
    assert_eq!(fs::read_to_string(rt.sink).unwrap(), "second only\n");
}
