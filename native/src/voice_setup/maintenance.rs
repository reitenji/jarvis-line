use super::{assets::*, disk::*};
use rustix::fs::{self, AtFlags};
use serde_json::{json, Value};
use std::fs::File;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::process::Command;

fn restriction(v: &Voice, cfg: &Value) -> io::Result<Option<&'static str>> {
    let root = v.path()?;
    if crate::library::referenced(cfg, v.id, &root.join("models").join(v.assets[0].name)) {
        return Ok(Some(
            "Change the assistant voice before removing this download.",
        ));
    }
    let path = root.to_str().ok_or_else(|| bad("Non-UTF8 model path"))?;
    let rel = root
        .strip_prefix(home()?)
        .ok()
        .map(|p| format!("~/{}", p.display()));
    if cfg["tts"] == "command"
        && ["command", "command_env", "command_cwd"].iter().any(|k| {
            let s = cfg[*k].to_string();
            s.contains(path) || rel.as_ref().is_some_and(|r| s.contains(r))
        })
    {
        return Ok(Some(
            "The active custom command references this voice. Change it before removal.",
        ));
    }
    let referenced = if v.id == "piper" {
        cfg["piper_model_path"]
            .as_str()
            .map(|s| super::configured(s).is_ok_and(|p| p.starts_with(&root)))
            .unwrap_or(cfg["piper_managed"] == true)
    } else {
        ["model_path", "voices_path"].iter().any(|k| {
            cfg[*k]
                .as_str()
                .is_some_and(|p| super::configured(p).is_ok_and(|p| p.starts_with(&root)))
        })
    };
    if (cfg["tts"].as_str().unwrap_or("kokoro") == v.id || cfg["fallback_tts"] == v.id)
        && referenced
    {
        return Ok(Some("Switch to System before removing this active voice."));
    }
    Ok(None)
}
pub fn inventory(v: &Voice, cfg: &Value) -> Value {
    let mut row = json!({"id":v.id,"label":v.label,"path":v.path().ok(),"installed":false,"removable":false,"detail":"No app-managed installation."});
    let mut inspect = || -> io::Result<()> {
        let vs = voices(&support(false)?, false)?;
        let root = child(&vs, v.label.as_ref())?;
        marked(&root, v.label).map_err(|_| bad("Folder has no matching ownership marker"))?;
        row["installed"] = json!(true);
        let models = layout(&root, v)?;
        let legacy = keep_venv(&root)?;
        let reason = restriction(v, cfg)?;
        row["removable"] = json!(reason.is_none() && (!legacy || models.is_some()));
        row["detail"] = json!(reason.unwrap_or(if legacy {
            "Legacy environment retained; only verified models can be removed."
        } else {
            "App-managed voice files."
        }));
        Ok(())
    };
    match inspect() {
        Ok(()) => (),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => row["detail"] = json!(format!("Folder left untouched: {e}")),
    }
    row
}
fn idle(v: &Voice) -> io::Result<()> {
    let ps = Command::new("/bin/ps")
        .args([
            "-U",
            &unsafe { libc::geteuid() }.to_string(),
            "-ww",
            "-o",
            "command=",
        ])
        .output()?;
    if !ps.status.success() {
        return Err(bad("Cannot verify idle voice processes"));
    }
    let prefix = format!("{}/", v.path()?.display());
    if String::from_utf8_lossy(&ps.stdout)
        .lines()
        .any(|line| line.contains(&prefix))
    {
        return Err(bad(
            "App-managed voice is in use; retry after playback or installation",
        ));
    }
    Ok(())
}
fn keep_venv(root: &File) -> io::Result<bool> {
    Ok(match opt(child(root, "venv".as_ref()))? {
        Some(f) => names(&f)?.iter().any(|n| n != MARK),
        None => false,
    })
}
pub fn remove(v: &Voice, app: bool) -> Result<Vec<String>, String> {
    let inner = || -> io::Result<Vec<String>> {
        let support = match opt(support(false))? {
            Some(f) => f,
            None if app => return Ok(vec![]),
            _ => return Err(bad("No app-managed installation.")),
        };
        let vs = match opt(voices(&support, false))? {
            Some(f) => f,
            None if app => return Ok(vec![]),
            _ => return Err(bad("No app-managed installation.")),
        };
        let _voices_lock = exclusive(&vs)?;
        same(&support, "Voices".as_ref(), &vs)?;
        let root = match opt(child(&vs, v.label.as_ref())) {
            Err(e) if app => return Ok(vec![format!("{} left untouched: {e}", v.label)]),
            Err(e) => return Err(e),
            Ok(value) => match value {
                Some(f) => f,
                None if app => return Ok(vec![]),
                _ => return Err(bad("No app-managed installation.")),
            },
        };
        let _root_lock = exclusive(&root)?;
        if !app {
            if let Some(reason) = restriction(v, &crate::management::load_config().map_err(bad)?)? {
                return Err(bad(reason));
            }
        }
        let models = match layout(&root, v) {
            Err(e) if app => return Ok(vec![format!("{} left untouched: {e}", v.label)]),
            other => other?,
        };
        // Keep user-modified contents even if the filename still matches the manifest.
        if let Some(ref m) = models {
            if m.metadata()?.dev() != root.metadata()?.dev() {
                return Err(bad("Mounted model directory; left untouched"));
            }
            for s in v.assets {
                if let Some(f) = opt(regular(m, s.name.as_ref()))? {
                    verified(f, s)?;
                }
            }
        }
        idle(v)?;
        if root.metadata()?.dev() != vs.metadata()?.dev() {
            return Err(bad("Mounted voice directory; left untouched"));
        }
        let keep = keep_venv(&root)?;
        if keep && models.is_none() {
            return Ok(vec![format!("Preserved {} legacy environment.", v.label)]);
        }
        let cfg = crate::management::load_config().map_err(bad)?;
        let mut result = vec![];
        if let Some(reason) = restriction(v, &cfg)? {
            let pair = v.files(&v.path()?.join("models"));
            let fully_owned = if v.id == "piper" {
                cfg["piper_model_path"]
                    .as_str()
                    .map(|p| super::configured(p).is_ok_and(|p| p == pair[0]))
                    .unwrap_or(cfg["piper_managed"] == true)
            } else {
                cfg["model_path"].as_str() == pair[0].to_str()
                    && cfg["voices_path"].as_str() == pair[1].to_str()
            };
            if !app || cfg["tts"] != v.id || cfg["fallback_tts"] == v.id || !fully_owned {
                return Err(bad(reason));
            }
            crate::management::patch_config(&json!({"tts":"system"})).map_err(bad)?;
            result.push("Switched to System.".into());
        }
        if let Some(reason) = restriction(v, &crate::management::load_config().map_err(bad)?)? {
            return Err(bad(reason));
        }
        same(&vs, v.label.as_ref(), &root)?;
        if let Some(m) = models {
            purge_models(&root, "models", &m, v)?;
        }
        // A legacy directory marker does not prove ownership of files the user
        // subsequently added inside the venv. Never recursively delete those.
        if keep {
            result.push(format!(
                "Removed {} models; preserved legacy environment.",
                v.label
            ));
            return Ok(result);
        }
        if let Some(venv) = opt(child(&root, "venv".as_ref()))? {
            marked(&venv, &format!("{}/venv", v.id))?;
            same(&root, "venv".as_ref(), &venv)?;
            if venv.metadata()?.dev() != root.metadata()?.dev() {
                return Err(bad("Mounted legacy environment"));
            }
            fs::unlinkat(&venv, MARK, AtFlags::empty())?;
            fs::unlinkat(&root, "venv", AtFlags::REMOVEDIR)?;
        }
        if names(&root)? != [std::ffi::OsString::from(MARK)] {
            return Err(bad("Unexpected voice contents; left untouched"));
        }
        fs::unlinkat(&root, MARK, AtFlags::empty())?;
        same(&vs, v.label.as_ref(), &root)?;
        fs::unlinkat(&vs, v.label, AtFlags::REMOVEDIR)?;
        if names(&vs)? == [std::ffi::OsString::from(MARK)] && marked(&vs, "Voices").is_ok() {
            same(&support, "Voices".as_ref(), &vs)?;
            fs::unlinkat(&vs, MARK, AtFlags::empty())?;
            fs::unlinkat(&support, "Voices", AtFlags::REMOVEDIR)?;
        }
        result.push(format!("Removed {}.", v.label));
        Ok(result)
    };
    inner().map_err(|e| e.to_string())
}
