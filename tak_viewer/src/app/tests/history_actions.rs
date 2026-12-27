use crate::app::*;
use super::support::*;

#[test]
fn ctrl_z_and_ctrl_y_undo_and_redo_adds_and_deletes_by_appending_lines() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("undo");
    let dir = _dir_guard.to_path_buf();
    let mut app = comment_app(&ctx, &dir, false);
    let undo = |app: &mut TakViewerApp| run_frame(&ctx, app, &[(ctrl(), Key::Z)]);
    let redo = |app: &mut TakViewerApp| run_frame(&ctx, app, &[(ctrl(), Key::Y)]);
    let ctrl_shift_z = |app: &mut TakViewerApp| run_frame(&ctx, app, &[(Modifiers { shift: true, ..ctrl() }, Key::Z)]);
    // Nothing to undo / redo yet: nothing happens, no file.
    undo(&mut app);
    redo(&mut app);
    assert!(app.views[0].comments.list.is_empty() && no_events(&dir.join("a.takm")));
    app.views[0].select(1, false);
    app.views[0].pb.set_frame(2, 0.0);
    key_down(&ctx, &mut app, Key::M);
    app.views[0].pb.set_frame(5, 0.0);
    key_up(&ctx, &mut app, Key::M);
    let first = app.views[0].comments.list.get(1).cloned().unwrap();
    // Add → Ctrl+Z: gone, a delete line.
    undo(&mut app);
    assert!(app.views[0].comments.list.is_empty());
    assert_eq!(note(&app), "Undo · Comment 1 removed");
    file_matches_memory(&ctx, &mut app, &dir);
    // Ctrl+Y: back with the same id and fields, an add line.
    redo(&mut app);
    assert_eq!(app.views[0].comments.list.list(), &[first.clone()]);
    assert_eq!(note(&app), "Redo · Comment 1 added");
    file_matches_memory(&ctx, &mut app, &dir);
    // Probe 22. The alternate redo must restore the identical comment.
    undo(&mut app);
    ctrl_shift_z(&mut app);
    assert_eq!(app.views[0].comments.list.list(), &[first.clone()]);
    // Delete → Ctrl+Z restores it.
    app.delete_comment(&ctx, 0, 1);
    assert!(app.views[0].comments.list.is_empty());
    undo(&mut app);
    assert_eq!(app.views[0].comments.list.list(), &[first.clone()]);
    assert_eq!(note(&app), "Undo · Comment 1 added");
    redo(&mut app);
    assert_eq!(note(&app), "Redo · Comment 1 removed");
    undo(&mut app);
    file_matches_memory(&ctx, &mut app, &dir);
    let ev = file_events(&dir);
    let kinds: Vec<&str> = ev.iter().map(|e| e.kind.as_str()).collect();
    assert_eq!(kinds, vec!["add", "delete", "add", "delete", "add", "delete", "add", "delete", "add"]);
    assert!(ev.iter().all(|e| (e.id, e.markers.clone(), e.start, e.end) == (1, vec!["N".to_owned()], 2, 5)), "same id and fields on every line");
    // Several steps: comments 2 and 3, back three steps, forward two.
    for f in [7, 8] {
        app.views[0].pb.set_frame(f, 0.0);
        app.quiet(); // (setup: since v0.16.0 a frame move is an action too)
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::M)]);
    }
    assert_eq!(ids(&app), vec![1, 2, 3]);
    for _ in 0..3 {
        undo(&mut app);
    }
    assert_eq!(ids(&app), Vec::<u64>::new(), "3, 2, then 1 removed");
    redo(&mut app);
    redo(&mut app);
    assert_eq!(ids(&app), vec![1, 2]);
    file_matches_memory(&ctx, &mut app, &dir);
    // A new change after an undo drops the redo part.
    app.views[0].pb.set_frame(0, 0.0);
    app.quiet();
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::M)]);
    assert_eq!(ids(&app), vec![1, 2, 4], "a new id: 3 was seen in the file");
    assert!(app.history.redo.is_empty());
    until_saved(&ctx, &mut app);
    let lines = file_events(&dir).len();
    redo(&mut app);
    assert_eq!(ids(&app), vec![1, 2, 4], "nothing to redo");
    until_saved(&ctx, &mut app);
    assert_eq!(file_events(&dir).len(), lines, "and no line written");
    // Undo everything, then once more: nothing more happens.
    for _ in 0..20 {
        undo(&mut app);
    }
    until_saved(&ctx, &mut app);
    let lines = file_events(&dir).len();
    undo(&mut app);
    until_saved(&ctx, &mut app);
    assert_eq!(file_events(&dir).len(), lines);
    file_matches_memory(&ctx, &mut app, &dir);
    // The status bar shows the note.
    redo(&mut app);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert_eq!(text_rects(&out, &note(&app)).len(), 1, "{} painted", note(&app));
    file_matches_memory(&ctx, &mut app, &dir);
}

#[test]
fn one_history_for_the_app_kept_with_a_new_file_and_off_while_m_is_held_or_typing() {
    // v0.15.x kept one history per view, emptied by a new file; v0.16.0 has one for the app.
    let ctx = egui::Context::default();
    let (_dir_a_guard, _dir_b_guard) = (comment_dir("undo_a"), comment_dir("undo_b"));
    let (dir_a, dir_b) = (_dir_a_guard.to_path_buf(), _dir_b_guard.to_path_buf());
    let mut app = comment_app(&ctx, &dir_a, false);
    dock::add_view(&mut app.dock, 1, dock::NOMINAL_AREA);
    let tak_b = dir_b.join("a.takm");
    let (_tx, rx) = std::sync::mpsc::channel();
    app.views[1].show(views::sample_data(tak_b.to_str().unwrap(), &["M"]), rx, 40, 1.0, 0.0);
    app.views[1].comments.take_load(load_c(&tak_b));
    app.quiet();
    frame_with(&ctx, &mut app, vec![]);
    wait_comment_ids(&ctx, &mut app, 1);
    app.quiet();
    for k in [0, 1] {
        app.activate(k);
        app.views[k].select(0, false);
        app.quiet();
        frame_with(&ctx, &mut app, vec![]);
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::M)]);
    }
    assert_eq!((app.views[0].comments.list.len(), app.views[1].comments.list.len()), (1, 1));
    assert_eq!((app.history.actions.len(), steps(&app, 0)), (2, (2, 0)), "two comments, nothing else (choosing a view is no action): {:?}", app.history.actions);
    // Ctrl+Z with view 0 active undoes the newest action of the app: view 1's comment.
    app.activate(0);
    run_frame(&ctx, &mut app, &[(ctrl(), Key::Z)]);
    assert_eq!((app.views[0].comments.list.len(), app.views[1].comments.list.len()), (1, 0));
    run_frame(&ctx, &mut app, &[(ctrl(), Key::Z)]);
    assert_eq!((app.views[0].comments.list.len(), app.views[1].comments.list.len()), (0, 0));
    // Not while M is held.
    run_frame(&ctx, &mut app, &[(ctrl(), Key::Y)]);
    key_down(&ctx, &mut app, Key::M);
    run_frame(&ctx, &mut app, &[(ctrl(), Key::Z)]);
    assert_eq!(app.views[0].comments.list.len(), 1, "Ctrl+Z ignored while M is down");
    key_up(&ctx, &mut app, Key::M);
    assert_eq!(app.views[0].comments.list.len(), 2, "the short press saved");
    assert_eq!(steps(&app, 0), (2, 0), "the new comment dropped the redo side (view 1's comment)");
    // A text field keeps Ctrl+Z for itself.
    app.open_path_dialog();
    frame_with(&ctx, &mut app, vec![]);
    frame_with(&ctx, &mut app, vec![]);
    assert!(ctx.wants_keyboard_input());
    run_frame(&ctx, &mut app, &[(ctrl(), Key::Z)]);
    assert_eq!(app.views[0].comments.list.len(), 2);
    app.path_input = None;
    frame_with(&ctx, &mut app, vec![]);
    frame_with(&ctx, &mut app, vec![]);
    assert!(!ctx.wants_keyboard_input(), "the field is gone");
    until_saved(&ctx, &mut app);
    // Another file shown in view 0 (set up directly): the history stays. Actions on a.tak,
    // now on no view, wait until it is open again.
    let (_tx, rx) = std::sync::mpsc::channel();
    app.views[0].show(views::sample_data(dir_b.join("c.tak").to_str().unwrap(), &["M"]), rx, 41, 1.0, 0.0);
    app.quiet();
    frame_with(&ctx, &mut app, vec![]);
    app.quiet();
    assert_eq!(steps(&app, 0), (2, 0), "a new file does not empty the history");
    run_frame(&ctx, &mut app, &[(ctrl(), Key::Z)]);
    assert_eq!(steps(&app, 0), (2, 0), "nothing is dropped");
    assert_eq!(note(&app), concat!("a.takm 파일이 닫혀 있어요. ", command_key!(), "+Shift+T로 다시 연 뒤 해 주세요."));
    assert_eq!(tail_read(&dir_a.join("a.takm")).unwrap().unwrap().comments().len(), 2, "a.tak's comments stay");
}

#[test]
fn a_band_drag_is_one_action_v_and_b_are_two_and_each_clear_is_one() {
    let ctx = egui::Context::default();
    let mut app = one_view(&ctx);
    assert!(app.views[0].comments.target.is_none(), "comment file not read: no comment can be written, the range still works");
    let bar = Bar::of(&app, 0);
    let range = |app: &TakViewerApp| app.views[0].range;
    let acts = |app: &TakViewerApp| app.history.actions.len();
    app.views[0].pb.set_frame(5, 0.0);
    app.quiet(); // (setup: since v0.16.0 a frame move is an action too)
    drag(&ctx, &mut app, bar.band(2.0), bar.band(7.0));
    assert_eq!((range(&app), acts(&app)), (Some((2, 7)), 1), "a whole drag (14 frames) is one action");
    drag(&ctx, &mut app, bar.band(8.0), bar.band(3.0));
    assert_eq!((range(&app), acts(&app)), (Some((3, 8)), 2));
    undo_key(&ctx, &mut app);
    assert_eq!((range(&app), steps(&app, 0)), (Some((3, 8)), (0, 0)), "nothing to undo: nothing happens");
    assert_eq!(app.views[0].pb.frame, 5, "the frame is not part of it");
    // A plain click in the band clears the range: one action at once.
    click_at(&ctx, &mut app, bar.band(6.0));
    assert_eq!((range(&app), acts(&app)), (None, 3));
    // Esc clears it: one action.
    app.views[0].range = Some((3, 8));
    app.quiet();
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    assert_eq!((range(&app), acts(&app)), (None, 4));
    // V then B: two actions.
    app.views[0].pb.set_frame(4, 0.0);
    app.quiet();
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::V)]);
    app.views[0].pb.set_frame(6, 0.0);
    app.quiet();
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::B)]);
    assert_eq!((range(&app), acts(&app)), (Some((4, 6)), 6));
}

#[test]
fn selection_clicks_ctrl_clicks_boxes_labels_and_clears_are_one_action_each() {
    let ctx = egui::Context::default();
    let mut app = one_view(&ctx);
    app.set_graph_float(true);
    app.quiet();
    let empty = egui::pos2(app.views[0].scene_rect.left() + 30.0, app.views[0].scene_rect.center().y);
    assert_eq!(markers_at(&app, 0, empty), None);
    // 3D click, Ctrl+click, Labels click, box, click on empty space: five actions.
    let m = marker_on_screen(&app, 0);
    click_at(&ctx, &mut app, m);
    assert_eq!(sel(&app), (vec![0], Some(0)));
    idle(&ctx, &mut app);
    let n = marker_on_screen(&app, 1);
    click_with(&ctx, &mut app, n, ctrl());
    assert_eq!(sel(&app), (vec![0, 1], Some(1)));
    idle(&ctx, &mut app);
    label_click(&mut app, 0, false);
    assert_eq!(sel(&app), (vec![0], Some(0)));
    let (m, n) = (marker_on_screen(&app, 0), marker_on_screen(&app, 1));
    let (lo, hi) = (m.min(n) - egui::vec2(25.0, 25.0), m.max(n) + egui::vec2(25.0, 25.0));
    drag(&ctx, &mut app, lo, hi);
    assert_eq!(sel(&app).0, vec![0, 1], "the box picked both");
    idle(&ctx, &mut app);
    assert!(app.views[0].graph_rect.is_some(), "the floating graph is up");
    click_at(&ctx, &mut app, empty);
    assert_eq!(sel(&app), (vec![], None));
    assert_eq!((app.history.actions.len(), steps(&app, 0)), (5, (0, 0)));
    frame_with(&ctx, &mut app, vec![]);
    assert!(app.views[0].graph_rect.is_none(), "no marker, no graph");
}

#[test]
fn add_and_delete_go_back_and_forward_in_order_by_appending_lines() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("undo_mixed");
    let dir = _dir_guard.to_path_buf();
    let mut app = comment_app(&ctx, &dir, false);
    let bar = Bar::of(&app, 0);
    let state = |app: &TakViewerApp| (sel(app).0, app.views[0].range, ids(app));
    label_click(&mut app, 1, false);
    drag(&ctx, &mut app, bar.band(2.0), bar.band(7.0));
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::M)]);
    assert_eq!(state(&app), (vec![1], None, vec![1]), "the comment took the range and cleared it");
    right_click_at(&ctx, &mut app, bar.band(4.5));
    assert_eq!(state(&app), (vec![1], None, vec![]));
    assert_eq!((app.history.actions.len(), steps(&app, 0)), (4, (2, 0)), "select, range, add, delete");
    // Back: delete, add (its range comes back).
    let back = [
        ((vec![1], None, vec![1]), "Undo · Comment 1 added"),
        ((vec![1], Some((2, 7)), vec![]), "Undo · Comment 1 removed"),
    ];
    for (want, words) in back {
        undo_key(&ctx, &mut app);
        assert_eq!((state(&app), note(&app)), (want, words.to_owned()));
    }
    // Forward: add (the range is cleared again), delete.
    let forward = [
        ((vec![1], None, vec![1]), "Redo · Comment 1 added"),
        ((vec![1], None, vec![]), "Redo · Comment 1 removed"),
    ];
    for (want, words) in forward {
        redo_key(&ctx, &mut app);
        assert_eq!((state(&app), note(&app)), (want, words.to_owned()));
    }
    // Only comment steps wrote lines, appended in order, all about comment 1 (N, 2–7).
    file_matches_memory(&ctx, &mut app, &dir);
    let ev = file_events(&dir);
    let kinds: Vec<&str> = ev.iter().map(|e| e.kind.as_str()).collect();
    assert_eq!(kinds, vec!["add", "delete", "add", "delete", "add", "delete"]);
    assert!(ev.iter().all(|e| (e.id, e.markers.clone(), e.start, e.end) == (1, vec!["N".to_owned()], 2, 7)));
}

#[test]
fn a_block_click_is_one_action_with_its_frame_move_and_selection() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("undo_block");
    let dir = _dir_guard.to_path_buf();
    two_comments_on_disk(&dir);
    let mut app = comment_app(&ctx, &dir, false);
    let bar = Bar::of(&app, 0);
    click_at(&ctx, &mut app, bar.band(4.6));
    assert_eq!((sel(&app), app.views[0].pb.frame), ((vec![0, 1], Some(1)), 3));
    assert_eq!(app.history.actions, ["Frame+Selection"]);
    // The same block again selects the same markers: no new action.
    click_at(&ctx, &mut app, bar.band(4.6));
    assert_eq!(app.history.actions.len(), 1);
    assert_eq!(file_events(&dir).len(), 2, "nothing written");
}

#[test]
fn actions_that_change_nothing_are_no_action() {
    let ctx = egui::Context::default();
    let mut app = one_view(&ctx);
    let bar = Bar::of(&app, 0);
    let acts = |app: &TakViewerApp| app.history.actions.len();
    // Nothing selected, no range: Esc and a plain band click change nothing.
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    click_at(&ctx, &mut app, bar.band(3.0));
    assert_eq!(acts(&app), 0);
    label_click(&mut app, 0, false);
    app.views[0].pb.set_frame(2, 0.0);
    app.quiet(); // (setup: since v0.16.0 a frame move is an action too)
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::B)]);
    assert_eq!(acts(&app), 2);
    // The marker already selected alone, the same marker in Labels, Esc-less nothing: no action.
    // (Idle first: a click soon after the band click would be a double click = focus.)
    idle(&ctx, &mut app);
    let m = marker_on_screen(&app, 0);
    click_at(&ctx, &mut app, m);
    idle(&ctx, &mut app);
    label_click(&mut app, 0, false);
    assert_eq!(acts(&app), 2, "{:?}", app.history.actions);
    // V / B that give the range it already has, a drag to the same range: no action.
    assert_eq!(app.views[0].range, Some((2, 2)));
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::B)]);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::V)]);
    drag(&ctx, &mut app, bar.band(2.0), bar.band(2.2));
    assert_eq!((app.views[0].range, acts(&app)), (Some((2, 2)), 2));
    // A real change is one.
    label_click(&mut app, 1, false);
    assert_eq!(acts(&app), 3);
}

#[test]
fn the_history_keeps_the_newest_500_actions_and_a_new_file_does_not_empty_it() {
    let ctx = egui::Context::default();
    let mut app = one_view(&ctx);
    for k in 0..510 {
        app.settings.marker_order = vec![k.to_string()];
        app.observe(true);
    }
    assert_eq!(steps(&app, 0), (undo::MAX_UNDO, 0));
    for _ in 0..undo::MAX_UNDO + 5 {
        app.undo_redo(&ctx, false);
    }
    // The 10 oldest actions were dropped: back to what action 10 started from.
    assert_eq!((app.settings.marker_order.clone(), steps(&app, 0)), (vec!["9".to_owned()], (0, undo::MAX_UNDO)));
    // Another file shown directly in the view (setup): the history stays.
    redo_key(&ctx, &mut app);
    let (_tx, rx) = std::sync::mpsc::channel();
    app.views[0].show(views::sample_data("b.tak", &["M", "N"]), rx, 11, 1.0, 0.0);
    app.quiet();
    frame_with(&ctx, &mut app, vec![]);
    app.quiet();
    assert_eq!(steps(&app, 0), (1, undo::MAX_UNDO - 1));
    redo_key(&ctx, &mut app);
    assert_eq!((app.settings.marker_order.clone(), steps(&app, 0)), (vec!["11".to_owned()], (2, undo::MAX_UNDO - 2)));
}

#[test]
fn where_comments_cannot_be_written_m_is_no_action_and_a_comment_step_is_skipped() {
    let ctx = egui::Context::default();
    let _root_guard = comment_dir("undo_input_repo");
    let root = _root_guard.to_path_buf();
    std::fs::create_dir_all(root.join("apps")).unwrap();
    std::fs::create_dir_all(root.join("input").join("raw")).unwrap();
    std::fs::write(root.join("AGENTS.md"), "x").unwrap();
    std::fs::write(root.join("apps").join("AGENTS.md"), "x").unwrap();
    let mut app = comment_app(&ctx, &root.join("input").join("raw"), false);
    assert!(matches!(app.views[0].comments.target, Some(Err(_))), "the comment file is refused");
    label_click(&mut app, 0, false);
    let bar = Bar::of(&app, 0);
    drag(&ctx, &mut app, bar.band(1.0), bar.band(4.0));
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::M)]);
    assert_eq!((app.history.actions.len(), steps(&app, 0)), (2, (0, 0)), "M made no comment and no action");
    assert_eq!((sel(&app), app.views[0].range), ((vec![0], Some(0)), Some((1, 4))));
    assert!(app.comments.writer.is_none() && no_events(&root.join("input").join("raw").join("a.takm")), "nothing written");
    // A comment step that cannot be done now is dropped and the next one is taken.
    app.settings.marker_order = vec!["M".into()];
    app.observe(true);
    let file = app.views[0].path().unwrap().to_path_buf();
    app.history.push(vec![undo::Part::Comment { file, change: Change::Deleted(Comment { id: 9, markers: vec![], start: 0, end: 0, comment_type: String::new(), type_meaning: None, text: String::new() }), cleared: None }]);
    undo_key(&ctx, &mut app);
    assert_eq!((app.settings.marker_order.len(), steps(&app, 0)), (0, (0, 1)), "the comment step went, the order step was undone");
    assert!(note(&app).ends_with(" · 1 skipped"), "{}", note(&app));
    assert!(app.views[0].comments.list.is_empty());
}

#[test]
fn edit1214_probe22_redo_without_gap_jump_and_block_while_m_or_text() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("undo_off");
    let dir = _dir_guard.to_path_buf();
    // Marker M has no frames 4–6: Z / Shift+Z jump to that gap.
    let mut take = views::sample_take(dir.join("a.takm").to_str().unwrap(), &["M", "N"]);
    let t = &mut take.trajectories[0];
    let keep: Vec<usize> = (0..t.frames.len()).filter(|&i| !(4..=6).contains(&t.frames[i])).collect();
    t.xyz = keep.iter().map(|&i| t.xyz[i]).collect();
    t.frames = keep.iter().map(|&i| t.frames[i]).collect();
    let mut app = comment_app(&ctx, &dir, false);
    let reserved_ids = app.views[0].comments.id_pool.take();
    let (_tx, rx) = std::sync::mpsc::channel();
    app.views[0].show(tak_core::view_data::ViewData::build(take), rx, 12, 1.0, 0.0);
    app.views[0].comments.take_load(load_c(&dir.join("a.takm")));
    app.views[0].comments.id_pool = reserved_ids;
    frame_with(&ctx, &mut app, vec![]);
    label_click(&mut app, 0, false);
    // Shift+Z goes to the gap (so a Ctrl+Shift+Z falling through would show).
    app.views[0].pb.set_frame(8, 0.0);
    app.quiet();
    run_frame(&ctx, &mut app, &[(Modifiers::SHIFT, Key::Z)]);
    assert_eq!((app.views[0].pb.frame, app.views[0].range), (5, Some((4, 6))));
    app.views[0].range = None;
    app.views[0].pb.set_frame(8, 0.0);
    app.quiet();
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::B)]);
    let order = |app: &TakViewerApp| app.settings.marker_order.concat();
    for name in ["M", "N"] {
        app.settings.marker_order = vec![name.into()];
        app.observe(true);
    }
    undo_key(&ctx, &mut app);
    assert_eq!((order(&app).as_str(), app.views[0].range, steps(&app, 0)), ("M", Some((8, 8)), (1, 1)));
    // Probe 22 and live2 §9. Ctrl+Shift+Z redoes the order without a gap jump.
    app.views[0].pb.set_frame(8, 0.0);
    app.quiet();
    app.history.note = None;
    run_frame(&ctx, &mut app, &[(Modifiers { shift: true, ..ctrl() }, Key::Z)]);
    assert_eq!((order(&app).as_str(), steps(&app, 0), app.views[0].pb.frame), ("N", (2, 0), 8));
    undo_key(&ctx, &mut app);
    // While M is held: Ctrl+Z / Ctrl+Y do nothing.
    key_down(&ctx, &mut app, Key::M);
    assert!(app.hold.is_some());
    undo_key(&ctx, &mut app);
    redo_key(&ctx, &mut app);
    assert_eq!((order(&app).as_str(), app.views[0].range, steps(&app, 0)), ("M", Some((8, 8)), (1, 1)));
    key_up(&ctx, &mut app, Key::M);
    assert_eq!((ids(&app), app.views[0].range, steps(&app, 0)), (vec![1], None, (2, 0)), "the short press saved, with the range");
    // A text field has the keys: its own Ctrl+Z.
    app.open_path_dialog();
    frame_with(&ctx, &mut app, vec![]);
    frame_with(&ctx, &mut app, vec![]);
    assert!(ctx.wants_keyboard_input());
    undo_key(&ctx, &mut app);
    assert_eq!((ids(&app), steps(&app, 0)), (vec![1], (2, 0)));
    app.path_input = None;
    frame_with(&ctx, &mut app, vec![]);
    frame_with(&ctx, &mut app, vec![]);
    undo_key(&ctx, &mut app);
    assert_eq!((ids(&app), app.views[0].range), (vec![], Some((8, 8))), "the add undone, its range back");
    until_saved(&ctx, &mut app);
}

#[test]
fn every_kind_of_view_action_is_one_action_and_stays_and_a_saved_folder_goes_back() {
    let ctx = egui::Context::default();
    let mut app = views_with_plates(&ctx, 1);
    idle(&ctx, &mut app);
    // (Setup moved the camera directly: that was recorded; start counting here.)
    let n0 = app.history.actions.len();
    fn v0(app: &TakViewerApp) -> &View {
        &app.views[0]
    }
    view_action(&ctx, &mut app, "frame", |c, a| run_frame(c, a, &[(Modifiers::NONE, Key::ArrowRight)]), |a| v0(a).pb.frame);
    let mid = app.views[0].scene_rect.center();
    view_action(
        &ctx,
        &mut app,
        "camera (right drag = orbit)",
        |c, a| drag_with(c, a, mid, mid + egui::vec2(80.0, 30.0), egui::PointerButton::Secondary),
        |a| v0(a).cam,
    );
    view_action(&ctx, &mut app, "selection", |_, a| label_click(a, 1, false), |a| sel(a));
    view_action(&ctx, &mut app, "range", |c, a| run_frame(c, a, &[(Modifiers::NONE, Key::V)]), |a| v0(a).range);
    idle(&ctx, &mut app);
    let p = plate_middle(&app, 0, 0);
    view_action(&ctx, &mut app, "plate", |c, a| { click_at(c, a, p); }, |a| v0(a).plate);
    view_action(&ctx, &mut app, "speed", |_, a| a.views[0].pb.speed = 2.0, |a| v0(a).pb.speed);
    view_action(&ctx, &mut app, "Labeling folds", |_, a| {
        // (A group's fold arrow: open ↔ folded.)
        let c = &mut a.views[0].labels.collapsed;
        if !c.remove(&0) {
            c.insert(0);
        }
    }, |a| v0(a).labels.collapsed.clone().into_iter().collect::<Vec<_>>());
    view_action(&ctx, &mut app, "display option", |_, a| a.settings.scene.grid = !a.settings.scene.grid, |a| a.settings.scene.grid);
    view_action(&ctx, &mut app, "graph opacity", |_, a| a.settings.graph_opacity = 40, |a| a.settings.graph_opacity);
    view_action(&ctx, &mut app, "layout (Ctrl+B)", |c, a| run_frame(c, a, &[(ctrl(), Key::B)]), |a| (dock::shape(&a.dock), a.hidden.clone()));
    let _dir_guard = comment_dir("undo_folder");
    let dir = _dir_guard.to_path_buf();
    round_trip(&ctx, &mut app, "saved folder", |_, a| { a.open_workspace(dir.clone()); }, |a| a.workspace.roots().to_vec(), "Undo · ");
    assert!(note(&app).ends_with("Folders"), "{}", note(&app));
    // Each was one action of its own: these 11 and nothing else.
    assert_eq!((app.history.actions.len(), steps(&app, 0)), (n0 + 11, (1, 0)), "{:?}", app.history.actions);
}

#[test]
fn a_seek_drag_and_a_play_run_are_one_action_each_and_ctrl_z_stops_playback() {
    let ctx = egui::Context::default();
    let mut app = one_view(&ctx);
    app.quiet();
    let frame = |app: &TakViewerApp| app.views[0].pb.frame;
    // A seek drag: one action.
    let bar = Bar::of(&app, 0);
    drag(&ctx, &mut app, bar.seek(2.0), bar.seek(6.0));
    assert_eq!((frame(&app), app.history.actions.len()), (6, 1));
    app.views[0].pb.set_frame(9, 0.0);
    app.quiet();
    // Something else in between, then a play run (Space … Space): one action.
    label_click(&mut app, 1, false);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Space)]);
    assert!(app.views[0].pb.playing);
    for _ in 0..3 {
        frame_with(&ctx, &mut app, vec![]);
    }
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Space)]);
    let stopped = frame(&app);
    assert!(!app.views[0].pb.playing && stopped != 9, "it played: {stopped}");
    assert_eq!(app.history.actions, vec!["Frame", "Selection", "Frame"]);
    // Ctrl+Z while playing stops playback; the frame it reached stays.
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Space)]);
    frame_with(&ctx, &mut app, vec![]);
    frame_with(&ctx, &mut app, vec![]);
    undo_key(&ctx, &mut app);
    let reached = frame(&app);
    assert!(!app.views[0].pb.playing && reached != stopped, "it played on: {reached}");
    frame_with(&ctx, &mut app, vec![]);
    assert_eq!((frame(&app), steps(&app, 0)), (reached, (0, 0)));
    // A move that changes nothing (End at the last frame) adds nothing.
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::End)]);
    let n = app.history.actions.len();
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::End)]);
    assert_eq!((frame(&app), app.history.actions.len()), (9, n));
}

#[test]
fn actions_of_two_views_and_the_app_are_seen_in_the_order_done() {
    let ctx = egui::Context::default();
    let mut app = two_views(&ctx);
    app.quiet();
    app.activate(0);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::ArrowRight)]);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::ArrowRight)]);
    app.activate(1);
    label_click(&mut app, 0, false);
    app.activate(0);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::B)]);
    app.settings.graph_opacity = 30;
    frame_with(&ctx, &mut app, vec![]);
    assert_eq!(app.history.actions, vec!["Frame", "Frame", "Selection", "Range", "Options"]);
    let state = |app: &TakViewerApp| (app.views[0].pb.frame, app.views[1].selected.len(), app.views[0].range, app.settings.graph_opacity);
    assert_eq!(state(&app), (2, 1, Some((2, 2)), 30));
}
