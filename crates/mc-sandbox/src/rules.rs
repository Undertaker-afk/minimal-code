//! The live allow and deny lists of the network policy (PLAN.md §19.3).
//!
//! A rule is a host name (`crates.io`) or a wildcard (`*.github.com`: any subdomain, **not** the apex). Names compare
//! case-insensitively and ignore a trailing dot. The ports of a request are not part of a rule: `crates.io` covers
//! every port.

use std::fmt;
use std::sync::{Arc, RwLock};

use crate::addr::normalize_host;

/// Hosts a sandboxed command may reach without asking. Small on purpose: package registries and the code host a
/// build needs. Everything else is a question for the user. Documented in `docs/sandbox.md`.
pub const DEFAULT_ALLOW: &[&str] = &[
    "crates.io",
    "static.crates.io",
    "index.crates.io",
    "registry.npmjs.org",
    "pypi.org",
    "files.pythonhosted.org",
    "github.com",
    "*.github.com",
    "objects.githubusercontent.com",
    "codeload.github.com",
];

/// A copy of both lists, as handed to the persistence hook.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RuleSnapshot {
    /// User allow rules (the built-in defaults are not included).
    pub allow: Vec<String>,
    /// User deny rules.
    pub deny: Vec<String>,
}

type PersistFn = dyn Fn(&RuleSnapshot) + Send + Sync;

/// Shared, mutable allow and deny lists. Cloning shares the same lists.
#[derive(Clone)]
pub struct NetworkRules {
    state: Arc<RwLock<RuleSnapshot>>,
    persist: Option<Arc<PersistFn>>,
}

impl fmt::Debug for NetworkRules {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NetworkRules")
            .field("rules", &*self.read())
            .field("persisted", &self.persist.is_some())
            .finish()
    }
}

impl Default for NetworkRules {
    fn default() -> Self {
        Self::new(Vec::new(), Vec::new())
    }
}

impl NetworkRules {
    /// Lists from settings. Entries that are not valid rules are dropped.
    pub fn new(allow: Vec<String>, deny: Vec<String>) -> Self {
        Self {
            state: Arc::new(RwLock::new(RuleSnapshot {
                allow: normalize_all(allow),
                deny: normalize_all(deny),
            })),
            persist: None,
        }
    }

    /// Call `persist` with the new lists after every "always" answer, so it can write the settings.
    #[must_use]
    pub fn with_persist(mut self, persist: impl Fn(&RuleSnapshot) + Send + Sync + 'static) -> Self {
        self.persist = Some(Arc::new(persist));
        self
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, RuleSnapshot> {
        self.state.read().unwrap_or_else(|e| e.into_inner())
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, RuleSnapshot> {
        self.state.write().unwrap_or_else(|e| e.into_inner())
    }

    /// The current user lists.
    pub fn snapshot(&self) -> RuleSnapshot {
        self.read().clone()
    }

    /// Replace both lists (settings changed on disk). Does not call the persistence hook.
    pub fn replace(&self, allow: Vec<String>, deny: Vec<String>) {
        *self.write() = RuleSnapshot {
            allow: normalize_all(allow),
            deny: normalize_all(deny),
        };
    }

    /// A user deny rule matches `host`. Deny wins over every allow.
    pub fn is_denied(&self, host: &str) -> bool {
        let host = normalize_host(host);
        self.read().deny.iter().any(|rule| rule_matches(rule, &host))
    }

    /// The built-in defaults or a user allow rule match `host`.
    pub fn is_allowed(&self, host: &str) -> bool {
        let host = normalize_host(host);
        DEFAULT_ALLOW.iter().any(|rule| rule_matches(rule, &host))
            || self.read().allow.iter().any(|rule| rule_matches(rule, &host))
    }

    /// Add an exact host to the allow list ("always allow") and persist. `false` when it was already listed or is
    /// not a valid rule.
    pub fn add_allow(&self, host: &str) -> bool {
        self.add(host, true)
    }

    /// Add an exact host to the deny list ("always deny") and persist.
    pub fn add_deny(&self, host: &str) -> bool {
        self.add(host, false)
    }

    fn add(&self, host: &str, allow: bool) -> bool {
        let Some(rule) = normalize_rule(host) else {
            return false;
        };
        let snapshot = {
            let mut state = self.write();
            let list = if allow { &mut state.allow } else { &mut state.deny };
            if list.contains(&rule) {
                return false;
            }
            list.push(rule);
            state.clone()
        };
        if let Some(persist) = &self.persist {
            persist(&snapshot);
        }
        true
    }
}

/// `*.suffix` matches any subdomain of `suffix` but not `suffix` itself; anything else must be equal.
/// `rule` and `host` are already normalized.
pub fn rule_matches(rule: &str, host: &str) -> bool {
    match rule.strip_prefix("*.") {
        Some(suffix) => {
            host.len() > suffix.len() + 1 && host.ends_with(suffix) && host[..host.len() - suffix.len()].ends_with('.')
        }
        None => rule == host,
    }
}

/// A valid, normalized rule, or `None`.
pub fn normalize_rule(rule: &str) -> Option<String> {
    let rule = normalize_host(rule);
    let host = rule.strip_prefix("*.").unwrap_or(&rule);
    let bad = host.is_empty()
        || host.starts_with('.')
        || host.contains("..")
        || host.contains(|c: char| c.is_whitespace() || matches!(c, '/' | '\\' | '*' | '@' | '?' | '#'));
    (!bad).then_some(rule)
}

fn normalize_all(rules: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for rule in rules {
        if let Some(rule) = normalize_rule(&rule)
            && !out.contains(&rule)
        {
            out.push(rule);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn exact_rules_ignore_case_and_trailing_dots() {
        let rules = NetworkRules::new(vec!["Example.COM".into()], vec![]);
        assert!(rules.is_allowed("example.com"));
        assert!(rules.is_allowed("EXAMPLE.com."));
        assert!(!rules.is_allowed("sub.example.com"));
        assert!(!rules.is_allowed("example.com.evil.net"));
        assert!(!rules.is_allowed("notexample.com"));
    }

    #[test]
    fn wildcards_match_subdomains_but_not_the_apex_or_lookalikes() {
        let rules = NetworkRules::new(vec!["*.example.com".into()], vec![]);
        assert!(rules.is_allowed("a.example.com"));
        assert!(rules.is_allowed("a.b.example.com"));
        assert!(!rules.is_allowed("example.com"));
        assert!(!rules.is_allowed("badexample.com"));
        assert!(!rules.is_allowed("example.com.evil.net"));
        assert!(!rules.is_allowed(".example.com"));
    }

    #[test]
    fn defaults_are_allowed_without_user_rules() {
        let rules = NetworkRules::default();
        for host in [
            "crates.io",
            "static.crates.io",
            "index.crates.io",
            "registry.npmjs.org",
            "pypi.org",
        ] {
            assert!(rules.is_allowed(host), "{host}");
        }
        assert!(rules.is_allowed("github.com"));
        assert!(rules.is_allowed("api.github.com"));
        assert!(rules.is_allowed("objects.githubusercontent.com"));
        assert!(!rules.is_allowed("evil.com"));
        assert!(!rules.is_allowed("githubusercontent.com"));
    }

    #[test]
    fn invalid_entries_are_dropped_and_duplicates_collapse() {
        let rules = NetworkRules::new(
            vec![
                "ok.com".into(),
                "OK.com".into(),
                "https://bad.com".into(),
                "a b".into(),
                "".into(),
            ],
            vec![],
        );
        assert_eq!(rules.snapshot().allow, ["ok.com"]);
    }

    #[test]
    fn always_answers_persist_once_and_through_the_hook() {
        let seen: Arc<Mutex<Vec<RuleSnapshot>>> = Arc::default();
        let sink = Arc::clone(&seen);
        let rules = NetworkRules::default().with_persist(move |snapshot| sink.lock().unwrap().push(snapshot.clone()));
        assert!(rules.add_allow("Files.Example.com"));
        assert!(!rules.add_allow("files.example.com"), "already listed");
        assert!(rules.add_deny("tracker.test"));
        assert!(!rules.add_allow("not a host"));
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[1].allow, ["files.example.com"]);
        assert_eq!(seen[1].deny, ["tracker.test"]);
        assert!(rules.is_allowed("files.example.com"));
        assert!(rules.is_denied("tracker.test"));
    }

    #[test]
    fn replace_swaps_the_lists_without_persisting() {
        let calls = Arc::new(Mutex::new(0));
        let counter = Arc::clone(&calls);
        let rules = NetworkRules::default().with_persist(move |_| *counter.lock().unwrap() += 1);
        rules.replace(vec!["a.com".into()], vec!["b.com".into()]);
        assert!(rules.is_allowed("a.com") && rules.is_denied("b.com"));
        assert_eq!(*calls.lock().unwrap(), 0);
    }
}
