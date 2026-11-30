//! `ApkToolKit open` — inspect an APK.

use crate::apk::Apk;
use crate::error::Result;
use crate::signature;
use crate::smali;

pub fn run(apk: &str) -> Result<()> {
    let mut apk_handle = Apk::open(apk)?;
    let package = apk_handle.package_name().unwrap_or_else(|_| "unknown".to_string());

    let classes = smali::list_classes(apk)?;

    let meta_info = signature::inspect_meta_inf(apk)?;

    println!("=== APK Inspection ===");
    println!("File: {apk}");
    println!("Package: {package}");
    println!("Classes: {}", classes.len());
    for class in &classes {
        println!("  - {class}");
    }
    println!();
    println!("{}", signature::format_meta_inf_info(&meta_info));

    Ok(())
}
