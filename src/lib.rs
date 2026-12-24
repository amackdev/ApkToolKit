//! ApkToolKit library: patch APKs in place without full extraction.
//!
//! The library exposes smali editing, APK rebuild, and signature handling
//! as a public API. The CLI binary lives in `src/bin/main.rs`.
//!
//! # Library entry points
//!
//! - [`crate::commands::run`] — run a parsed CLI command from library code.
//! - [`crate::apk::Apk`] — an open APK/JAR handle for in-place editing.
//! - [`crate::smali::Smali`] — method-granularity smali editing.
//! - [`crate::signature`] — META-INF signature extract/restore.

#![warn(clippy::all)]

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
