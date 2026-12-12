//! HTTP/3 (RFC 9114) **data-only subset**: QUIC variable-length integer
//! codec (RFC 9000 §16), HTTP/3 frame-header codec, `Alt-Svc` discovery
//! parsing (RFC 7838 subset), and a pure protocol-selection decision.
//!
//! **Status: Data-only slice implemented and tested.** This matches the
//! `documentation/status.md` HTTP/3 row ("Planned … only discovery and
//! selection data may be added"): the *transport* remains Planned.
//!
//! # Explicit non-claims (never faked)
//!
//! * **No QUIC**: no packets, no transport, no UDP sockets, no streams,
//!   no flow/congestion control, no connection migration, no loss
//!   recovery. Nothing here opens a socket or performs any I/O.
//! * **No HTTP/3 on the wire**: no stream mapping, no control/push/QPACK
//!   streams, no QPACK (or HPACK) coding, and no payload semantics for
//!   any frame type. Frame *headers* (type + length) are codec data
//!   only; payload bytes are never interpreted, sequenced, or checked
//!   for presence here. Rules such as "SETTINGS must be the first frame
//!   on the control stream" are **not** enforced.
//! * **No TLS/ALPN handshake and no cryptography**: ALPN tokens such as
//!   `"h3"` are plain strings here. Negotiating them is out of scope.
//! * **No Alt-Svc machinery**: this module parses an `Alt-Svc` field
//!   value into data. It does not fetch advertisements, resolve empty
//!   hosts, store entries, apply `ma` expiry against a clock, or honor
//!   `persist`. Callers own all of that policy.
//! * Everything is deterministic and pure: no clock, no randomness, no
//!   network, no ambient state. The crate forbids `unsafe`.
//!
//! # What is implemented
//!
//! * [`encode_varint`] / [`decode_varint`] — the RFC 9000 §16
//!   variable-length integer encoding (2-bit length prefix, 1/2/4/8-byte
//!   forms, values `0..=2^62-1`). Encoding is always minimal-length;
//!   decoding **accepts non-minimal (non-canonical) encodings**, exactly
//!   as RFC 9000 §16 permits ("Values do not need to be encoded on the
//!   minimum number of bytes necessary") and as its Appendix A.1
//!   example shows (`0x4025` also decodes to 37). Truncated input is a
//!   typed [`H3Error::TruncatedVarint`], never a panic. `encode_u64` /
//!   `decode_u64` are short aliases for the same functions.
//! * [`FrameType`] / [`FrameHeader`] — HTTP/3 frame tags (RFC 9114
//!   §7.2) plus a minimal header codec ([`encode_frame_header`] /
//!   [`decode_frame_header`], also `FrameHeader::encode` /
//!   `FrameHeader::decode`). Unknown types — including extension and
//!   control-stream types defined elsewhere — round-trip losslessly as
//!   [`FrameType::Unknown`]; grease/reserved padding types
//!   (RFC 9114 §7.2.8) are recognised as data by
//!   [`is_grease_frame_type`] but still decode as `Unknown`.
//! * [`parse_alt_svc`] — an RFC 7838 subset parser producing
//!   [`AltSvcEntry`] values. Malformed entries are **skipped** (see the
//!   function docs for the exact rules); valid neighbours survive.
//! * [`select_protocol`] / [`select_from_alt_svc`] — a pure decision:
//!   given advertised ALPN/`Alt-Svc` protocol ids (as data) and a
//!   [`SelectionPolicy`], return the [`SelectedProtocol`] to use, or
//!   `None`. No negotiation is performed.

use std::fmt;

/// Largest value a QUIC variable-length integer can hold: `2^62 - 1`
/// (RFC 9000 §16, Table 4).
pub const MAX_VARINT_VALUE: u64 = (1u64 << 62) - 1;

/// HTTP/3 frame type `DATA` (RFC 9114 §7.2.1).
pub const FRAME_TYPE_DATA: u64 = 0x00;
/// HTTP/3 frame type `HEADERS` (RFC 9114 §7.2.2).
pub const FRAME_TYPE_HEADERS: u64 = 0x01;
/// HTTP/3 frame type `CANCEL_PUSH` (RFC 9114 §7.2.3).
pub const FRAME_TYPE_CANCEL_PUSH: u64 = 0x03;
/// HTTP/3 frame type `SETTINGS` (RFC 9114 §7.2.4).
pub const FRAME_TYPE_SETTINGS: u64 = 0x04;
/// HTTP/3 frame type `PUSH_PROMISE` (RFC 9114 §7.2.5).
pub const FRAME_TYPE_PUSH_PROMISE: u64 = 0x05;
/// HTTP/3 frame type `GOAWAY` (RFC 9114 §7.2.6).
pub const FRAME_TYPE_GOAWAY: u64 = 0x07;
/// HTTP/3 frame type `MAX_PUSH_ID` (RFC 9114 §7.2.7).
pub const FRAME_TYPE_MAX_PUSH_ID: u64 = 0x0d;
/// HTTP/3 frame type `DUPLICATE_PUSH` (`0x0e`).
///
/// Carried as a named tag for forward compatibility with the push
/// extension family this slice was specified against. As with every
/// other variant here, only the tag is data — no push semantics exist
/// in this module.
pub const FRAME_TYPE_DUPLICATE_PUSH: u64 = 0x0e;

/// Typed errors for this module, in the same style as `h2::H2Error`:
/// every failure class is assertable in deterministic tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum H3Error {
    /// Fewer bytes than the length prefix demands.
    TruncatedVarint {
        /// Bytes the prefix requires (1, 2, 4 or 8).
        needed: usize,
        /// Bytes actually present.
        available: usize,
    },
    /// A value above [`MAX_VARINT_VALUE`] was handed to an encoder.
    /// Decoding can never produce this error: the prefix bits are
    /// masked off, so every decodable bit pattern is in range.
    ValueTooLarge(u64),
    /// Fewer bytes than a frame header (type varint + length varint)
    /// needs. [`decode_frame_header`] maps truncation in *either*
    /// field to this variant; [`decode_varint`] used directly reports
    /// [`H3Error::TruncatedVarint`] instead.
    TruncatedFrameHeader {
        /// Bytes of the would-be header present in the input.
        available: usize,
    },
}

impl fmt::Display for H3Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            H3Error::TruncatedVarint { needed, available } => write!(
                f,
                "truncated QUIC varint: need {needed} bytes, {available} available"
            ),
            H3Error::ValueTooLarge(v) => {
                write!(
                    f,
                    "value {v} exceeds the QUIC varint maximum {MAX_VARINT_VALUE}"
                )
            }
            H3Error::TruncatedFrameHeader { available } => {
                write!(
                    f,
                    "truncated HTTP/3 frame header: {available} byte(s) available"
                )
            }
        }
    }
}

impl std::error::Error for H3Error {}

// ---------------------------------------------------------------------
// QUIC variable-length integers (RFC 9000 §16)
// ---------------------------------------------------------------------

/// Encode `value` as a QUIC variable-length integer (RFC 9000 §16).
///
/// The encoding is always *minimal-length*: 1 byte for `0..=63`, 2 for
/// `..=16383`, 4 for `..=2^30-1`, otherwise 8. Values above
/// [`MAX_VARINT_VALUE`] (`2^62 - 1`) are [`H3Error::ValueTooLarge`].
pub fn encode_varint(value: u64) -> Result<Vec<u8>, H3Error> {
    if value > MAX_VARINT_VALUE {
        return Err(H3Error::ValueTooLarge(value));
    }
    if value <= 0x3f {
        Ok(vec![value as u8])
    } else if value <= 0x3fff {
        let v = value | 0x4000;
        Ok(vec![(v >> 8) as u8, v as u8])
    } else if value <= 0x3fff_ffff {
        let v = value | 0x8000_0000;
        Ok(vec![
            (v >> 24) as u8,
            (v >> 16) as u8,
            (v >> 8) as u8,
            v as u8,
        ])
    } else {
        let v = value | 0xc000_0000_0000_0000;
        let mut out = Vec::with_capacity(8);
        for shift in (0..8).rev() {
            out.push((v >> (shift * 8)) as u8);
        }
        Ok(out)
    }
}

/// Decode a QUIC variable-length integer (RFC 9000 §16) from the front
/// of `input`, returning `(value, bytes_consumed)`.
///
/// **Non-canonical encodings are accepted**: the length is taken from
/// the prefix bits alone, so e.g. `0x4025` decodes to `37` consuming
/// 2 bytes (RFC 9000 Appendix A.1 gives this exact example), even
/// though [`encode_varint`] would emit the 1-byte form `0x25`. This is
/// the documented choice for this slice; re-encoding a decoded value
/// therefore yields the minimal form, not necessarily the input bytes.
/// Trailing bytes after the varint are ignored (consumed count says
/// where they start). Truncated input is
/// [`H3Error::TruncatedVarint`]; it can never overflow, because the
/// two prefix bits are masked out before the value is assembled.
pub fn decode_varint(input: &[u8]) -> Result<(u64, usize), H3Error> {
    let Some(&first) = input.first() else {
        return Err(H3Error::TruncatedVarint {
            needed: 1,
            available: 0,
        });
    };
    let needed = 1usize << (first >> 6);
    if input.len() < needed {
        return Err(H3Error::TruncatedVarint {
            needed,
            available: input.len(),
        });
    }
    let mut value = u64::from(first & 0x3f);
    for &byte in &input[1..needed] {
        value = (value << 8) | u64::from(byte);
    }
    Ok((value, needed))
}

/// Alias for [`encode_varint`] (encode a `u64` as a QUIC varint).
pub fn encode_u64(value: u64) -> Result<Vec<u8>, H3Error> {
    encode_varint(value)
}

/// Alias for [`decode_varint`] (decode a QUIC varint as a `u64`).
pub fn decode_u64(input: &[u8]) -> Result<(u64, usize), H3Error> {
    decode_varint(input)
}

// ---------------------------------------------------------------------
// HTTP/3 frame types and headers (RFC 9114 §7)
// ---------------------------------------------------------------------

/// An HTTP/3 frame type tag: a standardised type, or
/// [`FrameType::Unknown`] carrying the raw value verbatim.
///
/// The gaps in the numbered space are deliberate. Types `0x02`, `0x06`,
/// `0x08` and `0x09` were HTTP/2 frame types with no HTTP/3 counterpart
/// and are reserved by RFC 9114 §7.2.8 / the IANA registry (receipt
/// must be a connection error *in a real transport*), but here they
/// decode as `Unknown` like any other unlisted value: this slice has
/// no transport and enforces no connection-error semantics. Unknown
/// types are how extension frames — including future control-stream
/// extensions — are preserved as data for the caller to handle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FrameType {
    /// `DATA` (0x00).
    Data,
    /// `HEADERS` (0x01).
    Headers,
    /// `CANCEL_PUSH` (0x03).
    CancelPush,
    /// `SETTINGS` (0x04).
    Settings,
    /// `PUSH_PROMISE` (0x05).
    PushPromise,
    /// `GOAWAY` (0x07).
    GoAway,
    /// `MAX_PUSH_ID` (0x0d).
    MaxPushId,
    /// `DUPLICATE_PUSH` (0x0e) — named tag, data only (see
    /// [`FRAME_TYPE_DUPLICATE_PUSH`]).
    DuplicatePush,
    /// Any other value, preserved verbatim.
    Unknown(u64),
}

impl FrameType {
    /// Map a raw varint value to a frame type. Unlisted values become
    /// [`FrameType::Unknown`]; this never fails.
    pub const fn from_u64(value: u64) -> Self {
        match value {
            FRAME_TYPE_DATA => FrameType::Data,
            FRAME_TYPE_HEADERS => FrameType::Headers,
            FRAME_TYPE_CANCEL_PUSH => FrameType::CancelPush,
            FRAME_TYPE_SETTINGS => FrameType::Settings,
            FRAME_TYPE_PUSH_PROMISE => FrameType::PushPromise,
            FRAME_TYPE_GOAWAY => FrameType::GoAway,
            FRAME_TYPE_MAX_PUSH_ID => FrameType::MaxPushId,
            FRAME_TYPE_DUPLICATE_PUSH => FrameType::DuplicatePush,
            other => FrameType::Unknown(other),
        }
    }

    /// The raw varint value of this tag.
    pub const fn as_u64(self) -> u64 {
        match self {
            FrameType::Data => FRAME_TYPE_DATA,
            FrameType::Headers => FRAME_TYPE_HEADERS,
            FrameType::CancelPush => FRAME_TYPE_CANCEL_PUSH,
            FrameType::Settings => FRAME_TYPE_SETTINGS,
            FrameType::PushPromise => FRAME_TYPE_PUSH_PROMISE,
            FrameType::GoAway => FRAME_TYPE_GOAWAY,
            FrameType::MaxPushId => FRAME_TYPE_MAX_PUSH_ID,
            FrameType::DuplicatePush => FRAME_TYPE_DUPLICATE_PUSH,
            FrameType::Unknown(v) => v,
        }
    }

    /// A short name for diagnostics (`"UNKNOWN"` for extension types).
    pub const fn name(self) -> &'static str {
        match self {
            FrameType::Data => "DATA",
            FrameType::Headers => "HEADERS",
            FrameType::CancelPush => "CANCEL_PUSH",
            FrameType::Settings => "SETTINGS",
            FrameType::PushPromise => "PUSH_PROMISE",
            FrameType::GoAway => "GOAWAY",
            FrameType::MaxPushId => "MAX_PUSH_ID",
            FrameType::DuplicatePush => "DUPLICATE_PUSH",
            FrameType::Unknown(_) => "UNKNOWN",
        }
    }

    /// True when this tag is an RFC 9114 §7.2.8 grease/reserved padding
    /// type (`0x1f * N + 0x21`). Such types still decode as
    /// [`FrameType::Unknown`]; this predicate is data for callers that
    /// want to recognise padding frames.
    pub fn is_grease_reserved(self) -> bool {
        is_grease_frame_type(self.as_u64())
    }
}

/// True when `value` matches the RFC 9114 §7.2.8 reserved/grease frame
/// type pattern `0x1f * N + 0x21` for non-negative `N` (i.e. 0x21,
/// 0x40, 0x5f, …). Grease frames have no semantics and exist to force
/// receivers to ignore unknown frame types.
pub fn is_grease_frame_type(value: u64) -> bool {
    value >= 0x21 && (value - 0x21).is_multiple_of(0x1f)
}

/// A decoded HTTP/3 frame header (RFC 9114 §7.1): frame type varint +
/// payload-length varint. The payload itself is **not** part of this
/// type and is never validated here — `len` may exceed the bytes
/// actually available after the header; bounding the payload is the
/// future transport's job, not this codec's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FrameHeader {
    /// Frame type tag.
    pub ty: FrameType,
    /// Declared payload length in bytes.
    pub len: u64,
}

impl FrameHeader {
    /// Encode as `type varint ++ length varint` (both minimal-length).
    /// [`H3Error::ValueTooLarge`] if either field exceeds
    /// [`MAX_VARINT_VALUE`].
    pub fn encode(&self) -> Result<Vec<u8>, H3Error> {
        encode_frame_header(self)
    }

    /// Decode a frame header from the front of `input`, returning
    /// `(header, bytes_consumed)`. Any truncation (in either varint)
    /// is [`H3Error::TruncatedFrameHeader`]. Payload presence is not
    /// checked (see the type docs).
    pub fn decode(input: &[u8]) -> Result<(FrameHeader, usize), H3Error> {
        decode_frame_header(input)
    }
}

/// Encode a [`FrameHeader`] as `type varint ++ length varint`.
pub fn encode_frame_header(header: &FrameHeader) -> Result<Vec<u8>, H3Error> {
    let mut out = encode_varint(header.ty.as_u64())?;
    out.extend_from_slice(&encode_varint(header.len)?);
    Ok(out)
}

/// Decode a [`FrameHeader`] from the front of `input`, returning
/// `(header, bytes_consumed)`. Non-canonical varints are accepted,
/// per [`decode_varint`]'s documented choice. Truncation in either
/// field maps to [`H3Error::TruncatedFrameHeader`]; payload bytes are
/// neither required nor consumed.
pub fn decode_frame_header(input: &[u8]) -> Result<(FrameHeader, usize), H3Error> {
    let (ty_value, ty_len) = decode_varint(input).map_err(|_| H3Error::TruncatedFrameHeader {
        available: input.len(),
    })?;
    let (len, len_len) =
        decode_varint(&input[ty_len..]).map_err(|_| H3Error::TruncatedFrameHeader {
            available: input.len(),
        })?;
    Ok((
        FrameHeader {
            ty: FrameType::from_u64(ty_value),
            len,
        },
        ty_len + len_len,
    ))
}

// ---------------------------------------------------------------------
// Alt-Svc discovery parsing (RFC 7838 subset)
// ---------------------------------------------------------------------

/// One parsed `Alt-Svc` alternative service (RFC 7838): a protocol id,
/// its authority (`host:port`), and the `ma` / `persist` parameters as
/// raw data. Nothing is resolved, stored, or expired here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AltSvcEntry {
    /// ALPN protocol id, e.g. `"h3"`, `"h2"`, `"http/1.1"`. Case is
    /// preserved as sent.
    pub protocol: String,
    /// Host from the authority; **empty means "same host as the
    /// origin"** (the `":443"` form). Bracketed IPv6 literals are
    /// stored without the brackets. No DNS or IDNA processing occurs.
    pub host: String,
    /// Explicit port from the authority (any syntactically valid
    /// `u16`, including 0 — this is a parse, not a connection attempt).
    pub port: u16,
    /// `ma=` max-age in seconds, as sent. `None` when absent or when
    /// the value was not a plain non-negative integer (an invalid `ma`
    /// invalidates only the parameter, not the entry). Expiry against
    /// a clock is the caller's job; this module never reads one.
    pub max_age: Option<u64>,
    /// `persist=` flag: `1` → `true`, `0` → `false`. Absent or invalid
    /// values leave `false`. Persisting entries is the caller's job.
    pub persist: bool,
}

/// Parse an `Alt-Svc` header field value (RFC 7838 subset) into
/// entries, in wire order.
///
/// Grammar handled: comma-separated `protocol-id=authority` entries,
/// where the authority is a quoted-string (`h3="alt.example:443"`) or
/// a bare token (`h3=alt.example:443`, `h3=:443`), followed by
/// `;`-separated `name=value` parameters (`ma`, `persist`, plus any
/// unknown parameters, which are ignored). Commas and semicolons
/// inside quoted strings do not split.
///
/// **Malformed entries are skipped, not fatal** (documented choice):
/// an entry with no `=`, an empty or non-token protocol id, a missing
/// or non-numeric/overflowing port, an unterminated quoted authority,
/// or a host containing whitespace/control characters or any of
/// `";,=/ ?#@[]:` contributes nothing, while well-formed neighbours
/// still parse. Empty input yields an empty list. An empty host
/// (`":443"`) is kept as `""` (same-host shorthand) — resolving it is
/// the caller's job. An absent port is malformed in this subset;
/// real `Alt-Svc` authorities carry an explicit port.
pub fn parse_alt_svc(value: &str) -> Vec<AltSvcEntry> {
    let mut entries = Vec::new();
    for raw_entry in split_unquoted(value, ',') {
        if let Some(entry) = parse_alt_svc_entry(&raw_entry) {
            entries.push(entry);
        }
    }
    entries
}

fn parse_alt_svc_entry(raw: &str) -> Option<AltSvcEntry> {
    let segments = split_unquoted(raw, ';');
    let (first, params) = segments.split_first()?;
    let (protocol_raw, authority_raw) = first.split_once('=')?;
    let protocol = unquote(protocol_raw.trim()).filter(|p| is_token(p))?;
    let authority = unquote(authority_raw.trim())?;
    let (host, port) = parse_authority(&authority)?;

    let mut max_age: Option<u64> = None;
    let mut persist = false;
    for param in params {
        let Some((name, value)) = param.split_once('=') else {
            continue; // valueless parameter: ignored, entry kept
        };
        let name = name.trim();
        let Some(value) = unquote(value.trim()) else {
            continue; // malformed quoting: ignore only this parameter
        };
        if name.eq_ignore_ascii_case("ma") {
            if !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()) {
                max_age = value.parse::<u64>().ok().or(max_age);
            }
        } else if name.eq_ignore_ascii_case("persist") {
            match value.as_str() {
                "1" => persist = true,
                "0" => persist = false,
                _ => {} // invalid persist value: parameter ignored
            }
        }
        // Unknown parameters are ignored (forward compatibility).
    }

    Some(AltSvcEntry {
        protocol,
        host,
        port,
        max_age,
        persist,
    })
}

/// Parse `host:port`, `[ipv6]:port`, or `:port` (empty host). The
/// whole authority must be consumed; no default port is invented.
fn parse_authority(authority: &str) -> Option<(String, u16)> {
    if let Some(rest) = authority.strip_prefix('[') {
        let end = rest.find(']')?;
        let host = &rest[..end];
        let port_str = rest[end + 1..].strip_prefix(':')?;
        // IPv6 literal subset: hex digits, colons, embedded IPv4 dots.
        if host.is_empty()
            || !host
                .bytes()
                .all(|b| b.is_ascii_hexdigit() || b == b':' || b == b'.')
        {
            return None;
        }
        return Some((host.to_string(), parse_port(port_str)?));
    }
    let (host, port_str) = authority.rsplit_once(':')?;
    let host = host.trim();
    if !host.is_empty() && !is_valid_host(host) {
        return None;
    }
    Some((host.to_string(), parse_port(port_str.trim())?))
}

fn parse_port(s: &str) -> Option<u16> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse::<u16>().ok()
}

fn is_valid_host(host: &str) -> bool {
    !host.chars().any(|c| {
        c.is_whitespace()
            || c.is_control()
            || matches!(
                c,
                '"' | ';' | ',' | '=' | '/' | '?' | '#' | '@' | '[' | ']' | ':'
            )
    })
}

fn is_token(s: &str) -> bool {
    !s.is_empty()
        && s.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'!' | b'#'
                        | b'$'
                        | b'%'
                        | b'&'
                        | b'\''
                        | b'*'
                        | b'+'
                        | b'-'
                        | b'.'
                        | b'^'
                        | b'_'
                        | b'`'
                        | b'|'
                        | b'~'
                        | b'/'
                )
        })
}

/// Split on `delimiter` characters that are not inside a quoted
/// string. Quotes and backslash escapes are preserved in the output
/// segments so [`unquote`] can interpret them afterwards.
fn split_unquoted(input: &str, delimiter: char) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut escaped = false;
    for ch in input.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        if in_quotes && ch == '\\' {
            current.push(ch);
            escaped = true;
            continue;
        }
        if ch == '"' {
            in_quotes = !in_quotes;
            current.push(ch);
            continue;
        }
        if ch == delimiter && !in_quotes {
            parts.push(std::mem::take(&mut current));
            continue;
        }
        current.push(ch);
    }
    parts.push(current);
    parts
}

/// Strip surrounding double quotes (resolving backslash escapes), or
/// return the input unchanged when it is not quoted. `None` when the
/// value opens a quote it never closes.
fn unquote(s: &str) -> Option<String> {
    if !s.starts_with('"') {
        return Some(s.to_string());
    }
    if s.len() < 2 || !s.ends_with('"') {
        return None;
    }
    let inner = &s[1..s.len() - 1];
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            // `\x` yields `x`; a trailing lone backslash yields `\`.
            out.push(chars.next().unwrap_or('\\'));
        } else {
            out.push(ch);
        }
    }
    Some(out)
}

// ---------------------------------------------------------------------
// Protocol selection (pure data decision)
// ---------------------------------------------------------------------

/// A protocol that selection can return, in `h3` / `h2` / `http/1.1`
/// terms. (Distinct from `h2::NegotiatedProtocol`: this enum is the
/// *output* of a pure selection over advertised ids, not a report of
/// an ALPN handshake — no handshake exists in this slice.)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SelectedProtocol {
    /// HTTP/3 (ALPN id `"h3"`).
    Http3,
    /// HTTP/2 (ALPN id `"h2"`).
    Http2,
    /// HTTP/1.1 (ALPN id `"http/1.1"`).
    Http11,
}

impl SelectedProtocol {
    /// Recognise an ALPN / `Alt-Svc` protocol id. Matching is exact
    /// and case-sensitive (`"h3"`, `"h2"`, `"http/1.1"`); draft ids
    /// such as `"h3-29"` and everything else return `None` and are
    /// ignored by selection.
    pub fn from_alpn_id(id: &str) -> Option<Self> {
        match id {
            "h3" => Some(SelectedProtocol::Http3),
            "h2" => Some(SelectedProtocol::Http2),
            "http/1.1" => Some(SelectedProtocol::Http11),
            _ => None,
        }
    }

    /// The ALPN id for this protocol.
    pub const fn as_alpn_id(self) -> &'static str {
        match self {
            SelectedProtocol::Http3 => "h3",
            SelectedProtocol::Http2 => "h2",
            SelectedProtocol::Http11 => "http/1.1",
        }
    }
}

/// Caller policy for [`select_protocol`] / [`select_from_alt_svc`].
///
/// The `Prefer*` variants name a first choice; any remaining protocols
/// fall back in the fixed modern order `h3 > h2 > h1`. So
/// `PreferHttp3` orders `[h3, h2, h1]`, `PreferHttp2` orders
/// `[h2, h3, h1]`, and `PreferHttp11` orders `[h1, h3, h2]`. The
/// `*Only` variants admit exactly one protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SelectionPolicy {
    /// Prefer h3, then h2, then h1. The default modern preference.
    PreferHttp3,
    /// Prefer h2, then h3, then h1.
    PreferHttp2,
    /// Prefer h1, then h3, then h2.
    PreferHttp11,
    /// HTTP/3 or nothing.
    Http3Only,
    /// HTTP/2 or nothing.
    Http2Only,
    /// HTTP/1.1 or nothing.
    Http11Only,
}

impl SelectionPolicy {
    /// The full preference order for this policy.
    pub const fn order(self) -> [SelectedProtocol; 3] {
        match self {
            SelectionPolicy::PreferHttp3 => [
                SelectedProtocol::Http3,
                SelectedProtocol::Http2,
                SelectedProtocol::Http11,
            ],
            SelectionPolicy::PreferHttp2 => [
                SelectedProtocol::Http2,
                SelectedProtocol::Http3,
                SelectedProtocol::Http11,
            ],
            SelectionPolicy::PreferHttp11 => [
                SelectedProtocol::Http11,
                SelectedProtocol::Http3,
                SelectedProtocol::Http2,
            ],
            SelectionPolicy::Http3Only => [
                SelectedProtocol::Http3,
                SelectedProtocol::Http3,
                SelectedProtocol::Http3,
            ],
            SelectionPolicy::Http2Only => [
                SelectedProtocol::Http2,
                SelectedProtocol::Http2,
                SelectedProtocol::Http2,
            ],
            SelectionPolicy::Http11Only => [
                SelectedProtocol::Http11,
                SelectedProtocol::Http11,
                SelectedProtocol::Http11,
            ],
        }
    }

    /// Whether this policy admits `protocol` at all. All `Prefer*`
    /// variants admit every recognised protocol; `*Only` variants
    /// admit only their own.
    pub const fn allows(self, protocol: SelectedProtocol) -> bool {
        match self {
            SelectionPolicy::PreferHttp3
            | SelectionPolicy::PreferHttp2
            | SelectionPolicy::PreferHttp11 => true,
            SelectionPolicy::Http3Only => matches!(protocol, SelectedProtocol::Http3),
            SelectionPolicy::Http2Only => matches!(protocol, SelectedProtocol::Http2),
            SelectionPolicy::Http11Only => matches!(protocol, SelectedProtocol::Http11),
        }
    }
}

/// Pick the protocol to use from `advertised` ALPN/`Alt-Svc` protocol
/// ids (plain strings, e.g. `["h2", "h3"]`) under `policy`.
///
/// Pure and total: unrecognised ids are ignored, and `None` means "no
/// advertised protocol is both recognised and allowed". Advertisement
/// order does not matter — only `policy` decides. No ALPN handshake,
/// certificate check, or connection exists here; this is the decision
/// *data* a future transport would consume.
pub fn select_protocol<'a>(
    advertised: impl IntoIterator<Item = &'a str>,
    policy: SelectionPolicy,
) -> Option<SelectedProtocol> {
    let recognised: Vec<SelectedProtocol> = advertised
        .into_iter()
        .filter_map(SelectedProtocol::from_alpn_id)
        .filter(|p| policy.allows(*p))
        .collect();
    policy
        .order()
        .into_iter()
        .find(|candidate| recognised.contains(candidate))
}

/// [`select_protocol`] over the protocol ids of parsed [`AltSvcEntry`]
/// values. Selection looks *only* at protocol ids: host, port, `ma`
/// expiry and `persist` are deliberately ignored (applying expiry
/// needs a clock, which this module never reads — filter entries
/// before calling if that matters to the caller).
pub fn select_from_alt_svc(
    entries: &[AltSvcEntry],
    policy: SelectionPolicy,
) -> Option<SelectedProtocol> {
    let ids: Vec<&str> = entries.iter().map(|e| e.protocol.as_str()).collect();
    select_protocol(ids, policy)
}

/// Convenience composition: parse an `Alt-Svc` field value with
/// [`parse_alt_svc`], then [`select_from_alt_svc`] over the result.
pub fn select_from_alt_svc_header(
    value: &str,
    policy: SelectionPolicy,
) -> Option<SelectedProtocol> {
    let entries = parse_alt_svc(value);
    select_from_alt_svc(&entries, policy)
}

#[cfg(test)]
mod tests {
    use super::*;

    // -- QUIC varints: RFC 9000 Appendix A.1 vectors ----------------

    #[test]
    fn rfc9000_appendix_a_vectors_decode() {
        // 0x25 -> 37 (1-byte form)
        assert_eq!(decode_varint(&[0x25]), Ok((37, 1)));
        // 0x7bbd -> 15293 (2-byte form)
        assert_eq!(decode_varint(&[0x7b, 0xbd]), Ok((15293, 2)));
        // 0x9d7f3e7d -> 494878333 (4-byte form)
        assert_eq!(
            decode_varint(&[0x9d, 0x7f, 0x3e, 0x7d]),
            Ok((494_878_333, 4))
        );
        // 0xc2197c5eff14e88c -> 151288809941952652 (8-byte form)
        assert_eq!(
            decode_varint(&[0xc2, 0x19, 0x7c, 0x5e, 0xff, 0x14, 0xe8, 0x8c]),
            Ok((151_288_809_941_952_652, 8))
        );
    }

    #[test]
    fn rfc9000_appendix_a_vectors_encode_minimally() {
        assert_eq!(encode_varint(37), Ok(vec![0x25]));
        assert_eq!(encode_varint(15293), Ok(vec![0x7b, 0xbd]));
        assert_eq!(encode_varint(494_878_333), Ok(vec![0x9d, 0x7f, 0x3e, 0x7d]));
        assert_eq!(
            encode_varint(151_288_809_941_952_652),
            Ok(vec![0xc2, 0x19, 0x7c, 0x5e, 0xff, 0x14, 0xe8, 0x8c])
        );
    }

    #[test]
    fn noncanonical_decode_is_accepted_and_reencodes_minimally() {
        // Documented choice (RFC 9000 §16 + App. A.1): 0x4025 also
        // decodes to 37, consuming 2 bytes, but encoding 37 is 1 byte.
        assert_eq!(decode_varint(&[0x40, 0x25]), Ok((37, 2)));
        assert_eq!(encode_varint(37), Ok(vec![0x25]));
        // A longer non-canonical form of the same value decodes too.
        assert_eq!(decode_varint(&[0x80, 0x00, 0x00, 0x25]), Ok((37, 4)));
        assert_eq!(decode_varint(&[0xc0, 0, 0, 0, 0, 0, 0, 37]), Ok((37, 8)));
    }

    #[test]
    fn varint_length_boundaries_encode_minimally() {
        let cases: [(u64, Vec<u8>); 8] = [
            (0, vec![0x00]),
            (63, vec![0x3f]),
            (64, vec![0x40, 0x40]),
            (16_383, vec![0x7f, 0xff]),
            (16_384, vec![0x80, 0x00, 0x40, 0x00]),
            ((1 << 30) - 1, vec![0xbf, 0xff, 0xff, 0xff]),
            (1 << 30, vec![0xc0, 0, 0, 0, 0x40, 0, 0, 0]),
            (MAX_VARINT_VALUE, vec![0xff; 8]),
        ];
        for (value, bytes) in cases {
            assert_eq!(encode_varint(value), Ok(bytes.clone()), "value {value}");
            assert_eq!(
                decode_varint(&bytes),
                Ok((value, bytes.len())),
                "value {value}"
            );
        }
    }

    #[test]
    fn varint_encode_rejects_values_above_the_maximum() {
        assert_eq!(
            encode_varint(MAX_VARINT_VALUE + 1),
            Err(H3Error::ValueTooLarge(MAX_VARINT_VALUE + 1))
        );
        assert_eq!(
            encode_varint(u64::MAX),
            Err(H3Error::ValueTooLarge(u64::MAX))
        );
    }

    #[test]
    fn varint_decode_reports_truncation_typed() {
        assert_eq!(
            decode_varint(&[]),
            Err(H3Error::TruncatedVarint {
                needed: 1,
                available: 0
            })
        );
        assert_eq!(
            decode_varint(&[0x40]),
            Err(H3Error::TruncatedVarint {
                needed: 2,
                available: 1
            })
        );
        assert_eq!(
            decode_varint(&[0x80, 0x00, 0x00]),
            Err(H3Error::TruncatedVarint {
                needed: 4,
                available: 3
            })
        );
        assert_eq!(
            decode_varint(&[0xc0; 7]),
            Err(H3Error::TruncatedVarint {
                needed: 8,
                available: 7
            })
        );
    }

    #[test]
    fn varint_decode_ignores_trailing_bytes() {
        assert_eq!(decode_varint(&[0x25, 0xff, 0xff]), Ok((37, 1)));
        assert_eq!(decode_u64(&[0x7b, 0xbd, 0x00]), Ok((15293, 2)));
        assert_eq!(encode_u64(37), encode_varint(37));
    }

    #[test]
    fn varint_round_trip_table() {
        for value in [
            0u64,
            1,
            62,
            63,
            64,
            300,
            15_293,
            16_383,
            16_384,
            494_878_333,
            (1 << 30) - 1,
            1 << 30,
            151_288_809_941_952_652,
            MAX_VARINT_VALUE,
        ] {
            let bytes = encode_varint(value).expect("in-range value encodes");
            assert_eq!(decode_varint(&bytes), Ok((value, bytes.len())));
        }
    }

    // -- Frame types and headers ------------------------------------

    #[test]
    fn frame_type_constants_and_names() {
        let known: [(FrameType, u64, &str); 8] = [
            (FrameType::Data, FRAME_TYPE_DATA, "DATA"),
            (FrameType::Headers, FRAME_TYPE_HEADERS, "HEADERS"),
            (FrameType::CancelPush, FRAME_TYPE_CANCEL_PUSH, "CANCEL_PUSH"),
            (FrameType::Settings, FRAME_TYPE_SETTINGS, "SETTINGS"),
            (
                FrameType::PushPromise,
                FRAME_TYPE_PUSH_PROMISE,
                "PUSH_PROMISE",
            ),
            (FrameType::GoAway, FRAME_TYPE_GOAWAY, "GOAWAY"),
            (FrameType::MaxPushId, FRAME_TYPE_MAX_PUSH_ID, "MAX_PUSH_ID"),
            (
                FrameType::DuplicatePush,
                FRAME_TYPE_DUPLICATE_PUSH,
                "DUPLICATE_PUSH",
            ),
        ];
        for (ty, value, name) in known {
            assert_eq!(ty.as_u64(), value);
            assert_eq!(FrameType::from_u64(value), ty);
            assert_eq!(ty.name(), name);
        }
        assert_eq!(FRAME_TYPE_DATA, 0x00);
        assert_eq!(FRAME_TYPE_HEADERS, 0x01);
        assert_eq!(FRAME_TYPE_CANCEL_PUSH, 0x03);
        assert_eq!(FRAME_TYPE_SETTINGS, 0x04);
        assert_eq!(FRAME_TYPE_PUSH_PROMISE, 0x05);
        assert_eq!(FRAME_TYPE_GOAWAY, 0x07);
        assert_eq!(FRAME_TYPE_MAX_PUSH_ID, 0x0d);
        assert_eq!(FRAME_TYPE_DUPLICATE_PUSH, 0x0e);
    }

    #[test]
    fn unknown_frame_types_are_preserved_verbatim() {
        // Includes the reserved HTTP/2-era values 0x02/0x06/0x08/0x09,
        // which this data-only slice keeps as Unknown (see enum docs).
        for value in [0x02u64, 0x06, 0x08, 0x09, 0x21, 0x1234, 494_878_333] {
            let ty = FrameType::from_u64(value);
            assert_eq!(ty, FrameType::Unknown(value));
            assert_eq!(ty.as_u64(), value);
            assert_eq!(ty.name(), "UNKNOWN");
        }
    }

    #[test]
    fn grease_frame_types_match_the_rfc9114_pattern() {
        // 0x1f * N + 0x21 for N = 0, 1, 2, ...
        for value in [0x21u64, 0x40, 0x5f, 0x7e] {
            assert!(is_grease_frame_type(value), "{value:#x}");
            assert!(FrameType::from_u64(value).is_grease_reserved());
        }
        for value in [0x00u64, 0x20, 0x22, 0x41] {
            assert!(!is_grease_frame_type(value), "{value:#x}");
        }
        assert!(!FrameType::Data.is_grease_reserved());
    }

    #[test]
    fn frame_header_round_trips() {
        let h = FrameHeader {
            ty: FrameType::Data,
            len: 0,
        };
        assert_eq!(h.encode(), Ok(vec![0x00, 0x00]));
        assert_eq!(FrameHeader::decode(&[0x00, 0x00]), Ok((h, 2)));

        let h = FrameHeader {
            ty: FrameType::Headers,
            len: 300,
        };
        // type 0x01 ++ len 300 as 0x412c
        assert_eq!(encode_frame_header(&h), Ok(vec![0x01, 0x41, 0x2c]));
        assert_eq!(decode_frame_header(&[0x01, 0x41, 0x2c]), Ok((h, 3)));

        let h = FrameHeader {
            ty: FrameType::Unknown(0x1234),
            len: 5,
        };
        // type 0x1234 as 0x5234 ++ len 0x05
        assert_eq!(h.encode(), Ok(vec![0x52, 0x34, 0x05]));
        assert_eq!(FrameHeader::decode(&[0x52, 0x34, 0x05]), Ok((h, 3)));

        let h = FrameHeader {
            ty: FrameType::Unknown(494_878_333),
            len: MAX_VARINT_VALUE,
        };
        let bytes = h.encode().expect("in-range header encodes");
        assert_eq!(decode_frame_header(&bytes), Ok((h, bytes.len())));
    }

    #[test]
    fn frame_header_decode_accepts_noncanonical_varints() {
        // type HEADERS as 0x4001, len 5 as 0x4005: accepted per the
        // varint choice, consuming all 4 bytes.
        assert_eq!(
            decode_frame_header(&[0x40, 0x01, 0x40, 0x05]),
            Ok((
                FrameHeader {
                    ty: FrameType::Headers,
                    len: 5
                },
                4
            ))
        );
    }

    #[test]
    fn frame_header_decode_does_not_require_the_payload() {
        // Documented non-semantics: len=100 (varint 0x4064, since
        // 100 exceeds the 1-byte range) with no payload bytes at all
        // still decodes the header (consumed = header bytes only).
        assert_eq!(
            decode_frame_header(&[0x00, 0x40, 0x64]),
            Ok((
                FrameHeader {
                    ty: FrameType::Data,
                    len: 100
                },
                3
            ))
        );
        // Trailing payload bytes are left for the caller.
        assert_eq!(
            decode_frame_header(&[0x00, 0x02, b'a', b'b']),
            Ok((
                FrameHeader {
                    ty: FrameType::Data,
                    len: 2
                },
                2
            ))
        );
    }

    #[test]
    fn frame_header_truncation_is_typed() {
        assert_eq!(
            decode_frame_header(&[]),
            Err(H3Error::TruncatedFrameHeader { available: 0 })
        );
        // Type present, length missing.
        assert_eq!(
            decode_frame_header(&[0x04]),
            Err(H3Error::TruncatedFrameHeader { available: 1 })
        );
        // Type present, length half-written (4-byte form, 2 bytes).
        assert_eq!(
            decode_frame_header(&[0x04, 0x80, 0x00]),
            Err(H3Error::TruncatedFrameHeader { available: 3 })
        );
        // Type varint itself truncated (2-byte form, 1 byte).
        assert_eq!(
            decode_frame_header(&[0x40]),
            Err(H3Error::TruncatedFrameHeader { available: 1 })
        );
    }

    #[test]
    fn frame_header_encode_rejects_oversized_fields() {
        let bad_len = FrameHeader {
            ty: FrameType::Data,
            len: MAX_VARINT_VALUE + 1,
        };
        assert_eq!(
            bad_len.encode(),
            Err(H3Error::ValueTooLarge(MAX_VARINT_VALUE + 1))
        );
        let bad_ty = FrameHeader {
            ty: FrameType::Unknown(MAX_VARINT_VALUE + 1),
            len: 0,
        };
        assert_eq!(
            encode_frame_header(&bad_ty),
            Err(H3Error::ValueTooLarge(MAX_VARINT_VALUE + 1))
        );
    }

    // -- Alt-Svc parsing ---------------------------------------------

    #[test]
    fn alt_svc_simple_unquoted_entry() {
        let entries = parse_alt_svc("h3=alt.example.com:443");
        assert_eq!(
            entries,
            vec![AltSvcEntry {
                protocol: "h3".to_string(),
                host: "alt.example.com".to_string(),
                port: 443,
                max_age: None,
                persist: false,
            }]
        );
    }

    #[test]
    fn alt_svc_quoted_empty_host_means_same_host() {
        // The RFC 9114 §3.1.1 example shape: h3=":50781"
        let entries = parse_alt_svc(r#"h3=":50781""#);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].protocol, "h3");
        assert_eq!(entries[0].host, "");
        assert_eq!(entries[0].port, 50781);
    }

    #[test]
    fn alt_svc_quoted_host_with_ma_parameter() {
        let entries = parse_alt_svc(r#"h3="alt.example.com:443"; ma=2592000"#);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].host, "alt.example.com");
        assert_eq!(entries[0].max_age, Some(2_592_000));
        assert!(!entries[0].persist);
    }

    #[test]
    fn alt_svc_persist_parameter() {
        let entries = parse_alt_svc("h2=example.com:8443; persist=1; ma=60");
        assert_eq!(entries.len(), 1);
        assert!(entries[0].persist);
        assert_eq!(entries[0].max_age, Some(60));

        let entries = parse_alt_svc("h2=example.com:8443; persist=0");
        assert!(!entries[0].persist);
        assert_eq!(entries[0].max_age, None);
    }

    #[test]
    fn alt_svc_multiple_entries_preserve_order() {
        let entries =
            parse_alt_svc(r#"h3=":443"; ma=3600, h2="example.net:8443", http/1.1=example.org:80"#);
        let protocols: Vec<&str> = entries.iter().map(|e| e.protocol.as_str()).collect();
        assert_eq!(protocols, vec!["h3", "h2", "http/1.1"]);
        assert_eq!(entries[0].max_age, Some(3600));
        assert_eq!(entries[1].host, "example.net");
        assert_eq!(entries[1].port, 8443);
        assert_eq!(entries[2].port, 80);
    }

    #[test]
    fn alt_svc_malformed_entries_are_skipped() {
        // Garbage, empty protocol, missing port, bad port and an
        // over-range port are skipped; the valid neighbours survive.
        let entries = parse_alt_svc(
            "garbage, h3=:443, =no-protocol:443, h2=missing-port, \
             h3=bad.example:notaport, h2=big.example:99999, h2=good.example:443",
        );
        let protocols: Vec<&str> = entries.iter().map(|e| e.protocol.as_str()).collect();
        assert_eq!(protocols, vec!["h3", "h2"]);
        assert_eq!(entries[0].host, "");
        assert_eq!(entries[1].host, "good.example");
    }

    #[test]
    fn alt_svc_invalid_ma_and_unknown_params_are_ignored() {
        // Invalid ma invalidates only the parameter, not the entry;
        // unknown parameters are ignored outright.
        let entries = parse_alt_svc("h3=host.example:443; ma=soon; foo=bar; bare");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].max_age, None);
        assert!(!entries[0].persist);
    }

    #[test]
    fn alt_svc_ipv6_authority() {
        let entries = parse_alt_svc(r#"h3="[2001:db8::1]:8443""#);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].host, "2001:db8::1");
        assert_eq!(entries[0].port, 8443);
    }

    #[test]
    fn alt_svc_empty_and_blank_input_yield_no_entries() {
        assert!(parse_alt_svc("").is_empty());
        assert!(parse_alt_svc("   ").is_empty());
        assert!(parse_alt_svc(",, ,").is_empty());
        assert!(parse_alt_svc("no-equals-anywhere").is_empty());
    }

    #[test]
    fn alt_svc_unterminated_quote_entry_is_skipped() {
        assert!(parse_alt_svc(r#"h3="unterminated:443"#).is_empty());
    }

    // -- Protocol selection ------------------------------------------

    #[test]
    fn alpn_id_mapping_is_exact_and_case_sensitive() {
        assert_eq!(
            SelectedProtocol::from_alpn_id("h3"),
            Some(SelectedProtocol::Http3)
        );
        assert_eq!(
            SelectedProtocol::from_alpn_id("h2"),
            Some(SelectedProtocol::Http2)
        );
        assert_eq!(
            SelectedProtocol::from_alpn_id("http/1.1"),
            Some(SelectedProtocol::Http11)
        );
        assert_eq!(SelectedProtocol::from_alpn_id("H3"), None);
        assert_eq!(SelectedProtocol::from_alpn_id("h3-29"), None);
        assert_eq!(SelectedProtocol::from_alpn_id(""), None);
        for p in [
            SelectedProtocol::Http3,
            SelectedProtocol::Http2,
            SelectedProtocol::Http11,
        ] {
            assert_eq!(SelectedProtocol::from_alpn_id(p.as_alpn_id()), Some(p));
        }
    }

    #[test]
    fn selection_preference_orders_are_pinned() {
        use SelectedProtocol::{Http11, Http2, Http3};
        assert_eq!(SelectionPolicy::PreferHttp3.order(), [Http3, Http2, Http11]);
        assert_eq!(SelectionPolicy::PreferHttp2.order(), [Http2, Http3, Http11]);
        assert_eq!(
            SelectionPolicy::PreferHttp11.order(),
            [Http11, Http3, Http2]
        );
        let all = ["http/1.1", "h2", "h3"];
        assert_eq!(
            select_protocol(all, SelectionPolicy::PreferHttp3),
            Some(Http3)
        );
        assert_eq!(
            select_protocol(all, SelectionPolicy::PreferHttp2),
            Some(Http2)
        );
        assert_eq!(
            select_protocol(all, SelectionPolicy::PreferHttp11),
            Some(Http11)
        );
    }

    #[test]
    fn selection_uses_policy_not_advertisement_order() {
        use SelectedProtocol::{Http11, Http2, Http3};
        assert_eq!(
            select_protocol(["h2", "h3"], SelectionPolicy::PreferHttp3),
            Some(Http3)
        );
        assert_eq!(
            select_protocol(["h3", "h2"], SelectionPolicy::PreferHttp2),
            Some(Http2)
        );
        // Fallback within PreferHttp11: h3 before h2 (documented order).
        assert_eq!(
            select_protocol(["h2", "h3"], SelectionPolicy::PreferHttp11),
            Some(Http3)
        );
        assert_eq!(
            select_protocol(["h2"], SelectionPolicy::PreferHttp3),
            Some(Http2)
        );
        assert_eq!(
            select_protocol(["http/1.1"], SelectionPolicy::PreferHttp2),
            Some(Http11)
        );
    }

    #[test]
    fn selection_only_policies_admit_one_protocol() {
        use SelectedProtocol::Http3;
        assert_eq!(
            select_protocol(["h3"], SelectionPolicy::Http3Only),
            Some(Http3)
        );
        assert_eq!(select_protocol(["h2"], SelectionPolicy::Http3Only), None);
        assert_eq!(
            select_protocol(["h3", "h2", "http/1.1"], SelectionPolicy::Http11Only),
            Some(SelectedProtocol::Http11)
        );
        assert!(!SelectionPolicy::Http2Only.allows(SelectedProtocol::Http3));
        assert!(SelectionPolicy::PreferHttp3.allows(SelectedProtocol::Http11));
    }

    #[test]
    fn selection_ignores_unknown_and_empty_advertisements() {
        use SelectedProtocol::Http3;
        assert_eq!(
            select_protocol(Vec::<&str>::new(), SelectionPolicy::PreferHttp3),
            None
        );
        assert_eq!(
            select_protocol(["quic", "h3-29", "H3"], SelectionPolicy::PreferHttp3),
            None
        );
        assert_eq!(
            select_protocol(["quic", "h3"], SelectionPolicy::PreferHttp3),
            Some(Http3)
        );
    }

    #[test]
    fn selection_from_alt_svc_entries() {
        use SelectedProtocol::{Http2, Http3};
        let entries = parse_alt_svc(r#"h2=":8443", h3=":443"; ma=3600"#);
        assert_eq!(
            select_from_alt_svc(&entries, SelectionPolicy::PreferHttp3),
            Some(Http3)
        );
        assert_eq!(
            select_from_alt_svc(&entries, SelectionPolicy::PreferHttp2),
            Some(Http2)
        );
        assert_eq!(select_from_alt_svc(&[], SelectionPolicy::PreferHttp3), None);
    }

    #[test]
    fn selection_from_alt_svc_header_skips_garbage() {
        use SelectedProtocol::Http3;
        assert_eq!(
            select_from_alt_svc_header(
                "garbage, h3=\":443\"; ma=60, h2=\":8443\"",
                SelectionPolicy::PreferHttp3
            ),
            Some(Http3)
        );
        assert_eq!(
            select_from_alt_svc_header("garbage only", SelectionPolicy::PreferHttp3),
            None
        );
    }

    #[test]
    fn selection_ignores_ma_expiry_by_documented_design() {
        // ma=0 would be expired under any clock, but selection never
        // reads a clock and looks only at protocol ids — callers must
        // filter expired entries themselves (see function docs).
        use SelectedProtocol::Http3;
        let entries = parse_alt_svc(r#"h3=":443"; ma=0"#);
        assert_eq!(entries[0].max_age, Some(0));
        assert_eq!(
            select_from_alt_svc(&entries, SelectionPolicy::PreferHttp3),
            Some(Http3)
        );
    }

    #[test]
    fn error_display_is_typed_and_informative() {
        assert!(H3Error::TruncatedVarint {
            needed: 8,
            available: 3
        }
        .to_string()
        .contains("8"));
        assert!(H3Error::ValueTooLarge(u64::MAX)
            .to_string()
            .contains("exceeds"));
        assert!(H3Error::TruncatedFrameHeader { available: 1 }
            .to_string()
            .contains("frame header"));
    }
}
