//! Chinese CVVC (pinyin) voicebank support for otogen.
//!
//! Chinese CVVC banks record `_`-joined pinyin syllable chains (typically
//! 8 syllables per WAV, e.g. `_ba_pa_ma_fa_da_ta_na_la.wav`), special
//! vowel/syllable colour files (`_a_IN_a_OUT_a_L_R.wav`), consonant release
//! files (`_pa_R_ta_R_ka_R_qi_R.wav`) and an extras file (`_br_ap_sp.wav`).
//!
//! The alias plan follows the presamp-style Chinese CVVC layout:
//! - every recorded syllable gets its `pinyin` alias (`ba`, `pa`, `ma`,
//!   ...) unless it is in `PINYIN_BORROWED` (presamp substitutes those from
//!   a recorded base syllable);
//! - each syllable boundary gets a VC alias `final initial` (`a p`, `an t`,
//!   ...), deduplicated inside the recording;
//! - `IN`/`OUT`/`L`/`R` colour files yield `- initial` or `- final` plus
//!   `<final> B/H/L/R/br/ap/sp` aliases;
//! - release files yield `- initial` aliases; the extras file yields
//!   `br`, `BR`, `ap`, `AP`, `sp`, `SP`, `- R`, `- br`, `- ap`, `- sp`.

/// `(syllable, initial, final)` for the standard pinyin syllable set used
/// by Chinese CVVC reclists (tone-less, `v` for u-umlaut).
pub const PINYIN_SYLLABLES: &[(&str, &str, &str)] = &[
    ("a", "a", "a"), ("ai", "a", "ai"), ("an", "a", "an"), ("ang", "ao", "ang"),
    ("ao", "ao", "ao"), ("ba", "p", "a"), ("bai", "p", "ai"), ("ban", "p", "an"),
    ("bang", "p", "ang"), ("bao", "p", "ao"), ("bei", "p", "ei"), ("ben", "p", "en"),
    ("beng", "p", "eng"), ("bi", "p", "i"), ("bian", "p", "ian"), ("biang", "p", "ang"),
    ("biao", "p", "ao"), ("bie", "p", "ie"), ("bin", "p", "in"), ("bing", "p", "ing"),
    ("bo", "p", "o"), ("bu", "p", "u"), ("ca", "c", "a"), ("cai", "c", "ai"),
    ("can", "c", "an"), ("cang", "c", "ang"), ("cao", "c", "ao"), ("ce", "c", "e"),
    ("cei", "c", "ei"), ("cen", "c", "en"), ("ceng", "c", "eng"), ("cha", "ch", "a"),
    ("chai", "ch", "ai"), ("chan", "ch", "an"), ("chang", "ch", "ang"), ("chao", "ch", "ao"),
    ("che", "ch", "e"), ("chen", "ch", "en"), ("cheng", "ch", "eng"), ("chi", "ch", "ir"),
    ("chong", "ch", "ong"), ("chou", "ch", "ou"), ("chu", "ch", "u"), ("chua", "ch", "a"),
    ("chuai", "ch", "ai"), ("chuan", "ch", "an"), ("chuang", "ch", "ang"), ("chui", "ch", "ei"),
    ("chun", "ch", "en"), ("chuo", "ch", "o"), ("ci", "c", "i0"), ("cong", "c", "ong"),
    ("cou", "c", "ou"), ("cu", "c", "u"), ("cuan", "c", "an"), ("cui", "c", "ei"),
    ("cun", "c", "en"), ("cuo", "c", "o"), ("da", "t", "a"), ("dai", "t", "ai"),
    ("dan", "t", "an"), ("dang", "t", "ang"), ("dao", "t", "ao"), ("de", "t", "e"),
    ("dei", "t", "ei"), ("den", "t", "en"), ("deng", "t", "eng"), ("di", "t", "i"),
    ("dia", "t", "a"), ("dian", "t", "ian"), ("diang", "t", "ang"), ("diao", "t", "ao"),
    ("die", "t", "ie"), ("din", "t", "in"), ("ding", "t", "ing"), ("diu", "t", "ou"),
    ("dong", "t", "ong"), ("dou", "t", "ou"), ("du", "t", "u"), ("duan", "t", "an"),
    ("dui", "t", "ei"), ("dun", "t", "en"), ("duo", "t", "o"), ("e", "e", "e"),
    ("ei", "ei", "ei"), ("en", "ou", "en"), ("eng", "ou", "eng"), ("er", "er", "er"),
    ("fa", "f", "a"), ("fan", "f", "an"), ("fang", "f", "ang"), ("fei", "f", "ei"),
    ("fen", "f", "en"), ("feng", "f", "eng"), ("fo", "f", "o"), ("fou", "f", "ou"),
    ("fu", "f", "u"), ("ga", "k", "a"), ("gai", "k", "ai"), ("gan", "k", "an"),
    ("gang", "k", "ang"), ("gao", "k", "ao"), ("ge", "k", "e"), ("gei", "k", "ei"),
    ("gen", "k", "en"), ("geng", "k", "eng"), ("gong", "k", "ong"), ("gou", "k", "ou"),
    ("gu", "k", "u"), ("gua", "k", "a"), ("guai", "k", "ai"), ("guan", "k", "an"),
    ("guang", "k", "ang"), ("gui", "k", "ei"), ("gun", "k", "en"), ("guo", "k", "o"),
    ("ha", "h", "a"), ("hai", "h", "ai"), ("han", "h", "an"), ("hang", "h", "ang"),
    ("hao", "h", "ao"), ("he", "h", "e"), ("hei", "h", "ei"), ("hen", "h", "en"),
    ("heng", "h", "eng"), ("hong", "h", "ong"), ("hou", "h", "ou"), ("hu", "h", "u"),
    ("hua", "h", "a"), ("huai", "h", "ai"), ("huan", "h", "an"), ("huang", "h", "ang"),
    ("hui", "h", "ei"), ("hun", "h", "en"), ("huo", "h", "o"), ("ji", "q", "i"),
    ("jia", "q", "a"), ("jian", "q", "ian"), ("jiang", "q", "ang"), ("jiao", "q", "ao"),
    ("jie", "q", "ie"), ("jin", "q", "in"), ("jing", "q", "ing"), ("jiong", "q", "ong"),
    ("jiu", "q", "ou"), ("ju", "q", "v"), ("juan", "q", "ian"), ("jue", "q", "ie"),
    ("jun", "q", "vn"), ("ka", "k", "a"), ("kai", "k", "ai"), ("kan", "k", "an"),
    ("kang", "k", "ang"), ("kao", "k", "ao"), ("ke", "k", "e"), ("kei", "k", "ei"),
    ("ken", "k", "en"), ("keng", "k", "eng"), ("kong", "k", "ong"), ("kou", "k", "ou"),
    ("ku", "k", "u"), ("kua", "k", "a"), ("kuai", "k", "ai"), ("kuan", "k", "an"),
    ("kuang", "k", "ang"), ("kui", "k", "ei"), ("kun", "k", "en"), ("kuo", "k", "o"),
    ("la", "l", "a"), ("lai", "l", "ai"), ("lan", "l", "an"), ("lang", "l", "ang"),
    ("lao", "l", "ao"), ("le", "l", "e"), ("lei", "l", "ei"), ("leng", "l", "eng"),
    ("li", "l", "i"), ("lia", "l", "a"), ("lian", "l", "ian"), ("liang", "l", "ang"),
    ("liao", "l", "ao"), ("lie", "l", "ie"), ("lin", "l", "in"), ("ling", "l", "ing"),
    ("liu", "l", "ou"), ("lo", "l", "ou"), ("long", "l", "ong"), ("lou", "l", "ou"),
    ("lu", "l", "u"), ("luan", "l", "an"), ("lue", "l", "ie"), ("lun", "l", "en"),
    ("luo", "l", "o"), ("lv", "l", "v"), ("ma", "m", "a"), ("mai", "m", "ai"),
    ("man", "m", "an"), ("mang", "m", "ang"), ("mao", "m", "ao"), ("me", "m", "e"),
    ("mei", "m", "ei"), ("men", "m", "en"), ("meng", "m", "eng"), ("mi", "m", "i"),
    ("mian", "m", "ian"), ("miao", "m", "ao"), ("mie", "m", "ie"), ("min", "m", "in"),
    ("ming", "m", "ing"), ("miu", "m", "ou"), ("mo", "m", "o"), ("mou", "m", "ou"),
    ("mu", "m", "u"), ("na", "n", "a"), ("nai", "n", "ai"), ("nan", "n", "an"),
    ("nang", "n", "ang"), ("nao", "n", "ao"), ("ne", "n", "e"), ("nei", "n", "ei"),
    ("nen", "n", "en"), ("neng", "n", "eng"), ("ni", "n", "i"), ("nia", "n", "a"),
    ("nian", "n", "ian"), ("niang", "n", "ang"), ("niao", "n", "ao"), ("nie", "n", "ie"),
    ("nin", "n", "in"), ("ning", "n", "ing"), ("niu", "n", "ou"), ("nong", "n", "ong"),
    ("nu", "n", "u"), ("nuan", "n", "an"), ("nue", "n", "ie"), ("nuo", "n", "o"),
    ("nv", "n", "v"), ("ou", "ou", "ou"), ("pa", "p", "a"), ("pai", "p", "ai"),
    ("pan", "p", "an"), ("pang", "p", "ang"), ("pao", "p", "ao"), ("pei", "p", "ei"),
    ("pen", "p", "en"), ("peng", "p", "eng"), ("pi", "p", "i"), ("pian", "p", "ian"),
    ("piao", "p", "ao"), ("pie", "p", "ie"), ("pin", "p", "in"), ("ping", "p", "ing"),
    ("po", "p", "o"), ("pou", "p", "ou"), ("pu", "p", "u"), ("qi", "q", "i"),
    ("qia", "q", "a"), ("qian", "q", "ian"), ("qiang", "q", "ang"), ("qiao", "q", "ao"),
    ("qie", "q", "ie"), ("qin", "q", "in"), ("qing", "q", "ing"), ("qiong", "q", "ong"),
    ("qiu", "q", "ou"), ("qu", "q", "v"), ("quan", "q", "ian"), ("que", "q", "ie"),
    ("qun", "q", "vn"), ("ran", "r", "an"), ("rang", "r", "ang"), ("rao", "r", "ao"),
    ("re", "r", "e"), ("ren", "r", "en"), ("reng", "r", "eng"), ("ri", "r", "ir"),
    ("rong", "r", "ong"), ("rou", "r", "ou"), ("ru", "r", "u"), ("rua", "r", "a"),
    ("ruan", "r", "an"), ("rui", "r", "ei"), ("run", "r", "en"), ("ruo", "r", "o"),
    ("sa", "s", "a"), ("sai", "s", "ai"), ("san", "s", "an"), ("sang", "s", "ang"),
    ("sao", "s", "ao"), ("se", "s", "e"), ("sei", "s", "ei"), ("sen", "s", "en"),
    ("seng", "s", "eng"), ("sha", "sh", "a"), ("shai", "sh", "ai"), ("shan", "sh", "an"),
    ("shang", "sh", "ang"), ("shao", "sh", "ao"), ("she", "sh", "e"), ("shei", "sh", "ei"),
    ("shen", "sh", "en"), ("sheng", "sh", "eng"), ("shi", "sh", "ir"), ("shou", "sh", "ou"),
    ("shu", "sh", "u"), ("shua", "sh", "a"), ("shuai", "sh", "ai"), ("shuan", "sh", "an"),
    ("shuang", "sh", "ang"), ("shui", "sh", "ei"), ("shun", "sh", "en"), ("shuo", "sh", "o"),
    ("si", "s", "i0"), ("song", "s", "ong"), ("sou", "s", "ou"), ("su", "s", "u"),
    ("suan", "s", "an"), ("sui", "s", "ei"), ("sun", "s", "en"), ("suo", "s", "o"),
    ("ta", "t", "a"), ("tai", "t", "ai"), ("tan", "t", "an"), ("tang", "t", "ang"),
    ("tao", "t", "ao"), ("te", "t", "e"), ("tei", "t", "ei"), ("teng", "t", "eng"),
    ("ti", "t", "i"), ("tian", "t", "ian"), ("tiao", "t", "ao"), ("tie", "t", "ie"),
    ("ting", "t", "ing"), ("tong", "t", "ong"), ("tou", "t", "ou"), ("tu", "t", "u"),
    ("tuan", "t", "an"), ("tui", "t", "ei"), ("tun", "t", "en"), ("tuo", "t", "o"),
    ("wa", "w", "a"), ("wai", "w", "ai"), ("wan", "w", "an"), ("wang", "w", "ang"),
    ("wei", "w", "ei"), ("wen", "w", "en"), ("weng", "w", "eng"), ("wo", "w", "o"),
    ("wu", "w", "u"), ("xi", "x", "i"), ("xia", "x", "a"), ("xian", "x", "ian"),
    ("xiang", "x", "ang"), ("xiao", "x", "ao"), ("xie", "x", "ie"), ("xin", "x", "in"),
    ("xing", "x", "ing"), ("xiong", "x", "ong"), ("xiu", "x", "ou"), ("xu", "x", "v"),
    ("xuan", "x", "ian"), ("xue", "x", "ie"), ("xun", "x", "vn"), ("ya", "y", "a"),
    ("yan", "y", "ian"), ("yang", "y", "ang"), ("yao", "y", "ao"), ("ye", "y", "ie"),
    ("yi", "y", "i"), ("yin", "y", "in"), ("ying", "y", "ing"), ("yong", "y", "ong"),
    ("you", "y", "ou"), ("yu", "V", "v"), ("yuan", "V", "ian"), ("yue", "V", "ie"),
    ("yun", "V", "vn"), ("za", "c", "a"), ("zai", "c", "ai"), ("zan", "c", "an"),
    ("zang", "c", "ang"), ("zao", "c", "ao"), ("ze", "c", "e"), ("zei", "c", "ei"),
    ("zen", "c", "en"), ("zeng", "c", "eng"), ("zha", "ch", "a"), ("zhai", "ch", "ai"),
    ("zhan", "ch", "an"), ("zhang", "ch", "ang"), ("zhao", "ch", "ao"), ("zhe", "ch", "e"),
    ("zhei", "ch", "ei"), ("zhen", "ch", "en"), ("zheng", "ch", "eng"), ("zhi", "ch", "ir"),
    ("zhong", "ch", "ong"), ("zhou", "ch", "ou"), ("zhu", "ch", "u"), ("zhua", "ch", "a"),
    ("zhuai", "ch", "ai"), ("zhuan", "ch", "an"), ("zhuang", "ch", "ang"), ("zhui", "ch", "ei"),
    ("zhun", "ch", "en"), ("zhuo", "ch", "o"), ("zi", "c", "i0"), ("zong", "c", "ong"),
    ("zou", "c", "ou"), ("zu", "c", "u"), ("zuan", "c", "an"), ("zui", "c", "ei"),
    ("zun", "c", "en"), ("zuo", "c", "o"),
];

/// Syllables with no standalone alias; presamp style `[REPLACE]` maps
/// them to a recorded base syllable.
pub const PINYIN_BORROWED: &[(&str, &str)] = &[
    ("ai", "a"), ("an", "a"), ("ang", "ao"), ("bai", "ba"),
    ("ban", "ba"), ("bao", "bang"), ("ben", "beng"), ("biang", "biao"),
    ("bin", "bi"), ("bing", "bi"), ("cai", "ca"), ("can", "ca"),
    ("cang", "cao"), ("cei", "ce"), ("cen", "ceng"), ("chai", "cha"),
    ("chan", "cha"), ("chang", "chao"), ("chen", "cheng"), ("chou", "cheng"),
    ("chua", "chuan"), ("chuai", "chuan"), ("cou", "ceng"), ("dai", "da"),
    ("dan", "da"), ("dao", "dang"), ("den", "deng"), ("diang", "diao"),
    ("din", "di"), ("ding", "di"), ("dou", "deng"), ("en", "eng"),
    ("fan", "fa"), ("fen", "feng"), ("fou", "feng"), ("gai", "ga"),
    ("gan", "ga"), ("gang", "gao"), ("gen", "geng"), ("gou", "geng"),
    ("gua", "guan"), ("guai", "guan"), ("hai", "ha"), ("han", "ha"),
    ("hang", "hao"), ("hen", "heng"), ("hou", "heng"), ("hua", "huan"),
    ("huai", "huan"), ("jiang", "jiao"), ("jin", "ji"), ("jing", "ji"),
    ("jun", "ju"), ("kai", "ka"), ("kan", "ka"), ("kang", "kao"),
    ("ken", "keng"), ("kou", "keng"), ("kua", "kuan"), ("kuai", "kuan"),
    ("lai", "la"), ("lan", "la"), ("lao", "lang"), ("liang", "liao"),
    ("lin", "li"), ("ling", "li"), ("lo", "luo"), ("lou", "leng"),
    ("mai", "ma"), ("man", "ma"), ("mao", "mang"), ("men", "meng"),
    ("min", "mi"), ("ming", "mi"), ("mou", "meng"), ("nai", "na"),
    ("nan", "na"), ("nao", "nang"), ("nen", "neng"), ("niang", "niao"),
    ("nin", "ni"), ("ning", "ni"), ("ou", "eng"), ("pai", "pa"),
    ("pan", "pa"), ("pao", "pang"), ("pen", "peng"), ("pin", "pi"),
    ("ping", "pi"), ("pou", "peng"), ("qiang", "qiao"), ("qin", "qi"),
    ("qing", "qi"), ("qun", "qu"), ("rang", "rao"), ("ren", "reng"),
    ("rou", "reng"), ("rua", "ruan"), ("sai", "sa"), ("san", "sa"),
    ("sang", "sao"), ("sei", "se"), ("sen", "seng"), ("shai", "sha"),
    ("shan", "sha"), ("shang", "shao"), ("shen", "sheng"), ("shou", "sheng"),
    ("shua", "shuan"), ("shuai", "shuan"), ("sou", "seng"), ("tai", "ta"),
    ("tan", "ta"), ("tao", "tang"), ("ting", "ti"), ("tou", "teng"),
    ("wa", "wan"), ("wai", "wan"), ("weng", "wen"), ("xiang", "xiao"),
    ("xin", "xi"), ("xing", "xi"), ("xu", "xun"), ("yang", "yao"),
    ("yin", "yi"), ("ying", "yi"), ("yun", "yu"), ("zai", "za"),
    ("zan", "za"), ("zang", "zao"), ("zen", "zeng"), ("zhai", "zha"),
    ("zhan", "zha"), ("zhang", "zhao"), ("zhen", "zheng"), ("zhou", "zheng"),
    ("zhua", "zhuan"), ("zhuai", "zhuan"), ("zou", "zeng"),
];

/// Pseudo syllables used only to build VC aliases (`ong`).
fn pseudo_parts(token: &str) -> Option<(&'static str, &'static str)> {
    match token {
        "ong" => Some(("ong", "ong")),
        "nou" => Some(("n", "nou")),
        "nun" => Some(("nun", "en")),
        "yai" => Some(("yai", "ai")),
        _ => None,
    }
}

/// Look up `(initial, final)` for a pinyin syllable.
pub fn pinyin_parts(token: &str) -> Option<(&'static str, &'static str)> {
    let t = token.trim().to_ascii_lowercase();
    PINYIN_SYLLABLES
        .iter()
        .find(|&&(s, _, _)| s == t)
        .map(|&(_, i, f)| (i, f))
        .or_else(|| pseudo_parts(&t))
}

/// Initial consonant of a pinyin syllable (`ba` -> `p`, `zhi` -> `ch`).
pub fn pinyin_initial(token: &str) -> Option<&'static str> {
    pinyin_parts(token).map(|(i, _)| i)
}

/// Final of a pinyin syllable (`ba` -> `a`, `jian` -> `ian`).
pub fn pinyin_final(token: &str) -> Option<&'static str> {
    pinyin_parts(token).map(|(_, f)| f)
}

/// True when `token` is a pinyin syllable.
pub fn is_pinyin_syllable(token: &str) -> bool {
    pinyin_parts(token).is_some()
}

/// Borrowed base syllable for `token`, if it has no standalone alias.
pub fn borrowed_base(token: &str) -> Option<&'static str> {
    let t = token.trim().to_ascii_lowercase();
    PINYIN_BORROWED
        .iter()
        .find(|&&(b, _)| b == t)
        .map(|&(_, base)| base)
}

/// True when a syllable has no standalone alias in the Chinese CVVC plan.
pub fn is_borrowed_syllable(token: &str) -> bool {
    borrowed_base(token).is_some()
}

/// Parsed shape of one Chinese CVVC recording stem.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChineseStem {
    /// Regular syllable chain `_ba_pa_ma_fa_...` in recorded order.
    Chain(Vec<String>),
    /// Coloured vowel/syllable file `_a_IN_a_OUT_a_L_R` (the syllable).
    InOut(String),
    /// Consonant release file `_pa_R_ta_R_...`: `(syllable, followed_by_R)`.
    /// Tokens followed by `R` produce `- initial`; the others keep their
    /// full syllable alias.
    Release(Vec<(String, bool)>),
    /// `_br_ap_sp` breath / aspiration / stop extras file.
    Extras,
}

impl ChineseStem {
    /// Number of measured audio units in this recording.
    pub fn unit_count(&self) -> usize {
        match self {
            ChineseStem::Chain(v) => v.len(),
            ChineseStem::InOut(_) => 7,
            ChineseStem::Release(v) => v.len(),
            ChineseStem::Extras => 4,
        }
    }
}

/// Parse a Chinese CVVC recording stem (filename stem or index alias).
pub fn parse_chinese_stem(raw: &str) -> Option<ChineseStem> {
    let t = raw.trim();
    let body = t.strip_prefix('_').unwrap_or(t);
    if body.is_empty() || body.contains('-') {
        return None;
    }
    let tokens: Vec<String> = body
        .split('_')
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    if tokens.len() < 3 {
        return None;
    }
    // `_X_IN_X_OUT_X_L_R`: syllable X repeated around IN/OUT/L/R.
    if tokens.len() >= 7
        && tokens[1] == "in"
        && tokens[3] == "out"
        && tokens[5] == "l"
        && tokens[6] == "r"
        && tokens[0] == tokens[2]
        && is_pinyin_syllable(&tokens[0])
    {
        return Some(ChineseStem::InOut(tokens[0].clone()));
    }
    // `_br_ap_sp` extras file.
    if tokens == ["br", "ap", "sp"] {
        return Some(ChineseStem::Extras);
    }
    // `_s1_R_s2_R_...` release file.
    if tokens.iter().any(|t| t == "r")
        && tokens.iter().filter(|t| *t != "r").count() >= 2
        && tokens
            .iter()
            .filter(|t| *t != "r")
            .all(|t| is_pinyin_syllable(t))
    {
        let mut sylls: Vec<(String, bool)> = Vec::new();
        for i in 0..tokens.len() {
            if tokens[i] != "r" {
                let followed = i + 1 < tokens.len() && tokens[i + 1] == "r";
                sylls.push((tokens[i].clone(), followed));
            }
        }
        return Some(ChineseStem::Release(sylls));
    }
    // Regular syllable chain.
    if tokens.iter().all(|t| is_pinyin_syllable(t)) {
        return Some(ChineseStem::Chain(tokens));
    }
    None
}

/// Score how strongly a bank's stems look like Chinese CVVC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChineseBankScore {
    /// Stems that parse as a Chinese CVVC recording shape.
    pub matched: usize,
    /// Regular chains with at least 4 syllables (unambiguous).
    pub chains: usize,
    /// `_x_IN_x_OUT_x_L_R` colour files.
    pub inout: usize,
    /// All non-empty stems considered.
    pub total: usize,
}

/// Score a bank's recording stems for Chinese CVVC detection.
pub fn chinese_bank_score(stems: &[&str]) -> ChineseBankScore {
    let mut score = ChineseBankScore {
        matched: 0,
        chains: 0,
        inout: 0,
        total: 0,
    };
    for s in stems {
        let t = s.trim();
        if t.is_empty() {
            continue;
        }
        score.total += 1;
        if let Some(stem) = parse_chinese_stem(t) {
            score.matched += 1;
            match stem {
                ChineseStem::Chain(ref toks) => {
                    if toks.len() >= 4 {
                        score.chains += 1;
                    }
                }
                ChineseStem::InOut(_) => score.inout += 1,
                _ => {}
            }
        }
    }
    score
}

/// Inter-syllable VC aliases for a syllable chain: for adjacent syllables
/// `(a, b)` the alias is `final(a) + " " + initial(b)`. Identical adjacent
/// alias names are emitted once (first occurrence).
pub fn chain_vc_aliases(tokens: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in tokens.windows(2) {
        // A bare `ong` final has no initial consonant, so the boundary into
        // it produces no VC alias in the pinyin plan.
        if w[1] == "ong" {
            continue;
        }
        let (final_a, init_b) = match (pinyin_final(&w[0]), pinyin_initial(&w[1])) {
            (Some(f), Some(i)) => (f, i),
            _ => continue,
        };
        let alias = format!("{} {}", final_a, init_b);
        if !out.contains(&alias) {
            out.push(alias);
        }
    }
    out
}

/// Helper: own-initial test for `- initial` vs `- final` on IN/OUT files.
pub fn own_initial(token: &str) -> bool {
    match pinyin_parts(token) {
        Some((i, _)) => i != token,
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chain(s: &str) -> ChineseStem {
        parse_chinese_stem(s).expect("should parse")
    }

    fn names(stem: &ChineseStem) -> Vec<String> {
        match stem {
            ChineseStem::Chain(v) => v.clone(),
            ChineseStem::InOut(v) => vec![v.clone()],
            ChineseStem::Release(v) => v.iter().map(|(s, _)| s.clone()).collect(),
            ChineseStem::Extras => vec![],
        }
    }

    #[test]
    fn parses_chinese_recording_shapes() {
        assert_eq!(
            names(&chain("_ba_pa_ma_fa_da_ta_na_la")),
            ["ba", "pa", "ma", "fa", "da", "ta", "na", "la"]
        );
        assert_eq!(
            chain("_a_IN_a_OUT_a_L_R"),
            ChineseStem::InOut("a".to_string())
        );
        assert_eq!(
            chain("_pa_R_ta_R_ka_R_qi_R"),
            ChineseStem::Release(vec![
                ("pa".to_string(), true),
                ("ta".to_string(), true),
                ("ka".to_string(), true),
                ("qi".to_string(), true),
            ])
        );
        assert_eq!(chain("_br_ap_sp"), ChineseStem::Extras);
        assert!(parse_chinese_stem("\u{3042}\u{3044}\u{3046}").is_none());
        assert!(parse_chinese_stem("aa_aa_iy_aa_er_aa").is_none());
        assert!(parse_chinese_stem("b_ax_b").is_none());
        assert!(parse_chinese_stem("ka").is_none());
    }

    #[test]
    fn pinyin_table_has_core_syllables() {
        assert_eq!(pinyin_parts("ba"), Some(("p", "a")));
        assert_eq!(pinyin_parts("zhuan"), Some(("ch", "an")));
        assert_eq!(pinyin_parts("yu"), Some(("V", "v")));
        assert_eq!(pinyin_parts("wu"), Some(("w", "u")));
        assert_eq!(pinyin_parts("zhi"), Some(("ch", "ir")));
        assert_eq!(pinyin_parts("si"), Some(("s", "i0")));
        assert_eq!(pinyin_parts("ong"), Some(("ong", "ong")));
        assert!(pinyin_parts("zzz").is_none());
        assert_eq!(borrowed_base("bai"), Some("ba"));
        assert!(is_borrowed_syllable("pan"));
        assert!(!is_borrowed_syllable("ba"));
        assert!(own_initial("ba"));
        assert!(!own_initial("a"));
    }

    #[test]
    fn builds_vc_aliases_for_syllable_chains() {
        let toks: Vec<String> = ["ba", "pa", "ma", "fa"]
            .iter().map(|s| s.to_string()).collect();
        assert_eq!(chain_vc_aliases(&toks), ["a p", "a m", "a f"]);
        let eq: Vec<String> = ["de", "te", "ne", "le", "ge", "ke", "he", "e"]
            .iter().map(|s| s.to_string()).collect();
        assert_eq!(chain_vc_aliases(&eq), ["e t", "e n", "e l", "e k", "e h", "e e"]);
    }

    #[test]
    fn scores_banks_by_chinese_shapes() {
        let bank = [
            "_ba_pa_ma_fa_da_ta_na_la",
            "_bo_po_mo_fo_wu_e_wu_a",
            "_a_IN_a_OUT_a_L_R",
            "_br_ap_sp",
            "ka",
        ];
        let score = chinese_bank_score(&bank);
        assert_eq!(score.matched, 4);
        assert_eq!(score.chains, 2);
        assert_eq!(score.inout, 1);
        assert_eq!(score.total, 5);
        let jp = ["ka", "ki", "ku", "a_ka", "a_ka_i_a"];
        assert_eq!(chinese_bank_score(&jp).matched, 0);
    }
}
