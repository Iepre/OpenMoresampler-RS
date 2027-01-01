//! UTAU resampler command line parsing.
//!
//! Classic resampler invocation (as used by OpenUtau):
//!   resampler <in.wav> <out.wav> <pitch> <velocity> [flags] [offset_ms]
//!             [length_ms] [consonant_ms] [cutoff_ms] [volume] [modulation]
//!             [!tempo] [pitchbend]
//!
//! Positions follow OpenMoresampler's `resampler_args.c` (argv[0] is the exe).

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::PathBuf;

use crate::flags::{parse_flags, FlagTable, Flags};

#[derive(Clone, Debug)]
pub struct ResamplerArgs {
    pub in_path: PathBuf,
    pub out_path: PathBuf,
    pub pitch: String,
    pub velocity: f32,
    pub flags: Flags,

    /// Region offset in seconds.
    pub offset: f32,
    /// Required output length in seconds, or -1 when not supplied.
    pub length_require: f32,
    /// Consonant / fixed region length in seconds.
    pub fixed_length: f32,
    /// Cutoff (end blank) in seconds. Negative means "length from offset".
    pub end_blank: f32,
    /// Volume percentage (100 = unity).
    pub volume: f32,
    /// Modulation percentage (0 = ignore source pitch contour).
    pub modulation: f32,
    /// Tempo from the "!BPM" argument. 0 if not supplied / invalid.
    pub tempo: f32,
    /// Pitch bend points in cents, one per 0.625/tempo seconds.
    pub pitch_bend: Vec<f32>,
    /// True when output path is "nul" (analysis-only invocation).
    pub analysis_only: bool,
}

#[derive(Debug)]
pub enum ArgError {
    Usage(String),
}

impl std::fmt::Display for ArgError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ArgError::Usage(s) => write!(f, "{}", s),
        }
    }
}

pub fn usage_text() -> &'static str {
    "moresampler-rs - native 64-bit UTAU/OpenUtau resampler (full Moresampler modes)\n\
     \n\
     Modes are detected from the arguments, like Moresampler / OpenMoresampler:\n\
       moresampler-rs <in.wav> <out.wav> <pitch> <velocity> [flags] [offset_ms]\n\
                     [length_ms] [consonant_ms] [cutoff_ms] [volume] [modulation]\n\
                     [!tempo] [pitchbend]\n\
           Resampler mode (uses the native Rust DSP engine).\n\
       moresampler-rs <out.wav> <in.wav> <offset_ms> <length_expr> <p1> <p2> <p3>\n\
                     <v1> <v2> <v3> <v4> <overlap> <p4> [p5 v5] [LAST_NOTE]\n\
           Wavtool mode (native Rust): UTAU/OpenUtau chain-call phrases with\n\
           envelope and overlap mixing, or presamp-style direct accumulation\n\
           when the input name without its first two characters equals the\n\
           output name. Renders on LAST_NOTE or the last temp.bat note.\n\
       moresampler-rs <voicebank_dir> [otogen options]\n\
       moresampler-rs --otogen <voicebank_dir> [otogen options]\n\
       moresampler-rs otogen <voicebank_dir> [otogen options]\n\
           Automatic oto.ini generation (native Rust, no companion needed).\n\
           Drop a folder onto moresampler-rs.exe or pass the folder path.\n\
           Scans the folder recursively for .wav files, reads index.csv when\n\
           present (wav_file,alias[,alias...]), ignores unrelated files, backs\n\
           up an existing oto.ini to oto.ini.bak and writes oto.ini.\n\
           Otogen auto-detects the likely bank type and alias script, then\n\
           asks for CV / VCV / CVVC / C+V English / Arpasing / Chinese CVVC\n\
           and alias naming before\n\
           rendering oto.ini. Naming choices: 1) Romaji, 2) Hiragana,\n\
           3) Katakana, 4) RMJ+HRNG (Romaji+Hiragana),\n\
           5) RMJ_HRNG+KTNK (3 scripts). English ARPAbet banks (C+V and Arpasing):\n\
                                        ARPAbet aliases, only encoding asked\n\
                                        (Arpasing also asks the effort level).\n\
           Multi-mora names separated by \"-\", \"_\" or \"/\" are split into\n\
           moras and rendered as CV, VCV or CVVC sequence entries.\n\
           Otogen options (all optional; explicit flags skip the question):\n\
             --type cv|vcv|cvvc|c+v|arpasing|chinese|auto   render without asking; auto asks\n\
             --format auto|romaji|hiragana|katakana|kunrei|english|\n\
                      romaji_hiragana|romaji_hiragana_katakana|all|1|2|3\n\
                                       alias naming / script (1/2/3 = legacy\n\
                                       hiragana/romaji/english; kunrei =\n\
                                       Kunrei-shiki romaji; ignored for C+V English)\n\
             --naming 1|2|3|4|5|auto   naming choice (same as prompt):\n\
                                       1 Romaji, 2 Hiragana, 3 Katakana,\n\
                                       4 Romaji+Hiragana, 5 all three\n\
             --yes, -y                 skip prompts; CV defaults (C+V stays C+V)\n\
             --overwrite | --update    replace oto.ini or keep unrelated entries\n\
             --vcv [1..15] | --no-vcv  VCV aliases and style (1-7 classic,\n\
                                       8 Katakana, 9 Kata+Phon, 10 Hira+Kata,\n\
                                       11 Hira+Kata+Phon, 12 Hira+Kata+Roma,\n\
                                       13 all, 14 Kata+Roma, 15 Kata+Roma+Phon)\n\
             --cvvc [1..8] | --no-cvvc CVVC aliases and style (1-4 classic,\n\
                                       5 Kata+Phon, 6 Hira+Kata+Phon,\n\
                                       7 Hira+Kata+Roma+Phon, 8 Kata+Roma+Phon)\n\
             --vcv-alias N | --cvvc-alias N   style when combining both sets\n\
             --exclude | --no-exclude  omit phoneme aliases when other forms exist\n\
             --rename | --no-rename    rename duplicates (C+V drops them)\n\
             --suffix TEXT             suffix appended to every alias\n\
             --effort low|default|high|custom\n\
                                       otogen effort level (asked if omitted; not\n\
                                       for C+V English): low = 1 pass, default = 3,\n\
                                       high = 7, custom = choose pass count\n\
             --passes N                pass count for custom effort (1-64)\n\
             --corpus DIR              read-only oto.ini corpus root\n\
             --no-corpus               disable corpus learning\n\
             --dry-run                 preview: render but do not write\n\
                                       oto.ini (oto.ini.bak is untouched)\n\
             --report PATH             write a JSON run summary to PATH\n\
                                       ('-' = stdout; pairs well with\n\
                                       --dry-run)\n\
             --help, -h                show full otogen help\n\
       moresampler-rs <file.llsm>\n\
           Synthesize an LLSM/LMIX data pack to output.wav (delegated to an\n\
           optional companion moresampler-c.exe, not bundled).\n\
     \n\
     Standard resampler flags: g t Y e b A P u Mt Mb Md Mm Ms ME Mo Mr MC MG\n\
       MD _m Me _f _o _s Mp M<n>, plus OpenUtau expression flags B (breathiness)\n\
       and H (low-pass).\n\
     \n\
     Other options:\n\
       --help, -h, /?     show this help\n\
       --version          show version\n\
       --selftest         run built-in DSP self test\n"
}

/// MIDI note number from a UTAU note name such as A3, C#4, Bb2.
/// Returns None when the name is not a valid note.
pub fn midi_from_note(note: &str) -> Option<i32> {
    let bytes = note.as_bytes();
    let n = bytes.len();
    if n != 2 && n != 3 {
        return None;
    }
    let mut letter = bytes[0];
    if letter.is_ascii_lowercase() {
        letter = letter.to_ascii_uppercase();
    }
    if !(b'A'..=b'G').contains(&letter) {
        return None;
    }
    let last = bytes[n - 1];
    if !last.is_ascii_digit() {
        return None;
    }
    let accidental = if n == 3 {
        match bytes[1] {
            b'#' => 1,
            b'b' => -1,
            _ => return None,
        }
    } else {
        0
    };
    let octave = (last - b'0') as i32;
    // Pitch classes indexed by A..G.
    const PITCH_CLASS: [i32; 7] = [9, 11, 0, 2, 4, 5, 7];
    let idx = (letter - b'A') as usize;
    Some(PITCH_CLASS[idx] + 12 * (octave + 1) + accidental)
}

pub fn midi_to_hz(midi: f64) -> f64 {
    440.0 * 2f64.powf((midi - 69.0) / 12.0)
}

/// Note frequency from the pitch argument. Accepts normal note names and
/// falls back to numeric frequencies in Hz (useful for manual testing).
pub fn pitch_to_hz(pitch: &str) -> Option<f64> {
    if let Some(m) = midi_from_note(pitch.trim()) {
        return Some(midi_to_hz(m as f64));
    }
    if let Ok(v) = pitch.trim().parse::<f64>() {
        if v.is_finite() && v >= 16.0 && v <= 8000.0 {
            return Some(v);
        }
    }
    None
}

fn b64_value(c: u8) -> i32 {
    if c.is_ascii_uppercase() {
        (c - b'A') as i32
    } else if c.is_ascii_lowercase() {
        (c - b'a') as i32 + 26
    } else if c.is_ascii_digit() {
        (c - b'0') as i32 + 52
    } else if c == b'+' {
        62
    } else {
        63
    }
}

fn b64_high(c: u8) -> i32 {
    b64_value(c) * 64
}

/// Decode OpenUtau/UTAU int12 base64 pitch bend, including "#n#" runs.
/// Values are returned in cents.
pub fn parse_pitchbend(src: &str) -> Vec<f32> {
    let pb = src.as_bytes();
    let len = pb.len();
    let mut out: Vec<f32> = Vec::with_capacity(len / 2);
    let mut i = 0usize;
    while i < len {
        if pb[i] == b'#' {
            let start = i;
            // Find the closing '#'. The C code stops at len-1.
            while i < len - 1 {
                i += 1;
                if pb[i] == b'#' {
                    break;
                }
            }
            let end = i.min(len.saturating_sub(1));
            let digits_start = (start + 1).min(len);
            let count = if digits_start <= end {
                std::str::from_utf8(&pb[digits_start..end])
                    .ok()
                    .and_then(|s| s.trim().parse::<i32>().ok())
                    .unwrap_or(0)
            } else {
                0
            };
            if count > 0 {
                let previous = out.last().copied().unwrap_or(0.0);
                // Guard against absurd counts from malformed input.
                let count = count.min(1_000_000);
                out.extend(std::iter::repeat(previous).take(count as usize));
            }
        } else {
            let c0 = pb[i];
            let c1 = if i + 1 < len { pb[i + 1] } else { 0 };
            let mut value = b64_high(c0) + b64_value(c1);
            if value >= 2048 {
                value -= 4096;
            }
            out.push(value as f32);
            i += 1; // plus the loop increment below: two characters consumed
        }
        i += 1;
    }
    if out.is_empty() {
        vec![0.0]
    } else {
        // Original parser appends one zero pitch-bend point at the end.
        out.push(0.0);
        out
    }
}

fn arg_to_string(a: &OsString) -> String {
    a.to_string_lossy().into_owned()
}

fn parse_f32_arg(args: &[OsString], idx: usize, default: f32) -> f32 {
    if idx >= args.len() {
        return default;
    }
    let s = arg_to_string(&args[idx]);
    let s = s.trim();
    let s = s.strip_prefix('!').unwrap_or(s);
    s.parse::<f32>().unwrap_or(default)
}

pub fn parse_resampler_args(
    argv: &[OsString],
    meta: &HashMap<i32, FlagTable>,
) -> Result<ResamplerArgs, ArgError> {
    // argv excludes argv[0] here: argv[0]=in, [1]=out, [2]=pitch, [3]=velocity...
    if argv.len() < 4 {
        return Err(ArgError::Usage(
            "not enough arguments for resampler mode".to_string(),
        ));
    }
    let in_path = PathBuf::from(&argv[0]);
    let out_path = PathBuf::from(&argv[1]);
    let pitch = arg_to_string(&argv[2]);
    let velocity = arg_to_string(&argv[3]).trim().parse::<f32>().unwrap_or(100.0);
    let velocity = if velocity.is_finite() { velocity } else { 100.0 };

    let analysis_only = {
        let s = arg_to_string(&argv[1]);
        s.eq_ignore_ascii_case("nul") || s.is_empty()
    };

    let mut flags = Flags::default();
    if argv.len() > 4 {
        let flags_str = arg_to_string(&argv[4]);
        let mut table = FlagTable::default();
        parse_flags(&mut table, &flags_str, meta);
        flags = Flags::from_table(&table, &flags_str);
    }

    let mut offset = 0.0f32;
    let mut length_require = -1.0f32;
    let mut fixed_length = 0.0f32;
    let mut end_blank = 0.0f32;
    let mut volume = 100.0f32;
    // `_m` overrides the default modulation; an explicit argv[10] (if present)
    // still takes precedence, matching resampler_args.c.
    let mut modulation = flags.modulation_override.unwrap_or(0.0);
    let mut tempo = 0.0f32;
    let mut pitch_bend = vec![0.0f32];

    // Matches resampler_args.c: optional arguments only apply when flags
    // (argv[5]) exist, and timing controls only when both offset and length
    // are present.
    if argv.len() > 4 {
        if argv.len() > 6 {
            offset = parse_f32_arg(argv, 5, 0.0) * 0.001;
            length_require = parse_f32_arg(argv, 6, -1000.0) * 0.001;
            if argv.len() != 7 {
                fixed_length = parse_f32_arg(argv, 7, 0.0) * 0.001;
                if argv.len() != 8 {
                    end_blank = parse_f32_arg(argv, 8, 0.0) * 0.001;
                    if argv.len() != 9 {
                        volume = parse_f32_arg(argv, 9, 100.0);
                        if argv.len() != 10 {
                            modulation = parse_f32_arg(argv, 10, 0.0);
                            if argv.len() > 11 {
                                tempo = parse_f32_arg(argv, 11, 0.0);
                                if tempo <= 0.0 {
                                    tempo = 0.0;
                                }
                                if argv.len() > 12 && tempo > 0.0 {
                                    pitch_bend = parse_pitchbend(&arg_to_string(&argv[12]));
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    for v in [
        offset,
        length_require,
        fixed_length,
        end_blank,
        volume,
        modulation,
    ]
    .iter_mut()
    {
        if !v.is_finite() {
            *v = 0.0;
        }
    }
    if !volume.is_finite() {
        volume = 100.0;
    }

    Ok(ResamplerArgs {
        in_path,
        out_path,
        pitch,
        velocity,
        flags,
        offset,
        length_require,
        fixed_length,
        end_blank,
        volume,
        modulation,
        tempo,
        pitch_bend,
        analysis_only,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_names() {
        assert_eq!(midi_from_note("A4"), Some(69));
        assert_eq!(midi_from_note("C4"), Some(60));
        assert_eq!(midi_from_note("C#4"), Some(61));
        assert_eq!(midi_from_note("Db4"), Some(61)); // flat uses lowercase 'b'
        assert_eq!(midi_from_note("B3"), Some(59));
        assert_eq!(midi_from_note("a#3"), Some(58));
        assert_eq!(midi_from_note("H4"), None);
        assert!((pitch_to_hz("A4").unwrap() - 440.0).abs() < 1e-6);
    }

    #[test]
    fn pitchbend_runs() {
        // "AA" = one 0-cent value; a trailing 0 point is always appended.
        assert_eq!(parse_pitchbend("AA"), vec![0.0, 0.0]);
        // "AA#2#" repeats the previous value twice, then appends the final 0.
        assert_eq!(parse_pitchbend("AA#2#"), vec![0.0, 0.0, 0.0, 0.0]);
        // "A/" = 0*64 + 63 = 63 cents.
        assert_eq!(parse_pitchbend("A/"), vec![63.0, 0.0]);
        // highest value: "/" "/" => 4095 -> -1 cent.
        assert_eq!(parse_pitchbend("//"), vec![-1.0, 0.0]);
        // "H0" = 7*64 + 52 = 500 cents.
        assert_eq!(parse_pitchbend("H0"), vec![500.0, 0.0]);
    }

    #[test]
    fn parses_command_line() {
        let mk = |v: &[&str]| -> Vec<OsString> {
            v.iter().map(|s| OsString::from(s)).collect()
        };
        let argv = mk(&[
            "in.wav", "out.wav", "A3", "119", "g0B0H0P86", "707", "350", "280",
            "100", "100", "0", "!220", "H0#8#Hy",
        ]);
        let a = parse_resampler_args(&argv, &HashMap::new()).unwrap();
        assert_eq!(a.pitch, "A3");
        assert!((a.velocity - 119.0).abs() < 1e-6);
        assert_eq!(a.flags.p, 86.0);
        assert!((a.offset - 0.707).abs() < 1e-5);
        assert!((a.length_require - 0.350).abs() < 1e-5);
        assert!((a.fixed_length - 0.280).abs() < 1e-5);
        assert!((a.end_blank - 0.100).abs() < 1e-5);
        assert!((a.volume - 100.0).abs() < 1e-6);
        assert!((a.tempo - 220.0).abs() < 1e-4);
        assert_eq!(a.pitch_bend.len(), 11); // "H0" + 8 repeats + "Hy" + trailing zero
    }
}
