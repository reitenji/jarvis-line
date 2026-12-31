use super::*;
use std::collections::BTreeMap;

fn integer(v: &Value) -> i64 {
    v.as_i64().or_else(|| v.as_str()?.parse().ok()).unwrap_or(0)
}
fn rejection(v: &Value, now: i64) -> Option<&'static str> {
    let exp = integer(&v["expires_ts_ms"]);
    if exp != 0 && exp <= now {
        Some("expired")
    } else if integer(&v["enqueued_ts_ms"]) < now - 90_000 {
        Some("stale")
    } else {
        None
    }
}
fn deliveries() -> Result<Vec<Value>> {
    Ok(group_deliveries(logs::events(100)?))
}

fn group_deliveries(mut events: Vec<Value>) -> Vec<Value> {
    events.sort_by_key(|v| integer(&v["ts_ms"]));
    let mut groups = BTreeMap::new();
    for e in events {
        let Some(id) = e["message_id"].as_str() else {
            continue;
        };
        if !matches!(
            e["event"].as_str(),
            Some(
                "received"
                    | "queued"
                    | "speaking"
                    | "completed"
                    | "failed"
                    | "skipped"
                    | "expired"
                    | "cancelled"
            )
        ) {
            continue;
        }
        let ts = integer(&e["ts_ms"]);
        let rec = groups
            .entry((
                e["session_id"].as_str().unwrap_or_default().to_owned(),
                id.to_owned(),
            ))
            .or_insert_with(|| json!({"phase":"unknown","session_id":"","received_ts_ms":ts}));
        rec["updated_ts_ms"] = json!(ts);
        rec["state"] = e["event"].clone();
        if e["event"] == "failed" && e.get("reason").is_none() {
            rec["reason"] = Value::Null;
        }
        crate::delivery::copy_decision(&e, rec);
        for k in [
            "session_id",
            "phase",
            "backend",
            "reason",
            "duration_ms",
            "queue_delay_ms",
        ] {
            if let Some(value) = e.get(k) {
                rec[k] = value.clone();
            }
        }
        if rec["phase"] == "final_answer" {
            rec["phase"] = json!("final");
        }
    }
    let mut items = Vec::new();
    for ((session, id), mut rec) in groups {
        rec["message_id"] = json!(if session.is_empty() {
            crate::watch::digest(&[&id], 12)
        } else {
            crate::watch::digest(&[&session, &id], 12)
        });
        items.push(rec);
    }
    items.sort_by(|a, b| {
        integer(&b["updated_ts_ms"])
            .cmp(&integer(&a["updated_ts_ms"]))
            .then(b["message_id"].as_str().cmp(&a["message_id"].as_str()))
    });
    items.truncate(12);
    items
}
#[cfg(target_os = "macos")]
fn macos_process_running(pid: i32) -> Option<bool> {
    let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::uninit();
    let size = std::mem::size_of_val(&info) as i32;
    let read = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    // A partial read does not initialize the entire structure.
    (read == size).then(|| unsafe { info.assume_init().pbi_status } != libc::SZOMB)
}

fn process(state: &Value, key: &str) -> (Option<i32>, bool) {
    let pid = i32::try_from(integer(&state[key]["pid"]))
        .ok()
        .filter(|&p| p > 0);
    (pid, pid.is_some_and(running))
}

pub(crate) fn process_running(pid: &Value) -> bool {
    pid.as_i64()
        .and_then(|n| i32::try_from(n).ok())
        .filter(|&n| n > 0)
        .is_some_and(running)
}

fn running(pid: i32) -> bool {
    if unsafe { libc::kill(pid, 0) } < 0 {
        // A sandbox can deny the probe even when the owner is alive.
        return io::Error::last_os_error().raw_os_error() == Some(libc::EPERM);
    }
    #[cfg(target_os = "macos")]
    if let Some(running) = macos_process_running(pid) {
        return running;
    }
    #[cfg(target_os = "linux")]
    if let Ok(s) = std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        return !s
            .rsplit_once(')')
            .is_some_and(|(_, rest)| rest.starts_with(" Z") || rest.starts_with(" X"));
    }
    true
}

fn tts(cfg: &Value) -> Value {
    let backend = cfg["tts"].as_str().unwrap_or("kokoro");
    let ready = match backend {
        "system" | "macos" if cfg!(target_os = "macos") => Path::new("/usr/bin/say").is_file(),
        #[cfg(target_os = "linux")]
        "system" => crate::system_speech::linux_engine().is_ok(),
        #[cfg(not(target_os = "linux"))]
        "system" => ["/usr/bin/spd-say", "/usr/bin/espeak-ng", "/usr/bin/espeak"]
            .iter()
            .any(|p| Path::new(p).is_file()),
        "command" => {
            cfg["command"].as_str().is_some_and(|s| !s.is_empty())
                || cfg["command"].as_array().is_some_and(|v| !v.is_empty())
        }
        "kokoro" | "piper" => crate::voice_setup::ready(backend, cfg).is_ok(),
        _ => false,
    };
    let reason = if ready {
        "ready"
    } else {
        match backend {
            "system" | "macos" => "not_available",
            "command" => "not_configured",
            "piper" | "kokoro" => "not_ready",
            _ => "unsupported_backend",
        }
    };
    json!({"backend":match backend{"system"|"macos"|"command"|"piper"|"kokoro"=>backend,_=>"unknown"},"ready":ready,"reason":reason})
}
fn build() -> Result<Value> {
    let now = files::now_ms();
    let cfg = files::config()?;
    let state = files::object(files::RUNTIME, ".jarvis_line_state.json")?.unwrap_or_default();
    let queue = files::object(files::RUNTIME, files::QUEUE)?.unwrap_or_default();
    let mut phases = BTreeMap::new();
    let (mut total, mut expired, mut stale, mut oldest) = (0, 0, 0, 0i64);
    for v in queue["jobs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|v| v.is_object())
    {
        total += 1;
        *phases
            .entry(
                v["phase"]
                    .as_str()
                    .filter(|p| matches!(*p, "commentary" | "attention" | "final"))
                    .unwrap_or("unknown"),
            )
            .or_insert(0) += 1;
        match rejection(v, now) {
            Some("expired") => expired += 1,
            Some(_) => stale += 1,
            None => (),
        }
        let enqueued = integer(&v["enqueued_ts_ms"]);
        if enqueued != 0 {
            oldest = oldest.max(now.saturating_sub(enqueued));
        }
    }
    let active = total - expired - stale;
    let (wp, running) = process(&state, "__watcher__");
    let wa = running && !jarvis_line_native::integrations::rules::stopped(&state);
    let (ap, aa) = process(&state, "__audio_worker__");
    let enabled = cfg["speech_enabled"].as_bool().unwrap_or(true);
    let idle = !aa && active == 0 && integer(&cfg["audio_worker_idle_exit_seconds"]) > 0;
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    let rss = ap.filter(|_| aa).and_then(|p| {
        let n = jarvis_line_native::jarvis_resident_bytes_v1(p);
        (n > 0).then(|| ((n as f64 / (1024. * 1024.)) * 10.).round() / 10.)
    });
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    let rss: Option<f64> = None;
    let tts = tts(&cfg);
    let deliveries = deliveries()?;
    let mut rec = vec![];
    let mut add = |id, severity, title, detail: &str, action: Option<&str>| {
        let mut r = json!({"id":id,"severity":severity,"title":title,"detail":detail});
        if let Some(a) = action {
            r["action"] = json!(a);
        }
        rec.push(r);
    };
    if enabled && (!wa || (!aa && active > 0)) {
        add(
            "runtime-restart",
            "action_required",
            "Restart voice runtime",
            if !wa {
                "The watcher is not running."
            } else {
                "Active speech is queued but the audio worker is not running."
            },
            Some("restart-runtime"),
        );
    }
    let rejected = expired + stale;
    if rejected > 0 {
        add(
            "expired-queue",
            "degraded",
            "Remove expired queue entries",
            &format!(
                "{rejected} expired or stale {} waiting.",
                if rejected == 1 {
                    "entry is"
                } else {
                    "entries are"
                }
            ),
            Some("prune-expired"),
        );
    }
    if enabled && tts["ready"] != true {
        add(
            "tts-not-ready",
            "action_required",
            "Review the selected voice",
            "The selected TTS backend is not ready.",
            Some("test-tts"),
        );
    }
    if deliveries.first().is_some_and(|v| {
        v["state"] == "failed" && now.saturating_sub(integer(&v["updated_ts_ms"])) <= 300_000
    }) {
        add(
            "recent-speech-failure",
            "degraded",
            "Test the selected voice",
            "The most recent delivery failed.",
            Some("test-tts"),
        );
    }
    let limit = integer(&cfg["audio_worker_max_rss_mb"]);
    if rss.is_some_and(|r| limit > 0 && r > limit as f64) {
        add(
            "worker-memory-high",
            "degraded",
            "Worker memory is above its limit",
            "The worker will finish its current line and hand off pending speech.",
            None,
        );
    }
    let health = if rec.iter().any(|v| v["severity"] == "action_required") {
        "action_required"
    } else if rec.is_empty() {
        "healthy"
    } else {
        "degraded"
    };
    Ok(
        json!({"version":1,"generated_at_ms":now,"health":health,"recommendations":rec,"deliveries":deliveries,"tts":tts,
       "runtime":{"speech_enabled":enabled,"watcher":{"state":if wa{"running"}else{"stopped"},"pid":wp},
                  "worker":{"state":if aa{"running"}else if idle{"idle"}else{"stopped"},"pid":ap,"rss_mb":rss}},
       "queue":{"total":total,"active":active,"expired":expired,"stale":stale,"oldest_age_ms":oldest,"phase_counts":phases,"max_size":integer(&cfg["max_queue_size"]).max(0)}}),
    )
}
pub(super) fn run(args: &[OsString], bin_dir: &Path) -> Result<u8> {
    let a = Args::parse(args, &["--json"], &[])?;
    if let ["recover", op] = a.pos.as_slice() {
        let (ok, changed, mut summary) = match *op {
            "prune-expired" => {
                let now = files::now_ms();
                match files::prune(|j| !j.is_object() || rejection(j, now).is_none()) {
                    Ok(0) => (
                        true,
                        false,
                        "No expired or stale queue entries were found.".into(),
                    ),
                    Ok(n) => (
                        true,
                        true,
                        format!(
                            "Removed {n} expired or stale queue {}.",
                            if n == 1 { "entry" } else { "entries" }
                        ),
                    ),
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        (false, false, "The runtime queue is busy; try again.".into())
                    }
                    Err(_) => (
                        false,
                        false,
                        "Recovery failed without changing unrelated state.".into(),
                    ),
                }
            }
            "restart-runtime" => {
                let ok = crate::watch::run(&["restart".into()], bin_dir) == Some(ExitCode::SUCCESS);
                (
                    ok,
                    ok,
                    if ok {
                        "Restarted the voice runtime."
                    } else {
                        "The voice runtime restart failed."
                    }
                    .into(),
                )
            }
            "test-tts" => {
                let ok = crate::management::load_config()
                    .and_then(|c| crate::worker::test_speech(&c, "Jarvis line test is ready."))
                    .is_ok();
                (
                    ok,
                    false,
                    if ok {
                        "Played the fixed voice test."
                    } else {
                        "The selected voice test failed."
                    }
                    .into(),
                )
            }
            _ => return Err(invalid("unknown recovery action")),
        };
        let snapshot=build().unwrap_or_else(|_|{
            summary.push_str(" Runtime status refresh is unavailable.");
            json!({"version":1,"generated_at_ms":0,"health":"degraded","runtime":{"speech_enabled":false,"watcher":{"state":"unknown","pid":null},"worker":{"state":"unknown","pid":null,"rss_mb":null}},
                "queue":{"total":0,"active":0,"expired":0,"stale":0,"oldest_age_ms":0,"phase_counts":{},"max_size":0},
                "tts":{"backend":"unknown","ready":false,"reason":"snapshot_failed"},"deliveries":[],"recommendations":[]})
        });
        if a.flag("--json") {
            println!(
                "{}",
                serde_json::to_string_pretty(
                    &json!({"version":1,"ok":ok,"changed":changed,"action":op,"summary":summary,"snapshot":snapshot})
                )?
            );
        } else {
            println!("{summary}");
        }
        return Ok(if ok { 0 } else { 1 });
    }
    if a.pos != ["snapshot"] {
        return Err(invalid("expected diagnostics snapshot"));
    }
    let s = build()?;
    if a.flag("--json") {
        println!("{}", serde_json::to_string_pretty(&s)?);
    } else {
        let q = &s["queue"];
        println!("Jarvis Line diagnostics\nhealth: {}\nwatcher: {}\naudio_worker: {}\nqueue_active: {}\nqueue_rejected: {}\ntts: {} {}",s["health"].as_str().unwrap_or(""),s["runtime"]["watcher"]["state"].as_str().unwrap_or(""),s["runtime"]["worker"]["state"].as_str().unwrap_or(""),q["active"],integer(&q["expired"])+integer(&q["stale"]),s["tts"]["backend"].as_str().unwrap_or("unknown"),if s["tts"]["ready"]==true{"ready"}else{"not ready"});
    }
    Ok(0)
}

#[test]
fn shared_message_ids_do_not_mix_chat_outcomes() {
    let items = group_deliveries(vec![
        json!({"session_id":"a","message_id":"same","event":"queued","reason":"allowed","ts_ms":1}),
        json!({"session_id":"b","message_id":"same","event":"completed","ts_ms":2}),
        json!({"session_id":"a","message_id":"same","event":"failed","ts_ms":3}),
    ]);
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["session_id"], "a");
    assert_eq!(items[0]["state"], "failed");
    assert!(items[0]["reason"].is_null());
    assert_eq!(items[1]["session_id"], "b");
    assert_eq!(items[1]["state"], "completed");
    assert_ne!(items[0]["message_id"], items[1]["message_id"]);
}
