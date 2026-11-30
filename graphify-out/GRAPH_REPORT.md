# Graph Report - t3-54be6e20-b1661946c78d5dd3  (2026-11-30)

## Corpus Check
- cluster-only mode — file stats not available

## Summary
- 8968 nodes · 24486 edges · 275 communities (239 shown, 36 thin omitted)
- Extraction: 94% EXTRACTED · 6% INFERRED · 0% AMBIGUOUS · INFERRED: 1542 edges (avg confidence: 0.75)
- Token cost: 0 input · 0 output

## Graph Freshness
- Built from commit: `fa0440c8`
- Run `git rev-parse HEAD` and compare to check if the graph is stale.
- Run `graphify update .` after code changes (no API cost).

## Community Hubs (Navigation)
- Community 0
- Community 1
- Community 2
- Community 3
- Community 4
- Community 5
- Community 6
- Community 7
- Community 8
- Community 9
- Community 10
- Community 11
- Community 12
- Community 13
- Community 14
- Community 15
- Community 16
- Community 17
- Community 18
- Community 19
- Community 20
- Community 21
- Community 22
- Community 23
- Community 24
- Community 25
- Community 26
- Community 27
- Community 28
- Community 29
- Community 30
- Community 31
- Community 32
- Community 33
- Community 34
- Community 35
- Community 36
- Community 37
- Community 38
- Community 39
- Community 40
- Community 41
- Community 42
- Community 43
- Community 44
- Community 45
- Community 46
- Community 47
- Community 48
- Community 49
- Community 50
- Community 51
- Community 52
- Community 53
- Community 54
- Community 55
- Community 56
- Community 57
- Community 58
- Community 59
- Community 60
- Community 61
- Community 62
- Community 63
- Community 64
- Community 65
- Community 66
- Community 67
- Community 68
- Community 69
- Community 70
- Community 71
- Community 72
- Community 73
- Community 74
- Community 75
- Community 76
- Community 77
- Community 78
- Community 79
- Community 80
- Community 81
- Community 82
- Community 83
- Community 84
- Community 85
- Community 86
- Community 87
- Community 88
- Community 89
- Community 90
- Community 91
- Community 92
- Community 93
- Community 94
- Community 95
- Community 96
- Community 97
- Community 98
- Community 99
- Community 100
- Community 101
- Community 102
- Community 103
- Community 104
- Community 105
- Community 106
- Community 108
- Community 109
- Community 110
- Community 111
- Community 112
- Community 113
- Community 114
- Community 115
- Community 116
- Community 117
- Community 118
- Community 119
- Community 120
- Community 121
- Community 122
- Community 123
- Community 124
- Community 125
- Community 126
- Community 127
- Community 128
- Community 129
- Community 130
- Community 131
- Community 132
- Community 133
- Community 134
- Community 135
- Community 136
- Community 137
- Community 138
- Community 139
- Community 140
- Community 141
- Community 142
- Community 143
- Community 144
- Community 145
- Community 146
- Community 147
- Community 148
- Community 149
- Community 150
- Community 151
- Community 152
- Community 153
- Community 154
- Community 155
- Community 156
- Community 157
- Community 158
- Community 159
- Community 160
- Community 161
- Community 162
- Community 163
- Community 164
- Community 165
- Community 166
- Community 167
- Community 168
- Community 169
- Community 170
- Community 171
- Community 172
- Community 173
- Community 174
- Community 175
- Community 176
- Community 177
- Community 178
- Community 179
- Community 180
- Community 181
- Community 182
- Community 183
- Community 184
- Community 185
- Community 186
- Community 187
- Community 188
- Community 189
- Community 190
- Community 191
- Community 192
- Community 193
- Community 194
- Community 195
- Community 196
- Community 197
- Community 198
- Community 199
- Community 200
- Community 201
- Community 202
- Community 203
- Community 204
- Community 205
- Community 206
- Community 207
- Community 208
- Community 209
- Community 210
- Community 211
- Community 212
- Community 213
- Community 214
- Community 215
- Community 216
- Community 217
- Community 218
- Community 219
- Community 220
- Community 221
- Community 222
- Community 223
- Community 224
- Community 225
- Community 226
- Community 227
- Community 228
- Community 229
- Community 230
- Community 231
- Community 232
- Community 233
- Community 234
- Community 235
- Community 236
- Community 237
- Community 238
- Community 239
- Community 240
- Community 241
- Community 242
- Community 243
- Community 244
- Community 245
- Community 246
- Community 247
- Community 248
- Community 249
- Community 250
- Community 252
- Community 253
- Community 254
- Community 255
- Community 256
- Community 259
- Community 263
- Community 264
- Community 266
- Community 267
- Community 268
- Community 269
- Community 270
- Community 271
- Community 272
- Community 273

## God Nodes (most connected - your core abstractions)
1. `SessionEvent` - 167 edges
2. `PathKey` - 163 edges
3. `Value` - 121 edges
4. `Session` - 114 edges
5. `RunId` - 107 edges
6. `Tag` - 106 edges
7. `WindowsPlatform` - 94 edges
8. `AgentEvent` - 89 edges
9. `Store` - 84 edges
10. `Script` - 78 edges

## Surprising Connections (you probably didn't know these)
- `SystemNotificationState` --references--> `Task`  [INFERRED]
  vendor/gpui-pre-windows/src/system_notifications.rs → crates/mc-tokens/src/ledger.rs
- `question_prompts_stay_attached_until_they_are_resolved()` --references--> `QuestionId`  [INFERRED]
  crates/mc-runtime/tests/desktop.rs → crates/mc-runtime/src/question.rs
- `strip_verbatim_handles_drive_and_unc()` --calls--> `strip_verbatim_prefix()`  [INFERRED]
  crates/mc-fs/tests/fs_tests.rs → crates/mc-fs/src/path.rs
- `build_child()` --references--> `Agent`  [INFERRED]
  crates/mc-runtime/src/tasks.rs → crates/mc-runtime/src/session.rs
- `spellings_match_the_history_records_checks()` --calls--> `can_follow()`  [INFERRED]
  crates/mc-task-history/tests/boundary.rs → crates/mc-task-history/src/rules.rs

## Import Cycles
- 1-file cycle: `crates/mc-runtime/src/approval.rs -> crates/mc-runtime/src/approval.rs`
- 1-file cycle: `crates/mc-frontend/src/chat.rs -> crates/mc-frontend/src/chat.rs`
- 1-file cycle: `crates/mc-frontend/src/session_bridge.rs -> crates/mc-frontend/src/session_bridge.rs`
- 1-file cycle: `crates/mc-frontend/src/run.rs -> crates/mc-frontend/src/run.rs`
- 1-file cycle: `crates/mc-frontend/src/activity.rs -> crates/mc-frontend/src/activity.rs`
- 1-file cycle: `crates/mc-frontend/src/chat_view.rs -> crates/mc-frontend/src/chat_view.rs`
- 1-file cycle: `vendor/gpui-pre-windows/src/window.rs -> vendor/gpui-pre-windows/src/window.rs`
- 1-file cycle: `crates/mc-frontend/src/changes.rs -> crates/mc-frontend/src/changes.rs`
- 1-file cycle: `crates/mc-frontend/src/changes_view.rs -> crates/mc-frontend/src/changes_view.rs`
- 1-file cycle: `crates/mc-runtime/src/provider.rs -> crates/mc-runtime/src/provider.rs`
- 1-file cycle: `crates/mc-frontend/src/main.rs -> crates/mc-frontend/src/main.rs`
- 1-file cycle: `crates/mc-frontend/src/attachments.rs -> crates/mc-frontend/src/attachments.rs`
- 1-file cycle: `crates/mc-frontend/src/settings.rs -> crates/mc-frontend/src/settings.rs`
- 1-file cycle: `crates/mc-frontend/src/sidebar.rs -> crates/mc-frontend/src/sidebar.rs`
- 1-file cycle: `crates/mc-store/src/store.rs -> crates/mc-store/src/store.rs`
- 1-file cycle: `vendor/gpui-pre-windows/src/direct_write.rs -> vendor/gpui-pre-windows/src/direct_write.rs`
- 1-file cycle: `vendor/gpui-pre-windows/src/directx_renderer.rs -> vendor/gpui-pre-windows/src/directx_renderer.rs`
- 1-file cycle: `crates/mc-frontend/src/sidebar_size.rs -> crates/mc-frontend/src/sidebar_size.rs`
- 1-file cycle: `vendor/gpui-pre-windows/src/keyboard.rs -> vendor/gpui-pre-windows/src/keyboard.rs`
- 1-file cycle: `crates/mc-frontend/src/settings/catalog.rs -> crates/mc-frontend/src/settings/catalog.rs`

## Hyperedges (group relationships)
- **Core tool suite** — plan_tool_read, plan_tool_search, plan_tool_edit, plan_tool_write, plan_tool_run, plan_tool_lsp [EXTRACTED 1.00]
- **Discovery Index Covers Deferred Resources** — plan_discovery_index, plan_mcp_client, plan_skills_commands, plan_project_kb, plan_session_kb [EXTRACTED 1.00]
- **One Core, Three Front-Ends** — plan_mc_core, plan_gpui_app, plan_headless_jsonl, plan_acp_agent [EXTRACTED 1.00]
- **Core Tools** — plan_read_tool, plan_search_tool, plan_edit_tool, plan_write_tool, plan_run_tool [EXTRACTED 1.00]
- **Core tool set** — plan_read_tool, plan_search_tool, plan_edit_tool, plan_write_tool, plan_run_tool, plan_lsp_tool [EXTRACTED 1.00]
- **Edit Engine Crates** — plan_mc_patch, plan_mc_edit, plan_mc_store [EXTRACTED 1.00]
- **Safety Defense Layers** — plan_protected_paths, plan_hooks_v1, plan_secrets_redaction, plan_checkpoints_shell, plan_approval_classifier [EXTRACTED 1.00]

## Communities (275 total, 36 thin omitted)

### Community 0 - "Community 0"
Cohesion: 0.04
Nodes (70): UserInput, File, Image, ImageBytes, Text, GoalStatus, GoalUsage, initial_prompt() (+62 more)

### Community 1 - "Community 1"
Cohesion: 0.03
Nodes (97): Path, Open, QUIT_LIMIT, SCRIPTED_COMMAND, SCRIPTED_FILE, SCRIPTED_MODEL, Sessions, ThreadWake (+89 more)

### Community 2 - "Community 2"
Cohesion: 0.02
Nodes (37): DrawCoordinator, configure_dwm_dark_mode(), get_window_long(), set_window_long(), A11yActivationHandler, A11yState, AccentPolicy, calculate_client_rect() (+29 more)

### Community 3 - "Community 3"
Cohesion: 0.03
Nodes (75): CommandState, Cancelled, Denied, Exited, LaunchFailed, Running, AssistantBlock, Call (+67 more)

### Community 4 - "Community 4"
Cohesion: 0.05
Nodes (77): Entry, System, ToolResults, UserBlocks, append(), assistant(), CHANGES_JSON_MIGRATION, CHAT_COLUMNS (+69 more)

### Community 5 - "Community 5"
Cohesion: 0.04
Nodes (81): apply(), carried_seen(), fill_registers(), join_lf(), record_and_render(), resolve_dest(), restore_bytes(), Revealed (+73 more)

### Community 6 - "Community 6"
Cohesion: 0.03
Nodes (24): read_raw_clipboard_text(), check_device_lost(), encode_restart_arguments(), file_open_dialog(), file_save_dialog(), handle_gpu_device_lost(), has_package_identity(), load_icon() (+16 more)

### Community 7 - "Community 7"
Cohesion: 0.04
Nodes (57): ChangeRecord, run(), status_follows_the_last_run(), a_snapshot_without_pending_prompts_loads_and_prompts_roundtrip(), memory_store_keeps_the_newest_revision_and_reports_corruption(), MemoryInner, MemorySnapshotStore, new_session_id() (+49 more)

### Community 8 - "Community 8"
Cohesion: 0.04
Nodes (78): Anchor, Tag, tag_roundtrip(), ambiguous(), AMBIGUOUS_TEMPLATE, coalesced(), COALESCED_TEMPLATE, created() (+70 more)

### Community 9 - "Community 9"
Cohesion: 0.03
Nodes (9): Task, check_can_show_windows(), is_window_station_visible(), open_target(), open_target_in_explorer(), PowerRequest, username_and_password(), WindowsPlatform (+1 more)

### Community 10 - "Community 10"
Cohesion: 0.05
Nodes (47): Agent, AgentError, InvalidTranscript, PriceRequired, allowed_in_plan(), argument_parsing(), assemble(), Block (+39 more)

### Community 11 - "Community 11"
Cohesion: 0.07
Nodes (10): task_dialog_cancellation_requires_cancel_button_or_internal_request(), current_capslock(), current_modifiers(), get_frame_thicknessx(), handle_key_event(), notify_frame_changed(), WindowsWindowInner, logical_point() (+2 more)

### Community 12 - "Community 12"
Cohesion: 0.07
Nodes (66): budget_is_per_session_not_per_run(), dollar_cap_uses_the_model_price_and_warns_once_at_80_percent(), endless(), token_cap_counts_input_and_output(), turn_cap_stops_after_executing_the_pending_calls(), command_metadata_reaches_tool_result_events_unchanged(), non_command_and_guarded_results_have_no_command_metadata(), echo_read() (+58 more)

### Community 13 - "Community 13"
Cohesion: 0.06
Nodes (34): PathKey, VersionId, DisplayedLine, FileHits, SearchResult, TagProvider, Xxh3TagProvider, build_snapshot() (+26 more)

### Community 14 - "Community 14"
Cohesion: 0.05
Nodes (58): ChangeKind, Added, Deleted, Modified, Renamed, FileSnapshot, UndoChange, apply_plan_with_ops() (+50 more)

### Community 15 - "Community 15"
Cohesion: 0.08
Nodes (34): Image, a_long_project_lists_six_chats_and_always_the_open_one(), a_new_project_shows_without_chats_on_top_and_never_twice(), a_short_project_list_never_hides_the_open_or_a_waiting_chat(), approvals_take_one_answer_and_stop_cancels_an_open_one(), Chat, ChatId, Chats (+26 more)

### Community 16 - "Community 16"
Cohesion: 0.06
Nodes (43): answers_render_as_one_compact_line(), ASK_DESCRIPTION, ask_with_no_active_run_returns_immediately(), AskAnswer, Answered, Cancelled, Unavailable, AskResponder (+35 more)

### Community 17 - "Community 17"
Cohesion: 0.03
Nodes (52): API_KEY, BASE_URL, CHAT_SECTION, MODEL, PROVIDER, PROVIDER_SECTION, CATALOG_MODEL, save_trims_every_field_and_rejects_a_bad_url() (+44 more)

### Community 18 - "Community 18"
Cohesion: 0.06
Nodes (39): an_edit_note_is_one_line_and_does_not_quote_a_long_command(), ApprovalError, AlreadyAnswered, EmptyCommand, NotPersisted, Persist, RevisionConflict, Stale (+31 more)

### Community 19 - "Community 19"
Cohesion: 0.04
Nodes (23): DEFAULT_VIEWPORT_SIZE, DrawWindowGuard, get_frame_thicknessy(), ImeContext, is_virtual_key_pressed(), parse_ime_composition_string(), parse_immutable(), parse_normal_key() (+15 more)

### Community 20 - "Community 20"
Cohesion: 0.07
Nodes (70): assert_err(), assert_ok(), numbered(), a_no_op_section_in_a_multi_section_call_rejects_the_batch(), block_op_on_a_line_that_opens_no_block_is_refused(), block_ops_resolve_through_tree_sitter(), coordinates_refer_to_the_tagged_snapshot_across_merged_sections(), crlf_and_bom_are_preserved_and_the_header_says_crlf() (+62 more)

### Community 21 - "Community 21"
Cohesion: 0.07
Nodes (33): bounded(), build_child(), lock(), now_ms(), render(), storage(), TaskBoard, TaskError (+25 more)

### Community 22 - "Community 22"
Cohesion: 0.05
Nodes (61): status_migration_backfills_from_the_last_run(), agent(), APPROVAL_ID, arg_deltas(), build_turn(), BUILD_TURN_PROMPT, EDIT_CALL, note_change() (+53 more)

### Community 23 - "Community 23"
Cohesion: 0.05
Nodes (28): CLIPBOARD_GIF_FORMAT, CLIPBOARD_HASH_FORMAT, CLIPBOARD_JPG_FORMAT, CLIPBOARD_METADATA_FORMAT, CLIPBOARD_PNG_FORMAT, CLIPBOARD_SVG_FORMAT, ClipboardGuard, convert_dib_to_bmp() (+20 more)

### Community 24 - "Community 24"
Cohesion: 0.08
Nodes (30): SecretString, CredentialBackend, CredentialError, Backend, EmptySecret, InvalidReference, NotStorable, StoreUnavailable (+22 more)

### Community 25 - "Community 25"
Cohesion: 0.10
Nodes (58): base_dir(), copy_tree(), create(), create_git(), create_scratch(), git(), git_with(), NEXT (+50 more)

### Community 26 - "Community 26"
Cohesion: 0.06
Nodes (53): AgentEvent, BudgetWarning, Error, Finished, Guard, PatchPreview, ReasoningSummaryDelta, TextDelta (+45 more)

### Community 27 - "Community 27"
Cohesion: 0.07
Nodes (38): missing_file_yields_defaults(), ProjectDefaults, ProjectGeneral, restricted_fields_parse(), temp_path(), EffectiveSettings, infer_provider(), project() (+30 more)

### Community 28 - "Community 28"
Cohesion: 0.06
Nodes (21): a_folder_becomes_the_project_only_on_the_start_page(), App, chip(), chips_show_the_name_without_folders(), image_name(), PAPERCLIP, paperclip(), Pasted (+13 more)

### Community 29 - "Community 29"
Cohesion: 0.08
Nodes (51): adapter_for(), adapter_is_explicit_and_ignores_urls(), api_root_does_not_repeat_a_version_segment(), apply_json_price(), apply_toml_price(), bad_overrides_fail(), build_provider(), build_provider_follows_the_adapter() (+43 more)

### Community 30 - "Community 30"
Cohesion: 0.06
Nodes (54): BOTH_MODES, command_specs_cover_the_terminal_clients_and_carry_metadata(), commands(), CommandSpec, complete_path(), directories_complete_and_limit_is_respected(), duplicate_names_get_parent_hints(), every_command_parses_to_its_typed_form() (+46 more)

### Community 31 - "Community 31"
Cohesion: 0.10
Nodes (38): a_stale_revision_does_not_write_a_project_command(), credential_round_trip_and_status_through_the_runtime(), CREDENTIAL_SERVICE, debug_output_of_runtime_types_never_shows_a_secret(), endpoint_and_key_precedence_settings_then_registry(), entry(), factory_builds_from_registry_providers_alone(), HostConfig (+30 more)

### Community 32 - "Community 32"
Cohesion: 0.05
Nodes (42): APPLY_PREFIX, ApplyReport, CANCEL_RETRY, confined(), draft_of(), file_of(), HISTORY_PAGE, Inner (+34 more)

### Community 33 - "Community 33"
Cohesion: 0.06
Nodes (40): ParseError, ParseErrorKind, DiffRows, ReadRow, Unexpected, Patch, PatchEvent, BodyRow (+32 more)

### Community 34 - "Community 34"
Cohesion: 0.10
Nodes (53): outlines_of_real_rust_files_are_smaller_than_a_full_numbered_read(), ADDED_RUN_EDGE, ADDED_RUN_LIMIT, coalesce(), crlf_header_and_column_cap(), deletion_shows_the_surviving_neighbours_only(), distant_hunks_get_a_gap_row(), emit_collapsed() (+45 more)

### Community 35 - "Community 35"
Cohesion: 0.07
Nodes (24): Seq, DEFAULT_CAPACITY, empty(), Log, MemoryHistory, paginate(), check_limit(), DEFAULT_PAGE (+16 more)

### Community 36 - "Community 36"
Cohesion: 0.06
Nodes (40): Catalog, Failed, Loaded, Loading, clean(), CONNECT_TIMEOUT, decimal(), fetch() (+32 more)

### Community 37 - "Community 37"
Cohesion: 0.08
Nodes (46): Budget, byte_budget_drops_old_text_before_the_tip(), chain_remaps_only_unchanged_lines(), crlf_and_bom_refresh_metadata_without_a_new_version(), DEFAULT_BUDGET_BYTES, DEFAULT_MAX_PATHS, DEFAULT_MAX_VERSIONS, DEFAULT_RETAIN_TEXT_MAX (+38 more)

### Community 38 - "Community 38"
Cohesion: 0.09
Nodes (49): DIR_DEPTH, DIR_ENTRY_CAP, DIR_PAGE, LineSpan, OUTLINE_MIN_LINES, READ_WINDOW, SeenLines, SeenRecord (+41 more)

### Community 39 - "Community 39"
Cohesion: 0.06
Nodes (6): run_timer_callback(), run_work_callback(), WindowsDispatcher, WM_GPUI_TASK_DISPATCHED_ON_MAIN_THREAD, SafeCursor, SafeHwnd

### Community 40 - "Community 40"
Cohesion: 0.05
Nodes (37): CHAT_PLACEHOLDER, found(), match_ranges(), matches_are_found_in_any_case_and_cut_between_characters(), MIN_WINDOW, palette_item(), PALETTE_WIDTH, PaletteAction (+29 more)

### Community 41 - "Community 41"
Cohesion: 0.13
Nodes (49): a_blank_edit_is_rejected_and_a_later_denial_still_runs_nothing(), a_command_that_is_not_the_exact_allowlisted_string_still_asks(), a_stale_project_revision_leaves_the_approval_pending_until_retried(), allow_write_off_refuses_edit_and_write_but_still_reads(), allowlisted_commands_run_without_a_prompt(), an_edited_command_runs_the_edited_text_and_the_model_sees_one_note(), an_old_approval_never_authorises_a_later_run(), approved_command_runs_once_with_full_request_identity() (+41 more)

### Community 42 - "Community 42"
Cohesion: 0.15
Nodes (16): Container, File, Func, Impl, Namespace, Trait, Type, contains_kind() (+8 more)

### Community 43 - "Community 43"
Cohesion: 0.06
Nodes (27): first_error(), introduced_error(), CacheEntry, DEFAULT_CACHE_CAPACITY, DEFAULT_MAX_CACHE_BYTES, SyntaxCache, Lang, Bash (+19 more)

### Community 44 - "Community 44"
Cohesion: 0.06
Nodes (32): TaskStart, Budget, Checks, .ALL, Failed, None, Passed, Pending (+24 more)

### Community 45 - "Community 45"
Cohesion: 0.07
Nodes (45): classify_http(), classify_transport(), error_chain(), error_text(), excerpt(), header_value(), headers(), host_of() (+37 more)

### Community 46 - "Community 46"
Cohesion: 0.07
Nodes (30): BUSY_TIMEOUT, DbError, IncompatibleFormat, InvalidModule, InvalidPath, Io, MigrationFailed, MigrationMismatch (+22 more)

### Community 47 - "Community 47"
Cohesion: 0.07
Nodes (25): a_dragged_width_stays_between_the_panels_and_the_chats_minimum(), ADDED, App, card_chips(), CARD_FILE_CHIPS, ChangesEdge, ChangesPanel, counts() (+17 more)

### Community 48 - "Community 48"
Cohesion: 0.10
Nodes (9): create_atlas(), device_size_to_etagere(), DirectXAtlas, DirectXAtlasTexture, DirectXAtlasTextures, etagere_point_to_device(), insert_tile(), make_image_key() (+1 more)

### Community 49 - "Community 49"
Cohesion: 0.07
Nodes (23): FileLedger, MemoryLedger, NullLedger, cache_hit_ratio(), cache_hit_ratio_handles_zero_input(), GuardEvent, index_aggregates(), Ledger (+15 more)

### Community 50 - "Community 50"
Cohesion: 0.08
Nodes (22): assign_kill_on_close(), assign_pty_job(), CloseOnDrop, CTRL_C_GRACE, exit_code(), interrupt_console(), interrupt_group(), Kind (+14 more)

### Community 51 - "Community 51"
Cohesion: 0.12
Nodes (15): App, caption(), card(), Category, .ALL, Appearance, Chat, Providers (+7 more)

### Community 52 - "Community 52"
Cohesion: 0.11
Nodes (46): apply_patch_syntax_rejected(), bare_rows_auto_prefixed(), blank_lines(), block_forms(), canonical_display_round_trips(), colon_less_put_with_rows(), colon_less_range_without_rows_rejected(), content_before_header_rejected() (+38 more)

### Community 53 - "Community 53"
Cohesion: 0.05
Nodes (21): apply_alpha_correction(), check_unicode_separator_cursor(), ClusterAnalyzer, color_brightness(), ColorGlyphBitmap, DEFAULT_LOCALE_NAME, enhance_contrast(), font_weight_from_dwrite() (+13 more)

### Community 54 - "Community 54"
Cohesion: 0.08
Nodes (23): ChatStatus, Failed, Running, WaitingForApproval, PROJECT_CHAT_LIMIT, only_changed_rows_are_replaced(), age_label(), ages_use_the_largest_whole_unit() (+15 more)

### Community 55 - "Community 55"
Cohesion: 0.12
Nodes (8): pump_mailbox(), ReplyRecord, State, TaskHandle, Thread, Delivery, MessageId, Sent

### Community 56 - "Community 56"
Cohesion: 0.11
Nodes (43): candidates(), created(), file_not_found(), overwritten(), protected(), resolved_notice(), unread(), write_failed() (+35 more)

### Community 57 - "Community 57"
Cohesion: 0.19
Nodes (5): LineNo, build_outline(), is_comment_kind(), is_short(), OutlineBuilder<'a>

### Community 58 - "Community 58"
Cohesion: 0.10
Nodes (42): Cur, out_of_range(), aimed_at_authored(), Anch, Gap, Range, AnchErr, NoBlock (+34 more)

### Community 59 - "Community 59"
Cohesion: 0.12
Nodes (20): Span, auto_prefixed(), AUTO_PREFIXED_TEMPLATE, elided(), ELIDED_TEMPLATE, empty_put(), EMPTY_PUT_TEMPLATE, FENCE_STRIPPED (+12 more)

### Community 60 - "Community 60"
Cohesion: 0.07
Nodes (25): cargo_build_drops_noise_keeps_errors(), CARGO_NOISE, cargo_test_keeps_failures_and_result(), CargoRustc, CargoTest, compress_test_output(), Compressor, Generic (+17 more)

### Community 61 - "Community 61"
Cohesion: 0.08
Nodes (32): MIGRATIONS, MODULE, next_seq(), OWNER, V1, Migration, a_rolled_back_insert_does_not_consume_a_seq(), BROKEN_V2 (+24 more)

### Community 62 - "Community 62"
Cohesion: 0.10
Nodes (28): bounded(), can_resume(), end_time(), end_time_adds_the_date_only_for_other_days(), finish_label(), is_running(), output_caps_lines_and_long_unicode_without_losing_short_results(), output_keeps_the_last_lines_where_errors_are() (+20 more)

### Community 63 - "Community 63"
Cohesion: 0.08
Nodes (27): AgentConfig, WRITE_DENIED, Budget, BudgetKind, Tokens, Turns, Usd, BudgetState (+19 more)

### Community 64 - "Community 64"
Cohesion: 0.08
Nodes (17): FrozenPrefix, canonical(), DefinitionOptions, definitions_are_sorted_and_byte_stable(), duplicate_and_empty_names_are_rejected(), Fake, fingerprint_changes_when_a_definition_changes(), registry() (+9 more)

### Community 65 - "Community 65"
Cohesion: 0.11
Nodes (40): absolute_reference_keeps_coordinates_and_does_not_mark_seen(), anchor_diagnostics(), anchor_line(), diagnostic_snapshot_does_not_count_as_a_full_read(), FileHit, hit_for(), integrate_uses_workspace_root_without_touching_unprinted_lines(), is_path_char() (+32 more)

### Community 66 - "Community 66"
Cohesion: 0.09
Nodes (25): Diff, AnchorLoc, Block, Gap, Range, compose_matches_stepwise_mapping(), deletion_and_eof_gap(), empty_files_and_out_of_range() (+17 more)

### Community 67 - "Community 67"
Cohesion: 0.06
Nodes (19): AGS_CURRENT_VERSION, AGSContext, agsDeInitialize_t, AGSGPUInfo, agsInitialize_t, BatchParams, BUFFER_COUNT, build_shader_blob() (+11 more)

### Community 68 - "Community 68"
Cohesion: 0.06
Nodes (24): SettingsError, Credential, InvalidProjectId, Io, Parse, RevisionConflict, Serialize, Validation (+16 more)

### Community 69 - "Community 69"
Cohesion: 0.16
Nodes (22): ItemId, add_assigns_stable_ids_and_compact_views(), Checklist, Event, EventKind, Added, Removed, Reordered (+14 more)

### Community 70 - "Community 70"
Cohesion: 0.12
Nodes (30): a_pass_beats_an_exhausted_budget(), a_restored_running_goal_is_stopped_with_a_reason(), DEFAULT_NO_PROGRESS_RUNS, DEFAULT_VERIFY_TIMEOUT_MS, each_budget_stops_the_loop(), failing(), fingerprint(), GoalBudgets (+22 more)

### Community 71 - "Community 71"
Cohesion: 0.09
Nodes (14): Apartment, cancel_dialog(), Cancellation, cancellation_requested(), CancellationTimer, cancelling_one_request_does_not_cancel_its_owner_or_other_requests(), close_dialog(), closed_owner_waits_for_active_dialog_but_queued_requests_stay_cancelled() (+6 more)

### Community 72 - "Community 72"
Cohesion: 0.09
Nodes (30): call(), cap_skips_the_rest(), Disposition, Duplicate, Run, TooMany, identical_calls_are_deduped_regardless_of_key_order(), loop_hint() (+22 more)

### Community 73 - "Community 73"
Cohesion: 0.07
Nodes (24): Esc, Backslash, None, Unicode, JsonError, DuplicateInput, Incomplete, InputNotString (+16 more)

### Community 74 - "Community 74"
Cohesion: 0.12
Nodes (24): apply_delta(), apply_user(), changed_note(), ChecklistBoard, ChecklistItemSnapshot, ChecklistItemStatus, Blocked, Done (+16 more)

### Community 75 - "Community 75"
Cohesion: 0.14
Nodes (33): a_finished_call_drops_its_state(), block_and_after_block_resolve_with_the_engine_locator(), block_end(), BlockUnresolvedReason, NoBlock, OutOfRange, CallState, current_tag_resolves_file_version_and_lines() (+25 more)

### Community 76 - "Community 76"
Cohesion: 0.05
Nodes (36): Error, DependencyCycle, HandleRevoked, IdempotencyConflict, InboxFull, InvalidId, InvalidPayload, InvalidTransition (+28 more)

### Community 77 - "Community 77"
Cohesion: 0.23
Nodes (38): accept_then_resolve_with_evidence_and_state_machine_edges(), api(), api_small(), blocking(), cancel_before_and_after_delivery(), clones_of_a_handle_share_revocation(), closed_exchanges_are_evicted_when_the_retention_cap_is_hit(), concurrent_senders_cannot_exceed_inbox_depth() (+30 more)

### Community 78 - "Community 78"
Cohesion: 0.09
Nodes (25): excerpt(), excerpt_never_splits_a_character(), fallback_uses_first_line_and_bounds_length(), GENERATION_TIMEOUT, ModelTitleGenerator, sanitize_strips_quotes_and_controls(), sanitize_title(), SOURCE_MAX_CHARS (+17 more)

### Community 79 - "Community 79"
Cohesion: 0.10
Nodes (22): a_reply_never_joins_a_tool_group(), an_approval_follows_its_call_and_the_thinking_line_waits_for_its_delay(), App, assistant_row(), changed_rows(), HEADLINE, is_long(), is_tool() (+14 more)

### Community 80 - "Community 80"
Cohesion: 0.09
Nodes (28): capture(), CaptureError, EmptyCallId, EmptyTool, Shape, Snapshot, CaptureRequest, ChangeKind (+20 more)

### Community 81 - "Community 81"
Cohesion: 0.11
Nodes (34): anthropic_fixture_decodes_text_tool_usage_stop(), anthropic_thinking_fixture_preserves_signature_for_replay(), anthropic_truncated_tool_never_emits_tool_call_end(), AnthropicDecodeState, compatible_fixture_decodes_string_args_usage_and_reasoning(), compatible_tool_end_contains_validated_and_recovered_arguments(), decode_anthropic(), decode_compatible() (+26 more)

### Community 82 - "Community 82"
Cohesion: 0.18
Nodes (31): ScriptedProvider, ApprovalRequest, a_failed_run_holds_the_queue_and_clear_empties_it(), a_run_cut_off_mid_flight_comes_back_failed_with_its_prompt_queued_and_held(), approvals_move_the_run_to_awaiting_and_back(), blocker(), cancel_while_awaiting_approval_goes_through_cancelling_only(), cancel_with_queued_items_holds_them_until_released() (+23 more)

### Community 83 - "Community 83"
Cohesion: 0.10
Nodes (30): atomic_write(), AtomicWriteOptions, collect_written_meta(), in_place_write_with_backup(), is_sharing_violation(), sync_parent_dir(), WriteResult, WriteStrategy (+22 more)

### Community 84 - "Community 84"
Cohesion: 0.19
Nodes (30): a_cancel_ends_the_goal_and_continue_run_is_a_plain_run(), a_cancel_while_the_approval_is_pending_stops_the_goal(), a_failing_agent_turn_fails_the_goal_with_its_reason(), a_running_goal_resumes_stopped_and_is_never_restarted(), a_verify_command_off_the_allowlist_never_runs(), a_verify_command_that_cannot_finish_in_time_fails_the_goal(), allowed(), an_old_snapshot_without_a_goal_loads() (+22 more)

### Community 85 - "Community 85"
Cohesion: 0.11
Nodes (24): canonicalize(), collect(), matches(), Symbol, bash_json_toml_yaml_and_markdown_symbols(), c_and_cpp_symbols(), go_receiver_qualifies_the_method(), one() (+16 more)

### Community 86 - "Community 86"
Cohesion: 0.09
Nodes (34): Exact, Count, Line, Range, Tail, first(), longest_selector_wins_the_split(), One (+26 more)

### Community 87 - "Community 87"
Cohesion: 0.13
Nodes (27): line_text(), append_lines(), append_lines_enforces_cap_on_new_output(), bytes_of(), capture_cap_at_or_below_leaves_capture_untouched(), capture_cap_keeps_the_tail(), capture_cap_moves_the_unread_cursor_back(), capture_cap_saturates_cursor_when_read_lines_are_evicted() (+19 more)

### Community 88 - "Community 88"
Cohesion: 0.11
Nodes (24): anthropic_lowering_puts_all_results_in_one_user_message(), Text, entries_round_trip_through_json_with_turn_stamps(), Assistant, User, from_records_rejects_invalid_transcripts(), lower_block(), lower_result() (+16 more)

### Community 89 - "Community 89"
Cohesion: 0.08
Nodes (11): command_metadata_is_optional_and_does_not_change_text(), CommandResult, LedgerInfo, only_exited_results_carry_an_exit_code(), ToolCtx, ToolResult, WritePaths, Global (+3 more)

### Community 90 - "Community 90"
Cohesion: 0.11
Nodes (16): JobId, clamp_defaults_and_caps(), clamp_wait(), Config, Event, Exited, Notify, lock() (+8 more)

### Community 91 - "Community 91"
Cohesion: 0.11
Nodes (18): FsError, Ambiguous, BinaryFile, InvalidGlob, InvalidPath, InvalidRoot, Io, NotFound (+10 more)

### Community 92 - "Community 92"
Cohesion: 0.08
Nodes (14): CredentialRef, Env, Store, CredentialResolver, env_reference_round_trips(), EnvCredentialResolver, FakeResolver, Holder (+6 more)

### Community 93 - "Community 93"
Cohesion: 0.08
Nodes (29): ApiChange, cap(), DeliveryBody, Closed, Reply, Request, Event, Blocked (+21 more)

### Community 94 - "Community 94"
Cohesion: 0.12
Nodes (30): FinishReason, Budget, Done, Error, Interrupted, NeedsUser, Refused, Truncated (+22 more)

### Community 95 - "Community 95"
Cohesion: 0.05
Nodes (31): ErrorKind, Ambiguous, Exists, FileNotFound, Io, Loop, MissingTag, NoBlock (+23 more)

### Community 96 - "Community 96"
Cohesion: 0.15
Nodes (22): a_failed_implement_task_can_only_be_discarded(), a_running_task_comes_back_failed_as_interrupted(), a_steer_reaches_the_child_at_its_next_turn(), an_implement_task_without_edits_leaves_nothing_behind(), apply_brings_changes_in_and_undo_takes_them_back(), apply_refuses_when_the_parent_file_changed(), config(), discard_removes_the_workspace() (+14 more)

### Community 97 - "Community 97"
Cohesion: 0.12
Nodes (7): available_monitors(), generate_uuid(), get_monitor_info(), get_scale_factor_for_monitor(), monitor_enum_proc(), refresh_interval_for_device(), WindowsDisplay

### Community 98 - "Community 98"
Cohesion: 0.07
Nodes (33): PLAN.md, README.md, PLAN.md, prototype measurements, mc-frontend application icon, GPUI, mc-frontend, mc-frontend PLAN.md (+25 more)

### Community 99 - "Community 99"
Cohesion: 0.11
Nodes (21): open_minimal_db(), chats_schema_versioning_and_incremental_owner_migration(), checklist_roundtrips_with_its_revision_and_updates_on_later_saves(), checklist_snapshot(), corrupt_stored_checklist_is_a_typed_error(), db_path(), empty_checklist_loads_empty(), pending_prompts_roundtrip_and_corrupt_values_are_typed_errors() (+13 more)

### Community 100 - "Community 100"
Cohesion: 0.06
Nodes (27): Error, AttemptClosed, AttemptStillOpen, Capacity, Frozen, IdempotencyConflict, InvalidField, InvalidId (+19 more)

### Community 101 - "Community 101"
Cohesion: 0.10
Nodes (19): AllowAll, bound(), bound_with_flag(), command_compressor_elision_is_reported_as_truncated(), DEFAULT_TIMEOUT_MS, denial_and_unknown_job_are_not_exit_codes(), DenyCommands, DISPLAY_LINES (+11 more)

### Community 102 - "Community 102"
Cohesion: 0.13
Nodes (22): probe_connection(), probe_saved_provider(), ProbeReport, resolution_attaches_to_the_preview_and_resets_per_section(), adapters_hit_fixed_paths_on_the_same_origin(), auth_model_protocol_and_status_come_from_the_mock(), banner_server(), Captured (+14 more)

### Community 103 - "Community 103"
Cohesion: 0.10
Nodes (19): Activity, Editing, Searching, Subagent, Thinking, cells(), CENTERS, delays_match_the_original_files() (+11 more)

### Community 104 - "Community 104"
Cohesion: 0.15
Nodes (26): apply_total_byte_budget(), BoundedPatch, collect_bounded_patches(), decode_maybe_quoted(), diff_git_matches_entry(), DiffEntry, fetch_bulk_patches(), fetch_single_file_patch() (+18 more)

### Community 105 - "Community 105"
Cohesion: 0.14
Nodes (19): atomic_replace(), COUNTER, invalid_document_is_not_written(), is_sharing_violation(), missing_file_loads_as_empty_document(), next_id(), PATH_LOCKS, readers_never_observe_partial_toml() (+11 more)

### Community 106 - "Community 106"
Cohesion: 0.07
Nodes (30): ALL, ATTEMPT_ID, BRANCH, check(), CHECKS, DIFF_REF, draft(), EVENT_KEY (+22 more)

### Community 108 - "Community 108"
Cohesion: 0.14
Nodes (22): any_mutate(), apply_hashline(), apply_linerange(), apply_ops(), apply_patch_v4a(), apply_replace(), check_tag(), edit_tool() (+14 more)

### Community 109 - "Community 109"
Cohesion: 0.12
Nodes (12): Database, Row, row_to_transcript_row(), empty_filter(), empty_page(), push_in(), push_order_and_limit(), row_to_record() (+4 more)

### Community 110 - "Community 110"
Cohesion: 0.08
Nodes (10): BRAND, ERROR, PENDING, PROMPT, RUNNING, SUCCESS, TerminalGuard, cursor_x_offset() (+2 more)

### Community 111 - "Community 111"
Cohesion: 0.08
Nodes (12): BLUR, EDGE, glass_button(), MARK, paint_blur(), request(), request_reaches_the_renderer_unchanged(), SUPPORTED (+4 more)

### Community 112 - "Community 112"
Cohesion: 0.10
Nodes (8): add_dock_menu(), add_recent_folders(), create_destination_list(), create_shell_link(), DockMenuItem, JumpList, PKEY_TITLE, update_jump_list()

### Community 113 - "Community 113"
Cohesion: 0.10
Nodes (7): check_debug_layer_available(), DirectXDevices, get_adapter(), get_device(), get_dxgi_factory(), try_to_recover_from_device_lost(), report_live_objects()

### Community 114 - "Community 114"
Cohesion: 0.10
Nodes (8): DirectManipulationEventHandler, DirectManipulationEventHandler_Impl, DirectManipulationHandler, float_equals(), GestureKind, None, Pinch, Scroll

### Community 115 - "Community 115"
Cohesion: 0.11
Nodes (11): PLAN_DESCRIPTION, approval_requires_an_exact_command_match(), ApprovedCommands, NETWORK_TOOLS, ToolGrants, Workspace, workspace_registry(), workspace_registry_with() (+3 more)

### Community 116 - "Community 116"
Cohesion: 0.11
Nodes (21): build_matcher(), build_rendered_rows(), build_searcher(), ceil_char_boundary(), DEFAULT_FILES_PER_PAGE, DEFAULT_MATCHES_PER_FILE, DEFAULT_MATCHES_PER_PAGE, execute_search() (+13 more)

### Community 117 - "Community 117"
Cohesion: 0.09
Nodes (5): AgentHost, ChildSpec, ModelSwitch, Bound, sanitize_id()

### Community 118 - "Community 118"
Cohesion: 0.12
Nodes (11): create_depth_stencil_texture_and_view(), create_render_target_and_its_view(), create_resources(), create_swap_chain(), create_swap_chain_for_composition(), DirectComposition, DirectXRendererDevices, DirectXResources (+3 more)

### Community 119 - "Community 119"
Cohesion: 0.12
Nodes (3): DirectXRenderer, DirectXRenderer, FontInfo

### Community 120 - "Community 120"
Cohesion: 0.11
Nodes (21): apply(), fmt_hl1_json(), fmt_hl3_freeform(), fmt_hl3_json(), fmt_lazy(), fmt_multiedit(), fmt_str_replace(), fmt_write() (+13 more)

### Community 121 - "Community 121"
Cohesion: 0.13
Nodes (21): backend_changes_become_one_preview_per_file(), bounded_patch(), bounds_valid_hunks_without_changing_full_counts_or_cutting_unicode(), changed_lines(), ChangedFile, ChangedLines, edit(), from_backend() (+13 more)

### Community 122 - "Community 122"
Cohesion: 0.11
Nodes (8): AnthropicProvider, Caps, CountTokensFuture, ModelId, OpenAiCompatibleProvider, OpenAiResponsesProvider, Provider, OllamaProvider

### Community 123 - "Community 123"
Cohesion: 0.09
Nodes (21): ChecklistItem, item_renders_id_glyph_and_title(), TaskRef, apply_update(), ChildOutcome, Failed, Succeeded, Op (+13 more)

### Community 124 - "Community 124"
Cohesion: 0.12
Nodes (16): CELL, density(), dot_at(), dot_strength_stays_in_range_and_moves_smoothly(), DotField, Frame, FRAME, FREQUENCY (+8 more)

### Community 125 - "Community 125"
Cohesion: 0.09
Nodes (22): Loc, After, AfterBlock, Before, Block, Eof, Range, Op (+14 more)

### Community 126 - "Community 126"
Cohesion: 0.12
Nodes (29): bare_kind(), BareKind, Elision, ReadRow, Text, Class, Bare, Begin (+21 more)

### Community 127 - "Community 127"
Cohesion: 0.10
Nodes (4): register_app_user_model_id(), ResponseCallback, SystemNotificationState, toast_document()

### Community 128 - "Community 128"
Cohesion: 0.21
Nodes (5): file_name(), bind_keys(), App, main(), shutdown_all()

### Community 129 - "Community 129"
Cohesion: 0.10
Nodes (11): GENERATED_HEADER_MAX_BYTES, GeneratedConfig, GeneratedDetector, GeneratedReason, ContentMarker, Glob, Lockfile, LOCKFILE_NAMES (+3 more)

### Community 130 - "Community 130"
Cohesion: 0.12
Nodes (23): anthropic_encodes_image_as_base64_source_block(), anthropic_request(), anthropic_request_golden(), cache_control(), CacheBreakpoint, CacheScope, Message, System (+15 more)

### Community 131 - "Community 131"
Cohesion: 0.12
Nodes (19): encode_powershell(), encoded_command_roundtrip_contains_prelude_and_body(), find_on_path(), invocation(), invocation_uses_dash_c_for_sh(), invocation_uses_encoded_command_on_windows(), powershell_script(), resolve_finds_a_shell() (+11 more)

### Community 132 - "Community 132"
Cohesion: 0.10
Nodes (20): from_action(), from_kind(), from_report(), restore(), select(), to_conflict(), to_undo_change(), UndoConflict (+12 more)

### Community 133 - "Community 133"
Cohesion: 0.13
Nodes (17): conflicts(), dependencies(), DoneOnDrop, exclusive_orders_against_everything(), Job, Outcome, Done, Interrupted (+9 more)

### Community 134 - "Community 134"
Cohesion: 0.23
Nodes (23): a_pending_question_is_restored_and_its_answer_continues_the_work(), a_restored_approval_goes_stale_when_another_run_starts(), a_restored_approval_runs_the_command_once_when_allowed(), a_restored_approval_that_is_denied_never_runs(), a_restored_question_goes_stale_when_another_run_starts_and_its_prompt_is_requeued(), an_unanswered_prompt_survives_a_second_restart(), approval(), ask_call() (+15 more)

### Community 136 - "Community 136"
Cohesion: 0.11
Nodes (5): ClusterAnalyzer<'t>, is_color_glyph(), slice_from_nullable(), test_cluster_map(), TextRenderer_Impl

### Community 137 - "Community 137"
Cohesion: 0.17
Nodes (3): DirectWriteState, DirectWriteTextSystem, FontInfo

### Community 138 - "Community 138"
Cohesion: 0.14
Nodes (13): DEFAULT_WAIT, MAX_CAPTURE_BYTES, MAX_LIVE_JOBS, MAX_WAIT, Assembler, MAX_PARTIAL, Output, OutputLine (+5 more)

### Community 139 - "Community 139"
Cohesion: 0.25
Nodes (21): captured_output_is_capped_and_keeps_the_tail(), command_runs_in_the_given_cwd(), dropping_the_session_kills_a_sleeper(), echo_and_exit_zero(), environment_is_scrubbed(), exit_codes_propagate(), expect_running(), finished() (+13 more)

### Community 140 - "Community 140"
Cohesion: 0.12
Nodes (18): block_text(), compatible_content(), ContentBlock, Image, Opaque, Text, ToolUse, OpaqueBlock (+10 more)

### Community 141 - "Community 141"
Cohesion: 0.08
Nodes (25): name, runs-on, steps, env, CARGO_TERM_COLOR, jobs, deny, test (+17 more)

### Community 142 - "Community 142"
Cohesion: 0.11
Nodes (12): command_help(), COMMANDS, mentions_resolve_inside_the_workspace(), prepare_prompt(), suggestions(), handle_key(), run_tui(), TuiOutcome (+4 more)

### Community 143 - "Community 143"
Cohesion: 0.12
Nodes (16): RestoredTotals, cache_stats_handle_zero_input_and_accumulate(), CacheMissCause, HistoryEdited, ModelSwitched, ToolDefinitionsChanged, TtlExpired, Unknown (+8 more)

### Community 144 - "Community 144"
Cohesion: 0.14
Nodes (19): AttachmentError, File, FileTooLarge, ImageTooLarge, MalformedImage, TooManyImages, TotalTooLarge, Unsupported (+11 more)

### Community 145 - "Community 145"
Cohesion: 0.19
Nodes (23): does_not_redact_normal_code(), does_not_redact_short_or_placeholder_values(), find_aws(), find_github(), find_high_entropy(), find_jwt(), find_pem(), find_sk() (+15 more)

### Community 146 - "Community 146"
Cohesion: 0.15
Nodes (12): cost(), lifetime_cost(), lifetime_cost_matches_plan_table(), LifetimeCost, ModelPrice, ModelSpec, parse_registry_toml(), PricePerMillionTokens (+4 more)

### Community 147 - "Community 147"
Cohesion: 0.15
Nodes (18): atomic_write_leaves_no_temp_files_and_preserves_permissions(), atomic_write_respects_create_parents_false_and_readonly(), detects_generated_files_by_markers_lockfiles_and_globs(), encodings_bom_binary_and_size_limit(), external_change_detection_handles_unchanged_same_size_modified_and_deleted(), is_windows_symlink_privilege_err(), path_policy_normalises_relative_and_inside_absolute(), protected_paths_refuse_writes_with_reason_and_allow_reads() (+10 more)

### Community 148 - "Community 148"
Cohesion: 0.15
Nodes (15): Tool, decode_ollama_line(), decode_omits_usage_when_counts_are_absent(), decode_text_usage_and_stop(), decode_tool_call_and_invalid_line(), http_error_is_status_not_a_decoded_event(), length_stop_is_max_tokens(), ollama_stop() (+7 more)

### Community 149 - "Community 149"
Cohesion: 0.28
Nodes (19): an_answer_returns_one_line_and_clears_the_wait(), ask(), ask_result(), cancel_while_waiting_resolves_the_question_and_a_late_answer_is_stale(), done(), Harness, harness(), invalid_answers_stay_pending_until_a_valid_one_arrives() (+11 more)

### Community 150 - "Community 150"
Cohesion: 0.19
Nodes (16): at_most_four_tasks_run_at_once(), cancel_a_running_task_is_idempotent(), done(), explore_task_streams_rows_and_reports(), finished(), Harness, harness(), is_transition() (+8 more)

### Community 151 - "Community 151"
Cohesion: 0.16
Nodes (11): cl100k_counts_non_empty_text(), claude_estimator_applies_multiplier(), ClaudeContentKind, Code, Json, Prose, ClaudeEstimator, ClaudeMultipliers (+3 more)

### Community 152 - "Community 152"
Cohesion: 0.12
Nodes (10): byte_index_at_char(), finish_reason_label(), summarize_detail(), ToolRow, ToolStatus, Error, Ok, Running (+2 more)

### Community 153 - "Community 153"
Cohesion: 0.20
Nodes (11): create_blend_state(), create_blend_state_for_subpixel_rendering(), create_buffer(), create_buffer_view(), create_depth_stencil_state(), create_fragment_shader(), create_opaque_blend_state(), create_vertex_shader() (+3 more)

### Community 154 - "Community 154"
Cohesion: 0.19
Nodes (24): mc-agent, mc-attach, mc-changes, mc-checklist, mc-cli, mc-core, mc-db, mc-edit (+16 more)

### Community 155 - "Community 155"
Cohesion: 0.18
Nodes (7): ChangeLog, UncommittedChange, lock(), prepare_write(), PreparedWrite, record_edit(), record_write()

### Community 156 - "Community 156"
Cohesion: 0.19
Nodes (6): aged(), change(), chats(), long_chat(), Mock, parser_changes()

### Community 157 - "Community 157"
Cohesion: 0.18
Nodes (15): default_tag(), search(), search_with_tags(), basic_folding_and_edit_ready_output(), binary_files_skipped_and_zero_match_counts(), context_mode_markers_and_seen_lines(), custom_tag_provider_closure_supplies_tags(), file_cap_20_per_page_and_pagination() (+7 more)

### Community 158 - "Community 158"
Cohesion: 0.24
Nodes (16): a_queued_file_that_disappears_is_rejected_when_it_would_start(), a_second_attachment_run_is_busy_until_the_first_finishes(), done(), Harness, harness(), image_attachment_reaches_the_request_as_an_image_block(), image_file_reference_is_resolved_through_workspace_policy(), invalid_attachment_is_rejected_at_queue_time_and_nothing_is_queued() (+8 more)

### Community 159 - "Community 159"
Cohesion: 0.11
Nodes (6): DEFAULT_VSYNC_INTERVAL, get_dwm_interval(), QPC_TICKS_PER_SECOND, retrieve_duration(), VSYNC_INTERVAL_THRESHOLD, VSyncProvider

### Community 160 - "Community 160"
Cohesion: 0.23
Nodes (20): apply_windows(), cascade(), Delta, Add, None, Remove, exact(), from_text() (+12 more)

### Community 161 - "Community 161"
Cohesion: 0.13
Nodes (16): bundled_catalog_keeps_missing_fields_unknown(), Catalog, CatalogModel, lookup(), model_spec(), ModelOrigin, Catalog, CatalogAndOverride (+8 more)

### Community 162 - "Community 162"
Cohesion: 0.13
Nodes (19): bad_hex_is_a_typed_error(), change(), ChangeKindRecord, Added, Deleted, Modified, Renamed, ChangeRecordError (+11 more)

### Community 163 - "Community 163"
Cohesion: 0.09
Nodes (17): GoalError, Busy, Closed, EmptyGoal, EmptyVerify, GoalTooLong, InvalidBudget, NoBudget (+9 more)

### Community 164 - "Community 164"
Cohesion: 0.14
Nodes (21): collapse_duplicates(), collapses_only_adjacent_duplicates(), count_lines(), cr_keeps_crlf_lines(), cr_keeps_final_state_and_drops_spinners(), HEAD_LINES, head_tail(), head_tail_inserts_handle() (+13 more)

### Community 165 - "Community 165"
Cohesion: 0.11
Nodes (6): BACKDROP_BLUR_MARK, BackdropParams, BackdropPipeline, SMALL_FORMAT, Target, Targets

### Community 166 - "Community 166"
Cohesion: 0.20
Nodes (13): assert_outline_partition(), bash_works(), c_and_cpp_work(), crlf_and_empty_inputs_behave_cleanly(), go_works(), javascript_works(), json_works(), markdown_works() (+5 more)

### Community 167 - "Community 167"
Cohesion: 0.18
Nodes (3): AgentHandle, Control, Inner

### Community 168 - "Community 168"
Cohesion: 0.10
Nodes (13): Status, .ALL, Blocked, Done, InProgress, Pending, plan_glyph(), ChecklistEdit (+5 more)

### Community 169 - "Community 169"
Cohesion: 0.17
Nodes (14): anthropic_count_tokens_endpoint(), anthropic_count_tokens_fixture_uses_count_endpoint_payload(), anthropic_count_tokens_request(), checked(), decode_anthropic_count_tokens(), LlmError, Http, IncompleteSse (+6 more)

### Community 170 - "Community 170"
Cohesion: 0.30
Nodes (9): inspect_diff(), does_not_mutate_refs_checkout_or_index_and_ignores_repo_diff_config(), enforces_content_limits_preserving_full_counts_and_utf8_boundaries(), handles_binary_files_added_modified_and_deleted(), handles_paths_with_spaces_leading_dash_and_renames(), inspects_immutable_commits_and_typed_revision_metadata(), isolates_giant_text_file_without_starving_other_files(), rejects_invalid_refs_non_commits_and_invalid_repos() (+1 more)

### Community 171 - "Community 171"
Cohesion: 0.12
Nodes (11): InvalidDocument, disabled_fetch_does_not_call_the_fetcher(), enabled_fetch_writes_the_cache(), explicit_tokenizer_is_kept_when_unsupported(), extra_cost_fields_are_not_copied_into_prices(), FetchPolicy, invalid_catalog_values_are_errors(), Known<f64> (+3 more)

### Community 172 - "Community 172"
Cohesion: 0.15
Nodes (15): bom_is_stripped_and_restored(), character_bom_on_str(), empty_and_single_newline(), Eol, Crlf, Lf, Mixed, invalid_utf8() (+7 more)

### Community 173 - "Community 173"
Cohesion: 0.14
Nodes (16): is_backdrop_blur(), DirectXRenderPipelines, RawShaderBytes<'t>, ShaderModule, Backdrop, MonochromeSprite, OpaqueQuad, PathTile (+8 more)

### Community 174 - "Community 174"
Cohesion: 0.13
Nodes (7): Script, Step, Delay, Event, Fail, Hang, read()

### Community 175 - "Community 175"
Cohesion: 0.17
Nodes (11): a_denied_command_does_not_run(), a_scripted_session_streams_asks_edits_stops_and_shuts_down(), App, drive(), outcome(), run_until_finished(), runtime(), scripted_folder() (+3 more)

### Community 176 - "Community 176"
Cohesion: 0.21
Nodes (18): canonicalise_root(), dangling_symlink_escapes(), ensure_regular_file(), has_prefix(), is_within_root(), matches_path_suffix(), MAX_SYMLINK_DEPTH, normalize_suffix_query() (+10 more)

### Community 177 - "Community 177"
Cohesion: 0.12
Nodes (12): EndpointForm, ApiRoot, Exact, ProtocolAdapter, AnthropicMessages, CustomCompatible, Ollama, OpenAiChatCompletions (+4 more)

### Community 178 - "Community 178"
Cohesion: 0.18
Nodes (17): ChecklistError, BadTransition, Closed, DuplicateItem, EmptyTitle, InvalidArgs, MissingBlocker, MissingEvidence (+9 more)

### Community 179 - "Community 179"
Cohesion: 0.19
Nodes (15): format_elapsed(), format_header(), generic_unknown_command_passes_through(), header_formats(), record(), report_totals_match_steps(), RunStatus, Exited (+7 more)

### Community 180 - "Community 180"
Cohesion: 0.14
Nodes (6): Clock, Inbox, ManualClock, Shared, SystemClock, TaskEntry

### Community 181 - "Community 181"
Cohesion: 0.21
Nodes (18): undo_changes(), UndoneAction, Deleted, Recreated, RenamedBack, Restored, preflight_reports_all_conflicts_before_mutating_any_file(), rejects_malformed_changes_and_snapshot_hash_mismatches() (+10 more)

### Community 182 - "Community 182"
Cohesion: 0.23
Nodes (6): DirectXGlobalElements, PipelineState<T>, set_pipeline_state(), StructuredBuffer, update_batch_start(), update_buffer()

### Community 183 - "Community 183"
Cohesion: 0.16
Nodes (13): bound(), count_lines(), header_token(), PatchBody, project_patch(), quote(), strip_dangling_minus_header(), unified() (+5 more)

### Community 184 - "Community 184"
Cohesion: 0.24
Nodes (15): MediaCaps, validate(), caps(), file_paths_obey_the_workspace_policy(), image_count_limit_names_actual_and_limit(), inline_image_is_sniffed_and_base64_encoded(), missing_vision_capability_is_refused_before_reading_files(), per_file_limit_names_actual_and_limit() (+7 more)

### Community 185 - "Community 185"
Cohesion: 0.18
Nodes (9): formats(), h2(), lines(), main(), one(), chat(), list_models(), _load() (+1 more)

### Community 186 - "Community 186"
Cohesion: 0.11
Nodes (16): GoalState, BudgetExhausted, Failed, NoProgress, Passed, Running, Stopped, GoalStopReason (+8 more)

### Community 187 - "Community 187"
Cohesion: 0.19
Nodes (16): be32(), extension_is_ignored_and_truncated_headers_are_typed_errors(), GIF_MAGIC, GIF_MAGIC_89, ImageInfo, jpeg_dimensions(), JPEG_MAGIC, le24() (+8 more)

### Community 188 - "Community 188"
Cohesion: 0.15
Nodes (13): Error, BadTransition, DuplicateItem, InvalidJournal, MissingBlocker, MissingEvidence, OrderLength, StaleRevision (+5 more)

### Community 189 - "Community 189"
Cohesion: 0.18
Nodes (13): build_ops(), patch_text(), reference(), ROp, Delete, Insert, Replace, Seed (+5 more)

### Community 190 - "Community 190"
Cohesion: 0.18
Nodes (10): a_small_window_limits_the_width_without_forgetting_it(), DEFAULT_WIDTH, dragging_far_left_hides_and_dragging_back_shows(), dragging_resizes_within_limits(), fit(), HIDE_BELOW, MAX_WIDTH, MIN_PAGE_WIDTH (+2 more)

### Community 191 - "Community 191"
Cohesion: 0.25
Nodes (12): review_commits(), DiffReview, PatchTruncationReason, MaxBytesPerFile, MaxLinesPerFile, MaxTotalPatchBytes, ReviewedFile, ReviewLimits (+4 more)

### Community 192 - "Community 192"
Cohesion: 0.21
Nodes (3): AnyMatchSink, FileMatchSink<'a>, strip_eol()

### Community 193 - "Community 193"
Cohesion: 0.15
Nodes (12): COLLAPSE_IMPORT_THRESHOLD, compute_elided_ranges(), empty_outline(), Event, ImportRun, QuietElide, ShowLine, format_footer_ranges() (+4 more)

### Community 194 - "Community 194"
Cohesion: 0.20
Nodes (4): Broker, Config, Stats, ThreadView

### Community 195 - "Community 195"
Cohesion: 0.23
Nodes (14): child_index(), collect(), finish(), format_size(), insert(), list_directory(), ListMode, All (+6 more)

### Community 196 - "Community 196"
Cohesion: 0.17
Nodes (7): font_face_to_font(), font_style_from_dwrite(), font_style_to_dwrite(), get_font_names_from_collection(), get_name(), TextRenderer, TextRendererWrapper

### Community 197 - "Community 197"
Cohesion: 0.28
Nodes (13): Kind, Global, Plain, Read, Write, a_tool_that_declares_nothing_is_exclusive(), exclusive_calls_run_alone_in_message_order(), Log (+5 more)

### Community 198 - "Community 198"
Cohesion: 0.21
Nodes (11): Command, Empty, Help, History, Prompt, Quit, Unknown, keeps_history_and_stops_at_quit() (+3 more)

### Community 199 - "Community 199"
Cohesion: 0.14
Nodes (10): Error, BadCwd, BadNotify, EmptyCommand, Io, KillTimeout, Pty, ShellNotFound (+2 more)

### Community 200 - "Community 200"
Cohesion: 0.17
Nodes (8): find_merge_base(), format_args(), inspect(), read_commit_metadata(), resolve_repo_root(), run_git_bytes(), validate_limits(), CommitOid

### Community 201 - "Community 201"
Cohesion: 0.19
Nodes (7): BoomFetcher, Fetch, CatalogFetcher, ensure_catalog_size(), fetch_size_limit_is_enforced(), ReqwestFetcher, StaticFetcher

### Community 202 - "Community 202"
Cohesion: 0.30
Nodes (9): build_glob_set(), dedup_paths(), expand_glob_pattern(), glob_dir_prefix(), has_glob_meta(), PathPlan, resolve_against_root(), strip_dot_slash() (+1 more)

### Community 203 - "Community 203"
Cohesion: 0.17
Nodes (15): ACP Agent, Discovery Index, Headless JSONL, L17 Discoverable, Not Loaded, Milestone M3, Milestone M5, MCP Client, Plan Mode (+7 more)

### Community 204 - "Community 204"
Cohesion: 0.29
Nodes (10): Args, args(), emit(), event_json(), exit_code(), jsonl_tool_result_carries_typed_command_metadata(), main(), println_if_json() (+2 more)

### Community 205 - "Community 205"
Cohesion: 0.14
Nodes (12): RefRole, Base, Head, Result, ReviewError, GitCommand, InvalidLimits, InvalidRef (+4 more)

### Community 206 - "Community 206"
Cohesion: 0.33
Nodes (12): plural(), RenderedFile, F, file_basename(), fold_dir(), format_files_tree(), format_search_tree(), insert_path() (+4 more)

### Community 207 - "Community 207"
Cohesion: 0.31
Nodes (7): dots(), frame_geometry(), layout(), main(), pad(), png(), svg()

### Community 209 - "Community 209"
Cohesion: 0.21
Nodes (4): TiktokenEncoding, Cl100kBase, O200kBase, TiktokenTokenizer

### Community 210 - "Community 210"
Cohesion: 0.28
Nodes (8): ALLOWLIST, child_env(), env_key(), env_map(), parent(), scrub_drops_secrets_and_forces_hygiene(), tty_term_is_a_terminal_name(), windows_allowlist_is_case_insensitive()

### Community 211 - "Community 211"
Cohesion: 0.17
Nodes (10): GoalBudgetKind, Iterations, Tokens, Turns, Usd, WallTime, Verdict, Continue (+2 more)

### Community 212 - "Community 212"
Cohesion: 0.19
Nodes (8): SearchError, InvalidGlob, InvalidOption, InvalidPattern, PathNotFound, parse_empty_and_all_flags(), parse_usize_opt(), map_search()

### Community 213 - "Community 213"
Cohesion: 0.24
Nodes (3): ignores_zero_and_swaps_inverted_ends(), merges_overlaps_and_adjacent_runs(), SeenSet

### Community 215 - "Community 215"
Cohesion: 0.29
Nodes (8): chat_endpoint(), chat_endpoint_appends_path_only_to_v1_bases(), default_provider_factory(), opencode_provider(), provider(), provider_with(), ProviderFactory, registry_provider_factory()

### Community 216 - "Community 216"
Cohesion: 0.45
Nodes (9): block_end(), enclosing_chain(), find_outermost_starting_on(), is_document_wrapper(), is_leading_trivia(), is_plain_comment(), is_same_line_leaf(), resolve_trivia_attached_end() (+1 more)

### Community 217 - "Community 217"
Cohesion: 0.29
Nodes (4): ProjectStoreError, Failed, RevisionConflict, ProjectGrants

### Community 218 - "Community 218"
Cohesion: 0.18
Nodes (10): ANSI_PROGRESS, CARGO_BUILD_NOISE, CARGO_TEST_FAIL, JEST_FAIL, NEXTEST_FAIL, NORMAL_CODE, NPM_INSTALL, PYTEST_FAIL (+2 more)

### Community 220 - "Community 220"
Cohesion: 0.20
Nodes (9): FileRefError, Binary, Escape, InvalidPath, InvalidRoot, Io, NotFound, NotRegularFile (+1 more)

### Community 221 - "Community 221"
Cohesion: 0.24
Nodes (4): lark_grammar_matches_appendix_a(), PLAN, plan(), templates_match_appendix_c()

### Community 223 - "Community 223"
Cohesion: 0.31
Nodes (7): CANDIDATE_VKEYS, generate_key_char(), get_key_from_vkey(), get_keystroke_key(), get_shifted_key(), need_to_convert_to_shifted_key(), test_keyboard_mapper()

### Community 225 - "Community 225"
Cohesion: 0.39
Nodes (7): compile_shader_for_module(), compile_shader_impl(), compile_shaders(), find_fxc_compiler(), find_latest_windows_sdk_binary(), generate_rust_binding(), main()

### Community 226 - "Community 226"
Cohesion: 0.50
Nodes (8): registry_from_catalog(), builds_the_selected_model_from_the_bundled_catalog(), credentials(), effective(), host_config_from_catalog_is_one_call(), overrides_custom_providers_and_max_tokens_flow_through(), unknown_and_ambiguous_selections_are_typed_errors(), values_that_do_not_fit_are_rejected_not_truncated()

### Community 227 - "Community 227"
Cohesion: 0.28
Nodes (8): CredentialStatus, Configured, Failed, Missing, StoreUnavailable, CredentialSource, Env, Store

### Community 228 - "Community 228"
Cohesion: 0.22
Nodes (8): rank(), SecretKind, AwsKey, GitHubToken, HighEntropy, Jwt, PemKey, SkKey

### Community 229 - "Community 229"
Cohesion: 0.22
Nodes (8): Result, TokenError, InvalidRegistry, Io, Json, TomlParse, UnknownModel, UnsupportedTokenizer

### Community 230 - "Community 230"
Cohesion: 0.31
Nodes (4): tokenizer_kind_builds_working_tokenizers(), TokenizerKind, Claude, Tiktoken

### Community 231 - "Community 231"
Cohesion: 0.42
Nodes (7): ACCENT, BORDER, ERROR, MUTED, SUCCESS, TEXT, WARNING

### Community 233 - "Community 233"
Cohesion: 0.29
Nodes (4): DelayedStatus, KEEP_FOR, SHOW_AFTER, shows_late_and_stays_a_while()

### Community 234 - "Community 234"
Cohesion: 0.25
Nodes (8): St, Body, Done, Ended, Section, Skip, SkipSection, Top

### Community 235 - "Community 235"
Cohesion: 0.25
Nodes (8): RawEntry, FileChangeKind, Added, Copied, Deleted, Modified, Renamed, TypeChanged

### Community 236 - "Community 236"
Cohesion: 0.25
Nodes (7): Step, Collapse, Compress, HeadTail, NormalizeCr, Redact, StripAnsi

### Community 238 - "Community 238"
Cohesion: 0.25
Nodes (8): Approval Classifier, Cache-Aware Masking, Model-Callable Checkpoint/Rewind, Goal Mode, L16 Mask, Don't Summarise, L19 Deterministic Safety First, Models Last, L20 The Runtime Ends Loops, Not the Model, Milestone M6

### Community 239 - "Community 239"
Cohesion: 0.25
Nodes (8): Checkpoints with Shell Side Effects, Hooks v1, Interception Layer, L18 Interception Before Invention, Milestone M2, Protected Paths and Rules, run v2 Exec Sessions, Secrets Redaction

### Community 242 - "Community 242"
Cohesion: 0.33
Nodes (6): TargetState, Current, NoText, Stale, Unknown, Unresolved

### Community 245 - "Community 245"
Cohesion: 0.33
Nodes (6): L14 The Bill Is Startup Tax × Turns, L21 Storage Is a Cost Too, Milestone M0, Rust Stack, Startup Tax Metric, Storage and Footprint

### Community 246 - "Community 246"
Cohesion: 0.33
Nodes (6): mc-agent crate, mc-app crate, mc-llm crate, Provider trait, Runaway Guard, task tool

### Community 250 - "Community 250"
Cohesion: 0.40
Nodes (5): PlannedStep, DeleteAdded, RecreateDeleted, RestoreModified, RestoreRenamed

### Community 252 - "Community 252"
Cohesion: 0.40
Nodes (5): AGENTS.md Instruction Files, ask Tool, Batched Read Targets, Environment Hygiene, Milestone M1

### Community 253 - "Community 253"
Cohesion: 0.40
Nodes (5): browser Tool, DAP debug Tool, Milestone M8, Plugin Install, Windows Sandbox Tier 2 Evaluation

### Community 255 - "Community 255"
Cohesion: 0.50
Nodes (4): Custom and Parallel Subagents, Milestone M7, Orientation Map and Semantic Search, /review Subagent

### Community 256 - "Community 256"
Cohesion: 0.67
Nodes (3): mc-frontend RESEARCH.md, syntect, tree-sitter

## Knowledge Gaps
- **1033 isolated node(s):** `File`, `Image`, `ImageBytes`, `Text`, `Blocks` (+1028 more)
  These have ≤1 connection - possible missing edges or undocumented components. (Counts symbols only; 2447 node(s) total have ≤1 connection when file, concept and rationale nodes are included.)
- **36 thin communities (<3 nodes) omitted from report** — run `graphify query` to explore isolated nodes.

## Suggested Questions
_Questions this graph is uniquely positioned to answer:_

- **Why does `Path` connect `Community 1` to `Community 0`, `Community 4`, `Community 132`, `Community 134`, `Community 7`, `Community 6`, `Community 139`, `Community 13`, `Community 14`, `Community 15`, `Community 144`, `Community 18`, `Community 147`, `Community 146`, `Community 25`, `Community 27`, `Community 28`, `Community 29`, `Community 30`, `Community 31`, `Community 32`, `Community 157`, `Community 166`, `Community 38`, `Community 170`, `Community 43`, `Community 46`, `Community 47`, `Community 176`, `Community 49`, `Community 50`, `Community 181`, `Community 56`, `Community 191`, `Community 65`, `Community 195`, `Community 68`, `Community 202`, `Community 80`, `Community 82`, `Community 83`, `Community 84`, `Community 87`, `Community 94`, `Community 96`, `Community 225`, `Community 101`, `Community 104`, `Community 105`, `Community 109`, `Community 115`, `Community 116`?**
  _High betweenness centrality (0.074) - this node is a cross-community bridge._
- **Are the 15 inferred relationships involving `PathKey` (e.g. with `run()` and `.current_tag()`) actually correct?**
  _`PathKey` has 15 INFERRED edges - model-reasoned connections that need verification._
- **What connects `File`, `Image`, `ImageBytes` to the rest of the system?**
  _1033 weakly-connected nodes found - possible documentation gaps or missing edges._
- **Should `Community 0` be split into smaller, more focused modules?**
  _Cohesion score 0.03567574430267251 - nodes in this community are weakly interconnected._
- **Why does `Value` connect `Community 140` to `Community 1`, `Community 130`, `Community 3`, `Community 133`, `Community 10`, `Community 12`, `Community 16`, `Community 148`, `Community 21`, `Community 26`, `Community 155`, `Community 29`, `Community 32`, `Community 36`, `Community 169`, `Community 45`, `Community 178`, `Community 189`, `Community 64`, `Community 66`, `Community 72`, `Community 73`, `Community 74`, `Community 204`, `Community 81`, `Community 88`, `Community 89`, `Community 224`, `Community 101`, `Community 109`, `Community 115`, `Community 248`?**
  _High betweenness centrality (0.045) - this node is a cross-community bridge._
- **Are the 120 inferred relationships involving `Value` (e.g. with `agent.rs` and `parse_args()`) actually correct?**
  _`Value` has 120 INFERRED edges - model-reasoned connections that need verification._
- **Should `Community 1` be split into smaller, more focused modules?**
  _Cohesion score 0.025499796001631988 - nodes in this community are weakly interconnected._