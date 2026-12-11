use serde::Deserialize;
use serde::Serialize;
use serde_json::{json, Value};
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};

type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Maintenance {
    pub update_check_enabled: bool,
    pub update_check_interval_hours: u64,
    pub cleanup_enabled: bool,
    pub cleanup_interval_hours: u64,
}

impl Default for Maintenance {
    fn default() -> Self {
        Self {
            update_check_enabled: true,
            update_check_interval_hours: 24,
            cleanup_enabled: true,
            cleanup_interval_hours: 24,
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Settings {
    #[serde(default)]
    pub maintenance: Maintenance,
    pub line_language: String,
    pub tts: String,
    pub speak_mode: String,
    pub speech_enabled: bool,
    pub quiet_hours: String,
    pub max_spoken_chars: u64,
    pub max_queue_size: u64,
    pub speak_without_prefix: bool,
    pub command_editor: String,
    pub chime_volume_percent: u8,
    pub attention_enabled: bool,
    pub volume_percent: u8,
    pub final_chime_enabled: bool,
}

#[derive(Clone, Deserialize)]
pub struct Backend {
    pub id: String,
    pub available: bool,
    pub ready: bool,
    pub requires_install: bool,
}

#[derive(Clone, Deserialize)]
pub struct Inspect {
    version: u32,
    pub config_exists: bool,
    pub current: Settings,
    pub speech_enabled: bool,
    #[serde(default)]
    pub backend_options: Vec<Backend>,
    pub ui_options: Options,
}

#[derive(Clone, Deserialize)]
pub struct Options {
    pub line_language: Vec<String>,
    pub quiet_hours: Vec<Option<String>>,
    pub max_spoken_chars: Vec<u64>,
    pub max_queue_size: Vec<u64>,
}

#[derive(Clone, Deserialize)]
pub struct Watcher {
    pub ok: bool,
}

#[derive(Clone, Deserialize)]
pub struct Status {
    pub watcher: Watcher,
    pub audio_worker: AudioWorker,
    pub queue_jobs: u64,
    pub codex_hook_installed: bool,
    last_delivery: Option<Delivery>,
}

#[derive(Clone, Deserialize)]
struct Delivery {
    phase: String,
    state: String,
}

impl Delivery {
    fn summary(&self) -> String {
        let phase = match self.phase.as_str() {
            "final" => "Completion",
            "commentary" => "Progress",
            "attention" => "Attention",
            _ => "Update",
        };
        let state = match self.state.as_str() {
            "completed" => "Played",
            "received" => "Received",
            "queued" => "Queued",
            "speaking" => "Speaking",
            "failed" => "Failed",
            "skipped" => "Skipped",
            "expired" => "Expired",
            "cancelled" => "Cancelled",
            _ => "Unknown",
        };
        format!("{phase} · {state}")
    }
}

#[derive(Clone, Deserialize)]
pub struct AudioWorker {
    pub running: bool,
    pub idle_ok: bool,
}

#[derive(Clone, Deserialize)]
pub struct Snapshot {
    #[serde(flatten)]
    pub inspect: Inspect,
    pub status: Status,
    catalog: String,
    #[serde(skip)]
    pub last_delivery: Option<String>,
}

impl Snapshot {
    pub fn catalog_changed(&self, other: &Self) -> bool {
        self.catalog != other.catalog
    }
}

#[derive(Clone)]
pub struct Runtime(PathBuf);

impl Runtime {
    pub fn bundled() -> Result<Self> {
        let mut root = std::env::current_exe().map_err(|e| e.to_string())?;
        root.pop();
        Ok(Self(root.join("bin/jarvis-line.exe")))
    }

    pub(crate) fn run(&self, args: &[&str], input: Option<Value>) -> Result<String> {
        let mut cmd = Command::new(&self.0);
        cmd.args(args)
            .creation_flags(0x08000000) // CREATE_NO_WINDOW
            .stdin(if input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("{}\n{e}", self.0.display()))?;
        if let Some(plan) = input {
            let bytes = plan.to_string();
            if let Err(e) = child.stdin.take().unwrap().write_all(bytes.as_bytes()) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e.to_string());
            }
        }
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if !out.status.success() {
            let details = String::from_utf8_lossy(&out.stderr);
            let json = serde_json::from_str::<Value>(&stdout).unwrap_or_default();
            let message = json["error"].as_str().unwrap_or_else(|| {
                if details.trim().is_empty() {
                    &stdout
                } else {
                    details.trim()
                }
            });
            return Err(format!("{} ({})\n{message}", args.join(" "), out.status));
        }
        Ok(stdout)
    }

    pub fn read(&self) -> Result<Snapshot> {
        self.snapshot(None)
    }

    pub fn poll(&self, baseline: &Snapshot) -> Result<Snapshot> {
        self.snapshot(Some(baseline))
    }

    fn snapshot(&self, baseline: Option<&Snapshot>) -> Result<Snapshot> {
        let mut args = vec![
            "setup",
            "inspect",
            "--language",
            "English",
            "--json",
            "--with-status",
        ];
        if let Some(previous) = baseline {
            args.extend(["--known-catalog", &previous.catalog]);
        }
        let text = self.run(&args, None)?;
        let mut snapshot: Snapshot = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        if snapshot.inspect.version != 1 {
            return Err("Unsupported setup protocol".into());
        }
        if snapshot.inspect.backend_options.is_empty() {
            let previous = baseline
                .filter(|s| s.catalog == snapshot.catalog)
                .ok_or("Voice availability is missing from the setup response")?;
            snapshot
                .inspect
                .backend_options
                .clone_from(&previous.inspect.backend_options);
        }
        snapshot.last_delivery = snapshot
            .status
            .last_delivery
            .as_ref()
            .map(Delivery::summary);
        Ok(snapshot)
    }

    pub fn save(&self, settings: &Settings, consent: bool) -> Result<()> {
        self.apply_setup(setup_plan(settings, consent)).map(drop)
    }

    pub fn apply_setup(&self, plan: Value) -> Result<String> {
        let text = self.run(&["setup", "apply", "--stdin", "--json"], Some(plan))?;
        let response: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        if response["ok"] != true {
            return Err("Setup did not complete".into());
        }
        Ok(text)
    }

    pub fn listen(&self, start: bool) -> Result<()> {
        self.run(&[if start { "start" } else { "stop" }], None)
            .map(drop)
    }

    pub fn restart(&self) -> Result<()> {
        self.run(&["restart"], None).map(drop)
    }

    pub fn check_update(&self) -> Result<(String, bool)> {
        #[derive(Deserialize)]
        struct Release {
            latest: String,
            available: bool,
        }
        let result = self.run(&["update", "check", "--json"], None)?;
        let release: Release = serde_json::from_str(&result).map_err(|e| e.to_string())?;
        Ok((release.latest, release.available))
    }

    pub fn repair(&self) -> Result<()> {
        self.run(&["doctor", "--fix"], None).map(drop)
    }

    pub fn diagnostics(&self, action: Option<&str>) -> Result<String> {
        if let Some(op) = action {
            let text = self.run(&["diagnostics", "recover", op, "--json"], None)?;
            let report: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            return Ok(report["snapshot"].to_string());
        }
        self.run(&["diagnostics", "snapshot", "--json"], None)
    }

    pub fn storage(&self, clean: bool) -> Result<String> {
        self.run(
            &["cleanup", if clean { "run" } else { "status" }, "--json"],
            None,
        )
    }

    pub fn open_file(&self, which: &str) -> Result<()> {
        use std::{os::windows::ffi::OsStrExt, ptr};
        use winapi::um::{shellapi::ShellExecuteW, winuser::SW_SHOWNORMAL};
        let file = PathBuf::from(self.run(&["diagnostics", "file", which], None)?);
        if !file.is_absolute()
            || !matches!(
                file.extension().and_then(|s| s.to_str()),
                Some("log" | "json")
            )
        {
            return Err("Unexpected diagnostics file.".into());
        }
        let wide: Vec<_> = file.as_os_str().encode_wide().chain(Some(0)).collect();
        let opened = unsafe {
            ShellExecuteW(
                ptr::null_mut(),
                ptr::null(),
                wide.as_ptr(),
                ptr::null(),
                ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        if opened as isize <= 32 {
            return Err("Windows could not open this file.".into());
        }
        Ok(())
    }

    pub fn set_attention(&self, enabled: bool) -> Result<()> {
        self.run(
            &[
                "config",
                "set",
                "attention_enabled",
                if enabled { "true" } else { "false" },
            ],
            None,
        )
        .map(drop)
    }

    pub fn connect(&self, install: bool) -> Result<()> {
        self.run(
            &[if install { "install" } else { "uninstall" }, "codex"],
            None,
        )
        .map(drop)
    }

    pub fn plugin_commands(&self) -> Result<String> {
        let dir = self
            .0
            .parent()
            .and_then(|p| p.parent())
            .ok_or("Missing installation path")?;
        let source = dir.join("codex-plugin");
        if !source.join(".agents/plugins/marketplace.json").is_file() {
            return Err("The Codex plugin is missing from this copy of Jarvis Line.".into());
        }
        let standard =
            std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("Programs/Jarvis Line"));
        let location = if standard.as_deref() == Some(dir) {
            "$jarvisFolder = Join-Path $env:LOCALAPPDATA 'Programs/Jarvis Line'"
        } else {
            "# Open PowerShell in the extracted Jarvis Line folder. Launch Codex from this shell.\r\n$jarvisFolder = $PWD.Path\r\n$env:JARVIS_LINE_PLUGIN_CLI = Join-Path $jarvisFolder 'bin/jarvis-line.exe'"
        };
        Ok(format!("{location}\r\ncodex plugin marketplace add (Join-Path $jarvisFolder 'codex-plugin')\r\nif ($LASTEXITCODE -eq 0) {{ codex plugin add jarvis-line@jarvis-line }}"))
    }

    pub fn instructions(&self, language: &str) -> Result<String> {
        self.run(
            &["instructions", "print", "codex", "--language", language],
            None,
        )
    }

    pub fn test_voice(&self, lang: &str) -> Result<()> {
        let sample = match lang {
            "Turkish" => "Jarvis hazır. Sesli bildirimler burada duyulacak.",
            "French" => "Jarvis est prêt.",
            "Italian" => "Jarvis è pronto.",
            "Japanese" => "ジャービスの音声テストです。",
            "Chinese" => "这是语音测试。",
            _ => "Jarvis is ready. You will hear your updates here.",
        };
        self.run(&["tts", "test", "--text", sample], None).map(drop)
    }
}

pub fn setup_plan(s: &Settings, consent: bool) -> Value {
    let install = |id: &str| consent && s.line_language == "English" && s.tts == id;
    json!({
        "version": 1, "language": s.line_language, "tts": s.tts, "maintenance": s.maintenance,
        "speak_mode": s.speak_mode, "attention_enabled": s.attention_enabled,
        "speech_enabled": s.speech_enabled, "quiet_hours": s.quiet_hours,
        "max_spoken_chars": s.max_spoken_chars, "chime_volume_percent": s.chime_volume_percent,
        "max_queue_size": s.max_queue_size, "speak_without_prefix": s.speak_without_prefix,
        "command_editor": s.command_editor,
        "volume_percent": s.volume_percent, "final_chime_enabled": s.final_chime_enabled,
        "agent_target": "codex", "instruction_scope": "global",
        "start_runtime": false, "install_codex_hook": false, "test_voice": false,
        "install_piper": install("piper"), "accept_piper_license": install("piper"),
        "install_kokoro": install("kokoro"), "accept_kokoro_license": install("kokoro")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reviewed_setup_request_carries_the_selected_playback_settings() {
        let s: Settings = serde_json::from_value(json!({
            "line_language":"English", "tts":"piper", "speak_mode":"final_only",
            "attention_enabled":false, "volume_percent":23, "final_chime_enabled":false,
            "speech_enabled":false, "quiet_hours":"22:00-08:00",
            "max_spoken_chars":180, "chime_volume_percent":35,
            "max_queue_size":16, "speak_without_prefix":true, "command_editor":""
        }))
        .unwrap();
        let plan = setup_plan(&s, false);
        assert_eq!(plan["volume_percent"], 23);
        assert_eq!(plan["final_chime_enabled"], false);
        assert_eq!(plan["speech_enabled"], false);
        assert_eq!(plan["quiet_hours"], "22:00-08:00");
        assert_eq!(plan["max_spoken_chars"], 180);
        assert_eq!(plan["chime_volume_percent"], 35);
        assert_eq!(plan["max_queue_size"], 16);
        assert_eq!(plan["speak_without_prefix"], true);
        assert_eq!(plan["command_editor"], "");
    }
    #[test]
    fn saving_only_installs_the_explicitly_selected_english_model() {
        let mut s = Settings {
            maintenance: Default::default(),
            line_language: "English".into(),
            tts: "piper".into(),
            speak_mode: "final_only".into(),
            speech_enabled: true,
            quiet_hours: String::new(),
            max_spoken_chars: 240,
            chime_volume_percent: 100,
            max_queue_size: 8,
            speak_without_prefix: false,
            command_editor: String::new(),
            attention_enabled: true,
            volume_percent: 70,
            final_chime_enabled: true,
        };
        assert_eq!(setup_plan(&s, false)["install_piper"], false);
        let plan = setup_plan(&s, true);
        for key in ["install_piper", "accept_piper_license", "attention_enabled"] {
            assert_eq!(plan[key], true);
        }
        for key in [
            "install_kokoro",
            "accept_kokoro_license",
            "start_runtime",
            "install_codex_hook",
        ] {
            assert_eq!(plan[key], false);
        }
        s.line_language = "Turkish".into();
        assert_eq!(setup_plan(&s, true)["install_piper"], false);
    }
}
