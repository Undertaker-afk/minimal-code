//! The chats of this session. They live in memory only.

use crate::activity::Activity;

/// Longest title in the sidebar, in characters.
const TITLE_LENGTH: usize = 24;

#[derive(Debug, PartialEq)]
pub enum Author {
    User,
    Assistant,
    /// A line that shows what the agent is doing right now.
    Activity(Activity),
}

pub struct Message {
    pub author: Author,
    pub text: String,
    /// Names of the files sent with a user's message.
    pub files: Vec<String>,
}

impl Message {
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
    pub title: String,
    /// Oldest first.
    pub messages: Vec<Message>,
}

impl Chat {
    /// A chat with a title cut to fit the sidebar.
    pub fn titled(title: &str, messages: Vec<Message>) -> Self {
        Self {
            title: title_from(title),
            messages,
        }
    }
}

#[derive(Default)]
pub struct Chats {
    list: Vec<Chat>,
    /// `None` is the start page for a new chat.
    active: Option<usize>,
}

impl Chats {
    /// Starts with these chats and opens the last one.
    pub fn with(list: Vec<Chat>) -> Self {
        let active = list.len().checked_sub(1);
        Self { list, active }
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
        let index = *self.active.get_or_insert_with(|| {
            // A message of files only is named after the first one.
            let title = if text.is_empty() { &files[0] } else { text };
            self.list.push(Chat::titled(title, Vec::new()));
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
    fn long_titles_are_cut_without_breaking_umlauts() {
        let title = title_from(&"ü".repeat(60));
        assert_eq!(title.chars().count(), TITLE_LENGTH);
        assert!(title.ends_with('…'));
        assert_eq!(title_from("kurz\nzweite Zeile"), "kurz");
    }
}
