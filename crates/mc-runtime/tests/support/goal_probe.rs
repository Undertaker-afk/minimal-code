//! Native helper for the goal-mode tests, so a verify command behaves the same under PowerShell and `sh`.
//!
//! * `goal-probe check <file>`: exit 0 when the file's first line is `pass`; otherwise print `missing <file>` or
//!   `got <first line>` and exit 1.
//! * `goal-probe fail <text>`: print `<text>` and exit 1.
//! * `goal-probe sleep <ms>`: sleep, then exit 0.
//! * `goal-probe tick <file>`: count calls in `<file>`, print `tick <n>` and exit 1 (output differs every time).

use std::{process::ExitCode, time::Duration};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["check", file] => match std::fs::read_to_string(file) {
            Ok(text) if text.lines().next() == Some("pass") => ExitCode::SUCCESS,
            Ok(text) => {
                println!("got {}", text.lines().next().unwrap_or(""));
                ExitCode::FAILURE
            }
            Err(_) => {
                println!("missing {file}");
                ExitCode::FAILURE
            }
        },
        ["fail", text] => {
            println!("{text}");
            ExitCode::FAILURE
        }
        ["tick", file] => {
            let next = std::fs::read_to_string(file)
                .ok()
                .and_then(|text| text.trim().parse::<u32>().ok())
                .unwrap_or(0)
                + 1;
            let _ = std::fs::write(file, next.to_string());
            println!("tick {next}");
            ExitCode::FAILURE
        }
        ["sleep", ms] => {
            std::thread::sleep(Duration::from_millis(ms.parse().unwrap_or(0)));
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("usage: goal-probe check <file> | fail <text> | tick <file> | sleep <ms>");
            ExitCode::from(2)
        }
    }
}
