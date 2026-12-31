mod boost;
#[cfg(target_os = "macos")]
pub use boost::system_wav;
mod phonemes;
mod runtime;
#[cfg(test)]
mod tests;
#[cfg(windows)]
mod windows;
// Supervisors only launch on a new selection. A memory-limit exit must not
// trigger an endless cycle of preloading the same model.
#[derive(Default, PartialEq)]
pub struct WarmVoice(Option<(&'static str, Value)>);
impl WarmVoice {
    pub fn enabled(&self) -> bool {
        self.0.is_some()
    }
    // An assistant override or a fallback may have evicted the main voice.
    // Re-arm once, after queued work, never on a failed idle warm-up.
    pub fn after_job(&mut self) -> bool {
        if !self.enabled() {
            release_session();
            return false;
        }
        let matches = MODEL
            .lock()
            .is_ok_and(|slot| slot.as_ref().is_some_and(|(key, _)| key.2 == *self));
        if !matches {
            self.0 = None;
        }
        matches
    }
    pub fn changed(&mut self, cfg: &Value) -> bool {
        let next = match cfg["tts"].as_str() {
            Some(id @ ("piper" | "kokoro"))
                if cfg["speech_enabled"] != false
                    && cfg["warm_tts"] != false
                    && cfg["speak_mode"] != "off" =>
            {
                Some(if id == "piper" {
                    (
                        "piper",
                        serde_json::json!([cfg["piper_model_path"], cfg["piper_managed"]]),
                    )
                } else {
                    ("kokoro", cfg["model_path"].clone())
                })
            }
            _ => None,
        };
        if self.0 == next {
            return false;
        }
        self.0 = next;
        self.enabled()
    }
}
pub fn valid_espeak_tag(tag: &str) -> bool {
    !tag.is_empty()
        && tag.len() <= 64
        && tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

pub fn release_session() {
    if let Ok(mut slot) = MODEL.lock() {
        *slot = None;
    }
}
pub fn warm(cfg: &Value) -> bool {
    let phrase = if cfg["tts"] == "kokoro" {
        cfg["warm_tts_text"]
            .as_str()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or("Ready.")
    } else {
        "Ready."
    };
    let ok = synthesize_wav(cfg, phrase).is_ok();
    if !ok {
        release_session();
    }
    ok
}

use ndarray::{Array3, ArrayView3};
use ndarray_npy::ViewNpyExt;
use ort::{session::Session, value::Tensor};
use serde_json::Value;
use std::fs::File;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const PIPER: &str = "en_GB-jarvis-high.onnx";
const MIX: &str = "bm_george:70,bm_lewis:30";
// Upstream config.json, thewh1teagle/kokoro-onnx@3596b26764286a7de9d90c363e988d50578918e5.
const VOCAB: &str = include_str!("kokoro-vocab.json");

fn configured(home: &Path, value: &Value) -> Result<Option<PathBuf>> {
    if value.is_null() || value.as_str() == Some("") {
        return Ok(None);
    }
    let s = value.as_str().ok_or("invalid voice model path")?;
    let path = s
        .strip_prefix("~/")
        .or_else(|| {
            if cfg!(windows) {
                s.strip_prefix("~\\")
            } else {
                None
            }
        })
        .map_or_else(|| PathBuf::from(s), |p| home.join(p));
    if !path.is_absolute()
        || path
            .components()
            .any(|p| p == std::path::Component::ParentDir)
    {
        return Err("voice model paths must be absolute or home-relative, without '..'".into());
    }
    #[cfg(windows)]
    if !matches!(path.components().next(), Some(std::path::Component::Prefix(p)) if matches!(p.kind(),
        std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)))
    {
        return Err("voice model paths must refer to a local drive".into());
    }
    Ok(Some(path))
}

/// Resolve LocalAppData when `local` is true, or the user's profile otherwise.
#[cfg(windows)]
pub fn windows_known_folder(local: bool) -> std::result::Result<PathBuf, String> {
    use windows_sys::Win32::UI::Shell::{FOLDERID_LocalAppData, FOLDERID_Profile};
    windows::known_folder(if local {
        &FOLDERID_LocalAppData
    } else {
        &FOLDERID_Profile
    })
    .map_err(|e| e.to_string())
}

#[cfg(windows)]
pub fn windows_program_data() -> std::result::Result<PathBuf, String> {
    windows::known_folder(&windows_sys::Win32::UI::Shell::FOLDERID_ProgramData)
        .map_err(|e| e.to_string())
}

pub fn managed_voices_root(home: &Path) -> std::result::Result<PathBuf, String> {
    if !home.is_absolute() {
        return Err("absolute home directory required".into());
    }
    #[cfg(unix)]
    let dir = crate::paths::Layout::for_home(home).voices();
    #[cfg(windows)]
    let dir = crate::paths::Layout::current()?.voices();
    Ok(dir)
}

fn lock_managed(home: &Path, label: &str, paths: &[&Path]) -> Result<Option<File>> {
    let managed = managed_voices_root(home)?.join(label);
    let resolved = managed.canonicalize().ok();
    if !paths.iter().any(|path| {
        path.starts_with(&managed)
            || resolved
                .as_ref()
                .is_some_and(|dir| path.canonicalize().is_ok_and(|p| p.starts_with(dir)))
    }) {
        return Ok(None);
    }
    #[cfg(target_os = "linux")]
    let directory = {
        let base = crate::linux_paths::open_base(home, crate::linux_paths::Base::Data, false)?
            .ok_or("managed XDG data root missing")?;
        lock_below_base(base, label)?
    };
    #[cfg(not(target_os = "linux"))]
    let directory = {
        #[cfg(windows)]
        {
            let local = windows_known_folder(true)?;
            runtime::asset(&local, &format!("Jarvis Line/Voices/{label}"))?;
        }
        lock_directory(&managed)?
    };
    let managed_real = managed.canonicalize()?;
    for path in paths.iter().filter(|p| p.starts_with(&managed)) {
        if path.canonicalize()? != managed_real.join(path.strip_prefix(&managed)?) {
            return Err("redirected managed voice model".into());
        }
    }
    Ok(Some(directory))
}

#[cfg(target_os = "linux")]
fn lock_below_base(mut dir: File, label: &str) -> Result<File> {
    use rustix::fs::{flock, openat, FlockOperation, Mode, OFlags};
    use std::os::unix::fs::MetadataExt;
    for part in ["jarvis-line", "Voices", label] {
        dir = File::from(openat(
            &dir,
            part,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )?);
        let m = dir.metadata()?;
        if m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o022 != 0 {
            return Err("unsafe managed voice directory".into());
        }
    }
    flock(&dir, FlockOperation::NonBlockingLockShared)?;
    Ok(dir)
}

#[cfg(any(not(target_os = "linux"), test))]
fn lock_directory(managed: &Path) -> Result<File> {
    #[cfg(unix)]
    {
        use rustix::fs::{flock, open, FlockOperation, Mode, OFlags};
        let dir = File::from(open(
            managed,
            OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::RDONLY | OFlags::CLOEXEC,
            Mode::empty(),
        )?);
        flock(&dir, FlockOperation::NonBlockingLockShared)?;
        Ok(dir)
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        use windows_sys::Win32::Storage::FileSystem::*;
        let dir = File::options()
            .read(true)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .open(managed)?;
        let meta = dir.metadata()?;
        if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err("unsafe managed voice directory".into());
        }
        Ok(dir)
    }
}

fn number(cfg: &Value, key: &str, default: f64, min: f64, max: f64) -> Result<f32> {
    let n = match cfg.get(key) {
        None => default,
        Some(v) => v.as_f64().ok_or_else(|| format!("invalid {key}"))?,
    };
    if !(min..=max).contains(&n) {
        return Err(format!("{key} must be between {min} and {max}").into());
    }
    Ok(n as f32)
}

#[derive(PartialEq)]
struct ModelKey(PathBuf, [u64; 4], WarmVoice);
fn model_key(path: PathBuf, cfg: &Value) -> Result<ModelKey> {
    let f = File::open(&path)?;
    let meta = f.metadata()?;
    if !meta.is_file() {
        return Err("voice model is not a regular file".into());
    }
    #[cfg(unix)]
    let id = {
        use std::os::unix::fs::MetadataExt;
        [
            meta.dev(),
            meta.ino(),
            meta.ctime() as u64,
            meta.ctime_nsec() as u64,
        ]
    };
    #[cfg(windows)]
    let id = {
        use std::os::windows::{fs::MetadataExt, io::AsRawHandle};
        use windows_sys::Win32::Storage::FileSystem::{
            GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
        };
        let mut info = std::mem::MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::uninit();
        if unsafe { GetFileInformationByHandle(f.as_raw_handle().cast(), info.as_mut_ptr()) } == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let info = unsafe { info.assume_init() };
        [
            info.dwVolumeSerialNumber as u64,
            (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
            meta.last_write_time(),
            meta.file_size(),
        ]
    };
    let mut voice = WarmVoice::default();
    voice.changed(cfg);
    Ok(ModelKey(path, id, voice))
}
static MODEL: Mutex<Option<(ModelKey, Session)>> = Mutex::new(None);

fn with_session<T>(
    environment: &ort::environment::Environment,
    model: &Path,
    cfg: &Value,
    render: impl FnOnce(&mut Session) -> Result<T>,
) -> Result<T> {
    let path = model
        .canonicalize()
        .map_err(|e| format!("model {}: {e}", model.display()))?;
    let key = model_key(path, cfg)?;
    let mut slot = MODEL.lock().map_err(|_| "voice session lock poisoned")?;
    if slot.as_ref().is_none_or(|(old, _)| old != &key) {
        // Evict before constructing its successor: even concurrent callers share one model.
        *slot = None;
        let engine = Session::builder(environment)?
            .with_intra_threads(2)?
            .with_inter_threads(1)?
            .commit_from_file(&key.0)?;
        *slot = Some((key, engine));
    }
    let result = render(&mut slot.as_mut().unwrap().1);
    if result.is_err() || cfg["warm_tts"] == false {
        *slot = None;
    }
    result
}

fn styles(path: &Path, mix: &str) -> Result<Array3<f32>> {
    let mut archive = zip::ZipArchive::new(File::open(path)?)?;
    let mut mixed = Array3::<f32>::zeros((510, 1, 256));
    let mut bytes = Vec::new();
    let mut total = 0.0;
    for part in mix.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let (name, weight) = part.split_once(':').unwrap_or((part, "1"));
        let weight: f32 = weight.trim().parse()?;
        if !weight.is_finite() || weight < 0.0 {
            return Err("invalid Kokoro voice weight".into());
        }
        let filename = format!("{}.npy", name.trim());
        let mut entry = archive
            .by_name(&filename)
            .map_err(|_| format!("Kokoro voice not found: {name}"))?;
        if !(510 * 256 * 4..=510 * 256 * 4 + 4096).contains(&entry.size()) {
            return Err("unexpected Kokoro voice size".into());
        }
        // Parse a view of the bounded member, not an allocation sized from an untrusted NPY shape.
        // Reuse one bounded member buffer across all voices in the blend.
        // Read through EOF so the decoder still checks the member checksum.
        bytes.resize(entry.size() as usize, 0);
        entry.read_exact(&mut bytes)?;
        if entry.read(&mut [0])? != 0
            || !bytes.starts_with(b"\x93NUMPY\x01\x00")
            || u16::from_le_bytes([bytes[8], bytes[9]]) > 4096
        {
            return Err("invalid Kokoro NPY member".into());
        }
        let style = ArrayView3::<f32>::view_npy(&bytes)?;
        add_style(&mut mixed, style, weight)?;
        total += weight;
    }
    if !total.is_finite() || total <= 0.0 {
        return Err("empty or invalid Kokoro voice mix".into());
    }
    mixed /= total;
    if !mixed.iter().all(|x| x.is_finite()) {
        return Err("invalid Kokoro style tensor".into());
    }
    Ok(mixed)
}

fn add_style(mixed: &mut Array3<f32>, style: ArrayView3<'_, f32>, weight: f32) -> Result<()> {
    if style.dim() != mixed.dim() {
        return Err("Kokoro voice must have shape [510,1,256]".into());
    }
    if !style.iter().all(|x| x.is_finite()) {
        return Err("non-finite Kokoro voice tensor".into());
    }
    mixed.scaled_add(weight, &style);
    Ok(())
}

fn chunks(ipa: &str) -> Vec<&str> {
    let mut result = Vec::new();
    let mut rest = ipa.trim();
    while !rest.is_empty() {
        let limit = rest.char_indices().nth(510).map_or(rest.len(), |(i, _)| i);
        let end = if limit < rest.len() {
            rest[..limit].rfind(' ').unwrap_or(limit)
        } else {
            limit
        };
        result.push(&rest[..end]);
        rest = rest[end..].trim_start();
    }
    result
}

fn append(pcm: &mut Vec<i16>, samples: &[f32], rate: u32, volume: f32, piper: bool) -> Result<()> {
    let pause = if piper && !pcm.is_empty() {
        (rate as f32 * 0.15).round() as usize
    } else {
        0
    };
    if pcm.len() + samples.len() + pause > rate as usize * 60 {
        return Err("speech exceeds one minute".into());
    }
    if samples.is_empty() || samples.iter().any(|x| !x.is_finite()) {
        return Err("model returned invalid audio".into());
    }
    let gain = if piper {
        let rms = (samples.iter().map(|&x| f64::from(x).powi(2)).sum::<f64>()
            / samples.len() as f64)
            .sqrt() as f32;
        let peak = samples.iter().fold(0f32, |max, x| max.max(x.abs()));
        volume * (0.08 / rms.max(1e-6)).min(0.85 / peak.max(1e-6))
    } else {
        volume
    };
    pcm.resize(pcm.len() + pause, 0);
    pcm.extend(
        samples
            .iter()
            .map(|x| ((x * gain).clamp(-1., 1.) * 32767.) as i16),
    );
    Ok(())
}

fn kokoro(
    root: &Path,
    cfg: &Value,
    text: &str,
    home: &Path,
    volume: f32,
) -> Result<(u32, Vec<i16>)> {
    let managed = managed_voices_root(home)?.join("Kokoro/models");
    let model =
        configured(home, &cfg["model_path"])?.unwrap_or_else(|| managed.join("kokoro-v1.0.onnx"));
    let bank =
        configured(home, &cfg["voices_path"])?.unwrap_or_else(|| managed.join("voices-v1.0.bin"));
    let _guard = lock_managed(home, "Kokoro", &[&model, &bank])?;
    let vocab: std::collections::HashMap<char, i64> = serde_json::from_str(VOCAB)?;
    let speed = number(cfg, "speed", 1.08, 0.5, 2.)?;
    let mix = styles(&bank, cfg["voice"].as_str().unwrap_or(MIX))?;
    let lang = cfg["lang"].as_str().unwrap_or("en-gb");
    let (sentences, environment) = phonemes::clauses(root, lang, text)?;
    with_session(&environment, &model, cfg, |session| {
        let input = session
            .inputs()
            .iter()
            .find(|i| matches!(i.name(), "tokens" | "input_ids"))
            .ok_or("unsupported Kokoro ONNX inputs")?
            .name()
            .to_owned();
        let mut pcm = Vec::new();
        for chunk in sentences.iter().flat_map(|s| chunks(s)) {
            let mut ids = vec![0i64];
            ids.extend(chunk.chars().filter_map(|c| vocab.get(&c)));
            let n = ids.len() - 1;
            if n == 0 {
                continue;
            }
            ids.push(0);
            let style = mix.slice(ndarray::s![n - 1, 0, ..]).to_vec();
            let outputs = session.run(ort::inputs! {
                input.as_str() => Tensor::from_array(([1, ids.len()], ids))?,
                "style" => Tensor::from_array(([1,256], style))?,
                "speed" => Tensor::from_array(([1], vec![speed]))?,
            })?;
            append(
                &mut pcm,
                outputs[0].try_extract_tensor::<f32>()?.1,
                24_000,
                volume,
                false,
            )?;
        }
        Ok((24_000, pcm))
    })
}

fn piper(
    root: &Path,
    cfg: &Value,
    text: &str,
    home: &Path,
    volume: f32,
) -> Result<(u32, Vec<i16>)> {
    let model = match configured(home, &cfg["piper_model_path"])? {
        Some(path) => path,
        None if cfg["piper_managed"] == false => {
            return Err("Select the original Piper model again.".into())
        }
        None => managed_voices_root(home)?.join("Piper/models").join(PIPER),
    };
    let _guard = lock_managed(home, "Piper", &[&model])?;
    let meta: Value = serde_json::from_reader(File::open(model.with_extension("onnx.json"))?)?;
    if meta["phoneme_type"] != "espeak" || meta["num_speakers"] != 1 {
        return Err("expected a single-speaker eSpeak Piper model".into());
    }
    let rate = meta["audio"]["sample_rate"]
        .as_u64()
        .filter(|n| (8000..=96000).contains(n))
        .ok_or("invalid Piper sample rate")? as u32;
    let language = meta["espeak"]["voice"]
        .as_str()
        .ok_or("missing Piper voice language")?;
    let map = meta["phoneme_id_map"]
        .as_object()
        .ok_or("missing Piper phoneme map")?;
    let inference = &meta["inference"];
    let scales = vec![
        number(inference, "noise_scale", 0.667, 0., 2.)?,
        number(cfg, "piper_length_scale", 1.25, 0.25, 4.)?,
        number(inference, "noise_w", 0.8, 0., 2.)?,
    ];
    let (sentences, environment) = phonemes::clauses(root, language, text)?;
    with_session(&environment, &model, cfg, |session| {
        let mut pcm = Vec::new();
        for chunk in sentences.iter().flat_map(|s| chunks(s)) {
            let mut ids = vec![];
            let mut add = |key: &str| -> Result<()> {
                for id in map
                    .get(key)
                    .and_then(Value::as_array)
                    .ok_or("invalid Piper phoneme mapping")?
                {
                    ids.push(id.as_i64().ok_or("invalid Piper phoneme ID")?);
                }
                Ok(())
            };
            add("^")?;
            add("_")?;
            for c in chunk.chars() {
                let mut buf = [0; 4];
                let key = c.encode_utf8(&mut buf);
                if map.contains_key(key) {
                    add(key)?;
                    add("_")?;
                }
            }
            add("$")?;
            let n = ids.len();
            let outputs = session.run(ort::inputs! {
                "input" => Tensor::from_array(([1,n], ids))?,
                "input_lengths" => Tensor::from_array(([1], vec![n as i64]))?,
                "scales" => Tensor::from_array(([3], scales.clone()))?,
            })?;
            append(
                &mut pcm,
                outputs[0].try_extract_tensor::<f32>()?.1,
                rate,
                volume,
                true,
            )?;
        }
        Ok((rate, pcm))
    })
}

pub fn synthesize(cfg: &Value, text: &str, out: &Path) -> std::result::Result<(), String> {
    let bytes = synthesize_wav(cfg, text)?;
    write_wav(out, &bytes).map_err(|e| e.to_string())
}

fn write_wav(out: &Path, bytes: &[u8]) -> Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(
        out.parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new(".")),
    )?;
    tmp.write_all(bytes)?;
    tmp.persist(out)?;
    Ok(())
}

pub fn synthesize_wav(cfg: &Value, text: &str) -> std::result::Result<Vec<u8>, String> {
    playback_wav(cfg, text, false)
}

pub fn playback_wav(
    cfg: &Value,
    text: &str,
    cold_output: bool,
) -> std::result::Result<Vec<u8>, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let runtime = exe
        .parent()
        .filter(|p| p.file_name().is_some_and(|n| n == "bin"))
        .and_then(Path::parent)
        .ok_or("missing native runtime directory")?;
    synthesize_in(runtime, cfg, text, cold_output).map_err(|e| e.to_string())
}

fn synthesize_in(root: &Path, cfg: &Value, text: &str, cold_output: bool) -> Result<Vec<u8>> {
    if text.trim().is_empty() || text.contains('\0') || text.chars().count() > 1000 {
        return Err("expected 1..1000 characters of speech".into());
    }
    let volume = number(cfg, "volume", 0.7, 0., 1.)?;
    #[cfg(windows)]
    let home = windows_known_folder(false)?;
    #[cfg(not(windows))]
    let home = std::env::home_dir().ok_or("home directory unavailable")?;
    // Only assistant jobs and their previews carry a boost choice.
    // Preserve the original volume path for manual speech and exports.
    let render_volume = if crate::speech_profiles::valid_boost(&cfg["voice_boost"]) {
        1.
    } else {
        volume
    };
    let (rate, mut pcm) = match cfg["tts"].as_str() {
        Some("kokoro") => kokoro(root, cfg, text, &home, render_volume)?,
        Some("piper") => piper(root, cfg, text, &home, render_volume)?,
        _ => return Err("native neural synthesis requires tts=piper or kokoro".into()),
    };
    if pcm.is_empty() {
        return Err("model returned no speech".into());
    }
    boost::apply(&mut pcm, rate, volume, &cfg["voice_boost"]);
    encode_pcm(rate, &pcm, cold_output)
}

fn encode_pcm(rate: u32, pcm: &[i16], cold_output: bool) -> Result<Vec<u8>> {
    // Keep the output device active before the first syllable in the same stream.
    let lead_frames = if cold_output { rate * 3 / 4 } else { 0 };
    let mut bytes = Vec::with_capacity(44 + (pcm.len() + lead_frames as usize) * 2);
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut wav = hound::WavWriter::new(Cursor::new(&mut bytes), spec)?;
    for _ in 0..lead_frames {
        wav.write_sample(0i16)?;
    }
    for &sample in pcm {
        wav.write_sample(sample)?;
    }
    wav.finalize()?;
    Ok(bytes)
}
