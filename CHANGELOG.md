# Changelog

## v1.8.0 - January 2027 (Chinese CVVC, quiet-bank boost, leaner otogen output)

### New features

- **Chinese CVVC (pinyin) otogen** - auto-detected and selectable as prompt
  choice `6` or `--type chinese` (aliases `chinese-cvvc`, `cvvc-chinese`,
  `cn-cvvc`, `cvvc-cn`, `cn`, `zh`, `zh-cvvc`, `pinyin`, `6`). `_`-joined
  pinyin syllable chains (`_ba_pa_ma_fa_da_ta_na_la.wav`), vowel-colour
  files (`_a_IN_a_OUT_a_L_R.wav`), consonant release files
  (`_pa_R_ta_R_ka_R_qi_R.wav`) and the extras file (`_br_ap_sp.wav`) render
  the presamp-style Chinese CVVC layout: full syllable aliases (`ba`, `pa`,
  `ma`), deduplicated VC transitions (`a p`, `an t`, ...), colour aliases
  (`- a`, `a B`, `a H`, `a L`, `a R`, `a br`, `a ap`, `a sp`), release
  aliases (`- p`, `- t`, ...) and extras (`br`, `BR`, `ap`, `AP`, `sp`,
  `SP`, `- R`, `- br`, `- ap`, `- sp`). Syllables listed in the pinyin
  borrow table (`bai`, `pan`, `yun`, ...) get no standalone alias, matching
  presamp `[REPLACE]`; alias names are globally unique (first recording
  wins). Timing is deterministic single-pass from measured voiced onsets
  and consonant releases (no corpus learning), so the naming and effort
  prompts are skipped. `--yes` keeps an auto-detected Chinese CVVC bank.
- **Quiet voicebank analysis boost** - recordings whose peak amplitude is
  below 5% of full scale are analyzed after an in-memory gain boost (up to
  64x, target peak 0.5) so RMS thresholds, YIN voicing and spectral flux
  behave like normal-level material. The WAV file itself is never touched;
  the boosted samples exist only for the analysis call.
- **Leaner otogen console output** - interactive prompts show one compact
  option line instead of multi-line descriptions, the `rendering ...` line is
  dropped, and the summary no longer prints the `quality cost` and
  `learning` lines (both remain in `--report` JSON and the drag-and-drop
  dialog).

### Tests & compatibility

- **92 unit tests** (up from 88): Chinese stem parser, pinyin parts/borrow
  table, VC alias builder and bank scoring.
- **New probe `chinese_e2e.py`**: Chinese alias set, auto-detect and `--yes`,
  prompt choice 6, skipped naming/effort prompts, deterministic output
  across effort/corpus settings, non-detection on Japanese/C+V banks, and
  the quiet-bank boost.
- Classic `--effort low` / `--passes 1` identity is unchanged (SHA prefix
  `373ed44d738de340`); the thread-identity probe still matches v1.4; all 7
  probes pass.

## v1.7.6 - December 2026 (MIT-compatible dependencies, VCV fixes)

### Dependencies (MIT/Apache-2.0 only)

- **`rustfft` + `realfft`** - replace both hand-written radix-2 FFT loops
  (`effects.rs` STFT/spectrum filters and `otogen.rs` spectral-flux curve)
  with cached `rustfft` plans and a real-input `realfft` half-spectrum plan.
- **`encoding_rs`** - `cp932.rs` now wraps the WHATWG Shift_JIS codec instead
  of the 9,678-entry generated table, keeping strict encode/decode semantics
  plus a local U+3094 (hiragana vu, 0x82F5) IBM-extension mapping that the
  WHATWG index omits (fixes ``Shift_JIS: character 'hiragana vu' (U+3094) is
  not representable`` on banks that use hiragana vu). C1 control bytes remain
  rejected.
- **`rayon`** - otogen decodes/analyzes WAV files in parallel (results are
  collected in wav order, so output is bit-identical to sequential analysis;
  `MORESAMPLER_THREADS` caps the shared pool).
- **`lexopt`** - otogen option parsing (long options, `--name=value`,
  `--name value`, `-y`; optional `--vcv [N]` / `--cvvc [N]` style values keep
  working).
- Third-party notices and full license texts for the five direct crates and
  their transitive dependencies are collected in
  [`THIRD_PARTY_LICENSES.md`](THIRD_PARTY_LICENSES.md); the README license
  table lists each crate, its license and its use.

### Fixes

- **VCV alias prefix matches the standard UTAU convention** - VCV aliases in
  hiragana/katakana styles spelled the preceding vowel in kana (e.g.
  `あ か`, `ん か`), but standard VCV aliases use a romaji prefix with the
  mora in the selected script (`a か`, `n か`, `- か`). Prefixes are now
  always romaji (`-`, `a e i o u`, `n`) while the mora part follows the
  chosen style.
- **VCV transition timing follows the standard convention** - a VCV alias
  previously started just before the current mora (offset late,
  preutterance ~50 ms) instead of starting inside the previous mora with the
  preutterance landing on the current mora's onset. Offsets now begin in the
  preceding mora's tail and preutterance spans the transition (representative
  VCV test recordings: median offset error dropped from 159 ms to 43 ms,
  preutterance error from 148 ms to 75 ms; quality cost improved).
- **VCV timing regression on v1.6** - refined passes (default/high effort) had
  started to prefer the spectral-flux peak over the YIN vowel-body onset for
  every bank type, which shifted VCV and CVVC preutterance/consonant values
  on VCV banks. Refined passes once again anchor on the YIN/energy onset and
  use the flux peak only as a fallback; C+V English and Arpasing keep their
  explicit flux refinement. Default-effort VCV output matches v1.5/v1.6
  again.
- **`segment_units_dp` panic** - each Viterbi row was sized from boundary 0's
  candidate count, so recordings whose later boundaries had more candidate
  frames could abort with `index out of bounds` on DP passes. Rows are now
  sized from their own candidate lists.
- Classic `--effort low` / `--passes 1` identity is unchanged (SHA prefix
  `373ed44d738de340`), and the thread-identity probe still matches v1.4.

## v1.6.0 - December 2026 (Arpasing English, MIT license, spectral-flux timing, better F0)

### New features

- **Arpasing (word-based ARPAbet English) otogen** - auto-detected and
  selectable as prompt choice `5` or `--type arpasing` (aliases `arpabet`,
  `arp`, `en-arpasing`, `en-arpabet`, `arpabet-sing`, `arpasing-english`,
  `english-arpasing`, `5`). Continuous `_`-joined ARPAbet streams from the
  Cadlaxa / Kanru Hua word-based reclists (`aa_aa_iy_aa_er_aa`,
  `p_aa_r_k_d_aa_r_y_aa_l_k_aa_r_v_w_aa_ch_l_aa_r_jh`, cluster folder
  `dr_..._dh`, vocal-fry pairs `aa_aa`) render the OpenUtau `EN Arpasing`
  aliases `- p1`, `p1 p2`, ..., `pN -`. Repeated alias names are numbered
  like the OREMO `base_oto.ini` (`- aa`, `- aa1`, `aa -`, `aa -1`,
  `aa r`, `aa r1`, `aa r2`, ...). Timings are measured from the audio: each
  recording is segmented into `N` units on energy dips around the reclist
  grid, refined passes (from pass 6) use dynamic-programming boundary
  placement, and `- p1` / pairs / `pN -` anchor on the measured unit
  boundaries and voiced or spectral-flux onsets. Corpus learning stays off;
  the effort level selects the number of refinement passes. `-` in a stem
  and two-token vowel+consonant stems are rejected, so C+V English blends
  (`ae_ng`, `aa_r`) and Japanese `_`-separated VCV names (`a_ka`) never
  collide with Arpasing; `--yes` keeps an auto-detected Arpasing bank
  instead of forcing Japanese CV.
- **MIT license** - the project is now released under the MIT License
  (`LICENSE`, `license = "MIT"` in `Cargo.toml`), replacing GPL-3.0-only.
  The crate still has zero dependencies; any future third-party crate must
  be MIT-compatible and attributed so the project can remain MIT-licensed.

### Accuracy

- **Spectral-flux onset curve for every bank type** - each WAV analysis now
  computes a 5 ms positive spectral-flux curve (512-point radix-2 FFT, 32
  log-spaced bands 60 Hz-8 kHz), normalized to `[0, 1]`, alongside the RMS
  envelope and YIN track. Multi-pass efforts (all CV / VCV / CVVC / C+V /
  Arpasing refined passes) anchor the vowel onset on the strongest flux peak
  near the YIN/energy onset, falling back to the YIN onset, the energy onset
  and the first clear flux rise (whisper/fricative takes). The curve is
  computed identically for classic and improved YIN, so C+V English output
  stays byte-identical across effort levels and the classic low-effort
  output is untouched.
- **C+V English timing** - take vowel onsets snap to the nearby spectral-flux
  peak, and the final-consonant position of `C-V-C` takes now follows the
  release burst's flux peak after the closure instead of only the closure
  edge. Timing remains deterministic single-pass and effort-independent.
- **Arpasing measured timing** - `- p1` and `pN -` use YIN voiced onsets
  with a spectral-flux fallback for unvoiced consonants; pair aliases anchor
  on the measured unit boundary rather than the fixed 300 ms OREMO grid.

### Resampler

- **Improved F0 cleanup (synthesis and multi-pass otogen)** - the non-classic
  YIN post-processing now uses a 9-frame median window for octave-error
  correction (classic stays at 5 frames) and bridges 5-6 frame unvoiced
  dropouts when the pitch ratio across the gap is below 1.15 (in addition to
  the existing 3-4 frame bridge at ratio < 1.35). Classic analysis is
  unchanged.
- **`.rsr` cache format version 2** - the analysis cache version is bumped
  so caches written before the improved F0 cleanup are treated as misses and
  rebuilt on the next normal render; the file magic remains `RSR1`.

### Tests & compatibility

- **86 unit tests** (up from 80): Arpasing stream parsing, scoring and
  detection, `_`/`-` and two-token disambiguation, full render + OREMO-style
  duplicate numbering, spectral-flux onset location and classic/improved
  independence, F0 gap bridging (improved bridges more than classic), and
  stale-version `.rsr` cache rejection.
- **New probe `arpasing_e2e.py`**: builds a synthetic Cadlaxa-named bank,
  checks the alias multiset (`sum(N+1)` entries, numbered duplicates, no
  duplicate names), timing validity, auto-detection and `--yes`, interactive
  prompt `5` and Enter accepting the detected type, skipped naming prompt,
  effort prompt, `low == custom=1`, high-effort determinism, identical alias
  plan across effort levels, C+V English and Japanese banks not detected as
  Arpasing, and cancel/EOF safety.
- **Compatibility**: classic otogen identity is unchanged (`--effort low`,
  `--custom=1`, `--passes 1` still hash to `373ed44d738de340`), C+V English
  output is still byte-identical across effort/corpus settings, and the
  resampler output stays bit-identical across thread counts.
## v1.5.0 — December 2026 (Parallel DSP, safer wavtool, otogen preview)

### New features

- **Otogen `--dry-run` and `--report PATH`** — `--dry-run` renders, scores
  and validates everything (prompts, effort, encoding checks) but never
  writes `oto.ini` and never touches `oto.ini.bak`. `--report PATH` writes a
  dependency-free JSON run summary (type, naming, encoding, effort, passes,
  quality scores, backup path and every generated entry with file and
  `offset`/`consonant`/`cutoff`/`preutterance`/`overlap`); `--report -`
  prints the same JSON to stdout. Combine `--dry-run --report -` for a
  completely write-free preview. A new unit test and E2E checks cover the
  JSON shape and the no-write guarantees.
- **Parallel YIN analysis** — the resampler's frame loop now runs on worker
  threads (`std::thread::scope`). Because every YIN frame is independent and
  results are stored in frame order, output is bit-identical at any thread
  count. `MORESAMPLER_THREADS` overrides the automatic choice (default: one
  thread per logical CPU, clamped to 1..=32; short inputs stay
  single-threaded). Verified byte-identical to v1.4 for 1, 2, 8 and 32
  threads on short and long inputs.
- **Parallel wavtool phrase rendering** — native wavtool decodes, resamples
  and envelopes chain-note segments in parallel, then mixes them strictly in
  note order, so the rendered phrase remains bit-identical to the sequential
  path. Useful for long phrases with many short notes.

### Fixes

- **First presamp/direct note no longer loses its attack** — in direct mode
  when the output did not exist yet, the first note was placed at
  `-overlap`, clipping the leading overlap from the phrase (a 5 ms per-note
  loss in accumulated phrases). The first direct call now starts at position
  0, matching the reference `wavtool.c` presamp mode 1. New parallel tests
  assert every note is accumulated and total length matches
  `sum(length) - overlap * (n - 1)`.

### Reliability

- **Cross-process phrase lock** — concurrent wavtool invocations targeting
  the same phrase output (e.g. parallel UTAU/OpenUtau calls) serialize on
  `<output>.omrlock` (`create_new`, 4 ms retry, 5 s timeout with stale-lock
  recovery and a warning if locking still fails), so simultaneous calls no
  longer corrupt the `OMRSWT01` chain index.
- **Atomic chain-index updates** — the index is written to
  `<output>.omswt.tmp` in the same directory and swapped into place before
  returning, preventing readers from observing a partially written index.
  Unit tests verify that parallel chain/presamp calls keep every note and
  leave no `.omrlock`/`.omswt.tmp` files behind.
- **80 unit tests** (up from 77), plus new `--dry-run`/`--report` assertions
  in `otogen_e2e.py`.

### Compatibility

- Classic resampler identity is unchanged (`--effort low`, `--passes 1` and
  `--effort custom=1` remain byte-identical to v1.3/v1.4, SHA prefix
  `373ed44d738de340`); resampler output is byte-identical to v1.4 at every
  thread count, and C+V English otogen output is unchanged.

## v1.4.0 — December 2026 (Native wavtool, deterministic C+V, E2E probes)

### New features

- **Native Rust wavtool** — `moresampler-rs.exe` now implements phrase
  assembly in Rust (`src/wavtool.rs`), so OpenUtau / UTAU phrase rendering no
  longer needs the companion C core. The new mode mirrors OpenMoresampler's
  `wavtool.c` argument parser: plain millisecond lengths and
  `dur@tempo+corr` expressions, the UTAU envelope
  (`p1 p2 p3 v1 v2 v3 v4 overlap p4 p5 v5`, piecewise linear with `100` =
  unity, clamped at silence) and `LAST_NOTE` occupying any final parameter
  slot to reset that parameter to its default. Chain-call phrases store a
  compact `OMRSWT01` per-note index in the output path and render the whole
  phrase on `LAST_NOTE` or when the input matches the last `@set temp=` line
  of `temp.bat` (quoted, unquoted and Shift_JIS paths supported);
  presamp-style calls (`xxout.wav` → `out.wav`) accumulate directly into the
  output WAV. Rest inputs named `R.wav` advance time silently; other inputs
  are resampled to the configured output rate and mixed additively with
  overlap, and the final mono WAV uses the global `moreconfig.txt` sampling
  rate and bit depth. Unreadable chain inputs are skipped with a warning, and
  `moreconfig.txt` remains the only configuration needed.
- **End-to-end probes in the repository** — `rust-resampler/tests/probes/`
  now contains `classic_identity.py`, `wavtool_e2e.py`, `cv_english_e2e.py`,
  `otogen_e2e.py`, `rsr_cache_probe.py` and the `run_probes.py` runner.
  `classic_identity.py` locks the synthetic-bank low-effort golden SHA-256
  (`1e262ab425147e02410c5399dbb5c549fb7533490f0f6ffde51fcb768f5264f3`,
  identical in v1.3.0 and v1.4.0), checks `--effort low`, `--effort custom=1`
  and `--passes 1` are byte-identical, and checks resampler determinism,
  `nul` analysis-only calls and `--selftest`.

### Fixes

- **C+V English determinism** — otogen now always uses the classic YIN F0
  analysis for `CvEnglish` banks, regardless of `--effort`, so `low`,
  `default`, `high` and `custom` (and `--no-corpus` / corpus runs) produce
  byte-identical C+V `oto.ini` output, matching the documented deterministic
  single-pass contract. A new unit test runs six effort/corpus combinations
  over a synthetic C+V bank and asserts identical output and one pass.

### Enhancements

- **Zero compiler warnings** — removed dead helpers and fields, redundant
  bindings and an unreachable match pattern, and documented the deliberately
  retained C-parity fields with `#[allow(dead_code)]` where they mirror
  OpenMoresampler state; `cargo test` now builds with no warnings.
- **77 unit tests** (up from 67 in v1.3.0), adding ten wavtool tests (argument
  and `LAST_NOTE` slot parsing, tempo lengths, envelope interpolation, chain
  index round-trip and two-note overlap mixing, rests, presamp accumulation,
  `temp.bat` detection for quoted/unquoted/Shift_JIS paths) and the C+V
  determinism test.

## v1.3.0 — December 2026 (Analysis cache, broader otogen coverage, C+V English)

### New features

- **C+V English (ARPAbet) auto oto.ini** — otogen now recognizes and renders
  C+V English voicebanks (the compact format used by the OpenUtau "EN C+V"
  phonemizer; Veria/Biggity_Boy style reclists). Recordings are parsed by
  shape — consonant takes (`b-ax-b`, `b_ax_b`, extended
  `b_ax_b_sil_b_iy_b` with a `sil` split), plain vowels and the romaji five
  (`aa`, `eh`, ... `a e i o u`), standalone r-colored vowels (`air`, `axr`,
  ...), diphthongs (`aw ay ea ey ow oy`), V-C blends (`aa-r`, `ae-n`,
  `ae-ng`, `ea_ng`, `ih_r`, ...), the glottal stop `q`, doubled takes
  (`dd`, `tt`, `kk`), palatalized/cluster consonants (`by`, `ky`, `dr`, `tr`,
  ...) and breath extras (`br`) — and get the exact alias shapes the
  phonemizer looks up: `- C` / `C` / `C -`, `_C` / `_Cy` for continuous
  consonants, `- V` / `V` / `V -`, diphthong second-vowel tails `V-` (`ay-`,
  `ea-`), blends `V C` (`aa r`, `ae n`) and the compact vowels carved from
  them (`ar`, `- ar`, `ar -`, `ar-`, `ir`, `ur`, ... from `V-r`; `- aen`,
  `aen`, `aen -`, `aen-` from `V-n`/`V-m`/`V-ng`). Timing follows the C+V
  base-oto category proportions (starting overlap = 1/2 preutterance, middle
  consonant overlap = 2x preutterance, long ending preutterances) anchored
  on the measured RMS envelope, voiced onset and final-consonant position of
  each take, measured once per take and reused by every alias; extended takes
  are split at their `sil` gap so `by`-style aliases come from the `iy` half.
  Banks are auto-detected from their recording shapes (strong markers must
  dominate; folder names mentioning English/CPV/C+V also help sparse banks),
  selectable as `--type c+v` (aliases `cpv`, `cv+`, `cveng`, `cven`,
  `english-cv`, menu choice `4`); `--yes` keeps the detection. C+V English is
  deterministic: the Japanese naming prompt and the effort prompt are
  skipped, only the encoding is asked, corpus learning is never used, and the
  summary reports `aliases: ARPAbet` with deterministic timing. Duplicate
  aliases are dropped instead of renamed (`b_2` would break the phonemizer),
  and unknown stems keep their raw alias with generic timing.

- **`.rsr` analysis cache** — the resampler now caches the YIN F0 analysis
  (F0, smoothed F0 and periodicity clarity) in a compact `RSR1` sidecar next
  to each input WAV. Later renders of the same sample skip F0 analysis:
  warm median render time drops from ~369 ms to ~103 ms for a 9-mora CV
  sample and from ~276 ms to ~67 ms for a 5-mora yoon sample, with
  byte-identical output. The cache is validated against sample rate, hop,
  F0 range, source file length and mtime; a corrupt or stale cache is
  regenerated automatically, writes use a unique per-process temp file and
  atomic rename (safe for parallel OpenUtau note renders), read-only
  voicebank folders are handled gracefully, and `_f` bypasses the cache
  completely (no read, no write).
- **Extended otogen mora rows** — the mora table grows from 212 to 260
  entries, adding `うぁ うぃ うぅ うぇ うぉ` (`wha/whi/whu/whe/who`),
  `すぁ すぅ すぇ すぉ` (`swa/swu/swe/swo`), `ずぁ ずぅ ずぇ ずぉ`
  (`zwa/zwu/zwe/zwo`), `つょ` (`tsyo`), `づぁ づぃ づ づぇ づぉ`
  (`dza/dzi/dzu/dze/dzo`), `ぬぁ…` (`nwa…`), `ぶぁ…` (`bwa…`),
  `ぷぁ…` (`pwa…`), `むぁ…` (`mwa…`), `るぁ…` (`rwa…`), `あぁ えぃ おぅ`
  (`aa/ei/ou`) and `おぁ` (`oha`). A read-only scan of 22 OpenUtau
  `Singers` banks (15,905 oto entries) reports zero missing kana.
- **Kunrei-bank auto-detection removed** — romaji aliases now always follow
  the mora table: `si/ti/tu/zi/di/du` resolve to the extended sounds
  `すぃ/てぃ/てぅ/ずぃ/でぃ/でぅ` instead of guessing Kunrei `し/ち/つ/じ/ぢ/づ`,
  and `づ` uses the unique canonical romaji `dzu`. `--format kunrei` (and
  `--format koon`) still emits Kunrei-shiki aliases when explicitly selected.
- **Breath / inhale recordings in otogen** — stems containing `息`/`吸` or
  `br`/`brN`/`breath` are kept as a single cleaned alias (`_息1.wav` →
  `息1`, `吸う` → `吸う`, `br1` → `br1`) without VCV/CVVC expansion;
  vowel+息 end-breaths render per selected script (`あ息` / `a息` / `ア息`).

### Enhancements

- `.rsr` cache probe covers cache-hit identity and no-rewrite, corrupt and
  mtime-stale regeneration, unwritable cache path, and `_f` bypass; a new
  concurrent-save unit test checks atomic temp-file writes.
- 67 unit tests (up from 57), all passing, including a full C+V English
  bank fixture (detection, alias shapes, extended-take split, r-colored
  vowels, timing sanity) and an end-to-end probe covering `--type c+v`,
  interactive choice `4`, Enter-accept, `--yes` auto-detect, Japanese banks
  staying CV, `q`/EOF safety, backup and no-rename dedup.
- E2E regression on a real bank copy: `--yes` CV/UTF-8, `--passes 4` custom
  effort, `--type auto` VCV prompt and `oto.ini.bak` rewrite backup all pass;
  `--effort low`, `--passes 1` and classic output remain byte-identical
  (SHA-256 prefix `373ed44d738de340`).
- Resampler output remains byte-identical to v1.2 on all 16 benchmarked real
  OpenUtau calls; synthesis scoring is unchanged (a clarity-blended raw-grain
  experiment was evaluated and reverted because it reduced envelope
  correlation against the C reference from 0.974 to 0.960).

### Bug fixes

- Cache writes are now unique per process and per save call, preventing
  temporary-file collisions when OpenUtau renders multiple notes of one
  sample in parallel.

## v1.2.0 — December 2026 (Better OTO.INI)

Release asset: `moresampler-rs.exe` (721,408 bytes)
SHA-256: `2E563B124C4E40048EBC580D0EA5549D18C7FE1328D188AC6720DB0E6AFDA4CB`

### New features

- **Interactive output encoding** — choose UTF-8, Shift_JIS or Auto for the
  generated `oto.ini`, interactively or via `--encoding` (aliases `utf8`,
  `sjis`, `cp932`, `1/2/3`). Built-in CP932 codec handles all Japanese
  characters without a Windows locale. Auto keeps the encoding of an
  existing `oto.ini`, follows `character.yaml`, then the dominant WAV
  filename script. Explicit Shift_JIS fails cleanly instead of corrupting
  the file.
- **Hiragana/kana self-splitting** — pure kana filenames such as
  `かきくけこ.wav` or `_かきくけこ.wav` are split into moras automatically
  (yoon stays one mora; leading separators keep dedicated VCV entries).
- **Custom effort levels** — `--effort custom` / `--passes N` allows 1-64
  render passes. The pass list is a prefix chain: 1/3/7 passes reproduce
  low/default/high exactly, and more passes never make the output worse.
- **Audio refinements** — exact Hann COLA grain windows for both pitch
  directions, per-segment polarity lock with sub-sample pitch marks,
  confidence-gated loudness normalisation and ~2 ms raised-cosine note
  fades. `--effort low` keeps byte-identical timing with v1.1.

### Enhancements

- CP932 codec with the full Windows-31J table (9,678 entries)
- Kana tokenizer for pure kana strings and separators
- 57 unit tests (up from 51), all passing
- End-to-end verification of the interactive encoding/effort prompts, kana
  splitting and real-bank processing
- READMEs updated for the new CLI options

### Bug fixes

- Fixed the H80 assertion to `< hb * 0.65`
- Restored the dsp mark weight to `0.18`
- Better handling of corrupt/missing oto entries

## v1.1 — Auto otogen

- First automatic `oto.ini` generation in native Rust (otogen): bank type
  and alias script auto-detection, CV/VCV/CVVC rendering, continuous
  multi-mora recordings, `index.csv` support, drag-and-drop folder support.

## v1.0 — Initial release

- Native 64-bit UTAU/OpenUtau resampler in Rust: full standard Moresampler
  flag set plus OpenUtau expression flags, `moreconfig.txt` support, no
  runtime dependencies.
