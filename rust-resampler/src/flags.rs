//! UTAU / Moresampler flag string parser.
//!
//! The parser mirrors the flag grammar of OpenMoresampler (`flag.c`):
//! a flag is a one- or two-character tag followed by an optional signed number.
//! Unknown tags are accepted and ignored so that foreign flags (B0, H0, ...)
//! never abort synthesis.

use std::collections::HashMap;

pub const FLG_G: usize = 0;
pub const FLG_T: usize = 1;
pub const FLG_Y: usize = 2;
pub const FLG_E: usize = 3;
pub const FLG_B: usize = 4;
pub const FLG_A: usize = 5;
pub const FLG_P: usize = 6;
pub const FLG_U: usize = 7;
pub const FLG_MT: usize = 8;
pub const FLG_MB: usize = 9;
pub const FLG_MD: usize = 10;
pub const FLG_MM: usize = 11;
pub const FLG_MS: usize = 12;
pub const FLG_ME: usize = 13;
pub const FLG_MO: usize = 14;
pub const FLG_MR: usize = 15;
pub const FLG_MC: usize = 16;
pub const FLG_MG: usize = 17;
pub const FLG_MD2: usize = 18; // "MD" (distortion)
pub const FLG__M: usize = 19;
pub const FLG_ME2: usize = 20; // "Me" (extension method 2)
pub const FLG__F: usize = 21;
#[allow(dead_code)]
pub const FLG__O: usize = 22;
pub const FLG__S: usize = 23;
pub const FLG_MP: usize = 24;
/// OpenUtau expression flags (not part of the original Moresampler table):
/// `B` = breathiness (0..100) and `H` = low-pass amount (0..100).
pub const FLG_BREATH: usize = 25;
pub const FLG_LPF: usize = 26;
pub const FLG_COUNT: usize = 27;

/// First 25 entries must match the names[] table in OpenMoresampler's
/// flag.c (meta flag tables and `moreconfig.txt` rely on those indices).
pub const FLAG_NAMES: [&str; FLG_COUNT] = [
    "g", "t", "Y", "e", "b", "A", "P", "u", "Mt", "Mb", "Md", "Mm", "Ms", "ME", "Mo",
    "Mr", "MC", "MG", "MD", "_m", "Me", "_f", "_o", "_s", "Mp", "B", "H",
];

#[derive(Clone, Debug)]
pub struct FlagTable {
    pub values: [f32; FLG_COUNT],
    /// 0 = unset, 1 = set through a meta flag, 2 = set explicitly.
    pub set: [u8; FLG_COUNT],
}

impl Default for FlagTable {
    fn default() -> Self {
        let mut t = FlagTable {
            values: [0.0; FLG_COUNT],
            set: [0; FLG_COUNT],
        };
        // Defaults used by resampler_args.c before parsing the flag string.
        t.values[FLG_MM] = 100.0;
        t.values[FLG_P] = 86.0;
        t
    }
}

impl FlagTable {
    pub fn apply(&mut self, src: &FlagTable, scale: f64) {
        // Mirrors flag_apply() in flag.c. `scale == 100000` is the sentinel
        // for "copy unset entries without scaling".
        if (scale - 100000.0).abs() < 1e-6 {
            for i in 0..FLG_COUNT {
                if src.set[i] != 0 && self.set[i] == 0 {
                    self.values[i] = src.values[i];
                    self.set[i] = 2;
                }
            }
            return;
        }
        for i in 0..FLG_COUNT {
            if src.set[i] == 0 {
                continue;
            }
            if self.set[i] == 0 || self.set[i] == 1 {
                self.values[i] =
                    (src.values[i] as f64 * scale * 0.01 + self.values[i] as f64) as f32;
                if self.set[i] == 0 {
                    self.set[i] = 1;
                }
            }
        }
    }
}

/// Parse a UTAU flag string into `table`, resolving meta flags through `meta`.
pub fn parse_flags(table: &mut FlagTable, src: &str, meta: &HashMap<i32, FlagTable>) {
    let s = src.as_bytes();
    let len = s.len() as isize;
    if len <= 0 {
        return;
    }
    let mut i: isize = 0;
    while i < len {
        let c = s[i as usize] as char;
        let mut tag = String::new();
        let mut meta_idx: Option<i32> = None;

        if c == '_' {
            i += 1;
            if i >= len {
                return;
            }
            tag.push('_');
            tag.push(s[i as usize] as char);
            i += 1;
        } else if c == '/' {
            // Slash form carries no numeric argument in the original parser.
            i += 1;
            if i >= len {
                return;
            }
            continue;
        } else {
            tag.push(c);
            i += 1;
            if c == 'M' && i < len && (s[i as usize] as char).is_ascii_digit() {
                let mut j = i;
                while j < len && (s[j as usize] as char).is_ascii_digit() {
                    j += 1;
                }
                let digits: String = s[i as usize..j as usize]
                    .iter()
                    .map(|&b| b as char)
                    .collect();
                meta_idx = Some(digits.parse::<i32>().unwrap_or(0));
                i = j;
                if i < len && s[i as usize] == b'.' {
                    i += 1;
                }
                tag.clear();
                tag.push('M');
            } else if c == 'M' && i < len {
                let c2 = s[i as usize] as char;
                if c2 != '+' && c2 != '-' && !c2.is_ascii_digit() && c2 != '.' {
                    tag.push(c2);
                    i += 1;
                }
            }
        }

        // Optional signed number.
        let num_start = i;
        if i < len {
            let ch = s[i as usize] as char;
            if ch == '+' || ch == '-' {
                i += 1;
            }
            while i < len {
                let d = s[i as usize] as char;
                if d.is_ascii_digit() || d == '.' {
                    i += 1;
                } else {
                    break;
                }
            }
        }
        let num_str: String = s[num_start as usize..i as usize]
            .iter()
            .map(|&b| b as char)
            .collect();
        let has_num = !num_str.is_empty();
        let mut v = if has_num {
            num_str.parse::<f64>().unwrap_or(0.0)
        } else {
            0.0
        };
        if !v.is_finite() {
            v = 0.0;
        }
        v = v.clamp(-10000.0, 10000.0);

        if let Some(idx) = meta_idx {
            if let Some(src_tbl) = meta.get(&idx) {
                let scale = if has_num { v } else { 100000.0 };
                table.apply(src_tbl, scale);
            }
            continue;
        }

        if let Some(k) = FLAG_NAMES.iter().position(|&n| n == tag) {
            // Original flags keep the first occurrence (flag.c). The OpenUtau
            // expression flags B/H are not known to the C core, so allow a
            // later occurrence to override an earlier default such as `B0`.
            if table.set[k] == 0 || k >= FLG_BREATH {
                table.values[k] = v as f32;
                table.set[k] = 2;
            }
        }
    }
}

/// Fully decoded and clamped flag values, mirroring `resampler_args`.
#[derive(Clone, Debug)]
pub struct Flags {
    /// Original flag string, kept for diagnostics.
    #[allow(dead_code)]
    pub raw: String,
    pub g: f32,
    pub t: f32,
    /// C `y` flag (pitch-correction strength); retained for parity.
    #[allow(dead_code)]
    pub y: f32,
    pub e: i32,
    pub b: f32,
    pub a: f32,
    pub p: f32,
    /// C `u` flag (unvoiced consonant handling); retained for parity.
    #[allow(dead_code)]
    pub u: bool,
    pub mt: f32,
    pub mb: f32,
    pub md: f32,
    pub mm: f32,
    pub ms: i32,
    pub me: f32,
    pub mo: f32,
    pub mr: f32,
    pub mc: f32,
    pub mg: f32,
    pub md2: f32,
    pub mp: f32,
    pub modulation_override: Option<f32>,
    pub skip_llsm: bool,
    pub pitch_scale: f32,
    /// OpenUtau `B` flag: breathiness 0..100.
    pub breath: f32,
    /// OpenUtau `H` flag: low-pass amount 0..100 (0 = off).
    pub lowpass: f32,
}

impl Default for Flags {
    fn default() -> Self {
        Flags::from_table(&FlagTable::default(), "")
    }
}

impl Flags {
    pub fn from_table(t: &FlagTable, raw: &str) -> Self {
        let v = &t.values;
        let set_slot = |k: usize| t.set[k] != 0;
        let clamp = |x: f32, lo: f32, hi: f32| x.max(lo).min(hi);
        let e = if set_slot(FLG_E) {
            1
        } else if set_slot(FLG_ME2) {
            -1
        } else {
            0
        };
        let ms = {
            let r = (v[FLG_MS] as f64).round().clamp(0.0, 10.0);
            r as i32
        };
        Flags {
            raw: raw.to_string(),
            g: clamp(v[FLG_G], -100.0, 100.0),
            t: clamp(v[FLG_T], -1200.0, 1200.0),
            y: v[FLG_Y],
            e,
            b: v[FLG_B].min(100.0).max(-19.999999),
            a: clamp(v[FLG_A], -100.0, 100.0),
            p: clamp(v[FLG_P], 0.0, 100.0),
            u: set_slot(FLG_U),
            mt: clamp(v[FLG_MT], -100.0, 100.0),
            mb: clamp(v[FLG_MB], -100.0, 100.0),
            md: clamp(v[FLG_MD], -100.0, 100.0),
            mm: clamp(v[FLG_MM], 0.0, 100.0),
            ms,
            me: clamp(v[FLG_ME], -100.0, 100.0),
            mo: clamp(v[FLG_MO], -100.0, 100.0),
            mr: clamp(v[FLG_MR], -100.0, 100.0),
            mc: clamp(v[FLG_MC], 0.0, 100.0),
            mg: clamp(v[FLG_MG], 0.0, 100.0),
            md2: clamp(v[FLG_MD2], 0.0, 100.0),
            mp: clamp(v[FLG_MP], 0.0, 100.0),
            modulation_override: if set_slot(FLG__M) { Some(v[FLG__M]) } else { None },
            skip_llsm: set_slot(FLG__F),
            pitch_scale: v[FLG__S],
            breath: clamp(if set_slot(FLG_BREATH) { v[FLG_BREATH] } else { 0.0 }, 0.0, 100.0),
            lowpass: clamp(if set_slot(FLG_LPF) { v[FLG_LPF] } else { 0.0 }, 0.0, 100.0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_default_openutau_flags() {
        let mut t = FlagTable::default();
        parse_flags(&mut t, "g0B0H0P86", &HashMap::new());
        let f = Flags::from_table(&t, "g0B0H0P86");
        assert_eq!(f.g, 0.0);
        assert_eq!(f.p, 86.0);
        assert_eq!(f.mm, 100.0);
    }

    #[test]
    fn parses_signed_and_multi_letter_flags() {
        let mut t = FlagTable::default();
        parse_flags(&mut t, "g-20t+35Mt80Mb-50Me_s2.5P100", &HashMap::new());
        let f = Flags::from_table(&t, "");
        assert_eq!(f.g, -20.0);
        assert_eq!(f.t, 35.0);
        assert_eq!(f.mt, 80.0);
        assert_eq!(f.mb, -50.0);
        assert_eq!(f.e, -1);
        assert_eq!(f.pitch_scale, 2.5);
        assert_eq!(f.p, 100.0);
    }

    #[test]
    fn parses_openutau_expression_flags() {
        let mut t = FlagTable::default();
        parse_flags(&mut t, "g0B45H30P86Mb-20", &HashMap::new());
        let f = Flags::from_table(&t, "");
        assert_eq!(f.breath, 45.0);
        assert_eq!(f.lowpass, 30.0);
        assert_eq!(f.p, 86.0);
        assert_eq!(f.mb, -20.0);
        // `H0` must not be mistaken for the low-pass flag when unset.
        let mut t2 = FlagTable::default();
        parse_flags(&mut t2, "g0B0H0P86", &HashMap::new());
        let f2 = Flags::from_table(&t2, "");
        assert_eq!(f2.breath, 0.0);
        assert_eq!(f2.lowpass, 0.0);
        // A later B/H value overrides an earlier default (OpenUtau appends
        // expression flags after `g0B0H0P86`).
        let mut t3 = FlagTable::default();
        parse_flags(&mut t3, "g0B0H0P86B80H40", &HashMap::new());
        let f3 = Flags::from_table(&t3, "");
        assert_eq!(f3.breath, 80.0);
        assert_eq!(f3.lowpass, 40.0);
    }
}
