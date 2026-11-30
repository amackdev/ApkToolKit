//! `ApkToolKit extract-entry` — extract a single entry from an APK/JAR.

use crate::apk::Apk;
use crate::error::Result;

pub fn run(input: &str, entry: &str, output: &str) -> Result<()> {
    let mut apk = Apk::open(input)?;
    let data = apk.read(entry).ok_or_else(|| {
        crate::error::Error::Other(format!("Entry not found: {entry}"))
    })?;

    std::fs::write(output, &data).map_err(|e| crate::error::Error::Io(e))?;

    println!("Extracted {entry} from {} -> {}", input, output);

    Ok(())
}
