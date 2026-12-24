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
            // A bug triggered by hostile input must not take the caller (a build script) down with an abort or a backtrace:
            // report it like any other error.
            if std::env::var_os("ATK_DEBUG").is_none() {
                std::panic::set_hook(Box::new(|_| {}));
            }
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| commands::run(cmd, &global_opts)));
            match result {
                Ok(Ok(())) => ExitCode::SUCCESS,
                Ok(Err(e)) => {
                    eprintln!("error: {e}");
                    ExitCode::FAILURE
                }
                Err(_) => {
                    eprintln!("error: internal error while processing the input (this is a bug; the file may be malformed)");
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
