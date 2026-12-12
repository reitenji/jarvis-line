use super::*;
use jarvis_line_native::queue::{jarvis_queue_v1, Job};
use std::collections::{HashSet, VecDeque};

const STALE_MS: i64 = 90_000;
pub(super) type Recent = VecDeque<(i64, String, String)>;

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

// Admission replaces duplicate ids on enqueue. Also fence repeated adapter publications
// while this process is draining; no persisted completion ledger or second queue.
pub(super) fn claim(
    path: &Path,
    temp: &Path,
    recent: &mut Recent,
    now: i64,
) -> io::Result<Option<Value>> {
    let Some(mut queue) = read_json(path)? else {
        return Ok(None);
    };
    if !queue.is_object() {
        return Err(invalid("invalid queue"));
    }
    let last = field(&queue, "last_session_key").to_owned();
    if queue["jobs"].is_null() {
        return Ok(None);
    }
    let jobs = queue["jobs"]
        .as_array_mut()
        .ok_or_else(|| invalid("invalid jobs"))?;
    if jobs.is_empty() {
        return Ok(None);
    }
    recent.retain(|(ts, _, _)| *ts >= now - STALE_MS);
    let mut seen: HashSet<(String, String)> = recent
        .iter()
        .map(|(_, s, id)| (s.clone(), id.clone()))
        .collect();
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
        if !id.is_empty() && !seen.insert((session.into(), id.into())) {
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
    }
    queue["updated_ts_ms"] = now.into();
    save(&queue, path, temp)?;
    if let Some(job) = winner.as_ref() {
        let id = field(job, "message_id");
        if !id.is_empty() {
            if recent.len() >= 4096 {
                recent.pop_front();
            }
            recent.push_back((now, field(job, "session_key").into(), id.into()));
        }
    }
    Ok(winner)
}

#[test]
fn overlapping_finals_drain_once_per_session_without_replaying_older_turns() {
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("queue.json");
    let temp = dir.path().join("queue.tmp");
    let mut recent = Recent::new();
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
            let claimed = claim(&path, &temp, &mut recent, now).unwrap().unwrap();
            assert!(expected.remove(field(&claimed, "session_key")), "{claimed}");
            assert_eq!(claimed["message_id"], format!("final-{turn}"));
            assert_eq!(claimed["jarvis_line"], "current");
        }
        assert!(claim(&path, &temp, &mut recent, now).unwrap().is_none());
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

pub(super) fn policy_for_job(cfg: &Value, job: &Value) -> Result<(), &'static str> {
    use jarvis_line_native::integrations;
    let key = field(job, "session_key");
    let phase = field(job, "phase");
    if let Some(src) = integrations::source_of_key(key) {
        let child = job["subagent"] == true || key.contains("/agent:");
        if !integrations::enabled(cfg, src) || (child && !integrations::subagents(cfg, src)) {
            return Err("speak_mode");
        }
        // A mute and unmute may both occur while this job waits or renders.
        let since = integrations::active_since(cfg, src, child);
        if since > 0 && timestamp(&job["enqueued_ts_ms"]).unwrap_or(0) < since {
            return Err("expired");
        }
        policy_mode(cfg, phase, integrations::speech_mode(cfg, src))
    } else {
        policy(cfg, phase)
    }
}
pub(super) fn policy(cfg: &Value, phase: &str) -> Result<(), &'static str> {
    policy_mode(cfg, phase, field(cfg, "speak_mode"))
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
                policy_for_job(&cfg, &job).is_ok(),
                ts >= cutoff,
                "{key} at {ts}"
            );
        }
    }
}
fn policy_mode(cfg: &Value, phase: &str, mode: &str) -> Result<(), &'static str> {
    if cfg["speech_enabled"] == false {
        return Err("speech_disabled");
    }
    let p = priority(phase);
    if p == 2 && cfg["attention_enabled"] != true {
        return Err("attention_disabled");
    }
    let mode = mode.trim().to_ascii_lowercase();
    let allowed = match mode.as_str() {
        "off" | "silent" | "disabled" => false,
        _ if p == 2 => true,
        "both" | "commentary_and_final" | "all" => true,
        "commentary_only" | "commentary" => p != 1,
        _ => p == 1,
    };
    if !allowed {
        return Err("speak_mode");
    }
    // SAFETY: localtime_r writes the caller's tm; read only on success.
    let tm = unsafe {
        let t = libc::time(std::ptr::null_mut());
        let mut tm = std::mem::MaybeUninit::<libc::tm>::uninit();
        #[cfg(unix)]
        let failed = libc::localtime_r(&t, tm.as_mut_ptr()).is_null();
        #[cfg(windows)]
        let failed = libc::localtime_s(tm.as_mut_ptr(), &t) != 0;
        if failed {
            return Err("local_time_unavailable");
        }
        tm.assume_init()
    };
    let day = (tm.tm_wday + 6) % 7;
    let named = [
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
        "sunday",
    ][day as usize];
    let quiet = |s: &str| s.trim().eq_ignore_ascii_case(named) || s.trim() == day.to_string();
    if cfg["quiet_days"].as_array().is_some_and(|a| {
        a.iter()
            .any(|x| x.as_i64() == Some(day as i64) || x.as_str().is_some_and(quiet))
    }) || field(cfg, "quiet_days").split(',').any(quiet)
    {
        return Err("quiet_day");
    }
    fn minutes(s: &str) -> Option<i64> {
        let (h, m) = s.trim().split_once(':')?;
        h.trim()
            .parse::<i64>()
            .ok()?
            .checked_mul(60)?
            .checked_add(m.trim().parse().ok()?)
    }
    if let Some((a, b)) = field(cfg, "quiet_hours").split_once('-') {
        if let (Some(a), Some(b)) = (minutes(a), minutes(b)) {
            let now = i64::from(tm.tm_hour * 60 + tm.tm_min);
            if (a <= b && (a..b).contains(&now)) || (a > b && (now >= a || now < b)) {
                return Err("quiet_hours");
            }
        }
    }
    Ok(())
}
