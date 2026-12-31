//! Read CoreAudio's render-device UIDs without changing the system output.
use std::{
    ffi::{c_char, c_void, CStr},
    mem::size_of,
    ptr,
};

#[repr(C)]
struct Address {
    selector: u32,
    scope: u32,
    element: u32,
}

impl Address {
    const fn global(selector: &[u8; 4]) -> Self {
        Self {
            selector: u32::from_be_bytes(*selector),
            scope: u32::from_be_bytes(*b"glob"),
            element: 0,
        }
    }
}

const SYSTEM: u32 = 1;
const DEVICES: Address = Address::global(b"dev#");
const OUTPUT_STREAMS: Address = Address {
    scope: u32::from_be_bytes(*b"outp"),
    ..Address::global(b"stm#")
};
const NAME: Address = Address::global(b"lnam");
const UID: Address = Address::global(b"uid ");
const ALIVE: Address = Address::global(b"livn");

#[link(name = "CoreAudio", kind = "framework")]
extern "C" {
    fn AudioObjectGetPropertyDataSize(
        object: u32,
        address: *const Address,
        qualifier_len: u32,
        qualifier: *const c_void,
        len: *mut u32,
    ) -> i32;
    fn AudioObjectGetPropertyData(
        object: u32,
        address: *const Address,
        qualifier_len: u32,
        qualifier: *const c_void,
        len: *mut u32,
        data: *mut c_void,
    ) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFStringGetCString(
        string: *const c_void,
        buffer: *mut c_char,
        size: isize,
        encoding: u32,
    ) -> u8;
    fn CFRelease(object: *const c_void);
}

fn size(id: u32, property: &Address) -> Option<u32> {
    let mut len = 0;
    // SAFETY: all queried properties take no qualifier and return a UInt32 size.
    let status = unsafe { AudioObjectGetPropertyDataSize(id, property, 0, ptr::null(), &mut len) };
    (status == 0).then_some(len)
}

fn scalar(id: u32, property: &Address) -> Option<u32> {
    let mut value = 0u32;
    let mut len = size_of::<u32>() as u32;
    // SAFETY: DeviceIsAlive and DefaultOutputDevice both return a UInt32.
    let status = unsafe {
        AudioObjectGetPropertyData(
            id,
            property,
            0,
            ptr::null(),
            &mut len,
            ptr::addr_of_mut!(value).cast(),
        )
    };
    (status == 0 && len == size_of::<u32>() as u32 && value != 0).then_some(value)
}

pub(super) fn default_uid() -> Option<String> {
    // Media output, not the separate system-effects device.
    let id = scalar(SYSTEM, &Address::global(b"dOut"))?;
    string(id, &UID)
}

fn string(id: u32, property: &Address) -> Option<String> {
    let mut raw: *const c_void = ptr::null();
    let mut len = size_of::<*const c_void>() as u32;
    const UTF8: u32 = 0x0800_0100;
    let mut buf = [0 as c_char; 4096];
    // SAFETY: both UID and NAME return a caller-owned CFStringRef. The
    // conversion writes a NUL-terminated string only when successful.
    unsafe {
        if AudioObjectGetPropertyData(
            id,
            property,
            0,
            ptr::null(),
            &mut len,
            ptr::addr_of_mut!(raw).cast(),
        ) != 0
            || raw.is_null()
        {
            return None;
        }
        let ok = CFStringGetCString(raw, buf.as_mut_ptr(), buf.len() as isize, UTF8);
        CFRelease(raw);
        if ok == 0 {
            return None;
        }
        CStr::from_ptr(buf.as_ptr())
            .to_str()
            .ok()
            .map(str::to_owned)
    }
}

pub(super) fn devices() -> Result<Vec<(String, String)>, String> {
    let unavailable = "CoreAudio outputs unavailable";
    let mut len = size(SYSTEM, &DEVICES)
        .filter(|&n| n <= 65536 && n.is_multiple_of(4))
        .ok_or(unavailable)?;
    if len == 0 {
        return Ok(Vec::new());
    }
    let mut devices = vec![0u32; len as usize / 4];
    // SAFETY: DEVICES is an array of AudioDeviceID (UInt32); the in/out length
    // matches the initialized storage even if the device list changes.
    if unsafe {
        AudioObjectGetPropertyData(
            SYSTEM,
            &DEVICES,
            0,
            ptr::null(),
            &mut len,
            devices.as_mut_ptr().cast(),
        )
    } != 0
    {
        return Err(unavailable.into());
    }
    Ok(devices
        .into_iter()
        .take(len as usize / 4)
        .filter_map(|id| {
            if scalar(id, &ALIVE).is_none() || size(id, &OUTPUT_STREAMS)? == 0 {
                return None;
            }
            Some((string(id, &UID)?, string(id, &NAME)?))
        })
        .collect())
}
