# `ordstate-go`

Idiomatic Go bindings for `ordstate` over the frozen C ABI `1.0` (`ordstate.h` + `libordstate`).

## Supported API Surface

`ordstate-go` covers the full order lifecycle for both registries with decoded `Output` payloads:

- **`VenueRegistry`**: `ClientNewOrder`, `EngineAcceptNew`, `EngineRejectNew`, `EngineFill`, `EngineBust`, `EngineCorrect`, `ClientCancelRequest`, `EngineAcceptCancel`, `EngineRejectCancel`, `ClientReplaceRequest` (tri-state `FieldUpdate` terms), `EngineAcceptReplace`, `EngineRejectReplace`, `EngineTriggerStop`, `EngineRestate`, `EngineExpire`, `VenueTimer`, `PurgeOrder`, `GetOrder`, `IterOrders`, `ConfigDigest`, `LastRecord`, `ReplayRecord`.
- **`ClientRegistry`**: `SendNew`, `OnAckNew`, `OnRejectNew`, `OnExecution`, `OnExecutionReport`, `SendCancel`, `OnCanceled`, `OnCanceledReport`, `SendReplace` (tri-state `FieldUpdate` terms), `OnReplaced`, `OnExpired`, `OnCancelReject`, `OnRestated`, `OnTradeCancel`, `OnTradeCorrect`, `ClientTimer`, `SendFailed`, `SendAmbiguous`, `OrderNotFound`, `OnOrderSnapshot`, `AdoptOrder`, `ExportOrder`, `PurgeOrder`, `GetOrder`, `IterOrders`, `ConfigDigest`, `LastRecord`, `ReplayRecord`.

*(Venue-side cross-process snapshot migration `VenueRegistry.ExportOrder` / `ImportOrder` is currently C-ABI/Rust/Python only.)*

## Prerequisites

`ordstate-go` links against `libordstate` via `pkg-config` (`ordstate.pc`). You can either:

1. **Download a prebuilt archive** from [GitHub Releases](https://github.com/joaquinbejar/ordstate/releases) (`ordstate-abi1.0-v1.4.0-<target>.tar.gz`) and generate `ordstate.pc` from [`ordstate.pc.in`](ordstate.pc.in), or
2. **Build from source** in this repository:

```bash
cargo build --release -p ordstate-ffi
ROOT="$(pwd)"
sed -e "s|@PREFIX@|$ROOT|g" \
    -e "s|@INCLUDEDIR@|$ROOT/ordstate-ffi/include|g" \
    -e "s|@LIBDIR@|$ROOT/target/release|g" \
    ordstate-go/ordstate.pc.in > ordstate-go/ordstate.pc
cd ordstate-go
PKG_CONFIG_PATH="$(pwd)" go test -v -race ./...
```

## Quickstart

```go
package main

import (
	"fmt"
	ordstate "github.com/joaquinbejar/ordstate/ordstate-go"
)

func main() {
	cfg := ordstate.DefaultConfig(64)
	reg, err := ordstate.NewVenueRegistry(cfg)
	if err != nil {
		panic(err)
	}
	defer reg.Close()

	out, err := reg.ClientNewOrder(ordstate.VenueNewOrder{
		ClOrdID:        "ORD-1",
		ReportExecID:   "R-0",
		InstrumentID:   "AAPL",
		Side:           ordstate.SideBuy,
		OrdType:        ordstate.OrdTypeLimit,
		TIF:            ordstate.TIFGtc,
		TermPriceScale: 2,
		TermQtyScale:   0,
		Qty:            ordstate.Qty{Mantissa: 100, Scale: 0},
		LimitPx:        &ordstate.Price{Mantissa: 10125, Scale: 2},
		TS:             1_000,
	})
	if err != nil {
		panic(err)
	}
	_, _ = reg.EngineAcceptNew(out.OrderKey, "E-1", "VID-1", 2_000)
	_, _ = reg.EngineFill(out.OrderKey, "F-1", ordstate.Qty{Mantissa: 40, Scale: 0}, ordstate.Price{Mantissa: 10120, Scale: 2}, 3_000)

	view, _ := reg.GetOrder(out.OrderKey)
	fmt.Printf("status=%d cum=%d leaves=%d\n", view.OrdStatus, view.CumExecuted.Mantissa, view.LeavesQty.Mantissa)
}
```
