//! Deterministic reconciliation of two sets of change records.
//!
//! # Policy
//!
//! Records are grouped by their logical slot `(collection, key)`. For each
//! slot, the best local and best remote record are compared.
//!
//! * [`ConflictPolicy::LastWriterWins`] (the default) picks the record with
//!   the greatest `(timestamp, device_id, id)` precedence tuple — see
//!   [`ChangeRecord::precedes`] — and puts it in [`MergeOutcome::applied`].
//!   Divergent values are resolved silently and deterministically; a device
//!   id and record id break timestamp ties so the winner is always total.
//! * [`ConflictPolicy::ExplicitConflict`] does **not** auto-apply a slot where
//!   both replicas hold a record with differing content. It emits a
//!   [`Conflict`] instead, including the `lww_winner` that last-writer-wins
//!   would have chosen. Non-conflicting slots are still applied. The caller
//!   is responsible for resolving conflicts and re-running the merge.
//!
//! [`MergeOutcome::applied`] is a description of the **resolved state** (one
//! winning record per slot), not an ever-growing diff. Re-running [`reconcile`]
//! with the same inputs returns the same output, and applying that output to
//! a journal via [`ChangeJournal::apply`] is idempotent.

use std::collections::BTreeMap;

use crate::journal::{lww_precedes, ChangeRecord};

/// How divergent edits to the same `(collection, key)` slot are handled.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ConflictPolicy {
    /// Silently choose the higher-precedence record. This is the default.
    #[default]
    LastWriterWins,
    /// Report divergent slots as conflicts and leave them unresolved.
    ExplicitConflict,
}

impl ConflictPolicy {
    pub fn as_str(self) -> &'static str {
        match self {
            ConflictPolicy::LastWriterWins => "last-writer-wins",
            ConflictPolicy::ExplicitConflict => "explicit-conflict",
        }
    }
}

/// A slot where both replicas hold a differing record under
/// [`ConflictPolicy::ExplicitConflict`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    pub collection: String,
    pub key: String,
    /// The winning local record for this slot.
    pub local: ChangeRecord,
    /// The winning remote record for this slot.
    pub remote: ChangeRecord,
    /// The record last-writer-wins would select, provided for reference.
    /// Nothing is applied for this slot until the caller decides.
    pub lww_winner: ChangeRecord,
}

/// Result of [`reconcile`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MergeOutcome {
    /// One winning record per non-conflicting slot, in deterministic
    /// `(collection, key)` order.
    pub applied: Vec<ChangeRecord>,
    /// Divergent slots, in deterministic `(collection, key)` order.
    pub conflicts: Vec<Conflict>,
}

impl MergeOutcome {
    pub fn is_empty(&self) -> bool {
        self.applied.is_empty() && self.conflicts.is_empty()
    }

    pub fn has_conflicts(&self) -> bool {
        !self.conflicts.is_empty()
    }

    pub fn applied_count(&self) -> usize {
        self.applied.len()
    }
}

/// Records grouped by slot: `(collection, key)` → (local, remote) records.
type Slots<'a> = BTreeMap<(String, String), (Vec<&'a ChangeRecord>, Vec<&'a ChangeRecord>)>;

/// Reconciles `local` and `remote` record sets under `policy`.
///
/// Neither input is mutated. Duplicate ids within a single side are reduced
/// to the highest-precedence record for their slot. The result is fully
/// deterministic: identical inputs (in any input order) yield identical
/// output.
pub fn reconcile(
    local: &[ChangeRecord],
    remote: &[ChangeRecord],
    policy: ConflictPolicy,
) -> MergeOutcome {
    let mut slots: Slots<'_> = BTreeMap::new();
    for record in local {
        slots
            .entry((record.collection.clone(), record.key.clone()))
            .or_default()
            .0
            .push(record);
    }
    for record in remote {
        slots
            .entry((record.collection.clone(), record.key.clone()))
            .or_default()
            .1
            .push(record);
    }

    let mut outcome = MergeOutcome::default();
    for ((collection, key), (locals, remotes)) in slots {
        let best_local = best(locals.into_iter());
        let best_remote = best(remotes.into_iter());
        match (best_local, best_remote) {
            (None, None) => {}
            (Some(local), None) => outcome.applied.push(local.clone()),
            (None, Some(remote)) => outcome.applied.push(remote.clone()),
            (Some(local), Some(remote)) => {
                if lww_precedes(remote, local) {
                    if policy == ConflictPolicy::ExplicitConflict && local != remote {
                        outcome.conflicts.push(Conflict {
                            collection,
                            key,
                            local: local.clone(),
                            remote: remote.clone(),
                            lww_winner: remote.clone(),
                        });
                    } else {
                        outcome.applied.push(remote.clone());
                    }
                } else if policy == ConflictPolicy::ExplicitConflict && local != remote {
                    outcome.conflicts.push(Conflict {
                        collection,
                        key,
                        local: local.clone(),
                        remote: remote.clone(),
                        lww_winner: local.clone(),
                    });
                } else {
                    outcome.applied.push(local.clone());
                }
            }
        }
    }
    outcome
}

fn best<'a>(records: impl Iterator<Item = &'a ChangeRecord>) -> Option<&'a ChangeRecord> {
    records.max_by(|a, b| {
        if a.precedes(b) {
            std::cmp::Ordering::Greater
        } else if b.precedes(a) {
            std::cmp::Ordering::Less
        } else {
            std::cmp::Ordering::Equal
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::journal::{ChangeJournal, ManualClock};

    fn record(id: u64, key: &str, value: u8, timestamp: u64, device: &str) -> ChangeRecord {
        ChangeRecord::new(id, "settings", key, vec![value], timestamp, device)
    }

    fn journal(device: &str) -> ChangeJournal {
        ChangeJournal::new(device, Box::new(ManualClock::new(0)))
    }

    #[test]
    fn empty_inputs_produce_empty_outcome() {
        let outcome = reconcile(&[], &[], ConflictPolicy::LastWriterWins);
        assert!(outcome.is_empty());
        assert_eq!(outcome.applied_count(), 0);
        assert!(!outcome.has_conflicts());
    }

    #[test]
    fn local_only_records_are_applied() {
        let local = vec![record(1, "a", 1, 10, "dev-a")];
        let outcome = reconcile(&local, &[], ConflictPolicy::LastWriterWins);
        assert_eq!(outcome.applied, local);
        assert!(outcome.conflicts.is_empty());
    }

    #[test]
    fn remote_only_records_are_applied() {
        let remote = vec![record(1, "a", 1, 10, "dev-b")];
        let outcome = reconcile(&[], &remote, ConflictPolicy::LastWriterWins);
        assert_eq!(outcome.applied, remote);
    }

    #[test]
    fn lww_picks_higher_timestamp_regardless_of_argument_order() {
        let older = record(1, "theme", 1, 10, "dev-a");
        let newer = record(2, "theme", 2, 20, "dev-b");
        let forward = reconcile(
            std::slice::from_ref(&older),
            std::slice::from_ref(&newer),
            ConflictPolicy::LastWriterWins,
        );
        let reverse = reconcile(
            std::slice::from_ref(&newer),
            std::slice::from_ref(&older),
            ConflictPolicy::LastWriterWins,
        );
        assert_eq!(forward.applied, vec![newer.clone()]);
        assert_eq!(reverse.applied, vec![newer]);
    }

    #[test]
    fn lww_breaks_timestamp_tie_by_device_then_id() {
        let a = record(1, "k", 1, 50, "aaa");
        let b = record(2, "k", 2, 50, "bbb");
        let outcome = reconcile(
            &[a],
            std::slice::from_ref(&b),
            ConflictPolicy::LastWriterWins,
        );
        assert_eq!(outcome.applied, vec![b]);
    }

    #[test]
    fn lww_yields_no_conflicts() {
        let a = record(1, "k", 1, 10, "dev-a");
        let b = record(2, "k", 2, 20, "dev-b");
        let outcome = reconcile(&[a], &[b], ConflictPolicy::LastWriterWins);
        assert!(!outcome.has_conflicts());
    }

    #[test]
    fn explicit_conflict_reports_divergent_slot() {
        let a = record(1, "k", 1, 10, "dev-a");
        let b = record(2, "k", 2, 20, "dev-b");
        let outcome = reconcile(
            std::slice::from_ref(&a),
            std::slice::from_ref(&b),
            ConflictPolicy::ExplicitConflict,
        );
        assert!(outcome.applied.is_empty());
        assert_eq!(outcome.conflicts.len(), 1);
        let conflict = &outcome.conflicts[0];
        assert_eq!(conflict.collection, "settings");
        assert_eq!(conflict.key, "k");
        assert_eq!(conflict.local, a);
        assert_eq!(conflict.remote, b.clone());
        assert_eq!(conflict.lww_winner, b);
    }

    #[test]
    fn explicit_conflict_still_applies_nonconflicting_slots() {
        let shared_a = record(1, "shared", 1, 10, "dev-a");
        let shared_b = record(2, "shared", 2, 20, "dev-b");
        let only_local = record(3, "local", 3, 30, "dev-a");
        let only_remote = record(4, "remote", 4, 40, "dev-b");
        let outcome = reconcile(
            &[shared_a, only_local.clone()],
            &[shared_b, only_remote.clone()],
            ConflictPolicy::ExplicitConflict,
        );
        assert_eq!(outcome.conflicts.len(), 1);
        assert_eq!(outcome.applied, vec![only_local, only_remote]);
    }

    #[test]
    fn byte_identical_records_are_not_conflicts() {
        let record = record(1, "k", 7, 10, "dev-a");
        let outcome = reconcile(
            std::slice::from_ref(&record),
            std::slice::from_ref(&record),
            ConflictPolicy::ExplicitConflict,
        );
        assert!(outcome.conflicts.is_empty());
        assert_eq!(outcome.applied, vec![record]);
    }

    #[test]
    fn multiple_slots_are_ordered_deterministically() {
        let local = vec![
            record(1, "z", 1, 10, "dev-a"),
            record(2, "a", 2, 10, "dev-a"),
        ];
        let forward = reconcile(&local, &[], ConflictPolicy::LastWriterWins);
        let reverse = reconcile(
            &local.iter().rev().cloned().collect::<Vec<_>>(),
            &[],
            ConflictPolicy::LastWriterWins,
        );
        let keys: Vec<&str> = forward.applied.iter().map(|r| r.key.as_str()).collect();
        assert_eq!(keys, vec!["a", "z"]);
        assert_eq!(forward, reverse);
    }

    #[test]
    fn duplicates_within_a_side_reduce_to_best() {
        let old = record(1, "k", 1, 10, "dev-a");
        let new = record(2, "k", 2, 30, "dev-a");
        let outcome = reconcile(&[], &[new.clone(), old], ConflictPolicy::LastWriterWins);
        assert_eq!(outcome.applied, vec![new]);
    }

    #[test]
    fn applying_outcome_to_journal_is_replay_idempotent() {
        let local = vec![record(1, "a", 1, 10, "dev-a")];
        let remote = vec![record(2, "b", 2, 20, "dev-b")];
        let outcome = reconcile(&local, &remote, ConflictPolicy::LastWriterWins);
        let mut target = journal("dev-a");
        let mut inserted = 0;
        for record in &outcome.applied {
            if target.apply(record).unwrap() {
                inserted += 1;
            }
            assert!(!target.apply(record).unwrap());
        }
        assert_eq!(inserted, 2);
        assert_eq!(target.len(), 2);
    }

    #[test]
    fn reconciling_after_apply_is_stable() {
        let local = vec![record(1, "a", 1, 10, "dev-a")];
        let remote = vec![record(2, "a", 2, 20, "dev-b")];
        let first = reconcile(&local, &remote, ConflictPolicy::LastWriterWins);
        assert_eq!(first.applied.len(), 1);
        // Feed the merged state back in: the resolved winner is unchanged.
        let second = reconcile(&first.applied, &remote, ConflictPolicy::LastWriterWins);
        assert_eq!(second.applied, first.applied);
        assert!(second.conflicts.is_empty());
    }

    #[test]
    fn policy_names_are_stable() {
        assert_eq!(ConflictPolicy::default(), ConflictPolicy::LastWriterWins);
        assert_eq!(ConflictPolicy::LastWriterWins.as_str(), "last-writer-wins");
        assert_eq!(
            ConflictPolicy::ExplicitConflict.as_str(),
            "explicit-conflict"
        );
    }

    #[test]
    fn cross_collection_same_key_are_distinct_slots() {
        let a = ChangeRecord::new(1, "bookmarks", "k", vec![1], 1, "dev-a");
        let b = ChangeRecord::new(2, "history", "k", vec![2], 1, "dev-b");
        let outcome = reconcile(
            std::slice::from_ref(&a),
            std::slice::from_ref(&b),
            ConflictPolicy::ExplicitConflict,
        );
        assert_eq!(outcome.applied, vec![a, b]);
        assert!(outcome.conflicts.is_empty());
    }
}
