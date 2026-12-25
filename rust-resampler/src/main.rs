//! moresampler-rs: native 64-bit UTAU / OpenUtau resampler.
//!
//! Classic invocation (same as Moresampler / UTAU resamplers):
//!   moresampler-rs <in.wav> <out.wav> <pitch> <velocity> [flags]
//!                 [offset_ms] [length_ms] [consonant_ms] [cutoff_ms]
//!                 [volume] [modulation] [!tempo] [pitchbend]

mod args;
mod audio;
mod config;
mod dsp;
mod effects;
mod flags;
mod otogen;
mod otogen_mora;

use std::collections::HashMap;
use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use args::{parse_resampler_args, usage_text};
use audio::{read_audio, resample_to, write_wav};
use config::Config;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn print_stderr(msg: &str) {
    let mut e = std::io::stderr().lock();
    let _ = writeln!(e, "{}", msg);
}

fn looks_numeric(s: &str) -> bool {
    !s.is_empty() && s.trim().parse::<f64>().is_ok()
}

/// Mirrors OpenMoresampler's `detect_mode` for UTAU/OpenUtau wavtool calls:
/// `out.wav in.wav <offset_ms> <length_expr> <p1> ...` (the slice excludes
/// the program name, so `in.wav` is argv[1], offset argv[2], length argv[3]).
/// A call is a wavtool call when the input is not `nul` and either the length
/// expression uses `@tempo+corr` syntax or the offset starts with a digit.
/// The optional next argument must look like a wavtool parameter (a number or
/// `LAST_NOTE`), which keeps numeric-pitch resampler calls on the Rust path.
fn is_wavtool_call(argv: &[OsString]) -> bool {
    if argv.len() < 4 {
        return false;
    }
    if argv[1].to_string_lossy() == "nul" {
        return false;
    }
    let offset = argv[2].to_string_lossy();
    let length = argv[3].to_string_lossy();
    let marker = length.contains('@')
        || offset
            .as_bytes()
            .first()
            .is_some_and(|b| b.is_ascii_digit());
    if !marker {
        return false;
    }
    if argv.len() >= 5 {
        let p1 = argv[4].to_string_lossy();
        return looks_numeric(&p1) || p1 == "LAST_NOTE";
    }
    true
}

/// Companion executable built from the fixed original C codebase. It handles
/// the modes that are still delegated (wavtool and LLSM data-pack synthesis);
/// otogen runs natively in Rust.
fn find_core_exe() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("MORESAMPLER_CORE") {
        let p = PathBuf::from(p);
        if p.is_file() {
            return Some(p);
        }
    }
    let dir = exe_dir();
    for name in ["moresampler-c.exe", "moresampler-core.exe"] {
        let p = dir.join(name);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

fn delegate_to_core(argv: &[OsString], mode: &str) -> ExitCode {
    let Some(core) = find_core_exe() else {
        print_stderr(&format!(
            "moresampler-rs: '{}' mode needs the companion C core (moresampler-c.exe) next to moresampler-rs.exe",
            mode
        ));
        return ExitCode::from(1);
    };
    match Command::new(&core).args(argv).status() {
        Ok(status) => match status.code() {
            Some(c) if (0..=255).contains(&c) => ExitCode::from(c as u8),
            _ => ExitCode::from(1),
        },
        Err(e) => {
            print_stderr(&format!(
                "moresampler-rs: cannot launch {}: {}",
                core.display(),
                e
            ));
            ExitCode::from(1)
        }
    }
}

fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

fn run_selftest() -> ExitCode {
    // Build a synthetic 0.5 s tone at 220 Hz and run it through the pipeline.
    let fs = 44100u32;
    let n = (fs as f32 * 0.5) as usize;
    let x: Vec<f32> = (0..n)
        .map(|i| {
            let t = i as f32 / fs as f32;
            let env = (std::f32::consts::PI * (t / 0.5)).sin().max(0.0);
            0.35 * env * (2.0 * std::f32::consts::PI * 220.0 * t).sin()
        })
        .collect();
    let a = dsp::analyze(&x, fs, 80.0, 800.0);
    let vc = a.voiced_count();
    let mid = a.f0[a.f0.len() / 2];
    println!(
        "selftest: analysis frames={} voiced={} f0_mid={:.2} Hz",
        a.f0.len(),
        vc,
        mid
    );
    if vc < 10 || (mid - 220.0).abs() > 5.0 {
        print_stderr("selftest failed: pitch analysis");
        return ExitCode::from(1);
    }
    let argv: Vec<OsString> = [
        "in.wav", "out.wav", "A4", "100", "g0B0H0P86", "0", "300", "150", "50", "100", "0",
        "!120", "AA#20#",
    ]
    .iter()
    .map(OsString::from)
    .collect();
    let args = match parse_resampler_args(&argv, &HashMap::new()) {
        Ok(a) => a,
        Err(e) => {
            print_stderr(&format!("selftest failed: {}", e));
            return ExitCode::from(1);
        }
    };
    let cfg = Config::default();
    let total_dur = x.len() as f64 / fs as f64;
    let map = dsp::TimeMap::build(&args, total_dur, &cfg);
    let out_len = dsp::output_frame_count(args.length_require as f64, fs);
    let note_hz = dsp::note_frequency(&args, &args.flags);
    let mut res = dsp::synthesize(&x, fs, &a, &args, &args.flags, &map, note_hz, out_len);
    effects::apply_pre_effects(&mut res, &args, &args.flags, &a, &map, note_hz);
    dsp::apply_gain(&mut res, fs, args.volume, &args.flags, &cfg);
    effects::apply_post_effects(&mut res, &args.flags);
    let peak = res
        .samples
        .iter()
        .fold(0.0f32, |m, &v| m.max(v.abs()));
    // Estimate pitch in the middle of the output (target A4 = 440 Hz).
    let mid_s = &res.samples[out_len / 2 - 2205..out_len / 2 + 2205];
    let mut zc = 0usize;
    for w in mid_s.windows(2) {
        if (w[0] <= 0.0) != (w[1] <= 0.0) {
            zc += 1;
        }
    }
    let est = zc as f32 * fs as f32 / (2.0 * mid_s.len() as f32);
    println!(
        "selftest: synth frames={} voiced_grains={} peak={:.4} est_f0={:.1} Hz",
        res.samples.len(),
        res.voiced_grains,
        peak,
        est
    );
    if (est - 440.0).abs() > 25.0 || peak < 0.1 || peak > 1.0 {
        print_stderr("selftest failed: synthesis");
        return ExitCode::from(1);
    }
    println!("selftest: OK");
    ExitCode::SUCCESS
}

fn run_resampler(argv: &[OsString]) -> ExitCode {
    let dir = exe_dir();
    let mut cfg = Config::default();
    cfg.load_file(&dir.join("moreconfig.txt"), true);

    // Voicebank-level configuration (the folder containing the input wav).
    let in_parent = PathBuf::from(&argv[0])
        .parent()
        .map(|p| p.to_path_buf());
    if let Some(p) = &in_parent {
        let vc = p.join("moreconfig.txt");
        if vc != dir.join("moreconfig.txt") {
            cfg.load_file(&vc, false);
        }
    }

    let args = match parse_resampler_args(argv, &cfg.meta_flags) {
        Ok(a) => a,
        Err(e) => {
            print_stderr(&format!("moresampler-rs: {}", e));
            print_stderr(usage_text());
            return ExitCode::from(1);
        }
    };

    // Analysis-only invocation (`out.wav` == "nul"): validate the input and
    // finish quickly without producing a file.
    if args.analysis_only {
        if !args.in_path.exists() {
            print_stderr(&format!(
                "moresampler-rs: input file not found: {}",
                args.in_path.display()
            ));
            return ExitCode::from(1);
        }
        return ExitCode::SUCCESS;
    }

    let audio = match read_audio(&args.in_path) {
        Ok(a) => a,
        Err(e) => {
            print_stderr(&format!("moresampler-rs: {}", e));
            return ExitCode::from(1);
        }
    };
    if audio.samples.is_empty() || audio.sample_rate == 0 {
        print_stderr("moresampler-rs: input audio is empty");
        return ExitCode::from(1);
    }

    let fs = cfg.output_sampling_rate.clamp(8000, 192000);
    let x: Vec<f32> = if audio.sample_rate != fs {
        resample_to(&audio.samples, audio.sample_rate, fs)
    } else {
        audio.samples
    };
    if x.is_empty() {
        print_stderr("moresampler-rs: input audio is empty");
        return ExitCode::from(1);
    }

    let total_dur = x.len() as f64 / fs as f64;
    let length_sec = if args.length_require < 0.0 {
        total_dur
    } else {
        args.length_require as f64
    };

    let analysis = dsp::analyze(&x, fs, cfg.analysis_f0_min, cfg.analysis_f0_max);
    let map = dsp::TimeMap::build(&args, total_dur, &cfg);
    let note_hz = dsp::note_frequency(&args, &args.flags);
    let out_len = dsp::output_frame_count(length_sec, fs);

    let mut result = dsp::synthesize(
        &x,
        fs,
        &analysis,
        &args,
        &args.flags,
        &map,
        note_hz,
        out_len,
    );
    effects::apply_pre_effects(&mut result, &args, &args.flags, &analysis, &map, note_hz);
    dsp::apply_gain(&mut result, fs, args.volume, &args.flags, &cfg);
    effects::apply_post_effects(&mut result, &args.flags);

    if let Err(e) = write_wav(&args.out_path, &result.samples, fs, cfg.output_bit_depth) {
        print_stderr(&format!("moresampler-rs: {}", e));
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    let argv: Vec<OsString> = std::env::args_os().skip(1).collect();
    if argv.is_empty() {
        print_stderr(usage_text());
        return ExitCode::from(1);
    }
    let first = argv[0].to_string_lossy().to_string();
    let lower = first.to_ascii_lowercase();
    match lower.as_str() {
        "--help" | "-h" | "/?" => {
            print!("{}", usage_text());
            return ExitCode::SUCCESS;
        }
        "--version" | "-v" => {
            println!("moresampler-rs {} (native 64-bit UTAU/OpenUtau resampler)", VERSION);
            return ExitCode::SUCCESS;
        }
        "--selftest" => return run_selftest(),
        _ => {}
    }

    // Explicit subcommands: `--otogen <dir> [opts]` / `otogen <dir> [opts]`.
    if lower == "--otogen" || lower == "otogen" {
        if argv.len() < 2 {
            print_stderr("moresampler-rs: --otogen needs a voicebank directory");
            return ExitCode::from(1);
        }
        let forwarded: Vec<OsString> = argv[1..].to_vec();
        return otogen::run_cli(&forwarded, false);
    }

    // Single-argument invocations follow OpenMoresampler's mode detection:
    // a directory (or a folder dragged onto the executable) means native
    // otogen (automatic oto.ini generation); anything else is treated as an
    // LLSM/LMIX data pack to synthesize into output.wav.
    if argv.len() == 1 {
        let p = Path::new(&argv[0]);
        if p.is_dir() {
            return otogen::run_cli(&argv, true);
        }
        return delegate_to_core(&argv, "LLSM synthesis");
    }

    // A directory as first argument with extra arguments is otogen with
    // options (e.g. `<voicebank_dir> --format romaji --yes`).
    if argv.len() >= 2 && Path::new(&argv[0]).is_dir() {
        return otogen::run_cli(&argv, false);
    }

    if argv.len() < 4 {
        print_stderr("moresampler-rs: not enough arguments");
        print_stderr(usage_text());
        return ExitCode::from(1);
    }

    if is_wavtool_call(&argv) {
        return delegate_to_core(&argv, "wavtool");
    }
    run_resampler(&argv)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn osv(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }

    #[test]
    fn detects_wavtool_and_resampler_calls() {
        // Classic UTAU chain-calling wavtool invocations.
        assert!(is_wavtool_call(&osv(&[
            "out.wav", "in.wav", "0", "500", "0", "0", "0", "100", "100", "100",
            "100", "0", "0", "0", "100",
        ])));
        assert!(is_wavtool_call(&osv(&[
            "out.wav", "in.wav", "0", "@120+0", "0", "0", "0", "100",
        ])));
        assert!(is_wavtool_call(&osv(&[
            "out.wav", "in.wav", "0", "500", "LAST_NOTE"
        ])));
        // Presamp-style wavtool call (input name = 2 chars + output name).
        assert!(is_wavtool_call(&osv(&[
            "out.wav", "xxout.wav", "0", "500", "0"
        ])));
        // Resampler calls, including analysis-only (`nul`) and numeric pitch.
        assert!(!is_wavtool_call(&osv(&[
            "in.wav", "nul", "0", "500", "0"
        ])));
        assert!(!is_wavtool_call(&osv(&[
            "in.wav", "out.wav", "F3", "119", "g0B0H0P86", "38", "250"
        ])));
        assert!(!is_wavtool_call(&osv(&[
            "in.wav", "out.wav", "60", "119", "g0B0H0P86", "38", "250"
        ])));
        // Fully ambiguous 4-arg call (`in out 60 119`) is routed like the
        // original C detect_mode does: digit-leading third argument => wavtool.
        assert!(is_wavtool_call(&osv(&["in.wav", "out.wav", "60", "119"])));
    }
}
