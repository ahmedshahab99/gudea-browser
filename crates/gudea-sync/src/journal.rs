//! The versioned change journal.
//!
//! A [`ChangeJournal`] is an ordered, append-only log of [`ChangeRecord`]s
//! owned by one device. Every record carries an injected timestamp (read from
//! the journal's [`Clock`]), the owning `device_id`, and a journal-local
//! monotonically increasing `id` that acts as the record's version.
//!
//! Ordering is **deterministic**: [`ChangeJournal::ordered`] and
//! [`ChangeJournal::public_view`] sort by the documented
//! [`ChangeRecord::canonical_key`], never by insertion order or value bytes.
//! Compaction keeps exactly one record per `(collection, key)` — the one that
//! wins last-writer-wins precedence (see [`lww_precedes`]).

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

/// Source of timestamps injected into newly created records.
///
/// The unit is an opaque `u64` "tick" (milliseconds since the Unix epoch for
/// [`SystemClock`]). The journal does not interpret it beyond ordering, so a
/// deterministic clock can be supplied in tests.
pub trait Clock {
    /// Returns the current tick.
    fn now(&self) -> u64;
}

/// Wall-clock implementation backed by `std::time::SystemTime`.
///
/// This touches no network or files. Time is the only source of nondeterminism
/// here; inject [`ManualClock`] when reproducible output is required.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis() as u64)
            .unwrap_or(0)
    }
}

/// A deterministic, shareable clock for tests and simulations.
///
/// Clones share the same tick via `Rc<Cell<u64>>`, so a test can keep a handle,
/// hand another to a journal, and still advance time afterwards.
#[derive(Clone, Debug)]
pub struct ManualClock {
    tick: Rc<Cell<u64>>,
}

impl ManualClock {
    pub fn new(tick: u64) -> Self {
        Self {
            tick: Rc::new(Cell::new(tick)),
        }
    }

    pub fn get(&self) -> u64 {
        self.tick.get()
    }

    pub fn set(&self, tick: u64) {
        self.tick.set(tick);
    }

    pub fn advance(&self, by: u64) {
        self.tick.set(self.tick.get().saturating_add(by));
    }
}

impl Default for ManualClock {
    fn default() -> Self {
        Self::new(0)
    }
}

impl Clock for ManualClock {
    fn now(&self) -> u64 {
        self.tick.get()
    }
}

/// One immutable change record in a [`ChangeJournal`].
///
/// Fields: a journal-local `id` (the version), a `collection` and `key`
/// identifying the logical slot, opaque `value` bytes, an injected `timestamp`,
/// and the originating `device_id`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeRecord {
    pub id: u64,
    pub collection: String,
    pub key: String,
    pub value: Vec<u8>,
    pub timestamp: u64,
    pub device_id: String,
}

impl ChangeRecord {
    pub fn new(
        id: u64,
        collection: impl Into<String>,
        key: impl Into<String>,
        value: Vec<u8>,
        timestamp: u64,
        device_id: impl Into<String>,
    ) -> Self {
        Self {
            id,
            collection: collection.into(),
            key: key.into(),
            value,
            timestamp,
            device_id: device_id.into(),
        }
    }

    /// The logical slot this record writes to. Two records with the same
    /// identity are alternatives for the same slot.
    pub fn identity(&self) -> (&str, &str) {
        (&self.collection, &self.key)
    }

    /// Total-order key used for deterministic presentation and compaction.
    ///
    /// Value bytes are deliberately excluded: two records with identical
    /// metadata but different payloads still sort deterministically by `id`.
    pub fn canonical_key(&self) -> (&str, &str, u64, &str, u64) {
        (
            &self.collection,
            &self.key,
            self.timestamp,
            &self.device_id,
            self.id,
        )
    }

    /// Last-writer-wins precedence tuple: `(timestamp, device_id, id)`.
    ///
    /// `device_id` and `id` are tie-breakers that make precedence a total
    /// order even when two devices emit the same timestamp.
    pub fn precedence_key(&self) -> (u64, &str, u64) {
        (self.timestamp, &self.device_id, self.id)
    }

    /// Whether `self` strictly outranks `other` under last-writer-wins.
    ///
    /// The primary key is [`ChangeRecord::precedence_key`]. Canonical metadata
    /// and then value bytes are used only as deterministic tie-breakers, so
    /// the result never depends on insertion order — even for malformed input
    /// where two records share a `(timestamp, device_id, id)` tuple.
    pub fn precedes(&self, other: &Self) -> bool {
        let left = (self.precedence_key(), self.canonical_key(), &self.value);
        let right = (other.precedence_key(), other.canonical_key(), &other.value);
        left > right
    }
}

/// Why appending a record was rejected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChangeError {
    EmptyCollection,
    EmptyKey,
    DuplicateId(u64),
}

impl fmt::Display for ChangeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ChangeError::EmptyCollection => f.write_str("collection must not be empty"),
            ChangeError::EmptyKey => f.write_str("key must not be empty"),
            ChangeError::DuplicateId(id) => write!(f, "duplicate change id {}", id),
        }
    }
}

impl std::error::Error for ChangeError {}

/// Winner helper shared by compaction and reconciliation.
pub fn lww_precedes(a: &ChangeRecord, b: &ChangeRecord) -> bool {
    a.precedes(b)
}

/// A non-sensitive projection of a change record.
///
/// The `value` bytes and `device_id` are **deliberately omitted**: values may
/// contain arbitrary private data and device ids are identifying. This is the
/// only journal data exposed to permissioned extensions.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct JournalEntryView {
    pub id: u64,
    pub collection: String,
    pub key: String,
    pub timestamp: u64,
}

/// An append-only, device-local change log with deterministic ordering.
pub struct ChangeJournal {
    device_id: String,
    clock: Box<dyn Clock>,
    next_id: u64,
    records: Vec<ChangeRecord>,
}

impl fmt::Debug for ChangeJournal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChangeJournal")
            .field("device_id", &self.device_id)
            .field("next_id", &self.next_id)
            .field("records", &self.records)
            .finish()
    }
}

impl ChangeJournal {
    /// Creates an empty journal owned by `device_id`, using `clock` for all
    /// injected timestamps. An empty `device_id` is normalized to
    /// `"unknown-device"` so precedence is never ambiguous.
    pub fn new(device_id: impl Into<String>, clock: Box<dyn Clock>) -> Self {
        let device_id = device_id.into();
        let device_id = if device_id.is_empty() {
            "unknown-device".to_string()
        } else {
            device_id
        };
        Self {
            device_id,
            clock,
            next_id: 1,
            records: Vec::new(),
        }
    }

    pub fn device_id(&self) -> &str {
        &self.device_id
    }

    /// Appends a new local change, stamping it with the injected clock.
    pub fn record(
        &mut self,
        collection: impl Into<String>,
        key: impl Into<String>,
        value: Vec<u8>,
    ) -> Result<ChangeRecord, ChangeError> {
        let timestamp = self.clock.now();
        self.record_at(collection, key, value, timestamp)
    }

    /// Appends a new local change with an explicit timestamp (useful for
    /// replaying a recorded trace without depending on wall time).
    pub fn record_at(
        &mut self,
        collection: impl Into<String>,
        key: impl Into<String>,
        value: Vec<u8>,
        timestamp: u64,
    ) -> Result<ChangeRecord, ChangeError> {
        let id = self.next_id;
        let record = ChangeRecord::new(
            id,
            collection,
            key,
            value,
            timestamp,
            self.device_id.clone(),
        );
        // `append` advances `next_id` past the inserted id, so no extra increment
        // is needed here (and a failed append must not consume a version).
        self.append(record.clone())?;
        Ok(record)
    }

    /// Idempotently applies a record: appends it only when its `id` is not
    /// already present. Returns `true` when the journal actually changed.
    ///
    /// This is the primitive that makes replaying a [`MergeOutcome`] harmless.
    pub fn apply(&mut self, record: &ChangeRecord) -> Result<bool, ChangeError> {
        if self.records.iter().any(|r| r.id == record.id) {
            return Ok(false);
        }
        self.append(record.clone())?;
        Ok(true)
    }

    /// Appends a foreign record (for example one returned by a transport).
    /// The local `next_id` is advanced past the inserted id so future local
    /// records keep unique versions.
    pub fn append(&mut self, record: ChangeRecord) -> Result<(), ChangeError> {
        if record.collection.is_empty() {
            return Err(ChangeError::EmptyCollection);
        }
        if record.key.is_empty() {
            return Err(ChangeError::EmptyKey);
        }
        if self.records.iter().any(|r| r.id == record.id) {
            return Err(ChangeError::DuplicateId(record.id));
        }
        self.next_id = self.next_id.max(record.id.saturating_add(1));
        self.records.push(record);
        Ok(())
    }

    pub fn records(&self) -> &[ChangeRecord] {
        &self.records
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    pub fn get(&self, id: u64) -> Option<&ChangeRecord> {
        self.records.iter().find(|record| record.id == id)
    }

    /// The highest version currently stored, or `0` for an empty journal.
    pub fn latest_version(&self) -> u64 {
        self.records
            .iter()
            .map(|record| record.id)
            .max()
            .unwrap_or(0)
    }

    /// Returns records sorted by [`ChangeRecord::canonical_key`], independent
    /// of insertion order.
    pub fn ordered(&self) -> Vec<&ChangeRecord> {
        let mut ordered: Vec<&ChangeRecord> = self.records.iter().collect();
        ordered.sort_by(|a, b| a.canonical_key().cmp(&b.canonical_key()));
        ordered
    }

    /// The winning record for a `(collection, key)` slot, if any.
    pub fn find(&self, collection: &str, key: &str) -> Option<&ChangeRecord> {
        self.records
            .iter()
            .filter(|record| record.collection == collection && record.key == key)
            .max_by(|a, b| a.precedence_key().cmp(&b.precedence_key()))
    }

    /// Removes all but the last-writer-wins winner per `(collection, key)`.
    /// Returns the number of records removed. Idempotent: a second call on an
    /// already compacted journal removes nothing.
    pub fn compact(&mut self) -> usize {
        let mut best: BTreeMap<(String, String), usize> = BTreeMap::new();
        for (index, record) in self.records.iter().enumerate() {
            let slot = (record.collection.clone(), record.key.clone());
            match best.get_mut(&slot) {
                Some(current) => {
                    if record.precedes(&self.records[*current]) {
                        *current = index;
                    }
                }
                None => {
                    best.insert(slot, index);
                }
            }
        }
        let keep: BTreeSet<usize> = best.into_values().collect();
        let before = self.records.len();
        self.records = self
            .records
            .drain(..)
            .enumerate()
            .filter_map(|(index, record)| keep.contains(&index).then_some(record))
            .collect();
        before - self.records.len()
    }

    /// Returns the non-sensitive view of every record, in deterministic order.
    /// Payload bytes and device ids are intentionally absent.
    pub fn public_view(&self) -> Vec<JournalEntryView> {
        self.ordered()
            .into_iter()
            .map(|record| JournalEntryView {
                id: record.id,
                collection: record.collection.clone(),
                key: record.key.clone(),
                timestamp: record.timestamp,
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn journal_at(device: &str, tick: u64) -> (ChangeJournal, ManualClock) {
        let clock = ManualClock::new(tick);
        let journal = ChangeJournal::new(device, Box::new(clock.clone()));
        (journal, clock)
    }

    #[test]
    fn new_journal_is_empty_with_first_id_one() {
        let (journal, _) = journal_at("dev-a", 10);
        assert!(journal.is_empty());
        assert_eq!(journal.len(), 0);
        assert_eq!(journal.latest_version(), 0);
        assert_eq!(journal.device_id(), "dev-a");
    }

    #[test]
    fn record_uses_injected_clock_for_timestamp() {
        let (mut journal, clock) = journal_at("dev-a", 100);
        let first = journal.record("prefs", "theme", b"dark".to_vec()).unwrap();
        assert_eq!(first.timestamp, 100);
        clock.advance(5);
        let second = journal.record("prefs", "lang", b"en".to_vec()).unwrap();
        assert_eq!(second.timestamp, 105);
        assert_eq!(first.id, 1);
        assert_eq!(second.id, 2);
    }

    #[test]
    fn record_at_allows_explicit_timestamps() {
        let (mut journal, _) = journal_at("dev-a", 999);
        let record = journal
            .record_at("bookmarks", "home", vec![1, 2, 3], 42)
            .unwrap();
        assert_eq!(record.timestamp, 42);
        assert_eq!(record.device_id, "dev-a");
    }

    #[test]
    fn injected_clock_can_go_backwards_without_validation() {
        let (mut journal, clock) = journal_at("dev-a", 200);
        journal.record("c", "k", vec![]).unwrap();
        clock.set(1);
        let record = journal.record("c", "k2", vec![]).unwrap();
        assert_eq!(record.timestamp, 1);
    }

    #[test]
    fn empty_device_id_is_normalized() {
        let journal = ChangeJournal::new("", Box::new(ManualClock::new(0)));
        assert_eq!(journal.device_id(), "unknown-device");
    }

    #[test]
    fn rejects_empty_collection_and_key() {
        let (mut journal, _) = journal_at("dev-a", 1);
        assert_eq!(
            journal.record("", "k", vec![]),
            Err(ChangeError::EmptyCollection)
        );
        assert_eq!(journal.record("c", "", vec![]), Err(ChangeError::EmptyKey));
        assert!(journal.is_empty());
    }

    #[test]
    fn rejects_duplicate_ids_and_does_not_advance_on_failure() {
        let (mut journal, _) = journal_at("dev-a", 1);
        let first = journal.record("c", "k", vec![1]).unwrap();
        let duplicate = first.clone();
        assert_eq!(
            journal.append(duplicate),
            Err(ChangeError::DuplicateId(first.id))
        );
        // The failed append must not have consumed a version.
        let next = journal.record("c", "k2", vec![2]).unwrap();
        assert_eq!(next.id, first.id + 1);
    }

    #[test]
    fn append_advances_next_id_past_foreign_record() {
        let (mut journal, _) = journal_at("dev-a", 1);
        let foreign = ChangeRecord::new(50, "c", "k", vec![], 1, "dev-b");
        journal.append(foreign).unwrap();
        let local = journal.record("c", "k2", vec![]).unwrap();
        assert_eq!(local.id, 51);
    }

    #[test]
    fn ordering_is_deterministic_and_ignores_insertion_order() {
        let (mut first, _) = journal_at("dev-a", 1);
        let (mut second, _) = journal_at("dev-a", 1);
        let records = vec![
            ChangeRecord::new(3, "z", "a", vec![9], 7, "dev-a"),
            ChangeRecord::new(1, "a", "z", vec![8], 9, "dev-a"),
            ChangeRecord::new(2, "a", "a", vec![7], 3, "dev-a"),
            ChangeRecord::new(4, "a", "a", vec![6], 3, "dev-a"),
        ];
        for record in &records {
            first.append(record.clone()).unwrap();
        }
        for record in records.iter().rev() {
            second.append(record.clone()).unwrap();
        }
        let first_order: Vec<u64> = first.ordered().iter().map(|r| r.id).collect();
        let second_order: Vec<u64> = second.ordered().iter().map(|r| r.id).collect();
        assert_eq!(first_order, second_order);
        assert_eq!(first_order, vec![2, 4, 1, 3]);
    }

    #[test]
    fn canonical_key_ignores_value_bytes() {
        let a = ChangeRecord::new(1, "c", "k", vec![1], 5, "d");
        let b = ChangeRecord::new(1, "c", "k", vec![2, 3], 5, "d");
        assert_eq!(a.canonical_key(), b.canonical_key());
    }

    #[test]
    fn lww_precedence_uses_timestamp_then_device_then_id() {
        let low = ChangeRecord::new(1, "c", "k", vec![], 10, "aaa");
        let newer = ChangeRecord::new(1, "c", "k", vec![], 11, "aaa");
        assert!(newer.precedes(&low));
        assert!(!low.precedes(&newer));

        let tie_device = ChangeRecord::new(1, "c", "k", vec![], 10, "bbb");
        assert!(tie_device.precedes(&low));
        let tie_id = ChangeRecord::new(2, "c", "k", vec![], 10, "aaa");
        assert!(tie_id.precedes(&low));
        assert!(lww_precedes(&tie_id, &low));
    }

    #[test]
    fn compaction_keeps_only_winner_per_slot() {
        let (mut journal, _) = journal_at("dev-a", 1);
        journal
            .append(ChangeRecord::new(1, "prefs", "theme", vec![1], 1, "dev-a"))
            .unwrap();
        journal
            .append(ChangeRecord::new(2, "prefs", "theme", vec![2], 5, "dev-b"))
            .unwrap();
        journal
            .append(ChangeRecord::new(3, "prefs", "lang", vec![3], 2, "dev-a"))
            .unwrap();
        assert_eq!(journal.compact(), 1);
        assert_eq!(journal.len(), 2);
        assert_eq!(journal.find("prefs", "theme").unwrap().value, vec![2]);
        assert_eq!(journal.find("prefs", "lang").unwrap().value, vec![3]);
    }

    #[test]
    fn compaction_is_idempotent() {
        let (mut journal, _) = journal_at("dev-a", 1);
        for id in 1..=4 {
            journal
                .append(ChangeRecord::new(id, "c", "k", vec![id as u8], id, "dev-a"))
                .unwrap();
        }
        assert_eq!(journal.compact(), 3);
        assert_eq!(journal.compact(), 0);
        assert_eq!(journal.len(), 1);
    }

    #[test]
    fn compaction_of_empty_journal_removes_nothing() {
        let (mut journal, _) = journal_at("dev-a", 1);
        assert_eq!(journal.compact(), 0);
        assert!(journal.is_empty());
    }

    #[test]
    fn public_view_excludes_value_and_device_id() {
        let (mut journal, _) = journal_at("sensitive-device", 1);
        journal
            .append(ChangeRecord::new(
                7,
                "secrets",
                "token",
                b"super-secret".to_vec(),
                99,
                "sensitive-device",
            ))
            .unwrap();
        let view = journal.public_view();
        assert_eq!(view.len(), 1);
        assert_eq!(view[0].id, 7);
        assert_eq!(view[0].collection, "secrets");
        assert_eq!(view[0].key, "token");
        assert_eq!(view[0].timestamp, 99);
        // No payload or device fields even exist on the view type.
        let rendered = format!("{:?}", view[0]);
        assert!(!rendered.contains("super-secret"));
        assert!(!rendered.contains("sensitive-device"));
    }

    #[test]
    fn public_view_is_in_canonical_order() {
        let (mut journal, _) = journal_at("dev-a", 1);
        journal
            .append(ChangeRecord::new(2, "z", "k", vec![], 1, "dev-a"))
            .unwrap();
        journal
            .append(ChangeRecord::new(1, "a", "k", vec![], 1, "dev-a"))
            .unwrap();
        let view = journal.public_view();
        assert_eq!(
            view.iter()
                .map(|entry| entry.collection.as_str())
                .collect::<Vec<_>>(),
            vec!["a", "z"]
        );
    }

    #[test]
    fn debug_output_does_not_leak_payloads_to_public_view_tests() {
        let (mut journal, _) = journal_at("dev-a", 1);
        journal.record("c", "k", b"needle".to_vec()).unwrap();
        // The raw journal keeps the payload (it is the sync source of truth),
        // while the extension-facing projection has no value field at all.
        // `Vec<u8>` Debug prints numeric bytes, not the source string.
        assert!(format!("{:?}", journal.records()).contains("value:"));
        assert!(!format!("{:?}", journal.public_view()).contains("value:"));
    }
}
