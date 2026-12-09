use std::{
    cmp::Ordering, ffi::OsStr, io, os::windows::ffi::OsStrExt, path::Path, process::Command, ptr,
};
use windows_sys::Win32::{
    Foundation::CloseHandle,
    Globalization::{CompareStringOrdinal, CSTR_GREATER_THAN, CSTR_LESS_THAN},
    System::Threading::{
        CreateProcessW, CREATE_UNICODE_ENVIRONMENT, DETACHED_PROCESS, PROCESS_INFORMATION,
        STARTUPINFOW,
    },
};

fn wide(s: &OsStr) -> io::Result<Vec<u16>> {
    let v: Vec<_> = s.encode_wide().collect();
    if v.contains(&0) {
        Err(super::invalid("NUL in resident launch parameter"))
    } else {
        Ok(v)
    }
}

// Windows environment keys are case-insensitive; retain the original UTF-16 values.
fn key_order(a: &[u16], b: &[u16]) -> Ordering {
    match unsafe { CompareStringOrdinal(a.as_ptr(), a.len() as i32, b.as_ptr(), b.len() as i32, 1) }
    {
        CSTR_LESS_THAN => Ordering::Less,
        CSTR_GREATER_THAN => Ordering::Greater,
        _ => Ordering::Equal,
    }
}
fn environment(cmd: &Command) -> io::Result<Vec<u16>> {
    let mut vars = std::env::vars_os()
        .map(|(k, v)| Ok((wide(&k)?, wide(&v)?)))
        .collect::<io::Result<Vec<_>>>()?;
    for (k, v) in cmd.get_envs() {
        let key = wide(k)?;
        vars.retain(|(k, _)| !key_order(k, &key).is_eq());
        if let Some(value) = v {
            vars.push((key, wide(value)?));
        }
    }
    vars.sort_unstable_by(|(a, _), (b, _)| key_order(a, b));
    let mut block = Vec::new();
    for (k, v) in vars {
        block.extend(k);
        block.push(b'=' as u16);
        block.extend(v);
        block.push(0);
    }
    block.push(0);
    Ok(block)
}

pub(super) fn spawn(cmd: &Command) -> io::Result<u32> {
    let mut exe = wide(cmd.get_program())?;
    if !Path::new(cmd.get_program()).is_absolute() || exe.contains(&(b'"' as u16)) {
        return Err(super::invalid("absolute resident executable required"));
    }
    let mut line = vec![b'"' as u16];
    line.extend_from_slice(&exe);
    line.push(b'"' as u16);
    exe.push(0);
    // Only fixed internal mode names (and fixed harness switches) are accepted.
    for arg in cmd.get_args() {
        let token = arg
            .to_str()
            .filter(|s| {
                !s.is_empty()
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            })
            .ok_or_else(|| super::invalid("invalid resident argument"))?;
        line.push(b' ' as u16);
        line.extend(token.encode_utf16());
    }
    line.push(0);
    let env = environment(cmd)?;
    let startup = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        ..Default::default()
    };
    let mut pi = PROCESS_INFORMATION::default();
    // Redirecting the three standard streams alone leaves other inherited pipe
    // writers open in a resident. The calling shell would never see EOF.
    let ok = unsafe {
        CreateProcessW(
            exe.as_ptr(),
            line.as_mut_ptr(),
            ptr::null(),
            ptr::null(),
            0,
            DETACHED_PROCESS | CREATE_UNICODE_ENVIRONMENT,
            env.as_ptr().cast(),
            ptr::null(),
            &startup,
            &mut pi,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    unsafe {
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
    }
    Ok(pi.dwProcessId)
}
