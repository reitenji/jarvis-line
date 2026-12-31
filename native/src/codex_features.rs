//! Let Codex edit a private copy. Never let a partially successful feature
//! command change the live configuration or grant approval to a hook.
use std::{path::Path, process::Command};
type R<T> = Result<T, String>;

pub(crate) fn parse(raw: Option<&[u8]>) -> R<toml::Table> {
    std::str::from_utf8(raw.unwrap_or_default())
        .ok()
        .and_then(|s| toml::from_str::<toml::Table>(s).ok())
        .ok_or_else(|| "Could not read Codex config.toml. Check it before connecting.".into())
}

pub(crate) fn candidate(
    exe: &Path,
    raw: Option<&[u8]>,
    mut run: impl FnMut(Command) -> R<()>,
) -> R<Option<Vec<u8>>> {
    let mut expected = parse(raw)?;
    let legacy = expected
        .get("features")
        .is_some_and(|t| t.get("codex_hooks").is_some());
    let mut temp = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        temp.permissions(std::fs::Permissions::from_mode(0o700));
    }
    #[cfg(windows)]
    temp.prefix("codex-features-");
    let sandbox = temp.tempdir().map_err(|e| e.to_string())?;
    let path = sandbox.path().join("config.toml");
    if let Some(bytes) = raw {
        std::fs::write(&path, bytes).map_err(|e| e.to_string())?
    }
    for (action, feature) in [("enable", "hooks"), ("disable", "codex_hooks")] {
        if action == "disable" && !legacy {
            continue;
        }
        let mut cmd = Command::new(exe);
        cmd.current_dir(sandbox.path())
            .env("HOME", sandbox.path())
            .env("CODEX_HOME", sandbox.path())
            .args(["features", action, feature]);
        run(cmd)?;
    }
    match std::fs::symlink_metadata(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && raw.is_none() => return Ok(None),
        Ok(meta) if meta.is_file() && meta.len() <= 32 * 1024 * 1024 => (),
        _ => return Err("Unexpected Codex configuration output.".into()),
    }
    let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
    let mut actual = parse(Some(&bytes))?;
    if let Some(features) = actual.get("features") {
        if features
            .get("hooks")
            .is_some_and(|f| f.as_bool() != Some(true))
            || legacy
                && features
                    .get("codex_hooks")
                    .is_some_and(|f| f.as_bool() != Some(false))
        {
            return Err("Codex did not enable the requested hooks feature.".into());
        }
    }
    if Some(bytes.as_slice()) == raw {
        return Ok(None);
    }
    for doc in [&mut actual, &mut expected] {
        if let Some(features) = doc.get_mut("features").and_then(toml::Value::as_table_mut) {
            features.remove("hooks");
            if legacy {
                features.remove("codex_hooks");
            }
            if features.is_empty() {
                doc.remove("features");
            }
        }
    }
    if actual != expected {
        return Err("Codex changed unrelated settings. No changes applied.".into());
    }
    Ok(Some(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_successful_command_cannot_leave_hooks_explicitly_disabled() {
        let run = |raw: &[u8]| candidate(Path::new("fixture"), Some(raw), |_| Ok(()));
        assert!(run(b"[features]\nhooks=false\n").is_err());
        assert!(run(b"[features]\nhooks=true\ncodex_hooks=true\n").is_err());
        assert_eq!(run(b"[features]\nhooks=true\n").unwrap(), None);
    }

    #[test]
    fn codex_edits_only_features_in_a_private_copy() {
        let original = b"model='local'\n[features]\ncodex_hooks=true\n";
        let edited = b"model='local'\n[features]\nhooks=true\ncodex_hooks=false\n";
        let mut calls = 0;
        let result = candidate(Path::new("fixture"), Some(original), |cmd| {
            let temp = cmd.get_current_dir().unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                assert_eq!(temp.metadata().unwrap().mode() & 0o077, 0);
            }
            assert!(cmd
                .get_envs()
                .any(|(k, v)| k == "CODEX_HOME" && v == Some(temp.as_os_str())));
            let file = temp.join("config.toml");
            if calls == 0 {
                assert_eq!(std::fs::read(&file).unwrap(), original);
            }
            calls += 1;
            std::fs::write(file, edited).unwrap();
            Ok(())
        })
        .unwrap();
        assert_eq!(calls, 2);
        assert_eq!(result.as_deref(), Some(edited.as_slice()));
        assert!(candidate(Path::new("fixture"), Some(original), |cmd| {
            std::fs::write(
                cmd.get_current_dir().unwrap().join("config.toml"),
                b"other_setting=true",
            )
            .unwrap();
            Ok(())
        })
        .is_err());
    }
}
