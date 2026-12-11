// tests/suite.rs --- the integration tests that share one executable.

//! Most files of `tests/` are modules of this one test target, so the
//! sweep links one executable for them and not one each. A file here is
//! unchanged: it is loaded by `#[path]`, its helpers resolve as they did
//! (`mod common;`, `#[path = "common/iso.rs"] mod iso;`), a crate-level
//! `#![cfg(...)]` gates its module, and its tests are named
//! `FILE::NAME`. Run one file with `cargo test --test suite FILE::`.
//!
//! A file that needs a process of its own, or that a script or a
//! workflow selects with `--test FILE`, is a `[[test]]` in `Cargo.toml`
//! instead, with its reason. Every `tests/*.rs` is in exactly one of the
//! two lists (`tests/gate_script_acceptance.rs` holds that), so a new
//! test file adds one line here, in order.
//!
//! What a module of this target shares with the others, and a target of
//! its own does not: the process, so the parse workers' host and its
//! memory total, every library static, and libtest's threads. A row that
//! measures its own process, sets process-wide state, or runs
//! `current_exe()` again by a test's bare name belongs in `Cargo.toml`.

// Each file includes the helpers it needs, so one helper file is loaded
// by many modules here.
#![allow(clippy::duplicate_mod)]

/// `crate::iso`, as the files name it. Each was its own crate root and
/// reaches its `iso` include through `crate::`; `iso::roots` is a pure
/// function of the build environment, so this copy answers as theirs do.
#[path = "common/iso.rs"]
mod iso;

// Seven files put `iso` at their crate root with `use common::iso;` and
// name it `crate::iso`. Here `crate::iso` is the module above, so that
// import is unused in them, and the lint is allowed on those seven
// modules alone rather than the files edited.

#[path = "auto_indent_acceptance.rs"]
mod auto_indent_acceptance;
#[path = "auto_indent_crdt_acceptance.rs"]
mod auto_indent_crdt_acceptance;
#[path = "auto_pair_acceptance.rs"]
mod auto_pair_acceptance;
#[path = "auto_pair_crdt_acceptance.rs"]
mod auto_pair_crdt_acceptance;
#[path = "autosave_acceptance.rs"]
mod autosave_acceptance;
#[path = "autosave_periodic_acceptance.rs"]
mod autosave_periodic_acceptance;
#[path = "autosave_quit_acceptance.rs"]
mod autosave_quit_acceptance;
#[path = "bottom_panel_stage1_acceptance.rs"]
mod bottom_panel_stage1_acceptance;
#[path = "bottom_panel_stage2a_acceptance.rs"]
mod bottom_panel_stage2a_acceptance;
#[path = "bottom_panel_stage2b_daemon_acceptance.rs"]
mod bottom_panel_stage2b_daemon_acceptance;
#[path = "bottom_panel_stage2b_gpu_acceptance.rs"]
mod bottom_panel_stage2b_gpu_acceptance;
#[path = "bottom_panel_stage2b_protocol_acceptance.rs"]
mod bottom_panel_stage2b_protocol_acceptance;
#[path = "buffer_list_acceptance.rs"]
mod buffer_list_acceptance;
#[path = "comment_toggle_acceptance.rs"]
mod comment_toggle_acceptance;
#[path = "compile_mode_acceptance.rs"]
mod compile_mode_acceptance;
#[path = "compile_mode_crdt_acceptance.rs"]
mod compile_mode_crdt_acceptance;
#[path = "completion_popup_acceptance.rs"]
mod completion_popup_acceptance;
#[path = "config_registry_acceptance.rs"]
mod config_registry_acceptance;
#[path = "cua_region_acceptance.rs"]
mod cua_region_acceptance;
#[path = "daemon_write_consistency.rs"]
mod daemon_write_consistency;
#[path = "desktop_acceptance.rs"]
mod desktop_acceptance;
#[path = "destination_capture_acceptance.rs"]
mod destination_capture_acceptance;
#[path = "diagnostics_panel_acceptance.rs"]
mod diagnostics_panel_acceptance;
#[path = "discovery_acceptance.rs"]
mod discovery_acceptance;
#[path = "discovery_stage2_acceptance.rs"]
mod discovery_stage2_acceptance;
#[path = "e10_editor_drop_ends_workers_acceptance.rs"]
mod e10_editor_drop_ends_workers_acceptance;
#[path = "e10_restore_acceptance.rs"]
mod e10_restore_acceptance;
#[path = "e10_review1_probes.rs"]
mod e10_review1_probes;
#[path = "e10a_1_completion_edit_acceptance.rs"]
mod e10a_1_completion_edit_acceptance;
#[path = "e10a_2_panic_location_acceptance.rs"]
mod e10a_2_panic_location_acceptance;
#[path = "e10a_3_edit_keeps_place_acceptance.rs"]
mod e10a_3_edit_keeps_place_acceptance;
#[path = "e10a_4_trigger_over_popup_acceptance.rs"]
mod e10a_4_trigger_over_popup_acceptance;
#[path = "e10a_537_shifted_chord_acceptance.rs"]
mod e10a_537_shifted_chord_acceptance;
#[path = "e10a_5_terminal_start_acceptance.rs"]
mod e10a_5_terminal_start_acceptance;
#[path = "e10a_6_panel_close_focus_acceptance.rs"]
mod e10a_6_panel_close_focus_acceptance;
#[path = "e10a_7_error_echo_acceptance.rs"]
mod e10a_7_error_echo_acceptance;
#[path = "e10a_8_cli_saved_place_acceptance.rs"]
mod e10a_8_cli_saved_place_acceptance;
#[path = "e10aa_moved_selection_acceptance.rs"]
mod e10aa_moved_selection_acceptance;
#[path = "e10b_review1_probes.rs"]
mod e10b_review1_probes;
#[path = "e10c_review1_measure.rs"]
mod e10c_review1_measure;
#[path = "e10c_review1_probes.rs"]
mod e10c_review1_probes;
#[path = "e10d_review1_probes.rs"]
mod e10d_review1_probes;
#[path = "e10g_review1_probes.rs"]
mod e10g_review1_probes;
#[path = "e10g_theme_acceptance.rs"]
mod e10g_theme_acceptance;
#[path = "e10h_worktree_builds_acceptance.rs"]
mod e10h_worktree_builds_acceptance;
#[path = "e10k_completion_window_acceptance.rs"]
mod e10k_completion_window_acceptance;
#[path = "e10k_replica_reads_acceptance.rs"]
mod e10k_replica_reads_acceptance;
#[path = "e10l_review1_probes.rs"]
mod e10l_review1_probes;
#[path = "e10o_review2_probes.rs"]
mod e10o_review2_probes;
#[path = "e10r_attach_routes.rs"]
mod e10r_attach_routes;
#[path = "e10r_frontend_write_bound.rs"]
mod e10r_frontend_write_bound;
#[path = "e10t_gpu_window_settles.rs"]
mod e10t_gpu_window_settles;
#[path = "e10v_1_publish_version_acceptance.rs"]
mod e10v_1_publish_version_acceptance;
#[path = "e10v_2_restart_bound_acceptance.rs"]
mod e10v_2_restart_bound_acceptance;
#[path = "e10v_3_restart_reopens_acceptance.rs"]
mod e10v_3_restart_reopens_acceptance;
#[path = "e10v_4b_restart_command_acceptance.rs"]
mod e10v_4b_restart_command_acceptance;
#[path = "e10v_544_undo_across_the_upgrade.rs"]
mod e10v_544_undo_across_the_upgrade;
#[path = "e10v_5_other_file_columns_acceptance.rs"]
mod e10v_5_other_file_columns_acceptance;
#[path = "e10v_6_answer_after_switch_acceptance.rs"]
mod e10v_6_answer_after_switch_acceptance;
#[path = "e10v_7_rename_one_undo_acceptance.rs"]
mod e10v_7_rename_one_undo_acceptance;
#[path = "e10v_review1_probes.rs"]
mod e10v_review1_probes;
#[path = "e10z_input_handled_acceptance.rs"]
mod e10z_input_handled_acceptance;
#[path = "e10z_second_key_acceptance.rs"]
mod e10z_second_key_acceptance;
#[path = "e6_review1_gpu_route_probes.rs"]
mod e6_review1_gpu_route_probes;
#[path = "e6_review1_undo_probes.rs"]
mod e6_review1_undo_probes;
#[path = "e6b_gpu_typing_probe_acceptance.rs"]
mod e6b_gpu_typing_probe_acceptance;
#[path = "e6b_styling_under_edit_acceptance.rs"]
mod e6b_styling_under_edit_acceptance;
#[path = "e6c_review1_undo_across_peers_probes.rs"]
mod e6c_review1_undo_across_peers_probes;
#[path = "e6c_review1_undo_probes.rs"]
mod e6c_review1_undo_probes;
#[path = "e6d_cursor_confirm_acceptance.rs"]
mod e6d_cursor_confirm_acceptance;
#[path = "e6d_growth_acceptance.rs"]
mod e6d_growth_acceptance;
#[path = "e6d_incremental_didchange_acceptance.rs"]
mod e6d_incremental_didchange_acceptance;
#[path = "e6d_lsp_status_under_typing_acceptance.rs"]
mod e6d_lsp_status_under_typing_acceptance;
#[path = "e6d_review1_cursor_probes.rs"]
mod e6d_review1_cursor_probes;
#[path = "e6d_review1_incremental_probes.rs"]
mod e6d_review1_incremental_probes;
#[path = "e7_auto_import_acceptance.rs"]
mod e7_auto_import_acceptance;
#[path = "e7_diff_mode_acceptance.rs"]
mod e7_diff_mode_acceptance;
#[path = "e7_git_status_keys_acceptance.rs"]
mod e7_git_status_keys_acceptance;
#[path = "e7_review1_probes.rs"]
mod e7_review1_probes;
#[path = "e7b_gpu_chord_acceptance.rs"]
mod e7b_gpu_chord_acceptance;
#[path = "e7b_prompt_acceptance.rs"]
mod e7b_prompt_acceptance;
#[path = "e7b_review_prompt_acceptance.rs"]
mod e7b_review_prompt_acceptance;
#[path = "e7b_review_tab_acceptance.rs"]
mod e7b_review_tab_acceptance;
#[path = "e7b_status_acceptance.rs"]
mod e7b_status_acceptance;
#[path = "e7b_tab_acceptance.rs"]
mod e7b_tab_acceptance;
#[path = "e7b_watch_walk_acceptance.rs"]
mod e7b_watch_walk_acceptance;
#[path = "e7c_didsave_acceptance.rs"]
mod e7c_didsave_acceptance;
#[path = "e7c_indicator_acceptance.rs"]
mod e7c_indicator_acceptance;
#[path = "e7c_positions_acceptance.rs"]
mod e7c_positions_acceptance;
#[path = "e7d_diagnostic_at_point_acceptance.rs"]
mod e7d_diagnostic_at_point_acceptance;
#[path = "e7d_word_wrap_acceptance.rs"]
mod e7d_word_wrap_acceptance;
#[path = "e7e_haskell_acceptance.rs"]
mod e7e_haskell_acceptance;
#[path = "e7g_grammar_fuzz_acceptance.rs"]
mod e7g_grammar_fuzz_acceptance;
#[path = "e7g_review1_probes.rs"]
mod e7g_review1_probes;
#[path = "e7g_review1_serialization_witnesses.rs"]
mod e7g_review1_serialization_witnesses;
#[path = "e7h_review1_probes.rs"]
mod e7h_review1_probes;
#[path = "e7h_review2_probes.rs"]
mod e7h_review2_probes;
#[path = "e7i_parse_containment_acceptance.rs"]
mod e7i_parse_containment_acceptance;
#[path = "e7i_review1_probes.rs"]
mod e7i_review1_probes;
#[path = "e8_gpu_popup_acceptance.rs"]
mod e8_gpu_popup_acceptance;
#[path = "e8_grid_popup_acceptance.rs"]
mod e8_grid_popup_acceptance;
#[path = "e8_popup_acceptance.rs"]
mod e8_popup_acceptance;
#[path = "e8_review1_probes.rs"]
mod e8_review1_probes;
#[path = "e8_review1_real_server_probes.rs"]
mod e8_review1_real_server_probes;
#[path = "e8_review2_offset_probes.rs"]
mod e8_review2_offset_probes;
#[path = "e8_review2_probes.rs"]
mod e8_review2_probes;
#[path = "e8_review2_real_server_probes.rs"]
mod e8_review2_real_server_probes;
#[path = "e8b_own_name_acceptance.rs"]
mod e8b_own_name_acceptance;
#[path = "e8b_review1_daemon_probes.rs"]
mod e8b_review1_daemon_probes;
#[path = "e8b_review1_probes.rs"]
mod e8b_review1_probes;
#[path = "e8b_switch_buffer_acceptance.rs"]
mod e8b_switch_buffer_acceptance;
#[path = "e8c_quit_acceptance.rs"]
mod e8c_quit_acceptance;
#[path = "e8c_review1_probes.rs"]
mod e8c_review1_probes;
#[path = "e8d_drift_acceptance.rs"]
mod e8d_drift_acceptance;
#[path = "e8d_owner_pass_probes.rs"]
mod e8d_owner_pass_probes;
#[path = "e8d_review1_probes.rs"]
mod e8d_review1_probes;
#[path = "e9_review1_probes.rs"]
mod e9_review1_probes;
#[path = "e9_review2_probes.rs"]
mod e9_review2_probes;
#[path = "e9_review3_probes.rs"]
mod e9_review3_probes;
#[path = "e9_review4_probes.rs"]
mod e9_review4_probes;
#[path = "e9_review5_probes.rs"]
mod e9_review5_probes;
#[path = "e9_session_acceptance.rs"]
mod e9_session_acceptance;
#[path = "e9b_review1_probes.rs"]
mod e9b_review1_probes;
#[path = "errors_channel_acceptance.rs"]
mod errors_channel_acceptance;
#[path = "find_file_acceptance.rs"]
mod find_file_acceptance;
#[allow(unused_imports)] // its `use common::iso;`, see above
#[path = "first_ten_minutes_acceptance.rs"]
mod first_ten_minutes_acceptance;
#[path = "folding_acceptance.rs"]
mod folding_acceptance;
#[path = "folding_stage2_acceptance.rs"]
mod folding_stage2_acceptance;
#[path = "git_status_stage1_acceptance.rs"]
mod git_status_stage1_acceptance;
#[allow(unused_imports)] // its `use common::iso;`, see above
#[path = "gpu_font_acceptance.rs"]
mod gpu_font_acceptance;
#[path = "gpu_initial_target_acceptance.rs"]
mod gpu_initial_target_acceptance;
#[path = "gpu_invocation_acceptance.rs"]
mod gpu_invocation_acceptance;
#[path = "grammar_fuzz_changed_acceptance.rs"]
mod grammar_fuzz_changed_acceptance;
#[path = "gui_desktop_basics_acceptance.rs"]
mod gui_desktop_basics_acceptance;
#[path = "gui_scrollbar_gesture_acceptance.rs"]
mod gui_scrollbar_gesture_acceptance;
#[path = "gui_stage1a_acceptance.rs"]
mod gui_stage1a_acceptance;
#[path = "gui_stage1a_wire_acceptance.rs"]
mod gui_stage1a_wire_acceptance;
#[path = "gui_zoom_acceptance.rs"]
mod gui_zoom_acceptance;
#[path = "hook_tokens_acceptance.rs"]
mod hook_tokens_acceptance;
#[path = "horizontal_scroll_acceptance.rs"]
mod horizontal_scroll_acceptance;
#[path = "kill_ring_acceptance.rs"]
mod kill_ring_acceptance;
#[path = "lean4_server_acceptance.rs"]
mod lean4_server_acceptance;
#[path = "lean4_stage1_acceptance.rs"]
mod lean4_stage1_acceptance;
#[path = "lean_input_acceptance.rs"]
mod lean_input_acceptance;
#[path = "line_wrap_acceptance.rs"]
mod line_wrap_acceptance;
#[path = "listview_acceptance.rs"]
mod listview_acceptance;
#[path = "long_line_readable_acceptance.rs"]
mod long_line_readable_acceptance;
#[path = "lsp_crash_acceptance.rs"]
mod lsp_crash_acceptance;
#[path = "lsp_dispatch_seams_acceptance.rs"]
mod lsp_dispatch_seams_acceptance;
#[path = "lsp_latex_acceptance.rs"]
mod lsp_latex_acceptance;
#[path = "lsp_multi_root_acceptance.rs"]
mod lsp_multi_root_acceptance;
#[path = "lsp_spawn_guidance_acceptance.rs"]
mod lsp_spawn_guidance_acceptance;
#[path = "m10_10_postcard_unknown_variant.rs"]
mod m10_10_postcard_unknown_variant;
#[path = "m10_11_acceptance.rs"]
mod m10_11_acceptance;
#[allow(unused_imports)] // its `use common::iso;`, see above
#[path = "m11_5_semantic_acceptance.rs"]
mod m11_5_semantic_acceptance;
#[path = "m5_5_acceptance.rs"]
mod m5_5_acceptance;
#[path = "m5_6_acceptance.rs"]
mod m5_6_acceptance;
#[path = "m5_7_acceptance.rs"]
mod m5_7_acceptance;
#[path = "m6_5_repl_acceptance.rs"]
mod m6_5_repl_acceptance;
#[path = "m6_7_scrollback_acceptance.rs"]
mod m6_7_scrollback_acceptance;
#[path = "m6_8_multi_repl_acceptance.rs"]
mod m6_8_multi_repl_acceptance;
#[path = "m7_10_acceptance.rs"]
mod m7_10_acceptance;
#[path = "m7_11_acceptance.rs"]
mod m7_11_acceptance;
#[path = "m7_3_acceptance.rs"]
mod m7_3_acceptance;
#[path = "m7_5_acceptance.rs"]
mod m7_5_acceptance;
#[path = "m7_6_acceptance.rs"]
mod m7_6_acceptance;
#[path = "m7_7_acceptance.rs"]
mod m7_7_acceptance;
#[path = "m7_8_acceptance.rs"]
mod m7_8_acceptance;
#[path = "m7_review_acceptance.rs"]
mod m7_review_acceptance;
#[path = "m8_10_acceptance.rs"]
mod m8_10_acceptance;
#[path = "m8_1c_acceptance.rs"]
mod m8_1c_acceptance;
#[path = "m8_1d_acceptance.rs"]
mod m8_1d_acceptance;
#[path = "m8_3_acceptance.rs"]
mod m8_3_acceptance;
#[path = "m8_5_acceptance.rs"]
mod m8_5_acceptance;
#[path = "m8_7_acceptance.rs"]
mod m8_7_acceptance;
#[path = "m9_1_acceptance.rs"]
mod m9_1_acceptance;
#[path = "m9_2_acceptance.rs"]
mod m9_2_acceptance;
#[path = "m9_3_acceptance.rs"]
mod m9_3_acceptance;
#[path = "m9_4_acceptance.rs"]
mod m9_4_acceptance;
#[path = "m9_5_acceptance.rs"]
mod m9_5_acceptance;
#[path = "m9_6_acceptance.rs"]
mod m9_6_acceptance;
#[path = "m9_7_acceptance.rs"]
mod m9_7_acceptance;
#[path = "m9_8_acceptance.rs"]
mod m9_8_acceptance;
#[path = "minibuffer_accept_acceptance.rs"]
mod minibuffer_accept_acceptance;
#[path = "minibuffer_band_acceptance.rs"]
mod minibuffer_band_acceptance;
#[path = "minibuffer_source_acceptance.rs"]
mod minibuffer_source_acceptance;
#[path = "minibuffer_tab_acceptance.rs"]
mod minibuffer_tab_acceptance;
#[path = "mode_system_wiring_acceptance.rs"]
mod mode_system_wiring_acceptance;
#[path = "overlay_reattach_acceptance.rs"]
mod overlay_reattach_acceptance;
#[path = "persistence_acceptance.rs"]
mod persistence_acceptance;
#[path = "query_replace_acceptance.rs"]
mod query_replace_acceptance;
#[path = "quit_state_write_acceptance.rs"]
mod quit_state_write_acceptance;
#[path = "ready_unit.rs"]
mod ready_unit;
#[path = "resource_reconciliation_acceptance.rs"]
mod resource_reconciliation_acceptance;
#[path = "save_clobber_guard_acceptance.rs"]
mod save_clobber_guard_acceptance;
#[allow(unused_imports)] // its `use common::iso;`, see above
#[path = "statusline_segments_acceptance.rs"]
mod statusline_segments_acceptance;
#[path = "tab_width_acceptance.rs"]
mod tab_width_acceptance;
#[path = "terminal_config_acceptance.rs"]
mod terminal_config_acceptance;
#[path = "terminal_copy_mode_acceptance.rs"]
mod terminal_copy_mode_acceptance;
#[path = "test_kit_consistency.rs"]
mod test_kit_consistency;
#[allow(unused_imports)] // its `use common::iso;`, see above
#[path = "theme_faces_acceptance.rs"]
mod theme_faces_acceptance;
#[path = "typed_edit_chain_acceptance.rs"]
mod typed_edit_chain_acceptance;
#[path = "undo_across_peers_acceptance.rs"]
mod undo_across_peers_acceptance;
#[path = "undo_amalgamation_acceptance.rs"]
mod undo_amalgamation_acceptance;
#[path = "undo_arbiter_differential_acceptance.rs"]
mod undo_arbiter_differential_acceptance;
#[path = "undo_reach_438_probes.rs"]
mod undo_reach_438_probes;
#[path = "vterm_stage1_acceptance.rs"]
mod vterm_stage1_acceptance;
#[allow(unused_imports)] // its `use common::iso;`, see above
#[path = "vterm_stage2_acceptance.rs"]
mod vterm_stage2_acceptance;
#[allow(unused_imports)] // its `use common::iso;`, see above
#[path = "vterm_stage3_acceptance.rs"]
mod vterm_stage3_acceptance;
#[path = "worker_identity_acceptance.rs"]
mod worker_identity_acceptance;
