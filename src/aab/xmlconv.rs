//! Proto XML (`XmlNode`, what an AAB stores for the manifest and every compiled XML resource) to Android binary XML.

use super::items::{parse_item, Item};
use super::proto::{parse, Fields};
use crate::error::{Error, Result};
use apkscope_core::table::{StringPool, Value};
use apkscope_core::xml::{self, Attribute, Document, End, Namespace, Node, Source, Start, Text};
use std::collections::HashMap;

const MAX_DEPTH: usize = 400;

/// Only attributes of the Android resource namespaces (`.../apk/res/android`, `.../apk/res-auto`) have resource ids in the binary form;
/// the protobuf carries ids for others (`distribution:value`, attributes outside any namespace) that aapt2 drops.
fn has_ids(uri: &str) -> bool {
    uri.starts_with("http://schemas.android.com/apk/res")
}

struct Builder {
    strings: Vec<String>,
    index: HashMap<String, u32>,
    /// attribute names that have a resource id, by id: they come first in the pool, and `ids` lists their ids
    by_id: HashMap<u32, u32>,
    nodes: Vec<Node>,
}

fn src(line: u32) -> Source {
    Source { line, comment: xml::NONE }
}

impl Builder {
    fn intern(&mut self, s: &str) -> u32 {
        if let Some(&i) = self.index.get(s) {
            return i;
        }
        let i = self.strings.len() as u32;
        self.strings.push(s.to_owned());
        self.index.insert(s.to_owned(), i);
        i
    }

    /// Collect (id, name) of every attribute with a resource id, so they can head the pool in id order.
    fn collect_ids(n: &Fields, depth: usize, out: &mut Vec<(u32, String)>) -> Result<()> {
        if depth > MAX_DEPTH {
            return Err(Error::Other("XML nested too deeply".into()));
        }
        if let Some(el) = n.bytes(1) {
            let el = parse(el)?;
            for a in el.msgs(4)? {
                // an attribute outside any namespace has no resource id in the binary form, whatever the protobuf says
                let id = if has_ids(&a.string(1)?) { a.u32(5) } else { 0 };
                if id != 0 && !out.iter().any(|(i, _)| *i == id) {
                    out.push((id, a.string(2)?));
                }
            }
            for c in el.msgs(5)? {
                Self::collect_ids(&c, depth + 1, out)?;
            }
        }
        Ok(())
    }

    fn node(&mut self, n: &Fields, depth: usize) -> Result<()> {
        if depth > MAX_DEPTH {
            return Err(Error::Other("XML nested too deeply".into()));
        }
        let line = n.msg(3)?.u32(1);
        if let Some(el) = n.bytes(1) {
            let el = parse(el)?;
            let decls = el.msgs(1)?;
            let mut opened = Vec::new();
            for d in &decls {
                let ns = Namespace { source: src(d.msg(3)?.u32(1)), prefix: self.intern(&d.string(1)?), uri: self.intern(&d.string(2)?) };
                self.nodes.push(Node::StartNamespace(ns.clone()));
                opened.push(ns);
            }
            let uri = el.string(2)?;
            let ns = if uri.is_empty() { xml::NONE } else { self.intern(&uri) };
            let name_s = el.string(3)?;
            let name = self.intern(&name_s);
            // (resource id, attribute, name, has a namespace): the binary form lists attributes that have ids first, by id
            let mut staged: Vec<(u32, Attribute, String, bool, String)> = Vec::new();
            for a in el.msgs(4)?.iter() {
                let a_uri = a.string(1)?;
                let a_name = a.string(2)?;
                let a_ns = if a_uri.is_empty() { xml::NONE } else { self.intern(&a_uri) };
                let rid = if has_ids(&a_uri) { a.u32(5) } else { 0 };
                let a_name_idx = if rid != 0 { self.by_id.get(&rid).copied().ok_or_else(|| Error::Other("attribute id was not indexed".into()))? } else { self.intern(&a_name) };
                let raw_text = a.string(3)?;
                let (raw, value) = match a.bytes(6) {
                    Some(item) => {
                        let item = parse_item(&parse(item)?)?;
                        let text = item.text().map(|t| t.to_owned());
                        let value = {
                            let this = &mut *self;
                            item.to_value(&mut |it: &Item| this.intern(it.text().unwrap_or("")))?
                        };
                        let raw = match (&item, text) {
                            (Item::Str(_) | Item::Raw(_) | Item::Styled { .. }, Some(t)) => self.intern(&t),
                            _ => xml::NONE,
                        };
                        (raw, value)
                    }
                    None => {
                        let idx = self.intern(&raw_text);
                        (idx, Value { ty: Value::STRING, data: idx })
                    }
                };
                staged.push((rid, Attribute { ns: a_ns, name: a_name_idx, raw, value }, a_name.clone(), a_uri.is_empty(), format!("{a_uri}\0{a_name}")));
            }
            // by id; attributes without one after them, by namespace and name
            staged.sort_by(|a, b| (a.0 == 0, a.0, if a.0 == 0 { &a.4[..] } else { "" }).cmp(&(b.0 == 0, b.0, if b.0 == 0 { &b.4[..] } else { "" })));
            let (mut id_i, mut class_i, mut style_i) = (0u16, 0u16, 0u16);
            let mut attrs = Vec::with_capacity(staged.len());
            for (k, (_, attr, name, no_ns, _)) in staged.into_iter().enumerate() {
                if no_ns {
                    match name.as_str() {
                        "id" => id_i = k as u16 + 1,
                        "class" => class_i = k as u16 + 1,
                        "style" => style_i = k as u16 + 1,
                        _ => {}
                    }
                }
                attrs.push(attr);
            }
            self.nodes.push(Node::Start(Start { source: src(line), ns, name, id_index: id_i, class_index: class_i, style_index: style_i, attrs }));
            for c in el.msgs(5)? {
                self.node(&c, depth + 1)?;
            }
            self.nodes.push(Node::End(End { source: src(line), ns, name }));
            for ns in opened.into_iter().rev() {
                self.nodes.push(Node::EndNamespace(ns));
            }
        } else if n.has(2) {
            let t = n.string(2)?;
            // text that is only whitespace (indentation) is not kept
            if t.trim().is_empty() {
                return Ok(());
            }
            let data = self.intern(&t);
            self.nodes.push(Node::Text(Text { source: src(line), data, value: Value { ty: Value::NULL, data: 0 }, value_size: 8 }));
        }
        Ok(())
    }
}

/// Convert a proto XML document into binary XML.
pub fn proto_xml_to_axml(data: &[u8]) -> Result<Vec<u8>> {
    let root = parse(data)?;
    if !root.has(1) {
        return Err(Error::Other("proto XML has no root element".into()));
    }
    let mut named = Vec::new();
    Builder::collect_ids(&root, 0, &mut named)?;
    named.sort_by_key(|(id, _)| *id);
    let mut b = Builder { strings: Vec::new(), index: HashMap::new(), by_id: HashMap::new(), nodes: Vec::new() };
    let mut ids = Vec::new();
    for (id, name) in &named {
        // the same name with another id is another string: not interned
        b.by_id.insert(*id, b.strings.len() as u32);
        b.strings.push(name.clone());
        ids.push(*id);
    }
    // a string that names an attribute with an id is not shared with a plain use of the same text: the resource map is indexed by
    // string, so the plain attribute would inherit the id
    b.node(&root, 0)?;
    let doc = Document { strings: StringPool { utf8: true, sorted: false, strings: b.strings, styles: vec![] }, ids, nodes: b.nodes };
    Ok(xml::write(&doc))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn varint(mut v: u64, out: &mut Vec<u8>) {
        loop {
            let b = (v & 0x7f) as u8;
            v >>= 7;
            if v == 0 {
                out.push(b);
                return;
            }
            out.push(b | 0x80);
        }
    }
    pub fn field_bytes(n: u32, b: &[u8], out: &mut Vec<u8>) {
        varint(u64::from(n) << 3 | 2, out);
        varint(b.len() as u64, out);
        out.extend_from_slice(b);
    }
    pub fn field_varint(n: u32, v: u64, out: &mut Vec<u8>) {
        varint(u64::from(n) << 3, out);
        varint(v, out);
    }

    fn attr(uri: &str, name: &str, value: &str, rid: u32, item: Option<Vec<u8>>) -> Vec<u8> {
        let mut a = Vec::new();
        field_bytes(1, uri.as_bytes(), &mut a);
        field_bytes(2, name.as_bytes(), &mut a);
        field_bytes(3, value.as_bytes(), &mut a);
        field_varint(5, u64::from(rid), &mut a);
        if let Some(i) = item {
            field_bytes(6, &i, &mut a);
        }
        a
    }
    fn element(decls: &[(&str, &str)], uri: &str, name: &str, attrs: Vec<Vec<u8>>, children: Vec<Vec<u8>>, line: u64) -> Vec<u8> {
        let mut e = Vec::new();
        for (p, u) in decls {
            let mut d = Vec::new();
            field_bytes(1, p.as_bytes(), &mut d);
            field_bytes(2, u.as_bytes(), &mut d);
            field_bytes(1, &d, &mut e);
        }
        field_bytes(2, uri.as_bytes(), &mut e);
        field_bytes(3, name.as_bytes(), &mut e);
        for a in attrs {
            field_bytes(4, &a, &mut e);
        }
        for c in children {
            field_bytes(5, &c, &mut e);
        }
        let mut n = Vec::new();
        field_bytes(1, &e, &mut n);
        let mut pos = Vec::new();
        field_varint(1, line, &mut pos);
        field_bytes(3, &pos, &mut n);
        n
    }
    fn prim_int(v: u64) -> Vec<u8> {
        let mut p = Vec::new();
        field_varint(6, v, &mut p);
        let mut i = Vec::new();
        field_bytes(7, &p, &mut i);
        i
    }

    const ANDROID: &str = "http://schemas.android.com/apk/res/android";

    #[test]
    fn converts_a_manifest_like_document() {
        let app = element(&[], "", "application", vec![attr(ANDROID, "label", "App", 0x0101_0001, None)], vec![], 5);
        let root = element(
            &[("android", ANDROID)],
            "",
            "manifest",
            vec![attr("", "package", "com.x", 0, None), attr(ANDROID, "versionCode", "7", 0x0101_021b, Some(prim_int(7)))],
            vec![app],
            2,
        );
        let bin = proto_xml_to_axml(&root).unwrap();
        let doc = xml::read(&bin).unwrap();
        let names = &doc.strings.strings;
        // attribute names that have resource ids head the pool, in id order
        assert_eq!(&names[..2], ["label", "versionCode"]);
        assert_eq!(doc.ids, vec![0x0101_0001, 0x0101_021b]);
        let starts: Vec<&Start> = doc.nodes.iter().filter_map(|n| if let Node::Start(s) = n { Some(s) } else { None }).collect();
        assert_eq!(names[starts[0].name as usize], "manifest");
        assert_eq!(starts[0].source.line, 2);
        let vc = starts[0].attrs.iter().find(|a| names[a.name as usize] == "versionCode").unwrap();
        assert_eq!((vc.value.ty, vc.value.data), (Value::INT_DEC, 7));
        let pkg = starts[0].attrs.iter().find(|a| names[a.name as usize] == "package").unwrap();
        assert_eq!(names[pkg.value.data as usize], "com.x");
        // namespace declaration surrounds, ends are balanced
        assert!(matches!(doc.nodes.first(), Some(Node::StartNamespace(_))) && matches!(doc.nodes.last(), Some(Node::EndNamespace(_))));
        let (s, e) = doc.nodes.iter().fold((0, 0), |(s, e), n| match n { Node::Start(_) => (s + 1, e), Node::End(_) => (s, e + 1), _ => (s, e) });
        assert_eq!(s, e);
    }

    #[test]
    fn hostile_documents_are_errors_not_crashes() {
        assert!(proto_xml_to_axml(b"").is_err());
        assert!(proto_xml_to_axml(&[0x0a, 0xff, 0xff, 0x0f]).is_err());
        // nesting far beyond the limit
        let mut doc = element(&[], "", "x", vec![], vec![], 1);
        for _ in 0..(MAX_DEPTH + 10) {
            doc = element(&[], "", "x", vec![], vec![doc], 1);
        }
        assert!(proto_xml_to_axml(&doc).is_err());
        let mut seed = 0xfeed_beef_u64;
        let good = element(&[("a", ANDROID)], "", "m", vec![attr(ANDROID, "n", "v", 0x0101_0001, Some(prim_int(3)))], vec![element(&[], "", "c", vec![], vec![], 3)], 1);
        for r in 0..3000 {
            let mut d = good.clone();
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let i = (seed % d.len() as u64) as usize;
            d[i] ^= (seed >> 20) as u8 | 1;
            if r % 3 == 0 {
                d.truncate((seed % d.len() as u64) as usize);
            }
            let _ = proto_xml_to_axml(&d);
        }
    }
}
