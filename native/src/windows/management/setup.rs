use super::{
    commands::{backend, health, lifecycle},
    contract, hooks,
    io::R,
    models, runtime,
    store::Paths,
};
use serde_json::{json, Value};
use std::{ffi::OsString, path::Path};

fn volume_percent(v: &Value) -> Option<u64> {
    v.as_f64()
        .or_else(|| v.as_str()?.parse().ok())
        .filter(|n| (0.0..=1.0).contains(n))
        .map(|n| (n * 100.).round() as u64)
}

fn quiet_hours(v: &Value) -> &str {
    v.as_str()
        .filter(|s| contract::valid_quiet_hours(s))
        .unwrap_or("")
}
fn command_editor(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::Array(args) if args.is_empty() => String::new(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

pub fn inspect(p: &Paths, bin: &Path, lang: Option<&str>) -> R<Value> {
    inspection(p, bin, lang, false, None)
}

pub(super) fn desktop(
    p: &Paths,
    bin: &Path,
    lang: Option<&str>,
    known_catalog: Option<&str>,
) -> R<Value> {
    inspection(p, bin, lang, true, known_catalog)
}

fn inspection(
    p: &Paths,
    bin: &Path,
    lang: Option<&str>,
    with_status: bool,
    known_catalog: Option<&str>,
) -> R<Value> {
    let (cfg, path) = p.raw()?;
    let current = cfg["line_language"]
        .as_str()
        .and_then(|s| contract::language(s).ok());
    let lang = lang
        .map(contract::language)
        .transpose()?
        .or_else(|| current.clone())
        .unwrap_or("English".into());
    let data = p.data();
    let defaults = &data["contract"]["defaults"];
    let default_backend = if path.is_some() {
        defaults["tts"].as_str().unwrap()
    } else {
        "system"
    };
    let current = json!({
        "maintenance": {
            "update_check_enabled":cfg["update_check_enabled"].as_bool().unwrap_or(defaults["update_check_enabled"] == true),
            "update_check_interval_hours":cfg["update_check_interval_hours"].as_u64().filter(|n| *n > 0).unwrap_or(24),
            "cleanup_enabled":cfg["cleanup_enabled"].as_bool().unwrap_or(defaults["cleanup_enabled"] == true),
            "cleanup_interval_hours":cfg["cleanup_interval_hours"].as_u64().filter(|n| matches!(n, 24 | 168)).unwrap_or(24)
        },
        "tts": cfg["tts"].as_str().filter(|s| contract::BACKENDS.contains(s)).unwrap_or(default_backend),
        "line_language": current.as_deref().unwrap_or(if path.is_some() { "English" } else { &lang }),
        "speak_mode": cfg["speak_mode"].as_str().filter(|s| contract::MODES.contains(s)).unwrap_or("final_only"),
        "attention_enabled": cfg["attention_enabled"] == true,
        "speech_enabled": cfg["speech_enabled"] != false,
        "quiet_hours": quiet_hours(&cfg["quiet_hours"]),
        "max_queue_size": cfg["max_queue_size"].as_u64().filter(|&n| n > 0).or_else(|| defaults["max_queue_size"].as_u64()),
        "speak_without_prefix": cfg["speak_without_prefix"] == true,
        "command_editor": command_editor(&cfg["command"]),
        "max_spoken_chars": cfg["max_spoken_chars"].as_u64().or_else(|| defaults["max_spoken_chars"].as_u64()),
        "chime_volume_percent": volume_percent(&cfg["final_chime_volume"]).or_else(|| volume_percent(&defaults["final_chime_volume"])),
        "volume_percent": volume_percent(&cfg["volume"]).or_else(|| volume_percent(&defaults["volume"])),
        "final_chime_enabled": cfg["final_chime_enabled"] != false,
    });
    let mut current = current;
    crate::desktop_settings::populate(&mut current, &cfg);
    let mut report = json!({
        "version": 1, "current": current, "language": lang,
        "speech_enabled": cfg["speech_enabled"] != false,
        "ui_options": data["contract"]["ui_options"],
        "needs_setup": path.is_none(), "config_exists": path.is_some(),
    });
    if with_status {
        let mut status = super::commands::runtime_status(p, bin, &cfg)?;
        if let Some(last) = super::diagnostics::trace(p)
            .ok()
            .and_then(|rows| rows.into_iter().next())
        {
            status["last_delivery"] = json!({"phase": last["phase"], "state": last["state"]});
        }
        report["runtime_dir"] = json!(p.runtime()?);
        report["status"] = status;
        let catalog = models::catalog_revision(p, bin, &cfg, &lang);
        let unchanged = known_catalog == Some(&catalog);
        report["catalog"] = catalog.into();
        if unchanged {
            return Ok(report);
        }
    }
    let en = lang == "English";
    let mut choices = vec![];
    let mut env =
        json!({"platform":"Windows","config_exists":path.is_some(),"macos_say_ready":false});
    let mut recommended = false;
    for (id, label, key) in [
        ("kokoro", "Kokoro local", "kokoro"),
        ("system", "System voice", "system_tts"),
        ("macos", "macOS say", "macos_say"),
        ("command", "Advanced custom TTS", "command_tts"),
        ("piper", "Piper local (English)", "piper"),
    ] {
        let result = backend(p, bin, id, &cfg);
        let ready = result.is_ok();
        let detail = result.err().unwrap_or("Ready".into());
        let asset = matches!(id, "kokoro" | "piper");
        let linked = asset && !en && ready && crate::library::profile_matches(&cfg, id, &lang);
        let available = if asset { en || linked } else { ready };
        let label = if linked && id == "piper" {
            "Piper local"
        } else {
            label
        };
        let recommend = !recommended && available && ready && id != "piper";
        recommended |= recommend;
        env[format!("{key}_ready")] = ready.into();
        env[format!("{key}_detail")] = detail.clone().into();
        choices.push(json!({"id":id,"label":label,"available":available,"ready":ready,"recommended":recommend,"requires_install":asset&&en&&!ready,"detail":if asset&&!available{"Verified local models support English only."}else{&detail}}));
    }
    report["environment"] = env;
    report["backend_options"] = choices.into();
    Ok(report)
}
fn guidance(bin: &Path, plan: &Value) -> R<Value> {
    let target = plan["agent_target"].as_str().unwrap();
    let lang = plan["language"].as_str().unwrap();
    let (name, global) = match target {
        "claude" => ("CLAUDE.md", "~/.claude/CLAUDE.md"),
        "gemini" => ("GEMINI.md", "~/.gemini/GEMINI.md"),
        _ => ("AGENTS.md", "~/.codex/AGENTS.md"),
    };
    let text = crate::instructions::snippet(&[target, "--language", lang].map(OsString::from))
        .ok_or("Cannot render instructions for that language")?;
    Ok(
        json!({"target":target,"scope":plan["instruction_scope"],"filename":name,"destination":if plan["instruction_scope"]=="global"{global}else{plan["project_path"].as_str().unwrap_or("the current project")},"command":format!("{} print {target} --language {}",hooks::cmd(bin,"instructions")?,hooks::ps_quote(lang)?),"text":text}),
    )
}
fn step<T>(steps: &mut Vec<Value>, name: &str, r: R<T>) -> R<T> {
    let mut v = json!({"name":name,"ok":r.is_ok(),"code":if r.is_ok(){0}else{1}});
    if let Err(e) = &r {
        v["error"] = e.clone().into()
    }
    steps.push(v);
    r
}
fn perform(p: &Paths, bin: &Path, plan: &Value, steps: &mut Vec<Value>) -> R<()> {
    if let Some(name) = plan["profile_voice"]["system_voice"].as_str() {
        if !super::voice_preferences::system_voices()?.contains_key(name) {
            return Err(
                "This system voice is unavailable. Refresh and choose another voice.".into(),
            );
        }
    }
    p.preflight()?;
    let (raw, path) = p.raw()?;
    let data = p.data();
    let id = plan["tts"].as_str().unwrap();
    let asset = matches!(id, "piper" | "kokoro");
    let install = asset && plan[format!("install_{id}")] == true;
    let model = if asset && plan.get("profile_voice").is_some() {
        Some(crate::library::setup_model(
            &raw,
            &plan["profile_voice"],
            install,
        )?)
    } else {
        None
    };
    if asset && model.is_none() && plan["language"] != "English" {
        return step(
            steps,
            "backend_preflight",
            Err("Guided local voice installation requires English.".into()),
        );
    }
    let mut cfg = data["presets"][id].clone();
    cfg.as_object_mut()
        .unwrap()
        .extend(raw.as_object().unwrap().clone());
    for key in data["contract"]["backends"][id]["ignores"]
        .as_array()
        .unwrap()
    {
        let key = key.as_str().unwrap();
        // Backend options also belong to a fallback voice and can be edited independently.
        if !matches!(
            key,
            "voice"
                | "lang"
                | "speed"
                | "system_voice"
                | "system_rate"
                | "model_path"
                | "voices_path"
        ) {
            cfg.as_object_mut().unwrap().remove(key);
        }
    }
    cfg["tts"] = id.into();
    if let Some(settings) = plan["maintenance"].as_object() {
        for (key, value) in settings {
            cfg[key] = value.clone();
        }
    }
    cfg["line_language"] = plan["language"].clone();
    let playback_edit =
        plan.get("volume_percent").is_some() || plan.get("final_chime_enabled").is_some();
    if let Some(enabled) = plan["speech_enabled"].as_bool() {
        cfg["speech_enabled"] = enabled.into();
    } else if !playback_edit
        || cfg["speak_mode"] != plan["speak_mode"]
        || plan["speak_mode"] == "off"
    {
        cfg["speech_enabled"] = (plan["speak_mode"] != "off").into();
    }
    cfg["speak_mode"] = plan["speak_mode"].clone();
    cfg["attention_enabled"] = plan["attention_enabled"].clone();
    if let Some(hours) = plan["quiet_hours"].as_str() {
        if quiet_hours(&cfg["quiet_hours"]) != hours {
            cfg["quiet_hours"] = if hours.is_empty() {
                Value::Null
            } else {
                hours.into()
            };
        }
    }
    if let Some(limit) = plan["max_spoken_chars"].as_u64() {
        cfg["max_spoken_chars"] = limit.into();
    }
    if let Some(size) = plan["max_queue_size"].as_u64() {
        cfg["max_queue_size"] = size.into();
    }
    if let Some(on) = plan["speak_without_prefix"].as_bool() {
        cfg["speak_without_prefix"] = on.into();
    }
    if let Some(editor) = plan["command_editor"].as_str() {
        if editor != command_editor(&raw["command"]) {
            let args = if editor.trim().is_empty() {
                json!([])
            } else {
                let args = super::commands::parse_argv(editor)?;
                super::commands::validate_command(&args)?;
                args
            };
            cfg["command"] = args;
        }
    }
    for (key, input) in [
        ("volume", "volume_percent"),
        ("final_chime_volume", "chime_volume_percent"),
    ] {
        if let Some(percent) = plan[input].as_u64() {
            // Keep the full precision of a saved level when only another setting changed.
            if volume_percent(&cfg[key]) != Some(percent) {
                cfg[key] = (percent as f64 / 100.).into();
            }
        }
    }
    if let Some(enabled) = plan["final_chime_enabled"].as_bool() {
        cfg["final_chime_enabled"] = enabled.into();
    }
    contract::apply_profile(&mut cfg, plan, path.map(|_| &raw))?;
    if plan["install_codex_hook"] == true {
        hooks::preflight(p, bin)?;
    }
    if plan["install_claude_hook"] == true {
        super::claude::preflight(p, bin)?;
    }
    if install {
        step(
            steps,
            &format!("{id}_install"),
            models::install(p, id, plan[format!("accept_{id}_license")] == true),
        )?
    }
    if let Some(row) = &model {
        step(
            steps,
            "profile_preflight",
            crate::library::check_setup_model(&raw, row, &plan["profile_voice"]),
        )?;
    } else if asset {
        let patch = step(
            steps,
            &format!("{id}_preflight"),
            models::selection(p, bin, id, &cfg, install),
        )?;
        cfg.as_object_mut()
            .unwrap()
            .extend(patch.as_object().unwrap().clone());
    } else if let Err(e) = backend(p, bin, id, &cfg) {
        return step(steps, "backend_preflight", Err(e));
    }
    let mut changes = super::io::Changes::default();
    if plan["install_codex_hook"] == true {
        hooks::stage(&mut changes, p, bin, true)?;
        cfg["integration_codex_enabled"] = true.into();
    }
    if plan["install_claude_hook"] == true {
        super::claude::stage(&mut changes, p, bin)?;
        cfg["integration_claude_enabled"] = true.into();
    }
    let backed = match p.save_with(changes, &cfg, Some(&raw), true) {
        Ok(b) => b,
        Err(e) => return step(steps, "config_write", Err(e)),
    };
    if backed {
        steps.push(json!({"name":"config_backup","ok":true,"path":p.primary().with_extension("json.setup.bak")}))
    }
    steps.push(json!({"name":"config_write","ok":true}));
    if plan["install_codex_hook"] == true {
        step(steps, "codex_hook", Ok(()))?;
    }
    if plan["install_claude_hook"] == true {
        step(steps, "claude_hook", Ok(()))?;
    }
    let start = plan["start_runtime"] == true;
    if start {
        step(steps, "runtime", lifecycle(bin, "start"))?;
    }
    let v = health(p, bin)?;
    let selected = model.is_some()
        || v[match id {
            "system" => "system_tts",
            "command" => "command_tts",
            "macos" => "macos_say",
            s => s,
        }]["ok"]
            == true;
    let running = v["watcher"]["ok"] == true && v["audio_worker"]["ok"] == true;
    let ok = selected && (!start || running);
    steps.push(json!({"name":"doctor","scope":if start{"backend_and_runtime"}else{"backend_and_config"},"ok":ok,"status":if ok{"healthy-for-requested-scope"}else{"warning"},"result":{"ok":selected&&running,"runtime_ok":running,"selected_backend_ok":selected,"result":v}}));
    if !ok {
        return Err("doctor failed".into());
    }
    if plan["test_voice"] == true {
        if plan.get("profile_voice").is_some() {
            let agent = plan["agent_target"].as_str().unwrap();
            jarvis_line_native::integrations::rules::apply_output(
                &mut cfg,
                &json!({"session_key": format!("{agent}:preview")}),
            );
        }
        step(
            steps,
            "voice_test",
            runtime::test_speech(&cfg, contract::sample(plan)),
        )?
    }
    Ok(())
}
pub fn apply(p: &Paths, bin: &Path, request: R<Value>) -> (u8, Value) {
    let plan = match request.and_then(contract::plan) {
        Ok(v) => v,
        Err(e) => return (2, json!({"version":1,"ok":false,"error":e})),
    };
    let guide = match guidance(bin, &plan) {
        Ok(v) => v,
        Err(e) => return (1, json!({"version":1,"ok":false,"error":e})),
    };
    let mut steps = vec![];
    let r = perform(p, bin, &plan, &mut steps);
    let mut v = json!({"version":1,"ok":r.is_ok(),"instruction":guide,"steps":steps});
    if let Err(e) = r {
        v["error"] = e.into();
        (1, v)
    } else {
        (0, v)
    }
}
#[cfg(test)]
#[path = "tests.rs"]
mod tests;
