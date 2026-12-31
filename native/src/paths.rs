//! Platform defaults only. Looking up a path never opens or creates it.
//! Filesystem operations keep their platform-specific no-follow and ownership checks.
use std::path::{Path, PathBuf};

pub const WRITE_PREFIX: &str = ".jl-write-";
pub fn runtime_write(name: &str) -> bool {
    name.strip_prefix(WRITE_PREFIX)
        .and_then(|s| s.strip_suffix(".tmp"))
        .is_some_and(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_alphanumeric()))
}

#[derive(Debug, Clone)]
pub struct Layout {
    pub config: PathBuf,
    pub data: PathBuf,
    pub runtime: PathBuf,
    pub logs: PathBuf,
    pub cache: PathBuf,
}

impl Layout {
    #[cfg(target_os = "macos")]
    pub fn for_home(home: &Path) -> Self {
        let data = home.join("Library/Application Support/Jarvis Line");
        Self {
            config: data.clone(),
            runtime: data.join("Runtime"),
            logs: home.join("Library/Logs/Jarvis Line"),
            cache: home.join("Library/Caches/Jarvis Line"),
            data,
        }
    }

    #[cfg(target_os = "linux")]
    pub fn for_home(home: &Path) -> Self {
        use crate::linux_paths::Base;
        let state = Base::State.path(home).join("jarvis-line");
        Self {
            config: crate::linux_paths::config_dir(home),
            data: crate::linux_paths::data_dir(home),
            runtime: state.join("Runtime"),
            logs: state.join("Logs"),
            cache: Base::Cache.path(home).join("jarvis-line"),
        }
    }

    #[cfg(any(windows, test))]
    pub fn for_local_app_data(local: &Path) -> Self {
        let data = local.join("Jarvis Line");
        Self {
            config: data.clone(),
            runtime: data.join("Runtime"),
            logs: data.join("Logs"),
            cache: data.join("Cache"),
            data,
        }
    }

    pub fn current() -> Result<Self, String> {
        #[cfg(windows)]
        return Ok(Self::for_local_app_data(
            &crate::voices::windows_known_folder(true)?,
        ));
        #[cfg(unix)]
        {
            let home = std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .ok_or("HOME must be absolute")?;
            Ok(Self::for_home(&home))
        }
    }

    pub fn voices(&self) -> PathBuf {
        self.data.join("Voices")
    }
    pub fn backups(&self) -> PathBuf {
        self.data.join("Backups")
    }
    pub fn settings(&self) -> PathBuf {
        self.config.join("config.json")
    }

    pub fn describe(&self) -> serde_json::Value {
        serde_json::json!({"version":1, "config":self.settings(), "voices":self.voices(),
            "backups":self.backups(), "runtime":self.runtime, "cache":self.cache, "logs":self.logs})
    }
}

/// Parsing as a Value alone silently accepts duplicate keys, even escaped aliases.
pub fn settings_object(raw: &[u8]) -> Result<serde_json::Value, String> {
    use serde_json::Value;
    fn keys(v: &Value) -> usize {
        match v {
            Value::Object(m) => m.len() + m.values().map(keys).sum::<usize>(),
            Value::Array(a) => a.iter().map(keys).sum(),
            _ => 0,
        }
    }
    let raw = raw.strip_prefix(b"\xef\xbb\xbf").unwrap_or(raw);
    let v: Value = serde_json::from_slice(raw).map_err(|_| "Invalid settings JSON")?;
    let (mut quoted, mut escape, mut colons) = (false, false, 0);
    for b in raw {
        if escape {
            escape = false;
        } else if *b == b'\\' {
            escape = true;
        } else if *b == b'"' {
            quoted = !quoted;
        } else if !quoted && *b == b':' {
            colons += 1;
        }
    }
    if !v.is_object() || colons != keys(&v) {
        return Err("Expected a settings object without duplicate keys".into());
    }
    Ok(v)
}

#[test]
fn windows_data_is_outside_the_installed_program_and_uses_one_root() {
    let local = Path::new("LocalAppData");
    let layout = Layout::for_local_app_data(local);
    assert_eq!(layout.settings(), local.join("Jarvis Line/config.json"));
    assert_eq!(layout.voices(), local.join("Jarvis Line/Voices"));
    assert_eq!(layout.runtime, local.join("Jarvis Line/Runtime"));
    assert!(!layout.data.starts_with(local.join("Programs")));
}
