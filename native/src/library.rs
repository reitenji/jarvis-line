//! Native voice library. Only the two pinned packages are ever deletion targets.
//! An imported profile is a reference to a local pair, never a copied folder.
#[cfg(windows)]
use crate::windows::{load_config, models::pins::VOICES, runtime::test_speech, store::Paths};
#[cfg(unix)]
use crate::{management::load_config, voice_setup::assets::VOICES, worker::test_speech};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};
type R<T> = Result<T, String>;

fn home() -> R<PathBuf> {
    #[cfg(unix)]
    return crate::voice_setup::disk::home().map_err(err);
    #[cfg(windows)]
    return crate::windows::profile_home();
}
fn raw_config() -> R<Value> {
    #[cfg(unix)]
    return crate::management::stored_config();
    #[cfg(windows)]
    return Ok(Paths::load()?.raw()?.0);
}
fn save(before: &Value, after: &Value) -> R<()> {
    if after["voice_library"].to_string().len() > 32768 {
        return Err("Voice library is full. Unlink unused voices first.".into());
    }
    #[cfg(unix)]
    return crate::management::save_library(before, after);
    #[cfg(windows)]
    return Paths::load()?.save(after, Some(before), false).map(drop);
}
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn file(p: &Path) -> R<File> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let f = crate::voice_setup::disk::source(p).map_err(err)?;
        if f.metadata().map_err(err)?.mode() & 0o022 != 0 {
            return Err("Model files must not be writable by others.".into());
        }
        Ok(f)
    }
    #[cfg(windows)]
    crate::windows::io::source(p)?.ok_or("Missing model file.".into())
}
fn path(v: &Value) -> R<PathBuf> {
    let s = v
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 2048 && !s.chars().any(char::is_control))
        .ok_or("Choose a local model file.")?;
    let p = if let Some(name) = s.strip_prefix("~/") {
        home()?.join(name)
    } else {
        PathBuf::from(s)
    };
    if !p.is_absolute() || p.components().any(|c| c == std::path::Component::ParentDir) {
        return Err("Choose an absolute local model path.".into());
    }
    Ok(p)
}
fn pair(item: &Value) -> R<[PathBuf; 2]> {
    let model = path(&item["model"])?;
    if model.extension().is_none_or(|s| s != "onnx") {
        return Err("Choose an ONNX model.".into());
    }
    let second = match item["engine"].as_str() {
        Some("piper") => model.with_extension("onnx.json"),
        Some("kokoro") => path(&item["bank"])?,
        _ => return Err("Unsupported model type.".into()),
    };
    if item["engine"] == "kokoro" && second.extension().is_none_or(|s| s != "bin") {
        return Err("Choose a Kokoro .bin voice bank.".into());
    }
    Ok([model, second])
}
fn key(paths: &[PathBuf; 2]) -> String {
    hex::encode(Sha256::digest(json!(paths).to_string()))[..24].to_string()
}
fn check_files(item: &Value) -> R<[File; 2]> {
    let paths = pair(item)?;
    let files = [file(&paths[0])?, file(&paths[1])?];
    let limits = [
        1024 * 1024 * 1024,
        if item["engine"] == "piper" {
            1024 * 1024
        } else {
            256 * 1024 * 1024
        },
    ];
    for (f, max) in files.iter().zip(limits) {
        if !(1..=max).contains(&f.metadata().map_err(err)?.len()) {
            return Err("Empty or oversized model file.".into());
        }
    }
    Ok(files)
}
fn language(code: &str) -> R<&'static str> {
    match code.split(['-', '_']).next().unwrap_or_default() {
        "en" => Ok("English"),
        "tr" => Ok("Turkish"),
        "de" => Ok("German"),
        "fr" => Ok("French"),
        "es" => Ok("Spanish"),
        "it" => Ok("Italian"),
        "pt" => Ok("Portuguese"),
        "ja" => Ok("Japanese"),
        "zh" | "cmn" => Ok("Chinese"),
        "nl" => Ok("Dutch"),
        "pl" => Ok("Polish"),
        "ru" => Ok("Russian"),
        _ => Err("Unsupported voice language.".into()),
    }
}
fn choices(item: &Value) -> R<Value> {
    let [_, second] = check_files(item)?;
    if item["engine"] == "piper" {
        let meta: Value = serde_json::from_reader(second.take(1024 * 1024))
            .map_err(|_| "Invalid Piper .onnx.json file.")?;
        if meta["phoneme_type"] != "espeak" || meta["num_speakers"] != 1 {
            return Err("Choose a single-speaker eSpeak Piper model.".into());
        }
        let lang = language(meta["espeak"]["voice"].as_str().unwrap_or_default())?;
        return Ok(
            json!({"language":lang,"piper_length_scale":[0.8,0.9,1.0,1.1,1.2,1.25,1.3,1.4,1.5]}),
        );
    }
    let bank = zip::ZipArchive::new(second).map_err(|_| "Invalid Kokoro voice bank.")?;
    let mut voices: Vec<_> = bank
        .file_names()
        .filter_map(|s| s.ok()?.strip_suffix(".npy").map(str::to_owned))
        .filter(|s| {
            !s.is_empty()
                && s.len() < 65
                && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        })
        .take(256)
        .collect();
    if voices.is_empty() {
        return Err("The bank has no supported voices.".into());
    }
    voices.sort_unstable();
    if voices.iter().any(|v| v == "bm_george") && voices.iter().any(|v| v == "bm_lewis") {
        voices.insert(0, "bm_george:70,bm_lewis:30".into());
    }
    Ok(
        json!({"voice":voices,"lang":["en-gb","en-us","fr-fr","it","ja","cmn"],"speed":[0.9,1.0,1.08,1.2,1.3]}),
    )
}
// Only a profile registered by the library can replace the guided English
// package in the availability display. Do not run inference during inspection.
pub(crate) fn profile_matches(cfg: &Value, id: &str, spoken: &str) -> bool {
    if cfg["tts"] != id || !matches!(id, "piper" | "kokoro") {
        return false;
    }
    let Ok(model) = path(
        &cfg[if id == "piper" {
            "piper_model_path"
        } else {
            "model_path"
        }],
    ) else {
        return false;
    };
    let Ok(paths) = pair(&json!({"engine":id,"model":model,"bank":cfg["voices_path"]})) else {
        return false;
    };
    let entry = &cfg["voice_library"][key(&paths)];
    if entry["engine"] != id || pair(entry).ok().as_ref() != Some(&paths) {
        return false;
    }
    if id == "piper" {
        choices(entry).is_ok_and(|o| {
            o["language"]
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case(spoken))
        })
    } else {
        language(cfg["lang"].as_str().unwrap_or_default())
            .is_ok_and(|s| s.eq_ignore_ascii_case(spoken))
    }
}
#[cfg(windows)]
pub(crate) fn linked_files(cfg: &Value, id: &str, paths: &[PathBuf]) -> bool {
    let [model, bank] = paths else {
        return false;
    };
    let pair_paths = [model.clone(), bank.clone()];
    let stored = &cfg["voice_library"][key(&pair_paths)];
    let Ok(root) = home().and_then(|h| jarvis_line_native::voices::managed_voices_root(&h)) else {
        return false;
    };
    stored["engine"] == id
        && pair(stored).ok().as_ref() == Some(&pair_paths)
        && check_files(stored).is_ok()
        && paths.iter().all(|p| !inside(p, &root))
}
fn inside(p: &Path, root: &Path) -> bool {
    p.starts_with(root)
        || root
            .canonicalize()
            .is_ok_and(|r| p.canonicalize().is_ok_and(|v| v.starts_with(r)))
}
fn engine_paths(cfg: &Value, id: &str, managed: &[PathBuf; 2]) -> [PathBuf; 2] {
    let mut paths = managed.clone();
    if id == "piper" {
        if let Ok(p) = path(&cfg["piper_model_path"]) {
            return [p.clone(), p.with_extension("onnx.json")];
        }
        if cfg["piper_managed"] == false
            || (cfg!(target_os = "macos") && cfg["piper_managed"] != true && cfg["tts"] == "piper")
        {
            if let Ok(h) = home() {
                for p in &mut paths {
                    *p = h
                        .join(".jarvis-line/tts/piper-models")
                        .join(p.file_name().unwrap());
                }
            }
        }
    } else {
        for (p, k) in paths.iter_mut().zip(["model_path", "voices_path"]) {
            if let Ok(s) = path(&cfg[k]) {
                *p = s;
            }
        }
    }
    paths
}
fn settings(cfg: &Value, id: &str) -> Value {
    if id == "piper" {
        json!({"piper_length_scale":cfg["piper_length_scale"].as_f64().unwrap_or(1.25)})
    } else {
        json!({"voice":cfg["voice"].as_str().unwrap_or("bm_george:70,bm_lewis:30"),"lang":cfg["lang"].as_str().unwrap_or("en-gb"),"speed":cfg["speed"].as_f64().unwrap_or(1.08)})
    }
}
pub(crate) fn referenced(cfg: &Value, id: &str, model: &Path) -> bool {
    ["codex_piper_model", "claude_piper_model"].iter().any(|k| {
        path(&cfg[*k]).is_ok_and(|p| {
            p == model
                || (id == "piper"
                    && p.canonicalize()
                        .is_ok_and(|p| Some(p) == model.canonicalize().ok()))
        })
    })
}
fn descriptor(engine: &str, paths: &[PathBuf; 2]) -> Value {
    json!({"engine":engine,"model":paths[0],"bank":paths[1]})
}
fn inventory(cfg: &Value) -> R<Value> {
    let root = jarvis_line_native::voices::managed_voices_root(&home()?)?;
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    let mut bytes = 0;
    for v in &VOICES {
        let id = v.id;
        let dir = root.join(v.label);
        let managed = [0, 1].map(|i| dir.join("models").join(v.assets[i].name));
        let configured = engine_paths(cfg, id, &managed);
        #[cfg(unix)]
        let state = crate::voice_setup::maintenance::inventory(v, cfg);
        #[cfg(windows)]
        let state = crate::windows::models::library_row(&Paths::load()?, id, cfg)?;
        let mut candidates = vec![managed.clone()];
        if configured != managed && (file(&configured[0]).is_ok() || file(&configured[1]).is_ok()) {
            candidates.push(configured.clone());
        }
        for entry in cfg["voice_library"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(_, p)| p)
            .filter(|p| p["engine"] == id)
        {
            let pair = pair(entry)?;
            if !candidates.contains(&pair) {
                candidates.push(pair);
            }
        }
        for paths in candidates {
            let builtin = paths == managed;
            let uid = key(&paths);
            let stored = &cfg["voice_library"][&uid];
            let mut row = descriptor(id, &paths);
            let selected = paths == configured;
            let active = selected && cfg["tts"] == id;
            let fallback = selected && cfg["fallback_tts"] == id;
            let assigned = referenced(cfg, id, &paths[0]);
            let in_use = active || fallback || assigned;
            let installed = !builtin || state["installed"] == true;
            let size = paths
                .iter()
                .filter_map(|p| Some((p, file(p).ok()?.metadata().ok()?.len())))
                .map(|(p, len)| {
                    if seen.insert(p.clone()) {
                        bytes += len;
                    }
                    len
                })
                .sum::<u64>();
            let valid = installed
                && check_files(&row).is_ok()
                && (!builtin
                    || paths.iter().zip(v.assets).all(|(p, a)| {
                        file(p)
                            .and_then(|f| f.metadata().map_err(err))
                            .is_ok_and(|m| m.len() == a.bytes)
                    }));
            let profile = if selected {
                settings(cfg, id)
            } else if stored["profile"].is_object() {
                stored["profile"].clone()
            } else {
                settings(&Value::Null, id)
            };
            let lang = if id == "piper" {
                if !builtin {
                    choices(&row)
                        .ok()
                        .and_then(|o| o["language"].as_str().map(String::from))
                        .unwrap_or_default()
                } else {
                    "English".to_owned()
                }
            } else {
                language(profile["lang"].as_str().unwrap_or_default())
                    .unwrap_or("Unknown")
                    .into()
            };
            let title = if builtin {
                if id == "piper" {
                    "Vishal · High"
                } else {
                    "Kokoro v1.0"
                }
            } else {
                paths[0]
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or(v.label)
            };
            row.as_object_mut().unwrap().extend(json!({
                "id":uid,"name":title,"managed":builtin,"language":lang,"active":active,"fallback":fallback,"assigned":assigned,
                "installed":installed,"ready":valid,"selected":selected,"size":size,"download_bytes":v.assets.iter().map(|a|a.bytes).sum::<u64>(),
                "removable":!in_use && (!builtin || state["removable"]==true),
                "installable":builtin && !installed && (state["installable"]==true||state["detail"]=="No app-managed installation."),
                "profile":profile
            }).as_object().unwrap().clone());
            items.push(row);
        }
    }
    items.sort_by_key(|i| (i["active"] != true, i["installed"] != true));
    Ok(json!({"items":items,"bytes":bytes}))
}
fn remember(cfg: &mut Value, row: &Value) -> R<()> {
    let id = row["id"].as_str().ok_or("Missing model identifier.")?;
    let mut data = descriptor(row["engine"].as_str().unwrap(), &pair(row)?);
    data["profile"] = row["profile"].clone();
    cfg["voice_library"][id] = data;
    Ok(())
}

fn prepare(row: &Value, profile: &Value) -> R<Value> {
    let options = choices(row)?;
    let id = row["engine"].as_str().unwrap();
    let mut patch = json!({"tts":id});
    for field in if id == "piper" {
        &["piper_length_scale"][..]
    } else {
        &["voice", "lang", "speed"][..]
    } {
        let value = &profile[*field];
        if value.is_null()
            || (!options[*field]
                .as_array()
                .is_some_and(|a| a.contains(value))
                && value != &row["profile"][*field])
        {
            return Err(format!("Unsupported {field}."));
        }
        patch[*field] = value.clone();
    }
    if id == "piper" {
        patch["line_language"] = options["language"].clone();
        patch["piper_model_path"] = row["model"].clone();
        patch["piper_managed"] = row["managed"].clone();
    } else {
        patch["line_language"] =
            language(profile["lang"].as_str().ok_or("Select a pronunciation.")?)?.into();
        patch["model_path"] = row["model"].clone();
        patch["voices_path"] = row["bank"].clone();
    }
    Ok(patch)
}

fn probe(row: &Value, patch: &Value, cfg: &Value, play: bool) -> R<()> {
    if row["managed"] == true {
        let paths = pair(row)?;
        #[cfg(unix)]
        {
            use crate::voice_setup::assets::{verify_paths, voice};
            verify_paths(voice(row["engine"].as_str().unwrap()).map_err(err)?, &paths)
                .map_err(err)?;
        }
        #[cfg(windows)]
        crate::windows::models::verify_pair(row["engine"].as_str().unwrap(), &paths)?;
    }
    let mut test = cfg.clone();
    test.as_object_mut()
        .unwrap()
        .extend(patch.as_object().unwrap().clone());
    test["fallback_tts"] = Value::Null;
    test["warm_tts"] = false.into();
    test["delete_after_play"] = true.into();
    let line = match test["line_language"].as_str() {
        Some("Turkish") => "Yeni ses kullanıma hazır.",
        Some("French") => "Votre nouvelle voix est prête.",
        Some("Italian") => "La nuova voce è pronta.",
        Some("Spanish") => "La nueva voz está lista.",
        Some("German") => "Die neue Stimme ist bereit.",
        Some("Portuguese") => "A nova voz está pronta.",
        Some("Japanese") => "音声の準備ができました。",
        Some("Chinese") => "语音已就绪。",
        Some("Polish") => "Nowy głos jest gotowy.",
        Some("Dutch") => "De nieuwe stem is klaar.",
        Some("Russian") => "Новый голос готов.",
        _ => "The new voice is ready.",
    };
    if play {
        test_speech(&test, line)
    } else {
        jarvis_line_native::voices::synthesize_wav(&test, line).map(drop)
    }
}
fn request(input: Value) -> R<Value> {
    let before = raw_config()?;
    let cfg = load_config()?;
    if cfg
        .get("voice_library")
        .is_some_and(|v| !v.is_object() || v.to_string().len() > 32768)
    {
        return Err("Invalid voice library.".into());
    }
    let mut after = before.clone();
    let op = input["op"].as_str().ok_or("Choose a library action.")?;
    let list = inventory(&cfg)?;
    let items = list["items"].as_array().unwrap();
    if op == "list" {
        return Ok(list);
    }
    if op == "import" {
        let paths = pair(&input)?;
        let root = jarvis_line_native::voices::managed_voices_root(&home()?)?;
        if paths.iter().any(|p| inside(p, &root)) {
            return Err("Choose files outside the managed library.".into());
        }
        let uid = key(&paths);
        if items.iter().any(|r| r["id"] == uid) {
            return Err("This model is already in the library.".into());
        }
        let options = choices(&input)?;
        let engine = input["engine"].as_str().unwrap();
        let mut row = descriptor(engine, &paths);
        row["id"] = uid.into();
        row["profile"] = settings(&Value::Null, engine);
        if engine == "kokoro" {
            row["profile"]["voice"] = options["voice"][0].clone();
        }
        let patch = prepare(&row, &row["profile"])?;
        probe(&row, &patch, &cfg, false)?;
        remember(&mut after, &row)?;
        save(&before, &after)?;
        return Ok(json!({"message":"Model checked and linked. Your active voice is unchanged."}));
    }
    let mut row = items
        .iter()
        .find(|r| r["id"] == input["id"] && r["installed"] == true)
        .ok_or("This model is no longer installed. Refresh the library.")?
        .clone();
    let engine = row["engine"].as_str().unwrap().to_owned();
    if op == "forget" {
        if row["managed"] == true || row["removable"] != true {
            return Err("Switch away from this model first.".into());
        }
        if let Some(profiles) = after["voice_library"].as_object_mut() {
            profiles.remove(row["id"].as_str().unwrap());
        }
        if row["selected"] == true {
            for k in if engine == "piper" {
                &["piper_model_path", "piper_managed", "piper_length_scale"][..]
            } else {
                &["model_path", "voices_path", "voice", "lang", "speed"][..]
            } {
                after.as_object_mut().unwrap().remove(*k);
            }
        }
        save(&before, &after)?;
        return Ok(json!({"message":"Unlinked. The original files were not changed."}));
    }
    if op == "options" {
        return Ok(json!({"row":row,"options":choices(&row).ok()}));
    }
    if !matches!(op, "activate" | "settings" | "verify" | "preview") {
        return Err("Unknown library action.".into());
    }
    if input.get("before").is_some_and(|p| p != &row["profile"]) {
        return Err("Profile changed. Refresh before saving.".into());
    }
    let patch = prepare(&row, input.get("profile").unwrap_or(&row["profile"]))?;
    probe(&row, &patch, &cfg, op == "preview")?;
    if op == "preview" || op == "verify" {
        return Ok(
            json!({"message":if op=="preview"{"Preview complete."}else{"Model files and synthesis verified."}}),
        );
    }
    if op == "activate" && cfg["fallback_tts"] == engine && row["active"] != true {
        return Err("Change the fallback before making it the primary engine.".into());
    }
    for old in items
        .iter()
        .filter(|r| r["selected"] == true && r["engine"] == engine && r["installed"] == true)
    {
        remember(&mut after, old)?;
    }
    row["profile"] = settings(&patch, &engine);
    remember(&mut after, &row)?;
    if op == "activate" || row["active"] == true {
        #[cfg(unix)]
        crate::legacy_voice::apply(&home()?, &mut after);
        after
            .as_object_mut()
            .unwrap()
            .extend(patch.as_object().unwrap().clone());
    } else if row["selected"] == true {
        after
            .as_object_mut()
            .unwrap()
            .extend(row["profile"].as_object().unwrap().clone());
    }
    save(&before, &after)?;
    Ok(
        json!({"message":if after["line_language"]!=cfg["line_language"]&&after["line_language"].is_string(){"Voice updated. Match the language in your assistant instructions."}else{"Voice profile saved."}}),
    )
}
pub fn run() -> R<()> {
    let mut buf = Vec::new();
    std::io::stdin()
        .take(65537)
        .read_to_end(&mut buf)
        .map_err(err)?;
    if buf.len() > 65536 {
        return Err("Library request too large.".into());
    }
    println!("{}", request(serde_json::from_slice(&buf).map_err(err)?)?);
    Ok(())
}
