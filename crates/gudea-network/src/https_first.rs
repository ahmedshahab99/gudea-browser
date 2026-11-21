//! HTTPS-first navigation policy: a deterministic upgrade/fallback decision
//! table with no network I/O and no TLS implementation.
//!
//! **Status: Implemented and tested** for the decision logic. The actual
//! TLS stack remains *Planned* (see the crate docs): this module decides
//! *which* scheme a request should use, it does not establish connections.
//!
//! # Policy modes
//!
//! * [`HttpsFirstMode::Disabled`] — never upgrade and never fall back; http
//!   URLs stay http.
//! * [`HttpsFirstMode::Optional`] — try HTTPS first for an http URL; on a
//!   **CONNECT failure** (TCP/TLS handshake failure) retry over HTTP. Other
//!   failure classes do not permit a downgrade.
//! * [`HttpsFirstMode::Always`] — upgrade http URLs to HTTPS and fail closed
//!   if the HTTPS connection fails; no HTTP fallback, ever.
//!
//! # Deterministic rules (in evaluation order)
//!
//! 1. A non-HTTP(S) scheme is left untouched.
//! 2. An explicit `https://` URL is never downgraded, in any mode.
//! 3. Local hosts (`localhost`, `*.localhost`, any `127.*` literal, `::1`)
//!    are exempt from upgrading, in any mode.
//! 4. The mode and the attempt state decide the outcome (see [`decide`]).
//!
//! Only [`Attempt::ConnectFailed`] enables the Optional-mode fallback; a
//! failure after the connection was established never downgrades the URL.

/// The HTTPS-first policy setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HttpsFirstMode {
    Disabled,
    Optional,
    Always,
}

/// What is known about the previous attempt for this URL.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Attempt {
    /// First attempt: no connection has failed yet.
    Initial,
    /// The HTTPS connection attempt failed while connecting (TCP/TLS).
    ConnectFailed,
    /// A failure that happened after CONNECT succeeded (e.g. an HTTP-level
    /// error or a timeout). This never enables an HTTP fallback.
    NonConnectFailure,
}

/// What the caller should do next.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UpgradeAction {
    /// Use plain HTTP: no upgrade, or an allowed fallback to HTTP.
    Http,
    /// Use HTTPS: an upgrade of an http URL, or keeping an explicit HTTPS URL.
    Https,
    /// Do not issue a request: HTTPS was required and no fallback is allowed.
    FailClosed,
    /// Leave the URL alone (a non-HTTP scheme).
    Unchanged,
}

/// Why [`decide`] produced its action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DecisionReason {
    UnsupportedScheme,
    AlreadySecure,
    LocalhostExempt,
    PolicyDisabled,
    Upgrade,
    ConnectFailureFallback,
    NoFallback,
}

/// An HTTPS-first decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Decision {
    pub action: UpgradeAction,
    pub reason: DecisionReason,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scheme {
    Http,
    Https,
    Other,
}

fn scheme_of(url: &str) -> Scheme {
    let Some(idx) = url.find("://") else {
        return Scheme::Other;
    };
    let Some(prefix) = url.get(..idx) else {
        return Scheme::Other;
    };
    if prefix.eq_ignore_ascii_case("http") {
        Scheme::Http
    } else if prefix.eq_ignore_ascii_case("https") {
        Scheme::Https
    } else {
        Scheme::Other
    }
}

/// Extract the host from a URL authority (dropping userinfo and port).
/// Bracketed IPv6 literals are kept inside their brackets.
fn host_of(url: &str) -> Option<&str> {
    let idx = url.find("://")?;
    let rest = url.get(idx + 3..)?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let authority = authority
        .rsplit_once('@')
        .map(|(_, host)| host)
        .unwrap_or(authority);
    let host = if authority.starts_with('[') {
        let end = authority.find(']')?;
        &authority[..=end]
    } else {
        authority.split(':').next()?
    };
    if host.is_empty() {
        None
    } else {
        Some(host)
    }
}

/// Is this host a loopback/local name that must never be upgraded?
pub fn is_local_host(host: &str) -> bool {
    let bare = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host)
        .to_ascii_lowercase();
    if bare == "localhost" || bare.ends_with(".localhost") || bare == "::1" {
        return true;
    }
    if let Some(rest) = bare.strip_prefix("127.") {
        return !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit() || b == b'.');
    }
    false
}

/// Decide the next action for `url` under `mode` and `attempt`.
///
/// The function is pure: it never touches the network or the clock, and the
/// same inputs always produce the same [`Decision`].
pub fn decide(mode: HttpsFirstMode, url: &str, attempt: Attempt) -> Decision {
    let decision = |action, reason| Decision { action, reason };

    match scheme_of(url) {
        Scheme::Other => {
            return decision(UpgradeAction::Unchanged, DecisionReason::UnsupportedScheme)
        }
        Scheme::Https => return decision(UpgradeAction::Https, DecisionReason::AlreadySecure),
        Scheme::Http => {}
    }
    if host_of(url).is_some_and(is_local_host) {
        return decision(UpgradeAction::Http, DecisionReason::LocalhostExempt);
    }
    match mode {
        HttpsFirstMode::Disabled => decision(UpgradeAction::Http, DecisionReason::PolicyDisabled),
        HttpsFirstMode::Always => match attempt {
            Attempt::Initial => decision(UpgradeAction::Https, DecisionReason::Upgrade),
            Attempt::ConnectFailed | Attempt::NonConnectFailure => {
                decision(UpgradeAction::FailClosed, DecisionReason::NoFallback)
            }
        },
        HttpsFirstMode::Optional => match attempt {
            Attempt::Initial => decision(UpgradeAction::Https, DecisionReason::Upgrade),
            Attempt::ConnectFailed => {
                decision(UpgradeAction::Http, DecisionReason::ConnectFailureFallback)
            }
            Attempt::NonConnectFailure => {
                decision(UpgradeAction::FailClosed, DecisionReason::NoFallback)
            }
        },
    }
}

/// Rewrite an `http://` URL to `https://`, preserving the authority, port,
/// path, query and fragment byte-for-byte. `None` for any other scheme.
pub fn rewrite_to_https(url: &str) -> Option<String> {
    let idx = url.find("://")?;
    let prefix = url.get(..idx)?;
    if !prefix.eq_ignore_ascii_case("http") {
        return None;
    }
    Some(format!("https://{}", url.get(idx + 3..)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    const REMOTE_HTTP: &str = "http://example.com/a?b=1#frag";

    #[test]
    fn disabled_never_upgrades_or_falls_back() {
        for attempt in [
            Attempt::Initial,
            Attempt::ConnectFailed,
            Attempt::NonConnectFailure,
        ] {
            let d = decide(HttpsFirstMode::Disabled, REMOTE_HTTP, attempt);
            assert_eq!(d.action, UpgradeAction::Http);
            assert_eq!(d.reason, DecisionReason::PolicyDisabled);
        }
    }

    #[test]
    fn always_upgrades_the_initial_http_attempt() {
        let d = decide(HttpsFirstMode::Always, REMOTE_HTTP, Attempt::Initial);
        assert_eq!(d.action, UpgradeAction::Https);
        assert_eq!(d.reason, DecisionReason::Upgrade);
    }

    #[test]
    fn always_fails_closed_after_any_failure() {
        for attempt in [Attempt::ConnectFailed, Attempt::NonConnectFailure] {
            let d = decide(HttpsFirstMode::Always, REMOTE_HTTP, attempt);
            assert_eq!(d.action, UpgradeAction::FailClosed);
            assert_eq!(d.reason, DecisionReason::NoFallback);
        }
    }

    #[test]
    fn optional_upgrades_the_initial_attempt() {
        let d = decide(HttpsFirstMode::Optional, REMOTE_HTTP, Attempt::Initial);
        assert_eq!(d.action, UpgradeAction::Https);
        assert_eq!(d.reason, DecisionReason::Upgrade);
    }

    #[test]
    fn optional_falls_back_only_after_connect_failure() {
        let d = decide(
            HttpsFirstMode::Optional,
            REMOTE_HTTP,
            Attempt::ConnectFailed,
        );
        assert_eq!(d.action, UpgradeAction::Http);
        assert_eq!(d.reason, DecisionReason::ConnectFailureFallback);
    }

    #[test]
    fn optional_never_falls_back_after_other_failures() {
        let d = decide(
            HttpsFirstMode::Optional,
            REMOTE_HTTP,
            Attempt::NonConnectFailure,
        );
        assert_eq!(d.action, UpgradeAction::FailClosed);
        assert_eq!(d.reason, DecisionReason::NoFallback);
    }

    #[test]
    fn localhost_is_exempt_in_every_mode() {
        for mode in [
            HttpsFirstMode::Disabled,
            HttpsFirstMode::Optional,
            HttpsFirstMode::Always,
        ] {
            for url in [
                "http://localhost/x",
                "http://LOCALHOST:8080/x",
                "http://api.localhost/x",
                "http://127.0.0.1/x",
                "http://127.10.0.1:9/x",
                "http://[::1]:8443/x",
            ] {
                let d = decide(mode, url, Attempt::Initial);
                assert_eq!(d.action, UpgradeAction::Http, "{url}");
                assert_eq!(d.reason, DecisionReason::LocalhostExempt, "{url}");
            }
        }
    }

    #[test]
    fn lookalike_local_hosts_are_not_exempt() {
        for url in [
            "http://localhost.example.com/x",
            "http://notlocalhost/x",
            "http://127.0.0.1.evil.test/x",
            "http://example.com/x",
        ] {
            let d = decide(HttpsFirstMode::Always, url, Attempt::Initial);
            assert_eq!(d.action, UpgradeAction::Https, "{url}");
            assert_ne!(d.reason, DecisionReason::LocalhostExempt, "{url}");
        }
    }

    #[test]
    fn userinfo_and_port_do_not_hide_the_host() {
        let d = decide(
            HttpsFirstMode::Always,
            "http://user:pass@localhost:8080/x",
            Attempt::Initial,
        );
        assert_eq!(d.reason, DecisionReason::LocalhostExempt);
        let d = decide(
            HttpsFirstMode::Always,
            "http://user:pass@example.com:8080/x",
            Attempt::Initial,
        );
        assert_eq!(d.reason, DecisionReason::Upgrade);
    }

    #[test]
    fn explicit_https_is_never_downgraded() {
        for mode in [
            HttpsFirstMode::Disabled,
            HttpsFirstMode::Optional,
            HttpsFirstMode::Always,
        ] {
            for attempt in [
                Attempt::Initial,
                Attempt::ConnectFailed,
                Attempt::NonConnectFailure,
            ] {
                let d = decide(mode, "https://example.com/a", attempt);
                assert_eq!(d.action, UpgradeAction::Https);
                assert_eq!(d.reason, DecisionReason::AlreadySecure);
            }
        }
    }

    #[test]
    fn non_http_schemes_are_left_untouched() {
        for url in ["ftp://example.com/a", "data:text/plain,hi", "about:blank"] {
            let d = decide(HttpsFirstMode::Always, url, Attempt::Initial);
            assert_eq!(d.action, UpgradeAction::Unchanged);
            assert_eq!(d.reason, DecisionReason::UnsupportedScheme);
        }
    }

    #[test]
    fn rewrite_preserves_everything_after_the_scheme() {
        assert_eq!(
            rewrite_to_https("HTTP://User:pass@Example.COM:8080/a/b?x=1#f").as_deref(),
            Some("https://User:pass@Example.COM:8080/a/b?x=1#f")
        );
        assert_eq!(
            rewrite_to_https("http://example.com").as_deref(),
            Some("https://example.com")
        );
    }

    #[test]
    fn rewrite_rejects_non_http_schemes() {
        assert_eq!(rewrite_to_https("https://example.com/a"), None);
        assert_eq!(rewrite_to_https("ftp://example.com/a"), None);
        assert_eq!(rewrite_to_https("http:example.com"), None);
    }

    #[test]
    fn decision_table_is_explicit() {
        // Rows: (mode, initial, connect-failed, non-connect-failure) actions
        // for a remote http URL. This pins the full 3x3 decision table.
        let table = [
            (
                HttpsFirstMode::Disabled,
                UpgradeAction::Http,
                UpgradeAction::Http,
                UpgradeAction::Http,
            ),
            (
                HttpsFirstMode::Optional,
                UpgradeAction::Https,
                UpgradeAction::Http,
                UpgradeAction::FailClosed,
            ),
            (
                HttpsFirstMode::Always,
                UpgradeAction::Https,
                UpgradeAction::FailClosed,
                UpgradeAction::FailClosed,
            ),
        ];
        for (mode, initial, connect, other) in table {
            assert_eq!(decide(mode, REMOTE_HTTP, Attempt::Initial).action, initial);
            assert_eq!(
                decide(mode, REMOTE_HTTP, Attempt::ConnectFailed).action,
                connect
            );
            assert_eq!(
                decide(mode, REMOTE_HTTP, Attempt::NonConnectFailure).action,
                other
            );
        }
    }

    #[test]
    fn local_host_helper_is_case_insensitive() {
        assert!(is_local_host("LOCALHOST"));
        assert!(is_local_host("[::1]"));
        assert!(is_local_host("127.0.0.1"));
        assert!(!is_local_host("example.com"));
        assert!(!is_local_host("localhost.example.com"));
    }
}
