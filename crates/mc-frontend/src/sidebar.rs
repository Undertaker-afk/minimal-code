//! The sidebar: logo, the two main actions and chats grouped by project.

use std::path::PathBuf;
use std::time::SystemTime;

use gpui_kit::component::{
    Icon, IconName,
    button::{Button, ButtonCustomVariant, ButtonVariants},
    menu::{ContextMenuExt, DropdownMenu, PopupMenu, PopupMenuItem},
    scroll::ScrollableElement,
    sidebar::{SidebarItem, SidebarMenu, SidebarMenuItem},
    tooltip::Tooltip,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::chat::{Chat, ChatId, ChatStatus, PROJECT_CHAT_LIMIT, ProjectGroup};
use crate::theme::{control, palette, radius, space, text};
use crate::{App, attachments, dot_matrix, shortcuts};

/// Lucide's folder-plus; the component library's default icons do not have it.
const FOLDER_PLUS: &[u8] = include_bytes!("../assets/icons/folder-plus.svg");

pub const LOGO_TEXT: &str = "minimal code_";
/// The logo always has this size. Its 67 dot columns are exactly 2 apart, so
/// every dot lands on whole pixels, and it fits into the narrowest sidebar.
pub const LOGO_WIDTH: f32 = 134.;

/// What is being dragged while the sidebar's edge moves.
pub struct SidebarEdge;

/// A main entry whose keyboard shortcut shows while the pointer is on it.
fn hinted(id: &'static str, label: &'static str, keys: &'static str, entry: AnyElement) -> Stateful<Div> {
    let hint = SharedString::from(format!("{label} ({})", shortcuts::label(keys)));
    div()
        .id(id)
        .tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx))
        .child(entry)
}

/// How long ago, in the largest unit that fits.
fn age_label(then: SystemTime, now: SystemTime) -> String {
    // A clock that was set back counts as "now".
    let minutes = now.duration_since(then).unwrap_or_default().as_secs() / 60;
    match minutes {
        0 => "now".into(),
        1..60 => format!("{minutes}m"),
        60..1440 => format!("{}h", minutes / 60),
        _ => format!("{}d", minutes / 1440),
    }
}

/// What the row's tooltip and accessible name say about a chat. The rows show
/// no status icon for now.
fn status_name(status: ChatStatus) -> &'static str {
    match status {
        ChatStatus::WaitingForApproval => "Waiting for approval",
        ChatStatus::Running => "Running",
        ChatStatus::Failed => "Failed",
    }
}

/// The muted text at the end of a chat's row. A chat that waits for an
/// approval says so in place of its age, which keeps room for the title.
fn row_end(status: Option<ChatStatus>, updated: SystemTime, now: SystemTime) -> String {
    match status {
        Some(ChatStatus::WaitingForApproval) => "Approval".into(),
        _ => age_label(updated, now),
    }
}

/// The full title only if the row cut it, followed by the status.
fn tooltip_text(title: &str, shown: &str, status: Option<&str>) -> Option<String> {
    match (shown != title, status) {
        (true, Some(status)) => Some(format!("{title} — {status}")),
        (true, None) => Some(title.to_owned()),
        (false, status) => status.map(str::to_owned),
    }
}

fn icon(name: IconName) -> Icon {
    Icon::new(name).size(px(control::ICON))
}

/// A sidebar row, larger than the component's default so it is easy to hit.
fn row(item: SidebarMenuItem) -> SidebarMenuItem {
    // A minimum height, because the component sets its own fixed height.
    // The default side padding keeps icons in line with the logo and label.
    item.min_h(px(control::SIDEBAR_ROW)).text_size(px(text::BASE))
}

impl App {
    pub(crate) fn sidebar(&self, width: f32, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let logo = div()
            .px(px(space::S2))
            .pt(px(space::S2))
            .pb(px(space::S1))
            .child(dot_matrix::logo(LOGO_TEXT, LOGO_WIDTH, palette(cx).text));

        let new_chat = SidebarMenu::new()
            .child(row(SidebarMenuItem::new("New chat")
                .icon(icon(IconName::Plus))
                .on_click(cx.listener(|this, _, window, cx| this.new_chat(window, cx)))))
            .render("sidebar-new-chat", window, cx)
            .into_any_element();
        let new_project = Button::new("new-project")
            .ghost()
            .size(px(control::SIDEBAR_ROW))
            .icon(Icon::default().data(FOLDER_PLUS).size(px(control::ICON)))
            .accessibility_label("New project")
            .tooltip("New project")
            .on_click(cx.listener(|this, _, window, cx| this.new_project(window, cx)));
        let search = SidebarMenu::new()
            .child(row(SidebarMenuItem::new("Search")
                .icon(icon(IconName::Search))
                .on_click(
                    cx.listener(|this, _, window, cx| this.open_palette(window, cx)),
                )))
            .render("sidebar-search", window, cx)
            .into_any_element();
        let actions = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            // The gap the menu puts between its own rows.
            .gap(px(space::S2))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::S1))
                    .child(div().flex_1().min_w_0().child(hinted(
                        "hint-new-chat",
                        "New chat",
                        shortcuts::NEW_CHAT,
                        new_chat,
                    )))
                    .child(new_project),
            )
            .child(hinted("hint-search", "Search", shortcuts::SEARCH, search));
        // Pinned to the bottom, outside the scrolling chat list.
        let settings = SidebarMenu::new()
            .child(row(SidebarMenuItem::new("Settings")
                .icon(icon(IconName::Settings))
                .on_click(
                    cx.listener(|this, _, window, cx| this.open_settings(window, cx)),
                )))
            .flex_shrink_0()
            .render("sidebar-footer", window, cx)
            .into_any_element();
        let now = SystemTime::now();
        // Chats that need the person, or work right now, lead the list in
        // their own groups and leave their project until they are done.
        let attention = |status| {
            self.chats
                .project_groups()
                .into_iter()
                .flat_map(|group| group.chats)
                .chain(self.chats.pinned())
                .filter(|chat| self.shown_status(chat) == Some(status))
                .collect::<Vec<_>>()
        };
        let waiting = attention(ChatStatus::WaitingForApproval);
        let running = attention(ChatStatus::Running);
        let leads = |chat: &Chat| waiting.iter().chain(&running).any(|other| other.id() == chat.id());
        let mut groups = Vec::new();
        groups.extend(self.chat_group("Needs you", &waiting, true, now, window, cx));
        groups.extend(self.chat_group("Running", &running, true, now, window, cx));
        let pinned: Vec<_> = self.chats.pinned().filter(|chat| !leads(chat)).collect();
        groups.extend(self.chat_group("Pinned", &pinned, false, now, window, cx));
        for mut group in self.chats.project_groups() {
            let before = group.chats.len();
            group.chats.retain(|chat| !leads(chat));
            // A group without a folder exists only for its chats.
            if group.folder.is_none() && group.chats.is_empty() && before > 0 {
                continue;
            }
            groups.push(self.project_group(group, now, window, cx));
        }
        div()
            .w(px(width))
            .h_full()
            .flex()
            .flex_col()
            .px(px(space::S3))
            .pt(px(space::S3))
            .gap(px(space::S3))
            .child(logo)
            .child(
                div()
                    .id("sidebar")
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .gap(px(space::S3))
                    .pb(px(space::S3))
                    .child(actions)
                    .children(groups)
                    .overflow_y_scrollbar(),
            )
            .child(div().flex_shrink_0().pb(px(space::S3)).child(hinted(
                "hint-settings",
                "Settings",
                shortcuts::SETTINGS,
                settings,
            )))
    }

    /// A folder from the system dialog becomes a project, ready for its first chat.
    pub(crate) fn new_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        attachments::pick_folder("New project", window, cx, |this, folder, window, cx| {
            this.chats.add_project(folder.clone());
            this.new_chat_in_project(folder, window, cx);
        });
    }

    /// A named list of chats above the projects, absent while it is empty:
    /// the chats that wait for the person, those running, and the pinned ones.
    fn chat_group(
        &self,
        label: &'static str,
        chats: &[&Chat],
        detail: bool,
        now: SystemTime,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let rows: Vec<_> = chats
            .iter()
            .map(|chat| self.chat_row(chat, detail, now, window, cx))
            .collect();
        (!rows.is_empty()).then(|| {
            div()
                .flex()
                .flex_col()
                .flex_shrink_0()
                .min_w_0()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .h(px(control::SIDEBAR_ROW))
                        .px(px(space::S2))
                        .text_size(px(text::SM))
                        .text_color(palette(cx).text_muted)
                        .child(label),
                )
                .children(rows)
        })
    }

    fn project_group(
        &self,
        group: ProjectGroup<'_>,
        now: SystemTime,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let label = group.folder.map_or_else(|| "No project".into(), attachments::file_name);
        let path = group.folder.map(|path| path.to_string_lossy().into_owned());
        let folder = group.folder.map(ToOwned::to_owned);
        let group_id = SharedString::from(format!("project-{folder:?}"));
        let row_id = SharedString::from(format!("{group_id}-row"));
        let colors = palette(cx);
        let new_chat = folder.clone().map(|folder| {
            Button::new(SharedString::from(format!("{group_id}-new")))
                .ghost()
                .size(px(control::SIDEBAR_ROW))
                .icon(IconName::Plus)
                .accessibility_label(format!("New chat in {label}"))
                .tooltip("New chat in this project")
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.new_chat_in_project(folder.clone(), window, cx);
                }))
        });
        let toggle = Button::new(group_id)
            .custom(
                ButtonCustomVariant::new(cx)
                    .hover(transparent_black())
                    .active(transparent_black()),
            )
            .h(px(control::SIDEBAR_ROW))
            .flex_1()
            .min_w_0()
            .px(px(space::S2))
            .accessibility_label(format!(
                "{} {label}",
                if group.collapsed { "Expand" } else { "Collapse" }
            ))
            .when_some(path, Button::tooltip)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::S2))
                    .w_full()
                    .min_w_0()
                    .text_size(px(text::BASE))
                    .child(icon(if group.collapsed {
                        IconName::ChevronRight
                    } else {
                        IconName::ChevronDown
                    }))
                    .child(icon(IconName::Folder))
                    .child(div().min_w_0().truncate().child(label)),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.chats.toggle_project(folder.clone());
                cx.notify();
            }));

        let mut rows = Vec::new();
        let mut more = None;
        if !group.collapsed {
            let shown = group.shown(self.chats.active_id());
            // Nothing to offer when waiting chats already make the list whole.
            let hides = shown.len() < group.chats.len();
            for chat in shown {
                rows.push(self.chat_row(chat, false, now, window, cx));
            }
            if group.chats.len() > PROJECT_CHAT_LIMIT && (hides || group.show_all) {
                more = Some(show_more_row(group.folder.map(ToOwned::to_owned), group.show_all, cx));
            }
        }

        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .min_w_0()
            .child(
                div()
                    .id(row_id)
                    .flex()
                    .items_center()
                    .rounded(px(radius::SM))
                    .hover(|style| style.bg(colors.hover))
                    .child(toggle)
                    .children(new_chat),
            )
            .children(rows)
            .children(more)
    }

    /// `detail`: a second line says what the chat is at, and in which project.
    fn chat_row(
        &self,
        chat: &Chat,
        detail: bool,
        now: SystemTime,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = palette(cx);
        let id = chat.id();
        let pinned = chat.pinned;
        let active = self.chats.active_id() == Some(id);
        let app = cx.entity();
        let context_owner = app.clone();
        // Not a tab stop; it only tells whether the focus is inside the row.
        let row_focus = window
            .use_keyed_state(("chat-row-focus", id.0), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        let show_actions = active || row_focus.contains_focused(window, cx);
        let hover_group = SharedString::from(format!("chat-row-{}", id.0));
        let status = self.shown_status(chat);
        let detail = detail.then(|| {
            let project = chat.project_folder.as_deref().map(attachments::file_name);
            match (chat.attention_line(), project) {
                (Some(line), Some(project)) => format!("{line} · {project}"),
                (Some(line), None) => line,
                (None, Some(project)) => project.to_string(),
                (None, None) => String::new(),
            }
        });
        let has_detail = detail.is_some();
        let figure = has_detail
            .then(|| {
                let (figure, ink) = match status {
                    Some(ChatStatus::WaitingForApproval) => (crate::activity::Activity::Waiting, colors.warning),
                    Some(ChatStatus::Running) => (crate::activity::Activity::Thinking, colors.text_muted),
                    _ => return None,
                };
                Some(crate::activity::pulse(
                    SharedString::from(format!("sidebar-figure-{}-{figure:?}", id.0)),
                    figure,
                    control::ICON,
                    ink,
                    window,
                    cx,
                ))
            })
            .flatten();
        let row_end = row_end(status, chat.updated, now);
        let status_name = status.map(status_name);
        let accessibility_label = match status_name {
            Some(status) => format!("{}, {status}", chat.title),
            None => chat.title.clone(),
        };
        let title = StyledText::new(chat.sidebar_title());
        let shown_title = title.layout().clone();
        let full_title = chat.title.clone();
        div()
            .id(("chat-row", id.0))
            .track_focus(&row_focus)
            .group(hover_group.clone())
            .flex()
            .min_w_0()
            .items_center()
            .rounded(px(radius::SM))
            // The row highlights as a whole, on hover as large as the open chat.
            .hover(|style| style.bg(colors.hover))
            .when(active, |this| this.bg(colors.hover))
            .child(
                div()
                    .id(("chat-title", id.0))
                    .flex()
                    .flex_1()
                    .min_w_0()
                    // Built on hover, when the title has its layout. An empty
                    // view shows no tooltip.
                    .tooltip(
                        move |window, cx| match tooltip_text(&full_title, &shown_title.text(), status_name) {
                            Some(text) => Tooltip::new(text).build(window, cx),
                            None => cx.new(|_| Empty).into(),
                        },
                    )
                    .child(
                        Button::new(("open-chat", id.0))
                            // No highlight of its own, which would be smaller than the row.
                            .custom(
                                ButtonCustomVariant::new(cx)
                                    .hover(transparent_black())
                                    .active(transparent_black()),
                            )
                            .h(px(if detail.is_some() {
                                control::SIDEBAR_ROW_TWO_LINES
                            } else {
                                control::SIDEBAR_ROW
                            }))
                            .flex_1()
                            .min_w_0()
                            // The title starts under the project's name.
                            .px(px(space::S2))
                            .accessibility_label(accessibility_label)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(space::S2))
                                    .w_full()
                                    .min_w_0()
                                    // Empty, as wide as the folder icon above; a chat that
                                    // waits or works shows its figure there.
                                    .child(div().flex_shrink_0().size(px(control::ICON)).children(figure))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(px(text::BASE))
                                                    .text_color(if active { colors.text } else { colors.text_muted })
                                                    .child(title),
                                            )
                                            .children(detail.map(|line| {
                                                div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(px(text::XS))
                                                    .text_color(colors.text_muted)
                                                    .child(line)
                                            })),
                                    )
                                    // The second line already says it; the room goes to the text.
                                    .when(!has_detail, |this| {
                                        this.child(
                                            div()
                                                .flex_shrink_0()
                                                .text_size(px(text::XS))
                                                .text_color(colors.text_muted)
                                                .child(row_end),
                                        )
                                    }),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| this.open_chat(id, window, cx))),
                    ),
            )
            // Hidden by opacity, so its space stays and nothing moves.
            .child(
                div()
                    .flex_shrink_0()
                    .when(!show_actions, |this| {
                        this.opacity(0.).group_hover(hover_group, |style| style.opacity(1.))
                    })
                    .child(
                        Button::new(("chat-actions", id.0))
                            .ghost()
                            .size(px(control::SIDEBAR_ROW))
                            .icon(IconName::Ellipsis)
                            .accessibility_label(format!("Actions for {}", chat.title))
                            .tooltip("Chat actions")
                            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                                chat_menu(menu, id, pinned, &app)
                            }),
                    ),
            )
            .context_menu(move |menu, _, _| chat_menu(menu, id, pinned, &context_owner))
            .into_any_element()
    }

    /// The sidebar with the edge that resizes it. Dragging it far to the left
    /// hides the sidebar; the drag itself is followed in `App::render`.
    pub(crate) fn resizable_sidebar(
        &self,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .relative()
            .flex()
            .flex_shrink_0()
            .h_full()
            .child(self.sidebar(width, window, cx))
            .child(
                div()
                    .id("sidebar-edge")
                    .absolute()
                    .top_0()
                    .right(px(-3.))
                    .h_full()
                    .w(px(6.))
                    .cursor_col_resize()
                    .hover(|style| style.bg(palette(cx).border_strong))
                    .on_drag(SidebarEdge, |_, _, _, cx| cx.new(|_| Empty)),
            )
    }
}

/// "Show more" below a long project's chats, then "Show less".
fn show_more_row(folder: Option<PathBuf>, show_all: bool, cx: &mut Context<App>) -> Button {
    let label = if show_all { "Show less" } else { "Show more" };
    Button::new(SharedString::from(format!("project-more-{folder:?}")))
        .ghost()
        .w_full()
        .h(px(control::SIDEBAR_ROW))
        .px(px(space::S2))
        .accessibility_label(label)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(space::S2))
                .w_full()
                .text_size(px(text::BASE))
                .text_color(palette(cx).text_muted)
                // In line with the titles above.
                .child(div().flex_shrink_0().size(px(control::ICON)))
                .child(label),
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.chats.toggle_full_project(folder.clone());
            cx.notify();
        }))
}

fn chat_menu(menu: PopupMenu, id: ChatId, pinned: bool, owner: &Entity<App>) -> PopupMenu {
    let pin_owner = owner.clone();
    let app = owner.clone();
    let delete_owner = owner.clone();
    let pin_label = if pinned { "Unpin" } else { "Pin" };
    menu.item(
        PopupMenuItem::element(move |_, _| div().min_h(px(control::ROW)).flex().items_center().child(pin_label))
            .on_click(move |_, window, cx| {
                let app = pin_owner.clone();
                window.defer(cx, move |_, cx| {
                    app.update(cx, |this, cx| {
                        this.chats.toggle_pin(id);
                        cx.notify();
                    });
                });
            }),
    )
    .item(
        PopupMenuItem::element(|_, _| div().min_h(px(control::ROW)).flex().items_center().child("Rename")).on_click(
            move |_, window, cx| {
                let app = app.clone();
                window.defer(cx, move |window, cx| {
                    app.update(cx, |this, cx| this.rename_chat(id, window, cx));
                });
            },
        ),
    )
    .item(
        PopupMenuItem::element(|_, _| div().min_h(px(control::ROW)).flex().items_center().child("Delete")).on_click(
            move |_, window, cx| {
                let app = delete_owner.clone();
                window.defer(cx, move |window, cx| {
                    app.update(cx, |this, cx| this.confirm_delete_chat(id, window, cx));
                });
            },
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::{ChatStatus, age_label, row_end, tooltip_text};
    use std::time::{Duration, UNIX_EPOCH};

    #[test]
    fn ages_use_the_largest_whole_unit() {
        let then = UNIX_EPOCH + Duration::from_secs(1_000_000);
        for (seconds, label) in [
            (0, "now"),
            (59, "now"),
            (60, "1m"),
            (3_599, "59m"),
            (3_600, "1h"),
            (86_399, "23h"),
            (86_400, "1d"),
            (3 * 86_400, "3d"),
        ] {
            assert_eq!(age_label(then, then + Duration::from_secs(seconds)), label);
        }
        assert_eq!(age_label(then, UNIX_EPOCH), "now");
    }

    #[test]
    fn only_a_waiting_chat_replaces_its_age() {
        let now = UNIX_EPOCH + Duration::from_secs(300);
        assert_eq!(
            row_end(Some(ChatStatus::WaitingForApproval), UNIX_EPOCH, now),
            "Approval"
        );
        for status in [None, Some(ChatStatus::Running), Some(ChatStatus::Failed)] {
            assert_eq!(row_end(status, UNIX_EPOCH, now), "5m");
        }
    }

    #[test]
    fn the_title_is_only_repeated_when_it_was_cut() {
        assert_eq!(tooltip_text("Short", "Short", None), None);
        assert_eq!(
            tooltip_text("A long title", "A long…", None).as_deref(),
            Some("A long title")
        );
        assert_eq!(
            tooltip_text("Short", "Short", Some("Failed")).as_deref(),
            Some("Failed")
        );
        assert_eq!(
            tooltip_text("A long title", "A long…", Some("Running")).as_deref(),
            Some("A long title — Running")
        );
    }
}
