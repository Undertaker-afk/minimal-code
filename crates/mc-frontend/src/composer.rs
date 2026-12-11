//! The input field: a rounded pane of frosted glass with a shadow.
//! On the start page it sits in the middle; in a chat it floats over the
//! messages, which scroll on behind it.

use gpui_kit::component::{
    Disableable, Icon, IconName,
    button::{Button, ButtonVariants},
    input::Textarea,
    popover::Popover,
};
use gpui_kit::*;

use crate::theme::{DRAWER_TINT_OPACITY, control, palette, radius, space, text};
use crate::{App, attachments, backdrop};

/// The widest the input field and the messages get.
pub const COLUMN_WIDTH: f32 = 720.;
/// Gap between the floating input field and the window's bottom edge.
pub const FLOAT_GAP: f32 = space::S4;

impl App {
    pub(crate) fn composer(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let draft = self.chats.draft();
        let is_empty =
            self.prompt.read(cx).value().trim().is_empty() && draft.attachments.is_empty() && draft.images.is_empty();
        let is_focused = self.prompt.focus_handle(cx).is_focused(window);
        let target = self.chats.active_id();
        let on_start_page = target.is_none();
        let running = self.chats.active().is_some_and(|chat| chat.is_running());

        let colors = palette(cx);
        let edge = if is_focused {
            colors.border_strong
        } else {
            colors.border
        };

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
        let planning = self.chats.mode() == mc_runtime::Mode::Plan;
        let mode = Button::new("mode")
            .outline()
            .h(px(control::ROUND_SMALL))
            .rounded(px(radius::FULL))
            .px(px(space::S3))
            .label(if planning { "Plan" } else { "Build" })
            .tooltip(if planning {
                "Plan: the agent only reads. Click to let it build."
            } else {
                "Build: the agent may edit files and ask to run commands. Click to plan only."
            })
            .disabled(running)
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.chats.active_id() != target {
                    return;
                }
                match this.chats.toggle_mode() {
                    Ok(()) => cx.notify(),
                    Err(error) => {
                        if let Some(id) = target {
                            this.session_notice(id, &format!("The mode did not change: {error}"), cx);
                        }
                    }
                }
            }));
        let level = self.effort.read(cx).level;
        let picker = self.effort.clone();
        let effort = Popover::new("effort")
            // Above the button, as the field often sits at the bottom edge.
            .anchor(Anchor::BottomRight)
            .trigger(
                Button::new("effort-trigger")
                    .outline()
                    .h(px(control::ROUND_SMALL))
                    .rounded(px(radius::FULL))
                    .px(px(space::S3))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(space::S2))
                            .child(div().size(px(8.)).rounded(px(2.)).bg(level.color(cx)))
                            .child(level.label())
                            .child(Icon::new(IconName::ChevronUp).size(px(text::BASE))),
                    )
                    .tooltip("Effort: how hard the model thinks, from the next message on"),
            )
            .content(move |_, _, _| picker.clone());
        let app = cx.entity().downgrade();
        let input = div().min_w_0().px(px(space::S1)).child(
            Textarea::new(&self.prompt)
                .appearance(false)
                .text_size(px(text::INPUT))
                // Files and pictures become attachments; text pastes as usual.
                .on_paste(move |item, window, cx| {
                    app.update(cx, |this, cx| this.paste_attachments(item, window, cx))
                        .unwrap_or(false)
                }),
        );
        let send = Button::new("send")
            .primary()
            .rounded(px(radius::FULL))
            .size(px(control::ROUND_SMALL))
            .icon(if running { IconName::Square } else { IconName::ArrowUp })
            .tooltip(if running {
                "Stop run".to_owned()
            } else {
                format!("Send ({})", self.send_key.label())
            })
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
                    .child(mode)
                    .child(effort)
                    .child(div().flex_1())
                    .child(send),
            )
        } else {
            controls
                .items_end()
                .child(attach)
                .child(input.flex_1())
                .child(mode)
                .child(effort)
                .child(send)
        };

        // The same frosted glass on both pages.
        backdrop::surface(radius::LG, cx)
            .flex()
            .flex_col()
            .w_full()
            .max_w(px(COLUMN_WIDTH))
            .p(px(space::S3))
            .gap(px(space::S2))
            .border_color(edge)
            .children(self.attachment_chips(cx))
            .child(controls)
            .children(on_start_page.then(|| self.project_drawer(cx)))
    }

    /// The start page's project choice: a drawer along the input field's bottom
    /// edge, on the same glass.
    fn project_drawer(&self, cx: &mut Context<Self>) -> Div {
        let colors = palette(cx);
        let folder = self.chats.new_project_folder.as_deref();
        let label = folder.map_or_else(|| "Choose project folder".into(), attachments::file_name);
        let tooltip = folder.map_or_else(
            || "Choose project folder".into(),
            |path| path.to_string_lossy().into_owned(),
        );
        div()
            .relative()
            .flex()
            // Out to the pane's border, past its padding.
            .mx(px(-space::S3))
            .mb(px(-space::S3))
            .mt(px(space::S1))
            .px(px(space::S2))
            .py(px(space::S1))
            .border_t_1()
            .border_color(colors.border)
            .rounded_b(px(radius::LG - backdrop::EDGE))
            .bg(colors.surface.opacity(DRAWER_TINT_OPACITY))
            .child(
                Button::new("choose-project-folder")
                    .custom(backdrop::glass_button(cx))
                    .max_w_full()
                    .h(px(control::ROW))
                    .px(px(space::S3))
                    .rounded(px(radius::FULL))
                    .icon(IconName::Folder)
                    .label(label)
                    .tooltip(tooltip)
                    .on_click(cx.listener(|this, _, window, cx| this.pick_project_folder(window, cx))),
            )
    }
}
