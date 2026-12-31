//! Only first-party pairs under Voices/Custom are mutable. Never derive a
//! removal path from a UI request or use a recursive directory deletion.
use super::{
    content::{Pair, CHANGED, FOREIGN},
    *,
};
use crate::location::managed::{create, discard, file_id, private};
use crate::location::{space, Area, Dirs, Folder};
#[cfg(unix)]
use crate::voice_setup::disk;
use std::io::{self, Write};

const RECEIPT: &str = "manifest.json";
const MARK: &str = ".owner";
const LOCK: &str = ".catalog.lock";

fn unique() -> String {
    #[cfg(unix)]
    return crate::management::fs::Dir::temp();
    #[cfg(windows)]
    return format!(
        ".voice-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    );
}
pub(super) fn parent(make: bool) -> R<Folder> {
    let dirs = Dirs::current()?;
    #[cfg(unix)]
    if make {
        let support = disk::support(true).map_err(err)?;
        crate::voice_setup::assets::voices(&support, true).map_err(err)?;
    }
    let voices = dirs.open(Area::Voices, make)?.ok_or(FOREIGN)?;
    let (dir, created) = voices.child("Custom", make)?;
    private(&dir)?;
    let label = format!("custom:1:{}:{}", voices.id()?, dir.id()?);
    if created {
        let mut mark = create(&dir, MARK)?;
        mark.write_all(label.as_bytes())
            .and_then(|_| mark.sync_all())
            .map_err(err)?;
        dir.sync()?;
        voices.sync()?;
    }
    if dir.read(MARK)?.as_deref() != Some(label.as_bytes()) {
        return Err(FOREIGN.into());
    }
    Ok(dir)
}
fn names(engine: &str) -> [&'static str; 2] {
    [
        "model.onnx",
        if engine == "piper" {
            "model.onnx.json"
        } else {
            "voices.bin"
        },
    ]
}
fn paths(dir: &Path, engine: &str) -> [PathBuf; 2] {
    names(engine).map(|name| dir.join(name))
}
fn descriptor_for(dir: &Path, source: &Value) -> Value {
    let engine = source["engine"].as_str().unwrap();
    let p = paths(dir, engine);
    let mut row = descriptor(engine, &p);
    row["id"] = key(&p).into();
    row["profile"] = source["profile"].clone();
    row["managed"] = false.into();
    row
}
fn manifest(d: &Folder, info: &Pair) -> R<Value> {
    Ok(json!({"version":1,"directory":d.id()?,"ids":info.ids,"content":info.data}))
}
fn verify_folder(dir: &Folder, engine: &str, info: &Pair, owner: &Value) -> R<()> {
    private(dir)?;
    for (name, id) in names(engine).iter().zip(&info.ids) {
        if file_id(dir, name)? != *id {
            return Err(FOREIGN.into());
        }
    }
    if owner["directory"] != dir.id()?
        || owner["manifest"] != file_id(dir, RECEIPT)?
        || dir.json(RECEIPT)? != Some(manifest(dir, info)?)
        || std::fs::read_dir(&dir.path).map_err(err)?.count() != 3
    {
        return Err(FOREIGN.into());
    }
    Ok(())
}
pub fn check(row: &Value, info: &Pair) -> R<()> {
    let engine = row["engine"].as_str().ok_or(FOREIGN)?;
    let root = parent(false)?;
    let (d, _) = root.child(info.key(), false)?;
    if pair(row)? != paths(&d.path, engine) {
        return Err(FOREIGN.into());
    }
    verify_folder(&d, engine, info, &row["owner"])
}

pub fn copy(
    source: &Value,
    expected: &Pair,
    probe: Probe,
    cfg: &Value,
    before: &Value,
) -> R<Value> {
    let root = parent(true)?;
    let _lock = root.lock(LOCK)?;
    let dest = expected.key();
    let mut row = descriptor_for(&root.path.join(dest), source);
    let uid = row["id"].as_str().unwrap().to_owned();
    let item = &before["voice_library"][&uid];
    if root.exists(dest)? {
        if item["origin"] != "copy"
            || item["content"] != expected.data
            || pair(item)? != pair(&row)?
        {
            return Err(FOREIGN.into());
        }
        content::validate(item)?;
        expected.confirm(source)?;
        if raw_config()? != *before {
            return Err(CHANGED.into());
        }
        return Ok(json!({"id":uid,"duplicate":true,"message":"This pair is already copied."}));
    }
    if !item.is_null() {
        return Err(FOREIGN.into());
    }
    space(
        &root.path,
        expected.size + 2 * before.to_string().len() as u64,
    )?;
    let tmp = unique();
    let (stage, true) = root.child(&tmp, true)? else {
        return Err(FOREIGN.into());
    };
    let identity = stage.id()?;
    let mut owned = Vec::new();
    let mut published = false;
    let result = (|| {
        private(&stage)?;
        let engine = source["engine"].as_str().unwrap();
        for (i, (f, n)) in check_files(source)?
            .into_iter()
            .zip(names(engine))
            .enumerate()
        {
            if content::id(&f)? != expected.ids[i] {
                return Err(CHANGED.into());
            }
            let mut out = create(&stage, n)?;
            owned.push((n, content::id(&out)?));
            let limit = expected.data["files"][i]["bytes"].as_u64().ok_or(CHANGED)?;
            if io::copy(&mut f.take(limit + 1), &mut out).map_err(err)? != limit {
                return Err(CHANGED.into());
            }
            out.sync_all().map_err(err)?;
        }
        let staged = descriptor_for(&stage.path, source);
        let info = content::inspect(&staged)?;
        if info.data != expected.data {
            return Err(CHANGED.into());
        }
        probe(&staged, &prepare(&staged, &staged["profile"])?, cfg, None)?;
        info.confirm(&staged)?;
        expected.confirm(source)?;
        let mut record = create(&stage, RECEIPT)?;
        let receipt = content::id(&record)?;
        owned.push((RECEIPT, receipt.clone()));
        record
            .write_all(manifest(&stage, &info)?.to_string().as_bytes())
            .and_then(|_| record.sync_all())
            .map_err(err)?;
        drop(record);
        stage.sync()?;
        row["origin"] = "copy".into();
        row["owner"] = json!({"directory":identity,"manifest":receipt});
        row["content"] = info.data.clone();
        row["title"] = source["title"].clone();
        row["language"] = source["language"].clone();
        let mut after = before.clone();
        remember(&mut after, &row)?;
        verify_folder(&stage, engine, &info, &row["owner"])?;
        if raw_config()? != *before {
            return Err(CHANGED.into());
        }
        drop(stage);
        root.rename_child(&tmp, dest)?;
        published = true;
        root.sync()?;
        content::validate(&row)?;
        save(before, &after)?;
        Ok(
            json!({"id":uid,"duplicate":false,"message":"Model copied. Your active voice is unchanged."}),
        )
    })();
    if result.is_err() {
        if published && raw_config().as_ref() != Ok(before) {
            return Err(
                "Settings changed during publication. Kept the private copy for review.".into(),
            );
        }
        discard(
            &root,
            if published { dest } else { &tmp },
            &identity,
            &owned,
        )?;
    }
    result
}

pub fn remove(row: &Value, before: &Value, after: &Value) -> R<()> {
    let root = parent(false)?;
    let _lock = root.lock(LOCK)?;
    let info = content::validate(row)?;
    let name = info.key();
    let retired = unique();
    let engine = row["engine"].as_str().ok_or(FOREIGN)?;
    let owner = &row["owner"];
    let mut owned = names(engine)
        .into_iter()
        .zip(info.ids.clone())
        .collect::<Vec<_>>();
    owned.push((
        RECEIPT,
        owner["manifest"].as_str().ok_or(FOREIGN)?.to_owned(),
    ));
    let identity = owner["directory"].as_str().ok_or(FOREIGN)?;
    if raw_config()? != *before {
        return Err(CHANGED.into());
    }
    root.rename_child(name, &retired)?;
    let result = (|| {
        let (dir, _) = root.child(&retired, false)?;
        let copy = content::inspect(&descriptor_for(&dir.path, row))?;
        if copy.data != info.data {
            return Err(CHANGED.into());
        }
        verify_folder(&dir, engine, &copy, owner)?;
        root.sync()?;
        save(before, after)
    })();
    if let Err(e) = result {
        root.rename_child(&retired, name)?;
        root.sync()?;
        return Err(e);
    }
    discard(&root, &retired, identity, &owned)
}
