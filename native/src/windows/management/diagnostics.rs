use super::{
    commands::{health, lifecycle},
    io::{self, R},
    runtime,
    store::Paths,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

const QUEUE: &str = "jarvis_line_audio_queue.json";
fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
fn rejected(v: &Value, now: i64) -> Option<&'static str> {
    let exp = v["expires_ts_ms"].as_i64().unwrap_or_default();
    if exp != 0 && exp <= now {
        Some("expired")
    } else if v["enqueued_ts_ms"].as_i64().unwrap_or_default() < now - 90_000 {
        Some("stale")
    } else {
        None
    }
}
fn phase(value: &Value) -> Option<&'static str> {
    match value.as_str()? {
        "final" | "final_answer" | "final_response" | "final-response" => Some("final"),
        "attention" => Some("attention"),
        "commentary" => Some("commentary"),
        _ => None,
    }
}
pub(super) fn trace(p: &Paths) -> R<Vec<Value>> {
    use std::io::{Read, Seek, SeekFrom};
    let Some(mut file) = io::source(&p.hooks().join("jarvis_line_trace.jsonl"))? else {
        return Ok(vec![]);
    };
    // Bound memory and disk reads even if a busy session has a long trace.
    const CAP: u64 = 256 * 1024;
    let start = file
        .metadata()
        .map_err(|e| e.to_string())?
        .len()
        .saturating_sub(CAP);
    file.seek(SeekFrom::Start(start))
        .map_err(|e| e.to_string())?;
    let mut data = Vec::new();
    file.take(CAP)
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    let b = if start == 0 {
        data.as_slice()
    } else {
        data.splitn(2, |b| *b == b'\n').nth(1).unwrap_or_default()
    };
    let mut grouped = BTreeMap::<String, Value>::new();
    for line in b
        .rsplit(|c| *c == b'\n')
        .filter(|s| !s.is_empty())
        .take(100)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        let Ok(v) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        let Some(id) = v["message_id"].as_str() else {
            continue;
        };
        let Some(
            event @ ("received" | "queued" | "speaking" | "completed" | "failed" | "skipped"
            | "expired" | "cancelled"),
        ) = v["event"].as_str()
        else {
            continue;
        };
        let hash = hex::encode(Sha256::digest(id.as_bytes()))[..12].to_owned();
        let ts = v["ts_ms"].as_i64().unwrap_or_default();
        let rec = grouped.entry(hash.clone()).or_insert_with(
            || json!({"message_id":hash,"session_id":"","phase":"unknown","received_ts_ms":ts}),
        );
        rec["updated_ts_ms"] = ts.into();
        rec["state"] = event.into();
        crate::delivery::copy_decision(&v, rec);
        if let Some(ph) = phase(&v["phase"]) {
            rec["phase"] = ph.into()
        }
        if let Some(be @ ("system" | "kokoro" | "piper" | "command")) = v["backend"].as_str() {
            rec["backend"] = be.into()
        }
        for key in ["duration_ms", "queue_delay_ms"] {
            if let Some(n) = v[key].as_u64() {
                rec[key] = n.into()
            }
        }
    }
    let mut out: Vec<_> = grouped.into_values().collect();
    out.sort_by_key(|v| std::cmp::Reverse(v["updated_ts_ms"].as_i64()));
    out.truncate(12);
    Ok(out)
}
fn snapshot(p: &Paths, bin: &Path) -> R<Value> {
    let now = now();
    let cfg = p.effective()?;
    let s = health(p, bin)?;
    let sel = s["selected_tts"].as_str().unwrap_or("unknown");
    let k = match sel {
        "system" => "system_tts",
        "macos" => "macos_say",
        "command" => "command_tts",
        s => s,
    };
    let ready = s[k]["ok"] == true;
    let d = p.hooks();
    let q = io::read(&d.join(QUEUE))?
        .map(|b| io::obj(&b))
        .transpose()?
        .unwrap_or(Value::Null);
    let (mut total, mut expired, mut stale, mut oldest) = (0, 0, 0, 0);
    let mut phases = BTreeMap::new();
    for j in q["jobs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|v| v.is_object())
    {
        total += 1;
        match rejected(j, now) {
            Some("expired") => expired += 1,
            Some(_) => stale += 1,
            None => (),
        }
        if let Some(ts) = j["enqueued_ts_ms"].as_i64() {
            oldest = oldest.max(now.saturating_sub(ts))
        }
        *phases
            .entry(phase(&j["phase"]).unwrap_or("unknown"))
            .or_insert(0) += 1;
    }
    let active = total - expired - stale;
    let w = s["watcher"]["ok"] == true;
    let a = s["audio_worker"]["running"] == true;
    let enabled = cfg["speech_enabled"] != false;
    let mut rec = vec![];
    for (needs, id, title, severity, action, detail) in [
        (
            enabled && (!w || !a && active > 0),
            "runtime-restart",
            "Restart voice runtime",
            "action_required",
            "restart-runtime",
            "The speech runtime is stopped.",
        ),
        (
            stale + expired > 0,
            "expired-queue",
            "Remove expired queue entries",
            "degraded",
            "prune-expired",
            "The queue contains expired or stale entries.",
        ),
        (
            enabled && !ready,
            "tts-not-ready",
            "Review the selected voice",
            "action_required",
            "test-tts",
            "The selected backend is not ready.",
        ),
    ] {
        if needs {
            rec.push(
                json!({"id":id,"title":title,"detail":detail,"severity":severity,"action":action}),
            )
        }
    }
    Ok(
        json!({"version":1,"generated_at_ms":now,"health":if rec.iter().any(|v|v["severity"]=="action_required"){"action_required"}else if rec.is_empty(){"healthy"}else{"degraded"},"recommendations":rec,"deliveries":trace(p)?,"tts":{"backend":sel,"ready":ready,"reason":if ready{"ready"}else{"not-ready"}},"runtime":{"speech_enabled":enabled,"watcher":{"state":if w{"running"}else{"stopped"},"pid":s["watcher"]["pid"]},"worker":{"state":if a{"running"}else if s["audio_worker"]["idle_ok"]==true{"idle"}else{"stopped"},"pid":s["audio_worker"]["pid"],"rss_mb":null}},"queue":{"total":total,"active":active,"expired":expired,"stale":stale,"oldest_age_ms":oldest,"phase_counts":phases,"max_size":cfg["max_queue_size"]}}),
    )
}
fn prune(p: &Paths) -> R<bool> {
    if io::source(&p.hooks().join(QUEUE))?.is_none() {
        return Ok(false);
    }
    runtime::with_runtime_lock(|| {
        let result = (|| -> R<bool> {
            let path = p.hooks().join(QUEUE);
            let Some(b) = io::read(&path)? else {
                return Ok(false);
            };
            let mut v = io::obj(&b)?;
            let rows = v["jobs"].as_array_mut().ok_or("Malformed queue")?;
            let n = rows.len();
            let ts = now();
            rows.retain(|j| !j.is_object() || rejected(j, ts).is_none());
            if n == rows.len() {
                return Ok(false);
            }
            v["updated_ts_ms"] = ts.into();
            io::publish(&path, Some(&b), &io::bytes(&v))?;
            Ok(true)
        })();
        result.map_err(std::io::Error::other)
    })
    .map_err(|e| e.to_string())
}

pub fn run(p: &Paths, bin: &Path, a: &[&str]) -> R<u8> {
    let args: Vec<_> = a.iter().copied().filter(|s| *s != "--json").collect();
    match args.as_slice() {
        ["file", which] => {
            let path = match *which {
                "watcher-file" => p.hooks().join("jarvis_line_watcher.log"),
                "worker-file" => p.hooks().join("jarvis_line_audio_worker.log"),
                "config-file" if io::source(&p.primary())?.is_none() => p.legacy(),
                "config-file" => p.primary(),
                _ => return Err("Unknown diagnostics file.".into()),
            };
            if io::source(&path)?.is_none() {
                return Err("This file has not been created yet.".into());
            }
            println!("{}", path.to_str().ok_or("Invalid file path")?);
            Ok(0)
        }
        ["snapshot"] => {
            println!("{}", snapshot(p, bin)?);
            Ok(0)
        }
        ["recover", op] => {
            let res = match *op {
                "prune-expired" => prune(p),
                "restart-runtime" => lifecycle(bin, "restart").map(|_| true),
                "test-tts" => runtime::test_speech(&p.effective()?, "Jarvis line test is ready.")
                    .map(|_| false),
                _ => return Err("Unknown recovery operation".into()),
            };
            let ok = res.is_ok();
            let changed = res.as_ref().is_ok_and(|n| *n);
            let summary = res.err().unwrap_or_else(|| {
                if changed {
                    "Recovery completed."
                } else {
                    "No changes required."
                }
                .into()
            });
            println!(
                "{}",
                json!({"version":1,"ok":ok,"changed":changed,"action":op,"summary":summary,"snapshot":snapshot(p,bin)?})
            );
            Ok(if ok { 0 } else { 1 })
        }
        _ => Err("Expected diagnostics snapshot or recover".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn recent_trace_discards_an_incomplete_first_line_and_old_history() {
        let temp = tempfile::tempdir().unwrap();
        let p = Paths {
            home: temp.path().join("profile"),
            local: temp.path().join("local"),
        };
        fs::create_dir_all(p.hooks()).unwrap();
        let old = json!({"message_id":"old","event":"completed","ts_ms":1});
        let latest = json!({"message_id":"new","event":"skipped","ts_ms":3,"source":"claude","reason":"game_mode","setting":"final_only","rule":"project","text":"private"});
        let rows = format!("{old}\n{}\n{latest}\n", "x".repeat(300 * 1024));
        fs::write(p.hooks().join("jarvis_line_trace.jsonl"), rows).unwrap();
        let result = trace(&p).unwrap();
        assert_eq!(result.len(), 1);
        assert_eq!(result[0]["reason"], "game_mode");
        assert_eq!(result[0]["source"], "claude");
        assert!(result[0].get("text").is_none());
    }

    #[test]
    fn diagnostics_reports_final_delivery_and_queue_phase_from_windows_jobs() {
        let temp = tempfile::tempdir().unwrap();
        let p = Paths {
            home: temp.path().join("profile"),
            local: temp.path().join("local"),
        };
        fs::create_dir_all(p.hooks()).unwrap();
        let trace = json!({"message_id":"example","event":"completed","phase":"final_answer","ts_ms":42,"text":"private content","source":"codex","reason":"allowed","setting":"final_only","rule":"assistant","project":true,"assistant_voice":true});
        fs::write(p.hooks().join("jarvis_line_trace.jsonl"), trace.to_string()).unwrap();
        fs::write(
            p.hooks().join(QUEUE),
            json!({"jobs":[{"phase":"final_answer","enqueued_ts_ms":now()}]}).to_string(),
        )
        .unwrap();
        let report = snapshot(&p, temp.path()).unwrap();
        assert_eq!(report["deliveries"][0]["phase"], "final");
        assert_eq!(report["deliveries"][0]["state"], "completed");
        assert_eq!(report["deliveries"][0]["rule"], "assistant");
        assert_eq!(report["deliveries"][0]["setting"], "final_only");
        assert_eq!(report["deliveries"][0]["source"], "codex");
        assert!(report["deliveries"][0].get("text").is_none());
        assert_eq!(report["queue"]["phase_counts"]["final"], 1);
    }
}
