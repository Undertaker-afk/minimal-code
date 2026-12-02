//! Explicit command approval in the transcript, keyed by the backend's approval id.

use gpui_kit::component::{Icon, IconName, button::Button, scroll::ScrollableElement};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::App;
use crate::chat::ChatId;
use crate::theme::{CODE_FONT_FAMILY, Palette, control, palette, radius, space, text};
use mc_runtime::{ApprovalDecision, ApprovalId, ApprovalOutcome, ApprovalPrompt};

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

/// Whether a person clicked or tapped. The component can also report a keyboard
/// press on a focused button as a click; allowing a command is never done by
/// accident that way.
pub(crate) fn is_pointer_click(event: &ClickEvent) -> bool {
    matches!(event, ClickEvent::Mouse(_) | ClickEvent::Touch(_))
}

impl App {
    /// `mock`: the chat has no session, so nothing runs.
    pub(crate) fn approval_card(
        &self,
        chat_id: ChatId,
        request: &ApprovalPrompt,
        mock: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = palette(cx);
        let id = format!("approval-{chat_id:?}-{}", request.id);
        let approval = request.id;
        let pending = request.outcome.is_none();
        let label = match request.outcome {
            None => "Run this command?",
            Some(ApprovalOutcome::Allowed) => "Allowed once",
            Some(ApprovalOutcome::Denied) => "Denied",
            Some(ApprovalOutcome::Cancelled) => "Not approved — run stopped",
        };
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(space::S3))
            .p(px(space::S4))
            // Waiting: a raised surface with the strong border, so it is the
            // first thing the eye finds. Answered: just the surface.
            .when(pending, |d| {
                d.border_1().border_color(colors.border_strong).bg(colors.raised)
            })
            .when(!pending, |d| d.bg(colors.raised))
            .rounded(px(radius::MD))
            .text_size(px(text::SM))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::S2))
                    .when(pending, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .when(!pending, |d| {
                        d.font_weight(FontWeight::NORMAL).text_color(colors.text_muted)
                    })
                    .child(Icon::new(IconName::CircleAlert).size(px(control::ICON)))
                    .child(label)
                    .when(pending, |d| {
                        d.child(div().flex_1()).child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(space::S2))
                                .font_weight(FontWeight::NORMAL)
                                .child(div().size(px(7.)).rounded_full().bg(colors.warning))
                                .child("Waiting for you"),
                        )
                    }),
            )
            .child(detail(
                format!("{id}-command").into(),
                "Full command",
                &request.command,
                colors,
            ))
            // The model's own reason for the command, when it gave one. It is
            // its claim, not a check: the command above is what runs.
            .when_some(request.reason.clone(), |this, reason| {
                this.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(space::S1))
                        .child(div().text_color(colors.text_muted).child("Why"))
                        .child(div().w_full().min_w_0().child(reason)),
                )
            })
            .when(pending, |this| {
                this.child(detail(
                    format!("{id}-folder").into(),
                    "Working folder",
                    &request.cwd.display().to_string(),
                    colors,
                ))
            })
            .when(pending, |this| {
                this.child(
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
                                    this.answer_approval(chat_id, approval, ApprovalDecision::Deny, cx);
                                })),
                        )
                        .child(
                            Button::new(SharedString::from(format!("{id}-allow")))
                                .outline()
                                .flex_1()
                                .h(px(control::ROW))
                                .icon(IconName::Check)
                                .label("Allow once")
                                .tab_stop(false)
                                .tooltip("Click to allow this command once")
                                .on_click(cx.listener(move |this, event, _, cx| {
                                    // Kit buttons can synthesize keyboard clicks.
                                    // Approval requires an explicit pointer click/tap.
                                    if is_pointer_click(event) {
                                        this.answer_approval(chat_id, approval, ApprovalDecision::Allow, cx);
                                    }
                                })),
                        ),
                )
            })
            .when(mock, |this| {
                this.child(
                    div()
                        .text_size(px(text::XS))
                        .text_color(colors.text_muted)
                        .child("Mock data: nothing is executed."),
                )
            })
    }

    fn answer_approval(
        &mut self,
        chat_id: ChatId,
        approval: ApprovalId,
        decision: ApprovalDecision,
        cx: &mut Context<Self>,
    ) {
        if self.chats.answer_approval(chat_id, approval, decision) {
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::is_pointer_click;
    use gpui_kit::{ClickEvent, KeyboardClickEvent, MouseClickEvent, TouchClickEvent};

    #[test]
    fn only_a_pointer_can_allow_a_command_not_a_key() {
        assert!(is_pointer_click(&ClickEvent::Mouse(MouseClickEvent::default())));
        assert!(is_pointer_click(&ClickEvent::Touch(TouchClickEvent::default())));
        assert!(!is_pointer_click(&ClickEvent::Keyboard(KeyboardClickEvent::default())));
        assert!(!is_pointer_click(&ClickEvent::default()));
    }
}
