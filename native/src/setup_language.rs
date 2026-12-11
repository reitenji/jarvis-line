fn letter(c: char) -> bool {
    #[cfg(target_os = "macos")]
    {
        #[link(name = "CoreFoundation", kind = "framework")]
        extern "C" {
            fn CFCharacterSetGetPredefined(id: i32) -> *const libc::c_void;
            fn CFCharacterSetIsLongCharacterMember(set: *const libc::c_void, ch: u32) -> u8;
        }
        unsafe {
            CFCharacterSetIsLongCharacterMember(CFCharacterSetGetPredefined(5), c as u32) != 0
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        c.is_alphabetic()
    }
}
pub(crate) fn language(raw: &str) -> Result<String, String> {
    if raw.chars().any(char::is_control) {
        return Err("language name is invalid".into());
    }
    let s = raw.trim();
    if s.is_empty() || s.len() <= 3 && s.bytes().all(|b| b.is_ascii_alphabetic()) {
        return Err("use a full language name, for example \"English\" or \"Turkish\"".into());
    }
    if s.chars().count() > 80 {
        return Err("language name is invalid".into());
    }
    if !s.chars().all(|c| letter(c) || " -'\u{2019}()".contains(c)) {
        return Err("language name contains unsupported characters".into());
    }
    Ok(match s.to_lowercase().as_str() {
        "english" => "English",
        "turkish" => "Turkish",
        _ => s,
    }
    .into())
}
