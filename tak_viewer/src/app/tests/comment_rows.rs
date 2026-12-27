use crate::app::*;
use super::support::*;

#[test]
fn compact_comments_scroll_to_the_rows_without_resizing_the_dock() {
    let ctx = egui::Context::default();
    let dir = comment_dir("compact_comments");
    two_comments_on_disk(&dir);
    let mut app = comment_app(&ctx, &dir, false);
    app.show_pane(Pane::Comments);
    frame_with(&ctx, &mut app, vec![]);
    let room = place_of(&app, Pane::Comments);
    frame_with(&ctx, &mut app, vec![egui::Event::PointerMoved(room.center()),
        egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0., -100.), modifiers: Modifiers::NONE }]);
    idle(&ctx, &mut app);
    assert_eq!(room, place_of(&app, Pane::Comments));
    assert!(app.comment_rows.iter().any(|(_, row)| room.contains(row.center())));
}

#[test]
fn quick_label_defers_real_scene_clicks_to_comment_marker_edit_and_held_m() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("quick_comment_click");
    let dir = _dir_guard.to_path_buf();
    let mut app = comments_tab_app(&ctx, &dir, false);
    app.add_comment(&ctx, 0, vec!["M".into()], 0, 0);
    until_saved(&ctx, &mut app);
    app.start_comment_edit(1, Field::Markers);
    app.labeling_mode = crate::ui::labeling::LabelingMode::QuickLabel;
    app.views[0].armed_label = Some(tak_core::edit::LabelKey { parent: [7; 16], slot: 1 });
    assert!(!app.quick_label_available(&ctx, 0));
    let point = marker_on_screen(&app, 1);
    click_at(&ctx, &mut app, point);
    assert_eq!(app.views[0].primary, Some(1));
    assert!(app.comment_edit.is_some());
    assert!(!app.marker_job_running(0));
    app.cancel_comment_edit();
    key_down(&ctx, &mut app, Key::M);
    assert!(app.hold.is_some());
    assert!(!app.quick_label_available(&ctx, 0));
    let point = marker_on_screen(&app, 0);
    click_at(&ctx, &mut app, point);
    assert_eq!(app.views[0].primary, Some(0));
    assert!(!app.marker_job_running(0));
    key_up(&ctx, &mut app, Key::M);
    until_saved(&ctx, &mut app);
}

#[test]
fn the_comments_tab_lists_sorts_goes_to_and_deletes_like_the_band() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("tab_list");
    let dir = _dir_guard.to_path_buf();
    two_comments_on_disk(&dir);
    let mut app = comments_tab_app(&ctx, &dir, false);
    assert_eq!(shown_ids(&ctx, &mut app), vec![1, 2], "first: # from the small end");
    // Frames ▲, then ▼: each click one action.
    let h = header(&ctx, &mut app, "Frames");
    tap(&ctx, &mut app, h);
    let h = header(&ctx, &mut app, "Frames ▲");
    tap(&ctx, &mut app, h);
    assert_eq!(app.comment_sort, comment_list::Sort { key: comment_list::SortKey::Frames, desc: true });
    assert_eq!(shown_ids(&ctx, &mut app), vec![2, 1]);
    assert_eq!(app.history.actions, vec!["Sort", "Sort"]);
    // A single row click (v0.27.3): the comment and its markers selected, the frame stays;
    // one action.
    let [_, row, _, _] = cells_of(&ctx, &mut app, 1);
    tap(&ctx, &mut app, row);
    assert_eq!((app.views[0].pb.frame, sel(&app), picked(&app)), (0, (vec![0, 1], Some(1)), Some(1)));
    assert_eq!(app.history.actions[2..], ["Selection"]);
    // A double click on its `#` = the band block's click: the comment selected, first
    // frame + its markers (here selected already, so only the frame moves).
    let number = comment_list::id_point(row_of(&ctx, &mut app, 1));
    double_click(&ctx, &mut app, number);
    let _band_guard = comment_dir("tab_list_band");
    let mut band = comment_app(&ctx, &_band_guard, false);
    band.views[0].comments.list = app.views[0].comments.list.clone();
    band.quiet();
    let bar = Bar::of(&band, 0);
    tap(&ctx, &mut band, bar.band(4.6));
    assert_eq!((app.views[0].pb.frame, sel(&app), picked(&app)), (band.views[0].pb.frame, sel(&band), picked(&band)), "same as the band");
    assert_eq!((app.views[0].pb.frame, sel(&app), picked(&app)), (3, (vec![0, 1], Some(1)), Some(1)));
    assert_eq!(app.history.actions[3..], ["Frame"], "one action");
    assert_eq!(band.history.actions, vec!["Frame+Selection"]);
    assert_eq!((steps(&app, 0), steps(&band, 0)), ((0, 0), (0, 0)));
    // ✕ = the band's right click: a delete line, the same note, undone. Deleting the
    // selected comment lets go of it in the same action; Ctrl+Z brings both back.
    let [_, row, _, del] = cells_of(&ctx, &mut app, 2);
    tap(&ctx, &mut app, row);
    assert_eq!(picked(&app), Some(2));
    tap(&ctx, &mut app, del);
    assert_eq!((ids(&app), note(&app).as_str(), picked(&app)), (vec![1], concat!("Comment 2 deleted · ", command_key!(), "+Z"), None));
    assert_eq!(app.history.kinds(), vec!["Comment+Selection"]);
    undo_key(&ctx, &mut app);
    assert_eq!((ids(&app), picked(&app)), (vec![1, 2], Some(2)));
    until_saved(&ctx, &mut app);
    let kinds: Vec<String> = file_events(&dir).iter().map(|e| format!("{} {}", e.kind.as_str(), e.id)).collect();
    assert_eq!(kinds, vec!["add 1", "add 2", "delete 2", "add 2"]);
}

#[test]
fn a_row_click_selects_without_moving_or_pausing_and_only_a_double_click_on_the_number_goes_there() {
    // One click never moves the frame. A double click on the number goes to the first frame.
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("tab_row_dbl");
    let dir = _dir_guard.to_path_buf();
    let mut app = long_tab_app(&ctx, &dir);
    let play = |ctx: &egui::Context, app: &mut TakViewerApp| {
        let now = ctx.input(|i| i.time);
        app.views[0].pb.play(now);
    };
    let state = |app: &TakViewerApp| (picked(app), sel(app));
    // Playing from 1500: a single click on row 2 selects comment 2 and its marker N; the
    // view keeps playing where it was (nowhere near 2500).
    play(&ctx, &mut app);
    let [_, frames2, _, _] = cells_of(&ctx, &mut app, 2);
    tap(&ctx, &mut app, frames2);
    let f = app.views[0].pb.frame;
    assert!(app.views[0].pb.playing && (1500..2400).contains(&f), "still playing: {f}");
    assert_eq!(state(&app), (Some(2), (vec![1], Some(1))));
    assert_eq!(app.history.actions.last().map(String::as_str), Some("Selection"));
    // A double click on Markers / Frames / Comment: the edit, still playing, no move.
    let [m1, f1, t1, _] = cells_of(&ctx, &mut app, 1);
    for (at, field) in [(m1, Field::Markers), (f1, Field::Frames), (t1, Field::Text)] {
        double_click(&ctx, &mut app, at);
        assert_eq!(app.comment_edit.as_ref().map(|e| (e.id, e.field)), Some((1, field)));
        let f = app.views[0].pb.frame;
        assert!(app.views[0].pb.playing && !(1000..=1200).contains(&f), "{field:?}: still playing, not gone there: {f}");
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
        assert!(app.comment_edit.is_none());
    }
    assert_eq!(state(&app), (Some(1), (vec![0], Some(0))), "the first click selected it");
    // A double click on `#` of row 2 while playing: playback stops at its first frame,
    // comment 2 and N selected: its first click selects, the second moves.
    let n = app.history.actions.len();
    let number = comment_list::id_point(row_of(&ctx, &mut app, 2));
    double_click(&ctx, &mut app, number);
    assert_eq!((app.views[0].pb.frame, app.views[0].pb.playing), (2500, false));
    assert_eq!(state(&app), (Some(2), (vec![1], Some(1))));
    assert_eq!(app.history.actions[n..], ["Selection", "Frame"]);
    // Paused: a single click is one selection action.
    let [_, row1, _, _] = cells_of(&ctx, &mut app, 1);
    tap(&ctx, &mut app, row1);
    assert_eq!((app.views[0].pb.frame, state(&app)), (2500, (Some(1), (vec![0], Some(0)))));
    assert_eq!(app.history.actions[n + 2..], ["Selection"]);
    let [_, row2, _, _] = cells_of(&ctx, &mut app, 2);
    tap(&ctx, &mut app, row2);
    assert_eq!((app.views[0].pb.frame, state(&app)), (2500, (Some(2), (vec![1], Some(1)))));
    // The `#` of the comment already selected: only the frame moves, one action.
    app.views[0].pb.set_frame(2700, 0.0);
    app.quiet();
    let n = app.history.actions.len();
    let number = comment_list::id_point(row_of(&ctx, &mut app, 2));
    double_click(&ctx, &mut app, number);
    assert_eq!(app.views[0].pb.frame, 2500);
    assert_eq!(app.history.actions[n..], ["Frame"]);
    // The band block still goes there with one click (not part of the change).
    let bar = Bar::of(&app, 0);
    let at = egui::pos2(playback::x_of_frame(1100, 0, 2999, bar.left, bar.width), bar.band_y);
    tap(&ctx, &mut app, at);
    assert_eq!((app.views[0].pb.frame, state(&app)), (1000, (Some(1), (vec![0], Some(0)))));
    assert_eq!(app.history.actions[n + 1..], ["Frame+Selection"]);
    assert_eq!(steps(&app, 0), (0, 0));
    // The line at the top says what `#` does.
    let out = frame_with(&ctx, &mut app, vec![]);
    assert_eq!(text_rects(&out, "Comment 1 · Double-click # to jump · Double-click to edit").len(), 1);
}

#[test]
fn identical_comments_are_selected_one_by_one_and_the_selected_row_stands_out() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("tab_twins");
    let dir = _dir_guard.to_path_buf();
    // Two comments with the same markers and frames (the user's case).
    comments_on_disk(&dir, &[(1, &["M"], 2, 5), (2, &["M"], 2, 5)]);
    let mut app = comments_tab_app(&ctx, &dir, false);
    app.views[0].pb.set_frame(3, 0.0);
    app.quiet();
    for id in [2, 1, 2] {
        let [_, at, _, _] = cells_of(&ctx, &mut app, id);
        tap(&ctx, &mut app, at);
        assert_eq!(picked(&app), Some(id));
        let out = frame_with(&ctx, &mut app, vec![]);
        let (rows, fills) = (app.comment_rows.clone(), filled(&out, theme::PICKED_ROW));
        let marked: Vec<u64> = rows.iter().filter(|r| fills.contains(&r.1)).map(|r| r.0).collect();
        assert_eq!(marked, vec![id], "only the clicked one is marked, though both hold the current frame");
        // The "current frame is inside" mark is the thin bar only (both rows have it).
        assert_eq!(filled(&out, theme::COMMENT).iter().filter(|r| r.width() == 3.0 && rows.iter().any(|row| row.1.left() == r.left())).count(), 2);
        let words = text_rects(&out, &format!("Comment {id} · Double-click # to jump · Double-click to edit"));
        assert_eq!(words.len(), 1, "the line at the top names it");
    }
    // A click on a band block selects that comment too (the twins share the band since step
    // 6: 1 in the upper row, 2 in the lower one).
    let bar = Bar::of(&app, 0);
    let [_, at, _, _] = cells_of(&ctx, &mut app, 1);
    tap(&ctx, &mut app, at);
    tap(&ctx, &mut app, bar.band(3.5) + egui::vec2(0.0, 2.5));
    assert_eq!(picked(&app), Some(2));
    // M makes a comment and selects it in the same action; Ctrl+Z goes back to 2.
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::M)]);
    assert_eq!((ids(&app), picked(&app)), (vec![1, 2, 3], Some(3)));
    assert_eq!(app.history.kinds().last().map(String::as_str), Some("Comment+Selection"));
    undo_key(&ctx, &mut app);
    assert_eq!((ids(&app), picked(&app)), (vec![1, 2], Some(2)));
    // Esc: (no range) the marker selection and the selected comment go together.
    app.views[0].range = Some((1, 2));
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    assert_eq!((app.views[0].range, picked(&app)), (None, Some(2)), "the range first");
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    assert_eq!((sel(&app), picked(&app)), ((vec![], None), None));
    // A new file in the view: nothing selected.
    let [_, at, _, _] = cells_of(&ctx, &mut app, 1);
    tap(&ctx, &mut app, at);
    let (_tx, rx) = std::sync::mpsc::channel();
    app.views[0].show(views::sample_data(dir.join("b.tak").to_str().unwrap(), &["M"]), rx, 77, 1.0, 0.0);
    assert_eq!(picked(&app), None);
    until_saved(&ctx, &mut app);
}

#[test]
fn a_double_click_on_markers_edits_them_and_enter_saves_one_action() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("tab_markers");
    let dir = _dir_guard.to_path_buf();
    comments_on_disk(&dir, &[(1, &["M", "N", "O"], 2, 5), (2, &["N"], 7, 8)]);
    let mut app = tab_app_named(&ctx, &dir, false, &["M", "N", "O"]);
    let place = place_of(&app, Pane::Comments);
    let shown = |out: &egui::FullOutput, s: &str| text_rects(out, s).iter().any(|t| place.contains(t.center()));
    // The user's way: double click Markers → pick markers → Enter.
    let [markers, ..] = cells_of(&ctx, &mut app, 1);
    double_click(&ctx, &mut app, markers);
    assert_eq!(app.comment_edit.as_ref().map(|e| (e.id, e.field)), Some((1, Field::Markers)));
    assert_eq!((sel(&app), picked(&app)), ((vec![0, 1, 2], Some(0)), Some(1)), "the first click selected it and its markers");
    let before_edit = app.history.actions.clone();
    assert_eq!(before_edit, vec!["Selection"], "the first click selected; nothing moved (v0.27.3)");
    assert_eq!(app.views[0].pb.frame, 0, "a double click on a cell does not go to the comment");
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(shown(&out, "Edit Comment 1 Markers · Enter save · Esc cancel"), "the line at the top");
    // Labels path: Ctrl+click N away; the cell follows, nothing is written or recorded.
    label_click(&mut app, 1, true);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(shown(&out, "M, O"), "the cell shows the selection now");
    // 3D path: a click on empty 3D, then a plain click on one marker; the edit stays on.
    let empty = empty_3d(&app);
    tap(&ctx, &mut app, empty);
    assert!(app.comment_edit.is_some() && sel(&app).0.is_empty(), "a 3D click does not end the edit");
    let o = marker_on_screen(&app, 2);
    tap(&ctx, &mut app, o);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(app.comment_edit.is_some() && shown(&out, "O"));
    // A click on the playback bar's seek zone moves the frame and keeps the edit.
    let bar = Bar::of(&app, 0);
    tap(&ctx, &mut app, egui::pos2(bar.band(6.0).x, bar.seek_y));
    assert!(app.comment_edit.is_some());
    assert_eq!(app.history.actions.len(), before_edit.len() + 1, "only the frame move is an action");
    assert_eq!(line_count(&dir), 2, "nothing written yet");
    // Enter: the comment has O only; one edit line; one action with the selection.
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Enter)]);
    assert!(app.comment_edit.is_none());
    assert_eq!(comment(&app, 1).markers, vec!["O".to_owned()]);
    assert_eq!(app.history.kinds(), vec!["Comment+Selection"]);
    file_matches_memory(&ctx, &mut app, &dir);
    let ev = file_events(&dir);
    assert_eq!((ev.len(), ev[2].kind, ev[2].id, ev[2].markers.clone(), (ev[2].start, ev[2].end)), (3, comments::Kind::Edit, 1, vec!["O".to_owned()], (2, 5)));
    // One Ctrl+Z: the comment and the selection as before the edit; Ctrl+Y again.
    undo_key(&ctx, &mut app);
    assert_eq!((comment(&app, 1).markers.len(), sel(&app), picked(&app)), (3, (vec![0, 1, 2], Some(0)), Some(1)));
    redo_key(&ctx, &mut app);
    assert_eq!((comment(&app, 1).markers.clone(), sel(&app).0), (vec!["O".to_owned()], vec![2]));
    file_matches_memory(&ctx, &mut app, &dir);
    // A second edit through the Labels path only: 1 marker → 2 (Labels order: M, O).
    let [markers, ..] = cells_of(&ctx, &mut app, 1);
    double_click(&ctx, &mut app, markers);
    label_click(&mut app, 0, true);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Enter)]);
    assert_eq!(comment(&app, 1).markers, vec!["M".to_owned(), "O".to_owned()]);
    // No change = no line, no action.
    until_saved(&ctx, &mut app);
    let (lines, acts_now) = (line_count(&dir), app.history.actions.len());
    let [markers, ..] = cells_of(&ctx, &mut app, 1);
    double_click(&ctx, &mut app, markers);
    let acts_edit = (app.history.actions.len(), steps(&app, 0));
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Enter)]);
    until_saved(&ctx, &mut app);
    assert_eq!((line_count(&dir), (app.history.actions.len(), steps(&app, 0))), (lines, acts_edit));
    assert!(acts_edit.0 <= acts_now + 1, "at most the first click's selection");
    // Enter with nothing selected: a comment without markers (on purpose).
    let [markers, ..] = cells_of(&ctx, &mut app, 2);
    double_click(&ctx, &mut app, markers);
    tap(&ctx, &mut app, empty);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Enter)]);
    assert!(comment(&app, 2).markers.is_empty());
    file_matches_memory(&ctx, &mut app, &dir);
}

#[test]
fn esc_cancels_an_edit_and_leaves_nothing_to_undo_and_the_selection_never_edits_by_itself() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("tab_esc");
    let dir = _dir_guard.to_path_buf();
    comments_on_disk(&dir, &[(1, &["M", "N", "O"], 2, 5), (2, &["N"], 7, 8)]);
    let mut app = tab_app_named(&ctx, &dir, false, &["M", "N", "O"]);
    // Outside an edit, marker selection changes (Labels, 3D, Esc) never change a comment,
    // also with a comment selected; nor do undo and redo or row clicks.
    let [_, row, _, _] = cells_of(&ctx, &mut app, 1);
    tap(&ctx, &mut app, row);
    label_click(&mut app, 1, true);
    let n = marker_on_screen(&app, 1);
    tap(&ctx, &mut app, n);
    undo_key(&ctx, &mut app);
    redo_key(&ctx, &mut app);
    let [_, row2, _, _] = cells_of(&ctx, &mut app, 2);
    tap(&ctx, &mut app, row2);
    tap(&ctx, &mut app, row);
    until_saved(&ctx, &mut app);
    assert!(no_events(&dir.join("a.takm")) || line_count(&dir) == 2, "no edit line");
    assert_eq!(comment(&app, 1).markers.len(), 3);
    // Esc during a marker edit: the selection from its start comes back, nothing written,
    // nothing in the history; a range stays (the edit takes that Esc).
    app.views[0].range = Some((1, 2));
    app.quiet();
    let [markers, ..] = cells_of(&ctx, &mut app, 1);
    double_click(&ctx, &mut app, markers);
    let (kinds, sel_start) = (app.history.actions.clone(), sel(&app));
    label_click(&mut app, 0, true);
    label_click(&mut app, 2, true);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::ArrowRight)]);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    assert!(app.comment_edit.is_none());
    assert_eq!((sel(&app), picked(&app), app.views[0].range), (sel_start, Some(1), Some((1, 2))));
    let mut want = kinds;
    want.push("Frame".into());
    assert_eq!(app.history.actions, want, "only the frame key is an action");
    assert_eq!(steps(&app, 0), (0, 0), "nothing to undo");
    assert_eq!(line_count(&dir), 2);
    // M, Ctrl+Z and Ctrl+Y do nothing during an edit; frame keys still work.
    double_click(&ctx, &mut app, markers);
    let (ids_now, acts_now) = (ids(&app), app.history.actions.len());
    assert!(app.comment_ready(0).is_err(), "the Comment button is greyed out");
    let f = app.views[0].pb.frame;
    for k in [(Modifiers::NONE, Key::M), (ctrl(), Key::Z), (ctrl(), Key::Y)] {
        run_frame(&ctx, &mut app, &[k]);
    }
    assert_eq!((ids(&app), app.history.actions.len(), app.hold.is_none()), (ids_now, acts_now, true));
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::ArrowRight)]);
    assert_eq!(app.views[0].pb.frame, f + 1);
    assert!(app.comment_edit.is_some());
    // Comments focus: cancel the edit first, then clear Comment/marker selection while
    // keeping the frame range. Switching to 3D restores the normal range-first Esc.
    for _ in 0..3 {
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    }
    assert_eq!((app.comment_edit.is_none(), app.views[0].range, sel(&app), picked(&app)), (true, Some((1, 2)), (vec![], None), None));
    let empty = empty_3d(&app);
    tap(&ctx, &mut app, empty);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    assert_eq!(app.views[0].range, None);
    until_saved(&ctx, &mut app);
    assert_eq!(line_count(&dir), 2);
}

#[test]
fn another_row_or_the_tab_going_away_stores_a_marker_edit() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("tab_cancel");
    let dir = _dir_guard.to_path_buf();
    comments_on_disk(&dir, &[(1, &["M", "N", "O"], 2, 5), (2, &["N"], 7, 8)]);
    let mut app = tab_app_named(&ctx, &dir, false, &["M", "N", "O"]);
    let [markers, ..] = cells_of(&ctx, &mut app, 1);
    // Another row: the edit is stored (one action), then that row is clicked as usual.
    double_click(&ctx, &mut app, markers);
    label_click(&mut app, 0, true);
    let n = app.history.actions.len();
    let [_, row2, _, _] = cells_of(&ctx, &mut app, 2);
    tap(&ctx, &mut app, row2);
    assert!(app.comment_edit.is_none());
    assert_eq!((sel(&app), picked(&app), comment(&app, 1).markers.len()), ((vec![1], Some(1)), Some(2), 2));
    assert_eq!((app.history.actions.len(), app.history.kinds().len()), (n + 2, 1));
    until_saved(&ctx, &mut app);
    assert_eq!(line_count(&dir), 3);
    // A click on the edited row itself keeps the edit.
    let [markers, frames, ..] = cells_of(&ctx, &mut app, 1);
    double_click(&ctx, &mut app, markers);
    tap(&ctx, &mut app, frames);
    assert_eq!(app.comment_edit.as_ref().map(|e| e.field), Some(Field::Markers));
    // The tab hidden with nothing changed: nothing written.
    app.hide_pane(Pane::Comments);
    frame_with(&ctx, &mut app, vec![]);
    assert!(app.comment_edit.is_none());
    // Another file already in the view: nothing can be written to the old one.
    app.show_pane(Pane::Comments);
    let [markers, ..] = cells_of(&ctx, &mut app, 1);
    double_click(&ctx, &mut app, markers);
    assert!(app.comment_edit.is_some());
    let (_tx, rx) = std::sync::mpsc::channel();
    app.views[0].show(views::sample_data(dir.join("b.tak").to_str().unwrap(), &["M"]), rx, 78, 1.0, 0.0);
    frame_with(&ctx, &mut app, vec![]);
    assert!(app.comment_edit.is_none());
    assert_eq!(line_count(&dir), 3, "nothing more written");
}

#[test]
fn typed_frames_are_saved_exactly_clamped_and_swapped_and_the_sort_follows() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("tab_frames");
    let dir = _dir_guard.to_path_buf();
    two_comments_on_disk(&dir);
    let mut app = comments_tab_app(&ctx, &dir, false);
    let h = header(&ctx, &mut app, "Frames");
    tap(&ctx, &mut app, h);
    assert_eq!(shown_ids(&ctx, &mut app), vec![1, 2]);
    // Double click Frames: two boxes, the start one has the keys.
    let edit = |app: &mut TakViewerApp, start: &str, end: &str| {
        let [_, frames, _, _] = cells_of(&ctx, app, 1);
        double_click(&ctx, app, frames);
        assert_eq!(app.comment_edit.as_ref().map(|e| e.field), Some(Field::Frames));
        frame_with(&ctx, app, vec![]);
        assert!(ctx.wants_keyboard_input(), "the start box has the keys");
        type_over(&ctx, app, start);
        let [_, end_box, _] = comment_list::box_rects(row_of(&ctx, app, 1));
        tap(&ctx, app, end_box.center());
        assert!(app.comment_edit.is_some(), "going to the other box does not end it");
        type_over(&ctx, app, end);
        run_frame(&ctx, app, &[(Modifiers::NONE, Key::Enter)]);
        assert!(app.comment_edit.is_none() && !ctx.wants_keyboard_input());
        let c = comment(app, 1);
        (c.start, c.end)
    };
    assert_eq!(edit(&mut app, "8", "9"), (8, 9), "exact");
    assert_eq!(shown_ids(&ctx, &mut app), vec![2, 1], "the sort follows at once");
    assert_eq!(edit(&mut app, "7", "1"), (1, 7), "start after end: swapped");
    assert_eq!(edit(&mut app, "-5", "400"), (0, 9), "kept inside the file's frames");
    assert_eq!(edit(&mut app, "abc", "4"), (0, 4), "not a number: the old start stays");
    assert_eq!(app.history.kinds().iter().filter(|k| k.as_str() == "Comment").count(), 4, "one action each");
    // Esc in a box: nothing.
    until_saved(&ctx, &mut app);
    let lines = line_count(&dir);
    let [_, frames, _, _] = cells_of(&ctx, &mut app, 1);
    double_click(&ctx, &mut app, frames);
    frame_with(&ctx, &mut app, vec![]);
    type_over(&ctx, &mut app, "6");
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    frame_with(&ctx, &mut app, vec![]);
    assert_eq!((app.comment_edit.is_none(), (comment(&app, 1).start, comment(&app, 1).end)), (true, (0, 4)));
    until_saved(&ctx, &mut app);
    assert_eq!(line_count(&dir), lines);
    undo_key(&ctx, &mut app);
    assert_eq!((comment(&app, 1).start, comment(&app, 1).end), (0, 9));
    file_matches_memory(&ctx, &mut app, &dir);
    let ev = file_events(&dir);
    assert!(ev[2..].iter().all(|e| e.kind == comments::Kind::Edit && e.markers == vec!["N", "GONE", "M"]), "the markers as they were");
}
