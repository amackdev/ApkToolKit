//! `ApkToolKit extract-smali-class` — extract one class as smali from an APK/JAR.

use crate::apk::Apk;
use crate::error::Result;
use crate::smali::Smali;

pub fn run(input: &str, class: &str, output: &str) -> Result<()> {
    let mut apk = Apk::open(input)?;
    let smali = Smali::export(&mut apk, class)?;

    if let Some(parent) = std::path::Path::new(output).parent() {
        std::fs::create_dir_all(parent).map_err(|e| crate::error::Error::Io(e))?;
    }

    std::fs::write(output, smali.text()).map_err(|e| crate::error::Error::Io(e))?;

    println!("Extracted class {class} -> {output}");
    Ok(())
}
