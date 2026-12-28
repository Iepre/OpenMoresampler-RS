//! Japanese mora (kana/romaji) helpers used by the native Rust otogen.
//!
//! The compact kana table covers the standard Japanese mora used by UTAU
//! voicebanks so that CV/VCV/CVVC aliases can be expanded from filenames or
//! `index.csv` aliases without an external dictionary.

pub const VOWELS: [&str; 5] = ["a", "i", "u", "e", "o"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Script {
    Romaji,
    Hiragana,
    Katakana,
    /// Kunrei-shiki romanisation (`si`, `ti`, `tu`, `hu`, `zi`, `sya`, ...).
    Kunrei,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mora {
    pub romaji: String,
    pub kana: String,
    pub consonant: String,
    pub vowel: Option<String>,
}

impl Mora {
    pub fn has_consonant(&self) -> bool {
        !self.consonant.is_empty()
    }

    pub fn vowel(&self) -> Option<&str> {
        self.vowel.as_deref()
    }

    /// Katakana spelling of this mora (`か` -> `カ`, `ゔ` -> `ヴ`).
    pub fn katakana(&self) -> String {
        kana_to_katakana(&self.kana)
    }

    /// Kunrei-shiki romanisation (`し` -> `si`, `ちゃ` -> `tya`, `ふ` -> `hu`).
    pub fn kunrei(&self) -> String {
        if let Some((_, ro)) = KUNREI_OVERRIDES.iter().find(|(ka, _)| *ka == self.kana) {
            return (*ro).to_string();
        }
        self.romaji.clone()
    }

    pub fn display(&self, script: Script) -> String {
        match script {
            Script::Romaji => self.romaji.clone(),
            Script::Hiragana => self.kana.clone(),
            Script::Katakana => self.katakana(),
            Script::Kunrei => self.kunrei(),
        }
    }
}

pub fn kana_to_hiragana(s: &str) -> String {
    s.chars()
        .map(|c| {
            let u = c as u32;
            if (0x30A1..=0x30F6).contains(&u) {
                char::from_u32(u - 0x60).unwrap_or(c)
            } else {
                c
            }
        })
        .collect()
}

/// Convert hiragana to katakana (already-katakana characters are kept).
pub fn kana_to_katakana(s: &str) -> String {
    s.chars()
        .map(|c| {
            let u = c as u32;
            if (0x3041..=0x3096).contains(&u) || (0x309D..=0x309E).contains(&u) {
                char::from_u32(u + 0x60).unwrap_or(c)
            } else {
                c
            }
        })
        .collect()
}

/// Standard Hepburn spellings take precedence over literal romanisation
/// aliases from the table (`fu` -> `ふ`, `wo` -> `を`, `ja/ju/je/jo` ->
/// `じゃ/じゅ/じぇ/じょ`). Extended-row spellings (`ti` -> `てぃ`, `di` -> `でぃ`,
/// `si` -> `すぃ`, `zi` -> `ずぃ`, `tu` -> `てぅ`, `du` -> `でぅ`) resolve
/// directly from `JP_MORA_TABLE`.
const ROMAJI_OVERRIDES: &[(&str, &str)] = &[
    ("fu", "ふ"),
    ("wo", "を"),
    // Hepburn `ja/ju/je/jo` are the common spellings of じゃ/じゅ/じぇ/じょ.
    ("ja", "じゃ"),
    ("ju", "じゅ"),
    ("je", "じぇ"),
    ("jo", "じょ"),
];

/// Preferred romaji spellings when converting kana to romaji.
const KANA_OVERRIDES: &[(&str, &str)] = &[
    ("し", "shi"),
    ("ち", "chi"),
    ("つ", "tsu"),
    ("ふ", "fu"),
    ("じ", "ji"),
    ("ぢ", "di"),
    // `du` now names the extended-row でぅ, so づ uses `dzu` to stay unique.
    ("づ", "dzu"),
    ("を", "wo"),
    ("ゐ", "wi"),
    ("ゑ", "we"),
    ("いぇ", "ye"),
    ("じゃ", "ja"),
    ("じゅ", "ju"),
    ("じぇ", "je"),
    ("じょ", "jo"),
];

/// Kunrei-shiki romanisation used by some UTAU banks (`si`, `ti`, `tu`, `hu`,
/// `zi`, `sya`, `tya`, `zya`, ...). Unlisted kana keep their Hepburn spelling.
const KUNREI_OVERRIDES: &[(&str, &str)] = &[
    ("し", "si"),
    ("ち", "ti"),
    ("つ", "tu"),
    ("ふ", "hu"),
    ("じ", "zi"),
    ("ぢ", "di"),
    ("づ", "du"),
    ("を", "wo"),
    ("しゃ", "sya"),
    ("しゅ", "syu"),
    ("しぇ", "sye"),
    ("しょ", "syo"),
    ("じゃ", "zya"),
    ("じゅ", "zyu"),
    ("じぇ", "zye"),
    ("じょ", "zyo"),
    ("ちゃ", "tya"),
    ("ちゅ", "tyu"),
    ("ちぇ", "tye"),
    ("ちょ", "tyo"),
    ("ぢゃ", "dya"),
    ("ぢゅ", "dyu"),
    ("ぢぇ", "dye"),
    ("ぢょ", "dyo"),
    ("てぃ", "thi"),
    ("てぇ", "the"),
    ("てゃ", "tha"),
    ("てゅ", "thu"),
    ("てょ", "tho"),
    ("でぃ", "dhi"),
    ("でぇ", "dhe"),
    ("でゃ", "dha"),
    ("でゅ", "dhu"),
    ("でょ", "dho"),
    ("てぅ", "twu"),
    ("とぅ", "twu"),
    ("でぅ", "dwu"),
    ("どぅ", "dwu"),
    ("いぇ", "ye"),
    ("うぉ", "uo"),
];

fn romaji_to_kana(r: &str) -> Option<&'static str> {
    if let Some((_, k)) = ROMAJI_OVERRIDES.iter().find(|(ro, _)| *ro == r) {
        return Some(*k);
    }
    JP_MORA_TABLE
        .iter()
        .find(|(ro, _)| *ro == r)
        .map(|(_, k)| *k)
}

fn kana_to_romaji(k: &str) -> Option<&'static str> {
    let h = kana_to_hiragana(k);
    if let Some((_, ro)) = KANA_OVERRIDES.iter().find(|(ka, _)| *ka == h) {
        return Some(*ro);
    }
    JP_MORA_TABLE
        .iter()
        .find(|(_, ka)| kana_to_hiragana(ka) == h)
        .map(|(ro, _)| *ro)
}

/// Convert a single vowel token (romaji `a/i/u/e/o` or kana `あ/い/う/え/お`,
/// katakana accepted) to its romaji vowel.
pub fn vowel_from_token(token: &str) -> Option<&'static str> {
    let t = token.trim();
    if t.is_empty() {
        return None;
    }
    if t.is_ascii() {
        let l = t.to_ascii_lowercase();
        return VOWELS.iter().copied().find(|v| *v == l);
    }
    let h = kana_to_hiragana(t);
    let r = kana_to_romaji(&h)?;
    VOWELS.iter().copied().find(|v| *v == r)
}

pub fn vowel_text(vowel: &str, script: Script) -> String {
    match script {
        Script::Romaji | Script::Kunrei => vowel.to_string(),
        Script::Hiragana => romaji_to_kana(vowel).unwrap_or(vowel).to_string(),
        Script::Katakana => {
            kana_to_katakana(romaji_to_kana(vowel).unwrap_or(vowel))
        }
    }
}

fn build_from_romaji(romaji: &str) -> Option<Mora> {
    let kana = kana_to_hiragana(romaji_to_kana(romaji)?);
    let (consonant, vowel) = if romaji == "n" {
        ("n".to_string(), None)
    } else if romaji.chars().count() >= 2
        && romaji
            .chars()
            .all(|c| VOWELS.contains(&c.to_string().as_str()))
    {
        // Long-vowel / diphthong glides (`aa`, `ei`, `ou`, ...): the whole
        // token is vocalic, so the mora is vowel-only like あ/い/う.
        let last_s = romaji.chars().last()?.to_string();
        ("".to_string(), Some(last_s))
    } else {
        let last = romaji.chars().last()?;
        let last_s = last.to_string();
        if !VOWELS.contains(&last_s.as_str()) {
            return None;
        }
        let clen = romaji.len() - last.len_utf8();
        (romaji[..clen].to_string(), Some(last_s))
    };
    Some(Mora {
        romaji: romaji.to_string(),
        kana: kana.to_string(),
        consonant,
        vowel,
    })
}

/// Parse a `consonant vowel` pair (`k a`, `sh i`, `ky a`) into a mora while
/// keeping the explicit consonant spelling for CVVC phoneme aliases.
fn parse_consonant_vowel(c: &str, v: &str) -> Option<Mora> {
    if c == "-" || vowel_from_token(c).is_some() {
        return None;
    }
    if !c.chars().all(|ch| ch.is_ascii_alphabetic()) {
        return None;
    }
    let c_low = c.to_ascii_lowercase();
    let v_norm = vowel_from_token(v)?;
    let romaji = format!("{}{}", c_low, v_norm);
    let mut m = build_from_romaji(&romaji)?;
    m.consonant = c_low;
    m.vowel = Some(v_norm.to_string());
    Some(m)
}

/// Parse a single Japanese mora from a romaji, hiragana/katakana or
/// `consonant vowel` (CVVC phoneme) alias. VCV-shaped aliases such as
/// `a ka`, `- か` or `a k a` are rejected by this function.
pub fn parse_mora(alias: &str) -> Option<Mora> {
    let alias = alias.trim();
    if alias.is_empty() {
        return None;
    }
    let tokens: Vec<&str> = alias.split_whitespace().collect();
    match tokens.len() {
        1 => {
            let tok = tokens[0];
            if tok.chars().all(|c| c.is_ascii_alphabetic()) {
                let lower = tok.to_ascii_lowercase();
                build_from_romaji(&lower)
            } else {
                let h = kana_to_hiragana(tok);
                let r = kana_to_romaji(&h)?;
                let mut m = build_from_romaji(r)?;
                m.kana = h;
                Some(m)
            }
        }
        2 => parse_consonant_vowel(tokens[0], tokens[1]),
        _ => None,
    }
}

/// A VCV-shaped alias split into its preceding sound and current mora.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VcvAlias {
    /// Canonical preceding sound: `-`, `n`, or a vowel (`a`/`i`/`u`/`e`/`o`).
    pub prev: String,
    pub mora: Mora,
    /// True when the source used the 3-token phoneme form (`a k a`, `- k a`).
    pub phoneme_form: bool,
}

/// Normalise a preceding-sound token used by VCV aliases: `-`, `n`, or a
/// vowel written in romaji, hiragana, or katakana (`を` also counts as `o`
/// when used as the preceding vowel).
pub fn vcv_prev(token: &str) -> Option<String> {
    let t = token.trim();
    if t == "-" {
        return Some("-".to_string());
    }
    if t.eq_ignore_ascii_case("n") || t == "ん" || t == "ン" {
        return Some("n".to_string());
    }
    if t == "を" || t == "ヲ" {
        return Some("o".to_string());
    }
    vowel_from_token(t).map(|v| v.to_string())
}

/// Parse a VCV-shaped alias into `(previous sound, current mora)`.
///
/// Accepted forms:
/// - whitespace aliases: `a ka`, `- か`, `n ka`, `a k a`, `- k a`
/// - filename separators: `a_ka`, `_ka` (`- ka`), `n_ka`, `a-ka`, `-ka`
///
/// Single CV aliases (`ka`, `k a`, `a -`) return `None`.
pub fn parse_vcv_alias(alias: &str) -> Option<VcvAlias> {
    let alias = alias.trim();
    if alias.is_empty() {
        return None;
    }
    let tokens: Vec<&str> = alias.split_whitespace().collect();
    match tokens.len() {
        2 => {
            let prev = vcv_prev(tokens[0])?;
            let mora = parse_mora(tokens[1])?;
            Some(VcvAlias {
                prev,
                mora,
                phoneme_form: false,
            })
        }
        3 => {
            let prev = vcv_prev(tokens[0])?;
            let mora = parse_consonant_vowel(tokens[1], tokens[2])?;
            Some(VcvAlias {
                prev,
                mora,
                phoneme_form: true,
            })
        }
        1 => {
            let raw = tokens[0];
            if let Some((left, right)) = raw.split_once('_') {
                if right.is_empty() || right.contains('_') {
                    return None;
                }
                let prev = if left.is_empty() {
                    "-".to_string()
                } else {
                    vcv_prev(left)?
                };
                let mora = parse_mora(right)?;
                return Some(VcvAlias {
                    prev,
                    mora,
                    phoneme_form: false,
                });
            }
            if let Some(rest) = raw.strip_prefix('-') {
                if rest.is_empty() || rest.starts_with('-') {
                    return None;
                }
                let mora = parse_mora(rest)?;
                return Some(VcvAlias {
                    prev: "-".to_string(),
                    mora,
                    phoneme_form: false,
                });
            }
            if let Some((left, right)) = raw.split_once('-') {
                if right.is_empty() || right.contains('-') {
                    return None;
                }
                let prev = vcv_prev(left)?;
                let mora = parse_mora(right)?;
                return Some(VcvAlias {
                    prev,
                    mora,
                    phoneme_form: false,
                });
            }
            None
        }
        _ => None,
    }
}

static JP_MORA_TABLE: &[(&str, &str)] = &[
    ("a", "あ"),
    ("i", "い"),
    ("u", "う"),
    ("e", "え"),
    ("o", "お"),
    ("n", "ん"),
    ("ka", "か"),
    ("ki", "き"),
    ("ku", "く"),
    ("ke", "け"),
    ("ko", "こ"),
    ("sa", "さ"),
    ("si", "すぃ"),
    ("su", "す"),
    ("se", "せ"),
    ("so", "そ"),
    ("sha", "しゃ"),
    ("shi", "し"),
    ("shu", "しゅ"),
    ("she", "しぇ"),
    ("sho", "しょ"),
    ("sya", "しゃ"),
    ("syu", "しゅ"),
    ("sye", "しぇ"),
    ("syo", "しょ"),
    ("cha", "ちゃ"),
    ("chi", "ち"),
    ("chu", "ちゅ"),
    ("che", "ちぇ"),
    ("cho", "ちょ"),
    ("tsa", "つぁ"),
    ("tsi", "つぃ"),
    ("tsu", "つ"),
    ("tse", "つぇ"),
    ("tso", "つぉ"),
    ("ta", "た"),
    ("ti", "てぃ"),
    ("tu", "てぅ"),
    ("te", "て"),
    ("to", "と"),
    ("na", "な"),
    ("ni", "に"),
    ("nu", "ぬ"),
    ("ne", "ね"),
    ("no", "の"),
    ("ha", "は"),
    ("hi", "ひ"),
    ("hu", "ふ"),
    ("he", "へ"),
    ("ho", "ほ"),
    ("fa", "ふぁ"),
    ("fi", "ふぃ"),
    ("fu", "ふぅ"),
    ("fe", "ふぇ"),
    ("fo", "ふぉ"),
    ("ma", "ま"),
    ("mi", "み"),
    ("mu", "む"),
    ("me", "め"),
    ("mo", "も"),
    ("ya", "や"),
    ("yi", "やぃ"),
    ("yu", "ゆ"),
    ("ye", "やぇ"),
    ("yae", "やぇ"),
    ("yo", "よ"),
    ("ra", "ら"),
    ("ri", "り"),
    ("ru", "る"),
    ("re", "れ"),
    ("ro", "ろ"),
    ("la", "らぁ"),
    ("li", "りぃ"),
    ("lu", "るぅ"),
    ("le", "れぇ"),
    ("lo", "ろぉ"),
    ("rra", "らら"),
    ("rri", "りり"),
    ("rru", "るる"),
    ("rre", "れれ"),
    ("rro", "ろろ"),
    ("wa", "わ"),
    ("wo", "を"),
    ("wi", "うぃ"),
    ("wu", "うぅ"),
    ("we", "うぇ"),
    ("ga", "が"),
    ("gi", "ぎ"),
    ("gu", "ぐ"),
    ("ge", "げ"),
    ("go", "ご"),
    ("ja", "じぁ"),
    ("ji", "じ"),
    ("ju", "じぅ"),
    ("je", "ぢぇ"),
    ("jo", "じぉ"),
    ("jya", "じゃ"),
    ("jyi", "じぃ"),
    ("jyu", "じゅ"),
    ("jye", "じぇ"),
    ("jyo", "じょ"),
    ("zya", "じゃ"),
    ("zyu", "じゅ"),
    ("zye", "じぇ"),
    ("zyo", "じょ"),
    ("za", "ざ"),
    ("zi", "ずぃ"),
    ("zu", "ず"),
    ("ze", "ぜ"),
    ("zo", "ぞ"),
    ("da", "だ"),
    ("di", "でぃ"),
    ("du", "でぅ"),
    ("de", "で"),
    ("do", "ど"),
    ("ba", "ば"),
    ("bi", "び"),
    ("bu", "ぶ"),
    ("be", "べ"),
    ("bo", "ぼ"),
    ("va", "ヴぁ"),
    ("vi", "ヴぃ"),
    ("vu", "ヴ"),
    ("ve", "ヴぇ"),
    ("vo", "ヴぉ"),
    ("pa", "ぱ"),
    ("pi", "ぴ"),
    ("pu", "ぷ"),
    ("pe", "ぺ"),
    ("po", "ぽ"),
    ("kya", "きゃ"),
    ("kyi", "きぃ"),
    ("kyu", "きゅ"),
    ("kye", "きぇ"),
    ("kyo", "きょ"),
    ("tya", "ちゃ"),
    ("tyi", "ちぃ"),
    ("tyu", "ちゅ"),
    ("tye", "ちぇ"),
    ("tyo", "ちょ"),
    ("tha", "てゃ"),
    ("thi", "てぃ"),
    ("thu", "てゅ"),
    ("the", "てぇ"),
    ("tho", "てょ"),
    ("dha", "でゃ"),
    ("dhi", "でぃ"),
    ("dhu", "でゅ"),
    ("dhe", "でぇ"),
    ("dho", "でょ"),
    ("dya", "ぢゃ"),
    ("dyu", "ぢゅ"),
    ("dye", "ぢぇ"),
    ("dyo", "ぢょ"),
    ("nya", "にゃ"),
    ("nyi", "にぃ"),
    ("nyu", "にゅ"),
    ("nye", "にぇ"),
    ("nyo", "にょ"),
    ("hya", "ひゃ"),
    ("hyi", "ひぃ"),
    ("hyu", "ひゅ"),
    ("hye", "ひぇ"),
    ("hyo", "ひょ"),
    ("mya", "みゃ"),
    ("myi", "みぃ"),
    ("myu", "みゅ"),
    ("mye", "みぇ"),
    ("myo", "みょ"),
    ("rya", "りゃ"),
    ("ryi", "りぃ"),
    ("ryu", "りゅ"),
    ("rye", "りぇ"),
    ("ryo", "りょ"),
    ("rrya", "りりゃ"),
    ("rryi", "りりぃ"),
    ("rryu", "りりゅ"),
    ("rrye", "りりぇ"),
    ("rryo", "りりょ"),
    ("gya", "ぎゃ"),
    ("gyi", "ぎぃ"),
    ("gyu", "ぎゅ"),
    ("gye", "ぎぇ"),
    ("gyo", "ぎょ"),
    ("bya", "びゃ"),
    ("byi", "びぃ"),
    ("byu", "びゅ"),
    ("bye", "びぇ"),
    ("byo", "びょ"),
    ("pya", "ぴゃ"),
    ("pyi", "ぴぃ"),
    ("pyu", "ぴゅ"),
    ("pye", "ぴぇ"),
    ("pyo", "ぴょ"),
    // Extended sounds used by modern UTAU/OpenUtau reclists.
    ("uo", "うぉ"),
    ("kwa", "くぁ"),
    ("kwi", "くぃ"),
    ("kwe", "くぇ"),
    ("kwo", "くぉ"),
    ("gwa", "ぐぁ"),
    ("gwi", "ぐぃ"),
    ("gwe", "ぐぇ"),
    ("gwo", "ぐぉ"),
    ("twu", "とぅ"),
    ("dwu", "どぅ"),
    ("fya", "ふゃ"),
    ("fyu", "ふゅ"),
    ("fyo", "ふょ"),
    ("vya", "ゔゃ"),
    ("vyu", "ゔゅ"),
    ("vyo", "ゔょ"),
    ("fye", "ふぇ"),
    // Extended glide rows used by modern VCV reclists (すぁ, ずぁ, ぬぁ, ぶぁ,
    // ぷぁ, むぁ, るぁ, ... and their ぃ/ぅ/ぇ/ぉ siblings) plus the う-row
    // small set (`wha` follows the Windows IME spelling of うぁ).
    ("wha", "うぁ"),
    ("whi", "うぃ"),
    ("whu", "うぅ"),
    ("whe", "うぇ"),
    ("who", "うぉ"),
    ("oha", "おぁ"),
    ("swa", "すぁ"),
    ("swu", "すぅ"),
    ("swe", "すぇ"),
    ("swo", "すぉ"),
    ("zwa", "ずぁ"),
    ("zwu", "ずぅ"),
    ("zwe", "ずぇ"),
    ("zwo", "ずぉ"),
    ("tsyo", "つょ"),
    ("dza", "づぁ"),
    ("dzi", "づぃ"),
    ("dzu", "づ"),
    ("dze", "づぇ"),
    ("dzo", "づぉ"),
    ("nwa", "ぬぁ"),
    ("nwi", "ぬぃ"),
    ("nwu", "ぬぅ"),
    ("nwe", "ぬぇ"),
    ("nwo", "ぬぉ"),
    ("bwa", "ぶぁ"),
    ("bwi", "ぶぃ"),
    ("bwu", "ぶぅ"),
    ("bwe", "ぶぇ"),
    ("bwo", "ぶぉ"),
    ("pwa", "ぷぁ"),
    ("pwi", "ぷぃ"),
    ("pwu", "ぷぅ"),
    ("pwe", "ぷぇ"),
    ("pwo", "ぷぉ"),
    ("mwa", "むぁ"),
    ("mwi", "むぃ"),
    ("mwu", "むぅ"),
    ("mwe", "むぇ"),
    ("mwo", "むぉ"),
    ("rwa", "るぁ"),
    ("rwi", "るぃ"),
    ("rwu", "るぅ"),
    ("rwe", "るぇ"),
    ("rwo", "るぉ"),
    // Long-vowel / diphthong spellings used by mixed JP reclists.
    ("aa", "あぁ"),
    ("ei", "えぃ"),
    ("ou", "おぅ"),
];

fn is_kana_scalar(c: char) -> bool {
    let u = c as u32;
    matches!(
        u,
        0x3041..=0x3096 | 0x309D..=0x309E | 0x30A1..=0x30F6 | 0x30FD..=0x30FE
    )
}

fn is_small_kana(c: char) -> bool {
    let u = c as u32;
    matches!(
        u,
        0x3041
            | 0x3043
            | 0x3045
            | 0x3047
            | 0x3049
            | 0x3083
            | 0x3085
            | 0x3087
            | 0x308E
            | 0x3095
            | 0x3096
            | 0x30A1
            | 0x30A3
            | 0x30A5
            | 0x30A7
            | 0x30A9
            | 0x30E3
            | 0x30E5
            | 0x30E7
            | 0x30EE
            | 0x30F5
            | 0x30F6
    )
}

/// Split a separator-free kana string into individual moras by longest valid
/// mora match: a two-character yoon / extended sound (`きゃ`, `しぇ`, `ふぁ`,
/// `てぃ`, `うぉ`, ...) when its second character is a small kana, otherwise
/// one character. Doubled-kana aliases (`らら` = `rra`) are never matched as a
/// single mora here so `ららりらる` still splits into ら/ら/り/ら/る.
/// Returns `None` unless every character is kana and at least two moras result
/// (so a lone `か` or `きゃ` stays a single mora).
fn split_kana_sequence(s: &str) -> Option<Vec<Mora>> {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() < 2 || !chars.iter().all(|&c| is_kana_scalar(c)) {
        return None;
    }
    let mut moras = Vec::with_capacity(chars.len());
    let mut i = 0usize;
    while i < chars.len() {
        let mut matched: Option<(Mora, usize)> = None;
        if i + 1 < chars.len() && is_small_kana(chars[i + 1]) {
            let pair: String = chars[i..i + 2].iter().collect();
            if let Some(m) = parse_mora(&pair) {
                matched = Some((m, 2));
            }
        }
        if matched.is_none() {
            let one: String = std::iter::once(chars[i]).collect();
            if let Some(m) = parse_mora(&one) {
                matched = Some((m, 1));
            }
        }
        let (mora, step) = matched?;
        moras.push(mora);
        i += step;
    }
    if moras.len() >= 2 {
        Some(moras)
    } else {
        None
    }
}

/// Parse a multi-mora recording string separated by `-`, `_` or `/`, such as
/// `ka-ki-ku-ke-ko-ka-N-ka`, `a_a_i_a_u`, `ka/ki/ku`, or `か-き-く`.
///
/// Pure kana strings without separators are also split automatically by
/// longest valid mora (`かきくけこ` -> か/き/く/け/こ, `きょう` -> きょ/う).
/// A single leading separator before such a kana string is accepted as an
/// initial-transition marker (`_かきくけこ`), while a leading separator before
/// a single mora (`_ka`, `_か`, `_きゃ`) still returns `None` so dedicated VCV
/// entries keep their meaning.
///
/// Returns `None` if the string has trailing/empty segments, fewer than two
/// moras, or any segment that is not a valid mora token. Callers should check
/// [`parse_vcv_alias`] as well so dedicated VCV entries such as `-ka` or
/// `_shi` keep their VCV meaning.
pub fn parse_mora_sequence(alias: &str) -> Option<Vec<Mora>> {
    let trimmed = alias.trim();
    let is_sep = |c: char| c == '-' || c == '_' || c == '/';
    if !trimmed.contains(is_sep) {
        return split_kana_sequence(trimmed);
    }
    if let Some(first) = trimmed.chars().next() {
        if is_sep(first) {
            let rest = &trimmed[first.len_utf8()..];
            if rest.is_empty() || rest.contains(is_sep) {
                return None;
            }
            return split_kana_sequence(rest);
        }
    }
    if trimmed.ends_with(is_sep) {
        return None;
    }
    let parts: Vec<&str> = trimmed.split(is_sep).collect();
    if parts.len() < 2 {
        return None;
    }
    let mut moras = Vec::with_capacity(parts.len());
    for part in parts {
        let tok = part.trim();
        if tok.is_empty() || tok.chars().any(char::is_whitespace) {
            return None;
        }
        moras.push(parse_mora(tok)?);
    }
    Some(moras)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_vcv_shaped(alias: &str) -> bool {
        parse_vcv_alias(alias).is_some()
    }

    #[test]
    fn parses_romaji_kana_and_phoneme_mora() {
        let ka = parse_mora("ka").unwrap();
        assert_eq!(ka.kana, "か");
        assert_eq!(ka.consonant, "k");
        assert_eq!(ka.vowel(), Some("a"));
        assert_eq!(parse_mora("か").unwrap().romaji, "ka");
        assert_eq!(parse_mora("カ").unwrap().romaji, "ka");
        assert_eq!(parse_mora("k a").unwrap().romaji, "ka");
        assert_eq!(parse_mora("k あ").unwrap().kana, "か");
        // `n` is both the moraic nasal (single token) and the consonant of
        // the na-row (`n a` = な), while a VCV-shaped alias `n a` is parsed
        // separately by parse_vcv_alias.
        let na = parse_mora("n a").unwrap();
        assert_eq!(na.romaji, "na");
        assert_eq!(na.kana, "な");
        assert_eq!(na.consonant, "n");
        assert_eq!(na.vowel(), Some("a"));
        assert_eq!(parse_mora("n あ").unwrap().kana, "な");
        let sha = parse_mora("sha").unwrap();
        assert_eq!(sha.consonant, "sh");
        assert_eq!(sha.vowel(), Some("a"));
        // Canonical Hepburn tokens (shi/chi/tsu/ji/...) keep their own kana;
        // the `si/ti/tu/zi/di/du` spellings resolve to the extended-row sounds
        // (すぃ/てぃ/てぅ/ずぃ/でぃ/でぅ) directly from the table.
        for (romaji, kana, cons) in [
            ("si", "すぃ", "s"),
            ("shi", "し", "sh"),
            ("chi", "ち", "ch"),
            ("ti", "てぃ", "t"),
            ("tu", "てぅ", "t"),
            ("tsu", "つ", "ts"),
            ("fu", "ふ", "f"),
            ("hu", "ふ", "h"),
            ("zi", "ずぃ", "z"),
            ("ji", "じ", "j"),
            ("di", "でぃ", "d"),
            ("du", "でぅ", "d"),
            ("wo", "を", "w"),
        ] {
            let m = parse_mora(romaji).unwrap_or_else(|| panic!("{} should parse", romaji));
            assert_eq!(m.kana, kana, "{} kana", romaji);
            assert_eq!(m.consonant, cons, "{} consonant", romaji);
        }
        assert_eq!(parse_mora("し").unwrap().romaji, "shi");
        assert_eq!(parse_mora("ち").unwrap().romaji, "chi");
        assert_eq!(parse_mora("つ").unwrap().romaji, "tsu");
        assert_eq!(parse_mora("ふ").unwrap().romaji, "fu");
        assert_eq!(parse_mora("を").unwrap().romaji, "wo");
        for (romaji, kana, cons) in [
            ("ja", "じゃ", "j"),
            ("ju", "じゅ", "j"),
            ("je", "じぇ", "j"),
            ("jo", "じょ", "j"),
        ] {
            let m = parse_mora(romaji).unwrap_or_else(|| panic!("{} should parse", romaji));
            assert_eq!(m.kana, kana, "{} kana", romaji);
            assert_eq!(m.consonant, cons, "{} consonant", romaji);
            let back = parse_mora(kana).unwrap_or_else(|| panic!("{} should parse", kana));
            assert_eq!(back.romaji, romaji, "{} romaji", kana);
        }
        assert_eq!(parse_mora("ヴ").unwrap().kana, "ゔ");
        assert_eq!(parse_mora("ゔ").unwrap().romaji, "vu");
        let a = parse_mora("a").unwrap();
        assert!(!a.has_consonant());
        assert_eq!(a.kana, "あ");
        let n = parse_mora("n").unwrap();
        assert_eq!(n.kana, "ん");
        assert!(n.vowel().is_none());
        assert!(parse_mora("hello").is_none());
        assert!(parse_mora("a ka").is_none());
        assert!(parse_mora("- k").is_none());
    }

    #[test]
    fn detects_vcv_shaped_and_vowel_tokens() {
        assert!(is_vcv_shaped("a ka"));
        assert!(is_vcv_shaped("- か"));
        assert!(is_vcv_shaped("a k a"));
        assert!(is_vcv_shaped("- k a"));
        assert!(is_vcv_shaped("あ か"));
        assert!(is_vcv_shaped("n ka"));
        assert!(is_vcv_shaped("ん か"));
        assert!(is_vcv_shaped("a_ka"));
        assert!(is_vcv_shaped("_ka"));
        assert!(is_vcv_shaped("n_ka"));
        assert!(is_vcv_shaped("a-ka"));
        assert!(is_vcv_shaped("-ka"));
        assert!(!is_vcv_shaped("k a"));
        assert!(!is_vcv_shaped("- k"));
        assert!(!is_vcv_shaped("a -"));
        assert!(!is_vcv_shaped("ka"));
        assert!(!is_vcv_shaped("ka_"));
        assert!(!is_vcv_shaped("_"));
        assert!(!is_vcv_shaped("a__ka"));
        assert!(!is_vcv_shaped("ka-a"));

        let a_ka = parse_vcv_alias("a_ka").unwrap();
        assert_eq!(a_ka.prev, "a");
        assert_eq!(a_ka.mora.romaji, "ka");
        assert_eq!(a_ka.mora.kana, "か");
        assert!(!a_ka.phoneme_form);
        let dash = parse_vcv_alias("-ka").unwrap();
        assert_eq!(dash.prev, "-");
        assert_eq!(dash.mora.romaji, "ka");
        let under = parse_vcv_alias("_shi").unwrap();
        assert_eq!(under.prev, "-");
        assert_eq!(under.mora.kana, "し");
        let n_ka = parse_vcv_alias("n_ka").unwrap();
        assert_eq!(n_ka.prev, "n");
        let kana = parse_vcv_alias("あ か").unwrap();
        assert_eq!(kana.prev, "a");
        assert_eq!(kana.mora.kana, "か");
        assert!(!kana.phoneme_form);
        let phon = parse_vcv_alias("a k a").unwrap();
        assert_eq!(phon.prev, "a");
        assert_eq!(phon.mora.romaji, "ka");
        assert!(phon.phoneme_form);
        let dash_phon = parse_vcv_alias("- k a").unwrap();
        assert_eq!(dash_phon.prev, "-");
        assert_eq!(dash_phon.mora.romaji, "ka");
        assert!(dash_phon.phoneme_form);
        let wo_prev = parse_vcv_alias("を か").unwrap();
        assert_eq!(wo_prev.prev, "o");
        let yoon = parse_vcv_alias("a_kyo").unwrap();
        assert_eq!(yoon.mora.romaji, "kyo");
        assert_eq!(yoon.mora.consonant, "ky");
        assert_eq!(yoon.mora.kana, "きょ");
        let n_prev = parse_vcv_alias("n ん").unwrap();
        assert_eq!(n_prev.prev, "n");
        assert_eq!(n_prev.mora.romaji, "n");
        assert_eq!(vowel_from_token("a"), Some("a"));
        assert_eq!(vowel_from_token("あ"), Some("a"));
        assert_eq!(vowel_from_token("オ"), Some("o"));
        assert_eq!(vowel_from_token("k"), None);
        assert_eq!(vowel_text("e", Script::Hiragana), "え");
        assert_eq!(vowel_text("e", Script::Romaji), "e");
    }

    #[test]
    fn parses_hyphen_mora_sequences() {
        let ka_seq = parse_mora_sequence("ka-ki-ku-ke-ko-ka-N-ka").unwrap();
        let romas: Vec<&str> = ka_seq.iter().map(|m| m.romaji.as_str()).collect();
        assert_eq!(romas, vec!["ka", "ki", "ku", "ke", "ko", "ka", "n", "ka"]);

        let v_seq = parse_mora_sequence("a-a-i-a-u-a-e").unwrap();
        assert_eq!(v_seq.len(), 7);
        assert_eq!(v_seq[0].kana, "あ");
        assert_eq!(v_seq[6].romaji, "e");

        let kana_seq = parse_mora_sequence("か-き-く").unwrap();
        let kana_romas: Vec<&str> = kana_seq.iter().map(|m| m.romaji.as_str()).collect();
        assert_eq!(kana_romas, vec!["ka", "ki", "ku"]);

        let under_seq = parse_mora_sequence("a_a_i_a_u").unwrap();
        let under_romas: Vec<&str> = under_seq.iter().map(|m| m.romaji.as_str()).collect();
        assert_eq!(under_romas, vec!["a", "a", "i", "a", "u"]);

        let slash_seq = parse_mora_sequence("ka/ki/ku").unwrap();
        assert_eq!(slash_seq.len(), 3);
        assert_eq!(slash_seq[2].romaji, "ku");

        let mixed_seq = parse_mora_sequence("ba_bi-bu/be").unwrap();
        assert_eq!(mixed_seq.len(), 4);
        assert_eq!(mixed_seq[3].kana, "べ");

        assert_eq!(parse_mora_sequence("ka-ki").unwrap().len(), 2);
        assert!(parse_mora_sequence("-ka").is_none());
        assert!(parse_mora_sequence("_ka").is_none());
        assert!(parse_mora_sequence("ka-").is_none());
        assert!(parse_mora_sequence("ka_").is_none());
        assert!(parse_mora_sequence("ka/").is_none());
        assert!(parse_mora_sequence("ka--ki").is_none());
        assert!(parse_mora_sequence("ka").is_none());
        assert!(parse_mora_sequence("a k").is_none());
        assert!(parse_mora_sequence("ka-badword").is_none());

        // Pure kana strings without separators self-split by longest valid mora.
        let plain = parse_mora_sequence("かきくけこ").unwrap();
        let plain_romas: Vec<&str> = plain.iter().map(|m| m.romaji.as_str()).collect();
        assert_eq!(plain_romas, vec!["ka", "ki", "ku", "ke", "ko"]);
        assert_eq!(parse_mora_sequence("_かきくけこ").unwrap(), plain);
        assert_eq!(parse_mora_sequence("-かきくけこ").unwrap(), plain);
        assert_eq!(parse_mora_sequence("カキクケコ").unwrap(), plain);
        let mixed = parse_mora_sequence("かキく").unwrap();
        let mixed_romas: Vec<&str> = mixed.iter().map(|m| m.romaji.as_str()).collect();
        assert_eq!(mixed_romas, vec!["ka", "ki", "ku"]);

        // Yoon / extended sounds stay one mora; remaining kana split normally.
        let yoon = parse_mora_sequence("きゃきゅきょ").unwrap();
        let yoon_kana: Vec<&str> = yoon.iter().map(|m| m.kana.as_str()).collect();
        assert_eq!(yoon_kana, vec!["きゃ", "きゅ", "きょ"]);
        let kyo = parse_mora_sequence("_きょう").unwrap();
        let kyo_romas: Vec<&str> = kyo.iter().map(|m| m.romaji.as_str()).collect();
        assert_eq!(kyo_romas, vec!["kyo", "u"]);
        let ext = parse_mora_sequence("しぇふぁてぃうぉ").unwrap();
        let ext_kana: Vec<&str> = ext.iter().map(|m| m.kana.as_str()).collect();
        assert_eq!(ext_kana, vec!["しぇ", "ふぁ", "てぃ", "うぉ"]);

        // Doubled-kana aliases (rra) must not swallow two ordinary moras.
        let ra = parse_mora_sequence("_ららりらる").unwrap();
        let ra_romas: Vec<&str> = ra.iter().map(|m| m.romaji.as_str()).collect();
        assert_eq!(ra_romas, vec!["ra", "ra", "ri", "ra", "ru"]);

        // A lone mora (even with a leading separator) is not a sequence.
        assert!(parse_mora_sequence("か").is_none());
        assert!(parse_mora_sequence("_か").is_none());
        assert!(parse_mora_sequence("きゃ").is_none());
        assert!(parse_mora_sequence("_きゃ").is_none());
        assert!(parse_mora_sequence("__かき").is_none());
        assert!(parse_mora_sequence("かきくけこabc").is_none());
        assert!(parse_mora_sequence("かきく、けこ").is_none());
    }

    #[test]
    fn every_table_sound_parses_in_hiragana_katakana_and_romaji() {
        for &(ro, ka) in JP_MORA_TABLE {
            let hira = kana_to_hiragana(ka);
            let kata = kana_to_katakana(&hira);
            assert_ne!(hira, kata, "{} ({}) should convert to katakana", ro, ka);
            for ch in kata.chars() {
                let u = ch as u32;
                assert!(
                    matches!(u, 0x30A1..=0x30F6 | 0x30FD..=0x30FE | 0x30F4),
                    "{} -> {} produced non-katakana U+{:04X}",
                    ro,
                    kata,
                    u
                );
            }
            // Hiragana, katakana and table spelling all parse to the same mora.
            let from_hira = parse_mora(&hira)
                .unwrap_or_else(|| panic!("hiragana {} ({}) should parse", hira, ro));
            let from_kata = parse_mora(&kata)
                .unwrap_or_else(|| panic!("katakana {} ({}) should parse", kata, ro));
            let from_table = parse_mora(ka)
                .unwrap_or_else(|| panic!("table kana {} ({}) should parse", ka, ro));
            assert_eq!(from_hira.kana, hira, "{} kana", ro);
            assert_eq!(from_kata.kana, hira, "{} katakana kana", ro);
            assert_eq!(from_table.kana, hira, "{} table kana", ro);
            assert_eq!(from_hira.romaji, from_kata.romaji, "{} romaji", ro);
            assert_eq!(from_hira.kana, from_table.kana, "{} table vs hira", ro);
            assert_eq!(from_hira.katakana(), kata, "{} katakana()", ro);
            assert_eq!(from_hira.display(Script::Katakana), kata, "{} display", ro);
            assert_eq!(from_hira.display(Script::Hiragana), hira, "{} display", ro);
            assert!(
                !from_hira.kunrei().is_empty(),
                "{} should have a Kunrei spelling",
                ro
            );

            // Every romaji table key parses; non-overridden keys keep their kana.
            let m = parse_mora(ro)
                .unwrap_or_else(|| panic!("romaji {} should parse", ro));
            assert_eq!(m.romaji, ro, "{} romaji round-trip", ro);
            if !ROMAJI_OVERRIDES.iter().any(|(key, _)| *key == ro) {
                assert_eq!(
                    m.kana, hira,
                    "romaji {} should map to {} not {}",
                    ro, hira, m.kana
                );
            }
        }
    }

    #[test]
    fn katakana_and_kunrei_conversions_cover_special_sounds() {
        assert_eq!(kana_to_katakana("かきくけこ"), "カキクケコ");
        assert_eq!(kana_to_katakana("ゔぁゔぃゔぇゔぉ"), "ヴァヴィヴェヴォ");
        assert_eq!(kana_to_katakana("ゐゑをん"), "ヰヱヲン");
        assert_eq!(kana_to_hiragana("キャット"), "きゃっと");
        for (kana, kata) in [
            ("し", "シ"),
            ("ち", "チ"),
            ("つ", "ツ"),
            ("ふ", "フ"),
            ("しゃ", "シャ"),
            ("ちゃ", "チャ"),
            ("ふぁ", "ファ"),
            ("てぃ", "ティ"),
            ("でぃ", "ディ"),
            ("とぅ", "トゥ"),
            ("うぉ", "ウォ"),
            ("ゐ", "ヰ"),
            ("ゑ", "ヱ"),
            ("を", "ヲ"),
            ("ん", "ン"),
        ] {
            let m = parse_mora(kata)
                .unwrap_or_else(|| panic!("{} should parse", kata));
            assert_eq!(m.kana, kana, "{} kana", kata);
            assert_eq!(m.katakana(), kata, "{} katakana", kata);
            assert_eq!(parse_mora(kana).unwrap().katakana(), kata, "{}", kana);
        }
        assert_eq!(parse_mora("ゐ").unwrap().romaji, "wi");
        assert_eq!(parse_mora("ゑ").unwrap().romaji, "we");
        assert_eq!(parse_mora("ヰ").unwrap().katakana(), "ヰ");
        assert_eq!(parse_mora("ヱ").unwrap().katakana(), "ヱ");

        for (kana, hepburn, kunrei) in [
            ("し", "shi", "si"),
            ("ち", "chi", "ti"),
            ("つ", "tsu", "tu"),
            ("ふ", "fu", "hu"),
            ("じ", "ji", "zi"),
            ("しゃ", "sha", "sya"),
            ("しゅ", "shu", "syu"),
            ("しょ", "sho", "syo"),
            ("じゃ", "ja", "zya"),
            ("じゅ", "ju", "zyu"),
            ("じょ", "jo", "zyo"),
            ("ちゃ", "cha", "tya"),
            ("ちゅ", "chu", "tyu"),
            ("ちょ", "cho", "tyo"),
            ("てぃ", "ti", "thi"),
            ("でぃ", "di", "dhi"),
            ("うぉ", "uo", "uo"),
            ("いぇ", "ye", "ye"),
        ] {
            let m = parse_mora(kana)
                .unwrap_or_else(|| panic!("{} should parse", kana));
            assert_eq!(m.display(Script::Romaji), hepburn, "{} Hepburn", kana);
            assert_eq!(m.display(Script::Kunrei), kunrei, "{} Kunrei", kana);
            assert_eq!(m.kunrei(), kunrei, "{} kunrei()", kana);
        }
        // Extended-row tokens map directly to their extended kana.
        for (token, kana) in [
            ("si", "すぃ"),
            ("ti", "てぃ"),
            ("di", "でぃ"),
            ("tu", "てぅ"),
            ("du", "でぅ"),
            ("zi", "ずぃ"),
            ("sya", "しゃ"),
            ("tya", "ちゃ"),
            ("zya", "じゃ"),
            ("thi", "てぃ"),
            ("dhi", "でぃ"),
            ("wha", "うぁ"),
            ("oha", "おぁ"),
            ("swa", "すぁ"),
            ("swe", "すぇ"),
            ("zwa", "ずぁ"),
            ("tsyo", "つょ"),
            ("dzi", "づぃ"),
            ("dzu", "づ"),
            ("nwa", "ぬぁ"),
            ("bwa", "ぶぁ"),
            ("pwa", "ぷぁ"),
            ("mwa", "むぁ"),
            ("rwa", "るぁ"),
            ("aa", "あぁ"),
            ("ei", "えぃ"),
            ("ou", "おぅ"),
        ] {
            let m = parse_mora(token)
                .unwrap_or_else(|| panic!("{} should parse", token));
            assert_eq!(m.kana, kana, "{} kana", token);
            let back = parse_mora(kana)
                .unwrap_or_else(|| panic!("{} should parse", kana));
            assert_eq!(back.kana, kana, "{} kana round-trip", token);
            // Alternate spellings (`sya`, `thi`, ...) may canonicalise to a
            // different romaji (`sha`, `ti`), but the canonical spelling must
            // parse back to the same kana.
            let again = parse_mora(&back.romaji)
                .unwrap_or_else(|| panic!("{} should parse", back.romaji));
            assert_eq!(again.kana, kana, "{} romaji round-trip", kana);
        }
        assert_eq!(vowel_text("e", Script::Katakana), "エ");
        assert_eq!(vowel_text("o", Script::Kunrei), "o");
        assert_eq!(parse_vcv_alias("ヲ カ").unwrap().prev, "o");
        assert_eq!(parse_vcv_alias("ン カ").unwrap().prev, "n");
    }
}
