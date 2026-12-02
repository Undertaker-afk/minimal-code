//! Provider protocol selection and the merged model catalog (PLAN.md §22.1.2).
//!
//! The protocol adapter is chosen from an explicit provider kind. URL text never selects it.
//! A Models.dev document supplies context and prices when those fields are present. Tokenizer,
//! edit format, and any omitted price or limit stay [`Known::Unknown`] until a local override
//! sets them. This module does not fetch the network unless the caller passes
//! [`FetchPolicy::enabled`].

use std::collections::BTreeMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;

use mc_llm::{AnthropicProvider, OllamaProvider, OpenAiCompatibleProvider, OpenAiResponsesProvider, Provider};
use mc_settings::{ProviderKind, SecretString};
use mc_tokens::{TokenError, TokenizerKind};
use serde_json::Value;
use thiserror::Error;

const BUNDLED_CATALOG: &str = include_str!("../assets/models.dev.json");
const MAX_CATALOG_BYTES: usize = 20 * 1024 * 1024;

/// How a configured provider speaks HTTP.
///
/// Each variant maps to one `mc-llm` client. The mapping is exhaustive and does not inspect URLs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProtocolAdapter {
    /// `AnthropicProvider` — Messages API.
    AnthropicMessages,
    /// `OpenAiResponsesProvider` — Responses API.
    OpenAiResponses,
    /// `OpenAiCompatibleProvider` — Chat Completions.
    OpenAiChatCompletions,
    /// `OllamaProvider` — native `/api/chat`.
    Ollama,
    /// `OpenAiCompatibleProvider` aimed at a caller-supplied endpoint. No path is appended.
    CustomCompatible,
}

impl ProtocolAdapter {
    /// Path appended to an API root. Custom endpoints have no canonical path.
    pub fn canonical_path(self) -> Option<&'static str> {
        match self {
            Self::AnthropicMessages => Some("/v1/messages"),
            Self::OpenAiResponses => Some("/v1/responses"),
            Self::OpenAiChatCompletions => Some("/v1/chat/completions"),
            Self::Ollama => Some("/api/chat"),
            Self::CustomCompatible => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::AnthropicMessages => "anthropic_messages",
            Self::OpenAiResponses => "openai_responses",
            Self::OpenAiChatCompletions => "openai_chat_completions",
            Self::Ollama => "ollama",
            Self::CustomCompatible => "custom_compatible",
        }
    }
}

impl std::fmt::Display for ProtocolAdapter {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Which OpenAI wire format to use. Required for [`ProviderKind::OpenAi`]; rejected otherwise.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenAiApi {
    Responses,
    ChatCompletions,
}

/// Whether `base_url` is the server origin or the full POST URL.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndpointForm {
    /// Append [`ProtocolAdapter::canonical_path`] to the origin.
    ///
    /// A path that already ends in the version segment that path starts with (`v1`, or `api` for
    /// Ollama) is not given that segment again.
    ApiRoot,
    /// POST to the URL as given.
    Exact,
}

/// A value read from a catalog or override. Absence is [`Known::Unknown`], never a filled-in default.
#[derive(Clone, Debug, PartialEq)]
pub enum Known<T> {
    Known(T),
    Unknown,
}

impl<T> Known<T> {
    pub fn as_ref(&self) -> Known<&T> {
        match self {
            Self::Known(value) => Known::Known(value),
            Self::Unknown => Known::Unknown,
        }
    }

    pub fn is_unknown(&self) -> bool {
        matches!(self, Self::Unknown)
    }
}

/// Where a catalog row's fields came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelOrigin {
    Catalog,
    Override,
    CatalogAndOverride,
}

/// One provider/model row after merging.
#[derive(Clone, Debug, PartialEq)]
pub struct CatalogModel {
    pub provider_id: String,
    pub model_id: String,
    pub name: Known<String>,
    pub context: Known<u64>,
    pub max_output: Known<u64>,
    pub input_price: Known<f64>,
    pub output_price: Known<f64>,
    pub cache_read_price: Known<f64>,
    pub cache_write_price: Known<f64>,
    pub tokenizer: Known<String>,
    pub edit_format: Known<String>,
    pub origin: ModelOrigin,
}

impl CatalogModel {
    /// Parse a known tokenizer name. An unknown name stays an error; it is not replaced.
    pub fn parsed_tokenizer(&self) -> Known<Result<TokenizerKind, TokenError>> {
        match &self.tokenizer {
            Known::Unknown => Known::Unknown,
            Known::Known(name) => Known::Known(TokenizerKind::parse(name)),
        }
    }

    pub(crate) fn blank(provider_id: &str, model_id: &str, origin: ModelOrigin) -> Self {
        Self {
            provider_id: provider_id.to_owned(),
            model_id: model_id.to_owned(),
            name: Known::Unknown,
            context: Known::Unknown,
            max_output: Known::Unknown,
            input_price: Known::Unknown,
            output_price: Known::Unknown,
            cache_read_price: Known::Unknown,
            cache_write_price: Known::Unknown,
            tokenizer: Known::Unknown,
            edit_format: Known::Unknown,
            origin,
        }
    }
}

/// Explicit local replacement for catalog fields. `None` leaves the current value alone.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelOverride {
    pub provider_id: String,
    pub model_id: String,
    pub context: Option<u64>,
    pub max_output: Option<u64>,
    pub input_price: Option<f64>,
    pub output_price: Option<f64>,
    pub cache_read_price: Option<f64>,
    pub cache_write_price: Option<f64>,
    pub tokenizer: Option<String>,
    pub edit_format: Option<String>,
}

impl ModelOverride {
    pub fn new(provider_id: impl Into<String>, model_id: impl Into<String>) -> Self {
        Self {
            provider_id: provider_id.into(),
            model_id: model_id.into(),
            context: None,
            max_output: None,
            input_price: None,
            output_price: None,
            cache_read_price: None,
            cache_write_price: None,
            tokenizer: None,
            edit_format: None,
        }
    }
}

/// When a cached catalog file may be downloaded. The default never opens a socket.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FetchPolicy {
    pub enabled: bool,
    pub refresh: bool,
    pub url: String,
}

impl Default for FetchPolicy {
    fn default() -> Self {
        Self {
            enabled: false,
            refresh: false,
            url: "https://models.dev/api.json".into(),
        }
    }
}

impl FetchPolicy {
    pub fn offline() -> Self {
        Self::default()
    }
}

/// Reads catalog bytes. Tests pass a fake. [`ReqwestFetcher`] is the optional network client.
pub trait CatalogFetcher {
    fn get_bytes<'a>(
        &'a self,
        url: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<u8>, CatalogError>> + Send + 'a>>;
}

/// GET a catalog document. Redirects are not followed.
pub struct ReqwestFetcher {
    client: reqwest::Client,
}

impl ReqwestFetcher {
    pub fn new() -> Result<Self, CatalogError> {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .map_err(|err| CatalogError::Fetch(err.to_string()))?;
        Ok(Self { client })
    }
}

impl CatalogFetcher for ReqwestFetcher {
    fn get_bytes<'a>(
        &'a self,
        url: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<u8>, CatalogError>> + Send + 'a>> {
        Box::pin(async move {
            let response = self
                .client
                .get(url)
                .send()
                .await
                .map_err(|err| CatalogError::Fetch(err.to_string()))?;
            let status = response.status();
            if !status.is_success() {
                return Err(CatalogError::Fetch(format!("catalog fetch returned HTTP {status}")));
            }
            let mut body = Vec::new();
            let mut response = response;
            while let Some(chunk) = response
                .chunk()
                .await
                .map_err(|err| CatalogError::Fetch(err.to_string()))?
            {
                ensure_catalog_size(body.len().saturating_add(chunk.len()))?;
                body.extend_from_slice(&chunk);
            }
            Ok(body)
        })
    }
}

/// Merged Models.dev rows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Catalog {
    models: BTreeMap<(String, String), CatalogModel>,
}

impl Catalog {
    /// Parse the checked-in sample. This does not touch the network.
    pub fn bundled() -> Result<Self, CatalogError> {
        Self::parse(BUNDLED_CATALOG)
    }

    pub fn parse(text: &str) -> Result<Self, CatalogError> {
        let text = text.trim_start_matches('\u{feff}');
        let value: Value = serde_json::from_str(text).map_err(|err| CatalogError::InvalidDocument(err.to_string()))?;
        Self::from_value(value)
    }

    pub fn load_path(path: impl AsRef<Path>) -> Result<Self, CatalogError> {
        let path = path.as_ref();
        let text = std::fs::read_to_string(path).map_err(|source| CatalogError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        Self::parse(&text)
    }

    /// Read `cache_path`. Calls `fetcher` only when `policy.enabled` is set and a fetch is required.
    pub async fn load_cached(
        cache_path: impl AsRef<Path>,
        policy: &FetchPolicy,
        fetcher: &dyn CatalogFetcher,
    ) -> Result<Self, CatalogError> {
        let cache_path = cache_path.as_ref();
        let exists = cache_path.is_file();
        if exists && !policy.refresh {
            return Self::load_path(cache_path);
        }
        if !policy.enabled {
            if exists {
                return Self::load_path(cache_path);
            }
            return Err(CatalogError::CacheMissing {
                path: cache_path.to_path_buf(),
            });
        }
        let bytes = fetcher.get_bytes(&policy.url).await?;
        ensure_catalog_size(bytes.len())?;
        let text = String::from_utf8(bytes)
            .map_err(|_| CatalogError::InvalidDocument("catalog download is not UTF-8".into()))?;
        let catalog = Self::parse(&text)?;
        write_cache(cache_path, text.as_bytes())?;
        Ok(catalog)
    }

    pub fn get(&self, provider_id: &str, model_id: &str) -> Option<&CatalogModel> {
        self.models.get(&(provider_id.to_owned(), model_id.to_owned()))
    }

    pub fn models(&self) -> impl Iterator<Item = &CatalogModel> {
        self.models.values()
    }

    pub fn len(&self) -> usize {
        self.models.len()
    }

    pub fn is_empty(&self) -> bool {
        self.models.is_empty()
    }

    /// Overlay one local override. Omitted fields do not erase catalog data.
    pub fn apply_override(&mut self, override_model: &ModelOverride) -> Result<(), CatalogError> {
        validate_override(override_model)?;
        let key = (override_model.provider_id.clone(), override_model.model_id.clone());
        let existed = self.models.contains_key(&key);
        let entry = self.models.entry(key).or_insert_with(|| {
            CatalogModel::blank(
                &override_model.provider_id,
                &override_model.model_id,
                ModelOrigin::Override,
            )
        });
        if existed && entry.origin != ModelOrigin::Override {
            entry.origin = ModelOrigin::CatalogAndOverride;
        }
        if let Some(context) = override_model.context {
            entry.context = Known::Known(context);
        }
        if let Some(max_output) = override_model.max_output {
            entry.max_output = Known::Known(max_output);
        }
        if let Some(price) = override_model.input_price {
            entry.input_price = Known::Known(price);
        }
        if let Some(price) = override_model.output_price {
            entry.output_price = Known::Known(price);
        }
        if let Some(price) = override_model.cache_read_price {
            entry.cache_read_price = Known::Known(price);
        }
        if let Some(price) = override_model.cache_write_price {
            entry.cache_write_price = Known::Known(price);
        }
        if let Some(tokenizer) = &override_model.tokenizer {
            entry.tokenizer = Known::Known(tokenizer.clone());
        }
        if let Some(edit_format) = &override_model.edit_format {
            entry.edit_format = Known::Known(edit_format.clone());
        }
        Ok(())
    }

    fn from_value(value: Value) -> Result<Self, CatalogError> {
        let root = value.as_object().ok_or_else(|| CatalogError::InvalidField {
            path: "$".into(),
            reason: "catalog root must be an object of providers".into(),
        })?;
        let mut models = BTreeMap::new();
        for (key, provider) in root {
            parse_provider(key, provider, &mut models)?;
        }
        Ok(Self { models })
    }
}

/// Failures while reading a catalog, a local override, or building a provider. No secrets are included.
#[derive(Debug, Error)]
pub enum CatalogError {
    #[error("model catalog file {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("model catalog document is invalid: {0}")]
    InvalidDocument(String),
    #[error("model catalog field {path} is invalid: {reason}")]
    InvalidField { path: String, reason: String },
    #[error("OpenAI provider kind needs an explicit Responses or Chat Completions protocol")]
    OpenAiProtocolRequired,
    #[error("OpenAI protocol was set for provider kind {kind}")]
    OpenAiProtocolUnexpected { kind: &'static str },
    #[error("endpoint must be an http(s) URL with no userinfo or whitespace")]
    InvalidEndpoint,
    #[error("model catalog cache {path} is missing and network fetch is disabled")]
    CacheMissing { path: PathBuf },
    #[error("model catalog fetch failed: {0}")]
    Fetch(String),
    #[error("model override {provider_id}/{model_id} is invalid: {reason}")]
    InvalidOverride {
        provider_id: String,
        model_id: String,
        reason: String,
    },
    #[error("{adapter} requires an API key")]
    MissingCredential { adapter: ProtocolAdapter },
}

impl PartialEq for CatalogError {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::InvalidDocument(left), Self::InvalidDocument(right)) => left == right,
            (
                Self::InvalidField {
                    path: left,
                    reason: left_reason,
                },
                Self::InvalidField {
                    path: right,
                    reason: right_reason,
                },
            ) => left == right && left_reason == right_reason,
            (Self::OpenAiProtocolRequired, Self::OpenAiProtocolRequired) => true,
            (Self::OpenAiProtocolUnexpected { kind: left }, Self::OpenAiProtocolUnexpected { kind: right }) => {
                left == right
            }
            (Self::InvalidEndpoint, Self::InvalidEndpoint) => true,
            (Self::CacheMissing { path: left }, Self::CacheMissing { path: right }) => left == right,
            (Self::Fetch(left), Self::Fetch(right)) => left == right,
            (
                Self::InvalidOverride {
                    provider_id: left_provider,
                    model_id: left_model,
                    reason: left_reason,
                },
                Self::InvalidOverride {
                    provider_id: right_provider,
                    model_id: right_model,
                    reason: right_reason,
                },
            ) => left_provider == right_provider && left_model == right_model && left_reason == right_reason,
            (Self::MissingCredential { adapter: left }, Self::MissingCredential { adapter: right }) => left == right,
            _ => false,
        }
    }
}

/// Map a settings provider kind onto one protocol adapter.
///
/// `openai_api` is required for [`ProviderKind::OpenAi`] and must be absent for every other kind.
/// The base URL is intentionally not an argument.
pub fn adapter_for(kind: ProviderKind, openai_api: Option<OpenAiApi>) -> Result<ProtocolAdapter, CatalogError> {
    match (kind, openai_api) {
        (ProviderKind::Anthropic, None) => Ok(ProtocolAdapter::AnthropicMessages),
        (ProviderKind::Ollama, None) => Ok(ProtocolAdapter::Ollama),
        (ProviderKind::Custom, None) => Ok(ProtocolAdapter::CustomCompatible),
        (ProviderKind::OpenAi, Some(OpenAiApi::Responses)) => Ok(ProtocolAdapter::OpenAiResponses),
        (ProviderKind::OpenAi, Some(OpenAiApi::ChatCompletions)) => Ok(ProtocolAdapter::OpenAiChatCompletions),
        (ProviderKind::OpenAi, None) => Err(CatalogError::OpenAiProtocolRequired),
        (_, Some(_)) => Err(CatalogError::OpenAiProtocolUnexpected { kind: kind_name(kind) }),
    }
}

pub fn kind_name(kind: ProviderKind) -> &'static str {
    match kind {
        ProviderKind::OpenAi => "open_ai",
        ProviderKind::Anthropic => "anthropic",
        ProviderKind::Ollama => "ollama",
        ProviderKind::Custom => "custom",
    }
}

/// Build the POST URL for `adapter`.
///
/// [`EndpointForm::ApiRoot`] appends that adapter's canonical path. When `base_url`'s path already
/// ends with the version segment the path starts with (`/v1` or `/v1/`, and `/api` or `/api/` for
/// Ollama), that segment is not added again: `https://host/v1` with chat completions is
/// `https://host/v1/chat/completions`. [`EndpointForm::Exact`] posts to `base_url` unchanged.
/// [`ProtocolAdapter::CustomCompatible`] never appends a path.
pub fn request_url(adapter: ProtocolAdapter, base_url: &str, form: EndpointForm) -> Result<String, CatalogError> {
    let base = validate_http_url(base_url)?;
    let path = match (adapter, form) {
        (ProtocolAdapter::CustomCompatible, _) => None,
        (_, EndpointForm::Exact) => None,
        (adapter, EndpointForm::ApiRoot) => adapter.canonical_path(),
    };
    Ok(match path {
        Some(path) => join_api_root(&base, path),
        None => base,
    })
}

/// Append `canonical` (`/v1/...` or `/api/...`) to an already validated `base`.
///
/// `base` may still carry a query or fragment. A trailing slash on the path is ignored, so
/// `https://h/v1` and `https://h/v1/` join the same way.
fn join_api_root(base: &str, canonical: &str) -> String {
    let Some(segment) = version_segment(canonical) else {
        return format!("{base}{canonical}");
    };
    let (path, suffix) = split_query(base);
    let path = path.trim_end_matches('/');
    if path_ends_with_segment(path, segment) {
        let rest = canonical.trim_start_matches('/').strip_prefix(segment).unwrap_or("");
        format!("{path}{rest}{suffix}")
    } else {
        // Append before a query or fragment, and drop a trailing slash so the join stays one slash.
        format!("{path}{canonical}{suffix}")
    }
}

/// First path segment of a canonical path, without the leading slash.
fn version_segment(canonical: &str) -> Option<&str> {
    match canonical.trim_start_matches('/').split('/').next() {
        Some(segment) if !segment.is_empty() => Some(segment),
        _ => None,
    }
}

fn split_query(url: &str) -> (&str, &str) {
    match url.find(['?', '#']) {
        Some(index) => (&url[..index], &url[index..]),
        None => (url, ""),
    }
}

/// `url_without_query` ends with `/{segment}` as a whole path segment.
fn path_ends_with_segment(url_without_query: &str, segment: &str) -> bool {
    let after_scheme = url_without_query
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(url_without_query);
    let path = after_scheme.split_once('/').map(|(_, path)| path).unwrap_or("");
    path.rsplit('/').next() == Some(segment)
}

/// Secret material handed to a provider or a probe.
///
/// [`SecretString`] implements this via [`SecretString::expose`].
/// Callers should pass the settings resolver's secret, not a long-lived `String`.
pub trait ProbeKey {
    /// The secret. Used only to fill one request header.
    fn expose_key(&self) -> &str;
}

impl ProbeKey for SecretString {
    fn expose_key(&self) -> &str {
        self.expose()
    }
}

/// Construct the `mc-llm` client for `adapter`.
///
/// `endpoint` is the POST URL. It is checked as an http(s) URL and is not used to pick the client.
/// The key is copied into the client, which keeps it for later requests. The connection probe does not.
pub fn build_provider(
    adapter: ProtocolAdapter,
    endpoint: &str,
    api_key: Option<&dyn ProbeKey>,
) -> Result<Arc<dyn Provider>, CatalogError> {
    let endpoint = validate_http_url(endpoint)?;
    let key = api_key.map(ProbeKey::expose_key).filter(|key| !key.is_empty());
    match adapter {
        ProtocolAdapter::AnthropicMessages => {
            let key = key.ok_or(CatalogError::MissingCredential { adapter })?;
            Ok(Arc::new(AnthropicProvider::with_endpoint(key, endpoint)))
        }
        ProtocolAdapter::OpenAiResponses => {
            let key = key.ok_or(CatalogError::MissingCredential { adapter })?;
            Ok(Arc::new(OpenAiResponsesProvider::with_endpoint(key, endpoint)))
        }
        ProtocolAdapter::OpenAiChatCompletions | ProtocolAdapter::CustomCompatible => Ok(Arc::new(
            OpenAiCompatibleProvider::new(endpoint, key.map(str::to_owned)),
        )),
        ProtocolAdapter::Ollama => Ok(Arc::new(OllamaProvider::new(endpoint, key.map(str::to_owned)))),
    }
}

/// JSON document `{ "overrides": [ { "provider_id", "model_id", ... } ] }`.
///
/// Only fields present on an object are returned. Missing price components stay unset.
pub fn overrides_from_json(text: &str) -> Result<Vec<ModelOverride>, CatalogError> {
    let text = text.trim_start_matches('\u{feff}');
    let value: Value = serde_json::from_str(text).map_err(|err| CatalogError::InvalidDocument(err.to_string()))?;
    let root = value.as_object().ok_or_else(|| CatalogError::InvalidField {
        path: "$".into(),
        reason: "override document must be an object".into(),
    })?;
    let Some(entries) = root.get("overrides") else {
        return Ok(Vec::new());
    };
    let entries = entries.as_array().ok_or_else(|| CatalogError::InvalidField {
        path: "overrides".into(),
        reason: "overrides must be an array".into(),
    })?;
    let mut out = Vec::with_capacity(entries.len());
    for (index, entry) in entries.iter().enumerate() {
        let path = format!("overrides[{index}]");
        let object = entry.as_object().ok_or_else(|| CatalogError::InvalidField {
            path: path.clone(),
            reason: "override must be an object".into(),
        })?;
        let provider_id = required_string(object.get("provider_id"), &format!("{path}.provider_id"))?;
        let model_id = required_string(object.get("model_id"), &format!("{path}.model_id"))?;
        let mut override_model = ModelOverride::new(provider_id, model_id);
        if object.contains_key("context") {
            override_model.context = Some(json_u64(object.get("context"), &format!("{path}.context"))?);
        }
        if object.contains_key("max_output") {
            override_model.max_output = Some(json_u64(object.get("max_output"), &format!("{path}.max_output"))?);
        }
        if object.contains_key("tokenizer") {
            override_model.tokenizer = Some(required_string(object.get("tokenizer"), &format!("{path}.tokenizer"))?);
        }
        if object.contains_key("edit_format") {
            override_model.edit_format = Some(required_string(
                object.get("edit_format"),
                &format!("{path}.edit_format"),
            )?);
        }
        if let Some(price) = object.get("price") {
            apply_json_price(&mut override_model, price, &format!("{path}.price"))?;
        }
        validate_override(&override_model)?;
        out.push(override_model);
    }
    Ok(out)
}

/// Read explicit fields from a `models.toml` document.
///
/// A missing `tokenizer` stays unset. The registry default (`o200k_base`) is not copied in.
pub fn overrides_from_models_toml(text: &str) -> Result<Vec<ModelOverride>, CatalogError> {
    let root: toml::Value = toml::from_str(text).map_err(|err| CatalogError::InvalidDocument(err.to_string()))?;
    let Some(models) = root.get("models") else {
        return Ok(Vec::new());
    };
    let models = models.as_table().ok_or_else(|| CatalogError::InvalidField {
        path: "models".into(),
        reason: "models must be a table".into(),
    })?;
    let mut out = Vec::with_capacity(models.len());
    for (model_id, value) in models {
        let path = format!("models.{model_id}");
        let table = value.as_table().ok_or_else(|| CatalogError::InvalidField {
            path: path.clone(),
            reason: "model entry must be a table".into(),
        })?;
        let provider_id = table
            .get("provider")
            .ok_or_else(|| CatalogError::InvalidField {
                path: format!("{path}.provider"),
                reason: "provider is required on a local override".into(),
            })
            .and_then(|value| toml_string(value, &format!("{path}.provider")))?;
        let mut override_model = ModelOverride::new(provider_id, model_id);
        if let Some(context) = table.get("context") {
            override_model.context = Some(toml_u64(context, &format!("{path}.context"))?);
        }
        if let Some(max_output) = table.get("max_output") {
            override_model.max_output = Some(toml_u64(max_output, &format!("{path}.max_output"))?);
        }
        if let Some(tokenizer) = table.get("tokenizer") {
            override_model.tokenizer = Some(toml_string(tokenizer, &format!("{path}.tokenizer"))?);
        }
        if let Some(edit_format) = table.get("edit_format") {
            override_model.edit_format = Some(toml_string(edit_format, &format!("{path}.edit_format"))?);
        }
        if let Some(price) = table.get("price") {
            apply_toml_price(&mut override_model, price, &format!("{path}.price"))?;
        }
        validate_override(&override_model)?;
        out.push(override_model);
    }
    Ok(out)
}

pub(crate) fn ensure_catalog_size(len: usize) -> Result<(), CatalogError> {
    if len > MAX_CATALOG_BYTES {
        Err(CatalogError::Fetch(format!(
            "catalog response is {len} bytes; limit is {MAX_CATALOG_BYTES}"
        )))
    } else {
        Ok(())
    }
}

fn parse_provider(
    key: &str,
    provider: &Value,
    models: &mut BTreeMap<(String, String), CatalogModel>,
) -> Result<(), CatalogError> {
    let provider_obj = provider.as_object().ok_or_else(|| CatalogError::InvalidField {
        path: key.to_owned(),
        reason: "provider must be an object".into(),
    })?;
    let provider_id = match provider_obj.get("id") {
        Some(Value::String(id)) => {
            validate_id(id, &format!("{key}.id"))?;
            id.clone()
        }
        None | Some(Value::Null) => {
            validate_id(key, key)?;
            key.to_owned()
        }
        Some(_) => {
            return Err(CatalogError::InvalidField {
                path: format!("{key}.id"),
                reason: "provider id must be a string".into(),
            });
        }
    };
    let Some(model_map) = provider_obj.get("models") else {
        return Ok(());
    };
    if model_map.is_null() {
        return Ok(());
    }
    let model_map = model_map.as_object().ok_or_else(|| CatalogError::InvalidField {
        path: format!("{key}.models"),
        reason: "models must be an object".into(),
    })?;
    for (model_key, model_value) in model_map {
        let model = parse_model(&provider_id, model_key, model_value)?;
        models.insert((provider_id.clone(), model.model_id.clone()), model);
    }
    Ok(())
}

fn parse_model(provider_id: &str, model_key: &str, value: &Value) -> Result<CatalogModel, CatalogError> {
    let path = format!("{provider_id}.models.{model_key}");
    let object = value.as_object().ok_or_else(|| CatalogError::InvalidField {
        path: path.clone(),
        reason: "model must be an object".into(),
    })?;
    validate_id(model_key, &path)?;
    if let Some(id) = object.get("id") {
        match id {
            Value::String(id) if id == model_key => {}
            Value::String(_) => {
                return Err(CatalogError::InvalidField {
                    path: format!("{path}.id"),
                    reason: "model id does not match its catalog key".into(),
                });
            }
            Value::Null => {}
            _ => {
                return Err(CatalogError::InvalidField {
                    path: format!("{path}.id"),
                    reason: "model id must be a string".into(),
                });
            }
        }
    }
    let mut model = CatalogModel::blank(provider_id, model_key, ModelOrigin::Catalog);
    model.name = json_known_string(object.get("name"), &format!("{path}.name"))?;
    if let Some(limit) = object.get("limit")
        && !limit.is_null()
    {
        let limit_obj = limit.as_object().ok_or_else(|| CatalogError::InvalidField {
            path: format!("{path}.limit"),
            reason: "limit must be an object".into(),
        })?;
        model.context = json_known_u64(limit_obj.get("context"), &format!("{path}.limit.context"))?;
        model.max_output = json_known_u64(limit_obj.get("output"), &format!("{path}.limit.output"))?;
    }
    if let Some(cost) = object.get("cost")
        && !cost.is_null()
    {
        let cost_obj = cost.as_object().ok_or_else(|| CatalogError::InvalidField {
            path: format!("{path}.cost"),
            reason: "cost must be an object".into(),
        })?;
        model.input_price = json_known_price(cost_obj.get("input"), &format!("{path}.cost.input"))?;
        model.output_price = json_known_price(cost_obj.get("output"), &format!("{path}.cost.output"))?;
        model.cache_read_price = json_known_price(cost_obj.get("cache_read"), &format!("{path}.cost.cache_read"))?;
        model.cache_write_price = json_known_price(cost_obj.get("cache_write"), &format!("{path}.cost.cache_write"))?;
    }
    if object.contains_key("tokenizer") {
        model.tokenizer = json_known_string(object.get("tokenizer"), &format!("{path}.tokenizer"))?;
    }
    if object.contains_key("edit_format") {
        model.edit_format = json_known_string(object.get("edit_format"), &format!("{path}.edit_format"))?;
    }
    Ok(model)
}

fn validate_http_url(raw: &str) -> Result<String, CatalogError> {
    let url = raw.trim();
    if url.is_empty() || url.chars().any(char::is_whitespace) {
        return Err(CatalogError::InvalidEndpoint);
    }
    let Some(rest) = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")) else {
        return Err(CatalogError::InvalidEndpoint);
    };
    if rest.is_empty() || rest.starts_with('/') {
        return Err(CatalogError::InvalidEndpoint);
    }
    let host = rest.split('/').next().unwrap_or("");
    if host.is_empty() || host.contains('@') || host.contains('\\') {
        return Err(CatalogError::InvalidEndpoint);
    }
    Ok(url.trim_end_matches('/').to_owned())
}

fn validate_id(id: &str, path: &str) -> Result<(), CatalogError> {
    if id.is_empty() || id.trim() != id || id.contains(['/', '\\', '\0']) {
        return Err(CatalogError::InvalidField {
            path: path.to_owned(),
            reason: "id must be a non-empty single path segment".into(),
        });
    }
    Ok(())
}

fn validate_override(override_model: &ModelOverride) -> Result<(), CatalogError> {
    let reason = |reason: String| CatalogError::InvalidOverride {
        provider_id: override_model.provider_id.clone(),
        model_id: override_model.model_id.clone(),
        reason,
    };
    if let Err(err) = validate_id(&override_model.provider_id, "provider_id") {
        let CatalogError::InvalidField { reason: detail, .. } = err else {
            return Err(err);
        };
        return Err(reason(detail));
    }
    if let Err(err) = validate_id(&override_model.model_id, "model_id") {
        let CatalogError::InvalidField { reason: detail, .. } = err else {
            return Err(err);
        };
        return Err(reason(detail));
    }
    for (name, value) in [
        ("context", override_model.context),
        ("max_output", override_model.max_output),
    ] {
        if value == Some(0) {
            return Err(reason(format!("{name} must be positive")));
        }
    }
    for (name, value) in [
        ("input", override_model.input_price),
        ("output", override_model.output_price),
        ("cache_read", override_model.cache_read_price),
        ("cache_write", override_model.cache_write_price),
    ] {
        if let Some(price) = value
            && (!price.is_finite() || price < 0.0)
        {
            return Err(reason(format!("{name} price must be a non-negative finite number")));
        }
    }
    for (name, value) in [
        ("tokenizer", override_model.tokenizer.as_deref()),
        ("edit_format", override_model.edit_format.as_deref()),
    ] {
        if let Some(text) = value
            && (text.is_empty() || text.trim() != text)
        {
            return Err(reason(format!("{name} must be a non-empty string")));
        }
    }
    Ok(())
}

fn json_known_u64(value: Option<&Value>, path: &str) -> Result<Known<u64>, CatalogError> {
    match value {
        None | Some(Value::Null) => Ok(Known::Unknown),
        Some(_) => Ok(Known::Known(json_u64(value, path)?)),
    }
}

fn json_u64(value: Option<&Value>, path: &str) -> Result<u64, CatalogError> {
    match value {
        Some(Value::Number(number)) => {
            let Some(parsed) = number.as_u64() else {
                return Err(CatalogError::InvalidField {
                    path: path.to_owned(),
                    reason: "expected a positive integer".into(),
                });
            };
            if parsed == 0 {
                return Err(CatalogError::InvalidField {
                    path: path.to_owned(),
                    reason: "expected a positive integer".into(),
                });
            }
            Ok(parsed)
        }
        _ => Err(CatalogError::InvalidField {
            path: path.to_owned(),
            reason: "expected a positive integer".into(),
        }),
    }
}

fn json_known_price(value: Option<&Value>, path: &str) -> Result<Known<f64>, CatalogError> {
    match value {
        None | Some(Value::Null) => Ok(Known::Unknown),
        Some(Value::Number(number)) => {
            let Some(parsed) = number.as_f64() else {
                return Err(CatalogError::InvalidField {
                    path: path.to_owned(),
                    reason: "expected a non-negative price".into(),
                });
            };
            if !parsed.is_finite() || parsed < 0.0 {
                return Err(CatalogError::InvalidField {
                    path: path.to_owned(),
                    reason: "expected a non-negative price".into(),
                });
            }
            Ok(Known::Known(parsed))
        }
        _ => Err(CatalogError::InvalidField {
            path: path.to_owned(),
            reason: "expected a non-negative price".into(),
        }),
    }
}

fn json_known_string(value: Option<&Value>, path: &str) -> Result<Known<String>, CatalogError> {
    match value {
        None | Some(Value::Null) => Ok(Known::Unknown),
        Some(_) => Ok(Known::Known(required_string(value, path)?)),
    }
}

fn required_string(value: Option<&Value>, path: &str) -> Result<String, CatalogError> {
    match value {
        Some(Value::String(text)) if !text.is_empty() && text.trim() == text => Ok(text.clone()),
        _ => Err(CatalogError::InvalidField {
            path: path.to_owned(),
            reason: "expected a non-empty string".into(),
        }),
    }
}

fn apply_json_price(override_model: &mut ModelOverride, price: &Value, path: &str) -> Result<(), CatalogError> {
    let object = price.as_object().ok_or_else(|| CatalogError::InvalidField {
        path: path.to_owned(),
        reason: "price must be an object".into(),
    })?;
    if object.contains_key("input") {
        override_model.input_price = json_known_price(object.get("input"), &format!("{path}.input"))?.known();
    }
    if object.contains_key("output") {
        override_model.output_price = json_known_price(object.get("output"), &format!("{path}.output"))?.known();
    }
    if object.contains_key("cache_read") {
        override_model.cache_read_price =
            json_known_price(object.get("cache_read"), &format!("{path}.cache_read"))?.known();
    }
    if object.contains_key("cache_write") {
        override_model.cache_write_price =
            json_known_price(object.get("cache_write"), &format!("{path}.cache_write"))?.known();
    }
    Ok(())
}

fn toml_string(value: &toml::Value, path: &str) -> Result<String, CatalogError> {
    match value.as_str() {
        Some(text) if !text.is_empty() && text.trim() == text => Ok(text.to_owned()),
        _ => Err(CatalogError::InvalidField {
            path: path.to_owned(),
            reason: "expected a non-empty string".into(),
        }),
    }
}

fn toml_u64(value: &toml::Value, path: &str) -> Result<u64, CatalogError> {
    let Some(parsed) = value.as_integer().filter(|number| *number > 0) else {
        return Err(CatalogError::InvalidField {
            path: path.to_owned(),
            reason: "expected a positive integer".into(),
        });
    };
    u64::try_from(parsed).map_err(|_| CatalogError::InvalidField {
        path: path.to_owned(),
        reason: "expected a positive integer".into(),
    })
}

#[allow(clippy::cast_precision_loss)]
fn integer_price(value: i64) -> f64 {
    value as f64
}

fn toml_price(value: &toml::Value, path: &str) -> Result<f64, CatalogError> {
    let parsed = value.as_float().or_else(|| value.as_integer().map(integer_price));
    match parsed {
        Some(price) if price.is_finite() && price >= 0.0 => Ok(price),
        _ => Err(CatalogError::InvalidField {
            path: path.to_owned(),
            reason: "expected a non-negative price".into(),
        }),
    }
}

fn apply_toml_price(override_model: &mut ModelOverride, price: &toml::Value, path: &str) -> Result<(), CatalogError> {
    let table = price.as_table().ok_or_else(|| CatalogError::InvalidField {
        path: path.to_owned(),
        reason: "price must be a table".into(),
    })?;
    if let Some(input) = table.get("input") {
        override_model.input_price = Some(toml_price(input, &format!("{path}.input"))?);
    }
    if let Some(output) = table.get("output") {
        override_model.output_price = Some(toml_price(output, &format!("{path}.output"))?);
    }
    if let Some(cache_read) = table.get("cache_read") {
        override_model.cache_read_price = Some(toml_price(cache_read, &format!("{path}.cache_read"))?);
    }
    if let Some(cache_write) = table.get("cache_write") {
        override_model.cache_write_price = Some(toml_price(cache_write, &format!("{path}.cache_write"))?);
    }
    Ok(())
}

fn write_cache(path: &Path, bytes: &[u8]) -> Result<(), CatalogError> {
    let mut tmp = path.to_path_buf();
    tmp.set_extension("tmp");
    std::fs::write(&tmp, bytes).map_err(|source| CatalogError::Io {
        path: tmp.clone(),
        source,
    })?;
    if path.exists() {
        std::fs::remove_file(path).map_err(|source| CatalogError::Io {
            path: path.to_path_buf(),
            source,
        })?;
    }
    if let Err(source) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(CatalogError::Io {
            path: path.to_path_buf(),
            source,
        });
    }
    Ok(())
}

trait KnownOption<T> {
    fn known(self) -> Option<T>;
}

impl KnownOption<f64> for Known<f64> {
    fn known(self) -> Option<f64> {
        match self {
            Known::Known(value) => Some(value),
            Known::Unknown => None,
        }
    }
}

/// Why a [`Catalog`] could not become a [`ModelRegistry`](mc_tokens::ModelRegistry).
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum RegistryError {
    /// The selected or listed provider has no row in the catalog (apply an override to add a custom one).
    #[error("provider `{0}` is not in the model catalog")]
    UnknownProvider(String),
    /// The provider exists but has no such model.
    #[error("model `{model}` is not offered by provider `{provider}` in the model catalog")]
    UnknownModel { provider: String, model: String },
    /// No provider was selected and the model id is not in the catalog at all.
    #[error("model `{0}` is not in the model catalog")]
    ModelNotFound(String),
    /// No provider was selected and several catalog providers offer the model; select one.
    #[error("model `{model}` is offered by several providers ({providers:?}); select a provider")]
    AmbiguousModel { model: String, providers: Vec<String> },
    /// Two selected rows share a registry id (the model id) but come from different providers.
    #[error("model id `{model}` would map to both `{first}` and `{second}`")]
    DuplicateModel {
        model: String,
        first: String,
        second: String,
    },
    /// A catalog value cannot be represented in a registry entry.
    #[error("model {provider}/{model}: {field} is invalid: {reason}")]
    InvalidValue {
        provider: String,
        model: String,
        field: &'static str,
        reason: String,
    },
}

/// Builds the model registry the host runs on from the merged catalog and the effective settings.
///
/// The result holds the selected model (`effective.model`, from `effective.provider` when set, otherwise the one
/// catalog provider that offers it) and every model named in a user provider's `models` list, keyed by model id.
/// Local overrides are part of the catalog: call [`Catalog::apply_override`] first (this is also how a custom
/// provider's model enters it). `effective.models.max_tokens` caps the selected model's output.
///
/// Unknown fields stay unknown: a model gets a price only when input, output, cache read and cache write are all
/// known, and the tokenizer defaults to `o200k_base` only when the catalog has none.
pub fn registry_from_catalog(
    catalog: &Catalog,
    effective: &mc_settings::EffectiveSettings,
) -> Result<mc_tokens::ModelRegistry, RegistryError> {
    let selected = match &effective.provider {
        Some(provider) => lookup(catalog, provider, &effective.model)?,
        None => {
            let mut rows = catalog.models().filter(|row| row.model_id == effective.model);
            let first = rows
                .next()
                .ok_or_else(|| RegistryError::ModelNotFound(effective.model.clone()))?;
            let rest: Vec<String> = rows.map(|row| row.provider_id.clone()).collect();
            if !rest.is_empty() {
                let mut providers = vec![first.provider_id.clone()];
                providers.extend(rest);
                return Err(RegistryError::AmbiguousModel {
                    model: effective.model.clone(),
                    providers,
                });
            }
            first
        }
    };
    let mut registry = mc_tokens::ModelRegistry::default();
    let mut selected_spec = model_spec(selected)?;
    if let Some(max_tokens) = effective.models.max_tokens {
        selected_spec.max_output = Some(u32::try_from(max_tokens).map_err(|_| RegistryError::InvalidValue {
            provider: selected.provider_id.clone(),
            model: selected.model_id.clone(),
            field: "max_tokens",
            reason: "does not fit in 32 bits".into(),
        })?);
    }
    registry.models.insert(selected.model_id.clone(), selected_spec);
    for (provider_id, definition) in &effective.providers {
        for model_id in &definition.models {
            let row = lookup(catalog, provider_id, model_id)?;
            if let Some(existing) = registry.models.get(&row.model_id) {
                if existing.provider != row.provider_id {
                    return Err(RegistryError::DuplicateModel {
                        model: row.model_id.clone(),
                        first: existing.provider.clone(),
                        second: row.provider_id.clone(),
                    });
                }
                continue;
            }
            registry.models.insert(row.model_id.clone(), model_spec(row)?);
        }
    }
    Ok(registry)
}

fn lookup<'a>(catalog: &'a Catalog, provider: &str, model: &str) -> Result<&'a CatalogModel, RegistryError> {
    match catalog.get(provider, model) {
        Some(row) => Ok(row),
        None if catalog.models().any(|row| row.provider_id == provider) => Err(RegistryError::UnknownModel {
            provider: provider.to_owned(),
            model: model.to_owned(),
        }),
        None => Err(RegistryError::UnknownProvider(provider.to_owned())),
    }
}

fn model_spec(row: &CatalogModel) -> Result<mc_tokens::ModelSpec, RegistryError> {
    let invalid = |field: &'static str, reason: String| RegistryError::InvalidValue {
        provider: row.provider_id.clone(),
        model: row.model_id.clone(),
        field,
        reason,
    };
    let narrow = |field: &'static str, value: &Known<u64>| match value {
        Known::Unknown => Ok(None),
        Known::Known(value) => u32::try_from(*value)
            .map(Some)
            .map_err(|_| invalid(field, "does not fit in 32 bits".into())),
    };
    let tokenizer = match row.parsed_tokenizer() {
        Known::Unknown => TokenizerKind::Tiktoken(mc_tokens::TiktokenEncoding::O200kBase),
        Known::Known(Ok(kind)) => kind,
        Known::Known(Err(error)) => return Err(invalid("tokenizer", error.to_string())),
    };
    let price = match (
        &row.input_price,
        &row.output_price,
        &row.cache_read_price,
        &row.cache_write_price,
    ) {
        (Known::Known(input), Known::Known(output), Known::Known(cache_read), Known::Known(cache_write)) => {
            Some(mc_tokens::ModelPrice {
                input: *input,
                output: *output,
                cache_write: *cache_write,
                cache_read: *cache_read,
            })
        }
        _ => None,
    };
    let spec = mc_tokens::ModelSpec {
        provider: row.provider_id.clone(),
        context: narrow("context", &row.context)?,
        max_output: narrow("max_output", &row.max_output)?,
        price,
        tokenizer: tokenizer.as_str().to_owned(),
        edit_format: match &row.edit_format {
            Known::Known(name) => Some(name.clone()),
            Known::Unknown => None,
        },
        prompt_variant: None,
        freeform_tools: None,
        eager_input_streaming: None,
        effort: None,
        read_window: None,
        summary_min_lines: None,
        quirks: Vec::new(),
    };
    Ok(spec)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct StaticFetcher {
        body: &'static [u8],
        calls: std::sync::atomic::AtomicUsize,
    }

    impl CatalogFetcher for StaticFetcher {
        fn get_bytes<'a>(
            &'a self,
            _url: &'a str,
        ) -> Pin<Box<dyn Future<Output = Result<Vec<u8>, CatalogError>> + Send + 'a>> {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let body = self.body.to_vec();
            Box::pin(async move { Ok(body) })
        }
    }

    struct BoomFetcher;

    impl CatalogFetcher for BoomFetcher {
        fn get_bytes<'a>(
            &'a self,
            _url: &'a str,
        ) -> Pin<Box<dyn Future<Output = Result<Vec<u8>, CatalogError>> + Send + 'a>> {
            Box::pin(async { Err(CatalogError::Fetch("fetcher was called".into())) })
        }
    }

    struct Key(&'static str);

    impl ProbeKey for Key {
        fn expose_key(&self) -> &str {
            self.0
        }
    }

    #[test]
    fn adapter_is_explicit_and_ignores_urls() {
        assert_eq!(
            adapter_for(ProviderKind::Anthropic, None).unwrap(),
            ProtocolAdapter::AnthropicMessages
        );
        assert_eq!(
            adapter_for(ProviderKind::Ollama, None).unwrap(),
            ProtocolAdapter::Ollama
        );
        assert_eq!(
            adapter_for(ProviderKind::Custom, None).unwrap(),
            ProtocolAdapter::CustomCompatible
        );
        assert_eq!(
            adapter_for(ProviderKind::OpenAi, Some(OpenAiApi::Responses)).unwrap(),
            ProtocolAdapter::OpenAiResponses
        );
        assert_eq!(
            adapter_for(ProviderKind::OpenAi, Some(OpenAiApi::ChatCompletions)).unwrap(),
            ProtocolAdapter::OpenAiChatCompletions
        );
        assert_eq!(
            adapter_for(ProviderKind::OpenAi, None).unwrap_err(),
            CatalogError::OpenAiProtocolRequired
        );
        assert_eq!(
            adapter_for(ProviderKind::Anthropic, Some(OpenAiApi::Responses)).unwrap_err(),
            CatalogError::OpenAiProtocolUnexpected { kind: "anthropic" }
        );

        let base = "http://127.0.0.1:9/v1";
        assert_eq!(
            request_url(ProtocolAdapter::OpenAiChatCompletions, base, EndpointForm::ApiRoot).unwrap(),
            "http://127.0.0.1:9/v1/chat/completions"
        );
        assert_eq!(
            request_url(ProtocolAdapter::AnthropicMessages, base, EndpointForm::ApiRoot).unwrap(),
            "http://127.0.0.1:9/v1/messages"
        );
        assert_eq!(
            request_url(ProtocolAdapter::Ollama, "http://127.0.0.1:11434", EndpointForm::ApiRoot).unwrap(),
            "http://127.0.0.1:11434/api/chat"
        );
        assert_eq!(
            request_url(
                ProtocolAdapter::CustomCompatible,
                "http://127.0.0.1:9/my/custom",
                EndpointForm::ApiRoot
            )
            .unwrap(),
            "http://127.0.0.1:9/my/custom"
        );
        assert_eq!(
            request_url(
                ProtocolAdapter::AnthropicMessages,
                "http://127.0.0.1:9/v1/messages",
                EndpointForm::Exact
            )
            .unwrap(),
            "http://127.0.0.1:9/v1/messages"
        );
        assert!(
            request_url(
                ProtocolAdapter::Ollama,
                "http://user:secret@127.0.0.1",
                EndpointForm::ApiRoot
            )
            .is_err()
        );
        assert!(request_url(ProtocolAdapter::Ollama, "ftp://127.0.0.1", EndpointForm::ApiRoot).is_err());
    }

    #[test]
    fn api_root_does_not_repeat_a_version_segment() {
        let chat = ProtocolAdapter::OpenAiChatCompletions;
        let root = EndpointForm::ApiRoot;
        assert_eq!(
            request_url(chat, "https://h", root).unwrap(),
            "https://h/v1/chat/completions"
        );
        assert_eq!(
            request_url(chat, "https://h/", root).unwrap(),
            "https://h/v1/chat/completions"
        );
        assert_eq!(
            request_url(chat, "https://h/v1", root).unwrap(),
            "https://h/v1/chat/completions"
        );
        assert_eq!(
            request_url(chat, "https://h/v1/", root).unwrap(),
            "https://h/v1/chat/completions"
        );
        assert_eq!(
            request_url(chat, "https://h/openai/v1", root).unwrap(),
            "https://h/openai/v1/chat/completions"
        );
        assert_eq!(
            request_url(chat, "https://h/v1?x=1", root).unwrap(),
            "https://h/v1/chat/completions?x=1"
        );
        assert_eq!(
            request_url(chat, "https://h?x=1", root).unwrap(),
            "https://h/v1/chat/completions?x=1"
        );
        assert_eq!(
            request_url(chat, "https://h/v1#frag", root).unwrap(),
            "https://h/v1/chat/completions#frag"
        );
        // A longer segment that merely contains the version text still gets the full path.
        assert_eq!(
            request_url(chat, "https://h/v11", root).unwrap(),
            "https://h/v11/v1/chat/completions"
        );

        assert_eq!(
            request_url(chat, "https://h/v1/chat/completions", EndpointForm::Exact).unwrap(),
            "https://h/v1/chat/completions"
        );
        assert_eq!(
            request_url(chat, "https://h/v1/", EndpointForm::Exact).unwrap(),
            "https://h/v1"
        );

        let ollama = ProtocolAdapter::Ollama;
        assert_eq!(request_url(ollama, "https://h", root).unwrap(), "https://h/api/chat");
        assert_eq!(request_url(ollama, "https://h/", root).unwrap(), "https://h/api/chat");
        assert_eq!(
            request_url(ollama, "https://h/api", root).unwrap(),
            "https://h/api/chat"
        );
        assert_eq!(
            request_url(ollama, "https://h/api/", root).unwrap(),
            "https://h/api/chat"
        );
        assert_eq!(
            request_url(ollama, "https://h/api/chat", EndpointForm::Exact).unwrap(),
            "https://h/api/chat"
        );
    }

    #[test]
    fn bundled_catalog_keeps_missing_fields_unknown() {
        let catalog = Catalog::bundled().unwrap();
        let sonnet = catalog.get("anthropic", "claude-sonnet").unwrap();
        assert_eq!(sonnet.name, Known::Known("Claude Sonnet".into()));
        assert_eq!(sonnet.context, Known::Known(200_000));
        assert_eq!(sonnet.max_output, Known::Known(64_000));
        assert_eq!(sonnet.input_price, Known::Known(3.0));
        assert_eq!(sonnet.output_price, Known::Known(15.0));
        assert_eq!(sonnet.cache_read_price, Known::Known(0.3));
        assert_eq!(sonnet.cache_write_price, Known::Known(3.75));
        assert!(sonnet.tokenizer.is_unknown());
        assert!(sonnet.edit_format.is_unknown());
        assert_eq!(sonnet.origin, ModelOrigin::Catalog);

        let partial = catalog.get("anthropic", "claude-partial").unwrap();
        assert!(partial.context.is_unknown());
        assert!(partial.max_output.is_unknown());
        assert!(partial.input_price.is_unknown());
        assert!(partial.output_price.is_unknown());
        assert!(partial.cache_read_price.is_unknown());
        assert!(partial.cache_write_price.is_unknown());
        assert!(partial.tokenizer.is_unknown());
        assert!(partial.edit_format.is_unknown());

        let llama = catalog.get("ollama", "llama").unwrap();
        assert!(llama.name.is_unknown());
        assert!(llama.context.is_unknown());
        assert_eq!(llama.input_price, Known::Known(0.0));
        assert_eq!(llama.output_price, Known::Known(0.0));
        assert!(llama.cache_read_price.is_unknown());
    }

    #[test]
    fn extra_cost_fields_are_not_copied_into_prices() {
        let catalog = Catalog::parse(
            r#"{"lab":{"id":"lab","models":{"m":{"id":"m","limit":{"input":999},"cost":{"reasoning":9,"cache_read":0.1}}}}}"#,
        )
        .unwrap();
        let model = catalog.get("lab", "m").unwrap();
        assert!(model.context.is_unknown());
        assert!(model.max_output.is_unknown());
        assert!(model.input_price.is_unknown());
        assert!(model.output_price.is_unknown());
        assert_eq!(model.cache_read_price, Known::Known(0.1));
        assert!(model.cache_write_price.is_unknown());
        assert!(model.tokenizer.is_unknown());
    }

    #[test]
    fn invalid_catalog_values_are_errors() {
        let err = Catalog::parse(r#"{"lab":{"models":{"m":{"limit":{"context":"big"}}}}}"#).unwrap_err();
        assert!(matches!(err, CatalogError::InvalidField { .. }));
        let err = Catalog::parse(r#"{"lab":{"models":{"m":{"cost":{"input":-1}}}}}"#).unwrap_err();
        assert!(matches!(err, CatalogError::InvalidField { .. }));
        let err = Catalog::parse("[]").unwrap_err();
        assert!(matches!(err, CatalogError::InvalidField { .. }));
        let err = Catalog::parse("{").unwrap_err();
        assert!(matches!(err, CatalogError::InvalidDocument(_)));
        let err = Catalog::parse(r#"{"lab":{"models":{"m":{"id":"other"}}}}"#).unwrap_err();
        assert!(matches!(err, CatalogError::InvalidField { .. }));
        assert!(Catalog::parse("\u{feff}{\"lab\":{\"models\":{}}}").is_ok());
    }

    #[test]
    fn explicit_tokenizer_is_kept_when_unsupported() {
        let catalog = Catalog::parse(r#"{"lab":{"models":{"m":{"tokenizer":"mystery"}}}}"#).unwrap();
        let model = catalog.get("lab", "m").unwrap();
        assert_eq!(model.tokenizer, Known::Known("mystery".into()));
        assert!(matches!(model.parsed_tokenizer(), Known::Known(Err(_))));
    }

    #[test]
    fn overrides_replace_only_present_fields() {
        let mut catalog = Catalog::bundled().unwrap();
        let mut over = ModelOverride::new("anthropic", "claude-partial");
        over.context = Some(111);
        over.tokenizer = Some("claude".into());
        over.input_price = Some(1.5);
        catalog.apply_override(&over).unwrap();
        let model = catalog.get("anthropic", "claude-partial").unwrap();
        assert_eq!(model.context, Known::Known(111));
        assert_eq!(model.tokenizer, Known::Known("claude".into()));
        assert_eq!(model.input_price, Known::Known(1.5));
        assert!(model.output_price.is_unknown());
        assert!(model.edit_format.is_unknown());
        assert_eq!(model.name, Known::Known("Claude Partial".into()));
        assert_eq!(model.origin, ModelOrigin::CatalogAndOverride);

        let mut local = ModelOverride::new("tnt-flo", "mimo");
        local.edit_format = Some("linepatch".into());
        catalog.apply_override(&local).unwrap();
        let created = catalog.get("tnt-flo", "mimo").unwrap();
        assert_eq!(created.origin, ModelOrigin::Override);
        assert_eq!(created.edit_format, Known::Known("linepatch".into()));
        assert!(created.context.is_unknown());
        assert!(created.tokenizer.is_unknown());
        assert!(created.input_price.is_unknown());
    }

    #[test]
    fn json_and_toml_overrides_do_not_invent_tokenizer() {
        let json = overrides_from_json(
            r#"{"overrides":[{"provider_id":"anthropic","model_id":"claude-sonnet","context":1000,"price":{"input":4}}]}"#,
        )
        .unwrap();
        assert_eq!(json.len(), 1);
        assert_eq!(json[0].context, Some(1000));
        assert_eq!(json[0].input_price, Some(4.0));
        assert!(json[0].output_price.is_none());
        assert!(json[0].tokenizer.is_none());
        assert!(json[0].edit_format.is_none());

        let toml = overrides_from_models_toml(
            r#"
[models."glm"]
provider = "tnt-flo"
context = 320000
edit_format = "linepatch"
prompt_variant = "compact"

[models."priced"]
provider = "tnt-flo"
tokenizer = "o200k_base"
price = { input = 1.0 }
"#,
        )
        .unwrap();
        assert_eq!(toml[0].model_id, "glm");
        assert_eq!(toml[0].context, Some(320_000));
        assert_eq!(toml[0].edit_format.as_deref(), Some("linepatch"));
        assert!(toml[0].tokenizer.is_none());
        assert!(toml[0].input_price.is_none());
        assert_eq!(toml[1].tokenizer.as_deref(), Some("o200k_base"));
        assert_eq!(toml[1].input_price, Some(1.0));
        assert!(toml[1].output_price.is_none());
        assert!(toml[1].context.is_none());
    }

    #[test]
    fn bad_overrides_fail() {
        let err = overrides_from_json(r#"{"overrides":[{"provider_id":"a","model_id":"b","context":0}]}"#).unwrap_err();
        assert!(matches!(
            err,
            CatalogError::InvalidField { .. } | CatalogError::InvalidOverride { .. }
        ));
        let err = overrides_from_models_toml("[models.x]\ncontext = 1\n").unwrap_err();
        assert!(matches!(err, CatalogError::InvalidField { .. }));
        let err = overrides_from_models_toml("[models.x]\nprovider = \"a\"\nprice = { input = -1 }\n").unwrap_err();
        assert!(matches!(err, CatalogError::InvalidField { .. }));
        let err = overrides_from_json(r#"{"overrides":[{"provider_id":"","model_id":"m"}]}"#).unwrap_err();
        assert!(matches!(err, CatalogError::InvalidField { .. }));
    }

    #[tokio::test]
    async fn disabled_fetch_does_not_call_the_fetcher() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing.json");
        let err = Catalog::load_cached(&missing, &FetchPolicy::offline(), &BoomFetcher)
            .await
            .unwrap_err();
        assert!(matches!(err, CatalogError::CacheMissing { .. }));

        let cached = dir.path().join("models.json");
        std::fs::write(&cached, BUNDLED_CATALOG).unwrap();
        let mut policy = FetchPolicy::offline();
        policy.enabled = true;
        let catalog = Catalog::load_cached(&cached, &policy, &BoomFetcher).await.unwrap();
        assert!(catalog.get("anthropic", "claude-sonnet").is_some());
    }

    #[tokio::test]
    async fn enabled_fetch_writes_the_cache() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("models.json");
        let fetcher = StaticFetcher {
            body: br#"{"lab":{"id":"lab","models":{"m":{"name":"M"}}}}"#,
            calls: std::sync::atomic::AtomicUsize::new(0),
        };
        let mut policy = FetchPolicy::offline();
        policy.enabled = true;
        policy.url = "http://127.0.0.1/catalog.json".into();
        let catalog = Catalog::load_cached(&cache, &policy, &fetcher).await.unwrap();
        assert_eq!(fetcher.calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(catalog.get("lab", "m").unwrap().name, Known::Known("M".into()));
        assert!(cache.is_file());

        policy.refresh = false;
        let again = Catalog::load_cached(&cache, &policy, &BoomFetcher).await.unwrap();
        assert_eq!(again.len(), 1);
    }

    #[test]
    fn fetch_size_limit_is_enforced() {
        assert!(ensure_catalog_size(MAX_CATALOG_BYTES).is_ok());
        assert!(ensure_catalog_size(MAX_CATALOG_BYTES + 1).is_err());
    }

    #[test]
    fn build_provider_follows_the_adapter() {
        let key = Key("secret");
        assert!(
            build_provider(
                ProtocolAdapter::AnthropicMessages,
                "https://example.test/v1/messages",
                None
            )
            .is_err()
        );
        assert!(
            build_provider(
                ProtocolAdapter::AnthropicMessages,
                "https://example.test/v1/messages",
                Some(&key)
            )
            .is_ok()
        );
        assert!(build_provider(ProtocolAdapter::Ollama, "http://127.0.0.1:11434/api/chat", None).is_ok());
        assert!(build_provider(ProtocolAdapter::CustomCompatible, "http://user:pw@host/v1", None).is_err());
        assert!(
            build_provider(
                ProtocolAdapter::OpenAiChatCompletions,
                "http://127.0.0.1/v1/chat/completions",
                None
            )
            .is_ok()
        );
    }
}
