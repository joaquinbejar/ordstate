//! Stack-allocated output staging buffer for atomic preflight before commit.

use crate::error::StorageError;

/// Guaranteed upper bound on outputs emitted by any single `apply()` call.
pub const MAX_OUTPUTS_PER_CALL: usize = 8;

/// Guaranteed upper bound on output byte-arena bytes written by any single `apply()` call.
pub const MAX_ARENA_BYTES_PER_CALL: usize = 1024;

/// Fixed-capacity stack staging buffer holding up to [`MAX_OUTPUTS_PER_CALL`] outputs.
///
/// Allows transitions to validate caller output buffer capacity atomically before
/// committing any state mutation, with zero heap allocation.
#[derive(Debug, Clone)]
pub struct StagedOutputs<T: Copy> {
    items: [Option<T>; MAX_OUTPUTS_PER_CALL],
    len: usize,
}

impl<T: Copy> Default for StagedOutputs<T> {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Copy> StagedOutputs<T> {
    /// Creates an empty staging buffer.
    #[inline]
    #[must_use]
    pub const fn new() -> Self {
        Self {
            items: [None; MAX_OUTPUTS_PER_CALL],
            len: 0,
        }
    }

    /// Pushes one output into the staging buffer.
    ///
    /// # Errors
    /// Returns [`StorageError::BufferTooSmall`] if [`MAX_OUTPUTS_PER_CALL`] would be exceeded.
    #[inline]
    pub fn push(&mut self, item: T) -> Result<(), StorageError> {
        let Some(slot) = self.items.get_mut(self.len) else {
            return Err(StorageError::BufferTooSmall {
                outputs_required: self.len + 1,
                arena_required: 0,
            });
        };
        *slot = Some(item);
        self.len += 1;
        Ok(())
    }

    /// Returns the number of staged outputs.
    #[inline]
    #[must_use]
    pub const fn len(&self) -> usize {
        self.len
    }

    /// Returns the number of remaining free slots in the staging buffer.
    #[inline]
    #[must_use]
    pub const fn remaining(&self) -> usize {
        MAX_OUTPUTS_PER_CALL.saturating_sub(self.len)
    }

    /// Returns `true` if no outputs are staged.
    #[inline]
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Copies all staged outputs into `dst` (which must have `dst.len() >= self.len()`).
    ///
    /// # Errors
    /// Returns [`StorageError::BufferTooSmall`] with exact `outputs_required` and
    /// `arena_required` if `dst.len() < self.len()`.
    #[inline]
    pub fn flush_to(
        &self,
        dst: &mut [Option<T>],
        arena_bytes_fn: impl Fn(&T) -> usize,
    ) -> Result<usize, StorageError> {
        if dst.len() < self.len {
            let mut arena_req = 0usize;
            for item in self.items.iter().take(self.len).flatten() {
                arena_req = arena_req.saturating_add(arena_bytes_fn(item));
            }
            return Err(StorageError::BufferTooSmall {
                outputs_required: self.len,
                arena_required: arena_req,
            });
        }
        for (i, item) in self.items.iter().take(self.len).enumerate() {
            if let Some(slot) = dst.get_mut(i) {
                *slot = *item;
            }
        }
        Ok(self.len)
    }

    /// Copies staged outputs into `dst` with optional side-effect suppression and arena-byte cap.
    ///
    /// # Errors
    /// Returns [`StorageError::BufferTooSmall`] with exact `outputs_required` and
    /// `arena_required` if `dst.len()` or `arena_cap` is insufficient.
    #[inline]
    pub fn flush_to_filtered(
        &self,
        dst: &mut [Option<T>],
        arena_cap: usize,
        suppress_side_effects: bool,
        is_side_effect_fn: impl Fn(&T) -> bool,
        arena_bytes_fn: impl Fn(&T) -> usize,
    ) -> Result<usize, StorageError> {
        let mut req_outputs = 0usize;
        let mut req_arena = 0usize;
        for item in self.items.iter().take(self.len).flatten() {
            if suppress_side_effects && is_side_effect_fn(item) {
                continue;
            }
            req_outputs += 1;
            req_arena = req_arena.saturating_add(arena_bytes_fn(item));
        }
        if dst.len() < req_outputs || req_arena > arena_cap {
            return Err(StorageError::BufferTooSmall {
                outputs_required: req_outputs,
                arena_required: req_arena,
            });
        }
        let mut written = 0usize;
        for item in self.items.iter().take(self.len).flatten() {
            if suppress_side_effects && is_side_effect_fn(item) {
                continue;
            }
            if let Some(slot) = dst.get_mut(written) {
                *slot = Some(*item);
            }
            written += 1;
        }
        Ok(written)
    }

    /// Writes a single output with optional side-effect suppression and arena-byte cap.
    ///
    /// # Errors
    /// Returns [`StorageError::BufferTooSmall`] if `dst` or `arena_cap` is insufficient.
    #[inline]
    pub fn flush_one_filtered(
        item: T,
        dst: &mut [Option<T>],
        arena_cap: usize,
        suppress_side_effects: bool,
        is_side_effect_fn: impl Fn(&T) -> bool,
        arena_bytes_fn: impl Fn(&T) -> usize,
    ) -> Result<usize, StorageError> {
        if suppress_side_effects && is_side_effect_fn(&item) {
            return Ok(0);
        }
        let req_arena = arena_bytes_fn(&item);
        if dst.is_empty() || req_arena > arena_cap {
            return Err(StorageError::BufferTooSmall {
                outputs_required: 1,
                arena_required: req_arena,
            });
        }
        if let Some(slot) = dst.first_mut() {
            *slot = Some(item);
        }
        Ok(1)
    }

    /// Iterates over staged outputs.
    #[inline]
    pub fn iter(&self) -> impl Iterator<Item = &T> {
        self.items.iter().take(self.len).flatten()
    }

    /// Writes a single output directly into `dst[0]` without constructing a
    /// full stack staging array.
    ///
    /// # Errors
    /// Returns [`StorageError::BufferTooSmall`] if `dst.is_empty()`.
    #[inline]
    pub fn flush_one(
        item: T,
        dst: &mut [Option<T>],
        arena_bytes_fn: impl Fn(&T) -> usize,
    ) -> Result<usize, StorageError> {
        let Some(slot) = dst.first_mut() else {
            return Err(StorageError::BufferTooSmall {
                outputs_required: 1,
                arena_required: arena_bytes_fn(&item),
            });
        };
        *slot = Some(item);
        Ok(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_staged_outputs_preflight_and_flush() {
        let mut staged = StagedOutputs::new();
        staged.push(10u32).expect("push 1");
        staged.push(20u32).expect("push 2");

        let mut small = [None; 1];
        assert_eq!(
            staged.flush_to(&mut small, |_| 16),
            Err(StorageError::BufferTooSmall {
                outputs_required: 2,
                arena_required: 32,
            })
        );
        assert_eq!(small[0], None);

        let mut ok_buf = [None; 4];
        assert_eq!(staged.flush_to(&mut ok_buf, |_| 16), Ok(2));
        assert_eq!(ok_buf[0], Some(10));
        assert_eq!(ok_buf[1], Some(20));
    }
}
