include!("../../../native/version.rs");
use serde_json::Value;
use std::{env, error::Error, fs, path::Path};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn check_sbom(data: &Value, name: &str, version: &str) -> bool {
    data["spdxVersion"]
        .as_str()
        .is_some_and(|v| v.starts_with("SPDX-"))
        && data["packages"].as_array().is_some_and(|packages| {
            packages
                .iter()
                .any(|p| p["name"] == name && p["versionInfo"] == version)
        })
}

fn run(args: &[String]) -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let cargo: toml::Table = fs::read_to_string(root.join("native/Cargo.toml"))?.parse()?;
    let name = cargo["package"]["name"]
        .as_str()
        .ok_or("missing crate name")?;
    let version = cargo["package"]["version"]
        .as_str()
        .ok_or("missing crate version")?;
    match args {
        [cmd, file] if cmd == "sbom" => {
            let data = serde_json::from_slice(&fs::read(file)?)?;
            if !check_sbom(&data, name, version) {
                return Err(format!("SPDX catalog does not contain {name} {version}").into());
            }
        }
        [cmd, ..] if cmd == "version" && args.len() <= 2 => {
            let info =
                plist::Value::from_file(root.join("apps/macos/JarvisLine/Resources/Info.plist"))?;
            let info = info
                .as_dictionary()
                .ok_or("expected Info.plist dictionary")?;
            let string = |key| info.get(key).and_then(plist::Value::as_string);
            let build = string("CFBundleVersion").unwrap_or("");
            let plugin: Value =
                serde_json::from_slice(&fs::read(root.join("plugins/jarvis-line/plugin.json"))?)?;
            let windows: toml::Table =
                fs::read_to_string(root.join("apps/windows/Cargo.toml"))?.parse()?;
            let desktop: toml::Table =
                fs::read_to_string(root.join("apps/desktop/Cargo.toml"))?.parse()?;
            if string("CFBundleShortVersionString") != platform_version("macos")
                || desktop["package"]["version"].as_str() != Some(version)
                || windows["package"]["version"].as_str() != platform_version("windows")
                || plugin["version"] != version
                || build.is_empty()
                || !build.bytes().all(|b| b.is_ascii_digit())
                || ["macos", "windows", "linux"].iter().any(|os| {
                    let parts = platform_version(os)
                        .unwrap_or("")
                        .split('.')
                        .collect::<Vec<_>>();
                    parts.len() != 3
                        || parts
                            .iter()
                            .any(|p| !p.parse::<u32>().is_ok_and(|n| n.to_string() == *p))
                })
                || args.get(1).is_some_and(|tag| {
                    !["macos", "windows", "linux"]
                        .iter()
                        .any(|os| tag == &format!("{os}-v{}", platform_version(os).unwrap()))
                })
            {
                return Err(
                    "runtime, plugin, desktop version, bundle build or release tag mismatch".into(),
                );
            }
        }
        _ => return Err("expected: version [platform-vX.Y.Z] | sbom FILE".into()),
    }
    println!("Verified {name} {version}");
    Ok(())
}

fn main() -> Result<()> {
    run(&env::args().skip(1).collect::<Vec<_>>())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reject_missing_or_wrong_project_in_catalog() {
        let mut doc = json!({"spdxVersion":"SPDX-2.3","packages":[{"name":"jarvis-line","versionInfo":"1.0"}]});
        assert!(check_sbom(&doc, "jarvis-line", "1.0"));
        assert!(!check_sbom(&doc, "jarvis-line", "2.0"));
        assert!(!check_sbom(&doc, "another", "1.0"));
        doc["packages"] = json!([]);
        assert!(!check_sbom(&doc, "jarvis-line", "1.0"));
    }
    #[test]
    fn product_versions_match_and_unrelated_tag_is_rejected() {
        run(&["version".into()]).unwrap();
        assert!(run(&["version".into(), "v0.0.0-wrong".into()]).is_err());
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let info = plist::Value::from_file(root.join("apps/macos/JarvisLine/Resources/Info.plist"))
            .unwrap();
        let version = info.as_dictionary().unwrap()["CFBundleShortVersionString"]
            .as_string()
            .unwrap();
        run(&["version".into(), format!("macos-v{version}")]).unwrap();
        for tag in [
            "v1.4.0",
            "linux-v0.0.0",
            "windows-v0.0.0",
            "other-v1.5.0",
            "macos-v1.5.0-rc.1",
        ] {
            assert!(run(&["version".into(), tag.into()]).is_err());
        }
    }
}
