//! WinMM addresses render endpoints by transient index. Persist the endpoint
//! ID, then resolve and check it again on the opened handle before any write.
use std::{
    io,
    mem::size_of,
    ptr, thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::Media::{
    Audio::*,
    Multimedia::{DRV_QUERYFUNCTIONINSTANCEID, DRV_QUERYFUNCTIONINSTANCEIDSIZE},
};

fn endpoint(index: u32) -> Option<String> {
    let mut bytes = 0u32;
    // SAFETY: these two messages require a waveOut device number cast to a
    // handle. The first returns a DWORD byte count, including the UTF-16 NUL.
    unsafe {
        if waveOutMessage(
            index as HWAVEOUT,
            DRV_QUERYFUNCTIONINSTANCEIDSIZE,
            ptr::addr_of_mut!(bytes) as usize,
            0,
        ) != 0
            || !(4..=4096).contains(&bytes)
            || !bytes.is_multiple_of(2)
        {
            return None;
        }
        let mut id = vec![0u16; bytes as usize / 2];
        if waveOutMessage(
            index as HWAVEOUT,
            DRV_QUERYFUNCTIONINSTANCEID,
            id.as_mut_ptr() as usize,
            bytes as usize,
        ) != 0
        {
            return None;
        }
        String::from_utf16(&id[..id.iter().position(|&v| v == 0)?]).ok()
    }
}

pub(super) fn devices() -> impl Iterator<Item = (String, String)> {
    // SAFETY: the OS reports the index range; each caps buffer is fully writable.
    (0..unsafe { waveOutGetNumDevs() }).filter_map(|i| {
        let id = endpoint(i)?;
        let mut caps = WAVEOUTCAPSW::default();
        if unsafe { waveOutGetDevCapsW(i as usize, &mut caps, size_of::<WAVEOUTCAPSW>() as u32) }
            != 0
        {
            return None;
        }
        let name = caps.szPname;
        let len = name.iter().position(|&v| v == 0).unwrap_or(name.len());
        Some((id, String::from_utf16_lossy(&name[..len])))
    })
}

fn unavailable() -> io::Error {
    io::Error::other("selected audio output unavailable")
}

pub(super) fn resolve(
    id: &str,
    count: u32,
    query: impl Fn(u32) -> Option<String>,
) -> io::Result<u32> {
    (0..count)
        .find(|&i| !id.is_empty() && query(i).as_deref() == Some(id))
        .ok_or_else(unavailable)
}

/// Play one validated WAV in the disposable, job-controlled native-play child.
/// Only the PCM portion starting at `offset` is sent to WinMM.
pub fn play_pcm(
    id: &str,
    spec: hound::WavSpec,
    mut bytes: Vec<u8>,
    offset: usize,
) -> io::Result<()> {
    let data = bytes.get_mut(offset..).ok_or_else(unavailable)?;
    if !(1..=2).contains(&spec.channels)
        || !(8000..=192000).contains(&spec.sample_rate)
        || spec.bits_per_sample != 16
        || spec.sample_format != hound::SampleFormat::Int
        || data.is_empty()
        || data.len() > 16 * 1024 * 1024
    {
        return Err(io::Error::other("invalid audio format"));
    }
    let align = spec.channels * 2;
    let format = WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_PCM as u16,
        nChannels: spec.channels,
        nSamplesPerSec: spec.sample_rate,
        nAvgBytesPerSec: spec.sample_rate * u32::from(align),
        nBlockAlign: align,
        wBitsPerSample: 16,
        cbSize: 0,
    };
    let mut header = Box::new(WAVEHDR {
        lpData: data.as_mut_ptr(),
        dwBufferLength: data.len() as u32,
        ..WAVEHDR::default()
    });
    let h = ptr::addr_of_mut!(*header);
    let size = size_of::<WAVEHDR>() as u32;
    // SAFETY: the format is complete. The boxed header and PCM allocation
    // remain live at stable addresses until WinMM gives the buffer back.
    unsafe {
        let index = resolve(id, waveOutGetNumDevs(), endpoint)?;
        let mut out = ptr::null_mut();
        if waveOutOpen(&mut out, index, &format, 0, 0, CALLBACK_NULL) != 0 {
            return Err(unavailable());
        }
        let mut actual = WAVE_MAPPER;
        if waveOutGetID(out, &mut actual) != 0
            || actual != index
            || endpoint(actual).as_deref() != Some(id)
            || waveOutPrepareHeader(out, h, size) != 0
        {
            waveOutClose(out);
            return Err(unavailable());
        }
        let started = waveOutWrite(out, h, size) == 0;
        let deadline = Instant::now() + Duration::from_secs(63);
        // Never race on driver-owned header flags. An unprepare attempt returns
        // WAVERR_STILLPLAYING until the device has finished using the buffer.
        loop {
            match waveOutUnprepareHeader(out, h, size) {
                0 => break,
                WAVERR_STILLPLAYING if started && Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(10));
                }
                _ => {
                    waveOutReset(out);
                    if waveOutUnprepareHeader(out, h, size) != 0 {
                        // A broken driver may still hold these pointers. The
                        // one-shot child reclaims the allocations on exit.
                        std::mem::forget(header);
                        std::mem::forget(bytes);
                    }
                    waveOutClose(out);
                    return Err(unavailable());
                }
            }
        }
        if waveOutClose(out) != 0 || !started {
            return Err(unavailable());
        }
    }
    Ok(())
}
