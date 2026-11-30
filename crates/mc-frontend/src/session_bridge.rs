//! Live agent sessions: the shared Tokio runtime, opening a session, one
//! event pump per session, and clean shutdown.
//!
//! Threading follows `docs/frontend-integration.md` §8. Opening runs on the
//! runtime and is awaited without blocking the UI. `prompt`, `cancel` and
//! `respond_approval` (always "once") return at once. Each session's events go
//! through one pump on the UI thread, which applies whatever has arrived as one
//! batch and redraws once per batch. Sessions are shut down before the runtime.
//!
//! The only session so far is the hidden developer flag `--scripted`: a real
//! session driven by a scripted provider in a fresh temporary folder, with no
//! network and no keys.

use std::io;
use std::path::Path;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use gpui_kit::{Context, Global};
use mc_agent::testing::{Script, ScriptedProvider};
use mc_runtime::{
    DesktopRuntime, DisplayRow, HostConfig, ModelRegistry, Session, SessionEvent, SessionEvents, SessionHandle,
    SessionOptions, StopReason,
};
use tempfile::TempDir;

use crate::App;
use crate::chat::{Chat, ChatId};

/// How long closing the app waits for its sessions to finish.
const QUIT_LIMIT: Duration = Duration::from_secs(3);

/// The runtime and every open session. A global, so sessions outlive the
/// window and closing the app can end them before the runtime.
#[derive(Default)]
pub struct Sessions {
    runtime: Option<DesktopRuntime>,
    open: Vec<Open>,
}

impl Global for Sessions {}

struct Open {
    session: Session,
    /// Removed once the session has shut down.
    folder: Option<TempDir>,
}

/// The runtime, started with the first session.
fn runtime(cx: &mut gpui_kit::App) -> io::Result<&DesktopRuntime> {
    let sessions = cx.default_global::<Sessions>();
    if sessions.runtime.is_none() {
        sessions.runtime = Some(DesktopRuntime::start()?);
    }
    Ok(sessions.runtime.as_ref().expect("started above"))
}

/// Ends `session` in the background; its pump stops at `Closed`.
pub fn shutdown(session: Session, cx: &mut gpui_kit::App) {
    let sessions = cx.default_global::<Sessions>();
    let folder = sessions
        .open
        .iter()
        .position(|open| open.session.id() == session.id())
        .and_then(|index| sessions.open.remove(index).folder);
    if let Some(runtime) = &sessions.runtime {
        runtime.handle().spawn(async move {
            session.shutdown().await;
            drop(folder);
        });
    }
}

/// Closing the app: every session shuts down, bounded by [`QUIT_LIMIT`], and
/// only then the runtime. Blocks, but the window is already gone.
pub fn shutdown_all(cx: &mut gpui_kit::App) {
    let Sessions { runtime, open } = std::mem::take(cx.default_global::<Sessions>());
    let Some(runtime) = runtime else { return };
    let (done, finished) = mpsc::channel();
    let count = open.len();
    for Open { session, folder } in open {
        let done = done.clone();
        runtime.handle().spawn(async move {
            session.shutdown().await;
            drop(folder);
            let _ = done.send(());
        });
    }
    let deadline = Instant::now() + QUIT_LIMIT;
    for _ in 0..count {
        if finished
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .is_err()
        {
            break;
        }
    }
    drop(runtime);
}

impl App {
    /// `--scripted`: a chat with a real session in a fresh temporary folder.
    pub(crate) fn open_scripted_chat(&mut self, cx: &mut Context<Self>) {
        let mut chat = Chat::titled("Scripted session");
        let opened = scripted_folder().and_then(|folder| {
            chat.project_folder = Some(folder.path().to_path_buf());
            let config = scripted_host(folder.path());
            let open = SessionHandle::open(runtime(cx)?, config, SessionOptions::default());
            Ok((folder, open))
        });
        self.chats.push(chat);
        let Some(id) = self.chats.active_id() else { return };
        let (folder, open) = match opened {
            Ok(opened) => opened,
            Err(error) => return self.session_failed(id, &error.to_string()),
        };
        cx.spawn(async move |this, cx| {
            let handle = open.await;
            let _ = this.update(cx, |this, cx| match handle {
                Ok(handle) => this.attach_session(id, handle, Some(folder), cx),
                Err(error) => this.session_failed(id, &error),
            });
        })
        .detach();
    }

    fn session_failed(&mut self, id: ChatId, error: &str) {
        if let Some(chat) = self.chats.get_mut(id) {
            chat.view.rows.push(DisplayRow::Notice {
                run: 0,
                text: format!("The session could not start: {error}"),
            });
        }
    }

    fn attach_session(&mut self, id: ChatId, handle: SessionHandle, folder: Option<TempDir>, cx: &mut Context<Self>) {
        let (session, events) = handle.into_parts();
        cx.default_global::<Sessions>().open.push(Open {
            session: session.clone(),
            folder,
        });
        let Some(chat) = self.chats.get_mut(id) else {
            // Deleted while it opened.
            return shutdown(session, cx);
        };
        chat.session = Some(session);
        self.pump(id, events, cx);
        cx.notify();
    }

    /// One task per session: wait for an event, take everything else that has
    /// arrived, apply it all and redraw once.
    fn pump(&mut self, id: ChatId, mut events: SessionEvents, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            while let Some(first) = std::future::poll_fn(|waker| events.poll_recv(waker)).await {
                let mut batch = vec![first];
                batch.extend(events.drain());
                let closed = batch.iter().any(|event| matches!(event, SessionEvent::Closed));
                if this.update(cx, |this, cx| this.apply_events(id, &batch, cx)).is_err() || closed {
                    break;
                }
            }
        })
        .detach();
    }

    fn apply_events(&mut self, id: ChatId, batch: &[SessionEvent], cx: &mut Context<Self>) {
        let Some(chat) = self.chats.get_mut(id) else { return };
        chat.apply_all(batch);
        if batch
            .iter()
            .any(|event| matches!(event, SessionEvent::ChangesUpdated { .. }))
            && let Some(panel) = &chat.changes_panel
        {
            if chat.changes.is_empty() {
                chat.changes_panel = None;
            } else {
                panel.set_files(&chat.changes, cx);
            }
        }
        cx.notify();
    }

    /// Deleting a chat ends its session first.
    pub(crate) fn end_session(&mut self, id: ChatId, cx: &mut Context<Self>) {
        if let Some(session) = self.chats.get_mut(id).and_then(|chat| chat.session.take()) {
            shutdown(session, cx);
        }
    }
}

/// The note the scripted session reads and rewrites.
pub const SCRIPTED_FILE: &str = "notes.txt";
/// Harmless and the same under PowerShell, cmd and sh.
pub const SCRIPTED_COMMAND: &str = "echo scripted-ok";
const SCRIPTED_MODEL: &str = "scripted";

/// A fresh temporary folder with the note in it; never a folder of the user's.
fn scripted_folder() -> io::Result<TempDir> {
    let folder = tempfile::Builder::new().prefix("mc-scripted-").tempdir()?;
    std::fs::write(folder.path().join(SCRIPTED_FILE), "alpha\n")?;
    Ok(folder)
}

/// A host whose only provider plays [`scripts`]. Commands ask first; writes
/// stay inside `root`.
fn scripted_host(root: &Path) -> HostConfig {
    let registry = ModelRegistry::from_toml_str(&format!("[models.{SCRIPTED_MODEL}]\nprovider = \"scripted\"\n"))
        .expect("valid scripted registry");
    let mut config = HostConfig::new(root, registry, SCRIPTED_MODEL);
    config.bare = true;
    config.approve_commands = true;
    let provider = ScriptedProvider::new(scripts().into_iter().map(Script::build).collect());
    config.providers = Arc::new(move |_| Ok(provider.clone()));
    config
}

/// One answer per model request. The first prompt reads the note, runs a
/// command after approval, rewrites the note and streams a reply. The second
/// prompt streams and then waits until Stop. Later prompts end with an error.
fn scripts() -> Vec<Script> {
    let mut reply = Script::new();
    for word in "Done. The check printed scripted-ok and notes.txt now has a second line.".split_inclusive(' ') {
        reply = reply.text(word).delay(Duration::from_millis(40));
    }
    vec![
        Script::new()
            .text("I'll read the note first.")
            .call("read1", "read", &format!(r#"{{"path":"{SCRIPTED_FILE}"}}"#))
            .stop(StopReason::ToolUse),
        Script::new()
            .text("Now a quick check.")
            .call("run1", "run", &format!(r#"{{"cmd":"{SCRIPTED_COMMAND}"}}"#))
            .stop(StopReason::ToolUse),
        Script::new()
            .text("Updating the note.")
            .call(
                "write1",
                "write",
                &format!(r#"{{"path":"{SCRIPTED_FILE}","content":"alpha\nbeta\n"}}"#),
            )
            .stop(StopReason::ToolUse),
        reply.stop(StopReason::EndTurn),
        Script::new()
            .text("This step takes a while. ")
            .delay(Duration::from_millis(200))
            .text("Press Stop to end it.")
            .hang(),
    ]
}

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::pin::pin;
    use std::sync::Arc;
    use std::task::{Context, Poll, Wake, Waker};
    use std::thread;
    use std::time::{Duration, Instant};

    use mc_runtime::{
        AgentEvent, ApprovalDecision, ApprovalOutcome, DesktopRuntime, DisplayRow, FinishReason, SessionEvent,
        SessionHandle, SessionOptions, ToolRowState,
    };

    use super::{SCRIPTED_COMMAND, SCRIPTED_FILE, scripted_folder, scripted_host};
    use crate::chat::Chat;

    struct ThreadWake(thread::Thread);

    impl Wake for ThreadWake {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }

    /// Polls `future` on this thread, as GPUI's executor would: outside Tokio.
    fn drive<T>(future: impl Future<Output = T>) -> T {
        let mut future = pin!(future);
        let waker = Waker::from(Arc::new(ThreadWake(thread::current())));
        let mut context = Context::from_waker(&waker);
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            if let Poll::Ready(value) = future.as_mut().poll(&mut context) {
                return value;
            }
            assert!(Instant::now() < deadline, "timed out");
            thread::park_timeout(Duration::from_millis(50));
        }
    }

    /// Feeds events into `chat` in batches like the pump, answering the first
    /// approval with `decision` and stopping at the run's end.
    fn run_until_finished(handle: &mut SessionHandle, chat: &mut Chat, decision: ApprovalDecision) -> usize {
        let mut deltas = 0;
        loop {
            let first = drive(std::future::poll_fn(|cx| handle.poll_event(cx))).expect("stream stays open");
            let mut batch = vec![first];
            batch.extend(handle.drain());
            chat.apply_all(&batch);
            for event in &batch {
                match event {
                    SessionEvent::ApprovalRequested(request) => {
                        assert_eq!(request.command, SCRIPTED_COMMAND);
                        handle
                            .session()
                            .respond_approval(request.run, request.id, decision)
                            .unwrap();
                    }
                    SessionEvent::Agent {
                        event: AgentEvent::TextDelta(_),
                        ..
                    } => deltas += 1,
                    SessionEvent::Agent {
                        event: AgentEvent::Finished(_),
                        ..
                    } => return deltas,
                    _ => {}
                }
            }
        }
    }

    fn outcome(chat: &Chat) -> Option<&FinishReason> {
        chat.view.rows.iter().rev().find_map(|row| match row {
            DisplayRow::Outcome { reason, .. } => Some(reason),
            _ => None,
        })
    }

    #[test]
    fn a_scripted_session_streams_asks_edits_stops_and_shuts_down() {
        let runtime = DesktopRuntime::start().unwrap();
        let folder = scripted_folder().unwrap();
        let open = SessionHandle::open(&runtime, scripted_host(folder.path()), SessionOptions::default());
        let mut handle = drive(open).expect("open");
        let mut chat = Chat::titled("scripted");

        chat.push_prompt("Update the note", Vec::new());
        handle.session().prompt("Update the note").unwrap();
        let deltas = run_until_finished(&mut handle, &mut chat, ApprovalDecision::Allow);
        assert!(deltas > 10, "the reply streams in pieces: {deltas}");
        assert_eq!(outcome(&chat), Some(&FinishReason::Done));
        let approval = chat.view.approval(1).unwrap();
        assert_eq!(approval.outcome, Some(ApprovalOutcome::Allowed));
        let run = chat.view.tool(&approval.call_id).unwrap();
        assert_eq!((run.state, run.exit_code), (ToolRowState::Succeeded, Some(0)));
        assert!(run.output.starts_with("exit 0"), "{}", run.output);
        let body = std::fs::read_to_string(folder.path().join(SCRIPTED_FILE)).unwrap();
        assert_eq!(body.replace("\r\n", "\n"), "alpha\nbeta\n");
        let files: Vec<_> = chat
            .changes
            .iter()
            .map(|file| (file.preview.path().to_string(), file.added))
            .collect();
        assert_eq!(files, [(SCRIPTED_FILE.to_owned(), 1)]);
        assert!(!chat.is_running());

        // The second prompt waits until Stop.
        chat.push_prompt("Keep going", Vec::new());
        handle.session().prompt("Keep going").unwrap();
        while !chat.is_running()
            || !chat
                .view
                .rows
                .iter()
                .any(|row| matches!(row, DisplayRow::Assistant { text, .. } if text.contains("Press Stop")))
        {
            let event = drive(std::future::poll_fn(|cx| handle.poll_event(cx))).unwrap();
            chat.apply(&event);
        }
        assert!(handle.session().cancel());
        run_until_finished(&mut handle, &mut chat, ApprovalDecision::Deny);
        assert_eq!(outcome(&chat), Some(&FinishReason::Interrupted));

        let (done, mut events) = handle.shutdown_on(&runtime);
        drive(done);
        let rest = events.drain();
        chat.apply_all(&rest);
        assert!(rest.iter().any(|event| matches!(event, SessionEvent::Closed)));
        assert!(chat.view.closed);
    }

    #[test]
    fn a_denied_command_does_not_run() {
        let runtime = DesktopRuntime::start().unwrap();
        let folder = scripted_folder().unwrap();
        let open = SessionHandle::open(&runtime, scripted_host(folder.path()), SessionOptions::default());
        let mut handle = drive(open).expect("open");
        let mut chat = Chat::titled("scripted");
        handle.session().prompt("Update the note").unwrap();
        run_until_finished(&mut handle, &mut chat, ApprovalDecision::Deny);

        let approval = chat.view.approval(1).unwrap();
        assert_eq!(approval.outcome, Some(ApprovalOutcome::Denied));
        let run = chat.view.tool(&approval.call_id).unwrap();
        assert_eq!(run.exit_code, None);
        assert!(run.is_error && !run.output.contains("scripted-ok"), "{}", run.output);
        let (done, _) = handle.shutdown_on(&runtime);
        drive(done);
    }
}
