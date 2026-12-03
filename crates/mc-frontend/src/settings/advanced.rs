//! The Sandbox and Retries pages: settings the backend applies to the next
//! command or request, saved straight to the user settings file.

use gpui_kit::component::{
    Disableable as _,
    button::{Button, ButtonVariants},
    input::InputState,
};
use gpui_kit::*;
use mc_runtime::{DEFAULT_NETWORK_ALLOW, RetryPolicy, RuntimeSettings, SandboxMode};

use super::{SettingsView, caption, card, input, section, setting_row};
use crate::theme::{Palette, SETTINGS_FIELD_WIDTH, control, palette, space, text};

pub(super) const SANDBOX_SECTION: &str = "Sandbox";
pub(super) const RUN_COMMANDS: &str = "Run commands";
pub(super) const NETWORK_SECTION: &str = "Network access";
pub(super) const ALLOWED: &str = "Allowed hosts";
pub(super) const BLOCKED: &str = "Blocked hosts";
pub(super) const ASK_TIMEOUT: &str = "Answer within";
pub(super) const RETRY_SECTION: &str = "Request retries";
const MAX_RETRIES: &str = "Retries";
const INITIAL: &str = "First wait";
const MULTIPLIER: &str = "Growth per retry";
const MAX_BACKOFF: &str = "Longest wait";
const MAX_RETRY_AFTER: &str = "Longest server wait";
const JITTER: &str = "Jitter";
const RETRY_AFTER: &str = "Follow Retry-After";
const NETWORK_ERRORS: &str = "Retry network errors";
pub(super) const RETRY_TITLES: [&str; 8] = [
    MAX_RETRIES,
    INITIAL,
    MULTIPLIER,
    MAX_BACKOFF,
    MAX_RETRY_AFTER,
    JITTER,
    RETRY_AFTER,
    NETWORK_ERRORS,
];

/// The two pages' fields, made when one of them first opens.
pub(super) struct Advanced {
    mode: SandboxMode,
    allow: Entity<InputState>,
    deny: Entity<InputState>,
    ask_timeout: Entity<InputState>,
    /// Retries, first wait, growth, longest wait, longest server wait.
    numbers: [Entity<InputState>; 5],
    jitter: bool,
    respect_retry_after: bool,
    retry_on_network_errors: bool,
    sandbox_note: Option<Note>,
    retry_note: Option<Note>,
}

/// The answer to the last save of a page.
#[derive(Clone)]
struct Note {
    text: SharedString,
    failed: bool,
}

/// One host per entry, split at commas, blanks and line breaks.
pub(super) fn hosts(text: &str) -> Vec<String> {
    text.split([',', ' ', '\n', '\t'])
        .map(str::trim)
        .filter(|host| !host.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The retry fields as a policy, or the first field that is not a number.
pub(super) fn parse_policy(
    numbers: [&str; 5],
    jitter: bool,
    respect_retry_after: bool,
    retry_on_network_errors: bool,
) -> Result<RetryPolicy, String> {
    fn number<T: std::str::FromStr>(value: &str, title: &str) -> Result<T, String> {
        value.trim().parse().map_err(|_| format!("{title} must be a number."))
    }
    Ok(RetryPolicy {
        max_retries: number(numbers[0], MAX_RETRIES)?,
        initial_backoff_ms: number(numbers[1], INITIAL)?,
        multiplier: number(numbers[2], MULTIPLIER)?,
        max_backoff_ms: number(numbers[3], MAX_BACKOFF)?,
        max_retry_after_ms: number(numbers[4], MAX_RETRY_AFTER)?,
        jitter,
        respect_retry_after,
        retry_on_network_errors,
    })
}

fn policy_numbers(policy: &RetryPolicy) -> [String; 5] {
    [
        policy.max_retries.to_string(),
        policy.initial_backoff_ms.to_string(),
        policy.multiplier.to_string(),
        policy.max_backoff_ms.to_string(),
        policy.max_retry_after_ms.to_string(),
    ]
}

impl SettingsView {
    fn store(&self, cx: &App) -> Option<RuntimeSettings> {
        self.app.read(cx).settings_store.clone()
    }

    /// Reads the saved values the first time a page needs them.
    pub(super) fn ensure_advanced(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.advanced.is_some() {
            return;
        }
        let saved = self.store(cx).and_then(|store| store.load().ok()).unwrap_or_default();
        let field = |value: String, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).default_value(value))
        };
        let numbers = policy_numbers(&saved.retry).map(|value| field(value, window, cx));
        self.advanced = Some(Advanced {
            mode: saved.sandbox_mode,
            allow: field(saved.network_allow.join(", "), window, cx),
            deny: field(saved.network_deny.join(", "), window, cx),
            ask_timeout: field(
                saved
                    .network_ask_timeout_secs
                    .map(|secs| secs.to_string())
                    .unwrap_or_default(),
                window,
                cx,
            ),
            numbers,
            jitter: saved.retry.jitter,
            respect_retry_after: saved.retry.respect_retry_after,
            retry_on_network_errors: saved.retry.retry_on_network_errors,
            sandbox_note: None,
            retry_note: None,
        });
    }

    /// Runs a save off the UI thread and shows its answer on the page.
    fn save_advanced(
        &mut self,
        retry: bool,
        save: impl FnOnce(RuntimeSettings) -> Result<String, String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(store) = self.store(cx) else {
            return;
        };
        let task = cx.background_spawn(async move { save(store) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(advanced) = &mut this.advanced {
                    let note = Some(match result {
                        Ok(text) => Note {
                            text: text.into(),
                            failed: false,
                        },
                        Err(text) => Note {
                            text: text.into(),
                            failed: true,
                        },
                    });
                    if retry {
                        advanced.retry_note = note;
                    } else {
                        advanced.sandbox_note = note;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn sandbox_page(&mut self, narrow: bool, cx: &mut Context<Self>) -> Div {
        let colors = palette(cx);
        let demo = self.store(cx).is_none();
        let Some(advanced) = &self.advanced else {
            return div();
        };
        let mode = advanced.mode;
        let modes = div().flex().gap(px(space::S2)).children(
            [
                (SandboxMode::Sandboxed, "Sandboxed"),
                (SandboxMode::Unsandboxed, "Unsandboxed"),
            ]
            .map(|(choice, label)| {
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
                    .label(label)
                    .disabled(demo)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(advanced) = &mut this.advanced {
                            advanced.mode = choice;
                        }
                        this.save_advanced(
                            false,
                            move |store| {
                                store.set_sandbox_mode(choice).map_err(|error| error.to_string())?;
                                Ok(format!("Saved. The next command runs {}.", label.to_lowercase()))
                            },
                            cx,
                        );
                        cx.notify();
                    }))
            }),
        );
        let mode_text = match mode {
            SandboxMode::Sandboxed => {
                "Commands run in the system sandbox, and a host on no list asks first. On Windows the sandbox may need administrator rights; without them a run fails with a clear error."
            }
            SandboxMode::Unsandboxed => "Commands run as you. Only the approval rules apply.",
        };
        let field = |title: &'static str, state: &Entity<InputState>| {
            div().w(px(SETTINGS_FIELD_WIDTH)).child(input(title, state, colors))
        };
        let built_in = DEFAULT_NETWORK_ALLOW.join(", ");
        let note = advanced.sandbox_note.clone();
        let save = Button::new("save-network")
            .primary()
            .h(px(control::ROW))
            .px(px(space::S4))
            .label("Save network rules")
            .disabled(demo)
            .on_click(cx.listener(|this, _, _, cx| this.save_network(cx)));
        let mode_row = setting_row(RUN_COMMANDS, mode_text, modes, narrow, colors);
        let allow_row = setting_row(
            ALLOWED,
            format!("Host names or *.example.com, separated by commas. Always allowed: {built_in}."),
            field(ALLOWED, &advanced.allow),
            narrow,
            colors,
        );
        let deny_row = setting_row(
            BLOCKED,
            "Blocked hosts win over allowed ones.",
            field(BLOCKED, &advanced.deny),
            narrow,
            colors,
        );
        let timeout_row = setting_row(
            ASK_TIMEOUT,
            "Seconds a connection waits for your answer, 1 to 3600. Empty means 120.",
            field(ASK_TIMEOUT, &advanced.ask_timeout),
            narrow,
            colors,
        );
        div()
            .flex()
            .flex_col()
            .gap(px(space::S6))
            .children(demo.then(|| caption("Not available in demo runs.", colors)))
            .child(section(SANDBOX_SECTION, colors).child(card(colors).child(mode_row)))
            .child(
                section(NETWORK_SECTION, colors).child(
                    card(colors)
                        .child(allow_row)
                        .child(deny_row)
                        .child(timeout_row)
                        .child(save_bar(save, note, colors)),
                ),
            )
    }

    fn save_network(&mut self, cx: &mut Context<Self>) {
        let Some(advanced) = &self.advanced else {
            return;
        };
        let allow = hosts(&advanced.allow.read(cx).value());
        let deny = hosts(&advanced.deny.read(cx).value());
        let timeout = advanced.ask_timeout.read(cx).value().trim().to_owned();
        let timeout = if timeout.is_empty() {
            Ok(None)
        } else {
            timeout
                .parse::<u64>()
                .map(Some)
                .map_err(|_| format!("{ASK_TIMEOUT} must be a whole number of seconds."))
        };
        self.save_advanced(
            false,
            move |store| {
                let timeout = timeout?;
                store
                    .set_network_rules(allow, deny)
                    .map_err(|error| error.to_string())?;
                store
                    .set_network_ask_timeout_secs(timeout)
                    .map_err(|error| error.to_string())?;
                Ok("Saved. Running sandboxes use the rules for their next connection.".into())
            },
            cx,
        );
    }

    pub(super) fn retries_page(&mut self, narrow: bool, cx: &mut Context<Self>) -> Div {
        let colors = palette(cx);
        let demo = self.store(cx).is_none();
        let Some(advanced) = &self.advanced else {
            return div();
        };
        let descriptions = [
            "How often a failed request is sent again, 0 to 100. 0 sends it once.",
            "Milliseconds before the first retry.",
            "Each wait is this many times the one before, at least 1.",
            "The wait never grows past this many milliseconds.",
            "When the server asks to wait longer than this (milliseconds), give up at once.",
        ];
        let titles = [MAX_RETRIES, INITIAL, MULTIPLIER, MAX_BACKOFF, MAX_RETRY_AFTER];
        let mut rows: Vec<Div> = titles
            .iter()
            .zip(descriptions)
            .zip(&advanced.numbers)
            .map(|((title, description), state)| {
                setting_row(
                    title,
                    description,
                    div().w(px(SETTINGS_FIELD_WIDTH)).child(input(title, state, colors)),
                    narrow,
                    colors,
                )
            })
            .collect();
        let toggles = [
            (
                JITTER,
                "Adds a random extra of up to half the wait, so clients do not retry in step.",
                advanced.jitter,
                0,
            ),
            (
                RETRY_AFTER,
                "Waits at least as long as the server's Retry-After header asks.",
                advanced.respect_retry_after,
                1,
            ),
            (
                NETWORK_ERRORS,
                "Also retries timeouts and lost connections. Other errors (4xx) never retry.",
                advanced.retry_on_network_errors,
                2,
            ),
        ];
        for (title, description, on, which) in toggles {
            rows.push(setting_row(
                title,
                description,
                on_off(title, on, which, demo, cx),
                narrow,
                colors,
            ));
        }
        let note = advanced.retry_note.clone();
        let save = Button::new("save-retries")
            .primary()
            .h(px(control::ROW))
            .px(px(space::S4))
            .label("Save retries")
            .disabled(demo)
            .on_click(cx.listener(|this, _, _, cx| this.save_retries(cx)));
        let reset = Button::new("reset-retries")
            .outline()
            .h(px(control::ROW))
            .px(px(space::S4))
            .label("Defaults")
            .disabled(demo)
            .on_click(cx.listener(|this, _, window, cx| this.reset_retries(window, cx)));
        div()
            .flex()
            .flex_col()
            .gap(px(space::S6))
            .children(demo.then(|| caption("Not available in demo runs.", colors)))
            .child(
                section(RETRY_SECTION, colors).child(
                    card(colors)
                        .children(rows)
                        .child(save_bar(div().flex().gap(px(space::S2)).child(reset).child(save), note, colors)),
                ),
            )
            .child(caption(
                "Applies to every provider from its next request, without a restart. Retried: 408, 429, 5xx and, if on, network errors.",
                colors,
            ))
    }

    fn save_retries(&mut self, cx: &mut Context<Self>) {
        let Some(advanced) = &self.advanced else {
            return;
        };
        let values = advanced
            .numbers
            .each_ref()
            .map(|state| state.read(cx).value().to_string());
        let policy = parse_policy(
            values.each_ref().map(String::as_str),
            advanced.jitter,
            advanced.respect_retry_after,
            advanced.retry_on_network_errors,
        );
        self.save_advanced(
            true,
            move |store| {
                store.set_retry_policy(policy?).map_err(|error| error.to_string())?;
                Ok("Saved. The next request uses these retries.".into())
            },
            cx,
        );
    }

    fn reset_retries(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(advanced) = &mut self.advanced else {
            return;
        };
        let defaults = RetryPolicy::default();
        for (state, value) in advanced.numbers.iter().zip(policy_numbers(&defaults)) {
            state.update(cx, |state, cx| state.set_value(value, window, cx));
        }
        advanced.jitter = defaults.jitter;
        advanced.respect_retry_after = defaults.respect_retry_after;
        advanced.retry_on_network_errors = defaults.retry_on_network_errors;
        advanced.retry_note = Some(Note {
            text: "Defaults filled in. Save to use them.".into(),
            failed: false,
        });
        cx.notify();
    }
}

/// On and Off as two buttons, like the theme choice.
fn on_off(title: &'static str, on: bool, which: usize, demo: bool, cx: &mut Context<SettingsView>) -> Div {
    div()
        .flex()
        .gap(px(space::S2))
        .children([(true, "On"), (false, "Off")].map(|(value, label)| {
            let button = Button::new(SharedString::from(format!("{title}-{label}")));
            let button = if value == on {
                button.primary()
            } else {
                button.outline()
            };
            button
                .toggled(value == on)
                .h(px(control::ROW))
                .px(px(space::S3))
                .label(label)
                .disabled(demo)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(advanced) = &mut this.advanced {
                        match which {
                            0 => advanced.jitter = value,
                            1 => advanced.respect_retry_after = value,
                            _ => advanced.retry_on_network_errors = value,
                        }
                    }
                    cx.notify();
                }))
        }))
}

/// The page's save buttons with the answer to the last save beside them.
fn save_bar(buttons: impl IntoElement, note: Option<Note>, colors: &Palette) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(space::S3))
        .p(px(space::S4))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(text::SM))
                .children(note.map(|note| {
                    div()
                        .text_color(if note.failed { colors.danger } else { colors.text_muted })
                        .child(note.text)
                })),
        )
        .child(buttons)
}

#[cfg(test)]
mod tests {
    use super::{hosts, parse_policy};

    #[test]
    fn host_lists_split_at_commas_blanks_and_lines() {
        assert_eq!(
            hosts(" crates.io, *.example.com\nexample.org  ,,"),
            ["crates.io", "*.example.com", "example.org"]
        );
        assert!(hosts("  ").is_empty());
    }

    #[test]
    fn retry_fields_parse_or_name_the_bad_field() {
        let policy = parse_policy(["4", "250", "1.5", "8000", "60000"], false, true, true).unwrap();
        assert_eq!(
            (
                policy.max_retries,
                policy.initial_backoff_ms,
                policy.multiplier,
                policy.max_backoff_ms
            ),
            (4, 250, 1.5, 8000)
        );
        assert!(!policy.jitter);
        assert_eq!(
            parse_policy(["4", "soon", "2", "1", "1"], true, true, true).unwrap_err(),
            "First wait must be a number."
        );
    }
}
