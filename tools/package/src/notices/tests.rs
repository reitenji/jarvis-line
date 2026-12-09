use super::*;
use flate2::{write::GzEncoder, Compression};
use tempfile::tempdir;

fn fixture(
    cache: &Path,
    name: &str,
    version: &str,
    entries: &[(&str, &[u8])],
) -> Result<toml::Value> {
    let tag = format!("{name}-{version}");
    fs::create_dir_all(cache.join("registry"))?;
    let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::default()));
    for (name, data) in entries {
        let mut header = tar::Header::new_gnu();
        header.set_mode(0o644);
        header.set_size(data.len() as u64);
        tar.append_data(&mut header, format!("{tag}/{name}"), *data)?;
    }
    let data = tar.into_inner()?.finish()?;
    let sha = format!("{:x}", Sha256::digest(&data));
    fs::write(cache.join(format!("registry/{tag}.crate")), data)?;
    Ok(
        format!(
            "name = '{name}'\nversion = '{version}'\nsource = '{REGISTRY}'\nchecksum = '{sha}'"
        )
        .parse::<toml::Table>()?
        .into(),
    )
}

#[test]
fn only_verified_upstream_and_declared_notices() -> Result<()> {
    let tmp = tempdir()?;
    let cache = tmp.path().join("cache");
    let out = tmp.path().join("out");
    let notices = [
        "LICENSE-MIT",
        "LICENSE-UNICODE",
        "COPYING.txt",
        "UNLICENSE",
        "legal/terms",
    ];
    let mut entries: Vec<(&str, &[u8])> = notices.iter().map(|&n| (n, n.as_bytes())).collect();
    entries.extend([
        (
            "Cargo.toml",
            &b"[package]\nlicense-file='legal/terms'\n"[..],
        ),
        ("src/lib.rs", b"private"),
    ]);
    let mut pkg = fixture(&cache, "example", "1.0.0", &entries)?;
    let meta = copy_crate(&pkg, &cache, &out)?;
    assert_eq!(meta["checksum"], pkg["checksum"].as_str().unwrap());
    assert_eq!(meta["license-file"], "legal/terms");
    for name in notices {
        assert_eq!(
            fs::read(out.join("example-1.0.0").join(name))?,
            name.as_bytes()
        );
    }
    assert!(!out.join("example-1.0.0/src").exists());
    fs::write(cache.join("registry/example-1.0.0.crate"), b"wrong")?;
    assert!(copy_crate(&pkg, &cache, &out)
        .unwrap_err()
        .to_string()
        .contains("example-1.0.0"));
    pkg["source"] = toml::Value::String("git+unsupported".into());
    assert!(copy_crate(&pkg, &cache, &out)
        .unwrap_err()
        .to_string()
        .contains("unsupported"));
    Ok(())
}

#[test]
fn r_efi_preserves_its_complete_authors_notice() -> Result<()> {
    let tmp = tempdir()?;
    let manifest = b"[package]\nlicense='MIT OR Apache-2.0 OR LGPL-2.1-or-later'";
    let authors = b"LICENSE:\nAUTHORS-MIT:\nMIT text\nAUTHORS-ASL:\nApache notice\nAUTHORS-LGPL:\nLGPL notice\nCOPYRIGHT:\nattribution\n";
    let pkg = fixture(
        tmp.path(),
        "r-efi",
        "7.2.0",
        &[("Cargo.toml", manifest), ("AUTHORS", authors)],
    )?;
    let out = tmp.path().join("out");
    copy_crate(&pkg, tmp.path(), &out)?;
    assert_eq!(fs::read(out.join("r-efi-7.2.0/AUTHORS"))?, authors);
    Ok(())
}

#[test]
fn missing_declared_or_upstream_license_fails() -> Result<()> {
    for manifest in [
        "[package]\nlicense-file='legal/absent'",
        "[package]\nlicense='MIT'",
    ] {
        let tmp = tempdir()?;
        let pkg = fixture(
            tmp.path(),
            "example",
            "1.0.0",
            &[
                ("Cargo.toml", manifest.as_bytes()),
                ("NOTICE", b"attribution"),
                ("AUTHORS", b"contributors only"),
            ],
        )?;
        assert!(copy_crate(&pkg, tmp.path(), &tmp.path().join("out"))
            .unwrap_err()
            .to_string()
            .contains("missing upstream"));
    }
    Ok(())
}

#[test]
fn standard_library_complete_and_stripped() -> Result<()> {
    let tmp = tempdir()?;
    let sys = tmp.path().join("sysroot");
    let rev = "a".repeat(40);
    let meta = copy_std(&sys, &rev, &tmp.path().join("stripped"))?;
    assert!(meta["source"].as_str().unwrap().ends_with(&rev));
    assert_eq!(
        meta["license"],
        "Apache-2.0 OR MIT (with component-specific exceptions)"
    );
    let docs = sys.join("share/doc/rustc");
    fs::create_dir_all(docs.join("licenses"))?;
    fs::write(docs.join("COPYRIGHT-library.html"), b"std")?;
    fs::write(docs.join("licenses/Unicode-3.0.txt"), b"unicode")?;
    let out = tmp.path().join("complete");
    copy_std(&sys, &rev, &out)?;
    assert_eq!(fs::read(out.join("COPYRIGHT-library.html"))?, b"std");
    assert_eq!(fs::read(out.join("licenses/Unicode-3.0.txt"))?, b"unicode");
    Ok(())
}
