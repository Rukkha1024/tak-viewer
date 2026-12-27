use crate::app::*;
use super::support::*;

#[test]
fn m_saves_the_selected_markers_and_the_range_then_clears_the_range() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("m_key");
    let dir = _dir_guard.to_path_buf();
    let mut app = comment_app(&ctx, &dir, false);
    let path = dir.join("a.takm");
    assert!(no_events(&path), "no events before the first comment");
    // (Since v0.15.2 M without a selection makes a comment too: see
    // `comments_without_a_marker_…`.)
    // Markers and a range: one comment with both, the range goes, the selection stays.
    app.views[0].select(0, false);
    app.views[0].select(1, true);
    app.views[0].range = Some((2, 7));
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::M)]);
    let c = app.views[0].comments.list.list().to_vec();
    assert_eq!(c.len(), 1, "shown at once");
    assert_eq!((c[0].id, c[0].markers.clone(), c[0].start, c[0].end), (1, vec!["M".to_owned(), "N".to_owned()], 2, 7));
    assert_eq!(app.views[0].range, None);
    assert_eq!(app.views[0].selected, BTreeSet::from([0, 1]));
    until_saved(&ctx, &mut app);
    // No range: the current frame only.
    app.views[0].pb.set_frame(4, 0.0);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::M)]);
    until_saved(&ctx, &mut app);
    assert_eq!(app.views[0].comments.list.get(2).map(|c| (c.start, c.end)), Some((4, 4)));
    // The file: two add lines, as documented.
    let ev = file_events(&dir);
    assert_eq!(ev.len(), 2);
    assert_eq!((ev[0].kind, ev[0].id, ev[0].markers.clone(), ev[0].start, ev[0].end), (comments::Kind::Add, 1, vec!["M".to_owned(), "N".to_owned()], 2, 7));
    assert_eq!((ev[1].id, ev[1].start, ev[1].end), (2, 4, 4));
    assert_eq!((ev[0].shown_a.as_str(), ev[0].shown_b.as_str(), ev[0].file_a.as_str(), ev[0].file_b.as_str()), ("1", "", takm_label(&path).as_str(), ""));
    assert!(ev[0].comment_type.is_empty() && ev[0].text.is_empty(), "type and text come in step 3");
    let t = ev[0].time.as_bytes();
    assert!(t.len() == 25 && t[10] == b'T' && (t[19] == b'+' || t[19] == b'-') && t[22] == b':', "local time with offset: {}", ev[0].time);
    let (status, _, warn) = app.comment_status(0, ctx.input(|i| i.time)).unwrap();
    assert_eq!((status.as_str(), warn), ("Comments 2 · saved", false));
}

#[test]
fn the_comment_button_makes_a_comment_with_or_without_a_selection() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("button");
    let dir = _dir_guard.to_path_buf();
    let mut app = comment_app(&ctx, &dir, false);
    let out = frame_with(&ctx, &mut app, vec![]);
    let button = text_rects(&out, "Comment");
    assert_eq!(button.len(), 1, "a wide bar has the Comment button in its row");
    let r = app.views[0].scene_rect;
    assert!(button[0].left() > r.right() - 150.0 && button[0].top() > r.bottom(), "at the right end of the button row: {:?}", button[0]);
    // No marker selected: the button works (v0.15.2), the hover text says so.
    let tip = app.comment_ready(0).unwrap();
    assert!(tip.contains("Frame 0 + no markers"), "{tip}");
    click_at(&ctx, &mut app, button[0].center());
    app.views[0].select(1, false);
    app.views[0].pb.set_frame(6, 0.0);
    frame_with(&ctx, &mut app, vec![]);
    assert!(app.comment_ready(0).unwrap().contains("Frame 6 + 1 marker"));
    click_at(&ctx, &mut app, button[0].center());
    let made: Vec<(Vec<String>, i64)> = app.views[0].comments.list.list().iter().map(|c| (c.markers.clone(), c.start)).collect();
    assert_eq!(made, vec![(vec![], 0), (vec!["N".to_owned()], 6)]);
    until_saved(&ctx, &mut app);
    assert_eq!(file_events(&dir).len(), 2);
}

#[test]
fn comments_without_a_marker_are_made_shown_by_number_keep_the_selection_on_click_and_undo() {
    // A Comment without a selected marker.
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("no_marker");
    let dir = _dir_guard.to_path_buf();
    let mut app = comment_app(&ctx, &dir, false);
    let comment = |app: &TakViewerApp, id| app.views[0].comments.list.get(id).map(|c| (c.markers.clone(), c.start, c.end));
    // Short M: the current frame.
    app.views[0].pb.set_frame(3, 0.0);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::M)]);
    assert_eq!(comment(&app, 1), Some((vec![], 3, 3)));
    // M held from 2 to 5: no markers captured at key down.
    app.views[0].pb.set_frame(2, 0.0);
    key_down(&ctx, &mut app, Key::M);
    assert!(app.hold.as_ref().is_some_and(|h| h.markers.is_empty()), "a hold starts without markers");
    app.views[0].pb.set_frame(5, 0.0);
    key_up(&ctx, &mut app, Key::M);
    assert_eq!(comment(&app, 2), Some((vec![], 2, 5)));
    // The Comment button with a picked range: that range, which is then cleared.
    app.views[0].range = Some((6, 8));
    let out = frame_with(&ctx, &mut app, vec![]);
    let button = text_rects(&out, "Comment")[0];
    click_at(&ctx, &mut app, button.center());
    assert_eq!((comment(&app, 3), app.views[0].range), (Some((vec![], 6, 8)), None));
    // The file: empty markers cells, read back as no markers.
    file_matches_memory(&ctx, &mut app, &dir);
    let text = tak_core::takm::read_tail_text(&dir.join("a.takm")).unwrap();
    assert!(text.contains(",add,1,,3,3,") && text.contains(",add,2,,2,5,") && text.contains(",add,3,,6,8,"), "{text}");
    assert!(file_events(&dir).iter().all(|e| e.markers.is_empty()));
    // The block shows its number only (block 3 is 6–8, wide enough for any text; block 2
    // shares the band with 1 since step 6, too low for text).
    let bar = Bar::of(&app, 0);
    let out = frame_with(&ctx, &mut app, vec![]);
    let on_block = |t: &egui::Rect| (t.center().y - bar.band_y).abs() < playback::BAND_H && t.center().x > bar.band(6.0).x && t.center().x < bar.band(8.0).x;
    assert_eq!(text_rects(&out, "3").iter().filter(|t| on_block(t)).count(), 1, "block 3 reads \"3\"");
    // A click on block 2 (the upper row) goes to its first frame and keeps the selection:
    // one frame action and no undo step.
    app.views[0].select(1, false);
    app.quiet();
    let before = (app.history.actions.len(), steps(&app, 0));
    click_at(&ctx, &mut app, bar.band(4.5) - egui::vec2(0.0, 2.5));
    assert_eq!((app.views[0].pb.frame, sel(&app), (app.history.actions.len(), steps(&app, 0))), (2, (vec![1], Some(1)), (before.0 + 1, before.1)));
    // Undo / redo / right-click delete as for any comment.
    undo_key(&ctx, &mut app);
    assert_eq!((comment(&app, 3), app.views[0].range, note(&app)), (None, Some((6, 8)), "Undo · Comment 3 removed".to_owned()));
    redo_key(&ctx, &mut app);
    assert_eq!((comment(&app, 3), app.views[0].range), (Some((vec![], 6, 8)), None));
    right_click_at(&ctx, &mut app, bar.band(4.5) - egui::vec2(0.0, 2.5));
    assert_eq!(comment(&app, 2), None);
    assert_eq!(note(&app), concat!("Comment 2 deleted · ", command_key!(), "+Z"));
    undo_key(&ctx, &mut app);
    assert_eq!(comment(&app, 2), Some((vec![], 2, 5)));
    file_matches_memory(&ctx, &mut app, &dir);
}

#[test]
fn a_narrow_bar_has_comment_in_its_more_menu() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("narrow");
    let dir = _dir_guard.to_path_buf();
    let mut app = two_views(&ctx);
    let tak = dir.join("a.takm");
    let (_tx, rx) = std::sync::mpsc::channel();
    app.views[1].show(views::sample_data(tak.to_str().unwrap(), &["M"]), rx, 20, 1.0, 0.0);
    app.views[1].comments.take_load(load_c(&tak));
    app.views[1].select(0, false);
    frame_with(&ctx, &mut app, vec![]);
    wait_comment_ids(&ctx, &mut app, 1);
    let r = app.views[1].scene_rect;
    let dots = egui::pos2(r.right() - 6.0 - 15.0, r.bottom() + playback::TRANSPORT_TOP + 12.0);
    let out = click_at(&ctx, &mut app, dots);
    let item = text_rects(&out, "Comment").into_iter().find(|t| t.top() > 0.0).expect("Comment in the ⋯ menu");
    click_at(&ctx, &mut app, item.center());
    assert_eq!(app.views[1].comments.list.len(), 1);
    until_saved(&ctx, &mut app);
    assert_eq!(file_events(&dir).len(), 1);
}

#[test]
fn takes_under_the_repository_input_folder_get_no_comment_file() {
    let ctx = egui::Context::default();
    let _root_guard = comment_dir("input_repo");
    let root = _root_guard.to_path_buf();
    std::fs::create_dir_all(root.join("apps")).unwrap();
    std::fs::create_dir_all(root.join("input").join("raw")).unwrap();
    std::fs::write(root.join("AGENTS.md"), "x").unwrap();
    std::fs::write(root.join("apps").join("AGENTS.md"), "x").unwrap();
    let mut app = comment_app(&ctx, &root.join("input").join("raw"), false);
    app.views[0].select(0, false);
    let why = app.comment_ready(0).unwrap_err();
    assert!(why.contains("input/"), "{why}");
    let out = frame_with(&ctx, &mut app, vec![]);
    let button = text_rects(&out, "Comment");
    click_at(&ctx, &mut app, button[0].center());
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::M)]);
    frame_with(&ctx, &mut app, vec![]);
    assert!(app.views[0].comments.list.is_empty(), "neither the button nor M");
    assert!(no_events(&root.join("input").join("raw").join("a.takm")));
    assert!(app.comments.writer.is_none(), "nothing was sent to be written");
}

#[test]
fn a_click_on_a_block_goes_there_and_a_drag_from_it_picks_a_range() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("block_click");
    let dir = _dir_guard.to_path_buf();
    two_comments_on_disk(&dir);
    let mut app = comment_app(&ctx, &dir, false);
    assert_eq!(ids(&app), vec![1, 2]);
    let bar = Bar::of(&app, 0);
    app.views[0].range = Some((0, 1));
    click_at(&ctx, &mut app, bar.band(4.6));
    let v = &app.views[0];
    assert_eq!(v.pb.frame, 3, "to the comment's first frame");
    assert_eq!((v.selected.clone(), v.primary), (BTreeSet::from([0, 1]), Some(1)), "its markers by name, the missing one skipped, the first found is primary");
    assert_eq!(v.range, Some((0, 1)), "a block click leaves the range");
    // A drag that starts on a block picks a range; the frame stays.
    drag(&ctx, &mut app, bar.band(4.0), bar.band(8.0));
    assert_eq!((app.views[0].range, app.views[0].pb.frame), (Some((4, 8)), 3));
    // A one-frame comment (8) is clickable too; empty band still clears the range.
    app.views[0].pb.set_frame(0, 0.0);
    click_at(&ctx, &mut app, bar.band(8.0));
    assert_eq!((app.views[0].pb.frame, app.views[0].primary), (8, Some(0)));
    click_at(&ctx, &mut app, bar.band(1.0));
    assert_eq!(app.views[0].range, None);
    // The file was only read.
    assert_eq!(file_events(&dir).len(), 2);
}

#[test]
fn a_right_click_on_a_block_deletes_it_at_once_the_one_in_the_row_under_the_pointer() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("delete");
    let dir = _dir_guard.to_path_buf();
    two_comments_on_disk(&dir);
    // Comment 3 (frames 4–5) overlaps comment 1 (3–6): since step 6 they share the band's
    // height, 1 in the upper row, 3 in the lower one.
    let three = Comment { id: 3, markers: vec!["N".into()], start: 4, end: 5, comment_type: String::new(), type_meaning: None, text: String::new() };
    let path = dir.join("a.takm");
    tail_append(&path, &[Event::of(EventKind::Add, &three, "t".into(), "a.tak|0".into())]).unwrap();
    let fixed = fixed_part(&path);
    let before = tak_core::takm::read_tail_text(&path).unwrap();
    let mut app = comment_app(&ctx, &dir, false);
    assert_eq!(ids(&app), vec![1, 2, 3]);
    let bar = Bar::of(&app, 0);
    let lower = bar.band(4.5) + egui::vec2(0.0, 2.5);
    let out = right_click_at(&ctx, &mut app, lower);
    assert_eq!(ids(&app), vec![1, 2], "no menu: the block under the pointer (3) is gone at once");
    assert!(text_rects(&out, "Delete").is_empty(), "no Delete menu any more");
    assert_eq!(app.views[0].pb.frame, 0, "a right click does not jump");
    assert_eq!(text_rects(&out, concat!("Comment 3 deleted · ", command_key!(), "+Z")).len(), 1, "a note in the status bar");
    // Comment 1 alone again: the full height, the middle of the band hits it.
    right_click_at(&ctx, &mut app, bar.band(4.5));
    assert_eq!(ids(&app), vec![2]);
    until_saved(&ctx, &mut app);
    let after = tak_core::takm::read_tail_text(&path).unwrap();
    assert!(after.starts_with(&before), "earlier lines are untouched");
    assert_fixed_part_preserved(&path, &fixed);
    let ev = file_events(&dir);
    assert_eq!(ev.len(), 5);
    assert_eq!((ev[3].kind, ev[3].id, ev[3].start, ev[3].end), (comments::Kind::Delete, 3, 4, 5), "a delete line with the comment's fields");
    assert_eq!((ev[4].kind, ev[4].id, ev[4].markers.len()), (comments::Kind::Delete, 1, 3));
    // Read again (the file opened later): still only comment 2, and the next id is 4.
    let again = comment_app(&ctx, &dir, false);
    assert_eq!((ids(&again), again.views[0].comments.list.next_id()), (vec![2], 4));
}

#[test]
fn overlapping_blocks_have_rows_and_a_click_or_right_click_hits_the_one_in_its_row() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("band_rows");
    let dir = _dir_guard.to_path_buf();
    // Three comments over frames 3–6: three rows (by start frame), 10/3 pt each.
    comments_on_disk(&dir, &[(1, &["M"], 1, 8), (2, &["N"], 2, 7), (3, &[], 3, 6)]);
    let mut app = comment_app(&ctx, &dir, false);
    let bar = Bar::of(&app, 0);
    let row = |k: f32| bar.band(4.5) + egui::vec2(0.0, -5.0 + 10.0 / 3.0 * (k + 0.5));
    let out = frame_with(&ctx, &mut app, vec![]);
    let blocks = filled(&out, theme::COMMENT).into_iter().filter(|r| (r.center().y - bar.band_y).abs() < playback::BAND_H / 2.0).collect::<Vec<_>>();
    assert_eq!(blocks.len(), 3, "{blocks:?}");
    assert!(blocks.iter().all(|r| (r.height() - 10.0 / 3.0).abs() < 0.01), "{blocks:?}");
    for (k, (id, frame)) in [(1, 1), (2, 2), (3, 3)].into_iter().enumerate() {
        tap(&ctx, &mut app, row(k as f32));
        assert_eq!((app.views[0].picked, app.views[0].pb.frame), (Some(id), frame), "row {k}");
    }
    // The middle row's right click deletes 2; 1 and 3 still overlap: two rows.
    right_click_at(&ctx, &mut app, row(1.0));
    assert_eq!(ids(&app), vec![1, 3]);
    right_click_at(&ctx, &mut app, bar.band(4.5) + egui::vec2(0.0, 2.5));
    assert_eq!(ids(&app), vec![1], "the lower of two rows: 3");
    // Alone: the full height, as before.
    let out = frame_with(&ctx, &mut app, vec![]);
    let blocks = filled(&out, theme::COMMENT).into_iter().filter(|r| (r.center().y - bar.band_y).abs() < playback::BAND_H / 2.0).collect::<Vec<_>>();
    assert_eq!(blocks.iter().map(|r| r.height()).collect::<Vec<_>>(), vec![playback::BAND_H - 2.0]);
    right_click_at(&ctx, &mut app, bar.band(4.5));
    assert!(ids(&app).is_empty());
    until_saved(&ctx, &mut app);
}

#[test]
fn the_marker_graph_shows_the_comments_of_its_marker_and_follows_add_edit_delete_and_undo() {
    use crate::ui::graph::{SPAN_FILL, SPAN_FILL_PICKED};
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("graph_spans");
    let dir = _dir_guard.to_path_buf();
    let mut app = comment_app(&ctx, &dir, false);
    app.set_graph_float(true);
    let m = app.views[0].data.as_ref().unwrap().markers.iter().position(|x| x.name == "M").unwrap();
    app.views[0].select(m, false);
    // (plain bands, selected bands) painted in the floating graph.
    let bands = |ctx: &egui::Context, app: &mut TakViewerApp| {
        let out = frame_with(ctx, app, vec![]);
        let (plain, picked) = (filled(&out, SPAN_FILL), filled(&out, SPAN_FILL_PICKED));
        assert!(plain.iter().chain(&picked).all(|r| r.width() >= 2.0 - 1e-3), "{plain:?} {picked:?}");
        (plain.len(), picked.len())
    };
    assert_eq!(bands(&ctx, &mut app), (0, 0), "no comments: no bands");
    assert!(app.views[0].graph_rect.is_some(), "the floating graph is up");
    // M on frame 3 with M selected: comment 1, selected, in the graph at once.
    app.views[0].pb.set_frame(3, 0.0);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::M)]);
    assert_eq!((ids(&app), app.views[0].picked), (vec![1], Some(1)));
    assert_eq!(bands(&ctx, &mut app), (0, 1), "a one-frame comment, selected");
    app.views[0].pb.set_frame(6, 0.0);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::M)]);
    assert_eq!(bands(&ctx, &mut app), (1, 1), "1 plain, 2 selected");
    undo_key(&ctx, &mut app);
    assert_eq!((ids(&app), app.views[0].picked), (vec![1], Some(1)));
    assert_eq!(bands(&ctx, &mut app), (0, 1), "undo took 2 away");
    redo_key(&ctx, &mut app);
    assert_eq!(bands(&ctx, &mut app), (1, 1), "redo brought it back");
    // An edit that takes M off comment 1: gone from M's graph.
    let one = Comment { id: 1, markers: vec!["N".into()], start: 3, end: 3, comment_type: String::new(), type_meaning: None, text: String::new() };
    app.views[0].comments.list.apply(&Event::of(EventKind::Edit, &one, "t".into(), "a.tak|0".into()));
    assert_eq!(bands(&ctx, &mut app), (0, 1));
    // A comment without markers: not in the graph.
    let none = Comment { id: 9, markers: vec![], start: 0, end: 9, comment_type: String::new(), type_meaning: None, text: String::new() };
    app.views[0].comments.list.apply(&Event::of(EventKind::Add, &none, "t".into(), "a.tak|0".into()));
    assert_eq!(bands(&ctx, &mut app), (0, 1));
    // Delete 2 with a right click on its block (frame 6, the lower row under 9): no bands.
    let bar = Bar::of(&app, 0);
    right_click_at(&ctx, &mut app, bar.band(6.0) + egui::vec2(0.0, 2.5));
    assert_eq!(ids(&app), vec![1, 9]);
    assert_eq!(bands(&ctx, &mut app), (0, 0));
    until_saved(&ctx, &mut app);
}
