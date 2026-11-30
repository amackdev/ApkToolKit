//! `ApkToolKit replace-text-global` — replace text in all methods of all classes.
//!
//! Optimized: only exports/re-injects classes whose DEX bytes contain the target
//! text, avoiding a full-class smali parse for large JARs.

use crate::apk::Apk;
use crate::error::Result;
use std::io::Write;
use crate::smali::Smali;
use std::collections::BTreeSet;
use std::fs::File;
use std::thread;

/// Replace `old` with `new` in all method bodies across all classes.
pub fn run(
    input_apk: &str,
    output_apk: &str,
    old: &str,
    new: &str,
    sig_dir: Option<&str>,
) -> Result<()> {
    // Phase 1: Collect all class names (single open, DEX parsed once).
    let mut apk = Apk::open(input_apk)?;
    let dex_entries = apk.dex()?;
    let class_names: Vec<String> = {
        let mut names = Vec::new();
        for (_dex_name, dex_bytes) in &dex_entries {
            let dex = apkscope_core::dex::Dex::parse(dex_bytes)
                .map_err(|e| crate::error::Error::Other(format!("DEX parse error: {e}")))?;
            for c in 0..dex.class_count {
                let desc = dex.class_descriptor(c).map_err(|e| {
                    crate::error::Error::Other(format!("Class descriptor error: {e}"))
                })?;
                let desc_str = apkscope_core::dex::descriptor(&desc);
                let java_name = desc_str
                    .trim_start_matches('L')
                    .trim_end_matches(';')
                    .replace('/', ".");
                names.push(java_name);
            }
        }
        names.sort();
        names.dedup();
        names
    };

    if class_names.is_empty() {
        return Err(crate::error::Error::Other("no classes found in APK".into()));
    }

    // Phase 2: Collect candidate classes via per-class DEX byte pre-filter.
    let old_bytes = decode_search_bytes(old);
    let mut candidate_classes: Vec<String> = Vec::new();
    for (_dex_name, dex_bytes) in &dex_entries {
        let dex = apkscope_core::dex::Dex::parse(dex_bytes)
            .map_err(|e| crate::error::Error::Other(format!("DEX parse error: {e}")))?;
        for c in 0..dex.class_count {
            let class_data = dex.class_data(c).map_err(|e| {
                crate::error::Error::Other(format!("Class data error: {e}"))
            })?;
            let desc = dex.class_descriptor(c).map_err(|e| {
                crate::error::Error::Other(format!("Class descriptor error: {e}"))
            })?;
            let desc_str = apkscope_core::dex::descriptor(&desc);
            let java_name = desc_str
                .trim_start_matches('L')
                .trim_end_matches(';')
                .replace('/', ".");
            // Scan method code sections for target bytes
            let mut found = false;
            for method in &class_data.methods {
                if let Some(code) = &method.code {
                    if contains_slice_le(code.insns, &old_bytes) {
                        found = true;
                        break;
                    }
                }
            }
            if found {
                candidate_classes.push(java_name);
            }
        }
    }

    if candidate_classes.is_empty() {
        eprintln!(
            "replace-text-global: text '{}' not found in any class — nothing patched",
            old
        );
        if input_apk != output_apk {
            std::fs::copy(input_apk, output_apk).map_err(|e| crate::error::Error::Io(e))?;
        }
        return Ok(());
    }

    eprintln!(
        "replace-text-global: {} class(es) contain target bytes — exporting smali",
        candidate_classes.len()
    );

    // Phase 3: Export only candidate classes to smali in parallel, then grep-style
    // search the smali TEXT for the target string (authoritative check).
    let num_threads = thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .clamp(1, candidate_classes.len());
    let chunk_size = (candidate_classes.len() + num_threads - 1) / num_threads;
    let chunks: Vec<Vec<String>> = candidate_classes
        .chunks(chunk_size)
        .map(|c| c.to_vec())
        .collect();

    let modified: Vec<(String, String)> = {
        let handles: Vec<_> = chunks
            .into_iter()
            .map(|chunk| {
                let input_apk = input_apk.to_string();
                let old = old.to_string();
                let new = new.to_string();
                thread::spawn(move || -> Result<Vec<(String, String)>> {
                    let file = File::open(&input_apk)
                        .map_err(|e| crate::error::Error::Io(e))?;
                    let mut apk = Apk::from_file(file)
                        .map_err(|e| crate::error::Error::Other(format!("Failed to open APK: {e}")))?;
                    let mut out = Vec::with_capacity(chunk.len());
                    let mut skip_count = 0usize;
                    for class_name in &chunk {
                        let smali_text = match Smali::export(&mut apk, class_name) {
                            Ok(s) => s.text().to_string(),
                            Err(_) => {
                                skip_count += 1;
                                continue;
                            }
                        };

                        // Grep-style: does this class's smali text contain `old`?
                        if !smali_text.contains(&old) {
                            continue;
                        }

                        let mut smali = Smali::from_text(smali_text.clone());
                        match smali.replace_text_all(&old, &new) {
                            Ok(_) => {
                                out.push((class_name.clone(), smali.text().to_string()));
                            }
                            Err(e) => {
                                skip_count += 1;
                                eprintln!("replace-text-global: warning — {e}");
                                continue;
                            }
                        }
                    }
                    if skip_count > 0 {
                        eprintln!("replace-text-global: warning — skipped {skip_count} class(es) in this chunk (export errors)");
                    }
                    Ok(out)
                })
            })
            .collect();

        let mut results = Vec::new();
        let mut hit_count = 0usize;
        for h in handles {
            let join_result = h.join().map_err(|_| {
                crate::error::Error::Other("thread panic during parallel export".into())
            })?;
            let chunk_results = join_result?;
            hit_count += chunk_results.len();
            for (class_name, smali) in chunk_results {
                results.push((class_name, smali));
            }
        }
        eprintln!(
            "replace-text-global: {} class(es) contain target text — modifying",
            hit_count
        );
        results
    };

    if modified.is_empty() {
        eprintln!(
            "replace-text-global: text '{}' not found in any class — nothing patched",
            old
        );
        if input_apk != output_apk {
            std::fs::copy(input_apk, output_apk).map_err(|e| crate::error::Error::Io(e))?;
        }
        return Ok(());
    }

    // Phase 4: Sequential inject (single open, shared `Classes` state).
    let mut apk = Apk::open(input_apk)?;
    let classes = apk.classes()?;
    // Deduplicate by class, preserving first occurrence.
    let mut seen = BTreeSet::new();
    for (class_name, smali_text) in &modified {
        if !seen.insert(class_name.clone()) {
            continue;
        }
        classes
            .set_text(smali_text)
            .map_err(|e| crate::error::Error::Other(format!("Failed to set smali text for {class_name}: {e}")))?;
    }

    let _edits = apk.edits()?;

    let temp_output = format!("{output_apk}.tmp");
    {
        let mut out_file = std::fs::File::create(&temp_output).map_err(|e| crate::error::Error::Io(e))?;
        apk.rebuild(&mut out_file).map_err(|e| crate::error::Error::Rebuild(e.to_string()))?;
        out_file.flush().map_err(|e| crate::error::Error::Io(e))?;
    }

    let signatures_restored = if let Some(dir) = sig_dir {
        crate::signature::restore_signatures(&temp_output, dir, output_apk)?;
        let _ = std::fs::remove_file(&temp_output);
        true
    } else {
        std::fs::rename(&temp_output, output_apk).map_err(|e| crate::error::Error::Io(e))?;
        false
    };

    if signatures_restored {
        println!("Replaced text globally (signatures restored).");
    } else {
        println!("Replaced text globally (unsigned, no signatures).");
    }
    println!("Output: {}", output_apk);

    Ok(())
}

/// Convert a search string to DEX byte candidates for pre-filtering.
fn decode_search_bytes(s: &str) -> Vec<u8> {
    let s = s.trim();
    let hex = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X"));

    if let Some(hex) = hex {
        let padded = if hex.len() % 2 != 0 {
            format!("0{}", hex)
        } else {
            hex.to_string()
        };
        let bytes: Vec<u8> = (0..padded.len())
            .step_by(2)
            .filter_map(|i| u8::from_str_radix(&padded[i..i + 2], 16).ok())
            .collect();
        if !bytes.is_empty() {
            return bytes;
        }
    }

    s.as_bytes().to_vec()
}

/// Check if `needle` appears in `haystack`, trying both directions
/// (for little-endian DEX constant encoding).
fn contains_slice_le(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    if haystack.windows(needle.len()).any(|w| w == needle) {
        return true;
    }
    let rev: Vec<u8> = needle.iter().rev().cloned().collect();
    haystack.windows(rev.len()).any(|w| w == rev.as_slice())
}
