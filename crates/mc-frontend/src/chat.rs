//! The chats of this session. They live in memory only.

use crate::activity::Activity;
use crate::approval::{Approval, Decision};
use crate::changes::ChangedFile;
use crate::run::{FinishReason, ToolCall, ToolState};
use std::path::PathBuf;

#[derive(Debug, Default, PartialEq)]
pub struct Draft {
    pub text: String,
    pub attachments: Vec<PathBuf>,
}

impl Draft {
    pub fn add_files(&mut self, picked: Vec<PathBuf>) {
        for path in picked {
            if !self.attachments.contains(&path) {
                self.attachments.push(path);
            }
        }
    }
}

/// Longest title in the sidebar, in characters.
const TITLE_LENGTH: usize = 24;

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
    Finished(FinishReason),
}

pub struct Message {
    pub author: Author,
    pub text: String,
    /// Names of the files sent with a user's message.
    pub files: Vec<String>,
}

impl Message {
    pub fn approval(request: Approval) -> Self {
        Self {
            author: Author::Approval(request),
            text: String::new(),
            files: Vec::new(),
        }
    }

    pub fn changes() -> Self {
        Self {
            author: Author::Changes,
            text: String::new(),
            files: Vec::new(),
        }
    }

    pub fn tool(call: ToolCall) -> Self {
        Self {
            author: Author::Tool(call),
            text: String::new(),
            files: Vec::new(),
        }
    }

    pub fn finished(reason: FinishReason) -> Self {
        Self {
            author: Author::Finished(reason),
            text: String::new(),
            files: Vec::new(),
        }
    }

    /// Only mock chats have these so far.
    pub fn activity(kind: Activity, text: &str) -> Self {
        Self {
            author: Author::Activity(kind),
            text: text.to_string(),
            files: Vec::new(),
        }
    }

    pub fn user(text: &str) -> Self {
        Self {
            author: Author::User,
            text: text.to_string(),
            files: Vec::new(),
        }
    }

    /// Only mock chats have replies so far; no AI is connected.
    pub fn assistant(text: &str) -> Self {
        Self {
            author: Author::Assistant,
            text: text.to_string(),
            files: Vec::new(),
        }
    }
}

pub struct Chat {
    pub draft: Draft,
    pub project_folder: Option<PathBuf>,
    pub title: String,
    /// Oldest first.
    pub messages: Vec<Message>,
    /// UI-only diffs; populated by mock data until snapshot events are connected.
    pub changes: Vec<ChangedFile>,
    /// First message of the active run. Only mock data starts runs for now.
    pub active_run: Option<usize>,
}

impl Chat {
    /// A chat with a title cut to fit the sidebar.
    pub fn titled(title: &str, messages: Vec<Message>) -> Self {
        Self {
            title: title_from(title),
            draft: Draft::default(),
            project_folder: None,
            messages,
            changes: Vec::new(),
            active_run: None,
        }
    }

    pub fn is_running(&self) -> bool {
        self.active_run.is_some()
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
        true
    }
}

#[derive(Default)]
pub struct Chats {
    list: Vec<Chat>,
    start_draft: Draft,
    /// The last folder chosen on the start page, reused for subsequent chats.
    pub new_project_folder: Option<PathBuf>,
    /// `None` is the start page for a new chat.
    active: Option<usize>,
}

impl Chats {
    /// Starts with these chats and opens the last one.
    pub fn with(list: Vec<Chat>) -> Self {
        let active = list.len().checked_sub(1);
        Self {
            list,
            active,
            ..Self::default()
        }
    }

    /// All chats, oldest first.
    pub fn list(&self) -> &[Chat] {
        &self.list
    }

    pub fn active_index(&self) -> Option<usize> {
        self.active
    }

    pub fn active(&self) -> Option<&Chat> {
        self.active.and_then(|index| self.list.get(index))
    }

    pub fn active_mut(&mut self) -> Option<&mut Chat> {
        self.active.and_then(|index| self.list.get_mut(index))
    }

    pub fn draft(&self) -> &Draft {
        match self.active {
            Some(index) => &self.list[index].draft,
            None => &self.start_draft,
        }
    }

    /// Indices remain stable because chats are never removed.
    pub fn draft_mut(&mut self, target: Option<usize>) -> &mut Draft {
        match target {
            Some(index) => &mut self.list[index].draft,
            None => &mut self.start_draft,
        }
    }

    pub fn start_new(&mut self) {
        self.active = None;
    }

    pub fn select(&mut self, index: usize) {
        if index < self.list.len() {
            self.active = Some(index);
        }
    }

    /// Adds the message to the open chat, or starts a chat with it.
    /// Returns `false` for a message without text and files, which is not sent.
    pub fn send(&mut self, text: &str, files: Vec<String>) -> bool {
        let text = text.trim();
        if text.is_empty() && files.is_empty() {
            return false;
        }
        *self.draft_mut(self.active) = Draft::default();
        let index = *self.active.get_or_insert_with(|| {
            // A message of files only is named after the first one.
            let title = if text.is_empty() { &files[0] } else { text };
            let mut chat = Chat::titled(title, Vec::new());
            chat.project_folder = self.new_project_folder.clone();
            self.list.push(chat);
            self.list.len() - 1
        });
        let mut message = Message::user(text);
        message.files = files;
        self.list[index].messages.push(message);
        true
    }
}

/// The first line, cut to fit the sidebar.
fn title_from(text: &str) -> String {
    let line = text.lines().next().unwrap_or_default().trim();
    if line.chars().count() <= TITLE_LENGTH {
        return line.to_string();
    }
    let cut: String = line.chars().take(TITLE_LENGTH - 1).collect();
    format!("{}…", cut.trim_end())
}

#[cfg(test)]
mod tests {
    use super::{Chat, Chats, TITLE_LENGTH, title_from};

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
            Author::Finished(FinishReason::Interrupted)
        ));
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
        chats.select(0);
        chats.send("c", Vec::new());
        chats.select(99); // ignored
        assert_eq!(chats.active_index(), Some(0));
        assert_eq!(texts(&chats.list()[0]), ["a", "c"]);
        assert_eq!(texts(&chats.list()[1]), ["b"]);
    }

    #[test]
    fn drafts_survive_switches_and_late_files_go_to_their_owner() {
        use std::path::PathBuf;

        let mut chats = Chats::default();
        chats.send("first", Vec::new());
        chats.draft_mut(Some(0)).text = "reply draft".into();
        let dialog_owner = chats.active_index();
        chats.start_new();
        chats.draft_mut(None).text = "new chat draft".into();
        chats.draft_mut(None).add_files(vec!["new.rs".into()]);
        chats.draft_mut(dialog_owner).add_files(vec!["late.rs".into()]);
        assert_eq!(chats.draft().text, "new chat draft");
        assert_eq!(chats.draft().attachments, [PathBuf::from("new.rs")]);
        chats.select(0);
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
        chats.select(0);
        chats.draft_mut(None).add_files(vec!["start-late.rs".into()]);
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
        let folder = PathBuf::from(r"D:\Projects\parser");
        chats.new_project_folder = Some(folder.clone());
        chats.send("with folder", Vec::new());
        assert_eq!(chats.active().unwrap().project_folder, Some(folder.clone()));
        chats.start_new();
        assert_eq!(chats.new_project_folder, Some(folder.clone()));
        chats.send("next", Vec::new());
        assert_eq!(chats.active().unwrap().project_folder, Some(folder.clone()));
        chats.new_project_folder = Some(r"D:\Projects\other".into());
        chats.select(1);
        assert_eq!(chats.active().unwrap().project_folder, Some(folder));
        chats.select(0);
        assert!(chats.active().unwrap().project_folder.is_none());
    }

    #[test]
    fn long_titles_are_cut_without_breaking_umlauts() {
        let title = title_from(&"ü".repeat(60));
        assert_eq!(title.chars().count(), TITLE_LENGTH);
        assert!(title.ends_with('…'));
        assert_eq!(title_from("kurz\nzweite Zeile"), "kurz");
    }
}
