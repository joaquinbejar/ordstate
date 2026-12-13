package ordstate

/*
#cgo pkg-config: ordstate
#include <stdlib.h>
#include "ordstate.h"
*/
import "C"

import "unsafe"

// AckState indicates whether an order has been acknowledged by the venue.
type AckState uint8

const (
	AckUnacknowledged AckState = 0
	AckAcknowledged   AckState = 1
)

// ClosureState indicates whether an order is open or closed.
type ClosureState uint8

const (
	ClosureOpen     ClosureState = 0
	ClosureRejected ClosureState = 1
	ClosureCanceled ClosureState = 2
	ClosureExpired  ClosureState = 3
)

// OrdRejReason is the order rejection reason (FIX tag 103).
type OrdRejReason uint8

const (
	OrdRejOther              OrdRejReason = 0
	OrdRejUnknownSymbol      OrdRejReason = 1
	OrdRejExchangeClosed     OrdRejReason = 2
	OrdRejOrderExceedsLimit  OrdRejReason = 3
	OrdRejTooLateToEnter     OrdRejReason = 4
	OrdRejUnknownOrder       OrdRejReason = 5
	OrdRejDuplicateOrder     OrdRejReason = 6
	OrdRejInvalidOrderParams OrdRejReason = 7
)

// CxlRejReason is the cancel/replace rejection reason (FIX tag 102).
type CxlRejReason uint8

const (
	CxlRejTooLateToCancel  CxlRejReason = 0
	CxlRejUnknownOrder     CxlRejReason = 1
	CxlRejBrokerOption     CxlRejReason = 2
	CxlRejAlreadyPending   CxlRejReason = 3
	CxlRejDuplicateClOrdID CxlRejReason = 4
	CxlRejOther            CxlRejReason = 5
)

// CxlRejResponseTo identifies whether a cancel reject responds to a cancel or cancel/replace.
type CxlRejResponseTo uint8

const (
	CxlRejResponseCancel        CxlRejResponseTo = 0
	CxlRejResponseCancelReplace CxlRejResponseTo = 1
)

// ExecRestatementReason is the restatement reason (FIX tag 378).
type ExecRestatementReason uint8

const (
	RestateOther             ExecRestatementReason = 0
	RestateGtCorporateAction ExecRestatementReason = 1
	RestateGtRenewal         ExecRestatementReason = 2
	RestateVerbalChange      ExecRestatementReason = 3
	RestateRepricing         ExecRestatementReason = 4
	RestateBrokerOption      ExecRestatementReason = 5
	RestatePartialDecline    ExecRestatementReason = 6
	RestateTriggerActivated  ExecRestatementReason = 7
)

// LocalRejectReason is the local pre-wire send failure reason.
type LocalRejectReason uint8

const (
	LocalRejectTransportDisconnected LocalRejectReason = 0
	LocalRejectSendError             LocalRejectReason = 1
	LocalRejectLocalValidation       LocalRejectReason = 2
	LocalRejectOther                 LocalRejectReason = 3
)

// FieldUpdateMode controls tri-state updates (zero value is Keep).
type FieldUpdateMode uint8

const (
	FieldUpdateKeep  FieldUpdateMode = C.ORDSTATE_FIELD_UPDATE_KEEP
	FieldUpdateSet   FieldUpdateMode = C.ORDSTATE_FIELD_UPDATE_SET
	FieldUpdateClear FieldUpdateMode = C.ORDSTATE_FIELD_UPDATE_CLEAR
)

// PriceUpdate is a tri-state update for an optional Price field.
type PriceUpdate struct {
	Mode  FieldUpdateMode
	Value Price
}

// SetPrice returns a PriceUpdate that sets the field to p.
func SetPrice(p Price) PriceUpdate { return PriceUpdate{Mode: FieldUpdateSet, Value: p} }

// ClearPrice returns a PriceUpdate that clears the field.
func ClearPrice() PriceUpdate { return PriceUpdate{Mode: FieldUpdateClear} }

func (u PriceUpdate) toC() C.ordstate_field_update_price_t {
	var c C.ordstate_field_update_price_t
	c.mode = C.uint8_t(u.Mode)
	if u.Mode == FieldUpdateSet {
		c.mantissa = C.int64_t(u.Value.Mantissa)
		c.scale = C.uint8_t(u.Value.Scale)
	}
	return c
}

// QtyUpdate is a tri-state update for an optional Qty field.
type QtyUpdate struct {
	Mode  FieldUpdateMode
	Value Qty
}

// SetQty returns a QtyUpdate that sets the field to q.
func SetQty(q Qty) QtyUpdate { return QtyUpdate{Mode: FieldUpdateSet, Value: q} }

// ClearQty returns a QtyUpdate that clears the field.
func ClearQty() QtyUpdate { return QtyUpdate{Mode: FieldUpdateClear} }

func (u QtyUpdate) toC() C.ordstate_field_update_qty_t {
	var c C.ordstate_field_update_qty_t
	c.mode = C.uint8_t(u.Mode)
	if u.Mode == FieldUpdateSet {
		c.mantissa = C.int64_t(u.Value.Mantissa)
		c.scale = C.uint8_t(u.Value.Scale)
	}
	return c
}

// Uint64Update is a tri-state update for an optional uint64 timestamp field.
type Uint64Update struct {
	Mode  FieldUpdateMode
	Value uint64
}

// SetUint64 returns a Uint64Update that sets the field to v.
func SetUint64(v uint64) Uint64Update { return Uint64Update{Mode: FieldUpdateSet, Value: v} }

// ClearUint64 returns a Uint64Update that clears the field.
func ClearUint64() Uint64Update { return Uint64Update{Mode: FieldUpdateClear} }

func (u Uint64Update) toC() C.ordstate_field_update_u64_t {
	var c C.ordstate_field_update_u64_t
	c.mode = C.uint8_t(u.Mode)
	if u.Mode == FieldUpdateSet {
		c.value = C.uint64_t(u.Value)
	}
	return c
}

// PriceSpecUpdate is a tri-state update for a PriceSpec field.
type PriceSpecUpdate struct {
	Mode  FieldUpdateMode
	Value PriceSpec
}

// SetPriceSpec returns a PriceSpecUpdate that sets the field to ps.
func SetPriceSpec(ps PriceSpec) PriceSpecUpdate {
	return PriceSpecUpdate{Mode: FieldUpdateSet, Value: ps}
}

// ClearPriceSpec returns a PriceSpecUpdate that clears the field.
func ClearPriceSpec() PriceSpecUpdate { return PriceSpecUpdate{Mode: FieldUpdateClear} }

func (u PriceSpecUpdate) toC() C.ordstate_field_update_price_spec_t {
	var c C.ordstate_field_update_price_spec_t
	c.mode = C.uint8_t(u.Mode)
	if u.Mode == FieldUpdateSet {
		c.value = u.Value.toC()
	}
	return c
}

func optPriceToC(p *Price) C.ordstate_opt_price_t {
	var c C.ordstate_opt_price_t
	if p != nil {
		c.mantissa = C.int64_t(p.Mantissa)
		c.scale = C.uint8_t(p.Scale)
		c.is_some = 1
	}
	return c
}

func optQtyToC(q *Qty) C.ordstate_opt_qty_t {
	var c C.ordstate_opt_qty_t
	if q != nil {
		c.mantissa = C.int64_t(q.Mantissa)
		c.scale = C.uint8_t(q.Scale)
		c.is_some = 1
	}
	return c
}

func boolToU8(b bool) C.uint8_t {
	if b {
		return 1
	}
	return 0
}

// OrderSnapshot is a client-side order snapshot for OnOrderSnapshot, AdoptOrder, and ExportOrder.
type OrderSnapshot struct {
	Side              Side
	OrdType           OrdType
	TIF               TimeInForce
	Ack               AckState
	Closure           ClosureState
	ReportedStatus    byte
	HasReportedStatus bool
	HasExpireAt       bool
	OrderQty          Qty
	LimitPx           *Price
	StopPx            *Price
	ExpireAt          uint64
	CumQty            Qty
	LeavesQty         *Qty
	AvgPx             *Price
	IsTriggered       bool
	ExecInst          uint32
	DisplayQty        *Qty
	MinQty            *Qty
	PriceSpec         PriceSpec
	ObsBoundary       *ObsBoundary
}

func (s OrderSnapshot) toC() C.ordstate_order_snapshot_t {
	var c C.ordstate_order_snapshot_t
	c.struct_size = C.uint32_t(unsafe.Sizeof(c))
	c.side = C.uint8_t(s.Side)
	c.ord_type = C.uint8_t(s.OrdType)
	c.tif = C.uint8_t(s.TIF)
	c.ack = C.uint8_t(s.Ack)
	c.closure = C.uint8_t(s.Closure)
	c.reported_status = C.uint8_t(s.ReportedStatus)
	c.has_reported_status = boolToU8(s.HasReportedStatus)
	if s.HasExpireAt || s.ExpireAt != 0 {
		c.has_expire_at = 1
		c.expire_at = C.uint64_t(s.ExpireAt)
	}
	c.order_qty.mantissa = C.int64_t(s.OrderQty.Mantissa)
	c.order_qty.scale = C.uint8_t(s.OrderQty.Scale)
	c.limit_px = optPriceToC(s.LimitPx)
	c.stop_px = optPriceToC(s.StopPx)
	c.cum_qty.mantissa = C.int64_t(s.CumQty.Mantissa)
	c.cum_qty.scale = C.uint8_t(s.CumQty.Scale)
	c.leaves_qty = optQtyToC(s.LeavesQty)
	c.avg_px = optPriceToC(s.AvgPx)
	c.is_triggered = boolToU8(s.IsTriggered)
	c.exec_inst = C.uint32_t(s.ExecInst)
	c.display_qty = optQtyToC(s.DisplayQty)
	c.min_qty = optQtyToC(s.MinQty)
	c.price_spec = s.PriceSpec.toC()
	c.obs_boundary = optObsBoundaryToC(s.ObsBoundary)
	return c
}

func snapshotFromC(c C.ordstate_order_snapshot_t) OrderSnapshot {
	s := OrderSnapshot{
		Side:              Side(c.side),
		OrdType:           OrdType(c.ord_type),
		TIF:               TimeInForce(c.tif),
		Ack:               AckState(c.ack),
		Closure:           ClosureState(c.closure),
		ReportedStatus:    byte(c.reported_status),
		HasReportedStatus: c.has_reported_status != 0,
		HasExpireAt:       c.has_expire_at != 0,
		OrderQty:          Qty{Mantissa: int64(c.order_qty.mantissa), Scale: uint8(c.order_qty.scale)},
		ExpireAt:          uint64(c.expire_at),
		CumQty:            Qty{Mantissa: int64(c.cum_qty.mantissa), Scale: uint8(c.cum_qty.scale)},
		IsTriggered:       c.is_triggered != 0,
		ExecInst:          uint32(c.exec_inst),
		PriceSpec:         priceSpecFromC(c.price_spec),
		ObsBoundary:       obsBoundaryFromC(c.obs_boundary),
	}
	if c.limit_px.is_some != 0 {
		s.LimitPx = &Price{Mantissa: int64(c.limit_px.mantissa), Scale: uint8(c.limit_px.scale)}
	}
	if c.stop_px.is_some != 0 {
		s.StopPx = &Price{Mantissa: int64(c.stop_px.mantissa), Scale: uint8(c.stop_px.scale)}
	}
	if c.leaves_qty.is_some != 0 {
		s.LeavesQty = &Qty{Mantissa: int64(c.leaves_qty.mantissa), Scale: uint8(c.leaves_qty.scale)}
	}
	if c.avg_px.is_some != 0 {
		s.AvgPx = &Price{Mantissa: int64(c.avg_px.mantissa), Scale: uint8(c.avg_px.scale)}
	}
	if c.display_qty.is_some != 0 {
		s.DisplayQty = &Qty{Mantissa: int64(c.display_qty.mantissa), Scale: uint8(c.display_qty.scale)}
	}
	if c.min_qty.is_some != 0 {
		s.MinQty = &Qty{Mantissa: int64(c.min_qty.mantissa), Scale: uint8(c.min_qty.scale)}
	}
	return s
}

// ============================================================================
// VenueRegistry lifecycle methods
// ============================================================================

// VenueReplaceRequest describes a ClientReplaceRequest input for VenueRegistry.
type VenueReplaceRequest struct {
	ClOrdID       string
	OrigClOrdID   string
	ReportExecID  string
	NewQty        Qty
	NewLimitPx    PriceUpdate
	NewStopPx     PriceUpdate
	NewExpireAt   Uint64Update
	NewDisplayQty QtyUpdate
	NewMinQty     QtyUpdate
	NewPriceSpec  PriceSpecUpdate
	TS            uint64
}

// VenueTriggerStop describes an EngineTriggerStop input for VenueRegistry.
type VenueTriggerStop struct {
	OrderKey         uint64
	ExecID           string
	TriggeredStopPx  *Price
	ActivatedLimitPx *Price
	TS               uint64
}

// IterOrders returns the OrderKeys of all live orders currently tracked in the venue registry.
func (r *VenueRegistry) IterOrders() ([]uint64, error) {
	if r.handle == nil {
		return nil, ErrClosed
	}
	var diag C.ordstate_diag_t
	diag.struct_size = C.uint32_t(unsafe.Sizeof(diag))
	var cursor C.uint32_t
	var chunk [64]C.uint64_t
	var out []uint64
	for {
		var written C.uintptr_t
		st := C.ordstate_venue_iter_orders(r.handle, &cursor, &chunk[0], C.uintptr_t(len(chunk)), &written, &diag)
		if err := checkStatus("ordstate_venue_iter_orders", st); err != nil {
			return nil, err
		}
		if written == 0 {
			break
		}
		for i := 0; i < int(written); i++ {
			out = append(out, uint64(chunk[i]))
		}
		if int(written) < len(chunk) {
			break
		}
	}
	return out, nil
}

// EngineRejectNew rejects a staged new order.
func (r *VenueRegistry) EngineRejectNew(orderKey uint64, execID string, reason OrdRejReason, venueCode int32, ts uint64) (ApplyOutcome, error) {
	if r.handle == nil {
		return ApplyOutcome{}, ErrClosed
	}
	eid, freeEid := r.sc.cBytesSlot(0, execID)
	defer freeEid()

	var creq C.ordstate_venue_reject_new_t
	creq.struct_size = C.uint32_t(unsafe.Sizeof(creq))
	creq.key = C.uint64_t(orderKey)
	creq.exec_id = eid
	creq.reason = C.uint8_t(reason)
	creq.venue_code = C.int32_t(venueCode)
	creq.ts = C.uint64_t(ts)

	r.sc.outcome.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.outcome))
	r.sc.diag.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.diag))

	st := C.ordstate_venue_on_engine_reject_new(
		r.handle, &creq, &r.sc.outBuf[0], C.uintptr_t(len(r.sc.outBuf)),
		C.uintptr_t(unsafe.Sizeof(r.sc.outBuf[0])), &r.sc.arena[0], C.uintptr_t(len(r.sc.arena)),
		&r.sc.outcome, &r.sc.diag,
	)
	if err := checkStatus("ordstate_venue_on_engine_reject_new", st); err != nil {
		return ApplyOutcome{}, err
	}
	return outcomeFromC(r.sc.outcome, &r.sc.outBuf, &r.sc.arena), nil
}

// EngineRejectCancel rejects a pending cancel request.
func (r *VenueRegistry) EngineRejectCancel(orderKey uint64, reqClOrdID string, reason CxlRejReason, venueCode int32, ts uint64) (ApplyOutcome, error) {
	if r.handle == nil {
		return ApplyOutcome{}, ErrClosed
	}
	req, freeReq := r.sc.cBytesSlot(0, reqClOrdID)
	defer freeReq()

	var creq C.ordstate_venue_reject_cancel_t
	creq.struct_size = C.uint32_t(unsafe.Sizeof(creq))
	creq.key = C.uint64_t(orderKey)
	creq.req_cl_ord_id = req
	creq.reason = C.uint8_t(reason)
	creq.venue_code = C.int32_t(venueCode)
	creq.ts = C.uint64_t(ts)

	r.sc.outcome.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.outcome))
	r.sc.diag.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.diag))

	st := C.ordstate_venue_on_engine_reject_cancel(
		r.handle, &creq, &r.sc.outBuf[0], C.uintptr_t(len(r.sc.outBuf)),
		C.uintptr_t(unsafe.Sizeof(r.sc.outBuf[0])), &r.sc.arena[0], C.uintptr_t(len(r.sc.arena)),
		&r.sc.outcome, &r.sc.diag,
	)
	if err := checkStatus("ordstate_venue_on_engine_reject_cancel", st); err != nil {
		return ApplyOutcome{}, err
	}
	return outcomeFromC(r.sc.outcome, &r.sc.outBuf, &r.sc.arena), nil
}

// ClientReplaceRequest stages a client cancel/replace request.
func (r *VenueRegistry) ClientReplaceRequest(req VenueReplaceRequest) (ApplyOutcome, error) {
	if r.handle == nil {
		return ApplyOutcome{}, ErrClosed
	}
	cl, freeCl := r.sc.cBytesSlot(0, req.ClOrdID)
	defer freeCl()
	orig, freeOrig := r.sc.cBytesSlot(1, req.OrigClOrdID)
	defer freeOrig()
	rep, freeRep := r.sc.cBytesSlot(2, req.ReportExecID)
	defer freeRep()

	var creq C.ordstate_venue_client_replace_t
	creq.struct_size = C.uint32_t(unsafe.Sizeof(creq))
	creq.cl_ord_id = cl
	creq.orig_cl_ord_id = orig
	creq.report_exec_id = rep
	creq.new_qty.mantissa = C.int64_t(req.NewQty.Mantissa)
	creq.new_qty.scale = C.uint8_t(req.NewQty.Scale)
	creq.new_limit_px = req.NewLimitPx.toC()
	creq.new_stop_px = req.NewStopPx.toC()
	creq.new_expire_at = req.NewExpireAt.toC()
	creq.new_display_qty = req.NewDisplayQty.toC()
	creq.new_min_qty = req.NewMinQty.toC()
	creq.new_price_spec = req.NewPriceSpec.toC()
	creq.ts = C.uint64_t(req.TS)

	r.sc.outcome.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.outcome))
	r.sc.diag.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.diag))

	st := C.ordstate_venue_on_client_replace(
		r.handle, &creq, &r.sc.outBuf[0], C.uintptr_t(len(r.sc.outBuf)),
		C.uintptr_t(unsafe.Sizeof(r.sc.outBuf[0])), &r.sc.arena[0], C.uintptr_t(len(r.sc.arena)),
		&r.sc.outcome, &r.sc.diag,
	)
	if err := checkStatus("ordstate_venue_on_client_replace", st); err != nil {
		return ApplyOutcome{}, err
	}
	return outcomeFromC(r.sc.outcome, &r.sc.outBuf, &r.sc.arena), nil
}

// EngineAcceptReplace accepts a pending replace request.
func (r *VenueRegistry) EngineAcceptReplace(orderKey uint64, execID, reqClOrdID, newVenueOrderID string, ts uint64) (ApplyOutcome, error) {
	if r.handle == nil {
		return ApplyOutcome{}, ErrClosed
	}
	eid, freeEid := r.sc.cBytesSlot(0, execID)
	defer freeEid()
	req, freeReq := r.sc.cBytesSlot(1, reqClOrdID)
	defer freeReq()
	vid, freeVid := r.sc.cBytesSlot(2, newVenueOrderID)
	defer freeVid()

	var creq C.ordstate_venue_accept_replace_t
	creq.struct_size = C.uint32_t(unsafe.Sizeof(creq))
	creq.key = C.uint64_t(orderKey)
	creq.exec_id = eid
	creq.req_cl_ord_id = req
	creq.new_venue_order_id = vid
	creq.ts = C.uint64_t(ts)

	r.sc.outcome.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.outcome))
	r.sc.diag.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.diag))

	st := C.ordstate_venue_on_engine_accept_replace(
		r.handle, &creq, &r.sc.outBuf[0], C.uintptr_t(len(r.sc.outBuf)),
		C.uintptr_t(unsafe.Sizeof(r.sc.outBuf[0])), &r.sc.arena[0], C.uintptr_t(len(r.sc.arena)),
		&r.sc.outcome, &r.sc.diag,
	)
	if err := checkStatus("ordstate_venue_on_engine_accept_replace", st); err != nil {
		return ApplyOutcome{}, err
	}
	return outcomeFromC(r.sc.outcome, &r.sc.outBuf, &r.sc.arena), nil
}

// EngineRejectReplace rejects a pending replace request.
func (r *VenueRegistry) EngineRejectReplace(orderKey uint64, reqClOrdID string, reason CxlRejReason, venueCode int32, ts uint64) (ApplyOutcome, error) {
	if r.handle == nil {
		return ApplyOutcome{}, ErrClosed
	}
	req, freeReq := r.sc.cBytesSlot(0, reqClOrdID)
	defer freeReq()

	var creq C.ordstate_venue_reject_replace_t
	creq.struct_size = C.uint32_t(unsafe.Sizeof(creq))
	creq.key = C.uint64_t(orderKey)
	creq.req_cl_ord_id = req
	creq.reason = C.uint8_t(reason)
	creq.venue_code = C.int32_t(venueCode)
	creq.ts = C.uint64_t(ts)

	r.sc.outcome.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.outcome))
	r.sc.diag.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.diag))

	st := C.ordstate_venue_on_engine_reject_replace(
		r.handle, &creq, &r.sc.outBuf[0], C.uintptr_t(len(r.sc.outBuf)),
		C.uintptr_t(unsafe.Sizeof(r.sc.outBuf[0])), &r.sc.arena[0], C.uintptr_t(len(r.sc.arena)),
		&r.sc.outcome, &r.sc.diag,
	)
	if err := checkStatus("ordstate_venue_on_engine_reject_replace", st); err != nil {
		return ApplyOutcome{}, err
	}
	return outcomeFromC(r.sc.outcome, &r.sc.outBuf, &r.sc.arena), nil
}

// EngineBust busts (cancels) a previously recorded execution.
func (r *VenueRegistry) EngineBust(orderKey uint64, execID, execRefID string, reopen bool, ts uint64) (ApplyOutcome, error) {
	if r.handle == nil {
		return ApplyOutcome{}, ErrClosed
	}
	eid, freeEid := r.sc.cBytesSlot(0, execID)
	defer freeEid()
	ref, freeRef := r.sc.cBytesSlot(1, execRefID)
	defer freeRef()

	var creq C.ordstate_venue_bust_t
	creq.struct_size = C.uint32_t(unsafe.Sizeof(creq))
	creq.key = C.uint64_t(orderKey)
	creq.exec_id = eid
	creq.exec_ref_id = ref
	creq.reopen = boolToU8(reopen)
	creq.ts = C.uint64_t(ts)

	r.sc.outcome.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.outcome))
	r.sc.diag.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.diag))

	st := C.ordstate_venue_on_engine_bust(
		r.handle, &creq, &r.sc.outBuf[0], C.uintptr_t(len(r.sc.outBuf)),
		C.uintptr_t(unsafe.Sizeof(r.sc.outBuf[0])), &r.sc.arena[0], C.uintptr_t(len(r.sc.arena)),
		&r.sc.outcome, &r.sc.diag,
	)
	if err := checkStatus("ordstate_venue_on_engine_bust", st); err != nil {
		return ApplyOutcome{}, err
	}
	return outcomeFromC(r.sc.outcome, &r.sc.outBuf, &r.sc.arena), nil
}

// EngineCorrect corrects a previously recorded execution.
func (r *VenueRegistry) EngineCorrect(orderKey uint64, execID, execRefID string, newQty Qty, newPx Price, reopen bool, ts uint64) (ApplyOutcome, error) {
	if r.handle == nil {
		return ApplyOutcome{}, ErrClosed
	}
	eid, freeEid := r.sc.cBytesSlot(0, execID)
	defer freeEid()
	ref, freeRef := r.sc.cBytesSlot(1, execRefID)
	defer freeRef()

	var creq C.ordstate_venue_correct_t
	creq.struct_size = C.uint32_t(unsafe.Sizeof(creq))
	creq.key = C.uint64_t(orderKey)
	creq.exec_id = eid
	creq.exec_ref_id = ref
	creq.new_qty.mantissa = C.int64_t(newQty.Mantissa)
	creq.new_qty.scale = C.uint8_t(newQty.Scale)
	creq.new_px.mantissa = C.int64_t(newPx.Mantissa)
	creq.new_px.scale = C.uint8_t(newPx.Scale)
	creq.reopen = boolToU8(reopen)
	creq.ts = C.uint64_t(ts)

	r.sc.outcome.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.outcome))
	r.sc.diag.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.diag))

	st := C.ordstate_venue_on_engine_correct(
		r.handle, &creq, &r.sc.outBuf[0], C.uintptr_t(len(r.sc.outBuf)),
		C.uintptr_t(unsafe.Sizeof(r.sc.outBuf[0])), &r.sc.arena[0], C.uintptr_t(len(r.sc.arena)),
		&r.sc.outcome, &r.sc.diag,
	)
	if err := checkStatus("ordstate_venue_on_engine_correct", st); err != nil {
		return ApplyOutcome{}, err
	}
	return outcomeFromC(r.sc.outcome, &r.sc.outBuf, &r.sc.arena), nil
}

// EngineTriggerStop marks a stop or trailing-stop order as triggered.
func (r *VenueRegistry) EngineTriggerStop(req VenueTriggerStop) (ApplyOutcome, error) {
	if r.handle == nil {
		return ApplyOutcome{}, ErrClosed
	}
	eid, freeEid := r.sc.cBytesSlot(0, req.ExecID)
	defer freeEid()

	var creq C.ordstate_venue_trigger_stop_t
	creq.struct_size = C.uint32_t(unsafe.Sizeof(creq))
	creq.key = C.uint64_t(req.OrderKey)
	creq.exec_id = eid
	creq.triggered_stop_px = optPriceToC(req.TriggeredStopPx)
	creq.activated_limit_px = optPriceToC(req.ActivatedLimitPx)
	creq.ts = C.uint64_t(req.TS)

	r.sc.outcome.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.outcome))
	r.sc.diag.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.diag))

	st := C.ordstate_venue_on_engine_trigger_stop(
		r.handle, &creq, &r.sc.outBuf[0], C.uintptr_t(len(r.sc.outBuf)),
		C.uintptr_t(unsafe.Sizeof(r.sc.outBuf[0])), &r.sc.arena[0], C.uintptr_t(len(r.sc.arena)),
		&r.sc.outcome, &r.sc.diag,
	)
	if err := checkStatus("ordstate_venue_on_engine_trigger_stop", st); err != nil {
		return ApplyOutcome{}, err
	}
	return outcomeFromC(r.sc.outcome, &r.sc.outBuf, &r.sc.arena), nil
}

// EngineRestate records an authoritative trailing-stop price restatement.
func (r *VenueRegistry) EngineRestate(orderKey uint64, execID string, reason ExecRestatementReason, restateRev uint64, newStopPx Price, ts uint64) (ApplyOutcome, error) {
	if r.handle == nil {
		return ApplyOutcome{}, ErrClosed
	}
	eid, freeEid := r.sc.cBytesSlot(0, execID)
	defer freeEid()

	var creq C.ordstate_venue_restate_t
	creq.struct_size = C.uint32_t(unsafe.Sizeof(creq))
	creq.key = C.uint64_t(orderKey)
	creq.exec_id = eid
	creq.reason = C.uint8_t(reason)
	creq.restate_rev = C.uint64_t(restateRev)
	creq.new_stop_px.mantissa = C.int64_t(newStopPx.Mantissa)
	creq.new_stop_px.scale = C.uint8_t(newStopPx.Scale)
	creq.ts = C.uint64_t(ts)

	r.sc.outcome.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.outcome))
	r.sc.diag.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.diag))

	st := C.ordstate_venue_on_engine_restate(
		r.handle, &creq, &r.sc.outBuf[0], C.uintptr_t(len(r.sc.outBuf)),
		C.uintptr_t(unsafe.Sizeof(r.sc.outBuf[0])), &r.sc.arena[0], C.uintptr_t(len(r.sc.arena)),
		&r.sc.outcome, &r.sc.diag,
	)
	if err := checkStatus("ordstate_venue_on_engine_restate", st); err != nil {
		return ApplyOutcome{}, err
	}
	return outcomeFromC(r.sc.outcome, &r.sc.outBuf, &r.sc.arena), nil
}

// EngineExpire expires an open order (pass expectedDeadlineRev != nil for timer-driven expiry).
func (r *VenueRegistry) EngineExpire(orderKey uint64, execID string, expectedDeadlineRev *uint64, ts uint64) (ApplyOutcome, error) {
	if r.handle == nil {
		return ApplyOutcome{}, ErrClosed
	}
	eid, freeEid := r.sc.cBytesSlot(0, execID)
	defer freeEid()

	var creq C.ordstate_venue_expire_t
	creq.struct_size = C.uint32_t(unsafe.Sizeof(creq))
	creq.key = C.uint64_t(orderKey)
	creq.exec_id = eid
	if expectedDeadlineRev != nil {
		creq.expected_deadline_rev = C.uint64_t(*expectedDeadlineRev)
		creq.has_expected_deadline_rev = 1
	}
	creq.ts = C.uint64_t(ts)

	r.sc.outcome.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.outcome))
	r.sc.diag.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.diag))

	st := C.ordstate_venue_on_engine_expire(
		r.handle, &creq, &r.sc.outBuf[0], C.uintptr_t(len(r.sc.outBuf)),
		C.uintptr_t(unsafe.Sizeof(r.sc.outBuf[0])), &r.sc.arena[0], C.uintptr_t(len(r.sc.arena)),
		&r.sc.outcome, &r.sc.diag,
	)
	if err := checkStatus("ordstate_venue_on_engine_expire", st); err != nil {
		return ApplyOutcome{}, err
	}
	return outcomeFromC(r.sc.outcome, &r.sc.outBuf, &r.sc.arena), nil
}

// VenueTimer delivers a host timer callback for an armed deadline revision.
func (r *VenueRegistry) VenueTimer(orderKey, deadlineRev, now uint64) (ApplyOutcome, error) {
	if r.handle == nil {
		return ApplyOutcome{}, ErrClosed
	}
	var creq C.ordstate_venue_timer_t
	creq.struct_size = C.uint32_t(unsafe.Sizeof(creq))
	creq.key = C.uint64_t(orderKey)
	creq.deadline_rev = C.uint64_t(deadlineRev)
	creq.now = C.uint64_t(now)

	r.sc.outcome.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.outcome))
	r.sc.diag.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.diag))

	st := C.ordstate_venue_on_timer(
		r.handle, &creq, &r.sc.outBuf[0], C.uintptr_t(len(r.sc.outBuf)),
		C.uintptr_t(unsafe.Sizeof(r.sc.outBuf[0])), &r.sc.arena[0], C.uintptr_t(len(r.sc.arena)),
		&r.sc.outcome, &r.sc.diag,
	)
	if err := checkStatus("ordstate_venue_on_timer", st); err != nil {
		return ApplyOutcome{}, err
	}
	return outcomeFromC(r.sc.outcome, &r.sc.outBuf, &r.sc.arena), nil
}

// ============================================================================
// ClientRegistry lifecycle methods
// ============================================================================

// ClientSendReplace describes a SendReplace input for ClientRegistry.
type ClientSendReplace struct {
	ReqClOrdID    string
	OrderKey      uint64
	NewQty        Qty
	NewLimitPx    PriceUpdate
	NewStopPx     PriceUpdate
	NewExpireAt   Uint64Update
	NewDisplayQty QtyUpdate
	NewMinQty     QtyUpdate
	NewPriceSpec  PriceSpecUpdate
	TS            uint64
}

// ClientReplaced describes an OnReplaced input for ClientRegistry.
type ClientReplaced struct {
	OrderKey          uint64
	ClOrdID           string
	VenueOrderID      string
	ReqClOrdID        string
	NewVenueOrderID   string
	NewQty            Qty
	NewLimitPx        PriceUpdate
	NewStopPx         PriceUpdate
	NewExpireAt       Uint64Update
	NewDisplayQty     QtyUpdate
	NewMinQty         QtyUpdate
	NewPriceSpec      PriceSpecUpdate
	Unsolicited       bool
	ResetsCumBaseline bool
	ObsBoundary       *ObsBoundary
	TS                uint64
}

// ClientCancelReject describes an OnCancelReject input for ClientRegistry.
type ClientCancelReject struct {
	OrderKey          uint64
	ClOrdID           string
	VenueOrderID      string
	ReqClOrdID        string
	ResponseTo        CxlRejResponseTo
	Reason            CxlRejReason
	ReportedStatus    byte
	HasReportedStatus bool
	VenueCode         int32
	ObsBoundary       *ObsBoundary
	TS                uint64
}

// ClientRestated describes an OnRestated input for ClientRegistry.
type ClientRestated struct {
	OrderKey          uint64
	ClOrdID           string
	VenueOrderID      string
	RestatementReason ExecRestatementReason
	Triggered         bool
	NewQty            *Qty
	NewLimitPx        *Price
	NewStopPx         *Price
	NewDisplayQty     QtyUpdate
	NewMinQty         QtyUpdate
	NewPriceSpec      PriceSpecUpdate
	ReportedStatus    byte
	HasReportedStatus bool
	ObsBoundary       *ObsBoundary
	TS                uint64
}

// ClientCanceled describes a full OnCanceledReport input for ClientRegistry,
// including optional observation boundary and broker-reported totals.
type ClientCanceled struct {
	OrderKey       uint64
	ClOrdID        string
	VenueOrderID   string
	ReportedCum    *Qty
	ReportedLeaves *Qty
	ReportedAvgPx  *Price
	ObsBoundary    *ObsBoundary
	TS             uint64
}

// ClientExecution describes a full OnExecutionReport input for ClientRegistry,
// including optional freshness proof, observation boundary, and broker-reported totals.
type ClientExecution struct {
	OrderKey          uint64
	ClOrdID           string
	VenueOrderID      string
	ExecID            string
	LastQty           Qty
	LastPx            Price
	ReportedCum       *Qty
	ReportedLeaves    *Qty
	ReportedAvgPx     *Price
	AliasSegment      string
	ReportedStatus    byte
	HasReportedStatus bool
	FreshnessProven   bool
	ObsBoundary       *ObsBoundary
	TS                uint64
}

// ClientTradeCancel describes an OnTradeCancel input for ClientRegistry.
type ClientTradeCancel struct {
	OrderKey          uint64
	ClOrdID           string
	VenueOrderID      string
	ExecID            string
	ExecRefID         string
	RevNum            *uint64
	ReportedCum       *Qty
	ReportedLeaves    *Qty
	ReportedStatus    byte
	HasReportedStatus bool
	FreshnessProven   bool
	PredecessorProven bool
	ObsBoundary       *ObsBoundary
	TS                uint64
}

// ClientTradeCorrect describes an OnTradeCorrect input for ClientRegistry.
type ClientTradeCorrect struct {
	OrderKey          uint64
	ClOrdID           string
	VenueOrderID      string
	ExecID            string
	ExecRefID         string
	RevNum            *uint64
	NewQty            Qty
	NewPx             Price
	ReportedCum       *Qty
	ReportedLeaves    *Qty
	ReportedStatus    byte
	HasReportedStatus bool
	FreshnessProven   bool
	PredecessorProven bool
	ObsBoundary       *ObsBoundary
	TS                uint64
}

// ClientOrderSnapshot describes an OnOrderSnapshot input for ClientRegistry.
type ClientOrderSnapshot struct {
	OrderKey             uint64
	ClOrdID              string
	VenueOrderID         string
	Snapshot             OrderSnapshot
	Authoritative        bool
	CutoverProven        bool
	ResolvedCancelReqID  string
	ResolvedReplaceReqID string
	TS                   uint64
}

// ClientAdoptOrder describes an AdoptOrder input for ClientRegistry.
type ClientAdoptOrder struct {
	ClOrdID      string
	VenueOrderID string
	InstrumentID string
	Snapshot     OrderSnapshot
	UserData     uint64
	TS           uint64
}

// IterOrders returns the OrderKeys of all live orders currently tracked in the client registry.
func (r *ClientRegistry) IterOrders() ([]uint64, error) {
	if r.handle == nil {
		return nil, ErrClosed
	}
	var diag C.ordstate_diag_t
	diag.struct_size = C.uint32_t(unsafe.Sizeof(diag))
	var cursor C.uint32_t
	var chunk [64]C.uint64_t
	var out []uint64
	for {
		var written C.uintptr_t
		st := C.ordstate_client_iter_orders(r.handle, &cursor, &chunk[0], C.uintptr_t(len(chunk)), &written, &diag)
		if err := checkStatus("ordstate_client_iter_orders", st); err != nil {
			return nil, err
		}
		if written == 0 {
			break
		}
		for i := 0; i < int(written); i++ {
			out = append(out, uint64(chunk[i]))
		}
		if int(written) < len(chunk) {
			break
		}
	}
	return out, nil
}

// ExportOrder exports an OrderSnapshot for the order identified by orderKey.
func (r *ClientRegistry) ExportOrder(orderKey uint64) (OrderSnapshot, error) {
	if r.handle == nil {
		return OrderSnapshot{}, ErrClosed
	}
	var snap C.ordstate_order_snapshot_t
	snap.struct_size = C.uint32_t(unsafe.Sizeof(snap))
	var diag C.ordstate_diag_t
	diag.struct_size = C.uint32_t(unsafe.Sizeof(diag))
	if err := checkStatus("ordstate_client_export_order", C.ordstate_client_export_order(r.handle, C.uint64_t(orderKey), &snap, &diag)); err != nil {
		return OrderSnapshot{}, err
	}
	return snapshotFromC(snap), nil
}

// OnRejectNew applies a venue rejection for a new order without an observation boundary.
func (r *ClientRegistry) OnRejectNew(orderKey uint64, clOrdID, venueOrderID string, reason OrdRejReason, venueCode int32, ts uint64) (ApplyOutcome, error) {
	return r.OnRejectNewWithObs(orderKey, clOrdID, venueOrderID, reason, venueCode, nil, ts)
}

// OnRejectNewWithObs applies a venue rejection for a new order with an optional observation boundary.
func (r *ClientRegistry) OnRejectNewWithObs(orderKey uint64, clOrdID, venueOrderID string, reason OrdRejReason, venueCode int32, obs *ObsBoundary, ts uint64) (ApplyOutcome, error) {
	if r.handle == nil {
		return ApplyOutcome{}, ErrClosed
	}
	cl, freeCl := r.sc.cBytesSlot(0, clOrdID)
	defer freeCl()
	vid, freeVid := r.sc.cBytesSlot(1, venueOrderID)
	defer freeVid()

	var creq C.ordstate_client_reject_new_t
	creq.struct_size = C.uint32_t(unsafe.Sizeof(creq))
	creq.target = keyTarget(orderKey)
	creq.cl_ord_id = cl
	creq.venue_order_id = vid
	creq.reason = C.uint8_t(reason)
	creq.venue_code = C.int32_t(venueCode)
	creq.obs_boundary = optObsBoundaryToC(obs)
	creq.ts = C.uint64_t(ts)

	r.sc.outcome.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.outcome))
	r.sc.diag.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.diag))

	st := C.ordstate_client_on_reject_new(
		r.handle, &creq, &r.sc.outBuf[0], C.uintptr_t(len(r.sc.outBuf)),
		C.uintptr_t(unsafe.Sizeof(r.sc.outBuf[0])), &r.sc.arena[0], C.uintptr_t(len(r.sc.arena)),
		&r.sc.outcome, &r.sc.diag,
	)
	if err := checkStatus("ordstate_client_on_reject_new", st); err != nil {
		return ApplyOutcome{}, err
	}
	return outcomeFromC(r.sc.outcome, &r.sc.outBuf, &r.sc.arena), nil
}

// SendReplace registers local intent to replace an order.
func (r *ClientRegistry) SendReplace(req ClientSendReplace) (ApplyOutcome, error) {
	if r.handle == nil {
		return ApplyOutcome{}, ErrClosed
	}
	reqID, freeReq := r.sc.cBytesSlot(0, req.ReqClOrdID)
	defer freeReq()

	var creq C.ordstate_client_send_replace_t
	creq.struct_size = C.uint32_t(unsafe.Sizeof(creq))
	creq.req_cl_ord_id = reqID
	creq.target = keyTarget(req.OrderKey)
	creq.new_qty.mantissa = C.int64_t(req.NewQty.Mantissa)
	creq.new_qty.scale = C.uint8_t(req.NewQty.Scale)
	creq.new_limit_px = req.NewLimitPx.toC()
	creq.new_stop_px = req.NewStopPx.toC()
	creq.new_expire_at = req.NewExpireAt.toC()
	creq.new_display_qty = req.NewDisplayQty.toC()
	creq.new_min_qty = req.NewMinQty.toC()
	creq.new_price_spec = req.NewPriceSpec.toC()
	creq.ts = C.uint64_t(req.TS)

	r.sc.outcome.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.outcome))
	r.sc.diag.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.diag))

	st := C.ordstate_client_send_replace(
		r.handle, &creq, &r.sc.outBuf[0], C.uintptr_t(len(r.sc.outBuf)),
		C.uintptr_t(unsafe.Sizeof(r.sc.outBuf[0])), &r.sc.arena[0], C.uintptr_t(len(r.sc.arena)),
		&r.sc.outcome, &r.sc.diag,
	)
	if err := checkStatus("ordstate_client_send_replace", st); err != nil {
		return ApplyOutcome{}, err
	}
	return outcomeFromC(r.sc.outcome, &r.sc.outBuf, &r.sc.arena), nil
}

// OnReplaced applies a venue replacement confirmation (solicited or unsolicited).
func (r *ClientRegistry) OnReplaced(req ClientReplaced) (ApplyOutcome, error) {
	if r.handle == nil {
		return ApplyOutcome{}, ErrClosed
	}
	cl, freeCl := r.sc.cBytesSlot(0, req.ClOrdID)
	defer freeCl()
	vid, freeVid := r.sc.cBytesSlot(1, req.VenueOrderID)
	defer freeVid()
	reqID, freeReq := r.sc.cBytesSlot(2, req.ReqClOrdID)
	defer freeReq()
	newVid, freeNewVid := r.sc.cBytesSlot(3, req.NewVenueOrderID)
	defer freeNewVid()

	r.sc.clientReplaced = C.ordstate_client_replaced_t{}
	creq := &r.sc.clientReplaced
	creq.struct_size = C.uint32_t(unsafe.Sizeof(*creq))
	creq.target = keyTarget(req.OrderKey)
	creq.cl_ord_id = cl
	creq.venue_order_id = vid
	creq.req_cl_ord_id = reqID
	creq.new_venue_order_id = newVid
	creq.new_qty.mantissa = C.int64_t(req.NewQty.Mantissa)
	creq.new_qty.scale = C.uint8_t(req.NewQty.Scale)
	creq.new_limit_px = req.NewLimitPx.toC()
	creq.new_stop_px = req.NewStopPx.toC()
	creq.new_expire_at = req.NewExpireAt.toC()
	creq.new_display_qty = req.NewDisplayQty.toC()
	creq.new_min_qty = req.NewMinQty.toC()
	creq.new_price_spec = req.NewPriceSpec.toC()
	creq.unsolicited = boolToU8(req.Unsolicited)
	creq.resets_cum_baseline = boolToU8(req.ResetsCumBaseline)
	creq.obs_boundary = optObsBoundaryToC(req.ObsBoundary)
	creq.ts = C.uint64_t(req.TS)

	r.sc.outcome.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.outcome))
	r.sc.diag.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.diag))

	st := C.ordstate_client_on_replaced(
		r.handle, creq, &r.sc.outBuf[0], C.uintptr_t(len(r.sc.outBuf)),
		C.uintptr_t(unsafe.Sizeof(r.sc.outBuf[0])), &r.sc.arena[0], C.uintptr_t(len(r.sc.arena)),
		&r.sc.outcome, &r.sc.diag,
	)
	if err := checkStatus("ordstate_client_on_replaced", st); err != nil {
		return ApplyOutcome{}, err
	}
	return outcomeFromC(r.sc.outcome, &r.sc.outBuf, &r.sc.arena), nil
}

// OnCanceledReport applies a full counterparty cancellation report, allowing callers
// to supply broker-reported cumulative quantity, leaves quantity, average price,
// and an optional observation boundary.
func (r *ClientRegistry) OnCanceledReport(req ClientCanceled) (ApplyOutcome, error) {
	if r.handle == nil {
		return ApplyOutcome{}, ErrClosed
	}
	cl, freeCl := r.sc.cBytesSlot(0, req.ClOrdID)
	defer freeCl()
	vid, freeVid := r.sc.cBytesSlot(1, req.VenueOrderID)
	defer freeVid()

	r.sc.clientCanceled = C.ordstate_client_canceled_t{}
	creq := &r.sc.clientCanceled
	creq.struct_size = C.uint32_t(unsafe.Sizeof(*creq))
	creq.target = keyTarget(req.OrderKey)
	creq.cl_ord_id = cl
	creq.venue_order_id = vid
	creq.obs_boundary = optObsBoundaryToC(req.ObsBoundary)
	creq.reported_cum = optQtyToC(req.ReportedCum)
	creq.reported_leaves = optQtyToC(req.ReportedLeaves)
	creq.reported_avg_px = optPriceToC(req.ReportedAvgPx)
	creq.ts = C.uint64_t(req.TS)

	r.sc.outcome.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.outcome))
	r.sc.diag.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.diag))

	st := C.ordstate_client_on_canceled(
		r.handle, creq, &r.sc.outBuf[0], C.uintptr_t(len(r.sc.outBuf)),
		C.uintptr_t(unsafe.Sizeof(r.sc.outBuf[0])), &r.sc.arena[0], C.uintptr_t(len(r.sc.arena)),
		&r.sc.outcome, &r.sc.diag,
	)
	if err := checkStatus("ordstate_client_on_canceled", st); err != nil {
		return ApplyOutcome{}, err
	}
	return outcomeFromC(r.sc.outcome, &r.sc.outBuf, &r.sc.arena), nil
}

// OnExpired applies a venue expiry report without an observation boundary.
func (r *ClientRegistry) OnExpired(orderKey uint64, clOrdID, venueOrderID string, reportedCum *Qty, ts uint64) (ApplyOutcome, error) {
	return r.OnExpiredWithObs(orderKey, clOrdID, venueOrderID, reportedCum, nil, ts)
}

// OnExpiredWithObs applies a venue expiry report with an optional observation boundary.
func (r *ClientRegistry) OnExpiredWithObs(orderKey uint64, clOrdID, venueOrderID string, reportedCum *Qty, obs *ObsBoundary, ts uint64) (ApplyOutcome, error) {
	if r.handle == nil {
		return ApplyOutcome{}, ErrClosed
	}
	cl, freeCl := r.sc.cBytesSlot(0, clOrdID)
	defer freeCl()
	vid, freeVid := r.sc.cBytesSlot(1, venueOrderID)
	defer freeVid()

	var creq C.ordstate_client_expired_t
	creq.struct_size = C.uint32_t(unsafe.Sizeof(creq))
	creq.target = keyTarget(orderKey)
	creq.cl_ord_id = cl
	creq.venue_order_id = vid
	creq.reported_cum = optQtyToC(reportedCum)
	creq.obs_boundary = optObsBoundaryToC(obs)
	creq.ts = C.uint64_t(ts)

	r.sc.outcome.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.outcome))
	r.sc.diag.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.diag))

	st := C.ordstate_client_on_expired(
		r.handle, &creq, &r.sc.outBuf[0], C.uintptr_t(len(r.sc.outBuf)),
		C.uintptr_t(unsafe.Sizeof(r.sc.outBuf[0])), &r.sc.arena[0], C.uintptr_t(len(r.sc.arena)),
		&r.sc.outcome, &r.sc.diag,
	)
	if err := checkStatus("ordstate_client_on_expired", st); err != nil {
		return ApplyOutcome{}, err
	}
	return outcomeFromC(r.sc.outcome, &r.sc.outBuf, &r.sc.arena), nil
}

// OnCancelReject applies a venue cancel or cancel/replace rejection.
func (r *ClientRegistry) OnCancelReject(req ClientCancelReject) (ApplyOutcome, error) {
	if r.handle == nil {
		return ApplyOutcome{}, ErrClosed
	}
	cl, freeCl := r.sc.cBytesSlot(0, req.ClOrdID)
	defer freeCl()
	vid, freeVid := r.sc.cBytesSlot(1, req.VenueOrderID)
	defer freeVid()
	reqID, freeReq := r.sc.cBytesSlot(2, req.ReqClOrdID)
	defer freeReq()

	var creq C.ordstate_client_cancel_reject_t
	creq.struct_size = C.uint32_t(unsafe.Sizeof(creq))
	creq.target = keyTarget(req.OrderKey)
	creq.cl_ord_id = cl
	creq.venue_order_id = vid
	creq.req_cl_ord_id = reqID
	creq.response_to = C.uint8_t(req.ResponseTo)
	creq.reason = C.uint8_t(req.Reason)
	creq.reported_status = C.uint8_t(req.ReportedStatus)
	creq.has_reported_status = boolToU8(req.HasReportedStatus)
	creq.venue_code = C.int32_t(req.VenueCode)
	creq.obs_boundary = optObsBoundaryToC(req.ObsBoundary)
	creq.ts = C.uint64_t(req.TS)

	r.sc.outcome.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.outcome))
	r.sc.diag.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.diag))

	st := C.ordstate_client_on_cancel_reject(
		r.handle, &creq, &r.sc.outBuf[0], C.uintptr_t(len(r.sc.outBuf)),
		C.uintptr_t(unsafe.Sizeof(r.sc.outBuf[0])), &r.sc.arena[0], C.uintptr_t(len(r.sc.arena)),
		&r.sc.outcome, &r.sc.diag,
	)
	if err := checkStatus("ordstate_client_on_cancel_reject", st); err != nil {
		return ApplyOutcome{}, err
	}
	return outcomeFromC(r.sc.outcome, &r.sc.outBuf, &r.sc.arena), nil
}

// OnRestated applies a venue restatement report (e.g., repricing or stop trigger activation).
func (r *ClientRegistry) OnRestated(req ClientRestated) (ApplyOutcome, error) {
	if r.handle == nil {
		return ApplyOutcome{}, ErrClosed
	}
	cl, freeCl := r.sc.cBytesSlot(0, req.ClOrdID)
	defer freeCl()
	vid, freeVid := r.sc.cBytesSlot(1, req.VenueOrderID)
	defer freeVid()

	var creq C.ordstate_client_restated_t
	creq.struct_size = C.uint32_t(unsafe.Sizeof(creq))
	creq.target = keyTarget(req.OrderKey)
	creq.cl_ord_id = cl
	creq.venue_order_id = vid
	creq.new_qty = optQtyToC(req.NewQty)
	creq.new_limit_px = optPriceToC(req.NewLimitPx)
	creq.new_stop_px = optPriceToC(req.NewStopPx)
	creq.new_display_qty = req.NewDisplayQty.toC()
	creq.new_min_qty = req.NewMinQty.toC()
	creq.new_price_spec = req.NewPriceSpec.toC()
	creq.restatement_reason = C.uint8_t(req.RestatementReason)
	creq.triggered = boolToU8(req.Triggered)
	creq.reported_status = C.uint8_t(req.ReportedStatus)
	creq.has_reported_status = boolToU8(req.HasReportedStatus)
	creq.obs_boundary = optObsBoundaryToC(req.ObsBoundary)
	creq.ts = C.uint64_t(req.TS)

	r.sc.outcome.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.outcome))
	r.sc.diag.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.diag))

	st := C.ordstate_client_on_restated(
		r.handle, &creq, &r.sc.outBuf[0], C.uintptr_t(len(r.sc.outBuf)),
		C.uintptr_t(unsafe.Sizeof(r.sc.outBuf[0])), &r.sc.arena[0], C.uintptr_t(len(r.sc.arena)),
		&r.sc.outcome, &r.sc.diag,
	)
	if err := checkStatus("ordstate_client_on_restated", st); err != nil {
		return ApplyOutcome{}, err
	}
	return outcomeFromC(r.sc.outcome, &r.sc.outBuf, &r.sc.arena), nil
}

// OnExecutionReport applies a full counterparty execution report, allowing callers
// to supply explicit freshness_proven, observation boundary, and broker-reported totals.
func (r *ClientRegistry) OnExecutionReport(req ClientExecution) (ApplyOutcome, error) {
	if r.handle == nil {
		return ApplyOutcome{}, ErrClosed
	}
	cl, freeCl := r.sc.cBytesSlot(0, req.ClOrdID)
	defer freeCl()
	vid, freeVid := r.sc.cBytesSlot(1, req.VenueOrderID)
	defer freeVid()
	eid, freeEid := r.sc.cBytesSlot(2, req.ExecID)
	defer freeEid()
	alias, freeAlias := r.sc.cBytesSlot(3, req.AliasSegment)
	defer freeAlias()

	r.sc.clientExec = C.ordstate_client_exec_t{}
	creq := &r.sc.clientExec
	creq.struct_size = C.uint32_t(unsafe.Sizeof(*creq))
	creq.target = keyTarget(req.OrderKey)
	creq.cl_ord_id = cl
	creq.venue_order_id = vid
	creq.obs_boundary = optObsBoundaryToC(req.ObsBoundary)
	creq.exec_id = eid
	creq.last_qty.mantissa = C.int64_t(req.LastQty.Mantissa)
	creq.last_qty.scale = C.uint8_t(req.LastQty.Scale)
	creq.last_px.mantissa = C.int64_t(req.LastPx.Mantissa)
	creq.last_px.scale = C.uint8_t(req.LastPx.Scale)
	creq.reported_cum = optQtyToC(req.ReportedCum)
	creq.reported_leaves = optQtyToC(req.ReportedLeaves)
	creq.reported_avg_px = optPriceToC(req.ReportedAvgPx)
	creq.alias_segment = alias
	creq.reported_status = C.uint8_t(req.ReportedStatus)
	creq.has_reported_status = boolToU8(req.HasReportedStatus)
	creq.freshness_proven = boolToU8(req.FreshnessProven)
	creq.ts = C.uint64_t(req.TS)

	r.sc.outcome.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.outcome))
	r.sc.diag.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.diag))

	st := C.ordstate_client_on_execution(
		r.handle, creq, &r.sc.outBuf[0], C.uintptr_t(len(r.sc.outBuf)),
		C.uintptr_t(unsafe.Sizeof(r.sc.outBuf[0])), &r.sc.arena[0], C.uintptr_t(len(r.sc.arena)),
		&r.sc.outcome, &r.sc.diag,
	)
	if err := checkStatus("ordstate_client_on_execution", st); err != nil {
		return ApplyOutcome{}, err
	}
	return outcomeFromC(r.sc.outcome, &r.sc.outBuf, &r.sc.arena), nil
}

// OnTradeCancel applies a counterparty trade bust report.
func (r *ClientRegistry) OnTradeCancel(req ClientTradeCancel) (ApplyOutcome, error) {
	if r.handle == nil {
		return ApplyOutcome{}, ErrClosed
	}
	cl, freeCl := r.sc.cBytesSlot(0, req.ClOrdID)
	defer freeCl()
	vid, freeVid := r.sc.cBytesSlot(1, req.VenueOrderID)
	defer freeVid()
	eid, freeEid := r.sc.cBytesSlot(2, req.ExecID)
	defer freeEid()
	ref, freeRef := r.sc.cBytesSlot(3, req.ExecRefID)
	defer freeRef()

	r.sc.clientTradeCancel = C.ordstate_client_trade_cancel_t{}
	creq := &r.sc.clientTradeCancel
	creq.struct_size = C.uint32_t(unsafe.Sizeof(*creq))
	creq.target = keyTarget(req.OrderKey)
	creq.cl_ord_id = cl
	creq.venue_order_id = vid
	creq.exec_id = eid
	creq.exec_ref_id = ref
	if req.RevNum != nil {
		creq.rev_num = C.uint64_t(*req.RevNum)
		creq.has_rev_num = 1
	}
	creq.reported_cum = optQtyToC(req.ReportedCum)
	creq.reported_leaves = optQtyToC(req.ReportedLeaves)
	creq.reported_status = C.uint8_t(req.ReportedStatus)
	creq.has_reported_status = boolToU8(req.HasReportedStatus)
	creq.freshness_proven = boolToU8(req.FreshnessProven)
	creq.predecessor_proven = boolToU8(req.PredecessorProven)
	creq.obs_boundary = optObsBoundaryToC(req.ObsBoundary)
	creq.ts = C.uint64_t(req.TS)

	r.sc.outcome.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.outcome))
	r.sc.diag.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.diag))

	st := C.ordstate_client_on_trade_cancel(
		r.handle, creq, &r.sc.outBuf[0], C.uintptr_t(len(r.sc.outBuf)),
		C.uintptr_t(unsafe.Sizeof(r.sc.outBuf[0])), &r.sc.arena[0], C.uintptr_t(len(r.sc.arena)),
		&r.sc.outcome, &r.sc.diag,
	)
	if err := checkStatus("ordstate_client_on_trade_cancel", st); err != nil {
		return ApplyOutcome{}, err
	}
	return outcomeFromC(r.sc.outcome, &r.sc.outBuf, &r.sc.arena), nil
}

// OnTradeCorrect applies a counterparty trade correction report.
func (r *ClientRegistry) OnTradeCorrect(req ClientTradeCorrect) (ApplyOutcome, error) {
	if r.handle == nil {
		return ApplyOutcome{}, ErrClosed
	}
	cl, freeCl := r.sc.cBytesSlot(0, req.ClOrdID)
	defer freeCl()
	vid, freeVid := r.sc.cBytesSlot(1, req.VenueOrderID)
	defer freeVid()
	eid, freeEid := r.sc.cBytesSlot(2, req.ExecID)
	defer freeEid()
	ref, freeRef := r.sc.cBytesSlot(3, req.ExecRefID)
	defer freeRef()

	r.sc.clientTradeCorrect = C.ordstate_client_trade_correct_t{}
	creq := &r.sc.clientTradeCorrect
	creq.struct_size = C.uint32_t(unsafe.Sizeof(*creq))
	creq.target = keyTarget(req.OrderKey)
	creq.cl_ord_id = cl
	creq.venue_order_id = vid
	creq.exec_id = eid
	creq.exec_ref_id = ref
	if req.RevNum != nil {
		creq.rev_num = C.uint64_t(*req.RevNum)
		creq.has_rev_num = 1
	}
	creq.new_qty.mantissa = C.int64_t(req.NewQty.Mantissa)
	creq.new_qty.scale = C.uint8_t(req.NewQty.Scale)
	creq.new_px.mantissa = C.int64_t(req.NewPx.Mantissa)
	creq.new_px.scale = C.uint8_t(req.NewPx.Scale)
	creq.reported_cum = optQtyToC(req.ReportedCum)
	creq.reported_leaves = optQtyToC(req.ReportedLeaves)
	creq.reported_status = C.uint8_t(req.ReportedStatus)
	creq.has_reported_status = boolToU8(req.HasReportedStatus)
	creq.freshness_proven = boolToU8(req.FreshnessProven)
	creq.predecessor_proven = boolToU8(req.PredecessorProven)
	creq.obs_boundary = optObsBoundaryToC(req.ObsBoundary)
	creq.ts = C.uint64_t(req.TS)

	r.sc.outcome.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.outcome))
	r.sc.diag.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.diag))

	st := C.ordstate_client_on_trade_correct(
		r.handle, creq, &r.sc.outBuf[0], C.uintptr_t(len(r.sc.outBuf)),
		C.uintptr_t(unsafe.Sizeof(r.sc.outBuf[0])), &r.sc.arena[0], C.uintptr_t(len(r.sc.arena)),
		&r.sc.outcome, &r.sc.diag,
	)
	if err := checkStatus("ordstate_client_on_trade_correct", st); err != nil {
		return ApplyOutcome{}, err
	}
	return outcomeFromC(r.sc.outcome, &r.sc.outBuf, &r.sc.arena), nil
}

// ClientTimer delivers a host timer callback for an armed deadline revision.
func (r *ClientRegistry) ClientTimer(orderKey, deadlineRev, now uint64) (ApplyOutcome, error) {
	if r.handle == nil {
		return ApplyOutcome{}, ErrClosed
	}
	var creq C.ordstate_client_timer_t
	creq.struct_size = C.uint32_t(unsafe.Sizeof(creq))
	creq.key = C.uint64_t(orderKey)
	creq.deadline_rev = C.uint64_t(deadlineRev)
	creq.now = C.uint64_t(now)

	r.sc.outcome.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.outcome))
	r.sc.diag.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.diag))

	st := C.ordstate_client_on_timer(
		r.handle, &creq, &r.sc.outBuf[0], C.uintptr_t(len(r.sc.outBuf)),
		C.uintptr_t(unsafe.Sizeof(r.sc.outBuf[0])), &r.sc.arena[0], C.uintptr_t(len(r.sc.arena)),
		&r.sc.outcome, &r.sc.diag,
	)
	if err := checkStatus("ordstate_client_on_timer", st); err != nil {
		return ApplyOutcome{}, err
	}
	return outcomeFromC(r.sc.outcome, &r.sc.outBuf, &r.sc.arena), nil
}

// SendFailed reports a local pre-wire send failure for a pending request.
func (r *ClientRegistry) SendFailed(reqClOrdID string, reason LocalRejectReason, ts uint64) (ApplyOutcome, error) {
	if r.handle == nil {
		return ApplyOutcome{}, ErrClosed
	}
	reqID, freeReq := r.sc.cBytesSlot(0, reqClOrdID)
	defer freeReq()

	var creq C.ordstate_client_send_failed_t
	creq.struct_size = C.uint32_t(unsafe.Sizeof(creq))
	creq.req_cl_ord_id = reqID
	creq.reason = C.uint8_t(reason)
	creq.ts = C.uint64_t(ts)

	r.sc.outcome.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.outcome))
	r.sc.diag.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.diag))

	st := C.ordstate_client_on_send_failed(
		r.handle, &creq, &r.sc.outBuf[0], C.uintptr_t(len(r.sc.outBuf)),
		C.uintptr_t(unsafe.Sizeof(r.sc.outBuf[0])), &r.sc.arena[0], C.uintptr_t(len(r.sc.arena)),
		&r.sc.outcome, &r.sc.diag,
	)
	if err := checkStatus("ordstate_client_on_send_failed", st); err != nil {
		return ApplyOutcome{}, err
	}
	return outcomeFromC(r.sc.outcome, &r.sc.outBuf, &r.sc.arena), nil
}

// SendAmbiguous reports that transport delivery outcome for a pending request is unknown.
func (r *ClientRegistry) SendAmbiguous(reqClOrdID string, ts uint64) (ApplyOutcome, error) {
	if r.handle == nil {
		return ApplyOutcome{}, ErrClosed
	}
	reqID, freeReq := r.sc.cBytesSlot(0, reqClOrdID)
	defer freeReq()

	var creq C.ordstate_client_send_ambiguous_t
	creq.struct_size = C.uint32_t(unsafe.Sizeof(creq))
	creq.req_cl_ord_id = reqID
	creq.ts = C.uint64_t(ts)

	r.sc.outcome.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.outcome))
	r.sc.diag.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.diag))

	st := C.ordstate_client_on_send_ambiguous(
		r.handle, &creq, &r.sc.outBuf[0], C.uintptr_t(len(r.sc.outBuf)),
		C.uintptr_t(unsafe.Sizeof(r.sc.outBuf[0])), &r.sc.arena[0], C.uintptr_t(len(r.sc.arena)),
		&r.sc.outcome, &r.sc.diag,
	)
	if err := checkStatus("ordstate_client_on_send_ambiguous", st); err != nil {
		return ApplyOutcome{}, err
	}
	return outcomeFromC(r.sc.outcome, &r.sc.outBuf, &r.sc.arena), nil
}

// OrderNotFound reports a venue response that a queried order is unknown without an observation boundary.
func (r *ClientRegistry) OrderNotFound(orderKey uint64, reqClOrdID string, afterCompletedSend bool, ts uint64) (ApplyOutcome, error) {
	return r.OrderNotFoundWithObs(orderKey, reqClOrdID, afterCompletedSend, nil, ts)
}

// OrderNotFoundWithObs reports a venue response that a queried order is unknown with an optional observation boundary.
func (r *ClientRegistry) OrderNotFoundWithObs(orderKey uint64, reqClOrdID string, afterCompletedSend bool, obs *ObsBoundary, ts uint64) (ApplyOutcome, error) {
	if r.handle == nil {
		return ApplyOutcome{}, ErrClosed
	}
	reqID, freeReq := r.sc.cBytesSlot(0, reqClOrdID)
	defer freeReq()

	var creq C.ordstate_client_not_found_t
	creq.struct_size = C.uint32_t(unsafe.Sizeof(creq))
	creq.target = keyTarget(orderKey)
	creq.req_cl_ord_id = reqID
	creq.after_completed_send = boolToU8(afterCompletedSend)
	creq.obs_boundary = optObsBoundaryToC(obs)
	creq.ts = C.uint64_t(ts)

	r.sc.outcome.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.outcome))
	r.sc.diag.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.diag))

	st := C.ordstate_client_on_order_not_found(
		r.handle, &creq, &r.sc.outBuf[0], C.uintptr_t(len(r.sc.outBuf)),
		C.uintptr_t(unsafe.Sizeof(r.sc.outBuf[0])), &r.sc.arena[0], C.uintptr_t(len(r.sc.arena)),
		&r.sc.outcome, &r.sc.diag,
	)
	if err := checkStatus("ordstate_client_on_order_not_found", st); err != nil {
		return ApplyOutcome{}, err
	}
	return outcomeFromC(r.sc.outcome, &r.sc.outBuf, &r.sc.arena), nil
}

// OnOrderSnapshot reconciles an order against a broker snapshot or status report.
func (r *ClientRegistry) OnOrderSnapshot(req ClientOrderSnapshot) (ApplyOutcome, error) {
	if r.handle == nil {
		return ApplyOutcome{}, ErrClosed
	}
	cl, freeCl := r.sc.cBytesSlot(0, req.ClOrdID)
	defer freeCl()
	vid, freeVid := r.sc.cBytesSlot(1, req.VenueOrderID)
	defer freeVid()
	cxlID, freeCxl := r.sc.cBytesSlot(2, req.ResolvedCancelReqID)
	defer freeCxl()
	rplID, freeRpl := r.sc.cBytesSlot(3, req.ResolvedReplaceReqID)
	defer freeRpl()

	r.sc.clientSnapshot = C.ordstate_client_snapshot_t{}
	creq := &r.sc.clientSnapshot
	creq.struct_size = C.uint32_t(unsafe.Sizeof(*creq))
	creq.target = keyTarget(req.OrderKey)
	creq.cl_ord_id = cl
	creq.venue_order_id = vid
	creq.snapshot = req.Snapshot.toC()
	creq.resolved_cancel_req_id = cxlID
	creq.resolved_replace_req_id = rplID
	creq.authoritative = boolToU8(req.Authoritative)
	creq.cutover_proven = boolToU8(req.CutoverProven)
	creq.ts = C.uint64_t(req.TS)

	r.sc.outcome.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.outcome))
	r.sc.diag.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.diag))

	st := C.ordstate_client_on_order_snapshot(
		r.handle, creq, &r.sc.outBuf[0], C.uintptr_t(len(r.sc.outBuf)),
		C.uintptr_t(unsafe.Sizeof(r.sc.outBuf[0])), &r.sc.arena[0], C.uintptr_t(len(r.sc.arena)),
		&r.sc.outcome, &r.sc.diag,
	)
	if err := checkStatus("ordstate_client_on_order_snapshot", st); err != nil {
		return ApplyOutcome{}, err
	}
	return outcomeFromC(r.sc.outcome, &r.sc.outBuf, &r.sc.arena), nil
}

// AdoptOrder adopts an existing broker order from an authoritative snapshot.
func (r *ClientRegistry) AdoptOrder(req ClientAdoptOrder) (ApplyOutcome, error) {
	if r.handle == nil {
		return ApplyOutcome{}, ErrClosed
	}
	cl, freeCl := r.sc.cBytesSlot(0, req.ClOrdID)
	defer freeCl()
	vid, freeVid := r.sc.cBytesSlot(1, req.VenueOrderID)
	defer freeVid()
	inst, freeInst := r.sc.cBytesSlot(2, req.InstrumentID)
	defer freeInst()

	var creq C.ordstate_client_adopt_t
	creq.struct_size = C.uint32_t(unsafe.Sizeof(creq))
	creq.cl_ord_id = cl
	creq.venue_order_id = vid
	creq.instrument_id = inst
	creq.snapshot = req.Snapshot.toC()
	creq.user_data = C.uint64_t(req.UserData)
	creq.ts = C.uint64_t(req.TS)

	r.sc.outcome.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.outcome))
	r.sc.diag.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.diag))

	st := C.ordstate_client_adopt_order(
		r.handle, &creq, &r.sc.outBuf[0], C.uintptr_t(len(r.sc.outBuf)),
		C.uintptr_t(unsafe.Sizeof(r.sc.outBuf[0])), &r.sc.arena[0], C.uintptr_t(len(r.sc.arena)),
		&r.sc.outcome, &r.sc.diag,
	)
	if err := checkStatus("ordstate_client_adopt_order", st); err != nil {
		return ApplyOutcome{}, err
	}
	return outcomeFromC(r.sc.outcome, &r.sc.outBuf, &r.sc.arena), nil
}
