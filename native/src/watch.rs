//! Native Codex and Claude Code supervisor. A live PID alone never authorizes a state mutation.
mod antigravity;
mod attention;
mod claude;
mod claude_events;
use jarvis_line_native::integrations::{
    self,
    rules::{apply_runtime_cutoff, runtime_cutoff, stopped},
    CodexOrigin,
};
use std::io::{Seek, SeekFrom};
#[cfg(test)]
mod event_tests;
mod events;
mod retention;
pub(crate) mod session;
mod store;
mod update;
use crate::worker::jobs;
use crate::worker::trace_event;
use events::{action, permission, Action};
use jarvis_line_native::{discovery, tail::Tail};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant};
use store::{invalid, nonce, now, Store, QUEUE, STATE};

pub(crate) fn resume_pending(state: &Value) -> bool {
    update::pending(state, None, now())
}

const WATCH: &str = "__watcher__";
const AUDIO: &str = "__audio_worker__";
const WINDOW: i64 = 8 * 3600 * 1000;

pub(crate) fn digest(parts: &[&str], chars: usize) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(parts.join("\0").as_bytes()))[..chars.min(64)].into()
}

fn live(record: &Value) -> bool {
    crate::auxiliary::process_running(&record["pid"])
}
fn owned(s: &Value, id: &str) -> bool {
    s[WATCH]["pid"] == std::process::id()
        && s[WATCH]["instance"] == id
        && matches!(s[WATCH]["mode"].as_str(), Some("supervisor" | "file"))
}
// The retiring owner holds the runtime lock. Publish its successor directly,
// without making an empty worker slot visible to status readers.
pub(crate) fn resume_audio(bin: &Path, state: &mut Value) -> io::Result<bool> {
    let store = Store::open()?;
    if !store.load(QUEUE)?["jobs"]
        .as_array()
        .is_some_and(|jobs| !jobs.is_empty())
    {
        return Ok(false);
    }
    state.as_object_mut().ok_or_else(invalid)?.remove(AUDIO);
    spawn(&store, state, bin, AUDIO)?;
    Ok(true)
}
fn spawn(store: &Store, s: &mut Value, bin: &Path, key: &str) -> io::Result<()> {
    if stopped(s) {
        return Ok(());
    }
    let (cmd, mode, ttl) = if key == WATCH {
        ("watch-sessions", "supervisor", 30_000)
    } else {
        ("audio-worker", "audio", 120_000)
    };
    if live(&s[key]) {
        if s[key]["mode"] == mode
            && s[key]["instance"].is_string()
            && s[key]["retiring"] != true
            && s[key]["heartbeat_ts_ms"]
                .as_i64()
                .is_some_and(|t| (0..=ttl).contains(&now().saturating_sub(t)))
        {
            return Ok(());
        }
        if s[key]["instance"].is_string() {
            s[key]["retiring"] = true.into();
            store.save(STATE, s)?;
        }
        return Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            "previous owner still running",
        ));
    }
    let id = nonce()?;
    let mut command = Command::new(bin.join("jarvis-line"));
    command
        .arg(cmd)
        .env("JARVIS_LINE_INSTANCE", &id)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() < 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            }
        });
    }
    let child = command.spawn()?;
    let t = now();
    s[key] =
        json!({"pid":child.id(),"instance":id,"mode":mode,"started_ts":t/1000,"heartbeat_ts_ms":t});
    store.save(STATE, s)
}
fn claude_root(store: &Store) -> PathBuf {
    store.home.join(".claude/projects")
}
fn is_claude(store: &Store, p: &Path) -> bool {
    claude_root(store)
        .canonicalize()
        .is_ok_and(|base| p.starts_with(base))
}
fn candidates(store: &Store, s: &Value, only: Option<&str>) -> Vec<PathBuf> {
    let Ok(cfg) = store.config() else {
        return Vec::new();
    };
    scan_candidates(store, s, only, &cfg, &mut |_, _| {})
}
fn scan_candidates(
    store: &Store,
    s: &Value,
    only: Option<&str>,
    cfg: &Value,
    directory: &mut impl FnMut(&Path, &std::fs::Metadata),
) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if integrations::enabled(cfg, "codex") {
        roots.push((store.home.join(".codex/sessions"), 32, false));
    }
    if only.is_none() && integrations::enabled(cfg, "claude") {
        roots.push((
            claude_root(store),
            if integrations::subagents(cfg, "claude") {
                3
            } else {
                1
            },
            true,
        ));
    }
    let mut ids: Vec<String> = match only {
        Some(id) => vec![id.into()],
        None => s["__runtime__"]["active_thread_ids"]
            .as_object()
            .into_iter()
            .flat_map(|o| o.keys().cloned())
            .collect(),
    };
    if only.is_none() {
        if let Ok(id) = std::env::var("CODEX_THREAD_ID") {
            ids.push(id)
        }
    }
    for id in &mut ids {
        id.retain(|c| c.is_ascii_alphanumeric() || c == '-');
    }
    let ids: Vec<_> = ids
        .iter()
        .map(String::as_str)
        .filter(|s| !s.is_empty())
        .collect();
    let mut paths = HashMap::new();
    for (root, depth, claude) in roots {
        let Ok(base) = root.canonicalize() else {
            continue;
        };
        discovery::walk_observed(
            &root,
            &ids,
            if only.is_some() {
                f64::INFINITY
            } else {
                (now() - WINDOW) as f64 / 1000.0
            },
            &mut 100_000,
            depth,
            &mut *directory,
            &mut |p, m, a| {
                if let Ok(real) = p.canonicalize() {
                    if real.starts_with(&base)
                        && (!claude || integrations::claude_key(&base, &real).is_some())
                    {
                        let rank = paths.entry(real).or_insert((false, m));
                        rank.0 |= a;
                    }
                }
                true
            },
        );
    }
    let mut paths: Vec<_> = paths.into_iter().collect();
    paths.sort_by(|a, b| {
        b.1 .0
            .cmp(&a.1 .0)
            .then_with(|| b.1 .1.total_cmp(&a.1 .1))
            .then(a.0.cmp(&b.0))
    });
    paths.into_iter().map(|(p, _)| p).collect()
}

type Revision = (u64, u64, i64, i64);
fn revision(m: &std::fs::Metadata) -> Revision {
    (m.dev(), m.ino(), m.mtime(), m.mtime_nsec())
}
#[derive(Default)]
struct Catalog {
    dirs: Vec<(PathBuf, Revision)>,
    paths: Vec<PathBuf>,
    active: Value,
    scanned: Option<Instant>,
    sources: [bool; 3],
}
impl Catalog {
    fn current(&mut self, store: &Store, state: &Value, cfg: &Value) -> &[PathBuf] {
        let sources = [
            integrations::enabled(cfg, "codex"),
            integrations::enabled(cfg, "claude"),
            integrations::subagents(cfg, "claude"),
        ];
        let active = &state["__runtime__"]["active_thread_ids"];
        // Appending to a cold file need not touch its parent directory. A periodic
        // sweep catches that case and reconciles any directories beyond the probe budget.
        if self
            .scanned
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(30))
            || self.sources != sources
            || self.active != *active
            || self.dirs.is_empty()
            || self
                .dirs
                .iter()
                .any(|(p, r)| p.symlink_metadata().map(|m| revision(&m)).ok() != Some(*r))
        {
            self.dirs.clear();
            self.paths = scan_candidates(store, state, None, cfg, &mut |p, m| {
                if self.dirs.len() < 4096 {
                    self.dirs.push((p.into(), revision(m)))
                }
            });
            self.sources = sources;
            self.active = active.clone();
            self.scanned = Some(Instant::now());
        }
        &self.paths
    }
}
fn session_key(p: &Path) -> String {
    source_key(p, "codex")
}
fn source_key(p: &Path, source: &str) -> String {
    let name = p.file_name().unwrap_or_default().as_encoded_bytes();
    for w in name.windows(36).rev() {
        if w.iter().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                *b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        }) {
            return format!(
                "{source}:{}",
                String::from_utf8_lossy(w).to_ascii_lowercase()
            );
        }
    }
    format!("{source}:file-{}", digest(&[&p.to_string_lossy()], 32))
}
fn read_file(p: &Path) -> io::Result<File> {
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(p)?;
    if !f.metadata()?.is_file() {
        return Err(invalid());
    }
    Ok(f)
}
fn recent(f: &File, limit: usize) -> io::Result<(u64, Vec<u8>)> {
    recent_to(f, f.metadata()?.len(), limit)
}
fn recent_to(f: &File, end: u64, limit: usize) -> io::Result<(u64, Vec<u8>)> {
    let start = end.saturating_sub(limit as u64);
    let mut buf = vec![0; (end - start) as usize];
    f.read_exact_at(&mut buf, start)?;
    Ok((start, buf))
}
struct Session {
    tail: Tail,
    key: String,
    mark: String,
    dev: u64,
    ino: u64,
    dirty: bool,
    claude: bool,
    claude_cwd: Option<PathBuf>,
    claude_role: Option<&'static str>,
    origin: CodexOrigin,
    initial_end: u64,
}
impl Session {
    fn open(
        path: &Path,
        s: &mut Value,
        cfg: &Value,
        read_existing: bool,
        single: bool,
        claude: bool,
    ) -> io::Result<(Self, Option<(Value, Action)>)> {
        let mut f = read_file(path)?;
        let m = f.metadata()?;
        let key = source_key(path, if claude { "claude" } else { "codex" });
        let mark = digest(&[&path.to_string_lossy()], 32);
        let old = &s["__watch_offsets__"][&mark];
        let mut recover = None;
        let mut recovered_offset = None;
        let mut recovered_event = None;
        let resume = old["dev"] == m.dev()
            && old["ino"] == m.ino()
            && old["offset"].as_u64().is_some_and(|v| v <= m.len());
        let offset = if resume {
            old["offset"].as_u64().unwrap()
        } else if read_existing {
            0
        } else if single {
            m.len()
        } else {
            let end = old["cold_end"]
                .as_u64()
                .filter(|v| old["dev"] == m.dev() && old["ino"] == m.ino() && *v <= m.len())
                .unwrap_or(m.len());
            let (start, buf) = recent_to(&f, end, 256 * 1024)?;
            let complete = buf
                .iter()
                .rposition(|b| *b == b'\n')
                .map_or(if start == 0 { 0 } else { buf.len() }, |i| i + 1);
            let first = if start == 0 {
                0
            } else {
                buf.iter()
                    .position(|b| *b == b'\n')
                    .map_or(complete, |i| i + 1)
            };
            let mut line_start = start + complete as u64;
            for line in buf[first..complete].split(|b| *b == b'\n').rev() {
                if line.is_empty() {
                    continue;
                }
                line_start = line_start.saturating_sub(line.len() as u64 + 1);
                let Ok(event) = serde_json::from_slice::<Value>(line) else {
                    continue;
                };
                if !event.is_object() {
                    continue;
                }
                if claude && !claude_events::conversational(&event) {
                    continue;
                }
                if !events::fresh(&event, now() - 300_000) {
                    break;
                }
                let parsed = if claude {
                    claude_events::action(&event, cfg)
                } else {
                    action(&event, cfg)
                };
                if let Some(a @ Action::Speak { kind: None, .. }) = parsed {
                    recovered_offset = Some(line_start);
                    recovered_event = Some(event);
                    recover = Some(a);
                    break;
                }
                if claude {
                    break;
                }
                // The legacy recovery considers only the last eligible payload,
                // even when it is an unmarked reply, a user message, or a tool result.
                if (event["type"] == "response_item"
                    && event["payload"].as_object().is_some_and(|p| !p.is_empty()))
                    || event["payload"]["type"] == "agent_message"
                    || [&event["message"], &event["item"]]
                        .iter()
                        .any(|p| p["role"] == "assistant" || p["type"] == "message")
                {
                    break;
                }
            }
            start + complete as u64
        };
        let mut origin = CodexOrigin::default();
        if !claude {
            if let Some(at) = recovered_offset {
                f.seek(SeekFrom::Start(at))?;
                if !CodexOrigin::from_file(&mut f)?
                    .accepts(&Value::Null, integrations::subagents(cfg, "codex"))
                {
                    recover = None;
                }
            }
            f.seek(SeekFrom::Start(offset))?;
            origin = CodexOrigin::from_file(&mut f)?;
            if resume {
                origin.restore_summary(old);
            } else if let (Some(v), Some(a)) = (&recovered_event, &recover) {
                events::accepts_output(&mut origin, v, a);
            }
        }
        let claude_cwd = if claude {
            f.seek(SeekFrom::Start(offset))?;
            integrations::rules::recent_cwd(&mut f, true)?
        } else {
            None
        };
        let child = if claude {
            path.parent()
                .and_then(Path::file_name)
                .is_some_and(|v| v == "subagents")
                || recovered_event
                    .as_ref()
                    .is_some_and(claude_events::sidechain)
        } else {
            origin.is_child()
        };
        let since = integrations::active_since(cfg, if claude { "claude" } else { "codex" }, child);
        let claude_role = recovered_event
            .as_ref()
            .and_then(integrations::rules::speakers::role);
        if since > 0
            && recovered_event
                .as_ref()
                .is_some_and(|v| !events::fresh(v, since))
        {
            recover = None;
        }
        let session = Self {
            initial_end: m.len(),
            origin,
            claude_cwd,
            claude_role,
            tail: Tail::from_offset(f, offset),
            key,
            mark,
            dev: m.dev(),
            ino: m.ino(),
            dirty: false,
            claude,
        };
        session.checkpoint(s);
        Ok((session, recovered_event.zip(recover)))
    }
    fn child(&self, record: &Value) -> bool {
        self.origin.is_child()
            || self.key.contains("/agent:")
            || self.claude && claude_events::sidechain(record)
    }
    fn publish(
        &self,
        store: &Store,
        bin: &Path,
        state: &mut Value,
        (record, action): (Value, Action),
        cfg: &Value,
        observed_ms: i64,
    ) -> io::Result<bool> {
        let cwd = self.claude_cwd.as_deref().or(self.origin.cwd());
        let project = integrations::rules::project(cfg, cwd);
        let child = self.child(&record);
        let origin = events::Origin::record(&self.mark, child, project, observed_ms)
            .in_folder(cwd)
            .with_role(self.origin.role().or(self.claude_role));
        events::finish(store, bin, state, &self.key, action, cfg, origin)
    }
    fn checkpoint(&self, s: &mut Value) {
        // A restart re-reads only the incomplete suffix, never a delivered record.
        let pos = self.tail.offset() - self.tail.pending() as u64;
        let checkpoint = &mut s["__watch_offsets__"][&self.mark];
        *checkpoint = json!({"dev":self.dev,"ino":self.ino,"offset":pos,"updated_ts_ms":now()});
        self.origin.checkpoint_summary(checkpoint);
    }
}
fn active(s: &Value, id: &str) -> bool {
    owned(s, id) && !stopped(s) && s[WATCH]["retiring"] != true
}
fn supervise(
    store: &Store,
    bin: &Path,
    id: &str,
    file: Option<&Path>,
    read_existing: bool,
) -> io::Result<()> {
    // The launcher publishes our PID/nonce before releasing this lock.
    let mut outstanding = HashMap::<String, i64>::new();
    {
        let _lock = store.lock()?;
        let mut state = store.state()?;
        if !active(&state, id) {
            return Ok(());
        }
        store.scrub_legacy()?;
        events::recover_handoff(store, &mut state)?;
        if let Some(inputs) = state["__watch_inputs__"].as_object() {
            outstanding.extend(
                inputs
                    .iter()
                    .filter_map(|(k, t)| Some((k.clone(), t.as_i64()?)))
                    .filter(|(_, t)| *t >= now() - 30_000),
            );
        }
        // Adopt an unclaimed input prompt from an older producer after an upgrade.
        if let Some(jobs) = store.load(QUEUE)?["jobs"].as_array() {
            for j in jobs
                .iter()
                .filter(|j| j["attention_type"] == "input_required")
            {
                if let (Some(k), Some(t), Some(ts)) = (
                    j["session_key"].as_str(),
                    j["correlation_token"].as_str(),
                    j["enqueued_ts_ms"].as_i64(),
                ) {
                    if ts >= now() - 30_000 {
                        outstanding.insert(digest(&[k, "input_required", t], 24), ts);
                    }
                }
            }
        }
    }
    let mut handles = BTreeMap::<PathBuf, Session>::new();
    let mut refresh = None;
    let mut catalog = Catalog::default();
    let mut maintenance = None;
    let mut last_heartbeat = None;
    let mut warm = jarvis_line_native::voices::WarmVoice::default();
    let mut cfg = store.config()?;
    loop {
        let mut busy = false;
        if refresh.is_none_or(|t: Instant| t.elapsed() >= Duration::from_secs(2)) {
            let snap = store.state()?;
            if !active(&snap, id) {
                break;
            }
            cfg = update::listening_config(store, runtime_cutoff(&snap))?;
            crate::legacy_voice::apply(&store.home, &mut cfg);
            let paths = match file {
                Some(p) => vec![p.canonicalize()?],
                None => catalog.current(store, &snap, &cfg).to_vec(),
            };
            let keys: std::collections::HashSet<_> = paths.iter().collect();
            handles.retain(|p, h| {
                keys.contains(p)
                    && p.metadata().is_ok_and(|m| {
                        m.dev() == h.dev && m.ino() == h.ino && m.len() >= h.tail.offset()
                    })
            });
            for p in paths {
                if handles.contains_key(&p) {
                    continue;
                }
                let _lock = store.lock()?;
                let mut s = store.state()?;
                if !active(&s, id) {
                    break;
                }
                apply_runtime_cutoff(&mut cfg, runtime_cutoff(&s));
                let claude = is_claude(store, &p);
                let (mut h, recover) =
                    match Session::open(&p, &mut s, &cfg, read_existing, file.is_some(), claude) {
                        Ok(v) => v,
                        Err(e) if file.is_some() => return Err(e),
                        Err(_) => continue,
                    };
                if claude {
                    let root = claude_root(store).canonicalize()?;
                    let Some((key, _)) = integrations::claude_key(&root, &p) else {
                        continue;
                    };
                    h.key = key;
                }
                if let Some(a) = recover {
                    // Freeze the cold scan boundary, not its completed offset. If publication
                    // fails, retry the same bounded freshness check even after another append.
                    s["__watch_offsets__"][&h.mark] = json!({"dev":h.dev,"ino":h.ino,"cold_end":h.tail.offset(),"updated_ts_ms":now()});
                    store.save(STATE, &s)?;
                    h.checkpoint(&mut s);
                    h.publish(store, bin, &mut s, a, &cfg, now())?;
                } else {
                    store.save(STATE, &s)?;
                }
                store.log("watch-add", &h.key);
                handles.insert(p, h);
            }
            refresh = Some(Instant::now());
        }
        if maintenance.is_none_or(|t: Instant| t.elapsed() >= Duration::from_secs(1)) {
            while unsafe { libc::waitpid(-1, std::ptr::null_mut(), libc::WNOHANG) } > 0 {}
            let _lock = store.lock()?;
            let mut s = store.state()?;
            if !active(&s, id) {
                break;
            }
            // Stay well below the 30-second owner timeout. Dirty checkpoints
            // and queue recovery still run on the one-second maintenance tick.
            let mut persist =
                last_heartbeat.is_none_or(|t: Instant| t.elapsed() >= Duration::from_secs(5));
            let ts = now();
            outstanding.retain(|_, updated| *updated >= ts - 30_000);
            for h in handles.values_mut().filter(|h| h.dirty) {
                h.checkpoint(&mut s);
                h.dirty = false;
                persist = true;
            }
            if let Some(offsets) = s["__watch_offsets__"].as_object_mut() {
                let count = offsets.len();
                let attached: std::collections::HashSet<_> =
                    handles.values().map(|h| h.mark.as_str()).collect();
                offsets.retain(|k, v| {
                    attached.contains(k.as_str())
                        || v["updated_ts_ms"].as_i64().unwrap_or(0) >= ts - WINDOW
                });
                persist |= offsets.len() != count;
            }
            if persist {
                s[WATCH]["heartbeat_ts_ms"] = ts.into();
                store.save(STATE, &s)?;
                last_heartbeat = Some(Instant::now());
            }
            if warm.changed(&cfg)
                || (cfg["speech_enabled"] != false
                    && store.load(QUEUE)?["jobs"]
                        .as_array()
                        .is_some_and(|j| !j.is_empty()))
            {
                let _ = spawn(store, &mut s, bin, AUDIO);
            }
            maintenance = Some(Instant::now());
        }
        let mut broken = Vec::new();
        for (p, h) in &mut handles {
            let mut candidate = None;
            let claude = h.claude;
            let backfill = h.tail.offset() - (h.tail.pending() as u64) < h.initial_end;
            match h.tail.poll(|line| {
                if let Ok(v) = serde_json::from_slice(line) {
                    // Reject copied history here. Apply the child toggle with the
                    // live config below, not the previous directory scan's copy.
                    let accepted = claude || h.origin.accepts(&v, true);
                    if accepted {
                        let action = if claude {
                            if let Some(path) = integrations::rules::cwd(&v) {
                                h.claude_cwd = Some(path.into());
                            }
                            // Only a dedicated agent transcript can carry a role across records.
                            let role = integrations::rules::speakers::role(&v);
                            h.claude_role = if h.key.contains("/agent:") {
                                role.or(h.claude_role)
                            } else {
                                role
                            };
                            claude_events::action(&v, &cfg)
                        } else {
                            action(&v, &cfg)
                        };
                        candidate = action.map(|a| (v, a));
                    }
                }
            }) {
                Err(_) => {
                    broken.push(p.clone());
                    continue;
                }
                Ok(false) => continue,
                Ok(true) => busy = true,
            }
            h.dirty = true;
            let Some((record, a)) = candidate else {
                continue;
            };
            // Most tool results aren't answers. Skip config I/O, but don't consume
            // a matching prompt until the live policy and freshness checks pass.
            let cancellation = if let Action::Cancel(token) = &a {
                if outstanding.is_empty() {
                    continue;
                }
                let key = digest(&[&h.key, "input_required", token], 24);
                if !outstanding.contains_key(&key) {
                    continue;
                }
                Some(key)
            } else {
                None
            };
            // Config may have changed between directory refreshes. Fence admission
            // against a mute or a delayed write from before reactivation.
            let observed_ms = now();
            let mut live_cfg = store.config()?;
            let _lock = store.lock()?;
            let mut s = store.state()?;
            if !active(&s, id) {
                return Ok(());
            }
            // Stop Speaking can move the cutoff while this watcher stays alive.
            apply_runtime_cutoff(&mut live_cfg, runtime_cutoff(&s));
            let source = if claude { "claude" } else { "codex" };
            let child = h.child(&record);
            let since = integrations::transcript_since(&live_cfg, source, child, observed_ms);
            if !integrations::enabled(&live_cfg, source)
                || child && !integrations::subagents(&live_cfg, source)
                || since > 0
                    && (backfill || !record["timestamp"].is_null())
                    && !events::fresh(&record, since)
            {
                continue;
            }
            if !claude && !events::accepts_output(&mut h.origin, &record, &a) {
                continue;
            }
            if let Some(key) = cancellation {
                outstanding.remove(&key);
            }
            let input = match &a {
                Action::Speak {
                    kind: Some("input_required"),
                    token: Some(t),
                    ..
                } => Some(digest(&[&h.key, "input_required", t], 24)),
                _ => None,
            };
            h.checkpoint(&mut s);
            h.dirty = false;
            if h.publish(store, bin, &mut s, (record, a), &live_cfg, observed_ms)? {
                if let Some(input) = input {
                    outstanding.insert(input, now());
                }
            }
        }
        for p in broken {
            handles.remove(&p);
        }
        if !busy {
            std::thread::sleep(Duration::from_millis(150));
        }
    }
    Ok(())
}
fn stop(store: &Store, target: Option<&str>) -> io::Result<()> {
    let _lock = store.lock()?;
    let mut s = store.state()?;
    if target.is_some() && (stopped(&s) || !live(&s[WATCH]) || s[WATCH]["retiring"] == true) {
        if update::clear(&mut s) {
            store.save(STATE, &s)?;
        }
        return Ok(());
    }
    update::pause(&mut s, target, now());
    for k in [WATCH, AUDIO] {
        if !live(&s[k]) {
            s.as_object_mut().unwrap().remove(k);
        } else if s[k]["instance"].is_string() {
            s[k]["retiring"] = true.into();
        }
    }
    store.save(STATE, &s)
}
fn launch(store: &Store, bin: &Path, explicit: bool) -> io::Result<()> {
    launch_for(store, bin, explicit, None)
}
// SessionStart can arrive before the first transcript exists.
fn launch_for(store: &Store, bin: &Path, explicit: bool, session: Option<&str>) -> io::Result<()> {
    launch_checked(store, bin, explicit, session, None)
}

fn launch_checked(
    store: &Store,
    bin: &Path,
    explicit: bool,
    session: Option<&str>,
    restore: Option<&[&str]>,
) -> io::Result<()> {
    let cfg = store.config()?;
    let deadline = Instant::now() + Duration::from_secs(6);
    loop {
        let lock = store.lock()?;
        let mut s = store.state()?;
        if let Some(args) = restore {
            if !update::pending(&s, args.first().copied(), now()) {
                return Ok(());
            }
        }
        let resuming = stopped(&s);
        if resuming {
            if !explicit {
                return Ok(());
            }
            if [WATCH, AUDIO].iter().any(|k| live(&s[*k])) {
                if Instant::now() >= deadline {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "previous runtime still active",
                    ));
                }
                drop(lock);
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            if restore.is_some() {
                // The version and the rollback target were checked under this lock.
                update::enable(&mut s, now());
            } else {
                update::enable_manual(&mut s, now());
            }
        }
        let thread = std::env::var("CODEX_THREAD_ID").ok();
        if let Some(t) = session.or(thread.as_deref()) {
            if events::safe_id(t) {
                let ids = &mut s["__runtime__"]["active_thread_ids"];
                if !ids.is_object() {
                    *ids = json!({});
                }
                ids.as_object_mut()
                    .unwrap()
                    .retain(|_, v| v.as_i64().unwrap_or(0) >= now() - WINDOW);
                ids[t] = now().into();
            }
        }
        if resuming {
            // Publish consent and the new owner together. A failed spawn must leave
            // the previous stop or update handoff intact for the next session.
            return spawn(store, &mut s, bin, WATCH);
        }
        store.save(STATE, &s)?;
        drop(lock);
        if !explicit
            && session.is_none()
            && scan_candidates(store, &s, None, &cfg, &mut |_, _| {}).is_empty()
        {
            store.log("launch-skip", "");
            return Ok(());
        }
        let _lock = store.lock()?;
        let mut s = store.state()?;
        return spawn(store, &mut s, bin, WATCH);
    }
}
pub fn run(args: &[OsString], bin_dir: &Path) -> Option<ExitCode> {
    let words: Vec<_> = args.iter().map(|a| a.to_str().unwrap_or("")).collect();
    let mode = match words.as_slice() {
        ["start"] | ["start", "--test"] => "start",
        ["stop"] => "stop",
        ["watcher", "--stop-speaking"] => "stop-speaking",
        ["watcher", "--pause-for-update", _] => "pause-update",
        ["watcher", "--resume-after-update"] | ["watcher", "--rollback-update", _] => {
            "restore-update"
        }
        ["restart"] | ["restart", "--test"] => "restart",
        ["watcher", "--launch"] | ["session-start"] => "launch",
        ["watch-sessions"]
        | ["watch-sessions", "--read-existing"]
        | ["watcher", "--watch-sessions"]
        | ["watcher", "--watch-sessions", "--read-existing"]
        | ["watcher", "--watch-file", _]
        | ["watcher", "--watch-file", _, "--read-existing"] => "supervise",
        ["permission-request"] => "permission",
        ["claude-hook", "SessionStart" | "Stop" | "PermissionRequest"] => "claude-hook",
        ["antigravity-hook", "Stop" | "PostInvocation"] => "antigravity-hook",
        ["emit", ..] => "emit",
        ["watcher", "--notify"] | ["notify"] | ["notify", _] | ["watcher", "--notify", _] => {
            "notify"
        }
        _ => return None,
    };
    let res = (|| -> io::Result<()> {
        if mode == "antigravity-hook" {
            match Store::open() {
                Ok(store) => {
                    if antigravity::hook(&store, bin_dir, words[1]).is_err() {
                        store.log("antigravity-hook-error", words[1]);
                    }
                }
                Err(_) => antigravity::discard_input(),
            }
            antigravity::respond();
            return Ok(());
        }
        if mode == "claude-hook" {
            if !crate::management::stored_config()
                .is_ok_and(|cfg| integrations::enabled(&cfg, "claude"))
            {
                claude::discard_input();
                return Ok(());
            }
            if let Ok(store) = Store::open() {
                if claude::hook(&store, bin_dir, words[1]).is_err() {
                    store.log("claude-hook-error", words[1]);
                }
            } else {
                claude::discard_input();
            }
            return Ok(());
        }
        let store = Store::open()?;
        match mode {
            "emit" => events::emit(&store, bin_dir, &words[1..]),
            "start" | "restart" => {
                if mode == "restart" {
                    // A running listener hands pending work to the same version.
                    stop(&store, Some(env!("CARGO_PKG_VERSION")))?;
                }
                launch(&store, bin_dir, true)?;
                if words.get(1) == Some(&"--test")
                    && !Command::new(bin_dir.join("jarvis-line"))
                        .args(["tts", "test", "--text", "This is a voice preview."])
                        .status()?
                        .success()
                {
                    return Err(io::Error::other("voice test failed"));
                }
                Ok(())
            }
            "stop" => stop(&store, None),
            "stop-speaking" => {
                // Transient playback control never writes or claims user settings.
                let _lock = store.lock()?;
                let mut state = store.state()?;
                let cutoff = now().max(runtime_cutoff(&state));
                state["__runtime__"]["silence_before_ms"] = cutoff.into();
                store.save(STATE, &state)?;
                println!("{}", json!({"silence_before_ms":cutoff}));
                Ok(())
            }
            "pause-update" => stop(&store, Some(words[2])),
            "restore-update" => launch_checked(&store, bin_dir, true, None, Some(&words[2..])),
            "launch" if words == ["session-start"] => {
                let input = session::input();
                let Ok(cfg) = store.config() else {
                    store.log("session-config-error", "codex");
                    return Ok(());
                };
                if !integrations::enabled(&cfg, "codex") {
                    return Ok(());
                }
                launch_for(&store, bin_dir, false, input["session_id"].as_str())?;
                session::send(&store, &cfg, "codex", &input)
            }
            "launch" => launch(&store, bin_dir, false),
            "supervise" => {
                let file = if words.get(1) == Some(&"--watch-file") {
                    Some(Path::new(&args[2]))
                } else {
                    None
                };
                let id = if let Some(id) = std::env::var_os("JARVIS_LINE_INSTANCE") {
                    id.into_string().map_err(|_| invalid())?
                } else {
                    let _lock = store.lock()?;
                    let mut s = store.state()?;
                    if stopped(&s) || live(&s[WATCH]) {
                        return Ok(());
                    }
                    let id = nonce()?;
                    let ts = now();
                    s[WATCH] = json!({"pid":std::process::id(),"mode":if file.is_some(){"file"}else{"supervisor"},"instance":id,"started_ts":ts/1000,"heartbeat_ts_ms":ts});
                    store.save(STATE, &s)?;
                    id
                };
                if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(invalid());
                }
                let result = supervise(
                    &store,
                    bin_dir,
                    &id,
                    file,
                    words.last() == Some(&"--read-existing"),
                );
                let _lock = store.lock()?;
                let mut s = store.state()?;
                if owned(&s, &id) {
                    s.as_object_mut().unwrap().remove(WATCH);
                    store.save(STATE, &s)?;
                }
                result
            }
            _ => {
                let limit = if mode == "permission" {
                    65536
                } else {
                    1024 * 1024
                };
                let mut bytes = Vec::new();
                if let ["watcher", "--notify", v] | ["notify", v] = words.as_slice() {
                    if v.len() > limit {
                        return Ok(());
                    }
                    bytes.extend_from_slice(v.as_bytes())
                } else {
                    io::stdin()
                        .lock()
                        .take(limit as u64 + 1)
                        .read_to_end(&mut bytes)?;
                }
                if bytes.len() > limit {
                    return Ok(());
                }
                let Ok(payload) = serde_json::from_slice(&bytes) else {
                    return Ok(());
                };
                if mode == "permission" {
                    permission(&store, bin_dir, &payload)
                } else {
                    events::notify(&store, bin_dir, &payload)
                }
            }
        }
    })();
    Some(match res {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("watch runtime: {}", e.kind());
            if e.kind() == io::ErrorKind::InvalidInput {
                ExitCode::from(2)
            } else {
                ExitCode::FAILURE
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_main_file_keeps_sidechain_on_its_record_only() {
        let home = tempfile::tempdir().unwrap();
        let store = Store {
            home: home.path().into(),
            hooks: home.path().join("hooks"),
        };
        std::fs::create_dir(&store.hooks).unwrap();
        let path = home.path().join("main.jsonl");
        let mut event = json!({"type":"assistant","timestamp":"2099-01-01T00:00:00Z",
            "isSidechain":true,"message":{"role":"assistant","stop_reason":"end_turn",
            "content":[{"type":"text","text":"Jarvis line: Delegated."}]}});
        std::fs::write(&path, format!("{event}\n")).unwrap();
        let mut cfg =
            json!({"integration_claude_enabled":true,"integration_claude_subagents":true});
        let mut state = json!({});
        cfg["integration_claude_subagents_since_ms"] = i64::MAX.into();
        let (_, stale) =
            Session::open(&path, &mut state.clone(), &cfg, false, false, true).unwrap();
        assert!(stale.is_none());
        cfg["integration_claude_subagents_since_ms"] = 0.into();
        let (h, recovered) = Session::open(&path, &mut state, &cfg, false, false, true).unwrap();
        let mut off = cfg.clone();
        off["integration_claude_subagents"] = false.into();
        assert!(!h
            .publish(
                &store,
                home.path(),
                &mut state,
                recovered.unwrap(),
                &off,
                now()
            )
            .unwrap());
        assert!(store.load(QUEUE).unwrap()["jobs"].is_null());
        assert!(store.load(store::LATEST).unwrap()["sessions"].is_null());

        // A synthetic owner keeps finish() from launching a worker.
        state[AUDIO] = json!({"pid":std::process::id(),"instance":"test",
            "mode":"audio","heartbeat_ts_ms":now()});
        for child in [true, false] {
            if !child {
                event.as_object_mut().unwrap().remove("isSidechain");
                // The main assistant may report the same words as the excluded child.
            }
            assert_eq!(h.child(&event), child);
            let action = claude_events::action(&event, &cfg).unwrap();
            let live_cfg = if child { &cfg } else { &off };
            assert!(h
                .publish(
                    &store,
                    home.path(),
                    &mut state,
                    (event.clone(), action),
                    live_cfg,
                    now()
                )
                .unwrap());
            let queue = store.load(QUEUE).unwrap();
            let job = queue["jobs"].as_array().unwrap().last().unwrap();
            assert_eq!(job["subagent"] == true, child);
            assert_eq!(job["assistant_update"] == true, !child);
            let cache = store.load(store::LATEST).unwrap();
            assert_eq!(
                cache["sessions"][&h.key]["latest"]["subagent"] == true,
                child
            );
        }
    }

    #[test]
    fn interrupted_queue_publication_resumes_at_the_same_record_once() {
        use std::fs;
        let home = tempfile::tempdir().unwrap();
        let st = Store {
            home: home.path().into(),
            hooks: home.path().join("hooks"),
        };
        fs::create_dir(&st.hooks).unwrap();
        let path = home.path().join("message.jsonl");
        fs::write(&path, b"").unwrap();
        let mut original = json!({});
        let cfg = json!({"speak_mode":"both","dedupe_window_seconds":0,"max_queue_size":1});
        let (mut h, _) = Session::open(&path, &mut original, &cfg, true, true, false).unwrap();
        st.save(STATE, &original).unwrap();
        fs::write(&path,br#"{"type":"response_item","payload":{"type":"message","role":"assistant","phase":"commentary","text":"Jarvis line: Once."}}
"#).unwrap();
        let retry = |h: &mut Session| {
            let mut a = None;
            h.tail
                .poll(|line| a = action(&serde_json::from_slice(line).unwrap(), &cfg))
                .unwrap();
            let mut next = original.clone();
            h.checkpoint(&mut next);
            h.publish(
                &st,
                home.path(),
                &mut next,
                (Value::Null, a.unwrap()),
                &cfg,
                now(),
            )
        };
        // A failed queue publication must not commit the offset or the debounce.
        fs::create_dir(st.hooks.join(QUEUE)).unwrap();
        assert!(retry(&mut h).is_err());
        assert_eq!(st.state().unwrap(), original);
        fs::remove_dir(st.hooks.join(QUEUE)).unwrap();
        // Reject just the atomic state rename, after the queue rename has succeeded.
        let state = st.hooks.join(STATE);
        let old = st.hooks.join("previous");
        fs::rename(&state, &old).unwrap();
        fs::create_dir(&state).unwrap();
        let (mut h, _) =
            Session::open(&path, &mut original.clone(), &cfg, true, true, false).unwrap();
        assert!(retry(&mut h).is_err());
        fs::remove_dir(&state).unwrap();
        fs::rename(old, state).unwrap();
        let mut queue = st.load(QUEUE).unwrap();
        let receipt = queue["watch_handoff"].clone();
        assert_eq!(queue["jobs"].as_array().unwrap().len(), 1);
        assert_eq!(queue["jobs"][0]["message_id"], receipt["message_id"]);
        assert!(!receipt.to_string().contains("Once."));
        // A consumer can drain before the new supervisor obtains the lock.
        queue["jobs"] = json!([]);
        st.save(QUEUE, &queue).unwrap();
        // Even a direct admission retry with debounce off must not publish it again.
        let (mut replay, _) =
            Session::open(&path, &mut original.clone(), &cfg, true, true, false).unwrap();
        assert!(!retry(&mut replay).unwrap());
        assert_eq!(st.load(QUEUE).unwrap(), queue);
        st.save(STATE, &original).unwrap();
        let mut recovered = st.state().unwrap();
        for _ in 0..2 {
            events::recover_handoff(&st, &mut recovered).unwrap();
        }
        assert_eq!(
            recovered["__watch_offsets__"][&h.mark]["offset"],
            fs::metadata(&path).unwrap().len()
        );
        assert_eq!(recovered[&h.key]["last_ts_ms"], receipt["ts"]);
        let (mut resumed, _) =
            Session::open(&path, &mut recovered, &cfg, true, true, false).unwrap();
        assert!(!resumed
            .tail
            .poll(|_| panic!("published action replayed"))
            .unwrap());
        assert_eq!(st.load(QUEUE).unwrap(), queue);
        // A different publication has replaced the watcher's single receipt.
        // A delayed replay must not evict the newer job from a full queue.
        let id = receipt["message_id"].as_str().unwrap();
        queue["recent_claims"] = json!([[now(), digest(&[&h.key, id], 32)]]);
        queue["watch_handoff"] = Value::Null;
        queue["jobs"] = json!([{"message_id":"newer","session_key":h.key,
            "phase":"commentary","enqueued_ts_ms":now()}]);
        st.save(QUEUE, &queue).unwrap();
        let (mut late, _) =
            Session::open(&path, &mut original.clone(), &cfg, true, true, false).unwrap();
        assert!(matches!(retry(&mut late), Ok(false)));
        assert_eq!(st.load(QUEUE).unwrap(), queue);
    }
    #[test]
    fn discovery_reuses_unchanged_directories_but_not_a_changed_catalog() {
        let home = tempfile::tempdir().unwrap();
        let store = Store {
            home: home.path().into(),
            hooks: home.path().join(".codex/hooks"),
        };
        let day = home.path().join(".codex/sessions/2026/12/08");
        std::fs::create_dir_all(&day).unwrap();
        let a = day.join("a.jsonl");
        std::fs::write(&a, b"").unwrap();
        let mut c = Catalog::default();
        assert_eq!(c.current(&store, &Value::Null, &Value::Null).len(), 1);
        let first = c.scanned;
        std::fs::write(&a, b"ordinary append\n").unwrap();
        assert_eq!(c.current(&store, &Value::Null, &Value::Null).len(), 1);
        assert_eq!(c.scanned, first);
        std::fs::write(day.join("b.jsonl"), b"").unwrap();
        assert_eq!(c.current(&store, &Value::Null, &Value::Null).len(), 2);
        let second = c.scanned;
        assert_ne!(first, second);
        c.current(
            &store,
            &json!({"__runtime__":{"active_thread_ids":{"other":1}}}),
            &Value::Null,
        );
        assert_ne!(c.scanned, second);
    }
}
