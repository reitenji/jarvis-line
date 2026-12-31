use super::io::{self, R};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub struct Paths {
    pub home: PathBuf,
    pub local: PathBuf,
}
impl Paths {
    pub fn load() -> R<Self> {
        Ok(Self {
            home: io::known(false)?,
            local: io::known(true)?,
        })
    }
    pub fn codex(&self) -> PathBuf {
        self.home.join(".codex")
    }
    pub fn hooks(&self) -> PathBuf {
        self.codex().join("hooks")
    }
    pub fn dirs(&self) -> crate::location::Dirs {
        crate::location::Dirs {
            home: self.home.clone(),
            layout: jarvis_line_native::paths::Layout::for_local_app_data(&self.local),
        }
    }
    pub fn runtime(&self) -> R<PathBuf> {
        let dirs = self.dirs();
        Ok(dirs.path(dirs.active(crate::location::Area::Runtime)?))
    }
    pub fn logs(&self) -> R<PathBuf> {
        let dirs = self.dirs();
        Ok(dirs.path(dirs.active(crate::location::Area::Logs)?))
    }
    pub fn settings_dir(&self) -> PathBuf {
        self.dirs().layout.config
    }
    pub fn primary(&self) -> PathBuf {
        self.dirs().layout.settings()
    }
    pub fn legacy(&self) -> PathBuf {
        self.hooks().join("kokoro_tts_config.json")
    }
    pub fn voices(&self) -> PathBuf {
        jarvis_line_native::paths::Layout::for_local_app_data(&self.local).voices()
    }
    pub fn data(&self) -> Value {
        fn expand(v: &mut Value, h: &Path) {
            match v {
                Value::String(s) => {
                    if let Some(rel) = s.strip_prefix("/__USER_HOME__/") {
                        *s = rel
                            .split('/')
                            .fold(h.to_owned(), |p, c| p.join(c))
                            .to_string_lossy()
                            .into_owned()
                    }
                }
                Value::Object(m) => m.values_mut().for_each(|v| expand(v, h)),
                _ => (),
            }
        }
        let mut v: Value =
            serde_json::from_str(include_str!("../../management/config-contract.json")).unwrap();
        expand(&mut v, &self.home);
        let kokoro = self.voices().join("Kokoro/models");
        for key in ["defaults", "kokoro"] {
            let cfg = if key == "defaults" {
                &mut v["contract"][key]
            } else {
                &mut v["presets"][key]
            };
            cfg["model_path"] = json!(kokoro.join("kokoro-v1.0.onnx"));
            cfg["voices_path"] = json!(kokoro.join("voices-v1.0.bin"));
        }
        v["presets"]["piper"]["piper_managed"] = true.into();
        v
    }
    pub fn raw(&self) -> R<(Value, Option<PathBuf>)> {
        let switched = self.dirs().switch()?.is_some();
        let primary = self.primary();
        let mut found = None;
        let bytes = super::uninstall_data::verified_settings(self)?;
        if let Some(b) = bytes {
            found = Some((
                jarvis_line_native::paths::settings_object(&b)?,
                Some(primary),
            ));
        }
        if switched {
            return found.ok_or(crate::location::INCOMPLETE.into());
        }
        for path in [self.hooks().join("jarvis_line_config.json"), self.legacy()] {
            if let Some(b) = io::read(&path)? {
                if found.is_some() {
                    return Err("Conflicting settings. Review the original files.".into());
                }
                found = Some((jarvis_line_native::paths::settings_object(&b)?, Some(path)));
            }
        }
        Ok(found.unwrap_or_else(|| (json!({}), None)))
    }
    pub fn effective(&self) -> R<Value> {
        let (raw, _) = self.raw()?;
        let id = raw["tts"].as_str().unwrap_or("kokoro");
        let mut v = self.data()["presets"]
            .get(id)
            .cloned()
            .unwrap_or_else(|| json!({}));
        v.as_object_mut()
            .unwrap()
            .extend(raw.as_object().unwrap().clone());
        crate::update_settings::effective(&mut v);
        Ok(v)
    }
    pub fn profile(&self, action: &str, name: Option<&str>) -> R<()> {
        if name.is_some_and(|s| {
            s.trim().is_empty() || s.len() > 160 || s.chars().any(char::is_control)
        }) {
            return Err("Invalid profile name".into());
        }
        let dir = self.settings_dir();
        let write = matches!(action, "save" | "delete");
        if write {
            self.preflight()?;
        }
        let _dir = io::guard_below(&dir, write, Some(&dir))?;
        let _lock = if write {
            Some(io::lock(&dir.join(".jarvis-line-profiles.lock"))?)
        } else {
            None
        };
        let file = dir.join("profiles.json");
        let mut original = io::read(&file)?;
        if original.is_none() && self.dirs().switch()?.is_none() {
            original = io::read(&self.hooks().join("jarvis_line_profiles.json"))?;
            if write && original.is_some() {
                return Err("Review the storage migration before editing legacy profiles.".into());
            }
        }
        let mut v = original
            .as_deref()
            .map(io::obj)
            .transpose()?
            .unwrap_or_else(|| json!({}));
        let profiles = v.as_object_mut().unwrap();
        match (action, name) {
            ("list", None) => {
                for (k, item) in profiles {
                    println!(
                        "{k}: tts={} speak_mode={}",
                        item["tts"].as_str().unwrap_or("unknown"),
                        item["speak_mode"].as_str().unwrap_or("unknown")
                    )
                }
                return Ok(());
            }
            ("use", Some(k)) => {
                let c = profiles
                    .get(k)
                    .filter(|x| x.is_object())
                    .ok_or("Profile not found")?;
                let old = self.raw()?.0;
                let next = crate::library::profile_settings(c.clone(), &old);
                self.save(&next, Some(&old), false)?;
                return Ok(());
            }
            ("delete", Some(k)) => {
                profiles.remove(k).ok_or("Profile not found")?;
            }
            ("save", Some(k)) => {
                profiles.insert(
                    k.into(),
                    crate::library::profile_settings(self.effective()?, &Value::Null),
                );
            }
            _ => return Err("Invalid profile operation".into()),
        }
        io::publish(&file, original.as_deref(), &io::bytes(&v))
    }
    pub fn prefix(&self, args: &[&str]) -> R<()> {
        let (raw, path) = self.raw()?;
        let mut cfg = raw.clone();
        let current = self.effective()?;
        let mut values: Vec<String> = match &current["line_prefixes"] {
            Value::Array(a) => a
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect(),
            Value::String(s) => s.split(',').map(|s| s.trim().to_owned()).collect(),
            _ => vec!["Jarvis line:".into()],
        };
        match args {
            ["list"] => {
                for v in values {
                    println!("{v}")
                }
                return Ok(());
            }
            [op @ ("add" | "remove"), s]
                if !s.is_empty() && s.len() <= 120 && !s.chars().any(char::is_control) =>
            {
                if *op == "remove" {
                    values.retain(|v| v != s)
                } else if !values.iter().any(|v| v == s) {
                    values.push((*s).into())
                }
            }
            _ => return Err("Invalid prefix arguments".into()),
        }
        if path.is_none() {
            cfg = self.data()["contract"]["defaults"].clone()
        }
        cfg["line_prefixes"] = json!(values);
        self.save(&cfg, Some(&raw), false)?;
        Ok(())
    }
    pub fn save(&self, edits: &Value, expected: Option<&Value>, setup_backup: bool) -> R<bool> {
        self.save_with(io::Changes::default(), edits, expected, setup_backup)
    }

    pub(crate) fn preflight(&self) -> R<()> {
        let (old, path) = self.raw()?;
        crate::update_settings::validate_repo_setting(&old)?;
        if path.is_some_and(|v| v != self.primary()) {
            return Err("Review the storage migration before editing legacy settings.".into());
        }
        Ok(())
    }

    pub(super) fn save_with(
        &self,
        mut changes: io::Changes,
        edits: &Value,
        expected: Option<&Value>,
        setup_backup: bool,
    ) -> R<bool> {
        if !edits.is_object() {
            return Err("Settings patch must be a JSON object".into());
        }
        let hooks = self.settings_dir();
        let _dir = io::guard_below(&hooks, true, Some(&hooks))?;
        let _lock = io::lock(&hooks.join(".jarvis-line-management.lock"))?;
        let p = self.primary();
        let src = io::read(&p)?;
        let (raw, path) = self.raw()?;
        if path.as_ref().is_some_and(|v| v != &p)
            || src
                .as_deref()
                .map(jarvis_line_native::paths::settings_object)
                .transpose()?
                .as_ref()
                .is_some_and(|v| v != &raw)
        {
            return Err("Settings changed since review".into());
        }
        if expected.is_some_and(|v| v != &raw) {
            return Err("Settings changed since review".into());
        }
        let mut out = if expected.is_some() {
            json!({})
        } else if path.is_some() {
            raw.clone()
        } else {
            self.data()["contract"]["defaults"].clone()
        };
        out.as_object_mut()
            .unwrap()
            .extend(edits.as_object().unwrap().clone());
        jarvis_line_native::integrations::stamp_activation(&raw, &mut out, super::runtime::now());
        crate::update_settings::validate_repo_setting(&out)?;
        let tracked = super::uninstall_data::settings_owner(self, path.as_deref())?;
        let mut backed = false;
        if setup_backup {
            if let Some(b) = &src {
                let bak = p.with_extension("json.setup.bak");
                if io::read(&bak)?.is_none() {
                    changes.write(&bak, None, b)?;
                    backed = true
                }
            }
        }
        let b = io::bytes(&out);
        changes.write(&p, src.as_deref(), &b)?;
        changes.commit_with(|| {
            if let Some(owner) = tracked {
                super::uninstall_data::record_settings(
                    self,
                    owner,
                    &b,
                    src.as_deref().filter(|_| backed),
                )?;
            }
            Ok(())
        })?;
        Ok(backed)
    }
}
