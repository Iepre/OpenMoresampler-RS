//! Audio file I/O (WAV / AIFF / AIFC) and high quality sample-rate conversion.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

#[derive(Debug)]
pub struct AudioData {
    pub sample_rate: u32,
    pub samples: Vec<f32>, // mono, nominally in [-1, 1]
}

impl AudioData {
    pub fn duration_sec(&self) -> f64 {
        if self.sample_rate == 0 {
            0.0
        } else {
            self.samples.len() as f64 / self.sample_rate as f64
        }
    }
}

fn rd_u16_le(b: &[u8], o: usize) -> Option<u16> {
    b.get(o..o + 2)
        .map(|s| u16::from_le_bytes([s[0], s[1]]))
}
fn rd_u32_le(b: &[u8], o: usize) -> Option<u32> {
    b.get(o..o + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}
fn rd_u16_be(b: &[u8], o: usize) -> Option<u16> {
    b.get(o..o + 2)
        .map(|s| u16::from_be_bytes([s[0], s[1]]))
}
fn rd_u32_be(b: &[u8], o: usize) -> Option<u32> {
    b.get(o..o + 4)
        .map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

fn decode_pcm_le(data: &[u8], channels: usize, bits: u16, out: &mut Vec<f32>) -> Result<(), String> {
    if channels == 0 {
        return Err("audio has zero channels".into());
    }
    let bytes_per_sample = (bits as usize + 7) / 8;
    if bytes_per_sample == 0 || bytes_per_sample > 4 {
        return Err(format!("unsupported PCM bit depth {}", bits));
    }
    let frame_bytes = channels * bytes_per_sample;
    let frames = data.len() / frame_bytes;
    out.reserve(frames);
    for f in 0..frames {
        let mut acc = 0.0f64;
        for c in 0..channels {
            let o = f * frame_bytes + c * bytes_per_sample;
            let s = &data[o..o + bytes_per_sample];
            let v = match bytes_per_sample {
                1 => (s[0] as f64 - 128.0) / 128.0,
                2 => i16::from_le_bytes([s[0], s[1]]) as f64 / 32768.0,
                3 => {
                    let raw = (s[0] as i32) | ((s[1] as i32) << 8) | ((s[2] as i32) << 16);
                    let signed = if raw & 0x800000 != 0 { raw | !0xFFFFFF } else { raw };
                    signed as f64 / 8388608.0
                }
                _ => i32::from_le_bytes([s[0], s[1], s[2], s[3]]) as f64 / 2147483648.0,
            };
            acc += v;
        }
        out.push((acc / channels as f64) as f32);
    }
    Ok(())
}

fn decode_float_le(
    data: &[u8],
    channels: usize,
    bits: u16,
    out: &mut Vec<f32>,
) -> Result<(), String> {
    if channels == 0 {
        return Err("audio has zero channels".into());
    }
    let bps = if bits == 64 { 8 } else { 4 };
    let frame_bytes = channels * bps;
    let frames = data.len() / frame_bytes;
    out.reserve(frames);
    for f in 0..frames {
        let mut acc = 0.0f64;
        for c in 0..channels {
            let o = f * frame_bytes + c * bps;
            let s = &data[o..o + bps];
            let v = if bps == 8 {
                f64::from_le_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]])
            } else {
                f32::from_le_bytes([s[0], s[1], s[2], s[3]]) as f64
            };
            if v.is_finite() {
                acc += v;
            }
        }
        out.push((acc / channels as f64) as f32);
    }
    Ok(())
}

fn read_wav(bytes: &[u8]) -> Result<AudioData, String> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("not a RIFF/WAVE file".into());
    }
    let mut pos = 12usize;
    let mut format_tag: u16 = 0;
    let mut channels: usize = 0;
    let mut sample_rate: u32 = 0;
    let mut bits: u16 = 0;
    let mut data: Option<&[u8]> = None;

    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = rd_u32_le(bytes, pos + 4).unwrap_or(0) as usize;
        let body = pos + 8;
        let end = body.saturating_add(size).min(bytes.len());
        if id == b"fmt " && end >= body + 16 {
            format_tag = rd_u16_le(bytes, body).unwrap_or(0);
            channels = rd_u16_le(bytes, body + 2).unwrap_or(0) as usize;
            sample_rate = rd_u32_le(bytes, body + 4).unwrap_or(0);
            bits = rd_u16_le(bytes, body + 14).unwrap_or(0);
            if format_tag == 0xFFFE && end >= body + 40 {
                // WAVE_FORMAT_EXTENSIBLE: real format tag is the first two
                // bytes of the subformat GUID.
                let sub = rd_u16_le(bytes, body + 24).unwrap_or(0);
                if sub != 0 {
                    format_tag = sub;
                }
            }
        } else if id == b"data" && data.is_none() {
            data = Some(&bytes[body..end]);
        }
        // Chunks are word-aligned.
        pos = body.saturating_add(size).saturating_add(size & 1);
        if size == 0 && id != b"data" && body == pos {
            break;
        }
    }
    if format_tag == 0 || channels == 0 || sample_rate == 0 || bits == 0 {
        return Err("WAV missing or invalid fmt chunk".into());
    }
    let data = data.ok_or_else(|| "WAV missing data chunk".to_string())?;
    let mut samples = Vec::new();
    match format_tag {
        1 => decode_pcm_le(data, channels, bits, &mut samples)?,
        3 => decode_float_le(data, channels, bits, &mut samples)?,
        other => return Err(format!("unsupported WAV format tag {:#x}", other)),
    }
    Ok(AudioData {
        sample_rate,
        samples,
    })
}

fn read_ieee_extended_80(b: &[u8]) -> f64 {
    if b.len() < 10 {
        return 0.0;
    }
    let exp = ((b[0] as u16) << 8) | b[1] as u16;
    let sign = if exp & 0x8000 != 0 { -1.0 } else { 1.0 };
    let e = (exp & 0x7FFF) as i32;
    let hi = u32::from_be_bytes([b[2], b[3], b[4], b[5]]) as u64;
    let lo = u32::from_be_bytes([b[6], b[7], b[8], b[9]]) as u64;
    let mant = (hi << 32) | lo;
    if e == 0 && mant == 0 {
        return 0.0;
    }
    if e == 0x7FFF {
        return 0.0;
    }
    let value = (mant as f64) * 2f64.powi(e - 16383 - 63);
    sign * value
}

fn read_aiff(bytes: &[u8]) -> Result<AudioData, String> {
    if bytes.len() < 12 || &bytes[0..4] != b"FORM" {
        return Err("not an AIFF FORM file".into());
    }
    let form = &bytes[8..12];
    let is_aifc = form == b"AIFC";
    if form != b"AIFF" && !is_aifc {
        return Err("unsupported FORM type".into());
    }
    let mut pos = 12usize;
    let mut channels = 0usize;
    let mut num_frames = 0usize;
    let mut bits = 0u16;
    let mut sample_rate = 0u32;
    let mut compression = *b"NONE";
    let mut sound: Option<&[u8]> = None;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = rd_u32_be(bytes, pos + 4).unwrap_or(0) as usize;
        let body = pos + 8;
        let end = body.saturating_add(size).min(bytes.len());
        if id == b"COMM" && end >= body + 18 {
            channels = rd_u16_be(bytes, body).unwrap_or(0) as usize;
            num_frames = rd_u32_be(bytes, body + 2).unwrap_or(0) as usize;
            bits = rd_u16_be(bytes, body + 6).unwrap_or(0);
            let rate = read_ieee_extended_80(&bytes[body + 8..body + 18]);
            sample_rate = rate.round().max(1.0) as u32;
            if is_aifc && end >= body + 22 {
                compression.copy_from_slice(&bytes[body + 18..body + 22]);
            }
        } else if id == b"SSND" && end >= body + 8 {
            let offset = rd_u32_be(bytes, body).unwrap_or(0) as usize;
            let start = body + 8 + offset;
            if start <= end {
                sound = Some(&bytes[start..end]);
            }
        }
        pos = body.saturating_add(size).saturating_add(size & 1);
    }
    if channels == 0 || sample_rate == 0 || bits == 0 {
        return Err("AIFF missing COMM chunk".into());
    }
    let data = sound.ok_or_else(|| "AIFF missing SSND chunk".to_string())?;
    let mut samples = Vec::new();
    let bps = ((bits as usize) + 7) / 8;
    let little = compression == *b"sowt";
    let float_fmt = compression == *b"fl32"
        || compression == *b"FL32"
        || compression == *b"fl64"
        || compression == *b"FL64";
    if float_fmt {
        let is64 = bits == 64 || compression == *b"fl64" || compression == *b"FL64";
        let nbps = if is64 { 8 } else { 4 };
        let frame_bytes = channels * nbps;
        let frames = (data.len() / frame_bytes).min(num_frames.max(1));
        for f in 0..frames {
            let mut acc = 0.0f64;
            for c in 0..channels {
                let o = f * frame_bytes + c * nbps;
                let s = &data[o..o + nbps];
                let v = if is64 {
                    f64::from_be_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]])
                } else {
                    f32::from_be_bytes([s[0], s[1], s[2], s[3]]) as f64
                };
                if v.is_finite() {
                    acc += v;
                }
            }
            samples.push((acc / channels as f64) as f32);
        }
    } else {
        // Integer PCM.
        if !(1..=4).contains(&bps) {
            return Err(format!("unsupported AIFF bit depth {}", bits));
        }
        let frame_bytes = channels * bps;
        let frames = data.len() / frame_bytes;
        for f in 0..frames {
            let mut acc = 0.0f64;
            for c in 0..channels {
                let o = f * frame_bytes + c * bps;
                let s = &data[o..o + bps];
                let v = match bps {
                    1 => (s[0] as i8) as f64 / 128.0,
                    2 => {
                        let raw = if little {
                            u16::from_le_bytes([s[0], s[1]])
                        } else {
                            u16::from_be_bytes([s[0], s[1]])
                        };
                        (raw as i16) as f64 / 32768.0
                    }
                    3 => {
                        let signed = if little {
                            let raw = (s[0] as i32) | ((s[1] as i32) << 8) | ((s[2] as i32) << 16);
                            if raw & 0x800000 != 0 {
                                raw | !0xFFFFFF
                            } else {
                                raw
                            }
                        } else {
                            let raw = ((s[0] as i32) << 16) | ((s[1] as i32) << 8) | s[2] as i32;
                            if raw & 0x800000 != 0 {
                                raw | !0xFFFFFF
                            } else {
                                raw
                            }
                        };
                        signed as f64 / 8388608.0
                    }
                    _ => {
                        let raw = if little {
                            u32::from_le_bytes([s[0], s[1], s[2], s[3]])
                        } else {
                            u32::from_be_bytes([s[0], s[1], s[2], s[3]])
                        };
                        (raw as i32) as f64 / 2147483648.0
                    }
                };
                acc += v;
            }
            samples.push((acc / channels as f64) as f32);
        }
    }
    Ok(AudioData {
        sample_rate,
        samples,
    })
}

/// Read a WAV or AIFF/AIFC file into mono f32 samples.
pub fn read_audio(path: &Path) -> Result<AudioData, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read {}: {}", path.display(), e))?;
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" {
        return read_wav(&bytes);
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"FORM" {
        return read_aiff(&bytes);
    }
    // Fall back to sniffing WAV chunks even without a perfect RIFF header.
    if bytes.len() >= 44 {
        if let Ok(a) = read_wav(&bytes) {
            return Ok(a);
        }
    }
    Err(format!(
        "unsupported or corrupt audio file: {}",
        path.display()
    ))
}

/// Zero-padded cubic Hermite (Catmull-Rom) interpolation at fractional index.
#[inline]
pub fn sample_cubic(x: &[f32], pos: f64) -> f32 {
    let n = x.len();
    if n == 0 || !pos.is_finite() {
        return 0.0;
    }
    if pos < -2.0 || pos > (n as f64) + 1.0 {
        return 0.0;
    }
    let i = pos.floor() as isize;
    let t = (pos - i as f64) as f32;
    let get = |idx: isize| -> f32 {
        if idx >= 0 && (idx as usize) < n {
            x[idx as usize]
        } else {
            0.0
        }
    };
    let p0 = get(i - 1);
    let p1 = get(i);
    let p2 = get(i + 1);
    let p3 = get(i + 2);
    let a = -0.5 * p0 + 1.5 * p1 - 1.5 * p2 + 0.5 * p3;
    let b = p0 - 2.5 * p1 + 2.0 * p2 - 0.5 * p3;
    let c = -0.5 * p0 + 0.5 * p2;
    let d = p1;
    ((a * t + b) * t + c) * t + d
}

/// Blackman-windowed sinc polyphase sample rate conversion.
pub fn resample_to(input: &[f32], in_fs: u32, out_fs: u32) -> Vec<f32> {
    if in_fs == out_fs || input.is_empty() {
        return input.to_vec();
    }
    let in_fs_f = in_fs as f64;
    let out_fs_f = out_fs as f64;
    let ratio = out_fs_f / in_fs_f;
    let out_len = ((input.len() as f64) * ratio).round().max(1.0) as usize;

    let step = in_fs_f / out_fs_f;
    // Normalized cutoff (cycles per input sample).
    let cutoff = if ratio < 1.0 {
        0.5 * ratio * 0.94
    } else {
        0.47
    };
    let half = if ratio < 1.0 {
        ((16.0 / ratio).ceil() as usize).min(128)
    } else {
        16usize
    };
    let taps = 2 * half;
    let phases = 256usize;

    // Precompute polyphase filter table.
    let mut table = vec![0.0f32; phases * taps];
    for p in 0..phases {
        let frac = p as f64 / phases as f64;
        let mut sum = 0.0f64;
        for k in 0..taps {
            // Input index = base - half + 1 + k; distance from output pos = frac + half - 1 - k
            let d = frac + (half as f64) - 1.0 - k as f64;
            let ad = d.abs();
            let w = if ad >= half as f64 {
                0.0
            } else {
                let x = 2.0 * cutoff * d;
                let sinc = if x.abs() < 1e-9 {
                    1.0
                } else {
                    (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x)
                };
                let u = ad / half as f64;
                let win = 0.42 + 0.5 * (std::f64::consts::PI * u).cos()
                    + 0.08 * (2.0 * std::f64::consts::PI * u).cos();
                2.0 * cutoff * sinc * win
            };
            table[p * taps + k] = w as f32;
            sum += w;
        }
        if sum.abs() > 1e-12 {
            let inv = (1.0 / sum) as f32;
            for k in 0..taps {
                table[p * taps + k] *= inv;
            }
        }
    }

    let n = input.len() as isize;
    let mut out = vec![0.0f32; out_len];
    for (i, o) in out.iter_mut().enumerate() {
        let pos = i as f64 * step;
        let base = pos.floor() as isize;
        let frac = pos - base as f64;
        let phase = ((frac * phases as f64).round() as usize).min(phases - 1);
        let row = &table[phase * taps..phase * taps + taps];
        let mut acc = 0.0f32;
        let start = base - half as isize + 1;
        for k in 0..taps {
            let idx = start + k as isize;
            if idx >= 0 && idx < n {
                acc += input[idx as usize] * row[k];
            }
        }
        *o = acc;
    }
    out
}

/// Write mono PCM WAV with the given bit depth (8/16/24/32).
pub fn write_wav(path: &Path, samples: &[f32], fs: u32, bit_depth: u32) -> Result<(), String> {
    let bits = match bit_depth {
        8 | 16 | 24 | 32 => bit_depth,
        _ => 16,
    };
    let nbytes = (bits / 8) as usize;
    let data_len = samples
        .len()
        .checked_mul(nbytes)
        .ok_or_else(|| "output too large".to_string())?;
    if data_len > u32::MAX as usize - 64 {
        return Err("output exceeds WAV 4GB limit".into());
    }
    let mut buf: Vec<u8> = Vec::with_capacity(44 + data_len);
    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&((36 + data_len) as u32).to_le_bytes());
    buf.extend_from_slice(b"WAVE");
    buf.extend_from_slice(b"fmt ");
    buf.extend_from_slice(&16u32.to_le_bytes());
    buf.extend_from_slice(&1u16.to_le_bytes()); // PCM
    buf.extend_from_slice(&1u16.to_le_bytes()); // mono
    buf.extend_from_slice(&fs.to_le_bytes());
    buf.extend_from_slice(&(fs * nbytes as u32).to_le_bytes());
    buf.extend_from_slice(&(nbytes as u16).to_le_bytes());
    buf.extend_from_slice(&(bits as u16).to_le_bytes());
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&(data_len as u32).to_le_bytes());

    let clamp_s = |x: f32| -> f32 {
        if x.is_finite() {
            x.clamp(-1.0, 1.0)
        } else {
            0.0
        }
    };
    match nbytes {
        1 => {
            for &x in samples {
                let v = (clamp_s(x) * 127.0 + 128.0).round().clamp(0.0, 255.0) as u8;
                buf.push(v);
            }
        }
        2 => {
            for &x in samples {
                let v = (clamp_s(x) as f64 * 32767.0).round().clamp(-32768.0, 32767.0) as i16;
                buf.extend_from_slice(&v.to_le_bytes());
            }
        }
        3 => {
            for &x in samples {
                let v = (clamp_s(x) as f64 * 8388607.0)
                    .round()
                    .clamp(-8388608.0, 8388607.0) as i32;
                let b = v.to_le_bytes();
                buf.extend_from_slice(&b[0..3]);
            }
        }
        _ => {
            for &x in samples {
                let v = (clamp_s(x) as f64 * 2147483647.0)
                    .round()
                    .clamp(-2147483648.0, 2147483647.0) as i32;
                buf.extend_from_slice(&v.to_le_bytes());
            }
        }
    }

    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() && !parent.exists() {
            return Err(format!(
                "output directory does not exist: {}",
                parent.display()
            ));
        }
    }
    let file = File::create(path).map_err(|e| format!("cannot create {}: {}", path.display(), e))?;
    let mut w = BufWriter::new(file);
    w.write_all(&buf)
        .and_then(|_| w.flush())
        .map_err(|e| format!("cannot write {}: {}", path.display(), e))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cubic_hits_integer_points() {
        let x = [0.0, 1.0, -0.5, 0.25];
        assert!((sample_cubic(&x, 1.0) - 1.0).abs() < 1e-6);
        assert!((sample_cubic(&x, 2.0) + 0.5).abs() < 1e-6);
        assert_eq!(sample_cubic(&x, -10.0), 0.0);
    }

    #[test]
    fn wav_roundtrip_16bit() {
        let dir = std::env::temp_dir().join("moresampler_rs_test_wav");
        let _ = std::fs::create_dir_all(&dir);
        let p = dir.join("t.wav");
        let x: Vec<f32> = (0..1000)
            .map(|i| (i as f32 * 0.05).sin() * 0.5)
            .collect();
        write_wav(&p, &x, 44100, 16).unwrap();
        let a = read_audio(&p).unwrap();
        assert_eq!(a.sample_rate, 44100);
        assert_eq!(a.samples.len(), 1000);
        let maxerr = a
            .samples
            .iter()
            .zip(x.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(maxerr < 1e-4, "err={}", maxerr);
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn resampling_preserves_sine() {
        let fs_in = 48000u32;
        let fs_out = 44100u32;
        let x: Vec<f32> = (0..24000)
            .map(|i| (2.0 * std::f32::consts::PI * 440.0 * i as f32 / fs_in as f32).sin() * 0.5)
            .collect();
        let y = resample_to(&x, fs_in, fs_out);
        assert_eq!(y.len(), 22050);
        // Check middle section frequency by counting zero crossings.
        let mid = &y[2000..20000];
        let mut zc = 0;
        for w in mid.windows(2) {
            if (w[0] <= 0.0) != (w[1] <= 0.0) {
                zc += 1;
            }
        }
        // 18000 samples @44100 = 0.408s -> ~359 zero crossings for 440Hz.
        assert!((zc as i32 - 359).abs() <= 2, "zc={}", zc);
    }
}
