//! `ApkToolKit inject-smali-class` — inject one modified smali class back into an APK/JAR.

use crate::apk::Apk;
use crate::error::Result;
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

    let signatures_restored = crate::output::write_apk(&mut apk, output, sig_dir)?;

    println!(
        "Injected class {class} into {} ({}).",
        input,
        crate::output::signature_note(signatures_restored)
    );
    println!("Output: {}", output);

    Ok(())
}
