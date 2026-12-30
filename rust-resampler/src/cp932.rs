//! Shift_JIS / Windows-31J (CP932) codec backed by `encoding_rs`.
//!
//! The public helpers keep the strict semantics otogen and the wavtool rely
//! on: `encode` fails with the first unrepresentable character, and
//! `decode_strict` returns `None` for malformed or unmapped byte sequences
//! instead of substituting replacement characters. All mapping data comes
//! from the `encoding_rs` WHATWG tables (Apache-2.0/MIT/BSD-3-Clause).
//!
//! One CP932 extension is kept locally: U+3094 (ゔ, hiragana vu) is a
//! standard CP932 code point (0x82F5, IBM extension) that some OpenUtau
//! Japanese voicebanks use in notes and filenames, but the WHATWG Shift_JIS
//! index omits it. U+3094 can be encoded/decoded through 0x82F5 here, and
//! decoding 0x82F5 yields U+3094 instead of U+30F4 (ヴ), so existing
//! Shift_JIS `oto.ini` files with ゔ round-trip cleanly.

fn encoding() -> &'static encoding_rs::Encoding {
    encoding_rs::SHIFT_JIS
}

/// CP932 code for U+3094 (hiragana vu), omitted from the WHATWG table.
const HIRAGANA_VU: char = '\u{3094}';
const HIRAGANA_VU_CP932: [u8; 2] = [0x82, 0xF5];

/// True when `ch` is ASCII or representable in CP932.
pub fn can_encode_char(ch: char) -> bool {
    if ch.is_ascii() || ch == HIRAGANA_VU {
        return true;
    }
    let mut buf = [0u8; 4];
    let s = ch.encode_utf8(&mut buf);
    !encoding().encode(s).2
}

/// True when every character of `text` is representable in CP932.
#[cfg(test)]
pub fn can_encode(text: &str) -> bool {
    text.chars().all(can_encode_char)
}

/// Encode one `encoding_rs` run (no U+3094 inside) into `out`, returning
/// the first unmappable character when the run cannot be represented.
fn encode_run(run: &str, out: &mut Vec<u8>) -> Result<(), char> {
    let (bytes, _, had_errors) = encoding().encode(run);
    if had_errors {
        return Err(run
            .chars()
            .find(|&ch| !can_encode_char(ch))
            .unwrap_or('\u{FFFD}'));
    }
    out.extend_from_slice(&bytes);
    Ok(())
}

/// Encode `text` as CP932 bytes. Returns the first character that cannot
/// be represented in CP932.
pub fn encode(text: &str) -> Result<Vec<u8>, char> {
    if !text.contains(HIRAGANA_VU) {
        let mut out = Vec::with_capacity(text.len() + 8);
        encode_run(text, &mut out)?;
        return Ok(out);
    }
    let mut out = Vec::with_capacity(text.len() + 8);
    let mut run = String::new();
    for ch in text.chars() {
        if ch == HIRAGANA_VU {
            if !run.is_empty() {
                encode_run(&run, &mut out)?;
                run.clear();
            }
            out.extend_from_slice(&HIRAGANA_VU_CP932);
        } else {
            run.push(ch);
        }
    }
    if !run.is_empty() {
        encode_run(&run, &mut out)?;
    }
    Ok(out)
}

/// Strictly decode a byte run with `encoding_rs`, rejecting C1 controls.
fn decode_run(chunk: &[u8], out: &mut String) -> Option<()> {
    let decoded = encoding().decode_without_bom_handling_and_without_replacement(chunk)?;
    // CP932 has no C1 control area; WHATWG Shift_JIS decodes 0x80/0xA0/
    // 0xFD..0xFF as U+0080..U+00FF controls where the classic table has no
    // mapping. Treat them as malformed.
    if decoded.chars().any(|c| (0x80..=0x9F).contains(&(c as u32))) {
        return None;
    }
    out.push_str(&decoded);
    Some(())
}

/// Strictly decode CP932 bytes. Returns `None` for malformed or unmapped
/// byte sequences (no best-fit substitution).
pub fn decode_strict(bytes: &[u8]) -> Option<String> {
    let mut out = String::with_capacity(bytes.len());
    let mut start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b < 0x80 || (0xA1..=0xDF).contains(&b) {
            i += 1;
            continue;
        }
        let is_lead = (0x81..=0x9F).contains(&b) || (0xE0..=0xFC).contains(&b);
        if !is_lead || i + 1 >= bytes.len() {
            return None;
        }
        let t = bytes[i + 1];
        if !((0x40..=0x7E).contains(&t) || (0x80..=0xFC).contains(&t)) {
            return None;
        }
        // U+3094 (ゔ) uses the CP932 extension code 0x82F5 which WHATWG
        // decodes as U+30F4 (ヴ); restore the hiragana form.
        if b == HIRAGANA_VU_CP932[0] && t == HIRAGANA_VU_CP932[1] {
            decode_run(&bytes[start..i], &mut out)?;
            out.push(HIRAGANA_VU);
            i += 2;
            start = i;
            continue;
        }
        i += 2;
    }
    decode_run(&bytes[start..], &mut out)?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_ascii_kana_kanji_and_halfwidth() {
        for text in [
            "ka.wav=ka,0,100,300,50,25\n",
            "\u{304b}\u{304d}\u{304f}\u{3051}\u{3053}",
            "\u{3042}\u{3044}\u{3046}\u{3048}\u{304a}.wav=\u{304b},0,1,2,3,4",
            "\u{6f22}\u{5b57}\u{30ab}\u{30bf}\u{30ab}\u{30ca}\u{FF76}",
        ] {
            let bytes = encode(text).unwrap();
            assert_eq!(decode_strict(&bytes).as_deref(), Some(text), "{}", text);
            assert!(can_encode(text));
        }
        assert_eq!(encode("\u{304b}").unwrap(), vec![0x82, 0xA9]);
        assert_eq!(encode("\u{6f22}").unwrap(), vec![0x8A, 0xBF]);
        assert_eq!(encode("\u{FF76}").unwrap(), vec![0xB6]);
    }

    #[test]
    fn rejects_unencodable_and_malformed_input() {
        let err = encode("ka \u{1EA1}").unwrap_err();
        assert_eq!(err, '\u{1EA1}');
        assert!(!can_encode_char('\u{1EA1}'));
        assert!(!can_encode_char('\u{1F600}'));
        assert!(decode_strict(&[0x82]).is_none());
        assert!(decode_strict(&[0x82, 0x20]).is_none());
        assert!(decode_strict(&[0xFF]).is_none());
        assert!(decode_strict(&[0x80]).is_none());
    }

    #[test]
    fn canonical_decode_and_alias_encode() {
        // 0x8191 decodes to U+FFE0 (fullwidth cent sign); the WHATWG
        // encoder only accepts the canonical character, not U+00A2.
        assert_eq!(encode("\u{FFE0}").unwrap(), vec![0x81, 0x91]);
        assert_eq!(decode_strict(&[0x81, 0x91]).unwrap(), "\u{FFE0}");
        assert_eq!(encode("\u{00A2}"), Err('\u{00A2}'));
    }

    #[test]
    fn extension_and_halfwidth_codes_match_cp932() {
        for (text, bytes) in [
            ("\u{2460}", vec![0x87, 0x40]),
            ("\u{9AD9}", vec![0xFB, 0xFC]),
            ("\u{FF76}", vec![0xB6]),
        ] {
            assert_eq!(encode(text).unwrap(), bytes, "{}", text);
            assert_eq!(decode_strict(&bytes).as_deref(), Some(text));
        }
    }

    #[test]
    fn hiragana_vu_roundtrips_through_the_ibm_extension_code() {
        let text = "\u{3094}.wav=\u{3094},0,1,2,3,4\n";
        let bytes = encode(text).unwrap();
        assert_eq!(&bytes[..2], &HIRAGANA_VU_CP932);
        assert_eq!(decode_strict(&bytes).as_deref(), Some(text));
        assert!(can_encode_char(HIRAGANA_VU));
        assert_eq!(decode_strict(&[0x82, 0xF5]).as_deref(), Some("\u{3094}"));
        // Hiragana vu mixed with ordinary kana and kanji.
        let mixed = "\u{304b}\u{3094}\u{6f22}\u{3094}";
        assert_eq!(decode_strict(&encode(mixed).unwrap()).as_deref(), Some(mixed));
    }
}
