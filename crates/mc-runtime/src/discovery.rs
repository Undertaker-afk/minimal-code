//! Opt-in discovery for OpenAI-compatible provider models.
//!
//! Discovery combines a provider's `/models` response with Models.dev and explicit registry
//! metadata. Provider responses are cached for 24 hours; network failures fall back to stale cache
//! and then to configured models.

use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use mc_tokens::{ModelRegistry, ProviderAuth};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Catalog, CatalogModel, FetchPolicy, Known, ModelOrigin, provider::models_endpoint};

const CACHE_TTL: Duration = Duration::from_secs(24 * 60 * 60);

/// Per-call network and cache settings. Network access is disabled by default.
#[derive(Clone, Debug)]
pub struct DiscoveryPolicy {
    /// Permit a request to the provider's `/models` endpoint.
    pub enabled: bool,
    /// Ignore a fresh cache and request a new list when enabled.
    pub refresh: bool,
    /// Directory for provider-specific cache files.
    pub cache_dir: PathBuf,
    /// Optional Models.dev fetch policy. Its network access is independently opt-in.
    pub models_dev: FetchPolicy,
}

impl DiscoveryPolicy {
    /// Offline policy using the standard user cache directory.
    pub fn offline() -> Self {
        Self {
            enabled: false,
            refresh: false,
            cache_dir: default_cache_dir(),
            models_dev: FetchPolicy::offline(),
        }
    }
}

impl Default for DiscoveryPolicy {
    fn default() -> Self {
        Self::offline()
    }
}

/// Discover models from `{base_url}/models`, then merge Models.dev and explicit registry values.
///
/// `api_key` is used only when `auth` is `Key`. The operation tolerates network and cache failures:
/// it returns stale cached rows, or configured rows when no cache is available.
pub async fn discover_models(
    provider_id: &str,
    base_url: &str,
    api_key: Option<&str>,
    auth: ProviderAuth,
    registry: &ModelRegistry,
    policy: &DiscoveryPolicy,
) -> Vec<CatalogModel> {
    let path = policy.cache_dir.join(format!("{}.json", cache_component(provider_id)));
    let cached = read_cache(&path);
    let provider_models = if let Some((saved_at, models)) = cached.as_ref()
        && !policy.refresh
        && saved_at.elapsed().unwrap_or_default() < CACHE_TTL
    {
        Some(models.clone())
    } else if policy.enabled {
        match fetch_models(
            &models_endpoint(base_url),
            api_key.filter(|_| auth == ProviderAuth::Key),
        )
        .await
        {
            Ok(models) => {
                let _ = write_cache(&path, &models);
                Some(models)
            }
            Err(_) => cached.as_ref().map(|(_, models)| models.clone()),
        }
    } else {
        cached.as_ref().map(|(_, models)| models.clone())
    };

    let models_dev = load_models_dev(&policy.models_dev).await;
    let mut rows = provider_models
        .unwrap_or_default()
        .into_iter()
        .map(|raw| {
            let id = raw.get("id").and_then(Value::as_str).unwrap_or_default().to_owned();
            let mut row = CatalogModel::blank(provider_id, &id, ModelOrigin::Catalog);
            row.name = raw
                .get("name")
                .and_then(Value::as_str)
                .map_or(Known::Unknown, |v| Known::Known(v.to_owned()));
            row.context = integer_field(&raw, "context_length").map_or(Known::Unknown, Known::Known);
            if let Some(pricing) = raw.get("pricing") {
                row.input_price = number_field(pricing, "prompt")
                    .map(|v| v * 1_000_000.0)
                    .map_or(Known::Unknown, Known::Known);
                row.output_price = number_field(pricing, "completion")
                    .map(|v| v * 1_000_000.0)
                    .map_or(Known::Unknown, Known::Known);
            }
            enrich_from_models_dev(&mut row, models_dev.as_ref());
            row
        })
        .collect::<Vec<_>>();

    let explicit = registry.models.iter().filter(|(_, spec)| spec.provider == provider_id);
    for (id, spec) in explicit {
        let target = if let Some(row) = rows.iter_mut().find(|row| row.model_id == *id) {
            row.origin = ModelOrigin::CatalogAndOverride;
            row
        } else {
            rows.push(CatalogModel::blank(provider_id, id, ModelOrigin::Override));
            rows.last_mut().expect("model was just pushed")
        };
        if let Some(context) = spec.context {
            target.context = Known::Known(context.into());
        }
        if let Some(max_output) = spec.max_output {
            target.max_output = Known::Known(max_output.into());
        }
        if let Some(price) = spec.price {
            target.input_price = Known::Known(price.input);
            target.output_price = Known::Known(price.output);
            target.cache_write_price = Known::Known(price.cache_write);
            target.cache_read_price = Known::Known(price.cache_read);
        }
        if let Some(tokenizer) = (!spec.tokenizer.is_empty()).then_some(spec.tokenizer.clone()) {
            target.tokenizer = Known::Known(tokenizer);
        }
        if let Some(format) = &spec.edit_format {
            target.edit_format = Known::Known(format.clone());
        }
    }
    rows.sort_by(|a, b| a.model_id.cmp(&b.model_id));
    rows
}

/// Refresh a provider cache after explicitly opting in to network access.
pub async fn refresh_models(
    provider_id: &str,
    base_url: &str,
    api_key: Option<&str>,
    auth: ProviderAuth,
    registry: &ModelRegistry,
    mut policy: DiscoveryPolicy,
) -> Vec<CatalogModel> {
    policy.enabled = true;
    policy.refresh = true;
    discover_models(provider_id, base_url, api_key, auth, registry, &policy).await
}

fn enrich_from_models_dev(row: &mut CatalogModel, catalog: Option<&Catalog>) {
    let Some(catalog) = catalog else {
        return;
    };
    let id = row.model_id.as_str();
    let bare = id.rsplit('/').next().unwrap_or(id);
    let free_stripped = id.strip_suffix(":free").unwrap_or(id);
    let bare_free_stripped = free_stripped.rsplit('/').next().unwrap_or(free_stripped);
    let source = [id, bare, free_stripped, bare_free_stripped]
        .into_iter()
        .find_map(|candidate| catalog.models().find(|model| model.model_id == candidate));
    let Some(source) = source else {
        return;
    };
    macro_rules! copy_unknown {
        ($field:ident) => {
            if row.$field.is_unknown() {
                row.$field = source.$field.clone();
            }
        };
    }
    copy_unknown!(context);
    copy_unknown!(max_output);
    copy_unknown!(input_price);
    copy_unknown!(output_price);
    copy_unknown!(cache_read_price);
    copy_unknown!(cache_write_price);
    copy_unknown!(tokenizer);
    copy_unknown!(edit_format);
    if row.name.is_unknown() {
        row.name = source.name.clone();
    }
}

async fn load_models_dev(policy: &FetchPolicy) -> Option<Catalog> {
    if !policy.enabled {
        return Catalog::bundled().ok();
    }
    let fetcher = crate::ReqwestFetcher::new().ok()?;
    let path = default_cache_dir().join("models.dev.json");
    Catalog::load_cached(path, policy, &fetcher)
        .await
        .ok()
        .or_else(|| Catalog::bundled().ok())
}

async fn fetch_models(url: &str, key: Option<&str>) -> Result<Vec<Value>, ()> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|_| ())?;
    let mut request = client.get(url);
    if let Some(key) = key {
        request = request.bearer_auth(key);
    }
    let response = request.send().await.map_err(|_| ())?;
    if !response.status().is_success() {
        return Err(());
    }
    let value: Value = response.json().await.map_err(|_| ())?;
    value.get("data").and_then(Value::as_array).cloned().ok_or(())
}

fn read_cache(path: &Path) -> Option<(SystemTime, Vec<Value>)> {
    let doc: CacheDocument = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    Some((UNIX_EPOCH.checked_add(Duration::from_secs(doc.saved_at))?, doc.models))
}

fn write_cache(path: &Path, models: &[Value]) -> std::io::Result<()> {
    fs::create_dir_all(path.parent().unwrap_or(Path::new(".")))?;
    let saved_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let bytes = serde_json::to_vec(&CacheDocument {
        saved_at,
        models: models.to_vec(),
    })
    .map_err(std::io::Error::other)?;
    fs::write(path, bytes)
}

#[derive(Serialize, Deserialize)]
struct CacheDocument {
    saved_at: u64,
    models: Vec<Value>,
}

fn number_field(value: &Value, key: &str) -> Option<f64> {
    value
        .get(key)
        .and_then(|v| v.as_f64().or_else(|| v.as_u64().map(|n| n as f64)))
}

fn integer_field(value: &Value, key: &str) -> Option<u64> {
    value.get(key).and_then(|v| {
        v.as_u64()
            .or_else(|| v.as_f64().filter(|n| *n >= 0.0).map(|n| n as u64))
    })
}

fn cache_component(provider_id: &str) -> String {
    provider_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn default_cache_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("XDG_CACHE_HOME"))
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache").into_os_string()))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("minimal-code")
        .join("models")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    async fn mock_models(body: &'static str) -> (String, tokio::sync::oneshot::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let (send, receive) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            let mut buf = [0; 1024];
            loop {
                let count = socket.read(&mut buf).await.unwrap();
                if count == 0 {
                    break;
                }
                request.extend_from_slice(&buf[..count]);
                if request.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            let _ = send.send(String::from_utf8_lossy(&request).into_owned());
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(response.as_bytes()).await;
        });
        (origin, receive)
    }

    #[test]
    fn cache_filenames_cannot_escape_directory() {
        assert_eq!(cache_component("provider/one"), "provider_one");
    }

    #[test]
    fn models_dev_matching_uses_suffix_and_strips_free_only_for_lookup() {
        let catalog = Catalog::parse(r#"{"vendor":{"models":{"model":{"name":"Catalog Name","limit":{"context":1000,"output":100},"cost":{"input":1.25,"output":2.5}}}}}"#).unwrap();
        let mut row = CatalogModel::blank("kilo", "org/model:free", ModelOrigin::Catalog);
        enrich_from_models_dev(&mut row, Some(&catalog));
        assert_eq!(row.name, Known::Known("Catalog Name".into()));
        assert_eq!(row.context, Known::Known(1000));
        assert_eq!(row.input_price, Known::Known(1.25));
        assert_eq!(row.model_id, "org/model:free");
    }

    #[tokio::test]
    async fn parses_extended_models_caches_and_prefers_explicit_metadata() {
        let body = r#"{"data":[{"id":"explicit","name":"Provider Name","context_length":4096,"pricing":{"prompt":0.000002,"completion":0.000004},"extra":true},{"id":"nvidia/nemotron-3.5-lightning:free","name":"Nemotron Free","context_length":32768},{"id":"standard-only"}]}"#;
        let (origin, request) = mock_models(body).await;
        let temp = tempfile::tempdir().unwrap();
        let registry = ModelRegistry::from_toml_str(
            r#"
            [providers.p]
            base_url = "http://unused/v1"
            [models.explicit]
            provider = "p"
            context = 9999
            max_output = 2048
            price = { input = 7.0, output = 9.0, cache_write = 0.0, cache_read = 0.0 }
            edit_format = "linepatch"
        "#,
        )
        .unwrap();
        let policy = DiscoveryPolicy {
            enabled: true,
            refresh: false,
            cache_dir: temp.path().into(),
            models_dev: FetchPolicy::offline(),
        };
        let rows = discover_models(
            "p",
            &format!("{origin}/api/gateway"),
            None,
            ProviderAuth::None,
            &registry,
            &policy,
        )
        .await;
        let request = request.await.unwrap();
        assert!(request.to_ascii_lowercase().starts_with("get /api/gateway/models "));
        assert!(!request.to_ascii_lowercase().contains("authorization:"));
        let explicit = rows.iter().find(|row| row.model_id == "explicit").unwrap();
        assert_eq!(explicit.name, Known::Known("Provider Name".into()));
        assert_eq!(explicit.context, Known::Known(9999));
        assert_eq!(explicit.max_output, Known::Known(2048));
        assert_eq!(explicit.input_price, Known::Known(7.0));
        assert_eq!(explicit.output_price, Known::Known(9.0));
        assert_eq!(explicit.tokenizer, Known::Known("o200k_base".into()));
        assert_eq!(explicit.edit_format, Known::Known("linepatch".into()));
        let free = rows.iter().find(|row| row.model_id.ends_with(":free")).unwrap();
        assert_eq!(free.context, Known::Known(32768));
        let standard = rows.iter().find(|row| row.model_id == "standard-only").unwrap();
        assert!(standard.context.is_unknown());
        assert!(temp.path().join("p.json").is_file());

        let offline = DiscoveryPolicy {
            enabled: false,
            ..policy
        };
        let cached = discover_models("p", "http://127.0.0.1:1", None, ProviderAuth::None, &registry, &offline).await;
        assert_eq!(cached, rows);
    }

    #[tokio::test]
    async fn discovery_error_falls_back_to_configured_models() {
        let registry = ModelRegistry::from_toml_str("[models.local]\nprovider='p'\ncontext=123\n").unwrap();
        let temp = tempfile::tempdir().unwrap();
        let policy = DiscoveryPolicy {
            enabled: true,
            cache_dir: temp.path().into(),
            ..DiscoveryPolicy::default()
        };
        let rows = discover_models("p", "http://127.0.0.1:1", None, ProviderAuth::None, &registry, &policy).await;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].model_id, "local");
        assert_eq!(rows[0].context, Known::Known(123));
    }
}
