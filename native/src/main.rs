#[cfg(unix)]
mod auxiliary;
mod codex_features;
mod delivery;
use jarvis_line_native::speech_profiles;
mod desktop_settings;
mod help;
#[cfg(unix)]
mod instruction_file;
mod instructions;
#[cfg(unix)]
mod legacy_voice;
mod library;
mod location;
#[cfg(unix)]
mod management;
#[cfg(unix)]
mod plugin_hook;
#[cfg(unix)]
mod queue_cli;
mod runtime_log;
#[cfg(windows)]
use windows::io as managed_io;
mod system_speech;
mod transfer;
mod transition;
mod update_settings;
#[cfg(unix)]
mod voice_setup;
#[cfg(unix)]
mod watch;
#[cfg(windows)]
mod windows;
#[cfg(unix)]
mod worker;

use std::{env, ffi::OsString, process::ExitCode};

fn main() -> ExitCode {
    #[cfg(unix)]
    if env::var_os("JARVIS_LINE_ISOLATE_PROCESS_GROUP").is_some_and(|v| v == "1") {
        env::remove_var("JARVIS_LINE_ISOLATE_PROCESS_GROUP");
        if unsafe { libc::setsid() } < 0 && unsafe { libc::setpgid(0, 0) } < 0 {
            eprintln!("Could not isolate the app subprocess group.");
            return ExitCode::from(70);
        }
    }
    let args: Vec<_> = env::args_os().skip(1).collect();
    if let Some(code) = help::show(&args) {
        return code;
    }
    let _retired = if matches!(
        args.first().and_then(|v| v.to_str()),
        Some("watch-sessions" | "watcher" | "audio-worker" | "tts" | "session-start" | "notify")
    ) {
        match location::retired_guard() {
            Ok(files) => files,
            Err(e) => return report(Err(e)),
        }
    } else {
        Vec::new()
    };
    match args.as_slice() {
        [cmd, action, rest @ ..]
            if cmd == "storage" && (action == "migrate" || action == "rollback") =>
        {
            return report(transition::run(action == "rollback", rest))
        }
        [cmd, action, flag] if cmd == "storage" && action == "paths" && flag == "--json" => {
            return report(location::Dirs::current().and_then(|dirs| {
                let mut paths = dirs.layout.describe();
                let (_, source) = dirs.settings()?;
                paths["active_config"] =
                    serde_json::json!(source.unwrap_or_else(|| dirs.layout.settings()));
                paths["cache"] = serde_json::json!(dirs.path(location::Area::Cache));
                let native = dirs.native()?;
                paths["active_runtime"] = serde_json::json!(dirs.path(if native {
                    location::Area::Runtime
                } else {
                    location::Area::Legacy
                }));
                paths["active_logs"] = serde_json::json!(dirs.path(if native {
                    location::Area::Logs
                } else {
                    location::Area::Legacy
                }));
                println!("{}", paths);
                Ok(())
            }))
        }
        [cmd, sub, flag] if cmd == "voice" && sub == "library" && flag == "--stdin" => {
            return report(library::run())
        }
        [cmd, sub, id, flag]
            if cmd == "voice" && sub == "download" && flag == "--accept-license" =>
        {
            return report(transfer::run(id.to_str().unwrap_or_default()))
        }
        #[cfg(any(windows, target_os = "macos"))]
        [cmd, sub, flag] if cmd == "audio" && sub == "devices" && flag == "--json" => {
            return report(
                jarvis_line_native::audio_output::devices()
                    .map(|items| println!("{}", serde_json::json!({"devices":items}))),
            );
        }
        [v] if v == "-V" || v == "--version" => {
            println!("jarvis-line {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        [cmd, flag] if cmd == "check-event" && flag == "--stdin" => {
            return jarvis_line_native::event::check_stdin()
        }
        [cmd, rest @ ..] if cmd == "native-speech-test" => return system_speech::test(rest),
        #[cfg(any(unix, windows))]
        [cmd, mode, rest @ ..] if cmd == "tts" && (mode == "test" || mode == "render") => {
            return report(test_voice(mode == "render", rest))
        }
        #[cfg(not(unix))]
        [cmd, sub, rest @ ..] if cmd == "instructions" && sub == "print" => {
            if let Some(s) = instructions::snippet(rest) {
                println!("{s}");
                return ExitCode::SUCCESS;
            }
        }
        _ => {}
    }
    #[cfg(windows)]
    {
        if let Some(bin) = env::current_exe()
            .ok()
            .as_deref()
            .and_then(std::path::Path::parent)
        {
            if let Some(code) = windows::run(&args, bin) {
                return code;
            }
        }
    }
    #[cfg(unix)]
    {
        let Ok(exe) = env::current_exe().and_then(|p| p.canonicalize()) else {
            eprintln!("Cannot locate native runtime.");
            return ExitCode::FAILURE;
        };
        let bin = exe.parent().expect("executable has a parent");
        match args.as_slice() {
            [v] if v == "audio-worker" => return worker::run(bin),
            [cmd, event]
                if cmd == "plugin-hook"
                    && (event == "SessionStart" || event == "PermissionRequest") =>
            {
                return plugin_hook::run(event, bin)
            }
            [cmd, rest @ ..] if cmd == "instructions" => {
                return report(instructions::command(rest))
            }
            [cmd, rest @ ..] if cmd == "queue" => {
                if let Some(code) = queue_cli::run(rest) {
                    return code;
                }
            }
            _ => {}
        }
        for handler in [
            watch::run,
            voice_setup::run,
            management::run,
            auxiliary::run,
        ] {
            if let Some(code) = handler(&args, bin) {
                return code;
            }
        }
    }
    eprintln!("Unrecognized or unsupported arguments; see jarvis-line --help.");
    ExitCode::from(2)
}

#[cfg(any(unix, windows))]
fn report(result: Result<(), String>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("{err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(any(unix, windows))]
fn test_voice(render: bool, args: &[OsString]) -> Result<(), String> {
    use std::{fs, path::Path};
    let mut text = "Jarvis line test is ready.";
    let mut assistant = None;
    let mut output = None;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.to_str() {
            Some("--text") => {
                text = iter
                    .next()
                    .and_then(|s| s.to_str())
                    .ok_or("missing UTF-8 text")?
            }
            Some("--assistant") if !render && assistant.is_none() => {
                let id = iter
                    .next()
                    .and_then(|s| s.to_str())
                    .ok_or("missing assistant")?;
                if !jarvis_line_native::integrations::SOURCES.contains(&id) {
                    return Err("unknown assistant".into());
                }
                assistant = Some(id);
            }
            Some("--output") if render => {
                output = Some(Path::new(iter.next().ok_or("missing WAV path")?))
            }
            _ => return Err("invalid voice test arguments".into()),
        }
    }
    if text.trim().is_empty() || text.len() > 16384 || text.contains('\0') {
        return Err("expected nonblank text up to 16384 bytes".into());
    }
    #[cfg(windows)]
    use crate::windows::{load_config, runtime::test_speech};
    #[cfg(unix)]
    use crate::{management::load_config, worker::test_speech};
    let mut cfg = load_config()?;
    if let Some(agent) = assistant {
        jarvis_line_native::integrations::rules::apply_output(
            &mut cfg,
            &serde_json::json!({"session_key":format!("{agent}:preview")}),
        );
    }
    if !render {
        return test_speech(&cfg, text);
    }
    library::playback_check(&cfg, cfg["tts"].as_str().unwrap_or("kokoro"))?;
    let out = output.ok_or("tts render requires --output NEW.wav")?;
    let parent = out
        .parent()
        .filter(|v| !v.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let dir = tempfile::tempdir_in(parent).map_err(|e| e.to_string())?;
    let wav = dir.path().join("render.wav");
    jarvis_line_native::voices::synthesize(&cfg, text, &wav)?;
    fs::hard_link(&wav, out)
        .map_err(|e| format!("cannot create output (existing files are never overwritten): {e}"))?;
    println!("Rendered {}", out.display());
    Ok(())
}
