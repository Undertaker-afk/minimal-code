//! Plain console frontend for minimal code. No agent is connected yet.

use std::io::{self, BufRead, Write};

/// What the app does with one line of input.
#[derive(Debug, PartialEq)]
enum Command<'a> {
    Empty,
    Help,
    History,
    Quit,
    Unknown(&'a str),
    Prompt(&'a str),
}

fn parse(line: &str) -> Command<'_> {
    match line.trim() {
        "" => Command::Empty,
        "/help" => Command::Help,
        "/history" => Command::History,
        "/quit" => Command::Quit,
        other if other.starts_with('/') => Command::Unknown(other),
        other => Command::Prompt(other),
    }
}

/// Runs until `/quit` or end of input. Generic so tests can drive it.
fn run(input: impl BufRead, mut out: impl Write) -> io::Result<()> {
    let mut history: Vec<String> = Vec::new();
    let mut lines = input.lines();

    writeln!(out, "minimal code (frontend preview). Type /help for commands.")?;
    loop {
        write!(out, "> ")?;
        out.flush()?;
        let Some(line) = lines.next() else { break };
        match parse(&line?) {
            Command::Empty => {}
            Command::Help => writeln!(out, "/help  /history  /quit")?,
            Command::History => {
                for (i, prompt) in history.iter().enumerate() {
                    writeln!(out, "{}. {prompt}", i + 1)?;
                }
            }
            Command::Quit => break,
            Command::Unknown(name) => writeln!(out, "Unknown command: {name}")?,
            Command::Prompt(text) => {
                history.push(text.to_string());
                writeln!(out, "No agent connected yet. Prompt saved.")?;
            }
        }
    }
    Ok(())
}

fn main() -> io::Result<()> {
    run(io::stdin().lock(), io::stdout().lock())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_commands_and_prompts() {
        assert_eq!(parse("   "), Command::Empty);
        assert_eq!(parse(" /quit "), Command::Quit);
        assert_eq!(parse("/nope"), Command::Unknown("/nope"));
        assert_eq!(parse("fix the bug"), Command::Prompt("fix the bug"));
    }

    #[test]
    fn keeps_history_and_stops_at_quit() {
        let mut out = Vec::new();
        run(&b"hello\n/history\n/quit\nignored\n"[..], &mut out).unwrap();
        let out = String::from_utf8(out).unwrap();
        assert!(out.contains("1. hello"));
        assert_eq!(out.matches("Prompt saved").count(), 1);
    }
}
