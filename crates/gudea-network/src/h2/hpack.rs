//! HPACK subset (RFC 7541): static-table indices and literal fields.
//!
//! **Status: Implemented and tested (documented subset).**
//!
//! The public pair is [`encode_request_headers`] / [`decode_headers`].
//!
//! * Encoder: accepts only `:method`, `:scheme`, `:path`, `:authority`,
//!   `accept` and `user-agent`. An exact `(name, value)` match in the static
//!   table uses a compact *indexed header field*; everything else uses a
//!   *literal header field without indexing* with an indexed name.
//! * Decoder: stateless. It understands indexed fields, literal-without-
//!   indexing and never-indexed literals, with either an indexed or a
//!   literal name. This is enough to read ordinary response header blocks,
//!   including `:status` (static indices 8..=14).
//!
//! **Planned / non-goals:** Huffman-coded strings (the `H` bit is rejected
//! with [`H2Error::HuffmanUnsupported`]), the dynamic table (incremental
//! indexing, size updates and indices above 61 are rejected with
//! [`H2Error::DynamicTableUnsupported`]), and encoder support for headers
//! outside the six names above.

use super::{
    H2Error, MAX_HEADER_FIELDS, MAX_HEADER_LIST_BYTES, MAX_HPACK_INTEGER_OCTETS,
    MAX_HPACK_STRING_LEN,
};

/// A decoded header list, in the original wire order (duplicates preserved).
pub type HeaderList = Vec<(String, String)>;

/// RFC 7541 Appendix A, indices 1..=61. Name/value pairs are lowercase as
/// published; HPACK field names are case-sensitive on the wire, but HTTP/2
/// requires lowercase, so the encoder normalises names before lookup.
pub const STATIC_TABLE: [(&str, &str); 61] = [
    (":authority", ""),
    (":method", "GET"),
    (":method", "POST"),
    (":path", "/"),
    (":path", "/index.html"),
    (":scheme", "http"),
    (":scheme", "https"),
    (":status", "200"),
    (":status", "204"),
    (":status", "206"),
    (":status", "304"),
    (":status", "400"),
    (":status", "404"),
    (":status", "500"),
    ("accept-charset", ""),
    ("accept-encoding", "gzip, deflate"),
    ("accept-language", ""),
    ("accept-ranges", ""),
    ("accept", ""),
    ("access-control-allow-origin", ""),
    ("age", ""),
    ("allow", ""),
    ("authorization", ""),
    ("cache-control", ""),
    ("content-disposition", ""),
    ("content-encoding", ""),
    ("content-language", ""),
    ("content-length", ""),
    ("content-location", ""),
    ("content-range", ""),
    ("content-type", ""),
    ("cookie", ""),
    ("date", ""),
    ("etag", ""),
    ("expect", ""),
    ("expires", ""),
    ("from", ""),
    ("host", ""),
    ("if-match", ""),
    ("if-modified-since", ""),
    ("if-none-match", ""),
    ("if-range", ""),
    ("if-unmodified-since", ""),
    ("last-modified", ""),
    ("link", ""),
    ("location", ""),
    ("max-forwards", ""),
    ("proxy-authenticate", ""),
    ("proxy-authorization", ""),
    ("range", ""),
    ("referer", ""),
    ("refresh", ""),
    ("retry-after", ""),
    ("server", ""),
    ("set-cookie", ""),
    ("strict-transport-security", ""),
    ("transfer-encoding", ""),
    ("user-agent", ""),
    ("vary", ""),
    ("via", ""),
    ("www-authenticate", ""),
];

/// The request header names this encoder supports.
pub const SUPPORTED_REQUEST_NAMES: [&str; 6] = [
    ":method",
    ":scheme",
    ":path",
    ":authority",
    "accept",
    "user-agent",
];

/// Look up a 1-based static table entry.
pub fn static_table_entry(index: u16) -> Option<(&'static str, &'static str)> {
    if index == 0 {
        return None;
    }
    STATIC_TABLE.get(usize::from(index) - 1).copied()
}

/// Find the first static index whose name matches `name`.
pub fn static_name_index(name: &str) -> Option<u16> {
    STATIC_TABLE
        .iter()
        .position(|(n, _)| *n == name)
        .map(|i| (i + 1) as u16)
}

/// Find an exact (name, value) static match, ignoring entries with an empty
/// value (an empty `:authority`, for example, is not a valid request field).
fn static_exact_index(name: &str, value: &str) -> Option<u16> {
    if value.is_empty() {
        return None;
    }
    STATIC_TABLE
        .iter()
        .position(|(n, v)| *n == name && *v == value)
        .map(|i| (i + 1) as u16)
}

/// HPACK integer representation with an N-bit prefix (RFC 7541 §5.1).
///
/// `prefix_byte` carries the representation pattern bits; this function ORs
/// the encoded integer into its low `prefix_bits` bits.
fn encode_integer(value: usize, prefix_bits: u8, prefix_byte: u8, out: &mut Vec<u8>) {
    let max = (1usize << prefix_bits) - 1;
    if value < max {
        out.push(prefix_byte | value as u8);
        return;
    }
    out.push(prefix_byte | max as u8);
    let mut rest = value - max;
    while rest >= 128 {
        out.push(((rest as u8) & 0x7f) | 0x80);
        rest >>= 7;
    }
    out.push(rest as u8);
}

/// Decode an HPACK integer whose N-bit prefix starts at `buf[*pos]`.
/// `prefix_bits` is 1..=8; the representation pattern bits are masked off.
fn decode_integer(buf: &[u8], pos: &mut usize, prefix_bits: u8) -> Result<usize, H2Error> {
    if *pos >= buf.len() {
        return Err(H2Error::TruncatedHeaders);
    }
    let max = (1usize << prefix_bits) - 1;
    let first = buf[*pos] & (max as u8);
    *pos += 1;
    if first < max as u8 {
        return Ok(usize::from(first));
    }
    let mut value = max;
    let mut shift = 0usize;
    for _ in 0..MAX_HPACK_INTEGER_OCTETS {
        if *pos >= buf.len() {
            return Err(H2Error::TruncatedHeaders);
        }
        let b = buf[*pos];
        *pos += 1;
        let add = (b & 0x7f) as usize;
        let part = add
            .checked_shl(shift as u32)
            .ok_or(H2Error::InvalidHpackInteger)?;
        value = value
            .checked_add(part)
            .ok_or(H2Error::InvalidHpackInteger)?;
        if b & 0x80 == 0 {
            return Ok(value);
        }
        shift += 7;
    }
    Err(H2Error::InvalidHpackInteger)
}

/// Encode a non-Huffman string literal (H=0, 7-bit length prefix).
fn encode_string(value: &str, out: &mut Vec<u8>) {
    encode_integer(value.len(), 7, 0x00, out);
    out.extend_from_slice(value.as_bytes());
}

/// Decode a string literal, rejecting the Huffman flag and over-long values.
fn decode_string(buf: &[u8], pos: &mut usize) -> Result<String, H2Error> {
    if *pos >= buf.len() {
        return Err(H2Error::TruncatedHeaders);
    }
    if buf[*pos] & 0x80 != 0 {
        return Err(H2Error::HuffmanUnsupported);
    }
    let len = decode_integer(buf, pos, 7)?;
    if len > MAX_HPACK_STRING_LEN {
        return Err(H2Error::HeaderLimitExceeded {
            kind: "string",
            limit: MAX_HPACK_STRING_LEN,
        });
    }
    if *pos + len > buf.len() {
        return Err(H2Error::TruncatedHeaders);
    }
    let bytes = &buf[*pos..*pos + len];
    *pos += len;
    String::from_utf8(bytes.to_vec()).map_err(|_| H2Error::InvalidHpackInteger)
}

/// Encode a request header list with the supported subset.
///
/// Names are compared case-insensitively (HTTP/2 requires lowercase, but
/// accepting `Accept` avoids a surprising failure for callers reusing
/// HTTP/1.1-style names). Values are emitted verbatim.
pub fn encode_request_headers(headers: &[(&str, &str)]) -> Result<Vec<u8>, H2Error> {
    let mut out = Vec::new();
    for (name, value) in headers {
        let lower = name.to_ascii_lowercase();
        if !SUPPORTED_REQUEST_NAMES.contains(&lower.as_str()) {
            return Err(H2Error::UnsupportedHeader((*name).to_string()));
        }
        if let Some(index) = static_exact_index(&lower, value) {
            // Indexed header field: 1-pattern + 7-bit index.
            encode_integer(usize::from(index), 7, 0x80, &mut out);
        } else {
            let name_index = static_name_index(&lower)
                .ok_or_else(|| H2Error::UnsupportedHeader((*name).to_string()))?;
            // Literal header field without indexing, indexed name:
            // 0000 pattern + 4-bit index, then a literal value string.
            encode_integer(usize::from(name_index), 4, 0x00, &mut out);
            encode_string(value, &mut out);
        }
    }
    Ok(out)
}

/// Encode additional request fields with the same HPACK primitives as
/// [`encode_request_headers`].
///
/// This is deliberately a *separate* function so the strict six-name request
/// subset enforced by [`encode_request_headers`] stays unchanged. It emits
/// *literal header field without indexing* representations, using a static
/// name index when one exists and a literal name otherwise. Names must be
/// lowercase RFC 7230 tokens and must not start with `:` (pseudo-headers are
/// produced by the caller of this API, not here). Values are emitted verbatim
/// but CR, LF and NUL are rejected.
///
/// The returned bytes are a valid HPACK block fragment and can be appended to
/// the output of [`encode_request_headers`].
pub fn encode_extra_request_headers(headers: &[(&str, &str)]) -> Result<Vec<u8>, H2Error> {
    let mut out = Vec::new();
    for (name, value) in headers {
        const EXTRA_NAME_BYTES: &[u8] = b"-_.:!#$%&'*+.^_`|~";
        if name.is_empty()
            || name.starts_with(':')
            || !name.bytes().all(|b| {
                b.is_ascii_lowercase() || b.is_ascii_digit() || EXTRA_NAME_BYTES.contains(&b)
            })
        {
            return Err(H2Error::UnsupportedHeader((*name).to_string()));
        }
        if value.bytes().any(|b| b == b'\r' || b == b'\n' || b == 0) {
            return Err(H2Error::UnsupportedHeader((*name).to_string()));
        }
        match static_name_index(name) {
            Some(index) => encode_integer(usize::from(index), 4, 0x00, &mut out),
            None => {
                // Literal field without indexing, new name (index 0):
                // 0000 pattern + 4-bit zero, then a literal name string.
                encode_integer(0, 4, 0x00, &mut out);
                encode_string(name, &mut out);
            }
        }
        encode_string(value, &mut out);
    }
    Ok(out)
}

/// Decode a whole HPACK header block.
///
/// The block is self-contained: no dynamic-table context is kept between
/// calls. Duplicate fields keep their order and multiplicity.
pub fn decode_headers(block: &[u8]) -> Result<HeaderList, H2Error> {
    let mut out = HeaderList::new();
    let mut total_bytes = 0usize;
    let mut pos = 0usize;
    while pos < block.len() {
        let first = block[pos];
        if first & 0x80 != 0 {
            // Indexed header field (7-bit prefix).
            let index = decode_integer(block, &mut pos, 7)?;
            if index == 0 {
                return Err(H2Error::ZeroHpackIndex);
            }
            let (name, value) = static_field(index)?;
            push_field(&mut out, &mut total_bytes, name, value)?;
        } else if first & 0x40 != 0 {
            // Literal with incremental indexing requires a dynamic table.
            return Err(H2Error::DynamicTableUnsupported(0));
        } else if first & 0x20 != 0 {
            // Dynamic table size update.
            return Err(H2Error::DynamicTableUnsupported(0));
        } else {
            // 0000 = literal without indexing, 0001 = never indexed.
            // Both use a 4-bit index prefix; neither alters a table here.
            let name_index = decode_integer(block, &mut pos, 4)?;
            let name: String = if name_index == 0 {
                decode_string(block, &mut pos)?
            } else {
                static_field(name_index)?.0.to_string()
            };
            let value = decode_string(block, &mut pos)?;
            push_field(&mut out, &mut total_bytes, &name, &value)?;
        }
    }
    Ok(out)
}

fn static_field(index: usize) -> Result<(&'static str, &'static str), H2Error> {
    if index > STATIC_TABLE.len() {
        return Err(H2Error::DynamicTableUnsupported(index as u64));
    }
    Ok(STATIC_TABLE[index - 1])
}

fn push_field(
    out: &mut HeaderList,
    total_bytes: &mut usize,
    name: &str,
    value: &str,
) -> Result<(), H2Error> {
    if out.len() >= MAX_HEADER_FIELDS {
        return Err(H2Error::HeaderLimitExceeded {
            kind: "count",
            limit: MAX_HEADER_FIELDS,
        });
    }
    *total_bytes =
        total_bytes
            .checked_add(name.len() + value.len())
            .ok_or(H2Error::HeaderLimitExceeded {
                kind: "list",
                limit: MAX_HEADER_LIST_BYTES,
            })?;
    if *total_bytes > MAX_HEADER_LIST_BYTES {
        return Err(H2Error::HeaderLimitExceeded {
            kind: "list",
            limit: MAX_HEADER_LIST_BYTES,
        });
    }
    out.push((name.to_string(), value.to_string()));
    Ok(())
}
