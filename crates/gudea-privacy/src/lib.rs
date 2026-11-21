//! # gudea-privacy
//!
//! GUDEA Privacy Shield: the native request-blocking engine (ad blocking,
//! tracker blocking), request classification, and fingerprinting defenses —
//! enabled by default, with no advertising telemetry and no browsing-data
//! collection. Everything here is first-party Rust using **`std` only**, with
//! zero `unsafe` (workspace policy).
//!
//! The engine consumes an adblock-style **subset** of filter rules (see
//! [`rules`] for the exact grammar), compiles them into an indexed matcher
//! ([`matcher::RuleSet`]), and answers every network request with a
//! [`matcher::Decision`] that names the exact rule that fired (matched-rule
//! reporting for the future privacy dashboard).
//!
//! **This is not an EasyList/uBO-compatible engine.** The synthetic rule
//! lists used in tests are our own; shipping full EasyList syntax is
//! *Planned*, not done.
//!
//! ## Decision precedence
//!
//! 1. Blocking rule with `$important` → **Block** (beats exceptions).
//! 2. `@@` exception rule → **Allow** (beats plain blocking rules).
//! 3. Plain blocking rule → **Block**.
//! 4. No match → **Allow**.
//!
//! The same engine decides element hiding via
//! [`matcher::RuleSet::check_element`]: *Block* means "hide the element",
//! *Allow* means "leave it visible". Element rules are never considered by
//! the network matcher.
//!
//! ## Modules
//!
//! * [`element`] — `##` / `#@#` cosmetic filters: compound and complex
//!   selectors (descendant / child combinators), `:has-text(/re/)` and
//!   `:has(selector)` pseudos, element description and matching.
//! * [`regex`] — a small first-party regex engine shared by network regex
//!   rules and cosmetic text filters. Bounded backtracking, no `unsafe`.
//! * [`rules`] — the filter-rule subset and parser with per-rule error
//!   reporting (malformed rules are dropped *with a reason*, never silently
//!   and never by panicking), plus canonical rule-set serialization.
//! * [`matcher`] — request matching, the indexed rule set, and the
//!   block/allow decision engine with matched-rule reporting.
//! * [`classify`] — resource types, host parsing, third-party determination
//!   (registrable-domain approximation), and resource-type inference.
//! * [`fingerprint`] — fingerprinting defenses: header-normalization policy
//!   as data plus deterministic normalization, and navigator-masking hints
//!   (data only).
//!
//! ## Coverage and status
//!
//! Status labels follow `documentation/status.md` (*Implemented and tested*
//! / *Implemented but not fully tested* / *Partially implemented* /
//! *Planned* / *Blocked*).
//!
//! ### Implemented and tested
//!
//! * Filter-rule subset parsing: plain substrings, `||domain^` domain anchors
//!   (with subdomains), `||domain/path`, `|start|` / `end|` anchors (exact URL
//!   matching), `*` wildcards, `^` boundary/separator matching, `@@`
//!   exceptions, `$` options (resource-type lists incl. `~type` negation,
//!   `third-party` / `~third-party`, `domain=a|b|~c`, `~domain=a|b`,
//!   `important`), `!` comments and `[metadata]` headers.
//! * Per-rule parse-error reporting (line, text, reason).
//! * Request matching and the precedence decision engine, incl. matched-rule
//!   reporting (`matching_rules`, `Decision::matched_rule`).
//! * Third-party classification via the registrable-domain approximation.
//! * Resource-type inference from URL extension / `Accept` hints.
//! * Fingerprint header normalization (policy data + deterministic function).
//! * Element hiding: `##` / `#@#` rules with `#id`, `.class`, tag, `*` and
//!   compound selectors, descendant (` `) and child (`>`) combinators,
//!   comma-separated selector lists, domain restriction (including
//!   subdomains), and the same precedence engine as network rules. `:has-text(/re/)`
//!   (and its bare `/re/flags` shorthand) and `:has(selector)` (descendant /
//!   direct-child only) are supported. No DOM is touched: the caller supplies
//!   a tiny tag/id/classes/ancestors/children/text description.
//! * Regex network rules `/pattern/flags` (flags `i` / `u`) with anchors,
//!   character classes, escapes, quantifiers and alternation; `@@` exceptions
//!   and all ordinary `$options` apply to them as well.
//! * `$removeparam=name` and `$replace=/re/repl/flags` as **data-only** URL
//!   string transforms reported on `Decision::transformed_url`, with their
//!   own important > exception-veto > lowest-id precedence.
//! * Canonical rule-set serialization ([`serialize_rules`]) that round-trips
//!   every supported syntax to re-parseable filter text.
//!
//! ### Implemented but not fully tested
//!
//! * Third-party classification edge cases beyond the unit tests (e.g. hosts
//!   with trailing dots, IDN/punycode forms) — the heuristic is exercised
//!   but not exhaustively.
//!
//! ### Planned
//!
//! * **Full EasyList / uBlock Origin syntax compatibility**: the regex and
//!   cosmetic features listed above are deliberately small subsets; still
//!   Planned are scriptlet injection, `redirect`, `$match-case`, attribute
//!   selectors and other pseudo-classes, resource type aliases beyond the
//!   documented set, `$` inside plain patterns, and full uBO filter semantics.
//! * **DOM integration**: element-hiding decisions are data, not DOM edits;
//!   wiring them into a real document is future work in the DOM layer.
//! * **Privacy dashboard UI** (the data is ready: rule ids and matched-rule
//!   texts are reported on every decision; the UI itself is future work).
//! * **Per-site settings** (allow/dark-list per site).
//! * **Full Public Suffix List** third-party determination (currently the
//!   documented last-two-labels approximation).
//! * Network-layer integration: actually applying `fingerprint` header
//!   normalization and `NAVIGATOR_MASKING_HINTS` to live requests/pages.
//!   Nothing here is wired into the network stack or DOM yet.
//! * WebRTC / DNS leak defenses, bounce tracking, link decoration stripping.
//!
//! ### Blocked
//!
//! * None.

// Workspace-wide non-negotiable: standard library only, zero unsafe code.
#![forbid(unsafe_code)]

pub mod classify;
pub mod element;
pub mod fingerprint;
pub mod matcher;
pub mod regex;
pub mod rules;

pub use classify::{
    infer_resource_type, is_third_party, parse_host, registrable_domain, ResourceType,
};
pub use element::{
    element_rule_matches, matches_selector_chain, parse_element_selector, parse_selector_list,
    parse_simple_selector, Combinator, Element, ElementSelector, SimpleSelector,
};
pub use fingerprint::{
    FingerprintPolicy, NavigatorMaskingHints, COMMON_PROFILE, NAVIGATOR_MASKING_HINTS,
};
pub use matcher::{host_matches, Action, Decision, DecisionReason, Request, RuleSet};
pub use regex::{Regex, RegexMatch, STEP_BUDGET};
pub use rules::{
    parse_line, parse_rules, serialize_rules, ParseOutput, Pattern, Replace, Rule, RuleOptions,
    RuleParseError, Segment,
};
