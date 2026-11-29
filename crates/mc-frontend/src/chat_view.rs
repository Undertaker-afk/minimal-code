//! The two pages next to the sidebar: the start page and an open chat.

use gpui_kit::component::{
    IconName,
    button::{Button, ButtonVariants as _},
    clipboard::Clipboard,
    scroll::Scrollbar,
    text::TextView,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::App;
use crate::attachments;
use crate::backdrop;
use crate::chat::{Author, Chat, Message};
use crate::composer::{COLUMN_WIDTH, FLOAT_GAP};
use crate::theme::{control, palette, radius, space, text};

const HEADLINE: &str = "What should we work on?";
/// Scrolled further up than this, the button to jump down appears.
const JUMP_AFTER: f32 = 80.;

/// A web address. Anything else, such as a local file or an app's own scheme,
/// could start a program when handed to the system.
fn is_web_link(url: &str) -> bool {
    url.split_once("://")
        .is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
}

fn is_scrolled_up(scroll: &ScrollHandle) -> bool {
    // The offset grows negative while scrolling down.
    scroll.max_offset().y + scroll.offset().y > px(JUMP_AFTER)
}

impl App {
    pub(crate) fn start_page(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        // As large as the page allows.
        let page_width = f32::from(window.viewport_size().width) - self.sidebar_width(window) - space::S2;
        let font_size = (page_width / 18.).clamp(text::HEADLINE.0, text::HEADLINE.1);
        let headline = div()
            .w_full()
            .mb(px(space::S4))
            .text_center()
            .text_size(px(font_size))
            .line_height(relative(1.1))
            .font_weight(FontWeight::BOLD)
            .child(HEADLINE);

        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(space::S4))
            .px(px(space::S6))
            // The animated dots belong to the start page only.
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .child(self.dot_field.clone()),
            )
            .child(headline)
            .child(self.composer(window, cx))
            .child({
                let folder = self.chats.new_project_folder.as_ref();
                let button = Button::new("choose-project-folder")
                    .custom(backdrop::glass_button(cx))
                    .icon(IconName::Folder)
                    .rounded(px(radius::FULL))
                    .px(px(space::S4))
                    .h(px(control::ROW - 2. * backdrop::EDGE))
                    .label(
                        folder
                            .map(|path| attachments::file_name(path))
                            .unwrap_or_else(|| "Choose project folder".into()),
                    )
                    .tooltip(
                        folder
                            .map(|path| path.to_string_lossy().into_owned())
                            .unwrap_or_else(|| "Choose project folder".into()),
                    )
                    .on_click(cx.listener(|this, _, window, cx| this.pick_project_folder(window, cx)));
                // Frosted, so the moving dots do not cross the label.
                backdrop::surface(radius::FULL, cx).child(button)
            })
    }

    pub(crate) fn chat_page(&self, chat: &Chat, window: &mut Window, cx: &mut Context<Self>) -> Div {
        // The id keeps each reply's parsed Markdown apart, also between chats.
        let colors = palette(cx);
        let chat_id = chat.id();
        let millis = self.started.elapsed().as_secs_f32() * 1000.;
        let live_step = chat.live_step();
        let mut messages = Vec::new();
        let mut index = 0;
        for group in chat
            .messages
            .chunk_by(|a, b| matches!(a.author, Author::Tool(_)) && matches!(b.author, Author::Tool(_)))
        {
            let id = format!("reply-{chat_id:?}-{index}").into();
            let row = match &group[0].author {
                Author::Tool(_) => {
                    let live_offset = live_step.and_then(|step| step.checked_sub(index));
                    self.tool_group(chat, group, live_offset, millis, cx)
                }
                Author::Approval(request) => Some(self.approval_card(chat_id, index, request, cx)),
                Author::Changes => Some(self.changes_card(chat_id, &chat.changes, cx)),
                Author::Finished(reason) => Some(crate::run_view::outcome_row(id, reason, colors)),
                Author::Activity(kind) => (live_step == Some(index))
                    .then(|| crate::run_view::activity_line(*kind, group[0].text.clone(), millis, colors)),
                _ => Some(message_row(id, &group[0], colors)),
            };
            messages.extend(row);
            index += group.len();
        }
        // The last message stays readable above the floating input field.
        let bottom_room = self.composer_height.get() + FLOAT_GAP + space::S6;

        let history = div()
            .id(SharedString::from(format!("messages-{chat_id:?}")))
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .overflow_y_scroll()
            // Code shows as typed: -> and => stay two characters.
            .font_features(FontFeatures::disable_ligatures())
            .track_scroll(&self.messages_scroll)
            .child(
                div().flex().justify_center().w_full().px(px(space::S6)).child(
                    div()
                        .flex()
                        .flex_col()
                        .w_full()
                        .max_w(px(COLUMN_WIDTH))
                        .pt(px(space::S8))
                        .pb(px(bottom_room))
                        .gap(px(space::S6))
                        .children(messages),
                ),
            );

        // The input field floats over the messages; its height is measured so
        // the messages leave room.
        let height = self.composer_height.clone();
        let scroll = self.messages_scroll.clone();
        let scrolled_up = is_scrolled_up(&scroll);
        let last_max = self.messages_max_offset.clone();
        let measure = canvas(
            move |bounds, window, _| {
                let measured = f32::from(bounds.size.height);
                if (height.get() - measured).abs() > 0.5 {
                    height.set(measured);
                    redraw(window);
                }
                // Whoever was reading the newest message keeps seeing it, also
                // when the text or the floating parts below it grow later.
                let (max, before) = (scroll.max_offset().y, last_max.get());
                if (max - before).abs() > px(0.5) {
                    last_max.set(max);
                    if -scroll.offset().y >= before - px(2.) {
                        scroll.scroll_to_bottom();
                        redraw(window);
                    }
                }
                // The history is laid out by now. A chat that was just
                // opened or jumped has a position the button does not know yet.
                if is_scrolled_up(&scroll) != scrolled_up {
                    redraw(window);
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        let composer = div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(px(FLOAT_GAP))
            .flex()
            .justify_center()
            .px(px(space::S6))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .gap(px(space::S2))
                    .w_full()
                    .max_w(px(COLUMN_WIDTH))
                    // Clicks on the floating parts must not select text behind them.
                    .occlude()
                    .child(measure)
                    .child(self.composer(window, cx)),
            );

        // Outside the measured group, so showing it does not move the text.
        let jump = scrolled_up.then(|| {
            let bottom = FLOAT_GAP + self.composer_height.get() + space::S3;
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom(px(bottom))
                .flex()
                .justify_center()
                .child(
                    backdrop::surface(radius::FULL, cx)
                        .occlude()
                        .border_color(colors.border_strong)
                        .child(
                            Button::new("jump-to-bottom")
                                .custom(backdrop::glass_button(cx))
                                .size(px(control::ROUND - 2. * backdrop::EDGE))
                                .rounded(px(radius::FULL))
                                .icon(IconName::ArrowDown)
                                .tooltip("Jump to latest")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.messages_scroll.scroll_to_bottom();
                                    cx.notify();
                                })),
                        ),
                )
        });

        let scrollbar = div()
            .absolute()
            .top_0()
            .right_0()
            .h_full()
            .w(px(space::S4))
            .child(Scrollbar::vertical(&self.messages_scroll));

        div()
            .relative()
            .size_full()
            .child(history)
            .child(composer)
            .children(jump)
            .child(scrollbar)
    }
}

/// GPUI ignores `refresh` while it is drawing, so ask after this frame.
fn redraw(window: &mut Window) {
    window.on_next_frame(|window, _| window.refresh());
}

/// The user's messages sit in a box on the right; replies run along the left.
fn message_row(id: SharedString, message: &Message, colors: &crate::theme::Palette) -> Div {
    match &message.author {
        Author::User => div().flex().justify_end().child(
            div()
                .max_w(px(COLUMN_WIDTH * 0.8))
                .px(px(space::S4))
                .py(px(space::S2))
                .bg(colors.raised)
                .rounded(px(radius::MD))
                .flex()
                .flex_col()
                .items_end()
                .gap(px(space::S2))
                .children(message.files.iter().map(|name| attachments::chip(name.clone(), colors)))
                .when(!message.text.is_empty(), |this| this.child(message.text.clone())),
        ),
        // Replies are Markdown; fenced code is highlighted by its language.
        Author::Assistant => div().w_full().child(
            TextView::markdown(id, message.text.clone())
                .selectable(true)
                // Replies can carry text from anywhere: only web links open.
                .on_link_click(|url, event, _, cx| {
                    if is_web_link(url) && !event.is_right_click() {
                        cx.open_url(url);
                    }
                })
                .code_block_actions(|block, _, cx| {
                    let code = block.code();
                    div()
                        .flex()
                        .items_center()
                        .gap(px(space::S2))
                        .pl(px(space::S2))
                        .text_size(px(text::XS))
                        .text_color(palette(cx).text_muted)
                        .children(block.lang())
                        // The code itself tells the copy buttons apart.
                        .child(Clipboard::new(SharedString::from(format!("copy-{code}"))).value(code))
                }),
        ),
        _ => unreachable!("these entries have their own views"),
    }
}

#[cfg(test)]
mod tests {
    use super::is_web_link;

    #[test]
    fn only_web_links_are_opened() {
        assert!(is_web_link("https://example.com/a"));
        assert!(is_web_link("HTTP://example.com"));
        for url in [
            "file:///C:/Windows/System32/calc.exe",
            r"C:\Windows\System32\calc.exe",
            r"\server\share\run.bat",
            "javascript:alert(1)",
            "ms-settings:privacy",
            "httpx://example.com",
            "calc.exe",
        ] {
            assert!(!is_web_link(url), "{url}");
        }
    }
}
