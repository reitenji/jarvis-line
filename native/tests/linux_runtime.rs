#![cfg(target_os = "linux")]
use serde_json::{json, Value};
use std::{
    fs,
    os::unix::fs::symlink,
    path::PathBuf,
    process::{Command, Output},
};

struct Env {
    _tmp: tempfile::TempDir,
    home: PathBuf,
    config: PathBuf,
    data: PathBuf,
}
impl Env {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        fs::create_dir(&home).unwrap();
        Self {
            home,
            config: tmp.path().join("custom cfg"),
            data: tmp.path().join("custom data"),
            _tmp: tmp,
        }
    }
    fn cmd(&self) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_jarvis-line"));
        c.env_clear()
            .env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", &self.config)
            .env("XDG_DATA_HOME", &self.data)
            .env("PATH", "/no-programs");
        c
    }
    fn run(&self, args: &[&str]) -> Output {
        self.cmd().args(args).output().unwrap()
    }
}
#[test]
fn xdg_config_migrates_active_legacy_and_never_follows_redirected_storage() {
    let e = Env::new();
    let hooks = e.home.join(".codex/hooks");
    fs::create_dir_all(&hooks).unwrap();
    let legacy = hooks.join("jarvis_line_config.json");
    fs::write(
        &legacy,
        r#"{"tts":"command","max_spoken_chars":79,"custom_sentinel":"kept"}"#,
    )
    .unwrap();
    assert_eq!(
        e.run(&["config", "get", "max_spoken_chars"]).stdout,
        b"79\n"
    );
    let original = fs::read(&legacy).unwrap();
    assert!(!e
        .run(&["config", "set", "max_spoken_chars", "81"])
        .status
        .success());
    let review: Value =
        serde_json::from_slice(&e.run(&["storage", "migrate", "--preview"]).stdout).unwrap();
    let out = e.run(&[
        "storage",
        "migrate",
        "--apply",
        review["proof"].as_str().unwrap(),
    ]);
    assert!(out.status.success(), "{out:?}");
    let set = e.run(&["config", "set", "max_spoken_chars", "81"]);
    assert!(set.status.success(), "{set:?}");
    let p = e.config.join("jarvis-line/config.json");
    let v: Value = serde_json::from_slice(&fs::read(&p).unwrap()).unwrap();
    assert_eq!(v["custom_sentinel"], "kept");
    assert_eq!(v["max_spoken_chars"], 81);
    assert!(!legacy.is_symlink());
    assert_eq!(fs::read(legacy).unwrap(), original);
    assert!(!e.home.join("Library").exists());
    let outside = e._tmp.path().join("other");
    fs::create_dir(&outside).unwrap();
    let bad = e._tmp.path().join("link");
    symlink(outside.as_path(), &bad).unwrap();
    let out = e
        .cmd()
        .env("XDG_CONFIG_HOME", bad)
        .args(["config", "set", "max_spoken_chars", "77"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(!outside.join("jarvis-line").exists());
}

#[test]
fn relative_xdg_is_ignored() {
    let e = Env::new();
    let out = e
        .cmd()
        .env("XDG_CONFIG_HOME", "relative")
        .args(["config", "contract"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        v["config_paths"][0],
        json!(e.home.join(".config/jarvis-line/config.json"))
    );
}

#[test]
fn new_piper_config_does_not_inherit_kokoro_tempfile_settings() {
    let e = Env::new();
    assert!(e.run(&["config", "set", "tts", "piper"]).status.success());
    let cfg = || serde_json::from_slice::<Value>(&e.run(&["config", "get"]).stdout).unwrap();
    assert!(cfg()["playback_mode"].is_null() && cfg()["fallback_playback_mode"].is_null());
    assert!(e
        .run(&["config", "set", "playback_mode", "tempfile"])
        .status
        .success());
    assert_eq!(cfg()["playback_mode"], "tempfile");
}

#[test]
fn inventory_uses_external_data_home_without_creating_or_following_it() {
    let e = Env::new();
    let cfg: Value =
        serde_json::from_slice(&e.run(&["config", "defaults", "kokoro"]).stdout).unwrap();
    let model = e
        .data
        .join("jarvis-line/Voices/Kokoro/models/kokoro-v1.0.onnx");
    assert_eq!(cfg["model_path"], json!(model));
    let piper: Value =
        serde_json::from_slice(&e.run(&["config", "defaults", "piper"]).stdout).unwrap();
    assert_eq!(piper["piper_managed"], true);
    let list = || {
        let out = e.run(&["voice", "list", "--json"]);
        assert!(out.status.success(), "{out:?}");
        serde_json::from_slice::<Value>(&out.stdout).unwrap()["models"]
            .as_array()
            .unwrap()
            .clone()
    };
    let models = list();
    assert_eq!(models.len(), 2);
    for row in models {
        assert_eq!(
            row["path"],
            json!(e
                .data
                .join("jarvis-line/Voices")
                .join(row["label"].as_str().unwrap()))
        );
        assert_eq!(row["installed"], false);
    }
    assert!(!e.data.exists());
    symlink(&e.home, &e.data).unwrap();
    assert!(list()
        .iter()
        .all(|v| v["detail"].as_str().unwrap().contains("left untouched")));
    assert!(!e.home.join("jarvis-line").exists());
}

fn wait(check: impl Fn() -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(12);
    while !check() {
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for native runtime"
        );
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
}
#[test]
fn two_chats_deliver_once_via_xdg_config_with_an_empty_path() {
    use std::io::Write;
    let e = Env::new();
    let sink = e.home.join("spoken");
    let sessions = e.home.join(".codex/sessions");
    fs::create_dir_all(&sessions).unwrap();
    let config = e.config.join("jarvis-line");
    fs::create_dir_all(&config).unwrap();
    let cfg = json!({"tts":"command","command":["/bin/sh","-c","printf '%s\\n' \"$2\" >> \"$1\"","sink",sink,"{text}"],
        "fallback_tts":null,"warm_tts":false,"final_chime_enabled":false,
        "speak_mode":"commentary_and_final","audio_worker_idle_exit_seconds":1});
    fs::write(config.join("config.json"), cfg.to_string()).unwrap();
    let paths =
        [1, 2].map(|i| sessions.join(format!("rollout-00000000-0000-4000-8000-{i:012}.jsonl")));
    for path in &paths {
        fs::write(path, b"").unwrap();
    }
    let state = || {
        fs::read(
            e.home
                .join(".local/state/jarvis-line/Runtime/.jarvis_line_state.json"),
        )
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .unwrap_or(Value::Null)
    };
    let append = |i: usize, phase: &str, line: &str| {
        let record = json!({"type":"response_item","payload":{"type":"message","role":"assistant","phase":phase,
            "content":[{"type":"output_text","text":format!("Private body.\nJarvis line: {line}")}]}});
        writeln!(
            fs::OpenOptions::new().append(true).open(&paths[i]).unwrap(),
            "{record}"
        )
        .unwrap();
    };
    let heard = || {
        let mut v: Vec<_> = fs::read_to_string(&sink)
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect();
        v.sort();
        v
    };
    struct Stop<'a>(&'a Env);
    impl Drop for Stop<'_> {
        fn drop(&mut self) {
            let _ = self.0.run(&["stop"]);
        }
    }
    let _stop = Stop(&e);
    assert!(e.run(&["start"]).status.success());
    wait(|| {
        state()["__watch_offsets__"]
            .as_object()
            .is_some_and(|v| v.len() == 2)
    });
    append(0, "commentary", "First café.");
    append(1, "final_answer", "Second.");
    wait(|| heard().len() >= 2);
    assert_eq!(heard(), ["First café.", "Second."]);
    wait(|| state()["__audio_worker__"].is_null());
    assert!(e.run(&["restart"]).status.success());
    wait(|| state()["__watcher__"]["pid"].is_number());
    append(0, "final_answer", "After restart.");
    wait(|| heard().len() >= 3);
    wait(|| state()["__audio_worker__"].is_null());
    assert_eq!(heard(), ["After restart.", "First café.", "Second."]);
    assert!(!e.home.join(".codex/hooks/.jarvis_line_state.json").exists());
}

#[test]
#[ignore = "requires system eSpeak and ALSA file/null plugins"]
fn system_voice_renders_into_a_real_alsa_file_sink() {
    let e = Env::new();
    let root = e.config.join("jarvis-line");
    fs::create_dir_all(&root).unwrap();
    fs::write(
        root.join("config.json"),
        r#"{"tts":"system","system_voice":"en","system_rate":180,"fallback_tts":null}"#,
    )
    .unwrap();
    let pcm = e.home.join("played.raw");
    fs::write(
        e.home.join(".asoundrc"),
        format!(
            "pcm.!default {{ type file slave.pcm \"null\" file \"{}\" format \"raw\" truncate false }}",
            pcm.display()
        ),
    )
    .unwrap();
    let out = e.run(&["tts", "test", "--text", "Testing Linux system speech."]);
    assert!(out.status.success(), "{out:?}");
    let rendered = fs::read(pcm).expect("eSpeak did not write to the ALSA sink");
    assert!(rendered.len() > 2000 && rendered.iter().any(|b| *b != 0));
}
