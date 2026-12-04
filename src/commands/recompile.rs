//! `ApkToolKit recompile` — rebuild an APK/JAR from a decompiled directory.
//!
//! Reads the layout produced by `decompile`:
//!   <in>/smali/          → classes.dex
//!   <in>/smali2/         → classes2.dex
//!   ...
//!   <in>/AndroidManifest.xml   → decoded manifest
//!   <in>/res/…           → decoded resources (text XML)
//!   <in>/original/       → raw entries (classes*.dex, resources.arsc, META-INF, lib, assets…)

use crate::apk::Apk;
use crate::error::Result;
use crate::signature;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// A minimal, valid empty ZIP archive (just an End-Of-Central-Directory record).
/// Used as the base when building an APK from a decompiled directory.
fn empty_zip() -> Vec<u8> {
    let mut eocd = Vec::with_capacity(22);
    eocd.extend_from_slice(b"PK\x05\x06"); // signature
    eocd.extend_from_slice(&0u32.to_le_bytes()); // disk number
    eocd.extend_from_slice(&0u32.to_le_bytes()); // disk with central directory
    eocd.extend_from_slice(&0u16.to_le_bytes()); // entries on this disk
    eocd.extend_from_slice(&0u16.to_le_bytes()); // total entries
    eocd.extend_from_slice(&0u32.to_le_bytes()); // size of central directory
    eocd.extend_from_slice(&0u32.to_le_bytes()); // offset of central directory
    eocd.extend_from_slice(&0u16.to_le_bytes()); // comment length
    eocd
}

/// The DEX version bytes (035, 038, …) read from an original classes.dex.
fn dex_version_from_raw(raw: &[u8]) -> [u8; 3] {
    raw.get(4..7).and_then(|v| v.try_into().ok()).unwrap_or(*b"035")
}

pub fn run(
    input_dir: &str,
    output: &str,
    sig_dir: Option<&str>,
    no_sign: bool,
) -> Result<()> {
    let in_dir = PathBuf::from(input_dir);
    let original_dir = in_dir.join("original");

    // Resolve signature directory: explicit --sig-dir wins, otherwise
    // auto-detect original/signatures/ from the decompile output.
    // --no-sign skips signature restoration entirely (unsigned output).
    let auto_sig_dir = original_dir.join("signatures");
    let sig_dir: Option<String> = if no_sign {
        None
    } else if let Some(dir) = sig_dir {
        Some(dir.to_string())
    } else if auto_sig_dir.is_dir() {
        Some(auto_sig_dir.to_string_lossy().to_string())
    } else {
        None
    };
    let sig_dir_ref: Option<&str> = sig_dir.as_deref();

    // Start from an empty in-memory ZIP so every entry comes from the directory.
    let empty = empty_zip();
    let temp_zip = std::env::temp_dir().join(format!("apktoolkit_empty_{}.zip", std::process::id()));
    fs::write(&temp_zip, &empty).map_err(|e| crate::error::Error::Io(e))?;
    let mut apk = Apk::open(&temp_zip)
        .map_err(|e| crate::error::Error::Other(format!("Failed to create empty APK: {e}")))?;
    let _ = fs::remove_file(&temp_zip);

    // Phase 1: raw entries from original/ (classes*.dex, resources.arsc, META-INF, lib, assets…)
    // Walk recursively so directory entries (assets/, lib/, META-INF/, google/, kotlin/…)
    // are fully copied, not just top-level files.
    let mut dex_versions: Vec<(String, [u8; 3])> = Vec::new(); // (name, version) for smali-built DEXes

    if original_dir.is_dir() {
        copy_dir_recursive(&original_dir, &original_dir, &mut apk, &mut dex_versions)?;
    }

    // Phase 2: smali directories → reassemble into DEX files (smali/, smali2/, …)
    let mut smali_dirs: Vec<(PathBuf, String)> = Vec::new();
    if in_dir.is_dir() {
        for entry in fs::read_dir(&in_dir).map_err(|e| crate::error::Error::Io(e))? {
            let entry = entry.map_err(|e| crate::error::Error::Io(e))?;
            let path = entry.path();
            if path.is_dir() {
                let dir_name = path.file_name().unwrap().to_string_lossy().to_string();
                if dir_name == "smali" {
                    smali_dirs.push((path, "classes.dex".to_string()));
                } else if let Some(rest) = dir_name.strip_prefix("smali") {
                    if !rest.is_empty() && rest.chars().all(char::is_numeric) {
                        let num: u32 = rest.parse().unwrap_or(2);
                        smali_dirs.push((path, format!("classes{num}.dex")));
                    }
                }
            }
        }
    }
    // Sort so classes.dex comes first, then classes2.dex, classes3.dex, …
    smali_dirs.sort_by_key(|(_, name)| name.clone());

    for (smali_dir, dex_name) in &smali_dirs {
        // Collect .smali files recursively.
        let mut smali_files: Vec<(PathBuf, String)> = Vec::new();
        collect_smali(smali_dir, smali_dir, &mut smali_files)?;
        smali_files.sort_by(|a, b| a.1.cmp(&b.1));

        if smali_files.is_empty() {
            continue;
        }

        // Determine DEX version from the original raw DEX if present, else 035.
        let version = dex_versions
            .iter()
            .find(|(name, _)| name == dex_name)
            .map(|(_, v)| *v)
            .unwrap_or(*b"035");

        let sources: Vec<&str> = smali_files
            .iter()
            .map(|(_, text)| text.as_str())
            .collect();

        let dex_bytes = crate::smali::assemble(&sources, version)
            .map_err(|e| crate::error::Error::Other(format!("Failed to assemble {dex_name}: {e}")))?;

        apk.put_entry(dex_name, dex_bytes)
            .map_err(|e| crate::error::Error::Other(format!("Failed to put entry {dex_name}: {e}")))?;
    }

    // Phase 3: decoded resources (AndroidManifest.xml, res/*).
    // These go through `apk.put` which compiles text XML back to binary XML.
    let mut resource_paths: Vec<PathBuf> = Vec::new();
    collect_resource_files(&in_dir, &in_dir, &mut resource_paths)?;

    // Sort: AndroidManifest.xml first, then values/public.xml, then values files, then rest.
    resource_paths.sort_by(|a, b| {
        let pa = a.to_string_lossy();
        let pb = b.to_string_lossy();
        let oa = pa == "AndroidManifest.xml" || pa.contains("values/public.xml") || pa.contains("/values/");
        let ob = pb == "AndroidManifest.xml" || pb.contains("values/public.xml") || pb.contains("/values/");
        ob.cmp(&oa)
    });

    for path in resource_paths {
        let rel = path
            .strip_prefix(&in_dir)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        if rel == "original" || rel.starts_with("original/") {
            continue; // handled in phase 1
        }
        if rel.starts_with("smali") {
            continue; // handled in phase 2
        }
        let data = fs::read(&path).map_err(|e| crate::error::Error::Io(e))?;
        apk.put(&rel, data)
            .map_err(|e| crate::error::Error::Other(format!("Failed to put resource {rel}: {e}")))?;
    }

    let _edits = apk.edits()?;

    let temp_output = format!("{output}.tmp");
    {
        let mut out_file = fs::File::create(&temp_output).map_err(|e| crate::error::Error::Io(e))?;
        apk.rebuild(&mut out_file).map_err(|e| crate::error::Error::Rebuild(e.to_string()))?;
        out_file.flush().map_err(|e| crate::error::Error::Io(e))?;
    }

    if let Some(dir) = sig_dir_ref {
        signature::restore_signatures(&temp_output, dir, output)?;
        let _ = fs::remove_file(&temp_output);
        println!("Recompiled (signatures restored).");
    } else {
        fs::rename(&temp_output, output).map_err(|e| crate::error::Error::Io(e))?;
        println!("Recompiled (unsigned, no signatures).");
    }
    println!("Input: {}", input_dir);
    println!("Output: {}", output);

    Ok(())
}

/// Recursively collect .smali files, storing (path, file_text).
fn collect_smali(
    dir: &Path,
    base: &Path,
    out: &mut Vec<(PathBuf, String)>,
) -> Result<()> {
    for entry in fs::read_dir(dir).map_err(|e| crate::error::Error::Io(e))? {
        let entry = entry.map_err(|e| crate::error::Error::Io(e))?;
        let path = entry.path();
        if path.is_dir() {
            collect_smali(&path, base, out)?;
        } else if path.extension().and_then(|e| e.to_str()) == Some("smali") {
            let text = fs::read_to_string(&path).map_err(|e| crate::error::Error::Io(e))?;
            let rel = path
                .strip_prefix(base)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            out.push((path, text));
            // Store the class name derived from path for deterministic ordering.
            let _ = rel;
        }
    }
    Ok(())
}

/// Collect resource files (AndroidManifest.xml and everything under res/).
/// `root` is the decompile output directory; all paths are made relative to it.
fn collect_resource_files(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(dir).map_err(|e| crate::error::Error::Io(e))? {
        let entry = entry.map_err(|e| crate::error::Error::Io(e))?;
        let path = entry.path();
        if path.is_dir() {
            let dir_name = path.file_name().unwrap().to_string_lossy().to_string();
            if dir_name == "original" || dir_name.starts_with("smali") {
                continue;
            }
            collect_resource_files(root, &path, out)?;
        } else if path.is_file() {
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            if rel == "AndroidManifest.xml" || rel.starts_with("res/") {
                out.push(path);
            }
        }
    }
    Ok(())
}

/// Recursively copy every file under `dir` into `apk`, using its path relative
/// to `base` as the entry name. Handles subdirectories (assets/, lib/, META-INF/…).
fn copy_dir_recursive(
    dir: &Path,
    base: &Path,
    apk: &mut Apk,
    dex_versions: &mut Vec<(String, [u8; 3])>,
) -> Result<()> {
    for entry in fs::read_dir(dir).map_err(|e| crate::error::Error::Io(e))? {
        let entry = entry.map_err(|e| crate::error::Error::Io(e))?;
        let path = entry.path();

        if path.is_dir() {
            // Skip the signatures subdirectory — it's handled separately by
            // restore_signatures(), not copied as APK entries.
            if path.file_name().unwrap_or_default() == "signatures" {
                continue;
            }
            copy_dir_recursive(&path, base, apk, dex_versions)?;
            continue;
        }

        let name = path
            .strip_prefix(base)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let data = fs::read(&path).map_err(|e| crate::error::Error::Io(e))?;

        if name.starts_with("classes") && name.ends_with(".dex") {
            dex_versions.push((name.clone(), dex_version_from_raw(&data)));
        }
        apk.put_entry(&name, data)
            .map_err(|e| crate::error::Error::Other(format!("Failed to put entry {name}: {e}")))?;
    }
    Ok(())
}
