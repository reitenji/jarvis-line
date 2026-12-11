use serde::Deserialize;
use serde_json::{json, Value};
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};

type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Settings {
    pub line_language: String,
    pub tts: String,
    pub speak_mode: String,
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

    fn run(&self, args: &[&str], input: Option<Value>) -> Result<String> {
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
        let plan = setup_plan(settings, consent);
        let text = self.run(&["setup", "apply", "--stdin", "--json"], Some(plan))?;
        let response: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        if response["ok"] != true {
            return Err("Setup did not complete".into());
        }
        Ok(())
    }

    pub fn listen(&self, start: bool) -> Result<()> {
        self.run(&[if start { "start" } else { "stop" }], None)
            .map(drop)
    }

    pub fn restart(&self) -> Result<()> {
        self.run(&["restart"], None).map(drop)
    }

    pub fn repair(&self) -> Result<()> {
        self.run(&["doctor", "--fix"], None).map(drop)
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

fn setup_plan(s: &Settings, consent: bool) -> Value {
    let install = |id: &str| consent && s.line_language == "English" && s.tts == id;
    json!({
        "version": 1, "language": s.line_language, "tts": s.tts,
        "speak_mode": s.speak_mode, "attention_enabled": s.attention_enabled,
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
            "attention_enabled":false, "volume_percent":23, "final_chime_enabled":false
        }))
        .unwrap();
        let plan = setup_plan(&s, false);
        assert_eq!(plan["volume_percent"], 23);
        assert_eq!(plan["final_chime_enabled"], false);
    }
    #[test]
    fn saving_only_installs_the_explicitly_selected_english_model() {
        let mut s = Settings {
            line_language: "English".into(),
            tts: "piper".into(),
            speak_mode: "final_only".into(),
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
