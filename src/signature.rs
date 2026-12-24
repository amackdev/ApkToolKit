//! Signature handling: META-INF extract/restore and APK signing block v2/v3.

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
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
            let Some(out_path) = crate::fsutil::safe_join_or_warn("extract-sig", output_dir.as_ref(), name.trim_start_matches("META-INF/")) else {
                continue;
            };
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

    let mut file = File::open(source_apk).map_err(|e| crate::error::Error::Io(e))?;
    let mut apk = apkscope_core::apk::Apk::new(&mut file)
        .map_err(|e| crate::error::Error::Other(format!("Failed to open APK: {e}")))?;

    for (rel_name, data) in &sig_files {
        if rel_name == SIGNING_BLOCK_FILE {
            continue;
        }
        let entry_name = format!("META-INF/{rel_name}");
        apk.put_entry(&entry_name, data.clone())
            .map_err(|e| crate::error::Error::Other(format!("Failed to put entry {entry_name}: {e}")))?;
    }

    // The rebuilt APK goes to a file of its own, never to `source_apk` or a path the caller also uses: on Windows an open file
    // cannot be deleted, and writing where we are still reading corrupts the input.
    let temp_output = sibling_temp(output_path, "restore");
    let cleanup = TempFile(temp_output.clone());
    {
        let mut out_file = File::create(&temp_output).map_err(crate::error::Error::Io)?;
        apk.rebuild(&mut out_file).map_err(|e| crate::error::Error::Rebuild(e.to_string()))?;
        out_file.flush().map_err(crate::error::Error::Io)?;
    }
    drop(apk);
    drop(file);

    // Restore the APK signing block (v2/v3) if present.
    let block_path = sig_dir.join(SIGNING_BLOCK_FILE);
    if block_path.exists() {
        let block = fs::read(&block_path).map_err(crate::error::Error::Io)?;
        insert_signing_block(&temp_output, &block, output_path)?;
    } else {
        fs::rename(&temp_output, output_path).map_err(crate::error::Error::Io)?;
        std::mem::forget(cleanup);
    }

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
        let kind = entry.file_type().map_err(|e| crate::error::Error::Io(e))?;

        if kind.is_symlink() {
            continue; // a link to a parent directory would recurse forever, a link to a file could pull in unrelated data
        }
        if kind.is_dir() {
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

/// The end-of-central-directory record of a ZIP file, as far as signing needs it.
struct Eocd {
    /// Where the record starts in the file.
    at: u64,
    /// Offset of the central directory (where the signing block, if any, ends).
    cd_offset: u32,
}

const EOCD_LEN: usize = 22;
const EOCD_SIG: [u8; 4] = *b"PK\x05\x06";
const SIG_BLOCK_MAGIC: &[u8; 16] = b"APK Sig Block 42";
/// The ZIP comment is at most 64 KiB, so the record starts within this many bytes of the end.
const EOCD_SEARCH: u64 = EOCD_LEN as u64 + 0xFFFF;

/// Find the end-of-central-directory record by reading only the tail of the file. A candidate counts only if the comment length it
/// declares reaches exactly to the end of the file, so `PK\5\6` inside a comment or inside stored data is not mistaken for it.
fn find_eocd<R: Read + Seek>(r: &mut R) -> std::io::Result<Option<Eocd>> {
    let len = r.seek(SeekFrom::End(0))?;
    let start = len.saturating_sub(EOCD_SEARCH);
    r.seek(SeekFrom::Start(start))?;
    let mut tail = Vec::with_capacity((len - start) as usize);
    r.take(len - start).read_to_end(&mut tail)?;
    let mut i = tail.len().saturating_sub(EOCD_LEN);
    loop {
        if tail.len() >= EOCD_LEN && tail[i..i + 4] == EOCD_SIG {
            let comment = u16::from_le_bytes([tail[i + 20], tail[i + 21]]) as usize;
            if i + EOCD_LEN + comment == tail.len() {
                let cd_offset = u32::from_le_bytes([tail[i + 16], tail[i + 17], tail[i + 18], tail[i + 19]]);
                return Ok(Some(Eocd { at: start + i as u64, cd_offset }));
            }
        }
        if i == 0 {
            return Ok(None);
        }
        i -= 1;
    }
}

/// Where the APK signing block is: `(start offset, length including its size prefix and magic)`, or `None` if the APK has none or
/// the block is not well formed (its two size fields must agree and it must lie before the central directory).
fn locate_signing_block<R: Read + Seek>(r: &mut R, eocd: &Eocd) -> std::io::Result<Option<(u64, u64)>> {
    let cd = u64::from(eocd.cd_offset);
    if cd < 32 {
        return Ok(None);
    }
    let mut footer = [0u8; 24];
    r.seek(SeekFrom::Start(cd - 24))?;
    r.read_exact(&mut footer)?;
    if &footer[8..24] != SIG_BLOCK_MAGIC {
        return Ok(None);
    }
    let size = u64::from_le_bytes(footer[0..8].try_into().expect("8 bytes"));
    // size counts the id/value pairs, the second size field and the magic, but not the first size field
    let Some(start) = cd.checked_sub(size).and_then(|v| v.checked_sub(8)) else {
        return Ok(None);
    };
    if size < 24 {
        return Ok(None);
    }
    let mut head = [0u8; 8];
    r.seek(SeekFrom::Start(start))?;
    r.read_exact(&mut head)?;
    if u64::from_le_bytes(head) != size {
        return Ok(None);
    }
    Ok(Some((start, cd - start)))
}

/// Read the raw APK signing block bytes (including size prefix and magic) if present.
fn read_signing_block_bytes(apk_path: &Path) -> Option<Vec<u8>> {
    let mut file = File::open(apk_path).ok()?;
    let eocd = find_eocd(&mut file).ok()??;
    let (start, len) = locate_signing_block(&mut file, &eocd).ok()??;
    let mut block = vec![0u8; usize::try_from(len).ok()?];
    file.seek(SeekFrom::Start(start)).ok()?;
    file.read_exact(&mut block).ok()?;
    Some(block)
}

/// IDs of the signature schemes inside an APK signing block: `(v2, v3)`. `block` is the whole block as stored.
fn signature_schemes(block: &[u8]) -> (bool, bool) {
    const V2: u32 = 0x7109871a;
    const V3: u32 = 0xf05368c0;
    const V3_1: u32 = 0x1b93ad61;
    let (mut v2, mut v3) = (false, false);
    // pairs sit between the leading size field (8 bytes) and the trailing size field and magic (24 bytes)
    let Some(pairs_end) = block.len().checked_sub(24) else {
        return (false, false);
    };
    let mut at = 8usize;
    while at + 12 <= pairs_end {
        let len = u64::from_le_bytes(block[at..at + 8].try_into().expect("8 bytes"));
        let Ok(len) = usize::try_from(len) else { break };
        if len < 4 || at + 8 + len > pairs_end {
            break;
        }
        match u32::from_le_bytes(block[at + 8..at + 12].try_into().expect("4 bytes")) {
            V2 => v2 = true,
            V3 | V3_1 => v3 = true,
            _ => {}
        }
        at += 8 + len;
    }
    (v2, v3)
}

/// Insert a previously extracted APK signing block into an unsigned APK file, writing the result to `output_path` (replaced
/// atomically). A block already in `source_apk` is replaced. ZIP64 archives are refused rather than corrupted.
fn insert_signing_block(source_apk: &Path, block: &[u8], output_path: &Path) -> Result<()> {
    let mut src = File::open(source_apk).map_err(crate::error::Error::Io)?;
    let eocd = find_eocd(&mut src)
        .map_err(crate::error::Error::Io)?
        .ok_or_else(|| crate::error::Error::Other("no end of central directory".into()))?;
    if eocd.cd_offset == u32::MAX {
        return Err(crate::error::Error::Other("ZIP64 archives are not supported for signing block insertion".into()));
    }
    let cd = u64::from(eocd.cd_offset);
    // an existing block ends where the central directory starts; it is dropped
    let keep_until = locate_signing_block(&mut src, &eocd).map_err(crate::error::Error::Io)?.map_or(cd, |(start, _)| start);
    let new_cd = keep_until
        .checked_add(block.len() as u64)
        .filter(|v| *v <= u64::from(u32::MAX))
        .ok_or_else(|| crate::error::Error::Other("APK too large for a 32-bit central directory offset".into()))?;

    let tmp = sibling_temp(output_path, "sigblock");
    let _cleanup = TempFile(tmp.clone());
    {
        let mut out = File::create(&tmp).map_err(crate::error::Error::Io)?;
        src.seek(SeekFrom::Start(0)).map_err(crate::error::Error::Io)?;
        std::io::copy(&mut (&mut src).take(keep_until), &mut out).map_err(crate::error::Error::Io)?;
        out.write_all(block).map_err(crate::error::Error::Io)?;
        src.seek(SeekFrom::Start(cd)).map_err(crate::error::Error::Io)?;
        let eocd_rel = eocd.at - cd;
        std::io::copy(&mut (&mut src).take(eocd_rel), &mut out).map_err(crate::error::Error::Io)?;
        // the record itself, with the new central directory offset
        let mut record = Vec::new();
        src.read_to_end(&mut record).map_err(crate::error::Error::Io)?;
        if record.len() < EOCD_LEN {
            return Err(crate::error::Error::Other("truncated APK".into()));
        }
        record[16..20].copy_from_slice(&(new_cd as u32).to_le_bytes());
        out.write_all(&record).map_err(crate::error::Error::Io)?;
        out.flush().map_err(crate::error::Error::Io)?;
    }
    fs::rename(&tmp, output_path).map_err(crate::error::Error::Io)?;
    std::mem::forget(_cleanup);
    Ok(())
}

/// A path next to `target` for a temporary file, unique to this process and purpose.
pub(crate) fn sibling_temp(target: &Path, purpose: &str) -> std::path::PathBuf {
    let mut name = target.as_os_str().to_owned();
    name.push(format!(".{purpose}-{}.tmp", std::process::id()));
    std::path::PathBuf::from(name)
}

/// Removes its file when dropped, unless forgotten: temporary files must not outlive a failed command.
pub(crate) struct TempFile(pub(crate) std::path::PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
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

    // v2/v3 signatures live in the APK signing block, not in META-INF; the ids of its entries say which scheme signed it.
    if let Some(block) = read_signing_block_bytes(apk_path.as_ref()) {
        let (v2, v3) = signature_schemes(&block);
        info.has_v2 = v2;
        info.has_v3 = v3;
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
    lines.push(format!("v2/v3 signature: {}", info.has_v2 || info.has_v3));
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    const V2: u32 = 0x7109871a;
    const V3: u32 = 0xf05368c0;
    const PADDING: u32 = 0x42726577;

    /// A well-formed APK signing block holding the given (id, value) pairs.
    fn block(pairs: &[(u32, &[u8])]) -> Vec<u8> {
        let mut body = Vec::new();
        for (id, value) in pairs {
            body.extend_from_slice(&((4 + value.len()) as u64).to_le_bytes());
            body.extend_from_slice(&id.to_le_bytes());
            body.extend_from_slice(value);
        }
        let size = (body.len() + 8 + 16) as u64;
        let mut out = size.to_le_bytes().to_vec();
        out.extend_from_slice(&body);
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(SIG_BLOCK_MAGIC);
        out
    }

    /// A ZIP with the given entries and comment, no signing block.
    fn zip_bytes(entries: &[(&str, &[u8])], comment: &[u8]) -> Vec<u8> {
        let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let opts = zip::write::FileOptions::default().compression_method(zip::CompressionMethod::Stored);
        for (name, data) in entries {
            w.start_file(*name, opts).unwrap();
            w.write_all(data).unwrap();
        }
        w.set_comment(String::from_utf8_lossy(comment).into_owned());
        w.finish().unwrap().into_inner()
    }

    /// `zip` with `blk` spliced in before the central directory, the way apksigner does.
    fn signed(zip: &[u8], blk: &[u8]) -> Vec<u8> {
        let eocd = find_eocd(&mut Cursor::new(zip.to_vec())).unwrap().unwrap();
        let cd = eocd.cd_offset as usize;
        let mut out = zip[..cd].to_vec();
        out.extend_from_slice(blk);
        out.extend_from_slice(&zip[cd..]);
        let at = eocd.at as usize + blk.len();
        out[at + 16..at + 20].copy_from_slice(&((cd + blk.len()) as u32).to_le_bytes());
        out
    }

    fn write_tmp(dir: &Path, name: &str, data: &[u8]) -> std::path::PathBuf {
        let p = dir.join(name);
        fs::write(&p, data).unwrap();
        p
    }

    #[test]
    fn an_unsigned_apk_has_no_block() {
        let dir = tempfile::tempdir().unwrap();
        let p = write_tmp(dir.path(), "a.apk", &zip_bytes(&[("classes.dex", b"dex")], b""));
        assert!(!signing_block_present(&p));
        assert!(read_signing_block_bytes(&p).is_none());
    }

    #[test]
    fn a_block_is_found_and_returned_whole() {
        let dir = tempfile::tempdir().unwrap();
        let blk = block(&[(V2, b"v2 data"), (PADDING, &[0; 100])]);
        let p = write_tmp(dir.path(), "a.apk", &signed(&zip_bytes(&[("classes.dex", b"dex")], b""), &blk));
        assert!(signing_block_present(&p));
        assert_eq!(read_signing_block_bytes(&p).unwrap(), blk);
    }

    #[test]
    fn the_scheme_ids_decide_v2_and_v3() {
        assert_eq!(signature_schemes(&block(&[(V2, b"x")])), (true, false));
        assert_eq!(signature_schemes(&block(&[(V3, b"x")])), (false, true));
        assert_eq!(signature_schemes(&block(&[(V2, b"x"), (V3, b"y")])), (true, true));
        assert_eq!(signature_schemes(&block(&[(PADDING, &[0; 40])])), (false, false), "padding alone is not a signature");
        assert_eq!(signature_schemes(&block(&[])), (false, false));
        assert_eq!(signature_schemes(&[1, 2, 3]), (false, false));
    }

    #[test]
    fn inspect_reports_the_scheme_that_signed() {
        let dir = tempfile::tempdir().unwrap();
        let zip = zip_bytes(&[("classes.dex", b"dex"), ("META-INF/MANIFEST.MF", b"m")], b"");
        let v2_only = write_tmp(dir.path(), "v2.apk", &signed(&zip, &block(&[(V2, b"x")])));
        let info = inspect_meta_inf(&v2_only).unwrap();
        assert!(info.has_v2 && !info.has_v3 && info.has_v1);
        assert!(format_meta_inf_info(&info).contains("v2/v3 signature: true"));
        let none = write_tmp(dir.path(), "none.apk", &zip);
        let info = inspect_meta_inf(&none).unwrap();
        assert!(!info.has_v2 && !info.has_v3);
        assert!(format_meta_inf_info(&info).contains("v2/v3 signature: false"));
    }

    #[test]
    fn a_fake_record_inside_the_comment_is_not_mistaken_for_the_real_one() {
        // A comment holding a plausible end-of-central-directory record that declares a 40-byte comment of its own. It cannot be
        // the real record, because 40 bytes after it the file is already over. (One that declared no comment and ended exactly at
        // the end of the file would be indistinguishable, and Android, like this code, takes the record nearest the end.)
        let mut fake = EOCD_SIG.to_vec();
        fake.extend_from_slice(&[0; 16]);
        fake.extend_from_slice(&40u16.to_le_bytes());
        let zip = zip_bytes(&[("a", b"data")], &fake);
        let blk = block(&[(V2, b"x")]);
        let signed = signed(&zip, &blk);
        let eocd = find_eocd(&mut Cursor::new(signed.clone())).unwrap().unwrap();
        // the real record is 22 + comment bytes from the end, not the fake
        assert_eq!(eocd.at as usize, signed.len() - EOCD_LEN - fake.len());
        assert!(locate_signing_block(&mut Cursor::new(signed), &eocd).unwrap().is_some());
    }

    #[test]
    fn a_block_with_disagreeing_sizes_is_rejected() {
        let mut blk = block(&[(V2, b"x")]);
        blk[0] ^= 1; // the leading size no longer matches the trailing one
        let dir = tempfile::tempdir().unwrap();
        let p = write_tmp(dir.path(), "a.apk", &signed(&zip_bytes(&[("a", b"data")], b""), &blk));
        assert!(!signing_block_present(&p));
    }

    #[test]
    fn a_size_larger_than_the_file_does_not_underflow() {
        let mut blk = block(&[(V2, b"x")]);
        let huge = u64::MAX - 3;
        let n = blk.len();
        blk[n - 24..n - 16].copy_from_slice(&huge.to_le_bytes());
        let dir = tempfile::tempdir().unwrap();
        let p = write_tmp(dir.path(), "a.apk", &signed(&zip_bytes(&[("a", b"data")], b""), &blk));
        assert!(!signing_block_present(&p)); // must not panic on the subtraction
    }

    #[test]
    fn garbage_and_truncated_files_never_panic() {
        let dir = tempfile::tempdir().unwrap();
        let real = signed(&zip_bytes(&[("classes.dex", b"dex")], b"hello"), &block(&[(V2, b"x"), (V3, b"y")]));
        for len in 0..real.len() {
            let p = write_tmp(dir.path(), "t.apk", &real[..len]);
            let _ = signing_block_present(&p);
            let _ = inspect_meta_inf(&p);
            let _ = list_meta_inf_entries(&p);
        }
        let mut seed = 0x1234_5678_9abc_def0u64;
        for round in 0..300 {
            let mut data = real.clone();
            for _ in 0..1 + round % 8 {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                let i = (seed % data.len() as u64) as usize;
                data[i] ^= (seed >> 32) as u8 | 1;
            }
            let p = write_tmp(dir.path(), "g.apk", &data);
            let _ = signing_block_present(&p);
            let _ = inspect_meta_inf(&p);
        }
        for junk in [&b""[..], b"PK", b"PK\x05\x06", &[0u8; 22], &[0xffu8; 500]] {
            let p = write_tmp(dir.path(), "j.apk", junk);
            let _ = signing_block_present(&p);
        }
    }

    #[test]
    fn inserting_a_block_keeps_the_archive_readable_and_moves_the_directory() {
        let dir = tempfile::tempdir().unwrap();
        let src = write_tmp(dir.path(), "src.apk", &zip_bytes(&[("classes.dex", b"dex bytes"), ("res/a.txt", b"text")], b"cmt"));
        let out = dir.path().join("out.apk");
        let blk = block(&[(V2, b"signature")]);
        insert_signing_block(&src, &blk, &out).unwrap();
        assert_eq!(read_signing_block_bytes(&out).unwrap(), blk);
        let mut z = zip::ZipArchive::new(File::open(&out).unwrap()).unwrap();
        assert_eq!(z.len(), 2);
        let mut data = String::new();
        z.by_name("res/a.txt").unwrap().read_to_string(&mut data).unwrap();
        assert_eq!(data, "text");
        assert_eq!(z.comment(), b"cmt");
        assert!(fs::read_dir(dir.path()).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().contains(".tmp")), "no temporary file is left behind");
    }

    #[test]
    fn inserting_replaces_an_existing_block_instead_of_adding_a_second() {
        let dir = tempfile::tempdir().unwrap();
        let old = block(&[(V2, b"old signature, longer than the new one")]);
        let src = write_tmp(dir.path(), "src.apk", &signed(&zip_bytes(&[("a", b"data")], b""), &old));
        let out = dir.path().join("out.apk");
        let new = block(&[(V3, b"new")]);
        insert_signing_block(&src, &new, &out).unwrap();
        assert_eq!(read_signing_block_bytes(&out).unwrap(), new);
        let bytes = fs::read(&out).unwrap();
        assert_eq!(bytes.windows(16).filter(|w| w == SIG_BLOCK_MAGIC).count(), 1);
        assert_eq!(zip::ZipArchive::new(Cursor::new(bytes)).unwrap().len(), 1);
    }

    #[test]
    fn restoring_signatures_round_trips_and_leaves_no_temporary_files() {
        let dir = tempfile::tempdir().unwrap();
        let original = signed(&zip_bytes(&[("classes.dex", b"dex"), ("META-INF/CERT.RSA", b"rsa"), ("META-INF/CERT.SF", b"sf")], b""), &block(&[(V2, b"v2"), (V3, b"v3")]));
        let src = write_tmp(dir.path(), "orig.apk", &original);
        let sigs = dir.path().join("sigs");
        let extracted = extract_signatures(&src, &sigs).unwrap();
        assert!(extracted.iter().any(|e| e == "META-INF/CERT.RSA") && extracted.iter().any(|e| e.starts_with("APK signing block")));

        // an edited, unsigned build of the same APK
        let unsigned = write_tmp(dir.path(), "edited.apk", &zip_bytes(&[("classes.dex", b"changed dex")], b""));
        let out = dir.path().join("result.apk");
        restore_signatures(&unsigned, &sigs, &out).unwrap();

        let mut z = zip::ZipArchive::new(File::open(&out).unwrap()).unwrap();
        let mut rsa = String::new();
        z.by_name("META-INF/CERT.RSA").unwrap().read_to_string(&mut rsa).unwrap();
        assert_eq!(rsa, "rsa");
        assert_eq!(read_signing_block_bytes(&out).unwrap(), block(&[(V2, b"v2"), (V3, b"v3")]));
        let names: Vec<String> = fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        assert!(names.iter().all(|n| !n.ends_with(".tmp")), "temporary files left: {names:?}");
        assert!(unsigned.exists(), "the source APK is untouched");
    }

    #[test]
    fn restoring_to_the_path_the_caller_uses_for_its_own_temp_file_works() {
        // The commands rebuild into "<output>.tmp" and then restore signatures from it. The restore step must not use that same name.
        let dir = tempfile::tempdir().unwrap();
        let sigs = dir.path().join("sigs");
        fs::create_dir_all(sigs.join("")).unwrap();
        fs::write(sigs.join("CERT.RSA"), b"rsa").unwrap();
        let output = dir.path().join("final.apk");
        let caller_temp = dir.path().join("final.apk.tmp");
        fs::write(&caller_temp, zip_bytes(&[("classes.dex", b"dex")], b"")).unwrap();
        restore_signatures(&caller_temp, &sigs, &output).unwrap();
        let mut z = zip::ZipArchive::new(File::open(&output).unwrap()).unwrap();
        assert!(z.by_name("META-INF/CERT.RSA").is_ok() && z.by_name("classes.dex").is_ok());
        assert!(caller_temp.exists(), "the caller's file is still there for the caller to remove");
    }

    #[test]
    fn hostile_meta_inf_names_do_not_escape_the_output_directory() {
        let dir = tempfile::tempdir().unwrap();
        let apk = write_tmp(dir.path(), "evil.apk", &zip_bytes(&[("META-INF/../../outside.txt", b"x"), ("META-INF/ok.SF", b"sf")], b""));
        let out = dir.path().join("a").join("b").join("sigs");
        extract_signatures(&apk, &out).unwrap();
        assert!(out.join("ok.SF").exists());
        assert!(!dir.path().join("a").join("outside.txt").exists() && !dir.path().join("outside.txt").exists());
    }

    #[test]
    fn a_symlink_loop_in_the_signature_directory_is_not_followed() {
        #[cfg(unix)]
        {
            let dir = tempfile::tempdir().unwrap();
            let sigs = dir.path().join("sigs");
            fs::create_dir_all(&sigs).unwrap();
            fs::write(sigs.join("CERT.RSA"), b"rsa").unwrap();
            std::os::unix::fs::symlink(&sigs, sigs.join("loop")).unwrap();
            let mut files = Vec::new();
            collect_sig_files(&sigs, &sigs, &mut files).unwrap();
            assert_eq!(files.len(), 1);
        }
    }
}
