# OpenMoresampler-RS

**moresampler-rs** is a native 64-bit UTAU / OpenUtau resampler, wavtool and
automatic `oto.ini` generator written in Rust. It is a standalone,
self-contained executable (`moresampler-rs.exe`) supporting the full standard
Moresampler flag set plus OpenUtau expression flags. Its small set of
MIT/Apache-2.0 dependencies (`rustfft`, `realfft`, `encoding_rs`, `rayon`,
`lexopt`) is compiled in, so no extra file is needed at runtime.

The **moresampler-rs v1** release distributes only the Rust executable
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

- Native 64-bit Rust resampler (`rust-resampler/`), built with LTO. Each
  sample's YIN F0 analysis is cached in a
  compact `.rsr` sidecar next to the WAV (validated by size/mtime/settings,
  atomic writes, skipped with `_f`), making repeat renders several times
  faster with byte-identical output.
- Full Moresampler flag support: `g t Y e b A P u Mt Mb Md Mm Ms ME Mo Mr MC
  MG MD _m Me _f _o _s Mp M<n>` plus OpenUtau expression flags `B`
  (breathiness) and `H` (low-pass).
- `moreconfig.txt` support (output rate/bit depth, normalisation, loudness
  preservation, F0 range, meta flags).
- Native Rust otogen: drop a folder onto `moresampler-rs.exe` (or pass the
  folder path) to automatically generate `oto.ini`. It auto-detects the likely
  bank type (CV / VCV / CVVC) and alias script from filenames, `index.csv`,
  existing `oto.ini` aliases and folder hints, shows that suggestion, and
  still requires you to enter **CV**, **VCV** or **CVVC**, an alias naming
  choice (`1` Romaji, `2` Hiragana, `3` Katakana, `4` RMJ+HRNG,
  `5` RMJ_HRNG+KTNK), an output encoding (`1` UTF-8, `2` Shift_JIS,
  `3` Auto) and an effort level (`1` Low, `2` Default, `3` High, `4` Custom
  with 1-64 render passes) before rendering (closing stdin without a choice
  leaves `oto.ini` untouched). It scans subfolders for `.wav` files, reads
  `index.csv` when present, ignores unrelated files, skips unreadable WAVs,
  backs up an existing `oto.ini` to `oto.ini.bak`, and shows a result message
  box when launched by drag-and-drop in Windows Explorer.
- Japanese alias expansion in otogen: CV aliases, VCV transitions (`- ka`,
  `a ka`, ..., `n ka`), and CVVC vowel/consonant boundaries (`ka`, `k a`,
  `a`, `- k`, `a -`, ...) are generated from romaji, hiragana or katakana
  filenames and `index.csv` aliases, with hiragana/katakana/romaji/Kunrei and
  combined naming modes (`--format`, `--naming`). Every sound gets aliases in
  each chosen script (e.g. `ka`, `か`, `カ` for choice 5); the 260-entry mora
  table covers standard and extended sounds (`ヴぁ`, `ふぁ`, `てぃ`, `とぅ`,
  `つぉ`, `くぁ`, `うぁ`, `すぁ`, `ずぁ`, `つょ`, `づぁ`, `ぬぁ`, `ぶぁ`,
  `ぷぁ`, `むぁ`, `るぁ`, `あぁ`, `おぁ`, `ゐ`, `ゑ`, ...) and converts
  between hiragana, katakana, Hepburn romaji (`ti`→`てぃ`, `di`→`でぃ`,
  `tu`→`てぅ`, `si`→`すぃ`, `dzu`→`づ`) and explicit Kunrei-shiki
  (`--format kunrei`: `si`, `ti`, `tu`, `hu`, `sya`, `tya`, ...), with
  legacy `--format 1/2/3` = hiragana/romaji/english. Breath/inhale samples
  (`息`, `吸`, `br`, `brN`, `breath`) keep a single cleaned alias without
  VCV/CVVC expansion; vowel+息 end-breaths render as `あ息`/`a息`/`ア息`.
  Continuous multi-mora
  recordings separated by `-`, `_` or `/` (for example
  `ka-ki-ku-ke-ko-ka-N-ka.wav`, `a_a_i_a_u.wav`, `ka/ki/ku.wav`) and **pure
  kana names without separators** (`かきくけこ.wav`, `_かきくけこ.wav`,
  `カキクケコ.wav`; yoon stays one mora, so `きょう` = きょ + う and `_ららりらる`
  splits ら/ら/り/ら/る) are split
  into moras and rendered as CV entries, sequential VCV transitions, or the
  classic CVVC layout (`- k`, `か`, `a k`, `き`, ..., `a n`, `ん`, `n k`,
  `a -`) with per-mora timing. Dedicated VCV recordings (`_ka.wav`,
  `-ka.wav`, `a ka.wav`, `a k a`, `_か.wav`, ...) are normalized to the selected VCV
  style instead of being expanded.
- **Chinese CVVC (pinyin) otogen**: Pinyin-syllable CVVC banks are
  auto-detected (three or more long `_`-joined pinyin chains such as
  `_ba_pa_ma_fa_da_ta_na_la.wav`, vowel-colour files
  `_a_IN_a_OUT_a_L_R.wav`, release files `_pa_R_ta_R_ka_R_qi_R.wav`, extras
  `_br_ap_sp.wav`) and can be selected with menu choice `6` or
  `--type chinese` (also `cn`, `zh`, `pinyin`, `cvvc-chinese`). Recordings
  render the presamp-style Chinese CVVC aliases: full syllables (`ba`, `pa`,
  ...), VC transitions (`a p`, `an t`, ...), colour aliases (`- a`, `a B`,
  `a H`, `a L`, `a R`, `a br`, `a ap`, `a sp`), release aliases (`- p`,
  `- t`, ...) and extras (`br`, `BR`, `ap`, `AP`, `sp`, `SP`, `- R`,
  `- br`, `- ap`, `- sp`). Borrowed syllables (`bai`, `pan`, `yun`, ...) get
  no standalone alias; alias names are globally unique. Timing is
  deterministic single-pass, so the naming and effort prompts are skipped.
- **C+V English (ARPAbet) otogen**: voicebanks in the compact C+V English
  format (Veria/Biggity_Boy style, used by the OpenUtau "EN C+V"
  phonemizer) are auto-detected from their recording shapes — consonant
  takes (`b-ax-b`, extended `b_ax_b_sil_b_iy_b`), vowels (`aa`, `eh`, ...),
  standalone r-colored vowels (`air`, `axr`, ...), diphthongs (`ay`, `ea`,
  ...), blends (`aa-r`, `ae-n`, `ae-ng`, ...) and breath extras (`br`) — and
  rendered with the alias shapes the phonemizer looks up: `- C`, `C`,
  `C -`, `_C`/`_Cy` for continuous consonants, `- V`, `V`, `V -`, diphthong
  tails `ay-`, blends `aa r` and compact vowels (`ar`, `- ar`, `ar -`,
  `ar-`, `- aen`, `aen`, `aen -`, `aen-`, `ir`, `ur`, ...). Select it as
  menu choice `4` or `--type c+v` (also `cpv`, `cv+`, `english-cv`); `--yes`
  keeps the auto-detection. Timing is deterministic (single pass, no corpus
  learning), so only the encoding is asked interactively, and Japanese banks
  are never mistaken for English ones.
- Otogen output encoding: `--encoding utf-8|shift_jis|auto` (aliases `utf8`,
  `sjis`, `cp932`, `1/2/3`) chooses the on-disk encoding of the generated
  `oto.ini`. Shift_JIS uses an `encoding_rs` CP932 codec with a local U+3094
extension (no Windows locale needed);
  an explicit Shift_JIS run fails cleanly instead of corrupting the file when
  a character cannot be encoded. `auto` keeps the encoding of an existing
  `oto.ini` (so updates preserve the original format), then follows
  `character.yaml` `text_file_encoding`, then the dominant WAV filename
  script, and finally UTF-8.
- **Native Rust wavtool**: phrase assembly for UTAU / OpenUtau with the
  standard `<out.wav> <in.wav> <offset_ms> <length> <envelope...> [LAST_NOTE]`
  call. Chain-call mode stores a compact per-phrase index in the output path
  and renders the whole phrase on `LAST_NOTE` or when the input matches the
  last `@set temp=` line of `temp.bat`; presamp-style calls
  (`xxout.wav` → `out.wav`) mix directly into the output WAV. It applies UTAU
  envelopes (`p1 p2 p3 v1 v2 v3 v4 overlap p4 p5 v5`, including `LAST_NOTE` in
  any final slot), overlap mixing, `@tempo+corr` lengths, `R.wav` rests,
  sample-rate conversion and mono output at the configured bit depth.
  Concurrent calls for the same phrase output are serialized through a
  `<output>.omrlock` lock file (stale locks are recovered after 5 s), chain
  index updates are written atomically via `<output>.omswt.tmp`, and note
  segments are decoded/resampled in parallel before being mixed in note
  order (bit-identical to sequential rendering).
- Mode dispatcher compatible with the original `detect_mode`: resampler,
  wavtool, otogen, and diagnostic modes run natively in Rust; only LLSM/LMIX
  data-pack synthesis is delegated to an optional companion C core executable
  (`moresampler-c.exe` or the `MORESAMPLER_CORE` environment variable) when one
  is supplied separately. The companion, its C source, and its build are not
  part of this repository or the moresampler-rs release.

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
Rust MSVC is required to build (tested with Rust 1.100.1). End-to-end probes
live in `rust-resampler\tests\probes\` and run with:

```powershell
python rust-resampler\tests\probes\run_probes.py
```

The probes cover the classic low-effort identity hash, the resampler DSP path
and `.rsr` cache, otogen end-to-end (CV/VCV/CVVC/C+V English/Arpasing/Chinese CVVC), the
native wavtool, and the English ARPAbet workflows; they need only Python 3
and the built executable.

## Usage

### OpenUtau / UTAU

Select `moresampler-rs.exe` as the resampler and, if your OpenUtau version
asks for one, as the wavtool. No other file is required.

Resampler argument format:

```text
moresampler-rs <input.wav> <output.wav> <pitch> <velocity> [flags] [offset] [length] [consonant] [cutoff] [volume] [modulation] [!tempo] [pitchbend]
```

### Wavtool (phrase assembly)

```text
moresampler-rs <output.wav> <input.wav> <offset_ms> <length|dur@tempo+corr> <p1> <p2> <p3> <v1> <v2> <v3> <v4> <overlap> <p4> [p5 [v5]] [LAST_NOTE]
```

The native wavtool accepts the same arguments as Moresampler / wavtool-yawu.
In the usual UTAU/OpenUtau chain-call flow, each note appends to a compact
index stored in `<output.wav>`; the call marked `LAST_NOTE` (or the input that
matches the last `@set temp=` line of `temp.bat`) mixes all notes into the
final mono WAV, applying envelopes, overlap and resampling to the configured
output rate and bit depth. When the input basename without its first two
characters equals the output basename (presamp-style, e.g. `xxout.wav` →
`out.wav`), each call mixes directly into the output WAV instead.

### Automatic `oto.ini` generation (drag-and-drop or CLI)

Drop a voicebank folder onto `moresampler-rs.exe`, or run:

```powershell
moresampler-rs.exe "D:\voicebank"
moresampler-rs.exe --otogen "D:\voicebank" --type vcv
moresampler-rs.exe "D:\voicebank" --type cvvc --format hiragana --suffix _v2
moresampler-rs.exe "D:\voicebank" --update --yes
moresampler-rs.exe "D:\voicebank" --type cv --naming 3 --yes
moresampler-rs.exe "D:\voicebank" --type cvvc --naming 5 --yes
moresampler-rs.exe "D:\voicebank" --type cvvc --format kunrei --yes
moresampler-rs.exe "D:\voicebank" --type cvvc --effort low --yes
moresampler-rs.exe "D:\voicebank" --type cvvc --effort high --yes
moresampler-rs.exe "D:\voicebank" --type cvvc --effort custom=5 --yes
moresampler-rs.exe "D:\voicebank" --type vcv --encoding shift_jis --yes
moresampler-rs.exe "D:\voicebank" --type vcv --encoding auto --yes
moresampler-rs.exe "D:\voicebank" --type c+v --yes
moresampler-rs.exe "D:\voicebank" --type arpasing --yes
moresampler-rs.exe "D:\voicebank" --type cvvc --dry-run --report -
moresampler-rs.exe "D:\voicebank" --type cvvc --yes --report report.json
```

`--dry-run` performs the full render and validation but writes neither
`oto.ini` nor `oto.ini.bak`. `--report PATH` writes a JSON summary of the run
(configuration, effort/pass information, quality scores and every generated
entry with its timing); `--report -` prints that JSON to stdout. Combining
`--dry-run` with `--report -` gives a write-free preview.

Otogen supports four effort levels: `low` (classic single base pass, no
learning, same timing as previous output with the corrected `tso` → `つぉ`
spelling; byte-identical to v1.1), `default` (3 render passes plus read-only
timing priors learned
from the OpenUtau `Singers` `oto.ini` corpus), `high` (7 render passes
with richer refinement) and `custom` (your own number of render passes,
1-64; also `--effort custom=N` or `--passes N`). The pass list is a prefix
chain — 1/3/7 passes reproduce low/default/high exactly — so more passes
never make the output worse. Learning never modifies singer files; use
`--corpus DIR` to point at another corpus root or `--no-corpus` to disable it.

Otogen first auto-detects the likely bank type and alias script, then asks
for confirmation before rendering:

```text
=== moresampler-rs otogen: automatic oto.ini generation ===
Auto-detected bank type: CVVC (existing oto.ini uses CVVC-style aliases (- k, a k, a -, ...; 145 matches))
Choose the oto.ini type to render:
  1) CV    - one alias per sample / per mora (e.g. ka, a)
  2) VCV   - CV aliases + VCV aliases (e.g. - ka, a ka, i ka, ...)
  3) CVVC  - CVVC aliases (e.g. ka, k a, a, - k, a -, ...)
  4) C+V   - C+V English / ARPAbet aliases (e.g. - b, b, b -, aa, ar)
  5) Arpasing - word-based ARPAbet English (e.g. - aa, aa iy, k ch, aa -)
  6) Chinese - Chinese CVVC (pinyin chains: ba, pa; a p, an t; - a)
Select 1/2/3/4/5/6 [3 = CVVC]:

Choose how generated aliases are named:
  1) Romaji        - ka, shi, ... (ti = てぃ, di = でぃ, ...)
  2) Hiragana      - か, し, ...
  3) Katakana      - カ, シ, ...
  4) RMJ+HRNG      - Romaji + Hiragana: both names for every sound (ka, か)
  5) RMJ_HRNG+KTNK - Romaji + Hiragana + Katakana: all three names (ka, か, カ)
Select 1/2/3/4/5 [2 = Hiragana]:

Choose the oto.ini output encoding:
  1) UTF-8      - universal, recommended for OpenUtau and most banks
  2) Shift_JIS  - classic UTAU / CP932
  3) Auto       - follow existing oto.ini, character.yaml or filenames (now: ...)
Select 1/2/3 [3 = Auto]:

Choose otogen effort level:
  1) Low      - 1 render pass; classic deterministic timing (no corpus learning)
  2) Default  - 3 render passes; audio refinement + read-only corpus priors
  3) High     - 7 render passes; wider search + alignment polish
  4) Custom   - choose your own number of render passes (1-64)
Select 1/2/3/4 [2 = Default]:
```

Enter `1`/`cv`, `2`/`vcv`, `3`/`cvvc`, `4`/`c+v`, `5`/`arpasing`, `6`/`chinese`, or press
Enter to accept the detected type; then enter `1`..`5` (or `rmj+hrng`,
`rmj_hrng+ktnk`, `koon`, ...) or press Enter to accept the detected naming;
then choose the encoding (`1`/`2`/`3`, Enter = Auto) and the effort
(`1`..`4`, Enter = Default; `custom` then asks for the pass count, Enter =
5). C+V English and Chinese CVVC banks use deterministic single-pass timing
(ARPAbet / Pinyin aliases), so the naming and effort questions are skipped and
only the encoding is asked. Arpasing banks skip the naming question but still
ask for the effort level (1/3/7 passes refine the measured unit boundaries;
corpus learning stays off). `q` at any prompt cancels with exit
code 0 without changing `oto.ini`; closing stdin (EOF) cancels with an error
and also leaves `oto.ini` unchanged. Pass `--type cv|vcv|cvvc|c+v|arpasing`
(or `--vcv` / `--cvvc`) to skip the type question, `--format ...` /
`--naming N` to skip the naming question, `--encoding ...` to skip the
encoding question and `--effort ...` / `--passes N` to skip the effort
question, or `--yes` for a non-interactive run that uses CV, auto encoding
and Default effort (an auto-detected English ARPAbet bank keeps its type:
C+V English or Arpasing). `--type auto` keeps auto-detection and still asks.
`--format auto` (default) detects Hiragana/Katakana/Romaji aliases from
`index.csv`, filenames and an existing `oto.ini`; `--format` also accepts
`katakana`, `kunrei`/`koon`, `romaji_hiragana` and
`romaji_hiragana_katakana` (`all`), while legacy `1/2/3` keep their meaning
(hiragana / romaji / english).

The folder is scanned recursively for `.wav` files; an `index.csv` in the
folder may map files to aliases with lines such as `ka.wav,k a,ka`. Unrelated
files are ignored, and an existing `oto.ini` is backed up as `oto.ini.bak`.
See `rust-resampler/README.md` for the full otogen option list and alias
styles.

### Diagnostics

```powershell
moresampler-rs.exe --version
moresampler-rs.exe --help
moresampler-rs.exe --selftest
```

## Directory structure (Rust)

| Path | Description |
| --- | --- |
| `rust-resampler/src/main.rs` | CLI, mode routing, `--help`/`--version`/`--selftest`, companion delegation for LLSM data packs |
| `rust-resampler/src/resampler.rs` | Resampler pipeline, `.rsr` cache integration, WAV output, `nul` mode, self-test |
| `rust-resampler/src/wavtool.rs` | Native wavtool: argument/envelope parsing, chain-call index, `temp.bat` last-note detection, presamp-style mixing, phrase rendering |
| `rust-resampler/src/args.rs` | UTAU/OpenUtau argument and pitch-bend parsing |
| `rust-resampler/src/flags.rs` | Flag table (Moresampler flags, OpenUtau `B`/`H`, meta flags) |
| `rust-resampler/src/config.rs` | `moreconfig.txt` loader |
| `rust-resampler/src/audio.rs` | WAV/AIFF I/O and sinc sample-rate conversion |
| `rust-resampler/src/dsp.rs` | YIN F0 analysis + clarity, `.rsr` analysis cache, time mapping, TD-PSOLA, normalisation |
| `rust-resampler/src/effects.rs` | FFT/STFT filter effects, breath/growl/distortion, low-pass |
| `rust-resampler/src/otogen.rs` | Native Rust otogen: CV/VCV/CVVC + C+V English + Arpasing, naming, encoding and effort prompts, bank-type/script auto-detection, continuous multi-mora rendering, recursive WAV scan, `index.csv`, timing analysis (RMS/YIN/spectral-flux), output encoding, backup, drag-and-drop message box |
| `rust-resampler/src/otogen_english.rs` | C+V English (ARPAbet) stem parser, phonemizer alias plans and strong/weak bank detection score |
| `rust-resampler/src/otogen_arpasing.rs` | Arpasing (word-based ARPAbet English) token vocabulary, `_`-joined stream parser and bank detection score |
| `rust-resampler/src/otogen_chinese.rs` | Chinese CVVC (pinyin) syllable/initial/final tables, borrow map, stem parser and bank detection score |
| `rust-resampler/src/otogen_mora.rs` | 260-entry Japanese mora table (incl. extended glide rows): kana/romaji conversion, CVVC/VCV token parsing, and `-`/`_`/`/` + pure-kana mora-sequence parsing |
| `rust-resampler/src/cp932.rs` | Shift_JIS / Windows-31J (CP932) codec for `oto.ini` encode/decode (`encoding_rs`, strict semantics, U+3094 extension) |
| `rust-resampler/tests/probes/` | End-to-end probes (`classic_identity.py`, wavtool, C+V English, Arpasing, Chinese CVVC, otogen, `.rsr` cache) and `run_probes.py` |
| `rust-resampler/README.md` | Full English documentation |
| `rust-resampler/moreconfig.txt` | Sample configuration file (all lines commented = defaults) |

This repository contains only the Rust crate, its tests/probes and
documentation. There is no C source tree or C build in this repository or
release.

## Known limitations

- The Rust engine is not a bit-for-bit clone of the LMIX engine; it matches
  pitch curves and perceived sound rather than individual samples.
- The Rust resampler does not read or write `.llsm` / `.llsm.tmp` / `desc.mrq`
  caches. Instead it writes its own compact `RSR1` `.rsr` F0 analysis cache
  next to each input WAV (validated by sample rate, hop, F0 range, source
  length and mtime; stale/corrupt files are rebuilt; read-only folders are
  handled gracefully; `_f` disables cache reads and writes).
- LLSM/LMIX data-pack synthesis (`<file.llsm>` / `<file.llsm.tmp>`) requires an
  optional separately supplied companion C core (`moresampler-c.exe`) and
  returns an error if it is not available. Resampler, native wavtool, otogen,
  and diagnostics are fully native Rust and work directly on PCM WAV files.
- The native wavtool mixes overlapping notes additively (like
  wavtool-yawu / presamp) rather than with the C core's LMIX spectral
  crossfade; it does not read or write `.llsm.tmp` data packs.
- Native otogen uses a lightweight RMS/YIN/spectral-flux timing analysis plus
  filename/`index.csv` Japanese mora expansion; it does not replicate the
  original C core's HSMM/G2P forced alignment, so other non-Japanese aliases
  are written as base entries only and timing values are estimates. C+V
  English banks get their ARPAbet phonemizer aliases (`- C`/`C`/`C -`, `_C`,
  `- V`/`V`/`V -`, `V-`, `V C`, compact `ar`/`aen` families) with
  deterministic single-pass timing estimated from each take's envelope,
  voiced onset, spectral-flux peak and final-consonant position; the optional
  `oo`/`ux` extras are not emitted and effort/corpus learning do not apply.
  Arpasing banks get measured `- p1`, `p1 p2`, ..., `pN -` entries with
  OREMO-style duplicate numbering and audio-measured unit boundaries (no
  HSMM/forced alignment and no corpus learning; effort selects the number of
  refinement passes). Continuous multi-mora recordings are split by uniform
  beats snapped to RMS dips (refined Arpasing passes use dynamic-programming
  boundary placement). Bank type/script auto-detection is heuristic and only
  a prompt suggestion; the user must still confirm CV / VCV / CVVC / C+V
  English / Arpasing / Chinese CVVC before `oto.ini` is written (or pass `--yes` / `--type`).

## License

MIT License (see [`LICENSE`](LICENSE)). Third-party dependencies must use an
MIT-compatible license so the project can remain MIT-licensed:

| Crate | License | Used for |
| --- | --- | --- |
| `rustfft` | MIT OR Apache-2.0 | FFT engine for STFT effects and tests |
| `realfft` | MIT | Real-input FFT for the spectral-flux onset curve |
| `encoding_rs` | (Apache-2.0 OR MIT) AND BSD-3-Clause | Shift_JIS/CP932 and text decoding |
| `rayon` | MIT OR Apache-2.0 | Parallel per-WAV analysis in otogen |
| `lexopt` | MIT | Otogen option parsing |

Full license texts, copyright notices and the transitive dependency list
(all MIT / Apache-2.0 / BSD-3-Clause compatible) are collected in
[`THIRD_PARTY_LICENSES.md`](THIRD_PARTY_LICENSES.md).

## Acknowledgements

- Moresampler and its author [Kanru Hua](https://github.com/Sleepwalking)
- [libllsm](https://github.com/Sleepwalking/libllsm)
- [Nebula](https://github.com/Sleepwalking/nebula)
- [SHIRO](https://github.com/Sleepwalking/SHIRO)
- [ciglet](https://github.com/Sleepwalking/ciglet)
