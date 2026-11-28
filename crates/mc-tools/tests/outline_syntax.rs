//! `SyntaxOutline` plugged into `read` (`:outline`, large files, `:sym:`).

use std::fs;
use std::path::Path;

use mc_fs::WorkspaceFs;
use mc_store::Store;
use mc_tools::{SyntaxOutline, ToolContext, read};
use tempfile::TempDir;

fn workspace() -> (TempDir, ToolContext) {
    let dir = TempDir::new().expect("temp dir");
    let fs = WorkspaceFs::new(dir.path()).expect("workspace");
    let mut ctx = ToolContext::new(fs, Store::default());
    ctx.outlines = Some(Box::new(SyntaxOutline::new()));
    (dir, ctx)
}

fn put(dir: &Path, rel: &str, bytes: impl AsRef<[u8]>) {
    let path = dir.join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, bytes).unwrap();
}

fn json_string(value: &str) -> String {
    let mut out = String::from("\"");
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch => out.push(ch),
        }
    }
    out.push('"');
    out
}

fn read_path(ctx: &mut ToolContext, path: &str) -> mc_tools::ToolOutput {
    read(ctx, &format!(r#"{{"path":{}}}"#, json_string(path)))
}

fn covers(spans: &[(u32, u32)], line: u32) -> bool {
    spans.iter().any(|(start, end)| line >= *start && line <= *end)
}

fn large_rust() -> String {
    let mut src = String::from(
        "\
pub struct Applier {
    base: i32,
}

impl Applier {
    pub fn apply_ops(&mut self) -> i32 {
        let a = 1;
        let b = 2;
        let c = 3;
        a + b + c
    }
}
",
    );
    src.push_str("fn pad() {\n");
    while src.lines().count() < 110 {
        src.push_str("    let x = 1;\n");
    }
    src.push_str("}\n");
    src
}

#[test]
fn large_code_file_reads_as_an_outline_and_sym_returns_the_block() {
    let (dir, mut ctx) = workspace();
    let src = large_rust();
    put(dir.path(), "src/lib.rs", &src);
    let lines: Vec<&str> = src.lines().collect();
    let sig = lines.iter().position(|line| line.contains("fn apply_ops")).unwrap() as u32 + 1;
    let body = lines.iter().position(|line| line.contains("let a = 1")).unwrap() as u32 + 1;
    let end = lines.iter().position(|line| *line == "    }").unwrap() as u32 + 1;

    let outlined = read_path(&mut ctx, "src/lib.rs");
    assert!(!outlined.is_error, "{}", outlined.text);
    assert!(outlined.text.contains("] outline\n"), "{}", outlined.text);
    assert!(outlined.text.contains("pub fn apply_ops"), "{}", outlined.text);
    assert!(outlined.text.contains("{ … }"), "{}", outlined.text);
    assert!(!outlined.text.contains("let a = 1"), "{}", outlined.text);
    assert!(covers(&outlined.seen[0].2, sig), "{:?}", outlined.seen);
    assert!(!covers(&outlined.seen[0].2, body), "{:?}", outlined.seen);

    let symbol = read_path(&mut ctx, "src/lib.rs:sym:Applier::apply_ops");
    assert!(!symbol.is_error, "{}", symbol.text);
    assert!(symbol.text.contains("] sym Applier::apply_ops\n"), "{}", symbol.text);
    assert!(
        symbol.text.contains(&format!("{body}:        let a = 1;\n")),
        "{}",
        symbol.text
    );
    assert_eq!(symbol.seen[0].2, vec![(sig, end)]);

    let bare = read_path(&mut ctx, "src/lib.rs:sym:apply_ops");
    assert!(!bare.is_error, "{}", bare.text);
    assert_eq!(bare.seen[0].2, vec![(sig, end)]);

    let missing = read_path(&mut ctx, "src/lib.rs:sym:missing");
    assert!(missing.is_error, "{}", missing.text);
    assert!(
        missing.text.contains("\":sym:missing\" — no outline provider"),
        "{}",
        missing.text
    );
}

#[test]
fn outline_selector_and_unsupported_or_unparseable_files() {
    let (dir, mut ctx) = workspace();
    put(dir.path(), "src/small.rs", "fn apply_ops() {\n    let a = 1;\n}\n");
    let plain = read_path(&mut ctx, "src/small.rs");
    assert!(plain.text.contains("1:fn apply_ops() {\n"), "{}", plain.text);
    assert!(!plain.text.contains("] outline"), "{}", plain.text);

    let forced = read_path(&mut ctx, "src/small.rs:outline");
    assert!(!forced.is_error, "{}", forced.text);
    assert!(forced.text.contains("] outline\n"), "{}", forced.text);
    assert!(forced.text.contains("1:fn apply_ops() {"), "{}", forced.text);

    let symbol = read_path(&mut ctx, "src/small.rs:sym:apply_ops");
    assert!(!symbol.is_error, "{}", symbol.text);
    assert_eq!(symbol.seen[0].2, vec![(1, 3)]);

    let mut prose = String::new();
    for i in 1..=120 {
        prose.push_str(&format!("L{i}\n"));
    }
    put(dir.path(), "notes.txt", &prose);
    let notes = read_path(&mut ctx, "notes.txt");
    assert!(notes.text.contains("1:L1\n"), "{}", notes.text);
    assert!(!notes.text.contains("] outline"), "{}", notes.text);

    let mut broken = String::new();
    for _ in 0..120 {
        broken.push_str("{{{\n");
    }
    put(dir.path(), "src/broken.rs", &broken);
    let fallback = read_path(&mut ctx, "src/broken.rs");
    assert!(!fallback.text.contains("] outline"), "{}", fallback.text);
    assert!(fallback.text.contains("1:{{{\n"), "{}", fallback.text);
}
