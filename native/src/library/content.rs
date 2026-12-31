//! Content identity includes the engine and both ordered roles. A library key
//! remains path-based so a link and a managed copy cannot replace one another.
use super::*;
pub(super) use crate::location::managed::id;
use std::io;
pub const UNAVAILABLE: &str = "Model files unavailable. Relink the original pair in Voice Library.";
pub const CHANGED: &str = "Model files changed. Review the pair again.";
pub const FOREIGN: &str = "Cannot verify ownership of this copy. Files were kept.";

pub struct Pair {
    pub data: Value,
    pub ids: [String; 2],
    pub size: u64,
}
fn digest(v: &Value) -> String {
    hex::encode(Sha256::digest(v.to_string().as_bytes()))
}

fn stamp(f: &File) -> R<String> {
    let m = f.metadata().map_err(err)?;
    #[cfg(unix)]
    let changed = {
        use std::os::unix::fs::MetadataExt;
        (m.ctime(), m.ctime_nsec())
    };
    #[cfg(windows)]
    let changed = m.created().map_err(err)?;
    Ok(format!(
        "{}:{}:{:?}:{changed:?}",
        id(f)?,
        m.len(),
        m.modified().map_err(err)?
    ))
}
fn hash(f: &File, stamp: &str) -> R<String> {
    // The worker is long lived. Keep only signatures in memory, never weights.
    thread_local! {static CACHE:std::cell::RefCell<Vec<(String,String)>>=const{std::cell::RefCell::new(Vec::new())};}
    #[cfg(unix)]
    if let Some(sum) = CACHE.with_borrow(|list| {
        list.iter()
            .find(|(s, _)| s == stamp)
            .map(|(_, h)| h.clone())
    }) {
        return Ok(sum);
    }
    let mut writer = digest_io::IoWrapper(Sha256::new());
    let len = f.metadata().map_err(err)?.len();
    if io::copy(&mut f.take(len + 1), &mut writer).map_err(err)? != len {
        return Err(CHANGED.into());
    }
    let hash = hex::encode(writer.0.finalize());
    #[cfg(unix)]
    CACHE.with_borrow_mut(|list| {
        if list.len() >= 32 {
            list.remove(0);
        }
        list.push((stamp.into(), hash.clone()))
    });
    #[cfg(windows)]
    let _ = stamp;
    Ok(hash)
}
pub fn inspect(row: &Value) -> R<Pair> {
    let paths = pair(row)?;
    let files = check_files(row).map_err(|_| UNAVAILABLE)?;
    let engine = row["engine"].as_str().ok_or(CHANGED)?;
    let roles = [
        "onnx",
        if engine == "piper" {
            "onnx.json"
        } else {
            "bank"
        },
    ];
    let mut data = Vec::new();
    let mut size = 0;
    let ids = [id(&files[0])?, id(&files[1])?];
    if ids[0] == ids[1] {
        return Err(CHANGED.into());
    }
    for ((f, p), role) in files.iter().zip(paths).zip(roles) {
        let before = stamp(f)?;
        let len = f.metadata().map_err(err)?.len();
        let hash = hash(f, &before)?;
        if stamp(f)? != before || stamp(&file(&p)?)? != before {
            return Err(CHANGED.into());
        }
        data.push(json!({"role":role,"bytes":len,"sha256":hash}));
        size += len;
    }
    let pair_id = digest(&json!([1, engine, data]));
    Ok(Pair {
        data: json!({"version":1,"engine":engine,"files":data,"pair_id":pair_id}),
        ids,
        size,
    })
}
impl Pair {
    pub fn proof(&self, row: &Value) -> R<String> {
        Ok(digest(&json!([pair(row)?, self.data, self.ids])))
    }
    pub fn key(&self) -> &str {
        self.data["pair_id"].as_str().unwrap()
    }
    pub fn confirm(&self, row: &Value) -> R<()> {
        let fresh = inspect(row)?;
        if self.data != fresh.data || self.ids != fresh.ids {
            return Err(CHANGED.into());
        }
        Ok(())
    }
}

pub fn validate(row: &Value) -> R<Pair> {
    let measured = inspect(row)?;
    if row.get("content").is_some_and(|s| s != &measured.data) {
        return Err(CHANGED.into());
    }
    if row["origin"] == "copy" {
        super::copies::check(row, &measured)?
    }
    Ok(measured)
}

pub fn linked(row: &Value, stored: &Value) -> R<()> {
    if !stored.is_object() || pair(stored)? != pair(row)? || stored["engine"] != row["engine"] {
        return Err(UNAVAILABLE.into());
    }
    if !stored["origin"].is_null() && !stored["content"].is_object() {
        return Err(CHANGED.into());
    }
    validate(stored)?;
    Ok(())
}
