//! Four-case causal watermark comparison engine for [`crate::client::ClientRegistry`].

use core::cmp::Ordering;

use crate::types::ids::ObsBoundary;

/// Outcome of comparing an incoming `obs_boundary` against a stored watermark `W`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WatermarkOrder {
    /// `W == None`, or comparable and newer/equal (`b.epoch == w.epoch && b.seq >= w.seq`).
    ///
    /// All fields apply normally; if `obs_boundary == Some(b)`, advance `W = Some(b)`.
    ApplyFull,
    /// Comparable and provably older (`b.epoch == w.epoch && b.seq < w.seq`).
    ///
    /// Strictly side-effect free: return `Ignored(Stale)` with zero mutation.
    Stale,
    /// Incomparable (`obs_boundary == None` or `b.epoch != w.epoch` against `W == Some(w)`).
    ///
    /// Never `Ignored(Stale)`: apply forward-only directional components without advancing `W`,
    /// and do not write direction-less fields (triggering `needs_reconciliation` + `QueryOrder`
    /// if direction-less fields were carried).
    ForwardOnly,
}

/// Evaluates the normative 4-case Watermark Comparison Rule.
#[inline]
#[must_use]
pub fn compare_watermark(
    stored: Option<ObsBoundary>,
    incoming: Option<ObsBoundary>,
) -> WatermarkOrder {
    match (stored, incoming) {
        (None, _) => WatermarkOrder::ApplyFull,
        (Some(_), None) => WatermarkOrder::ForwardOnly,
        (Some(w), Some(b)) => match b.cmp_in_epoch(w) {
            Some(Ordering::Greater | Ordering::Equal) => WatermarkOrder::ApplyFull,
            Some(Ordering::Less) => WatermarkOrder::Stale,
            None => WatermarkOrder::ForwardOnly,
        },
    }
}

/// Advances `stored` watermark when [`compare_watermark`] returned [`WatermarkOrder::ApplyFull`].
#[inline]
pub fn advance_watermark(stored: &mut Option<ObsBoundary>, incoming: Option<ObsBoundary>) {
    if let Some(b) = incoming {
        match *stored {
            None => *stored = Some(b),
            Some(w) if b.cmp_in_epoch(w) == Some(Ordering::Greater) => *stored = Some(b),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_four_case_watermark_rule() {
        let w10 = ObsBoundary::try_new(1, 10).expect("w10");
        let b10 = ObsBoundary::try_new(1, 10).expect("b10");
        let b12 = ObsBoundary::try_new(1, 12).expect("b12");
        let b08 = ObsBoundary::try_new(1, 8).expect("b08");
        let e2 = ObsBoundary::try_new(2, 1).expect("e2");

        // Case 1: W == None -> ApplyFull
        assert_eq!(compare_watermark(None, None), WatermarkOrder::ApplyFull);
        assert_eq!(
            compare_watermark(None, Some(b10)),
            WatermarkOrder::ApplyFull
        );

        // Case 2: Comparable and >= -> ApplyFull
        assert_eq!(
            compare_watermark(Some(w10), Some(b10)),
            WatermarkOrder::ApplyFull
        );
        assert_eq!(
            compare_watermark(Some(w10), Some(b12)),
            WatermarkOrder::ApplyFull
        );

        // Case 3: Comparable and < -> Stale
        assert_eq!(
            compare_watermark(Some(w10), Some(b08)),
            WatermarkOrder::Stale
        );

        // Case 4: Incomparable (None or different epoch) -> ForwardOnly (never Stale!)
        assert_eq!(
            compare_watermark(Some(w10), None),
            WatermarkOrder::ForwardOnly
        );
        assert_eq!(
            compare_watermark(Some(w10), Some(e2)),
            WatermarkOrder::ForwardOnly
        );
    }
}
