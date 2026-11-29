//! Expandable tool calls and run outcomes within the chat transcript.

use gpui_kit::component::{
    Disableable, Icon, IconName,
    button::{Button, ButtonVariants},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::activity::Activity;
use crate::chat::{Author, Chat, ChatId, Message};
use crate::run::{FinishReason, ToolCall, ToolKind, ToolState, bounded, work_summary};
use crate::theme::{CODE_FONT_FAMILY, Palette, TOOL_OUTPUT_HEIGHT, control, palette, radius, space, text};
use crate::{App, activity};

fn icon(name: IconName) -> Icon {
    Icon::new(name).size(px(control::ICON)).flex_shrink_0()
}

fn output(id: SharedString, value: &str, colors: &Palette) -> Stateful<Div> {
    div()
        .id(id)
        .w_full()
        .max_h(px(TOOL_OUTPUT_HEIGHT))
        .overflow_scroll()
        .p(px(space::S3))
        .bg(colors.surface)
        .rounded(px(radius::SM))
        .font_family(CODE_FONT_FAMILY)
        .text_size(px(text::SM))
        .whitespace_nowrap()
        .child(bounded(value))
}

impl App {
    pub(crate) fn tool_group(
        &self,
        chat: &Chat,
        messages: &[Message],
        live_offset: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let chat_id = chat.id();
        let calls = messages.iter().map(|message| match &message.author {
            Author::Tool(call) => call,
            _ => unreachable!("tool group contains only tools"),
        });
        let first_id = &calls.clone().next()?.id;
        let expanded = chat.expanded_tool_groups.contains(first_id);
        let summary = work_summary(calls.clone()).map(|summary| {
            let first_id = first_id.clone();
            Button::new(SharedString::from(format!("tool-summary-{chat_id:?}-{first_id}")))
                .ghost()
                .w_full()
                .min_h(px(control::ROW))
                .accessibility_label(format!(
                    "{summary}. {} tool calls",
                    if expanded { "Hide" } else { "Show" }
                ))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(space::S2))
                        .w_full()
                        .text_size(px(text::SM))
                        .text_color(palette(cx).text_muted)
                        .child(icon(disclosure(expanded)))
                        .child(summary),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.chats.toggle_tool_group(chat_id, &first_id) {
                        cx.notify();
                    }
                }))
        });
        let mut visible = calls
            .enumerate()
            .filter(|(offset, call)| match call.state {
                ToolState::Running => live_offset == Some(*offset),
                ToolState::Failed => true,
                ToolState::Succeeded => expanded,
            })
            .peekable();
        if summary.is_none() && visible.peek().is_none() {
            return None;
        }
        Some(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .children(summary)
                .children(visible.map(|(_, call)| self.tool_row(chat_id, call, window, cx))),
        )
    }

    fn tool_row(&self, chat_id: ChatId, call: &ToolCall, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let colors = palette(cx);
        let call_id = call.id.clone();
        let id = format!("tool-{chat_id:?}-{}", call.id);
        let kind = ToolKind::from_name(&call.name);
        let (running_label, activity_kind) = kind.running();
        let verb = if call.state == ToolState::Running {
            running_label
        } else {
            kind.label()
        };
        let description = if kind == ToolKind::Other {
            format!("{} {}", call.name, call.summary)
        } else {
            call.summary.clone()
        };
        let pulse = (call.state == ToolState::Running).then(|| {
            activity::pulse(
                format!("{id}-pulse"),
                activity_kind,
                control::ICON,
                colors.text,
                window,
                cx,
            )
        });
        let header = Button::new(SharedString::from(id.clone()))
            .ghost()
            .w_full()
            .min_h(px(control::ROW))
            .rounded(px(radius::SM))
            .accessibility_label(format!(
                "{verb} {description}. {}{} details",
                if call.state == ToolState::Failed {
                    "Failed. "
                } else {
                    ""
                },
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
                    .children(pulse)
                    .when(call.state != ToolState::Running, |this| {
                        this.child(icon(disclosure(call.expanded)))
                    })
                    .child(div().flex_shrink_0().font_weight(FontWeight::SEMIBOLD).child(verb))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(colors.text_muted)
                            .child(description),
                    )
                    .when(call.state == ToolState::Failed, |this| {
                        this.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(space::S2))
                                .flex_shrink_0()
                                .child(icon(IconName::CircleX))
                                .child("Failed"),
                        )
                    }),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.chats.toggle_tool(chat_id, &call_id) {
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
                        .child(output(format!("{id}-args").into(), &call.arguments, colors))
                        .child("Output")
                        .when(!call.output.is_empty(), |this| {
                            this.child(output(format!("{id}-output").into(), &call.output, colors))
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

fn disclosure(expanded: bool) -> IconName {
    if expanded {
        IconName::ChevronDown
    } else {
        IconName::ChevronRight
    }
}

pub(crate) fn activity_line(
    id: SharedString,
    kind: Activity,
    label: String,
    window: &mut Window,
    cx: &mut gpui_kit::App,
) -> Div {
    let colors = palette(cx);
    div()
        .flex()
        .items_center()
        .gap(px(space::S2))
        .min_h(px(control::ROW))
        .text_size(px(text::SM))
        .text_color(colors.text_muted)
        .child(activity::pulse(id, kind, control::ICON, colors.text, window, cx))
        .child(label)
}

pub(crate) fn outcome_row(id: SharedString, reason: &FinishReason, colors: &Palette) -> Div {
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
        .border_t_1()
        .border_color(colors.border)
        .text_color(colors.text_muted)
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
        .children(detail.map(|detail| output(format!("{id}-detail").into(), detail, colors)))
}
