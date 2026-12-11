//! Claude Code adapter. Transcript records are an observed, fail-soft format;
//! the hooks use the documented stdin fields and never print or block.
use super::events::{admit, safe_id, select, token, Action};
use super::{attention, launch_for, Store};
use serde_json::{json, Value};
use std::io::{self, Read};
use std::path::Path;

const MAX_HOOK_INPUT: u64 = 1024 * 1024;

/// Records that end the cold-start search for a recent line. Metadata records
/// (titles, latches, snapshots) are often undated and are skipped instead.
pub(super) fn conversational(v: &Value) -> bool {
    matches!(v["type"].as_str(), Some("assistant" | "user"))
}

// Models sometimes wrap the marker line in Markdown emphasis, code or a quote.
fn speak(phase: &str, body: &str, cfg: &Value) -> Option<Action> {
    let decoration = |c: char| c.is_whitespace() || "*_`>".contains(c);
    let plain: Vec<&str> = body
        .lines()
        .map(|l| l.trim_start_matches(decoration))
        .collect();
    let line = select(&plain.join("\n"), cfg)?;
    let line = line.trim_matches(|c: char| c.is_whitespace() || "*_`".contains(c));
    (!line.is_empty()).then(|| Action::Speak {
        phase: phase.into(),
        line: line.into(),
        kind: None,
        token: None,
    })
}

pub(super) fn action(v: &Value, cfg: &Value) -> Option<Action> {
    if v["isSidechain"] == true {
        return None;
    }
    let m = &v["message"];
    let blocks = m["content"].as_array()?;
    match v["type"].as_str()? {
        // An answered question cancels its queued alert.
        "user" => blocks
            .iter()
            .find(|b| b["type"] == "tool_result")
            .and_then(|b| token(&b["tool_use_id"]))
            .map(Action::Cancel),
        "assistant" => {
            // Synthetic records carry API errors and local notices, not the agent's reply.
            if m["role"] != "assistant"
                || m["model"] == "<synthetic>"
                || v["isApiErrorMessage"] == true
            {
                return None;
            }
            if let Some(b) = blocks
                .iter()
                .find(|b| b["type"] == "tool_use" && b["name"] == "AskUserQuestion")
            {
                let q = b["input"]["questions"].get(0)?;
                let blank = |k: &str| q[k].as_str().unwrap_or("").trim().is_empty();
                if blank("question") && blank("header") {
                    return None;
                }
                return Some(Action::Speak {
                    phase: "attention".into(),
                    line: attention::input(cfg, q),
                    kind: Some("input_required"),
                    token: token(&b["id"]),
                });
            }
            let body: Vec<&str> = blocks
                .iter()
                .filter(|b| b["type"] == "text")
                .filter_map(|b| b["text"].as_str())
                .collect();
            // Every line of one reply shares its stop reason; only end_turn closes the turn.
            let phase = match m["stop_reason"].as_str() {
                Some("end_turn" | "stop_sequence") => "final",
                _ => "commentary",
            };
            speak(phase, &body.join("\n"), cfg)
        }
        _ => None,
    }
}

/// One Claude Code hook event on stdin. Malformed input is ignored.
pub(super) fn hook(store: &Store, bin: &Path, event: &str) -> io::Result<()> {
    let mut bytes = Vec::new();
    io::stdin()
        .lock()
        .take(MAX_HOOK_INPUT + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_HOOK_INPUT {
        return Ok(());
    }
    let Ok(p) = serde_json::from_slice::<Value>(&bytes) else {
        return Ok(());
    };
    let id = p["session_id"].as_str().unwrap_or("").to_ascii_lowercase();
    if p["hook_event_name"] != event || !safe_id(&id) {
        return Ok(());
    }
    let key = format!("claude:{id}");
    let publish = |a: Action, cfg: &Value| -> io::Result<()> {
        let _lock = store.lock()?;
        let mut s = store.state()?;
        admit(store, bin, &mut s, &key, a, cfg).map(|_| ())
    };
    match event {
        // The transcript does not exist yet, so the session ID is the only handle.
        "SessionStart" => launch_for(store, bin, false, Some(&id)),
        "Stop" => {
            // Delegated agents stay silent; the parent session announces the result.
            if !p["agent_id"].is_null() {
                return Ok(());
            }
            let cfg = store.config()?;
            if let Some(a) = p["last_assistant_message"]
                .as_str()
                .and_then(|body| speak("final", body, &cfg))
            {
                publish(a, &cfg)?;
            }
            launch_for(store, bin, false, Some(&id))
        }
        "PermissionRequest" => {
            let cfg = store.config()?;
            if cfg["attention_enabled"] != true || cfg["speech_enabled"] == false {
                return Ok(());
            }
            let (line, kind) = match p["tool_name"].as_str().unwrap_or("") {
                // The transcript adapter owns questions so that an answer can cancel them.
                "AskUserQuestion" => return Ok(()),
                "ExitPlanMode" => (attention::input(&cfg, &json!({})), "input_required"),
                _ => (attention::permission(&cfg, &p), "permission_request"),
            };
            publish(
                Action::Speak {
                    phase: "attention".into(),
                    line,
                    kind: Some(kind),
                    token: None,
                },
                &cfg,
            )
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spoken(v: Value, cfg: &Value) -> Option<(String, String, Option<&'static str>)> {
        match action(&v, cfg)? {
            Action::Speak {
                phase, line, kind, ..
            } => Some((phase, line, kind)),
            _ => None,
        }
    }
    fn reply(stop: &str, text: &str) -> Value {
        json!({"type":"assistant","isSidechain":false,"message":{"role":"assistant","model":"claude-x",
            "content":[{"type":"text","text":text}],"stop_reason":stop}})
    }

    #[test]
    fn stop_reason_separates_final_from_progress() {
        let cfg = json!({});
        assert_eq!(
            spoken(reply("end_turn", "Done.\n\nJarvis line: Tests pass."), &cfg),
            Some(("final".into(), "Tests pass.".into(), None))
        );
        assert_eq!(
            spoken(reply("tool_use", "Jarvis line: Running tests."), &cfg)
                .unwrap()
                .0,
            "commentary"
        );
        assert!(spoken(reply("end_turn", "No marker here."), &cfg).is_none());
    }

    #[test]
    fn markdown_decoration_around_the_marker_is_ignored() {
        let cfg = json!({});
        for text in [
            "`Jarvis line: Ready.`",
            "**Jarvis line:** Ready.",
            "> _Jarvis line: Ready._",
        ] {
            assert_eq!(spoken(reply("end_turn", text), &cfg).unwrap().1, "Ready.");
        }
    }

    #[test]
    fn synthetic_error_and_delegated_records_are_silent() {
        let cfg = json!({"speak_without_prefix":true});
        let mut synthetic = reply("stop_sequence", "API Error: overloaded.");
        synthetic["message"]["model"] = "<synthetic>".into();
        let mut error = reply("stop_sequence", "Failed to authenticate.");
        error["isApiErrorMessage"] = true.into();
        let mut delegated = reply("end_turn", "Jarvis line: Subtask done.");
        delegated["isSidechain"] = true.into();
        for v in [synthetic, error, delegated] {
            assert!(action(&v, &cfg).is_none());
        }
    }

    #[test]
    fn question_alert_is_cancelled_by_its_tool_result() {
        let cfg = json!({});
        let ask = json!({"type":"assistant","message":{"role":"assistant","stop_reason":"tool_use","content":[
            {"type":"tool_use","id":"toolu_1","name":"AskUserQuestion","input":{"questions":[
                {"header":"Deploy","question":"Which environment?","options":[{"label":"secret"}]}]}}]}});
        let Some(Action::Speak {
            line,
            kind,
            token: asked,
            ..
        }) = action(&ask, &cfg)
        else {
            panic!("expected an input alert")
        };
        assert_eq!(kind, Some("input_required"));
        assert!(line.contains("Which environment?") && !line.contains("secret"));
        let answer = json!({"type":"user","message":{"role":"user","content":[
            {"type":"tool_result","tool_use_id":"toolu_1","content":"staging"}]}});
        let Some(Action::Cancel(answered)) = action(&answer, &cfg) else {
            panic!("expected a cancellation")
        };
        assert_eq!(Some(answered), asked);
        let prompt = json!({"type":"user","message":{"role":"user","content":"hello"}});
        assert!(action(&prompt, &cfg).is_none());
    }
}
