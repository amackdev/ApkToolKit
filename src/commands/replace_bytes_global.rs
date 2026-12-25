//! `ApkToolKit replace-bytes-global` — raw byte find/replace across all DEX entries.

use crate::apk::Apk;
use crate::error::{Error, Result};

/// Raw byte find/replace across all DEX entries (fast, no smali parsing).
/// Accepts `0x`-prefixed hex constants (e.g. "0x1fa265a"), raw hex, or UTF-8 text.
/// Old and new must decode to the same byte length. The DEX header checksum and signature of every edited file are recomputed.
pub fn run(
    input: &str,
    output: &str,
    old_hex: &str,
    new_hex: &str,
    sig_dir: Option<&str>,
    no_sign: bool,
) -> Result<()> {
    let sig_dir = if no_sign { None } else { sig_dir };

    let old = try_decode_bytes(old_hex);
    let new = try_decode_bytes(new_hex);
    if old.is_empty() {
        return Err(Error::Other("the bytes to replace must not be empty".into()));
    }
    if old.len() != new.len() {
        return Err(Error::Other(
            "old and new must have the same length (in bytes)".into(),
        ));
    }

    let mut apk = Apk::open(input)?;
    let dex_entries = apk.dex()?;

    // Each DEX file is independent: search, replace and re-hash them on a few threads. Results come back in input order.
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).clamp(1, 4);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let results = std::sync::Mutex::new(vec![None; dex_entries.len()]);
    std::thread::scope(|scope| {
        for _ in 0..workers.min(dex_entries.len().max(1)) {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some((_, bytes)) = dex_entries.get(i) else { break };
                let mut modified = bytes.clone();
                let out = if replace_all(&mut modified, &old, &new) == 0 {
                    None
                } else {
                    // the edit invalidated the header's checksum and signature
                    crate::dexfix::fix_header(&mut modified);
                    Some(modified)
                };
                results.lock().unwrap_or_else(|e| e.into_inner())[i] = out;
            });
        }
    });
    let edited = results.into_inner().unwrap_or_else(|e| e.into_inner());
    let _: &Vec<Option<Vec<u8>>> = &edited;
    for ((dex_name, _), modified) in dex_entries.iter().zip(edited) {
        if let Some(modified) = modified {
            apk.put_entry(dex_name, modified)
                .map_err(|e| Error::Other(format!("Failed to put DEX entry {dex_name}: {e}")))?;
        }
    }

    apk.edits()?;
    let signed = crate::output::write_apk(&mut apk, output, sig_dir)?;

    println!(
        "Replaced bytes globally in {} ({}).",
        input,
        if signed { "signatures restored" } else { "unsigned, no signatures" }
    );
    println!("Output: {}", output);

    Ok(())
}

/// Replace every non-overlapping occurrence of `old` in `data` by `new` (same length). Returns how many were replaced.
/// `old` must not be empty.
fn replace_all(data: &mut [u8], old: &[u8], new: &[u8]) -> usize {
    debug_assert!(!old.is_empty() && old.len() == new.len());
    let mut count = 0;
    let mut pos = 0;
    while let Some(found) = data[pos..].windows(old.len()).position(|w| w == old) {
        let at = pos + found;
        data[at..at + old.len()].copy_from_slice(new);
        pos = at + old.len();
        count += 1;
    }
    count
}

/// The value of one ASCII hex digit.
fn hex_digit(b: u8) -> Option<u8> {
    (b as char).to_digit(16).map(|d| d as u8)
}

/// Decode a string of ASCII hex digit pairs; `None` if it has anything else or an odd length.
fn decode_hex_pairs(s: &str) -> Option<Vec<u8>> {
    let bytes = s.as_bytes();
    if bytes.is_empty() || !bytes.len().is_multiple_of(2) {
        return None;
    }
    bytes
        .chunks(2)
        .map(|pair| Some(hex_digit(pair[0])? << 4 | hex_digit(pair[1])?))
        .collect()
}

/// Try to decode input as bytes. Priority:
/// 1. `0x`-prefixed hex → little-endian bytes
/// 2. Raw even-length hex → raw bytes
/// 3. Otherwise → UTF-8 text bytes
pub(crate) fn try_decode_bytes(s: &str) -> Vec<u8> {
    if s.starts_with("0x") || s.starts_with("0X") {
        return decode_0x_hex(s).unwrap_or_else(|| s.as_bytes().to_vec());
    }
    decode_hex_pairs(s).unwrap_or_else(|| s.as_bytes().to_vec())
}

/// Decode a `0x`-prefixed hex constant into little-endian DEX bytes.
fn decode_0x_hex(s: &str) -> Option<Vec<u8>> {
    let s = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X"))?;
    if s.is_empty() {
        return None;
    }
    let padded = if s.len() % 2 != 0 {
        format!("0{s}")
    } else {
        s.to_string()
    };
    let mut le = decode_hex_pairs(&padded)?;
    le.reverse();
    Some(le)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_constants_are_little_endian() {
        assert_eq!(try_decode_bytes("0x1fa265a"), vec![0x5a, 0x26, 0xfa, 0x01]);
        assert_eq!(try_decode_bytes("0X0102"), vec![0x02, 0x01]);
        assert_eq!(try_decode_bytes("0xf"), vec![0x0f]);
    }

    #[test]
    fn raw_hex_keeps_its_order_and_anything_else_is_text() {
        assert_eq!(try_decode_bytes("0a0B"), vec![0x0a, 0x0b]);
        assert_eq!(try_decode_bytes("hello"), b"hello");
        assert_eq!(try_decode_bytes("abc"), b"abc", "odd length is text");
        assert_eq!(try_decode_bytes("zz"), b"zz", "even length but not hex is text");
        assert_eq!(try_decode_bytes("0xzz"), b"0xzz", "a bad constant falls back to its text");
        assert_eq!(try_decode_bytes(""), b"");
    }

    #[test]
    fn non_ascii_text_does_not_panic() {
        // byte-index slicing used to panic on 'é' (2 bytes) at an odd position
        for s in ["aéb", "éé", "éa", "日本語", "0xé", "0x日本", "é0x", "\u{1F600}x"] {
            let _ = try_decode_bytes(s);
        }
        assert_eq!(try_decode_bytes("aéb"), "aéb".as_bytes());
    }

    #[test]
    fn a_sign_is_not_a_hex_digit() {
        // u8::from_str_radix accepts a leading '+', so "+f" used to decode as the byte 0x0f
        assert_eq!(try_decode_bytes("+f"), b"+f");
    }

    #[test]
    fn replace_all_replaces_every_occurrence_once() {
        let mut d = b"abcabcabc".to_vec();
        assert_eq!(replace_all(&mut d, b"abc", b"xyz"), 3);
        assert_eq!(d, b"xyzxyzxyz");
        let mut d = b"aaaa".to_vec();
        assert_eq!(replace_all(&mut d, b"aa", b"bb"), 2, "matches do not overlap");
        assert_eq!(d, b"bbbb");
        let mut d = b"xyz".to_vec();
        assert_eq!(replace_all(&mut d, b"q", b"r"), 0);
        assert_eq!(replace_all(&mut d, b"xyzw", b"abcd"), 0, "needle longer than the data");
        assert_eq!(d, b"xyz");
    }

    #[test]
    fn the_replacement_may_contain_the_pattern_without_looping() {
        let mut d = b"abab".to_vec();
        assert_eq!(replace_all(&mut d, b"ab", b"aab"[..2].as_ref()), 2);
        let mut d = b"aXa".to_vec();
        assert_eq!(replace_all(&mut d, b"a", b"a"), 2, "identical replacement terminates");
    }
}
