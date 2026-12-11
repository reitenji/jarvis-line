use super::Result;
use libloading::Library;
use std::collections::BTreeMap;
use std::fs::File;
use std::path::{Path, PathBuf};

/// The executable and installed runtime root are the trust boundary, never a model or config path.
pub(super) fn asset(root: &Path, relative: &str) -> Result<PathBuf> {
    let expected = root.canonicalize()?.join(relative);
    let actual = expected
        .canonicalize()
        .map_err(|e| format!("runtime asset {relative}: {e}"))?;
    if actual != expected {
        return Err(format!("redirected native runtime asset: {relative}").into());
    }
    Ok(actual)
}

#[cfg(target_os = "windows")]
const LIBRARIES: (&str, &str) = ("lib/onnxruntime.dll", "lib/libespeak-ng.dll");
#[cfg(target_os = "macos")]
const LIBRARIES: (&str, &str) = ("lib/libonnxruntime.dylib", "lib/libespeak-ng.dylib");
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
const LIBRARIES: (&str, &str) = ("lib/libonnxruntime.so", "lib/libespeak-ng.so");

#[cfg(any(target_os = "linux", windows, test))]
fn verify_files(
    root: &Path,
    pins: &serde_json::Map<String, serde_json::Value>,
) -> Result<BTreeMap<String, File>> {
    use sha2::{Digest, Sha256};
    let mut files = BTreeMap::new();
    for entry in std::fs::read_dir(asset(root, "lib")?)? {
        let name = entry?
            .file_name()
            .into_string()
            .map_err(|_| "invalid runtime library filename")?;
        let lower = name.to_ascii_lowercase();
        if (lower.ends_with(".dll") || lower.ends_with(".so") || lower.contains(".so."))
            && !pins.contains_key(&format!("lib/{name}"))
        {
            return Err(format!("unexpected native runtime library: {name}").into());
        }
    }
    for (name, digest) in pins {
        let mut options = File::options();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ);
        }
        let path = asset(root, name)?;
        if !path.is_file() {
            return Err(format!("invalid native runtime file: {name}").into());
        }
        let mut file = options.open(path)?;
        #[cfg(target_os = "linux")]
        let mut file = {
            use rustix::fs::{fcntl_add_seals, memfd_create, MemfdFlags, SealFlags};
            use std::io::{Read, Seek};
            // A verified pathname could be replaced or rewritten before dlopen. Load the sealed bytes.
            let mut sealed = File::from(memfd_create(
                "jarvis-voice",
                MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING,
            )?);
            let limit = 128 * 1024 * 1024;
            if std::io::copy(&mut (&mut file).take(limit + 1), &mut sealed)? > limit {
                return Err("native runtime library too large".into());
            }
            fcntl_add_seals(
                &sealed,
                SealFlags::WRITE | SealFlags::GROW | SealFlags::SHRINK | SealFlags::SEAL,
            )?;
            sealed.rewind()?;
            sealed
        };
        let mut sha = digest_io::IoWrapper(Sha256::new());
        std::io::copy(&mut file, &mut sha)?;
        if Some(hex::encode(sha.0.finalize()).as_str()) != digest.as_str() {
            return Err(format!("native runtime checksum mismatch: {name}").into());
        }
        files.insert(name.clone(), file);
    }
    Ok(files)
}

pub(super) struct Loaded {
    pub espeak: Library,
    pub environment: ort::environment::Environment,
    // Keep verified DLLs open without write/delete sharing on Windows.
    _files: BTreeMap<String, File>,
}

unsafe fn load(path: &Path) -> Result<Library> {
    #[cfg(windows)]
    {
        use libloading::os::windows::{
            Library as WinLibrary, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32,
        };
        Ok(unsafe {
            WinLibrary::load_with_flags(
                path,
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
            )?
        }
        .into())
    }
    #[cfg(not(windows))]
    {
        Ok(unsafe { Library::new(path)? })
    }
}

pub(super) fn libraries(root: &Path) -> Result<Loaded> {
    #[cfg(any(target_os = "linux", windows))]
    let files = {
        let manifest: serde_json::Value = serde_json::from_str(include_str!(
            "../../../scripts/bundle-portable-voice-libs.json"
        ))?;
        let target = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
        let pins = manifest["targets"][target]["libraries"]
            .as_object()
            .ok_or("unsupported native voice runtime target")?;
        if !pins.contains_key(LIBRARIES.0) || !pins.contains_key(LIBRARIES.1) {
            return Err("missing native runtime library pins".into());
        }
        verify_files(root, pins)?
    };
    #[cfg(not(any(target_os = "linux", windows)))]
    let files = BTreeMap::new();
    #[cfg(target_os = "linux")]
    let load_path = |name: &str| -> Result<PathBuf> {
        use std::os::fd::AsRawFd;
        Ok(format!(
            "/proc/self/fd/{}",
            files
                .get(name)
                .ok_or("unverified native library")?
                .as_raw_fd()
        )
        .into())
    };
    #[cfg(not(target_os = "linux"))]
    let load_path = |name: &str| asset(root, name);
    let ort_path = load_path(LIBRARIES.0)?;
    let espeak_path = load_path(LIBRARIES.1)?;
    // Preload with restricted dependency lookup before ort acquires its own handle to this exact path.
    let _ort = unsafe { load(&ort_path)? };
    let environment = ort::init_from(&ort_path)?.build()?;
    let espeak = unsafe { load(&espeak_path)? };
    Ok(Loaded {
        espeak,
        environment,
        _files: files,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[cfg(any(target_os = "linux", windows))]
    #[test]
    fn installed_pins_reject_tampering_in_a_fresh_process() {
        const KEY: &str = "JARVIS_VOICE_NEGATIVE_TEST_DIR";
        if let Some(root) = std::env::var_os(KEY) {
            let root = PathBuf::from(root);
            let err = libraries(&root).err().expect("inert files must not load");
            assert!(err.to_string().contains("checksum mismatch"), "{err}");
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir(tmp.path().join("lib")).unwrap();
        let manifest: serde_json::Value = serde_json::from_str(include_str!(
            "../../../scripts/bundle-portable-voice-libs.json"
        ))
        .unwrap();
        let target = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
        for name in manifest["targets"][target]["libraries"]
            .as_object()
            .unwrap()
            .keys()
        {
            std::fs::write(tmp.path().join(name), b"inert checksum fixture").unwrap();
        }
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "voices::runtime::tests::installed_pins_reject_tampering_in_a_fresh_process",
            ])
            .env(KEY, tmp.path())
            .env("ORT_DYLIB_PATH", "not-a-library")
            .current_dir(tmp.path())
            .output()
            .unwrap();
        assert!(
            child.status.success(),
            "{}",
            String::from_utf8_lossy(&child.stdout)
        );
    }
    #[test]
    fn altered_or_unlisted_payload_is_rejected_before_load() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("lib");
        std::fs::create_dir(&dir).unwrap();
        let lib = dir.join("inert.dll");
        std::fs::write(&lib, b"abc").unwrap();
        let pins = json!({"lib/inert.dll":"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"});
        let verify = || verify_files(tmp.path(), pins.as_object().unwrap());
        #[cfg(target_os = "linux")]
        {
            use std::io::{Read, Seek, Write};
            let mut verified = verify().unwrap().remove("lib/inert.dll").unwrap();
            std::fs::write(&lib, b"abd").unwrap();
            assert!(verified.write_all(b"d").is_err());
            verified.rewind().unwrap();
            let mut bytes = Vec::new();
            verified.read_to_end(&mut bytes).unwrap();
            assert_eq!(bytes, b"abc");
        }
        #[cfg(not(target_os = "linux"))]
        assert!(verify().is_ok());
        std::fs::write(lib, b"abd").unwrap();
        assert!(verify()
            .unwrap_err()
            .to_string()
            .contains("checksum mismatch"));
        std::fs::write(dir.join("unexpected.dll"), b"inert").unwrap();
        assert!(verify()
            .unwrap_err()
            .to_string()
            .contains("unexpected native"));
    }
}
