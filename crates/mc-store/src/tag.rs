//! Content tags. The 16-bit tag is a display handle; [`content_hash`] is the identity.

use mc_core::Tag;
use xxhash_rust::xxh3::{xxh3_64, xxh3_64_with_seed};

/// Tag, full hash, and the salt that made the tag unique inside one path.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Minted {
    pub tag: Tag,
    pub hash64: u64,
    /// Zero means the tag is `hash64 & 0xFFFF`. A non-zero salt is `xxh3_64_with_seed`.
    pub salt: u64,
}

/// Hash of line text with trailing spaces, tabs, and CRs removed.
///
/// Lines are joined with `\n`. When `final_newline` is set, the bytes end in `\n`, so a missing
/// final newline is a different identity. End-of-line style and a BOM are not part of the hash.
pub fn content_hash(lines: &[impl AsRef<str>], final_newline: bool) -> u64 {
    xxh3_64(&canonical_bytes(lines, final_newline))
}

/// Bytes that [`content_hash`] and [`mint_tag`] actually hash.
pub fn canonical_bytes(lines: &[impl AsRef<str>], final_newline: bool) -> Vec<u8> {
    let mut out = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if i > 0 {
            out.push(b'\n');
        }
        out.extend_from_slice(strip_trailing(line.as_ref()).as_bytes());
    }
    if final_newline {
        out.push(b'\n');
    }
    out
}

fn strip_trailing(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut end = bytes.len();
    while end > 0 && matches!(bytes[end - 1], b' ' | b'\t' | b'\r') {
        end -= 1;
    }
    &line[..end]
}

/// Mint a tag that does not collide with a *different* text already stored for this path.
///
/// `occupied` returns the hash of the version that currently owns `tag`, or `None` when the tag
/// is free. The same hash reuses that tag. A different hash tries `xxh3_64_with_seed` with
/// salt 1, 2, … until the low 16 bits are free or already mean this hash.
pub fn mint_tag(bytes: &[u8], occupied: impl Fn(Tag) -> Option<u64>) -> Minted {
    let hash64 = xxh3_64(bytes);
    for salt in 0..65_536u64 {
        let mixed = if salt == 0 {
            hash64
        } else {
            xxh3_64_with_seed(bytes, salt)
        };
        let tag = Tag((mixed & 0xFFFF) as u16);
        match occupied(tag) {
            None => return Minted { tag, hash64, salt },
            Some(existing) if existing == hash64 => return Minted { tag, hash64, salt },
            Some(_) => {}
        }
    }
    // Every seeded low-16 landed on a foreign tag. Walk the tag space so the function still
    // returns. A path holds at most four tags, so the seed loop returns first in practice.
    for n in 0..=u16::MAX {
        let tag = Tag(n);
        match occupied(tag) {
            None => {
                return Minted {
                    tag,
                    hash64,
                    salt: u64::from(n) + 65_536,
                };
            }
            Some(existing) if existing == hash64 => {
                return Minted {
                    tag,
                    hash64,
                    salt: u64::from(n) + 65_536,
                };
            }
            Some(_) => {}
        }
    }
    Minted {
        tag: Tag(0),
        hash64,
        salt: 0,
    }
}

/// Hash of an edit payload for the no-op guard. Not a file tag.
pub fn payload_hash(bytes: &[u8]) -> u64 {
    xxh3_64(bytes)
}

/// Register names match the LinePatch grammar: ASCII alphanumeric, `_`, or `-`, non-empty.
pub fn is_register_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphanumeric() || first == '_' || first == '-')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trailing_space_tab_and_cr_do_not_change_the_hash() {
        let plain = content_hash(&["a", "b"], true);
        assert_eq!(plain, content_hash(&["a  ", "b\t"], true));
        assert_eq!(plain, content_hash(&["a\r", "b \t"], true));
        assert_ne!(plain, content_hash(&["a", "b"], false));
        assert_ne!(content_hash(&["a b"], false), content_hash(&["ab"], false));
    }

    #[test]
    fn unsalted_tag_is_the_low_16_bits() {
        let bytes = canonical_bytes(&["fn main() {}"], true);
        let hash = xxh3_64(&bytes);
        let minted = mint_tag(&bytes, |_| None);
        assert_eq!(minted.salt, 0);
        assert_eq!(minted.hash64, hash);
        assert_eq!(minted.tag, Tag((hash & 0xFFFF) as u16));
    }

    #[test]
    fn salt_moves_off_a_foreign_tag_and_same_hash_reuses_it() {
        let bytes = canonical_bytes(&["alpha"], true);
        let natural = Tag((xxh3_64(&bytes) & 0xFFFF) as u16);
        let foreign = xxh3_64(b"other");
        let minted = mint_tag(&bytes, |tag| (tag == natural).then_some(foreign));
        assert_ne!(minted.salt, 0);
        assert_ne!(minted.tag, natural);

        let again = mint_tag(&bytes, |tag| {
            if tag == natural {
                Some(foreign)
            } else if tag == minted.tag {
                Some(minted.hash64)
            } else {
                None
            }
        });
        assert_eq!(again.tag, minted.tag);
        assert_eq!(again.salt, minted.salt);
    }

    #[test]
    fn same_hash_on_the_natural_tag_keeps_salt_zero() {
        let bytes = b"same";
        let hash = xxh3_64(bytes);
        let natural = Tag((hash & 0xFFFF) as u16);
        let minted = mint_tag(bytes, |tag| (tag == natural).then_some(hash));
        assert_eq!(minted.salt, 0);
        assert_eq!(minted.tag, natural);
    }

    #[test]
    fn register_names() {
        assert!(is_register_name("fn"));
        assert!(is_register_name("a_b-1"));
        assert!(!is_register_name(""));
        assert!(!is_register_name("a/b"));
        assert!(!is_register_name("sp ace"));
    }
}
