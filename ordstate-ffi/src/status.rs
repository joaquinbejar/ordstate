//! C ABI status codes (`0..=31`), exhaustive `OrdstateError` mapping, and diagnostics.

#![allow(non_camel_case_types)]

use core::fmt::Write as _;

use ordstate_core::error::{
    IdError, MathError, OrdstateError, ReplayError, StorageError, TransitionError, ValidationError,
};

use crate::abi_types::ordstate_diag_t;

/// C ABI status code (`uint32_t`, codes `0..=31`).
pub type ordstate_status_t = u32;

/// Operation succeeded.
pub const ORDSTATE_STATUS_OK: ordstate_status_t = 0;
/// Required pointer argument was `NULL` or aliased/overlapped an output buffer.
pub const ORDSTATE_STATUS_NULL_POINTER: ordstate_status_t = 1;
/// `struct_size` did not match an accepted prefix size for this ABI version.
pub const ORDSTATE_STATUS_INVALID_STRUCT_SIZE: ordstate_status_t = 2;
/// Raw enum or boolean discriminant was out of range.
pub const ORDSTATE_STATUS_INVALID_ENUM: ordstate_status_t = 3;
/// Output buffer or byte arena capacity was too small.
pub const ORDSTATE_STATUS_BUFFER_TOO_SMALL: ordstate_status_t = 4;
/// Slab or alias table capacity was exceeded.
pub const ORDSTATE_STATUS_CAPACITY_EXCEEDED: ordstate_status_t = 5;
/// Venue execution ledger or seen-report pool capacity was exceeded.
pub const ORDSTATE_STATUS_LEDGER_CAPACITY_EXCEEDED: ordstate_status_t = 6;
/// External identifier exceeded 64 bytes.
pub const ORDSTATE_STATUS_ID_TOO_LONG: ordstate_status_t = 7;
/// Fixed-point scale exceeded `12`.
pub const ORDSTATE_STATUS_SCALE_OUT_OF_RANGE: ordstate_status_t = 8;
/// Command scale was finer than the order's immutable term scale.
pub const ORDSTATE_STATUS_SCALE_MISMATCH: ordstate_status_t = 9;
/// Checked integer arithmetic overflowed.
pub const ORDSTATE_STATUS_ARITHMETIC_OVERFLOW: ordstate_status_t = 10;
/// Structural validation failed.
pub const ORDSTATE_STATUS_VALIDATION_FAILED: ordstate_status_t = 11;
/// Duplicate `ClOrdId`.
pub const ORDSTATE_STATUS_DUPLICATE_CL_ORD_ID: ordstate_status_t = 12;
/// Duplicate `VenueOrderId`.
pub const ORDSTATE_STATUS_DUPLICATE_VENUE_ORDER_ID: ordstate_status_t = 13;
/// Duplicate `ExecId`.
pub const ORDSTATE_STATUS_DUPLICATE_EXEC_ID: ordstate_status_t = 14;
/// Stale or unknown `OrderKey`.
pub const ORDSTATE_STATUS_STALE_ORDER_KEY: ordstate_status_t = 15;
/// Stale or unmatched pending request ID.
pub const ORDSTATE_STATUS_STALE_REQUEST_ID: ordstate_status_t = 16;
/// Invalid state-machine transition.
pub const ORDSTATE_STATUS_INVALID_TRANSITION: ordstate_status_t = 17;
/// Pending cancel or replace already in flight.
pub const ORDSTATE_STATUS_ALREADY_PENDING: ordstate_status_t = 18;
/// Order is already filled.
pub const ORDSTATE_STATUS_ALREADY_FILLED: ordstate_status_t = 19;
/// Order is already closed.
pub const ORDSTATE_STATUS_ORDER_CLOSED: ordstate_status_t = 20;
/// Reconciliation is pending; replace is blocked.
pub const ORDSTATE_STATUS_RECONCILIATION_PENDING: ordstate_status_t = 21;
/// Execution would exceed `order_qty`.
pub const ORDSTATE_STATUS_OVERFILL: ordstate_status_t = 22;
/// Stop order has not been triggered.
pub const ORDSTATE_STATUS_STOP_NOT_TRIGGERED: ordstate_status_t = 23;
/// Fill-or-Kill order cannot close partially filled.
pub const ORDSTATE_STATUS_FOK_PARTIAL_CLOSURE: ordstate_status_t = 24;
/// Unknown execution reference ID.
pub const ORDSTATE_STATUS_UNKNOWN_EXEC_REF: ordstate_status_t = 25;
/// Order is not in a terminal state for purge.
pub const ORDSTATE_STATUS_ORDER_NOT_TERMINAL: ordstate_status_t = 26;
/// Purge was not explicitly confirmed.
pub const ORDSTATE_STATUS_PURGE_UNCONFIRMED: ordstate_status_t = 27;
/// Replay record was malformed, truncated, or used an unsupported schema version.
pub const ORDSTATE_STATUS_INVALID_REPLAY_RECORD: ordstate_status_t = 28;
/// Handle was poisoned by a caught panic; only `*_free` is permitted.
pub const ORDSTATE_STATUS_POISONED: ordstate_status_t = 29;
/// Unexpected internal error.
pub const ORDSTATE_STATUS_INTERNAL: ordstate_status_t = 30;
/// All-or-None order cannot close partially filled.
pub const ORDSTATE_STATUS_ALL_OR_NONE_PARTIAL_CLOSURE: ordstate_status_t = 31;

/// Maps an [`OrdstateError`] exhaustively to its C ABI status code (`0..=31`).
#[inline]
#[must_use]
pub fn map_error(err: &OrdstateError) -> ordstate_status_t {
    match err {
        OrdstateError::Math(m) => match m {
            MathError::ScaleOutOfRange { .. } => ORDSTATE_STATUS_SCALE_OUT_OF_RANGE,
            MathError::ScaleMismatch { .. } => ORDSTATE_STATUS_SCALE_MISMATCH,
            MathError::ArithmeticOverflow { .. } => ORDSTATE_STATUS_ARITHMETIC_OVERFLOW,
            _ => ORDSTATE_STATUS_INTERNAL,
        },
        OrdstateError::Id(i) => match i {
            IdError::IdTooLong { .. } => ORDSTATE_STATUS_ID_TOO_LONG,
            IdError::EmptyId { .. } => ORDSTATE_STATUS_VALIDATION_FAILED,
            _ => ORDSTATE_STATUS_INTERNAL,
        },
        OrdstateError::Validation(ValidationError::ValidationFailed { .. }) => {
            ORDSTATE_STATUS_VALIDATION_FAILED
        }
        OrdstateError::Storage(s) => match s {
            StorageError::BufferTooSmall { .. } => ORDSTATE_STATUS_BUFFER_TOO_SMALL,
            StorageError::CapacityExceeded { .. } => ORDSTATE_STATUS_CAPACITY_EXCEEDED,
            StorageError::LedgerCapacityExceeded { .. } => ORDSTATE_STATUS_LEDGER_CAPACITY_EXCEEDED,
            StorageError::DuplicateClOrdId => ORDSTATE_STATUS_DUPLICATE_CL_ORD_ID,
            StorageError::DuplicateVenueOrderId => ORDSTATE_STATUS_DUPLICATE_VENUE_ORDER_ID,
            StorageError::DuplicateExecId => ORDSTATE_STATUS_DUPLICATE_EXEC_ID,
            StorageError::StaleOrderKey => ORDSTATE_STATUS_STALE_ORDER_KEY,
            _ => ORDSTATE_STATUS_INTERNAL,
        },
        OrdstateError::Transition(t) => match t {
            TransitionError::StaleRequestId => ORDSTATE_STATUS_STALE_REQUEST_ID,
            TransitionError::InvalidTransition { .. } => ORDSTATE_STATUS_INVALID_TRANSITION,
            TransitionError::AlreadyPending => ORDSTATE_STATUS_ALREADY_PENDING,
            TransitionError::AlreadyFilled => ORDSTATE_STATUS_ALREADY_FILLED,
            TransitionError::OrderClosed => ORDSTATE_STATUS_ORDER_CLOSED,
            TransitionError::ReconciliationPending => ORDSTATE_STATUS_RECONCILIATION_PENDING,
            TransitionError::Overfill => ORDSTATE_STATUS_OVERFILL,
            TransitionError::StopNotTriggered => ORDSTATE_STATUS_STOP_NOT_TRIGGERED,
            TransitionError::FokPartialClosure => ORDSTATE_STATUS_FOK_PARTIAL_CLOSURE,
            TransitionError::AllOrNonePartialClosure => ORDSTATE_STATUS_ALL_OR_NONE_PARTIAL_CLOSURE,
            TransitionError::UnknownExecRef => ORDSTATE_STATUS_UNKNOWN_EXEC_REF,
            TransitionError::OrderNotTerminal => ORDSTATE_STATUS_ORDER_NOT_TERMINAL,
            TransitionError::PurgeUnconfirmed => ORDSTATE_STATUS_PURGE_UNCONFIRMED,
            _ => ORDSTATE_STATUS_INTERNAL,
        },
        OrdstateError::Replay(
            ReplayError::InvalidReplayRecord { .. } | ReplayError::UnsupportedSchemaVersion { .. },
        ) => ORDSTATE_STATUS_INVALID_REPLAY_RECORD,
        _ => ORDSTATE_STATUS_INTERNAL,
    }
}

struct FixedMsgBuf<'a> {
    buf: &'a mut [u8; 128],
    len: usize,
}

impl core::fmt::Write for FixedMsgBuf<'_> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        // Reserve 1 byte for trailing NUL.
        let avail = 127usize.saturating_sub(self.len);
        let bytes = s.as_bytes();
        let n = bytes.len().min(avail);
        if let Some(dst) = self.buf.get_mut(self.len..self.len + n) {
            dst.copy_from_slice(&bytes[..n]);
            self.len += n;
        }
        Ok(())
    }
}

/// Populates an optional caller-provided [`ordstate_diag_t`] with `code` and a NUL-terminated message.
///
/// # Safety
/// If `out_diag_opt` is non-null, it must point to a valid, writable `ordstate_diag_t`.
#[inline(never)]
pub unsafe fn write_diag(out_diag_opt: *mut ordstate_diag_t, code: ordstate_status_t, msg: &str) {
    if out_diag_opt.is_null() {
        return;
    }
    // SAFETY: Caller guarantees `out_diag_opt` is valid and writable when non-null.
    let diag = unsafe { &mut *out_diag_opt };
    if diag.struct_size != core::mem::size_of::<ordstate_diag_t>() as u32 {
        return;
    }
    diag.code = code;
    let mut raw = [0u8; 128];
    let mut writer = FixedMsgBuf {
        buf: &mut raw,
        len: 0,
    };
    let _ = write!(writer, "{msg}");
    let len = writer.len;
    for (dst, &src) in diag.msg.iter_mut().zip(raw.iter()) {
        *dst = src as core::ffi::c_char;
    }
    #[allow(clippy::cast_possible_truncation)]
    {
        diag.msg_len = len as u32;
    }
}
