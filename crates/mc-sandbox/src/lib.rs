//! OS sandbox for the `run` tool (PLAN.md §19.3). See `docs/sandbox.md`.
//!
//! Allow and deny are enforced by the OS sandbox and a policy proxy, not by checks in the agent: in sandboxed mode a
//! command physically cannot reach the network except through a proxy whose policy lives here, and cannot write
//! outside the workspace and its build caches.
//!
//! * [`NetworkPolicyEngine`]: blocked addresses, deny list, allow lists, per-run memory, then a question to the
//!   user through a [`NetworkAsker`] with a timeout. Knows nothing about the UI or the runtime.
//! * [`NetworkRules`]: the live allow and deny lists, persisted through a hook.
//! * [`SandboxBackend`] / [`SandboxChild`]: the seam callers use. [`HeelBackend`] implements it; a second backend
//!   (crabpot, later) plugs in behind the same traits.
//! * [`Guarantee`]: `jailed` or `rules_only`, the honest status.
//! * [`grants`]: what a sandbox may read, run and write besides the workspace.

pub mod addr;
mod backend;
pub mod grants;
#[cfg(feature = "heel")]
mod heel_backend;
mod msvc;
mod policy;
mod rules;
mod status;

pub use backend::{LaunchRequest, SandboxBackend, SandboxChild, SandboxError, Unavailable};
pub use grants::{GrantAccess, GrantInputs, PathGrant, apply_sandbox_env, passthrough_env};
#[cfg(feature = "heel")]
pub use heel_backend::{HeelBackend, HeelConfig};
pub use policy::{
    ActiveGuard, DEFAULT_ASK_TIMEOUT, Decision, LaunchContext, NetworkAnswer, NetworkAsk, NetworkAsker,
    NetworkPolicyEngine, PolicyOptions, Reason,
};
pub use rules::{DEFAULT_ALLOW, NetworkRules, RuleSnapshot, normalize_rule, rule_matches};
pub use status::Guarantee;
