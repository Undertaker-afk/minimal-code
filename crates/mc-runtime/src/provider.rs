//! Provider selection: endpoint and credentials from settings, the opt-in vault, environment variables or the
//! OpenCode config.

use std::{collections::BTreeMap, env, path::PathBuf, sync::Arc};

use mc_llm::{AnthropicProvider, OpenAiCompatibleProvider, OpenAiResponsesProvider, Provider, RetryPolicy};
use mc_settings::SecretString;
use mc_tokens::{ModelSpec, ProviderAuth, ProviderEntry};
use serde_json::Value;

use crate::retry::RetryResolver;

/// Builds the provider for a model. Hosts can replace it (tests use a scripted provider).
/// It may read files and the environment, so call it off any UI thread.
pub type ProviderFactory = Arc<dyn Fn(&ModelSpec) -> Result<Arc<dyn Provider>, String> + Send + Sync>;

/// The production factory: [`provider`].
pub fn default_provider_factory() -> ProviderFactory {
    Arc::new(provider)
}

/// A factory that takes endpoint and key from the registry's `[providers."<id>"]` tables first, then falls
/// back to [`provider`]'s environment and OpenCode lookup for anything a table leaves out.
pub fn registry_provider_factory(providers: BTreeMap<String, ProviderEntry>) -> ProviderFactory {
    if providers.is_empty() {
        return default_provider_factory();
    }
    Arc::new(move |spec| {
        let entry = providers.get(&spec.provider);
        let endpoint = entry.and_then(|e| e.base_url.clone());
        let key = entry.and_then(|e| e.api_key.clone()).map(SecretString::new);
        let policy = entry
            .and_then(|e| e.retry.as_ref())
            .map_or_else(RetryPolicy::default, |overrides| {
                overrides.apply_to(&RetryPolicy::default())
            });
        provider_with_retry(
            spec,
            endpoint,
            key,
            entry.and_then(|e| e.auth).unwrap_or_default(),
            Some(Arc::new(move || policy.clone())),
        )
    })
}

/// Creates the HTTP provider for `spec` from `MC_*` / provider-specific variables or `opencode.json`.
pub fn provider(spec: &ModelSpec) -> Result<Arc<dyn Provider>, String> {
    provider_with(spec, None, None)
}

/// Like [`provider`], but an explicit endpoint and API key (from settings and the credential store) take
/// precedence over the environment and the OpenCode config, which still fill in whatever is `None`.
pub fn provider_with(
    spec: &ModelSpec,
    endpoint_override: Option<String>,
    key_override: Option<SecretString>,
) -> Result<Arc<dyn Provider>, String> {
    provider_with_auth(spec, endpoint_override, key_override, ProviderAuth::Key)
}

/// Like [`provider_with`], with an explicit authentication policy.
pub fn provider_with_auth(
    spec: &ModelSpec,
    endpoint_override: Option<String>,
    key_override: Option<SecretString>,
    auth: ProviderAuth,
) -> Result<Arc<dyn Provider>, String> {
    provider_with_retry(spec, endpoint_override, key_override, auth, None)
}

/// Like [`provider_with_auth`], with the retry policy source: called once per new request, so a policy that
/// changes between requests (see `RuntimeSettings::set_retry_policy`) applies to the next one. `None` uses
/// [`RetryPolicy::default`].
pub fn provider_with_retry(
    spec: &ModelSpec,
    endpoint_override: Option<String>,
    key_override: Option<SecretString>,
    auth: ProviderAuth,
    retry: Option<RetryResolver>,
) -> Result<Arc<dyn Provider>, String> {
    let retry = retry.unwrap_or_else(|| Arc::new(RetryPolicy::default));
    if auth == ProviderAuth::None {
        if matches!(spec.provider.as_str(), "anthropic" | "openai") {
            return Err(format!("provider `{}` requires keyed authentication", spec.provider));
        }
        let endpoint = endpoint_override
            .or_else(|| env::var("MC_BASE_URL").ok())
            .or_else(|| env::var("OPENAI_BASE_URL").ok())
            .or_else(|| opencode_endpoint(&spec.provider));
        let url = endpoint.ok_or_else(|| format!("provider `{}` needs MC_BASE_URL", spec.provider))?;
        let p = OpenAiCompatibleProvider::new(chat_endpoint(&url), None).with_retry_policy_resolver(move || retry());
        return Ok(Arc::new(p));
    }
    let opencode = opencode_provider(&spec.provider);
    let endpoint_env = match spec.provider.as_str() {
        "anthropic" => "MC_ANTHROPIC_BASE_URL",
        "openai" => "MC_OPENAI_BASE_URL",
        _ => "MC_BASE_URL",
    };
    let has_configured_endpoint = endpoint_override.is_some();
    let endpoint = endpoint_override
        .or_else(|| env::var(endpoint_env).ok())
        .or_else(|| opencode.as_ref().and_then(|p| p.0.clone()));
    let mut vault_error = None;
    let key = key_override
        .map(|key| key.expose().to_owned())
        .or_else(|| match vault_key(&spec.provider) {
            Ok(key) => key.map(|key| key.expose().to_owned()),
            Err(error) => {
                vault_error = Some(error);
                None
            }
        })
        .or_else(|| {
            (!has_configured_endpoint)
                .then(|| env::var("MC_API_KEY").ok())
                .flatten()
        })
        .or_else(|| provider_specific_key(&spec.provider))
        .or_else(|| opencode.and_then(|p| p.1));
    let missing = || {
        let vault = vault_error.as_deref().map(|e| format!("; {e}")).unwrap_or_default();
        format!(
            "provider `{}` needs an API key (set MC_API_KEY or the provider-specific key variable){vault}",
            spec.provider
        )
    };
    match spec.provider.as_str() {
        "anthropic" => {
            let key = key.ok_or_else(missing)?;
            let p = match endpoint {
                Some(u) => AnthropicProvider::with_endpoint(key, u),
                None => AnthropicProvider::new(key),
            }
            .with_retry_policy_resolver(move || retry());
            Ok(Arc::new(p) as Arc<dyn Provider>)
        }
        "openai" => {
            let key = key.ok_or_else(missing)?;
            let p = match endpoint {
                Some(u) => OpenAiResponsesProvider::with_endpoint(key, u),
                None => OpenAiResponsesProvider::new(key),
            }
            .with_retry_policy_resolver(move || retry());
            Ok(Arc::new(p) as Arc<dyn Provider>)
        }
        _ => {
            let url = endpoint
                .or_else(|| {
                    (!has_configured_endpoint)
                        .then(|| env::var("OPENAI_BASE_URL").ok())
                        .flatten()
                })
                .ok_or_else(|| format!("provider `{}` needs MC_BASE_URL", spec.provider))?;
            Ok(Arc::new(
                OpenAiCompatibleProvider::new(chat_endpoint(&url), key).with_retry_policy_resolver(move || retry()),
            ))
        }
    }
}

fn provider_specific_key(provider: &str) -> Option<String> {
    let variable = match provider {
        "anthropic" => "ANTHROPIC_API_KEY".to_owned(),
        "openai" => "OPENAI_API_KEY".to_owned(),
        "tnt-flo" => "TNT_FLO_API_KEY".to_owned(),
        other => format!(
            "MC_API_KEY_{}",
            other
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() {
                    c.to_ascii_uppercase()
                } else {
                    '_'
                })
                .collect::<String>()
        ),
    };
    env::var(variable).ok()
}

/// The unlocked vault's key for `provider`, when a vault is in use ([`crate::vault`]).
#[cfg(feature = "vault")]
fn vault_key(provider: &str) -> Result<Option<SecretString>, String> {
    crate::vault::vault_key(provider)
}

#[cfg(not(feature = "vault"))]
fn vault_key(_provider: &str) -> Result<Option<SecretString>, String> {
    Ok(None)
}

pub(crate) fn chat_endpoint(url: &str) -> String {
    let base = url.trim_end_matches('/');
    if base.ends_with("/chat/completions") {
        base.to_owned()
    } else {
        format!("{base}/chat/completions")
    }
}

pub(crate) fn models_endpoint(url: &str) -> String {
    let base = url.trim_end_matches('/');
    if base.ends_with("/models") {
        base.to_owned()
    } else {
        format!("{base}/models")
    }
}

/// Reads provider options from the OpenCode config used by the project's tnt-flo benchmarks.
/// Secret values stay in memory and are never formatted into errors or logs.
fn opencode_provider(name: &str) -> Option<(Option<String>, Option<String>)> {
    let value = opencode_document()?;
    let options = value.get("provider")?.get(name)?.get("options")?;
    Some((
        options.get("baseURL").and_then(Value::as_str).map(str::to_owned),
        options.get("apiKey").and_then(Value::as_str).map(str::to_owned),
    ))
}

fn opencode_endpoint(name: &str) -> Option<String> {
    opencode_document()?
        .get("provider")?
        .get(name)?
        .get("options")?
        .get("baseURL")?
        .as_str()
        .map(str::to_owned)
}

fn opencode_document() -> Option<Value> {
    let home = env::var_os("USERPROFILE").or_else(|| env::var_os("HOME"))?;
    let path = PathBuf::from(home)
        .join(".config")
        .join("opencode")
        .join("opencode.json");
    let text = std::fs::read_to_string(path).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    Some(value)
}

#[cfg(test)]
mod tests {
    use super::{chat_endpoint, models_endpoint, provider_with_auth, registry_provider_factory};
    use futures_util::StreamExt;
    use mc_llm::{Provider, Request};
    use mc_tokens::{ModelSpec, ProviderAuth, ProviderEntry};
    use std::{sync::OnceLock, time::Duration};
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    struct EnvRestore(Vec<(&'static str, Option<std::ffi::OsString>)>);

    impl EnvRestore {
        #[allow(unsafe_code)]
        fn set(names: &[(&'static str, &'static str)]) -> Self {
            let old = names.iter().map(|(name, _)| (*name, std::env::var_os(name))).collect();
            for (name, value) in names {
                unsafe {
                    std::env::set_var(name, value);
                }
            }
            Self(old)
        }
    }

    impl Drop for EnvRestore {
        #[allow(unsafe_code)]
        fn drop(&mut self) {
            for (name, value) in self.0.drain(..) {
                if let Some(value) = value {
                    unsafe {
                        std::env::set_var(name, value);
                    }
                } else {
                    unsafe {
                        std::env::remove_var(name);
                    }
                }
            }
        }
    }

    fn spec(provider: &str) -> ModelSpec {
        ModelSpec {
            provider: provider.into(),
            context: None,
            max_output: None,
            price: None,
            tokenizer: "o200k_base".into(),
            edit_format: None,
            prompt_variant: None,
            freeform_tools: None,
            eager_input_streaming: None,
            effort: None,
            read_window: None,
            summary_min_lines: None,
            quirks: Vec::new(),
        }
    }

    async fn serve_once() -> (String, tokio::sync::oneshot::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let (send, receive) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            let mut chunk = [0; 1024];
            loop {
                let count = socket.read(&mut chunk).await.unwrap();
                if count == 0 {
                    break;
                }
                request.extend_from_slice(&chunk[..count]);
                if request.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            let _ = send.send(String::from_utf8_lossy(&request).into_owned());
            let body = "data: [DONE]\n\n";
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(response.as_bytes()).await;
        });
        (origin, receive)
    }

    async fn send_one(provider: std::sync::Arc<dyn Provider>) {
        let request = Request {
            model: "m".into(),
            system: Vec::new(),
            tools: Vec::new(),
            messages: Vec::new(),
            cache_breakpoints: Vec::new(),
            effort: None,
            max_tokens: 8,
            prompt_cache_key: None,
            previous_response_id: None,
        };
        let mut events = provider.stream(request);
        while let Some(event) = events.next().await {
            event.unwrap();
        }
    }

    #[test]
    fn chat_endpoint_appends_path_only_to_v1_bases() {
        assert_eq!(chat_endpoint("http://h/v1/"), "http://h/v1/chat/completions");
        assert_eq!(
            chat_endpoint("http://h/api/gateway"),
            "http://h/api/gateway/chat/completions"
        );
        assert_eq!(
            chat_endpoint("http://h/v1/chat/completions"),
            "http://h/v1/chat/completions"
        );
    }

    #[test]
    fn models_endpoint_appends_to_gateway_and_preserves_full_endpoint() {
        assert_eq!(models_endpoint("http://h/api/gateway/"), "http://h/api/gateway/models");
        assert_eq!(models_endpoint("http://h/v1"), "http://h/v1/models");
        assert_eq!(models_endpoint("http://h/v1/models"), "http://h/v1/models");
    }

    #[tokio::test]
    async fn keyless_auth_never_sends_environment_keys() {
        static ENV_LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
        let _guard = ENV_LOCK.get_or_init(|| tokio::sync::Mutex::new(())).lock().await;
        let _restore = EnvRestore::set(&[("MC_API_KEY", "shared-secret"), ("TNT_FLO_API_KEY", "legacy-secret")]);
        let (origin, captured) = serve_once().await;
        let provider = provider_with_auth(
            &spec("kilo"),
            Some(format!("{origin}/api/gateway")),
            None,
            ProviderAuth::None,
        )
        .unwrap();
        send_one(provider).await;
        let request = tokio::time::timeout(Duration::from_secs(2), captured)
            .await
            .unwrap()
            .unwrap();
        assert!(request.to_ascii_lowercase().contains("/api/gateway/chat/completions"));
        assert!(!request.to_ascii_lowercase().contains("authorization:"));
    }

    #[tokio::test]
    async fn each_provider_uses_its_own_endpoint_and_key() {
        let (origin_a, request_a) = serve_once().await;
        let (origin_b, request_b) = serve_once().await;
        let entries = std::collections::BTreeMap::from([
            (
                "a".into(),
                ProviderEntry {
                    base_url: Some(format!("{origin_a}/v1")),
                    api_key: Some("key-a".into()),
                    ..Default::default()
                },
            ),
            (
                "b".into(),
                ProviderEntry {
                    base_url: Some(format!("{origin_b}/api/gateway")),
                    api_key: Some("key-b".into()),
                    ..Default::default()
                },
            ),
        ]);
        let factory = registry_provider_factory(entries);
        let provider_a = factory(&spec("a")).unwrap();
        let provider_b = factory(&spec("b")).unwrap();
        send_one(provider_a).await;
        send_one(provider_b).await;
        let a = tokio::time::timeout(Duration::from_secs(2), request_a)
            .await
            .unwrap()
            .unwrap();
        let b = tokio::time::timeout(Duration::from_secs(2), request_b)
            .await
            .unwrap()
            .unwrap();
        assert!(a.to_ascii_lowercase().contains("/v1/chat/completions"));
        assert!(a.contains("Bearer key-a"));
        assert!(!a.contains("key-b"));
        assert!(b.to_ascii_lowercase().contains("/api/gateway/chat/completions"));
        assert!(b.contains("Bearer key-b"));
        assert!(!b.contains("key-a"));
    }
}
