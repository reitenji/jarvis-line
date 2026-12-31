//! Optional desktop maintenance. Direct CLI requests and separate installed /
//! portable managers share a per-profile clock and lock, independent of UI work.
use super::*;
use crate::windows::store::Paths;
use std::time::Duration;

struct Job {
    attempted: u64,
    succeeded: u64,
    failures: u32,
}

impl Job {
    fn read(v: &Value) -> Self {
        Self {
            attempted: v["attempted"].as_u64().unwrap_or(0),
            succeeded: v["succeeded"].as_u64().unwrap_or(0),
            failures: v["failures"].as_u64().unwrap_or(0).min(u32::MAX as u64) as u32,
        }
    }
    fn json(&self) -> Value {
        json!({"attempted":self.attempted,"succeeded":self.succeeded,"failures":self.failures})
    }
    fn due(&self, now: u64, hours: u64) -> bool {
        fn elapsed(now: u64, then: u64, seconds: u64) -> bool {
            then == 0 || now < then || now - then >= seconds
        }
        let retry = 300_u64 << self.failures.saturating_sub(1).min(4);
        elapsed(now, self.succeeded, hours.saturating_mul(3600))
            && elapsed(now, self.attempted, retry)
    }
    fn record(&mut self, now: u64, success: bool) {
        self.attempted = now;
        if success {
            self.succeeded = now;
            self.failures = 0;
        } else {
            self.failures = self.failures.saturating_add(1);
        }
    }
}

struct Schedule {
    update: Job,
    cleanup: Job,
    latest: Option<String>,
}

fn now() -> u64 {
    (files::now_ms() / 1000).max(0) as u64
}
fn perform(
    p: &Paths,
    manual: bool,
    now: u64,
    check: impl FnOnce() -> Result<String>,
    clean: impl FnOnce(&Path) -> Result<()>,
) -> Result<Value> {
    let (raw, path) = p.raw().map_err(io::Error::other)?;
    let idle = || json!({"release":Value::Null,"cleanup_ran":false});
    // An explicitly requested update check also works before setup; keep it read-only.
    if path.is_none() {
        return if manual {
            Ok(json!({"release":update::status(&check()?), "cleanup_ran":false}))
        } else {
            Ok(idle())
        };
    }
    let update_on = manual || raw["update_check_enabled"] != false;
    let cleanup_on = !manual && raw["cleanup_enabled"] != false;
    if !update_on && !cleanup_on {
        return Ok(idle());
    }
    let dir = p.runtime().map_err(io::Error::other)?;
    let _guard = managed::guard(&dir, true)
        .map_err(io::Error::other)?
        .ok_or_else(|| io::Error::other("Profile disappeared"))?;
    // A manual check can wait for the bounded eight-second release request.
    let lock = managed::lock_for(
        &dir.join(".jarvis_line_maintenance.lock"),
        if manual {
            Duration::from_secs(15)
        } else {
            Duration::ZERO
        },
    );
    let _lock = match lock {
        Ok(lock) => lock,
        Err(_) if !manual => return Ok(idle()),
        Err(e) => return Err(io::Error::other(e)),
    };
    let file = dir.join(".jarvis_line_maintenance.json");
    let old = managed::read(&file).map_err(io::Error::other)?;
    let saved = old
        .as_deref()
        .map(managed::obj)
        .transpose()
        .map_err(io::Error::other)?
        .unwrap_or_default();
    let mut state = Schedule {
        update: Job::read(&saved["update"]),
        cleanup: Job::read(&saved["cleanup"]),
        latest: saved["latest"].as_str().map(str::to_owned),
    };
    let mut changed = false;
    let mut cleanup_ran = false;
    if cleanup_on {
        // A manual cleanup already satisfies this interval.
        let completed = managed::read(&dir.join(".jarvis_line_cleanup_state.json"))
            .map_err(io::Error::other)?;
        let manual_success = completed
            .as_deref()
            .map(serde_json::from_slice::<Value>)
            .transpose()?
            .and_then(|v| v["last_success_ts"].as_u64())
            .unwrap_or(0);
        state.cleanup.succeeded = state.cleanup.succeeded.max(manual_success);
        let hours = raw["cleanup_interval_hours"]
            .as_u64()
            .filter(|n| matches!(n, 24 | 168))
            .unwrap_or(24);
        if state.cleanup.due(now, hours) {
            cleanup_ran = clean(&dir).is_ok();
            state.cleanup.record(now, cleanup_ran);
            changed = true;
        }
    }
    let mut check_failed = false;
    if update_on {
        let last = raw["last_update_check_ts"].as_u64().unwrap_or(0);
        state.update.succeeded = state.update.succeeded.max(last);
        let hours = raw["update_check_interval_hours"]
            .as_u64()
            .filter(|n| *n > 0)
            .unwrap_or(24);
        let just_checked = state.latest.is_some()
            && state.update.succeeded > 0
            && now
                .checked_sub(state.update.succeeded)
                .is_some_and(|elapsed| elapsed < 10);
        if (manual && !just_checked) || (!manual && state.update.due(now, hours)) {
            match check() {
                Ok(tag) if update::status(&tag).is_some() => state.latest = Some(tag),
                _ => check_failed = true,
            }
            state.update.record(now, !check_failed);
            changed = true;
        }
    }
    if changed {
        let bytes = managed::bytes(
            &json!({"update":state.update.json(),"cleanup":state.cleanup.json(),"latest":state.latest}),
        );
        managed::publish(&file, old.as_deref(), &bytes).map_err(io::Error::other)?;
    }
    if manual && check_failed {
        return Err(io::Error::other("Release unavailable"));
    }
    let release = state.latest.as_deref().and_then(update::status);
    Ok(json!({"release":release,"checked_at":state.update.succeeded,"cleanup_ran":cleanup_ran}))
}

pub(super) fn manual() -> Result<Value> {
    let p = Paths::load().map_err(io::Error::other)?;
    let result = perform(&p, true, now(), update::release, |_| Ok(()))?;
    result
        .get("release")
        .filter(|v| v.is_object())
        .cloned()
        .ok_or_else(|| io::Error::other("Release unavailable"))
}
pub(super) fn tick() -> Result<u8> {
    let p = Paths::load().map_err(io::Error::other)?;
    let result = perform(&p, false, now(), update::release, |dir| {
        let v = cleanup::sweep(dir, &p.logs().map_err(io::Error::other)?, true)?;
        if v["already_running"] == true || v["error_count"] != 0 {
            return Err(io::Error::other("Cleanup unavailable"));
        }
        Ok(())
    })?;
    println!("{result}");
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn profile_consent_intervals_manual_checks_and_offline_retries_survive_restarts() {
        let tmp = tempfile::tempdir().unwrap();
        let p = Paths {
            home: tmp.path().join("home"),
            local: tmp.path().join("local"),
        };
        let checks = Cell::new(0);
        let sweeps = Cell::new(0);
        let offline = Cell::new(false);
        let tick = |manual, clock| {
            perform(
                &p,
                manual,
                clock,
                || {
                    checks.set(checks.get() + 1);
                    if offline.get() {
                        Err(io::Error::other("offline"))
                    } else {
                        Ok("42.0.0".into())
                    }
                },
                |_| {
                    sweeps.set(sweeps.get() + 1);
                    Ok(())
                },
            )
            .unwrap()
        };
        assert!(tick(false, 1000)["release"].is_null());
        assert!(!p.hooks().exists());
        std::fs::create_dir_all(p.settings_dir()).unwrap();
        let cfg = |v: Value| std::fs::write(p.primary(), v.to_string()).unwrap();
        cfg(json!({"update_check_enabled":false,"cleanup_enabled":false}));
        tick(false, 1000);
        assert_eq!((checks.get(), sweeps.get()), (0, 0));
        assert_eq!(std::fs::read_dir(p.settings_dir()).unwrap().count(), 1);
        cfg(json!({"update_check_interval_hours":1,"cleanup_interval_hours":168}));
        assert_eq!(tick(false, 1000)["release"]["available"], true);
        assert_eq!(tick(true, 1002)["release"]["latest"], "42.0.0");
        tick(false, 4599);
        assert_eq!((checks.get(), sweeps.get()), (1, 1));
        offline.set(true);
        tick(false, 4600);
        tick(false, 4899);
        assert_eq!(checks.get(), 2);
        tick(false, 4900);
        tick(false, 5499);
        assert_eq!(checks.get(), 3);
        offline.set(false);
        tick(true, 5500);
        tick(false, 9000);
        assert_eq!((checks.get(), sweeps.get()), (4, 1));
        std::fs::write(
            p.runtime().unwrap().join(".jarvis_line_cleanup_state.json"),
            br#"{"last_success_ts":605500}"#,
        )
        .unwrap();
        tick(false, 606000);
        assert_eq!(sweeps.get(), 1);
    }

    #[test]
    fn other_manager_cannot_start_the_same_background_job() {
        let tmp = tempfile::tempdir().unwrap();
        let p = Paths {
            home: tmp.path().join("home"),
            local: tmp.path().join("local"),
        };
        std::fs::create_dir_all(p.settings_dir()).unwrap();
        std::fs::write(p.primary(), b"{}").unwrap();
        std::fs::create_dir_all(p.runtime().unwrap()).unwrap();
        let _held =
            managed::lock(&p.runtime().unwrap().join(".jarvis_line_maintenance.lock")).unwrap();
        let idle = perform(
            &p,
            false,
            5000,
            || panic!("a second manager checked"),
            |_| panic!("a second manager swept"),
        )
        .unwrap();
        assert!(idle["release"].is_null());
        assert!(!p
            .runtime()
            .unwrap()
            .join(".jarvis_line_maintenance.json")
            .exists());
    }
}
