//! Flag effects for the native Rust resampler.
//!
//! The original engine applies its flags in a harmonic/noise spectral model.
//! The Rust engine synthesises with TD-PSOLA, so effects are applied as
//! zero-phase STFT spectral shaping on the voiced and unvoiced components
//! (which are rendered separately), plus a few faithful time-domain details:
//!
//! | flag | effect |
//! |------|--------|
//! | `g`  | formant (gender) shift — applied in the PSOLA grain reader |
//! | `t`  | pitch offset in cents (note frequency) |
//! | `Y`  | accepted; ignored by the original engine as well |
//! | `e`, `Me` | duration extension method |
//! | `b`  | unvoiced consonant gain `1 + 0.05*b` |
//! | `A`  | amplitude modulation from the mel pitch slope |
//! | `P`  | UTAU normalisation strength |
//! | `u`  | accepted (no LLSM cache in the native engine) |
//! | `Mt` | tension / spectral tilt |
//! | `Mb` | Moresampler breathiness (harmonic attenuation + HF noise) |
//! | `Md` | dryness (noise component level) |
//! | `Mm` | model mix / pitch-shift tilt compensation |
//! | `Ms` | phase/track stabilisation (damps `Mp` jitter) |
//! | `ME` | formant emphasis (constant spectral gain) |
//! | `Mo` | openness (resonator around f0) |
//! | `Mr` | resonance (peaking resonator at 3200 Hz) |
//! | `MC` | coarseness (low-frequency noise cut + whisper floor) |
//! | `MG` | growl (6-period pulse modulation + pitch-instant jitter) |
//! | `MD` | distortion (alternating period gain) |
//! | `Mp` | random pitch deviation |
//! | `_m`, `_f`, `_o`, `_s`, `M<n>` | modulation override, cache skip, MRQ version, pitch scale, meta flags |
//! | `B`  | OpenUtau breathiness (band-limited noise injection) |
//! | `H`  | OpenUtau low-pass amount |

use crate::args::ResamplerArgs;
use crate::dsp::{self, Analysis, SynthResult, TimeMap};
use crate::flags::Flags;

const PI: f32 = std::f32::consts::PI;
const TAU: f32 = std::f32::consts::TAU;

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
    #[inline]
    fn f32(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / 16_777_216.0
    }
    fn normal(&mut self) -> f32 {
        let u1 = self.f32().max(1.0e-7);
        let u2 = self.f32();
        (-2.0 * u1.ln()).sqrt() * (TAU * u2).cos()
    }
}

// ---------------------------------------------------------------------------
// Small DSP building blocks
// ---------------------------------------------------------------------------

/// Cached complex FFT plan (`rustfft`). Plans are `Arc`-backed and reusable;
/// keying the cache by `(len, inverse)` avoids rebuilding setup on every frame.
fn fft_plan(len: usize, inverse: bool) -> std::sync::Arc<dyn rustfft::Fft<f32>> {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, OnceLock};
    type Cache = Mutex<HashMap<(usize, bool), Arc<dyn rustfft::Fft<f32>>>>;
    static PLANS: OnceLock<Cache> = OnceLock::new();
    let cache = PLANS.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(p) = cache.lock().ok().and_then(|m| m.get(&(len, inverse)).cloned()) {
        return p;
    }
    let mut planner = rustfft::FftPlanner::<f32>::new();
    let plan = if inverse {
        planner.plan_fft_inverse(len)
    } else {
        planner.plan_fft_forward(len)
    };
    if let Ok(mut m) = cache.lock() {
        m.insert((len, inverse), plan.clone());
    }
    plan
}

/// In-place complex FFT (forward when `invert` is false, inverse scaled by
/// `1/n` when true). `re` and `im` must have equal power-of-two length; the
/// `rustfft` engine replaces the hand-written radix-2 kernel.
fn fft(re: &mut [f32], im: &mut [f32], invert: bool) {
    use rustfft::num_complex::Complex32;
    let n = re.len();
    if n <= 1 || im.len() != n || !n.is_power_of_two() {
        return;
    }
    let mut buf: Vec<Complex32> = (0..n).map(|i| Complex32::new(re[i], im[i])).collect();
    fft_plan(n, invert).process(&mut buf);
    if invert {
        let inv = 1.0 / n as f32;
        for i in 0..n {
            re[i] = buf[i].re * inv;
            im[i] = buf[i].im * inv;
        }
    } else {
        for i in 0..n {
            re[i] = buf[i].re;
            im[i] = buf[i].im;
        }
    }
}
/// Zero-phase STFT magnitude filter. `gain(freq_hz, rel_mag, frame_index,
/// time_s)` returns a linear magnitude factor; `rel_mag` is the bin magnitude
/// relative to the frame reference magnitude (1.0 = average bin). Phase is
/// preserved (symmetric gains), and 75 % overlapped Hann analysis/synthesis
/// windows are normalised by the accumulated window weight so the identity
/// gain reconstructs the input.
fn spectral_filter<F>(x: &mut [f32], fs: u32, mut gain: F)
where
    F: FnMut(f32, f32, usize, f64) -> f32,
{
    let n = x.len();
    if n == 0 || fs == 0 {
        return;
    }
    let target = fs as f32 * 0.023;
    let mut nfft = 256usize;
    while (nfft as f32) < target && nfft < 4096 {
        nfft <<= 1;
    }
    let hop = nfft / 4;
    let mut win = vec![0.0f32; nfft];
    for i in 0..nfft {
        win[i] = 0.5 - 0.5 * (TAU * i as f32 / nfft as f32).cos();
    }
    let pad = nfft;
    let total = n + 2 * pad;
    let mut out = vec![0.0f32; total];
    let mut wsum = vec![0.0f32; total];
    let mut re = vec![0.0f32; nfft];
    let mut im = vec![0.0f32; nfft];
    let frames = (total - nfft) / hop + 1;
    let fs_f = fs as f32;
    for fi in 0..frames {
        let start = fi * hop;
        for j in 0..nfft {
            let idx = start + j;
            let s = if idx >= pad && idx < pad + n {
                x[idx - pad]
            } else {
                0.0
            };
            re[j] = s * win[j];
            im[j] = 0.0;
        }
        fft(&mut re, &mut im, false);
        let center = (start as f64 + nfft as f64 * 0.5 - pad as f64).max(0.0) / fs as f64;
        let nbin = nfft / 2;
        let mut sum2 = 0.0f64;
        for k in 0..=nbin {
            let re_k = re[k] as f64;
            let im_k = im[k] as f64;
            sum2 += re_k * re_k + im_k * im_k;
        }
        let mref = (sum2 / (nbin + 1) as f64).sqrt().max(1.0e-12) as f32;
        for k in 0..=nbin {
            let f = k as f32 * fs_f / nfft as f32;
            let re_k = re[k] as f64;
            let im_k = im[k] as f64;
            let rel = ((re_k * re_k + im_k * im_k).sqrt() as f32) / mref;
            let g = gain(f, rel, fi, center);
            if g == 1.0 {
                continue;
            }
            re[k] *= g;
            im[k] *= g;
            if k > 0 && k < nbin {
                re[nfft - k] *= g;
                im[nfft - k] *= g;
            }
        }
        fft(&mut re, &mut im, true);
        for j in 0..nfft {
            let idx = start + j;
            let w = win[j];
            out[idx] += re[j] * w;
            wsum[idx] += w * w;
        }
    }
    for i in 0..n {
        let w = wsum[i + pad].max(1.0e-4);
        x[i] = out[i + pad] / w;
    }
}

struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    x1: f32,
    x2: f32,
    y1: f32,
    y2: f32,
}

impl Biquad {
    fn new(b0: f32, b1: f32, b2: f32, a0: f32, a1: f32, a2: f32) -> Self {
        Biquad {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
            x1: 0.0,
            x2: 0.0,
            y1: 0.0,
            y2: 0.0,
        }
    }
    fn highpass(fc: f32, fs: u32) -> Self {
        let fc = fc.clamp(10.0, 0.45 * fs as f32);
        let w0 = TAU * fc / fs as f32;
        let (sn, cs) = w0.sin_cos();
        let alpha = sn / (2.0 * 0.70710678);
        Biquad::new(
            (1.0 + cs) * 0.5,
            -(1.0 + cs),
            (1.0 + cs) * 0.5,
            1.0 + alpha,
            -2.0 * cs,
            1.0 - alpha,
        )
    }
    fn lowpass(fc: f32, fs: u32) -> Self {
        let fc = fc.clamp(10.0, 0.45 * fs as f32);
        let w0 = TAU * fc / fs as f32;
        let (sn, cs) = w0.sin_cos();
        let alpha = sn / (2.0 * 0.70710678);
        Biquad::new(
            (1.0 - cs) * 0.5,
            1.0 - cs,
            (1.0 - cs) * 0.5,
            1.0 + alpha,
            -2.0 * cs,
            1.0 - alpha,
        )
    }
    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.b1 * self.x1 + self.b2 * self.x2
            - self.a1 * self.y1
            - self.a2 * self.y2;
        self.x2 = self.x1;
        self.x1 = x;
        self.y2 = self.y1;
        self.y1 = y;
        y
    }
}

/// Short-time RMS envelope of `x`, interpolated to one value per sample.
fn rms_envelope(x: &[f32], fs: u32) -> Vec<f32> {
    let n = x.len();
    if n == 0 {
        return Vec::new();
    }
    let block = ((fs as f32 * 0.012) as usize).max(32);
    let nb = (n + block - 1) / block;
    let mut e = vec![0.0f32; nb];
    for b in 0..nb {
        let s = b * block;
        let t = ((b + 1) * block).min(n);
        let mut acc = 0.0f64;
        for &v in &x[s..t] {
            acc += (v as f64) * (v as f64);
        }
        e[b] = (acc / (t - s).max(1) as f64).sqrt() as f32;
    }
    let mut sm = e.clone();
    for i in 0..nb {
        let a = e[i.saturating_sub(1)];
        let b = e[i];
        let c = e[(i + 1).min(nb - 1)];
        sm[i] = 0.25 * a + 0.5 * b + 0.25 * c;
    }
    let mut out = vec![0.0f32; n];
    for i in 0..n {
        let pos = (i as f32 + 0.5) / block as f32 - 0.5;
        let p = pos.clamp(0.0, (nb - 1) as f32);
        let k = p.floor() as usize;
        let f = p - k as f32;
        let k1 = (k + 1).min(nb - 1);
        out[i] = sm[k] * (1.0 - f) + sm[k1] * f;
    }
    out
}

fn inject_noise(dst: &mut [f32], env: &[f32], filters: &mut [Biquad], level: f32, rng: &mut Rng) {
    let n = dst.len().min(env.len());
    if level <= 0.0 {
        return;
    }
    for i in 0..n {
        let mut v = rng.normal();
        for f in filters.iter_mut() {
            v = f.process(v);
        }
        dst[i] += v * env[i] * level;
    }
}

// ---------------------------------------------------------------------------
// Spectral response curves
// ---------------------------------------------------------------------------

/// Magnitude of `c / (1 - b*z^-1 - a*z^-2)` on the unit circle at `theta`.
fn resonator_mag(a: f64, b: f64, c: f64, theta: f64) -> f64 {
    let z1r = (-theta).cos();
    let z1i = (-theta).sin();
    let z2r = (-2.0 * theta).cos();
    let z2i = (-2.0 * theta).sin();
    let dr = 1.0 - b * z1r - a * z2r;
    let di = -b * z1i - a * z2i;
    c / (dr * dr + di * di).sqrt()
}

/// `Mo` openness: notch/boost profile around the target f0.
fn mo_gain(f: f32, fs: f32, f0: f32, mo: f32) -> f32 {
    let fs_d = fs as f64 * 1.0;
    let a = -(-600.0 * std::f64::consts::PI / fs_d).exp();
    let b = -2.0 * (-300.0 * std::f64::consts::PI / fs_d).exp();
    let c = 1.0 - (a + b);
    let scale = 1.0 / resonator_mag(a, b, c, std::f64::consts::PI);
    let omega = f0 as f64 / fs_d * std::f64::consts::TAU;
    let theta = f as f64 / fs_d * std::f64::consts::TAU - omega + std::f64::consts::PI;
    let mag = (resonator_mag(a, b, c, theta) * scale).max(1.0e-12);
    let g = 2.0f64.powf(-mag.log2() * mo as f64 / 300.0);
    g.clamp(1.0e-3, 1.0e3) as f32
}

/// `Mr` resonance: peaking resonator fixed at 3200 Hz.
fn mr_gain(f: f32, fs: f32, mr: f32) -> f32 {
    let inv_fs = 1.0 / fs as f64;
    let a = -(-2000.0 * std::f64::consts::PI * inv_fs).exp();
    let b = -2.0 * (-1000.0 * std::f64::consts::PI * inv_fs).exp();
    let c = 1.0 - (a + b);
    let scale = 1.0 / resonator_mag(a, b, c, std::f64::consts::PI);
    let omega = 3200.0 * std::f64::consts::TAU * inv_fs;
    let theta = f as f64 * inv_fs * std::f64::consts::TAU - omega + std::f64::consts::PI;
    let mag = resonator_mag(a, b, c, theta) * scale;
    let mr_eff = if mr <= 0.0 { mr as f64 * 10.0 / 101.0 } else { mr as f64 };
    (1.0 + mr_eff * (mag * 0.1)).clamp(0.01, 20.0) as f32
}

fn interp_log_table(f: f32, pts: &[(f32, f32)]) -> f32 {
    let lf = f.max(20.0).log2();
    if lf <= pts[0].0.log2() {
        return pts[0].1;
    }
    for w in pts.windows(2) {
        let (f0, v0) = w[0];
        let (f1, v1) = w[1];
        let a = f0.log2();
        let b = f1.log2();
        if lf <= b {
            let t = (lf - a) / (b - a);
            return v0 + (v1 - v0) * t;
        }
    }
    pts[pts.len() - 1].1
}

/// `Mt` tension: spectral tilt measured from the reference engine.
fn mt_gain(f: f32, mt: f32) -> f32 {
    if mt == 0.0 {
        return 1.0;
    }
    const POS: [(f32, f32); 12] = [
        (60.0, -1.0),
        (150.0, -11.5),
        (350.0, -8.8),
        (750.0, -2.2),
        (1400.0, 2.4),
        (2400.0, 6.2),
        (3600.0, 7.2),
        (5500.0, 9.3),
        (8500.0, 10.5),
        (12000.0, 9.0),
        (16000.0, 2.0),
        (20000.0, 1.0),
    ];
    const NEG: [(f32, f32); 12] = [
        (60.0, 1.0),
        (175.0, 5.8),
        (350.0, -1.4),
        (750.0, -6.8),
        (1400.0, -9.7),
        (2400.0, -10.5),
        (3600.0, -10.6),
        (5500.0, -7.4),
        (8500.0, -6.6),
        (12000.0, 0.0),
        (16000.0, 0.5),
        (20000.0, 0.5),
    ];
    let (tbl, scale) = if mt > 0.0 {
        (&POS, mt / 80.0)
    } else {
        (&NEG, -mt / 80.0)
    };
    let db = interp_log_table(f, tbl) * scale;
    10.0f32.powf(db / 20.0)
}

/// Approximate `Mm` model-mix tilt: at Mm < 100 the LF envelope compensation
/// of the pitch shift is only partially applied. The effect is subtle in the
/// original engine (a few percent tilt), so keep the slope gentle.
fn mm_gain(f: f32, srcf0: f32, tgtf0: f32, mm: f32) -> f32 {
    if mm >= 99.9 || srcf0 <= 0.0 || tgtf0 <= 0.0 {
        return 1.0;
    }
    let w = 1.0 - mm / 100.0;
    let ratio = (srcf0 / tgtf0).log2();
    let oct = (f.max(100.0) / 400.0).log2().max(0.0);
    let log2g = w * oct * 0.06 * (0.3 - ratio);
    2.0f32.powf(log2g.clamp(-0.5, 0.5))
}

/// `ME` formant emphasis: the original scales the log-magnitude spectrum by
/// `1 + ME*k` (k = 0.005 for ME >= 0, 0.0025 for ME < 0), which raises spectral
/// peaks relative to the valleys. In the reference output the audible effect
/// is gentle (about ±1 dB across bands with a slight brightening for ME > 0),
/// so scale the power-law peak emphasis down and add a matching mild tilt.
fn me_gain(f: f32, rel_mag: f32, me: f32) -> f32 {
    if me == 0.0 {
        return 1.0;
    }
    let k = if me >= 0.0 { 0.005 } else { 0.0025 };
    let e = (me * k) as f64 * 0.30;
    // Limit the magnitude range so spectral valleys (noise between the
    // harmonics) are not over-attenuated; the emphasis stays on the peaks.
    let r = (rel_mag as f64).clamp(0.4, 4.0);
    let emph = r.powf(e);
    let tilt = 2f64.powf(
        me as f64 * 0.0012 * ((f as f64).max(50.0) / 700.0).log2(),
    );
    ((emph * tilt) as f32).clamp(0.05, 20.0)
}

fn hz_to_mel(f: f64) -> f64 {
    2595.0 * (1.0 + f / 700.0).log10()
}

/// Average magnitude spectrum of `x` (Hann STFT, smoothed across frequency,
/// RMS-normalised to 1 across bins). Used to give generated aspiration noise
/// the formant colour of the voiced material instead of a flat hiss.
fn average_magnitude_spectrum(x: &[f32], _fs: u32) -> Vec<f32> {
    let nfft = 1024usize;
    let hop = nfft / 2;
    let n = x.len();
    let nbin = nfft / 2 + 1;
    let mut acc = vec![0.0f64; nbin];
    if n == 0 {
        return vec![1.0; nbin];
    }
    let mut win = vec![0.0f32; nfft];
    for (i, w) in win.iter_mut().enumerate() {
        *w = 0.5 - 0.5 * (TAU * i as f32 / nfft as f32).cos();
    }
    let mut re = vec![0.0f32; nfft];
    let mut im = vec![0.0f32; nfft];
    let mut frames = 0usize;
    let mut start = 0usize;
    loop {
        for j in 0..nfft {
            let v = if start + j < n { x[start + j] } else { 0.0 };
            re[j] = v * win[j];
            im[j] = 0.0;
        }
        fft(&mut re, &mut im, false);
        for k in 0..nbin {
            acc[k] += (re[k] as f64) * (re[k] as f64) + (im[k] as f64) * (im[k] as f64);
        }
        frames += 1;
        if start + nfft >= n || frames >= 256 {
            break;
        }
        start += hop;
    }
    let mut env: Vec<f32> = acc
        .iter()
        .map(|&p| ((p / frames as f64).sqrt()) as f32)
        .collect();
    // Smooth across frequency (±3 bins) to remove harmonic ripple.
    let raw = env.clone();
    for k in 0..nbin {
        let lo = k.saturating_sub(3);
        let hi = (k + 3).min(nbin - 1);
        let mut s = 0.0f32;
        for &v in &raw[lo..=hi] {
            s += v;
        }
        env[k] = s / (hi - lo + 1) as f32;
    }
    // RMS-normalise so noise level calibration is independent of the input.
    let mut p = 0.0f64;
    for &v in &env {
        p += (v as f64) * (v as f64);
    }
    let rms = (p / nbin as f64).sqrt().max(1.0e-9);
    for v in env.iter_mut() {
        *v = (*v as f64 / rms) as f32;
    }
    // A slight floor keeps the noise from becoming completely band-limited.
    for v in env.iter_mut() {
        if *v < 0.05 {
            *v = 0.05;
        }
    }
    env
}

fn note_f0_at(note_hz: f64, args: &ResamplerArgs, t: f64) -> f64 {
    if note_hz <= 0.0 {
        return 0.0;
    }
    let cents = dsp::pitchbend_cents(args, t) as f64;
    note_hz * 2f64.powf(cents / 1200.0)
}

// ---------------------------------------------------------------------------
// MG / MD hop-synchronous OLA (port of lmix_ola_band)
// ---------------------------------------------------------------------------

/// Port of `lmix_ola_band`: overlap-add `x` with Hann windows centred on the
/// pitch instants, weighting each grain by the growl pulse cycle and the
/// alternating distortion gain. `weight` is accumulated at the un-jittered
/// centre while the signal is added at `t + jitter`, exactly like the
/// original, and samples with less than unit window coverage are filled with
/// the dry signal.
fn ola_band(
    x: &[f32],
    instants: &[usize],
    depth: f32,
    growl: f32,
    distortion: f32,
    rng: &mut Rng,
) -> Vec<f32> {
    const CYCLE: [f32; 6] = [
        -0.89830506, -0.69491524, -0.18644071, 0.62711865, 0.83050841, 0.32203388,
    ];
    let ny = x.len();
    let mut acc = vec![0.0f32; ny];
    let mut weight = vec![0.0f32; ny];
    let ninst = instants.len();
    if ninst == 0 {
        return x.to_vec();
    }
    for i in 0..ninst {
        let center = instants[i] as isize;
        let half = if i == 0 {
            if ninst > 1 {
                instants[1] as isize - center
            } else {
                0
            }
        } else if i > 1 && i < ninst - 1 {
            let fwd = instants[i + 1] as isize - center;
            let bwd = center - instants[i - 1] as isize;
            fwd.min(bwd)
        } else {
            center - instants[i - 1] as isize
        };
        if half <= 1 {
            continue;
        }
        let winlen = (2 * half) as usize;
        let mut win = vec![0.0f32; winlen];
        let denom = (winlen - 1) as f64;
        for (t, w) in win.iter_mut().enumerate() {
            *w = ((1.0 - (t as f64 * TAU as f64 / denom).cos()) * 0.5) as f32;
        }
        let jitter = if depth > 0.2 {
            let r = rng.f32() as f64;
            ((r + (i as f64 * std::f64::consts::PI / 3.0).cos() - 0.5)
                * half as f64
                * (0.03 * growl as f64)) as isize
        } else {
            0
        };
        let pulsed = depth * CYCLE[i % 6];
        let g0 = (((rng.f32() - 0.5) * 0.3 + pulsed) * (1.5 * growl) + 1.0) as f32;
        let sign = if i & 1 != 0 { -1.5f32 } else { 0.5f32 };
        let gain = ((rng.f32() + sign) * (depth * 1.5 * distortion) + g0) as f32;
        let t0 = center - half;
        let t1 = center + half;
        for t in t0..t1 {
            if t < 0 || t >= ny as isize - 1 {
                continue;
            }
            let src = t as usize;
            let wi = (t - t0) as usize;
            let w = win[wi];
            weight[src] += w;
            let dst = t + jitter;
            if dst < 0 || dst >= ny as isize - 1 {
                continue;
            }
            acc[dst as usize] += w * x[src] * gain;
        }
    }
    for i in 0..ny {
        let fill = if weight[i] <= 1.0 {
            (1.0 - weight[i]) * x[i]
        } else {
            0.0
        };
        acc[i] += fill;
    }
    acc
}

/// 32-tap Hann-windowed sinc low-pass at 1500 Hz, matching the FIR used by
/// `lmix_render_wave` to split the signal into a low band and its residual.
fn lowpass_1500_fir(fs: u32) -> Vec<f32> {
    let order = 32usize;
    let fc = (1500.0 / fs as f64).min(0.45);
    let mid = (order / 2) as f64;
    let mut h = vec![0.0f64; order];
    let mut sum = 0.0f64;
    for (n, v) in h.iter_mut().enumerate() {
        let x = n as f64 - mid;
        let sinc = if x.abs() < 1.0e-9 {
            1.0
        } else {
            let a = TAU as f64 * fc * x;
            a.sin() / a
        };
        let win = 0.5 - 0.5 * (TAU as f64 * n as f64 / (order - 1) as f64).cos();
        *v = 2.0 * fc * sinc * win;
        sum += *v;
    }
    // Normalise to unity DC gain.
    if sum.abs() > 1.0e-9 {
        for v in h.iter_mut() {
            *v /= sum;
        }
    }
    h.into_iter().map(|v| v as f32).collect()
}

/// Apply `MG` growl / `MD` distortion to the rendered samples.
fn apply_growl_distortion(
    samples: &mut [f32],
    fs: u32,
    instants: &[usize],
    mg: f32,
    md2: f32,
) {
    let n = samples.len();
    if n == 0 {
        return;
    }
    let fir = lowpass_1500_fir(fs);
    let half = (fir.len() / 2) as isize;
    let mut low = vec![0.0f32; n];
    for i in 0..n {
        let mut s = 0.0f64;
        for (k, &hk) in fir.iter().enumerate() {
            let idx = i as isize + half - k as isize;
            if idx >= 0 && idx < n as isize {
                s += hk as f64 * samples[idx as usize] as f64;
            }
        }
        low[i] = s as f32;
    }
    let high: Vec<f32> = (0..n).map(|i| samples[i] - low[i]).collect();
    let growl = mg * 0.01;
    let distortion = md2 * 0.01;
    let mut rng = Rng::new(0x9E37_79B9_7F4A_7C15);
    let low_o = ola_band(&low, instants, 0.1, growl, distortion, &mut rng);
    let high_o = ola_band(&high, instants, 0.5, growl, distortion, &mut rng);
    for i in 0..n {
        samples[i] = low_o[i] + high_o[i];
    }
}

// ---------------------------------------------------------------------------
// Pre-normalisation effects
// ---------------------------------------------------------------------------

/// Apply all flag effects that the original engine runs before
/// normalisation: spectral shaping of voiced/unvoiced components, noise
/// injection for `Mb`/`MC`, the `b`/`Md` unvoiced gains and the `A`
/// amplitude envelope.
#[allow(clippy::too_many_arguments)]
pub fn apply_pre_effects(
    res: &mut SynthResult,
    args: &ResamplerArgs,
    flags: &Flags,
    analysis: &Analysis,
    map: &TimeMap,
    note_hz: f64,
) {
    let fs = res.fs;
    let n = res
        .active_len
        .min(res.voiced.len())
        .min(res.noise.len())
        .min(res.samples.len());
    if n == 0 {
        return;
    }
    let fs_f = fs as f32;
    // ---- Voiced component: Mt, Mo, Mr, Mm, ME ----
    let voiced_spectral = flags.mt != 0.0
        || flags.mo != 0.0
        || flags.mr != 0.0
        || flags.me != 0.0
        || (flags.mm < 99.9 && note_hz > 0.0);
    if voiced_spectral {
        spectral_filter(&mut res.voiced[..n], fs, |f, rel, _fi, t| {
            let mut g = 1.0f32;
            if flags.mt != 0.0 {
                g *= mt_gain(f, flags.mt);
            }
            let f0 = note_f0_at(note_hz, args, t) as f32;
            if flags.mo != 0.0 {
                g *= mo_gain(f, fs_f, f0.max(20.0), flags.mo);
            }
            if flags.mr != 0.0 {
                g *= mr_gain(f, fs_f, flags.mr);
            }
            if flags.me != 0.0 {
                g *= me_gain(f, rel, flags.me);
            }
            if flags.mm < 99.9 && note_hz > 0.0 {
                let s = map.map(t);
                let srcf0 = analysis.f0_smooth_at(s);
                if srcf0 > 1.0 && f0 > 0.0 {
                    g *= mm_gain(f, srcf0, f0, flags.mm);
                }
            }
            g
        });
    }

    // ---- Unvoiced (noise) component: b, Mb, MC, Md ----
    let noise_spectral =
        flags.b != 0.0 || flags.mb != 0.0 || flags.mc != 0.0 || flags.md != 0.0;
    if noise_spectral {
        let b_gain = 1.0 + 0.05 * flags.b;
        let mb_scale = if flags.mb < 0.0 {
            (flags.mb + 100.0) * 0.008 + 0.2000000001
        } else {
            1.0 + 0.01 * flags.mb
        };
        let rest = (1.0 - 0.01 * flags.mb.max(0.0)).clamp(0.0, 1.0);
        let md_scale = (0.025 * flags.md).exp().clamp(0.15, 4.0);
        spectral_filter(&mut res.noise[..n], fs, |f, _rel, _fi, _t| {
            let mut g = b_gain * mb_scale * md_scale;
            if flags.mb > 0.0 {
                // C: noise below 3000 Hz ramps from `rest` to 1.
                let t = (f / 3000.0).clamp(0.0, 1.0);
                g *= rest + (1.0 - rest) * t;
            }
            if flags.mc > 0.0 && f < 400.0 {
                // C: low-frequency noise tilt, -0.05*MC in log2 units.
                g *= 2.0f32.powf(-0.05 * flags.mc);
            }
            g
        });
    }

    // ---- Mb / MC aspiration noise generated from the voiced envelope ----
    if flags.mb > 0.0 || flags.mc > 0.0 {
        let env = rms_envelope(&res.voiced[..n], fs);
        let mut rng = Rng::new(0x5DEE_CE66_D1A4_8B5F);
        if flags.mb > 0.0 {
            let mut chain = [
                Biquad::highpass(2500.0, fs),
                Biquad::lowpass(11000.0, fs),
            ];
            inject_noise(
                &mut res.noise[..n],
                &env,
                &mut chain,
                0.0018 * flags.mb,
                &mut rng,
            );
        }
        if flags.mc > 0.0 {
            // Whisper floor: the original builds a spectral envelope from the
            // harmonically filtered spectrum **tilted** with a fixed LF
            // roll-off (0 Hz -5, 400 Hz -2.5, 1 kHz -0.5, >= 2 kHz 0 in
            // natural-log magnitude) and floors the noise magnitude at
            // `env * MC * 0.005` (with an extra -0.05*MC below 400 Hz). The
            // harmonics themselves are not tilted; only the noise takes this
            // formant colour. Generate white noise, shape it with the average
            // voiced spectrum times the MC tilt, then add it at a level
            // proportional to MC.
            const MC_TILT: [(f32, f32); 7] = [
                (0.0, -5.0),
                (400.0, -2.5),
                (1000.0, -0.5),
                (2000.0, 0.0),
                (4000.0, 0.0),
                (8000.0, 0.0),
                (192000.0, 0.0),
            ];
            let mc_tilt = |f: f32| -> f32 {
                let mut y = -5.0f32;
                for w in MC_TILT.windows(2) {
                    let (x0, y0) = w[0];
                    let (x1, y1) = w[1];
                    if f <= x1 {
                        let t = ((f - x0) / (x1 - x0)).clamp(0.0, 1.0);
                        y = y0 + (y1 - y0) * t;
                        break;
                    }
                    y = y1;
                }
                y.exp()
            };
            let spec_env = average_magnitude_spectrum(&res.voiced[..n], fs);
            let nb = spec_env.len();
            let mut nz = vec![0.0f32; n];
            for v in nz.iter_mut() {
                *v = rng.normal();
            }
            let mc_log_tilt = (-0.05 * flags.mc as f64).exp() as f32;
            spectral_filter(&mut nz, fs, |f, _rel, _fi, _t| {
                let pos = f * (nb - 1) as f32 / (fs as f32 * 0.5);
                let k = (pos.floor() as usize).min(nb - 1);
                let frac = (pos - k as f32).clamp(0.0, 1.0);
                let k1 = (k + 1).min(nb - 1);
                let e = spec_env[k] * (1.0 - frac) + spec_env[k1] * frac;
                let tilt = if f < 400.0 {
                    mc_log_tilt + (1.0 - mc_log_tilt) * (f / 400.0)
                } else {
                    1.0
                };
                e * mc_tilt(f) * tilt
            });
            let level = 0.0042 * flags.mc;
            for i in 0..n {
                res.noise[i] += nz[i] * env[i] * level;
            }
        }
    }

    // ---- A: amplitude modulation from the mel pitch slope ----
    if flags.a != 0.0 && note_hz > 0.0 {
        let hop = dsp::hop_from_fs(fs);
        let thop = hop as f64 / fs as f64;
        let nfr = n / hop + 2;
        let mut gainf = vec![1.0f32; nfr];
        for i in 0..nfr.saturating_sub(1) {
            let t0 = i as f64 * thop;
            let t1 = (i + 1) as f64 * thop;
            let f0 = note_f0_at(note_hz, args, t0);
            let f1 = note_f0_at(note_hz, args, t1);
            if f0 > 0.0 && f1 > 0.0 {
                let r = 2f64.powf(
                    0.00001
                        * flags.a as f64
                        * ((hz_to_mel(f1) - hz_to_mel(f0)) / thop),
                )
                .clamp(0.5, 1.2);
                gainf[i] = r as f32;
            }
        }
        for i in 0..n {
            let pos = i as f32 / hop as f32;
            let k = (pos.floor() as usize).min(nfr - 1);
            let frac = pos - pos.floor();
            let g = if k + 1 < nfr {
                gainf[k] * (1.0 - frac) + gainf[k + 1] * frac
            } else {
                gainf[k]
            };
            res.voiced[i] *= g;
        }
    }

    for i in 0..n {
        res.samples[i] = res.voiced[i] + res.noise[i];
    }
}

// ---------------------------------------------------------------------------
// Post-normalisation effects
// ---------------------------------------------------------------------------

/// Apply the effects the original engine runs after normalisation
/// (`Mb`/`MC` harmonic attenuation), add the OpenUtau `B` breath noise, the
/// `H` low-pass filter, then DC-block and fade the active region.
pub fn apply_post_effects(res: &mut SynthResult, flags: &Flags) {
    let fs = res.fs;
    let n = res
        .active_len
        .min(res.voiced.len())
        .min(res.noise.len())
        .min(res.samples.len());
    if n == 0 {
        return;
    }

    // Mb / MC: broadband attenuation of the harmonic part, after the UTAU
    // normalisation (so P does not undo it).
    let mbmc = flags.mb.max(flags.mc).max(0.0);
    if mbmc > 0.0 {
        let g = (1.0 - 0.01 * mbmc).max(0.0);
        for v in res.voiced[..n].iter_mut() {
            *v *= g;
        }
    }

    // B: OpenUtau breathiness, band-limited noise following the voiced level.
    if flags.breath > 0.0 {
        let env = rms_envelope(&res.voiced[..n], fs);
        let mut rng = Rng::new(0xB4EA_7A11_5EED_1234);
        let mut chain = [
            Biquad::highpass(1200.0, fs),
            Biquad::lowpass(9000.0, fs),
        ];
        inject_noise(
            &mut res.noise[..n],
            &env,
            &mut chain,
            0.0040 * flags.breath,
            &mut rng,
        );
    }

    for i in 0..n {
        res.samples[i] = res.voiced[i] + res.noise[i];
    }

    // H: OpenUtau low-pass filter (zero-phase, smooth 4th-order-like curve).
    if flags.lowpass > 0.0 {
        let fc = (20000.0 * 0.5f32.powf(flags.lowpass / 25.0))
            .clamp(250.0, 0.45 * fs as f32);
        spectral_filter(&mut res.samples[..n], fs, |f, _rel, _fi, _t| {
            1.0 / (1.0 + (f / fc).powi(4)).sqrt()
        });
    }

    // Ms: phase-track smoothing. The original unwraps harmonic phases with a
    // coherent target, which makes the waveform fuller (about +13 % RMS for a
    // steady vowel with negligible spectral change). In TD-PSOLA the phases
    // are already coherent, so the audible effect is approximated by a
    // matching level lift on the voiced component.
    if flags.ms > 0 {
        for v in res.voiced[..n].iter_mut() {
            *v *= 1.13;
        }
        for v in res.samples[..n].iter_mut() {
            *v *= 1.13;
        }
    }

    // MG / MD: growl and distortion. The original runs a hop-synchronous
    // Hann OLA over the low band (1500 Hz low-pass) and the residual high
    // band, applying pseudo-random gain pulses / period gain alternation and
    // a small growl pitch-instant jitter (lmix_render_wave / lmix_ola_band).
    if (flags.mg != 0.0 || flags.md2 != 0.0) && res.instants.len() >= 2 {
        apply_growl_distortion(
            &mut res.samples[..n],
            fs,
            &res.instants,
            flags.mg,
            flags.md2,
        );
    }

    // DC blocker (~35 Hz one-pole high-pass) on the active region.
    {
        let r = 1.0 - (TAU * 35.0 / fs as f32);
        let mut x1 = 0.0f32;
        let mut y1 = 0.0f32;
        for v in res.samples[..n].iter_mut() {
            let inp = *v;
            let out = inp - x1 + r * y1;
            x1 = inp;
            y1 = out;
            *v = out;
        }
    }
    // Remove any remaining global mean so the output is truly DC-free.
    {
        let mean = res.samples[..n].iter().map(|&v| v as f64).sum::<f64>() / n as f64;
        let mean = mean as f32;
        if mean.is_finite() {
            for v in res.samples[..n].iter_mut() {
                *v -= mean;
            }
        }
    }

    // Short raised-cosine fades to avoid clicks at note joins. The tail fade
    // ends at `active_len`; the remainder of the buffer stays silent,
    // mirroring OpenMoresampler's trailing padding. Keep these short: the
    // wavtool overlaps note tails when joining notes, so a longer tail fade
    // would carve an audible level dip into the joined vowel, and a longer
    // head fade would soften plosive attacks.
    let fade_in = ((fs as usize * 2) / 1000).max(1); // ~2 ms
    let fade_out = ((fs as usize * 5) / 1000).max(1); // ~5 ms
    let fi = fade_in.min(n);
    for i in 0..fi {
        let d = i as f32 / fi as f32;
        res.samples[i] *= 0.5 - 0.5 * (PI * d).cos();
    }
    let fo = fade_out.min(n);
    for i in 0..fo {
        let idx = n - 1 - i;
        let d = i as f32 / fo as f32;
        res.samples[idx] *= 0.5 - 0.5 * (PI * d).cos();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fft_roundtrip() {
        let n = 256;
        let src: Vec<f32> = (0..n)
            .map(|i| (TAU * 3.0 * i as f32 / n as f32).sin() + 0.3 * i as f32 / n as f32)
            .collect();
        let mut re = src.clone();
        let mut im = vec![0.0f32; n];
        fft(&mut re, &mut im, false);
        fft(&mut re, &mut im, true);
        let err = src
            .iter()
            .zip(re.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(err < 1e-4, "err={}", err);
    }

    #[test]
    fn identity_spectral_filter() {
        let fs = 44100;
        let mut x: Vec<f32> = (0..4410)
            .map(|i| (TAU * 220.0 * i as f32 / fs as f32).sin() * 0.5)
            .collect();
        let orig = x.clone();
        spectral_filter(&mut x, fs, |_f, _rel, _i, _t| 1.0);
        let err = orig
            .iter()
            .zip(x.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(err < 1e-3, "err={}", err);
    }

    #[test]
    fn resonators_are_finite_and_peaked() {
        let fs = 44100.0;
        // Mr peaks at 3200 Hz.
        let peak = mr_gain(3200.0, fs, 80.0);
        let off = mr_gain(8000.0, fs, 80.0);
        assert!(peak > off * 1.5, "peak={} off={}", peak, off);
        let g = mo_gain(500.0, fs, 220.0, 80.0);
        assert!(g.is_finite() && g > 0.0);
    }

    #[test]
    fn tilt_and_lowpass_directions() {
        // Mt > 0 brightens, Mt < 0 darkens.
        assert!(mt_gain(8000.0, 80.0) > 1.3);
        assert!(mt_gain(8000.0, -80.0) < 0.7);
        // ME > 0 emphasises peaks and tilts brighter; ME < 0 flattens/darkens.
        assert!(me_gain(3000.0, 3.0, 80.0) > me_gain(3000.0, 0.5, 80.0));
        assert!(me_gain(3000.0, 2.0, 80.0) > me_gain(200.0, 2.0, 80.0));
        assert!(me_gain(3000.0, 2.0, -80.0) < me_gain(200.0, 2.0, -80.0));
        // Mm tilt is subtle and vanishes at the default Mm = 100.
        let g0 = mm_gain(4000.0, 220.0, 440.0, 0.0);
        assert!(g0 > 1.0 && g0 < 1.2, "g0={}", g0);
        assert_eq!(mm_gain(4000.0, 220.0, 440.0, 100.0), 1.0);
    }

    // ---- End-to-end flag effect tests on a synthetic vowel ----

    use crate::args::parse_resampler_args;
    use crate::config::Config;
    use std::collections::HashMap;
    use std::ffi::OsString;

    fn input_vowel(fs: u32) -> Vec<f32> {
        let n = (fs as f32 * 0.35) as usize;
        (0..n)
            .map(|i| {
                let t = i as f32 / fs as f32;
                let env = (PI * (t / 0.35)).sin().max(0.0);
                0.22 * env
                    * ((TAU * 220.0 * t).sin()
                        + 0.5 * (TAU * 440.0 * t).sin()
                        + 0.25 * (TAU * 660.0 * t).sin()
                        + 0.12 * (TAU * 1320.0 * t).sin())
            })
            .collect()
    }

    /// Synthesize `x` with `flags` and the full effect pipeline (P0 = no UTAU
    /// normalisation, so relative levels stay measurable).
    fn render_input(x: &[f32], flags: &str) -> Vec<f32> {
        let fs = 44100u32;
        let mk = |v: &[&str]| -> Vec<OsString> {
            v.iter().map(OsString::from).collect()
        };
        let argv = mk(&[
            "in.wav", "out.wav", "A4", "100", flags, "0", "300", "150", "50", "100", "0",
            "!120", "AA#20#",
        ]);
        let args = parse_resampler_args(&argv, &HashMap::new()).unwrap();
        let cfg = Config::default();
        let analysis = dsp::analyze(x, fs, 80.0, 800.0);
        let map = TimeMap::build(&args, x.len() as f64 / fs as f64, &cfg);
        let note_hz = dsp::note_frequency(&args, &args.flags);
        let out_len = dsp::output_frame_count(args.length_require as f64, fs);
        let mut res = dsp::synthesize(
            x, fs, &analysis, &args, &args.flags, &map, note_hz, out_len,
        );
        apply_pre_effects(&mut res, &args, &args.flags, &analysis, &map, note_hz);
        dsp::apply_gain(&mut res, fs, args.volume, &args.flags, &cfg);
        apply_post_effects(&mut res, &args.flags);
        res.samples
    }

    fn render_with(flags: &str) -> Vec<f32> {
        render_input(&input_vowel(44100), flags)
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|&v| (v as f64) * (v as f64)).sum::<f64>() / x.len().max(1) as f64)
            .sqrt() as f32
    }

    /// High-band (1.8–8 kHz) to low-band (100 Hz–1.5 kHz) energy ratio of
    /// the middle of the signal, using a Hann-windowed 8192-point FFT.
    fn hf_ratio(x: &[f32], fs: u32) -> f32 {
        let nfft = 8192usize;
        if x.len() < nfft {
            return 0.0;
        }
        let start = (x.len() - nfft) / 2;
        let mut re = vec![0.0f32; nfft];
        let mut im = vec![0.0f32; nfft];
        for i in 0..nfft {
            let w = 0.5 - 0.5 * (TAU * i as f32 / nfft as f32).cos();
            re[i] = x[start + i] * w;
        }
        fft(&mut re, &mut im, false);
        let bin_hz = fs as f32 / nfft as f32;
        let (mut low, mut high) = (0.0f64, 0.0f64);
        for k in 1..nfft / 2 {
            let f = k as f32 * bin_hz;
            let p = (re[k] as f64) * (re[k] as f64) + (im[k] as f64) * (im[k] as f64);
            if f >= 100.0 && f < 1500.0 {
                low += p;
            } else if f >= 1800.0 && f < 8000.0 {
                high += p;
            }
        }
        (high / low.max(1.0e-18)) as f32
    }

    #[test]
    fn flag_effects_change_output_and_stay_bounded() {
        let base = render_with("g0B0H0P0");
        let br = rms(&base);
        assert!(br > 0.02, "base rms={}", br);
        for flags in [
            "g0B0H0P0Mb60",
            "g0B0H0P0MC60",
            "g0B0H0P0ME80",
            "g0B0H0P0ME-80",
            "g0B0H0P0Ms8",
            "g0B0H0P0MG80",
            "g0B0H0P0MD80",
            "g0B0H0P0B80",
            "g0B0H0P0H80",
            "g0B0H0P0Mt80",
            "g0B0H0P0Mt-80",
            "g0B0H0P0Mo80",
            "g0B0H0P0Mr80",
            "g0B0H0P0Mm0",
        ] {
            let y = render_with(flags);
            assert_eq!(y.len(), base.len(), "len changed for {}", flags);
            assert!(
                y.iter().all(|v| v.is_finite()),
                "non-finite output for {}",
                flags
            );
            let peak = y.iter().fold(0.0f32, |m, &v| m.max(v.abs()));
            assert!(peak < 4.0, "peak {} for {}", peak, flags);
            let diff = y
                .iter()
                .zip(base.iter())
                .map(|(a, b)| (a - b).abs())
                .fold(0.0f32, f32::max);
            assert!(diff > 1.0e-4, "{} had no audible effect (diff={})", flags, diff);
        }
    }

    #[test]
    fn spectral_flags_move_energy_in_expected_direction() {
        let fs = 44100;
        let base = render_with("g0B0H0P0");
        let hb = hf_ratio(&base, fs);

        let mt_p = render_with("g0B0H0P0Mt80");
        let mt_n = render_with("g0B0H0P0Mt-80");
        assert!(hf_ratio(&mt_p, fs) > hb * 1.2, "Mt+ should brighten");
        assert!(hf_ratio(&mt_n, fs) < hb * 0.85, "Mt- should darken");

        // The synthetic vowel has no harmonic energy above 1.5 kHz, so the
        // base high-band figure is mostly tiny synthesis noise. H80 (fc about
        // 2.2 kHz) still clearly lowers it, but the reachable floor is about
        // half rather than near zero.
        let lp = render_with("g0B0H0P0H80");
        assert!(hf_ratio(&lp, fs) < hb * 0.65, "H80 should low-pass");

        let br = render_with("g0B0H0P0B80");
        assert!(hf_ratio(&br, fs) > hb * 1.05, "B80 should add breath noise");

        let ms = render_with("g0B0H0P0Ms8");
        let (rb, rm) = (rms(&base), rms(&ms));
        assert!(
            (rm / rb - 1.13).abs() < 0.02,
            "Ms gain={}",
            rm / rb
        );

        let mg = render_with("g0B0H0P0MG100");
        let md = render_with("g0B0H0P0MD100");
        assert!((rms(&mg) / rb - 1.0).abs() < 0.2, "MG changed level");
        assert!((rms(&md) / rb - 1.0).abs() < 0.2, "MD changed level");
    }

    #[test]
    fn md_scales_unvoiced_noise() {
        let fs = 44100u32;
        // White-noise lead-in followed by the vowel gives the synthesiser an
        // unvoiced (noise) component for Md to scale.
        let vowel = input_vowel(fs);
        let mut rng = Rng::new(0x1234_5678);
        let mut x: Vec<f32> = (0..(fs as f32 * 0.08) as usize)
            .map(|_| rng.normal() * 0.12)
            .collect();
        x.extend_from_slice(&vowel);
        let base = render_input(&x, "g0B0H0P0");
        let md = render_input(&x, "g0B0H0P0Md80");
        assert_eq!(base.len(), md.len());
        assert!(md.iter().all(|v| v.is_finite()));
        let diff = md
            .iter()
            .zip(base.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(diff > 1.0e-4, "Md80 had no effect on unvoiced noise (diff={})", diff);
    }

    #[test]
    fn mb_mc_are_bounded_and_keep_length() {
        let base = render_with("g0B0H0P0");
        for flags in ["g0B0H0P0Mb100", "g0B0H0P0MC50", "g0B0H0P0MC100"] {
            let y = render_with(flags);
            assert_eq!(y.len(), base.len());
            assert!(y.iter().all(|v| v.is_finite()));
            let r = rms(&y);
            assert!(r > 0.0 && r.is_finite(), "{} rms={}", flags, r);
        }
    }

    #[test]
    fn flag_pitch_and_meta_parsing() {
        let mk = |v: &[&str]| -> Vec<OsString> { v.iter().map(OsString::from).collect() };
        let argv = mk(&[
            "in.wav", "out.wav", "A4", "100", "g0t100_s1.2B80H20", "0", "300", "150", "50",
            "100", "0", "!120", "AA#20#",
        ]);
        let args = parse_resampler_args(&argv, &HashMap::new()).unwrap();
        assert_eq!(args.flags.g, 0.0);
        assert_eq!(args.flags.b, 0.0);
        assert_eq!(args.flags.t, 100.0);
        assert!((args.flags.pitch_scale - 1.2).abs() < 1e-5);
        assert_eq!(args.flags.breath, 80.0);
        assert_eq!(args.flags.lowpass, 20.0);
        let hz = dsp::note_frequency(&args, &args.flags);
        let expect = 440.0 * 2f64.powf(1.0 / 12.0);
        assert!((hz - expect).abs() < 1e-3, "hz={}", hz);
    }

    #[test]
    fn ola_band_reconstructs_without_growl() {
        let n = 4096usize;
        let x: Vec<f32> = (0..n)
            .map(|i| (TAU * 220.0 * i as f32 / 44100.0).sin() * 0.3)
            .collect();
        let instants: Vec<usize> = (0..n).step_by(160).collect();
        let mut rng = Rng::new(1);
        let y = ola_band(&x, &instants, 0.5, 0.0, 0.0, &mut rng);
        assert_eq!(y.len(), n);
        let err = (300..n - 300)
            .map(|i| (x[i] - y[i]).abs())
            .fold(0.0f32, f32::max);
        assert!(err < 0.02, "err={}", err);
    }

    #[test]
    fn average_spectrum_is_finite_and_normalised() {
        let x = input_vowel(44100);
        let e = average_magnitude_spectrum(&x, 44100);
        assert!(!e.is_empty());
        assert!(e.iter().all(|v| v.is_finite() && *v >= 0.0));
        let p = e.iter().map(|&v| v as f64 * v as f64).sum::<f64>() / e.len() as f64;
        assert!(p > 0.5 && p < 2.0, "p={}", p);
        // Low-pass FIR has unity DC gain.
        let fir = lowpass_1500_fir(44100);
        let s: f32 = fir.iter().sum();
        assert!((s - 1.0).abs() < 0.05, "sum={}", s);
    }
}
