//! `ApkToolKit decompile` — decompile an APK/JAR to a directory.
//!
//! Layout:
//!   <out>/smali/        ← classes from classes.dex
//!   <out>/smali2/       ← classes from classes2.dex
//!   <out>/smali3/       ← classes from classes3.dex
//!   ...
//!   <out>/original/     ← raw entries (classes*.dex, resources.arsc, META-INF, lib, assets…)
//!   <out>/AndroidManifest.xml   ← decoded manifest (binary XML → text)
//!   <out>/res/…         ← decoded resources (binary XML → text)
//!
//! DEX files are processed one-by-one (sequential across DEX files). Within each DEX, every
//! DEX is parsed exactly once (a single `Document` + `Reader`), and its classes are exported
//! in parallel with `std::thread::scope`.

use apkscope_core::smali::{document::Document, read::Reader, text};
use crate::apk::Apk;
use crate::error::Result;
use crate::signature;
use std::fs;
use std::path::PathBuf;

/// Name of the directory holding raw (undecoded) entries.
const ORIGINAL_DIR: &str = "original";

pub fn run(input: &str, output_dir: &str, no_smali: bool, force: bool) -> Result<()> {
    let out = PathBuf::from(output_dir);

    if out.exists() && !force {
        return Err(crate::error::Error::Other(format!(
            "output directory already exists: {output_dir} (use --force to overwrite)"
        )));
    }
    if out.exists() && force {
        let _ = fs::remove_dir_all(&out);
    }
    fs::create_dir_all(&out).map_err(|e| crate::error::Error::Io(e))?;

    // Single Apk handle, reused for everything (no per-class re-open, no per-class DEX re-parse).
    let mut apk = Apk::open(input)?;

    // Phase 1: read all DEX bytes once (load order: classes.dex, classes2.dex, …).
    let mut dex_entries = apk.dex()?; // Vec<(name, bytes)>, owned

    let mut smali_count = 0usize;
    let mut resource_count = 0usize;

    if !no_smali && !dex_entries.is_empty() {
        // Phase 2: process each DEX file one-by-one (sequential across DEX files).
        for dex_index in 0..dex_entries.len() {
            // Clone the name first, then take the bytes (avoids borrow conflict).
            let dex_name = dex_entries[dex_index].0.clone();
            let bytes = std::mem::take(&mut dex_entries[dex_index].1);

            let smali_dir = if dex_index == 0 {
                out.join("smali")
            } else {
                let num = dex_name
                    .trim_start_matches("classes")
                    .trim_end_matches(".dex")
                    .parse::<usize>()
                    .unwrap_or(dex_index + 1);
                out.join(format!("smali{num}"))
            };
            fs::create_dir_all(&smali_dir).map_err(|e| crate::error::Error::Io(e))?;

            let doc = Document::new(bytes).map_err(|e| {
                crate::error::Error::Other(format!("Failed to open DEX {dex_name}: {e}"))
            })?;
            let src = doc.source();
            let reader = Reader::new(src).map_err(|e| {
                crate::error::Error::Other(format!("Failed to read DEX {dex_name}: {e}"))
            })?;
            let class_count = reader.class_count();

            if class_count == 0 {
                // Still copy raw DEX to original/.
                if let Some(raw) = apk.read(&dex_name) {
                    write_raw_entry(&out, &dex_name, &raw)?;
                    resource_count += 1;
                }
                continue;
            }

            let num_threads = std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(1)
                .clamp(1, class_count);
            let chunk_size = (class_count + num_threads - 1) / num_threads;
            let chunks: Vec<Vec<usize>> = (0..class_count)
                .collect::<Vec<_>>()
                .chunks(chunk_size)
                .map(|c| c.to_vec())
                .collect();

            let raw_results: Vec<std::result::Result<Vec<(String, String)>, crate::error::Error>> =
                std::thread::scope(|s| {
                    let handles: Vec<_> = chunks
                        .into_iter()
                        .map(|chunk| {
                            // Non-move closure: borrows `reader` and `src` by reference.
                            // Safe inside `thread::scope` — all threads join before scope returns.
                            s.spawn(|| -> Result<Vec<(String, String)>> {
                                let mut out = Vec::with_capacity(chunk.len());
                                for i in chunk {
                                    let type_id =
                                        reader.class_name(src, i).map_err(|e| {
                                            crate::error::Error::Other(format!(
                                                "Class name error at {i}: {e}"
                                            ))
                                        })?;
                                    let desc_bytes = src.descriptor(type_id);
                                    let java_name = descriptor_to_java(desc_bytes);
                                    let class = reader.class(src, i).map_err(|e| {
                                        crate::error::Error::Other(format!(
                                            "Class read error at {i}: {e}"
                                        ))
                                    })?;
                                    let smali = text::print(src, &class);
                                    out.push((java_name, smali));
                                }
                                Ok(out)
                            })
                        })
                        .collect();
                    let mut raw_results: Vec<std::result::Result<Vec<(String, String)>, crate::error::Error>> =
                        Vec::with_capacity(handles.len());
                    for h in handles {
                        raw_results.push(h.join().unwrap());
                    }
                    raw_results
                });

            // Check for errors from any thread, then write smali files.
            let mut had_error = None;
            for r in raw_results {
                match r {
                    Ok(classes) => {
                        for (java_name, smali) in classes {
                            let rel_path = java_name.replace('.', "/");
                            let Some(smali_path) = crate::fsutil::safe_join_or_warn("decompile", &smali_dir, &format!("{rel_path}.smali")) else {
                                continue;
                            };
                            if let Some(parent) = smali_path.parent() {
                                fs::create_dir_all(parent)
                                    .map_err(|e| crate::error::Error::Io(e))?;
                            }
                            fs::write(&smali_path, smali)
                                .map_err(|e| crate::error::Error::Io(e))?;
                            smali_count += 1;
                        }
                    }
                    Err(e) => {
                        if had_error.is_none() {
                            had_error = Some(e);
                        }
                    }
                }
            }
            if let Some(e) = had_error {
                return Err(e);
            }

            // Raw DEX copy under original/ (bytes were taken above; re-read from APK).
            if let Some(raw) = apk.read(&dex_name) {
                write_raw_entry(&out, &dex_name, &raw)?;
                resource_count += 1;
            }
        }
    } else {
        // No smali: still copy raw DEXes to original/.
        for (dex_name, _) in &dex_entries {
            if let Some(raw) = apk.read(dex_name) {
                write_raw_entry(&out, dex_name, &raw)?;
                resource_count += 1;
            }
        }
    }

    // resources.arsc is filtered out of apk.files() by apkscope-core, so
    // extract it explicitly.
    if let Some(data) = apk.read("resources.arsc") {
        write_raw_entry(&out, "resources.arsc", &data)?;
        resource_count += 1;
    }

    // Phase 3: resources (decoded) + all other raw entries to original/.
    let file_names = apk.files()?;
    for name in &file_names {
        if name.ends_with(".dex") {
            continue; // handled above
        }
        if name == "resources.arsc" {
            if let Some(data) = apk.read(name) {
                write_raw_entry(&out, name, &data)?;
                resource_count += 1;
            }
            continue;
        }
        // Decoded resources: AndroidManifest.xml and res/* as text (binary XML → text).
        if name == "AndroidManifest.xml" || name.starts_with("res/") {
            let data = apk
                .file(name)
                .map_err(|e| crate::error::Error::Other(format!("Failed to read {name}: {e}")))?
                .ok_or_else(|| crate::error::Error::Other(format!("Entry not found: {name}")))?;
            let Some(dest) = crate::fsutil::safe_join_or_warn("decompile", &out, name) else {
                continue;
            };
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).map_err(|e| crate::error::Error::Io(e))?;
            }
            fs::write(&dest, &data).map_err(|e| crate::error::Error::Io(e))?;
            resource_count += 1;
            continue;
        }
        // Everything else: raw bytes under original/.
        if let Some(data) = apk.read(name) {
            write_raw_entry(&out, name, &data)?;
            resource_count += 1;
        }
    }

    // Auto-extract APK signatures (META-INF + v2/v3 signing block) to
    // original/signatures/ so recompile can restore them by default.
    let sig_dir = out.join(ORIGINAL_DIR).join("signatures");
    match signature::extract_signatures(input, &sig_dir) {
        Ok(extracted) => {
            if !extracted.is_empty() {
                resource_count += extracted.len();
            }
        }
        Err(e) => {
            eprintln!("decompile: warning — could not extract signatures: {e}");
        }
    }

    println!(
        "Decompiled {} -> {} ({} smali classes, {} resource/raw entries)",
        input,
        output_dir,
        smali_count,
        resource_count
    );

    Ok(())
}

/// Write a raw entry under `out/original/<name>`.
fn write_raw_entry(out: &PathBuf, name: &str, data: &[u8]) -> Result<()> {
    let original_dir = out.join(ORIGINAL_DIR);
    fs::create_dir_all(&original_dir).map_err(|e| crate::error::Error::Io(e))?;
    let Some(dest) = crate::fsutil::safe_join_or_warn("decompile", &original_dir, name) else {
        return Ok(());
    };
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| crate::error::Error::Io(e))?;
    }
    fs::write(&dest, data).map_err(|e| crate::error::Error::Io(e))?;
    Ok(())
}

/// Convert a DEX descriptor (`Lcom/foo/Bar;`) to a Java class name (`com.foo.Bar`).
fn descriptor_to_java(desc: &[u8]) -> String {
    let s = String::from_utf8_lossy(desc);
    s.trim_start_matches('L')
        .trim_end_matches(';')
        .replace('/', ".")
}
