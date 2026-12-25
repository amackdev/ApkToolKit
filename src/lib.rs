//! ApkToolKit library: patch APKs in place without full extraction.
//!
//! The library exposes smali editing, APK rebuild, and signature handling
//! as a public API. The CLI binary lives in `src/main.rs`.
//!
//! # Library entry points
//!
//! - [`crate::commands::run`] — run a parsed CLI command from library code.
//! - [`crate::apk::Apk`] — an open APK/JAR handle for in-place editing.
//! - [`crate::smali::Smali`] — method-granularity smali editing.
//! - [`crate::signature`] — META-INF signature extract/restore.

#![warn(clippy::all)]

pub mod aab;
pub mod apk;
pub mod cli;
pub mod commands;
pub mod dexfix;
pub mod error;
pub mod fsutil;
pub mod merge;
pub mod output;
pub mod signature;
pub mod smali;

/// Re-export the error [`Result`] type for convenience.
pub use error::Result;

use std::sync::atomic::{AtomicBool, Ordering};

static QUIET: AtomicBool = AtomicBool::new(false);

/// `-q`: progress lines on stderr are suppressed. Warnings and errors are not.
pub fn set_quiet(q: bool) {
    QUIET.store(q, Ordering::Relaxed);
}

pub fn is_quiet() -> bool {
    QUIET.load(Ordering::Relaxed)
}

/// `eprintln!` for progress lines: silent under `-q`.
#[macro_export]
macro_rules! progress {
    ($($arg:tt)*) => {
        if !$crate::is_quiet() {
            eprintln!($($arg)*);
        }
    };
}
