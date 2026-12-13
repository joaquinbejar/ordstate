package ordstate

import (
	"encoding/json"
	"errors"
	"fmt"
	"reflect"
	"testing"
)

func TestABIVersion(t *testing.T) {
	major, minor := ABIVersion()
	if major != 1 || minor != 0 {
		t.Fatalf("expected ABI 1.0, got %d.%d", major, minor)
	}
	if caps := ABICapabilities(); caps != 0 {
		t.Fatalf("expected capabilities 0, got %d", caps)
	}
}

func TestVenueLifecycleReplayAndClose(t *testing.T) {
	cfg := DefaultConfig(16)
	reg, err := NewVenueRegistry(cfg)
	if err != nil {
		t.Fatalf("NewVenueRegistry: %v", err)
	}
	defer reg.Close()

	digest, err := reg.ConfigDigest()
	if err != nil {
		t.Fatalf("ConfigDigest: %v", err)
	}
	var zero [32]byte
	if digest == zero {
		t.Fatalf("expected non-zero config digest")
	}

	var records [][]byte
	record := func() {
		rec, err := reg.LastRecord()
		if err != nil {
			t.Fatalf("LastRecord: %v", err)
		}
		records = append(records, rec)
	}

	out, err := reg.ClientNewOrder(VenueNewOrder{
		ClOrdID:        "GO-V-1",
		ReportExecID:   "R-0",
		InstrumentID:   "AAPL",
		Side:           SideBuy,
		OrdType:        OrdTypeLimit,
		TIF:            TIFGtc,
		TermPriceScale: 2,
		TermQtyScale:   0,
		Qty:            Qty{Mantissa: 100, Scale: 0},
		LimitPx:        &Price{Mantissa: 10050, Scale: 2},
		TS:             1000,
	})
	if err != nil {
		t.Fatalf("ClientNewOrder: %v", err)
	}
	record()
	key := out.OrderKey

	if _, err := reg.EngineAcceptNew(key, "E-1", "VID-1", 2000); err != nil {
		t.Fatalf("EngineAcceptNew: %v", err)
	}
	record()

	// Two partial fills: (40*100.20 + 60*100.40)/100 = 100.32
	if _, err := reg.EngineFill(key, "F-1", Qty{Mantissa: 40, Scale: 0}, Price{Mantissa: 10020, Scale: 2}, 3000); err != nil {
		t.Fatalf("EngineFill 1: %v", err)
	}
	record()
	if _, err := reg.EngineFill(key, "F-2", Qty{Mantissa: 60, Scale: 0}, Price{Mantissa: 10040, Scale: 2}, 4000); err != nil {
		t.Fatalf("EngineFill 2: %v", err)
	}
	record()

	view, err := reg.GetOrder(key)
	if err != nil {
		t.Fatalf("GetOrder: %v", err)
	}
	if view.OrdStatus != OrdStatusFilled {
		t.Fatalf("expected Filled, got %d", view.OrdStatus)
	}
	if view.CumExecuted.Mantissa != 100 || view.LeavesQty.Mantissa != 0 {
		t.Fatalf("unexpected cum=%d leaves=%d", view.CumExecuted.Mantissa, view.LeavesQty.Mantissa)
	}
	if view.AvgPx == nil || view.AvgPx.Mantissa != 10032 || view.AvgPx.Scale != 2 {
		t.Fatalf("expected avg_px=100.32, got %+v", view.AvgPx)
	}

	// Deterministic replay into a fresh registry
	replay, err := NewVenueRegistry(cfg)
	if err != nil {
		t.Fatalf("NewVenueRegistry (replay): %v", err)
	}
	defer replay.Close()
	for i, rec := range records {
		if _, err := replay.ReplayRecord(rec); err != nil {
			t.Fatalf("ReplayRecord[%d]: %v", i, err)
		}
	}
	rview, err := replay.GetOrder(key)
	if err != nil {
		t.Fatalf("replay GetOrder: %v", err)
	}
	if rview.OrdStatus != OrdStatusFilled || rview.AvgPx == nil || rview.AvgPx.Mantissa != 10032 {
		t.Fatalf("replay mismatch: %+v", rview)
	}

	if _, err := reg.PurgeOrder(key, 5000); err != nil {
		t.Fatalf("PurgeOrder: %v", err)
	}

	// Close idempotency + ErrClosed guard
	if err := reg.Close(); err != nil {
		t.Fatalf("Close 1: %v", err)
	}
	if err := reg.Close(); err != nil {
		t.Fatalf("Close 2: %v", err)
	}
	if _, err := reg.GetOrder(key); !errors.Is(err, ErrClosed) {
		t.Fatalf("expected ErrClosed after Close, got %v", err)
	}
}

func TestClientLifecycleAndReplay(t *testing.T) {
	cfg := DefaultConfig(16)
	cli, err := NewClientRegistry(cfg)
	if err != nil {
		t.Fatalf("NewClientRegistry: %v", err)
	}
	defer cli.Close()

	var records [][]byte
	record := func() {
		rec, err := cli.LastRecord()
		if err != nil {
			t.Fatalf("LastRecord: %v", err)
		}
		records = append(records, rec)
	}

	out, err := cli.SendNew(ClientNewOrder{
		ClOrdID:        "GO-C-1",
		InstrumentID:   "NVDA",
		Side:           SideBuy,
		OrdType:        OrdTypeLimit,
		TIF:            TIFGtc,
		TermPriceScale: 2,
		TermQtyScale:   0,
		Qty:            Qty{Mantissa: 50, Scale: 0},
		LimitPx:        &Price{Mantissa: 1250, Scale: 2},
		TS:             1000,
	})
	if err != nil {
		t.Fatalf("SendNew: %v", err)
	}
	record()
	key := out.OrderKey

	if _, err := cli.OnAckNew(key, "GO-C-1", "B-100", 2000); err != nil {
		t.Fatalf("OnAckNew: %v", err)
	}
	record()

	if _, err := cli.OnExecution(key, "EX-1", Qty{Mantissa: 20, Scale: 0}, Price{Mantissa: 1240, Scale: 2}, 3000); err != nil {
		t.Fatalf("OnExecution: %v", err)
	}
	record()

	if _, err := cli.SendCancel("GO-C-2", key, 4000); err != nil {
		t.Fatalf("SendCancel: %v", err)
	}
	record()

	if _, err := cli.OnCanceled(key, "GO-C-2", "B-100", 5000); err != nil {
		t.Fatalf("OnCanceled: %v", err)
	}
	record()

	view, err := cli.GetOrder(key)
	if err != nil {
		t.Fatalf("GetOrder: %v", err)
	}
	if view.OrdStatus != OrdStatusCanceled || view.CumExecuted.Mantissa != 20 {
		t.Fatalf("unexpected client view: %+v", view)
	}

	replay, err := NewClientRegistry(cfg)
	if err != nil {
		t.Fatalf("NewClientRegistry (replay): %v", err)
	}
	defer replay.Close()
	for i, rec := range records {
		if _, err := replay.ReplayRecord(rec); err != nil {
			t.Fatalf("ReplayRecord[%d]: %v", i, err)
		}
	}
	rview, err := replay.GetOrder(key)
	if err != nil {
		t.Fatalf("replay GetOrder: %v", err)
	}
	if rview.OrdStatus != OrdStatusCanceled || rview.CumExecuted.Mantissa != 20 {
		t.Fatalf("replay client mismatch: %+v", rview)
	}
}

func TestDayAndGtdOrdersWithExpireAt(t *testing.T) {
	cfg := DefaultConfig(16)
	reg, err := NewVenueRegistry(cfg)
	if err != nil {
		t.Fatalf("NewVenueRegistry: %v", err)
	}
	defer reg.Close()

	// GTD with non-zero ExpireAt (without setting HasExpireAt explicitly).
	out, err := reg.ClientNewOrder(VenueNewOrder{
		ClOrdID:        "GTD-1",
		ReportExecID:   "R-GTD-1",
		InstrumentID:   "AAPL",
		Side:           SideBuy,
		OrdType:        OrdTypeLimit,
		TIF:            TIFGtd,
		TermPriceScale: 2,
		TermQtyScale:   0,
		Qty:            Qty{Mantissa: 100, Scale: 0},
		LimitPx:        &Price{Mantissa: 10050, Scale: 2},
		ExpireAt:       5000,
		TS:             1000,
	})
	if err != nil {
		t.Fatalf("Venue GTD ClientNewOrder failed: %v", err)
	}
	if out.OrderKey == 0 {
		t.Fatalf("expected non-zero OrderKey for GTD order")
	}

	// DAY with non-zero ExpireAt.
	out, err = reg.ClientNewOrder(VenueNewOrder{
		ClOrdID:        "DAY-1",
		ReportExecID:   "R-DAY-1",
		InstrumentID:   "AAPL",
		Side:           SideBuy,
		OrdType:        OrdTypeLimit,
		TIF:            TIFDay,
		TermPriceScale: 2,
		TermQtyScale:   0,
		Qty:            Qty{Mantissa: 100, Scale: 0},
		LimitPx:        &Price{Mantissa: 10050, Scale: 2},
		ExpireAt:       5000,
		TS:             1000,
	})
	if err != nil {
		t.Fatalf("Venue DAY ClientNewOrder failed: %v", err)
	}
	if out.OrderKey == 0 {
		t.Fatalf("expected non-zero OrderKey for DAY order")
	}

	// GTD with ExpireAt == 0 using HasExpireAt: true.
	out, err = reg.ClientNewOrder(VenueNewOrder{
		ClOrdID:        "GTD-ZERO",
		ReportExecID:   "R-GTD-ZERO",
		InstrumentID:   "AAPL",
		Side:           SideBuy,
		OrdType:        OrdTypeLimit,
		TIF:            TIFGtd,
		TermPriceScale: 2,
		TermQtyScale:   0,
		Qty:            Qty{Mantissa: 10, Scale: 0},
		LimitPx:        &Price{Mantissa: 10050, Scale: 2},
		HasExpireAt:    true,
		ExpireAt:       0,
		TS:             1000,
	})
	if err != nil {
		t.Fatalf("Venue GTD (ExpireAt=0, HasExpireAt=true) failed: %v", err)
	}
	if out.OrderKey == 0 {
		t.Fatalf("expected non-zero OrderKey for GTD-ZERO order")
	}

	// ClientRegistry SendNew with GTD and DAY.
	cli, err := NewClientRegistry(cfg)
	if err != nil {
		t.Fatalf("NewClientRegistry: %v", err)
	}
	defer cli.Close()

	cout, err := cli.SendNew(ClientNewOrder{
		ClOrdID:        "C-GTD-1",
		InstrumentID:   "NVDA",
		Side:           SideBuy,
		OrdType:        OrdTypeLimit,
		TIF:            TIFGtd,
		TermPriceScale: 2,
		TermQtyScale:   0,
		Qty:            Qty{Mantissa: 50, Scale: 0},
		LimitPx:        &Price{Mantissa: 1250, Scale: 2},
		ExpireAt:       5000,
		TS:             1000,
	})
	if err != nil {
		t.Fatalf("Client GTD SendNew failed: %v", err)
	}
	if cout.OrderKey == 0 {
		t.Fatalf("expected non-zero OrderKey for client GTD order")
	}

	cout, err = cli.SendNew(ClientNewOrder{
		ClOrdID:        "C-DAY-ZERO",
		InstrumentID:   "NVDA",
		Side:           SideBuy,
		OrdType:        OrdTypeLimit,
		TIF:            TIFDay,
		TermPriceScale: 2,
		TermQtyScale:   0,
		Qty:            Qty{Mantissa: 50, Scale: 0},
		LimitPx:        &Price{Mantissa: 1250, Scale: 2},
		HasExpireAt:    true,
		ExpireAt:       0,
		TS:             1000,
	})
	if err != nil {
		t.Fatalf("Client DAY (ExpireAt=0, HasExpireAt=true) SendNew failed: %v", err)
	}
	if cout.OrderKey == 0 {
		t.Fatalf("expected non-zero OrderKey for client DAY-ZERO order")
	}
}

func TestVenueWireRejectReturnsErrorAndOutputs(t *testing.T) {
	cfg := DefaultConfig(16)
	reg, err := NewVenueRegistry(cfg)
	if err != nil {
		t.Fatalf("NewVenueRegistry: %v", err)
	}
	defer reg.Close()

	// 1. DAY order without ExpireAt triggers a wire reject (InvalidOrderParams = 7).
	out, err := reg.ClientNewOrder(VenueNewOrder{
		ClOrdID:        "DAY-NO-EXP",
		ReportExecID:   "R-1",
		InstrumentID:   "AAPL",
		Side:           SideBuy,
		OrdType:        OrdTypeLimit,
		TIF:            TIFDay,
		TermPriceScale: 2,
		TermQtyScale:   0,
		Qty:            Qty{Mantissa: 100, Scale: 0},
		LimitPx:        &Price{Mantissa: 10050, Scale: 2},
		TS:             1000,
	})
	if err == nil {
		t.Fatalf("expected wire reject error for DAY without ExpireAt, got nil (out=%+v)", out)
	}
	if !errors.Is(err, ErrOrderRejected) {
		t.Fatalf("expected errors.Is(err, ErrOrderRejected), got %v", err)
	}
	var rejErr *RejectError
	if !errors.As(err, &rejErr) {
		t.Fatalf("expected *RejectError, got %T", err)
	}
	if rejErr.ReasonCode == 0 {
		t.Fatalf("expected non-zero ReasonCode for invalid params, got %+v", rejErr)
	}
	if len(out.Outputs) == 0 || out.Outputs[0].OrdStatus != OrdStatusRejected {
		t.Fatalf("expected decoded EmitExecReport(Rejected) output, got %+v", out.Outputs)
	}

	// 2. Duplicate ClOrdID triggers a wire reject (DuplicateOrder = 6).
	if _, err := reg.ClientNewOrder(VenueNewOrder{
		ClOrdID:        "DUP-1",
		ReportExecID:   "R-2",
		InstrumentID:   "AAPL",
		Side:           SideBuy,
		OrdType:        OrdTypeLimit,
		TIF:            TIFGtc,
		TermPriceScale: 2,
		TermQtyScale:   0,
		Qty:            Qty{Mantissa: 100, Scale: 0},
		LimitPx:        &Price{Mantissa: 10050, Scale: 2},
		TS:             1000,
	}); err != nil {
		t.Fatalf("first DUP-1 order failed: %v", err)
	}

	out, err = reg.ClientNewOrder(VenueNewOrder{
		ClOrdID:        "DUP-1",
		ReportExecID:   "R-3",
		InstrumentID:   "AAPL",
		Side:           SideBuy,
		OrdType:        OrdTypeLimit,
		TIF:            TIFGtc,
		TermPriceScale: 2,
		TermQtyScale:   0,
		Qty:            Qty{Mantissa: 100, Scale: 0},
		LimitPx:        &Price{Mantissa: 10050, Scale: 2},
		TS:             2000,
	})
	if !errors.Is(err, ErrOrderRejected) {
		t.Fatalf("expected ErrOrderRejected for duplicate ClOrdID, got %v", err)
	}
	if !errors.As(err, &rejErr) || rejErr.ReasonCode != 6 {
		t.Fatalf("expected DuplicateOrder (6), got %+v", rejErr)
	}
	if out.OrderKey != 0 || len(out.Outputs) != 1 || out.Outputs[0].ReasonCode != 6 {
		t.Fatalf("unexpected duplicate reject outcome: %+v", out)
	}
}

func TestPeggedAndTrailingOrdersWithPriceSpec(t *testing.T) {
	vreg, err := NewVenueRegistry(DefaultConfig(16))
	if err != nil {
		t.Fatalf("NewVenueRegistry: %v", err)
	}
	defer vreg.Close()

	creg, err := NewClientRegistry(DefaultConfig(16))
	if err != nil {
		t.Fatalf("NewClientRegistry: %v", err)
	}
	defer creg.Close()

	pegSpec := PriceSpec{
		Kind:        PriceSpecPeg,
		PegRefPrice: PegRefMidpoint,
		OffsetPx:    &Price{Mantissa: -5, Scale: 2},
	}
	trailAbsSpec := PriceSpec{
		Kind:            PriceSpecTrail,
		TrailOffsetKind: TrailOffsetAbsolute,
		OffsetPx:        &Price{Mantissa: 50, Scale: 2},
	}
	trailLimitBpsSpec := PriceSpec{
		Kind:            PriceSpecTrail,
		TrailOffsetKind: TrailOffsetBps,
		TrailBps:        250,
		LimitOffsetPx:   &Price{Mantissa: -10, Scale: 2},
	}

	// VenueRegistry: Pegged, TrailingStop, TrailingStopLimit.
	for _, tc := range []struct {
		id      string
		rep     string
		ordType OrdType
		limitPx *Price
		spec    PriceSpec
	}{
		{"V-PEG", "VR-1", OrdTypePegged, &Price{Mantissa: 10050, Scale: 2}, pegSpec},
		{"V-TS", "VR-2", OrdTypeTrailingStop, nil, trailAbsSpec},
		{"V-TSL", "VR-3", OrdTypeTrailingStopLimit, nil, trailLimitBpsSpec},
	} {
		out, err := vreg.ClientNewOrder(VenueNewOrder{
			ClOrdID:        tc.id,
			ReportExecID:   tc.rep,
			InstrumentID:   "AAPL",
			Side:           SideBuy,
			OrdType:        tc.ordType,
			TIF:            TIFGtc,
			TermPriceScale: 2,
			TermQtyScale:   0,
			Qty:            Qty{Mantissa: 100, Scale: 0},
			LimitPx:        tc.limitPx,
			PriceSpec:      tc.spec,
			TS:             1000,
		})
		if err != nil {
			t.Fatalf("VenueRegistry %s failed: %v", tc.id, err)
		}
		if out.OrderKey == 0 {
			t.Fatalf("VenueRegistry %s returned OrderKey=0", tc.id)
		}
	}

	// ClientRegistry: Pegged, TrailingStop, TrailingStopLimit.
	for _, tc := range []struct {
		id      string
		ordType OrdType
		limitPx *Price
		spec    PriceSpec
	}{
		{"C-PEG", OrdTypePegged, &Price{Mantissa: 10050, Scale: 2}, pegSpec},
		{"C-TS", OrdTypeTrailingStop, nil, trailAbsSpec},
		{"C-TSL", OrdTypeTrailingStopLimit, nil, trailLimitBpsSpec},
	} {
		out, err := creg.SendNew(ClientNewOrder{
			ClOrdID:        tc.id,
			InstrumentID:   "AAPL",
			Side:           SideBuy,
			OrdType:        tc.ordType,
			TIF:            TIFGtc,
			TermPriceScale: 2,
			TermQtyScale:   0,
			Qty:            Qty{Mantissa: 100, Scale: 0},
			LimitPx:        tc.limitPx,
			PriceSpec:      tc.spec,
			TS:             1000,
		})
		if err != nil {
			t.Fatalf("ClientRegistry %s failed: %v", tc.id, err)
		}
		if out.OrderKey == 0 {
			t.Fatalf("ClientRegistry %s returned OrderKey=0", tc.id)
		}
	}
}

func TestIssue90VenueCompleteLifecycleAndPayloadDecoding(t *testing.T) {
	reg, err := NewVenueRegistry(DefaultConfig(16))
	if err != nil {
		t.Fatalf("NewVenueRegistry: %v", err)
	}
	defer reg.Close()

	// 1. EngineRejectNew
	r1, err := reg.ClientNewOrder(VenueNewOrder{
		ClOrdID:        "REJ-1",
		ReportExecID:   "R-REJ-0",
		InstrumentID:   "AAPL",
		Side:           SideBuy,
		OrdType:        OrdTypeLimit,
		TIF:            TIFGtc,
		TermPriceScale: 2,
		TermQtyScale:   0,
		Qty:            Qty{Mantissa: 10, Scale: 0},
		LimitPx:        &Price{Mantissa: 10000, Scale: 2},
		TS:             100,
	})
	if err != nil {
		t.Fatalf("ClientNewOrder REJ-1: %v", err)
	}
	rejOut, err := reg.EngineRejectNew(r1.OrderKey, "E-REJ-1", OrdRejOrderExceedsLimit, 42, 110)
	if err != nil {
		t.Fatalf("EngineRejectNew: %v", err)
	}
	if len(rejOut.Outputs) == 0 || rejOut.Outputs[0].OrdStatus != OrdStatusRejected || rejOut.Outputs[0].ExecID != "E-REJ-1" || rejOut.Outputs[0].VenueCode != 42 {
		t.Fatalf("unexpected EngineRejectNew output: %+v", rejOut.Outputs)
	}
	v1, err := reg.GetOrder(r1.OrderKey)
	if err != nil || v1.OrdStatus != OrdStatusRejected {
		t.Fatalf("expected Rejected, got %+v err=%v", v1, err)
	}
	if _, err := reg.PurgeOrder(r1.OrderKey, 120); err != nil {
		t.Fatalf("PurgeOrder rejected: %v", err)
	}

	// 2. GTD order: ScheduleTimer payload decoding -> VenueTimer -> ExpiryDue -> EngineExpire
	r2, err := reg.ClientNewOrder(VenueNewOrder{
		ClOrdID:        "GTD-LIFE",
		ReportExecID:   "R-GTD-0",
		InstrumentID:   "AAPL",
		Side:           SideBuy,
		OrdType:        OrdTypeLimit,
		TIF:            TIFGtd,
		TermPriceScale: 2,
		TermQtyScale:   0,
		Qty:            Qty{Mantissa: 100, Scale: 0},
		LimitPx:        &Price{Mantissa: 10000, Scale: 2},
		DisplayQty:     &Qty{Mantissa: 50, Scale: 0},
		ExpireAt:       10_000,
		TS:             200,
	})
	if err != nil {
		t.Fatalf("ClientNewOrder GTD-LIFE: %v", err)
	}
	k2 := r2.OrderKey
	acc2, err := reg.EngineAcceptNew(k2, "E-GTD-1", "VID-GTD-1", 210)
	if err != nil {
		t.Fatalf("EngineAcceptNew: %v", err)
	}
	var schedRev uint64
	var schedExp uint64
	for _, o := range acc2.Outputs {
		if o.Kind == OutputKindEffect && o.SubKind == EffectScheduleTimer {
			schedRev = o.DeadlineRev
			schedExp = o.ExpireAt
		}
	}
	if schedRev == 0 || schedExp != 10_000 {
		t.Fatalf("expected decoded ScheduleTimer (rev>0, expire_at=10000), got rev=%d exp=%d outputs=%+v", schedRev, schedExp, acc2.Outputs)
	}

	// Replace with tri-state updates (reduce qty + update display_qty + update expire_at)
	if _, err := reg.ClientReplaceRequest(VenueReplaceRequest{
		ClOrdID:       "GTD-RPL-1",
		OrigClOrdID:   "GTD-LIFE",
		ReportExecID:  "R-RPL-1",
		NewQty:        Qty{Mantissa: 40, Scale: 0},
		NewDisplayQty: SetQty(Qty{Mantissa: 20, Scale: 0}),
		NewExpireAt:   SetUint64(20_000),
		TS:            220,
	}); err != nil {
		t.Fatalf("ClientReplaceRequest: %v", err)
	}
	if _, err := reg.EngineAcceptReplace(k2, "E-RPL-1", "GTD-RPL-1", "VID-GTD-2", 230); err != nil {
		t.Fatalf("EngineAcceptReplace: %v", err)
	}
	v2, err := reg.GetOrder(k2)
	if err != nil {
		t.Fatalf("GetOrder after replace: %v", err)
	}
	if v2.OrderQty.Mantissa != 40 || v2.DisplayQty == nil || v2.DisplayQty.Mantissa != 20 || v2.ExpireAt != 20_000 {
		t.Fatalf("unexpected view after replace: %+v", v2)
	}

	// Replace reject + cancel reject payload decoding
	if _, err := reg.ClientReplaceRequest(VenueReplaceRequest{
		ClOrdID:      "GTD-RPL-2",
		OrigClOrdID:  "GTD-RPL-1",
		ReportExecID: "R-RPL-2",
		NewQty:       Qty{Mantissa: 50, Scale: 0},
		TS:           240,
	}); err != nil {
		t.Fatalf("ClientReplaceRequest 2: %v", err)
	}
	rplRej, err := reg.EngineRejectReplace(k2, "GTD-RPL-2", CxlRejBrokerOption, 7, 250)
	if err != nil {
		t.Fatalf("EngineRejectReplace: %v", err)
	}
	if len(rplRej.Outputs) == 0 || rplRej.Outputs[0].SubKind != EffectEmitCancelReject || rplRej.Outputs[0].ResponseTo != CxlRejResponseCancelReplace || rplRej.Outputs[0].CxlRejReason != CxlRejBrokerOption {
		t.Fatalf("unexpected EngineRejectReplace output: %+v", rplRej.Outputs)
	}

	if _, err := reg.ClientCancelRequest("GTD-CXL-1", "GTD-RPL-1", "R-CXL-1", 260); err != nil {
		t.Fatalf("ClientCancelRequest: %v", err)
	}
	cxlRej, err := reg.EngineRejectCancel(k2, "GTD-CXL-1", CxlRejTooLateToCancel, 9, 270)
	if err != nil {
		t.Fatalf("EngineRejectCancel: %v", err)
	}
	if len(cxlRej.Outputs) == 0 || cxlRej.Outputs[0].SubKind != EffectEmitCancelReject || cxlRej.Outputs[0].ResponseTo != CxlRejResponseCancel || cxlRej.Outputs[0].CxlRejReason != CxlRejTooLateToCancel {
		t.Fatalf("unexpected EngineRejectCancel output: %+v", cxlRej.Outputs)
	}

	// Fill + EngineCorrect + EngineBust
	if _, err := reg.EngineFill(k2, "F-1", Qty{Mantissa: 40, Scale: 0}, Price{Mantissa: 10000, Scale: 2}, 280); err != nil {
		t.Fatalf("EngineFill: %v", err)
	}
	if _, err := reg.EngineCorrect(k2, "C-1", "F-1", Qty{Mantissa: 30, Scale: 0}, Price{Mantissa: 9990, Scale: 2}, true, 290); err != nil {
		t.Fatalf("EngineCorrect: %v", err)
	}
	if _, err := reg.EngineBust(k2, "B-1", "F-1", true, 300); err != nil {
		t.Fatalf("EngineBust: %v", err)
	}
	v2, _ = reg.GetOrder(k2)
	if v2.OrdStatus != OrdStatusNew || v2.CumExecuted.Mantissa != 0 {
		t.Fatalf("expected reopened New after bust, got %+v", v2)
	}

	// VenueTimer -> ExpiryDue -> EngineExpire
	tmr, err := reg.VenueTimer(k2, v2.DeadlineRev, 20_000)
	if err != nil {
		t.Fatalf("VenueTimer: %v", err)
	}
	var expiryDueRev uint64
	for _, o := range tmr.Outputs {
		if o.Kind == OutputKindNotification && o.SubKind == NotifyExpiryDue {
			expiryDueRev = o.DeadlineRev
		}
	}
	if expiryDueRev != v2.DeadlineRev {
		t.Fatalf("expected ExpiryDue rev=%d, got %d outputs=%+v", v2.DeadlineRev, expiryDueRev, tmr.Outputs)
	}
	if _, err := reg.EngineExpire(k2, "E-EXP-1", &expiryDueRev, 20_001); err != nil {
		t.Fatalf("EngineExpire: %v", err)
	}
	v2, _ = reg.GetOrder(k2)
	if v2.OrdStatus != OrdStatusExpired {
		t.Fatalf("expected Expired, got %+v", v2)
	}

	// 3. TrailingStop: EngineRestate + EngineTriggerStop
	r3, err := reg.ClientNewOrder(VenueNewOrder{
		ClOrdID:        "TR-1",
		ReportExecID:   "R-TR-0",
		InstrumentID:   "AAPL",
		Side:           SideSell,
		OrdType:        OrdTypeTrailingStop,
		TIF:            TIFGtc,
		TermPriceScale: 2,
		TermQtyScale:   0,
		Qty:            Qty{Mantissa: 25, Scale: 0},
		PriceSpec: PriceSpec{
			Kind:            PriceSpecTrail,
			TrailOffsetKind: TrailOffsetAbsolute,
			OffsetPx:        &Price{Mantissa: 100, Scale: 2},
		},
		TS: 300,
	})
	if err != nil {
		t.Fatalf("ClientNewOrder TR-1: %v", err)
	}
	k3 := r3.OrderKey
	if _, err := reg.EngineAcceptNew(k3, "E-TR-1", "VID-TR-1", 310); err != nil {
		t.Fatalf("EngineAcceptNew TR-1: %v", err)
	}
	if _, err := reg.EngineRestate(k3, "E-TR-RST-1", RestateRepricing, 1, Price{Mantissa: 9900, Scale: 2}, 320); err != nil {
		t.Fatalf("EngineRestate: %v", err)
	}
	v3, _ := reg.GetOrder(k3)
	if v3.LastRestateRev != 1 || v3.StopPx == nil || v3.StopPx.Mantissa != 9900 {
		t.Fatalf("unexpected trailing stop view after restate: %+v", v3)
	}
	if _, err := reg.EngineTriggerStop(VenueTriggerStop{
		OrderKey:        k3,
		ExecID:          "E-TR-TRIG-1",
		TriggeredStopPx: &Price{Mantissa: 9900, Scale: 2},
		TS:              330,
	}); err != nil {
		t.Fatalf("EngineTriggerStop: %v", err)
	}
	v3, _ = reg.GetOrder(k3)
	if !v3.IsTriggered {
		t.Fatalf("expected IsTriggered=true after EngineTriggerStop")
	}

	keys, err := reg.IterOrders()
	if err != nil || len(keys) != 2 {
		t.Fatalf("expected 2 live venue orders, got %v err=%v", keys, err)
	}
}

func TestIssue90ClientCompleteLifecycleAndPayloadDecoding(t *testing.T) {
	cli, err := NewClientRegistry(DefaultConfig(16))
	if err != nil {
		t.Fatalf("NewClientRegistry: %v", err)
	}
	defer cli.Close()

	// 1. OnRejectNew
	r1, err := cli.SendNew(ClientNewOrder{
		ClOrdID:        "C-REJ-1",
		InstrumentID:   "AAPL",
		Side:           SideBuy,
		OrdType:        OrdTypeLimit,
		TIF:            TIFGtc,
		TermPriceScale: 2,
		TermQtyScale:   0,
		Qty:            Qty{Mantissa: 10, Scale: 0},
		LimitPx:        &Price{Mantissa: 10000, Scale: 2},
		TS:             100,
	})
	if err != nil {
		t.Fatalf("SendNew C-REJ-1: %v", err)
	}
	if _, err := cli.OnRejectNew(r1.OrderKey, "C-REJ-1", "", OrdRejExchangeClosed, 12, 110); err != nil {
		t.Fatalf("OnRejectNew: %v", err)
	}
	v1, _ := cli.GetOrder(r1.OrderKey)
	if v1.OrdStatus != OrdStatusRejected {
		t.Fatalf("expected Rejected, got %+v", v1)
	}

	// 2. SendFailed + SendAmbiguous + OrderNotFound
	r2, _ := cli.SendNew(ClientNewOrder{
		ClOrdID:        "C-FAIL-1",
		InstrumentID:   "AAPL",
		Side:           SideBuy,
		OrdType:        OrdTypeLimit,
		TIF:            TIFGtc,
		TermPriceScale: 2,
		TermQtyScale:   0,
		Qty:            Qty{Mantissa: 10, Scale: 0},
		LimitPx:        &Price{Mantissa: 10000, Scale: 2},
		TS:             120,
	})
	if _, err := cli.SendFailed("C-FAIL-1", LocalRejectTransportDisconnected, 130); err != nil {
		t.Fatalf("SendFailed: %v", err)
	}
	if v, _ := cli.GetOrder(r2.OrderKey); v.OrdStatus != OrdStatusRejected {
		t.Fatalf("expected Rejected after SendFailed, got %+v", v)
	}

	r3, _ := cli.SendNew(ClientNewOrder{
		ClOrdID:        "C-AMB-1",
		InstrumentID:   "AAPL",
		Side:           SideBuy,
		OrdType:        OrdTypeLimit,
		TIF:            TIFGtc,
		TermPriceScale: 2,
		TermQtyScale:   0,
		Qty:            Qty{Mantissa: 10, Scale: 0},
		LimitPx:        &Price{Mantissa: 10000, Scale: 2},
		TS:             140,
	})
	if _, err := cli.SendAmbiguous("C-AMB-1", 150); err != nil {
		t.Fatalf("SendAmbiguous: %v", err)
	}
	if _, err := cli.OrderNotFound(r3.OrderKey, "C-AMB-1", true, 160); err != nil {
		t.Fatalf("OrderNotFound: %v", err)
	}

	// 3. Full GTD order: ScheduleTimer, SendReplace, OnReplaced, OnCancelReject, OnRestated,
	//    OnTradeCorrect, OnTradeCancel, ClientTimer, OnOrderSnapshot, OnExpired, AdoptOrder, ExportOrder
	r4, err := cli.SendNew(ClientNewOrder{
		ClOrdID:        "C-MAIN",
		InstrumentID:   "MSFT",
		Side:           SideBuy,
		OrdType:        OrdTypeLimit,
		TIF:            TIFGtd,
		TermPriceScale: 2,
		TermQtyScale:   0,
		Qty:            Qty{Mantissa: 100, Scale: 0},
		LimitPx:        &Price{Mantissa: 20000, Scale: 2},
		DisplayQty:     &Qty{Mantissa: 50, Scale: 0},
		ExpireAt:       10_000,
		TS:             200,
	})
	if err != nil {
		t.Fatalf("SendNew C-MAIN: %v", err)
	}
	k4 := r4.OrderKey
	var schedRev uint64
	for _, o := range r4.Outputs {
		if o.Kind == OutputKindEffect && o.SubKind == EffectScheduleTimer {
			schedRev = o.DeadlineRev
		}
	}
	if schedRev == 0 {
		t.Fatalf("expected ScheduleTimer output from SendNew GTD, got %+v", r4.Outputs)
	}

	if _, err := cli.OnAckNew(k4, "C-MAIN", "V-MAIN-1", 210); err != nil {
		t.Fatalf("OnAckNew: %v", err)
	}

	// SendReplace + OnReplaced
	if _, err := cli.SendReplace(ClientSendReplace{
		ReqClOrdID:    "C-MAIN-RPL",
		OrderKey:      k4,
		NewQty:        Qty{Mantissa: 40, Scale: 0},
		NewDisplayQty: SetQty(Qty{Mantissa: 20, Scale: 0}),
		NewExpireAt:   SetUint64(20_000),
		TS:            220,
	}); err != nil {
		t.Fatalf("SendReplace: %v", err)
	}
	if _, err := cli.OnReplaced(ClientReplaced{
		OrderKey:      k4,
		ReqClOrdID:    "C-MAIN-RPL",
		NewQty:        Qty{Mantissa: 40, Scale: 0},
		NewDisplayQty: SetQty(Qty{Mantissa: 20, Scale: 0}),
		NewExpireAt:   SetUint64(20_000),
		TS:            230,
	}); err != nil {
		t.Fatalf("OnReplaced: %v", err)
	}
	v4, _ := cli.GetOrder(k4)
	if v4.OrderQty.Mantissa != 40 || v4.DisplayQty == nil || v4.DisplayQty.Mantissa != 20 || v4.ExpireAt != 20_000 {
		t.Fatalf("unexpected client view after OnReplaced: %+v", v4)
	}

	// SendCancel + OnCancelReject
	if _, err := cli.SendCancel("C-MAIN-CXL", k4, 240); err != nil {
		t.Fatalf("SendCancel: %v", err)
	}
	if _, err := cli.OnCancelReject(ClientCancelReject{
		OrderKey:   k4,
		ReqClOrdID: "C-MAIN-CXL",
		ResponseTo: CxlRejResponseCancel,
		Reason:     CxlRejTooLateToCancel,
		TS:         250,
	}); err != nil {
		t.Fatalf("OnCancelReject: %v", err)
	}
	if v, _ := cli.GetOrder(k4); v.OrdStatus != OrdStatusNew {
		t.Fatalf("expected New after OnCancelReject, got %+v", v)
	}

	// OnRestated
	if _, err := cli.OnRestated(ClientRestated{
		OrderKey:          k4,
		RestatementReason: RestateRepricing,
		NewLimitPx:        &Price{Mantissa: 20100, Scale: 2},
		NewDisplayQty:     ClearQty(),
		TS:                260,
	}); err != nil {
		t.Fatalf("OnRestated: %v", err)
	}
	if v, _ := cli.GetOrder(k4); v.LimitPx == nil || v.LimitPx.Mantissa != 20100 || v.DisplayQty != nil {
		t.Fatalf("unexpected view after OnRestated: %+v", v)
	}

	// OnExecution + OnTradeCorrect + OnTradeCancel
	if _, err := cli.OnExecution(k4, "EX-1", Qty{Mantissa: 10, Scale: 0}, Price{Mantissa: 20100, Scale: 2}, 270); err != nil {
		t.Fatalf("OnExecution: %v", err)
	}
	if _, err := cli.OnTradeCorrect(ClientTradeCorrect{
		OrderKey:  k4,
		ExecID:    "EX-CORR",
		ExecRefID: "EX-1",
		NewQty:    Qty{Mantissa: 15, Scale: 0},
		NewPx:     Price{Mantissa: 20050, Scale: 2},
		TS:        280,
	}); err != nil {
		t.Fatalf("OnTradeCorrect: %v", err)
	}
	if v, _ := cli.GetOrder(k4); v.CumExecuted.Mantissa != 15 {
		t.Fatalf("expected cum=15 after OnTradeCorrect, got %+v", v)
	}
	if _, err := cli.OnTradeCancel(ClientTradeCancel{
		OrderKey:  k4,
		ExecID:    "EX-BUST",
		ExecRefID: "EX-CORR",
		TS:        290,
	}); err != nil {
		t.Fatalf("OnTradeCancel: %v", err)
	}
	if v, _ := cli.GetOrder(k4); v.CumExecuted.Mantissa != 0 {
		t.Fatalf("expected cum=0 after OnTradeCancel, got %+v", v)
	}

	// ClientTimer overdue -> QueryOrder
	v4, _ = cli.GetOrder(k4)
	ctmr, err := cli.ClientTimer(k4, v4.DeadlineRev, 20_000)
	if err != nil {
		t.Fatalf("ClientTimer: %v", err)
	}
	foundQuery := false
	for _, o := range ctmr.Outputs {
		if o.Kind == OutputKindEffect && o.SubKind == EffectQueryOrder {
			foundQuery = true
		}
	}
	if !foundQuery {
		t.Fatalf("expected QueryOrder from ClientTimer, got %+v", ctmr.Outputs)
	}

	// OnOrderSnapshot
	if _, err := cli.OnOrderSnapshot(ClientOrderSnapshot{
		OrderKey: k4,
		Snapshot: OrderSnapshot{
			Side:     SideBuy,
			OrdType:  OrdTypeLimit,
			TIF:      TIFGtd,
			Ack:      AckAcknowledged,
			Closure:  ClosureOpen,
			OrderQty: Qty{Mantissa: 40, Scale: 0},
			CumQty:   Qty{Mantissa: 12, Scale: 0},
			LimitPx:  &Price{Mantissa: 20100, Scale: 2},
			ExpireAt: 20_000,
		},
		Authoritative: true,
		CutoverProven: true,
		TS:            20_100,
	}); err != nil {
		t.Fatalf("OnOrderSnapshot: %v", err)
	}

	// OnExpired
	if _, err := cli.OnExpired(k4, "C-MAIN-RPL", "V-MAIN-1", nil, 20_200); err != nil {
		t.Fatalf("OnExpired: %v", err)
	}
	if v, _ := cli.GetOrder(k4); v.OrdStatus != OrdStatusExpired {
		t.Fatalf("expected Expired, got %+v", v)
	}

	// AdoptOrder + ExportOrder + IterOrders
	ad, err := cli.AdoptOrder(ClientAdoptOrder{
		ClOrdID:      "ADOPT-1",
		VenueOrderID: "VADOPT-1",
		InstrumentID: "NVDA",
		Snapshot: OrderSnapshot{
			Side:     SideSell,
			OrdType:  OrdTypeLimit,
			TIF:      TIFGtc,
			Ack:      AckAcknowledged,
			Closure:  ClosureOpen,
			OrderQty: Qty{Mantissa: 80, Scale: 0},
			CumQty:   Qty{Mantissa: 10, Scale: 0},
			LimitPx:  &Price{Mantissa: 30000, Scale: 2},
		},
		TS: 21_000,
	})
	if err != nil {
		t.Fatalf("AdoptOrder: %v", err)
	}
	snap, err := cli.ExportOrder(ad.OrderKey)
	if err != nil {
		t.Fatalf("ExportOrder: %v", err)
	}
	if snap.OrderQty.Mantissa != 80 || snap.CumQty.Mantissa != 10 {
		t.Fatalf("unexpected ExportOrder snapshot: %+v", snap)
	}
	keys, err := cli.IterOrders()
	if err != nil || len(keys) != 5 {
		t.Fatalf("expected 5 client orders, got %v err=%v", keys, err)
	}
}

func TestIssue99ClientObsBoundarySnapshotsAndEvents(t *testing.T) {
	cli, err := NewClientRegistry(DefaultConfig(16))
	if err != nil {
		t.Fatalf("NewClientRegistry: %v", err)
	}
	defer cli.Close()

	sendRes, err := cli.SendNew(ClientNewOrder{
		ClOrdID:        "C-OBS-1",
		InstrumentID:   "AAPL",
		Side:           SideBuy,
		OrdType:        OrdTypeLimit,
		TIF:            TIFGtc,
		TermPriceScale: 2,
		TermQtyScale:   0,
		Qty:            Qty{Mantissa: 100, Scale: 0},
		LimitPx:        &Price{Mantissa: 10000, Scale: 2},
		TS:             100,
	})
	if err != nil {
		t.Fatalf("SendNew: %v", err)
	}
	k := sendRes.OrderKey

	// 1. Bounded OnAckNewWithObs advances watermark to (1, 10).
	ackOut, err := cli.OnAckNewWithObs(k, "C-OBS-1", "V-OBS-1", &ObsBoundary{Epoch: 1, Seq: 10}, 110)
	if err != nil {
		t.Fatalf("OnAckNewWithObs: %v", err)
	}
	if ackOut.Kind != OutcomeApplied {
		t.Fatalf("expected OutcomeApplied on OnAckNewWithObs, got %+v", ackOut)
	}

	// 2. Authoritative bounded snapshot at (1, 100) establishes snapshot watermark.
	snap1, err := cli.OnOrderSnapshot(ClientOrderSnapshot{
		OrderKey: k,
		Snapshot: OrderSnapshot{
			Side:        SideBuy,
			OrdType:     OrdTypeLimit,
			TIF:         TIFGtc,
			Ack:         AckAcknowledged,
			Closure:     ClosureOpen,
			OrderQty:    Qty{Mantissa: 100, Scale: 0},
			CumQty:      Qty{Mantissa: 10, Scale: 0},
			LimitPx:     &Price{Mantissa: 10000, Scale: 2},
			ObsBoundary: &ObsBoundary{Epoch: 1, Seq: 100},
		},
		Authoritative: true,
		CutoverProven: true,
		TS:            120,
	})
	if err != nil {
		t.Fatalf("OnOrderSnapshot (1,100): %v", err)
	}
	if snap1.Kind != OutcomeApplied {
		t.Fatalf("expected OutcomeApplied on snapshot (1,100), got %+v", snap1)
	}

	// 3. Newer bounded snapshot at (1, 101) with CutoverProven=false applies.
	snap2, err := cli.OnOrderSnapshot(ClientOrderSnapshot{
		OrderKey: k,
		Snapshot: OrderSnapshot{
			Side:        SideBuy,
			OrdType:     OrdTypeLimit,
			TIF:         TIFGtc,
			Ack:         AckAcknowledged,
			Closure:     ClosureOpen,
			OrderQty:    Qty{Mantissa: 100, Scale: 0},
			CumQty:      Qty{Mantissa: 25, Scale: 0},
			LimitPx:     &Price{Mantissa: 10000, Scale: 2},
			ObsBoundary: &ObsBoundary{Epoch: 1, Seq: 101},
		},
		Authoritative: true,
		CutoverProven: false,
		TS:            130,
	})
	if err != nil {
		t.Fatalf("OnOrderSnapshot (1,101): %v", err)
	}
	if snap2.Kind != OutcomeApplied {
		t.Fatalf("expected OutcomeApplied on newer snapshot (1,101), got %+v", snap2)
	}

	// 4. Stale bounded snapshot at (1, 99) is ignored.
	staleSnap, err := cli.OnOrderSnapshot(ClientOrderSnapshot{
		OrderKey: k,
		Snapshot: OrderSnapshot{
			Side:        SideBuy,
			OrdType:     OrdTypeLimit,
			TIF:         TIFGtc,
			Ack:         AckAcknowledged,
			Closure:     ClosureOpen,
			OrderQty:    Qty{Mantissa: 100, Scale: 0},
			CumQty:      Qty{Mantissa: 5, Scale: 0},
			LimitPx:     &Price{Mantissa: 10000, Scale: 2},
			ObsBoundary: &ObsBoundary{Epoch: 1, Seq: 99},
		},
		Authoritative: true,
		CutoverProven: false,
		TS:            140,
	})
	if err != nil {
		t.Fatalf("OnOrderSnapshot stale (1,99): %v", err)
	}
	if staleSnap.Kind != OutcomeIgnored {
		t.Fatalf("expected OutcomeIgnored on stale snapshot (1,99), got %+v", staleSnap)
	}

	// 5. ExportOrder preserves ObsBoundary (1, 101) and CumQty 25.
	exported, err := cli.ExportOrder(k)
	if err != nil {
		t.Fatalf("ExportOrder: %v", err)
	}
	if exported.ObsBoundary == nil || exported.ObsBoundary.Epoch != 1 || exported.ObsBoundary.Seq != 101 {
		t.Fatalf("expected exported ObsBoundary={1 101}, got %+v", exported.ObsBoundary)
	}
	if exported.CumQty.Mantissa != 25 {
		t.Fatalf("expected CumQty=25 after stale snapshot ignored, got %+v", exported.CumQty)
	}

	// 6. Pre-cutover execution at (1, 95) is suppressed; post-cutover execution at (1, 102) applies.
	staleExecOut, err := cli.OnExecutionWithObs(
		k,
		"EX-OBS-STALE",
		Qty{Mantissa: 5, Scale: 0},
		Price{Mantissa: 10000, Scale: 2},
		&ObsBoundary{Epoch: 1, Seq: 95},
		145,
	)
	if err != nil {
		t.Fatalf("OnExecutionWithObs stale: %v", err)
	}
	if staleExecOut.Kind != OutcomeIgnored {
		t.Fatalf("expected OutcomeIgnored on pre-cutover OnExecutionWithObs (1,95), got %+v", staleExecOut)
	}

	execOut, err := cli.OnExecutionWithObs(
		k,
		"EX-OBS-1",
		Qty{Mantissa: 10, Scale: 0},
		Price{Mantissa: 10000, Scale: 2},
		&ObsBoundary{Epoch: 1, Seq: 102},
		150,
	)
	if err != nil {
		t.Fatalf("OnExecutionWithObs: %v", err)
	}
	if execOut.Kind != OutcomeApplied {
		t.Fatalf("expected OutcomeApplied on OnExecutionWithObs (1,102), got %+v", execOut)
	}
	vAfterExec, err := cli.GetOrder(k)
	if err != nil {
		t.Fatalf("GetOrder after exec: %v", err)
	}
	if vAfterExec.CumAccounted.Mantissa != 35 || vAfterExec.CumExecuted.Mantissa != 10 {
		t.Fatalf("expected CumAccounted=35 CumExecuted=10 after post-cutover exec, got %+v", vAfterExec)
	}

	// 7. Bounded OnCanceledWithObs (1, 103) closes order cleanly.
	cxlOut, err := cli.OnCanceledWithObs(k, "C-OBS-1", "V-OBS-1", &ObsBoundary{Epoch: 1, Seq: 103}, 160)
	if err != nil {
		t.Fatalf("OnCanceledWithObs: %v", err)
	}
	if cxlOut.Kind != OutcomeApplied {
		t.Fatalf("expected OutcomeApplied on OnCanceledWithObs (1,103), got %+v", cxlOut)
	}
	exported, err = cli.ExportOrder(k)
	if err != nil {
		t.Fatalf("ExportOrder after cancel: %v", err)
	}
	if exported.Closure != ClosureCanceled {
		t.Fatalf("expected ClosureCanceled after OnCanceledWithObs, got %+v", exported)
	}
	if exported.ObsBoundary == nil || exported.ObsBoundary.Epoch != 1 || exported.ObsBoundary.Seq != 102 {
		t.Fatalf("expected exported snapshot ObsBoundary={1 102} certifying contiguous exec, got %+v", exported.ObsBoundary)
	}

	// 8. AdoptOrder preserves ObsBoundary round-trip.
	ad, err := cli.AdoptOrder(ClientAdoptOrder{
		ClOrdID:      "C-OBS-ADOPT",
		VenueOrderID: "V-OBS-ADOPT",
		InstrumentID: "MSFT",
		Snapshot: OrderSnapshot{
			Side:        SideSell,
			OrdType:     OrdTypeLimit,
			TIF:         TIFGtc,
			Ack:         AckAcknowledged,
			Closure:     ClosureOpen,
			OrderQty:    Qty{Mantissa: 50, Scale: 0},
			CumQty:      Qty{Mantissa: 0, Scale: 0},
			LimitPx:     &Price{Mantissa: 20000, Scale: 2},
			ObsBoundary: &ObsBoundary{Epoch: 2, Seq: 50},
		},
		TS: 170,
	})
	if err != nil {
		t.Fatalf("AdoptOrder: %v", err)
	}
	adSnap, err := cli.ExportOrder(ad.OrderKey)
	if err != nil {
		t.Fatalf("ExportOrder adopted: %v", err)
	}
	if adSnap.ObsBoundary == nil || adSnap.ObsBoundary.Epoch != 2 || adSnap.ObsBoundary.Seq != 50 {
		t.Fatalf("expected adopted ObsBoundary={2 50}, got %+v", adSnap.ObsBoundary)
	}
}

func TestIssue103ClientExecutionFreshnessProvenAfterBoundarylessSnapshot(t *testing.T) {
	cli, err := NewClientRegistry(DefaultConfig(16))
	if err != nil {
		t.Fatalf("NewClientRegistry: %v", err)
	}
	defer cli.Close()

	sendRes, err := cli.SendNew(ClientNewOrder{
		ClOrdID:        "C-FRESH-1",
		InstrumentID:   "AAPL",
		Side:           SideBuy,
		OrdType:        OrdTypeLimit,
		TIF:            TIFDay,
		TermPriceScale: 2,
		TermQtyScale:   0,
		Qty:            Qty{Mantissa: 100, Scale: 0},
		LimitPx:        &Price{Mantissa: 10000, Scale: 2},
		ExpireAt:       10_000,
		TS:             100,
	})
	if err != nil {
		t.Fatalf("SendNew: %v", err)
	}
	k := sendRes.OrderKey

	if _, err := cli.OnAckNew(k, "C-FRESH-1", "V-FRESH-1", 110); err != nil {
		t.Fatalf("OnAckNew: %v", err)
	}

	// Authoritative snapshot without an observation boundary (boundaryless anchor).
	snapOut, err := cli.OnOrderSnapshot(ClientOrderSnapshot{
		OrderKey: k,
		Snapshot: OrderSnapshot{
			Side:     SideBuy,
			OrdType:  OrdTypeLimit,
			TIF:      TIFDay,
			Ack:      AckAcknowledged,
			Closure:  ClosureOpen,
			OrderQty: Qty{Mantissa: 100, Scale: 0},
			CumQty:   Qty{Mantissa: 0, Scale: 0},
			LimitPx:  &Price{Mantissa: 10000, Scale: 2},
			ExpireAt: 10_000,
		},
		Authoritative: true,
		CutoverProven: true,
		TS:            120,
	})
	if err != nil {
		t.Fatalf("OnOrderSnapshot: %v", err)
	}
	if snapOut.Kind != OutcomeApplied {
		t.Fatalf("expected OutcomeApplied on boundaryless snapshot, got %+v", snapOut)
	}

	// 1. Unproven fill via OnExecutionWithObs remains Uncertain(EvictedLedgerUnproven).
	unproven, err := cli.OnExecutionWithObs(
		k,
		"EX-UNPROVEN",
		Qty{Mantissa: 1, Scale: 0},
		Price{Mantissa: 10000, Scale: 2},
		&ObsBoundary{Epoch: 1, Seq: 1},
		130,
	)
	if err != nil {
		t.Fatalf("OnExecutionWithObs: %v", err)
	}
	if unproven.Kind != OutcomeUncertain || unproven.Reason != 0 {
		t.Fatalf("expected OutcomeUncertain(EvictedLedgerUnproven=0), got %+v", unproven)
	}
	if v, _ := cli.GetOrder(k); v.CumExecuted.Mantissa != 0 {
		t.Fatalf("expected CumExecuted=0 after unproven fill, got %+v", v)
	}

	// 2. Proven fresh fill via OnExecutionReport applies once.
	proven, err := cli.OnExecutionReport(ClientExecution{
		OrderKey:        k,
		ClOrdID:         "C-FRESH-1",
		VenueOrderID:    "V-FRESH-1",
		ExecID:          "EX-PROVEN-1",
		LastQty:         Qty{Mantissa: 1, Scale: 0},
		LastPx:          Price{Mantissa: 10000, Scale: 2},
		FreshnessProven: true,
		ObsBoundary:     &ObsBoundary{Epoch: 1, Seq: 2},
		TS:              140,
	})
	if err != nil {
		t.Fatalf("OnExecutionReport proven: %v", err)
	}
	if proven.Kind != OutcomeApplied {
		t.Fatalf("expected OutcomeApplied on proven fill, got %+v", proven)
	}
	if v, _ := cli.GetOrder(k); v.CumExecuted.Mantissa != 1 {
		t.Fatalf("expected CumExecuted=1 after proven fill, got %+v", v)
	}

	// 3. Duplicate submission of the same ExecID is deduplicated (applies once).
	dup, err := cli.OnExecutionReport(ClientExecution{
		OrderKey:        k,
		ClOrdID:         "C-FRESH-1",
		VenueOrderID:    "V-FRESH-1",
		ExecID:          "EX-PROVEN-1",
		LastQty:         Qty{Mantissa: 1, Scale: 0},
		LastPx:          Price{Mantissa: 10000, Scale: 2},
		FreshnessProven: true,
		ObsBoundary:     &ObsBoundary{Epoch: 1, Seq: 2},
		TS:              145,
	})
	if err != nil {
		t.Fatalf("OnExecutionReport duplicate: %v", err)
	}
	if dup.Kind != OutcomeIgnored {
		t.Fatalf("expected OutcomeIgnored on repeated ExecID, got %+v", dup)
	}
	if v, _ := cli.GetOrder(k); v.CumExecuted.Mantissa != 1 {
		t.Fatalf("expected CumExecuted=1 after duplicate fill, got %+v", v)
	}
}

func TestSendReplacePreservesTriStateTerms(t *testing.T) {
	// Issue #109 reproduction: three identical registries issuing Keep, Clear, and Set
	// for NewDisplayQty must produce distinct ApplyOutcome values under reflect.DeepEqual.
	runDisplayCase := func(upd QtyUpdate) ApplyOutcome {
		cli, err := NewClientRegistry(DefaultConfig(16))
		if err != nil {
			t.Fatalf("NewClientRegistry: %v", err)
		}
		defer cli.Close()

		newOut, err := cli.SendNew(ClientNewOrder{
			ClOrdID:        "RPL-109-1",
			InstrumentID:   "AAPL",
			Side:           SideBuy,
			OrdType:        OrdTypeLimit,
			TIF:            TIFGtc,
			TermPriceScale: 2,
			TermQtyScale:   0,
			Qty:            Qty{Mantissa: 10, Scale: 0},
			LimitPx:        &Price{Mantissa: 10000, Scale: 2},
			DisplayQty:     &Qty{Mantissa: 2, Scale: 0},
			MinQty:         &Qty{Mantissa: 1, Scale: 0},
			TS:             100,
		})
		if err != nil {
			t.Fatalf("SendNew: %v", err)
		}
		if _, err := cli.OnAckNew(newOut.OrderKey, "RPL-109-1", "V-109-1", 200); err != nil {
			t.Fatalf("OnAckNew: %v", err)
		}
		rplOut, err := cli.SendReplace(ClientSendReplace{
			ReqClOrdID:    "RPL-109-2",
			OrderKey:      newOut.OrderKey,
			NewQty:        Qty{Mantissa: 10, Scale: 0},
			NewDisplayQty: upd,
			TS:            300,
		})
		if err != nil {
			t.Fatalf("SendReplace: %v", err)
		}
		if rplOut.Kind != OutcomeApplied || len(rplOut.Outputs) != 1 {
			t.Fatalf("expected Applied with 1 output, got %+v", rplOut)
		}
		return rplOut
	}

	outKeep := runDisplayCase(QtyUpdate{})
	outClear := runDisplayCase(ClearQty())
	outSet := runDisplayCase(SetQty(Qty{Mantissa: 3, Scale: 0}))

	if reflect.DeepEqual(outKeep, outClear) {
		t.Fatalf("Keep and Clear SendReplace outcomes compared equal: %+v", outKeep)
	}
	if reflect.DeepEqual(outKeep, outSet) {
		t.Fatalf("Keep and Set SendReplace outcomes compared equal: %+v", outKeep)
	}
	if reflect.DeepEqual(outClear, outSet) {
		t.Fatalf("Clear and Set SendReplace outcomes compared equal: %+v", outClear)
	}

	rtKeep := outKeep.Outputs[0].ReplaceTerms
	rtClear := outClear.Outputs[0].ReplaceTerms
	rtSet := outSet.Outputs[0].ReplaceTerms
	if rtKeep == nil || rtClear == nil || rtSet == nil {
		t.Fatalf("expected non-nil ReplaceTerms on all SendReplace outputs")
	}
	if rtKeep.NewDisplayQty.Mode != FieldUpdateKeep {
		t.Fatalf("expected FieldUpdateKeep, got %+v", rtKeep.NewDisplayQty)
	}
	if rtClear.NewDisplayQty.Mode != FieldUpdateClear {
		t.Fatalf("expected FieldUpdateClear, got %+v", rtClear.NewDisplayQty)
	}
	if rtSet.NewDisplayQty.Mode != FieldUpdateSet || rtSet.NewDisplayQty.Value != (Qty{Mantissa: 3, Scale: 0}) {
		t.Fatalf("expected FieldUpdateSet(3), got %+v", rtSet.NewDisplayQty)
	}

	// Also verify tri-state preservation for NewMinQty, NewLimitPx, and NewExpireAt.
	cli, err := NewClientRegistry(DefaultConfig(16))
	if err != nil {
		t.Fatalf("NewClientRegistry: %v", err)
	}
	defer cli.Close()
	newOut, err := cli.SendNew(ClientNewOrder{
		ClOrdID:        "RPL-109-OPT",
		InstrumentID:   "AAPL",
		Side:           SideBuy,
		OrdType:        OrdTypeLimit,
		TIF:            TIFGtd,
		TermPriceScale: 2,
		TermQtyScale:   0,
		Qty:            Qty{Mantissa: 20, Scale: 0},
		LimitPx:        &Price{Mantissa: 10000, Scale: 2},
		MinQty:         &Qty{Mantissa: 5, Scale: 0},
		ExpireAt:       9000,
		TS:             100,
	})
	if err != nil {
		t.Fatalf("SendNew GTD: %v", err)
	}
	if _, err := cli.OnAckNew(newOut.OrderKey, "RPL-109-OPT", "V-109-OPT", 200); err != nil {
		t.Fatalf("OnAckNew GTD: %v", err)
	}
	rplOpt, err := cli.SendReplace(ClientSendReplace{
		ReqClOrdID:  "RPL-109-OPT-2",
		OrderKey:    newOut.OrderKey,
		NewQty:      Qty{Mantissa: 25, Scale: 0},
		NewLimitPx:  SetPrice(Price{Mantissa: 10150, Scale: 2}),
		NewMinQty:   ClearQty(),
		NewExpireAt: SetUint64(12000),
		TS:          300,
	})
	if err != nil {
		t.Fatalf("SendReplace GTD: %v", err)
	}
	rt := rplOpt.Outputs[0].ReplaceTerms
	if rt == nil {
		t.Fatalf("expected ReplaceTerms on GTD replace")
	}
	if rt.NewQty != (Qty{Mantissa: 25, Scale: 0}) {
		t.Fatalf("unexpected NewQty: %+v", rt.NewQty)
	}
	if rt.NewLimitPx.Mode != FieldUpdateSet || rt.NewLimitPx.Value != (Price{Mantissa: 10150, Scale: 2}) {
		t.Fatalf("unexpected NewLimitPx: %+v", rt.NewLimitPx)
	}
	if rt.NewStopPx.Mode != FieldUpdateKeep {
		t.Fatalf("expected NewStopPx Keep, got %+v", rt.NewStopPx)
	}
	if rt.NewMinQty.Mode != FieldUpdateClear {
		t.Fatalf("expected NewMinQty Clear, got %+v", rt.NewMinQty)
	}
	if rt.NewExpireAt.Mode != FieldUpdateSet || rt.NewExpireAt.Value != 12000 {
		t.Fatalf("unexpected NewExpireAt: %+v", rt.NewExpireAt)
	}
}

func TestOutputPayloadDecodingCompleteness(t *testing.T) {
	// 1. SendNewOrder: side, ord_type, tif, and arena-backed EventTerms.
	cli, err := NewClientRegistry(DefaultConfig(16))
	if err != nil {
		t.Fatalf("NewClientRegistry: %v", err)
	}
	defer cli.Close()

	sendOut, err := cli.SendNew(ClientNewOrder{
		ClOrdID:        "C-120-1",
		InstrumentID:   "AAPL",
		Side:           SideSell,
		OrdType:        OrdTypeLimit,
		TIF:            TIFGtd,
		ExecInst:       1, // PostOnly
		TermPriceScale: 2,
		TermQtyScale:   0,
		Qty:            Qty{Mantissa: 100, Scale: 0},
		LimitPx:        &Price{Mantissa: 15025, Scale: 2},
		DisplayQty:     &Qty{Mantissa: 20, Scale: 0},
		MinQty:         &Qty{Mantissa: 5, Scale: 0},
		ExpireAt:       99999,
		TS:             100,
	})
	if err != nil {
		t.Fatalf("SendNew: %v", err)
	}
	var sendEff *Output
	for i := range sendOut.Outputs {
		if sendOut.Outputs[i].Kind == OutputKindEffect && sendOut.Outputs[i].SubKind == EffectSendNewOrder {
			sendEff = &sendOut.Outputs[i]
			break
		}
	}
	if sendEff == nil {
		t.Fatalf("expected EffectSendNewOrder in %+v", sendOut.Outputs)
	}
	if sendEff.Side != SideSell || sendEff.OrdType != OrdTypeLimit || sendEff.TIF != TIFGtd {
		t.Fatalf("unexpected SendNewOrder side/type/tif: %d/%d/%d", sendEff.Side, sendEff.OrdType, sendEff.TIF)
	}
	et, ok := sendEff.EventTerms()
	if !ok {
		t.Fatalf("expected EventTerms on EffectSendNewOrder")
	}
	if et.OrdType != OrdTypeLimit || et.TIF != TIFGtd || et.ExecInst != 1 || et.OrderQty != (Qty{Mantissa: 100, Scale: 0}) {
		t.Fatalf("unexpected SendNewOrder EventTerms: %+v", et)
	}
	if et.LimitPx == nil || *et.LimitPx != (Price{Mantissa: 15025, Scale: 2}) {
		t.Fatalf("unexpected LimitPx: %+v", et.LimitPx)
	}
	if et.DisplayQty == nil || *et.DisplayQty != (Qty{Mantissa: 20, Scale: 0}) {
		t.Fatalf("unexpected DisplayQty: %+v", et.DisplayQty)
	}
	if et.MinQty == nil || *et.MinQty != (Qty{Mantissa: 5, Scale: 0}) {
		t.Fatalf("unexpected MinQty: %+v", et.MinQty)
	}
	if !et.HasExpireAt || et.ExpireAt != 99999 {
		t.Fatalf("unexpected ExpireAt: %v/%d", et.HasExpireAt, et.ExpireAt)
	}

	// 2. AnomalyOverfill (cum_qty + order_qty) and AnomalyGap (missing_qty).
	k := sendOut.OrderKey
	if _, err := cli.OnAckNew(k, "C-120-1", "V-120-1", 200); err != nil {
		t.Fatalf("OnAckNew: %v", err)
	}
	gapOut, err := cli.OnExecutionReport(ClientExecution{
		OrderKey:    k,
		ExecID:      "EX-GAP",
		LastQty:     Qty{Mantissa: 40, Scale: 0},
		LastPx:      Price{Mantissa: 15025, Scale: 2},
		ReportedCum: &Qty{Mantissa: 100, Scale: 0},
		TS:          300,
	})
	if err != nil {
		t.Fatalf("OnExecutionReport gap: %v", err)
	}
	var foundGap bool
	for _, o := range gapOut.Outputs {
		if o.Kind == OutputKindAnomaly && o.SubKind == AnomalyGap {
			foundGap = true
			if o.MissingQty != (Qty{Mantissa: 60, Scale: 0}) {
				t.Fatalf("expected MissingQty=60, got %+v", o.MissingQty)
			}
		}
	}
	if !foundGap {
		t.Fatalf("expected AnomalyGap in %+v", gapOut.Outputs)
	}

	overOut, err := cli.OnExecutionReport(ClientExecution{
		OrderKey: k,
		ExecID:   "EX-OVER",
		LastQty:  Qty{Mantissa: 110, Scale: 0},
		LastPx:   Price{Mantissa: 15025, Scale: 2},
		TS:       400,
	})
	if err != nil {
		t.Fatalf("OnExecutionReport overfill: %v", err)
	}
	var foundOverfill bool
	for _, o := range overOut.Outputs {
		if o.Kind == OutputKindAnomaly && o.SubKind == AnomalyOverfill {
			foundOverfill = true
			if o.CumQty != (Qty{Mantissa: 150, Scale: 0}) || o.OrderQty != (Qty{Mantissa: 100, Scale: 0}) {
				t.Fatalf("expected Overfill cum=150 order=100, got cum=%+v order=%+v", o.CumQty, o.OrderQty)
			}
		}
	}
	if !foundOverfill {
		t.Fatalf("expected AnomalyOverfill in %+v", overOut.Outputs)
	}

	// 3. AnomalyUnknownExecInst (unknown bits).
	snapOut, err := cli.AdoptOrder(ClientAdoptOrder{
		ClOrdID:      "C-120-UNK",
		VenueOrderID: "V-120-UNK",
		InstrumentID: "AAPL",
		Snapshot: OrderSnapshot{
			Side:     SideBuy,
			OrdType:  OrdTypeLimit,
			TIF:      TIFGtc,
			Ack:      AckAcknowledged,
			Closure:  ClosureOpen,
			OrderQty: Qty{Mantissa: 10, Scale: 0},
			LimitPx:  &Price{Mantissa: 10000, Scale: 2},
			ExecInst: 1 << 10,
		},
		TS: 500,
	})
	if err != nil {
		t.Fatalf("AdoptOrder unknown exec_inst: %v", err)
	}
	var foundUnknownExecInst bool
	for _, o := range snapOut.Outputs {
		if o.Kind == OutputKindAnomaly && o.SubKind == AnomalyUnknownExecInst {
			foundUnknownExecInst = true
			if o.UnknownExecInst != (1 << 10) {
				t.Fatalf("expected UnknownExecInst=0x%x, got 0x%x", 1<<10, o.UnknownExecInst)
			}
		}
	}
	if !foundUnknownExecInst {
		t.Fatalf("expected AnomalyUnknownExecInst in %+v", snapOut.Outputs)
	}

	// 4. Venue: NotifyRequestStaged ReqKind + EmitExecReport EventTerms on Replaced & Restated.
	reg, err := NewVenueRegistry(DefaultConfig(16))
	if err != nil {
		t.Fatalf("NewVenueRegistry: %v", err)
	}
	defer reg.Close()

	vNew, err := reg.ClientNewOrder(VenueNewOrder{
		ClOrdID:        "V-120-1",
		ReportExecID:   "VR-0",
		InstrumentID:   "AAPL",
		Side:           SideBuy,
		OrdType:        OrdTypeLimit,
		TIF:            TIFGtc,
		ExecInst:       1,
		TermPriceScale: 2,
		TermQtyScale:   0,
		Qty:            Qty{Mantissa: 100, Scale: 0},
		LimitPx:        &Price{Mantissa: 10000, Scale: 2},
		DisplayQty:     &Qty{Mantissa: 10, Scale: 0},
		TS:             100,
	})
	if err != nil {
		t.Fatalf("ClientNewOrder: %v", err)
	}
	vk := vNew.OrderKey
	if _, err := reg.EngineAcceptNew(vk, "VR-1", "VID-120-1", 200); err != nil {
		t.Fatalf("EngineAcceptNew: %v", err)
	}

	rplStage, err := reg.ClientReplaceRequest(VenueReplaceRequest{
		ClOrdID:       "V-120-R1",
		OrigClOrdID:   "V-120-1",
		ReportExecID:  "VR-2",
		NewQty:        Qty{Mantissa: 80, Scale: 0},
		NewLimitPx:    SetPrice(Price{Mantissa: 10100, Scale: 2}),
		NewDisplayQty: ClearQty(),
		TS:            300,
	})
	if err != nil {
		t.Fatalf("ClientReplaceRequest: %v", err)
	}
	var stagedReplace bool
	for _, o := range rplStage.Outputs {
		if o.Kind == OutputKindNotification && o.SubKind == NotifyRequestStaged {
			stagedReplace = true
			if o.ReqKind != RequestKindReplace {
				t.Fatalf("expected RequestKindReplace, got %d", o.ReqKind)
			}
		}
	}
	if !stagedReplace {
		t.Fatalf("expected NotifyRequestStaged(Replace) in %+v", rplStage.Outputs)
	}

	rplAcc, err := reg.EngineAcceptReplace(vk, "VR-3", "V-120-R1", "", 400)
	if err != nil {
		t.Fatalf("EngineAcceptReplace: %v", err)
	}
	etRpl, ok := rplAcc.Outputs[0].EventTerms()
	if !ok {
		t.Fatalf("expected EventTerms on Replaced EmitExecReport")
	}
	if etRpl.OrderQty != (Qty{Mantissa: 80, Scale: 0}) || etRpl.LimitPx == nil || *etRpl.LimitPx != (Price{Mantissa: 10100, Scale: 2}) || etRpl.DisplayQty != nil {
		t.Fatalf("unexpected Replaced EventTerms: %+v", etRpl)
	}

	// Trailing stop order to verify Restated EmitExecReport EventTerms.
	tsNew, err := reg.ClientNewOrder(VenueNewOrder{
		ClOrdID:        "V-120-TS",
		ReportExecID:   "VR-TS-0",
		InstrumentID:   "AAPL",
		Side:           SideSell,
		OrdType:        OrdTypeTrailingStop,
		TIF:            TIFGtc,
		TermPriceScale: 2,
		TermQtyScale:   0,
		Qty:            Qty{Mantissa: 50, Scale: 0},
		StopPx:         &Price{Mantissa: 9800, Scale: 2},
		PriceSpec: PriceSpec{
			Kind:            PriceSpecTrail,
			TrailOffsetKind: TrailOffsetAbsolute,
			OffsetPx:        &Price{Mantissa: 200, Scale: 2},
		},
		TS: 410,
	})
	if err != nil {
		t.Fatalf("ClientNewOrder trailing stop: %v", err)
	}
	if _, err := reg.EngineAcceptNew(tsNew.OrderKey, "VR-TS-1", "VID-TS-1", 420); err != nil {
		t.Fatalf("EngineAcceptNew trailing stop: %v", err)
	}
	restateOut, err := reg.EngineRestate(tsNew.OrderKey, "VR-TS-2", RestateRepricing, 1, Price{Mantissa: 9950, Scale: 2}, 500)
	if err != nil {
		t.Fatalf("EngineRestate: %v", err)
	}
	etRes, ok := restateOut.Outputs[0].EventTerms()
	if !ok {
		t.Fatalf("expected EventTerms on Restated EmitExecReport")
	}
	if etRes.StopPx == nil || *etRes.StopPx != (Price{Mantissa: 9950, Scale: 2}) {
		t.Fatalf("unexpected Restated EventTerms: %+v", etRes)
	}

	cxlStage, err := reg.ClientCancelRequest("V-120-C1", "V-120-R1", "VR-5", 600)
	if err != nil {
		t.Fatalf("ClientCancelRequest: %v", err)
	}
	var stagedCancel bool
	for _, o := range cxlStage.Outputs {
		if o.Kind == OutputKindNotification && o.SubKind == NotifyRequestStaged {
			stagedCancel = true
			if o.ReqKind != RequestKindCancel {
				t.Fatalf("expected RequestKindCancel, got %d", o.ReqKind)
			}
		}
	}
	if !stagedCancel {
		t.Fatalf("expected NotifyRequestStaged(Cancel) in %+v", cxlStage.Outputs)
	}

	// 5. OrderView newly-exposed fields.
	view, err := reg.GetOrder(vk)
	if err != nil {
		t.Fatalf("GetOrder: %v", err)
	}
	if view.OrderKey != vk {
		t.Fatalf("expected OrderKey=%d, got %d", vk, view.OrderKey)
	}
	if view.TermPriceScale != 2 || view.TermQtyScale != 0 {
		t.Fatalf("unexpected term scales: %d/%d", view.TermPriceScale, view.TermQtyScale)
	}
	if view.AcceptedPriceScale != 2 || view.AcceptedQtyScale != 0 {
		t.Fatalf("unexpected accepted scales: %d/%d", view.AcceptedPriceScale, view.AcceptedQtyScale)
	}
	if view.AcctPriceScale != 2 || view.AcctQtyScale != 0 {
		t.Fatalf("unexpected acct scales: %d/%d", view.AcctPriceScale, view.AcctQtyScale)
	}
	if view.ExecInst != 1 {
		t.Fatalf("expected ExecInst=1, got %d", view.ExecInst)
	}
	if view.LedgerRemainingShare == 0 || view.SeenReportsRemaining == 0 {
		t.Fatalf("expected positive remaining capacities, got ledger=%d seen=%d", view.LedgerRemainingShare, view.SeenReportsRemaining)
	}
	if view.HistoryIncomplete || view.ClosureSource != 0 {
		t.Fatalf("unexpected HistoryIncomplete=%v ClosureSource=%d", view.HistoryIncomplete, view.ClosureSource)
	}
}

func TestIssue129EmitExecReportTermsAndJSON(t *testing.T) {
	// 1. Venue EmitExecReport populates OrdType/TIF from EventTerms and marshals JSON accurately.
	reg, err := NewVenueRegistry(DefaultConfig(16))
	if err != nil {
		t.Fatalf("NewVenueRegistry: %v", err)
	}
	defer reg.Close()

	newRes, err := reg.ClientNewOrder(VenueNewOrder{
		ClOrdID:        "V-129-1",
		ReportExecID:   "R-129-0",
		InstrumentID:   "AAPL",
		Side:           SideSell,
		OrdType:        OrdTypeLimit,
		TIF:            TIFGtc,
		TermPriceScale: 2,
		TermQtyScale:   0,
		Qty:            Qty{Mantissa: 50, Scale: 0},
		LimitPx:        &Price{Mantissa: 10150, Scale: 2},
		TS:             100,
	})
	if err != nil {
		t.Fatalf("ClientNewOrder: %v", err)
	}
	accRes, err := reg.EngineAcceptNew(newRes.OrderKey, "E-129-1", "VO-129-1", 101)
	if err != nil {
		t.Fatalf("EngineAcceptNew: %v", err)
	}
	var execOut *Output
	for i := range accRes.Outputs {
		if accRes.Outputs[i].Kind == OutputKindEffect && accRes.Outputs[i].SubKind == EffectEmitExecReport {
			execOut = &accRes.Outputs[i]
			break
		}
	}
	if execOut == nil {
		t.Fatalf("expected EffectEmitExecReport in %+v", accRes.Outputs)
	}
	if execOut.OrdType != OrdTypeLimit || execOut.TIF != TIFGtc {
		t.Fatalf("expected EmitExecReport OrdType=%d TIF=%d, got %d/%d",
			OrdTypeLimit, TIFGtc, execOut.OrdType, execOut.TIF)
	}
	et, ok := execOut.EventTerms()
	if !ok {
		t.Fatalf("expected EventTerms on EmitExecReport")
	}
	if et.OrdType != execOut.OrdType || et.TIF != execOut.TIF {
		t.Fatalf("EventTerms (%d/%d) disagree with flat fields (%d/%d)",
			et.OrdType, et.TIF, execOut.OrdType, execOut.TIF)
	}

	rawExecJSON, err := json.Marshal(*execOut)
	if err != nil {
		t.Fatalf("json.Marshal(EmitExecReport): %v", err)
	}
	var execMap map[string]any
	if err := json.Unmarshal(rawExecJSON, &execMap); err != nil {
		t.Fatalf("json.Unmarshal(EmitExecReport): %v", err)
	}
	if _, hasSide := execMap["Side"]; hasSide {
		t.Fatalf("EmitExecReport JSON should omit Side, got %s", string(rawExecJSON))
	}
	if got := execMap["OrdType"]; got != float64(OrdTypeLimit) {
		t.Fatalf("EmitExecReport JSON OrdType=%v, want %d (%s)", got, OrdTypeLimit, string(rawExecJSON))
	}
	if got := execMap["TIF"]; got != float64(TIFGtc) {
		t.Fatalf("EmitExecReport JSON TIF=%v, want %d (%s)", got, TIFGtc, string(rawExecJSON))
	}
	etMap, ok := execMap["EventTerms"].(map[string]any)
	if !ok {
		t.Fatalf("EmitExecReport JSON missing EventTerms object: %s", string(rawExecJSON))
	}
	if got := etMap["OrdType"]; got != float64(OrdTypeLimit) {
		t.Fatalf("EmitExecReport JSON EventTerms.OrdType=%v, want %d", got, OrdTypeLimit)
	}
	if got := etMap["TIF"]; got != float64(TIFGtc) {
		t.Fatalf("EmitExecReport JSON EventTerms.TIF=%v, want %d", got, TIFGtc)
	}

	// 2. Client SendNewOrder marshals Side, OrdType, TIF, and EventTerms; SendCancelRequest omits them.
	cli, err := NewClientRegistry(DefaultConfig(16))
	if err != nil {
		t.Fatalf("NewClientRegistry: %v", err)
	}
	defer cli.Close()

	sendRes, err := cli.SendNew(ClientNewOrder{
		ClOrdID:        "C-129-1",
		InstrumentID:   "AAPL",
		Side:           SideBuy, // zero enum value: must still be emitted for SendNewOrder
		OrdType:        OrdTypeLimit,
		TIF:            TIFGtd,
		TermPriceScale: 2,
		TermQtyScale:   0,
		Qty:            Qty{Mantissa: 10, Scale: 0},
		LimitPx:        &Price{Mantissa: 10000, Scale: 2},
		ExpireAt:       5000,
		TS:             200,
	})
	if err != nil {
		t.Fatalf("SendNew: %v", err)
	}
	var sendOut *Output
	for i := range sendRes.Outputs {
		if sendRes.Outputs[i].Kind == OutputKindEffect && sendRes.Outputs[i].SubKind == EffectSendNewOrder {
			sendOut = &sendRes.Outputs[i]
			break
		}
	}
	if sendOut == nil {
		t.Fatalf("expected EffectSendNewOrder")
	}
	rawSendJSON, err := json.Marshal(*sendOut)
	if err != nil {
		t.Fatalf("json.Marshal(SendNewOrder): %v", err)
	}
	var sendMap map[string]any
	if err := json.Unmarshal(rawSendJSON, &sendMap); err != nil {
		t.Fatalf("json.Unmarshal(SendNewOrder): %v", err)
	}
	if got, exists := sendMap["Side"]; !exists || got != float64(SideBuy) {
		t.Fatalf("SendNewOrder JSON Side=%v (exists=%v), want %d", got, exists, SideBuy)
	}
	if got := sendMap["OrdType"]; got != float64(OrdTypeLimit) {
		t.Fatalf("SendNewOrder JSON OrdType=%v, want %d", got, OrdTypeLimit)
	}
	if got := sendMap["TIF"]; got != float64(TIFGtd) {
		t.Fatalf("SendNewOrder JSON TIF=%v, want %d", got, TIFGtd)
	}
	if _, ok := sendMap["EventTerms"].(map[string]any); !ok {
		t.Fatalf("SendNewOrder JSON missing EventTerms: %s", string(rawSendJSON))
	}

	if _, err := cli.OnAckNew(sendRes.OrderKey, "C-129-1", "VO-C129-1", 201); err != nil {
		t.Fatalf("OnAckNew: %v", err)
	}
	cxlRes, err := cli.SendCancel("C-129-CXL", sendRes.OrderKey, 202)
	if err != nil {
		t.Fatalf("SendCancel: %v", err)
	}
	var cxlOut *Output
	for i := range cxlRes.Outputs {
		if cxlRes.Outputs[i].Kind == OutputKindEffect && cxlRes.Outputs[i].SubKind == EffectSendCancelRequest {
			cxlOut = &cxlRes.Outputs[i]
			break
		}
	}
	if cxlOut == nil {
		t.Fatalf("expected EffectSendCancelRequest")
	}
	rawCxlJSON, err := json.Marshal(*cxlOut)
	if err != nil {
		t.Fatalf("json.Marshal(SendCancelRequest): %v", err)
	}
	var cxlMap map[string]any
	if err := json.Unmarshal(rawCxlJSON, &cxlMap); err != nil {
		t.Fatalf("json.Unmarshal(SendCancelRequest): %v", err)
	}
	for _, field := range []string{"Side", "OrdType", "TIF", "EventTerms"} {
		if _, exists := cxlMap[field]; exists {
			t.Fatalf("SendCancelRequest JSON should omit %s, got %s", field, string(rawCxlJSON))
		}
	}
}

func TestIssue169OnCanceledReport(t *testing.T) {
	cli, err := NewClientRegistry(DefaultConfig(16))
	if err != nil {
		t.Fatalf("NewClientRegistry: %v", err)
	}
	defer cli.Close()

	px := Price{Mantissa: 10000, Scale: 2}
	newRes, err := cli.SendNew(ClientNewOrder{
		ClOrdID:        "C-169-CXL",
		InstrumentID:   "AAPL",
		Side:           SideBuy,
		OrdType:        OrdTypeLimit,
		TIF:            TIFGtc,
		TermPriceScale: 2,
		TermQtyScale:   0,
		Qty:            Qty{Mantissa: 100, Scale: 0},
		LimitPx:        &px,
		TS:             100,
	})
	if err != nil {
		t.Fatalf("SendNew: %v", err)
	}
	key := newRes.OrderKey
	if _, err := cli.OnAckNew(key, "C-169-CXL", "VO-169-CXL", 200); err != nil {
		t.Fatalf("OnAckNew: %v", err)
	}

	// Broker filled 40 of 100 (report lost) and canceled the rest with CumQty=40, LeavesQty=0, AvgPx=100.00.
	repCum := Qty{Mantissa: 40, Scale: 0}
	repLeaves := Qty{Mantissa: 0, Scale: 0}
	repAvg := Price{Mantissa: 10000, Scale: 2}
	obs := ObsBoundary{Epoch: 1, Seq: 10}
	cxlRes, err := cli.OnCanceledReport(ClientCanceled{
		OrderKey:       key,
		ClOrdID:        "C-169-CXL",
		VenueOrderID:   "VO-169-CXL",
		ReportedCum:    &repCum,
		ReportedLeaves: &repLeaves,
		ReportedAvgPx:  &repAvg,
		ObsBoundary:    &obs,
		TS:             300,
	})
	if err != nil {
		t.Fatalf("OnCanceledReport: %v", err)
	}
	if cxlRes.Kind != OutcomeApplied {
		t.Fatalf("expected OutcomeApplied, got %v", cxlRes.Kind)
	}

	var sawClosed, sawGap bool
	for _, o := range cxlRes.Outputs {
		if o.Kind == OutputKindNotification && o.SubKind == NotifyOrderClosed {
			sawClosed = true
		}
		if o.Kind == OutputKindAnomaly && o.SubKind == AnomalyGap {
			sawGap = true
		}
	}
	if !sawClosed || !sawGap {
		t.Fatalf("expected OrderClosed and Gap outputs, got %+v", cxlRes.Outputs)
	}

	view, err := cli.GetOrder(key)
	if err != nil {
		t.Fatalf("GetOrder: %v", err)
	}
	if view.CumReported != repCum {
		t.Fatalf("expected CumReported=%+v, got %+v", repCum, view.CumReported)
	}
	if view.CumExecuted.Mantissa != 0 {
		t.Fatalf("expected CumExecuted=0 (missed fill), got %+v", view.CumExecuted)
	}
}

func TestIssue169ZeroAllocFullReportPaths(t *testing.T) {
	cli, err := NewClientRegistry(DefaultConfig(16))
	if err != nil {
		t.Fatalf("NewClientRegistry: %v", err)
	}
	defer cli.Close()

	px := Price{Mantissa: 10000, Scale: 2}
	newRes, err := cli.SendNew(ClientNewOrder{
		ClOrdID:        "C-169-PERF",
		InstrumentID:   "AAPL",
		Side:           SideBuy,
		OrdType:        OrdTypeLimit,
		TIF:            TIFGtc,
		TermPriceScale: 2,
		TermQtyScale:   0,
		Qty:            Qty{Mantissa: 100, Scale: 0},
		LimitPx:        &px,
		TS:             100,
	})
	if err != nil {
		t.Fatalf("SendNew: %v", err)
	}
	key := newRes.OrderKey
	if _, err := cli.OnAckNew(key, "C-169-PERF", "VO-169-PERF", 200); err != nil {
		t.Fatalf("OnAckNew: %v", err)
	}

	repCum := Qty{Mantissa: 40, Scale: 0}
	repLeaves := Qty{Mantissa: 60, Scale: 0}
	req := ClientExecution{
		OrderKey:          key,
		ClOrdID:           "C-169-PERF",
		VenueOrderID:      "VO-169-PERF",
		ExecID:            "E-169-1",
		LastQty:           Qty{Mantissa: 40, Scale: 0},
		LastPx:            px,
		ReportedCum:       &repCum,
		ReportedLeaves:    &repLeaves,
		AliasSegment:      "SEG-1",
		ReportedStatus:    '1',
		HasReportedStatus: true,
		TS:                300,
	}
	if _, err := cli.OnExecutionReport(req); err != nil {
		t.Fatalf("OnExecutionReport initial: %v", err)
	}

	// Duplicate OnExecutionReport with all 4 IDs <= 64 bytes must perform 0 Go heap allocations.
	allocs := testing.AllocsPerRun(50, func() {
		out, err := cli.OnExecutionReport(req)
		if err != nil {
			t.Fatalf("OnExecutionReport dup: %v", err)
		}
		if out.Kind != OutcomeIgnored {
			t.Fatalf("expected OutcomeIgnored for duplicate exec_id, got %v", out.Kind)
		}
	})
	if allocs != 0 {
		t.Fatalf("expected 0 allocs/op for duplicate OnExecutionReport, got %.1f", allocs)
	}

	// Exercise the other 4-ID scratch-slot paths (OnReplaced, OnTradeCorrect, OnTradeCancel, OnOrderSnapshot).
	if _, err := cli.SendReplace(ClientSendReplace{
		ReqClOrdID: "C-169-RPL",
		OrderKey:   key,
		NewQty:     Qty{Mantissa: 90, Scale: 0},
		TS:         310,
	}); err != nil {
		t.Fatalf("SendReplace: %v", err)
	}
	if _, err := cli.OnReplaced(ClientReplaced{
		OrderKey:        key,
		ClOrdID:         "C-169-RPL",
		VenueOrderID:    "VO-169-PERF",
		ReqClOrdID:      "C-169-RPL",
		NewVenueOrderID: "VO-169-PERF-2",
		NewQty:          Qty{Mantissa: 90, Scale: 0},
		TS:              320,
	}); err != nil {
		t.Fatalf("OnReplaced: %v", err)
	}
	if _, err := cli.OnTradeCorrect(ClientTradeCorrect{
		OrderKey:     key,
		ClOrdID:      "C-169-RPL",
		VenueOrderID: "VO-169-PERF-2",
		ExecID:       "E-169-CORR",
		ExecRefID:    "E-169-1",
		NewQty:       Qty{Mantissa: 35, Scale: 0},
		NewPx:        px,
		TS:           330,
	}); err != nil {
		t.Fatalf("OnTradeCorrect: %v", err)
	}
	if _, err := cli.OnTradeCancel(ClientTradeCancel{
		OrderKey:     key,
		ClOrdID:      "C-169-RPL",
		VenueOrderID: "VO-169-PERF-2",
		ExecID:       "E-169-BUST",
		ExecRefID:    "E-169-1",
		TS:           340,
	}); err != nil {
		t.Fatalf("OnTradeCancel: %v", err)
	}
	snap, err := cli.ExportOrder(key)
	if err != nil {
		t.Fatalf("ExportOrder: %v", err)
	}
	if _, err := cli.OnOrderSnapshot(ClientOrderSnapshot{
		OrderKey:             key,
		ClOrdID:              "C-169-RPL",
		VenueOrderID:         "VO-169-PERF-2",
		Snapshot:             snap,
		Authoritative:        true,
		ResolvedCancelReqID:  "NOOP-CXL",
		ResolvedReplaceReqID: "NOOP-RPL",
		TS:                   350,
	}); err != nil {
		t.Fatalf("OnOrderSnapshot: %v", err)
	}
}

func TestIssue167DefaultConfigReplaceChurn(t *testing.T) {
	const maxOrders = 64
	cfg := DefaultConfig(maxOrders)
	if cfg.MaxAliases != maxOrders*7 {
		t.Fatalf("expected DefaultConfig(%d).MaxAliases=%d, got %d", maxOrders, maxOrders*7, cfg.MaxAliases)
	}
	capped := DefaultConfig(16_777_216)
	if capped.MaxAliases != 67_108_864 {
		t.Fatalf("expected capped MaxAliases=67108864, got %d", capped.MaxAliases)
	}

	reg, err := NewVenueRegistry(cfg)
	if err != nil {
		t.Fatalf("NewVenueRegistry: %v", err)
	}
	defer reg.Close()

	keys := make([]uint64, maxOrders)
	activeCl := make([]string, maxOrders)
	px := Price{Mantissa: 10000, Scale: 2}
	var ts uint64 = 1

	for i := 0; i < maxOrders; i++ {
		clID := fmt.Sprintf("CHURN-%d-0", i)
		out, err := reg.ClientNewOrder(VenueNewOrder{
			ClOrdID:        clID,
			ReportExecID:   fmt.Sprintf("R-NEW-%d", i),
			InstrumentID:   "AAPL",
			Side:           SideBuy,
			OrdType:        OrdTypeLimit,
			TIF:            TIFGtc,
			TermPriceScale: 2,
			TermQtyScale:   0,
			Qty:            Qty{Mantissa: 100, Scale: 0},
			LimitPx:        &px,
			TS:             ts,
		})
		if err != nil {
			t.Fatalf("ClientNewOrder[%d]: %v", i, err)
		}
		if out.Kind != OutcomeApplied {
			t.Fatalf("ClientNewOrder[%d] expected Applied, got %v", i, out.Kind)
		}
		ts++
		keys[i] = out.OrderKey
		activeCl[i] = clID

		acc, err := reg.EngineAcceptNew(keys[i], fmt.Sprintf("E-ACC-%d", i), fmt.Sprintf("VO-%d", i), ts)
		if err != nil {
			t.Fatalf("EngineAcceptNew[%d]: %v", i, err)
		}
		if acc.Kind != OutcomeApplied {
			t.Fatalf("EngineAcceptNew[%d] expected Applied, got %v", i, acc.Kind)
		}
		ts++
	}

	// Run 8 full replace cycles across all maxOrders live orders without exhausting the alias index.
	for cycle := 1; cycle <= 8; cycle++ {
		for i := 0; i < maxOrders; i++ {
			nextCl := fmt.Sprintf("CHURN-%d-%d", i, cycle)
			rep, err := reg.ClientReplaceRequest(VenueReplaceRequest{
				ClOrdID:      nextCl,
				OrigClOrdID:  activeCl[i],
				ReportExecID: fmt.Sprintf("R-REP-%d-%d", i, cycle),
				NewQty:       Qty{Mantissa: int64(100 + cycle), Scale: 0},
				TS:           ts,
			})
			if err != nil {
				t.Fatalf("cycle %d order %d ClientReplaceRequest: %v", cycle, i, err)
			}
			if rep.Kind != OutcomeApplied {
				t.Fatalf("cycle %d order %d ClientReplaceRequest expected Applied, got %v", cycle, i, rep.Kind)
			}
			ts++

			acc, err := reg.EngineAcceptReplace(keys[i], fmt.Sprintf("E-REP-%d-%d", i, cycle), nextCl, "", ts)
			if err != nil {
				t.Fatalf("cycle %d order %d EngineAcceptReplace: %v", cycle, i, err)
			}
			if acc.Kind != OutcomeApplied {
				t.Fatalf("cycle %d order %d EngineAcceptReplace expected Applied, got %v", cycle, i, acc.Kind)
			}
			ts++
			activeCl[i] = nextCl
		}
	}
}
