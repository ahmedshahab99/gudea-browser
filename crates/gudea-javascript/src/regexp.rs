//! A small, first-party regular-expression engine for the GUDEA JavaScript
//! interpreter.
//!
//! This module is **std-only**, uses **no `unsafe`**, and depends on no
//! third-party regex crate. It implements the documented subset below by
//! compiling the pattern source into a tiny AST and running a recursive
//! backtracking matcher with an explicit capture-state slot vector.
//!
//! # Supported subset
//!
//! - Literal characters (including escaped punctuation such as `\.` and `\/`).
//! - `.` (any character except a line terminator, or any character with `s`).
//! - Anchors `^` and `$` (multiline-aware with `m`).
//! - Greedy and lazy quantifiers `*`, `+`, `?`, `n*`, `n+`, `n?`, `{m}`,
//!   `{m,}`, `{m,n}` (with an optional trailing `?` for laziness).
//! - Alternation `|`.
//! - Capturing groups `(...)`, non-capturing groups `(?:...)`.
//! - Character classes `[...]`, negated classes `[^...]`, and ranges `a-z`.
//! - Class escapes `\d \D \w \W \s \S`, word boundaries `\b \B`, the
//!   character escapes `\n \r \t \f \v \0 \xHH \uHHHH \u{...}` and
//!   numeric backreferences `\1` .. `\9`.
//! - Flags `g`, `i`, `m`, `s`, `u` are fully honoured. `d` and `v` are
//!   accepted by the tokenizer and preserved in `.flags`, but `d` does not
//!   produce an `indices` array and `v` is treated as basic `u` mode (no
//!   Unicode Sets set-notation).
//!
//! # Documented divergences and non-goals
//!
//! - Positions and `index` are **Unicode scalar (char) indices**, consistent
//!   with this engine's other string methods (`charAt`, `indexOf`, ...), not
//!   UTF-16 code-unit indices as required by ECMA-262.
//! - Lookbehind, named groups, Unicode property escapes (`\p{...}`), Unicode
//!   Sets (`v` set notation), and atomic/possessive quantifiers are **not
//!   implemented**.
//! - A step budget ([`STEP_LIMIT`]) bounds pathological backtracking; a
//!   pattern that exhausts it simply fails to match (never loops forever).

use std::cell::RefCell;
use std::rc::Rc;

/// Maximum number of matcher steps per search attempt (hardening bound).
pub const STEP_LIMIT: usize = 1_000_000;

/// Maximum repeat count accepted by `{m,n}` (hardening bound).
const MAX_REPEAT: usize = 10_000;

/// Maximum nesting depth of groups/classes in a pattern (hardening bound).
const MAX_PATTERN_DEPTH: usize = 64;

// ---------------------------------------------------------------------------
// Flags
// ---------------------------------------------------------------------------

/// Regular-expression flags recognised by this engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Flags {
    pub global: bool,
    pub ignore_case: bool,
    pub multiline: bool,
    pub dot_all: bool,
    pub unicode: bool,
    /// `d` is accepted and rendered but no `indices` array is produced.
    pub has_indices: bool,
    /// `v` is accepted and rendered but treated as basic `u`-like matching.
    pub unicode_sets: bool,
}

impl Flags {
    /// Parse a flag string, rejecting unknown and duplicate flags.
    pub fn parse(s: &str) -> Result<Flags, String> {
        let mut f = Flags::default();
        for c in s.chars() {
            let slot = match c {
                'd' => &mut f.has_indices,
                'g' => &mut f.global,
                'i' => &mut f.ignore_case,
                'm' => &mut f.multiline,
                's' => &mut f.dot_all,
                'u' => &mut f.unicode,
                'v' => &mut f.unicode_sets,
                _ => return Err(format!("invalid regular expression flag '{c}'")),
            };
            if *slot {
                return Err(format!("duplicate regular expression flag '{c}'"));
            }
            *slot = true;
        }
        Ok(f)
    }

    /// Render flags in the ECMA-262 canonical order (`dgimsuv`).
    pub fn render(&self) -> String {
        let mut out = String::new();
        if self.has_indices {
            out.push('d');
        }
        if self.global {
            out.push('g');
        }
        if self.ignore_case {
            out.push('i');
        }
        if self.multiline {
            out.push('m');
        }
        if self.dot_all {
            out.push('s');
        }
        if self.unicode {
            out.push('u');
        }
        if self.unicode_sets {
            out.push('v');
        }
        out
    }

    fn unicode_mode(&self) -> bool {
        self.unicode || self.unicode_sets
    }
}

// ---------------------------------------------------------------------------
// Compiled pattern AST
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum ClassItem {
    Char(char),
    Range(char, char),
    Digit(bool),
    Word(bool),
    Space(bool),
}

#[derive(Debug, Clone)]
struct CharClass {
    negated: bool,
    items: Vec<ClassItem>,
}

#[derive(Debug, Clone)]
enum Node {
    Empty,
    Literal(char),
    Any,
    Class(CharClass),
    Start,
    End,
    WordBoundary(bool),
    Backref(usize),
    Group(usize, Box<Node>),
    Concat(Vec<Node>),
    Alt(Vec<Node>),
    Repeat {
        node: Box<Node>,
        min: usize,
        max: Option<usize>,
        greedy: bool,
    },
}

// ---------------------------------------------------------------------------
// Pattern parser
// ---------------------------------------------------------------------------

struct Parser {
    chars: Vec<char>,
    pos: usize,
    next_group: usize,
    total_groups: usize,
    unicode: bool,
    depth: usize,
}

impl Parser {
    fn new(pattern: &str, unicode: bool) -> Parser {
        Parser {
            chars: pattern.chars().collect(),
            pos: 0,
            next_group: 0,
            total_groups: count_groups(pattern),
            unicode,
            depth: 0,
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn peek_at(&self, n: usize) -> Option<char> {
        self.chars.get(self.pos + n).copied()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek();
        if c.is_some() {
            self.pos += 1;
        }
        c
    }

    fn parse(pattern: &str, unicode: bool) -> Result<(Node, usize), String> {
        let mut p = Parser::new(pattern, unicode);
        let node = p.parse_alt()?;
        if let Some(c) = p.peek() {
            return Err(format!("unexpected '{c}' in regular expression"));
        }
        Ok((node, p.next_group))
    }

    fn parse_alt(&mut self) -> Result<Node, String> {
        let mut alts = vec![self.parse_concat()?];
        while self.peek() == Some('|') {
            self.pos += 1;
            alts.push(self.parse_concat()?);
        }
        Ok(if alts.len() == 1 {
            alts.pop().unwrap()
        } else {
            Node::Alt(alts)
        })
    }

    fn parse_concat(&mut self) -> Result<Node, String> {
        let mut items = Vec::new();
        while let Some(c) = self.peek() {
            if c == '|' || c == ')' {
                break;
            }
            let atom = self.parse_atom()?;
            items.push(self.parse_quantifier(atom)?);
        }
        Ok(match items.len() {
            0 => Node::Empty,
            1 => items.pop().unwrap(),
            _ => Node::Concat(items),
        })
    }

    fn parse_atom(&mut self) -> Result<Node, String> {
        let c = self.peek().unwrap();
        match c {
            '^' => {
                self.pos += 1;
                Ok(Node::Start)
            }
            '$' => {
                self.pos += 1;
                Ok(Node::End)
            }
            '.' => {
                self.pos += 1;
                Ok(Node::Any)
            }
            '(' => self.parse_group(),
            '[' => self.parse_class().map(Node::Class),
            '\\' => self.parse_escape(false),
            '*' | '+' | '?' => Err(format!("nothing to repeat before '{c}'")),
            '{' if self.unicode => Err("unescaped '{' in unicode-mode pattern".to_string()),
            '{' => {
                // Annex B: a `{` that is not a valid quantifier is a literal.
                self.pos += 1;
                Ok(Node::Literal('{'))
            }
            _ => {
                self.pos += 1;
                Ok(Node::Literal(c))
            }
        }
    }

    fn parse_group(&mut self) -> Result<Node, String> {
        if self.depth >= MAX_PATTERN_DEPTH {
            return Err("regular expression nesting is too deep".to_string());
        }
        self.depth += 1;
        let result = self.parse_group_inner();
        self.depth -= 1;
        result
    }

    fn parse_group_inner(&mut self) -> Result<Node, String> {
        self.pos += 1; // '('
        let capturing = if self.peek() == Some('?') && self.peek_at(1) == Some(':') {
            self.pos += 2;
            false
        } else {
            true
        };
        let index = if capturing {
            self.next_group += 1;
            self.next_group
        } else {
            0
        };
        let inner = self.parse_alt()?;
        if self.peek() != Some(')') {
            return Err("unterminated group in regular expression".to_string());
        }
        self.pos += 1;
        Ok(if capturing {
            Node::Group(index, Box::new(inner))
        } else {
            inner
        })
    }

    fn parse_quantifier(&mut self, atom: Node) -> Result<Node, String> {
        let (min, max) = match self.peek() {
            Some('*') => {
                self.pos += 1;
                (0, None)
            }
            Some('+') => {
                self.pos += 1;
                (1, None)
            }
            Some('?') => {
                self.pos += 1;
                (0, Some(1))
            }
            Some('{') => match self.try_brace()? {
                Some(b) => b,
                None => return Ok(atom),
            },
            _ => return Ok(atom),
        };
        let greedy = if self.peek() == Some('?') {
            self.pos += 1;
            false
        } else {
            true
        };
        Ok(Node::Repeat {
            node: Box::new(atom),
            min,
            max,
            greedy,
        })
    }

    /// Try to parse `{m}`, `{m,}` or `{m,n}` at the current position. Returns
    /// `Ok(None)` without consuming anything when the text is not a valid
    /// quantifier.
    fn try_brace(&mut self) -> Result<Option<(usize, Option<usize>)>, String> {
        let save = self.pos;
        if self.peek() != Some('{') {
            return Ok(None);
        }
        self.pos += 1;
        let m = match self.parse_decimal() {
            Some(n) => n,
            None => {
                self.pos = save;
                return Ok(None);
            }
        };
        if m > MAX_REPEAT {
            return Err("quantifier is too large".to_string());
        }
        if self.peek() == Some('}') {
            self.pos += 1;
            return Ok(Some((m, Some(m))));
        }
        if self.peek() != Some(',') {
            self.pos = save;
            return Ok(None);
        }
        self.pos += 1;
        let max = match self.parse_decimal() {
            Some(n) => {
                if n > MAX_REPEAT {
                    return Err("quantifier is too large".to_string());
                }
                Some(n)
            }
            None => None,
        };
        if self.peek() != Some('}') {
            self.pos = save;
            return Ok(None);
        }
        self.pos += 1;
        if let Some(n) = max {
            if n < m {
                return Err("quantifier range is out of order".to_string());
            }
        }
        Ok(Some((m, max)))
    }

    fn parse_decimal(&mut self) -> Option<usize> {
        let start = self.pos;
        let mut value: usize = 0;
        while let Some(c) = self.peek() {
            if !c.is_ascii_digit() {
                break;
            }
            value = value
                .saturating_mul(10)
                .saturating_add((c as u8 - b'0') as usize);
            self.pos += 1;
        }
        if self.pos == start {
            None
        } else {
            Some(value)
        }
    }

    fn parse_class(&mut self) -> Result<CharClass, String> {
        self.pos += 1; // '['
        let negated = if self.peek() == Some('^') {
            self.pos += 1;
            true
        } else {
            false
        };
        let mut items: Vec<ClassItem> = Vec::new();
        let mut first = true;
        loop {
            match self.peek() {
                None => return Err("unterminated character class".to_string()),
                Some(']') if !first => {
                    self.pos += 1;
                    break;
                }
                Some(']') => {
                    // A `]` in the first position is a literal.
                    self.pos += 1;
                    items.push(ClassItem::Char(']'));
                    first = false;
                    continue;
                }
                _ => {}
            }
            first = false;
            let left = self.parse_class_item()?;
            if self.peek() == Some('-') && self.peek_at(1) != Some(']') {
                self.pos += 1;
                let right = self.parse_class_item()?;
                match (left, right) {
                    (ClassItem::Char(a), ClassItem::Char(b)) => {
                        if a > b {
                            return Err("character class range is out of order".to_string());
                        }
                        items.push(ClassItem::Range(a, b));
                    }
                    (a, b) => {
                        // Annex B sloppy behaviour: a range endpoint that is
                        // a class escape is treated as separate items.
                        items.push(a);
                        items.push(ClassItem::Char('-'));
                        items.push(b);
                    }
                }
            } else {
                items.push(left);
            }
        }
        Ok(CharClass { negated, items })
    }

    fn parse_class_item(&mut self) -> Result<ClassItem, String> {
        if self.peek() == Some('\\') {
            self.pos += 1;
            let c = self
                .bump()
                .ok_or_else(|| "trailing backslash".to_string())?;
            Ok(match c {
                'd' => ClassItem::Digit(false),
                'D' => ClassItem::Digit(true),
                'w' => ClassItem::Word(false),
                'W' => ClassItem::Word(true),
                's' => ClassItem::Space(false),
                'S' => ClassItem::Space(true),
                'b' => ClassItem::Char('\u{8}'),
                'n' => ClassItem::Char('\n'),
                'r' => ClassItem::Char('\r'),
                't' => ClassItem::Char('\t'),
                'f' => ClassItem::Char('\u{c}'),
                'v' => ClassItem::Char('\u{b}'),
                '0' => ClassItem::Char('\0'),
                'x' => ClassItem::Char(self.parse_hex_fixed(2)?),
                'u' => ClassItem::Char(self.parse_unicode_escape()?),
                c => ClassItem::Char(c),
            })
        } else {
            Ok(ClassItem::Char(self.bump().unwrap()))
        }
    }

    fn parse_escape(&mut self, _in_class: bool) -> Result<Node, String> {
        self.pos += 1; // '\'
        let c = self
            .bump()
            .ok_or_else(|| "trailing backslash".to_string())?;
        Ok(match c {
            'd' => Node::Class(CharClass {
                negated: false,
                items: vec![ClassItem::Digit(false)],
            }),
            'D' => Node::Class(CharClass {
                negated: false,
                items: vec![ClassItem::Digit(true)],
            }),
            'w' => Node::Class(CharClass {
                negated: false,
                items: vec![ClassItem::Word(false)],
            }),
            'W' => Node::Class(CharClass {
                negated: false,
                items: vec![ClassItem::Word(true)],
            }),
            's' => Node::Class(CharClass {
                negated: false,
                items: vec![ClassItem::Space(false)],
            }),
            'S' => Node::Class(CharClass {
                negated: false,
                items: vec![ClassItem::Space(true)],
            }),
            'b' => Node::WordBoundary(true),
            'B' => Node::WordBoundary(false),
            'n' => Node::Literal('\n'),
            'r' => Node::Literal('\r'),
            't' => Node::Literal('\t'),
            'f' => Node::Literal('\u{c}'),
            'v' => Node::Literal('\u{b}'),
            '0' => Node::Literal('\0'),
            'x' => Node::Literal(self.parse_hex_fixed(2)?),
            'u' => Node::Literal(self.parse_unicode_escape()?),
            '1'..='9' => {
                let mut digits = String::new();
                digits.push(c);
                while let Some(d) = self.peek() {
                    if d.is_ascii_digit() {
                        digits.push(d);
                        self.pos += 1;
                    } else {
                        break;
                    }
                }
                let n: usize = digits.parse().unwrap_or(usize::MAX);
                if n == 0 || n > self.total_groups {
                    return Err(format!("invalid backreference '\\{digits}'"));
                }
                Node::Backref(n)
            }
            c => Node::Literal(c),
        })
    }

    fn parse_hex_fixed(&mut self, n: usize) -> Result<char, String> {
        let mut value = 0u32;
        for _ in 0..n {
            let c = self
                .bump()
                .ok_or_else(|| "incomplete hex escape".to_string())?;
            let d = c
                .to_digit(16)
                .ok_or_else(|| "invalid hex escape".to_string())?;
            value = value * 16 + d;
        }
        char::from_u32(value).ok_or_else(|| "invalid hex escape".to_string())
    }

    fn parse_unicode_escape(&mut self) -> Result<char, String> {
        if self.peek() == Some('{') {
            if !self.unicode {
                return Err("'\\u{...}' requires the 'u' flag".to_string());
            }
            self.pos += 1;
            let start = self.pos;
            let mut value = 0u32;
            while let Some(c) = self.peek() {
                if c == '}' {
                    break;
                }
                let d = c
                    .to_digit(16)
                    .ok_or_else(|| "invalid '\\u{...}' escape".to_string())?;
                value = value.saturating_mul(16).saturating_add(d);
                self.pos += 1;
                if self.pos - start > 6 {
                    return Err("'\\u{...}' escape is too long".to_string());
                }
            }
            if self.peek() != Some('}') || self.pos == start {
                return Err("invalid '\\u{...}' escape".to_string());
            }
            self.pos += 1;
            return char::from_u32(value).ok_or_else(|| "invalid '\\u{...}' escape".to_string());
        }
        self.parse_hex_fixed(4)
    }
}

/// Pre-scan a pattern to count capturing groups, so forward backreferences
/// such as `\1(a)` can be validated correctly.
fn count_groups(pattern: &str) -> usize {
    let chars: Vec<char> = pattern.chars().collect();
    let mut n = 0;
    let mut in_class = false;
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '\\' => i += 2,
            '[' if !in_class => {
                in_class = true;
                i += 1;
            }
            ']' if in_class => {
                in_class = false;
                i += 1;
            }
            '(' if !in_class => {
                if !(chars.get(i + 1) == Some(&'?') && chars.get(i + 2) == Some(&':')) {
                    n += 1;
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    n
}

// ---------------------------------------------------------------------------
// Backtracking matcher
// ---------------------------------------------------------------------------

struct MatchState {
    chars: Vec<char>,
    caps: Vec<Option<usize>>,
    fold: bool,
    multiline: bool,
    dot_all: bool,
    steps: usize,
}

fn is_line_terminator(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn chars_eq(a: char, b: char, fold: bool) -> bool {
    if !fold {
        a == b
    } else {
        a.to_lowercase().eq(b.to_lowercase())
    }
}

fn fold_char(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

impl CharClass {
    fn matches(&self, c: char, fold: bool) -> bool {
        let mut hit = false;
        for item in &self.items {
            let one = match item {
                ClassItem::Char(x) => chars_eq(*x, c, fold),
                ClassItem::Range(a, b) => {
                    if fold {
                        let c = fold_char(c);
                        fold_char(*a) <= c && c <= fold_char(*b)
                    } else {
                        *a <= c && c <= *b
                    }
                }
                ClassItem::Digit(neg) => c.is_ascii_digit() ^ *neg,
                ClassItem::Word(neg) => is_word(c) ^ *neg,
                ClassItem::Space(neg) => c.is_whitespace() ^ *neg,
            };
            if one {
                hit = true;
                break;
            }
        }
        hit ^ self.negated
    }
}

type Cont<'a> = dyn Fn(&mut MatchState, usize) -> bool + 'a;

fn m(node: &Node, st: &mut MatchState, pos: usize, k: &Cont<'_>) -> bool {
    if st.steps >= STEP_LIMIT {
        return false;
    }
    st.steps += 1;
    let len = st.chars.len();
    match node {
        Node::Empty => k(st, pos),
        Node::Literal(c) => pos < len && chars_eq(*c, st.chars[pos], st.fold) && k(st, pos + 1),
        Node::Any => {
            pos < len && (st.dot_all || !is_line_terminator(st.chars[pos])) && k(st, pos + 1)
        }
        Node::Class(cc) => pos < len && cc.matches(st.chars[pos], st.fold) && k(st, pos + 1),
        Node::Start => {
            (pos == 0 || (st.multiline && pos > 0 && is_line_terminator(st.chars[pos - 1])))
                && k(st, pos)
        }
        Node::End => {
            (pos == len || (st.multiline && pos < len && is_line_terminator(st.chars[pos])))
                && k(st, pos)
        }
        Node::WordBoundary(want) => {
            let left = pos
                .checked_sub(1)
                .map(|i| is_word(st.chars[i]))
                .unwrap_or(false);
            let right = st.chars.get(pos).copied().map(is_word).unwrap_or(false);
            (left != right) == *want && k(st, pos)
        }
        Node::Backref(n) => {
            let range = match (st.caps[2 * n], st.caps[2 * n + 1]) {
                (Some(a), Some(b)) => Some((a, b)),
                _ => None,
            };
            match range {
                None => k(st, pos), // an unset capture matches the empty string
                Some((a, b)) => {
                    let width = b - a;
                    if pos + width <= len
                        && st.chars[pos..pos + width]
                            .iter()
                            .zip(&st.chars[a..b])
                            .all(|(x, y)| chars_eq(*x, *y, st.fold))
                    {
                        k(st, pos + width)
                    } else {
                        false
                    }
                }
            }
        }
        Node::Group(idx, inner) => {
            let saved_start = st.caps[2 * idx];
            st.caps[2 * idx] = Some(pos);
            let after = |st: &mut MatchState, p: usize| {
                let saved_end = st.caps[2 * idx + 1];
                st.caps[2 * idx + 1] = Some(p);
                if k(st, p) {
                    true
                } else {
                    st.caps[2 * idx + 1] = saved_end;
                    false
                }
            };
            let ok = m(inner, st, pos, &after);
            if !ok {
                st.caps[2 * idx] = saved_start;
            }
            ok
        }
        Node::Concat(items) => m_seq(items, 0, st, pos, k),
        Node::Alt(alts) => {
            for alt in alts {
                let snapshot = st.caps.clone();
                if m(alt, st, pos, k) {
                    return true;
                }
                st.caps = snapshot;
            }
            false
        }
        Node::Repeat {
            node,
            min,
            max,
            greedy,
        } => m_repeat(node, *min, *max, *greedy, 0, st, pos, k),
    }
}

fn m_seq(items: &[Node], i: usize, st: &mut MatchState, pos: usize, k: &Cont<'_>) -> bool {
    if i == items.len() {
        return k(st, pos);
    }
    let rest = |st: &mut MatchState, p: usize| m_seq(items, i + 1, st, p, k);
    m(&items[i], st, pos, &rest)
}

#[allow(clippy::too_many_arguments)]
fn m_repeat(
    node: &Node,
    min: usize,
    max: Option<usize>,
    greedy: bool,
    count: usize,
    st: &mut MatchState,
    pos: usize,
    k: &Cont<'_>,
) -> bool {
    if count < min {
        let more =
            |st: &mut MatchState, p: usize| m_repeat(node, min, max, greedy, count + 1, st, p, k);
        return m(node, st, pos, &more);
    }
    if !max.map_or(true, |mx| count < mx) {
        return k(st, pos);
    }
    // Guard against a body that matches the empty string: allow one such
    // iteration (so captures still work) but do not recurse into another.
    let more = |st: &mut MatchState, p: usize| {
        if p == pos {
            k(st, p)
        } else {
            m_repeat(node, min, max, greedy, count + 1, st, p, k)
        }
    };
    if greedy {
        let snapshot = st.caps.clone();
        if m(node, st, pos, &more) {
            return true;
        }
        st.caps = snapshot;
        k(st, pos)
    } else {
        if k(st, pos) {
            return true;
        }
        let snapshot = st.caps.clone();
        if m(node, st, pos, &more) {
            return true;
        }
        st.caps = snapshot;
        false
    }
}

// ---------------------------------------------------------------------------
// Public RegExp data
// ---------------------------------------------------------------------------

/// One successful match: the character range plus one range per capture group
/// (group 0 is the whole match).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchResult {
    pub start: usize,
    pub end: usize,
    /// `captures[i]` is `(start, end)` in character indices.
    pub captures: Vec<Option<(usize, usize)>>,
}

/// Mutable state of a first-class RegExp value.
pub struct RegExpData {
    source_text: String,
    flags: Flags,
    last_index: usize,
    node: Node,
    groups: usize,
}

impl RegExpData {
    /// Compile `pattern` with `flags`. Pattern or flag errors are returned as
    /// human-readable messages (the interpreter turns them into SyntaxError).
    pub fn new(pattern: &str, flags: &str) -> Result<RegExpData, String> {
        let flags = Flags::parse(flags)?;
        let unicode = flags.unicode_mode();
        let (node, groups) = Parser::parse(pattern, unicode)?;
        Ok(RegExpData {
            source_text: pattern.to_string(),
            flags,
            last_index: 0,
            node,
            groups,
        })
    }

    /// Raw pattern text as written in source.
    pub fn source_text(&self) -> &str {
        &self.source_text
    }

    /// Spec-style `.source` (`(?:)` for an empty pattern).
    pub fn source(&self) -> String {
        if self.source_text.is_empty() {
            "(?:)".to_string()
        } else {
            self.source_text.clone()
        }
    }

    /// Canonical flag string.
    pub fn flags_string(&self) -> String {
        self.flags.render()
    }

    pub fn flags(&self) -> Flags {
        self.flags
    }

    pub fn last_index(&self) -> usize {
        self.last_index
    }

    pub fn set_last_index(&mut self, n: usize) {
        self.last_index = n;
    }

    pub fn group_count(&self) -> usize {
        self.groups
    }

    /// Run `exec`: search from `lastIndex` when global, otherwise from 0.
    pub fn exec(&mut self, input: &str) -> Option<MatchResult> {
        let chars: Vec<char> = input.chars().collect();
        let len = chars.len();
        let mut pos = if self.flags.global {
            self.last_index.min(len)
        } else {
            0
        };
        while pos <= len {
            let mut st = MatchState {
                chars: chars.clone(),
                caps: vec![None; 2 * (self.groups + 1)],
                fold: self.flags.ignore_case,
                multiline: self.flags.multiline,
                dot_all: self.flags.dot_all,
                steps: 0,
            };
            st.caps[0] = Some(pos);
            let finish = |st: &mut MatchState, p: usize| {
                st.caps[1] = Some(p);
                true
            };
            if m(&self.node, &mut st, pos, &finish) {
                let start = st.caps[0].unwrap();
                let end = st.caps[1].unwrap();
                if self.flags.global {
                    // ECMA-262 AdvanceStringIndex: a zero-length match must
                    // still advance `lastIndex`, otherwise repeated exec/test
                    // on e.g. `/^/g` would never make progress.
                    self.last_index = if end > start {
                        end
                    } else if end >= len {
                        0
                    } else {
                        end + 1
                    };
                }
                let captures = (0..=self.groups)
                    .map(|i| match (st.caps[2 * i], st.caps[2 * i + 1]) {
                        (Some(a), Some(b)) => Some((a, b)),
                        _ => None,
                    })
                    .collect();
                return Some(MatchResult {
                    start,
                    end,
                    captures,
                });
            }
            if pos == len {
                break;
            }
            pos += 1;
        }
        if self.flags.global {
            self.last_index = 0;
        }
        None
    }

    /// `test` shares the search (and global `lastIndex` updates) with `exec`.
    pub fn test(&mut self, input: &str) -> bool {
        self.exec(input).is_some()
    }
}

/// Shared, mutable handle to a RegExp value.
pub type RegExpRef = Rc<RefCell<RegExpData>>;

#[cfg(test)]
mod tests {
    use super::*;

    fn data(pattern: &str, flags: &str) -> RegExpData {
        RegExpData::new(pattern, flags).unwrap()
    }

    #[test]
    fn literal_and_anchors() {
        assert!(data("abc", "").test("xxabcyy"));
        assert!(!data("abc", "").test("abx"));
        assert!(data("^abc$", "").test("abc"));
        assert!(!data("^abc$", "").test("xabc"));
    }

    #[test]
    fn quantifiers_and_alternation() {
        assert!(data("a*b", "").test("aaab"));
        assert!(!data("a+b", "").test("b"));
        assert!(data("a+b", "").test("ab"));
        assert!(data("ab|cd", "").test("xxcd"));
        assert!(data("a{2,3}", "").test("aaa"));
    }

    #[test]
    fn classes_and_escapes() {
        assert!(data("[a-c]+", "").test("abcba"));
        assert!(data("[^0-9]+", "").test("abc"));
        assert!(data("\\d+", "").test("123"));
        assert!(data("\\w+", "").test("a_9"));
        assert!(data("\\s", "").test(" "));
    }

    #[test]
    fn captures_and_backrefs() {
        let mut re = data("(a)(b)", "");
        let m = re.exec("zabz").unwrap();
        assert_eq!(m.start, 1);
        assert_eq!(m.captures[1], Some((1, 2)));
        assert_eq!(m.captures[2], Some((2, 3)));
        assert!(data("(ab)\\1", "").test("abab"));
    }

    #[test]
    fn invalid_patterns_are_errors() {
        assert!(RegExpData::new("(", "").is_err());
        assert!(RegExpData::new("[a", "").is_err());
        assert!(RegExpData::new("*a", "").is_err());
        assert!(RegExpData::new("a{3,2}", "").is_err());
        assert!(RegExpData::new("\\1", "").is_err());
        assert!(RegExpData::new("x", "gg").is_err());
    }

    #[test]
    fn global_zero_width_match_advances_last_index() {
        let mut re = data("a*", "g");
        assert_eq!(re.exec("bb").unwrap().start, 0);
        assert_eq!(re.last_index(), 1);
        assert_eq!(re.exec("bb").unwrap().start, 1);
        assert_eq!(re.last_index(), 2);
        assert_eq!(re.exec("bb").unwrap().start, 2);
        assert_eq!(re.last_index(), 0);
    }

    #[test]
    fn excessive_nesting_is_rejected() {
        let pattern = format!(
            "{}{}",
            "(".repeat(MAX_PATTERN_DEPTH + 2),
            ")".repeat(MAX_PATTERN_DEPTH + 2)
        );
        assert!(RegExpData::new(&pattern, "").is_err());
    }
}
