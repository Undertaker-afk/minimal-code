# Graph Report - minimal-code  (2026-11-28)

## Corpus Check
- cluster-only mode — file stats not available

## Summary
- 1810 nodes · 3919 edges · 106 communities (82 shown, 24 thin omitted)
- Extraction: 97% EXTRACTED · 3% INFERRED · 0% AMBIGUOUS · INFERRED: 136 edges (avg confidence: 0.82)
- Token cost: 22,937 input · 22,388 output

## Graph Freshness
- Built from commit: `7f966da6`
- Run `git rev-parse HEAD` and compare to check if the graph is stale.
- Run `graphify update .` after code changes (no API cost).

## Community Hubs (Navigation)
- Child Process Execution
- Text Preview and EOL
- Test Fixtures
- Chat UI Components
- Line Mapping Algorithm
- Output Compression
- Versioned File Store
- Execution and Session Control
- File System Errors
- Project Docs and Planning
- Dot Matrix Rendering
- UI Theme and Styling
- Patch AST Structures
- Secret Redaction
- Patch Application Logic
- Search and File Matching
- LLM Response Decoding
- Patch Formatting
- Generated File Detection
- Session Configuration
- UI Activity Animation
- Chat Management
- Event Ledger
- File System Tests
- Line Patch Parsing
- Token Counting
- Session Process Tests
- Operation Line Parsing
- test
- mc-store/src/lib.rs
- store.rs
- AnthropicProvider
- mc-fs/src/lib.rs
- Normalized
- engine.rs
- Output
- App
- atomic.rs
- search_tests.rs
- Path and Glob Utilities
- Shell Invocation
- Search Sink and Matching
- Error Types
- File Encoding and Errors
- Sidebar Sizing
- Message Parsing Constants
- Patch Parser Tests
- Console Command Parsing
- Token Encoding and Counting
- LLM Request Handling
- Token Usage and Cost
- Model Registry
- Agent and Tooling Milestones
- Process and IO Errors
- Edit Operations
- Ledger Index Aggregates
- Benchmark Analysis Scripts
- Provenance and Tags
- Chat UI Components
- Workspace File Writes
- File Tree Rendering
- Seen Range Tracking
- logo.py
- Request
- LlmError
- tnt.py
- StoreError
- ContentBlock
- bench_tok.py
- ShellKind
- .sidebar
- Milestone M6
- Milestone M2
- TokenError
- Milestone M0
- mc-agent crate
- State
- Origin
- RecordOutcome
- mc-core
- Milestone M1
- Milestone M8
- HeaderParse
- Snapshot
- Milestone M7
- mc-frontend RESEARCH.md
- Token Ledger
- JetBrains Mono License
- DM Sans License
- Agent Module
- Edit Module
- Execution Module
- Frontend Module
- LLM Module
- Patch Fuzzing
- Shape Components
- Selective Context Compression
- Core Module
- Language Server Protocol
- Execution Flow
- Write Operations

## God Nodes (most connected - your core abstractions)
1. `PathKey` - 71 edges
2. `FsError` - 50 edges
3. `Tag` - 42 edges
4. `Store` - 42 edges
5. `Session` - 27 edges
6. `App` - 27 edges
7. `Span` - 24 edges
8. `LinePatchParser` - 23 edges
9. `PatchEvent` - 22 edges
10. `Request` - 22 edges

## Surprising Connections (you probably didn't know these)
- `strip_verbatim_handles_drive_and_unc()` --calls--> `strip_verbatim_prefix()`  [INFERRED]
  crates/mc-fs/tests/fs_tests.rs → crates/mc-fs/src/path.rs
- `mc-frontend application icon` --references--> `mc-frontend`  [INFERRED]
  crates/mc-frontend/assets/icon.png → crates/mc-frontend/PLAN.md
- `App` --references--> `DotField`  [INFERRED]
  crates/mc-frontend/src/main.rs → crates/mc-frontend/src/dot_matrix.rs
- `Ledger` --references--> `File`  [INFERRED]
  crates/mc-tokens/src/ledger.rs → crates/mc-search/src/tree.rs
- `App` --references--> `Task`  [INFERRED]
  crates/mc-frontend/src/main.rs → crates/mc-tokens/src/ledger.rs

## Import Cycles
- 1-file cycle: `crates/mc-store/src/store.rs -> crates/mc-store/src/store.rs`
- 1-file cycle: `crates/mc-frontend/src/activity.rs -> crates/mc-frontend/src/activity.rs`
- 1-file cycle: `crates/mc-frontend/src/chat.rs -> crates/mc-frontend/src/chat.rs`
- 1-file cycle: `crates/mc-frontend/src/sidebar_size.rs -> crates/mc-frontend/src/sidebar_size.rs`
- 1-file cycle: `crates/mc-frontend/src/status.rs -> crates/mc-frontend/src/status.rs`
- 1-file cycle: `crates/mc-frontend/src/dot_matrix.rs -> crates/mc-frontend/src/dot_matrix.rs`
- 1-file cycle: `crates/mc-frontend/src/theme.rs -> crates/mc-frontend/src/theme.rs`
- 2-file cycle: `crates/mc-store/src/lib.rs -> crates/mc-store/src/store.rs -> crates/mc-store/src/lib.rs`
- 2-file cycle: `crates/mc-store/src/lib.rs -> crates/mc-store/src/tag.rs -> crates/mc-store/src/lib.rs`
- 2-file cycle: `crates/mc-store/src/lib.rs -> crates/mc-store/src/linemap.rs -> crates/mc-store/src/lib.rs`
- 2-file cycle: `crates/mc-store/src/lib.rs -> crates/mc-store/src/seen.rs -> crates/mc-store/src/lib.rs`
- 2-file cycle: `crates/mc-text/src/lib.rs -> crates/mc-text/src/normalize.rs -> crates/mc-text/src/lib.rs`
- 2-file cycle: `crates/mc-text/src/lib.rs -> crates/mc-text/src/preview.rs -> crates/mc-text/src/lib.rs`
- 2-file cycle: `crates/mc-text/src/lib.rs -> crates/mc-text/src/render.rs -> crates/mc-text/src/lib.rs`
- 2-file cycle: `crates/mc-patch/src/lib.rs -> crates/mc-patch/src/parser.rs -> crates/mc-patch/src/lib.rs`
- 2-file cycle: `crates/mc-search/src/engine.rs -> crates/mc-search/src/tree.rs -> crates/mc-search/src/engine.rs`
- 2-file cycle: `crates/mc-search/src/lib.rs -> crates/mc-search/src/opts.rs -> crates/mc-search/src/lib.rs`
- 2-file cycle: `crates/mc-exec/src/error.rs -> crates/mc-exec/src/lib.rs -> crates/mc-exec/src/error.rs`
- 2-file cycle: `crates/mc-exec/src/lib.rs -> crates/mc-exec/src/session.rs -> crates/mc-exec/src/lib.rs`
- 2-file cycle: `crates/mc-exec/src/lib.rs -> crates/mc-exec/src/output.rs -> crates/mc-exec/src/lib.rs`

## Hyperedges (group relationships)
- **Core tool suite** — plan_tool_read, plan_tool_search, plan_tool_edit, plan_tool_write, plan_tool_run, plan_tool_lsp [EXTRACTED 1.00]
- **Discovery Index Covers Deferred Resources** — plan_discovery_index, plan_mcp_client, plan_skills_commands, plan_project_kb, plan_session_kb [EXTRACTED 1.00]
- **One Core, Three Front-Ends** — plan_mc_core, plan_gpui_app, plan_headless_jsonl, plan_acp_agent [EXTRACTED 1.00]
- **Core Tools** — plan_read_tool, plan_search_tool, plan_edit_tool, plan_write_tool, plan_run_tool [EXTRACTED 1.00]
- **Core tool set** — plan_read_tool, plan_search_tool, plan_edit_tool, plan_write_tool, plan_run_tool, plan_lsp_tool [EXTRACTED 1.00]
- **Edit Engine Crates** — plan_mc_patch, plan_mc_edit, plan_mc_store [EXTRACTED 1.00]
- **Safety Defense Layers** — plan_protected_paths, plan_hooks_v1, plan_secrets_redaction, plan_checkpoints_shell, plan_approval_classifier [EXTRACTED 1.00]

## Communities (106 total, 24 thin omitted)

### Community 0 - "Child Process Execution"
Cohesion: 0.06
Nodes (30): ALLOWLIST, child_env(), env_key(), env_map(), parent(), scrub_drops_secrets_and_forces_hygiene(), tty_term_is_a_terminal_name(), windows_allowlist_is_case_insensitive() (+22 more)

### Community 1 - "Text Preview and EOL"
Cohesion: 0.09
Nodes (56): Eol, Crlf, Lf, Mixed, ADDED_RUN_EDGE, ADDED_RUN_LIMIT, coalesce(), crlf_header_and_column_cap() (+48 more)

### Community 2 - "Test Fixtures"
Cohesion: 0.05
Nodes (52): ANSI_PROGRESS, CARGO_BUILD_NOISE, CARGO_TEST_FAIL, JEST_FAIL, NEXTEST_FAIL, NORMAL_CODE, NPM_INSTALL, PYTEST_FAIL (+44 more)

### Community 3 - "Chat UI Components"
Cohesion: 0.05
Nodes (20): HEADLINE, COLUMN_WIDTH, FLOAT_GAP, CHAT_PLACEHOLDER, MIN_WINDOW, START_PLACEHOLDER, LOGO_TEXT, LOGO_WIDTH (+12 more)

### Community 4 - "Line Mapping Algorithm"
Cohesion: 0.08
Nodes (24): AnchorLoc, Block, Gap, Range, compose_matches_stepwise_mapping(), deletion_and_eof_gap(), empty_files_and_out_of_range(), identity_and_edits() (+16 more)

### Community 5 - "Output Compression"
Cohesion: 0.07
Nodes (25): cargo_build_drops_noise_keeps_errors(), CARGO_NOISE, cargo_test_keeps_failures_and_result(), CargoRustc, CargoTest, compress_test_output(), Compressor, Generic (+17 more)

### Community 6 - "Versioned File Store"
Cohesion: 0.14
Nodes (6): PathKey, VersionId, PathHistory, retained_bytes(), Store, Version

### Community 7 - "Execution and Session Control"
Cohesion: 0.10
Nodes (25): DEFAULT_WAIT, MAX_LIVE_JOBS, MAX_WAIT, line_text(), clamp_defaults_and_caps(), clamp_wait(), ExitInfo, finish_from() (+17 more)

### Community 8 - "File System Errors"
Cohesion: 0.10
Nodes (35): FsError, Ambiguous, BinaryFile, InvalidGlob, InvalidPath, InvalidRoot, Io, NotFound (+27 more)

### Community 9 - "Project Docs and Planning"
Cohesion: 0.07
Nodes (33): PLAN.md, README.md, PLAN.md, prototype measurements, mc-frontend application icon, GPUI, mc-frontend, mc-frontend PLAN.md (+25 more)

### Community 10 - "Dot Matrix Rendering"
Cohesion: 0.11
Nodes (20): CELL, density(), dot_at(), dot_strength_stays_in_range_and_moves_smoothly(), DotField, Frame, FRAME, FREQUENCY (+12 more)

### Community 11 - "UI Theme and Styling"
Cohesion: 0.08
Nodes (29): BACKGROUND, BASE, BORDER, BORDER_STRONG, CODE_FONT_DATA, CODE_FONT_FAMILY, float_shadow(), FONT_DATA (+21 more)

### Community 12 - "Patch AST Structures"
Cohesion: 0.12
Nodes (26): BodyRow, Add, Ctx, Del, Op, Cut, Eof, Move (+18 more)

### Community 13 - "Secret Redaction"
Cohesion: 0.12
Nodes (31): does_not_redact_normal_code(), does_not_redact_short_or_placeholder_values(), find_aws(), find_github(), find_high_entropy(), find_jwt(), find_pem(), find_sk() (+23 more)

### Community 14 - "Patch Application Logic"
Cohesion: 0.14
Nodes (22): any_mutate(), apply_hashline(), apply_linerange(), apply_ops(), apply_patch_v4a(), apply_replace(), check_tag(), edit_tool() (+14 more)

### Community 15 - "Search and File Matching"
Cohesion: 0.11
Nodes (19): build_matcher(), execute_search(), read_normalized_utf8(), run_files_mode(), DisplayedLine, FileHits, search_with_tags(), SearchError (+11 more)

### Community 16 - "LLM Response Decoding"
Cohesion: 0.12
Nodes (29): anthropic_fixture_decodes_text_tool_usage_stop(), anthropic_thinking_fixture_preserves_signature_for_replay(), AnthropicDecodeState, compatible_fixture_decodes_string_args_usage_and_reasoning(), decode_anthropic(), decode_compatible(), decode_responses(), Event (+21 more)

### Community 17 - "Patch Formatting"
Cohesion: 0.11
Nodes (21): apply(), fmt_hl1_json(), fmt_hl3_freeform(), fmt_hl3_json(), fmt_lazy(), fmt_multiedit(), fmt_str_replace(), fmt_write() (+13 more)

### Community 18 - "Generated File Detection"
Cohesion: 0.10
Nodes (11): GENERATED_HEADER_MAX_BYTES, GeneratedConfig, GeneratedDetector, GeneratedReason, ContentMarker, Glob, Lockfile, LOCKFILE_NAMES (+3 more)

### Community 19 - "Session Configuration"
Cohesion: 0.16
Nodes (10): JobId, Config, Event, Exited, Notify, lock(), Outcome, Finished (+2 more)

### Community 20 - "UI Activity Animation"
Cohesion: 0.11
Nodes (20): Activity, Editing, Searching, Subagent, Thinking, cells(), CENTERS, delays_match_the_original_files() (+12 more)

### Community 21 - "Chat Management"
Cohesion: 0.13
Nodes (14): Chat, Chats, first_message_starts_a_chat_and_the_next_one_joins_it(), long_titles_are_cut_without_breaking_umlauts(), Message, new_chat_and_select_switch_between_chats(), texts(), title_from() (+6 more)

### Community 22 - "Event Ledger"
Cohesion: 0.12
Nodes (15): GuardEvent, Ledger, LedgerEvent, Call, Guard, Request, Result, RequestEvent (+7 more)

### Community 23 - "File System Tests"
Cohesion: 0.13
Nodes (18): atomic_write_leaves_no_temp_files_and_preserves_permissions(), atomic_write_respects_create_parents_false_and_readonly(), detects_generated_files_by_markers_lockfiles_and_globs(), encodings_bom_binary_and_size_limit(), external_change_detection_handles_unchanged_same_size_modified_and_deleted(), is_windows_symlink_privilege_err(), path_policy_normalises_relative_and_inside_absolute(), protected_paths_refuse_writes_with_reason_and_allow_reads() (+10 more)

### Community 24 - "Line Patch Parsing"
Cohesion: 0.15
Nodes (10): normalised(), header_basic(), parse_header(), parse_tag_token(), is_body_row(), is_elision_row(), is_fence_line(), is_read_row() (+2 more)

### Community 25 - "Token Counting"
Cohesion: 0.15
Nodes (11): cl100k_counts_non_empty_text(), claude_estimator_applies_multiplier(), ClaudeContentKind, Code, Json, Prose, ClaudeEstimator, ClaudeMultipliers (+3 more)

### Community 26 - "Session Process Tests"
Cohesion: 0.26
Nodes (20): command_runs_in_the_given_cwd(), dropping_the_session_kills_a_sleeper(), echo_and_exit_zero(), environment_is_scrubbed(), exit_codes_propagate(), expect_running(), finished(), kill_reaps_a_child_tree() (+12 more)

### Community 27 - "Operation Line Parsing"
Cohesion: 0.20
Nodes (24): cut_trailing_colon(), is_uint(), move_arrow(), OpParse, Malformed, NotOp, Ok, parse_cut() (+16 more)

### Community 28 - "test"
Cohesion: 0.09
Nodes (24): name, runs-on, steps, env, CARGO_TERM_COLOR, jobs, deny, test (+16 more)

### Community 29 - "mc-store/src/lib.rs"
Cohesion: 0.14
Nodes (21): DEFAULT_BUDGET_BYTES, DEFAULT_MAX_PATHS, DEFAULT_MAX_VERSIONS, DEFAULT_RETAIN_TEXT_MAX, DEFAULT_TAG_MAX, NOOP_HARD_LIMIT, NoopVerdict, Diagnostic (+13 more)

### Community 30 - "store.rs"
Cohesion: 0.26
Nodes (17): Budget, byte_budget_drops_old_text_before_the_tip(), CallId, chain_remaps_only_unchanged_lines(), crlf_and_bom_refresh_metadata_without_a_new_version(), invalid_utf8_is_binary(), lru_drops_the_cold_path(), named_registers_roundtrip_and_reject_bad_names() (+9 more)

### Community 31 - "AnthropicProvider"
Cohesion: 0.16
Nodes (6): AnthropicProvider, Caps, ModelId, OpenAiCompatibleProvider, OpenAiResponsesProvider, Provider

### Community 32 - "mc-fs/src/lib.rs"
Cohesion: 0.18
Nodes (15): BINARY_SNIFF_LEN, convert_utf16_to_utf8(), decode_editable_bytes(), DEFAULT_MAX_FILE_BYTES, detect_bomless_utf16(), detect_eol(), Eol, Crlf (+7 more)

### Community 33 - "Normalized"
Cohesion: 0.16
Nodes (15): build_snapshot(), join_lf(), bom_is_stripped_and_restored(), character_bom_on_str(), DecodeError, empty_and_single_newline(), invalid_utf8(), join_lines() (+7 more)

### Community 34 - "engine.rs"
Cohesion: 0.15
Nodes (12): build_rendered_rows(), ceil_char_boundary(), DEFAULT_FILES_PER_PAGE, DEFAULT_MATCHES_PER_FILE, DEFAULT_MATCHES_PER_PAGE, FileMatchSink, floor_char_boundary(), KeptMatch (+4 more)

### Community 35 - "Output"
Cohesion: 0.19
Nodes (9): Assembler, MAX_PARTIAL, Output, OutputLine, splits_across_chunks_and_keeps_crlf(), stderr_is_labelled(), Stream, Stderr (+1 more)

### Community 37 - "atomic.rs"
Cohesion: 0.16
Nodes (14): atomic_write(), AtomicWriteOptions, collect_written_meta(), in_place_write_with_backup(), is_sharing_violation(), sync_parent_dir(), WriteStrategy, AtomicRename (+6 more)

### Community 38 - "search_tests.rs"
Cohesion: 0.22
Nodes (14): default_tag(), search(), basic_folding_and_edit_ready_output(), binary_files_skipped_and_zero_match_counts(), context_mode_markers_and_seen_lines(), custom_tag_provider_closure_supplies_tags(), file_cap_20_per_page_and_pagination(), files_mode_listing_matching_and_pagination() (+6 more)

### Community 39 - "Path and Glob Utilities"
Cohesion: 0.23
Nodes (10): build_glob_set(), CandidateFile, dedup_paths(), expand_glob_pattern(), glob_dir_prefix(), has_glob_meta(), PathPlan, resolve_against_root() (+2 more)

### Community 40 - "Shell Invocation"
Cohesion: 0.22
Nodes (13): encode_powershell(), encoded_command_roundtrip_contains_prelude_and_body(), find_on_path(), invocation(), invocation_uses_dash_c_for_sh(), invocation_uses_encoded_command_on_windows(), powershell_script(), resolve_finds_a_shell() (+5 more)

### Community 41 - "Search Sink and Matching"
Cohesion: 0.19
Nodes (4): AnyMatchSink, build_searcher(), FileMatchSink<'a>, strip_eol()

### Community 42 - "Error Types"
Cohesion: 0.12
Nodes (15): ErrorKind, FileNotFound, Loop, MissingTag, NoChange, OtherFileTag, OutOfRange, Overlap (+7 more)

### Community 43 - "File Encoding and Errors"
Cohesion: 0.13
Nodes (9): FileEncoding, Utf16Be, Utf16Le, Utf32Be, Utf32Le, Utf8, Utf8Bom, format_candidates() (+1 more)

### Community 44 - "Sidebar Sizing"
Cohesion: 0.18
Nodes (10): a_small_window_limits_the_width_without_forgetting_it(), DEFAULT_WIDTH, dragging_far_left_hides_and_dragging_back_shows(), dragging_resizes_within_limits(), fit(), HIDE_BELOW, MAX_WIDTH, MIN_PAGE_WIDTH (+2 more)

### Community 45 - "Message Parsing Constants"
Cohesion: 0.12
Nodes (13): auto_prefixed(), BAD_HEADER, BAD_OP, BAD_RANGE, BODY_AFTER_NON_PUT, DIFF_ROWS, ELISION_ROW, empty_put_as_cut() (+5 more)

### Community 46 - "Patch Parser Tests"
Cohesion: 0.22
Nodes (14): parse_multiple_sections(), parse_patch(), parse_simple_put(), auto_prefix_plain_rows(), cut_trailing_colon_normalizes(), diff_rows_rejected(), empty_put_becomes_cut(), fence_lines_stripped() (+6 more)

### Community 47 - "Console Command Parsing"
Cohesion: 0.19
Nodes (11): Command, Empty, Help, History, Prompt, Quit, Unknown, keeps_history_and_stops_at_quit() (+3 more)

### Community 48 - "Token Encoding and Counting"
Cohesion: 0.16
Nodes (5): TiktokenEncoding, Cl100kBase, O200kBase, TiktokenTokenizer, Tokenizer

### Community 49 - "LLM Request Handling"
Cohesion: 0.16
Nodes (9): anthropic_request_golden(), CacheBreakpoint, CacheScope, Message, System, compatible_request_golden(), CountTokensFuture, req() (+1 more)

### Community 50 - "Token Usage and Cost"
Cohesion: 0.20
Nodes (8): cost(), lifetime_cost(), lifetime_cost_matches_plan_table(), LifetimeCost, ModelPrice, PricePerMillionTokens, usage_cost(), usd()

### Community 51 - "Model Registry"
Cohesion: 0.22
Nodes (7): ModelRegistry, ModelSpec, parse_registry_toml(), rejects_unknown_tokenizer(), TokenizerKind, Claude, Tiktoken

### Community 52 - "Agent and Tooling Milestones"
Cohesion: 0.17
Nodes (15): ACP Agent, Discovery Index, Headless JSONL, L17 Discoverable, Not Loaded, Milestone M3, Milestone M5, MCP Client, Plan Mode (+7 more)

### Community 53 - "Process and IO Errors"
Cohesion: 0.15
Nodes (10): Error, BadCwd, BadNotify, EmptyCommand, Io, KillTimeout, Pty, ShellNotFound (+2 more)

### Community 54 - "Edit Operations"
Cohesion: 0.18
Nodes (8): LineNo, OpHeader, Cut, Eof, Move, Put, Replace, Range

### Community 55 - "Ledger Index Aggregates"
Cohesion: 0.20
Nodes (4): index_aggregates(), LedgerIndex, TaskAggregate, ToolAggregate

### Community 57 - "Provenance and Tags"
Cohesion: 0.19
Nodes (5): Anchor, LineNo, Tag, tag_roundtrip(), Provenance

### Community 58 - "Chat UI Components"
Cohesion: 0.22
Nodes (3): App, message_row(), App

### Community 59 - "Workspace File Writes"
Cohesion: 0.24
Nodes (3): WriteResult, FsConfig, WorkspaceFs

### Community 60 - "File Tree Rendering"
Cohesion: 0.37
Nodes (11): plural(), RenderedFile, F, file_basename(), fold_dir(), format_files_tree(), format_search_tree(), insert_path() (+3 more)

### Community 61 - "Seen Range Tracking"
Cohesion: 0.24
Nodes (3): ignores_zero_and_swaps_inverted_ends(), merges_overlaps_and_adjacent_runs(), SeenSet

### Community 62 - "logo.py"
Cohesion: 0.35
Nodes (7): dots(), frame_geometry(), layout(), main(), pad(), png(), svg()

### Community 63 - "Request"
Cohesion: 0.41
Nodes (8): anthropic_request(), block_text(), cache_control(), compatible_request(), Request, responses_request(), sorted_tools(), Tool

### Community 64 - "LlmError"
Cohesion: 0.30
Nodes (7): checked(), LlmError, Http, IncompleteSse, Status, retryable(), tokio_sleep()

### Community 65 - "tnt.py"
Cohesion: 0.27
Nodes (4): chat(), list_models(), _load(), _req()

### Community 66 - "StoreError"
Cohesion: 0.18
Nodes (10): ResolveError, Remap, Store, StoreError, BadRegisterName, NotAncestor, NotRetained, UnknownPath (+2 more)

### Community 67 - "ContentBlock"
Cohesion: 0.20
Nodes (10): ContentBlock, Image, Opaque, Text, Message, Assistant, System, ToolResult (+2 more)

### Community 68 - "bench_tok.py"
Cohesion: 0.36
Nodes (5): formats(), h2(), lines(), main(), one()

### Community 69 - "ShellKind"
Cohesion: 0.25
Nodes (6): ShellKind, Bash, GitBash, Pwsh, Sh, WindowsPowerShell

### Community 71 - "Milestone M6"
Cohesion: 0.25
Nodes (8): Approval Classifier, Cache-Aware Masking, Model-Callable Checkpoint/Rewind, Goal Mode, L16 Mask, Don't Summarise, L19 Deterministic Safety First, Models Last, L20 The Runtime Ends Loops, Not the Model, Milestone M6

### Community 72 - "Milestone M2"
Cohesion: 0.25
Nodes (8): Checkpoints with Shell Side Effects, Hooks v1, Interception Layer, L18 Interception Before Invention, Milestone M2, Protected Paths and Rules, run v2 Exec Sessions, Secrets Redaction

### Community 73 - "TokenError"
Cohesion: 0.29
Nodes (7): TokenError, InvalidRegistry, Io, Json, TomlParse, UnknownModel, UnsupportedTokenizer

### Community 74 - "Milestone M0"
Cohesion: 0.33
Nodes (6): L14 The Bill Is Startup Tax × Turns, L21 Storage Is a Cost Too, Milestone M0, Rust Stack, Startup Tax Metric, Storage and Footprint

### Community 75 - "mc-agent crate"
Cohesion: 0.33
Nodes (6): mc-agent crate, mc-app crate, mc-llm crate, Provider trait, Runaway Guard, task tool

### Community 76 - "State"
Cohesion: 0.40
Nodes (5): State, BetweenSections, InBody, InSection, RecoverSection

### Community 77 - "Origin"
Cohesion: 0.40
Nodes (5): Origin, External, Lsp, OwnEdit, Read

### Community 78 - "RecordOutcome"
Cohesion: 0.40
Nodes (5): RecordOutcome, Stored, TagOnly, Unchanged, Untagged

### Community 79 - "mc-core"
Cohesion: 0.50
Nodes (5): mc-core, mc-fs, mc-search, mc-store, mc-text

### Community 80 - "Milestone M1"
Cohesion: 0.40
Nodes (5): AGENTS.md Instruction Files, ask Tool, Batched Read Targets, Environment Hygiene, Milestone M1

### Community 81 - "Milestone M8"
Cohesion: 0.40
Nodes (5): browser Tool, DAP debug Tool, Milestone M8, Plugin Install, Windows Sandbox Tier 2 Evaluation

### Community 82 - "HeaderParse"
Cohesion: 0.50
Nodes (4): HeaderParse, Malformed, NotHeader, Ok

### Community 84 - "Milestone M7"
Cohesion: 0.50
Nodes (4): Custom and Parallel Subagents, Milestone M7, Orientation Map and Semantic Search, /review Subagent

### Community 85 - "mc-frontend RESEARCH.md"
Cohesion: 0.67
Nodes (3): mc-frontend RESEARCH.md, syntect, tree-sitter

## Knowledge Gaps
- **269 isolated node(s):** `Pipe`, `Pty`, `Crlf`, `Lf`, `Mixed` (+264 more)
  These have ≤1 connection - possible missing edges or undocumented components. (Counts symbols only; 563 node(s) total have ≤1 connection when file, concept and rationale nodes are included.)
- **24 thin communities (<3 nodes) omitted from report** — run `graphify query` to explore isolated nodes.

## Suggested Questions
_Questions this graph is uniquely positioned to answer:_

- **Why does `Tag` connect `Provenance and Tags` to `Text Preview and EOL`, `engine.rs`, `search_tests.rs`, `Versioned File Store`, `Patch AST Structures`, `RecordOutcome`, `Search and File Matching`, `HeaderParse`, `Snapshot`, `Line Patch Parsing`, `Operation Line Parsing`, `File Tree Rendering`, `mc-store/src/lib.rs`, `store.rs`?**
  _High betweenness centrality (0.151) - this node is a cross-community bridge._
- **Are the 3 inferred relationships involving `Tag` (e.g. with `custom_tag_provider_closure_supplies_tags()` and `crlf_header_and_column_cap()`) actually correct?**
  _`Tag` has 3 INFERRED edges - model-reasoned connections that need verification._
- **What connects `Pipe`, `Pty`, `Crlf` to the rest of the system?**
  _269 weakly-connected nodes found - possible documentation gaps or missing edges._
- **Should `Child Process Execution` be split into smaller, more focused modules?**
  _Cohesion score 0.060515873015873016 - nodes in this community are weakly interconnected._
- **Why does `PathKey` connect `Versioned File Store` to `mc-fs/src/lib.rs`, `Normalized`, `engine.rs`, `atomic.rs`, `Path and Glob Utilities`, `File System Errors`, `File Encoding and Errors`, `Search and File Matching`, `Generated File Detection`, `Snapshot`, `Provenance and Tags`, `Workspace File Writes`, `File Tree Rendering`, `store.rs`?**
  _High betweenness centrality (0.112) - this node is a cross-community bridge._
- **Should `Text Preview and EOL` be split into smaller, more focused modules?**
  _Cohesion score 0.09370199692780339 - nodes in this community are weakly interconnected._
- **Why does `Error` connect `Process and IO Errors` to `Execution and Session Control`, `Shell Invocation`, `File Encoding and Errors`, `LLM Request Handling`, `Session Configuration`?**
  _High betweenness centrality (0.110) - this node is a cross-community bridge._