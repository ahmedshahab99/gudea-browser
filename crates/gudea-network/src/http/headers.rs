//! Ordered header field storage with case-insensitive names.
//!
//! **Status: Implemented and tested.**
//!
//! Field names are compared ASCII case-insensitively; field lines are stored
//! and iterated in wire order, and repeated names keep their multi-value
//! order ([`Headers::get_all`]).

/// An ordered, multi-value header field collection.
///
/// Field names preserve their original casing on the wire; lookups are
/// ASCII case-insensitive.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Headers {
    entries: Vec<(String, String)>,
}

impl Headers {
    /// An empty collection.
    pub fn new() -> Self {
        Headers {
            entries: Vec::new(),
        }
    }

    /// Number of field lines (a repeated name counts once per occurrence).
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True when there are no field lines at all.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Append a field line, keeping any existing lines with the same name.
    ///
    /// Name validation is the caller's responsibility; the parser validates
    /// wire input.
    pub fn append(&mut self, name: impl Into<String>, value: impl Into<String>) {
        self.entries.push((name.into(), value.into()));
    }

    /// Insert a field line, replacing *all* existing lines with the same
    /// name (case-insensitive). The replacement keeps the position of the
    /// first previous occurrence.
    pub fn insert(&mut self, name: impl Into<String>, value: impl Into<String>) {
        let name = name.into();
        let value = value.into();
        let mut first_index = None;
        let mut kept = Vec::with_capacity(self.entries.len());
        for (n, v) in self.entries.drain(..) {
            if n.eq_ignore_ascii_case(&name) {
                if first_index.is_none() {
                    first_index = Some(kept.len());
                    kept.push((n, value.clone()));
                }
            } else {
                kept.push((n, v));
            }
        }
        if first_index.is_none() {
            kept.push((name, value));
        }
        self.entries = kept;
    }

    /// First value for a field name (case-insensitive), if any.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.entries
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// All values for a field name, in wire order (case-insensitive).
    pub fn get_all(&self, name: &str) -> Vec<&str> {
        self.entries
            .iter()
            .filter(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
            .collect()
    }

    /// True when at least one field line has this name.
    pub fn contains(&self, name: &str) -> bool {
        self.entries.iter().any(|(n, _)| n.eq_ignore_ascii_case(name))
    }

    /// Remove every field line with this name; returns how many were
    /// removed.
    pub fn remove(&mut self, name: &str) -> usize {
        let before = self.entries.len();
        self.entries.retain(|(n, _)| !n.eq_ignore_ascii_case(name));
        before - self.entries.len()
    }

    /// Iterate field lines in wire order as `(name, value)` pairs.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.entries
            .iter()
            .map(|(n, v)| (n.as_str(), v.as_str()))
    }
}
