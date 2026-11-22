//! A small DNS answer cache with injected time and deterministic LRU eviction.
//!
//! **No wall-clock reads.** Every method that needs "now" takes a
//! [`SystemTime`] supplied by the caller. LRU ordering uses a monotonic
//! operation counter in addition to the injected time, so eviction stays
//! deterministic even when a test pins the clock to a single instant.
//!
//! Both positive answers (addresses + optional canonical name) and negative
//! answers ("not found" / "no addresses") are cached, each with its own TTL.
//! A TTL of zero is not stored at all. Capacity zero disables the cache.

use std::collections::HashMap;
use std::net::IpAddr;
use std::time::{Duration, SystemTime};

use super::hosts::normalize_name;

/// Why a name was negatively cached.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NegativeReason {
    /// The name is known not to resolve (NXDOMAIN-equivalent, caller supplied).
    NotFound,
    /// The name exists but carried no usable addresses.
    NoAddresses,
}

/// The useful part of a positive DNS answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PositiveEntry {
    pub addresses: Vec<IpAddr>,
    /// Canonical name reported by the source, if known.
    pub canonical: Option<String>,
}

/// What is cached for a name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CacheRecord {
    Positive(PositiveEntry),
    Negative(NegativeReason),
}

/// Result of a cache query. `Expired` entries are removed by [`DnsCache::get`]
/// but only reported by [`DnsCache::peek`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DnsCacheStatus {
    HitPositive(PositiveEntry),
    HitNegative(NegativeReason),
    Miss,
    Expired,
}

/// What an insertion had to remove to make room.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EvictionReport {
    /// Expired keys removed first, sorted lexicographically.
    pub expired_removed: Vec<String>,
    /// The single least-recently-used key evicted at capacity, if any.
    pub lru_removed: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Stored {
    record: CacheRecord,
    inserted_at: SystemTime,
    expires_at: SystemTime,
    /// Monotonic recency token; larger means more recently used.
    seq: u64,
}

/// A bounded DNS cache with LRU eviction and caller-supplied time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DnsCache {
    capacity: usize,
    entries: HashMap<String, Stored>,
    counter: u64,
}

impl Default for DnsCache {
    fn default() -> Self {
        Self::with_capacity(64)
    }
}

impl DnsCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_capacity(capacity: usize) -> Self {
        DnsCache {
            capacity,
            entries: HashMap::new(),
            counter: 0,
        }
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Number of stored records, including any that are already expired but
    /// not yet evicted.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Insert (or replace) a positive answer. Returns any evictions performed.
    pub fn insert_positive(
        &mut self,
        name: &str,
        addresses: Vec<IpAddr>,
        canonical: Option<String>,
        ttl: Duration,
        now: SystemTime,
    ) -> EvictionReport {
        self.insert(
            name,
            CacheRecord::Positive(PositiveEntry {
                addresses,
                canonical,
            }),
            ttl,
            now,
        )
    }

    /// Insert (or replace) a negative answer. Returns any evictions performed.
    pub fn insert_negative(
        &mut self,
        name: &str,
        reason: NegativeReason,
        ttl: Duration,
        now: SystemTime,
    ) -> EvictionReport {
        self.insert(name, CacheRecord::Negative(reason), ttl, now)
    }

    fn insert(
        &mut self,
        name: &str,
        record: CacheRecord,
        ttl: Duration,
        now: SystemTime,
    ) -> EvictionReport {
        let mut report = EvictionReport::default();
        if self.capacity == 0 || ttl.is_zero() {
            return report;
        }
        let key = normalize_name(name);
        report.expired_removed = self.evict_expired(now);
        // Replacing a key must not consume a new capacity slot.
        self.entries.remove(&key);
        if self.entries.len() >= self.capacity {
            report.lru_removed = self.evict_lru();
        }
        self.counter += 1;
        let expires_at = now.checked_add(ttl).unwrap_or(now);
        self.entries.insert(
            key,
            Stored {
                record,
                inserted_at: now,
                expires_at,
                seq: self.counter,
            },
        );
        report
    }

    /// Query the cache, updating recency on a hit and evicting an expired
    /// entry on expiry.
    pub fn get(&mut self, name: &str, now: SystemTime) -> DnsCacheStatus {
        let key = normalize_name(name);
        if self
            .entries
            .get(&key)
            .is_some_and(|stored| now >= stored.expires_at)
        {
            self.entries.remove(&key);
            return DnsCacheStatus::Expired;
        }
        match self.entries.get_mut(&key) {
            None => DnsCacheStatus::Miss,
            Some(stored) => {
                self.counter += 1;
                stored.seq = self.counter;
                match &stored.record {
                    CacheRecord::Positive(entry) => DnsCacheStatus::HitPositive(entry.clone()),
                    CacheRecord::Negative(reason) => DnsCacheStatus::HitNegative(*reason),
                }
            }
        }
    }

    /// Query without changing recency or evicting. Useful for inspection.
    pub fn peek(&self, name: &str, now: SystemTime) -> DnsCacheStatus {
        let key = normalize_name(name);
        match self.entries.get(&key) {
            None => DnsCacheStatus::Miss,
            Some(stored) if now >= stored.expires_at => DnsCacheStatus::Expired,
            Some(stored) => match &stored.record {
                CacheRecord::Positive(entry) => DnsCacheStatus::HitPositive(entry.clone()),
                CacheRecord::Negative(reason) => DnsCacheStatus::HitNegative(*reason),
            },
        }
    }

    /// Remove all expired entries, returning their keys in sorted order.
    pub fn evict_expired(&mut self, now: SystemTime) -> Vec<String> {
        let mut expired: Vec<String> = self
            .entries
            .iter()
            .filter(|(_, stored)| now >= stored.expires_at)
            .map(|(key, _)| key.clone())
            .collect();
        expired.sort();
        for key in &expired {
            self.entries.remove(key);
        }
        expired
    }

    fn evict_lru(&mut self) -> Option<String> {
        let victim = self
            .entries
            .iter()
            .min_by_key(|(_, stored)| stored.seq)
            .map(|(key, _)| key.clone())?;
        self.entries.remove(&victim);
        Some(victim)
    }

    /// Remove one name. Returns whether it was present.
    pub fn remove(&mut self, name: &str) -> bool {
        self.entries.remove(&normalize_name(name)).is_some()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}
