//! Questions the model asks the user (PLAN.md §21.2).
//!
//! The `ask` tool is registered only when a session supplies an [`AskResponder`]. Headless
//! registries omit it, so a CLI run cannot block waiting for a person. A session broker emits
//! [`SessionEvent::QuestionAsked`], waits until [`Session::answer_question`](crate::Session::answer_question),
//! and resolves cancellation, run end and shutdown as [`QuestionOutcome::Cancelled`].
//!
//! Invalid answers (wrong count, empty text, an option that was not offered) leave the request
//! pending. A repeated or late answer is a typed error and does not change the first outcome.

use std::{
    collections::HashMap,
    fmt,
    sync::{Arc, Mutex, MutexGuard},
};

use async_trait::async_trait;
use mc_agent::{Tool, ToolCtx, ToolResult};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{mpsc::UnboundedSender, oneshot};

use crate::session::{RunId, RunTracker, SessionEvent};
use crate::snapshot::PendingPrompt;

/// At most this many questions in one `ask` call (PLAN.md §21.2).
const MAX_QUESTIONS: usize = 4;

const ASK_DESCRIPTION: &str = "Ask the user at most 4 questions. Never ask what the code can answer. \
Options are optional; omit them for free text. \
Input: {\"q\":[{\"text\":\"Keep the old API as a deprecated wrapper?\",\"options\":[\"yes\",\"no\"]}]}.";

/// Identifies one question request. Unique within a session, starting at 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct QuestionId(pub u64);

impl fmt::Display for QuestionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// One question. An empty [`options`](Self::options) list means the answer is free text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Question {
    pub text: String,
    pub options: Vec<String>,
}

/// How a question request ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuestionOutcome {
    /// The user answered. The tool result is the compact answer line.
    Answered,
    /// The run was cancelled or ended, or the session shut down, before an answer.
    Cancelled,
}

/// Why [`Session::answer_question`](crate::Session::answer_question) refused an answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuestionError {
    /// No request with this id was ever issued.
    Unknown,
    /// The request was already answered. The first answer stands.
    AlreadyAnswered,
    /// The request was cancelled, the run ended, or the session shut down.
    Stale,
    /// `answers` length does not match the question list. The request stays pending.
    WrongCount {
        /// Questions in the request.
        expected: usize,
        /// Answers supplied.
        actual: usize,
    },
    /// Answer `index` (0-based) is empty. The request stays pending.
    Empty {
        /// Index into the question list.
        index: usize,
    },
    /// Answer `index` is not one of the options that question offered. The request stays pending.
    NotAnOption {
        /// Index into the question list.
        index: usize,
    },
}

impl fmt::Display for QuestionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unknown => f.write_str("no such question request"),
            Self::AlreadyAnswered => f.write_str("the question request was already answered"),
            Self::Stale => f.write_str("the question request is no longer pending"),
            Self::WrongCount { expected, actual } => {
                write!(f, "expected {expected} answers, got {actual}")
            }
            Self::Empty { index } => write!(f, "answer {} is empty", index + 1),
            Self::NotAnOption { index } => write!(f, "answer {} is not one of the offered options", index + 1),
        }
    }
}

impl std::error::Error for QuestionError {}

/// What the waiting tool receives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AskAnswer {
    /// Trimmed answers, one per question, in order.
    Answered(Vec<String>),
    /// The run or the call was cancelled. A [`SessionEvent::QuestionResolved`] was emitted when a request existed.
    Cancelled,
    /// No session is showing questions. The tool must return immediately.
    Unavailable,
}

/// Session side of `ask`. The tool awaits [`ask`](AskResponder::ask); the session answers it.
#[async_trait]
pub(crate) trait AskResponder: Send + Sync {
    async fn ask(&self, call: &ToolCtx, questions: Vec<Question>) -> AskAnswer;
}

/// `ask` tool. Registered only with a responder, so a headless registry cannot hang.
pub(crate) struct AskTool {
    responder: Arc<dyn AskResponder>,
}

impl AskTool {
    pub(crate) fn new(responder: Arc<dyn AskResponder>) -> Self {
        Self { responder }
    }
}

#[async_trait]
impl Tool for AskTool {
    fn name(&self) -> &str {
        "ask"
    }

    fn description(&self) -> &str {
        ASK_DESCRIPTION
    }

    fn schema(&self) -> Value {
        ask_schema()
    }

    fn parallel_safe(&self) -> bool {
        false
    }

    async fn execute(&self, args: Value, ctx: ToolCtx) -> ToolResult {
        if ctx.cancel.is_cancelled() {
            return ToolResult::error("ask cancelled before it started");
        }
        let questions = match parse_questions(&args) {
            Ok(questions) => questions,
            Err(error) => return ToolResult::error(error),
        };
        match self.responder.ask(&ctx, questions).await {
            AskAnswer::Answered(answers) => ToolResult::ok(format_answers(&answers)),
            AskAnswer::Cancelled => ToolResult::error("the question was cancelled before it was answered"),
            AskAnswer::Unavailable => ToolResult::error("ask could not be shown to the user"),
        }
    }
}

fn ask_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "q": {
                "type": "array",
                "minItems": 1,
                "maxItems": MAX_QUESTIONS,
                "items": {
                    "type": "object",
                    "properties": {
                        "text": {"type": "string", "minLength": 1},
                        "options": {
                            "type": "array",
                            "items": {"type": "string", "minLength": 1}
                        }
                    },
                    "required": ["text"],
                    "additionalProperties": false
                }
            }
        },
        "required": ["q"],
        "additionalProperties": false
    })
}

fn parse_questions(args: &Value) -> Result<Vec<Question>, String> {
    let Some(items) = args.get("q").and_then(Value::as_array) else {
        return Err("ask needs a q array of 1 to 4 questions".into());
    };
    if items.is_empty() || items.len() > MAX_QUESTIONS {
        return Err(format!(
            "ask accepts 1 to {MAX_QUESTIONS} questions, got {}",
            items.len()
        ));
    }
    let mut questions = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let number = index + 1;
        let Some(text) = item.get("text").and_then(Value::as_str) else {
            return Err(format!("question {number} needs a text string"));
        };
        let text = text.trim();
        if text.is_empty() {
            return Err(format!("question {number} text is empty"));
        }
        let options = match item.get("options") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(options)) => {
                let mut parsed = Vec::with_capacity(options.len());
                for (option_index, option) in options.iter().enumerate() {
                    let Some(option) = option.as_str().map(str::trim).filter(|option| !option.is_empty()) else {
                        return Err(format!(
                            "question {number} option {} must be a non-empty string",
                            option_index + 1
                        ));
                    };
                    parsed.push(option.to_owned());
                }
                parsed
            }
            Some(_) => return Err(format!("question {number} options must be an array of strings")),
        };
        questions.push(Question {
            text: text.to_owned(),
            options,
        });
    }
    Ok(questions)
}

/// Compact tool result. `1: yes · 2: keep wrapper`.
pub(crate) fn format_answers(answers: &[String]) -> String {
    answers
        .iter()
        .enumerate()
        .map(|(index, answer)| {
            let flat = answer.split_whitespace().collect::<Vec<_>>().join(" ");
            format!("{}: {flat}", index + 1)
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

fn validate(questions: &[Question], answers: &[String]) -> Result<Vec<String>, QuestionError> {
    if answers.len() != questions.len() {
        return Err(QuestionError::WrongCount {
            expected: questions.len(),
            actual: answers.len(),
        });
    }
    let mut trimmed = Vec::with_capacity(answers.len());
    for (index, (question, answer)) in questions.iter().zip(answers).enumerate() {
        let answer = answer.trim();
        if answer.is_empty() {
            return Err(QuestionError::Empty { index });
        }
        if !question.options.is_empty() && !question.options.iter().any(|option| option == answer) {
            return Err(QuestionError::NotAnOption { index });
        }
        trimmed.push(answer.to_owned());
    }
    Ok(trimmed)
}

#[derive(Clone, Copy)]
enum Settled {
    Answered,
    Cancelled,
}

struct Pending {
    run: RunId,
    call_id: String,
    questions: Vec<Question>,
    reply: oneshot::Sender<Vec<String>>,
}

/// A question restored from a snapshot. It has no waiting tool; the session continues in a new run.
struct Restored {
    run: RunId,
    call_id: String,
    questions: Vec<Question>,
    state: RestoredState,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RestoredState {
    Open,
    Answered,
    Cancelled,
}

/// An answer to a restored question, ready to be told to the model.
pub(crate) struct RestoredAnswer {
    pub(crate) run: RunId,
    pub(crate) questions: Vec<Question>,
    pub(crate) answers: Vec<String>,
}

#[derive(Default)]
struct Inner {
    restored: HashMap<QuestionId, Restored>,
    next: u64,
    /// The run whose tools may ask. `None` while idle.
    run: Option<RunId>,
    closed: bool,
    pending: HashMap<QuestionId, Pending>,
    settled: HashMap<QuestionId, Settled>,
}

/// Pending-question registry shared by the session facade and the `ask` tool.
pub(crate) struct Questions {
    events: UnboundedSender<SessionEvent>,
    tracker: Arc<RunTracker>,
    inner: Mutex<Inner>,
}

impl Questions {
    pub(crate) fn new(events: UnboundedSender<SessionEvent>, tracker: Arc<RunTracker>) -> Self {
        Self {
            events,
            tracker,
            inner: Mutex::new(Inner::default()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|error| error.into_inner())
    }

    fn emit(&self, event: SessionEvent) {
        let _ = self.events.send(event);
    }

    fn pending_changed(&self, inner: &Inner, run: RunId) {
        let pending = inner.pending.values().filter(|pending| pending.run == run).count();
        self.tracker.questions_pending(run, pending);
    }

    fn settle(&self, inner: &Inner, id: QuestionId, run: RunId, outcome: QuestionOutcome) {
        self.emit(SessionEvent::QuestionResolved { run, id, outcome });
        self.pending_changed(inner, run);
    }

    /// Tools of `run` may now ask.
    pub(crate) fn begin_run(&self, run: RunId) {
        self.lock().run = Some(run);
    }

    /// The run is over. Any request still pending is cancelled.
    pub(crate) fn end_run(&self, run: RunId) {
        let mut inner = self.lock();
        if inner.run == Some(run) {
            inner.run = None;
        }
        self.cancel_locked(&mut inner, Some(run));
    }

    /// Cancels the pending requests of `run` immediately.
    pub(crate) fn cancel_run(&self, run: RunId) {
        let mut inner = self.lock();
        self.cancel_locked(&mut inner, Some(run));
    }

    /// Session closed: cancel everything and refuse new requests.
    pub(crate) fn close(&self) {
        let mut inner = self.lock();
        inner.closed = true;
        inner.run = None;
        self.cancel_locked(&mut inner, None);
    }

    fn cancel_locked(&self, inner: &mut Inner, run: Option<RunId>) {
        let mut ids: Vec<QuestionId> = inner
            .pending
            .iter()
            .filter(|(_, pending)| run.is_none_or(|expected| pending.run == expected))
            .map(|(id, _)| *id)
            .collect();
        ids.sort_unstable();
        for id in ids {
            if let Some(pending) = inner.pending.remove(&id) {
                inner.settled.insert(id, Settled::Cancelled);
                self.settle(inner, id, pending.run, QuestionOutcome::Cancelled);
            }
        }
    }

    /// Re-shows a question that was open when the snapshot was taken and announces it again.
    pub(crate) fn restore(&self, run: RunId, id: u64, call_id: String, questions: Vec<Question>) {
        let mut inner = self.lock();
        inner.next = inner.next.max(id);
        let id = QuestionId(id);
        self.emit(SessionEvent::QuestionAsked {
            run,
            id,
            call_id: call_id.clone(),
            questions: questions.clone(),
        });
        inner.restored.insert(
            id,
            Restored {
                run,
                call_id,
                questions,
                state: RestoredState::Open,
            },
        );
    }

    /// Open questions, live and restored, for the snapshot.
    pub(crate) fn pending_prompts(&self) -> Vec<PendingPrompt> {
        let inner = self.lock();
        let mut found: Vec<(u64, PendingPrompt)> = inner
            .pending
            .iter()
            .map(|(id, p)| {
                (
                    id.0,
                    PendingPrompt::Question {
                        run: p.run,
                        id: id.0,
                        call_id: p.call_id.clone(),
                        questions: p.questions.clone(),
                    },
                )
            })
            .chain(
                inner
                    .restored
                    .iter()
                    .filter(|(_, r)| r.state == RestoredState::Open)
                    .map(|(id, r)| {
                        (
                            id.0,
                            PendingPrompt::Question {
                                run: r.run,
                                id: id.0,
                                call_id: r.call_id.clone(),
                                questions: r.questions.clone(),
                            },
                        )
                    }),
            )
            .collect();
        found.sort_by_key(|(id, _)| *id);
        found.into_iter().map(|(_, prompt)| prompt).collect()
    }

    /// Answers a restored question. `Ok(None)` when `id` is not a restored one (use [`answer`](Self::answer)).
    pub(crate) fn answer_restored(
        &self,
        id: QuestionId,
        answers: &[String],
    ) -> Result<Option<RestoredAnswer>, QuestionError> {
        let mut inner = self.lock();
        let Some(restored) = inner.restored.get_mut(&id) else {
            return Ok(None);
        };
        match restored.state {
            RestoredState::Answered => return Err(QuestionError::AlreadyAnswered),
            RestoredState::Cancelled => return Err(QuestionError::Stale),
            RestoredState::Open => {}
        }
        let trimmed = validate(&restored.questions, answers)?;
        restored.state = RestoredState::Answered;
        let (run, questions) = (restored.run, restored.questions.clone());
        self.emit(SessionEvent::QuestionResolved {
            run,
            id,
            outcome: QuestionOutcome::Answered,
        });
        Ok(Some(RestoredAnswer {
            run,
            questions,
            answers: trimmed,
        }))
    }

    /// Cancels every still-open restored question; returns the runs they belonged to.
    pub(crate) fn cancel_restored(&self) -> Vec<RunId> {
        let mut inner = self.lock();
        let mut ids: Vec<QuestionId> = inner
            .restored
            .iter()
            .filter(|(_, r)| r.state == RestoredState::Open)
            .map(|(id, _)| *id)
            .collect();
        ids.sort_unstable();
        let mut runs = Vec::new();
        for id in ids {
            if let Some(r) = inner.restored.get_mut(&id) {
                r.state = RestoredState::Cancelled;
                runs.push(r.run);
                self.emit(SessionEvent::QuestionResolved {
                    run: r.run,
                    id,
                    outcome: QuestionOutcome::Cancelled,
                });
            }
        }
        runs
    }

    /// Applies the user's answers. The first valid reply wins.
    ///
    /// A wrong count, a blank answer, or an option that was not offered leaves the request pending.
    pub(crate) fn answer(&self, id: QuestionId, answers: Vec<String>) -> Result<(), QuestionError> {
        let mut inner = self.lock();
        classify(&inner, id)?;
        let trimmed = {
            let Some(pending) = inner.pending.get(&id) else {
                return Err(QuestionError::Stale);
            };
            validate(&pending.questions, &answers)?
        };
        let Some(pending) = inner.pending.remove(&id) else {
            return Err(QuestionError::Stale);
        };
        if pending.reply.send(trimmed).is_err() {
            inner.settled.insert(id, Settled::Cancelled);
            self.settle(&inner, id, pending.run, QuestionOutcome::Cancelled);
            return Err(QuestionError::Stale);
        }
        inner.settled.insert(id, Settled::Answered);
        self.settle(&inner, id, pending.run, QuestionOutcome::Answered);
        Ok(())
    }

    fn abandon(&self, id: QuestionId) {
        let mut inner = self.lock();
        if let Some(pending) = inner.pending.remove(&id) {
            inner.settled.insert(id, Settled::Cancelled);
            self.settle(&inner, id, pending.run, QuestionOutcome::Cancelled);
        }
    }

    fn open_request(
        &self,
        call_id: &str,
        questions: Vec<Question>,
    ) -> Option<(QuestionId, oneshot::Receiver<Vec<String>>)> {
        let mut inner = self.lock();
        if inner.closed {
            return None;
        }
        let run = inner.run?;
        inner.next += 1;
        let id = QuestionId(inner.next);
        let (reply, answer) = oneshot::channel();
        let event = SessionEvent::QuestionAsked {
            run,
            id,
            call_id: call_id.to_owned(),
            questions: questions.clone(),
        };
        if self.events.send(event).is_err() {
            return None;
        }
        inner.pending.insert(
            id,
            Pending {
                run,
                call_id: call_id.to_owned(),
                questions,
                reply,
            },
        );
        self.pending_changed(&inner, run);
        Some((id, answer))
    }
}

struct PendingGuard<'a> {
    questions: &'a Questions,
    id: QuestionId,
}

impl Drop for PendingGuard<'_> {
    fn drop(&mut self) {
        self.questions.abandon(self.id);
    }
}

#[async_trait]
impl AskResponder for Questions {
    async fn ask(&self, call: &ToolCtx, questions: Vec<Question>) -> AskAnswer {
        if call.cancel.is_cancelled() {
            return AskAnswer::Cancelled;
        }
        let Some((id, answer)) = self.open_request(&call.call_id, questions) else {
            return AskAnswer::Unavailable;
        };
        let _guard = PendingGuard { questions: self, id };
        tokio::select! {
            biased;
            () = call.cancel.cancelled() => AskAnswer::Cancelled,
            answer = answer => match answer {
                Ok(answers) => AskAnswer::Answered(answers),
                Err(_) => AskAnswer::Cancelled,
            },
        }
    }
}

fn classify(inner: &Inner, id: QuestionId) -> Result<(), QuestionError> {
    if id.0 == 0 || id.0 > inner.next {
        return Err(QuestionError::Unknown);
    }
    match inner.pending.get(&id) {
        Some(_) => Ok(()),
        None => Err(match inner.settled.get(&id) {
            Some(Settled::Answered) => QuestionError::AlreadyAnswered,
            _ => QuestionError::Stale,
        }),
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use mc_agent::Tool;
    use serde_json::json;
    use tokio::sync::mpsc;

    use super::*;

    #[test]
    fn parse_keeps_four_questions_and_rejects_a_fifth() {
        let ok = parse_questions(&json!({
            "q": [
                {"text": "Keep the old API as a deprecated wrapper?", "options": ["yes", "no"]},
                {"text": " What should the new name be? "}
            ]
        }))
        .unwrap();
        assert_eq!(ok[0].options, vec!["yes".to_owned(), "no".to_owned()]);
        assert_eq!(ok[1].text, "What should the new name be?");
        assert!(ok[1].options.is_empty());

        let err = parse_questions(&json!({
            "q": [
                {"text": "1"}, {"text": "2"}, {"text": "3"}, {"text": "4"}, {"text": "5"}
            ]
        }))
        .unwrap_err();
        assert!(err.contains("1 to 4"), "{err}");
        assert!(parse_questions(&json!({"q": []})).unwrap_err().contains("1 to 4"));
        assert!(
            parse_questions(&json!({"q": [{"text": "  "}]}))
                .unwrap_err()
                .contains("empty")
        );
    }

    #[test]
    fn answers_render_as_one_compact_line() {
        let line = format_answers(&["yes".into(), "keep wrapper".into()]);
        assert_eq!(line, "1: yes · 2: keep wrapper");
        assert!(!line.contains('\n'));
    }

    #[test]
    fn validate_rejects_count_blanks_and_unknown_options() {
        let questions = vec![
            Question {
                text: "Go?".into(),
                options: vec!["yes".into(), "no".into()],
            },
            Question {
                text: "Name?".into(),
                options: Vec::new(),
            },
        ];
        assert_eq!(
            validate(&questions, &["yes".into()]),
            Err(QuestionError::WrongCount { expected: 2, actual: 1 })
        );
        assert_eq!(
            validate(&questions, &["yes".into(), "  ".into()]),
            Err(QuestionError::Empty { index: 1 })
        );
        assert_eq!(
            validate(&questions, &["maybe".into(), "wrapper".into()]),
            Err(QuestionError::NotAnOption { index: 0 })
        );
        assert_eq!(
            validate(&questions, &[" yes ".into(), " keep wrapper ".into()]).unwrap(),
            vec!["yes".to_owned(), "keep wrapper".to_owned()]
        );
    }

    #[tokio::test]
    async fn ask_with_no_active_run_returns_immediately() {
        let (events, _rx) = mpsc::unbounded_channel();
        let tracker = Arc::new(RunTracker::new(events.clone()));
        let questions = Arc::new(Questions::new(events, tracker));
        let tool = AskTool::new(questions);
        let started = Instant::now();
        let result = Tool::execute(
            &tool,
            json!({"q": [{"text": "Ship it?", "options": ["yes", "no"]}]}),
            ToolCtx::detached("c1"),
        )
        .await;
        assert!(result.is_error, "{}", result.text);
        assert!(result.text.contains("could not be shown"), "{}", result.text);
        assert!(started.elapsed() < Duration::from_millis(500));
    }
}
