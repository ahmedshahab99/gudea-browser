//! A resolver *facade*: hosts file → cache → caller-supplied system lookup.
//!
//! **This is not a DNS protocol implementation.** There is no UDP/TCP DNS
//! wire format, no DNS-over-TLS/HTTPS, no EDNS and no real CNAME lookup on the
//! network. The final step delegates to [`std::net::ToSocketAddrs`] by
//! default, or to an injected [`SystemResolver`] in tests. CNAME chains come
//! exclusively from a caller-supplied [`CnameTable`] and are data, not answers
//! obtained from a server.
//!
//! Timeouts are likewise data: [`TimeoutMetadata`] records a caller-supplied
//! budget and elapsed time, and an exhausted budget blocks only the system
//! lookup (local hosts/cache data remains available). No timer or clock is
//! read here.

use std::collections::HashSet;
use std::fmt;
use std::io;
use std::net::{IpAddr, ToSocketAddrs};
use std::time::{Duration, SystemTime};

use super::cache::{DnsCache, DnsCacheStatus, NegativeReason};
use super::hosts::{normalize_name, HostsFile};

/// Default TTL for positive answers.
pub const DEFAULT_POSITIVE_TTL: Duration = Duration::from_secs(60);
/// Default TTL for negative answers.
pub const DEFAULT_NEGATIVE_TTL: Duration = Duration::from_secs(30);
/// Default timeout budget recorded in metadata.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(5);
/// Default maximum number of CNAME hops followed.
pub const DEFAULT_CNAME_DEPTH: usize = 16;
/// Port used when the caller does not care (IP extraction only).
pub const DEFAULT_PORT: u16 = 0;

/// Why a host name was rejected before any lookup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NameError {
    Empty,
    TooLong,
    LabelTooLong,
    EmptyLabel,
    InvalidCharacter(char),
}

/// Validate an already-normalized name. IP literals are handled by the
/// resolver before this is called.
fn validate_name(name: &str) -> Result<(), NameError> {
    if name.is_empty() {
        return Err(NameError::Empty);
    }
    if name.len() > 253 {
        return Err(NameError::TooLong);
    }
    for label in name.split('.') {
        if label.is_empty() {
            return Err(NameError::EmptyLabel);
        }
        if label.len() > 63 {
            return Err(NameError::LabelTooLong);
        }
        for ch in label.chars() {
            if !(ch.is_ascii_alphanumeric() || ch == '-' || ch == '_') {
                return Err(NameError::InvalidCharacter(ch));
            }
        }
    }
    Ok(())
}

/// A CNAME chain taken from a supplied table. The chain includes the starting
/// name and terminates at the first name with no alias entry, or at the point
/// where a cycle/depth limit was detected.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CnameChain {
    pub start: String,
    pub nodes: Vec<String>,
    pub terminal: String,
    pub cycle: bool,
    pub truncated: bool,
}

impl CnameChain {
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub fn terminal(&self) -> &str {
        &self.terminal
    }
}

/// A caller-supplied alias → target table. No DNS queries are performed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CnameTable {
    aliases: std::collections::HashMap<String, String>,
}

impl CnameTable {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, alias: impl AsRef<str>, target: impl AsRef<str>) -> &mut Self {
        self.aliases.insert(
            normalize_name(alias.as_ref()),
            normalize_name(target.as_ref()),
        );
        self
    }

    /// Parse lines of `alias target`, with `#` comments and blank lines.
    pub fn parse(table: &str) -> Self {
        let mut out = Self::new();
        for line in table.lines() {
            let line = line.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let mut parts = line.split_whitespace();
            if let (Some(alias), Some(target)) = (parts.next(), parts.next()) {
                out.insert(alias, target);
            }
        }
        out
    }

    pub fn get(&self, alias: &str) -> Option<&str> {
        self.aliases.get(&normalize_name(alias)).map(String::as_str)
    }

    pub fn len(&self) -> usize {
        self.aliases.len()
    }

    pub fn is_empty(&self) -> bool {
        self.aliases.is_empty()
    }

    /// Follow aliases from `name` for at most `max_depth` hops.
    pub fn follow(&self, name: &str, max_depth: usize) -> CnameChain {
        let start = normalize_name(name);
        let mut nodes = vec![start.clone()];
        let mut current = start.clone();
        let mut seen: HashSet<String> = HashSet::new();
        seen.insert(start.clone());
        let mut next = self.aliases.get(&current).cloned();
        let mut cycle = false;

        for _ in 0..max_depth {
            match next {
                None => break,
                Some(raw) => {
                    let target = normalize_name(&raw);
                    nodes.push(target.clone());
                    if !seen.insert(target.clone()) {
                        cycle = true;
                        current = target;
                        next = None;
                        break;
                    }
                    current = target;
                    next = self.aliases.get(&current).cloned();
                }
            }
        }
        CnameChain {
            start,
            nodes,
            terminal: current,
            cycle,
            truncated: next.is_some(),
        }
    }
}

/// Where an answer came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ResolveSource {
    /// The host was already an IP literal; no resolution was needed.
    Literal,
    /// A first-party hosts-table entry.
    Hosts,
    /// A positive or negative cached answer.
    Cache,
    /// The caller-supplied system resolver.
    System,
}

/// Timeout information as data. Nothing here starts a timer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeoutMetadata {
    pub budget: Duration,
    pub elapsed: Duration,
    pub remaining: Duration,
    pub exhausted: bool,
}

impl TimeoutMetadata {
    pub fn new(budget: Duration, elapsed: Duration) -> Self {
        let exhausted = elapsed >= budget;
        let remaining = if exhausted {
            Duration::ZERO
        } else {
            budget - elapsed
        };
        TimeoutMetadata {
            budget,
            elapsed,
            remaining,
            exhausted,
        }
    }
}

/// A successful resolution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolveResult {
    /// Normalized name that was requested.
    pub host: String,
    /// CNAME terminal (also the cache key).
    pub terminal: String,
    /// Canonical name reported to the caller.
    pub canonical: String,
    /// Deduplicated addresses.
    pub addresses: Vec<IpAddr>,
    pub source: ResolveSource,
    pub cname_chain: CnameChain,
    pub timeout: TimeoutMetadata,
}

/// Typed failures for [`Resolver::resolve`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolveError {
    InvalidName {
        host: String,
        reason: NameError,
    },
    NotFound {
        host: String,
        source: ResolveSource,
    },
    Timeout {
        host: String,
        metadata: TimeoutMetadata,
    },
    System {
        host: String,
        message: String,
    },
}

impl fmt::Display for ResolveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ResolveError::InvalidName { host, reason } => {
                write!(f, "invalid host name {host:?}: {reason:?}")
            }
            ResolveError::NotFound { host, source } => {
                write!(f, "host {host:?} not found (source: {source:?})")
            }
            ResolveError::Timeout { host, metadata } => write!(
                f,
                "resolution of {host:?} exceeded its {:?} budget (elapsed {:?})",
                metadata.budget, metadata.elapsed
            ),
            ResolveError::System { host, message } => {
                write!(f, "system resolution of {host:?} failed: {message}")
            }
        }
    }
}

impl std::error::Error for ResolveError {}

/// Failure reported by a [`SystemResolver`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SystemResolveError {
    Io(String),
    NoAddresses,
}

impl From<io::Error> for SystemResolveError {
    fn from(error: io::Error) -> Self {
        SystemResolveError::Io(error.to_string())
    }
}

/// The final lookup step. Implemented by [`StdSystemResolver`] and by injected
/// test doubles.
pub trait SystemResolver {
    fn resolve(&mut self, host: &str, port: u16) -> Result<Vec<IpAddr>, SystemResolveError>;
}

/// The default system resolver, backed by `ToSocketAddrs`. This is the only
/// component that asks the OS to resolve a name.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StdSystemResolver;

impl SystemResolver for StdSystemResolver {
    fn resolve(&mut self, host: &str, port: u16) -> Result<Vec<IpAddr>, SystemResolveError> {
        let addrs: Vec<IpAddr> = (host, port)
            .to_socket_addrs()?
            .map(|socket| socket.ip())
            .collect();
        if addrs.is_empty() {
            Err(SystemResolveError::NoAddresses)
        } else {
            Ok(addrs)
        }
    }
}

/// Adapt a closure into a [`SystemResolver`].
pub struct FnSystemResolver<F>(pub F);

impl<F> SystemResolver for FnSystemResolver<F>
where
    F: FnMut(&str, u16) -> Result<Vec<IpAddr>, SystemResolveError>,
{
    fn resolve(&mut self, host: &str, port: u16) -> Result<Vec<IpAddr>, SystemResolveError> {
        (self.0)(host, port)
    }
}

/// Per-call resolution parameters. Every value is supplied by the caller;
/// none is discovered from the environment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolveOptions {
    pub port: u16,
    pub now: SystemTime,
    pub timeout: Duration,
    pub elapsed: Duration,
    pub positive_ttl: Duration,
    pub negative_ttl: Duration,
}

impl ResolveOptions {
    /// Options pinned to `now`, with the crate defaults and no elapsed time.
    pub fn fixed(now: SystemTime) -> Self {
        ResolveOptions {
            port: DEFAULT_PORT,
            now,
            timeout: DEFAULT_TIMEOUT,
            elapsed: Duration::ZERO,
            positive_ttl: DEFAULT_POSITIVE_TTL,
            negative_ttl: DEFAULT_NEGATIVE_TTL,
        }
    }
}

/// A first-party resolver facade combining hosts table, cache and an injected
/// system lookup. No DNS protocol is implemented here.
pub struct Resolver {
    hosts: HostsFile,
    cache: DnsCache,
    cnames: CnameTable,
    system: Box<dyn SystemResolver>,
    positive_ttl: Duration,
    negative_ttl: Duration,
    timeout: Duration,
    max_cname_depth: usize,
}

impl fmt::Debug for Resolver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Resolver")
            .field("hosts", &self.hosts)
            .field("cache", &self.cache)
            .field("cnames", &self.cnames)
            .field("system", &"<injected>")
            .field("positive_ttl", &self.positive_ttl)
            .field("negative_ttl", &self.negative_ttl)
            .field("timeout", &self.timeout)
            .field("max_cname_depth", &self.max_cname_depth)
            .finish()
    }
}

impl Resolver {
    /// Use the OS resolver (`ToSocketAddrs`) as the final step.
    pub fn new(hosts: HostsFile, cache: DnsCache) -> Self {
        Self::with_system(hosts, cache, StdSystemResolver)
    }

    pub fn with_system<S: SystemResolver + 'static>(
        hosts: HostsFile,
        cache: DnsCache,
        system: S,
    ) -> Self {
        Resolver {
            hosts,
            cache,
            cnames: CnameTable::new(),
            system: Box::new(system),
            positive_ttl: DEFAULT_POSITIVE_TTL,
            negative_ttl: DEFAULT_NEGATIVE_TTL,
            timeout: DEFAULT_TIMEOUT,
            max_cname_depth: DEFAULT_CNAME_DEPTH,
        }
    }

    /// Inject a closure as the final lookup step (deterministic tests).
    pub fn with_fn<F>(hosts: HostsFile, cache: DnsCache, lookup: F) -> Self
    where
        F: FnMut(&str, u16) -> Result<Vec<IpAddr>, SystemResolveError> + 'static,
    {
        Self::with_system(hosts, cache, FnSystemResolver(lookup))
    }

    pub fn with_cname_table(mut self, table: CnameTable) -> Self {
        self.cnames = table;
        self
    }

    pub fn with_positive_ttl(mut self, ttl: Duration) -> Self {
        self.positive_ttl = ttl;
        self
    }

    pub fn with_negative_ttl(mut self, ttl: Duration) -> Self {
        self.negative_ttl = ttl;
        self
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn with_max_cname_depth(mut self, depth: usize) -> Self {
        self.max_cname_depth = depth;
        self
    }

    pub fn hosts(&self) -> &HostsFile {
        &self.hosts
    }

    pub fn hosts_mut(&mut self) -> &mut HostsFile {
        &mut self.hosts
    }

    pub fn cache(&self) -> &DnsCache {
        &self.cache
    }

    pub fn cache_mut(&mut self) -> &mut DnsCache {
        &mut self.cache
    }

    pub fn cname_table(&self) -> &CnameTable {
        &self.cnames
    }

    pub fn cname_table_mut(&mut self) -> &mut CnameTable {
        &mut self.cnames
    }

    /// Resolve with the resolver's defaults and no elapsed time.
    pub fn resolve(&mut self, host: &str, now: SystemTime) -> Result<ResolveResult, ResolveError> {
        self.resolve_with(host, ResolveOptions::fixed(now))
    }

    /// Resolve with explicit, fully injected parameters.
    pub fn resolve_with(
        &mut self,
        host: &str,
        options: ResolveOptions,
    ) -> Result<ResolveResult, ResolveError> {
        let requested = normalize_name(host);

        // IP literals need no lookup and no validation of DNS label rules.
        if let Ok(ip) = requested.parse::<IpAddr>() {
            let chain = CnameChain {
                start: requested.clone(),
                nodes: vec![requested.clone()],
                terminal: requested.clone(),
                cycle: false,
                truncated: false,
            };
            return Ok(ResolveResult {
                host: requested.clone(),
                terminal: requested.clone(),
                canonical: requested,
                addresses: vec![ip],
                source: ResolveSource::Literal,
                cname_chain: chain,
                timeout: TimeoutMetadata::new(options.timeout, options.elapsed),
            });
        }

        if let Err(reason) = validate_name(&requested) {
            return Err(ResolveError::InvalidName {
                host: requested,
                reason,
            });
        }

        let timeout = TimeoutMetadata::new(options.timeout, options.elapsed);
        let chain = self.cnames.follow(&requested, self.max_cname_depth);
        let terminal = normalize_name(chain.terminal());

        // 1. First-party hosts table.
        if let Some(entry) = self.hosts.entry(&terminal) {
            if !entry.addresses.is_empty() {
                let mut addresses = entry.addresses.to_vec();
                dedup_preserving_order(&mut addresses);
                return Ok(ResolveResult {
                    host: requested,
                    terminal,
                    canonical: entry.canonical.clone(),
                    addresses,
                    source: ResolveSource::Hosts,
                    cname_chain: chain,
                    timeout,
                });
            }
        }

        // 2. Cache (positive or negative).
        match self.cache.get(&terminal, options.now) {
            DnsCacheStatus::HitPositive(entry) => {
                let canonical = entry.canonical.unwrap_or_else(|| terminal.clone());
                return Ok(ResolveResult {
                    host: requested,
                    terminal,
                    canonical,
                    addresses: entry.addresses,
                    source: ResolveSource::Cache,
                    cname_chain: chain,
                    timeout,
                });
            }
            DnsCacheStatus::HitNegative(_) => {
                return Err(ResolveError::NotFound {
                    host: requested,
                    source: ResolveSource::Cache,
                });
            }
            DnsCacheStatus::Miss | DnsCacheStatus::Expired => {}
        }

        // 3. Only the system step is subject to the timeout budget. Hosts and
        // cache lookups are local data, not I/O.
        if timeout.exhausted {
            return Err(ResolveError::Timeout {
                host: requested,
                metadata: timeout,
            });
        }

        match self.system.resolve(&terminal, options.port) {
            Ok(addresses) => {
                let mut addresses = addresses;
                dedup_preserving_order(&mut addresses);
                if addresses.is_empty() {
                    self.cache.insert_negative(
                        &terminal,
                        NegativeReason::NoAddresses,
                        options.negative_ttl,
                        options.now,
                    );
                    return Err(ResolveError::NotFound {
                        host: requested,
                        source: ResolveSource::System,
                    });
                }
                self.cache.insert_positive(
                    &terminal,
                    addresses.clone(),
                    Some(terminal.clone()),
                    options.positive_ttl,
                    options.now,
                );
                Ok(ResolveResult {
                    host: requested,
                    terminal: terminal.clone(),
                    canonical: terminal,
                    addresses,
                    source: ResolveSource::System,
                    cname_chain: chain,
                    timeout,
                })
            }
            Err(SystemResolveError::NoAddresses) => {
                self.cache.insert_negative(
                    &terminal,
                    NegativeReason::NotFound,
                    options.negative_ttl,
                    options.now,
                );
                Err(ResolveError::NotFound {
                    host: requested,
                    source: ResolveSource::System,
                })
            }
            Err(SystemResolveError::Io(message)) => Err(ResolveError::System {
                host: requested,
                message,
            }),
        }
    }

    /// Adapt this resolver into a [`crate::fetch::FetchSession`] hook pinned
    /// to `now`. The hook performs no wall-clock read and no network I/O
    /// beyond the resolver's own system step.
    pub fn into_fetch_hook(
        mut self,
        now: SystemTime,
    ) -> impl FnMut(&str) -> Result<Vec<IpAddr>, crate::fetch::FetchError> + 'static {
        move |host| {
            self.resolve(host, now)
                .map(|result| result.addresses)
                .map_err(|error| crate::fetch::FetchError::Io(io::Error::other(error.to_string())))
        }
    }
}

fn dedup_preserving_order(addresses: &mut Vec<IpAddr>) {
    let mut seen: HashSet<IpAddr> = HashSet::new();
    addresses.retain(|address| seen.insert(*address));
}
