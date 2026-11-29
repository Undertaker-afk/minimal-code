// No console window next to the app in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod activity;
mod approval;
mod approval_view;
mod attachments;
mod backdrop;
mod changes;
mod changes_view;
mod chat;
mod chat_management;
mod chat_view;
mod composer;
mod dot_matrix;
mod mock;
mod run;
mod run_view;
mod settings;
mod shortcuts;
mod sidebar;
mod sidebar_size;
mod status_delay;
mod theme;

use std::cell::Cell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use chat::{ChatId, ChatStatus, Chats};
use gpui_kit::component::{
    ActiveTheme, IconName, ThemeMode, TitleBar, WindowExt,
    button::{Button, ButtonVariants},
    command::{Command, CommandItem, CommandState},
    input::{InputEvent, TextareaState},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use sidebar::SidebarEdge;
use sidebar_size::SidebarSize;
use theme::{palette, radius, space, text};

actions!(minimal_code, [OpenPalette, OpenSettings, NewChat, ToggleSidebar]);

/// The smallest window size the layout is built for: width, height.
const MIN_WINDOW: (f32, f32) = (760., 480.);
const PALETTE_WIDTH: f32 = 560.;
const START_PLACEHOLDER: &str = "Describe what you want to build …";
const CHAT_PLACEHOLDER: &str = "Reply …";

struct App {
    settings: settings::Settings,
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
    /// The input field's last measured height; the messages leave room for it.
    composer_height: Rc<Cell<f32>>,
}

impl App {
    fn new(chats: Chats, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let prompt = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 8)
                // Enter sends, Shift+Enter starts a new line.
                .submit_on_enter(true)
        });
        // Redraw on every change so the send button follows the text.
        cx.observe(&prompt, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(&prompt, window, |this, _, event, window, cx| {
            if let InputEvent::PressEnter { shift: false, .. } = event {
                this.send(window, cx);
            }
        })
        .detach();
        let mut app = Self {
            settings: settings::Settings::default(),
            chats,
            prompt,
            focus: cx.focus_handle(),
            transcripts: HashMap::new(),
            running: HashMap::new(),
            status_wake: None,
            dot_field: cx.new(|cx| dot_matrix::DotField::new(window, cx)),
            sidebar_size: SidebarSize::default(),
            changes_width: None,
            composer_height: Rc::new(Cell::new(120.)),
        };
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

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Steering is not connected yet. Keep the draft while mock work runs.
        if self.chats.active().is_some_and(|chat| chat.is_running()) {
            return;
        }
        let text = self.prompt.read(cx).value();
        let files = self
            .chats
            .draft()
            .attachments
            .iter()
            .map(|path| attachments::file_name(path))
            .collect();
        if self.chats.send(&text, files) {
            self.prompt.update(cx, |state, cx| state.set_value("", window, cx));
            self.scroll_to_latest(cx);
            self.focus_prompt(window, cx);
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
            && chat.stop()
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

    /// The Ctrl+K menu: start a new chat, or search the chats and open one.
    /// Esc closes it.
    fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) {
            return;
        }
        let state = cx.new(|cx| CommandState::new(window, cx));
        // Newest first, like the sidebar.
        let (chat_ids, items): (Vec<_>, Vec<_>) = self
            .chats
            .list()
            .iter()
            .rev()
            .map(|chat| {
                let item = CommandItem::new()
                    .label(chat.title.clone())
                    .keywords(chat.search_terms().map(SharedString::from));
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
            // The two commands come first, then the chats.
            let chat_ids = chat_ids.clone();
            let command = Command::new(&state)
                .placeholder("Search chats or choose a command …")
                .item(CommandItem::new().label("New chat").icon(IconName::Plus))
                .item(CommandItem::new().label("Settings").icon(IconName::Settings))
                .items(items.clone())
                .on_confirm(move |path, window, cx| {
                    window.close_dialog(cx);
                    app.update(cx, |this, cx| match path.row {
                        0 => this.new_chat(window, cx),
                        1 => {
                            // Open after the palette has finished closing.
                            let app = cx.entity();
                            window.defer(cx, move |window, cx| {
                                app.update(cx, |this, cx| this.open_settings(window, cx));
                            });
                        }
                        row => {
                            let row = row - 2;
                            if let Some(&id) = chat_ids.get(row) {
                                this.open_chat(id, window, cx);
                            }
                        }
                    });
                })
                .on_cancel(|window, cx| window.close_dialog(cx));
            // Centered over the page instead of the window; the builder runs on
            // every redraw, so this follows window and sidebar size changes.
            dialog.close_button(false).w(px(width)).ml(px(shift)).child(command)
        });
    }

    /// The window's own title bar: the sidebar button and the open chat's title.
    fn title_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = palette(cx);
        let (icon, action) = if self.sidebar_size.is_open() {
            (IconName::PanelLeftClose, "Hide sidebar")
        } else {
            (IconName::PanelLeftOpen, "Show sidebar")
        };
        let tooltip = format!("{action} ({})", shortcuts::label(shortcuts::TOGGLE_SIDEBAR));
        let title = self.chats.active().map(|chat| chat.title.clone());
        let folder = self.chats.active().and_then(|chat| chat.project_folder.as_ref());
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
                )
                .children(title.map(|title| {
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(text::SM))
                        .text_color(colors.text_muted)
                        .child(title)
                }))
                .children(folder.map(|path| {
                    Button::new("chat-project-folder")
                        .ghost()
                        .icon(IconName::Folder)
                        .label(attachments::file_name(path))
                        .tooltip(path.to_string_lossy().into_owned())
                        .occlude()
                })),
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
                            .bg(colors.background)
                            .border_1()
                            .border_color(colors.border)
                            .rounded(px(radius::MD))
                            .child(page),
                    ),
            );

        div()
            .flex()
            .flex_col()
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
            .child(self.title_bar(cx))
            .child(body)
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
        let mode = if has_option("--theme", "light") {
            ThemeMode::Light
        } else {
            ThemeMode::Dark
        };
        theme::install(mode, cx);
        changes_view::bind_keys(cx);
        cx.bind_keys(shortcuts::bindings());

        // Quit the process when the window is closed.
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        // `--mock` fills the app with made-up chats to review the design.
        let mock = std::env::args().any(|arg| arg == "--mock");
        let show_settings = has_option("--show", "settings");
        let show_diff = mock && has_option("--show", "diff");
        let options = WindowOptions {
            window_min_size: Some(size(px(MIN_WINDOW.0), px(MIN_WINDOW.1))),
            ..TitleBar::window_options()
        };
        open_window(options, cx, move |window, cx| {
            window.set_window_title("minimal code");
            let chats = if mock { mock::chats() } else { Chats::default() };
            let app = cx.new(|cx| App::new(chats, window, cx));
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
