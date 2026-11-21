//! A small, first-party regular-expression engine for Privacy Shield rules.
//!
//! **Status: Implemented and tested** for the subset below. This is *not* a
//! general-purpose regex crate: it is deliberately tiny, `std`-only, and
//! free of `unsafe`. It exists so network rules (`/pattern/flags`) and
//! cosmetic text filters (`:has-text(/pattern/)`) can share one matcher.
//!
//! # Supported grammar
//!
//! * literals (including UTF-8 scalar values), `.` (any char except `\n`)
//! * anchors `^` (start of the whole input) and `$` (end of the whole input)
//! * character classes `[abc]`, `[a-z]`, `[^…]`, with escapes inside
//! * escapes `\d \D \w \W \s \S`, `\n \r \t`, and `\x` → literal `x`
//! * groups `(…)` (capturing, numbered from 1), alternation `a|b`
//! * quantifiers `*`, `+`, `?`, `{n}`, `{n,}`, `{n,m}`, each with an optional
//!   lazy suffix `?`
//! * flags `i` (ASCII case-insensitive) and `u` (accepted as a no-op: matching
//!   is already done on Unicode scalar values). At least one flag is required
//!   for a *network* rule so `/substring/` stays a plain substring rule; the
//!   lower-level [`Regex::parse_with_flags`] allows empty flags for cosmetic
//!   filters where there is no such ambiguity.
//!
//! # Non-goals
//!
//! No backreferences, look-around, named groups, `(?:…)` non-capturing groups,
//! Unicode property classes, POSIX classes, or inline flags. Matching is a
//! bounded backtracking VM: a per-search step budget ([`STEP_BUDGET`]) turns
//! pathological patterns into "no match" instead of a hang. This is an
//! intentional, documented limitation — the engine is a filter matcher, not a
//! drop-in replacement for a full regex engine.

use std::collections::HashSet;

/// Maximum VM steps per single search attempt. Bounds pathological
/// backtracking; a budget exhaustion is reported as "no match".
pub const STEP_BUDGET: usize = 200_000;

/// One element of a character class.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ClassItem {
    Char(char),
    Range(char, char),
    Digit,
    NotDigit,
    Word,
    NotWord,
    Space,
    NotSpace,
}

/// A compiled character predicate (literal, `.`, or a character class).
#[derive(Debug, Clone, PartialEq, Eq)]
enum Pred {
    Literal(char),
    Class {
        negated: bool,
        items: Vec<ClassItem>,
    },
}

/// Parsed regex syntax tree.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Node {
    Empty,
    Literal(char),
    Any,
    Class {
        negated: bool,
        items: Vec<ClassItem>,
    },
    Start,
    End,
    Concat(Vec<Node>),
    Alt(Vec<Node>),
    Repeat {
        inner: Box<Node>,
        min: usize,
        max: Option<usize>,
        greedy: bool,
    },
    Group {
        index: usize,
        inner: Box<Node>,
    },
}

/// VM instruction. `Split(a, b)` prefers `a`, then `b` (the backtracking
/// alternative). `Save(n)` writes the current byte position to capture slot
/// `n`; slots `0`/`1` are the whole match and are filled by [`Regex::find`].
#[derive(Debug, Clone, PartialEq, Eq)]
enum Inst {
    Nop,
    Char(Pred),
    Any,
    Start,
    End,
    Split(usize, usize),
    Jmp(usize),
    Save(usize),
    Match,
}

/// A compiled regular expression together with its canonical source and
/// flags. Equality compares only the source text and flags (the program is a
/// deterministic function of them).
#[derive(Debug, Clone)]
pub struct Regex {
    source: String,
    flags: String,
    ignore_case: bool,
    program: Vec<Inst>,
    group_count: usize,
}

impl PartialEq for Regex {
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source && self.flags == other.flags
    }
}
impl Eq for Regex {}

/// One match found by [`Regex::find`], with capture groups.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegexMatch {
    pub start: usize,
    pub end: usize,
    caps: Vec<Option<usize>>,
}

impl RegexMatch {
    /// Byte range of capture group `n` (`0` = whole match), if it participated.
    pub fn group(&self, n: usize) -> Option<(usize, usize)> {
        let (a, b) = (
            self.caps.get(2 * n).copied().flatten()?,
            self.caps.get(2 * n + 1).copied().flatten()?,
        );
        Some((a, b))
    }
}

/// Result of splitting a `/pattern/flags` literal. The string is scanned with
/// awareness of backslash escapes and `[…]` classes, so a `/` inside the
/// pattern does not end it prematurely.
///
/// Returns `(pattern_source, flags, remainder_after_flags)`. `flags` may be
/// empty; callers decide whether that is legal.
pub fn split_literal(src: &str) -> Option<(&str, &str, &str)> {
    let bytes = src.as_bytes();
    if bytes.first() != Some(&b'/') {
        return None;
    }
    let mut i = 1usize;
    let mut in_class = false;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => {
                i += 2;
                continue;
            }
            b'[' => in_class = true,
            b']' => in_class = false,
            b'/' if !in_class => {
                let pattern = &src[1..i];
                let mut f = i + 1;
                while f < bytes.len() && bytes[f].is_ascii_alphabetic() {
                    f += 1;
                }
                return Some((pattern, &src[i + 1..f], &src[f..]));
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// Byte index just past a `/pattern/flags` literal beginning at `start`, or
/// `None` if it is unterminated. Used by the selector tokenizer to keep regex
/// text from being mistaken for combinators or option markers.
pub fn skip_literal_end(src: &str, start: usize) -> Option<usize> {
    let (pattern, flags, _) = split_literal(&src[start..])?;
    Some(start + 1 + pattern.len() + 1 + flags.len())
}

impl Regex {
    /// Compile a regex with an explicit flag string. Each flag must be `i`
    /// or `u`; duplicates are accepted. At least one flag is required.
    pub fn parse(source: &str, flags: &str) -> Result<Regex, String> {
        if flags.is_empty() {
            return Err("regular-expression rules require at least one flag ('i' or 'u')".into());
        }
        Self::parse_with_flags(source, flags)
    }

    /// Compile a regex, allowing an empty flag string. Used for cosmetic
    /// `:has-text(/…/)` filters where `/…/` is unambiguous on its own.
    pub fn parse_with_flags(source: &str, flags: &str) -> Result<Regex, String> {
        for f in flags.chars() {
            if f != 'i' && f != 'u' {
                return Err(format!("unsupported regular-expression flag '{}'", f));
            }
        }
        let ignore_case = flags.contains('i');
        let mut parser = Parser {
            chars: source.chars().collect(),
            pos: 0,
            group_count: 0,
        };
        let tree = parser.parse()?;
        let mut program = Vec::new();
        emit(&tree, &mut program);
        program.push(Inst::Match);
        Ok(Regex {
            source: source.to_string(),
            flags: flags.to_string(),
            ignore_case,
            program,
            group_count: parser.group_count,
        })
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn flags(&self) -> &str {
        &self.flags
    }

    /// Leftmost search at or after byte `from`. Returns match bounds and
    /// capture groups. Anchors `^`/`$` always refer to the whole input.
    pub fn find(&self, text: &str, from: usize) -> Option<RegexMatch> {
        let mut start = from.min(text.len());
        loop {
            let mut caps = vec![None; 2 * (self.group_count + 1)];
            caps[0] = Some(start);
            if let Some((end, mut caps)) = self.run(text, start, caps) {
                caps[1] = Some(end);
                return Some(RegexMatch { start, end, caps });
            }
            if start >= text.len() {
                return None;
            }
            start += text[start..]
                .chars()
                .next()
                .map(char::len_utf8)
                .unwrap_or(1);
        }
    }

    pub fn is_match(&self, text: &str) -> bool {
        self.find(text, 0).is_some()
    }

    /// Does the regex match *starting exactly at* `pos`? Returns the end byte
    /// offset on success. Anchors still refer to the whole input.
    pub fn match_at(&self, text: &str, pos: usize) -> Option<usize> {
        let mut caps = vec![None; 2 * (self.group_count + 1)];
        caps[0] = Some(pos);
        self.run(text, pos, caps).map(|(end, _)| end)
    }

    /// Replace every non-overlapping match with `replacement`.
    ///
    /// In the replacement, `$0`–`$9` expand to capture groups (`$0` is the
    /// whole match), `$$` is a literal `$`, and a missing group is empty.
    pub fn replace_all(&self, text: &str, replacement: &str) -> String {
        let mut out = String::new();
        let mut cursor = 0usize;
        while let Some(m) = self.find(text, cursor) {
            if m.start < cursor {
                break;
            }
            out.push_str(&text[cursor..m.start]);
            expand_replacement(&mut out, replacement, text, &m);
            if m.end == m.start {
                // Zero-width match: emit one char of input and move on so the
                // loop cannot stall.
                if m.end >= text.len() {
                    cursor = text.len() + 1;
                    break;
                }
                let c = text[m.end..].chars().next().unwrap();
                out.push(c);
                cursor = m.end + c.len_utf8();
            } else {
                cursor = m.end;
            }
        }
        if cursor <= text.len() {
            out.push_str(&text[cursor..]);
        }
        out
    }

    /// Backtracking VM. Returns the first match (in greedy/priority order)
    /// starting exactly at `pos`, together with capture slots.
    fn run(
        &self,
        text: &str,
        pos: usize,
        caps: Vec<Option<usize>>,
    ) -> Option<(usize, Vec<Option<usize>>)> {
        #[derive(Clone)]
        struct Thread {
            pc: usize,
            pos: usize,
            caps: Vec<Option<usize>>,
        }

        let mut stack = vec![Thread { pc: 0, pos, caps }];
        // A state (pc, pos) has a deterministic outcome; the first time we
        // finish exploring one, any later visit is redundant. This also
        // breaks zero-width loops such as `(a*)*`.
        let mut seen: HashSet<(usize, usize)> = HashSet::new();
        let mut steps = 0usize;

        while let Some(mut th) = stack.pop() {
            loop {
                steps += 1;
                if steps > STEP_BUDGET {
                    return None;
                }
                if !seen.insert((th.pc, th.pos)) || th.pc >= self.program.len() {
                    break;
                }
                match &self.program[th.pc] {
                    Inst::Nop => th.pc += 1,
                    Inst::Jmp(target) => th.pc = *target,
                    Inst::Split(a, b) => {
                        let mut alt = th.clone();
                        alt.pc = *b;
                        stack.push(alt);
                        th.pc = *a;
                    }
                    Inst::Char(pred) => {
                        if th.pos >= text.len() {
                            break;
                        }
                        let c = text[th.pos..].chars().next().unwrap();
                        if !pred_matches(pred, c, self.ignore_case) {
                            break;
                        }
                        th.pos += c.len_utf8();
                        th.pc += 1;
                    }
                    Inst::Any => {
                        if th.pos >= text.len() {
                            break;
                        }
                        let c = text[th.pos..].chars().next().unwrap();
                        if c == '\n' {
                            break;
                        }
                        th.pos += c.len_utf8();
                        th.pc += 1;
                    }
                    Inst::Start => {
                        if th.pos == 0 {
                            th.pc += 1;
                        } else {
                            break;
                        }
                    }
                    Inst::End => {
                        if th.pos == text.len() {
                            th.pc += 1;
                        } else {
                            break;
                        }
                    }
                    Inst::Save(slot) => {
                        th.caps[*slot] = Some(th.pos);
                        th.pc += 1;
                    }
                    Inst::Match => return Some((th.pos, th.caps)),
                }
            }
        }
        None
    }
}

fn expand_replacement(out: &mut String, replacement: &str, text: &str, m: &RegexMatch) {
    let chars: Vec<char> = replacement.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '$' && i + 1 < chars.len() {
            match chars[i + 1] {
                '$' => {
                    out.push('$');
                    i += 2;
                    continue;
                }
                c if c.is_ascii_digit() => {
                    let n = c.to_digit(10).unwrap() as usize;
                    if let Some((a, b)) = m.group(n) {
                        out.push_str(&text[a..b]);
                    }
                    i += 2;
                    continue;
                }
                _ => {}
            }
        }
        out.push(chars[i]);
        i += 1;
    }
}

fn pred_matches(pred: &Pred, c: char, ignore_case: bool) -> bool {
    match pred {
        Pred::Literal(ch) => chars_equal(*ch, c, ignore_case),
        Pred::Class { negated, items } => {
            let mut hit = false;
            for item in items {
                let m = match item {
                    ClassItem::Char(ch) => chars_equal(*ch, c, ignore_case),
                    ClassItem::Range(a, b) => {
                        let (lo, hi) = if ignore_case {
                            (a.to_ascii_lowercase(), b.to_ascii_lowercase())
                        } else {
                            (*a, *b)
                        };
                        let v = if ignore_case {
                            c.to_ascii_lowercase()
                        } else {
                            c
                        };
                        lo <= v && v <= hi
                    }
                    ClassItem::Digit => c.is_ascii_digit(),
                    ClassItem::NotDigit => !c.is_ascii_digit(),
                    ClassItem::Word => c.is_ascii_alphanumeric() || c == '_',
                    ClassItem::NotWord => !(c.is_ascii_alphanumeric() || c == '_'),
                    ClassItem::Space => c.is_ascii_whitespace(),
                    ClassItem::NotSpace => !c.is_ascii_whitespace(),
                };
                if m {
                    hit = true;
                    break;
                }
            }
            hit != *negated
        }
    }
}

fn chars_equal(a: char, b: char, ignore_case: bool) -> bool {
    if ignore_case {
        a.to_ascii_lowercase() == b.to_ascii_lowercase()
    } else {
        a == b
    }
}

// ---------------------------------------------------------------------------
// Parser
// ---------------------------------------------------------------------------

struct Parser {
    chars: Vec<char>,
    pos: usize,
    group_count: usize,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn parse(&mut self) -> Result<Node, String> {
        let node = self.parse_alt()?;
        if self.pos != self.chars.len() {
            return Err(format!(
                "unexpected '{}' in regular expression",
                self.chars[self.pos]
            ));
        }
        Ok(node)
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
        let mut nodes = Vec::new();
        while let Some(c) = self.peek() {
            if c == '|' || c == ')' {
                break;
            }
            nodes.push(self.parse_repeat()?);
        }
        Ok(match nodes.len() {
            0 => Node::Empty,
            1 => nodes.pop().unwrap(),
            _ => Node::Concat(nodes),
        })
    }

    fn parse_repeat(&mut self) -> Result<Node, String> {
        let atom = self.parse_atom()?;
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
            Some('{') => match self.try_braces()? {
                Some(bounds) => bounds,
                None => return Ok(atom),
            },
            _ => return Ok(atom),
        };
        let mut greedy = true;
        if self.peek() == Some('?') {
            greedy = false;
            self.pos += 1;
        }
        if let Some(m) = max {
            if m < min {
                return Err("invalid repetition bounds (max < min)".into());
            }
        }
        Ok(Node::Repeat {
            inner: Box::new(atom),
            min,
            max,
            greedy,
        })
    }

    /// Parse `{n}`, `{n,}` or `{n,m}`. On malformed input the `{` is left for
    /// the next iteration to treat as a literal and `Ok(None)` is returned.
    fn try_braces(&mut self) -> Result<Option<(usize, Option<usize>)>, String> {
        let save = self.pos;
        self.pos += 1; // '{'
        let n = match self.read_number() {
            Some(n) => n,
            None => {
                self.pos = save;
                return Ok(None);
            }
        };
        let max = match self.peek() {
            Some('}') => {
                self.pos += 1;
                Some(n)
            }
            Some(',') => {
                self.pos += 1;
                match self.read_number() {
                    Some(m) if self.peek() == Some('}') => {
                        self.pos += 1;
                        Some(m)
                    }
                    None if self.peek() == Some('}') => {
                        self.pos += 1;
                        None
                    }
                    _ => {
                        self.pos = save;
                        return Ok(None);
                    }
                }
            }
            _ => {
                self.pos = save;
                return Ok(None);
            }
        };
        Ok(Some((n, max)))
    }

    fn read_number(&mut self) -> Option<usize> {
        let start = self.pos;
        let mut value = 0usize;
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

    fn parse_atom(&mut self) -> Result<Node, String> {
        let c = self
            .peek()
            .ok_or("trailing quantifier in regular expression")?;
        match c {
            '(' => {
                self.pos += 1;
                self.group_count += 1;
                let index = self.group_count;
                let inner = self.parse_alt()?;
                if self.peek() != Some(')') {
                    return Err("unclosed '(' in regular expression".into());
                }
                self.pos += 1;
                Ok(Node::Group {
                    index,
                    inner: Box::new(inner),
                })
            }
            '[' => self.parse_class(),
            '.' => {
                self.pos += 1;
                Ok(Node::Any)
            }
            '^' => {
                self.pos += 1;
                Ok(Node::Start)
            }
            '$' => {
                self.pos += 1;
                Ok(Node::End)
            }
            '\\' => self.parse_escape_node(),
            '*' | '+' | '?' => Err(format!("nothing to repeat before '{}'", c)),
            ')' => Err("unmatched ')' in regular expression".into()),
            other => {
                self.pos += 1;
                Ok(Node::Literal(other))
            }
        }
    }

    /// Parse an escape outside a character class. Shorthand classes (`\d`,
    /// `\w`, `\s` and their negations) become one-element classes; everything
    /// else is a literal (so `\.` and `\/` work as expected).
    fn parse_escape_node(&mut self) -> Result<Node, String> {
        self.pos += 1; // '\'
        let c = self
            .peek()
            .ok_or("trailing backslash in regular expression")?;
        self.pos += 1;
        let item = match c {
            'd' => Some(ClassItem::Digit),
            'D' => Some(ClassItem::NotDigit),
            'w' => Some(ClassItem::Word),
            'W' => Some(ClassItem::NotWord),
            's' => Some(ClassItem::Space),
            'S' => Some(ClassItem::NotSpace),
            _ => None,
        };
        if let Some(item) = item {
            return Ok(Node::Class {
                negated: false,
                items: vec![item],
            });
        }
        Ok(Node::Literal(match c {
            'n' => '\n',
            'r' => '\r',
            't' => '\t',
            other => other,
        }))
    }

    fn parse_escape_item(&mut self) -> Result<ClassItem, String> {
        self.pos += 1; // '\'
        let c = self.peek().ok_or("trailing backslash in character class")?;
        self.pos += 1;
        Ok(match c {
            'd' => ClassItem::Digit,
            'D' => ClassItem::NotDigit,
            'w' => ClassItem::Word,
            'W' => ClassItem::NotWord,
            's' => ClassItem::Space,
            'S' => ClassItem::NotSpace,
            'n' => ClassItem::Char('\n'),
            'r' => ClassItem::Char('\r'),
            't' => ClassItem::Char('\t'),
            other => ClassItem::Char(other),
        })
    }

    fn parse_class(&mut self) -> Result<Node, String> {
        self.pos += 1; // '['
        let negated = if self.peek() == Some('^') {
            self.pos += 1;
            true
        } else {
            false
        };
        let mut items = Vec::new();
        let mut first = true;
        loop {
            let c = match self.peek() {
                Some(c) => c,
                None => return Err("unterminated character class".into()),
            };
            if c == ']' && !first {
                self.pos += 1;
                break;
            }
            first = false;
            let item = if c == '\\' {
                self.parse_escape_item()?
            } else {
                self.pos += 1;
                ClassItem::Char(c)
            };
            // Range only between two plain characters.
            if let ClassItem::Char(a) = item {
                if self.peek() == Some('-') {
                    let save = self.pos;
                    self.pos += 1;
                    if !matches!(self.peek(), Some(']') | None) {
                        let end = if self.peek() == Some('\\') {
                            self.parse_escape_item()?
                        } else {
                            let e = self.peek().unwrap();
                            self.pos += 1;
                            ClassItem::Char(e)
                        };
                        if let ClassItem::Char(b) = end {
                            if a > b {
                                return Err(format!("invalid range '{}-{}'", a, b));
                            }
                            items.push(ClassItem::Range(a, b));
                            continue;
                        }
                        return Err("invalid character-class range".into());
                    }
                    self.pos = save;
                }
                items.push(ClassItem::Char(a));
            } else {
                items.push(item);
            }
        }
        Ok(Node::Class { negated, items })
    }
}

// ---------------------------------------------------------------------------
// Compiler
// ---------------------------------------------------------------------------

fn emit(node: &Node, prog: &mut Vec<Inst>) -> usize {
    match node {
        Node::Empty => {
            let entry = prog.len();
            prog.push(Inst::Nop);
            entry
        }
        Node::Literal(c) => {
            let entry = prog.len();
            prog.push(Inst::Char(Pred::Literal(*c)));
            entry
        }
        Node::Any => {
            let entry = prog.len();
            prog.push(Inst::Any);
            entry
        }
        Node::Class { negated, items } => {
            let entry = prog.len();
            prog.push(Inst::Char(Pred::Class {
                negated: *negated,
                items: items.clone(),
            }));
            entry
        }
        Node::Start => {
            let entry = prog.len();
            prog.push(Inst::Start);
            entry
        }
        Node::End => {
            let entry = prog.len();
            prog.push(Inst::End);
            entry
        }
        Node::Concat(nodes) => {
            let mut entry = None;
            for n in nodes {
                let e = emit(n, prog);
                if entry.is_none() {
                    entry = Some(e);
                }
            }
            entry.unwrap_or_else(|| {
                let e = prog.len();
                prog.push(Inst::Nop);
                e
            })
        }
        Node::Alt(alts) => {
            // The entry must be the *first* emitted instruction so callers can
            // rely on fall-through. Emit the split chain up front, then the
            // branches, then patch both the splits and the branch exits.
            let entry = prog.len();
            let mut splits = Vec::new();
            for _ in 0..alts.len() - 1 {
                splits.push(prog.len());
                prog.push(Inst::Split(0, 0));
            }
            let mut starts = Vec::new();
            let mut exits = Vec::new();
            for alt in alts {
                starts.push(emit(alt, prog));
                exits.push(prog.len());
                prog.push(Inst::Jmp(usize::MAX));
            }
            for (i, &split) in splits.iter().enumerate() {
                let next = if i + 1 < splits.len() {
                    splits[i + 1]
                } else {
                    starts[starts.len() - 1]
                };
                prog[split] = Inst::Split(starts[i], next);
            }
            let end = prog.len();
            for exit in exits {
                prog[exit] = Inst::Jmp(end);
            }
            entry
        }
        Node::Repeat {
            inner,
            min,
            max,
            greedy,
        } => {
            let mut entry = None;
            for _ in 0..*min {
                let e = emit(inner, prog);
                if entry.is_none() {
                    entry = Some(e);
                }
            }
            match max {
                Some(m) => {
                    let mut optionals: Vec<(usize, usize)> = Vec::new();
                    for _ in *min..*m {
                        let split = prog.len();
                        prog.push(Inst::Split(0, 0));
                        let body = emit(inner, prog);
                        optionals.push((split, body));
                    }
                    let after = prog.len();
                    if optionals.is_empty() {
                        entry.get_or_insert_with(|| {
                            let e = prog.len();
                            prog.push(Inst::Nop);
                            e
                        });
                    } else {
                        for i in (0..optionals.len()).rev() {
                            let (split, body) = optionals[i];
                            let next = if i + 1 < optionals.len() {
                                optionals[i + 1].0
                            } else {
                                after
                            };
                            prog[split] = if *greedy {
                                Inst::Split(body, next)
                            } else {
                                Inst::Split(next, body)
                            };
                        }
                        entry.get_or_insert(optionals[0].0);
                    }
                }
                None => {
                    let split = prog.len();
                    prog.push(Inst::Split(0, 0));
                    let body = emit(inner, prog);
                    prog.push(Inst::Jmp(split));
                    let after = prog.len();
                    prog[split] = if *greedy {
                        Inst::Split(body, after)
                    } else {
                        Inst::Split(after, body)
                    };
                    entry.get_or_insert(split);
                }
            }
            entry.unwrap_or_else(|| {
                let e = prog.len();
                prog.push(Inst::Nop);
                e
            })
        }
        Node::Group { index, inner } => {
            let entry = prog.len();
            prog.push(Inst::Save(2 * index));
            emit(inner, prog);
            prog.push(Inst::Save(2 * index + 1));
            entry
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn re(src: &str, flags: &str) -> Regex {
        Regex::parse(src, flags).unwrap()
    }

    #[test]
    fn literals_anchors_and_search() {
        let r = re("abc", "i");
        assert!(r.is_match("xxABCxx"));
        assert!(!r.is_match("xxabxx"));
        let anchored = re("^abc$", "i");
        assert!(anchored.is_match("AbC"));
        assert!(!anchored.is_match("xAbC"));
        assert!(!anchored.is_match("AbCx"));
    }

    #[test]
    fn dot_and_character_classes() {
        assert!(re("a.c", "i").is_match("abc"));
        assert!(!re("a.c", "i").is_match("a\nc"));
        assert!(re("[a-c]+", "i").is_match("ABC"));
        assert!(re("[^a-c]+", "i").is_match("xyz"));
        assert!(!re("[^a-c]+", "i").is_match("abc"));
        assert!(re("[\\d]+", "i").is_match("123"));
        assert!(re("[a-z\\d]", "i").is_match("7"));
        assert!(re("[\\w]+", "i").is_match("a_9"));
        assert!(re("[\\s]", "i").is_match(" "));
    }

    #[test]
    fn escapes_and_literal_slash() {
        assert!(re("a\\.b", "i").is_match("xa.by"));
        assert!(!re("a\\.b", "i").is_match("xaxby"));
        assert!(re("a\\/b", "i").is_match("a/b"));
        assert_eq!(
            split_literal("/a\\/b/i").map(|(s, f, _)| (s, f)),
            Some(("a\\/b", "i"))
        );
    }

    #[test]
    fn quantifiers_and_lazy_suffix() {
        assert!(re("ab*c", "i").is_match("ac"));
        assert!(re("ab+c", "i").is_match("abbc"));
        assert!(!re("ab+c", "i").is_match("ac"));
        assert!(re("ab?c", "i").is_match("ac"));
        assert!(re("a{2,3}", "i").is_match("aaa"));
        assert!(!re("a{2,3}", "i").is_match("a"));
        assert!(re("a{2,}", "i").is_match("aaaa"));
        assert!(re("a{3}", "i").is_match("aaa"));
        assert_eq!(re("a+?", "i").find("aaa", 0).map(|m| m.end), Some(1));
    }

    #[test]
    fn alternation_and_groups() {
        let r = re("^(cat|dog)s$", "i");
        assert!(r.is_match("CATS"));
        assert!(r.is_match("dogs"));
        assert!(!r.is_match("birds"));
    }

    #[test]
    fn captures_and_replace_all() {
        let r = re("(a)(b)?", "i");
        let m = r.find("zab", 0).unwrap();
        assert_eq!(m.group(0), Some((1, 3)));
        assert_eq!(m.group(1), Some((1, 2)));
        assert_eq!(m.group(2), Some((2, 3)));
        assert_eq!(r.replace_all("ab ab", "[$0/$1]"), "[ab/a] [ab/a]");
        assert_eq!(re("a", "i").replace_all("$$ a", "<$0>"), "$$ <a>");
    }

    #[test]
    fn flags_and_errors() {
        assert!(Regex::parse("x", "").is_err());
        assert!(Regex::parse("x", "z").is_err());
        assert!(Regex::parse("(", "i").is_err());
        assert!(Regex::parse("[abc", "i").is_err());
        assert!(Regex::parse("a{3,2}", "i").is_err());
        assert_eq!(re("x", "u").flags(), "u");
    }
}
