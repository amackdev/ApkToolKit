//! `ApkToolKit merge-splits` — fold a split APK set (`.apks`, `.xapk`, `.apkm`, a ZIP, or a directory of `.apk` files) into one APK.

use crate::apk::Apk;
use crate::error::{Error, Result};
use crate::fsutil::{sibling_temp, TempFile};
use crate::merge;
use std::path::Path;

pub fn run(input: &str, output: &str, json: bool) -> Result<()> {
    let set = merge::read_set(input)?;
    let base_at = merge::pick_base(&set)?;
    let base = &set[base_at];
    let splits: Vec<&merge::SplitApk> = set.iter().enumerate().filter(|(i, _)| *i != base_at).map(|(_, s)| s).collect();

    let (puts, stats) = merge::merge(base, &splits)?;

    // a base that is a file of its own is opened where it is; one inside a bundle goes to a temp file first
    let out_path = Path::new(output);
    let tmp_in = sibling_temp(out_path, "merge-base");
    let _cleanup = TempFile(tmp_in.clone());
    let mut apk = match &base.path {
        Some(p) => Apk::open(p)?,
        None => {
            std::fs::write(&tmp_in, &base.bytes).map_err(Error::Io)?;
            Apk::open(&tmp_in)?
        }
    };
    for (name, data) in puts {
        apk.put_entry(&name, data).map_err(|e| Error::Other(format!("Failed to put {name}: {e}")))?;
    }
    apk.edits()?;
    crate::output::write_apk(&mut apk, output, None)?;

    if json {
        println!(
            "{{\"output\":{},\"base\":{},\"splits\":{},\"files_added\":{},\"files_conflicting\":{},\"dex_added\":{},\"values_added\":{},\"values_skipped\":{},\"warnings\":{}}}",
            jstr(output), jstr(&base.name), splits.len(), stats.files_added, stats.files_conflicting, stats.dex_added, stats.values_added, stats.values_skipped,
            format!("[{}]", stats.warnings.iter().map(|w| jstr(w)).collect::<Vec<_>>().join(","))
        );
    } else {
        println!("Merged {} split(s) into base {} (unsigned, no signatures).", splits.len(), base.name);
        println!("  files added: {}, kept from base on conflict: {}, dex added: {}", stats.files_added, stats.files_conflicting, stats.dex_added);
        println!("  resource values added: {}, skipped: {}", stats.values_added, stats.values_skipped);
        for w in &stats.warnings {
            eprintln!("warning: {w}");
        }
        println!("Output: {output}");
    }
    Ok(())
}

fn jstr(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}
