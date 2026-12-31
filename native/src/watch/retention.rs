use super::{store::LATEST, Store, QUEUE};
use serde_json::{json, Value};
use std::io::{self, ErrorKind};

pub(super) fn bound_latest(sessions: &mut serde_json::Map<String, Value>, now: i64) -> bool {
    let mut changed = false;
    let window = now.saturating_sub(86_400_000)..=now;
    sessions.retain(|_, entry| {
        let Some(fields) = entry.as_object_mut() else {
            changed = true;
            return false;
        };
        for key in ["latest", "latest_final"] {
            if let Some(row) = fields.get_mut(key).and_then(Value::as_object_mut) {
                if row.get("muted") == Some(&Value::Bool(true)) {
                    changed |= row.remove("jarvis_line").is_some();
                }
            }
            if fields.get(key).is_some_and(|v| {
                v["updated_ts_ms"]
                    .as_i64()
                    .is_none_or(|t| !window.contains(&t))
            }) {
                fields.remove(key);
                changed = true;
            }
        }
        let keep = fields.contains_key("latest") || fields.contains_key("latest_final");
        changed |= !keep;
        keep
    });
    if sessions.len() > 128 {
        let mut ordered: Vec<_> = sessions
            .iter()
            .map(|(k, v)| {
                let ts = v["latest"]["updated_ts_ms"]
                    .as_i64()
                    .or_else(|| v["latest_final"]["updated_ts_ms"].as_i64())
                    .unwrap_or(0);
                (ts, k.clone())
            })
            .collect();
        ordered.sort_unstable();
        for (_, k) in &ordered[..ordered.len() - 128] {
            sessions.remove(k);
        }
        changed = true
    }
    changed
}
impl Store {
    // Called under the runtime lock, only at watcher startup or for an adapter write.
    pub(super) fn load_for_update(&self, name: &str) -> io::Result<(Value, bool)> {
        let mut value = match self.load(name) {
            Err(e) if name == LATEST && e.kind() == ErrorKind::FileTooLarge => {
                return Ok((json!({"sessions":{}}), true));
            }
            result => result?,
        };
        let mut changed = false;
        let mut scrub = |entry: &mut Value| {
            if let Some(fields) = entry.as_object_mut() {
                changed |= fields.remove("text").is_some();
            }
        };
        match name {
            LATEST => {
                if let Some(sessions) = value.get_mut("sessions").and_then(Value::as_object_mut) {
                    for slot in sessions.values_mut() {
                        for field in ["latest", "latest_final"] {
                            if let Some(entry) = slot.get_mut(field) {
                                scrub(entry);
                            }
                        }
                    }
                }
            }
            QUEUE => {
                if let Some(jobs) = value.get_mut("jobs").and_then(Value::as_array_mut) {
                    jobs.iter_mut().for_each(scrub);
                }
            }
            _ => unreachable!("event stores only"),
        }
        if name == LATEST {
            if let Some(s) = value.get_mut("sessions").and_then(Value::as_object_mut) {
                changed |= bound_latest(s, super::now());
            }
        }
        Ok((value, changed))
    }

    pub(super) fn scrub_legacy(&self) -> io::Result<()> {
        for name in [LATEST, QUEUE] {
            let (value, changed) = self.load_for_update(name)?;
            if changed {
                self.save(name, &value)?;
            }
        }
        Ok(())
    }
}

#[test]
fn latest_retains_only_recent_bounded_sessions() {
    let mut slots = serde_json::Map::new();
    let now = 200_000_000i64;
    slots.insert(
        "old".into(),
        json!({"latest":{"updated_ts_ms":now-86_400_001}}),
    );
    slots.insert(
        "muted".into(),
        json!({"latest":{"updated_ts_ms":now,"muted":true,"jarvis_line":"private"}}),
    );
    assert!(bound_latest(&mut slots, now));
    assert!(slots["muted"]["latest"].get("jarvis_line").is_none());
    slots.remove("muted");
    slots.insert("current".into(),json!({"latest":{"updated_ts_ms":now},"latest_final":{"updated_ts_ms":1,"jarvis_line":"old"}}));
    assert!(bound_latest(&mut slots, now));
    assert_eq!(slots.len(), 1);
    assert!(slots["current"]["latest_final"].is_null());
    for i in 0..200 {
        slots.insert(i.to_string(), json!({"latest":{"updated_ts_ms":now-200+i}}));
    }
    assert!(bound_latest(&mut slots, now));
    assert_eq!(slots.len(), 128);
    assert!(slots.contains_key("current") && slots.contains_key("199") && !slots.contains_key("0"));
}
