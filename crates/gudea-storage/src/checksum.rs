//! Small std-only checksum used for record integrity in the KV log.
//!
//! **Status: Implemented and tested.**
//!
//! GUDEA policy forbids third-party dependencies, so the storage engine ships
//! its own FNV-1a (32-bit) checksum instead of pulling in a CRC crate. FNV-1a
//! is not a cryptographic hash and is *not* a CRC — it is a fast non-linear
//! checksum that catches torn/partial writes and accidental corruption, which
//! is exactly the crash model of the append-only log (see [`crate::kv`]).
//! Detecting *malicious* tampering is out of scope (encryption/MAC at rest is
//! **Planned**).

/// FNV-1a 32-bit offset basis.
const FNV_OFFSET: u32 = 0x811C_9DC5;
/// FNV-1a 32-bit prime.
const FNV_PRIME: u32 = 0x0100_0193;

/// Compute the FNV-1a (32-bit) checksum of `bytes`.
///
/// This is the integrity check stored with every KV log record.
pub(crate) fn fnv1a32(bytes: &[u8]) -> u32 {
    let mut hash = FNV_OFFSET;
    for &b in bytes {
        hash ^= u32::from(b);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::fnv1a32;

    #[test]
    fn known_answers() {
        // Published FNV-1a 32-bit test vectors.
        assert_eq!(fnv1a32(b""), 0x811C_9DC5);
        assert_eq!(fnv1a32(b"a"), 0xE40C_292C);
        assert_eq!(fnv1a32(b"foobar"), 0xBF9C_F968);
    }

    #[test]
    fn sensitivity() {
        assert_ne!(fnv1a32(b"hello"), fnv1a32(b"hellp"));
        assert_ne!(fnv1a32(b"hello"), fnv1a32(b"Hello"));
        assert_eq!(fnv1a32(b"same"), fnv1a32(b"same"));
    }
}
