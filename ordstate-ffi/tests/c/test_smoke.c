#include <assert.h>
#include <stdalign.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>

#include "ordstate.h"

/* Compile-time ABI layout canaries (LP64 and LLP64). */
_Static_assert(sizeof(void *) == 8, "ordstate C ABI requires 64-bit pointers");
_Static_assert(sizeof(ordstate_output_t) == 128, "ordstate_output_t must be exactly 128 bytes");
_Static_assert(alignof(ordstate_output_t) == 8, "ordstate_output_t must be 8-byte aligned");
_Static_assert(offsetof(ordstate_output_t, struct_size) == 0, "struct_size @ 0");
_Static_assert(offsetof(ordstate_output_t, kind) == 4, "kind @ 4");
_Static_assert(offsetof(ordstate_output_t, sub_kind) == 5, "sub_kind @ 5");
_Static_assert(offsetof(ordstate_output_t, ord_status) == 6, "ord_status @ 6");
_Static_assert(offsetof(ordstate_output_t, exec_type) == 7, "exec_type @ 7");
_Static_assert(offsetof(ordstate_output_t, order_key) == 8, "order_key @ 8");
_Static_assert(offsetof(ordstate_output_t, venue_code) == 16, "venue_code @ 16");
_Static_assert(offsetof(ordstate_output_t, reason_code) == 20, "reason_code @ 20");
_Static_assert(offsetof(ordstate_output_t, flags) == 21, "flags @ 21");
_Static_assert(offsetof(ordstate_output_t, payload) == 24, "payload @ 24");

static ordstate_bytes_t cbytes(const char *s) {
    ordstate_bytes_t b;
    b.ptr = (const uint8_t *)s;
    b.len = s ? strlen(s) : 0u;
    return b;
}

static ordstate_config_t make_config(void) {
    ordstate_config_t cfg;
    memset(&cfg, 0, sizeof(cfg));
    cfg.struct_size = (uint32_t)sizeof(cfg);
    cfg.max_orders = 8;
    cfg.max_aliases = 32;
    cfg.max_aliases_per_order = 4;
    cfg.max_ledger_entries = 32;
    cfg.max_execs_per_order = 8;
    cfg.max_seen_reports = 32;
    cfg.hash_seed[0] = 0x42;
    return cfg;
}

static void test_venue_e2e_and_export_replay(void) {
    ordstate_config_t cfg = make_config();
    ordstate_venue_t *venue = NULL;
    ordstate_diag_t diag;
    memset(&diag, 0, sizeof(diag));
    diag.struct_size = (uint32_t)sizeof(diag);

    assert(ordstate_venue_create(&cfg, &venue, &diag) == ORDSTATE_STATUS_OK);
    assert(venue != NULL);

    uint8_t digest[32];
    assert(ordstate_venue_config_digest(venue, &digest, &diag) == ORDSTATE_STATUS_OK);

    ordstate_output_t out_buf[ORDSTATE_MAX_OUTPUTS_PER_CALL];
    uint8_t arena[ORDSTATE_MAX_ARENA_BYTES_PER_CALL];
    ordstate_outcome_t outcome;
    memset(&outcome, 0, sizeof(outcome));
    outcome.struct_size = (uint32_t)sizeof(outcome);

    /* 1. ClientNewOrder with buffer starvation probe -> BUFFER_TOO_SMALL + zero mutation. */
    ordstate_venue_client_new_t req_new;
    memset(&req_new, 0, sizeof(req_new));
    req_new.struct_size = (uint32_t)sizeof(req_new);
    req_new.cl_ord_id = cbytes("C-NEW-1");
    req_new.report_exec_id = cbytes("R-NEW-1");
    req_new.instrument_id = cbytes("AAPL");
    req_new.side = 0; /* Buy */
    req_new.ord_type = 1; /* Limit */
    req_new.tif = 1; /* Gtc */
    req_new.term_price_scale = 2;
    req_new.term_qty_scale = 0;
    req_new.qty.mantissa = 100;
    req_new.qty.scale = 0;
    req_new.limit_px.mantissa = 15000;
    req_new.limit_px.scale = 2;
    req_new.limit_px.is_some = 1;
    req_new.user_data = 99;
    req_new.ts = 1000;

    assert(ordstate_venue_on_client_new(
               venue, &req_new, NULL, 0, sizeof(ordstate_output_t), NULL, 0, &outcome, &diag) ==
           ORDSTATE_STATUS_BUFFER_TOO_SMALL);
    assert(outcome.outputs_required == 1);

    /* Retry with full buffers succeeds. */
    assert(ordstate_venue_on_client_new(
               venue, &req_new, out_buf, ORDSTATE_MAX_OUTPUTS_PER_CALL,
               sizeof(ordstate_output_t), arena, sizeof(arena), &outcome, &diag) ==
           ORDSTATE_STATUS_OK);
    assert(outcome.kind == 0);
    assert(outcome.outputs_written == 1);
    uint64_t key = outcome.order_key;
    assert(key != 0);

    uint8_t rec_new[ORDSTATE_MAX_RECORD_BYTES];
    size_t rec_new_len = 0;
    assert(ordstate_venue_last_record(venue, rec_new, sizeof(rec_new), &rec_new_len, &diag) ==
           ORDSTATE_STATUS_OK);
    assert(rec_new_len > 6);

    /* 2. EngineAcceptNew */
    ordstate_venue_accept_new_t req_ack;
    memset(&req_ack, 0, sizeof(req_ack));
    req_ack.struct_size = (uint32_t)sizeof(req_ack);
    req_ack.key = key;
    req_ack.exec_id = cbytes("E-ACK-1");
    req_ack.venue_order_id = cbytes("V-1");
    req_ack.ts = 2000;
    assert(ordstate_venue_on_engine_accept_new(
               venue, &req_ack, out_buf, ORDSTATE_MAX_OUTPUTS_PER_CALL,
               sizeof(ordstate_output_t), arena, sizeof(arena), &outcome, &diag) ==
           ORDSTATE_STATUS_OK);
    uint8_t rec_ack[ORDSTATE_MAX_RECORD_BYTES];
    size_t rec_ack_len = 0;
    assert(ordstate_venue_last_record(venue, rec_ack, sizeof(rec_ack), &rec_ack_len, &diag) ==
           ORDSTATE_STATUS_OK);

    /* 3. EngineFill (partial 40) */
    ordstate_venue_fill_t req_fill;
    memset(&req_fill, 0, sizeof(req_fill));
    req_fill.struct_size = (uint32_t)sizeof(req_fill);
    req_fill.key = key;
    req_fill.exec_id = cbytes("E-FILL-1");
    req_fill.last_qty.mantissa = 40;
    req_fill.last_qty.scale = 0;
    req_fill.last_px.mantissa = 15000;
    req_fill.last_px.scale = 2;
    req_fill.ts = 3000;
    assert(ordstate_venue_on_engine_fill(
               venue, &req_fill, out_buf, ORDSTATE_MAX_OUTPUTS_PER_CALL,
               sizeof(ordstate_output_t), arena, sizeof(arena), &outcome, &diag) ==
           ORDSTATE_STATUS_OK);

    ordstate_order_view_t view;
    memset(&view, 0, sizeof(view));
    view.struct_size = (uint32_t)sizeof(view);
    assert(ordstate_venue_get_order(venue, key, &view, &diag) == ORDSTATE_STATUS_OK);
    assert(view.ord_status == 2); /* PartiallyFilled */
    assert(view.cum_executed.mantissa == 40);
    assert(view.leaves_qty.mantissa == 60);

    /* 4. Export to caller-owned arena, free old handle, verify arena survives! */
    ordstate_venue_snapshot_out_t exported;
    memset(&exported, 0, sizeof(exported));
    exported.struct_size = (uint32_t)sizeof(exported);
    uint8_t exp_arena[256];
    size_t exp_len = 0;
    assert(ordstate_venue_export_order(
               venue, key, &exported, exp_arena, sizeof(exp_arena), &exp_len, &diag) ==
           ORDSTATE_STATUS_OK);
    assert(exp_len > 0);
    ordstate_venue_free(venue);

    assert(exported.cl_ord_id.len == 7);
    assert(memcmp(exp_arena + exported.cl_ord_id.offset, "C-NEW-1", 7) == 0);

    /* 5. Replay into fresh handle suppresses side effects. */
    ordstate_venue_t *replayed = NULL;
    assert(ordstate_venue_create(&cfg, &replayed, &diag) == ORDSTATE_STATUS_OK);
    assert(ordstate_venue_replay_record(
               replayed, rec_new, rec_new_len, out_buf, ORDSTATE_MAX_OUTPUTS_PER_CALL,
               sizeof(ordstate_output_t), arena, sizeof(arena), &outcome, &diag) ==
           ORDSTATE_STATUS_OK);
    assert(ordstate_venue_replay_record(
               replayed, rec_ack, rec_ack_len, out_buf, ORDSTATE_MAX_OUTPUTS_PER_CALL,
               sizeof(ordstate_output_t), arena, sizeof(arena), &outcome, &diag) ==
           ORDSTATE_STATUS_OK);
    assert(outcome.outputs_written == 0); /* EmitExecReport suppressed on replay */
    ordstate_venue_free(replayed);
}

static void test_client_e2e(void) {
    ordstate_config_t cfg = make_config();
    ordstate_client_t *client = NULL;
    ordstate_diag_t diag;
    memset(&diag, 0, sizeof(diag));
    diag.struct_size = (uint32_t)sizeof(diag);

    assert(ordstate_client_create(&cfg, &client, &diag) == ORDSTATE_STATUS_OK);
    assert(client != NULL);

    ordstate_output_t out_buf[ORDSTATE_MAX_OUTPUTS_PER_CALL];
    uint8_t arena[ORDSTATE_MAX_ARENA_BYTES_PER_CALL];
    ordstate_outcome_t outcome;
    memset(&outcome, 0, sizeof(outcome));
    outcome.struct_size = (uint32_t)sizeof(outcome);

    ordstate_client_send_new_t snew;
    memset(&snew, 0, sizeof(snew));
    snew.struct_size = (uint32_t)sizeof(snew);
    snew.cl_ord_id = cbytes("CL-1");
    snew.instrument_id = cbytes("MSFT");
    snew.side = 1; /* Sell */
    snew.ord_type = 1; /* Limit */
    snew.tif = 1; /* Gtc */
    snew.term_price_scale = 2;
    snew.term_qty_scale = 0;
    snew.qty.mantissa = 50;
    snew.qty.scale = 0;
    snew.limit_px.mantissa = 40000;
    snew.limit_px.scale = 2;
    snew.limit_px.is_some = 1;
    snew.ts = 100;

    assert(ordstate_client_send_new(
               client, &snew, out_buf, ORDSTATE_MAX_OUTPUTS_PER_CALL,
               sizeof(ordstate_output_t), arena, sizeof(arena), &outcome, &diag) ==
           ORDSTATE_STATUS_OK);
    uint64_t key = outcome.order_key;
    assert(key != 0);

    /* Iter orders */
    uint32_t cursor = 0;
    uint64_t keys[4];
    size_t written = 0;
    assert(ordstate_client_iter_orders(client, &cursor, keys, 4, &written, &diag) ==
           ORDSTATE_STATUS_OK);
    assert(written == 1);
    assert(keys[0] == key);

    /* Export snapshot */
    ordstate_order_snapshot_t snap;
    memset(&snap, 0, sizeof(snap));
    snap.struct_size = (uint32_t)sizeof(snap);
    assert(ordstate_client_export_order(client, key, &snap, &diag) == ORDSTATE_STATUS_OK);
    assert(snap.order_qty.mantissa == 50);

    ordstate_client_free(client);
}

int main(void) {
    assert(ordstate_abi_version_major() == 0u);
    assert(ordstate_abi_version_minor() == 1u);
    assert(ordstate_abi_capabilities() == 0u);
    test_venue_e2e_and_export_replay();
    test_client_e2e();
    return 0;
}
