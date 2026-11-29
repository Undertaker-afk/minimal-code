//! Frosted glass for everything that floats over a page: the content behind it
//! is blurred, then tinted.
//!
//! GPUI has no backdrop blur. The app asks for one with a marked, invisible
//! quad; a renderer that knows the mark blurs the area below it. Only the
//! Windows renderer does so far (vendor/gpui-pre-windows, see vendor/README.md
//! for the contract and what other platforms would need).

use gpui_kit::component::button::ButtonCustomVariant;
use gpui_kit::*;

use crate::theme::{FROST_OPACITY, float_shadow, palette};

/// Whether this platform's renderer blurs behind a pane. The only place that
/// knows which platforms can; without it the pane gets a denser tint instead.
pub const SUPPORTED: bool = cfg!(target_os = "windows");

/// How strongly the backdrop is blurred: the standard deviation, in logical
/// pixels. A blur reaches about three times as far, here about 21 px.
const BLUR: f32 = 7.;
/// Marks the quad as a blur request. Real colors have hues from 0 to 1. Must
/// equal `BACKDROP_BLUR_MARK` in vendor/gpui-pre-windows.
const MARK: f32 = -7_777.0;
/// The border of a floating surface, as set by `border_1`.
pub const EDGE: f32 = 1.;

/// A floating surface of frosted glass with corners of `radius` (`radius::FULL`
/// for pills and circles): blurred backdrop, tint, border and shadow. Add the
/// content as children; it stays sharp on top. Buttons on it should use
/// [`glass_button`], so their own background does not hide the glass.
pub fn surface(radius: f32, cx: &App) -> Div {
    let colors = palette(cx);
    let tint = colors.raised.opacity(FROST_OPACITY);
    let glass = canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            // The canvas fills the inside of the border; the glass also
            // reaches under the border, which is drawn over it.
            let pane = bounds.dilate(px(EDGE));
            let corner = px(radius).min(pane.size.width.min(pane.size.height) / 2.);
            paint_blur(window, pane, corner);
            window.paint_quad(fill(pane, tint).corner_radii(corner));
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full();

    div()
        .relative()
        .rounded(px(radius))
        .border_1()
        .border_color(colors.border)
        .shadow(float_shadow(cx))
        .child(glass)
}

/// A see-through button for a [`surface`], washed a little on hover and press.
pub fn glass_button(cx: &App) -> ButtonCustomVariant {
    let text = palette(cx).text;
    ButtonCustomVariant::new(cx)
        .color(text.opacity(0.))
        .foreground(text)
        .hover(text.opacity(0.07))
        .active(text.opacity(0.12))
}

/// Blurs what lies behind `bounds`, inside corners of `corner_radius`. Paint
/// it before the pane's own fill; whatever is painted afterwards stays sharp.
fn paint_blur(window: &mut Window, bounds: Bounds<Pixels>, corner_radius: Pixels) {
    if SUPPORTED {
        window.paint_quad(request(bounds, corner_radius, window.scale_factor()));
    }
}

/// The marked quad. A plain rectangle with a barely visible fill, so GPUI
/// neither drops nor splits it; the renderer reads the blur from its border color.
fn request(bounds: Bounds<Pixels>, corner_radius: Pixels, scale: f32) -> PaintQuad {
    let mark = Hsla {
        h: MARK,
        s: BLUR * scale,
        l: f32::from(corner_radius) * scale,
        a: 0.,
    };
    fill(bounds, hsla(0., 0., 0., 1. / 1024.)).border_color(mark)
}

#[cfg(test)]
mod tests {
    use super::{MARK, request};
    use gpui_kit::{Bounds, Corners, Edges, point, px, size};

    #[test]
    fn request_reaches_the_renderer_unchanged() {
        let bounds = Bounds::new(point(px(10.), px(20.)), size(px(300.), px(80.)));
        let quad = request(bounds, px(22.), 1.5);
        // GPUI drops transparent quads and splits rounded or bordered ones.
        assert!(!quad.background.is_transparent());
        assert_eq!(quad.corner_radii, Corners::default());
        assert_eq!(quad.border_widths, Edges::default());
        // The blur and the corners arrive in device pixels.
        assert_eq!((quad.border_color.h, quad.border_color.a), (MARK, 0.));
        assert_eq!((quad.border_color.s, quad.border_color.l), (10.5, 33.));
    }

    /// After an update Cargo only warns that the patch is unused, and the panes
    /// would turn see-through without any blur.
    #[test]
    fn the_patched_windows_renderer_is_the_one_in_use() {
        let lock = include_str!("../../../Cargo.lock").replace("\r\n", "\n");
        let packages: Vec<_> = lock
            .split("[[package]]\n")
            .filter(|package| package.starts_with("name = \"gpui-pre-windows\"\n"))
            .collect();
        assert_eq!(packages.len(), 1, "see vendor/README.md");
        // A package taken from the registry names its source; ours does not.
        assert!(!packages[0].contains("source = "), "see vendor/README.md");
    }
}
