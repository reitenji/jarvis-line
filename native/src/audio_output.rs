//! Per-playback output selection. An empty ID is the only system-default route.
use serde_json::Value;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::play_pcm;
#[cfg(target_os = "macos")]
mod macos;

pub fn devices() -> Result<Value, String> {
    #[cfg(windows)]
    return Ok(catalog(windows::devices()));
    #[cfg(target_os = "macos")]
    return macos::devices().map(|devices| {
        let mut rows = catalog(devices);
        if let Some(uid) = macos::default_uid() {
            mark_default(&mut rows, &uid);
        }
        rows
    });
    #[cfg(not(any(windows, target_os = "macos")))]
    Ok(Value::Array(Vec::new()))
}

#[cfg(any(test, windows, target_os = "macos"))]
fn catalog(outputs: impl IntoIterator<Item = (String, String)>) -> Value {
    let mut ids = std::collections::HashSet::new();
    let mut labels = std::collections::HashSet::new();
    let mut rows = Vec::new();
    for (id, name) in outputs {
        if !valid_id(&id) || !ids.insert(id.clone()) {
            continue;
        }
        let name = name.trim();
        let base = if name.is_empty() { &id } else { name };
        let mut label = base.to_owned();
        let mut n = 1;
        while !labels.insert(label.clone()) {
            n += 1;
            label = format!("{base} ({n})");
        }
        rows.push(serde_json::json!({"id":id,"name":label}));
    }
    Value::Array(rows)
}

#[cfg(any(test, target_os = "macos"))]
fn mark_default(rows: &mut Value, uid: &str) {
    if let Some(row) = rows
        .as_array_mut()
        .and_then(|items| items.iter_mut().find(|row| row["id"] == uid))
    {
        row["is_default"] = true.into();
    }
}

pub fn selected(cfg: &Value) -> Result<&str, &'static str> {
    match cfg.get("output_device") {
        None => Ok(""),
        Some(Value::String(id)) if id.is_empty() || valid_id(id) => Ok(id),
        _ => Err("invalid_output_device"),
    }
}

/// Reject disconnected outputs ahead of synthesis. The player checks the
/// endpoint again immediately before playback to cover a mid-render unplug.
pub fn available(cfg: &Value) -> Result<&str, &'static str> {
    route(cfg, devices)
}

fn route(cfg: &Value, list: impl FnOnce() -> Result<Value, String>) -> Result<&str, &'static str> {
    let id = selected(cfg)?;
    if id.is_empty()
        || list().is_ok_and(|devices| {
            devices
                .as_array()
                .is_some_and(|rows| rows.iter().any(|dev| dev["id"] == id))
        })
    {
        Ok(id)
    } else {
        Err("audio_device_unavailable")
    }
}

fn valid_id(id: &str) -> bool {
    !id.trim().is_empty() && id.len() <= 1024 && !id.chars().any(char::is_control)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn device_catalog_preserves_unique_ids_and_distinguishes_duplicate_names() {
        let devices = catalog(
            [
                ("id1", "Speaker"),
                ("id2", "Speaker"),
                ("id1", "alias"),
                ("", "System"),
                ("id3", "Kulaklık"),
            ]
            .map(|(id, name)| (id.to_owned(), name.to_owned())),
        );
        let rows = devices.as_array().unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0]["id"], "id1");
        assert_eq!(rows[1]["id"], "id2");
        assert_ne!(rows[0]["name"], rows[1]["name"]);
        assert_eq!(rows[2], json!({"id":"id3","name":"Kulaklık"}));
    }

    #[test]
    #[cfg(windows)]
    fn endpoint_match_survives_reordering_but_never_reuses_a_missing_slot() {
        let id = |index| {
            ["headset", "speakers"]
                .get(index as usize)
                .map(|s| s.to_string())
        };
        assert_eq!(windows::resolve("speakers", 2, id).unwrap(), 1);
        assert!(windows::resolve("speakers", 1, id).is_err());
        assert_eq!(
            windows::resolve("speakers", 1, |_| Some("speakers".to_owned())).unwrap(),
            0
        );
        assert!(windows::resolve("", 2, id).is_err());
    }

    #[test]
    fn missing_route_is_rejected_and_default_never_probes_devices() {
        let list = || Ok(json!([{"id":"speakers","name":"Speakers"}]));
        assert_eq!(route(&json!({}), || panic!("unexpected query")), Ok(""));
        assert_eq!(
            route(&json!({"output_device":"speakers"}), list),
            Ok("speakers")
        );
        assert_eq!(
            route(&json!({"output_device":"headset"}), list),
            Err("audio_device_unavailable")
        );
        assert_eq!(
            route(&json!({"output_device":"headset"}), || Err(
                "unavailable".into()
            )),
            Err("audio_device_unavailable")
        );
    }

    #[test]
    fn default_is_explicit_or_absent_and_invalid_ids_never_become_default() {
        assert_eq!(selected(&json!({})), Ok(""));
        assert_eq!(selected(&json!({"output_device":""})), Ok(""));
        let uid = "USB Audio:LEFT 🔈";
        assert_eq!(selected(&json!({"output_device":uid})), Ok(uid));
        for bad in [
            json!(null),
            json!(17),
            json!(" "),
            json!("bad\nuid"),
            json!("x".repeat(1025)),
        ] {
            assert!(selected(&json!({"output_device":bad})).is_err());
        }
    }
}

#[cfg(test)]
#[test]
fn default_output_follows_uid_when_display_names_are_duplicated() {
    let mut rows = catalog([("a".into(), "USB".into()), ("b".into(), "USB".into())]);
    mark_default(&mut rows, "b");
    assert_eq!(rows[1]["is_default"], true);
    assert_eq!(rows[1]["name"], "USB (2)");
    assert_ne!(rows[0]["is_default"], true);
}
