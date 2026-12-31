use super::disk::*;
use rustix::fs::{self, AtFlags};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{self, Read, Seek};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[path = "../model_pins.rs"]
mod pins;
pub use pins::{Asset, Voice, VOICES};
pub fn voice(id: &str) -> io::Result<&'static Voice> {
    VOICES
        .iter()
        .find(|v| v.id == id)
        .ok_or_else(|| bad("Unknown managed voice"))
}
impl Voice {
    pub fn path(&self) -> io::Result<PathBuf> {
        Ok(data_path(&home()?).join("Voices").join(self.label))
    }
    pub fn legacy(&self) -> io::Result<Vec<PathBuf>> {
        Ok(self.files(
            &home()?
                .join(".jarvis-line/tts")
                .join(format!("{}-models", self.id)),
        ))
    }
    pub fn files(&self, dir: &Path) -> Vec<PathBuf> {
        self.assets.iter().map(|a| dir.join(a.name)).collect()
    }
}
pub fn verified(mut f: File, s: &Asset) -> io::Result<File> {
    if f.metadata()?.len() != s.bytes {
        return Err(bad(format!("{}: size mismatch", s.name)));
    }
    f.rewind()?;
    let mut h = digest_io::IoWrapper(Sha256::new());
    let count = io::copy(&mut (&mut f).take(s.bytes + 1), &mut h)?;
    if count != s.bytes || hex::encode(h.0.finalize()) != s.hash {
        return Err(bad(format!("{}: SHA-256 mismatch", s.name)));
    }
    f.rewind()?;
    Ok(f)
}
pub fn verify_paths(v: &Voice, paths: &[PathBuf]) -> io::Result<()> {
    if paths.len() != v.assets.len() {
        return Err(bad("Incomplete model pair"));
    }
    for (s, p) in v.assets.iter().zip(paths) {
        verified(source(p)?, s)?;
    }
    Ok(())
}
fn download(s: &Asset, out: &mut File) -> io::Result<()> {
    let mut child = Command::new("/usr/bin/curl")
        .env_clear()
        .args([
            "-q",
            "--fail",
            "--silent",
            "--location",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--max-redirs",
            "5",
            "--connect-timeout",
            "15",
            "--max-time",
            "300",
            s.url,
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()?;
    let n = crate::transfer::copy(&mut child, out, s.bytes);
    if !matches!(n,Ok(bytes) if bytes==s.bytes) {
        let _ = child.kill();
    }
    let status = child.wait()?;
    if n? != s.bytes || !status.success() {
        return Err(bad(format!("{}: download failed or wrong size", s.name)));
    }
    Ok(())
}
pub fn voices(support: &File, create: bool) -> io::Result<File> {
    if let Some(d) = opt(child(support, "Voices".as_ref()))? {
        return Ok(d);
    }
    if !create {
        return Err(io::ErrorKind::NotFound.into());
    }
    // Never leave an unmarked Voices root if the first copy is interrupted.
    let tmp = temp_name();
    let d = make(support, &tmp)?;
    let result = (|| {
        mark(&d, "Voices")?;
        d.sync_all()?;
        same(support, tmp.as_ref(), &d)?;
        publish(support, &tmp, "Voices", false)
    })();
    if let Err(e) = result {
        discard(support, tmp.as_ref(), &d, d.metadata()?.dev())?;
        if e.kind() != io::ErrorKind::AlreadyExists {
            return Err(e);
        }
        return child(support, "Voices".as_ref());
    }
    support.sync_all()?;
    Ok(d)
}
pub fn layout(root: &File, v: &Voice) -> io::Result<Option<File>> {
    marked(root, v.label)?;
    for n in names(root)? {
        if n != MARK && n != "models" && n != "venv" {
            return Err(bad("Unexpected item in voice directory"));
        }
    }
    if let Some(old) = opt(child(root, "venv".as_ref()))? {
        marked(&old, &format!("{}/venv", v.id))?;
    }
    let models = opt(child(root, "models".as_ref()))?;
    if let Some(m) = &models {
        marked(m, &format!("{}/models", v.id))?;
        for n in names(m)? {
            if n != MARK {
                if !v.assets.iter().any(|s| n == s.name) {
                    return Err(bad("Unexpected model file; left untouched"));
                }
                regular(m, &n)?;
            }
        }
    }
    Ok(models)
}
pub fn stage(v: &Voice, force: bool, reuse: &[PathBuf]) -> io::Result<()> {
    install_with(&support(true)?, v, force, reuse, download)
}
type Stamp = (std::ffi::OsString, u64, u64, i64, i64);
fn snapshot(models: &File) -> io::Result<Vec<Stamp>> {
    let mut entries = Vec::new();
    for name in names(models)? {
        let m = regular(models, &name)?.metadata()?;
        entries.push((name, m.ino(), m.len(), m.ctime(), m.ctime_nsec()));
    }
    entries.sort();
    Ok(entries)
}
// Remove only manifest entries, never recursively erase user-visible model trees.
pub fn purge_models(parent: &File, name: &str, models: &File, v: &Voice) -> io::Result<()> {
    same(parent, name.as_ref(), models)?;
    marked(models, &format!("{}/models", v.id))?;
    if names(models)?
        .iter()
        .any(|n| n != MARK && !v.assets.iter().any(|s| n == s.name))
    {
        return Err(bad("Unexpected model file; left untouched"));
    }
    for s in v.assets {
        if opt(regular(models, s.name.as_ref()))?.is_some() {
            fs::unlinkat(models, s.name, AtFlags::empty())?;
        }
    }
    fs::unlinkat(models, MARK, AtFlags::empty())?;
    same(parent, name.as_ref(), models)?;
    fs::unlinkat(parent, name, AtFlags::REMOVEDIR)?;
    Ok(())
}
pub(super) fn install_with(
    support: &File,
    v: &Voice,
    force: bool,
    reuse: &[PathBuf],
    fetch: impl Fn(&Asset, &mut File) -> io::Result<()>,
) -> io::Result<()> {
    let voices = voices(support, true)?;
    let _voices_lock = exclusive(&voices)?;
    same(support, "Voices".as_ref(), &voices)?;
    install_locked(&voices, v, force, reuse, fetch, None)
}

// The caller holds the Voices lock through publication and receipt commit.
// A migration can neither repair an occupied slot nor fall back to download.
pub(crate) fn copy_previous(
    voices: &File,
    v: &Voice,
    paths: &[PathBuf; 2],
    check: impl Fn() -> io::Result<()>,
) -> io::Result<()> {
    install_locked(
        voices,
        v,
        false,
        paths,
        |_, _| Err(bad("Previous files changed")),
        Some(&check),
    )
}

fn install_locked(
    voices: &File,
    v: &Voice,
    force: bool,
    reuse: &[PathBuf],
    fetch: impl Fn(&Asset, &mut File) -> io::Result<()>,
    migration: Option<&dyn Fn() -> io::Result<()>>,
) -> io::Result<()> {
    let prior = opt(child(voices, v.label.as_ref()))?;
    if migration.is_some() && prior.is_some() {
        return Err(bad("The managed voice folder is occupied"));
    }
    let _prior_lock = prior.as_ref().map(exclusive).transpose()?;
    let models = prior.as_ref().map(|r| layout(r, v)).transpose()?.flatten();
    let before = models.as_ref().map(snapshot).transpose()?;
    let mut old = Vec::new();
    for s in v.assets {
        let f = models
            .as_ref()
            .map(|m| opt(regular(m, s.name.as_ref())))
            .transpose()?
            .flatten();
        old.push(match f.map(|f| verified(f, s)).transpose() {
            Ok(f) => f,
            Err(_) if force => None,
            Err(e) => return Err(e),
        });
    }
    if old.iter().all(Option::is_some) {
        return Ok(());
    }
    crate::location::space_at(voices, v.assets.iter().map(|a| a.bytes).sum()).map_err(bad)?;
    // A fresh installation publishes one voice directory. Repair swaps only
    // models, preserving a previously installed legacy venv and its markers.
    let parent = prior.as_ref().unwrap_or(voices);
    let tmp = temp_name();
    let staged = make(parent, &tmp)?;
    let dev = staged.metadata()?.dev();
    let target = if prior.is_some() { "models" } else { v.label };
    let result = (|| {
        let files = if prior.is_some() {
            staged.try_clone()?
        } else {
            mark(&staged, v.label)?;
            make(&staged, "models")?
        };
        mark(&files, &format!("{}/models", v.id))?;
        for (i, (s, existing)) in v.assets.iter().zip(old).enumerate() {
            crate::transfer::check()?;
            let mut out = new_file(&files, s.name)?;
            let reusable = existing.or_else(|| {
                reuse
                    .get(i)
                    .and_then(|p| source(p).and_then(|f| verified(f, s)).ok())
            });
            if let Some(input) = reusable {
                io::copy(&mut input.take(s.bytes + 1), &mut out)?;
                crate::transfer::progress(s.bytes);
            } else {
                fetch(s, &mut out)?;
            }
            out.sync_all()?;
            verified(out, s)?;
        }
        files.sync_all()?;
        staged.sync_all()?;
        if let Some(p) = &prior {
            same(voices, v.label.as_ref(), p)?;
        }
        if let Some(check) = migration {
            check()?;
            marked(voices, "Voices")?;
            same(&staged, "models".as_ref(), &files)?;
            layout(&staged, v)?.ok_or_else(|| bad("Missing staged model pair"))?;
            for asset in v.assets {
                verified(regular(&files, asset.name.as_ref())?, asset)?;
            }
        }
        same(parent, tmp.as_ref(), &staged)?;
        if let Some(m) = &models {
            same(parent, target.as_ref(), m)?;
            if Some(snapshot(m)?) != before {
                return Err(bad("Model files changed during installation; retry"));
            }
        }
        crate::transfer::check()?;
        publish(parent, &tmp, target, models.is_some())?;
        Ok(())
    })();
    if result.is_err() {
        discard(parent, tmp.as_ref(), &staged, dev)?;
    } else if let Some(old) = models {
        purge_models(parent, &tmp, &old, v)?;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    const HASH: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    const PAIR: &[Asset] = &[
        Asset {
            name: "model",
            bytes: 3,
            hash: HASH,
            url: "",
        },
        Asset {
            name: "styles",
            bytes: 3,
            hash: HASH,
            url: "",
        },
    ];
    const V: Voice = Voice {
        id: "kokoro",
        label: "Kokoro",
        assets: PAIR,
    };
    #[test]
    fn operation_unlocks_even_if_a_duplicate_descriptor_survives() {
        let tmp = tempfile::tempdir().unwrap();
        let writer = File::open(tmp.path()).unwrap();
        let contender = File::open(tmp.path()).unwrap();
        let lock = exclusive(&writer).unwrap();
        let duplicate = writer.try_clone().unwrap();
        assert_eq!(
            exclusive(&contender).err().unwrap().kind(),
            io::ErrorKind::WouldBlock
        );
        drop(lock);
        drop(writer);
        let _next = exclusive(&contender).unwrap();
        drop(duplicate);
    }
    #[test]
    fn publishes_both_or_neither_and_preserves_legacy_contents_on_repair() {
        let tmp = tempfile::tempdir().unwrap();
        let d = File::open(tmp.path()).unwrap();
        let files = tmp.path().join("Voices/Kokoro/models");
        let good = |_: &Asset, f: &mut File| f.write_all(b"abc");
        let corrupt =
            |a: &Asset, f: &mut File| f.write_all(if a.name == "styles" { b"bad" } else { b"abc" });
        let failed = install_with(&d, &V, false, &[], corrupt).unwrap_err();
        assert_eq!(failed.kind(), io::ErrorKind::InvalidData);
        assert!(failed.to_string().contains("SHA-256 mismatch"));
        assert!(!files.parent().unwrap().exists());
        install_with(&d, &V, false, &[], good).unwrap();
        install_with(&d, &V, false, &[], |_, _| {
            panic!("verified assets were fetched again")
        })
        .unwrap();
        let vs = voices(&d, false).unwrap();
        let root = child(&vs, "Kokoro".as_ref()).unwrap();
        let old = make(&root, "venv").unwrap();
        mark(&old, "kokoro/venv").unwrap();
        new_file(&old, "personal").unwrap();
        std::fs::write(files.join("styles"), b"old").unwrap();
        let ino = files.metadata().unwrap().ino();
        assert!(install_with(&d, &V, false, &[], good).is_err());
        assert!(install_with(&d, &V, true, &[], corrupt).is_err());
        assert_eq!(files.metadata().unwrap().ino(), ino);
        assert_eq!(std::fs::read(files.join("styles")).unwrap(), b"old");
        let changed = |a: &Asset, f: &mut File| {
            std::fs::write(files.join("personal"), b"keep")?;
            good(a, f)
        };
        let failed = install_with(&d, &V, true, &[], changed).unwrap_err();
        assert!(failed.to_string().contains("changed during installation"));
        assert_eq!(files.metadata().unwrap().ino(), ino);
        assert_eq!(std::fs::read(files.join("personal")).unwrap(), b"keep");
        std::fs::remove_file(files.join("personal")).unwrap();
        install_with(&d, &V, true, &[], good).unwrap();
        assert_ne!(files.metadata().unwrap().ino(), ino);
        assert_eq!(std::fs::read(files.join("styles")).unwrap(), b"abc");
        assert!(regular(&old, "personal".as_ref()).is_ok());
        assert_eq!(names(&root).unwrap().len(), 3);
    }
}
