# Retry settings

How `minimal code` retries failed model requests, and how a frontend "Retries" tab reads and changes it.
**Current** — sources: [`RetryPolicy`](../crates/mc-settings/src/settings.rs),
[`send`/`connect`](../crates/mc-llm/src/lib.rs), [`RuntimeSettings`](../crates/mc-runtime/src/settings.rs),
[`RetryHandle`](../crates/mc-runtime/src/retry.rs).

## What is retried

The OpenAI-compatible, OpenAI Responses and Anthropic providers (also Anthropic `count_tokens`) retry a request that
failed *before any response body was read*:

* HTTP **408, 429 and 5xx**;
* timeouts, connection failures and other transport errors, when `retry_on_network_errors` is true.

Everything else (400, 401, 403, 404, ...) fails at once with the provider's error. A stream that breaks after the
response started is not retried. Local Ollama requests are not retried.

The wait before retry *n* (1, 2, ...) is `min(initial_backoff_ms × multiplier^(n-1), max_backoff_ms)`, plus a random
0 to 50% of that when `jitter` is on. When the server sent `Retry-After` (seconds or an HTTP date) and
`respect_retry_after` is on, the wait is the larger of the two. If `Retry-After` is more than `max_retry_after_ms`,
the client gives up immediately and returns the error response rather than hanging.

## Fields

All durations are **milliseconds**. The defaults reproduce the previous hard-coded behaviour.

| Field | Type | Default | Range / meaning |
|---|---|---|---|
| `max_retries` | integer | `3` | 0 to 100. Retries after the first request; `0` sends exactly one request. |
| `initial_backoff_ms` | integer | `200` | 0 to 86 400 000. Wait before the first retry. |
| `multiplier` | float | `2.0` | finite, ≥ 1. Growth per retry; `1` keeps the wait constant. |
| `max_backoff_ms` | integer | `6400` | `initial_backoff_ms` to 86 400 000. Cap on the computed wait (before jitter). |
| `jitter` | bool | `true` | Add up to 50% random extra wait. |
| `respect_retry_after` | bool | `true` | Use `Retry-After` as a minimum wait. |
| `max_retry_after_ms` | integer | `86400000` (24 h) | 0 to 86 400 000. Give up when `Retry-After` is longer. The default never gives up; `60000` is a sensible choice. |
| `retry_on_network_errors` | bool | `true` | Retry timeouts and connection errors. |

Invalid values are rejected with the field named (`multiplier must be finite and at least 1`,
`max_backoff_ms must be at least initial_backoff_ms`, ...). Nothing is written when validation fails. The largest
values are 24 hours because settings are TOML (signed 64-bit integers).

## Where it is configured

Layers, last one wins **per field**:

1. built-in defaults;
2. global `[retry]` in the user `config.toml` (`Settings::retry`);
3. `retry = { ... }` of the provider in the registry `models.toml` / `models.local.toml`
   (`ProviderEntry::retry`, a `RetryPolicyOverrides`);
4. `retry = { ... }` of the provider definition in `config.toml` (`ProviderDefinition::retry`).

```toml
# config.toml
[retry]
max_retries = 4
max_retry_after_ms = 60000

[providers.kilo]
base_url = "https://api.kilo.ai/api/gateway"
auth = "none"
retry = { max_retries = 6, jitter = false }   # only these two fields differ from [retry]
```

```toml
# models.toml
[providers."tnt-flo"]
base_url = "https://ai.tnt-flo.fyi/v1"
retry = { max_retries = 5, initial_backoff_ms = 500 }
```

Both tables reject unknown keys (`deny_unknown_fields`), like the rest of the settings. Files without a retry
table behave as before. The provider override is validated against the global policy, so `retry = { max_backoff_ms = 10 }`
with a global `initial_backoff_ms = 200` is an error.

## Runtime API (`mc-runtime`)

```rust
impl RuntimeSettings {
    fn retry_policy(&self) -> Result<RetryPolicy, RuntimeSettingsError>;
    fn set_retry_policy(&self, policy: RetryPolicy) -> Result<Settings, RuntimeSettingsError>;
    fn provider_retry_overrides(&self, provider_id: &str)
        -> Result<Option<RetryPolicyOverrides>, RuntimeSettingsError>;
    fn set_provider_retry_overrides(&self, provider_id: &str, overrides: Option<RetryPolicyOverrides>)
        -> Result<Settings, RuntimeSettingsError>;            // None clears
    fn effective_provider_retry_policy(&self, provider_id: &str)
        -> Result<RetryPolicy, RuntimeSettingsError>;         // global + this provider's override
}
```

`RetryPolicy::default()` is the "reset" value; `RetryPolicy::validate()` lets a form check input before saving.
Settings written through `save`/`update`/the setters are re-validated by the settings store.

**Live updates.** Providers made by `RuntimeSettings::host_config` (and so by `AgentHost`, model switches and
`Session`s) ask for the policy at the start of *every* request. A saved change therefore applies to the next request,
with no restart and no new provider. A request that is already retrying finishes with the policy it started with.
The shared state is per config file within the process, so it does not matter which `RuntimeSettings` value saved.
Hand edits of `config.toml` are picked up the next time `host_config` runs. Hosts built directly with
`HostConfig::from_settings` get a snapshot instead; `models.toml` retry values are fixed at registry load.

`mc_runtime::provider_with_retry(spec, endpoint, key, auth, Some(resolver))` builds a provider with your own
`RetryResolver` (`Arc<dyn Fn() -> RetryPolicy + Send + Sync>`); the providers in `mc-llm` take
`with_retry_policy(policy)` or `with_retry_policy_resolver(fn)`.

## Showing retries

Each scheduled retry is announced before the wait:

* `mc_llm::Event::Retrying(RetryNotice { attempt, max_retries, delay_ms, reason })`;
* `mc_agent::AgentEvent::Retrying { attempt, max_retries, delay_ms, reason }`, delivered as
  `SessionEvent::Agent { event, .. }`;
* `ChatView::retrying: Option<RetryNotice>` (set by `apply`, cleared by the next agent event or when the run ends).

`reason` is `HTTP 429`, `HTTP 503`, `timeout`, `connection error` or `network error` and never contains response
text. `attempt` counts from 1; the last retry has `attempt == max_retries`. The notice is not part of the
transcript. If every retry fails, the run ends with the provider's error as before.
