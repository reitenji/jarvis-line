use serde_json::Value;
use std::env;
use std::ffi::OsStr;
use std::fs::OpenOptions;
use std::io::{ErrorKind, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

const LIMIT: u64 = 1024 * 1024;

fn matches_command(command: &str, module: &str) -> Option<bool> {
    // Python shlex.split disables comments and treats CR as whitespace. Neither
    // '#' nor '?' occurs in a token we match; keep hashes literal to the lexer.
    let command = command.replace('#', "?").replace('\r', " ");
    let mut words = shlex::Shlex::new(&command);
    let (mut dash_m, mut named_module, mut legacy) = (false, false, false);
    let mut previous_cli = false;
    let mut native = false;
    for word in words.by_ref() {
        native |= previous_cli
            && word
                == if module == "jarvis_line.watcher" {
                    "session-start"
                } else {
                    "permission-request"
                };
        previous_cli = Path::new(&word).file_name() == Some(OsStr::new("jarvis-line"));
        dash_m |= word == "-m";
        named_module |= word == module;
        legacy |= module == "jarvis_line.watcher"
            && Path::new(&word).file_name() == Some(OsStr::new("jarvis_line_watcher.py"));
    }
    (!words.had_error).then_some((dash_m && named_module) || legacy || native)
}

// None means unreadable or ambiguous, never permission to launch.
fn registered(path: &Path, event: &str, module: &str) -> Option<bool> {
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
    {
        Ok(file) => file,
        Err(err) if err.kind() == ErrorKind::NotFound => return Some(false),
        Err(_) => return None,
    };
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.len() > LIMIT {
        return None;
    }
    let mut raw = String::new();
    file.take(LIMIT + 1).read_to_string(&mut raw).ok()?;
    if raw.len() as u64 > LIMIT {
        return None;
    }
    let config: Value = if path.extension() == Some(OsStr::new("json")) {
        serde_json::from_str(&raw).ok()?
    } else {
        toml::from_str(&raw).ok()?
    };
    let Some(hooks) = config.as_object()?.get("hooks") else {
        return Some(false);
    };
    let Some(groups) = hooks.as_object()?.get(event) else {
        return Some(false);
    };
    for group in groups.as_array()? {
        for hook in group.get("hooks")?.as_array()? {
            let hook = hook.as_object()?;
            if hook.get("type").is_some_and(|kind| kind != "command") {
                continue;
            }
            if matches_command(hook.get("command")?.as_str()?, module)? {
                return Some(true);
            }
        }
    }
    Some(false)
}

fn unclaimed(user: &Path, system: &Path, event: &str, module: &str) -> bool {
    [
        user.join("hooks.json"),
        user.join("config.toml"),
        system.join("hooks.json"),
        system.join("config.toml"),
        system.join("requirements.toml"),
    ]
    .iter()
    .all(|path| registered(path, event, module) == Some(false))
}

pub fn run(event: &OsStr, bin_dir: &Path) -> ExitCode {
    let (event, module) = match event.to_str() {
        Some("SessionStart") => ("SessionStart", "jarvis_line.watcher"),
        Some("PermissionRequest") => ("PermissionRequest", "jarvis_line.codex_hook"),
        _ => return ExitCode::SUCCESS,
    };
    let Some(home) = env::var_os("HOME").map(PathBuf::from) else {
        return ExitCode::SUCCESS;
    };
    if !home.is_absolute() || !bin_dir.is_absolute() {
        return ExitCode::SUCCESS;
    }
    let user = home.join(".codex");
    if let Some(configured) = env::var_os("CODEX_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
    {
        if configured != user
            && !matches!((configured.canonicalize(), user.canonicalize()), (Ok(a), Ok(b)) if a == b)
        {
            return ExitCode::SUCCESS;
        }
    }
    if unclaimed(&user, Path::new("/etc/codex"), event, module) {
        let mut child = Command::new(bin_dir.join("jarvis-line"));
        child
            .arg(if event == "SessionStart" {
                "session-start"
            } else {
                "permission-request"
            })
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if event == "SessionStart" {
            // Do not relay diagnostics or arbitrary hook decisions.
            // Only validated session metadata is needed for resume handling.
            let input = crate::watch::session::input();
            let Ok(mut process) = child.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn() else {
                return ExitCode::SUCCESS;
            };
            if let Some(pipe) = process.stdin.take() {
                if !input.is_null() {
                    let _ = serde_json::to_writer(pipe, &input);
                }
            }
            let Ok(out) = process.wait_with_output() else {
                return ExitCode::SUCCESS;
            };
            if out.status.success() {
                forward_context(&out.stdout);
            }
        } else {
            let _ = child.stdin(Stdio::inherit()).status();
        }
    }
    ExitCode::SUCCESS
}

fn forward_context(bytes: &[u8]) {
    let Ok(response) = serde_json::from_slice::<Value>(bytes) else {
        return;
    };
    let hook = &response["hookSpecificOutput"];
    if hook["hookEventName"] == "SessionStart" {
        if let Some(context) = hook["additionalContext"].as_str() {
            jarvis_line_native::integrations::write_context(context);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn managed_policy_is_an_event_specific_read_only_veto() {
        let tmp = Command::new("mktemp").arg("-d").output().unwrap();
        assert!(tmp.status.success());
        let system = PathBuf::from(String::from_utf8(tmp.stdout).unwrap().trim_end());
        let user = system.join("missing-user-config");
        let config = system.join("requirements.toml");
        let policy = "[[hooks.PermissionRequest]]\n[[hooks.PermissionRequest.hooks]]\ncommand = \"python -m jarvis_line.codex_hook\"\n";
        fs::write(&config, policy).unwrap();
        assert!(!unclaimed(
            &user,
            &system,
            "PermissionRequest",
            "jarvis_line.codex_hook"
        ));
        assert!(unclaimed(
            &user,
            &system,
            "SessionStart",
            "jarvis_line.watcher"
        ));
        assert_eq!(fs::read_to_string(&config).unwrap(), policy);
        fs::remove_file(&config).unwrap();
        assert!(Command::new("mkfifo")
            .arg(&config)
            .status()
            .unwrap()
            .success());
        assert!(!unclaimed(
            &user,
            &system,
            "SessionStart",
            "jarvis_line.watcher"
        ));
        fs::remove_dir_all(system).unwrap();
    }

    #[test]
    fn shell_tokens_are_literal_and_bad_quoting_is_ambiguous() {
        let module = "jarvis_line.watcher";
        for (command, expected) in [
            (
                "env '/path with spaces/python' -m 'jarvis_line.watcher'",
                Some(true),
            ),
            ("python #comment\r-m jarvis_line.watcher", Some(true)),
            ("python -m jarvis_line.watcher.extra", Some(false)),
            ("echo 'python -m jarvis_line.watcher'", Some(false)),
            ("echo $(touch private)", Some(false)),
            ("python -m jarvis_line.watcher '", None),
        ] {
            assert_eq!(matches_command(command, module), expected);
        }
    }
}
