use crate::{icons, theme};
use mc_agent::{AgentEvent, FinishReason, InjectKind, ResultOrigin};
use mc_tokens::Usage;
use ratatui::style::Style;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
    Idle,
    Running,
    Done,
}

#[derive(Debug, Clone)]
pub(crate) struct ToolRow {
    id: String,
    pub(crate) name: String,
    status: ToolStatus,
    pub(crate) detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ToolStatus {
    Started,
    Running,
    Ok,
    Error,
}

impl ToolRow {
    pub(crate) fn style(&self) -> Style {
        match self.status {
            ToolStatus::Started => Style::default().fg(theme::WARNING),
            ToolStatus::Running => Style::default().fg(theme::ACCENT),
            ToolStatus::Ok => Style::default().fg(theme::SUCCESS),
            ToolStatus::Error => Style::default().fg(theme::ERROR),
        }
    }

    pub(crate) fn marker(&self) -> &'static str {
        match self.status {
            ToolStatus::Started => icons::PENDING,
            ToolStatus::Running => icons::RUNNING,
            ToolStatus::Ok => icons::SUCCESS,
            ToolStatus::Error => icons::ERROR,
        }
    }
}

pub(crate) struct TuiState {
    pub(crate) model: String,
    pub(crate) plan_mode: bool,
    pub(crate) phase: Phase,
    pub(crate) input: String,
    pub(crate) cursor: usize,
    pub(crate) scroll: u16,
    pub(crate) follow_output: bool,
    pub(crate) status: String,
    pub(crate) summary: String,
    pub(crate) suggestions: Vec<String>,
    pub(crate) selected: usize,
    pub(crate) show_summary: bool,
    pub(crate) output: String,
    pub(crate) tools: Vec<ToolRow>,
    pub(crate) usage: Usage,
    pub(crate) usd: Option<f64>,
    pub(crate) turn: u32,
    last_reason: Option<FinishReason>,
    pub(crate) should_quit: bool,
}

impl TuiState {
    pub(crate) fn new(model: String) -> Self {
        Self {
            model,
            plan_mode: false,
            phase: Phase::Idle,
            input: String::new(),
            cursor: 0,
            scroll: 0,
            follow_output: true,
            summary: String::new(),
            suggestions: Vec::new(),
            selected: 0,
            show_summary: false,
            status: "Ready. Enter to send, Ctrl+C to quit.".to_owned(),
            output: String::new(),
            tools: Vec::new(),
            usage: Usage::default(),
            usd: None,
            turn: 0,
            last_reason: None,
            should_quit: false,
        }
    }

    pub(crate) fn push_output(&mut self, text: &str) {
        self.output.push_str(text);
        if self.follow_output {
            self.scroll = u16::MAX;
        }
    }

    pub(crate) fn push_line(&mut self, line: &str) {
        if !self.output.is_empty() && !self.output.ends_with('\n') {
            self.output.push('\n');
        }
        self.output.push_str(line);
        self.output.push('\n');
        if self.follow_output {
            self.scroll = u16::MAX;
        }
    }

    pub(crate) fn on_event(&mut self, event: AgentEvent) {
        match event {
            AgentEvent::TextDelta(text) => {
                self.status = "Responding".into();
                self.push_output(&text);
            }
            AgentEvent::Thinking => self.status = "Thinking".into(),
            AgentEvent::Retrying {
                attempt,
                max_retries,
                delay_ms,
                reason,
            } => self.status = format!("Retrying {attempt}/{max_retries} in {delay_ms} ms ({reason})"),
            AgentEvent::ReasoningSummaryDelta(text) => {
                self.status = "Thinking (/thinking shows the summary)".into();
                self.summary.push_str(&text);
            }
            AgentEvent::ToolStarted { id, name } => {
                self.tools.push(ToolRow {
                    id,
                    name,
                    status: ToolStatus::Started,
                    detail: String::new(),
                });
                self.status = "Tool started".to_owned();
            }
            AgentEvent::ToolRunning { id, name } => {
                if let Some(row) = self.tools.iter_mut().rev().find(|r| r.id == id) {
                    row.status = ToolStatus::Running;
                    row.name = name;
                } else {
                    self.tools.push(ToolRow {
                        id,
                        name,
                        status: ToolStatus::Running,
                        detail: String::new(),
                    });
                }
                self.status = "Tool running".to_owned();
            }
            AgentEvent::ToolResult {
                id,
                name,
                text,
                is_error,
                origin,
                ..
            } => {
                let detail = summarize_detail(&text);
                if let Some(row) = self.tools.iter_mut().rev().find(|r| r.id == id) {
                    row.status = if is_error { ToolStatus::Error } else { ToolStatus::Ok };
                    row.name = name;
                    row.detail = detail;
                } else {
                    self.tools.push(ToolRow {
                        id,
                        name,
                        status: if is_error { ToolStatus::Error } else { ToolStatus::Ok },
                        detail,
                    });
                }
                let origin_label = match origin {
                    ResultOrigin::Tool => "tool",
                    ResultOrigin::Guard => "guard",
                    ResultOrigin::Interrupted => "interrupted",
                    ResultOrigin::Rejected => "rejected",
                };
                self.status = format!("Tool result ({origin_label})");
            }
            AgentEvent::Usage { turn, usage, usd } => {
                self.turn = turn;
                self.usage.input = self.usage.input.saturating_add(usage.input);
                self.usage.cache_write = self.usage.cache_write.saturating_add(usage.cache_write);
                self.usage.cache_read = self.usage.cache_read.saturating_add(usage.cache_read);
                self.usage.output = self.usage.output.saturating_add(usage.output);
                self.usage.reasoning = self.usage.reasoning.saturating_add(usage.reasoning);
                if let Some(u) = usd {
                    *self.usd.get_or_insert(0.0) += u;
                }
            }
            AgentEvent::UserMessage { text, kind } => {
                let label = match kind {
                    InjectKind::Steer => "steer",
                    InjectKind::Queued => "queued",
                };
                self.push_line(&format!("[{label}] {text}"));
            }
            AgentEvent::Guard { kind, detail } => {
                self.push_line(&format!("[guard:{kind}] {detail}"));
                self.status = format!("Guard: {kind}");
            }
            AgentEvent::BudgetWarning { kind, used, limit } => {
                self.push_line(&format!("[budget warning] {} {:.2}/{:.2}", kind.as_str(), used, limit));
            }
            AgentEvent::Error { message } => {
                self.push_line(&format!("[error] {message}"));
                self.status = "Error".to_owned();
            }
            AgentEvent::Finished(summary) => {
                self.phase = Phase::Done;
                self.last_reason = Some(summary.reason.clone());
                self.turn = summary.turns;
                self.usage = summary.usage;
                self.usd = Some(summary.usd);
                self.status = format!("Finished: {}", finish_reason_label(&summary.reason));
                if !self.output.ends_with('\n') && !self.output.is_empty() {
                    self.output.push('\n');
                }
            }
            AgentEvent::ToolArgsDelta { .. }
            | AgentEvent::ToolProgress { .. }
            | AgentEvent::TurnDone { .. }
            | AgentEvent::PatchPreview { .. } => {}
        }
    }

    pub(crate) fn insert_char(&mut self, c: char) {
        let idx = byte_index_at_char(&self.input, self.cursor);
        self.input.insert(idx, c);
        self.cursor += 1;
    }

    pub(crate) fn backspace(&mut self) {
        if self.cursor == 0 {
            return;
        }
        let start = byte_index_at_char(&self.input, self.cursor - 1);
        let end = byte_index_at_char(&self.input, self.cursor);
        self.input.drain(start..end);
        self.cursor -= 1;
    }

    pub(crate) fn delete(&mut self) {
        let len = self.input.chars().count();
        if self.cursor >= len {
            return;
        }
        let start = byte_index_at_char(&self.input, self.cursor);
        let end = byte_index_at_char(&self.input, self.cursor + 1);
        self.input.drain(start..end);
    }

    pub(crate) fn move_left(&mut self) {
        self.cursor = self.cursor.saturating_sub(1);
    }

    pub(crate) fn move_right(&mut self) {
        let len = self.input.chars().count();
        self.cursor = (self.cursor + 1).min(len);
    }

    pub(crate) fn take_input(&mut self) -> Option<String> {
        let text = self.input.trim().to_owned();
        if text.is_empty() {
            return None;
        }
        self.input.clear();
        self.cursor = 0;
        Some(text)
    }
}

fn byte_index_at_char(s: &str, char_idx: usize) -> usize {
    s.char_indices()
        .nth(char_idx)
        .map(|(i, _)| i)
        .unwrap_or_else(|| s.len())
}

fn summarize_detail(text: &str) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let max = 72;
    if collapsed.chars().count() <= max {
        collapsed
    } else {
        let mut out: String = collapsed.chars().take(max.saturating_sub(1)).collect();
        out.push('?');
        out
    }
}

fn finish_reason_label(reason: &FinishReason) -> String {
    match reason {
        FinishReason::Done => "done".to_owned(),
        FinishReason::Interrupted => "interrupted".to_owned(),
        FinishReason::Budget(kind) => format!("budget:{}", kind.as_str()),
        FinishReason::Refused => "refused".to_owned(),
        FinishReason::Truncated => "truncated".to_owned(),
        FinishReason::NeedsUser(msg) => format!("needs user: {msg}"),
        FinishReason::Error(msg) => format!("error: {msg}"),
    }
}
