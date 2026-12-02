//! Domain identifiers, causal observation boundaries, and caller metadata.

use core::cmp::Ordering;
use core::fmt;
use core::num::NonZeroU64;

use crate::error::{IdError, OrdstateError};

/// Maximum inline byte length for external identifiers (`ExtId`).
pub const MAX_EXT_ID_LEN: usize = 64;

/// Stable internal handle for one logical order inside a registry.
///
/// Packed as a `u64`: low 32 bits store `slot_index`, high 32 bits store
/// `generation`. Generation `0` is invalid; slots whose generation reaches
/// `u32::MAX` on purge are permanently retired.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OrderKey(u64);

impl OrderKey {
    /// Sentinel zero key representing "no order".
    pub const INVALID_RAW: u64 = 0;

    /// Constructs an `OrderKey` from a `slot_index` and non-zero `generation`.
    ///
    /// # Errors
    /// Returns [`OrdstateError::Validation`] if `generation == 0`.
    #[inline]
    pub fn try_new(slot_index: u32, generation: u32) -> Result<Self, OrdstateError> {
        if generation == 0 {
            return Err(OrdstateError::validation(
                "order key generation must be non-zero",
            ));
        }
        let raw = (u64::from(generation) << 32) | u64::from(slot_index);
        Ok(Self(raw))
    }

    /// Reconstructs an `OrderKey` from its packed `u64` representation.
    ///
    /// # Errors
    /// Returns [`OrdstateError::Validation`] if the generation bits are `0`.
    #[inline]
    pub fn from_raw(raw: u64) -> Result<Self, OrdstateError> {
        let generation = (raw >> 32) as u32;
        if generation == 0 {
            return Err(OrdstateError::validation(
                "order key generation must be non-zero",
            ));
        }
        Ok(Self(raw))
    }

    /// Returns the packed `u64` representation.
    #[inline]
    #[must_use]
    pub const fn to_raw(self) -> u64 {
        self.0
    }

    /// Returns the 32-bit slab slot index.
    #[inline]
    #[must_use]
    pub const fn slot_index(self) -> u32 {
        self.0 as u32
    }

    /// Returns the non-zero 32-bit slot generation.
    #[inline]
    #[must_use]
    pub const fn generation(self) -> u32 {
        (self.0 >> 32) as u32
    }
}

/// Opaque fixed-capacity external identifier (`0..=64` bytes, never truncated).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct ExtId {
    bytes: [u8; MAX_EXT_ID_LEN],
    len: u8,
}

impl ExtId {
    /// Creates an `ExtId` from an arbitrary byte slice (`0..=64` bytes).
    ///
    /// # Errors
    /// Returns [`IdError::IdTooLong`] if `slice.len() > MAX_EXT_ID_LEN`.
    #[inline]
    pub fn try_from_bytes(slice: &[u8]) -> Result<Self, IdError> {
        if slice.len() > MAX_EXT_ID_LEN {
            return Err(IdError::IdTooLong {
                len: slice.len(),
                max: MAX_EXT_ID_LEN,
            });
        }
        let mut bytes = [0u8; MAX_EXT_ID_LEN];
        if let Some(dst) = bytes.get_mut(..slice.len()) {
            dst.copy_from_slice(slice);
        }
        #[allow(clippy::cast_possible_truncation)]
        let len = slice.len() as u8;
        Ok(Self { bytes, len })
    }

    /// Creates a non-empty `ExtId` from a byte slice (`1..=64` bytes).
    ///
    /// # Errors
    /// Returns [`IdError::EmptyId`] if `slice` is empty, or [`IdError::IdTooLong`]
    /// if `slice.len() > MAX_EXT_ID_LEN`.
    #[inline]
    pub fn try_non_empty(slice: &[u8], field: &'static str) -> Result<Self, IdError> {
        if slice.is_empty() {
            return Err(IdError::EmptyId { field });
        }
        Self::try_from_bytes(slice)
    }

    /// Returns the active identifier bytes.
    #[inline]
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        let end = usize::from(self.len);
        self.bytes.get(..end).unwrap_or(&[])
    }

    /// Returns the length in bytes (`0..=64`).
    #[inline]
    #[must_use]
    pub const fn len(&self) -> usize {
        self.len as usize
    }

    /// Returns `true` if the identifier has length `0`.
    #[inline]
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }
}

impl Ord for ExtId {
    #[inline]
    fn cmp(&self, other: &Self) -> Ordering {
        self.as_bytes().cmp(other.as_bytes())
    }
}

impl PartialOrd for ExtId {
    #[inline]
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Debug for ExtId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match core::str::from_utf8(self.as_bytes()) {
            Ok(s) => write!(f, "ExtId({s:?})"),
            Err(_) => write!(f, "ExtId({:?})", self.as_bytes()),
        }
    }
}

macro_rules! define_ext_id_newtype {
    ($(#[$meta:meta])* $name:ident, $field:literal) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(ExtId);

        impl $name {
            /// Wraps an already-validated [`ExtId`].
            #[inline]
            #[must_use]
            pub const fn from_ext_id(id: ExtId) -> Self {
                Self(id)
            }

            /// Creates from a byte slice (`0..=64` bytes).
            ///
            /// # Errors
            /// Returns [`IdError::IdTooLong`] if `slice.len() > 64`.
            #[inline]
            pub fn try_from_bytes(slice: &[u8]) -> Result<Self, IdError> {
                ExtId::try_from_bytes(slice).map(Self)
            }

            /// Creates from a non-empty byte slice (`1..=64` bytes).
            ///
            /// # Errors
            /// Returns [`IdError::EmptyId`] if empty or [`IdError::IdTooLong`] if `> 64` bytes.
            #[inline]
            pub fn try_new(slice: &[u8]) -> Result<Self, IdError> {
                ExtId::try_non_empty(slice, $field).map(Self)
            }

            /// Returns the underlying [`ExtId`].
            #[inline]
            #[must_use]
            pub const fn as_ext_id(&self) -> &ExtId {
                &self.0
            }

            /// Returns the active identifier bytes.
            #[inline]
            #[must_use]
            pub fn as_bytes(&self) -> &[u8] {
                self.0.as_bytes()
            }

            /// Returns the byte length (`0..=64`).
            #[inline]
            #[must_use]
            pub const fn len(&self) -> usize {
                self.0.len()
            }

            /// Returns `true` if length is `0`.
            #[inline]
            #[must_use]
            pub const fn is_empty(&self) -> bool {
                self.0.is_empty()
            }
        }
    };
}

define_ext_id_newtype!(
    /// Client order or request identifier (FIX tag 11 / 41).
    ClOrdId,
    "cl_ord_id"
);

define_ext_id_newtype!(
    /// Venue-assigned order identifier (FIX tag 37).
    VenueOrderId,
    "venue_order_id"
);

define_ext_id_newtype!(
    /// Execution or report identifier (FIX tag 17 / 19).
    ExecId,
    "exec_id"
);

define_ext_id_newtype!(
    /// Opaque instrument or package identifier (65 bytes inline per order).
    InstrumentId,
    "instrument_id"
);

/// Monotonic non-zero sequence number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SeqNum(NonZeroU64);

impl SeqNum {
    /// Creates a `SeqNum` from a `u64`.
    ///
    /// # Errors
    /// Returns [`OrdstateError::Validation`] if `value == 0`.
    #[inline]
    pub fn try_new(value: u64) -> Result<Self, OrdstateError> {
        NonZeroU64::new(value)
            .map(Self)
            .ok_or_else(|| OrdstateError::validation("sequence number must be non-zero"))
    }

    /// Creates a `SeqNum` directly from a [`NonZeroU64`].
    #[inline]
    #[must_use]
    pub const fn from_non_zero(value: NonZeroU64) -> Self {
        Self(value)
    }

    /// Returns the raw `u64` value.
    #[inline]
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0.get()
    }

    /// Returns the inner [`NonZeroU64`].
    #[inline]
    #[must_use]
    pub const fn as_non_zero(self) -> NonZeroU64 {
        self.0
    }
}

/// Causal observation watermark scoped to an explicit session/feed `epoch`.
///
/// Two boundaries are comparable if and only if `a.epoch == b.epoch`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ObsBoundary {
    /// Session or feed epoch identifier.
    epoch: u64,
    /// Strictly monotonic non-zero sequence number within `epoch`.
    seq: SeqNum,
}

impl ObsBoundary {
    /// Creates a new observation boundary.
    #[inline]
    #[must_use]
    pub const fn new(epoch: u64, seq: SeqNum) -> Self {
        Self { epoch, seq }
    }

    /// Creates an observation boundary from raw `(epoch, seq)` values.
    ///
    /// # Errors
    /// Returns [`OrdstateError::Validation`] if `seq == 0`.
    #[inline]
    pub fn try_new(epoch: u64, seq: u64) -> Result<Self, OrdstateError> {
        Ok(Self {
            epoch,
            seq: SeqNum::try_new(seq)?,
        })
    }

    /// Returns the session/feed epoch.
    #[inline]
    #[must_use]
    pub const fn epoch(self) -> u64 {
        self.epoch
    }

    /// Returns the non-zero sequence number within `epoch`.
    #[inline]
    #[must_use]
    pub const fn seq(self) -> SeqNum {
        self.seq
    }

    /// Returns `true` if `self` and `other` belong to the same epoch.
    #[inline]
    #[must_use]
    pub const fn is_comparable(self, other: Self) -> bool {
        self.epoch == other.epoch
    }

    /// Compares `self` and `other` if they belong to the same epoch; returns `None` otherwise.
    #[inline]
    #[must_use]
    pub fn cmp_in_epoch(self, other: Self) -> Option<Ordering> {
        if self.epoch == other.epoch {
            Some(self.seq.cmp(&other.seq))
        } else {
            None
        }
    }
}

/// Opaque 64-bit caller metadata attached to an order (`0` default).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct UserData(pub u64);

impl UserData {
    /// Returns the raw `u64` value.
    #[inline]
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// Target reference used to locate an order in client operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OrderRef {
    /// Direct lookup by internal [`OrderKey`].
    Key(OrderKey),
    /// Lookup by client order ID in the `ClOrdId` alias namespace.
    ClOrdId(ClOrdId),
    /// Lookup by venue order ID in the `VenueOrderId` alias namespace.
    VenueOrderId(VenueOrderId),
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn test_order_key_pack_unpack_and_zero_gen_rejected() {
        assert!(OrderKey::try_new(0, 0).is_err());
        assert!(OrderKey::from_raw(0).is_err());
        assert!(OrderKey::from_raw(42).is_err());

        let k = OrderKey::try_new(1234, 5678).expect("valid key");
        assert_eq!(k.slot_index(), 1234);
        assert_eq!(k.generation(), 5678);
        assert_eq!(OrderKey::from_raw(k.to_raw()), Ok(k));

        let max_k = OrderKey::try_new(u32::MAX, u32::MAX).expect("max key");
        assert_eq!(max_k.slot_index(), u32::MAX);
        assert_eq!(max_k.generation(), u32::MAX);
    }

    #[test]
    fn test_ext_id_boundaries() {
        let empty = ExtId::try_from_bytes(&[]).expect("empty allowed for ExtId");
        assert!(empty.is_empty());
        assert_eq!(empty.len(), 0);
        assert!(ClOrdId::try_new(&[]).is_err());

        let one = ClOrdId::try_new(b"A").expect("1 byte valid");
        assert_eq!(one.len(), 1);
        assert_eq!(one.as_bytes(), b"A");

        let exact_64 = [b'x'; 64];
        let full = ExecId::try_new(&exact_64).expect("64 bytes valid");
        assert_eq!(full.len(), 64);
        assert_eq!(full.as_bytes(), &exact_64);

        let too_long = [b'x'; 65];
        assert_eq!(
            ExtId::try_from_bytes(&too_long),
            Err(IdError::IdTooLong { len: 65, max: 64 })
        );
        assert_eq!(core::mem::size_of::<InstrumentId>(), 65);
    }

    #[test]
    fn test_obs_boundary_comparability() {
        assert!(ObsBoundary::try_new(1, 0).is_err());
        let a = ObsBoundary::try_new(1, 10).expect("valid");
        let b = ObsBoundary::try_new(1, 20).expect("valid");
        let c = ObsBoundary::try_new(2, 15).expect("valid");

        assert!(a.is_comparable(b));
        assert_eq!(a.cmp_in_epoch(b), Some(Ordering::Less));
        assert_eq!(b.cmp_in_epoch(a), Some(Ordering::Greater));
        assert_eq!(a.cmp_in_epoch(a), Some(Ordering::Equal));
        assert!(!a.is_comparable(c));
        assert_eq!(a.cmp_in_epoch(c), None);
    }

    proptest! {
        #[test]
        fn prop_order_key_roundtrip(slot in any::<u32>(), generation in 1u32..=u32::MAX) {
            let k = OrderKey::try_new(slot, generation).expect("non-zero gen");
            prop_assert_eq!(k.slot_index(), slot);
            prop_assert_eq!(k.generation(), generation);
            prop_assert_eq!(OrderKey::from_raw(k.to_raw()), Ok(k));
        }

        #[test]
        fn prop_ext_id_roundtrip(bytes in proptest::collection::vec(any::<u8>(), 0..=64)) {
            let id = ExtId::try_from_bytes(&bytes).expect("<= 64 bytes");
            prop_assert_eq!(id.as_bytes(), bytes.as_slice());
            prop_assert_eq!(id.len(), bytes.len());
        }
    }
}
