//! A remounted volume can change st_dev without changing any inode. This
//! explicit repair is never part of a normal save, startup, or uninstall.
use super::*;

const INVALID: &str = "Cannot prove original settings ownership. No recovery was applied.";

fn verify(h: &Path, d: &Dir, raw: &[u8], meta: &std::fs::Metadata) -> R<Vec<u8>> {
    let here = d.0.metadata().map_err(|e| e.to_string())?;
    let reopened = support_dir(h, false)?.ok_or(INVALID)?.0;
    let current = reopened.0.metadata().map_err(|e| e.to_string())?;
    if (current.dev(), current.ino()) != (here.dev(), here.ino())
        || meta.dev() != here.dev()
        || meta.mode() & 0o077 != 0
    {
        return Err(INVALID.into());
    }
    if let Some((legacy, _)) = Dir::home(h)?.walk(&HOOKS, false)? {
        for n in LEGACY.into_iter().chain(["jarvis_line_profiles.json"]) {
            if legacy.link(n)?.is_some() || legacy.read(n)?.is_some() {
                return Err(INVALID.into());
            }
        }
    }
    let (record, old) = record(raw)?;
    let files = record["files"].as_object().ok_or(INVALID)?;
    if old == here.dev()
        || old == 0
        || here.ino() == 0
        || record["directory"] != format!("{old}:{}:directory", here.ino())
        || !files.contains_key("config.json")
    {
        return Err(INVALID.into());
    }
    for (name, expected) in files {
        let (bytes, m) = d.read(name)?.ok_or(INVALID)?;
        if m.dev() != here.dev()
            || m.mode() & 0o077 != 0
            || *expected != format!("{old}:{}:{}", m.ino(), digest(&bytes)?)
        {
            return Err(INVALID.into());
        }
        object(&bytes)?;
    }
    // Preserve every field, including the original 'created' bit and file set.
    Ok(std::str::from_utf8(raw)
        .map_err(|_| INVALID)?
        .replace(&format!("\"{old}:"), &format!("\"{}:", here.dev()))
        .into_bytes())
}

pub(in crate::management) fn recover(h: &Path, proof: Option<&str>) -> R<Value> {
    let d = support_dir(h, false)?.ok_or(INVALID)?.0;
    Dir::lock(&d.0)?;
    let (raw, meta) = d.read(MARKER)?.ok_or(INVALID)?;
    let next = verify(h, &d, &raw, &meta)?;
    let before = identity(&meta, &digest(&raw)?);
    let token = digest(before.as_bytes())?;
    let backup = format!(".app-owned-settings.{token}.bak");
    if d.read(&backup)?.is_some() {
        return Err("Ownership backup already exists. Inspect it before retrying.".into());
    }
    let Some(proof) = proof else {
        return Ok(json!({"proof":token,"backup":backup,"applied":false}));
    };
    if proof != token {
        return Err("Ownership check expired. Check again.".into());
    }
    let mut changes = Changes::default();
    changes.write(&d, &backup, None, &raw)?;
    changes.write(&d, MARKER, Some(before), &next)?;
    changes.commit_with(|| {
        if verify(h, &d, &raw, &meta)? != next {
            return Err(INVALID.into());
        }
        marker(&d, false).map(drop)
    })?;
    Ok(json!({"applied":true,"backup":backup}))
}
