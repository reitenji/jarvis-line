use super::*;

pub(super) fn skipped(cfg: &Value, job: &Value, reason: &str) -> (&'static str, Value) {
    let name = match reason {
        "stopped" | "cancelled" => "cancelled",
        "expired" => "expired",
        _ => "skipped",
    };
    (name, rules::details(cfg, job, reason))
}

pub(crate) fn event(hooks: &Path, name: &str, job: Option<&Value>, mut meta: Value) {
    let mut write = || -> io::Result<()> {
        let _lock = lock_file(
            &hooks.join(".jarvis_line_trace.lock"),
            true,
            Duration::from_millis(250),
        )?;
        let logs = crate::location::logs(hooks)?;
        let path = logs.join("jarvis_line_trace.jsonl");
        meta["ts_ms"] = now_ms().into();
        meta["event"] = name.into();
        if let Some(j) = job {
            rules::trace_identity(&mut meta, j);
        }
        crate::runtime_log::append(&path, &format!("{meta}\n"))
    };
    let _ = write();
}

#[test]
fn stopped_final_matches_cancelled_receipt_and_keeps_reason() {
    use serde_json::json;
    let cfg = json!({"silence_before_ms": 150});
    let job = json!({"session_key":"codex:main", "phase":"final", "assistant_update":true,
        "enqueued_ts_ms":100});
    let reason = jobs::policy_for_job(&cfg, &job, 151).unwrap_err();
    let mut state = json!({});
    assert!(rules::failed_delivery(&mut state, &job, reason, 151));
    let (name, detail) = skipped(&cfg, &job, reason);
    assert_eq!(name, "cancelled");
    assert_eq!(state["__speech_hooks__"]["codex"]["outcome"], name);
    assert_eq!(detail["reason"], "stopped");
    assert_eq!(skipped(&cfg, &job, "repeat").0, "skipped");
    assert_eq!(skipped(&cfg, &job, "expired").0, "expired");
}
