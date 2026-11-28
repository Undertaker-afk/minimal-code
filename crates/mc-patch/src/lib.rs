//! LinePatch incremental parser, AST and recoveries.
//!
//! The parser is a line-oriented, streaming state machine. It is independent of
//! workspace IO and depends on `mc-core` only for shared ids/types
//! ([`mc_core::Tag`], [`mc_core::PathKey`], [`mc_core::ErrorKind`]).

pub mod ast;
pub mod messages;
mod opline;
mod parser;

pub use ast::{BodyRow, Op, OpHeader, ParseError, PatchEvent, PatchSection, Range, Reg, Span, Warning};
pub use parser::{LinePatchParser, parse_patch};
