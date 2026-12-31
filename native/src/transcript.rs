//! Project one JSONL record. No queue, configuration, or watcher state lives here.
use serde_json::{json, Value};
use std::slice;

const MAX_RECORD: usize = 1024 * 1024;
const PREFIX: &str = "Jarvis line:";

fn collect(value: &Value, text: &mut String) {
    match value {
        Value::String(s) if !s.is_empty() => {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(s);
        }
        Value::Array(items) => items.iter().for_each(|v| collect(v, text)),
        Value::Object(_) => {
            collect(&value["text"], text);
            if value["type"].is_null()
                || matches!(
                    value["type"].as_str(),
                    Some("text" | "output_text" | "input_text")
                )
            {
                collect(&value["content"], text);
                collect(&value["value"], text);
            }
        }
        _ => {}
    }
}

fn py_space(c: char) -> bool {
    c.is_whitespace() || ('\x1c'..='\x1f').contains(&c)
}

// An empty marker can match across newlines in Python. Leave it and Unicode
// case-fold exceptions to the original regex rather than approximating them.
fn selected(text: &str) -> Result<Option<&str>, ()> {
    let mut last = None;
    for line in text.trim_matches(py_space).split('\n') {
        if line
            .get(..PREFIX.len())
            .is_some_and(|s| s.eq_ignore_ascii_case(PREFIX))
        {
            let rest = line[PREFIX.len()..].trim_matches(py_space);
            if rest.is_empty() {
                return Err(());
            }
            last = Some(rest);
        } else if line.starts_with(['J', 'j'])
            && line
                .chars()
                .take(PREFIX.len())
                .any(|c| matches!(c, 'İ' | 'ı' | 'ſ'))
        {
            return Err(());
        }
    }
    Ok(last)
}

fn phase<'a>(v: &'a Value, default: &'a str) -> Result<&'a str, ()> {
    match v {
        Value::Null => Ok(default),
        Value::String(s) => Ok(if s.is_empty() { default } else { s }),
        _ => Err(()),
    }
}

// Ok(None) is a definitive no-op; Err asks Python to use the original record.
fn project(event: &Value) -> Result<Option<Value>, ()> {
    let payload = &event["payload"];
    if crate::integrations::codex_agent_input(payload) {
        return Ok(None);
    }
    let kind = payload["type"].as_str();
    let message = match event["type"].as_str() {
        Some("turn_context") if payload.is_object() => {
            return Ok(Some(json!({"type":"turn_context", "payload":{
                "approvals_reviewer": payload["approvals_reviewer"].as_str()
            }})));
        }
        Some("turn_context") => return Ok(None),
        Some("response_item") if !payload.is_object() => return Err(()),
        Some("response_item") => match kind {
            Some("function_call") if payload["name"] == "request_user_input" => return Err(()),
            Some("function_call_output" | "custom_tool_call_output") => {
                if !payload["call_id"].is_string() {
                    return Err(());
                }
                return Ok(Some(json!({"type":"response_item", "payload":{
                    "type": kind, "call_id": payload["call_id"]
                }})));
            }
            _ => Some(payload),
        },
        _ if kind == Some("agent_message") => {
            let mut text = String::new();
            for key in ["message", "content", "text"] {
                match &payload[key] {
                    Value::Null => continue,
                    Value::String(s) if s.is_empty() => continue,
                    Value::Array(a) if a.is_empty() => continue,
                    Value::Object(o) if o.is_empty() => continue,
                    Value::Number(_) | Value::Bool(_) => return Err(()),
                    value => collect(value, &mut text),
                }
                break;
            }
            let phase = phase(&payload["phase"], phase(&event["phase"], "commentary")?)?;
            return Ok(Some(json!({"phase":phase, "line":selected(&text)?})));
        }
        _ if kind == Some("task_complete") => {
            // Without a configured marker Python tries the alternate envelopes.
            if !event["message"].is_null() || !event["item"].is_null() {
                return Err(());
            }
            let text = payload["last_agent_message"].as_str().ok_or(())?;
            return Ok(Some(
                json!({"phase":"final_answer", "line":selected(text)?}),
            ));
        }
        _ => [&event["message"], &event["item"]]
            .into_iter()
            .find(|v| v["role"] == "assistant" || v["type"] == "message"),
    };
    let Some(message) = message else {
        return Ok(None);
    };
    if crate::integrations::codex_agent_input(message) {
        return Ok(None);
    }
    if !(message["type"].is_null()
        || matches!(message["type"].as_str(), Some("message" | "agent_message")))
        || !(message["role"].is_null() || message["role"] == "assistant")
    {
        return Ok(None);
    }
    let mut text = String::new();
    for key in ["content", "text", "message", "output_text"] {
        collect(&message[key], &mut text);
    }
    Ok(Some(
        json!({"phase":phase(&message["phase"], "final")?, "line":selected(&text)?}),
    ))
}

#[test]
fn forwarded_agent_input_is_not_an_assistant_output() {
    let mail = json!({"type":"response_item","payload":{"type":"agent_message","author":"/root/helper","recipient":"/root",
        "content":[{"type":"input_text","text":"Jarvis line: Internal only."}]}});
    assert_eq!(project(&mail), Ok(None));
    let direct = json!({"type":"event_msg","payload":{"type":"agent_message","phase":"commentary","message":"Jarvis line: Working."}});
    assert_eq!(
        project(&direct),
        Ok(Some(json!({"phase":"commentary","line":"Working."})))
    );
}

/// Returns JSON byte count, zero to ignore, or -1 to use the Python decoder.
/// # Safety
/// Input and output must be disjoint and valid for their indicated lengths.
#[no_mangle]
pub unsafe extern "C" fn jarvis_transcript_v1(
    data: *const u8,
    len: usize,
    out: *mut u8,
    capacity: usize,
) -> isize {
    if data.is_null() || len == 0 || len > MAX_RECORD || out.is_null() || capacity > MAX_RECORD {
        return 0;
    }
    let Ok(event) = serde_json::from_slice::<Value>(slice::from_raw_parts(data, len)) else {
        return -1;
    };
    let projection = match project(&event) {
        Ok(Some(v)) => v,
        Ok(None) => return 0,
        Err(()) => return -1,
    };
    let mut buf = slice::from_raw_parts_mut(out, capacity);
    if serde_json::to_writer(&mut buf, &projection).is_err() {
        return -1;
    }
    (capacity - buf.len()) as isize
}
