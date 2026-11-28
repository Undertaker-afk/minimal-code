//! Explicit command approval in the transcript. All answers stay in mock state.

use gpui_kit::component::{Icon, IconName, button::Button, scroll::ScrollableElement};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::App;
use crate::approval::{Approval, Decision};
use crate::chat::ChatId;
use crate::theme::{CODE_FONT_FAMILY, Palette, control, palette, radius, space, text};

fn detail(id: SharedString, label: &'static str, value: &str, colors: &Palette) -> Div {
    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(space::S2))
        .child(div().text_color(colors.text_muted).child(label))
        .child(
            // No byte/line cap, ellipsis or height cap: every character remains
            // available. Long lines scroll horizontally, with a scrollbar.
            div()
                .w_full()
                .min_w_0()
                .p(px(space::S3))
                .bg(colors.surface)
                .rounded(px(radius::SM))
                .font_family(CODE_FONT_FAMILY)
                .whitespace_nowrap()
                .child(value.to_owned())
                .overflow_x_scrollbar()
                .id(id),
        )
}

impl App {
    pub(crate) fn approval_card(
        &self,
        chat_id: ChatId,
        message_index: usize,
        request: &Approval,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = palette(cx);
        let id = format!("approval-{chat_id:?}-{message_index}");
        let label = match request.decision() {
            None => "Approval required",
            Some(Decision::Allowed) => "Allowed once",
            Some(Decision::Denied) => "Denied",
            Some(Decision::Stopped) => "Not approved — run stopped",
        };
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(space::S3))
            .p(px(space::S4))
            .border_1()
            .border_color(colors.border_strong)
            .rounded(px(radius::MD))
            .text_size(px(text::SM))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::S2))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(Icon::new(IconName::CircleAlert).size(px(control::ICON)))
                    .child(label),
            )
            .child("Tool: run · Run this command in the working folder below.")
            .child(detail(
                format!("{id}-command").into(),
                "Full command",
                &request.command,
                colors,
            ))
            .child(detail(
                format!("{id}-folder").into(),
                "Working folder",
                &request.working_folder,
                colors,
            ))
            .when(request.decision().is_none(), |this| {
                this.child("This request only.").child(
                    div()
                        .flex()
                        .gap(px(space::S3))
                        .child(
                            Button::new(SharedString::from(format!("{id}-deny")))
                                .outline()
                                .flex_1()
                                .h(px(control::ROW))
                                .icon(IconName::Ban)
                                .label("Deny")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.answer_approval(chat_id, message_index, Decision::Denied, cx);
                                })),
                        )
                        .child(
                            Button::new(SharedString::from(format!("{id}-allow")))
                                .outline()
                                .flex_1()
                                .h(px(control::ROW))
                                .icon(IconName::Check)
                                .label("Allow")
                                .tab_stop(false)
                                .tooltip("Click to allow this command once")
                                .on_click(cx.listener(move |this, event, _, cx| {
                                    // Kit buttons can synthesize keyboard clicks.
                                    // Approval requires an explicit pointer click/tap.
                                    if matches!(event, ClickEvent::Mouse(_) | ClickEvent::Touch(_)) {
                                        this.answer_approval(chat_id, message_index, Decision::Allowed, cx);
                                    }
                                })),
                        ),
                )
            })
            .child(
                div()
                    .text_size(px(text::XS))
                    .text_color(colors.text_muted)
                    .child("Mock data: nothing is executed."),
            )
    }

    fn answer_approval(&mut self, chat_id: ChatId, message_index: usize, decision: Decision, cx: &mut Context<Self>) {
        if self.chats.answer_approval(chat_id, message_index, decision) {
            cx.notify();
        }
    }
}
