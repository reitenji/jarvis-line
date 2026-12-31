use super::{
    io::{self, R},
    store::Paths,
};
#[path = "../../model_pins.rs"]
pub(crate) mod pins;
use pins::{Asset, Voice, VOICES};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::os::windows::process::CommandExt;
use std::{
    fs::{self, File},
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
const MARK: &str = ".jarvis-line-owned.json";
const DEPENDENCIES: [&str; 3] = [
    "lib/onnxruntime.dll",
    "lib/libespeak-ng.dll",
    "share/espeak-ng-data/phondata",
];
fn voice(id: &str) -> R<&'static Voice> {
    VOICES
        .iter()
        .find(|v| v.id == id)
        .ok_or("Unknown voice".into())
}
fn managed(p: &Paths, v: &Voice) -> PathBuf {
    p.voices().join(v.label)
}
fn filepaths(dir: &Path, v: &Voice) -> Vec<PathBuf> {
    v.assets.iter().map(|a| dir.join(a.name)).collect()
}
fn legacy(p: &Paths, v: &Voice) -> PathBuf {
    p.home
        .join(".jarvis-line")
        .join("tts")
        .join(format!("{}-models", v.id))
}
fn verify(mut f: File, a: &Asset) -> R<File> {
    if f.metadata().map_err(|e| e.to_string())?.len() != a.bytes {
        return Err(format!("{}: size mismatch", a.name));
    }
    let mut hash = digest_io::IoWrapper(Sha256::new());
    let n = std::io::copy(&mut Read::by_ref(&mut f).take(a.bytes + 1), &mut hash)
        .map_err(|e| e.to_string())?;
    if n != a.bytes || hex::encode(hash.0.finalize()) != a.hash {
        return Err(format!("{}: SHA-256 mismatch", a.name));
    }
    f.rewind().map_err(|e| e.to_string())?;
    Ok(f)
}
fn verified(p: &Path, a: &Asset) -> R<File> {
    verify(
        io::source(p)?.ok_or_else(|| format!("{} missing", a.name))?,
        a,
    )
}
fn pair(paths: &[PathBuf], v: &Voice) -> R<()> {
    for (p, a) in paths.iter().zip(v.assets) {
        verified(p, a)?;
    }
    Ok(())
}
fn configured(p: &Paths, value: &Value) -> Option<PathBuf> {
    let s = value.as_str().filter(|s| !s.is_empty())?;
    Some(
        if let Some(t) = s.strip_prefix("~/").or_else(|| s.strip_prefix("~\\")) {
            p.home.join(t)
        } else {
            PathBuf::from(s)
        },
    )
}
fn selected(p: &Paths, v: &Voice, cfg: &Value) -> Vec<PathBuf> {
    let owned = filepaths(&managed(p, v).join("models"), v);
    let old = filepaths(&legacy(p, v), v);
    if v.id == "piper" {
        if let Some(m) = configured(p, &cfg["piper_model_path"]) {
            return vec![m.clone(), m.with_extension("onnx.json")];
        }
        if cfg["piper_managed"] == false && matches!(p.dirs().switch(), Ok(None)) {
            old
        } else {
            owned
        }
    } else {
        let mut requested = owned;
        for (i, k) in ["model_path", "voices_path"].iter().enumerate() {
            if let Some(path) = configured(p, &cfg[k]) {
                requested[i] = path
            }
        }
        requested
    }
}
pub fn ready(p: &Paths, bin: &Path, id: &str, cfg: &Value) -> R<()> {
    let v = voice(id)?;
    let rt = bin.parent().ok_or("Cannot locate native runtime")?;
    for n in DEPENDENCIES {
        if !rt.join(n).is_file() {
            return Err(format!("Missing bundled native voice dependency: {n}"));
        }
    }
    let paths = selected(p, v, cfg);
    if crate::library::linked_files(cfg, id, &paths) {
        return Ok(());
    }
    pair(&paths, v)
}

/// Invalidate the UI's availability display without re-reading unchanged model weights.
/// Installation, setup and playback still perform their normal verification.
pub(super) fn catalog_revision(p: &Paths, bin: &Path, cfg: &Value, language: &str) -> String {
    use std::hash::{DefaultHasher, Hash, Hasher};
    use std::os::windows::fs::MetadataExt;
    let mut revision = DefaultHasher::new();
    language.hash(&mut revision);
    for key in ["line_language", "tts", "command", "voice_library", "lang"] {
        cfg[key].to_string().hash(&mut revision);
    }
    for voice in &VOICES {
        for path in selected(p, voice, cfg) {
            path.hash(&mut revision);
            let metadata = io::source(&path)
                .ok()
                .flatten()
                .and_then(|f| f.metadata().ok());
            metadata
                .map(|m| (m.len(), m.creation_time(), m.last_write_time()))
                .hash(&mut revision);
        }
    }
    if let Some(rt) = bin.parent() {
        for dependency in DEPENDENCIES {
            rt.join(dependency).is_file().hash(&mut revision);
        }
    }
    if let Some(exe) = cfg["command"][0]
        .as_str()
        .map(Path::new)
        .filter(|p| p.is_absolute())
    {
        exe.is_file().hash(&mut revision);
    }
    io::system_dir()
        .is_ok_and(|p| p.join("WindowsPowerShell/v1.0/powershell.exe").is_file())
        .hash(&mut revision);
    format!("{:016x}", revision.finish())
}
pub fn selection(p: &Paths, bin: &Path, id: &str, cfg: &Value, installed: bool) -> R<Value> {
    let v = voice(id)?;
    if cfg["line_language"]
        .as_str()
        .is_some_and(|s| !s.eq_ignore_ascii_case("English"))
    {
        return Err("The verified voice requires English.".into());
    }
    let paths = if installed {
        filepaths(&managed(p, v).join("models"), v)
    } else {
        selected(p, v, cfg)
    };
    let patch = if id == "piper" {
        json!({"tts":id,"piper_model_path":paths[0],"piper_managed":paths[0].starts_with(managed(p,v))})
    } else {
        json!({"tts":id,"model_path":paths[0],"voices_path":paths[1],"lang":cfg["lang"].as_str().unwrap_or("en-gb")})
    };
    ready(p, bin, id, &patch)?;
    Ok(patch)
}
fn fetch(a: &Asset, out: &mut File) -> R<()> {
    let exe = io::system_dir()?.join("curl.exe");
    let mut c = Command::new(exe)
        .creation_flags(0x08000000) // CREATE_NO_WINDOW
        .args([
            "-q",
            "--fail",
            "--silent",
            "--location",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--max-redirs",
            "5",
            "--connect-timeout",
            "15",
            "--max-time",
            "300",
            a.url,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Cannot start Windows HTTPS download: {e}"))?;
    let n = crate::transfer::copy(&mut c, out, a.bytes);
    if !matches!(n,Ok(bytes) if bytes==a.bytes) {
        let _ = c.kill();
    }
    let status = c.wait().map_err(|e| e.to_string())?;
    if n.map_err(|e| e.to_string())? != a.bytes || !status.success() {
        return Err(format!("{}: download failed or wrong size", a.name));
    }
    Ok(())
}
fn names(dir: &Path) -> R<Vec<std::ffi::OsString>> {
    fs::read_dir(dir)
        .map_err(|e| e.to_string())?
        .map(|e| e.map(|i| i.file_name()).map_err(|e| e.to_string()))
        .collect()
}
fn check(root: &Path, v: &Voice) -> R<()> {
    layout(root, v)?;
    pair(&filepaths(&root.join("models"), v), v)
}
pub fn verify_pair(id: &str, files: &[PathBuf]) -> R<()> {
    pair(files, voice(id)?)
}
fn layout(root: &Path, v: &Voice) -> R<()> {
    let _guard = io::guard(root, false)?.ok_or("No app-managed installation.")?;
    let mark = io::read(&root.join(MARK))?.ok_or("Voice directory has no ownership marker")?;
    let md = root.join("models");
    let expected =
        json!({"version":1,"id":v.id,"directory":io::dir_id(root)?,"models":io::dir_id(&md)?});
    if io::obj(&mark)? != expected {
        return Err("Voice ownership marker does not match".into());
    }
    if names(root)?.iter().any(|n| n != "models" && n != MARK)
        || names(&md)?
            .iter()
            .any(|n| !v.assets.iter().any(|a| n == a.name))
    {
        return Err("Unexpected user files in voice directory; left untouched".into());
    }
    for name in names(&md)? {
        io::source(&md.join(name))?.ok_or("Model changed.")?;
    }
    Ok(())
}
pub fn install(p: &Paths, id: &str, accepted: bool) -> R<()> {
    if !accepted {
        return Err("Review the upstream model license and pass --accept-license.".into());
    }
    install_pair(p, voice(id)?, fetch)
}
fn install_pair(p: &Paths, v: &Voice, download: impl Fn(&Asset, &mut File) -> R<()>) -> R<()> {
    publish_pair(p, v, download, false)
}
pub fn repair(p: &Paths, id: &str) -> R<()> {
    publish_pair(p, voice(id)?, fetch, true)
}
fn publish_pair(
    p: &Paths,
    v: &Voice,
    download: impl Fn(&Asset, &mut File) -> R<()>,
    repair: bool,
) -> R<()> {
    let id = v.id;
    let parent = p.voices();
    let _guard = io::guard_below(&parent, true, Some(&p.settings_dir()))?;
    let _lock = io::lock(&parent.join(".install.lock"))?;
    let dest = managed(p, v);
    let prior = if io::guard(&dest, false)?.is_some() {
        let checked = check(&dest, v);
        if checked.is_ok() || !repair {
            return checked;
        }
        layout(&dest, v)?;
        Some(io::dir_id(&dest)?)
    } else {
        None
    };
    crate::location::space(&parent, v.assets.iter().map(|a| a.bytes).sum())?;
    let from_legacy = p.dirs().switch()?.is_none();
    let temp = tempfile::tempdir_in(&parent).map_err(|e| e.to_string())?;
    let staged = temp.path();
    let md = staged.join("models");
    fs::create_dir(&md).map_err(|e| e.to_string())?;
    let staging = io::guard(&md, false)?.ok_or("Staging directory disappeared")?;
    let old = selected(p, v, &p.raw()?.0);
    for (a, old) in v.assets.iter().zip(old) {
        crate::transfer::check().map_err(|e| e.to_string())?;
        let dest = md.join(a.name);
        let mut out = File::create_new(&dest).map_err(|e| e.to_string())?;
        if let Ok(mut f) = verified(&old, a).or_else(|e| {
            if from_legacy {
                verified(&legacy(p, v).join(a.name), a)
            } else {
                Err(e)
            }
        }) {
            std::io::copy(&mut f, &mut out).map_err(|e| e.to_string())?;
            crate::transfer::progress(a.bytes);
        } else {
            download(a, &mut out)?
        }
        out.flush()
            .and_then(|_| out.sync_all())
            .map_err(|e| e.to_string())?;
        drop(out);
        verified(&dest, a)?;
    }
    let mark =
        json!({"version":1,"id":id,"directory":io::dir_id(staged)?,"models":io::dir_id(&md)?});
    io::publish(&staged.join(MARK), None, &io::bytes(&mark))?;
    drop(staging);
    crate::transfer::check().map_err(|e| e.to_string())?;
    let mut backup = None;
    if let Some(old) = prior {
        layout(&dest, v)?;
        if io::dir_id(&dest)? != old {
            return Err("Package changed. Retry.".into());
        }
        let path = parent.join(format!("{}.previous", v.label));
        if path.exists() {
            return Err("Move the previous repair backup before retrying.".into());
        }
        fs::rename(&dest, &path).map_err(|e| e.to_string())?;
        backup = Some(path);
    }
    if let Err(e) = fs::rename(staged, &dest) {
        if let Some(path) = backup {
            let _ = fs::rename(path, &dest);
        }
        return Err(format!("Could not publish complete voice pair: {e}"));
    }
    let _ = temp.keep();
    Ok(())
}
fn active(p: &Paths, v: &Voice, c: &Value) -> bool {
    let root = managed(p, v);
    let uses = |id: &str| {
        ["tts", "fallback_tts"].iter().any(|key| {
            c[*key]
                .as_str()
                .is_some_and(|s| s.trim().eq_ignore_ascii_case(id))
        })
    };
    if uses("command")
        && ["command", "command_cwd", "command_env"].iter().any(|k| {
            format!("{}", c[k])
                .replace("\\\\", "\\")
                .replace('/', "\\")
                .to_lowercase()
                .contains(&root.to_string_lossy().replace('/', "\\").to_lowercase())
        })
    {
        return true;
    }
    // Even differently cased, 8.3, or externally configured paths can resolve
    // to the same Windows files. Require an explicit switch before removal.
    uses(v.id)
        || crate::library::referenced(
            &p.dirs(),
            c,
            v.id,
            &root.join("models").join(v.assets[0].name),
        )
}
pub fn library_row(p: &Paths, id: &str, cfg: &Value) -> R<Value> {
    let v = voice(id)?;
    let root = managed(p, v);
    let installed = layout(&root, v).is_ok();
    let absent =
        fs::symlink_metadata(&root).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
    Ok(json!({"installed":installed,"installable":absent,"removable":installed&&!active(p,v,cfg)}))
}
pub fn row(p: &Paths, id: &str, c: &Value) -> R<Value> {
    let v = voice(id)?;
    let root = managed(p, v);
    let present = match fs::symlink_metadata(&root) {
        Ok(_) => true,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(e) => return Err(e.to_string()),
    };
    let result = if present {
        check(&root, v)
    } else {
        Err("No app-managed installation.".into())
    };
    let owned = result.is_ok();
    let removable = owned && !active(p, v, c);
    let detail = match result {
        Err(e) => e,
        Ok(()) if !removable => "In use by the current voice configuration.".into(),
        Ok(()) => "App-managed voice files.".into(),
    };
    Ok(
        json!({"id":id,"label":v.label,"path":root,"installed":owned,"installable":!present,"removable":removable,"detail":detail}),
    )
}
pub fn remove(p: &Paths, id: &str) -> R<String> {
    remove_pair(p, voice(id)?)
}
pub fn remove_reviewed(p: &Paths, id: &str, identity: &str) -> R<String> {
    remove_pair_if(p, voice(id)?, Some(identity))
}
fn remove_pair(p: &Paths, v: &Voice) -> R<String> {
    remove_pair_if(p, v, None)
}
fn remove_pair_if(p: &Paths, v: &Voice, identity: Option<&str>) -> R<String> {
    let parent = p.voices();
    let _guard = io::guard(&parent, false)?.ok_or("No app-managed installation.")?;
    let _lock = io::lock(&parent.join(".install.lock"))?;
    let cfg = p.effective()?;
    let root = managed(p, v);
    check(&root, v)?;
    if let Some(expected) = identity {
        if io::dir_id(&root)? != expected {
            return Err("The reviewed model directory changed.".into());
        }
    }
    if active(p, v, &cfg) {
        return Err("Change the primary or fallback voice before removing this download.".into());
    }
    let q = tempfile::tempdir_in(&parent).map_err(|e| e.to_string())?;
    let moved = q.path().join(v.label);
    fs::rename(&root, &moved).map_err(|e| format!("Voice may be in use; left untouched: {e}"))?;
    let parent = q.keep();
    if let Err(e) = check(&moved, v).and_then(|_| {
        if let Some(expected) = identity {
            if io::dir_id(&moved)? != expected {
                return Err("The reviewed model directory changed.".into());
            }
        }
        if p.effective()? == cfg {
            Ok(())
        } else {
            Err("Settings changed; retry".into())
        }
    }) {
        if !root.exists() && fs::rename(&moved, &root).is_ok() {
            let _ = fs::remove_dir(&parent);
        }
        return Err(format!("{e}; contents preserved"));
    }
    let expected = json!({"version":1,"id":v.id,"directory":io::dir_id(&moved)?,"models":io::dir_id(&moved.join("models"))?});
    for a in v.assets {
        io::retire_file(&moved.join("models").join(a.name), |f| {
            verify(f.try_clone().map_err(|e| e.to_string())?, a).map(|_| ())
        })?;
    }
    io::retire_file(&moved.join(MARK), |f| {
        let mut b = Vec::new();
        f.take(4097)
            .read_to_end(&mut b)
            .map_err(|e| e.to_string())?;
        if io::obj(&b)? != expected {
            return Err("Voice ownership marker changed".into());
        }
        Ok(())
    })?;
    fs::remove_dir(moved.join("models"))
        .and_then(|_| fs::remove_dir(&moved))
        .and_then(|_| fs::remove_dir(parent))
        .map_err(|e| e.to_string())?;
    Ok(format!("Removed {}.", v.label))
}

#[cfg(test)]
mod tests {
    use super::*;
    const FIXTURE: Voice = Voice {
        id: "piper",
        label: "Fixture",
        assets: &[
            Asset {
                name: "first",
                bytes: 1,
                hash: "ca978112ca1bbdcafac231b39a23dc4da786eff8147c4e72b9807785afee48bb",
                url: "",
            },
            Asset {
                name: "second",
                bytes: 1,
                hash: "3e23e8160039594a33894f6564e1b1348bbd7a0088d42c4acb73eeaed59c009d",
                url: "",
            },
        ],
    };
    #[test]
    fn publish_only_a_verified_pair_and_retire_only_unmodified_files() {
        let temp = tempfile::tempdir().unwrap();
        let p = Paths {
            home: temp.path().join("home"),
            local: temp.path().join("local"),
        };
        let root = managed(&p, &FIXTURE);
        let stage = |a: &Asset, f: &mut File| {
            f.write_all(if a.name == "first" { b"a" } else { b"b" })
                .map_err(|e| e.to_string())
        };
        assert!(install_pair(&p, &FIXTURE, |_, f| f
            .write_all(b"a")
            .map_err(|e| e.to_string()))
        .is_err());
        assert!(!root.exists());
        assert!(!p.primary().exists());
        install_pair(&p, &FIXTURE, stage).unwrap();
        assert!(check(&root, &FIXTURE).is_ok());
        fs::write(root.join("mine"), b"keep").unwrap();
        assert!(remove_pair(&p, &FIXTURE).is_err());
        assert!(root.join("mine").exists());
        fs::remove_file(root.join("mine")).unwrap();
        p.save(&json!({"tts":"piper"}), None, false).unwrap();
        assert!(remove_pair(&p, &FIXTURE).is_err());
        p.save(
            &json!({"tts":"system","fallback_tts":" Piper "}),
            None,
            false,
        )
        .unwrap();
        assert!(remove_pair(&p, &FIXTURE).is_err());
        p.save(&json!({"fallback_tts":null}), None, false).unwrap();
        let in_use = io::guard(&root, false).unwrap().unwrap();
        assert!(remove_pair(&p, &FIXTURE).is_err());
        drop(in_use);
        remove_pair(&p, &FIXTURE).unwrap();
        assert!(!root.exists());
        assert!(p.primary().exists());
    }
}
