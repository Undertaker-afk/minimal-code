//! The chats of this session. They live in memory only.
//!
//! A chat's transcript is the backend's own projection: `mc_runtime::ChatView`,
//! folded from session events by `mc_runtime::apply`. Mock chats are event
//! lists replayed the same way. Only UI state is kept beside it.

use crate::changes::ChangedFile;
use crate::effort::Effort;
use crate::run::{ToolKind, is_running, split_path, summary};
use mc_runtime::{
    AgentEvent, ApprovalDecision, ApprovalId, ApprovalKind, ApprovalOutcome, ApprovalPrompt, ChatView, DisplayRow,
    FinishReason, Mode, NetworkAnswer, NetworkTarget, ResultOrigin, RunState, RunSummary, Session, SessionEvent,
    UserKind,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Debug, Default, PartialEq)]
pub struct Draft {
    pub text: String,
    pub attachments: Vec<PathBuf>,
    /// Pasted pictures. They have no file, so their data is kept here.
    pub images: Vec<gpui_kit::Image>,
}

impl Draft {
    pub fn add_files(&mut self, picked: Vec<PathBuf>) {
        for path in picked {
            if !self.attachments.contains(&path) {
                self.attachments.push(path);
            }
        }
    }

    pub fn add_image(&mut self, image: gpui_kit::Image) {
        if !self.images.contains(&image) {
            self.images.push(image);
        }
    }
}

/// What the sidebar reports about a chat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatStatus {
    WaitingForApproval,
    Running,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ChatId(pub usize);

/// What the agent is doing right now in a running chat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Live {
    /// The tool row at this position of the chat's rows.
    Tool(usize),
    /// No tool runs and no text streams: the model is thinking.
    Thinking,
}

pub struct Chat {
    id: ChatId,
    pub draft: Draft,
    pub project_folder: Option<PathBuf>,
    pub title: String,
    /// The transcript as the backend projects it.
    pub view: ChatView,
    /// Names of the files sent with a user row, by row position.
    pub files: HashMap<usize, Vec<String>>,
    /// When the run of an outcome row ended, by row position.
    pub ended: HashMap<usize, SystemTime>,
    /// `view.changes` as diff previews, one per file; rebuilt on each `ChangesUpdated`.
    pub changes: Vec<ChangedFile>,
    /// The review panel of these changes, while it is open.
    pub changes_panel: Option<crate::changes_view::ChangesPanel>,
    /// Tool rows, by call id, that show their details.
    pub expanded_tools: HashSet<String>,
    pub expanded_tool_groups: HashSet<String>,
    /// Long own messages, by row position, that show all their lines.
    pub expanded_messages: HashSet<usize>,
    /// Shown in the "Pinned" group instead of its project's.
    pub pinned: bool,
    /// The live backend session, if the chat has one; mock chats have none.
    pub session: Option<Session>,
    /// The effort the session was opened with.
    pub effort: Effort,
    /// A session call is under way (opening, sending or undoing); sending waits.
    pub busy: bool,
    /// The chat's id in the chat store, once it has one.
    pub stored: Option<String>,
    /// Answers given so far to a request with several questions.
    pub answers: Option<(mc_runtime::QuestionId, Vec<String>)>,
    /// Approvals that ask for network access instead of a command, with their
    /// destination. The transcript's prompt does not carry the kind.
    pub network: HashMap<ApprovalId, NetworkTarget>,
    /// When the chat was created or got its newest row.
    pub updated: SystemTime,
}

impl Chat {
    /// Creates an empty chat from the first line of its title.
    pub fn titled(title: &str) -> Self {
        Self {
            id: ChatId(0),
            title: title.lines().next().unwrap_or_default().trim().to_owned(),
            draft: Draft::default(),
            project_folder: None,
            view: ChatView::new(String::new()),
            files: HashMap::new(),
            ended: HashMap::new(),
            changes: Vec::new(),
            changes_panel: None,
            expanded_tools: HashSet::new(),
            expanded_tool_groups: HashSet::new(),
            expanded_messages: HashSet::new(),
            pinned: false,
            updated: SystemTime::now(),
            session: None,
            effort: Effort::default(),
            busy: false,
            stored: None,
            answers: None,
            network: HashMap::new(),
        }
    }

    pub fn id(&self) -> ChatId {
        self.id
    }

    pub fn sidebar_title(&self) -> String {
        title_from(&self.title).to_string()
    }

    /// The user's own message. The session does not echo prompts, so the host adds them.
    pub fn push_prompt(&mut self, text: &str, files: Vec<String>) {
        if !files.is_empty() {
            self.files.insert(self.view.rows.len(), files);
        }
        // Unlike `ChatView::push_prompt`, a message of files only gets its row too.
        self.view.rows.push(DisplayRow::User {
            text: text.to_owned(),
            kind: UserKind::Prompt,
        });
        self.updated = SystemTime::now();
    }

    /// Folds one session event into the transcript.
    pub fn apply(&mut self, event: &SessionEvent) {
        let before = self.view.rows.len();
        mc_runtime::apply(&mut self.view, event);
        if let SessionEvent::ApprovalRequested(request) = event
            && let ApprovalKind::Network(target) = &request.kind
        {
            self.network.insert(request.id, target.clone());
        }
        if let SessionEvent::ChatTitled { title, .. } = event
            && !title.is_empty()
        {
            self.title = title_from(title).to_owned();
        }
        if matches!(event, SessionEvent::ChangesUpdated { .. }) {
            self.changes = crate::changes::from_backend(&self.view.changes);
        }
        let rows = &self.view.rows;
        if rows.len() > before {
            let now = SystemTime::now();
            for (index, row) in rows.iter().enumerate().skip(before) {
                if matches!(row, DisplayRow::Outcome { .. }) {
                    self.ended.insert(index, now);
                }
            }
            self.updated = now;
        }
    }

    pub fn apply_all(&mut self, events: &[SessionEvent]) {
        for event in events {
            self.apply(event);
        }
    }

    pub fn search_terms(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.title.as_str()).chain(self.view.rows.iter().filter_map(|row| match row {
            DisplayRow::User { text, .. } | DisplayRow::Assistant { text, .. } => Some(text.as_str()),
            _ => None,
        }))
    }

    pub fn is_running(&self) -> bool {
        self.view.active_run.is_some()
    }

    fn pending_approval(&self) -> Option<&ApprovalPrompt> {
        self.view.approvals.iter().find(|prompt| prompt.outcome.is_none())
    }

    /// A pending approval wins over running, running over an earlier failure.
    pub fn status(&self) -> Option<ChatStatus> {
        if self.is_running() {
            return Some(if self.pending_approval().is_some() {
                ChatStatus::WaitingForApproval
            } else {
                ChatStatus::Running
            });
        }
        // A newer user message supersedes the last run's end.
        let end = self
            .view
            .rows
            .iter()
            .rev()
            .find(|row| matches!(row, DisplayRow::User { .. } | DisplayRow::Outcome { .. }))?;
        matches!(
            end,
            DisplayRow::Outcome {
                reason: FinishReason::Error(_),
                ..
            }
        )
        .then_some(ChatStatus::Failed)
    }

    /// What the running indicator shows. A pending approval takes its place.
    pub fn live(&self) -> Option<Live> {
        if !self.is_running() || self.pending_approval().is_some() || self.pending_question().is_some() {
            return None;
        }
        let rows = &self.view.rows;
        // The newest unfinished step of the tool calls at the end.
        let tools = rows
            .iter()
            .rposition(|row| !matches!(row, DisplayRow::Tool(_)))
            .map_or(0, |index| index + 1);
        if let Some(index) = (tools..rows.len())
            .rev()
            .find(|&index| matches!(&rows[index], DisplayRow::Tool(tool) if is_running(tool)))
        {
            return Some(Live::Tool(index));
        }
        // Streaming text shows the work by itself.
        if matches!(rows.last(), Some(DisplayRow::Assistant { .. })) && !self.view.thinking {
            return None;
        }
        Some(Live::Thinking)
    }

    /// The last run ended as it should, not stopped, cut off or failed.
    pub fn finished_well(&self) -> bool {
        !self.is_running()
            && matches!(
                self.view
                    .rows
                    .iter()
                    .rev()
                    .find(|row| matches!(row, DisplayRow::Outcome { .. })),
                Some(DisplayRow::Outcome {
                    reason: FinishReason::Done,
                    ..
                })
            )
    }

    /// What a chat that needs attention is at, for the line under its title in
    /// the sidebar: the command to approve, a question, or the step it works on.
    pub fn attention_line(&self) -> Option<String> {
        if let Some(prompt) = self.pending_approval() {
            return Some(format!("Approve {}", prompt.command));
        }
        if self.pending_question().is_some() {
            return Some("Has a question".into());
        }
        match self.live()? {
            Live::Thinking => Some("Thinking".into()),
            Live::Tool(index) => {
                let DisplayRow::Tool(call) = self.view.rows.get(index)? else {
                    return None;
                };
                let kind = ToolKind::from_name(&call.name);
                let target = summary(&call.name, &call.arguments);
                // Files by their name: the folder rarely fits.
                let target = match kind {
                    ToolKind::Read | ToolKind::Edit => split_path(&target).0.to_owned(),
                    _ => target,
                };
                Some(format!("{} {target}", kind.running().0).trim_end().to_owned())
            }
        }
    }

    /// Answers a pending approval of a chat without a session, with the events the backend would send.
    fn answer_locally(&mut self, id: ApprovalId, decision: ApprovalDecision) -> bool {
        let Some(prompt) = self.view.approval(id).filter(|prompt| prompt.outcome.is_none()) else {
            return false;
        };
        let run = prompt.run;
        let outcome = match decision {
            ApprovalDecision::Allow => ApprovalOutcome::Allowed,
            ApprovalDecision::Deny => ApprovalOutcome::Denied,
        };
        self.apply_all(&[
            SessionEvent::ApprovalResolved { run, id, outcome },
            SessionEvent::RunState {
                run,
                state: RunState::Running,
            },
        ]);
        true
    }

    /// Stop: a session cancels its run and reports the end with events.
    pub fn request_stop(&mut self) -> bool {
        match &self.session {
            Some(session) => self.is_running() && session.cancel(),
            None => self.stop(),
        }
    }

    /// Stops the run of a chat without a session, with the events the backend
    /// sends for a cancelled run: open approvals cancelled, running tools
    /// interrupted, then the run's end.
    pub fn stop(&mut self) -> bool {
        let Some(run) = self.view.active_run else {
            return false;
        };
        let mut events: Vec<SessionEvent> = self
            .view
            .approvals
            .iter()
            .filter(|prompt| prompt.outcome.is_none())
            .map(|prompt| SessionEvent::ApprovalResolved {
                run: prompt.run,
                id: prompt.id,
                outcome: ApprovalOutcome::Cancelled,
            })
            .collect();
        events.extend(self.view.rows.iter().filter_map(|row| match row {
            DisplayRow::Tool(tool) if is_running(tool) => {
                let mut text = tool.output.clone();
                if !text.is_empty() {
                    text.push('\n');
                }
                text.push_str("Interrupted by user.");
                Some(SessionEvent::Agent {
                    run,
                    event: AgentEvent::ToolResult {
                        id: tool.call_id.clone(),
                        name: tool.name.clone(),
                        text,
                        is_error: true,
                        origin: ResultOrigin::Interrupted,
                        command: None,
                        tokens: None,
                    },
                })
            }
            _ => None,
        }));
        events.push(SessionEvent::RunState {
            run,
            state: RunState::Cancelled,
        });
        events.push(SessionEvent::Agent {
            run,
            event: AgentEvent::Finished(RunSummary {
                reason: FinishReason::Interrupted,
                turns: self.view.turns,
                usage: self.view.last_usage.unwrap_or_default(),
                usd: self.view.usd,
                undelivered: Vec::new(),
            }),
        });
        self.apply_all(&events);
        true
    }
}

/// How many chats a project lists before "Show more".
pub const PROJECT_CHAT_LIMIT: usize = 6;

pub struct ProjectGroup<'a> {
    pub folder: Option<&'a Path>,
    /// Without the pinned ones.
    pub chats: Vec<&'a Chat>,
    pub collapsed: bool,
    /// "Show more" was chosen.
    pub show_all: bool,
}

impl<'a> ProjectGroup<'a> {
    /// The chats to list, in their order. A short list always has the open
    /// chat and those waiting for an approval, even beyond its limit; the
    /// newest others fill the remaining places.
    pub fn shown(&self, active: Option<ChatId>) -> Vec<&'a Chat> {
        if self.show_all || self.chats.len() <= PROJECT_CHAT_LIMIT {
            return self.chats.clone();
        }
        let must = |chat: &Chat| Some(chat.id) == active || chat.status() == Some(ChatStatus::WaitingForApproval);
        let mut room = PROJECT_CHAT_LIMIT.saturating_sub(self.chats.iter().filter(|chat| must(chat)).count());
        self.chats
            .iter()
            .copied()
            .filter(|chat| {
                if must(chat) {
                    return true;
                }
                let fits = room > 0;
                room = room.saturating_sub(1);
                fits
            })
            .collect()
    }
}

#[derive(Default)]
pub struct Chats {
    list: Vec<Chat>,
    next_id: usize,
    collapsed_projects: HashSet<Option<PathBuf>>,
    /// Projects that list all their chats.
    full_projects: HashSet<Option<PathBuf>>,
    /// Folders added with "New project", with their place in the creation order.
    /// They keep their group without chats.
    projects: Vec<(PathBuf, usize)>,
    start_draft: Draft,
    /// The last folder chosen on the start page, reused for subsequent chats.
    pub new_project_folder: Option<PathBuf>,
    /// The mode of the chat the start page will create.
    pub new_mode: Mode,
    /// None is the start page for a new chat.
    active: Option<ChatId>,
}

impl Chats {
    /// Starts with these chats and opens the last one.
    pub fn with(list: Vec<Chat>) -> Self {
        let mut chats = Self::default();
        for chat in list {
            chats.push(chat);
        }
        chats
    }

    pub(crate) fn push(&mut self, mut chat: Chat) {
        chat.id = ChatId(self.next_id);
        self.next_id += 1;
        let id = chat.id;
        self.list.push(chat);
        self.select(id);
    }

    /// All chats, oldest first.
    pub fn list(&self) -> &[Chat] {
        &self.list
    }

    /// Newest first: a group counts from its newest chat, or from when it was added.
    pub fn project_groups(&self) -> Vec<ProjectGroup<'_>> {
        let chats = self
            .list
            .iter()
            .map(|chat| (chat.id.0, chat.project_folder.as_deref(), Some(chat)));
        let projects = self
            .projects
            .iter()
            .map(|(folder, order)| (*order, Some(folder.as_path()), None));
        let mut entries: Vec<_> = chats.chain(projects).collect();
        entries.sort_by_key(|&(order, ..)| std::cmp::Reverse(order));
        let mut groups: Vec<ProjectGroup<'_>> = Vec::new();
        for (_, folder, chat) in entries {
            let index = groups
                .iter()
                .position(|group| group.folder == folder)
                .unwrap_or_else(|| {
                    let key = folder.map(Path::to_path_buf);
                    groups.push(ProjectGroup {
                        folder,
                        chats: Vec::new(),
                        collapsed: self.collapsed_projects.contains(&key),
                        show_all: self.full_projects.contains(&key),
                    });
                    groups.len() - 1
                });
            // A pinned chat still counts for its group's place.
            groups[index].chats.extend(chat.filter(|chat| !chat.pinned));
        }
        // Without a folder there is nothing to keep an empty group for.
        groups.retain(|group| group.folder.is_some() || !group.chats.is_empty());
        groups
    }

    /// The pinned chats, newest first like those of a project.
    pub fn pinned(&self) -> impl Iterator<Item = &Chat> {
        self.list.iter().rev().filter(|chat| chat.pinned)
    }

    /// Pins or unpins. An unpinned chat's project opens, to show where it went.
    pub fn toggle_pin(&mut self, id: ChatId) {
        let Some(chat) = self.list.iter_mut().find(|chat| chat.id == id) else {
            return;
        };
        chat.pinned = !chat.pinned;
        if !chat.pinned {
            self.collapsed_projects.remove(&chat.project_folder);
        }
    }

    /// "Show more" and "Show less".
    pub fn toggle_full_project(&mut self, folder: Option<PathBuf>) {
        if !self.full_projects.remove(&folder) {
            self.full_projects.insert(folder);
        }
    }

    /// Adds the folder's group, or expands the one it already has.
    pub fn add_project(&mut self, folder: PathBuf) {
        let key = Some(folder.clone());
        self.collapsed_projects.remove(&key);
        if self.projects.iter().any(|(project, _)| *project == folder) {
            return;
        }
        // A folder that already has chats keeps its place.
        let mut order = 0;
        if !self.list.iter().any(|chat| chat.project_folder == key) {
            order = self.next_id;
            self.next_id += 1;
        }
        self.projects.push((folder, order));
    }

    pub fn toggle_project(&mut self, folder: Option<PathBuf>) {
        if !self.collapsed_projects.remove(&folder) {
            self.collapsed_projects.insert(folder);
        }
    }

    pub fn active_id(&self) -> Option<ChatId> {
        self.active
    }

    pub fn get(&self, id: ChatId) -> Option<&Chat> {
        self.list.iter().find(|chat| chat.id == id)
    }

    pub(crate) fn get_mut(&mut self, id: ChatId) -> Option<&mut Chat> {
        self.list.iter_mut().find(|chat| chat.id == id)
    }

    pub fn active(&self) -> Option<&Chat> {
        self.active.and_then(|id| self.get(id))
    }

    pub fn active_mut(&mut self) -> Option<&mut Chat> {
        self.active.and_then(|id| self.get_mut(id))
    }

    /// Only the open chat's pending approval of its running run takes an answer, and only once.
    pub fn answer_approval(&mut self, id: ChatId, approval: ApprovalId, decision: ApprovalDecision) -> bool {
        if self.active == Some(id)
            && let Some(chat) = self.active_mut()
            && chat.is_running()
        {
            return match &chat.session {
                // The session answers with `ApprovalResolved`.
                Some(session) => chat.view.approval(approval).is_some_and(|prompt| {
                    prompt.outcome.is_none() && session.respond_approval(prompt.run, approval, decision).is_ok()
                }),
                None => chat.answer_locally(approval, decision),
            };
        }
        false
    }

    /// Answers a network approval: once or always, allow or deny. "Always"
    /// writes the host to the saved allow or deny list.
    pub fn answer_network(&mut self, id: ChatId, approval: ApprovalId, answer: NetworkAnswer) -> bool {
        if self.active == Some(id)
            && let Some(chat) = self.active_mut()
            && chat.is_running()
        {
            return match &chat.session {
                Some(session) => chat.view.approval(approval).is_some_and(|prompt| {
                    prompt.outcome.is_none() && session.respond_approval(prompt.run, approval, answer).is_ok()
                }),
                None => {
                    let decision = if answer.allows() {
                        ApprovalDecision::Allow
                    } else {
                        ApprovalDecision::Deny
                    };
                    chat.answer_locally(approval, decision)
                }
            };
        }
        false
    }

    pub fn toggle_tool(&mut self, id: ChatId, call_id: &str) -> bool {
        if self.active == Some(id)
            && let Some(chat) = self.active_mut()
            && chat.view.tool(call_id).is_some()
        {
            if !chat.expanded_tools.remove(call_id) {
                chat.expanded_tools.insert(call_id.to_owned());
            }
            return true;
        }
        false
    }

    pub fn toggle_tool_group(&mut self, id: ChatId, first_call_id: &str) -> bool {
        if self.active != Some(id) {
            return false;
        }
        let Some(chat) = self.active_mut() else {
            return false;
        };
        if !chat.expanded_tool_groups.remove(first_call_id) {
            chat.expanded_tool_groups.insert(first_call_id.to_owned());
        }
        true
    }

    pub fn toggle_message(&mut self, id: ChatId, index: usize) -> bool {
        if self.active != Some(id) {
            return false;
        }
        let Some(chat) = self.active_mut() else {
            return false;
        };
        if !chat.expanded_messages.remove(&index) {
            chat.expanded_messages.insert(index);
        }
        true
    }

    pub fn draft(&self) -> &Draft {
        self.active().map_or(&self.start_draft, |chat| &chat.draft)
    }

    /// A deleted chat has no draft. The start page has its own draft.
    pub fn draft_mut(&mut self, target: Option<ChatId>) -> Option<&mut Draft> {
        match target {
            Some(id) => self.get_mut(id).map(|chat| &mut chat.draft),
            None => Some(&mut self.start_draft),
        }
    }

    pub fn start_new(&mut self) {
        self.active = None;
    }

    pub fn select(&mut self, id: ChatId) {
        if let Some(chat) = self.get(id) {
            // A pinned chat shows without its project.
            if !chat.pinned {
                let folder = chat.project_folder.clone();
                self.collapsed_projects.remove(&folder);
            }
            self.active = Some(id);
        }
    }

    pub fn rename(&mut self, id: ChatId, title: &str) -> bool {
        let title = title.trim();
        if !title.is_empty()
            && let Some(chat) = self.get_mut(id)
        {
            chat.title = title.to_owned();
            return true;
        }
        false
    }

    /// Returns whether the removed chat was open.
    pub fn delete(&mut self, id: ChatId) -> bool {
        let Some(index) = self.list.iter().position(|chat| chat.id == id) else {
            return false;
        };
        let folder = self.list.remove(index).project_folder;
        let added = self
            .projects
            .iter()
            .any(|(project, _)| Some(project) == folder.as_ref());
        if !added && !self.list.iter().any(|chat| chat.project_folder == folder) {
            self.collapsed_projects.remove(&folder);
            self.full_projects.remove(&folder);
        }
        if self.active == Some(id) {
            self.start_new();
            return true;
        }
        false
    }

    /// The mode of the open chat, or of the one the start page will create.
    pub fn mode(&self) -> Mode {
        self.active().map_or(self.new_mode, |chat| chat.view.mode)
    }

    /// Switches between Build and Plan. A session switches only while idle and
    /// reports why when it cannot; without one the choice waits for it.
    pub fn toggle_mode(&mut self) -> Result<(), String> {
        let next = match self.mode() {
            Mode::Build => Mode::Plan,
            Mode::Plan => Mode::Build,
        };
        let Some(chat) = self.active_mut() else {
            self.new_mode = next;
            return Ok(());
        };
        if let Some(session) = &chat.session {
            session.set_mode(next).map_err(|error| error.to_string())?;
        }
        chat.view.mode = next;
        Ok(())
    }

    /// Adds the message to the open chat, or starts a chat with it.
    /// Returns false for a message without text and files, which is not sent.
    pub fn send(&mut self, text: &str, files: Vec<String>) -> bool {
        let text = text.trim();
        if text.is_empty() && files.is_empty() {
            return false;
        }
        if let Some(chat) = self.active_mut() {
            chat.draft = Draft::default();
            chat.push_prompt(text, files);
        } else {
            // A message of files only is named after the first one.
            let title = if text.is_empty() { &files[0] } else { text };
            let mut chat = Chat::titled(title);
            chat.push_prompt(text, files);
            chat.project_folder = self.new_project_folder.clone();
            chat.view.mode = std::mem::take(&mut self.new_mode);
            self.start_draft = Draft::default();
            self.push(chat);
        }
        true
    }
}

/// The first line; the sidebar row cuts it to its own width.
fn title_from(text: &str) -> &str {
    text.lines().next().unwrap_or_default().trim()
}

#[cfg(test)]
mod tests {
    use super::{Chat, ChatId, ChatStatus, Chats, Live, title_from};
    use mc_runtime::Mode;

    #[test]
    fn the_start_pages_mode_goes_to_the_new_chat_only() {
        let mut chats = Chats::default();
        chats.toggle_mode().unwrap();
        assert_eq!(chats.mode(), Mode::Plan);
        assert!(chats.send("plan this", Vec::new()));
        assert_eq!(chats.mode(), Mode::Plan);
        chats.start_new();
        assert_eq!(chats.mode(), Mode::Build);
    }
    use crate::mock::Mock;
    use mc_runtime::{
        ApprovalDecision, ApprovalOutcome, DisplayRow, FinishReason, ToolRowState, UserKind, apply_all, fixtures,
    };

    /// The user's own messages, oldest first.
    fn texts(chat: &Chat) -> Vec<&str> {
        chat.view
            .rows
            .iter()
            .filter_map(|row| match row {
                DisplayRow::User { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    /// A chat whose run waits for approval of `cargo test`.
    fn waiting(title: &str) -> Chat {
        Mock::new(title, None)
            .user("go")
            .start()
            .approval("shared-call-id", "cargo test", ".")
            .chat()
    }

    #[test]
    fn first_message_starts_a_chat_and_the_next_one_joins_it() {
        let mut chats = Chats::default();
        assert!(chats.send("  erste  ", Vec::new()));
        assert!(chats.send("zweite", Vec::new()));
        assert_eq!(chats.list().len(), 1);
        assert_eq!(chats.active().unwrap().title, "erste");
        assert_eq!(texts(chats.active().unwrap()), ["erste", "zweite"]);
        // Without a session nothing runs: the message is all there is.
        assert!(!chats.active().unwrap().is_running());
    }

    #[test]
    fn blank_messages_are_not_sent() {
        let mut chats = Chats::default();
        assert!(!chats.send(" \n ", Vec::new()));
        assert!(chats.list().is_empty());
        assert!(chats.active().is_none());
    }

    #[test]
    fn the_recorded_build_turn_reduces_to_rows_the_views_read() {
        let mut chat = Chat::titled("fixture");
        chat.push_prompt(fixtures::BUILD_TURN_PROMPT, Vec::new());
        chat.apply_all(&fixtures::build_turn());

        let run = chat.view.tool(fixtures::RUN_CALL).unwrap();
        assert_eq!((run.exit_code, run.state), (Some(0), ToolRowState::Succeeded));
        assert_eq!(
            chat.view.tool(fixtures::EDIT_CALL).unwrap().state,
            ToolRowState::Succeeded
        );
        let approval = chat.view.approval(fixtures::APPROVAL_ID).unwrap();
        assert_eq!(approval.outcome, Some(ApprovalOutcome::Allowed));
        let outcome = chat.view.rows.len() - 1;
        assert!(matches!(
            chat.view.rows[outcome],
            DisplayRow::Outcome {
                reason: FinishReason::Done,
                ..
            }
        ));
        assert!(chat.ended.contains_key(&outcome));
        // One changed file, counted by the backend.
        let files: Vec<_> = chat
            .changes
            .iter()
            .map(|file| (file.preview.path().to_string(), file.added, file.removed))
            .collect();
        assert_eq!(files, [("note.txt".to_owned(), 1, 1)]);
        assert_eq!(texts(&chat), [fixtures::BUILD_TURN_PROMPT]);
        assert!(!chat.is_running());
        assert_eq!((chat.status(), chat.live()), (None, None));

        // The same rows as the backend's own reducer: the chat adds only UI state.
        let mut view = mc_runtime::ChatView::new(String::new());
        view.push_prompt(fixtures::BUILD_TURN_PROMPT);
        apply_all(&mut view, &fixtures::build_turn());
        assert_eq!(chat.view, view);
    }

    #[test]
    fn stop_only_finishes_the_open_mock_run_and_preserves_its_draft() {
        let mut chats = Chats::default();
        chats.send("normal message", Vec::new());
        assert!(!chats.active().unwrap().is_running());
        assert!(!chats.active_mut().unwrap().stop());

        let mut chat = Mock::new("t", None)
            .user("normal message")
            .start()
            .call("call", "run", r#"{"cmd":"cargo test"}"#)
            .agent(mc_runtime::AgentEvent::ToolProgress {
                id: "call".into(),
                text: "running tests".into(),
            })
            .chat();
        chat.draft.text = "keep this draft".into();
        assert!(chat.stop());
        assert!(!chat.stop());
        assert!(!chat.is_running());
        assert_eq!(chat.draft.text, "keep this draft");
        let call = chat.view.tool("call").unwrap();
        assert_eq!((call.state, call.exit_code), (ToolRowState::Failed, None));
        assert_eq!(call.output, "running tests\nInterrupted by user.");
        assert!(matches!(
            chat.view.rows.last(),
            Some(DisplayRow::Outcome {
                reason: FinishReason::Interrupted,
                ..
            })
        ));
    }

    #[test]
    fn timeline_shows_one_current_step_and_keeps_completed_counts_after_stop() {
        use crate::run::work_summary;

        let mut chats = crate::mock::chats();
        let chat = chats.active_mut().unwrap();
        let Some(Live::Tool(live)) = chat.live() else {
            panic!("the mock edit is live");
        };
        assert!(matches!(&chat.view.rows[live], DisplayRow::Tool(call) if call.name == "edit"));

        // A pending approval takes the live step's place; after the answer the model thinks.
        let mut chat = waiting("approval");
        assert_eq!(chat.live(), None);
        assert!(chat.answer_locally(1, ApprovalDecision::Deny));
        assert!(!chat.answer_locally(1, ApprovalDecision::Allow));
        assert_eq!(chat.live(), Some(Live::Tool(1)));

        let chat = chats.active_mut().unwrap();
        assert!(chat.stop());
        assert_eq!(chat.live(), None);
        let calls = chat.view.rows.iter().filter_map(|row| match row {
            DisplayRow::Tool(call) => Some(call),
            _ => None,
        });
        assert_eq!(
            work_summary(calls).as_deref(),
            Some("Worked: read 1 path, ran 1 command")
        );
    }

    #[test]
    fn streaming_text_hides_the_thinking_line_until_the_next_step() {
        let chat = Mock::new("t", None).user("go").start().chat();
        assert_eq!(chat.live(), Some(Live::Thinking));
        let chat = Mock::new("t", None).user("go").start().text("Looking").chat();
        assert_eq!(chat.live(), None);
        let chat = Mock::new("t", None)
            .user("go")
            .start()
            .text("Looking")
            .agent(mc_runtime::AgentEvent::Thinking)
            .chat();
        assert_eq!(chat.live(), Some(Live::Thinking));
    }

    #[test]
    fn approvals_take_one_answer_and_stop_cancels_an_open_one() {
        for first in [ApprovalDecision::Allow, ApprovalDecision::Deny] {
            let mut chats = Chats::with(vec![waiting("approval")]);
            let id = chats.active_id().unwrap();
            assert_eq!(chats.active().unwrap().view.approval(1).unwrap().outcome, None);
            assert!(chats.answer_approval(id, 1, first));
            for later in [ApprovalDecision::Allow, ApprovalDecision::Deny] {
                assert!(!chats.answer_approval(id, 1, later));
            }
            let expected = match first {
                ApprovalDecision::Allow => ApprovalOutcome::Allowed,
                ApprovalDecision::Deny => ApprovalOutcome::Denied,
            };
            assert_eq!(
                chats.active().unwrap().view.approval(1).unwrap().outcome,
                Some(expected)
            );
        }

        let mut chats = Chats::with(vec![waiting("approval")]);
        let id = chats.active_id().unwrap();
        assert!(chats.active_mut().unwrap().stop());
        let chat = chats.active().unwrap();
        assert_eq!(chat.view.approval(1).unwrap().outcome, Some(ApprovalOutcome::Cancelled));
        assert_eq!(chat.view.tool("shared-call-id").unwrap().state, ToolRowState::Failed);
        assert!(!chats.answer_approval(id, 1, ApprovalDecision::Allow));
    }

    #[test]
    fn a_network_approval_keeps_its_host_and_takes_one_network_answer() {
        use mc_runtime::NetworkAnswer;
        let chat = crate::mock::Mock::new("net", None)
            .user("build")
            .start()
            .network_approval("call", "cargo build", "example.org", 443, ".")
            .chat();
        let mut chats = Chats::with(vec![chat]);
        let id = chats.active_id().unwrap();
        let target = chats.active().unwrap().network.get(&1).cloned().unwrap();
        assert_eq!((target.host.as_str(), target.port), ("example.org", 443));
        assert!(chats.answer_network(id, 1, NetworkAnswer::DenyAlways));
        assert!(!chats.answer_network(id, 1, NetworkAnswer::AllowOnce));
        assert_eq!(
            chats.active().unwrap().view.approval(1).unwrap().outcome,
            Some(ApprovalOutcome::Denied)
        );
    }

    #[test]
    fn a_short_project_list_never_hides_the_open_or_a_waiting_chat() {
        use super::PROJECT_CHAT_LIMIT;

        let plain = |title: &str| Chat::titled(title);
        // Oldest first; the group lists them newest first.
        let mut list = vec![waiting("old wait"), plain("open")];
        list.extend((0..7).map(|n| plain(&n.to_string())));
        let mut chats = Chats::with(list);
        chats.select(ChatId(1));
        let titles = |chats: &Chats| -> Vec<String> {
            let groups = chats.project_groups();
            let shown = groups[0].shown(chats.active_id());
            shown.iter().map(|chat| chat.title.clone()).collect()
        };
        assert_eq!(titles(&chats), ["6", "5", "4", "3", "open", "old wait"]);

        // More waiting chats than places: all of them show.
        for _ in 0..PROJECT_CHAT_LIMIT {
            chats.push(waiting("new wait"));
        }
        chats.select(ChatId(1));
        let shown = titles(&chats);
        assert_eq!(shown.len(), PROJECT_CHAT_LIMIT + 2);
        assert_eq!(shown[PROJECT_CHAT_LIMIT..], ["open", "old wait"]);
    }

    #[test]
    fn files_alone_can_be_sent_and_name_the_chat() {
        let mut chats = Chats::default();
        assert!(chats.send("", vec!["notes.txt".into()]));
        let chat = chats.active().unwrap();
        assert_eq!(chat.title, "notes.txt");
        assert!(matches!(&chat.view.rows[0], DisplayRow::User { text, kind: UserKind::Prompt } if text.is_empty()));
        assert_eq!(chat.files[&0], ["notes.txt"]);
    }

    #[test]
    fn new_chat_and_select_switch_between_chats() {
        let mut chats = Chats::default();
        chats.send("a", Vec::new());
        chats.start_new();
        assert!(chats.active().is_none());
        chats.send("b", Vec::new());
        chats.select(ChatId(0));
        chats.send("c", Vec::new());
        chats.select(ChatId(99)); // ignored
        assert_eq!(chats.active_id(), Some(ChatId(0)));
        assert_eq!(texts(&chats.list()[0]), ["a", "c"]);
        assert_eq!(texts(&chats.list()[1]), ["b"]);
    }

    #[test]
    fn drafts_survive_switches_and_late_files_go_to_their_owner() {
        use std::path::PathBuf;

        let mut chats = Chats::default();
        chats.send("first", Vec::new());
        chats.draft_mut(Some(ChatId(0))).unwrap().text = "reply draft".into();
        let dialog_owner = chats.active_id();
        chats.start_new();
        chats.draft_mut(None).unwrap().text = "new chat draft".into();
        chats.draft_mut(None).unwrap().add_files(vec!["new.rs".into()]);
        chats.draft_mut(dialog_owner).unwrap().add_files(vec!["late.rs".into()]);
        assert_eq!(chats.draft().text, "new chat draft");
        assert_eq!(chats.draft().attachments, [PathBuf::from("new.rs")]);
        chats.select(ChatId(0));
        assert_eq!(chats.draft().text, "reply draft");
        assert_eq!(chats.draft().attachments, [PathBuf::from("late.rs")]);
        assert!(!chats.send(" ", Vec::new()));
        assert_eq!(chats.draft().text, "reply draft");
        chats.send("reply", vec!["late.rs".into()]);
        assert_eq!(chats.draft(), &super::Draft::default());
        chats.start_new();
        assert_eq!(chats.draft().text, "new chat draft");
        chats.send("new chat draft", vec!["new.rs".into()]);
        chats.start_new();
        assert_eq!(chats.draft(), &super::Draft::default());
        // A start-page file dialog still belongs to the start page after sending.
        chats.select(ChatId(0));
        chats.draft_mut(None).unwrap().add_files(vec!["start-late.rs".into()]);
        assert!(chats.draft().attachments.is_empty());
        chats.start_new();
        assert_eq!(chats.draft().attachments, [PathBuf::from("start-late.rs")]);
    }

    #[test]
    fn project_folder_is_optional_inherited_and_fixed_per_chat() {
        use std::path::PathBuf;

        let mut chats = Chats::default();
        chats.send("no folder", Vec::new());
        assert!(chats.active().unwrap().project_folder.is_none());
        chats.start_new();
        let folder = PathBuf::from("projects/parser");
        chats.new_project_folder = Some(folder.clone());
        chats.send("with folder", Vec::new());
        assert_eq!(chats.active().unwrap().project_folder, Some(folder.clone()));
        chats.start_new();
        assert_eq!(chats.new_project_folder, Some(folder.clone()));
        chats.send("next", Vec::new());
        assert_eq!(chats.active().unwrap().project_folder, Some(folder.clone()));
        chats.new_project_folder = Some("projects/other".into());
        chats.select(ChatId(1));
        assert_eq!(chats.active().unwrap().project_folder, Some(folder));
        chats.select(ChatId(0));
        assert!(chats.active().unwrap().project_folder.is_none());
    }

    #[test]
    fn the_sidebar_title_is_the_whole_first_line() {
        let long = "ü".repeat(60);
        assert_eq!(title_from(&long), long);
        assert_eq!(title_from("kurz\nzweite Zeile"), "kurz");
    }

    #[test]
    fn deletion_drops_stale_callbacks_and_keeps_surviving_drafts() {
        use std::path::PathBuf;

        let mut chats = Chats::with(vec![waiting("deleted"), waiting("survivor")]);
        let removed = chats.list()[0].id();
        let survivor = chats.active_id().unwrap();
        chats.draft_mut(None).unwrap().text = "start draft".into();
        chats.draft_mut(Some(survivor)).unwrap().text = "survivor draft".into();

        chats.select(removed);
        assert!(chats.delete(removed));
        assert_eq!(chats.active_id(), None);
        assert_eq!(chats.draft().text, "start draft");
        chats.select(survivor);
        chats.select(removed);
        assert_eq!(chats.active_id(), Some(survivor));
        assert!(chats.draft_mut(Some(removed)).is_none());
        chats
            .draft_mut(Some(survivor))
            .unwrap()
            .add_files(vec!["late.txt".into()]);
        assert!(!chats.answer_approval(removed, 1, ApprovalDecision::Allow));
        assert!(!chats.toggle_tool(removed, "shared-call-id"));
        assert_eq!(chats.draft().text, "survivor draft");
        assert_eq!(chats.draft().attachments, [PathBuf::from("late.txt")]);

        let chat = chats.active().unwrap();
        assert_eq!(chat.view.approval(1).unwrap().outcome, None);
        assert!(chat.expanded_tools.is_empty());
        assert!(chats.answer_approval(survivor, 1, ApprovalDecision::Deny));
        assert!(chats.toggle_tool(survivor, "shared-call-id"));
        chats.start_new();
        chats.send("new chat", Vec::new());
        assert_ne!(chats.active_id(), Some(removed));
        assert_ne!(chats.active_id(), Some(survivor));
    }

    #[test]
    fn projects_use_full_paths_and_opening_or_creating_expands_the_group() {
        use std::path::PathBuf;

        let a = PathBuf::from("a/project");
        let b = PathBuf::from("b/project");
        let mut chats = Chats::default();
        for (title, folder) in [
            ("older a", Some(a.clone())),
            ("unfiled", None),
            ("only b", Some(b.clone())),
            ("newest a", Some(a.clone())),
        ] {
            chats.start_new();
            chats.new_project_folder = folder;
            chats.send(title, Vec::new());
        }
        let groups = chats.project_groups();
        assert_eq!(
            groups.iter().map(|group| group.folder).collect::<Vec<_>>(),
            [Some(a.as_path()), Some(b.as_path()), None]
        );
        assert_eq!(
            groups[0]
                .chats
                .iter()
                .map(|chat| chat.title.as_str())
                .collect::<Vec<_>>(),
            ["newest a", "older a"]
        );

        let id = chats.active_id().unwrap();
        chats.toggle_project(Some(a.clone()));
        assert_eq!(chats.active_id(), Some(id));
        assert!(chats.project_groups()[0].collapsed);
        chats.select(id);
        assert!(!chats.project_groups()[0].collapsed);
        chats.toggle_project(Some(a));
        chats.start_new();
        chats.send("new chat in a", Vec::new());
        assert!(!chats.project_groups()[0].collapsed);
    }

    #[test]
    fn a_new_project_shows_without_chats_on_top_and_never_twice() {
        use std::path::PathBuf;

        let old = PathBuf::from("projects/old");
        let new = PathBuf::from("projects/new");
        let mut chats = Chats {
            new_project_folder: Some(old.clone()),
            ..Chats::default()
        };
        chats.send("in old", Vec::new());
        chats.start_new();
        chats.new_project_folder = None;
        chats.send("unfiled", Vec::new());
        let folders = |chats: &Chats| -> Vec<_> {
            chats
                .project_groups()
                .iter()
                .map(|group| (group.folder.map(ToOwned::to_owned), group.chats.len()))
                .collect()
        };

        chats.add_project(old.clone());
        assert_eq!(folders(&chats), [(None, 1), (Some(old.clone()), 1)]);
        chats.add_project(new.clone());
        chats.add_project(new.clone());
        assert_eq!(
            folders(&chats),
            [(Some(new.clone()), 0), (None, 1), (Some(old.clone()), 1)]
        );

        // Added projects stay, also after their last chat is deleted.
        chats.delete(ChatId(0));
        assert_eq!(folders(&chats), [(Some(new), 0), (None, 1), (Some(old), 0)]);
    }

    #[test]
    fn status_prefers_approval_over_running_and_clears_an_old_failure() {
        let mock = Mock::new("status", None).user("go");
        assert_eq!(mock.chat_ref().status(), None);
        let mock = mock.start().finish(FinishReason::Error("offline".into()));
        assert_eq!(mock.chat_ref().status(), Some(ChatStatus::Failed));
        let mock = mock.start();
        assert_eq!(mock.chat_ref().status(), Some(ChatStatus::Running));
        let mut chat = mock.approval("call", "cargo test", ".").chat();
        assert_eq!(chat.status(), Some(ChatStatus::WaitingForApproval));
        assert!(chat.answer_locally(1, ApprovalDecision::Deny));
        assert_eq!(chat.status(), Some(ChatStatus::Running));
        chat.stop();
        assert_eq!(chat.status(), None);
        // A newer message supersedes a failed run.
        let mut failed = Mock::new("failed", None)
            .user("go")
            .start()
            .finish(FinishReason::Error("offline".into()))
            .chat();
        failed.push_prompt("again", Vec::new());
        assert_eq!(failed.status(), None);
    }

    #[test]
    fn pinned_chats_leave_their_group_and_return_without_duplicates() {
        let mut chats = Chats {
            new_project_folder: Some("projects/a".into()),
            ..Chats::default()
        };
        chats.send("in a", Vec::new());
        chats.start_new();
        chats.new_project_folder = None;
        chats.send("unfiled", Vec::new());
        let listed = |chats: &Chats| -> (Vec<ChatId>, Vec<Vec<ChatId>>) {
            (
                chats.pinned().map(Chat::id).collect(),
                chats
                    .project_groups()
                    .iter()
                    .map(|group| group.chats.iter().map(|chat| chat.id()).collect())
                    .collect(),
            )
        };

        chats.toggle_pin(ChatId(0));
        chats.toggle_pin(ChatId(1));
        // The folder's header stays; the empty "No project" group goes.
        assert_eq!(listed(&chats), (vec![ChatId(1), ChatId(0)], vec![vec![]]));
        chats.toggle_project(Some("projects/a".into()));
        chats.select(ChatId(0));
        assert!(chats.project_groups()[0].collapsed);
        assert!(chats.rename(ChatId(0), "renamed"));
        assert_eq!(chats.pinned().last().unwrap().title, "renamed");

        chats.toggle_pin(ChatId(0));
        assert!(!chats.project_groups()[0].collapsed);
        assert_eq!(listed(&chats), (vec![ChatId(1)], vec![vec![ChatId(0)]]));
        assert!(chats.delete(ChatId(0)));
        chats.delete(ChatId(1));
        assert_eq!(listed(&chats), (vec![], vec![]));
    }

    #[test]
    fn a_long_project_lists_six_chats_and_always_the_open_one() {
        let mut chats = Chats::with((0..9).map(|_| Chat::titled("chat")).collect());
        let shown = |chats: &Chats| -> Vec<usize> {
            let group = &chats.project_groups()[0];
            group.shown(chats.active_id()).iter().map(|chat| chat.id().0).collect()
        };
        assert_eq!(shown(&chats), [8, 7, 6, 5, 4, 3]);
        chats.select(ChatId(1));
        assert_eq!(shown(&chats), [8, 7, 6, 5, 4, 1]);
        chats.toggle_full_project(None);
        assert_eq!(shown(&chats), [8, 7, 6, 5, 4, 3, 2, 1, 0]);
        chats.toggle_full_project(None);
        assert_eq!(shown(&chats).len(), super::PROJECT_CHAT_LIMIT);
    }

    #[test]
    fn search_terms_preserve_full_titles_and_include_both_message_authors() {
        let mut chats = Chats::with(vec![
            Mock::new("A very long title with a unique ending", None)
                .user("user phrase")
                .answer("assistant phrase")
                .chat(),
        ]);
        let chat = chats.active().unwrap();
        assert!(chat.sidebar_title().contains("ending"));
        assert_eq!(
            chat.search_terms().collect::<Vec<_>>(),
            [
                "A very long title with a unique ending",
                "user phrase",
                "assistant phrase",
            ]
        );
        let id = chat.id();
        assert!(!chats.rename(id, "   "));
        assert!(chats.rename(id, "  Renamed chat  "));
        assert_eq!(chats.active().unwrap().title, "Renamed chat");
    }
}
