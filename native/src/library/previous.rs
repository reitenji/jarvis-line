//! A previous release may still use these files. Only a verified pair is
//! published. A receipt remembers completed transfers even after removal.
use super::*;
use crate::{
    location::{managed::private, Area, Dirs, Folder},
    management::{fs::Dir, storage, transaction::Changes},
    voice_setup::{
        assets::{self, Voice},
        disk,
    },
};
use std::os::unix::fs::MetadataExt;

const RECORD: &str = ".previous-voices-v1.json";
const INVALID: &str = "Cannot verify the previous voice transfer. Check the Voices folder.";
const CHANGED: &str = "Voice files or settings changed. Refresh Voice Library and try again.";

fn linked(cfg: &Value, files: &[PathBuf; 2]) -> bool {
    cfg["voice_library"]
        .as_object()
        .into_iter()
        .flatten()
        .any(|(_, r)| {
            r["origin"] != "copy"
                && ["model", "bank"].iter().any(|f| {
                    path(&r[*f]).is_ok_and(|p| {
                        files.contains(&p) || p.canonicalize().is_ok_and(|p| files.contains(&p))
                    })
                })
        })
}

fn source(dir: &str, v: &Voice, cfg: &Value, saved: &R<Value>) -> R<Option<Value>> {
    let base = home()?.join(".jarvis-line/tts").join(dir);
    let paths = [0, 1].map(|i| base.join(v.assets[i].name));
    let mut note = json!({"engine":v.id,"directory":dir,"status":"incomplete"});
    // Inspect just the fixed slots. Do not traverse legacy environments or a link.
    let open = || -> std::io::Result<File> {
        let mut d = disk::root()?;
        for name in [".jarvis-line", "tts", dir] {
            d = disk::child(&d, name.as_ref())?;
        }
        Ok(d)
    };
    match disk::opt(open()) {
        Ok(None) => return Ok(None),
        Err(_) => {
            note["status"] = "unsafe".into();
            return Ok(Some(note));
        }
        Ok(Some(_)) => {}
    }
    if saved.is_err() {
        note["status"] = "unsafe".into();
        return Ok(Some(note));
    }
    if linked(cfg, &paths)
        || links::shares_file(cfg, &paths)
        || links::assigned(cfg, v.id, &paths)
        || links::saved_uses(saved, v.id, &paths, true)
        || saved.as_ref().is_ok_and(|p| {
            p.as_object()
                .into_iter()
                .flatten()
                .any(|(_, p)| linked(p, &paths))
        })
    {
        note["referenced"] = true.into();
    }
    let lengths = paths
        .each_ref()
        .map(|p| file(p).ok()?.metadata().ok().map(|m| m.len()));
    if lengths == [None, None]
        && paths.iter().all(|p| {
            p.symlink_metadata()
                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        })
    {
        return Ok(None);
    }
    if lengths.iter().any(Option::is_none) {
        return Ok(Some(note));
    }
    let expected = [0, 1].map(|i| Some(v.assets[i].bytes));
    let mut row = descriptor(v.id, &paths);
    note["status"] = "mismatch".into();
    if lengths == expected || v.id == "kokoro" && lengths[0] == expected[0] {
        if let Ok(info) = content::inspect(&row) {
            let valid = |i: usize| matches_asset(&info, v, i);
            if valid(0) && valid(1) {
                if note["referenced"] == true {
                    note["status"] = "linked".into();
                    return Ok(Some(note));
                }
                row["previous_proof"] = info.proof(&row)?.into();
                note["pair_id"] = info.key().into();
                note["pair"] = row;
                note["status"] =
                    if dir == "piper-vishal" && !crate::legacy_voice::known_preview(&base) {
                        "verified"
                    } else {
                        "pending"
                    }
                    .into();
            } else if v.id == "kokoro" && valid(0) {
                note["status"] = "bank_mismatch".into();
            }
        }
    }
    Ok(Some(note))
}

fn matches_asset(info: &content::Pair, v: &Voice, i: usize) -> bool {
    let file = &info.data["files"][i];
    file["bytes"] == v.assets[i].bytes && file["sha256"] == v.assets[i].hash
}

fn receipt(folder: &Folder) -> R<(Value, Option<String>)> {
    private(folder)?;
    disk::marked(&folder.dir.0, "Voices").map_err(err)?;
    let root = folder.id()?;
    let Some((raw, m)) = folder.dir.read_limited(RECORD, 8192)? else {
        return Ok((
            json!({"version":1,"root":root,"completed":{},"seen":null}),
            None,
        ));
    };
    let doc: Value = serde_json::from_slice(&raw).map_err(|_| INVALID)?;
    let hex = |s: &str| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit());
    if m.mode() & 0o777 != 0o600
        || doc["version"] != 1
        || doc["root"] != root
        || doc["completed"].as_object().is_none_or(|p| {
            p.iter().any(|(id, d)| {
                !hex(id)
                    || !matches!(
                        d.as_str(),
                        Some(
                            "piper-models"
                                | "piper-vishal"
                                | "kokoro-models"
                                | "present"
                                | "custom"
                        )
                    )
            })
        })
        || !(doc["seen"].is_null() || doc["seen"].as_str().is_some_and(hex))
        || doc
            .as_object()
            .is_none_or(|m| m.len() != 4 || !m.contains_key("seen"))
        || doc.to_string().as_bytes() != raw
    {
        return Err(INVALID.into());
    }
    let id = format!(
        "{}:{}:{}",
        m.dev(),
        m.ino(),
        hex::encode(Sha256::digest(&raw))
    );
    Ok((doc, Some(id)))
}

fn ready(folder: &Folder, v: &Voice, key: Option<&str>) -> R<bool> {
    let Some(root) = disk::opt(disk::child(&folder.dir.0, v.label.as_ref())).map_err(err)? else {
        return Ok(false);
    };
    assets::layout(&root, v).map_err(err)?.ok_or(INVALID)?;
    let dir = folder.path.join(v.label).join("models");
    let pair = descriptor(v.id, &[0, 1].map(|i| dir.join(v.assets[i].name)));
    let info = content::inspect(&pair)?;
    if key.is_some_and(|k| info.key() != k)
        || !v
            .assets
            .iter()
            .enumerate()
            .all(|(i, _)| matches_asset(&info, v, i))
    {
        return Err(INVALID.into());
    }
    disk::same(&folder.dir.0, v.label.as_ref(), &root).map_err(err)?;
    Ok(true)
}

fn publish(
    folder: &Folder,
    v: &Voice,
    row: &Value,
    cfg: &Value,
    saved: &R<Value>,
    original: &Option<String>,
) -> R<&'static str> {
    let paths = pair(&row["pair"])?;
    let check = || -> R<()> {
        let dirs = Dirs::current()?;
        let name = row["directory"].as_str().ok_or(INVALID)?;
        if !dirs.native()?
            || dirs.open(Area::Voices, false)?.ok_or(INVALID)?.id()? != folder.id()?
            || *cfg != load_config()?
            || links::saved(&dirs) != *saved
            || source(name, v, cfg, saved)?.as_ref() != Some(row)
            || receipt(folder)?.1 != *original
        {
            return Err(CHANGED.into());
        }
        Ok(())
    };
    match assets::copy_previous(&folder.dir.0, v, &paths, || check().map_err(disk::bad)) {
        Ok(()) => {
            folder.sync()?;
            let key = row["pair_id"].as_str().ok_or(INVALID)?;
            if !ready(folder, v, Some(key))? {
                return Err(CHANGED.into());
            }
            Ok("copied")
        }
        Err(e) if e.raw_os_error() == Some(libc::ENOSPC) => Ok("no_space"),
        Err(_) => Ok("retry"),
    }
}

pub(super) fn run(input: &Value, cfg: &Value, pins: &[Voice]) -> R<Value> {
    let dirs = Dirs::current()?;
    let migrate = input["op"] == "migrate_previous";
    let ack = input["op"] == "ack_previous";
    let saved = links::saved(&dirs);
    let mut found = Vec::new();
    for (id, dir) in [
        ("piper", "piper-vishal"),
        ("piper", "piper-models"),
        ("kokoro", "kokoro-models"),
    ] {
        let Some(v) = pins.iter().find(|v| v.id == id) else {
            continue;
        };
        if let Some(note) = source(dir, v, cfg, &saved)? {
            found.push((v, note));
        }
    }
    let mut report = json!({"migration_version":1,"previous":[],"migration_notice":null});
    if found.is_empty() {
        if ack {
            return Err(CHANGED.into());
        }
        return Ok(report);
    }
    let config = dirs.open(Area::Config, false)?;
    let active = dirs.native()?
        && config
            .as_ref()
            .is_some_and(|d| d.exists("config.json") == Ok(true));
    let write =
        active && (ack || migrate && found.iter().any(|(_, row)| row["status"] == "pending"));
    if write {
        let config = config.as_ref().ok_or(INVALID)?;
        Dir::lock(&config.dir.0)?;
        storage::preflight(&home()?)?;
        if load_config()? != *cfg || links::saved(&dirs) != saved {
            return Err(CHANGED.into());
        }
        let support = disk::support(true).map_err(err)?;
        assets::voices(&support, true).map_err(err)?;
    }
    let folder = dirs.open(Area::Voices, false)?;
    let _lock = folder
        .as_ref()
        .filter(|_| write)
        .map(|f| disk::exclusive(&f.dir.0))
        .transpose()
        .map_err(err)?;
    let (mut record, original) = match &folder {
        Some(f) => receipt(f)?,
        None if write => return Err(INVALID.into()),
        None => (Value::Null, None),
    };
    let prior = record.clone();
    let mut rows = vec![];
    for (v, mut row) in found {
        // A separate official install never changes the bank used by older profiles.
        if row["status"] == "bank_mismatch"
            && folder
                .as_ref()
                .is_some_and(|f| ready(f, v, None) == Ok(true))
        {
            row["status"] = "replacement".into();
        }
        if row["status"] == "pending" {
            let key = row["pair_id"].as_str().ok_or(INVALID)?;
            let complete = &record["completed"][key];
            let existing = cfg["voice_library"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(_, r)| r)
                .find(|r| r["origin"] == "copy" && r["content"]["pair_id"] == key);
            let present = folder
                .as_ref()
                .map_or(Ok(false), |f| ready(f, v, Some(key)));
            let status = if !active {
                "storage"
            } else if present.is_err() {
                "conflict"
            } else if present == Ok(true) {
                if *complete == row["directory"] {
                    "copied"
                } else {
                    "present"
                }
            } else if let Some(custom) = existing {
                if content::validate(custom).is_ok_and(|p| p.key() == key) {
                    "custom"
                } else {
                    "conflict"
                }
            } else if !complete.is_null() {
                "removed"
            } else if let Some(f) = &folder {
                let needed = v.assets.iter().map(|a| a.bytes).sum();
                if crate::location::space_at(&f.dir.0, needed).is_err() {
                    "no_space"
                } else if migrate {
                    publish(f, v, &row, cfg, &saved, &original)?
                } else {
                    "pending"
                }
            } else {
                "pending"
            };
            if write
                && migrate
                && complete.is_null()
                && matches!(status, "copied" | "present" | "custom")
            {
                record["completed"][key] = if status == "copied" {
                    row["directory"].clone()
                } else {
                    status.into()
                };
            }
            row["status"] = status.into();
            row.as_object_mut().unwrap().remove("pair");
        }
        rows.push(row);
    }
    let notice = hex::encode(Sha256::digest(json!([1, rows]).to_string()));
    if ack {
        if !write || input["notice"] != notice {
            return Err(CHANGED.into());
        }
        record["seen"] = notice.clone().into();
    }
    if record != prior {
        let f = folder.as_ref().ok_or(INVALID)?;
        let mut changes = Changes::default();
        changes.write(&f.dir, RECORD, original, record.to_string().as_bytes())?;
        changes.commit_with(|| {
            if receipt(f)?.0 != record {
                return Err(CHANGED.into());
            }
            f.sync()
        })?;
    }
    if record["seen"] != notice {
        report["migration_notice"] = notice.into()
    }
    report["previous"] = rows.into();
    let path = dirs.path(Area::Voices);
    let home = home()?;
    report["voices_root"] = path
        .strip_prefix(home)
        .map(|p| format!("~/{}", p.display()))
        .unwrap_or_else(|_| path.display().to_string())
        .into();
    Ok(report)
}
