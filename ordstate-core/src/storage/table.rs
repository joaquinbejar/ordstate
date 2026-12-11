//! Generic safe, zero-dependency, pre-sized open-addressing hash table with
//! caller-seeded SipHash-1-3 and backward-shift deletion.
//!
//! Used by both `AliasIndex` (`ClOrdId`/`VenueOrderId`) and the `ExecId`
//! seen-report lookup index. Allocates once at construction and maintains
//! load factor `<= 50%` with zero tombstones.

use crate::error::StorageError;

/// Trait for keys stored in [`OpenAddrTable`].
pub trait TableKey: Copy + Eq {
    /// Computes a 64-bit keyed hash using the table's 128-bit SipHash-1-3 seed.
    fn keyed_hash(&self, k0: u64, k1: u64) -> u64;
}

/// Pure-safe-Rust SipHash-1-3 over an arbitrary byte slice.
#[inline]
#[must_use]
pub fn siphash_1_3(k0: u64, k1: u64, data: &[u8]) -> u64 {
    let mut v0 = k0 ^ 0x736f_6d65_7073_6575;
    let mut v1 = k1 ^ 0x646f_7261_6e64_6f6d;
    let mut v2 = k0 ^ 0x6c79_6765_6e65_7261;
    let mut v3 = k1 ^ 0x7465_6462_7974_6573;

    let (chunks, rem) = data.as_chunks::<8>();
    for &buf in chunks {
        let m = u64::from_le_bytes(buf);
        v3 ^= m;
        sip_round(&mut v0, &mut v1, &mut v2, &mut v3);
        v0 ^= m;
    }

    let mut b = ((data.len() as u64) & 0xff) << 56;
    for (i, &byte) in rem.iter().enumerate() {
        b |= u64::from(byte) << (i * 8);
    }

    v3 ^= b;
    sip_round(&mut v0, &mut v1, &mut v2, &mut v3);
    v0 ^= b;

    v2 ^= 0xff;
    sip_round(&mut v0, &mut v1, &mut v2, &mut v3);
    sip_round(&mut v0, &mut v1, &mut v2, &mut v3);
    sip_round(&mut v0, &mut v1, &mut v2, &mut v3);

    v0 ^ v1 ^ v2 ^ v3
}

#[inline]
fn sip_round(v0: &mut u64, v1: &mut u64, v2: &mut u64, v3: &mut u64) {
    *v0 = v0.wrapping_add(*v1);
    *v1 = v1.rotate_left(13);
    *v1 ^= *v0;
    *v0 = v0.rotate_left(32);

    *v2 = v2.wrapping_add(*v3);
    *v3 = v3.rotate_left(16);
    *v3 ^= *v2;

    *v0 = v0.wrapping_add(*v3);
    *v3 = v3.rotate_left(21);
    *v3 ^= *v0;

    *v2 = v2.wrapping_add(*v1);
    *v1 = v1.rotate_left(17);
    *v1 ^= *v2;
    *v2 = v2.rotate_left(32);
}

#[derive(Debug, Clone, Copy)]
struct Bucket<K, V> {
    key: K,
    value: V,
    hash: u64,
}

/// Fixed-capacity open-addressing hash table (load factor `<= 50%`, backward-shift deletion).
#[derive(Debug, Clone)]
pub struct OpenAddrTable<K, V> {
    buckets: Vec<Option<Bucket<K, V>>>,
    mask: usize,
    len: usize,
    max_entries: usize,
    k0: u64,
    k1: u64,
    resource_name: &'static str,
}

impl<K: TableKey, V: Copy> OpenAddrTable<K, V> {
    /// Creates a pre-allocated table holding up to `max_entries` items at `<= 50%` load.
    ///
    /// # Panics
    /// Panics if the table capacity overflows or allocation fails. Prefer [`Self::try_new`]
    /// for fallible construction from untrusted configuration.
    #[must_use]
    pub fn new(max_entries: usize, hash_seed: [u8; 16], resource_name: &'static str) -> Self {
        Self::try_new(max_entries, hash_seed, resource_name)
            .expect("OpenAddrTable allocation failed")
    }

    /// Fallibly creates a pre-allocated table holding up to `max_entries` items at `<= 50%` load.
    ///
    /// # Errors
    /// Returns [`StorageError::CapacityExceeded`] if capacity arithmetic overflows or
    /// backing allocation fails.
    pub fn try_new(
        max_entries: usize,
        hash_seed: [u8; 16],
        resource_name: &'static str,
    ) -> Result<Self, StorageError> {
        let mut lo = [0u8; 8];
        let mut hi = [0u8; 8];
        lo.copy_from_slice(&hash_seed[0..8]);
        hi.copy_from_slice(&hash_seed[8..16]);
        let k0 = u64::from_le_bytes(lo);
        let k1 = u64::from_le_bytes(hi);

        let table_cap = if max_entries == 0 {
            0
        } else {
            max_entries
                .checked_mul(2)
                .map(|n| n.max(4))
                .and_then(usize::checked_next_power_of_two)
                .ok_or(StorageError::CapacityExceeded {
                    resource: resource_name,
                })?
        };

        let mut buckets = Vec::new();
        buckets
            .try_reserve_exact(table_cap)
            .map_err(|_| StorageError::CapacityExceeded {
                resource: resource_name,
            })?;
        buckets.resize_with(table_cap, || None);

        Ok(Self {
            buckets,
            mask: table_cap.saturating_sub(1),
            len: 0,
            max_entries,
            k0,
            k1,
            resource_name,
        })
    }

    /// Returns the number of live entries.
    #[inline]
    #[must_use]
    pub const fn len(&self) -> usize {
        self.len
    }

    /// Returns `true` if the table is empty.
    #[inline]
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Returns the maximum number of entries permitted.
    #[inline]
    #[must_use]
    pub const fn max_entries(&self) -> usize {
        self.max_entries
    }

    /// Returns the number of free entry slots remaining.
    #[inline]
    #[must_use]
    pub const fn free_len(&self) -> usize {
        self.max_entries.saturating_sub(self.len)
    }

    /// Returns `true` if `additional` new entries can be inserted without exceeding capacity.
    #[inline]
    #[must_use]
    pub const fn has_capacity_for(&self, additional: usize) -> bool {
        self.len.saturating_add(additional) <= self.max_entries
    }

    /// Computes the keyed SipHash-1-3 of `key` for reuse across lookup/insert/remove calls.
    #[inline]
    #[must_use]
    pub fn hash_key(&self, key: &K) -> u64 {
        key.keyed_hash(self.k0, self.k1)
    }

    /// Looks up `key` in expected `O(1)` time.
    #[inline]
    #[must_use]
    pub fn get(&self, key: &K) -> Option<V> {
        if self.buckets.is_empty() {
            return None;
        }
        let hash = key.keyed_hash(self.k0, self.k1);
        self.get_hashed(key, hash)
    }

    /// Looks up `key` using a precomputed `hash` from [`Self::hash_key`].
    #[inline]
    #[must_use]
    pub fn get_hashed(&self, key: &K, hash: u64) -> Option<V> {
        if self.buckets.is_empty() {
            return None;
        }
        let mut idx = (hash as usize) & self.mask;
        for _ in 0..self.buckets.len() {
            match self.buckets.get(idx).and_then(|b| b.as_ref()) {
                None => return None,
                Some(b) if b.hash == hash && b.key == *key => return Some(b.value),
                Some(_) => idx = (idx + 1) & self.mask,
            }
        }
        None
    }

    /// Looks up `key` mutably in expected `O(1)` time.
    #[inline]
    pub fn get_mut(&mut self, key: &K) -> Option<&mut V> {
        if self.buckets.is_empty() {
            return None;
        }
        let hash = key.keyed_hash(self.k0, self.k1);
        self.get_mut_hashed(key, hash)
    }

    /// Looks up `key` mutably using a precomputed `hash` from [`Self::hash_key`].
    #[inline]
    pub fn get_mut_hashed(&mut self, key: &K, hash: u64) -> Option<&mut V> {
        if self.buckets.is_empty() {
            return None;
        }
        let mut idx = (hash as usize) & self.mask;
        let len = self.buckets.len();
        for _ in 0..len {
            let found = match self.buckets.get(idx).and_then(|b| b.as_ref()) {
                None => return None,
                Some(b) if b.hash == hash && b.key == *key => true,
                Some(_) => false,
            };
            if found {
                return self
                    .buckets
                    .get_mut(idx)
                    .and_then(|b| b.as_mut())
                    .map(|b| &mut b.value);
            }
            idx = (idx + 1) & self.mask;
        }
        None
    }

    /// Inserts `(key, value)` or updates an existing entry's value, returning the previous value.
    ///
    /// # Errors
    /// Returns [`StorageError::CapacityExceeded`] if inserting a new key would exceed `max_entries`.
    #[inline]
    pub fn insert(&mut self, key: K, value: V) -> Result<Option<V>, StorageError> {
        if self.buckets.is_empty() {
            return Err(StorageError::CapacityExceeded {
                resource: self.resource_name,
            });
        }
        let hash = key.keyed_hash(self.k0, self.k1);
        self.insert_hashed(key, value, hash)
    }

    /// Inserts `(key, value)` or updates an existing entry using a precomputed `hash`.
    ///
    /// # Errors
    /// Returns [`StorageError::CapacityExceeded`] if inserting a new key would exceed `max_entries`.
    #[inline]
    pub fn insert_hashed(
        &mut self,
        key: K,
        value: V,
        hash: u64,
    ) -> Result<Option<V>, StorageError> {
        if self.buckets.is_empty() {
            return Err(StorageError::CapacityExceeded {
                resource: self.resource_name,
            });
        }
        let mut idx = (hash as usize) & self.mask;
        for _ in 0..self.buckets.len() {
            let Some(slot) = self.buckets.get_mut(idx) else {
                break;
            };
            match slot {
                None => {
                    if self.len >= self.max_entries {
                        return Err(StorageError::CapacityExceeded {
                            resource: self.resource_name,
                        });
                    }
                    *slot = Some(Bucket { key, value, hash });
                    self.len += 1;
                    return Ok(None);
                }
                Some(b) if b.hash == hash && b.key == key => {
                    let prev = b.value;
                    b.value = value;
                    return Ok(Some(prev));
                }
                Some(_) => {
                    idx = (idx + 1) & self.mask;
                }
            }
        }
        Err(StorageError::CapacityExceeded {
            resource: self.resource_name,
        })
    }

    /// Single-probe entry insert: if `key` is already present, returns `Ok(Some(existing))`
    /// without modifying the table; otherwise inserts `(key, value)` and returns `Ok(None)`.
    ///
    /// # Errors
    /// Returns [`StorageError::CapacityExceeded`] if `key` is absent and the table is at capacity.
    #[inline]
    pub fn insert_if_absent_hashed(
        &mut self,
        key: K,
        value: V,
        hash: u64,
    ) -> Result<Option<V>, StorageError> {
        if self.buckets.is_empty() {
            return Err(StorageError::CapacityExceeded {
                resource: self.resource_name,
            });
        }
        let mut idx = (hash as usize) & self.mask;
        for _ in 0..self.buckets.len() {
            let Some(slot) = self.buckets.get_mut(idx) else {
                break;
            };
            match slot {
                None => {
                    if self.len >= self.max_entries {
                        return Err(StorageError::CapacityExceeded {
                            resource: self.resource_name,
                        });
                    }
                    *slot = Some(Bucket { key, value, hash });
                    self.len += 1;
                    return Ok(None);
                }
                Some(b) if b.hash == hash && b.key == key => {
                    return Ok(Some(b.value));
                }
                Some(_) => {
                    idx = (idx + 1) & self.mask;
                }
            }
        }
        Err(StorageError::CapacityExceeded {
            resource: self.resource_name,
        })
    }

    /// Removes `key` using backward-shift deletion (no tombstones), returning its value if present.
    #[inline]
    pub fn remove(&mut self, key: &K) -> Option<V> {
        if self.buckets.is_empty() {
            return None;
        }
        let hash = key.keyed_hash(self.k0, self.k1);
        self.remove_hashed(key, hash)
    }

    /// Removes `key` using a precomputed `hash` and backward-shift deletion.
    #[inline]
    pub fn remove_hashed(&mut self, key: &K, hash: u64) -> Option<V> {
        if self.buckets.is_empty() {
            return None;
        }
        let mut idx = (hash as usize) & self.mask;
        let mut found = None;
        for _ in 0..self.buckets.len() {
            match self.buckets.get(idx).and_then(|b| b.as_ref()) {
                None => return None,
                Some(b) if b.hash == hash && b.key == *key => {
                    found = Some((idx, b.value));
                    break;
                }
                Some(_) => idx = (idx + 1) & self.mask,
            }
        }
        let (mut hole, removed_val) = found?;
        if let Some(slot) = self.buckets.get_mut(hole) {
            *slot = None;
        }
        self.len -= 1;

        // Backward-shift subsequent buckets whose ideal index lies at or before `hole` (cyclically).
        let mut cur = (hole + 1) & self.mask;
        for _ in 0..self.buckets.len() {
            let Some(next_bucket) = self.buckets.get(cur).and_then(|b| *b) else {
                break;
            };
            let ideal = (next_bucket.hash as usize) & self.mask;
            let dist_cur = cur.wrapping_sub(ideal) & self.mask;
            let dist_hole = hole.wrapping_sub(ideal) & self.mask;
            if dist_hole < dist_cur {
                if let Some(dst) = self.buckets.get_mut(hole) {
                    *dst = Some(next_bucket);
                }
                if let Some(src) = self.buckets.get_mut(cur) {
                    *src = None;
                }
                hole = cur;
            }
            cur = (cur + 1) & self.mask;
        }

        Some(removed_val)
    }

    /// Iterates over all live `(K, V)` pairs.
    #[inline]
    pub fn iter(&self) -> impl Iterator<Item = (K, V)> + '_ {
        self.buckets
            .iter()
            .filter_map(|b| b.as_ref().map(|entry| (entry.key, entry.value)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use std::collections::HashMap;

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    struct TestKey(u32);

    impl TableKey for TestKey {
        fn keyed_hash(&self, k0: u64, k1: u64) -> u64 {
            siphash_1_3(k0, k1, &self.0.to_le_bytes())
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    struct CollidingKey(u32);

    impl TableKey for CollidingKey {
        fn keyed_hash(&self, _k0: u64, _k1: u64) -> u64 {
            // Adversarial: every key hashes to the exact same bucket.
            42
        }
    }

    #[test]
    fn test_adversarial_collisions_and_backward_shift() {
        let mut table = OpenAddrTable::new(16, [7u8; 16], "test");
        for i in 0..16u32 {
            assert_eq!(table.insert(CollidingKey(i), i * 10), Ok(None));
        }
        assert!(table.insert(CollidingKey(99), 990).is_err());

        // Delete every even key and verify all odd keys remain reachable.
        for i in (0..16u32).step_by(2) {
            assert_eq!(table.remove(&CollidingKey(i)), Some(i * 10));
        }
        for i in 0..16u32 {
            if i % 2 == 0 {
                assert_eq!(table.get(&CollidingKey(i)), None);
            } else {
                assert_eq!(table.get(&CollidingKey(i)), Some(i * 10));
            }
        }
        // Re-insert into freed capacity.
        for i in 100..108u32 {
            assert_eq!(table.insert(CollidingKey(i), i), Ok(None));
        }
        assert_eq!(table.len(), 16);
    }

    proptest! {
        #[test]
        fn prop_open_addr_table_matches_hashmap_under_churn(
            ops in proptest::collection::vec((0u8..=2, 0u32..48, any::<u32>()), 1..300)
        ) {
            let max_entries = 32usize;
            let mut table = OpenAddrTable::new(max_entries, [0xAB; 16], "prop");
            let mut model: HashMap<u32, u32> = HashMap::new();

            for (op, k, v) in ops {
                match op {
                    0 => {
                        if model.contains_key(&k) || model.len() < max_entries {
                            let res = table.insert(TestKey(k), v).expect("within cap");
                            prop_assert_eq!(res, model.insert(k, v));
                        } else {
                            prop_assert!(table.insert(TestKey(k), v).is_err());
                        }
                    }
                    1 => {
                        prop_assert_eq!(table.remove(&TestKey(k)), model.remove(&k));
                    }
                    _ => {
                        prop_assert_eq!(table.get(&TestKey(k)), model.get(&k).copied());
                    }
                }
                prop_assert_eq!(table.len(), model.len());
            }
            for (&k, &v) in &model {
                prop_assert_eq!(table.get(&TestKey(k)), Some(v));
            }
        }
    }
}
