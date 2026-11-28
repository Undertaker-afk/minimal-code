//! Cheap chat titles (PLAN.md §21.8, §21.9). A configured `title` role model names a chat from its first
//! finished turn; without a role, or on any failure, the first line of the opening prompt is used locally
//! and no provider is called. Generation is always detached from the run.

use std::{sync::Arc, time::Duration};

use async_trait::async_trait;
use futures_util::StreamExt;
use mc_llm::{ContentBlock, Event, Message, Provider, Request};

/// Longest title kept, in characters. Matches the title limit in `SqliteChatStore`.
pub const TITLE_MAX_CHARS: usize = 200;
/// Longest prompt/reply excerpt sent to the title model.
const SOURCE_MAX_CHARS: usize = 1200;
/// A title request is best-effort; never let a stalled provider hold the task open.
const GENERATION_TIMEOUT: Duration = Duration::from_secs(8);
const TITLE_INSTRUCTIONS: &str =
    "Write a short, descriptive title for this chat. Reply with only the title, at most eight words, no quotes.";

/// Local fallback shared with `SqliteChatStore::create`/`reopen`: first line of the prompt, truncated.
pub fn title_from_prompt(prompt: &str) -> String {
    let first_line = prompt.lines().next().unwrap_or_default();
    let cleaned: String = first_line
        .chars()
        .filter(|c| !c.is_control())
        .take(TITLE_MAX_CHARS)
        .collect();
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        "New chat".to_owned()
    } else {
        cleaned.to_owned()
    }
}

/// Normalizes a model-written title to one clean line. `None` means "use the fallback".
fn sanitize_title(raw: &str) -> Option<String> {
    let first_line = raw.lines().next().unwrap_or_default();
    let cleaned: String = first_line.chars().filter(|c| !c.is_control()).collect();
    let cleaned = cleaned.trim().trim_matches('"').trim();
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned.chars().take(TITLE_MAX_CHARS).collect())
    }
}

fn excerpt(text: &str) -> String {
    text.chars().take(SOURCE_MAX_CHARS).collect()
}

/// Produces a chat title from the opening prompt and the first reply. `None` falls back to
/// [`title_from_prompt`]; implementors must never block the caller's run task.
#[async_trait]
pub trait TitleGenerator: Send + Sync {
    async fn generate(&self, prompt: &str, reply: &str) -> Option<String>;
}

/// Default generator: one tiny, tool-free request to the configured `title` role model.
pub struct ModelTitleGenerator {
    model: String,
    provider: Arc<dyn Provider>,
}

impl ModelTitleGenerator {
    pub fn new(model: impl Into<String>, provider: Arc<dyn Provider>) -> Self {
        Self {
            model: model.into(),
            provider,
        }
    }

    pub fn model(&self) -> &str {
        &self.model
    }
}

#[async_trait]
impl TitleGenerator for ModelTitleGenerator {
    async fn generate(&self, prompt: &str, reply: &str) -> Option<String> {
        let body = format!("User: {}\n\nAssistant: {}", excerpt(prompt), excerpt(reply));
        let request = Request {
            model: self.model.clone(),
            system: vec![ContentBlock::Text(TITLE_INSTRUCTIONS.into())],
            tools: Vec::new(),
            messages: vec![Message::User {
                content: vec![ContentBlock::Text(body)],
            }],
            cache_breakpoints: Vec::new(),
            effort: None,
            max_tokens: 64,
            prompt_cache_key: None,
            previous_response_id: None,
        };
        let collect = async {
            let mut stream = self.provider.stream(request);
            let mut text = String::new();
            while let Some(event) = stream.next().await {
                match event {
                    Ok(Event::TextDelta(delta)) => {
                        if text.len() < SOURCE_MAX_CHARS {
                            text.push_str(&delta);
                        }
                    }
                    Ok(Event::Stop(_)) => break,
                    Ok(_) => {}
                    Err(_) => return None,
                }
            }
            sanitize_title(&text)
        };
        tokio::time::timeout(GENERATION_TIMEOUT, collect).await.ok().flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_uses_first_line_and_bounds_length() {
        assert_eq!(title_from_prompt("Hello world\nsecond line"), "Hello world");
        assert_eq!(title_from_prompt("   \nnext"), "New chat");
        assert_eq!(title_from_prompt(""), "New chat");
        let long = "x".repeat(TITLE_MAX_CHARS + 50);
        assert_eq!(title_from_prompt(&long).chars().count(), TITLE_MAX_CHARS);
    }

    #[test]
    fn sanitize_strips_quotes_and_controls() {
        assert_eq!(
            sanitize_title("\"A fine title\"\nmore").as_deref(),
            Some("A fine title")
        );
        assert_eq!(sanitize_title("  \n  "), None);
        assert_eq!(sanitize_title("a\u{0007}b").as_deref(), Some("ab"));
    }

    #[test]
    fn excerpt_never_splits_a_character() {
        let text = "é".repeat(SOURCE_MAX_CHARS + 10);
        let out = excerpt(&text);
        assert_eq!(out.chars().count(), SOURCE_MAX_CHARS);
        assert!(out.chars().all(|c| c == 'é'));
    }
}
