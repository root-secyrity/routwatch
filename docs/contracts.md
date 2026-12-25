# Design contracts

Rules this tool promises to keep, and the test that fails when one breaks.
Nothing here is a feature description: each row is a behaviour a future change
could quietly undo, so it is listed with its guard.

This table is checked by `src/contracts.rs`: every row must name a file in this
repository and a test function that exists in it, and that function must carry
`#[test]` - a helper or a call site with the same name guards nothing. Renaming a
test therefore breaks `cargo test` here rather than leaving the promise
unattended.

| Contract | Guarded by | File |
| --- | --- | --- |
| A confirming write never hides the outage it may cause | `the_preflight_never_hides_the_radio_restart` | `src/preflight.rs` |
| A write is shown with both sides before it is applied | `the_confirm_modal_shows_the_after_state_and_the_outage` | `src/ui/mod.rs` |
| A report never ships identity fields by default | `the_report_hides_identity_but_keeps_what_a_helper_needs` | `src/report.rs` |
| A report file is private and never overwrites another | `the_report_file_is_private_and_never_overwrites` | `src/report.rs` |
| A small terminal is told the numbers it needs | `the_too_small_screen_names_the_numbers_it_needs` | `src/ui/mod.rs` |
| Every size the frame claims to support renders | `the_frame_survives_the_sizes_it_claims_to_support` | `src/ui/mod.rs` |
| The header names the session state, not only its age | `the_header_names_the_session_state_not_only_the_age` | `src/ui/mod.rs` |
| The feed keeps your place while new lines arrive | `the_feed_keeps_the_selected_line_when_new_events_arrive` | `src/app.rs` |
| An unpaused feed follows the newest line, a paused one holds | `a_running_feed_stays_on_the_newest_line` | `src/app.rs` |
| The feed never draws past forty columns | `the_feed_fits_a_forty_column_terminal` | `src/ui/mod.rs` |
| A metric that was not measured is not drawn | `a_missing_conditional_tile_leaves_no_hole` | `src/ui/tiles.rs` |
| No palette takes the magenta slot | `no_derived_palette_takes_the_magenta_slot` | `src/theme.rs` |
| A derived palette keeps body text readable | `every_derived_palette_keeps_text_readable` | `src/theme.rs` |
| Machine output stays flat and free of secrets | `status_json_is_flat_and_secret_free` | `src/headless.rs` |
| A firmware error names its Huawei constant in the text a person reads | `display_names_the_code_beside_its_meaning` | `src/error.rs` |
| A snapshot without a sensor omits the temperature key | `a_snapshot_without_a_sensor_omits_the_temperature_key` | `src/headless.rs` |
| A diagnostic names only the credential sources it consults | `the_credential_message_names_only_rungs_the_lookup_uses` | `src/config.rs` |
| A piped password is a credential, not a keyword `doctor` ignores | `doctor_credits_the_stdin_password_instead_of_denying_it` | `src/headless.rs` |
| A diagnostic asks the path every firmware actually serves | `doctor_reaches_the_mock_and_keeps_probing` | `src/mock_cpe.rs` |
| A list the firmware hides is named, never drawn as zero | `a_hidden_client_list_is_recorded_not_zeroed` | `src/mock_cpe.rs` |
| A redacted dump keeps every field name and no identity value | `identity_values_are_replaced_and_every_field_name_survives` | `src/scrub.rs` |
| A redacted snapshot drops the serving cell and keeps the radio shape | `a_redacted_snapshot_hides_the_serving_cell` | `src/report.rs` |
| A dump file is private and never overwrites another | `new_files_are_0600_and_existing_ones_are_refused` | `src/output.rs` |
| Quitting the TUI closes the router session | `stopping_the_worker_logs_out_before_acknowledging` | `src/worker.rs` |
| Every slot a palette loads clears the floor of the surface it is drawn on | `every_loaded_slot_clears_the_contrast_floor` | `src/theme.rs` |
| A colour the terminal owns gets no contrast verdict, not a false one | `a_non_rgb_pair_reports_no_verdict` | `src/theme.rs` |
| No derived slot resolves to the panel background | `no_derived_slot_resolves_to_the_background` | `src/theme.rs` |
| A magenta value is refused whatever key carried it | `a_magenta_value_is_refused_whatever_key_carried_it` | `src/theme.rs` |
| The dashboard state colours come from the theme | `the_dashboard_state_colours_come_from_the_theme` | `src/ui/dash_tests.rs` |
| The dashboard identity chips stay three readable channels | `the_dashboard_identity_colours_come_from_the_theme` | `src/ui/dash_tests.rs` |
| The ask-for-a-model document carries no identity | `the_shared_document_has_no_identity_and_keeps_the_shapes` | `src/share.rs` |
| The Align face loses whole zones, never half of one | `the_align_face_degrades_in_a_fixed_order` | `src/ui/tabs.rs` |
| The Align context readings are drawn at every width | `the_context_rows_survive_a_narrow_panel` | `src/ui/tabs.rs` |
| The Align strip stays one chart of blocks however tall it grows | `the_strip_grows_with_the_panel_and_stays_blocks` | `src/ui/tabs.rs` |
| The HOLD BAND axis fills its zone | `the_hold_band_fills_its_zone` | `src/ui/tabs.rs` |
| The cells ledger renders a field and opens no file | `the_ledger_never_reads_a_file_while_rendering` | `src/ui/tabs.rs` |
| The newest event keeps its tail instead of ending at the pane border | `the_newest_event_wraps_instead_of_losing_its_tail` | `src/ui/dash_tests.rs` |
| An older event keeps one row and its ellipsis | `an_older_event_keeps_one_row` | `src/ui/dash_tests.rs` |
| The event feed wraps an entry rather than clipping it at the border | `the_feed_wraps_a_long_entry_instead_of_clipping_it` | `src/ui/mod.rs` |
| The feed keeps its footer when an entry wraps | `the_feed_keeps_its_footer_when_an_entry_wraps` | `src/ui/mod.rs` |
| The detail box prints the whole message of one entry | `the_detail_box_prints_the_whole_message` | `src/ui/mod.rs` |
| A settled write drawn over the feed answers first, then the feed has its keys back | `a_settled_write_over_the_feed_answers_first_then_the_feed` | `src/main.rs` |
| A redacted recording hides every probe detail, typed target and address | `redaction_hides_every_detail` | `src/network/radio.rs` |
| A replay starts no probe | `a_replay_starts_no_probe` | `tests/pty_hangup.rs` |
| The CLI speed test keeps its JSON fields and runs no ping | `speedtest_json_keeps_its_fields_against_a_local_server` | `tests/cli.rs` |
| A target that starts with `-` is refused before `ping` runs | `ping_refuses_an_option_like_target` | `tests/cli.rs` |
| A TUI write key sends nothing to the router without `--allow-write` | `no_write_key_reaches_the_worker_without_allow_write` | `src/main.rs` |
| The router thread refuses a write the session was not allowed, and still reads | `the_worker_refuses_a_write_it_was_not_allowed` | `src/worker.rs` |
| Every worker command is classified as a read or a write | `every_worker_command_has_a_write_policy` | `src/worker.rs` |
| Bands `u` reviews the restored mask and writes only on `y` | `the_undo_key_asks_before_it_writes` | `src/main.rs` |
| A cancelled undo review sends nothing and keeps the undo point | `a_cancelled_undo_review_sends_nothing` | `src/main.rs` |
| An Align window needs two finite reads a second apart before it judges | `a_window_needs_both_reads_and_cover` | `src/align.rs` |
| A stretch over 5000 ms without a read is neither held time nor a peak | `the_held_gap_limit_breaks_only_above_its_value` | `src/align.rs` |
| The same PCI on another carrier is another Align cell | `the_same_pci_on_another_carrier_is_another_cell` | `src/align.rs` |
| A replayed frame moves the Align view at the recording's time | `a_replayed_frame_moves_the_align_view_and_carries_the_frame_time` | `src/app.rs` |
| A replay is paced by the median spacing of its frames, not by the config's refresh | `a_recording_sets_its_own_pace` | `src/record.rs` |
| A recording in the 0.12 format loads every frame and drops an appendix it cannot read | `a_legacy_recording_still_replays_every_frame` | `tests/cli.rs` |
| A recording in the 0.12 format draws Align, Signal and Bands, its gaps judged at its own pace | `a_legacy_recording_draws_every_radio_tab` | `src/ui/tabs.rs` |
| The replay a user runs takes its pace from the recording, not from the config's refresh | `a_replay_paces_by_the_recording_not_the_refresh` | `tests/pty_hangup.rs` |
| A frame with a wild stamp cannot set a pace that overflows the read counts | `a_wild_stamp_cannot_set_a_pace_that_overflows` | `src/record.rs` |
| A replay never writes the live cell catalog | `a_replay_never_writes_the_live_cell_catalog` | `tests/pty_hangup.rs` |
| A replay lists only the cells of the frames played so far | `a_replay_rebuilds_cells_seen_up_to_its_frame` | `src/app.rs` |
| A read that lost a carrier or PCI moves no cell edge | `a_read_that_drops_the_arfcn_moves_no_identity_edge` | `src/radio.rs` |
| The radio details overlay never opens over a confirmation | `the_radio_details_overlay_never_opens_over_a_confirmation` | `src/main.rs` |

## Adding a contract

1. Write the test first and watch it fail for the right reason.
2. Add one row above: the promise in plain words, the test name verbatim, the
   file the test lives in.
3. Run `cargo test --locked contracts` - a typo in the test name fails there.
