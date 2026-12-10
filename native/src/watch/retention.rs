use super::{store::LATEST, Store, QUEUE};
use serde_json::{json, Value};
use std::io::{self, ErrorKind};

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
