use super::{
    commands::{backend, lifecycle},
    contract, hooks,
    io::{self, R},
    runtime, setup,
    store::Paths,
};
#[path = "../../instruction_merge.rs"]
mod text;
use serde_json::{json, Value};
use std::{
    ffi::OsString,
    io::{BufRead, IsTerminal, Write},
    path::{Path, PathBuf},
};

pub fn instructions(p: &Paths, action: &str, args: &[&str]) -> R<u8> {
    if !matches!(action, "install" | "print" | "doctor") {
        return Err("Unknown instructions action".into());
    }
    let mut iter = args.iter();
    let mut target = "agents";
    let mut path = None;
    let mut sync = action == "install";
    let (mut replace, mut apply) = (false, false);
    let mut lang = "English".to_owned();
    let mut snippet = Vec::<OsString>::new();
    while let Some(s) = iter.next() {
        let (k, arg) = s.split_once('=').map_or((*s, None), |(k, v)| (k, Some(v)));
        let mut val = || {
            arg.or_else(|| iter.next().copied())
                .ok_or("Missing option value")
        };
        match k {
            "--style" | "--language" if action != "doctor" => {
                let v = val()?;
                if k == "--language" {
                    lang = contract::language(v)?
                }
                snippet.extend([k.into(), v.into()])
            }
            "--path" if action != "print" => path = Some(PathBuf::from(val()?)),
            "--replace" if action == "install" && arg.is_none() => replace = true,
            "--no-sync-config" if action == "install" && arg.is_none() => sync = false,
            "--sync-config" if action == "print" && arg.is_none() => sync = true,
            "--apply-tts" if action != "doctor" && arg.is_none() => apply = true,
            "agents" | "codex" | "claude" | "gemini" if arg.is_none() => {
                target = k;
                snippet.push(k.into())
            }
            _ => return Err("Invalid instructions arguments".into()),
        }
    }
    let snippet =
        crate::instructions::snippet(&snippet).ok_or("Invalid target, style or language")?;
    if action != "print" {
        let file = path.unwrap_or_else(|| {
            match target {
                "claude" => "CLAUDE.md",
                "gemini" => "GEMINI.md",
                _ => "AGENTS.md",
            }
            .into()
        });
        let path = if file.is_absolute() {
            file
        } else {
            std::env::current_dir()
                .map_err(|e| e.to_string())?
                .join(file)
        };
        let old = io::read(&path)?;
        let bytes = old.as_deref().unwrap_or_default();
        if bytes.len() > 4 * 1024 * 1024 {
            return Err("Instruction file too large".into());
        }
        let old_text = std::str::from_utf8(bytes).map_err(|_| "Expected UTF-8 instruction file")?;
        if action == "doctor" {
            if !old_text.contains("## Jarvis Line")
                || !old_text.contains("Jarvis line:")
                || !old_text.to_lowercase().contains("exactly one")
            {
                return Err("Instructions incomplete; print a snippet and review the file.".into());
            }
            println!("Instructions look ready.");
            return Ok(0);
        }
        let new = text::merge(old_text, &snippet, replace).map_err(|e| e.to_string())?;
        if new != old_text {
            io::publish(&path, old.as_deref(), new.as_bytes())?;
            println!("Installed instructions: {}", path.display())
        } else {
            println!("Instructions already exist: {}", path.display())
        }
    }
    if sync {
        let mut v = json!({"line_language":lang});
        let c = p.effective()?;
        if lang == "English" && (apply || c["tts"] == "kokoro") {
            v["lang"] = "en-gb".into()
        }
        if apply {
            match lang.as_str() {
                "English" => v["tts"] = "kokoro".into(),
                "Turkish" => v["tts"] = "command".into(),
                _ => (),
            }
        }
        p.save(&v, None, false)?;
    }
    if action == "print" {
        println!("{snippet}")
    }
    Ok(0)
}
pub fn init(p: &Paths, bin: &Path, a: &[&str], default_only: bool) -> R<u8> {
    let c = p.effective()?;
    let mut language = c["line_language"].as_str().unwrap_or("English");
    let (mut test, mut hook, mut write, mut skip, mut apply) = (false, false, false, false, false);
    let mut claude = false;
    let mut path = None;
    let mut target = None;
    let mut i = a.iter();
    while let Some(opt) = i.next() {
        match *opt {
            "--test" => test = true,
            "--codex" if !default_only => hook = true,
            "--claude" if !default_only => claude = true,
            "--write-instructions" if !default_only => write = true,
            "--no-instructions" if !default_only => skip = true,
            "--apply-tts" if !default_only => apply = true,
            "--language" if !default_only => language = i.next().ok_or("missing language")?,
            "--target" if !default_only => target = Some(*i.next().ok_or("missing target")?),
            "--path" if !default_only => path = Some(*i.next().ok_or("missing path")?),
            _ => return Err("Unsupported setup option".into()),
        }
    }
    let lang = contract::language(language)?;
    let target = target.unwrap_or(if claude { "claude" } else { "agents" });
    let mut args = vec![target, "--language", &lang];
    crate::instructions::snippet(&args.iter().map(OsString::from).collect::<Vec<_>>())
        .ok_or("invalid instructions target")?;
    p.preflight()?;
    let mut changes = io::Changes::default();
    let mut edits = json!({});
    if p.raw()?.1.is_none() {
        let id = if lang == "English" && backend(p, bin, "kokoro", &c).is_ok() {
            "kokoro"
        } else {
            "system"
        };
        backend(p, bin, id, &c)?;
        edits = json!({"tts":id,"line_language":lang});
    }
    if hook {
        hooks::stage(&mut changes, p, bin, true)?;
        edits["integration_codex_enabled"] = true.into();
    }
    if claude {
        super::claude::stage(&mut changes, p, bin)?;
        edits["integration_claude_enabled"] = true.into();
    }
    if !edits.as_object().unwrap().is_empty() {
        p.save_with(changes, &edits, None, false)?;
    }
    if !default_only && !skip {
        if apply {
            args.push("--apply-tts")
        }
        if write {
            if let Some(path) = path {
                args.extend(["--path", path])
            }
        } else {
            args.push("--sync-config")
        }
        instructions(p, if write { "install" } else { "print" }, &args)?;
    }
    lifecycle(bin, "start")?;
    if test {
        runtime::test_speech(&p.effective()?, "This is a voice preview.")?
    }
    Ok(0)
}
fn prompt(label: &str, default: &str) -> R<String> {
    print!("{label} [{default}]: ");
    std::io::stdout().flush().map_err(|e| e.to_string())?;
    let mut line = String::new();
    if std::io::stdin()
        .lock()
        .read_line(&mut line)
        .map_err(|e| e.to_string())?
        == 0
    {
        return Err("Setup cancelled at end of input".into());
    }
    Ok(if line.trim().is_empty() {
        default
    } else {
        line.trim()
    }
    .into())
}
pub fn wizard(p: &Paths, bin: &Path, test: bool) -> R<u8> {
    if !std::io::stdin().is_terminal() {
        return Err(
            "Use setup --default or setup apply --stdin --json for non-interactive setup.".into(),
        );
    }
    let c = p.effective()?;
    let lang = contract::language(&prompt(
        "Spoken language",
        c["line_language"].as_str().unwrap_or("English"),
    )?)?;
    let info = setup::inspect(p, bin, Some(&lang))?;
    let default = info["backend_options"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["recommended"] == true)
        .and_then(|v| v["id"].as_str())
        .unwrap_or("system");
    let id = prompt("Voice backend (system, kokoro, piper, command)", default)?;
    let mode = prompt(
        "Speak mode (final_only, commentary_and_final, off)",
        c["speak_mode"].as_str().unwrap_or("final_only"),
    )?;
    let target = prompt(
        "Instruction template (codex, agents, claude, gemini)",
        "codex",
    )?;
    let mut v = json!({"version":1,"language":lang,"tts":id,"agent_target":target,"instruction_scope":"global","speak_mode":mode,"attention_enabled":c["attention_enabled"].as_bool().unwrap_or(false),"start_runtime":true,"test_voice":test});
    if matches!(id.as_str(), "kokoro" | "piper") && backend(p, bin, &id, &c).is_err() {
        let license = if id == "kokoro" {
            "Kokoro (Apache-2.0): https://github.com/thewh1teagle/kokoro-onnx/releases/tag/model-files-v1.0"
        } else {
            "Piper (MIT): https://huggingface.co/vishalrao8/piper-jarvis-high"
        };
        if !prompt(
            &format!("{license}. Download and accept its license? Type yes"),
            "no",
        )?
        .eq_ignore_ascii_case("yes")
        {
            println!("Cancelled. No changes made.");
            return Ok(0);
        }
        v[format!("install_{id}")] = Value::Bool(true);
        v[format!("accept_{id}_license")] = Value::Bool(true);
    }
    if target == "codex" {
        v["install_codex_hook"] = prompt("Install or refresh Codex hooks? Type yes", "no")?
            .eq_ignore_ascii_case("yes")
            .into()
    } else if target == "claude" {
        v["install_claude_hook"] = prompt(
            "Install or refresh Claude Code hooks and enable speech? Type yes",
            "no",
        )?
        .eq_ignore_ascii_case("yes")
        .into()
    }
    let v = contract::plan(v)?;
    if !prompt(
        &format!("Apply {lang}, {id}, {mode} for {target}? Type yes"),
        "no",
    )?
    .eq_ignore_ascii_case("yes")
    {
        println!("Cancelled. No changes made.");
        return Ok(0);
    }
    let (n, out) = setup::apply(p, bin, Ok(v));
    println!("{out}");
    Ok(n)
}
