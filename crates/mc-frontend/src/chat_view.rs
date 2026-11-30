//! The two pages next to the sidebar: the start page and an open chat.

use std::ops::Range;

use gpui_kit::base::SelectableText;
use gpui_kit::component::{
    IconName,
    button::{Button, ButtonVariants as _},
    clipboard::Clipboard,
    message_scroller::{MessageScroller, MessageScrollerState},
    text::TextView,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::App;
use crate::attachments;
use crate::backdrop;
use crate::chat::{Author, Chat, ChatId, Message};
use crate::composer::{COLUMN_WIDTH, FLOAT_GAP};
use crate::run::ToolState;
use crate::run_view::copy_button;
use crate::theme::{MESSAGE_PREVIEW_LINES, control, palette, radius, space, text};

const HEADLINE: &str = "What should we work on?";

/// A web address. Anything else, such as a local file or an app's own scheme,
/// could start a program when handed to the system.
fn is_web_link(url: &str) -> bool {
    url.split_once("://")
        .is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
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
    }

    /// Brings the open chat's message list in line with its messages. Called
    /// before each draw; a chat seen for the first time opens at its newest message.
    pub(crate) fn sync_transcript(&mut self, cx: &mut Context<Self>) {
        let chats = &self.chats;
        self.transcripts.retain(|id, _| chats.get(*id).is_some());
        let Some(chat) = chats.active() else { return };
        let rows = rows(chat, self.is_running_shown(chat.id()));
        if let Some(transcript) = self.transcripts.get_mut(&chat.id()) {
            transcript.update(rows, cx);
        } else {
            let state = cx.new(|cx| MessageScrollerState::new(rows.len(), cx));
            self.transcripts.insert(chat.id(), Transcript { state, rows });
        }
    }

    /// Shows the open chat's newest message and follows new ones again.
    pub(crate) fn scroll_to_latest(&mut self, cx: &mut Context<Self>) {
        if let Some(transcript) = self.chats.active_id().and_then(|id| self.transcripts.get(&id)) {
            transcript.state.update(cx, |state, cx| state.scroll_to_end(cx));
        }
        cx.notify();
    }

    /// One row of the open chat's message list, built only while it is in view.
    fn transcript_row(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let Some(chat) = self.chats.active() else { return div() };
        let Some(transcript) = self.transcripts.get(&chat.id()) else {
            return div();
        };
        let Some(&Row { start, len }) = transcript.rows.get(index) else {
            return div();
        };
        let colors = palette(cx);
        let chat_id = chat.id();
        let group = &chat.messages[start..start + len];
        let id = SharedString::from(format!("reply-{chat_id:?}-{start}"));
        let content = match &group[0].author {
            Author::Tool(_) => {
                let live_offset = chat.live_step().and_then(|step| step.checked_sub(start));
                self.tool_group(chat, group, live_offset, window, cx)
                    .unwrap_or_else(div)
            }
            Author::Approval(request) => self.approval_card(chat_id, start, request, cx),
            Author::Changes => self.changes_card(chat_id, &chat.changes, cx),
            Author::Finished(reason, ended) => crate::run_view::outcome_row(id, reason, *ended, colors),
            Author::Activity(kind) => crate::run_view::activity_line(id, *kind, group[0].text.to_string(), window, cx),
            _ => {
                let expanded = chat.expanded_messages.contains(&start);
                message_row(id, chat_id, start, &group[0], expanded, window, cx)
            }
        };
        div()
            .flex()
            .justify_center()
            .w_full()
            .px(px(space::S6))
            .child(div().w_full().max_w(px(COLUMN_WIDTH)).child(content))
    }

    pub(crate) fn chat_page(&self, chat: &Chat, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let colors = palette(cx);
        // `sync_transcript` made it before this draw.
        let Some(transcript) = self.transcripts.get(&chat.id()) else {
            return div();
        };
        let state = transcript.state.clone();
        // The last message stays readable above the floating input field.
        let bottom_room = self.composer_height.get() + FLOAT_GAP;
        let rows = MessageScroller::new(
            SharedString::from(format!("messages-{:?}", chat.id())),
            state.clone(),
            cx.processor(|this, index, window, cx| this.transcript_row(index, window, cx)),
        )
        // Its own button would not match the frosted one below.
        .jump_button(false)
        .with_list_style(StyleRefinement::default().pt(px(space::S8)).pb(px(bottom_room)))
        .with_row_style(StyleRefinement::default().px(px(0.)).pb(px(space::S6)));
        let history = div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            // Code shows as typed: -> and => stay two characters.
            .font_features(FontFeatures::disable_ligatures())
            .child(rows);

        // The input field floats over the messages; its height is measured so
        // the messages leave room.
        let height = self.composer_height.clone();
        let scrolled_up = state.read(cx).is_scrolled_up();
        let measured_state = state.clone();
        let measure = canvas(
            move |bounds, window, cx| {
                let measured = f32::from(bounds.size.height);
                if (height.get() - measured).abs() > 0.5 {
                    height.set(measured);
                    redraw(window);
                }
                // The list settles following after this page was built, for
                // example when the reader scrolled back to the newest message.
                if measured_state.read(cx).is_scrolled_up() != scrolled_up {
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
                                .on_click(cx.listener(|this, _, _, cx| this.scroll_to_latest(cx))),
                        ),
                )
        });

        div()
            .relative()
            .size_full()
            .child(history)
            .child(composer)
            .children(jump)
    }
}

/// One entry of the message list: a message, or tool steps in a row that
/// share one summary. Positions in the chat's messages.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Row {
    start: usize,
    len: usize,
}

/// The rows of `chat` that show something. The activity line counts only
/// while it is live and its delay has passed.
fn rows(chat: &Chat, show_activity: bool) -> Vec<Row> {
    let live = chat.live_step();
    let mut rows = Vec::new();
    let mut start = 0;
    for group in chat
        .messages
        .chunk_by(|a, b| matches!(a.author, Author::Tool(_)) && matches!(b.author, Author::Tool(_)))
    {
        let len = group.len();
        let shows = match &group[0].author {
            Author::Activity(_) => show_activity && live == Some(start),
            // Only running steps that are not live: the group draws nothing.
            Author::Tool(_) => {
                live.is_some_and(|step| (start..start + len).contains(&step))
                    || group.iter().any(
                        |message| matches!(&message.author, Author::Tool(call) if call.state != ToolState::Running),
                    )
            }
            _ => true,
        };
        if shows {
            rows.push(Row { start, len });
        }
        start += len;
    }
    rows
}

/// Where `new` differs from `old`: the old rows to replace and how many new
/// rows take their place. `None` when nothing changed.
fn changed_rows(old: &[Row], new: &[Row]) -> Option<(Range<usize>, usize)> {
    let same_start = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    if same_start == old.len() && same_start == new.len() {
        return None;
    }
    let same_end = old[same_start..]
        .iter()
        .rev()
        .zip(new[same_start..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    Some((same_start..old.len() - same_end, new.len() - same_start - same_end))
}

/// A chat's virtualised message list: GPUI only builds the rows in view. It
/// follows new rows while the reader is at the newest message; scrolling up
/// stops that, growing content never does.
pub(crate) struct Transcript {
    state: Entity<MessageScrollerState>,
    rows: Vec<Row>,
}

impl Transcript {
    fn update(&mut self, rows: Vec<Row>, cx: &mut gpui_kit::App) {
        if let Some((old, count)) = changed_rows(&self.rows, &rows) {
            self.state.update(cx, |state, cx| {
                // Rows in view are measured on every draw anyway; this keeps
                // the reading position when rows above it change.
                let done = if old.len() == count {
                    state.remeasure_items(old, cx)
                } else {
                    state.splice(old, count, cx)
                };
                if !done {
                    state.reset(rows.len(), cx);
                }
            });
        }
        self.rows = rows;
    }
}

/// GPUI ignores `refresh` while it is drawing, so ask after this frame.
fn redraw(window: &mut Window) {
    window.on_next_frame(|window, _| window.refresh());
}

/// Too long to show whole until "Show more": more lines than the preview, or
/// about as many characters as fill them.
fn is_long(text: &str) -> bool {
    const CHARS_PER_LINE: usize = 80;
    // Runs every frame, so it stops at the limit instead of reading all of it.
    text.lines().nth(MESSAGE_PREVIEW_LINES).is_some()
        || text.chars().nth(MESSAGE_PREVIEW_LINES * CHARS_PER_LINE).is_some()
}

/// The user's messages sit in a box on the right; replies run along the left.
/// Both have a copy button below them.
fn message_row(
    id: SharedString,
    chat_id: ChatId,
    index: usize,
    message: &Message,
    expanded: bool,
    window: &mut Window,
    cx: &mut Context<App>,
) -> Div {
    let colors = palette(cx);
    let copy = |name, window: &mut Window, cx: &mut Context<App>| {
        copy_button(
            format!("{id}-copy").into(),
            message.text.clone(),
            None,
            name,
            window,
            cx,
        )
    };
    match &message.author {
        Author::User => {
            let long = is_long(&message.text);
            let toggle = long.then(|| {
                Button::new(SharedString::from(format!("{id}-more")))
                    .ghost()
                    .h(px(control::ROW))
                    .rounded(px(radius::SM))
                    .text_size(px(text::SM))
                    .text_color(colors.text_muted)
                    .label(if expanded { "Show less" } else { "Show more" })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.chats.toggle_message(chat_id, index) {
                            cx.notify();
                        }
                    }))
            });
            div()
                .flex()
                .flex_col()
                .items_end()
                .child(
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
                        .when(!message.text.is_empty(), |this| {
                            this.child(
                                div()
                                    .when(long && !expanded, |this| this.line_clamp(MESSAGE_PREVIEW_LINES))
                                    // Selectable and copyable like a reply.
                                    .child(SelectableText::new(
                                        SharedString::from(format!("{id}-text")),
                                        message.text.clone(),
                                    )),
                            )
                        }),
                )
                .when(!message.text.is_empty(), |this| {
                    this.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(space::S1))
                            .children(toggle)
                            .child(copy("Copy message", window, cx)),
                    )
                })
        }
        // Replies are Markdown; fenced code is highlighted by its language.
        Author::Assistant => {
            let copy_id = SharedString::from(format!("{id}-code"));
            div()
                .w_full()
                .flex()
                .flex_col()
                .child(
                    TextView::markdown(id.clone(), message.text.clone())
                        .selectable(true)
                        // Replies can carry text from anywhere: only web links open.
                        .on_link_click(|url, event, _, cx| {
                            if is_web_link(url) && !event.is_right_click() {
                                cx.open_url(url);
                            }
                        })
                        .code_block_actions(move |block, _, cx| {
                            let code = block.code();
                            div()
                                .flex()
                                .items_center()
                                .gap(px(space::S2))
                                .pl(px(space::S2))
                                .text_size(px(text::XS))
                                .text_color(palette(cx).text_muted)
                                .children(block.lang())
                                // The library scopes this ID to the code block. An ID made
                                // from the code would copy all of it every frame.
                                .child(Clipboard::new(copy_id.clone()).value(code))
                        }),
                )
                // The Markdown as written.
                .child(div().flex().child(copy("Copy reply", window, cx)))
        }
        _ => unreachable!("these entries have their own views"),
    }
}

#[cfg(test)]
mod tests {
    use std::hint::black_box;
    use std::time::Instant;

    use super::{Row, changed_rows, is_long, is_web_link, rows};
    use crate::chat::{Author, Chat, Message};
    use crate::run::{ToolCall, ToolState};

    #[test]
    fn a_reply_never_joins_a_tool_group() {
        let tool = |id: &str| {
            Message::tool(ToolCall {
                id: id.into(),
                name: "read".into(),
                summary: String::new(),
                arguments: String::new(),
                output: String::new(),
                exit_code: None,
                state: ToolState::Succeeded,
                expanded: false,
            })
        };
        let chat = Chat::titled("t", vec![tool("a"), tool("b"), Message::assistant("text"), tool("c")]);
        let spans: Vec<_> = rows(&chat, false).iter().map(|row| (row.start, row.len)).collect();
        assert_eq!(spans, [(0, 2), (2, 1), (3, 1)]);
    }

    #[test]
    fn long_means_more_than_the_preview_shows() {
        assert!(!is_long(&"line\n".repeat(6)));
        assert!(is_long(&"line\n".repeat(7)));
        assert!(!is_long(&"x".repeat(480)));
        assert!(is_long(&"x".repeat(481)));
    }

    /// Checks the `--long` mock and prints what work over the whole chat costs:
    /// `cargo test -p mc-frontend long_chat -- --nocapture`.
    /// The times are only printed; a limit would fail on slow machines.
    #[test]
    fn the_long_chat_mock_is_long_and_reports_its_frame_work() {
        let chat = crate::mock::long_chat();
        let count =
            |wanted: fn(&Author) -> bool| chat.messages.iter().filter(|message| wanted(&message.author)).count();
        let tools = count(|author| matches!(author, Author::Tool(_)));
        let largest = chat.messages.iter().map(|message| message.text.len()).max().unwrap();
        let text: usize = chat.search_terms().map(str::len).sum();
        assert!(chat.messages.len() >= 2000);
        assert!(tools >= 1000);
        assert!(largest >= 150_000);

        const FRAMES: u32 = 100;
        let old = rows(&chat, false);
        let started = Instant::now();
        for _ in 0..FRAMES {
            let new = rows(black_box(&chat), false);
            assert_eq!(changed_rows(black_box(&old), &new), None);
        }
        let per_frame = started.elapsed() / FRAMES;
        let started = Instant::now();
        for _ in 0..FRAMES {
            black_box(black_box(&chat).status());
            black_box(black_box(&chat).live_step());
        }
        let status = started.elapsed() / FRAMES;
        // What the library does per redraw while Ctrl+K has a query typed.
        let started = Instant::now();
        black_box(
            chat.search_terms()
                .any(|term| term.to_lowercase().contains("not in there")),
        );
        let search = started.elapsed();
        eprintln!(
            "{} messages, {} rows, {tools} tool calls, {text} bytes searched, largest reply {largest} bytes\n\
             rows + changed_rows: {per_frame:?} per frame; status + live_step: {status:?}; \
             one Ctrl+K filter pass: {search:?}",
            chat.messages.len(),
            old.len(),
        );
    }

    #[test]
    fn only_changed_rows_are_replaced() {
        let row = |start, len| Row { start, len };
        let old = [row(0, 1), row(1, 3), row(4, 1)];
        assert_eq!(changed_rows(&old, &old), None);
        // A new message at the end, and the live line that leaves for it.
        assert_eq!(
            changed_rows(&old, &[row(0, 1), row(1, 3), row(4, 1), row(5, 1)]),
            Some((3..3, 1))
        );
        assert_eq!(changed_rows(&old, &[row(0, 1), row(1, 4), row(5, 1)]), Some((1..3, 2)));
        assert_eq!(changed_rows(&old, &[row(0, 1), row(1, 3)]), Some((2..3, 0)));
    }

    #[test]
    fn only_web_links_are_opened() {
        assert!(is_web_link("https://example.com/a"));
        assert!(is_web_link("HTTP://example.com"));
        for url in [
            "file:///C:/Windows/System32/calc.exe",
            r"C:\Windows\System32\calc.exe",
            r"\\server\share\run.bat",
            "javascript:alert(1)",
            "ms-settings:privacy",
            "httpx://example.com",
            "calc.exe",
        ] {
            assert!(!is_web_link(url), "{url}");
        }
    }
}
