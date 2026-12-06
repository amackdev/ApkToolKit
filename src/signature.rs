//! Signature handling: META-INF extract/restore and APK signing block v2/v3.

use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

use crate::error::Result;

const SIGNING_BLOCK_FILE: &str = "signing-block.bin";

/// Extract all META-INF entries from an APK to a directory.
pub fn extract_signatures<P: AsRef<Path>, Q: AsRef<Path>>(
    apk_path: P,
    output_dir: Q,
) -> Result<Vec<String>> {
    let file = File::open(apk_path.as_ref()).map_err(|e| crate::error::Error::Io(e))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| crate::error::Error::Zip(e))?;

    fs::create_dir_all(output_dir.as_ref()).map_err(|e| crate::error::Error::Io(e))?;

    let mut extracted = Vec::new();
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| crate::error::Error::Zip(e))?;
        let name = entry.name().to_owned();

        if name.ends_with('/') {
            continue; // skip directory entries
        }

        if name.starts_with("META-INF/") {
            let out_path = output_dir.as_ref().join(name.trim_start_matches("META-INF/"));
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent).map_err(|e| crate::error::Error::Io(e))?;
            }

            let mut out_file = File::create(&out_path).map_err(|e| crate::error::Error::Io(e))?;
            std::io::copy(&mut entry, &mut out_file).map_err(|e| crate::error::Error::Io(e))?;

            extracted.push(name);
        }
    }

    // Also extract the APK signing block (v2/v3) if present.
    if let Some(block) = read_signing_block_bytes(apk_path.as_ref()) {
        let out_path = output_dir.as_ref().join(SIGNING_BLOCK_FILE);
        fs::write(&out_path, &block).map_err(|e| crate::error::Error::Io(e))?;
        extracted.push(format!("APK signing block ({SIGNING_BLOCK_FILE})"));
    }

    Ok(extracted)
}

/// Restore signature files from a directory into an APK file at `output_path`.
pub fn restore_signatures<P: AsRef<Path>, Q: AsRef<Path>, R: AsRef<Path>>(
    source_apk: P,
    sig_dir: Q,
    output_path: R,
) -> Result<()> {
    let source_apk = source_apk.as_ref();
    let sig_dir = sig_dir.as_ref();
    let output_path = output_path.as_ref();

    let mut sig_files: Vec<(String, Vec<u8>)> = Vec::new();
    collect_sig_files(sig_dir, sig_dir, &mut sig_files)?;

    // If the original APK had a v2/v3 signing block, skip ALL signature
    // restoration. After the APK is modified (DEX patched, etc.), both v1
    // (META-INF/CERT.* digests) and v2/v3 (content hash) signatures are
    // cryptographically invalid. An invalid v2/v3 block causes PackageManager
    // to fail with "Failed to collect certificates". Outputting unsigned is
    // strictly better — PackageManager handles unsigned APKs better than ones
    // with invalid signatures.
    let block_path = sig_dir.join(SIGNING_BLOCK_FILE);
    let had_v2v3 = block_path.exists();

    let mut file = File::open(source_apk).map_err(|e| crate::error::Error::Io(e))?;
    let mut apk = apkscope_core::apk::Apk::new(&mut file)
        .map_err(|e| crate::error::Error::Other(format!("Failed to open APK: {e}")))?;

    if had_v2v3 {
        // Strip all invalid v1 signature entries. After DEX modification,
        // META-INF/CERT.* digests no longer match. Keeping invalid v1
        // signatures alongside a missing v2/v3 block still causes
        // PackageManager to reject the APK.
        for name in [
            "META-INF/MANIFEST.MF",
            "META-INF/CERT.RSA",
            "META-INF/CERT.SF",
            "META-INF/CERT.DSA",
            "META-INF/CERT.EC",
        ] {
            let _ = apk.remove_entry(name);
        }
    } else {
        for (rel_name, data) in &sig_files {
            if rel_name == SIGNING_BLOCK_FILE {
                continue;
            }
            let entry_name = format!("META-INF/{rel_name}");
            apk.put_entry(&entry_name, data.clone())
                .map_err(|e| crate::error::Error::Other(format!("Failed to put entry {entry_name}: {e}")))?;
        }
    }

    let temp_output = format!("{}.tmp", output_path.display());
    let _ = fs::remove_file(&temp_output);
    {
        let mut out_file = File::create(&temp_output).map_err(|e| crate::error::Error::Io(e))?;
        let _bytes_written = apk.rebuild(&mut out_file).map_err(|e| {
            crate::error::Error::Rebuild(e.to_string())
        })?;
        out_file.flush().map_err(|e| crate::error::Error::Io(e))?;
    }

    // Do not re-insert the v2/v3 signing block — it's invalid after modification.
    fs::rename(&temp_output, output_path).map_err(|e| crate::error::Error::Io(e))?;

    Ok(())
}

/// Whether the APK carries an APK signing block (v2/v3).
pub fn signing_block_present<P: AsRef<Path>>(apk_path: P) -> bool {
    read_signing_block_bytes(apk_path.as_ref()).is_some()
}

/// Recursively collect signature files from a directory.
fn collect_sig_files(
    base_dir: &Path,
    dir: &Path,
    files: &mut Vec<(String, Vec<u8>)>,
) -> Result<()> {
    for entry in fs::read_dir(dir).map_err(|e| crate::error::Error::Io(e))? {
        let entry = entry.map_err(|e| crate::error::Error::Io(e))?;
        let path = entry.path();

        if path.is_dir() {
            collect_sig_files(base_dir, &path, files)?;
        } else {
            let rel = path
                .strip_prefix(base_dir)
                .map_err(|e| crate::error::Error::Path(e))?
                .to_string_lossy()
                .replace('\\', "/");
            let data = fs::read(&path).map_err(|e| crate::error::Error::Io(e))?;
            files.push((rel.to_string(), data));
        }
    }

    Ok(())
}

/// Read the raw APK signing block bytes (including size prefix and magic) if present.
fn read_signing_block_bytes(apk_path: &Path) -> Option<Vec<u8>> {
    let data = fs::read(apk_path).ok()?;
    let idx = data.windows(4).rposition(|w| w == b"PK\x05\x06")?;
    if idx + 22 > data.len() {
        return None;
    }
    let cd_offset = u32::from_le_bytes(data[idx + 16..idx + 20].try_into().ok()?) as usize;
    if cd_offset < 24 || cd_offset > data.len() {
        return None;
    }
    if &data[cd_offset - 16..cd_offset] != b"APK Sig Block 42" {
        return None;
    }
    let size = u64::from_le_bytes(data[cd_offset - 24..cd_offset - 16].try_into().ok()?) as usize;
    if size < 24 || size as u64 > cd_offset as u64 {
        return None;
    }
    let start = cd_offset - size - 8;
    if start > cd_offset {
        return None;
    }
    Some(data[start..cd_offset].to_vec())
}

/// Insert a previously extracted APK signing block into an unsigned APK file.
#[allow(dead_code)]
fn insert_signing_block(source_apk: &Path, block: &[u8], output_path: &Path) -> Result<()> {
    let data = fs::read(source_apk).map_err(|e| crate::error::Error::Io(e))?;
    let idx = data
        .windows(4)
        .rposition(|w| w == b"PK\x05\x06")
        .ok_or_else(|| crate::error::Error::Other("no end of central directory".into()))?;
    if idx + 20 > data.len() {
        return Err(crate::error::Error::Other("truncated APK".into()));
    }
    let cd_offset = u32::from_le_bytes(data[idx + 16..idx + 20].try_into().unwrap()) as usize;

    let mut out = Vec::with_capacity(data.len() + block.len());
    out.extend_from_slice(&data[..cd_offset]);
    out.extend_from_slice(block);
    out.extend_from_slice(&data[cd_offset..]);

    let new_idx = idx + block.len();
    let new_cd_offset = cd_offset + block.len();
    if new_idx + 20 > out.len() {
        return Err(crate::error::Error::Other("truncated APK after insert".into()));
    }
    out[new_idx + 16..new_idx + 20].copy_from_slice(&(new_cd_offset as u32).to_le_bytes());

    fs::write(output_path, &out).map_err(|e| crate::error::Error::Io(e))?;
    Ok(())
}

/// META-INF inspection result.
pub struct MetaInfInfo {
    pub exists: bool,
    pub entries: Vec<String>,
    pub has_v1: bool,
    pub has_v2: bool,
    pub has_v3: bool,
}

impl MetaInfInfo {
    pub fn new() -> Self {
        Self {
            exists: false,
            entries: Vec::new(),
            has_v1: false,
            has_v2: false,
            has_v3: false,
        }
    }
}

/// Inspect META-INF of an APK.
pub fn inspect_meta_inf<P: AsRef<Path>>(apk_path: P) -> Result<MetaInfInfo> {
    let entries = list_meta_inf_entries(&apk_path)?;
    let mut info = MetaInfInfo::new();
    info.exists = !entries.is_empty();
    info.entries = entries.clone();

    for entry in &entries {
        let upper = entry.to_uppercase();
        if upper.starts_with("META-INF/") {
            let rest = &upper[9..];
            if rest == "MANIFEST.MF" || rest.ends_with(".SF") || rest.ends_with(".RSA") {
                info.has_v1 = true;
            }
            if rest.ends_with(".RSA") || rest.ends_with(".DSA") || rest.ends_with(".EC") {
                info.has_v1 = true;
            }
        }
    }

    // v2/v3 signatures live in the APK signing block, not in META-INF.
    if signing_block_present(&apk_path) {
        info.has_v2 = true;
        info.has_v3 = true;
    }

    Ok(info)
}

/// Print human-readable META-INF info.
pub fn format_meta_inf_info(info: &MetaInfInfo) -> String {
    let mut lines = Vec::new();
    lines.push(format!("META-INF present: {}", info.exists));
    lines.push(format!("Entries: {}", info.entries.len()));
    for entry in &info.entries {
        lines.push(format!("  - {entry}"));
    }
    lines.push(format!("v1 (JAR) signature: {}", info.has_v1));
    lines.push(format!("v2/v3 signature: {}", info.has_v2));
    lines.join("\n")
}

/// List the original META-INF signature entries from an APK.
pub fn list_meta_inf_entries<P: AsRef<Path>>(apk_path: P) -> Result<Vec<String>> {
    let file = File::open(apk_path.as_ref()).map_err(|e| crate::error::Error::Io(e))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| crate::error::Error::Zip(e))?;

    let mut meta_inf = Vec::new();
    for i in 0..zip.len() {
        let entry = zip.by_index(i).map_err(|e| crate::error::Error::Zip(e))?;
        let name = entry.name().to_owned();
        if name.starts_with("META-INF/") {
            meta_inf.push(name);
        }
    }

    Ok(meta_inf)
}
