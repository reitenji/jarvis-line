#[cfg(windows)]
fn main() {
    use std::{env, fs, path::PathBuf};

    // Build scripts run on the host. Only a Windows target uses PE resources.
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    println!("cargo:rerun-if-changed=../windows/app.ico");
    println!("cargo:rerun-if-changed=app.rc.in");
    let dir = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let output = dir.join("desktop.rc");
    let version = format!(
        "{},{},{},0",
        env!("CARGO_PKG_VERSION_MAJOR"),
        env!("CARGO_PKG_VERSION_MINOR"),
        env!("CARGO_PKG_VERSION_PATCH")
    );
    let rc = include_str!("app.rc.in")
        .replace("@NUMERIC@", &version)
        .replace("@VERSION@", env!("CARGO_PKG_VERSION"));
    fs::write(&output, rc).expect("Generate Windows version resource");
    // GPUI already supplies the DPI and privilege manifest.
    embed_resource::compile_for(
        output,
        ["JarvisLine"],
        embed_resource::ParamsIncludeDirs(["../windows"]),
    )
    .manifest_required()
    .expect("Embed Windows icon and version");
}

#[cfg(target_os = "macos")]
fn main() {
    use std::{env, path::PathBuf, process::Command};
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let arch = match env::var("CARGO_CFG_TARGET_ARCH").unwrap().as_str() {
        "aarch64" => "arm64",
        "x86_64" => "x86_64",
        _ => panic!("Unsupported macOS architecture"),
    };
    println!("cargo:rerun-if-changed=mac/Ducking.m");
    println!("cargo:rerun-if-changed=mac/DuckingGain.h");
    let object = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("ducking.o");
    assert!(
        Command::new("xcrun")
            .args([
                "clang",
                "-arch",
                arch,
                "-mmacosx-version-min=13.0",
                "-fobjc-arc",
                "-O2",
                "-c",
                "mac/Ducking.m",
                "-o"
            ])
            .arg(&object)
            .status()
            .unwrap()
            .success()
    );
    println!("cargo:rustc-link-arg-bin=JarvisLine={}", object.display());
    println!("cargo:rustc-link-lib=framework=CoreAudio");
    println!("cargo:rustc-link-lib=framework=Foundation");
}

#[cfg(not(any(windows, target_os = "macos")))]
fn main() {}
