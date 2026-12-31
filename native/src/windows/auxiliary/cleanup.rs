use super::*;
use std::{
    fs::OpenOptions,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    time::Duration,
};
use windows_sys::Win32::Storage::FileSystem::{
    FileDispositionInfo, SetFileInformationByHandle, DELETE, FILE_DISPOSITION_INFO,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
};

// Rotated logs are fixed names. Temporary writes have a separate narrow allowlist.
const ROTATED: [&str; 2] = [
    "jarvis_line_watcher.log.1",
    "jarvis_line_audio_worker.log.1",
];
fn expired(path: &Path, delete: bool, age: u64) -> Result<Option<u64>> {
    let f = match OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES | if delete { DELETE } else { 0 })
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
    {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        r => r?,
    };
    managed::regular(&f).map_err(io::Error::other)?;
    let m = f.metadata()?;
    if m.modified()?.elapsed().unwrap_or_default() <= Duration::from_secs(age) {
        return Ok(None);
    }
    if delete {
        // Delete the inspected, single-link file by handle, not by a second path lookup.
        let info = FILE_DISPOSITION_INFO { DeleteFile: 1 };
        if unsafe {
            SetFileInformationByHandle(
                f.as_raw_handle(),
                FileDispositionInfo,
                (&raw const info).cast(),
                size_of_val(&info) as u32,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(Some(m.len()))
}
pub(super) fn sweep(dir: &Path, logs: &Path, delete: bool) -> Result<Value> {
    let mut counts = json!({"eligible_files":0,"eligible_bytes":0,"removed_files":0,"removed_bytes":0,"skipped_files":0,"error_count":0});
    let mut categories =
        json!({"generated_audio":counts,"runtime_temp":counts,"stale_locks":counts});
    let mut errors = vec![];
    let mut ts = None;
    let mut busy = false;
    let mut audio = (0, 0);
    let mut writes = (0u64, 0u64);
    if let Some(_guard) = managed::guard(dir, false).map_err(io::Error::other)? {
        let _lock = if delete {
            Some(managed::lock(&dir.join(".jarvis_line_cleanup.lock")).map_err(io::Error::other)?)
        } else {
            None
        };
        busy = delete
            && managed::guard(&dir.join(".jarvis_line_cleanup.lock.d"), false)
                .map_err(io::Error::other)?
                .is_some();
        let state = dir.join(".jarvis_line_cleanup_state.json");
        let old = managed::read(&state).map_err(io::Error::other)?;
        let prev: Value = old
            .as_deref()
            .map(serde_json::from_slice)
            .transpose()?
            .unwrap_or_default();
        ts = prev["last_success_ts"].as_u64().filter(|t| *t > 0);
        if !busy {
            let mut n = 0u64;
            let mut bytes = 0u64;
            let _logs = managed::guard(logs, false).map_err(io::Error::other)?;
            for name in ROTATED {
                if _logs.is_none() {
                    break;
                }
                match expired(&logs.join(name), delete, 7 * 86400) {
                    Ok(Some(size)) => {
                        n += 1;
                        bytes = bytes.saturating_add(size);
                    }
                    Ok(None) => (),
                    Err(_) => errors.push(json!({"category":"rotated_logs","name":name})),
                }
            }
            for folder in
                std::iter::once(dir).chain((logs != dir && _logs.is_some()).then_some(logs))
            {
                for entry in std::fs::read_dir(folder)? {
                    let entry = entry?;
                    if !entry
                        .file_name()
                        .to_str()
                        .is_some_and(jarvis_line_native::paths::runtime_write)
                    {
                        continue;
                    }
                    match expired(&entry.path(), delete, 3600) {
                        Ok(Some(bytes)) => {
                            writes.0 += 1;
                            writes.1 = writes.1.saturating_add(bytes)
                        }
                        Ok(None) => (),
                        Err(_) => {
                            errors.push(json!({"category":"runtime_temp","name":"private write"}))
                        }
                    }
                }
            }
            audio = crate::location::scratch::sweep(dir, delete).map_err(io::Error::other)?;
            counts["eligible_files"] = n.into();
            counts["eligible_bytes"] = bytes.into();
            counts["error_count"] = errors.len().into();
            if delete {
                counts["removed_files"] = n.into();
                counts["removed_bytes"] = bytes.into();
                if errors.is_empty() {
                    let now = (files::now_ms() / 1000) as u64;
                    let value = json!({"last_attempt_ts":prev["last_attempt_ts"].as_u64().unwrap_or(0),"last_success_ts":now});
                    managed::publish(&state, old.as_deref(), &managed::bytes(&value))
                        .map_err(io::Error::other)?;
                    ts = Some(now);
                }
            }
        }
    }
    categories["rotated_logs"] = counts.clone();
    let mut out = counts;
    for (kind, (n, bytes)) in [("generated_audio", audio), ("runtime_temp", writes)] {
        for (k, count) in [
            ("eligible_files", n),
            ("eligible_bytes", bytes),
            ("removed_files", if delete { n } else { 0 }),
            ("removed_bytes", if delete { bytes } else { 0 }),
        ] {
            categories[kind][k] = count.into();
            out[k] = out[k]
                .as_u64()
                .unwrap_or_default()
                .saturating_add(count)
                .into();
        }
        let errors = errors.iter().filter(|e| e["category"] == kind).count() as u64;
        categories[kind]["error_count"] = errors.into();
        categories["rotated_logs"]["error_count"] = categories["rotated_logs"]["error_count"]
            .as_u64()
            .unwrap_or_default()
            .saturating_sub(errors)
            .into();
    }
    out["categories"] = categories;
    out["errors"] = errors.into();
    out["mode"] = if delete { "run" } else { "status" }.into();
    out["already_running"] = busy.into();
    out["last_success_at"] = json!(ts);
    out["scope"] = "rotated_logs_private_writes_and_jobs".into();
    Ok(out)
}
pub(super) fn run(rest: &[OsString]) -> Result<u8> {
    let a = Args::parse(rest, &["--json"], &[])?;
    let delete = match a.pos.as_slice() {
        ["status"] => false,
        ["run"] => true,
        _ => return Err(invalid("expected status or run")),
    };
    let out = sweep(
        &files::hooks()?,
        &crate::location::active_path(files::LOGS).map_err(io::Error::other)?,
        delete,
    )?;
    if a.flag("--json") {
        println!("{out}");
    } else {
        println!(
            "Old rotated logs, abandoned writes and audio jobs. {} eligible, {} removed, {} errors.",
            out["eligible_files"], out["removed_files"], out["error_count"]
        );
        if out["already_running"] == true {
            println!("Cleanup already running; no action taken.");
        }
    }
    Ok(if out["error_count"] == 0 { 0 } else { 1 })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, time::SystemTime};
    #[test]
    fn only_expired_runtime_writes_are_removed() {
        let root = tempfile::tempdir().unwrap();
        let logs = tempfile::tempdir().unwrap();
        let user = root.path().join(".jl-write-notes.tmp");
        fs::write(&user, b"user").unwrap();
        for dir in [root.path(), logs.path()] {
            let tmp = crate::runtime_log::temporary(dir).unwrap();
            tmp.as_file()
                .set_modified(SystemTime::now() - Duration::from_secs(3700))
                .unwrap();
            tmp.keep().unwrap();
        }
        assert_eq!(
            sweep(root.path(), logs.path(), true).unwrap()["categories"]["runtime_temp"]
                ["removed_files"],
            2
        );
        assert_eq!(fs::read(user).unwrap(), b"user");
    }
    #[test]
    fn removes_only_old_single_link_rotated_logs() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let old = root.join(ROTATED[0]);
        let fresh = root.join(ROTATED[1]);
        let active = root.join("jarvis_line_watcher.log");
        for path in [&old, &fresh, &active] {
            fs::write(path, b"bytes").unwrap();
        }
        fs::File::options()
            .write(true)
            .open(&old)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(8 * 86400))
            .unwrap();
        assert_eq!(sweep(root, root, false).unwrap()["eligible_bytes"], 5);
        let other = root.join("keep");
        fs::hard_link(&old, &other).unwrap();
        assert_eq!(sweep(root, root, true).unwrap()["error_count"], 1);
        assert!(old.exists() && other.exists());
        fs::remove_file(other).unwrap();
        assert_eq!(sweep(root, root, true).unwrap()["removed_files"], 1);
        assert!(!old.exists() && fresh.exists() && active.exists());
        assert!(sweep(root, root, false).unwrap()["last_success_at"].is_number());
    }
}
