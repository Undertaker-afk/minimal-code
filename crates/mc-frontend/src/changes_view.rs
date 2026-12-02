//! The Changes card in the transcript and the review panel right of the chat,
//! built on the component library's virtualized diff viewer.

use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

use gpui_kit::component::{
    Disableable as _, Icon, IconName, Selectable as _, Sizable as _,
    button::{Button, ButtonVariants},
    diff::{
        Diff, DiffChangeIndicator, DiffDecoration, DiffFile, DiffFileStatus, DiffGutterMarker, DiffHunkSeparator,
        DiffLineRange, DiffMode, DiffSide, DiffSpanHighlight, DiffState,
    },
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::changes::ChangedFile;
use crate::chat::{Chat, ChatId};
use crate::theme::{
    CHANGES_CHAT_MIN_WIDTH, CHANGES_PANEL_MIN_WIDTH, CODE_FONT_FAMILY, DIFF_WORD_OPACITY, FILE_CHIP_NAME_WIDTH,
    FILE_ROW_MAX_HEIGHT, Palette, control, palette, radius, space, text,
};
use crate::{App, attachments};

/// The card in the chat stays short; the panel has a chip for every file.
const CARD_FILE_CHIPS: usize = 6;

actions!(minimal_code, [CloseChanges]);

/// Marks the drag on the panel's left edge; `App::render` follows it.
pub struct ChangesEdge;

/// Without a context, so a focused field, menu or dialog handles Esc first.
pub fn bind_keys(cx: &mut gpui_kit::App) {
    cx.bind_keys([KeyBinding::new("escape", CloseChanges, None)]);
}

/// The open review panel. It lives in its chat, so switching or deleting chats
/// can never show it with another chat's changes.
pub struct ChangesPanel {
    diff: Entity<DiffState>,
    wrap: bool,
}

impl ChangesPanel {
    /// The session changed files while the panel is open.
    pub(crate) fn set_files(&self, files: &[ChangedFile], cx: &mut gpui_kit::App) {
        let previews: Vec<_> = files.iter().map(|file| file.preview.clone()).collect();
        self.diff.update(cx, |diff, cx| diff.set_files(previews, cx));
    }
}

// Lucide icons the component library's default set does not have. The shape
// alone tells the kinds of change apart.
const ADDED: &[u8] = include_bytes!("../assets/icons/square-plus.svg");
const MODIFIED: &[u8] = include_bytes!("../assets/icons/square-dot.svg");
const DELETED: &[u8] = include_bytes!("../assets/icons/square-minus.svg");
const RENAMED: &[u8] = include_bytes!("../assets/icons/square-arrow-right.svg");

fn status_icon(status: DiffFileStatus) -> (&'static [u8], &'static str) {
    match status {
        DiffFileStatus::Added => (ADDED, "Added"),
        DiffFileStatus::Deleted => (DELETED, "Deleted"),
        DiffFileStatus::Renamed => (RENAMED, "Renamed"),
        DiffFileStatus::Copied => (RENAMED, "Copied"),
        _ => (MODIFIED, "Modified"),
    }
}

/// The panel's width beside the chat: the `chosen` one, or half the page.
/// `None` when the page is too narrow for both and the panel takes all of it.
fn panel_width(page_width: f32, chosen: Option<f32>) -> Option<f32> {
    let largest = page_width - CHANGES_CHAT_MIN_WIDTH;
    (largest >= CHANGES_PANEL_MIN_WIDTH).then(|| {
        chosen
            .unwrap_or(page_width / 2.)
            .clamp(CHANGES_PANEL_MIN_WIDTH, largest)
    })
}

fn counts(added: usize, removed: usize, colors: &Palette) -> Div {
    div()
        .flex()
        .flex_shrink_0()
        .gap(px(space::S2))
        .child(div().text_color(colors.diff_added).child(format!("+{added}")))
        .child(div().text_color(colors.diff_removed).child(format!("−{removed}")))
}

/// All lines added and removed, including those a preview leaves out.
fn totals(files: &[ChangedFile], colors: &Palette) -> Div {
    let (added, removed) = files.iter().fold((0, 0), |(added, removed), file| {
        (added + file.added, removed + file.removed)
    });
    counts(added, removed, colors)
}

impl App {
    pub(crate) fn changes_card(&self, chat_id: ChatId, files: &[ChangedFile], cx: &mut Context<Self>) -> Div {
        let colors = palette(cx);
        // Only a session can restore files; it refuses while a run is active.
        let undo = self
            .chats
            .get(chat_id)
            .filter(|chat| chat.session.is_some())
            .map(|chat| {
                Button::new(SharedString::from(format!("undo-changes-{chat_id:?}")))
                    .ghost()
                    .h(px(control::ROW))
                    .label("Undo all")
                    .tooltip("Put these files back as they were before the agent changed them")
                    .disabled(chat.busy || chat.is_running())
                    .on_click(cx.listener(move |this, _, _, cx| this.undo_changes(chat_id, cx)))
            });
        let checks = self
            .chats
            .get(chat_id)
            .map(|chat| crate::run::checks(&chat.view.rows))
            .unwrap_or_default();
        let checks = (!checks.is_empty()).then(|| {
            div()
                .flex()
                .flex_col()
                .gap(px(space::S1))
                .min_w_0()
                .child(div().text_color(colors.text_muted).child("Checks"))
                .children(checks.into_iter().map(|check| {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(space::S2))
                        .min_w_0()
                        .child(
                            Icon::new(if check.passed {
                                IconName::Check
                            } else {
                                IconName::CircleX
                            })
                            .size(px(control::ICON))
                            .flex_shrink_0()
                            .text_color(if check.passed {
                                colors.text
                            } else {
                                colors.diff_removed
                            }),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_family(CODE_FONT_FAMILY)
                                .child(check.command),
                        )
                        .when(!check.passed, |row| {
                            row.child(div().flex_shrink_0().text_color(colors.diff_removed).child("failed"))
                        })
                }))
        });
        let noun = if files.len() == 1 { "file" } else { "files" };
        let (shown, left) = card_chips(files.len());
        let chips = div()
            .flex()
            .flex_wrap()
            .gap(px(space::S1))
            .min_w_0()
            .children(files.iter().take(shown).enumerate().map(|(index, file)| {
                let path = file.preview.path().clone();
                let id = SharedString::from(format!("card-file-{chat_id:?}-{index}"));
                file_chip(id, file, colors).on_click(
                    cx.listener(move |this, _, window, cx| this.open_changed_file(chat_id, &path, window, cx)),
                )
            }))
            // The panel lists every file.
            .children((left > 0).then(|| {
                Button::new(SharedString::from(format!("card-more-{chat_id:?}")))
                    .ghost()
                    .h(px(control::ROW))
                    .label(format!("{left} more"))
                    .on_click(cx.listener(move |this, _, window, cx| this.open_changes(chat_id, window, cx)))
            }));
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(space::S3))
            .p(px(space::S3))
            // A surface instead of a border: depth comes from the lighter step.
            .bg(colors.raised)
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
                            .child(format!("{} {noun} changed", files.len())),
                    )
                    .child(totals(files, colors)),
            )
            .child(chips)
            .children(checks)
            .child(
                Button::new(SharedString::from(format!("review-changes-{chat_id:?}")))
                    .outline()
                    .w_full()
                    .h(px(control::ROW))
                    .label("Review changes")
                    .on_click(cx.listener(move |this, _, window, cx| this.open_changes(chat_id, window, cx))),
            )
            .children(undo)
    }

    pub(crate) fn open_changes(&mut self, chat_id: ChatId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chat) = self
            .chats
            .active_mut()
            .filter(|chat| chat.id() == chat_id && !chat.changes.is_empty())
        else {
            return;
        };
        let panel = chat.changes_panel.get_or_insert_with(|| {
            let previews = chat.changes.iter().map(|file| file.preview.clone()).collect::<Vec<_>>();
            ChangesPanel {
                diff: cx.new(|cx| DiffState::new(previews, cx).with_inline_unit(None)),
                wrap: false,
            }
        });
        // Esc reaches the panel, and typing cannot go into a hidden field.
        let focus = panel.diff.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Opens the panel at this file, unfolded.
    fn open_changed_file(&mut self, chat_id: ChatId, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_changes(chat_id, window, cx);
        if let Some(panel) = self
            .chats
            .active()
            .filter(|chat| chat.id() == chat_id)
            .and_then(|chat| chat.changes_panel.as_ref())
        {
            panel.diff.update(cx, |diff, cx| {
                diff.set_file_collapsed(path, false, cx);
                diff.scroll_to_file(path, cx);
            });
        }
    }

    pub(crate) fn close_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .chats
            .active_mut()
            .and_then(|chat| chat.changes_panel.take())
            .is_some()
        {
            self.focus_prompt(window, cx);
        } else {
            cx.propagate();
        }
    }

    /// The open chat, with its review panel beside it or, on a narrow page,
    /// in its place.
    pub(crate) fn chat_with_changes(&self, chat: &Chat, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let Some(panel) = &chat.changes_panel else {
            return self.chat_page(chat, window, cx);
        };
        let page_width = f32::from(window.viewport_size().width) - self.sidebar_width(window) - space::S2;
        let width = panel_width(page_width, self.changes_width);
        // Switching chats or shrinking the window can hide the focused field.
        if width.is_none() && self.prompt.read(cx).focus_handle(cx).is_focused(window) {
            let focus = panel.diff.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
        }
        let chat_page = width.map(|_| {
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .child(self.chat_page(chat, window, cx))
        });
        let side = div()
            .h_full()
            .min_w_0()
            .map(|this| match width {
                Some(width) => this
                    .flex_shrink_0()
                    .w(px(width))
                    .border_l_1()
                    .border_color(palette(cx).border),
                None => this.w_full(),
            })
            .child(self.changes_panel(chat, panel, cx))
            .when(width.is_some(), |this| {
                this.relative().child(
                    div()
                        .id("changes-edge")
                        .absolute()
                        .top_0()
                        .left(px(-3.))
                        .h_full()
                        .w(px(6.))
                        .occlude()
                        .cursor_col_resize()
                        .hover(|style| style.bg(palette(cx).border_strong))
                        .on_drag(ChangesEdge, |_, _, _, cx| cx.new(|_| Empty)),
                )
            });
        div().flex().size_full().children(chat_page).child(side)
    }

    fn changes_panel(&self, chat: &Chat, panel: &ChangesPanel, cx: &mut Context<Self>) -> Div {
        let colors = palette(cx);
        let chat_id = chat.id();
        let mode = panel.diff.read(cx).mode();
        let wrap = panel.wrap;
        let mode_button = |id: &'static str, label: &'static str, value: DiffMode| {
            let state = panel.diff.clone();
            Button::new(id)
                .ghost()
                .h(px(control::ROW))
                .label(label)
                .selected(mode == value)
                .on_click(move |_, _, cx| state.update(cx, |state, cx| state.set_mode(value, cx)))
        };
        let header = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S1))
            .px(px(space::S3))
            .py(px(space::S2))
            .border_b_1()
            .border_color(colors.border)
            .text_size(px(text::SM))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .items_center()
                    .gap(px(space::S3))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Changes"))
                    .child(totals(&chat.changes, colors)),
            )
            .child(mode_button("diff-unified", "Unified", DiffMode::Unified))
            .child(mode_button("diff-split", "Split", DiffMode::Split))
            .child(
                Button::new("diff-wrap")
                    .ghost()
                    .h(px(control::ROW))
                    .label("Wrap")
                    .tooltip("Wrap long lines")
                    .selected(wrap)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(panel) = this
                            .chats
                            .active_mut()
                            .filter(|chat| chat.id() == chat_id)
                            .and_then(|chat| chat.changes_panel.as_mut())
                        {
                            panel.wrap = !wrap;
                            cx.notify();
                        }
                    })),
            )
            .child(
                Button::new("close-changes")
                    .ghost()
                    .size(px(control::ROW))
                    .icon(IconName::Close)
                    .tooltip("Close changes (Esc)")
                    .on_click(cx.listener(|this, _, window, cx| this.close_changes(window, cx))),
            );

        // With one file there is nowhere to jump. Many files scroll here, so
        // the diff keeps its room.
        let file_row = (chat.changes.len() > 1).then(|| {
            div()
                .id("changes-files")
                .flex()
                .flex_wrap()
                .flex_shrink_0()
                .gap(px(space::S1))
                .max_h(px(FILE_ROW_MAX_HEIGHT))
                .overflow_y_scroll()
                .px(px(space::S3))
                .py(px(space::S2))
                .border_b_1()
                .border_color(colors.border)
                .children(chat.changes.iter().enumerate().map(|(index, file)| {
                    let path = file.preview.path().clone();
                    file_chip(("panel-file", index), file, colors).on_click(
                        cx.listener(move |this, _, window, cx| this.open_changed_file(chat_id, &path, window, cx)),
                    )
                }))
        });

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(colors.background)
            .child(header)
            .children(file_row)
            .when(chat.changes.iter().any(|file| file.truncated), |this| {
                this.child(
                    div()
                        .px(px(space::S3))
                        .py(px(space::S2))
                        .text_size(px(text::XS))
                        .text_color(colors.text_muted)
                        .child("Large diff shortened for display. The line counts include every change."),
                )
            })
            .child(div().flex_1().min_h_0().min_w_0().child(diff_view(chat, panel, colors)))
    }
}

fn diff_view(chat: &Chat, panel: &ChangesPanel, colors: &'static Palette) -> Diff {
    let files = &chat.changes;
    let lines = || files.iter().flat_map(|file| &file.changed_lines);
    let full_counts: Rc<HashMap<SharedString, (usize, usize, bool)>> = Rc::new(
        files
            .iter()
            .map(|file| (file.preview.path().clone(), (file.added, file.removed, file.truncated)))
            .collect(),
    );
    let state = panel.diff.clone();
    Diff::new(&panel.diff)
        .soft_wrap(panel.wrap)
        .hunk_separator(DiffHunkSeparator::LineInfo)
        // The library tints with the theme's success and danger colors, which
        // are neutral in this app, so rows, words and signs are painted here.
        .change_background(false)
        .change_indicator(DiffChangeIndicator::None)
        .decorations(lines().map(|line| {
            let background = match line.side() {
                DiffSide::Original => colors.diff_removed_row,
                DiffSide::Modified => colors.diff_added_row,
            };
            DiffDecoration::new(DiffLineRange::new(
                line.path().clone(),
                line.side(),
                line.line(),
                line.line(),
            ))
            .with_background(background)
        }))
        .span_highlights(files.iter().flat_map(|file| &file.changed_words).map(|(line, range)| {
            let color = match line.side() {
                DiffSide::Original => colors.diff_removed,
                DiffSide::Modified => colors.diff_added,
            };
            DiffSpanHighlight::new(line.clone(), range.clone()).with_background(color.opacity(DIFF_WORD_OPACITY))
        }))
        .gutter_markers(
            lines()
                .enumerate()
                .map(|(index, line)| DiffGutterMarker::new(("diff-sign", index), line.clone())),
        )
        .render_gutter_marker(move |marker, _, _| {
            let (sign, color) = match marker.position().side() {
                DiffSide::Original => ("−", colors.diff_removed),
                DiffSide::Modified => ("+", colors.diff_added),
            };
            div().text_color(color).child(sign)
        })
        .render_header(move |file, _, _| {
            let counts = full_counts.get(file.path()).copied().unwrap_or_default();
            file_header(file, counts, state.clone(), colors)
        })
        // Code shows as typed: -> and => stay two characters.
        .font_features(FontFeatures::disable_ligatures())
        .border_0()
}

/// A renamed file shows both paths.
fn display_path(file: &DiffFile) -> SharedString {
    match (file.original_path(), file.modified_path()) {
        (Some(old), Some(new)) if old != new => format!("{old} → {new}").into(),
        _ => file.path().clone(),
    }
}

/// How many files get a chip in the card, and how many are left for "N more".
fn card_chips(files: usize) -> (usize, usize) {
    let shown = files.min(CARD_FILE_CHIPS);
    (shown, files - shown)
}

/// A changed file as a button: its name and counts, the path in the tooltip.
fn file_chip(id: impl Into<ElementId>, file: &ChangedFile, colors: &Palette) -> Button {
    let path = display_path(&file.preview);
    Button::new(id)
        .outline()
        .h(px(control::ROW))
        .max_w_full()
        .accessibility_label(format!("Show {path}, {} added, {} removed", file.added, file.removed))
        .tooltip(path)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(space::S2))
                .min_w_0()
                .text_size(px(text::SM))
                .child(
                    div()
                        .min_w_0()
                        .max_w(px(FILE_CHIP_NAME_WIDTH))
                        .truncate()
                        .child(attachments::file_name(Path::new(file.preview.path().as_ref()))),
                )
                .child(counts(file.added, file.removed, colors)),
        )
}

/// A file's row beside the library's chevron; all of it folds the file.
fn file_header(
    file: &DiffFile,
    (added, removed, truncated): (usize, usize, bool),
    state: Entity<DiffState>,
    colors: &Palette,
) -> Button {
    let path = file.path().clone();
    let name = display_path(file);
    let (icon, status) = status_icon(file.status());
    Button::new("toggle-file")
        .ghost()
        .w_full()
        .h(px(control::ROW))
        .tooltip(format!("{status}: {name}"))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(space::S2))
                .w_full()
                .min_w_0()
                .text_size(px(text::SM))
                .child(Icon::default().data(icon).small().text_color(colors.text_muted))
                .child(div().flex_1().min_w_0().truncate().child(name))
                .children(truncated.then(|| {
                    div()
                        .flex_shrink_0()
                        .text_size(px(text::XS))
                        .text_color(colors.text_muted)
                        .child("truncated")
                }))
                .child(counts(added, removed, colors)),
        )
        .on_click(move |_, _, cx| {
            state.update(cx, |state, cx| {
                let collapsed = state.is_file_collapsed(&path);
                state.set_file_collapsed(&path, !collapsed, cx);
            });
        })
}

#[cfg(test)]
mod tests {
    use super::{CARD_FILE_CHIPS, CHANGES_CHAT_MIN_WIDTH, CHANGES_PANEL_MIN_WIDTH, card_chips, panel_width};

    #[test]
    fn the_card_counts_the_files_without_a_chip() {
        assert_eq!(card_chips(1), (1, 0));
        assert_eq!(card_chips(CARD_FILE_CHIPS), (CARD_FILE_CHIPS, 0));
        assert_eq!(card_chips(CARD_FILE_CHIPS + 3), (CARD_FILE_CHIPS, 3));
    }

    #[test]
    fn panel_sits_beside_the_chat_only_when_both_fit() {
        let both = CHANGES_CHAT_MIN_WIDTH + CHANGES_PANEL_MIN_WIDTH;
        assert_eq!(panel_width(both - 1., None), None);
        assert_eq!(panel_width(both, None), Some(CHANGES_PANEL_MIN_WIDTH));
        assert_eq!(panel_width(1600., None), Some(800.));
        // The smallest window with the default sidebar has no room for both.
        let page = crate::MIN_WINDOW.0 - crate::sidebar_size::DEFAULT_WIDTH;
        assert_eq!(panel_width(page, None), None);
    }

    #[test]
    fn a_dragged_width_stays_between_the_panels_and_the_chats_minimum() {
        assert_eq!(panel_width(1600., Some(1000.)), Some(1000.));
        assert_eq!(panel_width(1600., Some(10.)), Some(CHANGES_PANEL_MIN_WIDTH));
        assert_eq!(panel_width(1600., Some(5000.)), Some(1600. - CHANGES_CHAT_MIN_WIDTH));
    }
}
