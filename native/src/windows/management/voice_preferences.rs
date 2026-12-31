use super::{
    commands::backend,
    io::{self, R},
    models,
    store::Paths,
};
use serde_json::{json, Value};
use std::{
    os::windows::process::CommandExt,
    path::Path,
    process::{Command, Stdio},
};

pub(super) fn system_voices() -> R<std::collections::BTreeMap<String, String>> {
    let exe = io::system_dir()?.join("WindowsPowerShell/v1.0/powershell.exe");
    let script = concat!("$ErrorActionPreference='Stop'; [Console]::OutputEncoding=[Text.UTF8Encoding]::new($false); ",
        "Add-Type -AssemblyName System.Speech; $s=New-Object System.Speech.Synthesis.SpeechSynthesizer; ",
        "try { $names=@{}; $s.GetInstalledVoices() | Where-Object Enabled | ForEach-Object { ",
        "$c=$_.VoiceInfo.Culture; $names[$_.VoiceInfo.Name]=[string]$c.EnglishName.Split('(')[0].Trim() }; ",
        "ConvertTo-Json -Compress -InputObject $names } finally {$s.Dispose()}");
    let out = Command::new(exe)
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            script,
        ])
        .creation_flags(0x08000000)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err("Windows could not list installed speech voices.".into());
    }
    serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())
}

fn values(cfg: &Value) -> Value {
    let mut values = json!({"fallback_tts":null,"voice":"bm_george:70,bm_lewis:30","lang":"en-gb","speed":1.08,
        "warm_tts":true,"warm_tts_text":"Ready.","system_voice":null,"system_rate":0});
    for (key, value) in values.as_object_mut().unwrap() {
        if !cfg[key].is_null() {
            value.clone_from(&cfg[key]);
        }
    }
    values
}
fn model_language(language: &str, code: &str) -> bool {
    matches!(
        (language, code),
        ("English", "en-us" | "en-gb")
            | ("French", "fr-fr")
            | ("Italian", "it")
            | ("Japanese", "ja")
            | ("Chinese", "cmn")
    )
}
fn options(p: &Paths, bin: &Path, cfg: &Value) -> Value {
    let data = p.data();
    let ui = &data["contract"]["ui_options"];
    let mut fallback = vec![Value::Null];
    for id in ["system", "command", "piper", "kokoro"] {
        if cfg["tts"] != id && backend(p, bin, id, cfg).is_ok() {
            fallback.push(id.into());
        }
    }
    let mut result = json!({"fallback_tts":fallback,"voice":ui["voice"],"speed":ui["speed"],
        "warm_tts":[true,false],"warm_tts_text":ui["warm_tts_text"],
        "system_rate":(-10..=10).collect::<Vec<_>>()});
    result["lang"] = ui["lang"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| {
            model_language(
                cfg["line_language"].as_str().unwrap_or("English"),
                v.as_str().unwrap_or(""),
            )
        })
        .cloned()
        .collect();
    result
}
pub fn inspect(p: &Paths, bin: &Path) -> R<Value> {
    let cfg = p.effective()?;
    let mut options = options(p, bin, &cfg);
    let voices = system_voices();
    let mut names = vec![Value::Null];
    names.extend(voices.as_ref().into_iter().flatten().map(|(s, _)| json!(s)));
    options["system_voice"] = names.into();
    Ok(
        json!({"tts":cfg["tts"],"values":values(&cfg),"options":options,
        "system_languages":voices.as_ref().ok(),"voice_list_error":voices.as_ref().err(),"models":[models::row(p,"piper",&cfg)?,models::row(p,"kokoro",&cfg)?]}),
    )
}
pub fn apply(p: &Paths, bin: &Path, request: &Value) -> R<()> {
    let (raw, existing) = p.raw()?;
    if existing.is_none() {
        return Err("Set up a voice first.".into());
    }
    let cfg = p.effective()?;
    let current = values(&cfg);
    if request["tts"] != cfg["tts"] || request["before"] != current {
        return Err("Voice settings changed. Reopen the voice options and try again.".into());
    }
    let patch = request["changes"]
        .as_object()
        .ok_or("Expected voice options")?;
    let options = options(p, bin, &cfg);
    let mut edited = raw.clone();
    for (key, value) in patch {
        let valid = if key == "system_voice" {
            value.is_null()
                || value.as_str().is_some_and(|name| {
                    system_voices().is_ok_and(|voices| voices.contains_key(name))
                })
        } else {
            options[key]
                .as_array()
                .is_some_and(|allowed| allowed.contains(value))
        };
        if !valid {
            return Err(format!("Unsupported value for {key}."));
        }
        edited[key].clone_from(value);
    }
    if !patch.is_empty() {
        p.save(&edited, Some(&raw), false)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_preferences_round_trip_without_losing_custom_settings() {
        let temp = tempfile::tempdir().unwrap();
        let p = Paths {
            home: temp.path().join("home"),
            local: temp.path().join("local"),
        };
        let bin = temp.path().join("bin");
        let original =
            json!({"tts":"piper","line_language":"English","private_custom_setting":"kept"});
        p.save(&original, None, false).unwrap();
        let inspected = inspect(&p, &bin).unwrap();
        assert!(inspected["options"]["system_voice"]
            .as_array()
            .unwrap()
            .contains(&Value::Null));
        assert!(inspected["options"]["fallback_tts"]
            .as_array()
            .unwrap()
            .contains(&json!("system")));
        assert!(!inspected["options"]["fallback_tts"]
            .as_array()
            .unwrap()
            .contains(&json!("piper")));
        assert!(inspected["models"]
            .as_array()
            .unwrap()
            .iter()
            .all(|m| m["removable"] == false));
        let change =
            |changes| json!({"tts":"piper","before":inspected["values"],"changes":changes});
        for invalid in [
            json!({"system_rate":11}),
            json!({"lang":"fr-fr"}),
            json!({"unrecognized":5}),
            json!({"fallback_tts":"piper"}),
        ] {
            assert!(apply(&p, &bin, &change(invalid)).is_err());
        }
        let mut edit = json!({"fallback_tts":"system","system_rate":-3,"voice":"bm_lewis","lang":"en-us","speed":1.2,"warm_tts":false,"warm_tts_text":"Jarvis ready."});
        if let Some(name) = inspected["options"]["system_voice"]
            .as_array()
            .unwrap()
            .get(1)
        {
            edit["system_voice"] = name.clone();
        }
        let patch = change(edit.clone());
        apply(&p, &bin, &patch).unwrap();
        assert!(apply(&p, &bin, &patch).is_err());
        let saved = p.raw().unwrap().0;
        assert_eq!(saved["private_custom_setting"], "kept");
        for (key, value) in edit.as_object().unwrap() {
            assert_eq!(&saved[key], value);
        }
    }
}
