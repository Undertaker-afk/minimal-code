//! Terminal color tokens for the mc-tui ratatui frontend.
//!
//! These constants define a restrained, readable palette for compact coding-agent
//! output in a terminal. The values are intentionally distinct from the GPUI
//! frontend theme and favor standard terminal legibility.

use ratatui::style::Color;

/// Primary emphasis for active UI chrome, prompts, and key labels.
pub(crate) const ACCENT: Color = Color::Rgb(120, 190, 255);

/// Secondary text and low-emphasis metadata.
pub(crate) const MUTED: Color = Color::Rgb(145, 152, 161);

/// Borders and separators.
pub(crate) const BORDER: Color = Color::Rgb(88, 96, 105);

/// Default foreground text.
pub(crate) const TEXT: Color = Color::Rgb(230, 237, 243);

/// Successful or healthy status.
pub(crate) const SUCCESS: Color = Color::Rgb(126, 231, 135);

/// Warning or in-progress attention state.
pub(crate) const WARNING: Color = Color::Rgb(240, 198, 116);

/// Error or destructive status.
pub(crate) const ERROR: Color = Color::Rgb(255, 123, 114);
