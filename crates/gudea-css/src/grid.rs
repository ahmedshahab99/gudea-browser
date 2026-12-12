//! Structured parsing for the supported CSS Grid *value* subset.
//!
//! This module is an additive helper: declaration values are still preserved
//! verbatim by the stylesheet parser (see [`crate::stylesheet::Declaration`])
//! and the tokenizer is the single source of CSS lexical rules. The structured
//! values produced here are consumed by `gudea-engine` when it computes a
//! `gudea_engine::style::ComputedStyle`; they do not change serialization.
//!
//! # Supported subset
//!
//! * `grid-template-columns` / `grid-template-rows` track breadths: non-negative
//!   `<length>` in `px`, non-negative `<percentage>`, positive `<number>fr`,
//!   `minmax(<inflexible>, <breadth>)` (see below), and
//!   `repeat(<positive integer>, <one breadth>)`.
//! * `grid-column-start` / `grid-column-end` / `grid-row-start` /
//!   `grid-row-end`: `auto`, a non-zero `<integer>` line number (negative
//!   numbers count from the end of the *explicit* grid), or `span
//!   <positive integer>`.
//!
//! `auto` as a bare track breadth is reserved for internally synthesized
//! implicit rows (`TrackBreadth::Auto`); it is **not** accepted from authored
//! CSS as a top-level track. Inside `minmax()` bounds, however, `auto` is
//! accepted on either side (`TrackBound::Auto`). Per the CSS Grid grammar the
//! `minmax()` minimum must be inflexible, so a `<number>fr` minimum is an
//! invalid declaration here (`None`); the maximum may be `px`, percentage,
//! `fr`, unitless `0`, or `auto`. Bounds must be plain (non-math) values:
//! `calc()`/`min()`/`max()`/`clamp()` inside `minmax()` and nested `minmax()`
//! are rejected. `fit-content()`, `auto-fit`/`auto-fill`, named lines/areas,
//! `[line-name]` brackets and `masonry` are invalid declarations here
//! (`None`), never guessed.
//!
//! A track list is stored in a fixed-capacity, [`Copy`] array
//! ([`MAX_TRACKS`]) so it can live in the frozen, `Copy`
//! `gudea_engine::style::ComputedStyle`. Longer authored lists are invalid
//! declarations (documented limitation), not silently truncated.

use crate::{Token, Tokenizer};

/// Maximum number of tracks per axis representable in a computed style.
pub const MAX_TRACKS: usize = 16;

/// One bound of a `minmax(min, max)` track breadth.
///
/// This is deliberately non-recursive (no `Box`, no nested `minmax()`): a
/// bound is a plain breadth or `auto`. It mirrors [`TrackBreadth`]'s plain
/// variants and converts to one via `From` (see the `impl From<TrackBound>
/// for TrackBreadth` below), which is how layout — whose own bound
/// representation is the engine `TrackBreadth` — consumes it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TrackBound {
    /// An absolute `px` length (non-negative; unitless `0` parses as this).
    Px(f32),
    /// A percentage of the grid container's content-box size in that axis
    /// (non-negative).
    Percent(f32),
    /// A flexible fraction of the leftover definite space (strictly positive).
    /// Only valid as a `minmax()` **maximum**: a flexible minimum is invalid
    /// (see the module docs), so the parser rejects `minmax(<fr>, …)`.
    Fr(f32),
    /// Content-sized bound (`auto` inside `minmax()`).
    Auto,
}

/// One explicit track breadth of the supported subset.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TrackBreadth {
    /// An absolute `px` length (non-negative).
    Px(f32),
    /// A percentage of the grid container's content-box size in that axis
    /// (non-negative).
    Percent(f32),
    /// A flexible fraction of the leftover definite space (strictly positive).
    Fr(f32),
    /// Content-sized track. Used for internally synthesized implicit rows;
    /// not accepted as a bare authored CSS track value, but accepted as a
    /// `minmax()` bound (via [`TrackBound::Auto`]).
    Auto,
    /// `minmax(min, max)`. The minimum is inflexible (`Px`/`Percent`/`Auto`
    /// when produced by the parser); the maximum may also be `Fr`.
    MinMax {
        /// The minimum breadth constraint.
        min: TrackBound,
        /// The maximum breadth constraint.
        max: TrackBound,
    },
}

impl From<TrackBound> for TrackBreadth {
    /// Maps a plain `minmax()` bound to the matching plain breadth, so bound
    /// consumers that use `TrackBreadth` (layout) can share one code path.
    fn from(value: TrackBound) -> Self {
        match value {
            TrackBound::Px(v) => TrackBreadth::Px(v),
            TrackBound::Percent(v) => TrackBreadth::Percent(v),
            TrackBound::Fr(v) => TrackBreadth::Fr(v),
            TrackBound::Auto => TrackBreadth::Auto,
        }
    }
}

/// A fixed-capacity, [`Copy`] list of track breadths.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrackList {
    items: [TrackBreadth; MAX_TRACKS],
    len: usize,
}

impl TrackList {
    /// The empty track list (CSS `none`).
    pub const fn empty() -> Self {
        TrackList {
            items: [TrackBreadth::Auto; MAX_TRACKS],
            len: 0,
        }
    }

    /// Builds a list from a slice. Returns `None` when `s.len() > MAX_TRACKS`.
    pub fn from_slice(s: &[TrackBreadth]) -> Option<Self> {
        if s.len() > MAX_TRACKS {
            return None;
        }
        let mut out = Self::empty();
        out.items[..s.len()].copy_from_slice(s);
        out.len = s.len();
        Some(out)
    }

    /// Number of tracks in the list.
    pub fn len(&self) -> usize {
        self.len
    }

    /// `true` when the list is empty.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The breadths in declaration order.
    pub fn as_slice(&self) -> &[TrackBreadth] {
        &self.items[..self.len]
    }

    /// Breadth at index `i`, if present.
    pub fn get(&self, i: usize) -> Option<TrackBreadth> {
        if i < self.len {
            Some(self.items[i])
        } else {
            None
        }
    }
}

impl Default for TrackList {
    fn default() -> Self {
        Self::empty()
    }
}

/// One `grid-*-start` / `grid-*-end` value of the supported subset.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum GridLine {
    /// `auto` (or an omitted/end-of-grid placement).
    #[default]
    Auto,
    /// A non-zero line number. Negative values count from the end of the
    /// explicit grid (`-1` is the last line).
    Line(i16),
    /// `span N` with `N > 0`.
    Span(u16),
}

/// Tokenizes `input`, returning significant tokens or `None` on lexical error.
fn tokens(input: &str) -> Option<Vec<Token>> {
    let r = Tokenizer::tokenize(input);
    if !r.errors.is_empty() {
        return None;
    }
    Some(
        r.tokens
            .into_iter()
            .map(|t| t.token)
            .filter(|t| !matches!(t, Token::Whitespace))
            .collect(),
    )
}

/// Parses one plain `minmax()` bound from the front of `toks`.
/// Returns the bound and how many tokens it consumed (always one today:
/// bounds are single-dimension/percentage/number/`auto` tokens; math
/// functions and nested `minmax()` are not bounds here).
fn bound(toks: &[Token]) -> Option<(TrackBound, usize)> {
    match toks.first()? {
        Token::Dimension { value, unit, .. } => match unit.to_ascii_lowercase().as_str() {
            "px" if *value >= 0.0 => Some((TrackBound::Px(*value as f32), 1)),
            "fr" if *value > 0.0 => Some((TrackBound::Fr(*value as f32), 1)),
            _ => None,
        },
        Token::Percentage { value, .. } if *value >= 0.0 => {
            Some((TrackBound::Percent(*value as f32), 1))
        }
        // Unitless zero is a valid length per CSS, but `0fr` is explicitly not.
        Token::Number { value, .. } if *value == 0.0 => Some((TrackBound::Px(0.0), 1)),
        Token::Ident(name) if name.eq_ignore_ascii_case("auto") => Some((TrackBound::Auto, 1)),
        _ => None,
    }
}

/// Parses one track breadth from the front of `toks`.
/// Returns the breadth and how many tokens it consumed.
fn breadth(toks: &[Token]) -> Option<(TrackBreadth, usize)> {
    match toks.first()? {
        Token::Dimension { value, unit, .. } => match unit.to_ascii_lowercase().as_str() {
            "px" if *value >= 0.0 => Some((TrackBreadth::Px(*value as f32), 1)),
            "fr" if *value > 0.0 => Some((TrackBreadth::Fr(*value as f32), 1)),
            _ => None,
        },
        Token::Percentage { value, .. } if *value >= 0.0 => {
            Some((TrackBreadth::Percent(*value as f32), 1))
        }
        // Unitless zero is a valid length per CSS, but `0fr` is explicitly not.
        Token::Number { value, .. } if *value == 0.0 => Some((TrackBreadth::Px(0.0), 1)),
        // minmax(<inflexible>, <breadth>): an `fr` minimum is invalid per the
        // CSS Grid grammar (documented choice); layout still tolerates an
        // `fr` minimum in programmatically built lists.
        Token::Function(name) if name.eq_ignore_ascii_case("minmax") => {
            let (min, min_used) = bound(toks.get(1..)?)?;
            if matches!(min, TrackBound::Fr(_)) {
                return None;
            }
            let comma_at = 1 + min_used;
            if !matches!(toks.get(comma_at), Some(Token::Comma)) {
                return None;
            }
            let (max, max_used) = bound(toks.get(comma_at + 1..)?)?;
            let rparen_at = comma_at + 1 + max_used;
            if !matches!(toks.get(rparen_at), Some(Token::RParen)) {
                return None;
            }
            Some((TrackBreadth::MinMax { min, max }, rparen_at + 1))
        }
        _ => None,
    }
}

/// Parses a `grid-template-columns` / `grid-template-rows` value from
/// significant (whitespace-free) tokens. Shared with `gudea-engine`, which
/// re-tokenizes declaration values with the same tokenizer.
///
/// Returns `None` for anything outside the documented subset, including
/// lists longer than [`MAX_TRACKS`].
pub fn parse_track_list_tokens(toks: &[Token]) -> Option<TrackList> {
    if toks.is_empty() {
        return None;
    }
    let mut out: Vec<TrackBreadth> = Vec::new();
    let mut i = 0usize;
    while i < toks.len() {
        // Only `repeat()` is expanded here; every other function (including
        // `minmax()`) falls through to `breadth()`, which accepts `minmax()`
        // and rejects the rest. `repeat()` containing `minmax()` works
        // because it expands the single breadth `breadth()` parses.
        let is_repeat =
            matches!(&toks[i], Token::Function(name) if name.eq_ignore_ascii_case("repeat"));
        if is_repeat {
            // repeat(<integer>, <breadth>)
            let count = match toks.get(i + 1) {
                Some(Token::Number {
                    value,
                    integer: true,
                    ..
                }) if *value >= 1.0 && *value <= MAX_TRACKS as f64 => *value as usize,
                _ => return None,
            };
            if !matches!(toks.get(i + 2), Some(Token::Comma)) {
                return None;
            }
            let (b, used) = breadth(&toks[i + 3..])?;
            if !matches!(toks.get(i + 3 + used), Some(Token::RParen)) {
                return None;
            }
            for _ in 0..count {
                out.push(b);
            }
            i += 3 + used + 1;
        } else {
            let (b, used) = breadth(&toks[i..])?;
            out.push(b);
            i += used;
        }
        if out.len() > MAX_TRACKS {
            return None;
        }
    }
    if out.is_empty() {
        return None;
    }
    TrackList::from_slice(&out)
}

/// Parses a track-list value from raw text (see also
/// [`parse_track_list_tokens`]).
pub fn parse_track_list(input: &str) -> Option<TrackList> {
    let toks = tokens(input)?;
    parse_track_list_tokens(&toks)
}

/// Parses a `grid-{column,row}-{start,end}` value from significant tokens.
pub fn parse_grid_line_tokens(toks: &[Token]) -> Option<GridLine> {
    match toks.len() {
        1 => match &toks[0] {
            Token::Ident(name) if name.eq_ignore_ascii_case("auto") => Some(GridLine::Auto),
            Token::Number {
                value,
                integer: true,
                ..
            } if *value != 0.0 && *value >= i16::MIN as f64 && *value <= i16::MAX as f64 => {
                Some(GridLine::Line(*value as i16))
            }
            _ => None,
        },
        2 => match (&toks[0], &toks[1]) {
            (
                Token::Ident(kw),
                Token::Number {
                    value,
                    integer: true,
                    ..
                },
            ) if kw.eq_ignore_ascii_case("span") && *value >= 1.0 && *value <= u16::MAX as f64 => {
                Some(GridLine::Span(*value as u16))
            }
            _ => None,
        },
        _ => None,
    }
}

/// Parses a grid-line value from raw text (see also
/// [`parse_grid_line_tokens`]).
pub fn parse_grid_line(input: &str) -> Option<GridLine> {
    let toks = tokens(input)?;
    parse_grid_line_tokens(&toks)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn track_breadths_px_percent_fr() {
        let list = parse_track_list("100px 25% 2fr").expect("valid list");
        assert_eq!(
            list.as_slice(),
            &[
                TrackBreadth::Px(100.0),
                TrackBreadth::Percent(25.0),
                TrackBreadth::Fr(2.0),
            ]
        );
        assert_eq!(list.len(), 3);
        assert_eq!(list.get(0), Some(TrackBreadth::Px(100.0)));
        assert_eq!(list.get(3), None);
    }

    #[test]
    fn track_list_expands_repeat() {
        let list = parse_track_list("repeat(3, 40px) 1fr").expect("valid repeat");
        assert_eq!(
            list.as_slice(),
            &[
                TrackBreadth::Px(40.0),
                TrackBreadth::Px(40.0),
                TrackBreadth::Px(40.0),
                TrackBreadth::Fr(1.0),
            ]
        );
        let pct = parse_track_list("REPEAT(2, 50%)").expect("case-insensitive repeat");
        assert_eq!(
            pct.as_slice(),
            &[TrackBreadth::Percent(50.0), TrackBreadth::Percent(50.0)]
        );
    }

    #[test]
    fn track_list_parses_minmax() {
        let list = parse_track_list("minmax(100px, 1fr) 200px").expect("valid minmax list");
        assert_eq!(
            list.as_slice(),
            &[
                TrackBreadth::MinMax {
                    min: TrackBound::Px(100.0),
                    max: TrackBound::Fr(1.0),
                },
                TrackBreadth::Px(200.0),
            ]
        );
        // Case-insensitive name; unitless zero and `auto` bounds.
        let bounds = parse_track_list("MINMAX(0, 2fr) minmax(10%, auto) minmax(auto, 50px)")
            .expect("valid bound variants");
        assert_eq!(
            bounds.as_slice(),
            &[
                TrackBreadth::MinMax {
                    min: TrackBound::Px(0.0),
                    max: TrackBound::Fr(2.0),
                },
                TrackBreadth::MinMax {
                    min: TrackBound::Percent(10.0),
                    max: TrackBound::Auto,
                },
                TrackBreadth::MinMax {
                    min: TrackBound::Auto,
                    max: TrackBound::Px(50.0),
                },
            ]
        );
        // A bound converts to the matching plain breadth (layout's model).
        assert_eq!(
            TrackBreadth::from(TrackBound::Fr(3.0)),
            TrackBreadth::Fr(3.0)
        );
        assert_eq!(TrackBreadth::from(TrackBound::Auto), TrackBreadth::Auto);
    }

    #[test]
    fn track_list_expands_repeat_of_minmax() {
        let list = parse_track_list("repeat(2, minmax(0, 1fr))").expect("valid repeat minmax");
        assert_eq!(
            list.as_slice(),
            &[
                TrackBreadth::MinMax {
                    min: TrackBound::Px(0.0),
                    max: TrackBound::Fr(1.0),
                },
                TrackBreadth::MinMax {
                    min: TrackBound::Px(0.0),
                    max: TrackBound::Fr(1.0),
                },
            ]
        );
        let mixed = parse_track_list("repeat(2, minmax(100px, 1fr)) 50px")
            .expect("repeat minmax before a plain track");
        assert_eq!(mixed.len(), 3);
        assert_eq!(mixed.get(2), Some(TrackBreadth::Px(50.0)));
    }

    #[test]
    fn track_list_rejects_malformed_minmax() {
        // Documented validation choice: an `fr` minimum is invalid.
        assert_eq!(parse_track_list("minmax(1fr, 2fr)"), None);
        assert_eq!(parse_track_list("minmax(100px)"), None); // missing max
        assert_eq!(parse_track_list("minmax(100px,)"), None); // missing max value
        assert_eq!(parse_track_list("minmax(, 1fr)"), None); // missing min
        assert_eq!(parse_track_list("minmax(100px 1fr)"), None); // missing comma
        assert_eq!(parse_track_list("minmax(100px, 1fr, 2fr)"), None); // extra arg
        assert_eq!(parse_track_list("minmax(100px, 1fr"), None); // unterminated
        assert_eq!(parse_track_list("minmax(minmax(0, 1fr), 2fr)"), None); // nested
        assert_eq!(parse_track_list("minmax(-10px, 1fr)"), None); // negative min
        assert_eq!(parse_track_list("minmax(10em, 1fr)"), None); // unsupported unit
        assert_eq!(parse_track_list("minmax(100px, 0fr)"), None); // zero flex max
    }

    #[test]
    fn track_list_rejects_values_outside_subset() {
        assert_eq!(parse_track_list("1fr 0fr"), None);
        assert_eq!(parse_track_list("repeat(0, 10px)"), None);
        assert_eq!(parse_track_list("repeat(2 10px)"), None); // missing comma
        assert_eq!(parse_track_list("auto"), None); // bare `auto` track stays reserved
        assert_eq!(parse_track_list("auto-fit"), None);
        assert_eq!(parse_track_list("-3px"), None);
        assert_eq!(parse_track_list("10em"), None);
        assert_eq!(parse_track_list("repeat(17, 1px)"), None); // capacity
        assert_eq!(parse_track_list(""), None);
    }

    #[test]
    fn grid_line_variants() {
        assert_eq!(parse_grid_line("auto"), Some(GridLine::Auto));
        assert_eq!(parse_grid_line("3"), Some(GridLine::Line(3)));
        assert_eq!(parse_grid_line("-2"), Some(GridLine::Line(-2)));
        assert_eq!(parse_grid_line("span 4"), Some(GridLine::Span(4)));
        assert_eq!(parse_grid_line("SPAN 2"), Some(GridLine::Span(2)));
        assert_eq!(parse_grid_line("0"), None);
        assert_eq!(parse_grid_line("span 0"), None);
        assert_eq!(parse_grid_line("1.5"), None);
        assert_eq!(parse_grid_line("2 span"), None); // not in the subset
        assert_eq!(parse_grid_line("foo"), None);
    }

    #[test]
    fn track_list_capacity_and_defaults() {
        let mut items = Vec::new();
        for _ in 0..MAX_TRACKS {
            items.push(TrackBreadth::Fr(1.0));
        }
        let full = TrackList::from_slice(&items).expect("exactly at capacity");
        assert_eq!(full.len(), MAX_TRACKS);
        items.push(TrackBreadth::Fr(1.0));
        assert_eq!(TrackList::from_slice(&items), None);
        assert_eq!(TrackList::default(), TrackList::empty());
        assert_eq!(GridLine::default(), GridLine::Auto);
    }
}
