//! Command dispatch for ApkToolKit.

mod add_smali;
mod add_smali_all;
mod decompile;
mod discover_method;
mod discover_text;
mod extract_entry;
mod recompile;
mod extract_libs;
mod extract_resource;
mod extract_sig;
mod extract_smali_all;
mod extract_smali_class;
mod inject_smali_all;
mod inject_smali_class;
mod multi_patch;
mod open;
mod patch;
mod put_entry;
mod put_resource;
mod put_resource_all;
mod replace_bytes_global;
mod sig_info;
mod merge_splits;
mod aab_to_apk;
mod align;
mod sign;
mod verify;
mod view;

use crate::cli::Commands;
use crate::cli::GlobalOpts;
use crate::error::Result;

pub fn run(cmd: Commands, global_opts: &GlobalOpts) -> Result<()> {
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
            patch_type,
            class,
            method,
            smali_file,
            smali_body,
            old,
            new,
            anchor,
            text,
            pattern,
            method_decl,
            sig_dir,
            no_sign,
        } => patch::run(
            &input,
            &output,
            patch_type,
            class.as_deref(),
            method.as_deref(),
            smali_file.as_deref(),
            smali_body.as_deref(),
            old.as_deref(),
            new.as_deref(),
            anchor.as_deref(),
            text.as_deref(),
            pattern.as_deref(),
            method_decl.as_deref(),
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
        Commands::MergeSplits { input, output } => merge_splits::run(&input, &output, global_opts.json),
        Commands::AabToApk { input, output, module } => aab_to_apk::run(&input, &output, &module, global_opts.json),
        Commands::Align { input, output } => align::run(&input, &output),
        Commands::Sign { input, output, key, cert, keystore, ks_pass, key_pass, alias, v1 } => sign::run(
            &input,
            &output,
            &sign::SignArgs { key: key.as_deref(), cert: cert.as_deref(), keystore: keystore.as_deref(), ks_pass: ks_pass.as_deref(), key_pass: key_pass.as_deref(), alias: alias.as_deref(), v1 },
        ),
        Commands::Verify { apk } => verify::run(&apk, global_opts.json),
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
            pattern,
            output_dir,
        } => extract_resource::run(&input, &pattern, &output_dir),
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
        Commands::Decompile {
            input,
            output_dir,
            no_smali,
            force,
        } => decompile::run(&input, &output_dir, no_smali, force),
        Commands::Recompile {
            input_dir,
            output,
            sig_dir,
            no_sign,
        } => recompile::run(
            &input_dir,
            &output,
            sig_dir.as_deref(),
            no_sign,
        ),
        Commands::DiscoverMethod { input, method } => {
            discover_method::run(&input, &method)
        }
        Commands::DiscoverText { input, text } => {
            discover_text::run(&input, &text)
        }
    }
}
