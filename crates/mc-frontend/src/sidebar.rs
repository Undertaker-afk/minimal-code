//! The sidebar: logo, the two main actions and chats grouped by project.

use gpui_kit::component::{
    Icon, IconName,
    button::{Button, ButtonCustomVariant, ButtonVariants},
    kbd::Kbd,
    menu::{ContextMenuExt, DropdownMenu, PopupMenu, PopupMenuItem},
    scroll::ScrollableElement,
    sidebar::{SidebarItem, SidebarMenu, SidebarMenuItem},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::chat::{Chat, ChatId, ProjectGroup};
use crate::theme::{control, palette, radius, space, text};
use crate::{App, attachments, dot_matrix};

pub const LOGO_TEXT: &str = "minimal code_";
/// The logo always has this size. Its 67 dot columns are exactly 2 apart, so
/// every dot lands on whole pixels, and it fits into the narrowest sidebar.
pub const LOGO_WIDTH: f32 = 134.;

/// What is being dragged while the sidebar's edge moves.
pub struct SidebarEdge;

/// A keyboard shortcut shown at the end of a row.
fn shortcut(keys: &'static str) -> impl Fn(&mut Window, &mut gpui_kit::App) -> Kbd {
    move |_, _| Kbd::new(Keystroke::parse(keys).expect("valid shortcut")).appearance(false)
}

fn icon(name: IconName) -> Icon {
    Icon::new(name).size(px(control::ICON))
}

/// A sidebar row, larger than the component's default so it is easy to hit.
fn row(item: SidebarMenuItem) -> SidebarMenuItem {
    // A minimum height, because the component sets its own fixed height.
    // The default side padding keeps icons in line with the logo and label.
    item.min_h(px(control::ROW)).text_size(px(text::BASE))
}

impl App {
    pub(crate) fn sidebar(&self, width: f32, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let logo = div()
            .px(px(space::S2))
            .pt(px(space::S2))
            .pb(px(space::S1))
            .child(dot_matrix::logo(LOGO_TEXT, LOGO_WIDTH, palette(cx).text));

        let actions = SidebarMenu::new()
            .child(row(SidebarMenuItem::new("New chat")
                .icon(icon(IconName::Plus))
                .suffix(shortcut("ctrl-n"))
                .on_click(cx.listener(|this, _, window, cx| this.new_chat(window, cx)))))
            .child(row(SidebarMenuItem::new("Search")
                .icon(icon(IconName::Search))
                .suffix(shortcut("ctrl-k"))
                .on_click(
                    cx.listener(|this, _, window, cx| this.open_palette(window, cx)),
                )));

        let actions = actions
            .flex_shrink_0()
            .render("sidebar-actions", window, cx)
            .into_any_element();
        // Pinned to the bottom, outside the scrolling chat list.
        let settings = SidebarMenu::new()
            .child(row(SidebarMenuItem::new("Settings")
                .icon(icon(IconName::Settings))
                .suffix(shortcut("ctrl-,"))
                .on_click(
                    cx.listener(|this, _, window, cx| this.open_settings(window, cx)),
                )))
            .flex_shrink_0()
            .render("sidebar-footer", window, cx)
            .into_any_element();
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
                    .children(
                        self.chats
                            .project_groups()
                            .into_iter()
                            .map(|group| self.project_group(group, cx)),
                    )
                    .overflow_y_scrollbar(),
            )
            .child(div().flex_shrink_0().pb(px(space::S3)).child(settings))
    }

    fn project_group(&self, group: ProjectGroup<'_>, cx: &mut Context<Self>) -> Div {
        let label = group.folder.map_or_else(|| "No project".into(), attachments::file_name);
        let path = group.folder.map(|path| path.to_string_lossy().into_owned());
        let folder = group.folder.map(ToOwned::to_owned);
        let group_id = SharedString::from(format!("project-{folder:?}"));
        let row_id = SharedString::from(format!("{group_id}-row"));
        let colors = palette(cx);
        let new_chat = folder.clone().map(|folder| {
            Button::new(SharedString::from(format!("{group_id}-new")))
                .ghost()
                .size(px(control::ROW))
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
            .h(px(control::ROW))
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
            .when(!group.collapsed, |this| {
                this.children(group.chats.into_iter().map(|chat| self.chat_row(chat, cx)))
            })
    }

    fn chat_row(&self, chat: &Chat, cx: &mut Context<Self>) -> AnyElement {
        let colors = palette(cx);
        let id = chat.id();
        let active = self.chats.active_id() == Some(id);
        let app = cx.entity();
        let context_owner = app.clone();
        div()
            .id(("chat-row", id.0))
            .flex()
            .min_w_0()
            .items_center()
            .rounded(px(radius::SM))
            // The row highlights as a whole, on hover as large as the open chat.
            .hover(|style| style.bg(colors.hover))
            .when(active, |this| this.bg(colors.hover))
            .child(
                Button::new(("open-chat", id.0))
                    // No highlight of its own, which would be smaller than the row.
                    .custom(
                        ButtonCustomVariant::new(cx)
                            .hover(transparent_black())
                            .active(transparent_black()),
                    )
                    .h(px(control::ROW))
                    .flex_1()
                    .min_w_0()
                    // Starts under the project's folder icon.
                    .pl(px(2. * space::S2 + control::ICON))
                    .pr(px(space::S2))
                    .accessibility_label(chat.title.clone())
                    .tooltip(chat.title.clone())
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .truncate()
                            .text_size(px(text::BASE))
                            .text_color(if active { colors.text } else { colors.text_muted })
                            .child(chat.sidebar_title()),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| this.open_chat(id, window, cx))),
            )
            .child(
                Button::new(("chat-actions", id.0))
                    .ghost()
                    .size(px(control::ROW))
                    .icon(IconName::Ellipsis)
                    .accessibility_label(format!("Actions for {}", chat.title))
                    .tooltip("Chat actions")
                    .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| chat_menu(menu, id, &app)),
            )
            .context_menu(move |menu, _, _| chat_menu(menu, id, &context_owner))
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

fn chat_menu(menu: PopupMenu, id: ChatId, owner: &Entity<App>) -> PopupMenu {
    let app = owner.clone();
    let delete_owner = owner.clone();
    menu.item(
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
