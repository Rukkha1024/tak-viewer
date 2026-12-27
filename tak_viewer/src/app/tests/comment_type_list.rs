use crate::app::*;
use super::support::*;

/// The item highlighted in the open list (None: no list, or nothing highlighted).
fn highlighted(app: &TakViewerApp) -> Option<String> {
    app.comment_edit.as_ref().filter(|e| e.field == Field::Type && comment_list::type_choices(&tak_core::comment_types::TypeList::default()).any(|value| value == e.choice)).map(|e| e.choice.clone())
}

/// Whether `text` was painted with its left end inside `r`.
fn text_in_box(out: &egui::FullOutput, text: &str, r: egui::Rect) -> bool {
    text_rects(out, text).iter().any(|t| r.contains(t.left_center() + egui::vec2(1.0, 0.0)))
}

#[test]
fn every_row_has_a_type_box_and_one_click_opens_the_list_under_it() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("tab_type");
    let dir = _dir_guard.to_path_buf();
    typed_on_disk(&dir, &[(1, 1, "File bad"), (2, 2, ""), (3, 3, "Needs visual check"), (4, 4, "Marker swap"), (5, 5, "Keep this only"), (6, 6, "Range OK")]);
    let mut app = comments_tab_app(&ctx, &dir, false);
    let place = place_of(&app, Pane::Comments);
    // Every row: its box with the short form (`—` for none, an unknown value as written).
    let out = frame_with(&ctx, &mut app, vec![]);
    let rows = app.comment_rows.clone();
    assert_eq!(rows.len(), 6);
    for (id, short) in [(1, "File bad"), (2, "—"), (3, "Needs visual check"), (4, "Marker swap"), (5, "Keep this only"), (6, "Range OK")] {
        let b = comment_list::type_box_of(rows.iter().find(|r| r.0 == id).unwrap().1);
        assert!(text_in_box(&out, short, b), "{short} in the box of row {id}");
    }
    assert!(text_rects(&out, "None").is_empty(), "None appears only in the dropdown");
    assert!(app.type_items.is_empty() && list_open(&app).is_none());
    // Current types sort before retired and unknown ones.
    let h = header(&ctx, &mut app, "Type");
    tap(&ctx, &mut app, h);
    assert_eq!(shown_ids(&ctx, &mut app), vec![2, 1, 6, 5, 4, 3]);
    let h = header(&ctx, &mut app, "Type ▲");
    tap(&ctx, &mut app, h);
    assert_eq!(shown_ids(&ctx, &mut app), vec![3, 4, 5, 6, 1, 2]);
    let h = header(&ctx, &mut app, "Type ▼");
    tap(&ctx, &mut app, h);
    assert_eq!(shown_ids(&ctx, &mut app), vec![2, 1, 6, 5, 4, 3]);
    // One click on the box of comment 6 (a middle row): it is selected and gone to (a row
    // click), and its list opens next to the box: the full names in
    // the one order, None last, its type highlighted. Nothing written.
    let lines = line_count(&dir);
    let f0 = app.views[0].pb.frame;
    open_type_list(&ctx, &mut app, 6);
    assert_eq!((list_open(&app), picked(&app), app.views[0].pb.frame), (Some(6), Some(6), f0), "selected, not gone to (v0.27.3)");
    let out = frame_with(&ctx, &mut app, vec![]);
    assert_eq!(text_rects(&out, "Comment 6 type · ↑ ↓ Enter · Esc close").len(), 1, "the line at the top");
    let items = app.type_items.clone();
    assert!(items.iter().map(|i| i.0.as_str()).eq(comment_list::type_choices(&tak_core::comment_types::TypeList::default())));
    let bx = comment_list::type_box_of(row_of(&ctx, &mut app, 6));
    let list = items.iter().fold(egui::Rect::NOTHING, |a, i| a.union(i.1));
    assert!(ctx.screen_rect().contains_rect(list) && place.x_range().contains(list.left()) && place.x_range().contains(list.right()));
    assert!(((list.top() - bx.bottom()) - 3.0).abs() <= 1.0 || ((bx.top() - list.bottom()) - 3.0).abs() <= 1.0,
        "opens beside the box: {list:?} / {bx:?}");
    for k in 1..items.len() {
        assert!(items[k].1.top() >= items[k - 1].1.bottom() - 0.5, "top to bottom");
    }
    for name in comment_list::type_choices(&tak_core::comment_types::TypeList::default()).map(comment_list::item_name) {
        assert!(text_rects(&out, name).iter().any(|t| list.contains(t.center())), "{name} in the list");
    }
    assert_eq!(highlighted(&app).as_deref(), Some("Range OK"), "the current one highlighted");
    until_saved(&ctx, &mut app);
    assert_eq!(line_count(&dir), lines, "opening writes nothing");
    // A click elsewhere in a row (not on the box) is a plain row click: the list closes and
    // that comment is selected; no list opens for it.
    let [_, frames3, _, _] = cells_of(&ctx, &mut app, 3);
    tap(&ctx, &mut app, frames3);
    assert_eq!((list_open(&app), picked(&app), app.views[0].pb.frame), (None, Some(3), f0));
    tap(&ctx, &mut app, frames3);
    assert_eq!(list_open(&app), None, "only the box opens the list");
    // A double click on a closed box opens it (the second click keeps it open); no move.
    let b = comment_list::type_point(row_of(&ctx, &mut app, 1));
    double_click(&ctx, &mut app, b);
    assert_eq!((list_open(&app), picked(&app), app.views[0].pb.frame), (Some(1), Some(1), f0));
    // A double click on Markers / Frames / Comment still edits that cell (the first click
    // closes the list); no move.
    let cells = cells_of(&ctx, &mut app, 1);
    for (at, field) in cells[..3].iter().zip([Field::Markers, Field::Frames, Field::Text]) {
        double_click(&ctx, &mut app, *at);
        assert_eq!(app.comment_edit.as_ref().map(|e| (e.id, e.field)), Some((1, field)));
        assert_eq!(app.views[0].pb.frame, f0);
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
        assert!(app.comment_edit.is_none());
    }
    until_saved(&ctx, &mut app);
    assert_eq!(line_count(&dir), lines, "nothing written");
}

#[test]
fn a_click_on_an_item_saves_at_once_and_ctrl_z_takes_it_back() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("type_pick");
    let dir = _dir_guard.to_path_buf();
    typed_on_disk(&dir, &[(1, 1, "File bad"), (2, 2, ""), (3, 3, "Needs visual check"), (4, 4, "")]);
    let mut app = comments_tab_app(&ctx, &dir, false);
    let f0 = app.views[0].pb.frame;
    open_type_list(&ctx, &mut app, 2);
    assert_eq!(highlighted(&app).as_deref(), Some(""), "none: None highlighted");
    let (lines, acts, rev) = (line_count(&dir), app.history.actions.len(), app.views[0].comments.list.revision());
    // Range OK: saved at once (one edit line, one action), the list closes; the click
    // does not reach the row under the list.
    let at = item_at(&ctx, &mut app, "Range OK");
    tap(&ctx, &mut app, at);
    assert_eq!((list_open(&app), type_of(&app, 2).as_str()), (None, "Range OK"));
    assert_eq!((picked(&app), app.views[0].pb.frame), (Some(2), f0), "the row under the list got nothing");
    assert_eq!(note(&app), "Comment 2 · Range OK");
    assert_eq!(app.history.actions.len(), acts + 1);
    assert_eq!(app.history.kinds().last().map(String::as_str), Some("Comment"));
    assert!(app.views[0].comments.list.revision() != rev, "the list and the band are made again");
    until_saved(&ctx, &mut app);
    assert_eq!(line_count(&dir), lines + 1);
    let last = file_events(&dir).pop().unwrap();
    assert_eq!((last.kind, last.id, last.comment_type.as_str()), (comments::Kind::Edit, 2, "Range OK"));
    file_matches_memory(&ctx, &mut app, &dir);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(text_in_box(&out, "Range OK", comment_list::type_box_of(row_of(&ctx, &mut app, 2))), "the box shows it");
    // Ctrl+Z / Ctrl+Y.
    undo_key(&ctx, &mut app);
    assert_eq!((type_of(&app, 2).as_str(), note(&app).as_str()), ("", "Undo · Comment 2 edited"));
    redo_key(&ctx, &mut app);
    assert_eq!(type_of(&app, 2), "Range OK");
    file_matches_memory(&ctx, &mut app, &dir);
    // The same type again: no line, no action; the list closes.
    open_type_list(&ctx, &mut app, 2);
    let (lines, acts) = (line_count(&dir), app.history.actions.len());
    let at = item_at(&ctx, &mut app, "Range OK");
    tap(&ctx, &mut app, at);
    until_saved(&ctx, &mut app);
    assert_eq!((list_open(&app), line_count(&dir), app.history.actions.len()), (None, lines, acts));
    // None takes the type off; File bad on another comment.
    open_type_list(&ctx, &mut app, 3);
    let at = item_at(&ctx, &mut app, "");
    tap(&ctx, &mut app, at);
    assert_eq!(type_of(&app, 3), "");
    open_type_list(&ctx, &mut app, 4);
    let at = item_at(&ctx, &mut app, "File bad");
    tap(&ctx, &mut app, at);
    assert_eq!(type_of(&app, 4), "File bad");
    file_matches_memory(&ctx, &mut app, &dir);
}

#[test]
fn up_down_and_enter_pick_with_the_keys_and_esc_closes_without_change() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("type_keys");
    let dir = _dir_guard.to_path_buf();
    typed_on_disk(&dir, &[(1, 1, ""), (2, 2, comments::TYPES.last().unwrap()), (3, 3, "Later kind")]);
    let mut app = comments_tab_app(&ctx, &dir, false);
    open_type_list(&ctx, &mut app, 2);
    let (frame, lines, acts) = (app.views[0].pb.frame, line_count(&dir), app.history.actions.len());
    // ↓ to None (stops there), ↑ ↑ to the penultimate type; the frame stays (↑ ↓ go to the list).
    let mut seen = vec![];
    for key in [Key::ArrowDown, Key::ArrowDown, Key::ArrowUp, Key::ArrowUp] {
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, key)]);
        seen.push(highlighted(&app).unwrap());
    }
    let last = comments::TYPES[comments::TYPES.len() - 1];
    let previous = comments::TYPES[comments::TYPES.len() - 2];
    assert_eq!(seen, ["", "", last, previous]);
    assert_eq!((app.views[0].pb.frame, type_of(&app, 2).as_str()), (frame, last), "not saved yet");
    // Enter picks it: one edit line, one action, the list closes.
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Enter)]);
    until_saved(&ctx, &mut app);
    assert_eq!((list_open(&app), type_of(&app, 2).as_str()), (None, previous));
    assert_eq!((line_count(&dir), app.history.actions.len(), app.history.kinds().len()), (lines + 1, acts + 1, 1));
    // Esc: closed with nothing changed, no action; the Esc does not also clear the
    // selection.
    open_type_list(&ctx, &mut app, 2);
    let (lines, acts) = (line_count(&dir), app.history.actions.len());
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::ArrowUp)]);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    until_saved(&ctx, &mut app);
    assert_eq!((list_open(&app), type_of(&app, 2).as_str(), picked(&app)), (None, previous, Some(2)));
    assert_eq!((line_count(&dir), app.history.actions.len()), (lines, acts));
    // A value the app does not know: the list opens with nothing highlighted; Enter changes
    // nothing; ↓ starts at the first item, and any item replaces the value.
    open_type_list(&ctx, &mut app, 3);
    assert_eq!((list_open(&app), highlighted(&app)), (Some(3), None));
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Enter)]);
    until_saved(&ctx, &mut app);
    assert_eq!((type_of(&app, 3).as_str(), line_count(&dir)), ("Later kind", lines));
    open_type_list(&ctx, &mut app, 3);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::ArrowDown)]);
    assert_eq!(highlighted(&app).as_deref(), Some("File bad"));
    let at = item_at(&ctx, &mut app, "Range bad");
    tap(&ctx, &mut app, at);
    assert_eq!(type_of(&app, 3), "Range bad");
    // With the list closed, ↑ ↓ step frames as always.
    let f = app.views[0].pb.frame;
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::ArrowUp)]);
    assert_ne!(app.views[0].pb.frame, f);
    file_matches_memory(&ctx, &mut app, &dir);
}

#[test]
fn a_click_or_the_wheel_outside_the_list_closes_it_and_still_does_its_job() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("type_outside");
    let dir = _dir_guard.to_path_buf();
    typed_on_disk(&dir, &[(1, 1, ""), (2, 2, "")]);
    let mut app = comments_tab_app(&ctx, &dir, false);
    let lines = line_count(&dir);
    // A click in the bar's seek zone: closed, and the frame moves.
    open_type_list(&ctx, &mut app, 1);
    let bar = Bar::of(&app, 0);
    tap(&ctx, &mut app, bar.seek(5.0));
    assert_eq!((list_open(&app), app.views[0].pb.frame, type_of(&app, 1).as_str()), (None, 5, ""));
    // A click on another row: closed, and that row is selected (not gone to, v0.27.3).
    open_type_list(&ctx, &mut app, 1);
    let [_, frames2, _, _] = cells_of(&ctx, &mut app, 2);
    tap(&ctx, &mut app, frames2);
    assert_eq!((list_open(&app), picked(&app), app.views[0].pb.frame), (None, Some(2), 5));
    // A click on the box whose list is open closes it (and is that row's click).
    open_type_list(&ctx, &mut app, 1);
    let b = comment_list::type_point(row_of(&ctx, &mut app, 1));
    tap(&ctx, &mut app, b);
    assert_eq!((list_open(&app), picked(&app)), (None, Some(1)));
    // The wheel closes it.
    open_type_list(&ctx, &mut app, 1);
    frame_with(&ctx, &mut app, vec![egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: egui::vec2(0.0, 1.0), modifiers: Modifiers::NONE }]);
    assert_eq!(list_open(&app), None);
    // Another box above the list: close this list and open that one's.
    open_type_list(&ctx, &mut app, 2);
    open_type_list(&ctx, &mut app, 1);
    assert_eq!((list_open(&app), picked(&app)), (Some(1), Some(1)));
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    until_saved(&ctx, &mut app);
    assert_eq!((type_of(&app, 1), type_of(&app, 2), line_count(&dir)), (String::new(), String::new(), lines), "nothing written");
}

#[test]
fn the_list_of_the_last_row_on_screen_opens_upward_inside_the_tab() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("type_last_row");
    let dir = _dir_guard.to_path_buf();
    let defaults = tak_core::comment_types::TypeList::default();
    let types: Vec<_> = comment_list::type_choices(&defaults).collect();
    let list: Vec<_> = (1..=60u64).map(|k| (k, (k % 10) as i64, types[k as usize % types.len()])).collect();
    typed_on_disk(&dir, &list);
    let mut app = comments_tab_app(&ctx, &dir, false);
    let place = place_of(&app, Pane::Comments);
    let out = frame_with(&ctx, &mut app, vec![]);
    let rows = app.comment_rows.clone();
    assert!(rows.len() < 60, "the tab is full of rows: {}", rows.len());
    // A box in every row on screen.
    for (id, row) in &rows {
        let kind = types[*id as usize % types.len()];
        let short = if kind.is_empty() { "—" } else { kind };
        let b = comment_list::type_box_of(*row);
        if place.contains_rect(b) {
            assert!(text_in_box(&out, short, b), "{short} in row {id}");
        }
    }
    // The last row whose box can be clicked.
    let (id, row) = rows.iter().filter(|r| place.contains(comment_list::type_point(r.1))).max_by(|a, b| a.1.top().total_cmp(&b.1.top())).copied().unwrap();
    assert!(place.bottom() - row.bottom() < 4.0 * comment_list::ITEM_H, "near the bottom: {row:?} in {place:?}");
    open_type_list(&ctx, &mut app, id);
    assert_eq!(list_open(&app), Some(id));
    let bx = comment_list::type_box_of(row_of(&ctx, &mut app, id));
    let list = app.type_items.iter().fold(egui::Rect::NOTHING, |a, i| a.union(i.1));
    assert!(place.contains_rect(list), "inside the tab: {list:?} in {place:?}");
    assert!(list.bottom() <= bx.top() + 0.5 && list.bottom() >= bx.top() - 6.0, "right above the box: {list:?} / {bx:?}");
    // Its items can be clicked there.
    let at = item_at(&ctx, &mut app, "File bad");
    tap(&ctx, &mut app, at);
    assert_eq!(type_of(&app, id), "File bad");
}

#[test]
fn where_comments_cannot_be_written_the_boxes_are_dim_and_a_click_is_a_row_click() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("type_off");
    let dir = _dir_guard.to_path_buf();
    // Keep a retired type on disk to check its stored label in the read-only view.
    typed_on_disk(&dir, &[(1, 3, "Jitter"), (2, 5, "")]);
    let before = std::fs::read(dir.join("a.takm")).unwrap();
    let mut app = comments_tab_app(&ctx, &dir, true);
    let why = app.comment_writable(0).expect_err("a command run");
    let out = frame_with(&ctx, &mut app, vec![]);
    assert_eq!(text_rects(&out, &format!("고칠 수 없어요: {why} · Double-click # to jump")).len(), 1, "the reason at the top");
    for (id, short) in [(1, "Jitter"), (2, "—")] {
        assert!(text_in_box(&out, short, comment_list::type_box_of(row_of(&ctx, &mut app, id))), "{short} still shown");
    }
    // A click or a double click on a box: a row click (select, no move), no list.
    let f0 = app.views[0].pb.frame;
    let b = comment_list::type_point(row_of(&ctx, &mut app, 2));
    tap(&ctx, &mut app, b);
    assert_eq!((list_open(&app), picked(&app), app.views[0].pb.frame), (None, Some(2), f0));
    double_click(&ctx, &mut app, b);
    assert_eq!((list_open(&app), app.views[0].pb.frame), (None, f0));
    // `--edit-comment 1:type` (agent pictures): the list is shown; a click on it writes
    // nothing.
    let v = &app.views[0];
    app.comment_edit = Some(comment_list::Edit::new(0, v.file_id, v.comments.list.get(1).unwrap(), 1, Field::Type, v.selection()));
    frame_with(&ctx, &mut app, vec![]);
    frame_with(&ctx, &mut app, vec![]);
    assert_eq!(app.type_items.len(), comments::TYPES.len() + 1, "shown for the picture");
    let at = item_at(&ctx, &mut app, "Range OK");
    tap(&ctx, &mut app, at);
    assert_eq!(type_of(&app, 1), "Jitter");
    assert!(app.comments.writer.is_none());
    assert_eq!(std::fs::read(dir.join("a.takm")).unwrap(), before, "nothing written");
}
