//! Single-range parsing and synthesis from a complete stored response.
//!
//! **Status: Implemented and tested** for single ranges. A `206` response is
//! never stored (see [`super::store`]); instead a ranged request may be
//! answered by slicing a fresh, complete stored `200`. Multi-range and
//! malformed requests are reported as [`RangeParse::Unsupported`] and bypass
//! the cache entirely (the server answers, typically `416`).
//!
//! There is no partial merging into a stored `200`, no `If-Range`, and no
//! suffix-range synthesis across variants.

use crate::cache::store::StoredResponse;
use crate::http::{Headers, Response};

/// One parsed single byte range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RangeSpec {
    /// `bytes=start-end` or `bytes=start-`.
    From { start: u64, end: Option<u64> },
    /// `bytes=-len` (the last `len` bytes).
    Suffix { len: u64 },
}

/// Classification of a request's `Range` header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RangeParse {
    /// No `Range` header.
    Absent,
    /// Exactly one well-formed byte range.
    Single(RangeSpec),
    /// Multi-range, malformed, a non-byte unit, or an invalid bound.
    Unsupported,
}

/// A parsed `Content-Range: bytes start-end/total` value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContentRange {
    pub start: u64,
    pub end: u64,
    pub total: Option<u64>,
}

fn parse_u64(text: &str) -> Option<u64> {
    let text = text.trim();
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// Parse the `Range` request header.
pub fn parse_range(headers: &Headers) -> RangeParse {
    let Some(value) = headers.get("range") else {
        return RangeParse::Absent;
    };
    let value = value.trim();
    let Some((unit, rest)) = value.split_once('=') else {
        return RangeParse::Unsupported;
    };
    if !unit.trim().eq_ignore_ascii_case("bytes") {
        return RangeParse::Unsupported;
    }
    if rest.contains(',') {
        return RangeParse::Unsupported;
    }
    let Some((left, right)) = rest.split_once('-') else {
        return RangeParse::Unsupported;
    };
    let (left, right) = (left.trim(), right.trim());
    match (left.is_empty(), right.is_empty()) {
        (true, true) => RangeParse::Unsupported,
        (true, false) => match parse_u64(right) {
            Some(len) if len > 0 => RangeParse::Single(RangeSpec::Suffix { len }),
            _ => RangeParse::Unsupported,
        },
        (false, true) => match parse_u64(left) {
            Some(start) => RangeParse::Single(RangeSpec::From { start, end: None }),
            None => RangeParse::Unsupported,
        },
        (false, false) => match (parse_u64(left), parse_u64(right)) {
            (Some(start), Some(end)) if end >= start => RangeParse::Single(RangeSpec::From {
                start,
                end: Some(end),
            }),
            _ => RangeParse::Unsupported,
        },
    }
}

/// Parse a `Content-Range` response header (`bytes s-e/total` or `.../*`).
/// The `bytes */total` form (used with `416`) returns `None`.
pub fn parse_content_range(headers: &Headers) -> Option<ContentRange> {
    let value = headers.get("content-range")?.trim();
    // The wire form is `bytes start-end/total` (space, not '=').
    let rest = value
        .strip_prefix("bytes")
        .or_else(|| value.strip_prefix("Bytes"))
        .or_else(|| value.strip_prefix("BYTES"))?
        .trim_start()
        .trim_start_matches('=')
        .trim_start();
    let (range, total) = rest.split_once('/')?;
    let (start, end) = range.split_once('-')?;
    Some(ContentRange {
        start: parse_u64(start)?,
        end: parse_u64(end)?,
        total: if total.trim() == "*" {
            None
        } else {
            Some(parse_u64(total)?)
        },
    })
}

/// Resolve a spec against a body length, returning inclusive `(start, end)`.
pub fn resolve(spec: &RangeSpec, len: u64) -> Option<(u64, u64)> {
    if len == 0 {
        return None;
    }
    match *spec {
        RangeSpec::From { start, end } => {
            if start >= len {
                return None;
            }
            let end = end.unwrap_or(len - 1).min(len - 1);
            if end < start {
                return None;
            }
            Some((start, end))
        }
        RangeSpec::Suffix { len: suffix } => {
            if suffix == 0 {
                return None;
            }
            let n = suffix.min(len);
            Some((len - n, len - 1))
        }
    }
}

/// Synthesize a `206` response by slicing a stored response.
pub fn slice_stored_response(stored: &StoredResponse, spec: &RangeSpec) -> Option<Response> {
    let (start, end) = resolve(spec, stored.body.len() as u64)?;
    let mut headers = stored.headers.clone();
    headers.remove("content-length");
    headers.remove("content-range");
    let total = stored.body.len() as u64;
    headers.insert(
        "Content-Range",
        format!("bytes {}-{}/{}", start, end, total),
    );
    headers.insert("Content-Length", (end - start + 1).to_string());
    let mut response = Response::new(206, stored.body[start as usize..=end as usize].to_vec());
    response.headers = headers;
    Some(response)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::store::StoredResponse;
    use std::time::SystemTime;

    fn headers(pairs: &[(&str, &str)]) -> Headers {
        let mut h = Headers::new();
        for (n, v) in pairs {
            h.insert(*n, *v);
        }
        h
    }

    #[test]
    fn parses_single_ranges() {
        assert_eq!(parse_range(&Headers::new()), RangeParse::Absent);
        assert_eq!(
            parse_range(&headers(&[("Range", "bytes=5-7")])),
            RangeParse::Single(RangeSpec::From {
                start: 5,
                end: Some(7)
            })
        );
        assert_eq!(
            parse_range(&headers(&[("Range", "bytes=5-")])),
            RangeParse::Single(RangeSpec::From {
                start: 5,
                end: None
            })
        );
        assert_eq!(
            parse_range(&headers(&[("Range", "bytes=-3")])),
            RangeParse::Single(RangeSpec::Suffix { len: 3 })
        );
    }

    #[test]
    fn rejects_multi_and_malformed_ranges() {
        for value in [
            "bytes=0-1,3-4",
            "items=0-1",
            "bytes=7-5",
            "bytes=-0",
            "bytes=-",
            "bytes=abc-def",
            "bytes=5",
        ] {
            assert_eq!(
                parse_range(&headers(&[("Range", value)])),
                RangeParse::Unsupported,
                "{value}"
            );
        }
    }

    #[test]
    fn resolves_bounds_with_clamping() {
        assert_eq!(
            resolve(
                &RangeSpec::From {
                    start: 5,
                    end: None
                },
                8
            ),
            Some((5, 7))
        );
        assert_eq!(
            resolve(
                &RangeSpec::From {
                    start: 5,
                    end: Some(99)
                },
                8
            ),
            Some((5, 7))
        );
        assert_eq!(resolve(&RangeSpec::Suffix { len: 3 }, 8), Some((5, 7)));
        assert_eq!(resolve(&RangeSpec::Suffix { len: 99 }, 8), Some((0, 7)));
        assert_eq!(
            resolve(
                &RangeSpec::From {
                    start: 8,
                    end: None
                },
                8
            ),
            None
        );
    }

    #[test]
    fn parses_content_range() {
        assert_eq!(
            parse_content_range(&headers(&[("Content-Range", "bytes 5-7/8")])),
            Some(ContentRange {
                start: 5,
                end: 7,
                total: Some(8)
            })
        );
        assert_eq!(
            parse_content_range(&headers(&[("Content-Range", "bytes 5-7/*")])),
            Some(ContentRange {
                start: 5,
                end: 7,
                total: None
            })
        );
        assert_eq!(
            parse_content_range(&headers(&[("Content-Range", "bytes */8")])),
            None
        );
    }

    #[test]
    fn slice_rewrites_status_and_headers() {
        let mut response = Response::new(200, b"abcdefgh".to_vec());
        response.headers.insert("ETag", "\"x\"");
        let stored = StoredResponse::from_response(&response, SystemTime::UNIX_EPOCH);
        let sliced = slice_stored_response(
            &stored,
            &RangeSpec::From {
                start: 2,
                end: Some(4),
            },
        )
        .unwrap();
        assert_eq!(sliced.status, 206);
        assert_eq!(sliced.body, b"cde");
        assert_eq!(sliced.headers.get("content-range"), Some("bytes 2-4/8"));
        assert_eq!(sliced.headers.get("content-length"), Some("3"));
        assert_eq!(sliced.headers.get("etag"), Some("\"x\""));
    }
}
