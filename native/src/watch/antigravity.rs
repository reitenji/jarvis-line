//! Antigravity hook entry point. Its Stop and PostInvocation events carry no reply
//! text, so the handler reads the tail of the transcript that the event names.
use super::{claude_events::speak, events, read_file, recent, Store};
use jarvis_line_native::integrations;
use serde_json::Value;
use std::{
    io::{self, Read},
    path::{Path, PathBuf},
};

const LIMIT: u64 = 1024 * 1024;
const TAIL: usize = 1024 * 1024;
const LOGS: [&str; 2] = ["transcript.jsonl", "transcript_full.jsonl"];

/// Antigravity parses hook output strictly, so every exit path prints an empty result.
pub(super) fn respond() {
    println!("{{}}");
}

pub(super) fn discard_input() {
    use io::IsTerminal;
    let input = io::stdin();
    if !input.is_terminal() {
        let _ = io::copy(&mut input.lock().take(LIMIT + 1), &mut io::sink());
    }
}

/// Accept only a conversation log below the user's own Antigravity data, and
/// prefer the compact log: the full one can hold very large tool output.
fn transcript(home: &Path, p: &Value, id: &str) -> Option<PathBuf> {
    let named = Path::new(p["transcriptPath"].as_str()?);
    if !named.is_absolute() || !LOGS.contains(&named.file_name()?.to_str()?) {
        return None;
    }
    let base = home.join(".gemini").canonicalize().ok()?;
    LOGS.iter()
        .filter_map(|name| named.with_file_name(name).canonicalize().ok())
        .find(|real| {
            real.starts_with(&base)
                && real
                    .iter()
                    .any(|part| part.to_str().is_some_and(|s| s.eq_ignore_ascii_case(id)))
        })
}

/// The newest model reply of the current turn. A final reply has no tool calls;
/// a progress reply has some. Never look past the user's latest message.
pub(super) fn reply(tail: &[u8], complete: bool) -> Option<(bool, String)> {
    let mut lines = tail.split(|b| *b == b'\n');
    if !complete {
        lines.next();
    }
    for line in lines.rev() {
        let Ok(v) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        match v["type"].as_str() {
            Some("USER_INPUT") => return None,
            Some("PLANNER_RESPONSE") => {
                if v["status"] != "DONE" || v["source"] != "MODEL" {
                    return None;
                }
                let calls = v["tool_calls"].as_array().is_some_and(|c| !c.is_empty());
                return Some((!calls, v["content"].as_str()?.to_owned()));
            }
            _ => (),
        }
    }
    None
}

pub(super) fn hook(store: &Store, bin: &Path, event: &str) -> io::Result<()> {
    let mut bytes = Vec::new();
    io::stdin().lock().take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Ok(());
    }
    let Ok(p) = serde_json::from_slice::<Value>(&bytes) else {
        return Ok(());
    };
    let Some((key, child)) = integrations::antigravity_hook_key(&p) else {
        return Ok(());
    };
    if p["hookEventName"] != event {
        return Ok(());
    }
    let cfg = store.config()?;
    if !integrations::enabled(&cfg, "antigravity")
        || (child && !integrations::subagents(&cfg, "antigravity"))
    {
        return Ok(());
    }
    let phase = match event {
        // Errors, cancellations and limits are not a completed reply.
        "Stop" if p["terminationReason"] == "NO_TOOL_CALL" => "final",
        // A project may enable progress when the assistant inherits a final-only default.
        // Leave the final decision to the common admission rules in events::finish.
        "PostInvocation" => {
            let mode = integrations::speech_mode_for(&cfg, "antigravity", child);
            if mode == "off"
                || (mode == "final_only"
                    && !cfg["project_rules"]
                        .as_array()
                        .is_some_and(|r| !r.is_empty()))
            {
                return Ok(());
            }
            "commentary"
        }
        _ => return Ok(()),
    };
    let id = key.rsplit(':').next().unwrap_or("");
    let Some(path) = transcript(&store.home, &p, id) else {
        return Ok(());
    };
    let (start, tail) = recent(&read_file(&path)?, TAIL)?;
    let Some((is_final, body)) = reply(&tail, start == 0) else {
        return Ok(());
    };
    if is_final != (phase == "final") {
        return Ok(());
    }
    if let Some(a) = speak(phase, &body, &cfg) {
        let _lock = store.lock()?;
        let mut s = store.state()?;
        events::finish(
            store,
            bin,
            &mut s,
            &key,
            a,
            &cfg,
            events::Origin::hook_from(&cfg, &p, child),
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn log(records: &[Value]) -> Vec<u8> {
        records
            .iter()
            .map(|r| format!("{r}\n"))
            .collect::<String>()
            .into_bytes()
    }
    fn planner(content: &str, calls: Value) -> Value {
        json!({"type":"PLANNER_RESPONSE","status":"DONE","source":"MODEL","content":content,"tool_calls":calls})
    }

    #[test]
    fn newest_reply_of_the_turn_is_final_or_progress() {
        let user =
            json!({"type":"USER_INPUT","status":"DONE","content":"Jarvis line: not the agent"});
        let tool = json!({"type":"GENERIC","status":"DONE","content":"output"});
        let done = log(&[user.clone(), planner("Jarvis line: Done.", json!([]))]);
        assert_eq!(
            reply(&done, true),
            Some((true, "Jarvis line: Done.".into()))
        );
        let working = log(&[
            user.clone(),
            planner(
                "Jarvis line: Running tests.",
                json!([{"name":"run_command","args":{}}]),
            ),
            tool,
        ]);
        assert_eq!(
            reply(&working, true),
            Some((false, "Jarvis line: Running tests.".into()))
        );
        // An earlier turn's reply is never repeated for a new prompt.
        assert_eq!(
            reply(&log(&[planner("Jarvis line: Old.", json!([])), user]), true),
            None
        );
        let mut running = planner("Jarvis line: Partial.", json!([]));
        running["status"] = "RUNNING".into();
        assert_eq!(reply(&log(&[running]), true), None);
        // A tail that starts mid-file may begin with a cut record.
        assert_eq!(reply(b"{\"type\":\"PLANNER_RESPONSE\"", false), None);
        let tail = format!("cut record\n{}", planner("Done.", json!([])));
        assert_eq!(reply(tail.as_bytes(), false), Some((true, "Done.".into())));
    }

    #[test]
    fn transcript_must_be_a_conversation_log_inside_the_gemini_home() {
        let home = tempfile::tempdir().unwrap();
        let id = "0a1b2c3d-1111-4222-8333-444455556666";
        let logs = home
            .path()
            .join(".gemini/antigravity-cli/brain")
            .join(id)
            .join("logs");
        std::fs::create_dir_all(&logs).unwrap();
        std::fs::write(logs.join("transcript_full.jsonl"), b"").unwrap();
        let named = |path: &Path| json!({"transcriptPath":path});
        let full = logs.join("transcript_full.jsonl");
        assert_eq!(
            transcript(home.path(), &named(&full), id),
            Some(full.canonicalize().unwrap())
        );
        std::fs::write(logs.join("transcript.jsonl"), b"").unwrap();
        assert!(transcript(home.path(), &named(&full), id)
            .unwrap()
            .ends_with("transcript.jsonl"));
        assert_eq!(transcript(home.path(), &named(&full), "another-id"), None);
        let outside = home.path().join("transcript.jsonl");
        std::fs::write(&outside, b"").unwrap();
        assert_eq!(transcript(home.path(), &named(&outside), id), None);
        assert_eq!(
            transcript(home.path(), &named(&logs.join("notes.jsonl")), id),
            None
        );
    }
}
