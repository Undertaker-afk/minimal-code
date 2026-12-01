//! Chats kept across restarts, in the backend's SQLite store. The session
//! writes its own snapshots; this reads them back for the sidebar and keeps
//! names and deletions in step.
//!
//! Store calls are small local reads and writes, so they run where they are
//! needed. Demo runs have no store and keep chats in memory.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use mc_runtime::{CHAT_PAGE_MAX, ChatListQuery, ChatView, DisplayRow, NewChat, RuntimeSettings, SqliteChatStore};

use crate::App;
use crate::chat::{Chat, ChatId};

pub fn open(settings: &RuntimeSettings) -> Result<Arc<SqliteChatStore>, String> {
    let file = settings.paths().database_file();
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
    }
    SqliteChatStore::open(&file)
        .map(Arc::new)
        .map_err(|error| error.to_string())
}

/// The stored chats, oldest first, each with its transcript and changes.
// shortcut: reads the newest page with every transcript at startup; load them
// on first open once a long history makes starting slow.
pub fn load(store: &SqliteChatStore) -> Result<Vec<Chat>, String> {
    let query = ChatListQuery {
        limit: CHAT_PAGE_MAX,
        ..Default::default()
    };
    let page = store.list(&query).map_err(|error| error.to_string())?;
    let chats = page.chats.into_iter().rev().map(|record| {
        let mut chat = Chat::titled(&record.title);
        chat.stored = Some(record.chat_id.clone());
        chat.project_folder = record.workspace;
        chat.updated = UNIX_EPOCH + Duration::from_millis(record.updated_at_ms);
        match store.reopen(&record.chat_id) {
            Ok(Some(reopened)) => {
                chat.view = ChatView::from_snapshot(&reopened.snapshot);
                // The view leaves the changes out; a resumed session sends them again.
                let stored = reopened.snapshot.changes.iter();
                chat.view.changes = stored.filter_map(|change| change.decode().ok()).collect();
                chat.changes = crate::changes::from_backend(&chat.view.changes);
            }
            Ok(None) => {}
            // One unreadable chat must not hide the others.
            Err(error) => chat.view.rows.push(DisplayRow::Notice {
                run: 0,
                text: format!("This chat could not be read: {error}"),
            }),
        }
        chat
    });
    Ok(chats.collect())
}

/// Creates the stored record of a new chat and returns its id.
pub fn create(store: &SqliteChatStore, title: &str, model: &str, workspace: &Path) -> Result<String, String> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    // Unique across restarts and between several open windows.
    let id = format!("chat-{:x}-{:x}", now.as_nanos(), std::process::id());
    let mut chat = NewChat::new(id.clone(), title, model);
    chat.workspace = Some(PathBuf::from(workspace));
    store.create(chat).map_err(|error| error.to_string())?;
    Ok(id)
}

impl App {
    /// Fills the sidebar at startup and stays on the start page.
    pub(crate) fn load_chats(&mut self) {
        let Some(settings) = &self.settings_store else { return };
        match open(settings).and_then(|store| Ok((load(&store)?, store))) {
            Ok((chats, store)) => {
                for chat in chats {
                    self.chats.push(chat);
                }
                self.chats.start_new();
                self.chat_store = Some(store);
            }
            Err(error) => {
                self.settings_error = Some(format!("Chats are not saved in this run: {error}").into());
            }
        }
    }

    /// Writes a rename through to the store.
    pub(crate) fn persist_title(&mut self, id: ChatId, cx: &mut gpui_kit::Context<Self>) {
        let Some(chat) = self.chats.get(id) else { return };
        let (Some(store), Some(stored)) = (&self.chat_store, &chat.stored) else {
            return;
        };
        if let Err(error) = store.rename(stored, &chat.title) {
            self.session_notice(id, &format!("The new name was not saved: {error}"), cx);
        }
    }

    /// Removes a deleted chat from the store. A session that is still shutting
    /// down cannot bring it back: the store remembers deleted ids.
    pub(crate) fn forget_stored(&mut self, stored: Option<String>) {
        if let (Some(store), Some(stored)) = (&self.chat_store, stored)
            && let Err(error) = store.delete(&stored)
        {
            self.settings_error = Some(format!("A deleted chat could not be removed from disk: {error}").into());
        }
    }
}
