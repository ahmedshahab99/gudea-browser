//! Versioned, integrity-checked value envelopes for store payloads.
//!
//! **Status: Implemented and tested.**
//!
//! The profile stores in this crate encode their own value layouts; this
//! module provides the small *framing* those layouts need in order to be
//! versioned and corruption-tolerant when they are placed in a
//! [`crate::kv::KvStore`]. Encoding a payload wraps it like this:
//!
//! ```text
//! [magic: 4 bytes "GVER"][version: u32 LE][payload_len: u32 LE]
//! [payload: payload_len bytes][checksum: u32 LE]
//! ```
//!
//! `checksum` is the std-only FNV-1a (see [`crate::checksum`]) over every
//! preceding byte. Decoding is entirely defensive: bad magic, a truncated
//! header/payload, a length mismatch or a checksum mismatch produce a typed
//! [`EnvelopeError`] instead of a panic. The version is carried in the clear
//! so callers can reject future/unknown formats with a typed error rather
//! than misinterpreting their bytes.
//!
//! This is framing for *accidental* corruption and torn writes (the same
//! crash model as the KV log); it is not encryption or a MAC (**Planned**).

use crate::checksum::fnv1a32;

/// Four-byte magic at the start of every envelope.
pub const VERSIONED_MAGIC: &[u8; 4] = b"GVER";

const HEADER_LEN: usize = 4 + 4 + 4; // magic + version + payload_len
const CHECKSUM_LEN: usize = 4;

/// A decoded envelope: the declared format version and the raw payload.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct VersionedEnvelope {
    /// Format version embedded at encode time.
    pub version: u32,
    /// Raw payload bytes (opaque to this module).
    pub payload: Vec<u8>,
}

impl VersionedEnvelope {
    /// Build an envelope for `version` and `payload`.
    pub fn new(version: u32, payload: Vec<u8>) -> Self {
        VersionedEnvelope { version, payload }
    }

    /// Encode to the framed byte representation described in the module docs.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEADER_LEN + self.payload.len() + CHECKSUM_LEN);
        out.extend_from_slice(VERSIONED_MAGIC);
        out.extend_from_slice(&self.version.to_le_bytes());
        out.extend_from_slice(&(self.payload.len() as u32).to_le_bytes());
        out.extend_from_slice(&self.payload);
        let checksum = fnv1a32(&out);
        out.extend_from_slice(&checksum.to_le_bytes());
        out
    }

    /// Decode a framed byte slice, verifying magic, length and checksum.
    pub fn decode(bytes: &[u8]) -> Result<Self, EnvelopeError> {
        if bytes.len() < HEADER_LEN + CHECKSUM_LEN {
            return Err(EnvelopeError::TooShort);
        }
        if &bytes[..4] != VERSIONED_MAGIC {
            return Err(EnvelopeError::BadMagic);
        }
        let version = u32::from_le_bytes(bytes[4..8].try_into().expect("4 bytes"));
        let payload_len = u32::from_le_bytes(bytes[8..12].try_into().expect("4 bytes")) as usize;
        let payload_end = 12usize
            .checked_add(payload_len)
            .ok_or(EnvelopeError::LengthMismatch)?;
        let checksum_end = payload_end
            .checked_add(CHECKSUM_LEN)
            .ok_or(EnvelopeError::LengthMismatch)?;
        if checksum_end != bytes.len() {
            return Err(EnvelopeError::LengthMismatch);
        }
        let stored = u32::from_le_bytes(
            bytes[payload_end..checksum_end]
                .try_into()
                .expect("4 bytes"),
        );
        if fnv1a32(&bytes[..payload_end]) != stored {
            return Err(EnvelopeError::BadChecksum);
        }
        Ok(VersionedEnvelope {
            version,
            payload: bytes[12..payload_end].to_vec(),
        })
    }

    /// Decode and require exactly `expected` version; returns the payload.
    pub fn decode_for_version(bytes: &[u8], expected: u32) -> Result<Vec<u8>, EnvelopeError> {
        let env = Self::decode(bytes)?;
        if env.version != expected {
            return Err(EnvelopeError::UnsupportedVersion(env.version));
        }
        Ok(env.payload)
    }
}

/// Typed failures from [`VersionedEnvelope::decode`].
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum EnvelopeError {
    /// Fewer bytes than the minimum envelope size.
    TooShort,
    /// The leading magic did not match [`VERSIONED_MAGIC`].
    BadMagic,
    /// The declared payload length did not match the byte slice.
    LengthMismatch,
    /// The checksum did not match (torn or corrupted payload).
    BadChecksum,
    /// The envelope carries a version the caller does not understand.
    UnsupportedVersion(u32),
}

impl std::fmt::Display for EnvelopeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EnvelopeError::TooShort => write!(f, "versioned envelope is too short"),
            EnvelopeError::BadMagic => write!(f, "versioned envelope has bad magic"),
            EnvelopeError::LengthMismatch => write!(f, "versioned envelope length mismatch"),
            EnvelopeError::BadChecksum => write!(f, "versioned envelope checksum mismatch"),
            EnvelopeError::UnsupportedVersion(v) => write!(f, "unsupported version {}", v),
        }
    }
}

impl std::error::Error for EnvelopeError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_preserves_version_and_payload() {
        let env = VersionedEnvelope::new(7, vec![1, 2, 3, 0, 255]);
        let bytes = env.encode();
        assert_eq!(bytes.len(), HEADER_LEN + 5 + CHECKSUM_LEN);
        assert_eq!(VersionedEnvelope::decode(&bytes).unwrap(), env);
        assert_eq!(
            VersionedEnvelope::decode_for_version(&bytes, 7).unwrap(),
            env.payload
        );
    }

    #[test]
    fn empty_and_short_inputs_are_typed_errors() {
        assert_eq!(VersionedEnvelope::decode(&[]), Err(EnvelopeError::TooShort));
        let short = [b'G', b'V', b'E', b'R'];
        assert_eq!(
            VersionedEnvelope::decode(&short),
            Err(EnvelopeError::TooShort)
        );
    }

    #[test]
    fn bad_magic_is_rejected() {
        let mut bytes = VersionedEnvelope::new(1, vec![9]).encode();
        bytes[0] = b'X';
        assert_eq!(
            VersionedEnvelope::decode(&bytes),
            Err(EnvelopeError::BadMagic)
        );
    }

    #[test]
    fn truncated_payload_is_rejected() {
        let bytes = VersionedEnvelope::new(1, vec![9, 8, 7, 6]).encode();
        assert_eq!(
            VersionedEnvelope::decode(&bytes[..bytes.len() - 1]),
            Err(EnvelopeError::LengthMismatch)
        );
    }

    #[test]
    fn bit_flip_is_rejected_by_checksum() {
        let mut bytes = VersionedEnvelope::new(1, b"hello".to_vec()).encode();
        bytes[12] ^= 0x01; // flip one payload byte
        assert_eq!(
            VersionedEnvelope::decode(&bytes),
            Err(EnvelopeError::BadChecksum)
        );
    }

    #[test]
    fn version_mismatch_is_a_typed_error() {
        let bytes = VersionedEnvelope::new(3, vec![]).encode();
        assert_eq!(
            VersionedEnvelope::decode_for_version(&bytes, 4),
            Err(EnvelopeError::UnsupportedVersion(3))
        );
    }
}
