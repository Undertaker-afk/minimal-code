# Graph Report - Coding Agent  (2026-11-28)

## Corpus Check
- cluster-only mode — file stats not available

## Summary
- 3252 nodes · 8282 edges · 143 communities (123 shown, 20 thin omitted)
- Extraction: 93% EXTRACTED · 7% INFERRED · 0% AMBIGUOUS · INFERRED: 602 edges (avg confidence: 0.8)
- Token cost: 0 input · 0 output

## Graph Freshness
- Built from commit: `1f2063be`
- Run `git rev-parse HEAD` and compare to check if the graph is stale.
- Run `graphify update .` after code changes (no API cost).

## Community Hubs (Navigation)
- Code Prototype Workspace
- Hashline Edit Engine
- Benchmark Format Tools
- Runtime Design Principles
- Tokenizer Calibration Tools
- MC Agent Components
- Logo Generation
- Benchmark Analysis
- AI Provider Integration
- Core Tool Descriptions
- Knowledge and Storage
- Execution and Safety
- Commands Tier
- File System Module
- Text Module
- Virtual Paths Tier
- JsonError
- mc-edit/src/resolve.rs
- FsError
- mc-tokens/src/ledger.rs
- Agent
- Selector
- tokenizer.rs
- dot_matrix.rs
- PLAN.md
- theme.rs
- src/session.rs
- Tool
- GeneratedReason
- preview.rs
- redact.rs
- rig
- Loc
- bench_edit.py
- FinishReason
- src/parser.rs
- registry.rs
- Chats
- line.rs
- bench.py
- transcript.rs
- WorkspaceFs
- SearchError
- mc-edit/src/lib.rs
- steering.rs
- Session
- Script
- shell.rs
- mc-llm/src/lib.rs
- Parser
- RecordOutcome
- Event
- LineRange
- steps
- fs_tests.rs
- tests/session.rs
- AnthropicProvider
- scheduler.rs
- plan.rs
- Activity
- AgentEvent
- PathKey
- src/replace.rs
- model.rs
- Value
- agent.rs
- atomic.rs
- PatchEvent
- write.rs
- Output
- mc-search/src/engine.rs
- syntax_tests.rs
- mc-agent/src/lib.rs
- mc-fs/src/lib.rs
- search_tests.rs
- pipeline.rs
- src/outline_syntax.rs
- App
- mc-shape/src/lib.rs
- .execute_calls
- AgentHandle
- ErrorKind
- path_spec.rs
- sidebar_size.rs
- Searcher
- normalize.rs
- dirlist.rs
- console.rs
- MemoryLedger
- Error
- LlmError
- mc-patch/src/messages.rs
- scheduling.rs
- guards.rs
- env.rs
- Milestone M3
- status.rs
- tree.rs
- bench2.py
- .chat_page
- SeenSet
- symbols.rs
- logo.py
- tests/outline_syntax.rs
- FileEncoding
- fixtures.rs
- tnt.py
- pathbuf
- mc-core
- bench_tok.py
- mc-patch/tests/spec.rs
- .sidebar
- St
- Step
- Milestone M6
- Milestone M2
- Message
- Milestone M0
- mc-agent crate
- BareKind
- errors.rs
- TokenizerKind
- Milestone M1
- Milestone M8
- Milestone M7
- WaitMode
- mc-frontend RESEARCH.md
- mc-tokens crate
- JetBrains Mono SIL OFL License
- DM Sans SIL OFL License
- mc-exec
- mc-frontend
- mc-patch-fuzz
- mc-shape
- L15 Compress Only What the Model Will Never Need Verbatim
- mc-core
- lsp
- run
- write

## God Nodes (most connected - your core abstractions)
1. `PathKey` - 133 edges
2. `Tag` - 84 edges
3. `Store` - 67 edges
4. `Lang` - 61 edges
5. `FsError` - 57 edges
6. `LineNo` - 52 edges
7. `WorkspaceFs` - 52 edges
8. `Value` - 51 edges
9. `rig()` - 48 edges
10. `assert_ok()` - 46 edges

## Surprising Connections (you probably didn't know these)
- `strip_verbatim_handles_drive_and_unc()` --calls--> `strip_verbatim_prefix()`  [INFERRED]
  crates/mc-fs/tests/fs_tests.rs → crates/mc-fs/src/path.rs
- `empty_put_streams_put_then_cut()` --calls--> `parse_events()`  [INFERRED]
  crates/mc-patch/tests/stream.rs → crates/mc-patch/src/parser.rs
- `mc-frontend application icon` --references--> `mc-frontend`  [INFERRED]
  crates/mc-frontend/assets/icon.png → crates/mc-frontend/PLAN.md
- `read_path()` --references--> `ToolOutput`  [INFERRED]
  crates/mc-tools/tests/outline_syntax.rs → crates/mc-tools/src/lib.rs
- `read_path()` --references--> `ToolOutput`  [INFERRED]
  crates/mc-tools/tests/tools.rs → crates/mc-tools/src/lib.rs

## Import Cycles
- 1-file cycle: `crates/mc-store/src/store.rs -> crates/mc-store/src/store.rs`
- 1-file cycle: `crates/mc-frontend/src/chat.rs -> crates/mc-frontend/src/chat.rs`
- 1-file cycle: `crates/mc-frontend/src/activity.rs -> crates/mc-frontend/src/activity.rs`
- 1-file cycle: `crates/mc-frontend/src/sidebar_size.rs -> crates/mc-frontend/src/sidebar_size.rs`
- 1-file cycle: `crates/mc-frontend/src/status.rs -> crates/mc-frontend/src/status.rs`
- 1-file cycle: `crates/mc-frontend/src/dot_matrix.rs -> crates/mc-frontend/src/dot_matrix.rs`
- 1-file cycle: `crates/mc-frontend/src/theme.rs -> crates/mc-frontend/src/theme.rs`
- 2-file cycle: `crates/mc-edit/src/lib.rs -> crates/mc-edit/src/replace.rs -> crates/mc-edit/src/lib.rs`
- 2-file cycle: `crates/mc-search/src/engine.rs -> crates/mc-search/src/tree.rs -> crates/mc-search/src/engine.rs`
- 2-file cycle: `crates/mc-search/src/lib.rs -> crates/mc-search/src/opts.rs -> crates/mc-search/src/lib.rs`
- 2-file cycle: `crates/mc-store/src/lib.rs -> crates/mc-store/src/seen.rs -> crates/mc-store/src/lib.rs`
- 2-file cycle: `crates/mc-store/src/lib.rs -> crates/mc-store/src/store.rs -> crates/mc-store/src/lib.rs`
- 2-file cycle: `crates/mc-store/src/lib.rs -> crates/mc-store/src/tag.rs -> crates/mc-store/src/lib.rs`
- 2-file cycle: `crates/mc-store/src/lib.rs -> crates/mc-store/src/linemap.rs -> crates/mc-store/src/lib.rs`
- 2-file cycle: `crates/mc-text/src/lib.rs -> crates/mc-text/src/normalize.rs -> crates/mc-text/src/lib.rs`
- 2-file cycle: `crates/mc-text/src/lib.rs -> crates/mc-text/src/preview.rs -> crates/mc-text/src/lib.rs`
- 2-file cycle: `crates/mc-text/src/lib.rs -> crates/mc-text/src/render.rs -> crates/mc-text/src/lib.rs`
- 2-file cycle: `crates/mc-tools/src/lib.rs -> crates/mc-tools/src/outline_syntax.rs -> crates/mc-tools/src/lib.rs`
- 2-file cycle: `crates/mc-tools/src/lib.rs -> crates/mc-tools/src/read.rs -> crates/mc-tools/src/lib.rs`
- 2-file cycle: `crates/mc-tools/src/lib.rs -> crates/mc-tools/src/search.rs -> crates/mc-tools/src/lib.rs`

## Hyperedges (group relationships)
- **Core tool suite** — plan_tool_read, plan_tool_search, plan_tool_edit, plan_tool_write, plan_tool_run, plan_tool_lsp [EXTRACTED 1.00]
- **Discovery Index Covers Deferred Resources** — plan_discovery_index, plan_mcp_client, plan_skills_commands, plan_project_kb, plan_session_kb [EXTRACTED 1.00]
- **One Core, Three Front-Ends** — plan_mc_core, plan_gpui_app, plan_headless_jsonl, plan_acp_agent [EXTRACTED 1.00]
- **Core Tools** — plan_read_tool, plan_search_tool, plan_edit_tool, plan_write_tool, plan_run_tool [EXTRACTED 1.00]
- **Core tool set** — plan_read_tool, plan_search_tool, plan_edit_tool, plan_write_tool, plan_run_tool, plan_lsp_tool [EXTRACTED 1.00]
- **Edit Engine Crates** — plan_mc_patch, plan_mc_edit, plan_mc_store [EXTRACTED 1.00]
- **Safety Defense Layers** — plan_protected_paths, plan_hooks_v1, plan_secrets_redaction, plan_checkpoints_shell, plan_approval_classifier [EXTRACTED 1.00]

## Communities (143 total, 20 thin omitted)

### Community 0 - "Code Prototype Workspace"
Cohesion: 0.05
Nodes (76): EditOutcome, Status, Failed, NoChange, Ok, assert_err(), assert_ok(), numbered() (+68 more)

### Community 1 - "Hashline Edit Engine"
Cohesion: 0.08
Nodes (27): LineNo, block_end(), enclosing_chain(), find_outermost_starting_on(), is_document_wrapper(), is_leading_trivia(), is_plain_comment(), is_same_line_leaf() (+19 more)

### Community 2 - "Benchmark Format Tools"
Cohesion: 0.05
Nodes (62): ambiguous(), AMBIGUOUS_TEMPLATE, COALESCED_TEMPLATE, created(), CREATED_TEMPLATE, echo_above(), ECHO_ABOVE_TEMPLATE, ECHO_BELOW_TEMPLATE (+54 more)

### Community 3 - "Runtime Design Principles"
Cohesion: 0.06
Nodes (38): build_ops(), patch_text(), reference(), ROp, Delete, Insert, Replace, Seed (+30 more)

### Community 4 - "Tokenizer Calibration Tools"
Cohesion: 0.13
Nodes (19): canonicalize(), collect(), Container, File, Func, Impl, Namespace, Trait (+11 more)

### Community 5 - "MC Agent Components"
Cohesion: 0.06
Nodes (28): first_error(), introduced_error(), CacheEntry, DEFAULT_CACHE_CAPACITY, DEFAULT_MAX_CACHE_BYTES, SyntaxCache, Lang, Bash (+20 more)

### Community 6 - "Logo Generation"
Cohesion: 0.15
Nodes (45): search(), header_tag(), Hook, hook(), json_string(), numbered(), numbered_fns(), put() (+37 more)

### Community 7 - "Benchmark Analysis"
Cohesion: 0.09
Nodes (22): assign_kill_on_close(), assign_pty_job(), CloseOnDrop, CTRL_C_GRACE, exit_code(), interrupt_console(), interrupt_group(), Kind (+14 more)

### Community 8 - "AI Provider Integration"
Cohesion: 0.11
Nodes (46): apply_patch_syntax_rejected(), bare_rows_auto_prefixed(), blank_lines(), block_forms(), canonical_display_round_trips(), colon_less_put_with_rows(), colon_less_range_without_rows_rejected(), content_before_header_rejected() (+38 more)

### Community 9 - "Core Tool Descriptions"
Cohesion: 0.07
Nodes (14): EditCtx<'a>, Budget, NoopVerdict, Diagnostic, Reject, Origin, External, Lsp (+6 more)

### Community 10 - "Knowledge and Storage"
Cohesion: 0.12
Nodes (38): VersionId, Normalized, DIR_DEPTH, DIR_ENTRY_CAP, DIR_PAGE, LineSpan, OUTLINE_MIN_LINES, READ_WINDOW (+30 more)

### Community 11 - "Execution and Safety"
Cohesion: 0.12
Nodes (39): apply(), carried_seen(), fill_registers(), join_lf(), record_and_render(), resolve_dest(), restore_bytes(), Revealed (+31 more)

### Community 12 - "Commands Tier"
Cohesion: 0.07
Nodes (25): cargo_build_drops_noise_keeps_errors(), CARGO_NOISE, cargo_test_keeps_failures_and_result(), CargoRustc, CargoTest, compress_test_output(), Compressor, Generic (+17 more)

### Community 13 - "File System Module"
Cohesion: 0.09
Nodes (35): build_snapshot(), CallId, DEFAULT_BUDGET_BYTES, DEFAULT_MAX_PATHS, DEFAULT_MAX_VERSIONS, DEFAULT_RETAIN_TEXT_MAX, DEFAULT_TAG_MAX, join_lf() (+27 more)

### Community 14 - "Text Module"
Cohesion: 0.09
Nodes (31): call(), cap_skips_the_rest(), Disposition, Duplicate, Run, TooMany, identical_calls_are_deduped_regardless_of_key_order(), loop_hint() (+23 more)

### Community 15 - "Virtual Paths Tier"
Cohesion: 0.06
Nodes (10): HEADLINE, COLUMN_WIDTH, FLOAT_GAP, CHAT_PLACEHOLDER, MIN_WINDOW, START_PLACEHOLDER, LOGO_TEXT, LOGO_WIDTH (+2 more)

### Community 16 - "JsonError"
Cohesion: 0.07
Nodes (24): Esc, Backslash, None, Unicode, JsonError, DuplicateInput, Incomplete, InputNotString (+16 more)

### Community 17 - "mc-edit/src/resolve.rs"
Cohesion: 0.12
Nodes (38): Cur, EditOptions, out_of_range(), aimed_at_authored(), Anch, Gap, Range, AnchErr (+30 more)

### Community 18 - "FsError"
Cohesion: 0.10
Nodes (35): FsError, Ambiguous, BinaryFile, InvalidGlob, InvalidPath, InvalidRoot, Io, NotFound (+27 more)

### Community 19 - "mc-tokens/src/ledger.rs"
Cohesion: 0.09
Nodes (18): GuardEvent, index_aggregates(), Ledger, LedgerEvent, Call, Guard, Request, Result (+10 more)

### Community 20 - "Agent"
Cohesion: 0.13
Nodes (20): Agent, assemble(), Block, Call, Text, Thinking, emit(), End (+12 more)

### Community 21 - "Selector"
Cohesion: 0.09
Nodes (34): Exact, Count, Line, Range, Tail, first(), longest_selector_wins_the_split(), One (+26 more)

### Community 22 - "tokenizer.rs"
Cohesion: 0.10
Nodes (15): cl100k_counts_non_empty_text(), claude_estimator_applies_multiplier(), ClaudeContentKind, Code, Json, Prose, ClaudeEstimator, ClaudeMultipliers (+7 more)

### Community 23 - "dot_matrix.rs"
Cohesion: 0.10
Nodes (20): CELL, density(), dot_at(), dot_strength_stays_in_range_and_moves_smoothly(), DotField, Frame, FRAME, FREQUENCY (+12 more)

### Community 24 - "PLAN.md"
Cohesion: 0.07
Nodes (33): PLAN.md, README.md, PLAN.md, prototype measurements, mc-frontend application icon, GPUI, mc-frontend, mc-frontend PLAN.md (+25 more)

### Community 25 - "theme.rs"
Cohesion: 0.08
Nodes (29): BACKGROUND, BASE, BORDER, BORDER_STRONG, CODE_FONT_DATA, CODE_FONT_FAMILY, float_shadow(), FONT_DATA (+21 more)

### Community 26 - "src/session.rs"
Cohesion: 0.12
Nodes (21): DEFAULT_WAIT, MAX_LIVE_JOBS, MAX_WAIT, line_text(), clamp_defaults_and_caps(), clamp_wait(), ExitInfo, finish_from() (+13 more)

### Community 27 - "Tool"
Cohesion: 0.09
Nodes (11): classify(), Write, LedgerInfo, Tool, ToolCtx, ToolResult, WritePaths, Global (+3 more)

### Community 28 - "GeneratedReason"
Cohesion: 0.08
Nodes (12): GENERATED_HEADER_MAX_BYTES, GeneratedConfig, GeneratedDetector, GeneratedReason, ContentMarker, Glob, Lockfile, LOCKFILE_NAMES (+4 more)

### Community 29 - "preview.rs"
Cohesion: 0.14
Nodes (31): outlines_of_real_rust_files_are_smaller_than_a_full_numbered_read(), Eol, Crlf, Lf, Mixed, ADDED_RUN_EDGE, ADDED_RUN_LIMIT, coalesce() (+23 more)

### Community 30 - "redact.rs"
Cohesion: 0.12
Nodes (31): does_not_redact_normal_code(), does_not_redact_short_or_placeholder_values(), find_aws(), find_github(), find_high_entropy(), find_jwt(), find_pem(), find_sk() (+23 more)

### Community 31 - "rig"
Cohesion: 0.13
Nodes (22): budget_is_per_session_not_per_run(), dollar_cap_uses_the_model_price_and_warns_once_at_80_percent(), endless(), token_cap_counts_input_and_output(), turn_cap_stops_after_executing_the_pending_calls(), echo_read(), rig(), count() (+14 more)

### Community 32 - "Loc"
Cohesion: 0.08
Nodes (24): Loc, After, AfterBlock, Before, Block, Eof, Range, Op (+16 more)

### Community 33 - "bench_edit.py"
Cohesion: 0.14
Nodes (22): any_mutate(), apply_hashline(), apply_linerange(), apply_ops(), apply_patch_v4a(), apply_replace(), check_tag(), edit_tool() (+14 more)

### Community 34 - "FinishReason"
Cohesion: 0.09
Nodes (22): Budget, BudgetKind, Tokens, Turns, Usd, BudgetState, caps_trip_at_the_limit(), reasoning_is_not_double_counted() (+14 more)

### Community 35 - "src/parser.rs"
Cohesion: 0.12
Nodes (20): ParseError, ParseErrorKind, DiffRows, ReadRow, Unexpected, Patch, Spanned, Warning (+12 more)

### Community 36 - "registry.rs"
Cohesion: 0.12
Nodes (12): canonical(), DefinitionOptions, definitions_are_sorted_and_byte_stable(), duplicate_and_empty_names_are_rejected(), Fake, fingerprint_changes_when_a_definition_changes(), registry(), RegistryError (+4 more)

### Community 37 - "Chats"
Cohesion: 0.11
Nodes (18): Author, Activity, Assistant, User, Chat, Chats, first_message_starts_a_chat_and_the_next_one_joins_it(), long_titles_are_cut_without_breaking_umlauts() (+10 more)

### Community 38 - "line.rs"
Cohesion: 0.12
Nodes (30): TagRef, Hex, Missing, New, Placeholder, Class, Bare, Begin (+22 more)

### Community 39 - "bench.py"
Cohesion: 0.11
Nodes (21): apply(), fmt_hl1_json(), fmt_hl3_freeform(), fmt_hl3_json(), fmt_lazy(), fmt_multiedit(), fmt_str_replace(), fmt_write() (+13 more)

### Community 40 - "transcript.rs"
Cohesion: 0.14
Nodes (21): anthropic_lowering_puts_all_results_in_one_user_message(), AssistantBlock, Call, Text, Thinking, CallRecord, Entry, Assistant (+13 more)

### Community 41 - "WorkspaceFs"
Cohesion: 0.17
Nodes (28): WorkspaceFs, binary_notice(), candidates(), file_not_found(), resolved_notice(), load_lossy(), load_text(), Loaded (+20 more)

### Community 42 - "SearchError"
Cohesion: 0.12
Nodes (20): build_matcher(), build_searcher(), execute_search(), read_normalized_utf8(), run_files_mode(), DisplayedLine, FileHits, search_with_tags() (+12 more)

### Community 43 - "mc-edit/src/lib.rs"
Cohesion: 0.08
Nodes (23): DEFAULT_MAX_EXPANDED_LINES, FailKind, Ambiguous, Core, Exists, Io, NoBlock, NoMatch (+15 more)

### Community 44 - "steering.rs"
Cohesion: 0.14
Nodes (21): Fut, fut(), result_texts(), run_with(), tool(), a_panicking_tool_does_not_take_the_loop_down(), tool_progress_reaches_the_ui_but_not_the_model(), tool_supplied_ledger_info_is_used() (+13 more)

### Community 45 - "Session"
Cohesion: 0.16
Nodes (10): JobId, Config, Event, Exited, Notify, lock(), Outcome, Finished (+2 more)

### Community 46 - "Script"
Cohesion: 0.10
Nodes (7): Script, ScriptedProvider, Step, Delay, Event, Fail, Hang

### Community 47 - "shell.rs"
Cohesion: 0.12
Nodes (19): encode_powershell(), encoded_command_roundtrip_contains_prelude_and_body(), find_on_path(), invocation(), invocation_uses_dash_c_for_sh(), invocation_uses_encoded_command_on_windows(), powershell_script(), resolve_finds_a_shell() (+11 more)

### Community 48 - "mc-llm/src/lib.rs"
Cohesion: 0.09
Nodes (24): anthropic_count_tokens_endpoint(), anthropic_count_tokens_fixture_uses_count_endpoint_payload(), anthropic_fixture_decodes_text_tool_usage_stop(), anthropic_request_golden(), anthropic_thinking_fixture_preserves_signature_for_replay(), anthropic_truncated_tool_never_emits_tool_call_end(), AnthropicDecodeState, CacheBreakpoint (+16 more)

### Community 49 - "Parser"
Cohesion: 0.24
Nodes (3): Span, normalised(), Parser

### Community 50 - "RecordOutcome"
Cohesion: 0.17
Nodes (19): byte_budget_drops_old_text_before_the_tip(), chain_remaps_only_unchanged_lines(), crlf_and_bom_refresh_metadata_without_a_new_version(), invalid_utf8_is_binary(), lru_drops_the_cold_path(), noop_guard_rejects_the_third_identical_payload(), oversized_files_skip_text_or_the_tag(), path() (+11 more)

### Community 51 - "Event"
Cohesion: 0.17
Nodes (24): decode_anthropic(), decode_compatible(), decode_responses(), Event, Stop, TextDelta, ThinkingBlock, ThinkingDelta (+16 more)

### Community 52 - "LineRange"
Cohesion: 0.22
Nodes (24): emit_collapsed(), emit_line(), render_window(), adjacent_ranges_merge_and_whole_file_has_no_gap(), clamp_range(), column_cap_counts_omitted_bytes_and_keeps_char_boundaries(), crlf_marker_and_line_twelve_unpadded(), empty_file_is_a_header_only() (+16 more)

### Community 53 - "steps"
Cohesion: 0.08
Nodes (25): name, runs-on, steps, env, CARGO_TERM_COLOR, jobs, deny, test (+17 more)

### Community 54 - "fs_tests.rs"
Cohesion: 0.14
Nodes (18): atomic_write_leaves_no_temp_files_and_preserves_permissions(), atomic_write_respects_create_parents_false_and_readonly(), detects_generated_files_by_markers_lockfiles_and_globs(), encodings_bom_binary_and_size_limit(), external_change_detection_handles_unchanged_same_size_modified_and_deleted(), is_windows_symlink_privilege_err(), path_policy_normalises_relative_and_inside_absolute(), protected_paths_refuse_writes_with_reason_and_allow_reads() (+10 more)

### Community 55 - "tests/session.rs"
Cohesion: 0.26
Nodes (20): command_runs_in_the_given_cwd(), dropping_the_session_kills_a_sleeper(), echo_and_exit_zero(), environment_is_scrubbed(), exit_codes_propagate(), expect_running(), finished(), kill_reaps_a_child_tree() (+12 more)

### Community 56 - "AnthropicProvider"
Cohesion: 0.14
Nodes (7): AnthropicProvider, Caps, CountTokensFuture, ModelId, OpenAiCompatibleProvider, OpenAiResponsesProvider, Provider

### Community 57 - "scheduler.rs"
Cohesion: 0.14
Nodes (17): conflicts(), dependencies(), DoneOnDrop, exclusive_orders_against_everything(), Job, Outcome, Done, Interrupted (+9 more)

### Community 58 - "plan.rs"
Cohesion: 0.11
Nodes (19): Recovery, Coalesced, EchoKept, EchoTrimmed, Fuzzy, Parse, ParseRegression, Remapped (+11 more)

### Community 59 - "Activity"
Cohesion: 0.12
Nodes (16): Activity, Editing, Searching, Subagent, Thinking, cells(), CENTERS, delays_match_the_original_files() (+8 more)

### Community 60 - "AgentEvent"
Cohesion: 0.09
Nodes (18): AgentEvent, BudgetWarning, Error, Finished, Guard, TextDelta, ThinkingDelta, ToolArgsDelta (+10 more)

### Community 61 - "PathKey"
Cohesion: 0.17
Nodes (10): Anchor, PathKey, Tag, tag_roundtrip(), WrittenFile, TagProvider, Xxh3TagProvider, record() (+2 more)

### Community 62 - "src/replace.rs"
Cohesion: 0.20
Nodes (21): apply_windows(), cascade(), Delta, Add, None, Remove, exact(), from_text() (+13 more)

### Community 63 - "model.rs"
Cohesion: 0.16
Nodes (12): cost(), lifetime_cost(), lifetime_cost_matches_plan_table(), LifetimeCost, ModelPrice, ModelRegistry, ModelSpec, parse_registry_toml() (+4 more)

### Community 64 - "Value"
Cohesion: 0.19
Nodes (17): collect(), main(), anthropic_count_tokens_request(), anthropic_request(), block_text(), cache_control(), compatible_request(), ContentBlock (+9 more)

### Community 65 - "agent.rs"
Cohesion: 0.11
Nodes (16): AgentConfig, argument_parsing(), classify_stop(), Draft, INTERRUPTED, INTERRUPTED_NOT_RUN, parse_args(), Retries (+8 more)

### Community 66 - "atomic.rs"
Cohesion: 0.15
Nodes (15): atomic_write(), AtomicWriteOptions, collect_written_meta(), in_place_write_with_backup(), is_sharing_violation(), sync_parent_dir(), WriteResult, WriteStrategy (+7 more)

### Community 67 - "PatchEvent"
Cohesion: 0.11
Nodes (16): PatchEvent, BodyRow, Error, OpEnd, OpStart, Recovered, SectionEnd, SectionStart (+8 more)

### Community 68 - "write.rs"
Cohesion: 0.20
Nodes (19): created(), overwritten(), protected(), unread(), write_failed(), compact_fs(), Existing, Directory (+11 more)

### Community 69 - "Output"
Cohesion: 0.17
Nodes (10): Assembler, MAX_PARTIAL, Output, OutputLine, splits_across_chunks_and_keeps_crlf(), stderr_is_labelled(), Stream, Stderr (+2 more)

### Community 70 - "mc-search/src/engine.rs"
Cohesion: 0.13
Nodes (12): build_rendered_rows(), ceil_char_boundary(), DEFAULT_FILES_PER_PAGE, DEFAULT_MATCHES_PER_FILE, DEFAULT_MATCHES_PER_PAGE, FileMatchSink, floor_char_boundary(), KeptMatch (+4 more)

### Community 71 - "syntax_tests.rs"
Cohesion: 0.20
Nodes (13): assert_outline_partition(), bash_works(), c_and_cpp_work(), crlf_and_empty_inputs_behave_cleanly(), go_works(), javascript_works(), json_works(), markdown_works() (+5 more)

### Community 72 - "mc-agent/src/lib.rs"
Cohesion: 0.15
Nodes (14): MAX_CALLS_PER_MESSAGE, build_system_prompt(), project_instructions_are_capped_on_a_char_boundary(), prompt_is_deterministic_and_variant_sensitive(), PromptParts, PromptVariant, Compact, Full (+6 more)

### Community 73 - "mc-fs/src/lib.rs"
Cohesion: 0.19
Nodes (14): BINARY_SNIFF_LEN, convert_utf16_to_utf8(), decode_editable_bytes(), DEFAULT_MAX_FILE_BYTES, detect_bomless_utf16(), detect_eol(), Eol, Crlf (+6 more)

### Community 74 - "search_tests.rs"
Cohesion: 0.20
Nodes (14): default_tag(), search(), basic_folding_and_edit_ready_output(), binary_files_skipped_and_zero_match_counts(), context_mode_markers_and_seen_lines(), custom_tag_provider_closure_supplies_tags(), file_cap_20_per_page_and_pagination(), files_mode_listing_matching_and_pagination() (+6 more)

### Community 75 - "pipeline.rs"
Cohesion: 0.15
Nodes (20): collapse_duplicates(), collapses_only_adjacent_duplicates(), count_lines(), cr_keeps_final_state_and_drops_spinners(), HEAD_LINES, head_tail(), head_tail_inserts_handle(), head_tail_leaves_short_output_alone() (+12 more)

### Community 76 - "src/outline_syntax.rs"
Cohesion: 0.22
Nodes (14): byte_prefix(), format_read_row(), OutlineRendered, OutlineRequest, OutlineSource, file_text(), merge_lines(), merge_symbol_ranges() (+6 more)

### Community 78 - "mc-shape/src/lib.rs"
Cohesion: 0.19
Nodes (15): format_elapsed(), format_header(), generic_unknown_command_passes_through(), header_formats(), record(), report_totals_match_steps(), RunStatus, Exited (+7 more)

### Community 79 - ".execute_calls"
Cohesion: 0.18
Nodes (11): AgentError, PriceRequired, Counter, record_call(), ResultOrigin, Guard, Interrupted, Rejected (+3 more)

### Community 80 - "AgentHandle"
Cohesion: 0.21
Nodes (3): AgentHandle, Control, Inner

### Community 81 - "ErrorKind"
Cohesion: 0.11
Nodes (15): ErrorKind, FileNotFound, Loop, MissingTag, NoChange, OtherFileTag, OutOfRange, Overlap (+7 more)

### Community 82 - "path_spec.rs"
Cohesion: 0.25
Nodes (10): build_glob_set(), CandidateFile, dedup_paths(), expand_glob_pattern(), glob_dir_prefix(), has_glob_meta(), PathPlan, resolve_against_root() (+2 more)

### Community 83 - "sidebar_size.rs"
Cohesion: 0.18
Nodes (10): a_small_window_limits_the_width_without_forgetting_it(), DEFAULT_WIDTH, dragging_far_left_hides_and_dragging_back_shows(), dragging_resizes_within_limits(), fit(), HIDE_BELOW, MAX_WIDTH, MIN_PAGE_WIDTH (+2 more)

### Community 84 - "Searcher"
Cohesion: 0.21
Nodes (3): AnyMatchSink, FileMatchSink<'a>, strip_eol()

### Community 85 - "normalize.rs"
Cohesion: 0.18
Nodes (11): bom_is_stripped_and_restored(), character_bom_on_str(), empty_and_single_newline(), invalid_utf8(), join_lines(), lf_and_crlf_roundtrip(), mixed_endings_restore_as_lf(), norm() (+3 more)

### Community 86 - "dirlist.rs"
Cohesion: 0.23
Nodes (14): child_index(), collect(), finish(), format_size(), insert(), list_directory(), ListMode, All (+6 more)

### Community 87 - "console.rs"
Cohesion: 0.19
Nodes (11): Command, Empty, Help, History, Prompt, Quit, Unknown, keeps_history_and_stops_at_quit() (+3 more)

### Community 88 - "MemoryLedger"
Cohesion: 0.17
Nodes (4): FileLedger, LedgerSink, MemoryLedger, NullLedger

### Community 89 - "Error"
Cohesion: 0.13
Nodes (10): Error, BadCwd, BadNotify, EmptyCommand, Io, KillTimeout, Pty, ShellNotFound (+2 more)

### Community 90 - "LlmError"
Cohesion: 0.23
Nodes (9): checked(), decode_anthropic_count_tokens(), LlmError, Http, IncompleteSse, Status, retry_delay(), retry_policy_covers_transient_statuses_and_honors_retry_after() (+1 more)

### Community 91 - "mc-patch/src/messages.rs"
Cohesion: 0.17
Nodes (15): auto_prefixed(), AUTO_PREFIXED_TEMPLATE, elided(), ELIDED_TEMPLATE, empty_put(), EMPTY_PUT_TEMPLATE, FENCE_STRIPPED, fill() (+7 more)

### Community 92 - "scheduling.rs"
Cohesion: 0.28
Nodes (13): Kind, Global, Plain, Read, Write, a_tool_that_declares_nothing_is_exclusive(), exclusive_calls_run_alone_in_message_order(), Log (+5 more)

### Community 93 - "guards.rs"
Cohesion: 0.34
Nodes (13): a_different_argument_or_a_success_resets_the_streak(), calls_beyond_24_per_message_are_skipped(), count(), failing_edit(), guard_rows(), identical_calls_in_one_message_run_once(), more_than_three_duplicates_aggregate(), runaway_call() (+5 more)

### Community 94 - "env.rs"
Cohesion: 0.23
Nodes (8): ALLOWLIST, child_env(), env_key(), env_map(), parent(), scrub_drops_secrets_and_forces_hygiene(), tty_term_is_a_terminal_name(), windows_allowlist_is_case_insensitive()

### Community 95 - "Milestone M3"
Cohesion: 0.17
Nodes (15): ACP Agent, Discovery Index, Headless JSONL, L17 Discoverable, Not Loaded, Milestone M3, Milestone M5, MCP Client, Plan Mode (+7 more)

### Community 96 - "status.rs"
Cohesion: 0.25
Nodes (10): DASH, duration(), gauge(), meter(), numbers_are_short(), panel(), short_path(), Status (+2 more)

### Community 97 - "tree.rs"
Cohesion: 0.33
Nodes (12): plural(), RenderedFile, F, file_basename(), fold_dir(), format_files_tree(), format_search_tree(), insert_path() (+4 more)

### Community 99 - ".chat_page"
Cohesion: 0.22
Nodes (3): App, message_row(), App

### Community 100 - "SeenSet"
Cohesion: 0.24
Nodes (3): ignores_zero_and_swaps_inverted_ends(), merges_overlaps_and_adjacent_runs(), SeenSet

### Community 101 - "symbols.rs"
Cohesion: 0.23
Nodes (8): bash_json_toml_yaml_and_markdown_symbols(), c_and_cpp_symbols(), go_receiver_qualifies_the_method(), one(), python_symbols_include_decorators(), range(), rust_qualified_method_and_negative_lookup(), typescript_javascript_and_tsx_symbols()

### Community 102 - "logo.py"
Cohesion: 0.35
Nodes (7): dots(), frame_geometry(), layout(), main(), pad(), png(), svg()

### Community 103 - "tests/outline_syntax.rs"
Cohesion: 0.32
Nodes (8): covers(), json_string(), large_code_file_reads_as_an_outline_and_sym_returns_the_block(), large_rust(), outline_selector_and_unsupported_or_unparseable_files(), put(), read_path(), workspace()

### Community 104 - "FileEncoding"
Cohesion: 0.18
Nodes (8): FileEncoding, Utf16Be, Utf16Le, Utf32Be, Utf32Le, Utf8, Utf8Bom, format_candidates()

### Community 105 - "fixtures.rs"
Cohesion: 0.18
Nodes (10): ANSI_PROGRESS, CARGO_BUILD_NOISE, CARGO_TEST_FAIL, JEST_FAIL, NEXTEST_FAIL, NORMAL_CODE, NPM_INSTALL, PYTEST_FAIL (+2 more)

### Community 106 - "tnt.py"
Cohesion: 0.27
Nodes (4): chat(), list_models(), _load(), _req()

### Community 107 - "pathbuf"
Cohesion: 0.20
Nodes (8): Result, TokenError, InvalidRegistry, Io, Json, TomlParse, UnknownModel, UnsupportedTokenizer

### Community 108 - "mc-core"
Cohesion: 0.44
Nodes (10): mc-agent, mc-core, mc-edit, mc-fs, mc-llm, mc-search, mc-store, mc-syntax (+2 more)

### Community 109 - "bench_tok.py"
Cohesion: 0.36
Nodes (5): formats(), h2(), lines(), main(), one()

### Community 110 - "mc-patch/tests/spec.rs"
Cohesion: 0.28
Nodes (4): lark_grammar_matches_appendix_a(), PLAN, plan(), templates_match_appendix_c()

### Community 112 - "St"
Cohesion: 0.25
Nodes (8): St, Body, Done, Ended, Section, Skip, SkipSection, Top

### Community 113 - "Step"
Cohesion: 0.25
Nodes (7): Step, Collapse, Compress, HeadTail, NormalizeCr, Redact, StripAnsi

### Community 114 - "Milestone M6"
Cohesion: 0.25
Nodes (8): Approval Classifier, Cache-Aware Masking, Model-Callable Checkpoint/Rewind, Goal Mode, L16 Mask, Don't Summarise, L19 Deterministic Safety First, Models Last, L20 The Runtime Ends Loops, Not the Model, Milestone M6

### Community 115 - "Milestone M2"
Cohesion: 0.25
Nodes (8): Checkpoints with Shell Side Effects, Hooks v1, Interception Layer, L18 Interception Before Invention, Milestone M2, Protected Paths and Rules, run v2 Exec Sessions, Secrets Redaction

### Community 116 - "Message"
Cohesion: 0.29
Nodes (7): Message, Assistant, System, ToolResult, ToolResults, User, ToolResultBlock

### Community 117 - "Milestone M0"
Cohesion: 0.33
Nodes (6): L14 The Bill Is Startup Tax × Turns, L21 Storage Is a Cost Too, Milestone M0, Rust Stack, Startup Tax Metric, Storage and Footprint

### Community 118 - "mc-agent crate"
Cohesion: 0.33
Nodes (6): mc-agent crate, mc-app crate, mc-llm crate, Provider trait, Runaway Guard, task tool

### Community 119 - "BareKind"
Cohesion: 0.50
Nodes (5): bare_kind(), BareKind, Elision, ReadRow, Text

### Community 121 - "TokenizerKind"
Cohesion: 0.50
Nodes (3): TokenizerKind, Claude, Tiktoken

### Community 122 - "Milestone M1"
Cohesion: 0.40
Nodes (5): AGENTS.md Instruction Files, ask Tool, Batched Read Targets, Environment Hygiene, Milestone M1

### Community 123 - "Milestone M8"
Cohesion: 0.40
Nodes (5): browser Tool, DAP debug Tool, Milestone M8, Plugin Install, Windows Sandbox Tier 2 Evaluation

### Community 124 - "Milestone M7"
Cohesion: 0.50
Nodes (4): Custom and Parallel Subagents, Milestone M7, Orientation Map and Semantic Search, /review Subagent

### Community 125 - "WaitMode"
Cohesion: 0.67
Nodes (3): WaitMode, UntilExit, Yield

### Community 126 - "mc-frontend RESEARCH.md"
Cohesion: 0.67
Nodes (3): mc-frontend RESEARCH.md, syntect, tree-sitter

## Knowledge Gaps
- **464 isolated node(s):** `Failed`, `NoChange`, `Ok`, `ImportRun`, `QuietElide` (+459 more)
  These have ≤1 connection - possible missing edges or undocumented components. (Counts symbols only; 901 node(s) total have ≤1 connection when file, concept and rationale nodes are included.)
- **20 thin communities (<3 nodes) omitted from report** — run `graphify query` to explore isolated nodes.

## Suggested Questions
_Questions this graph is uniquely positioned to answer:_

- **Why does `duration()` connect `status.rs` to `atomic.rs`, `Output`, `Logo Generation`, `Benchmark Analysis`, `steering.rs`, `Script`, `Virtual Paths Tier`, `dot_matrix.rs`, `fs_tests.rs`, `tests/session.rs`, `src/session.rs`, `scheduling.rs`, `guards.rs`?**
  _High betweenness centrality (0.114) - this node is a cross-community bridge._
- **Are the 12 inferred relationships involving `PathKey` (e.g. with `run()` and `.current_tag()`) actually correct?**
  _`PathKey` has 12 INFERRED edges - model-reasoned connections that need verification._
- **What connects `Failed`, `NoChange`, `Ok` to the rest of the system?**
  _464 weakly-connected nodes found - possible documentation gaps or missing edges._
- **Should `Code Prototype Workspace` be split into smaller, more focused modules?**
  _Cohesion score 0.05263157894736842 - nodes in this community are weakly interconnected._
- **Why does `PathKey` connect `PathKey` to `Code Prototype Workspace`, `Logo Generation`, `Core Tool Descriptions`, `Knowledge and Storage`, `Execution and Safety`, `File System Module`, `mc-edit/src/resolve.rs`, `FsError`, `Tool`, `GeneratedReason`, `WorkspaceFs`, `SearchError`, `mc-edit/src/lib.rs`, `RecordOutcome`, `scheduler.rs`, `atomic.rs`, `write.rs`, `mc-search/src/engine.rs`, `mc-fs/src/lib.rs`, `path_spec.rs`, `tree.rs`, `FileEncoding`?**
  _High betweenness centrality (0.099) - this node is a cross-community bridge._
- **Are the 5 inferred relationships involving `Tag` (e.g. with `parse_header()` and `custom_tag_provider_closure_supplies_tags()`) actually correct?**
  _`Tag` has 5 INFERRED edges - model-reasoned connections that need verification._
- **Should `Hashline Edit Engine` be split into smaller, more focused modules?**
  _Cohesion score 0.07858861267040898 - nodes in this community are weakly interconnected._