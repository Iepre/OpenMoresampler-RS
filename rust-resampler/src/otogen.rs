//! Native Rust otogen: automatic `oto.ini` generation for voicebank folders.
//!
//! Drop a voicebank folder onto `moresampler-rs.exe` (or pass the folder as the
//! first argument) to generate `oto.ini` in that folder. The scanner walks the
//! folder recursively for `.wav` files, reads `index.csv` when present, and
//! silently skips unrelated or unreadable files.
//!
//! Otogen auto-detects the likely bank type (CV / VCV / CVVC / C+V English)
//! and alias script from the WAV names, `index.csv`, existing `oto.ini` and
//! folder name, shows that suggestion, and always asks the user to choose the
//! type before rendering. The timing analysis is self-contained (RMS envelope
//! + YIN voiced onset from the core DSP) so no companion C core is required.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use crate::audio::read_audio;
use crate::otogen_english::{CvKind, CvSlot};
use crate::otogen_learn::{self, CorpusPriors, PriorCat};
use crate::otogen_mora::{
    parse_mora, parse_mora_sequence, parse_vcv_alias, vowel_text, Mora, Script, VcvAlias, VOWELS,
};

pub const OTOGEN_USAGE: &str = "\
moresampler-rs otogen - native Rust automatic oto.ini generator

Usage:
  moresampler-rs.exe <voicebank_dir> [options]
  moresampler-rs.exe --otogen <voicebank_dir> [options]
  moresampler-rs.exe otogen <voicebank_dir> [options]

Drag-and-drop:
  Drop a folder containing .wav files (and optionally index.csv) onto
  moresampler-rs.exe. When asked, choose CV, VCV, CVVC, C+V English, Arpasing
  or Chinese CVVC and otogen renders the oto.ini for that voicebank type. The
  folder is scanned
  recursively, unrelated files are ignored, and an existing oto.ini is
  backed up to oto.ini.bak first.

Oto types:
  CV    one alias per sample from index.csv / filename stems (e.g. ka, a);
        a multi-mora recording becomes one entry per mora
  VCV   CV aliases plus VCV aliases: \"- ka\", \"a ka\", ..., \"n ka\"
        (dedicated VCV files such as _ka, -ka or index aliases like
        \"a ka\" / \"a k a\" are normalized to the selected style instead of
        being expanded)
  CVVC  CVVC alias set: \"k a\", \"ka\", \"a\", \"- k\", \"a -\", ...;
        multi-mora recordings also get VC/VV transitions and \"- k\" / \"a -\"
  C+V   C+V English (ARPAbet) banks used by the OpenUtau \"EN C+V\"
        phonemizer. Recordings are recognized by shape: consonant takes
        (b-ax-b, extended b_ax_b_sil_b_iy_b), vowels (aa, eh, a e i o u,
        air, ...), diphthongs (ay, ow, ea, ...), blends (aa-r, ae-n,
        ae-ng, ...) and breath (br). Aliases are the exact lookup shapes
        \"- C\" / \"C\" / \"C -\", \"_C\" for continuous consonants,
        \"- V\" / \"V\" / \"V -\", diphthong tails \"ay-\", blends \"aa r\"
        and compact vowels (\"ar\", \"ir\", \"aen\", \"aem\", ...).
        Timing is deterministic (single pass, no corpus learning), so
        the naming and effort questions are skipped; only the encoding is
        asked. Duplicate aliases are dropped, never renamed.
  ARPASING  word-based ARPAbet English (Arpasing) banks used by the
        OpenUtau \"EN Arpasing\" phonemizer: continuous phoneme streams
        joined by \"_\" (aa_aa_iy_aa_er_aa, p_aa_r_k_d_aa_r_y_aa_..., the
        Cadlaxa / Kanru Hua word-based reclists). Each recording p1..pN
        contributes \"- p1\", \"p1 p2\", \"p2 p3\", ..., \"pN -\"; repeated
        alias names are numbered like the OREMO base oto (aa r, aa r1,
        aa r2, ...). The recording is segmented by measured energy dips
        (dynamic-programming boundary placement on the refined passes),
        so the timings adapt to the actual audio instead of the fixed
        recording grid. Corpus learning stays off; the effort level
        selects the number of refinement passes.
  CHINESE  Chinese CVVC (pinyin) banks: `_`-joined pinyin syllable chains
        such as _ba_pa_ma_fa_da_ta_na_la.wav, colour files
        _a_IN_a_OUT_a_L_R.wav, release files _pa_R_ta_R_ka_R_qi_R.wav and
        _br_ap_sp.wav. Recordings yield pinyin aliases (ba, pa, ma), VC
        aliases (a p, an t, ...), colour aliases (- a, a B, a H, a L, a R,
        a br, a ap, a sp), release aliases (- p, - t, ...) and extras
        (br, BR, ap, AP, sp, SP, - R, - br, - ap, - sp). Timing is
        deterministic single-pass (audio-measured anchors, no corpus
        learning), so the naming and effort questions are skipped.
  Multi-mora recordings separated by \"-\", \"_\" or \"/\" (for example
  ka-ki-ku-ke-ko-ka-N-ka.wav, a_a_i_a_u.wav, ka/ki/ku.wav) are split into
  moras and segmented across the audio. Pure kana names are also split
  automatically by longest valid mora: かきくけこ / _かきくけこ / カキクケコ
  become ka/ki/ku/ke/ko (yoon stays one mora, so きょう = きょ + う).
  Leading separators before a single mora (_ka, -ka, _か) are treated as
  dedicated VCV entries.
  Interactive mode always shows the auto-detected bank type and script
  suggestion, then asks CV / VCV / CVVC / C+V English / Arpasing / Chinese
  CVVC, how aliases should be named (Japanese banks), the output encoding
  (UTF-8 / Shift_JIS / Auto) and the effort level (Low / Default / High /
  Custom, with 1-64 render passes for Custom; Japanese and Arpasing banks)
  before rendering. Use --type (or the compatible --vcv / --cvvc flags),
  --format / --naming, --encoding and --effort / --passes to skip the
  questions; --yes uses CV, auto encoding and Default effort, except that an
  auto-detected English ARPAbet or Chinese CVVC bank keeps its own type.
  Enter accepts the suggestion; q cancels (exit code 0) and closing stdin
  (EOF) cancels with an error (exit code 1) in both cases without changing
  oto.ini.

Options:
  --type cv|vcv|cvvc|c+v|arpasing|chinese|auto
                            render CV, VCV, CVVC, C+V English, Arpasing or
                            Chinese CVVC oto.ini without asking; c+v is also
                            accepted as cpv, cv+, cveng, cven, english-cv or
                            4, arpasing as arpabet, arp, en-arpasing or 5,
                            chinese as cn, zh, pinyin, cvvc-chinese or 6;
                            auto detects the bank type and still asks
  --format auto|romaji|hiragana|katakana|kunrei|english|1|2|3|
           romaji_hiragana|romaji_hiragana_katakana|all
                            alias naming and default VCV/CVVC style; auto
                            (default) detects the bank script from index.csv,
                            filenames and existing oto.ini; single-script
                            formats convert single-token aliases (e.g. ka ->
                            か / カ, か -> ka / カ); combined formats emit
                            every listed spelling for each sound
                            (romaji_hiragana = ka + か, all = ka + か + カ);
                            kunrei uses Kunrei-shiki romaji (si, ti, tu, hu,
                            sya, tya, ...); romaji uses Hepburn plus the
                            extended-row spellings from the mora table (ti =
                            てぃ, di = でぃ, tu = てぅ, si = すぃ, dzu = づ);
                            english keeps non-Japanese aliases as-is and
                            defaults CVVC to phonemes only; legacy 1/2/3 mean
                            hiragana / romaji / english
  --naming 1|2|3|4|5|auto   otogen alias naming choice (same numbers as the
                            interactive prompt): 1 Romaji, 2 Hiragana,
                            3 Katakana, 4 Romaji+Hiragana,
                            5 Romaji+Hiragana+Katakana; also accepts romaji,
                            hiragana, katakana, rmj+hrng, rmj_hrng+ktnk
  --encoding auto|utf-8|shift_jis
                            output encoding of oto.ini (default: auto; asked
                            interactively when omitted); also accepts
                            utf8, sjis, cp932, windows-31j and 1/2/3
                            utf-8      UTF-8 without BOM
                            shift_jis  Shift_JIS / CP932 (classic UTAU)
                            auto       keep existing oto.ini encoding when
                                       detectable, else character.yaml
                                       text_file_encoding, else the dominant
                                       WAV filename script (Japanese ->
                                       Shift_JIS), else UTF-8; falls back to
                                       UTF-8 if a line cannot be CP932-encoded
  --yes, -y                 do not ask questions; use CV, auto encoding and
                            Default effort (safe defaults)
  --overwrite | --update    replace oto.ini (default) or keep unrelated entries
  --vcv [1..15] | --no-vcv  VCV aliases and style:
                            1 Hiragana, 2 Romaji, 3 Phonemes, 4 Phonemes+Romaji,
                            5 Hiragana+Romaji, 6 Hiragana+Phonemes, 7 All,
                            8 Katakana, 9 Katakana+Phonemes,
                            10 Hiragana+Katakana, 11 Hiragana+Katakana+Phonemes,
                            12 Romaji+Hiragana+Katakana,
                            13 Romaji+Hiragana+Katakana+Phonemes,
                            14 Romaji+Katakana, 15 Romaji+Katakana+Phonemes
  --cvvc [1..8] | --no-cvvc CVVC aliases and style:
                            1 Phonemes, 2 Phonemes+Romaji,
                            3 Phonemes+Hiragana, 4 All (Hiragana+Romaji+Phonemes),
                            5 Phonemes+Katakana, 6 Hiragana+Katakana+Phonemes,
                            7 Romaji+Hiragana+Katakana+Phonemes,
                            8 Romaji+Katakana+Phonemes
  --vcv-alias N | --cvvc-alias N
  --exclude | --no-exclude  omit phoneme aliases when romaji/hiragana/katakana
                            aliases exist
  --rename | --no-rename    duplicate base aliases are always made unique
  --suffix TEXT             suffix appended to every generated alias
  --effort low|default|high|custom
                            otogen effort level (default: default; asked
                            interactively when omitted; not used for C+V
                            English, which is always a single deterministic
                            pass)
                            low     single base pass; identical to the classic
                                    deterministic timing (no corpus learning)
                            default 3 render passes + extra audio features
                                    + read-only OpenUtau Singers timing priors
                            high    7 render passes + wider search, improved
                                    sequence boundary snapping and per-entry
                                    audio alignment polish; best pass wins
                            custom  user-chosen number of render passes (1-64);
                                    also accepts --effort custom=N / custom:N
  --passes N                number of render passes for custom effort (1-64);
                            implies --effort custom when --effort is omitted
  --corpus DIR              read-only oto.ini corpus root (default:
                            Documents\\OpenUtau\\Singers, or the
                            MORESAMPLER_OTOGEN_CORPUS environment variable)
  --no-corpus               disable corpus learning (default/high still run
                            their audio-only refinement passes)
  --dry-run                 render and validate everything (prompts, effort,
                            encoding checks) but do not write oto.ini and
                            do not touch oto.ini.bak
  --report PATH             write a JSON summary of the run to PATH,
                            including every generated entry with its timing
                            (alias, file, offset, consonant, cutoff,
                            preutterance, overlap); '-' prints to stdout.
                            Combine with --dry-run for a write-free preview
  --help, -h                show this help

index.csv format:
  One entry per line: wav_filename,alias[,alias2...]
  Lines starting with # or // and blank lines are ignored. Missing or invalid
  entries are skipped. Relative wav paths (including subfolders) are allowed.
";

pub const CUSTOM_PASSES_MIN: usize = 1;
pub const CUSTOM_PASSES_MAX: usize = 64;
const DEFAULT_CUSTOM_PASSES: usize = 5;

/// How much work otogen spends refining timing and whether read-only corpus
/// priors from OpenUtau's Singers folder are used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effort {
    /// One deterministic base render pass; byte-identical to v1.1 timing.
    Low,
    /// 3 render passes: base, audio-refined, corpus-calibrated.
    Default,
    /// 7 render passes: default candidates plus wide-clamp search, improved
    /// sequence boundary snapping and a per-entry audio alignment polish.
    High,
    /// User-chosen number of render passes (`1..=64`). Prefixes 1/3/7 match
    /// low/default/high; counts > 7 run additional deterministic refinement
    /// passes and keep the lowest-cost result.
    Custom(usize),
}

impl Effort {
    pub fn label(self) -> &'static str {
        match self {
            Effort::Low => "low",
            Effort::Default => "default",
            Effort::High => "high",
            Effort::Custom(_) => "custom",
        }
    }

    pub fn passes(self) -> usize {
        match self {
            Effort::Low => 1,
            Effort::Default => 3,
            Effort::High => 7,
            Effort::Custom(n) => n.clamp(CUSTOM_PASSES_MIN, CUSTOM_PASSES_MAX),
        }
    }

    pub fn uses_learning(self) -> bool {
        !matches!(self, Effort::Low) && self.passes() > 1
    }

    pub fn parse_pass_count(s: &str) -> Result<usize, String> {
        let trimmed = s.trim();
        let n = trimmed.parse::<usize>().map_err(|_| {
            format!(
                "invalid render pass count '{}' (expected integer {}-{})",
                s, CUSTOM_PASSES_MIN, CUSTOM_PASSES_MAX
            )
        })?;
        if !(CUSTOM_PASSES_MIN..=CUSTOM_PASSES_MAX).contains(&n) {
            return Err(format!(
                "render pass count {} is out of range (expected {}-{})",
                n, CUSTOM_PASSES_MIN, CUSTOM_PASSES_MAX
            ));
        }
        Ok(n)
    }

    pub fn parse(s: &str) -> Result<Self, String> {
        let lower = s.trim().to_ascii_lowercase();
        match lower.as_str() {
            "low" => Ok(Effort::Low),
            "default" => Ok(Effort::Default),
            "high" => Ok(Effort::High),
            _ => {
                if let Some(rest) = lower
                    .strip_prefix("custom=")
                    .or_else(|| lower.strip_prefix("custom:"))
                    .or_else(|| lower.strip_prefix("custom "))
                {
                    let n = Self::parse_pass_count(rest)?;
                    return Ok(Effort::Custom(n));
                }
                Err(format!(
                    "invalid effort level '{}' (expected low, default, high, custom, or custom=N)",
                    s
                ))
            }
        }
    }
}

/// On-disk text encoding for `oto.ini`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextEncoding {
    Utf8,
    ShiftJis,
}

impl TextEncoding {
    pub fn label(self) -> &'static str {
        match self {
            TextEncoding::Utf8 => "UTF-8",
            TextEncoding::ShiftJis => "Shift_JIS",
        }
    }
}

/// Output encoding selection: explicit UTF-8 / Shift_JIS, or automatic.
/// Auto follows the existing `oto.ini` when its encoding is detectable, then
/// `character.yaml` (`text_file_encoding`), then the dominant WAV filename
/// script, and finally defaults to UTF-8.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EncodingMode {
    Auto,
    Utf8,
    ShiftJis,
}

impl EncodingMode {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" | "3" => Ok(EncodingMode::Auto),
            "utf-8" | "utf8" | "utf_8" | "1" => Ok(EncodingMode::Utf8),
            "shift_jis" | "shift-jis" | "shiftjis" | "sjis" | "cp932" | "windows-31j" | "2" => {
                Ok(EncodingMode::ShiftJis)
            }
            _ => Err(format!(
                "invalid output encoding '{}' (expected auto, utf-8 or shift_jis)",
                s
            )),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OtoType {
    Cv,
    Vcv,
    Cvvc,
    VcvCvvc,
    /// C+V English (ARPAbet) bank: one alias per phoneme with
    /// `- C` / `C` / `C -` and `- V` / `V` / `V -` shapes.
    CvEnglish,
    /// Word-based Arpasing (ARPAbet English) bank: continuous phoneme
    /// streams joined by `_` (`aa_aa_iy_aa_er_aa`, `p_aa_r_k_d_aa_...`)
    /// with `- p1`, `p1 p2`, ..., `pN -` aliases.
    Arpasing,
    /// Chinese CVVC (pinyin) bank: `_`-joined pinyin syllable chains
    /// (`_ba_pa_ma_fa_da_ta_na_la.wav`) with `pinyin` and `final initial`
    /// aliases plus `IN`/`OUT`/`L`/`R` vowel-colour files.
    ChineseCvvc,
}

impl OtoType {
    pub fn label(self) -> &'static str {
        match self {
            OtoType::Cv => "CV",
            OtoType::Vcv => "VCV",
            OtoType::Cvvc => "CVVC",
            OtoType::VcvCvvc => "VCV+CVVC",
            OtoType::CvEnglish => "C+V English",
            OtoType::Arpasing => "ARPAbet English (Arpasing)",
            OtoType::ChineseCvvc => "Chinese CVVC",
        }
    }

    /// Both English ARPAbet recording styles: deterministic single-pass
    /// timing, ARPAbet aliases, no corpus learning, no Japanese naming.
    pub fn is_arpabet(self) -> bool {
        matches!(self, OtoType::CvEnglish | OtoType::Arpasing)
    }

    /// Chinese CVVC banks always use romaji pinyin aliases, so the Japanese
    /// alias-naming prompt does not apply.
    pub fn is_chinese(self) -> bool {
        matches!(self, OtoType::ChineseCvvc)
    }
}

const VCV_STYLE_MAX: u8 = 15;
const CVVC_STYLE_MAX: u8 = 8;

/// Alias naming mode. Interactive otogen asks the user to pick 1..5; the same
/// modes are available non-interactively through `--format` / `--naming`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Naming {
    Romaji,
    /// Kunrei-shiki romaji (`si`, `ti`, `tu`, `hu`, `zi`, `sya`, `tya`, ...).
    Kunrei,
    /// Classic `--format english`: non-Japanese aliases are kept as-is and
    /// CVVC defaults to phonemes only.
    English,
    Hiragana,
    Katakana,
    RomajiHiragana,
    RomajiHiraganaKatakana,
}

impl Naming {
    pub fn label(self) -> &'static str {
        match self {
            Naming::Romaji => "Romaji",
            Naming::Kunrei => "Kunrei Romaji",
            Naming::English => "English",
            Naming::Hiragana => "Hiragana",
            Naming::Katakana => "Katakana",
            Naming::RomajiHiragana => "Romaji + Hiragana",
            Naming::RomajiHiraganaKatakana => "Romaji + Hiragana + Katakana",
        }
    }

    fn canonical_format(self) -> &'static str {
        match self {
            Naming::Romaji => "romaji",
            Naming::Kunrei => "kunrei",
            Naming::English => "english",
            Naming::Hiragana => "hiragana",
            Naming::Katakana => "katakana",
            Naming::RomajiHiragana => "romaji_hiragana",
            Naming::RomajiHiraganaKatakana => "romaji_hiragana_katakana",
        }
    }

    /// Parse any `--format` spelling (`None` means auto-detect).
    pub fn from_format(format: &str) -> Option<Self> {
        match format.trim().to_ascii_lowercase().as_str() {
            "hiragana" | "1" => Some(Naming::Hiragana),
            "romaji" | "2" => Some(Naming::Romaji),
            "english" | "3" => Some(Naming::English),
            "katakana" | "kata" => Some(Naming::Katakana),
            "kunrei" | "kunrei-shiki" | "kunreishiki" | "koon" => Some(Naming::Kunrei),
            "romaji_hiragana" | "romaji+hiragana" | "romaji-hiragana"
            | "rmj_hrng" | "rmj+hrng" => Some(Naming::RomajiHiragana),
            "romaji_hiragana_katakana" | "romaji+hiragana+katakana"
            | "romaji-hiragana-katakana" | "rmj_hrng+ktnk" | "rmj+hrng+ktnk"
            | "rmj_hrng_ktnk" | "all" => Some(Naming::RomajiHiraganaKatakana),
            _ => None,
        }
    }

    /// Parse a `--naming` value (1..5 like the interactive prompt, or a name).
    /// `Ok(None)` means reset to auto-detect.
    pub fn from_naming_option(value: &str) -> Result<Option<Self>, String> {
        match value.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(None),
            "1" | "romaji" | "romanji" => Ok(Some(Naming::Romaji)),
            "2" | "hiragana" | "hiranaga" => Ok(Some(Naming::Hiragana)),
            "3" | "katakana" | "katanaka" => Ok(Some(Naming::Katakana)),
            "4" | "rmj+hrng" | "rmj_hrng" | "romaji+hiragana" | "romaji_hiragana" => {
                Ok(Some(Naming::RomajiHiragana))
            }
            "5" | "rmj_hrng+ktnk" | "rmj+hrng+ktnk" | "romaji+hiragana+katakana"
            | "romaji_hiragana_katakana" | "all" => {
                Ok(Some(Naming::RomajiHiraganaKatakana))
            }
            "kunrei" | "koon" => Ok(Some(Naming::Kunrei)),
            _ => Err(format!(
                "invalid alias naming option '{}' (expected 1..5: 1 Romaji, 2 Hiragana, 3 Katakana, 4 Romaji+Hiragana, 5 Romaji+Hiragana+Katakana, or auto)",
                value
            )),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Options {
    pub dir: PathBuf,
    pub format: String,
    pub update: bool,
    pub explicit_type: Option<OtoType>,
    pub vcv_flag: Option<bool>,
    pub cvvc_flag: Option<bool>,
    pub vcv_alias: Option<u8>,
    pub cvvc_alias: Option<u8>,
    pub exclude: bool,
    pub rename: bool,
    pub suffix: String,
    pub yes: bool,
    pub effort: Effort,
    /// True when `--effort` or `--passes` was explicitly supplied on the CLI.
    pub explicit_effort: bool,
    /// True when `--effort custom` was given without a pass count yet.
    pub custom_passes_pending: bool,
    /// Output encoding of `oto.ini` (`Auto` follows existing oto.ini,
    /// character.yaml, filenames, then UTF-8).
    pub encoding: EncodingMode,
    /// True when `--encoding` was explicitly supplied on the CLI.
    pub explicit_encoding: bool,
    pub use_corpus: bool,
    /// Explicit read-only corpus root; `None` discovers the OpenUtau Singers
    /// folder (or `MORESAMPLER_OTOGEN_CORPUS`). Used by tests and `--corpus`.
    pub corpus_dir: Option<PathBuf>,
    /// `--dry-run`: render and validate as usual but never write `oto.ini`
    /// (and never touch `oto.ini.bak`).
    pub dry_run: bool,
    /// `--report PATH`: write a JSON summary of the generated entries to
    /// `PATH` (`-` prints to stdout). Works with and without `--dry-run`;
    /// `--dry-run --report -` gives a pure preview without any writes.
    pub report: Option<PathBuf>,
}

impl Options {
    fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            format: "auto".to_string(),
            update: false,
            explicit_type: None,
            vcv_flag: None,
            cvvc_flag: None,
            vcv_alias: None,
            cvvc_alias: None,
            exclude: false,
            rename: false,
            suffix: String::new(),
            yes: false,
            effort: Effort::Default,
            explicit_effort: false,
            custom_passes_pending: false,
            encoding: EncodingMode::Auto,
            explicit_encoding: false,
            use_corpus: true,
            corpus_dir: None,
            dry_run: false,
            report: None,
        }
    }

    /// Deterministic test options: classic low effort, no corpus scan, and
    /// explicit UTF-8 output (auto encoding is exercised separately).
    #[cfg(test)]
    fn new_test(dir: PathBuf) -> Self {
        let mut o = Self::new(dir);
        o.effort = Effort::Low;
        o.use_corpus = false;
        o.encoding = EncodingMode::Utf8;
        o.explicit_encoding = true;
        o
    }

    /// Oto type selected explicitly on the command line, if any.
    fn explicit_kind(&self) -> Option<OtoType> {
        if let Some(t) = self.explicit_type {
            return Some(t);
        }
        // Legacy flags: --vcv selects VCV, --cvvc selects CVVC and using both
        // generates both alias sets. --no-vcv / --no-cvvc alone mean CV.
        match (self.vcv_flag, self.cvvc_flag) {
            (Some(true), Some(true)) => Some(OtoType::VcvCvvc),
            (Some(true), _) => Some(OtoType::Vcv),
            (_, Some(true)) => Some(OtoType::Cvvc),
            (Some(false), _) | (_, Some(false)) => Some(OtoType::Cv),
            (None, None) => None,
        }
    }
}

#[derive(Debug)]
pub enum Parsed {
    Help,
    Run(Options),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Timing {
    offset: u32,
    consonant: u32,
    cutoff: u32,
    preutterance: u32,
    overlap: u32,
}

#[derive(Debug)]
pub struct Summary {
    pub oto_path: PathBuf,
    pub backup: Option<PathBuf>,
    pub oto_type: OtoType,
    /// Resolved alias naming label (e.g. `Hiragana`, `Romaji + Hiragana`).
    pub naming: &'static str,
    pub wav_found: usize,
    pub entries: usize,
    pub skipped: Vec<String>,
    pub index_entries: usize,
    pub effort: Effort,
    /// Resolved on-disk encoding label (`UTF-8` or `Shift_JIS`).
    pub encoding: &'static str,
    /// Why this encoding was chosen (explicit or auto-detection source).
    pub encoding_source: String,
    /// Number of render passes actually executed (`1`, `3`, `7` or custom `N`).
    pub passes: usize,
    /// 1-based index of the pass whose candidate was selected.
    pub selected_pass: usize,
    /// Selected candidate's quality cost (lower is better; `None` for low).
    pub quality: Option<f64>,
    /// Base pass candidate's quality cost under the same scoring (default/high).
    pub base_quality: Option<f64>,
    #[allow(dead_code)]
    pub corpus_banks: usize,
    #[allow(dead_code)]
    pub corpus_entries: usize,
    #[allow(dead_code)]
    pub corpus_used: bool,
    pub learning: String,
    /// True when `--dry-run` suppressed the `oto.ini` write.
    pub dry_run: bool,
    /// Generated entries (alias, file, timing) for `--report`.
    pub entry_rows: Vec<(String, String, Timing)>,

}

#[derive(Clone, Debug)]
struct WavInfo {
    path: PathBuf,
    filename: String,
    key: String,
    base_lower: String,
}

#[derive(Clone, Debug)]
struct Candidate {
    wav_index: usize,
    alias_raw: String,
    from_index: bool,
}

#[derive(Clone, Debug)]
struct CandCtx {
    wav_index: usize,
    alias_raw: String,
    mora: Option<Mora>,
    /// Present when the alias already names a specific VCV transition
    /// (`a ka`, `- か`, `n ka`, `a_ka`, `-ka`, `a k a`, ...).
    vcv: Option<VcvAlias>,
    /// Present when the alias is a hyphen-separated multi-mora recording
    /// string (`ka-ki-ku-ke-ko-ka-N-ka`, `a-a-i-a-u-a-e`, `か-き-く`, ...).
    seq: Option<Vec<Mora>>,
    from_index: bool,
}

/// Which timing family produced an entry. Used only by the effort-level
/// candidate scorer to know which audio relation the timing is supposed to
/// satisfy (e.g. `offset + preutterance` should land on the vowel onset for
/// base CV timing, while `offset + 5 ms` anchors a vowel-only alias).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TimingRole {
    Base,
    Vowel,
    Onset,
    SeqMora,
    SeqVcv,
    SeqOnset,
    SeqTransition,
    SeqTrailing,
}

#[derive(Clone, Debug)]
struct EntrySpec {
    wav_index: usize,
    alias: String,
    timing: Timing,
    /// Ownership priority for generated shared aliases: 2 = standalone vowel
    /// from a vowel-only recording, 1 = vowel alias from a CV recording,
    /// 0 = ordinary generated alias (first candidate wins).
    priority: u8,
    role: TimingRole,
}

struct GenSink {
    specs: Vec<EntrySpec>,
    gen_owner: HashMap<String, usize>,
    used_base: HashSet<String>,
    suffix: String,
}

impl GenSink {
    fn push(
        &mut self,
        wav_index: usize,
        alias_raw: &str,
        timing: Timing,
        priority: u8,
        role: TimingRole,
    ) {
        let normalized = normalize_alias(alias_raw, "sample");
        let alias = format_alias_value(&normalized, &self.suffix);
        if self.used_base.contains(&alias) {
            return;
        }
        if let Some(&idx) = self.gen_owner.get(&alias) {
            if priority > self.specs[idx].priority {
                self.specs[idx] = EntrySpec {
                    wav_index,
                    alias,
                    timing,
                    priority,
                    role,
                };
            }
            return;
        }
        let idx = self.specs.len();
        self.specs.push(EntrySpec {
            wav_index,
            alias: alias.clone(),
            timing,
            priority,
            role,
        });
        self.gen_owner.insert(alias, idx);
    }

    /// Sequence recordings (continuous multi-mora WAVs) must keep every
    /// occurrence of a repeated alias (e.g. the same `か` mora appearing three
    /// times in `ka-ki-ku-ke-ko-ka-N-ka.wav`). Duplicate aliases in oto.ini
    /// are valid and are selected by offset, so they bypass shared-alias
    /// ownership/deduplication.
    fn push_seq(&mut self, wav_index: usize, alias_raw: &str, timing: Timing, role: TimingRole) {
        let normalized = normalize_alias(alias_raw, "sample");
        let alias = format_alias_value(&normalized, &self.suffix);
        // In combined VCV+CVVC mode both sequence emitters produce the same
        // trailing release alias; skip an exact duplicate (same WAV, alias and
        // timing) while keeping repeated moras that have different timings.
        if self.specs.iter().any(|s| {
            s.wav_index == wav_index && s.alias == alias && s.timing == timing && s.role == role
        }) {
            return;
        }
        self.specs.push(EntrySpec {
            wav_index,
            alias,
            timing,
            priority: 1,
            role,
        });
    }
}

fn format_alias_value(a: &str, suffix: &str) -> String {
    let mut s = a.trim().to_string();
    if !suffix.is_empty() && !s.ends_with(suffix) {
        s.push_str(suffix);
    }
    s
}

fn parse_bool_choice(a: &str) -> Result<u8, String> {
    parse_alias_choice(a, VCV_STYLE_MAX)
}

fn parse_alias_choice(a: &str, max: u8) -> Result<u8, String> {
    let n: u8 = a
        .parse()
        .map_err(|_| format!("invalid alias option '{}'", a))?;
    if (1..=max).contains(&n) {
        Ok(n)
    } else {
        Err(format!(
            "alias option must be between 1 and {}, got '{}'",
            max, a
        ))
    }
}

fn parse_type_choice(a: &str) -> Result<OtoType, String> {
    match a.trim().to_ascii_lowercase().as_str() {
        "cv" | "1" => Ok(OtoType::Cv),
        "vcv" | "2" => Ok(OtoType::Vcv),
        "cvvc" | "3" => Ok(OtoType::Cvvc),
        "c+v" | "cpv" | "cv+" | "cveng" | "cven" | "cv-english" | "c+v-english" | "english-cv"
        | "4" => Ok(OtoType::CvEnglish),
        "arpasing" | "arpabet" | "arpabet-sing" | "en-arpasing" | "en-arpabet" | "arp"
        | "arpasing-english" | "english-arpasing" | "5" => Ok(OtoType::Arpasing),
        "chinese" | "chinese-cvvc" | "cvvc-chinese" | "cn-cvvc" | "cvvc-cn" | "cn" | "zh"
        | "zh-cvvc" | "pinyin" | "6" => Ok(OtoType::ChineseCvvc),
        _ => Err(format!(
            "invalid oto type '{}' (expected cv, vcv, cvvc, c+v, arpasing, chinese or auto)",
            a
        )),
    }
}

/// Parse otogen arguments. `args[0]` must be the voicebank directory.
///
/// Option scanning uses `lexopt` (long options, `--name=value`, `--name
/// value`, and the `-y` short flag); the value grammar and error text stay
/// the same as the previous hand-written parser.
pub fn parse_options(args: &[OsString]) -> Result<Parsed, String> {
    use lexopt::Arg;
    if args.is_empty() {
        return Err("otogen needs a voicebank directory".to_string());
    }
    let first = args[0].to_string_lossy();
    if first == "--help" || first == "-h" || first == "/?" {
        return Ok(Parsed::Help);
    }
    let dir = PathBuf::from(&args[0]);
    if !dir.is_dir() {
        return Err(format!(
            "voicebank directory not found: {}",
            dir.display()
        ));
    }
    let mut opts = Options::new(dir);
    let mut parser = lexopt::Parser::from_args(&args[1..]);
    // Pending option that may carry an optional numeric style value
    // (`--vcv [N]`, `--cvvc [N]`): resolved when the next token arrives
    // (a bare value applies the style; any other option ends it).
    let mut pending_style: Option<&'static str> = None;
    loop {
        match parser.next() {
            Ok(Some(Arg::Long("help"))) | Ok(Some(Arg::Short('h'))) => return Ok(Parsed::Help),
            // A bare value directly after `--vcv` / `--cvvc` is that
            // option's optional style argument.
            Ok(Some(Arg::Value(v))) if pending_style.is_some() => {
                let raw = v.to_string_lossy().into_owned();
                match pending_style.take() {
                    Some("vcv") => opts.vcv_alias = Some(parse_bool_choice(&raw)?),
                    _ => opts.cvvc_alias = Some(parse_alias_choice(&raw, CVVC_STYLE_MAX)?),
                }
                continue;
            }

            Ok(Some(Arg::Short('y'))) | Ok(Some(Arg::Long("yes"))) => {
                opts.yes = true;
            }
            Ok(Some(Arg::Long(name))) => {
                pending_style = None;
                let name: &'static str = match name {
                    "type" | "oto-type" => "type",
                    "format" => "format",
                    "naming" | "alias-naming" => "naming",
                    "overwrite" => "overwrite",
                    "update" => "update",
                    "no-vcv" => "no-vcv",
                    "vcv" => "vcv",
                    "vcv-alias" => "vcv-alias",
                    "no-cvvc" => "no-cvvc",
                    "cvvc" => "cvvc",
                    "cvvc-alias" => "cvvc-alias",
                    "exclude" => "exclude",
                    "no-exclude" => "no-exclude",
                    "rename" => "rename",
                    "no-rename" => "no-rename",
                    "suffix" => "suffix",
                    "effort" => "effort",
                    "passes" | "render-passes" => "passes",
                    "encoding" | "oto-encoding" | "output-encoding" => "encoding",
                    "corpus" => "corpus",
                    "no-corpus" => "no-corpus",
                    "dry-run" => "dry-run",
                    "report" => "report",
                    other => return Err(format!("unknown otogen option '--{}'", other)),
                };
                // A style flag followed by another option (or end of input)
                // simply has no explicit style value.
                let value = |parser: &mut lexopt::Parser| -> Result<String, String> {
                    parser
                        .value()
                        .map(|v| v.to_string_lossy().into_owned())
                        .map_err(|_| format!("--{} needs a value", name))
                };
                match name {
                    "type" => {
                        let v = value(&mut parser)?;
                        if v.trim().eq_ignore_ascii_case("auto") {
                            opts.explicit_type = None;
                        } else {
                            opts.explicit_type = Some(parse_type_choice(&v)?);
                        }
                    }
                    "format" => {
                        let v = value(&mut parser)?;
                        let lv = v.trim().to_ascii_lowercase();
                        if lv == "auto" {
                            opts.format = lv;
                        } else if matches!(
                            lv.as_str(),
                            "hiragana" | "romaji" | "english" | "1" | "2" | "3"
                        ) {
                            // Legacy spellings keep their historical meaning:
                            // 1 = hiragana, 2 = romaji, 3 = english.
                            opts.format = lv;
                        } else if let Some(n) = Naming::from_format(&lv) {
                            opts.format = n.canonical_format().to_string();
                        } else {
                            return Err(format!(
                                "invalid format option '{}' (expected auto, romaji, hiragana, katakana, kunrei, english, romaji_hiragana, romaji_hiragana_katakana, or legacy 1/2/3)",
                                v
                            ));
                        }
                    }
                    "naming" => {
                        let v = value(&mut parser)?;
                        opts.format = match Naming::from_naming_option(&v)? {
                            Some(n) => n.canonical_format().to_string(),
                            None => "auto".to_string(),
                        };
                    }
                    "overwrite" => {
                        opts.update = false;
                    }
                    "update" => {
                        opts.update = true;
                    }
                    "no-vcv" => {
                        opts.vcv_flag = Some(false);
                    }
                    "vcv" => {
                        opts.vcv_flag = Some(true);
                        if let Some(v) = parser.optional_value() {
                            opts.vcv_alias = Some(parse_bool_choice(&v.to_string_lossy())?);
                        } else {
                            pending_style = Some("vcv");
                        }
                    }
                    "vcv-alias" => {
                        let v = value(&mut parser)?;
                        opts.vcv_alias = Some(parse_bool_choice(&v)?);
                        opts.vcv_flag = Some(true);
                    }
                    "no-cvvc" => {
                        opts.cvvc_flag = Some(false);
                    }
                    "cvvc" => {
                        opts.cvvc_flag = Some(true);
                        if let Some(v) = parser.optional_value() {
                            opts.cvvc_alias =
                                Some(parse_alias_choice(&v.to_string_lossy(), CVVC_STYLE_MAX)?);
                        } else {
                            pending_style = Some("cvvc");
                        }
                    }
                    "cvvc-alias" => {
                        let v = value(&mut parser)?;
                        opts.cvvc_alias = Some(parse_alias_choice(&v, CVVC_STYLE_MAX)?);
                        opts.cvvc_flag = Some(true);
                    }
                    "exclude" => {
                        opts.exclude = true;
                    }
                    "no-exclude" => {
                        opts.exclude = false;
                    }
                    "rename" => {
                        opts.rename = true;
                    }
                    "no-rename" => {
                        opts.rename = false;
                    }
                    "suffix" => {
                        opts.suffix = value(&mut parser)?;
                    }
                    "effort" => {
                        let v = value(&mut parser)?;
                        let lv = v.trim().to_ascii_lowercase();
                        if lv == "custom" {
                            opts.effort = Effort::Custom(DEFAULT_CUSTOM_PASSES);
                            opts.explicit_effort = true;
                            opts.custom_passes_pending = true;
                        } else {
                            opts.effort = Effort::parse(&v)?;
                            opts.explicit_effort = true;
                            opts.custom_passes_pending = false;
                        }
                    }
                    "passes" => {
                        let v = value(&mut parser)?;
                        let n = Effort::parse_pass_count(&v)?;
                        opts.effort = Effort::Custom(n);
                        opts.explicit_effort = true;
                        opts.custom_passes_pending = false;
                    }
                    "encoding" => {
                        let v = value(&mut parser)?;
                        opts.encoding = EncodingMode::parse(&v)?;
                        opts.explicit_encoding = true;
                    }
                    "corpus" => {
                        let v = value(&mut parser)?;
                        opts.corpus_dir = Some(PathBuf::from(v));
                        opts.use_corpus = true;
                    }
                    "no-corpus" => {
                        opts.use_corpus = false;
                    }
                    "dry-run" => {
                        opts.dry_run = true;
                    }
                    "report" => {
                        let v = value(&mut parser)?;
                        opts.report = Some(PathBuf::from(v));
                    }
                    _ => unreachable!(),
                }
            }
            Ok(Some(Arg::Short(c))) => {
                return Err(format!("unexpected argument '-{}'", c));
            }
            Ok(Some(Arg::Value(v))) => {
                return Err(format!("unexpected argument '{}'", v.to_string_lossy()));
            }
            Ok(None) => break,
            Err(lexopt::Error::UnexpectedOption(opt)) => {
                return Err(format!("unknown otogen option '{}'", opt));
            }
            Err(lexopt::Error::MissingValue { .. }) => {
                return Err("option needs a value".to_string());
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(Parsed::Run(opts))
}

fn decode_text(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE {
        let u: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&u);
    }
    if bytes.len() >= 2 && bytes[0] == 0xFE && bytes[1] == 0xFF {
        let u: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&u);
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.to_string();
    }
    // Classic UTAU banks ship Shift_JIS (CP932) `oto.ini` / `index.csv`.
    // Prefer CP932 when the decoded text actually contains Japanese
    // characters so non-Japanese legacy code pages do not get misread.
    if let Some(s) = crate::cp932::decode_strict(bytes) {
        if s.chars().any(|c| {
            matches!(
                c as u32,
                0x3040..=0x30FF | 0x31F0..=0x31FF | 0x4E00..=0x9FFF | 0xFF66..=0xFF9F
            )
        }) {
            return s;
        }
    }
    #[cfg(windows)]
    if let Some(s) = win::acp_to_string(bytes) {
        return s;
    }
    String::from_utf8_lossy(bytes).into_owned()
}

/// Parse a `character.yaml` `text_file_encoding` value.
fn parse_encoding_name(value: &str) -> Option<TextEncoding> {
    let v = value
        .trim()
        .trim_matches(|c| c == '"' || c == '\'' || c == ' ')
        .to_ascii_lowercase();
    match v.as_str() {
        "utf-8" | "utf8" | "utf_8" => Some(TextEncoding::Utf8),
        "shift_jis" | "shift-jis" | "shiftjis" | "sjis" | "cp932" | "windows-31j" => {
            Some(TextEncoding::ShiftJis)
        }
        _ => None,
    }
}

fn find_character_yaml(root: &Path) -> Option<PathBuf> {
    let rd = fs::read_dir(root).ok()?;
    for e in rd.flatten() {
        let p = e.path();
        if !p.is_file() {
            continue;
        }
        if let Some(name) = p.file_name() {
            let n = name.to_string_lossy();
            if n.eq_ignore_ascii_case("character.yaml") || n.eq_ignore_ascii_case("character.yml") {
                return Some(p);
            }
        }
    }
    None
}

/// Read `text_file_encoding` from `character.yaml` at the bank root, if any.
fn character_yaml_encoding(root: &Path) -> Option<TextEncoding> {
    let path = find_character_yaml(root)?;
    let bytes = fs::read(&path).ok()?;
    let text = decode_text(&bytes);
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        if key.trim().eq_ignore_ascii_case("text_file_encoding") {
            return parse_encoding_name(value);
        }
    }
    None
}

/// Detect the encoding of existing UTF-8 / Shift_JIS text. Returns `None` for
/// empty or pure-ASCII files (which are valid in both encodings) and for
/// content that is neither UTF-8 nor valid CP932.
fn detect_existing_text_encoding(bytes: &[u8]) -> Option<TextEncoding> {
    if bytes.is_empty() {
        return None;
    }
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF])
        || bytes.starts_with(&[0xFF, 0xFE])
        || bytes.starts_with(&[0xFE, 0xFF])
    {
        return Some(TextEncoding::Utf8);
    }
    if bytes.iter().all(|b| *b < 0x80) {
        return None;
    }
    if std::str::from_utf8(bytes).is_ok() {
        return Some(TextEncoding::Utf8);
    }
    if crate::cp932::decode_strict(bytes).is_some() {
        return Some(TextEncoding::ShiftJis);
    }
    None
}

/// True when every non-ASCII character is CP932-encodable and at least one
/// is Japanese (kana, CJK ideograph or full-width form).
fn is_cp932_japanese_text(s: &str) -> bool {
    let mut has_jp = false;
    for ch in s.chars() {
        if ch.is_ascii() {
            continue;
        }
        if !crate::cp932::can_encode_char(ch) {
            return false;
        }
        let u = ch as u32;
        if matches!(
            u,
            0x3000..=0x30FF | 0x31F0..=0x31FF | 0x4E00..=0x9FFF | 0xFF00..=0xFFEF
        ) {
            has_jp = true;
        }
    }
    has_jp
}

/// Automatic output encoding: existing `oto.ini` encoding first (so updates
/// preserve the original file format), then `character.yaml`
/// `text_file_encoding`, then the dominant WAV filename script, then UTF-8.
fn detect_auto_encoding(
    root: &Path,
    wavs: &[WavInfo],
    old_oto: Option<&[u8]>,
) -> (TextEncoding, String) {
    if let Some(enc) = old_oto.and_then(detect_existing_text_encoding) {
        let why = match enc {
            TextEncoding::Utf8 => "existing oto.ini is UTF-8",
            TextEncoding::ShiftJis => "existing oto.ini is Shift_JIS",
        };
        return (enc, why.to_string());
    }
    if let Some(enc) = character_yaml_encoding(root) {
        let why = match enc {
            TextEncoding::Utf8 => "character.yaml text_file_encoding = utf-8",
            TextEncoding::ShiftJis => "character.yaml text_file_encoding = shift_jis",
        };
        return (enc, why.to_string());
    }
    let mut non_ascii = 0usize;
    let mut japanese = 0usize;
    for w in wavs {
        if w.filename.chars().any(|c| !c.is_ascii()) {
            non_ascii += 1;
            if is_cp932_japanese_text(&w.filename) {
                japanese += 1;
            }
        }
    }
    if non_ascii > 0 {
        if japanese * 2 > non_ascii {
            return (
                TextEncoding::ShiftJis,
                format!(
                    "dominant filename script is Japanese ({}/{} non-ASCII WAV names)",
                    japanese, non_ascii
                ),
            );
        }
        return (
            TextEncoding::Utf8,
            format!(
                "filenames are not predominantly Japanese ({}/{} Japanese)",
                japanese, non_ascii
            ),
        );
    }
    (
        TextEncoding::Utf8,
        "default UTF-8 (no existing oto.ini, character.yaml or non-ASCII filenames)"
            .to_string(),
    )
}

/// Automatic encoding preview for the interactive prompt.
fn preview_auto_encoding(root: &Path) -> (TextEncoding, String) {
    let mut skipped = Vec::new();
    let wavs = scan_wavs(root, &mut skipped);
    let old_bytes = fs::read(root.join("oto.ini")).ok();
    detect_auto_encoding(root, &wavs, old_bytes.as_deref())
}

/// Resolve the requested encoding mode to a concrete encoding and a short
/// human-readable explanation.
fn resolve_output_encoding(
    root: &Path,
    wavs: &[WavInfo],
    old_oto: Option<&[u8]>,
    mode: EncodingMode,
) -> (TextEncoding, String) {
    match mode {
        EncodingMode::Utf8 => (TextEncoding::Utf8, "selected UTF-8".to_string()),
        EncodingMode::ShiftJis => (TextEncoding::ShiftJis, "selected Shift_JIS".to_string()),
        EncodingMode::Auto => {
            let (enc, why) = detect_auto_encoding(root, wavs, old_oto);
            (enc, format!("auto: {}", why))
        }
    }
}

fn parse_csv_fields(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    cur.push('"');
                    chars.next();
                } else {
                    in_quotes = false;
                }
            } else {
                cur.push(c);
            }
        } else {
            match c {
                ',' => {
                    fields.push(std::mem::take(&mut cur));
                }
                '"' if cur.trim().is_empty() => {
                    cur.clear();
                    in_quotes = true;
                }
                _ => cur.push(c),
            }
        }
    }
    fields.push(cur);
    fields
}

fn normalize_alias(a: &str, fallback: &str) -> String {
    let mut s: String = a
        .chars()
        .map(|c| match c {
            '\r' | '\n' | '\t' | ',' | '=' => ' ',
            _ => c,
        })
        .collect();
    s = s.trim().to_string();
    if s.is_empty() {
        s = fallback.trim().to_string();
    }
    s
}

fn stem_alias(path: &Path) -> String {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let s = normalize_alias(&stem, "sample");
    if s.is_empty() {
        "sample".to_string()
    } else {
        s
    }
}

fn oto_filename_for(root: &Path, path: &Path) -> String {
    let rel = path.strip_prefix(root).unwrap_or(path);
    let parts: Vec<String> = rel
        .components()
        .filter_map(|c| match c {
            std::path::Component::Normal(p) => Some(p.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    if cfg!(windows) {
        parts.join("\\")
    } else {
        parts.join("/")
    }
}

fn key_for(path: &Path) -> String {
    let mut s = path.to_string_lossy().replace('\\', "/");
    s = s.to_lowercase();
    s
}

fn find_index_csv(root: &Path) -> Option<PathBuf> {
    let rd = fs::read_dir(root).ok()?;
    for e in rd.flatten() {
        let p = e.path();
        if p.is_file() {
            if let Some(name) = p.file_name() {
                if name.to_string_lossy().eq_ignore_ascii_case("index.csv") {
                    return Some(p);
                }
            }
        }
    }
    None
}

fn scan_wavs(root: &Path, skipped: &mut Vec<String>) -> Vec<WavInfo> {
    fn walk(dir: &Path, root: &Path, out: &mut Vec<PathBuf>, depth: usize) {
        if depth > 24 {
            return;
        }
        let rd = match fs::read_dir(dir) {
            Ok(r) => r,
            Err(_) => return,
        };
        for e in rd.flatten() {
            let p = e.path();
            let ft = match e.file_type() {
                Ok(f) => f,
                Err(_) => continue,
            };
            if ft.is_symlink() {
                continue;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            if ft.is_dir() {
                if name.starts_with('.')
                    || name.eq_ignore_ascii_case("__MACOSX")
                    || name.eq_ignore_ascii_case("System Volume Information")
                {
                    continue;
                }
                walk(&p, root, out, depth + 1);
            } else if ft.is_file() {
                if name.starts_with('.') {
                    continue;
                }
                let is_wav = p
                    .extension()
                    .map(|x| x.to_string_lossy().eq_ignore_ascii_case("wav"))
                    .unwrap_or(false);
                if is_wav {
                    out.push(p);
                }
            }
        }
    }

    let mut paths = Vec::new();
    walk(root, root, &mut paths, 0);
    paths.sort_by(|a, b| {
        oto_filename_for(root, a)
            .to_lowercase()
            .cmp(&oto_filename_for(root, b).to_lowercase())
    });
    let mut out = Vec::new();
    for p in paths {
        let filename = oto_filename_for(root, &p);
        let key = key_for(Path::new(&filename));
        let base_lower = p
            .file_name()
            .map(|x| x.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if base_lower.is_empty() {
            skipped.push(format!("invalid path '{}'", p.display()));
            continue;
        }
        out.push(WavInfo {
            path: p,
            filename,
            key,
            base_lower,
        });
    }
    out
}

fn resolve_index_file(
    root: &Path,
    field: &str,
    wavs: &[WavInfo],
    by_key: &HashMap<String, usize>,
    by_base: &HashMap<String, Vec<usize>>,
) -> Option<usize> {
    let mut name = field.trim().trim_matches('"').trim().replace('\\', "/");
    if name.is_empty() {
        return None;
    }
    if !name.to_ascii_lowercase().ends_with(".wav") {
        name.push_str(".wav");
    }
    let joined = root.join(name.replace('/', std::path::MAIN_SEPARATOR_STR));
    if joined.is_file() {
        let rel = joined.strip_prefix(root).unwrap_or(&joined);
        let fname = oto_filename_for(root, rel);
        let k = key_for(Path::new(&fname));
        if let Some(&idx) = by_key.get(&k) {
            return Some(idx);
        }
    }
    let k = key_for(Path::new(&name));
    if let Some(&idx) = by_key.get(&k) {
        return Some(idx);
    }
    let base = name.rsplit('/').next().unwrap_or(&name).to_lowercase();
    if let Some(list) = by_base.get(&base) {
        if list.len() == 1 {
            return Some(list[0]);
        }
        if let Some(&idx) = list.iter().find(|&&i| wavs[i].key == k) {
            return Some(idx);
        }
    }
    None
}

fn build_candidates(
    root: &Path,
    wavs: &[WavInfo],
    skipped: &mut Vec<String>,
) -> (Vec<Candidate>, usize) {
    let mut by_key: HashMap<String, usize> = HashMap::new();
    let mut by_base: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, w) in wavs.iter().enumerate() {
        by_key.insert(w.key.clone(), i);
        by_base.entry(w.base_lower.clone()).or_default().push(i);
    }

    let mut indexed = vec![false; wavs.len()];
    let mut raw: Vec<Candidate> = Vec::new();
    let mut index_entries = 0usize;

    if let Some(index_path) = find_index_csv(root) {
        match fs::read(&index_path) {
            Ok(bytes) => {
                let text = decode_text(&bytes);
                for (lineno, raw_line) in text.lines().enumerate() {
                    let line = raw_line.trim().trim_end_matches('\r');
                    if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
                        continue;
                    }
                    let fields = parse_csv_fields(line);
                    if fields.len() < 2 {
                        skipped.push(format!(
                            "index.csv:{}: expected 'filename,alias'",
                            lineno + 1
                        ));
                        continue;
                    }
                    let file_field = fields[0].trim().to_string();
                    let alias_fields: Vec<String> = fields[1..]
                        .iter()
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect();
                    if file_field.is_empty() || alias_fields.is_empty() {
                        skipped.push(format!(
                            "index.csv:{}: empty filename or alias",
                            lineno + 1
                        ));
                        continue;
                    }
                    let Some(idx) =
                        resolve_index_file(root, &file_field, wavs, &by_key, &by_base)
                    else {
                        skipped.push(format!(
                            "index.csv:{}: wav not found '{}'",
                            lineno + 1,
                            file_field
                        ));
                        continue;
                    };
                    indexed[idx] = true;
                    for al in alias_fields {
                        raw.push(Candidate {
                            wav_index: idx,
                            alias_raw: normalize_alias(&al, "sample"),
                            from_index: true,
                        });
                        index_entries += 1;
                    }
                }
            }
            Err(e) => skipped.push(format!(
                "index.csv: cannot read ({}); scanning wav files instead",
                e
            )),
        }
    }

    for (i, w) in wavs.iter().enumerate() {
        if indexed[i] {
            continue;
        }
        raw.push(Candidate {
            wav_index: i,
            alias_raw: normalize_alias(&stem_alias(Path::new(&w.filename)), "sample"),
            from_index: false,
        });
    }

    (raw, index_entries)
}

#[derive(Clone, Debug)]
struct AudioFeatures {
    duration_ms: f64,
    active_start_ms: f64,
    active_end_ms: f64,
    voiced_start_ms: Option<f64>,
    /// First stable voiced frame whose RMS also reaches the vowel-body energy
    /// threshold (extra accuracy feature for default/high effort).
    vowel_start_ms: Option<f64>,
    /// Energy-based onset fallback for unvoiced / whisper recordings.
    energy_onset_ms: Option<f64>,
    /// Positive spectral flux per `flux_hop_ms` frame, normalized to [0, 1]
    /// (frame `i` is centered on `i * flux_hop_ms`).
    flux: Vec<f32>,
    flux_hop_ms: f64,
    /// Strongest spectral-flux peak near the vowel/energy onset (refined
    /// onset anchor for multi-pass efforts and C+V English).
    flux_vowel_ms: Option<f64>,
    /// First clear spectral-flux rise in the active region (unvoiced onset
    /// fallback that works for fricatives and whisper banks).
    flux_onset_ms: Option<f64>,
    silent: bool,
    frame_ms: f64,
    peak_rms: f64,
    rms: Vec<f64>,
    f0_hop_ms: f64,
    f0: Vec<f32>,
}

/// Positive spectral flux per 5 ms frame: log band-energy rises summed over
/// log-spaced bands (60 Hz - 8 kHz), normalized to [0, 1]. Uses the `realfft`
/// half-spectrum FFT plan (cached once) so analysis stays fast on large banks.
fn spectral_flux(samples: &[f32], fs: u32) -> (Vec<f32>, f64) {
    const N: usize = 512;
    const BANDS: usize = 32;
    let hop = ((fs as usize) / 200).max(1);
    let hop_ms = hop as f64 / fs as f64 * 1000.0;
    if samples.is_empty() || fs == 0 {
        return (Vec::new(), hop_ms);
    }
    let fs_f = fs as f64;
    let f_lo = 60.0f64;
    let f_hi = (fs_f * 0.5).min(8000.0).max(f_lo * 2.0);
    let log_span = (f_hi / f_lo).ln();
    // bin -> band index (0 = ignored), computed once.
    let mut band_of = vec![0usize; N / 2 + 1];
    for (b, slot) in band_of.iter_mut().enumerate() {
        let freq = b as f64 * fs_f / N as f64;
        if freq >= f_lo && freq <= f_hi {
            let u = ((freq / f_lo).ln() / log_span).clamp(0.0, 0.999_999);
            *slot = (u * BANDS as f64).floor() as usize + 1;
        }
    }
    let window: Vec<f32> = (0..N)
        .map(|i| {
            let x = 2.0 * std::f32::consts::PI * i as f32 / (N - 1) as f32;
            0.5 - 0.5 * x.cos()
        })
        .collect();
    let mut planner = realfft::RealFftPlanner::<f32>::new();
    let r2c = planner.plan_fft_forward(N);
    let mut input = r2c.make_input_vec();
    let mut spectrum = r2c.make_output_vec();
    let nflux = samples.len() / hop + 1;
    let half = (N / 2) as isize;
    let mut flux = vec![0.0f32; nflux];
    let mut prev = vec![0.0f32; BANDS + 1];
    let mut cur = vec![0.0f32; BANDS + 1];
    for (fi, out) in flux.iter_mut().enumerate() {
        let center = (fi * hop) as isize;
        let start = center - half;
        for i in 0..N {
            let idx = start + i as isize;
            input[i] = if idx >= 0 && (idx as usize) < samples.len() {
                samples[idx as usize] * window[i]
            } else {
                0.0
            };
        }
        if r2c.process(&mut input, &mut spectrum).is_err() {
            return (Vec::new(), hop_ms);
        }
        cur.fill(0.0);
        for (b, c) in spectrum.iter().enumerate() {
            let band = band_of[b];
            if band == 0 {
                continue;
            }
            cur[band] += (c.re * c.re + c.im * c.im).sqrt();
        }
        let mut sum = 0.0f32;
        for b in 1..=BANDS {
            let c = (1.0 + cur[b]).ln();
            let d = c - prev[b];
            if d > 0.0 {
                sum += d;
            }
            prev[b] = c;
        }
        *out = sum.max(0.0);
    }
    let max = flux.iter().cloned().fold(0.0f32, f32::max);
    if max > 1.0e-9 {
        for v in &mut flux {
            *v /= max;
        }
    } else {
        flux.fill(0.0);
    }
    (flux, hop_ms)
}
/// Strongest spectral-flux peak within `radius_ms` of `t` (frame time is the
/// flux index times `flux_hop_ms`). Returns None when the flux curve is empty
/// or the peak is below `min_peak` of the global maximum.
fn flux_peak_slice(flux: &[f32], hop_ms: f64, t: f64, radius_ms: f64, min_peak: f32) -> Option<f64> {
    if flux.is_empty() || hop_ms <= 0.0 {
        return None;
    }
    let lo = (((t - radius_ms).max(0.0)) / hop_ms).floor() as usize;
    let hi = (((t + radius_ms).max(0.0)) / hop_ms).ceil() as usize;
    let hi = hi.min(flux.len().saturating_sub(1));
    if lo > hi {
        return None;
    }
    let mut best_i = None;
    let mut best = min_peak;
    for i in lo..=hi {
        if flux[i] > best {
            best = flux[i];
            best_i = Some(i);
        }
    }
    best_i.map(|i| i as f64 * hop_ms)
}

fn flux_peak_near(f: &AudioFeatures, t: f64, radius_ms: f64, min_peak: f32) -> Option<f64> {
    flux_peak_slice(&f.flux, f.flux_hop_ms, t, radius_ms, min_peak)
}

/// First clear spectral-flux rise inside `[start, end]`; used as an onset
/// fallback for unvoiced segments and whisper recordings.
fn local_flux_onset_ms(f: &AudioFeatures, start: f64, end: f64) -> Option<f64> {
    if f.flux.is_empty() || f.flux_hop_ms <= 0.0 || end <= start {
        return None;
    }
    let search_end = (start + (end - start) * 0.6).min(end);
    let lo = ((start.max(0.0)) / f.flux_hop_ms).floor() as usize;
    let hi = (((search_end.max(0.0)) / f.flux_hop_ms).ceil() as usize)
        .min(f.flux.len().saturating_sub(1));
    if lo > hi {
        return None;
    }
    let mut best_i = None;
    let mut best = 0.20f32;
    for i in lo..=hi {
        if f.flux[i] > best {
            best = f.flux[i];
            best_i = Some(i);
        }
    }
    best_i.map(|i| (i as f64 * f.flux_hop_ms).clamp(start, end))
}

/// Very quiet recordings (peak amplitude below ~5% of full scale) are
/// analysed after an in-memory gain boost so RMS thresholds, YIN voicing and
/// spectral flux behave like they do on normal-level material. The WAV file
/// itself is never modified; the boosted samples exist only for this call.
fn analyze_features(path: &Path, classic_yin: bool) -> Result<AudioFeatures, String> {
    let mut audio = read_audio(path)?;
    if audio.sample_rate == 0 || audio.samples.is_empty() {
        return Err("empty audio".to_string());
    }
    let peak_abs = audio
        .samples
        .iter()
        .fold(0.0f32, |m, &v| m.max(v.abs()));
    if peak_abs > 1.0e-6 && peak_abs < 0.05 {
        let gain = (0.5 / peak_abs).min(64.0);
        for v in &mut audio.samples {
            *v *= gain;
        }
    }
    let fs = audio.sample_rate as f64;
    let duration_ms = audio.samples.len() as f64 / fs * 1000.0;
    let frame = ((audio.sample_rate as usize) / 500).max(1); // ~2 ms
    let nframes = (audio.samples.len() + frame - 1) / frame;
    let mut rms = Vec::with_capacity(nframes);
    let mut peak_rms = 0.0f64;
    for fi in 0..nframes {
        let a = fi * frame;
        let b = ((fi + 1) * frame).min(audio.samples.len());
        if b <= a {
            rms.push(0.0);
            continue;
        }
        let mut ss = 0.0f64;
        for &v in &audio.samples[a..b] {
            let d = v as f64;
            ss += d * d;
        }
        let r = (ss / (b - a) as f64).sqrt();
        if r > peak_rms {
            peak_rms = r;
        }
        rms.push(r);
    }

    if peak_rms < 1.0e-4 {
        return Ok(AudioFeatures {
            duration_ms,
            active_start_ms: 0.0,
            active_end_ms: duration_ms,
            voiced_start_ms: None,
            vowel_start_ms: None,
            energy_onset_ms: None,
            flux: Vec::new(),
            flux_hop_ms: 0.0,
            flux_vowel_ms: None,
            flux_onset_ms: None,
            silent: true,
            frame_ms: frame as f64 / fs * 1000.0,
            peak_rms: 0.0,
            rms,
            f0_hop_ms: 0.0,
            f0: Vec::new(),
        });
    }

    let frame_ms = frame as f64 / fs * 1000.0;
    let thr = (peak_rms * 0.03).max(1.0e-5);
    let first = rms.iter().position(|&r| r >= thr).unwrap_or(0);
    let last = rms
        .iter()
        .rposition(|&r| r >= thr)
        .unwrap_or(nframes.saturating_sub(1));
    let active_start_ms = (first as f64 * frame_ms).min(duration_ms);
    let active_end_ms = ((last as f64 + 1.0) * frame_ms)
        .min(duration_ms)
        .max(active_start_ms);

    // Find the first stable voiced frame (three consecutive voiced YIN frames)
    // after the active onset. This is the vowel onset after a consonant.
    // Low effort (one base pass) uses the classic F0 track so its timing is
    // identical to the classic release. Multi-pass efforts use the improved
    // F0 cleanup (better on breathy/quiet vowels).
    let analysis = if classic_yin {
        crate::dsp::analyze_classic(&audio.samples, audio.sample_rate, 60.0, 1000.0)
    } else {
        crate::dsp::analyze(&audio.samples, audio.sample_rate, 60.0, 1000.0)
    };
    let hop_ms = analysis.hop as f64 / fs * 1000.0;
    let mut voiced_start_ms = None;
    if !analysis.f0.is_empty() && hop_ms > 0.0 {
        let mut i = (((active_start_ms - 15.0).max(0.0) / hop_ms).floor() as usize)
            .min(analysis.f0.len());
        while i < analysis.f0.len() {
            if analysis.f0[i] > 0.0 {
                let ok1 = i + 1 >= analysis.f0.len() || analysis.f0[i + 1] > 0.0;
                let ok2 = i + 2 >= analysis.f0.len() || analysis.f0[i + 2] > 0.0;
                if ok1 && ok2 {
                    let t = (i as f64 * hop_ms)
                        .max(active_start_ms)
                        .min(active_end_ms);
                    voiced_start_ms = Some(t);
                    break;
                }
            }
            i += 1;
        }
    }

    // Extra accuracy features (default/high effort): a vowel-body onset that
    // requires both YIN voicing and enough RMS energy, plus an energy-based
    // fallback onset for unvoiced / whisper voicebanks.
    let rms_at = |t: f64| -> f64 {
        if rms.is_empty() || frame_ms <= 0.0 {
            return 0.0;
        }
        let idx = ((t.max(0.0) / frame_ms).floor() as usize).min(rms.len() - 1);
        rms[idx]
    };
    let mut vowel_start_ms = None;
    if !analysis.f0.is_empty() && hop_ms > 0.0 {
        let e_thr = peak_rms * 0.12;
        let start_i = (((active_start_ms - 15.0).max(0.0) / hop_ms).floor() as usize)
            .min(analysis.f0.len());
        for i in start_i..analysis.f0.len() {
            let run3 = analysis.f0[i] > 0.0
                && (i + 1 >= analysis.f0.len() || analysis.f0[i + 1] > 0.0)
                && (i + 2 >= analysis.f0.len() || analysis.f0[i + 2] > 0.0);
            if !run3 {
                continue;
            }
            let ti = i as f64 * hop_ms;
            let energy_ok = rms.is_empty()
                || (rms_at(ti) >= e_thr
                    && rms_at(ti + hop_ms) >= e_thr
                    && rms_at(ti + 2.0 * hop_ms) >= e_thr);
            if energy_ok {
                vowel_start_ms =
                    Some(ti.max(active_start_ms).min(active_end_ms));
                break;
            }
        }
    }
    let mut energy_onset_ms = None;
    if !rms.is_empty() && frame_ms > 0.0 {
        let e_onset = peak_rms * 0.35;
        let start_f = ((active_start_ms.max(0.0)) / frame_ms).floor() as usize;
        let mut i = start_f.min(rms.len());
        while i < rms.len() {
            let ok1 = rms[i] >= e_onset;
            let ok2 = i + 1 >= rms.len() || rms[i + 1] >= e_onset;
            if ok1 && ok2 {
                let t = i as f64 * frame_ms;
                energy_onset_ms = Some(t.max(active_start_ms).min(active_end_ms));
                break;
            }
            i += 1;
        }
    }

    // Spectral-flux onset curve (computed identically for classic and
    // improved YIN, so C+V English stays deterministic across effort levels).
    let (flux, flux_hop_ms) = spectral_flux(&audio.samples, audio.sample_rate);
    let mut flux_onset_ms = None;
    for (i, &v) in flux.iter().enumerate() {
        let t = i as f64 * flux_hop_ms;
        if t + 1.0 < active_start_ms {
            continue;
        }
        if v >= 0.30 {
            flux_onset_ms = Some(t.clamp(active_start_ms, active_end_ms));
            break;
        }
    }
    let mut flux_vowel_ms = None;
    if let Some(cand) = vowel_start_ms.or(energy_onset_ms) {
        if let Some(p) = flux_peak_slice(&flux, flux_hop_ms, cand, 35.0, 0.25) {
            flux_vowel_ms = Some(p.clamp(active_start_ms, active_end_ms));
        }
    }

    Ok(AudioFeatures {
        duration_ms,
        active_start_ms,
        active_end_ms,
        voiced_start_ms,
        vowel_start_ms,
        energy_onset_ms,
        flux,
        flux_hop_ms,
        flux_vowel_ms,
        flux_onset_ms,
        silent: false,
        frame_ms,
        peak_rms,
        rms,
        f0_hop_ms: hop_ms,
        f0: analysis.f0,
    })
}


#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OnsetSource {
    /// Raw stable YIN voiced onset (the classic v1.1 base behaviour).
    Base,
    /// Vowel-body onset (voiced + sufficient RMS), with an energy fallback for
    /// unvoiced / whisper recordings (default/high effort).
    Vowel,
}

#[derive(Clone, Copy, Debug)]
struct TimingTune {
    margin_ms: f64,
    overlap_ratio: f64,
    pre_min_ms: f64,
    pre_max_ms: f64,
    con_max_ms: f64,
    ov_min_ms: f64,
    ov_max_ms: f64,
}

impl TimingTune {
    fn base() -> Self {
        Self {
            margin_ms: 95.0,
            overlap_ratio: 0.8,
            pre_min_ms: 35.0,
            pre_max_ms: 280.0,
            con_max_ms: 420.0,
            ov_min_ms: 10.0,
            ov_max_ms: 90.0,
        }
    }
}

/// Complete parameter set for one otogen render pass. `base()` reproduces the
/// classic v1.1 deterministic timing byte-for-byte; default/high effort
/// passes derive calibrated copies of it (widened preutterance clamps, vowel
/// onset source, corpus timing priors, sharper sequence boundary search).
#[derive(Clone, Copy, Debug)]
struct RenderParams {
    offset_lead_ms: f64,
    trailing_pad_ms: f64,
    refine_onset: bool,
    /// When a recording has no consonant hint and a measured vowel onset,
    /// place preutterance on that onset instead of using a fixed fallback.
    vowel_anchor_lead: bool,
    trust_lead_ms: f64,
    onset_source: OnsetSource,
    cv_tune: TimingTune,
    vcv_tune: TimingTune,
    cons_fallback_pre: f64,
    cons_fallback_con: f64,
    cons_fallback_ov: f64,
    vowel_fallback_pre: f64,
    vowel_fallback_con: f64,
    vowel_fallback_ov: f64,

    vowel_offset_lead_ms: f64,
    vowel_pre_ms: f64,
    vowel_margin_ms: f64,
    vowel_overlap_ratio: f64,

    onset_voiced_tail_ms: f64,
    onset_fallback_ms: f64,
    onset_play_min_ms: f64,
    onset_play_max_ms: f64,
    onset_end_pad_ms: f64,
    onset_con_min_ms: f64,
    onset_con_max_ms: f64,
    onset_pre_min_ms: f64,
    onset_pre_ratio: f64,
    onset_ov_min_ms: f64,
    onset_overlap_ratio: f64,

    seg_smooth_radius: usize,
    seg_half_win_frac: f64,
    seg_half_win_cap_ms: f64,
    seg_min_seg_frac: f64,
    seg_min_seg_ms: f64,
    seg_dist_weight: f64,
    /// Use global dynamic-programming boundary placement for multi-token
    /// recordings instead of the greedy per-boundary search. Improved passes
    /// only: the base pass keeps the greedy search so low effort stays
    /// byte-identical to earlier releases.
    seg_dp: bool,

    seq_first_lead_ms: f64,
    seq_cv_trust_lead_ms: f64,
    seq_cv_pre_min_ms: f64,
    seq_cv_pre_max_ms: f64,
    seq_cv_margin_ms: f64,
    seq_cv_con_max_ms: f64,
    seq_cv_ov_min_ms: f64,
    seq_cv_ov_max_ms: f64,
    seq_cv_overlap_ratio: f64,
    seq_cv_short_pre_ms: f64,
    seq_cv_short_margin_ms: f64,
    seq_cv_short_overlap_ratio: f64,
    seq_vowel_pre_ms: f64,
    seq_vowel_margin_ms: f64,
    seq_vowel_overlap_ratio: f64,

    seq_vcv_prepad_max_ms: f64,
    seq_vcv_pre_min_ms: f64,
    seq_vcv_pre_max_ms: f64,
    seq_vcv_margin_cons_ms: f64,
    seq_vcv_margin_vowel_ms: f64,
    seq_vcv_con_max_ms: f64,
    seq_vcv_ov_min_ms: f64,
    seq_vcv_overlap_ratio: f64,

    seq_onset_fallback_ms: f64,
    seq_onset_play_min_ms: f64,
    seq_onset_play_max_ms: f64,
    seq_onset_end_pad_ms: f64,
    seq_onset_con_min_ms: f64,
    seq_onset_con_max_ms: f64,

    seq_transition_left_max_ms: f64,
    seq_transition_right_max_ms: f64,
    seq_transition_pre_min_ms: f64,
    seq_transition_pre_max_ms: f64,
    seq_transition_margin_ms: f64,
    seq_transition_overlap_ratio: f64,

    seq_trailing_max_ms: f64,
    seq_trailing_pre_ratio: f64,
    seq_trailing_pre_min_ms: f64,
    seq_trailing_pre_max_ms: f64,
    seq_trailing_overlap_ratio: f64,
    seq_trailing_con_max_ms: f64,
}

impl RenderParams {
    fn base() -> Self {
        Self {
            offset_lead_ms: 8.0,
            trailing_pad_ms: 15.0,
            refine_onset: false,
            vowel_anchor_lead: false,
            trust_lead_ms: 8.0,
            onset_source: OnsetSource::Base,
            cv_tune: TimingTune::base(),
            vcv_tune: TimingTune::base(),
            cons_fallback_pre: 55.0,
            cons_fallback_con: 80.0,
            cons_fallback_ov: 26.0,
            vowel_fallback_pre: 65.0,
            vowel_fallback_con: 85.0,
            vowel_fallback_ov: 32.0,

            vowel_offset_lead_ms: 5.0,
            vowel_pre_ms: 55.0,
            vowel_margin_ms: 20.0,
            vowel_overlap_ratio: 28.0 / 55.0,

            onset_voiced_tail_ms: 8.0,
            onset_fallback_ms: 90.0,
            onset_play_min_ms: 35.0,
            onset_play_max_ms: 300.0,
            onset_end_pad_ms: 8.0,
            onset_con_min_ms: 40.0,
            onset_con_max_ms: 280.0,
            onset_pre_min_ms: 25.0,
            onset_pre_ratio: 0.85,
            onset_ov_min_ms: 10.0,
            onset_overlap_ratio: 0.8,

            seg_smooth_radius: 2,
            seg_half_win_frac: 0.25,
            seg_half_win_cap_ms: 220.0,
            seg_min_seg_frac: 0.45,
            seg_min_seg_ms: 50.0,
            seg_dist_weight: 0.15,
            seg_dp: false,

            seq_first_lead_ms: 8.0,
            seq_cv_trust_lead_ms: 20.0,
            seq_cv_pre_min_ms: 35.0,
            seq_cv_pre_max_ms: 240.0,
            seq_cv_margin_ms: 90.0,
            seq_cv_con_max_ms: 380.0,
            seq_cv_ov_min_ms: 10.0,
            seq_cv_ov_max_ms: 90.0,
            seq_cv_overlap_ratio: 0.85,
            seq_cv_short_pre_ms: 60.0,
            seq_cv_short_margin_ms: 60.0,
            seq_cv_short_overlap_ratio: 0.8,
            seq_vowel_pre_ms: 55.0,
            seq_vowel_margin_ms: 45.0,
            seq_vowel_overlap_ratio: 0.75,

            seq_vcv_prepad_max_ms: 110.0,
            seq_vcv_pre_min_ms: 40.0,
            seq_vcv_pre_max_ms: 140.0,
            seq_vcv_margin_cons_ms: 95.0,
            seq_vcv_margin_vowel_ms: 75.0,
            seq_vcv_con_max_ms: 380.0,
            seq_vcv_ov_min_ms: 10.0,
            seq_vcv_overlap_ratio: 0.85,

            seq_onset_fallback_ms: 110.0,
            seq_onset_play_min_ms: 35.0,
            seq_onset_play_max_ms: 240.0,
            seq_onset_end_pad_ms: 8.0,
            seq_onset_con_min_ms: 40.0,
            seq_onset_con_max_ms: 240.0,

            seq_transition_left_max_ms: 110.0,
            seq_transition_right_max_ms: 120.0,
            seq_transition_pre_min_ms: 35.0,
            seq_transition_pre_max_ms: 140.0,
            seq_transition_margin_ms: 30.0,
            seq_transition_overlap_ratio: 0.9,

            seq_trailing_max_ms: 210.0,
            seq_trailing_pre_ratio: 0.5,
            seq_trailing_pre_min_ms: 30.0,
            seq_trailing_pre_max_ms: 110.0,
            seq_trailing_overlap_ratio: 0.9,
            seq_trailing_con_max_ms: 240.0,
        }
    }

    /// Audio-only refinement: vowel-body onset anchor, trust short consonant
    /// leads, and widen preutterance/consonant clamps so long or very short
    /// consonants are no longer flattened to the base limits.
    fn audio_refined(wide: bool) -> Self {
        let mut p = Self::base();
        p.onset_source = OnsetSource::Vowel;
        p.refine_onset = true;
        p.vowel_anchor_lead = true;
        p.trust_lead_ms = 8.0;
        p.seq_cv_trust_lead_ms = 8.0;
        // Wide passes widen the clamps on both sides: they also allow shorter
        // preutterance/overlap minimums than the standard refined pass, so
        // very short consonants and dedicated VCV transitions are not clamped
        // to the same floor as the default refinement (this is what makes the
        // high-effort wide passes genuinely distinct candidates).
        let (pre_min, pre_max, con_max) = if wide {
            (18.0, 420.0, 680.0)
        } else {
            (22.0, 340.0, 480.0)
        };
        p.cv_tune.pre_min_ms = pre_min;
        p.cv_tune.pre_max_ms = pre_max;
        p.cv_tune.con_max_ms = con_max;
        // Allow small overlap values when the measured preutterance is tiny
        // (short dedicated-VCV transitions), keeping the learned overlap ratio.
        p.cv_tune.ov_min_ms = 2.0;
        p.vcv_tune.pre_min_ms = pre_min;
        p.vcv_tune.pre_max_ms = pre_max;
        p.vcv_tune.con_max_ms = con_max;
        p.vcv_tune.ov_min_ms = 2.0;
        // Dedicated VCV recordings legitimately have the transition right at
        // the start of the recorded vowel (small preutterance), so do not
        // force the CV minimum onto them.
        p.vcv_tune.pre_min_ms = pre_min.min(8.0);
        p.vcv_tune.con_max_ms = con_max;
        if wide {
            p.onset_play_min_ms = 16.0;
            p.onset_play_max_ms = 480.0;
            p.onset_con_min_ms = 16.0;
            p.onset_con_max_ms = 480.0;
            p.onset_pre_min_ms = 16.0;
            p.seq_cv_pre_min_ms = 18.0;
            p.seq_cv_pre_max_ms = 380.0;
            p.seq_cv_con_max_ms = 620.0;
            p.seq_vcv_pre_min_ms = 20.0;
            p.seq_vcv_pre_max_ms = 200.0;
            p.seq_vcv_con_max_ms = 620.0;
            p.seq_onset_play_min_ms = 16.0;
            p.seq_onset_play_max_ms = 380.0;
            p.seq_onset_con_min_ms = 16.0;
            p.seq_onset_con_max_ms = 380.0;
            p.seq_transition_pre_min_ms = 20.0;
            p.seq_transition_pre_max_ms = 200.0;
            p.seq_trailing_con_max_ms = 300.0;
        } else {
            p.onset_play_min_ms = 20.0;
            p.onset_play_max_ms = 360.0;
            p.onset_con_min_ms = 20.0;
            p.onset_con_max_ms = 360.0;
            p.onset_pre_min_ms = 20.0;
            p.seq_cv_pre_min_ms = 20.0;
            p.seq_cv_pre_max_ms = 300.0;
            p.seq_cv_con_max_ms = 480.0;
            p.seq_vcv_pre_min_ms = 30.0;
            p.seq_vcv_pre_max_ms = 170.0;
            p.seq_vcv_con_max_ms = 480.0;
            p.seq_onset_play_min_ms = 20.0;
            p.seq_onset_play_max_ms = 320.0;
            p.seq_onset_con_min_ms = 20.0;
            p.seq_onset_con_max_ms = 320.0;
            p.seq_transition_pre_min_ms = 25.0;
            p.seq_transition_pre_max_ms = 170.0;
        }
        p
    }

    /// Corpus-calibrated pass: audio refinement plus normalized priors learned
    /// read-only from the user's OpenUtau Singers oto.ini files.
    fn calibrated(priors: &CorpusPriors, wide: bool) -> Self {
        let mut p = Self::audio_refined(wide);
        let cl = |v: f64, lo: f64, hi: f64| v.max(lo).min(hi);

        if let Some(pr) = priors.get(PriorCat::CvMora) {
            let margin = cl(pr.margin.median, 30.0, 160.0);
            let ratio = cl(pr.ratio.median, 0.25, 0.92);
            let pre = cl(pr.pre.median, 30.0, 120.0);
            p.cv_tune.margin_ms = margin;
            p.cv_tune.overlap_ratio = ratio;
            p.cons_fallback_pre = pre;
            p.cons_fallback_con = pre + margin;
            p.cons_fallback_ov = (pre * ratio).clamp(10.0, pre);
            p.seq_cv_margin_ms = margin;
            p.seq_cv_overlap_ratio = ratio;
            // This fallback is only taken when `lead_ms < seq_cv_trust_lead_ms`
            // (voiced onset is right at segment start), so keep it compact
            // instead of pushing preutterance past the measured onset.
            p.seq_cv_short_pre_ms = cl(pr.pre.median, 28.0, 55.0);
            p.seq_cv_short_margin_ms = margin;
            p.seq_cv_short_overlap_ratio = ratio;
        }
        if let Some(pr) = priors.get(PriorCat::CvVowel) {
            let pre = cl(pr.pre.median, 25.0, 90.0);
            let margin = cl(pr.margin.median, 8.0, 80.0);
            let ratio = cl(pr.ratio.median, 0.25, 0.80);
            p.vowel_fallback_pre = pre;
            p.vowel_fallback_con = pre + margin;
            p.vowel_fallback_ov = (pre * ratio).clamp(10.0, pre);
            p.vowel_pre_ms = pre;
            p.vowel_margin_ms = margin;
            p.vowel_overlap_ratio = ratio;
            p.seq_vowel_pre_ms = cl(pr.pre.median, 25.0, 55.0);
            p.seq_vowel_margin_ms = margin;
            p.seq_vowel_overlap_ratio = ratio;
        }
        if let Some(pr) = priors.get(PriorCat::Vcv) {
            let margin = cl(pr.margin.median, 30.0, 160.0);
            let ratio = cl(pr.ratio.median, 0.25, 0.92);
            p.vcv_tune.margin_ms = margin;
            p.vcv_tune.overlap_ratio = ratio;
            p.seq_vcv_margin_cons_ms = margin;
            p.seq_vcv_margin_vowel_ms = margin;
            p.seq_vcv_overlap_ratio = ratio;
        }
        if let Some(pr) = priors.get(PriorCat::Cvc) {
            p.seq_transition_margin_ms = cl(pr.margin.median, 5.0, 80.0);
            p.seq_transition_overlap_ratio = cl(pr.ratio.median, 0.5, 0.98);
            p.seq_transition_left_max_ms = cl(pr.pre.median, 70.0, 160.0);
        }
        if let Some(pr) = priors.get(PriorCat::Onset) {
            let ratio_pre = if pr.pre.median > 1.0 {
                1.0 - cl(pr.margin.median / pr.pre.median, 0.02, 0.35)
            } else {
                p.onset_pre_ratio
            };
            p.onset_pre_ratio = cl(ratio_pre, 0.6, 0.95);
            p.onset_overlap_ratio = cl(pr.ratio.median, 0.5, 0.95);
        }
        if let Some(pr) = priors.get(PriorCat::Trailing) {
            let sum = pr.pre.median + pr.margin.median.max(10.0);
            if sum > 1.0 {
                p.seq_trailing_pre_ratio = cl(pr.pre.median / sum, 0.3, 0.75);
            }
            p.seq_trailing_overlap_ratio = cl(pr.ratio.median, 0.5, 0.98);
        }
        p
    }

    /// High-effort sequence segmentation: wider boundary search window, a
    /// stronger preference for real RMS dips around the uniform beat grid,
    /// and globally optimal (dynamic-programming) boundary placement.
    fn with_alt_segmentation(mut self) -> Self {
        self.seg_smooth_radius = 2;
        self.seg_half_win_frac = 0.32;
        self.seg_half_win_cap_ms = 320.0;
        self.seg_dist_weight = 0.30;
        self.seg_dp = true;
        self
    }
}

/// Build the deterministic ordered list of render passes for `effort`.
/// Prefixes of length 1, 3 and 7 match Low, Default and High exactly, so
/// quality cost is monotonically non-increasing as pass count increases.
fn build_pass_params(
    effort: Effort,
    priors: &CorpusPriors,
) -> Vec<(RenderParams, String)> {
    let target = effort.passes();
    let mut pass_params: Vec<(RenderParams, String)> = Vec::with_capacity(target);
    let push = |out: &mut Vec<(RenderParams, String)>, p: RenderParams, name: String| {
        if out.len() < target {
            out.push((p, name));
        }
    };

    push(&mut pass_params, RenderParams::base(), "base".to_string());
    push(
        &mut pass_params,
        RenderParams::audio_refined(false),
        "audio-refined".to_string(),
    );
    push(
        &mut pass_params,
        RenderParams::calibrated(priors, false),
        "corpus-calibrated".to_string(),
    );
    push(
        &mut pass_params,
        RenderParams::audio_refined(true),
        "audio-refined-wide".to_string(),
    );
    push(
        &mut pass_params,
        RenderParams::calibrated(priors, true),
        "corpus-calibrated-wide".to_string(),
    );
    push(
        &mut pass_params,
        RenderParams::audio_refined(false).with_alt_segmentation(),
        "audio-refined+seg".to_string(),
    );
    push(
        &mut pass_params,
        RenderParams::calibrated(priors, true).with_alt_segmentation(),
        "corpus-calibrated-wide+seg".to_string(),
    );

    // For Custom(N) with N > 7, explore a deterministic grid of segmentation,
    // onset-lead, margin and overlap refinements so extra passes genuinely
    // search wider candidates rather than repeating earlier ones.
    const HALF_WIN_FRACS: [f64; 4] = [0.22, 0.28, 0.34, 0.40];
    const HALF_WIN_CAPS: [f64; 4] = [220.0, 280.0, 360.0, 440.0];
    const DIST_WEIGHTS: [f64; 5] = [0.08, 0.15, 0.25, 0.38, 0.50];
    const SMOOTH_RADII: [usize; 3] = [1, 2, 3];
    const TRUST_LEADS: [f64; 4] = [6.0, 8.0, 12.0, 16.0];
    const OFFSET_LEADS: [f64; 3] = [5.0, 8.0, 12.0];
    const MARGIN_SCALES: [f64; 5] = [0.85, 0.92, 1.0, 1.08, 1.15];
    const OV_DELTAS: [f64; 5] = [-0.08, -0.04, 0.0, 0.04, 0.08];

    let mut k = 0usize;
    while pass_params.len() < target {
        let wide = k & 1 == 1;
        let use_cal = (k / 2) % 3 != 2;
        let mut p = if use_cal {
            RenderParams::calibrated(priors, wide)
        } else {
            RenderParams::audio_refined(wide)
        };
        p.seg_half_win_frac = HALF_WIN_FRACS[(k * 3) % HALF_WIN_FRACS.len()];
        p.seg_half_win_cap_ms = HALF_WIN_CAPS[(k + 1) % HALF_WIN_CAPS.len()];
        p.seg_dist_weight = DIST_WEIGHTS[(k * 2 + 1) % DIST_WEIGHTS.len()];
        p.seg_smooth_radius = SMOOTH_RADII[k % SMOOTH_RADII.len()];
        let tl = TRUST_LEADS[(k * 3 + 1) % TRUST_LEADS.len()];
        p.trust_lead_ms = tl;
        p.seq_cv_trust_lead_ms = tl;
        p.offset_lead_ms = OFFSET_LEADS[k % OFFSET_LEADS.len()];
        p.seq_first_lead_ms = p.offset_lead_ms;

        let ms = MARGIN_SCALES[(k * 2) % MARGIN_SCALES.len()];
        p.cv_tune.margin_ms = (p.cv_tune.margin_ms * ms).clamp(25.0, 180.0);
        p.vcv_tune.margin_ms = (p.vcv_tune.margin_ms * ms).clamp(25.0, 180.0);
        p.seq_cv_margin_ms = (p.seq_cv_margin_ms * ms).clamp(25.0, 180.0);
        p.seq_vcv_margin_cons_ms = (p.seq_vcv_margin_cons_ms * ms).clamp(25.0, 180.0);
        p.seq_vcv_margin_vowel_ms = (p.seq_vcv_margin_vowel_ms * ms).clamp(25.0, 180.0);

        let od = OV_DELTAS[(k * 3 + 2) % OV_DELTAS.len()];
        p.cv_tune.overlap_ratio = (p.cv_tune.overlap_ratio + od).clamp(0.35, 0.95);
        p.vcv_tune.overlap_ratio = (p.vcv_tune.overlap_ratio + od).clamp(0.35, 0.95);
        p.seq_cv_overlap_ratio = (p.seq_cv_overlap_ratio + od).clamp(0.35, 0.95);
        p.seq_vcv_overlap_ratio = (p.seq_vcv_overlap_ratio + od).clamp(0.35, 0.95);

        let label = format!(
            "{}-tune-{}",
            if use_cal { "cal" } else { "audio" },
            pass_params.len() + 1
        );
        pass_params.push((p, label));
        k += 1;
    }
    pass_params
}

fn onset_anchor(f: &AudioFeatures, p: &RenderParams) -> Option<f64> {
    match p.onset_source {
        OnsetSource::Base => f.voiced_start_ms,
        // Refined passes keep the YIN vowel-body onset as the primary anchor
        // (VCV/CVVC timings depend on it). The spectral-flux peak is only a
        // fallback for takes without a stable YIN/energy onset (whisper or
        // noisy recordings); C+V English and Arpasing refine their own onsets
        // with flux explicitly.
        OnsetSource::Vowel => f
            .vowel_start_ms
            .or(f.voiced_start_ms)
            .or(f.energy_onset_ms)
            .or(f.flux_vowel_ms)
            .or(f.flux_onset_ms),
    }
}

/// The scoring anchor is the most reliable vowel onset available:
/// vowel-body onset, raw YIN onset, energy onset, then the spectral-flux
/// fallbacks (quiet/whisper/fricative banks).
fn scoring_anchor(f: &AudioFeatures) -> Option<f64> {
    f.vowel_start_ms
        .or(f.voiced_start_ms)
        .or(f.energy_onset_ms)
        .or(f.flux_vowel_ms)
        .or(f.flux_onset_ms)
}

fn trailing_cut(f: &AudioFeatures, p: &RenderParams) -> f64 {
    let trailing = (f.duration_ms - f.active_end_ms).max(0.0);
    if trailing - p.trailing_pad_ms > 10.0 {
        trailing - p.trailing_pad_ms
    } else {
        0.0
    }
}

fn clamp_cutoff(f: &AudioFeatures, offset_ms: f64, cutoff_ms: f64, min_len_ms: f64) -> u32 {
    let max_cut = (f.duration_ms - offset_ms - min_len_ms).max(0.0);
    cutoff_ms.max(0.0).min(max_cut).round() as u32
}

/// CV timing for a recording. UTAU `cutoff` is the distance trimmed from the
/// END of the WAV (not an absolute timestamp), so trailing silence is removed
/// by setting cutoff to trailing_silence - small pad.
fn base_timing(
    f: &AudioFeatures,
    has_consonant_hint: bool,
    p: &RenderParams,
    tune: &TimingTune,
) -> Timing {
    if f.silent {
        return Timing {
            offset: 0,
            consonant: 90,
            cutoff: 0,
            preutterance: 60,
            overlap: 30,
        };
    }
    let offset_ms = (f.active_start_ms - p.offset_lead_ms)
        .max(0.0)
        .min(f.duration_ms);
    let voiced = onset_anchor(f, p);
    let lead_ms = match voiced {
        Some(v) => (v - offset_ms).max(0.0),
        None => 0.0,
    };
    // Base requires a 25 ms lead before trusting the measured onset. Refined
    // passes trust a measured consonant lead from 8 ms when the alias already
    // tells us there is a consonant, so short consonants keep their real
    // preutterance instead of the 55 ms fallback.
    let voiced_late = if has_consonant_hint && p.refine_onset {
        voiced.is_some() && lead_ms >= p.trust_lead_ms
    } else {
        lead_ms >= 25.0
    };
    let has_consonant = has_consonant_hint || voiced_late;
    let (pre_ms, con_ms, ov_ms) = if has_consonant && voiced_late {
        let pre = lead_ms.clamp(tune.pre_min_ms, tune.pre_max_ms);
        // Consonant region extends past the vowel onset so sustained notes
        // stay inside the stretchable vowel body.
        let con = (pre + tune.margin_ms).clamp(pre + 8.0, tune.con_max_ms);
        let ov = (pre * tune.overlap_ratio)
            .clamp(tune.ov_min_ms, tune.ov_max_ms)
            .min(pre);
        (pre, con, ov)
    } else if !has_consonant_hint && p.vowel_anchor_lead && voiced.is_some() {
        // Vowel-only recording: the vowel starts at the measured onset, so
        // anchor preutterance there with the vowel-alias margin/overlap.
        let pre = lead_ms.clamp(8.0, 160.0);
        let con = (pre + p.vowel_margin_ms).clamp(pre + 8.0, tune.con_max_ms);
        let ov = (pre * p.vowel_overlap_ratio)
            .clamp(tune.ov_min_ms, tune.ov_max_ms)
            .min(pre);
        (pre, con, ov)
    } else if has_consonant {
        (
            p.cons_fallback_pre,
            p.cons_fallback_con,
            p.cons_fallback_ov,
        )
    } else {
        (
            p.vowel_fallback_pre,
            p.vowel_fallback_con,
            p.vowel_fallback_ov,
        )
    };
    let cutoff = clamp_cutoff(f, offset_ms, trailing_cut(f, p), con_ms + 40.0);
    let pre = pre_ms.round() as u32;
    Timing {
        offset: offset_ms.round() as u32,
        consonant: (con_ms.round() as u32).max(pre),
        cutoff,
        preutterance: pre,
        overlap: (ov_ms.round() as u32).min(pre),
    }
}

/// Timing for a vowel-only alias extracted from a CV recording: playback
/// starts at the voiced (vowel) onset and runs to the trimmed tail.
fn vowel_timing(f: &AudioFeatures, p: &RenderParams) -> Timing {
    if f.silent {
        return base_timing(f, false, p, &p.cv_tune);
    }
    let start = onset_anchor(f, p).unwrap_or(f.active_start_ms);
    let offset_ms = (start - p.vowel_offset_lead_ms)
        .max(0.0)
        .min(f.duration_ms);
    let pre = p.vowel_pre_ms;
    let con = pre + p.vowel_margin_ms;
    let ov = pre * p.vowel_overlap_ratio;
    let cutoff = clamp_cutoff(f, offset_ms, trailing_cut(f, p), con + 40.0);
    Timing {
        offset: offset_ms.round() as u32,
        consonant: con.round() as u32,
        cutoff,
        preutterance: pre.round() as u32,
        overlap: ov.round() as u32,
    }
}

/// Timing for an initial-consonant alias (`- k`): playback starts at the
/// active onset and is cut just after the consonant, before the vowel.
fn onset_timing(f: &AudioFeatures, p: &RenderParams) -> Timing {
    if f.silent {
        return base_timing(f, true, p, &p.cv_tune);
    }
    let offset_ms = (f.active_start_ms - p.offset_lead_ms)
        .max(0.0)
        .min(f.duration_ms);
    let consonant_end = onset_anchor(f, p)
        .map(|v| v + p.onset_voiced_tail_ms)
        .unwrap_or((offset_ms + p.onset_fallback_ms).min(f.active_end_ms));
    let playable =
        (consonant_end - offset_ms).clamp(p.onset_play_min_ms, p.onset_play_max_ms);
    let end_ms = (offset_ms + playable + p.onset_end_pad_ms).min(f.duration_ms);
    let cutoff = clamp_cutoff(f, offset_ms, f.duration_ms - end_ms, 30.0);
    let con = playable.clamp(p.onset_con_min_ms, p.onset_con_max_ms);
    let pre = (con * p.onset_pre_ratio).clamp(p.onset_pre_min_ms, con);
    let ov = (pre * p.onset_overlap_ratio).clamp(p.onset_ov_min_ms, pre);
    Timing {
        offset: offset_ms.round() as u32,
        consonant: con.round() as u32,
        cutoff,
        preutterance: pre.round() as u32,
        overlap: ov.round() as u32,
    }
}

fn oto_lines_from_bytes(bytes: &[u8]) -> Vec<String> {
    decode_text(bytes)
        .lines()
        .map(|l| l.trim_end_matches('\r').to_string())
        .filter(|l| !l.trim().is_empty())
        .collect()
}

fn existing_oto_lines(oto_path: &Path) -> Vec<String> {
    match fs::read(oto_path) {
        Ok(bytes) => oto_lines_from_bytes(&bytes),
        Err(_) => Vec::new(),
    }
}

fn line_filename(line: &str) -> Option<String> {
    let (file_part, _) = line.split_once('=')?;
    Some(file_part.trim().to_string())
}

/// Resolve the alias naming mode from `--format`/`--naming`, falling back to
/// the auto-detected bank script (kana -> Hiragana/Katakana, otherwise Romaji).
fn resolve_naming(opts: &Options, detected: Option<Script>) -> Naming {
    if let Some(n) = Naming::from_format(&opts.format) {
        return n;
    }
    match detected {
        Some(Script::Katakana) => Naming::Katakana,
        Some(Script::Hiragana) => Naming::Hiragana,
        _ => Naming::Romaji,
    }
}

/// Scripts used for base (CV / mora) aliases in emission order. Pure
/// `english` keeps the historical romaji fallback for parsed mora aliases.
fn naming_base_scripts(naming: Naming, roma_script: Script) -> Vec<Script> {
    match naming {
        Naming::Romaji | Naming::Kunrei | Naming::English => vec![roma_script],
        Naming::Hiragana => vec![Script::Hiragana],
        Naming::Katakana => vec![Script::Katakana],
        Naming::RomajiHiragana => vec![roma_script, Script::Hiragana],
        Naming::RomajiHiraganaKatakana => {
            vec![roma_script, Script::Hiragana, Script::Katakana]
        }
    }
}

fn resolve_vcv_style(opts: &Options, naming: Naming) -> u8 {
    match opts.vcv_alias {
        Some(v) => v.clamp(1, VCV_STYLE_MAX),
        None => match naming {
            Naming::Hiragana => 1,
            Naming::Katakana => 8,
            Naming::RomajiHiragana => 5,
            Naming::RomajiHiraganaKatakana => 12,
            Naming::Romaji | Naming::Kunrei | Naming::English => 2,
        },
    }
}

fn resolve_cvvc_style(opts: &Options, naming: Naming) -> u8 {
    match opts.cvvc_alias {
        Some(v) => v.clamp(1, CVVC_STYLE_MAX),
        None => match naming {
            Naming::Hiragana => 3,
            Naming::Katakana => 5,
            Naming::RomajiHiragana => 4,
            Naming::RomajiHiraganaKatakana => 7,
            Naming::English => 1,
            Naming::Romaji | Naming::Kunrei => 2,
        },
    }
}

fn contains_kana(s: &str) -> bool {
    s.chars().any(|c| {
        matches!(
            c as u32,
            0x3040..=0x309F | 0x30A0..=0x30FF | 0x31F0..=0x31FF | 0xFF66..=0xFF9F
        )
    })
}

fn existing_oto_aliases(root: &Path) -> Vec<String> {
    let oto_path = root.join("oto.ini");
    existing_oto_lines(&oto_path)
        .into_iter()
        .filter_map(|l| {
            l.split_once('=')
                .map(|(_, rest)| rest.split(',').next().unwrap_or("").trim().to_string())
        })
        .filter(|a| !a.is_empty())
        .collect()
}

/// Heuristic bank script detection: candidate aliases (index.csv / WAV
/// filenames) and any existing oto.ini aliases are counted by script. An
/// existing oto.ini is strong evidence of the bank's conventional aliases.
/// Katakana-only banks suggest Katakana; any hiragana presence suggests
/// Hiragana (classic banks often mix `ヴぁ`-style katakana with hiragana).
fn detect_bank_script(root: &Path, candidates: &[Candidate]) -> Option<Script> {
    let mut kana = 0usize;
    let mut ascii = 0usize;
    let mut hira_chars = 0usize;
    let mut kata_chars = 0usize;
    let mut count = |alias: &str| {
        if contains_kana(alias) {
            kana += 1;
            for ch in alias.chars() {
                let u = ch as u32;
                if matches!(u, 0x3041..=0x3096 | 0x309D..=0x309E) {
                    hira_chars += 1;
                } else if matches!(u, 0x30A1..=0x30F6 | 0x30FD..=0x30FE) {
                    kata_chars += 1;
                }
            }
        } else if alias.chars().any(|ch| ch.is_ascii_alphabetic()) {
            ascii += 1;
        }
    };
    for c in candidates {
        count(&c.alias_raw);
    }
    for a in existing_oto_aliases(root) {
        count(&a);
    }
    if kana > 0 && kana * 4 >= ascii.max(1) {
        if kata_chars > hira_chars {
            Some(Script::Katakana)
        } else {
            Some(Script::Hiragana)
        }
    } else {
        None
    }
}

/// Auto-detected alias naming suggestion shown in the interactive prompt.
fn detect_bank_naming(opts: &Options) -> Naming {
    let mut skipped = Vec::new();
    let wavs = scan_wavs(&opts.dir, &mut skipped);
    if wavs.is_empty() {
        return Naming::Romaji;
    }
    let (candidates, _) = build_candidates(&opts.dir, &wavs, &mut skipped);
    match detect_bank_script(&opts.dir, &candidates) {
        Some(Script::Katakana) => Naming::Katakana,
        Some(Script::Hiragana) => Naming::Hiragana,
        _ => Naming::Romaji,
    }
}

fn is_single_ascii(s: &str) -> bool {
    s.len() == 1 && s.as_bytes()[0].is_ascii_alphabetic()
}

fn is_vowel_or_n(s: &str) -> bool {
    matches!(s.to_ascii_lowercase().as_str(), "a" | "i" | "u" | "e" | "o" | "n")
}

/// Classify an alias as a CVVC-style boundary/phoneme alias
/// (`- k`, `k a`, `a k`, `a -`, `n k`, ...).
fn is_cvvc_shaped(alias: &str) -> bool {
    let t: Vec<&str> = alias.split_whitespace().collect();
    if t.len() != 2 {
        return false;
    }
    let (a, b) = (t[0], t[1]);
    if a == "-" {
        return is_single_ascii(b) && !is_vowel_or_n(b);
    }
    if b == "-" {
        return is_single_ascii(a) && is_vowel_or_n(a);
    }
    if is_vowel_or_n(a) {
        return is_single_ascii(b) && !is_vowel_or_n(b);
    }
    if is_single_ascii(a) && !is_vowel_or_n(a) {
        return is_single_ascii(b) && is_vowel_or_n(b);
    }
    false
}

/// Auto-detect the most likely oto.ini type for a voicebank folder. The
/// result is only a suggestion shown in the interactive prompt; the user
/// still chooses CV / VCV / CVVC before rendering.
fn detect_bank_type(opts: &Options) -> (OtoType, String) {
    let mut skipped = Vec::new();
    let wavs = scan_wavs(&opts.dir, &mut skipped);
    if wavs.is_empty() {
        return (OtoType::Cv, "no .wav files found yet".to_string());
    }
    let (candidates, _) = build_candidates(&opts.dir, &wavs, &mut skipped);

    let mut seq_count = 0usize;
    let mut seq_has_n = false;
    let mut seq_count_moras = 0usize;
    let mut vcv_count = 0usize;
    let mut cvvc_index = 0usize;
    let mut single_mora = 0usize;
    for c in &candidates {
        let raw = c.alias_raw.trim();
        let toks: Vec<&str> = raw.split_whitespace().collect();
        let mut seq_hit = false;
        if let Some(seq) = parse_mora_sequence(raw) {
            seq_count += 1;
            seq_count_moras += seq.len();
            if seq.iter().any(|m| m.romaji == "n") {
                seq_has_n = true;
            }
            seq_hit = true;
        }
        if !seq_hit {
            let is_dedicated_vcv = parse_vcv_alias(raw).is_some()
                && (toks.len() >= 2 || raw.starts_with('-') || raw.starts_with('_'));
            if is_dedicated_vcv {
                vcv_count += 1;
            }
            if parse_mora(raw).is_some() {
                single_mora += 1;
            }
            if c.from_index && is_cvvc_shaped(raw) {
                cvvc_index += 1;
            }
        }
    }

    let mut oto_cvvc = 0usize;
    let mut oto_vcv = 0usize;
    for a in existing_oto_aliases(&opts.dir) {
        if is_cvvc_shaped(&a) {
            oto_cvvc += 1;
        } else if let Some(v) = parse_vcv_alias(&a) {
            let toks: Vec<&str> = a.split_whitespace().collect();
            if toks.len() >= 2 && (toks[1] == v.mora.kana || toks[1] == v.mora.romaji || toks.len() == 3)
            {
                oto_vcv += 1;
            }
        }
    }

    let path_lower = opts.dir.to_string_lossy().to_ascii_lowercase();
    let has_path = |needle: &str| {
        path_lower
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|p| p == needle)
    };

    // C+V English (ARPAbet) banks: consonant takes (`b-ax-b`), vowel
    // recordings (`aa`), diphthongs and V-C blends. Strong markers must
    // dominate so Japanese banks (including romaji CV) are never mistaken
    // for C+V English. Folder hints accept `English`, `CPV` and a literal
    // `C+V` (which the token splitter above cannot see because of `+`).
    {
        let stems: Vec<&str> = candidates.iter().map(|c| c.alias_raw.trim()).collect();
        let score = crate::otogen_english::cv_english_bank_score(&stems);
        let has_cpv_hint = has_path("cpv") || path_lower.contains("c+v");
        let is_english_bank = (score.strong >= 6 && score.strong * 4 >= score.total)
            || (score.strong >= 3 && score.strong * 2 >= score.total && has_path("english"))
            || (score.matched >= 6 && score.strong >= 2 && has_cpv_hint);
        if is_english_bank {
            return (
                OtoType::CvEnglish,
                format!(
                    "ARPAbet recordings detected: {} of {} stems match, {} strong markers",
                    score.matched, score.total, score.strong
                ),
            );
        }
    }

    // Arpasing (word-based ARPAbet English): continuous phoneme streams
    // joined by `_`. Detection needs unambiguous streams (>= 4 tokens) so
    // C+V English blends (`aa_r`) and Japanese `_`-separated VCV names
    // (`a_ka`) never trigger it; those stems do not parse at all.
    {
        let stems: Vec<&str> = candidates.iter().map(|c| c.alias_raw.trim()).collect();
        let score = crate::otogen_arpasing::arpasing_bank_score(&stems);
        if score.strong >= 2 && score.strong * 2 >= score.matched {
            return (
                OtoType::Arpasing,
                format!(
                    "word-based Arpasing recordings detected: {} of {} stems parse as ARPAbet streams, {} long streams",
                    score.matched, score.total, score.strong
                ),
            );
        }
    }

    // Chinese CVVC (pinyin syllable chains): `_ba_pa_ma_fa_...` style
    // recordings. Long pinyin chains (>= 4 syllables) plus `IN`/`OUT`/`L`/`R`
    // colour files make the detection unambiguous; a few stray CVVC-shaped
    // aliases cannot reach the thresholds.
    {
        let stems: Vec<&str> = candidates.iter().map(|c| c.alias_raw.trim()).collect();
        let score = crate::otogen_chinese::chinese_bank_score(&stems);
        let path_cn = has_path("chinese") || has_path("cn") || has_path("zh");
        if (score.chains >= 3 && score.chains * 2 >= score.matched)
            || (score.chains >= 1 && score.inout >= 1 && path_cn)
        {
            return (
                OtoType::ChineseCvvc,
                format!(
                    "Chinese CVVC recordings detected: {} of {} stems parse as pinyin syllable chains, {} long chains, {} IN/OUT colour files",
                    score.matched, score.total, score.chains, score.inout
                ),
            );
        }
    }

    if oto_cvvc > 0 && oto_cvvc >= oto_vcv / 2 {
        return (
            OtoType::Cvvc,
            format!(
                "existing oto.ini uses CVVC-style aliases (- k, a k, a -, ...; {} matches)",
                oto_cvvc
            ),
        );
    }
    if has_path("cvvc") {
        return (OtoType::Cvvc, "folder name/path mentions CVVC".to_string());
    }
    if has_path("vcv") {
        return (OtoType::Vcv, "folder name/path mentions VCV".to_string());
    }
    if vcv_count > 0 && vcv_count >= single_mora && seq_count == 0 {
        return (
            OtoType::Vcv,
            format!("{} VCV-shaped alias recording(s) detected", vcv_count),
        );
    }
    if oto_vcv > oto_cvvc && oto_vcv > 0 {
        return (
            OtoType::Vcv,
            format!("existing oto.ini uses VCV-style aliases ({} matches)", oto_vcv),
        );
    }
    if cvvc_index > 0 {
        return (
            OtoType::Cvvc,
            format!("index.csv contains {} CVVC phoneme alias(es)", cvvc_index),
        );
    }
    if seq_count > 0 {
        if seq_has_n {
            return (
                OtoType::Cvvc,
                format!(
                    "{} multi-mora recording(s) (separated or kana sequence; {} moras, CVVC-style N row)",
                    seq_count, seq_count_moras
                ),
            );
        }
        return (
            OtoType::Vcv,
            format!(
                "{} multi-mora recording(s) (separated or kana sequence; {} moras)",
                seq_count, seq_count_moras
            ),
        );
    }
    if single_mora > 0 {
        return (
            OtoType::Cv,
            format!("{} single-mora recording(s) detected", single_mora),
        );
    }
    (OtoType::Cv, "default suggestion".to_string())
}

fn kind_flags(kind: OtoType) -> (bool, bool) {
    match kind {
        OtoType::Cv => (false, false),
        OtoType::Vcv => (true, false),
        OtoType::Cvvc => (false, true),
        OtoType::VcvCvvc => (true, true),
        // English ARPAbet and Chinese CVVC styles use their own alias
        // plans, never the Japanese VCV/CVVC expansion.
        OtoType::CvEnglish | OtoType::Arpasing | OtoType::ChineseCvvc => (false, false),
    }
}

/// Scripts included by one VCV / CVVC alias style.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct StyleFlags {
    hira: bool,
    kata: bool,
    roma: bool,
    phon: bool,
}

impl StyleFlags {
    const fn new(hira: bool, kata: bool, roma: bool, phon: bool) -> Self {
        Self {
            hira,
            kata,
            roma,
            phon,
        }
    }
}

/// VCV style flags. 1..7 keep the classic meanings; 8..15 add Katakana and
/// combined Hiragana+Katakana / Romaji+Hiragana+Katakana sets.
fn style_vcv_flags(style: u8) -> StyleFlags {
    match style {
        1 => StyleFlags::new(true, false, false, false),
        2 => StyleFlags::new(false, false, true, false),
        3 => StyleFlags::new(false, false, false, true),
        4 => StyleFlags::new(false, false, true, true),
        5 => StyleFlags::new(true, false, true, false),
        6 => StyleFlags::new(true, false, false, true),
        7 => StyleFlags::new(true, false, true, true),
        8 => StyleFlags::new(false, true, false, false),
        9 => StyleFlags::new(false, true, false, true),
        10 => StyleFlags::new(true, true, false, false),
        11 => StyleFlags::new(true, true, false, true),
        12 => StyleFlags::new(true, true, true, false),
        13 => StyleFlags::new(true, true, true, true),
        14 => StyleFlags::new(false, true, true, false),
        _ => StyleFlags::new(false, true, true, true), // 15
    }
}

/// CVVC style flags. 1..4 keep the classic meanings; 5..8 add Katakana.
fn style_cvvc_flags(style: u8) -> StyleFlags {
    match style {
        1 => StyleFlags::new(false, false, false, true),
        2 => StyleFlags::new(false, false, true, true),
        3 => StyleFlags::new(true, false, false, true),
        4 => StyleFlags::new(true, false, true, true),
        5 => StyleFlags::new(false, true, false, true),
        6 => StyleFlags::new(true, true, false, true),
        7 => StyleFlags::new(true, true, true, true),
        _ => StyleFlags::new(false, true, true, true), // 8
    }
}

/// True for breath / inhale recordings (息, 吸, br, brN, `br V`, breath, ...).
fn is_breath_stem(s: &str) -> bool {
    let t = s.trim();
    if t.contains('息') || t.contains('吸') {
        return true;
    }
    let low = t.to_ascii_lowercase();
    if low.starts_with("br ") || low.starts_with("breath") || low == "br" {
        return true;
    }
    // `br1`..`br5`, `brr`, ...
    if low.len() >= 2
        && low.starts_with("br")
        && low[2..].chars().all(|c| c.is_ascii_digit() || c == 'r')
    {
        return true;
    }
    false
}

/// `あ息` / `a息` / `ア息` end-breath stems: a single vowel (romaji, hiragana
/// or katakana) directly followed by 息. Returns the romaji vowel.
fn breath_end_vowel(s: &str) -> Option<&'static str> {
    let t = s.trim();
    let pos = t.find('息')?;
    if pos == 0 {
        return None;
    }
    let head = &t[..pos];
    if head.contains('息') || head.contains('吸') || head.chars().any(|c| c.is_whitespace()) {
        return None;
    }
    crate::otogen_mora::vowel_from_token(head)
}

/// Base aliases for one candidate in every enabled script. Explicit
/// single-token aliases are rendered in each selected script (e.g. `shi` ->
/// `し`/`シ`, `si` -> `すぃ`/`スィ`, `か` -> `ka`/`カ`). Explicit multi-token
/// aliases such as `k a` are kept verbatim and unknown aliases fall back to
/// the raw base alias. Breath recordings follow real-bank conventions
/// instead: leading `_`/`-` separators are stripped (`_息1.wav` -> `息1`) and
/// a vowel+息 end-breath is rendered per selected script (`あ息` / `a息` /
/// `ア息`).
fn ctx_base_aliases(ctx: &CandCtx, scripts: &[Script]) -> Vec<String> {
    let raw = ctx.alias_raw.trim();
    if let Some(v) = breath_end_vowel(raw) {
        let mut out: Vec<String> = Vec::new();
        for &script in scripts {
            let a = format!("{}息", crate::otogen_mora::vowel_text(v, script));
            if !a.is_empty() && !out.contains(&a) {
                out.push(a);
            }
        }
        if !out.is_empty() {
            return out;
        }
    }
    if is_breath_stem(raw) {
        let stripped = raw.trim_start_matches(['_', '-']).trim();
        let base = if stripped.is_empty() { raw } else { stripped };
        return vec![normalize_alias(base, "sample")];
    }
    let is_multi_token = ctx.alias_raw.split_whitespace().count() > 1;
    if ctx.from_index && is_multi_token {
        return vec![normalize_alias(&ctx.alias_raw, "sample")];
    }
    if let Some(m) = &ctx.mora {
        let mut out: Vec<String> = Vec::new();
        for &script in scripts {
            let a = m.display(script);
            if !a.is_empty() && !out.contains(&a) {
                out.push(a);
            }
        }
        if !out.is_empty() {
            return out;
        }
    }
    vec![normalize_alias(&ctx.alias_raw, "sample")]
}

fn unique_base_alias(base_with_suffix: &str, used: &mut HashSet<String>) -> String {
    if !used.contains(base_with_suffix) {
        return base_with_suffix.to_string();
    }
    let mut n = 1u32;
    loop {
        n += 1;
        let cand = format!("{}_{}", base_with_suffix, n);
        if !used.contains(&cand) {
            return cand;
        }
    }
}

/// Mora romaji spelling for the active romaji script (Hepburn or Kunrei).
fn mora_roma(mora: &Mora, roma_script: Script) -> String {
    if roma_script == Script::Kunrei {
        mora.kunrei()
    } else {
        mora.romaji.clone()
    }
}

/// Consonant token used by phoneme aliases (`- k`, `k a`, `a k`). Kunrei
/// naming derives it from the Kunrei spelling so `し` becomes `s` (`si`).
fn mora_phoneme_consonant(mora: &Mora, roma_script: Script) -> String {
    if roma_script == Script::Kunrei {
        let r = mora.kunrei();
        if let Some(v) = mora.vowel() {
            if r.len() > v.len() && r.ends_with(v) {
                return r[..r.len() - v.len()].to_string();
            }
        }
    }
    mora.consonant.clone()
}

/// Render a preceding-sound token (`-`, `n` or a vowel) for VCV aliases.
///
/// Standard UTAU VCV banks spell the preceding vowel in romaji even when the
/// mora part is hiragana/katakana (`a あ`, `i か`, `n か`, `- か`). Kana
/// prefixes such as `あ あ` are not looked up by UTAU/OpenUtau VCV
/// phonemizers, so the prefix is always romaji (`-`, `a e i o u`, `n`).
fn prev_text(prev: &str, _script: Script) -> String {
    prev.to_string()
}

/// All aliases for one VCV transition in the scripts enabled by a VCV style.
fn vcv_alias_texts(
    prev: Option<&str>,
    mora: &Mora,
    style: StyleFlags,
    roma_script: Script,
) -> Vec<String> {
    let mut out = Vec::new();
    let p_roma = prev.unwrap_or("-");
    if style.hira {
        let p = match prev {
            None => "-".to_string(),
            Some(p) => prev_text(p, Script::Hiragana),
        };
        out.push(format!("{} {}", p, mora.kana));
    }
    if style.kata {
        let p = match prev {
            None => "-".to_string(),
            Some(p) => prev_text(p, Script::Katakana),
        };
        out.push(format!("{} {}", p, mora.katakana()));
    }
    if style.roma {
        out.push(format!("{} {}", p_roma, mora_roma(mora, roma_script)));
    }
    if style.phon {
        let alias = if mora.has_consonant() {
            let cons = mora_phoneme_consonant(mora, roma_script);
            match mora.vowel() {
                Some(v) => format!("{} {} {}", p_roma, cons, v),
                None => format!("{} {}", p_roma, cons),
            }
        } else {
            match mora.vowel() {
                Some(v) => format!("{} {}", p_roma, v),
                None => format!("{} {}", p_roma, mora_roma(mora, roma_script)),
            }
        };
        out.push(alias);
    }
    out
}

/// Strict VCV transition aliases for a reference mora (style-dependent).
fn emit_vcv(
    sink: &mut GenSink,
    wav_index: usize,
    mora: &Mora,
    style: StyleFlags,
    roma_script: Script,
    timing: Timing,
) {
    // Japanese VCV includes the moraic nasal `n` (ん) as a preceding sound.
    let prevs: [Option<&str>; 7] = [
        None,
        Some(VOWELS[0]),
        Some(VOWELS[1]),
        Some(VOWELS[2]),
        Some(VOWELS[3]),
        Some(VOWELS[4]),
        Some("n"),
    ];
    for prev in prevs {
        for alias in vcv_alias_texts(prev, mora, style, roma_script) {
            sink.push(wav_index, &alias, timing, 0, TimingRole::Base);
        }
    }
}

/// Dedicated VCV recording aliases (e.g. `a_ka.wav`, `_shi.wav`, `n_ka.wav`,
/// or an index.csv alias such as `a k a`) rendered in the selected VCV style
/// instead of expanding all preceding sounds.
fn vcv_dedicated_aliases(vcv: &VcvAlias, style: StyleFlags, roma_script: Script) -> Vec<String> {
    vcv_alias_texts(Some(&vcv.prev), &vcv.mora, style, roma_script)
}

#[allow(clippy::too_many_arguments)]
fn emit_cvvc(
    sink: &mut GenSink,
    wav_index: usize,
    mora: &Mora,
    style: StyleFlags,
    roma_script: Script,
    exclude: bool,
    base_t: Timing,
    vow_t: Timing,
    ons_t: Timing,
) {
    let roma = mora_roma(mora, roma_script);
    let Some(v) = mora.vowel() else {
        // Consonant-only mora such as "n".
        let mut alt = false;
        if style.hira {
            sink.push(wav_index, &mora.kana, base_t, 0, TimingRole::Base);
            alt = true;
        }
        if style.kata {
            sink.push(wav_index, &mora.katakana(), base_t, 0, TimingRole::Base);
            alt = true;
        }
        if style.roma {
            sink.push(wav_index, &roma, base_t, 0, TimingRole::Base);
            alt = true;
        }
        let cons = mora_phoneme_consonant(mora, roma_script);
        if style.phon && !(exclude && alt) {
            sink.push(wav_index, &cons, base_t, 0, TimingRole::Base);
        }
        if mora.has_consonant() {
            sink.push(
                wav_index,
                &format!("- {}", cons),
                ons_t,
                0,
                TimingRole::Onset,
            );
        }
        return;
    };

    if !mora.has_consonant() {
        // Vowel-only recording: full alias / standalone vowel alias coincide.
        let vp = 2;
        let mut alt = false;
        if style.hira {
            sink.push(wav_index, &mora.kana, base_t, vp, TimingRole::Base);
            alt = true;
        }
        if style.kata {
            sink.push(wav_index, &mora.katakana(), base_t, vp, TimingRole::Base);
            alt = true;
        }
        if style.roma {
            sink.push(wav_index, &roma, base_t, vp, TimingRole::Base);
        } else if style.phon && !(exclude && alt) {
            sink.push(wav_index, &roma, base_t, vp, TimingRole::Base);
        }
        sink.push(
            wav_index,
            &format!("{} -", v),
            vow_t,
            vp,
            TimingRole::Vowel,
        );
        return;
    }

    // CV recording: consonant + vowel transition aliases.
    let vp = 1;
    let cons = mora_phoneme_consonant(mora, roma_script);
    let mut alt = false;
    if style.hira {
        sink.push(wav_index, &mora.kana, base_t, 0, TimingRole::Base);
        alt = true;
    }
    if style.kata {
        sink.push(wav_index, &mora.katakana(), base_t, 0, TimingRole::Base);
        alt = true;
    }
    if style.roma {
        sink.push(wav_index, &roma, base_t, 0, TimingRole::Base);
        alt = true;
    }
    if style.phon && !(exclude && alt) {
        sink.push(
            wav_index,
            &format!("{} {}", cons, v),
            base_t,
            0,
            TimingRole::Base,
        );
    }

    // Standalone vowel alias (owned by a vowel-only recording when present).
    let mut alt_v = false;
    if style.hira {
        sink.push(
            wav_index,
            &vowel_text(v, Script::Hiragana),
            vow_t,
            vp,
            TimingRole::Vowel,
        );
        alt_v = true;
    }
    if style.kata {
        sink.push(
            wav_index,
            &vowel_text(v, Script::Katakana),
            vow_t,
            vp,
            TimingRole::Vowel,
        );
        alt_v = true;
    }
    if style.roma {
        sink.push(wav_index, v, vow_t, vp, TimingRole::Vowel);
    } else if style.phon && !(exclude && alt_v) {
        sink.push(wav_index, v, vow_t, vp, TimingRole::Vowel);
    }

    // Initial consonant and trailing vowel boundary aliases.
    sink.push(
        wav_index,
        &format!("- {}", cons),
        ons_t,
        0,
        TimingRole::Onset,
    );
    sink.push(
        wav_index,
        &format!("{} -", v),
        vow_t,
        vp,
        TimingRole::Vowel,
    );
}

/// Split a multi-mora recording into `count` `(start_ms, end_ms)` segments
/// inside its active region, snapping internal boundaries to nearby RMS energy
/// dips around uniform beat spacing.
fn segment_mora_audio(f: &AudioFeatures, count: usize, p: &RenderParams) -> Vec<(f64, f64)> {
    if count == 0 {
        return Vec::new();
    }
    if count == 1 {
        return vec![(f.active_start_ms, f.active_end_ms)];
    }
    let (start, end) = if f.silent || f.active_end_ms <= f.active_start_ms {
        (0.0, f.duration_ms)
    } else {
        (f.active_start_ms, f.active_end_ms)
    };
    let span = (end - start).max(1.0);
    let step = span / count as f64;

    if f.silent || f.rms.is_empty() || f.peak_rms <= 0.0 || f.frame_ms <= 0.0 {
        return (0..count)
            .map(|i| (start + i as f64 * step, start + (i + 1) as f64 * step))
            .collect();
    }

    let half_win = (step * p.seg_half_win_frac).min(p.seg_half_win_cap_ms);
    let min_seg = (step * p.seg_min_seg_frac).max(p.seg_min_seg_ms);
    if p.seg_dp {
        if let Some(bounds) = segment_units_dp(f, count, start, end, half_win, min_seg, p.seg_dist_weight, p.seg_smooth_radius) {
            return (0..count).map(|i| (bounds[i], bounds[i + 1])).collect();
        }
    }
    segment_units_greedy(f, count, start, end, half_win, min_seg, p.seg_dist_weight, p.seg_smooth_radius)
        .map(|b| (0..count).map(|i| (b[i], b[i + 1])).collect())
        .unwrap_or_else(|| {
            (0..count)
                .map(|i| (start + i as f64 * step, start + (i + 1) as f64 * step))
                .collect()
        })
}

/// Greedy per-boundary dip search (the original segmentation): each boundary
/// is placed at the quietest frame near the uniform grid position, left to
/// right. Kept verbatim as the base-pass path so low-effort output stays
/// byte-identical to earlier releases.
#[allow(clippy::too_many_arguments)]
fn segment_units_greedy(
    f: &AudioFeatures,
    count: usize,
    start: f64,
    end: f64,
    half_win: f64,
    min_seg: f64,
    dist_weight: f64,
    smooth_radius: usize,
) -> Option<Vec<f64>> {
    let n = f.rms.len();
    let rad = smooth_radius.max(1);
    let mut smooth = vec![0.0f64; n];
    for i in 0..n {
        let a = i.saturating_sub(rad);
        let b = (i + rad + 1).min(n);
        let sum: f64 = f.rms[a..b].iter().sum();
        smooth[i] = sum / (b - a) as f64;
    }

    let step = (end - start).max(1.0) / count as f64;
    let mut bounds = Vec::with_capacity(count + 1);
    bounds.push(start);
    for i in 1..count {
        let center = start + i as f64 * step;
        let prev = *bounds.last().unwrap_or(&start);
        let lo = (center - half_win).max(prev + min_seg);
        let hi = (center + half_win).min(end - min_seg * (count - i) as f64);
        let best = if hi <= lo {
            center.clamp(prev, end)
        } else {
            let fi_lo = ((lo / f.frame_ms).floor() as usize).min(n - 1);
            let fi_hi = ((hi / f.frame_ms).ceil() as usize).min(n - 1);
            let mut best_t = center.clamp(lo, hi);
            let mut best_score = f64::INFINITY;
            for fi in fi_lo..=fi_hi {
                let t = (fi as f64 + 0.5) * f.frame_ms;
                let norm_e = smooth[fi] / f.peak_rms;
                let dist = (t - center) / half_win.max(1.0);
                let score = norm_e + dist_weight * dist * dist;
                if score < best_score {
                    best_score = score;
                    best_t = t;
                }
            }
            best_t.clamp(lo, hi)
        };
        bounds.push(best);
    }
    bounds.push(end);
    Some(bounds)
}

/// Globally optimal (Viterbi) boundary placement for multi-token
/// recordings: choose the `count - 1` internal boundaries that jointly
/// minimize dip energy plus grid deviation plus step irregularity, with
/// monotonic boundaries and a minimum unit length. Fixes the greedy search
/// when two boundaries compete for the same dip, or one noisy frame deflects
/// a boundary. `O(count * K^2)` in the number of candidate frames `K`.
#[allow(clippy::too_many_arguments)]
fn segment_units_dp(
    f: &AudioFeatures,
    count: usize,
    start: f64,
    end: f64,
    half_win: f64,
    min_seg: f64,
    dist_weight: f64,
    smooth_radius: usize,
) -> Option<Vec<f64>> {
    if count < 2 || f.frame_ms <= 0.0 || f.rms.is_empty() || f.peak_rms <= 0.0 {
        return None;
    }
    let n = f.rms.len();
    let rad = smooth_radius.max(1);
    let mut smooth = vec![0.0f64; n];
    for i in 0..n {
        let a = i.saturating_sub(rad);
        let b = (i + rad + 1).min(n);
        let sum: f64 = f.rms[a..b].iter().sum();
        smooth[i] = sum / (b - a) as f64;
    }

    let span = (end - start).max(1.0);
    let step = span / count as f64;
    let half_win = half_win.max(f.frame_ms);
    let min_seg = min_seg.max(f.frame_ms);

    // Candidate frames per boundary, clipped to the recording and to the
    // global monotonicity envelope.
    let nb = count - 1;
    let mut cands: Vec<Vec<usize>> = Vec::with_capacity(nb);
    for i in 1..=nb {
        let center = start + i as f64 * step;
        let lo = (center - half_win).max(start + min_seg).max(0.0);
        let hi = (center + half_win)
            .min(end - min_seg * (count - i) as f64)
            .min(f.duration_ms);
        if hi <= lo {
            return None;
        }
        let fi_lo = ((lo / f.frame_ms).floor() as usize).min(n.saturating_sub(1));
        let fi_hi = ((hi / f.frame_ms).ceil() as usize).min(n.saturating_sub(1));
        if fi_hi < fi_lo {
            return None;
        }
        cands.push((fi_lo..=fi_hi).collect());
    }
    if cands.iter().any(|c| c.is_empty()) {
        return None;
    }

    // Node cost: dip energy + deviation from the uniform grid position.
    let node_cost = |bi: usize, fi: usize| -> f64 {
        let t = (fi as f64 + 0.5) * f.frame_ms;
        let center = start + (bi + 1) as f64 * step;
        let norm_e = smooth[fi] / f.peak_rms;
        let dist = (t - center) / half_win;
        norm_e + dist_weight * dist * dist
    };
    // Transition cost: keep the inter-boundary step near the grid step so
    // the boundary sequence stays rhythmically plausible.
    let min_seg_f = (min_seg / f.frame_ms).ceil().max(1.0);
    let trans_cost = |fa: usize, fb: usize| -> f64 {
        let delta = fb as f64 - fa as f64;
        if delta < min_seg_f {
            return f64::INFINITY;
        }
        let expected = step / f.frame_ms;
        0.2 * dist_weight * ((delta - expected) / expected.max(1.0)).powi(2)
    };

    // Viterbi over boundaries. Each boundary level has its own candidate
    // count, so every row must be sized from that level (not from row 0).
    let mut dp: Vec<Vec<f64>> = cands
        .iter()
        .map(|c| vec![f64::INFINITY; c.len()])
        .collect();
    let mut back: Vec<Vec<usize>> = cands.iter().map(|c| vec![0usize; c.len()]).collect();
    for (k, &fi) in cands[0].iter().enumerate() {
        dp[0][k] = node_cost(0, fi);
    }
    for bi in 1..nb {
        for (k, &fi) in cands[bi].iter().enumerate() {
            let nc = node_cost(bi, fi);
            let mut best = f64::INFINITY;
            let mut best_j = 0usize;
            for (j, &fj) in cands[bi - 1].iter().enumerate() {
                if dp[bi - 1][j].is_infinite() {
                    continue;
                }
                let c = dp[bi - 1][j] + trans_cost(fj, fi);
                if c < best {
                    best = c;
                    best_j = j;
                }
            }
            dp[bi][k] = if best.is_infinite() { f64::INFINITY } else { best + nc };
            back[bi][k] = best_j;
        }
    }
    // Termination: last boundary must leave room for the final unit.
    let mut best_k = 0usize;
    let mut best_cost = f64::INFINITY;
    for (k, &fi) in cands[nb - 1].iter().enumerate() {
        let last_frame = ((end / f.frame_ms).floor() as usize).min(n.saturating_sub(1));
        let c = dp[nb - 1][k]
            + if ((last_frame - fi) as f64) < min_seg_f * 0.5 {
                f64::INFINITY
            } else {
                0.0
            };
        if c < best_cost {
            best_cost = c;
            best_k = k;
        }
    }
    if best_cost.is_infinite() {
        return None;
    }

    let mut frames = vec![0usize; nb];
    let mut k = best_k;
    for bi in (0..nb).rev() {
        frames[bi] = cands[bi][k];
        k = back[bi][k];
    }
    for w in frames.windows(2) {
        if w[1] <= w[0] {
            return None; // non-monotonic; caller falls back to greedy
        }
    }

    let mut bounds = Vec::with_capacity(count + 1);
    bounds.push(start);
    for &fi in &frames {
        bounds.push((fi as f64 + 0.5) * f.frame_ms);
    }
    bounds.push(end);
    Some(bounds)
}

fn local_voiced_onset_ms(f: &AudioFeatures, seg_start: f64, seg_end: f64) -> Option<f64> {
    if f.f0.is_empty() || f.f0_hop_ms <= 0.0 {
        return None;
    }
    let search_end = (seg_start + ((seg_end - seg_start) * 0.55).min(260.0)).min(seg_end);
    let mut i = ((seg_start / f.f0_hop_ms).floor() as usize).min(f.f0.len());
    let i_end = ((search_end / f.f0_hop_ms).ceil() as usize).min(f.f0.len());
    while i < i_end {
        if f.f0[i] > 0.0 {
            let ok1 = i + 1 >= f.f0.len() || f.f0[i + 1] > 0.0;
            if ok1 {
                return Some((i as f64 * f.f0_hop_ms).clamp(seg_start, seg_end));
            }
        }
        i += 1;
    }
    None
}

fn seq_mora_timing(
    f: &AudioFeatures,
    seg_start: f64,
    seg_end: f64,
    is_first: bool,
    has_cons: bool,
    p: &RenderParams,
) -> Timing {
    let offset_ms = if is_first {
        (seg_start - p.seq_first_lead_ms)
            .max(0.0)
            .min(f.duration_ms)
    } else {
        seg_start.max(0.0).min(f.duration_ms)
    };
    let seg_len = (seg_end - offset_ms).max(40.0);
    let lead_ms = local_voiced_onset_ms(f, seg_start, seg_end)
        .map(|v| (v - offset_ms).max(0.0))
        .unwrap_or(0.0);
    let (pre_ms, con_ms, ov_ms) = if has_cons && lead_ms >= p.seq_cv_trust_lead_ms {
        let pre = lead_ms.clamp(
            p.seq_cv_pre_min_ms,
            (seg_len * 0.45).max(40.0).min(p.seq_cv_pre_max_ms),
        );
        let con = (pre + p.seq_cv_margin_ms).clamp(
            pre + 8.0,
            (seg_len * 0.75).max(pre + 8.0).min(p.seq_cv_con_max_ms),
        );
        let ov = (pre * p.seq_cv_overlap_ratio)
            .clamp(p.seq_cv_ov_min_ms, p.seq_cv_ov_max_ms)
            .min(pre);
        (pre, con, ov)
    } else if has_cons {
        let pre = p.seq_cv_short_pre_ms.min(seg_len * 0.35);
        let con = (pre + p.seq_cv_short_margin_ms)
            .clamp(pre + 8.0, (seg_len * 0.7).max(pre + 8.0));
        let ov = (pre * p.seq_cv_short_overlap_ratio).clamp(10.0, pre);
        (pre, con, ov)
    } else {
        let pre = p.seq_vowel_pre_ms.min(seg_len * 0.35);
        let con = (pre + p.seq_vowel_margin_ms)
            .clamp(pre + 8.0, (seg_len * 0.65).max(pre + 8.0));
        let ov = (pre * p.seq_vowel_overlap_ratio).clamp(10.0, pre);
        (pre, con, ov)
    };
    let cutoff = clamp_cutoff(
        f,
        offset_ms,
        f.duration_ms - seg_end,
        (con_ms + 30.0).min(seg_len * 0.9),
    );
    let pre = pre_ms.round() as u32;
    Timing {
        offset: offset_ms.round() as u32,
        consonant: (con_ms.round() as u32).max(pre),
        cutoff,
        preutterance: pre,
        overlap: (ov_ms.round() as u32).min(pre),
    }
}

fn seq_vcv_timing(
    f: &AudioFeatures,
    prev_start: f64,
    seg_start: f64,
    seg_end: f64,
    is_first: bool,
    has_cons: bool,
    p: &RenderParams,
) -> Timing {
    if is_first {
        return seq_mora_timing(f, seg_start, seg_end, true, has_cons, p);
    }
    // Classic VCV transition: the alias starts inside the PREVIOUS mora
    // (so it contains that vowel's tail) and its preutterance lands on the
    // CURRENT mora's onset (typical VCV preutterances are 160-300 ms,
    // spanning the whole previous mora). Anchoring at `seg_start - pad`
    // instead produced tiny ~50 ms preutterances and shifted every VCV
    // offset too late.
    let onset = local_voiced_onset_ms(f, seg_start, seg_end)
        .or_else(|| local_flux_onset_ms(f, seg_start, seg_end))
        .unwrap_or(seg_start)
        .clamp(prev_start.max(0.0), f.duration_ms);
    let prev_span = (onset - prev_start).max(1.0);
    let lead = (prev_span * 0.22).min(p.seq_vcv_prepad_max_ms);
    let offset_ms = (prev_start + lead).max(0.0).min(onset);
    let pre_ms = (onset - offset_ms).clamp(p.seq_vcv_pre_min_ms, p.seq_vcv_pre_max_ms);
    let ov_ms = (pre_ms * p.seq_vcv_overlap_ratio)
        .clamp(p.seq_vcv_ov_min_ms, pre_ms);
    let seg_len = (seg_end - offset_ms).max(40.0);
    let extra = if has_cons {
        p.seq_vcv_margin_cons_ms
    } else {
        p.seq_vcv_margin_vowel_ms
    };
    let con_ms = (pre_ms + extra).clamp(
        pre_ms + 8.0,
        (seg_len * 0.9).max(pre_ms + 8.0).min(p.seq_vcv_con_max_ms),
    );
    let cutoff = clamp_cutoff(
        f,
        offset_ms,
        f.duration_ms - seg_end,
        (con_ms + 20.0).min(seg_len * 0.9),
    );
    let pre = pre_ms.round() as u32;
    Timing {
        offset: offset_ms.round() as u32,
        consonant: (con_ms.round() as u32).max(pre),
        cutoff,
        preutterance: pre,
        overlap: (ov_ms.round() as u32).min(pre),
    }
}

fn seq_onset_timing(
    f: &AudioFeatures,
    seg_start: f64,
    seg_end: f64,
    p: &RenderParams,
) -> Timing {
    let offset_ms = (seg_start - p.seq_first_lead_ms)
        .max(0.0)
        .min(f.duration_ms);
    let seg_len = (seg_end - offset_ms).max(40.0);
    let consonant_end = local_voiced_onset_ms(f, seg_start, seg_end)
        .map(|v| v + p.onset_voiced_tail_ms)
        .unwrap_or((offset_ms + p.seq_onset_fallback_ms).min(seg_end));
    let playable = (consonant_end - offset_ms).clamp(
        p.seq_onset_play_min_ms,
        (seg_len * 0.45).max(40.0).min(p.seq_onset_play_max_ms),
    );
    let end_ms = (offset_ms + playable + p.seq_onset_end_pad_ms)
        .min(seg_end)
        .min(f.duration_ms);
    let cutoff = clamp_cutoff(f, offset_ms, f.duration_ms - end_ms, 30.0);
    let con = playable.clamp(p.seq_onset_con_min_ms, p.seq_onset_con_max_ms);
    let pre = (con * p.onset_pre_ratio).clamp(p.onset_pre_min_ms, con);
    let ov = (pre * p.onset_overlap_ratio).clamp(p.onset_ov_min_ms, pre);
    Timing {
        offset: offset_ms.round() as u32,
        consonant: con.round() as u32,
        cutoff,
        preutterance: pre.round() as u32,
        overlap: ov.round() as u32,
    }
}

fn seq_transition_timing(
    f: &AudioFeatures,
    boundary_ms: f64,
    prev_start: f64,
    next_end: f64,
    p: &RenderParams,
) -> Timing {
    let left_span = (boundary_ms - prev_start).max(40.0);
    let right_span = (next_end - boundary_ms).max(40.0);
    let offset_ms = (boundary_ms - p.seq_transition_left_max_ms.min(left_span * 0.35))
        .max(0.0)
        .min(f.duration_ms);
    let end_ms = (boundary_ms + p.seq_transition_right_max_ms.min(right_span * 0.4))
        .max(offset_ms + 40.0)
        .min(f.duration_ms);
    let pre_ms =
        (boundary_ms - offset_ms).clamp(p.seq_transition_pre_min_ms, p.seq_transition_pre_max_ms);
    let ov_ms =
        (pre_ms * p.seq_transition_overlap_ratio).clamp(10.0, pre_ms);
    let con_ms = (pre_ms + p.seq_transition_margin_ms)
        .clamp(pre_ms + 5.0, (end_ms - offset_ms).max(pre_ms + 5.0));
    let cutoff = clamp_cutoff(f, offset_ms, f.duration_ms - end_ms, 30.0);
    let pre = pre_ms.round() as u32;
    Timing {
        offset: offset_ms.round() as u32,
        consonant: (con_ms.round() as u32).max(pre),
        cutoff,
        preutterance: pre,
        overlap: (ov_ms.round() as u32).min(pre),
    }
}

fn seq_trailing_timing(
    f: &AudioFeatures,
    seg_start: f64,
    seg_end: f64,
    p: &RenderParams,
) -> Timing {
    let seg_len = (seg_end - seg_start).max(40.0);
    let tail = p.seq_trailing_max_ms.min(seg_len * 0.45);
    let offset_ms = (seg_end - tail).max(seg_start).max(0.0).min(f.duration_ms);
    let pre_ms = (tail * p.seq_trailing_pre_ratio)
        .clamp(p.seq_trailing_pre_min_ms, p.seq_trailing_pre_max_ms);
    let ov_ms =
        (pre_ms * p.seq_trailing_overlap_ratio).clamp(10.0, pre_ms);
    let con_ms = tail.clamp(pre_ms, p.seq_trailing_con_max_ms);
    let cutoff = clamp_cutoff(f, offset_ms, f.duration_ms - seg_end, 30.0);
    let pre = pre_ms.round() as u32;
    Timing {
        offset: offset_ms.round() as u32,
        consonant: (con_ms.round() as u32).max(pre),
        cutoff,
        preutterance: pre,
        overlap: (ov_ms.round() as u32).min(pre),
    }
}

fn mora_end_sound(m: &Mora) -> &str {
    if let Some(v) = m.vowel() {
        v
    } else if m.has_consonant() {
        &m.consonant
    } else {
        &m.romaji
    }
}

fn seq_mora_end_sound(mora: &Mora, roma_script: Script) -> String {
    if let Some(v) = mora.vowel() {
        v.to_string()
    } else if mora.has_consonant() {
        mora_phoneme_consonant(mora, roma_script)
    } else {
        mora_roma(mora, roma_script)
    }
}

fn seq_mora_onset_sound(mora: &Mora, roma_script: Script) -> String {
    if mora.has_consonant() {
        mora_phoneme_consonant(mora, roma_script)
    } else if let Some(v) = mora.vowel() {
        v.to_string()
    } else {
        mora_roma(mora, roma_script)
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_seq_vcv(
    sink: &mut GenSink,
    wav_index: usize,
    moras: &[Mora],
    segs: &[(f64, f64)],
    f: &AudioFeatures,
    style: StyleFlags,
    roma_script: Script,
    p: &RenderParams,
) {
    for (k, mora) in moras.iter().enumerate() {
        let (s_k, e_k) = segs[k];
        let prev = if k == 0 {
            None
        } else {
            Some(mora_end_sound(&moras[k - 1]))
        };
        let prev_start = if k == 0 { s_k } else { segs[k - 1].0 };
        let t = seq_vcv_timing(f, prev_start, s_k, e_k, k == 0, mora.has_consonant(), p);
        let role = if k == 0 {
            TimingRole::SeqMora
        } else {
            TimingRole::SeqVcv
        };
        for alias in vcv_alias_texts(prev, mora, style, roma_script) {
            sink.push_seq(wav_index, &alias, t, role);
        }
    }
    if let Some(last) = moras.last() {
        let last_i = moras.len() - 1;
        let tail_t = seq_trailing_timing(f, segs[last_i].0, segs[last_i].1, p);
        sink.push_seq(
            wav_index,
            &format!("{} -", seq_mora_end_sound(last, roma_script)),
            tail_t,
            TimingRole::SeqTrailing,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_seq_cvvc(
    sink: &mut GenSink,
    wav_index: usize,
    moras: &[Mora],
    segs: &[(f64, f64)],
    f: &AudioFeatures,
    style: StyleFlags,
    roma_script: Script,
    exclude: bool,
    p: &RenderParams,
) {
    if moras.is_empty() {
        return;
    }

    // Initial onset alias (`- k` for consonant-initial, `- a` for vowel-initial).
    let first = &moras[0];
    let ons_t = seq_onset_timing(f, segs[0].0, segs[0].1, p);
    if first.has_consonant() || first.vowel().is_some() {
        sink.push_seq(
            wav_index,
            &format!("- {}", seq_mora_onset_sound(first, roma_script)),
            ons_t,
            TimingRole::SeqOnset,
        );
    }

    for (k, mora) in moras.iter().enumerate() {
        let (s_k, e_k) = segs[k];
        let base_t = seq_mora_timing(f, s_k, e_k, k == 0, mora.has_consonant(), p);

        let mut alt = false;
        if style.hira {
            sink.push_seq(wav_index, &mora.kana, base_t, TimingRole::SeqMora);
            alt = true;
        }
        if style.kata {
            sink.push_seq(
                wav_index,
                &mora.katakana(),
                base_t,
                TimingRole::SeqMora,
            );
            alt = true;
        }
        if style.roma {
            sink.push_seq(
                wav_index,
                &mora_roma(mora, roma_script),
                base_t,
                TimingRole::SeqMora,
            );
            alt = true;
        }
        if style.phon && !(exclude && alt) {
            let ph = if mora.has_consonant() {
                let cons = mora_phoneme_consonant(mora, roma_script);
                match mora.vowel() {
                    Some(v) => format!("{} {}", cons, v),
                    None => cons,
                }
            } else {
                mora_roma(mora, roma_script)
            };
            sink.push_seq(wav_index, &ph, base_t, TimingRole::SeqMora);
        }

        // Inter-mora VC / VV transition alias (e.g. `a k`, `a a`, `n k`).
        if k + 1 < moras.len() {
            let next = &moras[k + 1];
            let next_start = seq_mora_onset_sound(next, roma_script);
            let prev_end = seq_mora_end_sound(mora, roma_script);
            let tr_t =
                seq_transition_timing(f, segs[k + 1].0, s_k, segs[k + 1].1, p);
            sink.push_seq(
                wav_index,
                &format!("{} {}", prev_end, next_start),
                tr_t,
                TimingRole::SeqTransition,
            );
        }
    }

    // Trailing release alias (`a -` or `n -`).
    let last_i = moras.len() - 1;
    let last = &moras[last_i];
    let tail_t = seq_trailing_timing(f, segs[last_i].0, segs[last_i].1, p);
    sink.push_seq(
        wav_index,
        &format!("{} -", seq_mora_end_sound(last, roma_script)),
        tail_t,
        TimingRole::SeqTrailing,
    );
}

/// Generate `oto.ini` in `opts.dir` using the explicitly selected type, or CV
/// when no type was selected.
/// Immutable inputs shared by every otogen render pass. Rebuilding the alias
/// set for another effort pass reuses the analysed audio features and never
/// re-reads WAV files or touches disk.
struct RenderCtx<'a> {
    opts: &'a Options,
    kind: OtoType,
    /// Scripts for base (CV / mora) aliases, in emission order.
    base_scripts: Vec<Script>,
    /// Romaji script for generated VCV/CVVC aliases (Hepburn or Kunrei).
    roma_script: Script,
    vcv_style: StyleFlags,
    cvvc_style: StyleFlags,
    effective_exclude: bool,
    want_vcv: bool,
    want_cvvc: bool,
    contexts: &'a [CandCtx],
    features: &'a [Option<AudioFeatures>],
    failed: &'a [bool],
    is_seq_wav: &'a [bool],
}

/// Build the full alias/timing set for one render pass. The base parameters
/// reproduce the classic v1.1 output exactly.
/// Audio regions of a C+V English recording. Extended takes
/// (`C-V-C sil C-V-C`) hold two halves separated by a long silence; plain
/// recordings have a single take covering the whole active region.
struct CvTakeRegions {
    take1: (f64, f64),
    take2: Option<(f64, f64)>,
}

/// Split the active region at the longest internal silence (>= 120 ms
/// below 12% of the peak RMS). Plosive closures inside a take are shorter
/// and louder, so they never split a take.
fn cv_take_regions(f: &AudioFeatures) -> CvTakeRegions {
    let active = (f.active_start_ms, f.active_end_ms);
    if f.silent || f.rms.is_empty() || f.frame_ms <= 0.0 || f.peak_rms <= 0.0 {
        return CvTakeRegions {
            take1: (0.0, f.duration_ms),
            take2: None,
        };
    }
    let n = f.rms.len();
    let thr = f.peak_rms * 0.12;
    let s_idx = ((f.active_start_ms / f.frame_ms).floor() as usize).min(n - 1);
    let e_idx = ((f.active_end_ms / f.frame_ms).ceil() as usize).min(n);
    let min_gap = ((120.0 / f.frame_ms).ceil() as usize).max(3);
    let mut best: Option<(usize, usize)> = None;
    let mut run_start: Option<usize> = None;
    for i in s_idx..e_idx {
        if f.rms[i] < thr {
            if run_start.is_none() {
                run_start = Some(i);
            }
        } else {
            if let Some(rs) = run_start {
                let len = i - rs;
                if len >= min_gap && best.map_or(true, |b| len > b.1) {
                    best = Some((rs, len));
                }
            }
            run_start = None;
        }
    }
    if let Some(rs) = run_start {
        let len = e_idx - rs;
        if len >= min_gap && best.map_or(true, |b| len > b.1) {
            best = Some((rs, len));
        }
    }
    if let Some((gs, glen)) = best {
        let gap_start = gs as f64 * f.frame_ms;
        let gap_end = (gs + glen) as f64 * f.frame_ms;
        let take1 = (f.active_start_ms.min(gap_start), gap_start);
        let take2r = (gap_end, f.active_end_ms);
        let ok = |r: (f64, f64)| (r.1 - r.0) >= 120.0 && r.1 > r.0;
        if ok(take1) && ok(take2r) {
            return CvTakeRegions {
                take1,
                take2: Some(take2r),
            };
        }
    }
    CvTakeRegions {
        take1: active,
        take2: None,
    }
}

/// Onset of the final consonant of a `C-V-C` take: the last deep energy dip
/// that is followed by a burst within ~120 ms (plosive closure before the
/// release), or the tail of the take for continuous consonants.
fn cv_final_consonant_pos(f: &AudioFeatures, region: (f64, f64)) -> f64 {
    let (s, e) = region;
    if f.silent || f.rms.is_empty() || f.frame_ms <= 0.0 || f.peak_rms <= 0.0 {
        return (e - 120.0).max(s);
    }
    let n = f.rms.len();
    let rad = ((12.0 / f.frame_ms).round() as usize).max(1);
    let mut sm = vec![0.0f64; n];
    for i in 0..n {
        let a = i.saturating_sub(rad);
        let b = (i + rad + 1).min(n);
        sm[i] = f.rms[a..b].iter().sum::<f64>() / (b - a) as f64;
    }
    let lo_thr = f.peak_rms * 0.30;
    let hi_thr = f.peak_rms * 0.45;
    let fi_from = (((s + (e - s) * 0.5) / f.frame_ms).floor() as usize).min(n.saturating_sub(1));
    let fi_to = ((e / f.frame_ms).ceil() as usize).min(n);
    let after = ((120.0 / f.frame_ms).round() as usize).max(1);
    let mut best: Option<usize> = None;
    for i in fi_from..fi_to {
        if sm[i] < lo_thr {
            let hi_end = (i + after * 2).min(fi_to);
            if sm[i..hi_end].iter().any(|&v| v >= hi_thr) {
                best = Some(i);
            }
        }
    }
    match best {
        Some(i) => {
            let closure = (i as f64 * f.frame_ms).max(s);
            // The consonant release burst is the spectral-flux peak right
            // after the closure; fall back to the closure itself when the
            // take is too quiet to show a clear flux peak.
            if let Some(p) = flux_peak_near(f, (closure + 50.0).min(e), 45.0, 0.25) {
                p.clamp(s, e)
            } else {
                closure
            }
        }
        None => (e - 130.0).max(s),
    }
}

/// Measured anchors of one C+V English take, computed once and shared by all
/// aliases carved from that take (the envelope scan is O(frames), so this
/// keeps extended recordings cheap).
#[derive(Clone, Copy)]
struct CvTake {
    start: f64,
    end: f64,
    /// Vowel-body onset (voiced onset, clamped to the take).
    vonset: f64,
    /// Onset of the final consonant of a `C-V-C` take.
    cpos: f64,
}

fn cv_take(f: &AudioFeatures, (s, e): (f64, f64)) -> CvTake {
    let mut vonset = local_voiced_onset_ms(f, s, e)
        .map(|v| v.clamp(s, e))
        .unwrap_or((s + 30.0).min(e));
    // Snap the vowel onset to the nearby spectral-flux peak: quiet/breathy
    // takes and slow onsets keep the voiced estimate only as a fallback.
    if let Some(p) = flux_peak_near(f, vonset, 35.0, 0.25) {
        vonset = p.clamp(s, e);
    }
    CvTake {
        start: s,
        end: e,
        vonset,
        cpos: cv_final_consonant_pos(f, (s, e)),
    }
}

/// Timing for one C+V English alias. Values follow the per-category
/// proportions of the C+V English base oto (starting `- C`/`- V`: overlap =
/// 1/2 preutterance; middle `C`: overlap = 2x preutterance; ending `C -`/
/// `V -` and diphthong tails: long preutterance with 1/2 overlap), anchored
/// on the measured RMS envelope, vowel onset and final-consonant position of
/// each take. They are estimates from a lightweight analyzer, not HSMM forced
/// alignment.
fn cv_english_timing(f: &AudioFeatures, take: &CvTake, kind: CvKind) -> Timing {
    if f.silent {
        return Timing {
            offset: 0,
            consonant: 90,
            cutoff: 0,
            preutterance: 60,
            overlap: 30,
        };
    }
    let dur = f.duration_ms;
    let (s, e) = (take.start, take.end);
    let len = (e - s).max(50.0);
    let vonset = take.vonset;
    let cpos = take.cpos;
    let clamp = |v: f64, lo: f64, hi: f64| v.clamp(lo, hi.max(lo));
    let mk = |offset: f64, pre: f64, ov: f64, con: f64, end_play: f64| -> Timing {
        let offset = offset.max(0.0).min(dur);
        let pre = clamp(pre, 1.0, (dur - offset).max(1.0));
        let ov = clamp(ov, 0.0, (dur - offset).max(1.0));
        let con = clamp(con, pre.min(dur - offset), (dur - offset).max(pre));
        let cutoff = clamp_cutoff(f, offset, (dur - end_play).max(0.0), con + 40.0);
        Timing {
            offset: offset.round() as u32,
            consonant: con.round() as u32,
            cutoff,
            preutterance: pre.round() as u32,
            overlap: ov.round() as u32,
        }
    };
    match kind {
        CvKind::VowelStart => {
            let offset = (vonset - 60.0).max(s - 10.0).max(0.0);
            let pre = clamp(vonset - offset, 30.0, 120.0);
            mk(offset, pre, pre * 0.5, pre + 110.0, e + 20.0)
        }
        CvKind::VowelMid => mk(
            vonset.max(s),
            20.0,
            40.0,
            70.0,
            e + 10.0,
        ),
        CvKind::VowelEnd => {
            let offset = (e - 380.0).max(vonset + 40.0).max(s);
            let pre = clamp(e - offset, 120.0, 330.0);
            mk(offset, pre, pre * 0.6, pre * 2.1, e + 30.0)
        }
        CvKind::DiphTail => {
            let offset = (vonset + len * 0.25).min(e - 150.0).max(vonset + 30.0).max(s);
            let pre = clamp(e - offset - 40.0, 80.0, 300.0);
            mk(offset, pre, pre * 0.5, pre * 1.3, e + 20.0)
        }
        CvKind::ConsStart => {
            let lead = clamp(vonset - s, 30.0, 220.0);
            let offset = (s - 10.0).max(0.0);
            mk(offset, lead, lead * 0.5, (lead + 10.0).min(320.0), vonset + 10.0)
        }
        CvKind::ConsMid => {
            let offset = (cpos - 15.0).max(s);
            mk(offset, 15.0, 30.0, 40.0, e + 10.0)
        }
        CvKind::ConsEnd => {
            let offset = (cpos - 20.0).max(s);
            let pre = clamp(e - offset - 60.0, 60.0, 170.0);
            mk(offset, pre, pre * 0.5, (pre + 50.0).min(240.0), e + 10.0)
        }
        CvKind::BlendVc => {
            // `V C` blend: the note starts inside the blend, a bit before
            // the consonant.
            let offset = vonset.max(s);
            let pre = clamp(len * 0.5, 150.0, 320.0);
            mk(offset, pre, pre * 0.6, (pre + 150.0).min((dur - offset) * 0.9), e + 20.0)
        }
        // Compact vowels carved from a `V-r` / `V-m/n/ng` blend (`ar`,
        // `aen`, `aem`, ...). The phonemizer uses them directly (`star` ->
        // `ar`), so each shape gets the same category timing as its
        // plain-vowel counterpart, anchored inside the blend.
        CvKind::CompactMid => mk(vonset.max(s), 25.0, 45.0, 180.0, e + 10.0),
        CvKind::CompactStart => {
            let offset = (vonset - 40.0).max(s - 10.0).max(0.0);
            mk(offset, 100.0, 50.0, 310.0, e + 20.0)
        }
        CvKind::CompactEnd => {
            let offset = (e - 420.0).max(vonset + 60.0).max(s);
            let pre = clamp(e - offset, 200.0, 570.0);
            mk(offset, pre, pre * 0.46, pre * 1.6, e + 30.0)
        }
        CvKind::CompactTail => {
            let offset = (e - 400.0).max(vonset + len * 0.4).max(s);
            let pre = clamp(e - offset - 30.0, 80.0, 260.0);
            mk(offset, pre, pre * 0.66, (pre * 1.45).min(dur - offset), e + 20.0)
        }
        CvKind::Plain => {
            // Generic single alias (breath extras): plain CV-style timing.
            let offset = (s - 10.0).max(0.0);
            let pre = clamp(vonset - offset, 20.0, 90.0);
            mk(offset, pre, pre * 0.5, pre + 60.0, e + 20.0)
        }
    }
}

/// Render the oto entries of a C+V English (ARPAbet) bank: every parsed
/// recording contributes its phonemizer lookup aliases (`- C`, `C`, `C -`,
/// `_C` for continuous consonants, `- V`, `V`, `V -`, diphthong tails `V-`,
/// blends `V C` and compact vowels `ar`/`aen`/`aem`). Unknown stems keep
/// their raw alias with generic timing, and duplicate aliases are dropped
/// (never renamed — the phonemizer must find the exact names).
fn render_cv_english_specs(rc: &RenderCtx, p: &RenderParams) -> Vec<EntrySpec> {
    let mut specs: Vec<EntrySpec> = Vec::new();
    let mut used: HashSet<String> = HashSet::new();
    for ctx in rc.contexts {
        if rc.failed[ctx.wav_index] {
            continue;
        }
        let Some(f) = rc.features[ctx.wav_index].as_ref() else {
            continue;
        };
        let stem = match crate::otogen_english::parse_cv_stem(&ctx.alias_raw) {
            Some(s) => s,
            None => {
                // Not a C+V English pattern: keep the raw alias (cleaned)
                // with generic timing, like the Japanese path does for
                // non-Japanese aliases.
                let alias = format_alias_value(
                    &normalize_alias(&ctx.alias_raw, "sample"),
                    &rc.opts.suffix,
                );
                if alias.is_empty() || !used.insert(alias.clone()) {
                    continue;
                }
                let t = base_timing(f, false, p, &p.cv_tune);
                specs.push(EntrySpec {
                    wav_index: ctx.wav_index,
                    alias,
                    timing: t,
                    priority: 0,
                    role: TimingRole::Base,
                });
                continue;
            }
        };
        // Measure both takes once; every alias carved from the recording
        // reuses these anchors.
        let regions = cv_take_regions(f);
        let take1 = cv_take(f, regions.take1);
        let take2 = regions.take2.map(|r| cv_take(f, r));
        let plans = crate::otogen_english::cv_alias_plans(&stem);
        for plan in plans {
            let take = match plan.slot {
                CvSlot::Take1 => &take1,
                CvSlot::Take2 => take2.as_ref().unwrap_or(&take1),
            };
            let role = match plan.kind {
                CvKind::VowelStart
                | CvKind::VowelMid
                | CvKind::VowelEnd
                | CvKind::DiphTail
                | CvKind::CompactMid
                | CvKind::CompactStart
                | CvKind::CompactEnd
                | CvKind::CompactTail => TimingRole::Vowel,
                CvKind::ConsStart => TimingRole::Onset,
                _ => TimingRole::Base,
            };
            let alias = format_alias_value(
                &normalize_alias(&plan.alias, "sample"),
                &rc.opts.suffix,
            );
            if alias.is_empty() || !used.insert(alias.clone()) {
                continue;
            }
            let timing = cv_english_timing(f, take, plan.kind);
            specs.push(EntrySpec {
                wav_index: ctx.wav_index,
                alias,
                timing,
                priority: 0,
                role,
            });
        }
    }
    specs
}

/// Render the oto entries of a word-based Arpasing (ARPAbet English) bank.
///
/// Every recording `p1_p2_..._pN` is split into `N` measured units and
/// contributes the OpenUtau EN Arpasing lookup aliases `- p1`, `p1 p2`,
/// `p2 p3`, ..., `pN -`. Repeated alias names follow the OREMO base-oto
/// convention: the first occurrence in the whole bank keeps the plain name
/// and later occurrences are numbered (`aa r`, `aa r1`, `aa r2`, ...).
/// Stems that do not parse as ARPAbet streams keep their raw alias with
/// generic timing.
fn render_arpasing_specs(rc: &RenderCtx, p: &RenderParams) -> Vec<EntrySpec> {
    let mut specs: Vec<EntrySpec> = Vec::new();
    let mut alias_counts: HashMap<String, usize> = HashMap::new();
    for ctx in rc.contexts {
        if rc.failed[ctx.wav_index] {
            continue;
        }
        let Some(f) = rc.features[ctx.wav_index].as_ref() else {
            continue;
        };
        let tokens = match crate::otogen_arpasing::parse_arpasing_stem(&ctx.alias_raw) {
            Some(t) => t,
            None => {
                let alias = format_alias_value(
                    &normalize_alias(&ctx.alias_raw, "sample"),
                    &rc.opts.suffix,
                );
                if alias.is_empty() {
                    continue;
                }
                let t = base_timing(f, false, p, &p.cv_tune);
                specs.push(EntrySpec {
                    wav_index: ctx.wav_index,
                    alias,
                    timing: t,
                    priority: 0,
                    role: TimingRole::Base,
                });
                continue;
            }
        };
        let units = segment_mora_audio(f, tokens.len(), p);
        let dur = f.duration_ms;
        let clamp = |v: f64, lo: f64, hi: f64| v.clamp(lo, hi.max(lo));
        let mk = |offset: f64, pre: f64, ov: f64, con: f64, end_play: f64| -> Timing {
            let offset = offset.max(0.0).min(dur);
            let pre = clamp(pre, 1.0, (dur - offset).max(1.0));
            let ov = clamp(ov, 0.0, (dur - offset).max(1.0));
            let con = clamp(con, pre.min(dur - offset), (dur - offset).max(pre));
            let cutoff = clamp_cutoff(f, offset, (dur - end_play).max(0.0), con + 40.0);
            Timing {
                offset: offset.round() as u32,
                consonant: con.round() as u32,
                cutoff,
                preutterance: pre.round() as u32,
                overlap: ov.round() as u32,
            }
        };
        // Unique name: plain on first use, then numbered like the OREMO
        // base oto (`aa r`, `aa r1`, `aa r2`, ...).
        let push = |specs: &mut Vec<EntrySpec>,
                        alias_counts: &mut HashMap<String, usize>,
                        name: String,
                        timing: Timing,
                        role: TimingRole| {
            let alias = format_alias_value(
                &normalize_alias(&name, "sample"),
                &rc.opts.suffix,
            );
            if alias.is_empty() {
                return;
            }
            let final_alias = match alias_counts.get(&alias) {
                None => alias.clone(),
                Some(0) => format!("{alias}1"),
                Some(n) => format!("{alias}{}", n + 1),
            };
            alias_counts
                .entry(alias.clone())
                .and_modify(|n| *n += 1)
                .or_insert(0);
            specs.push(EntrySpec {
                wav_index: ctx.wav_index,
                alias: final_alias,
                timing,
                priority: 0,
                role,
            });
        };

        // `- p1`: the note starts at the first unit's onset.
        {
            let (s, e) = units[0];
            let onset = local_voiced_onset_ms(f, s, e)
                .or_else(|| local_flux_onset_ms(f, s, e))
                .map(|v| v.clamp(s, e))
                .unwrap_or((s + 30.0).min(e));
            let offset = (s - 10.0).max(0.0);
            let pre = clamp(onset - offset, 30.0, 120.0);
            let end_play = units.get(1).map(|u| u.1).unwrap_or(e);
            let t = mk(offset, pre, pre * 0.5, pre + 110.0, end_play + 20.0);
            push(
                &mut specs,
                &mut alias_counts,
                format!("- {}", tokens[0]),
                t,
                TimingRole::SeqOnset,
            );
        }
        // `p_i p_j` for every adjacent pair, anchored at the unit boundary.
        for k in 0..tokens.len() - 1 {
            let (s, _) = units[k];
            let (ns, ne) = units[k + 1];
            let boundary = ns;
            let lead = ((boundary - s) * 0.35).clamp(20.0, 90.0);
            let offset = (boundary - lead).max(s).max(0.0);
            let pre = clamp(boundary - offset, 25.0, 120.0);
            let end_play = (ne.min(ns + 420.0) + 20.0).min(dur);
            let t = mk(offset, pre, pre * 0.5, pre, end_play);
            push(
                &mut specs,
                &mut alias_counts,
                format!("{} {}", tokens[k], tokens[k + 1]),
                t,
                TimingRole::SeqMora,
            );
        }
        // `pN -`: the sustained tail of the last unit.
        {
            let (s, e) = units[tokens.len() - 1];
            let onset = local_voiced_onset_ms(f, s, e)
                .or_else(|| local_flux_onset_ms(f, s, e))
                .map(|v| v.clamp(s, e))
                .unwrap_or((s + 20.0).min(e));
            let offset = (e - 380.0).max(onset + 40.0).max(s);
            let pre = clamp(e - offset, 120.0, 330.0);
            let t = mk(offset, pre, pre * 0.6, pre * 2.1, e + 30.0);
            push(
                &mut specs,
                &mut alias_counts,
                format!("{} -", tokens[tokens.len() - 1]),
                t,
                TimingRole::SeqTrailing,
            );
        }
    }
    specs
}

/// Render the oto entries of a Chinese CVVC (pinyin) bank:
///
/// - syllable chains `_ba_pa_ma_fa_...` emit one `pinyin` alias per
///   non-borrowed syllable (anchored on the syllable's measured voiced
///   onset) plus deduplicated `final initial` VC aliases anchored on the
///   next syllable's onset;
/// - `_x_IN_x_OUT_x_L_R` colour files emit `- initial`/`- final` and
///   `<final> B/H/L/R/br/ap/sp` aliases on their measured segments;
/// - release files `_pa_R_ta_R_...` emit `- initial` and full syllables;
/// - `_br_ap_sp` emits the breath/aspiration/stop extra aliases.
fn render_chinese_specs(rc: &RenderCtx, p: &RenderParams) -> Vec<EntrySpec> {
    use crate::otogen_chinese::{self, ChineseStem};
    let mut specs: Vec<EntrySpec> = Vec::new();
    // Chinese CVVC alias names are globally unique: the first recording that
    // produces an alias owns it (no numeric renaming, like C+V English).
    let mut used: HashSet<String> = HashSet::new();
    for ctx in rc.contexts {
        if rc.failed[ctx.wav_index] {
            continue;
        }
        let Some(f) = rc.features[ctx.wav_index].as_ref() else {
            continue;
        };
        let stem = match otogen_chinese::parse_chinese_stem(&ctx.alias_raw) {
            Some(s) => s,
            None => {
                let alias = format_alias_value(
                    &normalize_alias(&ctx.alias_raw, "sample"),
                    &rc.opts.suffix,
                );
                if alias.is_empty() {
                    continue;
                }
                let t = base_timing(f, false, p, &p.cv_tune);
                specs.push(EntrySpec {
                    wav_index: ctx.wav_index,
                    alias,
                    timing: t,
                    priority: 0,
                    role: TimingRole::Base,
                });
                continue;
            }
        };
        let dur = f.duration_ms;
        let clamp = |v: f64, lo: f64, hi: f64| v.clamp(lo, hi.max(lo));
        let mk = |offset: f64, pre: f64, ov: f64, con: f64, end_play: f64| -> Timing {
            let offset = offset.max(0.0).min(dur);
            let pre = clamp(pre, 1.0, (dur - offset).max(1.0));
            let ov = clamp(ov, 0.0, (dur - offset).max(1.0));
            let con = clamp(con, pre.min(dur - offset), (dur - offset).max(pre));
            let cutoff = clamp_cutoff(f, offset, (dur - end_play).max(0.0), con + 40.0);
            Timing {
                offset: offset.round() as u32,
                consonant: con.round() as u32,
                cutoff,
                preutterance: pre.round() as u32,
                overlap: ov.round() as u32,
            }
        };
        let push = |specs: &mut Vec<EntrySpec>,
                        used: &mut HashSet<String>,
                        name: &str,
                        timing: Timing,
                        role: TimingRole| {
            let alias = format_alias_value(
                &normalize_alias(name, "sample"),
                &rc.opts.suffix,
            );
            if alias.is_empty() || !used.insert(alias.clone()) {
                return;
            }
            specs.push(EntrySpec {
                wav_index: ctx.wav_index,
                alias,
                timing,
                priority: 0,
                role,
            });
        };
        let unit_onset = |s: f64, e: f64| -> f64 {
            local_voiced_onset_ms(f, s, e)
                .or_else(|| local_flux_onset_ms(f, s, e))
                .map(|v| v.clamp(s, e))
                .unwrap_or((s + 20.0).min(e))
        };
        // Timing for a full pinyin syllable `tok` inside `(s, e)`, playing
        // up to `play_end`.
        let syll_timing = |tok: &str, s: f64, e: f64, play_end: f64| -> Timing {
            let on = unit_onset(s, e);
            let init = otogen_chinese::pinyin_initial(tok).unwrap_or("");
            let vowel_only = !otogen_chinese::own_initial(tok);
            let pre_raw = if vowel_only {
                0.0
            } else if matches!(init, "p" | "t" | "k" | "q" | "c" | "ch") {
                16.0 + ((on - s) * 0.25).clamp(0.0, 30.0)
            } else {
                60.0 + ((on - s) * 0.25).clamp(0.0, 60.0)
            };
            let offset = (on - pre_raw).max(s - 10.0).max(0.0);
            let pre = clamp(on - offset, 1.0, 140.0);
            let con = if vowel_only { 47.0 } else { pre + 42.0 };
            let end_play = play_end.max(offset + pre).min(dur);
            mk(offset, pre, pre * 0.4, con, end_play)
        };
        // Timing for a VC transition alias ending at the next syllable.
        let vc_timing = |s_prev: f64, s_next: f64, e_next: f64| -> Timing {
            let anchor = unit_onset(s_next, e_next).max(s_next);
            let pre_target = 150.0 + ((anchor - s_next) * 0.2).clamp(0.0, 50.0);
            let offset = (anchor - pre_target).max(s_prev).max(0.0);
            let pre = clamp(anchor - offset, 30.0, 220.0);
            let end_play = (e_next.min(anchor + 320.0) + 10.0).min(dur);
            mk(offset, pre, pre * 0.53, pre + 40.0, end_play)
        };
        match stem {
            ChineseStem::Chain(tokens) => {
                let units = segment_mora_audio(f, tokens.len(), p);
                // Full syllable aliases (first occurrence of each name wins).
                // `ong` is a final-only pseudo syllable and never gets one.
                for (k, tok) in tokens.iter().enumerate() {
                    if tok == "ong" || otogen_chinese::is_borrowed_syllable(tok) {
                        continue;
                    }
                    let (s, e) = units[k];
                    let play_end = units.get(k + 1).map(|u| u.0).unwrap_or(e);
                    let t = syll_timing(tok, s, e, play_end);
                    push(&mut specs, &mut used, tok, t, TimingRole::Base);
                }
                // VC transition aliases (deduplicated in order).
                for vc in otogen_chinese::chain_vc_aliases(&tokens) {
                    let parts: Vec<&str> = vc.split_whitespace().collect();
                    if parts.len() != 2 {
                        continue;
                    }
                    // Find the first boundary whose pair produces this alias.
                    let mut found = None;
                    for k in 0..tokens.len().saturating_sub(1) {
                        let fin = otogen_chinese::pinyin_final(&tokens[k]);
                        let init = otogen_chinese::pinyin_initial(&tokens[k + 1]);
                        if fin == Some(parts[0]) && init == Some(parts[1]) {
                            found = Some(k);
                            break;
                        }
                    }
                    if let Some(k) = found {
                        let (s_prev, _) = units[k];
                        let (s_next, e_next) = units[k + 1];
                        let t = vc_timing(s_prev, s_next, e_next);
                        push(
                            &mut specs,
                            &mut used,
                            &vc,
                            t,
                            TimingRole::SeqTransition,
                        );
                    }
                }
            }
            ChineseStem::InOut(tok) => {
                let units = segment_mora_audio(f, 7, p);
                let fin = otogen_chinese::pinyin_final(&tok).unwrap_or("a");
                let lead = if tok == "yu" {
                    "v"
                } else if otogen_chinese::own_initial(&tok) {
                    otogen_chinese::pinyin_initial(&tok).unwrap_or("a")
                } else {
                    fin
                };
                // For vowel-initial syllables the leading alias is `- <final>`;
                // `y`/`w` are spelled the same way as plain vowels in this
                // layout only when the reference bank uses them, so the own
                // initial check above already distinguishes `yi` (y) from `a`.
                // `- initial` (or `- final` for vowel-only syllables). The
                // global `used` set keeps the first file that claims a name,
                // so `_a_IN_...` owns `- a` and `_ou_IN_...` owns `- ou`.
                {
                    let (s, e) = units[0];
                    let on = unit_onset(s, e);
                    let offset = (on - 120.0).max(s - 20.0).max(0.0);
                    let pre = clamp(on - offset, 30.0, 150.0);
                    let t = mk(offset, pre, pre * 0.4, pre + 80.0, units[1].0 + 40.0);
                    push(
                        &mut specs,
                        &mut used,
                        &format!("- {}", lead),
                        t,
                        TimingRole::SeqOnset,
                    );
                }
                // Colour aliases on units 1..=3 (B/br, H/ap, L, R/sp).
                let colours: [(&str, usize, f64); 7] = [
                    ("B", 1, 195.0),
                    ("H", 2, 195.0),
                    ("L", 3, 120.0),
                    ("R", 4, 195.0),
                    ("br", 1, 195.0),
                    ("ap", 2, 195.0),
                    ("sp", 4, 195.0),
                ];
                for (suffix, ui, pre_t) in colours {
                    let (s, e) = units[ui.min(units.len() - 1)];
                    let on = unit_onset(s, e);
                    let offset = (on - pre_t * 0.5).max(s).max(0.0);
                    let pre = clamp((on - offset).max(pre_t * 0.6), 40.0, 240.0);
                    let con = if suffix == "L" { 280.0 } else { pre + 40.0 };
                    let end_play = (e + 30.0).min(dur);
                    let t = mk(offset, pre, pre * 0.64, con, end_play);
                    push(
                        &mut specs,
                        &mut used,
                        &format!("{} {}", fin, suffix),
                        t,
                        TimingRole::Base,
                    );
                }
            }
            ChineseStem::Release(sylls) => {
                let units = segment_mora_audio(f, sylls.len(), p);
                for (k, (tok, followed_r)) in sylls.iter().enumerate() {
                    let (s, e) = units[k];
                    if *followed_r {
                        let init = otogen_chinese::pinyin_initial(tok).unwrap_or("?");
                        let on = unit_onset(s, e);
                        let offset = (on - 140.0).max(s - 20.0).max(0.0);
                        let pre = clamp(on - offset, 40.0, 160.0);
                        let t = mk(offset, pre, pre * 0.4, pre + 60.0, (e + 30.0).min(dur));
                        push(
                            &mut specs,
                            &mut used,
                            &format!("- {}", init),
                            t,
                            TimingRole::Onset,
                        );
                    } else if tok != "ong" && !otogen_chinese::is_borrowed_syllable(tok) {
                        let play_end = units.get(k + 1).map(|u| u.0).unwrap_or(e);
                        let t = syll_timing(tok, s, e, play_end);
                        push(&mut specs, &mut used, tok, t, TimingRole::Base);
                    }
                }
            }
            ChineseStem::Extras => {
                let units = segment_mora_audio(f, 4, p);
                let names: [[&str; 3]; 3] = [
                    ["br", "BR", "- br"],
                    ["ap", "AP", "- ap"],
                    ["sp", "SP", "- sp"],
                ];
                for (k, row) in names.iter().enumerate() {
                    let (s, e) = units[k];
                    let on = unit_onset(s, e);
                    let offset = (on - 100.0).max(s - 20.0).max(0.0);
                    let pre = clamp(on - offset, 20.0, 140.0);
                    let con = if k == 2 { 100.0 } else { pre + 60.0 };
                    let end_play = (e + 20.0).min(dur);
                    let t = mk(offset, pre, pre * 0.4, con, end_play);
                    for name in row {
                        push(&mut specs, &mut used, name, t, TimingRole::Base);
                    }
                }
                // `- R` is the final stop release marker (4th measured unit).
                let (s, e) = units[3];
                let on = unit_onset(s, e);
                let offset = (on - 60.0).max(s).max(0.0);
                let pre = clamp(on - offset, 20.0, 120.0);
                let t = mk(offset, pre, pre * 0.4, 100.0, (e + 10.0).min(dur));
                push(&mut specs, &mut used, "- R", t, TimingRole::Base);
            }
        }
    }
    specs.sort_by(|a, b| {
        a.wav_index.cmp(&b.wav_index).then_with(|| {
            a.timing
                .offset
                .cmp(&b.timing.offset)
                .then_with(|| a.alias.to_lowercase().cmp(&b.alias.to_lowercase()))
                .then_with(|| a.alias.cmp(&b.alias))
        })
    });
    specs
}

fn render_specs(rc: &RenderCtx, p: &RenderParams) -> Vec<EntrySpec> {
    if rc.kind == OtoType::CvEnglish {
        return render_cv_english_specs(rc, p);
    }
    if rc.kind == OtoType::Arpasing {
        return render_arpasing_specs(rc, p);
    }
    if rc.kind == OtoType::ChineseCvvc {
        return render_chinese_specs(rc, p);
    }
    let opts = rc.opts;
    let mut specs: Vec<EntrySpec> = Vec::new();
    let mut used_base: HashSet<String> = HashSet::new();

    // Pass 1: base / CV aliases from index.csv or filename stems.
    for ctx in rc.contexts {
        if rc.failed[ctx.wav_index] {
            continue;
        }
        let Some(f) = rc.features[ctx.wav_index].as_ref() else {
            continue;
        };
        if let Some(seq) = &ctx.seq {
            if rc.kind == OtoType::Cv {
                let segs = segment_mora_audio(f, seq.len(), p);
                for (k, mora) in seq.iter().enumerate() {
                    let (s_k, e_k) = segs[k];
                    let t = seq_mora_timing(f, s_k, e_k, k == 0, mora.has_consonant(), p);
                    // Sequence entries keep every repeated mora (e.g. three
                    // `か` in ka-ki-ku-ke-ko-ka-N-ka.wav) with its own timing;
                    // they are not renamed to `_2`/`_3`. Multi-script naming
                    // emits one alias per selected script with the same timing.
                    for &script in &rc.base_scripts {
                        let alias = format_alias_value(
                            &normalize_alias(&mora.display(script), "sample"),
                            &opts.suffix,
                        );
                        specs.push(EntrySpec {
                            wav_index: ctx.wav_index,
                            alias,
                            timing: t,
                            priority: 0,
                            role: TimingRole::SeqMora,
                        });
                    }
                }
            }
            continue;
        }
        let has_cons_hint = ctx
            .mora
            .as_ref()
            .or_else(|| ctx.vcv.as_ref().map(|v| &v.mora))
            .map(|m| m.has_consonant())
            .unwrap_or(false);
        // Dedicated VCV recordings (mora-less `a_ka.wav` entries) use the VCV
        // timing tune; ordinary CV recordings use the CV tune.
        let tune = if ctx.vcv.is_some() && ctx.mora.is_none() {
            &p.vcv_tune
        } else {
            &p.cv_tune
        };
        let base_t = base_timing(f, has_cons_hint, p, tune);
        let mut base_aliases: Vec<String> = Vec::new();
        match rc.kind {
            // English ARPAbet banks render through their own spec functions
            // and never reach this Japanese expansion.
            OtoType::Cv | OtoType::CvEnglish | OtoType::Arpasing | OtoType::ChineseCvvc => {
                base_aliases.extend(ctx_base_aliases(ctx, &rc.base_scripts));
            }
            OtoType::Vcv => {
                if let Some(vcv) = &ctx.vcv {
                    // Dedicated VCV recording: normalize its alias (e.g.
                    // `a_ka`/`a_ka.wav` -> `a ka` or `あ か`) rather than
                    // expanding it into every preceding sound.
                    base_aliases.extend(vcv_dedicated_aliases(
                        vcv,
                        rc.vcv_style,
                        rc.roma_script,
                    ));
                } else {
                    base_aliases.extend(ctx_base_aliases(ctx, &rc.base_scripts));
                }
            }
            OtoType::Cvvc => {
                if ctx.mora.is_none() {
                    if let Some(vcv) = &ctx.vcv {
                        base_aliases.extend(vcv_dedicated_aliases(
                            vcv,
                            rc.vcv_style,
                            rc.roma_script,
                        ));
                    } else {
                        base_aliases.extend(ctx_base_aliases(ctx, &rc.base_scripts));
                    }
                }
            }
            OtoType::VcvCvvc => {
                if let Some(vcv) = &ctx.vcv {
                    base_aliases.extend(vcv_dedicated_aliases(
                        vcv,
                        rc.vcv_style,
                        rc.roma_script,
                    ));
                } else {
                    base_aliases.extend(ctx_base_aliases(ctx, &rc.base_scripts));
                }
            }
        }
        for ba in base_aliases {
            let with_suffix = format_alias_value(&normalize_alias(&ba, "sample"), &opts.suffix);
            let final_alias = unique_base_alias(&with_suffix, &mut used_base);
            used_base.insert(final_alias.clone());
            specs.push(EntrySpec {
                wav_index: ctx.wav_index,
                alias: final_alias,
                timing: base_t,
                priority: 0,
                role: TimingRole::Base,
            });
        }
    }

    // Pass 2: generated VCV / CVVC aliases.
    let mut sink = GenSink {
        specs,
        gen_owner: HashMap::new(),
        used_base,
        suffix: opts.suffix.clone(),
    };
    if rc.want_vcv || rc.want_cvvc {
        for ctx in rc.contexts {
            if rc.failed[ctx.wav_index] {
                continue;
            }
            let Some(f) = rc.features[ctx.wav_index].as_ref() else {
                continue;
            };
            if let Some(seq) = &ctx.seq {
                let segs = segment_mora_audio(f, seq.len(), p);
                if rc.want_vcv {
                    emit_seq_vcv(
                        &mut sink,
                        ctx.wav_index,
                        seq,
                        &segs,
                        f,
                        rc.vcv_style,
                        rc.roma_script,
                        p,
                    );
                }
                if rc.want_cvvc {
                    emit_seq_cvvc(
                        &mut sink,
                        ctx.wav_index,
                        seq,
                        &segs,
                        f,
                        rc.cvvc_style,
                        rc.roma_script,
                        rc.effective_exclude,
                        p,
                    );
                }
                continue;
            }
            if rc.want_vcv && ctx.vcv.is_none() {
                if let Some(mora) = ctx.mora.as_ref() {
                    let base_t = base_timing(f, mora.has_consonant(), p, &p.vcv_tune);
                    emit_vcv(
                        &mut sink,
                        ctx.wav_index,
                        mora,
                        rc.vcv_style,
                        rc.roma_script,
                        base_t,
                    );
                }
            }
            // A dedicated VCV alias (`a ka`, `n あ`, ...) has no CV mora and
            // is not expanded here; the ambiguous `n a` entry parses as な
            // and therefore can still provide CVVC aliases.
            if rc.want_cvvc {
                if let Some(mora) = ctx.mora.as_ref() {
                    let base_t = base_timing(f, mora.has_consonant(), p, &p.cv_tune);
                    let vow_t = vowel_timing(f, p);
                    let ons_t = onset_timing(f, p);
                    emit_cvvc(
                        &mut sink,
                        ctx.wav_index,
                        mora,
                        rc.cvvc_style,
                        rc.roma_script,
                        opts.exclude,
                        base_t,
                        vow_t,
                        ons_t,
                    );
                }
            }
        }
    }
    let mut specs = sink.specs;
    specs.sort_by(|a, b| {
        a.wav_index.cmp(&b.wav_index).then_with(|| {
            if rc.is_seq_wav[a.wav_index] {
                a.timing
                    .offset
                    .cmp(&b.timing.offset)
                    .then_with(|| a.alias.to_lowercase().cmp(&b.alias.to_lowercase()))
                    .then_with(|| a.alias.cmp(&b.alias))
            } else {
                a.alias
                    .to_lowercase()
                    .cmp(&b.alias.to_lowercase())
                    .then_with(|| a.alias.cmp(&b.alias))
            }
        })
    });
    specs
}

/// Segmentation quality term for continuous multi-mora recordings: lower RMS
/// at internal boundaries is better, with a mild pull toward the uniform beat
/// grid. Passes that only change single-recording timing keep the same value.
fn segmentation_cost(rc: &RenderCtx, p: &RenderParams) -> f64 {
    let mut cost = 0.0f64;
    for ctx in rc.contexts {
        if rc.failed[ctx.wav_index] {
            continue;
        }
        // Unit streams: Japanese mora sequences and Arpasing ARPAbet
        // streams both reward boundaries at real energy dips.
        let unit_count = if let Some(seq) = &ctx.seq {
            seq.len()
        } else if rc.kind == OtoType::Arpasing {
            match crate::otogen_arpasing::parse_arpasing_stem(&ctx.alias_raw) {
                Some(t) => t.len(),
                None => continue,
            }
        } else if rc.kind == OtoType::ChineseCvvc {
            match crate::otogen_chinese::parse_chinese_stem(&ctx.alias_raw) {
                Some(stem) => stem.unit_count(),
                None => continue,
            }
        } else {
            continue;
        };
        if unit_count < 2 {
            continue;
        }
        let Some(f) = rc.features[ctx.wav_index].as_ref() else {
            continue;
        };
        if f.silent || f.rms.is_empty() || f.peak_rms <= 0.0 || f.frame_ms <= 0.0 {
            continue;
        }
        let segs = segment_mora_audio(f, unit_count, p);
        let n = f.rms.len();
        let rad = p.seg_smooth_radius.max(1);
        let mut smooth = vec![0.0f64; n];
        for i in 0..n {
            let a = i.saturating_sub(rad);
            let b = (i + rad + 1).min(n);
            let sum: f64 = f.rms[a..b].iter().sum();
            smooth[i] = sum / (b - a) as f64;
        }
        let start = segs.first().map(|s| s.0).unwrap_or(0.0);
        let end = segs.last().map(|s| s.1).unwrap_or(f.duration_ms);
        let span = (end - start).max(1.0);
        let step = span / unit_count as f64;
        let half_win = (step * p.seg_half_win_frac)
            .min(p.seg_half_win_cap_ms)
            .max(1.0);
        for k in 1..unit_count {
            let b = segs[k].0;
            let fi = ((b / f.frame_ms).floor() as usize).min(n - 1);
            let energy = (smooth[fi] / f.peak_rms).clamp(0.0, 1.0);
            let center = start + k as f64 * step;
            let dist = ((b - center) / half_win).clamp(-1.0, 1.0);
            cost += 3.0 * energy + 0.6 * dist * dist;
        }
    }
    cost
}

fn classify_generated_alias(alias: &str, suffix: &str) -> Option<PriorCat> {
    if let Some(c) = otogen_learn::classify_alias(alias) {
        return Some(c);
    }
    if !suffix.is_empty() {
        if let Some(stripped) = alias.strip_suffix(suffix) {
            if let Some(c) = otogen_learn::classify_alias(stripped) {
                return Some(c);
            }
        }
    }
    // Automatic uniqueness suffix (`か_2`, `ka_3`, ...).
    if let Some((head, tail)) = alias.rsplit_once('_') {
        if !head.is_empty() && !tail.is_empty() && tail.chars().all(|ch| ch.is_ascii_digit()) {
            if let Some(c) = otogen_learn::classify_alias(head) {
                return Some(c);
            }
        }
    }
    None
}

/// Cost of one entry's normalized timing relative to learned corpus priors.
/// When no usable prior exists for the alias category, fixed audio-only
/// heuristic targets are used instead (so refinement still works offline).
fn prior_conformity_cost(
    cat: PriorCat,
    pre: f64,
    con: f64,
    ov: f64,
    priors: &CorpusPriors,
) -> f64 {
    let margin = (con - pre).max(0.0);
    let ratio = if pre > 0.0 { ov / pre } else { 0.0 };
    if let Some(pr) = priors.get(cat) {
        let dev = |x: f64, stat: otogen_learn::Stat, floor: f64| -> f64 {
            if !stat.is_valid() {
                return 0.0;
            }
            let spread = ((stat.p75 - stat.p25) * 0.5).max(floor);
            ((x - stat.median).abs() / spread).min(4.0)
        };
        dev(margin, pr.margin, 12.0)
            + 0.9 * dev(ratio, pr.ratio, 0.12)
            + 0.25 * dev(pre, pr.pre, 15.0)
    } else {
        let (tm, tr, sm, sr) = match cat {
            PriorCat::CvMora => (95.0, 0.80, 30.0, 0.18),
            PriorCat::CvVowel => (20.0, 0.50, 12.0, 0.15),
            PriorCat::Vcv => (90.0, 0.85, 30.0, 0.18),
            PriorCat::Cvc => (30.0, 0.90, 15.0, 0.12),
            PriorCat::Onset => (12.0, 0.80, 8.0, 0.15),
            PriorCat::Trailing => (80.0, 0.90, 25.0, 0.12),
        };
        ((margin - tm).abs() / sm).min(4.0) + 0.9 * (((ratio - tr).abs() / sr).min(4.0))
    }
}

/// Deterministic quality cost for a rendered pass (lower is better). Entries
/// that share the same WAV, timing, role and alias category are scored once so
/// a recording with more emitted alias spellings does not get extra weight.
fn score_specs(rc: &RenderCtx, specs: &[EntrySpec], priors: &CorpusPriors) -> f64 {
    let mut seen: HashSet<(usize, Timing, u8, u8)> = HashSet::new();
    let mut total = 0.0f64;
    let debug = std::env::var_os("MORESAMPLER_SCORE_DEBUG").is_some();
    let (mut d_hard, mut d_align, mut d_tail, mut d_prior, mut d_count) =
        (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0usize);
    for s in specs {
        let cat = classify_generated_alias(&s.alias, &rc.opts.suffix);
        let cat_code = cat.map(|c| c as u8).unwrap_or(9);
        if !seen.insert((s.wav_index, s.timing, s.role as u8, cat_code)) {
            continue;
        }
        let Some(f) = rc.features[s.wav_index].as_ref() else {
            continue;
        };
        if f.silent {
            continue;
        }
        let t = s.timing;
        let dur = f.duration_ms.max(1.0);
        let off = t.offset as f64;
        let con = t.consonant as f64;
        let cut = t.cutoff as f64;
        let pre = t.preutterance as f64;
        let ov = t.overlap as f64;
        let mut e = 0.0f64;

        // Hard oto.ini validity constraints.
        let mut eh = 0.0f64;
        if off > dur + 0.5 {
            eh += 50.0 + 2.0 * (off - dur);
        }
        if pre < 1.0 {
            eh += 8.0;
        }
        if con + 0.5 < pre {
            eh += 5.0 * (pre - con);
        }
        if ov > pre + 0.5 {
            eh += 5.0 * (ov - pre);
        }
        if off + con > dur + 1.0 {
            eh += 2.0 * (off + con - dur);
        }
        if off + cut > dur + 1.0 {
            eh += 2.0 * (off + cut - dur);
        }
        e += eh;

        // Audio alignment of the timing anchor against the detected vowel
        // onset (or local onset for sequence recordings).
        let anchor = scoring_anchor(f);
        let mut ea = 0.0f64;
        match s.role {
            TimingRole::Base => {
                if let Some(a) = anchor {
                    let err = ((off + pre) - a).abs();
                    ea += 0.32 * (err - 5.0).max(0.0).min(260.0);
                }
            }
            TimingRole::Vowel => {
                if let Some(a) = anchor {
                    let err = ((off + 5.0) - a).abs();
                    ea += 0.32 * (err - 5.0).max(0.0).min(260.0);
                }
            }
            TimingRole::Onset => {
                if let Some(a) = anchor {
                    let err = ((off + con) - (a + 8.0)).abs();
                    ea += 0.28 * (err - 5.0).max(0.0).min(260.0);
                }
            }
            TimingRole::SeqMora => {
                if let Some(v) = local_voiced_onset_ms(f, off, (off + pre + 80.0).min(dur)) {
                    let err = ((off + pre) - v).abs();
                    ea += 0.30 * (err - 5.0).max(0.0).min(260.0);
                }
            }
            TimingRole::SeqOnset => {
                if let Some(v) = local_voiced_onset_ms(f, off, (off + con + 80.0).min(dur))
                    .or_else(|| local_flux_onset_ms(f, off, (off + con + 80.0).min(dur)))
                {
                    let err = ((off + con) - (v + 8.0)).abs();
                    ea += 0.25 * (err - 5.0).max(0.0).min(260.0);
                }
            }
            _ => {}
        }
        e += ea;

        // Keep the trimmed tail close to the active end: never cut into active
        // audio and do not leave long stretches of trailing silence.
        let mut et = 0.0f64;
        let is_seq_role = matches!(
            s.role,
            TimingRole::SeqMora
                | TimingRole::SeqVcv
                | TimingRole::SeqOnset
                | TimingRole::SeqTransition
                | TimingRole::SeqTrailing
        );
        if !is_seq_role {
            let playable_end = dur - cut;
            let active_end = f.active_end_ms.min(dur);
            if playable_end < active_end - 6.0 {
                et += 0.45 * (active_end - playable_end);
            }
            let trailing = (dur - active_end).max(0.0);
            if trailing > 40.0 {
                let ideal_end = active_end + 15.0;
                et += 0.05 * (playable_end - ideal_end).max(0.0);
                et += 0.10 * (ideal_end - playable_end).max(0.0);
            }
        }
        e += et;

        let mut ep = 0.0f64;
        if let Some(cat) = cat {
            ep = prior_conformity_cost(cat, pre, con, ov, priors);
        }
        e += ep;
        total += e;
        d_hard += eh;
        d_align += ea;
        d_tail += et;
        d_prior += ep;
        d_count += 1;
    }
    if debug {
        eprintln!(
            "score_specs breakdown: n={} hard={:.1} align={:.1} tail={:.1} prior={:.1} total={:.1}",
            d_count, d_hard, d_align, d_tail, d_prior, total
        );
    }
    total
}

fn generate_as(opts: &Options, kind: OtoType) -> Result<Summary, String> {
    let root = &opts.dir;
    if !root.is_dir() {
        return Err(format!("voicebank directory not found: {}", root.display()));
    }
    let _ = opts.rename;
    let mut skipped: Vec<String> = Vec::new();
    let wavs = scan_wavs(root, &mut skipped);
    if wavs.is_empty() {
        return Err(format!(
            "no .wav files found in {} (unrelated files were ignored)",
            root.display()
        ));
    }
    let (candidates, index_entries) = build_candidates(root, &wavs, &mut skipped);
    if candidates.is_empty() {
        return Err(format!(
            "no usable .wav entries found in {}",
            root.display()
        ));
    }

    let mut needed = vec![false; wavs.len()];
    for c in &candidates {
        needed[c.wav_index] = true;
    }
    let mut features: Vec<Option<AudioFeatures>> = vec![None; wavs.len()];
    let mut failed = vec![false; wavs.len()];
    // Decode and analyze the WAVs in parallel with rayon. Every file is
    // independent and results are collected in wav order, so the output is
    // bit-identical to the sequential loop; `MORESAMPLER_THREADS` caps the
    // worker pool.
    {
        use rayon::prelude::*;
        let indices: Vec<usize> = (0..wavs.len()).filter(|&i| needed[i]).collect();
        // Respect MORESAMPLER_THREADS on the shared rayon pool (thread count
        // never changes results; it only caps how many WAVs are analyzed at
        // once).
        if let Ok(n) = std::env::var("MORESAMPLER_THREADS") {
            if let Ok(n) = n.trim().parse::<usize>() {
                if (1..=32).contains(&n) {
                    let _ = rayon::ThreadPoolBuilder::new()
                        .num_threads(n)
                        .build_global();
                }
            }
        }
        // C+V English timing is deterministic and independent of the effort
        // level, so it always uses the classic F0 track rather than letting
        // `--effort` change its analysis.
        let classic_yin =
            kind == OtoType::CvEnglish || kind == OtoType::ChineseCvvc || opts.effort.passes() == 1;
        let results: Vec<(usize, Result<AudioFeatures, String>)> = indices
            .par_iter()
            .map(|&i| (i, analyze_features(&wavs[i].path, classic_yin)))
            .collect();
        for (i, res) in results {
            match res {
                Ok(f) => features[i] = Some(f),
                Err(e) => {
                    failed[i] = true;
                    skipped.push(format!("{}: {}", wavs[i].filename, e));
                }
            }
        }
    }

    let contexts: Vec<CandCtx> = candidates
        .iter()
        .map(|c| {
            // `n a` is both a valid CVVC phoneme alias for な and a 2-token
            // VCV alias (ん→あ); parse both and let the render type decide.
            // `-`, `_` and `/` separate consecutive moras in continuous
            // recordings (`ka-ki-ku-ke-ko-ka-N-ka`, `a_a_i_a_u`, `ka/ki/ku`).
            // Pure kana strings also self-split (`かきくけこ`, `_かきくけこ`)
            // by longest valid mora. Leading separators before a single mora
            // (`-ka`, `_shi`, `_か`) are still dedicated VCV initial-transition
            // entries, and space-separated `a ka` aliases stay dedicated VCV
            // aliases too.
            let seq = parse_mora_sequence(&c.alias_raw);
            let vcv = if seq.is_none() {
                parse_vcv_alias(&c.alias_raw)
            } else {
                None
            };
            let mora = if seq.is_none() {
                parse_mora(&c.alias_raw)
            } else {
                None
            };
            CandCtx {
                wav_index: c.wav_index,
                alias_raw: c.alias_raw.clone(),
                mora,
                vcv,
                seq,
                from_index: c.from_index,
            }
        })
        .collect();

    let has_sequence = contexts.iter().any(|c| c.seq.is_some());
    let detected_script = detect_bank_script(root, &candidates);
    // C+V English banks always use ARPAbet phoneme aliases; the Japanese
    // naming choice does not apply to them.
    let naming = if kind.is_arpabet() {
        Naming::English
    } else {
        resolve_naming(opts, detected_script)
    };
    let roma_script = if naming == Naming::Kunrei {
        Script::Kunrei
    } else {
        Script::Romaji
    };
    let base_scripts = naming_base_scripts(naming, roma_script);
    let vcv_style_num = resolve_vcv_style(opts, naming);
    let cvvc_style_num = resolve_cvvc_style(opts, naming);
    let vcv_style = style_vcv_flags(vcv_style_num);
    let cvvc_style = style_cvvc_flags(cvvc_style_num);
    // Classic Japanese CVVC banks (hiragana CV + romaji/phoneme boundaries)
    // do not repeat the phoneme CV alias (`k a`) when kana exists. Pure
    // Hiragana/Katakana naming keeps this classic layout for sequence banks
    // unless a CVVC style was set explicitly.
    let effective_exclude = opts.exclude
        || (has_sequence
            && matches!(naming, Naming::Hiragana | Naming::Katakana)
            && opts.cvvc_alias.is_none());
    let (want_vcv, want_cvvc) = kind_flags(kind);

    let mut is_seq_wav = vec![false; wavs.len()];
    for ctx in &contexts {
        if ctx.seq.is_some() {
            is_seq_wav[ctx.wav_index] = true;
        }
    }
    let rc = RenderCtx {
        opts,
        kind,
        base_scripts,
        roma_script,
        vcv_style,
        cvvc_style,
        effective_exclude,
        want_vcv,
        want_cvvc,
        contexts: &contexts,
        features: &features,
        failed: &failed,
        is_seq_wav: &is_seq_wav,
    };

    // Read-only corpus learning is only performed for default/high effort.
    // Low effort never scans the Singers folder or any other voicebank.
    // C+V English timing is deterministic (phoneme-category anchors), so it
    // never scans the corpus either.
    let priors = if opts.effort.uses_learning()
        && opts.use_corpus
        && !kind.is_arpabet()
        && !kind.is_chinese()
    {
        otogen_learn::load_priors(root, opts.corpus_dir.as_deref())
    } else {
        CorpusPriors::default()
    };
    let pass_params = build_pass_params(opts.effort, &priors);

    let mut selected_specs: Option<Vec<EntrySpec>> = None;
    let mut selected_pass = 1usize;
    let mut best_score = f64::INFINITY;
    let mut base_quality: Option<f64> = None;
    for (idx, (p, _name)) in pass_params.iter().enumerate() {
        let specs = render_specs(&rc, p);
        if opts.effort == Effort::Low
            || kind == OtoType::CvEnglish
            || kind == OtoType::ChineseCvvc
        {
            selected_specs = Some(specs);
            selected_pass = 1;
            break;
        }
        if specs.is_empty() {
            if selected_specs.is_none() {
                selected_specs = Some(specs);
                selected_pass = idx + 1;
            }
            continue;
        }
        let score = segmentation_cost(&rc, p) + score_specs(&rc, &specs, &priors);
        if idx == 0 {
            base_quality = Some(score);
        }
        // Strictly lower wins; ties keep the earlier (simpler) pass so high
        // effort never degrades or changes default's choice on equal scores.
        if selected_specs.is_none() || score < best_score - 1e-9 {
            best_score = score;
            selected_specs = Some(specs);
            selected_pass = idx + 1;
        }
    }
    let specs = match selected_specs {
        Some(s) if !s.is_empty() => s,
        _ => {
            return Err(format!(
                "no readable .wav files found in {} ({} skipped)",
                root.display(),
                skipped.len()
            ));
        }
    };
    let quality = if opts.effort == Effort::Low
        || kind == OtoType::CvEnglish
        || kind == OtoType::ChineseCvvc
    {
        None
    } else {
        Some(best_score)
    };
    let learning = if kind == OtoType::CvEnglish {
        "deterministic C+V English timing (phoneme-category anchors)".to_string()
    } else if kind == OtoType::Arpasing {
        "measured Arpasing anchors (audio-only; corpus learning off)".to_string()
    } else if kind == OtoType::ChineseCvvc {
        "deterministic Chinese CVVC timing (pinyin syllable plan)".to_string()
    } else if !opts.effort.uses_learning() {
        "classic base timing (low effort; corpus learning off)".to_string()
    } else if !opts.use_corpus {
        "disabled (--no-corpus); audio-only refinement".to_string()
    } else if priors.has_any() {
        format!(
            "read-only OpenUtau Singers corpus: {} banks, {} entries",
            priors.bank_count(),
            priors.entry_count()
        )
    } else {
        "no usable oto.ini corpus found; audio-only refinement".to_string()
    };
    let corpus_banks = priors.bank_count();
    let corpus_entries = priors.entry_count();
    let corpus_used = opts.effort.uses_learning() && priors.has_any();

    let generated: Vec<String> = specs
        .iter()
        .map(|s| {
            format!(
                "{}={},{},{},{},{},{}",
                wavs[s.wav_index].filename,
                s.alias,
                s.timing.offset,
                s.timing.consonant,
                s.timing.cutoff,
                s.timing.preutterance,
                s.timing.overlap
            )
        })
        .collect();
    let generated_files: HashSet<String> = specs
        .iter()
        .map(|s| wavs[s.wav_index].key.clone())
        .collect();
    let entries = specs.len();

    let oto_path = root.join("oto.ini");
    let old_bytes = fs::read(&oto_path).ok();
    let old_lines = old_bytes
        .as_deref()
        .map(oto_lines_from_bytes)
        .unwrap_or_default();
    let mut lines: Vec<String> = Vec::new();
    if opts.update {
        for l in &old_lines {
            if let Some(fname) = line_filename(l) {
                let k = key_for(Path::new(&fname.replace('\\', "/")));
                if generated_files.contains(&k) {
                    continue;
                }
            }
            lines.push(l.clone());
        }
    }
    lines.extend(generated);
    let mut content = lines.join("\n");
    content.push('\n');

    // Resolve the output encoding only after the content is known so an
    // explicit Shift_JIS choice can fail cleanly if some line is not
    // representable in CP932 (auto mode falls back to UTF-8 instead).
    let (wanted_encoding, encoding_source) =
        resolve_output_encoding(root, &wavs, old_bytes.as_deref(), opts.encoding);
    let (encoded, final_encoding, final_source) = if wanted_encoding == TextEncoding::ShiftJis {
        match crate::cp932::encode(&content) {
            Ok(bytes) => (bytes, TextEncoding::ShiftJis, encoding_source),
            Err(ch) if opts.encoding == EncodingMode::ShiftJis => {
                return Err(format!(
                    "cannot encode {} as Shift_JIS: character '{}' (U+{:04X}) is not representable in CP932; use --encoding utf-8 or --encoding auto",
                    oto_path.display(),
                    ch,
                    ch as u32
                ));
            }
            Err(ch) => {
                let reason = format!(
                    "{}; fell back to UTF-8 (U+{:04X} is not representable in Shift_JIS)",
                    encoding_source, ch as u32
                );
                (content.into_bytes(), TextEncoding::Utf8, reason)
            }
        }
    } else {
        (content.into_bytes(), TextEncoding::Utf8, encoding_source)
    };
    // Back up the original file only after the new content is guaranteed to
    // be encodable, so a failed explicit Shift_JIS run leaves every file
    // untouched (including any previous `oto.ini.bak`). `--dry-run` stops
    // here: nothing is written and no backup is taken.
    let (backup, written) = if opts.dry_run {
        (None, false)
    } else if oto_path.exists() {
        let bak = root.join("oto.ini.bak");
        fs::copy(&oto_path, &bak)
            .map_err(|e| format!("cannot back up oto.ini to {}: {}", bak.display(), e))?;
        fs::write(&oto_path, &encoded)
            .map_err(|e| format!("cannot write {}: {}", oto_path.display(), e))?;
        (Some(bak), true)
    } else {
        fs::write(&oto_path, &encoded)
            .map_err(|e| format!("cannot write {}: {}", oto_path.display(), e))?;
        (None, true)
    };

    let entry_rows: Vec<(String, String, Timing)> = specs
        .iter()
        .map(|s| {
            (
                s.alias.clone(),
                wavs[s.wav_index].filename.clone(),
                s.timing,
            )
        })
        .collect();

    let summary = Summary {
        oto_path,
        backup,
        oto_type: kind,
        naming: if kind.is_arpabet() {
            "ARPAbet"
        } else if kind.is_chinese() {
            "Pinyin"
        } else {
            naming_label(naming, roma_script)
        },
        wav_found: wavs.len(),
        entries,
        skipped,
        index_entries,
        effort: opts.effort,
        encoding: final_encoding.label(),
        encoding_source: final_source,
        // C+V English and Chinese CVVC timing is deterministic: one pass
        // regardless of the effort level.
        passes: if kind == OtoType::CvEnglish || kind == OtoType::ChineseCvvc {
            1
        } else {
            opts.effort.passes()
        },
        selected_pass,
        quality,
        base_quality,
        corpus_banks,
        corpus_entries,
        corpus_used,
        learning,
        dry_run: opts.dry_run,
        entry_rows,
    };
    if let Some(report_path) = &opts.report {
        write_report(report_path, &summary).map_err(|e| {
            format!(
                "cannot write report {}: {}",
                report_path.display(),
                e
            )
        })?;
    }
    let _ = written;
    Ok(summary)
}

fn prompt_oto_type(detected: OtoType, reason: &str) -> Result<OtoType, String> {
    println!("Auto-detected bank type: {} ({})", detected.label(), reason);
    println!("  1) CV  2) VCV  3) CVVC  4) C+V English  5) Arpasing  6) Chinese CVVC");
    let default_num = match detected {
        OtoType::Cv => "1",
        OtoType::Vcv => "2",
        OtoType::Cvvc | OtoType::VcvCvvc => "3",
        OtoType::CvEnglish => "4",
        OtoType::Arpasing => "5",
        OtoType::ChineseCvvc => "6",
    };
    loop {
        print!(
            "Select 1/2/3/4/5/6 [{} = {}]: ",
            default_num,
            detected.label()
        );
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        let n = std::io::stdin()
            .read_line(&mut line)
            .map_err(|e| format!("cannot read choice: {}", e))?;
        if n == 0 {
            println!();
            return Err(
                "no choice entered; oto.ini was not changed (run again and select 1-6, or pass --type cv|vcv|cvvc|c+v|arpasing|chinese or --yes)"
                    .to_string(),
            );
        }
        let answer = line.trim().to_ascii_lowercase();
        match answer.as_str() {
            "" => return Ok(detected),
            "q" | "quit" | "exit" => return Err("cancelled by user".to_string()),
            // Accept the same spellings as `--type` (cv, vcv, cvvc, c+v,
            // cpv, cv+, ...).
            other => match parse_type_choice(other) {
                Ok(k) => return Ok(k),
                Err(_) => println!(
                    "Invalid choice '{}'. Please enter 1 (CV), 2 (VCV), 3 (CVVC), 4 (C+V English), 5 (Arpasing) or 6 (Chinese CVVC).",
                    other
                ),
            },
        }
    }
}

fn resolve_kind(opts: &Options) -> Result<OtoType, String> {
    if let Some(k) = opts.explicit_kind() {
        return Ok(k);
    }
    if opts.yes {
        // `--yes` uses CV with auto naming, but a confidently detected
        // English ARPAbet or Chinese CVVC bank must not be rendered with
        // Japanese CV aliases.
        let (detected, _) = detect_bank_type(opts);
        if detected.is_arpabet() || detected.is_chinese() {
            return Ok(detected);
        }
        return Ok(OtoType::Cv);
    }
    let (detected, reason) = detect_bank_type(opts);
    prompt_oto_type(detected, &reason)
}

fn naming_label(naming: Naming, roma_script: Script) -> &'static str {
    match naming {
        Naming::Romaji => {
            if roma_script == Script::Kunrei {
                "Romaji (Kunrei)"
            } else {
                "Romaji"
            }
        }
        Naming::RomajiHiragana => {
            if roma_script == Script::Kunrei {
                "Romaji (Kunrei) + Hiragana"
            } else {
                "Romaji + Hiragana"
            }
        }
        Naming::RomajiHiraganaKatakana => {
            if roma_script == Script::Kunrei {
                "Romaji (Kunrei) + Hiragana + Katakana"
            } else {
                "Romaji + Hiragana + Katakana"
            }
        }
        other => other.label(),
    }
}

fn prompt_naming(default: Naming) -> Result<Naming, String> {
    println!("Choose how generated aliases are named:");
    println!("  1) Romaji  2) Hiragana  3) Katakana  4) Romaji+Hiragana  5) Romaji+Hiragana+Katakana");
    let default_num = match default {
        Naming::Hiragana => "2",
        Naming::Katakana => "3",
        Naming::RomajiHiragana => "4",
        Naming::RomajiHiraganaKatakana => "5",
        _ => "1",
    };
    loop {
        print!(
            "Select 1/2/3/4/5 [{} = {}]: ",
            default_num,
            default.label()
        );
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        let n = std::io::stdin()
            .read_line(&mut line)
            .map_err(|e| format!("cannot read choice: {}", e))?;
        if n == 0 {
            println!();
            return Err(
                "no alias naming choice entered; oto.ini was not changed (run again and select 1-5, or pass --format / --naming / --yes)"
                    .to_string(),
            );
        }
        let choice = line.trim().to_ascii_lowercase();
        let picked = match choice.as_str() {
            "" => return Ok(default),
            "1" | "romaji" | "romanji" => Some(Naming::Romaji),
            "2" | "hiragana" | "hiranaga" => Some(Naming::Hiragana),
            "3" | "katakana" | "katanaka" => Some(Naming::Katakana),
            "4" | "rmj+hrng" | "rmj_hrng" | "romaji+hiragana" | "romaji_hiragana" => {
                Some(Naming::RomajiHiragana)
            }
            "5" | "rmj_hrng+ktnk" | "rmj+hrng+ktnk" | "romaji+hiragana+katakana"
            | "romaji_hiragana_katakana" | "all" => Some(Naming::RomajiHiraganaKatakana),
            "kunrei" | "koon" => Some(Naming::Kunrei),
            "q" | "quit" | "exit" => return Err("cancelled by user".to_string()),
            other => {
                println!(
                    "Invalid choice '{}'. Please enter 1 (Romaji), 2 (Hiragana), 3 (Katakana), 4 (Romaji + Hiragana) or 5 (Romaji + Hiragana + Katakana).",
                    other
                );
                None
            }
        };
        if let Some(p) = picked {
            return Ok(p);
        }
    }
}

/// Interactive alias-naming choice. Only asked when the user did not pick a
/// format/naming on the command line and `--yes` was not given.
fn resolve_naming_prompt(opts: &mut Options) -> Result<(), String> {
    if opts.yes || Naming::from_format(&opts.format).is_some() {
        return Ok(());
    }
    let default = detect_bank_naming(opts);
    let choice = prompt_naming(default)?;
    opts.format = choice.canonical_format().to_string();
    Ok(())
}

fn prompt_encoding(auto: TextEncoding, auto_reason: &str) -> Result<EncodingMode, String> {
    println!("Choose the oto.ini output encoding (now: {} - {}):", auto.label(), auto_reason);
    println!("  1) UTF-8  2) Shift_JIS  3) Auto");
    loop {
        print!("Select 1/2/3 [3 = Auto]: ");
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        let n = std::io::stdin()
            .read_line(&mut line)
            .map_err(|e| format!("cannot read choice: {}", e))?;
        if n == 0 {
            println!();
            return Err(
                "no output encoding choice entered; oto.ini was not changed (run again and select 1 UTF-8, 2 Shift_JIS or 3 Auto, or pass --encoding utf-8|shift_jis|auto)"
                    .to_string(),
            );
        }
        match line.trim().to_ascii_lowercase().as_str() {
            "" | "3" | "auto" => return Ok(EncodingMode::Auto),
            "1" | "utf-8" | "utf8" | "utf_8" => return Ok(EncodingMode::Utf8),
            "2" | "shift_jis" | "shift-jis" | "shiftjis" | "sjis" | "cp932" => {
                return Ok(EncodingMode::ShiftJis)
            }
            "q" | "quit" | "exit" => return Err("cancelled by user".to_string()),
            other => println!(
                "Invalid choice '{}'. Please enter 1 (UTF-8), 2 (Shift_JIS) or 3 (Auto).",
                other
            ),
        }
    }
}

/// Interactive output encoding choice. Only asked when the user did not pass
/// `--encoding` and `--yes` was not given.
fn resolve_encoding_prompt(opts: &mut Options) -> Result<(), String> {
    if opts.yes || opts.explicit_encoding {
        return Ok(());
    }
    let (auto, reason) = preview_auto_encoding(&opts.dir);
    let choice = prompt_encoding(auto, &reason)?;
    opts.encoding = choice;
    opts.explicit_encoding = true;
    Ok(())
}

fn prompt_custom_passes() -> Result<usize, String> {
    loop {
        print!(
            "Enter custom render passes ({}-{}) [{} = default]: ",
            CUSTOM_PASSES_MIN, CUSTOM_PASSES_MAX, DEFAULT_CUSTOM_PASSES
        );
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        let n = std::io::stdin()
            .read_line(&mut line)
            .map_err(|e| format!("cannot read render passes: {}", e))?;
        if n == 0 {
            println!();
            return Err(
                "no render pass count entered; oto.ini was not changed (run again and enter 1-64, or pass --passes N)"
                    .to_string(),
            );
        }
        let t = line.trim();
        if t.is_empty() {
            return Ok(DEFAULT_CUSTOM_PASSES);
        }
        if matches!(t.to_ascii_lowercase().as_str(), "q" | "quit" | "exit") {
            return Err("cancelled by user".to_string());
        }
        match Effort::parse_pass_count(t) {
            Ok(n) => return Ok(n),
            Err(e) => println!("{}", e),
        }
    }
}

fn prompt_effort() -> Result<Effort, String> {
    println!("Choose otogen effort level:");
    println!("  1) Low  2) Default  3) High  4) Custom (1-64 passes)");
    loop {
        print!("Select 1/2/3/4 [2 = Default]: ");
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        let n = std::io::stdin()
            .read_line(&mut line)
            .map_err(|e| format!("cannot read choice: {}", e))?;
        if n == 0 {
            println!();
            return Err(
                "no effort choice entered; oto.ini was not changed (run again and select 1 Low, 2 Default, 3 High or 4 Custom, or pass --effort low|default|high|custom)"
                    .to_string(),
            );
        }
        let choice = line.trim().to_ascii_lowercase();
        match choice.as_str() {
            "" | "2" | "default" => return Ok(Effort::Default),
            "1" | "low" => return Ok(Effort::Low),
            "3" | "high" => return Ok(Effort::High),
            "4" | "custom" => {
                let passes = prompt_custom_passes()?;
                return Ok(Effort::Custom(passes));
            }
            "q" | "quit" | "exit" => return Err("cancelled by user".to_string()),
            other => println!(
                "Invalid choice '{}'. Please enter 1 (Low), 2 (Default), 3 (High) or 4 (Custom).",
                other
            ),
        }
    }
}

/// Interactive effort choice (and custom pass count). Skipped when effort
/// was set on the CLI or `--yes` was given; `--effort custom` without a count
/// asks only for the pass count.
fn resolve_effort_prompt(opts: &mut Options) -> Result<(), String> {
    if opts.custom_passes_pending {
        let passes = if opts.yes {
            DEFAULT_CUSTOM_PASSES
        } else {
            prompt_custom_passes()?
        };
        opts.effort = Effort::Custom(passes);
        opts.custom_passes_pending = false;
        opts.explicit_effort = true;
        return Ok(());
    }
    if opts.explicit_effort || opts.yes {
        return Ok(());
    }
    opts.effort = prompt_effort()?;
    opts.explicit_effort = true;
    Ok(())
}

fn prompt_failure(e: String, show_gui: bool) -> ExitCode {
    if e == "cancelled by user" {
        println!("moresampler-rs otogen: cancelled by user; oto.ini was not changed.");
        return ExitCode::SUCCESS;
    }
    eprintln!("moresampler-rs otogen: {}", e);
    if show_gui {
        show_message(&format!("Cannot generate oto.ini:\n\n{}", e), true);
    }
    ExitCode::from(1)
}

/// Escape a string as a JSON string literal (zero-dependency).
fn json_escape(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Serialize a run summary (and its generated entries) as JSON for
/// `--report PATH`; `-` writes to stdout.
fn write_report(path: &Path, s: &Summary) -> Result<(), String> {
    let mut j = String::with_capacity(64 + s.entry_rows.len() * 80);
    j.push_str("{\n  \"tool\": \"moresampler-rs otogen\",\n");
    j.push_str("  \"oto_path\": ");
    json_escape(&s.oto_path.to_string_lossy(), &mut j);
    j.push_str(",\n  \"dry_run\": ");
    j.push_str(if s.dry_run { "true" } else { "false" });
    j.push_str(",\n  \"type\": ");
    json_escape(s.oto_type.label(), &mut j);
    j.push_str(",\n  \"naming\": ");
    json_escape(s.naming, &mut j);
    j.push_str(",\n  \"encoding\": ");
    json_escape(s.encoding, &mut j);
    j.push_str(",\n  \"encoding_source\": ");
    json_escape(&s.encoding_source, &mut j);
    j.push_str(&format!(
        ",\n  \"wav_files\": {},\n  \"entries\": {},\n  \"index_csv_aliases\": {},\n",
        s.wav_found, s.entries, s.index_entries
    ));
    j.push_str("  \"skipped\": [");
    for (i, w) in s.skipped.iter().enumerate() {
        if i > 0 {
            j.push_str(", ");
        }
        json_escape(w, &mut j);
    }
    j.push_str("],\n");
    j.push_str(&format!(
        "  \"effort\": {},\n  \"passes\": {},\n  \"selected_pass\": {},\n",
        if s.oto_type == OtoType::CvEnglish || s.oto_type == OtoType::ChineseCvvc {
            "\"n/a\"".to_string()
        } else {
            format!("\"{}\"", s.effort.label())
        },
        s.passes,
        s.selected_pass
    ));
    match s.quality {
        Some(q) if q.is_finite() => j.push_str(&format!("  \"quality\": {:.4},\n", q)),
        _ => j.push_str("  \"quality\": null,\n"),
    }
    match s.base_quality {
        Some(q) if q.is_finite() => j.push_str(&format!("  \"base_quality\": {:.4},\n", q)),
        _ => j.push_str("  \"base_quality\": null,\n"),
    }
    j.push_str("  \"learning\": ");
    json_escape(&s.learning, &mut j);
    j.push_str(",\n  \"backup\": ");
    match &s.backup {
        Some(b) => json_escape(&b.to_string_lossy(), &mut j),
        None => j.push_str("null"),
    }
    j.push_str(",\n  \"entry_list\": [\n");
    for (i, (alias, file, t)) in s.entry_rows.iter().enumerate() {
        j.push_str("    {\"alias\": ");
        json_escape(alias, &mut j);
        j.push_str(", \"file\": ");
        json_escape(file, &mut j);
        j.push_str(&format!(
            ", \"offset\": {}, \"consonant\": {}, \"cutoff\": {}, \"preutterance\": {}, \"overlap\": {}}}",
            t.offset, t.consonant, t.cutoff, t.preutterance, t.overlap
        ));
        if i + 1 < s.entry_rows.len() {
            j.push(',');
        }
        j.push('\n');
    }
    j.push_str("  ]\n}\n");

    if path == Path::new("-") {
        print!("{j}");
        let _ = std::io::Write::flush(&mut std::io::stdout());
    } else {
        fs::write(path, j.as_bytes())
            .map_err(|e| format!("cannot write {}: {}", path.display(), e))?;
    }
    Ok(())
}

fn print_summary(s: &Summary) {
    if s.dry_run {
        println!(
            "moresampler-rs otogen: dry run; {} would be written as follows (nothing was changed)",
            s.oto_path.display()
        );
    } else {
        println!("moresampler-rs otogen: generated {}", s.oto_path.display());
    }
    println!(
        "  type: {} | aliases: {} | encoding: {} ({}) | wav files: {} | entries: {} | index.csv aliases: {} | skipped: {}",
        s.oto_type.label(),
        s.naming,
        s.encoding,
        s.encoding_source,
        s.wav_found,
        s.entries,
        s.index_entries,
        s.skipped.len()
    );
    if s.oto_type == OtoType::CvEnglish || s.oto_type == OtoType::ChineseCvvc {
        // A single deterministic pass: effort and corpus learning do not
        // apply, so the classic effort/quality/learning lines would only
        // mislead.
        println!(
            "  timing: deterministic {} anchors (single pass; effort and corpus learning are not used)",
            s.oto_type.label()
        );
    } else {
        println!(
            "  effort: {} ({} render passes) | selected pass: {}",
            s.effort.label(),
            s.passes,
            s.selected_pass
        );
    }
    if let Some(b) = &s.backup {
        println!("  backup: {}", b.display());
    }

    for w in s.skipped.iter().take(8) {
        println!("  skipped: {}", w);
    }
    if s.skipped.len() > 8 {
        println!("  ... and {} more skipped entries", s.skipped.len() - 8);
    }
}

fn gui_text(s: &Summary) -> String {
    let mut t = format!(
        "oto.ini generated successfully.\n\nType: {}\nAliases: {}\nFile: {}\nWAV files found: {}\nGenerated entries: {}\nSkipped entries: {}",
        s.oto_type.label(),
        s.naming,
        s.oto_path.display(),
        s.wav_found,
        s.entries,
        s.skipped.len()
    );
    if s.oto_type == OtoType::CvEnglish || s.oto_type == OtoType::ChineseCvvc {
        t.push_str(&format!(
            "\nEncoding: {} ({})\nTiming: deterministic {} anchors (single pass)",
            s.encoding,
            s.encoding_source,
            s.oto_type.label()
        ));
    } else {
        t.push_str(&format!(
            "\nEncoding: {} ({})\nEffort: {} ({} render passes)\nLearning: {}",
            s.encoding,
            s.encoding_source,
            s.effort.label(),
            s.passes,
            s.learning
        ));
    }
    if let Some(b) = &s.backup {
        t.push_str(&format!("\nBackup: {}", b.display()));
    }
    t
}

/// Entry point used by `main.rs`. `drag_drop` is true for the single-directory
/// invocation produced when a folder is dropped onto the executable.
#[cold]
#[inline(never)]
pub fn run_cli(args: &[OsString], drag_drop: bool) -> ExitCode {
    let show_gui = drag_drop && should_show_gui();
    let parsed = match parse_options(args) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("moresampler-rs otogen: {}", e);
            if show_gui {
                show_message(&format!("Cannot generate oto.ini:\n\n{}", e), true);
            }
            return ExitCode::from(1);
        }
    };
    match parsed {
        Parsed::Help => {
            print!("{}", OTOGEN_USAGE);
            ExitCode::SUCCESS
        }
        Parsed::Run(mut opts) => {
            let kind = match resolve_kind(&opts) {
                Ok(k) => k,
                Err(e) => return prompt_failure(e, show_gui),
            };
            // Both English ARPAbet styles use ARPAbet aliases, so the
            // Japanese naming choice never applies. C+V English is also
            // single-pass deterministic (no effort question); Arpasing and
            // Japanese banks keep the classic order: naming, encoding,
            // effort.
            if !kind.is_arpabet() && !kind.is_chinese() {
                if let Err(e) = resolve_naming_prompt(&mut opts) {
                    return prompt_failure(e, show_gui);
                }
            }
            if let Err(e) = resolve_encoding_prompt(&mut opts) {
                return prompt_failure(e, show_gui);
            }
            if kind != OtoType::CvEnglish && kind != OtoType::ChineseCvvc {
                if let Err(e) = resolve_effort_prompt(&mut opts) {
                    return prompt_failure(e, show_gui);
                }
            }
            match generate_as(&opts, kind) {
                Ok(s) => {
                    print_summary(&s);
                    if show_gui {
                        show_message(&gui_text(&s), false);
                    }
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("moresampler-rs otogen: {}", e);
                    if show_gui {
                        show_message(&format!("Cannot generate oto.ini:\n\n{}", e), true);
                    }
                    ExitCode::from(1)
                }
            }
        }
    }
}

fn should_show_gui() -> bool {
    if std::env::var_os("MORESAMPLER_NO_GUI").is_some() {
        return false;
    }
    #[cfg(windows)]
    {
        win::is_explorer_launch()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

fn show_message(text: &str, is_error: bool) {
    #[cfg(windows)]
    win::message_box(text, is_error);
    #[cfg(not(windows))]
    {
        let _ = (text, is_error);
    }
}

#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetConsoleWindow() -> *mut c_void;
        fn GetConsoleProcessList(list: *mut u32, count: u32) -> u32;
        fn GetStdHandle(std_handle: u32) -> *mut c_void;
        fn GetFileType(h: *mut c_void) -> u32;
        fn MultiByteToWideChar(
            code_page: u32,
            flags: u32,
            multibyte: *const u8,
            cb_multibyte: i32,
            wide: *mut u16,
            cch_wide: i32,
        ) -> i32;
    }

    #[link(name = "user32")]
    extern "system" {
        fn MessageBoxW(hwnd: *mut c_void, text: *const u16, caption: *const u16, utype: u32) -> i32;
    }

    pub fn acp_to_string(bytes: &[u8]) -> Option<String> {
        if bytes.is_empty() {
            return Some(String::new());
        }
        unsafe {
            let n = MultiByteToWideChar(
                0,
                0,
                bytes.as_ptr(),
                bytes.len() as i32,
                std::ptr::null_mut(),
                0,
            );
            if n <= 0 {
                return None;
            }
            let mut w = vec![0u16; n as usize];
            let got = MultiByteToWideChar(
                0,
                0,
                bytes.as_ptr(),
                bytes.len() as i32,
                w.as_mut_ptr(),
                n,
            );
            if got <= 0 {
                return None;
            }
            w.truncate(got as usize);
            Some(String::from_utf16_lossy(&w))
        }
    }

    pub fn is_explorer_launch() -> bool {
        unsafe {
            let hwnd = GetConsoleWindow();
            if hwnd.is_null() {
                return false;
            }
            let mut pids = [0u32; 4];
            let n = GetConsoleProcessList(pids.as_mut_ptr(), pids.len() as u32);
            if n == 0 || n > 1 {
                return false;
            }
            let out = GetStdHandle((-11i32) as u32);
            GetFileType(out) == 2 // FILE_TYPE_CHAR: console attached to this process only
        }
    }

    pub fn message_box(text: &str, is_error: bool) {
        let text_w: Vec<u16> = std::ffi::OsStr::new(text)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let cap_w: Vec<u16> = std::ffi::OsStr::new("moresampler-rs otogen")
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let flags = 0x0000_0000u32
            | if is_error { 0x10 } else { 0x40 }
            | 0x0001_0000; // MB_SETFOREGROUND
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                text_w.as_ptr(),
                cap_w.as_ptr(),
                flags,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn osv(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }

    #[test]
    fn csv_fields_handle_quotes_and_commas() {
        let f = parse_csv_fields("\"a,b.wav\",alias one,alias2");
        assert_eq!(f, vec!["a,b.wav", "alias one", "alias2"]);
        let f = parse_csv_fields("ka.wav,ka");
        assert_eq!(f, vec!["ka.wav", "ka"]);
    }

    #[test]
    fn options_parse_types_and_styles() {
        let tmp = std::env::temp_dir().join("moresampler_rs_otogen_opt_test");
        let _ = fs::create_dir_all(&tmp);
        let p = parse_options(&osv(&[
            tmp.to_str().unwrap(),
            "--format=romaji",
            "--yes",
            "--vcv",
            "2",
            "--suffix",
            "_v2",
            "--update",
        ]))
        .unwrap();
        match p {
            Parsed::Run(o) => {
                assert_eq!(o.format, "romaji");
                assert_eq!(o.vcv_flag, Some(true));
                assert_eq!(o.vcv_alias, Some(2));
                assert_eq!(o.suffix, "_v2");
                assert!(o.update);
                assert!(o.yes);
                assert_eq!(o.explicit_kind(), Some(OtoType::Vcv));
            }
            _ => panic!("expected Run"),
        }
        let p = parse_options(&osv(&[tmp.to_str().unwrap(), "--type", "cvvc"])).unwrap();
        match p {
            Parsed::Run(o) => {
                assert_eq!(o.explicit_kind(), Some(OtoType::Cvvc));
                assert!(!o.yes);
            }
            _ => panic!("expected Run"),
        }
        let p = parse_options(&osv(&[
            tmp.to_str().unwrap(),
            "--cvvc=3",
            "--no-vcv",
            "--exclude",
        ]))
        .unwrap();
        match p {
            Parsed::Run(o) => {
                assert_eq!(o.cvvc_alias, Some(3));
                assert_eq!(o.explicit_kind(), Some(OtoType::Cvvc));
                assert!(o.exclude);
            }
            _ => panic!("expected Run"),
        }
        let e = parse_options(&osv(&[tmp.to_str().unwrap(), "--type", "bad"]));
        assert!(e.is_err());
        let e = parse_options(&osv(&[tmp.to_str().unwrap(), "--bogus"]));
        assert!(e.is_err());
        let h = parse_options(&osv(&[tmp.to_str().unwrap(), "--help"])).unwrap();
        assert!(matches!(h, Parsed::Help));
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn alias_normalization_and_suffix() {
        assert_eq!(format_alias_value("ka", "_v2"), "ka_v2");
        assert_eq!(format_alias_value("ka_v2", "_v2"), "ka_v2");
        assert_eq!(normalize_alias(" a,b=c \n", "x"), "a b c");
        assert_eq!(normalize_alias("   ", "fallback"), "fallback");
    }

    #[test]
    fn style_flags_match_table() {
        // Legacy VCV 1..7 keep their exact meaning (hira, kata, roma, phon).
        assert_eq!(style_vcv_flags(1), StyleFlags::new(true, false, false, false));
        assert_eq!(style_vcv_flags(2), StyleFlags::new(false, false, true, false));
        assert_eq!(style_vcv_flags(3), StyleFlags::new(false, false, false, true));
        assert_eq!(style_vcv_flags(4), StyleFlags::new(false, false, true, true));
        assert_eq!(style_vcv_flags(5), StyleFlags::new(true, false, true, false));
        assert_eq!(style_vcv_flags(6), StyleFlags::new(true, false, false, true));
        assert_eq!(style_vcv_flags(7), StyleFlags::new(true, false, true, true));
        // New Katakana / combined styles.
        assert_eq!(style_vcv_flags(8), StyleFlags::new(false, true, false, false));
        assert_eq!(style_vcv_flags(9), StyleFlags::new(false, true, false, true));
        assert_eq!(style_vcv_flags(10), StyleFlags::new(true, true, false, false));
        assert_eq!(style_vcv_flags(11), StyleFlags::new(true, true, false, true));
        assert_eq!(style_vcv_flags(12), StyleFlags::new(true, true, true, false));
        assert_eq!(style_vcv_flags(13), StyleFlags::new(true, true, true, true));
        assert_eq!(style_vcv_flags(14), StyleFlags::new(false, true, true, false));
        assert_eq!(style_vcv_flags(15), StyleFlags::new(false, true, true, true));
        // Legacy CVVC 1..4 keep their exact meaning; 5..8 add Katakana.
        assert_eq!(style_cvvc_flags(1), StyleFlags::new(false, false, false, true));
        assert_eq!(style_cvvc_flags(2), StyleFlags::new(false, false, true, true));
        assert_eq!(style_cvvc_flags(3), StyleFlags::new(true, false, false, true));
        assert_eq!(style_cvvc_flags(4), StyleFlags::new(true, false, true, true));
        assert_eq!(style_cvvc_flags(5), StyleFlags::new(false, true, false, true));
        assert_eq!(style_cvvc_flags(6), StyleFlags::new(true, true, false, true));
        assert_eq!(style_cvvc_flags(7), StyleFlags::new(true, true, true, true));
        assert_eq!(style_cvvc_flags(8), StyleFlags::new(false, true, true, true));
    }

    fn synthetic_tone(seconds: f32, freq: f32, silence_seconds: f32) -> Vec<f32> {
        let fs = 44100u32;
        let n = (fs as f32 * seconds) as usize;
        let mut samples: Vec<f32> = (0..n)
            .map(|i| {
                let t = i as f32 / fs as f32;
                let env = (std::f32::consts::PI * (t / seconds)).sin().max(0.0);
                0.3 * env * (2.0 * std::f32::consts::PI * freq * t).sin()
            })
            .collect();
        let silence_n = (fs as f32 * silence_seconds) as usize;
        samples.extend(std::iter::repeat_n(0.0f32, silence_n));
        samples
    }

    #[test]
    fn timing_on_synthetic_tone_has_valid_values() {
        let tmp = std::env::temp_dir().join("moresampler_rs_otogen_tone_test.wav");
        let samples = synthetic_tone(0.5, 220.0, 0.0);
        crate::audio::write_wav(&tmp, &samples, 44100, 16).unwrap();
        let f = analyze_features(&tmp, false).unwrap();
        let p = RenderParams::base();
        let t = base_timing(&f, false, &p, &p.cv_tune);
        assert!(t.preutterance > 0 && t.overlap > 0 && t.consonant >= t.preutterance);
        assert!(t.cutoff < 50);
        let _ = fs::remove_file(&tmp);
    }

    #[test]
    fn cutoff_trims_trailing_silence_from_end() {
        let tmp = std::env::temp_dir().join("moresampler_rs_otogen_tail_test.wav");
        let samples = synthetic_tone(0.3, 220.0, 0.3);
        crate::audio::write_wav(&tmp, &samples, 44100, 16).unwrap();
        let f = analyze_features(&tmp, false).unwrap();
        let p = RenderParams::base();
        let t = base_timing(&f, true, &p, &p.cv_tune);
        assert!(
            t.cutoff >= 200 && t.cutoff <= 310,
            "cutoff should be distance from end (~285 ms), got {}",
            t.cutoff
        );
        let total_ms = (samples.len() as f64 / 44100.0 * 1000.0) as u32;
        assert!(t.offset + t.cutoff < total_ms);
        let _ = fs::remove_file(&tmp);
    }

    #[test]
    fn generate_vcv_and_cvvc_aliases_from_synthetic_bank() {
        let root = std::env::temp_dir().join("moresampler_rs_otogen_gen_test");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let samples = synthetic_tone(0.3, 220.0, 0.05);
        crate::audio::write_wav(&root.join("ka.wav"), &samples, 44100, 16).unwrap();
        crate::audio::write_wav(&root.join("a.wav"), &samples, 44100, 16).unwrap();
        let base = Options::new_test(root.clone());

        let s = generate_as(&base, OtoType::Vcv).unwrap();
        assert_eq!(s.oto_type, OtoType::Vcv);
        let text = fs::read_to_string(&s.oto_path).unwrap();
        for expected in [
            "ka.wav=ka,",
            "ka.wav=- ka,",
            "ka.wav=a ka,",
            "ka.wav=n ka,",
            "a.wav=- a,",
            "a.wav=i a,",
            "a.wav=n a,",
        ] {
            assert!(text.contains(expected), "missing '{}' in:\n{}", expected, text);
        }
        let s = generate_as(&base, OtoType::Cvvc).unwrap();
        let text = fs::read_to_string(&s.oto_path).unwrap();
        for expected in ["ka.wav=ka,", "ka.wav=k a,", "ka.wav=- k,", "a.wav=a,", "a.wav=a -,"] {
            assert!(text.contains(expected), "missing '{}' in:\n{}", expected, text);
        }
        // A CV recording should not own the standalone vowel alias when a
        // vowel-only recording exists.
        assert!(text.contains("a.wav=a,") && !text.contains("ka.wav=a,"));

        let mut hira = base.clone();
        hira.format = "hiragana".to_string();
        let s = generate_as(&hira, OtoType::Vcv).unwrap();
        let text = fs::read_to_string(&s.oto_path).unwrap();
        assert!(text.contains("ka.wav=か,"), "{}", text);
        assert!(text.contains("ka.wav=- か,"), "{}", text);
        assert!(text.contains("ka.wav=a か,"), "{}", text);
        assert!(text.contains("ka.wav=n か,"), "{}", text);
        let _ = fs::remove_dir_all(&root);
    }

    fn oto_aliases_for(text: &str, filename: &str) -> Vec<String> {
        let prefix = format!("{}=", filename);
        text.lines()
            .filter_map(|line| line.strip_prefix(&prefix))
            .filter_map(|rest| rest.split(',').next())
            .map(|s| s.to_string())
            .collect()
    }

    #[test]
    fn dedicated_vcv_recordings_render_in_selected_style() {
        let root = std::env::temp_dir().join("moresampler_rs_otogen_dedicated_vcv_test");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let samples = synthetic_tone(0.3, 220.0, 0.05);
        // Leading separators (`_shi`, `-ka`) and space-separated `a ka` are
        // dedicated VCV entries; `a_ka`/`n_ka`/`a-ka` are handled as 2-mora
        // separator sequences (tested below).
        for name in ["_shi.wav", "-ka.wav", "a ka.wav"] {
            crate::audio::write_wav(&root.join(name), &samples, 44100, 16).unwrap();
        }

        // Default auto format (romaji, no kana hints): one normalized alias
        // per dedicated file.
        let opts = Options::new_test(root.clone());
        let s = generate_as(&opts, OtoType::Vcv).unwrap();
        assert_eq!(s.entries, 3, "each dedicated file should get one alias");
        let text = fs::read_to_string(&s.oto_path).unwrap();
        assert_eq!(oto_aliases_for(&text, "_shi.wav"), vec!["- shi"]);
        assert_eq!(oto_aliases_for(&text, "-ka.wav"), vec!["- ka"]);
        assert_eq!(oto_aliases_for(&text, "a ka.wav"), vec!["a ka"]);
        for raw in ["_shi", "-ka", "a_ka", "a-ka", "a k a"] {
            let all = oto_aliases_for(&text, "a ka.wav");
            assert!(!all.contains(&raw.to_string()), "raw '{}' in:\n{}", raw, text);
        }

        // Hiragana VCV normalizes dedicated entries to kana.
        let mut hira = Options::new_test(root.clone());
        hira.format = "hiragana".to_string();
        let s = generate_as(&hira, OtoType::Vcv).unwrap();
        let text = fs::read_to_string(&s.oto_path).unwrap();
        assert_eq!(oto_aliases_for(&text, "_shi.wav"), vec!["- し"]);
        assert_eq!(oto_aliases_for(&text, "-ka.wav"), vec!["- か"]);
        assert_eq!(oto_aliases_for(&text, "a ka.wav"), vec!["a か"]);

        // Style 7 emits hiragana + romaji + phoneme forms for a dedicated entry.
        let mut all = Options::new_test(root.clone());
        all.format = "romaji".to_string();
        all.vcv_alias = Some(7);
        let s = generate_as(&all, OtoType::Vcv).unwrap();
        let text = fs::read_to_string(&s.oto_path).unwrap();
        let mut aliases = oto_aliases_for(&text, "a ka.wav");
        aliases.sort();
        assert_eq!(aliases, vec!["a k a", "a ka", "a か"]);

        // CVVC mode preserves dedicated VCV files as normalized VCV aliases
        // instead of expanding them into CV aliases. Remove the previous
        // hiragana oto.ini so auto script detection starts fresh (romaji).
        let _ = fs::remove_file(root.join("oto.ini"));
        let s = generate_as(&opts, OtoType::Cvvc).unwrap();
        let text = fs::read_to_string(&s.oto_path).unwrap();
        let a_ka = oto_aliases_for(&text, "a ka.wav");
        assert_eq!(a_ka.len(), 1);
        assert!(a_ka[0].starts_with("a ka"), "{:?}", a_ka);
        assert!(!text.contains("a ka.wav=k a,"), "{}", text);

        // CV mode keeps the raw file stem aliases untouched.
        let s = generate_as(&opts, OtoType::Cv).unwrap();
        let text = fs::read_to_string(&s.oto_path).unwrap();
        assert_eq!(oto_aliases_for(&text, "_shi.wav"), vec!["_shi"]);
        assert_eq!(oto_aliases_for(&text, "-ka.wav"), vec!["-ka"]);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn separator_sequences_split_into_moras() {
        let root = std::env::temp_dir().join("moresampler_rs_otogen_sep_seq_test");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        let make_seq = |count: usize| -> Vec<f32> {
            let fs_rate = 44100u32;
            let mut samples = Vec::new();
            for i in 0..count {
                let freq = 200.0 + (i as f32) * 20.0;
                let n = (fs_rate as f32 * 0.30) as usize;
                for j in 0..n {
                    let t = j as f32 / fs_rate as f32;
                    let env = (std::f32::consts::PI * (t / 0.30)).sin().max(0.0);
                    samples.push(0.3 * env * (2.0 * std::f32::consts::PI * freq * t).sin());
                }
                samples.extend(std::iter::repeat_n(0.0f32, (fs_rate as f32 * 0.02) as usize));
            }
            samples
        };
        crate::audio::write_wav(&root.join("ka_ki_ku_ke.wav"), &make_seq(4), 44100, 16).unwrap();
        crate::audio::write_wav(&root.join("sa-si-su.wav"), &make_seq(3), 44100, 16).unwrap();
        crate::audio::write_wav(&root.join("ma_mi_mu_me_ma.wav"), &make_seq(5), 44100, 16).unwrap();
        crate::audio::write_wav(&root.join("ta.wav"), &make_seq(3), 44100, 16).unwrap();
        fs::write(root.join("index.csv"), "ta.wav,ta/ti/tu\n").unwrap();

        // CV mode: each separator token becomes its own mora entry in order.
        // Repeated moras keep duplicate aliases instead of `_2` suffixes.
        let opts = Options::new_test(root.clone());
        let s = generate_as(&opts, OtoType::Cv).unwrap();
        let text = fs::read_to_string(&s.oto_path).unwrap();
        assert_eq!(
            oto_aliases_for(&text, "ka_ki_ku_ke.wav"),
            vec!["ka", "ki", "ku", "ke"]
        );
        assert_eq!(oto_aliases_for(&text, "sa-si-su.wav"), vec!["sa", "si", "su"]);
        assert_eq!(
            oto_aliases_for(&text, "ma_mi_mu_me_ma.wav"),
            vec!["ma", "mi", "mu", "me", "ma"]
        );
        assert_eq!(oto_aliases_for(&text, "ta.wav"), vec!["ta", "ti", "tu"]);

        // CVVC mode: sequential CVVC aliases with transitions.
        let s = generate_as(&opts, OtoType::Cvvc).unwrap();
        let text = fs::read_to_string(&s.oto_path).unwrap();
        let cvvc = oto_aliases_for(&text, "ka_ki_ku_ke.wav");
        for expected in ["- k", "ka", "k a", "a k", "ki", "i k", "ku", "u k", "ke", "k e", "e -"] {
            assert!(
                cvvc.contains(&expected.to_string()),
                "missing CVVC '{}' in {:?}\n{}",
                expected,
                cvvc,
                text
            );
        }
        let slash = oto_aliases_for(&text, "ta.wav");
        for expected in ["- t", "ta", "a t", "ti", "i t", "tu", "u -"] {
            assert!(
                slash.contains(&expected.to_string()),
                "missing slash-sequence '{}' in {:?}\n{}",
                expected,
                slash,
                text
            );
        }

        // VCV mode: sequential VCV transitions + trailing release.
        let s = generate_as(&opts, OtoType::Vcv).unwrap();
        let text = fs::read_to_string(&s.oto_path).unwrap();
        let vcv = oto_aliases_for(&text, "sa-si-su.wav");
        for expected in ["- sa", "a si", "i su"] {
            assert!(
                vcv.contains(&expected.to_string()),
                "missing VCV '{}' in {:?}\n{}",
                expected,
                vcv,
                text
            );
        }
        // Trailing release `u -` is emitted once (shared alias) for the bank.
        assert!(text.contains("=u -,"), "{}", text);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn auto_detects_bank_type_and_script() {
        let root = std::env::temp_dir().join("moresampler_rs_otogen_autodetect_test");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let samples = synthetic_tone(0.3, 220.0, 0.05);
        crate::audio::write_wav(&root.join("ka.wav"), &samples, 44100, 16).unwrap();
        let opts = Options::new_test(root.clone());
        let (k, _) = detect_bank_type(&opts);
        assert_eq!(k, OtoType::Cv);

        // Continuous multi-mora recording with N row suggests CVVC.
        let mut seq_samples = Vec::new();
        for i in 0..4 {
            let freq = 200.0 + i as f32 * 20.0;
            let n = 13230usize;
            for j in 0..n {
                let t = j as f32 / 44100.0;
                let env = (std::f32::consts::PI * (t / 0.3)).sin().max(0.0);
                seq_samples.push(0.3 * env * (2.0 * std::f32::consts::PI * freq * t).sin());
            }
        }
        crate::audio::write_wav(&root.join("ka-ki-ku-N.wav"), &seq_samples, 44100, 16).unwrap();
        let (k, reason) = detect_bank_type(&opts);
        assert_eq!(k, OtoType::Cvvc, "{}", reason);
        assert!(reason.contains("multi-mora"), "{}", reason);

        // Existing CVVC oto.ini hints also auto-select CVVC + hiragana script.
        fs::write(
            root.join("oto.ini"),
            "ka-ki-ku-N.wav=- k,0,100,500,100,50\nka-ki-ku-N.wav=か,100,100,400,90,45\nka-ki-ku-N.wav=a k,200,120,300,110,100\n",
        )
        .unwrap();
        let (k, _) = detect_bank_type(&opts);
        assert_eq!(k, OtoType::Cvvc);
        let mut opts2 = opts.clone();
        let script = detect_bank_script(&root, &[]);
        assert_eq!(script, Some(Script::Hiragana));

        // Explicit --format romaji and --type auto parse correctly.
        let parsed = parse_options(&osv(&[
            root.to_str().unwrap(),
            "--type",
            "auto",
            "--format",
            "auto",
        ]))
        .unwrap();
        match parsed {
            Parsed::Run(o) => {
                assert_eq!(o.explicit_kind(), None);
                assert_eq!(o.format, "auto");
            }
            _ => panic!("expected Run"),
        }
        opts2.explicit_type = Some(OtoType::Vcv);
        let s = generate_as(&opts2, OtoType::Vcv).unwrap();
        let _ = s;
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn ambiguous_n_a_alias_follows_render_type() {
        let root = std::env::temp_dir().join("moresampler_rs_otogen_n_a_test");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let samples = synthetic_tone(0.3, 220.0, 0.05);
        crate::audio::write_wav(&root.join("na.wav"), &samples, 44100, 16).unwrap();
        crate::audio::write_wav(&root.join("a.wav"), &samples, 44100, 16).unwrap();
        fs::write(root.join("index.csv"), "na.wav,n a\na.wav,a\n").unwrap();

        // In VCV mode `n a` is the ん→あ transition (hiragana: ん あ), kept
        // as a single dedicated alias and not expanded into CV aliases.
        let mut opts = Options::new_test(root.clone());
        opts.format = "hiragana".to_string();
        let s = generate_as(&opts, OtoType::Vcv).unwrap();
        let text = fs::read_to_string(&s.oto_path).unwrap();
        assert_eq!(oto_aliases_for(&text, "na.wav"), vec!["n あ"]);
        assert!(!text.contains("na.wav=- な,"), "{}", text);

        // In CVVC mode the same alias is the phoneme spelling of な. Remove the
        // hiragana oto.ini first so auto script detection starts fresh.
        let _ = fs::remove_file(root.join("oto.ini"));
        let opts = Options::new_test(root.clone());
        let s = generate_as(&opts, OtoType::Cvvc).unwrap();
        let text = fs::read_to_string(&s.oto_path).unwrap();
        for expected in ["na.wav=na,", "na.wav=n a,", "na.wav=- n,", "a.wav=a,", "a.wav=a -,"] {
            assert!(text.contains(expected), "missing '{}' in:\n{}", expected, text);
        }
        assert!(!text.contains("na.wav=a -,"), "{}", text);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn format_and_exclude_control_generated_aliases() {
        let root = std::env::temp_dir().join("moresampler_rs_otogen_fmt_test");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let samples = synthetic_tone(0.3, 220.0, 0.05);
        for name in ["ka.wav", "si.wav", "a.wav"] {
            crate::audio::write_wav(&root.join(name), &samples, 44100, 16).unwrap();
        }
        fs::write(
            root.join("index.csv"),
            "ka.wav,ka\nsi.wav,si\na.wav,a\n",
        )
        .unwrap();

        // Hiragana format converts romaji index aliases (si -> すぃ).
        let mut opts = Options::new_test(root.clone());
        opts.format = "hiragana".to_string();
        let s = generate_as(&opts, OtoType::Cv).unwrap();
        let text = fs::read_to_string(&s.oto_path).unwrap();
        for expected in ["ka.wav=か,", "si.wav=すぃ,", "a.wav=あ,"] {
            assert!(text.contains(expected), "missing '{}' in:\n{}", expected, text);
        }

        // VCV style 5 = hiragana + romaji.
        opts.vcv_alias = Some(5);
        let s = generate_as(&opts, OtoType::Vcv).unwrap();
        let text = fs::read_to_string(&s.oto_path).unwrap();
        for expected in [
            "ka.wav=か,",
            "ka.wav=- か,",
            "ka.wav=- ka,",
            "ka.wav=a か,",
            "ka.wav=a ka,",
            "ka.wav=n か,",
            "ka.wav=n ka,",
            "si.wav=すぃ,",
            "si.wav=a si,",
            "si.wav=n すぃ,",
        ] {
            assert!(text.contains(expected), "missing '{}' in:\n{}", expected, text);
        }

        // CVVC with --exclude drops phoneme aliases when other forms exist.
        let mut opts = Options::new_test(root.clone());
        opts.format = "hiragana".to_string();
        opts.exclude = true;
        let s = generate_as(&opts, OtoType::Cvvc).unwrap();
        let text = fs::read_to_string(&s.oto_path).unwrap();
        for expected in [
            "ka.wav=か,",
            "ka.wav=- k,",
            "a.wav=a -,",
            "si.wav=すぃ,",
            "si.wav=- s,",
            "si.wav=i -,",
        ] {
            assert!(text.contains(expected), "missing '{}' in:\n{}", expected, text);
        }
        assert!(!text.contains("ka.wav=k a,"), "{}", text);
        assert!(!text.contains("si.wav=s i,"), "{}", text);
        // Shared boundary aliases are owned by the vowel-only recording.
        assert!(!text.contains("ka.wav=a -,"), "{}", text);

        // Romaji format converts kana index aliases back to romaji.
        fs::write(root.join("index.csv"), "ka.wav,か\nsi.wav,し\na.wav,あ\n").unwrap();
        let mut opts = Options::new_test(root.clone());
        opts.format = "romaji".to_string();
        let s = generate_as(&opts, OtoType::Cv).unwrap();
        let text = fs::read_to_string(&s.oto_path).unwrap();
        for expected in ["ka.wav=ka,", "si.wav=shi,", "a.wav=a,"] {
            assert!(text.contains(expected), "missing '{}' in:\n{}", expected, text);
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn naming_options_parse_and_map_to_formats() {
        let tmp = std::env::temp_dir().join("moresampler_rs_otogen_naming_opt_test");
        let _ = fs::create_dir_all(&tmp);
        let dir = tmp.to_str().unwrap();

        // Legacy --format numbers keep their historical meanings.
        for (value, want) in [
            ("1", Naming::Hiragana),
            ("2", Naming::Romaji),
            ("3", Naming::English),
            ("hiragana", Naming::Hiragana),
            ("romaji", Naming::Romaji),
            ("english", Naming::English),
            ("katakana", Naming::Katakana),
            ("kunrei", Naming::Kunrei),
            ("koon", Naming::Kunrei),
            ("romaji_hiragana", Naming::RomajiHiragana),
            ("rmj+hrng", Naming::RomajiHiragana),
            ("RMJ_HRNG", Naming::RomajiHiragana),
            ("romaji_hiragana_katakana", Naming::RomajiHiraganaKatakana),
            ("rmj_hrng+ktnk", Naming::RomajiHiraganaKatakana),
            ("RMJ+HRNG+KTNK", Naming::RomajiHiraganaKatakana),
            ("all", Naming::RomajiHiraganaKatakana),
        ] {
            let p = parse_options(&osv(&[dir, "--format", value])).unwrap();
            match p {
                Parsed::Run(o) => {
                    assert_eq!(
                        Naming::from_format(&o.format),
                        Some(want),
                        "--format {}",
                        value
                    );
                }
                _ => panic!("expected Run for --format {}", value),
            }
        }
        // --naming uses the interactive prompt numbering 1..5.
        for (value, want) in [
            ("1", Some(Naming::Romaji)),
            ("2", Some(Naming::Hiragana)),
            ("3", Some(Naming::Katakana)),
            ("4", Some(Naming::RomajiHiragana)),
            ("5", Some(Naming::RomajiHiraganaKatakana)),
            ("RMJ+HRNG", Some(Naming::RomajiHiragana)),
            ("RMJ_HRNG+KTNK", Some(Naming::RomajiHiraganaKatakana)),
            ("auto", None),
        ] {
            let p = parse_options(&osv(&[dir, "--naming", value])).unwrap();
            match p {
                Parsed::Run(o) => {
                    assert_eq!(Naming::from_format(&o.format), want, "--naming {}", value);
                }
                _ => panic!("expected Run for --naming {}", value),
            }
        }
        // --format auto and --naming auto both select detection.
        for args in [
            vec![dir, "--format", "auto"],
            vec![dir, "--naming=auto"],
        ] {
            match parse_options(&osv(&args)).unwrap() {
                Parsed::Run(o) => {
                    assert_eq!(o.format, "auto");
                    assert_eq!(Naming::from_format(&o.format), None);
                }
                _ => panic!("expected Run"),
            }
        }
        assert!(parse_options(&osv(&[dir, "--format", "weird"])).is_err());
        assert!(parse_options(&osv(&[dir, "--naming", "6"])).is_err());
        // Style ranges: VCV 1..15, CVVC 1..8.
        assert!(parse_options(&osv(&[dir, "--vcv", "15"])).is_ok());
        assert!(parse_options(&osv(&[dir, "--vcv", "16"])).is_err());
        assert!(parse_options(&osv(&[dir, "--cvvc", "8"])).is_ok());
        assert!(parse_options(&osv(&[dir, "--cvvc", "9"])).is_err());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn naming_modes_emit_scripts_and_combinations_for_cv_vcv_cvvc() {
        let root = std::env::temp_dir().join("moresampler_rs_otogen_naming_bank_test");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let samples = synthetic_tone(0.3, 220.0, 0.05);
        for name in ["ka.wav", "shi.wav", "a.wav"] {
            crate::audio::write_wav(&root.join(name), &samples, 44100, 16).unwrap();
        }
        fs::write(
            root.join("index.csv"),
            "ka.wav,ka\nshi.wav,し\na.wav,あ\n",
        )
        .unwrap();
        let with_naming = |naming: &str| {
            let mut o = Options::new_test(root.clone());
            o.format = naming.to_string();
            o
        };

        // CV: 1 Romaji, 2 Hiragana, 3 Katakana, 4 Romaji+Hiragana,
        // 5 Romaji+Hiragana+Katakana.
        for (format, ka, shi, a) in [
            ("romaji", vec!["ka"], vec!["shi"], vec!["a"]),
            ("hiragana", vec!["か"], vec!["し"], vec!["あ"]),
            ("katakana", vec!["カ"], vec!["シ"], vec!["ア"]),
            ("romaji_hiragana", vec!["ka", "か"], vec!["shi", "し"], vec!["a", "あ"]),
            (
                "romaji_hiragana_katakana",
                vec!["ka", "か", "カ"],
                vec!["shi", "し", "シ"],
                vec!["a", "あ", "ア"],
            ),
        ] {
            let s = generate_as(&with_naming(format), OtoType::Cv).unwrap();
            assert_eq!(s.naming, naming_label(Naming::from_format(format).unwrap(), Script::Romaji));
            let text = fs::read_to_string(&s.oto_path).unwrap();
            assert_eq!(oto_aliases_for(&text, "ka.wav"), ka, "{} CV ka\n{}", format, text);
            assert_eq!(oto_aliases_for(&text, "shi.wav"), shi, "{} CV shi\n{}", format, text);
            assert_eq!(oto_aliases_for(&text, "a.wav"), a, "{} CV a\n{}", format, text);
        }

        // VCV: defaults follow the chosen naming (no phoneme aliases).
        let s = generate_as(&with_naming("romaji"), OtoType::Vcv).unwrap();
        let text = fs::read_to_string(&s.oto_path).unwrap();
        for expected in ["ka.wav=- ka,", "ka.wav=a ka,", "ka.wav=n ka,", "shi.wav=- shi,", "shi.wav=a shi,"] {
            assert!(text.contains(expected), "missing '{}' in:\n{}", expected, text);
        }
        assert!(!text.contains("か"), "{}", text);
        assert!(!text.contains("カ"), "{}", text);
        assert!(!text.contains("a k a"), "{}", text);

        let s = generate_as(&with_naming("hiragana"), OtoType::Vcv).unwrap();
        let text = fs::read_to_string(&s.oto_path).unwrap();
        for expected in ["ka.wav=- か,", "ka.wav=a か,", "ka.wav=n か,", "shi.wav=- し,", "shi.wav=a し,"] {
            assert!(text.contains(expected), "missing '{}' in:\n{}", expected, text);
        }
        assert!(!text.contains("カ"), "{}", text);
        assert!(!text.contains("- ka"), "{}", text);

        let s = generate_as(&with_naming("katakana"), OtoType::Vcv).unwrap();
        let text = fs::read_to_string(&s.oto_path).unwrap();
        for expected in [
            "ka.wav=- カ,",
            "ka.wav=a カ,",
            "ka.wav=n カ,",
            "shi.wav=- シ,",
            "shi.wav=a シ,",
            "a.wav=- ア,",
            "a.wav=i ア,",
            "a.wav=n ア,",
        ] {
            assert!(text.contains(expected), "missing '{}' in:\n{}", expected, text);
        }
        assert!(!text.contains("か"), "{}", text);
        assert!(!text.contains("- ka"), "{}", text);

        let s = generate_as(&with_naming("romaji_hiragana"), OtoType::Vcv).unwrap();
        let text = fs::read_to_string(&s.oto_path).unwrap();
        for expected in [
            "ka.wav=- か,",
            "ka.wav=- ka,",
            "ka.wav=a か,",
            "ka.wav=a ka,",
            "ka.wav=n か,",
            "ka.wav=n ka,",
            "shi.wav=a し,",
            "shi.wav=a shi,",
        ] {
            assert!(text.contains(expected), "missing '{}' in:\n{}", expected, text);
        }
        assert!(!text.contains("カ"), "{}", text);
        assert!(!text.contains("a k a"), "{}", text);

        let s = generate_as(&with_naming("romaji_hiragana_katakana"), OtoType::Vcv).unwrap();
        let text = fs::read_to_string(&s.oto_path).unwrap();
        for expected in [
            "ka.wav=- か,",
            "ka.wav=- カ,",
            "ka.wav=- ka,",
            "ka.wav=a か,",
            "ka.wav=a カ,",
            "ka.wav=a ka,",
            "ka.wav=n か,",
            "ka.wav=n カ,",
            "ka.wav=n ka,",
            "shi.wav=a シ,",
            "shi.wav=a shi,",
            "a.wav=- あ,",
            "a.wav=- ア,",
            "a.wav=- a,",
        ] {
            assert!(text.contains(expected), "missing '{}' in:\n{}", expected, text);
        }
        assert!(!text.contains("a k a"), "{}", text);

        // CVVC: defaults follow the chosen naming, with phoneme boundaries.
        let s = generate_as(&with_naming("romaji"), OtoType::Cvvc).unwrap();
        let text = fs::read_to_string(&s.oto_path).unwrap();
        for expected in [
            "ka.wav=ka,",
            "ka.wav=k a,",
            "ka.wav=- k,",
            "shi.wav=shi,",
            "shi.wav=sh i,",
            "shi.wav=- sh,",
            "a.wav=a,",
            "a.wav=a -,",
        ] {
            assert!(text.contains(expected), "missing '{}' in:\n{}", expected, text);
        }
        assert!(!text.contains("か"), "{}", text);

        let s = generate_as(&with_naming("hiragana"), OtoType::Cvvc).unwrap();
        let text = fs::read_to_string(&s.oto_path).unwrap();
        for expected in [
            "ka.wav=か,",
            "ka.wav=k a,",
            "ka.wav=- k,",
            "shi.wav=し,",
            "shi.wav=sh i,",
            "a.wav=あ,",
            "a.wav=a,",
            "a.wav=a -,",
        ] {
            assert!(text.contains(expected), "missing '{}' in:\n{}", expected, text);
        }
        assert!(!text.contains("カ"), "{}", text);

        let s = generate_as(&with_naming("katakana"), OtoType::Cvvc).unwrap();
        let text = fs::read_to_string(&s.oto_path).unwrap();
        for expected in [
            "ka.wav=カ,",
            "ka.wav=k a,",
            "ka.wav=- k,",
            "shi.wav=シ,",
            "shi.wav=sh i,",
            "a.wav=ア,",
            "a.wav=a,",
            "a.wav=a -,",
        ] {
            assert!(text.contains(expected), "missing '{}' in:\n{}", expected, text);
        }
        assert!(!text.contains("か"), "{}", text);
        assert!(!text.contains("あ"), "{}", text);

        let s = generate_as(&with_naming("romaji_hiragana"), OtoType::Cvvc).unwrap();
        let text = fs::read_to_string(&s.oto_path).unwrap();
        for expected in [
            "ka.wav=か,",
            "ka.wav=ka,",
            "ka.wav=k a,",
            "ka.wav=- k,",
            "shi.wav=し,",
            "shi.wav=shi,",
            "shi.wav=sh i,",
            "a.wav=あ,",
            "a.wav=a,",
            "a.wav=a -,",
        ] {
            assert!(text.contains(expected), "missing '{}' in:\n{}", expected, text);
        }
        assert!(!text.contains("カ"), "{}", text);
        assert!(!text.contains("ア"), "{}", text);

        let s = generate_as(&with_naming("romaji_hiragana_katakana"), OtoType::Cvvc).unwrap();
        let text = fs::read_to_string(&s.oto_path).unwrap();
        for expected in [
            "ka.wav=か,",
            "ka.wav=カ,",
            "ka.wav=ka,",
            "ka.wav=k a,",
            "ka.wav=- k,",
            "shi.wav=し,",
            "shi.wav=シ,",
            "shi.wav=shi,",
            "shi.wav=sh i,",
            "a.wav=あ,",
            "a.wav=ア,",
            "a.wav=a,",
            "a.wav=a -,",
        ] {
            assert!(text.contains(expected), "missing '{}' in:\n{}", expected, text);
        }

        // After a Katakana run, auto detection suggests Katakana again.
        let _ = generate_as(&with_naming("katakana"), OtoType::Cvvc).unwrap();
        let auto = Options::new_test(root.clone());
        assert_eq!(detect_bank_naming(&auto), Naming::Katakana);
        let s = generate_as(&auto, OtoType::Cv).unwrap();
        assert_eq!(s.naming, "Katakana");
        let text = fs::read_to_string(&s.oto_path).unwrap();
        assert_eq!(oto_aliases_for(&text, "ka.wav"), vec!["カ"]);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn kunrei_naming_option_and_hepburn_default() {
        let root = std::env::temp_dir().join("moresampler_rs_otogen_kunrei_test");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let samples = synthetic_tone(0.3, 220.0, 0.05);
        for name in ["ka.wav", "si.wav", "ti.wav", "tu.wav", "hu.wav"] {
            crate::audio::write_wav(&root.join(name), &samples, 44100, 16).unwrap();
        }
        fs::write(root.join("index.csv"), "ka.wav,か\nsi.wav,し\nti.wav,ち\ntu.wav,つ\nhu.wav,ふ\n").unwrap();

        // Explicit --format kunrei converts kana aliases to Kunrei spelling.
        let mut kunrei = Options::new_test(root.clone());
        kunrei.format = "kunrei".to_string();
        let s = generate_as(&kunrei, OtoType::Cv).unwrap();
        assert_eq!(s.naming, "Kunrei Romaji");
        let text = fs::read_to_string(&s.oto_path).unwrap();
        assert_eq!(oto_aliases_for(&text, "ka.wav"), vec!["ka"]);
        assert_eq!(oto_aliases_for(&text, "si.wav"), vec!["si"]);
        assert_eq!(oto_aliases_for(&text, "ti.wav"), vec!["ti"]);
        assert_eq!(oto_aliases_for(&text, "tu.wav"), vec!["tu"]);
        assert_eq!(oto_aliases_for(&text, "hu.wav"), vec!["hu"]);

        let s = generate_as(&kunrei, OtoType::Vcv).unwrap();
        let text = fs::read_to_string(&s.oto_path).unwrap();
        for expected in ["si.wav=a si,", "ti.wav=a ti,", "tu.wav=a tu,", "hu.wav=a hu,"] {
            assert!(text.contains(expected), "missing '{}' in:\n{}", expected, text);
        }
        let s = generate_as(&kunrei, OtoType::Cvvc).unwrap();
        let text = fs::read_to_string(&s.oto_path).unwrap();
        for expected in ["si.wav=si,", "si.wav=s i,", "si.wav=- s,", "ti.wav=t i,", "tu.wav=t u,", "hu.wav=h u,"] {
            assert!(text.contains(expected), "missing '{}' in:\n{}", expected, text);
        }
        assert!(!text.contains("sh i"), "{}", text);

        // Romaji naming uses Hepburn even when existing oto.ini has Kunrei tokens
        // (no automatic Kunrei bank detection).
        fs::write(root.join("oto.ini"), "si.wav=a si,0,100,300,80,40\nti.wav=a ti,0,100,300,80,40\n").unwrap();
        let mut romaji = Options::new_test(root.clone());
        romaji.format = "romaji".to_string();
        let s = generate_as(&romaji, OtoType::Cv).unwrap();
        assert_eq!(s.naming, "Romaji");
        let text = fs::read_to_string(&s.oto_path).unwrap();
        assert_eq!(oto_aliases_for(&text, "si.wav"), vec!["shi"]);
        assert_eq!(oto_aliases_for(&text, "ti.wav"), vec!["chi"]);

        let mut combo = Options::new_test(root.clone());
        combo.format = "romaji_hiragana_katakana".to_string();
        let s = generate_as(&combo, OtoType::Cv).unwrap();
        assert_eq!(s.naming, "Romaji + Hiragana + Katakana");
        let text = fs::read_to_string(&s.oto_path).unwrap();
        assert_eq!(oto_aliases_for(&text, "si.wav"), vec!["shi", "し", "シ"]);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn extended_rows_and_ambiguous_romaji_resolve_to_extended_kana() {
        let root = std::env::temp_dir().join("moresampler_rs_otogen_extended_test");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let samples = synthetic_tone(0.3, 220.0, 0.05);
        for name in ["ti.wav", "di.wav", "すぁ.wav", "chi.wav", "shi.wav", "うぁ.wav", "つょ.wav"] {
            crate::audio::write_wav(&root.join(name), &samples, 44100, 16).unwrap();
        }

        let mut opts = Options::new_test(root.clone());
        opts.format = "romaji_hiragana_katakana".to_string();
        opts.vcv_alias = Some(5);
        let s = generate_as(&opts, OtoType::Cv).unwrap();
        let text = fs::read_to_string(&s.oto_path).unwrap();
        assert_eq!(oto_aliases_for(&text, "ti.wav"), vec!["ti", "てぃ", "ティ"]);
        assert_eq!(oto_aliases_for(&text, "di.wav"), vec!["di", "でぃ", "ディ"]);
        assert_eq!(oto_aliases_for(&text, "すぁ.wav"), vec!["swa", "すぁ", "スァ"]);
        assert_eq!(oto_aliases_for(&text, "chi.wav"), vec!["chi", "ち", "チ"]);
        assert_eq!(oto_aliases_for(&text, "shi.wav"), vec!["shi", "し", "シ"]);
        assert_eq!(oto_aliases_for(&text, "うぁ.wav"), vec!["wha", "うぁ", "ウァ"]);
        assert_eq!(oto_aliases_for(&text, "つょ.wav"), vec!["tsyo", "つょ", "ツョ"]);

        // Extended-row recordings expand into full VCV contexts too.
        let s = generate_as(&opts, OtoType::Vcv).unwrap();
        let text = fs::read_to_string(&s.oto_path).unwrap();
        for expected in [
            "ti.wav=- ti,",
            "ti.wav=a てぃ,",
            "ti.wav=a ti,",
            "di.wav=n でぃ,",
            "すぁ.wav=- swa,",
            "すぁ.wav=a すぁ,",
        ] {
            assert!(text.contains(expected), "missing '{}' in:\n{}", expected, text);
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn breath_aliases_follow_bank_conventions() {
        let root = std::env::temp_dir().join("moresampler_rs_otogen_breath_test");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let samples = synthetic_tone(0.3, 220.0, 0.05);
        for name in ["_息1.wav", "あ息.wav", "br1.wav", "br aa.wav", "吸う.wav", "ka.wav"] {
            crate::audio::write_wav(&root.join(name), &samples, 44100, 16).unwrap();
        }

        let mut opts = Options::new_test(root.clone());
        opts.format = "romaji_hiragana_katakana".to_string();
        for kind in [OtoType::Cv, OtoType::Vcv, OtoType::Cvvc] {
            let s = generate_as(&opts, kind).unwrap();
            let text = fs::read_to_string(&s.oto_path).unwrap();
            assert_eq!(oto_aliases_for(&text, "_息1.wav"), vec!["息1"], "{}", text);
            assert_eq!(
                oto_aliases_for(&text, "あ息.wav"),
                vec!["a息", "あ息", "ア息"],
                "{}",
                text
            );
            assert_eq!(oto_aliases_for(&text, "br1.wav"), vec!["br1"], "{}", text);
            assert_eq!(oto_aliases_for(&text, "br aa.wav"), vec!["br aa"], "{}", text);
            assert_eq!(oto_aliases_for(&text, "吸う.wav"), vec!["吸う"], "{}", text);
            // Breath recordings are never expanded into VCV contexts.
            assert!(!text.contains("a 息1"), "{}", text);
            assert!(!text.contains("a 息"), "{}", text);
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn hyphen_mora_sequence_renders_cv_vcv_cvvc() {
        let root = std::env::temp_dir().join("moresampler_rs_otogen_hyphen_seq_test");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        // Build a synthetic 8-syllable recording with subtle RMS dips between
        // syllables (600 ms each, 4.8 s total).
        let fs_rate = 44100u32;
        let mut samples = Vec::new();
        for i in 0..8 {
            let freq = 220.0 + (i as f32) * 15.0;
            let n = (fs_rate as f32 * 0.56) as usize;
            for j in 0..n {
                let t = j as f32 / fs_rate as f32;
                let env = (std::f32::consts::PI * (t / 0.56)).sin().max(0.0);
                samples.push(0.3 * env * (2.0 * std::f32::consts::PI * freq * t).sin());
            }
            samples.extend(std::iter::repeat_n(0.0f32, (fs_rate as f32 * 0.04) as usize));
        }
        let wav_name = "ka-ki-ku-ke-ko-ka-N-ka.wav";
        crate::audio::write_wav(&root.join(wav_name), &samples, fs_rate, 16).unwrap();

        // CV mode splits into 8 moras with strictly increasing offsets.
        let opts = Options::new_test(root.clone());
        let s = generate_as(&opts, OtoType::Cv).unwrap();
        let text = fs::read_to_string(&s.oto_path).unwrap();
        let cv_aliases = oto_aliases_for(&text, wav_name);
        assert_eq!(cv_aliases.len(), 8, "{}", text);
        assert_eq!(cv_aliases[0], "ka");
        assert_eq!(cv_aliases[1], "ki");
        assert_eq!(cv_aliases[6], "n");
        let offsets: Vec<u32> = text
            .lines()
            .filter_map(|l| l.split_once('='))
            .map(|(_, r)| r.split(',').nth(1).unwrap().parse::<u32>().unwrap())
            .collect();
        for w in offsets.windows(2) {
            assert!(w[0] < w[1], "offsets should increase: {:?}", offsets);
        }

        // VCV mode produces sequential VCV transitions including `a n` and `n ka`.
        let mut opts = Options::new_test(root.clone());
        opts.format = "romaji".to_string();
        let s = generate_as(&opts, OtoType::Vcv).unwrap();
        let text = fs::read_to_string(&s.oto_path).unwrap();
        let vcv_aliases = oto_aliases_for(&text, wav_name);
        for expected in ["- ka", "a ki", "i ku", "u ke", "e ko", "o ka", "a n", "n ka"] {
            assert!(
                vcv_aliases.contains(&expected.to_string()),
                "missing VCV '{}' in {:?}\n{}",
                expected,
                vcv_aliases,
                text
            );
        }

        // CVVC mode (hiragana + exclude) matches the standard Japanese CVVC sequence.
        let mut opts = Options::new_test(root.clone());
        opts.format = "hiragana".to_string();
        opts.exclude = true;
        let s = generate_as(&opts, OtoType::Cvvc).unwrap();
        let text = fs::read_to_string(&s.oto_path).unwrap();
        let cvvc_aliases = oto_aliases_for(&text, wav_name);
        for expected in [
            "- k", "か", "a k", "き", "i k", "く", "u k", "け", "e k", "こ", "o k", "a n", "ん",
            "n k", "a -",
        ] {
            assert!(
                cvvc_aliases.contains(&expected.to_string()),
                "missing CVVC '{}' in {:?}\n{}",
                expected,
                cvvc_aliases,
                text
            );
        }
        // Repeated moras in one continuous recording must produce one entry
        // per occurrence (duplicate aliases are valid in oto.ini).
        assert_eq!(cvvc_aliases.len(), 17, "{:?}\n{}", cvvc_aliases, text);
        assert_eq!(cvvc_aliases.iter().filter(|a| *a == "か").count(), 3);
        assert_eq!(cvvc_aliases.iter().filter(|a| *a == "ん").count(), 1);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn effort_options_parse_and_default() {
        let tmp = std::env::temp_dir().join("moresampler_rs_otogen_effort_opt_test");
        let _ = fs::create_dir_all(&tmp);
        let dir = tmp.to_str().unwrap();

        // CLI default is `default` effort with corpus learning enabled.
        let p = parse_options(&osv(&[dir])).unwrap();
        match p {
            Parsed::Run(o) => {
                assert_eq!(o.effort, Effort::Default);
                assert!(o.use_corpus);
                assert!(o.corpus_dir.is_none());
            }
            _ => panic!("expected Run"),
        }
        for (args, want) in [
            (vec![dir, "--effort", "low"], Effort::Low),
            (vec![dir, "--effort", "HIGH"], Effort::High),
            (vec![dir, "--effort=default"], Effort::Default),
        ] {
            match parse_options(&osv(&args)).unwrap() {
                Parsed::Run(o) => assert_eq!(o.effort, want),
                _ => panic!("expected Run"),
            }
        }
        assert!(parse_options(&osv(&[dir, "--effort", "ultra"])).is_err());
        let corpus = tmp.join("corpus");
        match parse_options(&osv(&[dir, "--corpus", corpus.to_str().unwrap(), "--no-corpus"])).unwrap() {
            Parsed::Run(o) => {
                assert_eq!(o.corpus_dir.as_deref(), Some(corpus.as_path()));
                assert!(!o.use_corpus);
            }
            _ => panic!("expected Run"),
        }
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn effort_levels_run_expected_passes_and_improve_monotonically() {
        let root = std::env::temp_dir().join("moresampler_rs_otogen_effort_gen_test");
        let corpus = root.join("corpus");
        let bank = root.join("bank");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&corpus).unwrap();
        fs::create_dir_all(&bank).unwrap();

        // Two distinct corpus banks (Japanese-style CV rows) with margin 60 and
        // overlap ratio 0.5; dedupe must keep both equally weighted.
        let moras = ["か", "き", "く", "け", "こ", "さ", "し", "す", "せ", "そ"];
        for (name, con) in [("BankA", 140), ("BankB", 160)] {
            let mut lines = String::new();
            for a in moras {
                lines.push_str(&format!("{}.wav={},0,{},100,60,30\n", a, a, con));
            }
            let d = corpus.join(name);
            fs::create_dir_all(&d).unwrap();
            fs::write(d.join("oto.ini"), lines).unwrap();
        }

        // Small synthetic bank: two CV recordings, a vowel-only recording and
        // one hyphen sequence (exercises the sequence scorer too).
        let tone = synthetic_tone(0.3, 220.0, 0.06);
        crate::audio::write_wav(&bank.join("ka.wav"), &tone, 44100, 16).unwrap();
        crate::audio::write_wav(&bank.join("ki.wav"), &tone, 44100, 16).unwrap();
        crate::audio::write_wav(&bank.join("a.wav"), &tone, 44100, 16).unwrap();
        let mut seq = synthetic_tone(0.18, 220.0, 0.0);
        seq.extend(synthetic_tone(0.18, 247.0, 0.0));
        crate::audio::write_wav(&bank.join("ka-ki.wav"), &seq, 44100, 16).unwrap();

        let make_opts = |effort: Effort| {
            let mut o = Options::new(bank.clone());
            o.explicit_type = Some(OtoType::Cvvc);
            o.format = "auto".to_string();
            o.corpus_dir = Some(corpus.clone());
            o.effort = effort;
            o
        };

        let low = generate_as(&make_opts(Effort::Low), OtoType::Cvvc).unwrap();
        assert_eq!(low.passes, 1);
        assert_eq!(low.selected_pass, 1);
        assert!(low.quality.is_none() && low.base_quality.is_none());
        assert!(!low.corpus_used);
        assert_eq!(low.corpus_banks, 0);
        assert!(low.learning.contains("low effort"));
        let low_text = fs::read_to_string(&low.oto_path).unwrap();

        let def = generate_as(&make_opts(Effort::Default), OtoType::Cvvc).unwrap();
        assert_eq!(def.passes, 3);
        assert!((1..=3).contains(&def.selected_pass));
        assert!(def.corpus_used);
        assert_eq!(def.corpus_banks, 2);
        assert_eq!(def.corpus_entries, 20);
        assert!(def.learning.contains("read-only"));
        let dq = def.quality.expect("default quality");
        let db = def.base_quality.expect("default base quality");
        assert!(dq <= db + 1e-9, "default {:?} vs base {:?}", dq, db);
        let def_text = fs::read_to_string(&def.oto_path).unwrap();
        assert_ne!(def_text, low_text, "default should refine at least some entries");

        let high = generate_as(&make_opts(Effort::High), OtoType::Cvvc).unwrap();
        assert_eq!(high.passes, 7);
        assert!((1..=7).contains(&high.selected_pass));
        let hq = high.quality.expect("high quality");
        let hb = high.base_quality.expect("high base quality");
        assert!(hq <= dq + 1e-9, "high {:?} should not exceed default {:?}", hq, dq);
        assert!(
            (hb - db).abs() < 1e-6,
            "base quality must be effort-independent: {} vs {}",
            hb,
            db
        );
        assert_eq!(high.corpus_banks, 2);

        // With corpus learning disabled, default still runs 3 passes and stays
        // audio-only (base/refined candidates only).
        let mut nc = make_opts(Effort::Default);
        nc.use_corpus = false;
        let nocorpus = generate_as(&nc, OtoType::Cvvc).unwrap();
        assert_eq!(nocorpus.passes, 3);
        assert!(!nocorpus.corpus_used);
        assert!(nocorpus.learning.contains("--no-corpus"));
        assert!(nocorpus.quality.unwrap() <= nocorpus.base_quality.unwrap() + 1e-9);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn encoding_option_parses_aliases_and_rejects_unknown() {
        let tmp = std::env::temp_dir().join("moresampler_rs_otogen_enc_opt_test");
        let _ = fs::create_dir_all(&tmp);
        let dir = tmp.to_str().unwrap();
        for (val, want) in [
            ("auto", EncodingMode::Auto),
            ("utf-8", EncodingMode::Utf8),
            ("UTF8", EncodingMode::Utf8),
            ("1", EncodingMode::Utf8),
            ("shift_jis", EncodingMode::ShiftJis),
            ("Shift-JIS", EncodingMode::ShiftJis),
            ("sjis", EncodingMode::ShiftJis),
            ("cp932", EncodingMode::ShiftJis),
            ("2", EncodingMode::ShiftJis),
            ("3", EncodingMode::Auto),
        ] {
            match parse_options(&osv(&[dir, "--encoding", val])).unwrap() {
                Parsed::Run(o) => {
                    assert_eq!(o.encoding, want, "encoding {}", val);
                    assert!(o.explicit_encoding, "explicit flag for {}", val);
                }
                _ => panic!("expected Run"),
            }
        }
        // Default is auto but not explicit (so the interactive prompt asks).
        match parse_options(&osv(&[dir])).unwrap() {
            Parsed::Run(o) => {
                assert_eq!(o.encoding, EncodingMode::Auto);
                assert!(!o.explicit_encoding);
            }
            _ => panic!("expected Run"),
        }
        assert!(parse_options(&osv(&[dir, "--encoding", "latin1"])).is_err());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn encoding_modes_auto_detection_and_write_behavior() {
        let root = std::env::temp_dir().join("moresampler_rs_otogen_encoding_test");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let tone = synthetic_tone(0.25, 220.0, 0.03);

        // --- ASCII bank with a kana alias: Auto falls back to UTF-8. ---
        let bank = root.join("ascii");
        fs::create_dir_all(&bank).unwrap();
        crate::audio::write_wav(&bank.join("ka.wav"), &tone, 44100, 16).unwrap();
        let mk = |mode: EncodingMode| {
            let mut o = Options::new_test(bank.clone());
            o.format = "hiragana".to_string();
            o.encoding = mode;
            o.explicit_encoding = mode != EncodingMode::Auto;
            o
        };
        let s = generate_as(&mk(EncodingMode::Auto), OtoType::Cv).unwrap();
        assert_eq!(s.encoding, "UTF-8");
        assert!(
            s.encoding_source.contains("default UTF-8"),
            "{}",
            s.encoding_source
        );
        let utf8_text = fs::read_to_string(&s.oto_path).unwrap();
        assert!(utf8_text.contains("ka.wav=か,"), "{}", utf8_text);

        // Explicit Shift_JIS writes CP932 bytes, keeps a raw backup, and a
        // later Auto run detects and preserves the existing Shift_JIS file.
        let s = generate_as(&mk(EncodingMode::ShiftJis), OtoType::Cv).unwrap();
        assert_eq!(s.encoding, "Shift_JIS");
        let sjis_bytes = fs::read(&s.oto_path).unwrap();
        assert!(std::str::from_utf8(&sjis_bytes).is_err());
        assert_eq!(crate::cp932::decode_strict(&sjis_bytes).unwrap(), utf8_text);
        assert_eq!(
            fs::read(bank.join("oto.ini.bak")).unwrap(),
            utf8_text.as_bytes()
        );
        let s_auto = generate_as(&mk(EncodingMode::Auto), OtoType::Cv).unwrap();
        assert_eq!(s_auto.encoding, "Shift_JIS");
        assert!(
            s_auto
                .encoding_source
                .contains("existing oto.ini is Shift_JIS"),
            "{}",
            s_auto.encoding_source
        );
        assert_eq!(fs::read(&s_auto.oto_path).unwrap(), sjis_bytes);

        // character.yaml text_file_encoding is used when no existing oto.ini
        // gives a signal (an ASCII-only existing oto.ini also counts as none).
        fs::remove_file(bank.join("oto.ini")).unwrap();
        fs::remove_file(bank.join("oto.ini.bak")).unwrap();
        fs::write(bank.join("oto.ini"), "ka.wav=ka,0,100,300,50,25\n").unwrap();
        fs::write(
            bank.join("character.yaml"),
            "singer_type: utau\ntext_file_encoding: shift_jis\n",
        )
        .unwrap();
        let s = generate_as(&mk(EncodingMode::Auto), OtoType::Cv).unwrap();
        assert_eq!(s.encoding, "Shift_JIS");
        assert!(
            s.encoding_source
                .contains("character.yaml text_file_encoding = shift_jis"),
            "{}",
            s.encoding_source
        );
        // Explicit UTF-8 overrides the YAML hint.
        let s = generate_as(&mk(EncodingMode::Utf8), OtoType::Cv).unwrap();
        assert_eq!(s.encoding, "UTF-8");
        assert!(fs::read_to_string(&s.oto_path)
            .unwrap()
            .contains("ka.wav=か,"));
        fs::write(
            bank.join("character.yaml"),
            "text_file_encoding: \"utf-8\"\n",
        )
        .unwrap();
        // The previous explicit UTF-8 write left a UTF-8 `oto.ini`; Auto
        // prefers the existing file over `character.yaml`. Reset it to an
        // ASCII-only file (valid in both encodings) so the YAML hint is used.
        fs::write(bank.join("oto.ini"), "ka.wav=ka,0,100,300,50,25\n").unwrap();
        let s = generate_as(&mk(EncodingMode::Auto), OtoType::Cv).unwrap();
        assert_eq!(s.encoding, "UTF-8");
        assert!(
            s.encoding_source
                .contains("character.yaml text_file_encoding = utf-8"),
            "{}",
            s.encoding_source
        );
        // Once a UTF-8 `oto.ini` exists, Auto keeps UTF-8 even if YAML later
        // says Shift_JIS.
        fs::write(
            bank.join("character.yaml"),
            "text_file_encoding: shift_jis\n",
        )
        .unwrap();
        let s = generate_as(&mk(EncodingMode::Auto), OtoType::Cv).unwrap();
        assert_eq!(s.encoding, "UTF-8");
        assert!(
            s.encoding_source
                .contains("existing oto.ini is UTF-8"),
            "{}",
            s.encoding_source
        );

        // --- Japanese filename with no oto.ini/YAML -> Auto picks Shift_JIS. ---
        let jp = root.join("jp");
        fs::create_dir_all(&jp).unwrap();
        let mut seq = Vec::new();
        for i in 0..5 {
            seq.extend(synthetic_tone(0.18, 220.0 + i as f32 * 15.0, 0.01));
        }
        crate::audio::write_wav(&jp.join("_かきくけこ.wav"), &seq, 44100, 16).unwrap();
        let mut jo = Options::new_test(jp.clone());
        jo.format = "hiragana".to_string();
        jo.encoding = EncodingMode::Auto;
        jo.explicit_encoding = false;
        let s = generate_as(&jo, OtoType::Cv).unwrap();
        assert_eq!(s.encoding, "Shift_JIS");
        assert!(
            s.encoding_source
                .contains("dominant filename script is Japanese"),
            "{}",
            s.encoding_source
        );
        let bytes = fs::read(&s.oto_path).unwrap();
        assert!(std::str::from_utf8(&bytes).is_err());
        let text = crate::cp932::decode_strict(&bytes).unwrap();
        assert_eq!(
            oto_aliases_for(&text, "_かきくけこ.wav"),
            vec!["か", "き", "く", "け", "こ"]
        );

        // --- Non-Japanese (Korean) filename -> Auto picks UTF-8. ---
        let kr = root.join("kr");
        fs::create_dir_all(&kr).unwrap();
        crate::audio::write_wav(&kr.join("가.wav"), &tone, 44100, 16).unwrap();
        let mut ko = Options::new_test(kr.clone());
        ko.encoding = EncodingMode::Auto;
        ko.explicit_encoding = false;
        let s = generate_as(&ko, OtoType::Cv).unwrap();
        assert_eq!(s.encoding, "UTF-8");
        assert!(
            s.encoding_source.contains("not predominantly Japanese"),
            "{}",
            s.encoding_source
        );
        let text = fs::read_to_string(&s.oto_path).unwrap();
        assert!(text.contains("가.wav=가,"), "{}", text);

        // --- Explicit Shift_JIS fails cleanly on unencodable text; Auto
        // falls back to UTF-8 and says so. ---
        let un = root.join("unencodable");
        fs::create_dir_all(&un).unwrap();
        crate::audio::write_wav(&un.join("ka.wav"), &tone, 44100, 16).unwrap();
        fs::write(un.join("index.csv"), "ka.wav,가\n").unwrap();
        fs::write(
            un.join("character.yaml"),
            "text_file_encoding: shift_jis\n",
        )
        .unwrap();
        let mut uo = Options::new_test(un.clone());
        uo.format = "romaji".to_string();
        uo.encoding = EncodingMode::ShiftJis;
        uo.explicit_encoding = true;
        let err = generate_as(&uo, OtoType::Cv).unwrap_err();
        assert!(
            err.contains("Shift_JIS") && err.contains("not representable"),
            "{}",
            err
        );
        assert!(
            !un.join("oto.ini").exists(),
            "oto.ini must not be written on encoding error"
        );
        uo.encoding = EncodingMode::Auto;
        uo.explicit_encoding = false;
        let s = generate_as(&uo, OtoType::Cv).unwrap();
        assert_eq!(s.encoding, "UTF-8");
        assert!(
            s.encoding_source.contains("fell back to UTF-8"),
            "{}",
            s.encoding_source
        );
        assert!(fs::read_to_string(&s.oto_path)
            .unwrap()
            .contains("ka.wav=가,"));

        let _ = fs::remove_dir_all(&root);
    }

    fn kana_seq_tone(count: usize) -> Vec<f32> {
        let mut samples = Vec::new();
        for i in 0..count {
            samples.extend(synthetic_tone(0.20, 200.0 + i as f32 * 18.0, 0.015));
        }
        samples
    }

    #[test]
    fn kana_sequence_names_split_automatically() {
        let root = std::env::temp_dir().join("moresampler_rs_otogen_kana_seq_test");
        let _ = fs::remove_dir_all(&root);
        let tone = synthetic_tone(0.25, 220.0, 0.03);

        // `かきくけこ.wav` (CV, auto naming detects Hiragana).
        let a = root.join("a");
        fs::create_dir_all(&a).unwrap();
        crate::audio::write_wav(&a.join("かきくけこ.wav"), &kana_seq_tone(5), 44100, 16).unwrap();
        let opts = Options::new_test(a.clone());
        let (k, reason) = detect_bank_type(&opts);
        assert_eq!(k, OtoType::Vcv, "{}", reason);
        assert!(reason.contains("multi-mora"), "{}", reason);
        let s = generate_as(&opts, OtoType::Cv).unwrap();
        let text = fs::read_to_string(&s.oto_path).unwrap();
        assert_eq!(
            oto_aliases_for(&text, "かきくけこ.wav"),
            vec!["か", "き", "く", "け", "こ"]
        );

        // `_かきくけこ.wav` splits the same way; VCV aliases cover every mora.
        let b = root.join("b");
        fs::create_dir_all(&b).unwrap();
        crate::audio::write_wav(&b.join("_かきくけこ.wav"), &kana_seq_tone(5), 44100, 16).unwrap();
        let mut ob = Options::new_test(b.clone());
        ob.format = "romaji".to_string();
        let (k, reason) = detect_bank_type(&ob);
        assert_eq!(k, OtoType::Vcv, "{}", reason);
        let s = generate_as(&ob, OtoType::Vcv).unwrap();
        let text = fs::read_to_string(&s.oto_path).unwrap();
        let aliases = oto_aliases_for(&text, "_かきくけこ.wav");
        for expected in ["- ka", "a ki", "i ku", "u ke", "e ko", "o -"] {
            assert!(
                aliases.contains(&expected.to_string()),
                "missing '{}' in {:?}\n{}",
                expected,
                aliases,
                text
            );
        }
        assert!(!aliases.iter().any(|a| a.contains('_')), "{:?}", aliases);

        // Yoon / extended moras stay one mora: きゃきゅきょ = 3 moras.
        let c = root.join("c");
        fs::create_dir_all(&c).unwrap();
        crate::audio::write_wav(&c.join("きゃきゅきょ.wav"), &kana_seq_tone(3), 44100, 16).unwrap();
        let mut oc = Options::new_test(c.clone());
        oc.format = "romaji".to_string();
        let s = generate_as(&oc, OtoType::Cv).unwrap();
        let text = fs::read_to_string(&s.oto_path).unwrap();
        assert_eq!(
            oto_aliases_for(&text, "きゃきゅきょ.wav"),
            vec!["kya", "kyu", "kyo"]
        );

        // A single mora with a leading `_` stays a dedicated VCV entry.
        let d = root.join("d");
        fs::create_dir_all(&d).unwrap();
        crate::audio::write_wav(&d.join("_か.wav"), &tone, 44100, 16).unwrap();
        let mut od = Options::new_test(d.clone());
        od.format = "hiragana".to_string();
        let s = generate_as(&od, OtoType::Vcv).unwrap();
        assert_eq!(s.entries, 1);
        let text = fs::read_to_string(&s.oto_path).unwrap();
        assert_eq!(oto_aliases_for(&text, "_か.wav"), vec!["- か"]);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn cv_english_bank_detects_and_renders_arpabet_aliases() {
        let root = std::env::temp_dir().join("moresampler_rs_otogen_cven_test");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        // Synthesize recordings with amplitude parts: ("dur_ms@freq", amp).
        let fs_rate = 44100u32;
        let parts_tone = |parts: &[(&str, f64)]| -> Vec<f32> {
            let mut samples = Vec::new();
            let mut phase = 0.0f32;
            for &(spec, amp) in parts {
                let (dur_ms, freq) = match spec.split_once('@') {
                    Some((d, f)) => (d.parse::<f64>().unwrap(), f.parse::<f32>().unwrap()),
                    None => (spec.parse::<f64>().unwrap(), 220.0f32),
                };
                let n = (fs_rate as f64 * dur_ms / 1000.0).round() as usize;
                for _ in 0..n {
                    phase += 2.0 * std::f32::consts::PI * freq / fs_rate as f32;
                    samples.push(amp as f32 * phase.sin());
                }
            }
            samples
        };
        // C-V-C consonant take: burst, vowel body, burst, tail.
        let take = parts_tone(&[
            ("60@180", 0.35),
            ("300@220", 0.8),
            ("60@200", 0.5),
            ("120@220", 0.0),
        ]);
        // Extended take: first half, `sil` gap, iy-anchored second half.
        let mut ext = parts_tone(&[
            ("60@180", 0.35),
            ("280@220", 0.8),
            ("60@200", 0.5),
        ]);
        ext.extend(parts_tone(&[("220@220", 0.0)]));
        ext.extend(parts_tone(&[
            ("60@180", 0.35),
            ("280@330", 0.8),
            ("60@300", 0.5),
            ("120@330", 0.0),
        ]));
        let vowel = parts_tone(&[
            ("80@220", 0.0),
            ("500@220", 0.8),
            ("120@220", 0.0),
        ]);
        let diph = parts_tone(&[
            ("80@220", 0.0),
            ("250@220", 0.8),
            ("250@330", 0.6),
            ("120@330", 0.0),
        ]);
        // `aa-r` blend: vowel body then the r-colored tail.
        let blend_r = parts_tone(&[
            ("80@220", 0.0),
            ("350@220", 0.8),
            ("280@160", 0.55),
            ("120@160", 0.0),
        ]);
        let blend_n = parts_tone(&[
            ("80@220", 0.0),
            ("300@220", 0.8),
            ("250@220", 0.5),
            ("120@220", 0.0),
        ]);
        let breath = parts_tone(&[
            ("80@220", 0.0),
            ("260@700", 0.3),
            ("120@700", 0.0),
        ]);
        let nasal = parts_tone(&[
            ("80@220", 0.0),
            ("400@220", 0.6),
            ("120@220", 0.0),
        ]);

        crate::audio::write_wav(&root.join("b_ax_b.wav"), &take, fs_rate, 16).unwrap();
        crate::audio::write_wav(&root.join("b_ax_b_sil_b_iy_b.wav"), &ext, fs_rate, 16).unwrap();
        crate::audio::write_wav(&root.join("aa.wav"), &vowel, fs_rate, 16).unwrap();
        crate::audio::write_wav(&root.join("ay.wav"), &diph, fs_rate, 16).unwrap();
        crate::audio::write_wav(&root.join("aa_r.wav"), &blend_r, fs_rate, 16).unwrap();
        crate::audio::write_wav(&root.join("ae_n.wav"), &blend_n, fs_rate, 16).unwrap();
        crate::audio::write_wav(&root.join("br.wav"), &breath, fs_rate, 16).unwrap();
        crate::audio::write_wav(&root.join("n.wav"), &nasal, fs_rate, 16).unwrap();

        // Auto-detection recognizes the bank as C+V English.
        let opts = Options::new_test(root.clone());
        let (detected, reason) = detect_bank_type(&opts);
        assert_eq!(detected, OtoType::CvEnglish, "{}", reason);

        // A Japanese bank must not be detected as C+V English.
        let jp = std::env::temp_dir().join("moresampler_rs_otogen_cven_jp_test");
        let _ = fs::remove_dir_all(&jp);
        fs::create_dir_all(&jp).unwrap();
        let tone = synthetic_tone(0.3, 220.0, 0.05);
        for name in ["ka.wav", "ki.wav", "ku.wav", "ke.wav", "ko.wav", "shi.wav", "n.wav"] {
            crate::audio::write_wav(&jp.join(name), &tone, 44100, 16).unwrap();
        }
        let jo = Options::new_test(jp.clone());
        let (jd, _) = detect_bank_type(&jo);
        assert_ne!(jd, OtoType::CvEnglish);
        let _ = fs::remove_dir_all(&jp);

        // Render C+V English oto.ini.
        let s = generate_as(&opts, OtoType::CvEnglish).unwrap();
        assert_eq!(s.oto_type, OtoType::CvEnglish);
        assert_eq!(s.naming, "ARPAbet");
        assert_eq!(s.passes, 1);
        let text = fs::read_to_string(&s.oto_path).unwrap();

        // Every phonemizer lookup alias is present with the right shape.
        assert_eq!(
            oto_aliases_for(&text, "b_ax_b.wav"),
            vec!["- b", "b", "b -"],
            "{}",
            text
        );
        assert_eq!(
            oto_aliases_for(&text, "b_ax_b_sil_b_iy_b.wav"),
            // The plain take already owns `- b`/`b`/`b -`, so the extended
            // recording contributes only its second-half `by` aliases.
            vec!["- by", "by", "by -"],
            "{}",
            text
        );
        assert_eq!(
            oto_aliases_for(&text, "aa.wav"),
            vec!["- aa", "aa", "aa -"],
            "{}",
            text
        );
        assert_eq!(
            oto_aliases_for(&text, "ay.wav"),
            vec!["- ay", "ay", "ay-", "ay -"],
            "{}",
            text
        );
        assert_eq!(
            oto_aliases_for(&text, "aa_r.wav"),
            vec!["aa r", "- ar", "ar", "ar -", "ar-"],
            "{}",
            text
        );
        // `m`/`n`/`ng` blends add the compact `VC` alias family.
        assert_eq!(
            oto_aliases_for(&text, "ae_n.wav"),
            vec!["ae n", "- aen", "aen", "aen -", "aen-"],
            "{}",
            text
        );
        assert_eq!(oto_aliases_for(&text, "br.wav"), vec!["br"], "{}", text);
        // Continuous consonants also get the `_C` alias.
        assert_eq!(
            oto_aliases_for(&text, "n.wav"),
            vec!["- n", "n", "n -", "_n"],
            "{}",
            text
        );
        // No Japanese aliases are generated for an English bank.
        assert!(!text.contains('あ'), "{}", text);
        assert!(!text.contains("ka"), "{}", text);

        // A sparse bank (2 strong markers of 9 stems) is only detected as
        // C+V English when the folder name mentions `C+V`, `CPV` or English.
        let sparse_names = [
            "b_ax_b.wav",
            "aa.wav",
            "a.wav",
            "e.wav",
            "i.wav",
            "o.wav",
            "u.wav",
            "n.wav",
            "m.wav",
        ];
        let write_sparse = |dir: &Path| {
            fs::create_dir_all(dir).unwrap();
            for name in sparse_names {
                let samples = if name == "b_ax_b.wav" {
                    take.clone()
                } else {
                    vowel.clone()
                };
                crate::audio::write_wav(&dir.join(name), &samples, fs_rate, 16).unwrap();
            }
        };
        let hinted = std::env::temp_dir().join("moresampler_rs_otogen_cven C+V bank");
        let neutral = std::env::temp_dir().join("moresampler_rs_otogen_cven_neutral");
        let _ = fs::remove_dir_all(&hinted);
        let _ = fs::remove_dir_all(&neutral);
        write_sparse(&hinted);
        write_sparse(&neutral);
        let (hd, _) = detect_bank_type(&Options::new_test(hinted.clone()));
        assert_eq!(hd, OtoType::CvEnglish);
        let (nd, _) = detect_bank_type(&Options::new_test(neutral.clone()));
        assert_ne!(nd, OtoType::CvEnglish);
        let _ = fs::remove_dir_all(&hinted);
        let _ = fs::remove_dir_all(&neutral);

        // Timing sanity: fields parse and stay plausible.
        for line in text.lines() {
            let rest = line.split('=').nth(1).unwrap();
            let f: Vec<u64> = rest
                .split(',')
                .skip(1) // the alias field is not numeric
                .map(|v| v.parse().unwrap())
                .collect();
            assert_eq!(f.len(), 5, "{}", line);
            assert!(f[3] >= 1, "preutterance > 0: {}", line);
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn cv_english_is_independent_of_effort_and_corpus() {
        let root = std::env::temp_dir().join("moresampler_rs_otogen_cven_effort_test");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let fs_rate = 44100u32;
        let parts_tone = |parts: &[(&str, f64)]| -> Vec<f32> {
            let mut samples = Vec::new();
            let mut phase = 0.0f32;
            for &(spec, amp) in parts {
                let (dur_ms, freq) = match spec.split_once('@') {
                    Some((d, f)) => (d.parse::<f64>().unwrap(), f.parse::<f32>().unwrap()),
                    None => (spec.parse::<f64>().unwrap(), 220.0f32),
                };
                let n = (fs_rate as f64 * dur_ms / 1000.0).round() as usize;
                for _ in 0..n {
                    phase += 2.0 * std::f32::consts::PI * freq / fs_rate as f32;
                    samples.push(amp as f32 * phase.sin());
                }
            }
            samples
        };
        let take = parts_tone(&[
            ("60@180", 0.35),
            ("300@220", 0.8),
            ("60@200", 0.5),
            ("120@220", 0.0),
        ]);
        let mut ext = parts_tone(&[("60@180", 0.35), ("280@220", 0.8), ("60@200", 0.5)]);
        ext.extend(parts_tone(&[("220@220", 0.0)]));
        ext.extend(parts_tone(&[
            ("60@180", 0.35),
            ("280@330", 0.8),
            ("60@300", 0.5),
            ("120@330", 0.0),
        ]));
        let vowel = parts_tone(&[("80@220", 0.0), ("500@220", 0.8), ("120@220", 0.0)]);
        let diph = parts_tone(&[
            ("80@220", 0.0),
            ("250@220", 0.8),
            ("250@330", 0.6),
            ("120@330", 0.0),
        ]);
        let blend_r = parts_tone(&[
            ("80@220", 0.0),
            ("350@220", 0.8),
            ("280@160", 0.55),
            ("120@160", 0.0),
        ]);
        let blend_n = parts_tone(&[
            ("80@220", 0.0),
            ("300@220", 0.8),
            ("250@220", 0.5),
            ("120@220", 0.0),
        ]);
        let breath = parts_tone(&[("80@220", 0.0), ("260@700", 0.3), ("120@700", 0.0)]);
        for (name, samples) in [
            ("b_ax_b.wav", &take),
            ("b_ax_b_sil_b_iy_b.wav", &ext),
            ("aa.wav", &vowel),
            ("ay.wav", &diph),
            ("aa_r.wav", &blend_r),
            ("ae_n.wav", &blend_n),
            ("br.wav", &breath),
        ] {
            crate::audio::write_wav(&root.join(name), samples, fs_rate, 16).unwrap();
        }

        // C+V English timing is deterministic: every effort level and corpus
        // setting must produce byte-identical oto.ini (classic F0 analysis
        // always, one pass, no corpus priors).
        let cases = [
            (Effort::Low, false),
            (Effort::Default, false),
            (Effort::Default, true),
            (Effort::High, false),
            (Effort::High, true),
            (Effort::Custom(5), true),
        ];
        let mut baseline: Option<String> = None;
        for (effort, use_corpus) in cases {
            let mut o = Options::new_test(root.clone());
            o.effort = effort;
            o.use_corpus = use_corpus;
            // Point the corpus at a directory that does not exist: C+V must
            // never try to read it.
            o.corpus_dir = Some(root.join("no-such-corpus"));
            let s = generate_as(&o, OtoType::CvEnglish).unwrap();
            assert_eq!(s.passes, 1);
            assert_eq!(s.oto_type, OtoType::CvEnglish);
            let text = fs::read_to_string(&s.oto_path).unwrap();
            match &baseline {
                Some(b) => assert_eq!(
                    b, &text,
                    "C+V English output changed for effort {:?} (use_corpus={})",
                    effort, use_corpus
                ),
                None => baseline = Some(text),
            }
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn dry_run_and_report_preview_without_writes() {
        let root = std::env::temp_dir().join("moresampler_rs_otogen_dryrun_test");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        // Small CV bank: two voiced samples with leading silence.
        let mut tone = Vec::new();
        let mut phase = 0.0f32;
        for i in 0..(44100 / 2) {
            phase += 2.0 * std::f32::consts::PI * 220.0 / 44100.0;
            tone.push(if i < 2000 { 0.0 } else { 0.6 * phase.sin() });
        }
        crate::audio::write_wav(&root.join("ka.wav"), &tone, 44100, 16).unwrap();
        crate::audio::write_wav(&root.join("shi.wav"), &tone, 44100, 16).unwrap();
        fs::write(root.join("oto.ini"), "old.wav=old,0,1,2,3,4\n").unwrap();

        let report = root.join("report.json");
        let mut o = Options::new_test(root.clone());
        o.dry_run = true;
        o.report = Some(report.clone());
        let s = generate_as(&o, OtoType::Cv).unwrap();
        assert!(s.dry_run);
        assert_eq!(s.entries, 2);
        // Dry run: oto.ini untouched, no backup, no report... report written.
        assert_eq!(
            fs::read_to_string(root.join("oto.ini")).unwrap(),
            "old.wav=old,0,1,2,3,4\n",
            "dry run must not touch oto.ini"
        );
        assert!(!root.join("oto.ini.bak").exists(), "dry run must not back up");
        let j = fs::read_to_string(&report).unwrap();
        assert!(j.contains("\"tool\": \"moresampler-rs otogen\""), "{j}");
        assert!(j.contains("\"dry_run\": true"), "{j}");
        assert!(j.contains("\"type\": \"CV\""), "{j}");
        assert!(j.contains("\"alias\": \"ka\""), "{j}");
        assert!(j.contains("\"alias\": \"shi\""), "{j}");
        assert!(j.contains("\"file\": \"ka.wav\""), "{j}");
        // Every JSON entry carries the five timing numbers.
        assert_eq!(j.matches("\"preutterance\":").count(), 2, "{j}");
        // Trailing comma hygiene: the entry list must parse (no ",\n  ]").
        assert!(!j.contains("},\n  ]"), "{j}");

        // A real run with the same options writes oto.ini + backup and the
        // report gains the same entries.
        let mut o2 = Options::new_test(root.clone());
        o2.report = Some(report.clone());
        let s2 = generate_as(&o2, OtoType::Cv).unwrap();
        assert!(!s2.dry_run);
        assert!(s2.backup.is_some());
        let text = fs::read_to_string(root.join("oto.ini")).unwrap();
        assert!(text.contains("ka.wav=ka,"), "{text}");
        let j2 = fs::read_to_string(&report).unwrap();
        assert!(j2.contains("\"dry_run\": false"), "{j2}");

        // `--report -` goes to stdout: run through the exported helper.
        let mut o3 = Options::new_test(root.clone());
        o3.dry_run = true;
        o3.report = Some(PathBuf::from("-"));
        assert!(generate_as(&o3, OtoType::Cv).is_ok());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn spectral_flux_locates_the_onset_and_is_effort_independent() {
        let root = std::env::temp_dir().join("moresampler_rs_otogen_flux_test");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let fs_rate = 44100usize;
        let mut samples = Vec::new();
        let lead = fs_rate * 150 / 1000;
        let body = fs_rate * 250 / 1000;
        let tail = fs_rate * 100 / 1000;
        samples.resize(lead, 0.0f32);
        let mut phase = 0.0f32;
        for _ in 0..body {
            phase += 2.0 * std::f32::consts::PI * 220.0 / fs_rate as f32;
            samples.push(0.6 * phase.sin());
        }
        samples.resize(samples.len() + tail, 0.0f32);
        let path = root.join("aa.wav");
        crate::audio::write_wav(&path, &samples, fs_rate as u32, 16).unwrap();

        // The flux curve is identical for classic and improved YIN so C+V
        // timing stays byte-identical across effort levels.
        let classic = analyze_features(&path, true).unwrap();
        let improved = analyze_features(&path, false).unwrap();
        assert_eq!(classic.flux, improved.flux);
        assert_eq!(classic.flux_vowel_ms, improved.flux_vowel_ms);
        assert_eq!(classic.flux_onset_ms, improved.flux_onset_ms);

        let fv = classic.flux_vowel_ms.expect("flux vowel onset measured");
        assert!(
            (fv - 150.0).abs() < 25.0,
            "flux vowel onset {} ms, expected near 150 ms",
            fv
        );
        let fo = classic.flux_onset_ms.expect("flux rise measured");
        assert!(
            (fo - 150.0).abs() < 35.0,
            "flux onset {} ms, expected near 150 ms",
            fo
        );
        // Refined passes keep the YIN vowel-body onset as the primary anchor
        // (VCV/CVVC timing stability); the flux peak is a fallback for takes
        // without a YIN/energy onset.
        let refined = RenderParams::audio_refined(false);
        let base = RenderParams::base();
        assert_eq!(onset_anchor(&classic, &base), classic.voiced_start_ms);
        let chosen = onset_anchor(&classic, &refined).unwrap();
        let primary = classic
            .vowel_start_ms
            .or(classic.voiced_start_ms)
            .or(classic.energy_onset_ms)
            .unwrap();
        assert!((chosen - primary).abs() < 1e-9);
        // The scoring anchor follows the same order.
        assert!((scoring_anchor(&classic).unwrap() - primary).abs() < 1e-9);
        // With every YIN/energy onset suppressed, the flux peak takes over.
        let mut only_flux = classic.clone();
        only_flux.voiced_start_ms = None;
        only_flux.vowel_start_ms = None;
        only_flux.energy_onset_ms = None;
        assert!((onset_anchor(&only_flux, &refined).unwrap() - fv).abs() < 1e-9);
        // C+V/Arpasing helpers can still snap directly to the flux peak.
        assert!((flux_peak_near(&classic, primary, 35.0, 0.25).unwrap() - fv).abs() < 1e-9);
        // Spectral flux is silent-safe.
        let silent = vec![0.0f32; fs_rate / 4];
        let (flux, _) = spectral_flux(&silent, fs_rate as u32);
        assert!(flux.iter().all(|&v| v == 0.0));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn arpasing_bank_detects_renders_and_numbers_duplicates() {
        let root = std::env::temp_dir().join("moresampler_rs_otogen_arpasing_test");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let fs_rate = 44100usize;

        // Synthesize recordings on the reclist grid: each phoneme unit is
        // ~300 ms (200 voiced + 100 ms dip) so segmentation finds the dips.
        let unit = |freq: f32| -> Vec<f32> {
            let mut s = Vec::new();
            let mut phase = 0.0f32;
            for i in 0..(fs_rate * 300 / 1000) {
                phase += 2.0 * std::f32::consts::PI * freq / fs_rate as f32;
                s.push(if i < fs_rate * 200 / 1000 {
                    0.5 * phase.sin()
                } else {
                    0.0
                });
            }
            s
        };
        let stream = |freqs: &[f32]| -> Vec<f32> {
            let mut s = Vec::new();
            for (i, &f) in freqs.iter().enumerate() {
                s.extend(unit(if f > 0.0 { f } else { 200.0 + 17.0 * i as f32 }));
            }
            s
        };

        // Real reclist lines: a vowel chain, a word stream with a repeated
        // pair (`aa r` appears twice) and a two-token fry-style extra.
        crate::audio::write_wav(
            &root.join("aa_aa_iy_aa_er_aa.wav"),
            &stream(&[220.0, 220.0, 260.0, 220.0, 240.0, 220.0]),
            fs_rate as u32,
            16,
        )
        .unwrap();
        crate::audio::write_wav(
            &root.join("p_aa_r_k_d_aa_r_y_aa_l_k_aa_r_v_w_aa_ch_l_aa_r_jh.wav"),
            &stream(&[0.0; 22]),
            fs_rate as u32,
            16,
        )
        .unwrap();
        crate::audio::write_wav(
            &root.join("aa_aa.wav"),
            &stream(&[210.0, 210.0]),
            fs_rate as u32,
            16,
        )
        .unwrap();

        // Auto-detection: Arpasing, and never C+V English or Japanese.
        let opts = Options::new_test(root.clone());
        let (detected, reason) = detect_bank_type(&opts);
        assert_eq!(detected, OtoType::Arpasing, "{}", reason);
        // A Japanese bank never detects as Arpasing.
        let jp = std::env::temp_dir().join("moresampler_rs_otogen_arpasing_jp_test");
        let _ = fs::remove_dir_all(&jp);
        fs::create_dir_all(&jp).unwrap();
        crate::audio::write_wav(&jp.join("ka.wav"), &unit(220.0), fs_rate as u32, 16).unwrap();
        crate::audio::write_wav(&jp.join("a_ka.wav"), &unit(220.0), fs_rate as u32, 16).unwrap();
        let jopts = Options::new_test(jp.clone());
        let (jd, _) = detect_bank_type(&jopts);
        assert_ne!(jd, OtoType::Arpasing);
        let _ = fs::remove_dir_all(&jp);

        // Render with default effort (3 passes, DP segmentation on pass 3).
        let mut o = Options::new_test(root.clone());
        o.effort = Effort::Default;
        o.explicit_effort = true;
        let s = generate_as(&o, OtoType::Arpasing).unwrap();
        assert_eq!(s.oto_type, OtoType::Arpasing);
        assert_eq!(s.naming, "ARPAbet");
        assert_eq!(s.passes, 3);
        let text = fs::read_to_string(&s.oto_path).unwrap();

        // Vowel chain: - aa, aa aa, aa iy, iy aa, aa er, er aa, aa -
        for needle in ["- aa,", "aa aa,", "aa iy,", "iy aa,", "aa er,", "er aa,", "aa -,"] {
            assert!(text.contains(needle), "missing {needle} in:\n{text}");
        }
        // Word stream: the repeated `aa r` pair is numbered like the OREMO
        // base oto (first plain, second `aa r1`).
        assert!(text.contains("p aa,"), "{text}");
        assert!(text.contains("aa r,"), "{text}");
        assert!(text.contains("aa r1,"), "{text}");
        assert!(text.contains("jh -,"), "{text}");
        // Fry-style extra still contributes its pair.
        assert!(text.contains("aa aa,"), "{text}");
        // Aliases are exact ARPAbet pair names; no Japanese mora output.
        assert!(!text.contains("ka,"), "{text}");

        // Low effort (base pass, greedy segmentation) still renders a
        // complete alias set: determinism of the alias plan.
        let mut lo = Options::new_test(root.clone());
        lo.effort = Effort::Low;
        let s2 = generate_as(&lo, OtoType::Arpasing).unwrap();
        assert_eq!(s2.entries, s.entries);
        assert_eq!(s2.passes, 1);
        let low_text = fs::read_to_string(&s2.oto_path).unwrap();
        for needle in ["- aa,", "aa iy,", "p aa,", "aa r1,", "jh -,"] {
            assert!(low_text.contains(needle), "low missing {needle}");
        }

        // Every timing row parses and is plausible.
        for line in low_text.lines() {
            let rest = line.split('=').nth(1).unwrap();
            let f: Vec<i64> = rest
                .split(',')
                .skip(1)
                .map(|v| v.trim().parse().unwrap())
                .collect();
            assert_eq!(f.len(), 5, "{line}");
            assert!(f[3] >= 1, "preutterance > 0: {line}");
            assert!(f[0] + f[1] as i64 <= 22 * 300 + 400, "{line}");
        }

        let _ = fs::remove_dir_all(&root);
    }
}
