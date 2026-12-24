//! `ApkToolKit put-entry` — put/replace a single entry in an APK/JAR.

use crate::apk::Apk;
use crate::error::Result;

pub fn run(
    input: &str,
    output: &str,
    entry: &str,
    input_file: &str,
    sig_dir: Option<&str>,
    no_sign: bool,
) -> Result<()> {
    let sig_dir = if no_sign { None } else { sig_dir };

    let data = std::fs::read(input_file).map_err(|e| crate::error::Error::Io(e))?;

    let mut apk = Apk::open(input)?;
    apk.put_entry(entry, data)
        .map_err(|e| crate::error::Error::Other(format!("Failed to put entry {entry}: {e}")))?;

    let _edits = apk.edits()?;

    crate::output::write_apk(&mut apk, output, sig_dir)?;

    println!("Put entry {entry} into {}.", input);
    println!("Output: {}", output);

    Ok(())
}
