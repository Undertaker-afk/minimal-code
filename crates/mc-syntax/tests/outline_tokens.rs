//! Outline token cost against real sources (PLAN.md D5, o200k).

use std::fs;
use std::path::PathBuf;

use mc_core::Tag;
use mc_syntax::{Lang, outline};
use mc_text::{Eol, LineRange, ReadHeader, ReadOpts, format_header, render_read};
use mc_tokens::{TiktokenEncoding, TiktokenTokenizer, Tokenizer};

#[test]
fn outlines_of_real_rust_files_are_smaller_than_a_full_numbered_read() {
    let tokenizer = TiktokenTokenizer::new(TiktokenEncoding::O200kBase).expect("o200k");
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../mc-edit/src");
    let mut files: Vec<_> = fs::read_dir(&root)
        .unwrap_or_else(|err| panic!("read {}: {err}", root.display()))
        .map(|entry| entry.expect("dir entry").path())
        .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("rs"))
        .collect();
    files.sort();
    assert!(!files.is_empty(), "expected rust sources in {}", root.display());

    let mut report = String::new();
    let mut compared = 0u32;
    for path in files {
        let raw = fs::read_to_string(&path).unwrap_or_else(|err| panic!("read {}: {err}", path.display()));
        let lines: Vec<String> = {
            let mut split: Vec<String> = raw.split('\n').map(str::to_string).collect();
            if raw.ends_with('\n') {
                split.pop();
            }
            if split.iter().any(|line| line.ends_with('\r')) {
                for line in &mut split {
                    if let Some(stripped) = line.strip_suffix('\r') {
                        *line = stripped.to_string();
                    }
                }
            }
            split
        };
        if lines.len() < 100 {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("file.rs")
            .to_string();
        let rel = format!("crates/mc-edit/src/{name}");
        let summary = outline(&raw, Lang::Rust);
        let header = ReadHeader {
            path: &rel,
            tag: Tag(0),
            eol: Eol::Lf,
        };
        let full = render_read(
            &header,
            &lines,
            &[LineRange::new(1, lines.len() as u32)],
            &ReadOpts::numbered(0),
        );
        let outlined = format!("{} outline\n{}", format_header(&header, None), summary.text);
        let full_tokens = tokenizer.count(&full.text);
        let outline_tokens = tokenizer.count(&outlined);
        let pct = if full_tokens == 0 {
            0.0
        } else {
            (full_tokens.saturating_sub(outline_tokens)) as f64 / full_tokens as f64 * 100.0
        };
        report.push_str(&format!(
            "{rel}: full {full_tokens} tok, outline {outline_tokens} tok, {pct:.1}% fewer, {} lines, {} elided\n",
            lines.len(),
            summary.elided_count
        ));
        assert!(
            outline_tokens < full_tokens,
            "{rel} outline ({outline_tokens}) is not smaller than the full read ({full_tokens})\n{report}"
        );
        compared += 1;
    }
    assert!(compared > 0, "no mc-edit source was at least 100 lines\n{report}");
    // Printed on failure; success still records the numbers via the panic message of a debug assert
    // that is always true so CI output with --nocapture shows the table.
    eprintln!("{report}");
    let _ = compared;
}
