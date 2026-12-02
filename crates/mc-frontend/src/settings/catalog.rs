//! The Models.dev provider and model catalog. It is fetched once per run when
//! the Providers page opens and only kept in memory. The response is untrusted:
//! every count and text is bounded and a wrong type only drops that value.

use std::io::Read as _;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::component::select::SelectItem;
use gpui_kit::*;
use serde_json::{Map, Value};

use super::{logos, valid_base_url};
use crate::theme::{palette, space, text};

const URL: &str = "https://models.dev/api.json";
/// About 7 MB today; room to grow, but not without limit.
const MAX_BYTES: u64 = 24 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(60);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_REDIRECTS: usize = 5;
const MAX_PROVIDERS: usize = 1_000;
const MAX_MODELS_PER_PROVIDER: usize = 5_000;
const MAX_MODELS: usize = 50_000;
const MAX_ENV: usize = 4;
const MAX_TEXT: usize = 200;
const MAX_URL: usize = 500;
const UNKNOWN: &str = "–";

/// The catalog of this run, shared by every Settings window.
pub(super) enum Catalog {
    Loading,
    Loaded(Rc<[Provider]>),
    Failed(&'static str),
}

impl Global for Catalog {}

pub(super) struct Provider {
    pub id: String,
    pub name: String,
    /// Only a URL that passes the base URL check of the settings.
    pub api: Option<String>,
    pub env: Vec<String>,
    pub doc: Option<String>,
    /// Without deprecated models.
    pub models: Vec<Model>,
}

impl Provider {
    /// The facts shown under the picker, "–" where the catalog has none.
    pub fn details(&self) -> String {
        let env = if self.env.is_empty() {
            UNKNOWN.to_string()
        } else {
            self.env.join(", ")
        };
        format!(
            "Base URL: {} · Key variable: {env} · Docs: {}",
            self.api.as_deref().unwrap_or(UNKNOWN),
            self.doc.as_deref().unwrap_or(UNKNOWN)
        )
    }
}

pub(super) struct Model {
    pub id: String,
    pub name: String,
    pub context: Option<u64>,
    /// US dollars per million tokens.
    pub input_cost: Option<f64>,
    pub output_cost: Option<f64>,
    pub tools: bool,
    pub reasoning: bool,
    pub images: bool,
}

impl Model {
    pub fn details(&self) -> String {
        let mut line = format!(
            "Context {} · {} in · {} out per 1M tokens",
            tokens(self.context),
            price(self.input_cost),
            price(self.output_cost)
        );
        for (on, tag) in [
            (self.tools, "Tools"),
            (self.reasoning, "Reasoning"),
            (self.images, "Images"),
        ] {
            if on {
                line.push_str(" · ");
                line.push_str(tag);
            }
        }
        line
    }
}

/// Downloads and parses the catalog. Blocks, so it runs off the UI thread.
/// Sends no key, no input and no user details; only HTTPS, also on redirects.
pub(super) fn fetch() -> Result<Vec<Provider>, &'static str> {
    let redirects = reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= MAX_REDIRECTS {
            attempt.error("too many redirects")
        } else if attempt.url().scheme() != "https" {
            attempt.error("redirect away from HTTPS")
        } else {
            attempt.follow()
        }
    });
    let client = reqwest::blocking::Client::builder()
        .https_only(true)
        .redirect(redirects)
        .timeout(TIMEOUT)
        .connect_timeout(CONNECT_TIMEOUT)
        .user_agent("minimal-code")
        .build()
        .map_err(|_| "Could not start the download.")?;
    let response = client.get(URL).send().map_err(|error| {
        if error.is_timeout() {
            "Models.dev did not answer in time."
        } else {
            "Could not reach Models.dev."
        }
    })?;
    if !response.status().is_success() {
        return Err("Models.dev answered with an error.");
    }
    if response.content_length().is_some_and(|length| length > MAX_BYTES) {
        return Err("The catalog is larger than expected.");
    }
    let mut body = Vec::new();
    response
        .take(MAX_BYTES + 1)
        .read_to_end(&mut body)
        .map_err(|_| "The download was interrupted.")?;
    if body.len() as u64 > MAX_BYTES {
        return Err("The catalog is larger than expected.");
    }
    parse(&body)
}

/// Providers sorted by name, each with its models sorted by name.
pub(super) fn parse(bytes: &[u8]) -> Result<Vec<Provider>, &'static str> {
    let Ok(Value::Object(root)) = serde_json::from_slice(bytes) else {
        return Err("The catalog is not in the expected format.");
    };
    let mut budget = MAX_MODELS;
    let mut providers: Vec<_> = root
        .iter()
        .take(MAX_PROVIDERS)
        .filter_map(|(key, value)| provider(key, value.as_object()?, &mut budget))
        .collect();
    providers.sort_by_cached_key(|provider| provider.name.to_lowercase());
    Ok(providers)
}

/// A catalog address may receive the API key later: encrypted only, and no
/// `user@host` form, which can pass off one host as another.
fn is_https_without_user(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    scheme.eq_ignore_ascii_case("https") && !authority.contains('@') && valid_base_url(url)
}

/// Characters that are invisible or reorder the text around them.
fn is_hidden(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}')
}

fn provider(key: &str, value: &Map<String, Value>, budget: &mut usize) -> Option<Provider> {
    let id = text(value.get("id"), MAX_TEXT).or_else(|| clean(key, MAX_TEXT))?;
    let name = text(value.get("name"), MAX_TEXT).unwrap_or_else(|| id.clone());
    // Only a URL the settings would accept is ever prefilled.
    let api = text(value.get("api"), MAX_URL).filter(|url| is_https_without_user(url));
    let doc = text(value.get("doc"), MAX_URL).filter(|url| is_https_without_user(url));
    let env = value
        .get("env")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(MAX_ENV)
        .filter_map(|name| text(Some(name), MAX_TEXT))
        .collect();
    let entries = value.get("models").and_then(Value::as_object);
    let take = entries.map_or(0, Map::len).min(MAX_MODELS_PER_PROVIDER).min(*budget);
    *budget -= take;
    let mut models: Vec<_> = entries
        .into_iter()
        .flatten()
        .take(take)
        .filter_map(|(key, value)| model(key, value.as_object()?))
        .collect();
    models.sort_by_cached_key(|model| model.name.to_lowercase());
    Some(Provider {
        id,
        name,
        api,
        env,
        doc,
        models,
    })
}

fn model(key: &str, value: &Map<String, Value>) -> Option<Model> {
    if value.get("status").and_then(Value::as_str) == Some("deprecated") {
        return None;
    }
    let id = text(value.get("id"), MAX_TEXT).or_else(|| clean(key, MAX_TEXT))?;
    let name = text(value.get("name"), MAX_TEXT).unwrap_or_else(|| id.clone());
    let cost = |field| {
        value
            .get("cost")?
            .get(field)?
            .as_f64()
            .filter(|cost| cost.is_finite() && *cost >= 0.)
    };
    let yes = |field| value.get(field).and_then(Value::as_bool) == Some(true);
    let images = value
        .get("modalities")
        .and_then(|modalities| modalities.get("input"))
        .and_then(Value::as_array)
        .is_some_and(|input| input.iter().any(|kind| kind.as_str() == Some("image")));
    Some(Model {
        context: value
            .get("limit")
            .and_then(|limit| limit.get("context"))
            .and_then(Value::as_u64)
            .filter(|&context| context > 0),
        input_cost: cost("input"),
        output_cost: cost("output"),
        tools: yes("tool_call"),
        reasoning: yes("reasoning"),
        images,
        id,
        name,
    })
}

fn text(value: Option<&Value>, max: usize) -> Option<String> {
    clean(value?.as_str()?, max)
}

/// Without control characters, trimmed and at most `max` characters.
fn clean(value: &str, max: usize) -> Option<String> {
    let value: String = value.chars().filter(|c| !is_hidden(*c)).take(max).collect();
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_string())
}

/// "128K", "1M", "1.5M" tokens.
fn tokens(count: Option<u64>) -> String {
    match count {
        None => UNKNOWN.into(),
        Some(count) if count >= 1_000_000 => {
            let millions = (count as f64 / 1e5).round() / 10.;
            format!("{millions}M")
        }
        Some(count) if count >= 1_000 => format!("{}K", count / 1_000),
        Some(count) => count.to_string(),
    }
}

/// "$2.50", "$0.075", "$15.00".
fn price(cost: Option<f64>) -> String {
    cost.map_or(UNKNOWN.into(), |cost| format!("${}", decimal(cost)))
}

/// Two to four decimals, without further trailing zeros.
fn decimal(value: f64) -> String {
    let full = format!("{value:.4}");
    let trimmed = full.trim_end_matches('0');
    let decimals = trimmed.split_once('.').map_or(0, |(_, fraction)| fraction.len());
    format!("{value:.*}", decimals.max(2))
}

/// The catalog provider whose base URL is this one, ignoring a trailing slash.
pub(super) fn provider_for_url(providers: &[Provider], url: &str) -> Option<usize> {
    let url = url.trim().trim_end_matches('/');
    if url.is_empty() {
        return None;
    }
    providers.iter().position(|provider| {
        provider
            .api
            .as_deref()
            .is_some_and(|api| api.trim_end_matches('/') == url)
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Pick {
    Custom,
    /// An index into the loaded providers.
    Provider(usize),
}

#[derive(Clone)]
pub(super) struct ProviderItem {
    pick: Pick,
    title: SharedString,
    search: String,
    /// The catalog's id, which also names the logo; none for Custom.
    logo: Option<SharedString>,
}

pub(super) fn provider_items(providers: &[Provider]) -> Vec<ProviderItem> {
    let custom = ProviderItem {
        pick: Pick::Custom,
        title: "Custom".into(),
        search: "custom".into(),
        logo: None,
    };
    let listed = providers.iter().enumerate().map(|(index, provider)| ProviderItem {
        pick: Pick::Provider(index),
        title: provider.name.clone().into(),
        search: format!("{} {}", provider.name, provider.id).to_lowercase(),
        logo: Some(provider.id.clone().into()),
    });
    std::iter::once(custom).chain(listed).collect()
}

impl SelectItem for ProviderItem {
    type Value = Pick;

    fn title(&self) -> SharedString {
        self.title.clone()
    }

    fn render(&self, _: &mut Window, cx: &mut gpui_kit::App) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .gap(px(space::S2))
            .min_w_0()
            .child(logos::mark(self.logo.as_deref(), cx))
            .child(div().min_w_0().truncate().child(self.title.clone()))
    }

    fn value(&self) -> &Pick {
        &self.pick
    }

    fn matches(&self, query: &str) -> bool {
        self.search.contains(&query.to_lowercase())
    }
}

#[derive(Clone)]
pub(super) struct ModelItem {
    index: usize,
    title: SharedString,
    details: SharedString,
    search: String,
}

pub(super) fn model_items(models: &[Model]) -> Vec<ModelItem> {
    models
        .iter()
        .enumerate()
        .map(|(index, model)| ModelItem {
            index,
            title: model.name.clone().into(),
            details: model.details().into(),
            search: format!("{} {}", model.name, model.id).to_lowercase(),
        })
        .collect()
}

impl SelectItem for ModelItem {
    type Value = usize;

    fn title(&self) -> SharedString {
        self.title.clone()
    }

    /// One line each, so every row has the same height in the virtual list.
    fn render(&self, _: &mut Window, cx: &mut gpui_kit::App) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .child(div().truncate().child(self.title.clone()))
            .child(
                div()
                    .truncate()
                    .text_size(px(text::XS))
                    .text_color(palette(cx).text_muted)
                    .child(self.details.clone()),
            )
    }

    fn value(&self) -> &usize {
        &self.index
    }

    fn matches(&self, query: &str) -> bool {
        self.search.contains(&query.to_lowercase())
    }
}

#[cfg(test)]
mod tests {
    use super::{parse, price, provider_for_url, tokens};

    const FIXTURE: &str = r#"{
        "zeta": {
            "id": "zeta", "name": "Zeta Cloud", "env": ["ZETA_API_KEY", 7],
            "api": "https://api.zeta.example/v1", "doc": "https://docs.zeta.example",
            "models": {
                "z-large": {
                    "id": "z-large", "name": "Z Large", "tool_call": true, "reasoning": false,
                    "modalities": {"input": ["text", "image"], "output": ["text"]},
                    "limit": {"context": 128000, "output": 8192},
                    "cost": {"input": 2.5, "output": 10}
                },
                "z-old": {"id": "z-old", "name": "Z Old", "status": "deprecated"},
                "z-odd": {"name": 5, "limit": "big", "cost": {"input": -1, "output": "free"}}
            }
        },
        "alpha": {
            "id": "alpha\u0007", "name": "Alpha", "api": "javascript:alert(1)", "doc": "http://docs.example",
            "models": []
        },
        "broken": 42
    }"#;

    #[test]
    fn a_saved_url_finds_its_catalog_provider_whatever_the_trailing_slash() {
        let providers = parse(FIXTURE.as_bytes()).unwrap();
        // Sorted by name: Alpha (no usable address), Zeta Cloud.
        assert_eq!(provider_for_url(&providers, "https://api.zeta.example/v1"), Some(1));
        assert_eq!(provider_for_url(&providers, " https://api.zeta.example/v1/ "), Some(1));
        assert_eq!(provider_for_url(&providers, "https://api.zeta.example"), None);
        assert_eq!(provider_for_url(&providers, "https://other.example/v1"), None);
        assert_eq!(provider_for_url(&providers, ""), None);
    }

    #[test]
    fn parses_tolerantly_and_drops_unsafe_values() {
        let providers = parse(FIXTURE.as_bytes()).unwrap();
        let names: Vec<_> = providers.iter().map(|provider| provider.name.as_str()).collect();
        assert_eq!(names, ["Alpha", "Zeta Cloud"]);

        let alpha = &providers[0];
        assert_eq!(alpha.id, "alpha");
        assert!(alpha.api.is_none() && alpha.doc.is_none() && alpha.models.is_empty());

        let zeta = &providers[1];
        assert_eq!(zeta.api.as_deref(), Some("https://api.zeta.example/v1"));
        assert_eq!(zeta.env, ["ZETA_API_KEY"]);
        let models: Vec<_> = zeta.models.iter().map(|model| model.id.as_str()).collect();
        assert_eq!(models, ["z-large", "z-odd"]);
        assert_eq!(
            zeta.models[0].details(),
            "Context 128K · $2.50 in · $10.00 out per 1M tokens · Tools · Images"
        );
        assert_eq!(zeta.models[1].details(), "Context – · – in · – out per 1M tokens");
    }

    #[test]
    fn only_encrypted_addresses_without_a_user_part_and_visible_names_pass() {
        assert!(super::is_https_without_user("https://api.example.com/v1?a=b@c"));
        for url in ["http://api.example.com", "https://trusted.example@other.example/v1", ""] {
            assert!(!super::is_https_without_user(url), "{url}");
        }
        assert_eq!(super::clean("a\u{202E}b\u{200B}c\n", 10).as_deref(), Some("abc"));
    }

    #[test]
    fn rejects_what_is_not_a_catalog() {
        assert!(parse(b"[1, 2]").is_err());
        assert!(parse(b"not json").is_err());
        assert!(parse(b"{}").unwrap().is_empty());
    }

    #[test]
    fn formats_sizes_and_prices() {
        assert_eq!(tokens(Some(1_000_000)), "1M");
        assert_eq!(tokens(Some(1_048_576)), "1M");
        assert_eq!(tokens(Some(200_000)), "200K");
        assert_eq!(tokens(None), "–");
        assert_eq!(price(Some(0.075)), "$0.075");
        assert_eq!(price(Some(15.)), "$15.00");
        assert_eq!(price(Some(0.)), "$0.00");
    }
}
