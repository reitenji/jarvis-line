//! Adapt the current macOS runtime's individual read and maintenance commands.
//! The Windows CLI provides these operations in a single request.
use super::{Command, Result, Runtime, Stdio, SystemTime, UNIX_EPOCH, Value, due, json};

/// Gate path-dependent actions on the official DMG (including macOS's
/// numbered mounts) and in Gatekeeper's temporary app relocation folder.
pub(super) fn needs_move(runtime: &std::path::Path) -> bool {
    if runtime.iter().any(|part| part == "AppTranslocation") {
        return true;
    }
    let Some(volume) = runtime
        .strip_prefix("/Volumes")
        .ok()
        .and_then(|path| path.iter().next())
        .and_then(|v| v.to_str())
    else {
        return false;
    };
    volume == "Jarvis Line"
        || volume
            .strip_prefix("Jarvis Line ")
            .is_some_and(|suffix| suffix.parse::<u32>().is_ok())
}

impl Runtime {
    pub(super) fn mac_maintenance(&self) -> Result<Value> {
        let mut report = json!({"release":null,"cleanup_ran":false});
        let config = self.json(&["setup", "inspect", "--json"], None)?;
        if config["config_exists"] != true {
            return Ok(report);
        }
        let cfg = self.json(&["config", "get"], None)?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_secs();
        if cfg["cleanup_enabled"] == true {
            let status = self.json(&["cleanup", "status", "--json"], None)?;
            if status["already_running"] == false
                && due(
                    now,
                    status["last_success_at"].as_u64().unwrap_or(0),
                    cfg["cleanup_interval_hours"].as_u64().unwrap_or(24),
                )
            {
                let done = self.json(&["cleanup", "run", "--json"], None)?;
                report["cleanup_ran"] = (done["already_running"] == false).into();
            }
        }
        if cfg["update_check_enabled"] == true
            && due(
                now,
                cfg["last_update_check_ts"].as_u64().unwrap_or(0),
                cfg["update_check_interval_hours"].as_u64().unwrap_or(24),
            )
        {
            if cfg["update_source"] != "pypi"
                && cfg["update_git_repo"]
                    .as_str()
                    .is_none_or(|r| r == "https://github.com/reitenji/jarvis-line.git")
            {
                // A public tag can appear before its signed bundle finishes building.
                self.invoke(
                    &["config", "patch"],
                    Some(&json!({"last_update_check_ts":now})),
                )?;
                report["release"] = crate::updater::check()?;
            } else {
                report["release"] = self.check_update()?;
            }
        }
        Ok(report)
    }

    pub(super) fn mac_voices(&self) -> Result<Value> {
        let cfg = self.json(&["config", "get"], None)?;
        let view = self.json(&["setup", "inspect", "--json"], None)?;
        let mut current = json!({"fallback_tts":null,"voice":"bm_george:70,bm_lewis:30",
            "lang":"en-gb","speed":1.08,"warm_tts":true,"warm_tts_text":"Ready.",
            "system_rate":200,"system_voice":null});
        let tts = &view["current"]["tts"];
        for (key, v) in current.as_object_mut().unwrap() {
            let field = match (tts.as_str(), key.as_str()) {
                (Some("macos"), "system_voice") => "macos_voice",
                (Some("macos"), "system_rate") => "macos_rate",
                _ => key,
            };
            if !cfg[field].is_null() {
                v.clone_from(&cfg[field]);
            }
        }
        let catalog = &view["ui_options"];
        let mut opts = json!({"voice":catalog["voice"],"lang":catalog["lang"],"speed":catalog["speed"],
            "warm_tts":[true,false],"warm_tts_text":catalog["warm_tts_text"],"system_rate":catalog["system_rate"]});
        let mut fallback = vec![Value::Null];
        for item in view["backend_options"].as_array().into_iter().flatten() {
            if item["ready"] == true && &item["id"] != tts {
                fallback.push(item["id"].clone());
            }
        }
        opts["fallback_tts"] = fallback.into();
        let mut voices = vec![Value::Null];
        let output = Command::new("/usr/bin/say")
            .args(["-v", "?"])
            .stdin(Stdio::null())
            .output()
            .ok()
            .filter(|out| out.status.success());
        if let Some(out) = &output {
            let listing = String::from_utf8_lossy(&out.stdout);
            voices.extend(voice_names(&listing).map(Value::from));
        }
        opts["system_voice"] = voices.into();
        let mut list = self.json(&["voice", "list", "--json"], None)?;
        let models = list["models"]
            .as_array_mut()
            .ok_or("The runtime did not return the voice inventory.")?;
        for model in models.iter_mut() {
            model["installable"] = (model["installed"] == false
                && model["detail"] == "No app-managed installation.")
                .into();
        }
        let error = output
            .is_none()
            .then_some("Could not list installed Mac voices.");
        Ok(
            json!({"tts":tts,"values":current,"options":opts,"models":models,"voice_list_error":error}),
        )
    }
}

// `say -v ?` lines end with a locale and a sample after '#'. Preserve spaces
// in names such as "Samantha (Enhanced)".
fn voice_names(listing: &str) -> impl Iterator<Item = &str> {
    listing.lines().filter_map(|line| {
        let fields = line.split_once('#')?.0.trim_end();
        let (name, _) = fields.rsplit_once(char::is_whitespace)?;
        let name = name.trim();
        (!name.is_empty()).then_some(name)
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn voice_labels_keep_spaces() {
        assert_eq!(
            super::voice_names("Samantha (Enhanced)   en_US  # Hello\nAva    en_UK # Test\n")
                .collect::<Vec<_>>(),
            ["Samantha (Enhanced)", "Ava"]
        );
    }
}
