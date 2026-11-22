//! Deterministic tests for the DNS facade. Every hosts table and every clock
//! value is injected; nothing here reads the OS hosts file, the wall clock or
//! the network.

use std::cell::RefCell;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::*;
use crate::fetch::{FetchError, FetchSession};
use crate::http::Response;

fn at(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs)
}

fn v4(a: u8, b: u8, c: u8, d: u8) -> IpAddr {
    IpAddr::V4(Ipv4Addr::new(a, b, c, d))
}

fn v6_last(n: u8) -> IpAddr {
    IpAddr::V6(Ipv6Addr::new(0, 0, 0, 0, 0, 0, 0, u16::from(n)))
}

fn positive(addresses: Vec<IpAddr>, canonical: Option<&str>) -> DnsCacheStatus {
    DnsCacheStatus::HitPositive(PositiveEntry {
        addresses,
        canonical: canonical.map(str::to_string),
    })
}

// -----------------------------------------------------------------------
// HostsFile (12)
// -----------------------------------------------------------------------

#[test]
fn hosts_parses_ipv4_and_ipv6_entries() {
    let hosts = HostsFile::parse("127.0.0.1 alpha\n::1 beta\n");
    assert_eq!(hosts.len(), 2);
    assert_eq!(hosts.lookup("alpha").unwrap(), &[v4(127, 0, 0, 1)]);
    assert_eq!(hosts.lookup("beta").unwrap(), &[v6_last(1)]);
}

#[test]
fn hosts_strips_comments_and_blank_lines() {
    let hosts = HostsFile::parse("# leading comment\n\n   # indented\n10.0.0.1 first # trailing\n");
    assert_eq!(hosts.len(), 1);
    assert_eq!(hosts.lookup("first").unwrap(), &[v4(10, 0, 0, 1)]);
}

#[test]
fn hosts_parses_multiple_names_per_line() {
    let hosts = HostsFile::parse("10.0.0.2 canonical alias1 alias2\n");
    let entry = hosts.entry("canonical").unwrap();
    assert_eq!(entry.aliases, vec!["alias1", "alias2"]);
    for name in ["canonical", "alias1", "alias2"] {
        assert_eq!(hosts.lookup(name).unwrap(), &[v4(10, 0, 0, 2)]);
    }
}

#[test]
fn hosts_matching_is_case_insensitive() {
    let hosts = HostsFile::parse("10.0.0.3 MixedCase\n");
    for name in ["mixedcase", "MIXEDCASE", "MiXeDcAsE"] {
        assert_eq!(hosts.lookup(name).unwrap(), &[v4(10, 0, 0, 3)]);
    }
}

#[test]
fn hosts_canonical_name_preserves_first_spelling() {
    let hosts = HostsFile::parse("10.0.0.4 CanonicalHost AliasHost\n");
    assert_eq!(hosts.canonical_name("ALIASHOST"), Some("CanonicalHost"));
    assert_eq!(hosts.canonical_name("canonicalhost"), Some("CanonicalHost"));
}

#[test]
fn hosts_merges_duplicate_lines_in_address_order() {
    let hosts = HostsFile::parse("10.0.0.5 a b\n10.0.0.6 b c\n");
    assert_eq!(hosts.len(), 1);
    assert_eq!(
        hosts.lookup("b").unwrap(),
        &[v4(10, 0, 0, 5), v4(10, 0, 0, 6)]
    );
    assert_eq!(hosts.entry("b").unwrap().aliases, vec!["b", "c"]);
    assert_eq!(hosts.canonical_name("c"), Some("a"));
}

#[test]
fn hosts_skips_malformed_lines_and_reports_stats() {
    let (hosts, stats) = HostsFile::parse_with_stats("bad-ip name\n\n10.0.0.7 good\n");
    assert_eq!(stats.lines_seen, 3);
    assert_eq!(stats.entries_added, 1);
    assert_eq!(stats.lines_skipped, 1);
    assert_eq!(hosts.len(), 1);
    assert!(hosts.lookup("name").is_none());
}

#[test]
fn hosts_inline_comment_does_not_create_names() {
    let hosts = HostsFile::parse("10.0.0.8 host # comment with 1.2.3.4 alias\n");
    assert_eq!(hosts.lookup("host").unwrap(), &[v4(10, 0, 0, 8)]);
    assert!(hosts.lookup("alias").is_none());
    assert!(hosts.lookup("1.2.3.4").is_none());
}

#[test]
fn hosts_empty_input_is_empty() {
    let hosts = HostsFile::parse("");
    assert!(hosts.is_empty());
    assert_eq!(hosts.len(), 0);
    assert!(hosts.lookup("anything").is_none());
}

#[test]
fn hosts_iter_is_in_declaration_order() {
    let hosts = HostsFile::parse("10.0.0.9 z\n10.0.0.10 a\n");
    let names: Vec<&str> = hosts.iter().map(|entry| entry.canonical.as_str()).collect();
    assert_eq!(names, vec!["z", "a"]);
}

#[test]
fn hosts_deduplicates_repeated_addresses() {
    let hosts = HostsFile::parse("10.0.0.11 a\n10.0.0.11 a\n");
    assert_eq!(hosts.lookup("a").unwrap(), &[v4(10, 0, 0, 11)]);
}

#[test]
fn hosts_trailing_dot_matches_without_it() {
    let hosts = HostsFile::parse("10.0.0.12 dotted.test\n");
    assert_eq!(hosts.lookup("DOTTED.test.").unwrap(), &[v4(10, 0, 0, 12)]);
}

// -----------------------------------------------------------------------
// DnsCache (14)
// -----------------------------------------------------------------------

#[test]
fn cache_new_has_default_capacity() {
    let cache = DnsCache::new();
    assert_eq!(cache.capacity(), 64);
    assert!(cache.is_empty());
}

#[test]
fn cache_zero_capacity_never_stores() {
    let mut cache = DnsCache::with_capacity(0);
    let report = cache.insert_positive(
        "a.test",
        vec![v4(1, 1, 1, 1)],
        None,
        Duration::from_secs(60),
        at(0),
    );
    assert_eq!(report, EvictionReport::default());
    assert!(cache.is_empty());
    assert_eq!(cache.get("a.test", at(1)), DnsCacheStatus::Miss);
}

#[test]
fn cache_positive_insert_hit_and_peek() {
    let mut cache = DnsCache::with_capacity(2);
    cache.insert_positive(
        "Example.COM.",
        vec![v4(10, 2, 2, 2)],
        Some("canon.test".to_string()),
        Duration::from_secs(10),
        at(100),
    );
    let expected = positive(vec![v4(10, 2, 2, 2)], Some("canon.test"));
    assert_eq!(cache.peek("example.com", at(105)), expected);
    assert_eq!(cache.get("EXAMPLE.com", at(106)), expected);
}

#[test]
fn cache_negative_insert_hit() {
    let mut cache = DnsCache::new();
    cache.insert_negative(
        "missing.test",
        NegativeReason::NotFound,
        Duration::from_secs(10),
        at(0),
    );
    assert_eq!(
        cache.get("MISSING.test", at(1)),
        DnsCacheStatus::HitNegative(NegativeReason::NotFound)
    );
}

#[test]
fn cache_expired_get_removes_entry() {
    let mut cache = DnsCache::new();
    cache.insert_positive(
        "a.test",
        vec![v4(1, 1, 1, 1)],
        None,
        Duration::from_secs(5),
        at(100),
    );
    assert_eq!(cache.get("a.test", at(105)), DnsCacheStatus::Expired);
    assert!(cache.is_empty());
    assert_eq!(cache.peek("a.test", at(106)), DnsCacheStatus::Miss);
}

#[test]
fn cache_peek_expired_does_not_remove() {
    let mut cache = DnsCache::new();
    cache.insert_positive(
        "a.test",
        vec![v4(1, 1, 1, 1)],
        None,
        Duration::from_secs(5),
        at(100),
    );
    assert_eq!(cache.peek("a.test", at(106)), DnsCacheStatus::Expired);
    assert_eq!(cache.len(), 1);
    assert_eq!(cache.get("a.test", at(106)), DnsCacheStatus::Expired);
    assert_eq!(cache.len(), 0);
}

#[test]
fn cache_lru_eviction_with_pinned_clock() {
    let mut cache = DnsCache::with_capacity(2);
    let ttl = Duration::from_secs(60);
    cache.insert_positive("a.test", vec![v4(1, 0, 0, 1)], None, ttl, at(7));
    cache.insert_positive("b.test", vec![v4(1, 0, 0, 2)], None, ttl, at(7));
    assert_eq!(
        cache.get("a.test", at(7)),
        positive(vec![v4(1, 0, 0, 1)], None)
    );
    let report = cache.insert_positive("c.test", vec![v4(1, 0, 0, 3)], None, ttl, at(7));
    assert_eq!(report.lru_removed.as_deref(), Some("b.test"));
    assert!(cache
        .peek("a.test", at(7))
        .clone()
        .eq(&positive(vec![v4(1, 0, 0, 1)], None)));
    assert_eq!(
        cache.peek("c.test", at(7)),
        positive(vec![v4(1, 0, 0, 3)], None)
    );
    assert_eq!(cache.peek("b.test", at(7)), DnsCacheStatus::Miss);
}

#[test]
fn cache_lru_eviction_without_access_evicts_first() {
    let mut cache = DnsCache::with_capacity(2);
    let ttl = Duration::from_secs(60);
    cache.insert_positive("a.test", vec![v4(1, 0, 0, 1)], None, ttl, at(0));
    cache.insert_positive("b.test", vec![v4(1, 0, 0, 2)], None, ttl, at(0));
    let report = cache.insert_positive("c.test", vec![v4(1, 0, 0, 3)], None, ttl, at(0));
    assert_eq!(report.lru_removed.as_deref(), Some("a.test"));
}

#[test]
fn cache_expired_entries_evicted_before_lru() {
    let mut cache = DnsCache::with_capacity(2);
    cache.insert_positive(
        "a.test",
        vec![v4(1, 0, 0, 1)],
        None,
        Duration::from_secs(1),
        at(0),
    );
    cache.insert_positive(
        "b.test",
        vec![v4(1, 0, 0, 2)],
        None,
        Duration::from_secs(10),
        at(0),
    );
    let report = cache.insert_positive(
        "c.test",
        vec![v4(1, 0, 0, 3)],
        None,
        Duration::from_secs(10),
        at(2),
    );
    assert_eq!(report.expired_removed, vec!["a.test"]);
    assert_eq!(report.lru_removed, None);
    assert!(matches!(
        cache.peek("b.test", at(2)),
        DnsCacheStatus::HitPositive(_)
    ));
    assert!(matches!(
        cache.peek("c.test", at(2)),
        DnsCacheStatus::HitPositive(_)
    ));
}

#[test]
fn cache_evict_expired_returns_sorted_keys() {
    let mut cache = DnsCache::new();
    let ttl = Duration::from_secs(1);
    cache.insert_positive("z.test", vec![v4(1, 0, 0, 1)], None, ttl, at(0));
    cache.insert_positive("a.test", vec![v4(1, 0, 0, 2)], None, ttl, at(0));
    assert_eq!(cache.evict_expired(at(2)), vec!["a.test", "z.test"]);
    assert!(cache.is_empty());
}

#[test]
fn cache_zero_ttl_is_not_stored() {
    let mut cache = DnsCache::new();
    cache.insert_positive("a.test", vec![v4(1, 1, 1, 1)], None, Duration::ZERO, at(0));
    cache.insert_negative("b.test", NegativeReason::NotFound, Duration::ZERO, at(0));
    assert!(cache.is_empty());
}

#[test]
fn cache_reinsert_replaces_without_eviction() {
    let mut cache = DnsCache::with_capacity(2);
    let ttl = Duration::from_secs(60);
    cache.insert_positive("a.test", vec![v4(1, 1, 1, 1)], None, ttl, at(0));
    let report = cache.insert_positive("a.test", vec![v4(2, 2, 2, 2)], None, ttl, at(1));
    assert_eq!(report, EvictionReport::default());
    assert_eq!(cache.len(), 1);
    assert_eq!(
        cache.peek("a.test", at(1)),
        positive(vec![v4(2, 2, 2, 2)], None)
    );
}

#[test]
fn cache_remove_and_clear() {
    let mut cache = DnsCache::new();
    cache.insert_positive(
        "a.test",
        vec![v4(1, 1, 1, 1)],
        None,
        Duration::from_secs(9),
        at(0),
    );
    assert!(cache.remove("A.test"));
    assert!(!cache.remove("a.test"));
    cache.insert_negative(
        "b.test",
        NegativeReason::NoAddresses,
        Duration::from_secs(9),
        at(0),
    );
    cache.clear();
    assert!(cache.is_empty());
}

#[test]
fn cache_get_updates_lru_on_negative_hit() {
    let mut cache = DnsCache::with_capacity(2);
    let ttl = Duration::from_secs(60);
    cache.insert_positive("a.test", vec![v4(1, 0, 0, 1)], None, ttl, at(0));
    cache.insert_negative("b.test", NegativeReason::NotFound, ttl, at(0));
    assert_eq!(
        cache.get("a.test", at(1)),
        positive(vec![v4(1, 0, 0, 1)], None)
    );
    let report = cache.insert_positive("c.test", vec![v4(1, 0, 0, 3)], None, ttl, at(1));
    assert_eq!(report.lru_removed.as_deref(), Some("b.test"));
}

// -----------------------------------------------------------------------
// Resolver and CNAME (16)
// -----------------------------------------------------------------------

#[test]
fn resolver_ip_literal_needs_no_system_lookup() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let log = Rc::clone(&calls);
    let mut resolver = Resolver::with_fn(HostsFile::new(), DnsCache::new(), move |host, port| {
        log.borrow_mut().push((host.to_string(), port));
        Ok(vec![v4(9, 9, 9, 9)])
    });
    let literal = resolver.resolve("::1", at(0)).unwrap();
    assert_eq!(literal.source, ResolveSource::Literal);
    assert_eq!(literal.addresses, vec![v6_last(1)]);
    let ipv4 = resolver.resolve("127.0.0.1", at(0)).unwrap();
    assert_eq!(ipv4.source, ResolveSource::Literal);
    assert!(calls.borrow().is_empty());
}

#[test]
fn resolver_hosts_file_wins_over_system() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let log = Rc::clone(&calls);
    let mut resolver = Resolver::with_fn(
        HostsFile::parse("10.1.1.1 www.example.test alias"),
        DnsCache::new(),
        move |host, _port| {
            log.borrow_mut().push(host.to_string());
            Ok(vec![v4(9, 9, 9, 9)])
        },
    );
    let result = resolver.resolve("ALIAS", at(0)).unwrap();
    assert_eq!(result.source, ResolveSource::Hosts);
    assert_eq!(result.canonical, "www.example.test");
    assert_eq!(result.addresses, vec![v4(10, 1, 1, 1)]);
    assert!(calls.borrow().is_empty());
}

#[test]
fn resolver_cache_hit_wins_over_system() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let log = Rc::clone(&calls);
    let mut cache = DnsCache::new();
    cache.insert_positive(
        "example.test",
        vec![v4(10, 9, 9, 9)],
        Some("cached.test".to_string()),
        Duration::from_secs(60),
        at(100),
    );
    let mut resolver = Resolver::with_fn(HostsFile::new(), cache, move |host, _port| {
        log.borrow_mut().push(host.to_string());
        Ok(vec![v4(9, 9, 9, 9)])
    });
    let result = resolver.resolve("example.test", at(101)).unwrap();
    assert_eq!(result.source, ResolveSource::Cache);
    assert_eq!(result.canonical, "cached.test");
    assert_eq!(result.addresses, vec![v4(10, 9, 9, 9)]);
    assert!(calls.borrow().is_empty());
}

#[test]
fn resolver_negative_cache_hit_is_notfound_from_cache() {
    let mut cache = DnsCache::new();
    cache.insert_negative(
        "missing.test",
        NegativeReason::NotFound,
        Duration::from_secs(60),
        at(100),
    );
    let mut resolver = Resolver::with_fn(HostsFile::new(), cache, |_host, _port| {
        panic!("system resolver must not be called on a negative cache hit")
    });
    assert_eq!(
        resolver.resolve("MISSING.test", at(101)),
        Err(ResolveError::NotFound {
            host: "missing.test".to_string(),
            source: ResolveSource::Cache,
        })
    );
}

#[test]
fn resolver_system_result_is_deduplicated_and_cached() {
    let calls = Rc::new(RefCell::new(0));
    let log = Rc::clone(&calls);
    let mut resolver = Resolver::with_fn(HostsFile::new(), DnsCache::new(), move |_host, _port| {
        *log.borrow_mut() += 1;
        Ok(vec![v4(10, 3, 3, 3), v4(10, 3, 3, 3), v4(10, 3, 3, 4)])
    });
    let first = resolver.resolve("example.test", at(0)).unwrap();
    assert_eq!(first.source, ResolveSource::System);
    assert_eq!(first.addresses, vec![v4(10, 3, 3, 3), v4(10, 3, 3, 4)]);
    assert_eq!(resolver.cache().len(), 1);
    let second = resolver.resolve("example.test", at(1)).unwrap();
    assert_eq!(second.source, ResolveSource::Cache);
    assert_eq!(*calls.borrow(), 1);
}

#[test]
fn resolver_system_no_addresses_is_negatively_cached() {
    let calls = Rc::new(RefCell::new(0));
    let log = Rc::clone(&calls);
    let mut resolver = Resolver::with_fn(HostsFile::new(), DnsCache::new(), move |_host, _port| {
        *log.borrow_mut() += 1;
        Err(SystemResolveError::NoAddresses)
    });
    assert_eq!(
        resolver.resolve("gone.test", at(0)),
        Err(ResolveError::NotFound {
            host: "gone.test".to_string(),
            source: ResolveSource::System,
        })
    );
    assert_eq!(
        resolver.cache().peek("gone.test", at(0)),
        DnsCacheStatus::HitNegative(NegativeReason::NotFound)
    );
    assert_eq!(
        resolver.resolve("gone.test", at(1)),
        Err(ResolveError::NotFound {
            host: "gone.test".to_string(),
            source: ResolveSource::Cache,
        })
    );
    assert_eq!(*calls.borrow(), 1);
}

#[test]
fn resolver_system_empty_ok_is_negatively_cached() {
    let mut resolver = Resolver::with_fn(HostsFile::new(), DnsCache::new(), |_host, _port| {
        Ok(Vec::new())
    });
    assert!(matches!(
        resolver.resolve("empty.test", at(0)),
        Err(ResolveError::NotFound {
            source: ResolveSource::System,
            ..
        })
    ));
    assert_eq!(
        resolver.cache().peek("empty.test", at(0)),
        DnsCacheStatus::HitNegative(NegativeReason::NoAddresses)
    );
}

#[test]
fn resolver_system_io_error_is_not_cached() {
    let calls = Rc::new(RefCell::new(0));
    let log = Rc::clone(&calls);
    let mut resolver = Resolver::with_fn(HostsFile::new(), DnsCache::new(), move |_host, _port| {
        *log.borrow_mut() += 1;
        Err(SystemResolveError::Io("boom".to_string()))
    });
    for _ in 0..2 {
        assert_eq!(
            resolver.resolve("down.test", at(0)),
            Err(ResolveError::System {
                host: "down.test".to_string(),
                message: "boom".to_string(),
            })
        );
    }
    assert!(resolver.cache().is_empty());
    assert_eq!(*calls.borrow(), 2);
}

#[test]
fn resolver_timeout_blocks_only_the_system_step() {
    let calls = Rc::new(RefCell::new(0));
    let log = Rc::clone(&calls);
    let mut resolver = Resolver::with_fn(HostsFile::new(), DnsCache::new(), move |_host, _port| {
        *log.borrow_mut() += 1;
        Ok(vec![v4(1, 1, 1, 1)])
    });
    let mut options = ResolveOptions::fixed(at(0));
    options.elapsed = options.timeout;
    assert_eq!(
        resolver.resolve_with("slow.test", options),
        Err(ResolveError::Timeout {
            host: "slow.test".to_string(),
            metadata: TimeoutMetadata::new(options.timeout, options.elapsed),
        })
    );
    assert_eq!(*calls.borrow(), 0);
}

#[test]
fn resolver_hosts_available_when_timeout_exhausted() {
    let mut resolver = Resolver::with_fn(
        HostsFile::parse("10.4.4.4 local.test"),
        DnsCache::new(),
        |_host, _port| panic!("system resolver must not be called"),
    );
    let mut options = ResolveOptions::fixed(at(0));
    options.elapsed = options.timeout + Duration::from_secs(1);
    let result = resolver.resolve_with("local.test", options).unwrap();
    assert_eq!(result.source, ResolveSource::Hosts);
    assert!(result.timeout.exhausted);
    assert_eq!(result.timeout.remaining, Duration::ZERO);
}

#[test]
fn resolver_cname_chain_comes_from_supplied_table() {
    let mut table = CnameTable::new();
    table.insert("www.example.test", "origin.example.test");
    table.insert("origin.example.test", "final.example.test");
    let mut resolver = Resolver::with_fn(
        HostsFile::parse("10.5.5.5 FinalHost final.example.test"),
        DnsCache::new(),
        |_host, _port| panic!("hosts entry must win"),
    )
    .with_cname_table(table);
    let result = resolver.resolve("WWW.example.test", at(0)).unwrap();
    assert_eq!(result.terminal, "final.example.test");
    assert_eq!(result.canonical, "FinalHost");
    assert_eq!(result.source, ResolveSource::Hosts);
    assert_eq!(
        result.cname_chain.nodes,
        vec![
            "www.example.test".to_string(),
            "origin.example.test".to_string(),
            "final.example.test".to_string(),
        ]
    );
    assert!(!result.cname_chain.cycle);
    assert!(!result.cname_chain.truncated);
}

#[test]
fn cname_chain_detects_cycles() {
    let table = CnameTable::parse("a.test b.test # hop\nb.test a.test\n");
    let chain = table.follow("a.test", 8);
    assert!(chain.cycle);
    assert!(!chain.truncated);
    assert_eq!(chain.nodes, vec!["a.test", "b.test", "a.test"]);
    assert_eq!(chain.terminal(), "a.test");
}

#[test]
fn cname_chain_respects_depth_limit() {
    let table = CnameTable::parse("a.test b.test\nb.test c.test\nc.test d.test\n");
    let chain = table.follow("a.test", 2);
    assert!(!chain.cycle);
    assert!(chain.truncated);
    assert_eq!(chain.nodes, vec!["a.test", "b.test", "c.test"]);
    assert_eq!(chain.terminal(), "c.test");
    assert_eq!(chain.len(), 3);
    assert!(!chain.is_empty());
}

#[test]
fn resolver_cache_key_is_the_cname_terminal() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let log = Rc::clone(&calls);
    let mut resolver = Resolver::with_fn(HostsFile::new(), DnsCache::new(), move |host, _port| {
        log.borrow_mut().push(host.to_string());
        Ok(vec![v4(10, 6, 6, 6)])
    })
    .with_cname_table(CnameTable::parse("alias.test canonical.test\n"));
    resolver.resolve("alias.test", at(0)).unwrap();
    assert_eq!(*calls.borrow(), vec!["canonical.test".to_string()]);
    assert!(matches!(
        resolver.cache().peek("canonical.test", at(0)),
        DnsCacheStatus::HitPositive(_)
    ));
    assert_eq!(
        resolver.cache().peek("alias.test", at(0)),
        DnsCacheStatus::Miss
    );
    resolver.resolve("alias.test", at(1)).unwrap();
    assert_eq!(calls.borrow().len(), 1);
}

#[test]
fn resolver_rejects_invalid_names() {
    let mut resolver = Resolver::with_fn(HostsFile::new(), DnsCache::new(), |_host, _port| {
        panic!("invalid names must never reach the system resolver")
    });
    assert_eq!(
        resolver.resolve("", at(0)),
        Err(ResolveError::InvalidName {
            host: String::new(),
            reason: NameError::Empty,
        })
    );
    let long = "a".repeat(254);
    assert!(matches!(
        resolver.resolve(&long, at(0)),
        Err(ResolveError::InvalidName {
            reason: NameError::TooLong,
            ..
        })
    ));
    let long_label = "a".repeat(64);
    assert!(matches!(
        resolver.resolve(&long_label, at(0)),
        Err(ResolveError::InvalidName {
            reason: NameError::LabelTooLong,
            ..
        })
    ));
    assert!(matches!(
        resolver.resolve("a..b", at(0)),
        Err(ResolveError::InvalidName {
            reason: NameError::EmptyLabel,
            ..
        })
    ));
    assert!(matches!(
        resolver.resolve("bad host", at(0)),
        Err(ResolveError::InvalidName {
            reason: NameError::InvalidCharacter(' '),
            ..
        })
    ));
}

#[test]
fn resolver_per_call_ttl_controls_caching() {
    let calls = Rc::new(RefCell::new(0));
    let log = Rc::clone(&calls);
    let mut resolver = Resolver::with_fn(HostsFile::new(), DnsCache::new(), move |_host, _port| {
        *log.borrow_mut() += 1;
        Ok(vec![v4(1, 1, 1, 1)])
    });
    let mut options = ResolveOptions::fixed(at(0));
    options.positive_ttl = Duration::ZERO;
    resolver.resolve_with("no-cache.test", options).unwrap();
    resolver.resolve_with("no-cache.test", options).unwrap();
    assert_eq!(*calls.borrow(), 2);
    assert!(resolver.cache().is_empty());
}

#[test]
fn timeout_metadata_is_pure_data() {
    let budget = Duration::from_secs(5);
    let fresh = TimeoutMetadata::new(budget, Duration::from_secs(2));
    assert_eq!(fresh.remaining, Duration::from_secs(3));
    assert!(!fresh.exhausted);
    let exact = TimeoutMetadata::new(budget, budget);
    assert_eq!(exact.remaining, Duration::ZERO);
    assert!(exact.exhausted);
    let over = TimeoutMetadata::new(budget, Duration::from_secs(7));
    assert_eq!(over.remaining, Duration::ZERO);
    assert!(over.exhausted);
}

#[test]
fn cname_table_parse_ignores_comments_and_malformed_lines() {
    let table = CnameTable::parse("# comment\n\n alias.test  target.test # tail\nonly-one\n");
    assert_eq!(table.len(), 1);
    assert_eq!(table.get("ALIAS.test"), Some("target.test"));
    assert_eq!(table.get("unknown"), None);
}

// -----------------------------------------------------------------------
// FetchSession hook integration (4)
// -----------------------------------------------------------------------

#[test]
fn fetch_session_hook_is_used_on_the_network_path() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let log = Rc::clone(&calls);
    let mut session = FetchSession::new().with_resolver(move |host| {
        log.borrow_mut().push(host.to_string());
        Ok(Vec::new())
    });
    let error = session.fetch("http://127.0.0.1:9/x").unwrap_err();
    assert!(matches!(error, FetchError::Io(_)));
    assert_eq!(*calls.borrow(), vec!["127.0.0.1".to_string()]);
}

#[test]
fn fetch_session_hook_is_skipped_with_injected_transport() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let log = Rc::clone(&calls);
    let mut session = FetchSession::new()
        .with_resolver(move |host| {
            log.borrow_mut().push(host.to_string());
            Ok(vec![v4(127, 0, 0, 1)])
        })
        .with_transport(|_url, _request| Ok(Response::new(200, b"ok".to_vec())));
    let response = session.fetch("http://example.test/x").unwrap();
    assert_eq!(response.status, 200);
    assert!(calls.borrow().is_empty());
}

#[test]
fn fetch_session_resolver_accessors() {
    let mut session = FetchSession::new();
    assert!(!session.has_resolver());
    assert!(session.resolve_host("example.test").is_none());
    session.set_resolver(|_host| Ok(vec![v4(127, 0, 0, 1)]));
    assert!(session.has_resolver());
    assert_eq!(
        session.resolve_host("example.test").unwrap().unwrap(),
        vec![v4(127, 0, 0, 1)]
    );
    session.clear_resolver();
    assert!(!session.has_resolver());
}

#[test]
fn resolver_into_fetch_hook_maps_success_and_error() {
    let resolver = Resolver::with_fn(HostsFile::new(), DnsCache::new(), |_host, _port| {
        Ok(vec![v4(10, 7, 0, 1)])
    });
    let mut hook = resolver.into_fetch_hook(at(0));
    assert_eq!(hook("example.test").unwrap(), vec![v4(10, 7, 0, 1)]);

    let failing = Resolver::with_fn(HostsFile::new(), DnsCache::new(), |_host, _port| {
        Err(SystemResolveError::Io("offline".to_string()))
    });
    let mut hook = failing.into_fetch_hook(at(0));
    assert!(matches!(hook("example.test"), Err(FetchError::Io(_))));
}
