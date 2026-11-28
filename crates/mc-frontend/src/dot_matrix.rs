//! Dot-matrix drawing: the animated background and the logo.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::*;

fn paint_dot(window: &mut Window, x: Pixels, y: Pixels, diameter: Pixels, color: Hsla) {
    let bounds = Bounds::new(point(x, y), size(diameter, diameter));
    window.paint_quad(fill(bounds, color).corner_radii(diameter / 2.));
}

/// Distance between two dots of the background.
const CELL: f32 = 18.;
/// How far apart two neighbouring dots are in the noise. Lower means larger blobs.
const FREQUENCY: f32 = 0.085;
/// How fast the pattern changes, in noise units per second.
const SPEED: f32 = 0.22;
/// The time between two frames: 20 per second.
const FRAME: Duration = Duration::from_millis(50);
/// How strongly the dots are blurred behind frosted glass.
const FROST_BLUR: f32 = 7.;
/// Blurred dots stay this far inside the glass, away from its rounded corners.
const FROST_INSET: f32 = 10.;

/// One picture of the animation.
#[derive(Clone, Copy, Default)]
pub struct Frame {
    bounds: Bounds<Pixels>,
    depth: f32,
}

/// One dot of the background: its square and how strong it is.
fn dot_at(frame: Frame, column: usize, row: usize) -> (Bounds<Pixels>, f32) {
    let level = density(column as f32, row as f32, frame.depth);
    let diameter = 1.2 + 2.8 * level;
    let x = column as f32 * CELL + (CELL - diameter) / 2.;
    let y = row as f32 * CELL + (CELL - diameter) / 2.;
    let origin = frame.bounds.origin + point(px(x), px(y));
    (Bounds::new(origin, size(px(diameter), px(diameter))), level)
}

fn grid(frame: Frame) -> impl Iterator<Item = (Bounds<Pixels>, f32)> {
    let columns = (f32::from(frame.bounds.size.width) / CELL) as usize + 1;
    let rows = (f32::from(frame.bounds.size.height) / CELL) as usize + 1;
    (0..rows).flat_map(move |row| (0..columns).map(move |column| dot_at(frame, column, row)))
}

/// Draws the background dots that lie behind a pane of frosted glass, blurred.
/// Call it after the pane's own fill. GPUI cannot blur what lies behind an
/// element, but its shadows are true blurred shapes.
pub fn paint_frost(window: &mut Window, pane: Bounds<Pixels>, frame: Frame) {
    let inside = pane.dilate(px(-FROST_INSET));
    for (dot, level) in grid(frame) {
        if !inside.contains(&dot.center()) {
            continue;
        }
        let blurred = BoxShadow {
            color: hsla(0., 0., 1., 0.05 + 0.28 * level * level),
            offset: point(px(0.), px(0.)),
            blur_radius: px(FROST_BLUR),
            spread_radius: px(1.),
            inset: false,
        };
        window.paint_drop_shadows(dot, Corners::all(dot.size.width / 2.), &[blurred]);
    }
}

/// The animated background of the start page: flowing Perlin noise sets the size
/// and brightness of every dot. Own implementation, modelled on the description
/// of https://www.originkit.dev/components/dotmatrix (no code taken from there).
///
/// It only animates while it is shown and the window is active, because a frame
/// is only requested from `render`.
pub struct DotField {
    started: Instant,
    next_frame: Option<Task<()>>,
    /// Where the dots are and how far the pattern has moved, for [`paint_frost`].
    /// Written during layout, so it is current when anything gets painted.
    pub frame: Rc<Cell<Frame>>,
}

impl DotField {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        // Start again when the window comes back to the front.
        cx.observe_window_activation(window, |_, _, cx| cx.notify()).detach();
        Self {
            started: Instant::now(),
            next_frame: None,
            frame: Rc::default(),
        }
    }
}

impl Render for DotField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if window.is_window_active() && self.next_frame.is_none() {
            self.next_frame = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(FRAME).await;
                // Fails only when the view is gone, then there is nothing to draw.
                let _ = this.update(cx, |this, cx| {
                    this.next_frame = None;
                    cx.notify();
                });
            }));
        }

        let depth = self.started.elapsed().as_secs_f32() * SPEED;
        let shared = self.frame.clone();
        canvas(
            move |bounds, _, _| {
                let frame = Frame { bounds, depth };
                shared.set(frame);
                frame
            },
            |_, frame, window, _| {
                for (dot, level) in grid(frame) {
                    // White at low opacity: strictly black and white.
                    paint_dot(
                        window,
                        dot.origin.x,
                        dot.origin.y,
                        dot.size.width,
                        hsla(0., 0., 1., 0.07 + 0.30 * level),
                    );
                }
            },
        )
        .size_full()
    }
}

/// How strong the dot at this grid position is, from 0 to 1.
fn density(column: f32, row: f32, depth: f32) -> f32 {
    let value = noise(column * FREQUENCY, row * FREQUENCY, depth);
    // Perlin noise stays mostly near 0, so it is stretched first. Squaring then
    // keeps most dots small and lets the crests stand out.
    (value * 0.8 + 0.5).clamp(0., 1.).powi(2)
}

/// Three-dimensional Perlin noise, roughly between -1 and 1.
fn noise(x: f32, y: f32, z: f32) -> f32 {
    let cell = [x.floor(), y.floor(), z.floor()];
    let [fx, fy, fz] = [x - cell[0], y - cell[1], z - cell[2]];
    let [cx, cy, cz] = cell.map(|value| value as i32);

    // How much the corner (dx, dy, dz) pushes the point.
    let corner = |dx: i32, dy: i32, dz: i32| {
        gradient(
            hash(cx + dx, cy + dy, cz + dz),
            fx - dx as f32,
            fy - dy as f32,
            fz - dz as f32,
        )
    };
    let fade = |t: f32| t * t * t * (t * (t * 6. - 15.) + 10.);
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let [u, v, w] = [fade(fx), fade(fy), fade(fz)];

    let face = |dz: i32| {
        mix(
            mix(corner(0, 0, dz), corner(1, 0, dz), u),
            mix(corner(0, 1, dz), corner(1, 1, dz), u),
            v,
        )
    };
    mix(face(0), face(1), w)
}

/// A repeatable pseudo-random number for one grid corner.
fn hash(x: i32, y: i32, z: i32) -> u32 {
    let mut h = (x as u32).wrapping_mul(0x8DA6_B343)
        ^ (y as u32).wrapping_mul(0xD816_3841)
        ^ (z as u32).wrapping_mul(0xCB1A_B31F);
    h = (h ^ (h >> 13)).wrapping_mul(0x5BD1_E995);
    h ^ (h >> 15)
}

/// The dot product with one of Perlin's twelve edge directions.
fn gradient(hash: u32, x: f32, y: f32, z: f32) -> f32 {
    let h = hash & 15;
    let u = if h < 8 { x } else { y };
    let v = match h {
        0..=3 => y,
        12 | 14 => x,
        _ => z,
    };
    (if h & 1 == 0 { u } else { -u }) + (if h & 2 == 0 { v } else { -v })
}

/// The logo letters, taken from the project's logo generator
/// (`minimal-code/assets/logo.py`): 8 rows, the last one is for the cursor.
/// `#` is a lit dot. Only the characters of the logo are defined.
fn logo_glyph(c: char) -> Option<[&'static str; 8]> {
    Some(match c {
        'm' => [".....", ".....", "####.", "#.#.#", "#.#.#", "#.#.#", "#.#.#", "....."],
        'i' => [".#.", "...", "##.", ".#.", ".#.", ".#.", "###", "..."],
        'n' => [".....", ".....", "####.", "#...#", "#...#", "#...#", "#...#", "....."],
        'a' => [".....", ".....", ".###.", "....#", ".####", "#...#", ".####", "....."],
        'l' => ["##.", ".#.", ".#.", ".#.", ".#.", ".#.", "###", "..."],
        'c' => [".....", ".....", ".####", "#....", "#....", "#....", ".####", "....."],
        'o' => [".....", ".....", ".###.", "#...#", "#...#", "#...#", ".###.", "....."],
        'd' => ["....#", "....#", ".####", "#...#", "#...#", "#...#", ".####", "....."],
        'e' => [".....", ".....", ".###.", "#...#", "#####", "#....", ".####", "....."],
        '_' => ["....", "....", "....", "....", "....", "....", "....", "####"],
        ' ' => ["..", "..", "..", "..", "..", "..", "..", ".."],
        _ => return None,
    })
}

/// The lit dots of the logo text as (column, row), and its width in columns.
/// Letters have different widths, with one empty column between them.
fn logo_dots(content: &str) -> (Vec<(usize, usize)>, usize) {
    let mut dots = Vec::new();
    let mut left = 0;
    for rows in content.chars().filter_map(logo_glyph) {
        for (row, line) in rows.iter().enumerate() {
            for (column, cell) in line.bytes().enumerate() {
                if cell == b'#' {
                    dots.push((left + column, row));
                }
            }
        }
        left += rows[0].len() + 1;
    }
    (dots, left.saturating_sub(1))
}

/// The logo as dots, `width` wide. Without unlit dots, so nothing is behind it.
pub fn logo(content: &'static str, width: f32, color: Hsla) -> impl IntoElement {
    let (dots, columns) = logo_dots(content);
    let pitch = width / columns.max(1) as f32;
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            for &(column, row) in &dots {
                let x = bounds.origin.x + px(column as f32 * pitch);
                let y = bounds.origin.y + px(row as f32 * pitch);
                paint_dot(window, x, y, px(pitch * 0.85), color);
            }
        },
    )
    .w(px(width))
    .h(px(8. * pitch))
}

#[cfg(test)]
mod tests {
    use super::{density, noise};

    #[test]
    fn every_logo_character_is_complete() {
        for c in crate::sidebar::LOGO_TEXT.chars() {
            let rows = super::logo_glyph(c).unwrap_or_else(|| panic!("no glyph for {c:?}"));
            assert!(rows.iter().all(|row| row.len() == rows[0].len()), "{c:?}");
        }
        let (dots, columns) = super::logo_dots(crate::sidebar::LOGO_TEXT);
        assert_eq!(columns, 67);
        assert!(dots.iter().all(|&(column, row)| column < columns && row < 8));
    }

    #[test]
    fn dot_strength_stays_in_range_and_moves_smoothly() {
        let (mut lowest, mut highest) = (1.0_f32, 0.0_f32);
        for step in 0..20_000 {
            let (column, row) = ((step % 140) as f32, (step / 140) as f32);
            let level = density(column, row, 3.7);
            assert!((0. ..=1.).contains(&level), "{level}");
            // One frame later a dot may only have changed a little.
            let next = density(column, row, 3.7 + 0.22 * 0.033);
            assert!((next - level).abs() < 0.05, "jump from {level} to {next}");
            lowest = lowest.min(level);
            highest = highest.max(level);
        }
        // The pattern must be visible: both faint and strong dots exist.
        assert!(lowest < 0.1 && highest > 0.6, "{lowest} .. {highest}");
    }

    #[test]
    fn noise_is_repeatable_and_works_left_of_zero() {
        assert_eq!(noise(1.3, -2.7, 0.4), noise(1.3, -2.7, 0.4));
        assert!((noise(-0.001, 0.5, 0.5) - noise(0.001, 0.5, 0.5)).abs() < 0.02);
    }
}
