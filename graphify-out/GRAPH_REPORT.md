# Graph Report - Coding Agent  (2026-11-28)

## Corpus Check
- cluster-only mode — file stats not available

## Summary
- 4131 nodes · 10606 edges · 170 communities (145 shown, 25 thin omitted)
- Extraction: 93% EXTRACTED · 7% INFERRED · 0% AMBIGUOUS · INFERRED: 735 edges (avg confidence: 0.77)
- Token cost: 0 input · 0 output

## Graph Freshness
- Built from commit: `b18df0ff`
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
- build.rs
- parse_patch.rs
- mc-tokens crate
- Chat
- JetBrains Mono SIL OFL License
- DM Sans SIL OFL License
- Event
- mc-exec
- mc-frontend
- mc-patch-fuzz
- mc-shape
- L15 Compress Only What the Model Will Never Need Verbatim
- mc-core
- lsp
- run
- write
- AnchorLoc
- MappedKind
- Milestone M7
- WaitMode
- mc-frontend RESEARCH.md
- build.rs
- parse_patch.rs
- mc-tokens crate
- Chat
- JetBrains Mono SIL OFL License
- DM Sans SIL OFL License
- mc-patch-fuzz
- mc-core
- lsp
- write
- mc-frontend
- mc-patch-fuzz
- mc-task-mailbox
- L15 Compress Only What the Model Will Never Need Verbatim
- mc-core
- lsp
- run
- write

## God Nodes (most connected - your core abstractions)
1. `PathKey` - 144 edges
2. `Tag` - 88 edges
3. `Store` - 72 edges
4. `WorkspaceFs` - 61 edges
5. `Lang` - 61 edges
6. `FsError` - 60 edges
7. `Value` - 59 edges
8. `Agent` - 55 edges
9. `LineNo` - 52 edges
10. `rig()` - 50 edges

## Surprising Connections (you probably didn't know these)
- `App` --references--> `Settings`  [INFERRED]
  crates/mc-frontend/src/main.rs → crates/mc-frontend/src/settings.rs
- `compiler_paths_are_workspace_relative()` --calls--> `normalize_workspace_paths()`  [INFERRED]
  crates/mc-tools/src/run.rs → crates/mc-tools/src/diagnostics.rs
- `strip_verbatim_handles_drive_and_unc()` --calls--> `strip_verbatim_prefix()`  [INFERRED]
  crates/mc-fs/tests/fs_tests.rs → crates/mc-fs/src/path.rs
- `mc-frontend application icon` --references--> `mc-frontend`  [INFERRED]
  crates/mc-frontend/assets/icon.png → crates/mc-frontend/PLAN.md
- `FnTool` --references--> `Value`  [INFERRED]
  crates/mc-agent/tests/common/mod.rs → crates/mc-patch/src/json.rs

## Import Cycles
- 1-file cycle: `crates/mc-frontend/src/settings.rs -> crates/mc-frontend/src/settings.rs`
- 1-file cycle: `crates/mc-frontend/src/theme.rs -> crates/mc-frontend/src/theme.rs`
- 1-file cycle: `crates/mc-frontend/src/attachments.rs -> crates/mc-frontend/src/attachments.rs`
- 1-file cycle: `crates/mc-frontend/src/sidebar_size.rs -> crates/mc-frontend/src/sidebar_size.rs`
- 1-file cycle: `crates/mc-runtime/src/provider.rs -> crates/mc-runtime/src/provider.rs`
- 1-file cycle: `crates/mc-store/src/store.rs -> crates/mc-store/src/store.rs`
- 1-file cycle: `crates/mc-frontend/src/approval.rs -> crates/mc-frontend/src/approval.rs`
- 1-file cycle: `crates/mc-frontend/src/chat.rs -> crates/mc-frontend/src/chat.rs`
- 1-file cycle: `crates/mc-frontend/src/run.rs -> crates/mc-frontend/src/run.rs`
- 1-file cycle: `crates/mc-frontend/src/activity.rs -> crates/mc-frontend/src/activity.rs`
- 1-file cycle: `crates/mc-frontend/src/changes.rs -> crates/mc-frontend/src/changes.rs`
- 1-file cycle: `crates/mc-frontend/src/dot_matrix.rs -> crates/mc-frontend/src/dot_matrix.rs`
- 2-file cycle: `crates/mc-checklist/src/lib.rs -> crates/mc-checklist/src/list.rs -> crates/mc-checklist/src/lib.rs`
- 2-file cycle: `crates/mc-checklist/src/item.rs -> crates/mc-checklist/src/lib.rs -> crates/mc-checklist/src/item.rs`
- 2-file cycle: `crates/mc-agent/src/lib.rs -> crates/mc-agent/src/registry.rs -> crates/mc-agent/src/lib.rs`
- 2-file cycle: `crates/mc-agent/src/lib.rs -> crates/mc-agent/src/prompt.rs -> crates/mc-agent/src/lib.rs`
- 2-file cycle: `crates/mc-runtime/src/lib.rs -> crates/mc-runtime/src/tools.rs -> crates/mc-runtime/src/lib.rs`
- 2-file cycle: `crates/mc-frontend/src/main.rs -> crates/mc-frontend/src/sidebar.rs -> crates/mc-frontend/src/main.rs`
- 2-file cycle: `crates/mc-tokens/src/lib.rs -> crates/mc-tokens/src/model.rs -> crates/mc-tokens/src/lib.rs`
- 2-file cycle: `crates/mc-tokens/src/lib.rs -> crates/mc-tokens/src/tokenizer.rs -> crates/mc-tokens/src/lib.rs`

## Hyperedges (group relationships)
- **Core tool suite** — plan_tool_read, plan_tool_search, plan_tool_edit, plan_tool_write, plan_tool_run, plan_tool_lsp [EXTRACTED 1.00]
- **Discovery Index Covers Deferred Resources** — plan_discovery_index, plan_mcp_client, plan_skills_commands, plan_project_kb, plan_session_kb [EXTRACTED 1.00]
- **One Core, Three Front-Ends** — plan_mc_core, plan_gpui_app, plan_headless_jsonl, plan_acp_agent [EXTRACTED 1.00]
- **Core Tools** — plan_read_tool, plan_search_tool, plan_edit_tool, plan_write_tool, plan_run_tool [EXTRACTED 1.00]
- **Core tool set** — plan_read_tool, plan_search_tool, plan_edit_tool, plan_write_tool, plan_run_tool, plan_lsp_tool [EXTRACTED 1.00]
- **Edit Engine Crates** — plan_mc_patch, plan_mc_edit, plan_mc_store [EXTRACTED 1.00]
- **Safety Defense Layers** — plan_protected_paths, plan_hooks_v1, plan_secrets_redaction, plan_checkpoints_shell, plan_approval_classifier [EXTRACTED 1.00]

## Communities (170 total, 25 thin omitted)

### Community 0 - "Code Prototype Workspace"
Cohesion: 0.04
Nodes (58): API_KEY, App, BASE_URL, caption(), card(), Category, .ALL, Appearance (+50 more)

### Community 1 - "Hashline Edit Engine"
Cohesion: 0.05
Nodes (56): ChecklistItem, item_renders_id_glyph_and_title(), ItemId, Status, .ALL, Blocked, Done, InProgress (+48 more)

### Community 2 - "Benchmark Format Tools"
Cohesion: 0.06
Nodes (45): Agent, AgentConfig, AgentError, PriceRequired, argument_parsing(), assemble(), Block, Call (+37 more)

### Community 3 - "Runtime Design Principles"
Cohesion: 0.07
Nodes (61): NullLedger, budget_is_per_session_not_per_run(), dollar_cap_uses_the_model_price_and_warns_once_at_80_percent(), endless(), token_cap_counts_input_and_output(), turn_cap_stops_after_executing_the_pending_calls(), echo_read(), Fut (+53 more)

### Community 4 - "Tokenizer Calibration Tools"
Cohesion: 0.07
Nodes (70): assert_err(), assert_ok(), numbered(), a_no_op_section_in_a_multi_section_call_rejects_the_batch(), block_op_on_a_line_that_opens_no_block_is_refused(), block_ops_resolve_through_tree_sitter(), coordinates_refer_to_the_tagged_snapshot_across_merged_sections(), crlf_and_bom_are_preserved_and_the_header_says_crlf() (+62 more)

### Community 5 - "MC Agent Components"
Cohesion: 0.06
Nodes (19): PAPERCLIP, paperclip(), HEADLINE, JUMP_AFTER, COLUMN_WIDTH, FLOAT_GAP, CHAT_PLACEHOLDER, MIN_WINDOW (+11 more)

### Community 6 - "Logo Generation"
Cohesion: 0.09
Nodes (57): search(), basic_folding_and_edit_ready_output(), binary_files_skipped_and_zero_match_counts(), context_mode_markers_and_seen_lines(), file_cap_20_per_page_and_pagination(), files_mode_listing_matching_and_pagination(), long_lines_windowed_at_300_bytes(), match_cap_50_per_page_and_pagination() (+49 more)

### Community 7 - "Benchmark Analysis"
Cohesion: 0.10
Nodes (17): PathKey, VersionId, build_snapshot(), join_lf(), lines_match(), PathHistory, Provenance, retained_bytes() (+9 more)

### Community 8 - "AI Provider Integration"
Cohesion: 0.06
Nodes (31): first_error(), introduced_error(), CacheEntry, DEFAULT_CACHE_CAPACITY, DEFAULT_MAX_CACHE_BYTES, SyntaxCache, Lang, Bash (+23 more)

### Community 9 - "Core Tool Descriptions"
Cohesion: 0.15
Nodes (16): Container, File, Func, Impl, Namespace, Trait, Type, contains_kind() (+8 more)

### Community 10 - "Knowledge and Storage"
Cohesion: 0.06
Nodes (13): LedgerInfo, ToolCtx, ToolResult, WritePaths, Global, None, Paths, FnTool (+5 more)

### Community 11 - "Execution and Safety"
Cohesion: 0.07
Nodes (35): ParseError, ParseErrorKind, DiffRows, ReadRow, Unexpected, Patch, PatchEvent, BodyRow (+27 more)

### Community 12 - "Commands Tier"
Cohesion: 0.06
Nodes (30): DEFAULT_MAX_EXPANDED_LINES, EditCtx<'a>, EditOutcome, FileReport, Ledger, PatchInput, Json, Parsed (+22 more)

### Community 13 - "File System Module"
Cohesion: 0.09
Nodes (22): JobId, clamp_wait(), Config, Event, Exited, Notify, lock(), Msg (+14 more)

### Community 14 - "Text Module"
Cohesion: 0.06
Nodes (37): Approval, Decision, Allowed, Denied, Stopped, requests_start_pending_and_only_accept_one_answer_including_stop(), Author, Activity (+29 more)

### Community 15 - "Virtual Paths Tier"
Cohesion: 0.10
Nodes (38): apply(), carried_seen(), fill_registers(), join_lf(), record_and_render(), resolve_dest(), restore_bytes(), Revealed (+30 more)

### Community 16 - "JsonError"
Cohesion: 0.10
Nodes (31): DEFAULT_WAIT, MAX_CAPTURE_BYTES, MAX_LIVE_JOBS, MAX_WAIT, Assembler, line_text(), MAX_PARTIAL, Output (+23 more)

### Community 17 - "mc-edit/src/resolve.rs"
Cohesion: 0.11
Nodes (46): apply_patch_syntax_rejected(), bare_rows_auto_prefixed(), blank_lines(), block_forms(), canonical_display_round_trips(), colon_less_put_with_rows(), colon_less_range_without_rows_rejected(), content_before_header_rejected() (+38 more)

### Community 18 - "FsError"
Cohesion: 0.09
Nodes (22): assign_kill_on_close(), assign_pty_job(), CloseOnDrop, CTRL_C_GRACE, exit_code(), interrupt_console(), interrupt_group(), Kind (+14 more)

### Community 19 - "mc-tokens/src/ledger.rs"
Cohesion: 0.12
Nodes (17): Chat, ChatId, Chats, deletion_drops_stale_callbacks_and_keeps_surviving_drafts(), Draft, drafts_survive_switches_and_late_files_go_to_their_owner(), first_message_starts_a_chat_and_the_next_one_joins_it(), long_titles_are_cut_without_breaking_umlauts() (+9 more)

### Community 20 - "Agent"
Cohesion: 0.06
Nodes (36): Budget, BudgetKind, Tokens, Turns, Usd, BudgetState, caps_trip_at_the_limit(), reasoning_is_not_double_counted() (+28 more)

### Community 21 - "Selector"
Cohesion: 0.12
Nodes (20): Span, auto_prefixed(), AUTO_PREFIXED_TEMPLATE, elided(), ELIDED_TEMPLATE, empty_put(), EMPTY_PUT_TEMPLATE, FENCE_STRIPPED (+12 more)

### Community 22 - "tokenizer.rs"
Cohesion: 0.09
Nodes (33): call(), cap_skips_the_rest(), Disposition, Duplicate, Run, TooMany, identical_calls_are_deduped_regardless_of_key_order(), loop_hint() (+25 more)

### Community 23 - "dot_matrix.rs"
Cohesion: 0.07
Nodes (25): cargo_build_drops_noise_keeps_errors(), CARGO_NOISE, cargo_test_keeps_failures_and_result(), CargoRustc, CargoTest, compress_test_output(), Compressor, Generic (+17 more)

### Community 24 - "PLAN.md"
Cohesion: 0.13
Nodes (7): ReplyRecord, State, TaskHandle, Thread, Delivery, MessageId, Sent

### Community 25 - "theme.rs"
Cohesion: 0.08
Nodes (25): Diff, AnchorLoc, Block, Gap, Range, compose_matches_stepwise_mapping(), deletion_and_eof_gap(), empty_files_and_out_of_range() (+17 more)

### Community 26 - "src/session.rs"
Cohesion: 0.10
Nodes (36): Cur, aimed_at_authored(), Anch, Gap, Range, AnchErr, NoBlock, OutOfRange (+28 more)

### Community 27 - "Tool"
Cohesion: 0.10
Nodes (39): absolute_reference_keeps_coordinates_and_does_not_mark_seen(), anchor_diagnostics(), anchor_line(), diagnostic_snapshot_does_not_count_as_a_full_read(), FileHit, hit_for(), integrate_uses_workspace_root_without_touching_unprinted_lines(), is_path_char() (+31 more)

### Community 28 - "GeneratedReason"
Cohesion: 0.07
Nodes (24): Esc, Backslash, None, Unicode, JsonError, DuplicateInput, Incomplete, InputNotString (+16 more)

### Community 30 - "redact.rs"
Cohesion: 0.05
Nodes (36): Error, DependencyCycle, HandleRevoked, IdempotencyConflict, InboxFull, InvalidId, InvalidPayload, InvalidTransition (+28 more)

### Community 31 - "rig"
Cohesion: 0.23
Nodes (38): accept_then_resolve_with_evidence_and_state_machine_edges(), api(), api_small(), blocking(), cancel_before_and_after_delivery(), clones_of_a_handle_share_revocation(), closed_exchanges_are_evicted_when_the_retention_cap_is_hit(), concurrent_senders_cannot_exceed_inbox_depth() (+30 more)

### Community 32 - "Loc"
Cohesion: 0.09
Nodes (16): FrozenPrefix, canonical(), DefinitionOptions, definitions_are_sorted_and_byte_stable(), duplicate_and_empty_names_are_rejected(), Fake, fingerprint_changes_when_a_definition_changes(), registry() (+8 more)

### Community 33 - "bench_edit.py"
Cohesion: 0.09
Nodes (35): spec_suffix(), Exact, Count, Line, Range, Tail, first(), longest_selector_wins_the_split() (+27 more)

### Community 34 - "FinishReason"
Cohesion: 0.10
Nodes (20): write(), WriteResult, FsError, Ambiguous, BinaryFile, InvalidGlob, InvalidPath, InvalidRoot (+12 more)

### Community 35 - "src/parser.rs"
Cohesion: 0.11
Nodes (28): atomic_write(), AtomicWriteOptions, collect_written_meta(), in_place_write_with_backup(), is_sharing_violation(), sync_parent_dir(), WriteStrategy, AtomicRename (+20 more)

### Community 36 - "registry.rs"
Cohesion: 0.14
Nodes (27): ToolContext, binary_notice(), accept_rendered(), CODE_EXTS, dispatch(), exact_range(), finish_notice(), is_code_path() (+19 more)

### Community 37 - "Chats"
Cohesion: 0.10
Nodes (20): CELL, density(), dot_at(), dot_strength_stays_in_range_and_moves_smoothly(), DotField, Frame, FRAME, FREQUENCY (+12 more)

### Community 38 - "line.rs"
Cohesion: 0.08
Nodes (21): DIR_DEPTH, DIR_ENTRY_CAP, DIR_PAGE, LineSpan, OUTLINE_MIN_LINES, READ_WINDOW, SeenLines, SeenRecord (+13 more)

### Community 39 - "bench.py"
Cohesion: 0.09
Nodes (16): Script, ScriptedProvider, Step, Delay, Event, Fail, Hang, Event (+8 more)

### Community 40 - "transcript.rs"
Cohesion: 0.10
Nodes (35): TagRef, Hex, Missing, New, Placeholder, bare_kind(), BareKind, Elision (+27 more)

### Community 41 - "WorkspaceFs"
Cohesion: 0.07
Nodes (33): PLAN.md, README.md, PLAN.md, prototype measurements, mc-frontend application icon, GPUI, mc-frontend, mc-frontend PLAN.md (+25 more)

### Community 42 - "SearchError"
Cohesion: 0.06
Nodes (34): AMBIGUOUS_TEMPLATE, COALESCED_TEMPLATE, CREATED_TEMPLATE, ECHO_ABOVE_TEMPLATE, ECHO_BELOW_TEMPLATE, ECHO_KEPT_TEMPLATE, EMPTY_OLD_TEMPLATE, EXISTS_TEMPLATE (+26 more)

### Community 43 - "mc-edit/src/lib.rs"
Cohesion: 0.09
Nodes (11): App, chip(), App, is_scrolled_up(), message_row(), redraw(), App, App (+3 more)

### Community 44 - "steering.rs"
Cohesion: 0.12
Nodes (31): does_not_redact_normal_code(), does_not_redact_short_or_placeholder_values(), find_aws(), find_github(), find_high_entropy(), find_jwt(), find_pem(), find_sk() (+23 more)

### Community 45 - "Session"
Cohesion: 0.14
Nodes (22): any_mutate(), apply_hashline(), apply_linerange(), apply_ops(), apply_patch_v4a(), apply_replace(), check_tag(), edit_tool() (+14 more)

### Community 46 - "Script"
Cohesion: 0.10
Nodes (28): DEFAULT_BUDGET_BYTES, DEFAULT_MAX_PATHS, DEFAULT_MAX_VERSIONS, DEFAULT_RETAIN_TEXT_MAX, DEFAULT_TAG_MAX, NOOP_HARD_LIMIT, ResolveError, Remap (+20 more)

### Community 47 - "shell.rs"
Cohesion: 0.09
Nodes (24): ApiChange, cap(), DeliveryBody, Closed, Reply, Request, Evidence, ident! (+16 more)

### Community 48 - "mc-llm/src/lib.rs"
Cohesion: 0.08
Nodes (22): Loc, After, AfterBlock, Before, Block, Eof, Range, Op (+14 more)

### Community 49 - "Parser"
Cohesion: 0.11
Nodes (21): apply(), fmt_hl1_json(), fmt_hl3_freeform(), fmt_hl3_json(), fmt_lazy(), fmt_multiedit(), fmt_str_replace(), fmt_write() (+13 more)

### Community 50 - "RecordOutcome"
Cohesion: 0.14
Nodes (20): anthropic_lowering_puts_all_results_in_one_user_message(), AssistantBlock, Call, Text, Thinking, CallRecord, Entry, Assistant (+12 more)

### Community 51 - "Event"
Cohesion: 0.11
Nodes (13): Anchor, Tag, tag_roundtrip(), format_candidates(), default_tag(), DisplayedLine, FileHits, search_with_tags() (+5 more)

### Community 52 - "LineRange"
Cohesion: 0.19
Nodes (23): Budget, byte_budget_drops_old_text_before_the_tip(), chain_remaps_only_unchanged_lines(), crlf_and_bom_refresh_metadata_without_a_new_version(), exact_map_and_visibility_follow_a_rename(), invalid_utf8_is_binary(), lru_drops_the_cold_path(), named_registers_roundtrip_and_reject_bad_names() (+15 more)

### Community 53 - "steps"
Cohesion: 0.11
Nodes (19): encode_powershell(), encoded_command_roundtrip_contains_prelude_and_body(), find_on_path(), invocation(), invocation_uses_dash_c_for_sh(), invocation_uses_encoded_command_on_windows(), powershell_script(), resolve_finds_a_shell() (+11 more)

### Community 54 - "fs_tests.rs"
Cohesion: 0.19
Nodes (5): chips_show_the_name_without_folders(), file_name(), App, main(), install()

### Community 55 - "tests/session.rs"
Cohesion: 0.10
Nodes (11): GENERATED_HEADER_MAX_BYTES, GeneratedConfig, GeneratedDetector, GeneratedReason, ContentMarker, Glob, Lockfile, LOCKFILE_NAMES (+3 more)

### Community 56 - "AnthropicProvider"
Cohesion: 0.20
Nodes (26): emit_collapsed(), emit_line(), render_window(), adjacent_ranges_merge_and_whole_file_has_no_gap(), byte_prefix(), clamp_range(), column_cap_counts_omitted_bytes_and_keeps_char_boundaries(), crlf_marker_and_line_twelve_unpadded() (+18 more)

### Community 57 - "scheduler.rs"
Cohesion: 0.09
Nodes (27): ambiguous(), created(), empty_old(), exists(), file_not_found(), fill(), fuzzy(), io() (+19 more)

### Community 58 - "plan.rs"
Cohesion: 0.11
Nodes (7): Clock, Inbox, ManualClock, Shared, SystemClock, TaskEntry, Config

### Community 59 - "Activity"
Cohesion: 0.13
Nodes (7): FileLedger, MemoryLedger, LedgerEvent, Call, Request, Result, LedgerIndex

### Community 60 - "AgentEvent"
Cohesion: 0.08
Nodes (23): ErrorKind, Ambiguous, Exists, FileNotFound, Io, Loop, MissingTag, NoBlock (+15 more)

### Community 61 - "PathKey"
Cohesion: 0.25
Nodes (21): captured_output_is_capped_and_keeps_the_tail(), command_runs_in_the_given_cwd(), dropping_the_session_kills_a_sleeper(), echo_and_exit_zero(), environment_is_scrubbed(), exit_codes_propagate(), expect_running(), finished() (+13 more)

### Community 62 - "src/replace.rs"
Cohesion: 0.11
Nodes (19): anthropic_count_tokens_endpoint(), anthropic_count_tokens_fixture_uses_count_endpoint_payload(), anthropic_request_golden(), CacheBreakpoint, CacheScope, Message, System, compatible_request_golden() (+11 more)

### Community 63 - "model.rs"
Cohesion: 0.08
Nodes (25): name, runs-on, steps, env, CARGO_TERM_COLOR, jobs, deny, test (+17 more)

### Community 64 - "Value"
Cohesion: 0.14
Nodes (17): conflicts(), dependencies(), DoneOnDrop, exclusive_orders_against_everything(), Job, Outcome, Done, Interrupted (+9 more)

### Community 65 - "agent.rs"
Cohesion: 0.18
Nodes (23): apply_windows(), cascade(), Delta, Add, None, Remove, exact(), from_text() (+15 more)

### Community 66 - "atomic.rs"
Cohesion: 0.12
Nodes (16): Activity, Editing, Searching, Subagent, Thinking, cells(), CENTERS, delays_match_the_original_files() (+8 more)

### Community 67 - "PatchEvent"
Cohesion: 0.19
Nodes (16): cancel_after_tool_results_keeps_them(), cancel_right_after_prompt_is_not_lost(), dropping_the_session_cancels_and_closes_the_stream(), Harness, harness(), model_switch_keeps_the_conversation_and_reports_errors(), multi_turn_reads_share_one_conversation(), one_prompt_in_flight_and_cancel_unwinds_cleanly() (+8 more)

### Community 68 - "write.rs"
Cohesion: 0.15
Nodes (18): atomic_write_leaves_no_temp_files_and_preserves_permissions(), atomic_write_respects_create_parents_false_and_readonly(), detects_generated_files_by_markers_lockfiles_and_globs(), encodings_bom_binary_and_size_limit(), external_change_detection_handles_unchanged_same_size_modified_and_deleted(), is_windows_symlink_privilege_err(), path_policy_normalises_relative_and_inside_absolute(), protected_paths_refuse_writes_with_reason_and_allow_reads() (+10 more)

### Community 69 - "Output"
Cohesion: 0.17
Nodes (18): anthropic_count_tokens_request(), anthropic_request(), block_text(), cache_control(), compatible_request(), ContentBlock, Image, Text (+10 more)

### Community 70 - "mc-search/src/engine.rs"
Cohesion: 0.14
Nodes (22): anthropic_fixture_decodes_text_tool_usage_stop(), anthropic_thinking_fixture_preserves_signature_for_replay(), anthropic_truncated_tool_never_emits_tool_call_end(), AnthropicDecodeState, compatible_fixture_decodes_string_args_usage_and_reasoning(), compatible_tool_end_contains_validated_and_recovered_arguments(), decode_anthropic(), decode_compatible() (+14 more)

### Community 71 - "syntax_tests.rs"
Cohesion: 0.14
Nodes (10): claude_estimator_applies_multiplier(), ClaudeContentKind, Code, Json, Prose, ClaudeEstimator, ClaudeMultipliers, empty_text_is_zero() (+2 more)

### Community 72 - "mc-agent/src/lib.rs"
Cohesion: 0.21
Nodes (23): candidates(), file_not_found(), resolved_notice(), ambiguous(), directory_abs(), directory_suffix(), DirSuffix, Ambiguous (+15 more)

### Community 73 - "mc-fs/src/lib.rs"
Cohesion: 0.19
Nodes (6): run_task(), RunGuard, RunId, SessionInfo, Shared, State

### Community 74 - "search_tests.rs"
Cohesion: 0.16
Nodes (19): created(), out_of_range(), overwritten(), protected(), unread(), write_failed(), compact_fs(), Existing (+11 more)

### Community 75 - "pipeline.rs"
Cohesion: 0.15
Nodes (8): AgentHost, HostConfig, chat_endpoint(), chat_endpoint_appends_path_only_to_v1_bases(), default_provider_factory(), opencode_provider(), provider(), ProviderFactory

### Community 76 - "src/outline_syntax.rs"
Cohesion: 0.20
Nodes (13): assert_outline_partition(), bash_works(), c_and_cpp_work(), crlf_and_empty_inputs_behave_cleanly(), go_works(), javascript_works(), json_works(), markdown_works() (+5 more)

### Community 77 - "App"
Cohesion: 0.16
Nodes (17): FinishReason, Budget, Done, Error, Interrupted, NeedsUser, Refused, Truncated (+9 more)

### Community 78 - "mc-shape/src/lib.rs"
Cohesion: 0.15
Nodes (9): bounded_patch(), bounds_valid_hunks_without_changing_full_counts_or_cutting_unicode(), changed_lines(), ChangedFile, highlight_positions_follow_hunk_line_numbers_and_skip_context(), MAX_PATCH_BYTES, MAX_PATCH_LINES, App (+1 more)

### Community 79 - ".execute_calls"
Cohesion: 0.20
Nodes (19): canonicalise_root(), dangling_symlink_escapes(), ensure_regular_file(), has_prefix(), is_within_root(), matches_path_suffix(), MAX_SYMLINK_DEPTH, normalize_suffix_query() (+11 more)

### Community 80 - "AgentHandle"
Cohesion: 0.15
Nodes (20): collapse_duplicates(), collapses_only_adjacent_duplicates(), count_lines(), cr_keeps_final_state_and_drops_spinners(), HEAD_LINES, head_tail(), head_tail_inserts_handle(), head_tail_leaves_short_output_alone() (+12 more)

### Community 81 - "ErrorKind"
Cohesion: 0.17
Nodes (9): formats(), h2(), lines(), main(), one(), chat(), list_models(), _load() (+1 more)

### Community 82 - "path_spec.rs"
Cohesion: 0.19
Nodes (15): format_elapsed(), format_header(), generic_unknown_command_passes_through(), header_formats(), record(), report_totals_match_steps(), RunStatus, Exited (+7 more)

### Community 83 - "sidebar_size.rs"
Cohesion: 0.15
Nodes (14): build_outline(), COLLAPSE_IMPORT_THRESHOLD, compute_elided_ranges(), empty_outline(), Event, ImportRun, QuietElide, ShowLine (+6 more)

### Community 84 - "Searcher"
Cohesion: 0.25
Nodes (19): coalesce(), crlf_header_and_column_cap(), deletion_shows_the_surviving_neighbours_only(), distant_hunks_get_a_gap_row(), empty_file_deletion_is_header_only(), file(), five_added_lines_stay_expanded(), header() (+11 more)

### Community 85 - "normalize.rs"
Cohesion: 0.15
Nodes (12): build_rendered_rows(), ceil_char_boundary(), DEFAULT_FILES_PER_PAGE, DEFAULT_MATCHES_PER_FILE, DEFAULT_MATCHES_PER_PAGE, FileMatchSink, floor_char_boundary(), KeptMatch (+4 more)

### Community 86 - "dirlist.rs"
Cohesion: 0.13
Nodes (10): GuardEvent, index_aggregates(), Ledger, Guard, roundtrip_events(), serde_tag_matches_plan(), TaskEvent, temp_path() (+2 more)

### Community 87 - "console.rs"
Cohesion: 0.25
Nodes (12): OutlineRendered, OutlineRequest, OutlineSource, file_text(), merge_lines(), merge_symbol_ranges(), read_header(), render_outline() (+4 more)

### Community 88 - "MemoryLedger"
Cohesion: 0.12
Nodes (11): lower_result(), collect(), main(), Message, Assistant, System, ToolResult, ToolResults (+3 more)

### Community 89 - "Error"
Cohesion: 0.23
Nodes (10): build_glob_set(), CandidateFile, dedup_paths(), expand_glob_pattern(), glob_dir_prefix(), has_glob_meta(), PathPlan, resolve_against_root() (+2 more)

### Community 90 - "LlmError"
Cohesion: 0.17
Nodes (13): build_system_prompt(), project_instructions_are_capped_on_a_char_boundary(), prompt_is_deterministic_and_variant_sensitive(), PromptParts, PromptVariant, Compact, Full, ROLE (+5 more)

### Community 91 - "mc-patch/src/messages.rs"
Cohesion: 0.19
Nodes (3): AnyMatchSink, FileMatchSink<'a>, strip_eol()

### Community 92 - "scheduling.rs"
Cohesion: 0.16
Nodes (12): outlines_of_real_rust_files_are_smaller_than_a_full_numbered_read(), Eol, Crlf, Lf, Mixed, ADDED_RUN_EDGE, ADDED_RUN_LIMIT, Continuation (+4 more)

### Community 93 - "guards.rs"
Cohesion: 0.18
Nodes (10): Result, TaskAggregate, ToolAggregate, cost(), lifetime_cost(), lifetime_cost_matches_plan_table(), LifetimeCost, PricePerMillionTokens (+2 more)

### Community 94 - "env.rs"
Cohesion: 0.16
Nodes (7): command_help(), COMMANDS, mentions_resolve_inside_the_workspace(), prepare_prompt(), suggestions(), run_tui(), TuiOutcome

### Community 95 - "Milestone M3"
Cohesion: 0.23
Nodes (13): Kind, Global, Plain, Read, Write, a_tool_that_declares_nothing_is_exclusive(), exclusive_calls_run_alone_in_message_order(), Log (+5 more)

### Community 96 - "status.rs"
Cohesion: 0.23
Nodes (8): checked(), decode_anthropic_count_tokens(), LlmError, Decode, Http, IncompleteSse, Status, parse_tool_arguments()

### Community 97 - "tree.rs"
Cohesion: 0.23
Nodes (3): AgentHandle, Control, Inner

### Community 98 - "bench2.py"
Cohesion: 0.18
Nodes (11): coalesced(), echo_below(), echo_kept(), overlap(), Builder, Echo, echo(), Kept (+3 more)

### Community 99 - ".chat_page"
Cohesion: 0.18
Nodes (13): build_ops(), patch_text(), reference(), ROp, Delete, Insert, Replace, Seed (+5 more)

### Community 100 - "SeenSet"
Cohesion: 0.18
Nodes (10): a_small_window_limits_the_width_without_forgetting_it(), DEFAULT_WIDTH, dragging_far_left_hides_and_dragging_back_shows(), dragging_resizes_within_limits(), fit(), HIDE_BELOW, MAX_WIDTH, MIN_PAGE_WIDTH (+2 more)

### Community 101 - "symbols.rs"
Cohesion: 0.18
Nodes (11): bom_is_stripped_and_restored(), character_bom_on_str(), empty_and_single_newline(), invalid_utf8(), join_lines(), lf_and_crlf_roundtrip(), mixed_endings_restore_as_lf(), norm() (+3 more)

### Community 102 - "logo.py"
Cohesion: 0.23
Nodes (14): child_index(), collect(), finish(), format_size(), insert(), list_directory(), ListMode, All (+6 more)

### Community 103 - "tests/outline_syntax.rs"
Cohesion: 0.19
Nodes (11): Command, Empty, Help, History, Prompt, Quit, Unknown, keeps_history_and_stops_at_quit() (+3 more)

### Community 104 - "FileEncoding"
Cohesion: 0.20
Nodes (7): ModelRegistry, ModelSpec, parse_registry_toml(), rejects_unknown_tokenizer(), TokenizerKind, Claude, Tiktoken

### Community 105 - "fixtures.rs"
Cohesion: 0.20
Nodes (8): Broker, Event, Blocked, DeadlineExceeded, OwnerUnavailable, Unblocked, ReplyView, ThreadView

### Community 106 - "tnt.py"
Cohesion: 0.21
Nodes (4): AnthropicProvider, Caps, ModelId, OpenAiResponsesProvider

### Community 107 - "pathbuf"
Cohesion: 0.19
Nodes (5): cl100k_counts_non_empty_text(), TiktokenEncoding, Cl100kBase, O200kBase, TiktokenTokenizer

### Community 109 - "bench_tok.py"
Cohesion: 0.17
Nodes (11): ErrorKind, FailKind, Ambiguous, Core, Exists, Io, NoBlock, NoMatch (+3 more)

### Community 110 - "mc-patch/tests/spec.rs"
Cohesion: 0.33
Nodes (15): mc-agent, mc-cli, mc-core, mc-edit, mc-exec, mc-fs, mc-llm, mc-runtime (+7 more)

### Community 111 - ".sidebar"
Cohesion: 0.17
Nodes (15): ACP Agent, Discovery Index, Headless JSONL, L17 Discoverable, Not Loaded, Milestone M3, Milestone M5, MCP Client, Plan Mode (+7 more)

### Community 112 - "St"
Cohesion: 0.25
Nodes (3): App, chat_menu(), shortcut()

### Community 113 - "Step"
Cohesion: 0.18
Nodes (3): cursor_x_offset(), following_output_keeps_the_latest_line_visible(), ui()

### Community 114 - "Milestone M6"
Cohesion: 0.25
Nodes (8): ALLOWLIST, child_env(), env_key(), env_map(), parent(), scrub_drops_secrets_and_forces_hygiene(), tty_term_is_a_terminal_name(), windows_allowlist_is_case_insensitive()

### Community 115 - "Milestone M2"
Cohesion: 0.15
Nodes (10): Error, BadCwd, BadNotify, EmptyCommand, Io, KillTimeout, Pty, ShellNotFound (+2 more)

### Community 116 - "Message"
Cohesion: 0.33
Nodes (12): plural(), RenderedFile, F, file_basename(), fold_dir(), format_files_tree(), format_search_tree(), insert_path() (+4 more)

### Community 118 - "mc-agent crate"
Cohesion: 0.19
Nodes (8): SearchError, InvalidGlob, InvalidOption, InvalidPattern, PathNotFound, parse_empty_and_all_flags(), parse_usize_opt(), map_search()

### Community 119 - "BareKind"
Cohesion: 0.24
Nodes (3): ignores_zero_and_swaps_inverted_ends(), merges_overlaps_and_adjacent_runs(), SeenSet

### Community 120 - "errors.rs"
Cohesion: 0.23
Nodes (8): bash_json_toml_yaml_and_markdown_symbols(), c_and_cpp_symbols(), go_receiver_qualifies_the_method(), one(), python_symbols_include_decorators(), range(), rust_qualified_method_and_negative_lookup(), typescript_javascript_and_tsx_symbols()

### Community 121 - "TokenizerKind"
Cohesion: 0.18
Nodes (8): finish_reason_label(), summarize_detail(), ToolRow, ToolStatus, Error, Ok, Running, Started

### Community 123 - "Milestone M8"
Cohesion: 0.35
Nodes (7): dots(), frame_geometry(), layout(), main(), pad(), png(), svg()

### Community 124 - "Milestone M7"
Cohesion: 0.45
Nodes (9): block_end(), enclosing_chain(), find_outermost_starting_on(), is_document_wrapper(), is_leading_trivia(), is_plain_comment(), is_same_line_leaf(), resolve_trivia_attached_end() (+1 more)

### Community 126 - "mc-frontend RESEARCH.md"
Cohesion: 0.18
Nodes (10): ANSI_PROGRESS, CARGO_BUILD_NOISE, CARGO_TEST_FAIL, JEST_FAIL, NEXTEST_FAIL, NORMAL_CODE, NPM_INSTALL, PYTEST_FAIL (+2 more)

### Community 127 - "build.rs"
Cohesion: 0.24
Nodes (4): lark_grammar_matches_appendix_a(), PLAN, plan(), templates_match_appendix_c()

### Community 128 - "parse_patch.rs"
Cohesion: 0.31
Nodes (8): build_matcher(), build_searcher(), execute_search(), read_normalized_utf8(), run_files_mode(), SearchRequest, SearchOpts, parse_request()

### Community 129 - "mc-tokens crate"
Cohesion: 0.42
Nodes (8): covers(), json_string(), large_code_file_reads_as_an_outline_and_sym_returns_the_block(), large_rust(), outline_selector_and_unsupported_or_unparseable_files(), put(), read_path(), workspace()

### Community 130 - "Chat"
Cohesion: 0.20
Nodes (5): handle_key(), Phase, Done, Idle, Running

### Community 131 - "JetBrains Mono SIL OFL License"
Cohesion: 0.42
Nodes (7): ACCENT, BORDER, ERROR, MUTED, SUCCESS, TEXT, WARNING

### Community 132 - "DM Sans SIL OFL License"
Cohesion: 0.22
Nodes (7): echo_above(), format_ranges(), remapped(), stale(), unseen(), PLAN, renderers_fill_placeholders_exactly()

### Community 133 - "Event"
Cohesion: 0.22
Nodes (7): FileEncoding, Utf16Be, Utf16Le, Utf32Be, Utf32Le, Utf8, Utf8Bom

### Community 134 - "mc-exec"
Cohesion: 0.33
Nodes (6): SessionEvent, Agent, Closed, ModelChanged, RunStarted, SessionEvents

### Community 135 - "mc-frontend"
Cohesion: 0.25
Nodes (8): St, Body, Done, Ended, Section, Skip, SkipSection, Top

### Community 136 - "mc-patch-fuzz"
Cohesion: 0.32
Nodes (4): SessionError, Busy, Closed, Model

### Community 137 - "mc-shape"
Cohesion: 0.25
Nodes (7): Step, Collapse, Compress, HeadTail, NormalizeCr, Redact, StripAnsi

### Community 138 - "L15 Compress Only What the Model Will Never Need Verbatim"
Cohesion: 0.25
Nodes (8): Approval Classifier, Cache-Aware Masking, Model-Callable Checkpoint/Rewind, Goal Mode, L16 Mask, Don't Summarise, L19 Deterministic Safety First, Models Last, L20 The Runtime Ends Loops, Not the Model, Milestone M6

### Community 139 - "mc-core"
Cohesion: 0.25
Nodes (8): Checkpoints with Shell Side Effects, Hooks v1, Interception Layer, L18 Interception Before Invention, Milestone M2, Protected Paths and Rules, run v2 Exec Sessions, Secrets Redaction

### Community 143 - "AnchorLoc"
Cohesion: 0.29
Nodes (7): TokenError, InvalidRegistry, Io, Json, TomlParse, UnknownModel, UnsupportedTokenizer

### Community 144 - "MappedKind"
Cohesion: 0.29
Nodes (6): BRAND, ERROR, PENDING, PROMPT, RUNNING, SUCCESS

### Community 145 - "Milestone M7"
Cohesion: 0.40
Nodes (4): Mode, Build, Plan, ModeChanged

### Community 146 - "WaitMode"
Cohesion: 0.33
Nodes (6): L14 The Bill Is Startup Tax × Turns, L21 Storage Is a Cost Too, Milestone M0, Rust Stack, Startup Tax Metric, Storage and Footprint

### Community 147 - "mc-frontend RESEARCH.md"
Cohesion: 0.33
Nodes (6): mc-agent crate, mc-app crate, mc-llm crate, Provider trait, Runaway Guard, task tool

### Community 149 - "parse_patch.rs"
Cohesion: 0.40
Nodes (5): AGENTS.md Instruction Files, ask Tool, Batched Read Targets, Environment Hygiene, Milestone M1

### Community 150 - "mc-tokens crate"
Cohesion: 0.40
Nodes (5): browser Tool, DAP debug Tool, Milestone M8, Plugin Install, Windows Sandbox Tier 2 Evaluation

### Community 151 - "Chat"
Cohesion: 0.50
Nodes (4): Custom and Parallel Subagents, Milestone M7, Orientation Map and Semantic Search, /review Subagent

### Community 152 - "JetBrains Mono SIL OFL License"
Cohesion: 0.67
Nodes (3): WaitMode, UntilExit, Yield

### Community 153 - "DM Sans SIL OFL License"
Cohesion: 0.67
Nodes (3): mc-frontend RESEARCH.md, syntect, tree-sitter

## Knowledge Gaps
- **585 isolated node(s):** `API_KEY`, `App`, `Appearance`, `Providers`, `MODEL` (+580 more)
  These have ≤1 connection - possible missing edges or undocumented components. (Counts symbols only; 1177 node(s) total have ≤1 connection when file, concept and rationale nodes are included.)
- **25 thin communities (<3 nodes) omitted from report** — run `graphify query` to explore isolated nodes.

## Suggested Questions
_Questions this graph is uniquely positioned to answer:_

- **Why does `PathKey` connect `Benchmark Analysis` to `Tokenizer Calibration Tools`, `Logo Generation`, `Knowledge and Storage`, `Commands Tier`, `Virtual Paths Tier`, `Tool`, `FinishReason`, `src/parser.rs`, `registry.rs`, `Event`, `LineRange`, `tests/session.rs`, `Value`, `mc-agent/src/lib.rs`, `search_tests.rs`, `.execute_calls`, `normalize.rs`, `Error`, `Message`?**
  _High betweenness centrality (0.066) - this node is a cross-community bridge._
- **Are the 12 inferred relationships involving `PathKey` (e.g. with `run()` and `.current_tag()`) actually correct?**
  _`PathKey` has 12 INFERRED edges - model-reasoned connections that need verification._
- **What connects `API_KEY`, `App`, `Appearance` to the rest of the system?**
  _585 weakly-connected nodes found - possible documentation gaps or missing edges._
- **Should `Code Prototype Workspace` be split into smaller, more focused modules?**
  _Cohesion score 0.04078947368421053 - nodes in this community are weakly interconnected._
- **Why does `Tag` connect `Event` to `DM Sans SIL OFL License`, `Logo Generation`, `Benchmark Analysis`, `Execution and Safety`, `Commands Tier`, `Virtual Paths Tier`, `src/session.rs`, `Tool`, `registry.rs`, `line.rs`, `transcript.rs`, `SearchError`, `Script`, `LineRange`, `AnthropicProvider`, `scheduler.rs`, `search_tests.rs`, `Searcher`, `normalize.rs`, `console.rs`, `scheduling.rs`, `Message`?**
  _High betweenness centrality (0.052) - this node is a cross-community bridge._
- **Are the 5 inferred relationships involving `Tag` (e.g. with `parse_header()` and `custom_tag_provider_closure_supplies_tags()`) actually correct?**
  _`Tag` has 5 INFERRED edges - model-reasoned connections that need verification._
- **Should `Hashline Edit Engine` be split into smaller, more focused modules?**
  _Cohesion score 0.05422100205902539 - nodes in this community are weakly interconnected._