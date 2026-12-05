//! `ApkToolKit multi-patch` — patch multiple methods/classes in one pass.
//!
//! Spec format: `Class#method[:TYPE]=payload`
//!   TYPE: method (default), replace-text, insert-after, insert-before,
//!   remove-lines, append-method, replace-text-class, replace-text-global
//!   For replace-text-global, omit class/method: :replace-text-global=old=new
//!   Two-payload types use '|': old|new, anchor|text, decl|body
//!
//! All patches run in a single rebuild pass. `replace-text-global` runs as
//! a global pass; all other ops are grouped by class so each class is
//! exported once, all ops applied sequentially, then injected once.

use crate::apk::Apk;
use crate::cli::PatchType;
use crate::commands::patch::apply_replace_text_global;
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

    // Phase 1: Run replace-text-global ops as a global pass over all classes.
    // These modify the shared `apk` via `classes.set_text()` — no per-class export needed.
    for op in &patches {
        if op.patch_type == PatchType::ReplaceTextGlobal {
            let new = op.payload_b.as_deref().ok_or_else(|| {
                crate::error::Error::Other(format!(
                    "replace-text-global requires payload_b (new)"
                ))
            })?;
            apply_replace_text_global(&mut apk, input, &op.payload_a, new)?;
        }
    }

    // Phase 2: Group non-global patches by class. Each class exported once,
    // all ops applied sequentially, then injected once.
    let mut by_class: BTreeMap<String, Vec<PatchOp>> = BTreeMap::new();
    for op in &patches {
        if op.patch_type != PatchType::ReplaceTextGlobal {
            by_class.entry(op.class.clone()).or_default().push(op.clone());
        }
    }

    for (class_name, ops) in &by_class {
        let mut smali = match Smali::export(&mut apk, class_name) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("multi-patch: warning — class {class_name} not found, skipping: {e}");
                continue;
            }
        };
        for op in ops {
            if let Err(e) = apply_op(&mut smali, op, &mut apk, input) {
                eprintln!("multi-patch: warning — {class_name}#{}: {e}", op.method);
                continue;
            }
        }
        if let Err(e) = smali.inject_into(&mut apk, class_name) {
            eprintln!("multi-patch: warning — failed to inject {class_name}: {e}");
        }
    }
    let _edits = apk.edits()?;

    write_output(&mut apk, input, output, sig_dir_ref, auto_sig_dir, no_sign)
}

/// Parse a `Class#method=payload` spec into a PatchOp.
/// For `replace-text-global`, use `:replace-text-global=old=new` (no class/method).
fn parse_spec(spec: &str, default_type: PatchType, is_body: bool) -> Result<PatchOp> {
    let (class_method, payload) = spec
        .split_once('=')
        .ok_or_else(|| crate::error::Error::Other(format!("invalid spec (missing =): {spec}")))?;

    // Detect :type suffix (e.g., :replace-text-global) to override default type.
    let (class_method_part, type_suffix) = class_method
        .rsplit_once(':')
        .unwrap_or((class_method, ""));
    let effective_type = if type_suffix.is_empty() {
        default_type
    } else {
        match type_suffix {
            "method" => PatchType::Method,
            "replace-text" => PatchType::ReplaceText,
            "insert-after" => PatchType::InsertAfter,
            "insert-before" => PatchType::InsertBefore,
            "remove-lines" => PatchType::RemoveLines,
            "append-method" => PatchType::AppendMethod,
            "replace-text-class" => PatchType::ReplaceTextClass,
            "replace-text-global" => PatchType::ReplaceTextGlobal,
            _ => default_type,
        }
    };

    // replace-text-global has no class/method — it operates on all classes.
    let (class, method) = if effective_type == PatchType::ReplaceTextGlobal {
        ("".to_string(), "".to_string())
    } else {
        let (c, m) = class_method_part
            .split_once('#')
            .ok_or_else(|| crate::error::Error::Other(format!("invalid spec (missing #): {spec}")))?;
        (c.to_string(), m.to_string())
    };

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
    //   replace-text-class: old|new
    //   replace-text-global: old|new
    let (payload_a, payload_b) = match effective_type {
        PatchType::ReplaceText | PatchType::InsertAfter | PatchType::InsertBefore | PatchType::AppendMethod | PatchType::ReplaceTextClass | PatchType::ReplaceTextGlobal => {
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
        patch_type: effective_type,
        payload_a,
        payload_b,
    })
}

/// Apply a single PatchOp to the Smali text.
/// `apk` is needed only for `replace-text-global` (injects into shared Classes state).
/// `input_path` is needed only for `replace-text-global` (worker threads open their own handle).
fn apply_op(
    smali: &mut Smali,
    op: &PatchOp,
    apk: &mut Apk,
    input_path: &str,
) -> Result<()> {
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
            let new = op.payload_b.as_deref().ok_or_else(|| {
                crate::error::Error::Other(format!(
                    "replace-text-global requires payload_b (new) for {}",
                    op.class
                ))
            })?;
            apply_replace_text_global(apk, input_path, &op.payload_a, new)?;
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
