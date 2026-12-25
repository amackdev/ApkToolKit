//! Filesystem helpers shared by the commands.
//!
//! Names that come out of an APK (entry names, resource paths) or out of a DEX file (class names) are attacker-controlled: an entry
//! called `res/../../../home/user/.bashrc` must not be able to write outside the directory the user asked for. Every place that
//! builds an output path from such a name goes through [`safe_join`].

use crate::error::{Error, Result};
use std::fs;
use std::path::{Path, PathBuf};

/// Join `name`, a path from inside an archive or DEX file, onto `base`, refusing anything that could leave `base`.
///
/// `/` and `\` both separate components (archives written on Windows use `\`). Empty and `.` components are ignored. Refused with
/// [`Error::UnsafePath`]: a `..` component, an absolute path (leading `/` or `\`), a Windows drive or UNC prefix (`C:`), a NUL
/// byte, and a name with no component at all.
pub fn safe_join(base: &Path, name: &str) -> Result<PathBuf> {
    let unsafe_name = |why: &str| Error::UnsafePath(format!("{name:?}: {why}"));
    if name.contains('\0') {
        return Err(unsafe_name("contains a NUL byte"));
    }
    if name.starts_with('/') || name.starts_with('\\') {
        return Err(unsafe_name("is an absolute path"));
    }
    let mut out = base.to_path_buf();
    let mut components = 0usize;
    for part in name.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => return Err(unsafe_name("has a '..' component")),
            p if p.contains(':') => return Err(unsafe_name("has a drive or stream marker ':'")),
            p => {
                out.push(p);
                components += 1;
            }
        }
    }
    if components == 0 {
        return Err(unsafe_name("is empty"));
    }
    Ok(out)
}

/// [`safe_join`] for batch commands: an unsafe name is reported on stderr and skipped (`None`), so one hostile entry does not
/// stop the extraction of the rest of the archive.
pub fn safe_join_or_warn(command: &str, base: &Path, name: &str) -> Option<PathBuf> {
    match safe_join(base, name) {
        Ok(p) => Some(p),
        Err(e) => {
            eprintln!("{command}: skipping unsafe entry name, {e}");
            None
        }
    }
}

/// A path next to `target` for a temporary file, unique to this process and purpose.
pub fn sibling_temp(target: &Path, purpose: &str) -> PathBuf {
    let mut name = target.as_os_str().to_owned();
    name.push(format!(".{purpose}-{}.tmp", std::process::id()));
    PathBuf::from(name)
}

/// Removes its file when dropped, unless forgotten: temporary files must not outlive a failed command.
pub struct TempFile(pub PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn join(name: &str) -> Result<PathBuf> {
        safe_join(Path::new("/out"), name)
    }

    #[test]
    fn ordinary_names_stay_below_the_base() {
        assert_eq!(join("a/b/c.txt").unwrap(), Path::new("/out/a/b/c.txt"));
        assert_eq!(join("res/values/strings.xml").unwrap(), Path::new("/out/res/values/strings.xml"));
        assert_eq!(join("com/foo/Bar$Inner.smali").unwrap(), Path::new("/out/com/foo/Bar$Inner.smali"));
        assert_eq!(join("lib/arm64-v8a/libx.so").unwrap(), Path::new("/out/lib/arm64-v8a/libx.so"));
    }

    #[test]
    fn redundant_separators_and_dots_are_harmless() {
        assert_eq!(join("./a//b/./c").unwrap(), Path::new("/out/a/b/c"));
        assert_eq!(join("a/b/").unwrap(), Path::new("/out/a/b"));
        assert_eq!(join("a\\b\\c").unwrap(), Path::new("/out/a/b/c"));
    }

    #[test]
    fn parent_components_are_refused() {
        for bad in ["..", "../x", "a/../x", "a/b/../../../x", "a/..", "META-INF/../../x", "a\\..\\..\\x", "res/..\\..\\x"] {
            assert!(matches!(join(bad), Err(Error::UnsafePath(_))), "{bad:?} must be refused");
        }
    }

    #[test]
    fn absolute_and_drive_paths_are_refused() {
        for bad in ["/etc/passwd", "\\windows\\system32", "C:\\x", "C:/x", "c:x", "\\\\server\\share\\x", "a/C:/x", "stream:name"] {
            assert!(matches!(join(bad), Err(Error::UnsafePath(_))), "{bad:?} must be refused");
        }
    }

    #[test]
    fn nul_and_empty_names_are_refused() {
        for bad in ["", ".", "./", "//", "a\0b", "\0"] {
            assert!(matches!(join(bad), Err(Error::UnsafePath(_))), "{bad:?} must be refused");
        }
    }

    #[test]
    fn dots_inside_a_component_are_fine() {
        assert_eq!(join("a/..b/c..d/e...").unwrap(), Path::new("/out/a/..b/c..d/e..."));
        assert_eq!(join(".hidden/x").unwrap(), Path::new("/out/.hidden/x"));
    }

    #[test]
    fn the_result_never_escapes_the_base() {
        // property check over generated names: whenever safe_join accepts, the result is under the base
        let parts = ["a", "..", ".", "", "b", "c:", "\\", "/", "x.y", "..z"];
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        for _ in 0..5000 {
            let mut name = String::new();
            for _ in 0..1 + (seed % 6) {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                name.push_str(parts[(seed % parts.len() as u64) as usize]);
                name.push(['/', '\\', ' '][(seed >> 8) as usize % 3]);
            }
            if let Ok(p) = join(&name) {
                assert!(p.starts_with("/out"), "{name:?} -> {p:?}");
                assert!(!p.components().any(|c| matches!(c, std::path::Component::ParentDir)), "{name:?} -> {p:?}");
            }
        }
    }
}
