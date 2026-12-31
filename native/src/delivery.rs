//! Only fixed labels and booleans may cross the diagnostics boundary.
use serde_json::Value;

pub fn copy_decision(event: &Value, output: &mut Value) {
    for (key, labels) in [
        ("source", "codex claude antigravity manual"),
        (
            "setting",
            "off final_only commentary_only commentary_and_final requests_only",
        ),
        ("rule", "global assistant project"),
    ] {
        if let Some(s) = event[key]
            .as_str()
            .filter(|s| labels.split_ascii_whitespace().any(|v| v == *s))
        {
            output[key] = s.into();
        }
    }
    // Share the playback guard's closed set so a new skip reason cannot
    // accidentally disappear from the user's history.
    if let Some(reason) = event["reason"].as_str().filter(|s| {
        jarvis_line_native::integrations::rules::is_skip(s)
            || matches!(
                *s,
                "allowed"
                    | "expired"
                    | "cancelled"
                    | "debounced"
                    | "queue_full"
                    | "runtime_stopped"
                    | "empty_line"
                    | "auto_review"
                    | "guardian_subagent"
            )
    }) {
        output["reason"] = reason.into();
    }
    for key in ["project", "assistant_voice", "subagent"] {
        if let Some(value) = event[key].as_bool() {
            output[key] = value.into();
        }
    }
}
#[test]
fn delivery_metadata_never_forwards_raw_paths_text_or_free_form_reasons() {
    use serde_json::json;
    let mut out = json!({});
    copy_decision(
        &json!({"text":"secret","reason":"raw details","source":"claude","project":"/private","rule":"project","setting":"final_only","assistant_voice":true}),
        &mut out,
    );
    assert_eq!(
        out,
        json!({"source":"claude","rule":"project","setting":"final_only","assistant_voice":true})
    );
    let mut known = json!({});
    copy_decision(
        &json!({"source":"antigravity","setting":"requests_only","text":"private"}),
        &mut known,
    );
    assert_eq!(
        known,
        json!({"source":"antigravity","setting":"requests_only"})
    );
}
