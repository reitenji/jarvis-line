//! Bundled macOS voice management. No model, executable or deletion target is
//! selected by searching PATH; config only selects read-only model candidates.
pub(crate) mod assets;
pub(crate) mod disk;
pub(crate) mod maintenance;

use assets::*;
use disk::*;
use serde_json::{json, Value};
use std::ffi::OsString;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
type R<T> = Result<T, String>;
fn msg(e: io::Error) -> String {
    e.to_string()
}

fn configured(s: &str) -> io::Result<PathBuf> {
    Ok(if let Some(rel) = s.strip_prefix("~/") {
        home()?.join(rel)
    } else {
        PathBuf::from(s)
    })
}
fn native_selection(v: &Voice, cfg: &Value) -> io::Result<Vec<PathBuf>> {
    let mut pair = v.files(&v.path()?.join("models"));
    if v.id == "piper" {
        if let Some(s) = cfg["piper_model_path"].as_str().filter(|s| !s.is_empty()) {
            let p = configured(s)?;
            return Ok(vec![p.clone(), p.with_extension("onnx.json")]);
        }
        if cfg["piper_managed"] == false && cfg["tts"] == "piper" {
            return Err(bad("Select the original Piper model again."));
        }
    } else {
        for (p, key) in pair.iter_mut().zip(["model_path", "voices_path"]) {
            if let Some(s) = cfg[key].as_str().filter(|s| !s.is_empty()) {
                *p = configured(s)?;
            }
        }
    }
    Ok(pair)
}
fn selected(v: &Voice, cfg: &Value, select: bool) -> io::Result<Vec<PathBuf>> {
    if crate::location::Dirs::current()
        .and_then(|v| v.managed_models())
        .map_err(bad)?
    {
        return native_selection(v, cfg);
    }
    let managed = v.files(&v.path()?.join("models"));
    let legacy = v.legacy()?;
    if v.id == "piper" {
        if let Some(s) = cfg["piper_model_path"].as_str().filter(|s| !s.is_empty()) {
            let p = configured(s)?;
            return Ok(vec![p.clone(), p.with_extension("onnx.json")]);
        }
        if cfg["piper_managed"] == true {
            return Ok(managed);
        }
        if !select && (cfg["tts"] == "piper" || cfg["piper_managed"] == false) {
            return Ok(legacy);
        }
    } else {
        let mut paths = legacy.clone();
        for (i, key) in ["model_path", "voices_path"].iter().enumerate() {
            if let Some(s) = cfg[*key].as_str().filter(|s| !s.is_empty()) {
                paths[i] = configured(s)?;
            }
        }
        if paths != legacy {
            return Ok(paths);
        }
    }
    // Existing legacy files take precedence, including a user's alternate bank.
    // Do not silently switch away from an incomplete or unsafe installation.
    for path in &legacy {
        if opt(source(path))?.is_some() {
            return Ok(legacy);
        }
    }
    if v.id == "kokoro" {
        // Effective defaults also contain the legacy paths. Only a stored choice
        // must continue pointing there when both files disappear.
        let raw = crate::management::stored_config().map_err(bad)?;
        if ["model_path", "voices_path"]
            .iter()
            .enumerate()
            .any(|(i, k)| {
                raw[*k]
                    .as_str()
                    .is_some_and(|s| configured(s).is_ok_and(|p| p == legacy[i]))
            })
        {
            return Ok(legacy);
        }
    }
    Ok(managed)
}
// Only explicitly configured files outside the managed tree opt out of the
// official pin. Compare directory identity, including on case-insensitive APFS.
fn check_selection(v: &Voice, cfg: &Value, paths: &[PathBuf]) -> io::Result<bool> {
    crate::library::playback_check(cfg, v.id).map_err(bad)?;
    if crate::library::linked_files(cfg, v.id, paths) {
        return Ok(true);
    }
    let managed = opt(support(false).and_then(|d| child(&d, "Voices".as_ref())))?
        .map(|d| d.metadata())
        .transpose()?
        .map(|m| (m.dev(), m.ino()));
    let mut custom = false;
    for (i, (p, asset)) in paths.iter().zip(v.assets).enumerate() {
        let (f, in_managed) = model_file(p, managed)?;
        let key = if v.id == "piper" {
            "piper_model_path"
        } else {
            ["model_path", "voices_path"][i]
        };
        let explicit = cfg[key].as_str().is_some_and(|s| !s.is_empty());
        if in_managed || !explicit {
            verified(f, asset)?;
        } else {
            let meta = f.metadata()?;
            let max = match (v.id, i) {
                (_, 0) => 1024 * 1024 * 1024,
                ("kokoro", _) => 256 * 1024 * 1024,
                _ => 1024 * 1024,
            };
            if meta.mode() & 0o022 != 0 || !(1..=max).contains(&meta.len()) {
                return Err(bad(format!(
                    "Unsafe permissions or invalid size: {}",
                    p.display()
                )));
            }
            custom = true;
        }
    }
    Ok(custom)
}
pub fn ready(id: &str, cfg: &Value) -> R<()> {
    runtime_ready()?;
    let v = voice(id).map_err(msg)?;
    check_selection(v, cfg, &selected(v, cfg, false).map_err(msg)?)
        .map(|_| ())
        .map_err(|e| format!("{}: {e}", v.label))
}
fn runtime_ready() -> R<()> {
    let exe = std::env::current_exe()
        .and_then(std::fs::canonicalize)
        .map_err(msg)?;
    let rt = exe
        .parent()
        .and_then(Path::parent)
        .ok_or("Cannot locate bundled voice runtime")?;
    for f in [
        #[cfg(target_os = "linux")]
        "lib/libonnxruntime.so",
        #[cfg(not(target_os = "linux"))]
        "lib/libonnxruntime.dylib",
        #[cfg(target_os = "linux")]
        "lib/libespeak-ng.so",
        #[cfg(not(target_os = "linux"))]
        "lib/libespeak-ng.dylib",
        "share/espeak-ng-data/phondata",
    ] {
        if !rt.join(f).is_file() {
            return Err(format!("Missing bundled native voice dependency: {f}"));
        }
    }
    Ok(())
}
fn verify(id: &str, cfg: &Value) -> R<()> {
    let v = voice(id).map_err(msg)?;
    verify_paths(v, &selected(v, cfg, false).map_err(msg)?).map_err(|e| format!("{}: {e}", v.label))
}
pub(crate) fn do_install(id: &str, accepted: bool, force: bool) -> R<()> {
    let v = voice(id).map_err(msg)?;
    if !accepted {
        let license = if id == "piper" {
            "Piper English Jarvis voice: MIT model, independent non-commercial fan tribute. https://huggingface.co/vishalrao8/piper-jarvis-high/tree/cfef54cd400ee23f06a7992decc1c597d8d007ae"
        } else {
            "Kokoro model files: Apache-2.0. https://github.com/thewh1teagle/kokoro-onnx/releases/tag/model-files-v1.0"
        };
        return Err(format!(
            "{license} Review the license and pass --accept-license."
        ));
    }
    let cfg = crate::management::load_config()?;
    let mut reuse = selected(v, &cfg, true).map_err(msg)?;
    if !crate::location::Dirs::current()?.managed_models()?
        && reuse == v.files(&v.path().map_err(msg)?.join("models"))
    {
        reuse = v.legacy().map_err(msg)?;
    }
    crate::management::prepare_voice_support()?;
    stage(v, force, &reuse).map_err(msg)
}
pub fn install(id: &str, accepted: bool) -> R<()> {
    do_install(id, accepted, false)
}
pub fn select_patch(id: &str, cfg: &Value) -> R<Value> {
    let mut patch = json!({"tts":id});
    match id {
        "piper" | "kokoro" => {
            runtime_ready()?;
            let v = voice(id).map_err(msg)?;
            if id == "piper"
                && !cfg["line_language"]
                    .as_str()
                    .unwrap_or("English")
                    .eq_ignore_ascii_case("English")
            {
                return Err("The verified Piper voice supports English only.".into());
            }
            let paths = selected(v, cfg, true).map_err(msg)?;
            let custom = check_selection(v, cfg, &paths).map_err(msg)?;
            if id == "kokoro" {
                patch["model_path"] = json!(paths[0]);
                patch["voices_path"] = json!(paths[1]);
            } else {
                if cfg["piper_model_path"].as_str().is_some() {
                    patch["piper_model_path"] = json!(paths[0]);
                }
                patch["piper_managed"] =
                    json!(paths == v.files(&v.path().map_err(msg)?.join("models")));
            }
            if custom {
                // Selection is explicit. Check the actual pair and configured style
                // without playing audio or consulting any fallback provider.
                let mut probe = cfg.clone();
                for (k, value) in patch.as_object().unwrap() {
                    probe[k] = value.clone();
                }
                jarvis_line_native::voices::synthesize_wav(&probe, "Ready.")?;
            }
        }
        #[cfg(target_os = "linux")]
        "system" if cfg!(target_os = "linux") => {
            crate::system_speech::linux_engine()?;
        }
        "system" | "macos" => {
            if !Path::new("/usr/bin/say").is_file() {
                return Err("macOS system speech unavailable.".into());
            }
        }
        "command" => {
            if !matches!(&cfg["command"],Value::String(s) if !s.trim().is_empty())
                && !matches!(&cfg["command"],Value::Array(a) if !a.is_empty())
            {
                return Err("Command backend requires --command.".into());
            }
            crate::worker::validate_player(id, cfg)?;
        }
        _ => return Err(format!("Unknown preset: {id}")),
    }
    Ok(patch)
}
pub fn remove_for_app() -> R<Vec<String>> {
    let mut steps = vec![];
    for v in &VOICES {
        steps.extend(maintenance::remove(v, true)?);
    }
    Ok(steps)
}

fn options(words: &[&str], allowed: &[&str]) -> R<Value> {
    let mut out = json!({});
    let mut iter = words.iter();
    while let Some(flag) = iter.next() {
        if !allowed.contains(flag) {
            return Err(format!("Unknown option: {flag}"));
        }
        let value = iter
            .next()
            .filter(|s| !s.starts_with("--"))
            .ok_or_else(|| format!("Missing value for {flag}"))?;
        out[flag.trim_start_matches("--").replace('-', "_")] = json!(value);
    }
    Ok(out)
}
fn use_tts(id: &str, args: &[&str]) -> R<()> {
    let mut cfg = crate::management::load_config()?;
    let opts = options(
        args,
        if id == "command" {
            &["--command", "--player", "--mode"]
        } else {
            &[]
        },
    )?;
    let mut edits = json!({});
    for (k, v) in opts.as_object().unwrap() {
        let key = if k == "mode" { "command_mode" } else { k };
        if key == "command_mode" && v != "play" && v != "file" {
            return Err("Expected --mode play or file".into());
        }
        cfg[key] = v.clone();
        edits[key] = v.clone();
    }
    for (k, v) in select_patch(id, &cfg)?.as_object().unwrap() {
        edits[k] = v.clone();
    }
    crate::management::patch_config(&edits)?;
    println!("Selected TTS: {id}");
    Ok(())
}
fn capabilities(preset: Option<&str>) -> R<()> {
    let doc = crate::management::config_catalog()?;
    let caps = doc["contract"]["backends"]
        .as_object()
        .ok_or("Missing backend contract")?;
    if preset.is_some_and(|s| !caps.contains_key(s)) {
        return Err("Unknown preset".into());
    }
    for (name, b) in caps
        .iter()
        .filter(|(name, _)| preset.is_none_or(|s| s == *name))
    {
        println!(
            "{name}\n  {}",
            b["description"].as_str().ok_or("Missing description")?
        );
        for key in ["supports", "ignores"] {
            let words = b[key]
                .as_array()
                .ok_or("Invalid backend contract")?
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>();
            println!("  {key}: {}", words.join(", "));
        }
    }
    Ok(())
}
fn invoke(a: &[&str]) -> R<()> {
    match a {
        ["voice", "list"] | ["voice", "list", "--json"] => {
            let cfg = crate::management::load_config()?;
            let models = VOICES
                .iter()
                .map(|v| maintenance::inventory(v, &cfg))
                .collect::<Vec<_>>();
            println!(
                "{}",
                json!({"version":1,"ok":true,"detail":"","models":models})
            );
            Ok(())
        }
        ["voice", "uninstall", id, flags @ ..] => {
            if !flags.contains(&"--yes") || !flags.iter().all(|s| matches!(*s, "--yes" | "--json"))
            {
                return Err("Confirmation required: pass --yes.".into());
            }
            let detail = maintenance::remove(voice(id).map_err(msg)?, false)?.join(" ");
            if flags.contains(&"--json") {
                println!("{}", json!({"version":1,"ok":true,"detail":detail}))
            } else {
                println!("{detail}")
            }
            Ok(())
        }
        [id @ ("kokoro" | "piper"), action @ ("status" | "verify")] => {
            let cfg = crate::management::load_config()?;
            if *action == "status" {
                ready(id, &cfg)?
            } else {
                verify(id, &cfg)?
            }
            println!(
                "{}: {}",
                voice(id).map_err(msg)?.label,
                if *action == "verify" {
                    "verified"
                } else {
                    "ready"
                }
            );
            Ok(())
        }
        ["kokoro", "install-deps"] => {
            println!(
                "Kokoro uses the bundled native runtime; no Python dependencies are required."
            );
            Ok(())
        }
        ["kokoro", "download", flags @ ..] | ["piper", "install", flags @ ..] => {
            if !flags
                .iter()
                .all(|f| *f == "--accept-license" || (a[0] == "kokoro" && *f == "--force"))
            {
                return Err("Unknown installation option".into());
            }
            do_install(
                a[0],
                flags.contains(&"--accept-license"),
                flags.contains(&"--force"),
            )?;
            println!("Verified {} model files.", voice(a[0]).map_err(msg)?.label);
            Ok(())
        }
        ["kokoro", "configure", flags @ ..] => {
            let mut cfg = crate::management::load_config()?;
            let mut edits = options(
                flags,
                &["--model-path", "--voices-path", "--voice", "--lang"],
            )?;
            // Even a missing path spelled exactly like a preset default is an
            // explicit request here, not permission to select the managed pair.
            for key in ["model_path", "voices_path"] {
                if let Some(s) = edits[key].as_str() {
                    source(&configured(s).map_err(msg)?).map_err(msg)?;
                }
            }
            for (k, v) in edits.as_object().unwrap() {
                cfg[k] = v.clone();
            }
            for (k, v) in select_patch("kokoro", &cfg)?.as_object().unwrap() {
                edits[k] = v.clone();
            }
            crate::management::patch_config(&edits)?;
            println!("Configured Kokoro.");
            Ok(())
        }
        ["tts", "capabilities"] => capabilities(None),
        ["tts", "capabilities", id] => capabilities(Some(id)),
        ["tts", "use", id, rest @ ..] => use_tts(id, rest),
        _ => Err("Invalid voice command or options.".into()),
    }
}
pub fn run(args: &[OsString], _bin_dir: &Path) -> Option<ExitCode> {
    if !cfg!(any(target_os = "macos", target_os = "linux")) {
        return None;
    }
    let a = args
        .iter()
        .map(|s| s.to_str())
        .collect::<Option<Vec<_>>>()?;
    if !matches!(
        a.as_slice(),
        ["voice", "list" | "uninstall", ..]
            | ["piper" | "kokoro", ..]
            | ["tts", "use" | "capabilities", ..]
    ) {
        return None;
    }
    let status = match invoke(&a) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            if a[0] == "voice" && a.contains(&"--json") {
                println!("{}", json!({"version":1,"ok":false,"detail":e}))
            } else {
                eprintln!("{e}")
            }
            if matches!(
                a.as_slice(),
                ["piper", "install", ..] | ["kokoro", "download", ..]
            ) && !a.contains(&"--accept-license")
            {
                ExitCode::from(2)
            } else {
                ExitCode::FAILURE
            }
        }
    };
    Some(status)
}
