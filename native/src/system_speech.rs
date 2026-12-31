//! Foreground speech only. No configured providers, retries, or Python dispatch.
use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::process::{Command, ExitCode, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

// A queued line can contain 4096 four-byte UTF-8 characters.
const MAX_BYTES: usize = 16 * 1024;
const TIMEOUT: Duration = Duration::from_secs(60);
const USAGE: &str = "usage: jarvis-line native-speech-test --text TEXT";

fn request(
    args: &[OsString],
    input: impl Read + Send + 'static,
    deadline: Instant,
) -> Result<(String, &str, &str), &'static str> {
    let (text, voice, rate) = match args {
        [flag, text] if flag == "--text" => (
            text.to_str().ok_or("text must be UTF-8")?.to_owned(),
            "",
            "",
        ),
        // Private bundled macOS worker protocol. Empty options mean the OS defaults.
        [flag, voice, rate] if cfg!(target_os = "macos") && flag == "--stdin" => {
            let voice = voice.to_str().ok_or("invalid voice")?;
            let rate = rate.to_str().ok_or("invalid rate")?;
            if !rate.is_empty() && rate.parse::<i32>().is_err() {
                return Err("invalid rate");
            }
            let (send, recv) = mpsc::channel();
            thread::spawn(move || {
                let mut text = String::new();
                let result = input.take(MAX_BYTES as u64 + 1).read_to_string(&mut text);
                let _ = send.send(result.map(|_| text));
            });
            let text = recv
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .map_err(|_| "timed out reading text")?
                .map_err(|_| "cannot read UTF-8 text")?;
            (text, voice, rate)
        }
        _ => return Err(USAGE),
    };
    if text.len() > MAX_BYTES || text.trim().is_empty() || text.contains('\0') {
        return Err("expected nonblank text without NUL, at most 16384 UTF-8 bytes");
    }
    Ok((text, voice, rate))
}

#[cfg(target_os = "macos")]
fn platform_command(voice: &str, rate: &str) -> Result<Command, &'static str> {
    let mut cmd = Command::new("/usr/bin/say");
    if !voice.is_empty() {
        cmd.args(["-v", voice]);
    }
    if !rate.is_empty() {
        cmd.args(["-r", rate]);
    }
    Ok(cmd)
}

#[cfg(target_os = "linux")]
pub(crate) fn linux_engine() -> Result<&'static str, &'static str> {
    use std::os::unix::fs::PermissionsExt;
    ["/usr/bin/espeak-ng", "/usr/bin/espeak"]
        .into_iter()
        .find(|p| {
            std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
        .ok_or("native speech requires /usr/bin/espeak-ng or /usr/bin/espeak")
}

#[cfg(target_os = "linux")]
pub(crate) fn platform_command(voice: &str, rate: &str) -> Result<Command, &'static str> {
    let mut cmd = Command::new(linux_engine()?);
    if !voice.is_empty() {
        cmd.args(["-v", voice]);
    }
    if !rate.is_empty() {
        let _: u32 = rate.parse().map_err(|_| "invalid speech rate")?;
        cmd.args(["-s", rate]);
    }
    cmd.arg("--stdin");
    Ok(cmd)
}

#[cfg(windows)]
fn platform_command(_: &str, _: &str) -> Result<Command, &'static str> {
    use std::os::windows::ffi::OsStringExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetSystemDirectoryW(buffer: *mut u16, size: u32) -> u32;
    }
    let mut dir = [0; 32768];
    // SAFETY: the size is in UTF-16 code units and the buffer lives through the call.
    let len = unsafe { GetSystemDirectoryW(dir.as_mut_ptr(), dir.len() as u32) } as usize;
    if len == 0 || len >= dir.len() {
        return Err("cannot locate Windows system directory");
    }
    let path = std::path::PathBuf::from(OsString::from_wide(&dir[..len]))
        .join(r"WindowsPowerShell\v1.0\powershell.exe");
    let mut cmd = Command::new(path);
    cmd.args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", concat!(
        "$ErrorActionPreference='Stop'; [Console]::InputEncoding=[Text.UTF8Encoding]::new($false); ",
        "Add-Type -AssemblyName System.Speech; $s=New-Object System.Speech.Synthesis.SpeechSynthesizer; ",
        "try { $s.Speak([Console]::In.ReadToEnd()) } finally { $s.Dispose() }"
    )]);
    Ok(cmd)
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
fn platform_command(_: &str, _: &str) -> Result<Command, &'static str> {
    Err("unsupported system speech platform")
}

fn speak(mut cmd: Command, text: String, deadline: Instant) -> Result<(), &'static str> {
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "cannot start system speech")?;
    let mut input = child.stdin.take().expect("piped stdin");
    // A stalled engine can fill the input pipe before reaching wait().
    let (send, recv) = mpsc::channel();
    thread::spawn(move || {
        let _ = send.send(input.write_all(text.as_bytes()));
    });
    let result = (|| {
        recv.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .map_err(|_| "system speech timed out")?
            .map_err(|_| "system speech input failed")?;
        loop {
            if let Some(status) = child
                .try_wait()
                .map_err(|_| "cannot wait for system speech")?
            {
                return if status.success() {
                    Ok(())
                } else {
                    Err("system speech failed")
                };
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err("system speech timed out");
            }
            thread::sleep(left.min(Duration::from_millis(10)));
        }
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

pub fn test(args: &[OsString]) -> ExitCode {
    let deadline = Instant::now() + TIMEOUT;
    let (text, voice, rate) = match request(args, io::stdin(), deadline) {
        Ok(request) => request,
        Err(reason) => {
            eprintln!("{reason}");
            return ExitCode::from(2);
        }
    };
    match platform_command(voice, rate).and_then(|cmd| speak(cmd, text, deadline)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(reason) => {
            eprintln!("native speech: {reason}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_input_without_starting_an_engine() {
        let deadline = Instant::now() + TIMEOUT;
        for text in [
            "".to_owned(),
            "\n  ".into(),
            "a\0b".into(),
            "a".repeat(MAX_BYTES + 1),
        ] {
            assert!(request(&["--text".into(), text.into()], io::empty(), deadline).is_err());
        }
        assert!(request(&[], io::empty(), deadline).is_err());
        assert!(request(
            &["--text".into(), "a".into(), "b".into()],
            io::empty(),
            deadline
        )
        .is_err());
        let text = format!("-'\n{}", "a".repeat(MAX_BYTES - 3));
        assert_eq!(
            request(
                &["--text".into(), text.clone().into()],
                io::empty(),
                deadline
            ),
            Ok((text, "", ""))
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn bounded_worker_input_rejects_invalid_bytes_and_open_pipes() {
        use std::os::unix::net::UnixStream;
        let args = ["--stdin".into(), "".into(), "".into()];
        let deadline = Instant::now() + TIMEOUT;
        assert!(request(&args, &b"\xff"[..], deadline).is_err());
        assert!(request(&args, io::repeat(b'x'), deadline).is_err());
        let (open, reader) = UnixStream::pair().unwrap();
        assert_eq!(
            request(&args, reader, Instant::now() + Duration::from_millis(100)),
            Err("timed out reading text")
        );
        drop(open);
    }

    #[cfg(unix)]
    #[test]
    fn waits_for_exit_and_does_not_retry_after_errors() {
        let deadline = Instant::now() + Duration::from_secs(3);
        assert!(speak(Command::new("/usr/bin/false"), "sample".into(), deadline).is_err());
        let mut sleep = Command::new("/bin/sleep");
        sleep.arg("10");
        let started = Instant::now();
        assert_eq!(
            speak(sleep, "sample".into(), started + Duration::from_millis(100)),
            Err("system speech timed out")
        );
        assert!(started.elapsed() < Duration::from_secs(3));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn say_options_match_the_existing_provider_and_render_only_to_file() {
        use std::fs;
        let dir = std::env::temp_dir().join(format!("jarvis-speech-test-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let default = platform_command("", "").unwrap();
        assert_eq!(default.get_program(), "/usr/bin/say");
        assert_eq!(default.get_args().count(), 0);
        let sample = "-- a quoted 'sample'\nsecond line";
        let args = ["--stdin".into(), "Daniel".into(), "191".into()];
        let (text, voice, rate) =
            request(&args, sample.as_bytes(), Instant::now() + TIMEOUT).unwrap();
        let mut cmd = platform_command(voice, rate).unwrap();
        assert_eq!(
            cmd.get_args().collect::<Vec<_>>(),
            ["-v", "Daniel", "-r", "191"]
        );
        // Check the actual bytes sent through the worker pipe independently of TTS.
        let input = dir.join("input");
        let mut tee = Command::new("/usr/bin/tee");
        tee.arg(&input);
        speak(tee, text.clone(), Instant::now() + TIMEOUT).unwrap();
        assert_eq!(fs::read(input).unwrap(), sample.as_bytes());
        let path = dir.join("sample.wav");
        cmd.arg("-o").arg(&path).arg("--data-format=LEI16@22050");
        let result = speak(cmd, text, Instant::now() + TIMEOUT);
        let wave = fs::read(&path);
        // Reference the old worker's argv/UTF-8 stdin, with the same file-only sink.
        let reference = dir.join("legacy.wav");
        let mut legacy = Command::new("/usr/bin/say")
            .args(["-v", "Daniel", "-r", "191", "-o"])
            .arg(&reference)
            .arg("--data-format=LEI16@22050")
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        legacy
            .stdin
            .take()
            .unwrap()
            .write_all(sample.as_bytes())
            .unwrap();
        assert!(legacy.wait().unwrap().success());
        let expected = fs::read(reference).unwrap();
        fs::remove_dir_all(dir).unwrap();
        result.unwrap();
        let wave = wave.unwrap();
        assert!(wave.starts_with(b"RIFF") && &wave[8..12] == b"WAVE" && wave.len() > 44);
        // Independent system renders can vary at sample level. Check the PCM
        // format and duration against the legacy invocation, not exact samples.
        let pcm = |bytes: &[u8]| {
            let fmt = bytes.windows(4).position(|w| w == b"fmt ").unwrap();
            let data = bytes.windows(4).position(|w| w == b"data").unwrap();
            let len = u32::from_le_bytes(bytes[data + 4..data + 8].try_into().unwrap()) as usize;
            assert!(bytes[data + 8..data + 8 + len].iter().any(|&b| b != 0));
            (bytes[fmt + 8..fmt + 24].to_vec(), len)
        };
        let (format, len) = pcm(&wave);
        let (legacy_format, legacy_len) = pcm(&expected);
        assert_eq!(format, legacy_format);
        assert!(
            len.abs_diff(legacy_len) <= legacy_len / 20,
            "{len} vs {legacy_len}"
        );
    }
}
