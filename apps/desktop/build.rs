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

#[cfg(not(windows))]
fn main() {}
