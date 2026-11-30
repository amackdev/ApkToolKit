//! Binary entry point for the ApkToolKit CLI.
//!
//! Thin wrapper over the `apktoolkit` library: parses CLI arguments and
//! dispatches to [`apktoolkit::commands::run`].

#![warn(clippy::all)]

use apktoolkit::cli;
use apktoolkit::commands;
use clap::Parser as _;
use std::process::ExitCode;

/// Global allocator: mimalloc returns freed memory to the OS.
#[global_allocator]
static ALLOC: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() -> ExitCode {
    let args = cli::Cli::parse();

    if args.version {
        cli::print_version();
        return ExitCode::SUCCESS;
    }

    match args.command {
        Some(cmd) => {
            let global_opts = cli::GlobalOpts {
                json: args.json,
                quiet: args.quiet,
                output: args.output.clone(),
            };
            match commands::run(cmd, &global_opts) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("error: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        None => {
            cli::print_usage();
            ExitCode::from(2)
        }
    }
}
