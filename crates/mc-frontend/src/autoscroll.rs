//! Middle-click autoscroll, as in web browsers: click the wheel, then the page
//! scrolls toward the pointer, faster the further it is from the start. The
//! pointer is the system's own autoscroll cursor and shows the direction.
//!
//! It sends ordinary wheel events at the start point, so whatever the wheel
//! would scroll there scrolls: the chat, the diff, the sidebar or a dialog.

use std::time::Instant;

use gpui_kit::component::TITLE_BAR_HEIGHT;
use gpui_kit::*;

use crate::App;

/// On Linux the middle button pastes, so browsers leave autoscroll off there.
const ENABLED: bool = !cfg!(target_os = "linux");
/// This close to the start point, in pixels, nothing moves.
const DEAD_ZONE: f32 = 15.;
/// A longer pause between two frames does not make the page jump.
const MAX_FRAME: f32 = 0.05;

pub struct Autoscroll {
    start: Point<Pixels>,
    pointer: Point<Pixels>,
    /// The wheel button is still down from the click that started it.
    held: bool,
    /// The pointer left the dead zone while the button was held.
    dragged: bool,
    last_frame: Instant,
    /// Tells this run's frames from those of an earlier one.
    run: u64,
}

impl Autoscroll {
    fn new(start: Point<Pixels>, run: u64) -> Self {
        Self {
            start,
            pointer: start,
            held: true,
            dragged: false,
            last_frame: Instant::now(),
            run,
        }
    }

    fn offset(&self) -> (f32, f32) {
        let offset = self.pointer - self.start;
        (f32::from(offset.x), f32::from(offset.y))
    }

    fn move_to(&mut self, pointer: Point<Pixels>) {
        self.pointer = pointer;
        let (x, y) = self.offset();
        self.dragged |= self.held && x.abs().max(y.abs()) > DEAD_ZONE;
    }

    /// The wheel button went up. After holding and moving, that ends it; after
    /// a plain click it stays on until the next click.
    fn release(&mut self) -> bool {
        let ends = self.held && self.dragged;
        self.held = false;
        ends
    }
}

/// The wheel event for this much movement, if any. A wheel turned down moves the
/// content up, so it is negative. GPUI uses the other axis when one is exactly
/// zero, which would scroll the page while the pointer moves sideways only, so a
/// resting axis gets a movement too small to see.
fn wheel_delta(x: f32, y: f32) -> Option<Point<Pixels>> {
    const NOTHING: f32 = 0.0001;
    let wheel = |distance: f32| px(if distance == 0. { NOTHING } else { -distance });
    (x != 0. || y != 0.).then(|| point(wheel(x), wheel(y)))
}

/// Pixels per second for a pointer this far from the start along one axis.
/// The curve is the one browsers use: slow nearby, quickly faster further away.
fn speed(distance: f32) -> f32 {
    if distance.abs() <= DEAD_ZONE {
        return 0.;
    }
    distance.signum() * 0.008 * distance.abs().powf(2.2)
}

impl App {
    /// Esc and other keys end autoscroll; Esc does nothing else then.
    pub(crate) fn autoscroll_key(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.stop_autoscroll(cx) && key == "escape" {
            cx.stop_propagation();
        }
    }

    pub(crate) fn stop_autoscroll(&mut self, cx: &mut Context<Self>) -> bool {
        let was_on = self.autoscroll.take().is_some();
        if was_on {
            show_cursor(None);
            cx.notify();
        }
        was_on
    }

    /// Watches the mouse for the whole window. It must be the root's first
    /// child, so that it hears every click before anything else does.
    pub(crate) fn autoscroll_listener(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let app = cx.entity();
        let on = self.autoscroll.is_some();
        canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                if on && cfg!(not(target_os = "windows")) {
                    window.set_window_cursor_style(CursorStyle::ResizeUpDown);
                }
                let this = app.clone();
                window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    this.update(cx, |this, cx| {
                        // While on, any click only ends it, as in a browser.
                        if this.stop_autoscroll(cx) {
                            cx.stop_propagation();
                        } else if ENABLED && event.button == MouseButton::Middle && event.position.y > TITLE_BAR_HEIGHT
                        {
                            cx.stop_propagation();
                            this.start_autoscroll(event.position, window, cx);
                        }
                    });
                });
                let this = app.clone();
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase != DispatchPhase::Capture || event.button != MouseButton::Middle {
                        return;
                    }
                    this.update(cx, |this, cx| {
                        if let Some(autoscroll) = &mut this.autoscroll {
                            cx.stop_propagation();
                            if autoscroll.release() {
                                this.stop_autoscroll(cx);
                            }
                        }
                    });
                });
                let this = app.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        this.update(cx, |this, _| {
                            if let Some(autoscroll) = &mut this.autoscroll {
                                autoscroll.move_to(event.position);
                                let (x, y) = autoscroll.offset();
                                show_cursor(Some(cursor_id(x, y)));
                            }
                        });
                    }
                });
                let this = app.clone();
                window.on_mouse_event(move |_: &ScrollEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        this.update(cx, |this, cx| {
                            // The user's own wheel ends it; our events pass.
                            if !this.autoscroll_sending {
                                this.stop_autoscroll(cx);
                            }
                        });
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }

    fn start_autoscroll(&mut self, start: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        self.autoscroll_runs += 1;
        self.autoscroll = Some(Autoscroll::new(start, self.autoscroll_runs));
        show_cursor(Some(cursor_id(0., 0.)));
        schedule_frame(cx.entity(), self.autoscroll_runs, window);
        cx.notify();
    }
}

/// Windows has the autoscroll cursors browsers use, under these ids: a dot with
/// arrows at rest, and one arrow, straight or slanted, toward the pointer.
fn cursor_id(x: f32, y: f32) -> u16 {
    let side = |distance: f32| {
        if distance.abs() <= DEAD_ZONE {
            0
        } else {
            distance.signum() as i8
        }
    };
    match (side(x), side(y)) {
        (0, -1) => 32655,
        (0, 1) => 32656,
        (-1, 0) => 32657,
        (1, 0) => 32658,
        (-1, -1) => 32659,
        (1, -1) => 32660,
        (-1, 1) => 32661,
        (1, 1) => 32662,
        // At rest: arrows up and down.
        _ => 32652,
    }
}

#[cfg(target_os = "windows")]
fn show_cursor(id: Option<u16>) {
    // Our copy of GPUI's Windows backend, see vendor/README.md.
    gpui_windows::set_scroll_cursor(id);
}

/// Other systems get GPUI's up-and-down cursor, set while the window paints.
#[cfg(not(target_os = "windows"))]
fn show_cursor(_: Option<u16>) {}

/// One step per frame while this run is on.
fn schedule_frame(app: Entity<App>, run: u64, window: &mut Window) {
    window.on_next_frame(move |window, cx| {
        let Some((start, delta)) = app.update(cx, |this, cx| {
            let autoscroll = this.autoscroll.as_mut().filter(|autoscroll| autoscroll.run == run)?;
            let now = Instant::now();
            let seconds = (now - autoscroll.last_frame).as_secs_f32().min(MAX_FRAME);
            autoscroll.last_frame = now;
            let (x, y) = autoscroll.offset();
            // Another frame is needed even while the pointer rests.
            cx.notify();
            let delta = wheel_delta(speed(x) * seconds, speed(y) * seconds);
            Some((autoscroll.start, delta))
        }) else {
            return;
        };
        if let Some(delta) = delta {
            app.update(cx, |this, _| this.autoscroll_sending = true);
            window.dispatch_event(
                PlatformInput::Scroll(ScrollEvent {
                    position: start,
                    delta: ScrollDelta::Pixels(delta),
                    ..Default::default()
                }),
                cx,
            );
            app.update(cx, |this, _| this.autoscroll_sending = false);
        }
        schedule_frame(app, run, window);
    });
}

#[cfg(test)]
mod tests {
    use super::{Autoscroll, DEAD_ZONE, cursor_id, speed, wheel_delta};
    use gpui_kit::{point, px};

    #[test]
    fn speed_rests_near_the_start_and_grows_with_the_distance() {
        assert_eq!(speed(0.), 0.);
        assert_eq!(speed(-DEAD_ZONE), 0.);
        assert!(speed(16.) > 0. && speed(-16.) < 0.);
        // About 200 pixels a second at 100 pixels, far more than twice that at 200.
        assert!((150. ..250.).contains(&speed(100.)));
        assert!(speed(200.) > 4. * speed(100.));
    }

    #[test]
    fn the_cursor_points_where_the_page_goes() {
        assert_eq!(cursor_id(0., 0.), 32652);
        assert_eq!(cursor_id(10., -200.), 32655);
        assert_eq!(cursor_id(0., 200.), 32656);
        assert_eq!(cursor_id(-200., 200.), 32661);
    }

    #[test]
    fn a_resting_axis_never_borrows_the_other_one() {
        assert!(wheel_delta(0., 0.).is_none());
        let sideways = wheel_delta(8., 0.).unwrap();
        assert_eq!(sideways.x, px(-8.));
        assert!(sideways.y != px(0.) && f32::from(sideways.y).abs() < 0.001);
    }

    #[test]
    fn a_click_stays_on_but_hold_and_drag_ends_on_release() {
        let start = point(px(100.), px(100.));
        let mut clicked = Autoscroll::new(start, 1);
        clicked.move_to(point(px(103.), px(98.)));
        assert!(!clicked.release());
        // Moving after the click does not turn a later release into an end.
        clicked.move_to(point(px(100.), px(300.)));
        assert!(!clicked.release());

        let mut dragged = Autoscroll::new(start, 2);
        dragged.move_to(point(px(100.), px(160.)));
        dragged.move_to(start);
        assert!(dragged.release());
    }
}
