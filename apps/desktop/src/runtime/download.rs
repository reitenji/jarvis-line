use super::*;
use std::{
    io::{BufRead, BufReader},
    process::ChildStdin,
    sync::{Arc, Mutex},
};

#[derive(Clone)]
pub(crate) struct Transfer {
    progress: async_channel::Sender<u8>,
    // The runtime treats EOF as cancellation, including when the desktop exits.
    input: Arc<Mutex<Option<ChildStdin>>>,
    engine: String,
}

impl Transfer {
    pub fn new(engine: &str, progress: async_channel::Sender<u8>) -> Self {
        Self {
            progress,
            input: Default::default(),
            engine: engine.to_owned(),
        }
    }
    pub fn cancel(&self) {
        self.progress.close();
        self.input.lock().unwrap().take();
    }
    pub fn run(self) -> Result<Value> {
        let result = self.download();
        self.cancel();
        result
    }
    fn download(&self) -> Result<Value> {
        if !matches!(self.engine.as_str(), "piper" | "kokoro") {
            return Err("Unsupported download.".into());
        }
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let path = resolve(&exe, std::env::args_os().skip(1))?;
        if cfg!(target_os = "macos") && mac::needs_move(&path) {
            return Err("Move the app to Applications before downloading.".into());
        }
        let mut cmd = Command::new(path);
        #[cfg(windows)]
        cmd.creation_flags(0x08000000);
        let mut child = cmd
            .args(["voice", "download", &self.engine, "--accept-license"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        {
            let mut input = self.input.lock().unwrap();
            *input = child.stdin.take();
            if self.progress.is_closed() {
                input.take();
            }
        }
        for line in BufReader::new(child.stdout.take().unwrap())
            .lines()
            .map_while(std::result::Result::ok)
        {
            if let Ok(percent) = line.trim().parse::<u8>() {
                let _ = self.progress.try_send(percent.min(100));
            }
        }
        let output = child.wait_with_output().map_err(|e| e.to_string())?;
        if output.status.success() {
            Ok(json!({"message":"Download verified. Select Manage to use this model."}))
        } else if self.progress.is_closed() {
            Err("Download cancelled.".into())
        } else {
            Err(String::from_utf8_lossy(&output.stderr)
                .lines()
                .next()
                .unwrap_or("Download failed.")
                .to_owned())
        }
    }
}
