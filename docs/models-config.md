# Models and configuration

This page documents what configuration exists **today** and which fields actually affect a run. It contains
environment variable *names* only — never values or credentials. Provider code keeps secrets in memory and does
not format them into errors or logs ([provider.rs](../crates/mc-runtime/src/provider.rs)).

## `models.toml`

The repository ships [models.toml](../models.toml): a `[models."<id>"]` table per model. The parser is
[`ModelRegistry`](../crates/mc-tokens/src/model.rs); `ModelRegistry::load` reads a file and `from_toml_str` parses
and validates it. An empty id, an unknown tokenizer, or a non-finite/negative price is rejected.

| Field | Type | Status of the field |
|---|---|---|
| `provider` | string | **Current.** Selects the provider adapter and wire format. |
| `tokenizer` | string (`o200k_base`, `cl100k_base`, `claude`) | Parsed and validated; **not** passed into `AgentConfig` today, so ledger estimates use bytes/4. |
| `context` | u32 | Parsed; not consumed by the loop. |
| `max_output` | u32 | **Current.** Becomes `AgentConfig::max_tokens`. |
| `price` | table `{ input, output, cache_write, cache_read }` per million tokens | **Current.** Enables USD accounting and a USD budget. Optional. |
| `edit_format` | string | Parsed; the production tool always uses LinePatch (`apply` with `PatchInput::Text`). |
| `prompt_variant` | `full` / `compact` | **Current.** Selects the frozen system prompt text. |
| `freeform_tools`, `eager_input_streaming` | bool | Parsed; not consumed by the registry/agent path. |
| `effort` | string | **Current.** Passed to provider requests as reasoning/output effort. |
| `read_window`, `summary_min_lines` | u32 | Parsed; tools currently use their own constants (`READ_WINDOW` 300, `OUTLINE_MIN_LINES` 100). |
| `quirks` | list of strings | Parsed; no per-model quirk handling in the loop yet. |

The shipped catalog uses a single provider id with `edit_format = "linepatch"` and `prompt_variant = "compact"`
for every entry; a few entries set `context` and one sets `tokenizer`. Pricing is optional, so a USD cap on those
models would fail with `AgentError::PriceRequired`.

### `[providers]` and `models.local.toml`

A `[providers."<id>"]` table sets `base_url` and `api_key` for every model whose `provider` is `<id>`. Keys belong in
`models.local.toml` next to `models.toml`: it is git-ignored and `load_registry` overlays it (its models replace
same-id models; its provider fields fill or replace). The key is never serialized and `Debug` redacts it.

```toml
# models.local.toml
[providers."tnt-flo"]
api_key = "..."
```

A table value wins over the environment and the OpenCode config; anything the table leaves out falls back to them.

**Precedence with the desktop settings path** (`HostConfig::from_settings` / `from_catalog` / `host_config`), per
field (endpoint, key): the settings provider definition (key resolved through the credential store / OS keyring) >
the registry `[providers."<id>"]` entry of the host registry > `MC_*` and provider environment variables > OpenCode
config. A settings key reference that resolves to nothing falls through to the registry key. Errors never contain a
key.

**Import.** `RuntimeSettings::import_registry_providers(&registry) -> Result<ImportReport, RuntimeSettingsError>`
copies registry providers that settings do not define yet into user settings: `base_url` goes into `config.toml`,
the `api_key` goes into the credential store and `config.toml` only gets the `store:minimal-code/<id>` reference.
Providers settings already define are skipped, so the call is idempotent. `ImportReport { imported, skipped }` holds
provider ids only.

### Provider selection

[`provider(spec)`](../crates/mc-runtime/src/provider.rs) resolves endpoint and key, then chooses:

| `provider` value | Adapter | Endpoint default |
|---|---|---|
| `anthropic` | `AnthropicProvider` | Messages API |
| `openai` | `OpenAiResponsesProvider` | Responses API |
| anything else (e.g. `tnt-flo`) | `OpenAiCompatibleProvider` | requires `MC_BASE_URL` / `OPENAI_BASE_URL`; `/v1` bases get `/chat/completions` appended |

Resolution order (first hit wins) is deliberately simple:

- endpoint: `[providers]` `base_url`, then provider-specific `MC_ANTHROPIC_BASE_URL` / `MC_OPENAI_BASE_URL`, then generic `MC_BASE_URL`, then
  `baseURL` from the OpenCode config;
- key: `[providers]` `api_key`, then the encrypted [vault](vault.md) entry named after the provider (opt-in: only
  when a vault is unlocked, e.g. `MC_VAULT_PASSPHRASE` is set and the vault file exists), then generic `MC_API_KEY`, then provider-specific `ANTHROPIC_API_KEY` / `OPENAI_API_KEY` / `TNT_FLO_API_KEY`,
  then the OpenCode config entry.

The optional OpenCode config is read from `~/.config/opencode/opencode.json` (Windows: `USERPROFILE`; POSIX: `HOME`),
under `provider.<name>.options`. This exists to reuse the project's existing local benchmark setup; no value is
written to disk by the agent and no value is echoed in errors.

`ProviderFactory` is injectable in `HostConfig`, which is how tests use `ScriptedProvider` without a network and how
a UI can build providers off-thread.

## Request shapes and capabilities

[`mc-llm`](../crates/mc-llm/src/lib.rs) defines one internal `Request` and lowers it per backend:

- **Anthropic Messages** — sorted tools with `input_schema`, adaptive thinking, `output_config.effort`, ephemeral
  cache breakpoints by system/message index; tool results become user `tool_result` blocks.
- **OpenAI Responses** — grammar-bearing tools become `custom` tools, others become `function` tools; tool calls
  replay as `custom_tool_call`/`function_call` and results as matching `*_output` items; opaque reasoning content is
  included for replay and `previous_response_id` / `prompt_cache_key` are forwarded when present.
- **OpenAI-compatible** — standard chat `messages`/`tools` with `stream_options.include_usage`.

All three HTTP providers retry timeouts, 408, 429 and 5xx with configurable backoff and `Retry-After`
handling: [Retry settings](retry-settings.md).

`Caps` advertises `freeform_tools`, `eager_streaming`, `prompt_cache` and `threads`. Streaming decoders emit the same
`Event` enum on every backend and preserve tool-call position in assistant content.

## System prompt and project instructions

[`build_system_prompt`](../crates/mc-agent/src/prompt.rs) is deterministic: no time, no git state, no per-run
ordering. `PromptVariant::Compact` is the default for unknown values; `Full` is longer. `PromptParts` optionally
includes project instructions with an 8 KiB cap, truncated on a UTF-8 boundary. `AgentHost` takes the first
existing file from `AGENTS.md`, `CLAUDE.md` in the workspace root; `--bare` skips it. Tool definitions are canonical
and sorted, so the whole prefix stays byte-stable and cache-friendly.

## Tokenizers, prices and the ledger

- [`TokenizerKind`](../crates/mc-tokens/src/model.rs) validates registry strings; `TiktokenTokenizer` offers exact
  `cl100k_base`/`o200k_base`, `ClaudeEstimator` is calibrated from o200k counts with content-kind multipliers.
- `ModelPrice::cost_usd` prices one `Usage` breakdown. `cost(spec, usage)` returns `None` when a model has no price.
- `lifetime_cost` implements [PLAN.md §2.2](../PLAN.md#22-lifetime-cost-of-a-token):
  `input = n·p_in·(w + r·R)`, `output = n·p_in·(o + w + r·R)`.
- `Budget` caps USD / input+output tokens / requests; a warning fires once at 80 % by default. Caps are checked
  before each request by the runtime, not by the model.
- Ledger rows flow through `LedgerSink`; see [tools-and-agent.md](tools-and-agent.md#ledger). The CLI installs
  `NullLedger`, so live USD/usage figures in the terminal come from the agent's in-memory `BudgetState`, not from a
  persisted ledger.

## Planned — not current

- User settings file (`config.toml`) with model defaults, provider definitions, theme and keybindings, plus
  credential references resolved from an OS store — [PLAN.md §23.3](../PLAN.md#233-layout). Client adoption of the available `mc-settings` API is pending. The crate provides `SettingsStore::{new, load, save, update}`
  with revision-checked atomic saves, `CredentialRef` that cannot deserialize raw secrets, and
  `EffectiveSettings::resolve` precedence session > project > user. See the storage section of
  [architecture.md](architecture.md).
- Per-model tool routing, deferred/freeform tool loading and `edit_format` fallback selection —
  [§10.5](../PLAN.md#105-deferred-tools-across-providers), [§9.6](../PLAN.md#96-model-registry-modelstoml).
- Provider-specific criticality tiers, deadline-aware retries and fallbacks — [§28.3](../PLAN.md#283-retry-and-fallbacks).
- Persistent usage and replay in the CLI and GPUI — [TODO.md](../TODO.md#agent-providers-and-longer-sessions).
