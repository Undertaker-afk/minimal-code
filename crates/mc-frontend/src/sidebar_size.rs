//! The width of the sidebar and whether it is shown.

pub const DEFAULT_WIDTH: f32 = 255.;
const MIN_WIDTH: f32 = 200.;
const MAX_WIDTH: f32 = 420.;
/// Dragging the edge further left than this hides the sidebar.
const HIDE_BELOW: f32 = 140.;
/// The page next to the sidebar keeps at least this width.
const MIN_PAGE_WIDTH: f32 = 480.;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SidebarSize {
    /// The chosen width. It is kept while the sidebar is hidden.
    width: f32,
    open: bool,
}

impl Default for SidebarSize {
    fn default() -> Self {
        Self {
            width: DEFAULT_WIDTH,
            open: true,
        }
    }
}

impl SidebarSize {
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Hides the sidebar, or shows it again with its last width.
    pub fn toggle(&mut self) {
        self.open = !self.open;
    }

    /// The edge was dragged to `x`, measured from the window's left side.
    pub fn drag_to(&mut self, x: f32, window_width: f32) {
        self.open = x >= HIDE_BELOW;
        if self.open {
            self.width = fit(x, window_width);
        }
    }

    /// The width on screen: 0 while hidden, and never too wide for the window.
    pub fn visible_width(&self, window_width: f32) -> f32 {
        if self.open { fit(self.width, window_width) } else { 0. }
    }
}

fn fit(width: f32, window_width: f32) -> f32 {
    let max = (window_width - MIN_PAGE_WIDTH).clamp(MIN_WIDTH, MAX_WIDTH);
    width.clamp(MIN_WIDTH, max)
}

#[cfg(test)]
mod tests {
    use super::{DEFAULT_WIDTH, SidebarSize};

    #[test]
    fn dragging_resizes_within_limits() {
        let mut size = SidebarSize::default();
        size.drag_to(320., 1500.);
        assert_eq!(size.visible_width(1500.), 320.);
        size.drag_to(900., 1500.);
        assert_eq!(size.visible_width(1500.), 420.);
        size.drag_to(160., 1500.);
        assert_eq!(size.visible_width(1500.), 200.);
    }

    #[test]
    fn dragging_far_left_hides_and_dragging_back_shows() {
        let mut size = SidebarSize::default();
        size.drag_to(300., 1500.);
        size.drag_to(139., 1500.);
        assert!(!size.is_open());
        assert_eq!(size.visible_width(1500.), 0.);
        // The button brings back the width from before.
        size.toggle();
        assert_eq!(size.visible_width(1500.), 300.);
        size.drag_to(10., 1500.);
        size.drag_to(250., 1500.);
        assert_eq!(size.visible_width(1500.), 250.);
    }

    #[test]
    fn a_small_window_limits_the_width_without_forgetting_it() {
        let mut size = SidebarSize::default();
        size.drag_to(400., 1500.);
        assert_eq!(size.visible_width(760.), 280.);
        assert_eq!(size.visible_width(1500.), 400.);
        assert_eq!(SidebarSize::default().visible_width(760.), DEFAULT_WIDTH);
    }
}

#[cfg(test)]
mod logo_tests {
    #[test]
    fn the_logo_fits_into_the_narrowest_sidebar() {
        // Logo and the padding on both sides: 12 from the sidebar header, 8 of our own.
        let needed = crate::sidebar::LOGO_WIDTH + 2. * 20.;
        assert!(needed <= super::MIN_WIDTH, "{needed}");
    }
}
