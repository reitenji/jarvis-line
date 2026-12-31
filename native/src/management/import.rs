//! Review an unowned Mac configuration without opening legacy paths or changing the live profile.
use super::*;
use crate::{
    desktop_settings, management::setup::valid_quiet_hours, speech_profiles, voice_setup::disk,
};
use rustix::fs::{statat, AtFlags};

#[cfg(test)]
#[path = "../../tests/management/import_atomic.rs"]
mod tests;

const TARGET: &str = "Jarvis Line Import";
const LIMIT: u64 = 64 * 1024;
const INVALID: &str = "Invalid or unsupported preferences. No settings were imported.";
const CHANGED: &str = "Settings changed. Review a new preview.";
const EXISTS: &str = "The import destination already exists. Leave it intact and review it.";

fn checked_object(raw: &[u8]) -> R<Value> {
    let v = jarvis_line_native::paths::settings_object(raw).map_err(|_| INVALID)?;
    if ["format", "version", "schema_version"]
        .iter()
        .any(|k| v.get(k).is_some())
    {
        return Err(INVALID.into());
    }
    Ok(v)
}

fn system_voice(v: &Value) -> bool {
    v.is_null()
        || v.as_str().is_some_and(|s| {
            !s.trim().is_empty()
                && s.len() <= 256
                && s.chars()
                    .all(|c| c.is_alphanumeric() || " .,_-()'’".contains(c))
        })
}

fn quiet_days(v: &Value) -> bool {
    const DAYS: [&str; 7] = [
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
        "sunday",
    ];
    v.as_array().is_some_and(|days| {
        days.len() <= 7
            && days.iter().all(|d| {
                matches!(d.as_u64(), Some(0..=6))
                    || d.as_str()
                        .is_some_and(|s| DAYS.iter().any(|day| s.eq_ignore_ascii_case(day)))
            })
    })
}

fn project(raw: &[u8]) -> R<(Value, Value)> {
    let config = checked_object(raw)?;
    let fields = config.as_object().unwrap();
    let mut settings = json!({
        "tts":"system", "fallback_tts":null, "speech_enabled":false,
        "cleanup_enabled":false,"update_check_enabled":false,
        "integration_codex_enabled":false,"integration_claude_enabled":false,
        "integration_antigravity_enabled":false
    });
    let mut categories =
        json!({"speech":0,"audio":0,"schedule":0,"desktop":0,"assistants":0,"profiles":0});
    let mut excluded = std::collections::BTreeMap::<_, usize>::new();
    let mut profiles =
        json!({"total":0,"system_voices":0,"instructions_omitted":0,"model_voices_omitted":0});
    let mut count = 0;
    for (key, v) in fields {
        let valid = || desktop_settings::valid(key, v);
        let (group, ok) = match key.as_str() {
            "volume" | "final_chime_volume" => (
                "audio",
                v.as_f64().is_some_and(|n| (0.0..=1.0).contains(&n)),
            ),
            "system_voice" => ("audio", system_voice(v)),
            "system_rate" => ("audio", v.is_null() || matches!(v.as_u64(), Some(1..=1000))),
            "warm_tts" | "final_chime_enabled" => ("audio", v.is_boolean()),
            "line_language" => (
                "speech",
                v.as_str().is_some_and(speech_profiles::valid_language),
            ),
            "speak_mode" => (
                "speech",
                matches!(
                    v.as_str(),
                    Some("off" | "final_only" | "commentary_and_final")
                ),
            ),
            "attention_enabled" => ("speech", v.is_boolean()),
            "max_queue_size" => ("speech", matches!(v.as_u64(), Some(1..=4096))),
            "max_spoken_chars" => ("speech", matches!(v.as_u64(), Some(0..=16384))),
            "dedupe_window_seconds" => (
                "speech",
                v.is_null() || v.as_f64().is_some_and(|s| (0.0..=3600.0).contains(&s)),
            ),
            "repeat_window_seconds" => ("speech", valid()),
            "quiet_hours" => (
                "schedule",
                v.is_null() || v.as_str().is_some_and(valid_quiet_hours),
            ),
            "quiet_days" => ("schedule", quiet_days(v)),
            "desktop_theme" | "game_mode" => ("desktop", valid()),
            "speech_profiles" => ("profiles", valid()),
            k if k
                .strip_prefix("integration_")
                .and_then(|s| s.split_once('_'))
                .is_some_and(|(_, f)| {
                    matches!(
                        f,
                        "subagents"
                            | "subagent_events"
                            | "notifications"
                            | "attention_enabled"
                            | "request_kind"
                            | "speak_mode"
                            | "volume_percent"
                            | "announce_speaker"
                    )
                }) =>
            {
                ("assistants", valid())
            }
            k => {
                let reason = match k {
                    "command" | "command_mode" | "command_retries" | "command_editor" => "commands",
                    "tts"
                    | "fallback_tts"
                    | "speech_enabled"
                    | "cleanup_enabled"
                    | "update_check_enabled"
                    | "integration_codex_enabled"
                    | "integration_claude_enabled"
                    | "integration_antigravity_enabled" => "safety_overrides",
                    "model_path" | "voices_path" | "piper_model_path" | "piper_managed"
                    | "piper_length_scale" | "voice" | "lang" | "speed" | "codex_piper_model"
                    | "claude_piper_model" | "output_device" | "temp_dir" => "models_and_paths",
                    "assistant_name"
                    | "message_template"
                    | "line_prefixes"
                    | "speak_without_prefix"
                    | "warm_tts_text"
                    | "project_rules"
                    | "integration_codex_instruction_mode"
                    | "integration_claude_instruction_mode" => "instructions_and_rules",
                    _ => "runtime_and_other",
                };
                *excluded.entry(reason).or_default() += 1;
                continue;
            }
        };
        if !ok {
            return Err(INVALID.into());
        }
        categories[group] = json!(categories[group].as_u64().unwrap() + 1);
        settings[key] = v.clone();
        count += 1;
    }
    if count == 0 {
        return Err(INVALID.into());
    }
    if let Some(rows) = settings
        .get_mut("speech_profiles")
        .and_then(Value::as_array_mut)
    {
        let (mut system, mut omitted, mut instructions) = (0, 0, 0);
        for row in &mut *rows {
            let p = row.as_object_mut().unwrap();
            instructions += usize::from(p.remove("instructions").is_some());
            if let Some(voice) = p.get("voice").filter(|v| !v.is_null()) {
                if voice["tts"] == "system" {
                    if !system_voice(&voice["system_voice"]) {
                        return Err(INVALID.into());
                    }
                    system += 1;
                } else {
                    omitted += 1;
                    p.remove("voice");
                }
            }
        }
        // A local model omitted above cannot leave a dangling event override.
        rows.retain(|row| row.get("event").is_none() || row["voice"].is_object());
        profiles = json!({"total":rows.len(),"system_voices":system,
            "model_voices_omitted":omitted,"instructions_omitted":instructions});
    }
    let report = json!({"format":1, "source":format!("~/Library/Application Support/{SUPPORT_NAME}/config.json"),
        "target":format!("~/Library/Application Support/{TARGET}/config.json"),
        "input_fields":fields.len(),"imported_fields":count,"excluded_fields":fields.len()-count,
        "categories":categories,"excluded_categories":excluded,"profiles":profiles,"active":false,"staged":false,
        "excluded":["commands","model files and paths","custom instructions and templates","project and device data","hooks and approvals","other files and unknown fields"],
        "safety":"Speech, assistant connections, cleanup and updates stay off. Select local models again before use."});
    Ok((settings, report))
}

fn accessible(h: &Path) -> R<()> {
    if h.canonicalize().map_err(|_| CHANGED)? != h {
        return Err("Use an unredirected home directory.".into());
    }
    Dir::home(h)?.check_path()
}

fn source(h: &Path, parent: &Dir, d: &Dir) -> R<(Vec<u8>, String)> {
    accessible(h)?;
    parent.check_path()?;
    d.check_path()?;
    let reopened = support_parent(h, false)?.ok_or(CHANGED)?;
    disk::same(&reopened.0, SUPPORT_NAME.as_ref(), &d.0).map_err(|_| CHANGED)?;
    let m = d.0.metadata().map_err(|_| CHANGED)?;
    let base = parent.0.metadata().map_err(|_| CHANGED)?;
    let (raw, f) = d.read_limited("config.json", LIMIT)?.ok_or(INVALID)?;
    if m.mode() & 0o7777 != 0o700
        || f.mode() & 0o7777 != 0o600
        || f.dev() != m.dev()
        || m.dev() != base.dev()
    {
        return Err(
            "Use only a private settings directory and a private, regular file on the same volume."
                .into(),
        );
    }
    let proof = digest(
        format!(
            "import-v1:{}:{}:{}:{}:{}:{}:{}",
            base.ino(),
            m.ino(),
            identity(&f, &digest(&raw)?),
            f.ctime(),
            f.ctime_nsec(),
            f.uid(),
            TARGET
        )
        .as_bytes(),
    )?;
    Ok((raw, proof))
}

fn vacant(parent: &Dir) -> R<()> {
    match statat(&parent.0, TARGET, AtFlags::SYMLINK_NOFOLLOW) {
        Err(rustix::io::Errno::NOENT) => Ok(()),
        _ => Err(EXISTS.into()),
    }
}

fn stage(parent: &Dir, data: &[u8], recheck: impl FnOnce() -> R<()>) -> R<()> {
    let tmp = Dir::temp();
    let (d, true) = parent.dir(&tmp, true)?.ok_or(CHANGED)? else {
        return Err(CHANGED.into());
    };
    let prepare = || -> R<()> {
        let meta = d.0.metadata().map_err(|_| CHANGED)?;
        if meta.mode() & 0o7777 != 0o700
            || meta.dev() != parent.0.metadata().map_err(|_| CHANGED)?.dev()
            || !disk::names(&d.0).map_err(|_| CHANGED)?.is_empty()
        {
            return Err(CHANGED.into());
        }
        let mut changes = Changes::default();
        let mut receipt =
            json!({"created":true,"files":{},"directory":identity(&meta,"directory")});
        receipt["files"]["config.json"] = changes.write(&d, "config.json", None, data)?.into();
        changes.write(&d, MARKER, None, &bytes(&receipt))?;
        changes.commit_with(|| {
            d.0.sync_all().map_err(|e| e.to_string())?;
            recheck()?;
            if d.0.metadata().map_err(|_| CHANGED)?.mode() & 0o7777 != 0o700
                || disk::names(&d.0).map_err(|_| CHANGED)?.len() != 2
                || marker(&d, false)? != receipt
            {
                return Err(CHANGED.into());
            }
            for n in ["config.json", MARKER] {
                if d.read_limited(n, LIMIT)?.ok_or(CHANGED)?.1.mode() & 0o7777 != 0o600 {
                    return Err(CHANGED.into());
                }
            }
            vacant(parent)
        })
    };
    if let Err(error) = prepare() {
        if disk::same(&parent.0, tmp.as_ref(), &d.0).is_ok() {
            // rmdir never removes a foreign edit or a partially recovered file.
            let _ = parent.unlink(&tmp, true);
        }
        return Err(error);
    }
    // Only a complete pair becomes visible. Interrupted hidden directories are
    // never adopted, reused or removed by a subsequent import.
    disk::same(&parent.0, tmp.as_ref(), &d.0).map_err(|_| CHANGED)?;
    disk::publish(&parent.0, &tmp, TARGET, false).map_err(|e| e.to_string())?;
    parent
        .0
        .sync_all()
        .map_err(|_| "Import published. Check the inactive copy before retrying.")?;
    disk::same(&parent.0, TARGET.as_ref(), &d.0).map_err(|_| CHANGED)?;
    Ok(())
}

pub(in crate::management) fn run(h: &Path, reviewed: Option<&str>) -> R<Value> {
    accessible(h)?;
    let parent = support_parent(h, false)?.ok_or(INVALID)?;
    let (d, _) = parent.dir(SUPPORT_NAME, false)?.ok_or(INVALID)?;
    if reviewed.is_some() {
        Dir::lock(&d.0)?;
    }
    vacant(&parent)?;
    let (raw, snapshot) = source(h, &parent, &d)?;
    let (settings, mut report) = project(&raw)?;
    let data = bytes(&settings);
    if data.len() as u64 > LIMIT {
        return Err(INVALID.into());
    }
    let proof = digest(&[snapshot.as_bytes(), &data, &bytes(&report)].concat())?;
    let Some(reviewed) = reviewed else {
        report["proof"] = proof.into();
        return Ok(report);
    };
    if proof != reviewed {
        return Err(CHANGED.into());
    }
    stage(&parent, &data, || {
        if source(h, &parent, &d)?.1 != snapshot {
            return Err(CHANGED.into());
        }
        Ok(())
    })?;
    report["staged"] = true.into();
    Ok(report)
}
