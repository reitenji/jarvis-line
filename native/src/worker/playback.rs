use super::*;
use jobs::field;
use std::ffi::OsString;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};

pub(super) enum Error {
    Before(&'static str),
    After(&'static str),
    Skip(&'static str),
}
impl Error {
    pub(super) fn reason(&self) -> &'static str {
        match self {
            Self::Before(s) | Self::After(s) | Self::Skip(s) => s,
        }
    }
}
pub(super) type Result<T> = std::result::Result<T, Error>;
pub(super) type Guard<'a> = dyn Fn() -> Result<()> + 'a;

fn private_job() -> Result<crate::location::scratch::Job> {
    crate::location::scratch::Job::new().map_err(|_| Error::Before("temp_dir"))
}
fn output(dir: &Path, suffix: &str) -> Result<tempfile::NamedTempFile> {
    if suffix.len() > 16
        || !suffix.starts_with('.')
        || !suffix[1..].bytes().all(|b| b.is_ascii_alphanumeric())
    {
        return Err(Error::Before("invalid_output_suffix"));
    }
    fs::create_dir_all(dir).map_err(|_| Error::Before("temp_dir"))?;
    tempfile::Builder::new()
        .prefix("jarvis_")
        .suffix(suffix)
        .tempfile_in(dir)
        .map_err(|_| Error::Before("temp_file"))
}
fn number(cfg: &Value, key: &str, default: f64) -> Result<f64> {
    if cfg.get(key).is_none() || cfg[key].is_null() {
        return Ok(default);
    }
    cfg[key]
        .as_f64()
        .or_else(|| cfg[key].as_str()?.trim().parse().ok())
        .filter(|v| v.is_finite())
        .ok_or(Error::Before("invalid_number"))
}

// Never retry or switch providers after an audible process successfully spawned.
fn child(
    mut cmd: Command,
    input: Option<&[u8]>,
    timeout: Duration,
    audible: bool,
    guard: &Guard,
) -> Result<std::process::ExitStatus> {
    use std::os::fd::{AsRawFd, OwnedFd};
    use std::os::unix::net::UnixStream;
    let mut writer = None;
    let stdin = if input.is_some() {
        let (rx, tx) = UnixStream::pair().map_err(|_| Error::Before("stdin_failed"))?;
        tx.set_nonblocking(true)
            .map_err(|_| Error::Before("stdin_failed"))?;
        writer = Some(tx);
        Stdio::from(OwnedFd::from(rx))
    } else {
        Stdio::null()
    };
    guard()?;
    if !audible {
        // SAFETY: umask is async-signal-safe and runs only in the renderer child.
        unsafe {
            cmd.pre_exec(|| {
                libc::umask(0o077);
                Ok(())
            });
        }
    }
    let mut proc = cmd
        .process_group(0)
        .env_remove("JARVIS_LINE_INSTANCE")
        .stdin(stdin)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| Error::Before("spawn_failed"))?;
    let failure = |s| {
        if audible {
            Error::After(s)
        } else {
            Error::Before(s)
        }
    };
    let deadline = Instant::now() + timeout;
    let mut next_check = Instant::now() + Duration::from_millis(100);
    let mut remaining = input.unwrap_or(&[]);
    let interrupted = loop {
        if let Some(w) = writer.as_mut() {
            match w.write(remaining) {
                Ok(n) => remaining = &remaining[n..],
                Err(e) if matches!(e.kind(), ErrorKind::Interrupted | ErrorKind::WouldBlock) => {}
                // A device refusal can close stdin early. Its eventual exit status is authoritative.
                Err(_) => writer = None,
            }
            if remaining.is_empty() {
                writer = None;
            } // EOF is part of the helper protocol.
        }
        match proc.try_wait() {
            Ok(Some(status)) if status.success() && !remaining.is_empty() => {
                return Err(failure("incomplete_input"))
            }
            Ok(Some(status)) => return Ok(status),
            Ok(None) => {}
            Err(_) => break failure("wait_failed"),
        }
        if Instant::now() >= deadline {
            break failure("command_timeout");
        }
        if Instant::now() >= next_check {
            if let Err(e) = guard() {
                break e;
            }
            next_check = Instant::now() + Duration::from_millis(100);
        }
        if let Some(w) = writer.as_ref() {
            let mut fd = libc::pollfd {
                fd: w.as_raw_fd(),
                events: libc::POLLOUT,
                revents: 0,
            };
            // SAFETY: fd is the live socket; one pollfd is supplied.
            unsafe {
                libc::poll(&mut fd, 1, 10);
            }
        } else {
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    // SAFETY: the child leads this process group and has not been reaped.
    unsafe {
        libc::kill(-(proc.id() as i32), libc::SIGKILL);
    }
    let _ = proc.kill();
    let _ = proc.wait();
    Err(interrupted)
}

fn command(
    cmd: Command,
    input: Option<&str>,
    timeout: Duration,
    audible: bool,
    guard: &Guard,
) -> Result<()> {
    let status = child(cmd, input.map(str::as_bytes), timeout, audible, guard)?;
    if status.success() {
        Ok(())
    } else if audible {
        Err(Error::After("command_failed"))
    } else {
        Err(Error::Before("command_failed"))
    }
}

#[cfg(target_os = "linux")]
fn linux_player(stream: bool) -> Command {
    let pulse = Path::new("/usr/bin/paplay").is_file();
    let mut cmd = Command::new(if pulse {
        "/usr/bin/paplay"
    } else {
        "/usr/bin/aplay"
    });
    if stream {
        if pulse {
            cmd.arg("--file-format=wav");
        } else {
            cmd.args(["-q", "-t", "wav"]);
        }
    }
    cmd
}
fn stream_player(_bin: &Path) -> Command {
    #[cfg(target_os = "linux")]
    return linux_player(true);
    #[cfg(not(target_os = "linux"))]
    Command::new(_bin.join("jarvis-play"))
}

fn selected_output(cfg: &Value) -> Result<&str> {
    jarvis_line_native::audio_output::available(cfg).map_err(Error::Skip)
}

// A pinned route always uses the bundled helper. Neither afplay nor a custom
// external player can guarantee that the selected endpoint is used.
fn pinned_player(bin: &Path, device: &str) -> Command {
    let mut cmd = Command::new(bin.join("jarvis-play"));
    cmd.args(["--output-device", device]);
    cmd
}

// Neural voices and chimes have already had their volume applied to the PCM.
// Only the unscaled system-voice WAV needs a playback gain.
#[cfg(any(test, target_os = "macos"))]
fn mac_player(bin: &Path, device: &str, volume: f64, path: &Path) -> Command {
    if device.is_empty() {
        let mut cmd = Command::new("/usr/bin/afplay");
        cmd.arg("-v").arg(volume.to_string()).arg(path);
        cmd
    } else {
        let mut cmd = pinned_player(bin, device);
        cmd.arg("--volume").arg(volume.to_string());
        cmd
    }
}

const MAX_WAV_BYTES: usize = 16 * 1024 * 1024;

fn bounded_wav(bytes: &[u8]) -> bool {
    (44..=MAX_WAV_BYTES).contains(&bytes.len())
        && &bytes[..4] == b"RIFF"
        && &bytes[8..12] == b"WAVE"
}

fn pinned_output(cmd: Command, bytes: &[u8], guard: &Guard) -> Result<()> {
    if !bounded_wav(bytes) {
        return Err(Error::Skip("invalid_wav"));
    }
    match child(cmd, Some(bytes), Duration::from_secs(65), true, guard) {
        Ok(status) if status.success() => Ok(()),
        Ok(status) if status.code() == Some(2) => Err(Error::Skip("audio_device_unavailable")),
        Ok(_) => Err(Error::After("live_playback_failed")),
        Err(Error::Before(_)) => Err(Error::Skip("audio_device_unavailable")),
        Err(err) => Err(err),
    }
}

fn wav_output(
    player: Command,
    bytes: &[u8],
    live: bool,
    allow_file_fallback: bool,
    guard: &Guard,
    file: impl FnOnce(&[u8]) -> Result<()>,
) -> Result<()> {
    if !bounded_wav(bytes) {
        return Err(Error::Before("invalid_wav"));
    }
    guard()?;
    if live {
        match child(player, Some(bytes), Duration::from_secs(65), true, guard) {
            Ok(s) if s.success() => return Ok(()),
            Err(Error::Before("spawn_failed")) if allow_file_fallback => {}
            Err(e) => return Err(e),
            // Only the bundled macOS helper guarantees exit 2 happened before playback.
            #[cfg(target_os = "macos")]
            Ok(s) if s.code() == Some(2) && allow_file_fallback => {}
            #[cfg(target_os = "macos")]
            Ok(s) if s.code() == Some(2) => return Err(Error::Before("audio_device_unavailable")),
            _ => return Err(Error::After("live_playback_failed")),
        }
    }
    guard()?;
    file(bytes)
}

fn wav_file(bytes: &[u8], dir: &Path, keep: bool, guard: &Guard) -> Result<()> {
    if !bounded_wav(bytes) {
        return Err(Error::Skip("invalid_wav"));
    }
    let tmp = (!keep).then(private_job).transpose()?;
    let mut wav = output(tmp.as_ref().map_or(dir, |t| t.path()), ".wav")?;
    if let Some(job) = tmp.as_ref() {
        job.track(wav.as_file(), wav.path())
            .map_err(|_| Error::Before("temp_file"))?;
        wav.disable_cleanup(true);
    }
    wav.write_all(bytes)
        .map_err(|_| Error::Before("wav_write"))?;
    player(wav.path(), guard)?;
    if keep {
        wav.keep().map_err(|_| Error::After("retain_failed"))?;
    }
    Ok(())
}
fn player(path: &Path, guard: &Guard) -> Result<()> {
    #[cfg(target_os = "macos")]
    let mut cmd = Command::new("/usr/bin/afplay");
    #[cfg(target_os = "linux")]
    let mut cmd = linux_player(false);
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    let mut cmd = Command::new(if Path::new("/usr/bin/paplay").is_file() {
        "/usr/bin/paplay"
    } else {
        "/usr/bin/aplay"
    });
    cmd.arg(path);
    command(cmd, None, Duration::from_secs(65), true, guard)
}

pub(super) fn chime(bin: &Path, cfg: &Value, tone: &str, guard: &Guard) -> Result<()> {
    let volume = number(cfg, "final_chime_volume", 1.0)
        .unwrap_or(1.0)
        .clamp(0.0, 1.0);
    if volume == 0.0 {
        return Ok(());
    }
    let bytes = jarvis_line_native::chime::render(tone, volume);
    let device = selected_output(cfg)?;
    if !device.is_empty() {
        return pinned_output(pinned_player(bin, device), &bytes, guard);
    }
    wav_output(
        stream_player(bin),
        &bytes,
        !cfg!(target_os = "linux"),
        true,
        guard,
        |wav| wav_file(wav, &env::temp_dir(), false, guard),
    )
}

fn custom_args(value: &Value, text: &str, path: &Path) -> Result<Vec<OsString>> {
    let parts: Vec<String> = match value {
        Value::Array(parts) => parts
            .iter()
            .map(|p| {
                p.as_str()
                    .map(str::to_owned)
                    .ok_or(Error::Before("invalid_command"))
            })
            .collect::<Result<_>>()?,
        Value::String(s) => shlex::split(s).ok_or(Error::Before("invalid_command"))?,
        Value::Null => vec![],
        _ => return Err(Error::Before("invalid_command")),
    };
    let mut parts = parts.into_iter();
    let Some(program) = parts.next() else {
        return Ok(Vec::new());
    };
    if program.trim().is_empty()
        || ["{text}", "{text_json}", "{output}"]
            .iter()
            .any(|p| program.contains(p))
    {
        return Err(Error::Before("invalid_command_program"));
    }
    let json = serde_json::to_string(text).map_err(|_| Error::Before("invalid_text"))?;
    Ok(std::iter::once(OsString::from(program))
        .chain(parts.map(|p| {
            // Substitute only template bytes, never reinterpret placeholders inside spoken text.
            let mut out = OsString::new();
            let mut rest = p.as_str();
            while let Some(i) = rest.find('{') {
                out.push(&rest[..i]);
                rest = &rest[i..];
                if let Some(s) = rest.strip_prefix("{text_json}") {
                    out.push(&json);
                    rest = s
                } else if let Some(s) = rest.strip_prefix("{text}") {
                    out.push(text);
                    rest = s
                } else if let Some(s) = rest.strip_prefix("{output}") {
                    out.push(path);
                    rest = s
                } else {
                    out.push("{");
                    rest = &rest[1..];
                }
            }
            out.push(rest);
            out
        }))
        .collect())
}

fn file_mode(cfg: &Value) -> bool {
    field(cfg, "command_mode")
        .trim()
        .eq_ignore_ascii_case("file")
}

pub(crate) const PLAYER_REQUIRED: &str = "Command file mode requires a valid --player.";

pub(crate) fn validate_player(backend: &str, cfg: &Value) -> std::result::Result<(), &'static str> {
    if backend.trim().eq_ignore_ascii_case("command")
        && file_mode(cfg)
        && !custom_args(&cfg["player"], "", Path::new("")).is_ok_and(|args| !args.is_empty())
    {
        return Err(PLAYER_REQUIRED);
    }
    Ok(())
}

fn custom(cfg: &Value, text: &str, dir: &Path, guard: &Guard) -> Result<()> {
    let file_mode = file_mode(cfg);
    let timeout = number(cfg, "command_timeout_seconds", 60.0)?;
    if !(0.0..=3600.0).contains(&timeout) || timeout == 0.0 {
        return Err(Error::Before("invalid_timeout"));
    }
    let timeout = Duration::from_secs_f64(timeout);
    let retries = number(cfg, "command_retries", 0.0)?.clamp(0.0, 16.0) as usize;
    for attempt in 0..=retries {
        let tmp = (file_mode && cfg["delete_after_play"] != false)
            .then(private_job)
            .transpose()?;
        let dir = tmp.as_ref().map_or(dir, |t| t.path());
        let mut generated = if file_mode {
            Some(output(
                dir,
                cfg["command_output_suffix"].as_str().unwrap_or(".wav"),
            )?)
        } else {
            None
        };
        if let (Some(job), Some(file)) = (tmp.as_ref(), generated.as_mut()) {
            job.track(file.as_file(), file.path())
                .map_err(|_| Error::Before("temp_file"))?;
            file.disable_cleanup(true);
        }
        let path = generated
            .as_ref()
            .map(|o| o.path())
            .unwrap_or(Path::new(""));
        let run = |key: &str, audible: bool| -> Result<()> {
            let args = custom_args(&cfg[key], text, path)?;
            let exe = args.first().ok_or(Error::Before("missing_command"))?;
            let mut cmd = Command::new(exe);
            cmd.args(&args[1..]);
            if let Some(cwd) = cfg["command_cwd"].as_str().filter(|s| !s.is_empty()) {
                cmd.current_dir(cwd);
            }
            if let Some(vars) = cfg["command_env"].as_object() {
                for (k, v) in vars {
                    cmd.env(
                        k,
                        v.as_str()
                            .map(str::to_owned)
                            .unwrap_or_else(|| v.to_string()),
                    );
                }
            }
            command(cmd, None, timeout, audible, guard)
        };
        let result = run("command", !file_mode).and_then(|_| {
            if file_mode {
                // A successful renderer can leave the pre-created file empty.
                // Reject that result without retrying or switching voices.
                if !path
                    .symlink_metadata()
                    .is_ok_and(|m| m.is_file() && m.len() > 0 && m.nlink() == 1)
                {
                    return Err(Error::After("invalid_command_output"));
                }
                run("player", true)
            } else {
                Ok(())
            }
        });
        match result {
            Ok(()) => {
                if let Some(o) = generated.filter(|_| cfg["delete_after_play"] == false) {
                    o.keep().map_err(|_| Error::After("retain_failed"))?;
                }
                return Ok(());
            }
            Err(Error::Before(_)) if attempt < retries => {
                std::thread::sleep(Duration::from_millis(250));
                guard()?;
            }
            Err(e) => return Err(e),
        }
    }
    unreachable!()
}

fn live_mode(backend: &str, cfg: &Value) -> bool {
    let mode = field(cfg, "playback_mode").trim();
    if backend == "piper" {
        !mode.eq_ignore_ascii_case("tempfile")
    } else {
        mode.eq_ignore_ascii_case("stream")
    }
}

#[cfg(target_os = "macos")]
fn cold_output(lock: &File) -> bool {
    !lock.metadata().ok().is_some_and(|m| {
        m.len() == 1
            && m.modified()
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age < Duration::from_secs(4))
    })
}

pub(super) fn speak(
    bin: &Path,
    home: &Path,
    cfg: &Value,
    text: &str,
    guard: &Guard,
    _audio_lock: &File,
) -> Result<()> {
    if text.trim().is_empty() || text.len() > 16 * 1024 || text.contains('\0') {
        return Err(Error::Skip("invalid_text"));
    }
    let dir = cfg["temp_dir"]
        .as_str()
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            jarvis_line_native::paths::Layout::for_home(home)
                .data
                .join("Exports")
        });
    let backend = cfg["tts"]
        .as_str()
        .unwrap_or("kokoro")
        .trim()
        .to_ascii_lowercase();
    let device = selected_output(cfg)?;
    let run = |backend: &str| {
        guard()?;
        match backend {
            "command" if !device.is_empty() => {
                Err(Error::Skip("external_player_output_unsupported"))
            }
            "command" => custom(cfg, text, &dir, guard),
            "macos" | "system" => {
                #[cfg(target_os = "linux")]
                {
                    if backend != "system" {
                        return Err(Error::Before("unsupported_platform"));
                    }
                    let rate = if cfg["system_rate"].is_null() {
                        String::new()
                    } else {
                        (number(cfg, "system_rate", 0.)? as i32).to_string()
                    };
                    let cmd =
                        crate::system_speech::platform_command(field(cfg, "system_voice"), &rate)
                            .map_err(|_| Error::Before("system_speech_unavailable"))?;
                    command(cmd, Some(text), Duration::from_secs(60), true, guard)
                }
                #[cfg(target_os = "macos")]
                {
                    let voice = if backend == "macos" {
                        cfg["macos_voice"]
                            .as_str()
                            .filter(|v| !v.is_empty())
                            .unwrap_or("Daniel")
                    } else {
                        field(cfg, "system_voice")
                    };
                    let rate = if backend == "macos" {
                        number(cfg, "macos_rate", 185.0)?.to_string()
                    } else if cfg["system_rate"].is_null() {
                        String::new()
                    } else {
                        (number(cfg, "system_rate", 0.0)? as i32).to_string()
                    };
                    let volume = number(cfg, "volume", 0.7)?;
                    if !(0.0..=1.0).contains(&volume) || volume == 0.0 {
                        return Err(Error::Skip("volume"));
                    }
                    let level_speech = crate::speech_profiles::valid_boost(&cfg["voice_boost"]);
                    if !device.is_empty() || volume < 1.0 || level_speech {
                        // say has no per-playback gain. Keep its render private
                        // even with a shared TMPDIR and remove it on cancellation.
                        let dir = private_job()?;
                        let path = dir.path().join("speech.wav");
                        let mut cmd = Command::new("/usr/bin/say");
                        if !voice.is_empty() {
                            cmd.args(["-v", voice]);
                        }
                        if !rate.is_empty() {
                            cmd.args(["-r", &rate]);
                        }
                        cmd.arg("-o").arg(&path).arg("--data-format=LEI16@22050");
                        let result =
                            command(cmd, Some(text), Duration::from_secs(60), false, guard);
                        let tracked = File::open(&path).and_then(|file| dir.track(&file, &path));
                        result?;
                        tracked.map_err(|_| Error::Before("temp_file"))?;
                        if device.is_empty() && !level_speech {
                            let player = mac_player(bin, device, volume, &path);
                            return command(player, None, Duration::from_secs(65), true, guard);
                        }
                        let mut wav = Vec::new();
                        File::open(&path)
                            .and_then(|file| {
                                file.take(MAX_WAV_BYTES as u64 + 1).read_to_end(&mut wav)
                            })
                            .map_err(|_| Error::Before("synthesis_failed"))?;
                        drop(dir);
                        let player = if level_speech {
                            wav = jarvis_line_native::voices::system_wav(
                                &wav,
                                &cfg["voice_boost"],
                                volume as f32,
                            )
                            .map_err(|_| Error::Before("synthesis_failed"))?;
                            if device.is_empty() {
                                stream_player(bin)
                            } else {
                                pinned_player(bin, device)
                            }
                        } else {
                            mac_player(bin, device, volume, &path)
                        };
                        return pinned_output(player, &wav, guard);
                    }
                    let mut cmd = Command::new(bin.join("jarvis-line"));
                    cmd.args(["native-speech-test", "--stdin", voice, &rate]);
                    command(cmd, Some(text), Duration::from_secs(65), true, guard)
                }
                #[cfg(not(any(target_os = "macos", target_os = "linux")))]
                {
                    let _ = bin;
                    Err(Error::Before("unsupported_platform"))
                }
            }
            "piper" | "kokoro" => {
                let volume = number(cfg, "volume", 0.7)?;
                if !(0.0..=1.0).contains(&volume) || volume == 0.0 {
                    return Err(Error::Skip("volume"));
                }
                let mut selected = cfg.clone();
                selected["tts"] = backend.into();
                #[cfg(target_os = "macos")]
                let cold = backend == "piper" && cold_output(_audio_lock);
                #[cfg(not(target_os = "macos"))]
                let cold = false;
                let strict = crate::library::playback_check(cfg, backend)
                    .map_err(|_| Error::Skip("model_unavailable"))?;
                let bytes = jarvis_line_native::voices::playback_wav(&selected, text, cold)
                    .map_err(|_| {
                        if strict {
                            Error::Skip("model_unavailable")
                        } else {
                            Error::Before("synthesis_failed")
                        }
                    })?;
                if strict {
                    crate::library::playback_check(cfg, backend)
                        .map_err(|_| Error::Skip("model_unavailable"))?;
                }
                let result = if !device.is_empty() {
                    pinned_output(pinned_player(bin, device), &bytes, guard)?;
                    if !live_mode(backend, cfg) && cfg["delete_after_play"] == false {
                        let mut saved =
                            output(&dir, ".wav").map_err(|_| Error::After("retain_failed"))?;
                        saved
                            .write_all(&bytes)
                            .map_err(|_| Error::After("retain_failed"))?;
                        saved.keep().map_err(|_| Error::After("retain_failed"))?;
                    }
                    Ok(())
                } else if live_mode(backend, cfg) {
                    let fallback = cfg["fallback_playback_mode"]
                        .as_str()
                        .unwrap_or(if cfg!(target_os = "linux") {
                            ""
                        } else {
                            "tempfile"
                        })
                        .trim()
                        .eq_ignore_ascii_case("tempfile");
                    wav_output(stream_player(bin), &bytes, true, fallback, guard, |wav| {
                        wav_file(wav, &dir, cfg["delete_after_play"] == false, guard)
                    })
                } else {
                    guard()?;
                    wav_file(&bytes, &dir, cfg["delete_after_play"] == false, guard)
                };
                #[cfg(target_os = "macos")]
                if backend == "piper" && result.is_ok() {
                    // A newly created lock is empty; its creation time is not evidence of playback.
                    let _ = _audio_lock
                        .set_len(1)
                        .and_then(|_| _audio_lock.set_modified(SystemTime::now()));
                }
                result
            }
            _ => Err(Error::Before("unknown_provider")),
        }
    };
    let result = run(&backend);
    let fallback = field(cfg, "fallback_tts").trim().to_ascii_lowercase();
    if matches!(result, Err(Error::Before(_))) && !fallback.is_empty() && fallback != backend {
        validate_player(&fallback, cfg).map_err(|_| Error::Before("missing_player"))?;
        run(&fallback)
    } else {
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn only_recent_completed_playback_is_warm_across_process_handles() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let other = file.reopen().unwrap();
        assert!(cold_output(&other));
        file.as_file().set_len(1).unwrap();
        file.as_file().set_modified(SystemTime::now()).unwrap();
        assert!(!cold_output(&other));
        file.as_file()
            .set_modified(SystemTime::now() - Duration::from_secs(6))
            .unwrap();
        assert!(cold_output(&other));
    }
    use std::cell::Cell;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn render_child_creates_owner_only_output() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("speech.wav");
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", r#"printf test > "$1""#, "render"])
            .arg(&path);
        assert!(command(cmd, None, Duration::from_secs(5), false, &|| Ok(())).is_ok());
        assert_eq!(
            fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn speech_templates_require_a_literal_program() {
        use serde_json::json;
        let path = Path::new("demo.wav");
        for variable in ["{text}", "{text_json}", "{output}"] {
            for template in [
                json!([format!("voice-{variable}")]),
                json!(format!("voice-{variable} extra")),
            ] {
                assert!(custom_args(&template, "sample", path).is_err());
            }
        }
        assert!(custom_args(&Value::Null, "sample", path).is_ok_and(|args| args.is_empty()));
        let args = custom_args(&json!(["speaker", "{text}", "{output}"]), "two words", path)
            .map_err(|e| e.reason())
            .unwrap();
        assert_eq!(
            args,
            ["speaker", "two words", "demo.wav"].map(OsString::from)
        );
    }

    fn wave() -> Vec<u8> {
        let mut bytes = Vec::new();
        let format = hound::WavSpec {
            channels: 1,
            sample_rate: 24000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w = hound::WavWriter::new(io::Cursor::new(&mut bytes), format).unwrap();
        for _ in 0..128_000 {
            w.write_sample(0i16).unwrap();
        }
        w.finalize().unwrap();
        bytes
    }
    fn helper(bin: &Path, body: &str) {
        let exe = bin.join("jarvis-play");
        fs::write(
            &exe,
            format!("#!/bin/sh\n[ \"$#\" = 0 ] || exit 9\n{body}\n"),
        )
        .unwrap();
        fs::set_permissions(exe, fs::Permissions::from_mode(0o700)).unwrap();
    }
    #[test]
    fn mac_system_volume_is_limited_to_the_selected_player() {
        let bin = Path::new("/runtime/bin");
        let device = "USB headphones";
        let path = Path::new("/tmp/voice.wav");
        let default = mac_player(bin, "", 0.25, path);
        assert_eq!(default.get_program(), "/usr/bin/afplay");
        assert_eq!(
            default.get_args().collect::<Vec<_>>(),
            ["-v", "0.25", "/tmp/voice.wav"]
        );
        let selected = mac_player(bin, device, 0.25, path);
        assert_eq!(selected.get_program(), bin.join("jarvis-play"));
        assert_eq!(
            selected.get_args().collect::<Vec<_>>(),
            ["--output-device", device, "--volume", "0.25"]
        );
    }
    #[test]
    fn oversized_wav_cannot_reach_pinned_or_file_output() {
        let mut wav = wave();
        wav.resize(16 * 1024 * 1024 + 1, 0);
        let guard = || Err(Error::Skip("unexpected_player"));
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("exports");
        let pinned = pinned_output(pinned_player(dir.path(), "test"), &wav, &guard);
        let file = wav_file(&wav, &target, true, &guard);
        assert_eq!(
            [pinned, file].map(|result| match result {
                Err(Error::Skip(reason)) => reason,
                _ => "unexpected_output",
            }),
            ["invalid_wav"; 2]
        );
        assert!(!target.exists());
    }

    #[test]
    fn padded_and_streaming_wav_headers_still_reach_the_output_guard() {
        let mut wav = wave();
        wav.extend_from_slice(b"JUNK\x01\x00\x00\x00X\0");
        let dir = tempfile::tempdir().unwrap();
        for size in [(wav.len() - 8) as u32, u32::MAX, 0] {
            wav[4..8].copy_from_slice(&size.to_le_bytes());
            let result = pinned_output(pinned_player(dir.path(), "test"), &wav, &|| {
                Err(Error::Skip("cancelled"))
            });
            assert!(matches!(result, Err(Error::Skip("cancelled"))));
        }
    }

    #[test]
    fn pinned_player_passes_only_uid_and_never_uses_a_default_player() {
        let bin = tempfile::tempdir().unwrap();
        let exe = bin.path().join("jarvis-play");
        let uid = "USB output 2";
        let wav = wave();
        for status in [0, 2, 3] {
            let script = format!(
                r#"#!/bin/sh
[ "$#" = 2 ] && [ "$1" = --output-device ] && [ "$2" = "USB output 2" ] || exit 9
/bin/cat > "$0.received"
exit {status}
"#
            );
            fs::write(&exe, script).unwrap();
            fs::set_permissions(&exe, fs::Permissions::from_mode(0o700)).unwrap();
            let result = pinned_output(pinned_player(bin.path(), uid), &wav, &|| Ok(()));
            assert_eq!(result.is_ok(), status == 0);
            assert_eq!(
                fs::read(bin.path().join("jarvis-play.received")).unwrap(),
                wav
            );
        }
    }
    #[test]
    fn live_helper_only_replays_cached_wav_after_explicit_preplay_refusal() {
        let bin = tempfile::tempdir().unwrap();
        let wav = wave();
        for (status, allowed, success, file_expected) in [
            (0, true, true, false),
            (
                2,
                true,
                cfg!(target_os = "macos"),
                cfg!(target_os = "macos"),
            ),
            (2, false, false, false),
            (3, true, false, false),
            (7, true, false, false),
            (127, true, false, false),
        ] {
            helper(
                bin.path(),
                &format!("/bin/cat > \"$0.received\"; exit {status}"),
            );
            let file = bin.path().join("fallback.wav");
            let result = wav_output(
                Command::new(bin.path().join("jarvis-play")),
                &wav,
                true,
                allowed,
                &|| Ok(()),
                |same| {
                    fs::write(&file, same).unwrap();
                    Ok(())
                },
            );
            assert_eq!(result.is_ok(), success);
            assert_eq!(
                fs::read(bin.path().join("jarvis-play.received")).unwrap(),
                wav
            );
            assert_eq!(file.exists(), file_expected);
            if file_expected {
                assert_eq!(fs::read(&file).unwrap(), wav);
                fs::remove_file(file).unwrap();
            }
            if matches!(status, 3 | 127) {
                assert!(matches!(result, Err(Error::After(_))));
            }
        }
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn linux_stream_accepts_the_wave_on_stdin_and_never_retries_a_started_player() {
        let bin = tempfile::tempdir().unwrap();
        let wav = wave();
        let player = stream_player(bin.path());
        if player.get_program() == "/usr/bin/paplay" {
            assert_eq!(player.get_args().collect::<Vec<_>>(), ["--file-format=wav"]);
        } else {
            assert_eq!(player.get_program(), "/usr/bin/aplay");
            assert_eq!(player.get_args().collect::<Vec<_>>(), ["-q", "-t", "wav"]);
        }
        let missing = bin.path().join("missing");
        // An emulator can start a process that exits 127 even for a missing binary.
        let refused = match Command::new(&missing).output() {
            Err(e) if e.kind() == ErrorKind::NotFound => true,
            Ok(o) if o.status.code() == Some(127) => false,
            other => panic!("unexpected missing-player behavior: {other:?}"),
        };
        for force_rejection in [false, true] {
            for fallback in [false, true] {
                let mut cmd = Command::new(&missing);
                if force_rejection {
                    // A NUL argument forces rejection before the emulator can start.
                    cmd.arg("\0");
                }
                let spawn_failed = force_rejection || refused;
                let used = Cell::new(false);
                let result = wav_output(cmd, &wav, true, fallback, &|| Ok(()), |_| {
                    used.set(true);
                    Ok(())
                });
                assert_eq!(result.is_ok(), fallback && spawn_failed);
                assert_eq!(used.get(), fallback && spawn_failed);
                if !spawn_failed {
                    assert!(matches!(result, Err(Error::After("live_playback_failed"))));
                } else if !fallback {
                    assert!(matches!(result, Err(Error::Before("spawn_failed"))));
                }
            }
        }
    }
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "requires a configured headless playback sink"]
    fn installed_linux_player_streams_the_wave_from_stdin() {
        assert!(wav_output(
            stream_player(Path::new("/no-bundle-helper")),
            &wave(),
            true,
            false,
            &|| Ok(()),
            |_| panic!("unexpected tempfile")
        )
        .is_ok());
    }
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "requires alsa-utils and ALSA null/file plugins"]
    fn real_aplay_accepts_memory_wave_without_a_temp_wav() {
        let home = tempfile::tempdir().unwrap();
        let raw = home.path().join("capture.raw");
        fs::write(home.path().join(".asoundrc"),format!("pcm.!default {{ type file slave.pcm \"null\" file \"{}\" format \"raw\" truncate false }}",raw.display())).unwrap();
        let mut wav = wave();
        for sample in wav[44..].as_chunks_mut::<2>().0 {
            sample.copy_from_slice(&4321i16.to_le_bytes());
        }
        let mut player = Command::new("/usr/bin/aplay");
        player.args(["-q", "-t", "wav"]).env("HOME", home.path());
        assert!(
            wav_output(player, &wav, true, false, &|| Ok(()), |_| panic!(
                "unexpected tempfile"
            ))
            .is_ok()
        );
        assert!(fs::read(raw).unwrap().starts_with(&wav[44..]));
    }
    #[test]
    fn stalled_and_cancelled_helpers_do_not_replay_or_hang() {
        let bin = tempfile::tempdir().unwrap();
        helper(bin.path(), "exec /bin/sleep 10");
        let wav = wave();
        let timeout = child(
            Command::new(bin.path().join("jarvis-play")),
            Some(&wav),
            Duration::from_millis(80),
            true,
            &|| Ok(()),
        );
        assert!(matches!(timeout, Err(Error::After("command_timeout"))));
        let started = Instant::now();
        let file = Cell::new(false);
        let cancel = || {
            if started.elapsed() > Duration::from_millis(50) {
                Err(Error::Skip("cancelled"))
            } else {
                Ok(())
            }
        };
        assert!(matches!(
            wav_output(
                Command::new(bin.path().join("jarvis-play")),
                &wav,
                true,
                true,
                &cancel,
                |_| {
                    file.set(true);
                    Ok(())
                }
            ),
            Err(Error::Skip("cancelled"))
        ));
        assert!(!file.get() && started.elapsed() < Duration::from_secs(2));
    }
    #[test]
    fn explicit_tempfile_and_kokoro_default_do_not_start_live_helper() {
        let cfg = serde_json::json!({});
        assert!(live_mode("piper", &cfg));
        assert!(!live_mode("kokoro", &cfg));
        assert!(!live_mode(
            "piper",
            &serde_json::json!({"playback_mode":"tempfile"})
        ));
        assert!(live_mode(
            "kokoro",
            &serde_json::json!({"playback_mode":"stream"})
        ));
        let bin = tempfile::tempdir().unwrap();
        let bytes = wave();
        assert!(wav_output(
            stream_player(bin.path()),
            &bytes,
            false,
            false,
            &|| Ok(()),
            |same| {
                assert_eq!(same, bytes);
                Ok(())
            }
        )
        .is_ok());
    }
}
