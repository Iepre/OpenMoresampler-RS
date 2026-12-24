//! moreconfig.txt reader (global next to the exe and per-voicebank).
//! Compatible subset of OpenMoresampler's config.c.

use std::collections::HashMap;
use std::path::Path;

use crate::flags::{parse_flags, FlagTable};

#[derive(Clone, Debug)]
pub struct Config {
    pub output_sampling_rate: u32,
    pub output_bit_depth: u32,
    pub resampler_compatibility: bool,
    pub synthesis_utau_style_normalization: i32,
    pub synthesis_loudness_preservation: bool,
    pub synthesis_duration_extension_method: i32,
    pub analysis_f0_min: f32,
    pub analysis_f0_max: f32,
    pub analysis_f0_range_from_path: bool,
    pub meta_flags: HashMap<i32, FlagTable>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            output_sampling_rate: 44100,
            output_bit_depth: 16,
            resampler_compatibility: true,
            synthesis_utau_style_normalization: 2,
            synthesis_loudness_preservation: true,
            synthesis_duration_extension_method: 0,
            analysis_f0_min: 80.0,
            analysis_f0_max: 800.0,
            analysis_f0_range_from_path: true,
            meta_flags: HashMap::new(),
        }
    }
}

fn read_text_lossy(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    let bytes = if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        &bytes[3..]
    } else {
        &bytes[..]
    };
    let s = String::from_utf8_lossy(bytes).into_owned();
    // Also accept UTF-16LE files with BOM, which Windows Notepad may produce.
    if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE {
        let u16s: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        return Some(String::from_utf16_lossy(&u16s));
    }
    Some(s)
}

impl Config {
    /// Load `path` if it exists. Values overwrite the current ones; this is
    /// called first with the global exe-dir file and then with the voicebank
    /// override (matching OpenMoresampler's precedence).
    pub fn load_file(&mut self, path: &Path, is_global: bool) {
        let Some(text) = read_text_lossy(path) else {
            return;
        };
        for raw_line in text.lines() {
            let line = raw_line.trim_end_matches(['\r', '\n']);
            if line.len() <= 2 || line.starts_with('#') {
                continue;
            }
            let Some(sp) = line.find(' ') else {
                continue;
            };
            let key_raw = &line[..sp];
            let val = line[sp + 1..].trim();
            let key = key_raw.strip_prefix('*').unwrap_or(key_raw);
            let on = val.starts_with("on");

            if is_global {
                match key {
                    "output-sampling-rate" => {
                        if let Ok(v) = val.split_whitespace().next().unwrap_or("").parse::<i64>() {
                            if (8000..=192000).contains(&v) {
                                self.output_sampling_rate = v as u32;
                            }
                        }
                    }
                    "output-bit-depth" => {
                        if let Ok(v) = val.split_whitespace().next().unwrap_or("").parse::<i64>() {
                            if matches!(v, 8 | 16 | 24 | 32) {
                                self.output_bit_depth = v as u32;
                            }
                        }
                    }
                    "resampler-compatibility" => {
                        self.resampler_compatibility = on;
                    }
                    "meta-flag-" => {}
                    _ if key.starts_with("meta-flag-") => {
                        if let Ok(idx) = key[10..].trim().parse::<i32>() {
                            if (0..=0xFFF).contains(&idx) {
                                let tbl = self.meta_flags.entry(idx).or_default();
                                parse_flags(tbl, val, &HashMap::new());
                            }
                        }
                    }
                    _ => {}
                }
            }

            match key {
                "synthesis-utau-style-normalization" => {
                    if val.starts_with("full") {
                        self.synthesis_utau_style_normalization = 2;
                    } else if val.starts_with("voiced") {
                        self.synthesis_utau_style_normalization = 1;
                    } else {
                        self.synthesis_utau_style_normalization = 0;
                    }
                }
                "synthesis-loudness-preservation" => {
                    self.synthesis_loudness_preservation = on;
                }
                "synthesis-duration-extension-method" => {
                    if val.starts_with("auto") {
                        self.synthesis_duration_extension_method = 0;
                    } else if val.starts_with("stretch") {
                        self.synthesis_duration_extension_method = 1;
                    } else {
                        self.synthesis_duration_extension_method = 2;
                    }
                }
                "analysis-f0-range-from-path" => {
                    self.analysis_f0_range_from_path = on;
                }
                "analysis-f0-min" => {
                    if let Ok(v) = val.split_whitespace().next().unwrap_or("").parse::<f32>() {
                        if v.is_finite() && v > 0.0 {
                            self.analysis_f0_min = v;
                        }
                    }
                }
                "analysis-f0-max" => {
                    if let Ok(v) = val.split_whitespace().next().unwrap_or("").parse::<f32>() {
                        if v.is_finite() && v > 0.0 {
                            self.analysis_f0_max = v;
                        }
                    }
                }
                _ => {}
            }
        }
        if self.analysis_f0_max < self.analysis_f0_min * 1.1 {
            self.analysis_f0_max = self.analysis_f0_min * 2.0;
        }
    }

    pub fn load_global_and_voice(&mut self, exe_dir: &Path, input_path: &Path) {
        self.load_file(&exe_dir.join("moreconfig.txt"), true);
        if let Some(parent) = input_path.parent() {
            // Avoid loading the same global file twice.
            let vc = parent.join("moreconfig.txt");
            if vc != exe_dir.join("moreconfig.txt") {
                self.load_file(&vc, false);
            }
        }
    }

    pub fn output_sampling_rate_i32(&self) -> i32 {
        self.output_sampling_rate as i32
    }
}

/// Infer an average F0 from a voicebank folder name like "C4" or "foo_A3".
pub fn f0_from_dirname(path: &Path) -> Option<f64> {
    let parent = path.parent()?;
    let name = parent.file_name()?.to_string_lossy();
    let name = name.as_ref();
    if let Some(f) = crate::args::pitch_to_hz(name) {
        // Only accept actual note names here (not a numeric frequency).
        if crate::args::midi_from_note(name).is_some() {
            return Some(f);
        }
    }
    for part in name.split('_') {
        if crate::args::midi_from_note(part).is_some() {
            if let Some(f) = crate::args::pitch_to_hz(part) {
                return Some(f);
            }
        }
    }
    None
}
