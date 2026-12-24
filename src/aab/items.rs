//! `Item`: one typed value of `Resources.proto`, and its binary form (`Res_value`).

use super::proto::Fields;
use crate::error::{Error, Result};
use apkscope_core::table::Value;

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    /// A reference to resource `id` (`@x/y`), or to an attribute (`?x/y`).
    Ref { attr: bool, id: u32, dynamic: bool },
    Str(String),
    Raw(String),
    Styled { text: String, spans: Vec<(String, u32, u32)> },
    /// A file in the APK (`path`) and its kind (1 PNG, 2 binary XML, 3 proto XML).
    File { path: String, kind: u32 },
    Id,
    /// A primitive already in its binary form.
    Prim(Value),
}

pub const FILE_PROTO_XML: u32 = 3;

fn unsupported(what: &str) -> Error {
    Error::Other(format!("unsupported resource value: {what}"))
}

pub fn parse_ref(f: &Fields) -> Result<Item> {
    let dynamic = f.msg(5)?.bool(1);
    Ok(Item::Ref { attr: f.u32(1) == 1, id: f.u32(2), dynamic })
}

pub fn parse_item(f: &Fields) -> Result<Item> {
    if f.has(1) {
        return parse_ref(&f.msg(1)?);
    }
    if f.has(2) {
        return Ok(Item::Str(f.msg(2)?.string(1)?));
    }
    if f.has(3) {
        return Ok(Item::Raw(f.msg(3)?.string(1)?));
    }
    if f.has(4) {
        let s = f.msg(4)?;
        let spans = s.msgs(2)?.iter().map(|p| Ok((p.string(1)?, p.u32(2), p.u32(3)))).collect::<Result<Vec<_>>>()?;
        return Ok(Item::Styled { text: s.string(1)?, spans });
    }
    if f.has(5) {
        let r = f.msg(5)?;
        return Ok(Item::File { path: r.string(1)?, kind: r.u32(2) });
    }
    if f.has(6) {
        return Ok(Item::Id);
    }
    if f.has(7) {
        return parse_prim(&f.msg(7)?).map(Item::Prim);
    }
    Err(unsupported("an item with no value"))
}

fn parse_prim(p: &Fields) -> Result<Value> {
    let v = |ty: u8, data: u32| Ok(Value { ty, data });
    if p.has(1) {
        return v(Value::NULL, 0);
    }
    if p.has(2) {
        return v(Value::NULL, 1); // DATA_NULL_EMPTY
    }
    if let Some(b) = p.bits32(3) {
        return v(Value::FLOAT, b);
    }
    // 13 and 14 carry the value's bits as a float field; 4 and 5 are the same bits as an integer
    for (field, ty) in [(13, Value::DIMENSION), (4, Value::DIMENSION), (14, Value::FRACTION), (5, Value::FRACTION)] {
        if let Some(b) = p.bits32(field) {
            return v(ty, b);
        }
    }
    for (field, ty) in [(6, Value::INT_DEC), (7, Value::INT_HEX), (9, 0x1c), (10, 0x1d), (11, 0x1e), (12, 0x1f)] {
        if p.has(field) {
            return v(ty, p.u32(field));
        }
    }
    if p.has(8) {
        return v(Value::INT_BOOLEAN, if p.bool(8) { 0xffff_ffff } else { 0 });
    }
    Err(unsupported("a primitive with no value"))
}

impl Item {
    /// The binary value. `string` gives the index of a string-like item in the pool the value will live in.
    pub fn to_value(&self, string: &mut dyn FnMut(&Item) -> u32) -> Result<Value> {
        Ok(match self {
            Item::Ref { attr, id, dynamic } => Value {
                ty: match (attr, dynamic) {
                    (false, false) => Value::REFERENCE,
                    (true, false) => Value::ATTRIBUTE,
                    (false, true) => Value::DYNAMIC_REFERENCE,
                    (true, true) => Value::DYNAMIC_ATTRIBUTE,
                },
                data: *id,
            },
            Item::Str(_) | Item::Raw(_) | Item::Styled { .. } | Item::File { .. } => Value { ty: Value::STRING, data: string(self) },
            Item::Id => Value { ty: Value::INT_BOOLEAN, data: 0 },
            Item::Prim(v) => *v,
        })
    }

    /// The text of a string-like item.
    pub fn text(&self) -> Option<&str> {
        match self {
            Item::Str(s) | Item::Raw(s) => Some(s),
            Item::Styled { text, .. } => Some(text),
            Item::File { path, .. } => Some(path),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::aab::proto::parse;

    #[test]
    fn primitives_map_to_their_binary_types() {
        // Item{ prim=7 { int_decimal_value=6: 42 } }
        let d = [0x3a, 0x02, 0x30, 42];
        let item = parse_item(&parse(&d).unwrap()).unwrap();
        assert_eq!(item, Item::Prim(Value { ty: Value::INT_DEC, data: 42 }));
        // boolean true
        let d = [0x3a, 0x02, 0x40, 1];
        assert_eq!(parse_item(&parse(&d).unwrap()).unwrap(), Item::Prim(Value { ty: Value::INT_BOOLEAN, data: 0xffff_ffff }));
    }

    #[test]
    fn references_and_ids() {
        // Item{ ref=1 { type=1: ATTRIBUTE, id=2: 0x7f010001 } }
        let d = [0x0a, 0x08, 0x08, 0x01, 0x10, 0x81, 0x80, 0x84, 0xf8, 0x07];
        let it = parse_item(&parse(&d).unwrap()).unwrap();
        assert_eq!(it, Item::Ref { attr: true, id: 0x7f01_0001, dynamic: false });
        assert_eq!(it.to_value(&mut |_| 0).unwrap(), Value { ty: Value::ATTRIBUTE, data: 0x7f01_0001 });
        assert_eq!(Item::Id.to_value(&mut |_| 0).unwrap(), Value { ty: Value::INT_BOOLEAN, data: 0 });
    }

    #[test]
    fn an_empty_item_is_an_error() {
        assert!(parse_item(&parse(&[]).unwrap()).is_err());
    }
}
