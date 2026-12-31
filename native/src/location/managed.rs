//! Mutations for private model copies and disposable work directories only.
use super::*;
#[cfg(unix)]
use crate::voice_setup::disk;
const FOREIGN: &str = "Cannot verify ownership of the private folder. Its contents were kept.";
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

pub fn id(f: &File) -> R<String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let m = f.metadata().map_err(err)?;
        Ok(format!("{}:{}", m.dev(), m.ino()))
    }
    #[cfg(windows)]
    crate::windows::io::file_id(f)
}

pub fn private(dir: &Folder) -> R<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if dir.dir.0.metadata().map_err(err)?.mode() & 0o7777 != 0o700 {
            return Err(FOREIGN.into());
        }
    }
    #[cfg(windows)]
    win::require_private(&dir.path, true)?;
    dir.id()?;
    Ok(())
}
pub fn create(d: &Folder, name: &str) -> R<File> {
    #[cfg(unix)]
    return disk::new_file(&d.dir.0, name).map_err(err);
    #[cfg(windows)]
    return win::create_private_file(&d.path.join(name)).map_err(err);
}

pub fn file_id(d: &Folder, name: &str) -> R<String> {
    #[cfg(unix)]
    let f = {
        use std::os::unix::fs::MetadataExt;
        let f = disk::regular(&d.dir.0, name.as_ref()).map_err(err)?;
        if f.metadata().map_err(err)?.mode() & 0o7777 != 0o600 {
            return Err(FOREIGN.into());
        }
        f
    };
    #[cfg(windows)]
    let f = {
        let path = d.path.join(name);
        let f = win::source(&path)?.ok_or(FOREIGN)?;
        win::require_private(&path, false)?;
        f
    };
    self::id(&f)
}

pub fn remove_exact(d: &Folder, name: &str, expected: &str) -> R<()> {
    #[cfg(unix)]
    {
        if file_id(d, name)? != expected {
            return Err(FOREIGN.into());
        }
        d.dir.unlink(name, false).map_err(err)
    }
    #[cfg(windows)]
    win::retire_file(&d.path.join(name), |f| {
        if id(f)? == expected {
            Ok(())
        } else {
            Err(FOREIGN.into())
        }
    })
}

// Partial writes have no catalog entry. Discard only files this operation
// created, and keep the entire directory for inspection if any ID changed.
pub fn discard(root: &Folder, name: &str, identity: &str, owned: &[(&str, String)]) -> R<()> {
    let (d, _) = root.child(name, false)?;
    if d.id()? != identity || std::fs::read_dir(&d.path).map_err(err)?.count() != owned.len() {
        return Err(FOREIGN.into());
    }
    for (n, id) in owned {
        if file_id(&d, n)? != *id {
            return Err(FOREIGN.into());
        }
    }
    for (n, id) in owned {
        remove_exact(&d, n, id)?;
    }
    if d.id()? != identity {
        return Err(FOREIGN.into());
    }
    drop(d);
    #[cfg(unix)]
    root.dir.unlink(name, true).map_err(err)?;
    #[cfg(windows)]
    std::fs::remove_dir(root.path.join(name)).map_err(err)?;
    root.sync()
}
