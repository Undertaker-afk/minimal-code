//! Design tokens: every color, radius, spacing and font the app uses.
//! Components take their values from here, never from loose numbers.

use std::borrow::Cow;

use gpui_kit::component::{Theme, ThemeMode, highlighter::HighlightTheme, scroll::ScrollbarMode};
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

pub struct Palette {
    /// The page: the panel the work happens in.
    pub background: Hsla,
    /// The frame around the page: sidebar and title bar. Darker, so it recedes.
    pub surface: Hsla,
    /// The user's messages, code blocks, the input field.
    pub raised: Hsla,
    /// Hovered and selected rows.
    pub hover: Hsla,
    pub text: Hsla,
    pub text_muted: Hsla,
    /// Links are the one blue in the otherwise neutral themes.
    link: Hsla,
    link_hover: Hsla,
    pub border: Hsla,
    pub border_strong: Hsla,
    shadow: Hsla,
    selection: Hsla,
    overlay: Hsla,
    pub diff_added: Hsla,
    pub diff_removed: Hsla,
    pub diff_added_row: Hsla,
    pub diff_removed_row: Hsla,
}

const DARK: Palette = Palette {
    background: gray(0.062, 1.),
    surface: gray(0.035, 1.),
    raised: gray(0.11, 1.),
    hover: gray(0.15, 1.),
    // Softer than white, so long reading does not glare.
    text: gray(0.87, 1.),
    text_muted: gray(0.68, 1.),
    link: tone(0.5920, 0.9390, 0.6784),
    link_hover: tone(0.5887, 0.9636, 0.7843),
    border: gray(1., 0.08),
    border_strong: gray(1., 0.35),
    shadow: gray(0., 1.),
    selection: gray(1., 0.19),
    overlay: gray(0., 0.65),
    diff_added: hsla(0.40, 0.49, 0.69, 1.),
    diff_removed: hsla(0.01, 0.63, 0.73, 1.),
    diff_added_row: hsla(0.40, 0.40, 0.15, 1.),
    diff_removed_row: hsla(0.01, 0.43, 0.17, 1.),
};

const LIGHT: Palette = Palette {
    background: gray(0.985, 1.),
    surface: gray(0.92, 1.),
    raised: gray(0.95, 1.),
    hover: gray(0.88, 1.),
    text: gray(0.085, 1.),
    text_muted: gray(0.34, 1.),
    link: tone(0.6230, 0.7633, 0.4804),
    link_hover: tone(0.6276, 0.7073, 0.4020),
    border: gray(0., 0.12),
    border_strong: gray(0., 0.43),
    shadow: gray(0., 0.12),
    selection: gray(0., 0.16),
    overlay: gray(0., 0.42),
    diff_added: hsla(0.40, 0.70, 0.23, 1.),
    diff_removed: hsla(0.01, 0.67, 0.38, 1.),
    diff_added_row: hsla(0.40, 0.40, 0.90, 1.),
    diff_removed_row: hsla(0.01, 0.62, 0.92, 1.),
};

const CLEAR: Hsla = gray(0., 0.);

const fn tone(h: f32, s: f32, l: f32) -> Hsla {
    Hsla { h, s, l, a: 1. }
}

/// The values of the AI Slop theme, the look of a typical AI-made website.
pub mod ai {
    use super::{Hsla, gray, tone};

    pub const WHITE: Hsla = gray(1., 1.);
    /// #6D28D9 and #1D4ED8, the two ends of the accent gradient.
    pub const VIOLET: Hsla = tone(0.7316, 0.6996, 0.5039);
    pub const BLUE: Hsla = tone(0.6230, 0.7633, 0.4804);
    /// #C084FC and #60A5FA, for gradient text, edges and the caret.
    pub const LIGHT_VIOLET: Hsla = tone(0.7500, 0.9524, 0.7529);
    pub const LIGHT_BLUE: Hsla = tone(0.5920, 0.9390, 0.6784);

    pub const CONTROL_RADIUS: f32 = 20.;
    pub const CARD_RADIUS: f32 = 24.;
    pub const GLASS_OPACITY: f32 = 0.05;
    pub const EDGE_OPACITY: f32 = 0.14;
    pub const GLOW_HEIGHT: f32 = 40.;
    pub const GLOW_BLUR: f32 = 150.;
    pub const GLOW_SPREAD: f32 = 40.;
}

const SLOP: Palette = Palette {
    // #0B0A1A, almost black dark blue.
    background: tone(0.6771, 0.4444, 0.0706),
    surface: tone(0.6754, 0.5758, 0.0580),
    raised: tone(0.6800, 0.3731, 0.1314),
    hover: tone(0.6798, 0.3800, 0.1961),
    // #CBD5E1 for body text; headings are white.
    text: tone(0.5909, 0.2683, 0.8392),
    text_muted: tone(0.6094, 0.2162, 0.7098),
    link: tone(0.5920, 0.9390, 0.6784),
    link_hover: tone(0.5887, 0.9636, 0.7843),
    border: gray(1., 0.12),
    border_strong: Hsla {
        h: 0.7500,
        s: 0.9524,
        l: 0.7529,
        a: 0.55,
    },
    shadow: tone(0.7316, 0.6996, 0.12),
    selection: Hsla {
        h: 0.7316,
        s: 0.6996,
        l: 0.5039,
        a: 0.35,
    },
    overlay: Hsla {
        h: 0.6771,
        s: 0.4444,
        l: 0.03,
        a: 0.72,
    },
    diff_added: DARK.diff_added,
    diff_removed: DARK.diff_removed,
    diff_added_row: DARK.diff_added_row,
    diff_removed_row: DARK.diff_removed_row,
};

/// The themes a person can choose. AI Slop builds on the dark mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Dark,
    Light,
    AiSlop,
}

impl Look {
    pub const ALL: [Self; 3] = [Self::Dark, Self::Light, Self::AiSlop];

    pub fn label(self) -> &'static str {
        match self {
            Self::Dark => "Dark",
            Self::Light => "Light",
            Self::AiSlop => "AI Slop",
        }
    }

    /// The next one in the order Ctrl+K steps through.
    pub fn next(self) -> Self {
        match self {
            Self::Dark => Self::Light,
            Self::Light => Self::AiSlop,
            Self::AiSlop => Self::Dark,
        }
    }

    fn mode(self) -> ThemeMode {
        match self {
            Self::Light => ThemeMode::Light,
            Self::Dark | Self::AiSlop => ThemeMode::Dark,
        }
    }
}

struct ChosenLook(Look);

impl Global for ChosenLook {}

pub fn look(cx: &App) -> Look {
    cx.try_global::<ChosenLook>().map_or(Look::Dark, |chosen| chosen.0)
}

pub fn is_slop(cx: &App) -> bool {
    look(cx) == Look::AiSlop
}

impl Palette {
    fn for_mode(mode: ThemeMode) -> &'static Self {
        match mode {
            ThemeMode::Dark => &DARK,
            ThemeMode::Light => &LIGHT,
        }
    }
}

pub fn palette(cx: &App) -> &'static Palette {
    if is_slop(cx) {
        &SLOP
    } else {
        Palette::for_mode(Theme::global(cx).mode)
    }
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
    /// Attach and send in the input field: the same circle.
    pub const ROUND_SMALL: f32 = 36.;
}

pub mod text {
    pub const XS: f32 = 12.;
    pub const SM: f32 = 13.;
    pub const BASE: f32 = 14.;
    /// What you type into the message field.
    pub const INPUT: f32 = 16.;
    pub const SECTION: f32 = 18.;
    /// The start page headline grows with the page, within these sizes.
    pub const HEADLINE: (f32, f32) = (36., 68.);
}

/// The interface font, built in. License: assets/fonts/OFL.txt.
/// "DM Sans 14pt" is the name the font file registers itself under.
const FONT_FAMILY: &str = "DM Sans 14pt";
const FONT_DATA: &[u8] = include_bytes!("../assets/fonts/DMSans.ttf");
/// The AI Slop theme's font. License: assets/fonts/OFL-Inter.txt.
const SLOP_FONT_FAMILY: &str = "Inter";
const SLOP_FONT_DATA: &[u8] = include_bytes!("../assets/fonts/Inter.ttf");
/// The font for code. License: assets/fonts/OFL-JetBrainsMono.txt.
pub const CODE_FONT_FAMILY: &str = "JetBrains Mono";
const CODE_FONT_DATA: &[u8] = include_bytes!("../assets/fonts/JetBrainsMono.ttf");

/// How opaque the input field's tint is, on the start page and in a chat. Over
/// a blurred backdrop it can be lighter; without a blur it must hide what is behind.
pub const FROST_OPACITY: f32 = if crate::backdrop::SUPPORTED { 0.7 } else { 0.94 };

/// The tint of the drawer under the start page's input field, over its glass.
pub const DRAWER_TINT_OPACITY: f32 = 0.6;
/// A project name beside a chat title, in the title bar and the Ctrl+K menu.
pub const PROJECT_LABEL_MAX_WIDTH: f32 = 200.;

/// The Ctrl+K list grows to this height, but never past this share of the window.
pub const PALETTE_LIST_HEIGHT: (f32, f32) = (440., 0.6);

/// Tool arguments and output scroll within this height in the transcript.
pub const TOOL_OUTPUT_HEIGHT: f32 = 240.;
/// Long own messages show this many lines until "Show more".
pub const MESSAGE_PREVIEW_LINES: usize = 6;
/// How long a copy button shows its check mark.
pub const COPIED_MS: u64 = 1_500;

pub const CHAT_DIALOG_WIDTH: f32 = 400.;
pub const SETTINGS_MAX_WIDTH: f32 = 1120.;
pub const SETTINGS_MAX_HEIGHT: f32 = 780.;
pub const SETTINGS_NAV_WIDTH: f32 = 192.;
pub const SETTINGS_CONTENT_WIDTH: f32 = 760.;
pub const SETTINGS_FIELD_WIDTH: f32 = 252.;
pub const SETTINGS_STACK_BELOW: f32 = 560.;

/// The changes panel sits beside the chat only while both keep these widths;
/// otherwise it takes the whole page.
pub const CHANGES_CHAT_MIN_WIDTH: f32 = 320.;
pub const CHANGES_PANEL_MIN_WIDTH: f32 = 340.;
/// The fill behind changed words, over the tinted line.
pub const DIFF_WORD_OPACITY: f32 = 0.22;
/// A longer file name in a file chip is cut.
pub const FILE_CHIP_NAME_WIDTH: f32 = 200.;
/// The review panel's file chips scroll beyond two rows, padding included.
pub const FILE_ROW_MAX_HEIGHT: f32 = 2. * control::ROW + space::S1 + 2. * space::S2;

/// The shadow of floating panes: one wide and soft, one close and darker.
pub fn float_shadow(cx: &App) -> Vec<BoxShadow> {
    let shadow = palette(cx).shadow;
    let layer = |y, blur, opacity| BoxShadow {
        color: shadow.opacity(opacity),
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(0.),
        inset: false,
    };
    vec![layer(18., 48., 0.65), layer(4., 14., 0.45)]
}

pub fn install(look: Look, cx: &mut App) {
    cx.text_system()
        .add_fonts(vec![
            Cow::Borrowed(FONT_DATA),
            Cow::Borrowed(CODE_FONT_DATA),
            Cow::Borrowed(SLOP_FONT_DATA),
        ])
        .expect("failed to load the built-in fonts");

    set_look(look, cx);
}

pub fn set_look(look: Look, cx: &mut App) {
    // First, so the palette below is the new one.
    cx.set_global(ChosenLook(look));
    let mode = look.mode();
    Theme::change(mode, None, cx);
    // Update reconciles component tokens, syncs Base and TextView defaults,
    // and refreshes all windows after the registered theme has been loaded.
    let colors = palette(cx);
    Theme::update(cx, |theme| {
        apply_tokens(theme, colors);
        if look == Look::AiSlop {
            apply_slop_tokens(theme);
        }
        // Stays visible, so it is always clear that there is more to read. It
        // only shows where the content is longer than its area.
        theme.scrollbar_mode = ScrollbarMode::Always;
        // Code keeps the library's colored syntax theme of the selected mode.
        theme.highlight_theme = match mode {
            ThemeMode::Dark => HighlightTheme::default_dark(),
            ThemeMode::Light => HighlightTheme::default_light(),
        };
    });
}

/// What AI Slop changes on top of the shared tokens: Inter, pill buttons and
/// a violet accent.
fn apply_slop_tokens(theme: &mut Theme) {
    theme.font_family = SLOP_FONT_FAMILY.into();
    // Rounds buttons into pills, while code blocks stay rectangles.
    theme.radius = px(ai::CONTROL_RADIUS);
    theme.radius_lg = px(ai::CARD_RADIUS);
    theme.caret = ai::LIGHT_VIOLET;
    theme.ring = ai::LIGHT_VIOLET;
    theme.primary = ai::VIOLET;
    theme.primary_active = ai::VIOLET;
    theme.button_primary = ai::VIOLET;
    theme.button_primary_active = ai::VIOLET;
    theme.primary_hover = ai::BLUE;
    theme.button_primary_hover = ai::BLUE;
    theme.primary_foreground = ai::WHITE;
    theme.button_primary_foreground = ai::WHITE;
    // Secondary buttons are outlines only.
    theme.button = CLEAR;
}

fn apply_tokens(theme: &mut Theme, colors: &Palette) {
    theme.font_family = FONT_FAMILY.into();
    theme.mono_font_family = CODE_FONT_FAMILY.into();
    theme.mono_font_size = px(text::SM);
    theme.font_size = px(text::BASE);
    theme.radius = px(radius::SM);
    theme.radius_lg = px(radius::MD);

    theme.background = colors.background;
    theme.foreground = colors.text;
    theme.muted = colors.raised;
    theme.muted_foreground = colors.text_muted;
    theme.accent = colors.hover;
    theme.accent_foreground = colors.text;
    theme.border = colors.border;
    theme.input = colors.border_strong;
    theme.ring = colors.border_strong;
    theme.caret = colors.text;
    theme.selection = colors.selection;
    theme.overlay = colors.overlay;
    theme.window_border = colors.border;
    theme.drag_border = colors.border_strong;

    theme.primary = colors.text;
    theme.primary_active = colors.text;
    theme.primary_hover = colors.text_muted;
    theme.primary_foreground = colors.background;
    theme.secondary = colors.raised;
    theme.secondary_active = colors.hover;
    theme.secondary_hover = colors.hover;
    theme.secondary_foreground = colors.text;
    theme.button = colors.background;
    theme.button_active = colors.hover;
    theme.button_hover = colors.raised;
    theme.button_foreground = colors.text;
    theme.button_primary = theme.primary;
    theme.button_primary_active = theme.primary_active;
    theme.button_primary_hover = theme.primary_hover;
    theme.button_primary_foreground = theme.primary_foreground;
    theme.button_secondary = theme.secondary;
    theme.button_secondary_active = theme.secondary_active;
    theme.button_secondary_hover = theme.secondary_hover;
    theme.button_secondary_foreground = theme.secondary_foreground;

    theme.popover = colors.background;
    theme.popover_foreground = colors.text;
    theme.colors.list = colors.background;
    theme.list_active = colors.hover;
    theme.list_active_border = colors.border_strong;
    theme.list_hover = colors.raised;
    theme.list_highlight_foreground = colors.text;
    theme.sidebar = colors.surface;
    theme.sidebar_foreground = colors.text_muted;
    theme.sidebar_border = CLEAR;
    theme.sidebar_accent = colors.hover;
    theme.sidebar_accent_foreground = colors.text;
    theme.title_bar = colors.surface;
    theme.title_bar_border = CLEAR;
    // Neutral everywhere; the diff view sets its own green and red.
    theme.success = colors.text;
    theme.danger = colors.hover;
    theme.danger_active = colors.raised;
    theme.danger_foreground = colors.text;
    theme.scrollbar = CLEAR;
    theme.scrollbar_thumb = colors.border_strong;
    theme.scrollbar_thumb_hover = colors.text_muted;

    theme.link = colors.link;
    theme.link_active = colors.link_hover;
    theme.link_hover = colors.link_hover;
    theme.table = colors.background;
    theme.table_even = colors.raised;
    theme.table_head = colors.raised;
    theme.table_head_foreground = colors.text;
    theme.table_hover = colors.hover;
    theme.table_row_border = colors.border;
}

#[cfg(test)]
mod tests {
    use super::{Hsla, Look, Palette, Rgba, SLOP, ThemeMode, ai, gray};

    fn palettes() -> [(&'static str, &'static Palette); 3] {
        [
            ("dark", Palette::for_mode(ThemeMode::Dark)),
            ("light", Palette::for_mode(ThemeMode::Light)),
            ("ai slop", &SLOP),
        ]
    }

    #[test]
    fn ctrl_k_steps_through_every_theme_and_white_reads_on_the_slop_gradient() {
        assert_eq!(Look::ALL.map(Look::next), [Look::Light, Look::AiSlop, Look::Dark]);
        for end in [ai::VIOLET, ai::BLUE] {
            assert!(contrast(ai::WHITE, end) >= 4.5, "{}", contrast(ai::WHITE, end));
        }
        for heading in [ai::LIGHT_VIOLET, ai::LIGHT_BLUE] {
            assert!(contrast(heading, SLOP.background) >= 4.5);
        }
    }

    fn contrast(foreground: Hsla, background: Hsla) -> f32 {
        let luminance = |color: Hsla, under: Hsla| {
            let rgba = Rgba::from(color);
            let base = Rgba::from(under);
            let linear = |channel: f32, base: f32| {
                let channel = channel * rgba.a + base * (1. - rgba.a);
                if channel <= 0.04045 {
                    channel / 12.92
                } else {
                    ((channel + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * linear(rgba.r, base.r) + 0.7152 * linear(rgba.g, base.g) + 0.0722 * linear(rgba.b, base.b)
        };
        let foreground = luminance(foreground, background);
        let background = luminance(background, background);
        (foreground.max(background) + 0.05) / (foreground.min(background) + 0.05)
    }

    #[test]
    fn field_edges_can_be_found_in_both_palettes() {
        for (name, p) in palettes() {
            for under in [p.background, p.raised] {
                let ratio = contrast(p.border_strong, under);
                assert!(ratio >= 2.5, "{name}: edge on {under:?} has contrast {ratio:.2}:1");
            }
        }
    }

    #[test]
    fn text_meets_aa_contrast_in_both_palettes() {
        for (name, p) in palettes() {
            let selection = gray(p.selection.l * p.selection.a + p.raised.l * (1. - p.selection.a), 1.);
            for (fg, bg) in [
                (p.text, p.background),
                (p.link, p.background),
                (p.link, p.raised),
                (p.link_hover, p.background),
                (p.text, selection),
                (p.text_muted, p.surface),
                (p.text_muted, p.raised),
                (p.text_muted, p.hover),
                (p.background, p.text_muted),
                (p.diff_added, p.background),
                (p.diff_removed, p.background),
                (p.diff_added, p.diff_added_row),
                (p.diff_removed, p.diff_removed_row),
                (p.text, p.diff_added_row),
                (p.text, p.diff_removed_row),
            ] {
                let ratio = contrast(fg, bg);
                assert!(ratio >= 4.5, "{name}: {fg:?} on {bg:?} has contrast {ratio:.2}:1");
            }
        }
    }
}
