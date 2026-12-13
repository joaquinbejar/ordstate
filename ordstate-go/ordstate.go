// Package ordstate provides idiomatic Go bindings for the ordstate C ABI 1.0
// deterministic fixed-point order state machine.
package ordstate

/*
#cgo pkg-config: ordstate
#include <stdlib.h>
#include "ordstate.h"
*/
import "C"

import (
	"encoding/binary"
	"encoding/json"
	"errors"
	"fmt"
	"unsafe"
)

// Sentinel errors returned by ordstate registries.
var (
	ErrABIMismatch   = errors.New("ordstate: incompatible C ABI major version")
	ErrClosed        = errors.New("ordstate: registry handle is closed")
	ErrOrderRejected = errors.New("ordstate: order rejected by venue")
)

// StatusError represents a non-OK status code returned by libordstate.
type StatusError struct {
	Op     string
	Status uint32
}

func (e *StatusError) Error() string {
	return fmt.Sprintf("ordstate: %s failed with status=%d", e.Op, e.Status)
}

// RejectError represents a venue wire-level order rejection (Applied with OrderKey == 0).
type RejectError struct {
	Op         string
	ReasonCode uint8
	VenueCode  int32
}

func (e *RejectError) Error() string {
	return fmt.Sprintf("ordstate: %s rejected (reason_code=%d venue_code=%d)", e.Op, e.ReasonCode, e.VenueCode)
}

// Unwrap allows errors.Is(err, ErrOrderRejected).
func (e *RejectError) Unwrap() error {
	return ErrOrderRejected
}

func checkStatus(op string, st C.ordstate_status_t) error {
	if st == C.ORDSTATE_STATUS_OK {
		return nil
	}
	return &StatusError{Op: op, Status: uint32(st)}
}

// ABIVersion returns the (major, minor) version of the linked libordstate shared/static library.
func ABIVersion() (major, minor uint32) {
	return uint32(C.ordstate_abi_version_major()), uint32(C.ordstate_abi_version_minor())
}

// ABICapabilities returns the 64-bit capability bitmask advertised by libordstate.
func ABICapabilities() uint64 {
	return uint64(C.ordstate_abi_capabilities())
}

func checkABIVersion() error {
	major, _ := ABIVersion()
	if major != 1 {
		return fmt.Errorf("%w: expected major 1, got %d", ErrABIMismatch, major)
	}
	return nil
}

// Side is the order side (FIX tag 54).
type Side uint8

const (
	SideBuy  Side = 0
	SideSell Side = 1
)

// OrdType is the order type (FIX tag 40).
type OrdType uint8

const (
	OrdTypeMarket            OrdType = 0
	OrdTypeLimit             OrdType = 1
	OrdTypeStop              OrdType = 2
	OrdTypeStopLimit         OrdType = 3
	OrdTypeTrailingStop      OrdType = 4
	OrdTypeTrailingStopLimit OrdType = 5
	OrdTypePegged            OrdType = 6
)

// PriceSpecKind selects the trailing or pegged price specification kind.
type PriceSpecKind uint8

const (
	PriceSpecNone  PriceSpecKind = 0
	PriceSpecTrail PriceSpecKind = 1
	PriceSpecPeg   PriceSpecKind = 2
)

// TrailOffsetKind selects whether a trailing stop offset is absolute or in basis points.
type TrailOffsetKind uint8

const (
	TrailOffsetAbsolute TrailOffsetKind = 0
	TrailOffsetBps      TrailOffsetKind = 1
)

// PegRefPrice identifies the reference price for a pegged order.
type PegRefPrice uint8

const (
	PegRefPrimary  PegRefPrice = 0
	PegRefMarket   PegRefPrice = 1
	PegRefMidpoint PegRefPrice = 2
	PegRefLast     PegRefPrice = 3
)

// PriceSpec carries trailing or pegged pricing parameters for OrdTypeTrailingStop,
// OrdTypeTrailingStopLimit, and OrdTypePegged orders.
type PriceSpec struct {
	Kind            PriceSpecKind
	TrailOffsetKind TrailOffsetKind
	PegRefPrice     PegRefPrice
	TrailBps        uint32
	OffsetPx        *Price
	LimitOffsetPx   *Price
}

func (p PriceSpec) toC() C.ordstate_price_spec_t {
	var c C.ordstate_price_spec_t
	c.kind = C.uint8_t(p.Kind)
	c.trail_offset_kind = C.uint8_t(p.TrailOffsetKind)
	c.peg_ref_price = C.uint8_t(p.PegRefPrice)
	c.trail_bps = C.uint32_t(p.TrailBps)
	if p.OffsetPx != nil {
		c.offset_px.mantissa = C.int64_t(p.OffsetPx.Mantissa)
		c.offset_px.scale = C.uint8_t(p.OffsetPx.Scale)
		c.offset_px.is_some = 1
	}
	if p.LimitOffsetPx != nil {
		c.limit_offset_px.mantissa = C.int64_t(p.LimitOffsetPx.Mantissa)
		c.limit_offset_px.scale = C.uint8_t(p.LimitOffsetPx.Scale)
		c.limit_offset_px.is_some = 1
	}
	return c
}

func priceSpecFromC(c C.ordstate_price_spec_t) PriceSpec {
	ps := PriceSpec{
		Kind:            PriceSpecKind(c.kind),
		TrailOffsetKind: TrailOffsetKind(c.trail_offset_kind),
		PegRefPrice:     PegRefPrice(c.peg_ref_price),
		TrailBps:        uint32(c.trail_bps),
	}
	if c.offset_px.is_some != 0 {
		ps.OffsetPx = &Price{Mantissa: int64(c.offset_px.mantissa), Scale: uint8(c.offset_px.scale)}
	}
	if c.limit_offset_px.is_some != 0 {
		ps.LimitOffsetPx = &Price{Mantissa: int64(c.limit_offset_px.mantissa), Scale: uint8(c.limit_offset_px.scale)}
	}
	return ps
}

// TimeInForce is the order time-in-force (FIX tag 59).
type TimeInForce uint8

const (
	TIFDay        TimeInForce = 0
	TIFGtc        TimeInForce = 1
	TIFGtd        TimeInForce = 2
	TIFIoc        TimeInForce = 3
	TIFFok        TimeInForce = 4
	TIFAtTheOpen  TimeInForce = 5
	TIFAtTheClose TimeInForce = 6
)

// OrdStatus is the projected 9-value FIX tag 39 status.
type OrdStatus uint8

const (
	OrdStatusPendingNew      OrdStatus = 0
	OrdStatusNew             OrdStatus = 1
	OrdStatusPartiallyFilled OrdStatus = 2
	OrdStatusFilled          OrdStatus = 3
	OrdStatusPendingCancel   OrdStatus = 4
	OrdStatusCanceled        OrdStatus = 5
	OrdStatusPendingReplace  OrdStatus = 6
	OrdStatusRejected        OrdStatus = 7
	OrdStatusExpired         OrdStatus = 8
)

// Price is a signed fixed-point price (Mantissa * 10^-Scale, Scale <= 12).
type Price struct {
	Mantissa int64
	Scale    uint8
}

// Qty is a non-negative fixed-point quantity (Mantissa * 10^-Scale, Scale <= 12).
type Qty struct {
	Mantissa int64
	Scale    uint8
}

// Config configures a VenueRegistry or ClientRegistry.
type Config struct {
	MaxOrders                uint32
	MaxAliases               uint32
	MaxAliasesPerOrder       uint32
	MaxLedgerEntries         uint32
	MaxExecsPerOrder         uint32
	MaxSeenReports           uint32
	AllowVenueLedgerEviction bool
	EmitPendingCancelReport  bool
	HashSeed                 [16]byte
}

const (
	maxConfigAliases       uint64 = 67_108_864
	maxConfigLedgerEntries uint64 = 67_108_864
)

// DefaultConfig returns a valid configuration sized for maxOrders concurrent orders.
// Sizes MaxAliases to maxOrders * 7 (capped at 67_108_864) to match RegistryConfig::for_orders
// (1 active + 1 pending cancel + 1 pending replace + 4 retired horizon aliases per order).
func DefaultConfig(maxOrders uint32) Config {
	desiredAliases := uint64(maxOrders) * 7
	if desiredAliases > maxConfigAliases {
		desiredAliases = maxConfigAliases
	}
	desiredLedger := uint64(maxOrders) * 4
	if desiredLedger > maxConfigLedgerEntries {
		desiredLedger = maxConfigLedgerEntries
	}
	aliases := uint32(desiredAliases)
	ledger := uint32(desiredLedger)
	return Config{
		MaxOrders:          maxOrders,
		MaxAliases:         aliases,
		MaxAliasesPerOrder: 4,
		MaxLedgerEntries:   ledger,
		MaxExecsPerOrder:   16,
		MaxSeenReports:     ledger,
	}
}

func (c Config) toC() C.ordstate_config_t {
	var out C.ordstate_config_t
	out.struct_size = C.uint32_t(unsafe.Sizeof(out))
	out.max_orders = C.uint32_t(c.MaxOrders)
	out.max_aliases = C.uint32_t(c.MaxAliases)
	out.max_aliases_per_order = C.uint32_t(c.MaxAliasesPerOrder)
	out.max_ledger_entries = C.uint32_t(c.MaxLedgerEntries)
	out.max_execs_per_order = C.uint32_t(c.MaxExecsPerOrder)
	out.max_seen_reports = C.uint32_t(c.MaxSeenReports)
	if c.AllowVenueLedgerEviction {
		out.allow_venue_ledger_eviction = 1
	}
	if c.EmitPendingCancelReport {
		out.emit_pending_cancel_report = 1
	}
	for i := 0; i < 16; i++ {
		out.hash_seed[i] = C.uint8_t(c.HashSeed[i])
	}
	return out
}

// Outcome kind constants matching ordstate_outcome_t.kind.
const (
	OutcomeApplied   uint8 = 0
	OutcomeIgnored   uint8 = 1
	OutcomeUncertain uint8 = 2
)

// Output kind constants matching ordstate_output_t.kind.
const (
	OutputKindEffect       uint8 = C.ORDSTATE_OUTPUT_KIND_EFFECT
	OutputKindNotification uint8 = C.ORDSTATE_OUTPUT_KIND_NOTIFICATION
	OutputKindAnomaly      uint8 = C.ORDSTATE_OUTPUT_KIND_ANOMALY
)

// Effect sub-kind discriminants (when Output.Kind == OutputKindEffect).
const (
	EffectEmitExecReport     uint8 = 0
	EffectEmitCancelReject   uint8 = 1
	EffectScheduleTimer      uint8 = 2
	EffectCancelTimer        uint8 = 3
	EffectSendNewOrder       uint8 = 4
	EffectSendCancelRequest  uint8 = 5
	EffectSendReplaceRequest uint8 = 6
	EffectQueryOrder         uint8 = 7
)

// Notification sub-kind discriminants (when Output.Kind == OutputKindNotification).
const (
	NotifyOrderStaged          uint8 = 0
	NotifyRequestStaged        uint8 = 1
	NotifyStopTriggered        uint8 = 2
	NotifyExpiryDue            uint8 = 3
	NotifyOrderAcked           uint8 = 4
	NotifyExecutionApplied     uint8 = 5
	NotifyExecutionBusted      uint8 = 6
	NotifyExecutionCorrected   uint8 = 7
	NotifyLevelAdjusted        uint8 = 8
	NotifyTermsConverged       uint8 = 9
	NotifyLocalClosureReversed uint8 = 10
	NotifyOrderClosed          uint8 = 11
	NotifyOrderAdopted         uint8 = 12
	NotifyOrderImported        uint8 = 13
	NotifyOrderPurged          uint8 = 14
)

// Anomaly sub-kind discriminants (when Output.Kind == OutputKindAnomaly).
const (
	AnomalyOverfill                uint8 = 0
	AnomalyGap                     uint8 = 1
	AnomalyUnsupportedStatus       uint8 = 2
	AnomalyNumericOverflow         uint8 = 3
	AnomalyReconciliationRequired  uint8 = 4
	AnomalyLateFillAfterClose      uint8 = 5
	AnomalyAliasCapacityExceeded   uint8 = 6
	AnomalyAliasCollision          uint8 = 7
	AnomalyUnknownExecInst         uint8 = 8
	AnomalyAllOrNonePartialClosure uint8 = 9
	AnomalyInvalidTermsForOrdType  uint8 = 10
)

// RequestKind identifies the kind of request staged in a NotifyRequestStaged notification.
type RequestKind uint8

const (
	RequestKindCancel  RequestKind = 0
	RequestKindReplace RequestKind = 1
)

// EventTerms holds the active order terms snapshot decoded on demand from the
// output arena of an EffectEmitExecReport or EffectSendNewOrder output.
type EventTerms struct {
	OrdType     OrdType
	TIF         TimeInForce
	IsTriggered bool
	HasExpireAt bool
	ExecInst    uint32
	OrderQty    Qty
	LimitPx     *Price
	StopPx      *Price
	DisplayQty  *Qty
	MinQty      *Qty
	PriceSpec   PriceSpec
	ExpireAt    uint64
}

// ReplaceTerms holds the complete tri-state replacement intent decoded from
// the output arena of an EffectSendReplaceRequest output.
type ReplaceTerms struct {
	NewQty        Qty
	NewLimitPx    PriceUpdate
	NewStopPx     PriceUpdate
	NewExpireAt   Uint64Update
	NewDisplayQty QtyUpdate
	NewMinQty     QtyUpdate
	NewPriceSpec  PriceSpecUpdate
}

// AliasCollisionInfo holds the colliding order key and external identifier for
// an AnomalyAliasCollision anomaly.
type AliasCollisionInfo struct {
	CollidingOrderKey uint64
	CollidingID       string
}

// Output is a decoded C ABI ordstate_output_t record (header + decoded payload).
//
// Fields are packed by alignment to minimize per-output memory footprint.
// Arena-backed EventTerms on EffectEmitExecReport and EffectSendNewOrder are
// retained as raw arena bytes and decoded on demand via Output.EventTerms so
// hot-path transitions do not allocate term structs unless inspected.
// Output.OrdType and Output.TIF are populated on EffectSendNewOrder and on
// EffectEmitExecReport whenever EventTerms is present; Output.Side is populated
// on EffectSendNewOrder only (exec reports do not carry Side in C ABI 1.0).
// Output implements json.Marshaler so json.Marshal includes decoded EventTerms
// and omits Side/OrdType/TIF when not carried by the output kind.
// SendReplaceRequest decodes its arena-backed ReplaceTerms eagerly so callers
// and reflect.DeepEqual observe distinct Keep/Set/Clear intent directly.
type Output struct {
	// 8-byte aligned numeric and pointer fields.
	OrderKey       uint64
	DeadlineRev    uint64
	ExpireAt       uint64
	DeltaQty       int64
	AvgPx          *Price
	NewLimitPx     *Price
	NewStopPx      *Price
	ReplaceTerms   *ReplaceTerms
	AliasCollision *AliasCollisionInfo

	// Fixed-point quantity/price value fields.
	LastQty    Qty
	LastPx     Price
	CumQty     Qty
	LeavesQty  Qty
	NewQty     Qty
	OrderQty   Qty
	MissingQty Qty

	// String fields (all slice a single per-call arena string copy).
	ExecID        string
	ExecRefID     string
	ClOrdID       string
	OrigClOrdID   string
	VenueOrderID  string
	InstrumentID  string
	rawEventTerms string

	// 4-byte aligned fields.
	VenueCode       int32
	UnknownExecInst uint32

	// 1-byte fields (header + payload discriminants/flags).
	Kind                 uint8
	SubKind              uint8
	OrdStatus            OrdStatus
	ExecType             uint8
	ReasonCode           uint8
	Side                 Side
	OrdType              OrdType
	TIF                  TimeInForce
	ReqKind              RequestKind
	FixByte              byte
	HasExpireAt          bool
	ResponseTo           CxlRejResponseTo
	CxlRejReason         CxlRejReason
	RestatementReason    ExecRestatementReason
	HasRestatementReason bool
	QtyScale             uint8
	Closure              ClosureState
	ClosureSource        uint8
}

// EventTerms decodes the arena-backed ordstate_event_terms_t payload attached to
// EffectEmitExecReport (for non-wire-reject reports, including Replaced and Restated)
// and EffectSendNewOrder outputs. Returns (EventTerms{}, false) when the output
// carries no event terms.
func (o Output) EventTerms() (EventTerms, bool) {
	if len(o.rawEventTerms) == 0 {
		return EventTerms{}, false
	}
	return decodeEventTermsBytes(o.rawEventTerms)
}

// MarshalJSON encodes Output with decoded EventTerms (when present) and omits
// Side, OrdType, and TIF when they are not carried by this output kind so
// JSON loggers never emit misleading zero enum values.
func (o Output) MarshalJSON() ([]byte, error) {
	type outputAlias Output
	type outputJSON struct {
		outputAlias
		Side       *Side        `json:"Side,omitempty"`
		OrdType    *OrdType     `json:"OrdType,omitempty"`
		TIF        *TimeInForce `json:"TIF,omitempty"`
		EventTerms *EventTerms  `json:"EventTerms,omitempty"`
	}
	j := outputJSON{outputAlias: outputAlias(o)}
	et, hasTerms := o.EventTerms()
	if hasTerms {
		j.EventTerms = &et
	}
	if o.Kind == OutputKindEffect && o.SubKind == EffectSendNewOrder {
		s := o.Side
		ot := o.OrdType
		tif := o.TIF
		j.Side = &s
		j.OrdType = &ot
		j.TIF = &tif
	} else if hasTerms {
		ot := o.OrdType
		tif := o.TIF
		j.OrdType = &ot
		j.TIF = &tif
	}
	return json.Marshal(j)
}

// ApplyOutcome summarizes the result of a transition call.
type ApplyOutcome struct {
	Kind           uint8
	Reason         uint8
	OutputsWritten uint32
	OrderKey       uint64
	Outputs        []Output
}

func payloadU64(p *[104]byte, off int) uint64 {
	return binary.LittleEndian.Uint64(p[off : off+8])
}

func payloadI64(p *[104]byte, off int) int64 {
	return int64(binary.LittleEndian.Uint64(p[off : off+8]))
}

func payloadU32(p *[104]byte, off int) uint32 {
	return binary.LittleEndian.Uint32(p[off : off+4])
}

func payloadSpanStr(p *[104]byte, off int, arena string) string {
	start := binary.LittleEndian.Uint32(p[off : off+4])
	length := binary.LittleEndian.Uint32(p[off+4 : off+8])
	if length == 0 {
		return ""
	}
	end := uint64(start) + uint64(length)
	if end > uint64(len(arena)) {
		return ""
	}
	return arena[start:end]
}

func eventTermsOrdTypeAndTIF(raw string) (OrdType, TimeInForce, bool) {
	need := int(unsafe.Sizeof(C.ordstate_event_terms_t{}))
	if len(raw) < need {
		return 0, 0, false
	}
	sz := uint32(raw[0]) | uint32(raw[1])<<8 | uint32(raw[2])<<16 | uint32(raw[3])<<24
	if sz != uint32(need) {
		return 0, 0, false
	}
	return OrdType(raw[4]), TimeInForce(raw[5]), true
}

func decodeEventTermsBytes(raw string) (EventTerms, bool) {
	var c C.ordstate_event_terms_t
	need := int(unsafe.Sizeof(c))
	if len(raw) < need {
		return EventTerms{}, false
	}
	dst := unsafe.Slice((*byte)(unsafe.Pointer(&c)), need)
	copy(dst, raw)
	if uint32(c.struct_size) != uint32(need) {
		return EventTerms{}, false
	}
	et := EventTerms{
		OrdType:     OrdType(c.ord_type),
		TIF:         TimeInForce(c.tif),
		IsTriggered: c.is_triggered != 0,
		HasExpireAt: c.has_expire_at != 0,
		ExecInst:    uint32(c.exec_inst),
		OrderQty:    Qty{Mantissa: int64(c.order_qty.mantissa), Scale: uint8(c.order_qty.scale)},
		PriceSpec:   priceSpecFromC(c.price_spec),
		ExpireAt:    uint64(c.expire_at),
	}
	if c.limit_px.is_some != 0 {
		et.LimitPx = &Price{Mantissa: int64(c.limit_px.mantissa), Scale: uint8(c.limit_px.scale)}
	}
	if c.stop_px.is_some != 0 {
		et.StopPx = &Price{Mantissa: int64(c.stop_px.mantissa), Scale: uint8(c.stop_px.scale)}
	}
	if c.display_qty.is_some != 0 {
		et.DisplayQty = &Qty{Mantissa: int64(c.display_qty.mantissa), Scale: uint8(c.display_qty.scale)}
	}
	if c.min_qty.is_some != 0 {
		et.MinQty = &Qty{Mantissa: int64(c.min_qty.mantissa), Scale: uint8(c.min_qty.scale)}
	}
	return et, true
}

func priceUpdateFromC(c C.ordstate_field_update_price_t) PriceUpdate {
	u := PriceUpdate{Mode: FieldUpdateMode(c.mode)}
	if u.Mode == FieldUpdateSet {
		u.Value = Price{Mantissa: int64(c.mantissa), Scale: uint8(c.scale)}
	}
	return u
}

func qtyUpdateFromC(c C.ordstate_field_update_qty_t) QtyUpdate {
	u := QtyUpdate{Mode: FieldUpdateMode(c.mode)}
	if u.Mode == FieldUpdateSet {
		u.Value = Qty{Mantissa: int64(c.mantissa), Scale: uint8(c.scale)}
	}
	return u
}

func uint64UpdateFromC(c C.ordstate_field_update_u64_t) Uint64Update {
	u := Uint64Update{Mode: FieldUpdateMode(c.mode)}
	if u.Mode == FieldUpdateSet {
		u.Value = uint64(c.value)
	}
	return u
}

func priceSpecUpdateFromC(c C.ordstate_field_update_price_spec_t) PriceSpecUpdate {
	u := PriceSpecUpdate{Mode: FieldUpdateMode(c.mode)}
	if u.Mode == FieldUpdateSet {
		u.Value = priceSpecFromC(c.value)
	}
	return u
}

func decodeReplaceTermsBytes(raw string) *ReplaceTerms {
	var c C.ordstate_replace_terms_t
	need := int(unsafe.Sizeof(c))
	if len(raw) < need {
		return nil
	}
	dst := unsafe.Slice((*byte)(unsafe.Pointer(&c)), need)
	copy(dst, raw)
	if uint32(c.struct_size) != uint32(need) {
		return nil
	}
	return &ReplaceTerms{
		NewQty:        Qty{Mantissa: int64(c.new_qty.mantissa), Scale: uint8(c.new_qty.scale)},
		NewLimitPx:    priceUpdateFromC(c.new_limit_px),
		NewStopPx:     priceUpdateFromC(c.new_stop_px),
		NewExpireAt:   uint64UpdateFromC(c.new_expire_at),
		NewDisplayQty: qtyUpdateFromC(c.new_display_qty),
		NewMinQty:     qtyUpdateFromC(c.new_min_qty),
		NewPriceSpec:  priceSpecUpdateFromC(c.new_price_spec),
	}
}

func decodeOutputPayload(out *Output, p *[104]byte, arena string) {
	switch out.Kind {
	case OutputKindEffect:
		switch out.SubKind {
		case EffectEmitExecReport:
			qtyScale := p[80]
			pxScale := p[81]
			out.LastQty = Qty{Mantissa: payloadI64(p, 0), Scale: qtyScale}
			out.LastPx = Price{Mantissa: payloadI64(p, 8), Scale: pxScale}
			out.CumQty = Qty{Mantissa: payloadI64(p, 16), Scale: qtyScale}
			out.LeavesQty = Qty{Mantissa: payloadI64(p, 24), Scale: qtyScale}
			if p[83] != 0 {
				out.AvgPx = &Price{Mantissa: payloadI64(p, 32), Scale: p[82]}
			}
			out.ExecID = payloadSpanStr(p, 40, arena)
			out.ExecRefID = payloadSpanStr(p, 48, arena)
			out.ClOrdID = payloadSpanStr(p, 56, arena)
			out.OrigClOrdID = payloadSpanStr(p, 64, arena)
			out.VenueOrderID = payloadSpanStr(p, 72, arena)
			if p[85] != 0 {
				out.HasRestatementReason = true
				out.RestatementReason = ExecRestatementReason(p[84])
			}
			out.rawEventTerms = payloadSpanStr(p, 88, arena)
			if ot, tif, ok := eventTermsOrdTypeAndTIF(out.rawEventTerms); ok {
				out.OrdType = ot
				out.TIF = tif
			}
		case EffectEmitCancelReject:
			out.ClOrdID = payloadSpanStr(p, 0, arena)
			out.OrigClOrdID = payloadSpanStr(p, 8, arena)
			out.VenueOrderID = payloadSpanStr(p, 16, arena)
			out.ResponseTo = CxlRejResponseTo(p[24])
			out.CxlRejReason = CxlRejReason(p[25])
		case EffectScheduleTimer:
			out.DeadlineRev = payloadU64(p, 0)
			out.ExpireAt = payloadU64(p, 8)
			out.HasExpireAt = true
		case EffectCancelTimer:
			out.DeadlineRev = payloadU64(p, 0)
		case EffectSendNewOrder:
			out.Side = Side(p[48])
			out.OrdType = OrdType(p[49])
			out.TIF = TimeInForce(p[50])
			pxScale := p[51]
			qtyScale := p[52]
			out.NewQty = Qty{Mantissa: payloadI64(p, 0), Scale: qtyScale}
			if p[53] != 0 {
				out.NewLimitPx = &Price{Mantissa: payloadI64(p, 8), Scale: pxScale}
			}
			if p[54] != 0 {
				out.NewStopPx = &Price{Mantissa: payloadI64(p, 16), Scale: pxScale}
			}
			if p[55] != 0 {
				out.HasExpireAt = true
				out.ExpireAt = payloadU64(p, 24)
			}
			out.ClOrdID = payloadSpanStr(p, 32, arena)
			out.InstrumentID = payloadSpanStr(p, 40, arena)
			out.rawEventTerms = payloadSpanStr(p, 56, arena)
		case EffectSendCancelRequest:
			out.ClOrdID = payloadSpanStr(p, 0, arena)
			out.OrigClOrdID = payloadSpanStr(p, 8, arena)
			out.VenueOrderID = payloadSpanStr(p, 16, arena)
		case EffectSendReplaceRequest:
			pxScale := p[56]
			qtyScale := p[57]
			out.NewQty = Qty{Mantissa: payloadI64(p, 0), Scale: qtyScale}
			if p[58] != 0 {
				out.NewLimitPx = &Price{Mantissa: payloadI64(p, 8), Scale: pxScale}
			}
			if p[59] != 0 {
				out.NewStopPx = &Price{Mantissa: payloadI64(p, 16), Scale: pxScale}
			}
			if p[60] != 0 {
				out.HasExpireAt = true
				out.ExpireAt = payloadU64(p, 24)
			}
			out.ClOrdID = payloadSpanStr(p, 32, arena)
			out.OrigClOrdID = payloadSpanStr(p, 40, arena)
			out.VenueOrderID = payloadSpanStr(p, 48, arena)
			out.ReplaceTerms = decodeReplaceTermsBytes(payloadSpanStr(p, 64, arena))
		}
	case OutputKindNotification:
		switch out.SubKind {
		case NotifyRequestStaged:
			out.ClOrdID = payloadSpanStr(p, 0, arena)
			out.ReqKind = RequestKind(p[8])
		case NotifyExpiryDue:
			out.DeadlineRev = payloadU64(p, 0)
		case NotifyOrderAcked:
			out.VenueOrderID = payloadSpanStr(p, 0, arena)
		case NotifyExecutionApplied:
			out.LastQty = Qty{Mantissa: payloadI64(p, 0), Scale: p[24]}
			out.LastPx = Price{Mantissa: payloadI64(p, 8), Scale: p[25]}
			out.ExecID = payloadSpanStr(p, 16, arena)
		case NotifyExecutionBusted:
			out.ExecID = payloadSpanStr(p, 0, arena)
			out.ExecRefID = payloadSpanStr(p, 8, arena)
		case NotifyExecutionCorrected:
			out.NewQty = Qty{Mantissa: payloadI64(p, 0), Scale: p[32]}
			out.LastPx = Price{Mantissa: payloadI64(p, 8), Scale: p[33]}
			out.ExecID = payloadSpanStr(p, 16, arena)
			out.ExecRefID = payloadSpanStr(p, 24, arena)
		case NotifyLevelAdjusted:
			out.DeltaQty = payloadI64(p, 0)
			out.QtyScale = p[16]
			if p[18] != 0 {
				out.AvgPx = &Price{Mantissa: payloadI64(p, 8), Scale: p[17]}
			}
		case NotifyTermsConverged:
			out.NewQty = Qty{Mantissa: payloadI64(p, 0), Scale: p[32]}
			if p[34] != 0 {
				out.NewLimitPx = &Price{Mantissa: payloadI64(p, 8), Scale: p[33]}
			}
			if p[35] != 0 {
				out.NewStopPx = &Price{Mantissa: payloadI64(p, 16), Scale: p[33]}
			}
			if p[36] != 0 {
				out.HasExpireAt = true
				out.ExpireAt = payloadU64(p, 24)
			}
		case NotifyOrderClosed:
			out.Closure = ClosureState(p[0])
			out.ClosureSource = p[1]
		}
	case OutputKindAnomaly:
		switch out.SubKind {
		case AnomalyOverfill, AnomalyAllOrNonePartialClosure:
			out.CumQty = Qty{Mantissa: payloadI64(p, 0), Scale: p[16]}
			out.OrderQty = Qty{Mantissa: payloadI64(p, 8), Scale: p[17]}
		case AnomalyGap:
			out.MissingQty = Qty{Mantissa: payloadI64(p, 0), Scale: p[8]}
		case AnomalyUnsupportedStatus:
			out.FixByte = p[0]
		case AnomalyLateFillAfterClose:
			out.ExecID = payloadSpanStr(p, 0, arena)
		case AnomalyAliasCollision:
			out.AliasCollision = &AliasCollisionInfo{
				CollidingOrderKey: payloadU64(p, 0),
				CollidingID:       payloadSpanStr(p, 8, arena),
			}
		case AnomalyUnknownExecInst:
			out.UnknownExecInst = payloadU32(p, 0)
		}
	}
}

func outcomeFromC(
	o C.ordstate_outcome_t,
	outBuf *[C.ORDSTATE_MAX_OUTPUTS_PER_CALL]C.ordstate_output_t,
	arenaBuf *[C.ORDSTATE_MAX_ARENA_BYTES_PER_CALL]C.uint8_t,
) ApplyOutcome {
	n := uint32(o.outputs_written)
	if n > C.ORDSTATE_MAX_OUTPUTS_PER_CALL {
		n = C.ORDSTATE_MAX_OUTPUTS_PER_CALL
	}
	var arenaStr string
	if arenaBuf != nil && o.arena_written > 0 {
		aw := uint32(o.arena_written)
		if aw > C.ORDSTATE_MAX_ARENA_BYTES_PER_CALL {
			aw = C.ORDSTATE_MAX_ARENA_BYTES_PER_CALL
		}
		arenaStr = string(unsafe.Slice((*byte)(unsafe.Pointer(&arenaBuf[0])), aw))
	}
	var outputs []Output
	if n > 0 && outBuf != nil {
		outputs = make([]Output, n)
		for i := uint32(0); i < n; i++ {
			rec := &outBuf[i]
			out := &outputs[i]
			out.Kind = uint8(rec.kind)
			out.SubKind = uint8(rec.sub_kind)
			out.OrdStatus = OrdStatus(rec.ord_status)
			out.ExecType = uint8(rec.exec_type)
			out.OrderKey = uint64(rec.order_key)
			out.VenueCode = int32(rec.venue_code)
			out.ReasonCode = uint8(rec.reason_code)
			payload := (*[104]byte)(unsafe.Pointer(&rec.payload[0]))
			decodeOutputPayload(out, payload, arenaStr)
		}
	}
	return ApplyOutcome{
		Kind:           uint8(o.kind),
		Reason:         uint8(o.reason),
		OutputsWritten: n,
		OrderKey:       uint64(o.order_key),
		Outputs:        outputs,
	}
}

func rejectErrorFromOutputs(op string, outputs []Output) *RejectError {
	rej := &RejectError{Op: op}
	for _, out := range outputs {
		if out.Kind == OutputKindEffect && out.SubKind == 0 && out.OrdStatus == OrdStatusRejected {
			rej.ReasonCode = out.ReasonCode
			rej.VenueCode = out.VenueCode
			break
		}
	}
	return rej
}

// OrderView is a read-only snapshot of an order's state.
type OrderView struct {
	OrderKey             uint64
	OrdStatus            OrdStatus
	Ack                  AckState
	Closure              ClosureState
	ClosureSource        uint8
	Side                 Side
	OrdType              OrdType
	TIF                  TimeInForce
	IsTriggered          bool
	NeedsReconciliation  bool
	HistoryIncomplete    bool
	HasPendingCancel     bool
	HasPendingReplace    bool
	TermPriceScale       uint8
	TermQtyScale         uint8
	AcceptedPriceScale   uint8
	AcceptedQtyScale     uint8
	AcctPriceScale       uint8
	AcctQtyScale         uint8
	HasExpireAt          bool
	OrderQty             Qty
	LimitPx              *Price
	StopPx               *Price
	DisplayQty           *Qty
	MinQty               *Qty
	PriceSpec            PriceSpec
	CumExecuted          Qty
	CumAccounted         Qty
	CumReported          Qty
	LeavesQty            Qty
	AvgPx                *Price
	ExpireAt             uint64
	DeadlineRev          uint64
	LedgerRemainingShare uint32
	SeenReportsRemaining uint32
	ExecInst             uint32
	LastRestateRev       uint64
	UserData             uint64
}

func viewFromC(v C.ordstate_order_view_t) OrderView {
	ov := OrderView{
		OrderKey:             uint64(v.order_key),
		OrdStatus:            OrdStatus(v.ord_status),
		Ack:                  AckState(v.ack),
		Closure:              ClosureState(v.closure),
		ClosureSource:        uint8(v.closure_source),
		Side:                 Side(v.side),
		OrdType:              OrdType(v.ord_type),
		TIF:                  TimeInForce(v.tif),
		IsTriggered:          v.is_triggered != 0,
		NeedsReconciliation:  v.needs_reconciliation != 0,
		HistoryIncomplete:    v.history_incomplete != 0,
		HasPendingCancel:     v.has_pending_cancel != 0,
		HasPendingReplace:    v.has_pending_replace != 0,
		TermPriceScale:       uint8(v.term_price_scale),
		TermQtyScale:         uint8(v.term_qty_scale),
		AcceptedPriceScale:   uint8(v.accepted_price_scale),
		AcceptedQtyScale:     uint8(v.accepted_qty_scale),
		AcctPriceScale:       uint8(v.acct_price_scale),
		AcctQtyScale:         uint8(v.acct_qty_scale),
		OrderQty:             Qty{Mantissa: int64(v.order_qty.mantissa), Scale: uint8(v.order_qty.scale)},
		PriceSpec:            priceSpecFromC(v.price_spec),
		CumExecuted:          Qty{Mantissa: int64(v.cum_executed.mantissa), Scale: uint8(v.cum_executed.scale)},
		CumAccounted:         Qty{Mantissa: int64(v.cum_accounted.mantissa), Scale: uint8(v.cum_accounted.scale)},
		CumReported:          Qty{Mantissa: int64(v.cum_reported.mantissa), Scale: uint8(v.cum_reported.scale)},
		LeavesQty:            Qty{Mantissa: int64(v.leaves_qty.mantissa), Scale: uint8(v.leaves_qty.scale)},
		ExpireAt:             uint64(v.expire_at),
		HasExpireAt:          v.has_expire_at != 0,
		DeadlineRev:          uint64(v.deadline_rev),
		LedgerRemainingShare: uint32(v.ledger_remaining_share),
		SeenReportsRemaining: uint32(v.seen_reports_remaining),
		ExecInst:             uint32(v.exec_inst),
		LastRestateRev:       uint64(v.last_restate_rev),
		UserData:             uint64(v.user_data),
	}
	if v.limit_px.is_some != 0 {
		ov.LimitPx = &Price{Mantissa: int64(v.limit_px.mantissa), Scale: uint8(v.limit_px.scale)}
	}
	if v.stop_px.is_some != 0 {
		ov.StopPx = &Price{Mantissa: int64(v.stop_px.mantissa), Scale: uint8(v.stop_px.scale)}
	}
	if v.display_qty.is_some != 0 {
		ov.DisplayQty = &Qty{Mantissa: int64(v.display_qty.mantissa), Scale: uint8(v.display_qty.scale)}
	}
	if v.min_qty.is_some != 0 {
		ov.MinQty = &Qty{Mantissa: int64(v.min_qty.mantissa), Scale: uint8(v.min_qty.scale)}
	}
	if v.avg_px.is_some != 0 {
		ov.AvgPx = &Price{Mantissa: int64(v.avg_px.mantissa), Scale: uint8(v.avg_px.scale)}
	}
	return ov
}

func noopFree() {}

func cBytes(s string) (C.ordstate_bytes_t, func()) {
	if len(s) == 0 {
		return C.ordstate_bytes_t{}, noopFree
	}
	cs := C.CBytes([]byte(s))
	return C.ordstate_bytes_t{
		ptr: (*C.uint8_t)(cs),
		len: C.uintptr_t(len(s)),
	}, func() { C.free(cs) }
}

// VenueNewOrder describes a ClientNewOrder input for VenueRegistry.
type VenueNewOrder struct {
	ClOrdID        string
	ReportExecID   string
	InstrumentID   string
	Side           Side
	OrdType        OrdType
	TIF            TimeInForce
	ExecInst       uint32
	TermPriceScale uint8
	TermQtyScale   uint8
	Qty            Qty
	LimitPx        *Price
	StopPx         *Price
	DisplayQty     *Qty
	MinQty         *Qty
	PriceSpec      PriceSpec
	ExpireAt       uint64
	HasExpireAt    bool
	UserData       uint64
	TS             uint64
}

// scratch holds reusable CGo call buffers so hot-path transitions avoid per-call
// heap allocations for output arrays, byte arenas, request structs, and <= 64-byte external IDs.
// idMem is a single 256-byte C-heap allocation (4 x 64-byte slots) freed in Close(),
// keeping embedded ordstate_bytes_t pointers C-allocated per cgo pointer-passing rules.
type scratch struct {
	outBuf             [C.ORDSTATE_MAX_OUTPUTS_PER_CALL]C.ordstate_output_t
	arena              [C.ORDSTATE_MAX_ARENA_BYTES_PER_CALL]C.uint8_t
	idMem              unsafe.Pointer
	outcome            C.ordstate_outcome_t
	diag               C.ordstate_diag_t
	purgeReq           C.ordstate_purge_t
	venueNew           C.ordstate_venue_client_new_t
	venueAccept        C.ordstate_venue_accept_new_t
	venueFill          C.ordstate_venue_fill_t
	clientNew          C.ordstate_client_send_new_t
	clientAck          C.ordstate_client_ack_new_t
	clientExec         C.ordstate_client_exec_t
	clientCanceled     C.ordstate_client_canceled_t
	clientReplaced     C.ordstate_client_replaced_t
	clientTradeCancel  C.ordstate_client_trade_cancel_t
	clientTradeCorrect C.ordstate_client_trade_correct_t
	clientSnapshot     C.ordstate_client_snapshot_t
}

func (sc *scratch) init() {
	sc.idMem = C.malloc(4 * 64)
}

func (sc *scratch) free() {
	if sc.idMem != nil {
		C.free(sc.idMem)
		sc.idMem = nil
	}
}

func (sc *scratch) cBytesSlot(slot int, s string) (C.ordstate_bytes_t, func()) {
	n := len(s)
	if n == 0 {
		return C.ordstate_bytes_t{}, noopFree
	}
	if n <= 64 && sc.idMem != nil {
		base := unsafe.Add(sc.idMem, slot*64)
		dst := unsafe.Slice((*byte)(base), n)
		copy(dst, s)
		return C.ordstate_bytes_t{
			ptr: (*C.uint8_t)(base),
			len: C.uintptr_t(n),
		}, noopFree
	}
	return cBytes(s)
}

// VenueRegistry wraps an authoritative libordstate venue handle.
// Call Close when finished to release native memory.
// Not safe for concurrent use without external synchronization.
type VenueRegistry struct {
	handle *C.ordstate_venue_t
	sc     scratch
}

// NewVenueRegistry creates a new VenueRegistry after verifying C ABI 1.x compatibility.
func NewVenueRegistry(cfg Config) (*VenueRegistry, error) {
	if err := checkABIVersion(); err != nil {
		return nil, err
	}
	ccfg := cfg.toC()
	var diag C.ordstate_diag_t
	diag.struct_size = C.uint32_t(unsafe.Sizeof(diag))
	var handle *C.ordstate_venue_t
	if err := checkStatus("ordstate_venue_create", C.ordstate_venue_create(&ccfg, &handle, &diag)); err != nil {
		return nil, err
	}
	reg := &VenueRegistry{handle: handle}
	reg.sc.init()
	return reg, nil
}

// Close frees the underlying native handle. Calling Close more than once is a no-op.
func (r *VenueRegistry) Close() error {
	if r.handle != nil {
		C.ordstate_venue_free(r.handle)
		r.handle = nil
	}
	r.sc.free()
	return nil
}

// ConfigDigest returns the canonical 32-byte SHA-256 config digest.
func (r *VenueRegistry) ConfigDigest() ([32]byte, error) {
	var out [32]byte
	if r.handle == nil {
		return out, ErrClosed
	}
	var cdig [32]C.uint8_t
	var diag C.ordstate_diag_t
	diag.struct_size = C.uint32_t(unsafe.Sizeof(diag))
	if err := checkStatus("ordstate_venue_config_digest", C.ordstate_venue_config_digest(r.handle, &cdig, &diag)); err != nil {
		return out, err
	}
	for i := 0; i < 32; i++ {
		out[i] = byte(cdig[i])
	}
	return out, nil
}

// LastRecord returns a copy of the canonical binary replay record cached by the last non-error apply.
func (r *VenueRegistry) LastRecord() ([]byte, error) {
	if r.handle == nil {
		return nil, ErrClosed
	}
	var buf [2048]C.uint8_t
	var written C.uintptr_t
	var diag C.ordstate_diag_t
	diag.struct_size = C.uint32_t(unsafe.Sizeof(diag))
	if err := checkStatus("ordstate_venue_last_record", C.ordstate_venue_last_record(r.handle, &buf[0], C.uintptr_t(len(buf)), &written, &diag)); err != nil {
		return nil, err
	}
	out := make([]byte, int(written))
	for i := 0; i < int(written); i++ {
		out[i] = byte(buf[i])
	}
	return out, nil
}

// ReplayRecord replays a canonical binary venue record while suppressing side effects.
func (r *VenueRegistry) ReplayRecord(record []byte) (ApplyOutcome, error) {
	if r.handle == nil {
		return ApplyOutcome{}, ErrClosed
	}
	if len(record) == 0 {
		return ApplyOutcome{}, &StatusError{Op: "ordstate_venue_replay_record", Status: uint32(C.ORDSTATE_STATUS_VALIDATION_FAILED)}
	}
	cs := C.CBytes(record)
	defer C.free(cs)

	var outBuf [C.ORDSTATE_MAX_OUTPUTS_PER_CALL]C.ordstate_output_t
	var arena [C.ORDSTATE_MAX_ARENA_BYTES_PER_CALL]C.uint8_t
	var outcome C.ordstate_outcome_t
	outcome.struct_size = C.uint32_t(unsafe.Sizeof(outcome))
	var diag C.ordstate_diag_t
	diag.struct_size = C.uint32_t(unsafe.Sizeof(diag))

	st := C.ordstate_venue_replay_record(
		r.handle,
		(*C.uint8_t)(cs),
		C.uintptr_t(len(record)),
		&outBuf[0],
		C.uintptr_t(len(outBuf)),
		C.uintptr_t(unsafe.Sizeof(outBuf[0])),
		&arena[0],
		C.uintptr_t(len(arena)),
		&outcome,
		&diag,
	)
	if err := checkStatus("ordstate_venue_replay_record", st); err != nil {
		return ApplyOutcome{}, err
	}
	return outcomeFromC(outcome, &outBuf, &arena), nil
}

// GetOrder returns a read-only view of the live order identified by orderKey.
func (r *VenueRegistry) GetOrder(orderKey uint64) (OrderView, error) {
	if r.handle == nil {
		return OrderView{}, ErrClosed
	}
	var view C.ordstate_order_view_t
	view.struct_size = C.uint32_t(unsafe.Sizeof(view))
	var diag C.ordstate_diag_t
	diag.struct_size = C.uint32_t(unsafe.Sizeof(diag))
	if err := checkStatus("ordstate_venue_get_order", C.ordstate_venue_get_order(r.handle, C.uint64_t(orderKey), &view, &diag)); err != nil {
		return OrderView{}, err
	}
	return viewFromC(view), nil
}

// ClientNewOrder submits a new client order to the venue registry.
func (r *VenueRegistry) ClientNewOrder(req VenueNewOrder) (ApplyOutcome, error) {
	if r.handle == nil {
		return ApplyOutcome{}, ErrClosed
	}
	cl, freeCl := r.sc.cBytesSlot(0, req.ClOrdID)
	defer freeCl()
	rep, freeRep := r.sc.cBytesSlot(1, req.ReportExecID)
	defer freeRep()
	inst, freeInst := r.sc.cBytesSlot(2, req.InstrumentID)
	defer freeInst()

	r.sc.venueNew = C.ordstate_venue_client_new_t{}
	creq := &r.sc.venueNew
	creq.struct_size = C.uint32_t(unsafe.Sizeof(*creq))
	creq.cl_ord_id = cl
	creq.report_exec_id = rep
	creq.instrument_id = inst
	creq.side = C.uint8_t(req.Side)
	creq.ord_type = C.uint8_t(req.OrdType)
	creq.tif = C.uint8_t(req.TIF)
	creq.exec_inst = C.uint32_t(req.ExecInst)
	creq.term_price_scale = C.uint8_t(req.TermPriceScale)
	creq.term_qty_scale = C.uint8_t(req.TermQtyScale)
	creq.qty.mantissa = C.int64_t(req.Qty.Mantissa)
	creq.qty.scale = C.uint8_t(req.Qty.Scale)
	if req.LimitPx != nil {
		creq.limit_px.mantissa = C.int64_t(req.LimitPx.Mantissa)
		creq.limit_px.scale = C.uint8_t(req.LimitPx.Scale)
		creq.limit_px.is_some = 1
	}
	if req.StopPx != nil {
		creq.stop_px.mantissa = C.int64_t(req.StopPx.Mantissa)
		creq.stop_px.scale = C.uint8_t(req.StopPx.Scale)
		creq.stop_px.is_some = 1
	}
	if req.DisplayQty != nil {
		creq.display_qty.mantissa = C.int64_t(req.DisplayQty.Mantissa)
		creq.display_qty.scale = C.uint8_t(req.DisplayQty.Scale)
		creq.display_qty.is_some = 1
	}
	if req.MinQty != nil {
		creq.min_qty.mantissa = C.int64_t(req.MinQty.Mantissa)
		creq.min_qty.scale = C.uint8_t(req.MinQty.Scale)
		creq.min_qty.is_some = 1
	}
	creq.price_spec = req.PriceSpec.toC()
	if req.HasExpireAt || req.ExpireAt != 0 {
		creq.has_expire_at = 1
		creq.expire_at = C.uint64_t(req.ExpireAt)
	}
	creq.user_data = C.uint64_t(req.UserData)
	creq.ts = C.uint64_t(req.TS)

	r.sc.outcome.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.outcome))
	r.sc.diag.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.diag))

	st := C.ordstate_venue_on_client_new(
		r.handle, creq, &r.sc.outBuf[0], C.uintptr_t(len(r.sc.outBuf)),
		C.uintptr_t(unsafe.Sizeof(r.sc.outBuf[0])), &r.sc.arena[0], C.uintptr_t(len(r.sc.arena)),
		&r.sc.outcome, &r.sc.diag,
	)
	if err := checkStatus("ordstate_venue_on_client_new", st); err != nil {
		return ApplyOutcome{}, err
	}
	out := outcomeFromC(r.sc.outcome, &r.sc.outBuf, &r.sc.arena)
	if out.Kind == OutcomeApplied && out.OrderKey == 0 {
		return out, rejectErrorFromOutputs("ordstate_venue_on_client_new", out.Outputs)
	}
	return out, nil
}

// EngineAcceptNew acknowledges a staged new order.
func (r *VenueRegistry) EngineAcceptNew(orderKey uint64, execID, venueOrderID string, ts uint64) (ApplyOutcome, error) {
	if r.handle == nil {
		return ApplyOutcome{}, ErrClosed
	}
	eid, freeEid := r.sc.cBytesSlot(0, execID)
	defer freeEid()
	vid, freeVid := r.sc.cBytesSlot(1, venueOrderID)
	defer freeVid()

	r.sc.venueAccept = C.ordstate_venue_accept_new_t{}
	creq := &r.sc.venueAccept
	creq.struct_size = C.uint32_t(unsafe.Sizeof(*creq))
	creq.key = C.uint64_t(orderKey)
	creq.exec_id = eid
	creq.venue_order_id = vid
	creq.ts = C.uint64_t(ts)

	r.sc.outcome.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.outcome))
	r.sc.diag.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.diag))

	st := C.ordstate_venue_on_engine_accept_new(
		r.handle, creq, &r.sc.outBuf[0], C.uintptr_t(len(r.sc.outBuf)),
		C.uintptr_t(unsafe.Sizeof(r.sc.outBuf[0])), &r.sc.arena[0], C.uintptr_t(len(r.sc.arena)),
		&r.sc.outcome, &r.sc.diag,
	)
	if err := checkStatus("ordstate_venue_on_engine_accept_new", st); err != nil {
		return ApplyOutcome{}, err
	}
	return outcomeFromC(r.sc.outcome, &r.sc.outBuf, &r.sc.arena), nil
}

// EngineFill records an authoritative execution fill print.
func (r *VenueRegistry) EngineFill(orderKey uint64, execID string, lastQty Qty, lastPx Price, ts uint64) (ApplyOutcome, error) {
	if r.handle == nil {
		return ApplyOutcome{}, ErrClosed
	}
	eid, freeEid := r.sc.cBytesSlot(0, execID)
	defer freeEid()

	r.sc.venueFill = C.ordstate_venue_fill_t{}
	creq := &r.sc.venueFill
	creq.struct_size = C.uint32_t(unsafe.Sizeof(*creq))
	creq.key = C.uint64_t(orderKey)
	creq.exec_id = eid
	creq.last_qty.mantissa = C.int64_t(lastQty.Mantissa)
	creq.last_qty.scale = C.uint8_t(lastQty.Scale)
	creq.last_px.mantissa = C.int64_t(lastPx.Mantissa)
	creq.last_px.scale = C.uint8_t(lastPx.Scale)
	creq.ts = C.uint64_t(ts)

	r.sc.outcome.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.outcome))
	r.sc.diag.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.diag))

	st := C.ordstate_venue_on_engine_fill(
		r.handle, creq, &r.sc.outBuf[0], C.uintptr_t(len(r.sc.outBuf)),
		C.uintptr_t(unsafe.Sizeof(r.sc.outBuf[0])), &r.sc.arena[0], C.uintptr_t(len(r.sc.arena)),
		&r.sc.outcome, &r.sc.diag,
	)
	if err := checkStatus("ordstate_venue_on_engine_fill", st); err != nil {
		return ApplyOutcome{}, err
	}
	return outcomeFromC(r.sc.outcome, &r.sc.outBuf, &r.sc.arena), nil
}

// ClientCancelRequest stages a client cancel request.
func (r *VenueRegistry) ClientCancelRequest(clOrdID, origClOrdID, reportExecID string, ts uint64) (ApplyOutcome, error) {
	if r.handle == nil {
		return ApplyOutcome{}, ErrClosed
	}
	cl, freeCl := r.sc.cBytesSlot(0, clOrdID)
	defer freeCl()
	orig, freeOrig := r.sc.cBytesSlot(1, origClOrdID)
	defer freeOrig()
	rep, freeRep := r.sc.cBytesSlot(2, reportExecID)
	defer freeRep()

	var creq C.ordstate_venue_client_cancel_t
	creq.struct_size = C.uint32_t(unsafe.Sizeof(creq))
	creq.cl_ord_id = cl
	creq.orig_cl_ord_id = orig
	creq.report_exec_id = rep
	creq.ts = C.uint64_t(ts)

	r.sc.outcome.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.outcome))
	r.sc.diag.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.diag))

	st := C.ordstate_venue_on_client_cancel(
		r.handle, &creq, &r.sc.outBuf[0], C.uintptr_t(len(r.sc.outBuf)),
		C.uintptr_t(unsafe.Sizeof(r.sc.outBuf[0])), &r.sc.arena[0], C.uintptr_t(len(r.sc.arena)),
		&r.sc.outcome, &r.sc.diag,
	)
	if err := checkStatus("ordstate_venue_on_client_cancel", st); err != nil {
		return ApplyOutcome{}, err
	}
	return outcomeFromC(r.sc.outcome, &r.sc.outBuf, &r.sc.arena), nil
}

// EngineAcceptCancel accepts a pending cancel (or unsolicited cancel when reqClOrdID == "").
func (r *VenueRegistry) EngineAcceptCancel(orderKey uint64, execID, reqClOrdID string, ts uint64) (ApplyOutcome, error) {
	if r.handle == nil {
		return ApplyOutcome{}, ErrClosed
	}
	eid, freeEid := r.sc.cBytesSlot(0, execID)
	defer freeEid()
	req, freeReq := r.sc.cBytesSlot(1, reqClOrdID)
	defer freeReq()

	var creq C.ordstate_venue_accept_cancel_t
	creq.struct_size = C.uint32_t(unsafe.Sizeof(creq))
	creq.key = C.uint64_t(orderKey)
	creq.exec_id = eid
	creq.req_cl_ord_id = req
	creq.ts = C.uint64_t(ts)

	r.sc.outcome.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.outcome))
	r.sc.diag.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.diag))

	st := C.ordstate_venue_on_engine_accept_cancel(
		r.handle, &creq, &r.sc.outBuf[0], C.uintptr_t(len(r.sc.outBuf)),
		C.uintptr_t(unsafe.Sizeof(r.sc.outBuf[0])), &r.sc.arena[0], C.uintptr_t(len(r.sc.arena)),
		&r.sc.outcome, &r.sc.diag,
	)
	if err := checkStatus("ordstate_venue_on_engine_accept_cancel", st); err != nil {
		return ApplyOutcome{}, err
	}
	return outcomeFromC(r.sc.outcome, &r.sc.outBuf, &r.sc.arena), nil
}

// PurgeOrder purges a terminal order and releases its slot and history.
func (r *VenueRegistry) PurgeOrder(orderKey, ts uint64) (ApplyOutcome, error) {
	if r.handle == nil {
		return ApplyOutcome{}, ErrClosed
	}
	r.sc.purgeReq = C.ordstate_purge_t{}
	creq := &r.sc.purgeReq
	creq.struct_size = C.uint32_t(unsafe.Sizeof(*creq))
	creq.key = C.uint64_t(orderKey)
	creq.confirm_discard_history = 1
	creq.ts = C.uint64_t(ts)

	r.sc.outcome.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.outcome))
	r.sc.diag.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.diag))

	st := C.ordstate_venue_purge(
		r.handle, creq, &r.sc.outBuf[0], C.uintptr_t(len(r.sc.outBuf)),
		C.uintptr_t(unsafe.Sizeof(r.sc.outBuf[0])), &r.sc.arena[0], C.uintptr_t(len(r.sc.arena)),
		&r.sc.outcome, &r.sc.diag,
	)
	if err := checkStatus("ordstate_venue_purge", st); err != nil {
		return ApplyOutcome{}, err
	}
	return outcomeFromC(r.sc.outcome, &r.sc.outBuf, &r.sc.arena), nil
}

// ClientNewOrder describes a SendNew input for ClientRegistry.
type ClientNewOrder struct {
	ClOrdID        string
	InstrumentID   string
	Side           Side
	OrdType        OrdType
	TIF            TimeInForce
	ExecInst       uint32
	TermPriceScale uint8
	TermQtyScale   uint8
	Qty            Qty
	LimitPx        *Price
	StopPx         *Price
	DisplayQty     *Qty
	MinQty         *Qty
	PriceSpec      PriceSpec
	ExpireAt       uint64
	HasExpireAt    bool
	UserData       uint64
	TS             uint64
}

// ClientRegistry wraps a convergent libordstate client handle.
// Call Close when finished to release native memory.
// Not safe for concurrent use without external synchronization.
type ClientRegistry struct {
	handle *C.ordstate_client_t
	sc     scratch
}

// NewClientRegistry creates a new ClientRegistry after verifying C ABI 1.x compatibility.
func NewClientRegistry(cfg Config) (*ClientRegistry, error) {
	if err := checkABIVersion(); err != nil {
		return nil, err
	}
	ccfg := cfg.toC()
	var diag C.ordstate_diag_t
	diag.struct_size = C.uint32_t(unsafe.Sizeof(diag))
	var handle *C.ordstate_client_t
	if err := checkStatus("ordstate_client_create", C.ordstate_client_create(&ccfg, &handle, &diag)); err != nil {
		return nil, err
	}
	reg := &ClientRegistry{handle: handle}
	reg.sc.init()
	return reg, nil
}

// Close frees the underlying native handle. Calling Close more than once is a no-op.
func (r *ClientRegistry) Close() error {
	if r.handle != nil {
		C.ordstate_client_free(r.handle)
		r.handle = nil
	}
	r.sc.free()
	return nil
}

// ConfigDigest returns the canonical 32-byte SHA-256 config digest.
func (r *ClientRegistry) ConfigDigest() ([32]byte, error) {
	var out [32]byte
	if r.handle == nil {
		return out, ErrClosed
	}
	var cdig [32]C.uint8_t
	var diag C.ordstate_diag_t
	diag.struct_size = C.uint32_t(unsafe.Sizeof(diag))
	if err := checkStatus("ordstate_client_config_digest", C.ordstate_client_config_digest(r.handle, &cdig, &diag)); err != nil {
		return out, err
	}
	for i := 0; i < 32; i++ {
		out[i] = byte(cdig[i])
	}
	return out, nil
}

// LastRecord returns a copy of the canonical binary replay record cached by the last non-error apply.
func (r *ClientRegistry) LastRecord() ([]byte, error) {
	if r.handle == nil {
		return nil, ErrClosed
	}
	var buf [2048]C.uint8_t
	var written C.uintptr_t
	var diag C.ordstate_diag_t
	diag.struct_size = C.uint32_t(unsafe.Sizeof(diag))
	if err := checkStatus("ordstate_client_last_record", C.ordstate_client_last_record(r.handle, &buf[0], C.uintptr_t(len(buf)), &written, &diag)); err != nil {
		return nil, err
	}
	out := make([]byte, int(written))
	for i := 0; i < int(written); i++ {
		out[i] = byte(buf[i])
	}
	return out, nil
}

// ReplayRecord replays a canonical binary client record while suppressing side effects.
func (r *ClientRegistry) ReplayRecord(record []byte) (ApplyOutcome, error) {
	if r.handle == nil {
		return ApplyOutcome{}, ErrClosed
	}
	if len(record) == 0 {
		return ApplyOutcome{}, &StatusError{Op: "ordstate_client_replay_record", Status: uint32(C.ORDSTATE_STATUS_VALIDATION_FAILED)}
	}
	cs := C.CBytes(record)
	defer C.free(cs)

	var outBuf [C.ORDSTATE_MAX_OUTPUTS_PER_CALL]C.ordstate_output_t
	var arena [C.ORDSTATE_MAX_ARENA_BYTES_PER_CALL]C.uint8_t
	var outcome C.ordstate_outcome_t
	outcome.struct_size = C.uint32_t(unsafe.Sizeof(outcome))
	var diag C.ordstate_diag_t
	diag.struct_size = C.uint32_t(unsafe.Sizeof(diag))

	st := C.ordstate_client_replay_record(
		r.handle,
		(*C.uint8_t)(cs),
		C.uintptr_t(len(record)),
		&outBuf[0],
		C.uintptr_t(len(outBuf)),
		C.uintptr_t(unsafe.Sizeof(outBuf[0])),
		&arena[0],
		C.uintptr_t(len(arena)),
		&outcome,
		&diag,
	)
	if err := checkStatus("ordstate_client_replay_record", st); err != nil {
		return ApplyOutcome{}, err
	}
	return outcomeFromC(outcome, &outBuf, &arena), nil
}

// GetOrder returns a read-only view of the live order identified by orderKey.
func (r *ClientRegistry) GetOrder(orderKey uint64) (OrderView, error) {
	if r.handle == nil {
		return OrderView{}, ErrClosed
	}
	var view C.ordstate_order_view_t
	view.struct_size = C.uint32_t(unsafe.Sizeof(view))
	var diag C.ordstate_diag_t
	diag.struct_size = C.uint32_t(unsafe.Sizeof(diag))
	if err := checkStatus("ordstate_client_get_order", C.ordstate_client_get_order(r.handle, C.uint64_t(orderKey), &view, &diag)); err != nil {
		return OrderView{}, err
	}
	return viewFromC(view), nil
}

// SendNew registers local intent to send a new order.
func (r *ClientRegistry) SendNew(req ClientNewOrder) (ApplyOutcome, error) {
	if r.handle == nil {
		return ApplyOutcome{}, ErrClosed
	}
	cl, freeCl := r.sc.cBytesSlot(0, req.ClOrdID)
	defer freeCl()
	inst, freeInst := r.sc.cBytesSlot(1, req.InstrumentID)
	defer freeInst()

	r.sc.clientNew = C.ordstate_client_send_new_t{}
	creq := &r.sc.clientNew
	creq.struct_size = C.uint32_t(unsafe.Sizeof(*creq))
	creq.cl_ord_id = cl
	creq.instrument_id = inst
	creq.side = C.uint8_t(req.Side)
	creq.ord_type = C.uint8_t(req.OrdType)
	creq.tif = C.uint8_t(req.TIF)
	creq.exec_inst = C.uint32_t(req.ExecInst)
	creq.term_price_scale = C.uint8_t(req.TermPriceScale)
	creq.term_qty_scale = C.uint8_t(req.TermQtyScale)
	creq.qty.mantissa = C.int64_t(req.Qty.Mantissa)
	creq.qty.scale = C.uint8_t(req.Qty.Scale)
	if req.LimitPx != nil {
		creq.limit_px.mantissa = C.int64_t(req.LimitPx.Mantissa)
		creq.limit_px.scale = C.uint8_t(req.LimitPx.Scale)
		creq.limit_px.is_some = 1
	}
	if req.StopPx != nil {
		creq.stop_px.mantissa = C.int64_t(req.StopPx.Mantissa)
		creq.stop_px.scale = C.uint8_t(req.StopPx.Scale)
		creq.stop_px.is_some = 1
	}
	if req.DisplayQty != nil {
		creq.display_qty.mantissa = C.int64_t(req.DisplayQty.Mantissa)
		creq.display_qty.scale = C.uint8_t(req.DisplayQty.Scale)
		creq.display_qty.is_some = 1
	}
	if req.MinQty != nil {
		creq.min_qty.mantissa = C.int64_t(req.MinQty.Mantissa)
		creq.min_qty.scale = C.uint8_t(req.MinQty.Scale)
		creq.min_qty.is_some = 1
	}
	creq.price_spec = req.PriceSpec.toC()
	if req.HasExpireAt || req.ExpireAt != 0 {
		creq.has_expire_at = 1
		creq.expire_at = C.uint64_t(req.ExpireAt)
	}
	creq.user_data = C.uint64_t(req.UserData)
	creq.ts = C.uint64_t(req.TS)

	r.sc.outcome.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.outcome))
	r.sc.diag.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.diag))

	st := C.ordstate_client_send_new(
		r.handle, creq, &r.sc.outBuf[0], C.uintptr_t(len(r.sc.outBuf)),
		C.uintptr_t(unsafe.Sizeof(r.sc.outBuf[0])), &r.sc.arena[0], C.uintptr_t(len(r.sc.arena)),
		&r.sc.outcome, &r.sc.diag,
	)
	if err := checkStatus("ordstate_client_send_new", st); err != nil {
		return ApplyOutcome{}, err
	}
	return outcomeFromC(r.sc.outcome, &r.sc.outBuf, &r.sc.arena), nil
}

// ObsBoundary is an optional monotonic venue observation watermark (epoch + sequence).
type ObsBoundary struct {
	Epoch uint64
	Seq   uint64
}

func optObsBoundaryToC(obs *ObsBoundary) C.ordstate_obs_boundary_t {
	var c C.ordstate_obs_boundary_t
	if obs != nil {
		c.epoch = C.uint64_t(obs.Epoch)
		c.seq = C.uint64_t(obs.Seq)
		c.is_some = 1
	}
	return c
}

func obsBoundaryFromC(c C.ordstate_obs_boundary_t) *ObsBoundary {
	if c.is_some == 0 {
		return nil
	}
	return &ObsBoundary{
		Epoch: uint64(c.epoch),
		Seq:   uint64(c.seq),
	}
}

func keyTarget(orderKey uint64) C.ordstate_order_ref_t {
	var t C.ordstate_order_ref_t
	t.struct_size = C.uint32_t(unsafe.Sizeof(t))
	t.kind = 0
	t.order_key = C.uint64_t(orderKey)
	return t
}

// OnAckNew applies an authoritative venue acknowledgement without an observation boundary.
func (r *ClientRegistry) OnAckNew(orderKey uint64, clOrdID, venueOrderID string, ts uint64) (ApplyOutcome, error) {
	return r.OnAckNewWithObs(orderKey, clOrdID, venueOrderID, nil, ts)
}

// OnAckNewWithObs applies an authoritative venue acknowledgement with an optional observation boundary.
func (r *ClientRegistry) OnAckNewWithObs(orderKey uint64, clOrdID, venueOrderID string, obs *ObsBoundary, ts uint64) (ApplyOutcome, error) {
	if r.handle == nil {
		return ApplyOutcome{}, ErrClosed
	}
	cl, freeCl := r.sc.cBytesSlot(0, clOrdID)
	defer freeCl()
	vid, freeVid := r.sc.cBytesSlot(1, venueOrderID)
	defer freeVid()

	r.sc.clientAck = C.ordstate_client_ack_new_t{}
	creq := &r.sc.clientAck
	creq.struct_size = C.uint32_t(unsafe.Sizeof(*creq))
	creq.target = keyTarget(orderKey)
	creq.cl_ord_id = cl
	creq.venue_order_id = vid
	creq.obs_boundary = optObsBoundaryToC(obs)
	creq.ts = C.uint64_t(ts)

	r.sc.outcome.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.outcome))
	r.sc.diag.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.diag))

	st := C.ordstate_client_on_ack_new(
		r.handle, creq, &r.sc.outBuf[0], C.uintptr_t(len(r.sc.outBuf)),
		C.uintptr_t(unsafe.Sizeof(r.sc.outBuf[0])), &r.sc.arena[0], C.uintptr_t(len(r.sc.arena)),
		&r.sc.outcome, &r.sc.diag,
	)
	if err := checkStatus("ordstate_client_on_ack_new", st); err != nil {
		return ApplyOutcome{}, err
	}
	return outcomeFromC(r.sc.outcome, &r.sc.outBuf, &r.sc.arena), nil
}

// OnExecution applies a counterparty fill report without an observation boundary.
func (r *ClientRegistry) OnExecution(orderKey uint64, execID string, lastQty Qty, lastPx Price, ts uint64) (ApplyOutcome, error) {
	return r.OnExecutionWithObs(orderKey, execID, lastQty, lastPx, nil, ts)
}

// OnExecutionWithObs applies a counterparty fill report with an optional observation boundary.
func (r *ClientRegistry) OnExecutionWithObs(orderKey uint64, execID string, lastQty Qty, lastPx Price, obs *ObsBoundary, ts uint64) (ApplyOutcome, error) {
	if r.handle == nil {
		return ApplyOutcome{}, ErrClosed
	}
	eid, freeEid := r.sc.cBytesSlot(0, execID)
	defer freeEid()

	r.sc.clientExec = C.ordstate_client_exec_t{}
	creq := &r.sc.clientExec
	creq.struct_size = C.uint32_t(unsafe.Sizeof(*creq))
	creq.target = keyTarget(orderKey)
	creq.exec_id = eid
	creq.last_qty.mantissa = C.int64_t(lastQty.Mantissa)
	creq.last_qty.scale = C.uint8_t(lastQty.Scale)
	creq.last_px.mantissa = C.int64_t(lastPx.Mantissa)
	creq.last_px.scale = C.uint8_t(lastPx.Scale)
	creq.obs_boundary = optObsBoundaryToC(obs)
	creq.ts = C.uint64_t(ts)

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

// SendCancel registers local intent to cancel an order.
func (r *ClientRegistry) SendCancel(reqClOrdID string, orderKey, ts uint64) (ApplyOutcome, error) {
	if r.handle == nil {
		return ApplyOutcome{}, ErrClosed
	}
	req, freeReq := r.sc.cBytesSlot(0, reqClOrdID)
	defer freeReq()

	var creq C.ordstate_client_send_cancel_t
	creq.struct_size = C.uint32_t(unsafe.Sizeof(creq))
	creq.req_cl_ord_id = req
	creq.target = keyTarget(orderKey)
	creq.ts = C.uint64_t(ts)

	r.sc.outcome.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.outcome))
	r.sc.diag.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.diag))

	st := C.ordstate_client_send_cancel(
		r.handle, &creq, &r.sc.outBuf[0], C.uintptr_t(len(r.sc.outBuf)),
		C.uintptr_t(unsafe.Sizeof(r.sc.outBuf[0])), &r.sc.arena[0], C.uintptr_t(len(r.sc.arena)),
		&r.sc.outcome, &r.sc.diag,
	)
	if err := checkStatus("ordstate_client_send_cancel", st); err != nil {
		return ApplyOutcome{}, err
	}
	return outcomeFromC(r.sc.outcome, &r.sc.outBuf, &r.sc.arena), nil
}

// OnCanceled applies a counterparty cancellation report without an observation boundary.
func (r *ClientRegistry) OnCanceled(orderKey uint64, clOrdID, venueOrderID string, ts uint64) (ApplyOutcome, error) {
	return r.OnCanceledWithObs(orderKey, clOrdID, venueOrderID, nil, ts)
}

// OnCanceledWithObs applies a counterparty cancellation report with an optional observation boundary.
func (r *ClientRegistry) OnCanceledWithObs(orderKey uint64, clOrdID, venueOrderID string, obs *ObsBoundary, ts uint64) (ApplyOutcome, error) {
	return r.OnCanceledReport(ClientCanceled{
		OrderKey:     orderKey,
		ClOrdID:      clOrdID,
		VenueOrderID: venueOrderID,
		ObsBoundary:  obs,
		TS:           ts,
	})
}

// PurgeOrder purges a terminal order and releases its slot and history.
func (r *ClientRegistry) PurgeOrder(orderKey, ts uint64) (ApplyOutcome, error) {
	if r.handle == nil {
		return ApplyOutcome{}, ErrClosed
	}
	r.sc.purgeReq = C.ordstate_purge_t{}
	creq := &r.sc.purgeReq
	creq.struct_size = C.uint32_t(unsafe.Sizeof(*creq))
	creq.key = C.uint64_t(orderKey)
	creq.confirm_discard_history = 1
	creq.ts = C.uint64_t(ts)

	r.sc.outcome.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.outcome))
	r.sc.diag.struct_size = C.uint32_t(unsafe.Sizeof(r.sc.diag))

	st := C.ordstate_client_purge(
		r.handle, creq, &r.sc.outBuf[0], C.uintptr_t(len(r.sc.outBuf)),
		C.uintptr_t(unsafe.Sizeof(r.sc.outBuf[0])), &r.sc.arena[0], C.uintptr_t(len(r.sc.arena)),
		&r.sc.outcome, &r.sc.diag,
	)
	if err := checkStatus("ordstate_client_purge", st); err != nil {
		return ApplyOutcome{}, err
	}
	return outcomeFromC(r.sc.outcome, &r.sc.outBuf, &r.sc.arena), nil
}
