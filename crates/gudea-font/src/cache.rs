//! Bounded least-recently-used cache of glyph coverage masks.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use crate::mask::CoverageMask;

/// `(face id, quantized size, glyph id)`.
///
/// The size is stored as pixels-per-em multiplied by 64 and rounded, so
/// fractional CSS sizes that map to the same outline scale share an entry.
pub type CacheKey = (u64, u32, u32);

/// Encodes a size as the cache's quantized component.
pub fn quantize_size(ppem: f32) -> u32 {
    if !ppem.is_finite() || ppem <= 0.0 {
        0
    } else {
        (ppem * 64.0).round().clamp(1.0, u32::MAX as f32) as u32
    }
}

#[derive(Debug, Default)]
struct Lru {
    values: HashMap<CacheKey, Arc<CoverageMask>>,
    order: VecDeque<CacheKey>,
    evictions: usize,
}

/// A thread-safe, bounded LRU of [`CoverageMask`]s.
///
/// `get` promotes an entry to most-recently-used; `insert` evicts the
/// least-recently-used entry when the cache is full. Capacity is at least 1.
#[derive(Debug)]
pub struct GlyphCache {
    capacity: usize,
    inner: Mutex<Lru>,
}

impl GlyphCache {
    /// A cache holding at most `capacity` masks (minimum 1).
    pub fn new(capacity: usize) -> GlyphCache {
        GlyphCache {
            capacity: capacity.max(1),
            inner: Mutex::new(Lru::default()),
        }
    }

    /// The configured maximum number of entries.
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Current number of entries.
    pub fn len(&self) -> usize {
        self.lock().values.len()
    }

    /// `true` when no masks are cached.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Number of entries removed by capacity eviction so far.
    pub fn evictions(&self) -> usize {
        self.lock().evictions
    }

    /// Looks up `key`, promoting it to most-recently-used.
    pub fn get(&self, key: &CacheKey) -> Option<Arc<CoverageMask>> {
        let mut lru = self.lock();
        let value = lru.values.get(key)?.clone();
        lru.order.retain(|k| k != key);
        lru.order.push_back(*key);
        Some(value)
    }

    /// Inserts `value` under `key`, evicting the LRU entry when full.
    pub fn insert(&self, key: CacheKey, value: Arc<CoverageMask>) {
        let mut lru = self.lock();
        if let std::collections::hash_map::Entry::Occupied(mut e) = lru.values.entry(key) {
            e.insert(value);
            lru.order.retain(|k| k != &key);
            lru.order.push_back(key);
            return;
        }
        if lru.values.len() >= self.capacity {
            if let Some(old) = lru.order.pop_front() {
                lru.values.remove(&old);
                lru.evictions += 1;
            }
        }
        lru.values.insert(key, value);
        lru.order.push_back(key);
    }

    /// Drops all entries (eviction counter is unchanged).
    pub fn clear(&self) {
        let mut lru = self.lock();
        lru.values.clear();
        lru.order.clear();
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Lru> {
        // A poisoned mutex is a bug in a caller holding the guard across a
        // panic; masks are plain data, so recovering is safe and deterministic.
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mask(tag: u8) -> Arc<CoverageMask> {
        Arc::new(CoverageMask {
            width: 1,
            height: 1,
            data: vec![tag],
            left: 0.0,
            top: 0.0,
        })
    }

    #[test]
    fn size_quantization_is_stable_and_clamped() {
        assert_eq!(quantize_size(16.0), 16 * 64);
        assert_eq!(quantize_size(16.001), quantize_size(16.0));
        assert_ne!(quantize_size(16.0), quantize_size(17.0));
        assert_eq!(quantize_size(0.0), 0);
        assert_eq!(quantize_size(-1.0), 0);
        assert_eq!(quantize_size(f32::NAN), 0);
        assert_eq!(quantize_size(f32::INFINITY), 0);
    }

    #[test]
    fn cache_is_bounded_and_evicts_least_recently_used() {
        let cache = GlyphCache::new(2);
        assert_eq!(cache.capacity(), 2); // even a requested 0 is clamped
        cache.insert((1, 1, 1), mask(1));
        cache.insert((1, 1, 2), mask(2));
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.get(&(1, 1, 1)).unwrap().data[0], 1); // promote

        cache.insert((1, 1, 3), mask(3));
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.evictions(), 1);
        assert!(cache.get(&(1, 1, 1)).is_some());
        assert!(cache.get(&(1, 1, 2)).is_none(), "LRU entry was evicted");
        assert!(cache.get(&(1, 1, 3)).is_some());
    }

    #[test]
    fn replacing_a_key_promotes_it_without_eviction() {
        let cache = GlyphCache::new(2);
        cache.insert((7, 1, 1), mask(1));
        cache.insert((7, 1, 2), mask(2));
        cache.insert((7, 1, 1), mask(9));
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.evictions(), 0);
        assert_eq!(cache.get(&(7, 1, 1)).unwrap().data[0], 9);
        cache.insert((7, 1, 3), mask(3));
        assert!(cache.get(&(7, 1, 2)).is_none());
        assert!(cache.get(&(7, 1, 1)).is_some());
    }

    #[test]
    fn clear_empties_but_keeps_capacity_and_eviction_count() {
        let cache = GlyphCache::new(4);
        cache.insert((1, 1, 1), mask(1));
        cache.clear();
        assert!(cache.is_empty());
        assert_eq!(cache.capacity(), 4);
        assert_eq!(cache.evictions(), 0);
    }
}
