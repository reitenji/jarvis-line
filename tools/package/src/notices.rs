use anyhow::{anyhow, bail, ensure, Context, Result};
use flate2::read::GzDecoder;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{self, Read},
    path::{Path, PathBuf},
    process::Command,
};

const REGISTRY: &str = "registry+https://github.com/rust-lang/crates.io-index";

#[cfg(test)]
mod tests;

pub fn collect(lock: &Path, dest: &Path) -> Result<()> {
    let lock: toml::Table = fs::read_to_string(lock)?.parse()?;
    let packages = lock
        .get("package")
        .and_then(|v| v.as_array())
        .context("missing lockfile packages")?;
    let cargo = env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|v| v.join(".cargo")))
        .context("missing Cargo home")?;
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::create_dir(dest).context("notices require a fresh destination")?;
    let cache = cargo.join("registry/cache");
    let mut crates = Vec::new();
    for pkg in packages {
        if matches!(
            pkg.get("name").and_then(|v| v.as_str()),
            Some("jarvis-line" | "jarvis-line-desktop")
        ) && pkg.get("source").is_none()
        {
            continue;
        }
        crates.push(copy_crate(pkg, &cache, dest)?);
    }
    let rustc = |args: &[&str]| -> Result<String> {
        let out = Command::new(env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
            .args(args)
            .output()?;
        ensure!(
            out.status.success(),
            "rustc {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        Ok(String::from_utf8(out.stdout)?)
    };
    let verbose = rustc(&["-vV"])?;
    let field = |key| {
        verbose
            .lines()
            .filter_map(|l| l.split_once(": "))
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v)
            .ok_or_else(|| anyhow!("missing rustc field: {key}"))
    };
    let version = field("release")?;
    let rev = match field("commit-hash")? {
        "unknown" => version,
        hash => hash,
    };
    let mut std = copy_std(
        Path::new(rustc(&["--print", "sysroot"])?.trim()),
        rev,
        &dest.join("rust-std"),
    )?;
    std["version"] = version.into();
    std["revision"] = rev.into();
    super::write_json(
        &dest.join("metadata.json"),
        &json!({"crates": crates, "rust-std": std}),
    )
}

fn copy_crate(pkg: &toml::Value, cache: &Path, dest: &Path) -> Result<Value> {
    let field = |key: &str| {
        pkg.get(key)
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow!("missing package {key}"))
    };
    let tag = format!("{}-{}", field("name")?, field("version")?);
    ensure!(
        tag.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.+".contains(&b)),
        "unsafe crate tag: {tag}"
    );
    ensure!(
        field("source")? == REGISTRY,
        "{tag}: unsupported notice source"
    );
    let checksum = field("checksum")?;
    let mut data = None;
    for entry in fs::read_dir(cache)? {
        let archive = entry?.path().join(format!("{tag}.crate"));
        match fs::read(&archive) {
            Ok(bytes) if hex::encode(Sha256::digest(&bytes)) == checksum => {
                data = Some(bytes);
                break;
            }
            Ok(_) => (),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
        }
    }
    let data = data.with_context(|| {
        format!("{tag}: no cached archive matching Cargo.lock; run cargo fetch --locked")
    })?;
    let archive = || tar::Archive::new(GzDecoder::new(&data[..]));
    let mut manifest = None;
    for entry in archive().entries()? {
        let mut entry = entry?;
        if entry.path()?.as_ref() == Path::new(&tag).join("Cargo.toml") {
            ensure!(
                entry.header().entry_type().is_file(),
                "{tag}: invalid manifest"
            );
            let mut text = String::new();
            entry.read_to_string(&mut text)?;
            manifest = Some(text.parse::<toml::Table>()?);
            break;
        }
    }
    let manifest = manifest
        .as_ref()
        .and_then(|m| m.get("package"))
        .context("missing crate package manifest")?;
    let required = manifest
        .get("license-file")
        .and_then(|s| s.as_str())
        .map(Path::new)
        // This verified release points to AUTHORS for all three license notices.
        .or_else(|| (tag == "r-efi-7.2.0").then(|| Path::new("AUTHORS")));
    let mut found = false;
    for entry in archive().entries()? {
        let mut entry = entry?;
        let path = entry.path()?;
        let rel = path
            .strip_prefix(&tag)
            .context("unexpected crate archive root")?;
        let name = rel
            .file_name()
            .and_then(|v| v.to_str())
            .unwrap_or("")
            .to_ascii_uppercase();
        let license =
            name.starts_with("LICENSE") || name.starts_with("COPYING") || name == "UNLICENSE";
        if !(license
            || name.starts_with("COPYRIGHT")
            || name.starts_with("NOTICE")
            || Some(rel) == required)
            || entry.header().entry_type().is_dir()
        {
            continue;
        }
        ensure!(
            entry.header().entry_type().is_file()
                && rel
                    .components()
                    .all(|c| matches!(c, std::path::Component::Normal(_)))
                && !rel.to_string_lossy().contains(':'),
            "{tag}: unsafe notice entry {}",
            path.display()
        );
        let dst = dest.join(&tag).join(rel);
        found |= required.map_or(license, |p| p == rel);
        fs::create_dir_all(dst.parent().unwrap())?;
        io::copy(&mut entry, &mut fs::File::create_new(dst)?)?;
    }
    if !found && required.is_none() {
        // These crates publish the license files only in their source repositories.
        let notices: &[(&str, &[u8])] = match tag.as_str() {
            "clipboard-win-5.5.0" => &[(
                "LICENSE",
                include_bytes!("../notices/clipboard-win.LICENSE"),
            )],
            "native-windows-gui-1.0.13" => &[(
                "LICENSE",
                include_bytes!("../notices/native-windows-gui.LICENSE"),
            )],
            "winapi-build-0.1.1" => &[(
                "LICENSE-MIT",
                include_bytes!("../notices/winapi.LICENSE-MIT"),
            )],
            "winapi-i686-pc-windows-gnu-0.4.0" | "winapi-x86_64-pc-windows-gnu-0.4.0" => &[
                (
                    "LICENSE-MIT",
                    include_bytes!("../notices/winapi.LICENSE-MIT"),
                ),
                (
                    "LICENSE-APACHE",
                    include_bytes!("../notices/winapi.LICENSE-APACHE"),
                ),
            ],
            _ => &[],
        };
        for (name, bytes) in notices {
            fs::create_dir_all(dest.join(&tag))?;
            fs::write(dest.join(&tag).join(name), bytes)?;
            found = true;
        }
    }
    ensure!(
        found,
        "{tag}: missing upstream license notice or declared license file"
    );
    let mut meta = json!({"name":field("name")?, "version":field("version")?, "source":REGISTRY, "checksum":checksum});
    for key in ["license", "license-file", "repository"] {
        if let Some(s) = manifest.get(key).and_then(|s| s.as_str()) {
            meta[key] = s.into();
        }
    }
    Ok(meta)
}

fn copy_tree(src: &Path, dest: &Path) -> Result<()> {
    fs::create_dir(dest)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let target = dest.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else if entry.path().is_file() {
            fs::copy(entry.path(), target)?;
        } else {
            bail!("unexpected toolchain notice: {}", entry.path().display());
        }
    }
    Ok(())
}

fn copy_std(sysroot: &Path, rev: &str, dest: &Path) -> Result<Value> {
    fs::create_dir(dest)?;
    let dirs = [
        sysroot.join("share/doc/rustc"),
        sysroot.join("share/doc/rust"),
        sysroot.to_owned(),
    ];
    for name in [
        "COPYRIGHT-library.html",
        "COPYRIGHT",
        "LICENSE-MIT",
        "LICENSE-APACHE",
    ] {
        if let Some(path) = dirs.iter().map(|d| d.join(name)).find(|p| p.is_file()) {
            fs::copy(path, dest.join(name))?;
        }
    }
    if let Some(dir) = dirs.iter().map(|d| d.join("licenses")).find(|p| p.is_dir()) {
        copy_tree(&dir, &dest.join("licenses"))?;
    }
    let repo = "https://github.com/rust-lang/rust";
    Ok(
        json!({"license":"Apache-2.0 OR MIT (with component-specific exceptions)",
        "source":format!("{repo}/tree/{rev}"), "copyright":format!("{repo}/blob/{rev}/COPYRIGHT"),
        "license_texts":format!("{repo}/tree/{rev}/LICENSES"), "file_licenses":format!("{repo}/blob/{rev}/license-metadata.json")}),
    )
}
