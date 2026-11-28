//! LinePatch: streaming parser, AST and lenient recoveries (PLAN.md §7.3, §8.2, §8.6, Appendices A and C).
//!
//! ```text
//! [src/greet.py#A1B2]
//! PUT 3.=3:
//! +    print(f"Hi, {name}")
//! CUT 14.=16
//! ```
//!
//! - [`parse`] turns a complete patch into a [`Patch`] (sections, warnings, errors).
//! - [`Parser`] is the incremental form: `feed(chunk)` / `finish()` yield [`PatchEvent`]s; the stream is identical
//!   for every chunking of the same text. [`PatchBuilder`] folds events into a [`Patch`].
//! - [`JsonInputDecoder`] / [`JsonPatchStream`] decode the JSON wire `{"input": "..."}` as it streams.
//!
//! The parser knows nothing about files: tags, line ranges, overlaps and registers are checked by the engine.

pub mod ast;
mod json;
mod line;
pub mod messages;
mod parser;

pub use ast::{
    Loc, Op, OpHeader, ParseError, ParseErrorKind, Patch, PatchEvent, Reg, Section, Span, Spanned, TagRef, Warning,
    WarningKind,
};
pub use json::{JsonError, JsonInputDecoder, JsonPatchStream};
pub use parser::{Parser, PatchBuilder, parse, parse_events};

/// Parse the JSON wire form `{"input": "<patch>"}` in one shot.
pub fn parse_json(args: &str) -> Result<Patch, JsonError> {
    let mut d = JsonInputDecoder::new();
    let text = d.feed(args)?;
    d.finish()?;
    Ok(parse(&text))
}

/// Strict core grammar for OpenAI custom (freeform) tools, verbatim from PLAN.md Appendix A. It requires the
/// `*** Begin Patch` / `*** End Patch` envelope; the parser accepts a superset.
pub const LARK_GRAMMAR: &str = r##"start: begin_patch section+ end_patch
begin_patch: "*** Begin Patch" LF
end_patch: "*** End Patch" LF?

section: header op+
header: "[" PATH "#" TAG "]" LF
PATH: /[^#\]\r\n]+/
TAG: /[0-9A-F]{4}/

op: put_range | put_gap | cut
put_range: "PUT " LID ".=" LID ":" LF row+
put_gap: "PUT " gap ":" LF row+
gap: "<" LID | ">" LID | ">$"
cut: "CUT " LID ".=" LID LF
row: "+" /[^\r\n]*/ LF
LID: /[1-9][0-9]*/

%import common.LF
"##;
