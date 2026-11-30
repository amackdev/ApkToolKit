//! ApkToolKit library: patch APKs in place without full extraction.
//!
//! The library exposes smali editing, APK rebuild, and signature handling
//! as a public API. The CLI binary lives in `src/bin/main.rs`.
//!
//! # Library entry points
//!
//! - [`crate::commands::run`] — run a parsed CLI command from library code.
//! - [`crate::core::smali_patcher`] — smali method patching (replace body,
//!   replace text, insert/remove lines, append method).
//! - [`crate::core::signature_handler`] — META-INF signature extract/restore.
//! - [`crate::pipeline::patch_flow`] — patch pipeline orchestration.

#![warn(clippy::all)]

pub mod cli;
pub mod commands;
pub mod core;
pub mod error;
pub mod pipeline;

#[cfg(feature = "gui")]
pub mod gui;

/// Re-export the error [`Result`] type for convenience.
pub use error::Result;
