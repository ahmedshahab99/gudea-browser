//! Minimal length-prefixed binary codec shared by the profile stores.
//!
//! **Status: Implemented and tested** (exercised through history, bookmarks
//! and downloads round-trips).
//!
//! Values stored in the KV engine by [`crate::history`], [`crate::bookmarks`]
//! and [`crate::downloads`] are encoded with this codec: little-endian
//! integers and `u32`-length-prefixed UTF-8 strings. Decoding is defensive —
//! any truncated or malformed input yields `None` instead of panicking.

/// Append a `u32` in little-endian order.
pub(crate) fn enc_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

/// Append a `u64` in little-endian order.
pub(crate) fn enc_u64(out: &mut Vec<u8>, v: u64) {
    out.extend_from_slice(&v.to_le_bytes());
}

/// Append a length-prefixed UTF-8 string (`u32` byte length + bytes).
pub(crate) fn enc_str(out: &mut Vec<u8>, s: &str) {
    enc_u32(out, s.len() as u32);
    out.extend_from_slice(s.as_bytes());
}

/// Defensive decoder over a byte slice.
pub(crate) struct Dec<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Dec<'a> {
    /// Start decoding `buf` from the beginning.
    pub(crate) fn new(buf: &'a [u8]) -> Self {
        Dec { buf, pos: 0 }
    }

    /// Remaining bytes.
    #[cfg(test)]
    pub(crate) fn rest(&self) -> usize {
        self.buf.len() - self.pos
    }

    /// Read one byte.
    pub(crate) fn u8(&mut self) -> Option<u8> {
        let b = *self.buf.get(self.pos)?;
        self.pos += 1;
        Some(b)
    }

    /// Read a little-endian `u32`.
    pub(crate) fn u32(&mut self) -> Option<u32> {
        let end = self.pos.checked_add(4)?;
        let slice = self.buf.get(self.pos..end)?;
        self.pos = end;
        Some(u32::from_le_bytes(slice.try_into().ok()?))
    }

    /// Read a little-endian `u64`.
    pub(crate) fn u64(&mut self) -> Option<u64> {
        let end = self.pos.checked_add(8)?;
        let slice = self.buf.get(self.pos..end)?;
        self.pos = end;
        Some(u64::from_le_bytes(slice.try_into().ok()?))
    }

    /// Read a length-prefixed UTF-8 string.
    pub(crate) fn str(&mut self) -> Option<String> {
        let len = self.u32()? as usize;
        let end = self.pos.checked_add(len)?;
        let slice = self.buf.get(self.pos..end)?;
        self.pos = end;
        String::from_utf8(slice.to_vec()).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::{Dec, enc_str, enc_u32, enc_u64};

    #[test]
    fn round_trip() {
        let mut buf = Vec::new();
        enc_u32(&mut buf, 0xDEAD_BEEF);
        enc_u64(&mut buf, 1 << 40);
        enc_str(&mut buf, "guḍea");
        let mut d = Dec::new(&buf);
        assert_eq!(d.u32(), Some(0xDEAD_BEEF));
        assert_eq!(d.u64(), Some(1 << 40));
        assert_eq!(d.str().as_deref(), Some("guḍea"));
        assert_eq!(d.rest(), 0);
    }

    #[test]
    fn truncated_input_is_none_not_panic() {
        let mut buf = Vec::new();
        enc_str(&mut buf, "hello world");
        for cut in 0..buf.len() {
            let mut d = Dec::new(&buf[..cut]);
            // May or may not decode depending on cut, but must never panic.
            let _ = d.str();
        }
        assert_eq!(Dec::new(&buf[..2]).str(), None);
    }
}
