use super::*;
use jarvis_line_native::audio_output;
type Guard<'a> = dyn Fn() -> io::Result<()> + 'a;

#[derive(Debug)]
enum SpeechError {
    BeforePlayback(io::Error),
    Terminal(io::Error),
}
type SpeechResult = Result<(), SpeechError>;

impl From<io::Error> for SpeechError {
    fn from(error: io::Error) -> Self {
        Self::BeforePlayback(error)
    }
}
impl From<SpeechError> for io::Error {
    fn from(error: SpeechError) -> Self {
        match error {
            SpeechError::BeforePlayback(error) | SpeechError::Terminal(error) => error,
        }
    }
}
fn number(cfg: &Value, k: &str, d: f64) -> io::Result<f64> {
    let v = &cfg[k];
    if v.is_null() {
        return Ok(d);
    }
    v.as_f64()
        .or_else(|| v.as_str()?.parse().ok())
        .filter(|v| v.is_finite())
        .ok_or_else(|| invalid("invalid audio setting"))
}
fn timeout(cfg: &Value) -> io::Result<Duration> {
    let seconds = number(cfg, "command_timeout_seconds", 60.)?;
    if !(0.01..=3600.).contains(&seconds) {
        return Err(invalid("invalid command timeout"));
    }
    Ok(Duration::from_secs_f64(seconds))
}
// A trusted command may take arguments, but the worker never interpolates text into a shell.
fn custom_command(cfg: &Value, key: &str, text: &str, path: &Path) -> io::Result<Command> {
    let args = cfg[key]
        .as_array()
        .ok_or_else(|| invalid("expected argv array"))?;
    let exe = args
        .first()
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| invalid("missing executable"))?;
    #[cfg(windows)]
    if Path::new(exe)
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("cmd") || s.eq_ignore_ascii_case("bat"))
    {
        return Err(invalid(
            "configure an executable, not an implicit batch shell",
        ));
    }
    let mut cmd = Command::new(exe);
    let json = serde_json::to_string(text)?;
    let output = path.to_string_lossy();
    for arg in args.iter().skip(1) {
        let mut s = arg.as_str().ok_or_else(|| invalid("invalid argv"))?;
        let mut val = String::new();
        while let Some(i) = s.find('{') {
            val.push_str(&s[..i]);
            s = &s[i..];
            if let Some(t) = s.strip_prefix("{text}") {
                val.push_str(text);
                s = t
            } else if let Some(t) = s.strip_prefix("{output}") {
                val.push_str(&output);
                s = t
            } else if let Some(t) = s.strip_prefix("{text_json}") {
                val.push_str(&json);
                s = t
            } else {
                val.push('{');
                s = &s[1..]
            }
        }
        val.push_str(s);
        cmd.arg(val);
    }
    if let Some(d) = cfg["command_cwd"].as_str() {
        cmd.current_dir(d);
    }
    if let Some(e) = cfg["command_env"].as_object() {
        for (k, v) in e {
            cmd.env(
                k,
                v.as_str()
                    .ok_or_else(|| invalid("invalid command environment"))?,
            );
        }
    }
    Ok(cmd)
}
fn child(
    cmd: Command,
    input: Option<&[u8]>,
    timeout: Duration,
    audible: bool,
    g: &Guard,
) -> SpeechResult {
    child_io(cmd, input, timeout, audible, None, g)
}

fn child_io(
    mut cmd: Command,
    input: Option<&[u8]>,
    timeout: Duration,
    audible: bool,
    capture: Option<&mut Vec<u8>>,
    g: &Guard,
) -> SpeechResult {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000 | 0x4);
    } // CREATE_NO_WINDOW | CREATE_SUSPENDED
    g().map_err(SpeechError::Terminal)?;
    let mut proc = cmd
        .env_remove("JARVIS_LINE_INSTANCE")
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(if capture.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stderr(Stdio::null())
        .spawn()?;
    #[cfg(windows)]
    let job = match child_job(&proc) {
        Ok(h) => h,
        Err(e) => {
            let _ = proc.kill();
            let _ = proc.wait();
            return Err(e.into());
        }
    };
    // An audible process can already have played a prefix when any later error is observed.
    let after_launch = |error| {
        if audible {
            SpeechError::Terminal(error)
        } else {
            SpeechError::BeforePlayback(error)
        }
    };
    thread::scope(|scope| {
        let reader = capture.map(|bytes| {
            let stdout = proc.stdout.take().unwrap();
            scope.spawn(move || stdout.take(MAX + 1).read_to_end(bytes))
        });
        let writer = input.map(|s| {
            let mut stdin = proc.stdin.take().unwrap();
            scope.spawn(move || stdin.write_all(s))
        });
        let end = Instant::now() + timeout;
        let res = (|| loop {
            if let Some(exit) = proc.try_wait().map_err(after_launch)? {
                break if exit.success() {
                    Ok(())
                } else {
                    Err(after_launch(io::Error::other("audio command failed")))
                };
            }
            g().map_err(SpeechError::Terminal)?;
            if Instant::now() >= end {
                return Err(after_launch(io::Error::new(
                    ErrorKind::TimedOut,
                    "audio command timed out",
                )));
            }
            thread::sleep(Duration::from_millis(40));
        })();
        #[cfg(windows)]
        drop(job); // Cancels descendants as well, before joining a potentially blocked pipe writer.
        if res.is_err() {
            let _ = proc.kill();
            let _ = proc.wait();
        }
        res?;
        if let Some(w) = writer {
            w.join()
                .unwrap_or_else(|_| Err(io::Error::other("input failed")))
                .map_err(after_launch)?
        }
        if let Some(r) = reader {
            r.join()
                .unwrap_or_else(|_| Err(io::Error::other("output failed")))
                .map_err(after_launch)?;
        }
        Ok(())
    })
}
#[cfg(windows)]
fn child_job(child: &std::process::Child) -> io::Result<std::os::windows::io::OwnedHandle> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::{
        Foundation::INVALID_HANDLE_VALUE,
        System::{Diagnostics::ToolHelp::*, JobObjects::*, Threading::*},
    };
    unsafe {
        let h = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if h.is_null() {
            return Err(io::Error::last_os_error());
        }
        let job = OwnedHandle::from_raw_handle(h);
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if SetInformationJobObject(
            h,
            JobObjectExtendedLimitInformation,
            (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            std::mem::size_of_val(&limits) as u32,
        ) == 0
            || AssignProcessToJobObject(h, child.as_raw_handle()) == 0
        {
            return Err(io::Error::last_os_error());
        }
        // Rust 1.89 does not expose the primary thread handle. The suspended child
        // has exactly one thread and cannot run (or spawn children) until this succeeds.
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if snap == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let _snap = OwnedHandle::from_raw_handle(snap);
        let mut e: THREADENTRY32 = std::mem::zeroed();
        e.dwSize = std::mem::size_of_val(&e) as u32;
        let mut ok = Thread32First(snap, &mut e);
        while ok != 0 {
            if e.th32OwnerProcessID == child.id() {
                let t = OpenThread(
                    THREAD_SUSPEND_RESUME | THREAD_QUERY_LIMITED_INFORMATION,
                    0,
                    e.th32ThreadID,
                );
                if t.is_null() {
                    return Err(io::Error::last_os_error());
                }
                let _thread = OwnedHandle::from_raw_handle(t);
                if GetProcessIdOfThread(t) != child.id() || ResumeThread(t) == u32::MAX {
                    return Err(io::Error::last_os_error());
                }
                return Ok(job);
            }
            ok = Thread32Next(snap, &mut e);
        }
        Err(io::Error::other("suspended audio process unavailable"))
    }
}
pub(super) fn speak(cfg: &Value, text: &str, g: &Guard) -> io::Result<()> {
    audio_output::available(cfg).map_err(io::Error::other)?;
    let tts = cfg["tts"]
        .as_str()
        .unwrap_or("system")
        .trim()
        .to_ascii_lowercase();
    let fallback = cfg["fallback_tts"]
        .as_str()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    match speak_with(&tts, cfg, text, g) {
        Err(SpeechError::BeforePlayback(_)) if !fallback.is_empty() && fallback != tts => {
            speak_with(&fallback, cfg, text, g)
        }
        result => result,
    }
    .map_err(Into::into)
}
fn speak_with(backend: &str, cfg: &Value, text: &str, g: &Guard) -> SpeechResult {
    g().map_err(SpeechError::Terminal)?;
    let device = selected_output(cfg)?;
    match backend {
        "command" => {
            if !device.is_empty() && (cfg["command_mode"] != "file" || !cfg["player"].is_null()) {
                return Err(SpeechError::Terminal(invalid(
                    "external_player_output_unsupported",
                )));
            }
            if cfg["command_mode"] == "file" {
                let work = super::super::AudioJob::new()?;
                let mut wav = tempfile::Builder::new()
                    .prefix("jarvis_")
                    .suffix(".wav")
                    .tempfile_in(work.path())?;
                work.track(wav.as_file(), wav.path())?;
                wav.disable_cleanup(true);
                let wav = wav.into_temp_path();
                child(
                    custom_command(cfg, "command", text, &wav)?,
                    None,
                    timeout(cfg)?,
                    false,
                    g,
                )?;
                g().map_err(SpeechError::Terminal)?;
                if cfg["player"].is_null() {
                    let mut bytes = Vec::new();
                    read_file(&wav)?.take(MAX + 1).read_to_end(&mut bytes)?;
                    play_bytes(cfg, &bytes, g)
                } else {
                    child(
                        custom_command(cfg, "player", text, &wav)?,
                        None,
                        timeout(cfg)?,
                        true,
                        g,
                    )
                }
            } else {
                child(
                    custom_command(cfg, "command", text, Path::new(""))?,
                    None,
                    timeout(cfg)?,
                    true,
                    g,
                )
            }
        }
        "system" | "windows" => system(cfg, text, g),
        "piper" | "kokoro" => {
            let volume = number(cfg, "volume", 0.7)?;
            if !(0.0..=1.0).contains(&volume) {
                return Err(SpeechError::Terminal(invalid("invalid volume")));
            }
            if volume == 0. {
                return Ok(());
            }
            let mut selected = cfg.clone();
            selected["tts"] = backend.into();
            let check = || {
                super::super::playback_check(cfg, backend)
                    .map_err(|_| SpeechError::Terminal(invalid("model_unavailable")))
            };
            let strict = check()?;
            let wav =
                jarvis_line_native::voices::synthesize_wav(&selected, text).map_err(|_| {
                    if strict {
                        SpeechError::Terminal(invalid("model_unavailable"))
                    } else {
                        SpeechError::BeforePlayback(io::Error::other("offline synthesis failed"))
                    }
                })?;
            if strict {
                check()?;
            }
            play_bytes(cfg, &wav, g)
        }
        _ => Err(invalid("unsupported Windows speech provider").into()),
    }
}
pub(super) fn chime(cfg: &Value, tone: &str, g: &Guard) -> io::Result<()> {
    let vol = number(cfg, "final_chime_volume", 1.)?.clamp(0., 1.);
    if vol == 0. {
        return Ok(());
    }
    audio_output::available(cfg).map_err(io::Error::other)?;
    let bytes = jarvis_line_native::chime::render(tone, vol);
    play_bytes(cfg, &bytes, g).map_err(Into::into)
}
fn selected_output(cfg: &Value) -> Result<&str, SpeechError> {
    audio_output::selected(cfg).map_err(|e| SpeechError::Terminal(invalid(e)))
}
fn native_player(cfg: &Value) -> Result<Command, SpeechError> {
    let mut cmd = Command::new(std::env::current_exe()?);
    cmd.args(["native-play", "--stdin"])
        .env("JL_OUTPUT_DEVICE", selected_output(cfg)?);
    Ok(cmd)
}
fn play_bytes(cfg: &Value, bytes: &[u8], g: &Guard) -> SpeechResult {
    pipe_wav(native_player(cfg)?, bytes, g)
}
fn pipe_wav(cmd: Command, bytes: &[u8], g: &Guard) -> SpeechResult {
    g().map_err(SpeechError::Terminal)?;
    validate_wav(bytes)?;
    child(cmd, Some(bytes), Duration::from_secs(65), true, g)
}
fn validate_wav(bytes: &[u8]) -> io::Result<(hound::WavSpec, usize)> {
    if !(44..=16 * 1024 * 1024).contains(&bytes.len())
        || &bytes[..4] != b"RIFF"
        || &bytes[8..12] != b"WAVE"
        || u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize != bytes.len() - 8
    {
        return Err(invalid("incomplete WAV"));
    }
    let mut cursor = io::Cursor::new(bytes);
    let reader = hound::WavReader::new(&mut cursor).map_err(|_| invalid("invalid PCM WAV"))?;
    let spec = reader.spec();
    if spec.sample_format != hound::SampleFormat::Int
        || spec.bits_per_sample != 16
        || !(1..=2).contains(&spec.channels)
        || !(8000..=192000).contains(&spec.sample_rate)
        || reader.duration() == 0
        || u64::from(reader.duration()) > u64::from(spec.sample_rate) * 60
    {
        return Err(invalid("unsupported WAV"));
    }
    let n = u64::from(reader.len()) * 2;
    if cursor.position() + n != bytes.len() as u64 {
        return Err(invalid("incomplete or trailing PCM data"));
    }
    Ok((spec, cursor.position() as usize))
}
pub(super) fn native_play() -> io::Result<()> {
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let result = io::stdin()
            .lock()
            .take(MAX + 1)
            .read_to_end(&mut bytes)
            .map(|_| bytes);
        let _ = tx.send(result);
    });
    let bytes = rx
        .recv_timeout(Duration::from_secs(10))
        .map_err(|_| io::Error::new(ErrorKind::TimedOut, "incomplete WAV input"))??;
    let (_spec, _offset) = validate_wav(&bytes)?;
    #[cfg(windows)]
    {
        if let Some(id) = std::env::var_os("JL_OUTPUT_DEVICE").filter(|s| !s.is_empty()) {
            let id = id
                .to_str()
                .ok_or_else(|| invalid("invalid output device"))?;
            return audio_output::play_pcm(id, _spec, bytes, _offset);
        }
        use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_MEMORY, SND_NODEFAULT, SND_SYNC};
        // Synchronous: bytes are valid until the driver finishes. Parent owns our
        // kill-on-close job and never retries an uncertain, failed or cancelled play.
        if unsafe {
            PlaySoundW(
                bytes.as_ptr().cast(),
                std::ptr::null_mut(),
                SND_MEMORY | SND_NODEFAULT | SND_SYNC,
            )
        } != 0
        {
            return Ok(());
        }
    }
    Err(io::Error::other("wave playback unavailable"))
}
#[cfg(windows)]
fn system(cfg: &Value, text: &str, g: &Guard) -> SpeechResult {
    use std::os::windows::ffi::OsStringExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetSystemDirectoryW(buf: *mut u16, size: u32) -> u32;
    }
    let rate = number(cfg, "system_rate", 0.)?;
    let vol = number(cfg, "volume", 0.7)?;
    if !(-10.0..=10.).contains(&rate) || !(0.0..=1.0).contains(&vol) {
        return Err(invalid("invalid Windows voice rate or volume").into());
    }
    if vol == 0. {
        return Ok(());
    }
    let mut dir = vec![0u16; 32768];
    let n = unsafe { GetSystemDirectoryW(dir.as_mut_ptr(), dir.len() as u32) } as usize;
    if n == 0 || n >= dir.len() {
        return Err(io::Error::other("cannot locate Windows PowerShell").into());
    }
    let mut cmd = Command::new(
        PathBuf::from(OsString::from_wide(&dir[..n]))
            .join(r"WindowsPowerShell\v1.0\powershell.exe"),
    );
    const SETUP: &str = concat!(
        "$ErrorActionPreference='Stop'; [Console]::InputEncoding=[Text.UTF8Encoding]::new($false); ",
        "Add-Type -AssemblyName System.Speech; ",
        "$s=New-Object System.Speech.Synthesis.SpeechSynthesizer; try { ",
        "$s.Volume=[int]$env:JL_VOLUME; $s.Rate=[int]$env:JL_RATE; ",
        "if ($env:JL_VOICE) {$s.SelectVoice($env:JL_VOICE)}; ",
        "$text=[Console]::In.ReadToEnd(); if ($text.Length -gt 0) {"
    );
    // With a pinned device, System.Speech only synthesizes. Its audio stays in
    // memory and follows the same cancellable PCM path as Piper and the chime.
    let pinned = !selected_output(cfg)?.is_empty();
    let render = if pinned {
        concat!(
            "$m=[IO.MemoryStream]::new(); $s.SetOutputToWaveStream($m); ",
            "$s.Speak($text); $s.SetOutputToNull(); $bytes=$m.ToArray(); ",
            "[Console]::OpenStandardOutput().Write($bytes,0,$bytes.Length)"
        )
    } else {
        "$s.SetOutputToDefaultAudioDevice(); $s.Speak($text)"
    };
    let script = [SETUP, render, "} } finally {$s.Dispose()}"].concat();
    cmd.args([
        "-NoLogo",
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        &script,
    ])
    .env("JL_VOLUME", ((vol * 100.) as u32).to_string())
    .env("JL_RATE", (rate as i32).to_string())
    .env("JL_VOICE", cfg["system_voice"].as_str().unwrap_or(""));
    if pinned {
        let mut wav = Vec::new();
        child_io(
            cmd,
            Some(text.as_bytes()),
            Duration::from_secs(60),
            false,
            Some(&mut wav),
            g,
        )?;
        play_bytes(cfg, &wav, g)
    } else {
        child(cmd, Some(text.as_bytes()), Duration::from_secs(60), true, g)
    }
}
#[cfg(not(windows))]
fn system(_: &Value, _: &str, _: &Guard) -> SpeechResult {
    Err(io::Error::other("Windows voice unavailable").into())
}
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(super) fn rss() -> u64 {
    jarvis_line_native::jarvis_resident_bytes_v1(std::process::id() as i32)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(super) fn rss() -> u64 {
    #[cfg(windows)]
    {
        #[repr(C)]
        struct Info {
            cb: u32,
            faults: u32,
            peak: usize,
            working: usize,
            rest: [usize; 6],
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn GetCurrentProcess() -> usize;
            fn K32GetProcessMemoryInfo(h: usize, info: *mut Info, cb: u32) -> i32;
        }
        let cb = std::mem::size_of::<Info>() as u32;
        let mut info = Info {
            cb,
            faults: 0,
            peak: 0,
            working: 0,
            rest: [0; 6],
        };
        if unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut info, cb) } != 0 {
            return info.working as u64;
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_player_receives_only_the_saved_route_including_explicit_default() {
        for device in ["", "{0.0.0.00000000}.{abc-123}"] {
            let cmd = native_player(&json!({"output_device":device})).unwrap();
            assert_eq!(
                cmd.get_args().collect::<Vec<_>>(),
                ["native-play", "--stdin"]
            );
            assert!(cmd
                .get_envs()
                .any(|(k, v)| k == "JL_OUTPUT_DEVICE" && v == Some(std::ffi::OsStr::new(device))));
        }
        assert!(native_player(&json!({"output_device":13})).is_err());
    }
    #[test]
    fn pinned_output_cannot_launch_external_speakers_or_a_default_fallback() {
        for cfg in [
            json!({"tts":"command", "output_device":"headset"}),
            json!({"tts":"command", "command_mode":"file","player":["invalid"],"output_device":"headset"}),
            json!({"tts":"command","output_device":false}),
        ] {
            assert!(matches!(
                speak_with("command", &cfg, "sample", &|| Ok(())),
                Err(SpeechError::Terminal(_))
            ));
        }
    }
    #[test]
    fn capture_wav_fixture() {
        let Some(path) = std::env::var_os("JL_CAPTURE_TEST_WAVE") else {
            return;
        };
        if std::env::var_os("JL_CAPTURE_STALL").is_some() {
            thread::sleep(Duration::from_secs(10))
        }
        let mut b = Vec::new();
        io::stdin().lock().read_to_end(&mut b).unwrap();
        validate_wav(&b).unwrap();
        if std::env::var_os("JL_CAPTURE_ECHO").is_some() {
            io::stdout().lock().write_all(&b).unwrap();
        }
        fs::write(path, b).unwrap();
        if std::env::var_os("JL_CAPTURE_PLAYING").is_some() {
            thread::sleep(Duration::from_secs(10));
        }
    }
    #[test]
    fn bounded_pcm_transport_is_literal_and_cancellable() {
        let dir = tempfile::tempdir().unwrap();
        let sink = dir.path().join("recorded.wav");
        let mut wav = Vec::new();
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 24000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::new(io::Cursor::new(&mut wav), spec).unwrap();
        for _ in 0..128_000 {
            writer.write_sample(0i16).unwrap()
        }
        writer.finalize().unwrap();
        let command = || {
            let mut c = Command::new(std::env::current_exe().unwrap());
            c.arg("capture_wav_fixture")
                .env("JL_CAPTURE_TEST_WAVE", &sink);
            c
        };
        pipe_wav(command(), &wav, &|| Ok(())).unwrap();
        assert_eq!(fs::read(&sink).unwrap(), wav);
        fs::remove_file(&sink).unwrap();
        assert!(pipe_wav(command(), &wav[..wav.len() - 2], &|| Ok(())).is_err());
        let start = Instant::now();
        let mut c = command();
        c.env("JL_CAPTURE_STALL", "1");
        assert!(pipe_wav(
            c,
            &wav,
            &|| if start.elapsed() > Duration::from_millis(120) {
                Err(io::Error::other("cancelled"))
            } else {
                Ok(())
            }
        )
        .is_err());
        assert!(start.elapsed() < Duration::from_secs(3) && !sink.exists());

        // Simulate the System.Speech child, including binary stdout exceeding
        // pipe capacity. The test runner also writes its own text to stdout.
        let mut synth = command();
        synth.env("JL_CAPTURE_ECHO", "1");
        let mut captured = Vec::new();
        child_io(
            synth,
            Some(&wav),
            Duration::from_secs(3),
            false,
            Some(&mut captured),
            &|| Ok(()),
        )
        .unwrap();
        let at = captured.windows(4).position(|s| s == b"RIFF").unwrap();
        assert_eq!(&captured[at..at + wav.len()], wav);
        fs::remove_file(&sink).unwrap();

        // Cancellation also terminates a player after the complete WAV has
        // reached the sink, without sending it to another player.
        let mut active = command();
        active.env("JL_CAPTURE_PLAYING", "1");
        let start = Instant::now();
        let interrupted = pipe_wav(active, &wav, &|| {
            if sink.exists() {
                Err(io::Error::other("cancelled"))
            } else {
                Ok(())
            }
        });
        assert!(matches!(interrupted,Err(SpeechError::Terminal(e)) if e.to_string()=="cancelled"));
        assert!(start.elapsed() < Duration::from_secs(3));
    }
}
