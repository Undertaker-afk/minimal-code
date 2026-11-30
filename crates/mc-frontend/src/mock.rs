//! Made-up chats for reviewing the design. Loaded only with `--mock`.

use crate::activity::Activity;
use crate::approval::Approval;
use crate::changes::ChangedFile;
use crate::chat::{Chat, Chats, Message};
use crate::run::{FinishReason, ToolCall, ToolState};

/// The newest chat comes last; it is open when the app starts.
pub fn chats() -> Chats {
    Chats::with(vec![
        chat(
            "Release notes",
            None,
            vec![
                Message::user("Draft release notes from the last commits."),
                Message::finished(FinishReason::Error("The provider did not answer.".into())),
            ],
        ),
        chat(
            "Recipe app ideas",
            None,
            vec![
                Message::user("Any ideas for a small recipe app?"),
                Message::assistant(
                    "Sure. Start small:\n\n\
                     1. Add and show recipes\n\
                     2. Search by ingredient\n\
                     3. Scale servings\n\n\
                     The shopping list can come later.",
                ),
                Message::finished(FinishReason::Done),
            ],
        ),
        chat(
            "Why does my Rust project build so slowly even though it is small?",
            Some("projects/rust-sandbox"),
            vec![
                Message::user(
                    "Why does my Rust project build so slowly even though it is small? \
                     The first build took several minutes, after that it is much \
                     faster. Is something set up wrong?",
                ),
                Message::assistant(
                    "That is normal. On the first build Cargo also compiles every \
                     library your project uses. A graphical interface brings in a lot \
                     of them.\n\n\
                     After that only the changed parts are rebuilt. A release build \
                     takes longer to compile but runs faster.",
                ),
                Message::user("What is the difference between debug and release?"),
                Message::assistant(
                    "A debug build compiles quickly and is good for finding bugs. The \
                     compiler barely optimizes it.\n\n\
                     A release build is heavily optimized. It takes longer to build, \
                     but the program runs much faster. You notice that especially with \
                     a graphical interface.\n\n\
                     ```bash\n\
                     cargo run\n\
                     cargo run --release\n\
                     ```",
                ),
                Message::user("Can I still make the debug build a bit faster?"),
                Message::assistant(
                    "Yes. You can optimize only the libraries, so your own code stays \
                     easy to debug. Put this into `Cargo.toml`:\n\n\
                     ```toml\n\
                     [profile.dev.package.\"*\"]\n\
                     opt-level = 2\n\
                     ```\n\n\
                     The next build takes longer because every library is rebuilt.",
                ),
                Message::user("Do I have to rebuild everything afterwards?"),
                Message::assistant(
                    "Cargo does that by itself on the next run. You do not have to \
                     delete anything.\n\n\
                     Later builds are short again as long as the libraries stay the \
                     same.",
                ),
                Message::user("Got it, I will try it."),
                Message::tool(ToolCall {
                    id: "build-test".into(),
                    name: "run".into(),
                    summary: "cargo test --test parser".into(),
                    arguments: "{\"cmd\":\"cargo test --test parser\",\"timeout_ms\":15000}".into(),
                    output: "exit 101 · 0.2s\nerror: no test target named `parser` in default-run packages\nhelp: available test targets: commands".into(),
                    exit_code: Some(101),
                    state: ToolState::Failed,
                    expanded: true,
                }),
                Message::finished(FinishReason::Interrupted),
            ],
        ),
        chat(
            "Command approval",
            Some("projects/parser"),
            vec![
                Message::user("Please run the command parser tests."),
                Message::approval(Approval::new(
                    "cargo test --test commands -- --nocapture",
                    "projects/parser",
                )),
            ],
        ),
        chat(
            "Parser crash",
            Some("projects/parser"),
            vec![
                Message::user("My parser crashes on empty input. Can you help?"),
                Message::assistant(
                    "The cause is probably this line:\n\n\
                     ```rust\n\
                     fn first_word(line: &str) -> &str {\n    \
                         line.split_whitespace().next().unwrap()\n\
                     }\n\
                     ```\n\n\
                     An empty line has no first word, so `unwrap` panics. This keeps \
                     the function safe:\n\n\
                     ```rust\n\
                     fn first_word(line: &str) -> Option<&str> {\n    \
                         line.split_whitespace().next()\n\
                     }\n\
                     ```",
                ),
                Message::user("Great. Can you write a test for it too?"),
                Message::assistant(
                    "Here you go:\n\n\
                     ```rust\n\
                     #[test]\n\
                     fn empty_line_has_no_first_word() {\n    \
                         assert_eq!(first_word(\"   \"), None);\n\
                     }\n\
                     ```\n\n\
                     The test checks a line made of spaces only.",
                ),
                Message::user(
                    "Now the parser should also understand commands with arguments, \
                     for example `open file.txt`.",
                ),
                Message::assistant(
                    "Then a type for commands pays off. The compiler can check that \
                     you do not forget a case:\n\n\
                     ```rust\n\
                     #[derive(Debug, PartialEq)]\n\
                     enum Command<'a> {\n    \
                         Open(&'a str),\n    \
                         Help,\n    \
                         Unknown(&'a str),\n\
                     }\n\n\
                     fn parse(line: &str) -> Option<Command<'_>> {\n    \
                         let mut words = line.split_whitespace();\n    \
                         let name = words.next()?;\n    \
                         Some(match name {\n        \
                             \"open\" => Command::Open(words.next()?),\n        \
                             \"help\" => Command::Help,\n        \
                             other => Command::Unknown(other),\n    \
                         })\n\
                     }\n\
                     ```\n\n\
                     Here `None` means the line is empty, or `open` has no file name.",
                ),
                Message::user("Can the two cases be told apart?"),
                Message::assistant(
                    "Yes. Return a `Result` instead of an `Option` and describe the \
                     errors with a second type:\n\n\
                     ```rust\n\
                     #[derive(Debug, PartialEq)]\n\
                     enum ParseError {\n    \
                         Empty,\n    \
                         MissingFileName,\n\
                     }\n\n\
                     // In parse():\n\
                     let name = words.next().ok_or(ParseError::Empty)?;\n\
                     let file = words.next().ok_or(ParseError::MissingFileName)?;\n\
                     ```\n\n\
                     Now every error can show its own clear message.",
                ),
                Message::user("How do I test all cases without repeating myself?"),
                Message::assistant(
                    "With a small table of inputs and expected results:\n\n\
                     ```rust\n\
                     #[test]\n\
                     fn parses_commands() {\n    \
                         let cases = [\n        \
                             (\"help\", Ok(Command::Help)),\n        \
                             (\"open a.txt\", Ok(Command::Open(\"a.txt\"))),\n        \
                             (\"open\", Err(ParseError::MissingFileName)),\n        \
                             (\"\", Err(ParseError::Empty)),\n    \
                         ];\n    \
                         for (input, expected) in cases {\n        \
                             assert_eq!(parse(input), expected, \"input: {input:?}\");\n    \
                         }\n\
                     }\n\
                     ```\n\n\
                     A new case is then just one more line.",
                ),
                Message::user("And what about file names that contain spaces?"),
                Message::assistant(
                    "Splitting at spaces is not enough then. The simplest fix is to \
                     take everything after the command name as the file name:\n\n\
                     ```rust\n\
                     let (name, rest) = line\n    \
                         .trim()\n    \
                         .split_once(' ')\n    \
                         .unwrap_or((line.trim(), \"\"));\n\
                     let file = rest.trim();\n\
                     ```\n\n\
                     If you want several arguments later, you need quoting. A ready-made \
                     library is usually the better choice then.",
                ),
                Message::user("Thanks!"),
                Message::user("Please add that straight to my files."),
                Message::activity(Activity::Thinking, "Thinking …"),
                Message::tool(ToolCall {
                    id: "parser-read".into(),
                    name: "read".into(),
                    summary: "src/parser.rs".into(),
                    arguments: "{\"path\":\"src/parser.rs\"}".into(),
                    output: "[src/parser.rs#7C1E]\n1:fn first_word(line: &str) -> &str {\n2:    line.split_whitespace().next().unwrap()\n3:}".into(),
                    exit_code: None,
                    state: ToolState::Succeeded,
                    expanded: false,
                }),
                Message::tool(ToolCall {
                    id: "parser-test".into(),
                    name: "run".into(),
                    summary: "cargo test".into(),
                    arguments: "{\"cmd\":\"cargo test\"}".into(),
                    output: "exit 0 · 0.4s\nrunning 2 tests\ntest tests::parses_help ... ok\ntest tests::parses_open ... ok\ntest result: ok. 2 passed; 0 failed".into(),
                    exit_code: Some(0),
                    state: ToolState::Succeeded,
                    expanded: false,
                }),
                Message::tool(ToolCall {
                    id: "parser-edit".into(),
                    name: "edit".into(),
                    summary: "src/parser.rs".into(),
                    arguments: "{\"input\":\"[src/parser.rs#7C1E]\\nPUT 1.=3:\\n+fn first_word(line: &str) -> Option<&str> {\\n+    line.split_whitespace().next()\\n+}\"}".into(),
                    output: String::new(),
                    exit_code: None,
                    state: ToolState::Running,
                    expanded: false,
                }),
            ],
        ),
    ])
}

/// About 2000 made-up messages to check performance with `--mock --long`:
/// long replies, code blocks, many tool calls and one very large reply.
pub fn long_chat() -> Chat {
    const TURNS: usize = 200;
    // Near the end, so a short scroll up reaches it.
    const HUGE_TURN: usize = TURNS - 10;
    let paragraph = "This is made-up mock text that only fills the transcript. It talks about \
                     parsers, tests and build times without meaning anything. ";
    let reply = |turn: usize, parts: usize| {
        let mut text = format!("**Mock reply {turn}** with `inline code`.\n\n");
        for part in 0..parts {
            text.push_str(&format!(
                "{}\n\n```rust\n// Mock code {turn}.{part}\nfn mock_{turn}_{part}(input: &str) -> usize {{\n    \
                 input.split_whitespace().count()\n}}\n```\n\n",
                paragraph.repeat(4)
            ));
        }
        text
    };
    let mut messages = Vec::new();
    for turn in 0..TURNS {
        messages.push(Message::user(&format!("Mock question {turn}: what happens next?")));
        for step in 0..2 {
            for (call, name) in ["read", "run", "edit"].into_iter().enumerate() {
                messages.push(Message::tool(ToolCall {
                    id: format!("long-{turn}-{step}-{call}"),
                    name: name.into(),
                    summary: format!("src/mock_{turn}.rs"),
                    arguments: format!("{{\"mock\":{turn}}}"),
                    output: "mock output line\n".repeat(20),
                    exit_code: (name == "run").then_some(0),
                    state: ToolState::Succeeded,
                    expanded: false,
                }));
            }
            let parts = match step {
                1 if turn == HUGE_TURN => 300,
                1 if turn % 10 == 0 => 8,
                _ => step,
            };
            messages.push(Message::assistant(&reply(turn, parts)));
        }
        messages.push(Message::finished(FinishReason::Done));
    }
    let mut chat = Chat::titled("Mock: very long chat (made-up data)", messages);
    chat.project_folder = Some("projects/long-mock".into());
    chat
}

fn chat(title: &str, folder: Option<&str>, messages: Vec<Message>) -> Chat {
    let mut chat = Chat::titled(title, messages);
    chat.project_folder = folder.map(Into::into);
    // Made-up ages, so the sidebar shows every kind of time.
    let minutes = match title {
        "Release notes" => 3 * 24 * 60,
        "Recipe app ideas" => 26 * 60,
        "Command approval" => 5,
        "Parser crash" => 0,
        _ => 2 * 60,
    };
    chat.updated -= std::time::Duration::from_secs(minutes * 60);
    if matches!(title, "Parser crash" | "Command approval") {
        chat.active_run = chat
            .messages
            .iter()
            .rposition(|message| matches!(message.author, crate::chat::Author::User))
            .map(|index| index + 1);
    }
    if title == "Parser crash" {
        chat.changes = parser_changes();
        chat.messages.push(Message::changes());
    }
    chat
}

fn parser_changes() -> Vec<ChangedFile> {
    vec![
        ChangedFile::from_patch(
            "--- a/src/parser.rs
+++ b/src/parser.rs
@@ -1,18 +1,28 @@
-pub fn first_word(line: &str) -> &str {
-    line.split_whitespace().next().unwrap()
+pub fn first_word(line: &str) -> Option<&str> {
+    line.split_whitespace().next()
 }
\x20
 #[derive(Debug, PartialEq)]
 pub enum Command<'a> {
     Open(&'a str),
     Help,
     Unknown(&'a str),
 }
\x20
-pub fn parse(line: &str) -> Option<Command<'_>> {
-    let mut words = line.split_whitespace();
-    let name = words.next()?;
-    Some(match name {
-        \"open\" => Command::Open(words.next()?),
+#[derive(Debug, PartialEq)]
+pub enum ParseError {
+    Empty,
+    MissingFileName,
+}
+
+pub fn parse(line: &str) -> Result<Command<'_>, ParseError> {
+    let line = line.trim();
+    let (name, rest) = line.split_once(' ').unwrap_or((line, \"\"));
+    if name.is_empty() {
+        return Err(ParseError::Empty);
+    }
+    Ok(match name {
+        \"open\" if rest.trim().is_empty() => return Err(ParseError::MissingFileName),
+        \"open\" => Command::Open(rest.trim()),
         \"help\" => Command::Help,
         other => Command::Unknown(other),
",
        )
        .expect("valid mock diff"),
        ChangedFile::from_patch(
            "--- a/tests/commands.rs
+++ b/tests/commands.rs
@@ -1,11 +1,20 @@
-use parser::{Command, parse};
+use parser::{Command, ParseError, first_word, parse};
\x20
 #[test]
-fn parses_help() {
-    assert_eq!(parse(\"help\"), Some(Command::Help));
+fn empty_line_has_no_first_word() {
+    assert_eq!(first_word(\"   \"), None);
 }
\x20
 #[test]
-fn parses_open() {
-    assert_eq!(parse(\"open a.txt\"), Some(Command::Open(\"a.txt\")));
+fn parses_commands() {
+    let cases = [
+        (\"help\", Ok(Command::Help)),
+        (\"open a.txt\", Ok(Command::Open(\"a.txt\"))),
+        (\"open my notes.txt\", Ok(Command::Open(\"my notes.txt\"))),
+        (\"open\", Err(ParseError::MissingFileName)),
+        (\"\", Err(ParseError::Empty)),
+    ];
+    for (input, expected) in cases {
+        assert_eq!(parse(input), expected, \"input: {input:?}\");
+    }
 }
",
        )
        .expect("valid mock diff"),
    ]
}
