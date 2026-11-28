//! Expandable tool calls and run outcomes within the chat transcript.

use gpui_kit::component::{
    Disableable, Icon, IconName,
    button::{Button, ButtonVariants},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::activity::Activity;
use crate::chat::Author;
use crate::run::{FinishReason, ToolCall, ToolState, bounded};
use crate::theme::{CODE_FONT_FAMILY, TOOL_OUTPUT_HEIGHT, color, control, radius, space, text};
use crate::{App, activity};

fn icon(name: IconName) -> Icon {
    Icon::new(name).size(px(control::ICON)).flex_shrink_0()
}

fn output(id: SharedString, value: &str) -> Stateful<Div> {
    div()
        .id(id)
        .w_full()
        .max_h(px(TOOL_OUTPUT_HEIGHT))
        .overflow_scroll()
        .p(px(space::S3))
        .bg(color::SURFACE)
        .rounded(px(radius::SM))
        .font_family(CODE_FONT_FAMILY)
        .text_size(px(text::SM))
        .whitespace_nowrap()
        .child(bounded(value))
}

impl App {
    pub(crate) fn tool_row(&self, message_index: usize, call: &ToolCall, millis: f32, cx: &mut Context<Self>) -> Div {
        let chat_index = self.chats.active_index().unwrap_or_default();
        let id = format!("tool-{chat_index}-{}", call.id);
        let (state_icon, label) = match call.state {
            ToolState::Running => (IconName::Loader, "Running"),
            ToolState::Succeeded => (IconName::Check, "Succeeded"),
            ToolState::Failed => (IconName::CircleX, "Failed"),
        };
        let status = div().flex().items_center().gap(px(space::S2)).flex_shrink_0();
        let status = if call.state == ToolState::Running {
            let kind = match call.name.as_str() {
                "edit" | "write" => Activity::Editing,
                "read" | "search" => Activity::Searching,
                _ => Activity::Thinking,
            };
            status.child(activity::indicator(kind, control::ICON, millis))
        } else {
            status.child(icon(state_icon))
        }
        .child(label);
        let header = Button::new(SharedString::from(id.clone()))
            .ghost()
            .w_full()
            .min_h(px(control::ROW))
            .rounded(px(radius::SM))
            .accessibility_label(format!(
                "{}: {}. {label}. {} details",
                call.name,
                call.summary,
                if call.expanded { "Collapse" } else { "Expand" }
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::S2))
                    .w_full()
                    .min_w_0()
                    .text_size(px(text::SM))
                    .child(icon(if call.expanded {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    }))
                    .child(
                        div()
                            .flex_shrink_0()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(call.name.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(color::TEXT_MUTED)
                            .child(call.summary.clone()),
                    )
                    .child(status),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.chats.active_index() == Some(chat_index)
                    && let Some(chat) = this.chats.active_mut()
                    && let Some(message) = chat.messages.get_mut(message_index)
                    && let Author::Tool(call) = &mut message.author
                {
                    call.expanded = !call.expanded;
                    cx.notify();
                }
            }));
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(space::S2))
            .child(header)
            .when(call.expanded, |this| {
                this.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(space::S2))
                        .px(px(space::S3))
                        .text_size(px(text::SM))
                        .child("Arguments")
                        .child(output(format!("{id}-args").into(), &call.arguments))
                        .child("Output")
                        .when(!call.output.is_empty(), |this| {
                            this.child(output(format!("{id}-output").into(), &call.output))
                        })
                        .when(call.output.is_empty(), |this| this.child("—"))
                        .children(
                            call.exit_code
                                .map(|code| div().font_family(CODE_FONT_FAMILY).child(format!("Exit code: {code}"))),
                        ),
                )
            })
    }
}

pub(crate) fn outcome_row(id: SharedString, reason: &FinishReason) -> Div {
    let state_icon = match reason {
        FinishReason::Done => IconName::CircleCheck,
        FinishReason::Interrupted => IconName::Square,
        FinishReason::Refused => IconName::Ban,
        _ => IconName::CircleAlert,
    };
    let detail = match reason {
        FinishReason::Error(detail) | FinishReason::NeedsUser(detail) => Some(detail),
        _ => None,
    };
    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(space::S2))
        .text_size(px(text::SM))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(space::S2))
                .min_h(px(control::ROW))
                .child(icon(state_icon))
                .child(reason.label())
                .when(reason.can_resume(), |this| {
                    this.child(
                        Button::new(id.clone())
                            .outline()
                            .h(px(control::ROW))
                            .icon(IconName::Play)
                            .label("Resume")
                            .disabled(true)
                            .tooltip("Resume needs the backend to be connected."),
                    )
                }),
        )
        .children(detail.map(|detail| output(format!("{id}-detail").into(), detail)))
}
