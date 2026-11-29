//! Shared composer metadata for slash commands and `@` file mentions (PLAN.md §12.7, B7 in
//! `docs/frontend-integration.md`).
//!
//! The GPUI composer cannot depend on `mc-tui`, so the command table and the workspace mention logic live here.
//! Nothing in this module performs an edit or reads file contents: commands are executed locally by the client and
//! validated mentions become [`UserInput::File`] values that the regular attachment pipeline resolves and reads.
//!
//! * [`CommandSpec`] / [`commands`] / [`filter_commands`] / [`parse_command`] describe the slash commands the CLI
//!   and TUI support today. Ranking prefers a name match over a description match (PLAN.md §12.7).
//! * [`complete_path`] lists workspace-relative path candidates under the `mc-fs` policy: hidden and ignored paths
//!   are excluded, `..` and absolute paths cannot escape the root, the walk stops early at `limit`, and duplicate
//!   filenames carry a `parent_hint`.
//! * [`parse_mentions`] validates every mention before submit. [`ValidMention::to_user_input`] and [`prompt_inputs`]
//!   map the survivors to [`UserInput::File`] in draft order.

use std::{collections::HashMap, fmt, path::Path};

use mc_attach::UserInput;
use mc_core::PathKey;
use mc_fs::{AccessPolicy, FsError, WorkspaceFs, strip_verbatim_prefix, to_slash_string};

use crate::session::Mode;

/// All current commands are offered in both modes: the mode switches themselves must stay reachable.
const BOTH_MODES: &[Mode] = &[Mode::Build, Mode::Plan];
/// Matches the depth the TUI used, so the shared picker sees the same tree (mc-tui `composer.rs`).
const MAX_COMPLETION_DEPTH: usize = 12;
/// Scan a bounded superset of `limit` so sorting and duplicate detection stay deterministic without walking a
/// whole large repository.
const SCAN_MULTIPLIER: usize = 8;
const SCAN_CEILING: usize = 4_096;

/// One locally executed slash command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommandSpec {
    /// Exact token, including the leading `/` (for example `/model`).
    pub name: &'static str,
    /// Placeholder shown after the name; empty when the command takes no argument.
    pub args_hint: &'static str,
    /// One-line description shown in the palette and in `/help`.
    pub description: &'static str,
    /// Whether the palette may offer this command while a run is in flight.
    pub available_while_running: bool,
    /// Modes in which the command may be offered.
    pub modes: &'static [Mode],
}

/// The command table shared by the GPUI palette, the TUI and the CLI. Includes the commands the terminal
/// clients support today, plus `/continue` (maps to [`Session::continue_run`](crate::Session::continue_run)).
/// `/quit` and `/exit` are two spellings of the same exit action.
pub fn commands() -> &'static [CommandSpec] {
    &[
        CommandSpec {
            name: "/help",
            args_hint: "",
            description: "Show available commands",
            available_while_running: true,
            modes: BOTH_MODES,
        },
        CommandSpec {
            name: "/model",
            args_hint: "<id>",
            description: "List or switch models",
            available_while_running: false,
            modes: BOTH_MODES,
        },
        CommandSpec {
            name: "/plan",
            args_hint: "",
            description: "Inspect and plan without making changes",
            available_while_running: false,
            modes: BOTH_MODES,
        },
        CommandSpec {
            name: "/build",
            args_hint: "",
            description: "Enable workspace changes and approved commands",
            available_while_running: false,
            modes: BOTH_MODES,
        },
        CommandSpec {
            name: "/continue",
            args_hint: "",
            description: "Continue the last stopped run",
            available_while_running: false,
            modes: BOTH_MODES,
        },
        CommandSpec {
            name: "/goal",
            args_hint: "<objective> --verify <command> | stop",
            description: "Loop until a verify command passes",
            available_while_running: true,
            modes: BOTH_MODES,
        },
        CommandSpec {
            name: "/tasks",
            args_hint: "",
            description: "Show the session task list",
            available_while_running: true,
            modes: BOTH_MODES,
        },
        CommandSpec {
            name: "/thinking",
            args_hint: "",
            description: "Toggle the reasoning summary",
            available_while_running: true,
            modes: BOTH_MODES,
        },
        CommandSpec {
            name: "/clear",
            args_hint: "",
            description: "Clear the terminal view",
            available_while_running: true,
            modes: BOTH_MODES,
        },
        CommandSpec {
            name: "/quit",
            args_hint: "",
            description: "Exit the session",
            available_while_running: true,
            modes: BOTH_MODES,
        },
        CommandSpec {
            name: "/exit",
            args_hint: "",
            description: "Exit the session",
            available_while_running: true,
            modes: BOTH_MODES,
        },
    ]
}

/// Commands matching `query`, ranked by name match before description match, then name and description.
/// A leading `/` in the query is ignored, matching is ASCII case-insensitive, and an empty query lists every
/// command alphabetically by name.
pub fn filter_commands(query: &str) -> Vec<&'static CommandSpec> {
    let needle = query.trim().trim_start_matches('/').to_ascii_lowercase();
    let mut ranked: Vec<(u8, &str, &str, &'static CommandSpec)> = commands()
        .iter()
        .filter_map(|spec| {
            let name = spec.name.trim_start_matches('/');
            let description = spec.description.to_ascii_lowercase();
            let score = if name == needle {
                0
            } else if name.starts_with(&needle) {
                1
            } else if name.contains(&needle) {
                2
            } else if description.starts_with(&needle) {
                3
            } else if description.contains(&needle) {
                4
            } else {
                return None;
            };
            Some((score, name, spec.description, spec))
        })
        .collect();
    ranked.sort_by(|a, b| (a.0, a.1, a.2).cmp(&(b.0, b.1, b.2)));
    ranked.into_iter().map(|(_, _, _, spec)| spec).collect()
}

/// A parsed, locally executed command. Text that is not a command returns `None`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParsedCommand {
    Help,
    /// `None` lists models; `Some(id)` switches to that model.
    Model(Option<String>),
    /// `/plan` or `/build`; both stay available so the client can switch either way.
    Mode(Mode),
    /// `/continue`. The client calls [`Session::continue_run`](crate::Session::continue_run).
    Continue,
    /// `/goal ...` (PLAN.md §21.6). The client calls [`Session::start_goal`](crate::Session::start_goal) or
    /// [`Session::stop_goal`](crate::Session::stop_goal), or shows [`Session::goal`](crate::Session::goal).
    Goal(GoalCommand),
    /// `/tasks`. The client shows [`crate::ChecklistView::render`] from [`crate::Session::checklist`].
    /// Available while a run is in flight.
    Tasks,
    Thinking,
    Clear,
    /// Both `/quit` and `/exit`.
    Quit,
}

/// The arguments of `/goal`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GoalCommand {
    /// `/goal`: show the current goal.
    Status,
    /// `/goal stop`.
    Stop,
    /// `/goal <objective> --verify <command>`. The client adds budgets (for example
    /// [`GoalBudgets::interactive`](crate::GoalBudgets::interactive)) and calls
    /// [`Session::start_goal`](crate::Session::start_goal).
    Start { goal: String, verify: String },
    /// Anything else; the text is a one-line usage message for the user.
    Invalid(&'static str),
}

const GOAL_USAGE: &str = "usage: /goal <objective> --verify <command> | /goal stop";

fn parse_goal(argument: &str) -> GoalCommand {
    match argument {
        "" => GoalCommand::Status,
        "stop" => GoalCommand::Stop,
        _ => {
            let split = argument
                .match_indices("--verify")
                .find(|(at, _)| {
                    let before = argument[..*at].chars().next_back();
                    let after = argument[*at + "--verify".len()..].chars().next();
                    before.is_none_or(char::is_whitespace) && after.is_none_or(char::is_whitespace)
                })
                .map(|(at, _)| (argument[..at].trim(), argument[at + "--verify".len()..].trim()));
            match split {
                Some((goal, verify)) if !goal.is_empty() && !verify.is_empty() => GoalCommand::Start {
                    goal: goal.to_owned(),
                    verify: verify.to_owned(),
                },
                _ => GoalCommand::Invalid(GOAL_USAGE),
            }
        }
    }
}

/// Parse one submitted line. Leading and trailing whitespace is ignored; `/model` keeps its trimmed argument
/// and other commands ignore trailing text (the same tolerance the CLI shows).
pub fn parse_command(line: &str) -> Option<ParsedCommand> {
    let line = line.trim();
    let (name, argument) = line
        .split_once(char::is_whitespace)
        .map_or((line, ""), |(name, rest)| (name, rest.trim()));
    match name {
        "/help" => Some(ParsedCommand::Help),
        "/model" => Some(ParsedCommand::Model(
            (!argument.is_empty()).then(|| argument.to_owned()),
        )),
        "/plan" => Some(ParsedCommand::Mode(Mode::Plan)),
        "/build" => Some(ParsedCommand::Mode(Mode::Build)),
        "/continue" => Some(ParsedCommand::Continue),
        "/goal" => Some(ParsedCommand::Goal(parse_goal(argument))),
        "/tasks" => Some(ParsedCommand::Tasks),
        "/thinking" => Some(ParsedCommand::Thinking),
        "/clear" => Some(ParsedCommand::Clear),
        "/quit" | "/exit" => Some(ParsedCommand::Quit),
        _ => None,
    }
}

/// One workspace-relative path offered by the `@` picker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathCandidate {
    /// Workspace-relative `/`-separated path, safe to insert after `@` (quoted by the client if it has spaces).
    pub relative: String,
    /// Short row label: the file or directory name.
    pub display: String,
    /// Parent directory to show when `display` occurs more than once; `"."` for a root-level name.
    pub parent_hint: Option<String>,
    pub is_dir: bool,
}

/// List path candidates for a partially typed `@` mention.
///
/// `prefix` may include or omit the leading `@` and may be quoted (`@"my dir/fi`). The query is matched against
/// the workspace-relative path, case-insensitively. Walking starts at the directory portion of the prefix when
/// there is one, respects the `mc-fs` ignore rules, and stops once a bounded superset of `limit` has been collected.
pub fn complete_path(root: &Path, prefix: &str, limit: usize) -> Vec<PathCandidate> {
    if limit == 0 {
        return Vec::new();
    }
    let Ok(fs) = WorkspaceFs::new(root) else {
        return Vec::new();
    };
    let query = mention_query(prefix);
    let needle = query.to_ascii_lowercase();
    let start = match query.rsplit_once('/') {
        Some((directory, _)) if !directory.is_empty() => directory.to_owned(),
        _ => ".".to_owned(),
    };
    // Starting the walk inside a hidden or protected directory would bypass the walker's own filters, so refuse
    // those prefixes explicitly. resolve_path also rejects `..` and absolute paths outside the workspace.
    let Ok(resolved_start) = fs.resolve_path(&start, AccessPolicy::WorkspaceOnly) else {
        return Vec::new();
    };
    if !resolved_start.in_workspace
        || fs.is_protected(&resolved_start.key).is_some()
        || resolved_start.key.0.split('/').any(|part| part.starts_with('.'))
    {
        return Vec::new();
    }
    // list_directory resolves through AccessPolicy::WorkspaceOnly and filters hidden/ignored entries with the
    // same walker the tools use.
    let Ok(walk) = fs.list_directory(&start, AccessPolicy::WorkspaceOnly, MAX_COMPLETION_DEPTH) else {
        return Vec::new();
    };
    let scan_cap = limit.saturating_mul(SCAN_MULTIPLIER).min(SCAN_CEILING).max(limit);
    let mut found: Vec<(String, String, bool)> = Vec::new();
    let mut basename_counts: HashMap<String, usize> = HashMap::new();

    for entry in walk.take(scan_cap) {
        let Ok(entry) = entry else { continue };
        if entry.depth() == 0 {
            continue;
        }
        let Some(kind) = entry.file_type() else { continue };
        let is_dir = kind.is_dir();
        if !is_dir && !kind.is_file() {
            continue; // symlinks and other special files are never mention candidates
        }
        let stripped = strip_verbatim_prefix(entry.path());
        let Ok(rel) = stripped.strip_prefix(fs.root()) else {
            continue;
        };
        let Ok(relative) = to_slash_string(rel) else {
            continue;
        };
        if !relative.to_ascii_lowercase().contains(&needle) {
            continue;
        }
        let display = relative.rsplit('/').next().unwrap_or(&relative).to_owned();
        *basename_counts.entry(display.to_ascii_lowercase()).or_insert(0) += 1;
        found.push((relative, display, is_dir));
    }

    found.sort_by(|a, b| a.0.cmp(&b.0));
    found.truncate(limit);
    found
        .into_iter()
        .map(|(relative, display, is_dir)| {
            let parent_hint =
                (basename_counts.get(&display.to_ascii_lowercase()).copied().unwrap_or(0) > 1).then(|| {
                    relative
                        .rsplit_once('/')
                        .map_or_else(|| ".".to_owned(), |(parent, _)| parent.to_owned())
                });
            PathCandidate {
                relative,
                display,
                parent_hint,
                is_dir,
            }
        })
        .collect()
}

/// A mention that resolved to an existing regular workspace file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidMention {
    /// The text after `@`, with any quotes removed.
    pub raw: String,
    /// Validated workspace-relative `/`-separated key.
    pub key: PathKey,
    /// Canonical path on disk.
    pub abs_path: std::path::PathBuf,
}

impl ValidMention {
    /// Attach the file by path; the attachment pipeline reads it and applies its own limits.
    pub fn to_user_input(&self) -> UserInput {
        UserInput::File {
            path: self.key.0.clone(),
        }
    }
}

/// Why a mention cannot be attached. The client should show these in the composer before submitting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MentionError {
    Empty { raw: String },
    UnclosedQuote { raw: String },
    OutsideWorkspace { raw: String },
    NotFound { raw: String },
    NotRegularFile { raw: String },
    Protected { raw: String, reason: String },
    Invalid { raw: String, reason: String },
}

impl MentionError {
    /// The offending mention text for diagnostics.
    pub fn raw(&self) -> &str {
        match self {
            Self::Empty { raw }
            | Self::UnclosedQuote { raw }
            | Self::OutsideWorkspace { raw }
            | Self::NotFound { raw }
            | Self::NotRegularFile { raw }
            | Self::Protected { raw, .. }
            | Self::Invalid { raw, .. } => raw,
        }
    }
}

impl fmt::Display for MentionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty { .. } => f.write_str("empty file mention"),
            Self::UnclosedQuote { .. } => f.write_str("unclosed quoted file mention"),
            Self::OutsideWorkspace { raw } => write!(f, "file mention {raw:?} escapes the workspace root"),
            Self::NotFound { raw } => write!(f, "file mention {raw:?} not found"),
            Self::NotRegularFile { raw } => write!(f, "file mention {raw:?} is not a regular file"),
            Self::Protected { raw, reason } => write!(f, "file mention {raw:?} is protected: {reason}"),
            Self::Invalid { raw, reason } => write!(f, "invalid file mention {raw:?}: {reason}"),
        }
    }
}

impl std::error::Error for MentionError {}

/// Validate every `@` mention in `text` against the workspace policy. Valid mentions are returned once each in
/// draft order; errors name the offending mention and never abort the others.
pub fn parse_mentions(text: &str, root: &Path) -> (Vec<ValidMention>, Vec<MentionError>) {
    let Ok(fs) = WorkspaceFs::new(root) else {
        return (
            Vec::new(),
            vec![MentionError::Invalid {
                raw: root.to_string_lossy().into_owned(),
                reason: "not a workspace directory".to_owned(),
            }],
        );
    };
    let mut errors = Vec::new();
    let spans = scan_mentions(text, &mut errors);
    let mut valid = Vec::new();
    for span in spans {
        match validate_mention(&fs, &span.raw) {
            Ok(mention) => {
                if !valid.iter().any(|existing: &ValidMention| existing.key == mention.key) {
                    valid.push(mention);
                }
            }
            Err(error) => errors.push(error),
        }
    }
    (valid, errors)
}

/// Turn the draft into typed attachment inputs, preserving the order of text and validated file mentions.
/// Invalid mentions are reported and omitted from the inputs.
pub fn prompt_inputs(text: &str, root: &Path) -> (Vec<UserInput>, Vec<MentionError>) {
    let Ok(fs) = WorkspaceFs::new(root) else {
        return (
            Vec::new(),
            vec![MentionError::Invalid {
                raw: root.to_string_lossy().into_owned(),
                reason: "not a workspace directory".to_owned(),
            }],
        );
    };
    let mut errors = Vec::new();
    let spans = scan_mentions(text, &mut errors);
    let mut inputs = Vec::new();
    let mut cursor = 0usize;
    for span in spans {
        if span.start > cursor && !text[cursor..span.start].trim().is_empty() {
            inputs.push(UserInput::Text(text[cursor..span.start].to_owned()));
        }
        match validate_mention(&fs, &span.raw) {
            Ok(mention) => inputs.push(mention.to_user_input()),
            Err(error) => errors.push(error),
        }
        cursor = span.end;
    }
    if cursor < text.len() && !text[cursor..].trim().is_empty() {
        inputs.push(UserInput::Text(text[cursor..].to_owned()));
    }
    (inputs, errors)
}

struct MentionSpan {
    /// Byte offset of the leading `@`.
    start: usize,
    /// Byte offset just past the mention (and past a closing quote).
    end: usize,
    raw: String,
}

fn scan_mentions(text: &str, errors: &mut Vec<MentionError>) -> Vec<MentionSpan> {
    let mut spans = Vec::new();
    let mut rest = text;
    let mut offset = 0usize;
    while let Some(index) = rest.find('@') {
        if index == 0 || rest[..index].ends_with(char::is_whitespace) {
            let after = &rest[index + 1..];
            if let Some(quoted) = after.strip_prefix('"') {
                let Some((raw, _tail)) = quoted.split_once('"') else {
                    errors.push(MentionError::UnclosedQuote { raw: after.to_owned() });
                    let advance = index + 1 + after.len();
                    offset += advance;
                    rest = &rest[advance..];
                    continue;
                };
                if raw.trim().is_empty() {
                    errors.push(MentionError::Empty { raw: format!("@{raw}") });
                } else {
                    spans.push(MentionSpan {
                        start: offset + index,
                        end: offset + index + raw.len() + 3, // @ + " + raw + "
                        raw: raw.to_owned(),
                    });
                }
                let advance = index + raw.len() + 3;
                offset += advance;
                rest = &rest[advance..];
            } else {
                let end = after.find(char::is_whitespace).unwrap_or(after.len());
                let raw = &after[..end];
                if !raw.is_empty() {
                    spans.push(MentionSpan {
                        start: offset + index,
                        end: offset + index + 1 + end,
                        raw: raw.to_owned(),
                    });
                }
                let advance = index + 1 + end;
                offset += advance;
                rest = &rest[advance..];
            }
        } else {
            // An `@` inside a word (an email, for example) is not a mention.
            let advance = index + 1;
            offset += advance;
            rest = &rest[advance..];
        }
    }
    spans
}

fn validate_mention(fs: &WorkspaceFs, raw: &str) -> Result<ValidMention, MentionError> {
    let resolved = fs
        .resolve_existing_file(raw, AccessPolicy::WorkspaceOnly)
        .map_err(|error| mention_error(raw, error))?;
    if !resolved.in_workspace {
        return Err(MentionError::OutsideWorkspace { raw: raw.to_owned() });
    }
    if let Some(reason) = fs.is_protected(&resolved.key) {
        return Err(MentionError::Protected {
            raw: raw.to_owned(),
            reason: reason.to_owned(),
        });
    }
    Ok(ValidMention {
        raw: raw.to_owned(),
        key: resolved.key,
        abs_path: resolved.abs_path,
    })
}

fn mention_error(raw: &str, error: FsError) -> MentionError {
    match error {
        FsError::PathEscape { .. } => MentionError::OutsideWorkspace { raw: raw.to_owned() },
        FsError::NotFound { .. } => MentionError::NotFound { raw: raw.to_owned() },
        FsError::NotRegularFile { .. } => MentionError::NotRegularFile { raw: raw.to_owned() },
        FsError::InvalidRoot { path } => MentionError::Invalid {
            raw: raw.to_owned(),
            reason: format!("invalid workspace root {}", path.display()),
        },
        other => MentionError::Invalid {
            raw: raw.to_owned(),
            reason: other.to_string(),
        },
    }
}

fn mention_query(prefix: &str) -> String {
    let trimmed = prefix.trim();
    let unat = trimmed.strip_prefix('@').unwrap_or(trimmed);
    unat.trim_matches('"').trim().to_owned()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn temp_root() -> tempfile::TempDir {
        tempfile::tempdir().expect("temp workspace")
    }

    fn write(root: &std::path::Path, relative: &str) {
        let path = root.join(relative);
        fs::create_dir_all(path.parent().expect("parent")).expect("create parent");
        fs::write(path, "fixture\n").expect("write fixture");
    }

    #[test]
    fn filtering_ranks_name_before_description() {
        let names =
            |query: &str| -> Vec<&'static str> { filter_commands(query).iter().map(|spec| spec.name).collect() };
        assert_eq!(names("help"), vec!["/help"]);
        assert_eq!(names("/help"), vec!["/help"]);
        assert_eq!(names("mod").first(), Some(&"/model"));
        // "switch" only appears in /model's description, never in a command name.
        assert_eq!(names("switch"), vec!["/model"]);
        let all = names("");
        assert_eq!(all.len(), commands().len());
        assert_eq!(all.first(), Some(&"/build"));
        assert_eq!(all.last(), Some(&"/thinking"));
        assert!(names("does-not-exist").is_empty());
    }

    #[test]
    fn command_specs_cover_the_terminal_clients_and_carry_metadata() {
        let names: Vec<&str> = commands().iter().map(|spec| spec.name).collect();
        assert_eq!(
            names,
            vec![
                "/help",
                "/model",
                "/plan",
                "/build",
                "/continue",
                "/goal",
                "/tasks",
                "/thinking",
                "/clear",
                "/quit",
                "/exit"
            ]
        );
        assert!(commands().iter().all(|spec| spec.modes == BOTH_MODES));
        let help = commands().iter().find(|spec| spec.name == "/help").expect("help");
        assert!(help.available_while_running);
        let model = commands().iter().find(|spec| spec.name == "/model").expect("model");
        assert!(!model.available_while_running);
        assert_eq!(model.args_hint, "<id>");
        let continue_run = commands()
            .iter()
            .find(|spec| spec.name == "/continue")
            .expect("continue");
        assert!(!continue_run.available_while_running);
        assert_eq!(continue_run.args_hint, "");
        assert_eq!(continue_run.description, "Continue the last stopped run");
        assert_eq!(continue_run.modes, BOTH_MODES);
        let tasks = commands().iter().find(|spec| spec.name == "/tasks").expect("tasks");
        assert!(tasks.available_while_running);
        assert_eq!(tasks.description, "Show the session task list");
    }

    #[test]
    fn every_command_parses_to_its_typed_form() {
        assert_eq!(parse_command("/help"), Some(ParsedCommand::Help));
        assert_eq!(parse_command("  /help  "), Some(ParsedCommand::Help));
        assert_eq!(parse_command("/model"), Some(ParsedCommand::Model(None)));
        assert_eq!(
            parse_command("/model  gpt-5  "),
            Some(ParsedCommand::Model(Some("gpt-5".to_owned())))
        );
        assert_eq!(parse_command("/plan"), Some(ParsedCommand::Mode(Mode::Plan)));
        assert_eq!(parse_command("/build"), Some(ParsedCommand::Mode(Mode::Build)));
        assert_eq!(parse_command("/continue"), Some(ParsedCommand::Continue));
        assert_eq!(parse_command("/goal"), Some(ParsedCommand::Goal(GoalCommand::Status)));
        assert_eq!(
            parse_command(" /goal  stop "),
            Some(ParsedCommand::Goal(GoalCommand::Stop))
        );
        assert_eq!(
            parse_command("/goal make the tests pass --verify cargo test -p mc-edit"),
            Some(ParsedCommand::Goal(GoalCommand::Start {
                goal: "make the tests pass".to_owned(),
                verify: "cargo test -p mc-edit".to_owned(),
            }))
        );
        // `--verify` only counts as a separate word; a flag of the verify command itself is left alone.
        assert_eq!(
            parse_command("/goal fix --verifyx --verify run --verify-all"),
            Some(ParsedCommand::Goal(GoalCommand::Start {
                goal: "fix --verifyx".to_owned(),
                verify: "run --verify-all".to_owned(),
            }))
        );
        for bad in [
            "/goal fix the bug",
            "/goal --verify cargo test",
            "/goal fix it --verify",
            "/goal fix --verify   ",
        ] {
            assert_eq!(
                parse_command(bad),
                Some(ParsedCommand::Goal(GoalCommand::Invalid(GOAL_USAGE))),
                "{bad}"
            );
        }
        assert_eq!(parse_command("/tasks"), Some(ParsedCommand::Tasks));
        assert_eq!(parse_command("  /tasks  "), Some(ParsedCommand::Tasks));
        assert_eq!(parse_command("  /continue  "), Some(ParsedCommand::Continue));
        assert_eq!(parse_command("/thinking"), Some(ParsedCommand::Thinking));
        assert_eq!(parse_command("/clear"), Some(ParsedCommand::Clear));
        assert_eq!(parse_command("/quit"), Some(ParsedCommand::Quit));
        assert_eq!(parse_command("/exit"), Some(ParsedCommand::Quit));
        assert_eq!(parse_command("Read @Cargo.toml"), None);
        assert_eq!(parse_command("/unknown"), None);
        for spec in commands() {
            assert!(parse_command(spec.name).is_some(), "{}", spec.name);
        }
    }

    #[test]
    fn quoted_paths_with_spaces_resolve_and_map_to_file_inputs() {
        let root = temp_root();
        write(root.path(), "my file.txt");
        let (valid, errors) = parse_mentions("Read @\"my file.txt\" now", root.path());
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(valid.len(), 1);
        assert_eq!(valid[0].key.0, "my file.txt");
        assert_eq!(
            valid[0].to_user_input(),
            UserInput::File {
                path: "my file.txt".to_owned()
            }
        );

        let candidates = complete_path(root.path(), "@\"my fi", 8);
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].relative, "my file.txt");
        assert_eq!(candidates[0].display, "my file.txt");

        let (inputs, errors) = prompt_inputs("Read @\"my file.txt\" now", root.path());
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(
            inputs,
            vec![
                UserInput::Text("Read ".to_owned()),
                UserInput::File {
                    path: "my file.txt".to_owned()
                },
                UserInput::Text(" now".to_owned()),
            ]
        );
    }

    #[test]
    fn outside_root_and_parent_traversal_are_rejected() {
        let root = temp_root();
        let parent = root.path().parent().expect("parent");
        let outside = parent.join("composer-outside-fixture.txt");
        fs::write(&outside, "secret\n").expect("write outside file");

        let (_, errors) = parse_mentions("@../composer-outside-fixture.txt", root.path());
        assert_eq!(errors.len(), 1);
        assert!(matches!(errors[0], MentionError::OutsideWorkspace { .. }), "{errors:?}");

        let absolute = outside.to_string_lossy();
        let (_, errors) = parse_mentions(&format!("@{absolute}"), root.path());
        assert_eq!(errors.len(), 1);
        assert!(matches!(errors[0], MentionError::OutsideWorkspace { .. }), "{errors:?}");

        assert!(complete_path(root.path(), "../", 8).is_empty());
        assert!(complete_path(root.path(), &absolute, 8).is_empty());
        let _ = fs::remove_file(outside);
    }

    #[test]
    fn duplicate_names_get_parent_hints() {
        let root = temp_root();
        write(root.path(), "report.txt");
        write(root.path(), "a/report.txt");
        write(root.path(), "b/report.txt");
        let candidates = complete_path(root.path(), "report", 8);
        assert_eq!(candidates.len(), 3);
        for candidate in &candidates {
            assert_eq!(candidate.display, "report.txt");
            assert!(!candidate.is_dir);
        }
        let hints: Vec<&str> = candidates
            .iter()
            .map(|candidate| candidate.parent_hint.as_deref().unwrap_or("<none>"))
            .collect();
        // Sorted by workspace-relative path: "a/…", "b/…", then the root-level name.
        assert_eq!(hints, vec!["a", "b", "."]);
    }

    #[test]
    fn ignored_and_hidden_paths_are_not_completed() {
        let root = temp_root();
        write(root.path(), "kept.txt");
        write(root.path(), "ignored.txt");
        write(root.path(), ".secret.txt");
        write(root.path(), ".hidden/inside.txt");
        write(root.path(), ".mc/settings.toml");
        fs::write(root.path().join(".gitignore"), "ignored.txt\n").expect("gitignore");

        let candidates = complete_path(root.path(), "", 16);
        let relatives: Vec<&str> = candidates.iter().map(|c| c.relative.as_str()).collect();
        assert!(relatives.contains(&"kept.txt"), "{relatives:?}");
        assert!(!relatives.contains(&"ignored.txt"), "{relatives:?}");
        assert!(!relatives.iter().any(|path| path.contains(".secret")), "{relatives:?}");
        assert!(!candidates.iter().any(|candidate| candidate.is_dir));
        // A prefix cannot be used to root the walk inside a hidden or protected directory.
        assert!(complete_path(root.path(), ".hidden/in", 8).is_empty());
        assert!(complete_path(root.path(), ".mc/set", 8).is_empty());
    }

    #[test]
    fn directories_complete_and_limit_is_respected() {
        let root = temp_root();
        write(root.path(), "src/main.rs");
        write(root.path(), "src/lib.rs");
        let candidates = complete_path(root.path(), "src/", 8);
        assert_eq!(candidates.len(), 2);
        assert!(
            candidates
                .iter()
                .all(|candidate| candidate.relative.starts_with("src/"))
        );
        assert!(complete_path(root.path(), "src/", 1).len() <= 1);
        assert!(complete_path(root.path(), "src/", 0).is_empty());
    }

    #[test]
    fn protected_and_missing_mentions_are_reported() {
        let root = temp_root();
        write(root.path(), ".mc/settings.toml");
        let (valid, errors) = parse_mentions("@.mc/settings.toml @missing.txt", root.path());
        assert!(valid.is_empty());
        assert_eq!(errors.len(), 2);
        assert!(matches!(errors[0], MentionError::Protected { .. }), "{errors:?}");
        assert!(matches!(errors[1], MentionError::NotFound { .. }), "{errors:?}");

        let (_, errors) = parse_mentions("@\"unclosed", root.path());
        assert!(matches!(errors[0], MentionError::UnclosedQuote { .. }));
        let (_, errors) = parse_mentions("Email a@b.com", root.path());
        assert!(errors.is_empty(), "{errors:?}");
    }
}
