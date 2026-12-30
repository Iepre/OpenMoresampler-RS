//! Native Rust wavtool: phrase assembly and UTAU envelope mixing.
//!
//! UTAU / OpenUtau call a wavtool once per rendered note with:
//!
//! ```text
//! wavtool <out.wav> <in.wav> <offset_ms> <length|dur@tempo+corr>
//!         [p1 p2 p3 v1 v2 v3 v4 overlap [p4 [p5 [v5]]]] [LAST_NOTE]
//! ```
//!
//! Two calling conventions are supported, mirroring OpenMoresampler's
//! `wavtool.c`:
//!
//! * **Chain-call** (UTAU and OpenUtau phrases): `out.wav` is a shared phrase
//!   path, `in.wav` is the per-note rendered file. Each call appends an entry
//!   to a compact index stored in `out.wav`; the last note (flagged with
//!   `LAST_NOTE` or detected from the `@set temp=` lines of `temp.bat` in the
//!   current directory) renders the whole phrase into `out.wav`.
//! * **Presamp-style** (direct accumulation): the input file name without its
//!   first two characters equals the output file name (for example input
//!   `xxout.wav`, output `out.wav`). The note is mixed directly into the
//!   output WAV, overlapping the previous tail by `overlap` ms.
//!
//! Envelope points follow UTAU's convention (seconds after parsing ms):
//! `0%` at note start, `v1%` at `p1`, `v2%` at `p1+p2`, `v5%` at `p1+p2+p5`,
//! `v3%` at `length-p4-p3`, `v4%` at `length-p4`, and `0%` at `length`;
//! values are linearly interpolated and `100` is unity gain. This matches
//! OpenMoresampler's `lmix_apply_envelope`.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use crate::audio::{read_audio, resample_to, write_wav};
use crate::config::Config;
use crate::resampler::print_stderr;

/// Magic header of the native chain-call index stored in the phrase path.
const INDEX_MAGIC: &[u8; 8] = b"OMRSWT01";
const ENTRY_F64S: usize = 13;

/// UTAU envelope points. `p*` are in seconds, `v*` are percentages.
#[derive(Clone, Debug, PartialEq)]
pub struct Envelope {
    pub p1: f64,
    pub p2: f64,
    pub p3: f64,
    pub p4: f64,
    pub p5: f64,
    pub v1: f64,
    pub v2: f64,
    pub v3: f64,
    pub v4: f64,
    pub v5: f64,
}

impl Default for Envelope {
    fn default() -> Self {
        Envelope {
            p1: 0.0,
            p2: 0.0,
            p3: 0.0,
            p4: 0.0,
            p5: 0.0,
            v1: 100.0,
            v2: 100.0,
            v3: 100.0,
            v4: 100.0,
            v5: 100.0,
        }
    }
}

impl Envelope {
    /// Envelope gain (1.0 = unity) at `t` seconds relative to the start of a
    /// note of `length` seconds.
    pub fn gain(&self, t: f64, length: f64) -> f64 {
        if !t.is_finite() || !length.is_finite() || t <= 0.0 || t >= length {
            return 0.0;
        }
        let tx = [
            0.0,
            self.p1,
            self.p1 + self.p2,
            self.p1 + self.p2 + self.p5,
            length - self.p4 - self.p3,
            length - self.p4,
            length,
        ];
        let ty = [0.0, self.v1, self.v2, self.v5, self.v3, self.v4, 0.0];
        // Same segment walk as OpenMoresampler's `cig_interp`: advance while
        // the next control point is strictly before `t`.
        let mut idx = 0usize;
        while idx + 1 < tx.len() - 1 && tx[idx + 1] < t {
            idx += 1;
        }
        let (x0, y0) = (tx[idx], ty[idx]);
        let (x1, y1) = (tx[idx + 1], ty[idx + 1]);
        let g = if x1 != x0 {
            (y1 - y0) * (t - x0) / (x1 - x0) + y0
        } else {
            y0
        };
        if g.is_finite() && g > 0.0 {
            g * 0.01
        } else {
            0.0
        }
    }
}

/// Parsed wavtool arguments for one note.
#[derive(Clone, Debug)]
pub struct NoteArgs {
    pub output: PathBuf,
    pub input: PathBuf,
    /// Start offset into the input, in seconds.
    pub offset: f64,
    /// Note length, in seconds.
    pub length: f64,
    /// Overlap with the previous note, in seconds.
    pub overlap: f64,
    pub env: Envelope,
    pub last_note: bool,
}

/// C `atof`-like prefix parser: leading whitespace, optional sign, digits
/// with optional fraction and exponent; anything unparsable is `0.0`.
fn atof(s: &str) -> f64 {
    let b = s.trim_start().as_bytes();
    let mut i = 0usize;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    let mut digits = false;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
        digits = true;
    }
    if i < b.len() && b[i] == b'.' {
        i += 1;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
            digits = true;
        }
    }
    if digits && i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        let mut j = i + 1;
        if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
            j += 1;
        }
        let mut exp_digits = false;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
            exp_digits = true;
        }
        if exp_digits {
            i = j;
        }
    }
    if !digits {
        return 0.0;
    }
    s.trim_start()[..i].parse::<f64>().unwrap_or(0.0)
}

/// Parse the length argument: plain milliseconds or `dur@tempo+corr`
/// (`dur` in ticks; corr in ms, added or subtracted).
pub fn parse_length(s: &str) -> f64 {
    if let Some(at) = s.find('@') {
        let head = atof(&s[..at]);
        let rest = &s[at + 1..];
        let mut sign = 1.0;
        let (tempo_str, corr_str) = match rest.find(['+', '-']) {
            Some(pos) => {
                if rest.as_bytes()[pos] == b'-' {
                    sign = -1.0;
                }
                (&rest[..pos], &rest[pos + 1..])
            }
            None => (rest, ""),
        };
        let tempo = atof(tempo_str);
        let corr = atof(corr_str);
        let ticks = if tempo > 0.0 {
            head * 0.125 / tempo
        } else {
            0.0
        };
        ticks + sign * corr * 0.001
    } else {
        atof(s) * 0.001
    }
}

fn parse_num(s: &str) -> f64 {
    atof(s)
}

/// Parse the wavtool arguments (program name already stripped). Mirrors
/// OpenMoresampler's `parse_wavtool_args`, including the `LAST_NOTE` slot
/// handling where an omitted parameter falls back to its default.
pub fn parse_args(argv: &[OsString]) -> Result<NoteArgs, String> {
    if argv.len() < 4 {
        return Err("wavtool needs at least: <out.wav> <in.wav> <offset_ms> <length>".into());
    }
    let s: Vec<String> = argv
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let n = s.len();

    let offset = parse_num(&s[2]) * 0.001;
    let length = parse_length(&s[3]);
    let mut env = Envelope::default();
    let mut overlap = 0.0f64;
    let mut last_note = n == 4 && s[3] == "LAST_NOTE";

    // In the original parser, `LAST_NOTE` occupies the slot of the final
    // (omitted) parameter and resets that parameter to its default.
    let slot = |i: usize, last_note: &mut bool| -> Option<f64> {
        if i >= n {
            return None;
        }
        if i == n - 1 && s[i] == "LAST_NOTE" {
            *last_note = true;
            return None;
        }
        Some(parse_num(&s[i]))
    };
    // C's local `v2` used for the v5 default: atof of the v2 slot when the
    // call has one (even when that slot is `LAST_NOTE`, which parses as 0).
    let v2_local = if n >= 9 { parse_num(&s[8]) } else { 100.0 };

    if let Some(v) = slot(4, &mut last_note) {
        env.p1 = v * 0.001;
    }
    if let Some(v) = slot(5, &mut last_note) {
        env.p2 = v * 0.001;
    }
    if let Some(v) = slot(6, &mut last_note) {
        env.p3 = v * 0.001;
    }
    if let Some(v) = slot(7, &mut last_note) {
        env.v1 = v;
    }
    if let Some(v) = slot(8, &mut last_note) {
        env.v2 = v;
    }
    if let Some(v) = slot(9, &mut last_note) {
        env.v3 = v;
    }
    if let Some(v) = slot(10, &mut last_note) {
        env.v4 = v;
    }
    if let Some(v) = slot(11, &mut last_note) {
        overlap = v * 0.001;
    }
    if let Some(v) = slot(12, &mut last_note) {
        env.p4 = v * 0.001;
    }
    if let Some(v) = slot(13, &mut last_note) {
        env.p5 = v * 0.001;
    }
    if n >= 16 && s[n - 1] == "LAST_NOTE" {
        last_note = true;
    }
    // v5 defaults to v2; with the full 15-argument form (or a trailing
    // LAST_NOTE after it) the v5 slot itself is used.
    env.v5 = if n >= 16 {
        parse_num(&s[14])
    } else if n == 15 {
        if let Some(v) = slot(14, &mut last_note) {
            v
        } else {
            env.v2
        }
    } else {
        v2_local
    };

    Ok(NoteArgs {
        output: PathBuf::from(&argv[0]),
        input: PathBuf::from(&argv[1]),
        offset,
        length,
        overlap,
        env,
        last_note,
    })
}

/// Encode an `OsString` path into the index byte stream.
fn encode_path(path: &Path, out: &mut Vec<u8>) {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
        out.push(1);
        out.extend_from_slice(&(wide.len() as u32).to_le_bytes());
        for w in wide {
            out.extend_from_slice(&w.to_le_bytes());
        }
    }
    #[cfg(not(windows))]
    {
        let bytes = path.to_string_lossy();
        out.push(0);
        out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(bytes.as_bytes());
    }
}

fn decode_path(data: &[u8], pos: usize) -> Result<(PathBuf, usize), String> {
    if pos + 5 > data.len() {
        return Err("truncated wavtool index (path header)".into());
    }
    let tag = data[pos];
    let len = u32::from_le_bytes([data[pos + 1], data[pos + 2], data[pos + 3], data[pos + 4]])
        as usize;
    let start = pos + 5;
    let bytes = len
        .checked_mul(2)
        .and_then(|b| start.checked_add(if tag == 1 { b } else { len }))
        .ok_or_else(|| "wavtool index path length overflow".to_string())?;
    if bytes > data.len() {
        return Err("truncated wavtool index (path)".into());
    }
    let path = match tag {
        1 => {
            #[cfg(windows)]
            {
                use std::os::windows::ffi::OsStringExt;
                let wide: Vec<u16> = data[start..bytes]
                    .chunks_exact(2)
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .collect();
                PathBuf::from(OsString::from_wide(&wide))
            }
            #[cfg(not(windows))]
            {
                return Err("unsupported UTF-16 path in wavtool index".into());
            }
        }
        0 => {
            let s = String::from_utf8_lossy(&data[start..bytes]).into_owned();
            PathBuf::from(s)
        }
        _ => return Err("invalid path encoding tag in wavtool index".into()),
    };
    Ok((path, bytes))
}

fn encode_entry(e: &NoteArgs, out: &mut Vec<u8>) {
    encode_path(&e.input, out);
    let vals = [
        e.offset,
        e.length,
        e.overlap,
        e.env.p1,
        e.env.p2,
        e.env.p3,
        e.env.p4,
        e.env.p5,
        e.env.v1,
        e.env.v2,
        e.env.v3,
        e.env.v4,
        e.env.v5,
    ];
    for v in vals {
        out.extend_from_slice(&v.to_le_bytes());
    }
}

/// Decode all entries from an index byte stream.
pub fn decode_index(data: &[u8]) -> Result<Vec<NoteArgs>, String> {
    if data.len() < INDEX_MAGIC.len() || &data[..INDEX_MAGIC.len()] != INDEX_MAGIC {
        return Err("not a moresampler-rs wavtool index".into());
    }
    let mut pos = INDEX_MAGIC.len();
    let mut out = Vec::new();
    while pos < data.len() {
        let (input, np) = decode_path(data, pos)?;
        pos = np;
        if pos + ENTRY_F64S * 8 > data.len() {
            return Err("truncated wavtool index (entry)".into());
        }
        let mut v = [0.0f64; ENTRY_F64S];
        for x in v.iter_mut() {
            *x = f64::from_le_bytes(data[pos..pos + 8].try_into().unwrap());
            pos += 8;
        }
        out.push(NoteArgs {
            output: PathBuf::new(),
            input,
            offset: v[0],
            length: v[1],
            overlap: v[2],
            env: Envelope {
                p1: v[3],
                p2: v[4],
                p3: v[5],
                p4: v[6],
                p5: v[7],
                v1: v[8],
                v2: v[9],
                v3: v[10],
                v4: v[11],
                v5: v[12],
            },
            last_note: false,
        });
    }
    Ok(out)
}

/// Append one entry to the chain index at `path`. A missing or foreign file
/// is replaced by a fresh index (stale phrase WAVs are never appended to).
/// The write goes through a temp file + rename so a crash mid-write can
/// never leave a truncated index behind. Callers hold the phrase lock, so
/// removing the destination before the rename is race-free.
fn append_index(path: &Path, note: &NoteArgs) -> Result<(), String> {
    let mut data = match fs::read(path) {
        Ok(d) if d.starts_with(INDEX_MAGIC) => d,
        _ => INDEX_MAGIC.to_vec(),
    };
    encode_entry(note, &mut data);
    let tmp = index_tmp_path(path);
    fs::write(&tmp, &data)
        .and_then(|_| {
            if path.exists() {
                fs::remove_file(path)?;
            }
            fs::rename(&tmp, path)
        })
        .map_err(|e| format!("cannot write {}: {}", path.display(), e))
}

fn index_tmp_path(path: &Path) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|s| s.to_os_string())
        .unwrap_or_else(|| "index".into());
    name.push(".omswt.tmp");
    match path.parent() {
        Some(dir) => dir.join(name),
        None => PathBuf::from(name),
    }
}

/// Cooperative inter-process lock serializing wavtool calls that target the
/// same output path (OpenUtau renders notes in parallel). The lock is a
/// `<output>.omrlock` marker created atomically with `create_new`; a stale
/// marker left by a crashed process is stolen after `LOCK_TIMEOUT_MS`.
struct PhraseLock {
    path: PathBuf,
    held: bool,
}

const LOCK_RETRY_MS: u64 = 4;
const LOCK_TIMEOUT_MS: u64 = 5000;

impl PhraseLock {
    fn acquire(output: &Path) -> Self {
        let path = lock_path(output);
        let start = std::time::Instant::now();
        loop {
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(_) => return PhraseLock { path, held: true },
                Err(_) => {
                    if start.elapsed().as_millis() as u64 >= LOCK_TIMEOUT_MS {
                        let _ = fs::remove_file(&path);
                        return match fs::OpenOptions::new()
                            .write(true)
                            .create_new(true)
                            .open(&path)
                        {
                            Ok(_) => PhraseLock { path, held: true },
                            Err(_) => {
                                // Proceed unlocked rather than failing the
                                // render; a missing lock degrades to the
                                // v1.4 best-effort behaviour.
                                print_stderr(&format!(
                                    "moresampler-rs wavtool: warning: cannot lock {}",
                                    output.display()
                                ));
                                PhraseLock { path, held: false }
                            }
                        };
                    }
                    std::thread::sleep(std::time::Duration::from_millis(LOCK_RETRY_MS));
                }
            }
        }
    }
}

impl Drop for PhraseLock {
    fn drop(&mut self) {
        if self.held {
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn lock_path(output: &Path) -> PathBuf {
    let mut name = output
        .file_name()
        .map(|s| s.to_os_string())
        .unwrap_or_else(|| "output".into());
    name.push(".omrlock");
    match output.parent() {
        Some(dir) => dir.join(name),
        None => PathBuf::from(name),
    }
}

/// True when the call follows the presamp convention: input basename without
/// its first two characters equals the output basename.
pub fn is_presamp_style(output: &Path, input: &Path) -> bool {
    let (Some(out_name), Some(in_name)) = (
        output.file_name().and_then(|s| s.to_str()),
        input.file_name().and_then(|s| s.to_str()),
    ) else {
        return false;
    };
    let mut chars = in_name.chars();
    let (_a, _b) = (chars.next(), chars.next());
    let rest: String = chars.collect();
    !rest.is_empty() && rest == out_name
}

fn trim_ascii_ws_quotes(mut b: &[u8]) -> &[u8] {
    loop {
        while let Some((&f, rest)) = b.split_first() {
            if f == b' ' || f == b'\t' || f == b'\r' || f == b'\n' {
                b = rest;
            } else {
                break;
            }
        }
        while let Some((&l, rest)) = b.split_last() {
            if l == b' ' || l == b'\t' || l == b'\r' || l == b'\n' || l == b'"' {
                b = rest;
            } else {
                break;
            }
        }
        if let Some(rest) = b.strip_prefix(b"\"") {
            b = rest;
            continue;
        }
        break;
    }
    b
}

/// Extract the basename of the last `@set temp=` line in `temp.bat` bytes.
fn last_temp_base_bytes(bytes: &[u8]) -> Option<Vec<u8>> {
    const PREFIX: &[u8] = b"@set temp=";
    let mut last: Option<Vec<u8>> = None;
    for raw_line in bytes.split(|&b| b == b'\n') {
        if raw_line.len() < PREFIX.len() || !raw_line.starts_with(PREFIX) {
            continue;
        }
        let rest = trim_ascii_ws_quotes(&raw_line[PREFIX.len()..]);
        let base = match rest.iter().rposition(|&b| b == b'\\' || b == b'/') {
            Some(pos) => &rest[pos + 1..],
            None => rest,
        };
        let base = trim_ascii_ws_quotes(base);
        if !base.is_empty() {
            last = Some(base.to_vec());
        }
    }
    last
}

/// C `check_temp_last`: prefix before the first `.` or `_` (empty when the
/// name starts with one of those characters).
fn name_prefix_bytes(b: &[u8]) -> &[u8] {
    if b.is_empty() || b[0] == b'.' || b[0] == b'_' {
        return &[];
    }
    match b[1..].iter().position(|&c| c == b'.' || c == b'_') {
        Some(pos) => &b[..pos + 1],
        None => b,
    }
}

/// True when `input` is the note whose `@set temp=` line is the last one in
/// `temp.bat` inside `cwd` (how UTAU and OpenUtau mark the end of a phrase
/// without passing `LAST_NOTE`).
pub fn temp_bat_marks_last(cwd: &Path, input: &Path) -> bool {
    let Some(note_os) = input.file_name() else {
        return false;
    };
    let Ok(bytes) = fs::read(cwd.join("temp.bat")) else {
        return false;
    };
    let Some(last) = last_temp_base_bytes(&bytes) else {
        return false;
    };
    let note = note_os.to_string_lossy();
    let mut candidates: Vec<Vec<u8>> = vec![note.as_bytes().to_vec()];
    if let Ok(b) = crate::cp932::encode(&note) {
        candidates.push(b);
    }
    if note.chars().all(|c| (c as u32) <= 0xFF) {
        candidates.push(note.chars().map(|c| c as u8).collect());
    }
    let last_prefix = name_prefix_bytes(&last);
    candidates
        .iter()
        .any(|c| name_prefix_bytes(c) == last_prefix)
}

/// Render one note's contribution: enveloped samples for `[offset,
/// offset+length)` of the input, resampled to `fs`.
fn render_note_segment(note: &NoteArgs, fs: u32) -> Result<Vec<f32>, String> {
    let len_s = ((note.length.max(0.0)) * fs as f64).round() as usize;
    let mut seg = vec![0.0f32; len_s];
    if len_s == 0 || is_rest_input(&note.input) {
        return Ok(seg);
    }
    let audio = read_audio(&note.input)?;
    let src: Vec<f32> = if audio.sample_rate == fs {
        audio.samples
    } else if audio.sample_rate == 0 {
        return Err("input has zero sample rate".into());
    } else {
        resample_to(&audio.samples, audio.sample_rate, fs)
    };
    let skip = (note.offset.max(0.0) * fs as f64).round() as usize;
    let length = note.length.max(0.0);
    for (i, slot) in seg.iter_mut().enumerate() {
        let si = skip + i;
        if si >= src.len() {
            break;
        }
        let g = note.env.gain(i as f64 / fs as f64, length);
        if g != 0.0 {
            *slot = src[si] * g as f32;
        }
    }
    Ok(seg)
}

/// Rest notes are represented by a `R.wav` input that may not exist.
fn is_rest_input(input: &Path) -> bool {
    input
        .file_name()
        .and_then(|s| s.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("R.wav"))
}

/// Mix all chain entries into one phrase. Returns the mono phrase samples
/// at `fs`. Note segments are decoded/resampled in parallel (the expensive
/// part) and then accumulated strictly in note order, so the output is
/// bit-identical to a fully sequential render.
pub fn mix_notes(notes: &[NoteArgs], fs: u32) -> Vec<f32> {
    let mut placements: Vec<(f64, f64)> = Vec::with_capacity(notes.len());
    let mut cursor = 0.0f64;
    for (i, n) in notes.iter().enumerate() {
        let length = if n.length.is_finite() {
            n.length.max(0.0)
        } else {
            0.0
        };
        let overlap = if n.overlap.is_finite() { n.overlap } else { 0.0 };
        let place = if i == 0 { 0.0 } else { cursor - overlap };
        placements.push((place, length));
        cursor = place + length;
    }
    let total = if cursor.is_finite() && cursor > 0.0 {
        (cursor * fs as f64).round() as usize
    } else {
        0
    };
    let mut out = vec![0.0f32; total];
    let fs_f = fs as f64;

    // Render every note's segment; None = rest/empty/unreadable.
    let renderable: Vec<Option<NoteArgs>> = notes
        .iter()
        .zip(placements.iter())
        .map(|(n, &(_, length))| {
            if length <= 0.0 || is_rest_input(&n.input) {
                None
            } else {
                Some(NoteArgs {
                    length,
                    ..n.clone()
                })
            }
        })
        .collect();
    let segments: Vec<Result<Vec<f32>, String>> =
        render_note_segments_parallel(&renderable, fs);

    for ((n, &(place, _)), seg) in notes.iter().zip(placements.iter()).zip(segments.iter()) {
        let Ok(seg) = seg else {
            print_stderr(&format!(
                "moresampler-rs wavtool: warning: cannot read {}; note skipped",
                n.input.display()
            ));
            continue;
        };
        let place_s = (place * fs_f).round() as i64;
        for (i, &v) in seg.iter().enumerate() {
            if v == 0.0 {
                continue;
            }
            let d = place_s + i as i64;
            if d >= 0 && (d as usize) < out.len() {
                out[d as usize] += v;
            }
        }
    }
    out
}

/// Render note segments in parallel when it pays off. Each segment is a pure
/// function of its note (read + resample + envelope), so results are
/// identical single- or multi-threaded.
fn render_note_segments_parallel(
    notes: &[Option<NoteArgs>],
    fs: u32,
) -> Vec<Result<Vec<f32>, String>> {
    let n = notes.len();
    let threads = crate::dsp::worker_threads().min(n.max(1));
    if threads <= 1 || n <= 2 {
        return notes
            .iter()
            .map(|no| match no {
                Some(note) => render_note_segment(note, fs),
                None => Ok(Vec::new()),
            })
            .collect();
    }
    let chunk = n.div_ceil(threads);
    let mut results: Vec<Result<Vec<f32>, String>> = vec![Ok(Vec::new()); n];
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(threads);
        for (ci, slot) in results.chunks_mut(chunk).enumerate() {
            let base = ci * chunk;
            let source = &notes[base..base + slot.len()];
            handles.push(scope.spawn(move || {
                for (k, out) in slot.iter_mut().enumerate() {
                    *out = match &source[k] {
                        Some(note) => render_note_segment(note, fs),
                        None => Ok(Vec::new()),
                    };
                }
            }));
        }
        for h in handles {
            let _ = h.join();
        }
    });
    results
}

fn output_fs(cfg: &Config) -> u32 {
    cfg.output_sampling_rate.clamp(8000, 192000)
}

/// Chain-call mode: append to the phrase index and render on the last note.
fn run_chain(note: &NoteArgs, cfg: &Config) -> Result<(), String> {
    append_index(&note.output, note)?;
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let last = note.last_note || temp_bat_marks_last(&cwd, &note.input);
    if !last {
        return Ok(());
    }
    let data = fs::read(&note.output)
        .map_err(|e| format!("cannot read wavtool index {}: {}", note.output.display(), e))?;
    let notes = decode_index(&data)?;
    let fs = output_fs(cfg);
    let pcm = mix_notes(&notes, fs);
    write_wav(&note.output, &pcm, fs, cfg.output_bit_depth)
}

/// Presamp-style mode: mix the note directly into the output WAV.
fn run_direct(note: &NoteArgs, cfg: &Config) -> Result<(), String> {
    let fs = output_fs(cfg);
    let existing: Vec<f32> = if note.output.is_file() {
        let a = read_audio(&note.output)?;
        if a.sample_rate == fs {
            a.samples
        } else {
            resample_to(&a.samples, a.sample_rate, fs)
        }
    } else {
        Vec::new()
    };
    let seg = render_note_segment(note, fs)?;
    // Place the note `overlap` seconds before the end of the existing audio
    // (same rounding as `mix_notes`, so both conventions agree on length).
    // The very first call (no audio yet) starts at 0 — the reference
    // wavtool's presamp mode 1 superimposes at position 0 without overlap.
    let old_sec = existing.len() as f64 / fs as f64;
    let overlap = if note.overlap.is_finite() {
        note.overlap.max(0.0)
    } else {
        0.0
    };
    let place = if existing.is_empty() {
        0i64
    } else {
        ((old_sec - overlap) * fs as f64).round() as i64
    };
    let total = (place + seg.len() as i64).max(0) as usize;
    let mut out = vec![0.0f32; total];
    let copy = existing.len().min(total);
    out[..copy].copy_from_slice(&existing[..copy]);
    for (i, &v) in seg.iter().enumerate() {
        let d = place + i as i64;
        if d >= 0 && (d as usize) < out.len() {
            out[d as usize] += v;
        }
    }
    write_wav(&note.output, &out, fs, cfg.output_bit_depth)
}

fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Entry point for wavtool invocations (argv without the program name).
pub fn run_wavtool(argv: &[OsString]) -> ExitCode {
    let note = match parse_args(argv) {
        Ok(n) => n,
        Err(e) => {
            print_stderr(&format!("moresampler-rs wavtool: {}", e));
            return ExitCode::from(1);
        }
    };
    let mut cfg = Config::default();
    cfg.load_file(&exe_dir().join("moreconfig.txt"), true);

    // Parallel note renders serialize on the output path: the chain index
    // append / render and the presamp read-modify-write are both
    // read-modify-write cycles over the same file.
    let result = {
        let _lock = PhraseLock::acquire(&note.output);
        if is_presamp_style(&note.output, &note.input) {
            run_direct(&note, &cfg)
        } else {
            run_chain(&note, &cfg)
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            print_stderr(&format!("moresampler-rs wavtool: {}", e));
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn osv(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }

    fn tmp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "moresampler_rs_wavtool_{}_{}",
            name,
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn tone(n: usize, value: f32) -> Vec<f32> {
        vec![value; n]
    }

    #[test]
    fn parses_full_arguments_and_last_note() {
        let argv = osv(&[
            "out.wav", "in.wav", "100", "500@120+10", "5", "10", "20", "0", "100", "100", "0",
            "30", "40", "50", "90", "LAST_NOTE",
        ]);
        let a = parse_args(&argv).unwrap();
        assert_eq!(a.output, PathBuf::from("out.wav"));
        assert_eq!(a.input, PathBuf::from("in.wav"));
        assert!((a.offset - 0.1).abs() < 1e-12);
        assert!((a.length - (500.0 * 0.125 / 120.0 + 0.01)).abs() < 1e-12);
        assert!((a.env.p1 - 0.005).abs() < 1e-12);
        assert!((a.env.p2 - 0.01).abs() < 1e-12);
        assert!((a.env.p3 - 0.02).abs() < 1e-12);
        assert_eq!(a.env.v1, 0.0);
        assert_eq!(a.env.v2, 100.0);
        assert_eq!(a.env.v3, 100.0);
        assert_eq!(a.env.v4, 0.0);
        assert!((a.overlap - 0.03).abs() < 1e-12);
        assert!((a.env.p4 - 0.04).abs() < 1e-12);
        assert!((a.env.p5 - 0.05).abs() < 1e-12);
        assert_eq!(a.env.v5, 90.0);
        assert!(a.last_note);
    }

    #[test]
    fn parses_plain_length_and_negative_correction() {
        assert!((parse_length("250") - 0.25).abs() < 1e-12);
        assert!((parse_length("500@150-25") - (500.0 * 0.125 / 150.0 - 0.025)).abs() < 1e-12);
        assert!((parse_length("480@120+0") - 0.5).abs() < 1e-12);
    }

    #[test]
    fn parses_last_note_in_parameter_slots() {
        // 12 args with LAST_NOTE in the overlap slot: overlap reset, v5 = v2.
        let a = parse_args(&osv(&[
            "o.wav", "i.wav", "0", "100", "0", "10", "20", "100", "80", "90", "70", "LAST_NOTE",
        ]))
        .unwrap();
        assert!(a.last_note);
        assert_eq!(a.overlap, 0.0);
        assert_eq!(a.env.v5, 80.0);
        assert_eq!(a.env.v2, 80.0);

        // OpenUtau's 11-value envelope without LAST_NOTE.
        let b = parse_args(&osv(&[
            "o.wav", "i.wav", "12.5", "300", "0", "5", "35", "0", "100", "100", "0", "0",
        ]))
        .unwrap();
        assert!(!b.last_note);
        assert_eq!(b.env.p1, 0.0);
        assert!((b.env.p2 - 0.005).abs() < 1e-12);
        assert!((b.env.p3 - 0.035).abs() < 1e-12);
        assert_eq!(b.env.v1, 0.0);
        assert_eq!(b.env.v2, 100.0);
        assert_eq!(b.env.v3, 100.0);
        assert_eq!(b.env.v4, 0.0);
        assert_eq!(b.env.v5, 100.0);

        // 13 args with LAST_NOTE in the p4 slot: p4 reset, p5/v5 default.
        let c = parse_args(&osv(&[
            "o.wav", "i.wav", "0", "100", "0", "10", "20", "100", "100", "90", "80", "5",
            "LAST_NOTE",
        ]))
        .unwrap();
        assert!(c.last_note);
        assert_eq!(c.env.p4, 0.0);
        assert_eq!(c.env.p5, 0.0);
        assert_eq!(c.env.v5, 100.0);
        assert!((c.overlap - 0.005).abs() < 1e-12);
    }

    #[test]
    fn envelope_gain_default_and_fades() {
        let env = Envelope::default();
        assert_eq!(env.gain(-0.01, 0.5), 0.0);
        assert_eq!(env.gain(0.0, 0.5), 0.0);
        assert!((env.gain(0.25, 0.5) - 1.0).abs() < 1e-12);
        assert_eq!(env.gain(0.5, 0.5), 0.0);

        let fade = Envelope {
            p2: 0.1,
            p3: 0.2,
            v1: 0.0,
            v2: 100.0,
            v3: 100.0,
            v4: 0.0,
            ..Envelope::default()
        };
        // Linear fade-in over p2 = 0.1 s.
        assert!((fade.gain(0.05, 1.0) - 0.5).abs() < 1e-9);
        // Sustain.
        assert!((fade.gain(0.5, 1.0) - 1.0).abs() < 1e-9);
        // Fade-out over p3 = 0.2 s ending at the note end.
        assert!((fade.gain(0.9, 1.0) - 0.5).abs() < 1e-9);
        assert_eq!(fade.gain(1.0, 1.0), 0.0);
    }

    #[test]
    fn chain_index_roundtrip_and_mix_two_notes() {
        let dir = tmp_dir("chain_mix");
        let out = dir.join("phrase.wav");
        let a = dir.join("a.wav");
        let b = dir.join("b.wav");
        write_wav(&a, &tone(2000, 0.5), 44100, 16).unwrap();
        write_wav(&b, &tone(2000, 0.25), 44100, 16).unwrap();

        let n1 = parse_args(&osv(&[
            out.to_str().unwrap(),
            a.to_str().unwrap(),
            "0",
            "20",
            "0",
            "0",
            "0",
            "100",
            "100",
            "100",
            "100",
            "0",
        ]))
        .unwrap();
        let n2 = parse_args(&osv(&[
            out.to_str().unwrap(),
            b.to_str().unwrap(),
            "0",
            "20",
            "0",
            "0",
            "0",
            "100",
            "100",
            "100",
            "100",
            "5",
            "LAST_NOTE",
        ]))
        .unwrap();
        assert!(!n1.last_note);
        assert!(n2.last_note);
        assert!(!n2.last_note || !is_presamp_style(&out, &b));

        // Render n1 (appends only).
        assert_eq!(run_wavtool(&osv(&[
            out.to_str().unwrap(),
            a.to_str().unwrap(),
            "0",
            "20",
            "0",
            "0",
            "0",
            "100",
            "100",
            "100",
            "100",
            "0",
        ])),
        ExitCode::SUCCESS);
        // Index file exists but is not a WAV yet.
        let raw = fs::read(&out).unwrap();
        assert!(raw.starts_with(INDEX_MAGIC));

        // Second call with LAST_NOTE renders the phrase.
        assert_eq!(run_wavtool(&osv(&[
            out.to_str().unwrap(),
            b.to_str().unwrap(),
            "0",
            "20",
            "0",
            "0",
            "0",
            "100",
            "100",
            "100",
            "100",
            "5",
            "LAST_NOTE",
        ])),
        ExitCode::SUCCESS);
        let data = read_audio(&out).unwrap();
        // 20 ms + 20 ms - 5 ms = 35 ms at 44.1 kHz = 1544 samples (rounded).
        let expect_total = (0.035f64 * 44100.0).round() as usize;
        assert_eq!(data.samples.len(), expect_total);
        // First note alone = 0.5 (16-bit roundtrip: 0.49998...).
        assert!((data.samples[100] - 0.5).abs() < 1e-3, "{}", data.samples[100]);
        // Overlap region adds both notes.
        assert!((data.samples[800] - 0.75).abs() < 1e-3, "{}", data.samples[800]);
        // Tail is the second note alone.
        assert!((data.samples[1200] - 0.25).abs() < 1e-3, "{}", data.samples[1200]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rest_notes_advance_time_without_audio() {
        let dir = tmp_dir("rest_mix");
        let out = dir.join("phrase.wav");
        let a = dir.join("a.wav");
        write_wav(&a, &tone(4000, 0.5), 44100, 16).unwrap();
        let rest = dir.join("R.wav");
        let notes = vec![
            parse_args(&osv(&[
                out.to_str().unwrap(),
                a.to_str().unwrap(),
                "0",
                "10",
                "0", "0", "0", "100", "100", "100", "100", "0",
            ]))
            .unwrap(),
            parse_args(&osv(&[
                out.to_str().unwrap(),
                rest.to_str().unwrap(),
                "0",
                "30",
                "0", "0", "0", "100", "100", "100", "100", "0",
            ]))
            .unwrap(),
            parse_args(&osv(&[
                out.to_str().unwrap(),
                a.to_str().unwrap(),
                "0",
                "10",
                "0", "0", "0", "100", "100", "100", "100", "0",
            ]))
            .unwrap(),
        ];
        let pcm = mix_notes(&notes, 44100);
        assert_eq!(pcm.len(), (0.05f64 * 44100.0).round() as usize);
        assert!(pcm[100].abs() > 0.4);
        assert!(pcm[1000].abs() < 1e-6);
        assert!(pcm[1800].abs() > 0.4);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn presamp_style_direct_accumulation() {
        let dir = tmp_dir("direct");
        let out = dir.join("out.wav");
        let input = dir.join("xxout.wav");
        write_wav(&input, &tone(4000, 0.5), 44100, 16).unwrap();
        assert!(is_presamp_style(&out, &input));
        assert!(!is_presamp_style(&out, &dir.join("in.wav")));

        // First call creates the output WAV.
        let code = run_wavtool(&osv(&[
            out.to_str().unwrap(),
            input.to_str().unwrap(),
            "0",
            "20",
            "0", "0", "0", "100", "100", "100", "100", "0",
        ]));
        assert_eq!(code, ExitCode::SUCCESS);
        let d1 = read_audio(&out).unwrap();
        assert_eq!(d1.samples.len(), (0.02f64 * 44100.0).round() as usize);
        assert!((d1.samples[100] - 0.5).abs() < 1e-3);

        // Second call overlaps the previous tail by 5 ms and appends 20 ms.
        let code = run_wavtool(&osv(&[
            out.to_str().unwrap(),
            input.to_str().unwrap(),
            "0",
            "20",
            "0", "0", "0", "100", "100", "100", "100", "5",
        ]));
        assert_eq!(code, ExitCode::SUCCESS);
        let d2 = read_audio(&out).unwrap();
        assert_eq!(d2.samples.len(), (0.035f64 * 44100.0).round() as usize);
        assert!((d2.samples[100] - 0.5).abs() < 1e-3, "{}", d2.samples[100]);
        assert!((d2.samples[700] - 1.0).abs() < 1e-3, "{}", d2.samples[700]);
        assert!((d2.samples[870] - 1.0).abs() < 1e-3, "{}", d2.samples[870]);
        assert!((d2.samples[1200] - 0.5).abs() < 1e-3, "{}", d2.samples[1200]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn temp_bat_last_line_detection() {
        let dir = tmp_dir("tempbat");
        let bat = "\
@set resamp=resampler.exe\r\n\
@set output=phrase.wav\r\n\
@set temp=\"%cachedir%\\res-aaaa1111.wav\"\r\n\
@call %helper% \"%oto%\\a.wav\" A4 500@120+0 0 0 500 0 0 0\r\n\
@set temp=\"%cachedir%\\res-bbbb2222.wav\"\r\n\
@call %helper% \"%oto%\\b.wav\" A4 500@120+0 0 0 500 0 0 1\r\n";
        fs::write(dir.join("temp.bat"), bat).unwrap();
        assert!(temp_bat_marks_last(&dir, Path::new("res-bbbb2222.wav")));
        assert!(!temp_bat_marks_last(&dir, Path::new("res-aaaa1111.wav")));
        // Both names with no '.'/'_' before the extension compare by their
        // full prefix, so unrelated names do not match.
        assert!(!temp_bat_marks_last(&dir, Path::new("res-cccc3333.wav")));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn temp_bat_unquoted_and_encoded_paths() {
        let dir = tmp_dir("tempbat_cp932");
        // Unquoted path with a Shift_JIS directory component.
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"@set temp=C:\\Users\\");
        bytes.extend_from_slice(&crate::cp932::encode("\u{3042}").unwrap());
        bytes.extend_from_slice(b"\\res-1234.wav\r\n");
        fs::write(dir.join("temp.bat"), &bytes).unwrap();
        assert!(temp_bat_marks_last(&dir, Path::new("res-1234.wav")));
    }

    #[test]
    fn parallel_chain_appends_keep_all_notes() {
        // OpenUtau renders notes of one phrase in parallel; the phrase lock
        // must serialize the index writes so no note is lost.
        let dir = tmp_dir("parallel");
        let out = dir.join("phrase.wav");
        let inputs: Vec<PathBuf> = (0..8)
            .map(|k| {
                let p = dir.join(format!("res-{k:04}.wav"));
                write_wav(&p, &tone(2000, 0.25 + 0.05 * k as f32), 44100, 16).unwrap();
                p
            })
            .collect();
        std::thread::scope(|scope| {
            let mut handles = Vec::new();
            for input in inputs.iter().take(7) {
                let out = out.clone();
                let input = input.clone();
                handles.push(scope.spawn(move || {
                    let mut argv: Vec<OsString> = vec![
                        out.clone().into(),
                        input.clone().into(),
                        "0".into(),
                        "20".into(),
                    ];
                    for v in ["0", "0", "0", "100", "100", "100", "100", "2", "0", "0", "100"] {
                        argv.push(v.into());
                    }
                    run_wavtool(&argv)
                }));
            }
            for h in handles {
                assert_eq!(h.join().unwrap(), ExitCode::SUCCESS);
            }
        });
        // The phrase renders on the final (LAST_NOTE) call.
        let mut argv: Vec<OsString> = vec![
            out.clone().into(),
            inputs[7].clone().into(),
            "0".into(),
            "20".into(),
        ];
        for v in ["0", "0", "0", "100", "100", "100", "100", "2", "0", "0", "100"] {
            argv.push(v.into());
        }
        argv.push("LAST_NOTE".into());
        assert_eq!(run_wavtool(&argv), ExitCode::SUCCESS);
        let data = fs::read(&out).unwrap();
        assert!(data.starts_with(b"RIFF"), "phrase was rendered");
        let audio = read_audio(&out).unwrap();
        // 8 notes x 20 ms - 7 x 2 ms overlap = 146 ms.
        let expect = ((0.02 * 8.0 - 0.002 * 7.0) * 44100.0f64).round() as usize;
        assert!(
            (audio.samples.len() as isize - expect as isize).abs() <= 2,
            "{} vs {expect}",
            audio.samples.len()
        );
        // No lock/temp leftovers in the phrase directory.
        for f in fs::read_dir(&dir).unwrap() {
            let name = f.unwrap().file_name();
            let name = name.to_string_lossy();
            assert!(
                !name.ends_with(".omrlock") && !name.ends_with(".omswt.tmp"),
                "leftover {name}"
            );
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parallel_presamp_accumulation_keeps_all_notes() {
        let dir = tmp_dir("parallel_presamp");
        let out = dir.join("out.wav");
        let input = dir.join("xxout.wav");
        write_wav(&input, &tone(4000, 0.5), 44100, 16).unwrap();
        std::thread::scope(|scope| {
            let mut handles = Vec::new();
            for _ in 0..6 {
                let mut argv: Vec<OsString> = vec![
                    out.clone().into(),
                    input.clone().into(),
                    "0".into(),
                    "20".into(),
                ];
                for v in ["0", "0", "0", "100", "100", "100", "100", "5", "0", "0", "100"] {
                    argv.push(v.into());
                }
                handles.push(scope.spawn(move || run_wavtool(&argv)));
            }
            for h in handles {
                assert_eq!(h.join().unwrap(), ExitCode::SUCCESS);
            }
        });
        // All notes overlap the previous tail by 5 ms, so whatever the
        // arrival order: 6 x 20 ms - 5 x 5 ms = 95 ms.
        let audio = read_audio(&out).unwrap();
        let expect = ((0.02 * 6.0 - 0.005 * 5.0) * 44100.0f64).round() as usize;
        assert!(
            (audio.samples.len() as isize - expect as isize).abs() <= 2,
            "{} vs {expect}",
            audio.samples.len()
        );
        for f in fs::read_dir(&dir).unwrap() {
            let name = f.unwrap().file_name();
            let name = name.to_string_lossy();
            assert!(
                !name.ends_with(".omrlock") && !name.ends_with(".omswt.tmp"),
                "leftover {name}"
            );
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
