//! Made-up chats for reviewing the design. Loaded only with `--mock`.
//!
//! Each chat is built like a real one: the user's prompts plus the session
//! events of their runs, folded by the backend's reducer.

use std::path::PathBuf;
use std::time::Duration;

use mc_runtime::{
    AgentEvent, ApprovalRequest, ChangeKind, CommandResult, FinishReason, ResultOrigin, RunId, RunState, RunSummary,
    SessionEvent, UncommittedChange, Usage,
};

use crate::chat::{Chat, Chats};

/// Builds one mock chat from prompts and the events of their runs.
pub(crate) struct Mock {
    chat: Chat,
    run: RunId,
    approvals: u64,
}

impl Mock {
    pub(crate) fn new(title: &str, folder: Option<&str>) -> Self {
        let mut chat = Chat::titled(title);
        chat.project_folder = folder.map(Into::into);
        Self {
            chat,
            run: 0,
            approvals: 0,
        }
    }

    pub(crate) fn event(mut self, event: SessionEvent) -> Self {
        self.chat.apply(&event);
        self
    }

    pub(crate) fn agent(self, event: AgentEvent) -> Self {
        let run = self.run;
        self.event(SessionEvent::Agent { run, event })
    }

    pub(crate) fn state(self, state: RunState) -> Self {
        let run = self.run;
        self.event(SessionEvent::RunState { run, state })
    }

    pub(crate) fn user(mut self, text: &str) -> Self {
        self.chat.push_prompt(text, Vec::new());
        self
    }

    pub(crate) fn start(mut self) -> Self {
        self.run += 1;
        let run = self.run;
        self.event(SessionEvent::RunStarted { run }).state(RunState::Running)
    }

    pub(crate) fn text(self, text: &str) -> Self {
        self.agent(AgentEvent::TextDelta(text.to_owned()))
    }

    /// A short run that only answers. Like the older mock, it leaves no end line.
    pub(crate) fn answer(self, text: &str) -> Self {
        self.start().text(text).state(RunState::Finished)
    }

    /// A tool call whose arguments arrived and which is executing.
    pub(crate) fn call(self, id: &str, name: &str, arguments: &str) -> Self {
        let (id, name) = (id.to_owned(), name.to_owned());
        self.agent(AgentEvent::ToolStarted {
            id: id.clone(),
            name: name.clone(),
        })
        .agent(AgentEvent::ToolArgsDelta {
            id: id.clone(),
            delta: arguments.to_owned(),
        })
        .agent(AgentEvent::ToolRunning { id, name })
    }

    /// A finished tool call. `exit` makes it a command with that exit code.
    pub(crate) fn tool(self, id: &str, name: &str, arguments: &str, output: &str, exit: Option<i32>) -> Self {
        self.call(id, name, arguments).agent(AgentEvent::ToolResult {
            id: id.to_owned(),
            name: name.to_owned(),
            text: output.to_owned(),
            is_error: false,
            origin: ResultOrigin::Tool,
            command: exit.map(|code| CommandResult::exited(code, Duration::from_millis(200), false)),
            tokens: None,
        })
    }

    /// A `run` call that waits for the user's approval.
    #[cfg(test)]
    pub(crate) fn approval(self, id: &str, command: &str, folder: &str) -> Self {
        self.approval_because(id, command, folder, None)
    }

    /// Like [`Self::approval`], with the model's reason for the command.
    pub(crate) fn approval_because(mut self, id: &str, command: &str, folder: &str, why: Option<&str>) -> Self {
        self.approvals += 1;
        let request = ApprovalRequest {
            kind: mc_runtime::ApprovalKind::Command,
            id: self.approvals,
            run: self.run,
            call_id: id.to_owned(),
            command: command.to_owned(),
            reason: why.map(str::to_owned),
            cwd: PathBuf::from(folder),
        };
        let arguments = match why {
            Some(why) => serde_json::json!({ "cmd": command, "why": why }),
            None => serde_json::json!({ "cmd": command }),
        }
        .to_string();
        self.call(id, "run", &arguments)
            .event(SessionEvent::ApprovalRequested(request))
            .state(RunState::AwaitingApproval)
    }

    /// A sandboxed command that wants to reach a host that is on no list.
    pub(crate) fn network_approval(mut self, id: &str, command: &str, host: &str, port: u16, folder: &str) -> Self {
        self.approvals += 1;
        let request = ApprovalRequest {
            kind: mc_runtime::ApprovalKind::Network(mc_runtime::NetworkTarget {
                host: host.to_owned(),
                port,
            }),
            id: self.approvals,
            run: self.run,
            call_id: id.to_owned(),
            command: command.to_owned(),
            reason: Some(format!("network access to {host}:{port}")),
            cwd: PathBuf::from(folder),
        };
        let arguments = serde_json::json!({ "cmd": command }).to_string();
        self.call(id, "run", &arguments)
            .event(SessionEvent::ApprovalRequested(request))
            .state(RunState::AwaitingApproval)
    }

    pub(crate) fn finish(self, reason: FinishReason) -> Self {
        let state = match reason {
            FinishReason::Done => RunState::Finished,
            FinishReason::Interrupted => RunState::Cancelled,
            _ => RunState::Failed,
        };
        self.state(state).agent(AgentEvent::Finished(RunSummary {
            reason,
            turns: 1,
            usage: Usage::default(),
            usd: 0.0,
            undelivered: Vec::new(),
        }))
    }

    /// The full change list after `call_id` changed files.
    pub(crate) fn changes(self, call_id: &str, changes: Vec<UncommittedChange>) -> Self {
        let run = self.run;
        self.event(SessionEvent::ChangesUpdated {
            run,
            call_id: call_id.to_owned(),
            changes,
        })
    }

    pub(crate) fn expand(mut self, call_id: &str) -> Self {
        self.chat.expanded_tools.insert(call_id.to_owned());
        self
    }

    #[cfg(test)]
    pub(crate) fn chat_ref(&self) -> &Chat {
        &self.chat
    }

    pub(crate) fn chat(self) -> Chat {
        aged(self.chat)
    }
}

/// The newest chat comes last; it is open when the app starts.
pub fn chats() -> Chats {
    Chats::with(vec![
        Mock::new(
            "Release notes",
            None,
        )
                .user("Draft release notes from the last commits.")
                .start()
                .finish(FinishReason::Error("The provider did not answer.".into()))
        .chat()
        ,
        Mock::new(
            "Recipe app ideas",
            None,
        )
                .user("Any ideas for a small recipe app?")
                .start()
                .text(
                    "Sure. Start small:\n\n\
                     1. Add and show recipes\n\
                     2. Search by ingredient\n\
                     3. Scale servings\n\n\
                     The shopping list can come later.",
                )
                .finish(FinishReason::Done)
        .chat()
        ,
        Mock::new(
            "Why does my Rust project build so slowly even though it is small?",
            Some("projects/rust-sandbox"),
        )
                .user(
                    "Why does my Rust project build so slowly even though it is small? \
                     The first build took several minutes, after that it is much \
                     faster. Is something set up wrong?",
                )
                .answer(
                    "That is normal. On the first build Cargo also compiles every \
                     library your project uses. A graphical interface brings in a lot \
                     of them.\n\n\
                     After that only the changed parts are rebuilt. A release build \
                     takes longer to compile but runs faster.",
                )
                .user("What is the difference between debug and release?")
                .answer(
                    "A debug build compiles quickly and is good for finding bugs. The \
                     compiler barely optimizes it.\n\n\
                     A release build is heavily optimized. It takes longer to build, \
                     but the program runs much faster. You notice that especially with \
                     a graphical interface.\n\n\
                     ```bash\n\
                     cargo run\n\
                     cargo run --release\n\
                     ```",
                )
                .user("Can I still make the debug build a bit faster?")
                .answer(
                    "Yes. You can optimize only the libraries, so your own code stays \
                     easy to debug. Put this into `Cargo.toml`:\n\n\
                     ```toml\n\
                     [profile.dev.package.\"*\"]\n\
                     opt-level = 2\n\
                     ```\n\n\
                     The next build takes longer because every library is rebuilt.",
                )
                .user("Do I have to rebuild everything afterwards?")
                .answer(
                    "Cargo does that by itself on the next run. You do not have to \
                     delete anything.\n\n\
                     Later builds are short again as long as the libraries stay the \
                     same.",
                )
                .user("Got it, I will try it.")
                .start()
                .tool(
                    "build-test",
                    "run",
                    "{\"cmd\":\"cargo test --test parser\",\"timeout_ms\":15000}",
                    "exit 101 · 0.2s\nerror: no test target named `parser` in default-run packages\nhelp: available test targets: commands",
                    Some(101),
                )
                .expand("build-test")
                .finish(FinishReason::Interrupted)
        .chat()
        ,
        Mock::new(
            "Command approval",
            Some("projects/parser"),
        )
                .user("Please run the command parser tests.")
                .start()
                .approval_because(
                    "approve-test",
                    "cargo test --test commands -- --nocapture",
                    "projects/parser",
                    Some("Runs the command tests to check the parser fix."),
                )
        .chat()
        ,
        Mock::new(
            "Network access",
            Some("projects/parser"),
        )
                .user("Add serde and build again.")
                .start()
                .network_approval(
                    "fetch-crates",
                    "cargo build",
                    "static.crates-mirror.example",
                    443,
                    "projects/parser",
                )
        .chat()
        ,
        Mock::new(
            "Parser crash",
            Some("projects/parser"),
        )
                .user("My parser crashes on empty input. Can you help?")
                .answer(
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
                )
                .user("Great. Can you write a test for it too?")
                .answer(
                    "Here you go:\n\n\
                     ```rust\n\
                     #[test]\n\
                     fn empty_line_has_no_first_word() {\n    \
                         assert_eq!(first_word(\"   \"), None);\n\
                     }\n\
                     ```\n\n\
                     The test checks a line made of spaces only.",
                )
                .user(
                    "Now the parser should also understand commands with arguments, \
                     for example `open file.txt`.",
                )
                .answer(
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
                )
                .user("Can the two cases be told apart?")
                .answer(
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
                )
                .user("How do I test all cases without repeating myself?")
                .answer(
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
                )
                .user("And what about file names that contain spaces?")
                .answer(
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
                )
                .user("Thanks!")
                .user("Please add that straight to my files.")
                .start()
                .tool(
                    "parser-read",
                    "read",
                    "{\"path\":\"src/parser.rs\"}",
                    "[src/parser.rs#7C1E]\n1:fn first_word(line: &str) -> &str {\n2:    line.split_whitespace().next().unwrap()\n3:}",
                    None,
                )
                .tool(
                    "parser-test",
                    "run",
                    "{\"cmd\":\"cargo test\"}",
                    "exit 0 · 0.4s\nrunning 2 tests\ntest tests::parses_help ... ok\ntest tests::parses_open ... ok\ntest result: ok. 2 passed; 0 failed",
                    Some(0),
                )
                .call(
                    "parser-edit",
                    "edit",
                    "{\"input\":\"[src/parser.rs#7C1E]\\nPUT 1.=3:\\n+fn first_word(line: &str) -> Option<&str> {\\n+    line.split_whitespace().next()\\n+}\"}",
                )
                .changes("parser-edit", parser_changes())
        .chat()
        ,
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
    let output = "mock output line\n".repeat(20);
    let mut mock = Mock::new("Mock: very long chat (made-up data)", Some("projects/long-mock"));
    for turn in 0..TURNS {
        mock = mock.user(&format!("Mock question {turn}: what happens next?")).start();
        for step in 0..2 {
            let file = format!("src/mock_{turn}.rs");
            let calls = [
                ("read", serde_json::json!({ "path": file }), None),
                (
                    "run",
                    serde_json::json!({ "cmd": format!("cargo test mock_{turn}") }),
                    Some(0),
                ),
                (
                    "edit",
                    serde_json::json!({ "input": format!("[{file}#0000]\nPUT 1.=1:\n+mock\n") }),
                    None,
                ),
            ];
            for (call, (name, arguments, exit)) in calls.into_iter().enumerate() {
                let id = format!("long-{turn}-{step}-{call}");
                mock = mock.tool(&id, name, &arguments.to_string(), &output, exit);
            }
            let parts = match step {
                1 if turn == HUGE_TURN => 300,
                1 if turn % 10 == 0 => 8,
                _ => step,
            };
            mock = mock.text(&reply(turn, parts));
        }
        mock = mock.finish(FinishReason::Done);
    }
    mock.chat
}

fn aged(mut chat: Chat) -> Chat {
    // Made-up ages, so the sidebar shows every kind of time.
    let minutes = match chat.title.as_str() {
        "Release notes" => 3 * 24 * 60,
        "Recipe app ideas" => 26 * 60,
        "Command approval" => 5,
        "Parser crash" => 0,
        _ => 2 * 60,
    };
    chat.updated -= Duration::from_secs(minutes * 60);
    chat
}

fn parser_changes() -> Vec<UncommittedChange> {
    vec![
        change(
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
        ),
        change(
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
        ),
    ]
}

/// One modified file as the backend reports it, from its unified patch.
fn change(patch: &str) -> UncommittedChange {
    let path = patch
        .lines()
        .next()
        .and_then(|line| line.strip_prefix("--- a/"))
        .unwrap_or_default();
    let hunks = || patch.lines().skip_while(|line| !line.starts_with("@@"));
    let count = |sign: char| hunks().filter(|line| line.starts_with(sign)).count();
    UncommittedChange {
        call_id: "parser-edit".into(),
        tool: "edit".into(),
        kind: ChangeKind::Modified,
        old_path: Some(path.into()),
        new_path: Some(path.into()),
        before: None,
        after: None,
        patch: patch.into(),
        patch_bytes: patch.len(),
        patch_lines: patch.lines().count(),
        added_lines: count('+'),
        removed_lines: count('-'),
        truncated: false,
        truncation_reason: None,
    }
}
