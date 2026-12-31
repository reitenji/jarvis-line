//! One published owner claims under the runtime flock, then plays outside it under the audio flock.
pub(crate) mod jobs;
mod playback;
mod trace;
use crate::watch::digest;
use jarvis_line_native::integrations::rules;
pub(crate) use playback::validate_player;
use serde_json::Value;
use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
pub(crate) use trace::event as trace_event;

const KEY: &str = "__audio_worker__";
const HEARTBEAT: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(50);
const MAX_JSON: u64 = 16 * 1024 * 1024;

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, reason)
}

fn read_json(path: &Path) -> io::Result<Option<Value>> {
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)
    {
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        other => other?,
    };
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > MAX_JSON {
        return Err(invalid("invalid runtime JSON file"));
    }
    let mut bytes = Vec::new();
    file.take(MAX_JSON + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_JSON {
        return Err(invalid("runtime JSON too large"));
    }
    Ok(Some(serde_json::from_slice(&bytes)?))
}

fn lock_file(path: &Path, create: bool, timeout: Duration) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(create)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let st = file.metadata()?;
    if !st.is_file() || st.nlink() != 1 || st.uid() != unsafe { libc::geteuid() } {
        return Err(invalid("invalid runtime lock"));
    }
    let deadline = Instant::now() + timeout;
    loop {
        // SAFETY: the descriptor remains open for the whole critical section.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
            return Ok(file);
        }
        let err = io::Error::last_os_error();
        if !matches!(err.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) {
            return Err(err);
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(ErrorKind::TimedOut, "runtime lock is busy"));
        }
        std::thread::sleep(POLL);
    }
}

fn save(state: &Value, path: &Path, temp: &Path) -> io::Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(temp)?;
    let result = (|| {
        file.write_all(&serde_json::to_vec(state)?)?;
        fs::rename(temp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

fn revision(path: &Path) -> Option<(u64, u64, i64, i64)> {
    let m = fs::metadata(path).ok()?;
    Some((m.ino(), m.len(), m.mtime(), m.mtime_nsec()))
}

fn configuration() -> io::Result<Value> {
    crate::management::load_config().map_err(|_| invalid("invalid worker configuration"))
}

fn limit(cfg: &Value, key: &str, default: f64, invalid: f64) -> f64 {
    cfg.get(key).map_or(default, |v| {
        v.as_f64()
            .or_else(|| v.as_str()?.trim().parse().ok())
            .unwrap_or(invalid)
            .max(0.0)
    })
}

struct Runtime {
    home: PathBuf,
    hooks: PathBuf,
    state: PathBuf,
    queue: PathBuf,
    lock: PathBuf,
    temp: PathBuf,
}
impl Runtime {
    fn new(home: &Path, nonce: &str) -> io::Result<Self> {
        let hooks = crate::location::runtime()?;
        Ok(Self {
            home: home.into(),
            state: hooks.join(".jarvis_line_state.json"),
            queue: hooks.join("jarvis_line_audio_queue.json"),
            lock: hooks.join(".jarvis_line.lock"),
            temp: hooks.join(format!(
                "{}{nonce}.tmp",
                jarvis_line_native::paths::WRITE_PREFIX
            )),
            hooks,
        })
    }
    fn lock(&self) -> io::Result<File> {
        lock_file(&self.lock, false, HEARTBEAT)
    }
    fn owns(state: &Value, nonce: &str) -> bool {
        let record = &state[KEY];
        record["pid"].as_u64() == Some(std::process::id() as u64)
            && record["instance"].as_str() == Some(nonce)
            && record["mode"] == "audio"
    }
    fn revoked(state: &Value) -> bool {
        (!state["__runtime__"].is_null() && !state["__runtime__"].is_object())
            || rules::stopped(state)
            || !matches!(state[KEY]["retiring"], Value::Null | Value::Bool(false))
    }
    fn release(&self, state: &mut Value) -> io::Result<()> {
        state.as_object_mut().expect("owned state").remove(KEY);
        save(state, &self.state, &self.temp)
    }
    fn beat(&self, state: &mut Value) -> io::Result<()> {
        state[KEY]["heartbeat_ts_ms"] = now_ms().into();
        save(state, &self.state, &self.temp)
    }
    fn check(
        &self,
        job: &Value,
        nonce: Option<&str>,
        preview: Option<&Value>,
    ) -> playback::Result<(Value, Value)> {
        use playback::Error::Skip;
        let mut cfg = configuration().map_err(|_| Skip("config_unavailable"))?;
        let now = now_ms();
        let exp = jobs::timestamp(&job["expires_ts_ms"]).map_err(|_| Skip("invalid_expiry"))?;
        if exp != 0 && exp <= now {
            return Err(Skip("expired"));
        }
        let state = if let Some(nonce) = nonce {
            let _l = self.lock().map_err(|_| Skip("runtime_busy"))?;
            let st = read_json(&self.state)
                .map_err(|_| Skip("state_unavailable"))?
                .unwrap_or_default();
            if !Self::owns(&st, nonce) || Self::revoked(&st) {
                return Err(Skip("retired"));
            }
            rules::apply_runtime_cutoff(&mut cfg, rules::runtime_cutoff(&st));
            if rules::repeated(&st, &cfg, job, now) {
                return Err(Skip("repeat"));
            }
            if jobs::priority(jobs::field(job, "phase")) == 2 {
                let q = read_json(&self.queue)
                    .map_err(|_| Skip("queue_unavailable"))?
                    .unwrap_or_default();
                if jobs::cancelled(&q, job, now) {
                    return Err(Skip("cancelled"));
                }
            }
            st
        } else {
            // A sample may have its own assistant level. Keep the live mute, pause
            // and output guards even when the manual voice is at a different level.
            if let Some(reviewed) = preview {
                use jarvis_line_native::audio_output::selected;
                if selected(reviewed) != selected(&cfg) {
                    return Err(Skip("preview_output_changed"));
                }
                if let Some(level) = reviewed.get("volume") {
                    cfg["volume"] = level.clone();
                }
            }
            // A preview has no worker lease, but still responds to Stop Speaking.
            if let Some(st) = read_json(&self.state).map_err(|_| Skip("state_unavailable"))? {
                rules::apply_runtime_cutoff(&mut cfg, rules::runtime_cutoff(&st));
            }
            Value::Null
        };
        jobs::policy_for_job(&cfg, job, now).map_err(Skip)?;
        Ok((cfg, state))
    }
    fn play(
        &self,
        bin: &Path,
        job: &Value,
        nonce: Option<&str>,
        preview: Option<&Value>,
    ) -> playback::Result<()> {
        let tone = preview.and_then(|_| job["preview_chime"].as_str());
        let guard = || {
            let (live, _) = self.check(job, nonce, preview)?;
            if let Some(cfg) = preview.filter(|_| tone.is_some()) {
                if live["final_chime_volume"] != cfg["final_chime_volume"] {
                    return Err(playback::Error::Skip("preview_output_changed"));
                }
            }
            Ok(())
        };
        let audio = self.hooks.join(".jarvis_line_audio.lock");
        let audio_lock = loop {
            guard()?;
            match lock_file(&audio, true, Duration::from_millis(200)) {
                Ok(f) => break f,
                Err(e) if e.kind() == ErrorKind::TimedOut => {
                    if tone.is_some() {
                        return Err(playback::Error::Skip("runtime_busy"));
                    }
                    continue;
                }
                Err(_) => return Err(playback::Error::Before("audio_lock")),
            }
        };
        if let (Some(tone), Some(cfg)) = (tone, preview) {
            guard()?;
            return playback::chime(bin, cfg, tone, &guard);
        }
        let (mut fresh, state) = self.check(job, nonce, preview)?;
        rules::apply_output(&mut fresh, job);
        let cfg = preview.unwrap_or(&fresh);
        jobs::policy_for_job(cfg, job, now_ms()).map_err(playback::Error::Skip)?;
        let text = jobs::field(job, "jarvis_line").trim();
        if text.is_empty() {
            return Err(playback::Error::Skip("empty_line"));
        }
        let alert = rules::notification(cfg, job);
        let voice = preview.is_some() || alert.voice;
        if voice {
            let backend = cfg["tts"].as_str().unwrap_or("kokoro");
            validate_player(backend, cfg).map_err(|_| playback::Error::Before("missing_player"))?;
            crate::library::playback_check(cfg, backend)
                .map_err(|_| playback::Error::Skip("model_unavailable"))?;
        }
        let live_guard = || {
            let (current, _) = self.check(job, nonce, preview)?;
            if nonce.is_some() && rules::notification(&current, job) != alert {
                return Err(playback::Error::Skip("expired"));
            }
            Ok(())
        };
        let _speaking = if nonce.is_some() && preview.is_none() {
            rules::Speaking::for_job(&self.hooks, job)
        } else {
            rules::Speaking::start(&self.hooks)
        };
        if nonce.is_some() {
            let mut meta = rules::details(cfg, job, "allowed");
            meta["queue_delay_ms"] = now_ms()
                .saturating_sub(jobs::timestamp(&job["enqueued_ts_ms"]).unwrap_or_default())
                .max(0)
                .into();
            trace::event(&self.hooks, "speaking", Some(job), meta);
            if let Some(tone) = alert.tone {
                if let Err(e) = playback::chime(bin, cfg, tone, &live_guard) {
                    if !voice || matches!(&e, playback::Error::Skip(_)) {
                        return Err(e);
                    }
                    // An optional chime failure must never retry speech.
                    trace::event(
                        &self.hooks,
                        "chime_failed",
                        Some(job),
                        serde_json::json!({"reason":e.reason()}),
                    );
                }
            }
        }
        if voice {
            live_guard()?;
            let text = rules::spoken_update(&state, cfg, job);
            playback::speak(bin, &self.home, cfg, &text, &live_guard, &audio_lock)?;
        }
        if let Some(nonce) = nonce {
            // Playback has already succeeded. A failed history write cannot retry the line.
            let _ = (|| -> io::Result<()> {
                let _lock = self.lock()?;
                let mut state = read_json(&self.state)?.unwrap_or_default();
                if Self::owns(&state, nonce)
                    && !Self::revoked(&state)
                    && rules::remember(&mut state, cfg, job, now_ms())
                {
                    save(&state, &self.state, &self.temp)?;
                }
                Ok(())
            })();
        }
        Ok(())
    }
}

// Long synthesis/custom commands keep their publication fresh without holding the claim lock.
fn with_heartbeat<T>(rt: &Runtime, nonce: &str, f: impl FnOnce() -> T) -> T {
    std::thread::scope(|scope| {
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        scope.spawn(move || {
            while matches!(
                rx.recv_timeout(HEARTBEAT),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout)
            ) {
                let Ok(_lock) = rt.lock() else { continue };
                let Ok(Some(mut state)) = read_json(&rt.state) else {
                    return;
                };
                if !Runtime::owns(&state, nonce) || Runtime::revoked(&state) {
                    return;
                }
                let _ = rt.beat(&mut state);
            }
        });
        let out = f();
        drop(tx);
        out
    })
}

fn active(bin: &Path, home: &Path, nonce: &str) -> io::Result<()> {
    let rt = Runtime::new(home, nonce)?;
    let mut started = false;
    let mut last_job = Instant::now();
    let mut next_beat = last_job;
    let mut idle_seconds = 60.0;
    let mut over_rss = false;
    let mut warm = jarvis_line_native::voices::WarmVoice::default();
    let mut resident = false;
    loop {
        let lock = rt.lock()?;
        let Some(mut state) = read_json(&rt.state)? else {
            return Ok(());
        };
        if !Runtime::owns(&state, nonce) {
            return Ok(());
        }
        if Runtime::revoked(&state) {
            return rt.release(&mut state);
        }
        let first = !started;
        if first {
            started = true;
        }
        let mut startup_config = None;
        if Instant::now() >= next_beat {
            let cfg = match configuration() {
                Ok(cfg) => cfg,
                Err(err) => {
                    rt.release(&mut state)?;
                    return Err(err);
                }
            };
            idle_seconds = limit(&cfg, "audio_worker_idle_exit_seconds", 60., 300.);
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            {
                let rss = limit(&cfg, "audio_worker_max_rss_mb", 512., 768.);
                over_rss |= rss > 0.
                    && jarvis_line_native::jarvis_resident_bytes_v1(std::process::id() as i32)
                        as f64
                        > rss * 1048576.;
            }
            rt.beat(&mut state)?;
            next_beat = Instant::now() + HEARTBEAT;
            let watching = state["__watcher__"]["heartbeat_ts_ms"]
                .as_i64()
                .is_some_and(|t| (0..30_000).contains(&(now_ms().saturating_sub(t))));
            if !watching {
                warm = Default::default();
            }
            if watching && warm.changed(&cfg) && !over_rss {
                startup_config = Some(cfg);
            } else if !warm.enabled() || !watching {
                jarvis_line_native::voices::release_session();
                resident = false;
            }
            if resident && watching {
                idle_seconds = 0.;
            }
        }
        // A fresh owner may always take one job, even below baseline RSS.
        // Never claim the next job on behalf of a process about to exit.
        let claim = if over_rss && !first {
            Ok(None)
        } else {
            jobs::claim(&rt.queue, &rt.temp, now_ms())
        };
        let job = match claim {
            Ok(job) => job,
            Err(e) => {
                rt.release(&mut state)?;
                return Err(e);
            }
        };
        if first {
            trace::event(
                &rt.hooks,
                "worker_started",
                None,
                serde_json::json!({"pid":std::process::id()}),
            );
        }
        if let Some(job) = job {
            drop(lock);
            let started = Instant::now();
            let result = with_heartbeat(&rt, nonce, || rt.play(bin, &job, Some(nonce), None));
            resident = warm.after_job();
            if let Err(error) = &result {
                if job["assistant_update"] == true {
                    let _ = (|| -> io::Result<()> {
                        let _lock = rt.lock()?;
                        let mut state = read_json(&rt.state)?.unwrap_or_default();
                        if Runtime::owns(&state, nonce)
                            && !Runtime::revoked(&state)
                            && rules::failed_delivery(&mut state, &job, error.reason(), now_ms())
                        {
                            save(&state, &rt.state, &rt.temp)?;
                        }
                        Ok(())
                    })();
                }
            }
            let (name, detail) = match result {
                Ok(()) => (
                    "completed",
                    serde_json::json!({"duration_ms":started.elapsed().as_millis() as u64}),
                ),
                Err(playback::Error::Skip(s)) => {
                    trace::skipped(&configuration().unwrap_or_default(), &job, s)
                }
                Err(e) => ("failed", serde_json::json!({"reason":e.reason()})),
            };
            trace::event(&rt.hooks, name, Some(&job), detail);
            last_job = Instant::now();
            next_beat = last_job;
            continue;
        }
        if over_rss || (idle_seconds > 0.0 && last_job.elapsed().as_secs_f64() >= idle_seconds) {
            let resumed = if over_rss && !first {
                crate::watch::resume_audio(bin, &mut state)
            } else {
                Ok(false)
            };
            if !matches!(resumed, Ok(true)) {
                rt.release(&mut state)?;
            }
            drop(lock);
            trace::event(
                &rt.hooks,
                if over_rss {
                    "worker_rss_exit"
                } else {
                    "worker_idle_exit"
                },
                None,
                serde_json::json!({"pid":std::process::id()}),
            );
            return resumed.map(|_| ());
        }
        let revisions = || (revision(&rt.state), revision(&rt.queue));
        let previous = revisions();
        drop(lock);
        if let Some(cfg) = startup_config {
            resident = with_heartbeat(&rt, nonce, || {
                if crate::library::playback_check(&cfg, cfg["tts"].as_str().unwrap_or("kokoro"))
                    .is_err()
                {
                    jarvis_line_native::voices::release_session();
                    return false;
                }
                jarvis_line_native::voices::warm(&cfg)
            });
            next_beat = Instant::now();
            continue;
        }
        loop {
            std::thread::sleep(POLL);
            if Instant::now() >= next_beat
                || (idle_seconds > 0.0 && last_job.elapsed().as_secs_f64() >= idle_seconds)
                || revisions() != previous
            {
                break;
            }
        }
    }
}

/// Explicit preview uses the normal playback lock/policy but never enqueues or chimes.
pub fn test_speech(cfg: &Value, text: &str) -> Result<(), String> {
    preview_job(cfg, serde_json::json!({"jarvis_line":text}))
}

pub fn test_chime(cfg: &Value, tone: &str) -> Result<(), String> {
    preview_job(cfg, serde_json::json!({"preview_chime":tone}))
}

fn preview_job(cfg: &Value, mut job: Value) -> Result<(), String> {
    job["phase"] = "final".into();
    job["enqueued_ts_ms"] = now_ms().into();
    let home = env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or("HOME unavailable")?;
    let exe = env::current_exe().map_err(|_| "cannot locate native runtime")?;
    let rt = Runtime::new(&home, "preview").map_err(|e| e.to_string())?;
    rt.play(
        exe.parent().ok_or("cannot locate native runtime")?,
        &job,
        None,
        Some(cfg),
    )
    .map_err(|e| match e.reason() {
        "missing_player" => playback::PLAYER_REQUIRED.to_owned(),
        reason => reason.to_owned(),
    })
}
pub fn run(bin_dir: &Path) -> ExitCode {
    let Some(home) = env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    else {
        return ExitCode::FAILURE;
    };
    let Ok(nonce) = env::var("JARVIS_LINE_INSTANCE") else {
        return ExitCode::FAILURE;
    };
    if !bin_dir.is_absolute() || nonce.len() != 32 || !nonce.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return ExitCode::FAILURE;
    }
    match active(bin_dir, &home, &nonce) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("audio-worker: worker stopped ({:?})", err.kind());
            ExitCode::FAILURE
        }
    }
}
