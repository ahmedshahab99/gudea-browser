//! # gudea-security
//!
//! GUDEA's security **foundation**: origin/site canonicalization, a
//! Content Security Policy parser and enforcement data model, and typed
//! capability tokens for secure IPC. All first-party Rust using **`std`
//! only**, with zero dependencies and `#![forbid(unsafe_code)]`.
//!
//! This crate computes *decisions as data*. It does not fetch resources,
//! intercept the network, run scripts, hold process privileges, or talk to a
//! renderer. Integrating these decisions is the job of the engine and network
//! layers.
//!
//! ## Modules
//!
//! * [`origin`] — tuple origins (`scheme`, `host`, effective `port`), default
//!   ports, same-origin and schemeful same-site comparisons, a registrable
//!   domain **heuristic**, and site/origin key strings.
//! * [`csp`] — CSP subset parser plus an allow/deny enforcement model for
//!   `default-src`, `script-src`, `style-src`, `img-src`, `connect-src`,
//!   `object-src` and `base-uri`, with `'none'`, `'self'`, host/scheme/wildcard
//!   sources, nonces, hashes and `'unsafe-inline'`. Violations are returned as
//!   data ([`csp::Violation`]).
//! * [`capability`] — typed IPC capability tokens with origin scopes and
//!   operation sets, plus a deny-by-default checker, one-way attenuation, and
//!   a stricter exact-origin check for origin-secret data (credential reads
//!   and writes use `CredentialRead` / `CredentialWrite` with
//!   [`capability::CapabilityChecker::check_exact_origin`]).
//! * [`site_isolation`] — site instances, process keys as data, browsing
//!   context groups, a site-isolation decision table, and capability
//!   carry-over checks. **No process is spawned or isolated.**
//! * [`attestation`] — deny-by-default process capability attestations that
//!   bind a child [`site_isolation::ProcessKey`] to the operations it may
//!   exercise, with typed denial reasons. Still policy data, not enforcement.
//!
//! ## Coverage and status
//!
//! Status labels follow `documentation/status.md` (*Implemented and tested* /
//! *Implemented but not fully tested* / *Partially implemented* /
//! *Planned* / *Blocked*).
//!
//! ### Implemented and tested
//!
//! * Origin canonicalization (lowercasing, DNS root dots, user info, bracketed
//!   IPv6, default ports) and typed parse errors.
//! * Same-origin and schemeful same-site comparisons, registrable-domain
//!   heuristic (small built-in suffix list), and stable site/origin keys.
//! * CSP parsing with per-token error reporting, unknown-directive capture,
//!   and first-directive-wins duplicate handling.
//! * CSP enforcement with `default-src` fallback, no source-list union,
//!   nonce/hash/inline matching, host/scheme/wildcard/port matching, and
//!   structured violations.
//! * Capability grant/revoke/check, exact and site scopes, deny-by-default
//!   semantics with typed deny reasons, subset-only attenuation, and the
//!   exact-origin-only check used by password-manager capability gating.
//! * Site-isolation decision table (cross-site, sensitive scheme, opaque and
//!   same-site-origin rules), browsing context groups, deterministic process
//!   **keys as strings**, and capability-transfer checks integrated with the
//!   existing checker.
//! * Process capability attestations: deny-by-default, process-key-bound
//!   operation grants with typed denial reasons and string-based checks for
//!   decoded IPC requests.
//!
//! ### Documented simplifications (honest scope)
//!
//! * The registrable-domain computation is **not** the Public Suffix List; see
//!   [`origin::registrable_domain`].
//! * CSP enforcement covers the listed directives and source expressions
//!   only, with simplified port/scheme matching; see the [`csp`] module docs.
//! * Hash *comparison* is implemented; hash *computation* is not.
//! * Capability tokens are plain data, not cryptographically unforgeable;
//!   integrity and IPC sender authentication are the caller's responsibility.
//!
//! ### Explicit non-goals (nothing here is claimed as implemented)
//!
//! * **No OS sandboxing or enforcement** of any kind: no process spawning,
//!   no seccomp/jails/AppContainer, no OS capability enforcement. Site
//!   isolation here produces *decisions and string keys as data* only.
//! * **No certificate validation**, TLS, or HTTPS trust-chain checking.
//! * No full CSP spec conformance, report-only mode, report delivery, or
//!   level-3 features (`trusted-types`, `upgrade-insecure-requests`, etc.).
//! * No full Public Suffix List and no IDNA/punycode conversion. Opaque
//!   origins are *labeled* in [`site_isolation`] but not parsed; [`Origin`]
//!   still requires a tuple origin.
//! * No network integration: this crate never blocks an actual request.

#![forbid(unsafe_code)]

pub mod attestation;
pub mod capability;
pub mod csp;
pub mod origin;
pub mod site_isolation;

pub use attestation::{AttestationDecision, AttestationDeny, ProcessCapabilityAttestation};
pub use capability::{
    Capability, CapabilityChecker, CheckResult, DenyReason, IpcRequest, Operation, OriginScope,
};
pub use csp::{
    parse, parse_strict, CheckContext, Decision, Directive, HashAlgorithm, HostSource, Policy,
    PortMatcher, ResourceSource, ResourceType, SourceExpression, Violation, ViolationReason,
    ViolationSource,
};
pub use origin::{
    default_port, registrable_domain, same_origin, same_site, site_key, Origin, OriginError,
};
pub use site_isolation::{
    is_sensitive_scheme, BrowsingContextGroup, IsolationDecision, IsolationReason, OpaqueReason,
    OriginKey, ProcessKey, ProcessKeyError, SiteInstance, SiteIsolationPolicy, TransferDecision,
    TransferDeny,
};
