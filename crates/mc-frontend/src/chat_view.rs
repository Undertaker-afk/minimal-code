//! The two pages next to the sidebar: the start page and an open chat.

use gpui_kit::component::{clipboard::Clipboard, scroll::Scrollbar, text::TextView};
use gpui_kit::*;

use crate::App;
use crate::activity;
use crate::chat::{Author, Chat, Message};
use crate::composer::{COLUMN_WIDTH, FLOAT_GAP};
use crate::status;
use crate::theme::{color, radius, space, text};

const HEADLINE: &str = "Was willst du heute bauen?";

impl App {
    pub(crate) fn start_page(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        // As large as the page allows.
        let page_width = f32::from(window.viewport_size().width) - self.sidebar_width(window);
        let font_size = (page_width / 15.).clamp(text::HEADLINE.0, text::HEADLINE.1);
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
    }

    pub(crate) fn chat_page(&self, chat: &Chat, window: &mut Window, cx: &mut Context<Self>) -> Div {
        // The id keeps each reply's parsed Markdown apart, also between chats.
        let chat_index = self.chats.active_index().unwrap_or_default();
        let millis = self.started.elapsed().as_secs_f32() * 1000.;
        let messages =
            chat.messages.iter().enumerate().map(move |(index, message)| {
                message_row(format!("reply-{chat_index}-{index}").into(), message, millis)
            });
        // The last message stays readable above the floating input field.
        let bottom_room = self.composer_height.get() + FLOAT_GAP + space::S6;

        let history = div()
            .id("messages")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .overflow_y_scroll()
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

        let panel = status::panel(status::Status {
            workspace: &self.workspace,
            session: self.started.elapsed(),
            prompts: chat
                .messages
                .iter()
                .filter(|message| message.author == Author::User)
                .count(),
            usage: self.usage.as_ref(),
        });
        // The status panel and the input field float together over the
        // messages; their height is measured so the messages leave room.
        let height = self.composer_height.clone();
        let scroll = self.messages_scroll.clone();
        let measure = canvas(
            move |bounds, window, _| {
                let measured = f32::from(bounds.size.height);
                if (height.get() - measured).abs() > 0.5 {
                    // Whoever was reading the newest message keeps seeing it.
                    let at_bottom = -scroll.offset().y >= scroll.max_offset().y - px(2.);
                    height.set(measured);
                    if at_bottom {
                        scroll.scroll_to_bottom();
                    }
                    window.refresh();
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
                    .child(panel)
                    .child(self.composer(window, cx)),
            );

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
            .child(scrollbar)
    }
}

/// The user's messages sit in a box on the right; replies run along the left.
fn message_row(id: SharedString, message: &Message, millis: f32) -> Div {
    match message.author {
        Author::User => div().flex().justify_end().child(
            div()
                .max_w(px(COLUMN_WIDTH * 0.8))
                .px(px(space::S4))
                .py(px(space::S2))
                .bg(color::RAISED)
                .rounded(px(radius::MD))
                .child(message.text.clone()),
        ),
        // Replies are Markdown; fenced code is highlighted by its language.
        Author::Assistant => div().w_full().child(
            TextView::markdown(id, message.text.clone())
                .selectable(true)
                .code_block_actions(|block, _, _| {
                    let code = block.code();
                    div()
                        .flex()
                        .items_center()
                        .gap(px(space::S2))
                        .pl(px(space::S2))
                        .text_size(px(text::XS))
                        .text_color(color::TEXT_MUTED)
                        .children(block.lang())
                        // The code itself tells the copy buttons apart.
                        .child(Clipboard::new(SharedString::from(format!("copy-{code}"))).value(code))
                }),
        ),
        Author::Activity(kind) => div()
            .flex()
            .items_center()
            .gap(px(space::S3))
            .text_size(px(text::SM))
            .text_color(color::TEXT_MUTED)
            .child(activity::indicator(kind, space::S4, millis))
            .child(message.text.clone()),
    }
}
