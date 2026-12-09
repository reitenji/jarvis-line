//! Agent event v1 validation. The CLI receipt never serializes caller-supplied strings.
use serde_json::{json, Value};
use std::io::{self, Read, Write};
use std::process::ExitCode;
use std::slice;

const MAX_INPUT: usize = 64 * 1024;

struct Event {
    source: String,
    session_id: String,
    phase: &'static str,
    line: String,
    attention_type: Option<&'static str>,
}

fn space(c: char) -> bool {
    c.is_whitespace() || ('\x1c'..='\x1f').contains(&c)
}

fn string<'a>(value: &'a Value, key: &str) -> Result<&'a str, String> {
    match value.get(key) {
        None | Some(Value::Null) => Ok(""),
        Some(Value::String(s)) => Ok(s),
        _ => Err(format!("{key} must be a string")),
    }
}

fn identifier<'a>(event: &'a Value, key: &str) -> Result<&'a str, String> {
    let text = string(event, key)?.trim_matches(space);
    if text.is_empty() {
        return Err(format!("{key} is required"));
    }
    if text.chars().count() > 128 {
        return Err(format!("{key} must be at most 128 characters"));
    }
    if text.bytes().any(|c| c < 32 || c == 127) {
        return Err(format!("{key} contains control characters"));
    }
    Ok(text)
}

fn normalize(data: &[u8]) -> Result<Event, String> {
    let value: Value = serde_json::from_slice(data).map_err(|_| "invalid JSON")?;
    if !value.is_object() {
        return Err("event must be a JSON object".into());
    }
    match value.get("version") {
        Some(n) if n.as_u64() == Some(1) => {}
        Some(n) if n.is_i64() || n.is_u64() => return Err("unsupported event version".into()),
        _ => return Err("version must be an integer".into()),
    }
    if string(&value, "text")?.chars().count() > 16384 {
        return Err("text must be at most 16384 characters".into());
    }
    let phase = match identifier(&value, "phase")?
        .to_lowercase()
        .replace(' ', "_")
        .as_str()
    {
        "commentary" | "commentary_only" | "progress" | "status" => "commentary",
        "final" | "final_answer" | "final-response" | "final_response" => "final",
        "attention" => "attention",
        _ => return Err("phase must be commentary, final, or attention".into()),
    };
    let mut source = String::new();
    let mut gap = false;
    for c in identifier(&value, "source")?.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
            source.push(c);
            gap = false;
        } else if !gap {
            source.push('-');
            gap = true;
        }
    }
    let source = source.trim_matches('-');
    if source.is_empty() {
        return Err("source must contain a letter or number".into());
    }
    if source.starts_with("__") {
        return Err("source must not start with '__'".into());
    }
    let session_id = identifier(&value, "session_id")?;
    let mut line = String::new();
    for word in string(&value, "line")?
        .split(space)
        .filter(|w| !w.is_empty())
    {
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    if line.is_empty() {
        return Err("line is required".into());
    }
    if line.chars().count() > 4096 {
        return Err("line must be at most 4096 characters".into());
    }
    let kind = string(&value, "attention_type")?
        .trim_matches(space)
        .to_lowercase()
        .replace([' ', '-'], "_");
    let attention_type = match (phase, kind.as_str()) {
        ("attention", "input_required") => Some("input_required"),
        ("attention", "permission_request") => Some("permission_request"),
        ("attention", _) => {
            return Err("attention_type must be one of: input_required, permission_request".into())
        }
        (_, "") => None,
        _ => return Err("attention_type is only valid for attention events".into()),
    };
    Ok(Event {
        source: source.into(),
        session_id: session_id.into(),
        phase,
        line,
        attention_type,
    })
}

/// Validate one bounded stdin object, without entering the speaking runtime.
pub fn check_stdin() -> ExitCode {
    let mut bytes = Vec::new();
    let result: Result<Value, String> = (|| {
        io::stdin()
            .lock()
            .take(MAX_INPUT as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "cannot read stdin")?;
        if bytes.len() > MAX_INPUT {
            return Err("stdin payload exceeds 64 KiB".into());
        }
        let event = normalize(&bytes)?;
        Ok(
            json!({"ok":true, "version":1, "phase":event.phase, "attention_type":event.attention_type}),
        )
    })();
    match result {
        Ok(receipt) if writeln!(io::stdout().lock(), "{receipt}").is_ok() => ExitCode::SUCCESS,
        Ok(_) => ExitCode::FAILURE,
        Err(error) => {
            let _ = writeln!(
                io::stderr().lock(),
                "{}",
                json!({"ok":false, "error":error})
            );
            ExitCode::from(2)
        }
    }
}

/// Return normalized fields or a bounded validation error for the in-process caller.
/// # Safety
/// Input and output must be disjoint and valid for the indicated lengths.
#[no_mangle]
pub unsafe extern "C" fn jarvis_event_v1(
    data: *const u8,
    len: usize,
    output: *mut u8,
    capacity: usize,
) -> isize {
    if data.is_null() || output.is_null() || len > MAX_INPUT || capacity > MAX_INPUT {
        return -1;
    }
    let result = match normalize(slice::from_raw_parts(data, len)) {
        Ok(e) => json!({"version":1, "source":e.source, "session_id":e.session_id,
                        "phase":e.phase, "line":e.line, "attention_type":e.attention_type}),
        Err(error) => json!({"error":error}),
    };
    let mut buf = slice::from_raw_parts_mut(output, capacity);
    if serde_json::to_writer(&mut buf, &result).is_err() {
        return -1;
    }
    (capacity - buf.len()) as isize
}
