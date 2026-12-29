# Changelog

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
