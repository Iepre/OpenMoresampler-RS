# AGENTS.md

Guidance for coding agents (OpenCode, Cursor, Codex, ...) working in this
repository. Claude Code users: the same guidance applies (see `CLAUDE.md`).

## Project

OpenMoresampler-RS (`moresampler-rs`) is a native 64-bit UTAU / OpenUtau
resampler, wavtool and automatic `oto.ini` generator (otogen) written in Rust
with zero crate dependencies. This repository contains only the Rust source;
the legacy C core and other helper binaries are not part of it. The project
is MIT-licensed (root `LICENSE`, `license = "MIT"` in `Cargo.toml`).

## Commands

All commands run inside `rust-resampler/`:

- Build release binary: `cargo build --release`
  → `rust-resampler/target/release/moresampler-rs.exe`
- Run all tests: `cargo test` (86 tests)
- Run end-to-end probes: `python tests/probes/run_probes.py`
- DSP self-test: `cargo run --release -- --selftest`
- Print version: `cargo run --release -- --version`
- Otogen on a voicebank: `cargo run --release -- --otogen <voicebank_dir>`
  (add `--type cv|vcv|cvvc|c+v|arpasing`, `--encoding utf-8|shift_jis|auto`,
  `--effort low|default|high|custom=N`, `--passes N`, `--yes` as needed;
  C+V English is auto-detected, always ARPAbet + deterministic single pass,
  skips the naming/effort prompts and never scans the corpus; Arpasing is
  auto-detected, uses ARPAbet aliases, skips the naming prompt, keeps the
  effort prompt (passes refine measured unit boundaries) and never scans the
  corpus)

## Source map

| Path | Role |
|---|---|
| `rust-resampler/src/main.rs` | Entry point and mode dispatcher (resampler / wavtool / otogen / llsm) |
| `rust-resampler/src/args.rs` | Argument parsing for all modes |
| `rust-resampler/src/resampler.rs` | Resampler mode: sample render pipeline, `.rsr` analysis cache load/save |
| `rust-resampler/src/wavtool.rs` | Native wavtool: chain-call phrase index, envelopes, `temp.bat` last-note detection, presamp-style mixing |
| `rust-resampler/src/flags.rs` | UTAU flag parsing (33 standard + OpenUtau expression flags) |
| `rust-resampler/src/dsp.rs` | YIN F0 analysis + clarity, time mapping, TD-PSOLA synthesis, formant/gender warp, `.rsr` cache format |
| `rust-resampler/src/effects.rs` | Flag effect implementations (breathiness, low-pass, tension, ...) |
| `rust-resampler/src/audio.rs` | WAV/AIFF reading/writing, interpolation, sinc resampling |
| `rust-resampler/src/config.rs` | `moreconfig.txt` support |
| `rust-resampler/src/otogen.rs` | Native otogen: prompts, WAV scan, timing analysis, encoding, effort levels |
| `rust-resampler/src/otogen_mora.rs` | 260-entry Japanese mora table: kana/romaji conversion, extended rows, mora sequence splitting |
| `rust-resampler/src/otogen_english.rs` | C+V English (ARPAbet) stem parser, alias plans, strong/weak bank detection score |
| `rust-resampler/src/otogen_arpasing.rs` | Arpasing (word-based ARPAbet English) token vocabulary, `_`-joined stream parser, bank detection score |
| `rust-resampler/src/otogen_learn.rs` | Read-only timing priors from the OpenUtau Singers corpus |
| `rust-resampler/src/cp932.rs` | Built-in Shift_JIS / Windows-31J (CP932) codec |
| `rust-resampler/tests/probes/` | End-to-end probes (classic identity, wavtool, C+V English, Arpasing, otogen, `.rsr` cache) |
| `rust-resampler/tools/compare.py` | A/B comparison helper for rendered samples |

## Conventions

- **Zero dependencies, MIT-compatible**: never add entries to `[dependencies]`
  in `Cargo.toml`; everything must stay pure Rust with no crates. If a
  third-party crate is ever added, it must be MIT-compatible and attributed
  so the project remains MIT-licensed.
- **Language**: code, comments, commit messages and documentation are in
  English.
- **Compatibility guarantee**: `--effort low` (1 render pass) must produce
  `oto.ini` timing byte-identical to the previous release's classic otogen
  output. Preserve this when touching otogen timing or F0 analysis
  (`analyze_classic` is the frozen classic path used by low effort).
- **Read-only learning**: otogen corpus learning must never write inside the
  OpenUtau `Singers` folder (or any corpus root); it only reads `oto.ini`
  files. C+V English never scans the corpus and ignores effort levels (one
  deterministic pass), and its duplicate aliases are dropped, never renamed.
  Arpasing never scans the corpus either; its alias plan (`- p1`, `p_i p_j`,
  `pN -` with OREMO-style numeric suffixes for duplicates) is identical at
  every effort level, while effort controls how many measured-boundary
  refinement passes (including DP segmentation from pass 6) run.
- **Spectral-flux timing**: the 5 ms spectral-flux onset curve must be
  computed identically for classic and improved YIN (C+V English relies on it
  for the same output at every effort level); `flux_vowel_ms` / `flux_onset_ms`
  only feed refined passes and C+V, never the classic base pass.
- **Encoding safety**: writing `oto.ini` in Shift_JIS must fail cleanly when
  a character cannot be encoded in CP932 — no partial write, keep the old
  `oto.ini` and its `.bak` untouched.
- **Analysis cache**: `.rsr` is an optional sidecar next to the input WAV
  (`RSR1`, format version 2 since the improved F0 cleanup; older versions are
  treated as misses and rebuilt, validated by sample rate, hop, F0 range,
  source size and mtime).
  It must never change rendered audio, must be written atomically with a
  unique temp file, must fail silently on read-only folders, and `_f` bypasses
  both reading and writing it.
- **Wavtool contract**: native wavtool mirrors `wavtool.c` argument parsing
  (including `LAST_NOTE` slot resets and `dur@tempo+corr` lengths), stores the
  chain index with the `OMRSWT01` magic at the output path, mixes overlapping
  notes additively (no LMIX spectral crossfade), treats `R.wav` as silence
  and never requires a companion C core. Chain index updates are written
  atomically (`<output>.omswt.tmp` + rename) under a cross-process
  `<output>.omrlock` phrase lock, and note rendering parallelizes only pure
  per-note work before mixing in note order, so output stays bit-identical.
- **Otogen preview contract**: `--dry-run` must not write `oto.ini` or
  `oto.ini.bak`; `--report PATH` writes the JSON summary (`-` = stdout) and
  must include every generated entry; both work together for a write-free
  preview.
- **Parallel analysis contract**: YIN frames are independent and stored in
  frame order, so `MORESAMPLER_THREADS` (and the automatic worker count) must
  never change analysis or render output (bit-identical across thread counts,
  and unchanged from v1.4 on the thread-identity inputs after the improved F0
  cleanup).
- Release profile: `opt-level 3`, fat LTO, 1 codegen unit, `panic = "abort"`,
  stripped binary.

## Release checklist

1. `cargo test` — all tests must pass.
2. `cargo build --release`, then run `moresampler-rs.exe --selftest`.
3. `python tests/probes/run_probes.py` — all probes must pass.
4. Bump `version` in `rust-resampler/Cargo.toml`.
5. Update `CHANGELOG.md`.
6. Tag the release and upload `moresampler-rs.exe` as the release asset.
