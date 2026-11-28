//! The sidebar: logo, the two main actions and the recent chats.

use gpui_kit::component::{
    Icon, IconName,
    kbd::Kbd,
    sidebar::{Sidebar, SidebarCollapsible, SidebarGroup, SidebarMenu, SidebarMenuItem},
};
use gpui_kit::*;

use crate::theme::{color, control, space, text};
use crate::{App, dot_matrix};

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
    pub(crate) fn sidebar(&self, width: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let logo = div()
            .px(px(space::S2))
            .pt(px(space::S2))
            .pb(px(space::S1))
            .child(dot_matrix::logo(LOGO_TEXT, LOGO_WIDTH, color::TEXT));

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
                )))
            .child(row(SidebarMenuItem::new("Settings")
                .icon(icon(IconName::Settings))
                .suffix(shortcut("ctrl-,"))
                .on_click(
                    cx.listener(|this, _, window, cx| this.open_settings(window, cx)),
                )));

        let active = self.chats.active_index();
        let recent: Vec<SidebarMenuItem> = self
            .chats
            .list()
            .iter()
            .enumerate()
            .rev()
            .map(|(index, chat)| {
                row(SidebarMenuItem::new(chat.title.clone())
                    .active(active == Some(index))
                    .on_click(cx.listener(move |this, _, window, cx| this.open_chat(index, window, cx))))
            })
            .collect();

        let mut groups = vec![SidebarGroup::new("").child(actions)];
        if !recent.is_empty() {
            groups.push(SidebarGroup::new("Recent chats").child(SidebarMenu::new().children(recent)));
        }

        Sidebar::new("sidebar")
            .w(px(width))
            .collapsible(SidebarCollapsible::None)
            .header(logo)
            .children(groups)
    }

    /// The sidebar with the edge that resizes it. Dragging it far to the left
    /// hides the sidebar; the drag itself is followed in `App::render`.
    pub(crate) fn resizable_sidebar(&self, width: f32, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .relative()
            .flex()
            .flex_shrink_0()
            .h_full()
            .child(self.sidebar(width, cx))
            .child(
                div()
                    .id("sidebar-edge")
                    .absolute()
                    .top_0()
                    .right(px(-3.))
                    .h_full()
                    .w(px(6.))
                    .cursor_col_resize()
                    .hover(|style| style.bg(color::BORDER_STRONG))
                    .on_drag(SidebarEdge, |_, _, _, cx| cx.new(|_| Empty)),
            )
    }
}
