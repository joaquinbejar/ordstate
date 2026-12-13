"""Type stubs for the native `ordstate._ordstate` extension."""

from typing import Any, Optional, Union

__version__: str

class _ClearType:
    def __repr__(self) -> str: ...
    def __copy__(self) -> _ClearType: ...
    def __deepcopy__(self, memo: Any) -> _ClearType: ...
    def __reduce__(self) -> str: ...

CLEAR: _ClearType

class Price:
    raw: int
    scale: int
    def __init__(self, raw: int, scale: int) -> None: ...
    @staticmethod
    def from_str(s: str) -> Price: ...
    def to_decimal_str(self) -> str: ...
    def __str__(self) -> str: ...
    def __repr__(self) -> str: ...
    def __eq__(self, other: object) -> bool: ...
    def __hash__(self) -> int: ...
    def __getnewargs__(self) -> tuple[int, int]: ...
    def __reduce__(self) -> tuple[type[Price], tuple[int, int]]: ...
    def __copy__(self) -> Price: ...
    def __deepcopy__(self, memo: Any) -> Price: ...

class Qty:
    raw: int
    scale: int
    def __init__(self, raw: int, scale: int) -> None: ...
    @staticmethod
    def from_str(s: str) -> Qty: ...
    def to_decimal_str(self) -> str: ...
    def __str__(self) -> str: ...
    def __repr__(self) -> str: ...
    def __eq__(self, other: object) -> bool: ...
    def __hash__(self) -> int: ...
    def __getnewargs__(self) -> tuple[int, int]: ...
    def __reduce__(self) -> tuple[type[Qty], tuple[int, int]]: ...
    def __copy__(self) -> Qty: ...
    def __deepcopy__(self, memo: Any) -> Qty: ...

class RegistryConfig:
    max_orders: int
    max_aliases: int
    max_ledger_entries: int
    def __init__(
        self,
        max_orders: int = 64,
        max_aliases: Optional[int] = None,
        max_aliases_per_order: int = 4,
        max_ledger_entries: Optional[int] = None,
        max_execs_per_order: int = 16,
        max_seen_reports: Optional[int] = None,
        allow_venue_ledger_eviction: bool = False,
        emit_pending_cancel_report: bool = False,
        hash_seed: Optional[bytes] = None,
    ) -> None: ...

class OrderView:
    ord_status: str
    ack: str
    closure: str
    side: str
    ord_type: str
    tif: str
    is_triggered: bool
    exec_inst: int
    order_qty: Qty
    limit_px: Optional[Price]
    stop_px: Optional[Price]
    display_qty: Optional[Qty]
    min_qty: Optional[Qty]
    price_spec: Optional[dict[str, Any]]
    cum_executed: Qty
    cum_accounted: Qty
    cum_reported: Qty
    leaves_qty: Qty
    avg_px: Optional[Price]
    expire_at: Optional[int]
    deadline_rev: int
    needs_reconciliation: bool
    history_incomplete: bool
    has_pending_cancel: bool
    has_pending_replace: bool
    user_data: int
    term_price_scale: int
    term_qty_scale: int

class ObsBoundary:
    epoch: int
    seq: int
    def __init__(self, epoch: int, seq: int) -> None: ...
    def __repr__(self) -> str: ...
    def __eq__(self, other: object) -> bool: ...
    def __hash__(self) -> int: ...
    def __copy__(self) -> ObsBoundary: ...
    def __deepcopy__(self, memo: Any) -> ObsBoundary: ...
    def __reduce__(self) -> tuple[Any, tuple[int, int]]: ...

ObsBoundaryInput = Union[ObsBoundary, tuple[int, int]]

class OrderSnapshot:
    side: str
    ord_type: str
    tif: str
    ack: str
    closure: str
    is_triggered: bool
    exec_inst: int
    order_qty: Qty
    cum_qty: Qty
    leaves_qty: Optional[Qty]
    limit_px: Optional[Price]
    stop_px: Optional[Price]
    display_qty: Optional[Qty]
    min_qty: Optional[Qty]
    avg_px: Optional[Price]
    reported_status: Optional[str]
    expire_at: Optional[int]
    price_spec: Optional[dict[str, Any]]
    obs_boundary: Optional[ObsBoundary]
    def __init__(
        self,
        side: str,
        ord_type: str,
        tif: str,
        order_qty: Qty,
        cum_qty: Qty,
        ack: str = "acknowledged",
        closure: str = "open",
        is_triggered: bool = False,
        exec_inst: int = 0,
        limit_px: Optional[Price] = None,
        stop_px: Optional[Price] = None,
        display_qty: Optional[Qty] = None,
        min_qty: Optional[Qty] = None,
        price_spec: Optional[dict[str, Any]] = None,
        expire_at: Optional[int] = None,
        leaves_qty: Optional[Qty] = None,
        avg_px: Optional[Price] = None,
        reported_status: Optional[str] = None,
        obs_boundary: Optional[ObsBoundaryInput] = None,
    ) -> None: ...
    def __eq__(self, other: object) -> bool: ...
    def __copy__(self) -> OrderSnapshot: ...
    def __deepcopy__(self, memo: Any) -> OrderSnapshot: ...
    def __reduce__(self) -> tuple[Any, tuple[Any, ...]]: ...

class VenueOrderSnapshot:
    instrument_id: str
    active_cl_ord_id: str
    active_venue_order_id: Optional[str]
    side: str
    ord_type: str
    tif: str
    ack: str
    closure: str
    is_triggered: bool
    exec_inst: int
    term_price_scale: int
    term_qty_scale: int
    order_qty: Qty
    cum_executed: Qty
    limit_px: Optional[Price]
    stop_px: Optional[Price]
    display_qty: Optional[Qty]
    min_qty: Optional[Qty]
    price_spec: Optional[dict[str, Any]]
    notional: int
    expire_at: Optional[int]
    deadline_rev: int
    last_restate_rev: int
    user_data: int
    pending_cancel: Optional[dict[str, Any]]
    pending_replace: Optional[dict[str, Any]]
    def __init__(
        self,
        instrument_id: str,
        active_cl_ord_id: str,
        side: str,
        ord_type: str,
        tif: str,
        order_qty: Qty,
        cum_executed: Qty,
        term_price_scale: int = 0,
        term_qty_scale: int = 0,
        active_venue_order_id: Optional[str] = None,
        ack: str = "acknowledged",
        closure: str = "open",
        is_triggered: bool = False,
        exec_inst: int = 0,
        limit_px: Optional[Price] = None,
        stop_px: Optional[Price] = None,
        display_qty: Optional[Qty] = None,
        min_qty: Optional[Qty] = None,
        price_spec: Optional[dict[str, Any]] = None,
        notional: int = 0,
        expire_at: Optional[int] = None,
        deadline_rev: int = 0,
        last_restate_rev: int = 0,
        user_data: int = 0,
        pending_cancel: Optional[Union[dict[str, Any], str]] = None,
        pending_replace: Optional[dict[str, Any]] = None,
    ) -> None: ...
    def __eq__(self, other: object) -> bool: ...
    def __copy__(self) -> VenueOrderSnapshot: ...
    def __deepcopy__(self, memo: Any) -> VenueOrderSnapshot: ...
    def __reduce__(self) -> tuple[Any, tuple[Any, ...]]: ...

class VenueRegistry:
    def __init__(self, config: Optional[RegistryConfig] = None) -> None: ...
    def __len__(self) -> int: ...
    def is_empty(self) -> bool: ...
    def config_digest(self) -> bytes: ...
    def last_record(self) -> bytes: ...
    def set_replay_recording(self, enabled: bool) -> None: ...
    def replay_recording(self) -> bool: ...
    def replay_record(self, record: bytes) -> dict[str, Any]: ...
    def resolve_cl_ord_id(self, cl_ord_id: str) -> Optional[int]: ...
    def resolve_venue_order_id(self, venue_order_id: str) -> Optional[int]: ...
    def get_order(self, order_key: int) -> OrderView: ...
    def iter_orders(self) -> list[int]: ...
    def export_order(self, order_key: int) -> VenueOrderSnapshot: ...
    def import_order(self, snapshot: VenueOrderSnapshot, ts: int) -> dict[str, Any]: ...
    def client_new_order(
        self,
        cl_ord_id: str,
        report_exec_id: str,
        instrument_id: str,
        side: str,
        ord_type: str,
        tif: str,
        qty: Qty,
        ts: int,
        limit_px: Optional[Price] = None,
        stop_px: Optional[Price] = None,
        display_qty: Optional[Qty] = None,
        min_qty: Optional[Qty] = None,
        expire_at: Optional[int] = None,
        exec_inst: int = 0,
        term_price_scale: Optional[int] = None,
        term_qty_scale: Optional[int] = None,
        user_data: int = 0,
        price_spec: Optional[dict[str, Any]] = None,
    ) -> dict[str, Any]: ...
    def engine_accept_new(
        self, order_key: int, exec_id: str, venue_order_id: str, ts: int
    ) -> dict[str, Any]: ...
    def engine_reject_new(
        self,
        order_key: int,
        exec_id: str,
        reason: str = "other",
        venue_code: int = 0,
        ts: int = 0,
    ) -> dict[str, Any]: ...
    def engine_fill(
        self, order_key: int, exec_id: str, last_qty: Qty, last_px: Price, ts: int
    ) -> dict[str, Any]: ...
    def client_cancel_request(
        self, cl_ord_id: str, orig_cl_ord_id: str, report_exec_id: str, ts: int
    ) -> dict[str, Any]: ...
    def engine_accept_cancel(
        self,
        order_key: int,
        exec_id: str,
        req_cl_ord_id: Optional[str] = None,
        ts: int = 0,
    ) -> dict[str, Any]: ...
    def engine_reject_cancel(
        self,
        order_key: int,
        req_cl_ord_id: str,
        reason: str = "other",
        venue_code: int = 0,
        ts: int = 0,
    ) -> dict[str, Any]: ...
    def client_replace_request(
        self,
        cl_ord_id: str,
        orig_cl_ord_id: str,
        report_exec_id: str,
        new_qty: Qty,
        ts: int,
        new_limit_px: Optional[Union[Price, _ClearType]] = None,
        new_stop_px: Optional[Union[Price, _ClearType]] = None,
        new_expire_at: Optional[Union[int, _ClearType]] = None,
        new_display_qty: Optional[Union[Qty, _ClearType]] = None,
        new_min_qty: Optional[Union[Qty, _ClearType]] = None,
        new_price_spec: Optional[Union[dict[str, Any], _ClearType]] = None,
    ) -> dict[str, Any]: ...
    def engine_accept_replace(
        self,
        order_key: int,
        exec_id: str,
        req_cl_ord_id: str,
        new_venue_order_id: Optional[str] = None,
        ts: int = 0,
    ) -> dict[str, Any]: ...
    def engine_reject_replace(
        self,
        order_key: int,
        req_cl_ord_id: str,
        reason: str = "other",
        venue_code: int = 0,
        ts: int = 0,
    ) -> dict[str, Any]: ...
    def engine_bust(
        self,
        order_key: int,
        exec_id: str,
        exec_ref_id: str,
        ts: int,
        *,
        reopen: bool,
    ) -> dict[str, Any]: ...
    def engine_correct(
        self,
        order_key: int,
        exec_id: str,
        exec_ref_id: str,
        new_qty: Qty,
        new_px: Price,
        ts: int,
        *,
        reopen: bool,
    ) -> dict[str, Any]: ...
    def venue_timer(
        self, order_key: int, deadline_rev: int, now: int
    ) -> dict[str, Any]: ...
    def engine_trigger_stop(
        self,
        order_key: int,
        ts: int,
        exec_id: Optional[str] = None,
        triggered_stop_px: Optional[Price] = None,
        activated_limit_px: Optional[Price] = None,
    ) -> dict[str, Any]: ...
    def engine_restate(
        self,
        order_key: int,
        exec_id: str,
        reason: str,
        restate_rev: int,
        new_stop_px: Price,
        ts: int,
    ) -> dict[str, Any]: ...
    def engine_expire(
        self,
        order_key: int,
        exec_id: str,
        ts: int,
        expected_deadline_rev: Optional[int] = None,
    ) -> dict[str, Any]: ...
    def purge_order(self, order_key: int, ts: int) -> dict[str, Any]: ...

class ClientRegistry:
    def __init__(self, config: Optional[RegistryConfig] = None) -> None: ...
    def __len__(self) -> int: ...
    def is_empty(self) -> bool: ...
    def config_digest(self) -> bytes: ...
    def last_record(self) -> bytes: ...
    def set_replay_recording(self, enabled: bool) -> None: ...
    def replay_recording(self) -> bool: ...
    def replay_record(self, record: bytes) -> dict[str, Any]: ...
    def resolve_cl_ord_id(self, cl_ord_id: str) -> Optional[int]: ...
    def resolve_venue_order_id(self, venue_order_id: str) -> Optional[int]: ...
    def get_order(self, order_key: int) -> OrderView: ...
    def iter_orders(self) -> list[int]: ...
    def export_order(self, order_key: int) -> OrderSnapshot: ...
    def send_new(
        self,
        cl_ord_id: str,
        instrument_id: str,
        side: str,
        ord_type: str,
        tif: str,
        qty: Qty,
        ts: int,
        limit_px: Optional[Price] = None,
        stop_px: Optional[Price] = None,
        display_qty: Optional[Qty] = None,
        min_qty: Optional[Qty] = None,
        expire_at: Optional[int] = None,
        exec_inst: int = 0,
        term_price_scale: Optional[int] = None,
        term_qty_scale: Optional[int] = None,
        user_data: int = 0,
        price_spec: Optional[dict[str, Any]] = None,
    ) -> dict[str, Any]: ...
    def on_ack_new(
        self,
        order_key: int,
        ts: int,
        cl_ord_id: Optional[str] = None,
        venue_order_id: Optional[str] = None,
        obs_boundary: Optional[ObsBoundaryInput] = None,
    ) -> dict[str, Any]: ...
    def on_reject_new(
        self,
        order_key: int,
        ts: int,
        reason: str = "other",
        venue_code: int = 0,
        cl_ord_id: Optional[str] = None,
        venue_order_id: Optional[str] = None,
        obs_boundary: Optional[ObsBoundaryInput] = None,
    ) -> dict[str, Any]: ...
    def on_execution(
        self,
        order_key: int,
        exec_id: str,
        last_qty: Qty,
        last_px: Price,
        ts: int,
        reported_cum: Optional[Qty] = None,
        reported_leaves: Optional[Qty] = None,
        reported_avg_px: Optional[Price] = None,
        cl_ord_id: Optional[str] = None,
        venue_order_id: Optional[str] = None,
        freshness_proven: bool = False,
        obs_boundary: Optional[ObsBoundaryInput] = None,
        reported_status: Optional[str] = None,
        alias_segment: Optional[str] = None,
    ) -> dict[str, Any]: ...
    def send_cancel(
        self, req_cl_ord_id: str, order_key: int, ts: int
    ) -> dict[str, Any]: ...
    def on_canceled(
        self,
        order_key: int,
        ts: int,
        cl_ord_id: Optional[str] = None,
        venue_order_id: Optional[str] = None,
        reported_cum: Optional[Qty] = None,
        obs_boundary: Optional[ObsBoundaryInput] = None,
        reported_leaves: Optional[Qty] = None,
        reported_avg_px: Optional[Price] = None,
    ) -> dict[str, Any]: ...
    def send_replace(
        self,
        req_cl_ord_id: str,
        order_key: int,
        new_qty: Qty,
        ts: int,
        new_limit_px: Optional[Union[Price, _ClearType]] = None,
        new_stop_px: Optional[Union[Price, _ClearType]] = None,
        new_expire_at: Optional[Union[int, _ClearType]] = None,
        new_display_qty: Optional[Union[Qty, _ClearType]] = None,
        new_min_qty: Optional[Union[Qty, _ClearType]] = None,
        new_price_spec: Optional[Union[dict[str, Any], _ClearType]] = None,
    ) -> dict[str, Any]: ...
    def on_replaced(
        self,
        order_key: int,
        new_qty: Qty,
        ts: int,
        req_cl_ord_id: Optional[str] = None,
        unsolicited: bool = False,
        new_limit_px: Optional[Union[Price, _ClearType]] = None,
        new_stop_px: Optional[Union[Price, _ClearType]] = None,
        new_venue_order_id: Optional[str] = None,
        resets_cum_baseline: bool = False,
        new_expire_at: Optional[Union[int, _ClearType]] = None,
        new_display_qty: Optional[Union[Qty, _ClearType]] = None,
        new_min_qty: Optional[Union[Qty, _ClearType]] = None,
        new_price_spec: Optional[Union[dict[str, Any], _ClearType]] = None,
        obs_boundary: Optional[ObsBoundaryInput] = None,
        cl_ord_id: Optional[str] = None,
        venue_order_id: Optional[str] = None,
    ) -> dict[str, Any]: ...
    def on_expired(
        self,
        order_key: int,
        ts: int,
        cl_ord_id: Optional[str] = None,
        venue_order_id: Optional[str] = None,
        reported_cum: Optional[Qty] = None,
        obs_boundary: Optional[ObsBoundaryInput] = None,
    ) -> dict[str, Any]: ...
    def on_cancel_reject(
        self,
        order_key: int,
        req_cl_ord_id: str,
        ts: int,
        response_to: str,
        reason: str = "other",
        venue_code: int = 0,
        cl_ord_id: Optional[str] = None,
        venue_order_id: Optional[str] = None,
        reported_status: Optional[str] = None,
        obs_boundary: Optional[ObsBoundaryInput] = None,
    ) -> dict[str, Any]: ...
    def on_restated(
        self,
        order_key: int,
        ts: int,
        restatement_reason: str = "other",
        triggered: bool = False,
        new_qty: Optional[Qty] = None,
        new_limit_px: Optional[Price] = None,
        new_stop_px: Optional[Price] = None,
        cl_ord_id: Optional[str] = None,
        venue_order_id: Optional[str] = None,
        reported_status: Optional[str] = None,
        new_display_qty: Optional[Union[Qty, _ClearType]] = None,
        new_min_qty: Optional[Union[Qty, _ClearType]] = None,
        new_price_spec: Optional[Union[dict[str, Any], _ClearType]] = None,
        obs_boundary: Optional[ObsBoundaryInput] = None,
    ) -> dict[str, Any]: ...
    def on_trade_cancel(
        self,
        order_key: int,
        exec_id: str,
        exec_ref_id: str,
        ts: int,
        rev_num: Optional[int] = None,
        reported_cum: Optional[Qty] = None,
        reported_leaves: Optional[Qty] = None,
        reported_status: Optional[str] = None,
        cl_ord_id: Optional[str] = None,
        venue_order_id: Optional[str] = None,
        freshness_proven: bool = False,
        predecessor_proven: bool = False,
        obs_boundary: Optional[ObsBoundaryInput] = None,
    ) -> dict[str, Any]: ...
    def on_trade_correct(
        self,
        order_key: int,
        exec_id: str,
        exec_ref_id: str,
        new_qty: Qty,
        new_px: Price,
        ts: int,
        rev_num: Optional[int] = None,
        reported_cum: Optional[Qty] = None,
        reported_leaves: Optional[Qty] = None,
        reported_status: Optional[str] = None,
        cl_ord_id: Optional[str] = None,
        venue_order_id: Optional[str] = None,
        freshness_proven: bool = False,
        predecessor_proven: bool = False,
        obs_boundary: Optional[ObsBoundaryInput] = None,
    ) -> dict[str, Any]: ...
    def on_order_snapshot(
        self,
        order_key: int,
        snapshot: OrderSnapshot,
        ts: int,
        authoritative: bool,
        cutover_proven: bool = False,
        cl_ord_id: Optional[str] = None,
        venue_order_id: Optional[str] = None,
        resolved_cancel_req_id: Optional[str] = None,
        resolved_replace_req_id: Optional[str] = None,
    ) -> dict[str, Any]: ...
    def adopt_order(
        self,
        instrument_id: str,
        snapshot: OrderSnapshot,
        ts: int,
        cl_ord_id: Optional[str] = None,
        venue_order_id: Optional[str] = None,
        user_data: int = 0,
    ) -> dict[str, Any]: ...
    def client_timer(
        self, order_key: int, deadline_rev: int, now: int
    ) -> dict[str, Any]: ...
    def send_failed(
        self, req_cl_ord_id: str, ts: int, reason: str = "other"
    ) -> dict[str, Any]: ...
    def send_ambiguous(self, req_cl_ord_id: str, ts: int) -> dict[str, Any]: ...
    def order_not_found(
        self,
        order_key: int,
        req_cl_ord_id: str,
        ts: int,
        after_completed_send: bool = False,
        obs_boundary: Optional[ObsBoundaryInput] = None,
    ) -> dict[str, Any]: ...
    def purge_order(self, order_key: int, ts: int) -> dict[str, Any]: ...
