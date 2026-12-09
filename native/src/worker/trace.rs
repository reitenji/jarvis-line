use super::*;
use std::io::{Seek, SeekFrom};

pub(crate) fn event(hooks: &Path, name: &str, job: Option<&Value>, mut meta: Value) {
    let mut write = || -> io::Result<()> {
        let _lock = lock_file(
            &hooks.join(".jarvis_line_trace.lock"),
            true,
            Duration::from_millis(250),
        )?;
        let path = hooks.join("jarvis_line_trace.jsonl");
        let open = || {
            OpenOptions::new()
                .read(true)
                .append(true)
                .create(true)
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(&path)
        };
        let mut file = open()?;
        let st = file.metadata()?;
        if !st.is_file() || st.nlink() != 1 || st.uid() != unsafe { libc::geteuid() } {
            return Err(invalid("invalid trace file"));
        }
        if st.len() >= 256 * 1024 {
            file.seek(SeekFrom::End(-131072))?;
            let mut tail = Vec::new();
            file.take(131072).read_to_end(&mut tail)?;
            let start = tail
                .iter()
                .position(|b| *b == b'\n')
                .map_or(tail.len(), |i| i + 1);
            let tmp = hooks.join(format!(".jarvis_trace_{}.tmp", std::process::id()));
            let mut new = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&tmp)?;
            if let Err(e) = new
                .write_all(&tail[start..])
                .and_then(|()| fs::rename(&tmp, &path))
            {
                let _ = fs::remove_file(tmp);
                return Err(e);
            }
            file = open()?;
        }
        meta["ts_ms"] = now_ms().into();
        meta["event"] = name.into();
        if let Some(j) = job {
            for k in ["message_id", "phase", "attention_type"] {
                if let Some(s) = j[k].as_str() {
                    meta[k] = s.chars().take(256).collect::<String>().into();
                }
            }
            if let Some(s) = j["session_key"].as_str().filter(|s| !s.is_empty()) {
                meta["session_id"] = crate::watch::digest(&[s], 12).into();
            }
        }
        let mut data = serde_json::to_vec(&meta)?;
        data.push(b'\n');
        file.write_all(&data)
    };
    let _ = write();
}
