//! The parent is scoped to this account. Cleanup never scans the OS temp directory.
use super::{managed::*, *};
use sha2::{Digest, Sha256};
use std::io::{Read, Seek, Write};
use std::time::Duration;
const LEASE: &str = ".lease";
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn root(scope: &Path, create: bool) -> R<Option<Folder>> {
    let suffix = hex::encode(Sha256::digest(scope.as_os_str().as_encoded_bytes()));
    let name = format!("jarvis-line-{}", &suffix[..24]);
    let base = std::env::temp_dir();
    // With TMPDIR unset, Darwin returns the /tmp symlink. Open the system directory directly.
    #[cfg(target_os = "macos")]
    let base = if base == Path::new("/tmp") {
        PathBuf::from("/private/tmp")
    } else {
        base
    };
    let path = base.join(&name);
    #[cfg(unix)]
    let dir = {
        let Some((dir, _)) = Dir::home(&base)?.dir(&name, create)? else {
            return Ok(None);
        };
        Folder { path, dir }
    };
    #[cfg(windows)]
    let dir = {
        let Some(g) = win::guard_below(&path, create, Some(&path))? else {
            return Ok(None);
        };
        Folder { path, _guard: g }
    };
    private(&dir)?;
    Ok(Some(dir))
}

pub struct Job {
    lease: Option<File>,
    directory: String,
    parent: Folder,
    work: PathBuf,
    output: std::cell::Cell<Option<(String, String)>>,
}
impl Job {
    pub fn new() -> io::Result<Self> {
        let create_job = || -> R<Self> {
            let parent = root(&active_path(Area::Runtime)?, true)?.ok_or(INCOMPLETE)?;
            let mut builder = tempfile::Builder::new();
            builder.prefix("job-").rand_bytes(16);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                builder.permissions(std::fs::Permissions::from_mode(0o700));
            }
            let work = builder.tempdir_in(&parent.path).map_err(err)?.keep();
            let name = work
                .file_name()
                .and_then(|s| s.to_str())
                .ok_or(INCOMPLETE)?;
            let (d, _) = parent.child(name, false)?;
            private(&d)?;
            let lease = create(&d, LEASE)?;
            lease.try_lock().map_err(err)?;
            Ok(Self {
                lease: Some(lease),
                work,
                parent,
                output: Default::default(),
                directory: d.id()?,
            })
        };
        create_job().map_err(io::Error::other)
    }
    pub fn path(&self) -> &Path {
        &self.work
    }
    pub fn track(&self, file: &File, path: &Path) -> io::Result<()> {
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|&s| s == "speech.wav" || s.starts_with("jarvis_"))
            .ok_or_else(|| io::Error::other(INCOMPLETE))?;
        if path.parent() != Some(self.path()) {
            return Err(io::Error::other(INCOMPLETE));
        }
        let member = id(file).map_err(io::Error::other)?;
        self.output.set(Some((name.to_owned(), member.clone())));
        let mut f = self
            .lease
            .as_ref()
            .ok_or_else(|| io::Error::other(INCOMPLETE))?;
        f.set_len(0)?;
        f.rewind()?;
        let record =
            serde_json::json!([1, self.directory, id(f).map_err(io::Error::other)?, member]);
        f.write_all(record.to_string().as_bytes())
    }
    fn finish(&mut self) -> R<()> {
        let name = self
            .work
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or(INCOMPLETE)?;
        let (dir, _) = self.parent.child(name, false)?;
        if dir.id()? != self.directory {
            return Err(INCOMPLETE.into());
        }
        let lease = self.lease.take().ok_or(INCOMPLETE)?;
        let stamp = id(&lease)?;
        if let Some((file, key)) = self.output.take() {
            if dir.exists(&file)? {
                remove_exact(&dir, &file, &key)?;
            }
        }
        drop(lease);
        drop(dir);
        discard(&self.parent, name, &self.directory, &[(LEASE, stamp)])
    }
}
impl Drop for Job {
    fn drop(&mut self) {
        // A custom command can create siblings. Never recursively remove its directory.
        let _ = self.finish();
    }
}
fn aged(m: &std::fs::Metadata) -> bool {
    m.modified()
        .and_then(|t| t.elapsed().map_err(io::Error::other))
        .is_ok_and(|age| age > Duration::from_secs(600))
}

fn candidate(parent: &Folder, name: &str, delete: bool) -> R<Option<u64>> {
    let (d, _) = parent.child(name, false)?;
    private(&d)?;
    let identity = d.id()?;
    #[cfg(unix)]
    let mut lease = d.dir.lock_handle(LEASE, false)?;
    #[cfg(windows)]
    let Some(mut lease) = win::source(&d.path.join(LEASE))?
    else {
        return Ok(None);
    };
    if lease.try_lock().is_err() || !aged(&lease.metadata().map_err(err)?) {
        return Ok(None);
    }
    let mut raw = Vec::new();
    (&mut lease).take(512).read_to_end(&mut raw).map_err(err)?;
    let stamp = id(&lease)?;
    let mut entries = std::fs::read_dir(&d.path)
        .map_err(err)?
        .collect::<io::Result<Vec<_>>>()
        .map_err(err)?;
    entries.retain(|e| e.file_name() != LEASE);
    let [entry] = entries.as_slice() else {
        return Ok(None);
    };
    let file = entry.file_name();
    let Some(output) = file
        .to_str()
        .filter(|s| *s == "speech.wav" || s.starts_with("jarvis_"))
    else {
        return Ok(None);
    };
    if !d.control(output)? {
        return Ok(None);
    }
    let member = file_id(&d, output)?;
    if raw
        != serde_json::json!([1, identity, stamp, member])
            .to_string()
            .as_bytes()
    {
        return Ok(None);
    }
    let metadata = d.path.join(output).symlink_metadata().map_err(err)?;
    if !aged(&metadata) {
        return Ok(None);
    }
    if delete {
        drop(lease);
        drop(d);
        discard(parent, name, &identity, &[(output, member), (LEASE, stamp)])?;
    }
    Ok(Some(metadata.len()))
}

// Ignore foreign, edited or active entries. Failure to remove a verified job is reported.
pub fn sweep(scope: &Path, delete: bool) -> R<(u64, u64)> {
    let Some(parent) = root(scope, false)? else {
        return Ok((0, 0));
    };
    let (mut count, mut bytes) = (0, 0u64);
    for entry in std::fs::read_dir(&parent.path).map_err(err)? {
        let file = entry.map_err(err)?.file_name();
        let Some(name) = file
            .to_str()
            .filter(|s| s.len() == 20 && s.starts_with("job-"))
        else {
            continue;
        };
        if let Ok(Some(size)) = candidate(&parent, name, false) {
            if delete && candidate(&parent, name, true)?.is_none() {
                continue;
            }
            count += 1;
            bytes = bytes.saturating_add(size);
        }
    }
    Ok((count, bytes))
}
