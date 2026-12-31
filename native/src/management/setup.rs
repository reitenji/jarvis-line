use super::{fs::R, health, hooks, storage};
use serde_json::{json, Value};
use std::path::Path;

#[path = "../setup_contract.rs"]
mod contract;
#[cfg(target_os = "macos")]
#[path = "../macos_voices.rs"]
mod macos_voices;
#[cfg(target_os = "macos")]
pub(super) use contract::valid_quiet_hours;
use contract::{language, plan, BACKENDS, MODES};
pub(super) fn inspect(h: &Path, bin: &Path, lang: Option<&str>, with_status: bool) -> R<i32> {
    let view = health::inspect(h)?;
    let c = &view.config;
    let exists = view.exists;
    let current = c["line_language"].as_str().and_then(|v| language(v).ok());
    let l = match lang.map(language).transpose() {
        Ok(l) => l.or_else(|| current.clone()).unwrap_or("English".into()),
        Err(e) => return Ok(error(&e, 2)),
    };
    let mut options = vec![];
    let en = l == "English";
    let (k, ref kd) = view.kokoro;
    let (s, ref sd) = view.system;
    let (p, ref pd) = view.piper;
    let linked_piper = !en && p && crate::library::profile_matches(c, "piper", &l);
    let linked_kokoro = !en && k && crate::library::profile_matches(c, "kokoro", &l);
    let custom = health::truth(&c["command"]);
    for (id, label, available, ready, recommended, install, detail) in [
        (
            "kokoro",
            "Kokoro local",
            en || linked_kokoro,
            k,
            en && k,
            en && !k,
            if en || linked_kokoro {
                kd.as_str()
            } else {
                "Use a matching custom model for non-English speech."
            },
        ),
        (
            "system",
            "System voice",
            s,
            s,
            !(en && k) && s,
            false,
            sd.as_str(),
        ),
        (
            "macos",
            "macOS say",
            !cfg!(target_os = "linux") && s,
            !cfg!(target_os = "linux") && s,
            false,
            false,
            "Explicit macOS voice and rate controls.",
        ),
        (
            "command",
            "Advanced custom TTS",
            custom,
            custom,
            !(s || en && k) && custom,
            false,
            if custom {
                "Uses the existing reviewed custom command."
            } else {
                "Configure a custom command first."
            },
        ),
        (
            "piper",
            if linked_piper {
                "Piper local"
            } else {
                "Piper local (English)"
            },
            en || linked_piper,
            p,
            false,
            en && !p,
            if en || linked_piper {
                pd.as_str()
            } else {
                "The verified Piper voice supports English only."
            },
        ),
    ] {
        options.push(json!({"id":id,"label":label,"available":available,"ready":ready,"recommended":recommended,"requires_install":install,"detail":detail}))
    }
    let mut report = json!({"version":1,"environment":{"platform":if cfg!(target_os="linux") {"Linux"} else {"Darwin"},"config_exists":exists,"kokoro_ready":k,"kokoro_detail":kd,
        "system_tts_ready":s,"system_tts_detail":sd,"macos_say_ready":s && !cfg!(target_os="linux"),"piper_ready":p,"piper_detail":pd},
        "current":{"tts":c["tts"].as_str().filter(|v|BACKENDS.contains(v)).unwrap_or("system"),"line_language":current.as_ref().unwrap_or(&l),
        "speak_mode":c["speak_mode"].as_str().filter(|v|MODES.contains(v)).unwrap_or("final_only"),"attention_enabled":c["attention_enabled"]==true},
        "language":l,"backend_options":options,"ui_options":view.catalog["contract"]["ui_options"],"needs_setup":!exists,"config_exists":exists});
    if with_status {
        desktop_fields(
            &mut report["current"],
            c,
            &view.catalog["contract"]["defaults"],
        );
        report["default_users"] = crate::desktop_settings::default_users(c);
        report["speech_enabled"] = report["current"]["speech_enabled"].clone();
        report["runtime_version"] = env!("CARGO_PKG_VERSION").into();
        report["runtime_dir"] = json!(crate::location::active_path(
            crate::location::Area::Runtime
        )?);
        report["status"] = health::snapshot_for(h, bin, &view)?;
    }
    println!("{report}");
    Ok(0)
}

// Only expose editable fields, never the full config or private backend settings.
fn desktop_fields(current: &mut Value, cfg: &Value, defaults: &Value) {
    let setting = |key: &str| cfg.get(key).unwrap_or(&defaults[key]).clone();
    for key in [
        "speech_enabled",
        "max_queue_size",
        "max_spoken_chars",
        "speak_without_prefix",
        "final_chime_enabled",
    ] {
        current[key] = setting(key);
    }
    for (key, field, fallback) in [
        ("volume", "volume_percent", 0.7),
        ("final_chime_volume", "chime_volume_percent", 1.),
    ] {
        let level = cfg[key]
            .as_f64()
            .or_else(|| cfg[key].as_str()?.parse().ok())
            .filter(|n| (0.0..=1.0).contains(n))
            .unwrap_or(fallback);
        current[field] = json!((100. * level).round() as u8);
    }
    crate::desktop_settings::populate(current, cfg);
    current["quiet_hours"] = cfg["quiet_hours"].as_str().unwrap_or("").into();
    current["command_editor"] = match &cfg["command"] {
        Value::String(s) => s.clone(),
        Value::Array(a) if !a.is_empty() => cfg["command"].to_string(),
        _ => String::new(),
    }
    .into();
    for key in [
        "cleanup_enabled",
        "cleanup_interval_hours",
        "update_check_enabled",
        "update_check_interval_hours",
    ] {
        current["maintenance"][key] = setting(key);
    }
}
fn error(msg: &str, code: i32) -> i32 {
    println!("{}", json!({"version":1,"ok":false,"error":msg}));
    code
}
fn guidance(bin: &Path, p: &Value) -> R<Value> {
    let (target, lang) = (
        p["agent_target"].as_str().unwrap(),
        p["language"].as_str().unwrap(),
    );
    let (file, global) = match target {
        "claude" => ("CLAUDE.md", "~/.claude/CLAUDE.md"),
        "gemini" => ("GEMINI.md", "~/.gemini/GEMINI.md"),
        // Antigravity reads a project's AGENTS.md; its account-wide file is GEMINI.md.
        "antigravity" => ("AGENTS.md", "~/.gemini/GEMINI.md"),
        _ => ("AGENTS.md", "~/.codex/AGENTS.md"),
    };
    let output = std::process::Command::new(bin.join("jarvis-line"))
        .args(["instructions", "print", target, "--language", lang])
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err("Could not render instruction guidance".into());
    }
    let mut text = String::from_utf8(output.stdout).map_err(|e| e.to_string())?;
    if text.ends_with('\n') {
        text.pop();
    }
    Ok(
        json!({"target":target,"scope":p["instruction_scope"],"filename":file,"destination":if p["instruction_scope"]=="global"{global}else{p["project_path"].as_str().unwrap_or("the current project")},
        "command":format!("{} instructions print {target} --language {}",hooks::cli(bin),hooks::quote(lang)),"text":text}),
    )
}

fn voice_profile(data: &Value, raw: &Value, p: &Value) -> Value {
    let id = p["tts"].as_str().unwrap();
    let mut cfg = data["presets"][id].clone();
    cfg.as_object_mut()
        .unwrap()
        .extend(raw.as_object().unwrap().clone());
    for k in data["contract"]["backends"][id]["ignores"]
        .as_array()
        .unwrap()
    {
        let key = k.as_str().unwrap();
        // The primary engine may ignore options that are still required by
        // the fallback or by a previously configured local model.
        if !matches!(
            key,
            "voice"
                | "speed"
                | "lang"
                | "model_path"
                | "voices_path"
                | "macos_voice"
                | "macos_rate"
                | "system_voice"
                | "system_rate"
        ) {
            cfg.as_object_mut().unwrap().remove(key);
        }
    }
    cfg["tts"] = p["tts"].clone();
    cfg["line_language"] = p["language"].clone();
    cfg["speak_mode"] = p["speak_mode"].clone();
    // A voice switch must not unmute a separate global speech preference.
    cfg["speech_enabled"] = json!(raw
        .get("speech_enabled")
        .map_or(p["speak_mode"] != "off", |v| v == true));
    cfg["attention_enabled"] = p["attention_enabled"].clone();
    cfg
}

// Publish the opt-out before any registration. A SessionStart racing setup
// waits on this same lock until the entire transaction commits or rolls back.
fn stage_initial_stop(
    h: &Path,
    bin: &Path,
    cfg: &Value,
    changes: &mut super::transaction::Changes,
) -> R<std::fs::File> {
    let dirs = crate::location::Dirs::at(h);
    let runtime = dirs.ensure(dirs.active(crate::location::Area::Runtime)?)?;
    let lock = runtime.lock(".jarvis_line.lock")?;
    let (bytes, before) = storage::snapshot(&runtime.dir, health::STATE)?;
    let mut state = bytes
        .as_deref()
        .map(storage::object)
        .transpose()?
        .unwrap_or_else(|| json!({}));
    let control = &state["__runtime__"];
    if ["__runtime__", "__watcher__", "__audio_worker__"]
        .into_iter()
        .any(|field| !state[field].is_null() && !state[field].is_object())
        || !control["stopped"].is_null() && !control["stopped"].is_boolean()
    {
        return Err("Invalid listener state".into());
    }
    if control["stopped"].is_null()
        && !crate::auxiliary::process_running(&state["__watcher__"]["pid"])
        && !health::session_launch_enabled(
            cfg,
            [
                &hooks::installed(h, bin),
                &super::claude::installed(h, bin),
                &super::antigravity::installed(h, bin),
            ],
        )
    {
        if crate::auxiliary::process_running(&state["__audio_worker__"]["pid"]) {
            return Err("Audio worker busy. Retry setup after playback ends.".into());
        }
        state["__runtime__"]["stopped"] = true.into();
        changes.write_first(&runtime.dir, health::STATE, before, &storage::bytes(&state))?;
    }
    Ok(lock)
}

fn perform(h: &Path, bin: &Path, p: &Value, steps: &mut Vec<Value>) -> R<()> {
    #[cfg(target_os = "macos")]
    if let Some(name) = p["profile_voice"]["system_voice"].as_str() {
        let voices = macos_voices::installed()
            .ok_or("Could not check system voices. Refresh and try again.")?;
        if !voices.iter().any(|(voice, _)| voice == name) {
            return Err(
                "This system voice is unavailable. Refresh and choose another voice.".into(),
            );
        }
    }
    storage::preflight(h)?;
    let (raw, path) = storage::read(h, false)?;
    let mut current = raw.clone();
    crate::legacy_voice::apply(h, &mut current);
    let id = p["tts"].as_str().unwrap();
    let asset = matches!(id, "piper" | "kokoro");
    let install = asset && p[format!("install_{id}")] == true;
    let (ready, detail) = health::ready(id, &current);
    let model = if asset && p.get("profile_voice").is_some() {
        Some(crate::library::setup_model(
            &current,
            &p["profile_voice"],
            install,
        )?)
    } else {
        None
    };
    let preflight = if model.is_some() {
        None
    } else if asset && p["language"] != "English" {
        Some(format!(
            "guided setup only supports English {}",
            if id == "piper" { "Piper" } else { "Kokoro" }
        ))
    } else if !ready && !install {
        Some(match id {
            "piper" => format!("Piper is not ready: {detail}"),
            "kokoro" => format!("Kokoro is not ready: {detail}"),
            "command" => "custom command TTS requires a reviewed command".into(),
            "system" => format!("system TTS is not ready: {detail}"),
            _ => "macOS say is not ready on this machine".into(),
        })
    } else {
        None
    };
    if let Some(e) = preflight {
        steps.push(json!({"name":"backend_preflight","ok":false,"error":e}));
        return Err(if e.starts_with("Kokoro is not ready:") {
            "Kokoro preflight failed".into()
        } else {
            e
        });
    }
    let data = storage::catalog(h)?;
    // Preserve the resolved preview model when switching engines. Keep raw
    // unchanged for the compare-and-save check below.
    let mut cfg = voice_profile(&data, &current, p);
    contract::apply_profile(&mut cfg, p, path.map(|_| &raw))?;
    if p["install_codex_hook"] == true {
        hooks::preflight(h, bin)?;
    }
    if p["install_claude_hook"] == true {
        super::claude::preflight(h, bin)?;
    }
    if p["install_antigravity_hook"] == true {
        super::antigravity::preflight(h, bin)?;
    }
    if install {
        let res = crate::voice_setup::install(id, p[format!("accept_{id}_license")] == true);
        steps.push(json!({"name":if id=="piper"{"piper_install"}else{"kokoro_preflight"},"ok":res.is_ok(),"code":if res.is_ok(){0}else{1}}));
        res.map_err(|_| {
            if id == "piper" {
                "Piper installation failed"
            } else {
                "Kokoro preflight failed"
            }
        })?;
    }
    if let Some(row) = &model {
        crate::library::check_setup_model(&current, row, &p["profile_voice"])?;
    } else if asset {
        if install {
            if id == "piper" {
                cfg.as_object_mut().unwrap().remove("piper_model_path");
                cfg["piper_managed"] = true.into()
            } else {
                #[cfg(target_os = "linux")]
                let root =
                    jarvis_line_native::linux_paths::data_dir(h).join("Voices/Kokoro/models");
                #[cfg(not(target_os = "linux"))]
                let root = storage::support(h).join("Voices/Kokoro/models");
                cfg["model_path"] = json!(root.join("kokoro-v1.0.onnx"));
                cfg["voices_path"] = json!(root.join("voices-v1.0.bin"));
            }
        }
        let patch = crate::voice_setup::select_patch(id, &cfg)?;
        cfg.as_object_mut()
            .unwrap()
            .extend(patch.as_object().ok_or("Invalid voice selection")?.clone());
        if !install || id == "piper" {
            let (ok, detail) = health::ready(id, &cfg);
            steps.push(json!({"name":if id=="piper"{"piper_preflight"}else{"kokoro_preflight"},"ok":ok,"detail":detail}));
            if !ok {
                return Err(format!("{id} preflight failed"));
            }
        }
        if id == "kokoro" && !raw["lang"].is_string() {
            cfg["lang"] = "en-gb".into()
        }
    }
    let agent = jarvis_line_native::integrations::SOURCES
        .into_iter()
        .find(|a| p[format!("install_{a}_hook")] == true);
    let start = p["start_runtime"] == true;
    let save = (|| -> R<bool> {
        let mut changes = super::transaction::Changes::default();
        if let Some(name) = agent {
            cfg[format!("integration_{name}_enabled")] = true.into();
        }
        let backed = storage::stage(&mut changes, h, &cfg, Some(&raw), true)?;
        if let Some(name) = agent {
            hooks::stage(&mut changes, h, bin, name, true)?;
        }
        // Only open the runtime after every settings and hook write has staged.
        let _listener = (!start)
            .then(|| stage_initial_stop(h, bin, &raw, &mut changes))
            .transpose()?;
        changes.commit()?;
        Ok(backed)
    })();
    match save {
        Ok(b) => {
            if b {
                steps.push(json!({"name":"config_backup","ok":true,"path":storage::support(h).join("config.json.setup.bak")}))
            }
            steps.push(json!({"name":"config_write","ok":true}))
        }
        Err(e) => {
            steps.push(json!({"name":"config_write","ok":false,"error":e}));
            return Err("config write failed".into());
        }
    }
    if let Some(name) = agent {
        steps.push(json!({"name":format!("{name}_hook"),"ok":true,"code":0}));
    }
    if start {
        let r = health::watch(bin, "start");
        steps.push(json!({"name":"runtime","ok":r.is_ok(),"code":if r.is_ok(){0}else{1}}));
        r.map_err(|_| "runtime start failed")?
    }
    let v = health::snapshot(h, bin)?;
    let k = match id {
        "system" => "system_tts",
        "macos" => "macos_say",
        "command" => "command_tts",
        x => x,
    };
    let selected = model.is_some() || v[k]["ok"] == true;
    let runtime = v["watcher"]["ok"] == true && v["audio_worker"]["ok"] == true;
    let waiting = start
        && (v["codex_hook_installed"] == true
            || v["claude_hook_installed"] == true
            || v["antigravity_hook_installed"] == true)
        && v["watcher"]["ok"] == false
        && v["audio_worker"]["running"] == false
        && v["queue_jobs"] == 0
        && !has_sessions(h)?;
    let ok = selected && (!start || runtime || waiting);
    steps.push(json!({"name":"doctor","scope":if start{"backend_and_runtime"}else{"backend_and_config"},"ok":ok,"status":if !ok{"warning"}else if waiting{"waiting-for-codex-session"}else{"healthy-for-requested-scope"},
        "result":{"ok":selected&&runtime,"selected_backend_ok":selected,"runtime_ok":runtime,"result":v}}));
    if !ok {
        return Err("doctor failed".into());
    }
    if p["test_voice"] == true {
        let mut args = vec!["tts", "test", "--text", contract::sample(p)];
        if p.get("profile_voice").is_some() {
            args.extend(["--assistant", p["agent_target"].as_str().unwrap()]);
        }
        let r = health::child(bin, &args, 90);
        steps.push(json!({"name":"voice_test","ok":r.is_ok(),"code":if r.is_ok(){0}else{1}}));
        r.map_err(|_| "voice test failed")?
    }
    Ok(())
}
fn has_sessions(h: &Path) -> R<bool> {
    let state = health::state(h)?;
    let mut ids: Vec<String> = state["__runtime__"]["active_thread_ids"]
        .as_object()
        .into_iter()
        .flat_map(|m| m.keys().cloned())
        .collect();
    if let Ok(id) = std::env::var("CODEX_THREAD_ID") {
        ids.push(id)
    }
    for id in &mut ids {
        id.retain(|c| c.is_ascii_alphanumeric() || c == '-')
    }
    let ids: Vec<_> = ids
        .iter()
        .map(String::as_str)
        .filter(|s| !s.is_empty())
        .collect();
    let mut any = false;
    let cutoff = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_secs_f64()
        - 8. * 3600.;
    jarvis_line_native::discovery::walk(
        &h.join(".codex/sessions"),
        &ids,
        cutoff,
        &mut 100000,
        32,
        &mut |_, _, _| {
            any = true;
            false
        },
    );
    Ok(any)
}
pub(super) fn apply(h: &Path, bin: &Path) -> R<i32> {
    let request = super::input(65536)
        .map_err(|_| "setup plan exceeds 64 KiB".to_string())
        .and_then(|b| {
            let text = std::str::from_utf8(&b).map_err(|_| "setup plan must be valid UTF-8")?;
            serde_json::from_str(text).map_err(|_| "setup plan must be valid JSON".into())
        });
    apply_request(h, bin, request)
}
pub(super) fn apply_request(h: &Path, bin: &Path, request: R<Value>) -> R<i32> {
    let p = match request.and_then(plan) {
        Ok(p) => p,
        Err(e) => return Ok(error(&e, 2)),
    };
    let guide = match guidance(bin, &p) {
        Ok(g) => g,
        Err(e) => return Ok(error(&e, 1)),
    };
    let mut steps = vec![];
    let r = perform(h, bin, &p, &mut steps);
    let mut out = json!({"version":1,"ok":r.is_ok(),"instruction":guide,"steps":steps});
    if let Err(e) = r {
        out["error"] = e.into()
    }
    println!("{out}");
    Ok(if out["ok"] == true { 0 } else { 1 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changing_engines_keeps_the_resolved_piper_profile() {
        let catalog = crate::management::config_catalog().unwrap();
        let resolved =
            json!({"tts":"piper","piper_model_path":"preview.onnx","piper_length_scale":1.25});
        let plan = json!({"tts":"kokoro","language":"English","speak_mode":"final_only","attention_enabled":false});
        let other = voice_profile(&catalog, &resolved, &plan);
        let back = voice_profile(
            &catalog,
            &other,
            &json!({"tts":"piper","language":"English"}),
        );
        assert_eq!(back["piper_model_path"], "preview.onnx");
        assert_eq!(back["piper_length_scale"], 1.25);
    }

    #[test]
    fn selecting_piper_preserves_fallback_voices_and_mute() {
        let catalog = crate::management::config_catalog().unwrap();
        let raw = json!({"tts":"system","system_voice":"Ava","system_rate":170,
            "macos_voice":"Daniel","macos_rate":205,"speech_enabled":false,
            "lang":"en-us","speed":1.2,"voice":"af_heart",
            "model_path":"saved-model","voices_path":"saved-voices"});
        let plan = json!({"tts":"piper","language":"English","speak_mode":"final_only","attention_enabled":false});
        for bad in [json!(false), json!(null), json!("off"), json!(1)] {
            assert_eq!(
                voice_profile(&catalog, &json!({"speech_enabled": bad}), &plan)["speech_enabled"],
                false
            );
        }
        assert_eq!(
            voice_profile(&catalog, &json!({}), &plan)["speech_enabled"],
            true
        );
        let cfg = voice_profile(&catalog, &raw, &plan);
        for (key, value) in raw.as_object().unwrap() {
            if key != "tts" {
                assert_eq!(&cfg[key], value, "{key}");
            }
        }
    }
}
