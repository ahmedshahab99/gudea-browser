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
//!    at-rules (`@media`/`@supports`/`@container`/`@layer` blocks become
//!    nested rule lists; `@import`/`@charset`/`@namespace` keep raw preludes;
//!    other blocks such as `@font-face` are kept as verbatim raw text). An
//!    `@media` prelude is additionally parsed into the structured
//!    [`media::MediaQueryList`] AST, an `@supports` prelude into
//!    [`supports::SupportsCondition`], an `@layer` prelude into
//!    [`layer::LayerPrelude`] and a `@container` prelude into
//!    [`container::ContainerCondition`] (raw preludes are retained for exact
//!    serialization). Style-rule blocks also carry structured
//!    [`stylesheet::NestedRule`]s (CSS Nesting).
//! 3. [`selector`] parses rule preludes into a selector AST with
//!    combinators, attribute selectors, pseudo-classes and pseudo-elements,
//!    the nesting selector `&`, `:has()` with relative selectors, and computes
//!    spec-correct [`selector::Selector::specificity`] plus parent-aware
//!    [`selector::SelectorList::specificity_with_parent`].
//! 4. [`math`] parses `calc()`/`min()`/`max()`/`clamp()` values into a
//!    structured [`math::MathExpr`] AST attached to declarations
//!    ([`stylesheet::Declaration::math`]); [`grid`] parses the documented
//!    grid value subset. Both are additive: declaration values remain
//!    verbatim for serialization.
//! 5. [`stylesheet::Stylesheet::to_css`] serializes back to valid CSS;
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
//!   (track breadths `px`/`%`/`fr`, `minmax(<inflexible>, <breadth>)` with an
//!   `fr` minimum rejected, `repeat(n, …)`, grid line integers and
//!   `span N`) into fixed-capacity, `Copy` values for the frozen computed
//!   style — **Implemented and tested**. Declaration values remain verbatim;
//!   this helper never changes serialization.
//! - [`math`]: structured [`math::MathExpr`] AST for `calc()`, `min()`,
//!   `max()` and `clamp()` (numbers, lengths, percentages, `+ - * /`, CSS
//!   spacing rules, nested functions, parentheses) with exact numeric
//!   `repr` round-tripping — **Implemented and tested**. Attached to
//!   declarations as an additive field; serialization uses the raw value.
//! - [`supports`]: `@supports` prelude → [`supports::SupportsCondition`]
//!   AST (`(property: value)`, `not`, `and`, `or`, nested parentheses) with
//!   canonical serialization fixed point — **Implemented and tested**.
//!   Conditions are *evaluated* by `gudea-engine`, not here.
//! - [`property`]: `@property` bodies → structured
//!   [`property::PropertyRule`] data (`syntax` string, `inherits` flag,
//!   optional `initial-value`) on the at-rule, collected by
//!   [`stylesheet::Stylesheet::property_rules`] — **Implemented and
//!   tested**. Registration semantics are applied by `gudea-engine`.
//! - Ident classification per CSS Syntax L3 (ASCII letters, `_`, `-`,
//!   digits, all non-ASCII `>= U+0080`) — **Implemented and tested**.
//! - CSS Nesting: `&` selectors, nested style rules and nested at-rules are
//!   kept as structured AST nodes with parent-aware specificity —
//!   **Implemented and tested**. [`nesting::expand_selector_list`] expands a
//!   nested selector against its parent (including `& .child`, `.parent &`,
//!   bare `&`, implicit descendant and selector-list cross products) into a
//!   concrete `&`-free selector list for the style engine to match —
//!   **Implemented and tested**.
//! - [`layer`]: `@layer` statement/block preludes and layer order as data
//!   ([`stylesheet::Stylesheet::layer_order`]) — **Implemented and tested**.
//! - [`container`]: `@container` named/unnamed prelude ASTs — **Implemented
//!   and tested**.
//! - [`selector`]: `:has()` with relative selectors and specificity rules —
//!   **Implemented and tested**.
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
//! - `@supports` condition *evaluation* in this crate: the prelude AST is
//!   parsed by [`supports`] but evaluation needs the style engine. Likewise
//!   [`container`] conditions are parsed here and evaluated by `gudea-engine`,
//!   and cascade **layer priority** is applied there using
//!   [`stylesheet::Stylesheet::layer_order`]. Neither is evaluated in this
//!   crate — **Implemented in `gudea-engine`**.
//! - Animations / transitions (`@keyframes` bodies are stored as raw
//!   at-rule blocks only) — **Planned**.
//! - Flex/any property *value semantics*: every declaration value is
//!   preserved as raw text only — values are **Parsed as declarations only**.
//!   [`grid`] and [`math`] are the two additive exceptions: they parse
//!   documented subsets into structured values for the style engine;
//!   unsupported values are rejected rather than guessed (see those modules).
//! - Advanced math (trig/exponential functions, constants, type checking,
//!   evaluation) and full CSS Values 4 math grammar — **Planned** (see
//!   [`math`] for the supported subset).
//! - Full Selectors L4 (`selector()`, `nth-last-*`, `:lang()`, …) and full
//!   `:has()` *semantics* (subject-relative matching, forgiving arguments) —
//!   **Planned**; the functional selector subset is listed above.
//! - Pseudo-classes/elements outside the supported set (`:nth-last-*`,
//!   `:target`, `:lang()`, `::part()`, `::slotted()`, …): currently rejected,
//!   causing the owning rule to be dropped with a recorded error —
//!   **Planned**.
//! - `@scope` and multi-level `&` substitution in one call — **Planned**
//!   ([`nesting::expand_selector_list`] expands one level; the engine repeats
//!   it while walking deeper nested rules).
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

pub mod container;
pub mod error;
pub mod grid;
pub mod layer;
pub mod math;
pub mod media;
pub mod nesting;
pub mod page;
pub mod parser;
pub mod property;
pub mod selector;
pub mod stylesheet;
pub mod supports;
pub mod token;
pub mod tokenizer;

pub use container::{
    parse_container_condition, parse_container_condition_from_str, ContainerCondition,
    ContainerFeature, ContainerParseError, ContainerQuery, ContainerValue,
};
pub use error::ParseError;
pub use grid::{
    parse_grid_line, parse_grid_line_tokens, parse_track_list, parse_track_list_tokens, GridLine,
    TrackBound, TrackBreadth, TrackList, MAX_TRACKS,
};
pub use layer::{parse_layer_prelude, parse_layer_prelude_from_str, LayerParseError, LayerPrelude};
pub use math::{parse_math_expr, parse_math_expr_from_tokens, MathExpr, MathParseError};
pub use media::{
    parse_media_query_list, parse_media_query_list_from_str, MediaCondition, MediaFeature,
    MediaModifier, MediaParseError, MediaQuery, MediaQueryList, MediaType, MediaValue,
};
pub use nesting::expand_selector_list;
pub use page::{parse_page_rule, PageMargin, PageRule, PageSize};
pub use parser::{parse_stylesheet, ParsedStylesheet};
pub use property::{parse_property_rule, PropertyParseError, PropertyRule};
pub use selector::{
    parse_selectors, AttrOp, CaseFlag, Combinator, CompoundSelector, NsPrefix, PseudoClass,
    PseudoElement, RelativeSelector, RelativeSelectorList, Selector, SelectorList, SimpleSelector,
};
pub use stylesheet::{
    AtRule, AtRuleBlock, Declaration, NestedRule, QualifiedRule, Rule, Stylesheet,
};
pub use supports::{
    parse_supports_condition, parse_supports_condition_from_str, SupportsCondition, SupportsDecl,
    SupportsParseError,
};
pub use token::{SpannedToken, Token};
pub use tokenizer::{TokenizeResult, Tokenizer};
