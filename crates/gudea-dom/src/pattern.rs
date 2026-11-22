//! A deliberately small, deterministic matcher for the `pattern` attribute.
//!
//! # Scope (honest statement)
//!
//! The HTML `pattern` attribute uses ECMAScript's full regular-expression
//! grammar with `v`-flag semantics. A complete engine is out of scope for this
//! std-only milestone. This module implements a documented **subset** that is
//! nonetheless a real matcher (not a stub):
//!
//! * literals (including non-ASCII characters);
//! * `.` — any single character;
//! * `^`, `$` — anchors (zero-width, start/end of the whole value);
//! * character classes `[abc]`, `[^abc]`, `[a-z]`, with `\]` escapes inside;
//! * escapes `\\ \. \* \+ \? \( \) \[ \] \| \{ \}` (literal) and
//!   `\d \D \w \W \s \S` (shorthands);
//! * quantifiers `*`, `+`, `?` on the preceding atom (greedy with
//!   deterministic backtracking).
//!
//! Matching is a **full match** of the value, as the HTML spec wraps the
//! pattern in `^(?:…)$`. Unsupported regex constructs (groups, alternation,
//! counted repeats, lookaround, Unicode property escapes) are treated as
//! literal characters where possible and never cause a panic. Callers that
//! need full ECMAScript regex semantics must treat this as a documented
//! limitation, not as spec-complete validation.

use std::collections::HashSet;

#[derive(Debug, Clone)]
enum ClassItem {
    Char(char),
    Range(char, char),
    Digit(bool),
    Word(bool),
    Space(bool),
}

#[derive(Debug, Clone)]
enum Atom {
    Literal(char),
    Any,
    Class {
        negated: bool,
        items: Vec<ClassItem>,
    },
    Start,
    End,
}

#[derive(Debug, Clone)]
enum Piece {
    One(Atom),
    Repeat {
        atom: Atom,
        min: usize,
        max: Option<usize>,
    },
}

/// Returns `true` when `value` fully matches the supported subset of `pattern`.
///
/// An empty pattern matches only the empty value (matching the spec's
/// `^(?:)$` wrap). Malformed patterns degrade to literal matching rather than
/// erroring, so validation is always total and deterministic.
pub fn pattern_matches(pattern: &str, value: &str) -> bool {
    let pieces = parse(&pattern.chars().collect::<Vec<_>>());
    let chars: Vec<char> = value.chars().collect();
    let mut failed = HashSet::new();
    go(&pieces, 0, &chars, 0, &mut failed)
}

fn parse(src: &[char]) -> Vec<Piece> {
    let mut pieces = Vec::new();
    let mut i = 0;
    while i < src.len() {
        let atom = match src[i] {
            '^' => Atom::Start,
            '$' => Atom::End,
            '.' => Atom::Any,
            '[' => match parse_class(src, i) {
                Some((atom, next)) => {
                    // `next` is the index just after `]`; the shared `i += 1`
                    // below must land on it, not skip it.
                    i = next.saturating_sub(1);
                    atom
                }
                None => Atom::Literal('['),
            },
            '\\' => {
                i += 1;
                if i >= src.len() {
                    Atom::Literal('\\')
                } else {
                    shorthand(src[i]).unwrap_or(Atom::Literal(src[i]))
                }
            }
            c => Atom::Literal(c),
        };
        i += 1;

        // A single quantifier consumes the preceding atom. Two quantifiers in
        // a row make the second one a literal on the next iteration.
        let repeat = match src.get(i) {
            Some('*') => Some((0, None)),
            Some('+') => Some((1, None)),
            Some('?') => Some((0, Some(1))),
            _ => None,
        };
        if let Some((min, max)) = repeat {
            i += 1;
            pieces.push(Piece::Repeat { atom, min, max });
        } else {
            pieces.push(Piece::One(atom));
        }
    }
    pieces
}

fn shorthand(c: char) -> Option<Atom> {
    let (item, negated) = match c {
        'd' => (ClassItem::Digit(true), false),
        'D' => (ClassItem::Digit(false), true),
        'w' => (ClassItem::Word(true), false),
        'W' => (ClassItem::Word(false), true),
        's' => (ClassItem::Space(true), false),
        'S' => (ClassItem::Space(false), true),
        _ => return None,
    };
    Some(Atom::Class {
        negated,
        items: vec![item],
    })
}

/// Parses a class starting at `src[start] == '['`. Returns the atom and the
/// index of the first character after the closing `]`, or `None` when the
/// class is unterminated.
fn parse_class(src: &[char], start: usize) -> Option<(Atom, usize)> {
    let mut i = start + 1;
    let mut negated = false;
    if src.get(i) == Some(&'^') {
        negated = true;
        i += 1;
    }
    let mut items = Vec::new();
    let mut saw_item = false;
    while i < src.len() {
        match src[i] {
            ']' if saw_item => {
                return Some((Atom::Class { negated, items }, i + 1));
            }
            ']' => {
                // A leading `]` is a literal member of the class.
                items.push(ClassItem::Char(']'));
                saw_item = true;
                i += 1;
            }
            '\\' => {
                i += 1;
                if i >= src.len() {
                    items.push(ClassItem::Char('\\'));
                    break;
                }
                match shorthand(src[i]) {
                    Some(Atom::Class { items: mut sh, .. }) => items.append(&mut sh),
                    _ => items.push(ClassItem::Char(src[i])),
                }
                saw_item = true;
                i += 1;
            }
            c => {
                let first = c;
                i += 1;
                if i + 1 < src.len() && src[i] == '-' && src[i + 1] != ']' {
                    let last = src[i + 1];
                    if first <= last {
                        items.push(ClassItem::Range(first, last));
                    }
                    i += 2;
                } else {
                    items.push(ClassItem::Char(first));
                }
                saw_item = true;
            }
        }
    }
    None
}

fn item_matches(item: &ClassItem, c: char) -> bool {
    match item {
        ClassItem::Char(x) => *x == c,
        ClassItem::Range(a, b) => *a <= c && c <= *b,
        ClassItem::Digit(want) => c.is_ascii_digit() == *want,
        ClassItem::Word(want) => (c.is_ascii_alphanumeric() || c == '_') == *want,
        ClassItem::Space(want) => c.is_ascii_whitespace() == *want,
    }
}

fn atom_matches(atom: &Atom, c: char) -> bool {
    match atom {
        Atom::Literal(x) => *x == c,
        Atom::Any => c != '\n' && c != '\r',
        Atom::Class { negated, items } => {
            let hit = items.iter().any(|item| item_matches(item, c));
            hit != *negated
        }
        Atom::Start | Atom::End => false,
    }
}

fn zero_width_ok(atom: &Atom, at: usize, len: usize) -> bool {
    match atom {
        Atom::Start => at == 0,
        Atom::End => at == len,
        _ => true,
    }
}

fn is_zero_width(atom: &Atom) -> bool {
    matches!(atom, Atom::Start | Atom::End)
}

fn go(
    pieces: &[Piece],
    pi: usize,
    chars: &[char],
    ci: usize,
    failed: &mut HashSet<(usize, usize)>,
) -> bool {
    if pi == pieces.len() {
        return ci == chars.len();
    }
    if !failed.insert((pi, ci)) {
        return false;
    }
    match &pieces[pi] {
        Piece::One(atom) => {
            if is_zero_width(atom) {
                zero_width_ok(atom, ci, chars.len()) && go(pieces, pi + 1, chars, ci, failed)
            } else if ci < chars.len() && atom_matches(atom, chars[ci]) {
                go(pieces, pi + 1, chars, ci + 1, failed)
            } else {
                false
            }
        }
        Piece::Repeat { atom, min, max } => {
            if is_zero_width(atom) {
                // Anchors are idempotent; repeating one changes nothing.
                return zero_width_ok(atom, ci, chars.len())
                    && go(pieces, pi + 1, chars, ci, failed);
            }
            let mut available = 0usize;
            while ci + available < chars.len() && atom_matches(atom, chars[ci + available]) {
                available += 1;
                if *max == Some(available) {
                    break;
                }
            }
            let ceiling = max.map_or(available, |m| m.min(available));
            if ceiling < *min {
                return false;
            }
            for count in (*min..=ceiling).rev() {
                if go(pieces, pi + 1, chars, ci + count, failed) {
                    return true;
                }
            }
            false
        }
    }
}
