use std::f64::consts::TAU;

const SAMPLE_RATE: u32 = 24_000;
const FRAME_COUNT: usize = SAMPLE_RATE as usize * 360 / 1000;
const DATA_SIZE: usize = FRAME_COUNT * 2;
const WAV_SIZE: usize = 44 + DATA_SIZE;

fn tone(time: f64, start: f64, duration: f64, frequency: f64) -> f64 {
    let t = time - start;
    if !(0.0..duration).contains(&t) {
        return 0.0;
    }
    let attack = (t / 0.012).min(1.0);
    let release = ((duration - t) / 0.065).min(1.0);
    (TAU * frequency * t).sin() * attack * release * (-2.4 * t / duration).exp()
}

/// Write a mono PCM16 WAV. Returns the byte count, or zero without writing
/// for a non-normalized volume, null pointer, or insufficient capacity.
///
/// # Safety
/// For a valid volume and sufficient capacity, a non-null `out` must point to
/// an exclusively writable allocation of at least `WAV_SIZE` bytes.
#[no_mangle]
pub unsafe extern "C" fn jarvis_line_chime_wav(
    volume: f64,
    out: *mut u8,
    capacity: usize,
) -> usize {
    if !(0.0..=1.0).contains(&volume) || out.is_null() || capacity < WAV_SIZE {
        return 0;
    }

    let wav = render("rise", volume);
    // The caller owns the destination; no Rust allocation crosses the ABI.
    unsafe { out.copy_from_nonoverlapping(wav.as_ptr(), WAV_SIZE) };
    WAV_SIZE
}

pub fn render(name: &str, volume: f64) -> [u8; WAV_SIZE] {
    let mut wav = [0u8; WAV_SIZE];
    wav[..4].copy_from_slice(b"RIFF");
    wav[4..8].copy_from_slice(&((WAV_SIZE - 8) as u32).to_le_bytes());
    wav[8..16].copy_from_slice(b"WAVEfmt ");
    wav[16..20].copy_from_slice(&16u32.to_le_bytes());
    wav[20..22].copy_from_slice(&1u16.to_le_bytes()); // PCM
    wav[22..24].copy_from_slice(&1u16.to_le_bytes()); // mono
    wav[24..28].copy_from_slice(&SAMPLE_RATE.to_le_bytes());
    wav[28..32].copy_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    wav[32..34].copy_from_slice(&2u16.to_le_bytes()); // block alignment
    wav[34..36].copy_from_slice(&16u16.to_le_bytes());
    wav[36..40].copy_from_slice(b"data");
    wav[40..44].copy_from_slice(&(DATA_SIZE as u32).to_le_bytes());

    for (i, frame) in wav[44..].as_chunks_mut::<2>().0.iter_mut().enumerate() {
        let time = i as f64 / f64::from(SAMPLE_RATE);
        let signal = match name {
            "glass" => tone(time, 0., 0.35, 880.) + 0.18 * tone(time, 0., 0.19, 1760.),
            "tap" => tone(time, 0., 0.10, 440.) + 0.26 * tone(time, 0., 0.06, 660.),
            "drop" => 0.72 * tone(time, 0., 0.18, 740.) + 0.72 * tone(time, 0.10, 0.24, 494.),
            _ => 0.72 * tone(time, 0.0, 0.22, 523.25) + 0.72 * tone(time, 0.095, 0.235, 659.25),
        };
        let sample = (signal * 0.12 * volume).clamp(-1.0, 1.0);
        frame.copy_from_slice(&((sample * 32767.0).round_ties_even() as i16).to_le_bytes());
    }
    wav
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_inputs_without_writing() {
        let mut out = [0xa5; WAV_SIZE];
        unsafe {
            assert_eq!(
                jarvis_line_chime_wav(1.0, std::ptr::null_mut(), WAV_SIZE),
                0
            );
            assert_eq!(
                jarvis_line_chime_wav(1.0, out.as_mut_ptr(), WAV_SIZE - 1),
                0
            );
            for volume in [f64::NAN, f64::INFINITY, -0.1, 1.1] {
                assert_eq!(jarvis_line_chime_wav(volume, out.as_mut_ptr(), WAV_SIZE), 0);
            }
        }
        assert!(out.iter().all(|&byte| byte == 0xa5));
    }
}

#[test]
fn notification_tones_are_distinct_bounded_and_silent_when_muted() {
    let mut outputs = std::collections::HashSet::new();
    for tone in crate::speech_profiles::TONES {
        let wav = render(tone, 1.);
        assert_eq!(&wav[..4], b"RIFF");
        assert!(wav[44..].iter().any(|&b| b != 0));
        assert!(render(tone, 0.)[44..].iter().all(|&b| b == 0));
        assert!(outputs.insert(wav.to_vec()));
    }
}
