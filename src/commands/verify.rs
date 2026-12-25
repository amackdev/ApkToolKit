//! `ApkToolKit verify` — check that an APK is structurally sound after editing.
//!
//! Checks, per the problems edited APKs actually run into:
//! * every entry reads back with a correct CRC-32 (zip integrity);
//! * every `classes*.dex` has a valid header checksum and SHA-1, and if stored uncompressed, starts 4-byte aligned (a compressed
//!   DEX is reported but is not a failure: only `useEmbeddedDex` apps and system JARs need it stored);
//! * every stored native library is 4096-byte aligned (what zipalign -p produces; needed to map it straight from the APK);
//! * which signature schemes are present (v1 in META-INF, v2/v3 in the signing block).
//!
//! Exit status is non-zero when any check failed. `--json` prints the report as one JSON object.

use crate::error::{Error, Result};
use std::fs::File;
use std::io::Read;

/// One finding. `ok == false` is a failure of the named check.
pub struct Check {
    pub name: String,
    pub ok: bool,
    pub detail: String,
}

/// Run every check on `apk` and return the findings in a stable order.
pub fn verify_apk(apk: &str) -> Result<Vec<Check>> {
    let file = File::open(apk).map_err(Error::Io)?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| Error::Other(format!("not a readable ZIP/APK: {e}")))?;
    let mut checks = Vec::new();
    let mut add = |name: String, ok: bool, detail: String| checks.push(Check { name, ok, detail });

    let mut corrupt = Vec::new();
    for i in 0..zip.len() {
        let mut entry = match zip.by_index(i) {
            Ok(e) => e,
            Err(e) => {
                corrupt.push(format!("#{i}: {e}"));
                continue;
            }
        };
        let name = entry.name().to_string();
        let (method, start, is_dir) = (entry.compression(), entry.data_start(), entry.is_dir());
        // reading to the end makes the zip crate verify the CRC-32
        let mut data = Vec::new();
        if !is_dir {
            if let Err(e) = entry.read_to_end(&mut data) {
                corrupt.push(format!("{name}: {e}"));
                continue;
            }
        }
        if is_dex_name(&name) {
            let stored = method == zip::CompressionMethod::Stored;
            let hdr = dex_header_problem(&data);
            add(format!("dex header {name}"), hdr.is_none(), hdr.unwrap_or_else(|| "checksum and SHA-1 valid".into()));
            if stored {
                // a stored DEX is mapped straight from the file, so it must start on a 4-byte boundary
                add(format!("dex aligned {name}"), start % 4 == 0, format!("stored at offset {start} (mod 4 = {})", start % 4));
            } else {
                // not an error: ordinary apps install with compressed DEX. It matters only for useEmbeddedDex and system JARs.
                add(format!("dex storage {name}"), true, "compressed (fine unless the app sets useEmbeddedDex or is a system JAR)".into());
            }
        } else if name.starts_with("lib/") && name.ends_with(".so") && method == zip::CompressionMethod::Stored {
            add(format!("so aligned {name}"), start % 4096 == 0, format!("data at offset {start} (mod 4096 = {})", start % 4096));
        }
    }
    let n = zip.len();
    checks.insert(0, Check { name: "zip integrity".into(), ok: corrupt.is_empty(), detail: if corrupt.is_empty() { format!("{n} entries, all CRCs correct") } else { corrupt.join("; ") } });

    let info = crate::signature::inspect_meta_inf(apk)?;
    let mut schemes = Vec::new();
    if info.has_v1 { schemes.push("v1"); }
    if info.has_v2 { schemes.push("v2"); }
    if info.has_v3 { schemes.push("v3"); }
    // an unsigned APK is not a failure of structure: reported as information, ok stays true
    checks.push(Check {
        name: "signature schemes".into(),
        ok: true,
        detail: if schemes.is_empty() { "none (unsigned)".into() } else { schemes.join(", ") },
    });
    // the cryptographic check of the signatures that are there: digests of the content against what was signed
    if info.has_v1 || info.has_v2 || info.has_v3 {
        match apkscope_core::apksign::verify(apk) {
            Ok(lines) => checks.push(Check { name: "signature verification".into(), ok: !lines.iter().any(|l| l.contains("FAILED")), detail: lines.join("; ") }),
            Err(e) => checks.push(Check { name: "signature verification".into(), ok: false, detail: crate::output::error_chain(&e) }),
        }
    }
    Ok(checks)
}

fn is_dex_name(name: &str) -> bool {
    !name.contains('/') && name.starts_with("classes") && name.ends_with(".dex")
}

/// `None` if the DEX header checksum and SHA-1 match the file, otherwise what is wrong.
fn dex_header_problem(dex: &[u8]) -> Option<String> {
    if !crate::dexfix::is_dex(dex) {
        return Some("not a DEX file (bad magic, short, or file_size field mismatch)".into());
    }
    let mut fixed = dex.to_vec();
    crate::dexfix::fix_header(&mut fixed);
    match (fixed[8..12] == dex[8..12], fixed[12..32] == dex[12..32]) {
        (true, true) => None,
        (false, true) => Some("Adler-32 checksum wrong".into()),
        (true, false) => Some("SHA-1 signature wrong".into()),
        (false, false) => Some("checksum and SHA-1 wrong".into()),
    }
}

/// JSON string escaping for the report (no serde needed for a flat structure).
fn json_str(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub fn render(apk: &str, checks: &[Check], json: bool) -> String {
    let failed = checks.iter().filter(|c| !c.ok).count();
    if json {
        let items: Vec<String> = checks
            .iter()
            .map(|c| format!("{{\"check\":{},\"ok\":{},\"detail\":{}}}", json_str(&c.name), c.ok, json_str(&c.detail)))
            .collect();
        return format!("{{\"apk\":{},\"ok\":{},\"failed\":{},\"checks\":[{}]}}", json_str(apk), failed == 0, failed, items.join(","));
    }
    let mut out = String::new();
    for c in checks {
        out.push_str(&format!("[{}] {}: {}\n", if c.ok { " ok " } else { "FAIL" }, c.name, c.detail));
    }
    out.push_str(&if failed == 0 { "OK: no problems found.\n".to_string() } else { format!("{failed} check(s) failed.\n") });
    out
}

pub fn run(apk: &str, json: bool) -> Result<()> {
    let checks = verify_apk(apk)?;
    print!("{}", render(apk, &checks, json));
    if checks.iter().any(|c| !c.ok) {
        // the report is already printed; a bare error keeps the non-zero exit status
        return Err(Error::Other("verification failed".into()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_strings_are_escaped() {
        assert_eq!(json_str("a\"b\\c\nd\u{1}"), "\"a\\\"b\\\\c\\nd\\u0001\"");
    }

    #[test]
    fn report_json_is_well_formed() {
        let checks = vec![
            Check { name: "x \"q\"".into(), ok: true, detail: "fine".into() },
            Check { name: "y".into(), ok: false, detail: "bad".into() },
        ];
        let out = render("a.apk", &checks, true);
        assert_eq!(out, "{\"apk\":\"a.apk\",\"ok\":false,\"failed\":1,\"checks\":[{\"check\":\"x \\\"q\\\"\",\"ok\":true,\"detail\":\"fine\"},{\"check\":\"y\",\"ok\":false,\"detail\":\"bad\"}]}");
    }

    #[test]
    fn dex_problems_are_named() {
        assert!(dex_header_problem(b"junk").unwrap().contains("not a DEX"));
    }

    #[test]
    fn a_non_zip_is_an_error_not_a_panic() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x.apk");
        std::fs::write(&p, b"not a zip").unwrap();
        assert!(verify_apk(p.to_str().unwrap()).is_err());
    }
}
