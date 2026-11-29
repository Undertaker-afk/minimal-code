//! Goal mode (PLAN.md §21.6, decision D21): the user sets a goal and a verify command, and **the runtime** loops
//! until the command passes.
//!
//! One iteration is an agent run followed by a verify command the runtime runs itself (no model call). The command
//! goes through the same approval path as the `run` tool: with [`HostConfig::approve_commands`] the user is asked
//! (a [`SessionEvent::ApprovalRequested`](crate::SessionEvent::ApprovalRequested) whose `call_id` is
//! `goal-verify-<iteration>`), otherwise the command must be on the exact `run_commands` allowlist. A command that
//! is not approved ends the goal with [`GoalFailure::VerifyDenied`]; it never runs.
//!
//! The model sees only a short result: `[verify failed: exit 1]` plus a bounded tail of the command output
//! ([`VERIFY_TAIL_LINES`] lines, each at most [`VERIFY_TAIL_LINE_CHARS`] characters, [`VERIFY_TAIL_BYTES`] in all).
//!
//! The loop ends when verify exits 0 ([`GoalState::Passed`]), a hard budget is spent
//! ([`GoalState::BudgetExhausted`], checked after every verify, so a budget can be overshot by one iteration), the
//! no-progress guard fires ([`GoalState::NoProgress`]: the same failing output [`GoalBudgets::no_progress_runs`]
//! times in a row, or that many consecutive iterations without a successful `edit`/`write`), the user stops it,
//! or the agent or verify step cannot continue ([`GoalState::Failed`]).

use std::{
    collections::hash_map::DefaultHasher,
    fmt,
    hash::{Hash, Hasher},
    time::Instant,
};

use serde::{Deserialize, Serialize};

use crate::session::RunId;

/// Consecutive identical failures (or consecutive iterations with no file change) that end a goal.
pub const DEFAULT_NO_PROGRESS_RUNS: u32 = 3;
/// How long the verify command may run before it is killed and the goal fails.
pub const DEFAULT_VERIFY_TIMEOUT_MS: u64 = 120_000;
/// Longest verify timeout accepted.
pub const MAX_VERIFY_TIMEOUT_MS: u64 = 240_000;
/// Lines of verify output fed back to the model.
pub const VERIFY_TAIL_LINES: usize = 8;
/// Characters kept per fed-back line.
pub const VERIFY_TAIL_LINE_CHARS: usize = 160;
/// Bytes of verify output fed back to the model, at most.
pub const VERIFY_TAIL_BYTES: usize = 800;
/// Longest goal text accepted, in characters.
pub const MAX_GOAL_CHARS: usize = 4_000;
/// Longest verify command accepted, in characters.
pub const MAX_VERIFY_COMMAND_CHARS: usize = 1_000;

/// Hard limits for one goal. Every limit is optional but at least one of the five budgets must be set
/// ([`GoalError::NoBudget`]); the runtime, not the model, enforces them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GoalBudgets {
    /// Agent runs (iterations) the goal may start.
    pub max_iterations: Option<u32>,
    /// Model requests made while the goal runs.
    pub max_turns: Option<u32>,
    /// Input plus output tokens used while the goal runs.
    pub max_tokens: Option<u64>,
    /// Dollars spent while the goal runs. Needs a priced model to count.
    pub max_usd: Option<f64>,
    /// Wall-clock milliseconds since the goal started.
    pub max_wall_ms: Option<u64>,
    /// Identical failing verify outputs in a row, and consecutive iterations without a file change, that stop the
    /// loop. At least 1.
    pub no_progress_runs: u32,
    /// Kill the verify command after this many milliseconds (1 to [`MAX_VERIFY_TIMEOUT_MS`]).
    pub verify_timeout_ms: u64,
}

impl Default for GoalBudgets {
    fn default() -> Self {
        Self {
            max_iterations: None,
            max_turns: None,
            max_tokens: None,
            max_usd: None,
            max_wall_ms: None,
            no_progress_runs: DEFAULT_NO_PROGRESS_RUNS,
            verify_timeout_ms: DEFAULT_VERIFY_TIMEOUT_MS,
        }
    }
}

impl GoalBudgets {
    /// The limits a `/goal` command uses: ten iterations and thirty minutes.
    pub fn interactive() -> Self {
        Self {
            max_iterations: Some(10),
            max_wall_ms: Some(30 * 60 * 1000),
            ..Self::default()
        }
    }

    /// At most `n` iterations and nothing else (the other limits stay unset).
    pub fn iterations(n: u32) -> Self {
        Self {
            max_iterations: Some(n),
            ..Self::default()
        }
    }

    fn validate(&self) -> Result<(), GoalError> {
        let bad = |field: &'static str, reason: &'static str| Err(GoalError::InvalidBudget { field, reason });
        if self.max_iterations == Some(0) {
            return bad("max_iterations", "must be at least 1");
        }
        if self.max_turns == Some(0) {
            return bad("max_turns", "must be at least 1");
        }
        if self.max_tokens == Some(0) {
            return bad("max_tokens", "must be at least 1");
        }
        if self.max_wall_ms == Some(0) {
            return bad("max_wall_ms", "must be at least 1");
        }
        if let Some(usd) = self.max_usd
            && (!usd.is_finite() || usd <= 0.0)
        {
            return bad("max_usd", "must be a positive number");
        }
        if self.no_progress_runs == 0 {
            return bad("no_progress_runs", "must be at least 1");
        }
        if self.verify_timeout_ms == 0 || self.verify_timeout_ms > MAX_VERIFY_TIMEOUT_MS {
            return bad("verify_timeout_ms", "must be between 1 and 240000");
        }
        if self.max_iterations.is_none()
            && self.max_turns.is_none()
            && self.max_tokens.is_none()
            && self.max_usd.is_none()
            && self.max_wall_ms.is_none()
        {
            return Err(GoalError::NoBudget);
        }
        Ok(())
    }
}

/// What [`Session::start_goal`](crate::Session::start_goal) takes.
#[derive(Clone, Debug, PartialEq)]
pub struct GoalSpec {
    /// The objective, sent to the model as the first prompt.
    pub goal: String,
    /// Shell command the runtime runs after every agent turn; exit code 0 means the goal is met.
    pub verify_command: String,
    pub budgets: GoalBudgets,
}

impl GoalSpec {
    pub fn new(goal: impl Into<String>, verify_command: impl Into<String>, budgets: GoalBudgets) -> Self {
        Self {
            goal: goal.into(),
            verify_command: verify_command.into(),
            budgets,
        }
    }

    pub(crate) fn validate(&self) -> Result<(), GoalError> {
        if self.goal.trim().is_empty() {
            return Err(GoalError::EmptyGoal);
        }
        if self.verify_command.trim().is_empty() {
            return Err(GoalError::EmptyVerify);
        }
        if self.goal.chars().count() > MAX_GOAL_CHARS {
            return Err(GoalError::GoalTooLong { max: MAX_GOAL_CHARS });
        }
        if self.verify_command.chars().count() > MAX_VERIFY_COMMAND_CHARS {
            return Err(GoalError::VerifyTooLong {
                max: MAX_VERIFY_COMMAND_CHARS,
            });
        }
        self.budgets.validate()
    }
}

/// Why a goal could not be started or stopped. Nothing changes on an error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GoalError {
    /// The session was shut down.
    Closed,
    /// A run is in flight; wait for it, cancel it or queue a prompt.
    Busy,
    /// Goal mode needs Build mode: Plan mode cannot edit files or run commands.
    PlanMode,
    EmptyGoal,
    EmptyVerify,
    GoalTooLong {
        max: usize,
    },
    VerifyTooLong {
        max: usize,
    },
    /// None of the five hard budgets is set.
    NoBudget,
    InvalidBudget {
        field: &'static str,
        reason: &'static str,
    },
    /// [`Session::stop_goal`](crate::Session::stop_goal) with no running goal.
    NotRunning,
}

impl fmt::Display for GoalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Closed => f.write_str("the session is closed"),
            Self::Busy => f.write_str("a run is in flight; wait for it to finish or cancel it before starting a goal"),
            Self::PlanMode => f.write_str("goal mode needs Build mode"),
            Self::EmptyGoal => f.write_str("the goal is empty"),
            Self::EmptyVerify => f.write_str("the verify command is empty"),
            Self::GoalTooLong { max } => write!(f, "the goal is longer than {max} characters"),
            Self::VerifyTooLong { max } => write!(f, "the verify command is longer than {max} characters"),
            Self::NoBudget => f.write_str("set at least one hard budget (iterations, turns, tokens, usd or wall time)"),
            Self::InvalidBudget { field, reason } => write!(f, "invalid budget {field}: {reason}"),
            Self::NotRunning => f.write_str("no goal is running"),
        }
    }
}

impl std::error::Error for GoalError {}

/// Which hard budget stopped a goal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GoalBudgetKind {
    Iterations,
    Turns,
    Tokens,
    Usd,
    WallTime,
}

impl GoalBudgetKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Iterations => "iterations",
            Self::Turns => "turns",
            Self::Tokens => "tokens",
            Self::Usd => "usd",
            Self::WallTime => "wall time",
        }
    }
}

/// Which no-progress guard fired.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoProgressKind {
    /// The verify output (and exit code) repeated unchanged.
    RepeatedVerifyOutput,
    /// Consecutive iterations made no successful `edit` or `write`.
    NoFileChanges,
}

/// Why a goal was stopped without finishing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GoalStopReason {
    /// [`Session::stop_goal`](crate::Session::stop_goal).
    User,
    /// The run was cancelled ([`Session::cancel`](crate::Session::cancel)).
    Cancelled,
    /// The session closed while the goal ran.
    Closed,
    /// The goal was running when the process stopped. Resume never restarts it.
    Restart,
}

/// Why a goal could not go on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum GoalFailure {
    /// The verify command was not approved (denied by the user, or not on the allowlist), so it never ran.
    VerifyDenied,
    /// The verify command could not be started.
    VerifyLaunch(String),
    /// The verify command did not finish within `verify_timeout_ms` and was killed.
    VerifyTimeout,
    /// The agent turn ended in something other than a normal finish (error, refusal, needs the user, ...).
    AgentStopped(String),
    /// The next iteration could not be started.
    StartFailed(String),
}

impl fmt::Display for GoalFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::VerifyDenied => f.write_str("the verify command was not approved"),
            Self::VerifyLaunch(why) => write!(f, "the verify command could not start: {why}"),
            Self::VerifyTimeout => f.write_str("the verify command timed out"),
            Self::AgentStopped(why) => write!(f, "the agent stopped: {why}"),
            Self::StartFailed(why) => write!(f, "the next iteration could not start: {why}"),
        }
    }
}

/// Where a goal stands.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum GoalState {
    Running,
    /// Verify exited 0.
    Passed,
    BudgetExhausted {
        which: GoalBudgetKind,
    },
    NoProgress {
        kind: NoProgressKind,
    },
    Stopped {
        reason: GoalStopReason,
    },
    Failed {
        reason: GoalFailure,
    },
}

impl GoalState {
    pub fn is_running(&self) -> bool {
        matches!(self, Self::Running)
    }
}

/// Outcome of the last verify command: exit code plus the bounded tail the model was shown.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifyResult {
    pub exit_code: i32,
    /// The last lines of output, ANSI stripped and bounded ([`VERIFY_TAIL_BYTES`]). Empty when there was none.
    pub tail: String,
    /// Output was dropped or cut to fit the bound.
    pub truncated: bool,
    pub duration_ms: u64,
}

/// What the goal has used so far; compare with [`GoalBudgets`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GoalUsage {
    pub turns: u32,
    pub tokens: u64,
    pub usd: f64,
    pub wall_ms: u64,
}

/// Everything a front-end shows for a goal. Carried by [`SessionEvent::GoalChanged`](crate::SessionEvent::GoalChanged)
/// and stored on the snapshot.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GoalStatus {
    pub goal: String,
    pub verify_command: String,
    pub state: GoalState,
    /// Agent runs started for this goal (1 during the first run). Compare with `limits.max_iterations`.
    pub iteration: u32,
    pub last_verify: Option<VerifyResult>,
    pub used: GoalUsage,
    pub limits: GoalBudgets,
}

/// Session totals at a point in time, to measure what the goal itself used.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Totals {
    pub turns: u32,
    pub tokens: u64,
    pub usd: f64,
}

impl Totals {
    pub(crate) fn new(turns: u32, usage: mc_tokens::Usage, usd: f64) -> Self {
        Self {
            turns,
            tokens: usage.total_input() + usage.total_output(),
            usd,
        }
    }
}

/// The decision after one verify.
#[derive(Debug, PartialEq)]
pub(crate) enum Verdict {
    Passed,
    Stop,
    Continue(String),
}

/// Live goal bookkeeping held in the session state.
pub(crate) struct GoalRuntime {
    pub(crate) status: GoalStatus,
    started: Instant,
    base: Totals,
    last_hash: Option<u64>,
    repeats: u32,
    idle_runs: u32,
    /// The run whose result the next verify judges.
    run: Option<RunId>,
}

impl GoalRuntime {
    pub(crate) fn new(spec: &GoalSpec, base: Totals) -> Self {
        Self {
            status: GoalStatus {
                goal: spec.goal.trim().to_owned(),
                verify_command: spec.verify_command.trim().to_owned(),
                state: GoalState::Running,
                iteration: 0,
                last_verify: None,
                used: GoalUsage::default(),
                limits: spec.budgets.clone(),
            },
            started: Instant::now(),
            base,
            last_hash: None,
            repeats: 0,
            idle_runs: 0,
            run: None,
        }
    }

    /// A goal read back from a snapshot. A goal that was running never resumes by itself.
    pub(crate) fn restored(mut status: GoalStatus) -> Self {
        if status.state.is_running() {
            status.state = GoalState::Stopped {
                reason: GoalStopReason::Restart,
            };
        }
        Self {
            status,
            started: Instant::now(),
            base: Totals::default(),
            last_hash: None,
            repeats: 0,
            idle_runs: 0,
            run: None,
        }
    }

    pub(crate) fn is_running_run(&self, run: RunId) -> bool {
        self.status.state.is_running() && self.run == Some(run)
    }

    pub(crate) fn begin_iteration(&mut self, run: RunId) {
        self.status.iteration += 1;
        self.run = Some(run);
    }

    pub(crate) fn finish(&mut self, state: GoalState) {
        self.status.state = state;
    }

    /// Refreshes usage from the session totals and the wall clock.
    pub(crate) fn observe(&mut self, totals: Totals) {
        self.status.used = GoalUsage {
            turns: totals.turns.saturating_sub(self.base.turns),
            tokens: totals.tokens.saturating_sub(self.base.tokens),
            usd: (totals.usd - self.base.usd).max(0.0),
            wall_ms: u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX),
        };
    }

    fn budget_hit(&self) -> Option<GoalBudgetKind> {
        let (limits, used) = (&self.status.limits, &self.status.used);
        if limits.max_iterations.is_some_and(|max| self.status.iteration >= max) {
            Some(GoalBudgetKind::Iterations)
        } else if limits.max_turns.is_some_and(|max| used.turns >= max) {
            Some(GoalBudgetKind::Turns)
        } else if limits.max_tokens.is_some_and(|max| used.tokens >= max) {
            Some(GoalBudgetKind::Tokens)
        } else if limits.max_usd.is_some_and(|max| used.usd >= max) {
            Some(GoalBudgetKind::Usd)
        } else if limits.max_wall_ms.is_some_and(|max| used.wall_ms >= max) {
            Some(GoalBudgetKind::WallTime)
        } else {
            None
        }
    }

    /// Records `verify` and decides what happens next. `edited` says the iteration made a successful `edit` or
    /// `write`. Call [`observe`](Self::observe) first.
    pub(crate) fn judge(&mut self, verify: VerifyResult, edited: bool) -> Verdict {
        let passed = verify.exit_code == 0;
        let hash = fingerprint(&verify);
        let tail_for_model = verify.clone();
        self.status.last_verify = Some(verify);
        if passed {
            self.status.state = GoalState::Passed;
            return Verdict::Passed;
        }
        if self.last_hash == Some(hash) {
            self.repeats += 1;
        } else {
            self.repeats = 1;
            self.last_hash = Some(hash);
        }
        if edited {
            self.idle_runs = 0;
        } else {
            self.idle_runs += 1;
        }
        let limit = self.status.limits.no_progress_runs;
        let stop = if let Some(which) = self.budget_hit() {
            Some(GoalState::BudgetExhausted { which })
        } else if self.repeats >= limit {
            Some(GoalState::NoProgress {
                kind: NoProgressKind::RepeatedVerifyOutput,
            })
        } else if self.idle_runs >= limit {
            Some(GoalState::NoProgress {
                kind: NoProgressKind::NoFileChanges,
            })
        } else {
            None
        };
        match stop {
            Some(state) => {
                self.status.state = state;
                Verdict::Stop
            }
            None => Verdict::Continue(retry_prompt(&tail_for_model)),
        }
    }
}

fn fingerprint(verify: &VerifyResult) -> u64 {
    let mut hasher = DefaultHasher::new();
    verify.exit_code.hash(&mut hasher);
    verify.tail.hash(&mut hasher);
    hasher.finish()
}

/// The first prompt of a goal.
pub(crate) fn initial_prompt(status: &GoalStatus) -> String {
    format!(
        "{}\n\n[goal mode: after each of your turns the runtime runs `{}`; the goal is met when it exits 0. \
         Keep working until then.]",
        status.goal, status.verify_command
    )
}

/// The prompt of the next iteration: the exit code and a bounded tail, nothing else.
pub(crate) fn retry_prompt(verify: &VerifyResult) -> String {
    if verify.tail.is_empty() {
        format!("[verify failed: exit {}]", verify.exit_code)
    } else {
        format!("[verify failed: exit {}]\n{}", verify.exit_code, verify.tail)
    }
}

/// Builds a [`VerifyResult`] from raw command output.
pub(crate) fn verify_result(exit_code: i32, output: &str, duration_ms: u64) -> VerifyResult {
    let (tail, truncated) = verify_tail(output);
    VerifyResult {
        exit_code,
        tail,
        truncated,
        duration_ms,
    }
}

/// The last [`VERIFY_TAIL_LINES`] non-empty lines of `output`, ANSI stripped, each cut to
/// [`VERIFY_TAIL_LINE_CHARS`] characters and the whole to [`VERIFY_TAIL_BYTES`]. The flag says something was cut.
pub(crate) fn verify_tail(output: &str) -> (String, bool) {
    let clean = strip_ansi(output);
    let lines: Vec<&str> = clean
        .lines()
        .map(|line| line.trim_end())
        .filter(|line| !line.trim().is_empty())
        .collect();
    let mut truncated = lines.len() > VERIFY_TAIL_LINES;
    let mut shown: Vec<String> = Vec::new();
    for line in &lines[lines.len().saturating_sub(VERIFY_TAIL_LINES)..] {
        if line.chars().count() > VERIFY_TAIL_LINE_CHARS {
            truncated = true;
            let cut: String = line.chars().take(VERIFY_TAIL_LINE_CHARS - 1).collect();
            shown.push(format!("{cut}…"));
        } else {
            shown.push((*line).to_owned());
        }
    }
    let mut text = shown.join("\n");
    if text.len() > VERIFY_TAIL_BYTES {
        truncated = true;
        let mut start = text.len() - VERIFY_TAIL_BYTES;
        while !text.is_char_boundary(start) {
            start += 1;
        }
        text = text[start..].to_owned();
    }
    (text, truncated)
}

/// Drops ANSI CSI escape sequences (colours, cursor moves) and bare carriage returns.
fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => {
                if chars.peek() == Some(&'[') {
                    chars.next();
                    for next in chars.by_ref() {
                        if ('@'..='~').contains(&next) {
                            break;
                        }
                    }
                }
            }
            '\r' => {}
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runtime(budgets: GoalBudgets) -> GoalRuntime {
        GoalRuntime::new(&GoalSpec::new("fix it", "check", budgets), Totals::default())
    }

    fn failing(text: &str) -> VerifyResult {
        verify_result(1, text, 5)
    }

    #[test]
    fn spec_validation_has_typed_errors() {
        let ok = GoalSpec::new("g", "v", GoalBudgets::iterations(2));
        assert_eq!(ok.validate(), Ok(()));
        let mut spec = ok.clone();
        spec.goal = "  ".into();
        assert_eq!(spec.validate(), Err(GoalError::EmptyGoal));
        let mut spec = ok.clone();
        spec.verify_command = String::new();
        assert_eq!(spec.validate(), Err(GoalError::EmptyVerify));
        let mut spec = ok.clone();
        spec.goal = "x".repeat(MAX_GOAL_CHARS + 1);
        assert_eq!(spec.validate(), Err(GoalError::GoalTooLong { max: MAX_GOAL_CHARS }));
        let mut spec = ok.clone();
        spec.verify_command = "x".repeat(MAX_VERIFY_COMMAND_CHARS + 1);
        assert!(matches!(spec.validate(), Err(GoalError::VerifyTooLong { .. })));
        let mut spec = ok.clone();
        spec.budgets = GoalBudgets::default();
        assert_eq!(spec.validate(), Err(GoalError::NoBudget));
        for (budgets, field) in [
            (GoalBudgets::iterations(0), "max_iterations"),
            (
                GoalBudgets {
                    max_usd: Some(f64::NAN),
                    ..GoalBudgets::default()
                },
                "max_usd",
            ),
            (
                GoalBudgets {
                    no_progress_runs: 0,
                    ..GoalBudgets::iterations(1)
                },
                "no_progress_runs",
            ),
            (
                GoalBudgets {
                    verify_timeout_ms: MAX_VERIFY_TIMEOUT_MS + 1,
                    ..GoalBudgets::iterations(1)
                },
                "verify_timeout_ms",
            ),
        ] {
            let mut spec = ok.clone();
            spec.budgets = budgets;
            assert!(
                matches!(spec.validate(), Err(GoalError::InvalidBudget { field: f, .. }) if f == field),
                "{field}"
            );
        }
    }

    #[test]
    fn tail_is_bounded_ansi_free_and_keeps_the_end() {
        let many: String = (0..40).map(|n| format!("line {n}\n")).collect();
        let (tail, cut) = verify_tail(&many);
        assert!(cut);
        assert_eq!(tail.lines().count(), VERIFY_TAIL_LINES);
        assert!(tail.ends_with("line 39"));
        let (tail, cut) = verify_tail("\u{1b}[31mred\u{1b}[0m\r\n\n   \nnext");
        assert_eq!(tail, "red\nnext");
        assert!(!cut);
        let long = "é".repeat(500);
        let (tail, cut) = verify_tail(&long);
        assert!(cut);
        assert!(tail.chars().count() <= VERIFY_TAIL_LINE_CHARS);
        let wide: String = (0..8).map(|_| format!("{}\n", "x".repeat(150))).collect();
        let (tail, cut) = verify_tail(&wide);
        assert!(cut && tail.len() <= VERIFY_TAIL_BYTES);
        assert_eq!(verify_tail(""), (String::new(), false));
    }

    #[test]
    fn retry_prompt_is_exit_code_plus_tail() {
        assert_eq!(
            retry_prompt(&failing("2 tests failed")),
            "[verify failed: exit 1]\n2 tests failed"
        );
        assert_eq!(retry_prompt(&failing("")), "[verify failed: exit 1]");
    }

    #[test]
    fn pass_wins_and_a_failure_continues_while_nothing_is_spent() {
        let mut goal = runtime(GoalBudgets::iterations(5));
        goal.begin_iteration(1);
        goal.observe(Totals::default());
        assert!(matches!(goal.judge(failing("a"), true), Verdict::Continue(_)));
        goal.begin_iteration(2);
        assert_eq!(goal.judge(verify_result(0, "ok", 1), true), Verdict::Passed);
        assert_eq!(goal.status.state, GoalState::Passed);
        assert_eq!(goal.status.iteration, 2);
    }

    #[test]
    fn a_pass_beats_an_exhausted_budget() {
        let mut goal = runtime(GoalBudgets::iterations(1));
        goal.begin_iteration(1);
        assert_eq!(goal.judge(verify_result(0, "", 1), true), Verdict::Passed);
    }

    #[test]
    fn each_budget_stops_the_loop() {
        let budgets = [
            (GoalBudgets::iterations(1), GoalBudgetKind::Iterations),
            (
                GoalBudgets {
                    max_turns: Some(2),
                    ..GoalBudgets::default()
                },
                GoalBudgetKind::Turns,
            ),
            (
                GoalBudgets {
                    max_tokens: Some(100),
                    ..GoalBudgets::default()
                },
                GoalBudgetKind::Tokens,
            ),
            (
                GoalBudgets {
                    max_usd: Some(0.5),
                    ..GoalBudgets::default()
                },
                GoalBudgetKind::Usd,
            ),
            (
                GoalBudgets {
                    max_wall_ms: Some(1),
                    ..GoalBudgets::default()
                },
                GoalBudgetKind::WallTime,
            ),
        ];
        for (limits, which) in budgets {
            let mut goal = runtime(limits);
            goal.begin_iteration(1);
            std::thread::sleep(std::time::Duration::from_millis(3));
            goal.observe(Totals {
                turns: 2,
                tokens: 100,
                usd: 0.5,
            });
            assert_eq!(goal.judge(failing("x"), true), Verdict::Stop);
            assert_eq!(goal.status.state, GoalState::BudgetExhausted { which });
        }
    }

    #[test]
    fn repeated_output_fires_the_guard_and_changed_output_resets_it() {
        let mut goal = runtime(GoalBudgets::iterations(50));
        for run in 1..=2 {
            goal.begin_iteration(run);
            assert!(matches!(goal.judge(failing("same"), true), Verdict::Continue(_)));
        }
        goal.begin_iteration(3);
        assert!(matches!(goal.judge(failing("different"), true), Verdict::Continue(_)));
        goal.begin_iteration(4);
        assert!(matches!(goal.judge(failing("different"), true), Verdict::Continue(_)));
        goal.begin_iteration(5);
        assert_eq!(goal.judge(failing("different"), true), Verdict::Stop);
        assert_eq!(
            goal.status.state,
            GoalState::NoProgress {
                kind: NoProgressKind::RepeatedVerifyOutput
            }
        );
    }

    #[test]
    fn no_file_changes_fires_the_guard_and_an_edit_resets_it() {
        let mut goal = runtime(GoalBudgets::iterations(50));
        let outputs = ["a", "b", "c", "d", "e"];
        goal.begin_iteration(1);
        assert!(matches!(goal.judge(failing(outputs[0]), false), Verdict::Continue(_)));
        goal.begin_iteration(2);
        assert!(matches!(goal.judge(failing(outputs[1]), false), Verdict::Continue(_)));
        goal.begin_iteration(3);
        assert!(matches!(goal.judge(failing(outputs[2]), true), Verdict::Continue(_)));
        goal.begin_iteration(4);
        assert!(matches!(goal.judge(failing(outputs[3]), false), Verdict::Continue(_)));
        goal.begin_iteration(5);
        assert!(matches!(goal.judge(failing(outputs[4]), false), Verdict::Continue(_)));
        goal.begin_iteration(6);
        assert_eq!(goal.judge(failing("f"), false), Verdict::Stop);
        assert_eq!(
            goal.status.state,
            GoalState::NoProgress {
                kind: NoProgressKind::NoFileChanges
            }
        );
    }

    #[test]
    fn a_restored_running_goal_is_stopped_with_a_reason() {
        let mut goal = runtime(GoalBudgets::iterations(3));
        goal.begin_iteration(1);
        let restored = GoalRuntime::restored(goal.status.clone());
        assert_eq!(
            restored.status.state,
            GoalState::Stopped {
                reason: GoalStopReason::Restart
            }
        );
        assert!(!restored.is_running_run(1));
        let mut done = goal.status.clone();
        done.state = GoalState::Passed;
        assert_eq!(GoalRuntime::restored(done).status.state, GoalState::Passed);
    }

    #[test]
    fn status_round_trips_through_json() {
        let mut goal = runtime(GoalBudgets::interactive());
        goal.begin_iteration(1);
        goal.judge(failing("boom"), true);
        goal.finish(GoalState::Failed {
            reason: GoalFailure::VerifyLaunch("nope".into()),
        });
        let json = serde_json::to_string(&goal.status).unwrap();
        let back: GoalStatus = serde_json::from_str(&json).unwrap();
        assert_eq!(back, goal.status);
    }
}
