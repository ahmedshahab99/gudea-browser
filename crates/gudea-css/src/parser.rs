//! Stylesheet / rule / declaration parser with per-spec error recovery.
//!
//! The parser consumes the token stream produced by [`crate::tokenizer`] and
//! builds the [`crate::stylesheet`] AST. Error handling follows the CSS
//! error-recovery model: an invalid declaration is dropped and recorded as a
//! [`ParseError`]; a rule whose selector prelude does not parse is dropped
//! and recorded as an error; parsing then continues after the next `;` or
//! block boundary. Nothing invalid is ever silently accepted.
//!
//! # Coverage and status
//!
//! - Stylesheet rule lists; CDO/CDC skipped at top level —
//!   **Implemented and tested**.
//! - Qualified rules (selector prelude + declaration block) —
//!   **Implemented and tested**.
//! - At-rules with prelude and optional block; `@media` / `@supports` /
//!   `@container` / `@layer` blocks stored as nested rule lists; `@import` /
//!   `@charset` / `@namespace` stored with raw preludes —
//!   **Implemented and tested**.
//! - CSS Nesting: at-rules and style rules inside a declaration block are
//!   kept as structured [`crate::stylesheet::NestedRule`]s instead of being
//!   dropped — **Implemented and tested**.
//! - `@media` preludes parsed into [`crate::media::MediaQueryList`],
//!   `@supports` preludes into [`crate::supports::SupportsCondition`],
//!   `@layer` preludes into [`crate::layer::LayerPrelude`] and `@container`
//!   preludes into [`crate::container::ContainerCondition`], with recorded
//!   errors and recovery on malformed preludes — **Implemented and tested**.
//! - Declaration values starting with a math function parsed into
//!   [`crate::math::MathExpr`] (additive; raw value still serialized) —
//!   **Implemented and tested**.
//! - `@property` descriptor bodies parsed into
//!   [`crate::property::PropertyRule`] (additive; raw block still
//!   serialized; malformed rules record an error and stay unregistered) —
//!   **Implemented and tested**.
//! - Declaration parsing with `!important` detection; invalid declarations
//!   dropped and recorded as errors — **Implemented and tested**.
//! - Custom properties (`--x: ...`) preserved verbatim with their raw
//!   value — **Implemented and tested**.
//! - Declarations whose value contains a bad-string or bad-url token are
//!   invalid and dropped (per CSS Syntax §5.4.3) — **Implemented and tested**.
//! - Unterminated block at EOF: complete declarations are kept and an error
//!   is recorded — **Implemented and tested**.
//! - Verbatim raw-text preservation of declaration values, at-rule
//!   preludes and non-rule-list at-rule blocks (e.g. `@font-face`) —
//!   **Implemented and tested**.
//! - Nested style rules and at-rules inside declaration blocks are parsed
//!   into a structured nested-rule list — **Implemented and tested**.
//!
//! NOT in this milestone (documented, not faked):
//! - Selector matching, cascade, computed values, inheritance — **Planned**.
//! - Media/supports/container condition evaluation and cascade layer
//!   priority (prelude ASTs and layer order are parsed here, not evaluated)
//!   — **Planned**.
//! - `@scope` — **Planned**.
//! - `@keyframes` / animation semantics (`@keyframes` bodies are stored as
//!   raw at-rule blocks only) — **Planned**.
//! - Property value semantics of any kind (flex/grid/…) — values are
//!   **Parsed as declarations only**.

use crate::container::parse_container_condition;
use crate::error::ParseError;
use crate::layer::parse_layer_prelude;
use crate::math::parse_math_expr_from_tokens;
use crate::media::parse_media_query_list;
use crate::selector::parse_selector_list_from_tokens;
use crate::stylesheet::{
    AtRule, AtRuleBlock, Declaration, NestedRule, QualifiedRule, Rule, Stylesheet,
};
use crate::supports::parse_supports_condition;
use crate::token::{SpannedToken, Token};
use crate::tokenizer::Tokenizer;

/// The result of parsing a stylesheet.
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedStylesheet {
    /// The parsed stylesheet (valid rules only).
    pub stylesheet: Stylesheet,
    /// Every error encountered (tokenizer + parser), with byte positions.
    pub errors: Vec<ParseError>,
}

/// Maximum nesting depth of rule lists and style blocks the parser descends
/// into: `@media`-in-`@media`, `@supports`-in-`@supports`, `@layer` blocks,
/// nested style rules (CSS Nesting) and any combination of those.
///
/// The stylesheet parser is a recursive-descent parser: without a limit a
/// hostile stylesheet such as `@media x {` repeated a few hundred thousand
/// times would overflow the call stack — a process crash, not a parse error.
/// At the cap the offending block is skipped with a recorded [`ParseError`]
/// and parsing continues *after* it, so error recovery still keeps the rest
/// of the stylesheet. Legitimate stylesheets nest at most a handful of
/// levels, so the cap is far above real-world use.
///
/// The value is measured, not guessed: the parser recurses once per nesting
/// level at roughly 5–8 KiB of stack per frame on x86_64 debug builds, which
/// differs between targets and optimisation levels. Measured directly (see
/// `tests/fuzz_props.rs`, which spawns the parser on an explicitly sized
/// stack):
///
/// | stack   | depth 32 | depth 48 |
/// | ------- | -------- | -------- |
/// | 256 KiB | ok       | overflow |
/// | 384 KiB | ok       | ok       |
/// | 512 KiB | ok       | ok       |
///
/// So 32 is safe with 2–3x margin even on a deliberately small thread stack,
/// while 128 overflowed a 512 KiB stack and crashed the Linux CI runner.
/// Real stylesheets nest a handful of levels deep (the deepest common case is
/// `@media` > `@supports` > rule > nested rule), so this is far above
/// real-world use while guaranteeing error recovery instead of a crash.
pub const MAX_RULE_NESTING_DEPTH: usize = 32;

/// Parse a complete stylesheet from CSS source text.
pub fn parse_stylesheet(input: &str) -> ParsedStylesheet {
    let mut p = Parser::new(input);
    let stylesheet = Stylesheet {
        rules: p.parse_rule_list(true),
    };
    ParsedStylesheet {
        stylesheet,
        errors: p.errors,
    }
}

struct Parser<'a> {
    input: &'a str,
    tokens: Vec<SpannedToken>,
    pos: usize,
    errors: Vec<ParseError>,
    /// Current rule/block nesting depth, bounded by [`MAX_RULE_NESTING_DEPTH`].
    depth: usize,
}

/// The kind of token that closes an opened block, used by the iterative
/// [`Parser::consume_block_range`] scan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Closing {
    Brace,
    Bracket,
    Paren,
}

/// If `token` opens a block, the kind of token that closes it.
fn opens_block(token: &Token) -> Option<Closing> {
    match token {
        Token::LBrace => Some(Closing::Brace),
        Token::LBracket => Some(Closing::Bracket),
        Token::LParen | Token::Function(_) => Some(Closing::Paren),
        _ => None,
    }
}

/// If `token` closes a block, its kind.
fn closes_block(token: &Token) -> Option<Closing> {
    match token {
        Token::RBrace => Some(Closing::Brace),
        Token::RBracket => Some(Closing::Bracket),
        Token::RParen => Some(Closing::Paren),
        _ => None,
    }
}

impl<'a> Parser<'a> {
    fn new(input: &'a str) -> Self {
        let r = Tokenizer::tokenize(input);
        Parser {
            input,
            tokens: r.tokens,
            pos: 0,
            errors: r.errors,
            depth: 0,
        }
    }

    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos).map(|t| &t.token)
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(Token::Whitespace)) {
            self.pos += 1;
        }
    }

    fn err(&mut self, position: usize, message: impl Into<String>) {
        self.errors.push(ParseError::new(position, message));
    }

    fn err_here(&mut self, message: impl Into<String>) {
        let pos = self
            .tokens
            .get(self.pos)
            .map(|t| t.start)
            .or_else(|| self.tokens.last().map(|t| t.end))
            .unwrap_or(0);
        self.err(pos, message);
    }

    // ---- rule lists --------------------------------------------------

    fn parse_rule_list(&mut self, top_level: bool) -> Vec<Rule> {
        let mut rules = Vec::new();
        loop {
            self.skip_ws();
            match self.peek() {
                None => break,
                Some(Token::Semicolon) => {
                    self.pos += 1;
                }
                Some(Token::Cdo) | Some(Token::Cdc) if top_level => {
                    self.pos += 1;
                }
                Some(Token::RBrace) if !top_level => {
                    self.pos += 1;
                    break;
                }
                Some(Token::AtKeyword(_)) => {
                    if let Some(at) = self.parse_at_rule() {
                        rules.push(Rule::At(Box::new(at)));
                    }
                }
                _ => {
                    if let Some(q) = self.parse_qualified_rule(!top_level) {
                        rules.push(Rule::Qualified(q));
                    }
                }
            }
        }
        rules
    }

    fn parse_qualified_rule(&mut self, nested: bool) -> Option<QualifiedRule> {
        // Prelude: component values until `{` (or `}` / EOF in nested context).
        let prelude_start = self.pos;
        loop {
            match self.peek() {
                None => {
                    self.err_here("unexpected EOF while parsing a qualified rule");
                    return None;
                }
                Some(Token::LBrace) => break,
                Some(Token::RBrace) if nested => {
                    self.err_here("unexpected '}' in qualified rule prelude");
                    return None;
                }
                Some(_) => self.skip_one_component_value(),
            }
        }
        let prelude_tokens: Vec<SpannedToken> = self.tokens[prelude_start..self.pos].to_vec();
        // Consume the declaration block (balanced).
        let (open, close) = self.consume_block_range();
        let selector_list = match parse_selector_list_from_tokens(&prelude_tokens) {
            Ok(sl) => sl,
            Err(e) => {
                self.errors.push(e);
                return None;
            }
        };
        let interior_end = close.unwrap_or(self.tokens.len());
        let (declarations, nested_rules) = self.parse_style_block(open + 1, interior_end);
        Some(QualifiedRule {
            selector_list,
            declarations,
            nested_rules,
        })
    }

    fn parse_at_rule(&mut self) -> Option<AtRule> {
        // `@name`
        let name = match self.peek() {
            Some(Token::AtKeyword(n)) => n.clone(),
            _ => return None,
        };
        self.pos += 1;
        let prelude_start = self.pos;
        let prelude_end;
        let mut block = AtRuleBlock::None;
        // Byte offset of the `{` opening a raw block in the source, used to
        // anchor `@property` descriptor-work errors (their positions are
        // relative to the raw block text, which starts at that `{`).
        let mut block_start_byte = 0usize;
        loop {
            match self.peek() {
                None => {
                    self.err_here("unexpected EOF while parsing an at-rule");
                    prelude_end = self.pos;
                    break;
                }
                Some(Token::Semicolon) => {
                    prelude_end = self.pos;
                    self.pos += 1;
                    break;
                }
                Some(Token::LBrace) => {
                    prelude_end = self.pos;
                    let lower = name.to_ascii_lowercase();
                    if matches!(lower.as_str(), "media" | "supports" | "container" | "layer") {
                        if self.depth >= MAX_RULE_NESTING_DEPTH {
                            // Depth cap: skip the block iteratively instead of
                            // recursing (see `MAX_RULE_NESTING_DEPTH`). The
                            // at-rule itself is kept with an empty rule list so
                            // serialization still round-trips.
                            self.err_here(format!(
                                "at-rule block nesting deeper than {MAX_RULE_NESTING_DEPTH} levels; block skipped"
                            ));
                            let _ = self.consume_block_range();
                            block = AtRuleBlock::Rules(Vec::new());
                        } else {
                            self.pos += 1; // consume `{`
                            self.depth += 1;
                            let rules = self.parse_rule_list(false);
                            self.depth -= 1;
                            block = AtRuleBlock::Rules(rules);
                        }
                    } else {
                        let (open, close) = self.consume_block_range();
                        block_start_byte = self.tokens.get(open).map(|t| t.start).unwrap_or(0);
                        let end = close.map(|c| c + 1).unwrap_or(self.tokens.len());
                        block = AtRuleBlock::Raw(self.raw_slice(open, end));
                    }
                    break;
                }
                Some(_) => self.skip_one_component_value(),
            }
        }
        let prelude = self.raw_text(prelude_start, prelude_end);
        // Parse `@media` preludes into a structured AST. The raw prelude is
        // still retained above for exact serialization. A malformed prelude
        // is recorded as an error and yields `media: None`, which the engine
        // treats as "does not match" (error recovery: keep the rest of the
        // stylesheet).
        let media = if name.eq_ignore_ascii_case("media") {
            match parse_media_query_list(&self.tokens[prelude_start..prelude_end]) {
                Ok(list) => Some(list),
                Err(e) => {
                    self.err(e.position, format!("invalid @media prelude: {}", e.message));
                    None
                }
            }
        } else {
            None
        };
        // Parse `@supports` preludes into a structured condition AST. As with
        // `@media`, the raw prelude above is used for serialization and a
        // malformed prelude records an error without dropping the rule.
        let supports = if name.eq_ignore_ascii_case("supports") {
            match parse_supports_condition(&self.tokens[prelude_start..prelude_end]) {
                Ok(cond) => Some(cond),
                Err(e) => {
                    self.err(
                        e.position,
                        format!("invalid @supports prelude: {}", e.message),
                    );
                    None
                }
            }
        } else {
            None
        };
        // `@layer` preludes are parsed differently for the statement form
        // (`@layer a, b;`) and the block form (`@layer theme { … }`). The
        // block kind was determined above, so pass it through here.
        let layer = if name.eq_ignore_ascii_case("layer") {
            let is_statement = matches!(block, AtRuleBlock::None);
            match parse_layer_prelude(&self.tokens[prelude_start..prelude_end], is_statement) {
                Ok(prelude) => Some(prelude),
                Err(e) => {
                    self.err(e.position, format!("invalid @layer prelude: {}", e.message));
                    None
                }
            }
        } else {
            None
        };
        // `@container` preludes are parsed into a structured condition AST;
        // the raw prelude above is still used for exact serialization.
        let container = if name.eq_ignore_ascii_case("container") {
            match parse_container_condition(&self.tokens[prelude_start..prelude_end]) {
                Ok(condition) => Some(condition),
                Err(e) => {
                    self.err(
                        e.position,
                        format!("invalid @container prelude: {}", e.message),
                    );
                    None
                }
            }
        } else {
            None
        };
        // `@page` bodies are descriptor lists (not rule lists), so they are
        // retained as raw text for serialization. Parse the size/margin
        // descriptors into additive structured data on top of that raw text.
        let page = if name.eq_ignore_ascii_case("page") {
            match &block {
                AtRuleBlock::Raw(text) => crate::page::parse_page_rule(&prelude, text),
                _ => None,
            }
        } else {
            None
        };
        // `@property` bodies are descriptor lists (not rule lists), so they
        // are retained as raw text for serialization. Parse the
        // syntax/inherits/initial-value descriptors into additive structured
        // data on top of that raw text. A malformed rule records an error
        // and yields `property_rule: None` ("not registered" to the engine);
        // the rule stays in the AST so serialization round-trips.
        let property_rule = if name.eq_ignore_ascii_case("property") {
            match &block {
                AtRuleBlock::Raw(text) => {
                    match crate::property::parse_property_rule(&prelude, text) {
                        Ok(rule) => Some(rule),
                        Err(e) => {
                            let position = if e.position == 0 {
                                self.tokens
                                    .get(prelude_start)
                                    .map(|t| t.start)
                                    .unwrap_or(block_start_byte)
                            } else {
                                block_start_byte + e.position
                            };
                            self.err(position, format!("invalid @property rule: {}", e.message));
                            None
                        }
                    }
                }
                _ => {
                    self.err_here("invalid @property rule: missing descriptor block");
                    None
                }
            }
        } else {
            None
        };
        Some(AtRule {
            name,
            prelude,
            media,
            supports,
            layer,
            container,
            page,
            property_rule,
            block,
        })
    }

    // ---- declarations ------------------------------------------------

    /// Parse the interior of a style block into declarations and nested
    /// rules. Parsing happens in a sub-parser over just the interior tokens
    /// so the block terminator cannot be confused with value content.
    fn parse_style_block(
        &mut self,
        start: usize,
        end: usize,
    ) -> (Vec<Declaration>, Vec<NestedRule>) {
        let interior: Vec<SpannedToken> = self.tokens[start..end].to_vec();
        let mut sub = Parser {
            input: self.input,
            tokens: interior,
            pos: 0,
            errors: Vec::new(),
            // The interior inherits the nesting level of the block it came
            // from, so the depth cap counts the whole stylesheet.
            depth: self.depth,
        };
        let mut declarations = Vec::new();
        let mut nested = Vec::new();
        loop {
            sub.skip_ws();
            match sub.peek() {
                None => break,
                Some(Token::Semicolon) => {
                    sub.pos += 1;
                }
                Some(Token::AtKeyword(_)) => {
                    if let Some(at) = sub.parse_at_rule() {
                        nested.push(NestedRule::At(Box::new(at)));
                    }
                }
                _ => {
                    // A top-level `{` before a `;` means this is a nested
                    // style rule; otherwise it is a declaration. The
                    // serializer always emits `;` after a declaration that
                    // precedes a nested rule, so accepted input round-trips.
                    if sub.looks_like_nested_rule() {
                        if sub.depth >= MAX_RULE_NESTING_DEPTH {
                            // Depth cap: skip the whole nested rule (prelude
                            // and block) without recursing.
                            sub.err_here(format!(
                                "nested rule nesting deeper than {MAX_RULE_NESTING_DEPTH} levels; rule skipped"
                            ));
                            sub.skip_nested_rule();
                        } else {
                            sub.depth += 1;
                            if let Some(rule) = sub.parse_qualified_rule(true) {
                                nested.push(NestedRule::Style(rule));
                            }
                            sub.depth -= 1;
                        }
                    } else if let Some(decl) = sub.parse_declaration() {
                        declarations.push(decl);
                    }
                    if matches!(sub.peek(), Some(Token::Semicolon)) {
                        sub.pos += 1;
                    }
                }
            }
        }
        self.errors.append(&mut sub.errors);
        (declarations, nested)
    }

    /// True when the next component values run into a `{` before a `;`,
    /// which identifies a nested style rule rather than a declaration.
    /// Balanced blocks inside a declaration value are skipped as one
    /// component value, so custom properties such as `--x: {a: b};` are not
    /// mistaken for rules.
    fn looks_like_nested_rule(&self) -> bool {
        // A custom property value may legally contain a balanced `{…}` block
        // (e.g. `--x: {a: b};`), so it is always a declaration. Whitespace
        // between the name and `:` is permitted, so skip it in the lookahead.
        if let Some(Token::Ident(name)) = self.peek() {
            if name.starts_with("--") {
                let mut j = self.pos + 1;
                while matches!(
                    self.tokens.get(j).map(|t| &t.token),
                    Some(Token::Whitespace)
                ) {
                    j += 1;
                }
                if matches!(self.tokens.get(j).map(|t| &t.token), Some(Token::Colon)) {
                    return false;
                }
            }
        }
        let mut i = self.pos;
        while i < self.tokens.len() {
            match &self.tokens[i].token {
                Token::Semicolon => return false,
                Token::LBrace => return true,
                Token::Whitespace => i += 1,
                _ => i = skip_component(&self.tokens, i),
            }
        }
        false
    }

    fn parse_declaration(&mut self) -> Option<Declaration> {
        self.skip_ws();
        let name = match self.peek() {
            Some(Token::Ident(n)) => n.clone(),
            _ => {
                self.err_here("expected a property name");
                self.skip_to_declaration_end();
                return None;
            }
        };
        self.pos += 1;
        self.skip_ws();
        match self.peek() {
            Some(Token::Colon) => {
                self.pos += 1;
            }
            _ => {
                self.err_here("expected ':' after property name");
                self.skip_to_declaration_end();
                return None;
            }
        }
        // Value: component values until `;` / end of the block.
        let val_start = self.pos;
        loop {
            match self.peek() {
                None | Some(Token::Semicolon) => break,
                Some(_) => self.skip_one_component_value(),
            }
        }
        let val_end = self.pos;
        let range = &self.tokens[val_start..val_end];

        // Strip trailing `!important`.
        let (end, important) = strip_important(range);
        // Drop trailing whitespace tokens again and find the first real token.
        let mut end = end;
        while end > 0 && matches!(range[end - 1].token, Token::Whitespace) {
            end -= 1;
        }
        let mut begin = 0;
        while begin < end && matches!(range[begin].token, Token::Whitespace) {
            begin += 1;
        }

        // A bad-string or bad-url token makes the declaration invalid.
        if range[begin..end]
            .iter()
            .any(|t| matches!(t.token, Token::BadString | Token::BadUrl))
        {
            self.err_here("bad string or url in declaration value");
            return None;
        }

        let value: Vec<Token> = range[begin..end].iter().map(|t| t.token.clone()).collect();
        let value_raw = self.raw_text(val_start + begin, val_start + end);

        // Attach a structured math AST when (and only when) the value starts
        // with one of the four supported math functions. Other values (and
        // custom properties) keep `math: None`: arbitrary CSS values are never
        // guessed to be math. A malformed math-function value is recorded as
        // an error but the declaration itself is still kept verbatim (CSS
        // error recovery), exactly like a malformed @media prelude.
        let math = match value.first() {
            Some(Token::Function(fname)) if !name.starts_with("--") && is_math_function(fname) => {
                match parse_math_expr_from_tokens(&range[begin..end]) {
                    Ok(expr) => Some(expr),
                    Err(e) => {
                        self.err(
                            e.position,
                            format!("invalid math expression: {}", e.message),
                        );
                        None
                    }
                }
            }
            _ => None,
        };

        Some(Declaration {
            name: name.clone(),
            value_raw,
            value,
            math,
            important,
            is_custom_property: name.starts_with("--"),
        })
    }

    /// Consume component values up to (but excluding) `;` / block end.
    fn skip_to_declaration_end(&mut self) {
        loop {
            match self.peek() {
                None | Some(Token::Semicolon) => break,
                Some(_) => self.skip_one_component_value(),
            }
        }
    }

    // ---- component values and raw text -------------------------------

    /// Consume exactly one component value (token or balanced block).
    fn skip_one_component_value(&mut self) {
        match self.peek() {
            Some(Token::LBrace | Token::LBracket | Token::LParen | Token::Function(_)) => {
                let _ = self.consume_block_range();
            }
            Some(_) => {
                self.pos += 1;
            }
            None => {}
        }
    }

    /// Skips one whole nested style rule (its prelude up to and including its
    /// balanced `{ … }` block) without recursing into it. Used when the
    /// nesting depth cap is reached.
    fn skip_nested_rule(&mut self) {
        loop {
            match self.peek() {
                None | Some(Token::RBrace) => return,
                Some(Token::Semicolon) => {
                    self.pos += 1;
                    return;
                }
                Some(Token::LBrace) => {
                    let _ = self.consume_block_range();
                    return;
                }
                Some(_) => self.skip_one_component_value(),
            }
        }
    }

    /// Consume a balanced block starting at the current open token
    /// (`{`, `[`, `(` or function). Returns `(open_index, close_index)`
    /// where `close_index` is the index of the closing token, or `None`
    /// when the block was terminated by EOF. The interior of the block is
    /// `open_index + 1 .. close_index.unwrap_or(tokens.len())`.
    ///
    /// The scan is iterative (an explicit stack of expected closing tokens),
    /// not recursive: a declaration value such as `a { b: ((((…)))) }` may
    /// contain an unbounded number of nested blocks and recursive descent
    /// would overflow the call stack. For EOF-terminated input one
    /// "unexpected EOF" error is recorded per still-unclosed block, exactly
    /// matching the previous recursive implementation.
    fn consume_block_range(&mut self) -> (usize, Option<usize>) {
        let open = self.pos;
        let close_kind = match self.tokens.get(self.pos).map(|t| &t.token) {
            Some(Token::LBrace) => Closing::Brace,
            Some(Token::LBracket) => Closing::Bracket,
            Some(Token::LParen | Token::Function(_)) => Closing::Paren,
            _ => return (open, None),
        };
        self.pos += 1;
        let mut expected: Vec<Closing> = vec![close_kind];
        loop {
            match self.tokens.get(self.pos).map(|t| &t.token) {
                None => {
                    // One error per unclosed block (matches the recursive
                    // implementation this replaces).
                    for _ in 0..expected.len() {
                        self.err_here("unexpected EOF inside a block");
                    }
                    return (open, None);
                }
                Some(token) if closes_block(token) == expected.last().copied() => {
                    let close = self.pos;
                    self.pos += 1;
                    expected.pop();
                    if expected.is_empty() {
                        return (open, Some(close));
                    }
                }
                Some(token) => {
                    if let Some(closing) = opens_block(token) {
                        expected.push(closing);
                    }
                    self.pos += 1;
                }
            }
        }
    }

    /// Verbatim source text of the token range `[from, to)`, trimmed of
    /// leading and trailing whitespace tokens; empty if none.
    fn raw_text(&self, from: usize, to: usize) -> String {
        let mut a = from;
        let mut b = to;
        while a < b && matches!(self.tokens[a].token, Token::Whitespace) {
            a += 1;
        }
        while b > a && matches!(self.tokens[b - 1].token, Token::Whitespace) {
            b -= 1;
        }
        if a >= b {
            return String::new();
        }
        self.input[self.tokens[a].start..self.tokens[b - 1].end].to_string()
    }

    /// Verbatim source text of the token range `[from, to)` with no
    /// trimming (used for raw at-rule blocks, braces included).
    fn raw_slice(&self, from: usize, to: usize) -> String {
        if from >= to {
            return String::new();
        }
        self.input[self.tokens[from].start..self.tokens[to - 1].end].to_string()
    }
}

/// Advance `i` past one component value starting at `tokens[i]`.
///
/// Balanced blocks (`{…}`, `[…]`, `(…)` and functions) are consumed as a
/// single component value; everything else is one token.
fn skip_component(tokens: &[SpannedToken], i: usize) -> usize {
    let is_open = matches!(
        tokens[i].token,
        Token::LBrace | Token::LBracket | Token::LParen | Token::Function(_)
    );
    if !is_open {
        return i + 1;
    }
    let mut depth = 1usize;
    let mut j = i + 1;
    while j < tokens.len() {
        match tokens[j].token {
            Token::LBrace | Token::LBracket | Token::LParen | Token::Function(_) => depth += 1,
            Token::RBrace | Token::RBracket | Token::RParen => {
                depth -= 1;
                if depth == 0 {
                    return j + 1;
                }
            }
            _ => {}
        }
        j += 1;
    }
    tokens.len()
}

/// True when a function name is one of the four supported math functions.
fn is_math_function(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "calc" | "min" | "max" | "clamp"
    )
}

/// Strip a trailing `!important` from the value tokens.
///
/// Returns the exclusive end index of the value tokens and the flag.
/// Optional whitespace is allowed around `!` and before `important`.
fn strip_important(range: &[SpannedToken]) -> (usize, bool) {
    let mut end = range.len();
    while end > 0 && matches!(range[end - 1].token, Token::Whitespace) {
        end -= 1;
    }
    if end > 0 {
        if let Token::Ident(name) = &range[end - 1].token {
            if name.eq_ignore_ascii_case("important") {
                let mut j = end - 1;
                while j > 0 && matches!(range[j - 1].token, Token::Whitespace) {
                    j -= 1;
                }
                if j > 0 && matches!(range[j - 1].token, Token::Delim('!')) {
                    return (j - 1, true);
                }
            }
        }
    }
    (end, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stylesheet::AtRuleBlock;

    fn parse(css: &str) -> ParsedStylesheet {
        parse_stylesheet(css)
    }

    #[test]
    fn empty_stylesheet() {
        let r = parse("");
        assert!(r.stylesheet.rules.is_empty());
        assert!(r.errors.is_empty());
    }

    #[test]
    fn simple_rule_with_declarations() {
        let r = parse("a { color: red; margin: 0 }");
        assert_eq!(r.errors.len(), 0);
        assert_eq!(r.stylesheet.rules.len(), 1);
        match &r.stylesheet.rules[0] {
            Rule::Qualified(q) => {
                assert_eq!(q.selector_list.to_css(), "a");
                assert_eq!(q.declarations.len(), 2);
                assert_eq!(q.declarations[0].name, "color");
                assert_eq!(q.declarations[0].value_raw, "red");
                assert_eq!(q.declarations[1].name, "margin");
            }
            _ => panic!("expected qualified rule"),
        }
    }

    #[test]
    fn nested_media_block() {
        let r = parse("@media screen { a { color: red } b { margin: 0 } }");
        assert_eq!(r.errors.len(), 0);
        match &r.stylesheet.rules[0] {
            Rule::At(at) => {
                assert_eq!(at.name, "media");
                assert_eq!(at.prelude, "screen");
                match &at.block {
                    AtRuleBlock::Rules(rules) => assert_eq!(rules.len(), 2),
                    other => panic!("expected nested rules, got {:?}", other),
                }
            }
            _ => panic!("expected at-rule"),
        }
    }

    #[test]
    fn at_import_and_charset() {
        let r = parse("@charset \"utf-8\";\n@import url(\"x.css\");");
        assert_eq!(r.stylesheet.rules.len(), 2);
        match &r.stylesheet.rules[0] {
            Rule::At(at) => {
                assert_eq!(at.name, "charset");
                assert_eq!(at.prelude, "\"utf-8\"");
                assert_eq!(at.block, AtRuleBlock::None);
            }
            _ => panic!(),
        }
        match &r.stylesheet.rules[1] {
            Rule::At(at) => {
                assert_eq!(at.name, "import");
                assert_eq!(at.prelude, "url(\"x.css\")");
            }
            _ => panic!(),
        }
    }

    #[test]
    fn raw_at_rule_block() {
        let r = parse("@font-face { src: url(x) }");
        match &r.stylesheet.rules[0] {
            Rule::At(at) => {
                assert_eq!(at.name, "font-face");
                assert_eq!(at.block, AtRuleBlock::Raw("{ src: url(x) }".into()));
            }
            _ => panic!(),
        }
    }

    #[test]
    fn garbage_declaration_dropped_valid_kept() {
        let r = parse("a { color red; margin: 0; : red; --ok: 1px }");
        match &r.stylesheet.rules[0] {
            Rule::Qualified(q) => {
                let names: Vec<&str> = q.declarations.iter().map(|d| d.name.as_str()).collect();
                assert_eq!(names, vec!["margin", "--ok"]);
            }
            _ => panic!(),
        }
        assert!(
            r.errors.len() >= 2,
            "expected errors for dropped declarations"
        );
    }

    #[test]
    fn custom_property_raw_preserved() {
        let r = parse("a { --x: 1px /*c*/ solid; color: red }");
        match &r.stylesheet.rules[0] {
            Rule::Qualified(q) => {
                assert!(q.declarations[0].is_custom_property);
                assert_eq!(q.declarations[0].value_raw, "1px /*c*/ solid");
                assert_eq!(q.declarations[1].value_raw, "red");
            }
            _ => panic!(),
        }
    }

    #[test]
    fn important_detection() {
        let r = parse("a { color: red !important; margin: 0; font: x ! important }");
        match &r.stylesheet.rules[0] {
            Rule::Qualified(q) => {
                assert!(q.declarations[0].important);
                assert_eq!(q.declarations[0].value_raw, "red");
                assert!(!q.declarations[1].important);
                assert!(q.declarations[2].important);
                assert_eq!(q.declarations[2].value_raw, "x");
            }
            _ => panic!(),
        }
    }

    #[test]
    fn bad_string_declaration_dropped() {
        let r = parse("a { color: red; content: \"x\ny\" }");
        match &r.stylesheet.rules[0] {
            Rule::Qualified(q) => {
                let names: Vec<&str> = q.declarations.iter().map(|d| d.name.as_str()).collect();
                assert_eq!(names, vec!["color"]);
            }
            _ => panic!(),
        }
        assert!(!r.errors.is_empty());
    }

    #[test]
    fn invalid_selector_drops_rule() {
        let r = parse("a { color: red }\nfoo. { color: blue }");
        assert_eq!(r.stylesheet.rules.len(), 1);
        assert!(!r.errors.is_empty());
    }

    #[test]
    fn unterminated_block_at_eof_keeps_declarations() {
        let r = parse("a { color: red");
        assert_eq!(r.errors.len(), 1);
        match &r.stylesheet.rules[0] {
            Rule::Qualified(q) => {
                assert_eq!(q.declarations.len(), 1);
                assert_eq!(q.declarations[0].name, "color");
            }
            _ => panic!(),
        }
    }

    #[test]
    fn at_rule_in_declaration_block_becomes_nested_rule() {
        let r = parse("a { color: red; @media x { } margin: 0 }");
        assert!(
            r.errors.is_empty(),
            "nesting should not record errors: {:?}",
            r.errors
        );
        match &r.stylesheet.rules[0] {
            Rule::Qualified(q) => {
                let names: Vec<&str> = q.declarations.iter().map(|d| d.name.as_str()).collect();
                assert_eq!(names, vec!["color", "margin"]);
                assert_eq!(q.nested_rules.len(), 1);
                match &q.nested_rules[0] {
                    NestedRule::At(at) => assert_eq!(at.name, "media"),
                    other => panic!("expected nested at-rule, got {:?}", other),
                }
            }
            _ => panic!(),
        }
    }

    #[test]
    fn nested_style_rule_in_declaration_block() {
        let r = parse("a { color: red; & .child { color: blue } }");
        assert!(
            r.errors.is_empty(),
            "nesting should not record errors: {:?}",
            r.errors
        );
        match &r.stylesheet.rules[0] {
            Rule::Qualified(q) => {
                assert_eq!(q.declarations.len(), 1);
                assert_eq!(q.nested_rules.len(), 1);
                match &q.nested_rules[0] {
                    NestedRule::Style(inner) => {
                        assert_eq!(inner.selector_list.to_css(), "& .child");
                        assert_eq!(inner.declarations[0].value_raw, "blue");
                    }
                    other => panic!("expected nested style rule, got {:?}", other),
                }
            }
            _ => panic!(),
        }
    }

    fn assert_fixed_point(css: &str) {
        let r1 = parse(css);
        let s1 = r1.stylesheet.to_css();
        let r2 = parse(&s1);
        let s2 = r2.stylesheet.to_css();
        assert_eq!(s1, s2, "fixed point failed for {:?}", css);
        assert!(
            r2.errors.is_empty(),
            "re-serialization produced errors for {:?}: {:?}",
            css,
            r2.errors
        );
    }

    #[test]
    fn serialization_fixed_point() {
        assert_fixed_point("a { color: red }");
        assert_fixed_point("a:hover .b > c, d { --x: 1px /*c*/ 2px !important; margin: 0 }");
        assert_fixed_point(
            "@media screen and (min-width: 100px) { a { color: red } b { margin: 0 } }",
        );
        assert_fixed_point("@import url(\"x.css\");");
        assert_fixed_point("@font-face { src: url(x) }");
        assert_fixed_point(".\\31 23 { color: red }");
        assert_fixed_point("li:nth-child(2n-3 of .x) { color: red }");
        assert_fixed_point("");
    }

    #[test]
    fn serialization_output_shape() {
        let r = parse("a{color:red}");
        assert_eq!(r.stylesheet.to_css(), "a { color: red }");
        let r = parse("@media x{a{color:red}}");
        assert_eq!(r.stylesheet.to_css(), "@media x { a { color: red } }");
    }
}
