use super::*;
type Guard<'a> = dyn Fn() -> io::Result<()> + 'a;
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
fn child(mut cmd: Command, input: Option<&[u8]>, timeout: Duration, g: &Guard) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000 | 0x4);
    } // CREATE_NO_WINDOW | CREATE_SUSPENDED
    g()?;
    let mut proc = cmd
        .env_remove("JARVIS_LINE_INSTANCE")
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    #[cfg(windows)]
    let job = match child_job(&proc) {
        Ok(h) => h,
        Err(e) => {
            let _ = proc.kill();
            let _ = proc.wait();
            return Err(e);
        }
    };
    thread::scope(|scope| {
        let writer = input.map(|s| {
            let mut stdin = proc.stdin.take().unwrap();
            scope.spawn(move || stdin.write_all(s))
        });
        let end = Instant::now() + timeout;
        let res = (|| loop {
            if let Some(exit) = proc.try_wait()? {
                break if exit.success() {
                    Ok(())
                } else {
                    Err(io::Error::other("audio command failed"))
                };
            }
            g()?;
            if Instant::now() >= end {
                return Err(io::Error::new(
                    ErrorKind::TimedOut,
                    "audio command timed out",
                ));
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
            w.join().map_err(|_| io::Error::other("input failed"))??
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
    let tts = cfg["tts"].as_str().unwrap_or("system").to_ascii_lowercase();
    match tts.as_str() {
        "command" => {
            if cfg["command_mode"] == "file" {
                let wav = tempfile::Builder::new()
                    .suffix(".wav")
                    .tempfile()?
                    .into_temp_path();
                child(
                    custom_command(cfg, "command", text, &wav)?,
                    None,
                    timeout(cfg)?,
                    g,
                )?;
                g()?;
                if cfg["player"].is_null() {
                    let mut bytes = Vec::new();
                    read_file(&wav)?.take(MAX + 1).read_to_end(&mut bytes)?;
                    play_bytes(&bytes, g)
                } else {
                    child(
                        custom_command(cfg, "player", text, &wav)?,
                        None,
                        timeout(cfg)?,
                        g,
                    )
                }
            } else {
                child(
                    custom_command(cfg, "command", text, Path::new(""))?,
                    None,
                    timeout(cfg)?,
                    g,
                )
            }
        }
        "system" | "windows" => system(cfg, text, g),
        "piper" | "kokoro" => {
            let volume = number(cfg, "volume", 0.7)?;
            if !(0.0..=1.0).contains(&volume) {
                return Err(invalid("invalid volume"));
            }
            if volume == 0. {
                return Ok(());
            }
            let wav = jarvis_line_native::voices::synthesize_wav(cfg, text)
                .map_err(|_| io::Error::other("offline synthesis failed"))?;
            play_bytes(&wav, g)
        }
        _ => Err(invalid("unsupported Windows speech provider")),
    }
}
pub(super) fn chime(cfg: &Value, g: &Guard) -> io::Result<()> {
    let vol = number(cfg, "final_chime_volume", 1.)?.clamp(0., 1.);
    if vol == 0. {
        return Ok(());
    }
    let mut bytes = vec![0; 44 + 8640 * 2];
    let len = unsafe {
        jarvis_line_native::chime::jarvis_line_chime_wav(vol, bytes.as_mut_ptr(), bytes.len())
    };
    if len == 0 {
        return Err(invalid("could not render chime"));
    }
    play_bytes(&bytes[..len], g)
}
fn play_bytes(bytes: &[u8], g: &Guard) -> io::Result<()> {
    let mut cmd = Command::new(std::env::current_exe()?);
    cmd.args(["native-play", "--stdin"]);
    pipe_wav(cmd, bytes, g)
}
fn pipe_wav(cmd: Command, bytes: &[u8], g: &Guard) -> io::Result<()> {
    g()?;
    validate_wav(bytes)?;
    child(cmd, Some(bytes), Duration::from_secs(65), g)
}
fn validate_wav(bytes: &[u8]) -> io::Result<()> {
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
    Ok(())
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
    validate_wav(&bytes)?;
    #[cfg(windows)]
    {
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
fn system(cfg: &Value, text: &str, g: &Guard) -> io::Result<()> {
    use std::os::windows::ffi::OsStringExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetSystemDirectoryW(buf: *mut u16, size: u32) -> u32;
    }
    let rate = number(cfg, "system_rate", 0.)?;
    let vol = number(cfg, "volume", 0.7)?;
    if !(-10.0..=10.).contains(&rate) || !(0.0..=1.0).contains(&vol) {
        return Err(invalid("invalid Windows voice rate or volume"));
    }
    if vol == 0. {
        return Ok(());
    }
    let mut dir = vec![0u16; 32768];
    let n = unsafe { GetSystemDirectoryW(dir.as_mut_ptr(), dir.len() as u32) } as usize;
    if n == 0 || n >= dir.len() {
        return Err(io::Error::other("cannot locate Windows PowerShell"));
    }
    let mut cmd = Command::new(
        PathBuf::from(OsString::from_wide(&dir[..n]))
            .join(r"WindowsPowerShell\v1.0\powershell.exe"),
    );
    const SCRIPT:&str=concat!("$ErrorActionPreference='Stop'; [Console]::InputEncoding=[Text.UTF8Encoding]::new($false); ",
        "Add-Type -AssemblyName System.Speech; $s=New-Object System.Speech.Synthesis.SpeechSynthesizer; try { ",
        "$s.Volume=[int]$env:JL_VOLUME; $s.Rate=[int]$env:JL_RATE; if ($env:JL_VOICE) {$s.SelectVoice($env:JL_VOICE)}; ",
        "$text=[Console]::In.ReadToEnd(); if ($text.Length -gt 0) {$s.SetOutputToDefaultAudioDevice(); $s.Speak($text)} } finally {$s.Dispose()}");
    cmd.args([
        "-NoLogo",
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        SCRIPT,
    ])
    .env("JL_VOLUME", ((vol * 100.) as u32).to_string())
    .env("JL_RATE", (rate as i32).to_string())
    .env("JL_VOICE", cfg["system_voice"].as_str().unwrap_or(""));
    child(cmd, Some(text.as_bytes()), Duration::from_secs(60), g)
}
#[cfg(not(windows))]
fn system(_: &Value, _: &str, _: &Guard) -> io::Result<()> {
    Err(io::Error::other("Windows voice unavailable"))
}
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
        fs::write(path, b).unwrap();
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
    }
}
