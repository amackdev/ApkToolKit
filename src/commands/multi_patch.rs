//! `ApkToolKit multi-patch` — patch multiple methods in one pass.

use crate::apk::Apk;
use crate::error::Result;
use std::io::Write;
use crate::smali::Smali;
use std::collections::BTreeMap;
use std::io::Read;

pub fn run(
    input: &str,
    output: &str,
    patch: &[String],
    patch_body: &[String],
    sig_dir: Option<&str>,
    no_sign: bool,
) -> Result<()> {
    // Parse patch specifications: Class#method=file or Class#method=body
    let mut patches: Vec<(String, String, String)> = Vec::new();

    for spec in patch {
        let (class_method, file) = spec
            .split_once('=')
            .ok_or_else(|| crate::error::Error::Other(format!("invalid --patch spec: {spec}")))?;
        let (class, method) = class_method
            .split_once('#')
            .ok_or_else(|| crate::error::Error::Other(format!("invalid --patch spec (missing #): {spec}")))?;

        let body = if file == "-" {
            // Read from stdin
            let mut buf = String::new();
            std::io::stdin()
                .read_to_string(&mut buf)
                .map_err(|e| crate::error::Error::Io(e))?;
            buf
        } else {
            std::fs::read_to_string(file).map_err(|e| crate::error::Error::Io(e))?
        };

        patches.push((class.to_string(), method.to_string(), body));
    }

    for spec in patch_body {
        let (class_method, body) = spec
            .split_once('=')
            .ok_or_else(|| crate::error::Error::Other(format!("invalid --patch-body spec: {spec}")))?;
        let (class, method) = class_method
            .split_once('#')
            .ok_or_else(|| crate::error::Error::Other(format!("invalid --patch-body spec (missing #): {spec}")))?;

        patches.push((class.to_string(), method.to_string(), body.to_string()));
    }

    if patches.is_empty() {
        return Err(crate::error::Error::Other(
            "at least one --patch or --patch-body is required".into(),
        ));
    }

    let sig_dir_arg = if no_sign { None } else { sig_dir };

    // Group patches by class so multiple patches on the same class are applied
    // sequentially to one smali export, then injected once.
    let mut by_class: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    for (class_name, method_name, new_body) in &patches {
        by_class
            .entry(class_name.clone())
            .or_default()
            .push((method_name.clone(), new_body.clone()));
    }

    let mut apk = Apk::open(input)?;
    for (class_name, method_patches) in &by_class {
        let mut smali = Smali::export(&mut apk, class_name)?;
        for (method_name, new_body) in method_patches {
            smali.patch_method(method_name, new_body)?;
        }
        smali.inject_into(&mut apk, class_name)?;
    }
    let _edits = apk.edits()?;

    let temp_output = format!("{output}.tmp");
    {
        let mut out_file = std::fs::File::create(&temp_output).map_err(|e| crate::error::Error::Io(e))?;
        apk.rebuild(&mut out_file).map_err(|e| crate::error::Error::Rebuild(e.to_string()))?;
        out_file.flush().map_err(|e| crate::error::Error::Io(e))?;
    }

    let signatures_restored = if let Some(dir) = sig_dir_arg {
        crate::signature::restore_signatures(&temp_output, dir, output)?;
        let _ = std::fs::remove_file(&temp_output);
        true
    } else {
        std::fs::rename(&temp_output, output).map_err(|e| crate::error::Error::Io(e))?;
        false
    };

    println!("Multi-patched {} method(s).", patches.len());
    println!("Output: {}", output);
    if signatures_restored {
        println!("Signatures restored from backup.");
    } else {
        println!("Output is unsigned (no signatures).");
    }

    Ok(())
}
