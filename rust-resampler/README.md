# moresampler-rs (native 64-bit Rust resampler, wavtool, otogen)

`moresampler-rs.exe` is a native 64-bit UTAU / OpenUtau resampler and wavtool
written in Rust, with a native automatic `oto.ini` generator. It uses a small
set of MIT/Apache-2.0 crates (`rustfft`, `realfft`, `encoding_rs`, `rayon`,
`lexopt`) compiled in, and no compiler is required at runtime. The **moresampler-rs v1**
release distributes only this Rust executable (`moresampler-rs.exe`); the C
build and other helper binaries are not part of the release.

`moresampler-rs.exe` contains a mode dispatcher matching the original
`detect_mode`: resampler, wavtool, automatic `oto.ini` generation (native Rust
otogen), and diagnostic modes run natively in Rust. Only LLSM/LMIX data-pack
synthesis can be delegated to an optional companion C core executable
`moresampler-c.exe` if one is placed next to it or pointed to by the
`MORESAMPLER_CORE` environment variable. That companion is not bundled in the
moresampler-rs release or this repository (there is no C source tree here);
supply your own `moresampler-c.exe` only if you need `.llsm` data-pack
synthesis.

## Installation layout

A minimal OpenUtau / UTAU installation for the Rust resampler is:

- `Documents\OpenUtau\Resamplers\MoresamplerRS\`
  - `moresampler-rs.exe` — main resampler + wavtool (Rust engine) + mode dispatcher
  - `moreconfig.txt` — optional sample configuration (source file `moreconfig.txt` in this folder; all lines commented = defaults)

The legacy 32-bit `Resamplers\moresampler.exe` is not modified.

## Modes (detected from arguments like the original `main.c`)

| Invocation | Mode | Executed by |
|---|---|---|
| `moresampler-rs <in.wav> <out.wav> <pitch> <velocity> [flags] [offset_ms] [length_ms] ...` | Resampler | **Rust** (native engine) |
| `moresampler-rs <out.wav> <in.wav> <offset_ms> <length\|@tempo+corr> <p1> ...` | Wavtool: assemble phrases with envelopes and overlap | **Rust** (native engine) |
| `moresampler-rs <voicebank_dir> [otogen options]` | Otogen: generate `oto.ini` (also drag-and-drop a folder) | **Rust** (native engine) |
| `moresampler-rs --otogen <dir> [options]` / `moresampler-rs otogen <dir> [options]` | Otogen (explicit forms) | **Rust** (native engine) |
| `moresampler-rs <file.llsm\|*.llsm.tmp>` | Synthesize data pack → `output.wav` | `moresampler-c.exe` |
| `moresampler-rs --help / --version / --selftest` | Help / version / DSP self-test | Rust |

Wavtool detection follows the original `detect_mode` rule: `in != "nul"` and
(`length_expr` contains `@` **or** `offset_ms` starts with a digit); an
optional next argument must be numeric or `LAST_NOTE` so numeric-pitch
resampler calls stay on the Rust path. A resampler call with `out = nul` is an
analysis-only call (no file written) and is still handled by Rust.

## Wavtool (native Rust)

`src/wavtool.rs` implements the phrase assembly side of UTAU / OpenUtau
natively; no companion executable is needed. Arguments follow
OpenMoresampler's `wavtool.c`:

```text
moresampler-rs <out.wav> <in.wav> <offset_ms> <length|dur@tempo+corr>
              [p1 p2 p3 v1 v2 v3 v4 overlap [p4 [p5 [v5]]]] [LAST_NOTE]
```

- **Length**: plain milliseconds, or `dur@tempo+corr` (`dur` in ticks →
  `dur * 0.125 / tempo` seconds, plus or minus `corr` milliseconds).
- **Envelope**: values in percent (`100` = unity); `p*` times in milliseconds
  are converted to seconds. The piecewise-linear points are `(0, 0)`,
  `(p1, v1)`, `(p1+p2, v2)`, `(p1+p2+p5, v5)`, `(len-p4-p3, v3)`,
  `(len-p4, v4)`, `(len, 0)`, with negative gain clamped to silence and gain
  zero outside `[0, len]`, matching `lmix_apply_envelope`. When fewer than 15
  arguments are supplied, `v5` defaults to `v2`; `LAST_NOTE` occupying the
  final (omitted) parameter slot resets that parameter to its default, exactly
  like the original parser.
- **Chain-call mode** (`out.wav`, `res-xxxx.wav`, ...): each call appends an
  entry to a compact `OMRSWT01` binary index stored at the output path,
  replacing any missing or foreign file. The phrase is rendered when
  `LAST_NOTE` is passed or when the input matches the last `@set temp=` line
  in `temp.bat` in the current directory (the UTAU / OpenUtau convention).
  Placement follows the reference chain rule: note 0 starts at 0, each later
  note starts at `cursor - overlap` and `cursor = place + length`; the mix is
  additive and resampled to the configured output rate.
- **Presamp-style direct mode**: when the input basename without its first two
  characters equals the output basename (e.g. `xxout.wav` → `out.wav`), each
  call mixes directly into the output WAV, placing the new note `overlap`
  seconds before the end of the existing audio. The very first call (no
  output yet) starts at position 0 so the note's attack is not clipped,
  matching presamp mode 1 of the reference `wavtool.c`.
- **Concurrency and durability**: concurrent wavtool processes targeting the
  same output serialize on `<output>.omrlock` (4 ms retry, 5 s timeout with
  stale-lock recovery; a warning is printed if locking still fails). Chain
  index updates are written to `<output>.omswt.tmp` and atomically swapped
  into place. Note segments in chain rendering are decoded, resampled and
  enveloped on worker threads and then summed in note order, so output is
  bit-identical to sequential rendering.
- **Rests**: an input named `R.wav` (case-insensitive) advances time without
  contributing audio and may be missing.
- **Input/output audio**: inputs may be any WAV/AIFF format readable by
  `audio.rs` (resampled to the output rate); output is mono at the global
  `moreconfig.txt` `output-sampling-rate` (clamped 8000–192000 Hz) and
  `output-bit-depth` (default 16-bit, 44.1 kHz). During chain mixing,
  unreadable non-rest inputs are skipped with a warning, like the reference
  tool.
- **Overlap mixing** is additive in both modes (like wavtool-yawu / presamp);
  the C core's LMIX chain used a spectral crossfade, which is not reproduced
  sample-for-sample. Native wavtool works directly on PCM WAV/AIFF input and
  does not read `.llsm.tmp` data packs.

## Otogen: automatic `oto.ini` generation (native Rust)

Otogen is implemented natively in Rust (`src/otogen.rs`, `src/otogen_mora.rs`,
`src/otogen_english.rs` and `src/otogen_arpasing.rs`), so generating `oto.ini`
does **not** need the companion C core. Drop a voicebank folder onto
`moresampler-rs.exe` (Explorer passes the folder as the only argument), or
call it from the command line:

- **Auto-detection + CV / VCV / CVVC / C+V English / Arpasing and alias-naming
  choices**:
  before rendering, otogen inspects the bank (WAV names, `index.csv`, any
  existing `oto.ini`, folder name) and shows the most likely oto.ini type and
  alias script, then asks you to choose the type to render and how the aliases
  should be named:

  ```text
  === moresampler-rs otogen: automatic oto.ini generation ===
  Auto-detected bank type: CVVC (existing oto.ini uses CVVC-style aliases (- k, a k, a -, ...; 145 matches))
  Choose the oto.ini type to render:
    1) CV    - one alias per sample / per mora (e.g. ka, a)
    2) VCV   - CV aliases + VCV aliases (e.g. - ka, a ka, i ka, ...)
    3) CVVC  - CVVC aliases (e.g. ka, k a, a, - k, a -, ...)
    4) C+V   - C+V English / ARPAbet aliases (e.g. - b, b, b -, aa, ar)
    5) Arpasing - word-based ARPAbet English (e.g. - aa, aa iy, k ch, aa -)
  Select 1/2/3/4/5 [3 = CVVC]:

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
    3) Auto       - follow existing oto.ini, character.yaml or filenames (now: Shift_JIS - existing oto.ini is Shift_JIS)
  Select 1/2/3 [3 = Auto]:

  Choose otogen effort level:
    1) Low      - 1 render pass; classic deterministic timing (no corpus learning)
    2) Default  - 3 render passes; audio refinement + read-only corpus priors
    3) High     - 7 render passes; wider search + alignment polish
    4) Custom   - choose your own number of render passes (1-64)
  Select 1/2/3/4 [2 = Default]:
  ```

  For the type prompt, enter `1`/`cv`, `2`/`vcv`, `3`/`cvvc`, `4`/`c+v` (also
  `cpv`, `cv+`, `cveng`, `english-cv`, ...), `5`/`arpasing` (also `arpabet`,
  `arp`, `en-arpasing`, ...), `q` to cancel without touching `oto.ini`, or
  press Enter to accept the auto-detected suggestion shown in brackets. For
  the naming prompt, enter `1`..`5` (or `romaji`, `hiragana`,
  `katakana`, `rmj+hrng`, `rmj_hrng+ktnk`, `koon`). For the encoding prompt,
  enter `1` (UTF-8), `2` (`shift_jis`/`sjis`/`cp932`) or `3` (auto; the
  bracketed text shows what auto would detect). For the effort prompt, enter
  `1`/`low`, `2`/`default`, `3`/`high` or `4`/`custom`; `custom` then asks for
  a pass count in 1-64 (Enter = 5). **C+V English banks** always use ARPAbet
  aliases and deterministic single-pass timing, so both the naming prompt and
  the effort prompt are skipped and only the encoding is asked. **Arpasing
  banks** use ARPAbet aliases too, but keep the naming prompt skipped while
  still asking for the effort level (passes refine the measured unit
  boundaries; corpus learning stays off). Invalid input
  re-asks; `q` cancels without touching `oto.ini`; closing stdin (EOF) at any
  prompt cancels with an error and leaves `oto.ini` unchanged, so scripts
  should pass `--type`, `--format` / `--naming`, `--encoding` and `--effort`
  (or `--yes`).
  `--type cv|vcv|cvvc|c+v|arpasing` (and the compatible `--vcv` / `--cvvc`
  flags) skip the type question; `--type auto` still asks. `--format X` or
  `--naming N` skips the naming question; the naming prompt is shown whenever
  the format is still `auto` and `--yes` was not given (never for C+V English
  or Arpasing). `--encoding X` skips the encoding question; `--effort X` /
  `--passes N` skips the effort question (effort is ignored by C+V English).
  `--yes` skips all questions and renders CV with auto encoding and Default
  effort, except that a confidently auto-detected English ARPAbet bank keeps
  its type (C+V English or Arpasing) instead of being forced to Japanese CV.
- **Bank type auto-detection** (suggestion only; you still confirm the type):
  - existing `oto.ini` aliases with CVVC shapes (`- k`, `k a`, `a k`, `a -`)
    suggest **CVVC**; existing spaced VCV aliases (`- ka`, `a ka`, `n ka`)
    suggest **VCV**;
  - folder names mentioning `CVVC` / `VCV`, CVVC-shaped `index.csv` aliases,
    and multi-mora sequence recordings with a moraic nasal (`N` / `n`) row
    suggest **CVVC**;
  - dedicated VCV-shaped files (`_ka`, `-ka`, `a ka`, `a k a`) and multi-mora
    sequences without an `N` row suggest **VCV**;
  - C+V English-shaped stems (`- C`/`C` consonant takes, `V-C` blends, ARPAbet
    vowels, diphthongs, r-colored vowels, extended `_sil_` takes, `br` extras)
    are scored by strong markers (consonant takes, blends, diphthongs, vowel
    letters beyond the romaji five) and weak markers (romaji `a e i o u`,
    single consonants, breath). **C+V English** is suggested only when strong
    markers clearly dominate — so Japanese banks with a few romaji vowels are
    never mistaken for English. Folder names containing `english`, `cpv` or
    `c+v` lower the bar for sparse banks (for example a 28-stem bank with no
    VC blends);
  - word-based Arpasing stems (continuous `_`-joined ARPAbet phoneme streams
    such as `aa_aa_iy_aa_er_aa` or `p_aa_r_k_d_aa_r_y_aa_...`, plus vowel
    vocal-fry pairs `aa_aa`) suggest **Arpasing** when at least two long
    streams (4+ tokens) clearly dominate the parsed stems; `_`-separated
    Japanese VCV names (`a_ka`) and C+V English blends (`ae_ng`, `aa_r`) do
    not parse as Arpasing, so the two English styles never collide;
  - single-mora recordings suggest **CV**.
- **Alias naming choices** (`1`..`5` at the prompt, `--naming N`, or
  `--format`):
  - `1` **Romaji** (`--format romaji`) — Hepburn `ka`, `shi`, `a`, ... plus
    extended-row spellings from the mora table (`ti`→`てぃ`, `di`→`でぃ`,
    `tu`→`てぅ`, `si`→`すぃ`, `zi`→`ずぃ`, `du`→`でぅ`, `dzu`→`づ`).
  - `2` **Hiragana** (`--format hiragana`) — `か`, `し`, `あ`, ...
  - `3` **Katakana** (`--format katakana`) — `カ`, `シ`, `ア`, ...
  - `4` **RMJ+HRNG** (`--format romaji_hiragana` / `rmj_hrng`) — both the
    Romaji and Hiragana name for every sound (`ka` + `か`).
  - `5` **RMJ_HRNG+KTNK** (`--format romaji_hiragana_katakana` / `all`) —
    all three names for every sound (`ka` + `か` + `カ`).
  - `--format kunrei` (also accepts `koon`) forces Kunrei-shiki romaji
    (`し`→`si`, `ち`→`ti`, `つ`→`tu`, `ふ`→`hu`, `じゃ`→`zya`,
    `ちゃ`→`tya`, ...). The legacy numeric values are kept: `--format 1` =
    Hiragana, `--format 2` = Romaji, `--format 3` = English.
  - Single-script modes convert single-token aliases between scripts
    (`ka`→`か`/`カ`, `か`→`ka`/`カ`, `カ`→`ka`/`か`); combined modes emit
    every listed spelling for each sound with the same timing (CV entries,
    VCV transitions and CVVC base/boundary aliases alike), so every sound of
    the bank gets aliases in all selected scripts. Multi-token index aliases
    such as `k a` and non-Japanese aliases are kept verbatim once.
  - `--format english` keeps non-Japanese aliases as-is and defaults CVVC to
    phonemes only (historical behaviour). C+V English banks always use ARPAbet
    aliases and ignore `--format` / `--naming`.
- **Alias script auto-detection** (`--format auto`, the default): candidate
  aliases from `index.csv`/WAV filenames plus aliases in an existing `oto.ini`
  are counted. Kana aliases select **Hiragana** (or **Katakana** when the
  bank's kana are predominantly Katakana) and otherwise **Romaji** is
  suggested; the detected naming becomes the prompt's default and the default
  styles (see below). For hiragana/katakana continuous CVVC banks the
  redundant phoneme CV alias (`k a`) is omitted automatically, giving the
  classic Japanese layout: kana CV (`か`, `き`, ... or `カ`, `キ`, ...),
  romaji boundaries (`- k`, `a k`, `a n`, `n k`, `a -`) and `ん`/`ン` for the
  nasal mora. Combined naming modes keep phoneme CV aliases unless `--exclude`
  is given.
- **Render types**:
  - **CV**: one alias per sample from `index.csv` or the filename stem
    (`ka`, `a`). A continuous multi-mora recording becomes one entry per mora
    in recording order (aliases in the selected script; repeated moras keep
    every occurrence).
  - **VCV**: CV aliases plus VCV transition aliases for every preceding sound:
    `-`, `a`, `i`, `u`, `e`, `o`, and the moraic nasal `n` (`- ka`, `a ka`,
    ..., `n ka`; hiragana: `- か`, `a か`, ..., `n か`; the
    preceding sound is always romaji). Dedicated VCV
    recordings with leading separators or space-separated aliases (`_ka`,
    `-ka`, `a ka`, `a k a`, `- か`, `n ka`, ...) become one normalized alias
    in the selected style (for example `_ka.wav` → `- ka` or `- か`; style 7
    gives `a か`, `a ka`, `a k a`) instead of being expanded into every
    preceding sound. A multi-mora sequence (`ka-ki-ku-ke`, `a_a_i_a_u`,
    `ka/ki/ku`, ...) emits sequential VCV entries (`- か`, `a き`, `i く`,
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
  - **C+V English (ARPAbet)**: recordings are parsed by shape and rendered
    with the alias forms the OpenUtau EN C+V phonemizer looks up:
    - consonant takes (`b-ax-b`, `b_ax_b`, extended `b_ax_b_sil_b_iy_b` with
      a `sil` split between two takes): `- C`, `C`, `C -`; a second `iy` take
      adds `- Cy`, `Cy`, `Cy -`; continuous consonants (`dh f hh l lx m n ng r
      s sh th v w y z zh`) also get `_C` and `_Cy` (`_n`, `_s`, `_sy`);
    - plain vowels (`aa`, `ae`, `eh`, ... plus the romaji five `a e i o u`)
      and standalone r-colored vowels (`air`, `axr`, ...): `- V`, `V`, `V -`;
      diphthongs (`aw ay ea ey ow oy`) add the second-vowel tail `V-` (`ay-`,
      `ea-`); r-colored vowels add `X-` (`air-`, `axr-`);
    - V-C blends (`aa-r`, `ae-n`, `ae-ng`, `ea_n`, `ih_r`, ...): always the
      spaced alias `V C` (`aa r`, `ae n`, `ea ng`); `V-r` blends also emit the
      compact r-colored family (`- ar`, `ar`, `ar -`, `ar-`, and likewise
      `ir`/`ur`/...), `V-n`/`V-m`/`V-ng` blends emit the compact family
      (`- aen`, `aen`, `aen -`, `aen-`, `- aeng`, ...), other blends emit
      only `V C`;
    - the glottal stop `q`, doubled takes (`dd`, `tt`, `kk`),
      palatalized/cluster consonants (`by`, `ky`, `dr`, `tr`, ...) and breath
      extras (`br`, `br1`, ...) are recognized as well; unknown stems keep
      their cleaned raw alias with generic timing.
    Duplicate aliases are dropped rather than renamed (`b_2` would break
    lookup). Timing is deterministic: each take's voiced onset and
    final-consonant position are measured once and reused by every alias
    carved from it, with category proportions from the C+V base oto
    (starting overlap = 1/2 preutterance, middle consonant overlap = 2x
    preutterance, long ending preutterances and compact-vowel anchors).
    Effort levels and corpus learning do not apply; the summary reports
    `aliases: ARPAbet` and deterministic single-pass timing.
  - **Arpasing (word-based ARPAbet English)**: recordings are continuous
    ARPAbet phoneme streams joined by `_`, e.g. the Cadlaxa / Kanru Hua
    word-based reclists (`aa_aa_iy_aa_er_aa`,
    `p_aa_r_k_d_aa_r_y_aa_l_k_aa_r_v_w_aa_ch_l_aa_r_jh`, the cluster folder
    `dr_aa_r_k_...`, vowel vocal fries `aa_aa`). `-` never appears inside an
    Arpasing stem, and a two-token stem must be two vowels, so C+V English
    stems (`b-ax-b`, `ae_ng`, `aa_r`) never parse as Arpasing.
    - every recording `p1_p2_..._pN` contributes the OpenUtau `EN Arpasing`
      lookup aliases `- p1`, `p1 p2`, `p2 p3`, ..., `pN -` (so an `N`-token
      recording yields `N + 1` entries);
    - repeated alias names across the whole bank (or inside one long word
      stream) are numbered like the OREMO `base_oto.ini`: the first
      occurrence keeps the plain name, later ones get `1`, `2`, ...
      (`- aa`, `- aa1`, `aa -`, `aa -1`, `aa r`, `aa r1`, `aa r2`, ...);
    - the token vocabulary is the full ARPAbet set used by these reclists
      (`aa ae ah ao aw ax ay ea eh er ey ih ix iy ow oy uh ur ux uw` vowels;
      consonants including `q`, `dx`, `zh`, `dr`/`kr`/`st`/`tr`, `dd`/`tt`/`kk`,
      `lx`, `vf`, ...); the romaji five `a e i o u` are deliberately excluded;
    - timings are measured from the audio instead of copied from the 300 ms
      OREMO grid: each recording is segmented into `N` units by snapping to
      energy dips around the uniform cell grid (the refined passes from pass 6
      on switch to dynamic-programming boundary placement), then:
      `- p1` anchors on the first unit's voiced onset, every `p_i p_j` pair
      anchors its preutterance on the measured boundary between the two units
      and plays through the second unit, and `pN -` is the sustained tail of
      the last unit. Spectral-flux onsets are used as fallbacks for unvoiced
      consonants (`p`, `t`, `k`, `s`, ...);
    - timing is deterministic and independent of corpus learning (the corpus
      is never scanned for Arpasing); the effort level selects the number of
      refinement passes (1 / 3 / 7 by default, `custom` 1-64) and the summary
      reports `aliases: ARPAbet` plus the Arpasing effort line.
  - **Chinese CVVC (pinyin)**: `_`-joined pinyin syllable chains
    (`_ba_pa_ma_fa_da_ta_na_la.wav`), vowel-colour files
    (`_a_IN_a_OUT_a_L_R.wav`), consonant release files
    (`_pa_R_ta_R_ka_R_qi_R.wav`) and `_br_ap_sp.wav` are recognized and
    rendered as full syllables (`ba`, `pa`), VC transitions (`a p`,
    `an t`), colour aliases (`- a`, `a B`, `a H`, `a L`, `a R`, `a br`,
    `a ap`, `a sp`), release aliases (`- p`, `- t`) and extras (`br`,
    `BR`, `ap`, `AP`, `sp`, `SP`, `- R`, `- br`, `- ap`, `- sp`). Borrowed
    syllables (`bai`, `pan`, `yun`, ...) get no standalone alias and alias
    names are globally unique. Timing is deterministic single-pass from the
    measured voiced onsets and consonant releases (no corpus learning), so
    only the encoding is asked interactively; `--yes` keeps an auto-detected
    Chinese CVVC bank.
  - **Continuous multi-mora recordings**: `-`, `_` and `/` are treated as mora
    separators, e.g. `ka-ki-ku-ke-ko-ka-N-ka.wav`, `a_a_i_a_u.wav`,
    `ka/ki/ku.wav`, or `index.csv` aliases like `ta/ti/tu`. Each token must be
    one valid Japanese mora; mixed separators (`ba_bi-bu/be`) are accepted.
    **Pure kana names also split automatically** by longest valid mora:
    `かきくけこ.wav`, `_かきくけこ.wav` and `カキクケコ.wav` become
    か/き/く/け/こ (`ka/ki/ku/ke/ko`), yoon and extended sounds stay one mora
    (`きゃきゅきょ` = 3 moras, `きょう` = きょ+う, `しぇふぁてぃうぉ` = 4 moras),
    and doubled-kana aliases never swallow two moras (`_ららりらる.wav` →
    ら/ら/り/ら/る, `_りゃりゃりりゃりゅ.wav` → りゃ/りゃ/り/りゃ/りゅ). At least two
    moras are required, so a lone `か`, `きゃ`, `_か` or `_きゃ` is **not** a
    sequence. Sequence entries are written in chronological order and repeated
    aliases (`か` appearing several times in one WAV) are preserved. Leading
    separators before a single mora (`_ka`, `-ka`, `_か`) are not sequences
    and remain dedicated VCV entries.
  - Using `--vcv` and `--cvvc` together renders both generated alias sets
    (`VCV+CVVC`); exact duplicate entries are emitted once.
- **Alias styles**: VCV styles `1..7` keep the classic meanings — 1 Hiragana,
  2 Romaji, 3 Phonemes, 4 Phonemes+Romaji, 5 Hiragana+Romaji,
  6 Hiragana+Phonemes, 7 All (Hiragana+Romaji+Phonemes); `8..15` add
  Katakana and combined sets: 8 Katakana, 9 Katakana+Phonemes,
  10 Hiragana+Katakana, 11 Hiragana+Katakana+Phonemes,
  12 Romaji+Hiragana+Katakana, 13 All (Romaji+Hiragana+Katakana+Phonemes),
  14 Romaji+Katakana, 15 Romaji+Katakana+Phonemes. CVVC styles `1..4` keep
  the classic meanings — 1 Phonemes, 2 Phonemes+Romaji,
  3 Phonemes+Hiragana, 4 All (Hiragana+Romaji+Phonemes); `5..8` add
  Katakana: 5 Phonemes+Katakana, 6 Hiragana+Katakana+Phonemes,
  7 Romaji+Hiragana+Katakana+Phonemes, 8 Romaji+Katakana+Phonemes. Defaults
  follow the resolved naming: Hiragana gives VCV 1 / CVVC 3, Romaji/Kunrei
  gives VCV 2 / CVVC 2, English gives VCV 2 / CVVC 1, Katakana gives VCV 8 /
  CVVC 5, Romaji+Hiragana gives VCV 5 / CVVC 4, and
  Romaji+Hiragana+Katakana gives VCV 12 / CVVC 7. Explicit `--vcv N` /
  `--cvvc N` override these defaults. `--exclude` omits phoneme aliases when
  a hiragana/katakana/romaji alternative exists; hiragana/katakana continuous
  CVVC banks do this automatically for CV aliases unless a CVVC style was set
  explicitly. Transition/boundary aliases (`a k`, `- k`, `a n`, `n k`, `a -`)
  remain romaji phonemes in every style.
- **Japanese mora conversion**: romanized, hiragana, and katakana names and
  aliases are converted using an embedded mora table (260 entries covering all
  standard and extended sounds: gojuon, voiced/semi-voiced, yoon, small kana
  combinations, `ヴ`/`ゔぁ ゔぃ ゔぇ ゔぉ`, `ふぁ ふぃ ふぇ ふぉ ふゃ ふゅ ふょ`,
  `てぃ でぃ とぅ どぅ てゃ てゅ てょ でゃ でゅ でょ`, `つぁ つぃ つぇ つぉ`,
  `うぃ うぇ うぉ うぅ`, `くぁ くぃ くぇ くぉ ぐぁ ぐぃ ぐぇ ぐぉ`, `ゐ ゑ`,
  `を`, `ん`, plus the extended glide rows `うぁ うぃ うぅ うぇ うぉ`
  (`wha/whi/whu/whe/who`), `すぁ すぅ すぇ すぉ` (`swa/swu/swe/swo`),
  `ずぁ ずぅ ずぇ ずぉ` (`zwa/zwu/zwe/zwo`), `つょ` (`tsyo`),
  `づぁ づぃ づ づぇ づぉ` (`dza/dzi/dzu/dze/dzo`), `ぬぁ…` (`nwa…`),
  `ぶぁ…` (`bwa…`), `ぷぁ…` (`pwa…`), `むぁ…` (`mwa…`), `るぁ…` (`rwa…`),
  `あぁ えぃ おぅ` (`aa/ei/ou`) and `おぁ` (`oha`)). Every hiragana entry
  round-trips through its Katakana form (`か`↔`カ`, `ゔ`↔`ヴ`, `を`↔`ヲ`,
  `ん`↔`ン`) and through romaji. The table is authoritative for romaji
  spellings: `ti`→`てぃ`, `di`→`でぃ`, `tu`→`てぅ`, `si`→`すぃ`, `zi`→`ずぃ`,
  `du`→`でぅ`, `dzu`→`づ`, plus `fu`→`ふ`, `wo`→`を` and Hepburn yoon
  (`ja`→`じゃ`, `ju`→`じゅ`, `je`→`じぇ`, `jo`→`じょ`); there is no automatic
  Kunrei-bank detection. Kana→romaji defaults to Hepburn (`し`→shi, `ち`→chi,
  `つ`→tsu, `ふ`→fu, `じゃ`→ja, `じゅ`→ju, `じぇ`→je, `じょ`→jo, `づ`→dzu).
  `--format kunrei` (alias `koon`) remains available for banks that want
  Kunrei-shiki aliases explicitly: `し`→`si`, `ち`→`ti`, `つ`→`tu`, `ふ`→`hu`,
  `じ`→`zi`, `しゃ`→`sya`, `ちゃ`→`tya`, `じゃ`→`zya`, `てぃ`→`thi`,
  `でぃ`→`dhi`, `うぉ`→`uo`, `いぇ`→`ye`. Single-script `--format` values
  convert single-token aliases; combined naming modes emit all selected
  scripts; multi-token index aliases such as `k a` are kept verbatim in CV
  mode. Unknown or non-Japanese aliases fall back to the base alias only.
- **Breath / inhale aliases**: recordings whose stem contains `息`/`吸` or
  matches `br`, `br1`..`brN`, `br V` or `breath` (e.g. `_息1.wav`, `br2.wav`,
  `吸う.wav`) produce a single cleaned base alias with leading `_`/`-`
  stripped and no VCV/CVVC expansion. Vowel+息 end-breath recordings
  (`あ息.wav`, `a息.wav`, `ア息.wav`) render one alias per selected script
  (`あ息`, `a息`, `ア息`), preserving the vowel and the `息` suffix.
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
  region), the core YIN pitch tracker (stable voiced onset) and a 5 ms
  spectral-flux onset curve (32 log bands 60 Hz-8 kHz, computed identically
  for the classic and improved YIN paths). Refined passes (default/high and
  custom >= 2) anchor the vowel onset on the strongest flux peak near the
  YIN/energy onset, falling back to the YIN voiced onset, the RMS energy
  onset and the first clear flux rise for whisper/fricative takes. The result
  is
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
    each mora/onset/transition/trailing alias gets its own timing slice;
  - C+V English aliases use the deterministic category timing described
    above (voiced onset + final-consonant anchors, measured once per take);
    no corpus scan or multi-pass scoring is performed.
  This is a lightweight self-contained analyzer, not the original HSMM/G2P
  forced-alignment model.
- **Safe output**: an existing `oto.ini` is backed up to `oto.ini.bak` before
  writing. Duplicate aliases outside sequences are renamed with `_2`, `_3`, ...
  automatically (C+V English aliases are the exception: duplicates are
  dropped, never renamed, so the phonemizer lookup stays exact; Arpasing
  duplicates use the OREMO base-oto numeric suffix instead); repeated moras
  inside a continuous sequence keep their duplicate alias names because each
  occurrence has its own offset. `--update` preserves existing entries
  whose WAV files are not regenerated.
- **Drag-and-drop feedback**: when launched by dropping a folder onto the
  executable in Windows Explorer, a message box reports the result (or the
  error). Set `MORESAMPLER_NO_GUI=1` to suppress it.

| Option | Behaviour in the native Rust otogen |
|---|---|
| `--type cv\|vcv\|cvvc\|c+v\|arpasing\|auto` (also `--oto-type`) | Render the selected oto.ini type without asking; C+V English also accepts `cpv`, `cv+`, `cveng`, `cven`, `cv-english`, `c+v-english`, `english-cv`, `4`; Arpasing also accepts `arpabet`, `arpabet-sing`, `arp`, `en-arpasing`, `en-arpabet`, `arpasing-english`, `english-arpasing`, `5`; `auto` keeps auto-detection but still asks |
| `--format auto\|hiragana\|romaji\|katakana\|kunrei\|english\|romaji_hiragana\|romaji_hiragana_katakana\|all\|1\|2\|3` | Alias naming / script for base aliases and default styles; `auto` (default) detects the script from index/filenames/existing oto.ini; single-script values convert single-token aliases; combined values emit every listed script (`romaji_hiragana` = `ka` + `か`, `romaji_hiragana_katakana`/`all` = `ka` + `か` + `カ`); `kunrei`/`koon` = Kunrei-shiki romaji; legacy `1/2/3` = hiragana/romaji/english. Ignored for the English ARPAbet styles (C+V English and Arpasing), which always use ARPAbet aliases |
| `--naming 1\|2\|3\|4\|5\|auto` | Naming choice using the prompt numbering: `1` Romaji, `2` Hiragana, `3` Katakana, `4` Romaji+Hiragana (`rmj+hrng`), `5` Romaji+Hiragana+Katakana (`rmj_hrng+ktnk`); `auto` returns to detection; supplying it skips the naming prompt (never asked for C+V English or Arpasing) |
| `--yes`, `-y` | Skip all questions; use CV, auto encoding and Default effort. If the bank is confidently auto-detected as English ARPAbet, `--yes` keeps its detected type (C+V English: ARPAbet aliases + deterministic single pass; Arpasing: ARPAbet aliases + Default effort passes) |
| `--overwrite` / `--update` | Replace `oto.ini` (default) or preserve entries for files not regenerated |
| `--vcv [1..15]` / `--no-vcv` | Generate VCV aliases with style 1–15 (or disable VCV) |
| `--cvvc [1..8]` / `--no-cvvc` | Generate CVVC aliases with style 1–8 (or disable CVVC) |
| `--vcv-alias N`, `--cvvc-alias N` | Explicit alias style (VCV 1–15, CVVC 1–8) |
| `--exclude` / `--no-exclude` | Omit phoneme CVVC aliases when hiragana/katakana/romaji alternatives exist |
| `--rename` / `--no-rename` | Accepted (duplicate aliases are always made unique) |
| `--suffix TEXT` | Suffix appended to every generated alias (also applies to C+V English and Arpasing; omit it for the phonemizer's exact lookup names) |
| `--effort low\|default\|high\|custom` | Otogen effort level for Japanese and Arpasing banks (default: `default`; asked interactively when omitted). `low` = classic base pass (no learning; byte-identical timing to v1.1); `default` = 3 render passes + read-only OpenUtau Singers timing priors; `high` = 7 render passes with richer refinement; `custom` = user-chosen number of render passes (also `custom=N` / `custom:N`). The pass list is a prefix chain, so `custom 1/3/7` reproduce low/default/high exactly and quality cost never increases as the pass count grows. C+V English ignores effort: it always renders a single deterministic pass and never scans the corpus (the prompt is skipped too) |
| `--passes N` | Number of render passes for custom effort (1-64); implies `--effort custom` when `--effort` is omitted |
| `--encoding auto\|utf-8\|shift_jis` | Output encoding of `oto.ini` (default: `auto`; asked interactively when omitted). Also accepts `utf8`, `sjis`, `cp932`, `windows-31j` and `1/2/3`. `auto` keeps the existing `oto.ini` encoding when detectable, else `character.yaml` `text_file_encoding`, else the dominant WAV filename script (Japanese → Shift_JIS), else UTF-8; it falls back to UTF-8 when a line cannot be CP932-encoded. An explicit `shift_jis` fails with a clear error (and no write) instead of corrupting the file |
| `--corpus DIR` | Read-only `oto.ini` corpus root for learning (default: `Documents\OpenUtau\Singers`, or `MORESAMPLER_OTOGEN_CORPUS`) |
| `--no-corpus` | Disable corpus learning (still runs the selected number of render passes) |
| `--dry-run` | Render, score and validate as usual, but do not write `oto.ini` and do not touch `oto.ini.bak` |
| `--report PATH` | Write a JSON run summary (configuration, passes, quality scores, backup path and every generated entry with its file and timing) to `PATH`; `-` prints the JSON to stdout. Combine with `--dry-run` for a write-free preview |
| `--help`, `-h` | Show otogen help |

Both `--option value` and `--option=value` (for example `--format=romaji`,
`--suffix=_soft`) are accepted. Invalid options print an error and exit with
code 1.

```powershell
# Drag a folder onto moresampler-rs.exe, or run:
# (auto-detects bank type/script, then asks CV / VCV / CVVC and alias naming)
moresampler-rs.exe "D:\voicebank"

# Scripted: render VCV romaji and overwrite oto.ini (backup -> oto.ini.bak)
moresampler-rs.exe "D:\voicebank" --type vcv --yes

# Render CVVC hiragana + phonemes, excluding redundant phoneme aliases
moresampler-rs.exe "D:\voicebank" --type cvvc --format hiragana --exclude --yes

# Alias naming choices: 1 Romaji, 2 Hiragana, 3 Katakana,
# 4 Romaji+Hiragana (rmj_hrng), 5 Romaji+Hiragana+Katakana (rmj_hrng+ktnk)
moresampler-rs.exe "D:\voicebank" --type cv --naming 3 --yes
moresampler-rs.exe "D:\voicebank" --type cvvc --naming 5 --yes
moresampler-rs.exe "D:\voicebank" --type vcv --format rmj_hrng --yes
moresampler-rs.exe "D:\voicebank" --type cv --format kunrei --yes

# VCV with hiragana + romaji aliases (style 5), suffix every alias with _v2
moresampler-rs.exe "D:\voicebank" --vcv 5 --suffix _v2 --yes

# Update an existing oto.ini, keeping entries for files no longer present
moresampler-rs.exe --otogen "D:\voicebank" --update --yes

# Effort levels: low = classic base, default = 3 passes + learning,
# high = 7 passes, custom = your own pass count (also via --passes N)
moresampler-rs.exe --otogen "D:\voicebank" --type cvvc --effort low --yes
moresampler-rs.exe --otogen "D:\voicebank" --type cvvc --effort high --yes
moresampler-rs.exe --otogen "D:\voicebank" --type cvvc --effort custom=5 --yes
moresampler-rs.exe --otogen "D:\voicebank" --type cvvc --passes 12 --yes
moresampler-rs.exe --otogen "D:\voicebank" --type cvvc --no-corpus --yes

# Output encoding: utf-8, shift_jis (classic UTAU/CP932) or auto
moresampler-rs.exe --otogen "D:\voicebank" --type vcv --encoding shift_jis --yes
moresampler-rs.exe --otogen "D:\voicebank" --type vcv --encoding auto --yes

# C+V English (ARPAbet) voicebank: detected automatically, or force type c+v.
# Single deterministic pass; only the encoding prompt is asked interactively.
moresampler-rs.exe --otogen "D:\voicebank" --type c+v --yes
moresampler-rs.exe --otogen "D:\voicebank" --yes
```

### Otogen effort levels and read-only learning

Otogen can refine its timing by rendering several candidate passes and scoring
them against the audio and against timing priors learned from existing
OpenUtau voicebanks. The effort is selectable in the interactive menu
(`1` Low / `2` Default / `3` High / `4` Custom) or via `--effort`;
`custom` asks for a pass count (1-64, Enter = 5) or takes it from
`--effort custom=N` / `--passes N`. **C+V English is exempt**: its timing is
deterministic (one pass, no corpus scan, no scoring), so the effort prompt is
skipped and `--effort` / `--passes` / `--corpus` have no effect on it:

- **`low`** — one classic base pass. No corpus scan and no scoring; timing and
  entry layout are identical to the previous otogen behaviour (the only text
  change is the corrected `tso` spelling `つぉ` instead of `つょ`). This pass
  also uses the classic v1.1 F0 track, so `--effort low` (and
  `--effort custom=1` / `--passes 1`) reproduce the classic timing
  byte-for-byte.
- **`default`** — 3 render passes (base, audio-refined, calibrated) plus
  timing priors learned read-only from the OpenUtau `Singers` folder. The best
  scoring pass is written.
- **`high`** — 7 render passes (adds alternative segmentation candidates and
  stronger calibration) with the same read-only priors. The candidate set is a
  superset of `default`, so the selected quality cost is never worse.
- **`custom`** — user-chosen number of render passes (1-64). The pass list is
  a prefix chain: 1/3/7 passes reproduce low/default/high exactly, and each
  extra pass adds another deterministic refinement candidate (segmentation
  window, onset trust lead, offset lead, margin scale, overlap deltas), so the
  selected quality cost is monotonically non-increasing as the count grows.

Learning is strictly read-only: otogen recursively reads `oto.ini` files under
the corpus root (default `Documents\OpenUtau\Singers`, override with
`--corpus DIR` or `MORESAMPLER_OTOGEN_CORPUS`), decodes UTF-8/UTF-16/CP932,
ignores the target bank itself, deduplicates identical banks and never reads
WAVs or writes anything into the corpus. Only aggregate timing statistics
(preutterance, margin, overlap ratio) are used; hard validity constraints and
audio alignment always take precedence. Use `--no-corpus` to disable learning.
The summary reports the effort, selected pass, quality cost and learning
source.

### Output encoding (UTF-8 / Shift_JIS / Auto)

`oto.ini` is text, and classic UTAU voicebanks expect Shift_JIS (CP932) while
OpenUtau prefers UTF-8. Otogen lets you choose the encoding of the generated
`oto.ini` interactively (`1` UTF-8 / `2` Shift_JIS / `3` Auto, Enter = Auto)
or with `--encoding utf-8|shift_jis|auto` (aliases: `utf8`, `sjis`, `cp932`,
`windows-31j`, `1/2/3`):

- **UTF-8** is written without a BOM.
- **Shift_JIS** uses the full Windows-31J (CP932) table, including half-width
  katakana and the NEC/IBM extensions, via a `src/cp932.rs` wrapper around
  `encoding_rs` plus the U+3094 (hiragana vu) IBM-extension mapping — no Windows locale is required. An explicit Shift_JIS
  choice fails with a clear error message (naming the offending character)
  and writes nothing when a line contains characters CP932 cannot represent.
- **Auto** follows, in order: the encoding of an existing `oto.ini` (BOM /
  UTF-8 / CP932 sniffing — so `--update` keeps the original file format),
  then `character.yaml` `text_file_encoding` (utf-8 / shift_jis / sjis /
  cp932 / windows-31j), then the dominant WAV filename script (more than half
  Japanese and CP932-encodable → Shift_JIS), and finally UTF-8. If some line
  still cannot be CP932-encoded, auto falls back to UTF-8 and says so in the
  summary.
- Reading is symmetric: existing `oto.ini` and `index.csv` are decoded as
  UTF-8/UTF-16 (BOM) or CP932 before use, so updating a classic UTAU bank
  works regardless of the Windows locale.

The summary and drag-and-drop message box report the resolved encoding and why
it was chosen.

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
| `_f` | Bypass the `.rsr` analysis cache completely (no read, no write); no audio change (compatible with the original `skip_llsm` flag) |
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
   average and filled across unvoiced gaps, and per-frame periodicity clarity
   (YIN difference minimum, `[0, 1]`) is stored as analysis metadata. Frames
   are evaluated by a `std::thread::scope` pool and stored in frame order;
   `MORESAMPLER_THREADS` overrides the default worker count, clamped 1..=32,
   and results are bit-identical at every thread count. The improved F0
   cleanup (synthesis and multi-pass otogen) uses a 9-frame octave-correction
   median window and bridges up to 6-frame unvoiced dropouts when the pitch
   ratio across the gap stays below 1.15 (classic analysis keeps the 5-frame
   window and 1-2 frame bridging). Otogen decodes and analyzes WAV files in
   parallel with `rayon`; results are collected in wav order, so output is
   bit-identical to sequential analysis and `MORESAMPLER_THREADS` only caps
   the worker pool.
   **`.rsr` cache**: on a cache hit (`<input>.rsr`, `RSR1` header) the YIN
   pass is skipped; the header validates magic, version, sample rate, hop,
   F0 min/max, source file length and mtime, frame count and exact payload
   size, and payload values must be finite and in range. Version 2 covers the
   improved F0 cleanup; caches written by older versions are rejected and
   rebuilt on the next normal render. On a miss the
   analysis is written atomically via a unique hidden
   `.<stem>.<pid>.<seq>.rsr.tmp` file + rename; write/rename failures on
   read-only folders are ignored and rendering continues. `_f` disables both
   reads and writes. Stored fields: F0, smoothed F0 and clarity per frame
   (12 bytes/frame, e.g. 15,292 B for a 9-mora CV sample and 7,024 B for a
   5-mora yoon sample at 44.1 kHz).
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
   blocker + mean removal, 2 ms fade-in / 5 ms fade-out; the tail stays silent.
8. Output length: `floor(length*fs/hop)*hop + 4*hop` samples (`hop = 256` at
   44.1 kHz); active audio ends at `(nfrm_out-1)*hop + 120`, and the remainder
   is silent (matching Moresampler).

## Build & test

```powershell
# Rust (requires Rust MSVC; tested with Rust 1.100.1)
cd rust-resampler
cargo test            # 92 unit tests (parser, FFT, flags, OLA, .rsr cache, wavtool, otogen, effort/learner, CP932 codec, kana sequences, mora/naming tables, extended rows, breath aliases, C+V English stems/alias plans/detection, Arpasing streams/detection/render/numbering, spectral-flux onset, ...)
cargo build --release # target\release\moresampler-rs.exe
.\target\release\moresampler-rs.exe --selftest
# End-to-end probes (Python 3 + the release exe; or --exe PATH)
python tests\probes\run_probes.py
```

The probe suite in `tests/probes/` runs the classic identity check (golden
low-effort SHA-256 + `low`/`custom=1`/`passes 1` byte identity + DSP
determinism), the native wavtool E2E, C+V English E2E, Arpasing E2E (real
Cadlaxa reclist recording names, OREMO-style duplicate numbering, auto-detect,
interactive prompt 5, effort determinism and C+V/Japanese separation), otogen
E2E, and the `.rsr` cache probe.

This repository and release contain only the Rust resampler and its
documentation. Third-party crates are MIT / Apache-2.0 / BSD-3-Clause
compatible; their notices and full license texts are in
[`../THIRD_PARTY_LICENSES.md`](../THIRD_PARTY_LICENSES.md). The optional companion C core (`moresampler-c.exe`) is not
included, and there is no C source or CMake build here.

## Rust source layout

| File | Contents |
|---|---|
| `src/main.rs` | Thin CLI dispatcher: mode routing, LLSM-only C core delegation (`delegate_to_core`), `--help/--version/--selftest`; otogen entry points are `#[cold]` so the resampler hot path stays separate |
| `src/resampler.rs` | Resampler pipeline, `.rsr` cache load/save (validated by source length/mtime and settings, bypassed by `_f`), WAV output, `nul` mode, `--selftest`; never references otogen or scans voicebanks/corpus |
| `src/wavtool.rs` | Native wavtool: argument/envelope parsing (`LAST_NOTE` slot defaults, `@tempo+corr`), `OMRSWT01` chain-call index with atomic updates, cross-process `.omrlock` phrase locking, `temp.bat` last-note detection, parallel note rendering (mixed in note order), presamp-style direct mixing, `R.wav` rests and mono WAV rendering |
| `src/args.rs` | UTAU-style argument parsing, note names (C4, Db4, A#3, F#1...), Hz pitch, pitch-bend decoding (`#n#`, `A+`, `B/`, `-`...) |
| `src/flags.rs` | Flag table compatible with `flag.c` (g, t, Y, e, b, A, P, u, Mt, Mb, Md, Mm, Ms, ME, Mo, Mr, MC, MG, MD, _m, Me, _f, _o, _s, Mp) + OpenUtau `B`/`H` + meta flags `M<n>` |
| `src/config.rs` | Loads `moreconfig.txt` next to the executable (global) and in the voicebank directory |
| `src/otogen.rs` | Native Rust otogen: CV/VCV/CVVC + C+V English + Arpasing, naming, encoding and effort prompts, recursive WAV scan, `index.csv` parsing, timing analysis (RMS envelope, YIN, spectral-flux onset curve), effort levels (`low`/`default`/`high`/`custom`), multi-pass rendering and scoring, C+V deterministic single-pass timing, Arpasing measured unit segmentation (greedy + dynamic-programming refined passes), output encoding (UTF-8/Shift_JIS/auto), `--dry-run` preview, `--report` JSON summary, backup, drag-and-drop message box |
| `src/otogen_english.rs` | C+V English (ARPAbet) stems: recording-shape parser (`C-V-C` takes, `_sil_` splits, vowels, r-colored vowels, diphthongs, blends, breath extras), phonemizer alias plans (`- C`/`C`/`C -`, `_C`, `- V`/`V`/`V -`, `V-` tails, `V C` + compact `ar`/`aen` families) and strong/weak bank detection score |
| `src/otogen_arpasing.rs` | Arpasing (word-based ARPAbet English): ARPAbet token vocabulary, `_`-joined phoneme stream parser (vocal-fry and C+V disambiguation), bank detection score |
| `src/otogen_chinese.rs` | Chinese CVVC (pinyin): syllable/initial/final tables, borrow map, stem parser, VC alias builder and bank detection score |
| `src/otogen_learn.rs` | Read-only OpenUtau `Singers` corpus learner: recursive `oto.ini` reader (UTF-8/UTF-16/CP932), alias classification, per-bank medians, dedupe, aggregate timing priors |
| `src/otogen_mora.rs` | 260-entry Japanese mora table and helpers: hiragana/katakana/romaji/Kunrei conversion, extended glide rows, VCV/CVVC token parsing, separator and pure-kana mora sequence splitting |
| `src/cp932.rs` | Shift_JIS / Windows-31J (CP932) codec: strict encode/decode via `encoding_rs` plus the U+3094 (ゔ, 0x82F5) extension |
| `src/audio.rs` | WAV/AIFF reading and writing, cubic interpolation, sinc resampling |
| `src/dsp.rs` | YIN F0 analysis (classic + improved cleanup) with periodicity clarity, parallel frame loop (`MORESAMPLER_THREADS`, bit-identical at any thread count), `.rsr` cache reader/writer (atomic save), time mapping, TD-PSOLA with per-segment polarity lock and sub-sample pitch marks, formant/gender warp, confidence-gated gain/normalisation |
| `src/effects.rs` | FFT/STFT on `rustfft` plans, biquads, flag effects (`Mt`, `Mo`, `Mr`, `ME`, `Mm`, `Mb`, `MC`, `Md`, `b`, `A`, `Ms`, `MG`, `MD`, `B`, `H`), OLA growl/distortion |
| `tests/probes/` | End-to-end probes (`classic_identity.py`, `wavtool_e2e.py`, `cv_english_e2e.py`, `arpasing_e2e.py`, `chinese_e2e.py`, `otogen_e2e.py`, `rsr_cache_probe.py`) and `run_probes.py` |

## Comparison results

- **Benchmark over 15 real calls** (multiple voicebanks, notes A2–C5, flags
  `g0B0H0P86`/`g0B0H0P0`, release build): output length matches 15/15; mean
  envelope correlation 0.976 (minimum 0.922); mean spectral error 2.42 dB;
  median F0 error 2.8 cents; total runtime 4.7 s.
- **Fixed C core** resampler: output matches the original 32-bit
  `moresampler.exe` almost exactly for the same real F3 call (same 16384
  samples, max sample difference ~0.00018, envelope correlation 1.000; 0.42 s
  with an existing `.llsm` cache, ~2.4 s on the first run).
- **Native Rust wavtool (v1.4)**: `tests/probes/wavtool_e2e.py` verifies
  chain-call phrases with `LAST_NOTE`, chain index storage, multi-note overlap
  and amplitude sums, `temp.bat` last-note detection, `R.wav` rests,
  `@tempo+corr` lengths, envelopes (fade-in/sustain/fade-out), presamp-style
  direct accumulation, 48 kHz stereo 24-bit input conversion, offset
  handling, argument errors, and feeding a resampler render into wavtool;
  unit tests additionally cover the `LAST_NOTE` parameter-slot defaults,
  envelope interpolation, chain index encoding, rests and `temp.bat` parsing
  (quoted, unquoted and Shift_JIS paths).
- **C core wavtool (historical reference)**: verified single-note and
  multi-note chain calls (mixing raw WAV and `.llsm.tmp` data packs),
  `@tempo+corr` length expressions, and presamp-style calls (append mode,
  growing the pack across two calls).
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
  (`_shi`, `-ka`, `a ka`, `a k a`, `_か`), continuous multi-mora sequences with `-`,
  `_` and `/` separators (`ka-ki-ku-ke-ko-ka-N-ka.wav`, `a_a_i_a_u.wav`,
  `ka/ki/ku.wav`, `index.csv` alias `ta/ti/tu`) and **pure kana sequences**
  (`かきくけこ.wav`, `_かきくけこ.wav`, `きゃきゅきょ.wav`, `きょう`,
  `しぇふぁてぃうぉ`, `_ららりらる.wav`, `_りゃりゃりりゃりゅ.wav`),
  hiragana/romaji/phoneme
  styles, `--format` conversion (`si`→し, `し`→shi, `ja`→じゃ, `じゃ`→ja),
  `--exclude`, `--update`, `--suffix`, and cutoff/onset timing checks all pass.
  Alias naming choices 1–5 are verified for CV, VCV and CVVC output (Romaji,
  Hiragana, Katakana, Romaji+Hiragana, Romaji+Hiragana+Katakana), including
  Katakana-only banks and Kunrei-shiki banks; the mora test parses every
  hiragana, katakana and romaji entry in the table. Real banks from the
  OpenUtau `Singers` folder (read-only copies) with kana-run names such as
  `_きこきくけ.wav`, `_ああいあう.wav`, `_あいうえお.wav`, `_ららりらる.wav`,
  `_りゃりゃりりゃりゅ.wav`, `_いきしちに.wav` split into the expected VCV
  sequences (`- ki`, `i ko`, `o ki`, ..., `e -`).
- **Real continuous-bank check**: a temp copy of a 34-file hiragana CVVC
  continuous voicebank was rendered in CVVC mode (`--type cvvc`/piped choices):
  auto-detection reported CVVC, the naming prompt suggested Hiragana when an
  existing hiragana `oto.ini` was present (Hiragana gave 522 entries, Katakana
  522, Romaji+Hiragana 946, all three 1190), repeated moras were preserved
  (`か` ×3 in `ka-ki-ku-ke-ko-ka-N-ka.wav`), and the structure matched a
  known-good CVVC `oto.ini` (`- k`, `か`, `a k`, `き`, ..., `a n`, `ん`,
  `n k`, `a -`; `- a`, `あ`, `a a`, ..., `e -`) — the only byte difference
  from the v1.1 output is the corrected `つぉ` spelling for `tso`. CV and VCV
  selections, cancel (`q` at either prompt, exit 0) and EOF safety (exit 1,
  no write) were also verified on that copy.
- **Otogen effort levels and learning**: `--effort low` (and `custom=1` /
  `--passes 1`) reproduce the classic
  base pass (no corpus scan, no scoring; timing byte-identical to v1.1 apart
  from the corrected `tso` → `つぉ` spelling, verified by SHA-256 comparison of
  the generated `oto.ini` on a 34-file continuous bank); `default` runs 3
  render passes and `high` runs 7 passes with a superset candidate set, so the
  selected quality cost is monotonically non-increasing (`high <= default <=
  base`; measured 3929 base / 2781 default / 2766 high on the same bank).
  `custom N` keeps the prefix property (custom 3 = default, custom 7 = high;
  verified byte-identical) and extra passes only add candidates. The
  interactive menu (`1` Low / `2` Default / `3` High / `4` Custom + pass
  count) is verified through piped stdin, including invalid-input retries,
  `q` cancel (exit 0, no write) and EOF (exit 1, no write) at every prompt.
  Learning reads `oto.ini` files under the OpenUtau `Singers` folder (or
  `--corpus DIR` / `MORESAMPLER_OTOGEN_CORPUS`) strictly read-only, excluding
  the target bank and deduplicating identical banks; `--no-corpus` disables
  it. The resampler path is isolated in `src/resampler.rs` and does not
  reference otogen or scan voicebanks/corpus, so resampler call latency is
  unchanged.
- **Output encoding**: UTF-8 / Shift_JIS / auto are verified end-to-end:
  explicit Shift_JIS writes real CP932 bytes (`か` = `82 A9`, no BOM,
  `oto.ini.bak` keeps the previous file); auto keeps the encoding of an
  existing UTF-8 or Shift_JIS `oto.ini`, follows `character.yaml`
  `text_file_encoding` (quoted or unquoted), picks Shift_JIS from Japanese
  filenames and UTF-8 from non-Japanese ones; explicit Shift_JIS fails with a
  clear error and writes nothing for unencodable text (Korean `가`) while auto
  falls back to UTF-8 and reports it. Round-trip tests cover ASCII, kana,
  kanji, half-width katakana and CP932 alias characters
  (U+00A2/U+FFE0 → `81 91` → U+FFE0).
- **Resampler audio quality (v1.2)**: TD-PSOLA grain windows now use the exact
  Hann COLA half-width for both up and down pitch shifts (downward shifts
  previously left audible gaps/amplitude modulation), pitch marks are locked
  per voiced segment with sub-sample parabolic refinement, the voiced/unvoiced
  grain weights match at joins, loudness normalisation is confidence-gated,
  and note fades use a ~2 ms raised-cosine. A/B over 45 real OpenUtau calls
  rendered from a quiet (whisper-style) voicebank: 37/45 outputs are unchanged
  from v1.1, while the 8 pathological v1.1 outputs with 10–82× gain spikes
  (peaks near clipping, 4000–8600 sample discontinuities) now render at
  consistent level (gain CV 2.44 → 0.70 in the quiet-source group, no
  clipping, no NaN).
- **Resampler analysis cache (v1.3)**: `.rsr` cache-hit renders are
  byte-identical to uncached renders and do not rewrite the cache file;
  corrupt files, mtime-stale files and unwritable cache paths (replaced by a
  directory) are handled gracefully with identical audio output; `_f` skips
  reading and writing the cache. A concurrency unit test runs 4 threads ×
  8 saves and confirms a valid cache with no leftover temp files. Warm render
  medians (real OpenUtau call, A4, `g0B0H0P86`, release build): 9-mora CV
  sample 369.0 → 102.9 ms (min 324.1 → 55.1 ms), 5-mora yoon sample
  275.9 → 67.2 ms (min 242.1 → 56.3 ms); both outputs hash identically to
  v1.2. Output audio is byte-identical to v1.2 on all 16 benchmarked real
  OpenUtau calls (envelope correlation 1.0000 vs v1.2); compared with the C
  reference the metrics are unchanged (envelope correlation 0.974, envelope
  std 1.721 dB, band error 2.204 dB, RMS error 2.629 dB). A clarity-aware
  raw-grain synthesis blend was evaluated and reverted (it lowered envelope
  correlation against the C reference to 0.960); synthesis remains the v1.2
  TD-PSOLA path and clarity is stored only as analysis metadata.
- **Otogen coverage and breath aliases (v1.3)**: the mora table grew from
  212 to 260 entries; a read-only scan over 22 OpenUtau `Singers` banks
  (15,905 oto entries) reports zero missing kana. Extended-row probes map
  `すぁ`→`swa`, `ずぁ`→`zwa`, `つょ`→`tsyo`, `づぃ`→`dzi`, `てぃ`→`ti`,
  `でぃ`→`di`, `とぅ`→`twu`, `どぅ`→`dwu`, `ぬぃ`→`nwi`, `ぶぉ`→`bwo`,
  `むぇ`→`mwe`, `るぁ`→`rwa`; `ti/di` resolve to `てぃ/でぃ` and `dzu` to
  `づ`; Kunrei-bank auto-detection is removed (`--format kunrei` still emits
  Kunrei-shiki when chosen). Breath probes keep `吸う`, clean `_息1.wav` to
  `息1`, render `a息`/`あ息`/`ア息` per script and skip VCV/CVVC expansion.
  Regression on a real bank copy passes `--yes` CV/UTF-8, `--passes 4`,
  `--type auto` VCV prompt and rewrite backup (`.bak`); `--effort low`
  remains byte-identical to classic output (SHA-256 prefix
  `373ed44d738de340`).
- **C+V English (ARPAbet) otogen (v1.3)**: unit tests cover stem parsing,
  alias plans against the public OpenUtau EN C+V reference shapes (stopped
  vs continuous consonants, `_C`/`_Cy`, diphthongs incl. `ea`, standalone
  r-colored vowels, compact `ar`/`aen`/`aem` families, unknown/breath stems)
  and the strong/weak detection score (English banks vs romaji/Japanese
  banks vs sparse banks with a `C+V`/`english` folder hint). The end-to-end
  probe builds a synthetic C+V English bank (takes, extended takes, vowels,
  r-colored vowels, `ea`, blends, `br`, `n`) and verifies 109 required
  aliases, valid timing fields, auto-detection, `--yes` keeping C+V English,
  interactive choice `4` / Enter accepting the detected type, the skipped
  naming and effort prompts, `aliases: ARPAbet` / deterministic timing in the
  summary, `q` cancel and EOF safety, backup of an existing `oto.ini`, and no
  `_2` renames in the output. Japanese banks remain untouched (the `--type`
  spelling set includes `c+v`, `cpv`, `cv+`, `cveng`, `cven`, `cv-english`,
  `c+v-english`, `english-cv`, `4`).
- **Arpasing, spectral-flux timing and F0 cleanup (v1.6)**: the Cadlaxa /
  Kanru Hua word-based Arpasing reclist recordings are parsed as `_`-joined
  ARPAbet streams (`- p1`, `p1 p2`, ..., `pN -`, OREMO base-oto numbering for
  repeated pairs), auto-detected only when long streams clearly dominate (C+V
  blends and Japanese `_`-separated VCV names never parse), and segmented by
  energy dips with dynamic-programming boundaries on refined passes. The
  end-to-end probe `arpasing_e2e.py` uses real reclist recording names,
  verifies the alias multiset and numbering, prompt choice `5` / Enter
  accepting the detected type, `--yes` keeping Arpasing, the effort prompt
  (naming prompt skipped), low = custom=1 byte identity, high-effort
  determinism, and that C+V English and Japanese banks are never detected as
  Arpasing. A 5 ms spectral-flux onset curve (512-point radix-2 FFT, 32 log
  bands) refines the vowel/energy onset for every multi-pass bank type, is
  the C+V take onset/release-burst anchor, and seeds Arpasing unvoiced
  segments; it is computed identically for classic and improved YIN so C+V
  output stays byte-identical across effort levels. The improved resampler F0
  path widens octave correction to a 9-frame median and bridges 5-6 frame
  unvoiced dropouts (pitch ratio < 1.15); the analysis cache version is bumped
  to 2 so older `.rsr` files are rebuilt once. Classic identity is unchanged
  (`--effort low` / `--passes 1` SHA-256 prefix `373ed44d738de340`), and the
  resampler stays byte-identical across thread counts and against v1.4 on the
  thread-identity probe.
- **Tests**: `cargo test` 86/86 pass; `--selftest` passes; the 33-flag probe
  against the C core reports 31/31 flag cases OK; native otogen end-to-end
  checks cover CV/VCV/CVVC/C+V English rendering, multi-mora sequence
  parsing/timing (separator and pure-kana forms), bank-type and script
  auto-detection, alias naming choices 1–5, Katakana and Kunrei detection,
  the encoding and effort prompts, C+V prompt skipping, output encoding
  behaviour, prompt selection through piped stdin, cancel/EOF safety,
  recursive WAV scanning, `index.csv` aliases, unrelated-file skipping,
  `oto.ini.bak` backup, `--update`/`--suffix`, corrupt/missing entry handling,
  and the no-companion-core error path for LLSM data-pack synthesis. Native
  wavtool is covered by its own `wavtool_e2e.py` probe.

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
- `Y`, `u`, `_o`, and `_f` do not change the audio; `_f` only bypasses the
  `.rsr` analysis cache (no read, no write).
- The Rust resampler does not read or write `.llsm.tmp` / `.llsm` / `desc.mrq`
  caches. It keeps its own `RSR1` `.rsr` sidecar next to each input WAV
  (F0 analysis only; not an LLSM spectral data pack). Native wavtool works
  directly on the rendered PCM WAV (no data-pack cache; analysis happens on
  the WAV directly), and overlaps are mixed additively rather than with the C
  core's spectral crossfade.
- The `nul` resampler mode writes no file (analysis only).
- Native Rust otogen is a lightweight analyzer (RMS envelope + YIN voiced
  onset + spectral-flux onset curve) and expands Japanese mora aliases from
  filename stems / `index.csv`. It does not reproduce the original C core's
  HSMM/G2P forced alignment, so timing values are estimates (continuous
  recordings are split by uniform beats snapped to RMS dips); other
  non-Japanese aliases receive base entries only. C+V English banks are
  rendered with their phonemizer alias shapes (`- C`/`C`/`C -`, `_C`,
  `- V`/`V`/`V -`, `V-`, `V C`, compact `ar`/`aen` families) and
  deterministic category-proportion timing estimated from the measured
  envelope, voiced onset, spectral-flux peak and final-consonant position;
  the optional `oo`/`ux` extras from the reference bank are not emitted, and
  effort levels / corpus learning do not apply. Arpasing (word-based ARPAbet
  English) banks are rendered with `- p1`, `p1 p2`, ..., `pN -` aliases,
  OREMO-style duplicate numbering and audio-measured unit boundaries (uniform
  grid snapped to energy dips, dynamic-programming boundaries on refined
  passes); they ignore corpus learning and use the effort level only for the
  number of refinement passes. Auto-detection is heuristic and only suggests
  the bank type/script; the user still selects CV, VCV, CVVC, C+V English or
  Arpasing before anything is written (or passes `--yes` / `--type`).
- LLSM data-pack synthesis still requires an optional separately supplied
  `moresampler-c.exe`; resampler, native wavtool, otogen, and diagnostics do
  not.
- No C/C++ source or binary component is included in this repository; the
  crate is pure Rust.
