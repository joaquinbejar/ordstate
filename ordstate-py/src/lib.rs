//! Python bindings for `ordstate-core` built with PyO3 + maturin (`abi3-py39`).

use ordstate_core::prelude::*;
use ordstate_core::state::order::{PendingCancel, PendingReplace};
use pyo3::exceptions::PyValueError;
use pyo3::intern;
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyBytes, PyDict, PyList, PyString, PyTuple};

use std::collections::HashSet;
use std::sync::OnceLock;

fn to_py_err<E: core::fmt::Display>(err: E) -> PyErr {
    PyValueError::new_err(err.to_string())
}

fn to_py_err_with_create_hint<E: core::fmt::Display>(err: E) -> PyErr {
    let msg = err.to_string();
    if msg.contains("is finer than immutable order term scale") {
        return PyValueError::new_err(format!(
            "{msg}; pass explicit term_price_scale / term_qty_scale when creating the order to allow finer decimal precision"
        ));
    }
    PyValueError::new_err(msg)
}

fn to_py_err_explicit_scale<E: core::fmt::Display>(err: E) -> PyErr {
    let msg = err.to_string();
    if msg.contains("is finer than immutable order term scale") {
        return PyValueError::new_err(format!(
            "{msg}; increase term_price_scale / term_qty_scale or pass values representable at the chosen scale"
        ));
    }
    PyValueError::new_err(msg)
}

fn normalize_price_to_max_scale(
    px: ordstate_core::types::fixed::Price,
    target_scale: u8,
) -> ordstate_core::types::fixed::Price {
    let mut mantissa = px.mantissa();
    let mut scale = px.scale();
    while scale > target_scale && mantissa % 10 == 0 {
        mantissa /= 10;
        scale -= 1;
    }
    ordstate_core::types::fixed::Price::try_new(mantissa, scale).unwrap_or(px)
}

fn normalize_qty_to_max_scale(
    qty: ordstate_core::types::fixed::Qty,
    target_scale: u8,
) -> ordstate_core::types::fixed::Qty {
    let mut mantissa = qty.mantissa();
    let mut scale = qty.scale();
    while scale > target_scale && mantissa % 10 == 0 {
        mantissa /= 10;
        scale -= 1;
    }
    ordstate_core::types::fixed::Qty::try_new(mantissa, scale).unwrap_or(qty)
}

fn normalize_price_spec_to_max_scale(spec: PriceSpec, target_scale: u8) -> PriceSpec {
    match spec {
        PriceSpec::None => PriceSpec::None,
        PriceSpec::Peg(mut peg) => {
            peg.offset = peg
                .offset
                .map(|p| normalize_price_to_max_scale(p, target_scale));
            PriceSpec::Peg(peg)
        }
        PriceSpec::Trail(mut trail) => {
            if let TrailOffset::Absolute(p) = trail.offset {
                trail.offset = TrailOffset::Absolute(normalize_price_to_max_scale(p, target_scale));
            }
            trail.limit_offset = trail
                .limit_offset
                .map(|p| normalize_price_to_max_scale(p, target_scale));
            PriceSpec::Trail(trail)
        }
    }
}

fn bytes_to_py_str<'py>(py: Python<'py>, bytes: &[u8]) -> Bound<'py, PyString> {
    match core::str::from_utf8(bytes) {
        Ok(s) => PyString::new(py, s),
        Err(_) => {
            let owned = String::from_utf8_lossy(bytes);
            PyString::new(py, &owned)
        }
    }
}

fn parse_side(s: &str) -> PyResult<Side> {
    if s.eq_ignore_ascii_case("buy") || s == "1" {
        Ok(Side::Buy)
    } else if s.eq_ignore_ascii_case("sell") || s == "2" {
        Ok(Side::Sell)
    } else {
        Err(PyValueError::new_err(format!("invalid side: {s}")))
    }
}

fn side_str(side: Side) -> &'static str {
    match side {
        Side::Buy => "buy",
        Side::Sell => "sell",
    }
}

fn side_py<'py>(py: Python<'py>, side: Side) -> &'py Bound<'py, PyString> {
    match side {
        Side::Buy => intern!(py, "buy"),
        Side::Sell => intern!(py, "sell"),
    }
}

fn parse_ord_type(s: &str) -> PyResult<OrdType> {
    if s.eq_ignore_ascii_case("market") || s == "1" {
        Ok(OrdType::Market)
    } else if s.eq_ignore_ascii_case("limit") || s == "2" {
        Ok(OrdType::Limit)
    } else if s.eq_ignore_ascii_case("stop") || s == "3" {
        Ok(OrdType::Stop)
    } else if s.eq_ignore_ascii_case("stop_limit")
        || s.eq_ignore_ascii_case("stoplimit")
        || s == "4"
    {
        Ok(OrdType::StopLimit)
    } else if s.eq_ignore_ascii_case("trailing_stop") || s.eq_ignore_ascii_case("trailingstop") {
        Ok(OrdType::TrailingStop)
    } else if s.eq_ignore_ascii_case("trailing_stop_limit")
        || s.eq_ignore_ascii_case("trailingstoplimit")
    {
        Ok(OrdType::TrailingStopLimit)
    } else if s.eq_ignore_ascii_case("pegged") || s.eq_ignore_ascii_case("p") {
        Ok(OrdType::Pegged)
    } else {
        Err(PyValueError::new_err(format!("invalid ord_type: {s}")))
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

fn ord_type_py<'py>(py: Python<'py>, t: OrdType) -> &'py Bound<'py, PyString> {
    match t {
        OrdType::Market => intern!(py, "market"),
        OrdType::Limit => intern!(py, "limit"),
        OrdType::Stop => intern!(py, "stop"),
        OrdType::StopLimit => intern!(py, "stop_limit"),
        OrdType::TrailingStop => intern!(py, "trailing_stop"),
        OrdType::TrailingStopLimit => intern!(py, "trailing_stop_limit"),
        OrdType::Pegged => intern!(py, "pegged"),
    }
}

fn parse_peg_ref_price(s: &str) -> PyResult<PegRefPrice> {
    if s.eq_ignore_ascii_case("primary") || s == "0" || s.eq_ignore_ascii_case("r") {
        Ok(PegRefPrice::Primary)
    } else if s.eq_ignore_ascii_case("market") || s == "1" || s.eq_ignore_ascii_case("p") {
        Ok(PegRefPrice::Market)
    } else if s.eq_ignore_ascii_case("midpoint")
        || s.eq_ignore_ascii_case("mid")
        || s == "2"
        || s.eq_ignore_ascii_case("m")
    {
        Ok(PegRefPrice::Midpoint)
    } else if s.eq_ignore_ascii_case("last") || s == "3" || s.eq_ignore_ascii_case("l") {
        Ok(PegRefPrice::Last)
    } else {
        Err(PyValueError::new_err(format!("invalid peg ref_price: {s}")))
    }
}

fn peg_ref_price_str(r: PegRefPrice) -> &'static str {
    match r {
        PegRefPrice::Primary => "primary",
        PegRefPrice::Market => "market",
        PegRefPrice::Midpoint => "midpoint",
        PegRefPrice::Last => "last",
    }
}

fn check_price_spec_keys(dict: &Bound<'_, PyDict>, kind: &str, allowed: &[&str]) -> PyResult<()> {
    for (k, _) in dict.iter() {
        let key: String = k
            .extract()
            .map_err(|_| PyValueError::new_err("price_spec keys must be strings"))?;
        if !allowed.contains(&key.as_str()) {
            return Err(PyValueError::new_err(format!(
                "unknown key '{key}' in {kind} price_spec"
            )));
        }
    }
    Ok(())
}

fn extract_opt_price_from_keys(
    dict: &Bound<'_, PyDict>,
    kind: &str,
    k1: &str,
    k2: &str,
) -> PyResult<Option<ordstate_core::types::fixed::Price>> {
    let v1 = match dict.get_item(k1)? {
        Some(v) if !v.is_none() => Some(v.extract::<PyRef<'_, Price>>()?.inner),
        _ => None,
    };
    let v2 = match dict.get_item(k2)? {
        Some(v) if !v.is_none() => Some(v.extract::<PyRef<'_, Price>>()?.inner),
        _ => None,
    };
    match (v1, v2) {
        (Some(_), Some(_)) => Err(PyValueError::new_err(format!(
            "{kind} price_spec cannot specify both '{k1}' and '{k2}'"
        ))),
        (Some(p), None) | (None, Some(p)) => Ok(Some(p)),
        (None, None) => Ok(None),
    }
}

fn parse_price_spec(spec: Option<&Bound<'_, PyDict>>) -> PyResult<PriceSpec> {
    let Some(dict) = spec else {
        return Ok(PriceSpec::None);
    };
    let kind: String = dict
        .get_item("kind")?
        .ok_or_else(|| PyValueError::new_err("price_spec dict requires 'kind'"))?
        .extract()?;
    if kind.eq_ignore_ascii_case("none") {
        check_price_spec_keys(dict, "none", &["kind"])?;
        Ok(PriceSpec::None)
    } else if kind.eq_ignore_ascii_case("peg") {
        check_price_spec_keys(dict, "peg", &["kind", "ref_price", "offset", "offset_px"])?;
        let ref_s: String = dict
            .get_item("ref_price")?
            .ok_or_else(|| PyValueError::new_err("peg price_spec requires 'ref_price'"))?
            .extract()?;
        let ref_price = parse_peg_ref_price(&ref_s)?;
        let offset = extract_opt_price_from_keys(dict, "peg", "offset", "offset_px")?;
        Ok(PriceSpec::Peg(PegSpec { ref_price, offset }))
    } else if kind.eq_ignore_ascii_case("trail") {
        check_price_spec_keys(
            dict,
            "trail",
            &["kind", "offset_px", "offset", "offset_bps", "limit_offset"],
        )?;
        let offset_px = extract_opt_price_from_keys(dict, "trail", "offset_px", "offset")?;
        let offset_bps = match dict.get_item("offset_bps")? {
            Some(v) if !v.is_none() => {
                if v.is_instance_of::<PyBool>() {
                    return Err(PyValueError::new_err(
                        "trail price_spec 'offset_bps' must be an int, not bool",
                    ));
                }
                Some(v.extract::<u32>()?)
            }
            _ => None,
        };
        let offset = match (offset_px, offset_bps) {
            (Some(px), None) => TrailOffset::Absolute(px),
            (None, Some(bps)) => TrailOffset::Bps(bps),
            (Some(_), Some(_)) => {
                return Err(PyValueError::new_err(
                    "trail price_spec cannot specify both 'offset_px' and 'offset_bps'",
                ));
            }
            (None, None) => {
                return Err(PyValueError::new_err(
                    "trail price_spec requires either 'offset_px' or 'offset_bps'",
                ));
            }
        };
        let limit_offset = match dict.get_item("limit_offset")? {
            Some(v) if !v.is_none() => Some(v.extract::<PyRef<'_, Price>>()?.inner),
            _ => None,
        };
        Ok(PriceSpec::Trail(TrailSpec {
            offset,
            limit_offset,
        }))
    } else {
        Err(PyValueError::new_err(format!(
            "invalid price_spec kind: {kind}"
        )))
    }
}

/// Sentinel object passed to tri-state replace/restate arguments to clear an optional field.
#[pyclass(frozen, name = "_ClearType", module = "ordstate")]
#[derive(Clone, Copy, Debug)]
struct ClearSentinel;

static CLEAR_SINGLETON: OnceLock<Py<ClearSentinel>> = OnceLock::new();

fn clear_singleton(py: Python<'_>) -> PyResult<Py<ClearSentinel>> {
    if let Some(existing) = CLEAR_SINGLETON.get() {
        return Ok(existing.clone_ref(py));
    }
    let created = Py::new(py, ClearSentinel)?;
    let _ = CLEAR_SINGLETON.set(created.clone_ref(py));
    Ok(CLEAR_SINGLETON.get().map_or(created, |s| s.clone_ref(py)))
}

#[pymethods]
impl ClearSentinel {
    fn __repr__(&self) -> &'static str {
        "CLEAR"
    }

    fn __copy__(slf: Py<Self>) -> Py<Self> {
        slf
    }

    fn __deepcopy__(slf: Py<Self>, _memo: &Bound<'_, PyAny>) -> Py<Self> {
        slf
    }

    fn __reduce__(&self) -> &'static str {
        "CLEAR"
    }
}

fn parse_field_update_price(
    v: Option<&Bound<'_, PyAny>>,
) -> PyResult<FieldUpdate<ordstate_core::types::fixed::Price>> {
    match v {
        None => Ok(FieldUpdate::Keep),
        Some(obj) if obj.is_none() => Ok(FieldUpdate::Keep),
        Some(obj) if obj.is_instance_of::<ClearSentinel>() => Ok(FieldUpdate::Clear),
        Some(obj) => Ok(FieldUpdate::Set(obj.extract::<PyRef<'_, Price>>()?.inner)),
    }
}

fn parse_field_update_qty(
    v: Option<&Bound<'_, PyAny>>,
) -> PyResult<FieldUpdate<ordstate_core::types::fixed::Qty>> {
    match v {
        None => Ok(FieldUpdate::Keep),
        Some(obj) if obj.is_none() => Ok(FieldUpdate::Keep),
        Some(obj) if obj.is_instance_of::<ClearSentinel>() => Ok(FieldUpdate::Clear),
        Some(obj) => Ok(FieldUpdate::Set(obj.extract::<PyRef<'_, Qty>>()?.inner)),
    }
}

fn parse_field_update_nz_qty(v: Option<&Bound<'_, PyAny>>) -> PyResult<FieldUpdate<NonZeroQty>> {
    match v {
        None => Ok(FieldUpdate::Keep),
        Some(obj) if obj.is_none() => Ok(FieldUpdate::Keep),
        Some(obj) if obj.is_instance_of::<ClearSentinel>() => Ok(FieldUpdate::Clear),
        Some(obj) => {
            let q = obj.extract::<PyRef<'_, Qty>>()?;
            Ok(FieldUpdate::Set(to_non_zero_qty(&q)?))
        }
    }
}

fn parse_field_update_ts(v: Option<&Bound<'_, PyAny>>) -> PyResult<FieldUpdate<Timestamp>> {
    match v {
        None => Ok(FieldUpdate::Keep),
        Some(obj) if obj.is_none() => Ok(FieldUpdate::Keep),
        Some(obj) if obj.is_instance_of::<ClearSentinel>() => Ok(FieldUpdate::Clear),
        Some(obj) => {
            if obj.is_instance_of::<PyBool>() {
                return Err(PyValueError::new_err(
                    "new_expire_at must be an int, CLEAR, or None, not bool",
                ));
            }
            Ok(FieldUpdate::Set(Timestamp(obj.extract::<u64>()?)))
        }
    }
}

fn parse_field_update_price_spec(v: Option<&Bound<'_, PyAny>>) -> PyResult<FieldUpdate<PriceSpec>> {
    match v {
        None => Ok(FieldUpdate::Keep),
        Some(obj) if obj.is_none() => Ok(FieldUpdate::Keep),
        Some(obj) if obj.is_instance_of::<ClearSentinel>() => Ok(FieldUpdate::Clear),
        Some(obj) => {
            let dict = obj.downcast::<PyDict>().map_err(|_| {
                PyValueError::new_err("new_price_spec must be a dict, CLEAR, or None")
            })?;
            Ok(FieldUpdate::Set(parse_price_spec(Some(dict))?))
        }
    }
}

fn price_spec_max_scale(spec: PriceSpec) -> Option<u8> {
    match spec {
        PriceSpec::None => None,
        PriceSpec::Peg(p) => p.offset.map(ordstate_core::types::fixed::Price::scale),
        PriceSpec::Trail(t) => {
            let mut max_s: Option<u8> = match t.offset {
                TrailOffset::Absolute(p) => Some(p.scale()),
                TrailOffset::Bps(_) => None,
            };
            if let Some(lo) = t.limit_offset {
                max_s = Some(max_s.map_or(lo.scale(), |m| m.max(lo.scale())));
            }
            max_s
        }
    }
}

fn price_spec_to_py<'py>(py: Python<'py>, spec: PriceSpec) -> PyResult<Option<Bound<'py, PyDict>>> {
    match spec {
        PriceSpec::None => Ok(None),
        PriceSpec::Peg(peg) => {
            let d = PyDict::new(py);
            d.set_item(intern!(py, "kind"), intern!(py, "peg"))?;
            d.set_item(intern!(py, "ref_price"), peg_ref_price_str(peg.ref_price))?;
            d.set_item(
                intern!(py, "offset"),
                peg.offset
                    .map(|p| Py::new(py, Price { inner: p }))
                    .transpose()?,
            )?;
            Ok(Some(d))
        }
        PriceSpec::Trail(trail) => {
            let d = PyDict::new(py);
            d.set_item(intern!(py, "kind"), intern!(py, "trail"))?;
            match trail.offset {
                TrailOffset::Absolute(px) => {
                    d.set_item(intern!(py, "offset_px"), Py::new(py, Price { inner: px })?)?;
                    d.set_item(intern!(py, "offset_bps"), py.None())?;
                }
                TrailOffset::Bps(bps) => {
                    d.set_item(intern!(py, "offset_px"), py.None())?;
                    d.set_item(intern!(py, "offset_bps"), bps)?;
                }
            }
            d.set_item(
                intern!(py, "limit_offset"),
                trail
                    .limit_offset
                    .map(|p| Py::new(py, Price { inner: p }))
                    .transpose()?,
            )?;
            Ok(Some(d))
        }
    }
}

fn field_update_to_dict<'py, T, F>(
    py: Python<'py>,
    upd: FieldUpdate<T>,
    conv: F,
) -> PyResult<Bound<'py, PyDict>>
where
    F: FnOnce(Python<'py>, T) -> PyResult<Py<PyAny>>,
{
    let d = PyDict::new(py);
    match upd {
        FieldUpdate::Keep => {
            d.set_item(intern!(py, "op"), intern!(py, "keep"))?;
        }
        FieldUpdate::Clear => {
            d.set_item(intern!(py, "op"), intern!(py, "clear"))?;
        }
        FieldUpdate::Set(v) => {
            d.set_item(intern!(py, "op"), intern!(py, "set"))?;
            d.set_item(intern!(py, "value"), conv(py, v)?)?;
        }
    }
    Ok(d)
}

fn replace_terms_to_dict<'py>(py: Python<'py>, t: &ReplaceTerms) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item(
        intern!(py, "new_qty"),
        Py::new(
            py,
            Qty {
                inner: t.new_qty.as_qty(),
            },
        )?,
    )?;
    d.set_item(
        intern!(py, "new_limit_px"),
        field_update_to_dict(py, t.new_limit_px, |py, p| {
            Ok(Py::new(py, Price { inner: p })?.into_any())
        })?,
    )?;
    d.set_item(
        intern!(py, "new_stop_px"),
        field_update_to_dict(py, t.new_stop_px, |py, p| {
            Ok(Py::new(py, Price { inner: p })?.into_any())
        })?,
    )?;
    d.set_item(
        intern!(py, "new_expire_at"),
        field_update_to_dict(py, t.new_expire_at, |py, ts| {
            Ok(ts.0.into_pyobject(py)?.into_any().unbind())
        })?,
    )?;
    d.set_item(
        intern!(py, "new_display_qty"),
        field_update_to_dict(py, t.new_display_qty, |py, q| {
            Ok(Py::new(py, Qty { inner: q.as_qty() })?.into_any())
        })?,
    )?;
    d.set_item(
        intern!(py, "new_min_qty"),
        field_update_to_dict(py, t.new_min_qty, |py, q| {
            Ok(Py::new(py, Qty { inner: q.as_qty() })?.into_any())
        })?,
    )?;
    d.set_item(
        intern!(py, "new_price_spec"),
        field_update_to_dict(py, t.new_price_spec, |py, ps| {
            match price_spec_to_py(py, ps)? {
                Some(dict) => Ok(dict.into_any().unbind()),
                None => Ok(py.None()),
            }
        })?,
    )?;
    Ok(d)
}

fn parse_tif(s: &str) -> PyResult<TimeInForce> {
    if s.eq_ignore_ascii_case("day") || s == "0" {
        Ok(TimeInForce::Day)
    } else if s.eq_ignore_ascii_case("gtc") || s == "1" {
        Ok(TimeInForce::Gtc)
    } else if s.eq_ignore_ascii_case("opg") || s.eq_ignore_ascii_case("at_the_open") || s == "2" {
        Ok(TimeInForce::AtTheOpen)
    } else if s.eq_ignore_ascii_case("ioc") || s == "3" {
        Ok(TimeInForce::Ioc)
    } else if s.eq_ignore_ascii_case("fok") || s == "4" {
        Ok(TimeInForce::Fok)
    } else if s.eq_ignore_ascii_case("gtd") || s == "6" {
        Ok(TimeInForce::Gtd)
    } else if s.eq_ignore_ascii_case("atc") || s.eq_ignore_ascii_case("at_the_close") || s == "7" {
        Ok(TimeInForce::AtTheClose)
    } else {
        Err(PyValueError::new_err(format!("invalid tif: {s}")))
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

fn tif_py<'py>(py: Python<'py>, t: TimeInForce) -> &'py Bound<'py, PyString> {
    match t {
        TimeInForce::Day => intern!(py, "day"),
        TimeInForce::Gtc => intern!(py, "gtc"),
        TimeInForce::AtTheOpen => intern!(py, "at_the_open"),
        TimeInForce::Ioc => intern!(py, "ioc"),
        TimeInForce::Fok => intern!(py, "fok"),
        TimeInForce::Gtd => intern!(py, "gtd"),
        TimeInForce::AtTheClose => intern!(py, "at_the_close"),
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

fn ord_status_py<'py>(py: Python<'py>, s: OrdStatus) -> &'py Bound<'py, PyString> {
    match s {
        OrdStatus::New => intern!(py, "new"),
        OrdStatus::PartiallyFilled => intern!(py, "partially_filled"),
        OrdStatus::Filled => intern!(py, "filled"),
        OrdStatus::Canceled => intern!(py, "canceled"),
        OrdStatus::PendingCancel => intern!(py, "pending_cancel"),
        OrdStatus::Rejected => intern!(py, "rejected"),
        OrdStatus::PendingNew => intern!(py, "pending_new"),
        OrdStatus::Expired => intern!(py, "expired"),
        OrdStatus::PendingReplace => intern!(py, "pending_replace"),
    }
}

fn parse_ack_state(s: &str) -> PyResult<AckState> {
    if s.eq_ignore_ascii_case("unacknowledged") {
        Ok(AckState::Unacknowledged)
    } else if s.eq_ignore_ascii_case("acknowledged") {
        Ok(AckState::Acknowledged)
    } else {
        Err(PyValueError::new_err(format!("invalid ack state: {s}")))
    }
}

fn ack_state_str(a: AckState) -> &'static str {
    match a {
        AckState::Unacknowledged => "unacknowledged",
        AckState::Acknowledged => "acknowledged",
    }
}

fn parse_closure_state(s: &str) -> PyResult<ClosureState> {
    if s.eq_ignore_ascii_case("open") {
        Ok(ClosureState::Open)
    } else if s.eq_ignore_ascii_case("rejected") {
        Ok(ClosureState::Rejected)
    } else if s.eq_ignore_ascii_case("canceled") {
        Ok(ClosureState::Canceled)
    } else if s.eq_ignore_ascii_case("expired") {
        Ok(ClosureState::Expired)
    } else {
        Err(PyValueError::new_err(format!("invalid closure state: {s}")))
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

fn closure_state_py<'py>(py: Python<'py>, c: ClosureState) -> &'py Bound<'py, PyString> {
    match c {
        ClosureState::Open => intern!(py, "open"),
        ClosureState::Rejected => intern!(py, "rejected"),
        ClosureState::Canceled => intern!(py, "canceled"),
        ClosureState::Expired => intern!(py, "expired"),
    }
}

fn closure_source_py<'py>(py: Python<'py>, c: ClosureSource) -> &'py Bound<'py, PyString> {
    match c {
        ClosureSource::VenueFact => intern!(py, "venue_fact"),
        ClosureSource::LocalInference => intern!(py, "local_inference"),
    }
}

fn exec_type_py<'py>(py: Python<'py>, e: ExecType) -> &'py Bound<'py, PyString> {
    match e {
        ExecType::New => intern!(py, "new"),
        ExecType::Canceled => intern!(py, "canceled"),
        ExecType::Replaced => intern!(py, "replaced"),
        ExecType::PendingCancel => intern!(py, "pending_cancel"),
        ExecType::Rejected => intern!(py, "rejected"),
        ExecType::Expired => intern!(py, "expired"),
        ExecType::Restated => intern!(py, "restated"),
        ExecType::Trade => intern!(py, "trade"),
        ExecType::TradeCorrect => intern!(py, "trade_correct"),
        ExecType::TradeCancel => intern!(py, "trade_cancel"),
        ExecType::OrderStatus => intern!(py, "order_status"),
    }
}

fn parse_ord_rej_reason(s: &str) -> PyResult<OrdRejReason> {
    if s.eq_ignore_ascii_case("other") {
        Ok(OrdRejReason::Other)
    } else if s.eq_ignore_ascii_case("unknown_symbol") {
        Ok(OrdRejReason::UnknownSymbol)
    } else if s.eq_ignore_ascii_case("exchange_closed") {
        Ok(OrdRejReason::ExchangeClosed)
    } else if s.eq_ignore_ascii_case("order_exceeds_limit") {
        Ok(OrdRejReason::OrderExceedsLimit)
    } else if s.eq_ignore_ascii_case("too_late_to_enter") {
        Ok(OrdRejReason::TooLateToEnter)
    } else if s.eq_ignore_ascii_case("unknown_order") {
        Ok(OrdRejReason::UnknownOrder)
    } else if s.eq_ignore_ascii_case("duplicate_order") {
        Ok(OrdRejReason::DuplicateOrder)
    } else if s.eq_ignore_ascii_case("invalid_order_params") {
        Ok(OrdRejReason::InvalidOrderParams)
    } else {
        Err(PyValueError::new_err(format!(
            "invalid ord_rej_reason: {s}"
        )))
    }
}

fn ord_rej_reason_py<'py>(py: Python<'py>, r: OrdRejReason) -> &'py Bound<'py, PyString> {
    match r {
        OrdRejReason::Other => intern!(py, "other"),
        OrdRejReason::UnknownSymbol => intern!(py, "unknown_symbol"),
        OrdRejReason::ExchangeClosed => intern!(py, "exchange_closed"),
        OrdRejReason::OrderExceedsLimit => intern!(py, "order_exceeds_limit"),
        OrdRejReason::TooLateToEnter => intern!(py, "too_late_to_enter"),
        OrdRejReason::UnknownOrder => intern!(py, "unknown_order"),
        OrdRejReason::DuplicateOrder => intern!(py, "duplicate_order"),
        OrdRejReason::InvalidOrderParams => intern!(py, "invalid_order_params"),
        _ => intern!(py, "other"),
    }
}

fn parse_cxl_rej_reason(s: &str) -> PyResult<CxlRejReason> {
    if s.eq_ignore_ascii_case("too_late_to_cancel") {
        Ok(CxlRejReason::TooLateToCancel)
    } else if s.eq_ignore_ascii_case("unknown_order") {
        Ok(CxlRejReason::UnknownOrder)
    } else if s.eq_ignore_ascii_case("broker_option") {
        Ok(CxlRejReason::BrokerOption)
    } else if s.eq_ignore_ascii_case("already_pending") {
        Ok(CxlRejReason::AlreadyPending)
    } else if s.eq_ignore_ascii_case("duplicate_cl_ord_id") {
        Ok(CxlRejReason::DuplicateClOrdId)
    } else if s.eq_ignore_ascii_case("other") {
        Ok(CxlRejReason::Other)
    } else {
        Err(PyValueError::new_err(format!(
            "invalid cxl_rej_reason: {s}"
        )))
    }
}

fn cxl_rej_reason_py<'py>(py: Python<'py>, r: CxlRejReason) -> &'py Bound<'py, PyString> {
    match r {
        CxlRejReason::TooLateToCancel => intern!(py, "too_late_to_cancel"),
        CxlRejReason::UnknownOrder => intern!(py, "unknown_order"),
        CxlRejReason::BrokerOption => intern!(py, "broker_option"),
        CxlRejReason::AlreadyPending => intern!(py, "already_pending"),
        CxlRejReason::DuplicateClOrdId => intern!(py, "duplicate_cl_ord_id"),
        CxlRejReason::Other => intern!(py, "other"),
        _ => intern!(py, "other"),
    }
}

fn parse_cxl_rej_response_to(s: &str) -> PyResult<CxlRejResponseTo> {
    if s.eq_ignore_ascii_case("cancel") || s == "1" {
        Ok(CxlRejResponseTo::Cancel)
    } else if s.eq_ignore_ascii_case("cancel_replace")
        || s.eq_ignore_ascii_case("cancelreplace")
        || s.eq_ignore_ascii_case("replace")
        || s == "2"
    {
        Ok(CxlRejResponseTo::CancelReplace)
    } else {
        Err(PyValueError::new_err(format!(
            "invalid cxl_rej_response_to: {s}"
        )))
    }
}

fn cxl_rej_response_to_py<'py>(py: Python<'py>, r: CxlRejResponseTo) -> &'py Bound<'py, PyString> {
    match r {
        CxlRejResponseTo::Cancel => intern!(py, "cancel"),
        CxlRejResponseTo::CancelReplace => intern!(py, "cancel_replace"),
    }
}

fn parse_restate_reason(s: &str) -> PyResult<ExecRestatementReason> {
    if s.eq_ignore_ascii_case("other") {
        Ok(ExecRestatementReason::Other)
    } else if s.eq_ignore_ascii_case("gt_corporate_action") {
        Ok(ExecRestatementReason::GtCorporateAction)
    } else if s.eq_ignore_ascii_case("gt_renewal") {
        Ok(ExecRestatementReason::GtRenewal)
    } else if s.eq_ignore_ascii_case("verbal_change") {
        Ok(ExecRestatementReason::VerbalChange)
    } else if s.eq_ignore_ascii_case("repricing") {
        Ok(ExecRestatementReason::Repricing)
    } else if s.eq_ignore_ascii_case("broker_option") {
        Ok(ExecRestatementReason::BrokerOption)
    } else if s.eq_ignore_ascii_case("partial_decline") {
        Ok(ExecRestatementReason::PartialDecline)
    } else if s.eq_ignore_ascii_case("trigger_activated") {
        Ok(ExecRestatementReason::TriggerActivated)
    } else {
        Err(PyValueError::new_err(format!(
            "invalid restate_reason: {s}"
        )))
    }
}

fn restate_reason_py<'py>(py: Python<'py>, r: ExecRestatementReason) -> &'py Bound<'py, PyString> {
    match r {
        ExecRestatementReason::Other => intern!(py, "other"),
        ExecRestatementReason::GtCorporateAction => intern!(py, "gt_corporate_action"),
        ExecRestatementReason::GtRenewal => intern!(py, "gt_renewal"),
        ExecRestatementReason::VerbalChange => intern!(py, "verbal_change"),
        ExecRestatementReason::Repricing => intern!(py, "repricing"),
        ExecRestatementReason::BrokerOption => intern!(py, "broker_option"),
        ExecRestatementReason::PartialDecline => intern!(py, "partial_decline"),
        ExecRestatementReason::TriggerActivated => intern!(py, "trigger_activated"),
        _ => intern!(py, "other"),
    }
}

fn parse_local_reject_reason(s: &str) -> PyResult<LocalRejectReason> {
    if s.eq_ignore_ascii_case("transport_disconnected") {
        Ok(LocalRejectReason::TransportDisconnected)
    } else if s.eq_ignore_ascii_case("send_error") {
        Ok(LocalRejectReason::SendError)
    } else if s.eq_ignore_ascii_case("local_validation") {
        Ok(LocalRejectReason::LocalValidation)
    } else if s.eq_ignore_ascii_case("other") {
        Ok(LocalRejectReason::Other)
    } else {
        Err(PyValueError::new_err(format!(
            "invalid local_reject_reason: {s}"
        )))
    }
}

fn parse_reported_status(s: &str) -> PyResult<ReportedStatus> {
    let bytes = s.as_bytes();
    if bytes.len() == 1 && bytes[0].is_ascii_alphanumeric() {
        return Ok(ReportedStatus::new(bytes[0]));
    }
    Err(PyValueError::new_err(format!(
        "invalid reported_status (expected single FIX tag 39 ASCII byte): {s}"
    )))
}

fn request_kind_py<'py>(py: Python<'py>, k: RequestKind) -> &'py Bound<'py, PyString> {
    match k {
        RequestKind::Cancel => intern!(py, "cancel"),
        RequestKind::Replace => intern!(py, "replace"),
    }
}

fn query_reason_py<'py>(py: Python<'py>, r: QueryReason) -> &'py Bound<'py, PyString> {
    match r {
        QueryReason::ExpiryOverdue => intern!(py, "expiry_overdue"),
        QueryReason::ReconciliationRequired => intern!(py, "reconciliation_required"),
        QueryReason::AmbiguousDelivery => intern!(py, "ambiguous_delivery"),
        QueryReason::CancelRejectUnknownOrder => intern!(py, "cancel_reject_unknown_order"),
        _ => intern!(py, "other"),
    }
}

fn reconcile_reason_py<'py>(py: Python<'py>, r: ReconcileReason) -> &'py Bound<'py, PyString> {
    match r {
        ReconcileReason::EvictedLedgerUnproven => intern!(py, "evicted_ledger_unproven"),
        ReconcileReason::UnknownExecRef => intern!(py, "unknown_exec_ref"),
        ReconcileReason::UntrustedCorrectionBase => intern!(py, "untrusted_correction_base"),
        ReconcileReason::ConflictingExecId => intern!(py, "conflicting_exec_id"),
        ReconcileReason::ConflictingCorrection => intern!(py, "conflicting_correction"),
        ReconcileReason::UnorderedSnapshotRollback => intern!(py, "unordered_snapshot_rollback"),
        ReconcileReason::AmbiguousOrderNotFound => intern!(py, "ambiguous_order_not_found"),
        ReconcileReason::UnknownReplaceRequest => intern!(py, "unknown_replace_request"),
        ReconcileReason::AliasCollision => intern!(py, "alias_collision"),
        ReconcileReason::NumericOverflow => intern!(py, "numeric_overflow"),
        ReconcileReason::AmbiguousDelivery => intern!(py, "ambiguous_delivery"),
        ReconcileReason::PostAckReject => intern!(py, "post_ack_reject"),
        ReconcileReason::CancelRejectUnknownOrder => intern!(py, "cancel_reject_unknown_order"),
        ReconcileReason::AliasCapacityExceeded => intern!(py, "alias_capacity_exceeded"),
        ReconcileReason::UnexpectedFactOnClosed => intern!(py, "unexpected_fact_on_closed"),
        _ => intern!(py, "other"),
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

fn normalize_scaled_i64(mut mantissa: i64, mut scale: u8) -> (i64, u8) {
    if mantissa == 0 {
        return (0, 0);
    }
    while scale > 0 && mantissa % 10 == 0 {
        mantissa /= 10;
        scale -= 1;
    }
    (mantissa, scale)
}

fn hash_scaled_i64(mantissa: i64, scale: u8) -> isize {
    use std::hash::{Hash, Hasher};
    let (norm_m, norm_s) = normalize_scaled_i64(mantissa, scale);
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    norm_m.hash(&mut hasher);
    norm_s.hash(&mut hasher);
    let h = hasher.finish() as isize;
    if h == -1 { -2 } else { h }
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

    #[allow(clippy::wrong_self_convention)]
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

    fn __hash__(&self) -> isize {
        hash_scaled_i64(self.inner.mantissa(), self.inner.scale())
    }

    fn __getnewargs__(&self) -> (i64, u8) {
        (self.inner.mantissa(), self.inner.scale())
    }

    fn __reduce__<'py>(&self, py: Python<'py>) -> PyResult<(Bound<'py, PyAny>, (i64, u8))> {
        Ok((
            py.get_type::<Self>().into_any(),
            (self.inner.mantissa(), self.inner.scale()),
        ))
    }

    fn __copy__(&self) -> Self {
        *self
    }

    fn __deepcopy__(&self, _memo: &Bound<'_, PyAny>) -> Self {
        *self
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

    #[allow(clippy::wrong_self_convention)]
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

    fn __hash__(&self) -> isize {
        hash_scaled_i64(self.inner.mantissa(), self.inner.scale())
    }

    fn __getnewargs__(&self) -> (i64, u8) {
        (self.inner.mantissa(), self.inner.scale())
    }

    fn __reduce__<'py>(&self, py: Python<'py>) -> PyResult<(Bound<'py, PyAny>, (i64, u8))> {
        Ok((
            py.get_type::<Self>().into_any(),
            (self.inner.mantissa(), self.inner.scale()),
        ))
    }

    fn __copy__(&self) -> Self {
        *self
    }

    fn __deepcopy__(&self, _memo: &Bound<'_, PyAny>) -> Self {
        *self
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
        cfg.max_aliases_per_order = max_aliases_per_order;
        cfg.max_aliases = match max_aliases {
            Some(v) => v,
            None => max_orders
                .saturating_mul(3u32.saturating_add(max_aliases_per_order))
                .min(ordstate_core::types::config::MAX_CONFIG_ALIASES),
        };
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
    fn price_spec<'py>(&self, py: Python<'py>) -> PyResult<Option<Bound<'py, PyDict>>> {
        price_spec_to_py(py, self.inner.price_spec)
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

    #[getter]
    fn term_price_scale(&self) -> u8 {
        self.inner.term_price_scale
    }

    #[getter]
    fn term_qty_scale(&self) -> u8 {
        self.inner.term_qty_scale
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

/// Causal observation boundary `(epoch, seq)` for broker snapshots and client facts.
#[pyclass(name = "ObsBoundary", frozen, module = "ordstate")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PyObsBoundary {
    inner: ObsBoundary,
}

#[pymethods]
impl PyObsBoundary {
    #[new]
    fn new(epoch: u64, seq: u64) -> PyResult<Self> {
        let seq = SeqNum::try_new(seq).map_err(to_py_err)?;
        Ok(Self {
            inner: ObsBoundary::new(epoch, seq),
        })
    }

    #[getter]
    fn epoch(&self) -> u64 {
        self.inner.epoch()
    }

    #[getter]
    fn seq(&self) -> u64 {
        self.inner.seq().get()
    }

    fn __repr__(&self) -> String {
        format!(
            "ObsBoundary(epoch={}, seq={})",
            self.inner.epoch(),
            self.inner.seq().get()
        )
    }

    fn __eq__(&self, other: &Bound<'_, PyAny>) -> bool {
        other
            .extract::<PyRef<'_, PyObsBoundary>>()
            .map(|o| self.inner == o.inner)
            .unwrap_or(false)
    }

    fn __hash__(&self) -> isize {
        use core::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.inner.epoch().hash(&mut h);
        self.inner.seq().get().hash(&mut h);
        h.finish() as isize
    }

    fn __reduce__<'py>(&self, py: Python<'py>) -> PyResult<(Bound<'py, PyAny>, (u64, u64))> {
        Ok((
            py.get_type::<Self>().into_any(),
            (self.inner.epoch(), self.inner.seq().get()),
        ))
    }

    fn __copy__(&self) -> Self {
        *self
    }

    fn __deepcopy__(&self, _memo: &Bound<'_, PyAny>) -> Self {
        *self
    }
}

fn parse_obs_boundary(obj: Option<&Bound<'_, PyAny>>) -> PyResult<Option<ObsBoundary>> {
    let Some(v) = obj else {
        return Ok(None);
    };
    if v.is_none() {
        return Ok(None);
    }
    if let Ok(b) = v.extract::<PyRef<'_, PyObsBoundary>>() {
        return Ok(Some(b.inner));
    }
    if let Ok((epoch, seq)) = v.extract::<(u64, u64)>() {
        let seq = SeqNum::try_new(seq).map_err(to_py_err)?;
        return Ok(Some(ObsBoundary::new(epoch, seq)));
    }
    Err(PyValueError::new_err(
        "obs_boundary must be an ObsBoundary or a (epoch, seq) tuple of non-negative integers",
    ))
}

/// Client-side order snapshot used for `on_order_snapshot`, `adopt_order`, and `export_order`.
#[pyclass(frozen, module = "ordstate")]
#[derive(Clone, Debug)]
pub struct OrderSnapshot {
    inner: ordstate_core::client::OrderSnapshot,
}

#[pymethods]
impl OrderSnapshot {
    #[new]
    #[pyo3(signature = (
        side,
        ord_type,
        tif,
        order_qty,
        cum_qty,
        ack = "acknowledged",
        closure = "open",
        is_triggered = false,
        exec_inst = 0,
        limit_px = None,
        stop_px = None,
        display_qty = None,
        min_qty = None,
        price_spec = None,
        expire_at = None,
        leaves_qty = None,
        avg_px = None,
        reported_status = None,
        obs_boundary = None,
    ))]
    #[allow(clippy::too_many_arguments)]
    fn new(
        side: &str,
        ord_type: &str,
        tif: &str,
        order_qty: &Qty,
        cum_qty: &Qty,
        ack: &str,
        closure: &str,
        is_triggered: bool,
        exec_inst: u32,
        limit_px: Option<&Price>,
        stop_px: Option<&Price>,
        display_qty: Option<&Qty>,
        min_qty: Option<&Qty>,
        price_spec: Option<&Bound<'_, PyDict>>,
        expire_at: Option<u64>,
        leaves_qty: Option<&Qty>,
        avg_px: Option<&Price>,
        reported_status: Option<&str>,
        obs_boundary: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Self> {
        let parsed_price_spec = parse_price_spec(price_spec)?;
        let parsed_obs_boundary = parse_obs_boundary(obs_boundary)?;
        let inner = ordstate_core::client::OrderSnapshot {
            side: parse_side(side)?,
            ord_type: parse_ord_type(ord_type)?,
            tif: parse_tif(tif)?,
            is_triggered,
            exec_inst: ExecInstFlags(exec_inst),
            ack: parse_ack_state(ack)?,
            closure: parse_closure_state(closure)?,
            reported_status: reported_status.map(parse_reported_status).transpose()?,
            order_qty: to_non_zero_qty(order_qty)?,
            limit_px: limit_px.map(|p| p.inner),
            stop_px: stop_px.map(|p| p.inner),
            display_qty: display_qty.map(to_non_zero_qty).transpose()?,
            min_qty: min_qty.map(to_non_zero_qty).transpose()?,
            price_spec: parsed_price_spec,
            expire_at: expire_at.map(Timestamp),
            cum_qty: cum_qty.inner,
            leaves_qty: leaves_qty.map(|q| q.inner),
            avg_px: avg_px.map(|p| p.inner),
            obs_boundary: parsed_obs_boundary,
        };
        Ok(Self { inner })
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
    fn ack(&self) -> &'static str {
        ack_state_str(self.inner.ack)
    }

    #[getter]
    fn closure(&self) -> &'static str {
        closure_state_str(self.inner.closure)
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
            inner: self.inner.order_qty.as_qty(),
        }
    }

    #[getter]
    fn cum_qty(&self) -> Qty {
        Qty {
            inner: self.inner.cum_qty,
        }
    }

    #[getter]
    fn leaves_qty(&self) -> Option<Qty> {
        self.inner.leaves_qty.map(|inner| Qty { inner })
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
        self.inner.display_qty.map(|q| Qty { inner: q.as_qty() })
    }

    #[getter]
    fn min_qty(&self) -> Option<Qty> {
        self.inner.min_qty.map(|q| Qty { inner: q.as_qty() })
    }

    #[getter]
    fn avg_px(&self) -> Option<Price> {
        self.inner.avg_px.map(|inner| Price { inner })
    }

    #[getter]
    fn reported_status<'py>(&self, py: Python<'py>) -> Option<Bound<'py, PyString>> {
        self.inner.reported_status.map(|s| {
            let b = [s.fix_byte()];
            bytes_to_py_str(py, &b)
        })
    }

    #[getter]
    fn expire_at(&self) -> Option<u64> {
        self.inner.expire_at.map(|t| t.0)
    }

    #[getter]
    fn price_spec<'py>(&self, py: Python<'py>) -> PyResult<Option<Bound<'py, PyDict>>> {
        price_spec_to_py(py, self.inner.price_spec)
    }

    #[getter]
    fn obs_boundary(&self) -> Option<PyObsBoundary> {
        self.inner.obs_boundary.map(|inner| PyObsBoundary { inner })
    }

    fn __eq__(&self, py: Python<'_>, other: &Bound<'_, PyAny>) -> Py<PyAny> {
        match other.extract::<PyRef<'_, OrderSnapshot>>() {
            Ok(o) => PyBool::new(py, self.inner == o.inner)
                .to_owned()
                .into_any()
                .unbind(),
            Err(_) => py.NotImplemented(),
        }
    }

    fn __copy__(&self) -> Self {
        self.clone()
    }

    fn __deepcopy__(&self, _memo: &Bound<'_, PyAny>) -> Self {
        self.clone()
    }

    fn __reduce__<'py>(
        &self,
        py: Python<'py>,
    ) -> PyResult<(Bound<'py, PyAny>, Bound<'py, PyTuple>)> {
        let args = PyTuple::new(
            py,
            [
                self.side().into_pyobject(py)?.into_any(),
                self.ord_type().into_pyobject(py)?.into_any(),
                self.tif().into_pyobject(py)?.into_any(),
                self.order_qty().into_pyobject(py)?.into_any(),
                self.cum_qty().into_pyobject(py)?.into_any(),
                self.ack().into_pyobject(py)?.into_any(),
                self.closure().into_pyobject(py)?.into_any(),
                self.is_triggered().into_pyobject(py)?.to_owned().into_any(),
                self.exec_inst().into_pyobject(py)?.into_any(),
                self.limit_px().into_pyobject(py)?.into_any(),
                self.stop_px().into_pyobject(py)?.into_any(),
                self.display_qty().into_pyobject(py)?.into_any(),
                self.min_qty().into_pyobject(py)?.into_any(),
                self.price_spec(py)?.into_pyobject(py)?.into_any(),
                self.expire_at().into_pyobject(py)?.into_any(),
                self.leaves_qty().into_pyobject(py)?.into_any(),
                self.avg_px().into_pyobject(py)?.into_any(),
                self.reported_status(py).into_pyobject(py)?.into_any(),
                self.obs_boundary().into_pyobject(py)?.into_any(),
            ],
        )?;
        Ok((py.get_type::<Self>().into_any(), args))
    }
}

fn parse_pending_cancel(v: Option<&Bound<'_, PyAny>>) -> PyResult<Option<PendingCancel>> {
    let Some(obj) = v else {
        return Ok(None);
    };
    if obj.is_none() {
        return Ok(None);
    }
    if let Ok(s) = obj.extract::<String>() {
        return Ok(Some(PendingCancel {
            req_cl_ord_id: ClOrdId::try_new(s.as_bytes()).map_err(to_py_err)?,
        }));
    }
    if let Ok(d) = obj.downcast::<PyDict>() {
        let req_id: String = d
            .get_item("req_cl_ord_id")?
            .ok_or_else(|| {
                PyValueError::new_err("pending_cancel dict must contain 'req_cl_ord_id'")
            })?
            .extract()?;
        return Ok(Some(PendingCancel {
            req_cl_ord_id: ClOrdId::try_new(req_id.as_bytes()).map_err(to_py_err)?,
        }));
    }
    Err(PyValueError::new_err(
        "pending_cancel must be a dict with 'req_cl_ord_id', a str, or None",
    ))
}

const PENDING_REPLACE_KEYS: &[&str] = &[
    "req_cl_ord_id",
    "new_qty",
    "new_limit_px",
    "new_stop_px",
    "new_expire_at",
    "new_display_qty",
    "new_min_qty",
    "new_price_spec",
];

fn check_pending_replace_keys(dict: &Bound<'_, PyDict>) -> PyResult<()> {
    for (k, _) in dict.iter() {
        let key: String = k
            .extract()
            .map_err(|_| PyValueError::new_err("pending_replace keys must be strings"))?;
        if !PENDING_REPLACE_KEYS.contains(&key.as_str()) {
            return Err(PyValueError::new_err(format!(
                "unknown key '{key}' in pending_replace"
            )));
        }
    }
    Ok(())
}

fn parse_pending_replace(
    v: Option<&Bound<'_, PyDict>>,
    term_price_scale: u8,
    term_qty_scale: u8,
) -> PyResult<Option<PendingReplace>> {
    let Some(d) = v else {
        return Ok(None);
    };
    check_pending_replace_keys(d)?;
    let req_id: String = d
        .get_item("req_cl_ord_id")?
        .ok_or_else(|| PyValueError::new_err("pending_replace dict must contain 'req_cl_ord_id'"))?
        .extract()?;
    let new_qty_obj = d
        .get_item("new_qty")?
        .ok_or_else(|| PyValueError::new_err("pending_replace dict must contain 'new_qty'"))?;
    let new_qty = new_qty_obj
        .extract::<PyRef<'_, Qty>>()?
        .inner
        .rescale_to_command_scale(term_qty_scale)
        .map_err(to_py_err)?;

    let new_limit_px = match parse_field_update_price(d.get_item("new_limit_px")?.as_ref())? {
        FieldUpdate::Keep => FieldUpdate::Keep,
        FieldUpdate::Clear => FieldUpdate::Clear,
        FieldUpdate::Set(p) => FieldUpdate::Set(
            p.rescale_to_command_scale(term_price_scale)
                .map_err(to_py_err)?,
        ),
    };
    let new_stop_px = match parse_field_update_price(d.get_item("new_stop_px")?.as_ref())? {
        FieldUpdate::Keep => FieldUpdate::Keep,
        FieldUpdate::Clear => FieldUpdate::Clear,
        FieldUpdate::Set(p) => FieldUpdate::Set(
            p.rescale_to_command_scale(term_price_scale)
                .map_err(to_py_err)?,
        ),
    };
    let new_expire_at = parse_field_update_ts(d.get_item("new_expire_at")?.as_ref())?;
    let new_display_qty = match parse_field_update_qty(d.get_item("new_display_qty")?.as_ref())? {
        FieldUpdate::Keep => FieldUpdate::Keep,
        FieldUpdate::Clear => FieldUpdate::Clear,
        FieldUpdate::Set(q) => FieldUpdate::Set(
            q.rescale_to_command_scale(term_qty_scale)
                .map_err(to_py_err)?,
        ),
    };
    let new_min_qty = match parse_field_update_qty(d.get_item("new_min_qty")?.as_ref())? {
        FieldUpdate::Keep => FieldUpdate::Keep,
        FieldUpdate::Clear => FieldUpdate::Clear,
        FieldUpdate::Set(q) => FieldUpdate::Set(
            q.rescale_to_command_scale(term_qty_scale)
                .map_err(to_py_err)?,
        ),
    };
    let new_price_spec = parse_field_update_price_spec(d.get_item("new_price_spec")?.as_ref())?;

    Ok(Some(PendingReplace {
        req_cl_ord_id: ClOrdId::try_new(req_id.as_bytes()).map_err(to_py_err)?,
        new_qty,
        new_limit_px,
        new_stop_px,
        new_expire_at,
        new_display_qty,
        new_min_qty,
        new_price_spec,
    }))
}

fn field_update_to_py_value<'py, T, F>(
    py: Python<'py>,
    upd: FieldUpdate<T>,
    conv: F,
) -> PyResult<Py<PyAny>>
where
    F: FnOnce(Python<'py>, T) -> PyResult<Py<PyAny>>,
{
    match upd {
        FieldUpdate::Keep => Ok(py.None()),
        FieldUpdate::Clear => Ok(clear_singleton(py)?.into_any()),
        FieldUpdate::Set(v) => conv(py, v),
    }
}

/// Complete venue per-order snapshot returned by `VenueRegistry.export_order`
/// and accepted by `VenueRegistry.import_order`.
#[pyclass(frozen, module = "ordstate")]
#[derive(Clone, Debug)]
pub struct VenueOrderSnapshot {
    inner: ordstate_core::venue::VenueOrderSnapshot,
}

#[pymethods]
impl VenueOrderSnapshot {
    #[new]
    #[pyo3(signature = (
        instrument_id,
        active_cl_ord_id,
        side,
        ord_type,
        tif,
        order_qty,
        cum_executed,
        term_price_scale = 0,
        term_qty_scale = 0,
        active_venue_order_id = None,
        ack = "acknowledged",
        closure = "open",
        is_triggered = false,
        exec_inst = 0,
        limit_px = None,
        stop_px = None,
        display_qty = None,
        min_qty = None,
        price_spec = None,
        notional = 0,
        expire_at = None,
        deadline_rev = 0,
        last_restate_rev = 0,
        user_data = 0,
        pending_cancel = None,
        pending_replace = None,
    ))]
    #[allow(clippy::too_many_arguments)]
    fn new(
        instrument_id: &str,
        active_cl_ord_id: &str,
        side: &str,
        ord_type: &str,
        tif: &str,
        order_qty: &Qty,
        cum_executed: &Qty,
        term_price_scale: u8,
        term_qty_scale: u8,
        active_venue_order_id: Option<&str>,
        ack: &str,
        closure: &str,
        is_triggered: bool,
        exec_inst: u32,
        limit_px: Option<&Price>,
        stop_px: Option<&Price>,
        display_qty: Option<&Qty>,
        min_qty: Option<&Qty>,
        price_spec: Option<&Bound<'_, PyDict>>,
        notional: i128,
        expire_at: Option<u64>,
        deadline_rev: u64,
        last_restate_rev: u64,
        user_data: u64,
        pending_cancel: Option<&Bound<'_, PyAny>>,
        pending_replace: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Self> {
        if term_price_scale > ordstate_core::types::fixed::MAX_SCALE {
            return Err(PyValueError::new_err(format!(
                "term_price_scale {term_price_scale} exceeds maximum scale {}",
                ordstate_core::types::fixed::MAX_SCALE
            )));
        }
        if term_qty_scale > ordstate_core::types::fixed::MAX_SCALE {
            return Err(PyValueError::new_err(format!(
                "term_qty_scale {term_qty_scale} exceeds maximum scale {}",
                ordstate_core::types::fixed::MAX_SCALE
            )));
        }
        let parsed_price_spec = parse_price_spec(price_spec)?;
        let parsed_pending_cancel = parse_pending_cancel(pending_cancel)?;
        let parsed_pending_replace =
            parse_pending_replace(pending_replace, term_price_scale, term_qty_scale)?;
        let inner = ordstate_core::venue::VenueOrderSnapshot {
            instrument_id: InstrumentId::try_new(instrument_id.as_bytes()).map_err(to_py_err)?,
            active_cl_ord_id: ClOrdId::try_new(active_cl_ord_id.as_bytes()).map_err(to_py_err)?,
            active_venue_order_id: active_venue_order_id
                .map(|s| VenueOrderId::try_new(s.as_bytes()))
                .transpose()
                .map_err(to_py_err)?,
            ack: parse_ack_state(ack)?,
            closure: parse_closure_state(closure)?,
            side: parse_side(side)?,
            ord_type: parse_ord_type(ord_type)?,
            tif: parse_tif(tif)?,
            is_triggered,
            exec_inst: ExecInstFlags(exec_inst),
            term_price_scale,
            term_qty_scale,
            order_qty: to_non_zero_qty(order_qty)?,
            limit_px: limit_px.map(|p| p.inner),
            stop_px: stop_px.map(|p| p.inner),
            display_qty: display_qty.map(to_non_zero_qty).transpose()?,
            min_qty: min_qty.map(to_non_zero_qty).transpose()?,
            price_spec: parsed_price_spec,
            cum_executed: cum_executed.inner,
            notional: RawNotional(notional),
            expire_at: expire_at.map(Timestamp),
            deadline_rev: DeadlineRev::new(deadline_rev),
            last_restate_rev,
            user_data: UserData(user_data),
            pending_cancel: parsed_pending_cancel,
            pending_replace: parsed_pending_replace,
        };
        Ok(Self { inner })
    }

    #[getter]
    fn instrument_id<'py>(&self, py: Python<'py>) -> Bound<'py, PyString> {
        bytes_to_py_str(py, self.inner.instrument_id.as_bytes())
    }

    #[getter]
    fn active_cl_ord_id<'py>(&self, py: Python<'py>) -> Bound<'py, PyString> {
        bytes_to_py_str(py, self.inner.active_cl_ord_id.as_bytes())
    }

    #[getter]
    fn active_venue_order_id<'py>(&self, py: Python<'py>) -> Option<Bound<'py, PyString>> {
        self.inner
            .active_venue_order_id
            .map(|v| bytes_to_py_str(py, v.as_bytes()))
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
    fn ack(&self) -> &'static str {
        ack_state_str(self.inner.ack)
    }

    #[getter]
    fn closure(&self) -> &'static str {
        closure_state_str(self.inner.closure)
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
    fn term_price_scale(&self) -> u8 {
        self.inner.term_price_scale
    }

    #[getter]
    fn term_qty_scale(&self) -> u8 {
        self.inner.term_qty_scale
    }

    #[getter]
    fn order_qty(&self) -> Qty {
        Qty {
            inner: self.inner.order_qty.as_qty(),
        }
    }

    #[getter]
    fn cum_executed(&self) -> Qty {
        Qty {
            inner: self.inner.cum_executed,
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
        self.inner.display_qty.map(|q| Qty { inner: q.as_qty() })
    }

    #[getter]
    fn min_qty(&self) -> Option<Qty> {
        self.inner.min_qty.map(|q| Qty { inner: q.as_qty() })
    }

    #[getter]
    fn price_spec<'py>(&self, py: Python<'py>) -> PyResult<Option<Bound<'py, PyDict>>> {
        price_spec_to_py(py, self.inner.price_spec)
    }

    #[getter]
    fn notional(&self) -> i128 {
        self.inner.notional.get()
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
    fn last_restate_rev(&self) -> u64 {
        self.inner.last_restate_rev
    }

    #[getter]
    fn user_data(&self) -> u64 {
        self.inner.user_data.0
    }

    #[getter]
    fn pending_cancel<'py>(&self, py: Python<'py>) -> PyResult<Option<Bound<'py, PyDict>>> {
        match self.inner.pending_cancel {
            None => Ok(None),
            Some(pc) => {
                let d = PyDict::new(py);
                d.set_item(
                    intern!(py, "req_cl_ord_id"),
                    bytes_to_py_str(py, pc.req_cl_ord_id.as_bytes()),
                )?;
                Ok(Some(d))
            }
        }
    }

    #[getter]
    fn pending_replace<'py>(&self, py: Python<'py>) -> PyResult<Option<Bound<'py, PyDict>>> {
        let Some(pr) = self.inner.pending_replace else {
            return Ok(None);
        };
        let p_scale = self.inner.term_price_scale;
        let q_scale = self.inner.term_qty_scale;
        let d = PyDict::new(py);
        d.set_item(
            intern!(py, "req_cl_ord_id"),
            bytes_to_py_str(py, pr.req_cl_ord_id.as_bytes()),
        )?;
        d.set_item(
            intern!(py, "new_qty"),
            Py::new(
                py,
                Qty {
                    inner: ordstate_core::types::fixed::Qty::try_new(pr.new_qty.get(), q_scale)
                        .map_err(to_py_err)?,
                },
            )?,
        )?;
        d.set_item(
            intern!(py, "new_limit_px"),
            field_update_to_py_value(py, pr.new_limit_px, |py, raw| {
                Ok(Py::new(
                    py,
                    Price {
                        inner: ordstate_core::types::fixed::Price::try_new(raw.get(), p_scale)
                            .map_err(to_py_err)?,
                    },
                )?
                .into_any())
            })?,
        )?;
        d.set_item(
            intern!(py, "new_stop_px"),
            field_update_to_py_value(py, pr.new_stop_px, |py, raw| {
                Ok(Py::new(
                    py,
                    Price {
                        inner: ordstate_core::types::fixed::Price::try_new(raw.get(), p_scale)
                            .map_err(to_py_err)?,
                    },
                )?
                .into_any())
            })?,
        )?;
        d.set_item(
            intern!(py, "new_expire_at"),
            field_update_to_py_value(py, pr.new_expire_at, |py, ts| {
                Ok(ts.0.into_pyobject(py)?.into_any().unbind())
            })?,
        )?;
        d.set_item(
            intern!(py, "new_display_qty"),
            field_update_to_py_value(py, pr.new_display_qty, |py, raw| {
                Ok(Py::new(
                    py,
                    Qty {
                        inner: ordstate_core::types::fixed::Qty::try_new(raw.get(), q_scale)
                            .map_err(to_py_err)?,
                    },
                )?
                .into_any())
            })?,
        )?;
        d.set_item(
            intern!(py, "new_min_qty"),
            field_update_to_py_value(py, pr.new_min_qty, |py, raw| {
                Ok(Py::new(
                    py,
                    Qty {
                        inner: ordstate_core::types::fixed::Qty::try_new(raw.get(), q_scale)
                            .map_err(to_py_err)?,
                    },
                )?
                .into_any())
            })?,
        )?;
        d.set_item(
            intern!(py, "new_price_spec"),
            field_update_to_py_value(py, pr.new_price_spec, |py, spec| {
                let dict = match price_spec_to_py(py, spec)? {
                    Some(dict) => dict,
                    None => {
                        let none_dict = PyDict::new(py);
                        none_dict.set_item(intern!(py, "kind"), intern!(py, "none"))?;
                        none_dict
                    }
                };
                Ok(dict.into_any().unbind())
            })?,
        )?;
        Ok(Some(d))
    }

    fn __eq__(&self, py: Python<'_>, other: &Bound<'_, PyAny>) -> Py<PyAny> {
        match other.extract::<PyRef<'_, VenueOrderSnapshot>>() {
            Ok(o) => PyBool::new(py, self.inner == o.inner)
                .to_owned()
                .into_any()
                .unbind(),
            Err(_) => py.NotImplemented(),
        }
    }

    fn __copy__(&self) -> Self {
        self.clone()
    }

    fn __deepcopy__(&self, _memo: &Bound<'_, PyAny>) -> Self {
        self.clone()
    }

    fn __reduce__<'py>(
        &self,
        py: Python<'py>,
    ) -> PyResult<(Bound<'py, PyAny>, Bound<'py, PyTuple>)> {
        let args = PyTuple::new(
            py,
            [
                self.instrument_id(py).into_any(),
                self.active_cl_ord_id(py).into_any(),
                self.side().into_pyobject(py)?.into_any(),
                self.ord_type().into_pyobject(py)?.into_any(),
                self.tif().into_pyobject(py)?.into_any(),
                self.order_qty().into_pyobject(py)?.into_any(),
                self.cum_executed().into_pyobject(py)?.into_any(),
                self.term_price_scale().into_pyobject(py)?.into_any(),
                self.term_qty_scale().into_pyobject(py)?.into_any(),
                self.active_venue_order_id(py).into_pyobject(py)?.into_any(),
                self.ack().into_pyobject(py)?.into_any(),
                self.closure().into_pyobject(py)?.into_any(),
                self.is_triggered().into_pyobject(py)?.to_owned().into_any(),
                self.exec_inst().into_pyobject(py)?.into_any(),
                self.limit_px().into_pyobject(py)?.into_any(),
                self.stop_px().into_pyobject(py)?.into_any(),
                self.display_qty().into_pyobject(py)?.into_any(),
                self.min_qty().into_pyobject(py)?.into_any(),
                self.price_spec(py)?.into_pyobject(py)?.into_any(),
                self.notional().into_pyobject(py)?.into_any(),
                self.expire_at().into_pyobject(py)?.into_any(),
                self.deadline_rev().into_pyobject(py)?.into_any(),
                self.last_restate_rev().into_pyobject(py)?.into_any(),
                self.user_data().into_pyobject(py)?.into_any(),
                self.pending_cancel(py)?.into_pyobject(py)?.into_any(),
                self.pending_replace(py)?.into_pyobject(py)?.into_any(),
            ],
        )?;
        Ok((py.get_type::<Self>().into_any(), args))
    }
}

fn outcome_to_dict<'py>(py: Python<'py>, outcome: Outcome) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    match outcome {
        Outcome::Applied => {
            d.set_item(intern!(py, "kind"), intern!(py, "applied"))?;
        }
        Outcome::Ignored(reason) => {
            d.set_item(intern!(py, "kind"), intern!(py, "ignored"))?;
            d.set_item(intern!(py, "reason"), format!("{reason:?}"))?;
        }
        Outcome::Uncertain(reason) => {
            d.set_item(intern!(py, "kind"), intern!(py, "uncertain"))?;
            d.set_item(intern!(py, "reason"), format!("{reason:?}"))?;
        }
        _ => {
            d.set_item(intern!(py, "kind"), intern!(py, "unknown"))?;
        }
    }
    Ok(d)
}

fn event_terms_to_dict<'py>(py: Python<'py>, t: &EventTerms) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item(intern!(py, "ord_type"), ord_type_py(py, t.ord_type))?;
    d.set_item(intern!(py, "tif"), tif_py(py, t.tif))?;
    d.set_item(intern!(py, "is_triggered"), t.is_triggered)?;
    d.set_item(intern!(py, "exec_inst"), t.exec_inst.0)?;
    d.set_item(
        intern!(py, "order_qty"),
        Py::new(py, Qty { inner: t.order_qty })?,
    )?;
    d.set_item(
        intern!(py, "limit_px"),
        t.limit_px
            .map(|p| Py::new(py, Price { inner: p }))
            .transpose()?,
    )?;
    d.set_item(
        intern!(py, "stop_px"),
        t.stop_px
            .map(|p| Py::new(py, Price { inner: p }))
            .transpose()?,
    )?;
    d.set_item(
        intern!(py, "display_qty"),
        t.display_qty
            .map(|q| Py::new(py, Qty { inner: q }))
            .transpose()?,
    )?;
    d.set_item(
        intern!(py, "min_qty"),
        t.min_qty
            .map(|q| Py::new(py, Qty { inner: q }))
            .transpose()?,
    )?;
    d.set_item(
        intern!(py, "price_spec"),
        price_spec_to_py(py, t.price_spec)?,
    )?;
    d.set_item(intern!(py, "expire_at"), t.expire_at.map(|ts| ts.0))?;
    Ok(d)
}

fn venue_output_to_dict<'py>(py: Python<'py>, out: &VenueOutput) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item(intern!(py, "is_side_effect"), out.is_side_effect())?;
    match out {
        VenueOutput::EmitExecReport {
            order_key,
            ord_status,
            exec_type,
            venue_code,
            ord_rej_reason,
            restatement_reason,
            last_qty,
            last_px,
            cum_qty,
            leaves_qty,
            avg_px,
            exec_id,
            exec_ref_id,
            cl_ord_id,
            orig_cl_ord_id,
            venue_order_id,
            event_terms,
        } => {
            d.set_item(intern!(py, "kind"), intern!(py, "emit_exec_report"))?;
            d.set_item(intern!(py, "order_key"), order_key.map(OrderKey::to_raw))?;
            d.set_item(intern!(py, "ord_status"), ord_status_py(py, *ord_status))?;
            d.set_item(intern!(py, "exec_type"), exec_type_py(py, *exec_type))?;
            d.set_item(intern!(py, "venue_code"), *venue_code)?;
            d.set_item(
                intern!(py, "ord_rej_reason"),
                ord_rej_reason.map(|r| ord_rej_reason_py(py, r)),
            )?;
            d.set_item(
                intern!(py, "restatement_reason"),
                restatement_reason.map(|r| restate_reason_py(py, r)),
            )?;
            d.set_item(
                intern!(py, "last_qty"),
                Py::new(py, Qty { inner: *last_qty })?,
            )?;
            d.set_item(
                intern!(py, "last_px"),
                Py::new(py, Price { inner: *last_px })?,
            )?;
            d.set_item(
                intern!(py, "cum_qty"),
                Py::new(py, Qty { inner: *cum_qty })?,
            )?;
            d.set_item(
                intern!(py, "leaves_qty"),
                Py::new(py, Qty { inner: *leaves_qty })?,
            )?;
            d.set_item(
                intern!(py, "avg_px"),
                avg_px
                    .map(|p| Py::new(py, Price { inner: p }))
                    .transpose()?,
            )?;
            d.set_item(
                intern!(py, "exec_id"),
                bytes_to_py_str(py, exec_id.as_bytes()),
            )?;
            d.set_item(
                intern!(py, "exec_ref_id"),
                exec_ref_id.map(|r| bytes_to_py_str(py, r.as_bytes())),
            )?;
            d.set_item(
                intern!(py, "cl_ord_id"),
                bytes_to_py_str(py, cl_ord_id.as_bytes()),
            )?;
            d.set_item(
                intern!(py, "orig_cl_ord_id"),
                orig_cl_ord_id.map(|o| bytes_to_py_str(py, o.as_bytes())),
            )?;
            d.set_item(
                intern!(py, "venue_order_id"),
                venue_order_id.map(|v| bytes_to_py_str(py, v.as_bytes())),
            )?;
            d.set_item(
                intern!(py, "event_terms"),
                event_terms
                    .as_ref()
                    .map(|t| event_terms_to_dict(py, t))
                    .transpose()?,
            )?;
        }
        VenueOutput::EmitCancelReject {
            order_key,
            ord_status,
            venue_code,
            cl_ord_id,
            orig_cl_ord_id,
            venue_order_id,
            response_to,
            cxl_rej_reason,
        } => {
            d.set_item(intern!(py, "kind"), intern!(py, "emit_cancel_reject"))?;
            d.set_item(intern!(py, "order_key"), order_key.map(OrderKey::to_raw))?;
            d.set_item(intern!(py, "ord_status"), ord_status_py(py, *ord_status))?;
            d.set_item(intern!(py, "venue_code"), *venue_code)?;
            d.set_item(
                intern!(py, "cl_ord_id"),
                bytes_to_py_str(py, cl_ord_id.as_bytes()),
            )?;
            d.set_item(
                intern!(py, "orig_cl_ord_id"),
                bytes_to_py_str(py, orig_cl_ord_id.as_bytes()),
            )?;
            d.set_item(
                intern!(py, "venue_order_id"),
                venue_order_id.map(|v| bytes_to_py_str(py, v.as_bytes())),
            )?;
            d.set_item(
                intern!(py, "response_to"),
                cxl_rej_response_to_py(py, *response_to),
            )?;
            d.set_item(
                intern!(py, "cxl_rej_reason"),
                cxl_rej_reason_py(py, *cxl_rej_reason),
            )?;
        }
        VenueOutput::ScheduleTimer {
            order_key,
            deadline_rev,
            expire_at,
        } => {
            d.set_item(intern!(py, "kind"), intern!(py, "schedule_timer"))?;
            d.set_item(intern!(py, "order_key"), order_key.to_raw())?;
            d.set_item(intern!(py, "deadline_rev"), deadline_rev.get())?;
            d.set_item(intern!(py, "expire_at"), expire_at.0)?;
        }
        VenueOutput::CancelTimer {
            order_key,
            deadline_rev,
        } => {
            d.set_item(intern!(py, "kind"), intern!(py, "cancel_timer"))?;
            d.set_item(intern!(py, "order_key"), order_key.to_raw())?;
            d.set_item(intern!(py, "deadline_rev"), deadline_rev.get())?;
        }
        VenueOutput::OrderStaged { order_key } => {
            d.set_item(intern!(py, "kind"), intern!(py, "order_staged"))?;
            d.set_item(intern!(py, "order_key"), order_key.to_raw())?;
        }
        VenueOutput::RequestStaged {
            order_key,
            req_cl_ord_id,
            req_kind,
        } => {
            d.set_item(intern!(py, "kind"), intern!(py, "request_staged"))?;
            d.set_item(intern!(py, "order_key"), order_key.to_raw())?;
            d.set_item(
                intern!(py, "req_cl_ord_id"),
                bytes_to_py_str(py, req_cl_ord_id.as_bytes()),
            )?;
            d.set_item(intern!(py, "req_kind"), request_kind_py(py, *req_kind))?;
        }
        VenueOutput::StopTriggered { order_key } => {
            d.set_item(intern!(py, "kind"), intern!(py, "stop_triggered"))?;
            d.set_item(intern!(py, "order_key"), order_key.to_raw())?;
        }
        VenueOutput::ExpiryDue {
            order_key,
            deadline_rev,
        } => {
            d.set_item(intern!(py, "kind"), intern!(py, "expiry_due"))?;
            d.set_item(intern!(py, "order_key"), order_key.to_raw())?;
            d.set_item(intern!(py, "deadline_rev"), deadline_rev.get())?;
        }
        VenueOutput::OrderImported { order_key } => {
            d.set_item(intern!(py, "kind"), intern!(py, "order_imported"))?;
            d.set_item(intern!(py, "order_key"), order_key.to_raw())?;
        }
        VenueOutput::OrderPurged { order_key } => {
            d.set_item(intern!(py, "kind"), intern!(py, "order_purged"))?;
            d.set_item(intern!(py, "order_key"), order_key.to_raw())?;
        }
        _ => {
            d.set_item(intern!(py, "kind"), intern!(py, "other"))?;
        }
    }
    Ok(d)
}

fn client_output_to_dict<'py>(py: Python<'py>, out: &ClientOutput) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item(intern!(py, "is_side_effect"), out.is_side_effect())?;
    match out {
        ClientOutput::SendNewOrder {
            order_key,
            cl_ord_id,
            instrument_id,
            side,
            ord_type,
            tif,
            term_price_scale,
            term_qty_scale,
            qty,
            limit_px,
            stop_px,
            expire_at,
            event_terms,
        } => {
            d.set_item(intern!(py, "kind"), intern!(py, "send_new_order"))?;
            d.set_item(intern!(py, "order_key"), order_key.to_raw())?;
            d.set_item(
                intern!(py, "cl_ord_id"),
                bytes_to_py_str(py, cl_ord_id.as_bytes()),
            )?;
            d.set_item(
                intern!(py, "instrument_id"),
                bytes_to_py_str(py, instrument_id.as_bytes()),
            )?;
            d.set_item(intern!(py, "side"), side_py(py, *side))?;
            d.set_item(intern!(py, "ord_type"), ord_type_py(py, *ord_type))?;
            d.set_item(intern!(py, "tif"), tif_py(py, *tif))?;
            d.set_item(intern!(py, "term_price_scale"), *term_price_scale)?;
            d.set_item(intern!(py, "term_qty_scale"), *term_qty_scale)?;
            d.set_item(intern!(py, "qty"), Py::new(py, Qty { inner: *qty })?)?;
            d.set_item(
                intern!(py, "limit_px"),
                limit_px
                    .map(|p| Py::new(py, Price { inner: p }))
                    .transpose()?,
            )?;
            d.set_item(
                intern!(py, "stop_px"),
                stop_px
                    .map(|p| Py::new(py, Price { inner: p }))
                    .transpose()?,
            )?;
            d.set_item(intern!(py, "expire_at"), expire_at.map(|ts| ts.0))?;
            d.set_item(
                intern!(py, "event_terms"),
                event_terms_to_dict(py, event_terms)?,
            )?;
        }
        ClientOutput::SendCancelRequest {
            order_key,
            req_cl_ord_id,
            orig_cl_ord_id,
            venue_order_id,
        } => {
            d.set_item(intern!(py, "kind"), intern!(py, "send_cancel_request"))?;
            d.set_item(intern!(py, "order_key"), order_key.to_raw())?;
            d.set_item(
                intern!(py, "req_cl_ord_id"),
                bytes_to_py_str(py, req_cl_ord_id.as_bytes()),
            )?;
            d.set_item(
                intern!(py, "orig_cl_ord_id"),
                bytes_to_py_str(py, orig_cl_ord_id.as_bytes()),
            )?;
            d.set_item(
                intern!(py, "venue_order_id"),
                venue_order_id.map(|v| bytes_to_py_str(py, v.as_bytes())),
            )?;
        }
        ClientOutput::SendReplaceRequest {
            order_key,
            req_cl_ord_id,
            orig_cl_ord_id,
            venue_order_id,
            term_price_scale,
            term_qty_scale,
            new_qty,
            replace_terms,
        } => {
            d.set_item(intern!(py, "kind"), intern!(py, "send_replace_request"))?;
            d.set_item(intern!(py, "order_key"), order_key.to_raw())?;
            d.set_item(
                intern!(py, "req_cl_ord_id"),
                bytes_to_py_str(py, req_cl_ord_id.as_bytes()),
            )?;
            d.set_item(
                intern!(py, "orig_cl_ord_id"),
                bytes_to_py_str(py, orig_cl_ord_id.as_bytes()),
            )?;
            d.set_item(
                intern!(py, "venue_order_id"),
                venue_order_id.map(|v| bytes_to_py_str(py, v.as_bytes())),
            )?;
            d.set_item(intern!(py, "term_price_scale"), *term_price_scale)?;
            d.set_item(intern!(py, "term_qty_scale"), *term_qty_scale)?;
            d.set_item(
                intern!(py, "new_qty"),
                Py::new(py, Qty { inner: *new_qty })?,
            )?;
            d.set_item(
                intern!(py, "new_limit_px"),
                match replace_terms.new_limit_px {
                    FieldUpdate::Set(p) => Py::new(py, Price { inner: p })?.into_any(),
                    FieldUpdate::Keep => py.None(),
                    FieldUpdate::Clear => clear_singleton(py)?.into_any(),
                },
            )?;
            d.set_item(
                intern!(py, "new_stop_px"),
                match replace_terms.new_stop_px {
                    FieldUpdate::Set(p) => Py::new(py, Price { inner: p })?.into_any(),
                    FieldUpdate::Keep => py.None(),
                    FieldUpdate::Clear => clear_singleton(py)?.into_any(),
                },
            )?;
            d.set_item(
                intern!(py, "new_expire_at"),
                match replace_terms.new_expire_at {
                    FieldUpdate::Set(ts) => ts.0.into_pyobject(py)?.into_any().unbind(),
                    FieldUpdate::Keep => py.None(),
                    FieldUpdate::Clear => clear_singleton(py)?.into_any(),
                },
            )?;
            d.set_item(
                intern!(py, "new_display_qty"),
                match replace_terms.new_display_qty {
                    FieldUpdate::Set(q) => Py::new(py, Qty { inner: q.as_qty() })?.into_any(),
                    FieldUpdate::Keep => py.None(),
                    FieldUpdate::Clear => clear_singleton(py)?.into_any(),
                },
            )?;
            d.set_item(
                intern!(py, "new_min_qty"),
                match replace_terms.new_min_qty {
                    FieldUpdate::Set(q) => Py::new(py, Qty { inner: q.as_qty() })?.into_any(),
                    FieldUpdate::Keep => py.None(),
                    FieldUpdate::Clear => clear_singleton(py)?.into_any(),
                },
            )?;
            d.set_item(
                intern!(py, "new_price_spec"),
                match replace_terms.new_price_spec {
                    FieldUpdate::Set(ps) => match price_spec_to_py(py, ps)? {
                        Some(dict) => dict.into_any().unbind(),
                        None => clear_singleton(py)?.into_any(),
                    },
                    FieldUpdate::Keep => py.None(),
                    FieldUpdate::Clear => clear_singleton(py)?.into_any(),
                },
            )?;
            d.set_item(
                intern!(py, "replace_terms"),
                replace_terms_to_dict(py, replace_terms)?,
            )?;
        }
        ClientOutput::ScheduleTimer {
            order_key,
            deadline_rev,
            expire_at,
        } => {
            d.set_item(intern!(py, "kind"), intern!(py, "schedule_timer"))?;
            d.set_item(intern!(py, "order_key"), order_key.to_raw())?;
            d.set_item(intern!(py, "deadline_rev"), deadline_rev.get())?;
            d.set_item(intern!(py, "expire_at"), expire_at.0)?;
        }
        ClientOutput::CancelTimer {
            order_key,
            deadline_rev,
        } => {
            d.set_item(intern!(py, "kind"), intern!(py, "cancel_timer"))?;
            d.set_item(intern!(py, "order_key"), order_key.to_raw())?;
            d.set_item(intern!(py, "deadline_rev"), deadline_rev.get())?;
        }
        ClientOutput::QueryOrder { order_key, reason } => {
            d.set_item(intern!(py, "kind"), intern!(py, "query_order"))?;
            d.set_item(intern!(py, "order_key"), order_key.to_raw())?;
            d.set_item(intern!(py, "reason"), query_reason_py(py, *reason))?;
        }
        ClientOutput::OrderAcked {
            order_key,
            venue_order_id,
        } => {
            d.set_item(intern!(py, "kind"), intern!(py, "order_acked"))?;
            d.set_item(intern!(py, "order_key"), order_key.to_raw())?;
            d.set_item(
                intern!(py, "venue_order_id"),
                venue_order_id.map(|v| bytes_to_py_str(py, v.as_bytes())),
            )?;
        }
        ClientOutput::ExecutionApplied {
            order_key,
            exec_id,
            qty,
            px,
        } => {
            d.set_item(intern!(py, "kind"), intern!(py, "execution_applied"))?;
            d.set_item(intern!(py, "order_key"), order_key.to_raw())?;
            d.set_item(
                intern!(py, "exec_id"),
                bytes_to_py_str(py, exec_id.as_bytes()),
            )?;
            d.set_item(intern!(py, "qty"), Py::new(py, Qty { inner: *qty })?)?;
            d.set_item(intern!(py, "px"), Py::new(py, Price { inner: *px })?)?;
        }
        ClientOutput::ExecutionBusted {
            order_key,
            exec_id,
            exec_ref_id,
        } => {
            d.set_item(intern!(py, "kind"), intern!(py, "execution_busted"))?;
            d.set_item(intern!(py, "order_key"), order_key.to_raw())?;
            d.set_item(
                intern!(py, "exec_id"),
                bytes_to_py_str(py, exec_id.as_bytes()),
            )?;
            d.set_item(
                intern!(py, "exec_ref_id"),
                bytes_to_py_str(py, exec_ref_id.as_bytes()),
            )?;
        }
        ClientOutput::ExecutionCorrected {
            order_key,
            exec_id,
            exec_ref_id,
            new_qty,
            new_px,
        } => {
            d.set_item(intern!(py, "kind"), intern!(py, "execution_corrected"))?;
            d.set_item(intern!(py, "order_key"), order_key.to_raw())?;
            d.set_item(
                intern!(py, "exec_id"),
                bytes_to_py_str(py, exec_id.as_bytes()),
            )?;
            d.set_item(
                intern!(py, "exec_ref_id"),
                bytes_to_py_str(py, exec_ref_id.as_bytes()),
            )?;
            d.set_item(
                intern!(py, "new_qty"),
                Py::new(py, Qty { inner: *new_qty })?,
            )?;
            d.set_item(
                intern!(py, "new_px"),
                Py::new(py, Price { inner: *new_px })?,
            )?;
        }
        ClientOutput::LevelAdjusted {
            order_key,
            delta_qty,
            qty_scale,
            reported_avg_px,
        } => {
            d.set_item(intern!(py, "kind"), intern!(py, "level_adjusted"))?;
            d.set_item(intern!(py, "order_key"), order_key.to_raw())?;
            d.set_item(intern!(py, "delta_qty"), *delta_qty)?;
            d.set_item(intern!(py, "qty_scale"), *qty_scale)?;
            d.set_item(
                intern!(py, "reported_avg_px"),
                reported_avg_px
                    .map(|p| Py::new(py, Price { inner: p }))
                    .transpose()?,
            )?;
        }
        ClientOutput::TermsConverged {
            order_key,
            order_qty,
            limit_px,
            stop_px,
            expire_at,
        } => {
            d.set_item(intern!(py, "kind"), intern!(py, "terms_converged"))?;
            d.set_item(intern!(py, "order_key"), order_key.to_raw())?;
            d.set_item(
                intern!(py, "order_qty"),
                Py::new(py, Qty { inner: *order_qty })?,
            )?;
            d.set_item(
                intern!(py, "limit_px"),
                limit_px
                    .map(|p| Py::new(py, Price { inner: p }))
                    .transpose()?,
            )?;
            d.set_item(
                intern!(py, "stop_px"),
                stop_px
                    .map(|p| Py::new(py, Price { inner: p }))
                    .transpose()?,
            )?;
            d.set_item(intern!(py, "expire_at"), expire_at.map(|ts| ts.0))?;
        }
        ClientOutput::LocalClosureReversed { order_key } => {
            d.set_item(intern!(py, "kind"), intern!(py, "local_closure_reversed"))?;
            d.set_item(intern!(py, "order_key"), order_key.to_raw())?;
        }
        ClientOutput::OrderClosed {
            order_key,
            closure,
            closure_source,
        } => {
            d.set_item(intern!(py, "kind"), intern!(py, "order_closed"))?;
            d.set_item(intern!(py, "order_key"), order_key.to_raw())?;
            d.set_item(intern!(py, "closure"), closure_state_py(py, *closure))?;
            d.set_item(
                intern!(py, "closure_source"),
                closure_source_py(py, *closure_source),
            )?;
        }
        ClientOutput::OrderAdopted { order_key } => {
            d.set_item(intern!(py, "kind"), intern!(py, "order_adopted"))?;
            d.set_item(intern!(py, "order_key"), order_key.to_raw())?;
        }
        ClientOutput::OrderPurged { order_key } => {
            d.set_item(intern!(py, "kind"), intern!(py, "order_purged"))?;
            d.set_item(intern!(py, "order_key"), order_key.to_raw())?;
        }
        ClientOutput::Overfill {
            order_key,
            cum_qty,
            order_qty,
        } => {
            d.set_item(intern!(py, "kind"), intern!(py, "overfill"))?;
            d.set_item(intern!(py, "order_key"), order_key.to_raw())?;
            d.set_item(
                intern!(py, "cum_qty"),
                Py::new(py, Qty { inner: *cum_qty })?,
            )?;
            d.set_item(
                intern!(py, "order_qty"),
                Py::new(py, Qty { inner: *order_qty })?,
            )?;
        }
        ClientOutput::Gap {
            order_key,
            missing_qty,
        } => {
            d.set_item(intern!(py, "kind"), intern!(py, "gap"))?;
            d.set_item(intern!(py, "order_key"), order_key.to_raw())?;
            d.set_item(
                intern!(py, "missing_qty"),
                Py::new(
                    py,
                    Qty {
                        inner: *missing_qty,
                    },
                )?,
            )?;
        }
        ClientOutput::UnsupportedStatus {
            order_key,
            fix_byte,
        } => {
            d.set_item(intern!(py, "kind"), intern!(py, "unsupported_status"))?;
            d.set_item(intern!(py, "order_key"), order_key.to_raw())?;
            d.set_item(intern!(py, "fix_byte"), *fix_byte)?;
        }
        ClientOutput::NumericOverflow { order_key } => {
            d.set_item(intern!(py, "kind"), intern!(py, "numeric_overflow"))?;
            d.set_item(intern!(py, "order_key"), order_key.to_raw())?;
        }
        ClientOutput::ReconciliationRequired { order_key, reason } => {
            d.set_item(intern!(py, "kind"), intern!(py, "reconciliation_required"))?;
            d.set_item(intern!(py, "order_key"), order_key.to_raw())?;
            d.set_item(intern!(py, "reason"), reconcile_reason_py(py, *reason))?;
        }
        ClientOutput::LateFillAfterClose { order_key, exec_id } => {
            d.set_item(intern!(py, "kind"), intern!(py, "late_fill_after_close"))?;
            d.set_item(intern!(py, "order_key"), order_key.to_raw())?;
            d.set_item(
                intern!(py, "exec_id"),
                bytes_to_py_str(py, exec_id.as_bytes()),
            )?;
        }
        ClientOutput::AliasCapacityExceeded { order_key } => {
            d.set_item(intern!(py, "kind"), intern!(py, "alias_capacity_exceeded"))?;
            d.set_item(intern!(py, "order_key"), order_key.to_raw())?;
        }
        ClientOutput::AliasCollision {
            order_key,
            colliding_order_key,
            colliding_id,
        } => {
            d.set_item(intern!(py, "kind"), intern!(py, "alias_collision"))?;
            d.set_item(intern!(py, "order_key"), order_key.to_raw())?;
            d.set_item(
                intern!(py, "colliding_order_key"),
                colliding_order_key.to_raw(),
            )?;
            d.set_item(
                intern!(py, "colliding_id"),
                bytes_to_py_str(py, colliding_id.as_bytes()),
            )?;
        }
        ClientOutput::UnknownExecInst {
            order_key,
            raw_bits,
        } => {
            d.set_item(intern!(py, "kind"), intern!(py, "unknown_exec_inst"))?;
            d.set_item(intern!(py, "order_key"), order_key.to_raw())?;
            d.set_item(intern!(py, "raw_bits"), *raw_bits)?;
        }
        ClientOutput::AllOrNonePartialClosure {
            order_key,
            cum_qty,
            order_qty,
        } => {
            d.set_item(
                intern!(py, "kind"),
                intern!(py, "all_or_none_partial_closure"),
            )?;
            d.set_item(intern!(py, "order_key"), order_key.to_raw())?;
            d.set_item(
                intern!(py, "cum_qty"),
                Py::new(py, Qty { inner: *cum_qty })?,
            )?;
            d.set_item(
                intern!(py, "order_qty"),
                Py::new(py, Qty { inner: *order_qty })?,
            )?;
        }
        ClientOutput::InvalidTermsForOrdType { order_key } => {
            d.set_item(
                intern!(py, "kind"),
                intern!(py, "invalid_terms_for_ord_type"),
            )?;
            d.set_item(intern!(py, "order_key"), order_key.to_raw())?;
        }
        _ => {
            d.set_item(intern!(py, "kind"), intern!(py, "other"))?;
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
    out.set_item(intern!(py, "outcome"), outcome_to_dict(py, res.outcome)?)?;
    let list = PyList::empty(py);
    for item in buf.iter().take(res.outputs_written).flatten() {
        list.append(venue_output_to_dict(py, item)?)?;
    }
    out.set_item(intern!(py, "outputs"), list)?;
    Ok(out)
}

fn pack_client_result<'py>(
    py: Python<'py>,
    res: ApplyResult,
    buf: &[Option<ClientOutput>; MAX_OUTPUTS_PER_CALL],
) -> PyResult<Bound<'py, PyDict>> {
    let out = PyDict::new(py);
    out.set_item(intern!(py, "outcome"), outcome_to_dict(py, res.outcome)?)?;
    let list = PyList::empty(py);
    for item in buf.iter().take(res.outputs_written).flatten() {
        list.append(client_output_to_dict(py, item)?)?;
    }
    out.set_item(intern!(py, "outputs"), list)?;
    Ok(out)
}

fn key_from_u64(v: u64) -> PyResult<OrderKey> {
    OrderKey::from_raw(v).map_err(to_py_err)
}

/// Authoritative venue-side order state machine registry.
#[pyclass(module = "ordstate")]
pub struct VenueRegistry {
    inner: ordstate_core::venue::VenueRegistry,
    imported_keys: HashSet<u64>,
}

impl VenueRegistry {
    fn map_order_err<E: core::fmt::Display>(&self, order_key: u64, err: E) -> PyErr {
        if self.imported_keys.contains(&order_key) {
            to_py_err(err)
        } else {
            to_py_err_with_create_hint(err)
        }
    }

    fn map_cl_ord_err<E: core::fmt::Display>(&self, cl_ord_id: &ClOrdId, err: E) -> PyErr {
        let is_imported = self
            .inner
            .resolve_cl_ord_id(cl_ord_id)
            .is_some_and(|k| self.imported_keys.contains(&k.to_raw()));
        if is_imported {
            to_py_err(err)
        } else {
            to_py_err_with_create_hint(err)
        }
    }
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
        Ok(Self {
            inner,
            imported_keys: HashSet::new(),
        })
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
        let id = ClOrdId::try_new(cl_ord_id.as_bytes()).map_err(to_py_err)?;
        Ok(self.inner.resolve_cl_ord_id(&id).map(OrderKey::to_raw))
    }

    fn resolve_venue_order_id(&self, venue_order_id: &str) -> PyResult<Option<u64>> {
        let id = VenueOrderId::try_new(venue_order_id.as_bytes()).map_err(to_py_err)?;
        Ok(self.inner.resolve_venue_order_id(&id).map(OrderKey::to_raw))
    }

    fn get_order(&self, order_key: u64) -> PyResult<OrderView> {
        let key = key_from_u64(order_key)?;
        let view = self.inner.get_order(key).map_err(to_py_err)?;
        Ok(OrderView { inner: view })
    }

    fn iter_orders(&self) -> Vec<u64> {
        self.inner.iter_orders().map(OrderKey::to_raw).collect()
    }

    fn export_order(&self, order_key: u64) -> PyResult<VenueOrderSnapshot> {
        let key = key_from_u64(order_key)?;
        let snap = self.inner.export_order(key).map_err(to_py_err)?;
        Ok(VenueOrderSnapshot { inner: snap })
    }

    fn import_order<'py>(
        &mut self,
        py: Python<'py>,
        snapshot: &VenueOrderSnapshot,
        ts: u64,
    ) -> PyResult<Bound<'py, PyDict>> {
        let input = VenueInput::VenueImportOrder {
            snapshot: snapshot.inner,
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self.inner.apply(input, &mut buf).map_err(to_py_err)?;
        if res.outcome == Outcome::Applied {
            if let Some(k) = res.key {
                self.imported_keys.insert(k.to_raw());
            }
        }
        pack_venue_result(py, res, &buf)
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
        price_spec = None,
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
        price_spec: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let parsed_price_spec = parse_price_spec(price_spec)?;
        let px_scale = term_price_scale.unwrap_or_else(|| {
            let mut max_s: Option<u8> = None;
            if let Some(p) = limit_px {
                max_s = Some(max_s.map_or(p.inner.scale(), |m| m.max(p.inner.scale())));
            }
            if let Some(p) = stop_px {
                max_s = Some(max_s.map_or(p.inner.scale(), |m| m.max(p.inner.scale())));
            }
            if let Some(ps) = price_spec_max_scale(parsed_price_spec) {
                max_s = Some(max_s.map_or(ps, |m| m.max(ps)));
            }
            max_s.unwrap_or(2)
        });
        let qty_scale = term_qty_scale.unwrap_or_else(|| {
            let mut s = qty.inner.scale();
            if let Some(q) = display_qty {
                s = s.max(q.inner.scale());
            }
            if let Some(q) = min_qty {
                s = s.max(q.inner.scale());
            }
            s
        });
        let norm_limit_px = limit_px.map(|p| {
            term_price_scale.map_or(p.inner, |s| normalize_price_to_max_scale(p.inner, s))
        });
        let norm_stop_px = stop_px.map(|p| {
            term_price_scale.map_or(p.inner, |s| normalize_price_to_max_scale(p.inner, s))
        });
        let norm_price_spec = term_price_scale.map_or(parsed_price_spec, |s| {
            normalize_price_spec_to_max_scale(parsed_price_spec, s)
        });
        let norm_qty =
            term_qty_scale.map_or(qty.inner, |s| normalize_qty_to_max_scale(qty.inner, s));
        let norm_display_qty = display_qty
            .map(|q| term_qty_scale.map_or(q.inner, |s| normalize_qty_to_max_scale(q.inner, s)));
        let norm_min_qty = min_qty
            .map(|q| term_qty_scale.map_or(q.inner, |s| normalize_qty_to_max_scale(q.inner, s)));
        let input = VenueInput::ClientNewOrder {
            cl_ord_id: ClOrdId::try_new(cl_ord_id.as_bytes()).map_err(to_py_err)?,
            report_exec_id: ExecId::try_new(report_exec_id.as_bytes()).map_err(to_py_err)?,
            instrument_id: InstrumentId::try_new(instrument_id.as_bytes()).map_err(to_py_err)?,
            side: parse_side(side)?,
            ord_type: parse_ord_type(ord_type)?,
            tif: parse_tif(tif)?,
            exec_inst: ExecInstFlags(exec_inst),
            term_price_scale: px_scale,
            term_qty_scale: qty_scale,
            qty: norm_qty,
            limit_px: norm_limit_px,
            stop_px: norm_stop_px,
            display_qty: norm_display_qty,
            min_qty: norm_min_qty,
            price_spec: norm_price_spec,
            expire_at: expire_at.map(Timestamp),
            user_data: UserData(user_data),
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let explicit_scale = term_price_scale.is_some() || term_qty_scale.is_some();
        let res = self.inner.apply(input, &mut buf).map_err(|e| {
            if explicit_scale {
                to_py_err_explicit_scale(e)
            } else {
                to_py_err_with_create_hint(e)
            }
        })?;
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
            exec_id: ExecId::try_new(exec_id.as_bytes()).map_err(to_py_err)?,
            venue_order_id: VenueOrderId::try_new(venue_order_id.as_bytes()).map_err(to_py_err)?,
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
            exec_id: ExecId::try_new(exec_id.as_bytes()).map_err(to_py_err)?,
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
            exec_id: ExecId::try_new(exec_id.as_bytes()).map_err(to_py_err)?,
            last_qty: to_non_zero_qty(last_qty)?,
            last_px: last_px.inner,
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self
            .inner
            .apply(input, &mut buf)
            .map_err(|e| self.map_order_err(order_key, e))?;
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
            cl_ord_id: ClOrdId::try_new(cl_ord_id.as_bytes()).map_err(to_py_err)?,
            orig_cl_ord_id: ClOrdId::try_new(orig_cl_ord_id.as_bytes()).map_err(to_py_err)?,
            report_exec_id: ExecId::try_new(report_exec_id.as_bytes()).map_err(to_py_err)?,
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
            .map(|s| ClOrdId::try_new(s.as_bytes()))
            .transpose()
            .map_err(to_py_err)?;
        let input = VenueInput::EngineAcceptCancel {
            key: key_from_u64(order_key)?,
            exec_id: ExecId::try_new(exec_id.as_bytes()).map_err(to_py_err)?,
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
            req_cl_ord_id: ClOrdId::try_new(req_cl_ord_id.as_bytes()).map_err(to_py_err)?,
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
        new_expire_at = None,
        new_display_qty = None,
        new_min_qty = None,
        new_price_spec = None,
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
        new_limit_px: Option<&Bound<'_, PyAny>>,
        new_stop_px: Option<&Bound<'_, PyAny>>,
        new_expire_at: Option<&Bound<'_, PyAny>>,
        new_display_qty: Option<&Bound<'_, PyAny>>,
        new_min_qty: Option<&Bound<'_, PyAny>>,
        new_price_spec: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let orig_cl = ClOrdId::try_new(orig_cl_ord_id.as_bytes()).map_err(to_py_err)?;
        let input = VenueInput::ClientReplaceRequest {
            cl_ord_id: ClOrdId::try_new(cl_ord_id.as_bytes()).map_err(to_py_err)?,
            orig_cl_ord_id: orig_cl,
            report_exec_id: ExecId::try_new(report_exec_id.as_bytes()).map_err(to_py_err)?,
            new_qty: new_qty.inner,
            new_limit_px: parse_field_update_price(new_limit_px)?,
            new_stop_px: parse_field_update_price(new_stop_px)?,
            new_expire_at: parse_field_update_ts(new_expire_at)?,
            new_display_qty: parse_field_update_qty(new_display_qty)?,
            new_min_qty: parse_field_update_qty(new_min_qty)?,
            new_price_spec: parse_field_update_price_spec(new_price_spec)?,
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self
            .inner
            .apply(input, &mut buf)
            .map_err(|e| self.map_cl_ord_err(&orig_cl, e))?;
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
            .map(|s| VenueOrderId::try_new(s.as_bytes()))
            .transpose()
            .map_err(to_py_err)?;
        let input = VenueInput::EngineAcceptReplace {
            key: key_from_u64(order_key)?,
            exec_id: ExecId::try_new(exec_id.as_bytes()).map_err(to_py_err)?,
            req_cl_ord_id: ClOrdId::try_new(req_cl_ord_id.as_bytes()).map_err(to_py_err)?,
            new_venue_order_id: vid,
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self.inner.apply(input, &mut buf).map_err(to_py_err)?;
        pack_venue_result(py, res, &buf)
    }

    #[pyo3(signature = (order_key, req_cl_ord_id, reason = "other", venue_code = 0, ts = 0))]
    fn engine_reject_replace<'py>(
        &mut self,
        py: Python<'py>,
        order_key: u64,
        req_cl_ord_id: &str,
        reason: &str,
        venue_code: i32,
        ts: u64,
    ) -> PyResult<Bound<'py, PyDict>> {
        let input = VenueInput::EngineRejectReplace {
            key: key_from_u64(order_key)?,
            req_cl_ord_id: ClOrdId::try_new(req_cl_ord_id.as_bytes()).map_err(to_py_err)?,
            reason: parse_cxl_rej_reason(reason)?,
            venue_code,
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self.inner.apply(input, &mut buf).map_err(to_py_err)?;
        pack_venue_result(py, res, &buf)
    }

    #[pyo3(signature = (order_key, exec_id, exec_ref_id, ts, *, reopen))]
    fn engine_bust<'py>(
        &mut self,
        py: Python<'py>,
        order_key: u64,
        exec_id: &str,
        exec_ref_id: &str,
        ts: u64,
        reopen: bool,
    ) -> PyResult<Bound<'py, PyDict>> {
        let input = VenueInput::EngineBust {
            key: key_from_u64(order_key)?,
            exec_id: ExecId::try_new(exec_id.as_bytes()).map_err(to_py_err)?,
            exec_ref_id: ExecId::try_new(exec_ref_id.as_bytes()).map_err(to_py_err)?,
            reopen,
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self.inner.apply(input, &mut buf).map_err(to_py_err)?;
        pack_venue_result(py, res, &buf)
    }

    #[pyo3(signature = (order_key, exec_id, exec_ref_id, new_qty, new_px, ts, *, reopen))]
    #[allow(clippy::too_many_arguments)]
    fn engine_correct<'py>(
        &mut self,
        py: Python<'py>,
        order_key: u64,
        exec_id: &str,
        exec_ref_id: &str,
        new_qty: &Qty,
        new_px: &Price,
        ts: u64,
        reopen: bool,
    ) -> PyResult<Bound<'py, PyDict>> {
        let input = VenueInput::EngineCorrect {
            key: key_from_u64(order_key)?,
            exec_id: ExecId::try_new(exec_id.as_bytes()).map_err(to_py_err)?,
            exec_ref_id: ExecId::try_new(exec_ref_id.as_bytes()).map_err(to_py_err)?,
            new_qty: to_non_zero_qty(new_qty)?,
            new_px: new_px.inner,
            reopen,
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self
            .inner
            .apply(input, &mut buf)
            .map_err(|e| self.map_order_err(order_key, e))?;
        pack_venue_result(py, res, &buf)
    }

    fn venue_timer<'py>(
        &mut self,
        py: Python<'py>,
        order_key: u64,
        deadline_rev: u64,
        now: u64,
    ) -> PyResult<Bound<'py, PyDict>> {
        let input = VenueInput::VenueTimer {
            key: key_from_u64(order_key)?,
            deadline_rev: DeadlineRev::new(deadline_rev),
            now: Timestamp(now),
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
            .map(|s| ExecId::try_new(s.as_bytes()))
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
        let res = self
            .inner
            .apply(input, &mut buf)
            .map_err(|e| self.map_order_err(order_key, e))?;
        pack_venue_result(py, res, &buf)
    }

    #[pyo3(signature = (order_key, exec_id, reason, restate_rev, new_stop_px, ts))]
    #[allow(clippy::too_many_arguments)]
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
            exec_id: ExecId::try_new(exec_id.as_bytes()).map_err(to_py_err)?,
            reason: parse_restate_reason(reason)?,
            restate_rev,
            new_stop_px: new_stop_px.inner,
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self
            .inner
            .apply(input, &mut buf)
            .map_err(|e| self.map_order_err(order_key, e))?;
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
            exec_id: ExecId::try_new(exec_id.as_bytes()).map_err(to_py_err)?,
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
        if res.outcome == Outcome::Applied {
            self.imported_keys.remove(&order_key);
        }
        pack_venue_result(py, res, &buf)
    }
}

/// Convergent client-side order state machine registry.
#[pyclass(module = "ordstate")]
pub struct ClientRegistry {
    inner: ordstate_core::client::ClientRegistry,
    adopted_keys: HashSet<u64>,
}

impl ClientRegistry {
    fn map_order_err<E: core::fmt::Display>(&self, order_key: u64, err: E) -> PyErr {
        if self.adopted_keys.contains(&order_key) {
            to_py_err(err)
        } else {
            to_py_err_with_create_hint(err)
        }
    }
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
        Ok(Self {
            inner,
            adopted_keys: HashSet::new(),
        })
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
        let id = ClOrdId::try_new(cl_ord_id.as_bytes()).map_err(to_py_err)?;
        Ok(self.inner.resolve_cl_ord_id(&id).map(OrderKey::to_raw))
    }

    fn resolve_venue_order_id(&self, venue_order_id: &str) -> PyResult<Option<u64>> {
        let id = VenueOrderId::try_new(venue_order_id.as_bytes()).map_err(to_py_err)?;
        Ok(self.inner.resolve_venue_order_id(&id).map(OrderKey::to_raw))
    }

    fn get_order(&self, order_key: u64) -> PyResult<OrderView> {
        let key = key_from_u64(order_key)?;
        let view = self.inner.get_order(key).map_err(to_py_err)?;
        Ok(OrderView { inner: view })
    }

    fn iter_orders(&self) -> Vec<u64> {
        self.inner.iter_orders().map(OrderKey::to_raw).collect()
    }

    fn export_order(&self, order_key: u64) -> PyResult<OrderSnapshot> {
        let key = key_from_u64(order_key)?;
        let snap = self.inner.export_order(key).map_err(to_py_err)?;
        Ok(OrderSnapshot { inner: snap })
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
        price_spec = None,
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
        price_spec: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let parsed_price_spec = parse_price_spec(price_spec)?;
        let px_scale = term_price_scale.unwrap_or_else(|| {
            let mut max_s: Option<u8> = None;
            if let Some(p) = limit_px {
                max_s = Some(max_s.map_or(p.inner.scale(), |m| m.max(p.inner.scale())));
            }
            if let Some(p) = stop_px {
                max_s = Some(max_s.map_or(p.inner.scale(), |m| m.max(p.inner.scale())));
            }
            if let Some(ps) = price_spec_max_scale(parsed_price_spec) {
                max_s = Some(max_s.map_or(ps, |m| m.max(ps)));
            }
            max_s.unwrap_or(2)
        });
        let qty_scale = term_qty_scale.unwrap_or_else(|| {
            let mut s = qty.inner.scale();
            if let Some(q) = display_qty {
                s = s.max(q.inner.scale());
            }
            if let Some(q) = min_qty {
                s = s.max(q.inner.scale());
            }
            s
        });
        let norm_limit_px = limit_px.map(|p| {
            term_price_scale.map_or(p.inner, |s| normalize_price_to_max_scale(p.inner, s))
        });
        let norm_stop_px = stop_px.map(|p| {
            term_price_scale.map_or(p.inner, |s| normalize_price_to_max_scale(p.inner, s))
        });
        let norm_price_spec = term_price_scale.map_or(parsed_price_spec, |s| {
            normalize_price_spec_to_max_scale(parsed_price_spec, s)
        });
        let norm_qty =
            term_qty_scale.map_or(qty.inner, |s| normalize_qty_to_max_scale(qty.inner, s));
        let norm_display_qty = display_qty
            .map(|q| term_qty_scale.map_or(q.inner, |s| normalize_qty_to_max_scale(q.inner, s)));
        let norm_min_qty = min_qty
            .map(|q| term_qty_scale.map_or(q.inner, |s| normalize_qty_to_max_scale(q.inner, s)));
        let input = ClientInput::SendNew {
            cl_ord_id: ClOrdId::try_new(cl_ord_id.as_bytes()).map_err(to_py_err)?,
            instrument_id: InstrumentId::try_new(instrument_id.as_bytes()).map_err(to_py_err)?,
            side: parse_side(side)?,
            ord_type: parse_ord_type(ord_type)?,
            tif: parse_tif(tif)?,
            exec_inst: ExecInstFlags(exec_inst),
            term_price_scale: px_scale,
            term_qty_scale: qty_scale,
            qty: NonZeroQty::try_from_qty(norm_qty).map_err(to_py_err)?,
            limit_px: norm_limit_px,
            stop_px: norm_stop_px,
            display_qty: norm_display_qty
                .map(|q| NonZeroQty::try_from_qty(q).map_err(to_py_err))
                .transpose()?,
            min_qty: norm_min_qty
                .map(|q| NonZeroQty::try_from_qty(q).map_err(to_py_err))
                .transpose()?,
            price_spec: norm_price_spec,
            expire_at: expire_at.map(Timestamp),
            user_data: UserData(user_data),
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let explicit_scale = term_price_scale.is_some() || term_qty_scale.is_some();
        let res = self.inner.apply(input, &mut buf).map_err(|e| {
            if explicit_scale {
                to_py_err_explicit_scale(e)
            } else {
                to_py_err_with_create_hint(e)
            }
        })?;
        pack_client_result(py, res, &buf)
    }

    #[pyo3(signature = (order_key, ts, cl_ord_id = None, venue_order_id = None, obs_boundary = None))]
    fn on_ack_new<'py>(
        &mut self,
        py: Python<'py>,
        order_key: u64,
        ts: u64,
        cl_ord_id: Option<&str>,
        venue_order_id: Option<&str>,
        obs_boundary: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let input = ClientInput::OnAckNew {
            target: OrderRef::Key(key_from_u64(order_key)?),
            cl_ord_id: cl_ord_id
                .map(|s| ClOrdId::try_new(s.as_bytes()))
                .transpose()
                .map_err(to_py_err)?,
            venue_order_id: venue_order_id
                .map(|s| VenueOrderId::try_new(s.as_bytes()))
                .transpose()
                .map_err(to_py_err)?,
            obs_boundary: parse_obs_boundary(obs_boundary)?,
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self.inner.apply(input, &mut buf).map_err(to_py_err)?;
        pack_client_result(py, res, &buf)
    }

    #[pyo3(signature = (order_key, ts, reason = "other", venue_code = 0, cl_ord_id = None, venue_order_id = None, obs_boundary = None))]
    #[allow(clippy::too_many_arguments)]
    fn on_reject_new<'py>(
        &mut self,
        py: Python<'py>,
        order_key: u64,
        ts: u64,
        reason: &str,
        venue_code: i32,
        cl_ord_id: Option<&str>,
        venue_order_id: Option<&str>,
        obs_boundary: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let input = ClientInput::OnRejectNew {
            target: OrderRef::Key(key_from_u64(order_key)?),
            cl_ord_id: cl_ord_id
                .map(|s| ClOrdId::try_new(s.as_bytes()))
                .transpose()
                .map_err(to_py_err)?,
            venue_order_id: venue_order_id
                .map(|s| VenueOrderId::try_new(s.as_bytes()))
                .transpose()
                .map_err(to_py_err)?,
            obs_boundary: parse_obs_boundary(obs_boundary)?,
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
        obs_boundary = None,
        reported_status = None,
        alias_segment = None,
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
        obs_boundary: Option<&Bound<'_, PyAny>>,
        reported_status: Option<&str>,
        alias_segment: Option<&str>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let input = ClientInput::OnExecution {
            target: OrderRef::Key(key_from_u64(order_key)?),
            cl_ord_id: cl_ord_id
                .map(|s| ClOrdId::try_new(s.as_bytes()))
                .transpose()
                .map_err(to_py_err)?,
            venue_order_id: venue_order_id
                .map(|s| VenueOrderId::try_new(s.as_bytes()))
                .transpose()
                .map_err(to_py_err)?,
            obs_boundary: parse_obs_boundary(obs_boundary)?,
            exec_id: ExecId::try_new(exec_id.as_bytes()).map_err(to_py_err)?,
            last_qty: to_non_zero_qty(last_qty)?,
            last_px: last_px.inner,
            reported_cum: reported_cum.map(|q| q.inner),
            reported_leaves: reported_leaves.map(|q| q.inner),
            reported_avg_px: reported_avg_px.map(|p| p.inner),
            reported_status: reported_status.map(parse_reported_status).transpose()?,
            alias_segment: alias_segment
                .map(|s| ExtId::try_non_empty(s.as_bytes(), "alias_segment"))
                .transpose()
                .map_err(to_py_err)?,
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
            req_cl_ord_id: ClOrdId::try_new(req_cl_ord_id.as_bytes()).map_err(to_py_err)?,
            target: OrderRef::Key(key_from_u64(order_key)?),
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self.inner.apply(input, &mut buf).map_err(to_py_err)?;
        pack_client_result(py, res, &buf)
    }

    #[pyo3(signature = (
        order_key,
        ts,
        cl_ord_id = None,
        venue_order_id = None,
        reported_cum = None,
        obs_boundary = None,
        reported_leaves = None,
        reported_avg_px = None,
    ))]
    #[allow(clippy::too_many_arguments)]
    fn on_canceled<'py>(
        &mut self,
        py: Python<'py>,
        order_key: u64,
        ts: u64,
        cl_ord_id: Option<&str>,
        venue_order_id: Option<&str>,
        reported_cum: Option<&Qty>,
        obs_boundary: Option<&Bound<'_, PyAny>>,
        reported_leaves: Option<&Qty>,
        reported_avg_px: Option<&Price>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let input = ClientInput::OnCanceled {
            target: OrderRef::Key(key_from_u64(order_key)?),
            cl_ord_id: cl_ord_id
                .map(|s| ClOrdId::try_new(s.as_bytes()))
                .transpose()
                .map_err(to_py_err)?,
            venue_order_id: venue_order_id
                .map(|s| VenueOrderId::try_new(s.as_bytes()))
                .transpose()
                .map_err(to_py_err)?,
            obs_boundary: parse_obs_boundary(obs_boundary)?,
            reported_cum: reported_cum.map(|q| q.inner),
            reported_leaves: reported_leaves.map(|q| q.inner),
            reported_avg_px: reported_avg_px.map(|p| p.inner),
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self.inner.apply(input, &mut buf).map_err(to_py_err)?;
        pack_client_result(py, res, &buf)
    }

    #[pyo3(signature = (
        req_cl_ord_id,
        order_key,
        new_qty,
        ts,
        new_limit_px = None,
        new_stop_px = None,
        new_expire_at = None,
        new_display_qty = None,
        new_min_qty = None,
        new_price_spec = None,
    ))]
    #[allow(clippy::too_many_arguments)]
    fn send_replace<'py>(
        &mut self,
        py: Python<'py>,
        req_cl_ord_id: &str,
        order_key: u64,
        new_qty: &Qty,
        ts: u64,
        new_limit_px: Option<&Bound<'_, PyAny>>,
        new_stop_px: Option<&Bound<'_, PyAny>>,
        new_expire_at: Option<&Bound<'_, PyAny>>,
        new_display_qty: Option<&Bound<'_, PyAny>>,
        new_min_qty: Option<&Bound<'_, PyAny>>,
        new_price_spec: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let input = ClientInput::SendReplace {
            req_cl_ord_id: ClOrdId::try_new(req_cl_ord_id.as_bytes()).map_err(to_py_err)?,
            target: OrderRef::Key(key_from_u64(order_key)?),
            new_qty: to_non_zero_qty(new_qty)?,
            new_limit_px: parse_field_update_price(new_limit_px)?,
            new_stop_px: parse_field_update_price(new_stop_px)?,
            new_expire_at: parse_field_update_ts(new_expire_at)?,
            new_display_qty: parse_field_update_nz_qty(new_display_qty)?,
            new_min_qty: parse_field_update_nz_qty(new_min_qty)?,
            new_price_spec: parse_field_update_price_spec(new_price_spec)?,
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self
            .inner
            .apply(input, &mut buf)
            .map_err(|e| self.map_order_err(order_key, e))?;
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
        new_expire_at = None,
        new_display_qty = None,
        new_min_qty = None,
        new_price_spec = None,
        obs_boundary = None,
        cl_ord_id = None,
        venue_order_id = None,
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
        new_limit_px: Option<&Bound<'_, PyAny>>,
        new_stop_px: Option<&Bound<'_, PyAny>>,
        new_venue_order_id: Option<&str>,
        resets_cum_baseline: bool,
        new_expire_at: Option<&Bound<'_, PyAny>>,
        new_display_qty: Option<&Bound<'_, PyAny>>,
        new_min_qty: Option<&Bound<'_, PyAny>>,
        new_price_spec: Option<&Bound<'_, PyAny>>,
        obs_boundary: Option<&Bound<'_, PyAny>>,
        cl_ord_id: Option<&str>,
        venue_order_id: Option<&str>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let input = ClientInput::OnReplaced {
            target: OrderRef::Key(key_from_u64(order_key)?),
            cl_ord_id: cl_ord_id
                .map(|s| ClOrdId::try_new(s.as_bytes()))
                .transpose()
                .map_err(to_py_err)?,
            venue_order_id: venue_order_id
                .map(|s| VenueOrderId::try_new(s.as_bytes()))
                .transpose()
                .map_err(to_py_err)?,
            obs_boundary: parse_obs_boundary(obs_boundary)?,
            req_cl_ord_id: req_cl_ord_id
                .map(|s| ClOrdId::try_new(s.as_bytes()))
                .transpose()
                .map_err(to_py_err)?,
            unsolicited,
            new_venue_order_id: new_venue_order_id
                .map(|s| VenueOrderId::try_new(s.as_bytes()))
                .transpose()
                .map_err(to_py_err)?,
            new_qty: to_non_zero_qty(new_qty)?,
            new_limit_px: parse_field_update_price(new_limit_px)?,
            new_stop_px: parse_field_update_price(new_stop_px)?,
            new_expire_at: parse_field_update_ts(new_expire_at)?,
            new_display_qty: parse_field_update_nz_qty(new_display_qty)?,
            new_min_qty: parse_field_update_nz_qty(new_min_qty)?,
            new_price_spec: parse_field_update_price_spec(new_price_spec)?,
            resets_cum_baseline,
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self
            .inner
            .apply(input, &mut buf)
            .map_err(|e| self.map_order_err(order_key, e))?;
        pack_client_result(py, res, &buf)
    }

    #[pyo3(signature = (order_key, ts, cl_ord_id = None, venue_order_id = None, reported_cum = None, obs_boundary = None))]
    fn on_expired<'py>(
        &mut self,
        py: Python<'py>,
        order_key: u64,
        ts: u64,
        cl_ord_id: Option<&str>,
        venue_order_id: Option<&str>,
        reported_cum: Option<&Qty>,
        obs_boundary: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let input = ClientInput::OnExpired {
            target: OrderRef::Key(key_from_u64(order_key)?),
            cl_ord_id: cl_ord_id
                .map(|s| ClOrdId::try_new(s.as_bytes()))
                .transpose()
                .map_err(to_py_err)?,
            venue_order_id: venue_order_id
                .map(|s| VenueOrderId::try_new(s.as_bytes()))
                .transpose()
                .map_err(to_py_err)?,
            obs_boundary: parse_obs_boundary(obs_boundary)?,
            reported_cum: reported_cum.map(|q| q.inner),
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self.inner.apply(input, &mut buf).map_err(to_py_err)?;
        pack_client_result(py, res, &buf)
    }

    #[pyo3(signature = (
        order_key,
        req_cl_ord_id,
        ts,
        response_to,
        reason = "other",
        venue_code = 0,
        cl_ord_id = None,
        venue_order_id = None,
        reported_status = None,
        obs_boundary = None,
    ))]
    #[allow(clippy::too_many_arguments)]
    fn on_cancel_reject<'py>(
        &mut self,
        py: Python<'py>,
        order_key: u64,
        req_cl_ord_id: &str,
        ts: u64,
        response_to: &str,
        reason: &str,
        venue_code: i32,
        cl_ord_id: Option<&str>,
        venue_order_id: Option<&str>,
        reported_status: Option<&str>,
        obs_boundary: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let input = ClientInput::OnCancelReject {
            target: OrderRef::Key(key_from_u64(order_key)?),
            cl_ord_id: cl_ord_id
                .map(|s| ClOrdId::try_new(s.as_bytes()))
                .transpose()
                .map_err(to_py_err)?,
            venue_order_id: venue_order_id
                .map(|s| VenueOrderId::try_new(s.as_bytes()))
                .transpose()
                .map_err(to_py_err)?,
            obs_boundary: parse_obs_boundary(obs_boundary)?,
            req_cl_ord_id: ClOrdId::try_new(req_cl_ord_id.as_bytes()).map_err(to_py_err)?,
            response_to: parse_cxl_rej_response_to(response_to)?,
            reason: parse_cxl_rej_reason(reason)?,
            reported_status: reported_status.map(parse_reported_status).transpose()?,
            venue_code,
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self.inner.apply(input, &mut buf).map_err(to_py_err)?;
        pack_client_result(py, res, &buf)
    }

    #[pyo3(signature = (
        order_key,
        ts,
        restatement_reason = "other",
        triggered = false,
        new_qty = None,
        new_limit_px = None,
        new_stop_px = None,
        cl_ord_id = None,
        venue_order_id = None,
        reported_status = None,
        new_display_qty = None,
        new_min_qty = None,
        new_price_spec = None,
        obs_boundary = None,
    ))]
    #[allow(clippy::too_many_arguments)]
    fn on_restated<'py>(
        &mut self,
        py: Python<'py>,
        order_key: u64,
        ts: u64,
        restatement_reason: &str,
        triggered: bool,
        new_qty: Option<&Qty>,
        new_limit_px: Option<&Price>,
        new_stop_px: Option<&Price>,
        cl_ord_id: Option<&str>,
        venue_order_id: Option<&str>,
        reported_status: Option<&str>,
        new_display_qty: Option<&Bound<'_, PyAny>>,
        new_min_qty: Option<&Bound<'_, PyAny>>,
        new_price_spec: Option<&Bound<'_, PyAny>>,
        obs_boundary: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let input = ClientInput::OnRestated {
            target: OrderRef::Key(key_from_u64(order_key)?),
            cl_ord_id: cl_ord_id
                .map(|s| ClOrdId::try_new(s.as_bytes()))
                .transpose()
                .map_err(to_py_err)?,
            venue_order_id: venue_order_id
                .map(|s| VenueOrderId::try_new(s.as_bytes()))
                .transpose()
                .map_err(to_py_err)?,
            obs_boundary: parse_obs_boundary(obs_boundary)?,
            restatement_reason: parse_restate_reason(restatement_reason)?,
            triggered,
            new_qty: new_qty.map(to_non_zero_qty).transpose()?,
            new_limit_px: new_limit_px.map(|p| p.inner),
            new_stop_px: new_stop_px.map(|p| p.inner),
            new_display_qty: parse_field_update_nz_qty(new_display_qty)?,
            new_min_qty: parse_field_update_nz_qty(new_min_qty)?,
            new_price_spec: parse_field_update_price_spec(new_price_spec)?,
            reported_status: reported_status.map(parse_reported_status).transpose()?,
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self
            .inner
            .apply(input, &mut buf)
            .map_err(|e| self.map_order_err(order_key, e))?;
        pack_client_result(py, res, &buf)
    }

    #[pyo3(signature = (
        order_key,
        exec_id,
        exec_ref_id,
        ts,
        rev_num = None,
        reported_cum = None,
        reported_leaves = None,
        reported_status = None,
        cl_ord_id = None,
        venue_order_id = None,
        freshness_proven = false,
        predecessor_proven = false,
        obs_boundary = None,
    ))]
    #[allow(clippy::too_many_arguments)]
    fn on_trade_cancel<'py>(
        &mut self,
        py: Python<'py>,
        order_key: u64,
        exec_id: &str,
        exec_ref_id: &str,
        ts: u64,
        rev_num: Option<u64>,
        reported_cum: Option<&Qty>,
        reported_leaves: Option<&Qty>,
        reported_status: Option<&str>,
        cl_ord_id: Option<&str>,
        venue_order_id: Option<&str>,
        freshness_proven: bool,
        predecessor_proven: bool,
        obs_boundary: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let input = ClientInput::OnTradeCancel {
            target: OrderRef::Key(key_from_u64(order_key)?),
            cl_ord_id: cl_ord_id
                .map(|s| ClOrdId::try_new(s.as_bytes()))
                .transpose()
                .map_err(to_py_err)?,
            venue_order_id: venue_order_id
                .map(|s| VenueOrderId::try_new(s.as_bytes()))
                .transpose()
                .map_err(to_py_err)?,
            obs_boundary: parse_obs_boundary(obs_boundary)?,
            exec_id: ExecId::try_new(exec_id.as_bytes()).map_err(to_py_err)?,
            exec_ref_id: ExecId::try_new(exec_ref_id.as_bytes()).map_err(to_py_err)?,
            rev_num,
            reported_cum: reported_cum.map(|q| q.inner),
            reported_leaves: reported_leaves.map(|q| q.inner),
            reported_status: reported_status.map(parse_reported_status).transpose()?,
            freshness_proven,
            predecessor_proven,
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self.inner.apply(input, &mut buf).map_err(to_py_err)?;
        pack_client_result(py, res, &buf)
    }

    #[pyo3(signature = (
        order_key,
        exec_id,
        exec_ref_id,
        new_qty,
        new_px,
        ts,
        rev_num = None,
        reported_cum = None,
        reported_leaves = None,
        reported_status = None,
        cl_ord_id = None,
        venue_order_id = None,
        freshness_proven = false,
        predecessor_proven = false,
        obs_boundary = None,
    ))]
    #[allow(clippy::too_many_arguments)]
    fn on_trade_correct<'py>(
        &mut self,
        py: Python<'py>,
        order_key: u64,
        exec_id: &str,
        exec_ref_id: &str,
        new_qty: &Qty,
        new_px: &Price,
        ts: u64,
        rev_num: Option<u64>,
        reported_cum: Option<&Qty>,
        reported_leaves: Option<&Qty>,
        reported_status: Option<&str>,
        cl_ord_id: Option<&str>,
        venue_order_id: Option<&str>,
        freshness_proven: bool,
        predecessor_proven: bool,
        obs_boundary: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let input = ClientInput::OnTradeCorrect {
            target: OrderRef::Key(key_from_u64(order_key)?),
            cl_ord_id: cl_ord_id
                .map(|s| ClOrdId::try_new(s.as_bytes()))
                .transpose()
                .map_err(to_py_err)?,
            venue_order_id: venue_order_id
                .map(|s| VenueOrderId::try_new(s.as_bytes()))
                .transpose()
                .map_err(to_py_err)?,
            obs_boundary: parse_obs_boundary(obs_boundary)?,
            exec_id: ExecId::try_new(exec_id.as_bytes()).map_err(to_py_err)?,
            exec_ref_id: ExecId::try_new(exec_ref_id.as_bytes()).map_err(to_py_err)?,
            rev_num,
            new_qty: to_non_zero_qty(new_qty)?,
            new_px: new_px.inner,
            reported_cum: reported_cum.map(|q| q.inner),
            reported_leaves: reported_leaves.map(|q| q.inner),
            reported_status: reported_status.map(parse_reported_status).transpose()?,
            freshness_proven,
            predecessor_proven,
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self.inner.apply(input, &mut buf).map_err(to_py_err)?;
        pack_client_result(py, res, &buf)
    }

    #[pyo3(signature = (
        order_key,
        snapshot,
        ts,
        authoritative,
        cutover_proven = false,
        cl_ord_id = None,
        venue_order_id = None,
        resolved_cancel_req_id = None,
        resolved_replace_req_id = None,
    ))]
    #[allow(clippy::too_many_arguments)]
    fn on_order_snapshot<'py>(
        &mut self,
        py: Python<'py>,
        order_key: u64,
        snapshot: &OrderSnapshot,
        ts: u64,
        authoritative: bool,
        cutover_proven: bool,
        cl_ord_id: Option<&str>,
        venue_order_id: Option<&str>,
        resolved_cancel_req_id: Option<&str>,
        resolved_replace_req_id: Option<&str>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let input = ClientInput::OnOrderSnapshot {
            target: OrderRef::Key(key_from_u64(order_key)?),
            cl_ord_id: cl_ord_id
                .map(|s| ClOrdId::try_new(s.as_bytes()))
                .transpose()
                .map_err(to_py_err)?,
            venue_order_id: venue_order_id
                .map(|s| VenueOrderId::try_new(s.as_bytes()))
                .transpose()
                .map_err(to_py_err)?,
            snapshot: snapshot.inner,
            authoritative,
            cutover_proven,
            resolved_cancel_req_id: resolved_cancel_req_id
                .map(|s| ClOrdId::try_new(s.as_bytes()))
                .transpose()
                .map_err(to_py_err)?,
            resolved_replace_req_id: resolved_replace_req_id
                .map(|s| ClOrdId::try_new(s.as_bytes()))
                .transpose()
                .map_err(to_py_err)?,
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self.inner.apply(input, &mut buf).map_err(to_py_err)?;
        pack_client_result(py, res, &buf)
    }

    #[pyo3(signature = (
        instrument_id,
        snapshot,
        ts,
        cl_ord_id = None,
        venue_order_id = None,
        user_data = 0,
    ))]
    #[allow(clippy::too_many_arguments)]
    fn adopt_order<'py>(
        &mut self,
        py: Python<'py>,
        instrument_id: &str,
        snapshot: &OrderSnapshot,
        ts: u64,
        cl_ord_id: Option<&str>,
        venue_order_id: Option<&str>,
        user_data: u64,
    ) -> PyResult<Bound<'py, PyDict>> {
        let input = ClientInput::AdoptOrder {
            cl_ord_id: cl_ord_id
                .map(|s| ClOrdId::try_new(s.as_bytes()))
                .transpose()
                .map_err(to_py_err)?,
            venue_order_id: venue_order_id
                .map(|s| VenueOrderId::try_new(s.as_bytes()))
                .transpose()
                .map_err(to_py_err)?,
            instrument_id: InstrumentId::try_new(instrument_id.as_bytes()).map_err(to_py_err)?,
            snapshot: snapshot.inner,
            user_data: UserData(user_data),
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self.inner.apply(input, &mut buf).map_err(to_py_err)?;
        if res.outcome == Outcome::Applied {
            if let Some(k) = res.key {
                self.adopted_keys.insert(k.to_raw());
            }
        }
        pack_client_result(py, res, &buf)
    }

    fn client_timer<'py>(
        &mut self,
        py: Python<'py>,
        order_key: u64,
        deadline_rev: u64,
        now: u64,
    ) -> PyResult<Bound<'py, PyDict>> {
        let input = ClientInput::ClientTimer {
            key: key_from_u64(order_key)?,
            deadline_rev: DeadlineRev::new(deadline_rev),
            now: Timestamp(now),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self.inner.apply(input, &mut buf).map_err(to_py_err)?;
        pack_client_result(py, res, &buf)
    }

    #[pyo3(signature = (req_cl_ord_id, ts, reason = "other"))]
    fn send_failed<'py>(
        &mut self,
        py: Python<'py>,
        req_cl_ord_id: &str,
        ts: u64,
        reason: &str,
    ) -> PyResult<Bound<'py, PyDict>> {
        let input = ClientInput::SendFailed {
            req_cl_ord_id: ClOrdId::try_new(req_cl_ord_id.as_bytes()).map_err(to_py_err)?,
            reason: parse_local_reject_reason(reason)?,
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self.inner.apply(input, &mut buf).map_err(to_py_err)?;
        pack_client_result(py, res, &buf)
    }

    fn send_ambiguous<'py>(
        &mut self,
        py: Python<'py>,
        req_cl_ord_id: &str,
        ts: u64,
    ) -> PyResult<Bound<'py, PyDict>> {
        let input = ClientInput::SendAmbiguous {
            req_cl_ord_id: ClOrdId::try_new(req_cl_ord_id.as_bytes()).map_err(to_py_err)?,
            ts: Timestamp(ts),
        };
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = self.inner.apply(input, &mut buf).map_err(to_py_err)?;
        pack_client_result(py, res, &buf)
    }

    #[pyo3(signature = (order_key, req_cl_ord_id, ts, after_completed_send = false, obs_boundary = None))]
    fn order_not_found<'py>(
        &mut self,
        py: Python<'py>,
        order_key: u64,
        req_cl_ord_id: &str,
        ts: u64,
        after_completed_send: bool,
        obs_boundary: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let input = ClientInput::OrderNotFound {
            target: OrderRef::Key(key_from_u64(order_key)?),
            req_cl_ord_id: ClOrdId::try_new(req_cl_ord_id.as_bytes()).map_err(to_py_err)?,
            after_completed_send,
            obs_boundary: parse_obs_boundary(obs_boundary)?,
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
        if res.outcome == Outcome::Applied {
            self.adopted_keys.remove(&order_key);
        }
        pack_client_result(py, res, &buf)
    }
}

/// Native Python extension module for `ordstate`.
#[pymodule]
fn _ordstate(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    m.add_class::<ClearSentinel>()?;
    m.add("CLEAR", clear_singleton(m.py())?)?;
    m.add_class::<Price>()?;
    m.add_class::<Qty>()?;
    m.add_class::<RegistryConfig>()?;
    m.add_class::<OrderView>()?;
    m.add_class::<PyObsBoundary>()?;
    m.add_class::<OrderSnapshot>()?;
    m.add_class::<VenueOrderSnapshot>()?;
    m.add_class::<VenueRegistry>()?;
    m.add_class::<ClientRegistry>()?;
    Ok(())
}
