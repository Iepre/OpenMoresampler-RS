# moresampler-rs (native 64-bit Rust resampler)

`moresampler-rs.exe` is a native 64-bit UTAU / OpenUtau resampler written in
Rust. It has no crate dependencies and no compiler is required at runtime.
The **moresampler-rs v1** release distributes only this Rust executable
(`moresampler-rs.exe`); the C build and other helper binaries are not part of
the release.

`moresampler-rs.exe` also contains a mode dispatcher matching the original
`detect_mode`: resampler, automatic `oto.ini` generation (native Rust otogen),
and diagnostic modes run natively in Rust. The remaining modes (wavtool and
LLSM data-pack synthesis) can be delegated to an optional companion C core
executable `moresampler-c.exe` if one is placed next to it or pointed to by
the `MORESAMPLER_CORE` environment variable. That companion is not bundled in
the moresampler-rs release or this repository (there is no C source tree
here); supply your own `moresampler-c.exe` if you need those two modes.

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
| `moresampler-rs <voicebank_dir> [otogen options]` | Otogen: generate `oto.ini` (also drag-and-drop a folder) | **Rust** (native engine) |
| `moresampler-rs --otogen <dir> [options]` / `moresampler-rs otogen <dir> [options]` | Otogen (explicit forms) | **Rust** (native engine) |
| `moresampler-rs <file.llsm\|*.llsm.tmp>` | Synthesize data pack → `output.wav` | `moresampler-c.exe` |
| `moresampler-rs --help / --version / --selftest` | Help / version / DSP self-test | Rust |

Wavtool detection follows the original `detect_mode` rule: `in != "nul"` and
(`length_expr` contains `@` **or** `offset_ms` starts with a digit); an
optional next argument must be numeric or `LAST_NOTE` so numeric-pitch
resampler calls stay on the Rust path. A resampler call with `out = nul` is an
analysis-only call (no file written) and is still handled by Rust.

## Otogen: automatic `oto.ini` generation (native Rust)

Otogen is implemented natively in Rust (`src/otogen.rs` and
`src/otogen_mora.rs`), so generating `oto.ini` does **not** need the companion
C core. Drop a voicebank folder onto `moresampler-rs.exe` (Explorer passes the
folder as the only argument), or call it from the command line:

- **Auto-detection + required CV / VCV / CVVC choice**: before rendering,
  otogen inspects the bank (WAV names, `index.csv`, any existing `oto.ini`,
  folder name) and shows the most likely oto.ini type and alias script, then
  asks you to choose the type to render:

  ```text
  === moresampler-rs otogen: automatic oto.ini generation ===
  Auto-detected bank type: CVVC (existing oto.ini uses CVVC-style aliases (- k, a k, a -, ...; 145 matches))
  Choose the oto.ini type to render:
    1) CV    - one alias per sample / per mora (e.g. ka, a)
    2) VCV   - CV aliases + VCV aliases (e.g. - ka, a ka, i ka, ...)
    3) CVVC  - CVVC aliases (e.g. ka, k a, a, - k, a -, ...)
  Select 1/2/3 [3 = CVVC]:
  ```

  Enter `1`/`cv`, `2`/`vcv`, `3`/`cvvc`, `q` to cancel without touching
  `oto.ini`, or press Enter to accept the auto-detected suggestion shown in
  brackets. Closing stdin (EOF) without a choice cancels with an error and
  leaves `oto.ini` unchanged, so scripts must pass `--type` (or `--yes`).
  `--type cv|vcv|cvvc` (and the compatible `--vcv` / `--cvvc` flags) skip the
  question; `--type auto` still asks. `--yes` skips all questions and renders
  CV with safe defaults.
- **Bank type auto-detection** (suggestion only; you still confirm the type):
  - existing `oto.ini` aliases with CVVC shapes (`- k`, `k a`, `a k`, `a -`)
    suggest **CVVC**; existing spaced VCV aliases (`- ka`, `a ka`, `n ka`)
    suggest **VCV**;
  - folder names mentioning `CVVC` / `VCV`, CVVC-shaped `index.csv` aliases,
    and multi-mora sequence recordings with a moraic nasal (`N` / `n`) row
    suggest **CVVC**;
  - dedicated VCV-shaped files (`_ka`, `-ka`, `a ka`, `a k a`) and multi-mora
    sequences without an `N` row suggest **VCV**;
  - single-mora recordings suggest **CV**.
- **Alias script auto-detection** (`--format auto`, the default): candidate
  aliases from `index.csv`/WAV filenames plus aliases in an existing `oto.ini`
  are counted. Kana aliases select **Hiragana** (VCV style 1, CVVC style 3);
  otherwise **Romaji** / English-safe defaults are used (VCV style 2, CVVC
  style 2). For hiragana continuous CVVC banks the redundant phoneme CV alias
  (`k a`) is omitted automatically, giving the classic Japanese layout:
  hiragana CV (`か`, `き`, ...), romaji boundaries (`- k`, `a k`, `a n`,
  `n k`, `a -`) and `ん` for the nasal mora. `--format hiragana|romaji|english`
  overrides the choice.
- **Render types**:
  - **CV**: one alias per sample from `index.csv` or the filename stem
    (`ka`, `a`). A continuous multi-mora recording becomes one entry per mora
    in recording order (aliases in the selected script; repeated moras keep
    every occurrence).
  - **VCV**: CV aliases plus VCV transition aliases for every preceding sound:
    `-`, `a`, `i`, `u`, `e`, `o`, and the moraic nasal `n` (`- ka`, `a ka`,
    ..., `n ka`; hiragana: `- か`, `あ か`, ..., `ん か`). Dedicated VCV
    recordings with leading separators or space-separated aliases (`_ka`,
    `-ka`, `a ka`, `a k a`, `- か`, `n ka`, ...) become one normalized alias
    in the selected style (for example `_ka.wav` → `- ka` or `- か`; style 7
    gives `あ か`, `a ka`, `a k a`) instead of being expanded into every
    preceding sound. A multi-mora sequence (`ka-ki-ku-ke`, `a_a_i_a_u`,
    `ka/ki/ku`, ...) emits sequential VCV entries (`- か`, `あ き`, `い く`,
    `う け`) plus a trailing release (`e -` style boundary) for the last mora.
  - **CVVC**: CVVC-style alias set: combined aliases (`ka` / `か`), phoneme
    boundaries (`k a`), initial consonant aliases (`- k`), standalone vowel
    aliases (`a` / `あ`, owned by the vowel-only recording when one exists),
    and trailing vowel boundaries (`a -`). The な-row works as expected
    (`na` → `na`, `n a`, `- n`, `a -`); an index alias `n a` is treated as
    な in CVVC mode but as the ん→あ VCV transition in VCV mode. Dedicated
    VCV recordings keep one normalized VCV alias in CVVC mode as well. For a
    multi-mora sequence, CVVC emits the classic continuous-bank layout: initial
    onset (`- k`, or `- a` for vowel-initial), one CV alias per mora, inter-mora
    transitions (`a k`, `i k`, ..., `a n`, `n k`, always romaji/phoneme), and
    the final trailing alias (`a -`, `n -`, `e -`).
  - **Continuous multi-mora recordings**: `-`, `_` and `/` are treated as mora
    separators, e.g. `ka-ki-ku-ke-ko-ka-N-ka.wav`, `a_a_i_a_u.wav`,
    `ka/ki/ku.wav`, or `index.csv` aliases like `ta/ti/tu`. Each token must be
    one valid Japanese mora; mixed separators (`ba_bi-bu/be`) are accepted.
    Sequence entries are written in chronological order and repeated aliases
    (`か` appearing several times in one WAV) are preserved. Leading
    separators (`_ka`, `-ka`) are not sequences and remain dedicated VCV
    entries.
  - Using `--vcv` and `--cvvc` together renders both generated alias sets
    (`VCV+CVVC`); exact duplicate entries are emitted once.
- **Alias styles**: VCV styles `1..7` = Hiragana, Romaji, Phonemes,
  Phonemes+Romaji, Hiragana+Romaji, Hiragana+Phonemes, All; CVVC styles
  `1..4` = Phonemes, Phonemes+Romaji, Phonemes+Hiragana, All. Defaults follow
  the resolved `--format`: auto-detected/selected hiragana gives VCV style 1 /
  CVVC style 3, romaji gives VCV style 2 / CVVC style 2, english gives VCV
  style 2 / CVVC style 1. `--exclude` omits phoneme aliases when a
  hiragana/romaji alternative exists; hiragana continuous CVVC banks do this
  automatically for CV aliases unless a CVVC style was set explicitly.
- **Japanese mora conversion**: romanized, hiragana, and katakana names and
  aliases are converted using an embedded standard mora table (172 entries),
  including kunrei spellings used by UTAU voicebanks (`si`→し, `ti`→ち,
  `tu`→つ, `fu`→ふ, `zi`→じ, `di`→ぢ, `du`→づ, `wo`→を, `hu`→ふ),
  Hepburn yoon (`ja`→じゃ, `ju`→じゅ, `je`→じぇ, `jo`→じょ), the moraic
  nasal (`n`→ん), and Hepburn defaults for kana→romaji (`し`→shi, `ち`→chi,
  `つ`→tsu, `ふ`→fu, `じゃ`→ja, `じゅ`→ju, `じぇ`→je, `じょ`→jo).
  `--format hiragana` converts single-token romaji aliases to kana and
  `--format romaji` converts kana aliases to romaji; multi-token index
  aliases such as `k a` are kept verbatim in CV mode. Unknown or
  non-Japanese aliases fall back to the base alias only.
- **Recursive WAV discovery**: walks the target folder and its subfolders for
  `.wav` files (case-insensitive extension). Hidden folders, symlinks,
  `__MACOSX`, and all unrelated files (`.txt`, `.jpg`, `.zip`, existing
  `oto.ini`/`oto.ini.bak`, etc.) are ignored automatically. Unreadable, empty,
  or corrupt `.wav` files are skipped with a warning instead of aborting.
- **`index.csv` support**: if `index.csv` (case-insensitive) exists in the
  voicebank root, lines are read as `wav_filename,alias[,alias2...]`. Quoted
  fields, UTF-8 (with or without BOM), UTF-16 BOM, and legacy Windows ANSI
  text are supported; blank lines and lines starting with `#` or `//` are
  ignored. Missing/malformed entries are skipped with a warning. WAV files
  listed in `index.csv` use the listed aliases (multiple aliases may point to
  the same WAV); WAV files not listed still get an automatic alias from their
  filename stem.
- **Timing analysis**: each WAV is analyzed with a 2 ms RMS envelope (active
  region) and the core YIN pitch tracker (stable voiced onset). The result is
  a standard UTAU entry `file=alias,offset,consonant,cutoff,preutterance,overlap`:
  - `offset` trims leading silence with an 8 ms pre-roll;
  - `cutoff` is the distance trimmed from the **end** of the WAV (trailing
    silence minus a 15 ms pad), clamped so the entry stays playable;
  - for consonant+voiced samples, `preutterance` follows the detected voiced
    onset and `consonant` adds a vowel body region while `overlap` tracks the
    preutterance; vowel-only samples use safe defaults;
  - CVVC aliases use separate timing for the full sample (`ka`, `k a`), the
    consonant-only boundary (`- k`), and the vowel region (`a`, `a -`);
  - continuous multi-mora samples are divided uniformly across the active
    region, with internal boundaries snapped to nearby smoothed RMS dips, and
    each mora/onset/transition/trailing alias gets its own timing slice.
  This is a lightweight self-contained analyzer, not the original HSMM/G2P
  forced-alignment model.
- **Safe output**: an existing `oto.ini` is backed up to `oto.ini.bak` before
  writing. Duplicate aliases outside sequences are renamed with `_2`, `_3`, ...
  automatically; repeated moras inside a continuous sequence keep their
  duplicate alias names because each occurrence has its own offset.
  `--update` preserves existing entries whose WAV files are not regenerated.
- **Drag-and-drop feedback**: when launched by dropping a folder onto the
  executable in Windows Explorer, a message box reports the result (or the
  error). Set `MORESAMPLER_NO_GUI=1` to suppress it.

| Option | Behaviour in the native Rust otogen |
|---|---|
| `--type cv\|vcv\|cvvc\|auto` (also `--oto-type`) | Render the selected oto.ini type without asking; `auto` keeps auto-detection but still asks |
| `--format auto\|hiragana\|romaji\|english\|1\|2\|3` | Alias script for base aliases and default styles; `auto` (default) detects the script from index/filenames/existing oto.ini; hiragana/romaji convert single-token aliases |
| `--yes`, `-y` | Skip all questions; use CV and safe defaults |
| `--overwrite` / `--update` | Replace `oto.ini` (default) or preserve entries for files not regenerated |
| `--vcv [1..7]` / `--no-vcv` | Generate VCV aliases with style 1–7 (or disable VCV) |
| `--cvvc [1..4]` / `--no-cvvc` | Generate CVVC aliases with style 1–4 (or disable CVVC) |
| `--vcv-alias N`, `--cvvc-alias N` | Explicit alias style (VCV 1–7, CVVC 1–4) |
| `--exclude` / `--no-exclude` | Omit phoneme CVVC aliases when hiragana/romaji alternatives exist |
| `--rename` / `--no-rename` | Accepted (duplicate aliases are always made unique) |
| `--suffix TEXT` | Suffix appended to every generated alias |
| `--help`, `-h` | Show otogen help |

Both `--option value` and `--option=value` (for example `--format=romaji`,
`--suffix=_soft`) are accepted. Invalid options print an error and exit with
code 1.

```powershell
# Drag a folder onto moresampler-rs.exe, or run:
# (auto-detects bank type/script, then asks CV / VCV / CVVC before rendering)
moresampler-rs.exe "D:\voicebank"

# Scripted: render VCV romaji and overwrite oto.ini (backup -> oto.ini.bak)
moresampler-rs.exe "D:\voicebank" --type vcv --yes

# Render CVVC hiragana + phonemes, excluding redundant phoneme aliases
moresampler-rs.exe "D:\voicebank" --type cvvc --format hiragana --exclude --yes

# VCV with hiragana + romaji aliases (style 5), suffix every alias with _v2
moresampler-rs.exe "D:\voicebank" --vcv 5 --suffix _v2 --yes

# Update an existing oto.ini, keeping entries for files no longer present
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
cargo test            # 37 unit tests (parser, FFT, flags, OLA, otogen, mora table, ...)
cargo build --release # target\release\moresampler-rs.exe
.\target\release\moresampler-rs.exe --selftest
```

This repository and release contain only the Rust resampler and its
documentation. The optional companion C core (`moresampler-c.exe`) is not
included, and there is no C source or CMake build here.

## Rust source layout

| File | Contents |
|---|---|
| `src/main.rs` | CLI, mode routing, C core delegation (`delegate_to_core`), `--help/--version/--selftest`, resampler pipeline, WAV output, `nul` mode |
| `src/args.rs` | UTAU-style argument parsing, note names (C4, Db4, A#3, F#1...), Hz pitch, pitch-bend decoding (`#n#`, `A+`, `B/`, `-`...) |
| `src/flags.rs` | Flag table compatible with `flag.c` (g, t, Y, e, b, A, P, u, Mt, Mb, Md, Mm, Ms, ME, Mo, Mr, MC, MG, MD, _m, Me, _f, _o, _s, Mp) + OpenUtau `B`/`H` + meta flags `M<n>` |
| `src/config.rs` | Loads `moreconfig.txt` next to the executable (global) and in the voicebank directory |
| `src/otogen.rs` | Native Rust otogen: CV/VCV/CVVC prompt and rendering, recursive WAV scan, `index.csv` parsing, timing analysis, backup, drag-and-drop message box |
| `src/otogen_mora.rs` | Japanese mora table and helpers: kana/romaji conversion, kunrei spellings, VCV/CVVC token parsing |
| `src/audio.rs` | WAV/AIFF reading and writing, cubic interpolation, sinc resampling |
| `src/dsp.rs` | YIN F0 analysis, time mapping, TD-PSOLA, formant/gender warp, gain/normalisation |
| `src/effects.rs` | FFT/STFT, biquads, flag effects (`Mt`, `Mo`, `Mr`, `ME`, `Mm`, `Mb`, `MC`, `Md`, `b`, `A`, `Ms`, `MG`, `MD`, `B`, `H`), OLA growl/distortion |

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
- **C core otogen (reference only; the shipped otogen is native Rust)**:
  generated `oto.ini` for a 20-file test voicebank (romaji, CVVC) in ~5-10 s;
  verified combinations of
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
- **Native Rust otogen (v1.2.0)**: verified on synthetic CV banks with nested
  WAVs, `index.csv`, unrelated/corrupt files, existing `oto.ini` backups, and
  piped interactive choices. CV, VCV (`- ka`, `a ka`, `n ka`, ...), CVVC
  (`ka`, `k a`, `a`, `- k`, `a -`, `na`, `n a`, `- n`), dedicated VCV files
  (`_shi`, `-ka`, `a ka`, `a k a`), continuous multi-mora sequences with `-`,
  `_` and `/` separators (`ka-ki-ku-ke-ko-ka-N-ka.wav`, `a_a_i_a_u.wav`,
  `ka/ki/ku.wav`, `index.csv` alias `ta/ti/tu`), hiragana/romaji/phoneme
  styles, `--format` conversion (`si`→し, `し`→shi, `ja`→じゃ, `じゃ`→ja),
  `--exclude`, `--update`, `--suffix`, and cutoff/onset timing checks all pass.
- **Real continuous-bank check**: a temp copy of a 34-file hiragana CVVC
  continuous voicebank was rendered in CVVC mode (`--type cvvc`/piped `3`):
  auto-detection reported CVVC + Hiragana, 522 entries were written, repeated
  moras were preserved (`か` ×3 in `ka-ki-ku-ke-ko-ka-N-ka.wav`), and the
  structure matched a known-good CVVC `oto.ini` (`- k`, `か`, `a k`, `き`, ...,
  `a n`, `ん`, `n k`, `a -`; `- a`, `あ`, `a a`, ..., `e -`). CV and VCV
  selections and cancel/EOF safety were also verified on that copy.
- **Tests**: `cargo test` 41/41 pass; `--selftest` passes; the 33-flag probe
  against the C core reports 31/31 flag cases OK; native otogen end-to-end
  checks cover CV/VCV/CVVC rendering, multi-mora sequence parsing/timing,
  bank-type and script auto-detection, prompt selection through piped stdin,
  cancel/EOF safety, recursive WAV scanning, `index.csv` aliases,
  unrelated-file skipping, `oto.ini.bak` backup, `--update`/`--suffix`,
  corrupt/missing entry handling, and the no-companion-core error path for
  wavtool/LLSM.

## Limitations

- The Rust engine is **not** a bit-for-bit clone of the original LLSM engine;
  it is equivalent in pitch curves and perceived sound and does not promise
  sample-identical output. For sample-exact results and every
  `moreconfig.txt`/flag detail of the original, use an optional separately
  supplied C core `moresampler-c.exe` (not included in this repository or
  release).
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
- Native Rust otogen is a lightweight analyzer (RMS envelope + YIN voiced
  onset) and expands Japanese mora aliases from filename stems / `index.csv`.
  It does not reproduce the original C core's HSMM/G2P forced alignment, so
  timing values are estimates (continuous recordings are split by uniform
  beats snapped to RMS dips) and non-Japanese aliases receive base entries
  only. English banks are passed through without VCV/CVVC expansion.
  Auto-detection is heuristic and only suggests the bank type/script; the
  user still selects CV, VCV or CVVC before anything is written.
- Wavtool and LLSM data-pack synthesis still require an optional separately
  supplied `moresampler-c.exe`; otogen, resampler, and diagnostics do not.
- No C/C++ source or binary component is included in this repository; the
  crate is pure Rust.
