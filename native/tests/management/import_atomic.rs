use super::*;
use std::os::unix::fs::symlink;

#[test]
fn changed_input_and_a_late_destination_do_not_publish_staged_files() {
    let root = tempfile::Builder::new()
        .prefix("jl-import-test-")
        .tempdir()
        .unwrap();
    let h = root.path().canonicalize().unwrap();
    let parent = support_parent(&h, true).unwrap().unwrap();
    let d = parent.dir(SUPPORT_NAME, true).unwrap().unwrap().0;
    d.private("config.json", br#"{"volume":0.4}"#).unwrap();
    let (original, snapshot) = source(&h, &parent, &d).unwrap();
    let next = br#"{"volume":0.6}"#;
    let failed = stage(&parent, &original, || {
        d.replace("config.json", next)?;
        if source(&h, &parent, &d)?.1 != snapshot {
            return Err(CHANGED.into());
        }
        Ok(())
    });
    assert!(failed.is_err());
    assert_eq!(disk::names(&parent.0).unwrap(), [SUPPORT_NAME]);
    assert_eq!(d.read("config.json").unwrap().unwrap().0, next);
    let failed = stage(&parent, &original, || {
        parent.private(TARGET, b"later writer").unwrap();
        Ok(())
    });
    assert!(failed.is_err());
    assert_eq!(parent.read(TARGET).unwrap().unwrap().0, b"later writer");
    assert_eq!(disk::names(&parent.0).unwrap().len(), 2);
    // A redirect to the same inode is still a change to the trust boundary.
    std::fs::rename(h.join("Library"), h.join("moved")).unwrap();
    symlink(h.join("moved"), h.join("Library")).unwrap();
    assert!(source(&h, &parent, &d).is_err());
}

#[test]
fn an_interruption_before_publication_leaves_the_old_profile_usable() {
    const CHILD: &str = "JL_TEST_IMPORT_EXIT";
    if let Some(root) = std::env::var_os(CHILD) {
        let root = PathBuf::from(root);
        assert!(root
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("jl-import-test-"));
        let parent = support_parent(&root, false).unwrap().unwrap();
        stage(&parent, br#"{"volume":0.5}"#, || std::process::exit(73)).unwrap();
        panic!("missed interruption");
    }
    let root = tempfile::Builder::new()
        .prefix("jl-import-test-")
        .tempdir()
        .unwrap();
    let h = root.path().canonicalize().unwrap();
    let parent = support_parent(&h, true).unwrap().unwrap();
    let d = parent.dir(SUPPORT_NAME, true).unwrap().unwrap().0;
    d.private("config.json", br#"{"volume":0.3}"#).unwrap();
    let review = run(&h, None).unwrap();
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .env_clear()
        .env(CHILD, &h)
        .env("HOME", &h)
        .args(["--exact", std::thread::current().name().unwrap()])
        .output()
        .unwrap();
    assert_eq!(child.status.code(), Some(73));
    assert!(!parent.1.join(TARGET).exists());
    assert_eq!(read(&h, false).unwrap().0["volume"], 0.3);
    let hidden = disk::names(&parent.0)
        .unwrap()
        .into_iter()
        .find(|n| n != SUPPORT_NAME)
        .unwrap();
    let untouched = parent.1.join(hidden).join("config.json");
    assert_eq!(std::fs::read(&untouched).unwrap(), br#"{"volume":0.5}"#);
    assert_eq!(run(&h, review["proof"].as_str()).unwrap()["staged"], true);
    assert_eq!(std::fs::read(untouched).unwrap(), br#"{"volume":0.5}"#);
    assert_eq!(read(&h, false).unwrap().0["volume"], 0.3);
    assert!(!d.1.join(MARKER).exists());
}
