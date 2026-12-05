//! `ApkToolKit multi-patch` — patch multiple methods/classes in one pass.
//!
//! Spec format: `Class#method:PATCH_TYPE=payload`
//!   PATCH_TYPE: method (default), replace-text, insert-after, insert-before,
//!   remove-lines, append-method, replace-text-class
//!
//! All patches are grouped by class so each class is exported once, all ops
//! applied sequentially, then injected once — followed by a single rebuild.

use crate::apk::Apk;
use crate::cli::PatchType;
use crate::error::Result;
use crate::smali::Smali;
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};

/// A single patch operation to apply.
#[derive(Clone, Debug)]
struct PatchOp {
    class: String,
    method: String,      // empty for class-level ops (replace-text-class)
    patch_type: PatchType,
    payload_a: String,   // smali_file / smali_body / old / anchor / method_decl
    payload_b: Option<String>, // new / text / pattern / smali_body_for_append
}

pub fn run(
    input: &str,
    output: &str,
    patch: &[String],
    patch_body: &[String],
    sig_dir: Option<&str>,
    _keep_sig: bool,
    no_sign: bool,
) -> Result<()> {
    let sig_dir = if no_sign { None } else { sig_dir };

    // Parse all patch specs into PatchOp list. Default type is Method.
    let mut patches: Vec<PatchOp> = Vec::new();

    for spec in patch {
        let op = parse_spec(spec, PatchType::Method, false)?;
        patches.push(op);
    }
    for spec in patch_body {
        let op = parse_spec(spec, PatchType::Method, true)?;
        patches.push(op);
    }

    if patches.is_empty() {
        return Err(crate::error::Error::Other(
            "at least one --patch or --patch-body is required".into(),
        ));
    }

    // Group patches by class. Each class exported once, all ops applied, then injected once.
    let mut by_class: BTreeMap<String, Vec<PatchOp>> = BTreeMap::new();
    for op in patches {
        by_class.entry(op.class.clone()).or_default().push(op);
    }

    // Resolve signatures: auto-extract to temp dir if keep_sig/default.
    let mut auto_sig_dir: Option<std::path::PathBuf> = None;
    let sig_dir: Option<String> = if no_sign {
        None
    } else if let Some(dir) = sig_dir {
        Some(dir.to_string())
    } else {
        let temp_dir = std::env::temp_dir().join(format!(
            "apktoolkit_multipatch_sig_{}",
            std::process::id()
        ));
        fs::create_dir_all(&temp_dir).map_err(|e| crate::error::Error::Io(e))?;
        let _extracted = crate::signature::extract_signatures(input, &temp_dir)?;
        auto_sig_dir = Some(temp_dir.clone());
        Some(temp_dir.to_string_lossy().to_string())
    };
    let sig_dir_ref: Option<&str> = sig_dir.as_deref();

    let mut apk = Apk::open(input)?;

    for (class_name, ops) in &by_class {
        let mut smali = Smali::export(&mut apk, class_name)?;
        for op in ops {
            apply_op(&mut smali, op)?;
        }
        smali.inject_into(&mut apk, class_name)?;
    }
    let _edits = apk.edits()?;

    write_output(&mut apk, input, output, sig_dir_ref, auto_sig_dir, no_sign)
}

/// Parse a `Class#method=payload` spec into a PatchOp.
fn parse_spec(spec: &str, patch_type: PatchType, is_body: bool) -> Result<PatchOp> {
    let (class_method, payload) = spec
        .split_once('=')
        .ok_or_else(|| crate::error::Error::Other(format!("invalid spec (missing =): {spec}")))?;

    let (class, method) = class_method
        .split_once('#')
        .ok_or_else(|| crate::error::Error::Other(format!("invalid spec (missing #): {spec}")))?;

    let payload_a = if is_body {
        payload.to_string()
    } else if payload == "-" {
        let mut buf = String::new();
        std::io::stdin()
            .read_to_string(&mut buf)
            .map_err(|e| crate::error::Error::Io(e))?;
        buf
    } else {
        fs::read_to_string(payload).map_err(|e| crate::error::Error::Io(e))?
    };

    // For two-payload types, payload may contain "a|b" separated by '|'
    //   replace-text: old|new
    //   insert-after: anchor|text
    //   insert-before: anchor|text
    //   append-method: method_decl|smali_body
    let (payload_a, payload_b) = match patch_type {
        PatchType::ReplaceText | PatchType::InsertAfter | PatchType::InsertBefore | PatchType::AppendMethod => {
            if let Some((a, b)) = payload_a.split_once('|') {
                (a.to_string(), Some(b.to_string()))
            } else {
                (payload_a, None)
            }
        }
        _ => (payload_a, None),
    };

    Ok(PatchOp {
        class: class.to_string(),
        method: method.to_string(),
        patch_type,
        payload_a,
        payload_b,
    })
}

/// Apply a single PatchOp to the Smali text.
fn apply_op(smali: &mut Smali, op: &PatchOp) -> Result<()> {
    match op.patch_type {
        PatchType::Method => smali.patch_method(&op.method, &op.payload_a)?,
        PatchType::ReplaceText => {
            let new = op.payload_b.as_deref().ok_or_else(|| {
                crate::error::Error::Other(format!(
                    "replace-text requires payload_b (new) for {}#{}",
                    op.class, op.method
                ))
            })?;
            smali.replace_text(&op.method, &op.payload_a, new)?;
        }
        PatchType::InsertAfter => {
            let text = op.payload_b.as_deref().ok_or_else(|| {
                crate::error::Error::Other(format!(
                    "insert-after requires payload_b (text) for {}#{}",
                    op.class, op.method
                ))
            })?;
            smali.insert_after(&op.method, &op.payload_a, text)?;
        }
        PatchType::InsertBefore => {
            let text = op.payload_b.as_deref().ok_or_else(|| {
                crate::error::Error::Other(format!(
                    "insert-before requires payload_b (text) for {}#{}",
                    op.class, op.method
                ))
            })?;
            smali.insert_before(&op.method, &op.payload_a, text)?;
        }
        PatchType::RemoveLines => smali.remove_lines(&op.method, &op.payload_a)?,
        PatchType::AppendMethod => {
            // payload_a = method_decl, payload_b = smali_body
            let body = op.payload_b.as_deref().ok_or_else(|| {
                crate::error::Error::Other(format!(
                    "append-method requires payload_b (smali_body) for {}#{}",
                    op.class, op.method
                ))
            })?;
            smali.append_method(&op.payload_a, body)?;
        }
        PatchType::ReplaceTextClass => {
            // Class-level op: operate on whole class smali text
            let new = op.payload_b.as_deref().ok_or_else(|| {
                crate::error::Error::Other(format!(
                    "replace-text-class requires payload_b (new) for {}",
                    op.class
                ))
            })?;
            smali.replace_text_all(&op.payload_a, new)?;
        }
        PatchType::ReplaceTextGlobal => {
            return Err(crate::error::Error::Other(
                "replace-text-global not supported in multi-patch".into(),
            ));
        }
    }
    Ok(())
}

/// Rebuild to a temp file, then restore signatures or rename.
fn write_output(
    apk: &mut Apk,
    input: &str,
    output: &str,
    sig_dir: Option<&str>,
    temp_sig_dir: Option<std::path::PathBuf>,
    no_sign: bool,
) -> Result<()> {
    let _ = no_sign; // sig_dir is already None when no_sign
    let temp_output = format!("{output}.tmp");
    {
        let mut out_file = fs::File::create(&temp_output).map_err(|e| crate::error::Error::Io(e))?;
        apk.rebuild(&mut out_file).map_err(|e| crate::error::Error::Rebuild(e.to_string()))?;
        out_file.flush().map_err(|e| crate::error::Error::Io(e))?;
    }

    if let Some(dir) = sig_dir {
        crate::signature::restore_signatures(&temp_output, dir, output)?;
        let _ = fs::remove_file(&temp_output);
        if let Some(temp_dir) = temp_sig_dir {
            let _ = fs::remove_dir_all(&temp_dir);
        }
        println!("Multi-patched (signatures restored).");
    } else {
        fs::rename(&temp_output, output).map_err(|e| crate::error::Error::Io(e))?;
        println!("Multi-patched (unsigned, no signatures).");
    }
    println!("Input: {}", input);
    println!("Output: {}", output);

    Ok(())
}
