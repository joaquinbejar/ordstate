package ordstate_cgo_smoke

/*
#cgo CFLAGS: -I../../include
#cgo darwin LDFLAGS: ${SRCDIR}/../../../target/debug/libordstate.a
#cgo linux LDFLAGS: ${SRCDIR}/../../../target/debug/libordstate.a -lpthread -ldl -lm
#include <stdlib.h>
#include <string.h>
#include "ordstate.h"
*/
import "C"

import (
	"fmt"
	"unsafe"
)

func cBytes(s string) (C.ordstate_bytes_t, func()) {
	cs := C.CBytes([]byte(s))
	return C.ordstate_bytes_t{
		ptr: (*C.uint8_t)(cs),
		len: C.uintptr_t(len(s)),
	}, func() { C.free(cs) }
}

// RunVenueSmoke exercises ABI version discovery, venue creation, staging a new
// order, querying the order view, and freeing the handle over cgo.
func RunVenueSmoke() error {
	if got := uint32(C.ordstate_abi_version_major()); got != 0 {
		return fmt.Errorf("expected ABI major 0, got %d", got)
	}
	if got := uint32(C.ordstate_abi_version_minor()); got != 2 {
		return fmt.Errorf("expected ABI minor 1, got %d", got)
	}
	if got := uint64(C.ordstate_abi_capabilities()); got != 0 {
		return fmt.Errorf("expected ABI capabilities 0, got %d", got)
	}

	var cfg C.ordstate_config_t
	cfg.struct_size = C.uint32_t(unsafe.Sizeof(cfg))
	cfg.max_orders = 8
	cfg.max_aliases = 32
	cfg.max_aliases_per_order = 4
	cfg.max_ledger_entries = 32
	cfg.max_execs_per_order = 8
	cfg.max_seen_reports = 32
	cfg.hash_seed[0] = 0x42

	var diag C.ordstate_diag_t
	diag.struct_size = C.uint32_t(unsafe.Sizeof(diag))
	var handle *C.ordstate_venue_t

	if st := C.ordstate_venue_create(&cfg, &handle, &diag); st != C.ORDSTATE_STATUS_OK {
		return fmt.Errorf("ordstate_venue_create failed: status=%d", st)
	}
	defer C.ordstate_venue_free(handle)

	cl, freeCl := cBytes("GO-CL-1")
	defer freeCl()
	rep, freeRep := cBytes("GO-R-1")
	defer freeRep()
	inst, freeInst := cBytes("AAPL")
	defer freeInst()

	var req C.ordstate_venue_client_new_t
	req.struct_size = C.uint32_t(unsafe.Sizeof(req))
	req.cl_ord_id = cl
	req.report_exec_id = rep
	req.instrument_id = inst
	req.side = 0
	req.ord_type = 1 // Limit
	req.tif = 1      // GTC
	req.term_price_scale = 2
	req.term_qty_scale = 0
	req.qty.mantissa = 100
	req.limit_px.mantissa = 15000
	req.limit_px.scale = 2
	req.limit_px.is_some = 1
	req.ts = 100

	var outBuf [C.ORDSTATE_MAX_OUTPUTS_PER_CALL]C.ordstate_output_t
	var arena [C.ORDSTATE_MAX_ARENA_BYTES_PER_CALL]C.uint8_t
	var outcome C.ordstate_outcome_t
	outcome.struct_size = C.uint32_t(unsafe.Sizeof(outcome))

	st := C.ordstate_venue_on_client_new(
		handle,
		&req,
		&outBuf[0],
		C.uintptr_t(len(outBuf)),
		C.uintptr_t(unsafe.Sizeof(outBuf[0])),
		&arena[0],
		C.uintptr_t(len(arena)),
		&outcome,
		&diag,
	)
	if st != C.ORDSTATE_STATUS_OK {
		return fmt.Errorf("ordstate_venue_on_client_new failed: status=%d", st)
	}
	if outcome.order_key == 0 {
		return fmt.Errorf("expected non-zero order_key")
	}

	var view C.ordstate_order_view_t
	view.struct_size = C.uint32_t(unsafe.Sizeof(view))
	if st := C.ordstate_venue_get_order(handle, outcome.order_key, &view, &diag); st != C.ORDSTATE_STATUS_OK {
		return fmt.Errorf("ordstate_venue_get_order failed: status=%d", st)
	}
	if view.order_qty.mantissa != 100 {
		return fmt.Errorf("expected order_qty 100, got %d", view.order_qty.mantissa)
	}
	return nil
}

// RunClientSmoke exercises client creation, SendNew, OnAckNew, OnExecution,
// order view query, and freeing the handle over cgo.
func RunClientSmoke() error {
	var cfg C.ordstate_config_t
	cfg.struct_size = C.uint32_t(unsafe.Sizeof(cfg))
	cfg.max_orders = 8
	cfg.max_aliases = 32
	cfg.max_aliases_per_order = 4
	cfg.max_ledger_entries = 32
	cfg.max_execs_per_order = 8
	cfg.max_seen_reports = 32
	cfg.hash_seed[0] = 0x55

	var diag C.ordstate_diag_t
	diag.struct_size = C.uint32_t(unsafe.Sizeof(diag))
	var handle *C.ordstate_client_t

	if st := C.ordstate_client_create(&cfg, &handle, &diag); st != C.ORDSTATE_STATUS_OK {
		return fmt.Errorf("ordstate_client_create failed: status=%d", st)
	}
	defer C.ordstate_client_free(handle)

	cl, freeCl := cBytes("GO-CCL-1")
	defer freeCl()
	inst, freeInst := cBytes("MSFT")
	defer freeInst()
	vid, freeVid := cBytes("GO-VID-1")
	defer freeVid()
	eid, freeEid := cBytes("GO-EID-1")
	defer freeEid()

	var outBuf [C.ORDSTATE_MAX_OUTPUTS_PER_CALL]C.ordstate_output_t
	var arena [C.ORDSTATE_MAX_ARENA_BYTES_PER_CALL]C.uint8_t
	var outcome C.ordstate_outcome_t
	outcome.struct_size = C.uint32_t(unsafe.Sizeof(outcome))

	var snew C.ordstate_client_send_new_t
	snew.struct_size = C.uint32_t(unsafe.Sizeof(snew))
	snew.cl_ord_id = cl
	snew.instrument_id = inst
	snew.side = 0
	snew.ord_type = 1
	snew.tif = 1
	snew.term_price_scale = 2
	snew.qty.mantissa = 50
	snew.limit_px.mantissa = 20000
	snew.limit_px.scale = 2
	snew.limit_px.is_some = 1
	snew.ts = 100

	if st := C.ordstate_client_send_new(
		handle, &snew, &outBuf[0], C.uintptr_t(len(outBuf)),
		C.uintptr_t(unsafe.Sizeof(outBuf[0])), &arena[0], C.uintptr_t(len(arena)),
		&outcome, &diag,
	); st != C.ORDSTATE_STATUS_OK {
		return fmt.Errorf("ordstate_client_send_new failed: status=%d", st)
	}
	key := outcome.order_key

	var target C.ordstate_order_ref_t
	target.struct_size = C.uint32_t(unsafe.Sizeof(target))
	target.kind = 0
	target.order_key = key

	var ack C.ordstate_client_ack_new_t
	ack.struct_size = C.uint32_t(unsafe.Sizeof(ack))
	ack.target = target
	ack.cl_ord_id = cl
	ack.venue_order_id = vid
	ack.obs_boundary.is_some = 1
	ack.obs_boundary.epoch = 1
	ack.obs_boundary.seq = 1
	ack.ts = 110

	if st := C.ordstate_client_on_ack_new(
		handle, &ack, &outBuf[0], C.uintptr_t(len(outBuf)),
		C.uintptr_t(unsafe.Sizeof(outBuf[0])), &arena[0], C.uintptr_t(len(arena)),
		&outcome, &diag,
	); st != C.ORDSTATE_STATUS_OK {
		return fmt.Errorf("ordstate_client_on_ack_new failed: status=%d", st)
	}

	var exec C.ordstate_client_exec_t
	exec.struct_size = C.uint32_t(unsafe.Sizeof(exec))
	exec.target = target
	exec.cl_ord_id = cl
	exec.venue_order_id = vid
	exec.obs_boundary.is_some = 1
	exec.obs_boundary.epoch = 1
	exec.obs_boundary.seq = 2
	exec.exec_id = eid
	exec.last_qty.mantissa = 20
	exec.last_px.mantissa = 20000
	exec.last_px.scale = 2
	exec.ts = 120

	if st := C.ordstate_client_on_execution(
		handle, &exec, &outBuf[0], C.uintptr_t(len(outBuf)),
		C.uintptr_t(unsafe.Sizeof(outBuf[0])), &arena[0], C.uintptr_t(len(arena)),
		&outcome, &diag,
	); st != C.ORDSTATE_STATUS_OK {
		return fmt.Errorf("ordstate_client_on_execution failed: status=%d", st)
	}

	var view C.ordstate_order_view_t
	view.struct_size = C.uint32_t(unsafe.Sizeof(view))
	if st := C.ordstate_client_get_order(handle, key, &view, &diag); st != C.ORDSTATE_STATUS_OK {
		return fmt.Errorf("ordstate_client_get_order failed: status=%d", st)
	}
	if view.cum_accounted.mantissa != 20 || view.leaves_qty.mantissa != 30 {
		return fmt.Errorf("unexpected view: cum=%d leaves=%d", view.cum_accounted.mantissa, view.leaves_qty.mantissa)
	}
	return nil
}
