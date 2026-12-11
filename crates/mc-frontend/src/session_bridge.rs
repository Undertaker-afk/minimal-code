//! Live agent sessions: the shared Tokio runtime, opening a session, one
//! event pump per session, and clean shutdown.
//!
//! Threading follows `docs/frontend-integration.md` §8. Opening runs on the
//! runtime and is awaited without blocking the UI. `prompt`, `cancel` and
//! `respond_approval` (always "once") return at once. Each session's events go
//! through one pump on the UI thread, which applies whatever has arrived as one
//! batch and redraws once per batch. Sessions are shut down before the runtime.
//!
//! A chat opens its session with its first message, from the saved provider
//! settings ([`live_host`]). The hidden developer flag `--scripted` instead
//! opens one driven by a scripted provider in a fresh temporary folder, with no
//! network and no keys.

use std::future::Future;
use std::io;
use std::path::Path;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use gpui_kit::{AppContext as _, Context, Global};
use mc_agent::testing::{Script, ScriptedProvider};
use mc_runtime::{
    DesktopRuntime, DisplayRow, HostConfig, ModelRegistry, RuntimeSettings, Session, SessionEvent, SessionEvents,
    SessionHandle, SessionOptions, SessionOverrides, SessionSnapshotStore, SqliteChatStore, StopReason,
    UncommittedChange, UserInput,
};
use tempfile::TempDir;

use crate::App;
use crate::chat::{Chat, ChatId};
use crate::persistence;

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
pub(crate) fn runtime(cx: &mut gpui_kit::App) -> io::Result<&DesktopRuntime> {
    let sessions = cx.default_global::<Sessions>();
    if sessions.runtime.is_none() {
        sessions.runtime = Some(DesktopRuntime::start()?);
    }
    Ok(sessions.runtime.as_ref().expect("started above"))
}

/// Ends `session` in the background; its pump stops at `Closed`. The returned
/// task ends once the session's last snapshot is written.
pub fn shutdown(session: Session, cx: &mut gpui_kit::App) -> Option<impl Future<Output = ()> + use<>> {
    let sessions = cx.default_global::<Sessions>();
    let folder = sessions
        .open
        .iter()
        .position(|open| open.session.id() == session.id())
        .and_then(|index| sessions.open.remove(index).folder);
    let runtime = sessions.runtime.as_ref()?;
    let ending = runtime.handle().spawn(async move {
        session.shutdown().await;
        drop(folder);
    });
    Some(async move {
        let _ = ending.await;
    })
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
    /// Sends a message that already has its row. A chat without a session opens
    /// one from the saved settings first; demo runs send nothing.
    pub(crate) fn deliver(&mut self, id: ChatId, inputs: Vec<UserInput>, cx: &mut Context<Self>) {
        let settings_store = self.settings_store.clone();
        let effort = self.effort.read(cx).level;
        let Some(chat) = self.chats.get_mut(id) else { return };
        if chat.busy || inputs.is_empty() {
            return;
        }
        // A session keeps the effort it was opened with. For another one it
        // closes and resumes from the chat store, so only a stored, idle chat.
        let reopen = chat.effort != effort && chat.stored.is_some() && !chat.is_running();
        let mut ending = None;
        if let Some(session) = chat.session.clone() {
            if !reopen {
                return self.submit_inputs(id, session, inputs, cx);
            }
            chat.session = None;
            ending = shutdown(session, cx);
        }
        let Some(settings_store) = settings_store else { return };
        let Some(root) = chat.project_folder.clone() else {
            return self.session_notice(id, "Not sent: choose a project folder, then start a new chat.", cx);
        };
        chat.busy = true;
        let chat_store = self.chat_store.clone();
        let (stored, title) = (chat.stored.clone(), chat.title.clone());
        // The settings file, the keychain and the chat store block.
        let plan = cx.background_spawn(async move {
            // The old session's snapshot must be on disk before it is read.
            if let Some(ending) = ending {
                ending.await;
            }
            let mut config = live_host(&settings_store, &root)?;
            if let Some(value) = effort.value()
                && let Some(spec) = config.registry.models.get_mut(&config.model)
            {
                spec.effort = Some(value.into());
            }
            plan_session(config, chat_store, stored, &title)
        });
        cx.spawn(async move |this, cx| {
            let opened = match plan.await {
                Ok(plan) => this.update(cx, |this, cx| {
                    if let Some(chat) = this.chats.get_mut(id) {
                        chat.stored = plan.stored.clone();
                    }
                    runtime(cx)
                        .map(|runtime| plan.open(runtime))
                        .map_err(|error| error.to_string())
                }),
                Err(message) => Ok(Err(message)),
            };
            let Ok(opened) = opened else { return };
            let handle = match opened {
                Ok(open) => open.await,
                Err(message) => Err(message),
            };
            let _ = this.update(cx, |this, cx| {
                if let Some(chat) = this.chats.get_mut(id) {
                    chat.busy = false;
                }
                match handle {
                    Ok(handle) => {
                        // A chat deleted meanwhile gets its session shut down here.
                        this.attach_session(id, handle, None, cx);
                        if let Some(chat) = this.chats.get_mut(id) {
                            chat.effort = effort;
                            // The session this one replaces reported its end.
                            chat.view.closed = false;
                        }
                        if let Some(chat) = this.chats.get_mut(id)
                            && let Some(session) = chat.session.clone()
                        {
                            // Chosen before the session existed. Never send with a
                            // broader mode than the one shown.
                            match session.set_mode(chat.view.mode) {
                                Ok(()) => this.submit_inputs(id, session, inputs, cx),
                                Err(error) => this.session_notice(
                                    id,
                                    &format!("Not sent: the mode could not be set ({error})."),
                                    cx,
                                ),
                            }
                        }
                    }
                    Err(message) => this.session_failed(id, &message),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Reading attachments blocks, so the prompt is submitted in the background.
    fn submit_inputs(&mut self, id: ChatId, session: Session, inputs: Vec<UserInput>, cx: &mut Context<Self>) {
        self.session_task(id, cx, move || {
            session
                .submit(inputs)
                .map(|_| ())
                .map_err(|error| format!("Not sent: {error}"))
        });
    }

    /// Puts back every uncommitted change of the chat, newest first.
    pub(crate) fn undo_changes(&mut self, id: ChatId, cx: &mut Context<Self>) {
        let Some(chat) = self.chats.get(id) else { return };
        let (Some(session), false) = (chat.session.clone(), chat.busy || chat.is_running()) else {
            return;
        };
        let changes = chat.view.changes.clone();
        self.session_task(id, cx, move || undo_all(&session, &changes));
    }

    /// Continues a run that stopped early.
    pub(crate) fn resume_run(&mut self, id: ChatId, cx: &mut Context<Self>) {
        let Some(chat) = self.chats.get(id) else { return };
        let (Some(session), false) = (&chat.session, chat.busy || chat.is_running()) else {
            return;
        };
        if let Err(error) = session.continue_run() {
            self.session_notice(id, &format!("Could not resume: {error}"), cx);
        }
    }

    /// One blocking session call at a time per chat; a failure becomes a notice.
    fn session_task(
        &mut self,
        id: ChatId,
        cx: &mut Context<Self>,
        work: impl FnOnce() -> Result<(), String> + Send + 'static,
    ) {
        if let Some(chat) = self.chats.get_mut(id) {
            chat.busy = true;
        }
        let task = cx.background_spawn(async move { work() });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(chat) = this.chats.get_mut(id) {
                    chat.busy = false;
                }
                if let Err(message) = result {
                    this.session_notice(id, &message, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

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
        let text = format!("The session could not start: {error}");
        if let Some(chat) = self.chats.get_mut(id) {
            chat.view.rows.push(DisplayRow::Notice { run: 0, text });
        }
    }

    pub(crate) fn session_notice(&mut self, id: ChatId, text: &str, cx: &mut Context<Self>) {
        if let Some(chat) = self.chats.get_mut(id) {
            chat.view.rows.push(DisplayRow::Notice {
                run: 0,
                text: text.to_owned(),
            });
            cx.notify();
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
            drop(shutdown(session, cx));
            return;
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
        let needs_scroll = self.chats.active_id() == Some(id)
            && batch.iter().any(|event| {
                matches!(
                    event,
                    SessionEvent::ApprovalRequested(..) | SessionEvent::QuestionAsked { .. }
                )
            });
        let Some(chat) = self.chats.get_mut(id) else { return };
        chat.apply_all(batch);
        // A steering message that came too late for its run is not lost silently.
        for text in std::mem::take(&mut chat.view.undelivered) {
            chat.view.rows.push(DisplayRow::Notice {
                run: 0,
                text: format!("The run ended before this message arrived. Send it again: {text}"),
            });
        }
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
        if needs_scroll {
            self.scroll_to_latest(cx);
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

const NOT_SET_UP: &str = "set the provider URL, key and model in Settings first.";
const NO_KEY: &str = "save an API key for this provider in Settings first.";

/// The host for a chat in `root`, from the saved provider connection.
///
/// File edits stay inside `root` and can be undone while the session is open.
///
/// It needs a saved URL and a saved key: without them the backend would fall
/// back to environment variables, and could send an unrelated key to this URL.
/// Every command asks first.
fn live_host(settings_store: &RuntimeSettings, root: &Path) -> Result<HostConfig, String> {
    let settings = settings_store.load().map_err(|error| error.to_string())?;
    let (Some(provider), Some(model)) = (&settings.general.default_provider, &settings.general.default_model) else {
        return Err(NOT_SET_UP.into());
    };
    let definition = settings.providers.get(provider).ok_or(NOT_SET_UP)?;
    if definition.base_url.is_none() {
        return Err(NOT_SET_UP.into());
    }
    if definition.api_key.is_none()
        || settings_store
            .provider_api_key(provider)
            .map_err(|error| error.to_string())?
            .is_none()
    {
        return Err(NO_KEY.into());
    }
    // JSON strings are valid TOML strings, so no id can break out of its quotes.
    let quoted = |text: &str| serde_json::Value::from(text).to_string();
    let registry = ModelRegistry::from_toml_str(&format!(
        "[models.{}]\nprovider = {}\n",
        quoted(model),
        quoted(provider)
    ))
    .map_err(|error| error.to_string())?;
    let overrides = SessionOverrides {
        model: Some(model.clone()),
        provider: Some(provider.clone()),
        ..Default::default()
    };
    let mut config = settings_store
        .host_config(root, registry, &overrides)
        .map_err(|error| error.to_string())?;
    config.approve_commands = true;
    config.run_commands.clear();
    config.project_grants = None;
    config.allow_write = true;
    Ok(config)
}

/// How a chat's session starts: new, or resumed from its stored snapshot.
struct Plan {
    config: HostConfig,
    store: Option<Arc<SqliteChatStore>>,
    stored: Option<String>,
    resume: bool,
    /// The model chosen in Settings; a resumed chat may remember another one.
    model: String,
}

fn plan_session(
    mut config: HostConfig,
    store: Option<Arc<SqliteChatStore>>,
    stored: Option<String>,
    title: &str,
) -> Result<Plan, String> {
    let model = config.model.clone();
    let mut resume = false;
    let stored = match (&store, stored) {
        (None, _) => None,
        (Some(store), None) => Some(persistence::create(store, title, &model, &config.root)?),
        (Some(store), Some(id)) => {
            if let Some(reopened) = store.reopen(&id).map_err(|error| error.to_string())? {
                resume = true;
                // Resuming needs the old model's entry; the chat then moves to the chosen one.
                if let Some(spec) = config.registry.models.get(&model).cloned() {
                    config.registry.models.entry(reopened.snapshot.model).or_insert(spec);
                }
            }
            Some(id)
        }
    };
    Ok(Plan {
        config,
        store,
        stored,
        resume,
        model,
    })
}

impl Plan {
    fn open(self, runtime: &DesktopRuntime) -> impl Future<Output = Result<SessionHandle, String>> + use<> {
        let tokio = runtime.handle().clone();
        let snapshots = self.store.map(|store| store as Arc<dyn SessionSnapshotStore>);
        let (resumed, opened) = match (snapshots, &self.stored) {
            (Some(snapshots), Some(id)) if self.resume => {
                let resumed = SessionHandle::resume_from_store(runtime, self.config, snapshots, id.clone());
                (Some(resumed), None)
            }
            (store, id) => {
                let options = SessionOptions {
                    id: id.clone(),
                    store,
                    ..Default::default()
                };
                (None, Some(SessionHandle::open(runtime, self.config, options)))
            }
        };
        let model = self.model;
        async move {
            if let Some(opened) = opened {
                return opened.await;
            }
            let Some(resumed) = resumed else {
                return Err("nothing to open".into());
            };
            let handle = resumed.await.map_err(|error| error.to_string())?;
            let session = handle.session().clone();
            if session.info().model != model {
                tokio
                    .spawn(async move { session.set_model(&model).await })
                    .await
                    .map_err(|error| error.to_string())?
                    .map_err(|error| error.to_string())?;
            }
            Ok(handle)
        }
    }
}

/// Undoes `changes` from the newest to the oldest and stops at the first
/// failure, such as a file that was edited by hand since.
fn undo_all(session: &Session, changes: &[UncommittedChange]) -> Result<(), String> {
    for change in changes.iter().rev() {
        let path = change.new_path.as_deref().or(change.old_path.as_deref());
        session
            .undo_path(&change.call_id, path.unwrap_or_default())
            .map_err(|error| format!("Undo stopped: {error}"))?;
    }
    Ok(())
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

    use mc_agent::testing::{Script, ScriptedProvider};
    use mc_runtime::{CredentialStore, Paths, RuntimeSettings, SecretString, StopReason};
    use mc_settings::MemoryCredentialBackend;

    use super::{
        NO_KEY, NOT_SET_UP, SCRIPTED_COMMAND, SCRIPTED_FILE, live_host, plan_session, scripted_folder, scripted_host,
        undo_all,
    };
    use crate::chat::Chat;
    use crate::settings::save_connection_for_test;

    #[test]
    fn a_live_host_needs_a_saved_url_and_key_and_asks_before_commands() {
        let dir = tempfile::tempdir().unwrap();
        let credentials = CredentialStore::new(Arc::new(MemoryCredentialBackend::default()));
        let paths = Paths::app_dirs(dir.path().join("data"), dir.path().join("config"));
        let store = RuntimeSettings::new(paths, credentials);
        let error = |store: &RuntimeSettings| live_host(store, dir.path()).err();

        assert_eq!(error(&store).as_deref(), Some(NOT_SET_UP));
        save_connection_for_test(&store, "", "some/model.v1", None);
        assert_eq!(error(&store).as_deref(), Some(NOT_SET_UP));
        save_connection_for_test(&store, "https://provider.example/v1", "some/model.v1", None);
        assert_eq!(error(&store).as_deref(), Some(NO_KEY));

        let key = Some(SecretString::new("sk-test"));
        save_connection_for_test(&store, "https://provider.example/v1", "some/model.v1", key);
        let config = live_host(&store, dir.path()).unwrap();
        assert_eq!(config.model, "some/model.v1");
        assert!(config.approve_commands && config.allow_write);
        assert!(config.run_commands.is_empty() && config.project_grants.is_none());
    }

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
        let deadline = Instant::now() + Duration::from_secs(240);
        loop {
            if let Poll::Ready(value) = future.as_mut().poll(&mut context) {
                return value;
            }
            assert!(Instant::now() < deadline, "timed out");
            thread::park_timeout(Duration::from_millis(50));
        }
    }

    /// The real path against a real provider: saved settings, host, session, a
    /// file read and a reply. Run with `MC_LIVE_URL`, `MC_LIVE_KEY` and
    /// `MC_LIVE_MODEL` set and `-- --ignored`. Nothing touches the user profile.
    #[test]
    #[ignore = "needs a real provider"]
    fn a_live_provider_answers_through_the_saved_settings() {
        let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"));
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("secret.txt"),
            "The codeword is PAPAYA-7.
",
        )
        .unwrap();
        let credentials = CredentialStore::new(Arc::new(MemoryCredentialBackend::default()));
        let paths = Paths::app_dirs(dir.path().join("data"), dir.path().join("config"));
        let store = RuntimeSettings::new(paths, credentials);
        let key = Some(SecretString::new(var("MC_LIVE_KEY")));
        save_connection_for_test(&store, &var("MC_LIVE_URL"), &var("MC_LIVE_MODEL"), key);

        let runtime = DesktopRuntime::start().unwrap();
        let config = live_host(&store, dir.path()).unwrap();
        let mut handle = drive(SessionHandle::open(&runtime, config, SessionOptions::default())).expect("open");
        let mut chat = Chat::titled("live");
        chat.push_prompt("codeword", Vec::new());
        handle
            .session()
            .prompt("Read the file secret.txt and reply with the codeword in it.")
            .unwrap();
        run_until_finished(&mut handle, &mut chat, ApprovalDecision::Deny);
        for row in &chat.view.rows {
            println!("{row:?}");
        }
        assert_eq!(outcome(&chat), Some(&FinishReason::Done));
        assert!(
            chat.view
                .rows
                .iter()
                .any(|row| matches!(row, DisplayRow::Assistant { text, .. } if text.contains("PAPAYA-7")))
        );

        // An edit by the real model shows up as a change, and Undo reverts it.
        let before = std::fs::read(dir.path().join("secret.txt")).unwrap();
        chat.push_prompt("change", Vec::new());
        handle
            .session()
            .prompt("Change the codeword in secret.txt to MANGO-3. Do not run commands.")
            .unwrap();
        run_until_finished(&mut handle, &mut chat, ApprovalDecision::Deny);
        let edited = std::fs::read_to_string(dir.path().join("secret.txt")).unwrap();
        assert!(edited.contains("MANGO-3"), "{edited}");
        assert_eq!(chat.changes.len(), 1);
        undo_all(handle.session(), &chat.view.changes.clone()).unwrap();
        assert_eq!(std::fs::read(dir.path().join("secret.txt")).unwrap(), before);
        println!("edit and undo confirmed");
        let (done, _) = handle.shutdown_on(&runtime);
        drive(done);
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

        // Undo puts the file back and empties the change list.
        undo_all(handle.session(), &chat.view.changes.clone()).unwrap();
        for event in handle.drain() {
            chat.apply(&event);
        }
        let body = std::fs::read_to_string(folder.path().join(SCRIPTED_FILE)).unwrap();
        assert_eq!(body.replace("\r\n", "\n"), "alpha\n");
        assert!(chat.changes.is_empty());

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
    fn a_question_pauses_the_run_until_every_part_is_answered() {
        use crate::question_view::Answer;
        let runtime = DesktopRuntime::start().unwrap();
        let folder = scripted_folder().unwrap();
        let mut config = scripted_host(folder.path());
        let asked = r#"{"q":[{"text":"Which one?","options":["left","right"]},{"text":"What name?"}]}"#;
        let provider = ScriptedProvider::new(vec![
            Script::new()
                .call("ask1", "ask", asked)
                .stop(StopReason::ToolUse)
                .build(),
            Script::new().text("Thanks.").stop(StopReason::EndTurn).build(),
        ]);
        config.providers = Arc::new(move |_| Ok(provider.clone()));
        let open = SessionHandle::open(&runtime, config, SessionOptions::default());
        let mut handle = drive(open).expect("open");
        let mut chat = Chat::titled("question");
        handle.session().prompt("Ask me").unwrap();
        while chat.pending_question().is_none() {
            let event = drive(std::future::poll_fn(|cx| handle.poll_event(cx))).unwrap();
            chat.apply(&event);
        }
        assert!(chat.is_running() && chat.live().is_none());

        assert_eq!(chat.take_answer("middle"), Some(Answer::NotAnOption));
        assert_eq!(chat.take_answer("right"), Some(Answer::Next));
        let Some(Answer::Complete(id, answers)) = chat.take_answer("parser") else {
            panic!("both questions are answered");
        };
        assert_eq!(answers, ["right", "parser"]);
        handle.session().answer_question(id, answers).unwrap();
        run_until_finished(&mut handle, &mut chat, ApprovalDecision::Deny);
        assert_eq!(outcome(&chat), Some(&FinishReason::Done));
        assert!(chat.pending_question().is_none());
        let (done, _) = handle.shutdown_on(&runtime);
        drive(done);
    }

    #[test]
    fn a_stored_chat_survives_a_restart_and_continues_with_its_changes() {
        let runtime = DesktopRuntime::start().unwrap();
        let folder = scripted_folder().unwrap();
        let store = Arc::new(mc_runtime::SqliteChatStore::open_in_memory().unwrap());
        let plan = plan_session(
            scripted_host(folder.path()),
            Some(store.clone()),
            None,
            "Update the note",
        )
        .unwrap();
        let stored = plan.stored.clone();
        assert!(stored.is_some() && !plan.resume);
        let mut handle = drive(plan.open(&runtime)).expect("open");
        let mut chat = Chat::titled("Update the note");
        handle.session().prompt("Update the note").unwrap();
        run_until_finished(&mut handle, &mut chat, ApprovalDecision::Allow);
        let (done, _) = handle.shutdown_on(&runtime);
        drive(done);

        // What the next start of the app sees.
        let mut chats = crate::persistence::load(&store).unwrap();
        assert_eq!(chats.len(), 1);
        let loaded = chats.remove(0);
        assert_eq!(
            (loaded.stored.clone(), loaded.title.as_str()),
            (stored.clone(), "Update the note")
        );
        assert_eq!(loaded.project_folder.as_deref(), Some(folder.path()));
        assert!(
            loaded
                .view
                .rows
                .iter()
                .any(|row| matches!(row, DisplayRow::Assistant { .. }))
        );
        assert_eq!(loaded.changes.len(), 1);

        // Resumed, even when Settings now name another model, and Undo still works.
        let mut config = scripted_host(folder.path());
        let spec = config.registry.models.remove("scripted").unwrap();
        config.registry.models.insert("newer".into(), spec);
        config.model = "newer".into();
        let plan = plan_session(config, Some(store), stored, "Update the note").unwrap();
        assert!(plan.resume);
        let mut handle = drive(plan.open(&runtime)).expect("resume");
        assert_eq!(handle.session().info().model, "newer");
        let mut resumed = Chat::titled("resumed");
        resumed.apply_all(&handle.drain());
        undo_all(handle.session(), &loaded.view.changes).unwrap();
        let body = std::fs::read_to_string(folder.path().join(SCRIPTED_FILE)).unwrap();
        assert_eq!(body.replace("\r\n", "\n"), "alpha\n");
        let (done, _) = handle.shutdown_on(&runtime);
        drive(done);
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
