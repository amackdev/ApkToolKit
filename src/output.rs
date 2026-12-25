//! Writing the edited APK: the tail every mutating command shares.

use crate::apk::Apk;
use crate::error::{Error, Result};
use crate::fsutil::{sibling_temp, TempFile};
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

/// Rebuild `apk` into `output`. With `sig_dir` the original signatures (META-INF and the v2/v3 signing block) saved there are put
/// back; without it the output is unsigned. Returns whether signatures were restored.
///
/// The APK is built in a temporary file next to `output` and moved into place only when complete, so a failure never leaves a
/// half-written `output`; the temporary file is removed on every path.
pub fn write_apk(apk: &mut Apk, output: &str, sig_dir: Option<&str>) -> Result<bool> {
    let output_path = Path::new(output);
    let temp = sibling_temp(output_path, "build");
    let cleanup = TempFile(temp.clone());
    {
        let mut out_file = File::create(&temp).map_err(Error::Io)?;
        apk.rebuild(&mut out_file).map_err(|e| Error::Rebuild(error_chain(&e)))?;
        out_file.flush().map_err(Error::Io)?;
    }
    match sig_dir {
        Some(dir) => {
            // restore_signatures builds the final file itself; `cleanup` removes our intermediate one afterwards
            crate::signature::restore_signatures(&temp, dir, output_path)?;
            drop(cleanup);
            Ok(true)
        }
        None => {
            fs::rename(&temp, output_path).map_err(Error::Io)?;
            std::mem::forget(cleanup);
            Ok(false)
        }
    }
}

/// How a command should describe the result: signatures restored, or not signed at all.
pub fn signature_note(restored: bool) -> &'static str {
    if restored {
        "signatures restored"
    } else {
        "unsigned, no signatures"
    }
}

/// `e` and everything under it, joined: "cannot write the APK: No space left on device (os error 28)".
pub fn error_chain(e: &dyn std::error::Error) -> String {
    let mut out = e.to_string();
    let mut cur = e.source();
    while let Some(c) = cur {
        let part = c.to_string();
        if !out.ends_with(&part) {
            out.push_str(": ");
            out.push_str(&part);
        }
        cur = c.source();
    }
    out
}
