//! Settings for the current run. Provider values are only applied on Save.

use std::cell::Cell;

use gpui_kit::component::{
    Icon, IconName, Selectable, Theme, ThemeMode, WindowExt,
    button::{Button, ButtonVariants},
    input::{Input, InputContentType, InputEvent, InputState},
    scroll::Scrollbar,
    scroll::ScrollbarMode,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::App;
use crate::theme::{
    self, Palette, SETTINGS_CONTENT_WIDTH, SETTINGS_FIELD_WIDTH, SETTINGS_MAX_HEIGHT, SETTINGS_MAX_WIDTH,
    SETTINGS_NAV_WIDTH, SETTINGS_STACK_BELOW, control, palette, radius, space, text,
};

const THEME: &str = "Theme";
const BASE_URL: &str = "Provider base URL";
const API_KEY: &str = "API key";
const MODEL: &str = "Model name";
const THEME_SECTION: &str = "Color theme";
const PROVIDER_SECTION: &str = "Provider connection";

// No Debug: the key must not end up in a log.
#[derive(Default, PartialEq)]
pub(crate) struct Settings {
    base_url: String,
    api_key: String,
    model: String,
}

impl Settings {
    /// What Save keeps: trimmed values with a usable base URL.
    fn cleaned(base_url: &str, api_key: &str, model: &str) -> Result<Self, &'static str> {
        let base_url = base_url.trim();
        if !valid_base_url(base_url) {
            return Err("Use an http:// or https:// URL with a host, or leave it empty.");
        }
        Ok(Self {
            base_url: base_url.into(),
            api_key: api_key.trim().into(),
            model: model.trim().into(),
        })
    }

    /// Whether the fields differ from what is saved, so closing would lose it.
    fn differs_from(&self, base_url: &str, api_key: &str, model: &str) -> bool {
        self.base_url != base_url || self.api_key != api_key || self.model != model
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Category {
    Appearance,
    Providers,
}

impl Category {
    const ALL: [Self; 2] = [Self::Appearance, Self::Providers];

    fn label(self) -> &'static str {
        match self {
            Self::Appearance => "Appearance",
            Self::Providers => "Providers",
        }
    }

    fn icon(self) -> IconName {
        match self {
            Self::Appearance => IconName::Palette,
            Self::Providers => IconName::Bot,
        }
    }

    fn matches(self, query: &str) -> bool {
        let titles: &[_] = match self {
            // The options are searchable too.
            Self::Appearance => &[THEME_SECTION, THEME, "Dark", "Light"],
            Self::Providers => &[PROVIDER_SECTION, BASE_URL, API_KEY, MODEL],
        };
        titles.iter().any(|title| self.shows(query, title))
    }

    /// A match on the category or its heading shows all of its rows.
    fn shows(self, query: &str, title: &str) -> bool {
        let heading = match self {
            Self::Appearance => THEME_SECTION,
            Self::Providers => PROVIDER_SECTION,
        };
        [self.label(), heading, title]
            .iter()
            .any(|text| text.to_ascii_lowercase().contains(query))
    }
}

/// An empty URL is allowed while the connection is not configured.
fn valid_base_url(value: &str) -> bool {
    if value.is_empty() {
        return true;
    }
    let Some((scheme, rest)) = value.split_once("://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    // Neither user info nor a port is a host.
    let host_and_port = authority.rsplit('@').next().unwrap_or_default();
    let (host, after_host) = match host_and_port.strip_prefix('[') {
        Some(ipv6) => ipv6.split_once(']').unwrap_or_default(),
        None => host_and_port.split_at(host_and_port.find(':').unwrap_or(host_and_port.len())),
    };
    let port_ok = after_host.is_empty()
        || after_host
            .strip_prefix(':')
            .is_some_and(|port| port.parse::<u16>().is_ok());
    (scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
        && !host.is_empty()
        && port_ok
        && !value.chars().any(char::is_whitespace)
}

struct SettingsView {
    app: Entity<App>,
    search: Entity<InputState>,
    category: Category,
    scroll: ScrollHandle,
    base_url: Entity<InputState>,
    api_key: Entity<InputState>,
    model: Entity<InputState>,
    revealed: bool,
    error: Option<&'static str>,
    /// A close was refused because of an unsaved draft.
    close_blocked: bool,
}

impl SettingsView {
    fn is_dirty(&self, cx: &gpui_kit::App) -> bool {
        self.app.read(cx).settings.differs_from(
            &self.base_url.read(cx).value(),
            &self.api_key.read(cx).value(),
            &self.model.read(cx).value(),
        )
    }

    /// An unsaved draft keeps the window open. The bar at the bottom, which is
    /// always in view, then asks to save or discard it.
    fn may_close(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.is_dirty(cx) {
            return true;
        }
        self.close_blocked = true;
        cx.notify();
        false
    }

    fn set_fields(&mut self, values: [String; 3], window: &mut Window, cx: &mut Context<Self>) {
        for (input, value) in [&self.base_url, &self.api_key, &self.model].into_iter().zip(values) {
            input.update(cx, |state, cx| state.set_value(value, window, cx));
        }
        self.close_blocked = false;
        self.error = None;
        self.revealed = false;
        self.api_key.update(cx, |state, cx| state.set_masked(true, window, cx));
        cx.notify();
    }

    fn discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let saved = &self.app.read(cx).settings;
        let values = [saved.base_url.clone(), saved.api_key.clone(), saved.model.clone()];
        self.set_fields(values, window, cx);
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cleaned = Settings::cleaned(
            &self.base_url.read(cx).value(),
            &self.api_key.read(cx).value(),
            &self.model.read(cx).value(),
        );
        match cleaned {
            Err(message) => {
                // Show the URL row with its error, wherever Save was pressed.
                self.error = Some(message);
                self.category = Category::Providers;
                self.search.update(cx, |search, cx| search.set_value("", window, cx));
                self.scroll.set_offset(point(px(0.), px(0.)));
                cx.notify();
            }
            Ok(settings) => {
                let values = [
                    settings.base_url.clone(),
                    settings.api_key.clone(),
                    settings.model.clone(),
                ];
                self.app.update(cx, |app, _| app.settings = settings);
                self.set_fields(values, window, cx);
            }
        }
    }

    /// Save and Discard stay in view while there is a draft or an error.
    fn draft_bar(&self, dirty: bool, cx: &mut Context<Self>) -> Option<Div> {
        let colors = palette(cx);
        let message = match (self.error, self.close_blocked) {
            (Some(_), _) => "Check the provider base URL.",
            (None, true) => "Save or discard your changes before closing.",
            (None, false) => "Unsaved provider changes.",
        };
        dirty.then(|| {
            div()
                .flex()
                .flex_shrink_0()
                .flex_wrap()
                .items_center()
                .gap(px(space::S2))
                .px(px(space::S4))
                .py(px(space::S2))
                .border_t_1()
                .border_color(colors.border)
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .items_center()
                        .gap(px(space::S2))
                        .text_size(px(text::SM))
                        .when(self.error.is_some() || self.close_blocked, |this| {
                            this.font_weight(FontWeight::BOLD)
                                .child(Icon::new(IconName::CircleAlert).size(px(control::ICON)))
                        })
                        .child(div().min_w_0().child(message)),
                )
                .child(
                    Button::new("discard-provider-settings")
                        .outline()
                        .h(px(control::ROW))
                        .px(px(space::S4))
                        .label("Discard")
                        .on_click(cx.listener(|this, _, window, cx| this.discard(window, cx))),
                )
                .child(
                    Button::new("save-provider-settings")
                        .primary()
                        .h(px(control::ROW))
                        .px(px(space::S4))
                        .label("Save")
                        .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                )
        })
    }

    fn navigation(
        &self,
        categories: &[Category],
        active: Option<Category>,
        dirty: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = palette(cx);
        div()
            .w(px(SETTINGS_NAV_WIDTH))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(space::S2))
            .p(px(space::S3))
            .bg(colors.raised)
            // The dialog does not clip its children to its rounded corners.
            .rounded_l(px(radius::MD))
            .border_r_1()
            .border_color(colors.border)
            .child(
                input("Search settings", &self.search, colors).cleanable(true).prefix(
                    Icon::new(IconName::Search)
                        .size(px(control::ICON))
                        .text_color(colors.text_muted),
                ),
            )
            .children(categories.iter().map(|&category| {
                let selected = active == Some(category);
                let unsaved = category == Category::Providers && dirty;
                Button::new(category.label())
                    .ghost()
                    .selected(selected)
                    .w_full()
                    .h(px(control::ROW))
                    .px(px(space::S2))
                    .accessibility_label(if unsaved {
                        "Providers, unsaved changes"
                    } else {
                        category.label()
                    })
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .gap(px(space::S2))
                            .text_color(if selected { colors.text } else { colors.text_muted })
                            .child(Icon::new(category.icon()).size(px(control::ICON)))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .items_start()
                                    .text_size(px(text::BASE))
                                    .child(div().font_weight(FontWeight::SEMIBOLD).child(category.label()))
                                    .children(
                                        unsaved.then(|| caption("Unsaved changes", colors).text_size(px(text::XS))),
                                    ),
                            ),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.category = category;
                        this.scroll.set_offset(point(px(0.), px(0.)));
                        cx.notify();
                    }))
            }))
    }

    fn appearance(&self, narrow: bool, cx: &mut Context<Self>) -> Div {
        let colors = palette(cx);
        let mode = Theme::global(cx).mode;
        let buttons = div().flex().gap(px(space::S2)).children(
            [
                (ThemeMode::Dark, "Dark", IconName::Moon),
                (ThemeMode::Light, "Light", IconName::Sun),
            ]
            .into_iter()
            .map(|(choice, label, icon)| {
                // The chosen theme is the filled button.
                let button = Button::new(label);
                let button = if choice == mode {
                    button.primary()
                } else {
                    button.outline()
                };
                button
                    .toggled(choice == mode)
                    .h(px(control::ROW))
                    .px(px(space::S3))
                    .icon(icon)
                    .label(label)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if Theme::global(cx).mode != choice {
                            theme::set_mode(choice, cx);
                            this.app.update(cx, |app, cx| {
                                app.dot_field.update(cx, |_, cx| cx.notify());
                                app.prompt.update(cx, |_, cx| cx.notify());
                                cx.notify();
                            });
                            window.refresh();
                            cx.notify();
                        }
                    }))
            }),
        );
        section(THEME_SECTION, colors).child(card(colors).child(setting_row(
            THEME,
            "Choose how the app looks for this run.",
            buttons,
            narrow,
            colors,
        )))
    }

    fn providers(&self, query: &str, narrow: bool, cx: &mut Context<Self>) -> Div {
        let colors = palette(cx);
        let rows = [
            (
                BASE_URL,
                self.error.unwrap_or("The HTTP or HTTPS endpoint for your provider."),
                input(BASE_URL, &self.base_url, colors)
                    .content_type(InputContentType::Url)
                    .into_any_element(),
            ),
            (
                API_KEY,
                "Optional credential for the provider.",
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::S2))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(input(API_KEY, &self.api_key, colors).content_type(InputContentType::Password)),
                    )
                    .child(
                        Button::new("reveal-api-key")
                            .outline()
                            .h(px(control::ROW))
                            .flex_shrink_0()
                            .label(if self.revealed { "Hide" } else { "Show" })
                            .icon(if self.revealed { IconName::EyeOff } else { IconName::Eye })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.revealed = !this.revealed;
                                this.api_key
                                    .update(cx, |state, cx| state.set_masked(!this.revealed, window, cx));
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            ),
            (
                MODEL,
                "The model identifier used by your provider.",
                input(MODEL, &self.model, colors).into_any_element(),
            ),
        ];
        let rows = rows
            .into_iter()
            .filter(|(title, ..)| Category::Providers.shows(query, title));
        let card = card(colors).children(rows.enumerate().map(|(index, (title, description, field))| {
            let field = div()
                .when(narrow, |this| this.w_full())
                .when(!narrow, |this| this.w(px(SETTINGS_FIELD_WIDTH)))
                .child(field);
            setting_row(title, description, field, narrow, colors)
                .when(index > 0, |this| this.border_t_1().border_color(colors.border))
        }));

        section(PROVIDER_SECTION, colors)
            .child(
                div()
                    .px(px(space::S4))
                    .child(caption("Nothing is stored on disk. No backend is connected.", colors)),
            )
            .child(card)
    }
}

fn input(label: &'static str, state: &Entity<InputState>, colors: &Palette) -> Input {
    Input::new(state)
        .aria_label(label)
        .bg(colors.background)
        // A minimum, because the component sets its own height.
        .min_h(px(control::ROW))
}

fn caption(label: &'static str, colors: &Palette) -> Div {
    div().text_size(px(text::SM)).text_color(colors.text_muted).child(label)
}

fn section(title: &'static str, colors: &Palette) -> Div {
    div()
        .w_full()
        .max_w(px(SETTINGS_CONTENT_WIDTH))
        .flex()
        .flex_col()
        .gap(px(space::S3))
        .text_color(colors.text)
        .child(
            div()
                .px(px(space::S4))
                .text_size(px(text::SECTION))
                .font_weight(FontWeight::BOLD)
                .child(title),
        )
}

fn card(colors: &Palette) -> Div {
    div()
        .flex()
        .flex_col()
        .rounded(px(radius::MD))
        .border_1()
        .border_color(colors.border)
        .bg(colors.raised)
}

fn setting_row(
    title: &'static str,
    description: &'static str,
    control: impl IntoElement,
    narrow: bool,
    colors: &Palette,
) -> Div {
    div()
        .flex()
        .gap(px(space::S3))
        .p(px(space::S4))
        .when(narrow, |this| this.flex_col().items_start())
        .when(!narrow, |this| this.items_center())
        .child(
            div()
                .when(!narrow, |this| this.flex_1())
                .min_w_0()
                .child(div().font_weight(FontWeight::BOLD).child(title))
                .child(caption(description, colors)),
        )
        .child(div().flex_shrink_0().when(narrow, |this| this.w_full()).child(control))
}

fn dialog_size(window: &Window) -> Size<Pixels> {
    let viewport = window.viewport_size();
    size(
        (viewport.width - px(space::S6 * 2.)).min(px(SETTINGS_MAX_WIDTH)),
        (viewport.height - px(space::S8 * 2.)).min(px(SETTINGS_MAX_HEIGHT)),
    )
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = palette(cx);
        let query = self.search.read(cx).value().trim().to_ascii_lowercase();
        let categories: Vec<_> = Category::ALL
            .into_iter()
            .filter(|category| category.matches(&query))
            .collect();
        let active = categories
            .iter()
            .copied()
            .find(|&category| category == self.category)
            .or_else(|| categories.first().copied());
        if let Some(category) = active {
            self.category = category;
        }
        let dirty = self.is_dirty(cx);
        let narrow = dialog_size(window).width - px(SETTINGS_NAV_WIDTH) < px(SETTINGS_STACK_BELOW);
        let content = match active {
            Some(Category::Appearance) => self.appearance(narrow, cx),
            Some(Category::Providers) => self.providers(&query, narrow, cx),
            None => caption("No matching settings.", colors),
        };
        let breadcrumb = div()
            .flex()
            .items_center()
            .gap(px(space::S2))
            .child(div().text_color(colors.text_muted).child("Settings"))
            .children(active.map(|category| {
                div()
                    .flex()
                    .gap(px(space::S2))
                    .child(div().text_color(colors.text_muted).child("/"))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(category.label()))
            }));

        div()
            .size_full()
            .min_h_0()
            .flex()
            .text_size(px(text::BASE))
            .child(self.navigation(&categories, active, dirty, cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .child(
                        div()
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .justify_between()
                            .px(px(space::S4))
                            .py(px(space::S2))
                            .border_b_1()
                            .border_color(colors.border)
                            .child(breadcrumb)
                            .child(
                                Button::new("close-settings")
                                    .ghost()
                                    .size(px(control::ROW))
                                    .icon(IconName::Close)
                                    .tooltip("Close Settings (Esc)")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        if this.may_close(cx) {
                                            window.close_dialog(cx);
                                        }
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .child(
                                div()
                                    .id("settings-content")
                                    .size_full()
                                    .overflow_y_scroll()
                                    .track_scroll(&self.scroll)
                                    .child(div().w_full().flex().justify_center().p(px(space::S6)).child(content)),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .right_0()
                                    .h_full()
                                    .w(px(space::S3))
                                    // Always there when content is cut off.
                                    .child(Scrollbar::vertical(&self.scroll).mode(ScrollbarMode::Always)),
                            ),
                    )
                    .children(self.draft_bar(dirty, cx)),
            )
    }
}

impl App {
    pub(crate) fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) {
            return;
        }
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search settings"));
        let base_url = cx.new(|cx| InputState::new(window, cx).default_value(self.settings.base_url.clone()));
        let api_key = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(self.settings.api_key.clone())
                .masked(true)
        });
        let model = cx.new(|cx| InputState::new(window, cx).default_value(self.settings.model.clone()));
        let app = cx.entity();
        let view = cx.new(|cx: &mut Context<SettingsView>| {
            cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.scroll.set_offset(point(px(0.), px(0.)));
                    cx.notify();
                }
            })
            .detach();
            cx.subscribe(&base_url, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.error = None;
                    this.close_blocked = false;
                    cx.notify();
                }
            })
            .detach();
            for input in [&api_key, &model] {
                cx.subscribe(input, |this, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.close_blocked = false;
                        cx.notify();
                    }
                })
                .detach();
            }
            SettingsView {
                app,
                search: search.clone(),
                category: Category::Appearance,
                scroll: ScrollHandle::new(),
                base_url,
                api_key,
                model,
                revealed: false,
                error: None,
                close_blocked: false,
            }
        });
        let needs_focus = Cell::new(true);
        window.open_dialog(cx, move |dialog, window, cx| {
            if needs_focus.replace(false) {
                search.update(cx, |input, cx| input.focus(window, cx));
            }
            let size = dialog_size(window);
            let view = view.clone();
            let closing = view.clone();
            dialog
                .centered()
                .w(size.width)
                .h(size.height)
                .p_0()
                .overflow_hidden()
                .close_button(false)
                .overlay_closable(false)
                // Enter must not close the dialog, but still reach focused buttons.
                .on_ok(|_, _, cx| {
                    cx.propagate();
                    false
                })
                .on_cancel(move |_, _, cx| closing.update(cx, |view, cx| view.may_close(cx)))
                .content(move |content, _, _| content.min_h_0().child(view.clone()))
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{API_KEY, Category, MODEL, Settings};

    #[test]
    fn headings_are_searchable_and_show_their_rows() {
        assert!(Category::Appearance.matches("color theme"));
        assert!(Category::Providers.matches("connection"));
        assert!(Category::Providers.shows("connection", MODEL));
    }

    #[test]
    fn save_trims_every_field_and_rejects_a_bad_url() {
        let saved = Settings::cleaned(" https://provider.example/v1 ", " key \n", " model ").ok();
        let expected = Settings {
            base_url: "https://provider.example/v1".into(),
            api_key: "key".into(),
            model: "model".into(),
        };
        assert!(saved == Some(expected));
        assert!(Settings::cleaned("provider.example", "key", "model").is_err());
    }

    #[test]
    fn only_a_changed_field_counts_as_a_draft() {
        let saved = Settings::default();
        assert!(!saved.differs_from("", "", ""));
        assert!(saved.differs_from("h", "", ""));
        assert!(saved.differs_from("", "k", ""));
        assert!(saved.differs_from("", "", "m"));
    }

    #[test]
    fn theme_options_are_searchable() {
        assert!(Category::Appearance.matches("dark"));
        assert!(Category::Appearance.matches("light"));
        assert!(!Category::Providers.matches("dark"));
    }

    #[test]
    fn searches_categories_and_setting_titles() {
        let providers = Category::Providers;
        assert!(providers.matches("providers"));
        assert!(providers.matches("api key"));
        assert!(providers.shows("providers", MODEL));
        assert!(providers.shows("api key", API_KEY));
        assert!(!providers.shows("api key", MODEL));
        assert!(!Category::Appearance.matches("api key"));
    }

    #[test]
    fn validates_optional_http_base_urls() {
        for value in [
            "",
            "http://localhost:8080/v1",
            "http://[::1]:8080",
            "http://user@host.example",
            "https://provider.example/v1",
            "HTTPS://provider.example",
        ] {
            assert!(super::valid_base_url(value));
        }
        for value in [
            "provider.example",
            "ftp://provider.example",
            "https://",
            "http:///v1",
            "https://?q=x",
            "https://bad host/v1",
            "http://:80",
            "https://@",
            "http://[]:80",
            "http://host:abc",
            "http://host:70000",
            "http://[::1]junk",
        ] {
            assert!(!super::valid_base_url(value));
        }
    }
}
