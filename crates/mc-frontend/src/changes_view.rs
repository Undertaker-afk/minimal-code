//! A transcript entry and the component library's virtualized unified viewer.

use gpui_kit::component::{
    Disableable, IconName, WindowExt,
    button::{Button, ButtonVariants},
    diff::{Diff, DiffChangeIndicator, DiffDecoration, DiffGutterMarker, DiffLineRange, DiffSide, DiffState},
};
use gpui_kit::*;

use crate::App;
use crate::changes::ChangedFile;
use crate::chat::ChatId;
use crate::theme::{DIFF_DIALOG_HEIGHT, DIFF_DIALOG_MAX_WIDTH, color, control, radius, space, text};

impl App {
    pub(crate) fn changes_card(&self, chat_id: ChatId, files: &[ChangedFile], cx: &mut Context<Self>) -> Div {
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(space::S2))
            .p(px(space::S3))
            .border_1()
            .border_color(color::BORDER_STRONG)
            .rounded(px(radius::MD))
            .text_size(px(text::SM))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("Changes · {} files", files.len())),
                    )
                    .child(undo_button("undo-changes")),
            )
            .children(files.iter().enumerate().map(|(index, file)| {
                Button::new(SharedString::from(format!("changed-file-{chat_id:?}-{index}")))
                    .ghost()
                    .w_full()
                    .min_h(px(control::ROW))
                    .tooltip(format!("View diff: {}", file.preview.path()))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(space::S2))
                            .w_full()
                            .min_w_0()
                            .child(div().flex_1().min_w_0().truncate().child(file.preview.path().clone()))
                            .child(
                                div()
                                    .flex()
                                    .flex_shrink_0()
                                    .gap(px(space::S2))
                                    .child(div().text_color(color::DIFF_ADDED).child(format!("+{}", file.added)))
                                    .child(
                                        div()
                                            .text_color(color::DIFF_REMOVED)
                                            .child(format!("−{}", file.removed)),
                                    ),
                            ),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| this.open_changes(chat_id, index, window, cx)))
            }))
            .child(
                div()
                    .text_size(px(text::XS))
                    .text_color(color::TEXT_MUTED)
                    .child("Mock data only."),
            )
    }

    pub(crate) fn open_changes(
        &mut self,
        chat_id: ChatId,
        file_index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if window.has_active_dialog(cx) || self.chats.active_id() != Some(chat_id) {
            return;
        }
        let Some(chat) = self.chats.active().filter(|chat| !chat.changes.is_empty()) else {
            return;
        };
        let Some(file) = chat.changes.get(file_index) else {
            return;
        };
        let path = file.preview.path().clone();
        let previews = chat.changes.iter().map(|file| file.preview.clone()).collect::<Vec<_>>();
        let truncated = chat.changes.iter().any(|file| file.truncated);
        // GPUI's global success/danger colors are used by other controls.
        let lines: Vec<_> = chat
            .changes
            .iter()
            .flat_map(|file| file.changed_lines.iter().cloned())
            .collect();
        let state = cx.new(|cx| {
            DiffState::new(previews, cx)
                .with_context_lines(None)
                .with_inline_unit(None)
        });
        state.update(cx, |state, cx| state.scroll_to_file(&path, cx));
        window.open_dialog(cx, move |dialog, window, _| {
            let viewport = window.viewport_size();
            dialog
                .close_button(false)
                .title(
                    div().flex().items_center().justify_between().child("Changes").child(
                        Button::new("close-diff")
                            .ghost()
                            .size(px(control::ROW))
                            .icon(IconName::Close)
                            .tooltip("Close diff (Esc)")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
                )
                .width(px(
                    (f32::from(viewport.width) - space::S6 * 2.).min(DIFF_DIALOG_MAX_WIDTH)
                ))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(space::S2))
                        .w_full()
                        .min_w_0()
                        .h(px(f32::from(viewport.height) * DIFF_DIALOG_HEIGHT))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(space::S2))
                                .text_size(px(text::XS))
                                .text_color(color::TEXT_MUTED)
                                .child("Mock data only. Before (−) / after (+).")
                                .child(undo_button("undo-diff")),
                        )
                        .children(truncated.then(|| {
                            div()
                                .text_size(px(text::XS))
                                .text_color(color::TEXT_MUTED)
                                .child("Diff truncated for display. The Changes card shows full line counts.")
                        }))
                        .child(
                            div().flex_1().min_h_0().min_w_0().child(
                                Diff::new(&state)
                                    .syntax_highlight(false)
                                    .soft_wrap(false)
                                    .change_background(false)
                                    .change_indicator(DiffChangeIndicator::None)
                                    .decorations(lines.iter().map(|line| {
                                        let background = match line.side() {
                                            DiffSide::Original => color::DIFF_REMOVED_ROW,
                                            DiffSide::Modified => color::DIFF_ADDED_ROW,
                                        };
                                        DiffDecoration::new(DiffLineRange::new(
                                            line.path().clone(),
                                            line.side(),
                                            line.line(),
                                            line.line(),
                                        ))
                                        .with_background(background)
                                    }))
                                    .gutter_markers(
                                        lines.iter().enumerate().map(|(index, line)| {
                                            DiffGutterMarker::new(("diff-sign", index), line.clone())
                                        }),
                                    )
                                    .render_gutter_marker(|marker, _, _| {
                                        let (sign, color) = match marker.position().side() {
                                            DiffSide::Original => ("−", color::DIFF_REMOVED),
                                            DiffSide::Modified => ("+", color::DIFF_ADDED),
                                        };
                                        div().text_color(color).child(sign)
                                    }),
                            ),
                        ),
                )
        });
    }
}

fn undo_button(id: &'static str) -> Button {
    Button::new(id)
        .outline()
        .h(px(control::ROW))
        .icon(IconName::Undo)
        .label("Undo")
        .disabled(true)
        .tooltip("Undo needs the backend to be connected.")
}
