//! Command dispatch for ApkToolKit.

mod add_smali;
mod add_smali_all;
mod append_method;
mod discover_method;
mod discover_text;
mod extract_entry;
mod extract_libs;
mod extract_resource;
mod extract_resource_all;
mod extract_sig;
mod extract_smali_all;
mod extract_smali_class;
mod insert_after;
mod insert_before;
mod inject_smali_all;
mod inject_smali_class;
mod multi_patch;
mod open;
mod patch;
mod put_entry;
mod put_resource;
mod put_resource_all;
mod remove_lines;
mod replace_bytes_global;
mod replace_text;
mod replace_text_class;
mod replace_text_global;
mod sig_info;
mod view;

use crate::cli::Commands;
use crate::cli::GlobalOpts;
use crate::error::Result;

pub fn run(cmd: Commands, _global_opts: &GlobalOpts) -> Result<()> {
    match cmd {
        Commands::Open { apk } => open::run(&apk),
        Commands::View {
            apk,
            class,
            method,
            format,
        } => view::run(&apk, &class, method.as_deref(), &format),
        Commands::Patch {
            input,
            output,
            class,
            method,
            smali_file,
            smali_body,
            sig_dir,
            no_sign,
        } => patch::run(
            &input,
            &output,
            &class,
            &method,
            smali_file.as_deref(),
            smali_body.as_deref(),
            sig_dir.as_deref(),
            no_sign,
        ),
        Commands::MultiPatch {
            input,
            output,
            patch,
            patch_body,
            sig_dir,
            no_sign,
        } => multi_patch::run(
            &input,
            &output,
            &patch,
            &patch_body,
            sig_dir.as_deref(),
            no_sign,
        ),
        Commands::ReplaceText {
            input,
            output,
            class,
            method,
            old,
            new,
            sig_dir,
            no_sign,
        } => replace_text::run(
            &input,
            &output,
            &class,
            &method,
            &old,
            &new,
            sig_dir.as_deref(),
            no_sign,
        ),
        Commands::InsertAfter {
            input,
            output,
            class,
            method,
            anchor,
            text,
            sig_dir,
            no_sign,
        } => insert_after::run(
            &input,
            &output,
            &class,
            &method,
            &anchor,
            &text,
            sig_dir.as_deref(),
            no_sign,
        ),
        Commands::InsertBefore {
            input,
            output,
            class,
            method,
            anchor,
            text,
            sig_dir,
            no_sign,
        } => insert_before::run(
            &input,
            &output,
            &class,
            &method,
            &anchor,
            &text,
            sig_dir.as_deref(),
            no_sign,
        ),
        Commands::RemoveLines {
            input,
            output,
            class,
            method,
            pattern,
            sig_dir,
            no_sign,
        } => remove_lines::run(
            &input,
            &output,
            &class,
            &method,
            &pattern,
            sig_dir.as_deref(),
            no_sign,
        ),
        Commands::AppendMethod {
            input,
            output,
            class,
            method_decl,
            smali_body,
            sig_dir,
            no_sign,
        } => append_method::run(
            &input,
            &output,
            &class,
            &method_decl,
            &smali_body,
            sig_dir.as_deref(),
            no_sign,
        ),
        Commands::ReplaceTextClass {
            input,
            output,
            class,
            old,
            new,
            sig_dir,
            no_sign,
        } => replace_text_class::run(
            &input,
            &output,
            &class,
            &old,
            &new,
            sig_dir.as_deref(),
            no_sign,
        ),
        Commands::ReplaceTextGlobal {
            input,
            output,
            old,
            new,
            sig_dir,
            no_sign,
        } => {
            let sig_dir = if no_sign { None } else { sig_dir.as_deref() };
            replace_text_global::run(&input, &output, &old, &new, sig_dir)
        }
        Commands::ReplaceBytesGlobal {
            input,
            output,
            old_hex,
            new_hex,
            sig_dir,
            no_sign,
        } => replace_bytes_global::run(
            &input,
            &output,
            &old_hex,
            &new_hex,
            sig_dir.as_deref(),
            no_sign,
        ),
        Commands::ExtractEntry {
            input,
            entry,
            output,
        } => extract_entry::run(&input, &entry, &output),
        Commands::ExtractSig { apk, output_dir } => extract_sig::run(&apk, &output_dir),
        Commands::SigInfo { apk } => sig_info::run(&apk),
        Commands::PutEntry {
            input,
            output,
            entry,
            input_file,
            sig_dir,
            no_sign,
        } => put_entry::run(
            &input,
            &output,
            &entry,
            &input_file,
            sig_dir.as_deref(),
            no_sign,
        ),
        Commands::AddSmali {
            input,
            output,
            smali_file,
            sig_dir,
            no_sign,
        } => add_smali::run(&input, &output, &smali_file, sig_dir.as_deref(), no_sign),
        Commands::AddSmaliAll {
            input,
            output,
            smali_path,
            sig_dir,
            no_sign,
        } => {
            let sig_dir = if no_sign { None } else { sig_dir.as_deref() };
            add_smali_all::run(&input, &output, &smali_path, sig_dir)
        }
        Commands::ExtractSmaliAll {
            input,
            output_dir,
        } => {
            let count = extract_smali_all::run(&input, &output_dir)?;
            println!("Extracted {count} smali classes from {input} -> {output_dir}");
            Ok(())
        }
        Commands::InjectSmaliAll {
            input,
            output,
            smali_dir,
            sig_dir,
            no_sign,
        } => {
            let sig_dir = if no_sign { None } else { sig_dir.as_deref() };
            inject_smali_all::run(&input, &output, &smali_dir, sig_dir)
        }
        Commands::ExtractSmaliClass {
            input,
            class,
            output,
        } => {
            extract_smali_class::run(&input, &class, &output)?;
            println!("Extracted class {class} -> {output}");
            Ok(())
        }
        Commands::InjectSmaliClass {
            input,
            output,
            class,
            smali_file,
            sig_dir,
            no_sign,
        } => {
            let sig_dir = if no_sign { None } else { sig_dir.as_deref() };
            inject_smali_class::run(&input, &output, &class, &smali_file, sig_dir, no_sign)
        }
        Commands::ExtractResource {
            input,
            resource,
            output,
        } => extract_resource::run(&input, &resource, &output),
        Commands::ExtractResourceAll {
            input,
            pattern,
            output_dir,
        } => extract_resource_all::run(&input, &pattern, &output_dir),
        Commands::PutResource {
            input,
            output,
            resource,
            input_file,
            sig_dir,
            no_sign,
        } => put_resource::run(
            &input,
            &output,
            &resource,
            &input_file,
            sig_dir.as_deref(),
            no_sign,
        ),
        Commands::PutResourceAll {
            input,
            output,
            input_dir,
            sig_dir,
            no_sign,
        } => put_resource_all::run(&input, &output, &input_dir, sig_dir.as_deref(), no_sign),
        Commands::ExtractLibs { input, output_dir } => {
            extract_libs::run(&input, &output_dir)
        }
        Commands::DiscoverMethod { input, method } => {
            discover_method::run(&input, &method)
        }
        Commands::DiscoverText { input, text } => {
            discover_text::run(&input, &text)
        }
    }
}
