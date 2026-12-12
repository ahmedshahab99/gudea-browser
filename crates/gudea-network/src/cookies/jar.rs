//! Cookie storage: the RFC 6265 §5.3 storage model and §5.4 retrieval.
//!
//! **Status: Implemented and tested.** The jar is per-host (keyed by
//! cookie-domain), distinguishes persistent from session cookies, evicts
//! expired cookies, preserves creation time on replacement (needed for the
//! §5.4 ordering), and generates request cookie strings with domain-match
//! and path-match rules.

use std::collections::BTreeMap;
use std::time::SystemTime;

use super::{
    default_path, domain_matches, expiry_at, is_public_suffix, parse_set_cookie, path_matches,
    Cookie, CookieError, SameSite, SameSiteContext, SetCookie,
};

/// Result of storing a `Set-Cookie` value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoreOutcome {
    /// A new cookie was created.
    Stored,
    /// An existing cookie (same name, domain, path) was updated; its
    /// creation time is preserved (§5.4 ordering).
    Replaced,
    /// The cookie expired at creation (`Max-Age` ≤ 0 or a past `Expires`);
    /// any matching cookie was removed and nothing was stored (§5.3).
    Removed,
}

/// An RFC 6265 cookie jar: per-host storage with expiry eviction.
#[derive(Debug, Clone, Default)]
pub struct CookieJar {
    /// Keyed by cookie-domain (lower case), value = cookies in creation
    /// order.
    hosts: BTreeMap<String, Vec<Cookie>>,
}

impl CookieJar {
    /// An empty jar.
    pub fn new() -> Self {
        CookieJar {
            hosts: BTreeMap::new(),
        }
    }

    /// Total number of stored cookies.
    pub fn len(&self) -> usize {
        self.hosts.values().map(|v| v.len()).sum()
    }

    /// True when the jar holds no cookies.
    pub fn is_empty(&self) -> bool {
        self.hosts.values().all(|v| v.is_empty())
    }

    /// Store one `Set-Cookie` string for a request to `request_host` at
    /// `request_path`, applying the full RFC 6265 §5.3 storage model
    /// (and the `__Host-`/`__Secure-` prefix rules).
    pub fn store_set_cookie(
        &mut self,
        request_host: &str,
        request_path: &str,
        is_secure_context: bool,
        set_cookie: &str,
        now: SystemTime,
    ) -> Result<StoreOutcome, CookieError> {
        let parsed = parse_set_cookie(set_cookie)?;
        self.set_cookie(request_host, request_path, is_secure_context, &parsed, now)
    }

    /// Store an already-parsed `Set-Cookie` value (RFC 6265 §5.3).
    pub fn set_cookie(
        &mut self,
        request_host: &str,
        request_path: &str,
        is_secure_context: bool,
        set: &SetCookie,
        now: SystemTime,
    ) -> Result<StoreOutcome, CookieError> {
        // RFC 6265bis §5.6 name-prefix rules.
        let lower_name = set.name.to_ascii_lowercase();
        if lower_name.starts_with("__secure-") {
            if !(set.secure && is_secure_context) {
                return Err(CookieError::InvalidPrefix {
                    name: set.name.clone(),
                });
            }
        } else if lower_name.starts_with("__host-")
            && !(set.secure
                && is_secure_context
                && set.domain.is_none()
                && set.path.as_deref() == Some("/"))
        {
            return Err(CookieError::InvalidPrefix {
                name: set.name.clone(),
            });
        }

        // RFC 6265bis: SameSite=None requires the Secure attribute; modern
        // browsers reject the cookie outright otherwise. This is an
        // attribute-combination check (not a transport check): a `Secure`
        // cookie may still be *set* over http, as before, it just will not
        // be *sent* over http. Rejection happens before any replacement or
        // deletion, so an existing cookie is left untouched.
        if set.same_site == Some(SameSite::None) && !set.secure {
            return Err(CookieError::SameSiteNoneWithoutSecure);
        }

        // §5.3 steps 5-6: Domain attribute handling.
        let (domain, host_only) = match &set.domain {
            Some(d) => {
                if is_public_suffix(d) && !request_host.eq_ignore_ascii_case(d) {
                    return Err(CookieError::PublicSuffixDomain);
                }
                if !domain_matches(request_host, d) {
                    return Err(CookieError::DomainMismatch);
                }
                (d.to_ascii_lowercase(), false)
            }
            None => (request_host.to_ascii_lowercase(), true),
        };

        // §5.3 step 7: Path attribute handling.
        let path = match &set.path {
            Some(p) if p.starts_with('/') => p.clone(),
            _ => default_path(request_path),
        };

        // §5.3 step 3: expiry at creation time ("Max-Age beats Expires").
        let (persistent, expires_at) = expiry_at(set, now);
        if let Some(expiry) = expires_at {
            if expiry <= now {
                // Already expired: remove any matching cookie, store none.
                self.remove_exact(&set.name, &domain, &path);
                return Ok(StoreOutcome::Removed);
            }
        }

        let bucket = self.hosts.entry(domain.clone()).or_default();
        if let Some(existing) = bucket
            .iter_mut()
            .find(|c| c.name == set.name && c.domain == domain && c.path == path)
        {
            // §5.3 step 11: replace, preserving the creation time.
            existing.value = set.value.clone();
            existing.persistent = persistent;
            existing.expires_at = expires_at;
            existing.secure = set.secure;
            existing.http_only = set.http_only;
            existing.same_site = set.same_site;
            existing.last_access_time = now;
            return Ok(StoreOutcome::Replaced);
        }
        bucket.push(Cookie {
            name: set.name.clone(),
            value: set.value.clone(),
            domain,
            host_only,
            path,
            persistent,
            expires_at,
            secure: set.secure,
            http_only: set.http_only,
            same_site: set.same_site,
            creation_time: now,
            last_access_time: now,
        });
        Ok(StoreOutcome::Stored)
    }

    /// Cookies to send to `host` + `path`, in RFC 6265 §5.4 order (longer
    /// paths first, then earlier creation time). Expired cookies and
    /// `Secure` cookies over insecure requests are excluded.
    ///
    /// This legacy entry point has no initiator information, so it
    /// delegates with a same-site [`SameSiteContext`] (see
    /// [`CookieJar::cookies_for_request_in_context`]): every cookie passes
    /// the `SameSite` layer, which preserves the pre-enforcement behaviour
    /// for existing callers. Callers that know the initiating site should
    /// use the contextful API.
    pub fn cookies_for_request(
        &self,
        scheme_is_secure: bool,
        host: &str,
        path: &str,
        now: SystemTime,
    ) -> Vec<Cookie> {
        self.cookies_for_request_in_context(
            scheme_is_secure,
            host,
            path,
            now,
            SameSiteContext::same_site(),
        )
    }

    /// Like [`CookieJar::cookies_for_request`], additionally applying the
    /// RFC 6265bis `SameSite` policy for `context` (see
    /// [`SameSiteContext`]): `Strict` is never sent cross-site, `Lax` (and
    /// an absent attribute, which enforces as `Lax`) is sent cross-site
    /// only for top-level GET navigations, and `None` is always sent. The
    /// `Secure`/domain/path/expiry rules apply unchanged in every context.
    pub fn cookies_for_request_in_context(
        &self,
        scheme_is_secure: bool,
        host: &str,
        path: &str,
        now: SystemTime,
        context: SameSiteContext,
    ) -> Vec<Cookie> {
        let mut selected: Vec<Cookie> = Vec::new();
        for bucket in self.hosts.values() {
            for cookie in bucket {
                if !cookie_matches(cookie, scheme_is_secure, host, path, now) {
                    continue;
                }
                if !context.allows(cookie.effective_same_site()) {
                    continue;
                }
                selected.push(cookie.clone());
            }
        }
        selected.sort_by(|a, b| {
            b.path
                .len()
                .cmp(&a.path.len())
                .then_with(|| a.creation_time.cmp(&b.creation_time))
        });
        selected
    }

    /// The `Cookie:` header value for a request (§5.4), or `None` when no
    /// cookie matches. Delegates with a same-site [`SameSiteContext`]
    /// (documented assumption: callers using this entry point have no
    /// initiator context; see [`CookieJar::cookie_header_in_context`]).
    pub fn cookie_header(
        &self,
        scheme_is_secure: bool,
        host: &str,
        path: &str,
        now: SystemTime,
    ) -> Option<String> {
        self.cookie_header_in_context(
            scheme_is_secure,
            host,
            path,
            now,
            SameSiteContext::same_site(),
        )
    }

    /// The `Cookie:` header value for a request in `context` (§5.4 plus
    /// the `SameSite` policy for that context), or `None` when no cookie
    /// matches.
    pub fn cookie_header_in_context(
        &self,
        scheme_is_secure: bool,
        host: &str,
        path: &str,
        now: SystemTime,
        context: SameSiteContext,
    ) -> Option<String> {
        let cookies =
            self.cookies_for_request_in_context(scheme_is_secure, host, path, now, context);
        if cookies.is_empty() {
            return None;
        }
        Some(
            cookies
                .iter()
                .map(|c| format!("{}={}", c.name, c.value))
                .collect::<Vec<_>>()
                .join("; "),
        )
    }

    /// Remove cookies whose expiry has passed; returns how many were
    /// removed.
    pub fn evict_expired(&mut self, now: SystemTime) -> usize {
        let mut removed = 0;
        self.hosts.retain(|_, bucket| {
            let before = bucket.len();
            bucket.retain(|c| match c.expires_at {
                Some(expiry) => expiry > now,
                None => true,
            });
            removed += before - bucket.len();
            !bucket.is_empty()
        });
        removed
    }

    /// Remove all session cookies (no `Max-Age`/`Expires`); returns how
    /// many were removed.
    pub fn evict_session_cookies(&mut self) -> usize {
        let mut removed = 0;
        self.hosts.retain(|_, bucket| {
            let before = bucket.len();
            bucket.retain(|c| c.persistent);
            removed += before - bucket.len();
            !bucket.is_empty()
        });
        removed
    }

    /// Iterate all stored cookies (per-host order).
    pub fn iter(&self) -> impl Iterator<Item = &Cookie> {
        self.hosts.values().flat_map(|v| v.iter())
    }

    fn remove_exact(&mut self, name: &str, domain: &str, path: &str) {
        if let Some(bucket) = self.hosts.get_mut(domain) {
            bucket.retain(|c| !(c.name == name && c.path == path));
            if bucket.is_empty() {
                self.hosts.remove(domain);
            }
        }
    }
}

/// RFC 6265 §5.4 `cookie-matches` (domain/path/`Secure`/expiry; the
/// `SameSite` layer is applied by the caller via
/// [`SameSiteContext::allows`], and `HttpOnly` enforcement against script
/// access remains a separate policy layer).
fn cookie_matches(
    cookie: &Cookie,
    scheme_is_secure: bool,
    host: &str,
    path: &str,
    now: SystemTime,
) -> bool {
    let domain_ok = if cookie.host_only {
        host.eq_ignore_ascii_case(&cookie.domain)
    } else {
        domain_matches(host, &cookie.domain)
    };
    domain_ok
        && path_matches(path, &cookie.path)
        && (!cookie.secure || scheme_is_secure)
        && match cookie.expires_at {
            Some(expiry) => now < expiry,
            None => true,
        }
}
