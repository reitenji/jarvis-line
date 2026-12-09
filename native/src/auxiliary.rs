//! Unix bundled CLI commands. Arguments include the command name.
use serde_json::{json, Value};
use std::{ffi::OsString, io, path::Path, process::ExitCode};

mod args;
use args::{invalid, Args, Result};

mod cleanup;
mod files;
mod logs;
mod report;
mod snapshot;
mod update;

fn execute(command: &str, args: &[OsString], bin_dir: &Path) -> Result<u8> {
    match command {
        "logs" => logs::tail(args)?,
        "trace" => logs::trace(args)?,
        "cleanup" => return cleanup::run(args),
        "support-report" => report::run(args)?,
        "diagnostics" => return snapshot::run(args, bin_dir),
        "update" => {
            let (action, rest) = args
                .split_first()
                .ok_or_else(|| invalid("expected an update action"))?;
            if action == "check" {
                return update::check(rest);
            }
            if action == "configure" {
                return update::configure(rest);
            }
            let values = if action == "apply" {
                &["--source", "--package", "--repo", "--ref", "--index-url"][..]
            } else {
                &["--source", "--package", "--repo", "--ref"][..]
            };
            let a = Args::parse(rest, &["--pre"], values)?;
            if !a.pos.is_empty() || !matches!(a.opts.get("--source"), None | Some(&"git" | &"pypi"))
            {
                return Err(invalid("invalid update arguments"));
            }
            println!("{}", update::install_hint());
            return Ok(1);
        }
        _ => unreachable!(),
    }
    Ok(0)
}

pub fn run(args: &[OsString], bin_dir: &Path) -> Option<ExitCode> {
    let command = args.first()?.to_str()?;
    match command {
        "logs" | "trace" | "support-report" => {}
        "diagnostics" => {}
        "cleanup" => {}
        "update"
            if args.get(1).is_some_and(|s| {
                s == "check" || s == "configure" || s == "apply" || s == "install"
            }) => {}
        _ => return None,
    }
    Some(match execute(command, &args[1..], bin_dir) {
        Ok(code) => ExitCode::from(code),
        Err(err) => {
            let usage = err.kind() == io::ErrorKind::InvalidInput;
            if command == "diagnostics" && !usage && args.iter().any(|s| s == "--json") {
                println!(
                    "{}",
                    json!({"version":1,"ok":false,"error":"snapshot_failed"})
                );
            } else {
                eprintln!(
                    "jarvis-line {command}: {}",
                    if usage {
                        "invalid arguments"
                    } else {
                        "operation failed"
                    }
                );
            }
            ExitCode::from(if usage { 2 } else { 1 })
        }
    })
}
