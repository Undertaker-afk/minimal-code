//! Byte-stability: every Appendix C template the engine uses still appears verbatim in PLAN.md.

use mc_edit::messages::*;

const PLAN: &str = include_str!("../../../PLAN.md");

#[test]
fn templates_match_appendix_c() {
    let plan = PLAN.replace("\r\n", "\n");
    for t in [
        MISSING_TAG_TEMPLATE,
        UNKNOWN_TAG_TEMPLATE,
        OTHER_FILE_TAG_TEMPLATE,
        STALE_TEMPLATE,
        UNSEEN_TEMPLATE,
        OUT_OF_RANGE_TEMPLATE,
        OVERLAP_TEMPLATE,
        NO_CHANGE_TEMPLATE,
        NO_CHANGE_HARD_TEMPLATE,
        FILE_NOT_FOUND_TEMPLATE,
        PROTECTED_TEMPLATE,
        WRITE_FAILED_TEMPLATE,
        REMAPPED_TEMPLATE,
        ECHO_ABOVE_TEMPLATE,
        PARSE_INTRODUCED_TEMPLATE,
    ] {
        assert!(plan.contains(&format!("`{t}`")), "not in PLAN.md Appendix C: {t}");
    }
    for tail in [STALE_TAIL_TEMPLATE, UNSEEN_TAIL] {
        assert!(plan.contains(&format!("`{tail}`")), "not in PLAN.md Appendix C: {tail}");
    }
}

#[test]
fn renderers_fill_placeholders_exactly() {
    use mc_core::Tag;
    assert_eq!(
        stale("a.rs", &[(120, 134)], Tag(0x7C1E), Tag(0xA001)),
        "Error[stale] a.rs: lines 120-134 changed after #7C1E. Current [a.rs#A001]:"
    );
    assert_eq!(
        stale("a.rs", &[(3, 5), (9, 9)], Tag(1), Tag(2)),
        "Error[stale] a.rs: lines 3-5, 9-9 changed after #0001. Current [a.rs#0002]:"
    );
    assert_eq!(remapped(Tag(0x7C1E), &[3]), "remapped from #7C1E (+3 lines)");
    assert_eq!(remapped(Tag(0x7C1E), &[-2, 1]), "remapped from #7C1E (-2/+1 lines)");
    assert_eq!(echo_above(119, 120, 134), "dropped echoed line 119 above PUT 120.=134");
    assert_eq!(format_ranges(&[(1, 1), (4, 7)]), "1, 4-7");
}
