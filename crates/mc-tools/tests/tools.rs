//! Integration tests for read, search, and write on temporary workspaces.

use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, UNIX_EPOCH};

use mc_core::{PathKey, Tag};
use mc_fs::WorkspaceFs;
use mc_store::{Origin, Store};
use mc_tools::{OutlineRendered, OutlineRequest, OutlineSource, ToolContext, read, search, write};
use tempfile::TempDir;

fn workspace() -> (TempDir, ToolContext) {
    let dir = TempDir::new().expect("temp dir");
    let fs = WorkspaceFs::new(dir.path()).expect("workspace");
    (dir, ToolContext::new(fs, Store::default()))
}

fn put(dir: &Path, rel: &str, bytes: impl AsRef<[u8]>) -> PathBuf {
    let path = dir.join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(&path, bytes).unwrap();
    path
}

fn set_mtime(path: &Path, secs: u64) {
    let file = OpenOptions::new().write(true).open(path).unwrap();
    file.set_modified(UNIX_EPOCH + Duration::from_secs(secs)).unwrap();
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

fn write_file(ctx: &mut ToolContext, path: &str, content: &str) -> mc_tools::ToolOutput {
    write(
        ctx,
        &format!(r#"{{"path":{},"content":{}}}"#, json_string(path), json_string(content)),
    )
}

fn numbered(n: usize) -> String {
    let mut text = String::new();
    for i in 1..=n {
        text.push_str(&format!("L{i}\n"));
    }
    text
}

fn header_tag(text: &str) -> (String, Tag) {
    let header = if text.starts_with("[resolved") {
        text.lines().nth(1).expect("header after notice")
    } else {
        text.lines().next().expect("header")
    };
    let inner = header.trim_start_matches('[').split(']').next().unwrap();
    let (path, tag) = inner.split_once('#').unwrap();
    let tag = tag.split_whitespace().next().unwrap();
    (path.to_owned(), Tag::parse(tag).unwrap())
}

struct Hook {
    outlines: Arc<AtomicUsize>,
    symbols: Arc<AtomicUsize>,
    provide_outline: bool,
    provide_symbol: bool,
}

impl OutlineSource for Hook {
    fn outline(&mut self, req: &OutlineRequest<'_>) -> Option<OutlineRendered> {
        self.outlines.fetch_add(1, Ordering::SeqCst);
        if !self.provide_outline {
            return None;
        }
        Some(OutlineRendered {
            text: format!("[{}#{}] outline\n1:{}\n", req.path, req.tag, req.lines[0]),
            seen: vec![(1, 1)],
        })
    }

    fn symbol(&mut self, req: &OutlineRequest<'_>, name: &str) -> Option<OutlineRendered> {
        self.symbols.fetch_add(1, Ordering::SeqCst);
        if !self.provide_symbol || name != "apply" {
            return None;
        }
        Some(OutlineRendered {
            text: format!("[{}#{}] sym {name}\n", req.path, req.tag),
            seen: vec![(2, 2)],
        })
    }
}

fn hook(provide_outline: bool, provide_symbol: bool) -> (Arc<AtomicUsize>, Arc<AtomicUsize>, Hook) {
    let outlines = Arc::new(AtomicUsize::new(0));
    let symbols = Arc::new(AtomicUsize::new(0));
    (
        Arc::clone(&outlines),
        Arc::clone(&symbols),
        Hook {
            outlines,
            symbols,
            provide_outline,
            provide_symbol,
        },
    )
}

#[test]
fn read_whole_small_file_records_tag_and_seen_lines() {
    let (dir, mut ctx) = workspace();
    ctx.turn = 7;
    put(dir.path(), "src/a.txt", "alpha\nbeta\n");
    let out = read_path(&mut ctx, "src/a.txt");
    assert!(!out.is_error, "{}", out.text);
    let (path, tag) = header_tag(&out.text);
    assert_eq!(path, "src/a.txt");
    assert_eq!(out.text, format!("[{path}#{tag}]\n1:alpha\n2:beta\n"));
    assert_eq!(out.seen, vec![(PathKey(path), tag, vec![(1, 2)])]);
    let version = ctx.store.current(&PathKey("src/a.txt".into())).unwrap();
    assert_eq!(version.snap.tag, tag);
    assert!(version.seen.contains_range(1, 2));
    assert!(matches!(version.origin, Origin::Read { turn: 7 }));
}

#[test]
fn read_span_pads_one_before_and_three_after() {
    let (dir, mut ctx) = workspace();
    put(dir.path(), "p.txt", numbered(10));
    let out = read_path(&mut ctx, "p.txt:4-5");
    assert!(!out.is_error, "{}", out.text);
    assert!(
        out.text.contains("3:L3\n4:L4\n5:L5\n6:L6\n7:L7\n8:L8\n"),
        "{}",
        out.text
    );
    assert!(!out.text.contains("2:L2"));
    assert!(!out.text.contains("9:L9"));
    assert!(out.text.contains("[10 lines; more: :9-10]\n"), "{}", out.text);
    let version = ctx.store.current(&PathKey("p.txt".into())).unwrap();
    assert!(version.seen.contains(3) && version.seen.contains(8));
    assert!(!version.seen.contains(2) && !version.seen.contains(9));
}

#[test]
fn read_count_is_exact_and_has_no_footer() {
    let (dir, mut ctx) = workspace();
    put(dir.path(), "p.txt", numbered(10));
    let out = read_path(&mut ctx, "p.txt:4+2");
    assert_eq!(
        out.text.lines().filter(|line| line.contains(":L")).collect::<Vec<_>>(),
        vec!["4:L4", "5:L5"]
    );
    assert!(!out.text.contains("lines; more"));
    assert!(!out.is_error);
}

#[test]
fn read_tail_is_exact() {
    let (dir, mut ctx) = workspace();
    put(dir.path(), "p.txt", numbered(10));
    let out = read_path(&mut ctx, "p.txt:-3");
    assert!(out.text.contains("8:L8\n9:L9\n10:L10\n"), "{}", out.text);
    assert!(!out.text.contains("7:L7"));
    assert!(!out.text.contains("lines; more"));
}

#[test]
fn read_from_line_uses_300_line_window() {
    let (dir, mut ctx) = workspace();
    put(dir.path(), "p.txt", numbered(400));
    let from = read_path(&mut ctx, "p.txt:8");
    let open = read_path(&mut ctx, "p.txt:8-");
    assert_eq!(from.text, open.text);
    assert!(from.text.contains("\n8:L8\n"), "{}", from.text);
    assert!(from.text.contains("\n307:L307\n"), "{}", from.text);
    assert!(!from.text.contains("\n7:L7\n"));
    assert!(!from.text.contains("\n308:L308\n"));
    assert!(from.text.contains("[400 lines; more: :308-400]\n"), "{}", from.text);
}

#[test]
fn read_default_window_footer_on_plain_text() {
    let (dir, mut ctx) = workspace();
    put(dir.path(), "notes.txt", numbered(305));
    let out = read_path(&mut ctx, "notes.txt");
    assert!(
        out.text.contains("\n1:L1\n") && out.text.contains("\n300:L300\n"),
        "{}",
        out.text
    );
    assert!(!out.text.contains("\n301:L301\n"));
    assert!(out.text.contains("[305 lines; more: :301-305]\n"), "{}", out.text);
}

#[test]
fn read_multi_range_gaps_merges_and_sorts() {
    let (dir, mut ctx) = workspace();
    put(dir.path(), "p.txt", numbered(10));
    let gapped = read_path(&mut ctx, "p.txt:8-9,2-3");
    assert!(gapped.text.contains("2:L2\n3:L3\n…\n8:L8\n9:L9\n"), "{}", gapped.text);
    assert!(!gapped.text.contains("1:L1") && !gapped.text.contains("4:L4") && !gapped.text.contains("10:L10"));
    assert!(!gapped.text.contains("lines; more"));

    let merged = read_path(&mut ctx, "p.txt:2-4,3-5");
    assert!(merged.text.contains("2:L2\n3:L3\n4:L4\n5:L5\n"), "{}", merged.text);
    assert!(!merged.text.contains('…'));
    assert!(!merged.text.contains("6:L6"));
}

#[test]
fn read_raw_omits_header_numbers_and_footer() {
    let (dir, mut ctx) = workspace();
    let body = numbered(4);
    put(dir.path(), "p.txt", &body);
    let whole = read_path(&mut ctx, "p.txt:raw");
    assert_eq!(whole.text, body);
    assert!(!whole.is_error);
    assert_eq!(whole.seen[0].2, vec![(1, 4)]);

    let exact = read_path(&mut ctx, "p.txt:2+1:raw");
    assert_eq!(exact.text, "L2\n");

    let padded = read_path(&mut ctx, "p.txt:4-5:raw");
    assert_eq!(padded.text, "L3\nL4\n");
    assert!(!padded.text.contains(':'));
}

#[test]
fn read_crlf_marker_and_bom_are_display_only() {
    let (dir, mut ctx) = workspace();
    put(dir.path(), "win.txt", b"\xEF\xBB\xBFa\r\nb\r\n");
    let out = read_path(&mut ctx, "win.txt");
    assert!(out.text.contains(" crlf]\n"), "{}", out.text);
    assert!(out.text.contains("1:a\n2:b\n"), "{}", out.text);
    assert!(!out.text.contains('\r'));
    assert!(!out.text.contains('\u{feff}'));
}

#[test]
fn read_long_line_is_truncated_and_not_seen() {
    let (dir, mut ctx) = workspace();
    let mut body = String::from("ok\n");
    body.push_str(&"x".repeat(450));
    body.push_str("\nok\n");
    put(dir.path(), "wide.txt", body);
    let out = read_path(&mut ctx, "wide.txt");
    assert!(out.text.contains("…[+50 bytes; :raw]"), "{}", out.text);
    assert_eq!(out.seen[0].2, vec![(1, 1), (3, 3)]);
    let version = ctx.store.current(&PathKey("wide.txt".into())).unwrap();
    assert!(version.seen.contains(1) && version.seen.contains(3));
    assert!(!version.seen.contains(2));
}

#[test]
fn read_empty_file_and_out_of_range() {
    let (dir, mut ctx) = workspace();
    put(dir.path(), "empty.txt", "");
    let empty = read_path(&mut ctx, "empty.txt");
    let (_, tag) = header_tag(&empty.text);
    assert_eq!(empty.text, format!("[empty.txt#{tag}]\n"));
    assert!(!empty.is_error);
    assert!(empty.seen[0].2.is_empty());

    put(dir.path(), "p.txt", "a\nb\nc\n");
    let miss = read_path(&mut ctx, "p.txt:9");
    let tag = ctx.store.current(&PathKey("p.txt".into())).unwrap().snap.tag;
    assert_eq!(
        miss.text,
        format!("Error[out_of_range] p.txt#{tag} has 3 lines; :9 is outside it.")
    );
    assert!(miss.is_error && miss.seen.is_empty());
}

#[test]
fn read_directory_is_recent_first_with_sizes() {
    let (dir, mut ctx) = workspace();
    let newer = put(dir.path(), "d/new.txt", "z");
    let older = put(dir.path(), "d/old.txt", "z");
    set_mtime(&newer, 2_000);
    set_mtime(&older, 1_000);
    let out = read_path(&mut ctx, "d");
    assert_eq!(out.text, "d/\n new.txt  1B\n old.txt  1B\n");
    assert!(!out.is_error && out.seen.is_empty());
}

#[test]
fn read_directory_caps_at_12_and_stops_at_depth_2() {
    let (dir, mut ctx) = workspace();
    for i in 0..13 {
        let path = put(dir.path(), &format!("cap/n{i:02}.txt"), "z");
        set_mtime(&path, 5_000);
    }
    let capped = read_path(&mut ctx, "cap");
    assert!(capped.text.starts_with("cap/\n"), "{}", capped.text);
    assert!(capped.text.contains(" n00.txt  1B\n"), "{}", capped.text);
    assert!(capped.text.contains(" n11.txt  1B\n"), "{}", capped.text);
    assert!(!capped.text.contains("n12.txt"), "{}", capped.text);
    assert!(capped.text.contains(" … 1 more\n"), "{}", capped.text);

    put(dir.path(), "tree/outer.txt", "z");
    put(dir.path(), "tree/sub/inner.txt", "z");
    put(dir.path(), "tree/sub/deep/buried.txt", "z");
    let tree = read_path(&mut ctx, "tree");
    assert!(tree.text.contains("outer.txt"), "{}", tree.text);
    assert!(tree.text.contains(" sub/\n"), "{}", tree.text);
    assert!(tree.text.contains("inner.txt"), "{}", tree.text);
    assert!(tree.text.contains(" deep/\n"), "{}", tree.text);
    assert!(!tree.text.contains("buried"), "{}", tree.text);
}

#[test]
fn read_directory_respects_gitignore_and_pages_all() {
    let (dir, mut ctx) = workspace();
    put(dir.path(), ".gitignore", "secret.txt\nskip/\n");
    put(dir.path(), "keep.txt", "z");
    put(dir.path(), "secret.txt", "z");
    put(dir.path(), "skip/nope.txt", "z");
    put(dir.path(), ".hidden", "z");
    let listed = read_path(&mut ctx, ".");
    assert!(listed.text.contains("keep.txt"), "{}", listed.text);
    assert!(!listed.text.contains("secret.txt"), "{}", listed.text);
    assert!(!listed.text.contains("nope.txt"), "{}", listed.text);
    assert!(!listed.text.contains(".hidden"), "{}", listed.text);

    let a = put(dir.path(), "page/a.txt", "z");
    let b = put(dir.path(), "page/b.txt", "z");
    let c = put(dir.path(), "page/c.txt", "z");
    set_mtime(&a, 1_000);
    set_mtime(&b, 2_000);
    set_mtime(&c, 3_000);
    let page = read_path(&mut ctx, "page:all:2-3");
    assert_eq!(page.text, " c.txt  1B\n b.txt  1B\n[4 entries; more: :all:4-4]\n");
    assert!(!page.is_error);
}

#[test]
fn read_suffix_notice_and_ambiguous_and_missing() {
    let (dir, mut ctx) = workspace();
    put(dir.path(), "crates/edit/src/apply.rs", "fn apply() {}\n");
    let resolved = read_path(&mut ctx, "apply.rs");
    assert!(
        resolved
            .text
            .starts_with("[resolved 'apply.rs' → 'crates/edit/src/apply.rs']\n"),
        "{}",
        resolved.text
    );
    let (path, _) = header_tag(&resolved.text);
    assert_eq!(path, "crates/edit/src/apply.rs");
    assert!(resolved.text.contains("1:fn apply() {}"));

    put(dir.path(), "a/apply.rs", "a\n");
    put(dir.path(), "b/apply.rs", "b\n");
    let ambiguous = read_path(&mut ctx, "apply.rs");
    assert_eq!(
        ambiguous.text,
        "Error[file_not_found] apply.rs; candidates: a/apply.rs, b/apply.rs, crates/edit/src/apply.rs. New files: write."
    );
    assert!(ambiguous.is_error);

    let missing = read_path(&mut ctx, "no/such.txt");
    assert_eq!(missing.text, "Error[file_not_found] no/such.txt. New files: write.");
}

#[test]
fn read_literal_name_wins_over_a_selector_on_unix() {
    if cfg!(windows) {
        return;
    }
    let (dir, mut ctx) = workspace();
    put(dir.path(), "a:1-2", "hello\n");
    put(dir.path(), "a", "nope\n");
    let out = read_path(&mut ctx, "a:1-2");
    assert!(out.text.contains("1:hello\n"), "{}", out.text);
    assert!(!out.text.contains("nope"));
}

#[test]
fn read_batches_targets_and_keeps_successful_seen_lines() {
    let (dir, mut ctx) = workspace();
    put(dir.path(), "a.txt", "one\n");
    put(dir.path(), "b.txt", "two\n");
    let out = read_path(&mut ctx, "a.txt; b.txt");
    assert!(!out.is_error, "{}", out.text);
    assert!(
        out.text.contains("[a.txt#") && out.text.contains("1:one\n"),
        "{}",
        out.text
    );
    assert!(
        out.text.contains("[b.txt#") && out.text.contains("1:two\n"),
        "{}",
        out.text
    );
    assert_eq!(out.seen.len(), 2);

    let mixed = read_path(&mut ctx, "a.txt; missing.txt");
    assert!(mixed.is_error);
    assert!(mixed.text.contains("1:one\n"), "{}", mixed.text);
    assert!(
        mixed
            .text
            .contains("Error[file_not_found] missing.txt. New files: write.")
    );
    assert_eq!(mixed.seen.len(), 1);
}

#[test]
fn read_selector_kind_must_match_file_or_directory() {
    let (dir, mut ctx) = workspace();
    put(dir.path(), "a.txt", "a\n");
    fs::create_dir(dir.path().join("dir")).unwrap();
    let on_file = read_path(&mut ctx, "a.txt:all");
    assert!(
        on_file.is_error && on_file.text.contains("\":all\" applies to directories"),
        "{}",
        on_file.text
    );
    let on_dir = read_path(&mut ctx, "dir:4-5");
    assert!(
        on_dir.is_error && on_dir.text.contains("\":4-5\" applies to files"),
        "{}",
        on_dir.text
    );
}

#[test]
fn read_outline_hook_summarises_long_code_and_falls_back() {
    let (dir, mut ctx) = workspace();
    let (outlines, _, provider) = hook(true, false);
    ctx.outlines = Some(Box::new(provider));
    put(dir.path(), "src/lib.rs", numbered_fns(100));
    let summarised = read_path(&mut ctx, "src/lib.rs");
    assert_eq!(outlines.load(Ordering::SeqCst), 1);
    assert!(summarised.text.contains("] outline\n"), "{}", summarised.text);
    assert_eq!(summarised.seen[0].2, vec![(1, 1)]);
    assert!(!summarised.text.contains("2:fn f2()"));

    let (dir, mut ctx) = workspace();
    let (outlines, _, provider) = hook(false, false);
    ctx.outlines = Some(Box::new(provider));
    put(dir.path(), "src/lib.rs", numbered_fns(100));
    let fallback = read_path(&mut ctx, "src/lib.rs");
    assert_eq!(outlines.load(Ordering::SeqCst), 1);
    assert!(fallback.text.contains("1:fn kept() {}\n"), "{}", fallback.text);
    assert!(fallback.text.contains("\n100:fn f100() {}\n"), "{}", fallback.text);

    put(dir.path(), "notes.txt", numbered(120));
    let before = outlines.load(Ordering::SeqCst);
    let prose = read_path(&mut ctx, "notes.txt");
    assert_eq!(outlines.load(Ordering::SeqCst), before);
    assert!(prose.text.contains("1:L1\n"), "{}", prose.text);

    put(dir.path(), "src/small.rs", numbered_fns(99));
    let before = outlines.load(Ordering::SeqCst);
    let _ = read_path(&mut ctx, "src/small.rs");
    assert_eq!(outlines.load(Ordering::SeqCst), before);

    let forced = read_path(&mut ctx, "src/small.rs:outline");
    assert_eq!(outlines.load(Ordering::SeqCst), before + 1);
    assert!(forced.text.contains("1:fn kept() {}"), "{}", forced.text);
}

#[test]
fn read_symbol_uses_the_hook_or_errors() {
    let (dir, mut ctx) = workspace();
    let (_, symbols, provider) = hook(false, true);
    ctx.outlines = Some(Box::new(provider));
    put(dir.path(), "src/lib.rs", "fn other() {}\nfn apply() {}\n");
    let hit = read_path(&mut ctx, "src/lib.rs:sym:apply");
    assert!(!hit.is_error, "{}", hit.text);
    assert!(hit.text.contains("] sym apply\n"), "{}", hit.text);
    assert_eq!(hit.seen[0].2, vec![(2, 2)]);
    assert_eq!(symbols.load(Ordering::SeqCst), 1);

    let miss = read_path(&mut ctx, "src/lib.rs:sym:missing");
    assert!(miss.is_error, "{}", miss.text);
    assert!(
        miss.text.contains("\":sym:missing\" — no outline provider"),
        "{}",
        miss.text
    );
}

#[test]
fn read_binary_notice_unless_raw() {
    let (dir, mut ctx) = workspace();
    put(dir.path(), "bin.dat", b"hello\0world");
    let blocked = read_path(&mut ctx, "bin.dat");
    assert_eq!(blocked.text, "Binary file bin.dat (NUL byte in first 8 KiB).");
    assert!(blocked.is_error);

    let raw = read_path(&mut ctx, "bin.dat:raw");
    assert!(!raw.is_error, "{}", raw.text);
    assert!(raw.text.contains("hello") && raw.text.contains('\0'), "{:?}", raw.text);
}

#[test]
fn search_records_store_tag_and_seen_lines() {
    let (dir, mut ctx) = workspace();
    put(dir.path(), "src/a.rs", "fn apply_ops() {}\n");
    let out = search(&mut ctx, r#"{"pattern":"apply_ops","path":"src"}"#);
    assert!(!out.is_error, "{}", out.text);
    let version = ctx.store.current(&PathKey("src/a.rs".into())).unwrap();
    assert!(out.text.contains(&format!("a.rs#{}", version.snap.tag)), "{}", out.text);
    assert!(out.text.contains("1:fn apply_ops() {}"), "{}", out.text);
    assert!(out.text.contains("[1 match in 1 file]"), "{}", out.text);
    assert_eq!(
        out.seen,
        vec![(PathKey("src/a.rs".into()), version.snap.tag, vec![(1, 1)])]
    );
    assert!(matches!(version.origin, Origin::Search { .. }));
}

#[test]
fn search_context_lines_are_seen_and_zero_matches_are_not_errors() {
    let (dir, mut ctx) = workspace();
    put(dir.path(), "src/a.rs", "one\nhit alpha\nthree\n");
    let out = search(&mut ctx, r#"{"pattern":"alpha","path":"src","opts":"ctx=1"}"#);
    assert!(!out.is_error, "{}", out.text);
    assert!(out.text.contains("*2:hit alpha"), "{}", out.text);
    let version = ctx.store.current(&PathKey("src/a.rs".into())).unwrap();
    assert!(version.seen.contains_range(1, 3));

    let none = search(&mut ctx, r#"{"pattern":"missing-needle","path":"src"}"#);
    assert!(!none.is_error, "{}", none.text);
    assert_eq!(none.text, "No matches (searched 1 file; 0 skipped binary)");
    assert!(none.seen.is_empty());
}

#[test]
fn search_files_mode_does_not_record_seen_lines() {
    let (dir, mut ctx) = workspace();
    put(dir.path(), "src/a.rs", "fn target() {}\n");
    let out = search(&mut ctx, r#"{"pattern":"","opts":"files"}"#);
    assert!(!out.is_error, "{}", out.text);
    assert!(out.text.contains("a.rs"), "{}", out.text);
    assert!(out.seen.is_empty());
    assert!(ctx.store.current(&PathKey("src/a.rs".into())).is_none());
}

#[test]
fn search_rejects_bad_pattern_option_and_path() {
    let (_dir, mut ctx) = workspace();
    let bad = search(&mut ctx, r#"{"pattern":"("}"#);
    assert!(
        bad.is_error && bad.text.starts_with("Error[parse] line 1:"),
        "{}",
        bad.text
    );
    let opt = search(&mut ctx, r#"{"pattern":"a","opts":"zzz"}"#);
    assert!(
        opt.is_error && opt.text.contains("unknown option 'zzz'"),
        "{}",
        opt.text
    );
    let missing = search(&mut ctx, r#"{"pattern":"a","path":"nope"}"#);
    assert_eq!(missing.text, "Error[file_not_found] nope. New files: write.");
}

#[test]
fn write_creates_without_echoing_content() {
    let (dir, mut ctx) = workspace();
    let out = write_file(&mut ctx, "src/new.txt", "hello\n");
    assert!(!out.is_error, "{}", out.text);
    assert!(out.seen.is_empty());
    assert!(!out.text.contains("hello"), "{}", out.text);
    let (_, tag) = header_tag(&format!("{}\n", out.text));
    assert_eq!(out.text, format!("[src/new.txt#{tag}] created · 1 lines"));
    assert_eq!(fs::read(dir.path().join("src/new.txt")).unwrap(), b"hello\n");
    let version = ctx.store.current(&PathKey("src/new.txt".into())).unwrap();
    assert!(version.seen.is_empty());
    assert!(matches!(version.origin, Origin::OwnEdit { .. }));
}

#[test]
fn write_overwrite_requires_a_read_and_reports_the_old_count() {
    let (dir, mut ctx) = workspace();
    put(dir.path(), "src/a.rs", "one\ntwo\n");
    let blocked = write_file(&mut ctx, "src/a.rs", "next\n");
    assert_eq!(
        blocked.text,
        "Error[unread] src/a.rs exists and was never read; read it or use edit."
    );
    assert!(blocked.is_error);
    assert_eq!(fs::read(dir.path().join("src/a.rs")).unwrap(), b"one\ntwo\n");

    let _ = read_path(&mut ctx, "src/a.rs");
    let out = write_file(&mut ctx, "src/a.rs", "next\n");
    assert_eq!(
        out.text,
        format!(
            "[src/a.rs#{}] overwritten · 1 lines (was 2)",
            ctx.store.current(&PathKey("src/a.rs".into())).unwrap().snap.tag
        )
    );
    assert!(!out.text.contains("next"));
    assert_eq!(fs::read(dir.path().join("src/a.rs")).unwrap(), b"next\n");
}

#[test]
fn write_second_time_without_a_new_read_is_unread() {
    let (dir, mut ctx) = workspace();
    let created = write_file(&mut ctx, "fresh.txt", "a\n");
    assert!(!created.is_error, "{}", created.text);
    let again = write_file(&mut ctx, "fresh.txt", "b\n");
    assert_eq!(
        again.text,
        "Error[unread] fresh.txt exists and was never read; read it or use edit."
    );
    assert_eq!(fs::read(dir.path().join("fresh.txt")).unwrap(), b"a\n");
}

#[test]
fn write_after_search_counts_as_read() {
    let (dir, mut ctx) = workspace();
    put(dir.path(), "src/a.rs", "fn old() {}\n");
    let found = search(&mut ctx, r#"{"pattern":"old","path":"src"}"#);
    assert!(!found.is_error, "{}", found.text);
    let out = write_file(&mut ctx, "src/a.rs", "fn new() {}\n");
    assert!(out.text.contains("overwritten · 1 lines (was 1)"), "{}", out.text);
    assert_eq!(fs::read(dir.path().join("src/a.rs")).unwrap(), b"fn new() {}\n");
}

#[test]
fn write_preserves_bom_and_crlf() {
    let (dir, mut ctx) = workspace();
    put(dir.path(), "win.txt", b"\xEF\xBB\xBFa\r\nb\r\n");
    assert!(!read_path(&mut ctx, "win.txt").is_error);
    let out = write_file(&mut ctx, "win.txt", "z\n");
    assert!(out.text.contains("overwritten · 1 lines (was 2)"), "{}", out.text);
    assert_eq!(fs::read(dir.path().join("win.txt")).unwrap(), b"\xEF\xBB\xBFz\r\n");
}

#[test]
fn write_refuses_protected_lockfile_and_generated_header() {
    let (dir, mut ctx) = workspace();
    let git = write_file(&mut ctx, ".git/HEAD", "ref: refs/heads/main\n");
    assert!(git.text.starts_with("Error[protected] .git/HEAD is "), "{}", git.text);
    assert!(git.text.contains("edit its source instead."));
    assert!(!dir.path().join(".git/HEAD").exists());

    let lock = write_file(&mut ctx, "Cargo.lock", "[[package]]\n");
    assert_eq!(
        lock.text,
        "Error[protected] Cargo.lock is a lockfile (Cargo.lock); edit its source instead."
    );
    assert!(!dir.path().join("Cargo.lock").exists());

    put(dir.path(), "gen.rs", "// @generated\nfn x() {}\n");
    assert!(!read_path(&mut ctx, "gen.rs").is_error);
    let generated = write_file(&mut ctx, "gen.rs", "fn y() {}\n");
    assert_eq!(
        generated.text,
        "Error[protected] gen.rs is generated (@generated); edit its source instead."
    );
    assert_eq!(
        fs::read(dir.path().join("gen.rs")).unwrap(),
        b"// @generated\nfn x() {}\n"
    );
}

#[test]
fn write_freeform_parents_and_rejected_targets() {
    let (dir, mut ctx) = workspace();
    let free = write(&mut ctx, "*** Write File: src/free.txt\nhello\n");
    assert!(
        free.text.contains("[src/free.txt#") && free.text.contains("created · 1 lines"),
        "{}",
        free.text
    );
    assert_eq!(fs::read(dir.path().join("src/free.txt")).unwrap(), b"hello\n");

    let nested = write_file(&mut ctx, "nested/dir/a.txt", "x\n");
    assert!(!nested.is_error, "{}", nested.text);
    assert_eq!(fs::read(dir.path().join("nested/dir/a.txt")).unwrap(), b"x\n");

    fs::create_dir(dir.path().join("subdir")).unwrap();
    let dir_target = write_file(&mut ctx, "subdir", "nope\n");
    assert_eq!(
        dir_target.text,
        "Error[write_failed] subdir: not a regular file; nothing written."
    );

    let escape = write_file(&mut ctx, "../outside.txt", "nope\n");
    assert!(
        escape.is_error && escape.text.starts_with("Error[write_failed]"),
        "{}",
        escape.text
    );
    assert!(escape.text.contains("nothing written."));
}

#[test]
fn tools_reject_malformed_json() {
    let (_dir, mut ctx) = workspace();
    let read_err = read(&mut ctx, "not-json");
    assert!(
        read_err.is_error && read_err.text.starts_with("Error[parse] line 1:"),
        "{}",
        read_err.text
    );
    let search_err = search(&mut ctx, "{}");
    assert!(search_err.text.contains("missing \"pattern\""), "{}", search_err.text);
    let write_err = write(&mut ctx, r#"{"path":"a.txt"}"#);
    assert!(write_err.text.contains("missing \"content\""), "{}", write_err.text);
}

fn numbered_fns(n: usize) -> String {
    let mut lines = vec!["fn kept() {}".to_owned()];
    for i in 2..=n {
        lines.push(format!("fn f{i}() {{}}"));
    }
    lines.join("\n") + "\n"
}
