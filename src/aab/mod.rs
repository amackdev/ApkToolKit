//! Android App Bundle (`.aab`) to APK: a module of the bundle, converted from the proto formats to what Android installs.
//!
//! A bundle module holds `manifest/AndroidManifest.xml` and every compiled XML in *protobuf* form, and `resources.pb` instead of
//! `resources.arsc`. This module converts those and lays the module out the way an APK is: `dex/` to the root, `root/` to the
//! root, `assets/`, `lib/` and `res/` as they are.

pub mod items;
pub mod proto;
pub mod tableconv;
pub mod xmlconv;

use crate::error::{Error, Result};
use crate::fsutil::{sibling_temp, TempFile};
use std::collections::BTreeSet;
use std::io::{Read, Write};

const MAX_ENTRY: u64 = 2 << 30;
const MAX_TOTAL: u64 = 8 << 30;

/// What a conversion did.
#[derive(Debug, Default)]
pub struct Report {
    pub module: String,
    pub files: usize,
    pub xml_converted: usize,
    pub dex: usize,
    pub warnings: Vec<String>,
}

/// The modules of a bundle: the directories holding `manifest/AndroidManifest.xml`.
pub fn modules(names: &[String]) -> Vec<String> {
    let set: BTreeSet<String> = names.iter().filter_map(|n| n.strip_suffix("/manifest/AndroidManifest.xml")).filter(|m| !m.contains('/')).map(str::to_owned).collect();
    set.into_iter().collect()
}

/// A name from inside the archive is acceptable as an APK entry name: relative, no `..`, no NUL.
fn safe_name(n: &str) -> bool {
    !n.is_empty() && !n.starts_with('/') && !n.contains('\\') && !n.contains('\0') && !n.split('/').any(|p| p == "..")
}

/// The path inside the APK of a bundle entry `rest` (the part after `<module>/`), or `None` for bundle-only files.
fn apk_path(rest: &str) -> Option<String> {
    if rest == "manifest/AndroidManifest.xml" {
        return Some("AndroidManifest.xml".into());
    }
    if rest == "resources.pb" {
        return Some("resources.arsc".into());
    }
    if let Some(r) = rest.strip_prefix("dex/") {
        return (r.ends_with(".dex") && !r.contains('/')).then(|| r.to_owned());
    }
    if let Some(r) = rest.strip_prefix("root/") {
        return Some(r.to_owned());
    }
    (rest.starts_with("res/") || rest.starts_with("assets/") || rest.starts_with("lib/")).then(|| rest.to_owned())
}

/// Convert `module` of the bundle `input` into an APK at `output` (unsigned).
pub fn convert_module(input: &str, module: &str, output: &str) -> Result<Report> {
    let file = std::fs::File::open(input).map_err(Error::Io)?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| Error::Other(format!("{input}: not a bundle: {e}")))?;
    let names: Vec<String> = zip.file_names().map(str::to_owned).collect();
    let available = modules(&names);
    if !available.iter().any(|m| m == module) {
        return Err(Error::Other(format!("{input}: no module {module:?}; the bundle has: {}", if available.is_empty() { "none (is it an .aab?)".into() } else { available.join(", ") })));
    }
    let prefix = format!("{module}/");
    let mut report = Report { module: module.to_owned(), ..Default::default() };

    let read = |zip: &mut zip::ZipArchive<std::fs::File>, name: &str| -> Result<Vec<u8>> {
        let mut e = zip.by_name(name).map_err(|e| Error::Other(format!("{name}: {e}")))?;
        if e.size() > MAX_ENTRY {
            return Err(Error::Other(format!("{name}: {} bytes is over the limit", e.size())));
        }
        let mut v = Vec::new();
        (&mut e).take(MAX_ENTRY + 1).read_to_end(&mut v).map_err(Error::Io)?;
        if v.len() as u64 > MAX_ENTRY {
            return Err(Error::Other(format!("{name}: larger than it says")));
        }
        Ok(v)
    };

    let mut proto_xml = std::collections::HashSet::new();
    let mut arsc = None;
    if names.iter().any(|n| *n == format!("{prefix}resources.pb")) {
        let c = tableconv::convert_table(&read(&mut zip, &format!("{prefix}resources.pb"))?)?;
        proto_xml = c.proto_xml_files;
        arsc = Some(c.arsc);
    }

    let tmp = sibling_temp(std::path::Path::new(output), "aab");
    let _guard = TempFile(tmp.clone());
    let mut out = zip::ZipWriter::new(std::fs::File::create(&tmp).map_err(Error::Io)?);
    let mut seen = BTreeSet::new();
    let mut total = 0u64;
    let mut put = |out: &mut zip::ZipWriter<std::fs::File>, name: &str, data: &[u8]| -> Result<()> {
        total += data.len() as u64;
        if total > MAX_TOTAL {
            return Err(Error::Other("the converted APK would be over the size limit".into()));
        }
        let stored = name.ends_with(".dex") || name.ends_with(".so") || name == "resources.arsc";
        let method = if stored { zip::CompressionMethod::Stored } else { zip::CompressionMethod::Deflated };
        out.start_file(name, zip::write::FileOptions::default().compression_method(method)).map_err(|e| Error::Other(format!("{name}: {e}")))?;
        out.write_all(data).map_err(Error::Io)
    };

    for name in &names {
        let Some(rest) = name.strip_prefix(&prefix) else { continue };
        if name.ends_with('/') {
            continue;
        }
        let Some(target) = apk_path(rest) else { continue };
        if !safe_name(&target) {
            report.warnings.push(format!("skipped entry with an unsafe name: {name:?}"));
            continue;
        }
        if !seen.insert(target.clone()) {
            report.warnings.push(format!("{target}: more than one entry, the first is used"));
            continue;
        }
        let data = if target == "resources.arsc" {
            match &arsc { Some(a) => a.clone(), None => continue }
        } else if target == "AndroidManifest.xml" {
            let bin = xmlconv::proto_xml_to_axml(&read(&mut zip, name)?).map_err(|e| Error::Other(format!("{name}: {e}")))?;
            report.xml_converted += 1;
            // split-required flags make Android wait for splits that this single APK replaces
            crate::merge::clean_manifest(&bin)?.0
        } else if proto_xml.contains(&target) {
            report.xml_converted += 1;
            xmlconv::proto_xml_to_axml(&read(&mut zip, name)?).map_err(|e| Error::Other(format!("{name}: {e}")))?
        } else {
            read(&mut zip, name)?
        };
        if target.ends_with(".dex") && !target.contains('/') {
            report.dex += 1;
        }
        put(&mut out, &target, &data)?;
        report.files += 1;
    }
    out.finish().map_err(|e| Error::Other(format!("writing the APK: {e}")))?;

    // one pass through the regular writer: alignment of stored entries, central directory as everything else writes it
    let mut apk = crate::apk::Apk::open(&tmp)?;
    apk.edits()?;
    crate::output::write_apk(&mut apk, output, None)?;
    Ok(report)
}
