//! Official downloads, read-only links and explicitly copied private pairs.
mod content;
mod copies;
mod links;
#[cfg(unix)]
mod previous;
use crate::speech_profiles::model_language as language;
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
fn piper_options(meta: &Value) -> R<Value> {
    if meta["phoneme_type"] != "espeak" || meta["num_speakers"] != 1 {
        return Err("Choose a single-speaker eSpeak Piper model.".into());
    }
    let code = meta["espeak"]["voice"]
        .as_str()
        .filter(|tag| jarvis_line_native::voices::valid_espeak_tag(tag))
        .ok_or("Invalid eSpeak language tag.")?;
    // The bundled eSpeak dictionary supports more tags than we can label.
    Ok(
        json!({"language":language(code).ok(),"piper_length_scale":[0.8,0.9,1.0,1.1,1.2,1.25,1.3,1.4,1.5]}),
    )
}
fn choices(item: &Value) -> R<Value> {
    let [_, second] = check_files(item)?;
    if item["engine"] == "piper" {
        let meta: Value = serde_json::from_reader(second.take(1024 * 1024))
            .map_err(|_| "Invalid Piper .onnx.json file.")?;
        return piper_options(&meta);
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
    if !linked_files(cfg, id, &paths) {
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
pub(crate) fn linked_files(cfg: &Value, id: &str, paths: &[PathBuf]) -> bool {
    let [model, bank] = paths else {
        return false;
    };
    let pair_paths = [model.clone(), bank.clone()];
    let stored = &cfg["voice_library"][key(&pair_paths)];
    let Ok(root) = home().and_then(|h| jarvis_line_native::voices::managed_voices_root(&h)) else {
        return false;
    };
    let row = descriptor(id, &pair_paths);
    (stored["origin"] == "copy" || paths.iter().all(|p| !inside(p, &root)))
        && content::linked(&row, stored).is_ok()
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
// Profiles capture choices. Only the current settings can authorize a copy.
pub(crate) fn profile_settings(mut profile: Value, current: &Value) -> Value {
    if let Some(catalog) = current.get("voice_library") {
        profile["voice_library"] = catalog.clone()
    } else if let Some(v) = profile.as_object_mut() {
        v.remove("voice_library");
    }
    profile
}
#[cfg(windows)]
pub(crate) fn has_personal_models(cfg: &Value, voices: &Path) -> bool {
    [
        "speech_profiles",
        "voice_library",
        "codex_piper_model",
        "claude_piper_model",
    ]
    .iter()
    .any(|field| {
        cfg.get(field)
            .is_some_and(|v| !v.is_null() && v != "" && v != &json!([]) && v != &json!({}))
    }) || ["model_path", "voices_path", "piper_model_path"]
        .iter()
        .filter_map(|field| cfg[*field].as_str().filter(|s| !s.is_empty()))
        .any(|s| {
            !VOICES.iter().any(|v| {
                v.assets.iter().any(|asset| {
                    Path::new(s) == voices.join(v.label).join("models").join(asset.name)
                })
            })
        })
}
pub(crate) fn referenced(
    dirs: &crate::location::Dirs,
    cfg: &Value,
    id: &str,
    model: &Path,
) -> bool {
    let field = if id == "piper" {
        "piper_model_path"
    } else {
        "model_path"
    };
    if let Some(v) = VOICES.iter().find(|v| v.id == id) {
        if let Some(parent) = model.parent() {
            let files = [model.to_owned(), parent.join(v.assets[1].name)];
            if links::saved_uses(&links::saved(dirs), id, &files, true)
                || links::protects_files(cfg, id, &files)
            {
                return true;
            }
        }
    }
    let profiles = cfg["speech_profiles"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|p| &p["voice"][field]);
    [&cfg["codex_piper_model"], &cfg["claude_piper_model"]]
        .into_iter()
        .chain(profiles)
        .any(|v| {
            path(v).is_ok_and(|p| {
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
    let saved = links::saved(&crate::location::Dirs::current()?);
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
            for field in ["content", "owner", "title", "language"] {
                if let Some(value) = stored.get(field) {
                    row[field] = value.clone()
                }
            }
            row["origin"] = if builtin {
                "official"
            } else if stored["origin"] == "copy" {
                "copy"
            } else {
                "linked"
            }
            .into();
            let physical = builtin || row["origin"] == "copy";
            let assigned = links::assigned(cfg, id, &paths)
                || links::saved_uses(&saved, id, &paths, physical)
                || (physical && links::protects_files(cfg, id, &paths) && !active && !fallback);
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
            let mut pair_id = stored["content"]["pair_id"].clone();
            let status = if !installed {
                "not_installed"
            } else if !builtin && row["origin"] != "copy" && paths.iter().any(|p| inside(p, &root))
            {
                "incompatible"
            } else if !builtin && !stored["origin"].is_null() && stored["content"].is_null() {
                "changed"
            } else {
                match content::validate(&row) {
                    Err(e) if e == content::UNAVAILABLE => "unavailable",
                    Err(_) => "changed",
                    Ok(info)
                        if builtin
                            && v.assets
                                .iter()
                                .enumerate()
                                .any(|(i, a)| info.data["files"][i]["sha256"] != a.hash) =>
                    {
                        "changed"
                    }
                    Ok(_) if !builtin && choices(&row).is_err() => "incompatible",
                    Ok(info) => {
                        if builtin {
                            pair_id = info.key().into();
                        }
                        "ready"
                    }
                }
            };
            let valid = status == "ready";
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
                        .or_else(|| stored["language"].as_str().map(String::from))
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
                stored["title"]
                    .as_str()
                    .or_else(|| paths[0].file_stem().and_then(|s| s.to_str()))
                    .unwrap_or(v.label)
            };
            let owned_copy = row["origin"] == "copy";
            row.as_object_mut().unwrap().extend(json!({
                "status":status,"pair_id":pair_id,
                "id":uid,"name":title,"managed":builtin,"language":lang,"active":active,"fallback":fallback,"assigned":assigned,
                "installed":installed,"ready":valid,"selected":selected,"size":size,"download_bytes":v.assets.iter().map(|a|a.bytes).sum::<u64>(),
                "removable":!in_use && (!owned_copy || valid) && (!builtin || state["removable"]==true),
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
    for field in ["profile", "content", "owner", "title", "language", "origin"] {
        if let Some(value) = row.get(field) {
            data[field] = value.clone()
        }
    }
    if data["origin"] == "linked" && data["content"].is_null() {
        if row["ready"] == true {
            data["content"] = content::inspect(row)?.data
        } else {
            data.as_object_mut().unwrap().remove("origin");
        }
    }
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
        if options["language"].is_string() {
            patch["line_language"] = options["language"].clone();
        }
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

// Resolve against the previously trusted library, never paths introduced by the plan.
pub(crate) fn setup_model(cfg: &Value, voice: &Value, install: bool) -> R<Value> {
    let list = inventory(cfg)?;
    list["items"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|row| {
            row["engine"] == voice["tts"]
                && (if install {
                    row["managed"] == true
                } else {
                    row["ready"] == true
                })
                && (if voice["tts"] == "piper" {
                    row["model"] == voice["piper_model_path"]
                        && row["managed"] == voice["piper_managed"]
                } else {
                    row["model"] == voice["model_path"] && row["bank"] == voice["voices_path"]
                })
        })
        .cloned()
        .ok_or_else(|| "Choose an available model or link its files in Voice Library.".into())
}

pub(crate) fn check_setup_model(cfg: &Value, row: &Value, voice: &Value) -> R<()> {
    probe(row, &prepare(row, voice)?, cfg, None)
}

fn probe(row: &Value, patch: &Value, cfg: &Value, sample: Option<&str>) -> R<()> {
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
    if row["managed"] != true {
        content::validate(row)?;
    }
    let mut test = cfg.clone();
    test.as_object_mut()
        .unwrap()
        .extend(patch.as_object().unwrap().clone());
    test["fallback_tts"] = Value::Null;
    test["warm_tts"] = false.into();
    test["delete_after_play"] = true.into();
    if let Some(line) = sample {
        test_speech(&test, line)
    } else {
        let line =
            crate::speech_profiles::sample(test["line_language"].as_str().unwrap_or_default());
        jarvis_line_native::voices::synthesize_wav(&test, line).map(drop)
    }
}
fn preview_config(mut cfg: Value, input: &Value) -> R<Value> {
    let voice = &input["voice"];
    let lang = input["language"]
        .as_str()
        .ok_or("Missing spoken language.")?;
    if !crate::speech_profiles::voice_valid(voice) || !crate::speech_profiles::valid_language(lang)
    {
        return Err("Choose a valid voice and language.".into());
    }
    if let Some(boost) = input.get("voice_boost") {
        if !crate::speech_profiles::valid_boost(boost) {
            return Err("Invalid voice boost.".into());
        }
        cfg["voice_boost"] = boost.clone();
    }
    if let Some(level) = input.get("volume_percent").filter(|v| !v.is_null()) {
        let percent = level
            .as_u64()
            .filter(|v| *v <= 100)
            .ok_or("Invalid preview volume.")?;
        cfg["volume"] = (percent as f64 / 100.).into();
    }
    cfg.as_object_mut()
        .unwrap()
        .extend(voice.as_object().unwrap().clone());
    cfg["line_language"] = lang.into();
    cfg["fallback_tts"] = Value::Null;
    Ok(cfg)
}

#[test]
fn unlisted_piper_languages_still_allow_a_synthesis_check() {
    let options = |lang: &str| {
        piper_options(&json!({"phoneme_type":"espeak","num_speakers":1,"espeak":{"voice":lang}}))
    };
    assert!(options("sv").unwrap()["language"].is_null());
    assert_eq!(options("en-us").unwrap()["language"], "English");
    assert!(options("").is_err());
    assert!(options("../file").is_err());
    assert!(piper_options(
        &json!({"phoneme_type":"espeak","num_speakers":2,"espeak":{"voice":"sv"}})
    )
    .is_err());
}

#[test]
fn draft_voice_preview_only_uses_the_chosen_voice_language_and_volume() {
    let saved = json!({"tts":"command","system_voice":"Ava","fallback_tts":"command",
        "volume":0.9,"line_language":"English","quiet_hours":"21:00-08:00"});
    let mut input = json!({"voice":{"tts":"system","system_voice":"Yelda"},
        "language":"Turkish","volume_percent":35});
    let test = preview_config(saved.clone(), &input).unwrap();
    assert_eq!(test["tts"], "system");
    assert_eq!(test["system_voice"], "Yelda");
    assert_eq!(test["volume"], 0.35);
    assert_eq!(test["line_language"], "Turkish");
    assert_eq!(test["fallback_tts"], Value::Null);
    assert_eq!(test["quiet_hours"], saved["quiet_hours"]);
    assert_eq!(saved["system_voice"], "Ava");
    input["voice_boost"] = "strong".into();
    assert_eq!(
        preview_config(saved.clone(), &input).unwrap()["voice_boost"],
        "strong"
    );
    input["voice_boost"] = "unknown".into();
    assert!(preview_config(saved.clone(), &input).is_err());
    input["voice_boost"] = "off".into();
    input["volume_percent"] = 101.into();
    assert!(preview_config(saved.clone(), &input).is_err());
    input["volume_percent"] = 40.into();
    input["voice"]["command"] = json!(["anything"]);
    assert!(preview_config(saved, &input).is_err());
}

type Probe = fn(&Value, &Value, &Value, Option<&str>) -> R<()>;

fn preview_text<'a>(input: &'a Value, language: &Value) -> R<&'a str> {
    let Some(value) = input.get("sample_text") else {
        return Ok(crate::speech_profiles::sample(
            language.as_str().unwrap_or_default(),
        ));
    };
    let text = value.as_str().ok_or("Enter a preview sentence.")?;
    crate::speech_profiles::validate_sample(text)?;
    Ok(text)
}
fn preview_saved(
    mut preview: Value,
    input: Value,
    play: impl FnOnce(&Value, &str) -> R<()>,
) -> R<Value> {
    // Test exactly the reviewed voice, never dispatch samples to a fallback.
    preview["fallback_tts"] = Value::Null;
    if input.get("reviewed_default").is_some() && input.get("assistant").is_some() {
        return Err(crate::speech_profiles::PREVIEW_CHANGED.into());
    }
    let assistant = if let Some(agent) = input.get("assistant") {
        let id = agent
            .as_str()
            .filter(|id| jarvis_line_native::integrations::SOURCES.contains(id))
            .ok_or("Choose a supported assistant.")?;
        jarvis_line_native::integrations::rules::apply_output(
            &mut preview,
            &json!({"session_key":format!("{id}:preview")}),
        );
        Some(id)
    } else {
        None
    };
    let level = match &preview["volume"] {
        Value::Null => Some(70),
        value => value
            .as_f64()
            .or_else(|| value.as_str()?.trim().parse().ok())
            .filter(|n| (0.0..=1.0).contains(n))
            .map(|n| (100. * n).round() as u64),
    };
    if let Some(expected) = input.get("reviewed_assistant") {
        let id = assistant.ok_or(crate::speech_profiles::PREVIEW_CHANGED)?;
        let language = crate::speech_profiles::language(&preview, id).to_owned();
        // Managed presets may leave the actual model paths implicit.
        let mut resolved;
        let voice = if let Some(v) = VOICES.iter().find(|v| preview["tts"] == v.id) {
            let root = jarvis_line_native::voices::managed_voices_root(&home()?)?
                .join(v.label)
                .join("models");
            let managed = [0, 1].map(|i| root.join(v.assets[i].name));
            let paths = engine_paths(&preview, v.id, &managed);
            resolved = settings(&preview, v.id);
            resolved["tts"] = v.id.into();
            if v.id == "piper" {
                resolved["piper_model_path"] = json!(paths[0]);
            } else {
                resolved["model_path"] = json!(paths[0]);
                resolved["voices_path"] = json!(paths[1]);
            }
            &resolved
        } else {
            &preview
        };
        if level.is_none()
            || *expected
                != crate::speech_profiles::reviewed_assistant(
                    voice,
                    &language,
                    level,
                    crate::speech_profiles::assistant_boost(&preview, id),
                )
        {
            return Err(crate::speech_profiles::PREVIEW_CHANGED.into());
        }
        preview["line_language"] = language.into();
    } else if let Some(expected) = input.get("reviewed_default") {
        let current = json!({"voice":crate::speech_profiles::default_preview_id(&preview),"tts":preview["tts"],
            "language":preview["line_language"].as_str().unwrap_or("English"),"volume_percent":level});
        if level.is_none() || *expected != current {
            return Err(crate::speech_profiles::PREVIEW_CHANGED.into());
        }
    }
    let text = preview_text(&input, &preview["line_language"])?;
    play(&preview, text)?;
    Ok(json!({"message":"Preview complete."}))
}

#[test]
fn manual_preview_checks_the_latest_saved_audio_without_an_assistant() {
    let mut cfg =
        json!({"tts":"system","system_voice":"Ava","line_language":"English","volume":0.6});
    let mut current = json!({"tts":"system","line_language":"English","volume_percent":60});
    crate::desktop_settings::populate(&mut current, &cfg);
    let req = json!({"sample_text":"Reviewed sample.","reviewed_default":{
        "voice":current["preview_voice"],"tts":"system","language":"English","volume_percent":60
    }});
    for (key, replacement) in [
        ("volume", json!(0.9)),
        ("system_voice", json!("Yelda")),
        ("line_language", json!("Turkish")),
    ] {
        let mut changed = cfg.clone();
        changed[key] = replacement;
        let error = preview_saved(changed, req.clone(), |_, _| {
            panic!("stale {key} reached playback")
        })
        .unwrap_err();
        assert_eq!(error, crate::speech_profiles::PREVIEW_CHANGED);
    }
    cfg["integration_claude_volume_percent"] = 90.into();
    let mut calls = 0;
    preview_saved(cfg, req, |cur, text| {
        calls += 1;
        assert_eq!(cur["volume"], 0.6);
        assert_eq!(cur["system_voice"], "Ava");
        assert_eq!(text, "Reviewed sample.");
        Ok(())
    })
    .unwrap();
    assert_eq!(calls, 1);
}

#[test]
fn saved_assistant_preview_binds_only_reviewed_audio() {
    let cfg = json!({"tts":"command","command":"not for playback","volume":0.7,"integration_codex_volume_percent":20,"integration_codex_voice_boost":"off",
    "line_language":"English","speech_profiles":[
        {"agent":"codex","language":"Turkish","pinned":true,"voice":{"tts":"system","system_voice":"Yelda"}},
        {"agent":"claude","language":"English"}
    ]});
    let request = json!({"assistant":"codex","sample_text":"Reviewed sample.","reviewed_assistant":{
        "voice":{"tts":"system","system_voice":"Yelda"},"language":"Turkish","volume_percent":20
    }});
    let mut calls = 0;
    for (path, replacement) in [
        ("/speech_profiles/0/voice/system_voice", json!("Ava")),
        ("/speech_profiles/0/language", json!("English")),
        ("/integration_codex_volume_percent", json!(90)),
        ("/integration_codex_voice_boost", json!("strong")),
    ] {
        let mut changed = cfg.clone();
        *changed.pointer_mut(path).unwrap() = replacement;
        let err = preview_saved(changed, request.clone(), |_, _| {
            calls += 1;
            Ok(())
        })
        .unwrap_err();
        assert_eq!(err, crate::speech_profiles::PREVIEW_CHANGED);
    }
    assert_eq!(calls, 0);
    let mut updated = cfg;
    updated["speech_profiles"][1]["language"] = "German".into();
    preview_saved(updated, request, |cur, text| {
        calls += 1;
        assert_eq!(cur["system_voice"], "Yelda");
        assert_eq!(cur["line_language"], "Turkish");
        assert_eq!(cur["volume"], 0.2);
        assert_eq!(text, "Reviewed sample.");
        Ok(())
    })
    .unwrap();
    assert_eq!(calls, 1);
}

fn request(input: Value) -> R<Value> {
    request_with(input, probe)
}
fn request_with(input: Value, probe: Probe) -> R<Value> {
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
    if matches!(op, "preview" | "preview_voice" | "preview_saved") {
        if let Some(expected) = input.get("reviewed_output") {
            if expected.as_str() != Some(jarvis_line_native::audio_output::selected(&cfg)?) {
                return Err("Output changed. Reopen Test voice to review the new device.".into());
            }
        }
    }
    if op == "preview_chime" {
        let tone = input["tone"]
            .as_str()
            .filter(|t| crate::speech_profiles::TONES.contains(t))
            .ok_or("Choose a chime.")?;
        if input["reviewed_output"].as_str()
            != Some(jarvis_line_native::audio_output::selected(&cfg)?)
        {
            return Err("Output changed. Check the playback device before trying again.".into());
        }
        if cfg["final_chime_volume"].as_f64().is_some_and(|v| v <= 0.) {
            return Err("Raise Chime volume in Settings before previewing.".into());
        }
        #[cfg(unix)]
        crate::worker::test_chime(&cfg, tone)?;
        #[cfg(windows)]
        crate::windows::runtime::test_chime(&cfg, tone)?;
        return Ok(json!({"message":"Chime preview complete."}));
    }
    if op == "preview_saved" {
        return preview_saved(cfg, input, test_speech);
    }
    if op == "preview_voice" {
        let preview = preview_config(cfg.clone(), &input)?;
        let text = preview_text(&input, &input["language"])?;
        if preview["tts"] == "system" {
            test_speech(&preview, text)?;
        } else {
            let row = setup_model(&cfg, &input["voice"], false)?;
            let mut patch = prepare(&row, &input["voice"])?;
            patch["line_language"] = input["language"].clone();
            probe(&row, &patch, &preview, Some(text))?;
        }
        return Ok(json!({"message":"Preview complete."}));
    }
    if matches!(op, "review" | "import" | "relink" | "copy") {
        return links::register(&input, op, &before, &cfg, probe);
    }
    #[cfg(unix)]
    if matches!(op, "migrate_previous" | "ack_previous")
        || op == "list" && input["include_previous"] == true
    {
        let startup = op == "migrate_previous" && input["startup"] == true;
        let report = match previous::run(&input, &cfg, &VOICES) {
            Ok(v) => v,
            // An unreadable legacy store must not hide current voices.
            Err(_) if op == "list" || startup => json!({"migration_problem":true}),
            Err(error) => return Err(error),
        };
        if startup {
            return Ok(report);
        }
        let mut view = inventory(&cfg)?;
        view.as_object_mut()
            .unwrap()
            .extend(report.as_object().unwrap().clone());
        return Ok(view);
    }
    let list = inventory(&cfg)?;
    let items = list["items"].as_array().unwrap();
    if op == "list" {
        return Ok(list);
    }
    let mut row = items
        .iter()
        .find(|r| r["id"] == input["id"] && r["installed"] == true)
        .ok_or("This model is no longer installed. Refresh the library.")?
        .clone();
    let engine = row["engine"].as_str().unwrap().to_owned();
    if matches!(op, "forget" | "delete_copy") {
        let copy = row["origin"] == "copy";
        if (op == "delete_copy") != copy
            || copy && (!input["pair_id"].is_string() || input["pair_id"] != row["pair_id"])
        {
            return Err("Confirm the exact linked voice or copied pair.".into());
        }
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
        if copy {
            copies::remove(&row, &before, &after)?;
            return Ok(json!({"message":"Copy deleted. The original files were not changed."}));
        }
        save(&before, &after)?;
        return Ok(json!({"message":"Unlinked. The original files were not changed."}));
    }
    if op == "options" {
        return Ok(
            json!({"row":row,"options":if row["ready"]==true{choices(&row).ok()}else{None}}),
        );
    }
    if row["ready"] != true {
        return Err(content::UNAVAILABLE.into());
    }
    if !matches!(op, "activate" | "settings" | "verify" | "preview") {
        return Err("Unknown library action.".into());
    }
    if input.get("before").is_some_and(|p| p != &row["profile"]) {
        return Err("Profile changed. Refresh before saving.".into());
    }
    let patch = prepare(&row, input.get("profile").unwrap_or(&row["profile"]))?;
    let sample = (op == "preview")
        .then(|| preview_text(&input, &patch["line_language"]))
        .transpose()?;
    probe(&row, &patch, &cfg, sample)?;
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

// A registered pair is a deliberate choice. A broken link must stay silent,
// including when the user configured a fallback for the standard backends.
pub(crate) fn playback_check(cfg: &Value, engine: &str) -> R<bool> {
    if !matches!(engine, "piper" | "kokoro") {
        return Ok(false);
    }
    let selected = links::selected(cfg, engine);
    if cfg["voice_library"]
        .as_object()
        .into_iter()
        .flatten()
        .any(|(_, row)| {
            row["engine"] == engine
                && row["origin"] != "official"
                && pair(row).is_ok_and(|paths| {
                    links::shares_file(cfg, &paths)
                        && selected
                            .as_ref()
                            .is_none_or(|files| cfg["voice_library"][key(files)].is_null())
                })
        })
    {
        return Err(content::UNAVAILABLE.into());
    }
    let Some(files) = selected else {
        return Ok(false);
    };
    let entry = &cfg["voice_library"][key(&files)];
    let root = jarvis_line_native::voices::managed_voices_root(&home()?)?;
    if entry.is_null() || entry["origin"] == "official" {
        if files.iter().any(|p| inside(p, &root.join("Custom"))) {
            return Err(content::FOREIGN.into());
        }
        if links::assigned(cfg, engine, &files) && !files.iter().all(|p| inside(p, &root)) {
            check_files(&descriptor(engine, &files)).map_err(|_| content::UNAVAILABLE)?;
            return Ok(true);
        }
        return Ok(false);
    }
    if !linked_files(cfg, engine, &files) {
        return Err(content::UNAVAILABLE.into());
    }
    Ok(true)
}
#[cfg(all(unix, test))]
mod tests;
