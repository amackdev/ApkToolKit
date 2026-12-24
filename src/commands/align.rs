//! `ApkToolKit align` — rewrite an APK with stored entries aligned (zipalign): 4 bytes, native libraries 4096.

use crate::apk::Apk;
use crate::error::Result;

/// Rebuild `input` into `output` with every stored entry aligned. Signatures (v1 files and the v2/v3 block) are dropped, as any
/// change to the file invalidates them: sign the result with `sign`.
pub fn run(input: &str, output: &str) -> Result<()> {
    let mut apk = Apk::open(input)?;
    apk.edits()?;
    crate::output::write_apk(&mut apk, output, None)?;
    println!("Aligned {input} (4-byte entries, 4096-byte native libraries; signatures dropped, sign it next).");
    println!("Output: {output}");
    Ok(())
}
