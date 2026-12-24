# OpenMoresampler-RS

**moresampler-rs** is a native 64-bit UTAU / OpenUtau resampler written in Rust.
It is a standalone, dependency-free executable (`moresampler-rs.exe`) supporting
the full standard Moresampler flag set plus OpenUtau expression flags.

The **moresampler-rs v1** release distributes only the Rust resampler
(`moresampler-rs.exe`) and its source code. The legacy C build and other helper
binaries are not part of this release.

OpenMoresampler is an unofficial open-source implementation of Moresampler
0.8.4 and is not affiliated with Moresampler. The license of this project
applies only to code that the project authors are entitled to license; it does
not include or imply any license to the original Moresampler program, its
name, trademarks, models, data, or other protected content. All such rights
belong to their respective authors or rights holders. Users should determine
and obtain any required authorization for their specific use.

The project is still in a compatibility-validation stage, and output is not
guaranteed to match Moresampler 0.8.4 exactly.

## Features

- Native 64-bit Rust resampler (`rust-resampler/`), no external crate
  dependencies, built with LTO.
- Full Moresampler flag support: `g t Y e b A P u Mt Mb Md Mm Ms ME Mo Mr MC
  MG MD _m Me _f _o _s Mp M<n>` plus OpenUtau expression flags `B`
  (breathiness) and `H` (low-pass).
- `moreconfig.txt` support (output rate/bit depth, normalisation, loudness
  preservation, F0 range, meta flags).
- Mode dispatcher compatible with the original `detect_mode`: resampler calls
  run natively in Rust; wavtool, otogen, and LLSM data-pack synthesis are
  delegated to an optional companion C core executable (`moresampler-c.exe` or
  the `MORESAMPLER_CORE` environment variable) when one is supplied separately.
  The companion, its C source, and its build are not part of this repository or
  the moresampler-rs release.
- Non-interactive otogen CLI options when a companion C core is used
  (`--format`, `--yes`, `--overwrite/--update`, `--vcv/--no-vcv`,
  `--cvvc/--no-cvvc`, `--exclude/--no-exclude`, `--rename/--no-rename`,
  `--suffix`, `--help`).

See [`rust-resampler/README.md`](rust-resampler/README.md) for full
documentation: flag reference, `moreconfig.txt` keys, benchmark results, and
limitations.

## Building

```powershell
cd rust-resampler
cargo test
cargo build --release
.\target\release\moresampler-rs.exe --selftest
```

The release executable is `rust-resampler\target\release\moresampler-rs.exe`.
Rust MSVC is required to build (tested with Rust 1.100.1).

## Usage

### OpenUtau / UTAU

Select `moresampler-rs.exe` as the resampler.

Resampler argument format:

```text
moresampler-rs <input.wav> <output.wav> <pitch> <velocity> [flags] [offset] [length] [consonant] [cutoff] [volume] [modulation] [!tempo] [pitchbend]
```

### Diagnostics

```powershell
moresampler-rs.exe --version
moresampler-rs.exe --help
moresampler-rs.exe --selftest
```

## Directory structure (Rust)

| Path | Description |
| --- | --- |
| `rust-resampler/src/main.rs` | CLI, mode routing, companion delegation, resampler pipeline, WAV output |
| `rust-resampler/src/args.rs` | UTAU/OpenUtau argument and pitch-bend parsing |
| `rust-resampler/src/flags.rs` | Flag table (Moresampler flags, OpenUtau `B`/`H`, meta flags) |
| `rust-resampler/src/config.rs` | `moreconfig.txt` loader |
| `rust-resampler/src/audio.rs` | WAV/AIFF I/O and sinc sample-rate conversion |
| `rust-resampler/src/dsp.rs` | YIN F0 analysis, time mapping, TD-PSOLA, normalisation |
| `rust-resampler/src/effects.rs` | FFT/STFT filter effects, breath/growl/distortion, low-pass |
| `rust-resampler/README.md` | Full English documentation |
| `rust-resampler/moreconfig.txt` | Sample configuration file (all lines commented = defaults) |

This repository contains only the Rust resampler crate and its documentation.
There is no C source tree or C build in this repository or release.

## Known limitations

- The Rust engine is not a bit-for-bit clone of the LMIX engine; it matches
  pitch curves and perceived sound rather than individual samples.
- The Rust resampler does not read or write `.llsm` / `.llsm.tmp` / `desc.mrq`
  caches; it always analyzes the WAV input.
- Modes that require the optional companion C core (wavtool, otogen, LLSM
  synthesis) return an error if `moresampler-c.exe` is not available.

## Acknowledgements

- Moresampler and its author [Kanru Hua](https://github.com/Sleepwalking)
- [libllsm](https://github.com/Sleepwalking/libllsm)
- [Nebula](https://github.com/Sleepwalking/nebula)
- [SHIRO](https://github.com/Sleepwalking/SHIRO)
- [ciglet](https://github.com/Sleepwalking/ciglet)
