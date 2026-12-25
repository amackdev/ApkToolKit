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
            apktoolkit::set_quiet(args.quiet);
            if let Some(path) = &args.output {
                if let Err(e) = redirect_stdout(path) {
                    eprintln!("error: cannot write output to {path}: {e}");
                    return ExitCode::FAILURE;
                }
            }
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

/// `-o FILE`: everything the command prints to stdout goes to FILE instead (created or truncated).
#[cfg(unix)]
fn redirect_stdout(path: &str) -> std::io::Result<()> {
    use std::os::fd::AsRawFd;
    let file = std::fs::File::create(path)?;
    // SAFETY: both descriptors are valid and open; dup2 only makes fd 1 refer to the file
    if unsafe { libc::dup2(file.as_raw_fd(), 1) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(unix))]
fn redirect_stdout(_path: &str) -> std::io::Result<()> {
    Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "-o is not supported on this platform; redirect with > instead"))
}
