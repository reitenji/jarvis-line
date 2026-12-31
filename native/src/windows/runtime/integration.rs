//! The resident watcher shares queue, deduplication and stop state across both
//! providers. Only discover opted-in transcript roots and admitted subagents.
use super::{
    claude_events, discover, events, fresh, integrations, invalid, now, session_key, Driver, Store,
};
use integrations::CodexOrigin;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
};

pub(super) enum Source {
    Codex(CodexOrigin),
    Claude { child: bool, cwd: Option<PathBuf> },
}

impl Source {
    pub(super) fn is_child(&self) -> bool {
        match self {
            Self::Codex(origin) => origin.is_child(),
            Self::Claude { child, .. } => *child,
        }
    }

    pub(super) fn cwd(&self) -> Option<&Path> {
        match self {
            Self::Codex(origin) => origin.cwd(),
            Self::Claude { cwd, .. } => cwd.as_deref(),
        }
    }

    pub(super) fn role(&self, record: &Value) -> Option<&'static str> {
        match self {
            Self::Codex(origin) => origin.role(),
            Self::Claude { .. } => integrations::rules::speakers::role(record),
        }
    }

    pub(super) fn summary_hash(&self) -> Option<&str> {
        match self {
            Self::Codex(origin) => origin.summary_hash(),
            Self::Claude { .. } => None,
        }
    }

    pub(super) fn resume(&mut self, file: &mut File, checkpoint: Option<&Value>) -> io::Result<()> {
        match self {
            Self::Codex(origin) => {
                *origin = CodexOrigin::from_file(file)?;
                if let Some(old) = checkpoint {
                    origin.restore_summary(old);
                }
            }
            Self::Claude { cwd, .. } => *cwd = integrations::rules::recent_cwd(file, true)?,
        }
        Ok(())
    }

    /// A cold attach can race with the first response. Skip Claude metadata but
    /// never recover a previous response after a new user turn or a partial line.
    pub(super) fn recovery_start(&self, complete: &[u8], starts_at_zero: bool) -> usize {
        let mut end = complete.len();
        while end > 0 {
            let start = complete[..end - 1]
                .iter()
                .rposition(|b| *b == b'\n')
                .map_or(0, |i| i + 1);
            if start == 0 && !starts_at_zero {
                break;
            }
            let Ok(record) = serde_json::from_slice::<Value>(&complete[start..end]) else {
                break;
            };
            let eligible = match self {
                Self::Codex(_) => matches!(
                    record["payload"]["phase"].as_str(),
                    Some("final" | "final_answer" | "final_response")
                ),
                Self::Claude { .. } => {
                    if !claude_events::conversational(&record) {
                        end = start;
                        continue;
                    }
                    record["type"] == "assistant"
                }
            };
            if eligible && fresh(&record, now() - 90_000) {
                return start;
            }
            break;
        }
        complete.len()
    }

    pub(super) fn action(
        &mut self,
        record: &Value,
        cfg: &Value,
        backfill: bool,
    ) -> Option<events::Action> {
        // Session headers and history boundaries can be older than a deliverable
        // event. Always consume them before applying the delivery cutoff.
        let source = match self {
            Self::Codex(origin) => {
                if !origin.accepts(record, integrations::subagents(cfg, "codex")) {
                    return None;
                }
                "codex"
            }
            Self::Claude { child, cwd } => {
                if *child && !integrations::subagents(cfg, "claude") {
                    return None;
                }
                if let Some(path) = integrations::rules::cwd(record) {
                    *cwd = Some(path.to_owned());
                }
                "claude"
            }
        };
        // A delayed write to an already open file can predate reactivation.
        // Only live records without a timestamp may rely on their arrival time.
        let since = integrations::transcript_since(cfg, source, self.is_child(), now());
        if !integrations::enabled(cfg, source)
            || ((backfill && since > 0 || !record["timestamp"].is_null())
                && !fresh(record, since.max(now() - 90_000)))
        {
            return None;
        }
        match self {
            Self::Codex(origin) => {
                events::action(record, cfg).filter(|a| events::accepts_output(origin, record, a))
            }
            Self::Claude { .. } => claude_events::action(record, cfg),
        }
    }
}

pub(super) fn transcripts(
    st: &Store,
    cfg: &Value,
    file: Option<&Path>,
) -> io::Result<BTreeMap<PathBuf, (String, Source)>> {
    let only = file.map(Path::canonicalize).transpose()?;
    let mut paths = BTreeMap::new();
    for (name, relative, depth) in [
        ("codex", ".codex/sessions", 32),
        (
            "claude",
            ".claude/projects",
            if integrations::subagents(cfg, "claude") {
                3
            } else {
                1
            },
        ),
    ] {
        if !integrations::enabled(cfg, name) {
            continue;
        }
        let root = st.home.join(relative);
        // Do not traverse a redirected provider directory. The shared walker
        // rejects junctions below it; explicit --watch-file must stay inside too.
        if !root.parent().is_some_and(|p| {
            p.symlink_metadata()
                .is_ok_and(|m| m.is_dir() && !super::reparse(&m))
        }) || !root
            .symlink_metadata()
            .is_ok_and(|m| m.is_dir() && !super::reparse(&m))
        {
            continue;
        }
        let Ok(base) = root.canonicalize() else {
            continue;
        };
        let candidates = match only.as_ref() {
            Some(path)
                if path.starts_with(&base) && path.extension().is_some_and(|e| e == "jsonl") =>
            {
                vec![path.clone()]
            }
            Some(_) => continue,
            None => discover(&root, None, depth),
        };
        for path in candidates {
            let (key, source) = match name {
                "claude" => {
                    let Some((key, child)) = integrations::claude_key(&base, &path) else {
                        continue;
                    };
                    if child && !integrations::subagents(cfg, name) {
                        continue;
                    }
                    (key, Source::Claude { child, cwd: None })
                }
                _ => (session_key(&path), Source::Codex(CodexOrigin::default())),
            };
            paths.insert(path, (key, source));
        }
    }
    if only.is_some() && paths.is_empty() {
        return Err(invalid("expected an enabled session transcript"));
    }
    Ok(paths)
}

pub(super) fn hook(bin: &Path, driver: Driver, event: &str, input: impl Read) -> io::Result<()> {
    const LIMIT: u64 = 1024 * 1024;
    let mut bytes = Vec::new();
    input.take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Ok(());
    }
    let Ok(payload) = serde_json::from_slice::<Value>(&bytes) else {
        return Ok(());
    };
    if payload["hook_event_name"] != event {
        return Ok(());
    }
    let Some(key) = integrations::claude_hook_key(&payload) else {
        return Ok(());
    };
    let mut cfg = super::super::load_config().map_err(io::Error::other)?;
    if !integrations::enabled(&cfg, "claude")
        || (!payload["agent_id"].is_null() && !integrations::subagents(&cfg, "claude"))
    {
        return Ok(());
    }
    let st = Store::open(driver)?;
    integrations::rules::apply_runtime_cutoff(
        &mut cfg,
        integrations::rules::runtime_cutoff(&st.state()?),
    );
    if let Some(action) = claude_events::hook_action(&payload, event, &cfg) {
        let _lock = st.lock()?;
        let mut state = st.state()?;
        events::finish(
            &st,
            bin,
            &mut state,
            &key,
            action,
            &cfg,
            events::Origin::claude_hook(&st, &key, &cfg, &payload),
        )?;
    }
    if matches!(event, "SessionStart" | "Stop") {
        super::launch(&st, bin, false)?;
    }
    if event == "SessionStart" {
        super::session::send(&st, &cfg, "claude", &payload)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;

    #[test]
    fn a_live_file_can_contain_delayed_records_from_before_reactivation() {
        // Fixed future times keep these records inside the watcher's rolling age check.
        let cfg = json!({"integration_codex_enabled_since_ms":4_070_908_800_000_i64});
        let mut source = Source::Codex(CodexOrigin::default());
        let mut record = json!({"type":"response_item","timestamp":"2098-12-31T23:59:59.999Z",
            "payload":{"type":"message","phase":"final_answer","role":"assistant",
                "text":"Jarvis line: Delayed response."}});
        assert!(source.action(&record, &cfg, false).is_none());
        record["timestamp"] = "2099-01-01T00:00:00Z".into();
        assert!(source.action(&record, &cfg, false).is_some());
    }

    #[test]
    fn claude_reactivation_skips_unverified_backlog_but_keeps_live_records() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("alpha.jsonl");
        let record = |line: &str| json!({"type":"assistant","message":{"role":"assistant","stop_reason":"end_turn","content":[{"type":"text","text":format!("Jarvis line: {line}")}]}});
        let mut f = File::create(&path).unwrap();
        writeln!(f, "{}", record("muted")).unwrap();
        let mut session = super::super::Session::open(
            &path,
            &json!({}),
            true,
            "claude:alpha".into(),
            Source::Claude {
                child: false,
                cwd: None,
            },
        )
        .unwrap();
        writeln!(f, "{}", record("live")).unwrap();
        let cfg =
            json!({"integration_claude_enabled":true,"integration_claude_enabled_since_ms":now()});
        let actions = session.poll(&cfg).unwrap().unwrap();
        assert_eq!(actions.len(), 1);
        assert!(matches!(&actions[0].1,events::Action::Speak{line,..} if line=="live"));
    }
}
