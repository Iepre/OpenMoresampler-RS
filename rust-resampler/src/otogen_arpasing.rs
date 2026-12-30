//! Arpasing (word-based ARPAbet English) voicebank support for otogen.
//!
//! Arpasing banks record continuous ARPAbet phoneme streams joined by `_`
//! (Cadlaxa's word-based reclist extending Kanru Hua's Arpasing, recorded
//! with OREMO and consumed by the OpenUtau "EN Arpasing" phonemizer):
//!
//! - vowel chains: `aa_aa_iy_aa_er_aa` (6 vowels at the recording grid);
//! - word streams: `p_aa_r_k_d_aa_r_y_aa_l_k_aa_r_v_w_aa_ch_l_aa_r_jh`;
//! - extras: vocal fries (`aa_aa`), glottal stops (`q`), tapped `dx`,
//!   `zh`, and the `dr`/`kr`/`st`/`tr` cluster folder.
//!
//! Like the OREMO base oto, a recording `p1_p2_..._pN` contributes
//! `- p1`, `p1 p2`, `p2 p3`, ..., `pN -`; repeated aliases are numbered
//! the same way (`aa r`, `aa r1`, `aa r2`, ...). Unlike the fixed
//! 300 ms guide grid, the timings here are measured from the audio.

/// ARPAbet vowels accepted as Arpasing tokens. The romaji five
/// (`a e i o u`) are deliberately excluded: they are C+V English / Japanese
/// aliases, and Japanese VCV file names like `a_a_i_a_u` must not parse as
/// Arpasing.
pub const ARPASING_VOWELS: &[&str] = &[
    "aa", "ae", "ah", "ao", "aw", "ax", "ay", "ea", "eh", "er", "ey", "ih", "ix", "iy", "ow",
    "oy", "uh", "ur", "ux", "uw",
];

/// Consonant tokens (glottal stop `q`, tap `dx`, clusters `dr`/`tr`/`st`/`kr`
/// and the doubled takes all included).
pub const ARPASING_CONSONANTS: &[&str] = &[
    "b", "ch", "d", "dh", "dx", "dr", "f", "g", "hh", "h", "jh", "j", "k", "kr", "l", "m", "n",
    "ng", "p", "q", "r", "rr", "s", "sh", "st", "t", "th", "tr", "ts", "v", "vf", "w", "y", "z",
    "zh", "dd", "tt", "kk", "lx",
];

/// True when `t` is a valid Arpasing phoneme token.
pub fn is_arpasing_token(t: &str) -> bool {
    ARPASING_VOWELS.contains(&t) || ARPASING_CONSONANTS.contains(&t)
}

/// Parse one recording stem (or index.csv alias) as an Arpasing phoneme
/// stream: at least two `_`-separated ARPAbet tokens. Returns `None` when the
/// stem is not Arpasing-shaped (Japanese mora strings, C+V English takes
/// such as `b-ax-b` or `b_ax_b_sil_b_iy_b`, plain vowels, ...).
pub fn parse_arpasing_stem(raw: &str) -> Option<Vec<String>> {
    let t = raw.trim();
    if t.is_empty() || !t.contains('_') {
        return None;
    }
    // Only `_` separates Arpasing tokens; `-` never appears inside these
    // reclists (C+V English uses `-`, so refusing it keeps the two English
    // recording styles disjoint).
    if t.contains('-') {
        return None;
    }
    let tokens: Vec<String> = t
        .split('_')
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    if tokens.len() < 2 || !tokens.iter().all(|t| is_arpasing_token(t)) {
        return None;
    }
    // Two-token stems are only Arpasing when both tokens are vowels (the
    // vocal-fry pairs `aa_aa`, `ae_ae`, ...). A vowel+consonant pair
    // (`ae_ng`, `aa_r`) is a C+V English blend recording, and consonant
    // pairs do not occur in these reclists, so both are refused here to
    // keep the two English recording styles disjoint.
    if tokens.len() == 2 && !(ARPASING_VOWELS.contains(&tokens[0].as_str())
        && ARPASING_VOWELS.contains(&tokens[1].as_str()))
    {
        return None;
    }
    Some(tokens)
}

/// How strongly a bank's recording stems look like Arpasing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArpasingBankScore {
    /// Stems that parse as Arpasing streams (>= 2 vowel tokens or >= 3
    /// tokens of any phoneme class).
    pub matched: usize,
    /// Unambiguously Arpasing stems: >= 4 tokens (word streams and vowel
    /// chains). Short vowel pairs (`aa_aa` vocal fries) are ambiguous with
    /// small C+V additions, so they cannot carry a detection alone.
    pub strong: usize,
    /// All non-empty stems considered.
    pub total: usize,
}

/// Score a bank's recording stems for Arpasing detection. The caller applies
/// the thresholds.
pub fn arpasing_bank_score(stems: &[&str]) -> ArpasingBankScore {
    let mut score = ArpasingBankScore {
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
        if let Some(tokens) = parse_arpasing_stem(t) {
            score.matched += 1;
            if tokens.len() >= 4 {
                score.strong += 1;
            }
        }
    }
    score
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_reclist_streams() {
        // Real lines from the Cadlaxa word-based Arpasing reclist.
        let vv = parse_arpasing_stem("aa_aa_iy_aa_er_aa").unwrap();
        assert_eq!(vv, ["aa", "aa", "iy", "aa", "er", "aa"]);
        let words =
            parse_arpasing_stem("p_aa_r_k_d_aa_r_y_aa_l_k_aa_r_v_w_aa_ch_l_aa_r_jh").unwrap();
        assert_eq!(words.len(), 21);
        assert_eq!(words[0], "p");
        assert_eq!(words[20], "jh");
        let extras = parse_arpasing_stem("ch_ae_d_ch_ow_k_ch_uw_ch_aw_dx_er_ch_uh_k").unwrap();
        assert_eq!(extras.len(), 15);
    }

    #[test]
    fn rejects_non_arpasing_stems() {
        // Japanese VCV dedicated file names (romaji five are not tokens).
        assert!(parse_arpasing_stem("a_a_i_a_u").is_none());
        // Japanese mora sequences (kana, `-` separators).
        assert!(parse_arpasing_stem("ka-ki-ku-ke-ko").is_none());
        assert!(parse_arpasing_stem("a_ka").is_none());
        // C+V English stems: `-` separators, `sil`, single phonemes.
        assert!(parse_arpasing_stem("b-ax-b").is_none());
        assert!(parse_arpasing_stem("b_ax_b_sil_b_iy_b").is_none());
        assert!(parse_arpasing_stem("aa").is_none());
        assert!(parse_arpasing_stem("br").is_none());
        // A 2-token vowel-consonant pair is a C+V English blend, not an
        // Arpasing stream; vowel-vowel pairs (vocal fries) do parse.
        assert!(parse_arpasing_stem("aa_r").is_none());
        assert!(parse_arpasing_stem("ae_ng").is_none());
        assert!(parse_arpasing_stem("aa_aa").is_some());
    }

    #[test]
    fn scores_banks_by_token_count() {
        let arpasing = [
            "aa_aa_iy_aa_er_aa",
            "p_aa_r_k_d_aa_r_y_aa_l_k_aa_r_v_w_aa_ch_l_aa_r_jh",
            "aa_aa",
            "z_aa_n_ch_aa_r_m_f_aa_r_g_aa_t_hh_aa_r_t_t_aa_n",
        ];
        let s = arpasing_bank_score(&arpasing);
        assert_eq!(s.total, 4);
        assert_eq!(s.matched, 4);
        assert_eq!(s.strong, 3);

        let cv_english = ["b-ax-b", "b_ax_b_sil_b_iy_b", "aa", "aa-r", "ae_ng", "ar", "br"];
        let s = arpasing_bank_score(&cv_english);
        assert_eq!(s.matched, 0);
        assert_eq!(s.strong, 0);

        let japanese = ["ka", "a_ka", "かきくけこ", "a k"];
        let s = arpasing_bank_score(&japanese);
        assert_eq!(s.matched, 0);
        assert_eq!(s.total, 4);
    }
}
