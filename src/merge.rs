//! Merging split APKs (what `bundletool` produces, and `.apks`/`.xapk`/`.apkm` archives hold) into one installable APK.
//!
//! A split set is a *base* APK plus *config* splits (native libraries per ABI, resources per density or language) and optionally
//! *feature* splits (extra code). Android installs the set together; a single APK needs everything folded into the base:
//!
//! * `lib/`, `assets/` and `res/` files the base lacks are copied over (the base wins when both have a file);
//! * the splits' `resources.arsc` values for configurations the base lacks (`hdpi`, `de`, ...) are added to the base's table;
//! * a feature split's `classes*.dex` are appended under the next free name;
//! * the manifest loses `isSplitRequired`, `requiredSplitTypes` and `splitTypes` and the `com.android.vending.splits*` metadata,
//!   without which Android refuses a base APK on its own.
//!
//! Everything read from the archives is untrusted: entry names are used only as keys, sizes are capped, nothing is written to disk
//! until the result is built.

use crate::error::{Error, Result};
use apkscope_core::table::{self, Chunk, EntryValue, Value};
use apkscope_core::xml::{self, Node};
use std::collections::BTreeMap;
use std::io::{Cursor, Read};

/// Upper bound for one APK taken out of a bundle, and for all of them together. A bundle claiming more is refused (zip bomb).
const MAX_APK_BYTES: u64 = 2 << 30;
const MAX_TOTAL_BYTES: u64 = 4 << 30;
const MAX_APKS: usize = 512;

/// One APK of the set, in memory.
pub struct SplitApk {
    pub name: String,
    pub bytes: Vec<u8>,
    /// Where it was read from, when it is a file of its own (not inside a bundle).
    pub path: Option<std::path::PathBuf>,
}

/// What a split's manifest says about the split.
#[derive(Debug, Default, PartialEq)]
pub struct SplitInfo {
    /// The `split` attribute: the split's name; `None` for the base.
    pub split: Option<String>,
    /// `configForSplit`: set for a configuration split of that split ("" = of the base).
    pub config_for: Option<String>,
    pub is_feature: bool,
}

/// What a merge did, for the report.
#[derive(Debug, Default)]
pub struct MergeStats {
    pub files_added: usize,
    pub files_conflicting: usize,
    pub dex_added: usize,
    pub values_added: usize,
    pub values_skipped: usize,
    pub warnings: Vec<String>,
}

// ---------- reading the set ----------

/// The APKs of a set given as a directory or as a ZIP bundle (`.apks`, `.xapk`, `.apkm`, `.zip`).
pub fn read_set(path: &str) -> Result<Vec<SplitApk>> {
    let meta = std::fs::metadata(path).map_err(Error::Io)?;
    let mut out = Vec::new();
    let mut total = 0u64;
    if meta.is_dir() {
        let mut names: Vec<_> = std::fs::read_dir(path)
            .map_err(Error::Io)?
            .filter_map(|e| e.ok())
            .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("apk")))
            .collect();
        names.sort();
        for p in names {
            let size = std::fs::metadata(&p).map_err(Error::Io)?.len();
            take_budget(&mut total, size, &p.display().to_string())?;
            out.push(SplitApk { name: p.file_name().unwrap_or_default().to_string_lossy().into_owned(), bytes: std::fs::read(&p).map_err(Error::Io)?, path: Some(p.clone()) });
        }
    } else {
        let mut zip = zip::ZipArchive::new(std::fs::File::open(path).map_err(Error::Io)?)
            .map_err(|e| Error::Other(format!("{path}: not a ZIP bundle: {e}")))?;
        for i in 0..zip.len() {
            let mut e = zip.by_index(i).map_err(|e| Error::Other(format!("{path}: {e}")))?;
            if e.is_dir() || !e.name().to_ascii_lowercase().ends_with(".apk") {
                continue;
            }
            let name = e.name().rsplit(['/', '\\']).next().unwrap_or("").to_string();
            take_budget(&mut total, e.size(), e.name())?;
            let mut bytes = Vec::with_capacity(e.size() as usize);
            // bound the read by the budget, not by the size the header claims
            (&mut e).take(MAX_APK_BYTES + 1).read_to_end(&mut bytes).map_err(Error::Io)?;
            if bytes.len() as u64 > MAX_APK_BYTES {
                return Err(Error::Other(format!("{}: larger than the {} byte limit", e.name(), MAX_APK_BYTES)));
            }
            out.push(SplitApk { name, bytes, path: None });
        }
    }
    if out.is_empty() {
        return Err(Error::Other(format!("{path}: no .apk files found")));
    }
    if out.len() > MAX_APKS {
        return Err(Error::Other(format!("{path}: {} APKs, more than the limit of {MAX_APKS}", out.len())));
    }
    Ok(out)
}

fn take_budget(total: &mut u64, size: u64, what: &str) -> Result<()> {
    if size > MAX_APK_BYTES {
        return Err(Error::Other(format!("{what}: {size} bytes is over the {MAX_APK_BYTES} byte limit")));
    }
    *total += size;
    if *total > MAX_TOTAL_BYTES {
        return Err(Error::Other(format!("the set is over the {MAX_TOTAL_BYTES} byte limit")));
    }
    Ok(())
}

// ---------- manifest ----------

fn attr_name<'a>(doc: &'a xml::Document, name: u32) -> &'a str {
    doc.strings.strings.get(name as usize).map_or("", String::as_str)
}

/// The string value of an attribute (as written, or from the typed value).
fn attr_string(doc: &xml::Document, a: &xml::Attribute) -> Option<String> {
    let idx = if a.raw != xml::NONE { a.raw } else if a.value.ty == Value::STRING { a.value.data } else { return None };
    doc.strings.strings.get(idx as usize).cloned()
}

/// Read what the manifest says about the split.
pub fn split_info(manifest: &[u8]) -> Result<SplitInfo> {
    let doc = xml::read(manifest).map_err(|e| Error::Other(format!("bad AndroidManifest.xml: {e}")))?;
    let mut info = SplitInfo::default();
    let Some(start) = doc.nodes.iter().find_map(|n| match n {
        Node::Start(s) if attr_name(&doc, s.name) == "manifest" => Some(s),
        _ => None,
    }) else {
        return Err(Error::Other("AndroidManifest.xml has no <manifest> element".into()));
    };
    for a in &start.attrs {
        match attr_name(&doc, a.name) {
            "split" => info.split = attr_string(&doc, a),
            "configForSplit" => info.config_for = Some(attr_string(&doc, a).unwrap_or_default()),
            "isFeatureSplit" => info.is_feature = a.value.data != 0,
            _ => {}
        }
    }
    Ok(info)
}

const DROP_ATTRS: [&str; 3] = ["isSplitRequired", "requiredSplitTypes", "splitTypes"];
const DROP_META: [&str; 2] = ["com.android.vending.splits", "com.android.vending.splits.required"];

/// The base manifest with everything that makes Android wait for the other splits removed. Returns the new bytes and how many
/// attributes and elements were dropped.
pub fn clean_manifest(manifest: &[u8]) -> Result<(Vec<u8>, usize)> {
    let mut doc = xml::read(manifest).map_err(|e| Error::Other(format!("bad AndroidManifest.xml: {e}")))?;
    let mut dropped = 0usize;

    // attributes
    let names: Vec<String> = doc.strings.strings.clone();
    for node in &mut doc.nodes {
        if let Node::Start(s) = node {
            let before = s.attrs.len();
            s.attrs.retain(|a| !DROP_ATTRS.contains(&names.get(a.name as usize).map_or("", String::as_str)));
            if s.attrs.len() != before {
                dropped += before - s.attrs.len();
                // the id/class/style indices point into the attribute list, which just changed
                let find = |what: &str| s.attrs.iter().position(|a| a.ns == xml::NONE && names.get(a.name as usize).is_some_and(|n| n == what)).map_or(0, |p| p as u16 + 1);
                s.id_index = find("id");
                s.class_index = find("class");
                s.style_index = find("style");
            }
        }
    }

    // <meta-data android:name="com.android.vending.splits..."> elements, with their end tags
    let mut out: Vec<Node> = Vec::with_capacity(doc.nodes.len());
    let mut skip_depth = 0usize;
    for node in std::mem::take(&mut doc.nodes) {
        if skip_depth > 0 {
            match &node {
                Node::Start(_) => skip_depth += 1,
                Node::End(_) => skip_depth -= 1,
                _ => {}
            }
            continue;
        }
        if let Node::Start(s) = &node {
            if names.get(s.name as usize).is_some_and(|n| n == "meta-data")
                && s.attrs.iter().any(|a| names.get(a.name as usize).is_some_and(|n| n == "name") && attr_string_in(&names, a).is_some_and(|v| DROP_META.contains(&v.as_str())))
            {
                skip_depth = 1;
                dropped += 1;
                continue;
            }
        }
        out.push(node);
    }
    doc.nodes = out;
    Ok((xml::write(&doc), dropped))
}

fn attr_string_in(names: &[String], a: &xml::Attribute) -> Option<String> {
    let idx = if a.raw != xml::NONE { a.raw } else if a.value.ty == Value::STRING { a.value.data } else { return None };
    names.get(idx as usize).cloned()
}

// ---------- resources ----------

/// Add to `base` every value of `split` for a configuration `base` does not have. Strings are re-interned into the base's pool.
/// A value that cannot be moved safely (styled text, a resource the base does not define) is counted as skipped.
pub fn merge_tables(base: &mut table::Table, split: &table::Table, stats: &mut MergeStats) {
    for sp in &split.packages {
        let Some(bi) = base.packages.iter().position(|p| p.id == sp.id) else {
            stats.warnings.push(format!("package {:#04x} of a split is not in the base: its resources were not merged", sp.id));
            continue;
        };
        for chunk in &sp.chunks {
            let Chunk::Type(t) = chunk else { continue };
            for (index, entry) in t.entries.iter().enumerate() {
                let Some(entry) = entry else { continue };
                let id = (sp.id << 24) | (u32::from(t.id) << 16) | index as u32;
                if base.packages[bi].get(id, &t.config).is_some() {
                    continue; // the base wins
                }
                let Some(value) = remap(&entry.value, split, &mut base.strings) else {
                    stats.values_skipped += 1;
                    continue;
                };
                match base.packages[bi].set(id, &t.config, value) {
                    Ok(()) => stats.values_added += 1,
                    Err(_) => stats.values_skipped += 1,
                }
            }
        }
    }
}

/// `value` with its string references moved from the split's global pool into `into`. `None` for styled text.
fn remap(value: &EntryValue, from: &table::Table, into: &mut table::StringPool) -> Option<EntryValue> {
    let one = |v: &Value, into: &mut table::StringPool| -> Option<Value> {
        if v.ty != Value::STRING {
            return Some(*v);
        }
        let i = v.data as usize;
        if i < from.strings.styles.len() {
            return None; // markup spans name strings of the split's own pool
        }
        let s = from.strings.strings.get(i)?;
        Some(Value { ty: v.ty, data: into.intern(s) })
    };
    Some(match value {
        EntryValue::Simple(v) => EntryValue::Simple(one(v, into)?),
        EntryValue::Complex { parent, map } => {
            let mut m = Vec::with_capacity(map.len());
            for (k, v) in map {
                m.push((*k, one(v, into)?));
            }
            EntryValue::Complex { parent: *parent, map: m }
        }
    })
}

// ---------- the merge ----------

/// Names never copied from a split into the base.
fn skip_entry(name: &str) -> bool {
    name.ends_with('/')
        || name.starts_with("META-INF/")
        || name == "AndroidManifest.xml"
        || name == "resources.arsc"
        || name == "stamp-cert-sha256"
        || name.contains('\0')
}

/// Merge `splits` into `base`. Returns the new content of every entry that changed: `Some(bytes)` to put, keyed by entry name.
pub fn merge(base: &SplitApk, splits: &[&SplitApk]) -> Result<(BTreeMap<String, Vec<u8>>, MergeStats)> {
    let mut stats = MergeStats::default();
    let mut puts: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut base_zip = zip::ZipArchive::new(Cursor::new(&base.bytes[..])).map_err(|e| Error::Other(format!("{}: {e}", base.name)))?;

    let read_named = |z: &mut zip::ZipArchive<Cursor<&[u8]>>, name: &str| -> Option<Vec<u8>> {
        let mut e = z.by_name(name).ok()?;
        let mut v = Vec::new();
        e.read_to_end(&mut v).ok()?;
        Some(v)
    };

    let manifest = read_named(&mut base_zip, "AndroidManifest.xml").ok_or_else(|| Error::Other(format!("{}: no AndroidManifest.xml", base.name)))?;
    let (clean, dropped) = clean_manifest(&manifest)?;
    if dropped > 0 {
        puts.insert("AndroidManifest.xml".into(), clean);
    }

    let mut have: std::collections::BTreeSet<String> = base_zip.file_names().map(str::to_owned).collect();
    let mut next_dex = have.iter().filter(|n| crate::dexfix::is_dex_name(n)).count().max(1) + 1;

    let mut base_table = match read_named(&mut base_zip, "resources.arsc") {
        Some(b) => Some(table::read(&b).map_err(|e| Error::Other(format!("{}: bad resources.arsc: {e}", base.name)))?),
        None => None,
    };
    let mut table_changed = false;

    for split in splits {
        let mut z = match zip::ZipArchive::new(Cursor::new(&split.bytes[..])) {
            Ok(z) => z,
            Err(e) => {
                stats.warnings.push(format!("{}: not readable, skipped ({e})", split.name));
                continue;
            }
        };
        let info = match read_named(&mut z, "AndroidManifest.xml").map(|m| split_info(&m)) {
            Some(Ok(i)) => i,
            _ => {
                stats.warnings.push(format!("{}: no usable manifest, skipped", split.name));
                continue;
            }
        };

        let names: Vec<String> = z.file_names().map(str::to_owned).collect();
        for name in names {
            if skip_entry(&name) {
                continue;
            }
            // a feature split brings code; its dex files are renamed, a config split has none to add
            if crate::dexfix::is_dex_name(&name) {
                if info.is_feature {
                    if let Some(bytes) = read_named(&mut z, &name) {
                        let new = format!("classes{next_dex}.dex");
                        next_dex += 1;
                        puts.insert(new.clone(), bytes);
                        have.insert(new);
                        stats.dex_added += 1;
                    }
                }
                continue;
            }
            if have.contains(&name) {
                stats.files_conflicting += 1;
                continue;
            }
            let Some(bytes) = read_named(&mut z, &name) else { continue };
            have.insert(name.clone());
            puts.insert(name, bytes);
            stats.files_added += 1;
        }

        if let (Some(bt), Some(bytes)) = (base_table.as_mut(), read_named(&mut z, "resources.arsc")) {
            match table::read(&bytes) {
                Ok(st) => {
                    let before = stats.values_added;
                    merge_tables(bt, &st, &mut stats);
                    table_changed |= stats.values_added != before;
                }
                Err(e) => stats.warnings.push(format!("{}: bad resources.arsc, its resources were not merged ({e})", split.name)),
            }
        }
    }
    if table_changed {
        if let Some(bt) = &base_table {
            puts.insert("resources.arsc".into(), table::write(bt));
        }
    }
    Ok((puts, stats))
}

/// Pick the base APK out of a set: the one whose manifest names no split.
pub fn pick_base(set: &[SplitApk]) -> Result<usize> {
    let mut bases = Vec::new();
    for (i, apk) in set.iter().enumerate() {
        let mut z = zip::ZipArchive::new(Cursor::new(&apk.bytes[..])).map_err(|e| Error::Other(format!("{}: {e}", apk.name)))?;
        let mut m = Vec::new();
        z.by_name("AndroidManifest.xml").map_err(|_| Error::Other(format!("{}: no AndroidManifest.xml", apk.name)))?.read_to_end(&mut m).map_err(Error::Io)?;
        if split_info(&m)?.split.is_none() {
            bases.push(i);
        }
    }
    match bases.as_slice() {
        [one] => Ok(*one),
        [] => Err(Error::Other("no base APK in the set (every manifest names a split)".into())),
        many => Err(Error::Other(format!("{} base APKs in the set ({}): pass one app's splits only", many.len(), many.iter().map(|&i| set[i].name.as_str()).collect::<Vec<_>>().join(", ")))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use apkscope_core::table::{config, Entry, Package, Spec, StringPool, Table, Type};
    use std::io::Write;

    fn pool(strings: &[&str]) -> StringPool {
        StringPool { utf8: true, sorted: false, strings: strings.iter().map(|s| s.to_string()).collect(), styles: vec![] }
    }

    /// A table with one string resource `string/greeting` (0x7f010000) whose value in each given configuration is the given text.
    fn table_with(values: &[(&str, &str)]) -> Table {
        let mut chunks = vec![Chunk::Spec(Spec { id: 1, res0: 0, res1: 0, flags: vec![0] })];
        let mut global = Vec::new();
        for (qual, text) in values {
            let cfg = if qual.is_empty() { config::default() } else { config::parse(qual).unwrap() };
            global.push(text.to_string());
            chunks.push(Chunk::Type(Type {
                id: 1,
                flags: 0,
                reserved: 0,
                config: cfg,
                entries: vec![Some(Entry { flags: 0, key: 0, value: EntryValue::Simple(Value { ty: Value::STRING, data: global.len() as u32 - 1 }) })],
            }));
        }
        Table {
            strings: StringPool { utf8: true, sorted: false, strings: global, styles: vec![] },
            packages: vec![Package { id: 0x7f, name: "p".into(), last_public_type: 1, last_public_key: 1, type_id_offset: 0, types: pool(&["string"]), keys: pool(&["greeting"]), chunks }],
        }
    }

    fn text_of(t: &Table, qual: &str) -> Option<String> {
        let cfg = if qual.is_empty() { config::default() } else { config::parse(qual).unwrap() };
        match &t.packages[0].get(0x7f01_0000, &cfg)?.value {
            EntryValue::Simple(v) if v.ty == Value::STRING => t.strings.strings.get(v.data as usize).cloned(),
            _ => None,
        }
    }

    #[test]
    fn a_split_table_adds_its_configurations_to_the_base() {
        let mut base = table_with(&[("", "hello")]);
        let split = table_with(&[("de", "hallo"), ("fr", "bonjour")]);
        let mut st = MergeStats::default();
        merge_tables(&mut base, &split, &mut st);
        assert_eq!((st.values_added, st.values_skipped), (2, 0));
        assert_eq!(text_of(&base, ""), Some("hello".into()));
        assert_eq!(text_of(&base, "de"), Some("hallo".into()));
        assert_eq!(text_of(&base, "fr"), Some("bonjour".into()));
        // the merged table survives a write/read round trip
        let again = table::read(&table::write(&base)).unwrap();
        assert_eq!(text_of(&again, "de"), Some("hallo".into()));
    }

    #[test]
    fn the_base_wins_when_both_define_a_configuration() {
        let mut base = table_with(&[("", "hello"), ("de", "base-de")]);
        let split = table_with(&[("de", "split-de")]);
        let mut st = MergeStats::default();
        merge_tables(&mut base, &split, &mut st);
        assert_eq!(st.values_added, 0);
        assert_eq!(text_of(&base, "de"), Some("base-de".into()));
    }

    #[test]
    fn a_resource_the_base_does_not_define_is_skipped_not_invented() {
        let mut base = table_with(&[("", "hello")]);
        let mut split = table_with(&[("de", "hallo")]);
        // give the split a second entry the base has no spec for
        if let Chunk::Type(t) = &mut split.packages[0].chunks[1] {
            t.entries.push(t.entries[0].clone());
        }
        let mut st = MergeStats::default();
        merge_tables(&mut base, &split, &mut st);
        assert_eq!((st.values_added, st.values_skipped), (1, 1));
    }

    #[test]
    fn styled_strings_are_skipped_rather_than_corrupted() {
        let mut base = table_with(&[("", "hello")]);
        let mut split = table_with(&[("de", "<b>hallo</b>")]);
        split.strings.styles = vec![vec![]]; // string 0 carries markup
        let mut st = MergeStats::default();
        merge_tables(&mut base, &split, &mut st);
        assert_eq!((st.values_added, st.values_skipped), (0, 1));
        assert_eq!(text_of(&base, "de"), None);
    }

    #[test]
    fn a_split_package_the_base_lacks_is_reported() {
        let mut base = table_with(&[("", "hello")]);
        let mut split = table_with(&[("de", "hallo")]);
        split.packages[0].id = 0x80;
        let mut st = MergeStats::default();
        merge_tables(&mut base, &split, &mut st);
        assert_eq!(st.values_added, 0);
        assert_eq!(st.warnings.len(), 1);
    }

    // ----- manifest -----

    fn manifest(split: Option<&str>, config_for: Option<&str>, feature: bool, with_required: bool) -> Vec<u8> {
        use xml::{Attribute, Document, End, Namespace, Source, Start};
        let mut strings: Vec<&str> = vec!["manifest", "application", "isSplitRequired", "split", "android", "http://schemas.android.com/apk/res/android", "meta-data", "name",
            "com.android.vending.splits", "keep", "configForSplit", "isFeatureSplit", "id", "x", "feat", ""];
        for extra in [split, config_for].into_iter().flatten() {
            if !strings.contains(&extra) {
                strings.push(extra);
            }
        }
        let s = |n: &str| strings.iter().position(|x| *x == n).unwrap() as u32;
        let src = Source { line: 1, comment: xml::NONE };
        let attr = |name: &str, raw: u32, ty: u8, data: u32| Attribute { ns: if name == "split" || name == "configForSplit" { xml::NONE } else { s("http://schemas.android.com/apk/res/android") }, name: s(name), raw, value: Value { ty, data } };
        let start = |name: &str, attrs: Vec<Attribute>| Node::Start(Start { source: src, ns: xml::NONE, name: s(name), id_index: 0, class_index: 0, style_index: 0, attrs });
        let end = |name: &str| Node::End(End { source: src, ns: xml::NONE, name: s(name) });
        let mut root = vec![];
        if let Some(n) = split { root.push(attr("split", s(n), Value::STRING, s(n))); }
        if let Some(n) = config_for { root.push(attr("configForSplit", s(n), Value::STRING, s(n))); }
        if feature { root.push(attr("isFeatureSplit", xml::NONE, Value::INT_BOOLEAN, 0xffff_ffff)); }
        let mut app = vec![];
        if with_required { app.push(attr("isSplitRequired", xml::NONE, Value::INT_BOOLEAN, 0xffff_ffff)); }
        let meta = |v: &str| start("meta-data", vec![attr("name", s(v), Value::STRING, s(v))]);
        let doc = Document {
            strings: pool(&strings),
            ids: vec![],
            nodes: vec![
                Node::StartNamespace(Namespace { source: src, prefix: s("android"), uri: s("http://schemas.android.com/apk/res/android") }),
                start("manifest", root),
                start("application", app),
                meta("com.android.vending.splits"), end("meta-data"),
                meta("keep"), end("meta-data"),
                end("application"),
                end("manifest"),
                Node::EndNamespace(Namespace { source: src, prefix: s("android"), uri: s("http://schemas.android.com/apk/res/android") }),
            ],
        };
        xml::write(&doc)
    }

    #[test]
    fn split_info_reads_the_split_attributes() {
        assert_eq!(split_info(&manifest(None, None, false, false)).unwrap(), SplitInfo::default());
        let i = split_info(&manifest(Some("config.de"), Some("x"), false, false)).unwrap();
        assert_eq!((i.split.as_deref(), i.config_for.as_deref(), i.is_feature), (Some("config.de"), Some("x"), false));
        assert!(split_info(&manifest(Some("feat"), None, true, false)).unwrap().is_feature);
    }

    #[test]
    fn the_manifest_loses_split_required_and_the_vending_metadata_only() {
        let (clean, dropped) = clean_manifest(&manifest(None, None, false, true)).unwrap();
        assert_eq!(dropped, 2, "one attribute, one element");
        let doc = xml::read(&clean).unwrap();
        let names = &doc.strings.strings;
        let starts: Vec<&str> = doc.nodes.iter().filter_map(|n| if let Node::Start(s) = n { Some(names[s.name as usize].as_str()) } else { None }).collect();
        assert_eq!(starts, ["manifest", "application", "meta-data"], "the unrelated meta-data stays");
        let app = doc.nodes.iter().find_map(|n| match n { Node::Start(s) if names[s.name as usize] == "application" => Some(s), _ => None }).unwrap();
        assert!(app.attrs.is_empty());
        // balanced: every Start has an End
        let (s, e) = doc.nodes.iter().fold((0, 0), |(s, e), n| match n { Node::Start(_) => (s + 1, e), Node::End(_) => (s, e + 1), _ => (s, e) });
        assert_eq!(s, e);
    }

    #[test]
    fn a_manifest_with_nothing_to_drop_is_left_alone() {
        let m = manifest(None, None, false, false);
        let (_, dropped) = clean_manifest(&m).unwrap();
        assert_eq!(dropped, 1, "only the vending meta-data");
        assert!(clean_manifest(b"garbage").is_err());
        assert!(split_info(b"").is_err());
    }

    // ----- sets -----

    fn apk(entries: &[(&str, Vec<u8>)]) -> Vec<u8> {
        let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let o = zip::write::FileOptions::default().compression_method(zip::CompressionMethod::Stored);
        for (n, d) in entries {
            w.start_file(*n, o).unwrap();
            w.write_all(d).unwrap();
        }
        w.finish().unwrap().into_inner()
    }

    fn split(name: &str, bytes: Vec<u8>) -> SplitApk {
        SplitApk { name: name.into(), bytes, path: None }
    }

    #[test]
    fn a_whole_set_merges_into_one_apk() {
        let base = split("base.apk", apk(&[
            ("AndroidManifest.xml", manifest(None, None, false, true)),
            ("resources.arsc", table::write(&table_with(&[("", "hello")]))),
            ("classes.dex", b"dex1".to_vec()),
            ("lib/arm64-v8a/libshared.so", b"base".to_vec()),
        ]));
        let abi = split("config.arm64_v8a.apk", apk(&[
            ("AndroidManifest.xml", manifest(Some("config.arm64_v8a"), Some(""), false, false)),
            ("lib/arm64-v8a/libshared.so", b"DIFFERENT".to_vec()),
            ("lib/arm64-v8a/libnew.so", b"new".to_vec()),
            ("META-INF/CERT.RSA", b"sig".to_vec()),
        ]));
        let lang = split("config.de.apk", apk(&[
            ("AndroidManifest.xml", manifest(Some("config.de"), Some(""), false, false)),
            ("resources.arsc", table::write(&table_with(&[("de", "hallo")]))),
            ("res/raw/de.txt", b"deutsch".to_vec()),
        ]));
        let feat = split("feat.apk", apk(&[
            ("AndroidManifest.xml", manifest(Some("feat"), None, true, false)),
            ("classes.dex", b"dex2".to_vec()),
        ]));
        let (puts, st) = merge(&base, &[&abi, &lang, &feat]).unwrap();

        assert_eq!(puts.get("lib/arm64-v8a/libnew.so").map(Vec::as_slice), Some(&b"new"[..]));
        assert!(!puts.contains_key("lib/arm64-v8a/libshared.so"), "the base's file is kept");
        assert_eq!(st.files_conflicting, 1);
        assert_eq!(puts["res/raw/de.txt"], b"deutsch");
        assert!(!puts.keys().any(|k| k.starts_with("META-INF/")), "split signatures are not copied");
        assert_eq!(puts["classes2.dex"], b"dex2", "the feature's code goes after the base's");
        assert_eq!(st.dex_added, 1);
        let merged = table::read(&puts["resources.arsc"]).unwrap();
        assert_eq!(text_of(&merged, "de"), Some("hallo".into()));
        assert_eq!(text_of(&merged, ""), Some("hello".into()));
        let m = split_info(&puts["AndroidManifest.xml"]).unwrap();
        assert_eq!(m, SplitInfo::default());
        let doc = xml::read(&puts["AndroidManifest.xml"]).unwrap();
        assert!(!doc.nodes.iter().any(|n| matches!(n, Node::Start(s) if doc.strings.strings[s.name as usize] == "isSplitRequired")));
    }

    #[test]
    fn the_base_is_the_manifest_without_a_split_name() {
        let b = split("whatever.apk", apk(&[("AndroidManifest.xml", manifest(None, None, false, false))]));
        let s = split("base.apk", apk(&[("AndroidManifest.xml", manifest(Some("config.de"), Some(""), false, false))]));
        assert_eq!(pick_base(&[s, b]).unwrap(), 1, "named base.apk but a split by its manifest: the manifest decides");
    }

    #[test]
    fn zero_or_several_bases_are_errors() {
        let s1 = split("a.apk", apk(&[("AndroidManifest.xml", manifest(Some("x"), None, false, false))]));
        assert!(pick_base(&[s1]).unwrap_err().to_string().contains("no base"));
        let b1 = split("a.apk", apk(&[("AndroidManifest.xml", manifest(None, None, false, false))]));
        let b2 = split("b.apk", apk(&[("AndroidManifest.xml", manifest(None, None, false, false))]));
        assert!(pick_base(&[b1, b2]).unwrap_err().to_string().contains("2 base APKs"));
        let nomanifest = split("n.apk", apk(&[("x", vec![1])]));
        assert!(pick_base(&[nomanifest]).is_err());
    }

    #[test]
    fn an_unreadable_split_is_skipped_with_a_warning() {
        let base = split("base.apk", apk(&[("AndroidManifest.xml", manifest(None, None, false, false))]));
        let junk = split("junk.apk", b"not a zip".to_vec());
        let (_, st) = merge(&base, &[&junk]).unwrap();
        assert_eq!(st.warnings.len(), 1);
    }

    #[test]
    fn bundles_and_directories_are_read_and_non_apks_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let a = apk(&[("AndroidManifest.xml", manifest(None, None, false, false))]);
        let bundle = dir.path().join("set.apks");
        let mut w = zip::ZipWriter::new(std::fs::File::create(&bundle).unwrap());
        let o = zip::write::FileOptions::default();
        for (n, d) in [("splits/base-master.apk", &a[..]), ("toc.pb", b"x"), ("../evil/escape.apk", &a[..])] {
            w.start_file(n, o).unwrap();
            w.write_all(d).unwrap();
        }
        w.finish().unwrap();
        let set = read_set(bundle.to_str().unwrap()).unwrap();
        assert_eq!(set.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["base-master.apk", "escape.apk"], "only the file name is kept, never the path");

        let d = dir.path().join("d");
        std::fs::create_dir(&d).unwrap();
        std::fs::write(d.join("b.apk"), &a).unwrap();
        std::fs::write(d.join("note.txt"), b"x").unwrap();
        std::fs::create_dir(d.join("sub.apk")).unwrap(); // a directory named like an apk
        assert_eq!(read_set(d.to_str().unwrap()).unwrap().len(), 1);

        std::fs::write(dir.path().join("empty.zip"), apk(&[("readme", vec![1])])).unwrap();
        assert!(read_set(dir.path().join("empty.zip").to_str().unwrap()).is_err());
        assert!(read_set("/nonexistent/path").is_err());
    }

    /// Opt-in check against a real merged APK: `ATK_MERGED_APK=/path/merged.apk cargo test real_merged -- --ignored`.
    #[test]
    #[ignore]
    fn real_merged_manifest_has_no_split_requirements() {
        let Ok(path) = std::env::var("ATK_MERGED_APK") else { return };
        let mut z = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
        let mut m = Vec::new();
        z.by_name("AndroidManifest.xml").unwrap().read_to_end(&mut m).unwrap();
        let doc = xml::read(&m).unwrap();
        let names = &doc.strings.strings;
        let mut checked = 0;
        for n in &doc.nodes {
            if let Node::Start(s) = n {
                checked += 1;
                for a in &s.attrs {
                    let an = names[a.name as usize].as_str();
                    assert!(!DROP_ATTRS.contains(&an), "attribute {an} still on <{}>", names[s.name as usize]);
                    if an == "name" {
                        if let Some(v) = attr_string(&doc, a) {
                            assert!(!DROP_META.contains(&v.as_str()), "meta-data {v} still there");
                        }
                    }
                }
            }
        }
        assert!(checked > 10, "a real manifest has many elements");
        assert_eq!(split_info(&m).unwrap(), SplitInfo::default(), "the merged APK is a base");
    }

    #[test]
    fn garbage_input_never_panics() {
        let mut seed = 0xdead_beef_u64;
        let good = manifest(Some("config.de"), Some(""), true, true);
        for round in 0..fuzz_rounds() {
            let mut m = good.clone();
            for _ in 0..1 + round % 6 {
                seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17;
                let i = (seed % m.len() as u64) as usize;
                m[i] ^= (seed >> 24) as u8 | 1;
            }
            if round % 5 == 0 { m.truncate((seed % m.len() as u64) as usize); }
            let _ = split_info(&m);
            let _ = clean_manifest(&m);
        }
        let tbl = table::write(&table_with(&[("", "a"), ("de", "b")]));
        for round in 0..fuzz_rounds() {
            let mut t = tbl.clone();
            seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17;
            let i = (seed % t.len() as u64) as usize;
            t[i] ^= (seed >> 24) as u8 | 1;
            if round % 4 == 0 { t.truncate((seed % t.len() as u64) as usize); }
            if let Ok(parsed) = table::read(&t) {
                let mut base = table_with(&[("", "x")]);
                merge_tables(&mut base, &parsed, &mut MergeStats::default());
            }
        }
    }
}

#[cfg(test)]
fn fuzz_rounds() -> usize {
    std::env::var("ATK_FUZZ_ROUNDS").ok().and_then(|v| v.parse().ok()).unwrap_or(400)
}
