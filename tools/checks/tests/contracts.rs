use serde_json::Value;
use std::{fs, path::Path};

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
}
fn json(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

#[test]
fn plugin_registration_points_at_the_shipped_hooks_and_setup_skill() {
    let market = json(&root().join(".agents/plugins/marketplace.json"));
    let entry = &market["plugins"][0];
    let dir = root().join(entry["source"]["path"].as_str().unwrap());
    let manifest = json(&dir.join("plugin.json"));
    assert_eq!(manifest["name"], entry["name"]);
    let ext = &manifest["extensions"]["com.openai"];
    assert!(dir.join(ext["onboardingSkill"].as_str().unwrap()).is_file());
    let hooks = json(&dir.join(ext["hooks"].as_str().unwrap()));
    assert_eq!(hooks["hooks"].as_object().unwrap().len(), 2);
    for event in ["SessionStart", "PermissionRequest"] {
        let hook = &hooks["hooks"][event][0]["hooks"][0];
        assert_eq!(hook["commandWindows"], "exit 0");
        assert_eq!(
            hook["command"],
            format!("/bin/sh \"${{PLUGIN_ROOT}}/hooks/dispatch.sh\" {event}")
        );
    }
}

#[test]
fn external_workflow_actions_are_pinned_and_no_step_uses_the_old_cli() {
    for file in fs::read_dir(root().join(".github/workflows")).unwrap() {
        let file = file.unwrap().path();
        let workflow = fs::read_to_string(&file).unwrap();
        for line in workflow.lines() {
            let line = line.trim_start().trim_start_matches("- ");
            if let Some(action) = line.strip_prefix("uses: ") {
                let reference = action.split_whitespace().next().unwrap();
                if !reference.starts_with("./") {
                    let (_, sha) = reference.split_once('@').expect("unversioned action");
                    assert!(
                        sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit()),
                        "{reference}"
                    );
                }
            }
            assert!(
                ![
                    "actions/setup-python",
                    "python scripts/",
                    "python3 -",
                    "pip install",
                    "pytest"
                ]
                .iter()
                .any(|s| line.contains(s)),
                "obsolete workflow dependency: {file:?}"
            );
        }
    }
}
