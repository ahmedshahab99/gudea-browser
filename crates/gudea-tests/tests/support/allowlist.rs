//! Parser for `tests/conformance_allowlist.txt`.
//!
//! The allowlist holds consciously accepted conformance mismatches. Each
//! entry names the corpus file (`path:`), the scenario heading (`scenario:`)
//! and a mandatory `reason:`. Entries are separated by blank lines; `#`
//! starts a comment line. Malformed entries are reported in the test output
//! and ignored (so any corresponding mismatch fails loudly instead of being
//! silently waived).
//!
//! Matching is tolerant of path separators and ASCII case; `path` may be a
//! full workspace-relative path or a trailing path suffix.

use std::path::Path;

/// One allowlist entry: file path + scenario name + reason.
#[derive(Debug, Clone)]
pub struct AllowEntry {
    pub path: String,
    pub scenario: String,
    pub reason: String,
}

/// Parsed allowlist plus human-readable warnings for malformed entries.
#[derive(Debug, Default)]
pub struct Allowlist {
    entries: Vec<AllowEntry>,
    /// Warnings printed by the harness (never silently ignored).
    pub warnings: Vec<String>,
}

/// Normalizes a path or scenario name for tolerant comparison:
/// forward slashes, lower case, trimmed, collapsed inner whitespace.
pub fn norm_key(s: &str) -> String {
    s.replace('\\', "/")
        .to_ascii_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

impl Allowlist {
    /// Reads and parses the allowlist file. A missing file is an empty
    /// allowlist (and a warning), because mismatches must then fail loudly.
    pub fn load(path: &Path) -> Allowlist {
        let mut list = Allowlist::default();
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) => {
                list.warnings.push(format!(
                    "allowlist file {} could not be read ({e}); treating as empty",
                    path.display()
                ));
                return list;
            }
        };
        list.parse(&text, &path.display().to_string());
        list
    }

    fn parse(&mut self, text: &str, source: &str) {
        let mut entry: Option<PartialEntry> = None;
        for (idx, raw) in text.lines().enumerate() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                if line.is_empty() {
                    self.flush(entry.take(), source);
                }
                continue;
            }
            let (key, value) = match line.split_once(':') {
                Some((k, v)) => (k.trim().to_ascii_lowercase(), v.trim()),
                None => {
                    self.warnings.push(format!(
                        "allowlist {source}:{}: line is not `key: value` and was ignored: {line:?}",
                        idx + 1
                    ));
                    continue;
                }
            };
            let slot = entry.get_or_insert(PartialEntry::default());
            match key.as_str() {
                "path" | "file" => slot.path = Some(value.to_string()),
                "scenario" | "name" => slot.scenario = Some(value.to_string()),
                "reason" => slot.reason = Some(value.to_string()),
                other => self.warnings.push(format!(
                    "allowlist {source}:{}: unknown field {other:?} ignored",
                    idx + 1
                )),
            }
        }
        self.flush(entry.take(), source);
    }

    fn flush(&mut self, entry: Option<PartialEntry>, source: &str) {
        let Some(e) = entry else { return };
        match (e.path, e.scenario, e.reason) {
            (Some(path), Some(scenario), Some(reason)) if !reason.trim().is_empty() => {
                self.entries.push(AllowEntry {
                    path,
                    scenario,
                    reason,
                });
            }
            _ => self.warnings.push(format!(
                "allowlist {source}: incomplete entry (needs non-empty `path:`, `scenario:` \
                 and `reason:`) was ignored, so its mismatch will fail loudly"
            )),
        }
    }

    /// Returns the reason when this (file, scenario) pair is allowlisted.
    /// `file_rel` is the corpus-relative path of the scenario's file.
    pub fn reason_for(&self, file_rel: &str, scenario: &str) -> Option<&str> {
        let file_key = norm_key(file_rel);
        let scen_key = norm_key(scenario);
        self.entries.iter().find_map(|e| {
            let p = norm_key(&e.path);
            let path_matches = file_key == p
                || file_key.ends_with(&format!("/{p}"))
                || p.ends_with(&format!("/{file_key}"));
            if path_matches && norm_key(&e.scenario) == scen_key {
                Some(e.reason.as_str())
            } else {
                None
            }
        })
    }

    /// Number of well-formed entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True when the allowlist has no entries.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[derive(Default)]
struct PartialEntry {
    path: Option<String>,
    scenario: Option<String>,
    reason: Option<String>,
}
