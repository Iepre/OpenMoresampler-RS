//! Core DSP: pitch tracking, UTAU-style time mapping and PSOLA synthesis.
//!
//! The goal is a self-contained, robust resampler that follows the observable
//! behaviour of OpenMoresampler (timing, pitch bend, modulation, volume,
//! UTAU-style normalisation) while using a compact time-domain PSOLA engine
//! that preserves formants naturally.

use crate::args::ResamplerArgs;
use crate::audio::sample_cubic;
use crate::config::Config;
use crate::flags::Flags;

const PI: f32 = std::f32::consts::PI;

#[derive(Clone, Debug)]
pub struct Analysis {
    pub fs: u32,
    /// Hop size in samples (frame i is centred at i*hop/fs seconds).
    pub hop: usize,
    /// Estimated F0 per frame in Hz, 0 = unvoiced.
    pub f0: Vec<f32>,
    /// F0 interpolated across unvoiced gaps and smoothed over ~0.1 s.
    pub f0_smooth: Vec<f32>,
    /// Per-frame periodicity clarity in [0, 1] (1 = clean periodic vowel,
    /// 0 = unvoiced/noise), derived from YIN's normalised difference minimum.
    pub clarity: Vec<f32>,
}

/// Magic header for `.rsr` analysis cache files (version 1).
const RSR_MAGIC: &[u8; 4] = b"RSR1";
const RSR_VERSION: u32 = 2;

impl Analysis {
    pub fn voiced_count(&self) -> usize {
        self.f0.iter().filter(|&&v| v > 0.0).count()
    }

    pub fn f0_at(&self, t: f64) -> f32 {
        if self.f0.is_empty() {
            return 0.0;
        }
        let idx = (t * self.fs as f64 / self.hop as f64).round() as isize;
        let idx = idx.clamp(0, self.f0.len() as isize - 1) as usize;
        self.f0[idx]
    }

    pub fn f0_smooth_at(&self, t: f64) -> f32 {
        let n = self.f0_smooth.len();
        if n == 0 {
            return 0.0;
        }
        let pos = t * self.fs as f64 / self.hop as f64;
        if pos <= 0.0 {
            return self.f0_smooth[0];
        }
        if pos >= (n - 1) as f64 {
            return self.f0_smooth[n - 1];
        }
        let i = pos.floor() as usize;
        let frac = (pos - i as f64) as f32;
        self.f0_smooth[i] * (1.0 - frac) + self.f0_smooth[i + 1] * frac
    }

    /// Load a cached `.rsr` analysis file if it matches the source audio
    /// metadata and analysis parameters.
    pub fn load_rsr(
        path: &std::path::Path,
        expected_fs: u32,
        expected_fmin: f32,
        expected_fmax: f32,
        src_len: u64,
        src_mtime_ns: u128,
    ) -> Option<Self> {
        let bytes = std::fs::read(path).ok()?;
        // Header: 4 (magic) + 4 (ver) + 4 (fs) + 4 (hop) + 4 (fmin) + 4 (fmax)
        //       + 8 (src_len) + 16 (src_mtime_ns) + 4 (nframes) = 52 bytes.
        if bytes.len() < 52 || &bytes[0..4] != RSR_MAGIC {
            return None;
        }
        let r_u32 = |o: usize| u32::from_le_bytes(bytes[o..o + 4].try_into().unwrap());
        let r_f32 = |o: usize| f32::from_le_bytes(bytes[o..o + 4].try_into().unwrap());
        let r_u64 = |o: usize| u64::from_le_bytes(bytes[o..o + 8].try_into().unwrap());
        let r_u128 = |o: usize| u128::from_le_bytes(bytes[o..o + 16].try_into().unwrap());

        if r_u32(4) != RSR_VERSION {
            return None;
        }
        let fs = r_u32(8);
        let hop = r_u32(12) as usize;
        let fmin = r_f32(16);
        let fmax = r_f32(20);
        let cached_len = r_u64(24);
        let cached_mtime = r_u128(32);
        let nframes = r_u32(48) as usize;

        if fs != expected_fs
            || hop == 0
            || hop != hop_from_fs(fs)
            || (fmin - expected_fmin).abs() > 0.01
            || (fmax - expected_fmax).abs() > 0.01
            || cached_len != src_len
            || cached_mtime != src_mtime_ns
        {
            return None;
        }
        let expected_bytes = 52usize.checked_add(nframes.checked_mul(12)?)?;
        if bytes.len() != expected_bytes {
            return None;
        }
        let mut f0 = Vec::with_capacity(nframes);
        let mut f0_smooth = Vec::with_capacity(nframes);
        let mut clarity = Vec::with_capacity(nframes);
        let mut o = 52usize;
        for _ in 0..nframes {
            let v = r_f32(o);
            if !v.is_finite() || v < 0.0 {
                return None;
            }
            f0.push(v);
            o += 4;
        }
        for _ in 0..nframes {
            let v = r_f32(o);
            if !v.is_finite() || v < 0.0 {
                return None;
            }
            f0_smooth.push(v);
            o += 4;
        }
        for _ in 0..nframes {
            let v = r_f32(o);
            if !v.is_finite() || !(0.0..=1.0).contains(&v) {
                return None;
            }
            clarity.push(v);
            o += 4;
        }
        Some(Analysis {
            fs,
            hop,
            f0,
            f0_smooth,
            clarity,
        })
    }

    /// Persist this analysis to a `.rsr` cache file atomically so concurrent
    /// renders never observe a partially written file.
    pub fn save_rsr(
        &self,
        path: &std::path::Path,
        fmin: f32,
        fmax: f32,
        src_len: u64,
        src_mtime_ns: u128,
    ) -> std::io::Result<()> {
        let nframes = self.f0.len();
        if self.f0_smooth.len() != nframes || self.clarity.len() != nframes {
            return Ok(());
        }
        let mut buf = Vec::with_capacity(52 + nframes * 12);
        buf.extend_from_slice(RSR_MAGIC);
        buf.extend_from_slice(&RSR_VERSION.to_le_bytes());
        buf.extend_from_slice(&self.fs.to_le_bytes());
        buf.extend_from_slice(&(self.hop as u32).to_le_bytes());
        buf.extend_from_slice(&fmin.to_le_bytes());
        buf.extend_from_slice(&fmax.to_le_bytes());
        buf.extend_from_slice(&src_len.to_le_bytes());
        buf.extend_from_slice(&src_mtime_ns.to_le_bytes());
        buf.extend_from_slice(&(nframes as u32).to_le_bytes());
        for &v in &self.f0 {
            buf.extend_from_slice(&v.to_le_bytes());
        }
        for &v in &self.f0_smooth {
            buf.extend_from_slice(&v.to_le_bytes());
        }
        for &v in &self.clarity {
            buf.extend_from_slice(&v.to_le_bytes());
        }
        // Unique per process and per save call: OpenUtau renders several notes
        // of the same sample in parallel threads, and they must not share a
        // temporary file. The leading dot keeps the temp file hidden next to
        // the voicebank's WAVs; failed saves clean it up.
        static TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let tmp_name = format!(
            ".{}.{}.{}.rsr.tmp",
            path.file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("cache"),
            std::process::id(),
            seq
        );
        let tmp = path.with_file_name(tmp_name);
        if let Err(e) = std::fs::write(&tmp, &buf) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
        if let Err(e) = std::fs::rename(&tmp, path) {
            let _ = std::fs::remove_file(&tmp);
            // If another process won the race and wrote the cache first, ignore.
            if path.is_file() {
                return Ok(());
            }
            return Err(e);
        }
        Ok(())
    }
}

/// Estimate the F0 contour of a mono signal using a YIN-style difference
/// function on a decimated (~11 kHz) copy of the signal.
pub fn analyze(x: &[f32], fs: u32, fmin: f32, fmax: f32) -> Analysis {
    analyze_impl(x, fs, fmin, fmax, false)
}

/// Classic v1.1 F0 analysis (original RMS gate, no extra gap bridging or
/// single-frame spike removal). Otogen uses this for single-pass (low)
/// effort so its base timing stays byte-identical to the classic release.
pub fn analyze_classic(x: &[f32], fs: u32, fmin: f32, fmax: f32) -> Analysis {
    analyze_impl(x, fs, fmin, fmax, true)
}

/// Preferred worker-thread count for parallel DSP jobs (`MORESAMPLER_THREADS`
/// overrides; one thread per logical CPU by default, clamped to 1..=32).
pub fn worker_threads() -> usize {
    let auto = || {
        std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
    };
    std::env::var("MORESAMPLER_THREADS")
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|&n| n >= 1)
        .unwrap_or_else(auto)
        .clamp(1, 32)
}

/// Number of worker threads used for the YIN frame loop. The thread count
/// never changes the analysis result; short inputs stay single-threaded
/// because spawning workers would cost more than the analysis itself.
fn analysis_threads(nframes: usize) -> usize {
    if nframes < 128 {
        1
    } else {
        worker_threads().min(nframes / 64).max(1)
    }
}

/// YIN analysis of a single frame centred at `i * hop / d` samples of the
/// decimated signal `xd`. Returns `(f0 Hz, clarity)`; `(0.0, 0.0)` when the
/// frame is below the silence threshold or no pitch is found. `buf`,
/// `diff` and `dnorm` are caller-provided scratch buffers so workers never
/// share mutable state (and results are identical single- or
/// multi-threaded).
#[allow(clippy::too_many_arguments)]
fn yin_frame(
    xd: &[f32],
    i: usize,
    hop: usize,
    d: usize,
    fs_d: f64,
    wlen: usize,
    minlag: usize,
    maxlag: usize,
    rms_thr: f32,
    fmin: f32,
    fmax: f32,
    buf: &mut [f32],
    diff: &mut [f32],
    dnorm: &mut [f32],
) -> (f32, f32) {
    let center = i as f64 * hop as f64 / d as f64;
    let start = center.round() as isize - (wlen as isize) / 2;
    let mut j = 0usize;
    while j < buf.len() {
        let idx = start + j as isize;
        buf[j] = if idx >= 0 && (idx as usize) < xd.len() {
            xd[idx as usize]
        } else {
            0.0
        };
        j += 1;
    }

    // Frame energy.
    let mut e = 0.0f64;
    for &v in &buf[..wlen] {
        e += (v as f64) * (v as f64);
    }
    let rms = (e / wlen as f64).sqrt() as f32;
    if rms < rms_thr {
        return (0.0, 0.0);
    }

    // Squared difference function.
    for tau in 1..=maxlag {
        let mut acc = 0.0f32;
        let a = &buf[..wlen];
        let b = &buf[tau..tau + wlen];
        for k in 0..wlen {
            let df = a[k] - b[k];
            acc += df * df;
        }
        diff[tau] = acc;
    }

    // Cumulative mean normalised difference.
    let mut running = 0.0f32;
    dnorm[0] = 1.0;
    for tau in 1..=maxlag {
        running += diff[tau];
        dnorm[tau] = if running > 1.0e-12 {
            diff[tau] * tau as f32 / running
        } else {
            1.0
        };
    }

    let mut tau = minlag;
    let mut best_tau = 0usize;
    while tau <= maxlag {
        if dnorm[tau] < 0.15 {
            while tau + 1 <= maxlag && dnorm[tau + 1] < dnorm[tau] {
                tau += 1;
            }
            best_tau = tau;
            break;
        }
        tau += 1;
    }
    if best_tau == 0 {
        let mut mn = 1.0f32;
        let mut mt = 0usize;
        for t in minlag..=maxlag {
            if dnorm[t] < mn {
                mn = dnorm[t];
                mt = t;
            }
        }
        if mn < 0.38 && mt > 0 {
            best_tau = mt;
        }
    }
    if best_tau == 0 {
        return (0.0, 0.0);
    }

    // Parabolic refinement.
    let mut tau_ref = best_tau as f32;
    if best_tau > 1 && best_tau < maxlag {
        let s0 = dnorm[best_tau - 1];
        let s1 = dnorm[best_tau];
        let s2 = dnorm[best_tau + 1];
        let denom = 2.0 * (2.0 * s1 - s2 - s0);
        if denom.abs() > 1.0e-9 {
            let delta = (s2 - s0) / denom;
            if delta.abs() < 1.0 {
                tau_ref = best_tau as f32 + delta;
            }
        }
    }
    let f = fs_d as f32 / tau_ref;
    if f >= fmin * 0.9 && f <= fmax * 1.1 {
        (f, (1.0 - dnorm[best_tau]).clamp(0.0, 1.0))
    } else {
        (0.0, 0.0)
    }
}

fn analyze_impl(x: &[f32], fs: u32, fmin: f32, fmax: f32, classic: bool) -> Analysis {
    let hop = {
        let target = fs as f32 * 0.005;
        let mut h = 2usize;
        while (h as f32) < target {
            h <<= 1;
        }
        h
    };
    let nframes = if x.is_empty() { 0 } else { x.len() / hop + 1 };
    let blank = || Analysis {
        fs,
        hop,
        f0: vec![0.0; nframes],
        f0_smooth: vec![0.0; nframes],
        clarity: vec![0.0; nframes],
    };
    if x.len() < 64 {
        return blank();
    }

    let fmin = fmin.clamp(40.0, 1000.0);
    let fmax = fmax.clamp(fmin * 1.5, 2000.0);

    // Global RMS for an adaptive silence threshold.
    let mut ss = 0.0f64;
    for &v in x {
        ss += (v as f64) * (v as f64);
    }
    let g_rms = (ss / x.len() as f64).sqrt() as f32;
    if g_rms < 1.0e-4 {
        return blank();
    }
    let rms_thr = if classic {
        (g_rms * 0.02).clamp(0.0006, 0.008)
    } else {
        (g_rms * 0.02).clamp(0.00005, 0.008)
    };

    // Anti-aliased box decimation.
    let d = ((fs as f32 / 11025.0).round() as usize).max(1);
    let fs_d = fs as f64 / d as f64;
    let nd = x.len() / d;
    if nd < 64 {
        return blank();
    }
    let mut xd = vec![0.0f32; nd];
    if d == 1 {
        xd.copy_from_slice(&x[..nd]);
    } else {
        let inv = 1.0 / d as f32;
        for i in 0..nd {
            let mut acc = 0.0f32;
            let base = i * d;
            for k in 0..d {
                acc += x[base + k];
            }
            xd[i] = acc * inv;
        }
    }

    let wlen = ((0.032 * fs_d) as usize).max(192);
    let maxlag = ((fs_d / fmin as f64).ceil() as usize)
        .min(wlen.saturating_sub(2))
        .max(2);
    let minlag = ((fs_d / fmax as f64).floor() as usize)
        .max(2)
        .min(maxlag.saturating_sub(1));

    let mut f0 = vec![0.0f32; nframes];
    let mut clarity = vec![0.0f32; nframes];

    let threads = analysis_threads(nframes);
    if threads <= 1 {
        let mut buf = vec![0.0f32; wlen + maxlag + 1];
        let mut diff = vec![0.0f32; maxlag + 1];
        let mut dnorm = vec![0.0f32; maxlag + 1];
        for i in 0..nframes {
            let (f, c) = yin_frame(
                &xd, i, hop, d, fs_d, wlen, minlag, maxlag, rms_thr, fmin, fmax, &mut buf, &mut diff,
                &mut dnorm,
            );
            f0[i] = f;
            clarity[i] = c;
        }
    } else {
        // Each frame is independent, so the frame ranges can be split across
        // worker threads with one scratch set per thread. The arithmetic per
        // frame is unchanged, keeping the analysis bit-identical to the
        // single-threaded path.
        let chunk = nframes.div_ceil(threads);
        let xd_ref: &[f32] = xd.as_slice();
        std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(threads);
            for (ci, (fo, co)) in f0
                .chunks_mut(chunk)
                .zip(clarity.chunks_mut(chunk))
                .enumerate()
            {
                let base = ci * chunk;
                handles.push(scope.spawn(move || {
                    let mut buf = vec![0.0f32; wlen + maxlag + 1];
                    let mut diff = vec![0.0f32; maxlag + 1];
                    let mut dnorm = vec![0.0f32; maxlag + 1];
                    for (rel, (fslot, cslot)) in fo.iter_mut().zip(co.iter_mut()).enumerate() {
                        let (f, c) = yin_frame(
                            xd_ref,
                            base + rel,
                            hop,
                            d,
                            fs_d,
                            wlen,
                            minlag,
                            maxlag,
                            rms_thr,
                            fmin,
                            fmax,
                            &mut buf,
                            &mut diff,
                            &mut dnorm,
                        );
                        *fslot = f;
                        *cslot = c;
                    }
                }));
            }
            for h in handles {
                let _ = h.join();
            }
        });
    }

    // ---- Clean up the F0 track ----
    // 1) Octave-error correction and mild median smoothing. The classic path
    //    uses a 5-frame neighbourhood; the improved synthesis path looks at
    //    9 frames so octave jumps and vibrato are judged against a longer
    //    stable context.
    let oct_radius: isize = if classic { 2 } else { 4 };
    let mut f0c = f0.clone();
    for i in 0..nframes {
        if f0[i] <= 0.0 {
            continue;
        }
        let mut vals: Vec<f32> = Vec::with_capacity((oct_radius * 2 + 1) as usize);
        for j in -oct_radius..=oct_radius {
            let k = i as isize + j;
            if k >= 0 && (k as usize) < nframes && f0[k as usize] > 0.0 {
                vals.push(f0[k as usize]);
            }
        }
        if vals.len() < 2 {
            continue;
        }
        vals.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let med = vals[vals.len() / 2];
        let mut v = f0[i];
        if v > 1.6 * med {
            v *= 0.5;
        } else if v < 0.62 * med {
            v *= 2.0;
        }
        if (v / med - 1.0).abs() > 0.35 {
            v = med;
        }
        if v < fmin * 0.8 || v > fmax * 1.2 {
            v = med;
        }
        f0c[i] = v;
    }

    // 2) Bridge short unvoiced dropouts inside voiced stretches to prevent
    //    audible voiced/unvoiced fluttering on sustained or breathy vowels.
    let mut i = 0usize;
    while i < nframes {
        if f0c[i] > 0.0 {
            i += 1;
            continue;
        }
        let gs = i;
        while i < nframes && f0c[i] <= 0.0 {
            i += 1;
        }
        let ge = i;
        let gap = ge - gs;
        // Classic analysis only bridged 1-2 frame dropouts; the improved
        // synthesis path bridges 3-4 frame gaps with a tight pitch ratio and
        // 5-6 frame gaps (up to ~60 ms at the analysis hop) only when the
        // pitch on both sides is nearly identical.
        let (max_gap, max_ratio) = if classic {
            (2usize, 1.6f32)
        } else if gap <= 2 {
            (2usize, 1.6f32)
        } else if gap <= 4 {
            (4usize, 1.35f32)
        } else {
            (6usize, 1.15f32)
        };
        if gap <= max_gap && gs > 0 && ge < nframes {
            let left = f0c[gs - 1];
            let right = f0c[ge];
            if left > 0.0 && right > 0.0 {
                let ratio = (left / right).max(right / left);
                if ratio < max_ratio {
                    for k in gs..ge {
                        let frac = (k - gs + 1) as f32 / (gap + 1) as f32;
                        f0c[k] = left * (right / left).powf(frac);
                    }
                }
            }
        }
    }

    // 2b) Drop isolated 1-frame voiced spikes inside unvoiced consonants so
    //     they do not trigger spurious tonal blips at note attacks.
    if !classic {
        let mut i = 0usize;
        while i < nframes {
            if f0c[i] <= 0.0 {
                i += 1;
                continue;
            }
            let start = i;
            while i < nframes && f0c[i] > 0.0 {
                i += 1;
            }
            if i - start < 2 {
                f0c[start] = 0.0;
            }
        }
    }

    // 3) Interpolate across remaining gaps and smooth over ~0.1 s.
    let mut filled = f0c.clone();
    let mut prev: Option<usize> = None;
    for k in 0..nframes {
        if filled[k] > 0.0 {
            if let Some(p) = prev {
                if k > p + 1 {
                    for j in p + 1..k {
                        let frac = (j - p) as f32 / (k - p) as f32;
                        filled[j] = filled[p] + (filled[k] - filled[p]) * frac;
                    }
                }
            } else if k > 0 {
                for j in 0..k {
                    filled[j] = filled[k];
                }
            }
            prev = Some(k);
        }
    }
    if let Some(p) = prev {
        for j in p + 1..nframes {
            filled[j] = filled[p];
        }
    } else {
        filled.fill(0.0);
    }
    let win = ((0.05 * fs as f64 / hop as f64).round() as usize).max(1);
    let mut smooth = vec![0.0f32; nframes];
    if prev.is_some() {
        let mut prefix = vec![0.0f64; nframes + 1];
        for k in 0..nframes {
            prefix[k + 1] = prefix[k] + filled[k] as f64;
        }
        for k in 0..nframes {
            let a = k.saturating_sub(win);
            let b = (k + win + 1).min(nframes);
            let sum = prefix[b] - prefix[a];
            smooth[k] = (sum / (b - a) as f64) as f32;
        }
    }

    // Mildly smooth clarity over ~15 ms so periodic strength changes
    // gradually at consonant-vowel joins.
    let mut clarity_s = clarity;
    if nframes >= 3 {
        let mut tmp = clarity_s.clone();
        for k in 0..nframes {
            if f0c[k] > 0.0 && tmp[k] == 0.0 {
                // Bridged dropout frame: blend with neighbours below.
                let l = if k > 0 { tmp[k - 1] } else { 0.5 };
                let r = if k + 1 < nframes { tmp[k + 1] } else { 0.5 };
                tmp[k] = 0.5 * (l + r);
            }
        }
        for k in 0..nframes {
            let a = k.saturating_sub(1);
            let b = (k + 2).min(nframes);
            let sum: f32 = tmp[a..b].iter().sum();
            clarity_s[k] = sum / (b - a) as f32;
        }
    }

    Analysis {
        fs,
        hop,
        f0: f0c,
        f0_smooth: smooth,
        clarity: clarity_s,
    }
}

// ---------------------------------------------------------------------------
// Time mapping
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
enum MapKind {
    /// Two linear segments: fixed region then leftover region.
    Linear { offset: f64, left: f64, right: f64, stretch: f64, length: f64 },
    /// Fixed region followed by ping-pong looping over [left, right].
    Loop { offset: f64, left: f64, right: f64, stretch: f64, leftover: f64, length: f64 },
}

#[derive(Clone, Debug)]
pub struct TimeMap {
    kind: MapKind,
}

impl TimeMap {
    pub fn build(args: &ResamplerArgs, total_dur: f64, cfg: &Config) -> TimeMap {
        let offset = args.offset as f64;
        let fixed_length = args.fixed_length as f64;
        let stretch_end = if args.end_blank < 0.0 {
            args.end_blank as f64 - offset + total_dur
        } else {
            args.end_blank as f64
        };
        let left = offset + fixed_length;
        let right = total_dur - stretch_end;
        let leftover = right - left;
        let stretch =
            2f64.powf(1.0 - 0.01 * args.velocity as f64) * fixed_length;
        let length = if args.length_require < 0.0 {
            total_dur
        } else {
            args.length_require as f64
        };
        let length = length.max(0.0);
        let stretched = length - stretch;

        let ext_method = if args.flags.e == 1 {
            1
        } else if args.flags.e == -1 {
            2
        } else if cfg.synthesis_duration_extension_method != 0 {
            cfg.synthesis_duration_extension_method
        } else if stretched > 6.0 * leftover && leftover < 0.3 {
            1
        } else if stretched < 0.0 {
            1
        } else {
            2
        };

        if ext_method == 2 && leftover > 1.0e-9 {
            TimeMap {
                kind: MapKind::Loop {
                    offset,
                    left,
                    right,
                    stretch: stretch.max(0.0),
                    leftover,
                    length,
                },
            }
        } else {
            TimeMap {
                kind: MapKind::Linear {
                    offset,
                    left,
                    right,
                    stretch,
                    length,
                },
            }
        }
    }

    /// Map an output time (seconds) to a source time (seconds).
    pub fn map(&self, t: f64) -> f64 {
        match &self.kind {
            MapKind::Linear {
                offset,
                left,
                right,
                stretch,
                length,
            } => {
                let t = t.clamp(0.0, *length);
                if *stretch <= 1.0e-12 {
                    let d = if *length > 0.0 { t / *length } else { 0.0 };
                    return *left + (right - left) * d;
                }
                if t <= *stretch {
                    let d = if *stretch > 0.0 { t / *stretch } else { 0.0 };
                    offset + (left - offset) * d
                } else if *length > *stretch {
                    let d = (t - *stretch) / (*length - *stretch);
                    left + (right - left) * d
                } else {
                    *left
                }
            }
            MapKind::Loop {
                offset,
                left,
                right,
                stretch,
                leftover,
                length,
            } => {
                let t = t.clamp(0.0, *length);
                if *stretch > 1.0e-12 && t <= *stretch {
                    return offset + (left - offset) * (t / *stretch);
                }
                let u = (t - *stretch).max(0.0);
                let k = (u / *leftover).floor() as i64;
                let phase = (u - k as f64 * *leftover).clamp(0.0, *leftover);
                let frac = phase / *leftover;
                if k & 1 == 0 {
                    left + (right - left) * frac
                } else {
                    right + (left - right) * frac
                }
            }
        }
    }
}

/// Catmull-Rom interpolation of a control sequence at fractional position.
fn interp_cubic(v: &[f32], pos: f64) -> f32 {
    let n = v.len();
    if n == 0 {
        return 0.0;
    }
    if n == 1 {
        return v[0];
    }
    let p = pos.clamp(0.0, (n - 1) as f64);
    let i = p.floor() as usize;
    let f = (p - i as f64) as f32;
    let i1 = (i + 1).min(n - 1);
    let i0 = i.saturating_sub(1);
    let i2 = (i + 2).min(n - 1);
    let p0 = v[i0];
    let p1 = v[i];
    let p2 = v[i1];
    let p3 = v[i2];
    let a = -0.5 * p0 + 1.5 * p1 - 1.5 * p2 + 0.5 * p3;
    let b = p0 - 2.5 * p1 + 2.0 * p2 - 0.5 * p3;
    let c = -0.5 * p0 + 0.5 * p2;
    ((a * f + b) * f + c) * f + p1
}

pub(crate) fn pitchbend_cents(args: &ResamplerArgs, t: f64) -> f32 {
    if args.tempo <= 0.0 || args.pitch_bend.is_empty() {
        return 0.0;
    }
    let step = 0.625 / args.tempo as f64;
    if step <= 0.0 {
        return 0.0;
    }
    interp_cubic(&args.pitch_bend, t / step)
}

// ---------------------------------------------------------------------------
// Synthesis
// ---------------------------------------------------------------------------

struct SynthContext<'a> {
    /// Kept for parity with the C synthesis context (used by the source
    /// inspection and candidate-search paths).
    #[allow(dead_code)]
    x: &'a [f32],
    fs: u32,
    analysis: &'a Analysis,
    args: &'a ResamplerArgs,
    flags: &'a Flags,
    map: &'a TimeMap,
    note_hz: f64,
    #[allow(dead_code)]
    formant: f32,
    #[allow(dead_code)]
    marks: &'a [f64],
    /// Per-frame log-frequency jitter for the `Mp` flag (natural log).
    jitter: &'a [f32],
    jitter_gain: f32,
}

impl<'a> SynthContext<'a> {
    /// Returns (source F0, target F0); both 0 when the mapped source is
    /// unvoiced.
    fn target_f0(&self, t: f64) -> (f32, f32) {
        let s = self.map.map(t);
        let srcf0 = self.analysis.f0_at(s);
        if srcf0 <= 0.0 {
            return (0.0, 0.0);
        }
        let mut target = if self.flags.pitch_scale > 0.0 {
            srcf0 as f64 * self.flags.pitch_scale as f64
        } else if self.note_hz > 0.0 {
            let cents = pitchbend_cents(self.args, t) as f64;
            let mut target = self.note_hz * 2f64.powf(cents / 1200.0);
            let smooth = self.analysis.f0_smooth_at(s) as f64;
            if smooth > 1.0 && self.args.modulation != 0.0 {
                // Same formula as OpenMoresampler's lmix_modify_data.
                let note_hz_no_t = self.note_hz;
                let mix = target
                    + (srcf0 as f64 - smooth)
                        * self.args.modulation as f64
                        * (note_hz_no_t * 0.01)
                        / smooth;
                if mix > 0.0 {
                    target = mix;
                }
            }
            target
        } else {
            srcf0 as f64
        };
        if !target.is_finite() {
            target = srcf0 as f64;
        }
        // Mp: random pitch deviation, smoothed over 0.2 s like the C core.
        if self.jitter.len() > 1 && self.jitter_gain > 0.0 {
            let hop_s = self.analysis.hop as f64 / self.fs as f64;
            let idx = (t / hop_s).round().clamp(0.0, (self.jitter.len() - 1) as f64) as usize;
            let j = self.jitter[idx] as f64 * self.jitter_gain as f64;
            target *= j.exp();
            if !target.is_finite() {
                target = srcf0 as f64;
            }
        }
        (srcf0, target.clamp(20.0, 4000.0) as f32)
    }
}

/// Small deterministic PRNG used for jitter/growl noise so that synthesis
/// stays reproducible between runs.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Rng(seed.max(1))
    }
    #[inline]
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    /// Uniform float in [0, 1).
    #[inline]
    fn f32(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / 16_777_216.0
    }
    /// Standard normal via Box-Muller.
    fn normal(&mut self) -> f32 {
        let u1 = self.f32().max(1.0e-7);
        let u2 = self.f32();
        (-2.0 * u1.ln()).sqrt() * (2.0 * PI * u2).cos()
    }
}

/// Build the smoothed log-frequency jitter track used by the `Mp` flag.
/// Mirrors `lmix_modify_data`: white noise of std `Mp * 0.01` moved-averaged
/// over `0.2 s`.
fn build_jitter(n: usize, fs: u32, hop: usize, flags: &Flags) -> Vec<f32> {
    if flags.mp <= 0.0 || n == 0 {
        return Vec::new();
    }
    let mut rng = Rng::new(0x9E37_79B9_7F4A_7C15);
    let mut noise = vec![0.0f32; n];
    for v in noise.iter_mut() {
        *v = rng.normal() * flags.mp * 0.01;
    }
    let half = (((0.1 * fs as f64) / hop as f64).round() as usize).max(1);
    let mut prefix = vec![0.0f64; n + 1];
    for i in 0..n {
        prefix[i + 1] = prefix[i] + noise[i] as f64;
    }
    let mut out = vec![0.0f32; n];
    for i in 0..n {
        let a = i.saturating_sub(half);
        let b = (i + half + 1).min(n);
        out[i] = ((prefix[b] - prefix[a]) / (b - a) as f64) as f32;
    }
    out
}

fn nearest_mark(marks: &[f64], target: f64) -> Option<f64> {
    if marks.is_empty() {
        return None;
    }
    let idx = marks.partition_point(|&m| m < target);
    let mut best = f64::NAN;
    let mut best_d = f64::INFINITY;
    if idx < marks.len() {
        let d = (marks[idx] - target).abs();
        if d < best_d {
            best_d = d;
            best = marks[idx];
        }
    }
    if idx > 0 {
        let d = (target - marks[idx - 1]).abs();
        if d < best_d {
            best = marks[idx - 1];
        }
    }
    Some(best)
}

/// Parabolic sub-sample peak refinement around `idx`.
#[inline]
fn refine_peak_pos(x: &[f32], idx: isize, positive: bool) -> f64 {
    let m = idx as f64;
    if idx <= 0 || (idx + 1) as usize >= x.len() {
        return m;
    }
    let s = if positive { 1.0f64 } else { -1.0f64 };
    let y0 = x[(idx - 1) as usize] as f64 * s;
    let y1 = x[idx as usize] as f64 * s;
    let y2 = x[(idx + 1) as usize] as f64 * s;
    let denom = y0 - 2.0 * y1 + y2;
    if denom.abs() > 1.0e-9 && denom < 0.0 {
        let delta = (0.5 * (y0 - y2) / denom).clamp(-0.5, 0.5);
        m + delta
    } else {
        m
    }
}

/// Find pitch marks at waveform extrema one period apart in voiced regions.
/// Polarity is chosen per voiced segment and marks are refined to sub-sample
/// precision so consecutive grains stay phase-aligned across vowels.
fn build_marks(x: &[f32], a: &Analysis) -> Vec<f64> {
    let fs = a.fs as f64;
    let hop = a.hop;
    let n = x.len() as isize;
    let mut marks: Vec<f64> = Vec::new();
    if n <= 0 || a.f0.is_empty() {
        return marks;
    }

    let nfrm = a.f0.len();
    let mut i = 0usize;
    while i < nfrm {
        if a.f0[i] <= 0.0 {
            i += 1;
            continue;
        }
        let start = i;
        while i < nfrm && a.f0[i] > 0.0 {
            i += 1;
        }
        let end = i;
        let t0 = start as f64 * hop as f64 / fs;
        let t1 = end as f64 * hop as f64 / fs;

        // Lock polarity per voiced segment using cubic energy (skew).
        let s0 = ((t0 * fs).round() as isize).clamp(0, n - 1) as usize;
        let s1 = ((t1 * fs).round() as isize).clamp(s0 as isize, n - 1) as usize;
        let mut skew = 0.0f64;
        for &v in &x[s0..s1] {
            let vf = v as f64;
            skew += vf * vf * vf;
        }
        let positive = skew >= 0.0;

        // Anchor the first mark on the strongest peak inside the first period.
        let f_start = a.f0[start].max(20.0) as f64;
        let first_period = fs / f_start;
        let search_end = (s0 as f64 + first_period).round() as isize;
        let mut init_idx = s0 as isize;
        let mut init_val = f64::NEG_INFINITY;
        let hi = search_end.min(n - 1).min(s1 as isize);
        for idx in (s0 as isize)..=hi {
            let v = x[idx as usize] as f64;
            let val = if positive { v } else { -v };
            if val > init_val {
                init_val = val;
                init_idx = idx;
            }
        }
        let init_m = refine_peak_pos(x, init_idx, positive);
        marks.push(init_m);
        let mut t = (init_m + first_period) / fs;

        let mut guard = 0usize;
        while t < t1 && guard < 200_000 {
            guard += 1;
            let fi = ((t * fs / hop as f64).round() as isize)
                .clamp(start as isize, (end - 1) as isize) as usize;
            let f = a.f0[fi].max(20.0) as f64;
            let period = fs / f;
            let pred = (t * fs).round() as isize;
            let rad = (0.30 * period).round() as isize;
            let inv_rad = 1.0 / (rad.max(1) as f64);
            let mut best_idx = pred;
            let mut best_score = f64::NEG_INFINITY;
            for j in -rad..=rad {
                let idx = pred + j;
                if idx < 0 || idx >= n {
                    continue;
                }
                let v = x[idx as usize] as f64;
                let val = if positive { v } else { -v };
                // Gentle preference for proximity to the predicted period so
                // double-peaked vowels do not jump between primary and
                // secondary glottal peaks.
                let rel = j as f64 * inv_rad;
                let score = val * (1.0 - 0.18 * rel * rel);
                if score > best_score {
                    best_score = score;
                    best_idx = idx;
                }
            }
            let m = refine_peak_pos(x, best_idx, positive);
            let ok = best_idx >= 0
                && (best_idx as usize) < x.len()
                && marks.last().map_or(true, |&last| m > last + 0.35 * period);
            if ok {
                marks.push(m);
                t = (m + period) / fs;
            } else {
                t = (pred as f64 + period) / fs;
            }
        }
    }
    marks
}

#[inline]
fn add_voiced_grain(
    y: &mut [f32],
    wsum: &mut [f32],
    x: &[f32],
    center: isize,
    mark: f64,
    half: f32,
    formant: f32,
    gain: f32,
) {
    let limit = wsum.len() as isize;
    let h_i = half.ceil() as isize;
    let inv_h = 1.0 / half;

    // Remove the local mean of the grain so that periodising a short grain
    // (e.g. a half-period window when shifting up an octave) does not create
    // a DC offset or low-frequency thump.
    let mut mean = 0.0f32;
    let mut wtot = 0.0f32;
    for k in -h_i..=h_i {
        let kf = k as f32;
        let w = 0.5 * (1.0 + (PI * kf * inv_h).cos());
        if w <= 0.0 {
            continue;
        }
        let src_pos = mark + (kf * formant) as f64;
        mean += w * sample_cubic(x, src_pos);
        wtot += w;
    }
    if wtot > 1.0e-6 {
        mean /= wtot;
    }

    for k in -h_i..=h_i {
        let oi = center + k;
        if oi < 0 || oi >= limit {
            continue;
        }
        let kf = k as f32;
        let w = 0.5 * (1.0 + (PI * kf * inv_h).cos());
        if w <= 0.0 {
            continue;
        }
        let src_pos = mark + (kf * formant) as f64;
        let v = sample_cubic(x, src_pos) - mean;
        let u = oi as usize;
        y[u] += v * w * gain;
        wsum[u] += w;
    }
}

#[inline]
fn add_unvoiced_grain(
    y: &mut [f32],
    wsum: &mut [f32],
    x: &[f32],
    center: isize,
    src_center: f64,
    half: f32,
    weight: f32,
) {
    let limit = wsum.len() as isize;
    let h_i = half.ceil() as isize;
    let inv_h = 1.0 / half;
    for k in -h_i..=h_i {
        let oi = center + k;
        if oi < 0 || oi >= limit {
            continue;
        }
        let kf = k as f32;
        let w = 0.5 * (1.0 + (PI * kf * inv_h).cos()) * weight;
        if w <= 0.0 {
            continue;
        }
        let v = sample_cubic(x, src_center + k as f64);
        let u = oi as usize;
        y[u] += v * w;
        wsum[u] += w;
    }
}

pub struct SynthResult {
    /// Mixed output (voiced + noise + silent tail).
    pub samples: Vec<f32>,
    /// Voiced (PSOLA) component, length `active_len`. Kept separate so that
    /// flag effects can process harmonics and noise independently, like the
    /// harmonic/noise model of the original engine.
    pub voiced: Vec<f32>,
    /// Unvoiced component (consonants / breath), length `active_len`.
    pub noise: Vec<f32>,
    pub voiced_grains: usize,
    #[allow(dead_code)]
    pub total_grains: usize,
    pub active_len: usize,
    pub fs: u32,
    /// Output pitch instants (voiced grain centres), used by the `MG`/`MD`
    /// hop-synchronous OLA effects.
    pub instants: Vec<usize>,
}

/// Synthesize the output waveform at `fs` using TD-PSOLA.
pub fn synthesize(
    x: &[f32],
    fs: u32,
    analysis: &Analysis,
    args: &ResamplerArgs,
    flags: &Flags,
    map: &TimeMap,
    note_hz: f64,
    out_len: usize,
) -> SynthResult {
    let marks = build_marks(x, analysis);
    let formant = (1.0 - 0.01 * flags.g as f64).clamp(0.25, 4.0) as f32;

    // OpenMoresampler's LLSM renderer only produces frames up to
    // `(nfrm_out - 1) * hop` (plus a tiny filter tail) and leaves the last
    // `4 * hop` samples as zero padding. Mirror that layout so clips do not
    // run ~20 ms too long and end abruptly in the middle of a period.
    let hop = hop_from_fs(fs);
    let body_frames = (out_len / hop).saturating_sub(4);
    let active_len = if body_frames > 1 {
        (((body_frames - 1) * hop) + 120).min(out_len)
    } else {
        out_len
    };

    let jitter = build_jitter(active_len / analysis.hop + 2, fs, analysis.hop, flags);
    // `Ms` stabilises the pitch track: it damps the Mp jitter.
    let jitter_gain = (1.0 - 0.08 * flags.ms as f32).clamp(0.05, 1.0);
    let ctx = SynthContext {
        x,
        fs,
        analysis,
        args,
        flags,
        map,
        note_hz,
        formant,
        marks: &marks,
        jitter: &jitter,
        jitter_gain,
    };

    let mut yv = vec![0.0f32; active_len];
    let mut yn = vec![0.0f32; active_len];
    let mut wsum = vec![0.0f32; active_len];
    let mut voiced_grains = 0usize;
    let mut total_grains = 0usize;

    let mut instants: Vec<usize> = Vec::new();

    let fs_f = fs as f64;
    let hop_u = ((fs as f32 * 0.0029).round() as usize).max(32);
    let half_u = (hop_u * 2) as f32;

    let mut pos: f64 = 0.0;
    let max_grains = (active_len / 8).max(1024) * 4;
    while pos < active_len as f64 && total_grains < max_grains {
        total_grains += 1;
        let t = pos / fs_f;
        let s = map.map(t);
        let (srcf0, f0o) = ctx.target_f0(t);
        let center = pos.round() as isize;
        if srcf0 > 0.0 && f0o > 0.0 && !marks.is_empty() {
            let t_out = (fs as f32 / f0o).max(4.0);
            // Exact Hann COLA half-width = target period `t_out` for both up
            // and down pitch shifts. Using `min(t_out, t_src)` on downward
            // shifts left <50 % overlap and silent gaps when `t_out >= 2*t_src`,
            // causing choppy/buzzy audio and amplitude modulation.
            let half = t_out.clamp(8.0, 16384.0);
            if let Some(mark) = nearest_mark(&marks, s * fs_f) {
                add_voiced_grain(&mut yv, &mut wsum, x, center, mark, half, formant, 1.0);
                voiced_grains += 1;
                instants.push(center.clamp(0, active_len as isize - 1) as usize);
            } else {
                add_unvoiced_grain(
                    &mut yn,
                    &mut wsum,
                    x,
                    center,
                    s * fs_f,
                    half_u * 0.5,
                    1.0,
                );
            }
            pos += t_out as f64;
        } else {
            // Weight 0.5 matches the voiced COLA sum (~1.0) because `half_u`
            // is 2 * `hop_u` (4-grain Hann overlap sums to 2.0 unweighted).
            // Matching weights prevents a level dip right at consonant->vowel joins.
            add_unvoiced_grain(&mut yn, &mut wsum, x, center, s * fs_f, half_u, 0.5);
            pos += hop_u as f64;
        }
    }

    // Normalise overlapping windows. Both voiced and unvoiced grains satisfy
    // exact COLA (`wsum == 1.0`) inside active audio; the floor only protects
    // the single-grain edges at t = 0 and t = active_len.
    for i in 0..active_len {
        let d = wsum[i].max(0.5);
        yv[i] /= d;
        yn[i] /= d;
    }

    let mut samples = vec![0.0f32; out_len];
    for i in 0..active_len {
        samples[i] = yv[i] + yn[i];
    }

    SynthResult {
        samples,
        voiced: yv,
        noise: yn,
        voiced_grains,
        total_grains,
        active_len,
        fs,
        instants,
    }
}

/// Apply OpenMoresampler-style UTAU normalisation (or plain volume scaling).
/// Scales the voiced/noise components and the mixed buffer together so the
/// harmonic/noise balance established by the flag effects is preserved.
/// Mirrors `lmix_normalize_data` / `lmix_scale_volume`.
pub fn apply_gain(
    res: &mut SynthResult,
    fs: u32,
    volume: f32,
    flags: &Flags,
    cfg: &Config,
) {
    if res.samples.is_empty() {
        return;
    }
    let gain: f32;
    if cfg.synthesis_utau_style_normalization != 0 {
        // Measure the peak from the voiced component only (mirroring C
        // `lmix_normalize_data`, which synthesizes the strongest voiced frame's
        // harmonics instead of measuring mixed noise + consonant bursts).
        let n = res.active_len.min(res.voiced.len()).min(res.noise.len());
        if n > 0 && res.voiced_grains > 2 {
            let yv = &res.voiced[..n];
            let yn = &res.noise[..n];
            let win = ((fs as f32 * 0.012) as usize).max(64).min(n);
            let step = (win / 4).max(16);
            let mut best_e = -1.0f64;
            let mut best_c = 0usize;
            let mut i = 0usize;
            while i + win <= n {
                let mut e = 0.0f64;
                for &v in &yv[i..i + win] {
                    e += (v as f64) * (v as f64);
                }
                if e > best_e {
                    best_e = e;
                    best_c = i;
                }
                i += step;
            }
            let lo = best_c;
            let hi = (best_c + win).min(n);
            let peak = yv[lo..hi]
                .iter()
                .fold(0.0f32, |acc, &v| acc.max(v.abs()));

            // Smooth voicing confidence gate to prevent catastrophic +30 dB
            // level jumps on whisper / breathy banks when a note fluctuates
            // around the minimum voiced-frame threshold.
            let mut ev = 0.0f64;
            let mut en = 0.0f64;
            for k in 0..n {
                ev += (yv[k] as f64) * (yv[k] as f64);
                en += (yn[k] as f64) * (yn[k] as f64);
            }
            let v_share = if ev + en > 1.0e-12 {
                (ev / (ev + en)).sqrt() as f32
            } else {
                0.0
            };
            let g_conf = ((res.voiced_grains as f32 - 2.0) / 8.0).clamp(0.0, 1.0);
            let e_conf = ((v_share - 0.15) / 0.35).clamp(0.0, 1.0);
            // Very quiet voiced peaks (whisper recordings with peak < 0.025)
            // would otherwise amplify noise floors by 25-200x; blend them down
            // smoothly while keeping normal singing banks (peak >= 0.03) at full
            // UTAU normalisation.
            let p_conf = ((peak - 0.015) / 0.025).clamp(0.0, 1.0);
            let conf = g_conf * e_conf * p_conf;

            if peak > 1.0e-6 && best_e > 0.0 && conf > 0.0 {
                let target = 0.005 * volume;
                let raw_gain = ((target / peak - 1.0) * 0.01 * flags.p + 1.0).clamp(0.0, 200.0);
                // Blend smoothly toward unity (or volume scaling) when voicing
                // confidence is low, so consecutive breathy/voiced notes never
                // jump abruptly in loudness.
                let base_gain = (volume * 0.01).clamp(0.0, 4.0);
                gain = base_gain + conf * (raw_gain - base_gain);
            } else {
                gain = (volume * 0.01).clamp(0.0, 4.0);
            }
        } else {
            gain = (volume * 0.01).clamp(0.0, 4.0);
        }
    } else {
        gain = volume * 0.01;
    }
    if (gain - 1.0).abs() > f32::EPSILON {
        for v in res.voiced.iter_mut() {
            *v *= gain;
        }
        for v in res.noise.iter_mut() {
            *v *= gain;
        }
        for v in res.samples.iter_mut() {
            *v *= gain;
        }
    }
}

/// Convert a note name / frequency string into the target note frequency
/// with the `t` (cents) flag applied.
pub fn note_frequency(args: &ResamplerArgs, flags: &Flags) -> f64 {
    let base = crate::args::pitch_to_hz(&args.pitch).unwrap_or(0.0);
    base * 2f64.powf(flags.t as f64 / 1200.0)
}

/// Analysis/synthesis hop size: next power of two >= fs * 5 ms (256 @ 44100).
pub fn hop_from_fs(fs: u32) -> usize {
    let target = fs as f32 * 0.005;
    let mut h = 2usize;
    while (h as f32) < target {
        h <<= 1;
    }
    h
}

/// Output frame count matching OpenMoresampler's layout:
/// `floor(length * fs / hop) * hop + 4 * hop`.
pub fn output_frame_count(length_sec: f64, fs: u32) -> usize {
    let hop = hop_from_fs(fs);
    let nfrm = (length_sec.max(0.0) * fs as f64 / hop as f64).floor() as usize;
    (nfrm * hop + 4 * hop).max(hop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::args::parse_resampler_args;
    use std::collections::HashMap;
    use std::ffi::OsString;

    fn sine(freq: f32, fs: u32, secs: f32) -> Vec<f32> {
        let n = (fs as f32 * secs) as usize;
        (0..n)
            .map(|i| (2.0 * PI * freq * i as f32 / fs as f32).sin() * 0.4)
            .collect()
    }

    #[test]
    fn yin_finds_sine_pitch() {
        let fs = 44100;
        let x = sine(220.0, fs, 0.5);
        let a = analyze(&x, fs, 80.0, 800.0);
        let mid = a.f0[a.f0.len() / 2];
        assert!((mid - 220.0).abs() < 4.0, "f0={}", mid);
        assert!(a.voiced_count() > 20);
    }

    #[test]
    fn improved_f0_bridges_longer_dropouts_than_classic() {
        let fs = 44100;
        let x = sine(220.0, fs, 0.8);
        let hop = {
            let target = fs as f32 * 0.005;
            let mut h = 2usize;
            while (h as f32) < target {
                h <<= 1;
            }
            h
        };
        // Zeroed dropouts of a few frames in the middle of a sustained vowel:
        // the classic track leaves longer gaps unvoiced, while the improved
        // path bridges them when the pitch on both sides matches (and never
        // drops below the classic voiced count).
        let center = x.len() / 2;
        let mut improved_gain = false;
        for frames in [4usize, 6, 8, 10, 12, 16] {
            let mut y = x.clone();
            let gap = hop * frames;
            for v in &mut y[center - gap / 2..center + gap / 2] {
                *v = 0.0;
            }
            let a = analyze(&y, fs, 80.0, 800.0);
            let c = analyze_classic(&y, fs, 80.0, 800.0);
            assert!(
                a.voiced_count() >= c.voiced_count(),
                "gap {} frames: improved {} classic {}",
                frames,
                a.voiced_count(),
                c.voiced_count()
            );
            if a.voiced_count() > c.voiced_count() {
                improved_gain = true;
                // The bridged frames keep the original pitch.
                let mid = a.f0[a.f0.len() / 2];
                assert!((mid - 220.0).abs() < 8.0, "bridged f0={}", mid);
            }
        }
        assert!(improved_gain, "improved F0 path did not bridge any tested gap");
    }

    #[test]
    fn yin_rejects_silence() {
        let x = vec![0.0f32; 44100];
        let a = analyze(&x, 44100, 80.0, 800.0);
        assert_eq!(a.voiced_count(), 0);
        assert!(a.clarity.iter().all(|&c| c == 0.0));
    }

    #[test]
    fn clarity_is_high_for_periodic_voiced_frames() {
        let fs = 44100;
        let x = sine(220.0, fs, 0.5);
        let a = analyze(&x, fs, 80.0, 800.0);
        assert_eq!(a.clarity.len(), a.f0.len());
        let mid = a.f0.len() / 2;
        assert!(a.f0[mid] > 0.0);
        assert!(a.clarity[mid] > 0.9, "clarity={}", a.clarity[mid]);
        assert!(a.clarity.iter().all(|&c| (0.0..=1.0).contains(&c)));
        // The classic analysis exposes the same field shape (otogen timing
        // only reads `f0`, so its low-effort output stays byte-identical).
        let c = analyze_classic(&x, fs, 80.0, 800.0);
        assert_eq!(c.clarity.len(), c.f0.len());
        let cmid = c.f0.len() / 2;
        assert!((c.f0[cmid] - 220.0).abs() < 4.0, "classic f0={}", c.f0[cmid]);
        assert!(c.clarity[cmid] > 0.9, "classic clarity={}", c.clarity[cmid]);
    }

    #[test]
    fn rsr_cache_roundtrip_and_validation() {
        let fs = 44100;
        let x = sine(220.0, fs, 0.3);
        let a = analyze(&x, fs, 80.0, 800.0);
        assert!(a.voiced_count() > 10);
        let path = std::env::temp_dir().join(format!(
            "moresampler_rs_rsr_test_{}.rsr",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        a.save_rsr(&path, 80.0, 800.0, 12345, 999).unwrap();
        let b = Analysis::load_rsr(&path, fs, 80.0, 800.0, 12345, 999).expect("cache hit");
        assert_eq!(a.f0, b.f0);
        assert_eq!(a.f0_smooth, b.f0_smooth);
        assert_eq!(a.clarity, b.clarity);
        assert_eq!(a.hop, b.hop);
        // Source size, mtime, f0 range and output rate must all match.
        assert!(Analysis::load_rsr(&path, fs, 80.0, 800.0, 12346, 999).is_none());
        assert!(Analysis::load_rsr(&path, fs, 80.0, 800.0, 12345, 1000).is_none());
        assert!(Analysis::load_rsr(&path, fs, 70.0, 800.0, 12345, 999).is_none());
        assert!(Analysis::load_rsr(&path, 48000, 80.0, 800.0, 12345, 999).is_none());
        // A cache written by an older RSR_VERSION is a cache miss, never
        // silently reused after the F0 cleanup rules change.
        let mut old_ver = std::fs::read(&path).unwrap();
        old_ver[4..8].copy_from_slice(&(RSR_VERSION - 1).to_le_bytes());
        std::fs::write(&path, &old_ver).unwrap();
        assert!(Analysis::load_rsr(&path, fs, 80.0, 800.0, 12345, 999).is_none());
        a.save_rsr(&path, 80.0, 800.0, 12345, 999).unwrap();
        // A stored NaN is rejected rather than propagated into synthesis.
        let mut nan_bytes = std::fs::read(&path).unwrap();
        nan_bytes[52..56].copy_from_slice(&f32::NAN.to_le_bytes());
        std::fs::write(&path, &nan_bytes).unwrap();
        assert!(Analysis::load_rsr(&path, fs, 80.0, 800.0, 12345, 999).is_none());
        // Truncated and garbage files are rejected.
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[52..56].copy_from_slice(&a.f0[0].to_le_bytes());
        std::fs::write(&path, &bytes[..bytes.len() - 4]).unwrap();
        assert!(Analysis::load_rsr(&path, fs, 80.0, 800.0, 12345, 999).is_none());
        std::fs::write(&path, b"RSR1xxxx").unwrap();
        assert!(Analysis::load_rsr(&path, fs, 80.0, 800.0, 12345, 999).is_none());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn rsr_cache_concurrent_saves_are_atomic() {
        let fs = 44100;
        let a = analyze(&sine(220.0, fs, 0.2), fs, 80.0, 800.0);
        let dir = std::env::temp_dir().join(format!(
            "moresampler_rs_rsr_conc_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("in.rsr");
        let threads: Vec<_> = (0..4)
            .map(|_| {
                let a = a.clone();
                let path = path.clone();
                std::thread::spawn(move || {
                    for _ in 0..8 {
                        a.save_rsr(&path, 80.0, 800.0, 12345, 999).unwrap();
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        let b = Analysis::load_rsr(&path, fs, 80.0, 800.0, 12345, 999)
            .expect("concurrent saves must leave a valid cache");
        assert_eq!(a.f0, b.f0);
        // No temporary files may be left behind.
        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, vec!["in.rsr".to_string()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn note_frequency_applies_cents() {
        let mk = |v: &[&str]| -> Vec<OsString> { v.iter().map(OsString::from).collect() };
        let argv = mk(&["in.wav", "out.wav", "A4", "100", "t100", "0", "100", "0", "0", "100", "0"]);
        let a = parse_resampler_args(&argv, &HashMap::new()).unwrap();
        let hz = note_frequency(&a, &a.flags);
        assert!((hz - 440.0 * 2f64.powf(1.0 / 12.0)).abs() < 1e-3, "hz={}", hz);
    }

    fn base_args(pitch: &str, flags: &str) -> ResamplerArgs {
        let mk = |v: &[&str]| -> Vec<OsString> { v.iter().map(OsString::from).collect() };
        let argv = mk(&[
            "in.wav", "out.wav", pitch, "100", flags, "0", "300", "150", "50", "100", "0",
            "!120", "AA#20#",
        ]);
        parse_resampler_args(&argv, &HashMap::new()).unwrap()
    }

    #[test]
    fn synth_keeps_duration_and_pitch() {
        let fs = 44100;
        // Source: 300 ms vowel-like tone at 220 Hz.
        let x = sine(220.0, fs, 0.4);
        let a = analyze(&x, fs, 80.0, 800.0);
        let args = base_args("A4", "g0B0H0P0");
        let map = TimeMap::build(&args, x.len() as f64 / fs as f64, &Config::default());
        let out_len = output_frame_count(args.length_require as f64, fs);
        let note_hz = note_frequency(&args, &args.flags);
        let res = synthesize(&x, fs, &a, &args, &args.flags, &map, note_hz, out_len);
        assert_eq!(res.samples.len(), out_len);
        assert!(res.voiced_grains > 10);
        // Middle section should be near 440 Hz.
        let mid = &res.samples[out_len / 2 - 2048..out_len / 2 + 2048];
        let mut zc = 0;
        for w in mid.windows(2) {
            if (w[0] <= 0.0) != (w[1] <= 0.0) {
                zc += 1;
            }
        }
        let est = zc as f32 * fs as f32 / (2.0 * mid.len() as f32);
        assert!((est - 440.0).abs() < 25.0, "est={}", est);
        let peak = res.samples.iter().fold(0.0f32, |m, &v| m.max(v.abs()));
        assert!(peak > 0.1 && peak < 1.0, "peak={}", peak);
    }
}
