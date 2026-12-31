//! Portable CLI operations. Share the Unix parsers and privacy projections,
//! but open Windows files only through the guarded known-folder store.
use super::io as managed;
use serde_json::{json, Value};
use std::{ffi::OsString, io, path::Path, process::ExitCode};

#[path = "../auxiliary/args.rs"]
mod args;
use args::{invalid, Args, Result};
mod cleanup;
#[path = "../auxiliary/logs.rs"]
mod logs;
mod maintenance;
#[path = "../auxiliary/report.rs"]
mod report;
mod update;

mod files {
    use super::*;
    pub(super) use crate::location::Area::{Logs as LOGS, Runtime as RUNTIME};
    use crate::location::{active_path, Area};
    use std::{
        fs::File,
        io::Read,
        path::PathBuf,
        time::{SystemTime, UNIX_EPOCH},
    };
    pub(super) const QUEUE: &str = "jarvis_line_audio_queue.json";
    pub(super) fn hooks() -> Result<PathBuf> {
        active_path(RUNTIME).map_err(io::Error::other)
    }
    pub(super) fn read(area: Area, name: &str) -> Result<Option<File>> {
        managed::source(&active_path(area).map_err(io::Error::other)?.join(name))
            .map_err(io::Error::other)
    }
    pub(super) fn object(dir: Area, name: &str) -> Result<Option<Value>> {
        let Some(file) = read(dir, name)? else {
            return Ok(None);
        };
        const MAX: u64 = 16 * 1024 * 1024;
        if file.metadata()?.len() > MAX {
            return Err(io::Error::other("oversized data"));
        }
        let mut bytes = vec![];
        file.take(MAX + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX {
            return Err(io::Error::other("oversized data"));
        }
        Ok(Some(serde_json::from_slice(&bytes)?))
    }
    pub(super) fn config() -> Result<Value> {
        super::super::load_config().map_err(io::Error::other)
    }
    pub(super) fn now_ms() -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64
    }
    pub(super) fn clear_trace() -> Result<()> {
        let dir = hooks()?;
        let Some(_guard) = managed::guard(&dir, false).map_err(io::Error::other)? else {
            return Ok(());
        };
        // Deny sharing on the writer's own lock file until truncation finishes.
        let _lock =
            managed::lock(&dir.join(".jarvis_line_trace.lock")).map_err(io::Error::other)?;
        let path = active_path(LOGS)
            .map_err(io::Error::other)?
            .join("jarvis_line_trace.jsonl");
        if managed::source(&path).map_err(io::Error::other)?.is_some() {
            managed::lock(&path).map_err(io::Error::other)?.set_len(0)?;
        }
        Ok(())
    }
    pub(super) fn write_report(path: &Path, text: &str) -> Result<()> {
        if path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
            || (!path.is_absolute()
                && (path.has_root()
                    || matches!(
                        path.components().next(),
                        Some(std::path::Component::Prefix(_))
                    )))
        {
            return Err(invalid("expected a local report path"));
        }
        let path = std::env::current_dir()?.join(path);
        // Never replace an existing user file, settings file or runtime record.
        managed::publish(&path, None, text.as_bytes()).map_err(io::Error::other)
    }
}

pub(super) fn run(args: &[OsString]) -> Option<ExitCode> {
    let (name, rest) = args.split_first()?;
    let cmd = name.to_str()?;
    let result = match cmd {
        "logs" => logs::tail(rest).map(|()| 0),
        "trace" => logs::trace(rest).map(|()| 0),
        "support-report" => report::run(rest).map(|()| 0),
        "cleanup" => cleanup::run(rest),
        "maintenance" if rest == [OsString::from("tick"), OsString::from("--json")] => {
            maintenance::tick()
        }
        "update" => update::run(rest),
        _ => return None,
    };
    Some(match result {
        Ok(n) => ExitCode::from(n),
        Err(e) => {
            let usage = e.kind() == io::ErrorKind::InvalidInput;
            let error = if usage {
                "invalid arguments"
            } else {
                "operation failed"
            };
            if matches!(cmd, "cleanup" | "trace") && rest.iter().any(|v| v == "--json") {
                println!("{}", json!({"version":1,"ok":false,"error":error}));
            } else {
                eprintln!("jarvis-line {cmd}: {error}");
            }
            ExitCode::from(if usage { 2 } else { 1 })
        }
    })
}
