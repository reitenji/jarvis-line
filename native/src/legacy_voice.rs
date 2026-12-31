//! Recognize the first-party Piper preview without executing or rewriting its command.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{io::Read, os::unix::fs::MetadataExt, path::Path};

fn matches(path: &Path, hash: &str) -> bool {
    let Ok(f) = crate::voice_setup::disk::source(path) else {
        return false;
    };
    if !f
        .metadata()
        .is_ok_and(|m| m.mode() & 0o022 == 0 && m.len() <= 8192)
    {
        return false;
    }
    let mut buf = Vec::new();
    f.take(8193).read_to_end(&mut buf).is_ok() && hex::encode(Sha256::digest(&buf)) == hash
}

pub(crate) fn known_preview(d: &Path) -> bool {
    matches(
        &d.join("speak.py"),
        "ba7532fa85852f22aedb400f1d7384bae0af61255a5b08d8bd1d4422e8dbe2cd",
    ) && matches(
        &d.join("buffered_playback.py"),
        "459537d728223bc34dc21798496c4daeae66032bdd948cbab5c9cfc30b514606",
    )
}

pub fn apply(home: &Path, cfg: &mut Value) {
    if cfg["tts"] != "command" {
        return;
    }
    let d = home.join(".jarvis-line/tts/piper-vishal");
    if cfg["command"] != json!([d.join("venv/bin/python"), d.join("speak.py"), "{text}"])
        || !known_preview(&d)
    {
        return;
    }
    cfg["tts"] = "piper".into();
    cfg["piper_model_path"] = json!(d.join("en_GB-jarvis-high.onnx"));
    cfg["piper_length_scale"] = 1.25.into();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn user_wrappers_are_never_reinterpreted() {
        let temp = tempfile::tempdir().unwrap();
        let d = temp.path().join(".jarvis-line/tts/piper-vishal");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("speak.py"), "user-defined wrapper").unwrap();
        let mut cfg = json!({"tts":"command","command":[d.join("venv/bin/python"),d.join("speak.py"),"{text}"]});
        let original = cfg.clone();
        apply(temp.path(), &mut cfg);
        assert_eq!(cfg, original);
    }
}
