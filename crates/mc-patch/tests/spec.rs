//! Byte-stability against PLAN.md: the Lark grammar (Appendix A) and the message templates (Appendix C).

use mc_patch::{LARK_GRAMMAR, messages, parse};

const PLAN: &str = include_str!("../../../PLAN.md");

fn plan() -> String {
    PLAN.replace("\r\n", "\n")
}

#[test]
fn lark_grammar_matches_appendix_a() {
    let plan = plan();
    let start = plan.find("```lark\n").expect("lark block in PLAN.md") + "```lark\n".len();
    let end = start + plan[start..].find("```").unwrap();
    assert_eq!(&plan[start..end], LARK_GRAMMAR);
}

#[test]
fn templates_match_appendix_c() {
    let plan = plan();
    for t in [
        messages::PARSE_TEMPLATE,
        messages::PARSE_DIFF_ROWS_TEMPLATE,
        messages::PARSE_READ_ROW_TEMPLATE,
        messages::NORMALISED_TEMPLATE,
        messages::AUTO_PREFIXED_TEMPLATE,
        messages::EMPTY_PUT_TEMPLATE,
    ] {
        assert!(plan.contains(&format!("`{t}`")), "not in PLAN.md Appendix C: {t}");
    }
}

#[test]
fn rendered_messages() {
    assert_eq!(
        messages::parse(7, "PUT x"),
        "Error[parse] line 7: \"PUT x\" — expected PUT N.=M: · PUT <N: · PUT >N: · CUT N.=M · +row."
    );
    // Substituted text is not re-scanned for placeholders.
    assert_eq!(
        messages::normalised("{canonical}", "X"),
        "normalised \"{canonical}\" → \"X\""
    );
}

/// The tool-description examples of Appendix B parse cleanly.
#[test]
fn appendix_b_examples_parse() {
    let full = "[src/greet.py#A1B2]\nPUT 3.=3:\n+    print(f\"Hi, {name}\")\nPUT >9:\n+\n+def bye(name):\n+    print(f\"Bye, {name}\")\nCUT 14.=16\n";
    let p = parse(full);
    assert!(p.is_ok() && p.all_warnings().next().is_none());
    assert_eq!(p.sections[0].ops.len(), 3);
    let compact = "[a.py#A1B2]\nPUT 3.=3:\n+    return x\nCUT 9.=10\n";
    assert!(parse(compact).is_ok());
}
