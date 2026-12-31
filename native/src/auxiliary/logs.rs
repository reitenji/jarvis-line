use super::*;
use std::io::{Read, Seek, SeekFrom};

pub(super) const WATCH: &str = "jarvis_line_watcher.log";
pub(super) const AUDIO: &str = "jarvis_line_audio_worker.log";
const LOG_EVENTS:&str="queued-audio skip-queue skip-queue-debounced worker-start worker-idle-exit worker-rss-drained-exit job-skip job-speak job-done job-error watch-start watch-sessions-start watch-recover watch-add watch-drop watch-error launch-ok launch-skip notify-turn-complete notify-skip notify-watchdog audio-worker-launch audio-worker-relaunch audio-worker-skip attention-cancelled backend-fallback speaker-init stream-played stream-fallback tts-warm-ready tts-warm-error command-attempt-error cleanup-error cleanup-run backend-done voice-warm stream-warm final-chime final-chime-error cancel-check-error watcher-start child-reaped stale-watcher-killed stale-audio-worker-killed audio-worker-stale-killed";
fn has(list: &str, s: &str) -> bool {
    list.split_ascii_whitespace().any(|v| v == s)
}
fn decimal(s: &str, precision: usize) -> bool {
    let (a, b) = s.split_once('.').map_or((s, None), |(a, b)| (a, Some(b)));
    !a.is_empty()
        && a.len() <= 12
        && a.bytes().all(|b| b.is_ascii_digit())
        && b.is_none_or(|s| {
            !s.is_empty() && s.len() <= precision && s.bytes().all(|b| b.is_ascii_digit())
        })
}
fn detail(field: &str) -> bool {
    let Some((key, value)) = field.split_once('=') else {
        return has("expired cancelled empty-line cancelled-before-play", field);
    };
    match key {
        "duration_ms" | "queue_delay_ms" | "idle_seconds" | "rss_mb" | "limit_mb"
        | "first_chunk_ms" | "pid" => decimal(value, 3),
        "phase" => has("commentary final attention", value),
        "backend" | "from" | "to" | "fallback_from" => {
            has("system command macos kokoro piper", value)
        }
        "reason" => has(
            "OSError PermissionError FileNotFoundError TimeoutError RuntimeError ValueError",
            value,
        ),
        _ => false,
    }
}
fn redact(line: &str, local: bool) -> String {
    let mut words = line.split_whitespace();
    if let (Some(ts), Some(event)) = (words.next(), words.next()) {
        if (decimal(ts, 9) || millisecond_stamp(ts)) && has(LOG_EVENTS, event) {
            let mut out = format!("{ts} {event}");
            if local {
                for field in words.take_while(|s| detail(s)) {
                    out.push(' ');
                    out.push_str(field);
                }
            }
            return out;
        }
    }
    "[details omitted]".into()
}
// Windows runtime logs use integer milliseconds, legacy logs use seconds.
fn millisecond_stamp(ts: &str) -> bool {
    ts.len() == 13 && ts.bytes().all(|b| b.is_ascii_digit())
}

fn data(name: &str, bytes: u64) -> Result<Option<(String, u64, u64)>> {
    let Some(mut f) = files::read(files::LOGS, name)? else {
        return Ok(None);
    };
    let size = f.metadata()?.len();
    let count = size.min(bytes);
    f.seek(SeekFrom::Start(size - count))?;
    let mut buf = Vec::new();
    f.take(count).read_to_end(&mut buf)?;
    let read = buf.len() as u64;
    let start = if size > count {
        buf.iter()
            .position(|&c| c == b'\n')
            .map_or(buf.len(), |p| p + 1)
    } else {
        0
    };
    Ok(Some((
        String::from_utf8_lossy(&buf[start..]).into_owned(),
        size,
        read,
    )))
}
pub(super) fn log(
    name: &str,
    count: Option<usize>,
    bytes: u64,
    since: Option<i64>,
    local: bool,
) -> Result<(String, Value)> {
    let mode = if count.is_none() { "full" } else { "tail" };
    let Some((text, size, read)) = data(name, bytes)? else {
        return Ok((
            String::new(),
            json!({"exists":false,"truncated":false,"mode":mode}),
        ));
    };
    let total = text.lines().count();
    let skip = count.map_or(0, |c| total.saturating_sub(c));
    let cutoff = since
        .filter(|s| *s != 0)
        .map(|s| (files::now_ms() / 1000).saturating_sub(s) as f64);
    let mut out = String::new();
    for s in text.lines().skip(skip) {
        if let (Some(c), Some(t)) = (
            cutoff,
            s.split_whitespace().next().and_then(|t| {
                t.parse::<f64>()
                    .ok()
                    .map(|n| if millisecond_stamp(t) { n / 1000.0 } else { n })
            }),
        ) {
            if t < c {
                continue;
            }
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&redact(s, local));
        if out.len() > 32 * 1024 * 1024 {
            return Err(io::Error::other("report exceeds output limit"));
        }
    }
    Ok((
        out,
        json!({"exists":true,"truncated":size>bytes,"mode":mode,"size_bytes":size,"included_bytes":read,"lines":total-skip}),
    ))
}
pub(super) fn tail(args: &[OsString]) -> Result<()> {
    let a = Args::parse(args, &[], &["--lines"])?;
    let target = match a.pos.as_slice() {
        ["tail"] => "all",
        ["tail", t] => *t,
        _ => return Err(invalid("expected logs tail")),
    };
    let count = match a.int("--lines", 80)? {
        0 => 80,
        n => n.max(0) as usize,
    };
    let names: &[&str] = match target {
        "all" => &[WATCH, AUDIO],
        "watcher" => &[WATCH],
        "audio" => &[AUDIO],
        _ => return Err(invalid("unknown target")),
    };
    for name in names {
        let (text, _) = log(name, Some(count), 5_000_000, None, true)?;
        #[cfg(unix)]
        println!(
            "==> {} <==",
            crate::location::active_path(files::LOGS)
                .map_err(io::Error::other)?
                .join(name)
                .display()
        );
        #[cfg(windows)]
        println!("==> {name} <==");
        if !text.is_empty() {
            println!("{text}");
        }
    }
    Ok(())
}
fn hex(value: &str, n: usize) -> bool {
    value.len() == n
        && value
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}
fn safe_event(v: Value) -> Option<Value> {
    let name = v["event"].as_str()?;
    if !has("received queued skipped expired cancelled speaking completed failed worker_started worker_idle_exit worker_rss_exit hook_skipped",name){return None;}
    let mut out = json!({"event":name,"ts_ms":v["ts_ms"].as_u64()?});
    for (k, x) in v.as_object()? {
        let s = x.as_str().unwrap_or("");
        let safe=match k.as_str(){
            "session_id"=>hex(s,12),"message_id"=>hex(s,20),
            "pid"|"queue_delay_ms"|"duration_ms"|"rss_mb"|"limit_mb"|"idle_seconds"=>x.is_number(),
            "attention_type"=>x.is_null()||has("input_required permission_request",s),
            "phase"=>has("final final_answer commentary attention",s),
            "backend"|"fallback_from"=>has("system macos command piper kokoro",s),
            "source"=>has("codex claude gemini",s),
            "reason"=>has("runtime_stopped attention_disabled quiet_day quiet_hours speak_mode debounced empty_line expired cancelled speech_disabled auto_review guardian_subagent OSError PermissionError RuntimeError ValueError TimeoutError FileNotFoundError",s),
            _=>false,
        };
        if safe {
            out[k] = x.clone();
        }
    }
    crate::delivery::copy_decision(&v, &mut out);
    Some(out)
}
pub(super) fn events(limit: usize) -> Result<Vec<Value>> {
    let Some((text, _, _)) = data("jarvis_line_trace.jsonl", 512 * 1024)? else {
        return Ok(vec![]);
    };
    let mut result = text
        .lines()
        .rev()
        .take(limit)
        .filter_map(|s| serde_json::from_str(s).ok().and_then(safe_event))
        .collect::<Vec<_>>();
    result.reverse();
    Ok(result)
}
pub(super) fn trace(args: &[OsString]) -> Result<()> {
    let a = Args::parse(args, &["--json", "--clear"], &["--limit"])?;
    if !a.pos.is_empty() {
        return Err(invalid("unexpected trace argument"));
    }
    let count = match a.int("--limit", 20)? {
        0 => 20,
        n => n.clamp(1, 500) as usize,
    };
    if a.flag("--clear") {
        files::clear_trace()?;
        println!("Cleared Jarvis Line trace.");
        return Ok(());
    }
    let items = events(count)?;
    if a.flag("--json") {
        println!("{}", serde_json::to_string_pretty(&items)?);
        return Ok(());
    }
    println!("Jarvis Line trace");
    if items.is_empty() {
        println!("No trace events recorded.");
    }
    for v in items {
        print!("- {} {}", v["ts_ms"], v["event"].as_str().unwrap_or(""));
        for (k, x) in v
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(k, _)| !matches!(k.as_str(), "ts_ms" | "event"))
        {
            print!(
                " {k}={}",
                if x.is_null() {
                    "None".into()
                } else {
                    x.as_str().map_or_else(|| x.to_string(), str::to_owned)
                }
            );
        }
        println!();
    }
    Ok(())
}
