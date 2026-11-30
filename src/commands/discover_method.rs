//! `ApkToolKit discover-method` — find which class contains a method.

use crate::apk::Apk;
use crate::error::Result;

pub fn run(input: &str, method: &str) -> Result<()> {
    let classes = discover_method(input, method)?;

    if classes.is_empty() {
        println!("No class found containing method: {method}");
        return Ok(());
    }

    println!("Method '{method}' found in {} class(es):", classes.len());
    for class in &classes {
        println!("  {class}");
    }

    Ok(())
}

/// Discover which class(es) contain a given method name in an APK/JAR.
/// Searches all DEX files' method_ids for methods whose name contains `method_name`.
pub fn discover_method(input_apk: &str, method_name: &str) -> Result<Vec<String>> {
    let mut apk = Apk::open(input_apk)?;
    let dex_entries = apk.dex()?;

    let mut found: Vec<String> = Vec::new();
    for (_dex_name, dex_bytes) in &dex_entries {
        let dex = apkscope_core::dex::Dex::parse(dex_bytes)
            .map_err(|e| crate::error::Error::Other(format!("DEX parse error: {e}")))?;

        for c in 0..dex.class_count {
            let class_data = dex.class_data(c).map_err(|e| {
                crate::error::Error::Other(format!("Class data error: {e}"))
            })?;
            for method in &class_data.methods {
                let method_ref = dex.method_ref(method.method_idx).map_err(|e| {
                    crate::error::Error::Other(format!("Method ref error: {e}"))
                })?;
                // method_ref format: Lcls;->name(params)Ret
                if let Some((_, rest)) = method_ref.split_once("->") {
                    if let Some(name) = rest.split('(').next() {
                        if name.contains(method_name) {
                            let desc = dex.class_descriptor(c).map_err(|e| {
                                crate::error::Error::Other(format!("Class descriptor error: {e}"))
                            })?;
                            let java_name = desc
                                .trim_start_matches('L')
                                .trim_end_matches(';')
                                .replace('/', ".");
                            if !found.contains(&java_name) {
                                found.push(java_name.clone());
                            }
                        }
                    }
                }
            }
        }
    }

    found.sort();
    Ok(found)
}
