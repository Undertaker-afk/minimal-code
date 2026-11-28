//! Runaway guard (PLAN.md §9.4): duplicate calls, per-message cap, repeated failures, streaming watchdog.

use std::{collections::HashMap, sync::Arc};

use mc_core::ErrorKind;
use serde_json::Value;

use crate::registry::canonical_string;

/// Hard cap on tool calls per assistant message (§9.4b).
pub const MAX_CALLS_PER_MESSAGE: usize = 24;

/// One tool call of an assistant message after argument parsing.
#[derive(Clone, Debug, PartialEq)]
pub struct ParsedCall {
    pub id: String,
    pub name: String,
    /// Parsed arguments (`{}` when they did not parse).
    pub args: Value,
    /// Why the arguments did not parse as a JSON object.
    pub parse_error: Option<String>,
}

/// What to do with one call of a message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Disposition {
    /// Dispatch to the tool.
    Run,
    /// Same tool + arguments as call `of` (1-based) earlier in the message. `nth` counts duplicates of that call
    /// (1-based); `total` is how many duplicates it has in all.
    Duplicate { of: usize, nth: usize, total: usize },
    /// Beyond the per-message cap. `dropped` is the total number of skipped calls; `first` marks the first one.
    TooMany { dropped: usize, first: bool },
}

impl Disposition {
    /// Result text for a call the guard answered itself (`None` for [`Disposition::Run`]).
    pub fn text(&self, cap: usize) -> Option<String> {
        match self {
            Self::Run => None,
            Self::Duplicate { of, nth, total } => Some(if *total <= 3 {
                format!("duplicate of call #{of}; skipped")
            } else if *nth == 1 {
                format!("duplicate of call #{of}; skipped ({total} identical calls in this message)")
            } else {
                format!("skipped (see #{of})")
            }),
            Self::TooMany { dropped, first } => Some(if *first {
                format!("skipped: too many calls (max {cap} per message; {dropped} not run)")
            } else {
                "skipped: too many calls".to_owned()
            }),
        }
    }
}

/// Plans one assistant message: calls beyond `cap` are skipped, identical calls (same tool + canonical
/// arguments) run once. Calls whose arguments did not parse are never merged: each reports its own error.
pub fn plan_message(calls: &[ParsedCall], cap: usize) -> Vec<Disposition> {
    let mut out = Vec::with_capacity(calls.len());
    let mut seen: HashMap<(String, String), usize> = HashMap::new();
    let mut dup_counts: HashMap<usize, usize> = HashMap::new();
    let dropped = calls.len().saturating_sub(cap);
    for (i, call) in calls.iter().enumerate() {
        if i >= cap {
            out.push(Disposition::TooMany {
                dropped,
                first: i == cap,
            });
            continue;
        }
        if call.parse_error.is_some() {
            out.push(Disposition::Run);
            continue;
        }
        let key = (call.name.clone(), canonical_string(&call.args));
        match seen.get(&key) {
            Some(&first) => {
                let n = dup_counts.entry(first).or_insert(0);
                *n += 1;
                // `total` is patched below once all duplicates are counted.
                out.push(Disposition::Duplicate {
                    of: first + 1,
                    nth: *n,
                    total: 0,
                });
            }
            None => {
                seen.insert(key, i);
                out.push(Disposition::Run);
            }
        }
    }
    for d in &mut out {
        if let Disposition::Duplicate { of, total, .. } = d {
            *total = dup_counts[&(*of - 1)];
        }
    }
    out
}

/// Outcome of recording one tool failure/success with the [`RepeatGuard`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepeatVerdict {
    Ok,
    /// The same call failed `count` times: append the stop hint to the result.
    Hint {
        count: u32,
    },
    /// Failed so often the agent must stop and ask the user.
    Pause {
        count: u32,
    },
}

/// Cross-turn repetition: the same failing call (tool + arguments) again and again (§9.4c).
#[derive(Clone, Debug)]
pub struct RepeatGuard {
    fails: HashMap<String, u32>,
    pub hint_at: u32,
    pub pause_at: u32,
}

impl Default for RepeatGuard {
    fn default() -> Self {
        Self {
            fails: HashMap::new(),
            hint_at: 3,
            pause_at: 5,
        }
    }
}

impl RepeatGuard {
    pub fn new(hint_at: u32, pause_at: u32) -> Self {
        Self {
            fails: HashMap::new(),
            hint_at,
            pause_at,
        }
    }

    /// Records one executed call. A success clears that call's streak.
    pub fn record(&mut self, name: &str, args: &Value, failed: bool) -> RepeatVerdict {
        let key = format!("{name}\u{0}{}", canonical_string(args));
        if !failed {
            self.fails.remove(&key);
            return RepeatVerdict::Ok;
        }
        if self.fails.len() > 256 && !self.fails.contains_key(&key) {
            self.fails.clear();
        }
        let count = self.fails.entry(key).or_insert(0);
        *count += 1;
        let count = *count;
        if count >= self.pause_at {
            RepeatVerdict::Pause { count }
        } else if count >= self.hint_at {
            RepeatVerdict::Hint { count }
        } else {
            RepeatVerdict::Ok
        }
    }
}

/// Text appended to a failing result on the 3rd+ identical failure.
pub fn loop_hint(count: u32) -> String {
    format!(
        "{}: same call failed {count}×; change approach (re-read, use a different op)",
        ErrorKind::Loop.as_str()
    )
}

/// What a stream delta belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StreamKind {
    Text,
    ToolArgs,
}

/// Watches streamed deltas for degenerate repetition (§9.4d). One instance per response stream.
pub trait StreamWatchdog: Send {
    /// Feed a delta; `Some(reason)` asks the loop to cancel the stream.
    fn observe(&mut self, kind: StreamKind, id: &str, delta: &str) -> Option<String>;
}

/// Builds a fresh watchdog for each response stream.
pub type WatchdogFactory = Arc<dyn Fn() -> Box<dyn StreamWatchdog> + Send + Sync>;

/// Thresholds of [`RepetitionWatchdog`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RepetitionConfig {
    /// A block must repeat at least this many times back to back ...
    pub min_repeats: usize,
    /// ... and cover at least this many bytes in total.
    pub min_bytes: usize,
    /// Longest repeating period (bytes) looked for.
    pub max_period: usize,
    /// Bytes of recent stream kept per call.
    pub window: usize,
    /// Re-check after this many new bytes.
    pub stride: usize,
}

impl Default for RepetitionConfig {
    fn default() -> Self {
        Self {
            min_repeats: 8,
            min_bytes: 512,
            max_period: 512,
            window: 8192,
            stride: 128,
        }
    }
}

/// Detects `block × N` tails: the same op/section repeating more than 8× in a row.
pub struct RepetitionWatchdog {
    cfg: RepetitionConfig,
    bufs: HashMap<(StreamKind, String), (Vec<u8>, usize)>,
}

impl RepetitionWatchdog {
    pub fn new(cfg: RepetitionConfig) -> Self {
        Self {
            cfg,
            bufs: HashMap::new(),
        }
    }

    /// Factory for [`crate::AgentConfig::watchdog`].
    pub fn factory(cfg: RepetitionConfig) -> WatchdogFactory {
        Arc::new(move || Box::new(RepetitionWatchdog::new(cfg)))
    }
}

impl Default for RepetitionWatchdog {
    fn default() -> Self {
        Self::new(RepetitionConfig::default())
    }
}

impl StreamWatchdog for RepetitionWatchdog {
    fn observe(&mut self, kind: StreamKind, id: &str, delta: &str) -> Option<String> {
        let cfg = self.cfg;
        let (buf, unchecked) = self.bufs.entry((kind, id.to_owned())).or_default();
        buf.extend_from_slice(delta.as_bytes());
        *unchecked += delta.len();
        if buf.len() > cfg.window * 2 {
            let cut = buf.len() - cfg.window;
            buf.drain(..cut);
        }
        if *unchecked < cfg.stride {
            return None;
        }
        *unchecked = 0;
        let (period, reps) = repeating_tail(buf, &cfg)?;
        let what = match kind {
            StreamKind::Text => "text",
            StreamKind::ToolArgs => "tool arguments",
        };
        Some(format!("{what} repeated a {period}-byte block {reps}× in a row"))
    }
}

/// `Some((period, repeats))` when `buf` ends in at least `cfg.min_repeats` back-to-back copies of one block.
pub fn repeating_tail(buf: &[u8], cfg: &RepetitionConfig) -> Option<(usize, usize)> {
    let n = buf.len();
    for period in 1..=cfg.max_period.min(n / cfg.min_repeats.max(1)) {
        let block = &buf[n - period..];
        let mut reps = 1;
        while (reps + 1) * period <= n && &buf[n - (reps + 1) * period..n - reps * period] == block {
            reps += 1;
        }
        if reps >= cfg.min_repeats && reps * period >= cfg.min_bytes {
            return Some((period, reps));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn call(id: &str, name: &str, args: Value) -> ParsedCall {
        ParsedCall {
            id: id.into(),
            name: name.into(),
            args,
            parse_error: None,
        }
    }

    #[test]
    fn identical_calls_are_deduped_regardless_of_key_order() {
        let calls = vec![
            call("1", "read", json!({"a": 1, "b": 2})),
            call("2", "read", json!({"b": 2, "a": 1})),
            call("3", "read", json!({"a": 2})),
            call("4", "search", json!({"a": 1, "b": 2})),
        ];
        let plan = plan_message(&calls, 24);
        assert_eq!(plan[0], Disposition::Run);
        assert_eq!(
            plan[1],
            Disposition::Duplicate {
                of: 1,
                nth: 1,
                total: 1
            }
        );
        assert_eq!(plan[2], Disposition::Run);
        assert_eq!(plan[3], Disposition::Run);
        assert_eq!(plan[1].text(24).unwrap(), "duplicate of call #1; skipped");
    }

    #[test]
    fn many_duplicates_aggregate() {
        let calls: Vec<_> = (0..6).map(|i| call(&i.to_string(), "read", json!({}))).collect();
        let plan = plan_message(&calls, 24);
        assert_eq!(
            plan[1].text(24).unwrap(),
            "duplicate of call #1; skipped (5 identical calls in this message)"
        );
        assert_eq!(plan[2].text(24).unwrap(), "skipped (see #1)");
    }

    #[test]
    fn cap_skips_the_rest() {
        let calls: Vec<_> = (0..30).map(|i| call(&i.to_string(), "read", json!({"i": i}))).collect();
        let plan = plan_message(&calls, 24);
        assert!(plan[..24].iter().all(|d| *d == Disposition::Run));
        assert_eq!(
            plan[24].text(24).unwrap(),
            "skipped: too many calls (max 24 per message; 6 not run)"
        );
        assert_eq!(plan[29].text(24).unwrap(), "skipped: too many calls");
    }

    #[test]
    fn unparsable_calls_are_not_merged() {
        let mut a = call("1", "edit", json!({}));
        a.parse_error = Some("bad".into());
        let mut b = a.clone();
        b.id = "2".into();
        assert_eq!(plan_message(&[a, b], 24), vec![Disposition::Run, Disposition::Run]);
    }

    #[test]
    fn repeat_guard_hints_at_three_and_pauses_at_five() {
        let mut g = RepeatGuard::default();
        let args = json!({"p": "x"});
        let verdicts: Vec<_> = (0..5).map(|_| g.record("edit", &args, true)).collect();
        assert_eq!(verdicts[1], RepeatVerdict::Ok);
        assert_eq!(verdicts[2], RepeatVerdict::Hint { count: 3 });
        assert_eq!(verdicts[3], RepeatVerdict::Hint { count: 4 });
        assert_eq!(verdicts[4], RepeatVerdict::Pause { count: 5 });
    }

    #[test]
    fn repeat_guard_success_clears_streak_and_args_matter() {
        let mut g = RepeatGuard::default();
        let a = json!({"p": "x"});
        let b = json!({"p": "y"});
        g.record("edit", &a, true);
        g.record("edit", &a, true);
        assert_eq!(g.record("edit", &b, true), RepeatVerdict::Ok);
        g.record("edit", &a, false);
        assert_eq!(g.record("edit", &a, true), RepeatVerdict::Ok);
    }

    #[test]
    fn loop_hint_text() {
        assert_eq!(
            loop_hint(3),
            "loop: same call failed 3×; change approach (re-read, use a different op)"
        );
    }

    #[test]
    fn watchdog_flags_repeated_op_lines() {
        let mut w = RepetitionWatchdog::default();
        let line = "PUT 12.=14:\n  let value = compute(a, b, c);\n";
        let mut hit = None;
        for _ in 0..40 {
            hit = hit.or(w.observe(StreamKind::ToolArgs, "c1", line));
        }
        assert!(hit.unwrap().contains("repeated"));
    }

    #[test]
    fn watchdog_flags_single_byte_degeneration() {
        let mut w = RepetitionWatchdog::default();
        let hit = (0..20).find_map(|_| w.observe(StreamKind::Text, "t", &"a".repeat(64)));
        assert!(hit.is_some());
    }

    #[test]
    fn watchdog_ignores_ordinary_code() {
        let mut w = RepetitionWatchdog::default();
        let code: String = (0..300)
            .map(|i| format!("    let v{i} = f({i}) + g({});\n", i * 7))
            .collect();
        for chunk in code.as_bytes().chunks(50) {
            assert!(
                w.observe(StreamKind::ToolArgs, "c", std::str::from_utf8(chunk).unwrap())
                    .is_none()
            );
        }
    }

    #[test]
    fn watchdog_tracks_streams_independently() {
        let mut w = RepetitionWatchdog::default();
        // 300 bytes each: below the 512-byte floor per stream, above it if the streams were merged.
        for _ in 0..3 {
            assert!(w.observe(StreamKind::ToolArgs, "a", &"x".repeat(100)).is_none());
            assert!(w.observe(StreamKind::ToolArgs, "b", &"x".repeat(100)).is_none());
        }
    }
}
