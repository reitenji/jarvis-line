//! An explicit, reviewed switch. Publish a private backup, then a runtime
//! witness, and finally the matching route. A torn pair never selects a store.
use crate::location::{space, Area, Dirs, Folder, INCOMPLETE, QUEUE, R, STATE, SWITCH, WITNESS};
#[cfg(unix)]
use crate::management::{storage, transaction::Changes};
#[cfg(windows)]
use crate::windows::io::Changes;
use jarvis_line_native::paths::settings_object;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    fs::File,
    time::{SystemTime, UNIX_EPOCH},
};

const BUSY: &str = "Stop listening, close the previous manager and empty the queue first.";
const CHANGED: &str = "Storage changed. Preview again.";
const SETTINGS: &str = "config.json";
const PROFILES: &str = "profiles.json";
const OLD_PROFILES: &str = "jarvis_line_profiles.json";
#[cfg(unix)]
const OWNER: &str = ".app-owned-settings.json";
#[cfg(windows)]
const OWNER: &str = ".jarvis-line-owned-settings.json";
const LOCKS: [&str; 3] = [
    ".jarvis_line.lock",
    ".jarvis_line_audio.lock",
    ".jarvis_line_trace.lock",
];

fn digest(v: &Value) -> String {
    hex::encode(Sha256::digest(v.to_string().as_bytes()))
}
fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

struct Review {
    proof: String,
    destinations: [Option<String>; 3],
    source: Vec<u8>,
    owner: Option<Vec<u8>>,
    reserve: u64,
    prefs: Value,
    primary: Option<String>,
    profiles: Option<Vec<u8>>,
    state: Value,
    queue: Value,
    route: Option<Value>,
}
impl Review {
    fn token(&self) -> String {
        digest(&json!([self.proof, self.destinations]))
    }
}

fn stopped(dir: &Folder) -> R<(Value, Value)> {
    let state = dir.json(STATE)?;
    if let Some(s) = &state {
        if s["__runtime__"]["stopped"] != true
            || !s["__runtime__"]["resume_update"].is_null()
            || ["__watcher__", "__audio_worker__"]
                .iter()
                .any(|&k| !s[k].is_null() && s[k] != json!({}))
            || !matches!(
                &s["__runtime__"]["silence_before_ms"],
                Value::Null | Value::Number(_)
            )
            || s["__runtime__"]["silence_before_ms"].as_i64().unwrap_or(0) < 0
        {
            return Err(BUSY.into());
        }
    }
    let queue = dir.json(QUEUE)?;
    if queue
        .as_ref()
        .is_some_and(|q| !q["jobs"].as_array().is_some_and(Vec::is_empty))
    {
        return Err(BUSY.into());
    }
    Ok((state.unwrap_or_default(), queue.unwrap_or_default()))
}
fn vacant(dir: &Folder, staged: Option<&Changes>) -> R<()> {
    for item in std::fs::read_dir(&dir.path).map_err(|e| e.to_string())? {
        let entry = item.map_err(|e| e.to_string())?;
        #[cfg(unix)]
        if staged.is_some_and(|batch| batch.staging_file(&entry.path())) {
            continue;
        }
        #[cfg(windows)]
        let _ = staged;
        let name = entry.file_name();
        if !LOCKS.iter().any(|key| *key == name) {
            return Err("Runtime destination is occupied.".into());
        }
    }
    Ok(())
}
fn stamp(dir: Option<&Folder>, name: &str) -> R<Option<String>> {
    Ok(dir.map(|d| d.stamp(name)).transpose()?.flatten())
}

fn review(dirs: &Dirs, rollback: bool, staged: Option<&Changes>) -> R<Review> {
    let route = dirs.switch()?;
    if dirs.native()? != rollback || (rollback && route.is_none()) {
        return Err("This storage operation is not available in the current layout.".into());
    }
    let old = dirs.open(Area::Legacy, false)?.ok_or(INCOMPLETE)?;
    let config = dirs.open(Area::Config, false)?;
    let runtime = dirs.open(Area::Runtime, false)?;
    let backups = dirs.open(Area::Backups, false)?;
    for d in runtime.iter().chain(backups.iter()) {
        crate::location::managed::private(d)?;
    }
    let (old_state, old_queue) = stopped(&old)?;
    let mut state = old_state;
    let mut queue = old_queue;
    if let Some(r) = &runtime {
        if route.is_none() {
            vacant(r, staged)?
        } else {
            let (s, q) = stopped(r)?;
            if rollback {
                (state, queue) = (s, q)
            }
        }
    }
    let (prefs, path) = dirs.settings()?;
    crate::update_settings::validate_repo_setting(&prefs)?;
    let path = path.ok_or("No settings to migrate.")?;
    let primary = stamp(config.as_ref(), SETTINGS)?;
    let source = if path == dirs.layout.settings() {
        config.as_ref().ok_or(CHANGED)?.read(SETTINGS)?
    } else {
        if path.parent() != Some(old.path.as_path()) || primary.is_some() {
            return Err(CHANGED.into());
        }
        old.read(path.file_name().and_then(|s| s.to_str()).ok_or(CHANGED)?)?
    }
    .ok_or(CHANGED)?;
    if settings_object(&source)? != prefs {
        return Err(CHANGED.into());
    }
    #[cfg(unix)]
    let (current, current_profiles) = config
        .as_ref()
        .map(|d| storage::checked_snapshot(&d.dir, PROFILES))
        .transpose()?
        .unwrap_or_default();
    #[cfg(windows)]
    let (current, current_profiles) = (
        config
            .as_ref()
            .map(|d| d.read(PROFILES))
            .transpose()?
            .flatten(),
        stamp(config.as_ref(), PROFILES)?,
    );
    let profiles = if route.is_none() {
        #[cfg(unix)]
        let alias = match old.dir.link(OLD_PROFILES)? {
            None => false,
            Some(target) if target == dirs.layout.config.join(PROFILES) && current.is_some() => {
                true
            }
            _ => return Err("Invalid legacy profile link.".into()),
        };
        #[cfg(windows)]
        let alias = false;
        if alias {
            None
        } else {
            old.read(OLD_PROFILES)?
        }
    } else {
        None
    };
    if current.is_some() && profiles.is_some() {
        return Err("Conflicting profile snapshots. Review both files before continuing.".into());
    }
    if let Some(b) = current.as_deref().or(profiles.as_deref()) {
        if !settings_object(b)?
            .as_object()
            .unwrap()
            .values()
            .all(Value::is_object)
        {
            return Err("Invalid profile snapshots".into());
        }
    }
    let old_names = [
        "jarvis_line_config.json",
        "kokoro_tts_config.json",
        OLD_PROFILES,
        STATE,
        QUEUE,
    ];
    let old_ids = old_names
        .iter()
        .map(|n| old.old_stamp(n))
        .collect::<R<Vec<_>>>()?;
    let conf = config.as_ref();
    let rt = runtime.as_ref();
    let proof = digest(&json!([
        rollback,
        route,
        old.id()?,
        old_ids,
        primary,
        current_profiles,
        stamp(conf, OWNER)?,
        stamp(conf, SWITCH)?,
        stamp(rt, WITNESS)?,
        stamp(rt, STATE)?,
        stamp(rt, QUEUE)?,
        digest(&prefs),
        digest(&state),
        digest(&queue),
        profiles.as_ref().map(|b| hex::encode(Sha256::digest(b))),
        dirs.layout.settings(),
        dirs.layout.runtime,
        dirs.layout.backups()
    ]));
    let owner = conf.map(|d| d.read(OWNER)).transpose()?.flatten();
    let reserve = source.len() as u64
        + serde_json::to_vec_pretty(&prefs)
            .map_err(|_| CHANGED)?
            .len() as u64
        + profiles.as_ref().map_or(0, |b| b.len() as u64)
        + owner.as_ref().map_or(0, |b| 2 * b.len() as u64);
    Ok(Review {
        proof,
        destinations: [
            conf.map(Folder::id).transpose()?,
            rt.map(Folder::id).transpose()?,
            backups.as_ref().map(Folder::id).transpose()?,
        ],
        source,
        owner,
        reserve,
        prefs,
        primary,
        profiles,
        state,
        queue,
        route,
    })
}

fn stage(batch: &mut Changes, dir: &Folder, name: &str, bytes: &[u8], replace: bool) -> R<()> {
    #[cfg(unix)]
    batch.write(
        &dir.dir,
        name,
        if replace { dir.stamp(name)? } else { None },
        bytes,
    )?;
    #[cfg(windows)]
    batch.write(
        &dir.path.join(name),
        if replace { dir.read(name)? } else { None }.as_deref(),
        bytes,
    )?;
    Ok(())
}

fn guard(old: &Folder, config: &Folder, runtime: &Folder) -> R<Vec<File>> {
    let mut held = vec![];
    #[cfg(unix)]
    config.dir.0.try_lock().map_err(|_| BUSY)?;
    #[cfg(windows)]
    for dir in [old, config] {
        held.push(dir.lock(".jarvis-line-management.lock")?);
        held.push(dir.lock(".jarvis-line-profiles.lock")?);
    }
    for dir in [old, runtime] {
        for name in LOCKS {
            held.push(dir.lock(name)?);
        }
        for name in [".jarvis_line_watcher.owner", ".jarvis_line_worker.owner"] {
            if dir.exists(name)? {
                held.push(dir.lock(name)?);
            }
        }
    }
    Ok(held)
}

fn apply(
    dirs: &Dirs,
    rollback: bool,
    approved: &Review,
    verify: impl FnOnce() -> R<()>,
) -> R<Value> {
    let token = approved.token();
    let old = dirs.open(Area::Legacy, false)?.ok_or(CHANGED)?;
    let config = dirs.ensure(Area::Config)?;
    let runtime = dirs.ensure(Area::Runtime)?;
    let _locks = guard(&old, &config, &runtime)?;
    let backups = dirs.ensure(Area::Backups)?;
    let mut r = review(dirs, rollback, None)?;
    // Only folders missing at preview may gain an identity while taking the locks.
    let targets = [Some(config.id()?), Some(runtime.id()?), Some(backups.id()?)];
    if r.proof != approved.proof
        || r.destinations != targets
        || approved
            .destinations
            .iter()
            .zip(&targets)
            .any(|(old, new)| old.is_some() && old != new)
    {
        return Err(CHANGED.into());
    }
    let locked = r.token();
    for d in [&config, &backups, &runtime, &old] {
        space(&d.path, r.reserve)?;
    }
    let now = now();
    let backup = format!("settings-{now}-{}.bak", &token[..16]);
    let mut batch = Changes::default();
    stage(&mut batch, &backups, &backup, &r.source, false)?;
    let owner_backup = format!("{backup}.owner.bak");
    if let Some(marker) = &r.owner {
        stage(&mut batch, &backups, &owner_backup, marker, false)?;
    }
    let next = json!({"version":1,"mode":if rollback{"legacy"}else{"native"},
        "phase":"complete","proof":token,"settings":config.id()?,"runtime":runtime.id()?,
        "legacy":old.id()?,"idle":if rollback{runtime.generation()?}else{old.generation()?},"previous":r.route.as_ref().map(|v|&v["proof"]),
        "backup":backup,"sha256":hex::encode(Sha256::digest(&r.source))});
    let route = serde_json::to_vec(&next).map_err(|e| e.to_string())?;
    stage(&mut batch, &runtime, WITNESS, &route, r.route.is_some())?;
    if let Some(profiles) = &r.profiles {
        stage(&mut batch, &config, PROFILES, profiles, false)?
    }
    for key in ["speech_enabled", "cleanup_enabled", "update_check_enabled"] {
        r.prefs[key] = false.into();
    }
    #[cfg(unix)]
    storage::stage_transition(&mut batch, &config.dir, r.primary, &r.prefs)?;
    #[cfg(windows)]
    let tracked = if r.primary.is_some() {
        crate::windows::uninstall_data::settings_owner(
            &dirs.store()?,
            Some(&dirs.layout.settings()),
        )?
    } else {
        None
    };
    #[cfg(windows)]
    {
        if config.stamp(SETTINGS)? != r.primary {
            return Err(CHANGED.into());
        }
        stage(
            &mut batch,
            &config,
            SETTINGS,
            &crate::windows::io::bytes(&r.prefs),
            r.primary.is_some(),
        )?;
    }
    let dest = if rollback { &old } else { &runtime };
    let cutoff = r.state["__runtime__"]["silence_before_ms"]
        .as_i64()
        .unwrap_or(0)
        .max(
            dest.json(STATE)?.unwrap_or_default()["__runtime__"]["silence_before_ms"]
                .as_i64()
                .unwrap_or(0),
        )
        .max(now);
    let silent =
        json!({"__runtime__":{"stopped":true,"silence_before_ms":cutoff,"updated_ts_ms":now}});
    #[cfg(windows)]
    use crate::windows::runtime::jobs::recent_claims;
    #[cfg(unix)]
    use crate::worker::jobs::recent_claims;
    let claims: Vec<_> = recent_claims(&r.queue, now).collect();
    let empty = json!({"jobs":[],"recent_claims":claims});
    stage(
        &mut batch,
        dest,
        STATE,
        silent.to_string().as_bytes(),
        r.route.is_some(),
    )?;
    stage(
        &mut batch,
        dest,
        QUEUE,
        empty.to_string().as_bytes(),
        r.route.is_some(),
    )?;
    stage(&mut batch, &config, SWITCH, &route, r.route.is_some())?;
    if review(dirs, rollback, Some(&batch))?.token() != locked {
        return Err(CHANGED.into());
    }
    batch.commit_with(|| {
        if dirs.switch()?.as_ref() != Some(&next)
            || settings_object(&config.read(SETTINGS)?.ok_or(CHANGED)?)? != r.prefs
            || Some(backups.id()?) != targets[2]
            || backups.read(&backup)?.as_ref() != Some(&r.source)
            || backups.read(&owner_backup)? != r.owner
            || (r.profiles.is_some() && config.read(PROFILES)? != r.profiles)
            || dest.json(STATE)?.as_ref() != Some(&silent)
            || dest.json(QUEUE)?.as_ref() != Some(&empty)
        {
            return Err(CHANGED.into());
        }
        verify()?;
        #[cfg(windows)]
        if let Some(owner) = tracked {
            crate::windows::uninstall_data::record_settings(
                &dirs.store()?,
                owner,
                &crate::windows::io::bytes(&r.prefs),
                None,
            )?;
        }
        Ok(())
    })?;
    Ok(json!({"applied":true,"backup":backup,"muted":true,"stopped":true,"mode":next["mode"]}))
}
#[cfg(all(test, windows))]
pub(crate) fn migrate_fixture(dirs: &Dirs) -> R<Value> {
    apply(dirs, false, &review(dirs, false, None)?, || Ok(()))
}

pub fn run(rollback: bool, args: &[OsString]) -> R<()> {
    let dirs = Dirs::current()?;
    let reviewed = review(&dirs, rollback, None)?;
    let result = match args {
        [flag] if flag == "--preview" => json!({"applied":false,"proof":reviewed.token(),
            "mode":if rollback{"legacy"}else{"native"},"muted":true,"stopped":true,
            "required_bytes":crate::location::required_bytes(reviewed.reserve),
            "settings_bytes":reviewed.source.len(),"profile_snapshots":reviewed.profiles.is_some()}),
        [flag, token] if flag == "--apply" && token.to_str() == Some(&reviewed.token()) => {
            apply(&dirs, rollback, &reviewed, || Ok(()))?
        }
        _ => return Err("Preview the current storage first, then apply its exact proof.".into()),
    };
    println!("{result}");
    Ok(())
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn failed_commit_restores_both_routes_and_exact_config_identity() {
        let root = tempfile::tempdir().unwrap();
        let d = Dirs::at(root.path());
        let old = d.ensure(Area::Legacy).unwrap();
        fs::write(old.path.join(STATE), br#"{"__runtime__":{"stopped":true}}"#).unwrap();
        fs::write(old.path.join(QUEUE), br#"{"jobs":[]}"#).unwrap();
        storage::save(
            &d.home,
            &json!({"tts":"system","speech_enabled":true}),
            None,
            false,
        )
        .unwrap();
        let config = d.ensure(Area::Config).unwrap();
        let before = || {
            [
                config.stamp(SETTINGS).unwrap(),
                config.stamp(OWNER).unwrap(),
                config.stamp(SWITCH).unwrap(),
                old.stamp(STATE).unwrap(),
                old.stamp(QUEUE).unwrap(),
            ]
        };
        for rollback in [false, true] {
            let approved = review(&d, rollback, None).unwrap();
            let state = before();
            let lock = config.dir.0.try_clone().unwrap();
            lock.try_lock().unwrap();
            assert!(apply(&d, rollback, &approved, || Ok(())).is_err());
            assert_eq!(state, before());
            lock.unlock().unwrap();
            let failed = apply(&d, rollback, &approved, || {
                Err("simulated verification failure".into())
            });
            assert_eq!(failed.unwrap_err(), "simulated verification failure");
            assert_eq!(state, before());
            assert_eq!(d.native().unwrap(), rollback);
            assert_eq!(
                storage::read(&d.home, false).unwrap().0["speech_enabled"],
                true
            );
            apply(&d, rollback, &approved, || Ok(())).unwrap();
            assert_eq!(d.native().unwrap(), !rollback);
            assert_eq!(
                storage::read(&d.home, false).unwrap().0["speech_enabled"],
                false
            );
            storage::save(&d.home, &json!({"speech_enabled":true}), None, false).unwrap();
        }
    }
}
