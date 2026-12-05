//! `ApkToolKit patch -p <TYPE>` — unified smali modification command.
//!
//! The `-p`/`--patch-type` flag selects the modification:
//!   method, replace-text, insert-after, insert-before, remove-lines,
//!   append-method, replace-text-class, replace-text-global
//!
//! Signatures are restored by default: META-INF + v2/v3 signing block are
//! auto-extracted to a temp directory before patching, then re-applied after.
//! Use `--no-sign` for unsigned output.

use crate::apk::Apk;
use crate::cli::PatchType;
use crate::error::{Error, Result};
use crate::signature;
use crate::smali::Smali;
use std::fs;
use std::io::{Read, Write};
use std::path::PathBuf;

/// Read the new method body from `--smali-body` or `--smali-file` (`-` = stdin).
fn read_body(smali_file: Option<&str>, smali_body: Option<&str>) -> Result<String> {
    match smali_body {
        Some(body) => Ok(body.to_string()),
        None => {
            let smali_file = smali_file.ok_or_else(|| {
                Error::Other("either --smali-file or --smali-body is required".into())
            })?;
            if smali_file == "-" {
                let mut buf = String::new();
                std::io::stdin()
                    .read_to_string(&mut buf)
                    .map_err(|e| Error::Io(e))?;
                Ok(buf)
            } else {
                fs::read_to_string(smali_file).map_err(|e| Error::Io(e))
            }
        }
    }
}

/// Require an option to be present for a given patch type, else error.
fn require<T>(value: Option<T>, flag: &str, patch_type: PatchType) -> Result<T> {
    value.ok_or_else(|| {
        Error::Other(format!("--{flag} is required for -p {:?}", patch_type))
    })
}

pub fn run(
    input: &str,
    output: &str,
    patch_type: PatchType,
    class: Option<&str>,
    method: Option<&str>,
    smali_file: Option<&str>,
    smali_body: Option<&str>,
    old: Option<&str>,
    new: Option<&str>,
    anchor: Option<&str>,
    text: Option<&str>,
    pattern: Option<&str>,
    method_decl: Option<&str>,
    sig_dir: Option<&str>,
    keep_sig: bool,
    no_sign: bool,
) -> Result<()> {
    // Resolve signature handling:
    // 1. --no-sign → no signatures at all (unsigned output)
    // 2. --sig-dir <dir> → use that directory
    // 3. default → auto-extract to temp dir, re-apply after, then clean up
    let _ = keep_sig; // keep_sig is implied by default behavior (no --no-sign)
    let mut auto_sig_dir: Option<PathBuf> = None;
    let sig_dir: Option<String> = if no_sign {
        None
    } else if let Some(dir) = sig_dir {
        Some(dir.to_string())
    } else {
        let temp_dir = std::env::temp_dir().join(format!(
            "apktoolkit_patch_sig_{}",
            std::process::id()
        ));
        fs::create_dir_all(&temp_dir).map_err(|e| Error::Io(e))?;
        let _extracted = signature::extract_signatures(input, &temp_dir)?;
        auto_sig_dir = Some(temp_dir.clone());
        Some(temp_dir.to_string_lossy().to_string())
    };
    let sig_dir_ref: Option<&str> = sig_dir.as_deref();

    let mut apk = Apk::open(input)?;

    match patch_type {
        PatchType::Method => {
            let class = require(class, "class", patch_type)?;
            let method = require(method, "method", patch_type)?;
            let new_body = read_body(smali_file, smali_body)?;
            let mut smali = Smali::export(&mut apk, class)?;
            smali.patch_method(method, &new_body)?;
            smali.inject_into(&mut apk, class)?;
        }
        PatchType::ReplaceText => {
            let class = require(class, "class", patch_type)?;
            let method = require(method, "method", patch_type)?;
            let old = require(old, "old", patch_type)?;
            let new = require(new, "new", patch_type)?;
            let mut smali = Smali::export(&mut apk, class)?;
            smali.replace_text(method, old, new)?;
            smali.inject_into(&mut apk, class)?;
        }
        PatchType::InsertAfter => {
            let class = require(class, "class", patch_type)?;
            let method = require(method, "method", patch_type)?;
            let anchor = require(anchor, "anchor", patch_type)?;
            let text = require(text, "text", patch_type)?;
            let mut smali = Smali::export(&mut apk, class)?;
            smali.insert_after(method, anchor, text)?;
            smali.inject_into(&mut apk, class)?;
        }
        PatchType::InsertBefore => {
            let class = require(class, "class", patch_type)?;
            let method = require(method, "method", patch_type)?;
            let anchor = require(anchor, "anchor", patch_type)?;
            let text = require(text, "text", patch_type)?;
            let mut smali = Smali::export(&mut apk, class)?;
            smali.insert_before(method, anchor, text)?;
            smali.inject_into(&mut apk, class)?;
        }
        PatchType::RemoveLines => {
            let class = require(class, "class", patch_type)?;
            let method = require(method, "method", patch_type)?;
            let pattern = require(pattern, "pattern", patch_type)?;
            let mut smali = Smali::export(&mut apk, class)?;
            smali.remove_lines(method, pattern)?;
            smali.inject_into(&mut apk, class)?;
        }
        PatchType::AppendMethod => {
            let class = require(class, "class", patch_type)?;
            let method_decl = require(method_decl, "method-decl", patch_type)?;
            let smali_body = require(smali_body, "smali-body", patch_type)?;
            let mut smali = Smali::export(&mut apk, class)?;
            smali.append_method(method_decl, smali_body)?;
            smali.inject_into(&mut apk, class)?;
        }
        PatchType::ReplaceTextClass => {
            let class = require(class, "class", patch_type)?;
            let old = require(old, "old", patch_type)?;
            let new = require(new, "new", patch_type)?;
            let mut smali = Smali::export(&mut apk, class)?;
            smali.replace_text_all(old, new)?;
            smali.inject_into(&mut apk, class)?;
        }
        PatchType::ReplaceTextGlobal => {
            let old = require(old, "old", patch_type)?;
            let new = require(new, "new", patch_type)?;
            apply_replace_text_global(&mut apk, input, old, new)?;
        }
    }

    let _edits = apk.edits()?;
    write_output(&mut apk, input, output, sig_dir_ref, auto_sig_dir, no_sign)
}

#[allow(dead_code)]
/// Replace text globally across all classes (candidate-prefilter + parallel export).
fn replace_text_global_inline(
    apk: &mut Apk,
    input_apk: &str,
    output_apk: &str,
    old: &str,
    new: &str,
    sig_dir: Option<&str>,
    temp_sig_dir: Option<PathBuf>,
) -> Result<()> {
    use std::collections::BTreeSet;
    use std::fs::File;
    use std::thread;

    let dex_entries = apk.dex()?;
    let class_names: Vec<String> = {
        let mut names = Vec::new();
        for (_dex_name, dex_bytes) in &dex_entries {
            let dex = apkscope_core::dex::Dex::parse(dex_bytes)
                .map_err(|e| Error::Other(format!("DEX parse error: {e}")))?;
            for c in 0..dex.class_count {
                let desc = dex.class_descriptor(c).map_err(|e| {
                    Error::Other(format!("Class descriptor error: {e}"))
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
        return Err(Error::Other("no classes found in APK".into()));
    }

    let old_bytes = decode_search_bytes(old);
    let mut candidate_classes: Vec<String> = Vec::new();
    for (_dex_name, dex_bytes) in &dex_entries {
        let dex = apkscope_core::dex::Dex::parse(dex_bytes)
            .map_err(|e| Error::Other(format!("DEX parse error: {e}")))?;
        for c in 0..dex.class_count {
            let class_data = dex.class_data(c).map_err(|e| {
                Error::Other(format!("Class data error: {e}"))
            })?;
            let desc = dex.class_descriptor(c).map_err(|e| {
                Error::Other(format!("Class descriptor error: {e}"))
            })?;
            let desc_str = apkscope_core::dex::descriptor(&desc);
            let java_name = desc_str
                .trim_start_matches('L')
                .trim_end_matches(';')
                .replace('/', ".");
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
            fs::copy(input_apk, output_apk).map_err(|e| Error::Io(e))?;
        }
        return Ok(());
    }

    eprintln!(
        "replace-text-global: {} class(es) contain target bytes — exporting smali",
        candidate_classes.len()
    );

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
                        .map_err(|e| Error::Io(e))?;
                    let mut apk = Apk::from_file(file)
                        .map_err(|e| Error::Other(format!("Failed to open APK: {e}")))?;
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
                Error::Other("thread panic during parallel export".into())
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
            fs::copy(input_apk, output_apk).map_err(|e| Error::Io(e))?;
        }
        return Ok(());
    }

    // Sequential inject (single open, shared `Classes` state).
    let mut apk = Apk::open(input_apk)?;
    let classes = apk.classes()?;
    let mut seen = BTreeSet::new();
    for (class_name, smali_text) in &modified {
        if !seen.insert(class_name.clone()) {
            continue;
        }
        classes
            .set_text(smali_text)
            .map_err(|e| Error::Other(format!("Failed to set smali text for {class_name}: {e}")))?;
    }

    let _edits = apk.edits()?;
    write_output(&mut apk, input_apk, output_apk, sig_dir, temp_sig_dir, false)
}

/// Apply replace-text-global to an already-open `Apk`, modifying its classes in place.
/// Does NOT rebuild or write output — caller handles `apk.edits()` + `write_output`.
/// `input_path` is the APK path, used by worker threads to open their own file handles.
pub(crate) fn apply_replace_text_global(
    apk: &mut Apk,
    input_path: &str,
    old: &str,
    new: &str,
) -> Result<()> {
    use std::collections::BTreeSet;
    use std::fs::File;
    use std::thread;

    let dex_entries = apk.dex()?;
    let class_names: Vec<String> = {
        let mut names = Vec::new();
        for (_dex_name, dex_bytes) in &dex_entries {
            let dex = apkscope_core::dex::Dex::parse(dex_bytes)
                .map_err(|e| Error::Other(format!("DEX parse error: {e}")))?;
            for c in 0..dex.class_count {
                let desc = dex.class_descriptor(c).map_err(|e| {
                    Error::Other(format!("Class descriptor error: {e}"))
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
        return Err(Error::Other("no classes found in APK".into()));
    }

    let old_bytes = decode_search_bytes(old);
    let mut candidate_classes: Vec<String> = Vec::new();
    for (_dex_name, dex_bytes) in &dex_entries {
        let dex = apkscope_core::dex::Dex::parse(dex_bytes)
            .map_err(|e| Error::Other(format!("DEX parse error: {e}")))?;
        for c in 0..dex.class_count {
            let class_data = dex.class_data(c).map_err(|e| {
                Error::Other(format!("Class data error: {e}"))
            })?;
            let desc = dex.class_descriptor(c).map_err(|e| {
                Error::Other(format!("Class descriptor error: {e}"))
            })?;
            let desc_str = apkscope_core::dex::descriptor(&desc);
            let java_name = desc_str
                .trim_start_matches('L')
                .trim_end_matches(';')
                .replace('/', ".");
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
        return Ok(());
    }

    eprintln!(
        "replace-text-global: {} class(es) contain target bytes — exporting smali",
        candidate_classes.len()
    );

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
                let input_path = input_path.to_string();
                let old = old.to_string();
                let new = new.to_string();
                thread::spawn(move || -> Result<Vec<(String, String)>> {
                    let file = File::open(&input_path)
                        .map_err(|e| Error::Io(e))?;
                    let mut apk = Apk::from_file(file)
                        .map_err(|e| Error::Other(format!("Failed to open APK: {e}")))?;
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
                Error::Other("thread panic during parallel export".into())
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
        return Ok(());
    }

    // Sequential inject (shared `Classes` state on the already-open `apk`).
    let classes = apk.classes()?;
    let mut seen = BTreeSet::new();
    for (class_name, smali_text) in &modified {
        if !seen.insert(class_name.clone()) {
            continue;
        }
        classes
            .set_text(smali_text)
            .map_err(|e| Error::Other(format!("Failed to set smali text for {class_name}: {e}")))?;
    }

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

/// Rebuild to a temp file, then restore signatures or rename.
/// `temp_sig_dir` is an auto-extracted temp signature directory to clean up after use.
fn write_output(
    apk: &mut Apk,
    input: &str,
    output: &str,
    sig_dir: Option<&str>,
    temp_sig_dir: Option<PathBuf>,
    no_sign: bool,
) -> Result<()> {
    let _ = no_sign; // sig_dir is already None when no_sign
    let temp_output = format!("{output}.tmp");
    {
        let mut out_file = fs::File::create(&temp_output).map_err(|e| Error::Io(e))?;
        apk.rebuild(&mut out_file).map_err(|e| Error::Rebuild(e.to_string()))?;
        out_file.flush().map_err(|e| Error::Io(e))?;
    }

    if let Some(dir) = sig_dir {
        signature::restore_signatures(&temp_output, dir, output)?;
        let _ = fs::remove_file(&temp_output);
        // Clean up auto-extracted temp signature directory
        if let Some(temp_dir) = temp_sig_dir {
            let _ = fs::remove_dir_all(&temp_dir);
        }
        println!("Patched (signatures restored).");
    } else {
        fs::rename(&temp_output, output).map_err(|e| Error::Io(e))?;
        println!("Patched (unsigned, no signatures).");
    }
    println!("Input: {}", input);
    println!("Output: {}", output);

    Ok(())
}
