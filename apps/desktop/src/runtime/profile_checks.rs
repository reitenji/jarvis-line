//! Inspect only the user's standard instruction files. Never open a path from a transcript.
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, Read},
    path::Path,
};

pub(super) fn account_rules() -> Value {
    let Some(home) = std::env::home_dir() else {
        return Value::Null;
    };
    let codex = home.join(".codex");
    let override_file = codex.join("AGENTS.override.md");
    let primary = if override_file.symlink_metadata().is_ok_and(|m| m.len() != 0) {
        override_file
    } else {
        codex.join("AGENTS.md")
    };
    json!({"codex":rules(&primary),"claude":rules(&home.join(".claude/CLAUDE.md")),
        "antigravity":rules(&home.join(".gemini/GEMINI.md"))})
}

pub(super) fn rules(path: &Path) -> Value {
    const MAX: u64 = 1024 * 1024;
    let unreadable = json!({"unreadable":true});
    match path.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Value::Null,
        Ok(m) if m.is_file() && m.len() <= MAX => (),
        _ => return unreadable,
    }
    let mut body = String::new();
    if fs::File::open(path)
        .and_then(|f| f.take(MAX + 1).read_to_string(&mut body))
        .is_err()
        || body.len() as u64 > MAX
    {
        return unreadable;
    }
    let mut languages = Vec::new();
    let mut found = false;
    for line in body.lines() {
        let line = line.trim_start_matches([' ', '\t', '-', '*']);
        found |= line.starts_with("## Jarvis Line") || line.contains("Jarvis line:");
        if let Some(language) = line
            .strip_prefix("Any `Jarvis line` must be written in ")
            .and_then(|s| s.strip_suffix('.'))
            .filter(|s| crate::speech_profiles::valid_language(s))
        {
            found = true;
            if languages.len() < 8 && !languages.contains(&language) {
                languages.push(language);
            }
        }
    }
    if !found {
        return Value::Null;
    }
    json!({"languages":languages,"file":path.file_name().and_then(|n|n.to_str())})
}
