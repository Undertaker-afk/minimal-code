#![allow(clippy::type_complexity)]
//! Settings for the current run. Provider values are only applied on Save.

mod advanced;
mod catalog;
mod logos;
mod status;
mod store;

use std::cell::Cell;

use catalog::{Catalog, ModelItem, Pick, ProviderItem};
use gpui_kit::component::{
    Disableable as _, Icon, IconName, Selectable, WindowExt,
    button::{Button, ButtonVariants},
    input::{Input, InputContentType, InputEvent, InputState},
    scroll::Scrollbar,
    scroll::ScrollbarMode,
    select::{SearchableVec, Select, SelectEvent, SelectState},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use mc_runtime::SecretString;

use crate::App;
use crate::shortcuts::SendKey;
use crate::theme::{
    self, Palette, SETTINGS_CONTENT_WIDTH, SETTINGS_FIELD_WIDTH, SETTINGS_MAX_HEIGHT, SETTINGS_MAX_WIDTH,
    SETTINGS_NAV_WIDTH, SETTINGS_STACK_BELOW, control, palette, radius, space, text,
};

const THEME: &str = "Theme";
const PROVIDER: &str = "Provider";
const CATALOG_MODEL: &str = "Model";
const BASE_URL: &str = "Provider base URL";
const API_KEY: &str = "API key";
const MODEL: &str = "Model name";
const AUTH: &str = "Authentication";
const THEME_SECTION: &str = "Color theme";
const PROVIDER_SECTION: &str = "Provider connection";
const STATUS: &str = "Connection status";
const SEND_KEY: &str = "Send message with";
const CHAT_SECTION: &str = "Message input";

fn pick_key_change(api_key_typed: &str, removal_marked: bool) -> store::KeyChange {
    let trimmed = api_key_typed.trim();
    if !trimmed.is_empty() {
        store::KeyChange::Replace(SecretString::new(trimmed.to_string()))
    } else if removal_marked {
        store::KeyChange::Remove
    } else {
        store::KeyChange::Keep
    }
}

// No Debug: the key must not end up in a log.
#[derive(Default, PartialEq, Clone)]
pub(crate) struct Settings {
    base_url: String,
    model: String,
    key: store::KeyState,
    keyless: bool,
}

impl From<store::Connection> for Settings {
    fn from(connection: store::Connection) -> Self {
        Self {
            base_url: connection.base_url,
            model: connection.model,
            key: connection.key,
            keyless: connection.keyless,
        }
    }
}

/// The color of a connection state: green when it works, amber while it was
/// never tested or is incomplete, red when it failed. None while it is tested.
fn status_color(current: &status::Status, colors: &Palette) -> Option<Hsla> {
    match current {
        status::Status::Connected { .. } => Some(colors.success),
        status::Status::Failed(_) => Some(colors.danger),
        status::Status::Unknown | status::Status::NotConfigured => Some(colors.warning),
        status::Status::Testing => None,
    }
}

/// Saves a connection the way the dialog does.
#[cfg(test)]
pub(crate) fn save_connection_for_test(
    settings_store: &mc_runtime::RuntimeSettings,
    base_url: &str,
    model: &str,
    key: Option<SecretString>,
) {
    let change = key.map_or(store::KeyChange::Keep, store::KeyChange::Replace);
    store::save(settings_store, base_url, model, change).expect("saved");
}

/// The key field never holds a saved key; the placeholder says there is one.
fn key_placeholder(key: &store::KeyState) -> &'static str {
    match key {
        store::KeyState::Saved => "Saved. Type to replace.",
        _ => "",
    }
}

impl Settings {
    /// What Save keeps: trimmed values with a usable base URL.
    fn cleaned(base_url: &str, model: &str) -> Result<(String, String), &'static str> {
        let base_url = base_url.trim();
        if !valid_base_url(base_url) {
            return Err(
                "Use an https:// URL (http:// only for this computer or your own network) with a host and without a user name or password, or leave it empty.",
            );
        }
        Ok((base_url.to_string(), model.trim().to_string()))
    }

    /// Whether the fields differ from what is saved, so closing would lose it.
    fn differs_from(&self, base_url: &str, api_key_typed: &str, model: &str, removal_marked: bool) -> bool {
        self.base_url.trim_end_matches('/') != base_url.trim().trim_end_matches('/')
            || self.model.trim() != model.trim()
            || !api_key_typed.trim().is_empty()
            || removal_marked
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Category {
    Appearance,
    Chat,
    Providers,
    Sandbox,
    Retries,
}

impl Category {
    const ALL: [Self; 5] = [
        Self::Appearance,
        Self::Chat,
        Self::Providers,
        Self::Sandbox,
        Self::Retries,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Appearance => "Appearance",
            Self::Chat => "Chat",
            Self::Providers => "Providers",
            Self::Sandbox => "Sandbox",
            Self::Retries => "Retries",
        }
    }

    fn icon(self) -> IconName {
        match self {
            Self::Appearance => IconName::Palette,
            Self::Chat => IconName::ArrowUp,
            Self::Providers => IconName::Bot,
            Self::Sandbox => IconName::SquareTerminal,
            Self::Retries => IconName::RotateCw,
        }
    }

    fn matches(self, query: &str) -> bool {
        let titles: &[_] = match self {
            // The options are searchable too.
            Self::Appearance => &[THEME_SECTION, THEME, "Dark", "Light"],
            // "Enter" is found on every system, also where the key is shown as a symbol.
            Self::Chat => &[CHAT_SECTION, SEND_KEY, "Enter"],
            Self::Providers => &[
                PROVIDER_SECTION,
                PROVIDER,
                CATALOG_MODEL,
                BASE_URL,
                AUTH,
                API_KEY,
                MODEL,
                STATUS,
            ],
            Self::Sandbox => &[
                advanced::SANDBOX_SECTION,
                advanced::RUN_COMMANDS,
                advanced::NETWORK_SECTION,
                advanced::ALLOWED,
                advanced::BLOCKED,
                advanced::ASK_TIMEOUT,
            ],
            Self::Retries => &[advanced::RETRY_SECTION],
        };
        titles.iter().any(|title| self.shows(query, title))
            || self == Self::Retries && advanced::RETRY_TITLES.iter().any(|title| self.shows(query, title))
            || self == Self::Chat && SendKey::ALL.iter().any(|key| self.shows(query, &key.label()))
    }

    /// A match on the category or its heading shows all of its rows.
    fn shows(self, query: &str, title: &str) -> bool {
        let heading = match self {
            Self::Appearance => THEME_SECTION,
            Self::Chat => CHAT_SECTION,
            Self::Providers => PROVIDER_SECTION,
            Self::Sandbox => advanced::SANDBOX_SECTION,
            Self::Retries => advanced::RETRY_SECTION,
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
    // User info could hold a password, and the URL is saved as plain text.
    if authority.contains('@') {
        return false;
    }
    // A port is not part of the host.
    let (host, after_host) = match authority.strip_prefix('[') {
        Some(ipv6) => ipv6.split_once(']').unwrap_or_default(),
        None => authority.split_at(authority.find(':').unwrap_or(authority.len())),
    };
    let port_ok = after_host.is_empty()
        || after_host
            .strip_prefix(':')
            .is_some_and(|port| port.parse::<u16>().is_ok());
    let scheme_ok = if scheme.eq_ignore_ascii_case("https") {
        true
    } else if scheme.eq_ignore_ascii_case("http") {
        http_host_allowed(host)
    } else {
        false
    };
    scheme_ok && !host.is_empty() && port_ok && !value.chars().any(char::is_whitespace)
}

/// Plain HTTP is only safe on this computer or the user's own network.
fn http_host_allowed(host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    if host == "localhost" || host.ends_with(".localhost") || host.ends_with(".local") {
        return true;
    }
    if let Ok(ipv4) = host.parse::<std::net::Ipv4Addr>() {
        return ipv4.is_loopback() || ipv4.is_private() || ipv4.is_link_local();
    }
    if let Ok(ipv6) = host.parse::<std::net::Ipv6Addr>() {
        let first = ipv6.segments()[0];
        return ipv6.is_loopback() || (first & 0xfe00) == 0xfc00;
    }
    false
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
    url_error: Option<SharedString>,
    /// A failed load or save.
    error: Option<SharedString>,
    /// A close was refused because of an unsaved draft.
    close_blocked: bool,
    saving: bool,
    removal_marked: bool,
    /// Created once the catalog is loaded.
    provider_select: Option<Entity<SelectState<SearchableVec<ProviderItem>>>>,
    model_select: Option<Entity<SelectState<SearchableVec<ModelItem>>>>,
    pick: Option<Pick>,
    /// A typed key was cleared because another provider was picked.
    key_cleared: bool,
    /// The Sandbox and Retries fields, once one of those pages opened.
    advanced: Option<advanced::Advanced>,
    /// The provider's model list, once asked for: ids, or why there are none.
    models: Option<Result<Vec<String>, String>>,
    loading_models: bool,
}

impl SettingsView {
    /// Starts the one download of this run, or a retry after a failure.
    fn load_catalog(&mut self, cx: &mut Context<Self>) {
        if matches!(cx.try_global::<Catalog>(), Some(Catalog::Loading | Catalog::Loaded(_))) {
            return;
        }
        cx.set_global(Catalog::Loading);
        let download = cx.background_spawn(async { catalog::fetch() });
        cx.spawn(async move |_, cx| {
            let providers = match download.await {
                Ok(providers) => providers,
                Err(message) => return cx.update(|cx| cx.set_global(Catalog::Failed(message))),
            };
            let ids: Vec<String> = providers.iter().map(|provider| provider.id.clone()).collect();
            cx.update(|cx| cx.set_global(Catalog::Loaded(providers.into())));
            // The list is usable at once; the logos follow in batches, so the first
            // ones show up while the rest still load and one slow logo holds nobody.
            for batch in ids.chunks(logos::BATCH) {
                let batch = batch.to_vec();
                let found = cx.background_spawn(async move { logos::fetch_all(&batch) }).await;
                cx.update(|cx| {
                    let mut all = cx
                        .try_global::<logos::LogoStore>()
                        .map(|store| store.0.clone())
                        .unwrap_or_default();
                    all.extend(found);
                    cx.set_global(logos::LogoStore(all));
                });
            }
        })
        .detach();
    }

    fn providers_loaded<'a>(&self, cx: &'a gpui_kit::App) -> Option<&'a std::rc::Rc<[catalog::Provider]>> {
        match cx.try_global::<Catalog>() {
            Some(Catalog::Loaded(providers)) => Some(providers),
            _ => None,
        }
    }

    /// Prefills the fields for a catalog provider; Custom keeps them for manual entry.
    /// A typed key never moves silently to another provider.
    fn choose_provider(&mut self, pick: Pick, window: &mut Window, cx: &mut Context<Self>) {
        if self.pick == Some(pick) {
            return;
        }
        self.pick = Some(pick);
        self.model_select = None;
        if let Pick::Provider(index) = pick
            && let Some(provider) = self.providers_loaded(cx).and_then(|providers| providers.get(index))
        {
            let base_url = provider.api.clone().unwrap_or_default();
            let items = SearchableVec::new(catalog::model_items(&provider.models));
            self.base_url
                .update(cx, |state, cx| state.set_value(base_url, window, cx));
            self.model.update(cx, |state, cx| state.set_value("", window, cx));
            let select = cx.new(|cx| SelectState::new(items, None, window, cx).searchable(true));
            cx.subscribe_in(&select, window, |this, _, event: &SelectEvent<_>, window, cx| {
                if let SelectEvent::Confirm(Some(index)) = event {
                    this.choose_model(*index, window, cx);
                }
            })
            .detach();
            self.model_select = Some(select);
        }
        if !self.api_key.read(cx).value().is_empty() {
            self.api_key.update(cx, |state, cx| state.set_value("", window, cx));
            self.key_cleared = true;
        }
        cx.notify();
    }

    fn choose_model(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Pick::Provider(provider)) = self.pick else {
            return;
        };
        let id = self
            .providers_loaded(cx)
            .and_then(|providers| providers.get(provider)?.models.get(index))
            .map(|model| model.id.clone());
        if let Some(id) = id {
            self.model.update(cx, |state, cx| state.set_value(id, window, cx));
        }
    }

    /// Creates the provider picker the first time the catalog is there.
    fn provider_select(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.provider_select.is_some() {
            return;
        }
        let Some(items) = self
            .providers_loaded(cx)
            .map(|providers| catalog::provider_items(providers))
        else {
            return;
        };
        let select = cx.new(|cx| SelectState::new(SearchableVec::new(items), None, window, cx).searchable(true));
        cx.subscribe_in(&select, window, |this, _, event: &SelectEvent<_>, window, cx| {
            if let SelectEvent::Confirm(Some(pick)) = event {
                this.choose_provider(*pick, window, cx);
            }
        })
        .detach();
        // A saved connection to a catalog provider is shown as chosen, with its logo.
        let saved = self.app.read(cx).settings.base_url.clone();
        let found = self
            .providers_loaded(cx)
            .and_then(|providers| catalog::provider_for_url(providers, &saved));
        if self.pick.is_none()
            && let Some(index) = found
        {
            // Set first: choosing a provider would otherwise refill the fields.
            self.pick = Some(Pick::Provider(index));
            select.update(cx, |state, cx| {
                state.set_selected_value(&Pick::Provider(index), window, cx)
            });
        }
        self.provider_select = Some(select);
    }

    fn is_dirty(&self, cx: &gpui_kit::App) -> bool {
        self.app.read(cx).settings.differs_from(
            &self.base_url.read(cx).value(),
            &self.api_key.read(cx).value(),
            &self.model.read(cx).value(),
            self.removal_marked,
        )
    }

    /// An unsaved draft keeps the window open. The bar at the bottom, which is
    /// always in view, then asks to save or discard it.
    fn may_close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.saving {
            return false;
        }
        if !self.is_dirty(cx) {
            return true;
        }
        self.close_blocked = true;
        cx.notify();
        false
    }

    fn set_fields(&mut self, base_url: String, model: String, window: &mut Window, cx: &mut Context<Self>) {
        self.base_url
            .update(cx, |state, cx| state.set_value(base_url, window, cx));
        self.model.update(cx, |state, cx| state.set_value(model, window, cx));
        self.api_key.update(cx, |state, cx| state.set_value("", window, cx));
        let placeholder = key_placeholder(&self.app.read(cx).settings.key);
        self.api_key
            .update(cx, |state, cx| state.set_placeholder(placeholder, window, cx));
        self.close_blocked = false;
        self.url_error = None;
        self.error = None;
        self.revealed = false;
        self.key_cleared = false;
        self.removal_marked = false;
        self.api_key.update(cx, |state, cx| state.set_masked(true, window, cx));
        cx.notify();
    }

    fn discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let saved = self.app.read(cx).settings.clone();
        self.set_fields(saved.base_url.clone(), saved.model.clone(), window, cx);
        // The picks belonged to the draft.
        self.pick = None;
        self.model_select = None;
        if let Some(select) = &self.provider_select {
            select.update(cx, |state, cx| state.set_selected_index(None, window, cx));
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving || self.app.read(cx).settings_unreadable {
            return;
        }
        let (base_url, model) = match Settings::cleaned(&self.base_url.read(cx).value(), &self.model.read(cx).value()) {
            Err(message) => {
                // Show the URL row with its error, wherever Save was pressed.
                self.url_error = Some(message.into());
                self.category = Category::Providers;
                self.search.update(cx, |search, cx| search.set_value("", window, cx));
                self.scroll.set_offset(point(px(0.), px(0.)));
                cx.notify();
                return;
            }
            Ok(cleaned) => cleaned,
        };
        let change = pick_key_change(&self.api_key.read(cx).value(), self.removal_marked);
        let Some(settings_store) = self.app.read(cx).settings_store.clone() else {
            // Demo runs keep the draft in memory and drop a typed key.
            let settings = Settings {
                base_url,
                model,
                key: store::KeyState::None,
                keyless: false,
            };
            self.saved(settings, window, cx);
            return;
        };
        self.saving = true;
        self.error = None;
        cx.notify();
        // The keychain and the settings file block. After a failure the old key
        // may already be gone, so read back what is really stored.
        let task = cx.background_spawn(async move {
            let result = store::save(&settings_store, &base_url, &model, change);
            let stored = match &result {
                Ok(_) => None,
                Err(_) => store::load(&settings_store).ok(),
            };
            (result, stored)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (result, stored) = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.saving = false;
                match result {
                    Ok(connection) => this.saved(connection.into(), window, cx),
                    Err(message) => {
                        // The draft, with a typed key, stays for another try.
                        if let Some(connection) = stored {
                            let settings = Settings::from(connection);
                            // A failed save may already have removed the old key.
                            this.removal_marked &= settings.key == store::KeyState::Saved;
                            let placeholder = key_placeholder(&settings.key);
                            this.api_key
                                .update(cx, |state, cx| state.set_placeholder(placeholder, window, cx));
                            this.app.update(cx, |app, _| app.settings = settings);
                        }
                        this.error = Some(message.into());
                        // What is stored may have changed; the old result is void.
                        status::reset(cx);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn saved(&mut self, settings: Settings, window: &mut Window, cx: &mut Context<Self>) {
        let (base_url, model) = (settings.base_url.clone(), settings.model.clone());
        self.app.update(cx, |app, _| {
            app.settings = settings;
            app.settings_error = None;
        });
        self.set_fields(base_url, model, window, cx);
        self.test_connection(cx);
    }

    /// Tests what is saved; demo runs have nothing saved to test.
    fn test_connection(&mut self, cx: &mut Context<Self>) {
        if let Some(settings_store) = self.app.read(cx).settings_store.clone() {
            status::start(settings_store, cx);
        }
    }

    fn status_row(&self, cx: &mut Context<Self>) -> (&'static str, SharedString, AnyElement) {
        let demo = self.app.read(cx).settings_store.is_none();
        let current = status::current(cx);
        let testing = current == status::Status::Testing;
        let mut note = if demo {
            "Not available in demo runs.".to_owned()
        } else {
            current.label()
        };
        if !demo && self.is_dirty(cx) {
            note.push_str(" Save to test your changes.");
        }
        // The state also has a symbol, so it can be told apart without its color.
        let symbol = match current {
            status::Status::Connected { .. } => Some(IconName::CircleCheck),
            status::Status::Failed(_) => Some(IconName::CircleX),
            status::Status::Unknown | status::Status::NotConfigured => Some(IconName::TriangleAlert),
            status::Status::Testing => None,
        };
        let tone = status_color(&current, palette(cx));
        let control = div()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(space::S2))
            .children(symbol.map(|symbol| {
                Icon::new(symbol)
                    .size(px(control::ICON))
                    .when_some(tone, |icon, tone| icon.text_color(tone))
            }))
            .child(
                Button::new("test-connection")
                    .outline()
                    .h(px(control::ROW))
                    .px(px(space::S3))
                    .icon(IconName::RefreshCw)
                    .label(if testing { "Testing…" } else { "Test connection" })
                    .disabled(demo || testing || self.saving)
                    .on_click(cx.listener(|this, _, _, cx| this.test_connection(cx))),
            );
        (STATUS, note.into(), control.into_any_element())
    }

    /// Reads the saved settings again after a failed load. Only a successful read
    /// switches saving back on.
    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(settings_store) = self.app.read(cx).settings_store.clone() else {
            return;
        };
        self.error = None;
        cx.notify();
        let task = cx.background_spawn(async move { store::load(&settings_store) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(connection) => {
                    let settings = Settings::from(connection);
                    let (base_url, model) = (settings.base_url.clone(), settings.model.clone());
                    this.app.update(cx, |app, _| {
                        app.settings = settings;
                        app.settings_error = None;
                        app.settings_unreadable = false;
                    });
                    this.set_fields(base_url, model, window, cx);
                    status::reset(cx);
                }
                Err(message) => {
                    this.error = Some(format!("Settings could not be loaded: {message}").into());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Save and Discard stay in view while there is a draft or an error.
    fn draft_bar(&self, dirty: bool, cx: &mut Context<Self>) -> Option<Div> {
        let colors = palette(cx);
        let unreadable = self.app.read(cx).settings_unreadable;
        let failed = unreadable || self.url_error.is_some() || self.error.is_some();
        let message: SharedString = match (&self.url_error, &self.error) {
            _ if unreadable => {
                "Your saved settings could not be read, so saving is off. Repair the file, then retry.".into()
            }
            _ if self.saving => "Saving…".into(),
            (Some(_), _) => "Check the provider base URL.".into(),
            (None, Some(error)) => error.clone(),
            _ if self.close_blocked => "Save or discard your changes before closing.".into(),
            _ => "Unsaved provider changes.".into(),
        };
        (dirty || failed).then(|| {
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
                        .when(failed || self.close_blocked, |this| {
                            this.font_weight(FontWeight::BOLD)
                                .child(Icon::new(IconName::CircleAlert).size(px(control::ICON)))
                        })
                        .child(div().min_w_0().child(message)),
                )
                .when(unreadable, |bar| {
                    bar.child(
                        Button::new("retry-load-settings")
                            .outline()
                            .h(px(control::ROW))
                            .px(px(space::S4))
                            .icon(IconName::RefreshCw)
                            .label("Retry")
                            .on_click(cx.listener(|this, _, window, cx| this.reload(window, cx))),
                    )
                })
                .when(!unreadable, |bar| {
                    bar.child(
                        Button::new("discard-provider-settings")
                            .outline()
                            .h(px(control::ROW))
                            .px(px(space::S4))
                            .label("Discard")
                            .disabled(self.saving)
                            .on_click(cx.listener(|this, _, window, cx| this.discard(window, cx))),
                    )
                    .child(
                        Button::new("save-provider-settings")
                            .primary()
                            .h(px(control::ROW))
                            .px(px(space::S4))
                            .label(if self.saving { "Saving…" } else { "Save" })
                            .disabled(self.saving)
                            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                    )
                })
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
        let chosen = theme::look(cx);
        let buttons = div().flex().gap(px(space::S2)).children(theme::Look::ALL.map(|choice| {
            let label = choice.label();
            let icon = match choice {
                theme::Look::Dark => IconName::Moon,
                theme::Look::Light => IconName::Sun,
            };
            // The chosen theme is the filled button.
            let button = Button::new(label);
            let button = if choice == chosen {
                button.primary()
            } else {
                button.outline()
            };
            button
                .toggled(choice == chosen)
                .h(px(control::ROW))
                .px(px(space::S3))
                .icon(icon)
                .label(label)
                .on_click(cx.listener(move |this, _, window, cx| {
                    if theme::look(cx) != choice {
                        theme::set_look(choice, cx);
                        this.app.update(cx, |app, cx| {
                            app.dot_field.update(cx, |_, cx| cx.notify());
                            app.prompt.update(cx, |_, cx| cx.notify());
                            cx.notify();
                        });
                        window.refresh();
                        cx.notify();
                    }
                }))
        }));
        section(THEME_SECTION, colors).child(card(colors).child(setting_row(
            THEME,
            "Choose how the app looks for this run.",
            buttons,
            narrow,
            colors,
        )))
    }

    /// Applies at once, like the theme.
    fn chat(&self, narrow: bool, cx: &mut Context<Self>) -> Div {
        let colors = palette(cx);
        let chosen = self.app.read(cx).send_key;
        let buttons = div().flex().gap(px(space::S2)).children(SendKey::ALL.map(|choice| {
            let label = SharedString::from(choice.label());
            // The chosen key is the filled button, like the chosen theme.
            let button = Button::new(label.clone());
            let button = if choice == chosen {
                button.primary()
            } else {
                button.outline()
            };
            button
                .toggled(choice == chosen)
                .h(px(control::ROW))
                .px(px(space::S3))
                .label(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.app.update(cx, |app, cx| app.set_send_key(choice, cx));
                    cx.notify();
                }))
        }));
        section(CHAT_SECTION, colors).child(card(colors).child(setting_row(
            SEND_KEY,
            format!("{} starts a new line.", chosen.new_line_label()),
            buttons,
            narrow,
            colors,
        )))
    }

    /// The Models.dev pickers; manual entry below works in every state.
    fn catalog_rows(&self, cx: &mut Context<Self>) -> Vec<(&'static str, SharedString, AnyElement)> {
        let (description, control) = match cx.try_global::<Catalog>() {
            Some(Catalog::Loaded(providers)) => {
                let description = match self.pick {
                    Some(Pick::Provider(index)) => providers.get(index).map(|provider| provider.details().into()),
                    _ => None,
                };
                // The closed picker shows text only, so the chosen logo stands beside it.
                let chosen = match self.pick {
                    Some(Pick::Provider(index)) => providers.get(index).map(|provider| provider.id.as_str()),
                    _ => None,
                };
                // A dot on the logo tells the saved connection's state at a glance.
                let tone = status_color(&status::current(cx), palette(cx));
                let logo = chosen.map(|id| {
                    let background = palette(cx).background;
                    div()
                        .relative()
                        .flex_shrink_0()
                        .child(logos::mark(Some(id), cx))
                        .children(tone.map(|tone| {
                            div()
                                .absolute()
                                .right(px(-3.))
                                .bottom(px(-3.))
                                .size(px(9.))
                                .rounded_full()
                                .bg(tone)
                                .border_2()
                                .border_color(background)
                        }))
                });
                let control = self.provider_select.as_ref().map(|select| {
                    let picker = Select::new(select)
                        .min_h(px(control::ROW))
                        .placeholder("Choose a provider")
                        .search_placeholder("Search providers")
                        .accessibility_label(PROVIDER);
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(px(space::S2))
                        .children(logo)
                        .child(div().flex_1().min_w_0().child(picker))
                        .into_any_element()
                });
                (
                    description.unwrap_or_else(|| "From Models.dev, or Custom to enter everything yourself.".into()),
                    control,
                )
            }
            Some(Catalog::Failed(message)) => (
                format!("{message} Manual entry below still works.").into(),
                Some(
                    Button::new("retry-catalog")
                        .outline()
                        .h(px(control::ROW))
                        .icon(IconName::RefreshCw)
                        .label("Retry")
                        .on_click(cx.listener(|this, _, _, cx| this.load_catalog(cx)))
                        .into_any_element(),
                ),
            ),
            _ => (
                "Loading providers from Models.dev.".into(),
                Some(
                    Button::new("loading-catalog")
                        .outline()
                        .h(px(control::ROW))
                        .loading(true)
                        .disabled(true)
                        .label("Loading")
                        .into_any_element(),
                ),
            ),
        };
        let mut rows = vec![(
            PROVIDER,
            description,
            control.unwrap_or_else(|| div().into_any_element()),
        )];
        if let Some(select) = &self.model_select {
            let chosen = match self.pick {
                Some(Pick::Provider(provider)) => select.read(cx).selected_value().and_then(|&index| {
                    let providers = self.providers_loaded(cx)?;
                    Some(providers.get(provider)?.models.get(index)?.details())
                }),
                _ => None,
            };
            rows.push((
                CATALOG_MODEL,
                chosen
                    .unwrap_or_else(|| "Fills in the model name. Deprecated models are hidden.".into())
                    .into(),
                Select::new(select)
                    .min_h(px(control::ROW))
                    .placeholder("Choose a model")
                    .search_placeholder("Search models")
                    .accessibility_label(CATALOG_MODEL)
                    .into_any_element(),
            ));
        }
        rows
    }

    fn providers(&self, query: &str, narrow: bool, cx: &mut Context<Self>) -> Div {
        let colors = palette(cx);
        let saved = &self.app.read(cx).settings;
        let has_saved_key = saved.key == store::KeyState::Saved;
        let url_changed =
            self.base_url.read(cx).value().trim().trim_end_matches('/') != saved.base_url.trim_end_matches('/');
        let key_typed = !self.api_key.read(cx).value().trim().is_empty();
        let keyless = saved.keyless;
        let key_note: SharedString = match &saved.key {
            _ if keyless => "This provider needs no key; none is sent.".into(),
            _ if key_typed => "Replaces the key when you save.".into(),
            store::KeyState::Unavailable(reason) => format!("The system keychain is unavailable: {reason}").into(),
            store::KeyState::Saved if self.removal_marked => "The key will be removed when you save.".into(),
            store::KeyState::Saved if url_changed => {
                "Saving a new URL removes the saved key. Type the key again.".into()
            }
            store::KeyState::Saved => "A key is saved in the system keychain.".into(),
            store::KeyState::None if self.key_cleared => "Cleared because the provider changed.".into(),
            store::KeyState::None => "Optional credential for the provider.".into(),
        };
        let removal_label = if self.removal_marked { "Keep key" } else { "Remove key" };
        let mut rows = self.catalog_rows(cx);
        rows.extend([
            (
                BASE_URL,
                self.url_error
                    .clone()
                    .unwrap_or_else(|| "The HTTP or HTTPS endpoint for your provider.".into()),
                input(BASE_URL, &self.base_url, colors)
                    .content_type(InputContentType::Url)
                    .into_any_element(),
            ),
            (
                AUTH,
                "Some providers, like Kilo's free models or a local server, need no key.".into(),
                self.auth_buttons(keyless, cx).into_any_element(),
            ),
            (
                API_KEY,
                key_note,
                // The buttons stand under the field: beside it, "Saved. Type to replace." was cut off.
                div()
                    .flex()
                    .flex_col()
                    .gap(px(space::S2))
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .child(input(API_KEY, &self.api_key, colors).content_type(InputContentType::Password)),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(space::S2))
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
                            .when(has_saved_key, |this| {
                                this.child(
                                    Button::new("remove-api-key")
                                        .outline()
                                        .h(px(control::ROW))
                                        .flex_shrink_0()
                                        .label(removal_label)
                                        .disabled(self.saving)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.removal_marked = !this.removal_marked;
                                            this.api_key.update(cx, |state, cx| state.set_value("", window, cx));
                                            cx.notify();
                                        })),
                                )
                            }),
                    )
                    .into_any_element(),
            ),
            (
                MODEL,
                "The model identifier used by your provider.".into(),
                self.model_field(cx).into_any_element(),
            ),
        ]);
        rows.push(self.status_row(cx));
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
            .child(div().px(px(space::S4)).child(caption(
                "The URL and model are saved to your user settings; the key goes to the system keychain. Opening this page loads the public Models.dev catalog once; nothing about you is sent.",
                colors,
            )))
            .child(card)
    }
}

impl SettingsView {
    /// API key or none, saved at once like the theme.
    fn auth_buttons(&self, keyless: bool, cx: &mut Context<Self>) -> Div {
        let demo = self.app.read(cx).settings_store.is_none();
        div()
            .flex()
            .gap(px(space::S2))
            .children([(false, "API key"), (true, "No key")].map(|(value, label)| {
                let button = Button::new(label);
                let button = if value == keyless {
                    button.primary()
                } else {
                    button.outline()
                };
                button
                    .toggled(value == keyless)
                    .h(px(control::ROW))
                    .px(px(space::S3))
                    .label(label)
                    .disabled(demo || self.saving)
                    .on_click(cx.listener(move |this, _, _, cx| this.save_keyless(value, cx)))
            }))
    }

    fn save_keyless(&mut self, keyless: bool, cx: &mut Context<Self>) {
        let Some(settings_store) = self.app.read(cx).settings_store.clone() else {
            return;
        };
        let task = cx.background_spawn(async move { store::set_keyless(&settings_store, keyless) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(connection) => {
                        this.app.update(cx, |app, _| app.settings.keyless = connection.keyless);
                        status::reset(cx);
                    }
                    Err(message) => this.error = Some(format!("Could not save: {message}").into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The model field, and below it the models the saved provider lists.
    fn model_field(&self, cx: &mut Context<Self>) -> Div {
        let colors = palette(cx);
        let demo = self.app.read(cx).settings_store.is_none();
        let list = match &self.models {
            Some(Ok(ids)) => Some(
                div()
                    .id("provider-models")
                    .max_h(px(160.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_wrap()
                    .gap(px(space::S1))
                    .children(ids.iter().take(200).enumerate().map(|(index, id)| {
                        let id = id.clone();
                        Button::new(("provider-model", index))
                            .ghost()
                            .h(px(28.))
                            .px(px(space::S2))
                            .text_size(px(text::XS))
                            .label(id.clone())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.model
                                    .update(cx, |state, cx| state.set_value(id.clone(), window, cx));
                                cx.notify();
                            }))
                    }))
                    .into_any_element(),
            ),
            Some(Err(message)) => Some(caption(message.clone(), colors).into_any_element()),
            None => None,
        };
        div()
            .flex()
            .flex_col()
            .gap(px(space::S2))
            .child(input(MODEL, &self.model, colors))
            .child(
                div().flex().justify_end().child(
                    Button::new("load-models")
                        .outline()
                        .h(px(control::ROW))
                        .icon(IconName::RefreshCw)
                        .label(if self.loading_models {
                            "Loading…"
                        } else {
                            "Load models"
                        })
                        .tooltip("Lists the models of the saved provider")
                        .disabled(demo || self.loading_models)
                        .on_click(cx.listener(|this, _, _, cx| this.load_models(cx))),
                ),
            )
            .children(list)
    }

    fn load_models(&mut self, cx: &mut Context<Self>) {
        let Some(settings_store) = self.app.read(cx).settings_store.clone() else {
            return;
        };
        let task = match crate::session_bridge::runtime(cx) {
            // On its own thread: the keychain blocks.
            Ok(runtime) => {
                let handle = runtime.handle().clone();
                runtime
                    .handle()
                    .spawn_blocking(move || handle.block_on(store::model_ids(&settings_store)))
            }
            Err(_) => {
                self.models = Some(Err("The list could not be loaded.".into()));
                cx.notify();
                return;
            }
        };
        self.loading_models = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = task
                .await
                .unwrap_or_else(|_| Err("The list could not be loaded.".into()));
            let _ = this.update(cx, |this, cx| {
                this.loading_models = false;
                this.models = Some(result);
                cx.notify();
            });
        })
        .detach();
    }
}

fn input(label: &'static str, state: &Entity<InputState>, colors: &Palette) -> Input {
    Input::new(state)
        .aria_label(label)
        .bg(colors.background)
        // A minimum, because the component sets its own height.
        .min_h(px(control::ROW))
}

fn caption(label: impl Into<SharedString>, colors: &Palette) -> Div {
    div()
        .text_size(px(text::SM))
        .text_color(colors.text_muted)
        .child(label.into())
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
    description: impl Into<SharedString>,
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
        if active == Some(Category::Providers) {
            // Loaded only once the page is opened, then kept for the run.
            if cx.try_global::<Catalog>().is_none() {
                cx.defer_in(window, |this, _, cx| this.load_catalog(cx));
            }
            self.provider_select(window, cx);
            // A saved connection shows its state without a click.
            if status::current(cx) == status::Status::Unknown && self.app.read(cx).settings_store.is_some() {
                cx.defer_in(window, |this, _, cx| {
                    if status::current(cx) == status::Status::Unknown {
                        this.test_connection(cx);
                    }
                });
            }
        }
        if matches!(active, Some(Category::Sandbox | Category::Retries)) {
            self.ensure_advanced(window, cx);
        }
        let dirty = self.is_dirty(cx);
        let narrow = dialog_size(window).width - px(SETTINGS_NAV_WIDTH) < px(SETTINGS_STACK_BELOW);
        let content = match active {
            Some(Category::Appearance) => self.appearance(narrow, cx),
            Some(Category::Chat) => self.chat(narrow, cx),
            Some(Category::Providers) => self.providers(&query, narrow, cx),
            Some(Category::Sandbox) => self.sandbox_page(narrow, cx),
            Some(Category::Retries) => self.retries_page(narrow, cx),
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
    /// Reads the saved connection once at startup; demo runs never call this,
    /// so they cannot touch the real profile. It blocks on purpose: the app must
    /// not offer to save over values it has not read yet.
    pub(crate) fn load_settings(&mut self) {
        let settings_store = mc_runtime::RuntimeSettings::platform();
        match store::load(&settings_store) {
            Ok(connection) => self.settings = connection.into(),
            Err(message) => {
                self.settings_error = Some(format!("Settings could not be loaded: {message}").into());
                self.settings_unreadable = true;
            }
        }
        self.settings_store = Some(settings_store);
    }

    pub(crate) fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) {
            return;
        }
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search settings"));
        let base_url = cx.new(|cx| InputState::new(window, cx).default_value(self.settings.base_url.clone()));
        let api_key = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(key_placeholder(&self.settings.key))
                .masked(true)
        });
        let model = cx.new(|cx| InputState::new(window, cx).default_value(self.settings.model.clone()));
        let app = cx.entity();
        let load_error = self.settings_error.clone();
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
                    this.url_error = None;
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
            cx.observe_global::<Catalog>(|_, cx| cx.notify()).detach();
            cx.observe_global::<logos::LogoStore>(|_, cx| cx.notify()).detach();
            status::observe(cx, |cx| cx.notify());
            SettingsView {
                app,
                search: search.clone(),
                category: Category::Appearance,
                scroll: ScrollHandle::new(),
                base_url,
                api_key,
                model,
                revealed: false,
                url_error: None,
                error: load_error.clone(),
                close_blocked: false,
                saving: false,
                removal_marked: false,
                provider_select: None,
                model_select: None,
                pick: None,
                key_cleared: false,
                advanced: None,
                models: None,
                loading_models: false,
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
    use super::{API_KEY, Category, MODEL, Settings, pick_key_change};

    #[test]
    fn headings_are_searchable_and_show_their_rows() {
        assert!(Category::Appearance.matches("color theme"));
        assert!(Category::Providers.matches("connection"));
        assert!(Category::Providers.shows("connection", MODEL));
    }

    #[test]
    fn save_trims_every_field_and_rejects_a_bad_url() {
        let saved = Settings::cleaned(" https://provider.example/v1 ", " model ").ok();
        assert_eq!(saved, Some(("https://provider.example/v1".into(), "model".into())));
        assert!(Settings::cleaned("provider.example", "model").is_err());
    }

    #[test]
    fn only_a_changed_field_counts_as_a_draft() {
        let saved = Settings::default();
        assert!(!saved.differs_from("", "", "", false));
        assert!(saved.differs_from("h", "", "", false));
        assert!(saved.differs_from("", "k", "", false));
        assert!(saved.differs_from("", "", "m", false));
        assert!(saved.differs_from("", "", "", true));
    }

    #[test]
    fn trimmed_and_trailing_slash_url_do_not_count_as_draft() {
        let saved = Settings {
            base_url: "https://a".to_string(),
            model: "m".to_string(),
            key: super::store::KeyState::None,
            keyless: false,
        };
        assert!(!saved.differs_from("https://a/ ", "", " m ", false));
        assert!(saved.differs_from("https://b", "", "m", false));
    }

    #[test]
    fn a_typed_key_wins_over_removal_and_nothing_typed_keeps_it() {
        use super::store::KeyChange;
        let KeyChange::Replace(key) = pick_key_change(" abc ", true) else {
            panic!("expected a replacement");
        };
        assert_eq!(key.expose(), "abc");
        assert!(matches!(pick_key_change("  ", true), KeyChange::Remove));
        assert!(matches!(pick_key_change("", false), KeyChange::Keep));
    }

    #[test]
    fn the_send_key_is_searchable_by_title_and_option() {
        for query in ["chat", "send message", "message input", "enter"] {
            assert!(Category::Chat.matches(query), "{query}");
            assert!(!Category::Providers.matches(query), "{query}");
        }
        assert!(!Category::Chat.matches("api key"));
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
            "https://provider.example/v1",
            "HTTPS://provider.example",
            "https://host.example/v1/@team",
            "http://127.0.0.1:11434",
            "http://192.168.1.5:11434/v1",
            "http://10.0.0.2",
            "http://172.20.0.1",
            "http://myhost.local",
            "http://[fd12::1]:8080",
            "https://example.com",
            "HTTP://LOCALHOST:8080",
        ] {
            assert!(super::valid_base_url(value), "{value}");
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
            "http://user@host.example",
            "https://user:secret@host.example/v1",
            "https://@host.example",
            "http://[]:80",
            "http://host:abc",
            "http://host:70000",
            "http://[::1]junk",
            "http://example.com",
            "http://8.8.8.8",
            "http://172.32.0.1",
            "http://192.169.0.1",
            "http://localhost.evil.com",
            "http://127.0.0.1.evil.com",
            "http://[2001:db8::1]",
        ] {
            assert!(!super::valid_base_url(value), "{value}");
        }
    }
}
