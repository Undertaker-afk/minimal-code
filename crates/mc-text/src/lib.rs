//! Line splitting, EOL/BOM handling, `N:`-row rendering, column caps, and compact previews.
//!
//! Display text is LF, without a BOM. [`Eol`] and the BOM flag are kept so a later write can
//! put the file's original framing back. Mixed endings are detected and restored as LF.

mod normalize;
mod preview;
mod render;

pub use normalize::{DecodeError, Eol, Normalized};
pub use preview::{ADDED_RUN_EDGE, ADDED_RUN_LIMIT, PreviewEdit, PreviewOutput, render_preview};
pub use render::{
    Continuation, DEFAULT_MAX_COLS, LineRange, ReadHeader, ReadOpts, ReadOutput, format_header, format_read_row,
    merge_ranges, next_page_selector, render_read,
};
