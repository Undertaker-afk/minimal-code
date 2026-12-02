//! Expandable tool calls and run outcomes within the chat transcript.

use std::time::{Duration, SystemTime};

use gpui_kit::component::{
    Icon, IconName,
    button::{Button, ButtonCustomVariant, ButtonVariants},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::activity::Activity;
use crate::chat::{Chat, ChatId};
use crate::run::{
    ToolKind, bounded, can_resume, end_time, finish_label, is_running, split_path, summary, work_summary,
};
use crate::theme::{CODE_FONT_FAMILY, COPIED_MS, Palette, TOOL_OUTPUT_HEIGHT, control, palette, radius, space, text};
use crate::{App, activity};
use mc_runtime::{DisplayRow, FinishReason, ToolRow, ToolRowState};

/// Copies `value` and shows a check mark for a moment. Always visible and
/// reachable with Tab, not only on hover.
pub(crate) fn copy_button(
    id: SharedString,
    value: SharedString,
    label: Option<&'static str>,
    name: &'static str,
    window: &mut Window,
    cx: &mut gpui_kit::App,
) -> Button {
    let copied = window.use_keyed_state(SharedString::from(format!("{id}-copied")), cx, |_, _| (0u64, false));
    let (_click, done) = *copied.read(cx);
    Button::new(id)
        .ghost()
        .h(px(control::ROW))
        .min_w(px(control::ROW))
        .rounded(px(radius::SM))
        .accessibility_label(if done { "Copied" } else { name })
        .tooltip(name)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(space::S2))
                .text_size(px(text::SM))
                .text_color(palette(cx).text_muted)
                .child(icon(if done { IconName::Check } else { IconName::Copy }))
                .children(label),
        )
        .on_click(move |_, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(value.to_string()));
            let click = copied.update(cx, |copied, cx| {
                copied.0 += 1;
                copied.1 = true;
                cx.notify();
                copied.0
            });
            let copied = copied.clone();
            cx.spawn(async move |cx| {
                cx.background_executor().timer(Duration::from_millis(COPIED_MS)).await;
                copied.update(cx, |copied, cx| {
                    if copied.0 == click {
                        copied.1 = false;
                        cx.notify();
                    }
                });
            })
            .detach();
        })
}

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
        rows: &[DisplayRow],
        live_offset: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let chat_id = chat.id();
        let calls = rows.iter().filter_map(|row| match row {
            DisplayRow::Tool(call) => Some(call),
            _ => None,
        });
        let first_id = &calls.clone().next()?.call_id;
        let expanded = chat.expanded_tool_groups.contains(first_id);
        let colors = palette(cx);
        let line = ButtonCustomVariant::new(cx)
            .color(colors.raised)
            .foreground(colors.text)
            .hover(colors.hover)
            .active(colors.hover);
        let summary = work_summary(calls.clone()).map(|summary| {
            let first_id = first_id.clone();
            Button::new(SharedString::from(format!("tool-summary-{chat_id:?}-{first_id}")))
                .custom(line)
                .w_full()
                .min_h(px(control::LINE))
                .rounded(px(radius::SM))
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
                        .text_color(colors.text_muted)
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
                ToolRowState::Streaming | ToolRowState::Running => live_offset == Some(*offset),
                ToolRowState::Failed => true,
                ToolRowState::Succeeded => expanded,
            })
            .peekable();
        if summary.is_none() && visible.peek().is_none() {
            return None;
        }
        // One card holds the whole group: the summary on top, then one line per
        // call. The lines share the card's surface and light up on hover.
        Some(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .p(px(space::S1))
                .bg(colors.raised)
                .rounded(px(radius::MD))
                .children(summary)
                .children(visible.map(|(_, call)| {
                    let expanded = chat.expanded_tools.contains(&call.call_id);
                    self.tool_row(chat_id, call, expanded, window, cx)
                })),
        )
    }

    fn tool_row(
        &self,
        chat_id: ChatId,
        call: &ToolRow,
        expanded: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = palette(cx);
        let call_id = call.call_id.clone();
        let id = format!("tool-{chat_id:?}-{}", call.call_id);
        let kind = ToolKind::from_name(&call.name);
        let (running_label, activity_kind) = kind.running();
        let running = is_running(call);
        let failed = call.state == ToolRowState::Failed;
        let verb = if running { running_label } else { kind.label() };
        let target = summary(&call.name, &call.arguments);
        let description = if kind == ToolKind::Other {
            format!("{} {target}", call.name)
        } else {
            target.clone()
        };
        let pulse = running.then(|| {
            activity::pulse(
                format!("{id}-pulse"),
                activity_kind,
                control::ICON,
                colors.text,
                window,
                cx,
            )
        });
        // Files show their name bright and the folder muted; paths and commands in code type.
        let target_view = match kind {
            ToolKind::Read | ToolKind::Edit => {
                let (name, folder) = split_path(&target);
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::S2))
                    .flex_1()
                    .min_w_0()
                    .font_family(CODE_FONT_FAMILY)
                    .child(div().min_w_0().truncate().child(name.to_owned()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(colors.text_muted)
                            .child(folder.to_owned()),
                    )
            }
            ToolKind::Run | ToolKind::Search => div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_family(CODE_FONT_FAMILY)
                .text_color(colors.text_muted)
                .child(description.clone()),
            _ => div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(colors.text_muted)
                .child(description.clone()),
        };
        let card = ButtonCustomVariant::new(cx)
            .color(colors.raised)
            .foreground(colors.text)
            .hover(colors.hover)
            .active(colors.hover);
        let header = Button::new(SharedString::from(id.clone()))
            .custom(card)
            .w_full()
            .min_h(px(control::LINE))
            .rounded(px(radius::SM))
            .accessibility_label(format!(
                "{verb} {description}. {}{} details",
                if failed { "Failed. " } else { "" },
                if expanded { "Collapse" } else { "Expand" }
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
                    .child(div().flex_shrink_0().font_weight(FontWeight::MEDIUM).child(verb))
                    .child(target_view)
                    .when(failed, |this| {
                        this.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(space::S2))
                                .flex_shrink_0()
                                .child(icon(IconName::CircleX))
                                .child("Failed"),
                        )
                    })
                    .when(!running, |this| {
                        this.child(div().text_color(colors.text_muted).child(icon(disclosure(expanded))))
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
            .when(expanded, |this| {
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
                        .child(div().flex().items_center().justify_between().child("Output").when(
                            !call.output.is_empty(),
                            |this| {
                                // The full output, not the shortened view.
                                this.child(copy_button(
                                    format!("{id}-copy").into(),
                                    call.output.clone().into(),
                                    Some("Copy output"),
                                    "Copy output",
                                    window,
                                    cx,
                                ))
                            },
                        ))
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

/// A thin rule across the column with how and when the run ended.
pub(crate) type ResumeClick = Box<dyn Fn(&ClickEvent, &mut Window, &mut gpui_kit::App)>;

/// `resume` continues the run; only the latest outcome of an idle session has one.
pub(crate) fn outcome_row(
    id: SharedString,
    reason: &FinishReason,
    ended: SystemTime,
    resume: Option<ResumeClick>,
    colors: &Palette,
) -> Div {
    let rule = || {
        div()
            .flex_1()
            .min_w(px(space::S6))
            .border_t_1()
            .border_color(colors.border)
    };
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
        .text_color(colors.text_muted)
        .text_size(px(text::SM))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(space::S3))
                .min_h(px(control::ROW))
                .child(rule())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(space::S2))
                        .min_w_0()
                        .child(icon(state_icon))
                        .child(format!(
                            "{} · {}",
                            finish_label(reason),
                            end_time(ended, SystemTime::now())
                        )),
                )
                .children(resume.filter(|_| can_resume(reason)).map(|resume| {
                    Button::new(id.clone())
                        .outline()
                        .h(px(control::ROW))
                        .icon(IconName::Play)
                        .label("Resume")
                        .on_click(move |event, window, cx| resume(event, window, cx))
                }))
                .child(rule()),
        )
        .children(detail.map(|detail| output(format!("{id}-detail").into(), detail, colors)))
}

/// A note from the backend inside a run, such as a guard, a budget warning or an error.
pub(crate) fn notice_row(text: String, colors: &Palette) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(space::S2))
        .min_h(px(control::ROW))
        .min_w_0()
        .text_size(px(text::SM))
        .text_color(colors.text_muted)
        .child(icon(IconName::Info))
        .child(div().min_w_0().child(text))
}
