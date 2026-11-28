//! The input field: a rounded, slightly see-through pane with a shadow.
//! On the start page it sits in the middle; in a chat it floats over the
//! messages, which scroll on behind it.

use gpui_kit::component::{
    Disableable, IconName,
    button::{Button, ButtonVariants},
    input::Textarea,
};
use gpui_kit::*;

use crate::theme::{FROST_OPACITY, control, float_shadow, palette, radius, space, text};
use crate::{App, attachments, dot_matrix};

/// The widest the input field and the messages get.
pub const COLUMN_WIDTH: f32 = 720.;
/// Gap between the floating input field and the window's bottom edge.
pub const FLOAT_GAP: f32 = space::S4;

impl App {
    pub(crate) fn composer(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_empty = self.prompt.read(cx).value().trim().is_empty() && self.chats.draft().attachments.is_empty();
        let is_focused = self.prompt.focus_handle(cx).is_focused(window);
        let target = self.chats.active_id();
        let on_start_page = target.is_none();
        let running = self.chats.active().is_some_and(|chat| chat.is_running());

        // Over the moving dots the pane is frosted glass. Over text it is
        // solid, so the text scrolling behind it does not distract.
        let colors = palette(cx);
        let fill = colors.raised.opacity(if on_start_page { FROST_OPACITY } else { 1. });
        let edge = if is_focused {
            colors.border_strong
        } else {
            colors.border
        };

        let frame = on_start_page.then(|| self.dot_field.read(cx).frame.clone());
        // Over the dots the pane shows them blurred, like frosted glass.
        let backdrop = canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                if let Some(frame) = &frame {
                    dot_matrix::paint_frost(window, bounds, frame.get(), colors.text);
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();

        let attach = Button::new("attach")
            .outline()
            .rounded(px(radius::FULL))
            .size(px(control::ROUND_SMALL))
            .icon(attachments::paperclip())
            .tooltip("Attach files")
            .on_click(cx.listener(move |this, _, window, cx| {
                if this.chats.active_id() == target {
                    this.pick_files(window, cx);
                }
            }));
        let input = div()
            .min_w_0()
            .px(px(space::S1))
            .child(Textarea::new(&self.prompt).appearance(false).text_size(px(text::INPUT)));
        // Recording needs audio capture and the backend; neither exists yet.
        let voice = Button::new("voice")
            .outline()
            .rounded(px(radius::FULL))
            .size(px(control::ROUND_SMALL))
            .icon(IconName::Mic)
            .tooltip("Voice messages are coming soon")
            .disabled(true);
        let send = Button::new("send")
            .primary()
            .rounded(px(radius::FULL))
            .size(px(control::ROUND_SMALL))
            .icon(if running { IconName::Square } else { IconName::ArrowUp })
            .tooltip(if running { "Stop run" } else { "Send (Enter)" })
            .disabled(!running && is_empty)
            .on_click(cx.listener(move |this, _, window, cx| {
                if this.chats.active_id() != target {
                    return;
                }
                if running {
                    this.stop_run(cx);
                } else {
                    this.send(window, cx);
                }
            }));

        // Positioned, so it is drawn above the frosted backdrop.
        let controls = div().relative().flex().gap(px(space::S2));
        // The tall start page field has its buttons below the text; the
        // one-line chat field keeps everything in one row.
        let controls = if on_start_page {
            controls.flex_col().child(input).child(
                div()
                    .flex()
                    .gap(px(space::S2))
                    .child(attach)
                    .child(div().flex_1())
                    .child(voice)
                    .child(send),
            )
        } else {
            controls
                .items_end()
                .child(attach)
                .child(input.flex_1())
                .child(voice)
                .child(send)
        };

        div()
            .relative()
            .flex()
            .flex_col()
            .w_full()
            .max_w(px(COLUMN_WIDTH))
            .p(px(space::S3))
            .gap(px(space::S2))
            .bg(fill)
            .border_1()
            .border_color(edge)
            .rounded(px(radius::LG))
            .shadow(float_shadow(cx))
            .child(backdrop)
            .children(self.attachment_chips(cx))
            .child(controls)
    }
}
