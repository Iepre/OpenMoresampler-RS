//! moresampler-rs: native 64-bit UTAU / OpenUtau resampler, wavtool + native
//! otogen.
//!
//! Classic invocation (same as Moresampler / UTAU resamplers):
//!   moresampler-rs <in.wav> <out.wav> <pitch> <velocity> [flags]
//!                 [offset_ms] [length_ms] [consonant_ms] [cutoff_ms]
//!                 [volume] [modulation] [!tempo] [pitchbend]
//!
//! Wavtool invocation (phrase assembly, chain-call or presamp-style):
//!   moresampler-rs <out.wav> <in.wav> <offset_ms> <length_expr>
//!                 [p1 p2 p3 v1 v2 v3 v4 overlap [p4 [p5 [v5]]]] [LAST_NOTE]
//!
//! otogen invocation (automatic oto.ini generation):
//!   moresampler-rs <voicebank_dir> [otogen options]
//!   moresampler-rs --otogen <voicebank_dir> [otogen options]
//!
//! `main` is only a tiny mode dispatcher. The resampler DSP path lives in
//! `resampler` (with `args`, `audio`, `config`, `dsp`, `effects`, `flags`) and
//! never references or initializes any otogen code or corpus state. otogen is
//! kept in its own cold modules (`otogen`, `otogen_mora`, `otogen_english`,
//! `otogen_learn`) so
//! adding features there cannot slow down ordinary resampler calls. The
//! native wavtool lives in `wavtool`.

mod args;
mod audio;
mod config;
mod cp932;
mod dsp;
mod effects;
mod flags;
mod otogen;
mod otogen_arpasing;
mod otogen_chinese;
mod otogen_english;
mod otogen_learn;
mod otogen_mora;
mod resampler;
mod wavtool;

use std::ffi::OsString;
use std::path::Path;
use std::process::ExitCode;

use args::usage_text;
use resampler::print_stderr;

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// otogen entry points are kept out of the hot resampler code layout.
#[cold]
#[inline(never)]
fn run_otogen(args: &[OsString], drag_drop: bool) -> ExitCode {
    otogen::run_cli(args, drag_drop)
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
            println!(
                "moresampler-rs {} (native 64-bit UTAU/OpenUtau resampler)",
                VERSION
            );
            return ExitCode::SUCCESS;
        }
        "--selftest" => return resampler::run_selftest(),
        _ => {}
    }

    // Explicit subcommands: `--otogen <dir> [opts]` / `otogen <dir> [opts]`.
    if lower == "--otogen" || lower == "otogen" {
        if argv.len() < 2 {
            print_stderr("moresampler-rs: --otogen needs a voicebank directory");
            return ExitCode::from(1);
        }
        let forwarded: Vec<OsString> = argv[1..].to_vec();
        return run_otogen(&forwarded, false);
    }

    // Single-argument invocations follow OpenMoresampler's mode detection:
    // a directory (or a folder dragged onto the executable) means native
    // otogen (automatic oto.ini generation); anything else is treated as an
    // LLSM/LMIX data pack to synthesize into output.wav.
    if argv.len() == 1 {
        let p = Path::new(&argv[0]);
        if p.is_dir() {
            return run_otogen(&argv, true);
        }
        return resampler::delegate_to_core(&argv, "LLSM synthesis");
    }

    // A directory as first argument with extra arguments is otogen with
    // options (e.g. `<voicebank_dir> --format romaji --yes`).
    if argv.len() >= 2 && Path::new(&argv[0]).is_dir() {
        return run_otogen(&argv, false);
    }

    if argv.len() < 4 {
        print_stderr("moresampler-rs: not enough arguments");
        print_stderr(usage_text());
        return ExitCode::from(1);
    }

    if resampler::is_wavtool_call(&argv) {
        return wavtool::run_wavtool(&argv);
    }
    resampler::run_resampler(&argv)
}
