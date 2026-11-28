//! Glyphs used throughout the terminal UI.
//!
//! Every symbol here is a standard Unicode character from broadly supported
//! fonts, so the UI stays legible without a Nerd Font (no private-use glyphs).
//! Keep these as `&str` so they can be embedded directly in ratatui `Span`s.

/// Mark for the application brand, e.g. in the title bar.
pub(crate) const BRAND: &str = "◆";

/// Leading glyph for a user input prompt.
pub(crate) const PROMPT: &str = "❯";

/// Status glyph for work that is queued but not yet started.
pub(crate) const PENDING: &str = "○";

/// Status glyph for work currently in progress.
pub(crate) const RUNNING: &str = "◐";

/// Status glyph for work that finished successfully.
pub(crate) const SUCCESS: &str = "✓";

/// Status glyph for work that failed.
pub(crate) const ERROR: &str = "✗";
