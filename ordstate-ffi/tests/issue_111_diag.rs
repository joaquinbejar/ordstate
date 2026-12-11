//! Regression test for #111: C ABI creation diagnostics surface the exceeded config limit.

use core::ffi::CStr;
use core::mem::size_of;
use ordstate::abi_types::{ordstate_config_t, ordstate_diag_t};
use ordstate::client_ffi::ordstate_client_create;
use ordstate::guard::{ordstate_client_t, ordstate_venue_t};
use ordstate::status::ORDSTATE_STATUS_VALIDATION_FAILED;
use ordstate::venue_ffi::ordstate_venue_create;

#[test]
fn issue_111_ffi_create_diag_names_exceeded_limit() {
    let mut cfg = ordstate_config_t {
        struct_size: size_of::<ordstate_config_t>() as u32,
        max_orders: 16,
        max_aliases: 64,
        max_aliases_per_order: 4_097,
        max_ledger_entries: 64,
        max_execs_per_order: 8,
        max_seen_reports: 64,
        allow_venue_ledger_eviction: 0,
        emit_pending_cancel_report: 0,
        _reserved: [0; 6],
        hash_seed: [0x11; 16],
    };

    let mut vh: *mut ordstate_venue_t = core::ptr::null_mut();
    let mut ch: *mut ordstate_client_t = core::ptr::null_mut();
    let mut diag = ordstate_diag_t {
        struct_size: size_of::<ordstate_diag_t>() as u32,
        code: 0,
        msg_len: 0,
        msg: [0; 128],
    };

    unsafe {
        let status = ordstate_venue_create(&cfg, &mut vh, &mut diag);
        assert_eq!(status, ORDSTATE_STATUS_VALIDATION_FAILED);
        assert!(vh.is_null());
        let msg = CStr::from_ptr(diag.msg.as_ptr().cast())
            .to_str()
            .expect("utf8");
        assert!(
            msg.contains("MAX_CONFIG_ALIASES_PER_ORDER") && msg.contains("4096"),
            "unexpected venue diag: {msg}"
        );

        cfg.max_orders = 100_000;
        cfg.max_aliases = 400_000;
        cfg.max_aliases_per_order = 1_024;
        diag.msg = [0; 128];
        diag.msg_len = 0;

        let status = ordstate_client_create(&cfg, &mut ch, &mut diag);
        assert_eq!(status, ORDSTATE_STATUS_VALIDATION_FAILED);
        assert!(ch.is_null());
        let msg = CStr::from_ptr(diag.msg.as_ptr().cast())
            .to_str()
            .expect("utf8");
        assert!(
            msg.contains("MAX_CONFIG_RETIRED_RING_SLOTS") && msg.contains("67108864"),
            "unexpected client diag: {msg}"
        );
    }
}
