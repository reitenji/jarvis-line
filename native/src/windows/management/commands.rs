use super::{
    claude, hooks,
    io::{self, R},
    models, runtime, setup,
    store::Paths,
};
use serde_json::{json, Value};
use std::{io::Read, path::Path, process::ExitCode};
pub fn lifecycle(bin: &Path, cmd: &str) -> R<()> {
    if runtime::run(&[cmd.into()], bin) == Some(ExitCode::SUCCESS) {
        Ok(())
    } else {
        Err(format!("Runtime {cmd} failed"))
    }
}
pub fn backend(p: &Paths, bin: &Path, id: &str, c: &Value) -> R<()> {
    match id {
        "piper" | "kokoro" => models::ready(p, bin, id, c),
        "system"
            if io::system_dir()?
                .join("WindowsPowerShell/v1.0/powershell.exe")
                .is_file() =>
        {
            Ok(())
        }
        "system" => Err("Windows PowerShell system speech is unavailable.".into()),
        "macos" => Err("macOS say is not available on Windows.".into()),
        "command" => validate_command(&c["command"]),
        _ => Err(format!("Unknown backend: {id}")),
    }
}
pub(super) fn validate_command(argv: &Value) -> R<()> {
    if argv.as_array().is_some_and(|a| {
        a.iter()
            .all(|v| v.as_str().is_some_and(|s| !s.contains('\0')))
            && a.first().and_then(Value::as_str).is_some_and(|s| {
                let path = Path::new(s);
                path.is_absolute()
                    && path
                        .extension()
                        .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
                    && path.is_file()
            })
    }) {
        Ok(())
    } else {
        Err("Configure a reviewed argv array starting with an absolute .exe file.".into())
    }
}
pub(super) fn parse_argv(value: &str) -> R<Value> {
    serde_json::from_str::<Value>(value)
        .ok()
        .filter(Value::is_array)
        .ok_or_else(|| "Use a JSON argv array on Windows".into())
}
pub fn health(p: &Paths, bin: &Path) -> R<Value> {
    let cfg = p.effective()?;
    let mut v = runtime_status(p, bin, &cfg)?;
    for (id, k) in [
        ("piper", "piper"),
        ("kokoro", "kokoro"),
        ("system", "system_tts"),
        ("command", "command_tts"),
        ("macos", "macos_say"),
    ] {
        let res = backend(p, bin, id, &cfg);
        v[k] = json!({"ok":res.is_ok(),"detail":res.err().unwrap_or("Ready".into())});
    }
    Ok(v)
}
pub(super) fn runtime_status(p: &Paths, bin: &Path, cfg: &Value) -> R<Value> {
    let d = p.runtime()?;
    let state = if io::source(&d.join(".jarvis_line_state.json"))?.is_some() {
        runtime::status(&p.home, &d).map_err(|e| e.to_string())?
    } else {
        json!({})
    };
    let queue = io::read(&d.join("jarvis_line_audio_queue.json"))?
        .map(|b| io::obj(&b))
        .transpose()?;
    let jobs = queue
        .as_ref()
        .and_then(|v| v["jobs"].as_array())
        .map_or(0, Vec::len);
    let stopped = jarvis_line_native::integrations::rules::stopped(&state);
    let watcher = &state["__watcher__"]["pid"];
    let audio = &state["__audio_worker__"]["pid"];
    let running = audio.as_u64().is_some_and(|n| n > 0);
    let idle = !running
        && jobs == 0
        && cfg["audio_worker_idle_exit_seconds"]
            .as_f64()
            .unwrap_or(60.)
            > 0.;
    let exe = bin.join("jarvis-line.exe").is_file();
    let installed = hooks::registered(p, bin, "SessionStart").and_then(|start| {
        hooks::registered(p, bin, "PermissionRequest").map(|permission| start && permission)
    });
    let claude = claude::registered(p, bin);
    Ok(
        json!({"speech_hooks":jarvis_line_native::integrations::speech_hook_status(&state,cfg),"resume_update":state["__runtime__"]["resume_update"]["version"] == env!("CARGO_PKG_VERSION"),
        "claude_hook_error":claude.is_err(),"claude_hook_installed":claude.unwrap_or(false),
        "config":p.raw()?.1.is_some(),"hooks_json":p.codex().join("hooks.json").is_file(),"codex_hook_error":installed.is_err(),"codex_hook_installed":installed.unwrap_or(false),"watcher_script":exe,"audio_worker_script":exe,"watcher":{"stopped":stopped,"ok":!stopped && watcher.as_u64().is_some_and(|n|n>0),"pid":watcher},"audio_worker":{"ok":running||idle,"running":running,"idle_ok":idle,"pid":audio},"queue":queue.is_some(),"queue_jobs":jobs,"latest_cache":io::source(&d.join("jarvis_line_latest_messages.json"))?.is_some(),"selected_tts":cfg["tts"],"warnings":[]}),
    )
}
fn input() -> R<Value> {
    let mut bytes = Vec::new();
    std::io::stdin()
        .lock()
        .take(65537)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > 65536 {
        return Err("input exceeds 64 KiB".into());
    }
    io::obj(&bytes)
}
fn print(v: Value) -> R<u8> {
    println!("{}", serde_json::to_string_pretty(&v).unwrap());
    Ok(0)
}
fn config(p: &Paths, a: &[&str]) -> R<u8> {
    let data = p.data();
    let contract = &data["contract"];
    match a {
        ["profile", "list"] => p.profile("list", None).map(|_| 0),
        ["profile", action, name] => p.profile(action, Some(name)).map(|_| 0),
        ["prefix", args @ ..] => p.prefix(args).map(|_| 0),
        ["get"] => print(p.effective()?),
        ["get", k] => print(p.effective()?[*k].clone()),
        ["contract"] => {
            let mut v = contract.clone();
            v["config_paths"] = json!([p.primary(), p.raw()?.1.unwrap_or_else(|| p.primary())]);
            print(v)
        }
        ["defaults"] => print(data["presets"].clone()),
        ["defaults", id] => print(data["presets"].get(id).ok_or("Unknown backend")?.clone()),
        ["schema"] | ["schema", _] => {
            let mut all = json!({});
            for (id, b) in contract["backends"].as_object().unwrap() {
                let mut supports = json!({});
                for key in b["supports"].as_array().unwrap() {
                    let k = key.as_str().unwrap();
                    supports[k] = contract["fields"].get(k).cloned().unwrap_or_else(
                        || json!({"type":"unknown","description":"Backend-specific setting."}),
                    );
                }
                all[id] = json!({"description":b["description"],"supports":supports,"ignores":b["ignores"]})
            }
            if a.len() == 2 {
                print(all.get(a[1]).ok_or("Unknown backend")?.clone())
            } else {
                print(all)
            }
        }
        ["set", key, s] => {
            let cfg = p.effective()?;
            let id = cfg["tts"].as_str().ok_or("Unknown backend")?;
            if !contract["backends"][id]["supports"]
                .as_array()
                .is_some_and(|v| v.contains(&json!(key)))
                && !(id == "command" && (key.starts_with("custom_") || key.starts_with("backend_")))
            {
                return Err(format!("{key} is not supported by {id}"));
            }
            let v = match s.to_ascii_lowercase().as_str() {
                "true" => true.into(),
                "false" => false.into(),
                "null" | "none" => Value::Null,
                _ => serde_json::from_str::<Value>(s).unwrap_or_else(|_| {
                    if s.contains(',') {
                        json!(s
                            .split(',')
                            .map(str::trim)
                            .filter(|k| !k.is_empty())
                            .collect::<Vec<_>>())
                    } else {
                        json!(s)
                    }
                }),
            };
            match *key {
                "volume" | "final_chime_volume"
                    if !v.as_f64().is_some_and(|f| (0.0..=1.0).contains(&f)) =>
                {
                    return Err("expected volume between zero and one".into())
                }
                "cleanup_enabled" if !v.is_boolean() => return Err("expected boolean".into()),
                "cleanup_interval_hours" if !matches!(v.as_i64(), Some(24 | 168)) => {
                    return Err("expected 24 or 168".into())
                }
                _ => (),
            }
            let mut edits = json!({});
            edits[*key] = v;
            crate::update_settings::validate_edit(&edits)?;
            p.save(&edits, None, false)?;
            println!("Set {key} = {}", edits[*key]);
            Ok(0)
        }
        _ => Err("Unsupported config arguments".into()),
    }
}
fn tts(p: &Paths, bin: &Path, id: &str, options: &[&str], from_install: bool) -> R<u8> {
    let mut c = p.effective()?;
    let mut edit = json!({"tts":id});
    for pair in options.chunks(2) {
        let [opt, value] = pair else {
            return Err("Missing option value".into());
        };
        let key = match (id, *opt) {
            ("command", "--command") => "command",
            ("command", "--player") => "player",
            ("command", "--mode") if matches!(*value, "file" | "play") => "command_mode",
            ("kokoro", "--model-path") => "model_path",
            ("kokoro", "--voices-path") => "voices_path",
            ("kokoro", "--voice") => "voice",
            ("kokoro", "--lang") => "lang",
            _ => return Err("Unknown voice option".into()),
        };
        let value = if matches!(key, "command" | "player") {
            parse_argv(value)?
        } else {
            json!(value)
        };
        c[key] = value.clone();
        edit[key] = value;
    }
    if matches!(id, "piper" | "kokoro") {
        edit.as_object_mut().unwrap().extend(
            models::selection(p, bin, id, &c, from_install)?
                .as_object()
                .unwrap()
                .clone(),
        )
    } else {
        backend(p, bin, id, &c)?
    }
    p.save(&edit, None, false)?;
    println!("Selected TTS: {id}");
    Ok(0)
}
fn inspect(p: &Paths, bin: &Path, a: &[&str]) -> R<Value> {
    let mut i = a.iter();
    let mut lang = None;
    let mut with_status = false;
    let mut known_catalog = None;
    while let Some(s) = i.next() {
        match *s {
            "--json" => (),
            "--language" => lang = Some(*i.next().ok_or("missing language")?),
            "--with-status" => with_status = true,
            "--known-catalog" => known_catalog = Some(*i.next().ok_or("missing catalog revision")?),
            _ => return Err("Unknown setup inspect option".into()),
        }
    }
    if with_status {
        setup::desktop(p, bin, lang, known_catalog)
    } else if known_catalog.is_some() {
        Err("--known-catalog requires --with-status".into())
    } else {
        setup::inspect(p, bin, lang)
    }
}
fn capabilities(p: &Paths, id: Option<&str>) -> R<u8> {
    let data = p.data();
    let all = data["contract"]["backends"]
        .as_object()
        .ok_or("Invalid backend contract")?;
    if id.is_some_and(|s| !all.contains_key(s)) {
        return Err("Unknown preset".into());
    }
    for (name, b) in all.iter().filter(|(k, _)| id.is_none_or(|s| s == *k)) {
        println!("{name}\n  {}", b["description"].as_str().unwrap_or(""));
        for key in ["supports", "ignores"] {
            let fields = b[key]
                .as_array()
                .ok_or("Invalid backend contract")?
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>();
            println!("  {key}: {}", fields.join(", "));
        }
    }
    Ok(0)
}
pub(super) fn execute(p: &Paths, bin: &Path, a: &[&str]) -> R<u8> {
    match a{
        ["setup","inspect",flags @ ..]=>match inspect(p,bin,flags){Ok(v)=>print(v),Err(e)=>{println!("{}",json!({"version":1,"ok":false,"error":e}));Ok(2)}},
        ["setup","apply",flags @ ..] if flags.iter().all(|f|matches!(*f,"--stdin"|"--json"|"--managed"))=>{
            if !flags.contains(&"--stdin") || !flags.contains(&"--json"){println!("{}",json!({"version":1,"ok":false,"error":"setup apply requires --stdin --json"}));return Ok(2)}
            let (n,v)=setup::apply(p,bin,input());println!("{v}");Ok(n)}
        ["setup","--default",rest @ ..]|["init",rest @ ..]=>super::agent::init(p,bin,rest,a[0]=="setup"),
        ["setup"]|["setup","--test"]=>super::agent::wizard(p,bin,a.contains(&"--test")),
        ["instructions",action,rest @ ..]=>super::agent::instructions(p,action,rest),
        ["integrations","get","--json"]=>print(claude::snapshot(p,bin)?),
        ["integrations","patch","--stdin","--json"]=>print(claude::patch(p,bin,&input()?)?),
        ["install","claude"]=>{
            claude::install(p,bin)?;
            println!("Installed or refreshed Claude Code SessionStart, Stop and PermissionRequest hooks.");
            Ok(0)
        }
        ["uninstall","claude"]|["uninstall","claude","--if-owned"]=>{
            let n=claude::uninstall(p,bin,a.len()==3)?;
            println!("Removed {n} Claude Code hook(s).");
            Ok(0)
        }
        ["config",rest @ ..]=>config(p,rest),
        [op @ ("install"|"uninstall"),"codex"]=>{let n=hooks::edit(p,bin,*op=="install")?;if *op=="install"{println!("Installed or refreshed Codex SessionStart and PermissionRequest hooks.")}else{println!("Removed {n} Codex hook(s).")}Ok(0)}
        ["tts","use",id,rest @ ..]=>tts(p,bin,id,rest,false),
        ["tts","capabilities",rest @ ..] if rest.len()<=1=>capabilities(p,rest.first().copied()),
        [id @ ("kokoro"|"piper"),op @ ("status"|"verify")]=>{backend(p,bin,id,&p.effective()?)?;println!("{}: {}",if *id=="piper"{"Piper"}else{"Kokoro"},if *op=="verify"{"verified"}else{"ready"});Ok(0)}
        ["kokoro","download",flags @ ..]|["piper","install",flags @ ..] if flags.iter().all(|f|*f=="--accept-license"||(*f=="--force"&&a[0]=="kokoro"))=>{models::install(p,a[0],flags.contains(&"--accept-license"))?;println!("Verified {} model files.",a[0]);Ok(0)}
        ["kokoro","configure",flags @ ..]=>tts(p,bin,"kokoro",flags,false),
        ["kokoro","install-deps"]=>{println!("Native dependencies are bundled in the portable runtime.");Ok(0)}
        ["voice","preferences","--json"]=>print(super::voice_preferences::inspect(p,bin)?),
        ["voice","preferences","apply","--stdin","--json"]=>{super::voice_preferences::apply(p,bin,&input()?)?;print(json!({"ok":true}))}
        ["voice","list"]|["voice","list","--json"]=>{let c=p.effective()?;print(json!({"version":1,"ok":true,"detail":"","models":[models::row(p,"kokoro",&c)?,models::row(p,"piper",&c)?]}))}
        ["voice","uninstall-data","--review","--json"]=>print(super::uninstall_data::review(p)?),
        ["voice","uninstall-data","--yes","--stdin","--json"]=>print(super::uninstall_data::remove(p,&input()?["review"])?),
        ["voice","uninstall",id,flags @ ..]=>{
            if !flags.contains(&"--yes") || !flags.iter().all(|f|matches!(*f,"--yes"|"--json")){return Err("Confirmation required: pass --yes.".into())}
            let s=models::remove(p,id)?;if flags.contains(&"--json"){print(json!({"version":1,"ok":true,"detail":s}))}else{println!("{s}");Ok(0)}}
        ["voice","uninstall-app",..]=>Err("The Windows portable CLI cannot verify ownership of an application bundle. No files were removed. Use uninstall codex and voice uninstall for explicitly owned items.".into()),
        ["doctor", flags @ ..] if flags.iter().all(|f| matches!(*f, "--json" | "--fix")) => {
            let mut v = health(p, bin)?;
            if flags.contains(&"--json") {
                return print(v);
            }
            if flags.contains(&"--fix") {
                lifecycle(bin, "restart")?;
                v = health(p, bin)?;
            }
            println!("Jarvis Line doctor");
            for k in ["watcher", "audio_worker", "kokoro", "piper", "system_tts", "command_tts"] {
                println!("[{}] {k}", if v[k]["ok"] == true { "OK" } else { "WARN" });
            }
            println!("Selected TTS: {}", v["selected_tts"].as_str().unwrap_or("unknown"));
            Ok(0)
        }
        ["status"]|["status","--json"]=>{let v=health(p,bin)?;if a.len()>1{return print(v)}let c=p.effective()?;let cache=io::read(&p.runtime()?.join("jarvis_line_latest_messages.json"))?.map(|b|io::obj(&b)).transpose()?.and_then(|v|v["sessions"].as_object().map(|s|s.len())).unwrap_or(0);
            println!("Jarvis Line status\ntts: {}\nwatcher: {} {}\naudio_worker: {} {}\naudio_worker_rss_mb: n/a\naudio_worker_idle_exit_seconds: {}\naudio_worker_max_rss_mb: {}\nqueue_jobs: {}\ncached_sessions: {cache}\nspeak_mode: {}",v["selected_tts"].as_str().unwrap_or("unknown"),if v["watcher"]["ok"]==true{"running"}else{"stopped"},v["watcher"]["pid"],if v["audio_worker"]["running"]==true{"running"}else{"stopped"},v["audio_worker"]["pid"],c["audio_worker_idle_exit_seconds"],c["audio_worker_max_rss_mb"],v["queue_jobs"],c["speak_mode"].as_str().unwrap_or("final_only"));Ok(0)}
        ["diagnostics",args @ ..]=>super::diagnostics::run(p,bin,args),
        ["migrate-config"]=>Err("Use storage migrate --preview. Original files are kept.".into()),
        _=>Err("Unsupported Windows management arguments; no action taken.".into())
    }
}
pub fn run(a: &[&str], bin: &Path) -> Option<R<u8>> {
    if a == ["config", "patch"] {
        return Some(input().and_then(|v| super::patch_config(&v)).map(|_| 0));
    }
    if !matches!(
        a.first(),
        Some(
            &("setup"
                | "init"
                | "instructions"
                | "integrations"
                | "doctor"
                | "status"
                | "config"
                | "migrate-config"
                | "diagnostics"
                | "voice"
                | "tts"
                | "piper"
                | "kokoro"
                | "install"
                | "uninstall")
        )
    ) {
        return None;
    }
    Some(match Paths::load().and_then(|p| execute(&p, bin, a)) {
        Err(e) if a.contains(&"--json") => {
            println!("{}", json!({"version":1,"ok":false,"error":e,"detail":e}));
            Ok(1)
        }
        r => r,
    })
}
