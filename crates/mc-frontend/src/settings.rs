//! Provider settings for this run only. No backend, persistence or key lookup.

use gpui_kit::component::{
    IconName, WindowExt,
    button::Button,
    input::{Input, InputState},
};
use gpui_kit::*;

use crate::App;
use crate::theme::{color, control, space, text};

#[derive(Default)]
pub(crate) struct Settings {
    base_url: String,
    api_key: String,
    model: String,
}

/// An empty URL is allowed while the connection is not configured.
fn valid_base_url(value: &str) -> bool {
    if value.is_empty() {
        return true;
    }
    let Some((scheme, rest)) = value.split_once("://") else {
        return false;
    };
    (scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
        && !rest.split(['/', '?', '#']).next().unwrap_or_default().is_empty()
        && !value.chars().any(char::is_whitespace)
}

struct SettingsView {
    app: Entity<App>,
    base_url: Entity<InputState>,
    api_key: Entity<InputState>,
    model: Entity<InputState>,
    revealed: bool,
    error: Option<&'static str>,
}

impl SettingsView {
    fn save(&mut self, cx: &mut Context<Self>) -> bool {
        let base_url = self.base_url.read(cx).value().trim().to_owned();
        if !valid_base_url(&base_url) {
            self.error = Some("Use an http:// or https:// URL with a host, or leave it empty.");
            cx.notify();
            return false;
        }
        let settings = Settings {
            base_url,
            api_key: self.api_key.read(cx).value().to_string(),
            model: self.model.read(cx).value().trim().to_owned(),
        };
        self.app.update(cx, |app, _| app.settings = settings);
        true
    }
}

fn field(label: &'static str, state: &Entity<InputState>) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap(px(space::S2))
        .child(label)
        .child(Input::new(state).h(px(control::ROW)))
}

impl Render for SettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap(px(space::S4))
            .text_size(px(text::BASE))
            .text_color(color::TEXT)
            .child(
                div()
                    .text_size(px(text::SM))
                    .text_color(color::TEXT_MUTED)
                    .child("In memory for this run only. No backend connected yet."),
            )
            .child(field("Provider base URL", &self.base_url))
            .children(self.error.map(|error| div().text_size(px(text::SM)).child(error)))
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(space::S2))
                    .child(field("API key (optional)", &self.api_key))
                    .child(
                        Button::new("reveal-api-key")
                            .outline()
                            .h(px(control::ROW))
                            .label(if self.revealed { "Hide" } else { "Show" })
                            .icon(if self.revealed { IconName::EyeOff } else { IconName::Eye })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.revealed = !this.revealed;
                                this.api_key
                                    .update(cx, |state, cx| state.set_masked(!this.revealed, window, cx));
                                cx.notify();
                            })),
                    ),
            )
            .child(field("Model name", &self.model))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(space::S2))
                    .child(
                        Button::new("cancel-settings")
                            .outline()
                            .h(px(control::ROW))
                            .label("Cancel")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("save-settings")
                            .outline()
                            .h(px(control::ROW))
                            .label("Save")
                            .on_click(cx.listener(|this, _, window, cx| {
                                if this.save(cx) {
                                    window.close_dialog(cx);
                                }
                            })),
                    ),
            )
    }
}

impl App {
    pub(crate) fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) {
            return;
        }
        let base_url = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            input.set_value(self.settings.base_url.clone(), window, cx);
            input
        });
        let api_key = cx.new(|cx| {
            let mut input = InputState::new(window, cx).masked(true);
            input.set_value(self.settings.api_key.clone(), window, cx);
            input
        });
        let model = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            input.set_value(self.settings.model.clone(), window, cx);
            input
        });
        let app = cx.entity();
        let owner = app.clone();
        let view = cx.new(|_| SettingsView {
            app,
            base_url: base_url.clone(),
            api_key,
            model,
            revealed: false,
            error: None,
        });
        let needs_focus = std::cell::Cell::new(true);
        window.open_dialog(cx, move |dialog, window, cx| {
            if needs_focus.replace(false) {
                base_url.update(cx, |input, cx| input.focus(window, cx));
            }
            // Over the page like the Ctrl+K menu, not over the whole window.
            let (shift, width) = owner.read(cx).palette_frame(window);
            let confirm = view.clone();
            dialog
                .title("Settings")
                .close_button(false)
                .overlay_closable(false)
                .w(px(width))
                .ml(px(shift))
                .on_ok(move |_, _, cx| confirm.update(cx, |view, cx| view.save(cx)))
                .child(view.clone())
        });
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn validates_optional_http_base_urls() {
        for value in [
            "",
            "http://localhost:8080/v1",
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
        ] {
            assert!(!super::valid_base_url(value));
        }
    }
}
