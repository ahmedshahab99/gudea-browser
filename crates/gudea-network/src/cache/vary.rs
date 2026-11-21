//! RFC 9111 §4.1 `Vary` support: variant selection for stored responses.
//!
//! **Status: Implemented and tested.** All decisions are pure functions of
//! injected header maps; no clock or network is involved.
//!
//! A `Vary` response header names the *request* header fields that may have
//! influenced the representation the server selected. A stored response may
//! only be reused for a later request that sends the same values for all of
//! those fields. Two special cases matter:
//!
//! * no `Vary` header → one representation, reusable for every request;
//! * `Vary: *` → the selecting factors are unknowable, so the response must
//!   **never** be reused (RFC 9111 §4.1: a cache MUST NOT use it without
//!   revalidation; this implementation chooses the stricter never-reuse rule).
//!
//! Multiple `Vary` field lines are merged. Field names are ASCII
//! case-insensitive and are canonicalized to lowercase; an empty field line
//! contributes nothing.

use crate::http::Headers;

/// A parsed `Vary` declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Vary {
    /// No usable `Vary` field: the response has a single representation.
    Absent,
    /// `Vary: *`: never reusable.
    Any,
    /// Sorted, de-duplicated, lowercase request field names that select the
    /// representation.
    Fields(Vec<String>),
}

impl Vary {
    /// Parse `Vary` from a set of response headers.
    pub fn from_headers(headers: &Headers) -> Self {
        parse_vary(headers)
    }

    /// `false` only for `Vary: *`.
    pub fn is_reusable(&self) -> bool {
        !matches!(self, Vary::Any)
    }

    /// The field names, when this is `Vary: <fields>`.
    pub fn fields(&self) -> &[String] {
        match self {
            Vary::Fields(fields) => fields,
            _ => &[],
        }
    }

    /// Build the variant key this declaration implies for `request`.
    ///
    /// `None` for `Vary: *` (no key can make it reusable).
    pub fn variant_key(&self, request: &Headers) -> Option<VariantKey> {
        match self {
            Vary::Any => None,
            Vary::Absent => Some(VariantKey::default()),
            Vary::Fields(_) => Some(VariantKey::from_request(self, request)),
        }
    }
}

/// The normalized values of every `Vary`-listed field in one request.
///
/// Values are trimmed and kept in wire order; a field that is absent is
/// represented by an empty value list, which is distinct from a present field
/// with an empty value (one empty string). This matches RFC 9111's requirement
/// that "no header field" and "an empty header field" are different variants.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VariantKey {
    /// `(lowercase field name, values)` pairs sorted by name.
    fields: Vec<(String, Vec<String>)>,
}

impl VariantKey {
    /// Derive a key from a request for the fields named by `vary`.
    pub fn from_request(vary: &Vary, request: &Headers) -> Self {
        let mut fields: Vec<(String, Vec<String>)> = vary
            .fields()
            .iter()
            .map(|name| {
                let values = request
                    .get_all(name)
                    .iter()
                    .map(|value| value.trim().to_string())
                    .collect();
                (name.clone(), values)
            })
            .collect();
        fields.sort_by(|a, b| a.0.cmp(&b.0));
        VariantKey { fields }
    }

    /// Rebuild a key from persisted `(name, values)` pairs. Used by the
    /// first-party cache decoder; the pairs are trusted to be sorted already
    /// (the encoder wrote them that way).
    pub fn from_parts(fields: Vec<(String, Vec<String>)>) -> Self {
        VariantKey { fields }
    }

    /// The `(name, values)` pairs of this key, sorted by name.
    pub fn fields(&self) -> &[(String, Vec<String>)] {
        &self.fields
    }
}

/// Parse and merge every `Vary` field line of a response.
///
/// `*` wins over any other token: once the selecting factors are unknown the
/// response is never reusable, regardless of other listed fields.
pub fn parse_vary(headers: &Headers) -> Vary {
    let mut names = Vec::new();
    let mut any = false;
    for value in headers.get_all("vary") {
        for token in value.split(',') {
            let token = token.trim();
            if token.is_empty() {
                continue;
            }
            if token == "*" {
                any = true;
            } else {
                names.push(token.to_ascii_lowercase());
            }
        }
    }
    if any {
        return Vary::Any;
    }
    names.sort();
    names.dedup();
    if names.is_empty() {
        Vary::Absent
    } else {
        Vary::Fields(names)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&str, &str)]) -> Headers {
        let mut h = Headers::new();
        for (name, value) in pairs {
            h.append(*name, *value);
        }
        h
    }

    #[test]
    fn absent_vary_is_reusable_with_one_universal_key() {
        let vary = parse_vary(&headers(&[("Server", "test")]));
        assert_eq!(vary, Vary::Absent);
        assert!(vary.is_reusable());
        assert_eq!(
            vary.variant_key(&Headers::new()),
            Some(VariantKey::default())
        );
        assert_eq!(vary.fields(), &[] as &[String]);
    }

    #[test]
    fn empty_vary_field_line_is_absent() {
        let vary = parse_vary(&headers(&[("Vary", "   ")]));
        assert_eq!(vary, Vary::Absent);
        let vary = parse_vary(&headers(&[("Vary", " , , ")]));
        assert_eq!(vary, Vary::Absent);
    }

    #[test]
    fn parses_single_and_multiple_field_names() {
        let vary = parse_vary(&headers(&[("Vary", "Accept-Encoding")]));
        assert_eq!(vary, Vary::Fields(vec!["accept-encoding".into()]));
        let vary = parse_vary(&headers(&[("Vary", "Accept-Language, Accept-Encoding")]));
        assert_eq!(
            vary,
            Vary::Fields(vec!["accept-encoding".into(), "accept-language".into()])
        );
    }

    #[test]
    fn multiple_vary_lines_are_merged_and_deduplicated() {
        let vary = parse_vary(&headers(&[
            ("Vary", "accept-encoding"),
            ("vary", "Accept-Encoding, X-Test"),
        ]));
        assert_eq!(
            vary,
            Vary::Fields(vec!["accept-encoding".into(), "x-test".into()])
        );
    }

    #[test]
    fn star_is_never_reusable_and_wins_over_other_fields() {
        for raw in ["*", "Accept-Encoding, *", "*, X-Test"] {
            let vary = parse_vary(&headers(&[("Vary", raw)]));
            assert_eq!(vary, Vary::Any, "raw = {raw}");
            assert!(!vary.is_reusable());
            assert_eq!(vary.variant_key(&Headers::new()), None);
        }
    }

    #[test]
    fn variant_key_trims_values_and_keeps_absent_distinct_from_empty() {
        let vary = Vary::Fields(vec!["accept-encoding".into()]);
        let present = headers(&[("Accept-Encoding", " gzip ")]);
        assert_eq!(
            vary.variant_key(&present),
            Some(VariantKey {
                fields: vec![("accept-encoding".into(), vec!["gzip".into()])],
            })
        );
        let empty = headers(&[("Accept-Encoding", "")]);
        assert_eq!(
            vary.variant_key(&empty),
            Some(VariantKey {
                fields: vec![("accept-encoding".into(), vec![String::new()])],
            })
        );
        let absent = Headers::new();
        assert_eq!(
            vary.variant_key(&absent),
            Some(VariantKey {
                fields: vec![("accept-encoding".into(), Vec::new())],
            })
        );
        assert_ne!(vary.variant_key(&empty), vary.variant_key(&absent));
    }

    #[test]
    fn variant_key_preserves_multiple_values_in_wire_order() {
        let vary = Vary::Fields(vec!["x-a".into()]);
        let request = headers(&[("X-A", "one"), ("x-a", "two")]);
        let key = vary.variant_key(&request).unwrap();
        assert_eq!(
            key.fields()[0].1,
            vec!["one".to_string(), "two".to_string()]
        );
        let reversed = headers(&[("X-A", "two"), ("x-a", "one")]);
        assert_ne!(key, vary.variant_key(&reversed).unwrap());
    }

    #[test]
    fn variant_keys_are_order_independent_for_distinct_fields() {
        let vary = parse_vary(&headers(&[("Vary", "X-B, X-A")]));
        let one = headers(&[("X-A", "a"), ("X-B", "b")]);
        let two = headers(&[("X-B", "b"), ("x-a", "a")]);
        assert_eq!(vary.variant_key(&one), vary.variant_key(&two));
    }
}
