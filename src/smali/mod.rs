//! Built-in smali editing library.
//!
//! A [`Smali`] value holds one class's smali text and exposes method-granularity
//! edits (replace body, scoped sed, insert/remove lines, append). Export a
//! class from an APK, edit it, then inject it back — no full extract/repack
//! cycle, no temporary smali directory.
//!
//! # Example
//!
//! ```no_run
//! use apktoolkit::{apk::Apk, smali::Smali, error::Result};
//!
//! fn patch(apk_path: &str, out: &str) -> Result<()> {
//!     let mut apk = Apk::open(apk_path)?;
//!     let mut smali = Smali::export(&mut apk, "com.android.systemui.StatusBar")?;
//!     smali.patch_method("onCreate", "const/4 v0, 0x1\nreturn v0")?;
//!     smali.inject_into(&mut apk, "com.android.systemui.StatusBar")?;
//!     let mut out = std::fs::File::create(out)?;
//!     apk.rebuild(&mut out)?;
//!     Ok(())
//! }
//! ```

use crate::apk::Apk;
use crate::error::Result;

pub mod patcher;

/// One class's smali text, editable at method granularity.
pub struct Smali {
    text: String,
}

impl Smali {
    /// Export `class` from `apk` into a new editable [`Smali`].
    pub fn export(apk: &mut Apk, class: &str) -> Result<Self> {
        let text =
            apkscope_core::smali::export_class_from(apk.inner_mut(), class)
                .map_err(|e| crate::error::Error::Other(format!("Smali export error for {class}: {e}")))?;
        Ok(Smali { text })
    }

    /// Create a [`Smali`] from already-obtained smali text (e.g. read from a file).
    pub fn from_text(text: String) -> Self {
        Self { text }
    }

    /// Replace the body of `method_name` with `new_body`.
    ///
    /// `new_body` is the instructions between `.method` and `.end method`
    /// (the wrapper lines are added automatically).
    pub fn patch_method(&mut self, method_name: &str, new_body: &str) -> Result<()> {
        self.text = patcher::replace_method_body(&self.text, method_name, new_body)
            .map_err(|e| crate::error::Error::Other(e))?;
        Ok(())
    }

    /// Replace `old` with `new` inside `method_name`'s body only.
    pub fn replace_text(&mut self, method_name: &str, old: &str, new: &str) -> Result<()> {
        self.text = patcher::replace_text_in_method(&self.text, method_name, old, new)
            .map_err(|e| crate::error::Error::Other(e))?;
        Ok(())
    }

    /// Insert `text` after the first line in `method_name` containing `anchor`.
    pub fn insert_after(&mut self, method_name: &str, anchor: &str, text: &str) -> Result<()> {
        self.text = patcher::insert_after_line(&self.text, method_name, anchor, text)
            .map_err(|e| crate::error::Error::Other(e))?;
        Ok(())
    }

    /// Insert `text` before the first line in `method_name` containing `anchor`.
    pub fn insert_before(&mut self, method_name: &str, anchor: &str, text: &str) -> Result<()> {
        self.text = patcher::insert_before_line(&self.text, method_name, anchor, text)
            .map_err(|e| crate::error::Error::Other(e))?;
        Ok(())
    }

    /// Remove all lines in `method_name` whose trimmed content contains `pattern`.
    pub fn remove_lines(&mut self, method_name: &str, pattern: &str) -> Result<()> {
        self.text = patcher::remove_lines_matching(&self.text, method_name, pattern)
            .map_err(|e| crate::error::Error::Other(e))?;
        Ok(())
    }

    /// Append a new method to the class.
    ///
    /// `method_decl` is the full `.method ...` declaration line; `body` is the
    /// method body without `.method`/`.end method`.
    pub fn append_method(&mut self, method_decl: &str, body: &str) -> Result<()> {
        self.text = patcher::append_method(&self.text, method_decl, body)
            .map_err(|e| crate::error::Error::Other(e))?;
        Ok(())
    }

    /// The current smali text.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Replace `old` with `new` everywhere in the class smali text (like
    /// `sed -i 's/old/new/g'`), including `.field` declarations and
    /// annotations — not just method bodies.
    pub fn replace_text_all(&mut self, old: &str, new: &str) -> Result<()> {
        let mut result = String::with_capacity(self.text.len());
        for line in self.text.lines() {
            result.push_str(&line.replace(old, new));
            result.push('\n');
        }
        self.text = result;
        Ok(())
    }

    /// Check whether the class contains `method_name`.
    pub fn has_method(&self, method_name: &str) -> bool {
        patcher::has_method(&self.text, method_name)
    }

    /// Extract just one method's smali text (from `.method` to `.end method`
    /// inclusive).
    pub fn extract_method(&self, method_name: &str) -> Option<String> {
        let start = patcher::find_method_line(&self.text, method_name)?;
        let end = patcher::find_method_end(&self.text, start)?;
        let lines: Vec<&str> = self.text.lines().collect();
        Some(lines[start..=end].join("\n"))
    }

    /// Inject this smali back into `apk` as `class`.
    pub fn inject_into(&self, apk: &mut Apk, class: &str) -> Result<()> {
        let classes = apk.classes()?;
        classes
            .set_text(&self.text)
            .map_err(|e| crate::error::Error::Other(format!("Failed to set smali text for {class}: {e}")))?;
        Ok(())
    }

    /// Inject this smali into DEX index `idx` of `apk` (used when adding a
    /// class to an existing DEX with free capacity).
    pub fn inject_into_dex(&self, apk: &mut Apk, idx: usize) -> Result<()> {
        let classes = apk.classes()?;
        classes
            .set_text_in(idx, &self.text)
            .map_err(|e| crate::error::Error::Other(format!("Failed to add smali to DEX {idx}: {e}")))?;
        Ok(())
    }
}

/// Assemble edited smali `sources` into a new DEX file of `version`.
pub fn assemble(sources: &[&str], version: [u8; 3]) -> Result<Vec<u8>> {
    apkscope_core::smali::assemble(sources, version)
        .map_err(|e| crate::error::Error::Other(format!("Smali assemble error: {e}")))
}

/// Round-trippable smali of one class from an APK path.
pub fn export_class(path: &str, class: &str) -> Result<String> {
    let mut apk = Apk::open(path)?;
    let smali = Smali::export(&mut apk, class)?;
    Ok(smali.text().to_string())
}

/// List every class name defined in the APK at `path`.
pub fn list_classes(path: &str) -> Result<Vec<String>> {
    let mut apk = Apk::open(path)?;
    let dex_entries = apk.dex()?;
    let mut classes = Vec::new();
    for (_dex_name, dex_bytes) in &dex_entries {
        let dex = apkscope_core::dex::Dex::parse(dex_bytes)
            .map_err(|e| crate::error::Error::Other(format!("DEX parse error: {e}")))?;
        for c in 0..dex.class_count {
            let desc = dex.class_descriptor(c).map_err(|e| {
                crate::error::Error::Other(format!("Class descriptor error: {e}"))
            })?;
            let desc_str = apkscope_core::dex::descriptor(&desc);
            let java_name = desc_str
                .trim_start_matches('L')
                .trim_end_matches(';')
                .replace('/', ".");
            classes.push(java_name);
        }
    }
    classes.sort();
    classes.dedup();
    Ok(classes)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLASS: &str = ".class public Lcom/example/Foo;\n.super Ljava/lang/Object;\n.method public constructor()V\n    return-void\n.end method\n.method public isEnabled()Z\n    const/4 v0, 0x1\n    return v0\n.end method\n";

    #[test]
    fn patch_method_replaces_body() {
        let mut smali = Smali { text: CLASS.to_string() };
        assert!(smali.patch_method("isEnabled", "const/4 v0, 0x0\nreturn v0").is_ok());
        assert!(smali.text().contains("const/4 v0, 0x0"));
        assert!(!smali.text().contains("const/4 v0, 0x1"));
    }

    #[test]
    fn replace_text_scoped_to_method() {
        let mut smali = Smali { text: CLASS.to_string() };
        assert!(smali.replace_text("isEnabled", "0x1", "0x0").is_ok());
        assert!(smali.text().contains("const/4 v0, 0x0"));
    }

    #[test]
    fn extract_method_returns_wrapper() {
        let smali = Smali { text: CLASS.to_string() };
        let m = smali.extract_method("isEnabled").unwrap();
        assert!(m.contains(".method public isEnabled()Z"));
        assert!(m.contains(".end method"));
    }

    #[test]
    fn remove_lines_matching_drops_lines() {
        let mut smali = Smali { text: CLASS.to_string() };
        assert!(smali.remove_lines("isEnabled", "const/4").is_ok());
        assert!(!smali.text().contains("const/4"));
    }
}
