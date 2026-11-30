//! `ApkToolKit view` — view a class or method as smali/Java.

use crate::apk::Apk;
use crate::error::Result;
use crate::smali::Smali;

pub fn run(apk: &str, class: &str, method: Option<&str>, format: &str) -> Result<()> {
    let mut apk = Apk::open(apk)?;
    let smali = Smali::export(&mut apk, class)?;

    match method {
        Some(m) => {
            if smali.has_method(m) {
                let method_text = smali
                    .extract_method(m)
                    .ok_or_else(|| crate::error::Error::MethodNotFound(m.to_string()))?;
                if format == "java" {
                    println!("// Java view not yet implemented. Showing smali instead:");
                    println!("{method_text}");
                } else {
                    println!("{method_text}");
                }
            } else {
                return Err(crate::error::Error::MethodNotFound(m.to_string()));
            }
        }
        None => {
            if format == "java" {
                println!("// Java view not yet implemented. Showing smali instead:");
                println!("{}", smali.text());
            } else {
                println!("{}", smali.text());
            }
        }
    }

    Ok(())
}
