use std::ffi::OsString;

const STRICT: &str = include_str!("../templates/instructions-strict.txt");
const MINIMAL: &str = include_str!("../templates/instructions-minimal.txt");

// Only renders: no config writes or edits to user files.
pub fn snippet(args: &[OsString]) -> Option<String> {
    let mut args = args.iter();
    let mut template = STRICT;
    let mut language = "English";
    let mut has_target = false;
    while let Some(arg) = args.next() {
        let arg = arg.to_str()?;
        let (flag, inline) = arg
            .split_once('=')
            .map_or((arg, None), |(k, v)| (k, Some(v)));
        match flag {
            "--style" | "--language" => {
                let value = match inline {
                    Some(v) => v,
                    None => {
                        let v = args.next()?.to_str()?;
                        if v.starts_with('-') {
                            return None;
                        }
                        v
                    }
                };
                if flag == "--style" {
                    template = match value {
                        "strict" => STRICT,
                        "minimal" => MINIMAL,
                        _ => return None,
                    };
                } else {
                    // Python str.strip also treats the four ASCII separators as whitespace.
                    let v = value.trim_matches(|c: char| {
                        c.is_whitespace() || matches!(c, '\u{1c}'..='\u{1f}')
                    });
                    if v.chars().count() > 80
                        || !v.chars().all(|c| c.is_alphabetic() || " -'’()".contains(c))
                        || (v.is_ascii()
                            && v.chars().all(|c| c.is_ascii_alphabetic())
                            && v.len() <= 3)
                    {
                        return None;
                    }
                    language = match v.to_lowercase().as_str() {
                        "" | "en" | "tr" | "user" | "user language" | "same as user" => {
                            return None
                        }
                        "english" => "English",
                        "turkish" => "Turkish",
                        _ => v,
                    };
                }
            }
            "--apply-tts" if inline.is_none() => {}
            "agents" | "codex" | "claude" | "gemini" | "antigravity"
                if !has_target && inline.is_none() =>
            {
                has_target = true;
            }
            _ => return None,
        }
    }
    Some(template.replace("{language}", language))
}

#[cfg(unix)]
pub fn command(args: &[OsString]) -> Result<(), String> {
    use std::path::{Path, PathBuf};
    let Some(action @ ("install" | "doctor" | "print")) = args.first().and_then(|a| a.to_str())
    else {
        return Err("expected instructions print, install or doctor".into());
    };
    let mut target = "agents";
    let mut path = None;
    let mut replace = false;
    let mut sync = action == "install";
    let mut apply_tts = false;
    let mut values = Vec::new();
    let mut language = "English";
    let mut iter = args[1..].iter();
    while let Some(arg) = iter.next() {
        let s = arg.to_str().ok_or("expected UTF-8 options")?;
        let (key, inline) = s.split_once('=').map_or((s, None), |(k, v)| (k, Some(v)));
        match key {
            "--path" if action != "print" => {
                path = Some(match inline {
                    Some(p) => PathBuf::from(p),
                    None => PathBuf::from(iter.next().ok_or("missing path")?),
                });
            }
            "--no-sync-config" if action == "install" && inline.is_none() => sync = false,
            "--sync-config" if action == "print" && inline.is_none() => sync = true,
            "--apply-tts" if action != "doctor" && inline.is_none() => apply_tts = true,
            "--replace" if action == "install" && inline.is_none() => replace = true,
            "--style" | "--language" if action != "doctor" => {
                let v = match inline {
                    Some(v) => v,
                    None => iter
                        .next()
                        .and_then(|a| a.to_str())
                        .ok_or("missing option value")?,
                };
                values.push(OsString::from(key));
                values.push(OsString::from(v));
                if key == "--language" {
                    language = v.trim();
                }
            }
            "agents" | "codex" | "claude" | "gemini" | "antigravity" if inline.is_none() => {
                target = s;
                values.push(arg.clone());
            }
            _ => return Err(format!("invalid instructions option: {key}")),
        }
    }
    // Validate synchronized configuration before touching the instruction file.
    let saved = sync.then(crate::management::load_config).transpose()?;
    let explicit_language = values.iter().any(|key| key == "--language");
    if action == "install" && !explicit_language {
        if let Some(previous) = saved.as_ref().and_then(|cfg| cfg["line_language"].as_str()) {
            language = previous;
            values.extend([OsString::from("--language"), OsString::from(previous)]);
        }
    }
    let snippet = snippet(&values).ok_or("invalid target, style or full language name")?;
    let path = path.unwrap_or_else(|| {
        Path::new(match target {
            "claude" => "CLAUDE.md",
            "gemini" => "GEMINI.md",
            _ => "AGENTS.md",
        })
        .to_owned()
    });
    if action == "doctor" {
        use std::io::Read;
        let f = std::fs::File::open(&path).map_err(|_| "instruction file not found")?;
        if !f
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() <= 4 * 1024 * 1024)
        {
            return Err("expected a regular instruction file".into());
        }
        let mut s = String::new();
        f.take(4 * 1024 * 1024 + 1)
            .read_to_string(&mut s)
            .map_err(|_| "cannot read instructions")?;
        if !s.contains("## Jarvis Line")
            || !s.contains("Jarvis line:")
            || !s.to_lowercase().contains("exactly one")
        {
            return Err("instructions incomplete; print a snippet and review the file".into());
        }
        println!("Instructions look ready.");
        return Ok(());
    }
    if action == "install" {
        let changed = crate::instruction_file::install(&path, &snippet, replace)
            .map_err(|e| e.to_string())?;
        println!(
            "{}: {}",
            if changed {
                "Installed instructions"
            } else {
                "Instructions already exist"
            },
            path.display()
        );
        // Re-running install with no language choice must not reset an existing profile.
        if !changed && !apply_tts && !explicit_language {
            return Ok(());
        }
    }
    if let Some(cfg) = saved.as_ref() {
        let language = match language.to_ascii_lowercase().as_str() {
            "english" => "English",
            "turkish" => "Turkish",
            _ => language,
        };
        let mut patch = serde_json::json!({"line_language":language});
        if language == "English" && (apply_tts || cfg["tts"] == "kokoro") {
            patch["lang"] = "en-gb".into();
        }
        if apply_tts {
            match language {
                "English" => patch["tts"] = "kokoro".into(),
                "Turkish" => patch["tts"] = "command".into(),
                _ => (),
            }
        }
        crate::management::patch_config(&patch)?;
    }
    if action == "print" {
        println!("{snippet}");
    }
    Ok(())
}
