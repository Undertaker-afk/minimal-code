//! The effort picker: how hard the model thinks, on a track of five stops that
//! fills with pixels. At the top stop the pixels spill out of the track.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

use gpui_kit::*;

use crate::theme::{palette, radius, space, text};

/// One stop of the track.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Effort {
    Quick,
    #[default]
    Balanced,
    Deep,
    Max,
    Marathon,
}

impl Effort {
    pub const ALL: [Self; 5] = [Self::Quick, Self::Balanced, Self::Deep, Self::Max, Self::Marathon];

    pub fn label(self) -> &'static str {
        match self {
            Self::Quick => "Quick",
            Self::Balanced => "Balanced",
            Self::Deep => "Deep",
            Self::Max => "Max",
            Self::Marathon => "Marathon",
        }
    }

    /// What goes into the request. The default stop sends nothing, so a
    /// provider that knows no effort setting keeps working until one is picked.
    pub fn value(self) -> Option<&'static str> {
        match self {
            Self::Quick => Some("low"),
            Self::Balanced => None,
            Self::Deep => Some("high"),
            Self::Max => Some("xhigh"),
            Self::Marathon => Some("max"),
        }
    }

    /// This stop's color on the ramp, for the swatch beside its name.
    pub fn color(self, cx: &App) -> Hsla {
        ramp(&palette(cx).effort, self as usize as f32 / 4.)
    }
}

const TRACK: Size<f32> = Size {
    width: 480.,
    height: 36.,
};
const THUMB: f32 = 22.;
/// Distance between two pixels of the track, and a pixel's side.
const CELL: f32 = 6.;
const DOT: f32 = 4.5;
const LABEL_WIDTH: f32 = 66.;
/// How much of the remaining way the thumb covers per second, roughly.
const GLIDE: f32 = 14.;
/// How far, in stops, a held thumb moves before the chosen stop changes.
const HOLD: f32 = 0.65;
/// Pixels thrown out of the track at the top stop.
const SPARKS: u32 = 220;

/// The middle of stop `index` (fractions lie between stops), from the track's left.
fn stop_x(index: f32) -> f32 {
    THUMB + index * (TRACK.width - 2. * THUMB) / 4.
}

/// Where `x` lies on the track, in stops from the first to the last.
fn position(x: f32) -> f32 {
    ((x - THUMB) / (TRACK.width - 2. * THUMB) * 4.).clamp(0., 4.)
}

/// The stop to show while the thumb is held at `at`: it only changes once the
/// thumb is clearly past the middle, so holding it there does not flicker.
fn held(current: Effort, at: f32) -> Effort {
    if (at - current as usize as f32).abs() <= HOLD {
        current
    } else {
        Effort::ALL[at.round() as usize]
    }
}

/// The color at `at` (0 to 1) along three colors.
fn ramp(colors: &[Hsla; 3], at: f32) -> Hsla {
    let at = at.clamp(0., 1.) * 2.;
    let (from, to, t) = if at < 1. {
        (colors[0], colors[1], at)
    } else {
        (colors[1], colors[2], at - 1.)
    };
    let mix = |a: f32, b: f32| a + (b - a) * t;
    Hsla {
        h: mix(from.h, to.h),
        s: mix(from.s, to.s),
        l: mix(from.l, to.l),
        a: mix(from.a, to.a),
    }
}

/// A repeatable pseudo-random number from 0 to 1.
fn chance(a: u32, b: u32) -> f32 {
    let mut h = a.wrapping_mul(0x8DA6_B343) ^ b.wrapping_mul(0xD816_3841);
    h = (h ^ (h >> 13)).wrapping_mul(0x5BD1_E995);
    ((h ^ (h >> 15)) % 1_000) as f32 / 1_000.
}

fn square(window: &mut Window, x: Pixels, y: Pixels, side: f32, color: Hsla) {
    window.paint_quad(fill(Bounds::new(point(x, y), size(px(side), px(side))), color).corner_radii(px(1.)));
}

#[derive(Clone, Copy)]
struct Colors {
    ramp: [Hsla; 3],
    empty: Hsla,
}

/// The pixels of the track up to the thumb at `head`, and the sparks.
fn paint_pixels(window: &mut Window, origin: Point<Pixels>, head: f32, seconds: f32, spill: f32, colors: Colors) {
    let columns = (TRACK.width / CELL) as u32;
    let rows = (TRACK.height / CELL) as u32;
    // A few pixels change every eighth of a second.
    let tick = (seconds * 8.) as u32;
    for column in 0..columns {
        let x = column as f32 * CELL + (CELL - DOT) / 2.;
        for row in 0..rows {
            let y = row as f32 * CELL + (CELL - DOT) / 2.;
            let color = if x <= head {
                let flicker = chance(column * 31 + row, tick / 3 + (column + row) % 3);
                let base = ramp(&colors.ramp, x / TRACK.width);
                base.opacity(if flicker < 0.04 { 0.25 } else { 0.7 + 0.3 * flicker })
            } else {
                colors.empty
            };
            square(window, origin.x + px(x), origin.y + px(y), DOT, color);
        }
    }
    if spill <= 0. {
        return;
    }
    for spark in 0..SPARKS {
        // Each spark leaves the track again and again, at its own pace.
        let age = (seconds * (0.4 + 0.8 * chance(spark, 1)) + chance(spark, 2)).fract();
        let round = (seconds * (0.4 + 0.8 * chance(spark, 1)) + chance(spark, 2)) as u32;
        // More of them near the thumb.
        let x = TRACK.width * (1. - chance(spark, round * 3 + 3).powf(1.6));
        let reach = 4. + 52. * chance(spark, round * 3 + 4).powi(2);
        let y = if spark % 2 == 0 {
            -age * reach
        } else {
            TRACK.height + age * reach
        };
        let color = ramp(&colors.ramp, 0.4 + 0.6 * chance(spark, 5));
        let side = if spark % 5 == 0 { DOT } else { 3. };
        square(
            window,
            origin.x + px(x),
            origin.y + px(y),
            side,
            color.opacity(spill * (1. - age)),
        );
    }
}

/// The panel under the effort button.
pub struct EffortPicker {
    pub level: Effort,
    /// Where the thumb is, in stops; it glides toward the chosen one.
    thumb: f32,
    /// While the mouse button is down the thumb follows the pointer.
    dragging: bool,
    started: Instant,
    last_frame: Instant,
    track: Rc<Cell<Bounds<Pixels>>>,
}

impl EffortPicker {
    pub fn new() -> Self {
        let level = Effort::default();
        Self {
            level,
            thumb: level as usize as f32,
            dragging: false,
            started: Instant::now(),
            last_frame: Instant::now(),
            track: Rc::default(),
        }
    }

    fn choose(&mut self, level: Effort, cx: &mut Context<Self>) {
        if self.level != level {
            self.level = level;
            cx.notify();
        }
    }

    fn pointer(&self, position_in_window: Point<Pixels>) -> f32 {
        position(f32::from(position_in_window.x - self.track.get().origin.x))
    }

    fn drag_to(&mut self, point: Point<Pixels>, cx: &mut Context<Self>) {
        self.thumb = self.pointer(point);
        self.choose(held(self.level, self.thumb), cx);
        cx.notify();
    }

    /// Letting go settles on the closest stop; the thumb glides there.
    fn release(&mut self, point: Point<Pixels>, cx: &mut Context<Self>) {
        self.dragging = false;
        self.choose(Effort::ALL[self.pointer(point).round() as usize], cx);
        cx.notify();
    }
}

impl Render for EffortPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Moves only while the panel is shown: a frame is requested from here.
        if window.is_window_active() {
            window.request_animation_frame();
        }
        let elapsed = self.last_frame.elapsed().as_secs_f32().min(0.05);
        self.last_frame = Instant::now();
        if !self.dragging {
            let target = self.level as usize as f32;
            self.thumb += (target - self.thumb) * (elapsed * GLIDE).min(1.);
        }

        let palette = palette(cx);
        let colors = Colors {
            ramp: palette.effort,
            empty: palette.text.opacity(0.08),
        };
        let seconds = self.started.elapsed().as_secs_f32();
        let head = stop_x(self.thumb);
        let spill = (self.thumb - 3.).clamp(0., 1.);
        let glow = ramp(&palette.effort, self.thumb / 4.);
        let thumb_fill = palette.background;
        let bounds_out = self.track.clone();

        let dragging = self.dragging;
        let picker = cx.entity();
        let pixels = canvas(
            move |bounds, _, _| bounds_out.set(bounds),
            move |bounds, _, window, _| {
                paint_pixels(window, bounds.origin, head, seconds, spill, colors);
                if !dragging {
                    return;
                }
                // On the whole window, so a drag that leaves the track goes on.
                let moved = picker.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        moved.update(cx, |this, cx| {
                            if event.pressed_button == Some(MouseButton::Left) {
                                this.drag_to(event.position, cx);
                            } else {
                                this.release(event.position, cx);
                            }
                        });
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                        picker.update(cx, |this, cx| this.release(event.position, cx));
                    }
                });
            },
        )
        .absolute()
        .size_full();

        // The thumb, over the pixels: a ring with a lit core.
        let knob = div()
            .absolute()
            .left(px(head - THUMB))
            .top(px(TRACK.height / 2. - THUMB))
            .size(px(2. * THUMB))
            .rounded(px(radius::FULL))
            .bg(thumb_fill)
            .border_1()
            .border_color(glow)
            .shadow(vec![BoxShadow {
                color: glow.opacity(0.15 + 0.45 * self.thumb / 4.),
                offset: point(px(0.), px(0.)),
                blur_radius: px(8. + 8. * self.thumb),
                spread_radius: px(2.),
                inset: false,
            }])
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| {
                        let middle = bounds.center();
                        for column in -3..3 {
                            for row in -3..3 {
                                // A round core of pixels.
                                let (dx, dy) = (column as f32 + 0.5, row as f32 + 0.5);
                                if dx * dx + dy * dy > 8.5 {
                                    continue;
                                }
                                square(
                                    window,
                                    middle.x + px(dx * CELL - DOT / 2.),
                                    middle.y + px(dy * CELL - DOT / 2.),
                                    DOT,
                                    glow,
                                );
                            }
                        }
                    },
                )
                .size_full(),
            );

        let track = div()
            .id("effort-track")
            .relative()
            .w(px(TRACK.width))
            .h(px(TRACK.height))
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    this.dragging = true;
                    this.drag_to(event.position, cx);
                }),
            )
            .child(pixels)
            .child(knob);

        let level = self.level;
        let labels = Effort::ALL.into_iter().enumerate().map(|(index, stop)| {
            div()
                .id(stop.label())
                .absolute()
                .left(px(stop_x(index as f32) - LABEL_WIDTH / 2.))
                .w(px(LABEL_WIDTH))
                .py(px(space::S1))
                .rounded(px(radius::SM))
                .flex()
                .justify_center()
                .cursor_pointer()
                .tab_index(0)
                .text_size(px(text::SM))
                .text_color(if stop == level {
                    palette.text
                } else {
                    palette.text_muted
                })
                .hover(|label| label.bg(palette.hover))
                .on_click(cx.listener(move |this, _, _, cx| this.choose(stop, cx)))
                .child(stop.label())
        });

        div()
            .w(px(TRACK.width))
            .flex()
            .flex_col()
            .gap(px(space::S2))
            .child(track)
            .child(div().relative().h(px(28.)).children(labels))
    }
}

#[cfg(test)]
mod tests {
    use super::{Effort, held, position, stop_x};

    #[test]
    fn a_click_picks_the_closest_stop() {
        for (index, stop) in Effort::ALL.into_iter().enumerate() {
            assert_eq!(position(stop_x(index as f32)).round() as usize, stop as usize);
        }
        assert_eq!(position(-50.), 0.);
        assert_eq!(position(5_000.), 4.);
    }

    #[test]
    fn holding_between_two_stops_does_not_flicker() {
        // Either side of the middle keeps what was chosen before.
        for at in [1.45, 1.55, 1.64] {
            assert_eq!(held(Effort::Balanced, at), Effort::Balanced);
        }
        assert_eq!(held(Effort::Balanced, 1.7), Effort::Deep);
        assert_eq!(held(Effort::Deep, 1.45), Effort::Deep);
    }

    #[test]
    fn only_the_default_stop_sends_nothing() {
        let silent: Vec<_> = Effort::ALL.into_iter().filter(|stop| stop.value().is_none()).collect();
        assert_eq!(silent, [Effort::default()]);
    }
}
