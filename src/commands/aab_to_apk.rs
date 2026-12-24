//! `ApkToolKit aab-to-apk` — convert one module of an Android App Bundle (.aab) into an APK.

use crate::error::Result;

pub fn run(input: &str, output: &str, module: &str, json: bool) -> Result<()> {
    let r = crate::aab::convert_module(input, module, output)?;
    if json {
        let warnings: Vec<String> = r.warnings.iter().map(|w| format!("{w:?}")).collect();
        println!("{{\"output\":{:?},\"module\":{:?},\"files\":{},\"xml_converted\":{},\"dex\":{},\"warnings\":[{}]}}", output, r.module, r.files, r.xml_converted, r.dex, warnings.join(","));
    } else {
        println!("Converted module {:?} of {input}: {} files, {} XML files converted, {} DEX (unsigned, no signatures).", r.module, r.files, r.xml_converted, r.dex);
        for w in &r.warnings {
            eprintln!("warning: {w}");
        }
        println!("Output: {output}");
    }
    Ok(())
}
