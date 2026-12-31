//! Portable preferences only. No commands, integrations, model paths, project roots or timers.
use super::{Result, Value, json, settings};
use std::{
    fs::File,
    io::{Read, Write},
    path::Path,
};

const LIMIT: u64 = 64 * 1024;
const FIELDS: &[&str] = &[
    "speech_enabled",
    "speak_mode",
    "attention_enabled",
    "final_chime_enabled",
    "volume_percent",
    "chime_volume_percent",
    "line_language",
    "quiet_hours",
    "max_queue_size",
    "max_spoken_chars",
    "maintenance",
    "desktop_theme",
    "game_mode",
    "repeat_window_seconds",
];

fn checked(value: &Value) -> Result<()> {
    let fields = value.as_object().ok_or("Expected preferences.")?;
    if fields.is_empty() || fields.keys().any(|k| !FIELDS.contains(&k.as_str())) {
        return Err("Backup contains unsupported preferences.".into());
    }
    settings::patch(value)?;
    Ok(())
}

pub(crate) fn export(path: &Path, current: &Value) -> Result<()> {
    let mut prefs = json!({});
    for &key in FIELDS {
        if let Some(v) = current.get(key) {
            prefs[key] = v.clone();
        }
    }
    checked(&prefs)?;
    let bytes =
        serde_json::to_vec_pretty(&json!({"format":"jarvis-line","version":1,"settings":prefs}))
            .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > LIMIT {
        return Err("Backup is too large.".into());
    }
    let mut out = tempfile::NamedTempFile::new_in(path.parent().ok_or("Choose a folder.")?)
        .map_err(|e| e.to_string())?;
    out.write_all(&bytes)
        .and_then(|_| out.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    out.persist_noclobber(path)
        .map_err(|e| format!("Choose a new file name. {}", e.error))?;
    Ok(())
}

pub(crate) fn import(path: &Path) -> Result<Value> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    if !file
        .metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= LIMIT)
    {
        return Err("Choose a settings file up to 64 KB.".into());
    }
    let mut bytes = Vec::new();
    file.take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > LIMIT {
        return Err("Backup is too large.".into());
    }
    let mut doc: Value = serde_json::from_slice(&bytes).map_err(|_| "Invalid settings file.")?;
    if doc["format"] != "jarvis-line"
        || doc["version"] != 1
        || doc.as_object().map(|m| m.len()) != Some(3)
    {
        return Err("Unsupported Jarvis Line backup.".into());
    }
    // Version 1 exports may still include the retired prose fallback.
    if let Some(settings) = doc["settings"].as_object_mut() {
        settings.remove("speak_without_prefix");
    }
    checked(&doc["settings"])?;
    Ok(doc["settings"].take())
}
pub(crate) fn stage(current: &Value, edit: &Value) -> Value {
    settings::merge(current, edit)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn portable_backup_roundtrip_keeps_local_secrets_and_timers_out() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("test.json");
        let v = json!({"volume_percent":61,"game_mode":"auto","maintenance":{"cleanup_enabled":true},"snooze_until_ms":10,"command_editor":"secret","project_rules":[{"path":"secret"}],"codex_piper_model":"secret","output_device":"secret","tts":"command"});
        export(&p, &v).unwrap();
        assert!(export(&p, &json!({"volume_percent":2})).is_err());
        let edit = import(&p).unwrap();
        assert_eq!(
            edit,
            json!({"volume_percent":61,"game_mode":"auto","maintenance":{"cleanup_enabled":true}})
        );
        let staged = stage(
            &json!({"maintenance":{"update_check_enabled":false},"command_editor":"local"}),
            &edit,
        );
        assert_eq!(staged["command_editor"], "local");
        assert_eq!(staged["maintenance"]["update_check_enabled"], false);
    }
    #[test]
    fn old_backups_cannot_enable_unmarked_speech() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("old.json");
        std::fs::write(&p, json!({"format":"jarvis-line","version":1,"settings":{"speak_without_prefix":true, "volume_percent":65}}).to_string()).unwrap();
        assert_eq!(import(&p).unwrap(), json!({"volume_percent":65}));
    }
    #[test]
    fn foreign_backups_commands_and_invalid_or_oversized_edits_are_rejected() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("test.json");
        for settings in [
            json!({"tts":"command"}),
            json!({"command_editor":"[]"}),
            json!({"volume_percent":104}),
            json!({"maintenance":{"command":"no"}}),
            json!({"project_rules":[]}),
            json!({}),
        ] {
            std::fs::write(
                &p,
                json!({"format":"jarvis-line","version":1,"settings":settings}).to_string(),
            )
            .unwrap();
            assert!(import(&p).is_err());
        }
        std::fs::write(&p, vec![b' '; LIMIT as usize + 1]).unwrap();
        assert!(import(&p).is_err());
    }
}
