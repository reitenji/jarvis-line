#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::os::fd::AsRawFd;
use std::{fs::File, io};

#[cfg(target_os = "macos")]
pub(super) fn require_absent(file: &File) -> io::Result<()> {
    unsafe extern "C" {
        fn acl_get_fd_np(fd: libc::c_int, kind: libc::c_int) -> *mut libc::c_void;
        fn acl_free(acl: *mut libc::c_void) -> libc::c_int;
    }
    const ACL_TYPE_EXTENDED: libc::c_int = 0x100;
    let acl = unsafe { acl_get_fd_np(file.as_raw_fd(), ACL_TYPE_EXTENDED) };
    if acl.is_null() {
        let error = io::Error::last_os_error();
        // Darwin reports ENOENT for an absent extended ACL on an open fd.
        return if error.raw_os_error() == Some(libc::ENOENT) {
            Ok(())
        } else {
            Err(error)
        };
    }
    unsafe { acl_free(acl) };
    Err(io::Error::other(
        "cannot replace instructions with an extended ACL",
    ))
}

#[cfg(target_os = "linux")]
pub(super) fn require_absent(file: &File) -> io::Result<()> {
    let fd = file.as_raw_fd();
    // ENODATA for a POSIX ACL says nothing about server-side or stacked ACLs.
    let mut stat = std::mem::MaybeUninit::<libc::statfs>::uninit();
    if unsafe { libc::fstatfs(fd, stat.as_mut_ptr()) } < 0 {
        return Err(io::Error::last_os_error());
    }
    if !matches!(
        unsafe { stat.assume_init() }.f_type as _,
        libc::EXT4_SUPER_MAGIC
            | libc::XFS_SUPER_MAGIC
            | libc::BTRFS_SUPER_MAGIC
            | libc::TMPFS_MAGIC
            | libc::F2FS_SUPER_MAGIC
    ) {
        return Err(io::Error::other(
            "cannot verify instruction ACLs on this filesystem",
        ));
    }
    if unsafe {
        libc::fgetxattr(
            fd,
            c"system.posix_acl_access".as_ptr(),
            std::ptr::null_mut(),
            0,
        )
    } < 0
    {
        let error = io::Error::last_os_error();
        return if error.raw_os_error() == Some(libc::ENODATA) {
            Ok(())
        } else {
            Err(error)
        };
    }
    Err(io::Error::other(
        "cannot replace instructions with a POSIX ACL",
    ))
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(super) fn require_absent(_: &File) -> io::Result<()> {
    Err(io::Error::other(
        "cannot verify instruction ACLs on this platform",
    ))
}
