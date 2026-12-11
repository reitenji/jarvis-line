//! Reviewed setup request shared by the packaged native CLIs.
use serde_json::{json, Value};
type R<T> = Result<T, String>;
const TARGETS: [&str; 4] = ["agents", "codex", "claude", "gemini"];
pub(crate) const MODES: [&str; 3] = ["final_only", "commentary_and_final", "off"];
pub(crate) const BACKENDS: [&str; 5] = ["kokoro", "system", "macos", "command", "piper"];
fn letter(c: char) -> bool {
    #[cfg(target_os = "macos")]
    {
        #[link(name = "CoreFoundation", kind = "framework")]
        extern "C" {
            fn CFCharacterSetGetPredefined(id: i32) -> *const libc::c_void;
            fn CFCharacterSetIsLongCharacterMember(set: *const libc::c_void, ch: u32) -> u8;
        }
        unsafe {
            CFCharacterSetIsLongCharacterMember(CFCharacterSetGetPredefined(5), c as u32) != 0
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        c.is_alphabetic()
    }
}
pub(crate) fn language(raw: &str) -> R<String> {
    if raw.chars().any(char::is_control) {
        return Err("language name is invalid".into());
    }
    let s = raw.trim();
    if s.is_empty() || s.len() <= 3 && s.bytes().all(|b| b.is_ascii_alphabetic()) {
        return Err("use a full language name, for example \"English\" or \"Turkish\"".into());
    }
    if s.chars().count() > 80 {
        return Err("language name is invalid".into());
    }
    if !s.chars().all(|c| letter(c) || " -'\u{2019}()".contains(c)) {
        return Err("language name contains unsupported characters".into());
    }
    Ok(match s.to_lowercase().as_str() {
        "english" => "English",
        "turkish" => "Turkish",
        _ => s,
    }
    .into())
}
pub(crate) fn plan(mut p: Value) -> R<Value> {
    let obj = p.as_object().ok_or("setup plan must be an object")?;
    let bools = [
        "attention_enabled",
        "install_kokoro",
        "accept_kokoro_license",
        "install_piper",
        "accept_piper_license",
        "install_codex_hook",
        "install_claude_hook",
        "start_runtime",
        "test_voice",
    ];
    if let Some(k) = obj.keys().find(|k| {
        !bools.contains(&k.as_str())
            && !(cfg!(windows) && matches!(k.as_str(), "volume_percent" | "final_chime_enabled"))
            && ![
                "version",
                "language",
                "tts",
                "speak_mode",
                "agent_target",
                "instruction_scope",
                "project_path",
            ]
            .contains(&k.as_str())
    }) {
        return Err(format!("unknown field: {k}"));
    }
    if p["version"] != 1 {
        return Err("unsupported setup plan version".into());
    }
    #[cfg(windows)]
    {
        if obj
            .get("volume_percent")
            .is_some_and(|v| v.as_u64().is_none_or(|n| n > 100))
        {
            return Err("volume_percent must be a whole number between 0 and 100".into());
        }
        if obj
            .get("final_chime_enabled")
            .is_some_and(|v| !v.is_boolean())
        {
            return Err("final_chime_enabled must be boolean".into());
        }
    }
    p["language"] = language(p["language"].as_str().unwrap_or(""))?.into();
    for (k, opts) in [
        ("tts", &BACKENDS[..]),
        ("speak_mode", &MODES[..]),
        ("agent_target", &TARGETS[..]),
        ("instruction_scope", &["project", "global"][..]),
    ] {
        if !p[k].as_str().is_some_and(|s| opts.contains(&s)) {
            let val = p[k]
                .as_str()
                .map(|s| format!("'{s}'"))
                .unwrap_or_else(|| match &p[k] {
                    Value::Null => "None".into(),
                    Value::Bool(true) => "True".into(),
                    Value::Bool(false) => "False".into(),
                    v => v.to_string(),
                });
            return Err(format!("invalid {k}: {val}"));
        }
    }
    for k in bools {
        if p.get(k).is_none() {
            p[k] = json!(k == "start_runtime")
        } else if !p[k].is_boolean() {
            return Err(format!("{k} must be boolean"));
        }
    }
    if p["install_piper"] != p["accept_piper_license"] {
        return Err("Piper installation and explicit license acceptance must agree".into());
    }
    if p["install_piper"] == true && (p["tts"] != "piper" || p["language"] != "English") {
        return Err("verified Piper install requires English and the piper backend".into());
    }
    if p["install_kokoro"] == true && (p["tts"] != "kokoro" || p["language"] != "English") {
        return Err("verified Kokoro install requires English and the kokoro backend".into());
    }
    if p["install_kokoro"] != p["accept_kokoro_license"] {
        return Err(if p["install_kokoro"] == true {
            "Kokoro installation requires explicit license acceptance"
        } else {
            "Kokoro license acceptance requires an installation request"
        }
        .into());
    }
    if p["install_codex_hook"] == true && p["agent_target"] != "codex" {
        return Err("Codex hook installation requires the codex target".into());
    }
    if p["install_claude_hook"] == true {
        if cfg!(windows) {
            return Err("Claude Code hook installation is not available on Windows yet".into());
        }
        if p["agent_target"] != "claude" {
            return Err("Claude Code hook installation requires the claude target".into());
        }
    }
    if !p["project_path"].is_null() {
        if p["project_path"].as_str().is_none_or(|s| s.contains('\0')) {
            return Err("project_path must be a safe string or null".into());
        }
        if p["instruction_scope"] == "global" {
            return Err("global instruction scope cannot include project_path".into());
        }
    }
    Ok(p)
}
