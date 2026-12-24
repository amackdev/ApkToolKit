//! `resources.pb` (a proto `ResourceTable`) to a binary `resources.arsc`.

use super::items::{parse_item, parse_ref, Item, FILE_PROTO_XML};
use super::proto::{parse, Fields};
use crate::error::{Error, Result};
use apkscope_core::table::{config, Chunk, Entry, EntryValue, Package, Spec, StringPool, Table, Type, Value};
use std::collections::{BTreeMap, HashMap, HashSet};

/// What converting a table gives besides the table itself.
pub struct Converted {
    pub arsc: Vec<u8>,
    /// Paths of the files the table says are proto XML: they must be converted too.
    pub proto_xml_files: HashSet<String>,
}

enum Vir {
    Simple(Item),
    Complex { parent: u32, map: Vec<(u32, Item)> },
}

struct EntryIr {
    id: u32,
    name: String,
    public: bool,
    values: Vec<(Vec<u8>, Vir, bool)>,
}

fn err(msg: impl Into<String>) -> Error {
    Error::Other(format!("resources.pb: {}", msg.into()))
}

const ATTR_TYPE: u32 = 0x0100_0000;

fn prim(ty: u8, data: u32) -> Item {
    Item::Prim(Value { ty, data })
}

fn parse_value(v: &Fields) -> Result<(Vir, bool)> {
    let weak = v.bool(3);
    if v.has(4) {
        return Ok((Vir::Simple(parse_item(&v.msg(4)?)?), weak));
    }
    let c = v.msg(5)?;
    let vir = if c.has(1) {
        let a = c.msg(1)?;
        let mut map = vec![(ATTR_TYPE, prim(Value::INT_DEC, a.u32(1)))];
        let (min, max) = (a.i32(2), a.i32(3));
        if min != i32::MIN {
            map.push((ATTR_TYPE | 1, prim(Value::INT_DEC, min as u32)));
        }
        if max != i32::MAX {
            map.push((ATTR_TYPE | 2, prim(Value::INT_DEC, max as u32)));
        }
        for s in a.msgs(4)? {
            let name = match parse_ref(&s.msg(3)?)? {
                Item::Ref { id, .. } => id,
                _ => 0,
            };
            map.push((name, prim(s.u32(5) as u8, s.u32(4))));
        }
        Vir::Complex { parent: 0, map }
    } else if c.has(2) {
        let s = c.msg(2)?;
        let parent = match parse_ref(&s.msg(1)?)? {
            Item::Ref { id, .. } => id,
            _ => 0,
        };
        let mut map = Vec::new();
        for e in s.msgs(3)? {
            let key = match parse_ref(&e.msg(3)?)? {
                Item::Ref { id, .. } => id,
                _ => 0,
            };
            map.push((key, parse_item(&e.msg(4)?)?));
        }
        // the binary form lists a style's items by attribute id; the protobuf keeps the order they were written in
        map.sort_by_key(|(k, _)| *k);
        Vir::Complex { parent, map }
    } else if c.has(3) {
        let mut map = Vec::new();
        for e in c.msg(3)?.msgs(1)? {
            let attr = match parse_ref(&e.msg(3)?)? {
                Item::Ref { id, .. } => id,
                _ => 0,
            };
            map.push((attr, prim(Value::NULL, 0)));
        }
        Vir::Complex { parent: 0, map }
    } else if c.has(4) {
        let mut map = Vec::new();
        for e in c.msg(4)?.msgs(1)? {
            map.push((0, parse_item(&e.msg(3)?)?));
        }
        Vir::Complex { parent: 0, map }
    } else if c.has(5) {
        let mut map = Vec::new();
        for e in c.msg(5)?.msgs(1)? {
            let key = match e.u32(3) {
                0 => ATTR_TYPE | 5, // zero
                1 => ATTR_TYPE | 6, // one
                2 => ATTR_TYPE | 7, // two
                3 => ATTR_TYPE | 8, // few
                4 => ATTR_TYPE | 9, // many
                _ => ATTR_TYPE | 4, // other
            };
            map.push((key, parse_item(&e.msg(4)?)?));
        }
        Vir::Complex { parent: 0, map }
    } else {
        return Err(err("a value that is neither an item nor a known compound value"));
    };
    Ok((vir, weak))
}

/// A `ResTable_config` from a proto `Configuration`.
pub fn config_bytes(c: &Fields) -> Result<Vec<u8>> {
    let locale = c.string(3)?;
    let mut b = if locale.is_empty() {
        config::default()
    } else {
        config::parse(&format!("b+{}", locale.replace('-', "+"))).map_err(|e| err(format!("locale {locale:?}: {e}")))?
    };
    let set16 = |b: &mut Vec<u8>, o: usize, v: u32| b[o..o + 2].copy_from_slice(&(v.min(0xffff) as u16).to_le_bytes());
    set16(&mut b, 4, c.u32(1)); // mcc
    set16(&mut b, 6, c.u32(2)); // mnc
    b[12] = c.u32(15) as u8; // orientation
    b[13] = c.u32(19) as u8; // touchscreen
    set16(&mut b, 14, c.u32(18)); // density
    b[16] = c.u32(21) as u8; // keyboard
    b[17] = c.u32(23) as u8; // navigation
    b[18] = (c.u32(20) as u8 & 3) | ((c.u32(22) as u8 & 3) << 2); // keys hidden, nav hidden
    set16(&mut b, 20, c.u32(5)); // screen width
    set16(&mut b, 22, c.u32(6)); // screen height
    set16(&mut b, 24, c.u32(24)); // sdk version
    // screenLayout: size (low 4 bits), long (0x30), layout direction (0xc0)
    let long = match c.u32(11) { 1 => 0x20, 2 => 0x10, _ => 0 };
    let dir = match c.u32(4) { 1 => 0x40, 2 => 0x80, _ => 0 };
    b[28] = (c.u32(10) as u8 & 0x0f) | long | dir;
    // uiMode: type (low 4 bits), night (0x30)
    let night = match c.u32(17) { 1 => 0x20, 2 => 0x10, _ => 0 };
    b[29] = (c.u32(16) as u8 & 0x0f) | night;
    set16(&mut b, 30, c.u32(9)); // smallest screen width dp
    set16(&mut b, 32, c.u32(7)); // screen width dp
    set16(&mut b, 34, c.u32(8)); // screen height dp
    b[48] = match c.u32(12) { 1 => 2, 2 => 1, _ => 0 }; // screenLayout2: round
    let gamut = match c.u32(13) { 1 => 2, 2 => 1, _ => 0 };
    let hdr = match c.u32(14) { 1 => 8, 2 => 4, _ => 0 };
    b[49] = gamut | hdr; // colorMode
    Ok(b)
}

type StyledKey = (String, Vec<(String, u32, u32)>);
type TypeIr = BTreeMap<u32, (String, Vec<EntryIr>)>;

struct Pools {
    strings: Vec<String>,
    styles: Vec<Vec<apkscope_core::table::Span>>,
    plain: HashMap<String, u32>,
    styled: HashMap<StyledKey, u32>,
}

impl Pools {
    fn plain(&mut self, s: &str) -> u32 {
        if let Some(&i) = self.plain.get(s) {
            return i;
        }
        let i = self.strings.len() as u32;
        self.strings.push(s.to_owned());
        self.plain.insert(s.to_owned(), i);
        i
    }
}

fn visit_items(v: &Vir, f: &mut impl FnMut(&Item)) {
    match v {
        Vir::Simple(i) => f(i),
        Vir::Complex { map, .. } => map.iter().for_each(|(_, i)| f(i)),
    }
}

pub fn convert_table(pb: &[u8]) -> Result<Converted> {
    let root = parse(pb)?;
    let mut ir: Vec<(u32, String, TypeIr)> = Vec::new();
    for p in root.msgs(2)? {
        let pid = p.msg(1)?.u32(1);
        let mut types = BTreeMap::new();
        for t in p.msgs(3)? {
            let tid = t.msg(1)?.u32(1);
            let tname = t.string(2)?;
            let mut entries = Vec::new();
            for e in t.msgs(3)? {
                let eid = e.msg(1)?.u32(1);
                let mut values = Vec::new();
                for cv in e.msgs(6)? {
                    let cfg = config_bytes(&cv.msg(1)?)?;
                    let (vir, weak) = parse_value(&cv.msg(2)?)?;
                    values.push((cfg, vir, weak));
                }
                entries.push(EntryIr { id: eid, name: e.string(2)?, public: e.msg(3)?.u32(1) == 2, values });
            }
            if tid == 0 || tid > 255 {
                return Err(err(format!("type id {tid}")));
            }
            types.insert(tid, (tname, entries));
        }
        ir.push((pid, p.string(2)?, types));
    }

    // the strings: styled ones first (the pool's styles list covers its first strings), then every other
    let mut pools = Pools { strings: Vec::new(), styles: Vec::new(), plain: HashMap::new(), styled: HashMap::new() };
    let mut files = HashSet::new();
    let mut styled_order: Vec<StyledKey> = Vec::new();
    for (_, _, types) in &ir {
        for (_, entries) in types.values() {
            for e in entries {
                for (_, vir, _) in &e.values {
                    visit_items(vir, &mut |it| match it {
                        Item::Styled { text, spans } => {
                            let key = (text.clone(), spans.clone());
                            if !pools.styled.contains_key(&key) {
                                pools.styled.insert(key.clone(), styled_order.len() as u32);
                                styled_order.push(key);
                            }
                        }
                        Item::File { path, kind } if *kind == FILE_PROTO_XML => {
                            files.insert(path.clone());
                        }
                        _ => {}
                    });
                }
            }
        }
    }
    for (text, _) in &styled_order {
        pools.strings.push(text.clone());
    }
    for (_, spans) in &styled_order {
        let mut out = Vec::with_capacity(spans.len());
        for (tag, first, last) in spans {
            out.push(apkscope_core::table::Span { name: pools.plain(tag), first: *first, last: *last });
        }
        pools.styles.push(out);
    }

    let mut packages = Vec::new();
    for (pid, pname, types) in ir {
        // styleables exist for R-class generation only: aapt2 leaves them out of a binary table, and so do we
        let max_type = types.iter().filter(|(_, (n, _))| n != "styleable").map(|(id, _)| *id).max().unwrap_or(0) as usize;
        let mut type_names = vec![String::new(); max_type];
        let mut keys: Vec<String> = Vec::new();
        let mut key_index: HashMap<String, u32> = HashMap::new();
        let mut chunks = Vec::new();
        for (tid, (tname, entries)) in types {
            if tname == "styleable" {
                continue;
            }
            type_names[tid as usize - 1] = tname;
            let count = entries.iter().map(|e| e.id as usize + 1).max().unwrap_or(0);
            if count > 0x1_0000 {
                return Err(err("a type with more than 65536 entries"));
            }
            let mut spec_flags = vec![0u32; count];
            // one type chunk per configuration, in order of first use
            let mut order: Vec<Vec<u8>> = Vec::new();
            let mut by_cfg: HashMap<Vec<u8>, Vec<Option<Entry>>> = HashMap::new();
            let mut cfgs_of: Vec<Vec<Vec<u8>>> = vec![Vec::new(); count];
            for e in &entries {
                let key = *key_index.entry(e.name.clone()).or_insert_with(|| {
                    keys.push(e.name.clone());
                    keys.len() as u32 - 1
                });
                for (cfg, vir, weak) in &e.values {
                    let value = {
                        let mut string = |it: &Item| match it {
                            Item::Styled { text, spans } => pools.styled[&(text.clone(), spans.clone())],
                            other => pools.plain(other.text().unwrap_or("")),
                        };
                        match vir {
                            Vir::Simple(it) => EntryValue::Simple(it.to_value(&mut string)?),
                            Vir::Complex { parent, map } => {
                                let mut m = Vec::with_capacity(map.len());
                                for (k, it) in map {
                                    m.push((*k, it.to_value(&mut string)?));
                                }
                                EntryValue::Complex { parent: *parent, map: m }
                            }
                        }
                    };
                    let complex = matches!(value, EntryValue::Complex { .. });
                    let flags = (if complex { Entry::COMPLEX } else { 0 }) | (if e.public { Entry::PUBLIC } else { 0 }) | (if *weak { Entry::WEAK } else { 0 });
                    if !by_cfg.contains_key(cfg) {
                        order.push(cfg.clone());
                        by_cfg.insert(cfg.clone(), vec![None; count]);
                    }
                    by_cfg.get_mut(cfg).expect("inserted")[e.id as usize] = Some(Entry { flags, key, value });
                    cfgs_of[e.id as usize].push(cfg.clone());
                }
                if e.public {
                    spec_flags[e.id as usize] |= 0x4000_0000;
                }
            }
            // which configuration fields an entry varies by
            for (i, cfgs) in cfgs_of.iter().enumerate() {
                if let Some((first, rest)) = cfgs.split_first() {
                    spec_flags[i] |= rest.iter().fold(0, |b, c| b | config::diff(first, c));
                }
            }
            chunks.push(Chunk::Spec(Spec { id: tid as u8, res0: 0, res1: 0, flags: spec_flags }));
            for cfg in order {
                let entries = by_cfg.remove(&cfg).expect("listed");
                chunks.push(Chunk::Type(Type { id: tid as u8, flags: 0, reserved: 0, config: cfg, entries }));
            }
        }
        let pool = |strings: Vec<String>| StringPool { utf8: true, sorted: false, strings, styles: vec![] };
        packages.push(Package {
            id: pid,
            name: pname,
            last_public_type: type_names.len() as u32,
            last_public_key: keys.len() as u32,
            type_id_offset: 0,
            types: pool(type_names),
            keys: pool(keys),
            chunks,
        });
    }
    let table = Table { strings: StringPool { utf8: true, sorted: false, strings: pools.strings, styles: pools.styles }, packages };
    Ok(Converted { arsc: apkscope_core::table::write(&table), proto_xml_files: files })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::aab::xmlconv::tests::{field_bytes as fb, field_varint as fv};
    use apkscope_core::table;

    fn msg(parts: &[(u32, Vec<u8>)]) -> Vec<u8> {
        let mut o = Vec::new();
        for (n, b) in parts {
            fb(*n, b, &mut o);
        }
        o
    }
    fn id_msg(id: u64) -> Vec<u8> {
        let mut o = Vec::new();
        fv(1, id, &mut o);
        o
    }
    fn str_item(s: &str) -> Vec<u8> {
        msg(&[(2, msg(&[(1, s.as_bytes().to_vec())]))])
    }
    fn config_value(locale: &str, item: Vec<u8>) -> Vec<u8> {
        let cfg = if locale.is_empty() { vec![] } else { msg(&[(3, locale.as_bytes().to_vec())]) };
        msg(&[(1, cfg), (2, msg(&[(4, item)]))])
    }
    fn entry(id: u64, name: &str, public: bool, values: Vec<Vec<u8>>) -> Vec<u8> {
        let mut e = Vec::new();
        fb(1, &id_msg(id), &mut e);
        fb(2, name.as_bytes(), &mut e);
        if public {
            let mut v = Vec::new();
            fv(1, 2, &mut v);
            fb(3, &v, &mut e);
        }
        for v in values {
            fb(6, &v, &mut e);
        }
        e
    }
    fn ty(id: u64, name: &str, entries: Vec<Vec<u8>>) -> Vec<u8> {
        let mut t = Vec::new();
        fb(1, &id_msg(id), &mut t);
        fb(2, name.as_bytes(), &mut t);
        for e in entries {
            fb(3, &e, &mut t);
        }
        t
    }
    pub fn table_pb(types: Vec<Vec<u8>>) -> Vec<u8> {
        let mut p = Vec::new();
        fb(1, &id_msg(0x7f), &mut p);
        fb(2, b"com.example", &mut p);
        for t in types {
            fb(3, &t, &mut p);
        }
        let mut root = Vec::new();
        fb(2, &p, &mut root);
        root
    }

    #[test]
    fn strings_in_two_languages_become_two_configurations() {
        let pb = table_pb(vec![ty(1, "string", vec![entry(0, "hello", true, vec![config_value("", str_item("hi")), config_value("de", str_item("hallo"))])])]);
        let c = convert_table(&pb).unwrap();
        let t = table::read(&c.arsc).unwrap();
        let p = &t.packages[0];
        assert_eq!((p.id, p.name.as_str()), (0x7f, "com.example"));
        assert_eq!(p.types.strings, ["string"]);
        let text = |q: &str| match &p.get(0x7f01_0000, &if q.is_empty() { config::default() } else { config::parse(q).unwrap() }).unwrap().value {
            EntryValue::Simple(v) => t.strings.strings[v.data as usize].clone(),
            _ => panic!("not simple"),
        };
        assert_eq!((text("").as_str(), text("de").as_str()), ("hi", "hallo"));
        // public, and the entry varies by locale
        let spec = p.chunks.iter().find_map(|c| if let Chunk::Spec(s) = c { Some(s) } else { None }).unwrap();
        assert_eq!(spec.flags[0] & 0x4000_0000, 0x4000_0000);
        assert_eq!(spec.flags[0] & config::bits::LOCALE, config::bits::LOCALE);
    }

    #[test]
    fn styleables_are_left_out_and_file_references_are_collected() {
        let file = |path: &str, kind: u64| {
            let mut f = Vec::new();
            fb(1, path.as_bytes(), &mut f);
            fv(2, kind, &mut f);
            msg(&[(5, f)])
        };
        let pb = table_pb(vec![
            ty(1, "layout", vec![entry(0, "main", false, vec![config_value("", file("res/layout/main.xml", 3))])]),
            ty(2, "styleable", vec![entry(0, "X", false, vec![])]),
        ]);
        let c = convert_table(&pb).unwrap();
        assert!(c.proto_xml_files.contains("res/layout/main.xml"));
        let t = table::read(&c.arsc).unwrap();
        assert_eq!(t.packages[0].types.strings, ["layout"], "no styleable type");
    }

    #[test]
    fn styles_are_sorted_by_attribute_id() {
        let style_entry = |key: u64, v: u64| {
            let mut key_ref = Vec::new();
            fv(2, key, &mut key_ref);
            let mut prim = Vec::new();
            fv(6, v, &mut prim);
            msg(&[(3, key_ref), (4, msg(&[(7, prim)]))])
        };
        let style = msg(&[(3, style_entry(0x0101_0200, 2)), (3, style_entry(0x0101_0100, 1))]);
        let value = msg(&[(5, msg(&[(2, style)]))]);
        let cv = msg(&[(1, vec![]), (2, value)]);
        let pb = table_pb(vec![ty(1, "style", vec![entry(0, "Theme", false, vec![cv])])]);
        let t = table::read(&convert_table(&pb).unwrap().arsc).unwrap();
        match &t.packages[0].get(0x7f01_0000, &config::default()).unwrap().value {
            EntryValue::Complex { map, .. } => assert_eq!(map.iter().map(|(k, _)| *k).collect::<Vec<_>>(), [0x0101_0100, 0x0101_0200]),
            _ => panic!("not complex"),
        }
    }

    #[test]
    fn hostile_tables_are_errors_not_crashes() {
        assert!(convert_table(&[0x12, 0xff, 0xff]).is_err());
        // a type id far outside the range
        assert!(convert_table(&table_pb(vec![ty(9999, "x", vec![])])).is_err());
        // an entry id that would make a huge spec
        assert!(convert_table(&table_pb(vec![ty(1, "string", vec![entry(10_000_000, "x", false, vec![])])])).is_err());
        let good = table_pb(vec![ty(1, "string", vec![entry(0, "hello", true, vec![config_value("", str_item("hi")), config_value("de-DE", str_item("hallo"))])])]);
        let mut seed = 0xabcd_ef01_u64;
        for r in 0..4000 {
            let mut d = good.clone();
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let i = (seed % d.len() as u64) as usize;
            d[i] ^= (seed >> 24) as u8 | 1;
            if r % 4 == 0 {
                d.truncate((seed % d.len() as u64) as usize);
            }
            let _ = convert_table(&d);
        }
    }
}
