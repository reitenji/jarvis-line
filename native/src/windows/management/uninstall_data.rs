use super::{
    io::{self, R},
    models, runtime,
    store::Paths,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

const RECEIPT: &str = ".jarvis-line-owned-settings.json";
const PRIMARY: &str = "jarvis_line_config.json";
const BACKUP: &str = "jarvis_line_config.json.setup.bak";
const LIMIT: u64 = 32 * 1024 * 1024;

fn document(f: &mut File) -> R<(Value, Vec<u8>)> {
    if f.metadata().map_err(|e| e.to_string())?.len() > LIMIT {
        return Err("Unexpected settings size".into());
    }
    let mut buffer = Vec::new();
    f.take(LIMIT + 1)
        .read_to_end(&mut buffer)
        .map_err(|e| e.to_string())?;
    if buffer.len() as u64 > LIMIT {
        return Err("Unexpected settings size".into());
    }
    Ok((
        json!({"id":io::file_id(f)?,"sha256":hex::encode(Sha256::digest(&buffer))}),
        buffer,
    ))
}
fn fingerprint(f: &mut File) -> R<Value> {
    document(f).map(|(identity, _)| identity)
}
fn receipt(p: &Paths) -> R<(Option<Vec<u8>>, Value)> {
    let data = io::read(&p.hooks().join(RECEIPT))?;
    let folder = io::dir_id(&p.hooks())?;
    let fresh = json!({"version":1,"directory":folder,"files":{}});
    let mark = match data.as_deref() {
        Some(b) => io::obj(b)?,
        None => fresh,
    };
    if mark["version"] != 1
        || mark["directory"] != folder
        || !mark["files"]
            .as_object()
            .is_some_and(|m| m.keys().all(|k| matches!(k.as_str(), PRIMARY | BACKUP)))
    {
        return Err("Unrecognized settings ownership receipt.".into());
    }
    Ok((data, mark))
}
pub struct Owner {
    original: Option<Vec<u8>>,
    mark: Value,
}
pub fn settings_owner(p: &Paths, previous: Option<&Path>) -> R<Option<Owner>> {
    let (original, mark) = receipt(p)?;
    if let Some(path) = previous {
        if path != p.primary() {
            return Ok(None);
        }
        let Some(mut f) = io::source(path)? else {
            return Ok(None);
        };
        if fingerprint(&mut f)? != mark["files"][PRIMARY] {
            return Ok(None);
        }
    }
    Ok(Some(Owner { original, mark }))
}
pub fn record_settings(
    p: &Paths,
    mut owner: Owner,
    primary: &[u8],
    backup: Option<&[u8]>,
) -> R<()> {
    for (name, expected) in [(PRIMARY, Some(primary)), (BACKUP, backup)] {
        let Some(bytes) = expected else {
            continue;
        };
        let mut file = io::source(&p.hooks().join(name))?.ok_or("Settings disappeared")?;
        let stamp = fingerprint(&mut file)?;
        if stamp["sha256"] != hex::encode(Sha256::digest(bytes)) {
            return Err("Settings changed while recording ownership".into());
        }
        owner.mark["files"][name] = stamp;
    }
    io::publish(
        &p.hooks().join(RECEIPT),
        owner.original.as_deref(),
        &io::bytes(&owner.mark),
    )
}
fn custom(p: &Paths, bytes: &[u8]) -> bool {
    let Ok(cfg) = io::obj(bytes) else {
        return true;
    };
    if cfg["command"].as_array().is_some_and(|v| !v.is_empty()) {
        return true;
    }
    for key in ["model_path", "voices_path", "piper_model_path"] {
        if let Some(path) = cfg[key].as_str().filter(|s| !s.is_empty()) {
            if !Path::new(path).starts_with(p.voices()) {
                return true;
            }
        }
    }
    let data = p.data();
    cfg.as_object().unwrap().keys().any(|key| {
        data["contract"]["fields"].get(key).is_none()
            && data["patch_defaults"].get(key).is_none()
            && !data["presets"]
                .as_object()
                .unwrap()
                .values()
                .any(|preset| preset.get(key).is_some())
    })
}
pub fn review(p: &Paths) -> R<Value> {
    let mut items = vec![];
    let hooks = p.hooks();
    let busy = runtime::data_in_use(&hooks).map_err(|e| e.to_string())?;
    let cfg = p.effective()?;
    for id in ["piper", "kokoro"] {
        let row = models::row(p, id, &cfg)?;
        if row["installable"] == true {
            continue;
        }
        let eligible = !busy && row["removable"] == true;
        let identity = if row["installed"] == true {
            Some(io::dir_id(Path::new(row["path"].as_str().unwrap()))?)
        } else {
            None
        };
        items.push(json!({"kind":"voice","id":id,"path":row["path"],"identity":identity,"eligible":eligible,
            "detail":if busy {"Stop listening and wait for playback to finish."}else{row["detail"].as_str().unwrap_or("")}}));
    }
    let marker = receipt(p).ok().map(|(_, v)| v).unwrap_or(Value::Null);
    for (name, kind) in [
        (PRIMARY, "settings"),
        (BACKUP, "backup"),
        ("kokoro_tts_config.json", "legacy"),
        ("kokoro_tts_config.json.migrated.bak", "legacy"),
    ] {
        let path = hooks.join(name);
        let file = match io::source(&path) {
            Ok(None) => continue,
            Ok(Some(f)) => Some(f),
            Err(_) => None,
        };
        let verified = file.and_then(|mut f| document(&mut f).ok());
        let identity = verified.as_ref().map(|(id, _)| id);
        let eligible = !busy
            && verified
                .as_ref()
                .is_some_and(|(id, bytes)| id == &marker["files"][name] && !custom(p, bytes));
        let detail = if busy {
            "Stop listening and wait for playback to finish."
        } else if eligible {
            "App-created settings verified."
        } else {
            "Legacy, custom, modified or unverified settings are kept."
        };
        items.push(json!({"kind":kind,"path":path,"identity":identity,"eligible":eligible,"detail":detail}));
    }
    Ok(json!({"version":1,"ok":true,"items":items,"removed":[]}))
}
pub fn remove(p: &Paths, approved: &Value) -> R<Value> {
    if approved["version"] != 1
        || !approved["items"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|r| r["eligible"] == true))
    {
        return Err(
            "A review with eligible account data and explicit confirmation is required.".into(),
        );
    }
    let hooks = p.hooks();
    let _dir = io::guard(&hooks, true)?;
    let _settings = io::lock(&hooks.join(".jarvis-line-management.lock"))?;
    let _idle = runtime::idle_data_lock(&hooks).map_err(|e| e.to_string())?;
    let mut current = review(p)?;
    if current != *approved {
        return Err("The reviewed data changed. Review it again before removal.".into());
    }
    let mut removed = Vec::<PathBuf>::new();
    for row in current["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["eligible"] == true)
    {
        let path = PathBuf::from(row["path"].as_str().unwrap());
        let result = if row["kind"] == "voice" {
            models::remove_reviewed(
                p,
                row["id"].as_str().unwrap(),
                row["identity"].as_str().unwrap(),
            )
            .map(drop)
        } else {
            io::retire_file(&path, |f| {
                if fingerprint(f)? == row["identity"] {
                    Ok(())
                } else {
                    Err("File changed after review".into())
                }
            })
        };
        if let Err(e) = result {
            return Err(format!(
                "Removal stopped: {e}. Removed before this error: {removed:?}."
            ));
        }
        removed.push(path);
    }
    if let Ok((Some(bytes), mark)) = receipt(p) {
        if mark["files"]
            .as_object()
            .unwrap()
            .keys()
            .all(|name| matches!(io::source(&hooks.join(name)), Ok(None)))
        {
            io::retire_file(&hooks.join(RECEIPT), |f| {
                if fingerprint(f)?["sha256"] == hex::encode(Sha256::digest(&bytes)) {
                    Ok(())
                } else {
                    Err("Ownership receipt changed".into())
                }
            })?;
        }
    }
    current["removed"] = json!(removed);
    Ok(current)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn paths(dir: &Path) -> Paths {
        Paths {
            home: dir.join("home"),
            local: dir.join("local"),
        }
    }
    fn eligible(review: &Value) -> Vec<String> {
        review["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["eligible"] == true)
            .map(|r| r["kind"].as_str().unwrap().to_owned())
            .collect()
    }
    #[test]
    fn reviewed_account_cleanup_rechecks_identity_and_keeps_foreign_files() {
        let dir = tempfile::tempdir().unwrap();
        let p = paths(dir.path());
        assert!(eligible(&review(&p).unwrap()).is_empty());
        assert!(!p.hooks().exists());
        p.save(&json!({"tts":"system"}), None, false).unwrap();
        p.save(&json!({"volume":0.45}), None, true).unwrap();
        let foreign = p.hooks().join("hooks.json");
        fs::write(&foreign, b"foreign").unwrap();
        fs::write(p.legacy(), br#"{"tts":"system"}"#).unwrap();
        let first = review(&p).unwrap();
        assert_eq!(eligible(&first), ["settings", "backup"]);
        let state = p.hooks().join(".jarvis_line_state.json");
        fs::write(
            &state,
            json!({"__watcher__":{"pid":std::process::id()}}).to_string(),
        )
        .unwrap();
        assert!(eligible(&review(&p).unwrap()).is_empty());
        assert!(remove(&p, &first).is_err());
        fs::remove_file(state).unwrap();
        let preview = File::create(p.hooks().join(".jarvis_line_audio.lock")).unwrap();
        preview.try_lock().unwrap();
        assert!(remove(&p, &first).is_err());
        drop(preview);
        fs::write(p.primary(), br#"{"tts":"system","volume":0.19}"#).unwrap();
        assert!(remove(&p, &first).is_err());
        let next = review(&p).unwrap();
        assert_eq!(eligible(&next), ["backup"]);
        assert_eq!(
            remove(&p, &next).unwrap()["removed"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert!(p.primary().exists() && p.legacy().exists());
        assert_eq!(fs::read(foreign).unwrap(), b"foreign");
    }
    #[test]
    fn old_custom_and_migrated_settings_do_not_become_app_owned() {
        for origin in ["custom", "legacy", "unmarked", "app"] {
            let dir = tempfile::tempdir().unwrap();
            let p = paths(dir.path());
            fs::create_dir_all(p.hooks()).unwrap();
            if origin == "legacy" || origin == "unmarked" {
                let path = if origin == "legacy" {
                    p.legacy()
                } else {
                    p.primary()
                };
                fs::write(path, br#"{"tts":"system"}"#).unwrap();
            }
            let edit = if origin == "custom" {
                json!({"custom_keep_value":"owned by the user"})
            } else {
                json!({"tts":"system"})
            };
            p.save(&edit, None, false).unwrap();
            let r = review(&p).unwrap();
            if origin == "app" {
                assert_eq!(eligible(&r), ["settings"]);
                remove(&p, &r).unwrap();
                assert!(!p.primary().exists());
            } else {
                assert!(eligible(&r).is_empty(), "{origin}");
                assert!(p.primary().exists());
            }
        }
    }
}
