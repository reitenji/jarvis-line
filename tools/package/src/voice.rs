use anyhow::{bail, ensure, Context, Result};
use flate2::read::GzDecoder;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs,
    io::{self, Cursor, Read, Write},
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
};
use zip::ZipArchive;

#[cfg(test)]
mod tests;

const PINS: &str = include_str!("../../../scripts/bundle-portable-voice-libs.json");
const MAX_DOWNLOAD: u64 = 128 << 20;
const MAX_MEMBER: u64 = 64 << 20;
const DATA: &str = "espeakng_loader/espeak-ng-data/";
const RUNPATH: &[u8] =
    b"/home/runner/work/espeakng-loader/espeakng-loader/espeak-ng/_dynamic/lib\0";

fn digest(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

fn bounded(r: impl Read) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    r.take(MAX_DOWNLOAD + 1).read_to_end(&mut data)?;
    ensure!(data.len() as u64 <= MAX_DOWNLOAD, "oversized archive");
    Ok(data)
}

fn fetch(cache: &Path, url: &str, checksum: &str, name: &str) -> Result<Vec<u8>> {
    ensure!(
        url.starts_with("https://"),
        "artifact downloads require HTTPS"
    );
    let dest = cache.join(name);
    let check = |data: Vec<u8>| -> Result<Vec<u8>> {
        ensure!(digest(&data) == checksum, "SHA-256 mismatch: {name}");
        Ok(data)
    };
    match fs::File::open(&dest) {
        Ok(file) => return check(bounded(file)?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e.into()),
    }
    fs::create_dir_all(cache)?;
    let mut child = Command::new("curl")
        .args([
            "-q",
            "--fail",
            "--silent",
            "--show-error",
            "--location",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--max-time",
            "90",
            "--user-agent",
            "jarvis-line-packager",
            "--",
            url,
        ])
        .stdout(Stdio::piped())
        .spawn()
        .context("launch curl")?;
    let result = bounded(child.stdout.take().unwrap());
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    let data = result?;
    ensure!(status.success(), "download failed: {name}");
    let data = check(data)?;
    let mut tmp = tempfile::NamedTempFile::new_in(cache)?;
    tmp.write_all(&data)?;
    tmp.persist(dest)?;
    Ok(data)
}

fn data_name(name: &str) -> Result<()> {
    for p in name.split('/') {
        let stem = p.split('.').next().unwrap().trim_end().to_ascii_uppercase();
        let reserved = matches!(stem.as_str(), "CON" | "PRN" | "NUL" | "AUX")
            || (stem.len() == 4
                && (stem.starts_with("COM") || stem.starts_with("LPT"))
                && stem.as_bytes()[3].is_ascii_digit());
        ensure!(
            !p.is_empty()
                && !p.ends_with([' ', '.'])
                && !reserved
                && p.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_! .+-".contains(&b)),
            "unsafe dictionary path: {name:?}"
        );
    }
    Ok(())
}

fn relocate_espeak(path: &Path) -> Result<()> {
    let mut data = fs::read(path)?;
    let mut matches = data
        .windows(RUNPATH.len())
        .enumerate()
        .filter(|(_, w)| *w == RUNPATH)
        .map(|(i, _)| i);
    let offset = matches.next().context("unexpected eSpeak ELF RUNPATH")?;
    ensure!(
        data.starts_with(b"\x7fELF") && matches.next().is_none(),
        "unexpected eSpeak ELF RUNPATH"
    );
    data[offset..offset + RUNPATH.len()].fill(0);
    data[offset..offset + 7].copy_from_slice(b"$ORIGIN");
    fs::write(path, data)?;
    Ok(())
}

fn copy_member(r: impl Read, size: u64, regular: bool, dest: &Path) -> Result<()> {
    ensure!(regular, "not a regular archive member: {}", dest.display());
    ensure!(size <= MAX_MEMBER, "oversized member: {}", dest.display());
    fs::create_dir_all(dest.parent().unwrap())?;
    let mut file = fs::File::create_new(dest)?;
    ensure!(
        io::copy(&mut r.take(size + 1), &mut file)? == size,
        "incomplete or oversized member: {}",
        dest.display()
    );
    Ok(())
}

type Members = Vec<(String, PathBuf)>;

fn extract_tar(data: &[u8], mut members: Members) -> Result<()> {
    for entry in tar::Archive::new(GzDecoder::new(data)).entries()? {
        let mut entry = entry?;
        if let Some(i) = members
            .iter()
            .position(|(name, _)| entry.path_bytes().as_ref() == name.as_bytes())
        {
            let (_, dst) = members.swap_remove(i);
            let regular = entry.header().entry_type().is_file();
            let size = entry.size();
            copy_member(&mut entry, size, regular, &dst)?;
            if members.is_empty() {
                break;
            }
        }
    }
    ensure!(members.is_empty(), "missing tar members: {members:?}");
    Ok(())
}

fn extract_zip(data: &[u8], mut members: Members, dictionaries: Option<&Path>) -> Result<()> {
    let mut archive = ZipArchive::new(Cursor::new(data))?;
    // ZipArchive indexes by name, so check the pinned ZIP32 entry count before accepting its deduplicated view.
    let eocd = data
        .len()
        .checked_sub(22 + archive.comment().len())
        .context("invalid ZIP trailer")?;
    ensure!(
        data[eocd..].starts_with(b"PK\x05\x06")
            && u16::from_le_bytes([data[eocd + 10], data[eocd + 11]]) as usize == archive.len(),
        "duplicate or unsupported ZIP entries"
    );
    let mut seen = HashSet::new();
    for i in 0..archive.len() {
        let mut file = archive.by_index(i)?;
        let name = file.name()?;
        let dst = if let Some(i) = members.iter().position(|(n, _)| n == name.as_ref()) {
            members.swap_remove(i).1
        } else if let (Some(dir), Some(rel)) = (dictionaries, name.strip_prefix(DATA)) {
            if file.is_dir() {
                continue;
            }
            data_name(rel)?;
            ensure!(
                seen.insert(rel.to_ascii_lowercase()),
                "duplicate dictionary: {rel}"
            );
            dir.join(rel)
        } else {
            continue;
        };
        let regular =
            !file.is_dir() && matches!(file.unix_mode().unwrap_or(0) & 0o170000, 0 | 0o100000);
        let size = file.size();
        copy_member(&mut file, size, regular, &dst)?;
    }
    ensure!(members.is_empty(), "missing zip members: {members:?}");
    if dictionaries.is_some() {
        ensure!(
            seen.len() == 364
                && ["phondata", "phonindex", "phontab", "en_dict", "lang/gmw/en"]
                    .iter()
                    .all(|s| seen.contains(*s)),
            "incomplete pinned eSpeak dictionary set"
        );
    }
    Ok(())
}

fn stage(dir: &Path, cache: &Path, target: &str, pins: &Value) -> Result<()> {
    let t = pins["targets"]
        .get(target)
        .context("unsupported portable target")?;
    let s = |key: &str| t[key].as_str().unwrap();
    let ver = pins["ort_version"].as_str().unwrap();
    let win = target.starts_with("windows-");
    let ort = s("ort");
    let ort_root = ort.rsplit_once('.').unwrap().0;
    let ort_url =
        format!("https://github.com/microsoft/onnxruntime/releases/download/v{ver}/{ort}");
    let lib = dir.join("lib");
    let licenses = dir.join("licenses");
    let mut members = Vec::new();
    let (primary, provider) = if win {
        ("onnxruntime.dll", "onnxruntime_providers_shared.dll")
    } else {
        ("libonnxruntime.so", "libonnxruntime_providers_shared.so")
    };
    let member = if win {
        primary.to_string()
    } else {
        format!("{primary}.{ver}")
    };
    members.push((format!("{ort_root}/lib/{member}"), lib.join(primary)));
    members.push((format!("{ort_root}/lib/{provider}"), lib.join(provider)));
    for n in [
        "LICENSE",
        "ThirdPartyNotices.txt",
        "Privacy.md",
        "GIT_COMMIT_ID",
    ] {
        members.push((
            format!("{ort_root}/{n}"),
            licenses.join("onnxruntime").join(n),
        ));
    }
    {
        let data = fetch(cache, &ort_url, s("ort_sha256"), ort)?;
        if win {
            extract_zip(&data, members, None)?;
        } else {
            extract_tar(&data, members)?;
        }
    }
    let wheel = s("wheel");
    let espeak = if win {
        "espeak-ng.dll"
    } else {
        "libespeak-ng.so"
    };
    extract_zip(
        &fetch(
            cache,
            wheel,
            s("wheel_sha256"),
            wheel.rsplit('/').next().unwrap(),
        )?,
        vec![(
            format!("espeakng_loader/{espeak}"),
            lib.join(if win { "libespeak-ng.dll" } else { espeak }),
        )],
        Some(&dir.join("share/espeak-ng-data")),
    )?;
    if !win {
        relocate_espeak(&lib.join(espeak))?;
    }

    let mut sources = json!({});
    let espeak_dir = licenses.join("espeak-ng");
    for (key, notices) in [
        (
            "espeak_source",
            &["COPYING", "COPYING.UCD", "COPYING.BSD2", "COPYING.APACHE"][..],
        ),
        ("sonic_source", &["LICENSE"][..]),
        ("loader_source", &[][..]),
    ] {
        let pin = &pins[key];
        let repo = pin["repo"].as_str().unwrap();
        let revision = pin["revision"].as_str().unwrap();
        let url = format!("https://codeload.github.com/{repo}/tar.gz/{revision}");
        let root = format!("{}-{revision}", repo.rsplit('/').next().unwrap());
        let name = format!("{root}.tar.gz");
        let src = fetch(cache, &url, pin["sha256"].as_str().unwrap(), &name)?;
        let dest = if key == "sonic_source" {
            licenses.join("sonic")
        } else {
            espeak_dir.clone()
        };
        fs::create_dir_all(&dest)?;
        fs::write(dest.join(name), &src)?;
        if !notices.is_empty() {
            extract_tar(
                &src,
                notices
                    .iter()
                    .map(|n| (format!("{root}/{n}"), dest.join(n)))
                    .collect(),
            )?;
        }
        sources[key] = pin.clone();
        sources[key]["url"] = url.into();
    }
    fs::write(
        espeak_dir.join("bundle-portable-voice-libs.rs.txt"),
        include_str!("voice.rs"),
    )?;
    fs::write(espeak_dir.join("bundle-portable-voice-libs.json.txt"), PINS)?;
    fs::write(espeak_dir.join("BUILD-NOTICE.txt"), "The wheel is used only as a native binary/data container, never installed.\nThe included loader source contains the upstream build recipe; the eSpeak NG and\nSonic archives contain its pinned sources. Linux modification: replace the upstream\nrunner-specific DT_RUNPATH with $ORIGIN. See the adjacent .rs.txt and .json.txt.\nWindows modification: rename espeak-ng.dll to libespeak-ng.dll; bytes unchanged.\n")?;
    if win {
        let pin = &pins["vc_redist"];
        let url = pin["url"].as_str().unwrap();
        let prefix = pin["prefix"].as_str().unwrap();
        let names = [
            "msvcp140.dll",
            "msvcp140_1.dll",
            "vcruntime140.dll",
            "vcruntime140_1.dll",
        ];
        extract_zip(
            &fetch(
                cache,
                url,
                pin["sha256"].as_str().unwrap(),
                url.rsplit('/').next().unwrap(),
            )?,
            names
                .iter()
                .map(|n| (format!("{prefix}{n}"), lib.join(n)))
                .collect(),
            None,
        )?;
        fs::create_dir(licenses.join("msvc"))?;
        fs::write(licenses.join("msvc/NOTICE.txt"),"Microsoft Visual C++ v143 x64 Redistributable, Copyright Microsoft Corporation.\nUnmodified release DLLs from the Visual Studio 2022 CRT Redist X64 package.\nDistribution is subject to the publisher's applicable Visual Studio license terms.\nLicense terms: https://visualstudio.microsoft.com/license-terms/\nDistributable list: https://learn.microsoft.com/visualstudio/releases/2022/redistribution\n")?;
        sources["vc_redist"] = pin.clone();
    }
    let mut staged = json!({});
    for entry in fs::read_dir(&lib)? {
        let entry = entry?;
        staged[format!("lib/{}", entry.file_name().to_string_lossy())] =
            digest(&fs::read(entry.path())?).into();
    }
    ensure!(
        staged == t["libraries"],
        "staged library set or payload SHA-256 differs from the target manifest"
    );
    let mut provenance = t.clone();
    provenance["target"] = target.into();
    provenance["onnxruntime"] = ort_url.into();
    provenance["sources"] = sources;
    super::write_json(&licenses.join("voice-libs.json"), &provenance)
}

fn metadata(path: &Path) -> Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(m) => Ok(Some(m)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn check_directory(path: &Path) -> Result<bool> {
    if let Some(m) = metadata(path)? {
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            ensure!(
                m.file_attributes() & 0x400 == 0,
                "unsafe reparse point: {}",
                path.display()
            );
        }
        ensure!(m.is_dir(), "unsafe output directory: {}", path.display());
        return Ok(true);
    }
    Ok(false)
}

fn publish(stage: &Path, output: &Path) -> Result<()> {
    check_directory(output)?;
    let mut moves = Vec::new();
    for folder in fs::read_dir(stage)? {
        let folder = folder?;
        let parent = output.join(folder.file_name());
        if check_directory(&parent)? && folder.file_name() == "lib" {
            for entry in fs::read_dir(&parent)? {
                let name = entry?.file_name().to_string_lossy().to_ascii_lowercase();
                ensure!(
                    !name.ends_with(".dll") && !name.ends_with(".so") && !name.contains(".so."),
                    "pre-existing runtime library: {name}"
                );
            }
        }
        for entry in fs::read_dir(folder.path())? {
            let entry = entry?;
            let dst = parent.join(entry.file_name());
            ensure!(
                metadata(&dst)?.is_none(),
                "use a clean voice staging directory: {}",
                dst.display()
            );
            moves.push((entry.path(), dst));
        }
    }
    for (src, dst) in moves {
        fs::create_dir_all(dst.parent().unwrap())?;
        fs::rename(src, dst)?;
    }
    Ok(())
}

// Resolve existing symlinks even when the last components do not yet exist.
fn resolved(path: &Path) -> Result<PathBuf> {
    let mut out = PathBuf::new();
    for c in std::path::absolute(path)?.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(s) => {
                out.push(s);
                if metadata(&out)?.is_some() {
                    out = fs::canonicalize(&out)?;
                }
            }
            _ => out.push(c),
        }
    }
    Ok(out)
}

pub fn bundle(target: &str, output: &Path, cache: Option<&Path>) -> Result<()> {
    let pins: Value = serde_json::from_str(PINS)?;
    ensure!(
        pins["targets"].get(target).is_some(),
        "unsupported portable target: {target}"
    );
    let output = std::path::absolute(output)?;
    if let Some(cache) = cache {
        if resolved(cache)?.starts_with(resolved(&output)?) {
            bail!("--cache must be outside --output");
        }
    }
    let parent = output
        .parent()
        .context("output cannot be filesystem root")?;
    fs::create_dir_all(parent)?;
    let temp = tempfile::Builder::new()
        .prefix(".jl-voice-")
        .tempdir_in(parent)?;
    let stage_dir = temp.path().join("stage");
    stage(
        &stage_dir,
        cache.unwrap_or(&temp.path().join("cache")),
        target,
        &pins,
    )?;
    publish(&stage_dir, &output)?;
    println!(
        "Verified and staged {target} native voice libraries, dictionaries and notices in {}",
        output.display()
    );
    Ok(())
}
