//! `ApkToolKit inject-smali-all` — inject smali files from a directory back into an APK/JAR.

use crate::apk::Apk;
use crate::error::Result;
use std::io::Write;
use std::fs;

/// Inject all smali files from `smali_dir` back into an APK/JAR.
/// Each .smali file is parsed as one class and injected into the appropriate DEX.
/// `sig_dir` is already `None` when `--no-sign` was passed.
pub fn run(input: &str, output: &str, smali_dir: &str, sig_dir: Option<&str>) -> Result<()> {
    let mut apk = Apk::open(input)?;

    // Collect all .smali files from the directory
    let mut sources = Vec::new();
    for entry in fs::read_dir(smali_dir).map_err(|e| crate::error::Error::Io(e))? {
        let entry = entry.map_err(|e| crate::error::Error::Io(e))?;
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("smali") {
            let smali_text = std::fs::read_to_string(&path).map_err(|e| crate::error::Error::Io(e))?;
            sources.push(smali_text);
        }
    }

    if sources.is_empty() {
        return Err(crate::error::Error::Other(
            "no smali files found in directory".into(),
        ));
    }

    // Inject all smali sources into the APK
    {
        let classes = apk.classes()?;
        for source in &sources {
            classes
                .set_text(source)
                .map_err(|e| crate::error::Error::Other(format!("Failed to set smali text: {e}")))?;
        }
    }

    let _edits = apk.edits()?;

    let temp_output = format!("{output}.tmp");
    {
        let mut out_file = std::fs::File::create(&temp_output).map_err(|e| crate::error::Error::Io(e))?;
        apk.rebuild(&mut out_file).map_err(|e| crate::error::Error::Rebuild(e.to_string()))?;
        out_file.flush().map_err(|e| crate::error::Error::Io(e))?;
    }

    let signatures_restored = if let Some(dir) = sig_dir {
        crate::signature::restore_signatures(&temp_output, dir, output)?;
        let _ = std::fs::remove_file(&temp_output);
        true
    } else {
        std::fs::rename(&temp_output, output).map_err(|e| crate::error::Error::Io(e))?;
        false
    };

    if signatures_restored {
        println!("Injected smali classes (signatures restored).");
    } else {
        println!("Injected smali classes (unsigned, no signatures).");
    }
    println!("Output: {}", output);

    Ok(())
}
