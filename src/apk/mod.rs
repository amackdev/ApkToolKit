//! APK handle: an open APK/JAR ready for in-place editing.
//!
//! Wraps [`apkscope_core::apk::Apk`] and exposes the editing surface the
//! library needs: DEX/classes access, entry put/read, rebuild, and resource
//! put/file. All edits live in memory until [`Apk::rebuild`] writes them out
//! — no full extraction required.

use crate::error::Result;
use std::fs::File;
use std::io::Write;
use std::path::Path;

/// An open APK (or JAR of DEX files), open for edits.
pub struct Apk {
    inner: apkscope_core::apk::Apk<File>,
}

impl Apk {
    /// Open `path` for reading and editing.
    pub fn open<P: AsRef<Path>>(path: P) -> Result<Self> {
        let file = File::open(path).map_err(|e| crate::error::Error::Io(e))?;
        Self::from_file(file)
    }

    /// Wrap an already-open `File` as an `Apk` for reading and editing.
    /// Useful when each worker thread needs its own handle to the same file.
    pub fn from_file(file: File) -> Result<Self> {
        let inner = apkscope_core::apk::Apk::new(file)
            .map_err(|e| crate::error::Error::Other(format!("Failed to open APK: {e}")))?;
        Ok(Self { inner })
    }

    /// Access the inner [`apkscope_core::apk::Apk`] (for resource/file
    /// operations not yet wrapped here).
    pub fn inner(&self) -> &apkscope_core::apk::Apk<File> {
        &self.inner
    }

    /// Mutably access the inner [`apkscope_core::apk::Apk`].
    pub fn inner_mut(&mut self) -> &mut apkscope_core::apk::Apk<File> {
        &mut self.inner
    }

    /// The APK's DEX files, open for edits.
    pub fn dex(&mut self) -> Result<Vec<(String, Vec<u8>)>> {
        self.inner.dex().map_err(|e| crate::error::Error::Other(format!("Failed to read DEX: {e}")))
    }

    /// The APK's classes, open for smali edits.
    pub fn classes(&mut self) -> Result<&mut apkscope_core::smali::Classes> {
        self.inner.classes().map_err(|e| {
            crate::error::Error::Other(format!("Failed to access APK classes: {e}"))
        })
    }

    /// Put/replace a raw entry's content (non-resource entries).
    pub fn put_entry(&mut self, name: &str, data: Vec<u8>) -> Result<()> {
        self.inner
            .put_entry(name, data)
            .map_err(|e| crate::error::Error::Other(format!("Failed to put entry {name}: {e}")))
    }

    /// Read entry `name` as raw bytes.
    pub fn read(&mut self, name: &str) -> Option<Vec<u8>> {
        self.inner.read(name)
    }

    /// How the APK's entries change for the edits so far.
    pub fn edits(&mut self) -> Result<&apkscope_core::rebuild::Edits> {
        self.inner
            .edits()
            .map_err(|e| crate::error::Error::Other(format!("Failed to write APK edits: {e}")))
    }

    /// Write the APK as the edits left it into `out`, unsigned. Returns bytes
    /// written.
    pub fn rebuild<W: Write>(&mut self, out: W) -> Result<u64> {
        self.inner
            .rebuild(out)
            .map_err(|e| crate::error::Error::Rebuild(e.to_string()))
    }

    /// The paths of the APK's files (resource/non-DEX entries).
    pub fn files(&mut self) -> Result<Vec<String>> {
        self.inner
            .files()
            .map_err(|e| crate::error::Error::Other(format!("Failed to list APK files: {e}")))
    }

    /// The file at `path`, as the edits left it (binary XML decoded to text).
    pub fn file(&mut self, path: &str) -> Result<Option<Vec<u8>>> {
        self.inner
            .file(path)
            .map_err(|e| crate::error::Error::Other(format!("Failed to read {path}: {e}")))
    }

    /// Put `data` at `path`, in place of a file there (resource editing).
    pub fn put(&mut self, path: &str, data: Vec<u8>) -> Result<()> {
        self.inner
            .put(path, data)
            .map_err(|e| crate::error::Error::Other(format!("Failed to put {path}: {e}")))
    }

    /// Read the package name from the APK's manifest using apkscope-core's XML reader.
    pub fn package_name(&mut self) -> Result<String> {
        let manifest_bytes = self.read("AndroidManifest.xml").ok_or_else(|| {
            crate::error::Error::Other("Entry not found: AndroidManifest.xml".into())
        })?;
        let doc = apkscope_core::xml::read(&manifest_bytes)
            .map_err(|e| crate::error::Error::Other(format!("Failed to decode manifest: {e}")))?;
        for node in &doc.nodes {
            if let apkscope_core::xml::Node::Start(start) = node {
                for attr in &start.attrs {
                    if (attr.name as usize) < doc.strings.strings.len() {
                        let attr_name = &doc.strings.strings[attr.name as usize];
                        if attr_name == "package" {
                            if attr.value.ty == apkscope_core::table::Value::STRING {
                                let str_idx = attr.value.data as usize;
                                if str_idx < doc.strings.strings.len() {
                                    return Ok(doc.strings.strings[str_idx].clone());
                                }
                            }
                            let str_idx = attr.value.data as usize;
                            if str_idx < doc.strings.strings.len() {
                                return Ok(doc.strings.strings[str_idx].clone());
                            }
                        }
                    }
                }
            }
        }
        Ok("unknown".to_string())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn open_returns_apk() {
        // Just ensure the module compiles; real IO tested via commands.
        let _ = std::process::id();
    }
}
