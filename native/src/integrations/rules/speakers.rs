//! Resolve a short local name after queue selection. The audio lock orders
//! playback, and only a successful result assigns a slot or changes the speaker.
use super::{assistant_name, field, hash, source};
use serde_json::{json, Value};

const SLOTS: usize = 128;

pub fn mode<'a>(cfg: &'a Value, assistant: &str) -> &'a str {
    match cfg[format!("integration_{assistant}_announce_speaker")].as_str() {
        Some(mode @ ("on_change" | "every_update")) => mode,
        _ => "off",
    }
}

// Never send a free-form agent name, prompt, or tool argument to the voice.
fn known_role(value: &Value) -> Option<&'static str> {
    let name = value.as_str()?.trim();
    if name.len() > 32 {
        return None;
    }
    match name.to_ascii_lowercase().as_str() {
        "reviewer" | "code-reviewer" | "review" => Some("reviewer"),
        "explorer" | "explore" => Some("explorer"),
        "worker" => Some("worker"),
        "planner" | "plan" => Some("planner"),
        "researcher" | "docs_researcher" => Some("researcher"),
        _ => None,
    }
}

pub fn role(payload: &Value) -> Option<&'static str> {
    [
        &payload["agent_role"],
        &payload["agent_type"],
        &payload["source"]["subagent"]["thread_spawn"]["agent_role"],
    ]
    .into_iter()
    .find_map(known_role)
}

fn localized_role(role: Option<&str>, lang: &str) -> &'static str {
    let names = match lang.to_ascii_lowercase().as_str() {
        "turkish" => [
            "ajan",
            "inceleyici",
            "araştırmacı",
            "uygulayıcı",
            "planlayıcı",
            "araştırmacı",
        ],
        "french" => [
            "agent",
            "relecteur",
            "explorateur",
            "exécutant",
            "planificateur",
            "chercheur",
        ],
        "italian" => [
            "agente",
            "revisore",
            "esploratore",
            "esecutore",
            "pianificatore",
            "ricercatore",
        ],
        "japanese" => [
            "エージェント",
            "レビュアー",
            "探索担当",
            "実装担当",
            "計画担当",
            "調査担当",
        ],
        "chinese" => ["助手", "审查员", "探索员", "执行员", "规划员", "研究员"],
        _ => [
            "agent",
            "reviewer",
            "explorer",
            "worker",
            "planner",
            "researcher",
        ],
    };
    names[match role {
        Some("reviewer") => 1,
        Some("explorer") => 2,
        Some("worker") => 3,
        Some("planner") => 4,
        Some("researcher") => 5,
        _ => 0,
    }]
}

fn slot(history: &Value, id: &str) -> usize {
    let Some(slots) = history["slots"].as_array() else {
        return 0;
    };
    if let Some(index) = slots.iter().take(SLOTS).position(|s| s["id"] == id) {
        return index;
    }
    if slots.len() < SLOTS {
        return slots.len();
    }
    slots
        .iter()
        .take(SLOTS)
        .enumerate()
        .min_by_key(|(_, s)| s["ms"].as_i64().unwrap_or(0))
        .map_or(0, |(i, _)| i)
}

fn project_name(job: &Value) -> Option<&str> {
    let name = field(job, "speaker_project").trim();
    (!name.is_empty()
        && name.chars().count() <= 48
        && !name.contains(['/', '\\'])
        && !name.chars().any(char::is_control))
    .then_some(name)
}

fn speaker_label(history: &Value, cfg: &Value, job: &Value, id: &str) -> String {
    let key = field(job, "session_key");
    let assistant = source(job);
    let index = slot(history, id);
    let saved = &history["slots"][index];
    let role = known_role(&job["speaker_role"]).or_else(|| {
        (saved["id"] == id)
            .then(|| known_role(&saved["role"]))
            .flatten()
    });
    let template = field(cfg, "message_template");
    let lang = crate::speech_profiles::event_language(cfg, assistant, super::event_kind(job));
    let turkish = lang.eq_ignore_ascii_case("Turkish");
    let mut labels = Vec::new();
    if !template.contains("{assistant}") {
        labels.push(match (turkish, assistant) {
            (true, "codex") => "Kodeks",
            (true, "claude") => "Klod",
            _ => assistant_name(key),
        });
    }
    if labels.is_empty() || job["subagent"] == true || key.contains("/agent:") || role.is_some() {
        labels.push(localized_role(role, lang));
    }
    // Turkish voices read a numeral immediately followed by a period as an ordinal.
    let verb = if turkish { " konuşuyor" } else { "" };
    format!("{} {}{verb}", labels.join(", "), index + 1)
}

// Offsets are UTF-8 byte boundaries. Invalid or legacy metadata falls back
// to treating the whole line as the summary.
fn limit_summary(text: &str, job: &Value, max: usize) -> Option<String> {
    let ranges = job["summary_ranges"].as_array()?;
    let mut out = String::new();
    let mut previous = 0;
    for range in ranges {
        let start = usize::try_from(range.get(0)?.as_u64()?).ok()?;
        let end = usize::try_from(range.get(1)?.as_u64()?).ok()?;
        out.push_str(text.get(previous..start)?);
        out.push_str(&crate::integrations::limit_line(text.get(start..end)?, max));
        previous = end;
    }
    out.push_str(text.get(previous..)?);
    Some(out)
}

pub fn spoken_update(state: &Value, cfg: &Value, job: &Value) -> String {
    let text = field(job, "jarvis_line").trim();
    let assistant = source(job);
    if assistant == "manual" || text.is_empty() {
        return text.to_owned();
    }
    let max = super::spoken_limit(cfg, job);
    let text =
        limit_summary(text, job, max).unwrap_or_else(|| crate::integrations::limit_line(text, max));
    let speaker = mode(cfg, assistant);
    let project = crate::speech_profiles::project_announcement(cfg, assistant);
    let history = &state["__speech_speakers__"];
    let mut prefix = String::new();
    if speaker != "off" {
        let id = hash(field(job, "session_key").as_bytes());
        if speaker == "every_update" || history["last"] != id {
            prefix = speaker_label(history, cfg, job, &id);
        }
    }
    if project != "off" && !field(cfg, "message_template").contains("{project}") {
        if let Some(name) = project_name(job) {
            if project == "every_update" || history["last_project"] != hash(name.as_bytes()) {
                if !prefix.is_empty() {
                    prefix.push_str(", ");
                }
                prefix.push_str(name);
            }
        }
    }
    if prefix.is_empty() {
        text
    } else {
        format!("{prefix}. {text}")
    }
}

pub(super) fn remember(state: &mut Value, cfg: &Value, job: &Value, now: i64) {
    let assistant = source(job);
    let project = crate::speech_profiles::project_announcement(cfg, assistant);
    if let Some(name) = project_name(job).filter(|_| project != "off") {
        state["__speech_speakers__"]["last_project"] = hash(name.as_bytes()).into();
    } else if let Some(history) = state["__speech_speakers__"].as_object_mut() {
        history.remove("last_project");
    }
    if mode(cfg, assistant) == "off" {
        if let Some(history) = state["__speech_speakers__"].as_object_mut() {
            history.remove("last");
        }
        return;
    }
    let history = &mut state["__speech_speakers__"];
    if !history["slots"].is_array() {
        history["slots"] = json!([]);
    }
    let id = hash(field(job, "session_key").as_bytes());
    let index = slot(history, &id);
    let slots = history["slots"].as_array_mut().unwrap();
    slots.truncate(SLOTS);
    if index == slots.len() {
        slots.push(Value::Null);
    }
    if slots[index]["id"] != id {
        slots[index] = json!({"id":id});
    }
    slots[index]["ms"] = now.into();
    if let Some(role) = known_role(&job["speaker_role"]) {
        slots[index]["role"] = role.into();
    }
    history["last"] = id.into();
}
