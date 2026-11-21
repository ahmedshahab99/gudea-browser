//! Content-script matching: URL → (extension, file list) decisions only.
//!
//! This module never reads, parses or executes JavaScript. It answers exactly
//! one question: given a URL, which installed/enabled content-script entries
//! match, and which relative file paths would be needed? Integrating those
//! paths with a loader and any runtime is a separate, future concern.

use std::collections::{BTreeMap, BTreeSet};

use crate::manifest::{HostPattern, Manifest};
use crate::registry::{ExtensionId, ExtensionRegistry};

/// A single matching content-script entry's file list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptMatch {
    pub extension: ExtensionId,
    pub js: Vec<String>,
}

/// All content-script decisions for one URL, in deterministic id order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatchResult {
    pub url: String,
    pub matches: Vec<ScriptMatch>,
}

impl MatchResult {
    pub fn is_empty(&self) -> bool {
        self.matches.is_empty()
    }

    /// Total number of distinct script files across all matching extensions.
    pub fn file_count(&self) -> usize {
        self.matches.iter().map(|m| m.js.len()).sum()
    }
}

#[derive(Clone, Debug)]
struct ScriptEntry {
    patterns: Vec<HostPattern>,
    js: Vec<String>,
}

/// An immutable-by-decision matcher built from installed manifests.
#[derive(Clone, Debug, Default)]
pub struct ContentScriptMatcher {
    entries: BTreeMap<ExtensionId, Vec<ScriptEntry>>,
}

impl ContentScriptMatcher {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers (or replaces) the content scripts of one extension.
    pub fn add(&mut self, id: ExtensionId, manifest: &Manifest) {
        let entries = manifest
            .content_scripts
            .iter()
            .map(|script| ScriptEntry {
                patterns: script.matches.clone(),
                js: script.js.clone(),
            })
            .collect();
        self.entries.insert(id, entries);
    }

    /// Removes an extension. Returns whether it was registered.
    pub fn remove(&mut self, id: ExtensionId) -> bool {
        self.entries.remove(&id).is_some()
    }

    /// Builds a matcher from all enabled extensions in a registry.
    pub fn from_registry(registry: &ExtensionRegistry) -> Self {
        let mut matcher = Self::new();
        for id in registry.ids() {
            if let Some(extension) = registry.get(id) {
                if extension.enabled {
                    matcher.add(id, &extension.manifest);
                }
            }
        }
        matcher
    }

    pub fn contains(&self, id: ExtensionId) -> bool {
        self.entries.contains_key(&id)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Decides which registered content scripts match `url`.
    ///
    /// An unparseable URL simply matches nothing; there is no error path
    /// because a matcher's job is to produce decisions, not to validate URLs.
    pub fn match_url(&self, url: &str) -> MatchResult {
        let mut matches = Vec::new();
        for (id, entries) in &self.entries {
            let mut files = BTreeSet::new();
            for entry in entries {
                if entry
                    .patterns
                    .iter()
                    .any(|pattern| pattern.matches_url(url))
                {
                    for file in &entry.js {
                        files.insert(file.clone());
                    }
                }
            }
            if !files.is_empty() {
                matches.push(ScriptMatch {
                    extension: *id,
                    js: files.into_iter().collect(),
                });
            }
        }
        MatchResult {
            url: url.to_string(),
            matches,
        }
    }

    /// The sorted, de-duplicated files an individual extension would inject
    /// into `url`, or an empty vector when it does not match.
    pub fn files_for(&self, id: ExtensionId, url: &str) -> Vec<String> {
        self.match_url(url)
            .matches
            .into_iter()
            .find(|m| m.extension == id)
            .map(|m| m.js)
            .unwrap_or_default()
    }

    /// Whether a particular extension has a matching content script.
    pub fn matches_extension(&self, id: ExtensionId, url: &str) -> bool {
        !self.files_for(id, url).is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::ManifestError;

    fn manifest(tail: &str) -> Result<Manifest, ManifestError> {
        Manifest::parse(&format!(
            "{{\"manifest_version\":2,\"name\":\"M\",\"version\":\"1\",\"description\":\"d\"{}}}",
            tail
        ))
    }

    fn scripted(urls: &[&str], files: &[&str]) -> Manifest {
        let patterns = urls
            .iter()
            .map(|u| format!("\"{}\"", u))
            .collect::<Vec<_>>()
            .join(",");
        let js = files
            .iter()
            .map(|f| format!("\"{}\"", f))
            .collect::<Vec<_>>()
            .join(",");
        manifest(&format!(
            ",\"content_scripts\":[{{\"matches\":[{}],\"js\":[{}]}}]",
            patterns, js
        ))
        .unwrap()
    }

    #[test]
    fn exact_pattern_matches_only_its_origin() {
        let mut matcher = ContentScriptMatcher::new();
        matcher.add(
            ExtensionId::from_u64(1),
            &scripted(&["https://a.test/*"], &["a.js"]),
        );
        assert!(matcher.matches_extension(ExtensionId::from_u64(1), "https://a.test/page"));
        assert!(!matcher.matches_extension(ExtensionId::from_u64(1), "https://b.test/page"));
        assert!(!matcher.matches_extension(ExtensionId::from_u64(1), "http://a.test/page"));
    }

    #[test]
    fn subdomain_wildcard_matches_subdomains() {
        let mut matcher = ContentScriptMatcher::new();
        matcher.add(
            ExtensionId::from_u64(1),
            &scripted(&["https://*.example.com/*"], &["sub.js"]),
        );
        assert!(matcher.matches_extension(ExtensionId::from_u64(1), "https://news.example.com/x"));
        assert!(matcher.matches_extension(ExtensionId::from_u64(1), "https://example.com/x"));
        assert!(!matcher.matches_extension(ExtensionId::from_u64(1), "https://example.org/x"));
    }

    #[test]
    fn all_urls_matches_any_hierarchical_url() {
        let mut matcher = ContentScriptMatcher::new();
        matcher.add(
            ExtensionId::from_u64(1),
            &scripted(&["<all_urls>"], &["all.js"]),
        );
        assert!(matcher.matches_extension(ExtensionId::from_u64(1), "https://x.test/"));
        assert!(matcher.matches_extension(ExtensionId::from_u64(1), "http://localhost:8080/p"));
        assert!(!matcher.matches_extension(ExtensionId::from_u64(1), "data:text/html,hi"));
    }

    #[test]
    fn path_wildcards_are_honored_and_query_is_ignored() {
        let mut matcher = ContentScriptMatcher::new();
        matcher.add(
            ExtensionId::from_u64(1),
            &scripted(&["https://a.test/foo/*/bar"], &["path.js"]),
        );
        assert!(
            matcher.matches_extension(ExtensionId::from_u64(1), "https://a.test/foo/x/bar?q=1#f")
        );
        assert!(!matcher.matches_extension(ExtensionId::from_u64(1), "https://a.test/foo/x/baz"));
    }

    #[test]
    fn file_lists_are_deduplicated_and_sorted() {
        let manifest = manifest(
            ",\"content_scripts\":[\
             {\"matches\":[\"https://a.test/*\"],\"js\":[\"z.js\",\"a.js\"]},\
             {\"matches\":[\"https://a.test/*\"],\"js\":[\"a.js\",\"m.js\"]}]",
        )
        .unwrap();
        let mut matcher = ContentScriptMatcher::new();
        matcher.add(ExtensionId::from_u64(7), &manifest);
        assert_eq!(
            matcher.files_for(ExtensionId::from_u64(7), "https://a.test/"),
            vec!["a.js", "m.js", "z.js"]
        );
    }

    #[test]
    fn multiple_extensions_are_ordered_by_id() {
        let mut matcher = ContentScriptMatcher::new();
        matcher.add(
            ExtensionId::from_u64(2),
            &scripted(&["https://a.test/*"], &["two.js"]),
        );
        matcher.add(
            ExtensionId::from_u64(1),
            &scripted(&["https://a.test/*"], &["one.js"]),
        );
        let result = matcher.match_url("https://a.test/");
        assert_eq!(result.url, "https://a.test/");
        assert_eq!(
            result
                .matches
                .iter()
                .map(|m| m.extension)
                .collect::<Vec<_>>(),
            vec![ExtensionId::from_u64(1), ExtensionId::from_u64(2)]
        );
        assert_eq!(result.file_count(), 2);
    }

    #[test]
    fn non_matching_urls_produce_empty_results() {
        let mut matcher = ContentScriptMatcher::new();
        matcher.add(
            ExtensionId::from_u64(1),
            &scripted(&["https://a.test/*"], &["a.js"]),
        );
        let result = matcher.match_url("https://b.test/");
        assert!(result.is_empty());
        assert_eq!(result.file_count(), 0);
    }

    #[test]
    fn from_registry_excludes_disabled_and_uninstalled_extensions() {
        let mut registry = ExtensionRegistry::new();
        let enabled = registry.install(scripted(&["https://a.test/*"], &["on.js"]));
        let disabled = registry.install(scripted(&["https://a.test/*"], &["off.js"]));
        registry.enable(enabled).unwrap();
        let matcher = ContentScriptMatcher::from_registry(&registry);
        assert_eq!(matcher.len(), 1);
        assert!(matcher.contains(enabled));
        assert!(!matcher.contains(disabled));
        assert_eq!(matcher.files_for(enabled, "https://a.test/"), vec!["on.js"]);
        assert!(matcher.files_for(disabled, "https://a.test/").is_empty());
    }

    #[test]
    fn add_replaces_and_remove_deletes() {
        let mut matcher = ContentScriptMatcher::new();
        matcher.add(
            ExtensionId::from_u64(1),
            &scripted(&["https://a.test/*"], &["old.js"]),
        );
        matcher.add(
            ExtensionId::from_u64(1),
            &scripted(&["https://a.test/*"], &["new.js"]),
        );
        assert_eq!(
            matcher.files_for(ExtensionId::from_u64(1), "https://a.test/"),
            vec!["new.js"]
        );
        assert!(matcher.remove(ExtensionId::from_u64(1)));
        assert!(!matcher.remove(ExtensionId::from_u64(1)));
        assert!(matcher.is_empty());
    }
}
