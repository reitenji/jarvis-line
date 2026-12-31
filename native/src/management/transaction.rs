//! Stage private files beside their targets. Exchange keeps each original
//! inode available until the entire operation has passed its final checks.
use super::{
    fs::{Dir, R},
    storage::{file_id, LEGACY},
};
use crate::voice_setup::disk::publish;
use std::path::{Path, PathBuf};

#[derive(Default)]
pub(crate) struct Changes {
    writes: Vec<Change>,
    alias: Option<Alias>,
}

// The legacy alias is only a precondition. Never follow, write or roll it back.
struct Alias {
    dir: Dir,
    name: &'static str,
    target: PathBuf,
    identity: String,
}

impl Alias {
    fn check(&self) -> R<()> {
        use rustix::fs::{statat, AtFlags};
        self.dir.check_path()?;
        for other in LEGACY {
            if other != self.name
                && !matches!(
                    statat(&self.dir.0, other, AtFlags::SYMLINK_NOFOLLOW),
                    Err(rustix::io::Errno::NOENT)
                )
            {
                return Err("Ambiguous legacy settings".into());
            }
        }
        if self.dir.link(self.name)?.as_deref().map(Path::as_os_str)
            != Some(self.target.as_os_str())
            || entry(&self.dir, self.name)?.as_deref() != Some(&self.identity)
        {
            return Err("Legacy settings link changed. Retry.".into());
        }
        Ok(())
    }
}
struct Change {
    dir: Dir,
    name: String,
    tmp: String,
    before: Option<String>,
    after: String,
    published: bool,
}

pub(crate) fn entry(d: &Dir, n: &str) -> R<Option<String>> {
    if let Some(target) = d.link(n)? {
        let st = rustix::fs::statat(&d.0, n, rustix::fs::AtFlags::SYMLINK_NOFOLLOW)
            .map_err(|e| e.to_string())?;
        if st.st_uid != unsafe { libc::geteuid() }
            || st.st_nlink != 1
            || !rustix::fs::FileType::from_raw_mode(st.st_mode).is_symlink()
        {
            return Err("Unsafe settings link".into());
        }
        return Ok(Some(format!("link:{}:{}:{target:?}", st.st_dev, st.st_ino)));
    }
    file_id(d, n)
}

impl Changes {
    pub fn staging_file(&self, path: &Path) -> bool {
        self.writes.iter().any(|c| c.dir.1.join(&c.tmp) == path)
    }
    pub fn guard_alias(&mut self, dir: &Dir, name: &'static str, target: PathBuf) -> R<()> {
        let alias = Alias {
            dir: dir.duplicate()?,
            name,
            target,
            identity: entry(dir, name)?.ok_or("Missing settings link")?,
        };
        alias.check()?;
        self.alias = Some(alias);
        Ok(())
    }
    pub fn hooks(
        &mut self,
        d: &Dir,
        n: &str,
        before: Option<String>,
        data: &[u8],
        backup: Option<&[u8]>,
    ) -> R<()> {
        if let Some(bytes) = backup {
            let bak = format!("{n}.jarvis-line.bak");
            if d.read(&bak)?.is_none() {
                self.write(d, &bak, None, bytes)?;
            }
        }
        self.write(d, n, before, data).map(drop)
    }
    pub fn write(&mut self, d: &Dir, n: &str, before: Option<String>, data: &[u8]) -> R<String> {
        self.stage(d, n, before, |tmp| {
            d.private(tmp, data).map_err(|e| e.to_string())?;
            let (raw, id) = super::storage::snapshot(d, tmp)?;
            if raw.as_deref() != Some(data) {
                return Err("Staged file changed".into());
            }
            id.ok_or("Missing staged file".into())
        })
    }
    pub fn write_first(&mut self, d: &Dir, n: &str, before: Option<String>, data: &[u8]) -> R<()> {
        self.write(d, n, before, data)?;
        self.writes.rotate_right(1);
        Ok(())
    }
    fn stage(
        &mut self,
        d: &Dir,
        n: &str,
        before: Option<String>,
        create: impl FnOnce(&str) -> R<String>,
    ) -> R<String> {
        let dir = d.duplicate()?;
        let tmp = Dir::temp();
        let after = create(&tmp)?;
        self.writes.push(Change {
            dir,
            name: n.into(),
            tmp,
            before,
            after: after.clone(),
            published: false,
        });
        Ok(after)
    }
    pub fn commit(self) -> R<()> {
        self.commit_with(|| Ok(()))
    }
    pub fn commit_with(mut self, verify: impl FnOnce() -> R<()>) -> R<()> {
        let result = (|| {
            if let Some(alias) = &self.alias {
                alias.check()?;
            }
            for change in &self.writes {
                change.check()?;
            }
            for change in &mut self.writes {
                change.check()?;
                publish(
                    &change.dir.0,
                    &change.tmp,
                    &change.name,
                    change.before.is_some(),
                )
                .map_err(|e| e.to_string())?;
                change.published = true;
                change.dir.0.sync_all().map_err(|e| e.to_string())?;
                change.check()?;
            }
            verify()?;
            for change in &self.writes {
                change.check()?;
            }
            if let Some(alias) = &self.alias {
                alias.check()?;
            }
            Ok(())
        })();
        if let Err(mut error) = result {
            let mut retain_backups = false;
            for change in self.writes.iter_mut().rev().filter(|c| c.published) {
                if retain_backups && change.name.ends_with(".bak") {
                    continue;
                }
                if let Err(e) = change.undo() {
                    retain_backups = true;
                    error = format!(
                        "{error}. Could not restore {} automatically ({e}). Inspect {} before retrying.",
                        change.name, change.tmp
                    );
                }
            }
            return Err(error);
        }
        for change in &mut self.writes {
            if change.before.is_some() {
                change.discard_original();
            }
        }
        Ok(())
    }
}
impl Change {
    fn check(&self) -> R<()> {
        self.dir.check_path()?;
        let (original, new) = if self.published {
            (&self.tmp, &self.name)
        } else {
            (&self.name, &self.tmp)
        };
        if entry(&self.dir, original)? != self.before
            || entry(&self.dir, new)?.as_ref() != Some(&self.after)
        {
            return Err(format!("{} changed during save. Retry.", self.name));
        }
        Ok(())
    }
    fn undo(&mut self) -> R<()> {
        if entry(&self.dir, &self.name)?.as_ref() != Some(&self.after) {
            return Err("a newer edit was preserved".into());
        }
        if entry(&self.dir, &self.tmp)? != self.before {
            return Err("the displaced original changed".into());
        }
        publish(&self.dir.0, &self.name, &self.tmp, self.before.is_some())
            .map_err(|e| e.to_string())?;
        self.published = false;
        self.dir.0.sync_all().map_err(|e| e.to_string())?;
        self.check()
    }
    fn discard_original(&self) {
        if matches!(file_id(&self.dir, &self.tmp), Ok(id) if id == self.before) {
            let _ = self.dir.unlink(&self.tmp, false);
        }
    }
}
impl Drop for Change {
    fn drop(&mut self) {
        if !self.published
            && matches!(entry(&self.dir, &self.tmp), Ok(Some(id)) if id == self.after)
        {
            let _ = self.dir.unlink(&self.tmp, false);
        }
    }
}
