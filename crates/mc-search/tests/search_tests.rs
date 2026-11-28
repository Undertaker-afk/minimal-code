use std::fs;
use std::path::Path;

use mc_core::{PathKey, Tag};
use mc_search::{
    SearchError, SearchRequest, Xxh3TagProvider, default_tag, search, search_with_tags,
};
use tempfile::TempDir;

fn write_file(root: &Path, rel: &str, content: &[u8]) {
    let p = root.join(rel);
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(p, content).unwrap();
}

#[test]
fn basic_folding_and_edit_ready_output() {
    let dir = TempDir::new().unwrap();
    let apply_rs = (1..=30)
        .map(|i| {
            if i == 27 {
                "\tpub fn apply_ops(&mut self, ops: &[Op]) -> Result<(), EditError> {".to_string()
            } else {
                format!("// line {i}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n");

    let mut patcher_lines = (1..=315).map(|i| format!("// p {i}")).collect::<Vec<_>>();
    patcher_lines[310] = "\t\tapplier.apply_ops(&ops)?;".to_string();
    let patcher_rs = patcher_lines.join("\n");

    write_file(dir.path(), "crates/edit/src/apply.rs", apply_rs.as_bytes());
    write_file(
        dir.path(),
        "crates/edit/src/modes/hashline/patcher.rs",
        patcher_rs.as_bytes(),
    );

    let req = SearchRequest {
        pattern: "apply_ops".to_string(),
        path: Some("crates/edit".to_string()),
        opts: String::new(),
    };
    let res = search(dir.path(), &req).unwrap();

    let tag_apply = default_tag(&apply_rs);
    let tag_patcher = default_tag(&patcher_rs);

    let expected = format!(
        "crates/edit/src/\n apply.rs#{tag_apply}\n  27:\tpub fn apply_ops(&mut self, ops: &[Op]) -> Result<(), EditError> {{\n modes/hashline/\n  patcher.rs#{tag_patcher}\n   311:\t\tapplier.apply_ops(&ops)?;\n[2 matches in 2 files]"
    );
    assert_eq!(res.output, expected);
    assert_eq!(res.displayed_matches, 2);
    assert_eq!(res.files.len(), 2);
    assert_eq!(
        res.files[0].path,
        PathKey("crates/edit/src/apply.rs".into())
    );
    assert_eq!(res.files[0].tag, Some(tag_apply));
    assert_eq!(res.files[0].line_numbers(), vec![27]);
    assert_eq!(
        res.files[1].path,
        PathKey("crates/edit/src/modes/hashline/patcher.rs".into())
    );
    assert_eq!(res.files[1].tag, Some(tag_patcher));
    assert_eq!(res.files[1].line_numbers(), vec![311]);
}

#[test]
fn custom_tag_provider_closure_supplies_tags() {
    let dir = TempDir::new().unwrap();
    write_file(dir.path(), "src/a.rs", b"fn target() {}\n");
    write_file(dir.path(), "src/b.rs", b"fn target() {}\n");

    let mut counter = 0u16;
    let mut provider = |_path: &PathKey, _text: &str| {
        counter += 1;
        Tag(0xA000 + counter)
    };

    let req = SearchRequest::new("target");
    let res = search_with_tags(dir.path(), &req, &mut provider).unwrap();
    assert!(res.output.contains("a.rs#A001"));
    assert!(res.output.contains("b.rs#A002"));
    assert_eq!(res.files[0].tag, Some(Tag(0xA001)));
    assert_eq!(res.files[1].tag, Some(Tag(0xA002)));

    // Also ensure Xxh3TagProvider matches default_tag.
    let mut stub = Xxh3TagProvider;
    let res2 = search_with_tags(dir.path(), &req, &mut stub).unwrap();
    assert_eq!(res2.files[0].tag, Some(default_tag("fn target() {}\n")));
}

#[test]
fn context_mode_markers_and_seen_lines() {
    let dir = TempDir::new().unwrap();
    let content = "\
line 1
line 2
hit alpha
line 4
hit beta
line 6
line 7
line 8
hit gamma
line 10
";
    write_file(dir.path(), "notes.txt", content.as_bytes());

    let req = SearchRequest {
        pattern: "hit".to_string(),
        path: None,
        opts: "ctx=1".to_string(),
    };
    let res = search(dir.path(), &req).unwrap();

    let tag = default_tag(content);
    let expected = format!(
        "notes.txt#{tag}\n  2:line 2\n *3:hit alpha\n  4:line 4\n *5:hit beta\n  6:line 6\n  8:line 8\n *9:hit gamma\n  10:line 10\n[3 matches in 1 file]"
    );
    assert_eq!(res.output, expected);
    assert_eq!(res.files[0].line_numbers(), vec![2, 3, 4, 5, 6, 8, 9, 10]);
    let match_flags: Vec<bool> = res.files[0].lines.iter().map(|l| l.is_match).collect();
    assert_eq!(
        match_flags,
        vec![false, true, false, true, false, false, true, false]
    );

    // Skipping the first match with ctx=1 renders line 3 as context for match at line 5? No, ctx=1 for line 5 is line 4.
    // With ctx=2 and skip=1, line 3 (a skipped match) becomes before-context ` 3:hit alpha` for line 5!
    let res_skip_ctx = search(
        dir.path(),
        &SearchRequest {
            pattern: "hit".to_string(),
            path: None,
            opts: "ctx=2,skip=1".to_string(),
        },
    )
    .unwrap();
    assert_eq!(
        res_skip_ctx.files[0].line_numbers(),
        vec![3, 4, 5, 6, 7, 8, 9, 10]
    );
    assert!(!res_skip_ctx.files[0].lines[0].is_match);
    assert!(res_skip_ctx.output.contains("  3:hit alpha"));
    assert!(res_skip_ctx.output.contains(" *5:hit beta"));
}

#[test]
fn per_file_cap_5_overflow_and_single_file_pagination() {
    let dir = TempDir::new().unwrap();
    let content = (1..=12)
        .map(|i| format!("needle line {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    write_file(dir.path(), "src/many.rs", content.as_bytes());

    // Page 1: capped at 5 per file.
    let res1 = search(dir.path(), &SearchRequest::new("needle")).unwrap();
    assert_eq!(res1.displayed_matches, 5);
    assert_eq!(res1.files[0].line_numbers(), vec![1, 2, 3, 4, 5]);
    assert_eq!(res1.files[0].remaining_in_file, 7);
    assert!(
        res1.output
            .contains("+7 more in file; search path=src/many.rs")
    );
    assert!(res1.output.ends_with("[5 matches in 1 file]"));

    // Page 2 with skip=5 on that file.
    let res2 = search(
        dir.path(),
        &SearchRequest {
            pattern: "needle".to_string(),
            path: Some("src/many.rs".to_string()),
            opts: "skip=5".to_string(),
        },
    )
    .unwrap();
    assert_eq!(res2.files[0].line_numbers(), vec![6, 7, 8, 9, 10]);
    assert_eq!(res2.files[0].remaining_in_file, 2);
    assert!(
        res2.output
            .contains("+2 more in file; search path=src/many.rs")
    );

    // Page 3 with skip=10 shows remaining 2 matches.
    let res3 = search(
        dir.path(),
        &SearchRequest {
            pattern: "needle".to_string(),
            path: Some("src/many.rs".to_string()),
            opts: "skip=10".to_string(),
        },
    )
    .unwrap();
    assert_eq!(res3.files[0].line_numbers(), vec![11, 12]);
    assert_eq!(res3.files[0].remaining_in_file, 0);
    assert!(!res3.output.contains("more in file"));

    // Explicit max=20 on single file returns all 12 matches.
    let res_all = search(
        dir.path(),
        &SearchRequest {
            pattern: "needle".to_string(),
            path: Some("src/many.rs".to_string()),
            opts: "max=20".to_string(),
        },
    )
    .unwrap();
    assert_eq!(res_all.displayed_matches, 12);
    assert_eq!(res_all.files[0].line_numbers().len(), 12);
}

#[test]
fn file_cap_20_per_page_and_pagination() {
    let dir = TempDir::new().unwrap();
    for i in 1..=25 {
        write_file(dir.path(), &format!("pkg/f{i:02}.rs"), b"match_here\n");
    }

    let p1 = search(dir.path(), &SearchRequest::new("match_here")).unwrap();
    assert_eq!(p1.files.len(), 20);
    assert_eq!(p1.displayed_matches, 20);
    assert_eq!(p1.next_skip, Some(20));
    assert!(
        p1.output
            .ends_with("[20 matches in 20 files; more: skip=20]")
    );

    let p2 = search(
        dir.path(),
        &SearchRequest {
            pattern: "match_here".to_string(),
            path: None,
            opts: "skip=20".to_string(),
        },
    )
    .unwrap();
    assert_eq!(p2.files.len(), 5);
    assert_eq!(p2.displayed_matches, 5);
    assert_eq!(p2.next_skip, None);
    assert!(p2.output.ends_with("[5 matches in 5 files]"));
}

#[test]
fn match_cap_50_per_page_and_pagination() {
    let dir = TempDir::new().unwrap();
    let five_hits = "hit 1\nhit 2\nhit 3\nhit 4\nhit 5\n";
    for i in 1..=12 {
        write_file(dir.path(), &format!("mod/m{i:02}.rs"), five_hits.as_bytes());
    }

    let p1 = search(dir.path(), &SearchRequest::new("hit")).unwrap();
    assert_eq!(p1.files.len(), 10);
    assert_eq!(p1.displayed_matches, 50);
    assert_eq!(p1.next_skip, Some(50));
    assert!(
        p1.output
            .ends_with("[50 matches in 10 files; more: skip=50]")
    );

    let p2 = search(
        dir.path(),
        &SearchRequest {
            pattern: "hit".to_string(),
            path: None,
            opts: "skip=50".to_string(),
        },
    )
    .unwrap();
    assert_eq!(p2.files.len(), 2);
    assert_eq!(p2.displayed_matches, 10);
    assert_eq!(p2.next_skip, None);
    assert!(p2.output.ends_with("[10 matches in 2 files]"));

    // Mid-file match cap with max=7 across files of 5 matches each.
    let p_mid = search(
        dir.path(),
        &SearchRequest {
            pattern: "hit".to_string(),
            path: None,
            opts: "max=7".to_string(),
        },
    )
    .unwrap();
    assert_eq!(p_mid.displayed_matches, 7);
    assert_eq!(p_mid.files.len(), 2);
    assert_eq!(p_mid.files[1].line_numbers(), vec![1, 2]);
    assert_eq!(p_mid.files[1].remaining_in_file, 3);
    assert_eq!(p_mid.next_skip, Some(7));
}

#[test]
fn long_lines_windowed_at_300_bytes() {
    let dir = TempDir::new().unwrap();
    let prefix = "a".repeat(1200);
    let suffix = "b".repeat(500);
    let line_far = format!("{prefix}NEEDLE_FAR{suffix}");
    let line_near = format!("NEEDLE_NEAR{}", "c".repeat(450));
    // Include multi-byte UTF-8 near 300-byte boundary to verify char boundary safety.
    let line_utf8 = format!("{}NEEDLE_UTF8{}", "é".repeat(200), "é".repeat(200));

    let content = format!("{line_far}\n{line_near}\n{line_utf8}\n");
    write_file(dir.path(), "long.txt", content.as_bytes());

    let res = search(dir.path(), &SearchRequest::new("NEEDLE_")).unwrap();
    assert_eq!(res.files[0].lines.len(), 3);
    assert!(res.files[0].lines.iter().all(|l| l.truncated));

    let out_lines: Vec<&str> = res.output.lines().collect();
    // Line 1: far match should have `…[col N]` and trailing `…`
    assert!(out_lines[1].contains("…[col "));
    assert!(out_lines[1].contains("NEEDLE_FAR"));
    assert!(out_lines[1].ends_with('…'));

    // Line 2: near start should NOT have `…[col `, should end with `…`
    assert!(!out_lines[2].contains("…[col "));
    assert!(out_lines[2].contains("NEEDLE_NEAR"));
    assert!(out_lines[2].ends_with('…'));

    // Line 3: UTF-8 boundary handled cleanly
    assert!(out_lines[3].contains("…[col "));
    assert!(out_lines[3].contains("NEEDLE_UTF8"));
}

#[test]
fn files_mode_listing_matching_and_pagination() {
    let dir = TempDir::new().unwrap();
    for i in 1..=25 {
        let body = if i % 2 == 0 {
            "even_marker\n"
        } else {
            "odd_marker\n"
        };
        write_file(dir.path(), &format!("src/f{i:02}.rs"), body.as_bytes());
    }
    write_file(dir.path(), "src/bin.dat", b"\x00\x01even_marker\x02");

    // Empty pattern in files mode lists all non-ignored files (including bin.dat), paginated at 20.
    let list_p1 = search(
        dir.path(),
        &SearchRequest {
            pattern: String::new(),
            path: None,
            opts: "files".to_string(),
        },
    )
    .unwrap();
    assert_eq!(list_p1.files.len(), 20);
    assert_eq!(list_p1.next_skip, Some(20));
    assert!(list_p1.output.starts_with("src/\n"));
    assert!(!list_p1.output.contains('#'));
    assert!(list_p1.output.ends_with("[20 files; more: skip=20]"));

    let list_p2 = search(
        dir.path(),
        &SearchRequest {
            pattern: String::new(),
            path: None,
            opts: "files,skip=20".to_string(),
        },
    )
    .unwrap();
    assert_eq!(list_p2.files.len(), 6);
    assert_eq!(list_p2.next_skip, None);
    assert!(list_p2.output.ends_with("[6 files]"));

    // Pattern in files mode searches content and skips binary.
    let match_files = search(
        dir.path(),
        &SearchRequest {
            pattern: "even_marker".to_string(),
            path: None,
            opts: "files".to_string(),
        },
    )
    .unwrap();
    assert_eq!(match_files.files.len(), 12);
    assert_eq!(match_files.skipped_binary, 1);
    assert!(!match_files.output.contains("bin.dat"));
    assert!(!match_files.output.contains('#'));
}

#[test]
fn path_lists_globs_exclusions_and_gitignore() {
    let dir = TempDir::new().unwrap();
    write_file(dir.path(), ".gitignore", b"ignored_dir/\n*.log\n");
    write_file(dir.path(), "ignored_dir/a.rs", b"findme\n");
    write_file(dir.path(), "debug.log", b"findme\n");
    write_file(dir.path(), "crates/a/lib.rs", b"findme\n");
    write_file(dir.path(), "crates/a/tests/t.rs", b"findme\n");
    write_file(dir.path(), "crates/b/mod.rs", b"findme\n");
    write_file(dir.path(), "docs/guide.md", b"findme\n");

    // Default workspace root respects .gitignore.
    let res_root = search(dir.path(), &SearchRequest::new("findme")).unwrap();
    let paths: Vec<&str> = res_root.files.iter().map(|f| f.path.0.as_str()).collect();
    assert_eq!(
        paths,
        vec![
            "crates/a/lib.rs",
            "crates/a/tests/t.rs",
            "crates/b/mod.rs",
            "docs/guide.md",
        ]
    );

    // Semicolon list + !exclusion globs.
    let res_list = search(
        dir.path(),
        &SearchRequest {
            pattern: "findme".to_string(),
            path: Some("crates; docs/guide.md; !**/tests/**; !*.md".to_string()),
            opts: String::new(),
        },
    )
    .unwrap();
    let list_paths: Vec<&str> = res_list.files.iter().map(|f| f.path.0.as_str()).collect();
    assert_eq!(list_paths, vec!["crates/a/lib.rs", "crates/b/mod.rs"]);

    // Glob inclusion + exclusion-only.
    let res_glob = search(
        dir.path(),
        &SearchRequest {
            pattern: "findme".to_string(),
            path: Some("*.rs; !crates/b/**".to_string()),
            opts: String::new(),
        },
    )
    .unwrap();
    let glob_paths: Vec<&str> = res_glob.files.iter().map(|f| f.path.0.as_str()).collect();
    assert_eq!(glob_paths, vec!["crates/a/lib.rs", "crates/a/tests/t.rs"]);

    // Missing literal path returns PathNotFound error.
    let err = search(
        dir.path(),
        &SearchRequest {
            pattern: "findme".to_string(),
            path: Some("does/not/exist".to_string()),
            opts: String::new(),
        },
    )
    .unwrap_err();
    assert!(matches!(err, SearchError::PathNotFound(_)));
}

#[test]
fn binary_files_skipped_and_zero_match_counts() {
    let dir = TempDir::new().unwrap();
    write_file(dir.path(), "a.txt", b"hello world\n");
    write_file(dir.path(), "b.txt", b"another line\n");
    write_file(dir.path(), "img.bin", b"\x89PNG\r\n\x1a\n\x00absent_needle");
    write_file(dir.path(), "nul_match.bin", b"absent_needle\x00trailing");
    write_file(dir.path(), "bad_utf8.bin", b"absent_needle\xff\xfe\xfd");

    let res = search(dir.path(), &SearchRequest::new("absent_needle")).unwrap();
    assert_eq!(
        res.output,
        "No matches (searched 2 files; 3 skipped binary)"
    );
    assert_eq!(res.searched_files, 2);
    assert_eq!(res.skipped_binary, 3);
    assert!(res.files.is_empty());
}

#[test]
fn opts_i_fixed_word_multiline_and_crlf() {
    let dir = TempDir::new().unwrap();
    let crlf_text =
        "fn Alpha() {\r\n    let x = vec![1, 2];\r\n    return 1;\r\n}\r\nfn AlphaBeta() {}\r\n";
    write_file(dir.path(), "win.rs", crlf_text.as_bytes());

    // Case-insensitive + word boundary.
    let res_iw = search(
        dir.path(),
        &SearchRequest {
            pattern: "alpha".to_string(),
            path: None,
            opts: "i,w".to_string(),
        },
    )
    .unwrap();
    assert_eq!(res_iw.files[0].line_numbers(), vec![1]);
    assert!(!res_iw.output.contains('\r'));

    // Fixed string with regex metacharacters.
    let res_f = search(
        dir.path(),
        &SearchRequest {
            pattern: "vec![1, 2]".to_string(),
            path: None,
            opts: "F".to_string(),
        },
    )
    .unwrap();
    assert_eq!(res_f.files[0].line_numbers(), vec![2]);

    // Multiline match across LF/CRLF boundary.
    let res_ml = search(
        dir.path(),
        &SearchRequest {
            pattern: r"vec!\[1, 2\];\r?\n\s+return 1;".to_string(),
            path: None,
            opts: "multiline".to_string(),
        },
    )
    .unwrap();
    assert_eq!(res_ml.files[0].line_numbers(), vec![2, 3]);
    assert!(!res_ml.output.contains('\r'));
}
