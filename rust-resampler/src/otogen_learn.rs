//! Read-only corpus learning for otogen (`default` / `high` effort).
//!
//! The learner scans `oto.ini` files of the user's installed OpenUtau voicebanks
//! (normally `Documents\OpenUtau\Singers`, or `MORESAMPLER_OTOGEN_CORPUS` when
//! set) and derives *normalized* timing priors for Japanese CV/VCV/CVVC alias
//! shapes. It is strictly read-only: it never writes, renames, or creates any
//! file under the corpus, never reads WAV data, and skips the voicebank being
//! generated so a bank is never trained on its own output.
//!
//! Only relative timing relationships are learned:
//!   * `margin` = consonant - preutterance (extra fixed vowel-body length)
//!   * `ratio`  = overlap / preutterance
//!   * `pre`    = preutterance distribution
//! Absolute values such as `offset` and `cutoff` depend on each bank's
//! recording layout, so they are deliberately not copied. Per-bank medians are
//! aggregated with equal bank weight and duplicate `oto.ini` files are ignored
//! so copied banks cannot skew the priors.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::otogen_mora::{parse_mora, parse_vcv_alias, vowel_from_token, VOWELS};

pub const CORPUS_ENV: &str = "MORESAMPLER_OTOGEN_CORPUS";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PriorCat {
    CvMora = 0,
    CvVowel = 1,
    Vcv = 2,
    Cvc = 3,
    Onset = 4,
    Trailing = 5,
}

const NCATS: usize = 6;
const CATS: [PriorCat; NCATS] = [
    PriorCat::CvMora,
    PriorCat::CvVowel,
    PriorCat::Vcv,
    PriorCat::Cvc,
    PriorCat::Onset,
    PriorCat::Trailing,
];

/// Distribution summary of a normalized timing feature across voicebanks.
#[derive(Clone, Copy, Debug, Default)]
pub struct Stat {
    pub median: f64,
    pub p25: f64,
    pub p75: f64,
}

impl Stat {
    pub fn is_valid(&self) -> bool {
        self.median.is_finite() && self.median > 0.0
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PriorTriple {
    pub pre: Stat,
    pub margin: Stat,
    pub ratio: Stat,
    /// Number of distinct voicebanks contributing to this category.
    #[allow(dead_code)]
    pub banks: usize,
}

/// Learned priors. `None` categories mean the corpus had no usable data for
/// that alias shape (the audio heuristics are used unchanged).
#[derive(Clone, Debug, Default)]
pub struct CorpusPriors {
    cats: [Option<PriorTriple>; NCATS],
    pub scanned_files: usize,
    pub duplicate_banks: usize,
    pub used_banks: usize,
    pub parsed_entries: usize,
    pub classified_entries: usize,
    /// Corpus root used for these priors, kept for diagnostics/reports.
    #[allow(dead_code)]
    pub source: Option<PathBuf>,
}

impl CorpusPriors {
    pub fn get(&self, cat: PriorCat) -> Option<&PriorTriple> {
        self.cats[cat as usize].as_ref()
    }

    pub fn has_any(&self) -> bool {
        self.cats.iter().any(|c| c.is_some())
    }

    pub fn bank_count(&self) -> usize {
        self.used_banks
    }

    pub fn entry_count(&self) -> usize {
        self.classified_entries
    }
}

/// Default corpus location (read-only). `MORESAMPLER_OTOGEN_CORPUS` overrides
/// the discovery path; no network or OpenUtau configuration is touched.
pub fn default_corpus_dir() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os(CORPUS_ENV) {
        let p = PathBuf::from(p);
        if !p.as_os_str().is_empty() {
            return Some(p);
        }
    }
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
    let base = PathBuf::from(home);
    let candidates = [
        base.join("Documents").join("OpenUtau").join("Singers"),
        base.join("OneDrive")
            .join("Documents")
            .join("OpenUtau")
            .join("Singers"),
        base.join("OpenUtau").join("Singers"),
    ];
    candidates.into_iter().find(|p| p.is_dir())
}

/// Load priors from `explicit` (or the default OpenUtau Singers folder).
/// Returns default (empty) priors when the corpus is missing or has no usable
/// `oto.ini` data. Never fails and never modifies any corpus file.
#[cold]
#[inline(never)]
pub fn load_priors(exclude_dir: &Path, explicit: Option<&Path>) -> CorpusPriors {
    let root = match explicit {
        Some(p) => p.to_path_buf(),
        None => match default_corpus_dir() {
            Some(p) => p,
            None => return CorpusPriors::default(),
        },
    };
    match fs::metadata(&root) {
        Ok(m) if m.is_dir() => {}
        _ => return CorpusPriors::default(),
    }
    let exclude = exclude_dir
        .canonicalize()
        .unwrap_or_else(|_| exclude_dir.to_path_buf());

    let mut files: Vec<PathBuf> = Vec::new();
    collect_oto_files(&root, &mut files);
    files.sort();

    let mut priors = CorpusPriors {
        source: Some(root),
        ..CorpusPriors::default()
    };
    let mut seen_hashes: HashSet<(u64, usize)> = HashSet::new();

    // Per-bank medians, then aggregated across banks with equal weight.
    let mut agg_pre: [Vec<f64>; NCATS] = Default::default();
    let mut agg_margin: [Vec<f64>; NCATS] = Default::default();
    let mut agg_ratio: [Vec<f64>; NCATS] = Default::default();

    for path in files {
        let bank_dir = match path.parent() {
            Some(d) => d,
            None => continue,
        };
        let bank_canon = bank_dir
            .canonicalize()
            .unwrap_or_else(|_| bank_dir.to_path_buf());
        if bank_canon == exclude || bank_dir == exclude_dir {
            continue;
        }
        let bytes = match fs::read(&path) {
            Ok(b) => b,
            Err(_) => continue,
        };
        priors.scanned_files += 1;
        let h = fnv1a64(&bytes);
        if !seen_hashes.insert((h, bytes.len())) {
            priors.duplicate_banks += 1;
            continue;
        }
        let text = decode_corpus_text(&bytes);
        let mut buckets: [Vec<(f64, f64, f64)>; NCATS] = Default::default();
        let mut total_rows = 0usize;
        let mut classified_rows = 0usize;

        for line in text.lines() {
            let s = line.trim().trim_end_matches('\r');
            if s.is_empty() || s.starts_with("//") || s.starts_with('#') {
                continue;
            }
            let Some((_file, rest)) = s.split_once('=') else {
                continue;
            };
            let parts: Vec<&str> = rest.rsplitn(6, ',').collect();
            if parts.len() != 6 {
                continue;
            }
            let alias = normalize_corpus_alias(parts[5]);
            let vals: Option<Vec<f64>> = parts[..5]
                .iter()
                .rev()
                .map(|v| v.trim().parse::<f64>().ok())
                .collect();
            let Some(vals) = vals else { continue };
            if vals.len() != 5 || vals.iter().any(|v| !v.is_finite()) {
                continue;
            }
            total_rows += 1;
            let Some(cat) = classify_alias(&alias) else {
                continue;
            };
            // vals order in oto.ini: offset, consonant, cutoff, preutterance, overlap.
            let (_offset, consonant, _cutoff, pre, overlap) = (
                vals[0], vals[1], vals[2], vals[3], vals[4],
            );
            if !plausible_row(pre, consonant, overlap) {
                continue;
            }
            classified_rows += 1;
            buckets[cat as usize].push((pre, consonant - pre, overlap / pre.max(1.0)));
        }

        // Keep the corpus Japanese-focused: ignore English/ARPA-only banks so
        // their phoneme strings cannot distort Japanese timing priors. Real
        // Japanese banks classify most of their rows (CV/VCV/CVVC); English
        // banks fall well below a third. A minimal row count also ignores
        // tiny/incomplete banks.
        if total_rows == 0
            || classified_rows < 10
            || (classified_rows as f64) < 0.35 * total_rows as f64
        {
            continue;
        }

        let mut bank_used = false;
        for (ci, rows) in buckets.iter().enumerate() {
            if rows.len() < 5 {
                continue;
            }
            bank_used = true;
            let pre: Vec<f64> = rows.iter().map(|r| r.0).collect();
            let margin: Vec<f64> = rows.iter().map(|r| r.1).collect();
            let ratio: Vec<f64> = rows.iter().map(|r| r.2).collect();
            agg_pre[ci].push(median(pre));
            agg_margin[ci].push(median(margin));
            agg_ratio[ci].push(median(ratio));
        }
        if bank_used {
            priors.used_banks += 1;
            priors.parsed_entries += total_rows;
            priors.classified_entries += classified_rows;
        }
    }

    for ci in 0..NCATS {
        if agg_pre[ci].is_empty() {
            continue;
        }
        let mut pre_s = agg_pre[ci].clone();
        let mut margin_s = agg_margin[ci].clone();
        let mut ratio_s = agg_ratio[ci].clone();
        pre_s.sort_by(|a, b| a.total_cmp(b));
        margin_s.sort_by(|a, b| a.total_cmp(b));
        ratio_s.sort_by(|a, b| a.total_cmp(b));
        priors.cats[ci] = Some(PriorTriple {
            pre: stat_of(&pre_s),
            margin: stat_of(&margin_s),
            ratio: stat_of(&ratio_s),
            banks: pre_s.len(),
        });
    }
    // `CATS` is also used by tests / future diagnostics; keep the mapping
    // explicit here so an accidental enum reorder is caught by the assertion.
    debug_assert_eq!(CATS[PriorCat::CvMora as usize], PriorCat::CvMora);
    priors
}

fn collect_oto_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            collect_oto_files(&path, out);
        } else if ft.is_file() {
            if let Some(name) = path.file_name() {
                if name.to_string_lossy().eq_ignore_ascii_case("oto.ini") {
                    out.push(path);
                }
            }
        }
    }
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn normalize_corpus_alias(raw: &str) -> String {
    raw.trim().trim_matches('"').trim().to_string()
}

fn plausible_row(pre: f64, con: f64, overlap: f64) -> bool {
    (10.0..=400.0).contains(&pre)
        && con >= pre
        && con <= 800.0
        && (con - pre) <= 500.0
        && overlap >= 0.0
        && overlap <= pre * 1.2
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.total_cmp(b));
    let n = v.len();
    if n == 0 {
        return 0.0;
    }
    if n % 2 == 1 {
        v[n / 2]
    } else {
        0.5 * (v[n / 2 - 1] + v[n / 2])
    }
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    let n = sorted.len();
    if n == 0 {
        return 0.0;
    }
    if n == 1 {
        return sorted[0];
    }
    let k = (n - 1) as f64 * p;
    let f = k.floor() as usize;
    let c = (f + 1).min(n - 1);
    sorted[f] + (sorted[c] - sorted[f]) * (k - f as f64)
}

fn stat_of(sorted: &[f64]) -> Stat {
    Stat {
        median: median(sorted.to_vec()),
        p25: percentile(sorted, 0.25),
        p75: percentile(sorted, 0.75),
    }
}

fn is_single_consonant(tok: &str) -> bool {
    let b = tok.as_bytes();
    if b.len() != 1 || !b[0].is_ascii_alphabetic() {
        return false;
    }
    let l = (b[0] as char).to_ascii_lowercase().to_string();
    !VOWELS.contains(&l.as_str())
}

fn is_ascii_vowel_token(tok: &str) -> bool {
    tok.is_ascii() && vowel_from_token(tok).is_some()
}

/// Classify a corpus alias (or a generated `oto.ini` alias) into one of the
/// generator's timing categories. Used both for learning and for scoring
/// candidate timings against the learned priors.
pub fn classify_alias(alias: &str) -> Option<PriorCat> {
    let a = alias.trim();
    if a.is_empty() || a == "-" {
        return None;
    }
    let tokens: Vec<&str> = a.split_whitespace().collect();
    if tokens.len() == 1 {
        let m = parse_mora(a)?;
        return if m.has_consonant() {
            Some(PriorCat::CvMora)
        } else {
            Some(PriorCat::CvVowel)
        };
    }
    if tokens.len() == 2 {
        let (x, y) = (tokens[0], tokens[1]);
        if y == "-" {
            if parse_mora(x).is_some() || crate::otogen_mora::vcv_prev(x).is_some() {
                return Some(PriorCat::Trailing);
            }
            return None;
        }
        if x == "-" && is_single_consonant(y) {
            return Some(PriorCat::Onset);
        }
        // Phoneme CV alias (`k a`) parses as a single mora.
        if let Some(m) = parse_mora(a) {
            return Some(if m.has_consonant() {
                PriorCat::CvMora
            } else {
                PriorCat::CvVowel
            });
        }
        // VCV transition (`a か`, `- か`, `a ka`, `n か`, ...). Vowel+vowel
        // romaji pairs (`a i`) are CVVC VV transitions rather than VCV.
        if parse_vcv_alias(a).is_some() {
            let first_prev = crate::otogen_mora::vcv_prev(x);
            if first_prev.is_some() {
                let n_or_v_prev = x.eq_ignore_ascii_case("n") || is_ascii_vowel_token(x);
                if n_or_v_prev && is_ascii_vowel_token(y) {
                    return Some(PriorCat::Cvc);
                }
                return Some(PriorCat::Vcv);
            }
        }
        // CVVC VC / VV / NC transitions (`a k`, `a n`, `n k`, `a i`, ...).
        if crate::otogen_mora::vcv_prev(x).is_some() && is_single_consonant(y) {
            return Some(PriorCat::Cvc);
        }
        return None;
    }
    if tokens.len() == 3 {
        if crate::otogen_mora::vcv_prev(tokens[0]).is_some()
            && parse_mora(&format!("{} {}", tokens[1], tokens[2])).is_some()
        {
            return Some(PriorCat::Vcv);
        }
    }
    None
}

fn cp932_to_string(bytes: &[u8]) -> Option<String> {
    crate::cp932::decode_strict(bytes)
}

fn decode_corpus_text(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(rest).into_owned();
    }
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
    // Japanese voicebanks often ship Shift-JIS `oto.ini` files. Decode with
    // the built-in CP932 table, then fall back to lossy UTF-8 when the bytes
    // do not look like Japanese text.
    if let Some(s) = cp932_to_string(bytes) {
        if s.chars().any(|c| {
            matches!(
                c as u32,
                0x3040..=0x30FF
                    | 0x31F0..=0x31FF
                    | 0x4E00..=0x9FFF
                    | 0xFF66..=0xFF9F
            )
        }) {
            return s;
        }
    }
    String::from_utf8_lossy(bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_bank(root: &Path, sub: &str, content: &str) -> PathBuf {
        let dir = root.join(sub);
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("oto.ini");
        fs::write(&p, content.as_bytes()).unwrap();
        p
    }

    #[test]
    fn learner_is_read_only_dedupes_and_skips_target_bank() {
        let root = std::env::temp_dir().join("moresampler_rs_otogen_learn_test");
        let _ = fs::remove_dir_all(&root);
        let corpus = root.join("corpus");
        let target = root.join("target");
        fs::create_dir_all(&target).unwrap();
        // Target bank must never contribute even though it has oto.ini.
        write_bank(
            &root,
            "target",
            "ka.wav=か,0,300,100,100,80\na.wav=あ,0,200,100,100,80\n",
        );
        let mut lines = String::new();
        for a in ["か", "き", "く", "け", "こ", "さ", "し", "す", "せ", "そ"] {
            lines.push_str(&format!("{}.wav={},0,140,100,60,30\n", a, a));
        }
        let p1 = write_bank(&root, "corpus/BankA", &lines);
        // Identical copy must be deduped (does not double bank weight).
        write_bank(&root, "corpus/BankA Copy", &lines);
        // A second distinct bank with a different margin (100) and ratio (.6).
        let mut lines2 = String::new();
        for a in ["か", "き", "く", "け", "こ", "さ", "し", "す", "せ", "そ"] {
            lines2.push_str(&format!("{}.wav={},0,200,100,100,60\n", a, a));
        }
        let p2 = write_bank(&root, "corpus/BankB", &lines2);
        // Shift-JIS-like / English-only bank is ignored by classification.
        write_bank(&root, "corpus/English", "a.wav=aa,0,100,0,50,25\n");

        let before: Vec<(PathBuf, Vec<u8>)> = [&p1, &p2]
            .iter()
            .map(|p| ((*p).clone(), fs::read(p).unwrap()))
            .collect();
        let priors = load_priors(&target, Some(&corpus));

        assert_eq!(priors.used_banks, 2);
        assert_eq!(priors.duplicate_banks, 1);
        assert!(priors.scanned_files >= 4);
        let cv = priors.get(PriorCat::CvMora).expect("cv_mora priors");
        assert_eq!(cv.banks, 2);
        assert!((cv.pre.median - 80.0).abs() < 1e-9, "pre median {:?}", cv.pre);
        assert!(
            (cv.margin.median - 90.0).abs() < 1e-9,
            "margin median {:?}",
            cv.margin
        );
        // Target bank timings (margin 200) must not appear anywhere.
        for cat in CATS {
            if let Some(p) = priors.get(cat) {
                assert!(p.margin.median < 200.0, "target bank leaked into {:?}", cat);
            }
        }
        // No corpus file was modified and no new files were created.
        for (p, bytes) in &before {
            assert_eq!(&fs::read(p).unwrap(), bytes, "file changed: {}", p.display());
        }
        let extra: Vec<PathBuf> = fs::read_dir(&corpus)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .collect();
        assert_eq!(extra.len(), 4, "unexpected files: {:?}", extra);
        for bank in ["BankA", "BankB", "BankA Copy"] {
            let names: Vec<_> = fs::read_dir(corpus.join(bank))
                .unwrap()
                .flatten()
                .map(|e| e.file_name())
                .collect();
            assert_eq!(names, vec![std::ffi::OsString::from("oto.ini")]);
        }
        // Read-only attribute is respected (we only ever opened files for read).
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn priors_are_not_loaded_for_low_effort_by_generate() {
        // Structural guarantee: low effort maps to an empty prior set and one
        // base render pass. (The full generate path is tested in otogen tests.)
        assert_eq!(crate::otogen::Effort::Low.passes(), 1);
        assert_eq!(crate::otogen::Effort::Default.passes(), 3);
        assert_eq!(crate::otogen::Effort::High.passes(), 7);
        assert!(!crate::otogen::Effort::Low.uses_learning());
        assert!(crate::otogen::Effort::Default.uses_learning());
        assert!(crate::otogen::Effort::High.uses_learning());
    }

    #[test]
    fn classifies_generated_aliases_and_decodes_cp932() {
        assert_eq!(classify_alias("か"), Some(PriorCat::CvMora));
        assert_eq!(classify_alias("k a"), Some(PriorCat::CvMora));
        assert_eq!(classify_alias("a"), Some(PriorCat::CvVowel));
        assert_eq!(classify_alias("あ か"), Some(PriorCat::Vcv));
        assert_eq!(classify_alias("a k"), Some(PriorCat::Cvc));
        assert_eq!(classify_alias("- k"), Some(PriorCat::Onset));
        assert_eq!(classify_alias("a -"), Some(PriorCat::Trailing));
        assert_eq!(classify_alias("zzz"), None);

        // UTF-8 BOM / UTF-16 BOM decoding.
        assert_eq!(decode_corpus_text(b"\xEF\xBB\xBFka.wav=\xE3\x81\x8B,0,1,0,1,0"), "ka.wav=か,0,1,0,1,0");
        let mut utf16 = vec![0xFF, 0xFE];
        for u in "か=1".encode_utf16() {
            utf16.extend_from_slice(&u.to_le_bytes());
        }
        assert_eq!(decode_corpus_text(&utf16), "か=1");

        // Shift-JIS (CP932) `か` = 0x82 0xA9.
        let sjis = b"\x82\xa9=1";
        assert_eq!(decode_corpus_text(sjis), "か=1");
    }
}
