//! Selector AST, parsing, specificity and serialization.
//!
//! The selector grammar implemented is a practical subset of Selectors 4:
//! type selectors (optionally name-space-prefixed as `ns|tag`), the universal
//! selector `*`, id and class selectors, attribute selectors with all six
//! match operators and the `i`/`s` case flags, the descendant/child/sibling
//! combinators, and the pseudo-classes and pseudo-elements listed below.
//!
//! Unknown or unparseable selectors are **never** silently accepted: the
//! parse fails with a [`ParseError`] and the owning rule is dropped by the
//! stylesheet parser (per CSS error handling).
//!
//! # Coverage and status
//!
//! - Type selectors (`tag`, `ns|tag`, `|tag`, `*|tag`), universal `*` —
//!   **Implemented and tested**.
//! - `#id`, `.class` — **Implemented and tested**.
//! - Attribute selectors `[a] [a=v] [a="v"] [a^=v] [a$=v] [a*=v] [a~=v]
//!   [a|=v]` with optional `i`/`s` flags and namespace prefixes —
//!   **Implemented and tested**.
//! - Combinators: descendant (whitespace), `>`, `+`, `~`; selector lists
//!   with `,` — **Implemented and tested**.
//! - Pseudo-classes `:root :first-child :last-child :only-child
//!   :first-of-type :last-of-type :empty :hover :focus :active :visited
//!   :link :enabled :disabled :checked :not() :is() :where() :has()
//!   :nth-child(an+b [of S]) :nth-of-type(an+b)` — **Implemented and tested**.
//! - `:has()` with a relative-selector list (`> .child`, `+ .sib`, `.desc`,
//!   comma lists) and specificity = most specific argument —
//!   **Implemented and tested**.
//! - Pseudo-elements `::before ::after ::placeholder ::selection ::marker`,
//!   plus legacy single-colon `:before`-style forms normalized to `::` —
//!   **Implemented and tested**.
//! - `Specificity` per spec: ids/classes+attrs+pseudo-classes/type+
//!   pseudo-elements, `:where()` = 0, `:is()`/`:not()`/`:has()` = most specific
//!   argument, `:nth-child(... of S)` adds the most specific selector in
//!   `S` — **Implemented and tested**.
//! - Nesting selector `&` (parsed as [`SimpleSelector::Nesting`]) with
//!   parent-aware specificity via [`SelectorList::specificity_with_parent`] —
//!   **Implemented and tested**.
//! - An+B microsyntax incl. tokenization quirks (`2n-3` is one dimension
//!   token with unit `n-3`), `odd`/`even`, and the `of S` clause —
//!   **Implemented and tested**.
//! - Serialization `to_css()` — **Implemented and tested** (fixed-point
//!   round-trip tested in the stylesheet tests).
//!
//! NOT in this milestone (documented, not faked):
//! - Selector matching against a DOM tree — **Planned** (future
//!   `gudea-engine` style layer).
//! - Full `:has()` *semantics* (subject-relative matching) and forgiving
//!   argument parsing: the argument list is parsed strictly here (an invalid
//!   relative selector rejects the owning rule) — **Planned**.
//! - `:nth-last-child`/`:nth-last-of-type`, `:target`, `:lang()`, `:dir()`,
//!   `::part()`, `::slotted()`, column combinator `||` — **Planned** (unknown
//!   selectors currently cause the rule to be dropped with a recorded error,
//!   never silently accepted).
//! - Expanding `&` into a full cartesian product of parent/child selectors and
//!   multi-level nesting specificity: the structured nested AST and a
//!   one-level parent-aware specificity calculation are provided instead —
//!   **Planned**.
//! - Namespaces are parsed and serialized but no namespace URI resolution
//!   exists (`@namespace` is stored as a raw at-rule) — **Planned**.

use crate::error::ParseError;
use crate::token::{serialize_ident, serialize_string, SpannedToken, Token};

// ---------------------------------------------------------------------------
// AST
// ---------------------------------------------------------------------------

/// A comma-separated list of complex selectors.
#[derive(Debug, Clone, PartialEq)]
pub struct SelectorList(pub Vec<Selector>);

/// A relative selector, as used inside `:has()`.
///
/// The optional leading combinator is relative to the element carrying
/// `:has()`: `> .child` selects a direct child, `+ .sib` the next sibling,
/// `~ .sib` a later sibling, and no combinator (`.desc`) a descendant.
#[derive(Debug, Clone, PartialEq)]
pub struct RelativeSelector {
    /// Optional leading combinator. `None` means an implicit descendant.
    pub leading_combinator: Option<Combinator>,
    /// The complex selector following the optional leading combinator.
    pub selector: Selector,
}

/// A comma-separated list of [`RelativeSelector`]s (the `:has()` argument).
#[derive(Debug, Clone, PartialEq)]
pub struct RelativeSelectorList(pub Vec<RelativeSelector>);

/// A complex selector: a compound selector followed by
/// (combinator, compound selector) pairs.
#[derive(Debug, Clone, PartialEq)]
pub struct Selector {
    /// The first compound selector.
    pub first: CompoundSelector,
    /// Trailing (combinator, compound) pairs.
    pub rest: Vec<(Combinator, CompoundSelector)>,
}

/// A combinator between two compound selectors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Combinator {
    /// Whitespace descendant combinator.
    Descendant,
    /// `>` child combinator.
    Child,
    /// `+` next-sibling combinator.
    NextSibling,
    /// `~` later-sibling combinator.
    LaterSibling,
}

/// A compound selector: a sequence of simple selectors without combinators.
#[derive(Debug, Clone, PartialEq)]
pub struct CompoundSelector(pub Vec<SimpleSelector>);

/// One simple selector.
#[derive(Debug, Clone, PartialEq)]
pub enum SimpleSelector {
    /// `*`, optionally namespace-prefixed.
    Universal(NsPrefix),
    /// `tag`, optionally namespace-prefixed.
    Type {
        /// Namespace prefix.
        namespace: NsPrefix,
        /// Local name (case-preserved).
        name: String,
    },
    /// `#id`.
    Id(String),
    /// `.class`.
    Class(String),
    /// `&` — the nesting selector (CSS Nesting). Its specificity is supplied
    /// by the enclosing rule via [`SelectorList::specificity_with_parent`].
    Nesting,
    /// `[attr ...]`.
    Attribute(AttributeSelector),
    /// `:pseudo-class(...)`.
    PseudoClass(PseudoClass),
    /// `::pseudo-element` (legacy `:` form normalized to this).
    PseudoElement(PseudoElement),
}

/// Namespace prefix state of a type/universal/attribute name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NsPrefix {
    /// No `|` present.
    Absent,
    /// `|name` — explicitly empty (default) namespace.
    Empty,
    /// `*|name` — any namespace.
    Any,
    /// `ns|name`.
    Named(String),
}

/// An attribute selector.
#[derive(Debug, Clone, PartialEq)]
pub struct AttributeSelector {
    /// Namespace prefix of the attribute name.
    pub namespace: NsPrefix,
    /// Attribute local name (case-preserved).
    pub name: String,
    /// Match operator; `None` for the presence form `[a]`.
    pub op: Option<AttrOp>,
    /// Match value; `None` for the presence form.
    pub value: Option<String>,
    /// Optional `i`/`s` case-sensitivity flag.
    pub case_sensitivity: Option<CaseFlag>,
}

/// Attribute match operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttrOp {
    /// `[a=v]`.
    Equals,
    /// `[a~=v]` (whitespace-separated word).
    Includes,
    /// `[a|=v]` (hyphen-separated prefix).
    Dash,
    /// `[a^=v]` (prefix).
    Prefix,
    /// `[a$=v]` (suffix).
    Suffix,
    /// `[a*=v]` (substring).
    Substring,
}

/// Attribute selector case-sensitivity flag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaseFlag {
    /// `i` — match ASCII case-insensitively.
    Insensitive,
    /// `s` — match case-sensitively (explicit).
    Sensitive,
}

/// A known pseudo-class.
#[derive(Debug, Clone, PartialEq)]
pub enum PseudoClass {
    /// `:root`.
    Root,
    /// `:first-child`.
    FirstChild,
    /// `:last-child`.
    LastChild,
    /// `:only-child`.
    OnlyChild,
    /// `:first-of-type`.
    FirstOfType,
    /// `:last-of-type`.
    LastOfType,
    /// `:empty`.
    Empty,
    /// `:hover`.
    Hover,
    /// `:focus`.
    Focus,
    /// `:active`.
    Active,
    /// `:visited`.
    Visited,
    /// `:link`.
    Link,
    /// `:enabled`.
    Enabled,
    /// `:disabled`.
    Disabled,
    /// `:checked`.
    Checked,
    /// `:not(S)`.
    Not(SelectorList),
    /// `:is(S)`.
    Is(SelectorList),
    /// `:where(S)`.
    Where(SelectorList),
    /// `:has(RS)` — a comma-separated list of relative selectors.
    Has(RelativeSelectorList),
    /// `:nth-child(an+b [of S])`.
    NthChild {
        /// Multiplier `a` of `n`.
        a: i32,
        /// Constant `b`.
        b: i32,
        /// Optional `of S` selector list.
        of: Option<SelectorList>,
    },
    /// `:nth-of-type(an+b)`.
    NthOfType {
        /// Multiplier `a` of `n`.
        a: i32,
        /// Constant `b`.
        b: i32,
    },
}

/// A known pseudo-element.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PseudoElement {
    /// `::before` (legacy `:before`).
    Before,
    /// `::after` (legacy `:after`).
    After,
    /// `::placeholder` (legacy `:placeholder`).
    Placeholder,
    /// `::selection` (legacy `:selection`).
    Selection,
    /// `::marker` (legacy `:marker`).
    Marker,
}

// ---------------------------------------------------------------------------
// Specificity
// ---------------------------------------------------------------------------

fn add_spec(a: (u32, u32, u32), b: (u32, u32, u32)) -> (u32, u32, u32) {
    (a.0 + b.0, a.1 + b.1, a.2 + b.2)
}

fn max_spec(a: (u32, u32, u32), b: (u32, u32, u32)) -> (u32, u32, u32) {
    if b > a {
        b
    } else {
        a
    }
}

impl SelectorList {
    /// Specificity of the list: the most specific selector in it.
    ///
    /// For `:is()`/`:not()`/`:has()` argument lists this is exactly the spec
    /// rule; for rule-level use the cascade compares each selector
    /// individually. A bare `&` has no enclosing selector here and therefore
    /// contributes zero; use [`SelectorList::specificity_with_parent`] when
    /// the enclosing rule is known.
    pub fn specificity(&self) -> (u32, u32, u32) {
        self.specificity_with_parent_spec((0, 0, 0))
    }

    /// Specificity of the list when `&` selectors stand for `parent`.
    ///
    /// Each `&` contributes the parent list's specificity. This is the
    /// one-level nesting calculation used by the structured nested-rule AST
    /// (no full selector substitution is performed).
    pub fn specificity_with_parent(&self, parent: &SelectorList) -> (u32, u32, u32) {
        self.specificity_with_parent_spec(parent.specificity())
    }

    fn specificity_with_parent_spec(&self, parent: (u32, u32, u32)) -> (u32, u32, u32) {
        self.0.iter().fold((0, 0, 0), |acc, s| {
            max_spec(acc, s.specificity_with_parent(parent))
        })
    }

    /// Iterate over the selectors in the list.
    pub fn iter(&self) -> impl Iterator<Item = &Selector> {
        self.0.iter()
    }
}

impl RelativeSelectorList {
    /// Specificity of a `:has()` argument list: the most specific relative
    /// selector. Leading combinators do not contribute specificity.
    pub fn specificity(&self) -> (u32, u32, u32) {
        self.0
            .iter()
            .fold((0, 0, 0), |acc, r| max_spec(acc, r.selector.specificity()))
    }
}

impl Selector {
    /// Specificity as `(ids, classes/attrs/pseudo-classes, types/pseudo-elements)`.
    pub fn specificity(&self) -> (u32, u32, u32) {
        self.specificity_with_parent((0, 0, 0))
    }

    fn specificity_with_parent(&self, parent: (u32, u32, u32)) -> (u32, u32, u32) {
        let mut s = (0, 0, 0);
        for simple in &self.first.0 {
            s = add_spec(s, simple.specificity_with_parent(parent));
        }
        for (_, compound) in &self.rest {
            for simple in &compound.0 {
                s = add_spec(s, simple.specificity_with_parent(parent));
            }
        }
        s
    }
}

impl SimpleSelector {
    /// Specificity of this simple selector (a bare `&` contributes zero).
    pub fn specificity(&self) -> (u32, u32, u32) {
        match self {
            SimpleSelector::Universal(_) => (0, 0, 0),
            SimpleSelector::Type { .. } => (0, 0, 1),
            SimpleSelector::Id(_) => (1, 0, 0),
            SimpleSelector::Class(_) | SimpleSelector::Attribute(_) => (0, 1, 0),
            SimpleSelector::Nesting => (0, 0, 0),
            SimpleSelector::PseudoClass(p) => p.specificity(),
            SimpleSelector::PseudoElement(_) => (0, 0, 1),
        }
    }

    fn specificity_with_parent(&self, parent: (u32, u32, u32)) -> (u32, u32, u32) {
        if matches!(self, SimpleSelector::Nesting) {
            parent
        } else {
            self.specificity()
        }
    }
}

impl PseudoClass {
    fn specificity(&self) -> (u32, u32, u32) {
        self.specificity_with_parent((0, 0, 0))
    }

    fn specificity_with_parent(&self, parent: (u32, u32, u32)) -> (u32, u32, u32) {
        match self {
            PseudoClass::Where(_) => (0, 0, 0),
            PseudoClass::Not(list) | PseudoClass::Is(list) => {
                list.specificity_with_parent_spec(parent)
            }
            PseudoClass::Has(list) => list.specificity(),
            PseudoClass::NthChild { of: Some(list), .. } => {
                add_spec((0, 1, 0), list.specificity_with_parent_spec(parent))
            }
            _ => (0, 1, 0),
        }
    }
}

// ---------------------------------------------------------------------------
// Serialization
// ---------------------------------------------------------------------------

fn ns_prefix_to_css(ns: &NsPrefix) -> String {
    match ns {
        NsPrefix::Absent => String::new(),
        NsPrefix::Empty => "|".to_string(),
        NsPrefix::Any => "*|".to_string(),
        NsPrefix::Named(s) => format!("{}|", serialize_ident(s)),
    }
}

fn anb_to_css(a: i32, b: i32) -> String {
    if a == 0 {
        return b.to_string();
    }
    let mut s = String::new();
    if a == 1 {
        s.push('n');
    } else if a == -1 {
        s.push_str("-n");
    } else {
        s.push_str(&a.to_string());
        s.push('n');
    }
    if b > 0 {
        s.push('+');
        s.push_str(&b.to_string());
    } else if b < 0 {
        s.push_str(&b.to_string());
    }
    s
}

impl SelectorList {
    /// Serialize as a comma-separated selector list.
    pub fn to_css(&self) -> String {
        self.0
            .iter()
            .map(|s| s.to_css())
            .collect::<Vec<_>>()
            .join(", ")
    }
}

impl RelativeSelectorList {
    /// Serialize as a comma-separated list of relative selectors.
    pub fn to_css(&self) -> String {
        self.0
            .iter()
            .map(|s| s.to_css())
            .collect::<Vec<_>>()
            .join(", ")
    }
}

impl RelativeSelector {
    /// Serialize the optional leading combinator followed by the selector.
    pub fn to_css(&self) -> String {
        let leading = match self.leading_combinator {
            Some(Combinator::Child) => "> ",
            Some(Combinator::NextSibling) => "+ ",
            Some(Combinator::LaterSibling) => "~ ",
            Some(Combinator::Descendant) | None => "",
        };
        format!("{}{}", leading, self.selector.to_css())
    }
}

impl Selector {
    /// Serialize this complex selector.
    pub fn to_css(&self) -> String {
        let mut s = self.first.to_css();
        for (combinator, compound) in &self.rest {
            s.push_str(match combinator {
                Combinator::Descendant => " ",
                Combinator::Child => " > ",
                Combinator::NextSibling => " + ",
                Combinator::LaterSibling => " ~ ",
            });
            s.push_str(&compound.to_css());
        }
        s
    }
}

impl CompoundSelector {
    /// Serialize this compound selector.
    pub fn to_css(&self) -> String {
        self.0.iter().map(|s| s.to_css()).collect()
    }
}

impl SimpleSelector {
    fn to_css(&self) -> String {
        match self {
            SimpleSelector::Universal(ns) => format!("{}*", ns_prefix_to_css(ns)),
            SimpleSelector::Type { namespace, name } => {
                format!("{}{}", ns_prefix_to_css(namespace), serialize_ident(name))
            }
            SimpleSelector::Id(name) => format!("#{}", serialize_ident(name)),
            SimpleSelector::Class(name) => format!(".{}", serialize_ident(name)),
            SimpleSelector::Nesting => "&".to_string(),
            SimpleSelector::Attribute(a) => a.to_css(),
            SimpleSelector::PseudoClass(p) => format!(":{}", p.to_css()),
            SimpleSelector::PseudoElement(p) => format!("::{}", p.to_css()),
        }
    }
}

impl AttributeSelector {
    fn to_css(&self) -> String {
        let mut s = String::from("[");
        s.push_str(&ns_prefix_to_css(&self.namespace));
        s.push_str(&serialize_ident(&self.name));
        if let Some(op) = self.op {
            s.push_str(match op {
                AttrOp::Equals => "=",
                AttrOp::Includes => "~=",
                AttrOp::Dash => "|=",
                AttrOp::Prefix => "^=",
                AttrOp::Suffix => "$=",
                AttrOp::Substring => "*=",
            });
            s.push(' ');
            s.push_str(&serialize_string(self.value.as_deref().unwrap_or("")));
        }
        if let Some(flag) = self.case_sensitivity {
            s.push(' ');
            s.push(match flag {
                CaseFlag::Insensitive => 'i',
                CaseFlag::Sensitive => 's',
            });
        }
        s.push(']');
        s
    }
}

impl PseudoClass {
    fn to_css(&self) -> String {
        match self {
            PseudoClass::Root => "root".to_string(),
            PseudoClass::FirstChild => "first-child".to_string(),
            PseudoClass::LastChild => "last-child".to_string(),
            PseudoClass::OnlyChild => "only-child".to_string(),
            PseudoClass::FirstOfType => "first-of-type".to_string(),
            PseudoClass::LastOfType => "last-of-type".to_string(),
            PseudoClass::Empty => "empty".to_string(),
            PseudoClass::Hover => "hover".to_string(),
            PseudoClass::Focus => "focus".to_string(),
            PseudoClass::Active => "active".to_string(),
            PseudoClass::Visited => "visited".to_string(),
            PseudoClass::Link => "link".to_string(),
            PseudoClass::Enabled => "enabled".to_string(),
            PseudoClass::Disabled => "disabled".to_string(),
            PseudoClass::Checked => "checked".to_string(),
            PseudoClass::Not(l) => format!("not({})", l.to_css()),
            PseudoClass::Is(l) => format!("is({})", l.to_css()),
            PseudoClass::Where(l) => format!("where({})", l.to_css()),
            PseudoClass::Has(l) => format!("has({})", l.to_css()),
            PseudoClass::NthChild { a, b, of } => match of {
                Some(l) => format!("nth-child({} of {})", anb_to_css(*a, *b), l.to_css()),
                None => format!("nth-child({})", anb_to_css(*a, *b)),
            },
            PseudoClass::NthOfType { a, b } => format!("nth-of-type({})", anb_to_css(*a, *b)),
        }
    }
}

impl PseudoElement {
    fn to_css(self) -> &'static str {
        match self {
            PseudoElement::Before => "before",
            PseudoElement::After => "after",
            PseudoElement::Placeholder => "placeholder",
            PseudoElement::Selection => "selection",
            PseudoElement::Marker => "marker",
        }
    }
}

// ---------------------------------------------------------------------------
// Parsing
// ---------------------------------------------------------------------------

/// Maximum nesting depth of functional pseudo-class arguments such as
/// `:not()`, `:is()`, `:where()`, `:has()` and `:nth-child(… of …)`.
///
/// Selector parsing is recursive descent, so a hostile selector such as
/// `:not(:not(:not(…)))` nested a few hundred thousand times would overflow
/// the call stack (a crash, not a parse error). At the cap the selector is
/// rejected with a [`ParseError`] instead; the rule that owns it is dropped
/// with a recorded error, exactly like any other invalid selector. The AST
/// produced for accepted selectors is at most this deep, which also bounds
/// the recursion of [`Selector::specificity`] and the serializers.
///
/// The value is deliberately conservative: each nesting level costs about six
/// recursive frames with sizeable debug-build locals, so 256 levels is
/// already enough to overflow a default 2 MiB test thread (measured), while
/// real selectors nest a handful of levels. 64 keeps a wide safety margin.
pub const MAX_SELECTOR_NESTING_DEPTH: usize = 64;

pub(crate) struct SelectorParser<'a> {
    tokens: &'a [SpannedToken],
    pos: usize,
    /// Current functional-pseudo-class nesting depth, bounded by
    /// [`MAX_SELECTOR_NESTING_DEPTH`].
    depth: usize,
}

impl<'a> SelectorParser<'a> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos).map(|t| &t.token)
    }

    /// True when the current token can start a compound selector.
    fn at_compound_start(&self) -> bool {
        matches!(
            self.peek(),
            Some(Token::Ident(_))
                | Some(Token::Hash { .. })
                | Some(Token::LBracket)
                | Some(Token::Colon)
                | Some(Token::Delim('*'))
                | Some(Token::Delim('.'))
                | Some(Token::Delim('&'))
                | Some(Token::Delim('|'))
        )
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(Token::Whitespace)) {
            self.pos += 1;
        }
    }

    /// Enters one nested functional-pseudo-class argument.
    ///
    /// Returns an error once [`MAX_SELECTOR_NESTING_DEPTH`] is reached, so the
    /// parser never recurses deeper than the cap.
    fn enter_nesting(&mut self) -> Result<(), ParseError> {
        if self.depth >= MAX_SELECTOR_NESTING_DEPTH {
            return Err(self.err(format!(
                "selector nesting deeper than {MAX_SELECTOR_NESTING_DEPTH} levels"
            )));
        }
        self.depth += 1;
        Ok(())
    }

    fn leave_nesting(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }

    fn err(&self, message: impl Into<String>) -> ParseError {
        let pos = self
            .tokens
            .get(self.pos)
            .map(|t| t.start)
            .or_else(|| self.tokens.last().map(|t| t.end))
            .unwrap_or(0);
        ParseError::new(pos, message)
    }

    fn parse_list(&mut self) -> Result<SelectorList, ParseError> {
        let mut sels = vec![self.parse_complex()?];
        loop {
            self.skip_ws();
            match self.peek() {
                Some(Token::Comma) => {
                    self.pos += 1;
                    sels.push(self.parse_complex()?);
                }
                _ => break,
            }
        }
        Ok(SelectorList(sels))
    }

    fn parse_complex(&mut self) -> Result<Selector, ParseError> {
        self.skip_ws();
        let first = self.parse_compound()?;
        let mut rest: Vec<(Combinator, CompoundSelector)> = Vec::new();
        loop {
            let had_ws = matches!(self.peek(), Some(Token::Whitespace));
            self.skip_ws();
            let combinator = match self.peek() {
                Some(Token::Delim('>')) => {
                    self.pos += 1;
                    Combinator::Child
                }
                Some(Token::Delim('+')) => {
                    self.pos += 1;
                    Combinator::NextSibling
                }
                Some(Token::Delim('~')) => {
                    self.pos += 1;
                    Combinator::LaterSibling
                }
                _ if had_ws && self.at_compound_start() => Combinator::Descendant,
                _ => break,
            };
            self.skip_ws();
            let compound = self.parse_compound()?;
            rest.push((combinator, compound));
        }
        // A pseudo-element may only appear in the final compound selector.
        if !rest.is_empty() && first.0.iter().any(is_pseudo_element) {
            return Err(self.err("pseudo-element must be at the end of the selector"));
        }
        for (i, (_, c)) in rest.iter().enumerate() {
            if i + 1 < rest.len() && c.0.iter().any(is_pseudo_element) {
                return Err(self.err("pseudo-element must be at the end of the selector"));
            }
        }
        Ok(Selector { first, rest })
    }

    fn parse_compound(&mut self) -> Result<CompoundSelector, ParseError> {
        let mut simples: Vec<SimpleSelector> = Vec::new();
        let mut type_seen = false;
        while let Some(tok) = self.peek().cloned() {
            match tok {
                Token::Delim('*') | Token::Delim('|') | Token::Ident(_) => {
                    if type_seen {
                        return Err(self.err("type selector must be the first simple selector"));
                    }
                    let q = self.parse_qualified_name(true)?;
                    type_seen = true;
                    match q.name {
                        None => simples.push(SimpleSelector::Universal(q.namespace)),
                        Some(name) => simples.push(SimpleSelector::Type {
                            namespace: q.namespace,
                            name,
                        }),
                    }
                }
                Token::Hash { value, is_id } => {
                    self.pos += 1;
                    if !is_id {
                        return Err(self.err("hash token must be an id selector"));
                    }
                    simples.push(SimpleSelector::Id(value));
                }
                Token::Delim('.') => {
                    self.pos += 1;
                    match self.peek() {
                        Some(Token::Ident(name)) => {
                            let name = name.clone();
                            self.pos += 1;
                            simples.push(SimpleSelector::Class(name));
                        }
                        _ => return Err(self.err("expected class name after '.'")),
                    }
                }
                Token::Delim('&') => {
                    self.pos += 1;
                    simples.push(SimpleSelector::Nesting);
                }
                Token::LBracket => {
                    let attr = self.parse_attribute()?;
                    simples.push(SimpleSelector::Attribute(attr));
                }
                Token::Colon => {
                    let simple = self.parse_pseudo()?;
                    simples.push(simple);
                }
                _ => break,
            }
        }
        if simples.is_empty() {
            return Err(self.err("expected a selector"));
        }
        // A pseudo-element must be the last simple selector in its compound.
        for (i, s) in simples.iter().enumerate() {
            if is_pseudo_element(s) && i + 1 != simples.len() {
                return Err(self.err("pseudo-element must be the last simple selector"));
            }
        }
        Ok(CompoundSelector(simples))
    }

    /// Parse a possibly namespace-prefixed name: `*`, `ns|name`, `|name`,
    /// `*|name`, `name`. `None` name means the universal part `*`.
    fn parse_qualified_name(&mut self, allow_star: bool) -> Result<QualifiedName, ParseError> {
        let namespace;
        let mut name: Option<String> = None;
        match self.peek().cloned() {
            Some(Token::Delim('*')) => {
                self.pos += 1;
                if matches!(self.peek(), Some(Token::Delim('|'))) {
                    self.pos += 1;
                    namespace = NsPrefix::Any;
                    match self.peek().cloned() {
                        Some(Token::Delim('*')) if allow_star => self.pos += 1,
                        Some(Token::Ident(n)) => {
                            self.pos += 1;
                            name = Some(n);
                        }
                        _ => return Err(self.err("expected name after '*'|")),
                    }
                } else {
                    namespace = NsPrefix::Absent;
                }
            }
            Some(Token::Delim('|')) => {
                self.pos += 1;
                namespace = NsPrefix::Empty;
                match self.peek().cloned() {
                    Some(Token::Delim('*')) if allow_star => self.pos += 1,
                    Some(Token::Ident(n)) => {
                        self.pos += 1;
                        name = Some(n);
                    }
                    _ => return Err(self.err("expected name after '|'")),
                }
            }
            Some(Token::Ident(n)) => {
                self.pos += 1;
                if matches!(self.peek(), Some(Token::Delim('|'))) {
                    self.pos += 1;
                    namespace = NsPrefix::Named(n);
                    match self.peek().cloned() {
                        Some(Token::Delim('*')) if allow_star => self.pos += 1,
                        Some(Token::Ident(n2)) => {
                            self.pos += 1;
                            name = Some(n2);
                        }
                        _ => return Err(self.err("expected name after namespace prefix")),
                    }
                } else {
                    namespace = NsPrefix::Absent;
                    name = Some(n);
                }
            }
            _ => return Err(self.err("expected a type selector")),
        }
        Ok(QualifiedName { namespace, name })
    }

    fn parse_attribute(&mut self) -> Result<AttributeSelector, ParseError> {
        self.pos += 1; // consume `[`
        self.skip_ws();
        // `[a|=b]` must parse as attr `a` with `|=` operator, so try the
        // namespace-prefixed form first and fall back to a plain name.
        let save = self.pos;
        let (namespace, name) = match self.parse_qualified_name(false) {
            Ok(q) if q.name.is_some() => (q.namespace, q.name.unwrap()),
            _ => {
                self.pos = save;
                match self.peek().cloned() {
                    Some(Token::Ident(n)) => {
                        self.pos += 1;
                        (NsPrefix::Absent, n)
                    }
                    _ => return Err(self.err("expected attribute name")),
                }
            }
        };
        self.skip_ws();
        let op = match self.peek().cloned() {
            Some(Token::Delim('=')) => {
                self.pos += 1;
                Some(AttrOp::Equals)
            }
            Some(Token::Delim(c @ ('~' | '^' | '$' | '*' | '|'))) => {
                self.pos += 1;
                match self.peek() {
                    Some(Token::Delim('=')) => {
                        self.pos += 1;
                        Some(match c {
                            '~' => AttrOp::Includes,
                            '^' => AttrOp::Prefix,
                            '$' => AttrOp::Suffix,
                            '*' => AttrOp::Substring,
                            '|' => AttrOp::Dash,
                            _ => unreachable!(),
                        })
                    }
                    _ => return Err(self.err("expected '=' after attribute match operator")),
                }
            }
            _ => None,
        };
        let mut value = None;
        let mut case_sensitivity = None;
        if op.is_some() {
            self.skip_ws();
            value = Some(match self.peek().cloned() {
                Some(Token::String(s)) => s,
                Some(Token::Ident(s)) => s,
                _ => return Err(self.err("expected attribute value")),
            });
            self.pos += 1;
            self.skip_ws();
            if let Some(Token::Ident(flag)) = self.peek().cloned() {
                if flag.eq_ignore_ascii_case("i") {
                    case_sensitivity = Some(CaseFlag::Insensitive);
                } else if flag.eq_ignore_ascii_case("s") {
                    case_sensitivity = Some(CaseFlag::Sensitive);
                } else {
                    return Err(self.err("expected 'i' or 's' flag in attribute selector"));
                }
                self.pos += 1;
                self.skip_ws();
            }
        }
        match self.peek() {
            Some(Token::RBracket) => {
                self.pos += 1;
                Ok(AttributeSelector {
                    namespace,
                    name,
                    op,
                    value,
                    case_sensitivity,
                })
            }
            _ => Err(self.err("expected ']' to close attribute selector")),
        }
    }

    fn parse_pseudo(&mut self) -> Result<SimpleSelector, ParseError> {
        self.pos += 1; // consume `:`
        let double = matches!(self.peek(), Some(Token::Colon));
        if double {
            self.pos += 1;
        }
        match self.peek().cloned() {
            Some(Token::Ident(name)) => {
                self.pos += 1;
                let lower = name.to_ascii_lowercase();
                if double {
                    let elem = lookup_pseudo_element(&lower)
                        .ok_or_else(|| self.err(format!("unknown pseudo-element ::{}", lower)))?;
                    Ok(SimpleSelector::PseudoElement(elem))
                } else {
                    if let Some(elem) = lookup_pseudo_element(&lower) {
                        // Legacy `:before`-style pseudo-element.
                        return Ok(SimpleSelector::PseudoElement(elem));
                    }
                    let class = lookup_pseudo_class(&lower)
                        .ok_or_else(|| self.err(format!("unknown pseudo-class :{}", lower)))?;
                    Ok(SimpleSelector::PseudoClass(class))
                }
            }
            Some(Token::Function(fname)) => {
                self.pos += 1;
                if double {
                    return Err(self.err("functional pseudo-elements are not supported"));
                }
                let lower = fname.to_ascii_lowercase();
                let class = match lower.as_str() {
                    "not" => {
                        self.enter_nesting()?;
                        let list = self.parse_nested_list();
                        self.leave_nesting();
                        PseudoClass::Not(list?)
                    }
                    "is" => {
                        self.enter_nesting()?;
                        let list = self.parse_nested_list();
                        self.leave_nesting();
                        PseudoClass::Is(list?)
                    }
                    "where" => {
                        self.enter_nesting()?;
                        let list = self.parse_nested_list();
                        self.leave_nesting();
                        PseudoClass::Where(list?)
                    }
                    "has" => {
                        self.enter_nesting()?;
                        let list = self.parse_relative_nested_list();
                        self.leave_nesting();
                        PseudoClass::Has(list?)
                    }
                    "nth-child" => {
                        let (a, b) = self.parse_an_plus_b()?;
                        let save = self.pos;
                        self.skip_ws();
                        let of = match self.peek() {
                            Some(Token::Ident(n)) if n.eq_ignore_ascii_case("of") => {
                                self.pos += 1;
                                self.skip_ws();
                                self.enter_nesting()?;
                                let list = self.parse_list();
                                self.leave_nesting();
                                Some(list?)
                            }
                            _ => {
                                self.pos = save;
                                None
                            }
                        };
                        self.expect_rparen()?;
                        PseudoClass::NthChild { a, b, of }
                    }
                    "nth-of-type" => {
                        let (a, b) = self.parse_an_plus_b()?;
                        self.expect_rparen()?;
                        PseudoClass::NthOfType { a, b }
                    }
                    other => {
                        return Err(
                            self.err(format!("unknown functional pseudo-class :{}()", other))
                        )
                    }
                };
                Ok(SimpleSelector::PseudoClass(class))
            }
            _ => Err(self.err("expected pseudo-class or pseudo-element name")),
        }
    }

    fn expect_rparen(&mut self) -> Result<(), ParseError> {
        self.skip_ws();
        match self.peek() {
            Some(Token::RParen) => {
                self.pos += 1;
                Ok(())
            }
            _ => Err(self.err("expected ')'")),
        }
    }

    /// Parse a selector list up to the matching `)`, consuming it.
    fn parse_nested_list(&mut self) -> Result<SelectorList, ParseError> {
        let list = self.parse_list()?;
        self.expect_rparen()?;
        Ok(list)
    }

    /// Parse the relative-selector list of `:has()`, consuming the closing
    /// `)`. Each item may start with a `>`, `+` or `~` combinator that is
    /// relative to the element carrying `:has()`.
    fn parse_relative_nested_list(&mut self) -> Result<RelativeSelectorList, ParseError> {
        let mut items = Vec::new();
        loop {
            self.skip_ws();
            let leading_combinator = match self.peek() {
                Some(Token::Delim('>')) => {
                    self.pos += 1;
                    Some(Combinator::Child)
                }
                Some(Token::Delim('+')) => {
                    self.pos += 1;
                    Some(Combinator::NextSibling)
                }
                Some(Token::Delim('~')) => {
                    self.pos += 1;
                    Some(Combinator::LaterSibling)
                }
                _ => None,
            };
            self.skip_ws();
            let selector = self.parse_complex()?;
            items.push(RelativeSelector {
                leading_combinator,
                selector,
            });
            self.skip_ws();
            if matches!(self.peek(), Some(Token::Comma)) {
                self.pos += 1;
                continue;
            }
            break;
        }
        if items.is_empty() {
            return Err(self.err("empty :has() argument"));
        }
        self.expect_rparen()?;
        Ok(RelativeSelectorList(items))
    }

    /// Parse the `<an+b>` microsyntax.
    fn parse_an_plus_b(&mut self) -> Result<(i32, i32), ParseError> {
        self.skip_ws();
        let tok = self
            .peek()
            .cloned()
            .ok_or_else(|| self.err("expected An+B expression"))?;
        match tok {
            Token::Ident(name) => {
                self.pos += 1;
                let lower = name.to_ascii_lowercase();
                match lower.as_str() {
                    "odd" => return Ok((2, 1)),
                    "even" => return Ok((2, 0)),
                    _ => {}
                }
                let (sign, rest) = match lower.strip_prefix('-') {
                    Some(r) => (-1, r),
                    None => (1, lower.as_str()),
                };
                if rest == "n" {
                    let b = self.parse_nth_b()?;
                    Ok((sign, b))
                } else if let Some(b) = parse_n_suffix(rest) {
                    Ok((sign, b))
                } else {
                    Err(self.err(format!("invalid An+B expression {:?}", name)))
                }
            }
            Token::Dimension {
                value,
                integer: true,
                unit,
                ..
            } => {
                self.pos += 1;
                let a = value as i32;
                let lower = unit.to_ascii_lowercase();
                if lower == "n" {
                    let b = self.parse_nth_b()?;
                    Ok((a, b))
                } else if let Some(b) = parse_n_suffix(&lower) {
                    Ok((a, b))
                } else {
                    Err(self.err(format!("invalid An+B dimension unit {:?}", unit)))
                }
            }
            Token::Number {
                value,
                integer: true,
                ..
            } => {
                self.pos += 1;
                Ok((0, value as i32))
            }
            Token::Delim('+') => {
                self.pos += 1;
                self.skip_ws();
                match self.peek().cloned() {
                    Some(Token::Ident(n)) if n.eq_ignore_ascii_case("n") => {
                        self.pos += 1;
                        let b = self.parse_nth_b()?;
                        Ok((1, b))
                    }
                    _ => Err(self.err("invalid An+B expression after '+'")),
                }
            }
            _ => Err(self.err("invalid An+B expression")),
        }
    }

    /// Parse the optional signed `b` part of `<an+b>`.
    ///
    /// Returns `0` without consuming input when the `b` part is absent.
    fn parse_nth_b(&mut self) -> Result<i32, ParseError> {
        let save = self.pos;
        self.skip_ws();
        match self.peek().cloned() {
            Some(Token::Number {
                value,
                integer: true,
                repr,
                ..
            }) => {
                if repr.starts_with('+') || repr.starts_with('-') {
                    self.pos += 1;
                    Ok(value as i32)
                } else {
                    self.pos = save;
                    Ok(0)
                }
            }
            Some(Token::Delim('+')) => {
                self.pos += 1;
                self.skip_ws();
                match self.peek().cloned() {
                    Some(Token::Number {
                        value,
                        integer: true,
                        repr,
                        ..
                    }) if !repr.starts_with('+') && !repr.starts_with('-') => {
                        self.pos += 1;
                        Ok(value as i32)
                    }
                    _ => {
                        self.pos = save;
                        Ok(0)
                    }
                }
            }
            Some(Token::Delim('-')) => {
                self.pos += 1;
                self.skip_ws();
                match self.peek().cloned() {
                    Some(Token::Number {
                        value,
                        integer: true,
                        repr,
                        ..
                    }) if !repr.starts_with('+') && !repr.starts_with('-') => {
                        self.pos += 1;
                        Ok(-(value as i32))
                    }
                    _ => {
                        self.pos = save;
                        Ok(0)
                    }
                }
            }
            _ => {
                self.pos = save;
                Ok(0)
            }
        }
    }
}

struct QualifiedName {
    namespace: NsPrefix,
    name: Option<String>,
}

fn is_pseudo_element(s: &SimpleSelector) -> bool {
    matches!(s, SimpleSelector::PseudoElement(_))
}

/// Parse `n+3` / `n-3` suffixes (lower-cased) → `Some(b)`.
fn parse_n_suffix(rest: &str) -> Option<i32> {
    let r = rest.strip_prefix('n')?;
    let (sign, digits) = match r.chars().next()? {
        '+' => (1, &r[1..]),
        '-' => (-1, &r[1..]),
        _ => return None,
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse::<i32>().ok().map(|d| sign * d)
}

fn lookup_pseudo_element(name: &str) -> Option<PseudoElement> {
    match name {
        "before" => Some(PseudoElement::Before),
        "after" => Some(PseudoElement::After),
        "placeholder" => Some(PseudoElement::Placeholder),
        "selection" => Some(PseudoElement::Selection),
        "marker" => Some(PseudoElement::Marker),
        _ => None,
    }
}

fn lookup_pseudo_class(name: &str) -> Option<PseudoClass> {
    match name {
        "root" => Some(PseudoClass::Root),
        "first-child" => Some(PseudoClass::FirstChild),
        "last-child" => Some(PseudoClass::LastChild),
        "only-child" => Some(PseudoClass::OnlyChild),
        "first-of-type" => Some(PseudoClass::FirstOfType),
        "last-of-type" => Some(PseudoClass::LastOfType),
        "empty" => Some(PseudoClass::Empty),
        "hover" => Some(PseudoClass::Hover),
        "focus" => Some(PseudoClass::Focus),
        "active" => Some(PseudoClass::Active),
        "visited" => Some(PseudoClass::Visited),
        "link" => Some(PseudoClass::Link),
        "enabled" => Some(PseudoClass::Enabled),
        "disabled" => Some(PseudoClass::Disabled),
        "checked" => Some(PseudoClass::Checked),
        _ => None,
    }
}

/// Parse a selector list from raw source text.
///
/// Returns the parsed list or all errors encountered (tokenizer errors
/// included).
pub fn parse_selectors(input: &str) -> Result<SelectorList, Vec<ParseError>> {
    let r = crate::tokenizer::Tokenizer::tokenize(input);
    let mut errors = r.errors;
    let mut p = SelectorParser {
        tokens: &r.tokens,
        pos: 0,
        depth: 0,
    };
    match p.parse_list() {
        Ok(list) => {
            p.skip_ws();
            if p.pos < r.tokens.len() {
                errors.push(p.err("unexpected token after selector"));
            }
            if errors.is_empty() {
                Ok(list)
            } else {
                Err(errors)
            }
        }
        Err(e) => {
            errors.push(e);
            Err(errors)
        }
    }
}

/// Parse a selector list from a slice of tokens (used by the stylesheet
/// parser for rule preludes).
pub(crate) fn parse_selector_list_from_tokens(
    tokens: &[SpannedToken],
) -> Result<SelectorList, ParseError> {
    let mut p = SelectorParser {
        tokens,
        pos: 0,
        depth: 0,
    };
    let list = p.parse_list()?;
    p.skip_ws();
    if p.pos < tokens.len() {
        return Err(p.err("unexpected token in selector"));
    }
    Ok(list)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sel(css: &str) -> SelectorList {
        parse_selectors(css).expect("selector should parse")
    }

    fn sel_err(css: &str) {
        assert!(
            parse_selectors(css).is_err(),
            "expected parse failure: {}",
            css
        );
    }

    #[test]
    fn simple_compound() {
        let l = sel("a.b#c");
        assert_eq!(l.0.len(), 1);
        assert_eq!(
            l.0[0].first.0,
            vec![
                SimpleSelector::Type {
                    namespace: NsPrefix::Absent,
                    name: "a".into()
                },
                SimpleSelector::Class("b".into()),
                SimpleSelector::Id("c".into()),
            ]
        );
    }

    #[test]
    fn universal_and_namespaces() {
        assert_eq!(
            sel("*").0[0].first.0,
            vec![SimpleSelector::Universal(NsPrefix::Absent)]
        );
        assert_eq!(
            sel("svg|circle").0[0].first.0,
            vec![SimpleSelector::Type {
                namespace: NsPrefix::Named("svg".into()),
                name: "circle".into()
            }]
        );
        assert_eq!(
            sel("*|a").0[0].first.0,
            vec![SimpleSelector::Type {
                namespace: NsPrefix::Any,
                name: "a".into()
            }]
        );
        assert_eq!(
            sel("|a").0[0].first.0,
            vec![SimpleSelector::Type {
                namespace: NsPrefix::Empty,
                name: "a".into()
            }]
        );
    }

    #[test]
    fn attribute_selectors() {
        let l = sel("[href^=\"http\" i], [data-x~=y], [lang|=en], [a$=v], [a*=v], [a]");
        assert_eq!(l.0.len(), 6);
        assert_eq!(
            l.0[0].first.0[0],
            SimpleSelector::Attribute(AttributeSelector {
                namespace: NsPrefix::Absent,
                name: "href".into(),
                op: Some(AttrOp::Prefix),
                value: Some("http".into()),
                case_sensitivity: Some(CaseFlag::Insensitive),
            })
        );
        assert_eq!(
            l.0[1].first.0[0],
            SimpleSelector::Attribute(AttributeSelector {
                namespace: NsPrefix::Absent,
                name: "data-x".into(),
                op: Some(AttrOp::Includes),
                value: Some("y".into()),
                case_sensitivity: None,
            })
        );
        assert_eq!(
            l.0[2].first.0[0],
            SimpleSelector::Attribute(AttributeSelector {
                namespace: NsPrefix::Absent,
                name: "lang".into(),
                op: Some(AttrOp::Dash),
                value: Some("en".into()),
                case_sensitivity: None,
            })
        );
        // Presence form has no operator or value.
        assert_eq!(
            l.0[5].first.0[0],
            SimpleSelector::Attribute(AttributeSelector {
                namespace: NsPrefix::Absent,
                name: "a".into(),
                op: None,
                value: None,
                case_sensitivity: None,
            })
        );
    }

    #[test]
    fn combinators() {
        let l = sel("div > p + span ~ i em");
        assert_eq!(
            l.0[0].rest.iter().map(|(c, _)| *c).collect::<Vec<_>>(),
            vec![
                Combinator::Child,
                Combinator::NextSibling,
                Combinator::LaterSibling,
                Combinator::Descendant,
            ]
        );
    }

    #[test]
    fn pseudo_classes_and_elements() {
        let l = sel("a:hover:first-child");
        assert_eq!(l.0[0].first.0.len(), 3);
        let l = sel("li:nth-child(2n+1)");
        assert_eq!(
            l.0[0].first.0[1],
            SimpleSelector::PseudoClass(PseudoClass::NthChild {
                a: 2,
                b: 1,
                of: None
            })
        );
        let l = sel("li:nth-child(odd of .item)");
        assert_eq!(
            l.0[0].first.0[1],
            SimpleSelector::PseudoClass(PseudoClass::NthChild {
                a: 2,
                b: 1,
                of: Some(sel(".item"))
            })
        );
        // `2n-3` tokenizes as dimension unit `n-3` (spec tokenization quirk).
        let l = sel(":nth-child(2n-3)");
        assert_eq!(
            l.0[0].first.0[0],
            SimpleSelector::PseudoClass(PseudoClass::NthChild {
                a: 2,
                b: -3,
                of: None
            })
        );
        let l = sel("p:nth-of-type(3)");
        assert_eq!(
            l.0[0].first.0[1],
            SimpleSelector::PseudoClass(PseudoClass::NthOfType { a: 0, b: 3 })
        );
        let l = sel("div:not(.a, #b)");
        assert_eq!(
            l.0[0].first.0[1],
            SimpleSelector::PseudoClass(PseudoClass::Not(sel(".a, #b")))
        );
    }

    #[test]
    fn legacy_pseudo_elements_normalized() {
        let l = sel("p:before");
        assert_eq!(
            l.0[0].first.0[1],
            SimpleSelector::PseudoElement(PseudoElement::Before)
        );
        assert_eq!(l.to_css(), "p::before");
    }

    #[test]
    fn unknown_selector_is_an_error() {
        sel_err("a:hoverx");
        sel_err("::part(x)");
        sel_err("a:nth-last-child(2)");
        sel_err("");
        sel_err("a > > b");
    }

    #[test]
    fn specificity_basics() {
        assert_eq!(sel("#a .b c").0[0].specificity(), (1, 1, 1));
        assert_eq!(sel("*").0[0].specificity(), (0, 0, 0));
        assert_eq!(sel("a::before").0[0].specificity(), (0, 0, 2));
        assert_eq!(sel("[href] .x").0[0].specificity(), (0, 2, 0));
    }

    #[test]
    fn specificity_pseudo_semantics() {
        assert_eq!(sel(":where(#a)").0[0].specificity(), (0, 0, 0));
        assert_eq!(sel(":is(#a, .b)").0[0].specificity(), (1, 0, 0));
        assert_eq!(sel(":not(#a)").0[0].specificity(), (1, 0, 0));
        assert_eq!(sel(":nth-child(2n of #a .b)").0[0].specificity(), (1, 2, 0));
    }

    #[test]
    fn specificity_ordering() {
        let id = sel("#a").0[0].specificity();
        let class = sel(".b").0[0].specificity();
        let ty = sel("c").0[0].specificity();
        assert!(id > class);
        assert!(class > ty);
    }

    #[test]
    fn serialization_round_trip_simple() {
        assert_eq!(sel("div>p").to_css(), "div > p");
        assert_eq!(sel("a , b").to_css(), "a, b");
        assert_eq!(sel(":root").to_css(), ":root");
        assert_eq!(sel(":nth-child(2n+1)").to_css(), ":nth-child(2n+1)");
        assert_eq!(sel(":nth-child(2n-3)").to_css(), ":nth-child(2n-3)");
    }

    // ---- nesting selector (`&`) -----------------------------------------

    #[test]
    fn nesting_selector_parses_in_all_forms() {
        assert_eq!(sel("&").0[0].first.0, vec![SimpleSelector::Nesting]);
        assert_eq!(
            sel("&.active").0[0].first.0,
            vec![
                SimpleSelector::Nesting,
                SimpleSelector::Class("active".into())
            ]
        );
        assert_eq!(
            sel("& .child").0[0].rest,
            vec![(Combinator::Descendant, sel(".child").0[0].first.clone())]
        );
        assert_eq!(
            sel(".parent &").0[0].rest,
            vec![(Combinator::Descendant, sel("&").0[0].first.clone())]
        );
    }

    #[test]
    fn nesting_selector_serialization_fixed_point() {
        for src in ["&", "&.active", "& .child", ".parent &", "& > a, & + b"] {
            let first = sel(src);
            let rendered = first.to_css();
            assert_eq!(sel(&rendered), first, "AST changed for {:?}", src);
            assert_eq!(sel(&rendered).to_css(), rendered);
        }
    }

    #[test]
    fn nesting_specificity_uses_parent() {
        let parent = sel(".parent");
        assert_eq!(sel("&").specificity_with_parent(&parent), (0, 1, 0));
        assert_eq!(sel("& .child").specificity_with_parent(&parent), (0, 2, 0));
        let id_parent = sel("#root");
        assert_eq!(sel("& > a").specificity_with_parent(&id_parent), (1, 0, 1));
        assert_eq!(sel("& &").specificity_with_parent(&parent), (0, 2, 0));
        // A bare `&` has no known parent and contributes nothing.
        assert_eq!(sel("&").specificity(), (0, 0, 0));
    }

    // ---- `:has()` -------------------------------------------------------

    #[test]
    fn has_parses_relative_selector_list() {
        let list = match &sel(":has(> .child, .desc)").0[0].first.0[0] {
            SimpleSelector::PseudoClass(PseudoClass::Has(list)) => list.clone(),
            other => panic!("expected :has, got {:?}", other),
        };
        assert_eq!(list.0.len(), 2);
        assert_eq!(list.0[0].leading_combinator, Some(Combinator::Child));
        assert_eq!(list.0[1].leading_combinator, None);
        assert_eq!(list.0[0].to_css(), "> .child");
        assert_eq!(list.0[1].to_css(), ".desc");
    }

    #[test]
    fn has_all_leading_combinators() {
        let list = match &sel(":has(> a, + b, ~ c, d)").0[0].first.0[0] {
            SimpleSelector::PseudoClass(PseudoClass::Has(list)) => list.clone(),
            other => panic!("expected :has, got {:?}", other),
        };
        let leading: Vec<_> = list.0.iter().map(|r| r.leading_combinator).collect();
        assert_eq!(
            leading,
            vec![
                Some(Combinator::Child),
                Some(Combinator::NextSibling),
                Some(Combinator::LaterSibling),
                None,
            ]
        );
    }

    #[test]
    fn has_serialization_fixed_point() {
        for src in [
            ":has(.child)",
            ":has(> .child)",
            ":has(> .a, + .b, ~ .c, .d)",
            "a:has(> img) .b",
            ":has(.a > .b + .c)",
            ":has(& > .x)",
        ] {
            let first = sel(src);
            let rendered = first.to_css();
            assert_eq!(sel(&rendered), first, "AST changed for {:?}", src);
            assert_eq!(sel(&rendered).to_css(), rendered);
        }
    }

    #[test]
    fn has_specificity_is_most_specific_argument() {
        assert_eq!(sel(":has(.a)").0[0].specificity(), (0, 1, 0));
        assert_eq!(sel(":has(> #id, .a)").0[0].specificity(), (1, 0, 0));
        assert_eq!(sel("a:has(.b)").0[0].specificity(), (0, 1, 1));
        // A leading combinator adds no specificity.
        assert_eq!(sel(":has(> .a)").0[0].specificity(), (0, 1, 0));
        assert_eq!(
            sel(":has(> .a)").0[0].specificity(),
            sel(":has(.a)").0[0].specificity()
        );
    }

    #[test]
    fn malformed_has_is_rejected() {
        for src in [":has()", ":has(>)", ":has(> )", ":has(.a,)", ":has(> > .a)"] {
            sel_err(src);
        }
    }
}
