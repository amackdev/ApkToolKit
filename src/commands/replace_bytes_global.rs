//! `ApkToolKit replace-bytes-global` — raw byte find/replace across all DEX entries.

use crate::apk::Apk;
use crate::error::Result;
use std::io::Write;

/// Raw byte find/replace across all DEX entries (fast, no smali parsing).
/// Accepts `0x`-prefixed hex constants (e.g. "0x1fa265a"), raw hex, or UTF-8 text.
/// Old and new must decode to the same byte length.
pub fn run(
    input: &str,
    output: &str,
    old_hex: &str,
    new_hex: &str,
    sig_dir: Option<&str>,
    no_sign: bool,
) -> Result<()> {
    let sig_dir = if no_sign { None } else { sig_dir.as_deref() };

    let old = try_decode_bytes(old_hex);
    let new = try_decode_bytes(new_hex);
    if old.len() != new.len() {
        return Err(crate::error::Error::Other(
            "old and new must have the same length (in bytes)".into(),
        ));
    }

    let mut apk = Apk::open(input)?;
    let dex_entries = apk.dex()?;

    for (dex_name, dex_bytes) in &dex_entries {
        let mut modified = dex_bytes.clone();
        let mut pos = 0;
        while pos <= modified.len().saturating_sub(old.len()) {
            if modified[pos..pos + old.len()] == old[..] {
                modified[pos..pos + old.len()].copy_from_slice(&new[..]);
                pos += old.len();
            } else {
                pos += 1;
            }
        }

        if modified != *dex_bytes {
            apk.put_entry(dex_name, modified).map_err(|e| {
                crate::error::Error::Other(format!("Failed to put DEX entry {dex_name}: {e}"))
            })?;
        }
    }

    let _edits = apk.edits()?;

    let temp_output = format!("{output}.tmp");
    {
        let mut out_file = std::fs::File::create(&temp_output).map_err(|e| crate::error::Error::Io(e))?;
        apk.rebuild(&mut out_file).map_err(|e| crate::error::Error::Rebuild(e.to_string()))?;
        out_file.flush().map_err(|e| crate::error::Error::Io(e))?;
    }

    let _signatures_restored = if let Some(dir) = sig_dir {
        crate::signature::restore_signatures(&temp_output, dir, output)?;
        let _ = std::fs::remove_file(&temp_output);
        true
    } else {
        std::fs::rename(&temp_output, output).map_err(|e| crate::error::Error::Io(e))?;
        false
    };

    println!(
        "Replaced bytes globally in {} (unsigned, no signatures).",
        input
    );
    println!("Output: {}", output);

    Ok(())
}

/// Try to decode input as bytes. Priority:
/// 1. `0x`-prefixed hex → little-endian bytes
/// 2. Raw even-length hex → raw bytes
/// 3. Otherwise → UTF-8 text bytes
fn try_decode_bytes(s: &str) -> Vec<u8> {
    if s.starts_with("0x") || s.starts_with("0X") {
        return decode_0x_hex(s).unwrap_or_else(|| s.as_bytes().to_vec());
    }
    if s.len() % 2 == 0 && !s.is_empty() {
        if let Some(bytes) = (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
            .collect::<Option<Vec<u8>>>()
        {
            return bytes;
        }
    }
    s.as_bytes().to_vec()
}

/// Decode a `0x`-prefixed hex constant into little-endian DEX bytes.
fn decode_0x_hex(s: &str) -> Option<Vec<u8>> {
    let s = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X"))?;
    if s.is_empty() {
        return None;
    }
    let padded = if s.len() % 2 != 0 {
        format!("0{}", s)
    } else {
        s.to_string()
    };
    let bytes: Vec<u8> = (0..padded.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&padded[i..i + 2], 16).ok())
        .collect::<Option<Vec<u8>>>()?;
    let mut le = bytes;
    le.reverse();
    Some(le)
}
