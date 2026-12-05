//! Python bindings for `ordstate-core` built with PyO3 + maturin (`abi3-py39`).

use ordstate_core::prelude::*;
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyList};

fn to_py_err<E: core::fmt::Display>(err: E) -> PyErr {
    PyValueError::new_err(err.to_string())
}

fn parse_side(s: &str) -> PyResult<Side> {
    match s.to_ascii_lowercase().as_str() {
        "buy" | "1" => Ok(Side::Buy),
        "sell" | "2" => Ok(Side::Sell),
        _ => Err(PyValueError::new_err(format!("invalid side: {s}"))),
    }
}

fn side_str(side: Side) -> &'static str {
    match side {
        Side::Buy => "buy",
        Side::Sell => "sell",
    }
}

fn parse_ord_type(s: &str) -> PyResult<OrdType> {
    match s.to_ascii_lowercase().as_str() {
        "market" | "1" => Ok(OrdType::Market),
        "limit" | "2" => Ok(OrdType::Limit),
        "stop" | "3" => Ok(OrdType::Stop),
        "stop_limit" | "stoplimit" | "4" => Ok(OrdType::StopLimit),
        "trailing_stop" | "trailingstop" => Ok(OrdType::TrailingStop),
        "trailing_stop_limit" | "trailingstoplimit" => Ok(OrdType::TrailingStopLimit),
        "pegged" | "p" => Ok(OrdType::Pegged),
        _ => Err(PyValueError::new_err(format!("invalid ord_type: {s}"))),
    }
}

fn ord_type_str(t: OrdType) -> &'static str {
    match t {
        OrdType::Market => "market",
        OrdType::Limit => "limit",
        OrdType::Stop => "stop",
        OrdType::StopLimit => "stop_limit",
        OrdType::TrailingStop => "trailing_stop",
        OrdType::TrailingStopLimit => "trailing_stop_limit",
        OrdType::Pegged => "pegged",
    }
}

fn parse_tif(s: &str) -> PyResult<TimeInForce> {
    match s.to_ascii_lowercase().as_str() {
        "day" | "0" => Ok(TimeInForce::Day),
        "gtc" | "1" => Ok(TimeInForce::Gtc),
        "opg" | "at_the_open" | "2" => Ok(TimeInForce::AtTheOpen),
        "ioc" | "3" => Ok(TimeInForce::Ioc),
        "fok" | "4" => Ok(TimeInForce::Fok),
        "gtd" | "6" => Ok(TimeInForce::Gtd),
        "atc" | "at_the_close" | "7" => Ok(TimeInForce::AtTheClose),
        _ => Err(PyValueError::new_err(format!("invalid tif: {s}"))),
    }
}

fn tif_str(t: TimeInForce) -> &'static str {
    match t {
        TimeInForce::Day => "day",
        TimeInForce::Gtc => "gtc",
        TimeInForce::AtTheOpen => "at_the_open",
        TimeInForce::Ioc => "ioc",
        TimeInForce::Fok => "fok",
        TimeInForce::Gtd => "gtd",
        TimeInForce::AtTheClose => "at_the_close",
    }
}

fn ord_status_str(s: OrdStatus) -> &'static str {
    match s {
        OrdStatus::New => "new",
        OrdStatus::PartiallyFilled => "partially_filled",
        OrdStatus::Filled => "filled",
        OrdStatus::Canceled => "canceled",
        OrdStatus::PendingCancel => "pending_cancel",
        OrdStatus::Rejected => "rejected",
        OrdStatus::PendingNew => "pending_new",
        OrdStatus::Expired => "expired",
        OrdStatus::PendingReplace => "pending_replace",
    }
}

fn ack_state_str(a: AckState) -> &'static str {
    match a {
        AckState::Unacknowledged => "unacknowledged",
        AckState::Acknowledged => "acknowledged",
    }
}

fn closure_state_str(c: ClosureState) -> &'static str {
    match c {
        ClosureState::Open => "open",
        ClosureState::Rejected => "rejected",
        ClosureState::Canceled => "canceled",
        ClosureState::Expired => "expired",
    }
}

fn exec_type_str(e: ExecType) -> &'static str {
    match e {
        ExecType::New => "new",
        ExecType::Canceled => "canceled",
        ExecType::Replaced => "replaced",
        ExecType::PendingCancel => "pending_cancel",
        ExecType::Rejected => "rejected",
        ExecType::Expired => "expired",
        ExecType::Restated => "restated",
        ExecType::Trade => "trade",
        ExecType::TradeCorrect => "trade_correct",
        ExecType::TradeCancel => "trade_cancel",
        ExecType::OrderStatus => "order_status",
    }
}

fn parse_ord_rej_reason(s: &str) -> PyResult<OrdRejReason> {
    match s.to_ascii_lowercase().as_str() {
        "other" => Ok(OrdRejReason::Other),
        "unknown_symbol" => Ok(OrdRejReason::UnknownSymbol),
        "exchange_closed" => Ok(OrdRejReason::ExchangeClosed),
        "order_exceeds_limit" => Ok(OrdRejReason::OrderExceedsLimit),
        "too_late_to_enter" => Ok(OrdRejReason::TooLateToEnter),
        "unknown_order" => Ok(OrdRejReason::UnknownOrder),
        "duplicate_order" => Ok(OrdRejReason::DuplicateOrder),
        "invalid_order_params" => Ok(OrdRejReason::InvalidOrderParams),
        _ => Err(PyValueError::new_err(format!(
            "invalid ord_rej_reason: {s}"
        ))),
    }
}

fn parse_cxl_rej_reason(s: &str) -> PyResult<CxlRejReason> {
    match s.to_ascii_lowercase().as_str() {
        "too_late_to_cancel" => Ok(CxlRejReason::TooLateToCancel),
        "unknown_order" => Ok(CxlRejReason::UnknownOrder),
        "broker_option" => Ok(CxlRejReason::BrokerOption),
        "already_pending" => Ok(CxlRejReason::AlreadyPending),
        "duplicate_cl_ord_id" => Ok(CxlRejReason::DuplicateClOrdId),
        "other" => Ok(CxlRejReason::Other),
        _ => Err(PyValueError::new_err(format!(
            "invalid cxl_rej_reason: {s}"
        ))),
    }
}

fn parse_restate_reason(s: &str) -> PyResult<ExecRestatementReason> {
    match s.to_ascii_lowercase().as_str() {
        "other" => Ok(ExecRestatementReason::Other),
        "gt_corporate_action" => Ok(ExecRestatementReason::GtCorporateAction),
        "gt_renewal" => Ok(ExecRestatementReason::GtRenewal),
        "verbal_change" => Ok(ExecRestatementReason::VerbalChange),
        "repricing" => Ok(ExecRestatementReason::Repricing),
        "broker_option" => Ok(ExecRestatementReason::BrokerOption),
        "partial_decline" => Ok(ExecRestatementReason::PartialDecline),
        "trigger_activated" => Ok(ExecRestatementReason::TriggerActivated),
        _ => Err(PyValueError::new_err(format!(
            "invalid restate_reason: {s}"
        ))),
    }
}

fn format_scaled_i64(raw: i64, scale: u8) -> String {
    if scale == 0 {
        return raw.to_string();
    }
    let neg = raw < 0;
    let abs = raw.unsigned_abs();
    let factor = 10u64.pow(u32::from(scale));
    let whole = abs / factor;
    let frac = abs % factor;
    let sign = if neg { "-" } else { "" };
    format!("{sign}{whole}.{frac:0width$}", width = usize::from(scale))
}

fn parse_decimal_i64(s: &str) -> PyResult<(i64, u8)> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return Err(PyValueError::new_err("empty decimal string"));
    }
    let (neg, body) = if let Some(rest) = trimmed.strip_prefix('-') {
        (true, rest)
    } else if let Some(rest) = trimmed.strip_prefix('+') {
        (false, rest)
    } else {
        (false, trimmed)
    };
    let (whole_str, frac_str) = match body.split_once('.') {
        Some((w, f)) => (w, f),
        None => (body, ""),
    };
    let scale = u8::try_from(frac_str.len())
        .map_err(|_| PyValueError::new_err("decimal scale overflow"))?;
    if scale > MAX_SCALE {
        return Err(PyValueError::new_err(format!(
            "decimal scale {scale} exceeds MAX_SCALE ({MAX_SCALE})"
        )));
    }
    let combined = format!("{whole_str}{frac_str}");
    if combined.is_empty() || !combined.bytes().all(|b| b.is_ascii_digit()) {
        return Err(PyValueError::new_err(format!("invalid decimal: {s}")));
    }
    let mag: i128 = combined
        .parse()
        .map_err(|_| PyValueError::new_err(format!("decimal out of range: {s}")))?;
    let signed = if neg { -mag } else { mag };
    let raw = i64::try_from(signed)
        .map_err(|_| PyValueError::new_err(format!("decimal out of i64 range: {s}")))?;
    Ok((raw, scale))
}

/// Exact fixed-point price (`raw * 10^-scale`, `scale <= 12`).
#[pyclass(frozen, module = "ordstate")]
#[derive(Clone, Copy, Debug)]
pub struct Price {
    inner: ordstate_core::types::fixed::Price,
}

#[pymethods]
impl Price {
    #[new]
    fn new(raw: i64, scale: u8) -> PyResult<Self> {
        let inner = ordstate_core::types::fixed::Price::try_new(raw, scale).map_err(to_py_err)?;
        Ok(Self { inner })
    }

    #[staticmethod]
    fn from_str(s: &str) -> PyResult<Self> {
        let (raw, scale) = parse_decimal_i64(s)?;
        Self::new(raw, scale)
    }

    #[getter]
    fn raw(&self) -> i64 {
        self.inner.mantissa()
    }

    #[getter]
    fn scale(&self) -> u8 {
        self.inner.scale()
    }

    fn to_decimal_str(&self) -> String {
        format_scaled_i64(self.inner.mantissa(), self.inner.scale())
    }

    fn __str__(&self) -> String {
        self.to_decimal_str()
    }

    fn __repr__(&self) -> String {
        format!(
            "Price(raw={}, scale={})",
            self.inner.mantissa(),
            self.inner.scale()
        )
    }

    fn __eq__(&self, other: &Self) -> bool {
        self.inner.scaled_eq(other.inner)
    }
}

/// Exact fixed-point non-negative quantity (`raw * 10^-scale`, `scale <= 12`).
#[pyclass(frozen, module = "ordstate")]
#[derive(Clone, Copy, Debug)]
pub struct Qty {
    inner: ordstate_core::types::fixed::Qty,
}

#[pymethods]
impl Qty {
    #[new]
    fn new(raw: i64, scale: u8) -> PyResult<Self> {
        let inner = ordstate_core::types::fixed::Qty::try_new(raw, scale).map_err(to_py_err)?;
        Ok(Self { inner })
    }

    #[staticmethod]
    fn from_str(s: &str) -> PyResult<Self> {
        let (raw, scale) = parse_decimal_i64(s)?;
        Self::new(raw, scale)
    }

    #[getter]
    fn raw(&self) -> i64 {
        self.inner.mantissa()
    }

    #[getter]
    fn scale(&self) -> u8 {
        self.inner.scale()
    }

    fn to_decimal_str(&self) -> String {
        format_scaled_i64(self.inner.mantissa(), self.inner.scale())
    }

    fn __str__(&self) -> String {
        self.to_decimal_str()
    }

    fn __repr__(&self) -> String {
        format!(
            "Qty(raw={}, scale={})",
            self.inner.mantissa(),
            self.inner.scale()
        )
    }

    fn __eq__(&self, other: &Self) -> bool {
        self.inner.scaled_eq(other.inner)
    }
}

fn to_non_zero_qty(q: &Qty) -> PyResult<NonZeroQty> {
    NonZeroQty::try_new(q.inner.mantissa(), q.inner.scale()).map_err(to_py_err)
}

/// Configuration for `VenueRegistry` and `ClientRegistry`.
#[pyclass(module = "ordstate")]
#[derive(Clone, Copy, Debug)]
pub struct RegistryConfig {
    inner: ordstate_core::types::config::RegistryConfig,
}

#[pymethods]
impl RegistryConfig {
    #[new]
    #[pyo3(signature = (
        max_orders = 64,
        max_aliases = None,
        max_aliases_per_order = 4,
        max_ledger_entries = None,
        max_execs_per_order = 16,
        max_seen_reports = None,
        allow_venue_ledger_eviction = false,
        emit_pending_cancel_report = false,
        hash_seed = None,
    ))]
    #[allow(clippy::too_many_arguments)]
    fn new(
        max_orders: u32,
        max_aliases: Option<u32>,
        max_aliases_per_order: u32,
        max_ledger_entries: Option<u32>,
        max_execs_per_order: u32,
        max_seen_reports: Option<u32>,
        allow_venue_ledger_eviction: bool,
        emit_pending_cancel_report: bool,
        hash_seed: Option<&[u8]>,
    ) -> PyResult<Self> {
        let mut seed = [0u8; 16];
        if let Some(bytes) = hash_seed {
            if bytes.len() != 16 {
                return Err(PyValueError::new_err("hash_seed must be exactly 16 bytes"));
            }
            seed.copy_from_slice(bytes);
        }
        let mut cfg = ordstate_core::types::config::RegistryConfig::for_orders(max_orders, seed);
        if let Some(v) = max_aliases {
            cfg.max_aliases = v;
        }
        cfg.max_aliases_per_order = max_aliases_per_order;
        if let Some(v) = max_ledger_entries {
            cfg.max_ledger_entries = v;
        }
        cfg.max_execs_per_order = max_execs_per_order;
        if let Some(v) = max_seen_reports {
            cfg.max_seen_reports = v;
        }
        cfg.allow_venue_ledger_eviction = allow_venue_ledger_eviction;
        cfg.emit_pending_cancel_report = emit_pending_cancel_report;
        Ok(Self { inner: cfg })
    }

    #[getter]
    fn max_orders(&self) -> u32 {
        self.inner.max_orders
    }

    #[getter]
    fn max_aliases(&self) -> u32 {
        self.inner.max_aliases
    }

    #[getter]
    fn max_ledger_entries(&self) -> u32 {
        self.inner.max_ledger_entries
    }
}

/// Read-only snapshot of an order's state.
#[pyclass(frozen, module = "ordstate")]
#[derive(Clone, Debug)]
pub struct OrderView {
    inner: ordstate_core::state::order::OrderView,
}

#[pymethods]
impl OrderView {
    #[getter]
    fn ord_status(&self) -> &'static str {
        ord_status_str(self.inner.ord_status)
    }

    #[getter]
    fn ack(&self) -> &'static str {
        ack_state_str(self.inner.ack)
    }

    #[getter]
    fn closure(&self) -> &'static str {
        closure_state_str(self.inner.closure)
    }

    #[getter]
    fn side(&self) -> &'static str {
        side_str(self.inner.side)
    }

    #[getter]
    fn ord_type(&self) -> &'static str {
        ord_type_str(self.inner.ord_type)
    }

    #[getter]
    fn tif(&self) -> &'static str {
        tif_str(self.inner.tif)
    }

    #[getter]
    fn is_triggered(&self) -> bool {
        self.inner.is_triggered
    }

    #[getter]
    fn exec_inst(&self) -> u32 {
        self.inner.exec_inst.0
    }

    #[getter]
    fn order_qty(&self) -> Qty {
        Qty {
            inner: self.inner.order_qty,
        }
    }

    #[getter]
    fn limit_px(&self) -> Option<Price> {
        self.inner.limit_px.map(|inner| Price { inner })
    }

    #[getter]
    fn stop_px(&self) -> Option<Price> {
        self.inner.stop_px.map(|inner| Price { inner })
    }

    #[getter]
    fn display_qty(&self) -> Option<Qty> {
        self.inner.display_qty.map(|inner| Qty { inner })
    }

    #[getter]
    fn min_qty(&self) -> Option<Qty> {
        self.inner.min_qty.map(|inner| Qty { inner })
    }

    #[getter]
    fn cum_executed(&self) -> Qty {
        Qty {
            inner: self.inner.cum_executed,
        }
    }

    #[getter]
    fn cum_accounted(&self) -> Qty {
        Qty {
            inner: self.inner.cum_accounted,
        }
    }

    #[getter]
    fn cum_reported(&self) -> Qty {
        Qty {
            inner: self.inner.cum_reported,
        }
    }

    #[getter]
    fn leaves_qty(&self) -> Qty {
        Qty {
            inner: self.inner.leaves_qty,
        }
    }

    #[getter]
    fn avg_px(&self) -> Option<Price> {
        self.inner.avg_px.map(|inner| Price { inner })
    }

    #[getter]
    fn expire_at(&self) -> Option<u64> {
        self.inner.expire_at.map(|t| t.0)
    }

    #[getter]
    fn deadline_rev(&self) -> u64 {
        self.inner.deadline_rev.get()
    }

    #[getter]
    fn needs_reconciliation(&self) -> bool {
        self.inner.needs_reconciliation
    }

    #[getter]
    fn history_incomplete(&self) -> bool {
        self.inner.history_incomplete
    }

    #[getter]
    fn has_pending_cancel(&self) -> bool {
        self.inner.has_pending_cancel
    }

    #[getter]
    fn has_pending_replace(&self) -> bool {
        self.inner.has_pending_replace
    }

    #[getter]
    fn user_data(&self) -> u64 {
        self.inner.user_data.0
    }

    fn __repr__(&self) -> String {
        format!(
            "OrderView(ord_status={:?}, side={:?}, ord_type={:?}, order_qty={}, cum_executed={}, leaves_qty={})",
            self.ord_status(),
            self.side(),
            self.ord_type(),
            self.order_qty().to_decimal_str(),
            self.cum_executed().to_decimal_str(),
            self.leaves_qty().to_decimal_str(),
        )
    }
}

fn outcome_to_dict<'py>(py: Python<'py>, outcome: Outcome) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    match outcome {
        Outcome::Applied => {
            d.set_item("kind", "applied")?;
        }
        Outcome::Ignored(reason) => {
            d.set_item("kind", "ignored")?;
            d.set_item("reason", format!("{reason:?}"))?;
        }
        Outcome::Uncertain(reason) => {
            d.set_item("kind", "uncertain")?;
            d.set_item("reason", format!("{reason:?}"))?;
        }
        _ => {
            d.set_item("kind", "unknown")?;
        }
    }
    Ok(d)
}

fn venue_output_to_dict<'py>(py: Python<'py>, out: &VenueOutput) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item("is_side_effect", out.is_side_effect())?;
    match out {
        VenueOutput::EmitExecReport {
            order_key,
            ord_status,
            exec_type,
            venue_code,
            last_qty,
            last_px,
            cum_qty,
            leaves_qty,
            avg_px,
            exec_id,
            cl_ord_id,
            venue_order_id,
            ..
        } => {
            d.set_item("kind", "emit_exec_report")?;
            d.set_item("order_key", order_key.map(OrderKey::to_raw))?;
            d.set_item("ord_status", ord_status_str(*ord_status))?;
            d.set_item("exec_type", exec_type_str(*exec_type))?;
            d.set_item("venue_code", *venue_code)?;
            d.set_item("last_qty", Py::new(py, Qty { inner: *last_qty })?)?;
            d.set_item("last_px", Py::new(py, Price { inner: *last_px })?)?;
            d.set_item("cum_qty", Py::new(py, Qty { inner: *cum_qty })?)?;
            d.set_item("leaves_qty", Py::new(py, Qty { inner: *leaves_qty })?)?;
            d.set_item(
                "avg_px",
                avg_px
                    .map(|p| Py::new(py, Price { inner: p }))
                    .transpose()?,
            )?;
            d.set_item(
                "exec_id",
                String::from_utf8_lossy(exec_id.as_bytes()).into_owned(),
            )?;
            d.set_item(
                "cl_ord_id",
                String::from_utf8_lossy(cl_ord_id.as_bytes()).into_owned(),
            )?;
            d.set_item(
                "venue_order_id",
                venue_order_id.map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned()),
            )?;
        }
        VenueOutput::EmitCancelReject {
            order_key,
            ord_status,
            venue_code,
            cl_ord_id,
            orig_cl_ord_id,
            ..
        } => {
            d.set_item("kind", "emit_cancel_reject")?;
            d.set_item("order_key", order_key.map(OrderKey::to_raw))?;
            d.set_item("ord_status", ord_status_str(*ord_status))?;
            d.set_item("venue_code", *venue_code)?;
            d.set_item(
                "cl_ord_id",
                String::from_utf8_lossy(cl_ord_id.as_bytes()).into_owned(),
            )?;
            d.set_item(
                "orig_cl_ord_id",
                String::from_utf8_lossy(orig_cl_ord_id.as_bytes()).into_owned(),
            )?;
        }
        VenueOutput::ScheduleTimer {
            order_key,
            deadline_rev,
            expire_at,
        } => {
            d.set_item("kind", "schedule_timer")?;
            d.set_item("order_key", order_key.to_raw())?;
            d.set_item("deadline_rev", deadline_rev.get())?;
            d.set_item("expire_at", expire_at.0)?;
        }
        VenueOutput::CancelTimer {
            order_key,
            deadline_rev,
        } => {
            d.set_item("kind", "cancel_timer")?;
            d.set_item("order_key", order_key.to_raw())?;
            d.set_item("deadline_rev", deadline_rev.get())?;
        }
        VenueOutput::OrderStaged { order_key } => {
            d.set_item("kind", "order_staged")?;
            d.set_item("order_key", order_key.to_raw())?;
        }
        VenueOutput::RequestStaged {
            order_key,
            req_cl_ord_id,
            req_kind,
        } => {
            d.set_item("kind", "request_staged")?;
            d.set_item("order_key", order_key.to_raw())?;
            d.set_item(
                "req_cl_ord_id",
                String::from_utf8_lossy(req_cl_ord_id.as_bytes()).into_owned(),
            )?;
            d.set_item("req_kind", format!("{req_kind:?}"))?;
        }
        VenueOutput::StopTriggered { order_key } => {
            d.set_item("kind", "stop_triggered")?;
            d.set_item("order_key", order_key.to_raw())?;
        }
        VenueOutput::ExpiryDue {
            order_key,
            deadline_rev,
        } => {
            d.set_item("kind", "expiry_due")?;
            d.set_item("order_key", order_key.to_raw())?;
            d.set_item("deadline_rev", deadline_rev.get())?;
        }
        VenueOutput::OrderImported { order_key } => {
            d.set_item("kind", "order_imported")?;
            d.set_item("order_key", order_key.to_raw())?;
        }
        VenueOutput::OrderPurged { order_key } => {
            d.set_item("kind", "order_purged")?;
            d.set_item("order_key", order_key.to_raw())?;
        }
        _ => {
            d.set_item("kind", "other")?;
        }
    }
    Ok(d)
}

fn client_output_to_dict<'py>(py: Python<'py>, out: &ClientOutput) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item("is_side_effect", out.is_side_effect())?;
    match out {
        ClientOutput::SendNewOrder {
            order_key,
            cl_ord_id,
            instrument_id,
            side,
            ord_type,
            tif,
            qty,
            limit_px,
            stop_px,
            ..
        } => {
            d.set_item("kind", "send_new_order")?;
            d.set_item("order_key", order_key.to_raw())?;
            d.set_item(
                "cl_ord_id",
                String::from_utf8_lossy(cl_ord_id.as_bytes()).into_owned(),
            )?;
            d.set_item(
                "instrument_id",
                String::from_utf8_lossy(instrument_id.as_bytes()).into_owned(),
            )?;
            d.set_item("side", side_str(*side))?;
            d.set_item("ord_type", ord_type_str(*ord_type))?;
            d.set_item("tif", tif_str(*tif))?;
            d.set_item("qty", Py::new(py, Qty { inner: *qty })?)?;
            d.set_item(
                "limit_px",
                limit_px
                    .map(|p| Py::new(py, Price { inner: p }))
                    .transpose()?,
            )?;
            d.set_item(
                "stop_px",
                stop_px
                    .map(|p| Py::new(py, Price { inner: p }))
                    .transpose()?,
            )?;
        }
        ClientOutput::SendCancelRequest {
            order_key,
            req_cl_ord_id,
            orig_cl_ord_id,
            ..
        } => {
            d.set_item("kind", "send_cancel_request")?;
            d.set_item("order_key", order_key.to_raw())?;
            d.set_item(
                "req_cl_ord_id",
                String::from_utf8_lossy(req_cl_ord_id.as_bytes()).into_owned(),
            )?;
            d.set_item(
                "orig_cl_ord_id",
                String::from_utf8_lossy(orig_cl_ord_id.as_bytes()).into_owned(),
            )?;
        }
        ClientOutput::SendReplaceRequest {
            order_key,
            req_cl_ord_id,
            orig_cl_ord_id,
            new_qty,
            ..
        } => {
            d.set_item("kind", "send_replace_request")?;
            d.set_item("order_key", order_key.to_raw())?;
            d.set_item(
                "req_cl_ord_id",
                String::from_utf8_lossy(req_cl_ord_id.as_bytes()).into_owned(),
            )?;
            d.set_item(
                "orig_cl_ord_id",
                String::from_utf8_lossy(orig_cl_ord_id.as_bytes()).into_owned(),
            )?;
            d.set_item("new_qty", Py::new(py, Qty { inner: *new_qty })?)?;
        }
        ClientOutput::ScheduleTimer {
            order_key,
            deadline_rev,
            expire_at,
        } => {
            d.set_item("kind", "schedule_timer")?;
            d.set_item("order_key", order_key.to_raw())?;
            d.set_item("deadline_rev", deadline_rev.get())?;
            d.set_item("expire_at", expire_at.0)?;
        }
        ClientOutput::CancelTimer {
            order_key,
            deadline_rev,
        } => {
            d.set_item("kind", "cancel_timer")?;
            d.set_item("order_key", order_key.to_raw())?;
            d.set_item("deadline_rev", deadline_rev.get())?;
        }
        ClientOutput::QueryOrder { order_key, reason } => {
            d.set_item("kind", "query_order")?;
            d.set_item("order_key", order_key.to_raw())?;
            d.set_item("reason", format!("{reason:?}"))?;
        }
        ClientOutput::OrderAcked {
            order_key,
            venue_order_id,
        } => {
            d.set_item("kind", "order_acked")?;
            d.set_item("order_key", order_key.to_raw())?;
            d.set_item(
                "venue_order_id",
                venue_order_id.map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned()),
            )?;
        }
        ClientOutput::ExecutionApplied {
            order_key,
            exec_id,
            qty,
            px,
        } => {
            d.set_item("kind", "execution_applied")?;
            d.set_item("order_key", order_key.to_raw())?;
            d.set_item(
                "exec_id",
                String::from_utf8_lossy(exec_id.as_bytes()).into_owned(),
            )?;
            d.set_item("qty", Py::new(py, Qty { inner: *qty })?)?;
            d.set_item("px", Py::new(py, Price { inner: *px })?)?;
        }
        ClientOutput::OrderClosed {
            order_key, closure, ..
        } => {
            d.set_item("kind", "order_closed")?;
            d.set_item("order_key", order_key.to_raw())?;
            d.set_item("closure", closure_state_str(*closure))?;
        }
        ClientOutput::TermsConverged {
            order_key,
            order_qty,
            limit_px,
            stop_px,
            ..
        } => {
            d.set_item("kind", "terms_converged")?;
            d.set_item("order_key", order_key.to_raw())?;
            d.set_item("order_qty", Py::new(py, Qty { inner: *order_qty })?)?;
            d.set_item(
                "limit_px",
                limit_px
                    .map(|p| Py::new(py, Price { inner: p }))
                    .transpose()?,
            )?;
            d.set_item(
                "stop_px",
                stop_px
                    .map(|p| Py::new(py, Price { inner: p }))
                    .transpose()?,
            )?;
        }
        ClientOutput::OrderPurged { order_key } => {
            d.set_item("kind", "order_purged")?;
            d.set_item("order_key", order_key.to_raw())?;
        }
        other => {
            d.set_item("kind", format!("{other:?}"))?;
        }
    }
    Ok(d)
}

fn pack_venue_result<'py>(
    py: Python<'py>,
    res: ApplyResult,
    buf: &[Option<VenueOutput>; MAX_OUTPUTS_PER_CALL],
) -> PyResult<Bound<'py, PyDict>> {
    let out = PyDict::new(py);
    out.set_item("outcome", outcome_to_dict(py, res.outcome)?)?;
    let list = PyList::empty(py);
    for item in buf.iter().take(res.outputs_written).flatten() {
        list.append(venue_output_to_dict(py, item)?)?;
    }
    out.set_item("outputs", list)?;
    Ok(out)
}

fn pack_client_result<'py>(
    py: Python<'py>,
    res: ApplyResult,
    buf: &[Option<ClientOutput>; MAX_OUTPUTS_PER_CALL],
) -> PyResult<Bound<'py, PyDict>> {
    let out = PyDict::new(py);
    out.set_item("outcome", outcome_to_dict(py, res.outcome)?)?;
    let list = PyList::empty(py);
    for item in buf.iter().take(res.outputs_written).flatten() {
        list.append(client_output_to_dict(py, item)?)?;
    }
    out.set_item("outputs", list)?;
    Ok(out)
}

fn key_from_u64(v: u64) -> PyResult<OrderKey> {
    OrderKey::from_raw(v).map_err(to_py_err)
}

/// Authoritative venue-side order state machine registry.
#[pyclass(module = "ordstate")]
pub struct VenueRegistry {
    inner: ordstate_core::venue::VenueRegistry,
}

#[pymethods]
impl VenueRegistry {
    #[new]
    #[pyo3(signature = (config = None))]
    fn new(config: Option<&RegistryConfig>) -> PyResult<Self> {
        let cfg = config.map_or_else(
            || ordstate_core::types::config::RegistryConfig::for_orders(64, [0u8; 16]),
            |c| c.inner,
        );
        let inner = ordstate_core::venue::VenueRegistry::try_new(cfg).map_err(to_py_err)?;
        Ok(Self { inner })
    }

    fn __len__(&self) -> usize {
        self.inner.len()
    }

    fn is_empty(&self) -> bool {
        self.inner.is_empty()
    }

    fn config_digest<'py>(&self, py: Python<'py>) -> Bound<'py, PyBytes> {
        PyBytes::new(py, &self.inner.config_digest())
    }

    fn last_record<'py>(&self, py: Python<'py>) -> Bound<'py, PyBytes> {
        PyBytes::new(py, self.inner.last_record())
    }

    fn set_replay_recording(&mut self, enabled: bool) {
        self.inner.set_replay_recording(enabled);
    }

    fn replay_recording(&self) -> bool {
        self.inner.replay_recording()
    }

    fn replay_record<'py>(
        &mut self,
        py: Python<'py>,
        record: &[u8],
    ) -> PyResult<Bound<'py, PyDict>> {
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self
            .inner
            .replay_record(record, &mut buf)
            .map_err(to_py_err)?;
        pack_venue_result(py, res, &buf)
    }

    fn resolve_cl_ord_id(&self, cl_ord_id: &str) -> PyResult<Option<u64>> {
        let id = ClOrdId::try_from_bytes(cl_ord_id.as_bytes()).map_err(to_py_err)?;
        Ok(self.inner.resolve_cl_ord_id(&id).map(OrderKey::to_raw))
    }

    fn resolve_venue_order_id(&self, venue_order_id: &str) -> PyResult<Option<u64>> {
        let id = VenueOrderId::try_from_bytes(venue_order_id.as_bytes()).map_err(to_py_err)?;
        Ok(self.inner.resolve_venue_order_id(&id).map(OrderKey::to_raw))
    }

    fn get_order(&self, order_key: u64) -> PyResult<OrderView> {
        let key = key_from_u64(order_key)?;
        let view = self.inner.get_order(key).map_err(to_py_err)?;
        Ok(OrderView { inner: view })
    }

    #[pyo3(signature = (
        cl_ord_id,
        report_exec_id,
        instrument_id,
        side,
        ord_type,
        tif,
        qty,
        ts,
        limit_px = None,
        stop_px = None,
        display_qty = None,
        min_qty = None,
        expire_at = None,
        exec_inst = 0,
        term_price_scale = None,
        term_qty_scale = None,
        user_data = 0,
    ))]
    #[allow(clippy::too_many_arguments)]
    fn client_new_order<'py>(
        &mut self,
        py: Python<'py>,
        cl_ord_id: &str,
        report_exec_id: &str,
        instrument_id: &str,
        side: &str,
        ord_type: &str,
        tif: &str,
        qty: &Qty,
        ts: u64,
        limit_px: Option<&Price>,
        stop_px: Option<&Price>,
        display_qty: Option<&Qty>,
        min_qty: Option<&Qty>,
        expire_at: Option<u64>,
        exec_inst: u32,
        term_price_scale: Option<u8>,
        term_qty_scale: Option<u8>,
        user_data: u64,
    ) -> PyResult<Bound<'py, PyDict>> {
        let px_scale = term_price_scale
            .or_else(|| limit_px.map(|p| p.inner.scale()))
            .or_else(|| stop_px.map(|p| p.inner.scale()))
            .unwrap_or(2);
        let qty_scale = term_qty_scale.unwrap_or_else(|| qty.inner.scale());
        let input = VenueInput::ClientNewOrder {
            cl_ord_id: ClOrdId::try_from_bytes(cl_ord_id.as_bytes()).map_err(to_py_err)?,
            report_exec_id: ExecId::try_from_bytes(report_exec_id.as_bytes()).map_err(to_py_err)?,
            instrument_id: InstrumentId::try_from_bytes(instrument_id.as_bytes())
                .map_err(to_py_err)?,
            side: parse_side(side)?,
            ord_type: parse_ord_type(ord_type)?,
            tif: parse_tif(tif)?,
            exec_inst: ExecInstFlags(exec_inst),
            term_price_scale: px_scale,
            term_qty_scale: qty_scale,
            qty: qty.inner,
            limit_px: limit_px.map(|p| p.inner),
            stop_px: stop_px.map(|p| p.inner),
            display_qty: display_qty.map(|q| q.inner),
            min_qty: min_qty.map(|q| q.inner),
            price_spec: PriceSpec::None,
            expire_at: expire_at.map(Timestamp),
            user_data: UserData(user_data),
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self.inner.apply(input, &mut buf).map_err(to_py_err)?;
        pack_venue_result(py, res, &buf)
    }

    fn engine_accept_new<'py>(
        &mut self,
        py: Python<'py>,
        order_key: u64,
        exec_id: &str,
        venue_order_id: &str,
        ts: u64,
    ) -> PyResult<Bound<'py, PyDict>> {
        let input = VenueInput::EngineAcceptNew {
            key: key_from_u64(order_key)?,
            exec_id: ExecId::try_from_bytes(exec_id.as_bytes()).map_err(to_py_err)?,
            venue_order_id: VenueOrderId::try_from_bytes(venue_order_id.as_bytes())
                .map_err(to_py_err)?,
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self.inner.apply(input, &mut buf).map_err(to_py_err)?;
        pack_venue_result(py, res, &buf)
    }

    #[pyo3(signature = (order_key, exec_id, reason = "other", venue_code = 0, ts = 0))]
    fn engine_reject_new<'py>(
        &mut self,
        py: Python<'py>,
        order_key: u64,
        exec_id: &str,
        reason: &str,
        venue_code: i32,
        ts: u64,
    ) -> PyResult<Bound<'py, PyDict>> {
        let input = VenueInput::EngineRejectNew {
            key: key_from_u64(order_key)?,
            exec_id: ExecId::try_from_bytes(exec_id.as_bytes()).map_err(to_py_err)?,
            reason: parse_ord_rej_reason(reason)?,
            venue_code,
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self.inner.apply(input, &mut buf).map_err(to_py_err)?;
        pack_venue_result(py, res, &buf)
    }

    fn engine_fill<'py>(
        &mut self,
        py: Python<'py>,
        order_key: u64,
        exec_id: &str,
        last_qty: &Qty,
        last_px: &Price,
        ts: u64,
    ) -> PyResult<Bound<'py, PyDict>> {
        let input = VenueInput::EngineFill {
            key: key_from_u64(order_key)?,
            exec_id: ExecId::try_from_bytes(exec_id.as_bytes()).map_err(to_py_err)?,
            last_qty: to_non_zero_qty(last_qty)?,
            last_px: last_px.inner,
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self.inner.apply(input, &mut buf).map_err(to_py_err)?;
        pack_venue_result(py, res, &buf)
    }

    fn client_cancel_request<'py>(
        &mut self,
        py: Python<'py>,
        cl_ord_id: &str,
        orig_cl_ord_id: &str,
        report_exec_id: &str,
        ts: u64,
    ) -> PyResult<Bound<'py, PyDict>> {
        let input = VenueInput::ClientCancelRequest {
            cl_ord_id: ClOrdId::try_from_bytes(cl_ord_id.as_bytes()).map_err(to_py_err)?,
            orig_cl_ord_id: ClOrdId::try_from_bytes(orig_cl_ord_id.as_bytes())
                .map_err(to_py_err)?,
            report_exec_id: ExecId::try_from_bytes(report_exec_id.as_bytes()).map_err(to_py_err)?,
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self.inner.apply(input, &mut buf).map_err(to_py_err)?;
        pack_venue_result(py, res, &buf)
    }

    #[pyo3(signature = (order_key, exec_id, req_cl_ord_id = None, ts = 0))]
    fn engine_accept_cancel<'py>(
        &mut self,
        py: Python<'py>,
        order_key: u64,
        exec_id: &str,
        req_cl_ord_id: Option<&str>,
        ts: u64,
    ) -> PyResult<Bound<'py, PyDict>> {
        let req = req_cl_ord_id
            .map(|s| ClOrdId::try_from_bytes(s.as_bytes()))
            .transpose()
            .map_err(to_py_err)?;
        let input = VenueInput::EngineAcceptCancel {
            key: key_from_u64(order_key)?,
            exec_id: ExecId::try_from_bytes(exec_id.as_bytes()).map_err(to_py_err)?,
            req_cl_ord_id: req,
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self.inner.apply(input, &mut buf).map_err(to_py_err)?;
        pack_venue_result(py, res, &buf)
    }

    #[pyo3(signature = (order_key, req_cl_ord_id, reason = "other", venue_code = 0, ts = 0))]
    fn engine_reject_cancel<'py>(
        &mut self,
        py: Python<'py>,
        order_key: u64,
        req_cl_ord_id: &str,
        reason: &str,
        venue_code: i32,
        ts: u64,
    ) -> PyResult<Bound<'py, PyDict>> {
        let input = VenueInput::EngineRejectCancel {
            key: key_from_u64(order_key)?,
            req_cl_ord_id: ClOrdId::try_from_bytes(req_cl_ord_id.as_bytes()).map_err(to_py_err)?,
            reason: parse_cxl_rej_reason(reason)?,
            venue_code,
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self.inner.apply(input, &mut buf).map_err(to_py_err)?;
        pack_venue_result(py, res, &buf)
    }

    #[pyo3(signature = (
        cl_ord_id,
        orig_cl_ord_id,
        report_exec_id,
        new_qty,
        ts,
        new_limit_px = None,
        new_stop_px = None,
    ))]
    #[allow(clippy::too_many_arguments)]
    fn client_replace_request<'py>(
        &mut self,
        py: Python<'py>,
        cl_ord_id: &str,
        orig_cl_ord_id: &str,
        report_exec_id: &str,
        new_qty: &Qty,
        ts: u64,
        new_limit_px: Option<&Price>,
        new_stop_px: Option<&Price>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let input = VenueInput::ClientReplaceRequest {
            cl_ord_id: ClOrdId::try_from_bytes(cl_ord_id.as_bytes()).map_err(to_py_err)?,
            orig_cl_ord_id: ClOrdId::try_from_bytes(orig_cl_ord_id.as_bytes())
                .map_err(to_py_err)?,
            report_exec_id: ExecId::try_from_bytes(report_exec_id.as_bytes()).map_err(to_py_err)?,
            new_qty: new_qty.inner,
            new_limit_px: match new_limit_px {
                Some(p) => FieldUpdate::Set(p.inner),
                None => FieldUpdate::Keep,
            },
            new_stop_px: match new_stop_px {
                Some(p) => FieldUpdate::Set(p.inner),
                None => FieldUpdate::Keep,
            },
            new_expire_at: FieldUpdate::Keep,
            new_display_qty: FieldUpdate::Keep,
            new_min_qty: FieldUpdate::Keep,
            new_price_spec: FieldUpdate::Keep,
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self.inner.apply(input, &mut buf).map_err(to_py_err)?;
        pack_venue_result(py, res, &buf)
    }

    #[pyo3(signature = (order_key, exec_id, req_cl_ord_id, new_venue_order_id = None, ts = 0))]
    fn engine_accept_replace<'py>(
        &mut self,
        py: Python<'py>,
        order_key: u64,
        exec_id: &str,
        req_cl_ord_id: &str,
        new_venue_order_id: Option<&str>,
        ts: u64,
    ) -> PyResult<Bound<'py, PyDict>> {
        let vid = new_venue_order_id
            .map(|s| VenueOrderId::try_from_bytes(s.as_bytes()))
            .transpose()
            .map_err(to_py_err)?;
        let input = VenueInput::EngineAcceptReplace {
            key: key_from_u64(order_key)?,
            exec_id: ExecId::try_from_bytes(exec_id.as_bytes()).map_err(to_py_err)?,
            req_cl_ord_id: ClOrdId::try_from_bytes(req_cl_ord_id.as_bytes()).map_err(to_py_err)?,
            new_venue_order_id: vid,
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self.inner.apply(input, &mut buf).map_err(to_py_err)?;
        pack_venue_result(py, res, &buf)
    }

    #[pyo3(signature = (order_key, ts, exec_id = None, triggered_stop_px = None, activated_limit_px = None))]
    fn engine_trigger_stop<'py>(
        &mut self,
        py: Python<'py>,
        order_key: u64,
        ts: u64,
        exec_id: Option<&str>,
        triggered_stop_px: Option<&Price>,
        activated_limit_px: Option<&Price>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let eid = exec_id
            .map(|s| ExecId::try_from_bytes(s.as_bytes()))
            .transpose()
            .map_err(to_py_err)?;
        let input = VenueInput::EngineTriggerStop {
            key: key_from_u64(order_key)?,
            exec_id: eid,
            triggered_stop_px: triggered_stop_px.map(|p| p.inner),
            activated_limit_px: activated_limit_px.map(|p| p.inner),
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self.inner.apply(input, &mut buf).map_err(to_py_err)?;
        pack_venue_result(py, res, &buf)
    }

    #[pyo3(signature = (order_key, exec_id, reason, restate_rev, new_stop_px, ts))]
    fn engine_restate<'py>(
        &mut self,
        py: Python<'py>,
        order_key: u64,
        exec_id: &str,
        reason: &str,
        restate_rev: u64,
        new_stop_px: &Price,
        ts: u64,
    ) -> PyResult<Bound<'py, PyDict>> {
        let input = VenueInput::EngineRestate {
            key: key_from_u64(order_key)?,
            exec_id: ExecId::try_from_bytes(exec_id.as_bytes()).map_err(to_py_err)?,
            reason: parse_restate_reason(reason)?,
            restate_rev,
            new_stop_px: new_stop_px.inner,
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self.inner.apply(input, &mut buf).map_err(to_py_err)?;
        pack_venue_result(py, res, &buf)
    }

    #[pyo3(signature = (order_key, exec_id, ts, expected_deadline_rev = None))]
    fn engine_expire<'py>(
        &mut self,
        py: Python<'py>,
        order_key: u64,
        exec_id: &str,
        ts: u64,
        expected_deadline_rev: Option<u64>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let input = VenueInput::EngineExpire {
            key: key_from_u64(order_key)?,
            exec_id: ExecId::try_from_bytes(exec_id.as_bytes()).map_err(to_py_err)?,
            expected_deadline_rev: expected_deadline_rev.map(DeadlineRev::new),
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self.inner.apply(input, &mut buf).map_err(to_py_err)?;
        pack_venue_result(py, res, &buf)
    }

    fn purge_order<'py>(
        &mut self,
        py: Python<'py>,
        order_key: u64,
        ts: u64,
    ) -> PyResult<Bound<'py, PyDict>> {
        let input = VenueInput::VenuePurge {
            key: key_from_u64(order_key)?,
            confirm_discard_history: true,
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self.inner.apply(input, &mut buf).map_err(to_py_err)?;
        pack_venue_result(py, res, &buf)
    }
}

/// Convergent client-side order state machine registry.
#[pyclass(module = "ordstate")]
pub struct ClientRegistry {
    inner: ordstate_core::client::ClientRegistry,
}

#[pymethods]
impl ClientRegistry {
    #[new]
    #[pyo3(signature = (config = None))]
    fn new(config: Option<&RegistryConfig>) -> PyResult<Self> {
        let cfg = config.map_or_else(
            || ordstate_core::types::config::RegistryConfig::for_orders(64, [0u8; 16]),
            |c| c.inner,
        );
        let inner = ordstate_core::client::ClientRegistry::try_new(cfg).map_err(to_py_err)?;
        Ok(Self { inner })
    }

    fn __len__(&self) -> usize {
        self.inner.len()
    }

    fn is_empty(&self) -> bool {
        self.inner.is_empty()
    }

    fn config_digest<'py>(&self, py: Python<'py>) -> Bound<'py, PyBytes> {
        PyBytes::new(py, &self.inner.config_digest())
    }

    fn last_record<'py>(&self, py: Python<'py>) -> Bound<'py, PyBytes> {
        PyBytes::new(py, self.inner.last_record())
    }

    fn set_replay_recording(&mut self, enabled: bool) {
        self.inner.set_replay_recording(enabled);
    }

    fn replay_recording(&self) -> bool {
        self.inner.replay_recording()
    }

    fn replay_record<'py>(
        &mut self,
        py: Python<'py>,
        record: &[u8],
    ) -> PyResult<Bound<'py, PyDict>> {
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self
            .inner
            .replay_record(record, &mut buf)
            .map_err(to_py_err)?;
        pack_client_result(py, res, &buf)
    }

    fn resolve_cl_ord_id(&self, cl_ord_id: &str) -> PyResult<Option<u64>> {
        let id = ClOrdId::try_from_bytes(cl_ord_id.as_bytes()).map_err(to_py_err)?;
        Ok(self.inner.resolve_cl_ord_id(&id).map(OrderKey::to_raw))
    }

    fn resolve_venue_order_id(&self, venue_order_id: &str) -> PyResult<Option<u64>> {
        let id = VenueOrderId::try_from_bytes(venue_order_id.as_bytes()).map_err(to_py_err)?;
        Ok(self.inner.resolve_venue_order_id(&id).map(OrderKey::to_raw))
    }

    fn get_order(&self, order_key: u64) -> PyResult<OrderView> {
        let key = key_from_u64(order_key)?;
        let view = self.inner.get_order(key).map_err(to_py_err)?;
        Ok(OrderView { inner: view })
    }

    #[pyo3(signature = (
        cl_ord_id,
        instrument_id,
        side,
        ord_type,
        tif,
        qty,
        ts,
        limit_px = None,
        stop_px = None,
        display_qty = None,
        min_qty = None,
        expire_at = None,
        exec_inst = 0,
        term_price_scale = None,
        term_qty_scale = None,
        user_data = 0,
    ))]
    #[allow(clippy::too_many_arguments)]
    fn send_new<'py>(
        &mut self,
        py: Python<'py>,
        cl_ord_id: &str,
        instrument_id: &str,
        side: &str,
        ord_type: &str,
        tif: &str,
        qty: &Qty,
        ts: u64,
        limit_px: Option<&Price>,
        stop_px: Option<&Price>,
        display_qty: Option<&Qty>,
        min_qty: Option<&Qty>,
        expire_at: Option<u64>,
        exec_inst: u32,
        term_price_scale: Option<u8>,
        term_qty_scale: Option<u8>,
        user_data: u64,
    ) -> PyResult<Bound<'py, PyDict>> {
        let px_scale = term_price_scale
            .or_else(|| limit_px.map(|p| p.inner.scale()))
            .or_else(|| stop_px.map(|p| p.inner.scale()))
            .unwrap_or(2);
        let qty_scale = term_qty_scale.unwrap_or_else(|| qty.inner.scale());
        let input = ClientInput::SendNew {
            cl_ord_id: ClOrdId::try_from_bytes(cl_ord_id.as_bytes()).map_err(to_py_err)?,
            instrument_id: InstrumentId::try_from_bytes(instrument_id.as_bytes())
                .map_err(to_py_err)?,
            side: parse_side(side)?,
            ord_type: parse_ord_type(ord_type)?,
            tif: parse_tif(tif)?,
            exec_inst: ExecInstFlags(exec_inst),
            term_price_scale: px_scale,
            term_qty_scale: qty_scale,
            qty: to_non_zero_qty(qty)?,
            limit_px: limit_px.map(|p| p.inner),
            stop_px: stop_px.map(|p| p.inner),
            display_qty: display_qty.map(to_non_zero_qty).transpose()?,
            min_qty: min_qty.map(to_non_zero_qty).transpose()?,
            price_spec: PriceSpec::None,
            expire_at: expire_at.map(Timestamp),
            user_data: UserData(user_data),
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self.inner.apply(input, &mut buf).map_err(to_py_err)?;
        pack_client_result(py, res, &buf)
    }

    #[pyo3(signature = (order_key, ts, cl_ord_id = None, venue_order_id = None))]
    fn on_ack_new<'py>(
        &mut self,
        py: Python<'py>,
        order_key: u64,
        ts: u64,
        cl_ord_id: Option<&str>,
        venue_order_id: Option<&str>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let input = ClientInput::OnAckNew {
            target: OrderRef::Key(key_from_u64(order_key)?),
            cl_ord_id: cl_ord_id
                .map(|s| ClOrdId::try_from_bytes(s.as_bytes()))
                .transpose()
                .map_err(to_py_err)?,
            venue_order_id: venue_order_id
                .map(|s| VenueOrderId::try_from_bytes(s.as_bytes()))
                .transpose()
                .map_err(to_py_err)?,
            obs_boundary: None,
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self.inner.apply(input, &mut buf).map_err(to_py_err)?;
        pack_client_result(py, res, &buf)
    }

    #[pyo3(signature = (order_key, ts, reason = "other", venue_code = 0, cl_ord_id = None, venue_order_id = None))]
    fn on_reject_new<'py>(
        &mut self,
        py: Python<'py>,
        order_key: u64,
        ts: u64,
        reason: &str,
        venue_code: i32,
        cl_ord_id: Option<&str>,
        venue_order_id: Option<&str>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let input = ClientInput::OnRejectNew {
            target: OrderRef::Key(key_from_u64(order_key)?),
            cl_ord_id: cl_ord_id
                .map(|s| ClOrdId::try_from_bytes(s.as_bytes()))
                .transpose()
                .map_err(to_py_err)?,
            venue_order_id: venue_order_id
                .map(|s| VenueOrderId::try_from_bytes(s.as_bytes()))
                .transpose()
                .map_err(to_py_err)?,
            obs_boundary: None,
            reason: parse_ord_rej_reason(reason)?,
            venue_code,
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self.inner.apply(input, &mut buf).map_err(to_py_err)?;
        pack_client_result(py, res, &buf)
    }

    #[pyo3(signature = (
        order_key,
        exec_id,
        last_qty,
        last_px,
        ts,
        reported_cum = None,
        reported_leaves = None,
        reported_avg_px = None,
        cl_ord_id = None,
        venue_order_id = None,
        freshness_proven = false,
    ))]
    #[allow(clippy::too_many_arguments)]
    fn on_execution<'py>(
        &mut self,
        py: Python<'py>,
        order_key: u64,
        exec_id: &str,
        last_qty: &Qty,
        last_px: &Price,
        ts: u64,
        reported_cum: Option<&Qty>,
        reported_leaves: Option<&Qty>,
        reported_avg_px: Option<&Price>,
        cl_ord_id: Option<&str>,
        venue_order_id: Option<&str>,
        freshness_proven: bool,
    ) -> PyResult<Bound<'py, PyDict>> {
        let input = ClientInput::OnExecution {
            target: OrderRef::Key(key_from_u64(order_key)?),
            cl_ord_id: cl_ord_id
                .map(|s| ClOrdId::try_from_bytes(s.as_bytes()))
                .transpose()
                .map_err(to_py_err)?,
            venue_order_id: venue_order_id
                .map(|s| VenueOrderId::try_from_bytes(s.as_bytes()))
                .transpose()
                .map_err(to_py_err)?,
            obs_boundary: None,
            exec_id: ExecId::try_from_bytes(exec_id.as_bytes()).map_err(to_py_err)?,
            last_qty: to_non_zero_qty(last_qty)?,
            last_px: last_px.inner,
            reported_cum: reported_cum.map(|q| q.inner),
            reported_leaves: reported_leaves.map(|q| q.inner),
            reported_avg_px: reported_avg_px.map(|p| p.inner),
            reported_status: None,
            alias_segment: None,
            freshness_proven,
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self.inner.apply(input, &mut buf).map_err(to_py_err)?;
        pack_client_result(py, res, &buf)
    }

    fn send_cancel<'py>(
        &mut self,
        py: Python<'py>,
        req_cl_ord_id: &str,
        order_key: u64,
        ts: u64,
    ) -> PyResult<Bound<'py, PyDict>> {
        let input = ClientInput::SendCancel {
            req_cl_ord_id: ClOrdId::try_from_bytes(req_cl_ord_id.as_bytes()).map_err(to_py_err)?,
            target: OrderRef::Key(key_from_u64(order_key)?),
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self.inner.apply(input, &mut buf).map_err(to_py_err)?;
        pack_client_result(py, res, &buf)
    }

    #[pyo3(signature = (order_key, ts, cl_ord_id = None, venue_order_id = None, reported_cum = None))]
    fn on_canceled<'py>(
        &mut self,
        py: Python<'py>,
        order_key: u64,
        ts: u64,
        cl_ord_id: Option<&str>,
        venue_order_id: Option<&str>,
        reported_cum: Option<&Qty>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let input = ClientInput::OnCanceled {
            target: OrderRef::Key(key_from_u64(order_key)?),
            cl_ord_id: cl_ord_id
                .map(|s| ClOrdId::try_from_bytes(s.as_bytes()))
                .transpose()
                .map_err(to_py_err)?,
            venue_order_id: venue_order_id
                .map(|s| VenueOrderId::try_from_bytes(s.as_bytes()))
                .transpose()
                .map_err(to_py_err)?,
            obs_boundary: None,
            reported_cum: reported_cum.map(|q| q.inner),
            reported_leaves: None,
            reported_avg_px: None,
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self.inner.apply(input, &mut buf).map_err(to_py_err)?;
        pack_client_result(py, res, &buf)
    }

    #[pyo3(signature = (req_cl_ord_id, order_key, new_qty, ts, new_limit_px = None, new_stop_px = None))]
    fn send_replace<'py>(
        &mut self,
        py: Python<'py>,
        req_cl_ord_id: &str,
        order_key: u64,
        new_qty: &Qty,
        ts: u64,
        new_limit_px: Option<&Price>,
        new_stop_px: Option<&Price>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let input = ClientInput::SendReplace {
            req_cl_ord_id: ClOrdId::try_from_bytes(req_cl_ord_id.as_bytes()).map_err(to_py_err)?,
            target: OrderRef::Key(key_from_u64(order_key)?),
            new_qty: to_non_zero_qty(new_qty)?,
            new_limit_px: match new_limit_px {
                Some(p) => FieldUpdate::Set(p.inner),
                None => FieldUpdate::Keep,
            },
            new_stop_px: match new_stop_px {
                Some(p) => FieldUpdate::Set(p.inner),
                None => FieldUpdate::Keep,
            },
            new_expire_at: FieldUpdate::Keep,
            new_display_qty: FieldUpdate::Keep,
            new_min_qty: FieldUpdate::Keep,
            new_price_spec: FieldUpdate::Keep,
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self.inner.apply(input, &mut buf).map_err(to_py_err)?;
        pack_client_result(py, res, &buf)
    }

    #[pyo3(signature = (
        order_key,
        new_qty,
        ts,
        req_cl_ord_id = None,
        unsolicited = false,
        new_limit_px = None,
        new_stop_px = None,
        new_venue_order_id = None,
        resets_cum_baseline = false,
    ))]
    #[allow(clippy::too_many_arguments)]
    fn on_replaced<'py>(
        &mut self,
        py: Python<'py>,
        order_key: u64,
        new_qty: &Qty,
        ts: u64,
        req_cl_ord_id: Option<&str>,
        unsolicited: bool,
        new_limit_px: Option<&Price>,
        new_stop_px: Option<&Price>,
        new_venue_order_id: Option<&str>,
        resets_cum_baseline: bool,
    ) -> PyResult<Bound<'py, PyDict>> {
        let input = ClientInput::OnReplaced {
            target: OrderRef::Key(key_from_u64(order_key)?),
            cl_ord_id: None,
            venue_order_id: None,
            obs_boundary: None,
            req_cl_ord_id: req_cl_ord_id
                .map(|s| ClOrdId::try_from_bytes(s.as_bytes()))
                .transpose()
                .map_err(to_py_err)?,
            unsolicited,
            new_venue_order_id: new_venue_order_id
                .map(|s| VenueOrderId::try_from_bytes(s.as_bytes()))
                .transpose()
                .map_err(to_py_err)?,
            new_qty: to_non_zero_qty(new_qty)?,
            new_limit_px: match new_limit_px {
                Some(p) => FieldUpdate::Set(p.inner),
                None => FieldUpdate::Keep,
            },
            new_stop_px: match new_stop_px {
                Some(p) => FieldUpdate::Set(p.inner),
                None => FieldUpdate::Keep,
            },
            new_expire_at: FieldUpdate::Keep,
            new_display_qty: FieldUpdate::Keep,
            new_min_qty: FieldUpdate::Keep,
            new_price_spec: FieldUpdate::Keep,
            resets_cum_baseline,
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self.inner.apply(input, &mut buf).map_err(to_py_err)?;
        pack_client_result(py, res, &buf)
    }

    fn purge_order<'py>(
        &mut self,
        py: Python<'py>,
        order_key: u64,
        ts: u64,
    ) -> PyResult<Bound<'py, PyDict>> {
        let input = ClientInput::ClientPurge {
            key: key_from_u64(order_key)?,
            confirm_discard_history: true,
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self.inner.apply(input, &mut buf).map_err(to_py_err)?;
        pack_client_result(py, res, &buf)
    }
}

/// Native Python extension module for `ordstate`.
#[pymodule]
fn _ordstate(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    m.add_class::<Price>()?;
    m.add_class::<Qty>()?;
    m.add_class::<RegistryConfig>()?;
    m.add_class::<OrderView>()?;
    m.add_class::<VenueRegistry>()?;
    m.add_class::<ClientRegistry>()?;
    Ok(())
}
