//! Small 5x5 dot animations that show what the agent is doing.
//!
//! Grid, keyframes, delays and easing are ported from the SVG loaders of
//! https://github.com/icantcodefyi/dot-matrix-animations (icons 28, 35, 55, 56).
//! The website states "MIT. use anywhere"; a license file was not found.
//! Reading, Running, Waiting and Done are our own, drawn on the same grid with
//! the same dots, after the idea of one figure per agent state from
//! https://uxpilot.ai/labs/pixel-art-ui/pixel-thinking-lights (no code taken).

use std::time::{Duration, Instant};

use gpui_kit::*;

/// About 30 frames per second, like the start page's dots.
const FRAME: Duration = Duration::from_millis(33);

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Activity {
    /// "Compile": each column fills from the bottom, then all let go.
    Thinking,
    /// "Radar": a dot circles the edge while the center pulses.
    Subagent,
    /// "Ladder": five rungs light up one after another.
    Editing,
    /// "Hex": a ring of six breathes around the center.
    Searching,
    /// A line of light runs down the rows, left to right, like eyes on a page.
    Reading,
    /// One dot runs through every cell in order, a short trail behind it.
    Running,
    /// The center and its four neighbours breathe slowly: waiting for the person.
    Waiting,
    /// A tick draws itself once and stays.
    Done,
}

/// The original drawing is 56 units wide, with dot centers at these positions.
const VIEW: f32 = 56.;
const CENTERS: [f32; 5] = [6., 17., 28., 39., 50.];
const UNLIT_RADIUS: f32 = 2.4;
const LIT_RADIUS: f32 = 3.1;
const UNLIT_OPACITY: f32 = 0.07;

impl Activity {
    /// The length of one loop in milliseconds.
    fn duration(self) -> f32 {
        match self {
            Self::Subagent => 2200.,
            Self::Waiting => 3000.,
            Self::Done => 360.,
            _ => 2400.,
        }
    }

    /// Points of the loop as (progress from 0 to 1, opacity).
    fn keyframes(self) -> &'static [(f32, f32)] {
        match self {
            Self::Thinking => &[(0., 0.08), (0.14, 1.), (0.72, 0.95), (1., 0.08)],
            Self::Subagent => &[(0., 0.), (0.04, 1.), (0.26, 0.08), (1., 0.)],
            Self::Editing => &[(0., 0.08), (0.25, 1.), (0.5, 0.08), (0.75, 1.), (1., 0.08)],
            Self::Searching => &[(0., 0.10), (0.2, 1.), (0.6, 0.20), (1., 0.10)],
            Self::Reading => &[(0., 0.08), (0.1, 1.), (0.35, 0.08), (1., 0.08)],
            Self::Running => &[(0., 0.08), (0.02, 1.), (0.2, 0.08), (1., 0.08)],
            Self::Waiting => &[(0., 0.12), (0.5, 1.), (1., 0.12)],
            Self::Done => &[(0., 0.08), (1., 1.)],
        }
    }

    /// Done settles on its last frame; every other figure keeps moving.
    fn loops(self) -> bool {
        self != Self::Done
    }

    /// Whether the speed eases in and out between two keyframes, or is even.
    fn eases(self) -> bool {
        matches!(self, Self::Thinking | Self::Searching | Self::Waiting | Self::Done)
    }

    /// When the dot starts its loop, in milliseconds. `None`: it never lights up.
    fn delay(self, row: usize, column: usize) -> Option<f32> {
        match self {
            Self::Thinking => Some(240. * (4 - row) as f32 + 96. * column as f32),
            Self::Editing => Some([600., 300., 0., 2100., 1800.][row]),
            Self::Searching => match (row, column) {
                (2, 2) => Some(1200.),
                (0, 2) | (1, 0) | (1, 4) | (3, 0) | (3, 4) | (4, 2) => Some(0.),
                _ => None,
            },
            Self::Reading => Some(400. * row as f32 + 48. * column as f32),
            Self::Running => Some(96. * (row * 5 + column) as f32),
            Self::Waiting => match (row, column) {
                (2, 2) => Some(0.),
                (1, 2) | (3, 2) | (2, 1) | (2, 3) => Some(250.),
                _ => None,
            },
            // The tick, drawn from its short stroke up to its long one.
            Self::Done => match (row, column) {
                (2, 0) => Some(0.),
                (3, 1) => Some(70.),
                (2, 2) => Some(140.),
                (1, 3) => Some(210.),
                (0, 4) => Some(280.),
                _ => None,
            },
            Self::Subagent => {
                // The delays clockwise around the edge, starting top left.
                const STEPS: [f32; 16] = [
                    0., 138., 275., 413., 550., 688., 825., 963., 1100., 1238., 1375., 1513., 1650., 1788., 1925.,
                    2063.,
                ];
                let step = match (row, column) {
                    (2, 2) => return Some(0.),
                    (0, _) => column,
                    (_, 4) => 4 + row,
                    (4, _) => 12 - column,
                    (_, 0) => 16 - row,
                    _ => return None,
                };
                Some(STEPS[step])
            }
        }
    }

    /// The opacity of the lit part of a dot at a time since the start.
    fn lit_opacity(self, row: usize, column: usize, millis: f32) -> Option<f32> {
        let delay = self.delay(row, column)?;
        let progress = if self.loops() {
            (millis - delay).rem_euclid(self.duration()) / self.duration()
        } else {
            ((millis - delay) / self.duration()).clamp(0., 1.)
        };
        let frames = self.keyframes();
        let next = frames
            .iter()
            .position(|&(at, _)| at >= progress)
            .unwrap_or(frames.len() - 1)
            .max(1);
        let ((from, start), (to, end)) = (frames[next - 1], frames[next]);
        let mut t = ((progress - from) / (to - from)).clamp(0., 1.);
        if self.eases() {
            t = ease(t);
        }
        Some(start + (end - start) * t)
    }
}

/// CSS `cubic-bezier(0.65, 0, 0.35, 1)`.
fn ease(x: f32) -> f32 {
    let bezier = |a: f32, b: f32, s: f32| 3. * a * s * (1. - s) * (1. - s) + 3. * b * s * s * (1. - s) + s * s * s;
    // x grows with s, so the matching s is found by halving the range.
    let (mut low, mut high) = (0., 1.);
    for _ in 0..20 {
        let middle = (low + high) / 2.;
        if bezier(0.65, 0.35, middle) < x {
            low = middle;
        } else {
            high = middle;
        }
    }
    bezier(0., 1., (low + high) / 2.)
}

/// One running indicator. It asks for its own frames instead of the app
/// redrawing on a timer. It stops once it is no longer drawn and pauses while
/// the window is inactive; activating the window draws it again.
pub struct Pulse {
    activity: Activity,
    size: f32,
    ink: Hsla,
    started: Instant,
    next_frame: Option<Task<()>>,
}

impl Render for Pulse {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if window.is_window_active() && self.next_frame.is_none() {
            self.next_frame = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(FRAME).await;
                // Fails only when the indicator is gone, then there is nothing to draw.
                let _ = this.update(cx, |this, cx| {
                    this.next_frame = None;
                    cx.notify();
                });
            }));
        }
        let millis = self.started.elapsed().as_secs_f32() * 1000.;
        indicator(self.activity, self.size, millis, self.ink)
    }
}

/// The animation of `activity` as a square of `size`. The same `id` in the
/// next frame continues the same animation.
pub fn pulse(
    id: impl Into<ElementId>,
    activity: Activity,
    size: f32,
    ink: Hsla,
    window: &mut Window,
    cx: &mut App,
) -> Entity<Pulse> {
    let pulse = window.use_keyed_state(id, cx, |_, _| Pulse {
        activity,
        size,
        ink,
        started: Instant::now(),
        next_frame: None,
    });
    // The theme or the step may have changed since the last frame.
    pulse.update(cx, |pulse, _| {
        pulse.activity = activity;
        pulse.size = size;
        pulse.ink = ink;
    });
    pulse
}

/// The animation of `activity` as a square of `size`, at `millis` since the start.
fn indicator(activity: Activity, size: f32, millis: f32, ink: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let scale = size / VIEW;
            for (row, &y) in CENTERS.iter().enumerate() {
                for (column, &x) in CENTERS.iter().enumerate() {
                    let mut dot = |radius: f32, opacity: f32| {
                        let origin = bounds.origin + point(px((x - radius) * scale), px((y - radius) * scale));
                        let side = px(2. * radius * scale);
                        window.paint_quad(
                            fill(Bounds::new(origin, gpui_kit::size(side, side)), ink.opacity(opacity))
                                .corner_radii(side / 2.),
                        );
                    };
                    dot(UNLIT_RADIUS, UNLIT_OPACITY);
                    if let Some(opacity) = activity.lit_opacity(row, column, millis) {
                        dot(LIT_RADIUS, opacity);
                    }
                }
            }
        },
    )
    .w(px(size))
    .h(px(size))
    .flex_shrink_0()
}

#[cfg(test)]
mod tests {
    use super::{Activity, ease};

    fn cells(activity: Activity) -> usize {
        (0..25).filter(|i| activity.delay(i / 5, i % 5).is_some()).count()
    }

    #[test]
    fn each_animation_lights_as_many_dots_as_the_original() {
        assert_eq!(cells(Activity::Thinking), 25);
        assert_eq!(cells(Activity::Editing), 25);
        assert_eq!(cells(Activity::Subagent), 17);
        assert_eq!(cells(Activity::Searching), 7);
        assert_eq!(cells(Activity::Reading), 25);
        assert_eq!(cells(Activity::Running), 25);
        assert_eq!(cells(Activity::Waiting), 5);
        assert_eq!(cells(Activity::Done), 5);
    }

    #[test]
    fn done_draws_its_tick_once_and_stays() {
        let tick = |row, column, millis| Activity::Done.lit_opacity(row, column, millis).unwrap();
        assert!(tick(0, 4, 0.) < 0.1, "the long stroke is not drawn yet");
        assert!((tick(2, 0, 400.) - 1.).abs() < 1e-3);
        // Long after: still lit, it does not loop.
        assert!((tick(0, 4, 60_000.) - 1.).abs() < 1e-3);
    }

    #[test]
    fn reading_runs_down_the_rows_and_running_through_the_cells() {
        let read = |row: usize| Activity::Reading.delay(row, 0).unwrap();
        assert!(read(0) < read(1) && read(3) < read(4));
        let run = |row: usize, column: usize| Activity::Running.delay(row, column).unwrap();
        assert!(run(0, 4) < run(1, 0) && run(4, 4) < 2400.);
    }

    #[test]
    fn delays_match_the_original_files() {
        let think = |r, c| Activity::Thinking.delay(r, c).unwrap();
        assert_eq!((think(0, 0), think(4, 0), think(4, 4)), (960., 0., 384.));
        let radar = |r, c| Activity::Subagent.delay(r, c).unwrap();
        assert_eq!((radar(0, 4), radar(1, 4), radar(3, 4)), (550., 688., 963.));
        assert_eq!((radar(4, 4), radar(4, 0), radar(1, 0)), (1100., 1650., 2063.));
        assert_eq!(radar(3, 0), 1788.);
    }

    #[test]
    fn keyframes_and_easing_are_followed() {
        let ladder = |millis| Activity::Editing.lit_opacity(2, 0, millis).unwrap();
        assert!((ladder(0.) - 0.08).abs() < 1e-4);
        assert!((ladder(600.) - 1.).abs() < 1e-4);
        assert!((ladder(1200.) - 0.08).abs() < 1e-4);
        assert!((ladder(2400. + 600.) - 1.).abs() < 1e-4);
        assert!(ease(0.) < 1e-3 && (ease(1.) - 1.) < 1e-3);
        assert!((ease(0.5) - 0.5).abs() < 1e-3 && ease(0.25) < 0.15);
    }
}
