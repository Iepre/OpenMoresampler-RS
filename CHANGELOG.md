# Changelog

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
