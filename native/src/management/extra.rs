use super::{
    fs::{Dir, R},
    health, storage,
};
use serde_json::{json, Value};
use std::{ffi::OsString, path::Path};

fn profiles(h: &Path, op: &str, name: Option<&str>) -> R<i32> {
    const FILE: &str = "profiles.json";
    const OLD: &str = "jarvis_line_profiles.json";
    let root = Dir::home(h)?;
    let write = matches!(op, "save" | "delete" | "migrate");
    let current = if op == "save" {
        Some(super::load_config()?)
    } else {
        None
    };
    let primary = storage::support_dir(h, write)?;
    let mut previous = None;
    if let Some((d, _)) = &primary {
        if write {
            Dir::lock(&d.0)?;
        }
        previous = d.read(FILE)?.map(|(b, _)| b);
    }
    let mut from_legacy = false;
    if previous.is_none() {
        if let Some((d, _)) = root.walk(&storage::HOOKS, false)? {
            if let Some(link) = d.link(OLD)? {
                if link != storage::support(h).join(FILE) {
                    return Err("Refusing a redirected profile file".into());
                }
            } else {
                previous = d.read(OLD)?.map(|(b, _)| b);
                from_legacy = previous.is_some();
            }
        }
    }
    let mut p = previous
        .as_deref()
        .map(storage::object)
        .transpose()?
        .unwrap_or_else(|| json!({}));
    let values = p.as_object_mut().unwrap();
    let k = name.unwrap_or("");
    if name.is_some() && (k.trim().is_empty() || k.len() > 160 || k.chars().any(char::is_control)) {
        return Err("invalid profile name".into());
    }
    match op {
        "list" => {
            for (key, item) in values {
                println!(
                    "{key}: tts={} speak_mode={}",
                    item["tts"], item["speak_mode"]
                );
            }
            return Ok(0);
        }
        "use" => {
            let selected = values
                .get(k)
                .filter(|v| v.is_object())
                .ok_or("Profile not found")?;
            let (old, _) = storage::read(h, false)?;
            storage::save(h, selected, Some(&old), false)?;
            return Ok(0);
        }
        "delete" => {
            values.remove(k).ok_or("Profile not found")?;
        }
        "save" => {
            values.insert(k.into(), current.unwrap());
        }
        "migrate" if !from_legacy => return Ok(0),
        "migrate" => (),
        _ => return Err("invalid profile operation".into()),
    }
    let (d, created) = primary.ok_or("no profile directory")?;
    let mut marker = storage::marker(&d, created)?;
    let old = storage::file_id(&d, FILE)?;
    let owned = !from_legacy && (old.is_none() || old.as_deref() == marker["files"][FILE].as_str());
    d.replace(FILE, &storage::bytes(&p))?;
    if owned {
        marker["files"][FILE] = json!(storage::file_id(&d, FILE)?);
    } else {
        marker["files"].as_object_mut().unwrap().remove(FILE);
    }
    if created || owned || d.read(".app-owned-settings.json")?.is_some() {
        d.replace(".app-owned-settings.json", &storage::bytes(&marker))?;
    }
    Ok(0)
}

fn init(args: &[&str], bin: &Path, default_only: bool) -> R<i32> {
    let mut lang = None;
    let mut target = None;
    let mut path = None;
    let (mut codex, mut test, mut write, mut skip, mut apply) = (false, false, false, false, false);
    let mut claude = false;
    let mut iter = args.iter().copied();
    while let Some(s) = iter.next() {
        match s {
            "--test" => test = true,
            "--codex" if !default_only => codex = true,
            "--claude" if !default_only => claude = true,
            "--write-instructions" if !default_only => write = true,
            "--no-instructions" if !default_only => skip = true,
            "--apply-tts" if !default_only => apply = true,
            "--language" if !default_only => lang = Some(iter.next().ok_or("missing language")?),
            "--target" if !default_only => target = Some(iter.next().ok_or("missing target")?),
            "--path" if !default_only => path = Some(iter.next().ok_or("missing path")?),
            _ => return Err("unsupported setup option".into()),
        }
    }
    let h = storage::home()?;
    let cfg = super::load_config()?;
    let language = lang.or(cfg["line_language"].as_str()).unwrap_or("English");
    let target = target.unwrap_or(if claude { "claude" } else { "agents" });
    let mut args: Vec<OsString> = [target, "--language", language]
        .into_iter()
        .map(Into::into)
        .collect();
    crate::instructions::snippet(&args).ok_or("invalid target or language")?;
    let (_, existing) = storage::read(&h, false)?;
    if existing.is_none() {
        let engine = if language.eq_ignore_ascii_case("English")
            && crate::voice_setup::ready("kokoro", &cfg).is_ok()
        {
            "kokoro"
        } else {
            "system"
        };
        super::patch_config(&json!({"tts":engine,"line_language":language}))?;
    }
    if codex {
        super::hooks::connect(&h, bin, true)?;
    }
    if claude {
        super::claude::edit(&h, bin, true)?;
    }
    if !default_only && !skip {
        if apply {
            args.push("--apply-tts".into());
        }
        if write {
            args.insert(0, "install".into());
            if let Some(p) = path {
                args.extend(["--path".into(), p.into()]);
            }
        } else {
            args.insert(0, "print".into());
            args.push("--sync-config".into());
        }
        crate::instructions::command(&args)?;
        if !write {
            println!("Paste the snippet into your agent's instructions. No Markdown was changed.");
        }
    }
    health::runtime(&h, bin, "start", test)
}

fn wizard(bin: &Path, test: bool) -> R<i32> {
    use std::io::{BufRead, IsTerminal, Read, Write};
    if !std::io::stdin().is_terminal() {
        return Err(
            "Use setup --default or setup apply --stdin --json for non-interactive setup.".into(),
        );
    }
    fn prompt(label: &str, default: &str) -> R<String> {
        print!("{label} [{default}]: ");
        std::io::stdout().flush().map_err(|e| e.to_string())?;
        let mut s = String::new();
        if std::io::stdin()
            .lock()
            .take(1025)
            .read_line(&mut s)
            .map_err(|e| e.to_string())?
            == 0
            || s.len() > 1024
        {
            return Err("Setup cancelled".into());
        }
        Ok(if s.trim().is_empty() {
            default.into()
        } else {
            s.trim().into()
        })
    }
    let current = super::load_config()?;
    let lang = prompt(
        "Spoken language",
        current["line_language"].as_str().unwrap_or("English"),
    )?;
    let tts = prompt(
        "Voice (system, kokoro, piper, macos, command)",
        current["tts"].as_str().unwrap_or("system"),
    )?;
    let target = prompt(
        "Instruction template (codex, agents, claude, gemini)",
        "agents",
    )?;
    let mode = prompt(
        "Speak mode (final_only or commentary_and_final)",
        current["speak_mode"].as_str().unwrap_or("final_only"),
    )?;
    let mut p = json!({"version":1,"tts":tts,"language":lang,"speak_mode":mode,"agent_target":target,"instruction_scope":"global","start_runtime":true,"test_voice":test,
                     "attention_enabled":current["attention_enabled"].as_bool().unwrap_or(false)});
    if matches!(tts.as_str(), "piper" | "kokoro")
        && crate::voice_setup::ready(&tts, &current).is_err()
    {
        let label = if tts == "piper" {
            "Piper English model: https://huggingface.co/vishalrao8/piper-jarvis-high (MIT)"
        } else {
            "Kokoro: https://github.com/thewh1teagle/kokoro-onnx/releases/tag/model-files-v1.0 (Apache-2.0)"
        };
        if !prompt(
            &format!("{label}. Download this model and accept its license? Type yes"),
            "no",
        )?
        .eq_ignore_ascii_case("yes")
        {
            println!("Cancelled. No changes made.");
            return Ok(0);
        }
        p[format!("install_{tts}")] = true.into();
        p[format!("accept_{tts}_license")] = true.into();
    }
    if target == "codex" {
        p["install_codex_hook"] = prompt("Install or refresh the Codex hooks? Type yes", "no")?
            .eq_ignore_ascii_case("yes")
            .into();
    }
    if target == "claude" {
        p["install_claude_hook"] =
            prompt("Install or refresh the Claude Code hooks? Type yes", "no")?
                .eq_ignore_ascii_case("yes")
                .into();
    }
    if !prompt(
        &format!("Apply {lang}, {tts}, {mode} for {target}? Type yes"),
        "no",
    )?
    .eq_ignore_ascii_case("yes")
    {
        println!("Cancelled. No changes made.");
        return Ok(0);
    }
    super::setup::apply_request(&storage::home()?, bin, Ok(p))
}

pub(super) fn run(args: &[&str], bin: &Path) -> Option<R<i32>> {
    Some(match args {
        ["init", rest @ ..] => init(rest, bin, false),
        ["setup"] => wizard(bin, false),
        ["setup", "--test"] => wizard(bin, true),
        ["setup", "--default", rest @ ..] => init(rest, bin, true),
        ["config", "profile", "list"] => storage::home().and_then(|h| profiles(&h, "list", None)),
        ["config", "profile", op @ ("save" | "use" | "delete"), name] => {
            storage::home().and_then(|h| profiles(&h, op, Some(name)))
        }
        ["config", "prefix", rest @ ..] => (|| {
            let cfg = super::load_config()?;
            let mut values: Vec<String> = match &cfg["line_prefixes"] {
                Value::Array(a) => a
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect(),
                Value::String(s) => s.split(',').map(|s| s.trim().to_owned()).collect(),
                _ => vec!["Jarvis line:".into()],
            };
            match rest {
                ["list"] => {
                    for v in values {
                        println!("{v}");
                    }
                    return Ok(0);
                }
                [op @ ("add" | "remove"), p]
                    if !p.is_empty() && p.len() <= 120 && !p.chars().any(char::is_control) =>
                {
                    if *op == "remove" {
                        values.retain(|v| v != p)
                    } else if !values.iter().any(|v| v == p) {
                        values.push(p.to_string())
                    }
                }
                _ => return Err("invalid prefix arguments".into()),
            }
            super::patch_config(&json!({"line_prefixes":values}))?;
            Ok(0)
        })(),
        ["migrate-config"] | ["migrate-config", "--remove-legacy"] => (|| {
            let h = storage::home()?;
            super::patch_config(&json!({}))?;
            profiles(&h, "migrate", None)?;
            if args.len() > 1 {
                if let Some((d, _)) = Dir::home(&h)?.walk(&storage::HOOKS, false)? {
                    let n = "kokoro_tts_config.json";
                    if d.link(n)?.as_ref() == Some(&storage::support(&h).join("config.json")) {
                        d.unlink(n, false).map_err(|e| e.to_string())?;
                    } else if d.read(n)?.is_some() {
                        return Err(
                            "Legacy settings were preserved: verify the backup before removal."
                                .into(),
                        );
                    }
                }
            }
            println!("Migrated settings.");
            Ok(0)
        })(),
        _ => return None,
    })
}
