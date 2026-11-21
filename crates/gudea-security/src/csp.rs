//! Content Security Policy parsing and enforcement **data model**.
//!
//! This module parses a useful subset of CSP and answers allow/deny questions
//! about resource loads. It is a policy engine: it does **not** fetch
//! resources, run scripts, or intercept the network.
//!
//! ## Supported directives
//!
//! `default-src`, `script-src`, `style-src`, `img-src`, `connect-src`,
//! `object-src` and `base-uri`. Directive names and keywords are ASCII
//! case-insensitive. Unknown directives are preserved as data in
//! [`Policy::unknown_directives`] and ignored for enforcement (as browsers
//! do). Duplicate directives keep the first occurrence.
//!
//! ## Supported source expressions
//!
//! * `'none'`, `'self'`, `'unsafe-inline'`, `*`
//! * scheme sources such as `https:`
//! * host sources such as `example.com`, `*.example.com`,
//!   `https://example.com:8443`, `example.com:*`, with optional path (paths
//!   are accepted and ignored)
//! * nonce sources `'nonce-<value>'`
//! * hash sources `'sha256-<base64>'`, `'sha384-…'`, `'sha512-…'`
//! * `'unsafe-eval'` and `'strict-dynamic'` are **recorded but not enforced**;
//!   evaluating script execution is out of scope for this data model.
//!
//! ## Enforcement rules implemented
//!
//! * Specific fetch directives take precedence; `default-src` is the fallback
//!   only when the specific directive is absent. No source-list union is
//!   performed.
//! * An absent directive (including `base-uri`) means "unrestricted": the
//!   decision is [`Decision::Allow`] with `directive: None`. In particular,
//!   `base-uri` does **not** fall back to `default-src`.
//! * Inline resources are allowed only by a matching nonce, a matching hash,
//!   or `'unsafe-inline'`. URL sources never allow an inline resource.
//! * A hash source is compared to the caller-supplied hash strings; this
//!   crate **never computes hashes** and has no dependency on a crypto
//!   library.
//! * `'none'` contributes no allowed sources, so a list containing only
//!   `'none'` blocks everything.
//! * A scheme-less host source matches the document's scheme or its secure
//!   upgrade (`http`→`https`, `ws`→`wss`); an omitted port matches the
//!   resource's own default port. These are documented simplifications of
//!   the CSP matching algorithm, not a complete implementation of it.
//!
//! ## Honest scope / non-goals
//!
//! * No hashing, no random nonce generation, no CSP level-3 features such as
//!   `trusted-types`, `require-trusted-types-for`, `upgrade-insecure-requests`
//!   enforcement, `'report-sample'`, or report sending (`report-uri` /
//!   `report-to`). Violations are returned as data only.
//! * No sandboxing is performed here. `Content-Security-Policy-Report-Only`
//!   semantics, navigation checks and worker inheritance are out of scope.
//! * This is not a claim of full CSP spec conformance; it is a small,
//!   well-tested subset suitable for an engine's policy data layer.

use std::collections::BTreeMap;
use std::fmt;

use crate::origin::{default_port, same_origin, Origin};

/// The kind of resource being checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ResourceType {
    /// A classic or module script (`script-src`).
    Script,
    /// A stylesheet (`style-src`).
    Style,
    /// An image (`img-src`).
    Image,
    /// A fetch/XHR/WebSocket connection (`connect-src`).
    Connect,
    /// A plugin object (`object-src`).
    Object,
}

impl ResourceType {
    /// Stable lowercase name of the resource type.
    pub fn as_str(self) -> &'static str {
        match self {
            ResourceType::Script => "script",
            ResourceType::Style => "style",
            ResourceType::Image => "image",
            ResourceType::Connect => "connect",
            ResourceType::Object => "object",
        }
    }
}

/// A CSP directive understood by this module.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Directive {
    /// Fallback for fetch directives.
    DefaultSrc,
    /// Scripts.
    ScriptSrc,
    /// Stylesheets.
    StyleSrc,
    /// Images.
    ImgSrc,
    /// Network connections.
    ConnectSrc,
    /// Plugin objects.
    ObjectSrc,
    /// `<base>` element URIs (a document directive; no `default-src` fallback).
    BaseUri,
}

impl Directive {
    /// Canonical CSP spelling (e.g. `script-src`).
    pub fn as_str(self) -> &'static str {
        match self {
            Directive::DefaultSrc => "default-src",
            Directive::ScriptSrc => "script-src",
            Directive::StyleSrc => "style-src",
            Directive::ImgSrc => "img-src",
            Directive::ConnectSrc => "connect-src",
            Directive::ObjectSrc => "object-src",
            Directive::BaseUri => "base-uri",
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        match name {
            "default-src" => Some(Directive::DefaultSrc),
            "script-src" => Some(Directive::ScriptSrc),
            "style-src" => Some(Directive::StyleSrc),
            "img-src" => Some(Directive::ImgSrc),
            "connect-src" => Some(Directive::ConnectSrc),
            "object-src" => Some(Directive::ObjectSrc),
            "base-uri" => Some(Directive::BaseUri),
            _ => None,
        }
    }

    fn for_resource(resource_type: ResourceType) -> Option<Self> {
        match resource_type {
            ResourceType::Script => Some(Directive::ScriptSrc),
            ResourceType::Style => Some(Directive::StyleSrc),
            ResourceType::Image => Some(Directive::ImgSrc),
            ResourceType::Connect => Some(Directive::ConnectSrc),
            ResourceType::Object => Some(Directive::ObjectSrc),
        }
    }
}

impl fmt::Display for Directive {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Hash algorithms recognized in hash source expressions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum HashAlgorithm {
    /// SHA-256.
    Sha256,
    /// SHA-384.
    Sha384,
    /// SHA-512.
    Sha512,
}

impl HashAlgorithm {
    /// CSP prefix for this algorithm (e.g. `sha256`).
    pub fn as_str(self) -> &'static str {
        match self {
            HashAlgorithm::Sha256 => "sha256",
            HashAlgorithm::Sha384 => "sha384",
            HashAlgorithm::Sha512 => "sha512",
        }
    }
}

/// Port matching in a host source expression.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PortMatcher {
    /// No port was specified: match the resource's own scheme default port.
    Unspecified,
    /// Any port is accepted (`:*`).
    Any,
    /// One or two accepted ports (the CSP two-value form is treated as a set).
    Values(Vec<u16>),
}

/// A CSP host source expression.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostSource {
    /// Explicit scheme, or `None` when the scheme is inherited from the
    /// document.
    pub scheme: Option<String>,
    /// Lowercase host without a trailing dot.
    pub host: String,
    /// Port matcher described in [`PortMatcher`].
    pub port: PortMatcher,
    /// Whether a leading `*.` was present (subdomains only, not the apex).
    pub wildcard_subdomains: bool,
}

/// A parsed CSP source expression.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceExpression {
    /// `'none'` — contributes no allowed sources.
    None,
    /// `'self'` — exact same-origin with the protected document.
    SelfSource,
    /// `'unsafe-inline'` — allows inline content.
    UnsafeInline,
    /// `'unsafe-eval'` — recorded only; **not enforced** here.
    UnsafeEval,
    /// `'strict-dynamic'` — recorded only; **not enforced** here.
    StrictDynamic,
    /// `*` — matches any URL that can be parsed into an origin.
    Wildcard,
    /// A scheme source such as `https:`.
    Scheme(String),
    /// A host source such as `*.example.com:8443`.
    Host(HostSource),
    /// A nonce source; the stored value excludes the `'nonce-` prefix.
    Nonce(String),
    /// A hash source; the stored value excludes the `'sha256-` prefix.
    Hash(HashAlgorithm, String),
}

/// A parse problem found in a policy. Parsing is lenient: bad expressions are
/// skipped and recorded here so the rest of the policy still works.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CspParseError {
    /// A directive segment contained only whitespace (reported for
    /// completeness; empty segments are normally skipped).
    EmptyDirective,
    /// A source expression was not recognized.
    InvalidSourceExpression {
        /// Directive name.
        directive: String,
        /// Offending token.
        value: String,
    },
    /// A port in a host source was malformed.
    InvalidPort {
        /// Directive name.
        directive: String,
        /// Offending token.
        value: String,
    },
}

impl fmt::Display for CspParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CspParseError::EmptyDirective => f.write_str("empty CSP directive"),
            CspParseError::InvalidSourceExpression { directive, value } => {
                write!(f, "{}: invalid source expression {:?}", directive, value)
            }
            CspParseError::InvalidPort { directive, value } => {
                write!(f, "{}: invalid port in {:?}", directive, value)
            }
        }
    }
}

impl std::error::Error for CspParseError {}

/// A parsed Content Security Policy.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Policy {
    directives: BTreeMap<Directive, Vec<SourceExpression>>,
    errors: Vec<CspParseError>,
    unknown_directives: Vec<String>,
}

impl Policy {
    /// The source expressions of a directive, if present.
    pub fn sources(&self, directive: Directive) -> Option<&[SourceExpression]> {
        self.directives.get(&directive).map(|v| v.as_slice())
    }

    /// Whether a directive is present (even with an empty source list).
    pub fn has_directive(&self, directive: Directive) -> bool {
        self.directives.contains_key(&directive)
    }

    /// Non-fatal parse problems encountered while parsing.
    pub fn errors(&self) -> &[CspParseError] {
        &self.errors
    }

    /// Names of ignored (unknown) directives, in encounter order.
    pub fn unknown_directives(&self) -> &[String] {
        &self.unknown_directives
    }

    /// Checks a resource load against this policy.
    pub fn check(&self, ctx: &CheckContext<'_>) -> Decision {
        let specific = Directive::for_resource(ctx.resource_type);
        let (directive, sources) =
            match specific.and_then(|d| self.directives.get(&d).map(|s| (d, s.as_slice()))) {
                Some(found) => found,
                None => match self.directives.get(&Directive::DefaultSrc) {
                    Some(s) => (Directive::DefaultSrc, s.as_slice()),
                    None => {
                        return Decision::Allow {
                            directive: None,
                            source: None,
                        }
                    }
                },
            };
        match evaluate(
            sources,
            ctx.source,
            ctx.nonce,
            ctx.hashes,
            ctx.document_origin,
        ) {
            Some(source) => Decision::Allow {
                directive: Some(directive),
                source: Some(source.clone()),
            },
            None => Decision::Block(Violation {
                directive,
                resource_type: Some(ctx.resource_type),
                source: owned_source(ctx.source),
                reason: if matches!(ctx.source, ResourceSource::Url(url) if Origin::parse(url).is_err())
                {
                    ViolationReason::InvalidUrl
                } else {
                    ViolationReason::NoMatchingSource
                },
            }),
        }
    }

    /// Checks a `<base>` URI against `base-uri`.
    ///
    /// `base-uri` has no `default-src` fallback and does not accept inline
    /// content, nonces or hashes; only `'none'`, `'self'`, `*`, scheme and host
    /// sources are meaningful here.
    pub fn check_base_uri(&self, url: &str, document: &Origin) -> Decision {
        let sources = match self.directives.get(&Directive::BaseUri) {
            Some(s) => s.as_slice(),
            None => {
                return Decision::Allow {
                    directive: None,
                    source: None,
                }
            }
        };
        let origin = Origin::parse(url).ok();
        let matched = sources.iter().find(|source| match source {
            SourceExpression::None
            | SourceExpression::UnsafeInline
            | SourceExpression::UnsafeEval
            | SourceExpression::StrictDynamic
            | SourceExpression::Nonce(_)
            | SourceExpression::Hash(..) => false,
            SourceExpression::SelfSource => {
                origin.as_ref().map_or(false, |o| same_origin(document, o))
            }
            SourceExpression::Wildcard => origin.is_some(),
            SourceExpression::Scheme(s) => origin.as_ref().map_or(false, |o| &o.scheme() == s),
            SourceExpression::Host(h) => origin
                .as_ref()
                .map_or(false, |o| host_source_allows(h, o, document)),
        });
        match matched {
            Some(source) => Decision::Allow {
                directive: Some(Directive::BaseUri),
                source: Some(source.clone()),
            },
            None => Decision::Block(Violation {
                directive: Directive::BaseUri,
                resource_type: None,
                source: ViolationSource::Url(url.to_string()),
                reason: if origin.is_none() {
                    ViolationReason::InvalidUrl
                } else {
                    ViolationReason::NoMatchingSource
                },
            }),
        }
    }
}

/// Lenient CSP parse: recognized directives and sources are kept, bad tokens
/// are recorded in [`Policy::errors`] and skipped.
pub fn parse(input: &str) -> Policy {
    let mut policy = Policy::default();
    for segment in input.split(';') {
        let segment = segment.trim();
        if segment.is_empty() {
            continue;
        }
        let mut tokens = segment.split_whitespace();
        let name = match tokens.next() {
            Some(name) => name.to_ascii_lowercase(),
            None => {
                policy.errors.push(CspParseError::EmptyDirective);
                continue;
            }
        };
        let directive = match Directive::from_name(&name) {
            Some(d) => d,
            None => {
                policy.unknown_directives.push(name);
                continue;
            }
        };
        if policy.directives.contains_key(&directive) {
            // CSP keeps the first occurrence of a directive.
            continue;
        }
        let mut sources = Vec::new();
        for token in tokens {
            match parse_source(token) {
                Ok(source) => sources.push(source),
                Err(kind) => {
                    let error = match kind {
                        SourceParseError::Invalid => CspParseError::InvalidSourceExpression {
                            directive: name.clone(),
                            value: token.to_string(),
                        },
                        SourceParseError::InvalidPort => CspParseError::InvalidPort {
                            directive: name.clone(),
                            value: token.to_string(),
                        },
                    };
                    policy.errors.push(error);
                }
            }
        }
        policy.directives.insert(directive, sources);
    }
    policy
}

/// Strict CSP parse: any malformed source expression becomes an error and no
/// policy is returned.
pub fn parse_strict(input: &str) -> Result<Policy, CspParseError> {
    let policy = parse(input);
    match policy.errors.first() {
        Some(error) => Err(error.clone()),
        None => Ok(policy),
    }
}

/// Builds the caller-supplied hash string expected by nonce/hash checks, e.g.
/// `sha256-ABC...`. This crate never computes the digest itself.
pub fn hash_string(algorithm: HashAlgorithm, value: &str) -> String {
    format!("{}-{}", algorithm.as_str(), value)
}

/// The resource under test.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResourceSource<'a> {
    /// An externally loaded URL, parsed into an origin for matching.
    Url(&'a str),
    /// Inline content; matched only by nonce, hash or `'unsafe-inline'`.
    Inline,
}

/// Inputs to [`Policy::check`].
#[derive(Clone, Copy, Debug)]
pub struct CheckContext<'a> {
    /// What is being loaded.
    pub resource_type: ResourceType,
    /// Where it comes from (URL or inline content).
    pub source: ResourceSource<'a>,
    /// Nonce attached to inline content, if any.
    pub nonce: Option<&'a str>,
    /// Precomputed hash strings, e.g. `sha256-ABC...`.
    pub hashes: &'a [String],
    /// Origin of the protected document (defines `'self'`).
    pub document_origin: &'a Origin,
}

/// Why a resource was blocked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViolationReason {
    /// The source list existed but nothing in it matched.
    NoMatchingSource,
    /// The resource URL could not be parsed into an origin.
    InvalidUrl,
}

/// Where the blocked resource came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ViolationSource {
    /// The resource URL.
    Url(String),
    /// Inline content.
    Inline,
}

/// A reported CSP violation (data only; nothing is sent anywhere).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Violation {
    /// The directive that was enforced.
    pub directive: Directive,
    /// The resource type, or `None` for a `base-uri` check.
    pub resource_type: Option<ResourceType>,
    /// The blocked resource.
    pub source: ViolationSource,
    /// Why it was blocked.
    pub reason: ViolationReason,
}

/// Result of an enforcement check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    /// The load is allowed. `directive` is `None` when no applicable
    /// directive existed, and `source` is the matching expression.
    Allow {
        /// Directive that made the decision, if any.
        directive: Option<Directive>,
        /// Source expression that matched, if any.
        source: Option<SourceExpression>,
    },
    /// The load is blocked; the violation is returned as data.
    Block(Violation),
}

impl Decision {
    /// Whether the decision allows the load.
    pub fn is_allowed(&self) -> bool {
        matches!(self, Decision::Allow { .. })
    }

    /// Whether the decision blocks the load.
    pub fn is_blocked(&self) -> bool {
        matches!(self, Decision::Block(_))
    }
}

#[derive(Clone, Copy, Debug)]
enum SourceParseError {
    Invalid,
    InvalidPort,
}

fn parse_source(token: &str) -> Result<SourceExpression, SourceParseError> {
    if token.is_empty() {
        return Err(SourceParseError::Invalid);
    }
    let lower = token.to_ascii_lowercase();
    match lower.as_str() {
        "'none'" => return Ok(SourceExpression::None),
        "'self'" => return Ok(SourceExpression::SelfSource),
        "'unsafe-inline'" => return Ok(SourceExpression::UnsafeInline),
        "'unsafe-eval'" => return Ok(SourceExpression::UnsafeEval),
        "'strict-dynamic'" => return Ok(SourceExpression::StrictDynamic),
        "*" => return Ok(SourceExpression::Wildcard),
        _ => {}
    }
    if lower.starts_with("'nonce-") && lower.ends_with('\'') {
        let value = &token[7..token.len() - 1];
        if value.is_empty() || value.contains(char::is_whitespace) {
            return Err(SourceParseError::Invalid);
        }
        return Ok(SourceExpression::Nonce(value.to_string()));
    }
    for (prefix, algorithm) in [
        ("'sha256-", HashAlgorithm::Sha256),
        ("'sha384-", HashAlgorithm::Sha384),
        ("'sha512-", HashAlgorithm::Sha512),
    ] {
        if lower.starts_with(prefix) && lower.ends_with('\'') {
            let value = &token[prefix.len()..token.len() - 1];
            if value.is_empty() || value.contains(char::is_whitespace) {
                return Err(SourceParseError::Invalid);
            }
            return Ok(SourceExpression::Hash(algorithm, value.to_string()));
        }
    }
    // Scheme source: `https:`.
    if let Some(scheme) = lower.strip_suffix(':') {
        if !scheme.is_empty()
            && scheme
                .chars()
                .next()
                .map_or(false, |c| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        {
            return Ok(SourceExpression::Scheme(scheme.to_string()));
        }
    }
    parse_host_source(token)
}

fn parse_host_source(token: &str) -> Result<SourceExpression, SourceParseError> {
    let (scheme, rest) = match token.find("://") {
        Some(i) => (Some(token[..i].to_ascii_lowercase()), &token[i + 3..]),
        None => (None, token),
    };
    if let Some(s) = scheme.as_deref() {
        if s.is_empty() || !s.chars().next().map_or(false, |c| c.is_ascii_alphabetic()) {
            return Err(SourceParseError::Invalid);
        }
    }
    let authority = rest.split('/').next().unwrap_or(rest);
    if authority.is_empty() {
        return Err(SourceParseError::Invalid);
    }
    let (host_part, port_spec) = if let Some(inner) = authority.strip_prefix('[') {
        let end = inner.find(']').ok_or(SourceParseError::Invalid)?;
        let host = &inner[..end];
        let tail = &inner[end + 1..];
        let port = if tail.is_empty() {
            None
        } else {
            Some(tail.strip_prefix(':').ok_or(SourceParseError::Invalid)?)
        };
        (host, port)
    } else {
        match authority.find(':') {
            Some(i) => (&authority[..i], Some(&authority[i + 1..])),
            None => (authority, None),
        }
    };
    let mut host = host_part.trim_end_matches('.').to_ascii_lowercase();
    let wildcard_subdomains = if let Some(rest) = host.strip_prefix("*.") {
        host = rest.to_string();
        true
    } else {
        false
    };
    if host == "*" {
        // `http://*` and `*` are both simplified to a scheme/wildcard source.
        return Ok(match scheme {
            Some(s) => SourceExpression::Scheme(s),
            None => SourceExpression::Wildcard,
        });
    }
    if host.is_empty()
        || !host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':'))
    {
        return Err(SourceParseError::Invalid);
    }
    let port = match port_spec {
        None => PortMatcher::Unspecified,
        Some(spec) => parse_port_spec(spec)?,
    };
    Ok(SourceExpression::Host(HostSource {
        scheme,
        host,
        port,
        wildcard_subdomains,
    }))
}

fn parse_port_spec(spec: &str) -> Result<PortMatcher, SourceParseError> {
    if spec.is_empty() {
        return Err(SourceParseError::InvalidPort);
    }
    if spec == "*" {
        return Ok(PortMatcher::Any);
    }
    let parts: Vec<&str> = spec.split(':').collect();
    if parts.len() > 2 {
        return Err(SourceParseError::InvalidPort);
    }
    let mut values = Vec::new();
    for part in parts {
        if part.is_empty() || !part.chars().all(|c| c.is_ascii_digit()) {
            return Err(SourceParseError::InvalidPort);
        }
        let value = part
            .parse::<u16>()
            .map_err(|_| SourceParseError::InvalidPort)?;
        values.push(value);
    }
    Ok(PortMatcher::Values(values))
}

fn evaluate<'a>(
    sources: &'a [SourceExpression],
    source: ResourceSource<'_>,
    nonce: Option<&str>,
    hashes: &[String],
    document: &Origin,
) -> Option<&'a SourceExpression> {
    match source {
        ResourceSource::Inline => sources.iter().find(|expr| match expr {
            SourceExpression::Nonce(value) => nonce == Some(value.as_str()),
            SourceExpression::Hash(algorithm, value) => {
                let expected = hash_string(*algorithm, value);
                hashes.iter().any(|h| h == &expected)
            }
            SourceExpression::UnsafeInline => true,
            _ => false,
        }),
        ResourceSource::Url(url) => {
            let origin = Origin::parse(url).ok()?;
            sources
                .iter()
                .find(|expr| source_allows_url(expr, &origin, document))
        }
    }
}

fn source_allows_url(expr: &SourceExpression, resource: &Origin, document: &Origin) -> bool {
    match expr {
        SourceExpression::None
        | SourceExpression::UnsafeInline
        | SourceExpression::UnsafeEval
        | SourceExpression::StrictDynamic
        | SourceExpression::Nonce(_)
        | SourceExpression::Hash(..) => false,
        SourceExpression::SelfSource => same_origin(document, resource),
        SourceExpression::Wildcard => true,
        SourceExpression::Scheme(scheme) => &resource.scheme() == scheme,
        SourceExpression::Host(host) => host_source_allows(host, resource, document),
    }
}

fn host_source_allows(host: &HostSource, resource: &Origin, document: &Origin) -> bool {
    // Scheme: explicit, or inherited/upgrade from the document.
    match host.scheme.as_deref() {
        Some(scheme) => {
            if resource.scheme() != scheme {
                return false;
            }
        }
        None => {
            let upgraded = match document.scheme() {
                "http" => Some("https"),
                "ws" => Some("wss"),
                _ => None,
            };
            if resource.scheme() != document.scheme()
                && !upgraded.map_or(false, |s| s == resource.scheme())
            {
                return false;
            }
        }
    }
    // Host: exact or subdomain-only wildcard.
    let resource_host = resource.host();
    if host.wildcard_subdomains {
        // `*.example.com` matches subdomains only, never the apex itself.
        if resource_host == host.host || !resource_host.ends_with(&format!(".{}", host.host)) {
            return false;
        }
    } else if resource_host != host.host {
        return false;
    }
    // Port.
    match &host.port {
        PortMatcher::Any => true,
        PortMatcher::Unspecified => resource.port() == default_port(resource.scheme()),
        PortMatcher::Values(values) => values.iter().any(|port| resource.port() == Some(*port)),
    }
}

fn owned_source(source: ResourceSource<'_>) -> ViolationSource {
    match source {
        ResourceSource::Url(url) => ViolationSource::Url(url.to_string()),
        ResourceSource::Inline => ViolationSource::Inline,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document() -> Origin {
        Origin::parse("https://example.com/app").unwrap()
    }

    fn context<'a>(
        resource_type: ResourceType,
        source: ResourceSource<'a>,
        nonce: Option<&'a str>,
        hashes: &'a [String],
        doc: &'a Origin,
    ) -> CheckContext<'a> {
        CheckContext {
            resource_type,
            source,
            nonce,
            hashes,
            document_origin: doc,
        }
    }

    #[test]
    fn parses_all_supported_directives_and_sources() {
        let policy = parse(
            "default-src 'none'; script-src 'self' https://cdn.example.com:8443; \
             style-src 'unsafe-inline' 'nonce-abc' 'sha256-DEF'; img-src *.example.com; \
             connect-src wss:; object-src; base-uri 'self'",
        );
        assert!(policy.errors().is_empty());
        assert!(policy.unknown_directives().is_empty());
        assert!(policy.has_directive(Directive::ObjectSrc));
        assert_eq!(
            policy.sources(Directive::ScriptSrc),
            Some(
                &[
                    SourceExpression::SelfSource,
                    SourceExpression::Host(HostSource {
                        scheme: Some("https".to_string()),
                        host: "cdn.example.com".to_string(),
                        port: PortMatcher::Values(vec![8443]),
                        wildcard_subdomains: false,
                    }),
                ][..]
            )
        );
        assert_eq!(
            policy.sources(Directive::ImgSrc),
            Some(
                &[SourceExpression::Host(HostSource {
                    scheme: None,
                    host: "example.com".to_string(),
                    port: PortMatcher::Unspecified,
                    wildcard_subdomains: true,
                })][..]
            )
        );
    }

    #[test]
    fn records_unknown_directives_and_duplicate_directives() {
        let policy = parse("report-uri /csp; script-src 'self'; script-src 'none'");
        assert_eq!(policy.unknown_directives(), &["report-uri"]);
        assert_eq!(
            policy.sources(Directive::ScriptSrc),
            Some(&[SourceExpression::SelfSource][..])
        );
    }

    #[test]
    fn lenient_parse_records_bad_tokens_strict_parse_errors() {
        let policy = parse("script-src 'self' example.com:notaport %%%");
        assert_eq!(policy.errors().len(), 2);
        assert!(matches!(
            policy.errors()[0],
            CspParseError::InvalidPort { .. }
        ));
        assert!(matches!(
            policy.check(&context(
                ResourceType::Script,
                ResourceSource::Url("https://example.com/x"),
                None,
                &[],
                &document(),
            )),
            Decision::Allow { .. }
        ));
        assert!(parse_strict("script-src example.com:notaport").is_err());
        assert!(parse_strict("script-src 'self'").is_ok());
    }

    #[test]
    fn no_policy_allows_everything() {
        let policy = parse("");
        let decision = policy.check(&context(
            ResourceType::Script,
            ResourceSource::Url("https://anything.test/x.js"),
            None,
            &[],
            &document(),
        ));
        assert_eq!(
            decision,
            Decision::Allow {
                directive: None,
                source: None
            }
        );
    }

    #[test]
    fn default_src_is_fallback_for_resources() {
        let policy = parse("default-src 'self'");
        let decision = policy.check(&context(
            ResourceType::Image,
            ResourceSource::Url("https://example.com/logo.png"),
            None,
            &[],
            &document(),
        ));
        assert!(matches!(
            decision,
            Decision::Allow {
                directive: Some(Directive::DefaultSrc),
                source: Some(SourceExpression::SelfSource),
            }
        ));
    }

    #[test]
    fn specific_directive_replaces_default_src_without_union() {
        let policy = parse("default-src 'self'; script-src 'none'");
        assert!(policy
            .check(&context(
                ResourceType::Script,
                ResourceSource::Url("https://example.com/a.js"),
                None,
                &[],
                &document(),
            ))
            .is_blocked());
        assert!(policy
            .check(&context(
                ResourceType::Image,
                ResourceSource::Url("https://example.com/a.png"),
                None,
                &[],
                &document(),
            ))
            .is_allowed());
    }

    #[test]
    fn none_source_blocks_everything() {
        let policy = parse("default-src 'none'");
        let decision = policy.check(&context(
            ResourceType::Connect,
            ResourceSource::Url("https://example.com/api"),
            None,
            &[],
            &document(),
        ));
        assert!(decision.is_blocked());
        assert!(matches!(
            decision,
            Decision::Block(Violation {
                directive: Directive::DefaultSrc,
                reason: ViolationReason::NoMatchingSource,
                ..
            })
        ));
    }

    #[test]
    fn self_source_allows_same_origin_only() {
        let policy = parse("script-src 'self'");
        let doc = document();
        assert!(policy
            .check(&context(
                ResourceType::Script,
                ResourceSource::Url("https://example.com/a.js"),
                None,
                &[],
                &doc,
            ))
            .is_allowed());
        assert!(policy
            .check(&context(
                ResourceType::Script,
                ResourceSource::Url("https://cdn.example.com/a.js"),
                None,
                &[],
                &doc,
            ))
            .is_blocked());
    }

    #[test]
    fn host_source_allows_exact_host_and_ignores_path() {
        let policy = parse("script-src https://cdn.example.com/app/a.js");
        assert!(policy
            .check(&context(
                ResourceType::Script,
                ResourceSource::Url("https://cdn.example.com/other/b.js"),
                None,
                &[],
                &document(),
            ))
            .is_allowed());
        assert!(policy
            .check(&context(
                ResourceType::Script,
                ResourceSource::Url("https://evil.test/a.js"),
                None,
                &[],
                &document(),
            ))
            .is_blocked());
    }

    #[test]
    fn wildcard_subdomain_matches_subdomains_but_not_apex() {
        let policy = parse("img-src *.example.com");
        let doc = document();
        assert!(policy
            .check(&context(
                ResourceType::Image,
                ResourceSource::Url("https://a.b.example.com/x.png"),
                None,
                &[],
                &doc,
            ))
            .is_allowed());
        assert!(policy
            .check(&context(
                ResourceType::Image,
                ResourceSource::Url("https://example.com/x.png"),
                None,
                &[],
                &doc,
            ))
            .is_blocked());
    }

    #[test]
    fn scheme_and_star_sources_behave_as_documented() {
        let policy = parse("connect-src wss:");
        assert!(policy
            .check(&context(
                ResourceType::Connect,
                ResourceSource::Url("wss://chat.example.com/socket"),
                None,
                &[],
                &document(),
            ))
            .is_allowed());
        assert!(policy
            .check(&context(
                ResourceType::Connect,
                ResourceSource::Url("https://chat.example.com/socket"),
                None,
                &[],
                &document(),
            ))
            .is_blocked());
        let star = parse("connect-src *");
        assert!(star
            .check(&context(
                ResourceType::Connect,
                ResourceSource::Url("https://anywhere.test/api"),
                None,
                &[],
                &document(),
            ))
            .is_allowed());
    }

    #[test]
    fn port_expressions_are_enforced() {
        let policy = parse("connect-src https://api.example.com:8443");
        let doc = document();
        assert!(policy
            .check(&context(
                ResourceType::Connect,
                ResourceSource::Url("https://api.example.com:8443/v1"),
                None,
                &[],
                &doc,
            ))
            .is_allowed());
        assert!(policy
            .check(&context(
                ResourceType::Connect,
                ResourceSource::Url("https://api.example.com/v1"),
                None,
                &[],
                &doc,
            ))
            .is_blocked());
        let any_port = parse("connect-src https://api.example.com:*");
        assert!(any_port
            .check(&context(
                ResourceType::Connect,
                ResourceSource::Url("https://api.example.com:9999/v1"),
                None,
                &[],
                &doc,
            ))
            .is_allowed());
    }

    #[test]
    fn scheme_less_host_source_allows_secure_upgrade() {
        let policy = parse("script-src cdn.example.com");
        let http_doc = Origin::parse("http://example.com").unwrap();
        assert!(policy
            .check(&context(
                ResourceType::Script,
                ResourceSource::Url("https://cdn.example.com/a.js"),
                None,
                &[],
                &http_doc,
            ))
            .is_allowed());
        assert!(policy
            .check(&context(
                ResourceType::Script,
                ResourceSource::Url("http://cdn.example.com/a.js"),
                None,
                &[],
                &http_doc,
            ))
            .is_allowed());
    }

    #[test]
    fn nonce_allows_inline_script_only_when_it_matches() {
        let policy = parse("script-src 'nonce-abc123'");
        let doc = document();
        assert!(policy
            .check(&context(
                ResourceType::Script,
                ResourceSource::Inline,
                Some("abc123"),
                &[],
                &doc,
            ))
            .is_allowed());
        assert!(policy
            .check(&context(
                ResourceType::Script,
                ResourceSource::Inline,
                Some("wrong"),
                &[],
                &doc,
            ))
            .is_blocked());
        assert!(policy
            .check(&context(
                ResourceType::Script,
                ResourceSource::Url("https://example.com/a.js"),
                None,
                &[],
                &doc,
            ))
            .is_blocked());
    }

    #[test]
    fn hash_allows_inline_script_only_when_it_matches() {
        let policy = parse("script-src 'sha256-ABC'");
        let doc = document();
        let hashes = vec![hash_string(HashAlgorithm::Sha256, "ABC")];
        assert!(policy
            .check(&context(
                ResourceType::Script,
                ResourceSource::Inline,
                None,
                &hashes,
                &doc,
            ))
            .is_allowed());
        let wrong = vec![hash_string(HashAlgorithm::Sha256, "DEF")];
        assert!(policy
            .check(&context(
                ResourceType::Script,
                ResourceSource::Inline,
                None,
                &wrong,
                &doc,
            ))
            .is_blocked());
        let wrong_algorithm = vec![hash_string(HashAlgorithm::Sha384, "ABC")];
        assert!(policy
            .check(&context(
                ResourceType::Script,
                ResourceSource::Inline,
                None,
                &wrong_algorithm,
                &doc,
            ))
            .is_blocked());
    }

    #[test]
    fn unsafe_inline_allows_inline_but_url_sources_do_not() {
        let policy = parse("style-src 'unsafe-inline'");
        let doc = document();
        assert!(policy
            .check(&context(
                ResourceType::Style,
                ResourceSource::Inline,
                None,
                &[],
                &doc,
            ))
            .is_allowed());
        let url_only = parse("style-src https://example.com");
        assert!(url_only
            .check(&context(
                ResourceType::Style,
                ResourceSource::Inline,
                None,
                &[],
                &doc,
            ))
            .is_blocked());
    }

    #[test]
    fn base_uri_has_no_default_src_fallback() {
        let with_default = parse("default-src 'self'");
        let doc = document();
        assert!(with_default
            .check_base_uri("https://evil.test/", &doc)
            .is_allowed()); // no base-uri directive => unrestricted
        let with_base = parse("default-src 'self'; base-uri 'self'");
        assert!(with_base
            .check_base_uri("https://example.com/", &doc)
            .is_allowed());
        assert!(with_base
            .check_base_uri("https://evil.test/", &doc)
            .is_blocked());
        let none = parse("base-uri 'none'");
        assert!(none
            .check_base_uri("https://example.com/", &doc)
            .is_blocked());
    }

    #[test]
    fn violations_carry_resource_and_directive_data() {
        let policy = parse("default-src 'self'");
        let decision = policy.check(&context(
            ResourceType::Object,
            ResourceSource::Url("data:application/x,abc"),
            None,
            &[],
            &document(),
        ));
        match decision {
            Decision::Block(violation) => {
                assert_eq!(violation.directive, Directive::DefaultSrc);
                assert_eq!(violation.resource_type, Some(ResourceType::Object));
                assert_eq!(
                    violation.source,
                    ViolationSource::Url("data:application/x,abc".to_string())
                );
                assert_eq!(violation.reason, ViolationReason::InvalidUrl);
            }
            other => panic!("expected a block, got {:?}", other),
        }
    }

    #[test]
    fn recorded_only_keywords_are_parsed_but_do_not_grant_access() {
        let policy = parse("script-src 'unsafe-eval' 'strict-dynamic' 'unsafe-inline'");
        assert_eq!(policy.errors(), &[]);
        assert!(policy
            .sources(Directive::ScriptSrc)
            .unwrap()
            .contains(&SourceExpression::UnsafeEval));
        assert!(policy
            .sources(Directive::ScriptSrc)
            .unwrap()
            .contains(&SourceExpression::StrictDynamic));
        let doc = document();
        assert!(policy
            .check(&context(
                ResourceType::Script,
                ResourceSource::Url("https://evil.test/a.js"),
                None,
                &[],
                &doc,
            ))
            .is_blocked());
    }
}
