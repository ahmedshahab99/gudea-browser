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
//! ## Modules
//!
//! * [`rules`] — the filter-rule subset and parser with per-rule error
//!   reporting (malformed rules are dropped *with a reason*, never silently
//!   and never by panicking).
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
//!   (with subdomains), `||domain/path`, `|start|` / `end|` anchors, `*`
//!   wildcards, `^` separators, `@@` exceptions, `$` options (resource-type
//!   lists incl. `~type` negation, `third-party` / `~third-party`,
//!   `domain=a|b|~c`, `important`), `!` comments and `[metadata]` headers.
//! * Per-rule parse-error reporting (line, text, reason).
//! * Request matching and the precedence decision engine, incl. matched-rule
//!   reporting (`matching_rules`, `Decision::matched_rule`).
//! * Third-party classification via the registrable-domain approximation.
//! * Resource-type inference from URL extension / `Accept` hints.
//! * Fingerprint header normalization (policy data + deterministic function).
//!
//! ### Implemented but not fully tested
//!
//! * Third-party classification edge cases beyond the unit tests (e.g. hosts
//!   with trailing dots, IDN/punycode forms) — the heuristic is exercised
//!   but not exhaustively.
//!
//! ### Planned
//!
//! * **Full EasyList / uBlock Origin syntax compatibility**: regular-expression
//!   rules, `##`/`#@#` cosmetic filters, scriptlet injection,
//!   `replace`/`removeparam`/`redirect` modifiers, `$match-case`, resource
//!   type aliases beyond the documented set, `$` inside patterns.
//! * **Element hiding / cosmetic filters** (network-level blocking only for
//!   now — no DOM element hiding is performed by this crate).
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

pub mod classify;
pub mod fingerprint;
pub mod matcher;
pub mod rules;

pub use classify::{
    infer_resource_type, is_third_party, parse_host, registrable_domain, ResourceType,
};
pub use fingerprint::{
    FingerprintPolicy, NavigatorMaskingHints, COMMON_PROFILE, NAVIGATOR_MASKING_HINTS,
};
pub use matcher::{
    host_matches, Action, Decision, DecisionReason, Request, RuleSet,
};
pub use rules::{parse_line, parse_rules, ParseOutput, Pattern, Rule, RuleOptions, RuleParseError,
    Segment};
