//! # gudea-css
//!
//! The independent CSS engine of the GUDEA browser: a std-only, zero-`unsafe`
//! CSS tokenizer, stylesheet parser, selector engine foundation, specificity
//! calculator and CSS serializer written from scratch against the CSS Syntax
//! Level 3 and Selectors Level 4 specifications. No external crates are used.
//!
//! ## Pipeline
//!
//! 1. [`tokenizer`] turns source text into [`token::SpannedToken`]s
//!    (comments are skipped but their byte spans are kept for errors).
//! 2. [`parser`] applies CSS error recovery and builds the [`stylesheet`]
//!    AST: qualified rules (selector prelude + declaration block) and
//!    at-rules (`@media`/`@supports`/`@container` blocks become nested rule
//!    lists; `@import`/`@charset`/`@namespace` keep raw preludes;
//!    other blocks such as `@font-face` are kept as verbatim raw text). An
//!    `@media` prelude is additionally parsed into the structured
//!    [`media::MediaQueryList`] AST (the raw prelude is retained for exact
//!    serialization).
//! 3. [`selector`] parses rule preludes into a selector AST with
//!    combinators, attribute selectors, pseudo-classes and pseudo-elements,
//!    and computes spec-correct [`selector::Selector::specificity`].
//! 4. [`stylesheet::Stylesheet::to_css`] serializes back to valid CSS;
//!    parse → serialize → parse → serialize is a fixed point (tested).
//!
//! All parse failures are reported as [`error::ParseError`] values with byte
//! positions. Invalid declarations are dropped and recorded; rules with
//! unparseable or unknown selectors are dropped and recorded — never faked
//! or silently accepted.
//!
//! # Coverage and status (crate level)
//!
//! - CSS tokenizer (CSS Syntax L3 subset: all token kinds, escapes, bad
//!   string/url recovery, comment spans) — **Implemented and tested**.
//! - Stylesheet/rule/declaration parsing with per-spec error recovery —
//!   **Implemented and tested**.
//! - Selector AST + parsing (type/universal/id/class/attribute/combinators/
//!   selector lists/pseudo-classes/pseudo-elements, legacy `:before`
//!   normalization) — **Implemented and tested**.
//! - Specificity (`ids`, `classes+attrs+pseudo-classes`,
//!   `types+pseudo-elements`) incl. `:is`/`:where`/`:not`/`:nth-child(of …)`
//!   semantics — **Implemented and tested**.
//! - Serialization with fixed-point round-trip — **Implemented and tested**.
//! - Custom properties preserved verbatim — **Implemented and tested**.
//! - [`media`]: `@media` prelude → `MediaQueryList` AST + canonical
//!   serialization (comma lists, `not`/`only`, `all`/`screen`/`print`,
//!   `min/max-width`, `min/max-height`, `orientation`, `min/max-resolution`,
//!   `and`) — **Implemented and tested**. Conditions are *evaluated* by
//!   `gudea-engine`, not here.
//! - [`grid`]: structured parsing of the documented CSS Grid value subset
//!   (track breadths `px`/`%`/`fr`, `repeat(n, …)`, grid line integers and
//!   `span N`) into fixed-capacity, `Copy` values for the frozen computed
//!   style — **Implemented and tested**. Declaration values remain verbatim;
//!   this helper never changes serialization.
//! - Ident classification per CSS Syntax L3 (ASCII letters, `_`, `-`,
//!   digits, all non-ASCII `>= U+0080`) — **Implemented and tested**.
//! - At-rules nested in declaration blocks (CSS Nesting) are dropped with a
//!   recorded error — **Partially implemented**.
//! - Namespace prefixes are parsed/serialized, but no namespace URI
//!   resolution exists (`@namespace` is a raw at-rule) — **Planned**.
//!
//! ## NOT in this milestone (documented, not faked)
//!
//! - Selector matching against a DOM tree — **Planned** (future style layer).
//! - Cascade / computed-style resolution — **Planned**.
//! - Inheritance — **Planned**.
//! - Media-query condition *evaluation* in this crate: the prelude AST is
//!   parsed here but evaluation needs a viewport context and happens in
//!   `gudea-engine` — **Implemented there**.
//! - `@supports` / `@container` condition parsing and evaluation: blocks are
//!   stored as nested rule lists, but conditions are **not evaluated** —
//!   **Planned**.
//! - Animations / transitions (`@keyframes` bodies are stored as raw
//!   at-rule blocks only) — **Planned**.
//! - Flex/any property *value semantics*: every declaration value is
//!   preserved as raw text only — values are **Parsed as declarations only**.
//!   Grid values are the one additive exception: [`grid`] parses a documented
//!   subset into structured values for the style engine; unsupported grid
//!   values are rejected rather than guessed (see that module).
//! - Pseudo-classes/elements outside the supported set (`:has()`,
//!   `:nth-last-*`, `:target`, `:lang()`, `::part()`, `::slotted()`, …):
//!   currently rejected, causing the owning rule to be dropped with a
//!   recorded error — **Planned**.
//!
//! See each module's documentation for its own detailed coverage section.
//!
//! # Example
//!
//! ```
//! use gudea_css::parse_stylesheet;
//!
//! let parsed = parse_stylesheet("a:hover { color: red !important }");
//! assert!(parsed.errors.is_empty());
//! assert_eq!(parsed.stylesheet.to_css(), "a:hover { color: red !important }");
//! ```

#![forbid(unsafe_code)]

pub mod error;
pub mod grid;
pub mod media;
pub mod parser;
pub mod selector;
pub mod stylesheet;
pub mod token;
pub mod tokenizer;

pub use error::ParseError;
pub use grid::{
    parse_grid_line, parse_grid_line_tokens, parse_track_list, parse_track_list_tokens, GridLine,
    TrackBreadth, TrackList, MAX_TRACKS,
};
pub use media::{
    parse_media_query_list, parse_media_query_list_from_str, MediaCondition, MediaFeature,
    MediaModifier, MediaParseError, MediaQuery, MediaQueryList, MediaType, MediaValue,
};
pub use parser::{parse_stylesheet, ParsedStylesheet};
pub use selector::{
    parse_selectors, AttrOp, CaseFlag, Combinator, CompoundSelector, NsPrefix, PseudoClass,
    PseudoElement, Selector, SelectorList, SimpleSelector,
};
pub use stylesheet::{AtRule, AtRuleBlock, Declaration, QualifiedRule, Rule, Stylesheet};
pub use token::{SpannedToken, Token};
pub use tokenizer::{TokenizeResult, Tokenizer};
