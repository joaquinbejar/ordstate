//! Compile-time and structural sanity check for the type-free FIX 4.4 fixture table.

#[path = "fixtures/fix44_appendix_d.rs"]
mod fix44_appendix_d;

use fix44_appendix_d::{FIX44_APPENDIX_D_SCENARIOS, FixMsgKind};

#[test]
fn test_fix44_appendix_d_table_is_well_formed() {
    assert!(!FIX44_APPENDIX_D_SCENARIOS.is_empty());

    for scenario in FIX44_APPENDIX_D_SCENARIOS {
        assert!(!scenario.name.is_empty());
        assert!(!scenario.steps.is_empty());

        for step in scenario.steps {
            assert!(
                matches!(
                    step.expected_ord_status,
                    b'0' | b'1' | b'2' | b'4' | b'6' | b'8' | b'A' | b'C' | b'E'
                ),
                "unexpected OrdStatus byte in scenario {}",
                scenario.name
            );
            if step.msg == FixMsgKind::ExecutionReport {
                assert!(
                    matches!(
                        step.exec_type,
                        b'0' | b'4' | b'5' | b'8' | b'C' | b'D' | b'F' | b'G' | b'H'
                    ),
                    "unexpected ExecType byte in scenario {}",
                    scenario.name
                );
            } else {
                assert_eq!(step.exec_type, 0);
            }
        }
    }
}
