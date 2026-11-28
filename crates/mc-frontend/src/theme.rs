//! Design tokens: every color, radius, spacing and font the app uses.
//! Components take their values from here, never from loose numbers.

use std::borrow::Cow;

use gpui_kit::component::{Theme, ThemeMode, scroll::ScrollbarMode};
use gpui_kit::*;

/// A neutral gray. The app is strictly black and white.
const fn gray(lightness: f32, alpha: f32) -> Hsla {
    Hsla {
        h: 0.,
        s: 0.,
        l: lightness,
        a: alpha,
    }
}

pub mod color {
    use super::gray;
    use gpui_kit::Hsla;

    /// The page: the panel the work happens in.
    pub const BACKGROUND: Hsla = gray(0.062, 1.);
    /// The frame around the page: sidebar and title bar. Darker, so it recedes.
    pub const SURFACE: Hsla = gray(0.035, 1.);
    pub const NONE: Hsla = gray(0., 0.);
    /// The user's messages, code blocks, the input field.
    pub const RAISED: Hsla = gray(0.11, 1.);
    /// Hovered and selected rows.
    pub const HOVER: Hsla = gray(0.15, 1.);
    pub const TEXT: Hsla = gray(0.96, 1.);
    /// Secondary text and placeholders, about 8:1 on the background.
    pub const TEXT_MUTED: Hsla = gray(0.64, 1.);
    pub const BORDER: Hsla = gray(1., 0.08);
    /// Edges that must be found: about 3:1 on the background.
    pub const BORDER_STRONG: Hsla = gray(1., 0.30);
    pub const SHADOW: Hsla = gray(0., 1.);
    /// Selected text, clearly lighter than every surface.
    pub const SELECTION: Hsla = gray(1., 0.25);
    pub const DIFF_ADDED: Hsla = gpui_kit::hsla(0.40, 0.49, 0.69, 1.);
    pub const DIFF_REMOVED: Hsla = gpui_kit::hsla(0.01, 0.63, 0.73, 1.);
    pub const DIFF_ADDED_ROW: Hsla = gpui_kit::hsla(0.40, 0.40, 0.15, 1.);
    pub const DIFF_REMOVED_ROW: Hsla = gpui_kit::hsla(0.01, 0.43, 0.17, 1.);
}

pub mod radius {
    /// Buttons, rows, small controls.
    pub const SM: f32 = 6.;
    /// Messages, code blocks, dialogs.
    pub const MD: f32 = 10.;
    /// The input field.
    pub const LG: f32 = 22.;
    pub const FULL: f32 = 999.;
}

/// Spacing on a 4 px grid.
pub mod space {
    pub const S1: f32 = 4.;
    pub const S2: f32 = 8.;
    pub const S3: f32 = 12.;
    pub const S4: f32 = 16.;
    pub const S6: f32 = 24.;
    pub const S8: f32 = 32.;
}

/// Sizes of things you click.
pub mod control {
    /// A row in the sidebar.
    pub const ROW: f32 = 40.;
    pub const ICON: f32 = 18.;
    /// The round button that jumps to the newest message.
    pub const ROUND: f32 = 40.;
    /// Attach, voice and send in the input field: all the same circle.
    pub const ROUND_SMALL: f32 = 36.;
}

pub mod text {
    pub const XS: f32 = 12.;
    pub const SM: f32 = 13.;
    pub const BASE: f32 = 14.;
    /// The start page headline grows with the page, within these sizes.
    pub const HEADLINE: (f32, f32) = (36., 68.);
}

/// The interface font, built in. License: assets/fonts/OFL.txt.
/// "DM Sans 14pt" is the name the font file registers itself under.
const FONT_FAMILY: &str = "DM Sans 14pt";
const FONT_DATA: &[u8] = include_bytes!("../assets/fonts/DMSans.ttf");
/// The font for code. License: assets/fonts/OFL-JetBrainsMono.txt.
pub const CODE_FONT_FAMILY: &str = "JetBrains Mono";
const CODE_FONT_DATA: &[u8] = include_bytes!("../assets/fonts/JetBrainsMono.ttf");

/// How see-through the input field is over the start page's dots.
pub const FROST_OPACITY: f32 = 0.80;

/// Tool arguments and output scroll within this height in the transcript.
pub const TOOL_OUTPUT_HEIGHT: f32 = 240.;

pub const CHAT_DIALOG_WIDTH: f32 = 400.;

/// The diff dialog fits within the minimum window, including its title/close row.
pub const DIFF_DIALOG_MAX_WIDTH: f32 = 1100.;
pub const DIFF_DIALOG_HEIGHT: f32 = 0.60;

/// The shadow of floating panes: one wide and soft, one close and darker.
pub fn float_shadow() -> Vec<BoxShadow> {
    vec![shadow(18., 48., 0.65), shadow(4., 14., 0.45)]
}

/// A soft drop shadow.
pub fn shadow(y: f32, blur: f32, opacity: f32) -> BoxShadow {
    BoxShadow {
        color: color::SHADOW.opacity(opacity),
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(0.),
        inset: false,
    }
}

/// Loads the fonts and maps the tokens onto the components' theme, so
/// buttons, menus and dialogs from GPUI Kit look like the rest of the app.
pub fn install(cx: &mut App) {
    cx.text_system()
        .add_fonts(vec![Cow::Borrowed(FONT_DATA), Cow::Borrowed(CODE_FONT_DATA)])
        .expect("failed to load the built-in fonts");

    // Dark mode only: the system setting is not followed.
    Theme::change(ThemeMode::Dark, None, cx);
    Theme::set_scrollbar_mode(ScrollbarMode::Scrolling, cx);
    let theme = Theme::global_mut(cx);
    theme.font_family = FONT_FAMILY.into();
    theme.mono_font_family = CODE_FONT_FAMILY.into();
    theme.mono_font_size = px(text::SM);
    theme.font_size = px(text::BASE);
    theme.radius = px(radius::SM);
    theme.radius_lg = px(radius::MD);

    theme.background = color::BACKGROUND;
    theme.foreground = color::TEXT;
    theme.muted = color::RAISED;
    theme.muted_foreground = color::TEXT_MUTED;
    theme.secondary = color::RAISED;
    theme.accent = color::HOVER;
    theme.border = color::BORDER;
    theme.input = color::BORDER_STRONG;
    theme.ring = color::BORDER_STRONG;
    theme.selection = color::SELECTION;
    theme.success = color::TEXT;
    theme.danger = color::HOVER;
    theme.danger_active = color::RAISED;
    theme.danger_foreground = color::TEXT;
    theme.popover = color::BACKGROUND;
    theme.list_active = color::HOVER;
    theme.sidebar = color::SURFACE;
    // Rows at rest are dim; hovered and open ones light up.
    theme.sidebar_foreground = color::TEXT_MUTED;
    theme.sidebar_border = color::NONE;
    theme.sidebar_accent = color::HOVER;
    theme.sidebar_accent_foreground = color::TEXT;
    theme.title_bar = color::SURFACE;
    theme.title_bar_border = color::NONE;
}
