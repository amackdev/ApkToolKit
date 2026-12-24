//! DEX header fix-up for files edited as raw bytes.
//!
//! A DEX file starts with `magic (8) | checksum (4) | signature (20) | file_size (4) | ...`. The checksum is the Adler-32 of everything
//! after it (bytes 12..) and the signature the SHA-1 of everything after that (bytes 32..). A tool that changes bytes inside a DEX
//! without updating both leaves a file ART refuses to verify ("Bad checksum"), so every raw edit finishes with [`fix_header`].

use sha1::{Digest, Sha1};

const MAGIC: &[u8; 4] = b"dex\n";
const HEADER_LEN: usize = 112;

/// Adler-32 (RFC 1950) of `data`.
pub fn adler32(data: &[u8]) -> u32 {
    const MOD: u32 = 65521;
    // 5552 is the longest run that cannot overflow a u32 before the modulo
    let (mut a, mut b) = (1u32, 0u32);
    for chunk in data.chunks(5552) {
        for &byte in chunk {
            a += u32::from(byte);
            b += a;
        }
        a %= MOD;
        b %= MOD;
    }
    (b << 16) | a
}

/// Whether `name` is a top-level `classes.dex`, `classes2.dex`, ...
pub fn is_dex_name(name: &str) -> bool {
    name.strip_prefix("classes")
        .and_then(|r| r.strip_suffix(".dex"))
        .is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))
}

/// Whether `dex` looks like a DEX file: the magic, a header, and a `file_size` that matches.
pub fn is_dex(dex: &[u8]) -> bool {
    dex.len() >= HEADER_LEN
        && &dex[..4] == MAGIC
        && u32::from_le_bytes([dex[32], dex[33], dex[34], dex[35]]) as usize == dex.len()
}

/// Recompute the SHA-1 signature and the Adler-32 checksum in the header of `dex`. Returns `false`, changing nothing, if `dex` is not
/// a DEX file. On an untouched, valid DEX file this is a no-op.
pub fn fix_header(dex: &mut [u8]) -> bool {
    if !is_dex(dex) {
        return false;
    }
    let signature = Sha1::digest(&dex[32..]);
    dex[12..32].copy_from_slice(&signature);
    let checksum = adler32(&dex[12..]);
    dex[8..12].copy_from_slice(&checksum.to_le_bytes());
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adler32_matches_the_published_vectors() {
        assert_eq!(adler32(b""), 1);
        assert_eq!(adler32(b"a"), 0x0062_0062);
        assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
        // long input crosses the chunk boundary of the overflow guard
        assert_eq!(adler32(&vec![0xff; 100_000]), {
            let (mut a, mut b) = (1u64, 0u64);
            for _ in 0..100_000 {
                a = (a + 0xff) % 65521;
                b = (b + a) % 65521;
            }
            ((b << 16) | a) as u32
        });
    }

    #[test]
    fn a_valid_dex_is_left_exactly_as_it_is() {
        let smali = ".class public Lt/A;\n.super Ljava/lang/Object;\n\n.method public static f()I\n    .locals 1\n    const/4 v0, 0x1\n    return v0\n.end method\n";
        let dex = crate::smali::assemble(&[smali], *b"035").unwrap();
        assert!(is_dex(&dex));
        let mut again = dex.clone();
        assert!(fix_header(&mut again));
        assert_eq!(again, dex, "recomputing the header of a file the assembler wrote must change nothing");
    }

    #[test]
    fn an_edit_is_repaired() {
        let smali = ".class public Lt/A;\n.super Ljava/lang/Object;\n\n.method public static f()I\n    .locals 1\n    const/16 v0, 0x1234\n    return v0\n.end method\n";
        let mut dex = crate::smali::assemble(&[smali], *b"035").unwrap();
        let pos = dex.windows(4).position(|w| w == [0x07, 0x00, 0x12, 0x34]).or(Some(dex.len() - 1)).unwrap();
        dex[pos] ^= 0xff; // some byte changes
        let stored = u32::from_le_bytes(dex[8..12].try_into().unwrap());
        assert_ne!(adler32(&dex[12..]), stored, "the edit really broke the checksum");
        assert!(fix_header(&mut dex));
        assert_eq!(adler32(&dex[12..]), u32::from_le_bytes(dex[8..12].try_into().unwrap()));
        assert_eq!(Sha1::digest(&dex[32..]).as_slice(), &dex[12..32]);
    }

    #[test]
    fn non_dex_data_is_not_touched() {
        for data in [&b""[..], b"dex\n035\0", &[0u8; 200], b"PK\x03\x04 not a dex file at all, just long enough to pass the length check.................................................................................."] {
            let mut copy = data.to_vec();
            assert!(!fix_header(&mut copy));
            assert_eq!(copy, data);
        }
        // right magic and length, wrong file_size field
        let mut fake = vec![0u8; HEADER_LEN];
        fake[..4].copy_from_slice(MAGIC);
        let before = fake.clone();
        assert!(!fix_header(&mut fake));
        assert_eq!(fake, before);
    }
}
