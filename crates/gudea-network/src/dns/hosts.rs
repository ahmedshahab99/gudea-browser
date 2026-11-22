//! First-party hosts-file parser.
//!
//! The parser is pure: [`HostsFile::parse`] consumes a string and never reads
//! the filesystem. [`HostsFile::from_path`] is the only function here that
//! performs an OS read, and it is deliberately a thin wrapper around
//! `std::fs::read_to_string` so tests can inject their own tables.
//!
//! Line grammar (per RFC 952 / RFC 1123 conventions, leniently applied):
//!
//! ```text
//! IP-ADDRESS CANONICAL-NAME [ALIAS ...] [# comment]
//! ```
//!
//! * Everything from the first `#` to the end of the line is a comment.
//! * The first name is the canonical name; remaining names are aliases.
//! * Name matching is case-insensitive; the original spelling of the
//!   canonical name is preserved for reporting.
//! * A malformed line (bad IP, no names) is skipped. Use
//!   [`HostsFile::parse_with_stats`] to observe how many lines were skipped.
//! * Repeated names merge their addresses, in first-seen order, which matches
//!   the usual hosts-file behaviour of returning every listed address.

use std::collections::HashMap;
use std::io;
use std::net::IpAddr;
use std::path::Path;

/// Normalize a host name for map keys: trim ASCII whitespace, drop one
/// trailing dot (FQDN form) and lowercase. Used by every lookup in this
/// module so hosts, cache and resolver agree on keys.
pub fn normalize_name(name: &str) -> String {
    name.trim().trim_end_matches('.').to_ascii_lowercase()
}

/// One logical hosts-file entry: a canonical name, its aliases and the
/// addresses listed for them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostEntry {
    /// The first name written on the line, preserving its original casing.
    pub canonical: String,
    /// Remaining names written on the line, preserving their original casing.
    pub aliases: Vec<String>,
    /// Unique addresses in first-seen order.
    pub addresses: Vec<IpAddr>,
}

impl HostEntry {
    /// Canonical name followed by aliases, in declaration order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.canonical.as_str()).chain(self.aliases.iter().map(String::as_str))
    }
}

/// Counters for a parse, returned by [`HostsFile::parse_with_stats`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HostsParseStats {
    pub lines_seen: usize,
    pub entries_added: usize,
    pub lines_skipped: usize,
}

/// An in-memory hosts table. Constructed from text with [`HostsFile::parse`];
/// no OS hosts file is ever consulted implicitly.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HostsFile {
    entries: Vec<HostEntry>,
    by_name: HashMap<String, usize>,
}

impl HostsFile {
    pub fn new() -> Self {
        Self::default()
    }

    /// Parse a hosts-file string, skipping malformed lines.
    pub fn parse(input: &str) -> Self {
        Self::parse_with_stats(input).0
    }

    /// Parse a hosts-file string and report how many lines were seen, added
    /// and skipped. Pure and deterministic.
    pub fn parse_with_stats(input: &str) -> (Self, HostsParseStats) {
        let mut file = Self::new();
        let mut stats = HostsParseStats::default();

        for raw in input.lines() {
            stats.lines_seen += 1;
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let mut tokens = line.split_whitespace();
            let Some(ip_token) = tokens.next() else {
                stats.lines_skipped += 1;
                continue;
            };
            let Ok(address) = ip_token.parse::<IpAddr>() else {
                stats.lines_skipped += 1;
                continue;
            };
            let names: Vec<String> = tokens.map(str::to_string).collect();
            if names.is_empty() {
                stats.lines_skipped += 1;
                continue;
            }

            // Merge into an existing entry when any name is already known,
            // otherwise create a new entry. The first spelling of a canonical
            // name wins; later aliases are appended.
            let existing = names
                .iter()
                .find_map(|name| file.by_name.get(&normalize_name(name)).copied());

            let index = if let Some(index) = existing {
                let mut additions: Vec<(String, String)> = Vec::new();
                {
                    let entry = &file.entries[index];
                    for name in &names {
                        if !entry
                            .names()
                            .any(|known| normalize_name(known) == normalize_name(name))
                        {
                            additions.push((normalize_name(name), name.clone()));
                        }
                    }
                }
                let entry = &mut file.entries[index];
                for (_, name) in &additions {
                    entry.aliases.push(name.clone());
                }
                for (key, _) in additions {
                    file.by_name.insert(key, index);
                }
                index
            } else {
                let index = file.entries.len();
                file.entries.push(HostEntry {
                    canonical: names[0].clone(),
                    aliases: names[1..].to_vec(),
                    addresses: Vec::new(),
                });
                for name in &names {
                    file.by_name.insert(normalize_name(name), index);
                }
                stats.entries_added += 1;
                index
            };

            let entry = &mut file.entries[index];
            if !entry.addresses.contains(&address) {
                entry.addresses.push(address);
            }
        }
        (file, stats)
    }

    /// Read a hosts file from `path`. This is the only OS read in the module;
    /// tests use [`HostsFile::parse`] instead.
    pub fn from_path(path: impl AsRef<Path>) -> io::Result<Self> {
        let text = std::fs::read_to_string(path)?;
        Ok(Self::parse(&text))
    }

    /// Read a hosts file from `path` with parse statistics.
    pub fn from_path_with_stats(path: impl AsRef<Path>) -> io::Result<(Self, HostsParseStats)> {
        let text = std::fs::read_to_string(path)?;
        Ok(Self::parse_with_stats(&text))
    }

    /// The full entry for `name`, case-insensitively.
    pub fn entry(&self, name: &str) -> Option<&HostEntry> {
        self.by_name
            .get(&normalize_name(name))
            .map(|&index| &self.entries[index])
    }

    /// Addresses listed for `name`, case-insensitively.
    pub fn lookup(&self, name: &str) -> Option<&[IpAddr]> {
        self.entry(name).map(|entry| entry.addresses.as_slice())
    }

    /// The canonical name (as written) for `name`, including when `name` is
    /// an alias.
    pub fn canonical_name(&self, name: &str) -> Option<&str> {
        self.entry(name).map(|entry| entry.canonical.as_str())
    }

    /// All entries in declaration order.
    pub fn iter(&self) -> impl Iterator<Item = &HostEntry> {
        self.entries.iter()
    }

    /// Number of distinct entries (not names).
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}
