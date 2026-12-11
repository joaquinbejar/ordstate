//! Pre-allocated generational slab with deterministic LIFO free-list and
//! permanent slot retirement at `u32::MAX` generation exhaustion.

use crate::error::StorageError;
use crate::types::ids::OrderKey;

#[derive(Debug, Clone)]
struct Slot<T> {
    generation: u32,
    value: Option<T>,
}

/// Fixed-capacity generational slab for order storage.
///
/// Allocates all backing memory once in [`Slab::new`]; never reallocates on
/// `alloc`, `get`, `get_mut`, or `remove`.
#[derive(Debug, Clone)]
pub struct Slab<T> {
    slots: Vec<Slot<T>>,
    free_list: Vec<u32>,
    len: usize,
}

impl<T> Slab<T> {
    /// Creates a new pre-allocated slab with capacity `max_orders`.
    ///
    /// # Panics
    /// Panics if allocation fails. Prefer [`Self::try_new`] for fallible construction.
    #[must_use]
    pub fn new(max_orders: u32) -> Self {
        Self::try_new(max_orders).expect("Slab allocation failed")
    }

    /// Fallibly creates a new pre-allocated slab with capacity `max_orders`.
    ///
    /// # Errors
    /// Returns [`StorageError::CapacityExceeded`] if backing allocation fails.
    pub fn try_new(max_orders: u32) -> Result<Self, StorageError> {
        let cap = usize::try_from(max_orders).map_err(|_| StorageError::CapacityExceeded {
            resource: "order_slab",
        })?;
        let mut slots = Vec::new();
        slots
            .try_reserve_exact(cap)
            .map_err(|_| StorageError::CapacityExceeded {
                resource: "order_slab",
            })?;
        for _ in 0..cap {
            slots.push(Slot {
                generation: 1,
                value: None,
            });
        }
        // Populate LIFO free-list in reverse so initial allocations yield 0, 1, 2, ...
        let mut free_list = Vec::new();
        free_list
            .try_reserve_exact(cap)
            .map_err(|_| StorageError::CapacityExceeded {
                resource: "order_slab",
            })?;
        for idx in (0..max_orders).rev() {
            free_list.push(idx);
        }
        Ok(Self {
            slots,
            free_list,
            len: 0,
        })
    }

    /// Returns the total configured slot capacity.
    #[inline]
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.slots.len()
    }

    /// Returns the number of currently occupied slots.
    #[inline]
    #[must_use]
    pub const fn len(&self) -> usize {
        self.len
    }

    /// Returns `true` if no slots are occupied.
    #[inline]
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Returns the number of reusable free slots remaining.
    #[inline]
    #[must_use]
    pub fn free_len(&self) -> usize {
        self.free_list.len()
    }

    /// Returns `true` if at least one free slot is available.
    #[inline]
    #[must_use]
    pub fn has_capacity(&self) -> bool {
        !self.free_list.is_empty()
    }

    /// Allocates a slot from the deterministic LIFO free-list and stores `value`.
    ///
    /// # Errors
    /// Returns [`StorageError::CapacityExceeded`] if no reusable slots remain.
    #[inline]
    pub fn alloc(&mut self, value: T) -> Result<OrderKey, StorageError> {
        let Some(slot_index) = self.free_list.pop() else {
            return Err(StorageError::CapacityExceeded {
                resource: "order_slab",
            });
        };
        let Some(slot) = self.slots.get_mut(slot_index as usize) else {
            return Err(StorageError::CapacityExceeded {
                resource: "order_slab",
            });
        };
        let generation = slot.generation;
        slot.value = Some(value);
        self.len += 1;
        // `generation` is always >= 1 by invariant.
        OrderKey::try_new(slot_index, generation).map_err(|_| StorageError::CapacityExceeded {
            resource: "order_slab",
        })
    }

    /// Returns a shared reference to the live value for `key`.
    ///
    /// # Errors
    /// Returns [`StorageError::StaleOrderKey`] if the slot is empty or its generation differs.
    #[inline]
    pub fn get(&self, key: OrderKey) -> Result<&T, StorageError> {
        let Some(slot) = self.slots.get(key.slot_index() as usize) else {
            return Err(StorageError::StaleOrderKey);
        };
        if slot.generation != key.generation() {
            return Err(StorageError::StaleOrderKey);
        }
        slot.value.as_ref().ok_or(StorageError::StaleOrderKey)
    }

    /// Returns a mutable reference to the live value for `key`.
    ///
    /// # Errors
    /// Returns [`StorageError::StaleOrderKey`] if the slot is empty or its generation differs.
    #[inline]
    pub fn get_mut(&mut self, key: OrderKey) -> Result<&mut T, StorageError> {
        let Some(slot) = self.slots.get_mut(key.slot_index() as usize) else {
            return Err(StorageError::StaleOrderKey);
        };
        if slot.generation != key.generation() {
            return Err(StorageError::StaleOrderKey);
        }
        slot.value.as_mut().ok_or(StorageError::StaleOrderKey)
    }

    /// Removes the live value for `key`, advances the slot generation, and
    /// either pushes the slot back onto the LIFO free-list or permanently
    /// retires it if `generation == u32::MAX`.
    ///
    /// # Errors
    /// Returns [`StorageError::StaleOrderKey`] if the slot is empty or its generation differs.
    #[inline]
    pub fn remove(&mut self, key: OrderKey) -> Result<T, StorageError> {
        let idx = key.slot_index();
        let Some(slot) = self.slots.get_mut(idx as usize) else {
            return Err(StorageError::StaleOrderKey);
        };
        if slot.generation != key.generation() {
            return Err(StorageError::StaleOrderKey);
        }
        let Some(value) = slot.value.take() else {
            return Err(StorageError::StaleOrderKey);
        };
        self.len -= 1;
        if let Some(next_gen) = slot.generation.checked_add(1) {
            slot.generation = next_gen;
            self.free_list.push(idx);
        } else {
            // Permanent slot retirement on u32::MAX exhaustion: generation stays u32::MAX
            // with `value == None`, and slot is never returned to `free_list`.
        }
        Ok(value)
    }

    /// Iterates over all live `(OrderKey, &T)` pairs in ascending `slot_index` order.
    #[inline]
    pub fn iter(&self) -> impl Iterator<Item = (OrderKey, &T)> {
        self.slots.iter().enumerate().filter_map(|(i, slot)| {
            let val = slot.value.as_ref()?;
            #[allow(clippy::cast_possible_truncation)]
            let key = OrderKey::try_new(i as u32, slot.generation).ok()?;
            Some((key, val))
        })
    }

    /// Iterates over all live [`OrderKey`]s in ascending `slot_index` order.
    #[inline]
    pub fn iter_keys(&self) -> impl Iterator<Item = OrderKey> + '_ {
        self.iter().map(|(k, _)| k)
    }

    /// Iterates over all live `(OrderKey, &T)` pairs with `slot_index >= start_slot`
    /// in ascending `slot_index` order, starting directly at `start_slot`.
    #[inline]
    pub fn iter_from(&self, start_slot: u32) -> impl Iterator<Item = (OrderKey, &T)> {
        let start = (start_slot as usize).min(self.slots.len());
        self.slots
            .get(start..)
            .unwrap_or(&[])
            .iter()
            .enumerate()
            .filter_map(move |(offset, slot)| {
                let val = slot.value.as_ref()?;
                #[allow(clippy::cast_possible_truncation)]
                let key = OrderKey::try_new((start + offset) as u32, slot.generation).ok()?;
                Some((key, val))
            })
    }

    /// Iterates over all live [`OrderKey`]s with `slot_index >= start_slot` in ascending order.
    #[inline]
    pub fn iter_keys_from(&self, start_slot: u32) -> impl Iterator<Item = OrderKey> + '_ {
        self.iter_from(start_slot).map(|(k, _)| k)
    }

    /// Test-only helper to set a slot's generation near `u32::MAX` for retirement tests.
    #[cfg(test)]
    pub(crate) fn set_slot_generation_for_test(&mut self, slot_index: u32, generation: u32) {
        if let Some(slot) = self.slots.get_mut(slot_index as usize) {
            slot.generation = generation;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn test_slab_lifo_determinism_and_stale_keys() {
        let mut slab = Slab::new(3);
        let k0 = slab.alloc(10u32).expect("alloc 0");
        let k1 = slab.alloc(20u32).expect("alloc 1");
        let k2 = slab.alloc(30u32).expect("alloc 2");
        assert_eq!(k0.slot_index(), 0);
        assert_eq!(k1.slot_index(), 1);
        assert_eq!(k2.slot_index(), 2);
        assert_eq!(
            slab.alloc(40),
            Err(StorageError::CapacityExceeded {
                resource: "order_slab"
            })
        );

        assert_eq!(slab.remove(k1), Ok(20));
        assert_eq!(slab.get(k1), Err(StorageError::StaleOrderKey));
        assert_eq!(slab.remove(k1), Err(StorageError::StaleOrderKey));

        // LIFO reuses slot 1 with generation 2.
        let k1_v2 = slab.alloc(200).expect("realloc 1");
        assert_eq!(k1_v2.slot_index(), 1);
        assert_eq!(k1_v2.generation(), 2);
        assert_eq!(slab.get(k1), Err(StorageError::StaleOrderKey));
        assert_eq!(slab.get(k1_v2), Ok(&200));

        // Ascending slot_index iteration.
        let keys: Vec<u32> = slab.iter_keys().map(OrderKey::slot_index).collect();
        assert_eq!(keys, vec![0, 1, 2]);
    }

    #[test]
    fn test_slab_u32_max_permanent_retirement() {
        let mut slab = Slab::new(1);
        slab.set_slot_generation_for_test(0, u32::MAX);
        let k = slab.alloc(99u32).expect("alloc at max gen");
        assert_eq!(k.generation(), u32::MAX);
        assert_eq!(slab.remove(k), Ok(99));
        // Permanently retired: cannot allocate again and old key is stale.
        assert_eq!(slab.free_len(), 0);
        assert_eq!(slab.get(k), Err(StorageError::StaleOrderKey));
        assert_eq!(
            slab.alloc(100),
            Err(StorageError::CapacityExceeded {
                resource: "order_slab"
            })
        );
    }

    proptest! {
        #[test]
        fn prop_slab_alloc_remove_matches_capacity(ops in proptest::collection::vec(0u8..=2, 1..100)) {
            let mut slab = Slab::new(8);
            let mut live: Vec<(OrderKey, u32)> = Vec::new();
            let mut next_val = 1u32;

            for op in ops {
                if op == 0 || live.is_empty() {
                    if slab.has_capacity() {
                        let k = slab.alloc(next_val).expect("has capacity");
                        live.push((k, next_val));
                        next_val += 1;
                    } else {
                        prop_assert!(slab.alloc(next_val).is_err());
                    }
                } else {
                    let idx = (op as usize) % live.len();
                    let (k, expected) = live.swap_remove(idx);
                    prop_assert_eq!(slab.remove(k), Ok(expected));
                    prop_assert_eq!(slab.get(k), Err(StorageError::StaleOrderKey));
                }
                prop_assert_eq!(slab.len(), live.len());
                for &(k, v) in &live {
                    prop_assert_eq!(slab.get(k), Ok(&v));
                }
            }
        }
    }
}
