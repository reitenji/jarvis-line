use super::*;
use sha2::{Digest, Sha256};
use std::io;

struct Pin(&'static str, u64, &'static str);
const PIPER: [Pin; 2] = [
    Pin(
        "en_GB-jarvis-high.onnx",
        63516687,
        "6cc4ace257f80b04e222ee669f7cd8285e3edbee3c31d40ae7a75f2b8a2a970a",
    ),
    Pin(
        "en_GB-jarvis-high.onnx.json",
        4860,
        "8a9d54e6f67a4ee433bf35025d5ad50197ca459fcb4ec3a5b8f140492884dce0",
    ),
];
const KOKORO: [Pin; 2] = [
    Pin(
        "kokoro-v1.0.onnx",
        325532387,
        "7d5df8ecf7d4b1878015a32686053fd0eebe2bc377234608764cc0ef3636a6c5",
    ),
    Pin(
        "voices-v1.0.bin",
        28214398,
        "bca610b8308e8d99f32e6fe4197e7ec01679264efed0cac9140fe9c29f1fbf7d",
    ),
];
fn pinned(path: &Path, p: &Pin) -> Result<()> {
    let mut file = fs::File::open(path)?;
    ensure!(file.metadata()?.len() == p.1, "{}: size mismatch", p.0);
    let mut digest = digest_io::IoWrapper(Sha256::new());
    io::copy(&mut file, &mut digest)?;
    ensure!(
        hex::encode(digest.0.finalize()) == p.2,
        "{}: SHA-256 mismatch",
        p.0
    );
    Ok(())
}

pub fn render(home: &Home, engine: &str, label: &str) -> Result<PathBuf> {
    let path = home.path().join(format!("{label}.wav"));
    ensure!(!path.exists(), "render output already exists");
    home.run(
        &[
            "tts",
            "render",
            "--output",
            arg(&path)?,
            "--text",
            "Both engines are ready for a local voice test.",
        ],
        None,
    )?;
    let mut wav = hound::WavReader::open(&path)?;
    let spec = wav.spec();
    let rate = if engine == "piper" { 22050 } else { 24000 };
    ensure!(
        spec.sample_format == hound::SampleFormat::Int
            && spec.channels == 1
            && spec.bits_per_sample == 16
            && spec.sample_rate == rate,
        "{engine}: unexpected WAV format {spec:?}"
    );
    let (mut count, mut energy, mut peak) = (0u64, 0.0, 0i32);
    for sample in wav.samples::<i16>() {
        let s = i32::from(sample?);
        count += 1;
        energy += f64::from(s).powi(2);
        peak = peak.max(s.abs());
    }
    let duration = count as f64 / f64::from(rate);
    let rms = (energy / count as f64).sqrt() / 32768.0;
    ensure!(
        duration > 0.5 && duration < 15.0 && peak > 300 && rms > 0.001 && rms < 0.8,
        "{engine}: invalid audio: duration={duration} rms={rms} peak={peak}"
    );
    println!("{engine}_{label}: {rate} Hz, {count} samples, RMS {rms:.5}");
    Ok(path)
}

pub fn native(home: &Home, model: &Path, voices: &Path, piper: &Path) -> Result<()> {
    let config = home
        .account
        .join("Library/Application Support/Jarvis Line/config.json");
    fs::create_dir_all(config.parent().unwrap())?;
    for (engine, mut data) in [
        (
            "piper",
            json!({"piper_model_path":piper.canonicalize()?,"piper_length_scale":1.25}),
        ),
        (
            "kokoro",
            json!({"model_path":model.canonicalize()?,"voices_path":voices.canonicalize()?,"voice":"bm_george:70,bm_lewis:30","speed":1.08,"lang":"en-gb"}),
        ),
    ] {
        data["tts"] = json!(engine);
        data["volume"] = json!(0.35);
        data["fallback_tts"] = Value::Null;
        fs::write(&config, serde_json::to_vec(&data)?)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&config, fs::Permissions::from_mode(0o600))?;
        }
        let path = render(home, engine, "native")?;
        let (ok, _, err) = capture(
            home.cmd(&home.cli.with_file_name("jarvis-play"))
                .arg("--validate"),
            &fs::read(&path)?,
            10,
        )?;
        ensure!(ok, "jarvis-play rejected rendered audio: {err}");
        fs::remove_file(path)?;
        println!("{engine}_native_audio_ok");
    }
    Ok(())
}

pub fn install(app: &Path) -> Result<()> {
    let app = app.canonicalize()?;
    let runtime = app.join("Contents/Resources/runtime");
    let cli = runtime.join("bin/jarvis-line");
    ensure!(
        runtime.join(".jarvis-line-bundled").is_file() && cli.is_file(),
        "not a bundled CLI"
    );
    ensure!(
        Command::new("/usr/bin/codesign")
            .args(["--verify", "--deep", "--strict"])
            .arg(&app)
            .status()?
            .success(),
        "bundle signature verification failed"
    );
    for (engine, label, pins) in [("piper", "Piper", &PIPER), ("kokoro", "Kokoro", &KOKORO)] {
        exercise(&Home::new(&cli)?, engine, label, pins)
            .with_context(|| format!("verify {engine} guided install"))?;
    }
    Ok(())
}

fn exercise(home: &Home, engine: &str, label: &str, pins: &[Pin; 2]) -> Result<()> {
    let ready = format!("{engine}_ready");
    let before = home.inspect()?;
    ensure!(
        before["needs_setup"] == true && before["environment"][&ready] == false,
        "home was not clean"
    );
    let mut p = plan();
    p["tts"] = json!(engine);
    p[format!("install_{engine}")] = json!(true);
    p[format!("accept_{engine}_license")] = json!(true);
    let start = Instant::now();
    let applied = home.json(&["setup", "apply", "--stdin", "--json"], Some(p))?;
    ensure!(applied["ok"] == true, "guided install failed: {applied}");
    let root = home
        .account
        .join("Library/Application Support/Jarvis Line/Voices")
        .join(label)
        .join("models");
    for pin in pins {
        pinned(&root.join(pin.0), pin)?;
    }
    println!(
        "{engine}_pinned_install_ok: {} bytes in {:.2}s",
        pins[0].1 + pins[1].1,
        start.elapsed().as_secs_f64()
    );
    home.run(&[engine, "verify"], None)?;
    home.run(&["tts", "use", engine], None)?;
    ensure!(
        home.inspect()?["current"]["tts"] == engine,
        "unexpected selected backend"
    );
    render(home, engine, "managed")?;
    home.config(json!({"fallback_tts":"system"}))?;
    let sidecar = root.join(pins[1].0);
    let held = sidecar.with_extension("held");
    fs::rename(&sidecar, &held)?;
    let missing = home.path().join("missing.wav");
    ensure!(
        home.fail(&[
            "tts",
            "render",
            "--output",
            arg(&missing)?,
            "--text",
            "Negative control."
        ])?
        .contains("No such file")
            && !missing.exists(),
        "missing-model control failed"
    );
    let external = home
        .account
        .join(".jarvis-line/tts")
        .join(format!("{engine}-models"));
    fs::create_dir_all(&external)?;
    let alt = external.join(pins[1].0);
    let model = external.join(pins[0].0);
    fs::copy(root.join(pins[0].0), &model)?;
    if engine == "kokoro" {
        let mut src = zip::ZipArchive::new(fs::File::open(&held)?)?;
        let mut dst = zip::ZipWriter::new(fs::File::create_new(&alt)?);
        for n in ["bm_george.npy", "bm_lewis.npy"] {
            dst.start_file(
                n,
                zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Stored),
            )?;
            io::copy(&mut src.by_name(n)?, &mut dst)?;
        }
        dst.finish()?;
    } else {
        fs::copy(&held, &alt)?;
        fs::OpenOptions::new()
            .append(true)
            .open(&alt)?
            .write_all(b"\n")?;
    }
    ensure!(
        alt.metadata()?.len() != pins[1].1,
        "noncanonical fixture has official size"
    );
    fs::copy(&alt, &sidecar)?;
    for args in [&[engine, "status"][..], &["tts", "use", engine]] {
        ensure!(
            home.fail(args)?.contains("mismatch"),
            "managed pin bypassed: {args:?}"
        );
    }
    fs::copy(&held, &sidecar)?;
    {
        let mut f = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&sidecar)?;
        let mut b = [0];
        f.read_exact(&mut b)?;
        f.rewind()?;
        f.write_all(&[b[0] ^ 1])?;
    }
    ensure!(
        home.fail(&["tts", "use", engine])?
            .contains("SHA-256 mismatch"),
        "same-size managed tampering missed"
    );
    fs::rename(&held, &sidecar)?;
    if engine == "kokoro" {
        home.run(
            &[
                "kokoro",
                "configure",
                "--model-path",
                arg(&model)?,
                "--voices-path",
                arg(&alt)?,
            ],
            None,
        )?;
    } else {
        home.config(json!({"piper_model_path":model}))?;
    }
    home.run(&["tts", "use", engine], None)?;
    home.run(&[engine, "status"], None)?;
    ensure!(
        home.inspect()?["environment"][&ready] == true,
        "external pair not ready"
    );
    ensure!(
        home.fail(&[engine, "verify"])?.contains("mismatch"),
        "external pair reported official"
    );
    render(home, engine, "external")?;
    fs::rename(external, home.path().join("unavailable"))?;
    home.fail(&[engine, "status"])?;
    home.fail(&["tts", "use", engine])?;
    ensure!(
        home.inspect()?["environment"][&ready] == false,
        "missing external pair used managed fallback"
    );
    absent(home.path(), "pyvenv.cfg")?;
    println!("{engine}_missing_tampered_and_external_controls_ok");
    Ok(())
}
