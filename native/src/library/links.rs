//! A link names a particular pair of paths. Moving a link is an explicit
//! operation that may only change paths for the same verified content.
use super::*;

pub fn selected(cfg: &Value, engine: &str) -> Option<[PathBuf; 2]> {
    let field = match engine {
        "piper" => "piper_model_path",
        "kokoro" => "model_path",
        _ => return None,
    };
    pair(&json!({"engine":engine,"model":cfg[field],"bank":cfg["voices_path"]})).ok()
}

fn matches(cfg: &Value, engine: &str, files: &[PathBuf; 2]) -> bool {
    selected(cfg, engine).as_ref() == Some(files)
}
pub fn assigned(cfg: &Value, engine: &str, files: &[PathBuf; 2]) -> bool {
    (engine == "piper"
        && ["codex_piper_model", "claude_piper_model"]
            .iter()
            .any(|f| path(&cfg[*f]).as_ref() == Ok(&files[0])))
        || cfg["speech_profiles"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|entry| matches(&entry["voice"], engine, files))
}
// Removing a copy deletes both files. A partial or mixed reference still
// protects them. Forgetting a read-only link only affects that exact pair.
pub fn shares_file(voice: &Value, files: &[PathBuf; 2]) -> bool {
    ["model_path", "voices_path", "piper_model_path"]
        .iter()
        .filter_map(|field| path(&voice[*field]).ok())
        .any(|p| {
            files.iter().any(|q| {
                p == *q
                    || p.canonicalize()
                        .is_ok_and(|a| q.canonicalize().is_ok_and(|b| b == a))
            })
        })
}
pub fn protects_files(cfg: &Value, engine: &str, files: &[PathBuf; 2]) -> bool {
    let uses = |name: &str| cfg["tts"] == name || cfg["fallback_tts"] == name;
    (uses(engine) && shares_file(cfg, files))
        || cfg["speech_profiles"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|p| shares_file(&p["voice"], files))
        || cfg["voice_library"]
            .as_object()
            .into_iter()
            .flatten()
            .any(|(id, r)| {
                *id != key(files)
                    && ["model", "bank"]
                        .iter()
                        .any(|f| path(&r[*f]).is_ok_and(|p| files.contains(&p)))
            })
        || (uses("command")
            && files[0].parent().is_some_and(|dir| {
                let directory = dir.to_string_lossy().replace('\\', "/").to_lowercase();
                ["command", "command_cwd", "command_env"].iter().any(|f| {
                    cfg[*f]
                        .to_string()
                        .replace("\\\\", "/")
                        .to_lowercase()
                        .contains(&directory)
                })
            }))
}
pub fn saved(dirs: &crate::location::Dirs) -> R<Value> {
    use crate::location::Area;
    if let Some(d) = dirs.open(Area::Config, false)? {
        #[cfg(unix)]
        let raw = crate::management::storage::checked_snapshot(&d.dir, "profiles.json")?.0;
        #[cfg(windows)]
        let raw = d.read("profiles.json")?;
        if let Some(raw) = raw {
            return jarvis_line_native::paths::settings_object(&raw);
        }
    }
    if dirs.switch()?.is_none() {
        if let Some(d) = dirs.open(Area::Legacy, false)? {
            if let Some(data) = d.json("jarvis_line_profiles.json")? {
                return Ok(data);
            }
        }
    }
    Ok(json!({}))
}
pub fn saved_uses(
    saved: &R<Value>,
    engine: &str,
    files: &[PathBuf; 2],
    deletes_files: bool,
) -> bool {
    let Ok(data) = saved else { return true };
    data.as_object().is_none_or(|profiles| {
        profiles.values().any(|p| {
            !p.is_object()
                || matches(p, engine, files)
                || assigned(p, engine, files)
                || (deletes_files && (shares_file(p, files) || protects_files(p, engine, files)))
        })
    })
}

fn redirect(cfg: &mut Value, engine: &str, old: &[PathBuf; 2], new: &Value) {
    let replace = |v: &mut Value| {
        if matches(v, engine, old) {
            if engine == "piper" {
                v["piper_model_path"] = new["model"].clone()
            } else {
                v["model_path"] = new["model"].clone();
                v["voices_path"] = new["bank"].clone()
            }
        }
    };
    replace(cfg);
    if engine == "piper" {
        for field in ["codex_piper_model", "claude_piper_model"] {
            if path(&cfg[field]).as_ref() == Ok(&old[0]) {
                cfg[field] = new["model"].clone()
            }
        }
    }
    for entry in cfg["speech_profiles"].as_array_mut().into_iter().flatten() {
        if let Some(v) = entry.get_mut("voice") {
            replace(v)
        }
    }
}

pub fn register(input: &Value, op: &str, before: &Value, cfg: &Value, probe: Probe) -> R<Value> {
    let paths = pair(input)?;
    let root = jarvis_line_native::voices::managed_voices_root(&home()?)?;
    if paths.iter().any(|p| inside(p, &root)) {
        return Err("Choose files outside the managed library.".into());
    }
    let engine = input["engine"].as_str().unwrap();
    let mut row = descriptor(engine, &paths);
    let info = content::inspect(&row)?;
    let proof = info.proof(&row)?;
    if input.get("previous_proof").is_some_and(|p| *p != proof) {
        return Err(content::CHANGED.into());
    }
    let options = choices(&row)?;
    if op == "review" {
        info.confirm(&row)?;
        return Ok(json!({"proof":proof,"pair_id":info.key(),"bytes":info.size,"engine":engine}));
    }
    if (op != "import" || input.get("proof").is_some()) && input["proof"] != proof {
        return Err(content::CHANGED.into());
    }
    #[cfg(unix)]
    crate::management::storage::preflight(&home()?)?;
    #[cfg(windows)]
    Paths::load()?.preflight()?;
    let uid = key(&paths);
    row["id"] = uid.clone().into();
    row["origin"] = "linked".into();
    row["managed"] = false.into();
    row["content"] = info.data.clone();
    row["title"] = paths[0]
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(engine)
        .into();
    row["profile"] = settings(&Value::Null, engine);
    if engine == "kokoro" {
        row["profile"]["voice"] = options["voice"][0].clone();
    }
    row["language"] = if engine == "piper" {
        options["language"].clone()
    } else {
        "English".into()
    };
    if op == "copy" {
        return copies::copy(&row, &info, probe, cfg, before);
    }
    let mut after = before.clone();
    if op == "relink" {
        let old_id = input["id"].as_str().ok_or("Choose a linked voice.")?;
        let old = &before["voice_library"][old_id];
        if old["origin"] != "linked"
            || old["content"] != info.data
            || old["engine"] != engine
            || key(&pair(old)?) != old_id
        {
            return Err("Relink requires the same original voice and companion file.".into());
        }
        let old_paths = pair(old)?;
        if old_paths.iter().any(|p| inside(p, &root))
            || saved_uses(
                &saved(&crate::location::Dirs::current()?),
                engine,
                &old_paths,
                false,
            )
        {
            return Err("This link is protected by a saved profile or managed storage.".into());
        }
        row["profile"] = old["profile"].clone();
        after["voice_library"]
            .as_object_mut()
            .unwrap()
            .remove(old_id);
        redirect(&mut after, engine, &old_paths, &row);
    }
    // Keys preserve the original spelling. Match inventory's lexical path equality too.
    let library = &after["voice_library"];
    if !library[&uid].is_null()
        || library
            .as_object()
            .is_some_and(|items| items.values().any(|item| pair(item).as_ref() == Ok(&paths)))
    {
        return Err("This model is already linked.".into());
    }
    let patch = prepare(&row, &row["profile"])?;
    probe(&row, &patch, cfg, None)?;
    info.confirm(&row)?;
    remember(&mut after, &row)?;
    save(before, &after)?;
    Ok(
        json!({"id":uid,"message":if op=="relink"{"Link restored. Voice settings kept."}else{"Model checked and linked. Your active voice is unchanged."}}),
    )
}
