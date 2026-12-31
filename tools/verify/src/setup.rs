use super::*;

pub fn verify(home: &Home) -> Result<()> {
    verify_bundle(home, false)
}

// Explicit start must launch the listener even before the first transcript.
// This checks only local runtime health, never hook approval or audible delivery.
fn listening_without_work(step: &Value) -> bool {
    let status = &step["result"]["result"];
    step["name"] == "doctor"
        && step["status"] == "healthy-for-requested-scope"
        && step["result"]["runtime_ok"] == true
        && status["codex_hook_installed"] == true
        && status["watcher"]["ok"] == true
        && status["watcher"]["stopped"] == false
        && status["audio_worker"]["running"] == false
        && status["queue_jobs"] == 0
}

#[test]
fn setup_requires_an_installed_hook_a_live_listener_and_an_empty_queue() {
    let step = json!({"name":"doctor","status":"healthy-for-requested-scope","result":{
        "runtime_ok":true,"result":{"codex_hook_installed":true,"queue_jobs":0,
        "watcher":{"ok":true,"stopped":false},"audio_worker":{"running":false}}}});
    assert!(listening_without_work(&step));
    for (path, value) in [
        ("/status", json!("waiting-for-codex-session")),
        ("/result/result/codex_hook_installed", json!(false)),
        ("/result/result/watcher/ok", json!(false)),
        ("/result/result/watcher/stopped", json!(true)),
        ("/result/result/queue_jobs", json!(1)),
        ("/result/result/audio_worker/running", json!(true)),
    ] {
        let mut bad = step.clone();
        *bad.pointer_mut(path).unwrap() = value;
        assert!(!listening_without_work(&bad), "{path}");
    }
}

pub fn verify_bundle(home: &Home, preview: bool) -> Result<()> {
    let support = home.account.join("Library/Application Support/Jarvis Line");
    for sub in "setup init voice install uninstall start stop restart status queue config tts kokoro piper instructions emit logs trace cleanup diagnostics doctor support-report storage update".split_whitespace(){
        home.run(&[sub,"--help"],None)?;
    }
    let inspect = home.inspect()?;
    let options = inspect["backend_options"]
        .as_array()
        .context("missing backend_options")?;
    ensure!(
        inspect["needs_setup"] == true
            && inspect["environment"]["system_tts_ready"] == true
            && inspect["environment"]["kokoro_ready"] == false,
        "unexpected clean setup: {inspect}"
    );
    ensure!(
        options.iter().any(|v| v["id"] == "piper"
            && v["available"] == true
            && v["requires_install"] == true
            && v["ready"] == false),
        "unexpected Piper availability"
    );
    let apply = ["setup", "apply", "--stdin", "--json"];
    let mut denied = plan();
    denied["tts"] = json!("piper");
    denied["install_piper"] = json!(true);
    let (ok, out, _) = home.call(&apply, Some(denied))?;
    ensure!(
        !ok && serde_json::from_str::<Value>(&out)?["ok"] == false,
        "missing license not rejected"
    );
    let voices = support.join("Voices");
    let config = support.join("config.json");
    ensure!(
        !voices.exists() && !config.exists(),
        "unlicensed setup wrote managed files"
    );
    let applied = home.json(&apply, Some(plan()))?;
    ensure!(
        applied["ok"] == true
            && applied["instruction"]["text"]
                .as_str()
                .is_some_and(|s| !s.is_empty()),
        "setup did not provide instructions: {applied}"
    );
    let codex = home.account.join(".codex");
    let hook = codex.join("hooks.json");
    absent(home.path(), "AGENTS.md")?;
    ensure!(!hook.exists(), "unexpected hooks");
    let inspect = home.inspect()?;
    ensure!(
        inspect["needs_setup"] == false
            && inspect["current"]["tts"] == "system"
            && inspect["environment"]["kokoro_ready"] == false
            && config.is_file()
            && !voices.exists(),
        "unexpected system setup: {inspect}"
    );
    println!("macos_clean_home_setup_ok");
    let mut watcher_started = false;
    if [
        "/Applications/Codex.app/Contents/Resources/codex",
        "/Applications/ChatGPT.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS/codex",
    ]
    .iter()
    .any(|p| Path::new(p).is_file())
    {
        let result = (|| -> Result<()> {
            let mut p = plan();
            p["agent_target"] = json!("codex");
            p["install_codex_hook"] = json!(true);
            p["start_runtime"] = json!(true);
            let applied = home.json(&apply, Some(p))?;
            ensure!(
                applied["ok"] == true
                    && applied["steps"]
                        .as_array()
                        .context("missing steps")?
                        .iter()
                        .any(listening_without_work),
                "unexpected connection: {applied}"
            );
            let hooks: Value = serde_json::from_slice(&fs::read(&hook)?)?;
            let cmd = shlex::split(
                hooks["hooks"]["SessionStart"][0]["hooks"][0]["command"]
                    .as_str()
                    .context("missing hook command")?,
            )
            .context("invalid hook quoting")?;
            let (exe, args) = cmd.split_first().context("empty hook")?;
            ensure!(
                Path::new(exe).parent() == home.cli.parent(),
                "hook outside bundle: {exe}"
            );
            let (ok, _, err) = capture(home.cmd(Path::new(exe)).args(args), b"{}", 30)?;
            ensure!(ok, "hook failed: {err}");
            absent(home.path(), "AGENTS.md")?;
            Ok(())
        })();
        if result.is_err() {
            let _ = home.run(&["stop"], None);
        }
        result?;
        watcher_started = true;
        println!("macos_codex_connection_ok");
    }
    fs::create_dir_all(&codex)?;
    let instructions = codex.join("AGENTS.md");
    fs::write(&instructions, "My instructions\n")?;
    let mut prior: Value =
        serde_json::from_slice(&optional(&hook)?.unwrap_or_else(|| br#"{"hooks":{}}"#.to_vec()))?;
    let foreign = json!({"hooks":[{"type":"command","command":"/usr/bin/true"}]});
    let starts = &mut prior["hooks"]["SessionStart"];
    if starts.is_null() {
        *starts = json!([]);
    }
    starts
        .as_array_mut()
        .context("invalid SessionStart")?
        .push(foreign.clone());
    fs::write(&hook, serde_json::to_vec(&prior)?)?;
    let previous_config = fs::read(&config)?;
    if preview {
        let previous_hooks = fs::read(&hook)?;
        let (ok, out, _) = home.call(&["voice", "uninstall-app", "--yes", "--json"], None)?;
        let reply: Value = serde_json::from_str(&out)?;
        ensure!(
            !ok && reply["ok"] == false
                && reply["detail"] == "Run Uninstall from the signed macOS app.",
            "preview must refuse stable app removal"
        );
        ensure!(
            fs::read(&config)? == previous_config
                && fs::read(&hook)? == previous_hooks
                && fs::read_to_string(&instructions)? == "My instructions\n",
            "preview removal attempt changed the account"
        );
        if watcher_started {
            home.run(&["stop"], None)?;
        }
        println!("macos_preview_keeps_stable_installation_ok");
        return Ok(());
    }
    ensure!(
        home.json(&["voice", "uninstall-app", "--yes", "--json"], None)?["ok"] == true,
        "uninstall failed"
    );
    let remaining: Value = serde_json::from_slice(&fs::read(&hook)?)?;
    ensure!(
        fs::read_to_string(instructions)? == "My instructions\n"
            && remaining["hooks"]["SessionStart"] == json!([foreign])
            && fs::read(&config)? == previous_config,
        "uninstall did not preserve user-owned data"
    );
    println!("macos_clean_uninstall_ok");
    Ok(())
}

pub fn sessions(home: &Home) -> Result<()> {
    let sessions = home.account.join(".codex/sessions");
    fs::create_dir_all(&sessions)?;
    let files =
        [1, 2].map(|i| sessions.join(format!("rollout-00000000-0000-4000-8000-{i:012}.jsonl")));
    for p in &files {
        fs::File::create(p)?;
    }
    let sink = home.path().join("spoken.txt");
    home.config(json!({"tts":"command","command":["/bin/sh","-c","printf '%s\\n' \"$2\" >> \"$1\"","sink",sink,"{text}"],"fallback_tts":null,"warm_tts":false,"final_chime_enabled":false,"speak_mode":"commentary_and_final","audio_worker_idle_exit_seconds":2}))?;
    let paths = home.json(&["storage", "paths", "--json"], None)?;
    let root = |name: &str| -> Result<&Path> {
        let p = Path::new(paths[name].as_str().context("missing runtime directory")?);
        ensure!(
            p.starts_with(&home.account)
                && !p.components().any(|c| c == std::path::Component::ParentDir),
            "runtime outside test home"
        );
        Ok(p)
    };
    let runtime = root("active_runtime")?;
    let logs = root("active_logs")?;
    ensure!(
        runtime != logs && runtime == root("runtime")? && logs == root("logs")?,
        "unexpected legacy runtime"
    );
    let state = || -> Result<Value> {
        Ok(serde_json::from_slice(
            &optional(&runtime.join(".jarvis_line_state.json"))?.unwrap_or_else(|| b"{}".to_vec()),
        )?)
    };
    home.running(||{
        until("watcher did not attach to both chats",||Ok(optional(&logs.join("jarvis_line_watcher.log"))?.is_some_and(|b|String::from_utf8_lossy(&b).matches("watch-add ").count()>=2)))?;
        for (p,(phase,text)) in files.iter().zip([("commentary","First status."),("final_answer","Second status.")]){
            let record=json!({"type":"response_item","payload":{"type":"message","role":"assistant","phase":phase,"content":[{"type":"output_text","text":format!("Jarvis line: {text}")}]}});
            writeln!(fs::OpenOptions::new().append(true).open(p)?,"{record}")?;
        }
        deliveries(&sink,["First status.","Second status."])?;
        until("worker did not exit after draining",||Ok(state()?.get("__audio_worker__").is_none()))
    })?;
    until("temporary runtime did not stop", || {
        let s = state()?;
        Ok(s.get("__watcher__").is_none() && s.get("__audio_worker__").is_none())
    })?;
    deliveries(&sink, ["First status.", "Second status."])?;
    println!("macos_two_session_delivery_ok");
    Ok(())
}
