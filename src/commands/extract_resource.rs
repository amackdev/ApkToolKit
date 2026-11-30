//! `ApkToolKit extract-resource` — extract a resource file from an APK/JAR.

use crate::apk::Apk;
use crate::error::Result;

pub fn run(input: &str, resource: &str, output: &str) -> Result<()> {
    let mut apk = Apk::open(input)?;
    let data = apk
        .file(resource)
        .map_err(|e| crate::error::Error::Other(format!("Failed to read resource {resource}: {e}")))?
        .ok_or_else(|| crate::error::Error::Other(format!("Resource not found: {resource}")))?;

    std::fs::write(output, &data).map_err(|e| crate::error::Error::Io(e))?;

    println!("Extracted resource {resource} -> {output}");
    Ok(())
}
