//! The chats of this session. They live in memory only.

use crate::activity::Activity;
use crate::approval::{Approval, Decision};
use crate::changes::ChangedFile;
use crate::run::{FinishReason, ToolCall, ToolState};
use gpui_kit::SharedString;
use std::collections::HashSet;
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

#[derive(Debug, PartialEq)]
pub enum Author {
    User,
    Assistant,
    /// A line that shows what the agent is doing right now.
    Activity(Activity),
    Tool(ToolCall),
    Approval(Approval),
    /// Where the chat's changed files are shown.
    Changes,
    /// With the moment the run ended.
    Finished(FinishReason, SystemTime),
}

pub struct Message {
    pub author: Author,
    /// Shared, so handing it to a view each frame does not copy it.
    pub text: SharedString,
    /// Names of the files sent with a user's message.
    pub files: Vec<String>,
}

impl Message {
    pub fn approval(request: Approval) -> Self {
        Self {
            author: Author::Approval(request),
            text: SharedString::default(),
            files: Vec::new(),
        }
    }

    pub fn changes() -> Self {
        Self {
            author: Author::Changes,
            text: SharedString::default(),
            files: Vec::new(),
        }
    }

    pub fn tool(call: ToolCall) -> Self {
        Self {
            author: Author::Tool(call),
            text: SharedString::default(),
            files: Vec::new(),
        }
    }

    pub fn finished(reason: FinishReason) -> Self {
        Self {
            author: Author::Finished(reason, SystemTime::now()),
            text: SharedString::default(),
            files: Vec::new(),
        }
    }

    /// Only mock chats have these so far.
    pub fn activity(kind: Activity, text: &str) -> Self {
        Self {
            author: Author::Activity(kind),
            text: text.to_string().into(),
            files: Vec::new(),
        }
    }

    pub fn user(text: &str) -> Self {
        Self {
            author: Author::User,
            text: text.to_string().into(),
            files: Vec::new(),
        }
    }

    /// Only mock chats have replies so far; no AI is connected.
    pub fn assistant(text: &str) -> Self {
        Self {
            author: Author::Assistant,
            text: text.to_string().into(),
            files: Vec::new(),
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

pub struct Chat {
    id: ChatId,
    pub draft: Draft,
    pub project_folder: Option<PathBuf>,
    pub title: String,
    /// Oldest first.
    pub messages: Vec<Message>,
    /// UI-only diffs; populated by mock data until snapshot events are connected.
    pub changes: Vec<ChangedFile>,
    /// The review panel of these changes, while it is open.
    pub changes_panel: Option<crate::changes_view::ChangesPanel>,
    /// First message of the active run. Only mock data starts runs for now.
    pub active_run: Option<usize>,
    pub expanded_tool_groups: HashSet<String>,
    /// Long own messages, by position, that show all their lines.
    pub expanded_messages: HashSet<usize>,
    /// Shown in the "Pinned" group instead of its project's.
    pub pinned: bool,
    /// When the chat was created or got its newest message.
    pub updated: SystemTime,
}

impl Chat {
    /// Creates a chat from the first line of its title.
    pub fn titled(title: &str, messages: Vec<Message>) -> Self {
        Self {
            id: ChatId(0),
            title: title.lines().next().unwrap_or_default().trim().to_owned(),
            draft: Draft::default(),
            project_folder: None,
            messages,
            changes: Vec::new(),
            changes_panel: None,
            active_run: None,
            expanded_tool_groups: HashSet::new(),
            expanded_messages: HashSet::new(),
            pinned: false,
            updated: SystemTime::now(),
        }
    }

    pub fn id(&self) -> ChatId {
        self.id
    }

    pub fn sidebar_title(&self) -> String {
        title_from(&self.title).to_string()
    }

    pub fn search_terms(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.title.as_str()).chain(
            self.messages
                .iter()
                .filter(|message| matches!(message.author, Author::User | Author::Assistant))
                .map(|message| message.text.as_str()),
        )
    }

    pub fn is_running(&self) -> bool {
        self.active_run.is_some()
    }

    /// A pending approval wins over running, running over an earlier failure.
    pub fn status(&self) -> Option<ChatStatus> {
        if let Some(start) = self.active_run {
            let waiting =
                self.messages.iter().skip(start).any(
                    |message| matches!(&message.author, Author::Approval(request) if request.decision().is_none()),
                );
            return Some(if waiting {
                ChatStatus::WaitingForApproval
            } else {
                ChatStatus::Running
            });
        }
        // A newer user message supersedes the last run's end.
        let end = self
            .messages
            .iter()
            .rev()
            .find(|message| matches!(message.author, Author::User | Author::Finished(..)))?;
        matches!(end.author, Author::Finished(FinishReason::Error(_), _)).then_some(ChatStatus::Failed)
    }

    /// The newest live event owns the status line. A pending approval takes its place.
    pub fn live_step(&self) -> Option<usize> {
        let start = self.active_run?;
        let (offset, message) =
            self.messages
                .get(start..)?
                .iter()
                .enumerate()
                .rev()
                .find(|(_, message)| match &message.author {
                    Author::Activity(_) => true,
                    Author::Tool(call) => call.state == ToolState::Running,
                    Author::Approval(request) => request.decision().is_none(),
                    _ => false,
                })?;
        (!matches!(message.author, Author::Approval(_))).then_some(start + offset)
    }

    /// Local mock cancellation, matching the backend's synthetic interrupted results.
    pub fn stop(&mut self) -> bool {
        let Some(start) = self.active_run.take() else {
            return false;
        };
        for message in &mut self.messages[start..] {
            if let Author::Approval(request) = &mut message.author {
                request.answer(Decision::Stopped);
            }
            if let Author::Tool(call) = &mut message.author
                && call.state == ToolState::Running
            {
                call.state = ToolState::Failed;
                if !call.output.is_empty() {
                    call.output.push('\n');
                }
                call.output.push_str("Interrupted by user.");
            }
        }
        let mut index = 0;
        self.messages.retain(|message| {
            let keep = index < start || !matches!(message.author, Author::Activity(_));
            index += 1;
            keep
        });
        self.messages.push(Message::finished(FinishReason::Interrupted));
        self.updated = SystemTime::now();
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

    fn get_mut(&mut self, id: ChatId) -> Option<&mut Chat> {
        self.list.iter_mut().find(|chat| chat.id == id)
    }

    pub fn active(&self) -> Option<&Chat> {
        self.active.and_then(|id| self.get(id))
    }

    pub fn active_mut(&mut self) -> Option<&mut Chat> {
        self.active.and_then(|id| self.get_mut(id))
    }

    pub fn answer_approval(&mut self, id: ChatId, index: usize, decision: Decision) -> bool {
        if self.active == Some(id)
            && let Some(chat) = self.active_mut()
            && chat.is_running()
            && let Some(message) = chat.messages.get_mut(index)
            && let Author::Approval(request) = &mut message.author
        {
            return request.answer(decision);
        }
        false
    }

    pub fn toggle_tool(&mut self, id: ChatId, call_id: &str) -> bool {
        if self.active == Some(id)
            && let Some(chat) = self.active_mut()
            && let Some(call) = chat.messages.iter_mut().find_map(|message| match &mut message.author {
                Author::Tool(call) if call.id == call_id => Some(call),
                _ => None,
            })
        {
            call.expanded = !call.expanded;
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

    /// Adds the message to the open chat, or starts a chat with it.
    /// Returns false for a message without text and files, which is not sent.
    pub fn send(&mut self, text: &str, files: Vec<String>) -> bool {
        let text = text.trim();
        if text.is_empty() && files.is_empty() {
            return false;
        }
        let mut message = Message::user(text);
        message.files = files;
        if let Some(chat) = self.active_mut() {
            chat.draft = Draft::default();
            chat.messages.push(message);
            chat.updated = SystemTime::now();
        } else {
            // A message of files only is named after the first one.
            let title = if text.is_empty() { &message.files[0] } else { text };
            let mut chat = Chat::titled(title, Vec::new());
            chat.messages.push(message);
            chat.project_folder = self.new_project_folder.clone();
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
    use super::{Chat, ChatId, Chats, title_from};

    fn texts(chat: &Chat) -> Vec<&str> {
        chat.messages.iter().map(|m| m.text.as_str()).collect()
    }

    #[test]
    fn first_message_starts_a_chat_and_the_next_one_joins_it() {
        let mut chats = Chats::default();
        assert!(chats.send("  erste  ", Vec::new()));
        assert!(chats.send("zweite", Vec::new()));
        assert_eq!(chats.list().len(), 1);
        assert_eq!(chats.active().unwrap().title, "erste");
        assert_eq!(texts(chats.active().unwrap()), ["erste", "zweite"]);
    }

    #[test]
    fn blank_messages_are_not_sent() {
        let mut chats = Chats::default();
        assert!(!chats.send(" \n ", Vec::new()));
        assert!(chats.list().is_empty());
        assert!(chats.active().is_none());
    }

    #[test]
    fn stop_only_finishes_the_open_mock_run_and_preserves_its_draft() {
        use super::{Author, Message};
        use crate::{
            activity::Activity,
            run::{FinishReason, ToolCall, ToolState},
        };

        let mut chats = Chats::default();
        chats.send("normal message", Vec::new());
        assert!(!chats.active().unwrap().is_running());
        assert!(!chats.active_mut().unwrap().stop());

        let chat = chats.active_mut().unwrap();
        chat.active_run = Some(chat.messages.len());
        chat.draft.text = "keep this draft".into();
        chat.messages.push(Message::activity(Activity::Thinking, "Thinking …"));
        chat.messages.push(Message::tool(ToolCall {
            id: "call".into(),
            name: "run".into(),
            summary: "cargo test".into(),
            arguments: "{\"cmd\":\"cargo test\"}".into(),
            output: "running tests".into(),
            exit_code: None,
            state: ToolState::Running,
            expanded: false,
        }));
        assert!(chat.stop());
        assert!(!chat.stop());
        assert!(!chat.is_running());
        assert_eq!(chat.draft.text, "keep this draft");
        assert_eq!(chat.messages.len(), 3);
        let Author::Tool(call) = &chat.messages[1].author else {
            panic!("missing tool result")
        };
        assert_eq!(call.state, ToolState::Failed);
        assert_eq!(call.exit_code, None);
        assert_eq!(call.output, "running tests\nInterrupted by user.");
        assert!(matches!(
            chat.messages[2].author,
            Author::Finished(FinishReason::Interrupted, _)
        ));
    }

    #[test]
    fn timeline_shows_one_current_step_and_keeps_completed_counts_after_stop() {
        use super::{Author, Message};
        use crate::{activity::Activity, approval::Approval, run::work_summary};

        let mut chats = crate::mock::chats();
        let chat = chats.active_mut().unwrap();
        let live = chat.live_step().unwrap();
        assert!(matches!(&chat.messages[live].author, Author::Tool(call) if call.name == "edit"));

        let approval = chat.messages.len();
        chat.messages.push(Message::approval(Approval::new("cargo test", ".")));
        assert_eq!(chat.live_step(), None);
        let Author::Approval(request) = &mut chat.messages[approval].author else {
            panic!("missing approval");
        };
        request.answer(crate::approval::Decision::Denied);
        chat.messages
            .push(Message::activity(Activity::Subagent, "Checking tests"));
        assert_eq!(chat.live_step(), Some(approval + 1));

        assert!(chat.stop());
        assert_eq!(chat.live_step(), None);
        let calls = chat.messages.iter().filter_map(|message| match &message.author {
            Author::Tool(call) => Some(call),
            _ => None,
        });
        assert_eq!(
            work_summary(calls).as_deref(),
            Some("Worked: read 1 path, ran 1 command")
        );
    }

    #[test]
    fn a_short_project_list_never_hides_the_open_or_a_waiting_chat() {
        use super::{Message, PROJECT_CHAT_LIMIT};
        use crate::approval::Approval;

        let waiting = |title: &str| {
            let mut chat = Chat::titled(title, vec![Message::approval(Approval::new("cargo test", "."))]);
            chat.active_run = Some(0);
            chat
        };
        let plain = |title: &str| Chat::titled(title, Vec::new());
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
        assert_eq!(chats.active().unwrap().title, "notes.txt");
        assert_eq!(chats.active().unwrap().messages[0].files, ["notes.txt"]);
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
        use super::{Author, Message};
        use crate::approval::{Approval, Decision};
        use crate::run::{ToolCall, ToolState};
        use std::path::PathBuf;

        let running_chat = |title: &str| {
            let mut chat = Chat::titled(
                title,
                vec![
                    Message::approval(Approval::new("cargo test", ".")),
                    Message::tool(ToolCall {
                        id: "shared-call-id".into(),
                        name: "run".into(),
                        summary: "cargo test".into(),
                        arguments: String::new(),
                        output: String::new(),
                        exit_code: None,
                        state: ToolState::Running,
                        expanded: false,
                    }),
                ],
            );
            chat.active_run = Some(0);
            chat
        };
        let mut chats = Chats::with(vec![running_chat("deleted"), running_chat("survivor")]);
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
        assert!(!chats.answer_approval(removed, 0, Decision::Allowed));
        assert!(!chats.toggle_tool(removed, "shared-call-id"));
        assert_eq!(chats.draft().text, "survivor draft");
        assert_eq!(chats.draft().attachments, [PathBuf::from("late.txt")]);

        let messages = &chats.active().unwrap().messages;
        assert!(matches!(&messages[0].author, Author::Approval(request) if request.decision().is_none()));
        assert!(matches!(&messages[1].author, Author::Tool(call) if !call.expanded));
        assert!(chats.answer_approval(survivor, 0, Decision::Denied));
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
        use super::{Author, ChatStatus, Message};
        use crate::approval::{Approval, Decision};
        use crate::run::FinishReason;

        let mut chat = Chat::titled("status", vec![Message::user("go")]);
        assert_eq!(chat.status(), None);
        chat.messages
            .push(Message::finished(FinishReason::Error("offline".into())));
        chat.messages.push(Message::changes());
        assert_eq!(chat.status(), Some(ChatStatus::Failed));
        chat.active_run = Some(chat.messages.len());
        assert_eq!(chat.status(), Some(ChatStatus::Running));
        chat.messages.push(Message::approval(Approval::new("cargo test", ".")));
        assert_eq!(chat.status(), Some(ChatStatus::WaitingForApproval));
        let Some(Author::Approval(request)) = chat.messages.last_mut().map(|message| &mut message.author) else {
            panic!("missing approval");
        };
        request.answer(Decision::Denied);
        assert_eq!(chat.status(), Some(ChatStatus::Running));
        chat.stop();
        assert_eq!(chat.status(), None);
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
        let mut chats = Chats::with((0..9).map(|_| Chat::titled("chat", Vec::new())).collect());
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
        use super::Message;

        let mut chats = Chats::with(vec![Chat::titled(
            "A very long title with a unique ending",
            vec![Message::user("user phrase"), Message::assistant("assistant phrase")],
        )]);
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
