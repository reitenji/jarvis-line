use super::{
    commands::{backend, health, lifecycle},
    contract, hooks,
    io::R,
    models, runtime,
    store::Paths,
};
use serde_json::{json, Value};
use std::{ffi::OsString, path::Path};

pub fn inspect(p: &Paths, bin: &Path, lang: Option<&str>) -> R<Value> {
    let (cfg, path) = p.raw()?;
    let current = cfg["line_language"]
        .as_str()
        .and_then(|s| contract::language(s).ok());
    let lang = lang
        .map(contract::language)
        .transpose()?
        .or_else(|| current.clone())
        .unwrap_or("English".into());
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
        let available = if asset { en } else { ready };
        let recommend = !recommended && available && ready && id != "piper";
        recommended |= recommend;
        env[format!("{key}_ready")] = ready.into();
        env[format!("{key}_detail")] = detail.clone().into();
        choices.push(json!({"id":id,"label":label,"available":available,"ready":ready,"recommended":recommend,"requires_install":asset&&en&&!ready,"detail":if asset&&!en{"Verified local models support English only."}else{&detail}}));
    }
    Ok(
        json!({"version":1,"environment":env,"current":{"tts":cfg["tts"].as_str().filter(|s|contract::BACKENDS.contains(s)).unwrap_or("system"),"line_language":current.as_ref().unwrap_or(&lang),"speak_mode":cfg["speak_mode"].as_str().filter(|s|contract::MODES.contains(s)).unwrap_or("final_only"),"attention_enabled":cfg["attention_enabled"]==true},"language":lang,"backend_options":choices,"ui_options":p.data()["contract"]["ui_options"],"needs_setup":path.is_none(),"config_exists":path.is_some()}),
    )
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
    let (raw, _) = p.raw()?;
    let data = p.data();
    let id = plan["tts"].as_str().unwrap();
    let asset = matches!(id, "piper" | "kokoro");
    let install = asset && plan[format!("install_{id}")] == true;
    if asset && plan["language"] != "English" {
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
        cfg.as_object_mut().unwrap().remove(key.as_str().unwrap());
    }
    cfg["tts"] = id.into();
    cfg["line_language"] = plan["language"].clone();
    cfg["speak_mode"] = plan["speak_mode"].clone();
    cfg["speech_enabled"] = (plan["speak_mode"] != "off").into();
    cfg["attention_enabled"] = plan["attention_enabled"].clone();
    if install {
        step(
            steps,
            &format!("{id}_install"),
            models::install(p, id, plan[format!("accept_{id}_license")] == true),
        )?
    }
    if asset {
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
    let backed = match p.save(&cfg, Some(&raw), true) {
        Ok(b) => b,
        Err(e) => return step(steps, "config_write", Err(e)),
    };
    if backed {
        steps.push(json!({"name":"config_backup","ok":true,"path":p.primary().with_extension("json.setup.bak")}))
    }
    steps.push(json!({"name":"config_write","ok":true}));
    if plan["install_codex_hook"] == true {
        step(steps, "codex_hook", hooks::edit(p, bin, true))?;
    }
    let start = plan["start_runtime"] == true;
    if start {
        step(steps, "runtime", lifecycle(bin, "start"))?;
    }
    let v = health(p, bin)?;
    let selected = v[match id {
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
        step(
            steps,
            "voice_test",
            runtime::test_speech(&cfg, "Jarvis line setup is ready."),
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
