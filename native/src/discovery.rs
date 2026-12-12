//! Walk session metadata once per refresh. Only matching paths cross the ABI.

use std::ffi::{c_char, CStr};
use std::fs;
use std::path::{Path, PathBuf};
use std::slice;
use std::time::UNIX_EPOCH;

#[cfg(unix)]
use std::os::unix::ffi::OsStrExt;
#[cfg(windows)]
use std::os::windows::{ffi::OsStrExt, ffi::OsStringExt, fs::MetadataExt};

pub fn walk(
    dir: &Path,
    ids: &[&str],
    cutoff: f64,
    remaining: &mut usize,
    depth: u32,
    emit: &mut impl FnMut(&Path, f64, bool) -> bool,
) {
    walk_observed(dir, ids, cutoff, remaining, depth, &mut |_, _| {}, emit);
}

/// Observe directory metadata during the same bounded walk as the candidate scan.
pub fn walk_observed(
    dir: &Path,
    ids: &[&str],
    cutoff: f64,
    remaining: &mut usize,
    depth: u32,
    directory: &mut impl FnMut(&Path, &fs::Metadata),
    emit: &mut impl FnMut(&Path, f64, bool) -> bool,
) {
    let Ok(info) = fs::symlink_metadata(dir) else {
        return;
    };
    if !info.is_dir() {
        return;
    }
    #[cfg(windows)]
    if info.file_attributes() & 0x400 != 0 {
        return; // FILE_ATTRIBUTE_REPARSE_POINT includes directory junctions.
    }
    let Ok(mut entries) = fs::read_dir(dir) else {
        return;
    };
    directory(dir, &info);
    while *remaining > 0 {
        let Some(entry) = entries.next() else { break };
        *remaining -= 1;
        let Ok(entry) = entry else { continue };
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            if depth > 0 && *remaining > 0 {
                walk_observed(
                    &entry.path(),
                    ids,
                    cutoff,
                    remaining,
                    depth - 1,
                    directory,
                    emit,
                );
            }
            continue;
        }
        let filename = entry.file_name();
        let name = filename.to_string_lossy();
        #[cfg(windows)]
        let name = name.to_lowercase();
        let Some(stem) = name.strip_suffix(".jsonl") else {
            continue;
        };
        let active = ids.iter().any(|id| stem.contains(id));
        if !active && cutoff == f64::INFINITY {
            continue;
        }
        let path = entry.path();
        let Ok(info) = fs::metadata(&path) else {
            continue;
        };
        if !info.is_file() {
            continue;
        }
        let Ok(modified) = info.modified() else {
            continue;
        };
        let seconds = match modified.duration_since(UNIX_EPOCH) {
            Ok(duration) => duration.as_secs_f64(),
            Err(error) => -error.duration().as_secs_f64(),
        };
        if (active || seconds >= cutoff) && !emit(&path, seconds, active) {
            *remaining = 0;
        }
    }
}

#[cfg(unix)]
fn decode_path(bytes: &[u8]) -> Option<PathBuf> {
    Some(PathBuf::from(std::ffi::OsStr::from_bytes(bytes)))
}

#[cfg(windows)]
fn decode_path(bytes: &[u8]) -> Option<PathBuf> {
    let (units, trailing) = bytes.as_chunks::<2>();
    if !trailing.is_empty() {
        return None;
    }
    let wide: Vec<_> = units.iter().copied().map(u16::from_le_bytes).collect();
    Some(PathBuf::from(std::ffi::OsString::from_wide(&wide)))
}

type Visit = extern "C" fn(*const u8, usize, f64, bool) -> bool;

/// Paths are native bytes on Unix and UTF-16LE bytes on Windows. Positive
/// infinity selects active threads only. Returning false from visit stops the walk.
///
/// # Safety
/// root must be readable for len bytes and ids must be a NUL-terminated ASCII
/// list of sanitized IDs separated by newlines. Callback paths are borrowed
/// only for the duration of that call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn jarvis_line_discover_sessions_v1(
    root: *const u8,
    len: usize,
    ids: *const c_char,
    cutoff: f64,
    mut budget: usize,
    depth: u32,
    visit: Visit,
) {
    if root.is_null() || ids.is_null() || budget == 0 {
        return;
    }
    let Some(root) = decode_path(unsafe { slice::from_raw_parts(root, len) }) else {
        return;
    };
    let Ok(ids) = unsafe { CStr::from_ptr(ids) }.to_str() else {
        return;
    };
    let ids: Vec<_> = ids.split_ascii_whitespace().collect();
    walk(
        &root,
        &ids,
        cutoff,
        &mut budget,
        depth.min(64),
        &mut |path, modified, active| {
            #[cfg(unix)]
            let bytes = path.as_os_str().as_bytes();
            #[cfg(windows)]
            let bytes: Vec<u8> = path
                .as_os_str()
                .encode_wide()
                .flat_map(u16::to_le_bytes)
                .collect();
            visit(bytes.as_ptr(), bytes.len(), modified, active)
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::SystemTime;

    struct Tree(PathBuf);

    impl Tree {
        fn new(label: &str) -> Self {
            let time = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let root = std::env::temp_dir().join(format!(
                "jl-discovery-{}-{label}-{time}",
                std::process::id()
            ));
            fs::create_dir(&root).unwrap();
            Self(root)
        }

        fn scan(&self, cutoff: f64, mut budget: usize, depth: u32) -> Vec<(PathBuf, bool)> {
            let mut found = Vec::new();
            walk(
                &self.0,
                &["active"],
                cutoff,
                &mut budget,
                depth,
                &mut |p, _, active| {
                    found.push((p.to_owned(), active));
                    true
                },
            );
            found.sort();
            found
        }
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn filters_metadata_without_opening_transcripts() {
        let tree = Tree::new("filter");
        let active = tree.0.join("active.jsonl");
        let other = tree.0.join("other.jsonl");
        for name in [&active, &other, &tree.0.join("active.txt")] {
            fs::File::create(name).unwrap();
        }
        fs::create_dir(tree.0.join("active-dir.jsonl")).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&tree.0, tree.0.join("loop")).unwrap();
            std::os::unix::fs::symlink(tree.0.join("gone"), tree.0.join("broken.jsonl")).unwrap();
        }
        assert_eq!(
            tree.scan(f64::INFINITY, 100, 5),
            vec![(active.clone(), true)]
        );
        assert_eq!(tree.scan(0.0, 100, 5), vec![(active, true), (other, false)]);
    }

    #[test]
    fn budgets_apply_across_directory_boundaries() {
        let tree = Tree::new("budget");
        let nested = tree.0.join("day");
        fs::create_dir(&nested).unwrap();
        fs::File::create(nested.join("active.jsonl")).unwrap();
        assert!(tree.scan(0.0, 1, 5).is_empty());
        assert!(tree.scan(0.0, 10, 0).is_empty());
        assert_eq!(tree.scan(0.0, 2, 1).len(), 1);
    }
}
