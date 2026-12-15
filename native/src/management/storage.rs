use super::fs::{Dir, R};
use serde_json::{json, Value};
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

#[cfg(target_os = "linux")]
const SUPPORT_NAME: &str = "jarvis-line";
#[cfg(not(target_os = "linux"))]
const SUPPORT_NAME: &str = "Jarvis Line";
pub(super) const HOOKS: [&str; 2] = [".codex", "hooks"];
const MARKER: &str = ".app-owned-settings.json";
const LEGACY: [&str; 2] = ["jarvis_line_config.json", "kokoro_tts_config.json"];
pub(super) fn home() -> R<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or("HOME must be an absolute directory".into())
}
pub(super) fn support(h: &Path) -> PathBuf {
    #[cfg(target_os = "linux")]
    return jarvis_line_native::linux_paths::config_dir(h);
    #[cfg(not(target_os = "linux"))]
    h.join("Library/Application Support/Jarvis Line")
}
fn support_parent(h: &Path, create: bool) -> R<Option<Dir>> {
    #[cfg(target_os = "linux")]
    {
        use jarvis_line_native::linux_paths::{open_base, Base};
        open_base(h, Base::Config, create)
            .map(|d| d.map(Dir))
            .map_err(|e| e.to_string())
    }
    #[cfg(not(target_os = "linux"))]
    Ok(Dir::home(h)?
        .walk(&["Library", "Application Support"], create)?
        .map(|v| v.0))
}
pub(super) fn support_dir(h: &Path, create: bool) -> R<Option<(Dir, bool)>> {
    match support_parent(h, create)? {
        Some(d) => d.dir(SUPPORT_NAME, create),
        None => Ok(None),
    }
}
pub(super) fn catalog(h: &Path) -> R<Value> {
    let mut v = super::config_catalog()?;
    fn expand(v: &mut Value, h: &Path) {
        match v {
            #[cfg(target_os = "linux")]
            Value::String(s) if s.starts_with("/__USER_HOME__/.jarvis-line/tts/kokoro-models/") => {
                let root =
                    jarvis_line_native::linux_paths::data_dir(h).join("Voices/Kokoro/models");
                *s = root
                    .join(Path::new(s).file_name().unwrap())
                    .to_string_lossy()
                    .into_owned();
            }
            Value::String(s) if s.starts_with("/__USER_HOME__/") => {
                *s = h.join(&s[15..]).to_string_lossy().into_owned()
            }
            Value::Object(o) => o.values_mut().for_each(|v| expand(v, h)),
            _ => (),
        }
    }
    expand(&mut v, h);
    #[cfg(target_os = "linux")]
    {
        v["presets"]["piper"]["piper_managed"] = true.into();
        // Persist only explicit playback overrides; the selected provider owns its defaults.
        for pointer in ["/patch_defaults", "/contract/defaults"] {
            let defaults = v.pointer_mut(pointer).unwrap().as_object_mut().unwrap();
            defaults.remove("playback_mode");
            defaults.remove("fallback_playback_mode");
        }
    }
    Ok(v)
}
pub(super) fn object(bytes: &[u8]) -> R<Value> {
    let v: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if !v.is_object() {
        return Err("Expected a JSON object".into());
    }
    Ok(v)
}
pub(super) fn bytes(v: &Value) -> Vec<u8> {
    let mut b = serde_json::to_vec_pretty(v).unwrap();
    b.push(b'\n');
    b
}
fn overlay(mut v: Value, edits: &Value) -> R<Value> {
    v.as_object_mut().ok_or("Expected settings object")?.extend(
        edits
            .as_object()
            .ok_or("Settings patch must be a JSON object")?
            .clone(),
    );
    Ok(v)
}
pub(super) fn read(h: &Path, defaults: bool) -> R<(Value, Option<PathBuf>)> {
    let dir = Dir::home(h)?;
    let primary = support(h).join("config.json");
    if let Some((s, _)) = support_dir(h, false)? {
        if let Some((b, _)) = s.read("config.json")? {
            return Ok((object(&b)?, Some(primary)));
        }
    }
    let default = if defaults {
        catalog(h)?["contract"]["defaults"].clone()
    } else {
        json!({})
    };
    if let Some((d, _)) = dir.walk(&HOOKS, false)? {
        for n in LEGACY {
            if let Some(link) = d.link(n)? {
                if link == primary {
                    break;
                }
                return Err(format!("Refusing redirected {n}"));
            }
            if let Some((b, _)) = d.read(n)? {
                let v = object(&b)?;
                return Ok((
                    if n == LEGACY[1] {
                        overlay(default, &v)?
                    } else {
                        v
                    },
                    Some(h.join(".codex/hooks").join(n)),
                ));
            }
        }
    }
    Ok((default, None))
}
fn identity(meta: &std::fs::Metadata, digest: &str) -> String {
    format!("{}:{}:{digest}", meta.dev(), meta.ino())
}
fn digest(b: &[u8]) -> R<String> {
    use sha2::{Digest, Sha256};
    Ok(hex::encode(Sha256::digest(b)))
}
pub(super) fn file_id(d: &Dir, n: &str) -> R<Option<String>> {
    d.read(n)?
        .map(|(bytes, meta)| Ok(identity(&meta, &digest(&bytes)?)))
        .transpose()
}
pub(super) fn marker(d: &Dir, created: bool) -> R<Value> {
    let dir = identity(&d.0.metadata().map_err(|e| e.to_string())?, "directory");
    if let Some((raw, _)) = d.read(MARKER)? {
        let v = object(&raw)?;
        if v["directory"] != dir || !v["files"].is_object() || !v["created"].is_boolean() {
            return Err("Unrecognized app settings ownership marker".into());
        }
        Ok(v)
    } else {
        Ok(json!({"directory":dir,"created":created,"files":{}}))
    }
}
pub(super) fn prepare(h: &Path) -> R<()> {
    let (d, created) = support_dir(h, true)?.ok_or("Missing settings directory")?;
    Dir::lock(&d.0)?;
    let m = marker(&d, created)?;
    if created {
        d.replace(MARKER, &bytes(&m))?
    }
    Ok(())
}
pub(super) fn save(h: &Path, edits: &Value, expected: Option<&Value>, backup: bool) -> R<bool> {
    if !edits.is_object() {
        return Err("Settings patch must be a JSON object".into());
    }
    let parent = Dir::home(h)?;
    let (d, created) = support_dir(h, true)?.ok_or("Missing settings directory")?;
    Dir::lock(&d.0)?;
    let mut m = marker(&d, created)?;
    let (old, path) = read(h, false)?;
    if expected.is_some_and(|v| v != &old) {
        return Err("Settings changed; retry".into());
    }
    let mut config = if expected.is_none() {
        let mut base = if path.is_none() {
            catalog(h)?["patch_defaults"].clone()
        } else {
            old.clone()
        };
        // The preview's model and tempo are implicit in its command. Resolve
        // them before a voice switch makes that command inactive.
        if edits.get("tts").is_some_and(|tts| tts != "command") {
            crate::legacy_voice::apply(h, &mut base);
        }
        overlay(base, edits)?
    } else {
        edits.clone()
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64;
    jarvis_line_native::integrations::stamp_activation(&old, &mut config, now);
    crate::update_settings::validate_repo_setting(&config)?;
    let current = file_id(&d, "config.json")?;
    let hooks = parent.walk(&HOOKS, false)?;
    let mut legacy = false;
    let mut redirect = None;
    if let Some((dir, _)) = &hooks {
        for n in LEGACY {
            if let Some(link) = dir.link(n)? {
                if link != support(h).join("config.json") {
                    return Err(format!("Cannot migrate a user-managed legacy symlink: {n}"));
                }
                legacy = true;
                break;
            }
            if let Some((raw, _)) = dir.read(n)? {
                let bak = n.replace(".json", ".json.migrated.bak");
                match dir.private(&bak, &raw) {
                    Ok(()) => (),
                    Err(e)
                        if e.kind() == io::ErrorKind::AlreadyExists
                            && dir.read(&bak)?.is_some_and(|v| v.0 == raw) => {}
                    Err(_) => return Err(format!("Cannot safely back up {n}")),
                }
                legacy = true;
                redirect = Some((n, raw));
                break;
            }
        }
    }
    let owned =
        !legacy && (current.is_none() || current.as_deref() == m["files"]["config.json"].as_str());
    let mut backed = false;
    if backup && current.is_some() && d.read("config.json.setup.bak")?.is_none() {
        let original = d
            .read("config.json")?
            .ok_or("Settings changed during backup")?
            .0;
        d.private("config.json.setup.bak", &original)
            .map_err(|e| e.to_string())?;
        if owned {
            m["files"]["config.json.setup.bak"] = json!(file_id(&d, "config.json.setup.bak")?)
        }
        backed = true;
    }
    if current != file_id(&d, "config.json")? {
        return Err("Settings changed; retry".into());
    }
    if created {
        d.replace(MARKER, &bytes(&m))?
    }
    d.replace("config.json", &bytes(&config))?;
    if owned {
        m["files"]["config.json"] = json!(file_id(&d, "config.json")?);
        d.replace(MARKER, &bytes(&m))?
    } else if m["files"]
        .as_object_mut()
        .unwrap()
        .remove("config.json")
        .is_some()
    {
        d.replace(MARKER, &bytes(&m))?
    }
    if let (Some((dir, _)), Some((n, raw))) = (hooks, redirect) {
        if dir.read(n)?.is_none_or(|r| r.0 != raw) {
            return Err("Legacy settings changed; original kept".into());
        }
        dir.redirect(n, support(h).join("config.json").as_os_str())?;
    }
    Ok(backed)
}
pub(super) fn cleanup(h: &Path, keep: bool) -> R<Vec<String>> {
    let root = Dir::home(h)?;
    let Some(parent) = support_parent(h, false)? else {
        return Ok(vec![]);
    };
    let Some((d, _)) = parent.dir(SUPPORT_NAME, false)? else {
        return Ok(vec![]);
    };
    Dir::lock(&d.0)?;
    if d.read(MARKER)?.is_none() {
        return Ok(vec![]);
    }
    let mut m = marker(&d, false)?;
    let mut removed = vec![];
    let hooks = root.walk(&HOOKS, false)?;
    for (primary, legacy) in [
        ("config.json", &LEGACY[..]),
        ("profiles.json", &["jarvis_line_profiles.json"][..]),
    ] {
        if primary == "config.json" && keep {
            continue;
        }
        if let Some((dir, _)) = &hooks {
            let mut present = false;
            for n in legacy {
                if dir.link(n)?.is_some() || dir.read(n)?.is_some() {
                    present = true;
                    break;
                }
            }
            if present {
                continue;
            }
        }
        for n in [primary, "config.json.setup.bak"] {
            if n != primary && primary != "config.json" {
                continue;
            }
            if let Some(id) = m["files"].get(n).and_then(Value::as_str) {
                if d.link(n)?.is_none() && file_id(&d, n)?.as_deref() == Some(id) {
                    d.unlink(n, false).map_err(|e| e.to_string())?;
                    removed.push(n.to_string())
                }
            }
            m["files"].as_object_mut().unwrap().remove(n);
        }
    }
    if keep && (!m["files"].as_object().unwrap().is_empty() || d.dir("Voices", false)?.is_some()) {
        d.replace(MARKER, &bytes(&m))?
    } else {
        d.unlink(MARKER, false).map_err(|e| e.to_string())?;
        if m["created"] == true {
            let reopened = parent
                .dir(SUPPORT_NAME, false)?
                .ok_or("Settings directory changed")?
                .0;
            if reopened.0.metadata().map_err(|e| e.to_string())?.ino()
                != d.0.metadata().map_err(|e| e.to_string())?.ino()
            {
                return Err("Settings directory changed".into());
            }
            if let Err(e) = parent.unlink(SUPPORT_NAME, true) {
                if e.raw_os_error() != Some(libc::ENOTEMPTY) {
                    return Err(e.to_string());
                }
            }
        }
    }
    Ok(removed)
}
