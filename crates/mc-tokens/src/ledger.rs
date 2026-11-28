//! Append-only token/cost ledger (PLAN.md §13.1).
//!
//! The ledger is the source of truth for cost and token accounting. It stores
//! one JSON object per line (JSONL). The in-memory [`LedgerIndex`] can be built
//! by replaying a ledger file or by observing events as they are appended.

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Result, TokenError};

/// Token usage breakdown for a provider request.
///
/// Field names follow the plan's ledger shape where possible; serde aliases keep
/// the reader tolerant.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    /// Uncached input tokens.
    #[serde(default, alias = "in")]
    pub input: u32,
    /// Cache write tokens.
    #[serde(default, alias = "cw")]
    pub cache_write: u32,
    /// Cache read tokens.
    #[serde(default, alias = "cr")]
    pub cache_read: u32,
    /// Output tokens.
    #[serde(default, alias = "out")]
    pub output: u32,
    /// Reasoning/thinking tokens.
    #[serde(default, alias = "think")]
    pub reasoning: u32,
}

impl Usage {
    /// Total billable/input-side context tokens for this request.
    pub fn total_input(&self) -> u64 {
        self.input as u64 + self.cache_write as u64 + self.cache_read as u64
    }

    /// Total tokens generated.
    pub fn total_output(&self) -> u64 {
        self.output as u64 + self.reasoning as u64
    }

    /// Fraction of input-side tokens served from the prompt cache (PLAN.md §12.5, §21.9).
    pub fn cache_hit_ratio(&self) -> f64 {
        cache_hit_ratio(self.cache_read as u64, self.total_input())
    }
}

/// Cache-hit ratio from raw counts. Zero input yields `0.0`, never `NaN`.
pub fn cache_hit_ratio(cache_read: u64, total_input: u64) -> f64 {
    if total_input == 0 {
        0.0
    } else {
        cache_read as f64 / total_input as f64
    }
}

/// A request event (`t:"req"`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RequestEvent {
    /// Turn number within the session.
    #[serde(default)]
    pub turn: u32,
    /// Model id used for the request.
    #[serde(default)]
    pub model: String,
    /// Usage breakdown.
    #[serde(flatten, default)]
    pub usage: Usage,
    /// Cost in USD, if known.
    #[serde(default)]
    pub usd: Option<f64>,
    /// End-to-end request latency in milliseconds.
    #[serde(default)]
    pub latency_ms: Option<u64>,
    /// Startup/preamble tokens for this request (L14 / §17.3).
    #[serde(default)]
    pub startup_tax: Option<u32>,
    /// Cache hit ratio for this request, if computed.
    #[serde(default)]
    pub cache_hit_ratio: Option<f64>,
}

/// A tool call event (`t:"call"`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolCallEvent {
    /// Turn number.
    #[serde(default)]
    pub turn: u32,
    /// Tool name.
    #[serde(default)]
    pub tool: String,
    /// Edit/result format, when relevant.
    #[serde(default)]
    pub fmt: Option<String>,
    /// Argument tokens, when measured.
    #[serde(default)]
    pub arg_tok: Option<u32>,
    /// Number of operations/items in the call.
    #[serde(default)]
    pub ops: Option<u32>,
    /// Number of files affected.
    #[serde(default)]
    pub files: Option<u32>,
    /// Recoveries applied by the harness.
    #[serde(default)]
    pub recoveries: Vec<String>,
    /// Whether the call succeeded.
    #[serde(default)]
    pub ok: Option<bool>,
}

/// A tool result event (`t:"result"`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolResultEvent {
    /// Turn number.
    #[serde(default)]
    pub turn: u32,
    /// Tool name.
    #[serde(default)]
    pub tool: String,
    /// Result tokens.
    #[serde(default)]
    pub tok: Option<u32>,
    /// Result kind/category.
    #[serde(default)]
    pub kind: Option<String>,
    /// Whether anchors were remapped.
    #[serde(default)]
    pub remapped: Option<bool>,
    /// Number of newly surfaced diagnostics.
    #[serde(default)]
    pub diag_new: Option<u32>,
    /// Lines included in the result.
    #[serde(default)]
    pub lines: Option<u32>,
    /// Whether the result was a summary.
    #[serde(default)]
    pub summary: Option<bool>,
    /// Whether the result was deduplicated.
    #[serde(default)]
    pub dedup: Option<bool>,
    /// Seen lines added by this result.
    #[serde(default)]
    pub seen_added: Option<u32>,
}

/// A guard intervention event (`t:"guard"`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GuardEvent {
    /// Turn number.
    #[serde(default)]
    pub turn: u32,
    /// Guard kind.
    #[serde(default)]
    pub kind: String,
    /// Calls/items dropped or prevented.
    #[serde(default)]
    pub dropped: Option<u32>,
    /// Estimated tokens saved.
    #[serde(default)]
    pub saved_tok_est: Option<u32>,
}

/// A task completion/summary event (`t:"task"`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TaskEvent {
    /// Task id.
    #[serde(default)]
    pub id: String,
    /// Completion state.
    #[serde(default)]
    pub done: Option<bool>,
    /// Total USD cost.
    #[serde(default)]
    pub usd: Option<f64>,
    /// Total turns.
    #[serde(default)]
    pub turns: Option<u32>,
    /// Total output tokens.
    #[serde(default)]
    pub out: Option<u32>,
    /// Peak context tokens.
    #[serde(default)]
    pub ctx_peak: Option<u32>,
}

/// Ledger event variants.
///
/// Serialized as tagged JSON with `"t"` as the tag, matching PLAN.md §13.1.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t")]
pub enum LedgerEvent {
    /// Provider request / usage.
    #[serde(rename = "req")]
    Request(RequestEvent),
    /// Tool call.
    #[serde(rename = "call")]
    Call(ToolCallEvent),
    /// Tool result.
    #[serde(rename = "result")]
    Result(ToolResultEvent),
    /// Guard intervention.
    #[serde(rename = "guard")]
    Guard(GuardEvent),
    /// Task summary.
    #[serde(rename = "task")]
    Task(TaskEvent),
}

/// Append-only JSONL ledger writer.
#[derive(Debug)]
pub struct Ledger {
    path: PathBuf,
    writer: BufWriter<File>,
}

impl Ledger {
    /// Opens or creates a ledger file for appending.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(|e| TokenError::io(&path, e))?;
        Ok(Self {
            path,
            writer: BufWriter::new(file),
        })
    }

    /// Returns the ledger path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Appends an event as one JSON line.
    pub fn append(&mut self, event: &LedgerEvent) -> Result<()> {
        serde_json::to_writer(&mut self.writer, event)?;
        self.writer
            .write_all(b"\n")
            .map_err(|e| TokenError::io(&self.path, e))?;
        self.writer.flush().map_err(|e| TokenError::io(&self.path, e))
    }

    /// Appends and records an event in an index.
    pub fn append_indexed(&mut self, event: &LedgerEvent, index: &mut LedgerIndex) -> Result<()> {
        self.append(event)?;
        index.observe(event);
        Ok(())
    }

    /// Reads all events from a ledger file.
    pub fn read_all(path: impl AsRef<Path>) -> Result<Vec<LedgerEvent>> {
        let path = path.as_ref();
        let file = File::open(path).map_err(|e| TokenError::io(path, e))?;
        let reader = BufReader::new(file);
        let mut events = Vec::new();
        for (lineno, line) in reader.lines().enumerate() {
            let line = line.map_err(|e| TokenError::io(path, e))?;
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let event: LedgerEvent = serde_json::from_str(trimmed).map_err(|e| {
                TokenError::InvalidRegistry(format!("invalid ledger JSON at {}:{}: {e}", path.display(), lineno + 1))
            })?;
            events.push(event);
        }
        Ok(events)
    }
}

/// Aggregate metrics for one tool.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolAggregate {
    /// Number of calls observed.
    pub calls: u64,
    /// Successful calls.
    pub ok_calls: u64,
    /// Failed calls.
    pub failed_calls: u64,
    /// Sum of argument tokens.
    pub arg_tokens: u64,
    /// Sum of result tokens.
    pub result_tokens: u64,
}

/// Aggregate metrics for one task.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TaskAggregate {
    /// Whether the task completed successfully.
    pub done: Option<bool>,
    /// Total USD cost.
    pub usd: Option<f64>,
    /// Turns spent.
    pub turns: Option<u32>,
    /// Output tokens.
    pub output_tokens: Option<u32>,
    /// Peak context.
    pub ctx_peak: Option<u32>,
}

/// In-memory aggregate index over ledger events.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LedgerIndex {
    /// Number of request events.
    pub requests: u64,
    /// Total uncached input tokens.
    pub input_tokens: u64,
    /// Total cache write tokens.
    pub cache_write_tokens: u64,
    /// Total cache read tokens.
    pub cache_read_tokens: u64,
    /// Total output tokens.
    pub output_tokens: u64,
    /// Total reasoning tokens.
    pub reasoning_tokens: u64,
    /// Total USD cost observed on requests.
    pub usd: f64,
    /// Per-tool aggregates.
    pub tools: BTreeMap<String, ToolAggregate>,
    /// Per-task aggregates.
    pub tasks: BTreeMap<String, TaskAggregate>,
    /// Startup tax samples in tokens.
    pub startup_tax_samples: Vec<u32>,
}

impl LedgerIndex {
    /// Builds an empty index.
    pub fn new() -> Self {
        Self::default()
    }

    /// Builds an index by replaying events.
    pub fn from_events<'a>(events: impl IntoIterator<Item = &'a LedgerEvent>) -> Self {
        let mut index = Self::new();
        for event in events {
            index.observe(event);
        }
        index
    }

    /// Updates aggregates with one event.
    pub fn observe(&mut self, event: &LedgerEvent) {
        match event {
            LedgerEvent::Request(req) => {
                self.requests += 1;
                self.input_tokens += req.usage.input as u64;
                self.cache_write_tokens += req.usage.cache_write as u64;
                self.cache_read_tokens += req.usage.cache_read as u64;
                self.output_tokens += req.usage.output as u64;
                self.reasoning_tokens += req.usage.reasoning as u64;
                if let Some(usd) = req.usd {
                    self.usd += usd;
                }
                if let Some(tax) = req.startup_tax {
                    self.startup_tax_samples.push(tax);
                }
            }
            LedgerEvent::Call(call) => {
                let agg = self.tools.entry(call.tool.clone()).or_default();
                agg.calls += 1;
                match call.ok {
                    Some(true) => agg.ok_calls += 1,
                    Some(false) => agg.failed_calls += 1,
                    None => {}
                }
                if let Some(tok) = call.arg_tok {
                    agg.arg_tokens += tok as u64;
                }
            }
            LedgerEvent::Result(result) => {
                let agg = self.tools.entry(result.tool.clone()).or_default();
                if let Some(tok) = result.tok {
                    agg.result_tokens += tok as u64;
                }
            }
            LedgerEvent::Guard(_) => {}
            LedgerEvent::Task(task) => {
                self.tasks.insert(
                    task.id.clone(),
                    TaskAggregate {
                        done: task.done,
                        usd: task.usd,
                        turns: task.turns,
                        output_tokens: task.out,
                        ctx_peak: task.ctx_peak,
                    },
                );
            }
        }
    }

    /// Cache-hit ratio over observed requests.
    pub fn cache_hit_ratio(&self) -> f64 {
        cache_hit_ratio(
            self.cache_read_tokens,
            self.input_tokens + self.cache_write_tokens + self.cache_read_tokens,
        )
    }

    /// Average startup tax over observed samples.
    pub fn avg_startup_tax(&self) -> Option<f64> {
        if self.startup_tax_samples.is_empty() {
            None
        } else {
            let sum: u64 = self.startup_tax_samples.iter().map(|v| *v as u64).sum();
            Some(sum as f64 / self.startup_tax_samples.len() as f64)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_path(name: &str) -> PathBuf {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        std::env::temp_dir().join(format!("mc-tokens-{name}-{nanos}.jsonl"))
    }

    #[test]
    fn roundtrip_events() {
        let path = temp_path("roundtrip");
        let mut ledger = Ledger::open(&path).unwrap();
        let events = vec![
            LedgerEvent::Request(RequestEvent {
                turn: 1,
                model: "claude-opus-5-5".to_owned(),
                usage: Usage {
                    input: 812,
                    cache_write: 1430,
                    cache_read: 58211,
                    output: 96,
                    reasoning: 311,
                },
                usd: Some(0.0249),
                latency_ms: Some(3810),
                startup_tax: Some(2100),
                cache_hit_ratio: Some(0.96),
            }),
            LedgerEvent::Call(ToolCallEvent {
                turn: 1,
                tool: "edit".to_owned(),
                fmt: Some("linepatch".to_owned()),
                arg_tok: Some(49),
                ops: Some(2),
                files: Some(1),
                recoveries: vec!["range_spelling".to_owned()],
                ok: Some(true),
            }),
            LedgerEvent::Result(ToolResultEvent {
                turn: 1,
                tool: "edit".to_owned(),
                tok: Some(53),
                kind: Some("ok".to_owned()),
                remapped: Some(false),
                diag_new: Some(1),
                lines: None,
                summary: None,
                dedup: None,
                seen_added: None,
            }),
        ];
        for e in &events {
            ledger.append(e).unwrap();
        }
        let read_back = Ledger::read_all(&path).unwrap();
        assert_eq!(read_back, events);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn index_aggregates() {
        let events = vec![
            LedgerEvent::Request(RequestEvent {
                turn: 1,
                model: "m".to_owned(),
                usage: Usage {
                    input: 100,
                    cache_write: 200,
                    cache_read: 700,
                    output: 50,
                    reasoning: 10,
                },
                usd: Some(1.5),
                latency_ms: None,
                startup_tax: Some(2000),
                cache_hit_ratio: None,
            }),
            LedgerEvent::Call(ToolCallEvent {
                turn: 1,
                tool: "read".to_owned(),
                fmt: None,
                arg_tok: Some(12),
                ops: Some(1),
                files: Some(1),
                recoveries: vec![],
                ok: Some(true),
            }),
            LedgerEvent::Result(ToolResultEvent {
                turn: 1,
                tool: "read".to_owned(),
                tok: Some(400),
                kind: Some("ok".to_owned()),
                remapped: None,
                diag_new: None,
                lines: Some(120),
                summary: Some(false),
                dedup: Some(false),
                seen_added: Some(120),
            }),
            LedgerEvent::Task(TaskEvent {
                id: "t1".to_owned(),
                done: Some(true),
                usd: Some(1.5),
                turns: Some(2),
                out: Some(50),
                ctx_peak: Some(1000),
            }),
        ];
        let idx = LedgerIndex::from_events(&events);
        assert_eq!(idx.requests, 1);
        assert_eq!(idx.cache_read_tokens, 700);
        assert!((idx.cache_hit_ratio() - 0.7).abs() < 1e-12);
        assert_eq!(idx.avg_startup_tax(), Some(2000.0));
        assert_eq!(idx.tools["read"].calls, 1);
        assert_eq!(idx.tools["read"].result_tokens, 400);
        assert_eq!(idx.tasks["t1"].done, Some(true));
    }

    #[test]
    fn cache_hit_ratio_handles_zero_input() {
        assert_eq!(cache_hit_ratio(0, 0), 0.0);
        assert_eq!(Usage::default().cache_hit_ratio(), 0.0);
        assert_eq!(
            cache_hit_ratio(50, 100),
            0.5,
            "cache read / (uncached + cache write + cache read)"
        );
        assert_eq!(LedgerIndex::new().cache_hit_ratio(), 0.0);
    }

    #[test]
    fn serde_tag_matches_plan() {
        let ev = LedgerEvent::Guard(GuardEvent {
            turn: 9,
            kind: "duplicate_calls".to_owned(),
            dropped: Some(41),
            saved_tok_est: Some(2050),
        });
        let json = serde_json::to_string(&ev).unwrap();
        assert!(json.contains("\"t\":\"guard\""));
    }
}
