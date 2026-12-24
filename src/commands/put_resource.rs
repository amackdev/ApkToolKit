//! `ApkToolKit put-resource` — put/replace a resource file in an APK/JAR.

use crate::apk::Apk;
use crate::error::Result;

pub fn run(
    input: &str,
    output: &str,
    resource: &str,
    input_file: &str,
    sig_dir: Option<&str>,
    no_sign: bool,
) -> Result<()> {
    let sig_dir = if no_sign { None } else { sig_dir };

    let data = std::fs::read(input_file).map_err(|e| crate::error::Error::Io(e))?;

    let mut apk = Apk::open(input)?;
    apk.put(resource, data)
        .map_err(|e| crate::error::Error::Other(format!("Failed to put resource {resource}: {e}")))?;

    let _edits = apk.edits().map_err(|e| {
        crate::error::Error::Other(format!("Failed to write APK edits: {e}"))
    })?;

    let signatures_restored = crate::output::write_apk(&mut apk, output, sig_dir)?;

    println!(
        "Put resource {resource} into {} ({}).",
        input,
        crate::output::signature_note(signatures_restored)
    );
    println!("Output: {}", output);
    Ok(())
}
