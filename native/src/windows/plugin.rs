//! Read-only ownership check for optional Codex plugin notifications.
use super::io::{self, R};
use serde_json::Value;
use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use windows_sys::Win32::{
    Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS},
    System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6464KEY},
};

fn requirements_path(system: &Path) -> R<PathBuf> {
    // Codex reads the 64-bit Windows policy view and otherwise uses ProgramData.
    let mut data = vec![0u16; 32768];
    let mut size = (data.len() * 2) as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            windows_sys::w!(r"SOFTWARE\Policies\OpenAI\Codex"),
            windows_sys::w!("RequirementsPath"),
            RRF_RT_REG_SZ | RRF_SUBKEY_WOW6464KEY,
            std::ptr::null_mut(),
            data.as_mut_ptr().cast(),
            &mut size,
        )
    };
    match result {
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Ok(system.join("requirements.toml")),
        ERROR_SUCCESS => {
            let value = data
                .get(..size as usize / 2)
                .and_then(|v| v.strip_suffix(&[0]))
                .filter(|v| !v.is_empty() && !v.contains(&0))
                .ok_or("Invalid managed requirements path")?;
            Ok(PathBuf::from(OsString::from_wide(value)))
        }
        _ => Err("Cannot determine managed Codex requirements path".into()),
    }
}

fn direct_command(command: &str, event: &str) -> R<bool> {
    let command = command.trim_start();
    let command = command.strip_prefix('&').unwrap_or(command).trim_start();
    // Keep Windows path separators and literal hashes inside command arguments.
    let words = shlex::split(&command.replace('\\', "\\\\").replace('#', "?"))
        .ok_or("Cannot read Codex hook command")?;
    let Some(first) = words.first() else {
        return Ok(false);
    };
    let filename = |word: &str| {
        Path::new(word)
            .file_name()
            .and_then(OsStr::to_str)
            .unwrap_or("")
            .to_ascii_lowercase()
    };
    let name = filename(first);
    let exe = name.strip_suffix(".exe").unwrap_or(&name);
    let arg = words.get(1).map(String::as_str);
    let start = event == "SessionStart";
    if exe == "jarvis-line" {
        let mode = if start {
            "session-start"
        } else {
            "permission-request"
        };
        return Ok(arg == Some(mode)
            || (start && arg == Some("watcher") && words.get(2).is_some_and(|w| w == "--launch")));
    }
    let is_python = matches!(exe, "py" | "pythonw")
        || exe
            .strip_prefix("python")
            .is_some_and(|suffix| suffix.bytes().all(|b| b == b'.' || b.is_ascii_digit()));
    if is_python {
        let module = if start {
            "jarvis_line.watcher"
        } else {
            "jarvis_line.codex_hook"
        };
        return Ok(words.windows(2).any(|w| w[0] == "-m" && w[1] == module)
            || (start
                && words
                    .iter()
                    .skip(1)
                    .any(|w| filename(w) == "jarvis_line_watcher.py")));
    }
    Ok(start && name == "jarvis_line_watcher.py")
}

fn claimed(path: &Path, event: &str, requirements: bool) -> R<bool> {
    const LIMIT: u64 = 1024 * 1024;
    let Some(file) = io::source(path)? else {
        return Ok(false);
    };
    let mut raw = String::new();
    file.take(LIMIT + 1)
        .read_to_string(&mut raw)
        .map_err(|e| e.to_string())?;
    if raw.len() as u64 > LIMIT {
        return Err("Codex hook configuration is too large".into());
    }
    let raw = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    let config: Value = if !requirements && path.extension() == Some(OsStr::new("json")) {
        serde_json::from_str(raw).map_err(|e| e.to_string())?
    } else {
        toml::from_str(raw).map_err(|e| e.to_string())?
    };
    let obj = config
        .as_object()
        .ok_or("Invalid Codex hook configuration")?;
    if requirements
        && obj
            .get("allow_managed_hooks_only")
            .is_some_and(|v| v != false)
    {
        return Ok(true);
    }
    let Some(table) = obj.get("hooks") else {
        return Ok(false);
    };
    let Some(groups) = table.as_object().ok_or("Invalid Codex hooks")?.get(event) else {
        return Ok(false);
    };
    for group in groups.as_array().ok_or("Invalid Codex hook groups")? {
        for hook in group["hooks"]
            .as_array()
            .ok_or("Invalid Codex hook group")?
        {
            let hook = hook.as_object().ok_or("Invalid Codex hook")?;
            if hook.get("type").is_some_and(|v| v != "command") {
                continue;
            }
            let command = hook
                .get("commandWindows")
                .filter(|v| !v.is_null())
                .or_else(|| hook.get("command"))
                .and_then(Value::as_str)
                .ok_or("Invalid Codex command")?;
            if direct_command(command, event)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn eligible(
    user: &Path,
    configured: Option<&OsStr>,
    system: &Path,
    requirements: &Path,
    event: &str,
) -> R<bool> {
    if let Some(home) = configured.filter(|s| !s.is_empty()).map(Path::new) {
        if !home.is_absolute()
            || (home != user
                && !matches!((home.canonicalize(), user.canonicalize()), (Ok(a), Ok(b)) if a == b))
        {
            return Ok(false);
        }
    }
    for dir in [user, system] {
        for name in ["hooks.json", "config.toml"] {
            if claimed(&dir.join(name), event, false)? {
                return Ok(false);
            }
        }
    }
    Ok(!claimed(requirements, event, true)?)
}

pub(super) fn unclaimed(event: &str) -> R<bool> {
    let user = io::known(false)?.join(".codex");
    let system = jarvis_line_native::voices::windows_program_data()?.join("OpenAI/Codex");
    eligible(
        &user,
        std::env::var_os("CODEX_HOME").as_deref(),
        &system,
        &requirements_path(&system)?,
        event,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    #[test]
    fn upgrade_profile_keeps_voice_and_defers_plugin_to_existing_hooks() {
        use super::super::{claude, setup, store::Paths};
        // Old Windows settings and hooks can be saved by different editors.
        // No real profile, executable, voice output or hook installation.
        for (legacy, settings_bom, hooks_bom) in [
            (false, false, false),
            (false, false, true),
            (false, true, true),
            (true, true, false),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let p = Paths {
                home: tmp.path().join("Test profile"),
                local: tmp.path().join("Local"),
            };
            let bin = p.local.join("Programs/Jarvis Line/bin");
            let exe = tmp.path().join("Voice helper.exe");
            fs::create_dir_all(&bin).unwrap();
            fs::create_dir_all(p.hooks()).unwrap();
            fs::write(&exe, b"test stub").unwrap();
            let original = json!({
                "tts":"command","command":[exe,"--say","{text_json}"],
                "volume":0.375, "attention_enabled":true,"speech_enabled":false,
                "speak_mode":"final_only","custom_profile_field":{"revision":11}
            });
            if !legacy {
                fs::create_dir_all(p.settings_dir()).unwrap()
            }
            let saved = if legacy { p.legacy() } else { p.primary() };
            let format_json =
                |v: &Value, bom: bool| format!("{}{}", if bom { "\u{feff}" } else { "" }, v);
            let bytes = format_json(&original, settings_bom);
            fs::write(&saved, &bytes).unwrap();
            let hooks = p.codex().join("hooks.json");
            let path = bin
                .join("jarvis-line.exe")
                .display()
                .to_string()
                .replace('\'', "''");
            let registered = json!({"hooks":{
                "SessionStart":[{"hooks":[{"type":"command","command":format!("& '{path}' session-start"),"timeout":30}]}],
                "PermissionRequest":[{"hooks":[{"type":"command","command":format!("& '{path}' permission-request"),"timeout":5}]}]
            }});
            let commands = format_json(&registered, hooks_bom);
            fs::write(&hooks, &commands).unwrap();
            let plugin = p.codex().join("config.toml");
            let config = "[plugins.\"jarvis-line@local\"]\nenabled = true\n";
            fs::write(&plugin, config).unwrap();
            let policy = tmp.path().join("policy");
            let check = || {
                let view = setup::desktop(&p, &bin, None, None).unwrap();
                assert_eq!(view["status"]["codex_hook_installed"], true);
                assert_eq!(
                    view["current"]["command_editor"],
                    original["command"].to_string()
                );
                assert_eq!(view["current"]["speech_enabled"], false);
                let state = claude::snapshot(&p, &bin).unwrap();
                assert_eq!(state["codex"]["registered"], true);
                assert_eq!(state["claude"]["enabled"], false);
                for event in ["SessionStart", "PermissionRequest"] {
                    assert!(!eligible(
                        &p.codex(),
                        None,
                        &policy,
                        &policy.join("requirements.toml"),
                        event
                    )
                    .unwrap());
                }
                assert_eq!(fs::read_to_string(&hooks).unwrap(), commands);
                assert_eq!(fs::read_to_string(&plugin).unwrap(), config);
            };
            check();
            assert_eq!(fs::read_to_string(&saved).unwrap(), bytes);
            assert_eq!(p.primary().exists(), !legacy);
            let review = json!({"version":1,"tts":"command","language":"English","agent_target":"codex",
                "instruction_scope":"global","speak_mode":"final_only","attention_enabled":true,
                "speech_enabled":false,"start_runtime":false,"test_voice":false,
                "install_codex_hook":false,"install_claude_hook":false});
            let migration = legacy.then(|| crate::transition::migrate_fixture(&p.dirs()).unwrap());
            let (status, receipt) = setup::apply(&p, &bin, Ok(review));
            assert_eq!(status, 0, "{receipt}");
            check();
            let (current, _) = p.raw().unwrap();
            for (key, value) in original.as_object().unwrap() {
                assert_eq!(current[key], *value, "{key}");
            }
            let backup = if let Some(r) = migration {
                p.dirs()
                    .layout
                    .backups()
                    .join(r["backup"].as_str().unwrap())
            } else {
                saved.with_extension("json.setup.bak")
            };
            assert_eq!(fs::read_to_string(backup).unwrap(), bytes);
            if legacy {
                assert_eq!(fs::read_to_string(saved).unwrap(), bytes);
            }
        }
    }

    #[test]
    fn invalid_bom_prefixed_hooks_are_neither_claimed_nor_rewritten() {
        use super::super::{hooks, store::Paths};
        let tmp = tempfile::tempdir().unwrap();
        let p = Paths {
            home: tmp.path().join("user"),
            local: tmp.path().join("local"),
        };
        fs::create_dir_all(p.codex()).unwrap();
        let path = p.codex().join("hooks.json");
        for input in ["\u{feff}{", "\u{feff}[]", "\u{feff}\u{feff}{}"] {
            fs::write(&path, input).unwrap();
            assert!(claimed(&path, "SessionStart", false).is_err());
            assert!(hooks::registered(&p, tmp.path(), "SessionStart").is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), input);
        }
    }

    #[test]
    fn direct_hook_ownership_follows_the_windows_command_and_event() {
        let dir = tempfile::tempdir().unwrap();
        let user = dir.path().join("profile");
        let system = dir.path().join("machine");
        fs::create_dir_all(&user).unwrap();
        fs::create_dir_all(&system).unwrap();
        let requirements = system.join("requirements.toml");
        let permitted = |event| eligible(&user, None, &system, &requirements, event).unwrap();
        let path = user.join("hooks.json");
        let data = json!({"hooks":{
            "SessionStart":[{"matcher":"resume","hooks":[{"type":"command",
              "command":"echo unix","commandWindows":"& 'C:\\Other Install\\Jarvis''s Voice\\JARVIS-LINE.EXE' session-start",
              "timeout":42,"statusMessage":"Custom display label"}]}],
            "PermissionRequest":[{"hooks":[{"type":"command","command":"jarvis-line.exe permission-request","commandWindows":"Write-Host 'jarvis-line.exe permission-request'"}]}]
        }}).to_string();
        fs::write(&path, &data).unwrap();
        assert!(!permitted("SessionStart"));
        assert!(permitted("PermissionRequest"));
        assert_eq!(fs::read_to_string(&path).unwrap(), data);
        let inline = user.join("config.toml");
        fs::write(&inline, "[[hooks.PermissionRequest]]\n[[hooks.PermissionRequest.hooks]]\ncommand = 'py.exe -m jarvis_line.codex_hook'\n").unwrap();
        assert!(!permitted("PermissionRequest"));
        fs::remove_file(inline).unwrap();
        fs::remove_file(path).unwrap();
        fs::write(system.join("hooks.json"), r#"{"hooks":{"PermissionRequest":[{"hooks":[{"command":"jarvis-line.exe permission-request"}]}]}}"#).unwrap();
        assert!(!permitted("PermissionRequest"));
        assert!(permitted("SessionStart"));
        fs::write(system.join("config.toml"), "[[hooks.SessionStart]]\n[[hooks.SessionStart.hooks]]\ncommand = 'python -m jarvis_line.watcher'\n").unwrap();
        assert!(!permitted("SessionStart"));
    }

    #[test]
    fn malformed_sources_custom_profiles_and_managed_policies_defer_read_only() {
        let root = tempfile::tempdir().unwrap();
        let user = root.path().join(".codex");
        let system = root.path().join("policy");
        let requirements = root.path().join("custom-policy.toml");
        fs::create_dir(&user).unwrap();
        assert!(eligible(
            &user,
            Some(user.as_os_str()),
            &system,
            &requirements,
            "SessionStart"
        )
        .unwrap());
        assert!(!eligible(
            &user,
            Some(root.path().as_os_str()),
            &system,
            &requirements,
            "SessionStart"
        )
        .unwrap());
        assert!(!system.exists());
        let file = user.join("hooks.json");
        fs::write(&file, r#"{"hooks":{"PermissionRequest":[{}]}}"#).unwrap();
        assert!(eligible(&user, None, &system, &requirements, "PermissionRequest").is_err());
        assert!(eligible(&user, None, &system, &requirements, "SessionStart").unwrap());
        fs::write(&file, b"{").unwrap();
        assert!(eligible(&user, None, &system, &requirements, "SessionStart").is_err());
        fs::write(&file, vec![b' '; 1024 * 1024 + 1]).unwrap();
        assert!(eligible(&user, None, &system, &requirements, "SessionStart").is_err());
        fs::remove_file(file).unwrap();
        fs::write(&requirements, "[[hooks.PermissionRequest]]\n[[hooks.PermissionRequest.hooks]]\ncommand = 'jarvis-line.exe permission-request'\n").unwrap();
        assert!(eligible(&user, None, &system, &requirements, "SessionStart").unwrap());
        assert!(!eligible(&user, None, &system, &requirements, "PermissionRequest").unwrap());
        fs::write(&requirements, "allow_managed_hooks_only = true\n").unwrap();
        assert!(!eligible(&user, None, &system, &requirements, "SessionStart").unwrap());
        assert_eq!(
            fs::read_to_string(&requirements).unwrap(),
            "allow_managed_hooks_only = true\n"
        );
    }
}
