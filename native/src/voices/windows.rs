use super::Result;
use std::ffi::{CString, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::ptr;
use windows_sys::Win32::{
    Globalization::*, Storage::FileSystem::GetShortPathNameW, System::Com::CoTaskMemFree,
    UI::Shell::SHGetKnownFolderPath,
};

pub(super) fn known_folder(id: &windows_sys::core::GUID) -> Result<PathBuf> {
    let mut raw = ptr::null_mut();
    let status = unsafe { SHGetKnownFolderPath(id, 0, ptr::null_mut(), &mut raw) };
    if status < 0 || raw.is_null() {
        unsafe { CoTaskMemFree(raw.cast()) };
        return Err(format!("Windows known folder unavailable ({status:#x})").into());
    }
    // SHGetKnownFolderPath returns a COM-allocated, nul-terminated UTF-16 string.
    let path = unsafe {
        let mut len = 0;
        while *raw.add(len) != 0 {
            len += 1;
        }
        let p = OsString::from_wide(std::slice::from_raw_parts(raw, len));
        CoTaskMemFree(raw.cast());
        PathBuf::from(p)
    };
    if !path.is_absolute() {
        return Err("invalid Windows known folder".into());
    }
    Ok(path)
}

// The wheel's eSpeak C API takes an ANSI path, not the UTF-16 path used by ORT.
pub(super) fn data_path(path: &Path) -> Result<CString> {
    fn encode(wide: &[u16]) -> Option<CString> {
        let mut text = String::from_utf16(wide).ok()?;
        if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
            text = format!(r"\\{unc}");
        } else if let Some(dos) = text.strip_prefix(r"\\?\") {
            text = dos.to_owned();
        }
        if unsafe { GetACP() } == CP_UTF8 {
            return CString::new(text).ok();
        }
        let wide: Vec<u16> = text.encode_utf16().collect();
        let mut bytes = vec![0; wide.len() * 4];
        let mut loss = 0;
        let n = unsafe {
            WideCharToMultiByte(
                CP_ACP,
                WC_NO_BEST_FIT_CHARS,
                wide.as_ptr(),
                wide.len().try_into().ok()?,
                bytes.as_mut_ptr(),
                bytes.len().try_into().ok()?,
                ptr::null(),
                &mut loss,
            )
        };
        if n == 0 || loss != 0 {
            return None;
        }
        bytes.truncate(n as usize);
        CString::new(bytes).ok()
    }
    let mut wide: Vec<_> = path.as_os_str().encode_wide().collect();
    if let Some(s) = encode(&wide) {
        return Ok(s);
    }
    wide.push(0);
    let n = unsafe { GetShortPathNameW(wide.as_ptr(), ptr::null_mut(), 0) };
    if n > 0 {
        let mut short = vec![0; n as usize];
        let len = unsafe { GetShortPathNameW(wide.as_ptr(), short.as_mut_ptr(), n) };
        if len > 0 && len < n {
            if let Some(s) = encode(&short[..len as usize]) {
                return Ok(s);
            }
        }
    }
    Err("eSpeak data path is not representable in the Windows code page; use a UTF-8 or representable runtime location".into())
}
