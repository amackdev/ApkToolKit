//! `ApkToolKit insert-before` — insert text before an anchor line in a method.

use crate::apk::Apk;
use crate::error::Result;
use std::io::Write;
use crate::smali::Smali;

pub fn run(
    input: &str,
    output: &str,
    class: &str,
    method: &str,
    anchor: &str,
    text: &str,
    sig_dir: Option<&str>,
    no_sign: bool,
) -> Result<()> {
    let sig_dir = if no_sign { None } else { sig_dir };

    let mut apk = Apk::open(input)?;
    let mut smali = Smali::export(&mut apk, class)?;
    smali.insert_before(method, anchor, text)?;
    smali.inject_into(&mut apk, class)?;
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

    println!(
        "Inserted text before anchor in {}#{} (unsigned, no signatures).",
        class, method
    );
    println!("Output: {}", output);

    Ok(())
}
