use super::{
    fs::{Dir, R},
    transaction::Changes,
};
use serde_json::{json, Value};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

#[cfg(target_os = "linux")]
const SUPPORT_NAME: &str = "jarvis-line";
#[cfg(not(target_os = "linux"))]
const SUPPORT_NAME: &str = "Jarvis Line";
pub(super) const HOOKS: [&str; 2] = [".codex", "hooks"];
pub(super) const MARKER: &str = ".app-owned-settings.json";
pub(super) const LEGACY: [&str; 2] = ["jarvis_line_config.json", "kokoro_tts_config.json"];
#[cfg(target_os = "macos")]
#[path = "import.rs"]
pub(super) mod import;
#[path = "recovery.rs"]
mod recovery;
pub(super) use recovery::recover;
pub(crate) fn home() -> R<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or("HOME must be an absolute directory".into())
}
pub(super) fn support(h: &Path) -> PathBuf {
    jarvis_line_native::paths::Layout::for_home(h).config
}
fn support_parent(h: &Path, create: bool) -> R<Option<Dir>> {
    #[cfg(target_os = "linux")]
    {
        use jarvis_line_native::linux_paths::{open_base, Base};
        open_base(h, Base::Config, create)
            .map(|d| d.map(|f| Dir(f, support(h).parent().unwrap().to_owned())))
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
// Only the bundled contract is immutable. Resolve ownership and paths on every read.
fn templates() -> R<&'static Value> {
    static DATA: std::sync::LazyLock<R<Value>> = std::sync::LazyLock::new(|| {
        #[allow(unused_mut)]
        let mut v = super::config_catalog()?;
        #[cfg(target_os = "linux")]
        {
            // Persist only explicit playback overrides; the selected provider owns its defaults.
            for pointer in ["/patch_defaults", "/contract/defaults"] {
                let defaults = v.pointer_mut(pointer).unwrap().as_object_mut().unwrap();
                defaults.remove("playback_mode");
                defaults.remove("fallback_playback_mode");
            }
        }
        Ok(v)
    });
    DATA.as_ref().map_err(Clone::clone)
}

fn expand(v: &mut Value, h: &Path, managed: bool) {
    match v {
        Value::String(s)
            if managed && s.starts_with("/__USER_HOME__/.jarvis-line/tts/kokoro-models/") =>
        {
            let root = jarvis_line_native::paths::Layout::for_home(h)
                .voices()
                .join("Kokoro/models");
            *s = root
                .join(Path::new(s).file_name().unwrap())
                .to_string_lossy()
                .into_owned();
        }
        Value::String(s) if managed && s == "/__USER_HOME__/.jarvis-line/tts/generated" => {
            *s = jarvis_line_native::paths::Layout::for_home(h)
                .data
                .join("Exports")
                .to_string_lossy()
                .into_owned()
        }
        Value::String(s) if s.starts_with("/__USER_HOME__/") => {
            *s = h.join(&s[15..]).to_string_lossy().into_owned()
        }
        Value::Object(o) => o.values_mut().for_each(|v| expand(v, h, managed)),
        _ => (),
    }
}

pub(super) fn catalog(h: &Path) -> R<Value> {
    let mut v = templates()?.clone();
    let managed = crate::location::Dirs::at(h).managed_models()?;
    expand(&mut v, h, managed);
    if managed {
        v["presets"]["piper"]["piper_managed"] = true.into();
    }
    Ok(v)
}
pub(super) fn preset(h: &Path, backend: &str) -> R<Value> {
    let mut v = templates()?["presets"]
        .get(backend)
        .cloned()
        .unwrap_or_else(|| json!({}));
    let managed = crate::location::Dirs::at(h).managed_models()?;
    expand(&mut v, h, managed);
    if managed && backend == "piper" {
        v["piper_managed"] = true.into();
    }
    Ok(v)
}
fn expanded_defaults(h: &Path) -> R<Value> {
    let mut v = templates()?["contract"]["defaults"].clone();
    expand(&mut v, h, crate::location::Dirs::at(h).managed_models()?);
    Ok(v)
}
pub(super) fn object(bytes: &[u8]) -> R<Value> {
    jarvis_line_native::paths::settings_object(bytes)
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
pub(crate) fn read(h: &Path, defaults: bool) -> R<(Value, Option<PathBuf>)> {
    let primary = support(h).join("config.json");
    let mut selected = None;
    if let Some((s, _)) = support_dir(h, false)? {
        let (raw, _) = checked_snapshot(&s, "config.json")?;
        if let Some(bytes) = raw {
            selected = Some((object(&bytes)?, primary.clone()));
        }
    }
    let switched = crate::location::Dirs::at(h).switch()?.is_some();
    if switched && selected.is_none() {
        return Err(crate::location::INCOMPLETE.into());
    }
    if let Some((d, _)) = if switched {
        None
    } else {
        Dir::home(h)?.walk(&HOOKS, false)?
    } {
        let mut alias = false;
        for n in LEGACY {
            if let Some(link) = d.link(n)? {
                if alias
                    || link.as_os_str() != primary.as_os_str()
                    || selected.as_ref().is_none_or(|(_, p)| p != &primary)
                {
                    return Err("Ambiguous or broken legacy settings link".into());
                }
                alias = true;
            } else if let Some((bytes, _)) = d.read(n)? {
                if selected.is_some() {
                    return Err("Conflicting settings files. Review both before continuing.".into());
                }
                let mut v = object(&bytes)?;
                if defaults && n == LEGACY[1] {
                    v = overlay(expanded_defaults(h)?, &v)?;
                }
                selected = Some((v, d.1.join(n)));
            }
        }
    }
    if let Some((v, path)) = selected {
        return Ok((v, Some(path)));
    }
    Ok((
        if defaults {
            expanded_defaults(h)?
        } else {
            json!({})
        },
        None,
    ))
}
fn identity(meta: &std::fs::Metadata, digest: &str) -> String {
    format!("{}:{}:{digest}", meta.dev(), meta.ino())
}
fn digest(b: &[u8]) -> R<String> {
    use sha2::{Digest, Sha256};
    Ok(hex::encode(Sha256::digest(b)))
}
pub(crate) fn file_id(d: &Dir, n: &str) -> R<Option<String>> {
    Ok(snapshot(d, n)?.1)
}
pub(super) fn snapshot(d: &Dir, n: &str) -> R<(Option<Vec<u8>>, Option<String>)> {
    match d.read(n)? {
        Some((bytes, meta)) => {
            let id = identity(&meta, &digest(&bytes)?);
            Ok((Some(bytes), Some(id)))
        }
        None => Ok((None, None)),
    }
}
pub(crate) fn checked_snapshot(d: &Dir, name: &str) -> R<(Option<Vec<u8>>, Option<String>)> {
    let m = marker(d, false)?;
    let pair = snapshot(d, name)?;
    if m["files"][name].is_string() && pair.1.as_deref() != m["files"][name].as_str() {
        return Err(
            "Recorded settings changed or are missing. Check the original before continuing."
                .into(),
        );
    }
    Ok(pair)
}
const BAD_MARKER: &str = "Unrecognized app settings ownership marker";
fn record(raw: &[u8]) -> R<(Value, u64)> {
    let doc = object(raw)?;
    let files = doc["files"].as_object().ok_or(BAD_MARKER)?;
    let device = doc["directory"]
        .as_str()
        .and_then(|s| s.split_once(':'))
        .and_then(|(dev, _)| dev.parse::<u64>().ok())
        .ok_or(BAD_MARKER)?;
    // Only unescaped ASCII names and identity strings occur here. Reject
    // duplicate JSON keys that the parser would otherwise silently collapse.
    if !doc["created"].is_boolean()
        || doc.as_object().unwrap().len() != 3
        || raw.contains(&b'\\')
        || raw.iter().filter(|c| **c == b'"').count() != 8 + 4 * files.len()
    {
        return Err(BAD_MARKER.into());
    }
    for (name, id) in files {
        let id = id.as_str().ok_or(BAD_MARKER)?;
        let (prefix, hash) = id.rsplit_once(':').ok_or(BAD_MARKER)?;
        let ino = prefix
            .split_once(':')
            .and_then(|(_, ino)| ino.parse::<u64>().ok())
            .ok_or(BAD_MARKER)?;
        if !matches!(
            name.as_str(),
            "config.json" | "profiles.json" | "config.json.setup.bak"
        ) || ino == 0
            || prefix != format!("{device}:{ino}")
            || hash.len() != 64
            || !hash
                .bytes()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        {
            return Err(BAD_MARKER.into());
        }
    }
    Ok((doc, device))
}
pub(super) fn marker(d: &Dir, created: bool) -> R<Value> {
    let dir = identity(&d.0.metadata().map_err(|e| e.to_string())?, "directory");
    if let Some((raw, meta)) = d.read(MARKER)? {
        let (v, _) = record(&raw)?;
        if v["directory"] != dir || meta.mode() & 0o022 != 0 {
            return Err(BAD_MARKER.into());
        }
        Ok(v)
    } else {
        Ok(json!({"directory":dir,"created":created,"files":{}}))
    }
}
fn editable(h: &Path) -> R<(Value, Option<PathBuf>)> {
    let (settings, path) = read(h, false)?;
    if path
        .as_ref()
        .is_some_and(|p| p != &support(h).join("config.json"))
    {
        return Err("Legacy settings are read-only. Run storage migrate --preview first.".into());
    }
    Ok((settings, path))
}
pub(crate) fn preflight(h: &Path) -> R<()> {
    crate::update_settings::validate_repo_setting(&editable(h)?.0).map_err(String::from)
}
pub(super) fn prepare(h: &Path) -> R<()> {
    preflight(h)?;
    let (d, created) = support_dir(h, true)?.ok_or("Missing settings directory")?;
    Dir::lock(&d.0)?;
    let m = marker(&d, created)?;
    if created {
        let mut changes = Changes::default();
        changes.write(&d, MARKER, None, &bytes(&m))?;
        changes.commit()?;
    }
    Ok(())
}
pub(crate) fn save(h: &Path, edits: &Value, expected: Option<&Value>, backup: bool) -> R<bool> {
    let mut changes = Changes::default();
    let backed = stage(&mut changes, h, edits, expected, backup)?;
    changes.commit()?;
    Ok(backed)
}

pub(super) fn stage(
    changes: &mut Changes,
    h: &Path,
    edits: &Value,
    expected: Option<&Value>,
    backup: bool,
) -> R<bool> {
    if !edits.is_object() {
        return Err("Settings patch must be a JSON object".into());
    }
    let (old, path) = editable(h)?;
    let parent = Dir::home(h)?;
    let (d, created) = support_dir(h, true)?.ok_or("Missing settings directory")?;
    Dir::lock(&d.0)?;
    let receipt = file_id(&d, MARKER)?;
    let mut m = marker(&d, created)?;
    let (original, current) = snapshot(&d, "config.json")?;
    if original.is_some() != path.is_some()
        || original
            .as_deref()
            .map(object)
            .transpose()?
            .is_some_and(|v| v != old)
    {
        return Err("Settings changed. Retry.".into());
    }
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
    // Keep unrelated edits (including mute) possible on legacy configurations.
    if ["tts", "command_mode", "command", "player"]
        .iter()
        .any(|&key| old[key] != config[key])
    {
        crate::worker::validate_player(config["tts"].as_str().unwrap_or_default(), &config)?;
    }
    jarvis_line_native::integrations::stamp_activation(&old, &mut config, now);
    crate::update_settings::validate_repo_setting(&config)?;
    let hooks = if crate::location::Dirs::at(h).switch()?.is_some() {
        None
    } else {
        parent.walk(&HOOKS, false)?
    };
    if let Some((dir, _)) = &hooks {
        for name in LEGACY {
            if let Some(link) = dir.link(name)? {
                if link != d.1.join("config.json") || current.is_none() {
                    return Err("Invalid legacy settings link.".into());
                }
                changes.guard_alias(dir, name, link)?;
            } else if dir.read(name)?.is_some() {
                return Err("Legacy settings changed. Preview storage again.".into());
            }
        }
    }
    if m["files"]["config.json"].is_string()
        && current.as_deref() != m["files"]["config.json"].as_str()
    {
        return Err("Recorded settings changed during save.".into());
    }
    let owned = current.is_none() || m["files"]["config.json"].is_string();
    let mut backed = false;
    if let Some(original) = original.filter(|_| backup) {
        let bak = "config.json.setup.bak";
        if d.read(bak)?.is_none() {
            let id = changes.write(&d, bak, None, &original)?;
            if owned {
                m["files"][bak] = id.into()
            }
            backed = true;
        }
    }
    let next = changes.write(&d, "config.json", current, &bytes(&config))?;
    if owned {
        m["files"]["config.json"] = next.into();
        changes.write(&d, MARKER, receipt, &bytes(&m))?;
    }
    Ok(backed)
}
// A transition may maintain an exact existing claim, never acquire a legacy file.
pub(crate) fn stage_transition(
    changes: &mut Changes,
    d: &Dir,
    expected: Option<String>,
    new: &Value,
) -> R<()> {
    let receipt = file_id(d, MARKER)?;
    let mut m = marker(d, false)?;
    let owned = m["files"]["config.json"].as_str();
    if owned.is_some() && owned != expected.as_deref() {
        return Err("Settings ownership changed".into());
    }
    let next = changes.write(d, "config.json", expected, &bytes(new))?;
    if owned.is_some() {
        m["files"]["config.json"] = next.into();
        changes.write(d, MARKER, receipt, &bytes(&m))?;
    }
    Ok(())
}

#[test]
fn playback_templates_follow_each_home_and_layout() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let h = first.path();
    for home in [h, second.path(), h] {
        let full = catalog(home).unwrap();
        assert_eq!(
            expanded_defaults(home).unwrap(),
            full["contract"]["defaults"]
        );
        for (name, expected) in full["presets"].as_object().unwrap() {
            let mut selected = preset(home, name).unwrap();
            assert_eq!(selected, *expected);
            selected["test_mutation"] = true.into();
            assert_eq!(preset(home, name).unwrap(), *expected);
        }
        assert_eq!(preset(home, "unknown").unwrap(), json!({}));
        if !h.join(".codex").exists() {
            let old = h.join(".codex/hooks");
            std::fs::create_dir_all(&old).unwrap();
            std::fs::write(old.join(LEGACY[0]), b"{}").unwrap();
        }
    }
    assert_eq!(
        preset(h, "piper").unwrap()["piper_managed"] == true,
        cfg!(target_os = "linux")
    );
    assert_eq!(
        preset(second.path(), "piper").unwrap()["piper_managed"],
        true
    );
}
