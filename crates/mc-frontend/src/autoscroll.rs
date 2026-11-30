//! Middle-click autoscroll, as in web browsers: click the wheel, then the page
//! scrolls toward the pointer, faster the further it is from the start.
//!
//! It sends ordinary wheel events at the start point, so whatever the wheel
//! would scroll there scrolls: the chat, the diff, the sidebar or a dialog.

use std::time::Instant;

use gpui_kit::component::{Icon, IconName, TITLE_BAR_HEIGHT};
use gpui_kit::*;

use crate::App;
use crate::theme::{control, float_shadow, palette, radius};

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
                if on {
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
        schedule_frame(cx.entity(), self.autoscroll_runs, window);
        cx.notify();
    }

    /// The mark at the start point. It takes no clicks and blocks no scrolling.
    pub(crate) fn autoscroll_mark(&self, cx: &gpui_kit::App) -> Option<impl IntoElement + use<>> {
        let start = self.autoscroll.as_ref()?.start;
        let colors = palette(cx);
        let half = px(control::ROUND_SMALL / 2.);
        Some(deferred(
            div()
                .absolute()
                .left(start.x - half)
                .top(start.y - half)
                .size(px(control::ROUND_SMALL))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(radius::FULL))
                .bg(colors.raised)
                .border_1()
                .border_color(colors.border_strong)
                .shadow(float_shadow(cx))
                .child(
                    Icon::new(IconName::ChevronsUpDown)
                        .size(px(control::ICON))
                        .text_color(colors.text),
                ),
        ))
    }
}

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
            // A wheel turned down moves the content up: a negative delta.
            let delta = point(px(-speed(x) * seconds), px(-speed(y) * seconds));
            Some((autoscroll.start, delta))
        }) else {
            return;
        };
        if delta != Point::default() {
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
    use super::{Autoscroll, DEAD_ZONE, speed};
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
