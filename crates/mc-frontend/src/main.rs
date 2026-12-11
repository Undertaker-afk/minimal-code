// No console window next to the app in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod activity;
mod approval_view;
mod attachments;
mod autoscroll;
mod backdrop;
mod changes;
mod changes_view;
mod chat;
mod chat_management;
mod chat_view;
mod composer;
mod dot_matrix;
mod effort;
mod mock;
mod persistence;
mod question_view;
mod run;
mod run_view;
mod session_bridge;
mod settings;
mod shortcuts;
mod sidebar;
mod sidebar_size;
mod status_delay;
mod theme;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use chat::{ChatId, ChatStatus, Chats};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{
    ActiveTheme, Icon, IconName, Sizable as _, TitleBar, WindowExt,
    button::{Button, ButtonVariants},
    command::{Command, CommandGroup, CommandItem, CommandState},
    input::{InputEvent, TextareaState},
    tooltip::Tooltip,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use sidebar::SidebarEdge;
use sidebar_size::SidebarSize;
use theme::{PALETTE_LIST_HEIGHT, PROJECT_LABEL_MAX_WIDTH, palette, radius, space, text};

actions!(minimal_code, [OpenPalette, OpenSettings, NewChat, ToggleSidebar]);

/// The smallest window size the layout is built for: width, height.
const MIN_WINDOW: (f32, f32) = (760., 480.);
const PALETTE_WIDTH: f32 = 560.;
const START_PLACEHOLDER: &str = "Describe what you want to build …";
const CHAT_PLACEHOLDER: &str = "Reply …";

/// The commands of the Ctrl+K menu, as listed above the chats.
#[derive(Clone, Copy)]
enum PaletteAction {
    NewChat,
    NewProject,
    ReviewChanges(ChatId),
    ToggleSidebar,
    SwitchTheme,
    Settings,
}

/// Where `text` contains `query`, ignoring case, as byte ranges of `text`. The
/// library's own marking is either invisible in this theme or in an accent color.
fn match_ranges(text: &str, query: &str) -> Vec<Range<usize>> {
    let query: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
    // Each lowercase character with the place of the one it came from.
    let lower: Vec<(char, Range<usize>)> = text
        .char_indices()
        .flat_map(|(at, c)| c.to_lowercase().map(move |low| (low, at..at + c.len_utf8())))
        .collect();
    let mut ranges: Vec<Range<usize>> = Vec::new();
    if query.is_empty() {
        return ranges;
    }
    for window in lower.windows(query.len()) {
        let range = window[0].1.start..window[window.len() - 1].1.end;
        if ranges.last().is_none_or(|last| last.end <= range.start) && window.iter().map(|(c, _)| c).eq(&query) {
            ranges.push(range);
        }
    }
    ranges
}

/// What stands at the end of a Ctrl+K row.
#[derive(Clone)]
enum RowEnd {
    Nothing,
    Shortcut(&'static str),
    Project(SharedString),
}

/// A row of the Ctrl+K menu, with what the search matched in its title marked.
fn palette_item(
    title: SharedString,
    icon: Option<IconName>,
    end: RowEnd,
    query: Rc<RefCell<SharedString>>,
) -> CommandItem {
    CommandItem::new().label(title.clone()).child(move |_, cx| {
        let mark = HighlightStyle {
            background_color: Some(cx.theme().selection),
            font_weight: Some(FontWeight::BOLD),
            ..Default::default()
        };
        let marks = match_ranges(&title, &query.borrow())
            .into_iter()
            .map(|range| (range, mark));
        let muted = palette(cx).text_muted;
        let end_kind = end.clone();
        let end = match &end {
            RowEnd::Nothing => None,
            // Shown while the pointer is on the row.
            RowEnd::Shortcut(_) => None,
            RowEnd::Project(project) => Some(
                div()
                    .max_w(px(PROJECT_LABEL_MAX_WIDTH))
                    .truncate()
                    .text_size(px(text::XS))
                    .child(project.clone())
                    .into_any_element(),
            ),
        };
        let hint = match &end_kind {
            RowEnd::Shortcut(keys) => Some(SharedString::from(format!("{title} ({})", shortcuts::label(keys)))),
            _ => None,
        };
        div()
            .id(title.clone())
            .when_some(hint, |row, hint| {
                row.tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx))
            })
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(space::S2))
            .children(icon.clone().map(|icon| Icon::new(icon).small().text_color(muted)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(StyledText::new(title.clone()).with_highlights(marks)),
            )
            .children(end.map(|end| div().flex_shrink_0().text_color(muted).child(end)))
    })
}

struct App {
    settings: settings::Settings,
    /// Where settings are saved; `None` in demo runs, which keep them in memory.
    settings_store: Option<mc_runtime::RuntimeSettings>,
    /// Why the saved settings could not be loaded.
    settings_error: Option<SharedString>,
    /// The saved settings could not be read. Saving stays off, so a read problem
    /// can never turn into an empty file that replaces what is stored.
    settings_unreadable: bool,
    /// Where chats are kept; `None` in demo runs and when it cannot be opened.
    chat_store: Option<std::sync::Arc<mc_runtime::SqliteChatStore>>,
    /// Applies at once, like the theme.
    send_key: shortcuts::SendKey,
    chats: Chats,
    prompt: Entity<TextareaState>,
    focus: FocusHandle,
    /// Each opened chat's message list, so switching back keeps the reading position.
    transcripts: HashMap<ChatId, chat_view::Transcript>,
    /// Whether each chat's running indicator shows, delayed against flicker.
    running: HashMap<ChatId, status_delay::DelayedStatus>,
    /// Draws again when a delayed indicator is due to appear or go.
    status_wake: Option<(Instant, Task<()>)>,
    dot_field: Entity<dot_matrix::DotField>,
    sidebar_size: SidebarSize,
    /// The dragged width of the changes panel; half the page until then.
    changes_width: Option<f32>,
    /// Set while the page scrolls after a click on the mouse wheel.
    autoscroll: Option<autoscroll::Autoscroll>,
    autoscroll_sending: bool,
    autoscroll_runs: u64,
    /// The input field's last measured height; the messages leave room for it.
    composer_height: Rc<Cell<f32>>,
    /// How hard the model thinks; applies to the next message.
    effort: Entity<effort::EffortPicker>,
}

impl App {
    fn new(chats: Chats, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let prompt = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 8)
                // Enter sends, Shift+Enter starts a new line; see `set_send_key`.
                .submit_on_enter(true)
        });
        // Redraw on every change so the send button follows the text.
        cx.observe(&prompt, |_, _, cx| cx.notify()).detach();
        // Autoscroll ends with any key and when the window loses the focus.
        let app = cx.weak_entity();
        cx.intercept_keystrokes(move |event, _, cx| {
            app.update(cx, |this, cx| this.autoscroll_key(&event.keystroke.key, cx))
                .ok();
        })
        .detach();
        cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.stop_autoscroll(cx);
            }
        })
        .detach();
        cx.subscribe_in(&prompt, window, |this, _, event, window, cx| {
            if let InputEvent::PressEnter { secondary, shift } = *event
                && this.send_key.sends(secondary, shift)
            {
                this.send(window, cx);
            }
        })
        .detach();
        let mut app = Self {
            settings: settings::Settings::default(),
            settings_store: None,
            settings_error: None,
            settings_unreadable: false,
            chat_store: None,
            send_key: shortcuts::SendKey::default(),
            chats,
            prompt,
            focus: cx.focus_handle(),
            transcripts: HashMap::new(),
            running: HashMap::new(),
            status_wake: None,
            dot_field: cx.new(|cx| dot_matrix::DotField::new(window, cx)),
            sidebar_size: SidebarSize::default(),
            changes_width: None,
            autoscroll: None,
            autoscroll_sending: false,
            autoscroll_runs: 0,
            composer_height: Rc::new(Cell::new(120.)),
            effort: cx.new(|_| effort::EffortPicker::new()),
        };
        // The button beside the input names the chosen effort.
        cx.observe(&app.effort, |_, _, cx| cx.notify()).detach();
        app.focus_prompt(window, cx);
        // Keeps the sidebar's relative times current.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(30)).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
        .detach();
        app
    }

    /// Fits the input field to the page and puts the cursor into it: three
    /// lines on the start page, one in a chat, growing as you type.
    fn focus_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (placeholder, rows) = if self.chats.active().is_some() {
            (CHAT_PLACEHOLDER, 1)
        } else {
            (START_PLACEHOLDER, 3)
        };
        self.prompt.update(cx, |state, cx| {
            state.set_placeholder(placeholder, window, cx);
            state.set_auto_grow(rows, 8, cx);
            state.focus(window, cx);
        });
        cx.notify();
    }

    fn set_send_key(&mut self, key: shortcuts::SendKey, cx: &mut Context<Self>) {
        self.send_key = key;
        // Off, plain Enter starts a new line and Cmd/Ctrl+Enter still submits.
        let enter_sends = key == shortcuts::SendKey::Enter;
        self.prompt
            .update(cx, |state, cx| state.set_submit_on_enter(enter_sends, cx));
        cx.notify();
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.prompt.read(cx).value();
        if let Some(chat) = self.chats.active() {
            if chat.busy {
                return;
            }
            if chat.pending_question().is_some() {
                let id = chat.id();
                if self.answer_question(id, text.trim(), cx) {
                    self.prompt.update(cx, |state, cx| state.set_value("", window, cx));
                } else if !text.trim().is_empty() {
                    let note = "Choose one of the answers on the card.";
                    window.push_notification(Notification::new().message(note), cx);
                }
                return;
            }
            if chat.is_running() {
                return self.steer(chat.id(), &text, window, cx);
            }
        }
        let draft = self.chats.draft();
        let files = draft
            .attachments
            .iter()
            .map(|path| attachments::file_name(path))
            .chain((0..draft.images.len()).map(attachments::image_name))
            .collect();
        let (paths, images) = (draft.attachments.clone(), draft.images.clone());
        // Refused here, while the draft still holds everything.
        let session_to_open =
            self.settings_store.is_some() && self.chats.active().is_none_or(|chat| chat.session.is_none());
        let root = match self.chats.active() {
            Some(chat) => chat.project_folder.clone(),
            None => self.chats.new_project_folder.clone(),
        };
        let live = session_to_open || self.chats.active().is_some_and(|chat| chat.session.is_some());
        if live && let Some(reason) = attachments::refusal(root.as_deref(), &paths) {
            return window.push_notification(Notification::new().message(reason), cx);
        }
        if self.chats.send(&text, files) {
            if let Some(chat) = self.chats.active() {
                let inputs = attachments::inputs(text.trim(), root.as_deref(), &paths, &images);
                self.deliver(chat.id(), inputs, cx);
            }
            self.prompt.update(cx, |state, cx| state.set_value("", window, cx));
            self.scroll_to_latest(cx);
            self.focus_prompt(window, cx);
        }
    }

    /// Sending during a run adds the text to that run. Attachments stay in the
    /// draft; without a session, and on failure, so does the text.
    fn steer(&mut self, id: ChatId, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.chats.get(id).and_then(|chat| chat.session.as_ref()) else {
            return;
        };
        if text.trim().is_empty() {
            return;
        }
        let draft = self.chats.draft();
        if !draft.attachments.is_empty() || !draft.images.is_empty() {
            let note = "Only the text is added to the running reply. Attachments stay for your next message.";
            window.push_notification(Notification::new().message(note), cx);
        }
        match session.steer(text.trim()) {
            Ok(_) => {
                self.prompt.update(cx, |state, cx| state.set_value("", window, cx));
                self.scroll_to_latest(cx);
            }
            Err(error) => self.session_notice(id, &format!("Not sent: {error}"), cx),
        }
    }

    fn save_draft(&mut self, cx: &Context<Self>) {
        let text = self.prompt.read(cx).value().to_string();
        let target = self.chats.active_id();
        if let Some(draft) = self.chats.draft_mut(target) {
            draft.text = text;
        }
    }

    fn stop_run(&mut self, cx: &mut Context<Self>) {
        if let Some(chat) = self.chats.active_mut()
            && chat.request_stop()
        {
            cx.notify();
        }
    }

    fn restore_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.chats.draft().text.clone();
        self.prompt.update(cx, |state, cx| state.set_value(text, window, cx));
    }

    /// Opens the start page with its own draft.
    fn new_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.save_draft(cx);
        self.chats.start_new();
        self.restore_draft(window, cx);
        self.focus_prompt(window, cx);
    }

    fn new_chat_in_project(&mut self, folder: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.chats.new_project_folder = Some(folder);
        self.new_chat(window, cx);
    }

    fn open_chat(&mut self, id: ChatId, window: &mut Window, cx: &mut Context<Self>) {
        if self.chats.get(id).is_none() {
            return;
        }
        self.save_draft(cx);
        self.chats.select(id);
        self.restore_draft(window, cx);
        self.focus_prompt(window, cx);
    }

    fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_size.toggle();
        cx.notify();
    }

    fn sidebar_width(&self, window: &Window) -> f32 {
        self.sidebar_size.visible_width(f32::from(window.viewport_size().width))
    }

    /// Where the Ctrl+K menu goes: its shift from the window's middle (where the
    /// dialog centers itself) to the page's middle, and its width, never wider
    /// than the page column.
    fn palette_frame(&self, window: &Window) -> (f32, f32) {
        let window_width = f32::from(window.viewport_size().width);
        // The page panel runs from the sidebar (or its gap) to S2 before the right edge.
        let left = self.sidebar_width(window).max(space::S2);
        let column = window_width - space::S2 - left - 2. * space::S6;
        ((left - space::S2) / 2., PALETTE_WIDTH.min(column))
    }

    /// The Ctrl+K menu's commands that apply right now.
    fn palette_actions(
        &self,
        query: &Rc<RefCell<SharedString>>,
        cx: &gpui_kit::App,
    ) -> Vec<(PaletteAction, CommandItem)> {
        let item = |action, label: &'static str, icon, end| {
            (action, palette_item(label.into(), Some(icon), end, query.clone()))
        };
        let (sidebar, sidebar_icon) = if self.sidebar_size.is_open() {
            ("Hide sidebar", IconName::PanelLeftClose)
        } else {
            ("Show sidebar", IconName::PanelLeftOpen)
        };
        let (theme, theme_icon) = match theme::look(cx).next() {
            theme::Look::Light => ("Switch to light theme", IconName::Sun),
            theme::Look::Dark => ("Switch to dark theme", IconName::Moon),
        };
        let mut actions = vec![
            item(
                PaletteAction::NewChat,
                "New chat",
                IconName::Plus,
                RowEnd::Shortcut(shortcuts::NEW_CHAT),
            ),
            item(
                PaletteAction::NewProject,
                "New project",
                IconName::Folder,
                RowEnd::Nothing,
            ),
        ];
        if let Some(chat) = self.chats.active().filter(|chat| !chat.changes.is_empty()) {
            let review = PaletteAction::ReviewChanges(chat.id());
            actions.push(item(review, "Review changes", IconName::File, RowEnd::Nothing));
        }
        actions.extend([
            item(
                PaletteAction::ToggleSidebar,
                sidebar,
                sidebar_icon,
                RowEnd::Shortcut(shortcuts::TOGGLE_SIDEBAR),
            ),
            item(PaletteAction::SwitchTheme, theme, theme_icon, RowEnd::Nothing),
            item(
                PaletteAction::Settings,
                "Settings",
                IconName::Settings,
                RowEnd::Shortcut(shortcuts::SETTINGS),
            ),
        ]);
        actions
    }

    fn run_palette_action(&mut self, action: PaletteAction, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            PaletteAction::NewChat => self.new_chat(window, cx),
            PaletteAction::NewProject => self.new_project(window, cx),
            PaletteAction::ReviewChanges(id) => self.open_changes(id, window, cx),
            PaletteAction::ToggleSidebar => self.toggle_sidebar(cx),
            PaletteAction::SwitchTheme => theme::set_look(theme::look(cx).next(), cx),
            PaletteAction::Settings => {
                // Open after the palette has finished closing.
                let app = cx.entity();
                window.defer(cx, move |window, cx| {
                    app.update(cx, |this, cx| this.open_settings(window, cx));
                });
            }
        }
    }

    /// The Ctrl+K menu: run a command, or search the chats and open one.
    /// Esc closes it.
    fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) {
            return;
        }
        let state = cx.new(|cx| CommandState::new(window, cx));
        // What the rows mark in their titles.
        let query = Rc::new(RefCell::new(SharedString::default()));
        let (actions, action_items): (Vec<_>, Vec<_>) = self.palette_actions(&query, cx).into_iter().unzip();
        // Newest first, like the sidebar.
        let (chat_ids, chat_items): (Vec<_>, Vec<_>) = self
            .chats
            .list()
            .iter()
            .rev()
            .map(|chat| {
                let project: Option<SharedString> = chat
                    .project_folder
                    .as_ref()
                    .map(|folder| attachments::file_name(folder).into());
                let end = project.clone().map_or(RowEnd::Nothing, RowEnd::Project);
                let item = palette_item(chat.title.clone().into(), None, end, query.clone())
                    .keywords(chat.search_terms().map(SharedString::from))
                    .keywords(project);
                (chat.id(), item)
            })
            .unzip();
        let app = cx.entity();
        let needs_focus = Cell::new(true);

        window.open_dialog(cx, move |dialog, window, cx| {
            // The builder runs again on redraws; focus the search field once.
            if needs_focus.replace(false) {
                state.update(cx, |state, cx| state.focus(window, cx));
            }
            let (shift, width) = app.read(cx).palette_frame(window);
            let app = app.clone();
            // Room for chats below the commands.
            let (tallest, share) = PALETTE_LIST_HEIGHT;
            let list_height = tallest.min(f32::from(window.viewport_size().height) * share);
            let actions = actions.clone();
            let chat_ids = chat_ids.clone();
            let query = query.clone();
            let command = Command::new(&state)
                .placeholder("Search chats or choose a command …")
                .max_h(px(list_height))
                .group(CommandGroup::new().label("Actions").items(action_items.clone()))
                .group(CommandGroup::new().label("Chats").items(chat_items.clone()))
                .on_query(move |text, window, _| {
                    *query.borrow_mut() = text.trim().to_owned().into();
                    window.refresh();
                })
                .on_confirm(move |path, window, cx| {
                    window.close_dialog(cx);
                    app.update(cx, |this, cx| {
                        // The groups in the order added: commands, then chats.
                        if path.section == 0 {
                            if let Some(&action) = actions.get(path.row) {
                                this.run_palette_action(action, window, cx);
                            }
                        } else if let Some(&id) = chat_ids.get(path.row) {
                            this.open_chat(id, window, cx);
                        }
                    });
                })
                .on_cancel(|window, cx| window.close_dialog(cx));
            // Centered over the page instead of the window; the builder runs on
            // every redraw, so this follows window and sidebar size changes.
            dialog.close_button(false).w(px(width)).ml(px(shift)).child(command)
        });
    }

    /// The window's own title bar: the sidebar button. The open chat's path sits in its page's header.
    fn title_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (icon, action) = if self.sidebar_size.is_open() {
            (IconName::PanelLeftClose, "Hide sidebar")
        } else {
            (IconName::PanelLeftOpen, "Show sidebar")
        };
        let tooltip = format!("{action} ({})", shortcuts::label(shortcuts::TOGGLE_SIDEBAR));
        TitleBar::new().child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap(px(space::S2))
                .pl(px(space::S2))
                .child(
                    Button::new("toggle-sidebar")
                        .ghost()
                        .icon(icon)
                        .tooltip(tooltip)
                        // The title bar is a window drag area. Without this, Windows
                        // treats a click here as the start of a window move.
                        .occlude()
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_sidebar(cx))),
                ),
        )
    }

    /// The open chat's header, at the top of its page: the chat as a path (its
    /// project, then its title) and where its run stands.
    pub(crate) fn chat_header(&self, chat: &chat::Chat, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let colors = palette(cx);
        let path = {
            let project = chat.project_folder.as_ref().map(|path| {
                let full_path = SharedString::from(path.to_string_lossy().into_owned());
                div()
                    .flex()
                    .flex_shrink_0()
                    .gap(px(space::S2))
                    .text_color(colors.text_muted)
                    .child(
                        div()
                            .id("title-project")
                            .max_w(px(PROJECT_LABEL_MAX_WIDTH))
                            .truncate()
                            .tooltip(move |window, cx| Tooltip::new(full_path.clone()).build(window, cx))
                            .child(attachments::file_name(path)),
                    )
                    .child("/")
            });
            div()
                .flex()
                .min_w_0()
                .items_center()
                .gap(px(space::S2))
                .text_size(px(text::SM))
                .children(project)
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(colors.text)
                        .child(chat.title.clone()),
                )
        };
        // Polled: the sandbox reports no events, and its state changes with the first command.
        let sandbox = chat
            .session
            .as_ref()
            .and_then(|session| session.sandbox())
            .map(|control| control.status());
        let header = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .h(px(crate::theme::control::HEADER))
            .px(px(space::S4))
            .gap(px(space::S2))
            .child(path)
            .child(div().flex_1())
            .children(self.run_state(chat, window, cx))
            .children(sandbox.as_ref().map(|status| sandbox_badge(status, colors)));
        // A sandbox that could not start fails every command: said in full, never hidden.
        let failure = sandbox.and_then(|status| match status.state {
            mc_runtime::SandboxState::Failed(reason) => Some(reason),
            _ => None,
        });
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .border_b_1()
            .border_color(colors.raised)
            .child(header)
            .children(failure.map(|reason| {
                div()
                    .flex()
                    .items_start()
                    .gap(px(space::S2))
                    .px(px(space::S4))
                    .pb(px(space::S3))
                    .text_size(px(text::SM))
                    .text_color(colors.danger)
                    .child(Icon::new(IconName::CircleX).size(px(crate::theme::control::ICON)).flex_shrink_0())
                    .child(div().min_w_0().child(format!(
                        "The sandbox could not start, so commands fail: {reason} On Windows it may need administrator rights. Settings > Sandbox can switch it off."
                    )))
            }))
    }

    /// Where the open chat's run stands, at the right of its header: whether
    /// it waits for the person, works, or failed. Nothing while it is idle.
    fn run_state(&self, chat: &chat::Chat, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        use crate::activity::Activity;
        let colors = palette(cx);
        let retry = chat.view.retrying.as_ref().map(retry_label);
        // A figure from the same dot grid as the tool steps; a failure keeps its plain dot.
        let (label, strong, ink, figure): (String, bool, Hsla, Option<Activity>) =
            match (self.shown_status(chat), retry) {
                (Some(ChatStatus::WaitingForApproval), _) => {
                    ("Waiting for you".into(), true, colors.warning, Some(Activity::Waiting))
                }
                (Some(ChatStatus::Running), Some(retry)) => (retry, true, colors.warning, Some(Activity::Waiting)),
                (Some(ChatStatus::Running), None) => {
                    ("Working".into(), false, colors.text_muted, Some(Activity::Thinking))
                }
                (Some(ChatStatus::Failed), _) => ("Failed".into(), true, colors.danger, None),
                (None, _) if chat.finished_well() => ("Done".into(), false, colors.success, Some(Activity::Done)),
                (None, _) => return None,
            };
        let mark = match figure {
            Some(figure) => crate::activity::pulse(
                SharedString::from(format!("run-state-{:?}-{figure:?}", chat.id())),
                figure,
                14.,
                ink,
                window,
                cx,
            )
            .into_any_element(),
            None => div().size(px(7.)).rounded_full().bg(ink).into_any_element(),
        };
        Some(
            div()
                .flex()
                .flex_shrink_0()
                .items_center()
                .gap(px(space::S2))
                .px(px(space::S3))
                .text_size(px(text::SM))
                .text_color(if strong { colors.text } else { colors.text_muted })
                .child(mark)
                .child(label),
        )
    }

    /// Feeds each chat's running state to its delayed indicator and asks to
    /// draw again when one is due to change.
    fn update_status(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        let chats = &self.chats;
        self.running.retain(|id, _| chats.get(*id).is_some());
        let mut due: Option<Instant> = None;
        for chat in chats.list() {
            let running = chat.status() == Some(ChatStatus::Running);
            if let Some(at) = self.running.entry(chat.id()).or_default().update(running, now) {
                due = Some(due.map_or(at, |due| due.min(at)));
            }
        }
        let Some(at) = due else { return };
        if self.status_wake.as_ref().is_some_and(|(wake, _)| *wake <= at) {
            return;
        }
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(at.saturating_duration_since(Instant::now()))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.status_wake = None;
                cx.notify();
            });
        });
        self.status_wake = Some((at, task));
    }

    /// What the chat reports, with a short running state left out and a
    /// finished one kept a moment. Approvals and failures show at once.
    fn shown_status(&self, chat: &chat::Chat) -> Option<ChatStatus> {
        match chat.status() {
            Some(ChatStatus::Running) | None => self.is_running_shown(chat.id()).then_some(ChatStatus::Running),
            status => status,
        }
    }

    fn is_running_shown(&self, id: ChatId) -> bool {
        self.running.get(&id).is_some_and(|status| status.is_shown())
    }
}

impl Render for App {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = palette(cx);
        self.update_status(cx);
        self.sync_transcript(cx);
        let sidebar_width = self.sidebar_width(window);
        let page = match self.chats.active() {
            Some(chat) => self.chat_with_changes(chat, window, cx),
            None => self.start_page(window, cx),
        };

        let body = div()
            .flex()
            .flex_1()
            .min_h_0()
            .when(self.sidebar_size.is_open(), |this| {
                this.child(self.resizable_sidebar(sidebar_width, window, cx))
            })
            // The page is a panel set into the darker frame.
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .pr(px(space::S2))
                    .pb(px(space::S2))
                    .when(!self.sidebar_size.is_open(), |this| this.pl(px(space::S2)))
                    .child(
                        div()
                            .size_full()
                            .overflow_hidden()
                            .relative()
                            .bg(colors.background)
                            // No border: the lighter page stands out from the frame by itself.
                            .rounded(px(radius::XL))
                            .child(page),
                    ),
            );

        div()
            .flex()
            .flex_col()
            .relative()
            .size_full()
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &OpenPalette, window, cx| this.open_palette(window, cx)))
            .on_action(cx.listener(|this, _: &OpenSettings, window, cx| this.open_settings(window, cx)))
            .on_action(cx.listener(|this, _: &NewChat, window, cx| this.new_chat(window, cx)))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| this.toggle_sidebar(cx)))
            .on_action(cx.listener(|this, _: &changes_view::CloseChanges, window, cx| this.close_changes(window, cx)))
            // The whole window follows the drag, also after the sidebar is gone.
            .on_drag_move(cx.listener(|this, event: &DragMoveEvent<SidebarEdge>, window, cx| {
                this.sidebar_size.drag_to(
                    f32::from(event.event.position.x),
                    f32::from(window.viewport_size().width),
                );
                cx.notify();
            }))
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<changes_view::ChangesEdge>, window, cx| {
                    // The panel ends where the page does, one gap before the window's right side.
                    let right = f32::from(window.viewport_size().width) - space::S2;
                    this.changes_width = Some(right - f32::from(event.event.position.x));
                    cx.notify();
                }),
            )
            .bg(colors.surface)
            .font_family(cx.theme().font_family.clone())
            .text_size(px(text::BASE))
            .text_color(colors.text)
            // First, so it hears every click before anything else does.
            .child(self.autoscroll_listener(cx))
            .child(self.title_bar(cx))
            .child(body)
            // Last, so it lies over everything.
            .child(self.drop_area(cx))
    }
}

fn main() {
    application().with_assets(assets::Assets).run(|cx| {
        init(cx);
        let has_option = |option: &str, value: &str| {
            std::env::args()
                .zip(std::env::args().skip(1))
                .any(|(arg, next)| arg == option && next == value)
        };
        let look = if has_option("--theme", "light") {
            theme::Look::Light
        } else {
            theme::Look::Dark
        };
        theme::install(look, cx);
        changes_view::bind_keys(cx);
        cx.bind_keys(shortcuts::bindings());

        // Quit the process when the window is closed.
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        // Sessions end before their runtime, also when the app quits another way.
        cx.on_app_quit(|cx| {
            session_bridge::shutdown_all(cx);
            async {}
        })
        .detach();

        // `--mock` fills the app with made-up chats to review the design;
        // `--long` adds a very long one to check performance. The hidden
        // developer flag `--scripted` adds a real session driven by a script.
        let mock = std::env::args().any(|arg| arg == "--mock");
        let long = std::env::args().any(|arg| arg == "--long");
        let scripted = std::env::args().any(|arg| arg == "--scripted");
        let show_settings = has_option("--show", "settings");
        let show_diff = mock && has_option("--show", "diff");
        let options = WindowOptions {
            window_min_size: Some(size(px(MIN_WINDOW.0), px(MIN_WINDOW.1))),
            ..TitleBar::window_options()
        };
        open_window(options, cx, move |window, cx| {
            window.set_window_title("minimal code");
            let mut chats = if mock { mock::chats() } else { Chats::default() };
            if mock && long {
                // Added last, so it is the open chat.
                chats.push(mock::long_chat());
            }
            let app = cx.new(|cx| {
                let mut app = App::new(chats, window, cx);
                if !mock && !scripted {
                    app.load_settings();
                    app.load_chats();
                }
                if scripted {
                    // Added last, so it is the open chat.
                    app.open_scripted_chat(cx);
                    app.focus_prompt(window, cx);
                }
                app
            });
            if show_settings {
                let app = app.clone();
                window.defer(cx, move |window, cx| {
                    app.update(cx, |this, cx| this.open_settings(window, cx));
                });
            } else if show_diff {
                let app = app.clone();
                window.defer(cx, move |window, cx| {
                    app.update(cx, |this, cx| {
                        if let Some(id) = this.chats.active_id() {
                            this.open_changes(id, window, cx);
                        }
                    });
                });
            }
            app
        })
        .expect("failed to open window");
    });
}

/// The run's state while a model request waits to be sent again.
fn retry_label(notice: &mc_runtime::RetryNotice) -> String {
    let seconds = notice.delay_ms.div_ceil(1000);
    format!(
        "Retrying in {seconds} s · {} · {} of {}",
        notice.reason, notice.attempt, notice.max_retries
    )
}

/// What really confines the chat's commands: "Jailed" only while the system
/// sandbox runs, otherwise "Rules only".
fn sandbox_badge(status: &mc_runtime::SandboxStatus, colors: &theme::Palette) -> Div {
    let sandboxed = status.mode == mc_runtime::SandboxMode::Sandboxed;
    let (label, dot) = match (status.guarantee, &status.state) {
        (mc_runtime::Guarantee::Jailed, _) => ("Jailed", colors.success),
        (_, mc_runtime::SandboxState::Failed(_)) => ("Rules only", colors.danger),
        // Sandboxed, but it starts with the first command.
        _ if sandboxed => ("Rules only", colors.warning),
        _ => ("Rules only", colors.text_muted),
    };
    div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap(px(space::S2))
        .h(px(28.))
        .px(px(space::S3))
        .rounded_full()
        .bg(colors.raised)
        .text_size(px(text::XS))
        .text_color(colors.text_muted)
        .child(div().size(px(6.)).rounded_full().bg(dot))
        .child(label)
}

#[cfg(test)]
mod tests {
    use super::{match_ranges, retry_label};

    fn found(text: &str, query: &str) -> Vec<(usize, usize)> {
        match_ranges(text, query)
            .into_iter()
            .map(|r| (r.start, r.end))
            .collect()
    }

    #[test]
    fn matches_are_found_in_any_case_and_cut_between_characters() {
        assert_eq!(found("Parser parser", "PARSER"), [(0, 6), (7, 13)]);
        assert_eq!(found("aaa", "aa"), [(0, 2)]);
        assert_eq!(found("Übung", "üb"), [(0, 3)]);
        // One letter that becomes two in lowercase.
        assert_eq!(found("İstanbul", "stan"), [(2, 6)]);
        assert_eq!(found("İ", "i"), [(0, 2)]);
        assert!(match_ranges("Parser", "").is_empty());
        assert!(match_ranges("ab", "abc").is_empty());
    }

    #[test]
    fn a_retry_reads_as_its_wait_reason_and_count() {
        let notice = mc_runtime::RetryNotice {
            attempt: 2,
            max_retries: 3,
            delay_ms: 1_200,
            reason: "HTTP 429".into(),
        };
        assert_eq!(retry_label(&notice), "Retrying in 2 s · HTTP 429 · 2 of 3");
    }
}
