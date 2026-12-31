include!("version.rs");

fn main() {
    let target = std::env::var("CARGO_CFG_TARGET_OS").unwrap();
    let version = platform_version(&target).unwrap_or(env!("CARGO_PKG_VERSION"));
    println!("cargo:rustc-env=JARVIS_VERSION={version}");
}
