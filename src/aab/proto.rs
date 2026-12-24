//! A protobuf wire-format reader, just enough for the AAB messages (`Resources.proto`, `Configuration.proto`).
//!
//! The input is untrusted: every length is checked against the data, unknown fields are skipped, and nesting is bounded by the
//! callers. Nothing here allocates from a length the data claims.

use crate::error::{Error, Result};

#[derive(Debug, Clone, Copy)]
pub enum Val<'a> {
    Varint(u64),
    Fixed64(u64),
    Bytes(&'a [u8]),
    Fixed32(u32),
}

/// The fields of one message, in order, with repeated fields repeated.
#[derive(Debug, Default)]
pub struct Fields<'a>(pub Vec<(u32, Val<'a>)>);

fn bad(what: &str) -> Error {
    Error::Other(format!("malformed protobuf: {what}"))
}

pub fn parse(mut d: &[u8]) -> Result<Fields<'_>> {
    let mut out = Vec::new();
    while !d.is_empty() {
        let (key, rest) = varint(d)?;
        d = rest;
        let field = u32::try_from(key >> 3).map_err(|_| bad("field number"))?;
        if field == 0 {
            return Err(bad("field number 0"));
        }
        let val = match key & 7 {
            0 => {
                let (v, rest) = varint(d)?;
                d = rest;
                Val::Varint(v)
            }
            1 => {
                let (b, rest) = d.split_at_checked(8).ok_or_else(|| bad("truncated fixed64"))?;
                d = rest;
                Val::Fixed64(u64::from_le_bytes(b.try_into().expect("8 bytes")))
            }
            2 => {
                let (len, rest) = varint(d)?;
                let len = usize::try_from(len).map_err(|_| bad("length"))?;
                let (b, rest) = rest.split_at_checked(len).ok_or_else(|| bad("length past the end"))?;
                d = rest;
                Val::Bytes(b)
            }
            5 => {
                let (b, rest) = d.split_at_checked(4).ok_or_else(|| bad("truncated fixed32"))?;
                d = rest;
                Val::Fixed32(u32::from_le_bytes(b.try_into().expect("4 bytes")))
            }
            _ => return Err(bad("unsupported wire type")),
        };
        out.push((field, val));
    }
    Ok(Fields(out))
}

fn varint(d: &[u8]) -> Result<(u64, &[u8])> {
    let mut v = 0u64;
    for (i, &b) in d.iter().enumerate().take(10) {
        v |= u64::from(b & 0x7f) << (7 * i);
        if b & 0x80 == 0 {
            return Ok((v, &d[i + 1..]));
        }
    }
    Err(bad("bad varint"))
}

impl<'a> Fields<'a> {
    fn last(&self, n: u32) -> Option<Val<'a>> {
        self.0.iter().rev().find(|(f, _)| *f == n).map(|(_, v)| *v)
    }

    /// The length-delimited field `n`, if present (the last one, as protobuf says).
    pub fn bytes(&self, n: u32) -> Option<&'a [u8]> {
        match self.last(n)? {
            Val::Bytes(b) => Some(b),
            _ => None,
        }
    }

    /// Every occurrence of a repeated length-delimited field.
    pub fn all_bytes(&self, n: u32) -> impl Iterator<Item = &'a [u8]> + '_ {
        self.0.iter().filter_map(move |(f, v)| match v {
            Val::Bytes(b) if *f == n => Some(*b),
            _ => None,
        })
    }

    pub fn has(&self, n: u32) -> bool {
        self.0.iter().any(|(f, _)| *f == n)
    }

    /// An integer field (varint), 0 if absent, as proto3 defaults.
    pub fn u64(&self, n: u32) -> u64 {
        match self.last(n) {
            Some(Val::Varint(v)) => v,
            _ => 0,
        }
    }

    pub fn u32(&self, n: u32) -> u32 {
        self.u64(n) as u32
    }

    /// A signed 32-bit field: protobuf `int32` is the low 32 bits of the varint.
    pub fn i32(&self, n: u32) -> i32 {
        self.u64(n) as u32 as i32
    }

    pub fn bool(&self, n: u32) -> bool {
        self.u64(n) != 0
    }

    /// A `float` field's bits, or a varint's low 32 bits when an older tool wrote the raw value as an integer.
    pub fn bits32(&self, n: u32) -> Option<u32> {
        match self.last(n)? {
            Val::Fixed32(v) => Some(v),
            Val::Varint(v) => Some(v as u32),
            _ => None,
        }
    }

    pub fn string(&self, n: u32) -> Result<String> {
        match self.bytes(n) {
            None => Ok(String::new()),
            Some(b) => String::from_utf8(b.to_vec()).map_err(|_| bad("string is not UTF-8")),
        }
    }

    /// A sub-message, empty when absent.
    pub fn msg(&self, n: u32) -> Result<Fields<'a>> {
        self.bytes(n).map_or_else(|| Ok(Fields::default()), parse)
    }

    /// Every occurrence of a repeated message field.
    pub fn msgs(&self, n: u32) -> Result<Vec<Fields<'a>>> {
        self.all_bytes(n).map(parse).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_wire_types() {
        // field1 varint 150, field2 bytes "hi", field3 fixed32 1.0f, field4 fixed64
        let mut d = vec![0x08, 0x96, 0x01, 0x12, 0x02, b'h', b'i', 0x1d];
        d.extend_from_slice(&1.0f32.to_le_bytes());
        d.push(0x21);
        d.extend_from_slice(&7u64.to_le_bytes());
        let f = parse(&d).unwrap();
        assert_eq!(f.u32(1), 150);
        assert_eq!(f.string(2).unwrap(), "hi");
        assert_eq!(f.bits32(3), Some(1.0f32.to_bits()));
        assert!(f.has(4));
        assert_eq!(f.u32(9), 0);
        assert_eq!(f.string(9).unwrap(), "");
    }

    #[test]
    fn negative_int32_is_sign_extended_on_the_wire() {
        // -1 as int32 is a 10-byte varint
        let d = [0x08, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01];
        assert_eq!(parse(&d).unwrap().i32(1), -1);
    }

    #[test]
    fn hostile_input_is_an_error() {
        for d in [&[0x12, 0x05, 0x61][..], &[0x08][..], &[0x0b][..], &[0x00, 0x01][..], &[0x12, 0xff, 0xff, 0xff, 0xff, 0x0f][..], &[0x1d, 1, 2][..], &[0x80; 12][..]] {
            assert!(parse(d).is_err(), "{d:?}");
        }
    }

    #[test]
    fn random_bytes_never_panic() {
        let mut seed = 0x1234_5678_9abc_def1u64;
        for _ in 0..20000 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let len = (seed % 40) as usize;
            let d: Vec<u8> = (0..len).map(|i| (seed >> (i % 8 * 8)) as u8 ^ i as u8).collect();
            let _ = parse(&d).map(|f| (f.string(1), f.msgs(2)));
        }
    }
}
