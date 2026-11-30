//! `ApkToolKit patch` — patch a method and rebuild.

use crate::apk::Apk;
use crate::error::Result;
use std::io::Write;
use crate::smali::Smali;
use std::io::Read;

pub fn run(
    input: &str,
    output: &str,
    class: &str,
    method: &str,
    smali_file: Option<&str>,
    smali_body: Option<&str>,
    sig_dir: Option<&str>,
    no_sign: bool,
) -> Result<()> {
    // Read the new method body from one of: --smali-body, --smali-file (- = stdin)
    let new_body = match smali_body {
        Some(body) => body.to_string(),
        None => {
            let smali_file = smali_file.ok_or_else(|| {
                crate::error::Error::Other(
                    "either --smali-file or --smali-body is required".into(),
                )
            })?;

            if smali_file == "-" {
                // Read from stdin
                let mut buf = String::new();
                std::io::stdin()
                    .read_to_string(&mut buf)
                    .map_err(|e| crate::error::Error::Io(e))?;
                buf
            } else {
                std::fs::read_to_string(smali_file).map_err(|e| crate::error::Error::Io(e))?
            }
        }
    };

    // Determine if we should restore signatures
    let sig_dir_arg = if no_sign { None } else { sig_dir };

    let mut apk = Apk::open(input)?;
    let mut smali = Smali::export(&mut apk, class)?;
    smali.patch_method(method, &new_body)?;
    smali.inject_into(&mut apk, class)?;
    let _edits = apk.edits()?;

    let temp_output = format!("{output}.tmp");
    {
        let mut out_file = std::fs::File::create(&temp_output).map_err(|e| crate::error::Error::Io(e))?;
        apk.rebuild(&mut out_file).map_err(|e| crate::error::Error::Rebuild(e.to_string()))?;
        out_file.flush().map_err(|e| crate::error::Error::Io(e))?;
    }

    let signatures_restored = if let Some(dir) = sig_dir_arg {
        crate::signature::restore_signatures(&temp_output, dir, output)?;
        let _ = std::fs::remove_file(&temp_output);
        true
    } else {
        std::fs::rename(&temp_output, output).map_err(|e| crate::error::Error::Io(e))?;
        false
    };

    if signatures_restored {
        println!("Patched {}#{} and restored signatures.", class, method);
    } else {
        println!("Patched {}#{} (unsigned, no signatures).", class, method);
    }
    println!("Output: {}", output);

    Ok(())
}
