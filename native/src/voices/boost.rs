//! Speech gain with 5 ms lookahead. Chimes and external commands bypass this path.
use serde_json::Value;

// Approximate speech level in 400 ms blocks. Skip pauses so the next
// words don't get louder when a voice leaves long gaps.
fn speech_rms(pcm: &[i16], rate: u32) -> f32 {
    let mut power = 0.;
    let mut count = 0;
    for frame in pcm.chunks((rate as usize * 2 / 5).max(1)) {
        let energy = frame.iter().map(|&x| f64::from(x).powi(2)).sum::<f64>();
        if energy > 100_f64.powi(2) * frame.len() as f64 {
            power += energy;
            count += frame.len();
        }
    }
    (power / count.max(1) as f64).sqrt() as f32
}

pub(super) fn apply(pcm: &mut [i16], rate: u32, volume: f32, level: &Value) {
    let boost = match level.as_str() {
        Some("off") => 1.,
        Some("normal") => 1.2,
        Some("strong") => 1.45,
        _ => return,
    };
    if volume == 0. {
        pcm.fill(0);
        return;
    }
    // Keep the previous full-volume Strong calibration at 100% with Boost Off.
    let rms = speech_rms(pcm, rate);
    let gain = if rms == 0. {
        volume.min(1.) // Never amplify near-silence.
    } else {
        let reference = 0.205 * i16::MAX as f32;
        let target = (1.45 * reference / rms).min(8.);
        limited_gain(pcm, target, rate / 200, 0.08, 0.88, 0.);
        let trim = (reference / speech_rms(pcm, rate).max(1.)).min(1.);
        trim * volume * boost
    };
    if gain > 1. {
        // Reserve extra headroom for intersample peaks without lowering the reference.
        limited_gain(pcm, gain, rate / 500, 0.2, 0.76, 1.);
    } else {
        for sample in pcm {
            *sample = (f32::from(*sample) * gain).round() as i16;
        }
    }
}

fn limited_gain(pcm: &mut [i16], target: f32, block: u32, release: f32, ceiling: f32, floor: f32) {
    let ceiling = ceiling * i16::MAX as f32;
    let block = block.max(1) as usize;
    let limit = |samples: &[i16]| {
        let peak = samples.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
        target.min((ceiling / f32::from(peak.max(1))).max(floor))
    };
    let mut blocks = pcm.chunks_mut(block).peekable();
    let mut gain = target;
    while let Some(samples) = blocks.next() {
        let max_gain = limit(samples);
        gain = gain.min(max_gain);
        // Both ends of the ramp respect this block's peak.
        let next = blocks.peek().map_or(target, |s| limit(s));
        let end = max_gain.min(next).min(gain + (target - gain) * release);
        let step = (end - gain) / samples.len() as f32;
        for (i, sample) in samples.iter_mut().enumerate() {
            *sample = (f32::from(*sample) * (gain + i as f32 * step)).round() as i16;
        }
        gain = end;
    }
}

#[cfg(target_os = "macos")]
pub fn system_wav(bytes: &[u8], level: &Value, volume: f32) -> Result<Vec<u8>, String> {
    if !crate::speech_profiles::valid_boost(level) || !(0.0..=1.0).contains(&volume) {
        return Err("Invalid assistant speech level".into());
    }
    let mut reader = hound::WavReader::new(bytes).map_err(|e| e.to_string())?;
    let spec = reader.spec();
    if spec.channels != 1
        || spec.bits_per_sample != 16
        || spec.sample_rate != 22050
        || reader.duration() > 60 * spec.sample_rate
        || reader.duration() == 0
    {
        return Err("Unsupported system voice sample".into());
    }
    let mut pcm = reader
        .samples::<i16>()
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    apply(&mut pcm, spec.sample_rate, volume, level);
    super::encode_pcm(spec.sample_rate, &pcm, false).map_err(|e| e.to_string())
}
