//! C ABI surface for `ordstate` (65 exported C11 symbols).
//!
//! This crate is the sole home of `unsafe` code in the workspace and exposes a
//! versioned C11 ABI over `ordstate-core`.

#![deny(missing_docs)]

pub mod abi_types;
pub mod client_ffi;
pub mod guard;
pub mod output;
pub mod status;
pub mod venue_ffi;

pub use abi_types::*;
pub use client_ffi::*;
pub use guard::{ordstate_client_t, ordstate_venue_t};
pub use output::*;
pub use status::*;
pub use venue_ffi::*;

/// Current C ABI major version (`1` for stable 1.0 layout).
pub const ORDSTATE_ABI_VERSION_MAJOR: u32 = 1;

/// Current C ABI minor version (`0` for 1.0 layout).
pub const ORDSTATE_ABI_VERSION_MINOR: u32 = 0;

/// Current C ABI capability bitmask (`0` in initial pre-1.0 layout).
pub const ORDSTATE_ABI_CAPABILITIES: u64 = 0;

/// Returns the major version of the `ordstate` C ABI.
///
/// # Ownership & Nullability
/// Pure value return; takes no pointers.
///
/// # Thread Safety
/// Safe to call concurrently from any thread.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn ordstate_abi_version_major() -> u32 {
    ORDSTATE_ABI_VERSION_MAJOR
}

/// Returns the minor version of the `ordstate` C ABI.
///
/// # Ownership & Nullability
/// Pure value return; takes no pointers.
///
/// # Thread Safety
/// Safe to call concurrently from any thread.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn ordstate_abi_version_minor() -> u32 {
    ORDSTATE_ABI_VERSION_MINOR
}

/// Returns the capability bitmask supported by this `ordstate` C ABI build.
///
/// # Ownership & Nullability
/// Pure value return; takes no pointers.
///
/// # Thread Safety
/// Safe to call concurrently from any thread.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn ordstate_abi_capabilities() -> u64 {
    ORDSTATE_ABI_CAPABILITIES
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_abi_version_is_one_zero() {
        assert_eq!(ordstate_abi_version_major(), 1);
        assert_eq!(ordstate_abi_version_minor(), 0);
        assert_eq!(ordstate_abi_capabilities(), 0);
    }

    #[test]
    fn test_ffi_null_prefix_overlap_and_poisoning_under_miri() {
        // Null pointers rejected.
        let mut h: *mut ordstate_venue_t = core::ptr::null_mut();
        assert_eq!(
            unsafe { ordstate_venue_create(core::ptr::null(), &mut h, core::ptr::null_mut()) },
            ORDSTATE_STATUS_NULL_POINTER
        );
        // Free(NULL) is a no-op.
        unsafe { ordstate_venue_free(core::ptr::null_mut()) };
        unsafe { ordstate_client_free(core::ptr::null_mut()) };

        // Invalid struct_size (e.g. 4) rejected.
        let mut bad_cfg = ordstate_config_t {
            struct_size: 4,
            max_orders: 4,
            max_aliases: 16,
            max_aliases_per_order: 4,
            max_ledger_entries: 16,
            max_execs_per_order: 8,
            max_seen_reports: 16,
            allow_venue_ledger_eviction: 0,
            emit_pending_cancel_report: 0,
            _reserved: [0; 6],
            hash_seed: [1; 16],
        };
        assert_eq!(
            unsafe { ordstate_venue_create(&bad_cfg, &mut h, core::ptr::null_mut()) },
            ORDSTATE_STATUS_INVALID_STRUCT_SIZE
        );

        // Valid creation + panic poisoning via guard_mut.
        bad_cfg.struct_size = core::mem::size_of::<ordstate_config_t>() as u32;
        assert_eq!(
            unsafe { ordstate_venue_create(&bad_cfg, &mut h, core::ptr::null_mut()) },
            ORDSTATE_STATUS_OK
        );
        assert!(!h.is_null());

        let mut diag = ordstate_diag_t {
            struct_size: core::mem::size_of::<ordstate_diag_t>() as u32,
            code: 0,
            msg_len: 0,
            msg: [0; 128],
        };
        let status = unsafe {
            guard::guard_mut(&mut (*h).poisoned, &mut diag, || {
                panic!("injected test panic");
            })
        };
        assert_eq!(status, ORDSTATE_STATUS_POISONED);
        assert_eq!(diag.code, ORDSTATE_STATUS_POISONED);

        // Subsequent calls return POISONED until freed.
        let mut digest = [0u8; 32];
        assert_eq!(
            unsafe { ordstate_venue_config_digest(h, &mut digest, &mut diag) },
            ORDSTATE_STATUS_POISONED
        );
        unsafe { ordstate_venue_free(h) };
    }

    #[test]
    fn test_issue_84_huge_capacity_returns_error_not_abort() {
        let cfg = ordstate_config_t {
            struct_size: core::mem::size_of::<ordstate_config_t>() as u32,
            max_orders: 4,
            max_aliases: 16,
            max_aliases_per_order: u32::MAX,
            max_ledger_entries: 16,
            max_execs_per_order: 8,
            max_seen_reports: 16,
            allow_venue_ledger_eviction: 0,
            emit_pending_cancel_report: 0,
            _reserved: [0; 6],
            hash_seed: [0x84; 16],
        };
        let mut vh: *mut ordstate_venue_t = core::ptr::null_mut();
        let mut ch: *mut ordstate_client_t = core::ptr::null_mut();
        let mut diag = ordstate_diag_t {
            struct_size: core::mem::size_of::<ordstate_diag_t>() as u32,
            code: 0,
            msg_len: 0,
            msg: [0; 128],
        };
        let vst = unsafe { ordstate_venue_create(&cfg, &mut vh, &mut diag) };
        assert_eq!(vst, ORDSTATE_STATUS_VALIDATION_FAILED);
        assert!(vh.is_null());

        let cst = unsafe { ordstate_client_create(&cfg, &mut ch, &mut diag) };
        assert_eq!(cst, ORDSTATE_STATUS_VALIDATION_FAILED);
        assert!(ch.is_null());
    }
}
