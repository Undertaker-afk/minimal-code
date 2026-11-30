//! Provider selection: endpoint and credentials from settings, the opt-in vault, environment variables or the
//! OpenCode config.

use std::{collections::BTreeMap, env, path::PathBuf, sync::Arc};

use mc_llm::{AnthropicProvider, OpenAiCompatibleProvider, OpenAiResponsesProvider, Provider};
use mc_settings::SecretString;
use mc_tokens::{ModelSpec, ProviderEntry};
use serde_json::Value;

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
        provider_with(spec, endpoint, key)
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
    let opencode = opencode_provider(&spec.provider);
    let endpoint_env = match spec.provider.as_str() {
        "anthropic" => "MC_ANTHROPIC_BASE_URL",
        "openai" => "MC_OPENAI_BASE_URL",
        _ => "MC_BASE_URL",
    };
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
        .or_else(|| env::var("MC_API_KEY").ok())
        .or_else(|| match spec.provider.as_str() {
            "anthropic" => env::var("ANTHROPIC_API_KEY").ok(),
            "openai" => env::var("OPENAI_API_KEY").ok(),
            _ => env::var("TNT_FLO_API_KEY").ok(),
        })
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
            };
            Ok(Arc::new(p) as Arc<dyn Provider>)
        }
        "openai" => {
            let key = key.ok_or_else(missing)?;
            let p = match endpoint {
                Some(u) => OpenAiResponsesProvider::with_endpoint(key, u),
                None => OpenAiResponsesProvider::new(key),
            };
            Ok(Arc::new(p) as Arc<dyn Provider>)
        }
        _ => {
            let url = endpoint
                .or_else(|| env::var("OPENAI_BASE_URL").ok())
                .ok_or_else(|| format!("provider `{}` needs MC_BASE_URL", spec.provider))?;
            Ok(Arc::new(OpenAiCompatibleProvider::new(chat_endpoint(&url), key)))
        }
    }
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
    if base.ends_with("/v1") {
        format!("{base}/chat/completions")
    } else {
        url.to_owned()
    }
}

/// Reads provider options from the OpenCode config used by the project's tnt-flo benchmarks.
/// Secret values stay in memory and are never formatted into errors or logs.
fn opencode_provider(name: &str) -> Option<(Option<String>, Option<String>)> {
    let home = env::var_os("USERPROFILE").or_else(|| env::var_os("HOME"))?;
    let path = PathBuf::from(home)
        .join(".config")
        .join("opencode")
        .join("opencode.json");
    let text = std::fs::read_to_string(path).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    let options = value.get("provider")?.get(name)?.get("options")?;
    Some((
        options.get("baseURL").and_then(Value::as_str).map(str::to_owned),
        options.get("apiKey").and_then(Value::as_str).map(str::to_owned),
    ))
}

#[cfg(test)]
mod tests {
    use super::chat_endpoint;

    #[test]
    fn chat_endpoint_appends_path_only_to_v1_bases() {
        assert_eq!(chat_endpoint("http://h/v1/"), "http://h/v1/chat/completions");
        assert_eq!(chat_endpoint("http://h/custom"), "http://h/custom");
    }
}
