# moresampler-rs (native 64-bit Rust resampler)

`moresampler-rs.exe` is a native 64-bit UTAU / OpenUtau resampler written in
Rust. It has no crate dependencies and no compiler is required at runtime.
The **moresampler-rs v1** release distributes only this Rust executable
(`moresampler-rs.exe`); the C build and other helper binaries are not part of
the release.

`moresampler-rs.exe` also contains a mode dispatcher matching the original
`detect_mode`: resampler and diagnostic modes run natively in Rust. Other
modes (wavtool, otogen, LLSM data-pack synthesis) can be delegated to a
companion C core executable `moresampler-c.exe` if one is placed next to it or
pointed to by the `MORESAMPLER_CORE` environment variable. That companion is
optional and is not bundled in the moresampler-rs release; build it from the C
sources in the repository if you need those modes.

## Installation layout

A minimal OpenUtau / UTAU installation for the Rust resampler is:

- `Documents\OpenUtau\Resamplers\MoresamplerRS\`
  - `moresampler-rs.exe` — main resampler (Rust engine) + mode dispatcher
  - `moreconfig.txt` — optional sample configuration (source file `moreconfig.txt` in this folder; all lines commented = defaults)

The legacy 32-bit `Resamplers\moresampler.exe` is not modified.

## Modes (detected from arguments like the original `main.c`)

| Invocation | Mode | Executed by |
|---|---|---|
| `moresampler-rs <in.wav> <out.wav> <pitch> <velocity> [flags] [offset_ms] [length_ms] ...` | Resampler | **Rust** (native engine) |
| `moresampler-rs <out.wav> <in.wav> <offset_ms> <length\|@tempo+corr> <p1> ...` | Wavtool | `moresampler-c.exe` |
| `moresampler-rs <voicebank_dir> [otogen options]` | Otogen: generate `oto.ini` | `moresampler-c.exe` |
| `moresampler-rs --otogen <dir> [options]` / `moresampler-rs otogen <dir> [options]` | Otogen (explicit forms) | `moresampler-c.exe` |
| `moresampler-rs <file.llsm\|*.llsm.tmp>` | Synthesize data pack → `output.wav` | `moresampler-c.exe` |
| `moresampler-rs --help / --version / --selftest` | Help / version / DSP self-test | Rust |

Wavtool detection follows the original `detect_mode` rule: `in != "nul"` and
(`length_expr` contains `@` **or** `offset_ms` starts with a digit); an
optional next argument must be numeric or `LAST_NOTE` so numeric-pitch
resampler calls stay on the Rust path. A resampler call with `out = nul` is an
analysis-only call (no file written) and is still handled by Rust.

## Otogen: automatic `oto.ini` generation (interactive and CLI)

Otogen is the Lua 5.3 + HSMM program embedded in the C core. Running it
**without options** keeps the original interactive prompts (format →
overwrite? → VCV? → CVVC? → alias list → exclude? → rename? → suffix). When
**any prompt-answering option** below is given, otogen runs fully
non-interactively: unspecified prompts use safe defaults (romaji format,
overwrite, CVVC enabled with alias 1, no VCV, no exclude/rename, empty suffix)
and it never blocks waiting for keyboard input.

| Option | Meaning |
|---|---|
| `--format hiragana\|romaji\|english\|1\|2\|3` | Input filename format (3 = arpasing) |
| `--yes`, `-y` | Accept defaults for all prompts |
| `--overwrite` / `--update` | Overwrite `oto.ini` (default) or update an existing `oto.ini` |
| `--vcv [1..7]` / `--no-vcv` | Enable VCV (with alias-list choice) / disable VCV |
| `--cvvc [1..4]` / `--no-cvvc` | Enable CVVC (default on, alias 1) / disable CVVC |
| `--vcv-alias N`, `--cvvc-alias N` | Choose the VCV (1-7) / CVVC (1-4) alias list directly |
| `--exclude` / `--no-exclude` | Exclude phoneme aliases when alternatives exist |
| `--rename` / `--no-rename` | Rename duplicate entry names |
| `--suffix TEXT` | Suffix appended to all entries |
| `--help`, `-h` | Show otogen help |

Both `--option value` and `--option=value` (for example `--format=romaji`,
`--suffix=_soft`) are accepted. Invalid options print an error and exit with
code 1. If `oto.ini` already exists, the old file is saved as `oto.ini.bak`
before writing.

```powershell
# Interactive (same as the original)
moresampler-rs.exe "D:\voicebank"

# Scripted: romaji, CVVC alias 1, overwrite (backs up oto.ini as oto.ini.bak)
moresampler-rs.exe "D:\voicebank" --format romaji --yes

# VCV + CVVC, exclude aliases, suffix _v2
moresampler-rs.exe "D:\voicebank" --format=romaji --vcv 2 --cvvc 1 --exclude --suffix _v2 --yes

# Update an existing oto.ini
moresampler-rs.exe --otogen "D:\voicebank" --update --yes
```

## Resampler flags (Rust engine)

The parser mirrors `flag.c`: flags are 1-2 characters followed by an optional
signed number (`+`/`-`), unknown flags are ignored safely, duplicate flags keep
the first occurrence (except OpenUtau's `B`/`H`, where a later value overrides
an earlier one so `g0B0H0P86B80H40` works correctly), and meta flags `M<n>` apply
the `meta-flag-<n>` table from `moreconfig.txt` using the `set_flags` scaling.

| Flag | Effect in the Rust engine |
|---|---|
| `g` | Gender/formant: grain read speed `clamp(1 - 0.01*g, 0.25, 4.0)` (positive = thinner/brighter, negative = deeper/fuller) |
| `t` | Pitch shift in cents, ±1200 |
| `Y` | Recognised for compatibility; no audible change |
| `e` / `Me` | Force duration extension method (1 = linear interpolation, -1 = ping-pong) |
| `b` | Raise unvoiced noise level (`1 + 0.05*b`), matching the original breathy blend |
| `A` | Amplitude modulation from pitch (mel) slope — positive boosts rising pitch |
| `P` | UTAU-style loudness normalisation (default 86; `P0` disables it) |
| `u` | UTAU compatibility flag, recognised but no output change |
| `Mt` | Spectral tilt: positive = brighter, negative = darker |
| `Mb` | Moresampler breathiness: positive attenuates harmonics, filters noise below 3 kHz, adds 2.5–11 kHz aspiration noise; negative adjusts noise level slightly |
| `Md` | Adjusts the unvoiced (noise) component level |
| `Mm` | Recovers original formants when changing pitch (default 100 = off; lower values preserve the source spectral colour) |
| `Ms` | Harmonic phase smoothing: when `> 0` lifts RMS by ~13% (matching the measured C core lift) and reduces `Mp` jitter |
| `ME` | Formant emphasis: positive emphasises spectral peaks with a mild bright tilt, negative flattens/darkens slightly (gentle, as in the reference) |
| `Mo` | Note-F0 resonance (positive = darker, negative = brighter) |
| `Mr` | Reference-based spectral tilt (positive = brighter) |
| `MC` | Whisper/breathiness: attenuates harmonics and adds aspiration noise shaped by the voiced spectral envelope (with the original low-frequency tilt) |
| `MG` | Growl: cycle-synchronous OLA with pseudo-random gain pulses and mild pitch jitter (port of `lmix_ola_band`) |
| `MD` | Distortion: alternating cycle gain OLA on the low band and the high-band residual |
| `_m` | Override initial pitch modulation; an explicit modulation argument wins |
| `_f` | Recognised for compatibility with the original `skip_llsm` flag |
| `_o` | Recognised for compatibility; no audible change |
| `_s` | Source pitch scale (`_s1.2` = source pitch ×1.2) |
| `Mp` | Add small noise proportional to the percentage for subtle roughness |
| `M<n>` | Apply meta flag `n` from `moreconfig.txt` (with the `set_flags` multiplier syntax of `flag.c`) |
| `B` | **OpenUtau expression flag**: breathiness 0–100, adds breath noise shaped over 1.2–9 kHz |
| `H` | **OpenUtau expression flag**: low-pass 0–100 (4th-order-like curve, cutoff `20 kHz * 0.5^(H/25)`; higher = darker) |

Note: the Rust engine is not a bit-for-bit copy of LMIX; its effect flags are
tuned against measurements of the C core (see the comparison section). Use
`moresampler-c.exe` as the resampler when exact sample-level compatibility
with the original engine is required.

## `moreconfig.txt`

Place next to `moresampler-rs.exe` (global) or in the voicebank directory
(overrides global). One `<key> <value>` per line; lines starting with `#` are
comments:

- `output-sampling-rate <Hz>` (8000–192000)
- `output-bit-depth <8|16|24|32>`
- `resampler-compatibility on|off`
- `synthesis-utau-style-normalization full|voiced|off`
- `synthesis-loudness-preservation on|off`
- `synthesis-duration-extension-method auto|stretch|<other>`
- `analysis-f0-range-from-path on|off`
- `analysis-f0-min <Hz>`, `analysis-f0-max <Hz>`
- `meta-flag-<n> <flag string>` (0 ≤ n ≤ 4095)

## Rust resampler algorithm

1. **Analysis**: YIN over ~32 ms frames, hop = `hop_from_fs(fs)` (256 samples
   at 44.1 kHz), F0 range 80–800 Hz; voiced F0 is smoothed with a ~50 ms moving
   average and filled across unvoiced gaps.
2. **Time mapping** (`dsp::TimeMap`): models `lmix_modify_data`:
   `stretch = 2^(1 - 0.01*velocity) * fixed_length`,
   `left = offset + fixed_length`, `right = total_dur - stretch_end`,
   method 1 = linear interpolation, method 2 = ping-pong repetition over
   `[left, right]`; the method is selected like the C implementation.
3. **Pitch bend**: character pairs decode to `high*64 + value`, values
   `>= 2048` wrap by `-4096`; a trailing 0 is appended; time step is
   `0.625 / tempo` seconds; Catmull-Rom interpolation.
4. **TD-PSOLA synthesis**: pitch marks at positive (or negative) waveform
   peaks, marks spread by period; each Hann grain is centred on the nearest
   mark and read at `formant = clamp(1 - 0.01*g, 0.25, 4.0)`. Voiced and
   unvoiced components are synthesized separately
   (`SynthResult { voiced, noise }`) so flags affect the right component.
5. **Pre-normalisation effects** (`effects::apply_pre_effects`): STFT spectral
   filtering for `Mt`, `Mo`, `Mr`, `ME`, `Mm` on the voiced component; `b`,
   `Mb`, `MC`, `Md` on noise; `Mb`/`MC` aspiration noise generated from the
   voiced spectral envelope; `A` amplitude modulation. `MG`/`MD` run later.
6. **Gain / normalisation** (`dsp::apply_gain`): models
   `lmix_normalize_data`: finds the strongest 12 ms frame and applies
   `gain = (0.005*volume/peak - 1)*(P/100)+1` when there are > 4 voiced grains,
   with the original `Mb`/`MC`/`ME` gain factors.
7. **Post-normalisation effects** (`effects::apply_post_effects`): harmonic
   attenuation for `Mb`/`MC`, `B` breath noise, `H` low-pass, `Ms` level lift,
   `MG` growl / `MD` distortion OLA (`ola_band`, `lowpass_1500_fir`), 35 Hz DC
   blocker + mean removal, 1 ms fade-in / 5 ms fade-out; the tail stays silent.
8. Output length: `floor(length*fs/hop)*hop + 4*hop` samples (`hop = 256` at
   44.1 kHz); active audio ends at `(nfrm_out-1)*hop + 120`, and the remainder
   is silent (matching Moresampler).

## Build & test

```powershell
# Rust (requires Rust MSVC; tested with Rust 1.100.1)
cd rust-resampler
cargo test            # 25 unit tests (parser, FFT, flags, OLA, energy direction, ...)
cargo build --release # target\release\moresampler-rs.exe
.\target\release\moresampler-rs.exe --selftest

# Optional companion C core (not part of the moresampler-rs release;
# requires GCC/MinGW and CMake; build from the repository root)
cmake -S .. -B ..\build64 -G "MinGW Makefiles" -DMORESAMPLER_ARCH=64 -DCMAKE_BUILD_TYPE=Release
cmake --build ..\build64 --parallel
# -> ..\build64\moresampler.exe  (copy next to moresampler-rs.exe as moresampler-c.exe if needed)
```

## Rust source layout

| File | Contents |
|---|---|
| `src/main.rs` | CLI, mode routing, C core delegation (`delegate_to_core`), `--help/--version/--selftest`, resampler pipeline, WAV output, `nul` mode |
| `src/args.rs` | UTAU-style argument parsing, note names (C4, Db4, A#3, F#1...), Hz pitch, pitch-bend decoding (`#n#`, `A+`, `B/`, `-`...) |
| `src/flags.rs` | Flag table compatible with `flag.c` (g, t, Y, e, b, A, P, u, Mt, Mb, Md, Mm, Ms, ME, Mo, Mr, MC, MG, MD, _m, Me, _f, _o, _s, Mp) + OpenUtau `B`/`H` + meta flags `M<n>` |
| `src/config.rs` | Loads `moreconfig.txt` next to the executable (global) and in the voicebank directory |
| `src/audio.rs` | WAV/AIFF reading and writing, cubic interpolation, sinc resampling |
| `src/dsp.rs` | YIN F0 analysis, time mapping, TD-PSOLA, formant/gender warp, gain/normalisation |
| `src/effects.rs` | FFT/STFT, biquads, flag effects (`Mt`, `Mo`, `Mr`, `ME`, `Mm`, `Mb`, `MC`, `Md`, `b`, `A`, `Ms`, `MG`, `MD`, `B`, `H`), OLA growl/distortion |
| `tools/compare.py` | Direct comparison helper for the original `moresampler.exe` (Python + numpy) |

## Comparison results

- **Benchmark over 15 real calls** (multiple voicebanks, notes A2–C5, flags
  `g0B0H0P86`/`g0B0H0P0`, release build): output length matches 15/15; mean
  envelope correlation 0.976 (minimum 0.922); mean spectral error 2.42 dB;
  median F0 error 2.8 cents; total runtime 4.7 s.
- **Fixed C core** resampler: output matches the original 32-bit
  `moresampler.exe` almost exactly for the same real F3 call (same 16384
  samples, max sample difference ~0.00018, envelope correlation 1.000; 0.42 s
  with an existing `.llsm` cache, ~2.4 s on the first run).
- **C core wavtool**: verified single-note and multi-note chain calls (mixing
  raw WAV and `.llsm.tmp` data packs), `@tempo+corr` length expressions, and
  presamp-style calls (append mode, growing the pack across two calls).
- **C core otogen**: generated `oto.ini` for a 20-file test voicebank (romaji,
  CVVC) in ~5-10 s; verified combinations of
  `--format/--yes/--vcv/--cvvc/--exclude/--rename/--suffix/--update/--overwrite`,
  `oto.ini.bak` backups, and dispatch through `moresampler-rs.exe` (all three
  forms: `<dir>`, `--otogen <dir>`, `otogen <dir>`).
- **C core LLSM synthesis**: `moresampler-c.exe seg1.wav.llsm.tmp` (and through
  `moresampler-rs.exe <pack>`) produces `output.wav` of the same length with
  envelope correlation 0.999 against the resampler WAV.
- **Flag effects (33-flag probe, F3 base, pitch bend falling 500→0 cents)** vs
  the C core on the same input:
  - `Ms+8`: ×1.130 RMS (C: ×1.135), spectrum nearly unchanged;
  - `MC+50`: ×0.555, centroid 1342 (C: ×0.521, 1035); `MC+100`: ×0.274,
    2199 (C: ×0.296, 1976), high bands roughly +6 dB (C: +6…+10 dB);
  - `Mb+80`: ×0.225, centroid 2262 (C: ×0.237, 2821), 4.5–11 kHz bands
    +10…+11 dB (similar to C);
  - `ME±80`: gentle ±1.2 dB changes, darker/lower bands with `ME-` (C: ±1.4 dB);
  - `Mt`, `Mo`, `Mr`, `g` move in the right direction with comparable magnitude;
  - `MG+100` ×0.956 centroid 1212 (C: ×0.974, 878); `MD+100` ×1.035 centroid
    1411 (C: ×1.008, 949);
  - `B+80` (OpenUtau): +5.4/+3.9 dB at 7–16 kHz; `H+80`: −12/−15.6 dB at
    4.5–16 kHz, RMS ×0.923.
- **Tests**: `cargo test` 25/25 pass; `--selftest` passes; the 33-flag probe
  against the C core reports 31/31 flag cases OK; previously run installed
  end-to-end and otogen CLI regression suites (17/17 and 10/10) passed.

## Limitations

- The Rust engine is **not** a bit-for-bit clone of the original LLSM engine;
  it is equivalent in pitch curves and perceived sound and does not promise
  sample-identical output. For sample-exact results and every
  `moreconfig.txt`/flag detail of the original, build and select the C core
  `moresampler-c.exe` (optional, not bundled in the moresampler-rs release).
- `Md` only changes output when the source has an unvoiced component
  (consonants/noise); for a purely voiced vowel it is nearly a no-op, as in the
  C core.
- `Y`, `u`, `_o`, and `_f` are recognised as valid flags but do not change the
  audio.
- The Rust resampler does not write `.llsm.tmp` / `.llsm` / `desc.mrq` caches
  and does not read existing caches (it always analyzes the WAV input).
  Wavtool still works with the Rust resampler (analyzing the WAV directly,
  slower than reading a pack).
- The `nul` resampler mode writes no file (analysis only).
- Otogen without arguments remains interactive like the original; use the
  command-line options above for automation.
- No C++ component is included (only the helper Python tool `tools/compare.py`).
