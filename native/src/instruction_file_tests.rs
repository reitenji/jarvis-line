use super::install;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;

fn fixture() -> tempfile::TempDir {
    #[cfg(target_os = "linux")]
    if let Ok(dir) = tempfile::tempdir_in("/dev/shm") {
        return dir;
    }
    tempfile::tempdir().unwrap()
}

#[test]
fn replacement_keeps_owner_group_and_mode() {
    let dir = fixture();
    let path = dir.path().join("instructions");
    fs::write(&path, "original").unwrap();
    // Exercise a non-default group when the test user has one.
    let parent_gid = fs::metadata(dir.path()).unwrap().gid();
    let groups = std::process::Command::new("id").arg("-G").output().unwrap();
    assert!(groups.status.success());
    if let Some(gid) = std::str::from_utf8(&groups.stdout)
        .unwrap()
        .split_whitespace()
        .map(|word| word.parse::<u32>().unwrap())
        .find(|&gid| gid != parent_gid && gid != unsafe { libc::getegid() })
    {
        std::os::unix::fs::chown(&path, None, Some(gid)).unwrap();
    }
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
    let before = fs::metadata(&path).unwrap();
    assert!(install(&path, "addition", false).unwrap());
    let after = fs::metadata(&path).unwrap();
    assert_eq!(
        (after.uid(), after.gid(), after.mode()),
        (before.uid(), before.gid(), before.mode())
    );
    assert_eq!(fs::read_to_string(path).unwrap(), "original\n\naddition\n");
}

#[cfg(target_os = "macos")]
fn set_acl(path: &Path, inheritable: bool) {
    let entry = if inheritable {
        "everyone allow readattr,file_inherit"
    } else {
        "everyone allow readattr"
    };
    assert!(std::process::Command::new("/bin/chmod")
        .args(["+a", entry])
        .arg(path)
        .status()
        .unwrap()
        .success());
}

#[cfg(target_os = "linux")]
fn set_acl(path: &Path, inheritable: bool) {
    use std::os::fd::AsRawFd;
    let f = fs::File::open(path).unwrap();
    let name = if inheritable {
        c"system.posix_acl_default"
    } else {
        c"system.posix_acl_access"
    };
    // Linux POSIX ACL xattr v2: owner, named user, group, mask, other.
    let mut bytes = 2u32.to_le_bytes().to_vec();
    for (tag, perm, id) in [
        (1u16, 6u16, u32::MAX),
        (2, 4, 12345),
        (4, 4, u32::MAX),
        (16, 4, u32::MAX),
        (32, 0, u32::MAX),
    ] {
        bytes.extend(tag.to_le_bytes());
        bytes.extend(perm.to_le_bytes());
        bytes.extend(id.to_le_bytes());
    }
    assert_eq!(
        unsafe {
            libc::fsetxattr(
                f.as_raw_fd(),
                name.as_ptr(),
                bytes.as_ptr().cast(),
                bytes.len(),
                0,
            )
        },
        0,
        "{}",
        std::io::Error::last_os_error()
    );
}

fn expect_refusal(inherit: bool) {
    let dir = fixture();
    let path = dir.path().join("instructions");
    fs::write(&path, "original").unwrap();
    set_acl(if inherit { dir.path() } else { &path }, inherit);
    let before = fs::metadata(&path).unwrap();
    assert!(install(&path, "addition", false)
        .unwrap_err()
        .to_string()
        .contains("ACL"));
    assert_eq!(fs::metadata(&path).unwrap().ino(), before.ino());
    assert_eq!(fs::read_to_string(&path).unwrap(), "original");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn refuses_original_acl() {
    expect_refusal(false);
}

#[test]
fn refuses_inherited_staging_acl() {
    expect_refusal(true);
}
