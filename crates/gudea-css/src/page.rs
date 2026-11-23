//! Structured `@page` data (size and margins) parsed as **data only**.
//!
//! The stylesheet AST keeps at-rule blocks that are not rule lists as verbatim
//! raw text so that `parse -> to_css -> parse -> to_css` stays a fixed point.
//! This module adds an *additive* structured view of `@page` bodies without
//! changing serialization: [`AtRule::page`](crate::stylesheet::AtRule::page)
//! is `Some` for `@page` rules whose body was recognized, and
//! [`Stylesheet::page_rules`](crate::Stylesheet::page_rules) collects them.
//!
//! # Documented subset
//!
//! - Descriptors `size` and `margin` / `margin-top` / `margin-right` /
//!   `margin-bottom` / `margin-left` are recognized.
//! - `size` accepts a named page keyword (`a4`, `letter`, …), two explicit
//!   lengths (`210mm 297mm`), `auto`, and an optional `portrait` /
//!   `landscape` orientation modifier. Values are kept verbatim as strings;
//!   resolving them to pixels is the style/layout layer's job
//!   (`gudea_engine::page`).
//! - Margins accept 1–4 values expanded with CSS shorthand rules; `auto` is
//!   kept as a literal value. Percentages and unsupported units are kept as
//!   raw text and rejected by the consumer.
//! - Unknown descriptors, malformed values and nested at-rules are ignored:
//!   a partially recognized rule still contributes whatever parsed, and a
//!   rule with nothing recognized yields `None`. Nothing is guessed or faked.

use crate::token::Token;
use crate::Tokenizer;

/// A parsed `size` descriptor value (verbatim lengths/keywords).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageSize {
    /// No usable `size` descriptor (also the value of `size: auto`).
    Auto,
    /// A named page size keyword, lower-cased (`a4`, `letter`, …).
    Named(String),
    /// Two explicit lengths (`width height`), kept verbatim.
    Lengths { width: String, height: String },
    /// A size with a `landscape` orientation modifier.
    Landscape(Box<PageSize>),
    /// A size with a `portrait` orientation modifier.
    Portrait(Box<PageSize>),
}

/// The four margin edges of a page, as verbatim descriptor values.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PageMargin {
    pub top: Option<String>,
    pub right: Option<String>,
    pub bottom: Option<String>,
    pub left: Option<String>,
}

/// Structured data of one `@page` rule.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PageRule {
    /// The page selector prelude, trimmed and lower-cased: `""`, `:left`,
    /// `:right`, `:first`, or a named page. Verbatim data, never matched here.
    pub selector: String,
    /// Parsed `size` descriptor, if present and recognized.
    pub size: Option<PageSize>,
    /// Parsed margin descriptors (any subset of the four edges).
    pub margin: PageMargin,
}

/// Parses the raw body (including its outer braces) of an `@page` rule.
///
/// Returns `None` when no descriptor was recognized. The original raw body is
/// still used for serialization, so this never affects the fixed point.
pub fn parse_page_rule(prelude: &str, raw_block: &str) -> Option<PageRule> {
    let result = Tokenizer::tokenize(raw_block);
    let toks: Vec<Token> = result.tokens.into_iter().map(|s| s.token).collect();
    let mut start = 0usize;
    let mut end = toks.len();
    if matches!(toks.first(), Some(Token::LBrace)) {
        start += 1;
    }
    if matches!(toks.get(end.saturating_sub(1)), Some(Token::RBrace)) {
        end -= 1;
    }
    if start > end {
        return None;
    }
    let body = &toks[start..end];

    let mut groups: Vec<&[Token]> = Vec::new();
    let mut group_start = 0usize;
    for (i, t) in body.iter().enumerate() {
        if matches!(t, Token::Semicolon) {
            groups.push(&body[group_start..i]);
            group_start = i + 1;
        }
    }
    groups.push(&body[group_start..]);

    let mut rule = PageRule {
        selector: prelude.trim().to_ascii_lowercase(),
        ..PageRule::default()
    };
    let mut recognized = false;
    for group in groups {
        let significant: Vec<&Token> = group
            .iter()
            .filter(|t| !matches!(t, Token::Whitespace))
            .collect();
        let colon = match significant.iter().position(|t| matches!(t, Token::Colon)) {
            Some(c) => c,
            None => continue,
        };
        let name = match significant.first() {
            Some(Token::Ident(n)) => n.to_ascii_lowercase(),
            _ => continue,
        };
        let value_tokens = &significant[colon + 1..];
        let values: Vec<String> = value_tokens.iter().filter_map(|t| token_text(t)).collect();
        match name.as_str() {
            "size" => {
                if let Some(size) = parse_size(&values) {
                    rule.size = Some(size);
                    recognized = true;
                }
            }
            "margin" => {
                if let Some(m) = expand_margin(&values) {
                    rule.margin = m;
                    recognized = true;
                }
            }
            "margin-top" => {
                if let Some(v) = values.first() {
                    rule.margin.top = Some(v.clone());
                    recognized = true;
                }
            }
            "margin-right" => {
                if let Some(v) = values.first() {
                    rule.margin.right = Some(v.clone());
                    recognized = true;
                }
            }
            "margin-bottom" => {
                if let Some(v) = values.first() {
                    rule.margin.bottom = Some(v.clone());
                    recognized = true;
                }
            }
            "margin-left" => {
                if let Some(v) = values.first() {
                    rule.margin.left = Some(v.clone());
                    recognized = true;
                }
            }
            _ => {} // unknown descriptor: ignored (normal CSS behavior)
        }
    }
    if recognized {
        Some(rule)
    } else {
        None
    }
}

/// Renders a significant value token back to compact text.
fn token_text(t: &Token) -> Option<String> {
    match t {
        Token::Ident(n) => Some(n.to_ascii_lowercase()),
        Token::Dimension { value, unit, .. } => Some(format!("{}{}", value, unit)),
        Token::Percentage { value, .. } => Some(format!("{}%", value)),
        Token::Number { value, .. } => Some(format!("{}", value)),
        _ => None,
    }
}

fn parse_size(values: &[String]) -> Option<PageSize> {
    if values.is_empty() || values.len() > 3 {
        return None;
    }
    let orientation = values.last().and_then(|v| match v.as_str() {
        "landscape" => Some(PageSize::Landscape(Box::new(PageSize::Auto))),
        "portrait" => Some(PageSize::Portrait(Box::new(PageSize::Auto))),
        _ => None,
    });
    let core = if orientation.is_some() {
        &values[..values.len() - 1]
    } else {
        values
    };
    let base = match core {
        [] if orientation.is_some() => PageSize::Auto, // `size: landscape`
        [v] if v.eq_ignore_ascii_case("auto") => PageSize::Auto,
        [v] if looks_like_length(v) => return None, // one length is not a size
        [v] => PageSize::Named(v.to_ascii_lowercase()),
        [w, h] if looks_like_length(w) && looks_like_length(h) => PageSize::Lengths {
            width: w.clone(),
            height: h.clone(),
        },
        _ => return None,
    };
    Some(match orientation {
        Some(PageSize::Landscape(_)) => PageSize::Landscape(Box::new(base)),
        Some(PageSize::Portrait(_)) => PageSize::Portrait(Box::new(base)),
        _ => base,
    })
}

fn looks_like_length(s: &str) -> bool {
    s.len() > 1
        && s.chars()
            .next()
            .is_some_and(|c| c.is_ascii_digit() || c == '.' || c == '-')
}

/// Expands the `margin` shorthand using CSS 1–4 value rules.
fn expand_margin(values: &[String]) -> Option<PageMargin> {
    let v = match values.len() {
        1 => [
            values[0].clone(),
            values[0].clone(),
            values[0].clone(),
            values[0].clone(),
        ],
        2 => [
            values[0].clone(),
            values[1].clone(),
            values[0].clone(),
            values[1].clone(),
        ],
        3 => [
            values[0].clone(),
            values[1].clone(),
            values[2].clone(),
            values[1].clone(),
        ],
        4 => [
            values[0].clone(),
            values[1].clone(),
            values[2].clone(),
            values[3].clone(),
        ],
        _ => return None,
    };
    Some(PageMargin {
        top: Some(v[0].clone()),
        right: Some(v[1].clone()),
        bottom: Some(v[2].clone()),
        left: Some(v[3].clone()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_size_and_margin() {
        let r = parse_page_rule("", "{ size: A4; margin: 1cm 2cm 3cm 4cm }").unwrap();
        assert_eq!(r.size, Some(PageSize::Named("a4".into())));
        assert_eq!(r.margin.top.as_deref(), Some("1cm"));
        assert_eq!(r.margin.right.as_deref(), Some("2cm"));
        assert_eq!(r.margin.bottom.as_deref(), Some("3cm"));
        assert_eq!(r.margin.left.as_deref(), Some("4cm"));
    }

    #[test]
    fn parses_lengths_and_orientation() {
        let r = parse_page_rule(":landscape", "{ size: 210mm 297mm landscape }").unwrap();
        assert_eq!(r.selector, ":landscape");
        assert_eq!(
            r.size,
            Some(PageSize::Landscape(Box::new(PageSize::Lengths {
                width: "210mm".into(),
                height: "297mm".into(),
            })))
        );
    }

    #[test]
    fn orientation_without_a_named_size_is_allowed() {
        let r = parse_page_rule("", "{ size: landscape }").unwrap();
        assert_eq!(r.size, Some(PageSize::Landscape(Box::new(PageSize::Auto))));
    }

    #[test]
    fn one_value_margin_fills_all_edges() {
        let r = parse_page_rule("", "{ margin: 1in }").unwrap();
        assert_eq!(
            r.margin,
            PageMargin {
                top: Some("1in".into()),
                right: Some("1in".into()),
                bottom: Some("1in".into()),
                left: Some("1in".into()),
            }
        );
    }

    #[test]
    fn empty_or_unknown_body_yields_none() {
        assert!(parse_page_rule("", "{ }").is_none());
        assert!(parse_page_rule("", "{ color: red }").is_none());
    }
}
