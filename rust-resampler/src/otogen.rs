//! Native Rust otogen: automatic `oto.ini` generation for voicebank folders.
//!
//! Drop a voicebank folder onto `moresampler-rs.exe` (or pass the folder as the
//! first argument) to generate `oto.ini` in that folder. The scanner walks the
//! folder recursively for `.wav` files, reads `index.csv` when present, and
//! silently skips unrelated or unreadable files.
//!
//! Otogen auto-detects the likely bank type (CV / VCV / CVVC) and alias script
//! from the WAV names, `index.csv`, existing `oto.ini` and folder name, shows
//! that suggestion, and always asks the user to choose CV, VCV or CVVC before
//! rendering. The timing analysis is self-contained (RMS envelope + YIN voiced
//! onset from the core DSP) so no companion C core is required.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use crate::audio::read_audio;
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
  moresampler-rs.exe. When asked, choose CV, VCV or CVVC and otogen renders
  the oto.ini for that voicebank type. The folder is scanned recursively,
  unrelated files are ignored, and an existing oto.ini is backed up to
  oto.ini.bak first.

Oto types:
  CV    one alias per sample from index.csv / filename stems (e.g. ka, a);
        a multi-mora recording becomes one entry per mora
  VCV   CV aliases plus VCV aliases: \"- ka\", \"a ka\", ..., \"n ka\"
        (dedicated VCV files such as _ka, -ka or index aliases like
        \"a ka\" / \"a k a\" are normalized to the selected style instead of
        being expanded)
  CVVC  CVVC alias set: \"k a\", \"ka\", \"a\", \"- k\", \"a -\", ...;
        multi-mora recordings also get VC/VV transitions and \"- k\" / \"a -\"
  Multi-mora recordings separated by \"-\", \"_\" or \"/\" (for example
  ka-ki-ku-ke-ko-ka-N-ka.wav, a_a_i_a_u.wav, ka/ki/ku.wav) are split into
  moras and segmented across the audio. Leading separators (_ka, -ka) are
  treated as dedicated VCV entries.
  Interactive mode always shows the auto-detected bank type and script
  suggestion, then asks CV / VCV / CVVC before rendering. Use --type (or the
  compatible --vcv / --cvvc flags) to skip the question; --yes uses CV.
  Closing stdin without a choice cancels without changing oto.ini.

Options:
  --type cv|vcv|cvvc|auto   render CV, VCV or CVVC oto.ini without asking;
                            auto detects the bank type and still asks
  --format auto|hiragana|romaji|english|1|2|3
                            alias script and default VCV/CVVC style; auto
                            (default) detects the bank script from index.csv,
                            filenames and existing oto.ini; hiragana/romaji
                            convert single-token aliases (e.g. ka -> か,
                            か -> ka); english keeps aliases as-is and
                            defaults CVVC to phonemes only
  --yes, -y                 do not ask questions; use CV and safe defaults
  --overwrite | --update    replace oto.ini (default) or keep unrelated entries
  --vcv [1..7] | --no-vcv   VCV aliases and style:
                            1 Hiragana, 2 Romaji, 3 Phonemes, 4 Phonemes+Romaji,
                            5 Hiragana+Romaji, 6 Hiragana+Phonemes, 7 All
  --cvvc [1..4] | --no-cvvc CVVC aliases and style:
                            1 Phonemes, 2 Phonemes+Romaji,
                            3 Phonemes+Hiragana, 4 All
  --vcv-alias N | --cvvc-alias N
  --exclude | --no-exclude  omit phoneme aliases when romaji/hiragana exist
  --rename | --no-rename    duplicate base aliases are always made unique
  --suffix TEXT             suffix appended to every generated alias
  --help, -h                show this help

index.csv format:
  One entry per line: wav_filename,alias[,alias2...]
  Lines starting with # or // and blank lines are ignored. Missing or invalid
  entries are skipped. Relative wav paths (including subfolders) are allowed.
";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OtoType {
    Cv,
    Vcv,
    Cvvc,
    VcvCvvc,
}

impl OtoType {
    pub fn label(self) -> &'static str {
        match self {
            OtoType::Cv => "CV",
            OtoType::Vcv => "VCV",
            OtoType::Cvvc => "CVVC",
            OtoType::VcvCvvc => "VCV+CVVC",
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
        }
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Timing {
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
    pub wav_found: usize,
    pub entries: usize,
    pub skipped: Vec<String>,
    pub index_entries: usize,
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

#[derive(Clone, Debug)]
struct EntrySpec {
    wav_index: usize,
    alias: String,
    timing: Timing,
    /// Ownership priority for generated shared aliases: 2 = standalone vowel
    /// from a vowel-only recording, 1 = vowel alias from a CV recording,
    /// 0 = ordinary generated alias (first candidate wins).
    priority: u8,
}

struct GenSink {
    specs: Vec<EntrySpec>,
    gen_owner: HashMap<String, usize>,
    used_base: HashSet<String>,
    suffix: String,
}

impl GenSink {
    fn push(&mut self, wav_index: usize, alias_raw: &str, timing: Timing, priority: u8) {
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
        });
        self.gen_owner.insert(alias, idx);
    }

    /// Sequence recordings (continuous multi-mora WAVs) must keep every
    /// occurrence of a repeated alias (e.g. the same `か` mora appearing three
    /// times in `ka-ki-ku-ke-ko-ka-N-ka.wav`). Duplicate aliases in oto.ini
    /// are valid and are selected by offset, so they bypass shared-alias
    /// ownership/deduplication.
    fn push_seq(&mut self, wav_index: usize, alias_raw: &str, timing: Timing) {
        let normalized = normalize_alias(alias_raw, "sample");
        let alias = format_alias_value(&normalized, &self.suffix);
        // In combined VCV+CVVC mode both sequence emitters produce the same
        // trailing release alias; skip an exact duplicate (same WAV, alias and
        // timing) while keeping repeated moras that have different timings.
        if self
            .specs
            .iter()
            .any(|s| s.wav_index == wav_index && s.alias == alias && s.timing == timing)
        {
            return;
        }
        self.specs.push(EntrySpec {
            wav_index,
            alias,
            timing,
            priority: 1,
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
    let n: u8 = a
        .parse()
        .map_err(|_| format!("invalid alias option '{}'", a))?;
    if (1..=7).contains(&n) {
        Ok(n)
    } else {
        Err(format!("alias option must be between 1 and 7, got '{}'", a))
    }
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
        _ => Err(format!(
            "invalid oto type '{}' (expected cv, vcv, cvvc or auto)",
            a
        )),
    }
}

fn take_value(
    inline: Option<&str>,
    args: &[OsString],
    i: &mut usize,
    name: &str,
) -> Result<String, String> {
    if let Some(v) = inline {
        return Ok(v.to_string());
    }
    if *i + 1 >= args.len() {
        return Err(format!("{} needs a value", name));
    }
    *i += 1;
    Ok(args[*i].to_string_lossy().into_owned())
}

/// Parse otogen arguments. `args[0]` must be the voicebank directory.
pub fn parse_options(args: &[OsString]) -> Result<Parsed, String> {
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
    let mut i = 1usize;
    while i < args.len() {
        let a = args[i].to_string_lossy().into_owned();
        if a == "--help" || a == "-h" {
            return Ok(Parsed::Help);
        }
        if a == "--yes" || a == "-y" {
            opts.yes = true;
            i += 1;
            continue;
        }
        if !a.starts_with("--") {
            return Err(format!("unexpected argument '{}'", a));
        }
        let (key, inline) = match a.split_once('=') {
            Some((k, v)) => (k, Some(v)),
            None => (a.as_str(), None),
        };
        match key {
            "--type" | "--oto-type" => {
                let v = take_value(inline, args, &mut i, "--type")?;
                if v.trim().eq_ignore_ascii_case("auto") {
                    opts.explicit_type = None;
                } else {
                    opts.explicit_type = Some(parse_type_choice(&v)?);
                }
            }
            "--format" => {
                let v = take_value(inline, args, &mut i, "--format")?;
                let lv = v.to_ascii_lowercase();
                let ok = matches!(
                    lv.as_str(),
                    "auto" | "hiragana" | "romaji" | "english" | "1" | "2" | "3"
                );
                if !ok {
                    return Err(format!("invalid format option '{}'", v));
                }
                opts.format = lv;
            }
            "--overwrite" => opts.update = false,
            "--update" => opts.update = true,
            "--no-vcv" => opts.vcv_flag = Some(false),
            "--vcv" => {
                opts.vcv_flag = Some(true);
                if let Some(v) = inline {
                    opts.vcv_alias = Some(parse_bool_choice(v)?);
                } else if i + 1 < args.len() {
                    let nv = args[i + 1].to_string_lossy().into_owned();
                    if !nv.starts_with('-') {
                        opts.vcv_alias = Some(parse_bool_choice(&nv)?);
                        i += 1;
                    }
                }
            }
            "--vcv-alias" => {
                let v = take_value(inline, args, &mut i, "--vcv-alias")?;
                opts.vcv_alias = Some(parse_bool_choice(&v)?);
                opts.vcv_flag = Some(true);
            }
            "--no-cvvc" => opts.cvvc_flag = Some(false),
            "--cvvc" => {
                opts.cvvc_flag = Some(true);
                if let Some(v) = inline {
                    opts.cvvc_alias = Some(parse_alias_choice(v, 4)?);
                } else if i + 1 < args.len() {
                    let nv = args[i + 1].to_string_lossy().into_owned();
                    if !nv.starts_with('-') {
                        opts.cvvc_alias = Some(parse_alias_choice(&nv, 4)?);
                        i += 1;
                    }
                }
            }
            "--cvvc-alias" => {
                let v = take_value(inline, args, &mut i, "--cvvc-alias")?;
                opts.cvvc_alias = Some(parse_alias_choice(&v, 4)?);
                opts.cvvc_flag = Some(true);
            }
            "--exclude" => opts.exclude = true,
            "--no-exclude" => opts.exclude = false,
            "--rename" => opts.rename = true,
            "--no-rename" => opts.rename = false,
            "--suffix" => {
                opts.suffix = take_value(inline, args, &mut i, "--suffix")?;
            }
            _ => return Err(format!("unknown otogen option '{}'", key)),
        }
        i += 1;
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
    #[cfg(windows)]
    if let Some(s) = win::acp_to_string(bytes) {
        return s;
    }
    String::from_utf8_lossy(bytes).into_owned()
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
    silent: bool,
    frame_ms: f64,
    peak_rms: f64,
    rms: Vec<f64>,
    f0_hop_ms: f64,
    f0: Vec<f32>,
}

fn analyze_features(path: &Path) -> Result<AudioFeatures, String> {
    let audio = read_audio(path)?;
    if audio.sample_rate == 0 || audio.samples.is_empty() {
        return Err("empty audio".to_string());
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
    let analysis = crate::dsp::analyze(&audio.samples, audio.sample_rate, 60.0, 1000.0);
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

    Ok(AudioFeatures {
        duration_ms,
        active_start_ms,
        active_end_ms,
        voiced_start_ms,
        silent: false,
        frame_ms,
        peak_rms,
        rms,
        f0_hop_ms: hop_ms,
        f0: analysis.f0,
    })
}

fn trailing_cut(f: &AudioFeatures) -> f64 {
    let trailing = (f.duration_ms - f.active_end_ms).max(0.0);
    if trailing > 25.0 {
        trailing - 15.0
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
fn base_timing(f: &AudioFeatures, has_consonant_hint: bool) -> Timing {
    if f.silent {
        return Timing {
            offset: 0,
            consonant: 90,
            cutoff: 0,
            preutterance: 60,
            overlap: 30,
        };
    }
    let offset_ms = (f.active_start_ms - 8.0).max(0.0).min(f.duration_ms);
    let lead_ms = match f.voiced_start_ms {
        Some(v) => (v - offset_ms).max(0.0),
        None => 0.0,
    };
    let voiced_late = lead_ms >= 25.0;
    let has_consonant = has_consonant_hint || voiced_late;
    let (pre_ms, con_ms, ov_ms) = if has_consonant && voiced_late {
        let pre = lead_ms.clamp(35.0, 280.0);
        // Consonant region extends past the vowel onset so sustained notes
        // stay inside the stretchable vowel body.
        let con = (pre + 95.0).clamp(pre + 8.0, 420.0);
        let ov = (pre * 0.8).clamp(10.0, 90.0).min(pre);
        (pre, con, ov)
    } else if has_consonant {
        (55.0, 80.0, 26.0)
    } else {
        (65.0, 85.0, 32.0)
    };
    let cutoff = clamp_cutoff(f, offset_ms, trailing_cut(f), con_ms + 40.0);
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
fn vowel_timing(f: &AudioFeatures) -> Timing {
    if f.silent {
        return base_timing(f, false);
    }
    let start = f.voiced_start_ms.unwrap_or(f.active_start_ms);
    let offset_ms = (start - 5.0).max(0.0).min(f.duration_ms);
    let pre = 55.0;
    let con = 75.0;
    let ov = 28.0;
    let cutoff = clamp_cutoff(f, offset_ms, trailing_cut(f), con + 40.0);
    Timing {
        offset: offset_ms.round() as u32,
        consonant: con as u32,
        cutoff,
        preutterance: pre as u32,
        overlap: ov as u32,
    }
}

/// Timing for an initial-consonant alias (`- k`): playback starts at the
/// active onset and is cut just after the consonant, before the vowel.
fn onset_timing(f: &AudioFeatures) -> Timing {
    if f.silent {
        return base_timing(f, true);
    }
    let offset_ms = (f.active_start_ms - 8.0).max(0.0).min(f.duration_ms);
    let consonant_end = f
        .voiced_start_ms
        .map(|v| v + 8.0)
        .unwrap_or((offset_ms + 90.0).min(f.active_end_ms));
    let playable = (consonant_end - offset_ms).clamp(35.0, 300.0);
    let end_ms = (offset_ms + playable + 8.0).min(f.duration_ms);
    let cutoff = clamp_cutoff(f, offset_ms, f.duration_ms - end_ms, 30.0);
    let con = playable.clamp(40.0, 280.0);
    let pre = (con * 0.85).clamp(25.0, con);
    let ov = (pre * 0.8).clamp(10.0, pre);
    Timing {
        offset: offset_ms.round() as u32,
        consonant: con.round() as u32,
        cutoff,
        preutterance: pre.round() as u32,
        overlap: ov.round() as u32,
    }
}

fn existing_oto_lines(oto_path: &Path) -> Vec<String> {
    match fs::read(oto_path) {
        Ok(bytes) => decode_text(&bytes)
            .lines()
            .map(|l| l.trim_end_matches('\r').to_string())
            .filter(|l| !l.trim().is_empty())
            .collect(),
        Err(_) => Vec::new(),
    }
}

fn line_filename(line: &str) -> Option<String> {
    let (file_part, _) = line.split_once('=')?;
    Some(file_part.trim().to_string())
}

fn resolve_script(opts: &Options, detected: Option<Script>) -> Script {
    match opts.format.to_ascii_lowercase().as_str() {
        "hiragana" | "1" => Script::Hiragana,
        "romaji" | "2" | "english" | "3" => Script::Romaji,
        _ => detected.unwrap_or(Script::Romaji),
    }
}

fn resolve_vcv_style(opts: &Options, script: Script) -> u8 {
    match opts.vcv_alias {
        Some(v) => v.clamp(1, 7),
        None => match script {
            Script::Hiragana => 1,
            Script::Romaji => 2,
        },
    }
}

fn resolve_cvvc_style(opts: &Options, script: Script) -> u8 {
    match opts.cvvc_alias {
        Some(v) => v.clamp(1, 4),
        None => match opts.format.to_ascii_lowercase().as_str() {
            "hiragana" | "1" => 3,
            "english" | "3" => 1,
            "romaji" | "2" => 2,
            _ => {
                if script == Script::Hiragana {
                    3
                } else {
                    2
                }
            }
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
fn detect_bank_script(root: &Path, candidates: &[Candidate]) -> Option<Script> {
    let mut kana = 0usize;
    let mut ascii = 0usize;
    let mut count = |alias: &str| {
        if contains_kana(alias) {
            kana += 1;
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
        Some(Script::Hiragana)
    } else {
        None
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
        if raw.chars().any(|ch| ch == '-' || ch == '_' || ch == '/') {
            if let Some(seq) = parse_mora_sequence(raw) {
                seq_count += 1;
                seq_count_moras += seq.len();
                if seq.iter().any(|m| m.romaji == "n") {
                    seq_has_n = true;
                }
                seq_hit = true;
            }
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
                    "{} multi-mora recording(s) separated by -/_/ ({} moras, CVVC-style N row)",
                    seq_count, seq_count_moras
                ),
            );
        }
        return (
            OtoType::Vcv,
            format!(
                "{} multi-mora recording(s) separated by -/_/ ({} moras)",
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
    }
}

/// VCV style bit flags: (hiragana, romaji, phonemes).
fn style_vcv_flags(style: u8) -> (bool, bool, bool) {
    match style {
        1 => (true, false, false),
        2 => (false, true, false),
        3 => (false, false, true),
        4 => (false, true, true),
        5 => (true, true, false),
        6 => (true, false, true),
        _ => (true, true, true),
    }
}

/// CVVC style bit flags: (hiragana, romaji, phonemes).
fn style_cvvc_flags(style: u8) -> (bool, bool, bool) {
    match style {
        1 => (false, false, true),
        2 => (false, true, true),
        3 => (true, false, true),
        _ => (true, true, true),
    }
}

fn ctx_base_alias(ctx: &CandCtx, script: Script) -> String {
    // Explicit single-token aliases (filename stems or index.csv aliases) are
    // rendered in the selected script (e.g. `si` -> `し`, `か` -> `ka`).
    // Explicit multi-token aliases such as `k a` are kept verbatim.
    let is_multi_token = ctx.alias_raw.split_whitespace().count() > 1;
    if ctx.from_index && is_multi_token {
        return normalize_alias(&ctx.alias_raw, "sample");
    }
    if let Some(m) = &ctx.mora {
        return m.display(script);
    }
    normalize_alias(&ctx.alias_raw, "sample")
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

/// Render a preceding-sound token (`-`, `n` or a vowel) for hiragana aliases.
fn prev_text(prev: &str, script: Script) -> String {
    match script {
        Script::Romaji => prev.to_string(),
        Script::Hiragana => match prev {
            "-" => "-".to_string(),
            "n" => "ん".to_string(),
            v => vowel_text(v, Script::Hiragana),
        },
    }
}

/// All aliases for one VCV transition in the scripts enabled by a VCV style.
fn vcv_alias_texts(
    prev: Option<&str>,
    mora: &Mora,
    hira: bool,
    roma: bool,
    phon: bool,
) -> Vec<String> {
    let mut out = Vec::new();
    let p_roma = prev.unwrap_or("-");
    if hira {
        let p = match prev {
            None => "-".to_string(),
            Some(p) => prev_text(p, Script::Hiragana),
        };
        out.push(format!("{} {}", p, mora.kana));
    }
    if roma {
        out.push(format!("{} {}", p_roma, mora.romaji));
    }
    if phon {
        let alias = if mora.has_consonant() {
            match mora.vowel() {
                Some(v) => format!("{} {} {}", p_roma, mora.consonant, v),
                None => format!("{} {}", p_roma, mora.consonant),
            }
        } else {
            match mora.vowel() {
                Some(v) => format!("{} {}", p_roma, v),
                None => format!("{} {}", p_roma, mora.romaji),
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
    style: u8,
    timing: Timing,
) {
    let (hira, roma, phon) = style_vcv_flags(style);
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
        for alias in vcv_alias_texts(prev, mora, hira, roma, phon) {
            sink.push(wav_index, &alias, timing, 0);
        }
    }
}

/// Dedicated VCV recording aliases (e.g. `a_ka.wav`, `_shi.wav`, `n_ka.wav`,
/// or an index.csv alias such as `a k a`) rendered in the selected VCV style
/// instead of expanding all preceding sounds.
fn vcv_dedicated_aliases(vcv: &VcvAlias, style: u8) -> Vec<String> {
    let (hira, roma, phon) = style_vcv_flags(style);
    vcv_alias_texts(Some(&vcv.prev), &vcv.mora, hira, roma, phon)
}

fn emit_cvvc(
    sink: &mut GenSink,
    wav_index: usize,
    mora: &Mora,
    style: u8,
    exclude: bool,
    base_t: Timing,
    vow_t: Timing,
    ons_t: Timing,
) {
    let (hira, roma, phon) = style_cvvc_flags(style);
    let Some(v) = mora.vowel() else {
        // Consonant-only mora such as "n".
        let mut alt = false;
        if hira {
            sink.push(wav_index, &mora.kana, base_t, 0);
            alt = true;
        }
        if roma {
            sink.push(wav_index, &mora.romaji, base_t, 0);
            alt = true;
        }
        if phon && !(exclude && alt) {
            sink.push(wav_index, &mora.consonant, base_t, 0);
        }
        if mora.has_consonant() {
            sink.push(wav_index, &format!("- {}", mora.consonant), ons_t, 0);
        }
        return;
    };

    if !mora.has_consonant() {
        // Vowel-only recording: full alias / standalone vowel alias coincide.
        let vp = 2;
        if hira {
            sink.push(wav_index, &mora.kana, base_t, vp);
        }
        if roma {
            sink.push(wav_index, &mora.romaji, base_t, vp);
        } else if phon && !(exclude && hira) {
            sink.push(wav_index, &mora.romaji, base_t, vp);
        }
        sink.push(wav_index, &format!("{} -", v), vow_t, vp);
        return;
    }

    // CV recording: consonant + vowel transition aliases.
    let vp = 1;
    let mut alt = false;
    if hira {
        sink.push(wav_index, &mora.kana, base_t, 0);
        alt = true;
    }
    if roma {
        sink.push(wav_index, &mora.romaji, base_t, 0);
        alt = true;
    }
    if phon && !(exclude && alt) {
        sink.push(
            wav_index,
            &format!("{} {}", mora.consonant, v),
            base_t,
            0,
        );
    }

    // Standalone vowel alias (owned by a vowel-only recording when present).
    let mut alt_v = false;
    if hira {
        sink.push(wav_index, &vowel_text(v, Script::Hiragana), vow_t, vp);
        alt_v = true;
    }
    if roma {
        sink.push(wav_index, v, vow_t, vp);
    } else if phon && !(exclude && alt_v) {
        sink.push(wav_index, v, vow_t, vp);
    }

    // Initial consonant and trailing vowel boundary aliases.
    sink.push(wav_index, &format!("- {}", mora.consonant), ons_t, 0);
    sink.push(wav_index, &format!("{} -", v), vow_t, vp);
}

/// Split a multi-mora recording into `count` `(start_ms, end_ms)` segments
/// inside its active region, snapping internal boundaries to nearby RMS energy
/// dips around uniform beat spacing.
fn segment_mora_audio(f: &AudioFeatures, count: usize) -> Vec<(f64, f64)> {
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

    // Lightly smooth RMS (~10 ms window) so single-sample transients don't skew
    // boundary snapping.
    let n = f.rms.len();
    let rad = 2usize;
    let mut smooth = vec![0.0f64; n];
    for i in 0..n {
        let a = i.saturating_sub(rad);
        let b = (i + rad + 1).min(n);
        let sum: f64 = f.rms[a..b].iter().sum();
        smooth[i] = sum / (b - a) as f64;
    }

    let mut bounds = Vec::with_capacity(count + 1);
    bounds.push(start);
    let half_win = (step * 0.25).min(220.0);
    let min_seg = (step * 0.45).max(50.0);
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
                let score = norm_e + 0.15 * dist * dist;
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

    (0..count).map(|i| (bounds[i], bounds[i + 1])).collect()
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
) -> Timing {
    let offset_ms = if is_first {
        (seg_start - 8.0).max(0.0).min(f.duration_ms)
    } else {
        seg_start.max(0.0).min(f.duration_ms)
    };
    let seg_len = (seg_end - offset_ms).max(40.0);
    let lead_ms = local_voiced_onset_ms(f, seg_start, seg_end)
        .map(|v| (v - offset_ms).max(0.0))
        .unwrap_or(0.0);
    let (pre_ms, con_ms, ov_ms) = if has_cons && lead_ms >= 20.0 {
        let pre = lead_ms.clamp(35.0, (seg_len * 0.45).max(40.0).min(240.0));
        let con = (pre + 90.0).clamp(pre + 8.0, (seg_len * 0.75).max(pre + 8.0).min(380.0));
        let ov = (pre * 0.85).clamp(10.0, 90.0).min(pre);
        (pre, con, ov)
    } else if has_cons {
        let pre = 60.0_f64.min(seg_len * 0.35);
        let con = (pre + 60.0).clamp(pre + 8.0, (seg_len * 0.7).max(pre + 8.0));
        let ov = (pre * 0.8).clamp(10.0, pre);
        (pre, con, ov)
    } else {
        let pre = 55.0_f64.min(seg_len * 0.35);
        let con = (pre + 45.0).clamp(pre + 8.0, (seg_len * 0.65).max(pre + 8.0));
        let ov = (pre * 0.75).clamp(10.0, pre);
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
) -> Timing {
    if is_first {
        return seq_mora_timing(f, seg_start, seg_end, true, has_cons);
    }
    let pre_pad = 110.0_f64.min((seg_start - prev_start).max(40.0) * 0.25);
    let offset_ms = (seg_start - pre_pad).max(0.0).min(f.duration_ms);
    let pre_ms = pre_pad.clamp(40.0, 140.0);
    let ov_ms = (pre_ms * 0.85).clamp(10.0, pre_ms);
    let seg_len = (seg_end - offset_ms).max(40.0);
    let extra = if has_cons { 95.0 } else { 75.0 };
    let con_ms = (pre_ms + extra).clamp(pre_ms + 8.0, (seg_len * 0.8).max(pre_ms + 8.0).min(380.0));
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

fn seq_onset_timing(f: &AudioFeatures, seg_start: f64, seg_end: f64) -> Timing {
    let offset_ms = (seg_start - 8.0).max(0.0).min(f.duration_ms);
    let seg_len = (seg_end - offset_ms).max(40.0);
    let consonant_end = local_voiced_onset_ms(f, seg_start, seg_end)
        .map(|v| v + 8.0)
        .unwrap_or((offset_ms + 110.0).min(seg_end));
    let playable = (consonant_end - offset_ms).clamp(35.0, (seg_len * 0.45).max(40.0).min(240.0));
    let end_ms = (offset_ms + playable + 8.0).min(seg_end).min(f.duration_ms);
    let cutoff = clamp_cutoff(f, offset_ms, f.duration_ms - end_ms, 30.0);
    let con = playable.clamp(40.0, 240.0);
    let pre = (con * 0.85).clamp(25.0, con);
    let ov = (pre * 0.8).clamp(10.0, pre);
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
) -> Timing {
    let left_span = (boundary_ms - prev_start).max(40.0);
    let right_span = (next_end - boundary_ms).max(40.0);
    let offset_ms = (boundary_ms - 110.0_f64.min(left_span * 0.35))
        .max(0.0)
        .min(f.duration_ms);
    let end_ms = (boundary_ms + 120.0_f64.min(right_span * 0.4))
        .max(offset_ms + 40.0)
        .min(f.duration_ms);
    let pre_ms = (boundary_ms - offset_ms).clamp(35.0, 140.0);
    let ov_ms = (pre_ms * 0.9).clamp(10.0, pre_ms);
    let con_ms = (pre_ms + 30.0).clamp(pre_ms + 5.0, (end_ms - offset_ms).max(pre_ms + 5.0));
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

fn seq_trailing_timing(f: &AudioFeatures, seg_start: f64, seg_end: f64) -> Timing {
    let seg_len = (seg_end - seg_start).max(40.0);
    let tail = 210.0_f64.min(seg_len * 0.45);
    let offset_ms = (seg_end - tail).max(seg_start).max(0.0).min(f.duration_ms);
    let pre_ms = (tail * 0.5).clamp(30.0, 110.0);
    let ov_ms = (pre_ms * 0.9).clamp(10.0, pre_ms);
    let con_ms = tail.clamp(pre_ms, 240.0);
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

fn emit_seq_vcv(
    sink: &mut GenSink,
    wav_index: usize,
    moras: &[Mora],
    segs: &[(f64, f64)],
    f: &AudioFeatures,
    style: u8,
) {
    let (hira, roma, phon) = style_vcv_flags(style);
    for (k, mora) in moras.iter().enumerate() {
        let (s_k, e_k) = segs[k];
        let prev = if k == 0 {
            None
        } else {
            Some(mora_end_sound(&moras[k - 1]))
        };
        let prev_start = if k == 0 { s_k } else { segs[k - 1].0 };
        let t = seq_vcv_timing(f, prev_start, s_k, e_k, k == 0, mora.has_consonant());
        for alias in vcv_alias_texts(prev, mora, hira, roma, phon) {
            sink.push_seq(wav_index, &alias, t);
        }
    }
    if let Some(last) = moras.last() {
        let last_i = moras.len() - 1;
        let tail_t = seq_trailing_timing(f, segs[last_i].0, segs[last_i].1);
        sink.push_seq(wav_index, &format!("{} -", mora_end_sound(last)), tail_t);
    }
}

fn emit_seq_cvvc(
    sink: &mut GenSink,
    wav_index: usize,
    moras: &[Mora],
    segs: &[(f64, f64)],
    f: &AudioFeatures,
    style: u8,
    exclude: bool,
) {
    let (hira, roma, phon) = style_cvvc_flags(style);
    if moras.is_empty() {
        return;
    }

    // Initial onset alias (`- k` for consonant-initial, `- a` for vowel-initial).
    let first = &moras[0];
    let ons_t = seq_onset_timing(f, segs[0].0, segs[0].1);
    if first.has_consonant() {
        sink.push_seq(wav_index, &format!("- {}", first.consonant), ons_t);
    } else if let Some(v) = first.vowel() {
        sink.push_seq(wav_index, &format!("- {}", v), ons_t);
    }

    for (k, mora) in moras.iter().enumerate() {
        let (s_k, e_k) = segs[k];
        let base_t = seq_mora_timing(f, s_k, e_k, k == 0, mora.has_consonant());

        let mut alt = false;
        if hira {
            sink.push_seq(wav_index, &mora.kana, base_t);
            alt = true;
        }
        if roma {
            sink.push_seq(wav_index, &mora.romaji, base_t);
            alt = true;
        }
        if phon && !(exclude && alt) {
            let ph = if mora.has_consonant() {
                match mora.vowel() {
                    Some(v) => format!("{} {}", mora.consonant, v),
                    None => mora.consonant.clone(),
                }
            } else {
                mora.romaji.clone()
            };
            sink.push_seq(wav_index, &ph, base_t);
        }

        // Inter-mora VC / VV transition alias (e.g. `a k`, `a a`, `n k`).
        if k + 1 < moras.len() {
            let next = &moras[k + 1];
            let next_start = if next.has_consonant() {
                next.consonant.as_str()
            } else {
                next.vowel().unwrap_or(next.romaji.as_str())
            };
            let prev_end = mora_end_sound(mora);
            let tr_t = seq_transition_timing(f, segs[k + 1].0, s_k, segs[k + 1].1);
            sink.push_seq(wav_index, &format!("{} {}", prev_end, next_start), tr_t);
        }
    }

    // Trailing release alias (`a -` or `n -`).
    let last_i = moras.len() - 1;
    let last = &moras[last_i];
    let tail_t = seq_trailing_timing(f, segs[last_i].0, segs[last_i].1);
    sink.push_seq(wav_index, &format!("{} -", mora_end_sound(last)), tail_t);
}

/// Generate `oto.ini` in `opts.dir` using the explicitly selected type, or CV
/// when no type was selected.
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
    for (i, w) in wavs.iter().enumerate() {
        if !needed[i] {
            continue;
        }
        match analyze_features(&w.path) {
            Ok(f) => features[i] = Some(f),
            Err(e) => {
                failed[i] = true;
                skipped.push(format!("{}: {}", w.filename, e));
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
            // Leading separators (`-ka`, `_shi`) are still dedicated VCV
            // initial-transition entries, and space-separated `a ka` aliases
            // (no separator) stay dedicated VCV aliases too.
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
    let script = resolve_script(opts, detected_script);
    let vcv_style = resolve_vcv_style(opts, script);
    let cvvc_style = resolve_cvvc_style(opts, script);
    // Classic Japanese CVVC banks (hiragana CV + romaji/phoneme boundaries)
    // do not repeat the phoneme CV alias (`k a`) when hiragana exists.
    let effective_exclude = opts.exclude
        || (has_sequence
            && script == Script::Hiragana
            && opts.cvvc_alias.is_none());
    let (want_vcv, want_cvvc) = kind_flags(kind);

    let mut specs: Vec<EntrySpec> = Vec::new();
    let mut used_base: HashSet<String> = HashSet::new();

    // Pass 1: base / CV aliases from index.csv or filename stems.
    for ctx in &contexts {
        if failed[ctx.wav_index] {
            continue;
        }
        let Some(f) = features[ctx.wav_index].as_ref() else {
            continue;
        };
        if let Some(seq) = &ctx.seq {
            if kind == OtoType::Cv {
                let segs = segment_mora_audio(f, seq.len());
                for (k, mora) in seq.iter().enumerate() {
                    let (s_k, e_k) = segs[k];
                    let t = seq_mora_timing(f, s_k, e_k, k == 0, mora.has_consonant());
                    // Sequence entries keep every repeated mora (e.g. three
                    // `か` in ka-ki-ku-ke-ko-ka-N-ka.wav) with its own timing;
                    // they are not renamed to `_2`/`_3`.
                    let alias = format_alias_value(
                        &normalize_alias(&mora.display(script), "sample"),
                        &opts.suffix,
                    );
                    specs.push(EntrySpec {
                        wav_index: ctx.wav_index,
                        alias,
                        timing: t,
                        priority: 0,
                    });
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
        let base_t = base_timing(f, has_cons_hint);
        let mut base_aliases: Vec<String> = Vec::new();
        match kind {
            OtoType::Cv => {
                base_aliases.push(ctx_base_alias(ctx, script));
            }
            OtoType::Vcv => {
                if let Some(vcv) = &ctx.vcv {
                    // Dedicated VCV recording: normalize its alias (e.g.
                    // `a_ka`/`a_ka.wav` -> `a ka` or `あ か`) rather than
                    // expanding it into every preceding sound.
                    base_aliases.extend(vcv_dedicated_aliases(vcv, vcv_style));
                } else if ctx.mora.is_none() {
                    base_aliases.push(normalize_alias(&ctx.alias_raw, "sample"));
                } else {
                    base_aliases.push(ctx_base_alias(ctx, script));
                }
            }
            OtoType::Cvvc => {
                if ctx.mora.is_none() {
                    if let Some(vcv) = &ctx.vcv {
                        base_aliases.extend(vcv_dedicated_aliases(vcv, vcv_style));
                    } else {
                        base_aliases.push(normalize_alias(&ctx.alias_raw, "sample"));
                    }
                }
            }
            OtoType::VcvCvvc => {
                if let Some(vcv) = &ctx.vcv {
                    base_aliases.extend(vcv_dedicated_aliases(vcv, vcv_style));
                } else if ctx.mora.is_none() {
                    base_aliases.push(normalize_alias(&ctx.alias_raw, "sample"));
                } else {
                    base_aliases.push(ctx_base_alias(ctx, script));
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
    if want_vcv || want_cvvc {
        for ctx in &contexts {
            if failed[ctx.wav_index] {
                continue;
            }
            let Some(f) = features[ctx.wav_index].as_ref() else {
                continue;
            };
            if let Some(seq) = &ctx.seq {
                let segs = segment_mora_audio(f, seq.len());
                if want_vcv {
                    emit_seq_vcv(&mut sink, ctx.wav_index, seq, &segs, f, vcv_style);
                }
                if want_cvvc {
                    emit_seq_cvvc(
                        &mut sink,
                        ctx.wav_index,
                        seq,
                        &segs,
                        f,
                        cvvc_style,
                        effective_exclude,
                    );
                }
                continue;
            }
            if want_vcv && ctx.vcv.is_none() {
                if let Some(mora) = ctx.mora.as_ref() {
                    let base_t = base_timing(f, mora.has_consonant());
                    emit_vcv(&mut sink, ctx.wav_index, mora, vcv_style, base_t);
                }
            }
            // A dedicated VCV alias (`a ka`, `n あ`, ...) has no CV mora and
            // is not expanded here; the ambiguous `n a` entry parses as な
            // and therefore can still provide CVVC aliases.
            if want_cvvc {
                if let Some(mora) = ctx.mora.as_ref() {
                    let base_t = base_timing(f, mora.has_consonant());
                    let vow_t = vowel_timing(f);
                    let ons_t = onset_timing(f);
                    emit_cvvc(
                        &mut sink,
                        ctx.wav_index,
                        mora,
                        cvvc_style,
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
    if specs.is_empty() {
        return Err(format!(
            "no readable .wav files found in {} ({} skipped)",
            root.display(),
            skipped.len()
        ));
    }
    let mut is_seq_wav = vec![false; wavs.len()];
    for ctx in &contexts {
        if ctx.seq.is_some() {
            is_seq_wav[ctx.wav_index] = true;
        }
    }
    specs.sort_by(|a, b| {
        a.wav_index.cmp(&b.wav_index).then_with(|| {
            if is_seq_wav[a.wav_index] {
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
    let old_lines = existing_oto_lines(&oto_path);
    let backup = if oto_path.exists() {
        let bak = root.join("oto.ini.bak");
        fs::copy(&oto_path, &bak)
            .map_err(|e| format!("cannot back up oto.ini to {}: {}", bak.display(), e))?;
        Some(bak)
    } else {
        None
    };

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
    fs::write(&oto_path, content.as_bytes())
        .map_err(|e| format!("cannot write {}: {}", oto_path.display(), e))?;

    Ok(Summary {
        oto_path,
        backup,
        oto_type: kind,
        wav_found: wavs.len(),
        entries,
        skipped,
        index_entries,
    })
}

fn prompt_oto_type(detected: OtoType, reason: &str) -> Result<OtoType, String> {
    println!();
    println!("=== moresampler-rs otogen: automatic oto.ini generation ===");
    println!("Auto-detected bank type: {} ({})", detected.label(), reason);
    println!("Choose the oto.ini type to render:");
    println!("  1) CV    - one alias per sample / per mora (e.g. ka, a)");
    println!("  2) VCV   - CV aliases + VCV aliases (e.g. - ka, a ka, i ka, ...)");
    println!("  3) CVVC  - CVVC aliases (e.g. ka, k a, a, - k, a -, ...)");
    let default_num = match detected {
        OtoType::Cv => "1",
        OtoType::Vcv => "2",
        OtoType::Cvvc | OtoType::VcvCvvc => "3",
    };
    loop {
        print!(
            "Select 1/2/3 [{} = {}]: ",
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
                "no choice entered; oto.ini was not changed (run again and select 1, 2 or 3, or pass --type cv|vcv|cvvc or --yes)"
                    .to_string(),
            );
        }
        match line.trim().to_ascii_lowercase().as_str() {
            "" => return Ok(detected),
            "1" | "cv" => return Ok(OtoType::Cv),
            "2" | "vcv" => return Ok(OtoType::Vcv),
            "3" | "cvvc" => return Ok(OtoType::Cvvc),
            "q" | "quit" | "exit" => return Err("cancelled by user".to_string()),
            other => println!(
                "Invalid choice '{}'. Please enter 1 (CV), 2 (VCV) or 3 (CVVC).",
                other
            ),
        }
    }
}

fn resolve_kind(opts: &Options) -> Result<OtoType, String> {
    if let Some(k) = opts.explicit_kind() {
        return Ok(k);
    }
    if opts.yes {
        return Ok(OtoType::Cv);
    }
    let (detected, reason) = detect_bank_type(opts);
    prompt_oto_type(detected, &reason)
}

fn print_summary(s: &Summary) {
    println!("moresampler-rs otogen: generated {}", s.oto_path.display());
    println!(
        "  type: {} | wav files: {} | entries: {} | index.csv aliases: {} | skipped: {}",
        s.oto_type.label(),
        s.wav_found,
        s.entries,
        s.index_entries,
        s.skipped.len()
    );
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
        "oto.ini generated successfully.\n\nType: {}\nFile: {}\nWAV files found: {}\nGenerated entries: {}\nSkipped entries: {}",
        s.oto_type.label(),
        s.oto_path.display(),
        s.wav_found,
        s.entries,
        s.skipped.len()
    );
    if let Some(b) = &s.backup {
        t.push_str(&format!("\nBackup: {}", b.display()));
    }
    t
}

/// Entry point used by `main.rs`. `drag_drop` is true for the single-directory
/// invocation produced when a folder is dropped onto the executable.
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
        Parsed::Run(opts) => {
            let kind = match resolve_kind(&opts) {
                Ok(k) => k,
                Err(e) => {
                    if e == "cancelled by user" {
                        println!("moresampler-rs otogen: cancelled by user; oto.ini was not changed.");
                        return ExitCode::SUCCESS;
                    }
                    eprintln!("moresampler-rs otogen: {}", e);
                    if show_gui {
                        show_message(&format!("Cannot generate oto.ini:\n\n{}", e), true);
                    }
                    return ExitCode::from(1);
                }
            };
            println!("moresampler-rs otogen: rendering {} oto.ini...", kind.label());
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
        assert_eq!(style_vcv_flags(1), (true, false, false));
        assert_eq!(style_vcv_flags(2), (false, true, false));
        assert_eq!(style_vcv_flags(3), (false, false, true));
        assert_eq!(style_vcv_flags(4), (false, true, true));
        assert_eq!(style_vcv_flags(7), (true, true, true));
        assert_eq!(style_cvvc_flags(1), (false, false, true));
        assert_eq!(style_cvvc_flags(2), (false, true, true));
        assert_eq!(style_cvvc_flags(3), (true, false, true));
        assert_eq!(style_cvvc_flags(4), (true, true, true));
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
        let f = analyze_features(&tmp).unwrap();
        let t = base_timing(&f, false);
        assert!(t.preutterance > 0 && t.overlap > 0 && t.consonant >= t.preutterance);
        assert!(t.cutoff < 50);
        let _ = fs::remove_file(&tmp);
    }

    #[test]
    fn cutoff_trims_trailing_silence_from_end() {
        let tmp = std::env::temp_dir().join("moresampler_rs_otogen_tail_test.wav");
        let samples = synthetic_tone(0.3, 220.0, 0.3);
        crate::audio::write_wav(&tmp, &samples, 44100, 16).unwrap();
        let f = analyze_features(&tmp).unwrap();
        let t = base_timing(&f, true);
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
        let base = Options::new(root.clone());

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
        assert!(text.contains("ka.wav=あ か,"), "{}", text);
        assert!(text.contains("ka.wav=ん か,"), "{}", text);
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
        let opts = Options::new(root.clone());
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
        let mut hira = Options::new(root.clone());
        hira.format = "hiragana".to_string();
        let s = generate_as(&hira, OtoType::Vcv).unwrap();
        let text = fs::read_to_string(&s.oto_path).unwrap();
        assert_eq!(oto_aliases_for(&text, "_shi.wav"), vec!["- し"]);
        assert_eq!(oto_aliases_for(&text, "-ka.wav"), vec!["- か"]);
        assert_eq!(oto_aliases_for(&text, "a ka.wav"), vec!["あ か"]);

        // Style 7 emits hiragana + romaji + phoneme forms for a dedicated entry.
        let mut all = Options::new(root.clone());
        all.format = "romaji".to_string();
        all.vcv_alias = Some(7);
        let s = generate_as(&all, OtoType::Vcv).unwrap();
        let text = fs::read_to_string(&s.oto_path).unwrap();
        let mut aliases = oto_aliases_for(&text, "a ka.wav");
        aliases.sort();
        assert_eq!(aliases, vec!["a k a", "a ka", "あ か"]);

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
        let opts = Options::new(root.clone());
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
        let opts = Options::new(root.clone());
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
        let mut opts = Options::new(root.clone());
        opts.format = "hiragana".to_string();
        let s = generate_as(&opts, OtoType::Vcv).unwrap();
        let text = fs::read_to_string(&s.oto_path).unwrap();
        assert_eq!(oto_aliases_for(&text, "na.wav"), vec!["ん あ"]);
        assert!(!text.contains("na.wav=- な,"), "{}", text);

        // In CVVC mode the same alias is the phoneme spelling of な. Remove the
        // hiragana oto.ini first so auto script detection starts fresh.
        let _ = fs::remove_file(root.join("oto.ini"));
        let opts = Options::new(root.clone());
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

        // Hiragana format converts romaji index aliases (and kunrei spellings).
        let mut opts = Options::new(root.clone());
        opts.format = "hiragana".to_string();
        let s = generate_as(&opts, OtoType::Cv).unwrap();
        let text = fs::read_to_string(&s.oto_path).unwrap();
        for expected in ["ka.wav=か,", "si.wav=し,", "a.wav=あ,"] {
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
            "ka.wav=あ か,",
            "ka.wav=a ka,",
            "ka.wav=ん か,",
            "ka.wav=n ka,",
            "si.wav=し,",
            "si.wav=a si,",
            "si.wav=ん し,",
        ] {
            assert!(text.contains(expected), "missing '{}' in:\n{}", expected, text);
        }

        // CVVC with --exclude drops phoneme aliases when other forms exist.
        let mut opts = Options::new(root.clone());
        opts.format = "hiragana".to_string();
        opts.exclude = true;
        let s = generate_as(&opts, OtoType::Cvvc).unwrap();
        let text = fs::read_to_string(&s.oto_path).unwrap();
        for expected in [
            "ka.wav=か,",
            "ka.wav=- k,",
            "a.wav=a -,",
            "si.wav=し,",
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
        let mut opts = Options::new(root.clone());
        opts.format = "romaji".to_string();
        let s = generate_as(&opts, OtoType::Cv).unwrap();
        let text = fs::read_to_string(&s.oto_path).unwrap();
        for expected in ["ka.wav=ka,", "si.wav=shi,", "a.wav=a,"] {
            assert!(text.contains(expected), "missing '{}' in:\n{}", expected, text);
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
        let opts = Options::new(root.clone());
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
        let mut opts = Options::new(root.clone());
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
        let mut opts = Options::new(root.clone());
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
}
