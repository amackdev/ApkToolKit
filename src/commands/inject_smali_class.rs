//! `ApkToolKit inject-smali-class` — inject one modified smali class back into an APK/JAR.

use crate::apk::Apk;
use crate::error::Result;
use std::io::Write;
use crate::smali::Smali;

pub fn run(
    input: &str,
    output: &str,
    class: &str,
    smali_file: &str,
    sig_dir: Option<&str>,
    no_sign: bool,
) -> Result<()> {
    let sig_dir = if no_sign { None } else { sig_dir };

    let smali_text = std::fs::read_to_string(smali_file).map_err(|e| crate::error::Error::Io(e))?;

    let mut apk = Apk::open(input)?;
    let smali = Smali::from_text(smali_text);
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
        "Injected class {class} into {} (unsigned, no signatures).",
        input
    );
    println!("Output: {}", output);

    Ok(())
}
