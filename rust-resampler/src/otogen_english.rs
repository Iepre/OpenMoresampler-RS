//! C+V English (ARPAbet) voicebank support for otogen.
//!
//! C+V English is a compact recording method where consonants and vowels are
//! recorded separately and chained together by the phonemizer (the OpenUtau
//! "EN C+V" phonemizer). Recordings follow a small set of shapes:
//!
//! - `C-V-C` consonant takes (`b-ax-b`, `b_ax_b`, said "baaab"); an extended
//!   take appends a second, `iy`-anchored half after a silence
//!   (`b_ax_b_sil_b_iy_b`) which provides the palatalized `by` aliases;
//! - plain vowel recordings (`aa`, `ae`, `eh`, ... plus the romaji five
//!   `a e i o u`) and standalone r-colored vowels (`air`, `axr`, ...);
//! - diphthong recordings (`aw ay ea ey ow oy`) with a second-vowel tail
//!   alias (`ay-`);
//! - vowel-consonant blends (`aa-r`, `ae-n`, `ae-ng`, `ea_n`, ...) which
//!   also carry compact vowel aliases (`ar`, `ir`, `aen`, `aem`, ...);
//! - a breath extra (`br`).
//!
//! The generated oto.ini uses the alias forms the phonemizer looks up:
//! starting `- C` / `- V`, middle `C` / `V`, ending `C -` / `V -`, continuous
//! consonant `_C` / `_Cy`, diphthong tails `V-`, blends `V C` and compact
//! vowels (`ar`, `aen`, `aem`, ...)
//! (reference: the C+V English Creation Guide and OpenUtau's
//! `EnglishCpVPhonemizer` with its `en_CpV_*` test voicebanks).

/// Plain vowel phonemes. The romaji five (`a e i o u`) are accepted by the
/// phonemizer for minimal banks; `ix`/`ux` appear in some reclists.
pub const CV_VOWELS: &[&str] = &[
    "aa", "ae", "ah", "ao", "ax", "eh", "er", "ih", "iy", "uh", "uw", "ix", "ux", "a", "e",
    "i", "o", "u",
];

/// Diphthongs: the phonemizer gives these a second-vowel tail alias `V-`.
/// `ea` is recorded and aliased like a diphthong in the reference C+V bank.
pub const CV_DIPHTHONGS: &[&str] = &["aw", "ay", "ea", "ey", "ow", "oy"];

/// Consonant phonemes, including the doubled takes some banks record
/// (`dd`, `tt`, `kk`), the liquid variant `lx`, the clusters `dr`/`tr` and
/// the palatalized glide consonants of the OpenUtau template
/// (`by`, `dy`, `fy`, `gy`, `hy`, `jy`, `ky`, `ly`, `my`, `ny`, `py`, `ry`,
/// `sy`, `thy`, `vy`, `zy`, plus `w`-glides like `bw`, `kw`, `sw`, `tw`).
pub const CV_CONSONANTS: &[&str] = &[
    "b", "ch", "d", "dh", "dx", "dr", "f", "g", "hh", "h", "jh", "j", "k", "l", "m", "n",
    "ng", "p", "q", "r", "rr", "s", "sh", "st", "t", "th", "tr", "ts", "v", "vf", "w", "y",
    "z", "zh", "dd", "tt", "kk", "lx", "by", "bw", "ch", "cy", "dy", "dw", "fy", "gy", "gw",
    "hy", "hw", "jy", "jw", "ky", "kw", "kr", "ly", "my", "mw", "ny", "nw", "py", "pw", "ry",
    "sy", "sw", "thy", "ty", "tw", "vy", "zy", "shy", "zhy", "ddy", "tty", "kky",
];

/// R-colored vowel spellings produced from `V-r` blend recordings. The
/// phonemizer queries these directly when a word has an r-controlled vowel
/// (`star` -> `ar`), so blends must carry them alongside the `V r` alias.
pub const CV_R_COLORED: &[(&str, &str)] = &[
    ("aa", "ar"),
    ("ae", "aer"),
    ("ah", "ahr"),
    ("ao", "or"),
    ("ax", "axr"),
    ("aw", "aur"),
    ("ay", "air"),
    ("eh", "ehr"),
    ("ey", "eir"),
    ("ih", "ir"),
    ("iy", "iyr"),
    ("ow", "our"),
    ("oy", "oir"),
    ("uh", "uhr"),
    ("uw", "ur"),
];

/// Standalone r-colored vowel recordings (`air`, `axr`, ...). They are
/// vowels in their own right (with a diphthong-like `V-` tail) and are also
/// produced by the phonemizer's r-vowel fallbacks.
pub const CV_R_VOWELS: &[&str] = &[
    "ar", "aer", "ahr", "or", "axr", "aur", "air", "ehr", "eir", "ir", "iyr", "our", "oir",
    "uhr", "ur",
];

/// Continuous consonants: the reference C+V bank also gives them `_C` (and
/// `_Cy` on extended takes) aliases, which the phonemizer tries when linking
/// consonants.
pub const CV_CONTINUOUS_CONS: &[&str] = &[
    "dh", "f", "hh", "l", "lx", "m", "n", "ng", "r", "s", "sh", "th", "v", "w", "y", "z", "zh",
];

/// Blends with these codas also carry the compact `VC` alias family
/// (`- aen`, `aen`, `aen -`, `aen-`) next to the spaced `ae n` alias.
pub const CV_COMPACT_BLEND_CONS: &[&str] = &["m", "n", "ng"];

fn is_vowel(t: &str) -> bool {
    CV_VOWELS.contains(&t)
}

fn is_diphthong(t: &str) -> bool {
    CV_DIPHTHONGS.contains(&t)
}

fn is_r_vowel(t: &str) -> bool {
    CV_R_VOWELS.contains(&t)
}

fn is_consonant(t: &str) -> bool {
    CV_CONSONANTS.contains(&t)
}

fn is_continuous_cons(t: &str) -> bool {
    CV_CONTINUOUS_CONS.contains(&t)
}

/// True for breath extras (`br`, `br1`, `breath`, ...). Kept as a single
/// cleaned alias with no expansion, like the Japanese breath handling.
fn is_cv_breath(t: &str) -> bool {
    let low = t.to_ascii_lowercase();
    if low == "br" || low.starts_with("breath") {
        return true;
    }
    // `br1`..`br5`, `brr`, ...
    low.len() >= 2
        && low.starts_with("br")
        && low[2..].chars().all(|c| c.is_ascii_digit() || c == 'r')
}

/// One parsed recording stem.
#[derive(Clone, Debug, PartialEq)]
pub enum CvStem {
    /// `C-V-C` take; `y_vowel` is set for the extended
    /// `C-V1-C sil C-V2-C` form whose second take anchors `Cy` aliases.
    ConsonantTake {
        cons: String,
        vowel: String,
        y_vowel: Option<String>,
    },
    /// Plain vowel recording (`aa`, `a`, ...).
    Vowel(String),
    /// Diphthong recording (`ay`, `ea`, `ow`, ...).
    Diphthong(String),
    /// Standalone r-colored vowel recording (`air`, `axr`, ...).
    RVowel(String),
    /// Vowel-consonant blend recording (`aa-r`, `ae_ng`, ...).
    Blend { vowel: String, cons: String },
    /// Breath extra (`br`, `br1`, ...), kept as a single cleaned alias.
    Breath(String),
    /// Single bare consonant recording (minimal banks record `f.wav` alone).
    SingleCons(String),
}

/// Parse one recording stem (or index.csv alias) as a C+V English pattern.
/// Returns `None` when the stem does not look like C+V English at all.
pub fn parse_cv_stem(raw: &str) -> Option<CvStem> {
    let t = raw.trim().trim_matches(|c| c == '-' || c == '_');
    if t.is_empty() {
        return None;
    }
    let low = t.to_ascii_lowercase();
    let tokens: Vec<&str> = low.split(['-', '_']).filter(|s| !s.is_empty()).collect();
    match tokens.len() {
        1 => {
            let tok = tokens[0];
            if is_cv_breath(tok) {
                return Some(CvStem::Breath(tok.to_string()));
            }
            if is_diphthong(tok) {
                return Some(CvStem::Diphthong(tok.to_string()));
            }
            if is_vowel(tok) {
                return Some(CvStem::Vowel(tok.to_string()));
            }
            if is_r_vowel(tok) {
                return Some(CvStem::RVowel(tok.to_string()));
            }
            if is_consonant(tok) {
                return Some(CvStem::SingleCons(tok.to_string()));
            }
            None
        }
        2 => {
            // V-C blend (`aa-r`, `ae_ng`, `ea_n`); the vowel may itself be a
            // diphthong (`ea`).
            if (is_vowel(tokens[0]) || is_diphthong(tokens[0])) && is_consonant(tokens[1]) {
                return Some(CvStem::Blend {
                    vowel: tokens[0].to_string(),
                    cons: tokens[1].to_string(),
                });
            }
            None
        }
        3 => {
            // C-V-C consonant take (`b-ax-b`); both consonants must match.
            if is_consonant(tokens[0])
                && is_vowel(tokens[1])
                && is_consonant(tokens[2])
                && tokens[0] == tokens[2]
            {
                return Some(CvStem::ConsonantTake {
                    cons: tokens[0].to_string(),
                    vowel: tokens[1].to_string(),
                    y_vowel: None,
                });
            }
            None
        }
        7 => {
            // Extended take `C-V1-C sil C-V2-C` (`b_ax_b_sil_b_iy_b`).
            if tokens[3] == "sil"
                && tokens[0] == tokens[2]
                && tokens[0] == tokens[4]
                && tokens[0] == tokens[6]
                && is_consonant(tokens[0])
                && is_vowel(tokens[1])
                && is_vowel(tokens[5])
            {
                let y_vowel = if tokens[5] == "i" || tokens[5] == "iy" {
                    Some(tokens[5].to_string())
                } else {
                    None
                };
                return Some(CvStem::ConsonantTake {
                    cons: tokens[0].to_string(),
                    vowel: tokens[1].to_string(),
                    y_vowel,
                });
            }
            None
        }
        _ => None,
    }
}

/// Which audio region of the recording an alias is timed from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CvSlot {
    /// First `C-V-C` take (or the whole recording when there is only one).
    Take1,
    /// Second take after the `sil` gap (extended recordings only).
    Take2,
}

/// Which timing family an alias uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CvKind {
    /// Starting vowel `- V`.
    VowelStart,
    /// Middle vowel `V`.
    VowelMid,
    /// Ending vowel `V -`.
    VowelEnd,
    /// Diphthong second-vowel tail `V-`.
    DiphTail,
    /// Starting consonant `- C`.
    ConsStart,
    /// Middle consonant `C`.
    ConsMid,
    /// Ending consonant `C -`.
    ConsEnd,
    /// Vowel-consonant blend `V C`.
    BlendVc,
    /// Compact vowel mid alias carved from a blend (`ar`, `aen`, `aem`).
    CompactMid,
    /// Compact vowel start alias (`- ar`, `- aen`).
    CompactStart,
    /// Compact vowel end alias (`ar -`, `aen -`).
    CompactEnd,
    /// Compact vowel diphthong-tail alias (`ar-`, `aen-`).
    CompactTail,
    /// Single cleaned alias (breath extras, unknown stems).
    Plain,
}

/// One planned oto alias with its timing family and source region.
#[derive(Clone, Debug)]
pub struct CvAliasPlan {
    pub alias: String,
    pub slot: CvSlot,
    pub kind: CvKind,
}

fn plan(alias: &str, slot: CvSlot, kind: CvKind) -> CvAliasPlan {
    CvAliasPlan {
        alias: alias.to_string(),
        slot,
        kind,
    }
}

/// Append the four compact-vowel shapes (`- X`, `X`, `X -`, `X-`) carved
/// from a blend recording.
fn push_compact_vowel(out: &mut Vec<CvAliasPlan>, compact: &str) {
    out.push(plan(&format!("- {}", compact), CvSlot::Take1, CvKind::CompactStart));
    out.push(plan(compact, CvSlot::Take1, CvKind::CompactMid));
    out.push(plan(&format!("{} -", compact), CvSlot::Take1, CvKind::CompactEnd));
    out.push(plan(&format!("{}-", compact), CvSlot::Take1, CvKind::CompactTail));
}

/// Append the consonant aliases (`- C`, `C`, `C -`, plus `_C` when the
/// underlying consonant is continuous) for one take region.
fn push_consonant(out: &mut Vec<CvAliasPlan>, cons: &str, slot: CvSlot, continuous: bool) {
    out.push(plan(&format!("- {}", cons), slot, CvKind::ConsStart));
    out.push(plan(cons, slot, CvKind::ConsMid));
    out.push(plan(&format!("{} -", cons), slot, CvKind::ConsEnd));
    if continuous {
        out.push(plan(&format!("_{}", cons), slot, CvKind::ConsMid));
    }
}

/// Plan every oto alias one recording should contribute.
pub fn cv_alias_plans(stem: &CvStem) -> Vec<CvAliasPlan> {
    match stem {
        CvStem::Vowel(v) => vec![
            plan(&format!("- {}", v), CvSlot::Take1, CvKind::VowelStart),
            plan(v, CvSlot::Take1, CvKind::VowelMid),
            plan(&format!("{} -", v), CvSlot::Take1, CvKind::VowelEnd),
        ],
        CvStem::Diphthong(v) => vec![
            plan(&format!("- {}", v), CvSlot::Take1, CvKind::VowelStart),
            plan(v, CvSlot::Take1, CvKind::VowelMid),
            plan(&format!("{}-", v), CvSlot::Take1, CvKind::DiphTail),
            plan(&format!("{} -", v), CvSlot::Take1, CvKind::VowelEnd),
        ],
        CvStem::RVowel(v) => vec![
            plan(&format!("- {}", v), CvSlot::Take1, CvKind::VowelStart),
            plan(v, CvSlot::Take1, CvKind::VowelMid),
            plan(&format!("{} -", v), CvSlot::Take1, CvKind::VowelEnd),
            plan(&format!("{}-", v), CvSlot::Take1, CvKind::DiphTail),
        ],
        CvStem::ConsonantTake { cons, y_vowel, .. } => {
            let mut out = Vec::new();
            let continuous = is_continuous_cons(cons);
            push_consonant(&mut out, cons, CvSlot::Take1, continuous);
            if y_vowel.is_some() {
                // `_sy`/`_shy`/`_fy`... follow the base consonant's class.
                push_consonant(&mut out, &format!("{}y", cons), CvSlot::Take2, continuous);
            }
            out
        }
        CvStem::SingleCons(cons) => {
            let mut out = Vec::new();
            push_consonant(&mut out, cons, CvSlot::Take1, is_continuous_cons(cons));
            out
        }
        CvStem::Blend { vowel, cons } => {
            let mut out = vec![plan(
                &format!("{} {}", vowel, cons),
                CvSlot::Take1,
                CvKind::BlendVc,
            )];
            if cons == "r" {
                // `aa-r` -> `ar`, `ih-r` -> `ir`, `uw-r` -> `ur`, ...
                if let Some((_, colored)) = CV_R_COLORED.iter().find(|(v, _)| v == vowel) {
                    push_compact_vowel(&mut out, colored);
                }
            } else if CV_COMPACT_BLEND_CONS.contains(&cons.as_str()) {
                // `ae-n` -> `aen`, `ae-m` -> `aem`, `ea-ng` -> `eang`, ...
                push_compact_vowel(&mut out, &format!("{}{}", vowel, cons));
            }
            out
        }
        CvStem::Breath(tok) => vec![plan(tok, CvSlot::Take1, CvKind::Plain)],
    }
}

/// How strongly a bank's recording stems look like C+V English.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CvBankScore {
    /// Stems that parse as a C+V English pattern.
    pub matched: usize,
    /// Distinctly-English markers: consonant takes, blends, diphthongs,
    /// r-colored vowels and English-only vowels (not the ambiguous romaji
    /// five or bare consonants).
    pub strong: usize,
    /// All non-empty stems considered.
    pub total: usize,
}

/// Score a bank's recording stems for C+V English detection. The caller
/// applies the thresholds (and optional folder-name hints).
pub fn cv_english_bank_score(stems: &[&str]) -> CvBankScore {
    let mut score = CvBankScore {
        matched: 0,
        strong: 0,
        total: 0,
    };
    for s in stems {
        let t = s.trim();
        if t.is_empty() {
            continue;
        }
        score.total += 1;
        match parse_cv_stem(t) {
            Some(CvStem::ConsonantTake { .. })
            | Some(CvStem::Blend { .. })
            | Some(CvStem::Diphthong(_))
            | Some(CvStem::RVowel(_)) => {
                score.matched += 1;
                score.strong += 1;
            }
            Some(CvStem::Vowel(v)) => {
                score.matched += 1;
                // The romaji five are ambiguous with Japanese vowel-only CV
                // recordings, so they are not strong markers on their own.
                if !matches!(v.as_str(), "a" | "e" | "i" | "o" | "u") {
                    score.strong += 1;
                }
            }
            Some(CvStem::SingleCons(_)) | Some(CvStem::Breath(_)) => {
                score.matched += 1;
            }
            None => {}
        }
    }
    score
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_consonant_takes_and_extended_forms() {
        assert_eq!(
            parse_cv_stem("b-ax-b"),
            Some(CvStem::ConsonantTake {
                cons: "b".into(),
                vowel: "ax".into(),
                y_vowel: None
            })
        );
        assert_eq!(
            parse_cv_stem("hh_ax_hh"),
            Some(CvStem::ConsonantTake {
                cons: "hh".into(),
                vowel: "ax".into(),
                y_vowel: None
            })
        );
        // Extended take: `sil` marks the second half anchored on `iy`.
        assert_eq!(
            parse_cv_stem("b_ax_b_sil_b_iy_b"),
            Some(CvStem::ConsonantTake {
                cons: "b".into(),
                vowel: "ax".into(),
                y_vowel: Some("iy".into())
            })
        );
        // Both consonants must match; a Japanese-style mora string is not a take.
        assert_eq!(parse_cv_stem("ka-ki-ku"), None);
        assert_eq!(parse_cv_stem("b-ax-p"), None);
        // Consonant cluster takes are recognized.
        assert_eq!(
            parse_cv_stem("dd_ax_dd"),
            Some(CvStem::ConsonantTake {
                cons: "dd".into(),
                vowel: "ax".into(),
                y_vowel: None
            })
        );
    }

    #[test]
    fn parses_vowels_diphthongs_blends_and_breath() {
        assert_eq!(parse_cv_stem("aa"), Some(CvStem::Vowel("aa".into())));
        assert_eq!(parse_cv_stem("a"), Some(CvStem::Vowel("a".into())));
        assert_eq!(parse_cv_stem("er"), Some(CvStem::Vowel("er".into())));
        assert_eq!(parse_cv_stem("ey"), Some(CvStem::Diphthong("ey".into())));
        assert_eq!(parse_cv_stem("ea"), Some(CvStem::Diphthong("ea".into())));
        // Standalone r-colored vowels are their own vowel family.
        assert_eq!(parse_cv_stem("air"), Some(CvStem::RVowel("air".into())));
        assert_eq!(parse_cv_stem("axr"), Some(CvStem::RVowel("axr".into())));
        assert_eq!(parse_cv_stem("or"), Some(CvStem::RVowel("or".into())));
        assert_eq!(
            parse_cv_stem("ae-ng"),
            Some(CvStem::Blend {
                vowel: "ae".into(),
                cons: "ng".into()
            })
        );
        assert_eq!(
            parse_cv_stem("uw_r"),
            Some(CvStem::Blend {
                vowel: "uw".into(),
                cons: "r".into()
            })
        );
        assert_eq!(parse_cv_stem("br"), Some(CvStem::Breath("br".into())));
        assert_eq!(parse_cv_stem("br1"), Some(CvStem::Breath("br1".into())));
        assert_eq!(parse_cv_stem("n"), Some(CvStem::SingleCons("n".into())));
        assert_eq!(parse_cv_stem("xx"), None);
        assert_eq!(parse_cv_stem(""), None);
        // Leading/trailing separators are stripped (`_aa-`).
        assert_eq!(parse_cv_stem("_aa-"), Some(CvStem::Vowel("aa".into())));
    }

    fn aliases_of(stem: &str) -> Vec<String> {
        cv_alias_plans(&parse_cv_stem(stem).unwrap())
            .into_iter()
            .map(|p| p.alias)
            .collect()
    }

    #[test]
    fn plans_match_phonemizer_alias_shapes() {
        // Stop consonants have no continuous `_C` alias.
        assert_eq!(aliases_of("b-ax-b"), ["- b", "b", "b -"]);
        assert_eq!(
            aliases_of("b_ax_b_sil_b_iy_b"),
            ["- b", "b", "b -", "- by", "by", "by -"]
        );

        // Continuous consonants also get `_C` (and `_Cy` from the extended take).
        assert_eq!(aliases_of("n_ax_n"), ["- n", "n", "n -", "_n"]);
        assert_eq!(
            aliases_of("s_ax_s_sil_s_iy_s"),
            ["- s", "s", "s -", "_s", "- sy", "sy", "sy -", "_sy"]
        );
        assert_eq!(aliases_of("n"), ["- n", "n", "n -", "_n"]);

        assert_eq!(aliases_of("ay"), ["- ay", "ay", "ay-", "ay -"]);
        // `ea` is aliased like a diphthong in the reference bank.
        assert_eq!(aliases_of("ea"), ["- ea", "ea", "ea-", "ea -"]);
        assert_eq!(aliases_of("aa"), ["- aa", "aa", "aa -"]);
        assert_eq!(aliases_of("air"), ["- air", "air", "air -", "air-"]);

        // `V-r` blends carry the r-colored compact vowel family.
        assert_eq!(
            aliases_of("aa-r"),
            ["aa r", "- ar", "ar", "ar -", "ar-"]
        );
        // `V-m/n/ng` blends carry the compact `VC` family.
        assert_eq!(
            aliases_of("ae-n"),
            ["ae n", "- aen", "aen", "aen -", "aen-"]
        );
        assert_eq!(
            aliases_of("ea_ng"),
            ["ea ng", "- eang", "eang", "eang -", "eang-"]
        );
        assert_eq!(
            aliases_of("ih_ng"),
            ["ih ng", "- ihng", "ihng", "ihng -", "ihng-"]
        );
        assert_eq!(aliases_of("ih-ng"), aliases_of("ih_ng"));
        // Other blends only contribute the spaced `V C` alias.
        assert_eq!(aliases_of("ae-d"), ["ae d"]);

        // Breath extras keep one cleaned alias.
        assert_eq!(aliases_of("br"), ["br"]);
        assert_eq!(aliases_of("br1"), ["br1"]);
    }

    #[test]
    fn detects_cv_english_banks_not_japanese() {
        let english = [
            "b-ax-b", "ch_ax_ch", "aa", "ae", "ah", "ao", "ax", "ay", "ea", "ey", "ow", "oy",
            "aw", "air", "axr", "aa-r", "ae-n", "ae-ng", "ih-r", "uw-r", "br",
        ];
        let s = cv_english_bank_score(&english);
        assert_eq!(s.matched, english.len());
        assert_eq!(s.strong, english.len() - 1); // `br` is not a strong marker
        assert_eq!(s.total, english.len());

        // A Japanese CV bank must not look like C+V English.
        let japanese = ["ka", "ki", "ku", "ke", "ko", "shi", "chi", "tsu", "n", "a", "i", "u"];
        let s = cv_english_bank_score(&japanese);
        // Only `n` and the romaji vowels parse, and all of them weakly.
        assert_eq!(s.matched, 4);
        assert_eq!(s.strong, 0);
        assert_eq!(s.total, japanese.len());

        // A Japanese continuous bank is not C+V English either.
        let jp_seq = ["ka-ki-ku-ke-ko-ka-N-ka", "a-a-i-a-u-a-e", "bya-byu-bye-byo-bya"];
        let s = cv_english_bank_score(&jp_seq);
        assert_eq!(s.matched, 0);
        assert_eq!(s.strong, 0);

        // The five-vowel minimal bank needs strong markers to be detected.
        let five = ["a", "e", "i", "o", "u", "f", "k"];
        let s = cv_english_bank_score(&five);
        assert_eq!(s.matched, 7);
        assert_eq!(s.strong, 0);
    }
}
