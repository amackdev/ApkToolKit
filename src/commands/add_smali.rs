//! `ApkToolKit add-smali` — add a smali class source as a new DEX class.

use crate::apk::Apk;
use crate::error::Result;
use std::io::Write;
use crate::smali::{self, Smali};

pub fn run(
    input: &str,
    output: &str,
    smali_file: &str,
    sig_dir: Option<&str>,
    no_sign: bool,
) -> Result<()> {
    let sig_dir = if no_sign { None } else { sig_dir };

    let smali_text = std::fs::read_to_string(smali_file).map_err(|e| crate::error::Error::Io(e))?;

    let mut apk = Apk::open(input)?;
    let dex_entries = apk.dex()?;

    // Prefer reusing an existing DEX that has free capacity, to avoid creating
    // a new classesN.dex for every added class.
    let mut reused = false;
    for (idx, (_name, bytes)) in dex_entries.iter().enumerate() {
        if let Ok(dex) = apkscope_core::dex::Dex::parse(bytes) {
            let counts = dex.counts();
            if dex.class_count < 64000
                && counts[3] < 64000
                && counts[0] < 64000
                && counts[1] < 64000
            {
                let smali = Smali::from_text(smali_text.clone());
                smali.inject_into_dex(&mut apk, idx)?;
                reused = true;
                break;
            }
        }
    }

    if !reused {
        // Fall back to creating a new classesN.dex entry.
        let mut max_dex = 0u32;
        for (name, _) in &dex_entries {
            let num: u32 = name
                .trim_start_matches("classes")
                .trim_end_matches(".dex")
                .parse()
                .unwrap_or(1);
            if num > max_dex {
                max_dex = num;
            }
        }
        let next_dex = format!("classes{}.dex", max_dex + 1);

        let dex_version = dex_entries
            .first()
            .and_then(|(_, bytes)| bytes.get(4..7))
            .map(|v| [v[0], v[1], v[2]])
            .unwrap_or(*b"035");

        let dex_bytes = smali::assemble(&[&smali_text], dex_version)?;

        apk.put_entry(&next_dex, dex_bytes).map_err(|e| {
            crate::error::Error::Other(format!("Failed to put entry {next_dex}: {e}"))
        })?;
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

    println!("Added smali class from {} (unsigned, no signatures).", smali_file);
    println!("Output: {}", output);

    Ok(())
}
