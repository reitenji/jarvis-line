use super::*;
use jarvis_line_native::queue::{jarvis_queue_v1, Job};
use std::collections::HashSet;

const STALE_MS: i64 = 90_000;
const MAX_CLAIMS: usize = 4096;

fn identity(job: &Value) -> String {
    digest(&[field(job, "session_key"), field(job, "message_id")], 32)
}

pub(crate) fn already_claimed(queue: &Value, session: &str, id: &str, now: i64) -> bool {
    let hash = digest(&[session, id], 32);
    recent_claims(queue, now).any(|(_, key)| key == hash)
}

pub(super) fn field<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}

pub(super) fn priority(phase: &str) -> u8 {
    match phase.trim().to_ascii_lowercase().as_str() {
        "attention" => 2,
        "final" | "final_answer" | "final_response" | "final-response" => 1,
        _ => 0,
    }
}

pub(super) fn timestamp(v: &Value) -> io::Result<i64> {
    if v.is_null() {
        return Ok(0);
    }
    v.as_i64()
        .or_else(|| v.as_str()?.trim().parse().ok())
        .ok_or_else(|| invalid("invalid job time"))
}

pub(crate) fn recent_claims(queue: &Value, now: i64) -> impl Iterator<Item = (i64, &str)> {
    queue["recent_claims"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(move |v| {
            let ts = v.get(0)?.as_i64()?;
            let key = v.get(1)?.as_str()?;
            ((now - STALE_MS..=now).contains(&ts)
                && key.len() == 32
                && key.bytes().all(|b| b.is_ascii_hexdigit()))
            .then_some((ts, key))
        })
        .take(MAX_CLAIMS)
}

// Clearing pending audio must not let a late hook replay a completed turn.
pub(crate) fn cleared(queue: Value, now: i64) -> Value {
    let mut empty = serde_json::json!({"jobs":[],"updated_ts_ms":now});
    let claims: Vec<_> = recent_claims(&queue, now).collect();
    if !claims.is_empty() {
        empty["recent_claims"] = serde_json::json!(claims);
    }
    if let Value::Object(mut fields) = queue {
        for name in ["watch_handoff", "attention_cancellations"] {
            if let Some(value) = fields.remove(name) {
                empty[name] = value;
            }
        }
    }
    empty
}

// Commit the short-lived ID receipt and dequeue in the same atomic replacement.
// A replacement worker must also reject a late publication of the same job.
pub(super) fn claim(path: &Path, temp: &Path, now: i64) -> io::Result<Option<Value>> {
    let Some(mut queue) = read_json(path)? else {
        return Ok(None);
    };
    if !queue.is_object() {
        return Err(invalid("invalid queue"));
    }
    let last = field(&queue, "last_session_key").to_owned();
    if queue["jobs"].is_null() || queue["jobs"].as_array().is_some_and(Vec::is_empty) {
        return Ok(None);
    }
    let mut recent: Vec<_> = recent_claims(&queue, now)
        .map(|(ts, key)| (ts, key.to_owned()))
        .collect();
    let mut seen: HashSet<_> = recent.iter().map(|(_, id)| id.clone()).collect();
    let jobs = queue["jobs"]
        .as_array_mut()
        .ok_or_else(|| invalid("invalid jobs"))?;
    let mut rows = Vec::new();
    let mut valid = Vec::new();
    for job in std::mem::take(jobs).into_iter().rev() {
        if !job.is_object() {
            continue;
        }
        let (Ok(enqueued), Ok(expires)) = (
            timestamp(&job["enqueued_ts_ms"]),
            timestamp(&job["expires_ts_ms"]),
        ) else {
            continue;
        };
        if enqueued < now - STALE_MS || (expires != 0 && expires <= now) {
            continue;
        }
        let session = field(&job, "session_key");
        let id = field(&job, "message_id");
        // Only a direct voice preview may bypass the queued project check.
        if session.is_empty() && id.is_empty() {
            continue;
        }
        if !id.is_empty() && !seen.insert(identity(&job)) {
            continue;
        }
        rows.push(Job {
            enqueued,
            expires,
            priority: priority(field(&job, "phase")),
            same_session: (session == last) as u8,
            same_message: 0,
            same_attention: 0,
        });
        valid.push(job);
    }
    rows.reverse();
    valid.reverse();
    let winner = if rows.is_empty() {
        None
    } else {
        // Each ABI call is bounded. Reduce winners of chunks with the very same ordering.
        fn best(rows: &[Job], now: i64) -> io::Result<usize> {
            let mut keep = vec![0usize; rows.len()];
            let mut winner = usize::MAX;
            // SAFETY: buffers are disjoint and sized for every input row.
            let n = unsafe {
                jarvis_queue_v1(
                    rows.as_ptr(),
                    rows.len(),
                    1,
                    now,
                    1,
                    0,
                    0,
                    keep.as_mut_ptr(),
                    &mut winner,
                )
            };
            if n < 0 || winner >= rows.len() {
                return Err(invalid("queue scheduler rejected job"));
            }
            Ok(winner)
        }
        let mut indices: Vec<usize> = (0..rows.len()).collect();
        while indices.len() > 1 {
            indices = indices
                .chunks(4096)
                .map(|chunk| {
                    let batch: Vec<_> = chunk.iter().map(|&i| rows[i]).collect();
                    Ok(chunk[best(&batch, now)?])
                })
                .collect::<io::Result<_>>()?;
        }
        Some(valid.remove(indices[0]))
    };
    queue["jobs"] = Value::Array(valid);
    if let Some(job) = winner.as_ref() {
        queue["last_session_key"] = field(job, "session_key").into();
        if !field(job, "message_id").is_empty() {
            recent.truncate(MAX_CLAIMS - 1);
            recent.insert(0, (now, identity(job)));
        }
    }
    queue["recent_claims"] = serde_json::to_value(recent)?;
    queue["updated_ts_ms"] = now.into();
    save(&queue, path, temp)?;
    Ok(winner)
}

#[test]
fn claim_receipts_survive_restart_but_expire() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("queue.json");
    let temp = dir.path().join("queue.tmp");
    let mut q = serde_json::json!({});
    for (ts, expected) in [(100_000, true), (101_000, false), (190_001, true)] {
        q["jobs"] = serde_json::json!([{"session_key":"alpha","message_id":"secret-id",
            "enqueued_ts_ms":ts,"jarvis_line":"private speech"}]);
        save(&q, &path, &temp).unwrap();
        assert_eq!(claim(&path, &temp, ts).unwrap().is_some(), expected);
        q = read_json(&path).unwrap().unwrap();
        assert!(!q.to_string().contains("secret-id") && !q.to_string().contains("private speech"));
    }
}

#[test]
fn overlapping_finals_drain_once_per_session_without_replaying_older_turns() {
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("queue.json");
    let temp = dir.path().join("queue.tmp");
    let mut queue = json!({"jobs":[]});
    let sessions = ["codex:alpha", "claude:alpha", "codex:beta", "claude:beta"];
    for turn in 0..24 {
        let now = 1_000_000 + turn * 1000;
        let jobs = queue["jobs"].as_array_mut().unwrap();
        let mut expected = HashSet::new();
        for key in sessions {
            let job = |id: i64, line: &str, ts: i64| {
                json!({"session_key":key,
                "message_id":format!("final-{id}"), "phase":"final",
                "jarvis_line":line,"enqueued_ts_ms":ts})
            };
            if turn > 0 {
                // A late repeat has a new enqueue time and the original message ID.
                jobs.push(job(turn - 1, "already delivered", now));
            }
            jobs.push(job(turn, "superseded", now));
            jobs.push(job(turn, "current", now));
            jobs.push(job(-1, "stale", now - STALE_MS - 1));
            expected.insert(key);
        }
        save(&queue, &path, &temp).unwrap();
        for _ in sessions {
            let claimed = claim(&path, &temp, now).unwrap().unwrap();
            assert!(expected.remove(field(&claimed, "session_key")), "{claimed}");
            assert_eq!(claimed["message_id"], format!("final-{turn}"));
            assert_eq!(claimed["jarvis_line"], "current");
        }
        assert!(claim(&path, &temp, now).unwrap().is_none());
        queue = read_json(&path).unwrap().unwrap();
        assert_eq!(queue["jobs"], json!([]));
    }
}

pub(super) fn cancelled(queue: &Value, job: &Value, now: i64) -> bool {
    if priority(field(job, "phase")) != 2 {
        return false;
    }
    let parts =
        ["session_key", "attention_type", "correlation_token"].map(|k| field(job, k).trim());
    if parts.contains(&"") {
        return false;
    }
    let key = super::digest(&parts, 24);
    timestamp(&queue["attention_cancellations"][key]).is_ok_and(|ts| ts >= now - STALE_MS)
}

pub(crate) fn policy_for_job(cfg: &Value, job: &Value, now: i64) -> Result<(), &'static str> {
    use jarvis_line_native::integrations::rules;
    rules::check_queued_project(cfg, job)?;
    rules::check(cfg, job, now)
}

#[test]
fn reactivation_drops_prior_jobs_only_for_the_affected_sessions() {
    use serde_json::json;
    let cfg = json!({"integration_codex_subagents":true, "integration_codex_subagents_since_ms":2000,
        "integration_claude_enabled":true, "integration_claude_enabled_since_ms":1000,
        "integration_claude_subagents":true, "integration_claude_subagents_since_ms":2000});
    for (key, child, cutoff) in [
        ("codex:main", false, 0),
        ("codex:child", true, 2000),
        ("claude:main", false, 1000),
        ("claude:main/agent:agent-child", false, 2000),
    ] {
        for ts in [999, 1000, 1999, 2000] {
            let job =
                json!({"session_key":key,"phase":"final","subagent":child,"enqueued_ts_ms":ts});
            assert_eq!(
                policy_for_job(&cfg, &job, ts).is_ok(),
                ts >= cutoff,
                "{key} at {ts}"
            );
        }
    }
}

#[test]
fn legacy_jobs_require_proof_when_any_project_rule_applies_but_previews_do_not() {
    use serde_json::json;
    let rules = json!({"project_rules":[{"path":"/private-fixture","mode":"off"}]});
    let preview = json!({"phase":"final","jarvis_line":"Sample","enqueued_ts_ms":100});
    assert_eq!(policy_for_job(&rules, &preview, 101), Ok(()));
    let mut queued = preview;
    queued["session_key"] = "codex:main".into();
    assert_eq!(policy_for_job(&json!({}), &queued, 101), Ok(()));
    assert_eq!(
        policy_for_job(&rules, &queued, 101),
        Err("project_rules_changed")
    );
    queued["project_id"] = "no-longer-configured".into();
    assert_eq!(
        policy_for_job(&json!({}), &queued, 101),
        Err("project_rules_changed")
    );
}

#[test]
fn queued_jobs_cannot_impersonate_a_direct_sample_by_omitting_identity() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("queue.json");
    let temp = dir.path().join("queue.tmp");
    let queue =
        serde_json::json!({"jobs":[{"enqueued_ts_ms":100,"jarvis_line":"Sample","phase":"final"}]});
    save(&queue, &path, &temp).unwrap();
    assert!(claim(&path, &temp, 101).unwrap().is_none());
}
