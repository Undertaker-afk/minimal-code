//! The network policy of a sandboxed command (PLAN.md §19.3).
//!
//! Order of the checks, first match wins:
//!
//! 1. **Blocked addresses**: private, loopback, link-local and metadata destinations, as literals and as the result
//!    of resolving the name. Always, even when allowlisted.
//! 2. **User deny list**.
//! 3. **Allow lists**: the built-in defaults ([`crate::DEFAULT_ALLOW`]) and the user's allow list.
//! 4. **This run's earlier answers** for the host, so it is asked about at most once per run.
//! 5. **Ask the user** through a [`NetworkAsker`]. No asker, no answer or the timeout (default 120 s) means deny.
//!
//! The engine knows nothing about the UI or the runtime: whoever owns the approval flow implements
//! [`NetworkAsker`]. The heel backend calls [`NetworkPolicyEngine::decide`] for every proxied connection.

use std::collections::HashMap;
use std::fmt;
use std::net::{IpAddr, ToSocketAddrs};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use async_trait::async_trait;

use crate::addr::{blocked_host, blocked_ip, is_ip_literal, normalize_host};
use crate::rules::NetworkRules;

/// How long an unanswered question about an unknown host waits before the connection is denied.
pub const DEFAULT_ASK_TIMEOUT: Duration = Duration::from_secs(120);

/// How long resolving a name for the blocked-address check may take. A slower resolver is treated as "unknown".
const RESOLVE_TIMEOUT: Duration = Duration::from_secs(5);

/// The user's answer about one unknown host.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NetworkAnswer {
    /// Let this run's commands reach the host; ask again in a later run.
    AllowOnce,
    /// Let them reach it now and add the host to the persisted allow list.
    AllowAlways,
    /// Refuse it for this run; ask again in a later run.
    DenyOnce,
    /// Refuse it now and add the host to the persisted deny list.
    DenyAlways,
}

impl NetworkAnswer {
    /// Whether the answer lets the connection through.
    pub fn allows(self) -> bool {
        matches!(self, Self::AllowOnce | Self::AllowAlways)
    }
}

/// The question put to the user: a sandboxed command wants to reach an unlisted host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetworkAsk {
    /// Normalized host name (or IP literal) the command connected to. HTTPS gives the host, never a URL.
    pub host: String,
    /// Destination port.
    pub port: u16,
    /// The command that was running, verbatim. The most recently started one when several are live.
    pub command: String,
    /// Tool-call id of that command, so a UI can attach the question to its row.
    pub call_id: Option<String>,
    /// The run the command belongs to, as the caller supplied it when launching (`None` when it supplied none).
    pub scope: Option<u64>,
}

/// Asks the user. Implemented by the host that owns the approval flow.
///
/// The engine drops the returned future when its timeout fires, so an implementation must withdraw its pending
/// question when dropped.
#[async_trait]
pub trait NetworkAsker: Send + Sync {
    /// The user's answer, or `None` when nobody can answer (session closed, run cancelled): the connection is
    /// then denied.
    async fn ask(&self, ask: NetworkAsk) -> Option<NetworkAnswer>;
}

/// Why a connection was allowed or denied. Logged; not shown to the sandboxed process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reason {
    /// A blocked destination (the text says what kind).
    Blocked(&'static str),
    /// The name resolves to a blocked destination.
    ResolvesToBlocked(&'static str),
    /// Matched the user deny list.
    Denied,
    /// Matched the built-in defaults or the user allow list.
    Allowed,
    /// Answered earlier in this run.
    Remembered,
    /// The user answered now.
    Answered(NetworkAnswer),
    /// Nobody could be asked (no asker, or it had no answer).
    Unanswerable,
    /// The user did not answer in time.
    TimedOut,
}

impl fmt::Display for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Blocked(why) => write!(f, "blocked destination ({why})"),
            Self::ResolvesToBlocked(why) => write!(f, "resolves to a blocked destination ({why})"),
            Self::Denied => f.write_str("on the deny list"),
            Self::Allowed => f.write_str("on the allow list"),
            Self::Remembered => f.write_str("answered earlier in this run"),
            Self::Answered(answer) => write!(f, "user answered {answer:?}"),
            Self::Unanswerable => f.write_str("no one to ask"),
            Self::TimedOut => f.write_str("no answer in time"),
        }
    }
}

/// The verdict for one connection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decision {
    /// Whether the connection may proceed.
    pub allow: bool,
    /// Why.
    pub reason: Reason,
}

impl Decision {
    fn allow(reason: Reason) -> Self {
        Self { allow: true, reason }
    }

    fn deny(reason: Reason) -> Self {
        Self { allow: false, reason }
    }
}

/// What a launch tells the engine about the command it starts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LaunchContext {
    /// The command line as the user approved it.
    pub command: String,
    /// Tool-call id of the `run` call.
    pub call_id: Option<String>,
    /// The caller's run identifier. Answers are remembered per `(scope, host)`.
    pub scope: Option<u64>,
}

type ResolveFn = dyn Fn(&str, u16) -> Vec<IpAddr> + Send + Sync;

/// Engine options.
#[derive(Clone)]
pub struct PolicyOptions {
    /// How long to wait for the user's answer. Default [`DEFAULT_ASK_TIMEOUT`].
    pub ask_timeout: Duration,
    /// Resolve names and refuse those that point at blocked addresses. Default true.
    pub resolve: bool,
    /// Replaces the system resolver (tests).
    pub resolver: Option<Arc<ResolveFn>>,
}

impl Default for PolicyOptions {
    fn default() -> Self {
        Self {
            ask_timeout: DEFAULT_ASK_TIMEOUT,
            resolve: true,
            resolver: None,
        }
    }
}

struct Active {
    id: u64,
    context: LaunchContext,
}

#[derive(Default)]
struct Book {
    next: u64,
    active: Vec<Active>,
    memory: HashMap<(Option<u64>, String), bool>,
}

/// Decides every connection of a sandboxed command. One engine serves a whole session; clones of the `Arc` share
/// the rules, the memory and the asker.
pub struct NetworkPolicyEngine {
    rules: NetworkRules,
    asker: RwLock<Option<Arc<dyn NetworkAsker>>>,
    options: RwLock<PolicyOptions>,
    book: Mutex<Book>,
    /// One question at a time: concurrent connections to the same new host wait here and then hit the memory.
    gate: async_lock::Mutex<()>,
}

impl fmt::Debug for NetworkPolicyEngine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NetworkPolicyEngine")
            .field("rules", &self.rules)
            .finish_non_exhaustive()
    }
}

impl NetworkPolicyEngine {
    /// An engine over `rules` that asks through `asker` (when set) about unknown hosts.
    pub fn new(rules: NetworkRules, asker: Option<Arc<dyn NetworkAsker>>, options: PolicyOptions) -> Arc<Self> {
        Arc::new(Self {
            rules,
            asker: RwLock::new(asker),
            options: RwLock::new(options),
            book: Mutex::new(Book::default()),
            gate: async_lock::Mutex::new(()),
        })
    }

    /// The live rules (shared with the settings layer).
    pub fn rules(&self) -> &NetworkRules {
        &self.rules
    }

    /// Replace the asker. `None` makes every unknown host a denial.
    pub fn set_asker(&self, asker: Option<Arc<dyn NetworkAsker>>) {
        *self.asker.write().unwrap_or_else(|e| e.into_inner()) = asker;
    }

    /// Change how long a question waits.
    pub fn set_ask_timeout(&self, timeout: Duration) {
        self.options.write().unwrap_or_else(|e| e.into_inner()).ask_timeout = timeout;
    }

    /// Forget this run's answers (a new run starts with a clean slate).
    pub fn forget_scope(&self, scope: Option<u64>) {
        self.book().memory.retain(|(s, _), _| *s != scope);
    }

    fn book(&self) -> std::sync::MutexGuard<'_, Book> {
        self.book.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Register a running command. Connections are attributed to the most recently registered live command;
    /// dropping the guard unregisters it.
    pub fn track(self: &Arc<Self>, context: LaunchContext) -> ActiveGuard {
        let mut book = self.book();
        book.next += 1;
        let id = book.next;
        book.active.push(Active { id, context });
        ActiveGuard {
            engine: Arc::clone(self),
            id,
        }
    }

    fn current(&self) -> LaunchContext {
        self.book().active.last().map(|a| a.context.clone()).unwrap_or_default()
    }

    /// The verdict for a connection to `host:port`.
    pub async fn decide(&self, host: &str, port: u16) -> Decision {
        let host = normalize_host(host);
        if let Some(why) = blocked_host(&host) {
            return Decision::deny(Reason::Blocked(why));
        }
        if self.rules.is_denied(&host) {
            return Decision::deny(Reason::Denied);
        }
        if let Some(why) = self.resolved_to_blocked(&host, port).await {
            return Decision::deny(Reason::ResolvesToBlocked(why));
        }
        if self.rules.is_allowed(&host) {
            return Decision::allow(Reason::Allowed);
        }
        let context = self.current();
        let key = (context.scope, host.clone());
        if let Some(allow) = self.book().memory.get(&key).copied() {
            return Decision {
                allow,
                reason: Reason::Remembered,
            };
        }
        let asker = self.asker.read().unwrap_or_else(|e| e.into_inner()).clone();
        let Some(asker) = asker else {
            return Decision::deny(Reason::Unanswerable);
        };

        let _turn = self.gate.lock().await;
        // Another connection to this host may have been answered while this one waited.
        if let Some(allow) = self.book().memory.get(&key).copied() {
            return Decision {
                allow,
                reason: Reason::Remembered,
            };
        }
        if self.rules.is_denied(&host) {
            return Decision::deny(Reason::Denied);
        }
        if self.rules.is_allowed(&host) {
            return Decision::allow(Reason::Allowed);
        }
        let ask = NetworkAsk {
            host: host.clone(),
            port,
            command: context.command,
            call_id: context.call_id,
            scope: context.scope,
        };
        let timeout = self.options.read().unwrap_or_else(|e| e.into_inner()).ask_timeout;
        let answer = futures_lite::future::or(async { Some(asker.ask(ask).await) }, async {
            async_io::Timer::after(timeout).await;
            None
        })
        .await;
        let decision = match answer {
            Some(Some(answer)) => {
                match answer {
                    NetworkAnswer::AllowAlways => {
                        self.rules.add_allow(&host);
                    }
                    NetworkAnswer::DenyAlways => {
                        self.rules.add_deny(&host);
                    }
                    NetworkAnswer::AllowOnce | NetworkAnswer::DenyOnce => {}
                }
                Decision {
                    allow: answer.allows(),
                    reason: Reason::Answered(answer),
                }
            }
            Some(None) => Decision::deny(Reason::Unanswerable),
            None => Decision::deny(Reason::TimedOut),
        };
        // Remember every outcome, a timeout included, so a retrying tool does not raise a prompt per attempt.
        self.book().memory.insert(key, decision.allow);
        decision
    }

    async fn resolved_to_blocked(&self, host: &str, port: u16) -> Option<&'static str> {
        let (enabled, resolver) = {
            let options = self.options.read().unwrap_or_else(|e| e.into_inner());
            (options.resolve, options.resolver.clone())
        };
        if !enabled || is_ip_literal(host) {
            return None;
        }
        let name = host.to_owned();
        let lookup = blocking::unblock(move || match resolver {
            Some(resolver) => resolver(&name, port),
            None => (name.as_str(), port)
                .to_socket_addrs()
                .map(|addresses| addresses.map(|a| a.ip()).collect())
                .unwrap_or_default(),
        });
        let addresses = futures_lite::future::or(lookup, async {
            async_io::Timer::after(RESOLVE_TIMEOUT).await;
            Vec::new()
        })
        .await;
        addresses.into_iter().find_map(blocked_ip)
    }
}

/// Keeps a command registered with the engine for attribution while it runs.
pub struct ActiveGuard {
    engine: Arc<NetworkPolicyEngine>,
    id: u64,
}

impl Drop for ActiveGuard {
    fn drop(&mut self) {
        self.engine.book().active.retain(|a| a.id != self.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_lite::future::block_on;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Answers from a script and records every question.
    struct Scripted {
        answers: Mutex<Vec<Option<NetworkAnswer>>>,
        asked: Mutex<Vec<NetworkAsk>>,
        delay: Duration,
    }

    impl Scripted {
        fn new(answers: Vec<Option<NetworkAnswer>>) -> Arc<Self> {
            Arc::new(Self {
                answers: Mutex::new(answers),
                asked: Mutex::new(Vec::new()),
                delay: Duration::ZERO,
            })
        }

        fn asked(&self) -> Vec<NetworkAsk> {
            self.asked.lock().unwrap().clone()
        }
    }

    #[async_trait]
    impl NetworkAsker for Scripted {
        async fn ask(&self, ask: NetworkAsk) -> Option<NetworkAnswer> {
            self.asked.lock().unwrap().push(ask);
            if !self.delay.is_zero() {
                async_io::Timer::after(self.delay).await;
            }
            let mut answers = self.answers.lock().unwrap();
            if answers.is_empty() { None } else { answers.remove(0) }
        }
    }

    fn engine(rules: NetworkRules, asker: Option<Arc<dyn NetworkAsker>>) -> Arc<NetworkPolicyEngine> {
        NetworkPolicyEngine::new(
            rules,
            asker,
            PolicyOptions {
                resolve: false,
                ..PolicyOptions::default()
            },
        )
    }

    fn rules(allow: &[&str], deny: &[&str]) -> NetworkRules {
        NetworkRules::new(
            allow.iter().map(|s| (*s).to_owned()).collect(),
            deny.iter().map(|s| (*s).to_owned()).collect(),
        )
    }

    #[test]
    fn blocked_addresses_beat_deny_allow_and_ask() {
        let asker = Scripted::new(vec![Some(NetworkAnswer::AllowAlways)]);
        let engine = engine(
            rules(&["127.0.0.1", "169.254.169.254", "localhost"], &[]),
            Some(asker.clone()),
        );
        for host in [
            "127.0.0.1",
            "169.254.169.254",
            "localhost",
            "10.0.0.1",
            "192.168.0.10",
            "::1",
        ] {
            let decision = block_on(engine.decide(host, 80));
            assert!(!decision.allow, "{host}");
            assert!(
                matches!(decision.reason, Reason::Blocked(_)),
                "{host}: {:?}",
                decision.reason
            );
        }
        assert!(
            asker.asked().is_empty(),
            "a blocked address is never offered to the user"
        );
    }

    #[test]
    fn a_name_that_resolves_to_a_private_address_is_blocked_even_when_allowlisted() {
        let engine = NetworkPolicyEngine::new(
            rules(&["rebind.example.com"], &[]),
            None,
            PolicyOptions {
                resolver: Some(Arc::new(|host, _| match host {
                    "rebind.example.com" => vec!["93.184.216.34".parse().unwrap(), "10.0.0.5".parse().unwrap()],
                    "fine.example.com" => vec!["93.184.216.34".parse().unwrap()],
                    _ => Vec::new(),
                })),
                ..PolicyOptions::default()
            },
        );
        let decision = block_on(engine.decide("rebind.example.com", 443));
        assert_eq!(
            decision,
            Decision::deny(Reason::ResolvesToBlocked("private network address"))
        );
        engine.rules().add_allow("fine.example.com");
        assert!(block_on(engine.decide("fine.example.com", 443)).allow);
    }

    #[test]
    fn deny_beats_allow_and_allow_beats_ask() {
        let asker = Scripted::new(vec![]);
        let engine = engine(
            rules(
                &["both.example.com", "*.example.org"],
                &["both.example.com", "bad.example.org"],
            ),
            Some(asker.clone()),
        );
        assert_eq!(
            block_on(engine.decide("both.example.com", 443)),
            Decision::deny(Reason::Denied)
        );
        assert_eq!(
            block_on(engine.decide("bad.example.org", 443)),
            Decision::deny(Reason::Denied)
        );
        assert_eq!(
            block_on(engine.decide("ok.example.org", 443)),
            Decision::allow(Reason::Allowed)
        );
        assert_eq!(
            block_on(engine.decide("crates.io", 443)),
            Decision::allow(Reason::Allowed)
        );
        assert!(asker.asked().is_empty());
    }

    #[test]
    fn an_unknown_host_asks_with_the_command_and_remembers_the_answer_for_the_run() {
        let asker = Scripted::new(vec![Some(NetworkAnswer::AllowOnce), Some(NetworkAnswer::DenyOnce)]);
        let engine = engine(NetworkRules::default(), Some(asker.clone()));
        let _command = engine.track(LaunchContext {
            command: "curl https://new.example".into(),
            call_id: Some("call-1".into()),
            scope: Some(7),
        });
        assert_eq!(
            block_on(engine.decide("New.Example", 443)),
            Decision {
                allow: true,
                reason: Reason::Answered(NetworkAnswer::AllowOnce)
            }
        );
        // Same host, same run: remembered, not asked again. The port does not matter.
        assert_eq!(
            block_on(engine.decide("new.example", 80)),
            Decision::allow(Reason::Remembered)
        );
        assert_eq!(
            asker.asked(),
            vec![NetworkAsk {
                host: "new.example".into(),
                port: 443,
                command: "curl https://new.example".into(),
                call_id: Some("call-1".into()),
                scope: Some(7),
            }]
        );
        // A different run asks again.
        let _next = engine.track(LaunchContext {
            command: "curl https://new.example".into(),
            call_id: None,
            scope: Some(8),
        });
        let decision = block_on(engine.decide("new.example", 443));
        assert_eq!(decision.reason, Reason::Answered(NetworkAnswer::DenyOnce));
        assert!(!decision.allow);
        assert_eq!(asker.asked().len(), 2);
        assert!(!engine.rules().is_allowed("new.example") && !engine.rules().is_denied("new.example"));
    }

    #[test]
    fn always_allow_and_always_deny_are_added_to_the_lists_and_persisted() {
        let saved: Arc<Mutex<Vec<crate::rules::RuleSnapshot>>> = Arc::default();
        let sink = Arc::clone(&saved);
        let live = NetworkRules::default().with_persist(move |s| sink.lock().unwrap().push(s.clone()));
        let asker = Scripted::new(vec![Some(NetworkAnswer::AllowAlways), Some(NetworkAnswer::DenyAlways)]);
        let engine = engine(live, Some(asker.clone()));
        assert!(block_on(engine.decide("friend.example", 443)).allow);
        assert!(!block_on(engine.decide("foe.example", 443)).allow);
        assert!(engine.rules().is_allowed("friend.example"));
        assert!(engine.rules().is_denied("foe.example"));
        let saved = saved.lock().unwrap();
        assert_eq!(saved.last().unwrap().allow, ["friend.example"]);
        assert_eq!(saved.last().unwrap().deny, ["foe.example"]);
        drop(saved);
        // A new run (even a new engine over the same rules) is not asked again.
        assert_eq!(
            block_on(engine.decide("friend.example", 443)),
            Decision::allow(Reason::Allowed)
        );
        assert_eq!(
            block_on(engine.decide("foe.example", 443)),
            Decision::deny(Reason::Denied)
        );
        assert_eq!(asker.asked().len(), 2);
    }

    #[test]
    fn no_asker_or_no_answer_denies() {
        let engine = engine(NetworkRules::default(), None);
        assert_eq!(
            block_on(engine.decide("x.example", 443)),
            Decision::deny(Reason::Unanswerable)
        );

        let asker = Scripted::new(vec![None]);
        let engine = self::engine(NetworkRules::default(), Some(asker));
        assert_eq!(
            block_on(engine.decide("x.example", 443)),
            Decision::deny(Reason::Unanswerable)
        );
    }

    #[test]
    fn an_unanswered_question_times_out_to_deny_and_is_not_asked_again() {
        let slow = Arc::new(Scripted {
            answers: Mutex::new(vec![Some(NetworkAnswer::AllowAlways)]),
            asked: Mutex::new(Vec::new()),
            delay: Duration::from_secs(30),
        });
        let engine = engine(NetworkRules::default(), Some(slow.clone()));
        engine.set_ask_timeout(Duration::from_millis(100));
        let started = std::time::Instant::now();
        assert_eq!(
            block_on(engine.decide("slow.example", 443)),
            Decision::deny(Reason::TimedOut)
        );
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(
            !engine.rules().is_allowed("slow.example"),
            "a late answer changes nothing"
        );
        assert_eq!(
            block_on(engine.decide("slow.example", 443)),
            Decision::deny(Reason::Remembered)
        );
        assert_eq!(slow.asked().len(), 1);
    }

    #[test]
    fn concurrent_connections_to_one_new_host_raise_one_question() {
        struct Counting(AtomicUsize);
        #[async_trait]
        impl NetworkAsker for Counting {
            async fn ask(&self, _ask: NetworkAsk) -> Option<NetworkAnswer> {
                self.0.fetch_add(1, Ordering::SeqCst);
                async_io::Timer::after(Duration::from_millis(50)).await;
                Some(NetworkAnswer::AllowOnce)
            }
        }
        let asker = Arc::new(Counting(AtomicUsize::new(0)));
        let engine = engine(NetworkRules::default(), Some(asker.clone()));
        let results = block_on(async {
            futures_lite::future::zip(
                futures_lite::future::zip(engine.decide("burst.example", 443), engine.decide("burst.example", 443)),
                engine.decide("burst.example", 80),
            )
            .await
        });
        let ((a, b), c) = results;
        assert!(a.allow && b.allow && c.allow);
        assert_eq!(asker.0.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn forgetting_a_scope_asks_again() {
        let asker = Scripted::new(vec![Some(NetworkAnswer::AllowOnce), Some(NetworkAnswer::AllowOnce)]);
        let engine = engine(NetworkRules::default(), Some(asker.clone()));
        let _guard = engine.track(LaunchContext {
            scope: Some(1),
            ..LaunchContext::default()
        });
        assert!(block_on(engine.decide("again.example", 443)).allow);
        engine.forget_scope(Some(1));
        assert!(block_on(engine.decide("again.example", 443)).allow);
        assert_eq!(asker.asked().len(), 2);
    }

    #[test]
    fn attribution_follows_the_most_recent_live_command() {
        let engine = engine(NetworkRules::default(), None);
        assert_eq!(engine.current().command, "");
        let first = engine.track(LaunchContext {
            command: "first".into(),
            ..LaunchContext::default()
        });
        let second = engine.track(LaunchContext {
            command: "second".into(),
            ..LaunchContext::default()
        });
        assert_eq!(engine.current().command, "second");
        drop(second);
        assert_eq!(engine.current().command, "first");
        drop(first);
        assert_eq!(engine.current().command, "");
    }
}
