use super::*;
use tempfile::tempdir;
use zip::{write::SimpleFileOptions, ZipWriter};

#[test]
fn pinned_cache_and_https() -> Result<()> {
    let tmp = tempdir()?;
    let cache = tmp.path();
    let hash = digest(b"expected");
    let path = cache.join("fixture.zip");
    fs::write(&path, b"expected")?;
    let read = |url| fetch(cache, url, &hash, "fixture.zip");
    assert_eq!(read("https://invalid.example/test")?, b"expected");
    assert!(read("http://invalid.example/test").is_err());
    fs::write(path, b"modified")?;
    assert!(read("https://invalid.example/test")
        .unwrap_err()
        .to_string()
        .contains("SHA-256"));
    Ok(())
}

#[test]
fn portable_dictionary_paths() {
    for name in [
        "../escape",
        "/absolute",
        "foo\\escape",
        "C:escape",
        "NUL.txt",
        "foo/../escape",
        "name:ads",
        "ends.",
        "a//b",
        "COM1 .txt",
        "foo/",
        "foo/PRN",
        "dé",
    ] {
        assert!(data_name(name).is_err(), "{name}");
    }
    for name in ["lang/gmw/en", "voices/!v/Andrea", "foo+bar"] {
        data_name(name).unwrap();
    }
}

#[test]
fn refuses_symlinks_sizes_and_duplicate_dictionaries() -> Result<()> {
    let tmp = tempdir()?;
    let dst = tmp.path().join("payload");
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.add_symlink("lib.dll", "elsewhere", SimpleFileOptions::default())?;
    let data = zip.finish()?.into_inner();
    assert!(
        extract_zip(&data, vec![("lib.dll".into(), dst.clone())], None)
            .unwrap_err()
            .to_string()
            .contains("regular")
    );
    assert!(!dst.exists());
    assert!(copy_member(&[][..], MAX_MEMBER + 1, true, &dst).is_err());
    assert!(!dst.exists());
    assert!(copy_member(&[][..], 1, true, &dst).is_err());
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for n in ["phondata", "PHONDATA"] {
        zip.start_file(format!("{DATA}{n}"), SimpleFileOptions::default())?;
    }
    assert!(
        extract_zip(&zip.finish()?.into_inner(), vec![], Some(tmp.path()))
            .unwrap_err()
            .to_string()
            .contains("duplicate")
    );
    Ok(())
}

#[test]
fn publication_preflights_every_entry() -> Result<()> {
    let tmp = tempdir()?;
    let stage = tmp.path().join("stage");
    let out = tmp.path().join("runtime");
    for dir in [&stage, &out] {
        fs::create_dir_all(dir.join("lib"))?;
        fs::create_dir_all(dir.join("licenses"))?;
    }
    fs::write(stage.join("lib/a.dll"), b"new")?;
    fs::write(stage.join("licenses/voice-libs.json"), b"new")?;
    for extra in [
        "lib/a.dll",
        "lib/extra.DLL",
        "lib/libextra.so",
        "lib/libextra.so.1",
        "licenses/voice-libs.json",
    ] {
        fs::write(out.join(extra), b"old")?;
        assert!(publish(&stage, &out).is_err());
        assert_eq!(fs::read(out.join(extra))?, b"old");
        assert!(stage.join("lib/a.dll").exists());
        assert!(stage.join("licenses/voice-libs.json").exists());
        fs::remove_file(out.join(extra))?;
    }
    fs::write(out.join("other"), "keep")?;
    publish(&stage, &out)?;
    assert_eq!(fs::read(out.join("lib/a.dll"))?, b"new");
    assert_eq!(fs::read(out.join("other"))?, b"keep");
    Ok(())
}

#[cfg(unix)]
#[test]
fn rejects_symlink_output_and_cache_aliases() -> Result<()> {
    use std::os::unix::fs::symlink;
    let tmp = tempdir()?;
    let out = tmp.path().join("out");
    fs::create_dir(&out)?;
    let alias = tmp.path().join("alias");
    symlink(&out, &alias)?;
    assert!(bundle("linux-x86_64", &out, Some(&alias.join("cache")))
        .unwrap_err()
        .to_string()
        .contains("outside"));
    let stage = tmp.path().join("stage");
    fs::create_dir_all(stage.join("lib"))?;
    fs::write(stage.join("lib/file"), "new")?;
    assert!(publish(&stage, &alias).is_err());
    symlink(tmp.path(), out.join("lib"))?;
    assert!(publish(&stage, &out).is_err());
    assert!(!tmp.path().join("file").exists());
    Ok(())
}

fn walk_files(path: &Path, files: &mut Vec<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            walk_files(&entry.path(), files)?;
        } else {
            files.push(entry.path());
        }
    }
    Ok(())
}

#[test]
#[ignore = "uses a build download cache; set JARVIS_PORTABLE_VOICE_TEST_CACHE"]
fn real_pinned_archives() -> Result<()> {
    let cache = PathBuf::from(
        std::env::var_os("JARVIS_PORTABLE_VOICE_TEST_CACHE")
            .context("set JARVIS_PORTABLE_VOICE_TEST_CACHE")?,
    );
    let pins: Value = serde_json::from_str(PINS)?;
    for (target, pin) in pins["targets"].as_object().unwrap() {
        let tmp = tempdir()?;
        let out = tmp.path().join("runtime");
        bundle(target, &out, Some(&cache))?;
        let mut files = Vec::new();
        walk_files(&out, &mut files)?;
        assert!(files.iter().all(|p| !matches!(
            p.extension().and_then(|s| s.to_str()),
            Some("py" | "pyc" | "whl" | "exe")
        )));
        assert_eq!(
            files
                .iter()
                .filter(|p| p.starts_with(out.join("share/espeak-ng-data")))
                .count(),
            364
        );
        for (name, expected) in pin["libraries"].as_object().unwrap() {
            assert_eq!(
                digest(&fs::read(out.join(name))?),
                expected.as_str().unwrap()
            );
        }
        for notice in [
            "licenses/onnxruntime/ThirdPartyNotices.txt",
            "licenses/espeak-ng/COPYING",
        ] {
            assert!(fs::metadata(out.join(notice))?.len() > 0);
        }
    }
    Ok(())
}
