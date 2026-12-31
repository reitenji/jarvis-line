//! User stops and one-shot update handoffs share the locked watcher state.
use jarvis_line_native::integrations::rules;
use serde_json::{json, Value};

pub(super) fn clear(s: &mut Value) -> bool {
    s["__runtime__"]
        .as_object_mut()
        .and_then(|r| r.remove("resume_update"))
        .is_some()
}

pub(super) fn pause(s: &mut Value, target: Option<&str>, now: i64) {
    clear(s);
    let runtime = &mut s["__runtime__"];
    runtime["stopped"] = true.into();
    runtime["updated_ts_ms"] = now.into();
    if let Some(version) = target {
        runtime["resume_update"] = json!({"version":version, "from":env!("CARGO_PKG_VERSION")});
    }
}

pub(super) fn pending(s: &Value, rollback: Option<&str>, now: i64) -> bool {
    let runtime = &s["__runtime__"];
    let intent = &runtime["resume_update"];
    let current = env!("CARGO_PKG_VERSION");
    runtime["stopped"] == true
        && runtime["updated_ts_ms"]
            .as_i64()
            .is_some_and(|ts| (0..=24 * 60 * 60 * 1000).contains(&now.saturating_sub(ts)))
        && match rollback {
            None => intent["version"] == current,
            Some(target) => intent["from"] == current && intent["version"] == target,
        }
}

pub(super) fn enable_manual(s: &mut Value, now: i64) {
    if !pending(s, None, now) {
        clear(s);
    }
    enable(s, now);
}

pub(super) fn enable(s: &mut Value, now: i64) {
    s["__runtime__"]["stopped"] = false.into();
    if !clear(s) {
        // Only a manual stop starts a new listening interval. Updates recover pending work.
        s["__runtime__"]["silence_before_ms"] = now.into();
    }
}

pub(super) fn listening_config(store: &super::Store, cutoff: i64) -> std::io::Result<Value> {
    let mut cfg = store.config()?;
    rules::apply_runtime_cutoff(&mut cfg, cutoff);
    Ok(cfg)
}

#[test]
fn update_is_version_bound_expires_and_manual_stop_cancels_it() {
    let mut s = json!({});
    pause(&mut s, Some("9.0.0"), 100);
    assert!(!pending(&s, None, 101));
    assert!(!pending(&s, Some("9.1.0"), 101));
    assert!(pending(&s, Some("9.0.0"), 101));
    pause(&mut s, Some(env!("CARGO_PKG_VERSION")), 100);
    assert!(!pending(&s, None, 99));
    assert!(!pending(&s, None, 86_400_101));
    assert!(pending(&s, None, 101));
    enable_manual(&mut s, 101);
    assert!(!pending(&s, None, 101));
    assert_eq!(rules::runtime_cutoff(&s), 0);
    pause(&mut s, None, 102);
    assert!(!pending(&s, None, 103));
    enable_manual(&mut s, 104);
    assert_eq!(rules::runtime_cutoff(&s), 104);
    pause(&mut s, Some(env!("CARGO_PKG_VERSION")), 105);
    enable_manual(&mut s, 106);
    assert_eq!(rules::runtime_cutoff(&s), 104);
}

#[test]
fn expired_update_is_a_new_listening_interval() {
    let mut s = json!({});
    pause(&mut s, Some(env!("CARGO_PKG_VERSION")), 100);
    enable_manual(&mut s, 86_400_101);
    assert_eq!(rules::runtime_cutoff(&s), 86_400_101);
}
