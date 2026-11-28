//! A transcript entry and the component library's virtualized unified viewer.

use gpui_kit::component::{
    Disableable, IconName, WindowExt,
    button::{Button, ButtonVariants},
    diff::{Diff, DiffState},
};
use gpui_kit::*;

use crate::App;
use crate::changes::ChangedFile;
use crate::theme::{DIFF_DIALOG_HEIGHT, DIFF_DIALOG_MAX_WIDTH, color, control, radius, space, text};

impl App {
    pub(crate) fn changes_card(&self, files: &[ChangedFile], cx: &mut Context<Self>) -> Div {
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
                Button::new(SharedString::from(format!("changed-file-{index}")))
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
                                    .flex_shrink_0()
                                    .child(format!("+{} −{}", file.added, file.removed)),
                            ),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| this.open_changes(index, window, cx)))
            }))
            .child(
                div()
                    .text_size(px(text::XS))
                    .text_color(color::TEXT_MUTED)
                    .child("Mock data only."),
            )
    }

    pub(crate) fn open_changes(&mut self, file_index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) {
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
                                    // Syntect is available, but colored syntax would
                                    // violate this app's monochrome design.
                                    .syntax_highlight(false)
                                    .soft_wrap(false),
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
