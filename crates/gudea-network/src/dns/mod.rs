//! First-party DNS resolver facade — deterministic, protocol-free.
//!
//! **Status: Implemented and tested** for the facade described below. This is
//! an honest subset, not a DNS client:
//!
//! * [`hosts`] parses a hosts-file *string* (and, as a thin wrapper, a path)
//!   into IPv4/IPv6 entries with comments, aliases, case-insensitive lookups
//!   and canonical names. Tests inject strings; no OS hosts file is read.
//! * [`cache`] caches positive and negative answers with caller-supplied TTLs
//!   and `SystemTime`, and evicts at capacity by LRU using a monotonic
//!   operation counter (deterministic even with a pinned clock).
//! * [`resolver`] combines hosts → cache → a caller-supplied system resolver
//!   (default `std::net::ToSocketAddrs`), with typed errors, timeout
//!   *metadata* and a CNAME chain built only from a supplied table.
//!
//! # Non-goals (explicit)
//!
//! * No DNS-over-UDP or DNS-over-TCP wire protocol: no query building,
//!   parsing, compression, retries or UDP sockets.
//! * No DNS-over-TLS, DNS-over-HTTPS, EDNS(0), DNSSEC, SRV/NAPTR/other record
//!   types, or real CNAME lookup on the network.
//! * No clock or timer is read by the facade; all time and timeout values are
//!   data supplied by the caller.
//!
//! The facade is available to [`crate::fetch::FetchSession`] through an
//! optional resolver hook ([`crate::fetch::FetchSession::with_resolver`],
//! [`Resolver::into_fetch_hook`]); the default fetch path is unchanged.

pub mod cache;
pub mod hosts;
pub mod resolver;

pub use cache::{
    CacheRecord, DnsCache, DnsCacheStatus, EvictionReport, NegativeReason, PositiveEntry,
};
pub use hosts::{normalize_name, HostEntry, HostsFile, HostsParseStats};
pub use resolver::{
    CnameChain, CnameTable, FnSystemResolver, NameError, ResolveError, ResolveOptions,
    ResolveResult, ResolveSource, Resolver, StdSystemResolver, SystemResolveError, SystemResolver,
    TimeoutMetadata, DEFAULT_CNAME_DEPTH, DEFAULT_NEGATIVE_TTL, DEFAULT_PORT, DEFAULT_POSITIVE_TTL,
    DEFAULT_TIMEOUT,
};

#[cfg(test)]
mod tests;
