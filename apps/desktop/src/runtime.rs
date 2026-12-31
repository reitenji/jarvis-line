//! The desktop process never opens or rewrites a Jarvis profile. The same local
//! CLI that owns the watcher validates and persists settings on both platforms.
//! Run execute() off the GPUI thread, serializing mutations with foreground reads.
use serde_json::{Value, json};
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::{
    ffi::OsString,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

pub(crate) mod backup;
mod codex_hooks;
mod download;
mod mac;
mod profile_checks;
pub(crate) use download::Transfer;
mod settings;
pub(crate) use settings::{local_voice, voice_field};
#[cfg(test)]
mod tests;

type Result<T> = std::result::Result<T, String>;

pub(crate) fn millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn interruption(minutes: Option<u32>, now: u64) -> Result<Value> {
    let mut patch = json!({"silence_before_ms":now});
    if let Some(n) = minutes {
        if !matches!(n, 0 | 15 | 30 | 60) {
            return Err("Choose 15, 30 or 60 minutes.".into());
        }
        patch["snooze_until_ms"] = if n == 0 {
            0
        } else {
            now.saturating_add(u64::from(n) * 60_000)
        }
        .into();
    }
    Ok(patch)
}

#[test]
fn stop_does_not_cancel_a_snooze_and_resume_discards_stale_work() {
    assert_eq!(
        interruption(None, 10).unwrap(),
        json!({"silence_before_ms":10})
    );
    for n in [15, 30, 60] {
        assert_eq!(
            interruption(Some(n), 10).unwrap()["snooze_until_ms"],
            10 + n * 60_000
        );
    }
    assert_eq!(
        interruption(Some(0), 11).unwrap(),
        json!({"snooze_until_ms":0,"silence_before_ms":11})
    );
    assert!(interruption(Some(1), 10).is_err());
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Assistant {
    Codex,
    Claude,
    Antigravity,
}

impl Assistant {
    pub fn setup_target(request: &Value) -> Result<Self> {
        match request.get("agent_target") {
            None => Ok(Self::Codex),
            Some(target) if target == "codex" => Ok(Self::Codex),
            Some(target) if target == "claude" => Ok(Self::Claude),
            Some(target) if target == "antigravity" => Ok(Self::Antigravity),
            _ => Err("Choose Codex, Claude Code or Antigravity in Setup Assistant.".into()),
        }
    }
    pub fn instruction_file(self) -> &'static str {
        match self {
            Self::Codex => "AGENTS.md",
            Self::Claude => "CLAUDE.md",
            Self::Antigravity => "AGENTS.md",
        }
    }
    pub fn hook_key(self) -> &'static str {
        match self {
            Self::Codex => "install_codex_hook",
            Self::Claude => "install_claude_hook",
            Self::Antigravity => "install_antigravity_hook",
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
            Self::Antigravity => "antigravity",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::Claude => "Claude Code",
            Self::Antigravity => "Antigravity",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Devices,
    Interrupt(Option<u32>),
    Inspect,
    ResumeUpdate,
    Listen(bool),
    PreviewVoice(Value),
    CheckUpdate,
    InstallUpdate(String),
    Maintenance,
    Diagnostics,
    Recover(String),
    Storage(bool),
    VoiceOptions,
    ProfileVoices,
    Library(Value),
    SaveVoice(Value),
    /// Dispatch only after a user explicitly accepts the selected model license.
    Download(String),
    RemoveVoice(String),
    Save(Value),
    Setup(Value),
    Integrations,
    Connect(Assistant, bool),
    Instructions(String),
    CheckHooks,
    PluginSetup,
    File(String),
}

pub(crate) fn library_voice(row: &Value) -> Option<Value> {
    if row["ready"] != true {
        return None;
    }
    model_voice(row)
}

pub(crate) fn model_voice(row: &Value) -> Option<Value> {
    let profile = &row["profile"];
    match row["engine"].as_str() {
        Some("piper") => Some(
            json!({"tts":"piper","piper_model_path":row["model"],"piper_managed":row["managed"],"piper_length_scale":profile["piper_length_scale"]}),
        ),
        Some("kokoro") => Some(
            json!({"tts":"kokoro","model_path":row["model"],"voices_path":row["bank"],"voice":profile["voice"],"lang":profile["lang"],"speed":profile["speed"]}),
        ),
        _ => None,
    }
}

impl Action {
    pub fn instruction_preview(agent: Assistant, cfg: &Value) -> String {
        crate::speech_profiles::instruction_text(cfg, agent.id(), true)
    }

    pub fn instructions(agent: Assistant, cfg: &Value) -> Self {
        Self::Instructions(Self::instruction_preview(agent, cfg))
    }
}

fn resolve(exe: &Path, mut args: impl Iterator<Item = OsString>) -> Result<PathBuf> {
    let mut custom = None;
    while let Some(arg) = args.next() {
        if arg == "--runtime" {
            if custom.is_some() {
                return Err("Specify --runtime only once.".into());
            }
            let file = PathBuf::from(
                args.next()
                    .ok_or("--runtime requires an absolute executable path.")?,
            );
            if !file.is_absolute()
                || cfg!(windows)
                    && !file
                        .extension()
                        .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
            {
                return Err("Use an absolute path to the native runtime executable.".into());
            }
            custom = Some(file);
        }
    }
    if let Some(file) = custom {
        return Ok(file);
    }
    let parent = exe
        .parent()
        .ok_or("Cannot locate the Jarvis Line app folder.")?;
    if cfg!(target_os = "macos") && parent.ends_with("Contents/MacOS") {
        Ok(parent
            .parent()
            .unwrap()
            .join("Resources/runtime/bin/jarvis-line"))
    } else {
        Ok(parent.join(if cfg!(windows) {
            "bin/jarvis-line.exe"
        } else {
            "bin/jarvis-line"
        }))
    }
}

struct Runtime(PathBuf);

fn first_voice(view: &Value, prefer_piper: bool) -> Option<&'static str> {
    if view["config_exists"] != false {
        return None;
    }
    if prefer_piper
        && view["current"]["line_language"] == "English"
        && view["backend_options"].as_array().is_some_and(|options| {
            options
                .iter()
                .any(|o| o["id"] == "piper" && o["available"] == true)
        })
    {
        return Some("piper");
    }
    Some("system")
}

fn packaged_piper_default() -> bool {
    if !cfg!(windows) {
        return false;
    }
    static PREFER: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *PREFER.get_or_init(|| {
        std::env::current_exe()
            .ok()
            .and_then(|p| std::fs::read(p.with_file_name("desktop.json")).ok())
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .is_some_and(|v| v["first_run_piper"] == true)
    })
}

// The CLI's revision covers voice files, dependencies, language and backend
// changes. Only cache availability for that revision, never the live profile.
#[derive(Default)]
struct Catalog {
    revision: String,
    options: Value,
    environment: Value,
}

impl Catalog {
    fn refresh(&mut self, report: &mut Value) -> Result<()> {
        if report["backend_options"].is_array() {
            self.revision = report["catalog"].as_str().unwrap_or_default().to_owned();
            self.options.clone_from(&report["backend_options"]);
            self.environment.clone_from(&report["environment"]);
        } else if !self.revision.is_empty() && report["catalog"] == self.revision {
            report["backend_options"].clone_from(&self.options);
            report["environment"].clone_from(&self.environment);
        } else {
            return Err("Voice availability is missing from the setup response.".into());
        }
        Ok(())
    }
}

pub fn execute(action: Action) -> Result<Value> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let path = resolve(&exe, std::env::args_os().skip(1))?;
    if !path.is_file() {
        return Err("The bundled Jarvis Line runtime is missing. Restore the complete app package or specify --runtime with its full path.".into());
    }
    Runtime(path).execute(action)
}

impl Runtime {
    fn invoke(&self, args: &[&str], input: Option<&Value>) -> Result<(String, i32)> {
        let bytes = input
            .map(serde_json::to_vec)
            .transpose()
            .map_err(|e| e.to_string())?;
        if bytes.as_ref().is_some_and(|b| b.len() > 65_536) {
            return Err("The settings exceed the 64 KiB runtime limit.".into());
        }
        let mut cmd = Command::new(&self.0);
        #[cfg(windows)]
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
        let mut child = cmd
            .args(args)
            .stdin(if input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Could not start the speech runtime. {e}"))?;
        if let Some(bytes) = bytes
            && let Err(e) = child.stdin.take().unwrap().write_all(&bytes)
        {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("Could not send the settings. {e}"));
        }
        let output = child.wait_with_output().map_err(|e| e.to_string())?;
        let code = output.status.code().unwrap_or(-1);
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if code != 0 && !(args == ["update", "check"] && code == 10) {
            let report = serde_json::from_str::<Value>(&stdout).unwrap_or_default();
            let stderr = String::from_utf8_lossy(&output.stderr);
            let message = report["error"]
                .as_str()
                .or_else(|| report["summary"].as_str())
                .or_else(|| report["detail"].as_str())
                .or_else(|| stderr.trim().lines().next())
                .unwrap_or("The runtime could not complete this request.");
            return Err(message.chars().take(430).collect());
        }
        Ok((stdout, code))
    }

    fn json(&self, args: &[&str], input: Option<&Value>) -> Result<Value> {
        let (text, _) = self.invoke(args, input)?;
        let v: Value =
            serde_json::from_str(&text).map_err(|_| "Invalid JSON response from Jarvis Line.")?;
        if !v.is_object() || v["ok"] == false {
            return Err(v["error"]
                .as_str()
                .unwrap_or("The runtime could not complete this request.")
                .into());
        }
        Ok(v)
    }

    fn simple(&self, args: &[&str]) -> Result<Value> {
        self.invoke(args, None).map(|_| json!({"ok":true}))
    }

    fn execute(&self, action: Action) -> Result<Value> {
        use Action::*;
        if cfg!(target_os = "macos")
            && mac::needs_move(&self.0)
            && matches!(
                &action,
                Listen(true)
                    | ResumeUpdate
                    | InstallUpdate(_)
                    | Recover(_)
                    | Setup(_)
                    | Interrupt(_)
                    | Save(_)
                    | SaveVoice(_)
                    | Library(_)
                    | RemoveVoice(_)
                    | Download(_)
                    | Connect(..)
                    | PluginSetup
            )
        {
            return Err("Quit Jarvis Line, drag the app to Applications in Finder, then open that copy to continue.".into());
        }
        match action {
            Inspect => self.inspect(),
            ResumeUpdate => self.simple(&["watcher", "--resume-after-update"]),
            Devices => self.json(&["audio", "devices", "--json"], None),
            #[cfg(target_os = "macos")]
            Interrupt(None) => self.json(&["watcher", "--stop-speaking"], None),
            Interrupt(minutes) => {
                let changes = interruption(minutes, millis())?;
                self.invoke(&["config", "patch"], Some(&changes))?;
                Ok(changes)
            }
            Listen(start) => self.simple(&[if start { "start" } else { "stop" }]),
            PreviewVoice(draft) => self.json(&["voice", "library", "--stdin"], Some(&draft)),
            CheckUpdate => crate::updater::check(),
            InstallUpdate(tag) => {
                if std::env::args_os().any(|a| a == "--runtime") {
                    return Err(
                        "Open the packaged app without a runtime override to update.".into(),
                    );
                }
                let mut paused = false;
                let result = crate::updater::install(&tag, || {
                    // The runtime snapshots the watcher under lock after verification.
                    paused = true;
                    self.simple(&["watcher", "--pause-for-update", &tag])?;
                    Ok(())
                });
                if let Err(error) = &result
                    && paused
                    && self
                        .simple(&["watcher", "--rollback-update", &tag])
                        .is_err()
                {
                    return Err(format!("{error} Check listening in Overview."));
                }
                result
            }
            Maintenance if cfg!(windows) => self.json(&["maintenance", "tick", "--json"], None),
            Maintenance => self.mac_maintenance(),
            Diagnostics => self.json(&["diagnostics", "snapshot", "--json"], None),
            Recover(op) => {
                if !matches!(
                    op.as_str(),
                    "restart-runtime" | "prune-expired"
                ) {
                    return Err("Unknown recovery action.".into());
                }
                let mut response = self.json(&["diagnostics", "recover", &op, "--json"], None)?;
                if !response["snapshot"].is_object() {
                    return Err("Missing recovery status.".into());
                }
                Ok(response["snapshot"].take())
            }
            Storage(clean) => self.json(
                &["cleanup", if clean { "run" } else { "status" }, "--json"],
                None,
            ),
            VoiceOptions => self.voices(),
            ProfileVoices => {
                let mut inventory = self.json(
                    &["voice", "library", "--stdin"],
                    Some(&json!({"op":"list"})),
                )?;
                if cfg!(windows) {
                    let mut voices = self.json(&["voice", "preferences", "--json"], None)?;
                    inventory["system"] = voices["options"]["system_voice"].take();
                    inventory["languages"] = voices["system_languages"].take();
                    inventory["voice_list_error"] = voices["voice_list_error"].is_string().into();
                } else if let Some(voices) = mac::system_voices() {
                    for (name, language) in &voices {
                        inventory["languages"][name] = language.clone().into();
                    }
                    inventory["system"] = voices
                        .into_iter()
                        .map(|(name, _)| Value::from(name))
                        .collect();
                } else {
                    inventory["voice_list_error"] = true.into();
                }
                let cfg = self.json(&["config", "get"], None)?;
                let default = match cfg["tts"].as_str() {
                    Some("system") => json!({"tts":"system","system_voice":cfg["system_voice"]}),
                    Some("macos") => json!({"tts":"system","system_voice":cfg["macos_voice"]}),
                    _ => inventory["items"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find(|r| r["active"] == true)
                        .and_then(library_voice)
                        .unwrap_or(Value::Null),
                };
                for agent in ["codex", "claude", "antigravity"] {
                    let path = &cfg[format!("{agent}_piper_model")];
                    inventory["initial"][agent] = if path.as_str().is_some_and(|s| !s.is_empty()) {
                        json!({"tts":"piper","piper_model_path":path,"piper_managed":false,"piper_length_scale":cfg["piper_length_scale"].as_f64().unwrap_or(1.25)})
                    } else {
                        default.clone()
                    };
                }
                inventory["account_rules"] = profile_checks::account_rules();
                Ok(inventory)
            }
            Library(request) => self.json(&["voice", "library", "--stdin"], Some(&request)),
            SaveVoice(input) => self.save_voice(&input),
            Download(_) => Err("A confirmed transfer is required.".into()),
            RemoveVoice(id) => {
                if !matches!(id.as_str(), "piper" | "kokoro") {
                    return Err("Unsupported managed voice.".into());
                }
                self.json(&["voice", "uninstall", &id, "--yes", "--json"], None)
            }
            Save(edit) => self.save(&edit),
            Setup(review) => {
                let current = self.inspect()?;
                let request = settings::reviewed(&review, &current["current"])?;
                self.setup(&request, &json!({}))
            }
            Integrations => self.integrations(),
            Connect(agent, install) => {
                self.simple(&[if install { "install" } else { "uninstall" }, agent.id()])?;
                self.integrations()
            }
            Instructions(text) => Ok(text.into()),
            CheckHooks => Ok(codex_hooks::check(&self.0).unwrap_or_else(|| {
                json!({"session":"unknown","summary":"Could not verify hook status. Open /hooks in Codex to review the commands."})
            })),
            PluginSetup => self.plugin_setup(),
            File(key) => self.file(&key),
        }
    }

    fn inspect(&self) -> Result<Value> {
        let args = [
            "setup",
            "inspect",
            "--language",
            "English",
            "--json",
            "--with-status",
        ];
        let mut data = if cfg!(windows) {
            use std::sync::{LazyLock, Mutex};
            static CATALOG: LazyLock<Mutex<Catalog>> = LazyLock::new(Mutex::default);
            let mut catalog = CATALOG
                .lock()
                .map_err(|_| "Cannot read the voice catalog.")?;
            let mut args = args.to_vec();
            if !catalog.revision.is_empty() {
                args.extend(["--known-catalog", catalog.revision.as_str()]);
            }
            let mut view = self.json(&args, None)?;
            catalog.refresh(&mut view)?;
            view
        } else {
            self.json(&args, None)?
        };
        if data["version"] != 1
            || !data["current"].is_object()
            || !data["current"]["volume_percent"].is_number()
            || !data["status"].is_object()
            || !data["config_exists"].is_boolean()
            || !data["backend_options"].is_array()
            || !data["ui_options"].is_object()
        {
            return Err("This runtime does not support the desktop setup protocol.".into());
        }
        if let Some(tts) = first_voice(&data, packaged_piper_default()) {
            data["current"]["tts"] = tts.into();
        }
        static VERSION: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        if data["runtime_version"].is_string() {
            return Ok(data);
        }
        if let Some(version) = VERSION.get() {
            data["runtime_version"] = json!(version);
        } else if let Ok((out, 0)) = self.invoke(&["--version"], None)
            && let Some(version) = out.trim().strip_prefix("jarvis-line ")
            && version.len() <= 36
            && version
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ".-+".contains(ch))
        {
            let _ = VERSION.set(version.to_owned());
            data["runtime_version"] = json!(version);
        }
        Ok(data)
    }

    fn integrations(&self) -> Result<Value> {
        let state = self.json(&["integrations", "get", "--json"], None)?;
        for source in ["codex", "claude"] {
            let fields = &state[source];
            if !fields["registered"].is_boolean()
                || !fields["enabled"].is_boolean()
                || !fields["subagents"].is_boolean()
                || !fields["speak_mode"].is_string()
            {
                return Err(
                    "This runtime did not return the expected integration settings.".into(),
                );
            }
        }
        Ok(state)
    }

    fn setup(&self, review: &Value, edited: &Value) -> Result<Value> {
        let plan = settings::make_plan(review, cfg!(windows))?;
        let mut extra = if cfg!(windows) {
            json!({})
        } else {
            settings::mac_extras(edited)?
        };
        for key in crate::desktop_settings::defaults()
            .as_object()
            .unwrap()
            .keys()
        {
            if let Some(v) = edited.get(key) {
                extra[key] = v.clone();
            }
        }
        let receipt = self.json(
            &["setup", "apply", "--stdin", "--json", "--managed"],
            Some(&plan),
        )?;
        if receipt["ok"] != true {
            return Err("Setup did not complete.".into());
        }
        // macOS setup accepts only the guided fields. Keep independent speech,
        // volume and scheduling edits by applying the remaining reviewed fields.
        if extra != json!({}) {
            self.invoke(&["config", "patch"], Some(&extra))
                .map_err(|e| {
                    format!("Setup finished, but additional settings could not be saved. {e}")
                })?;
        }
        Ok(receipt)
    }

    fn save(&self, request: &Value) -> Result<Value> {
        let live = self.inspect()?;
        let edit = settings::changes(request, &live["current"])?;
        let patch = settings::patch(&edit)?;
        let draft = settings::merge(&live["current"], &edit);
        if (edit.get("tts").is_some() || edit.get("line_language").is_some())
            && local_voice(&draft["tts"])
            && draft["line_language"] != "English"
        {
            return Err("Choose a system or custom voice for languages other than English.".into());
        }
        if draft["tts"] == "command"
            && draft["command_editor"]
                .as_str()
                .is_none_or(|s| s.trim().is_empty() || s == "[]")
        {
            return Err("Choose a custom speech executable before using this voice.".into());
        }
        // Let the native installer choose and verify managed voice paths. No
        // licensing, listening, test or hook option is ever sourced from Save.
        if live["config_exists"] != true
            || (edit.get("tts").is_some()
                && (cfg!(windows) || matches!(draft["tts"].as_str(), Some("piper" | "kokoro"))))
        {
            return self.setup(&settings::preferences_only(&draft), &edit);
        }
        if patch != json!({}) {
            self.invoke(&["config", "patch"], Some(&patch))?;
        }
        Ok(json!({"ok":true}))
    }

    fn voices(&self) -> Result<Value> {
        let cfg = self.json(&["config", "get"], None)?;
        let mut inventory = if cfg!(windows) {
            self.json(&["voice", "preferences", "--json"], None)?
        } else {
            self.mac_voices(&cfg)?
        };
        // Before setup, the Mac wizard offers System while config get returns
        // the CLI preset. Only a saved selection can have changed between reads.
        if inventory["config_exists"] != false && inventory["tts"] != cfg["tts"] {
            return Err("Voice engine changed. Refresh voice options.".into());
        }
        if inventory["tts"] == "piper" {
            inventory["model_name"] = cfg["piper_model_path"]
                .as_str()
                .and_then(|s| Path::new(s).file_name())
                .and_then(|s| s.to_str())
                .unwrap_or("en_GB-jarvis-high.onnx")
                .into();
            inventory["length_scale"] = cfg["piper_length_scale"].as_f64().unwrap_or(1.25).into();
        }
        Ok(inventory)
    }

    fn save_voice(&self, edit: &Value) -> Result<Value> {
        let inventory = self.voices()?;
        let mut request = settings::voice_request(edit, &inventory)?;
        if cfg!(windows) {
            self.json(
                &["voice", "preferences", "apply", "--stdin", "--json"],
                Some(&request),
            )?;
        } else {
            let mut patch = request["changes"].take();
            if inventory["tts"] == "macos" {
                for (from, to) in [
                    ("system_voice", "macos_voice"),
                    ("system_rate", "macos_rate"),
                ] {
                    if let Some(value) = patch.as_object_mut().unwrap().remove(from) {
                        patch[to] = value;
                    }
                }
            }
            self.invoke(&["config", "patch"], Some(&patch))?;
        }
        self.voices()
    }

    fn check_update(&self) -> Result<Value> {
        if cfg!(windows) {
            return self.json(&["update", "check", "--json"], None);
        }
        let (text, code) = self.invoke(&["update", "check"], None)?;
        parse_mac_update(&text, code)
    }

    fn plugin_setup(&self) -> Result<Value> {
        let root = self
            .0
            .parent()
            .and_then(Path::parent)
            .ok_or("Invalid runtime path.")?;
        let src = root.join("codex-plugin");
        if !src.join(".agents/plugins/marketplace.json").is_file() {
            return Err("The local Codex marketplace is missing from this package.".into());
        }
        let quote = |path: &Path| {
            let s = path
                .to_str()
                .filter(|s| !s.chars().any(char::is_control))
                .ok_or("Unsupported path for setup commands.")?;
            shell_quote(s, cfg!(windows))
        };
        let market = quote(&src)?;
        let exe = quote(&self.0)?;
        let script = if cfg!(windows) {
            let standard = std::env::var_os("LOCALAPPDATA")
                .map(|s| PathBuf::from(s).join("Programs/Jarvis Line"));
            let prefix = if standard.as_deref() == Some(root) {
                String::new()
            } else {
                format!("$env:JARVIS_LINE_PLUGIN_CLI = {exe}\r\n")
            };
            format!(
                "{prefix}codex plugin marketplace add {market}\r\nif ($LASTEXITCODE -eq 0) {{ codex plugin add jarvis-line@jarvis-line }}"
            )
        } else {
            let prefix =
                if root == Path::new("/Applications/Jarvis Line.app/Contents/Resources/runtime") {
                    String::new()
                } else {
                    format!("export JARVIS_LINE_PLUGIN_CLI={exe}\n")
                };
            format!(
                "{prefix}codex plugin marketplace add {market} && codex plugin add jarvis-line@jarvis-line"
            )
        };
        Ok(script.into())
    }

    fn file(&self, key: &str) -> Result<Value> {
        if !matches!(key, "watcher-file" | "worker-file" | "config-file") {
            return Err("Unknown diagnostics file.".into());
        }
        let path = if cfg!(windows) {
            PathBuf::from(self.invoke(&["diagnostics", "file", key], None)?.0)
        } else if key == "config-file" {
            let contract = self.json(&["config", "contract"], None)?;
            PathBuf::from(
                contract["config_paths"][1]
                    .as_str()
                    .ok_or("Missing configuration path.")?,
            )
        } else {
            let name = if key == "watcher-file" {
                "jarvis_line_watcher.log"
            } else {
                "jarvis_line_audio_worker.log"
            };
            PathBuf::from(
                self.json(&["storage", "paths", "--json"], None)?["active_logs"]
                    .as_str()
                    .ok_or("Missing log directory.")?,
            )
            .join(name)
        };
        if !path.is_absolute()
            || !matches!(
                path.extension().and_then(|s| s.to_str()),
                Some("json" | "log")
            )
            || !path.symlink_metadata().is_ok_and(|m| m.is_file())
        {
            return Err("This diagnostics file is unavailable.".into());
        }
        Ok(path.to_str().ok_or("Invalid diagnostics path.")?.into())
    }
}

fn shell_quote(s: &str, windows: bool) -> Result<String> {
    if windows && s.contains(['\u{2018}', '\u{2019}', '\u{201a}', '\u{201b}']) {
        return Err("This path cannot be quoted safely in PowerShell.".into());
    }
    let escape = if windows { "''" } else { "'\\''" };
    Ok(format!("'{}'", s.replace('\'', escape)))
}

fn parse_mac_update(text: &str, code: i32) -> Result<Value> {
    let tag = text
        .lines()
        .find_map(|s| s.strip_prefix("Latest version: "))
        .filter(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'.'))
        .ok_or("Could not read the latest version.")?;
    if !matches!(code, 0 | 10) {
        return Err("Update check failed.".into());
    }
    Ok(json!({"latest":tag,"available":code==10}))
}
