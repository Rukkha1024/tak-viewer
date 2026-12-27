use crate::app::*;
use super::support::*;

#[test]
fn comment_edit_routes_survive_double_click_enter_click_away_and_escape() {
    let ctx = egui::Context::default();
    let dir = comment_dir("action_comment_cells");
    two_comments_on_disk(&dir);
    let mut app = comments_tab_app(&ctx, &dir, false);
    app.start_test_action_log(&ctx, dir.join("comment_log"));
    for (id, key) in [(1, Some(Key::Enter)), (2, None), (1, Some(Key::Escape))] {
        let [_, _, cell, _] = cells_of(&ctx, &mut app, id);
        double_click(&ctx, &mut app, cell);
        frame_with(&ctx, &mut app, vec![]);
        assert!(app.comment_edit.is_some());
        frame_with(&ctx, &mut app, vec![egui::Event::Text("changed".into())]);
        if let Some(key) = key {
            run_frame(&ctx, &mut app, &[(Modifiers::NONE, key)]);
        } else {
            let [_, other, _, _] = cells_of(&ctx, &mut app, 1);
            tap(&ctx, &mut app, other);
        }
        assert!(app.comment_edit.is_none());
        until_saved(&ctx, &mut app);
    }
    let path = app.finish_action_log().unwrap().unwrap();
    let rows: Vec<_> = std::fs::read_to_string(path).unwrap().lines()
        .map(|s| serde_json::from_str::<serde_json::Value>(s).unwrap())
        .filter(|v| matches!(v["kind"].as_str(), Some("comment_edit_start" | "comment_edit" | "comment_edit_cancel")))
        .collect();
    let expected = [
        ("comment_edit_start", "mouse", "list"), ("comment_edit", "keyboard", "text_field"),
        ("comment_edit_start", "mouse", "list"), ("comment_edit", "mouse", "text_field"),
        ("comment_edit_start", "mouse", "list"), ("comment_edit_cancel", "keyboard", "text_field"),
    ];
    assert_eq!(rows.len(), expected.len(), "{rows:?}");
    for (row, (kind, by, via)) in rows.iter().zip(expected) {
        assert_eq!(row["kind"], kind);
        assert_eq!(row["source"]["by"], by);
        assert_eq!(row["source"]["via"], via);
        assert!(row["source"]["shortcut"].is_null());
    }
}

/// One frame with these events and Shift held or not.
fn frame_shift(ctx: &egui::Context, app: &mut TakViewerApp, events: Vec<egui::Event>, shift: bool) -> egui::FullOutput {
    let screen = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1600.0, 960.0));
    let modifiers = if shift { Modifiers::SHIFT } else { Modifiers::NONE };
    ctx.run(egui::RawInput { screen_rect: Some(screen), focused: true, modifiers, events, ..Default::default() }, |ctx| app.frame(ctx))
}

/// Press at `from` (a press of its own, not part of a double click) and move to `to` in
/// steps, Shift held or not; the button stays down. The last frame's output.
fn press_and_move(ctx: &egui::Context, app: &mut TakViewerApp, from: egui::Pos2, to: egui::Pos2, shift: bool) -> egui::FullOutput {
    idle(ctx, app);
    press_and_move_now(ctx, app, from, to, shift)
}

/// `press_and_move` without the idle frames before it.
fn press_and_move_now(ctx: &egui::Context, app: &mut TakViewerApp, from: egui::Pos2, to: egui::Pos2, shift: bool) -> egui::FullOutput {
    let down = egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE };
    frame_shift(ctx, app, vec![egui::Event::PointerMoved(from)], shift);
    frame_shift(ctx, app, vec![down], shift);
    move_to(ctx, app, from, to, shift)
}

/// The button still down: move from `from` to `to` in steps. The last frame's output.
fn move_to(ctx: &egui::Context, app: &mut TakViewerApp, from: egui::Pos2, to: egui::Pos2, shift: bool) -> egui::FullOutput {
    for i in 1..=8 {
        frame_shift(ctx, app, vec![egui::Event::PointerMoved(from.lerp(to, i as f32 / 8.0))], shift);
    }
    frame_shift(ctx, app, vec![], shift)
}

/// Let go of the button at `at`, then one more frame.
fn let_go(ctx: &egui::Context, app: &mut TakViewerApp, at: egui::Pos2) {
    let up = egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE };
    frame_with(ctx, app, vec![up]);
    frame_with(ctx, app, vec![]);
}

/// The boxes of the Frames edit of comment `id` (start, end).
fn frame_boxes_of(ctx: &egui::Context, app: &mut TakViewerApp, id: u64) -> (egui::Rect, egui::Rect) {
    let [s, e, _] = comment_list::box_rects(row_of(ctx, app, id));
    (s, e)
}

/// The typed boxes of the edit going on (start, end).
fn boxes_text(app: &TakViewerApp) -> (String, String) {
    let e = app.comment_edit.as_ref().expect("an edit");
    (e.start.clone(), e.end.clone())
}

#[test]
fn a_dragged_frame_box_moves_its_number_and_the_view_and_enter_saves_it_as_one_action() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("tab_scrub");
    let dir = _dir_guard.to_path_buf();
    let mut app = long_tab_app(&ctx, &dir);
    let up = egui::vec2(0.0, -1.0);
    // Double click Frames: the edit; the view stays at 1500 (v0.27.3: only `#` goes there).
    let [_, frames, _, _] = cells_of(&ctx, &mut app, 1);
    double_click(&ctx, &mut app, frames);
    assert_eq!(app.comment_edit.as_ref().map(|e| e.field), Some(Field::Frames));
    assert_eq!(app.views[0].pb.frame, 1500);
    let kinds = app.history.actions.clone();
    let (s, e) = frame_boxes_of(&ctx, &mut app, 1);
    // Start box 40 pt up: +40, the view is at that frame while the button is still down,
    // and the band block of comment 1 is drawn from 1040.
    let out = press_and_move(&ctx, &mut app, s.center(), s.center() + up * 40.0, false);
    assert_eq!(boxes_text(&app), ("1040".to_owned(), "1200".to_owned()));
    assert_eq!((app.views[0].pb.frame, app.views[0].pb.playing), (1040, false), "the view follows, paused");
    let bar = Bar::of(&app, 0);
    let x = |f: i64| playback::x_of_frame(f, 0, 2999, bar.left, bar.width);
    let block = |out: &egui::FullOutput, a: i64, b: i64| filled(out, theme::COMMENT).iter().any(|r| (r.left() - x(a)).abs() < 0.6 && (r.right() - x(b)).abs() < 0.6);
    assert!(block(&out, 1040, 1200), "the band shows the dragged start: {:?}", filled(&out, theme::COMMENT));
    // Back down past the press: 10 pt below it = −10 from where it started.
    move_to(&ctx, &mut app, s.center() + up * 40.0, s.center() - up * 10.0, false);
    assert_eq!((boxes_text(&app).0.as_str(), app.views[0].pb.frame), ("990", 990));
    let_go(&ctx, &mut app, s.center() - up * 10.0);
    assert!(app.comment_edit.is_some(), "letting go does not end the edit");
    assert_eq!(app.history.actions, kinds, "nothing recorded while the edit is on");
    // End box with Shift: 8 pt up = +80; 3 pt right = +30.
    press_and_move(&ctx, &mut app, e.center(), e.center() + up * 8.0 + egui::vec2(3.0, 0.0), true);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert_eq!(boxes_text(&app), ("990".to_owned(), "1310".to_owned()));
    assert_eq!(app.views[0].pb.frame, 1310, "the view follows the end box too");
    assert!(block(&out, 990, 1310));
    let_go(&ctx, &mut app, e.center() + up * 8.0 + egui::vec2(3.0, 0.0));
    assert_eq!(app.history.actions, kinds);
    // A plain click still puts the caret in the box for typing.
    tap(&ctx, &mut app, e.center());
    assert!(ctx.wants_keyboard_input(), "a click without a drag types");
    type_over(&ctx, &mut app, "1305");
    assert_eq!(app.views[0].pb.frame, 1310, "typing does not move the view");
    // Enter: saved exactly, the view stays, one action = the edit + the frame move.
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Enter)]);
    frame_with(&ctx, &mut app, vec![]);
    assert!(app.comment_edit.is_none());
    assert_eq!((comment(&app, 1).start, comment(&app, 1).end, app.views[0].pb.frame), (990, 1305, 1310));
    let mut want = kinds.clone();
    want.push("Comment+Frame".into());
    assert_eq!(app.history.actions, want);
    until_saved(&ctx, &mut app);
    let last = file_events(&dir).pop().unwrap();
    assert_eq!((last.kind, last.id, last.start, last.end), (comments::Kind::Edit, 1, 990, 1305));
    file_matches_memory(&ctx, &mut app, &dir);
    // One Ctrl+Z: the comment and the frame as before the edit; Ctrl+Y: again.
    undo_key(&ctx, &mut app);
    assert_eq!((comment(&app, 1).start, comment(&app, 1).end, app.views[0].pb.frame), (1000, 1200, 1500));
    assert!(note(&app).contains("Comment 1 edited") && note(&app).contains("Frame 1500"), "{}", note(&app));
    assert_eq!(steps(&app, 0), (0, 1));
    redo_key(&ctx, &mut app);
    assert_eq!((comment(&app, 1).start, comment(&app, 1).end, app.views[0].pb.frame), (990, 1305, 1310));
    until_saved(&ctx, &mut app);
    file_matches_memory(&ctx, &mut app, &dir);
}

#[test]
fn a_dragged_frame_box_stops_at_the_file_ends_and_at_the_other_box_and_esc_puts_all_back() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("tab_scrub_ends");
    let dir = _dir_guard.to_path_buf();
    let mut app = long_tab_app(&ctx, &dir);
    let (up, right) = (egui::vec2(0.0, -1.0), egui::vec2(1.0, 0.0));
    let [_, frames, _, _] = cells_of(&ctx, &mut app, 1);
    double_click(&ctx, &mut app, frames);
    assert_eq!(app.views[0].pb.frame, 1500, "a double click on a cell does not move (v0.27.3)");
    let kinds = app.history.actions.clone();
    until_saved(&ctx, &mut app);
    let lines = line_count(&dir);
    let (s, e) = frame_boxes_of(&ctx, &mut app, 1);
    // Start box far left with Shift: it stops at the first frame, and comes back at once.
    let far = s.center() - right * 150.0;
    press_and_move(&ctx, &mut app, s.center(), far, true);
    assert_eq!((boxes_text(&app).0.as_str(), app.views[0].pb.frame), ("0", 0));
    move_to(&ctx, &mut app, far, far + right * 10.0, false);
    assert_eq!((boxes_text(&app).0.as_str(), app.views[0].pb.frame), ("10", 10), "10 pt back = 10");
    let_go(&ctx, &mut app, far + right * 10.0);
    // Start box far up: it stops at the end box's frame (they do not cross).
    press_and_move(&ctx, &mut app, s.center(), s.center() + up * 150.0, true);
    assert_eq!(boxes_text(&app), ("1200".to_owned(), "1200".to_owned()));
    let_go(&ctx, &mut app, s.center() + up * 150.0);
    // End box down: it stops at the start box's frame.
    press_and_move(&ctx, &mut app, e.center(), e.center() - up * 50.0, false);
    assert_eq!(boxes_text(&app), ("1200".to_owned(), "1200".to_owned()));
    let_go(&ctx, &mut app, e.center() - up * 50.0);
    // End box far up with Shift: it stops at the last frame.
    press_and_move(&ctx, &mut app, e.center(), e.center() + up * 200.0, true);
    assert_eq!((boxes_text(&app).1.as_str(), app.views[0].pb.frame), ("2999", 2999));
    let_go(&ctx, &mut app, e.center() + up * 200.0);
    assert_eq!(app.history.actions, kinds);
    // Esc: the numbers and the frame as before the dragging, no line, nothing to undo.
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    frame_with(&ctx, &mut app, vec![]);
    frame_with(&ctx, &mut app, vec![]);
    assert!(app.comment_edit.is_none());
    assert_eq!((comment(&app, 1).start, comment(&app, 1).end, app.views[0].pb.frame), (1000, 1200, 1500));
    assert_eq!((&app.history.actions, steps(&app, 0)), (&kinds, (0, 0)), "a cancelled edit leaves nothing to undo");
    until_saved(&ctx, &mut app);
    assert_eq!(line_count(&dir), lines);
    assert_eq!((picked(&app), sel(&app)), (Some(1), (vec![0], Some(0))));
}

#[test]
fn the_playback_bars_frame_box_drags_the_frame_as_one_action_and_still_types() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("bar_scrub");
    let dir = _dir_guard.to_path_buf();
    let mut app = long_tab_app(&ctx, &dir);
    let (up, right) = (egui::vec2(0.0, -1.0), egui::vec2(1.0, 0.0));
    let hot = || ctx.read_response(playback::frame_box_id(0).with("hot")).expect("the frame box is drawn").rect;
    let n = app.history.actions.len();
    let back = |app: &mut TakViewerApp| { app.views[0].pb.set_frame(1500, ctx.input(|i| i.time)); app.quiet(); };
    // 40 pt up = 40 frames later, while the button is down.
    let b = hot();
    press_and_move(&ctx, &mut app, b.center(), b.center() + up * 40.0, false);
    assert_eq!((app.views[0].pb.frame, app.views[0].pb.playing), (1540, false));
    move_to(&ctx, &mut app, b.center() + up * 40.0, b.center() + up * 40.0 - right * 15.0, false);
    assert_eq!(app.views[0].pb.frame, 1525, "left = earlier");
    let_go(&ctx, &mut app, b.center() + up * 40.0 - right * 15.0);
    assert_eq!(app.history.actions[n..], ["Frame"], "one drag = one action");
    back(&mut app);
    // A playing view pauses when the drag starts (from the frame it had reached then).
    idle(&ctx, &mut app);
    app.views[0].pb.play(ctx.input(|i| i.time));
    press_and_move_now(&ctx, &mut app, b.center(), b.center() + up * 40.0, false);
    let f = app.views[0].pb.frame;
    assert!(!app.views[0].pb.playing && (1540..1560).contains(&f), "paused at the drag: {f}");
    for _ in 0..30 {
        frame_shift(&ctx, &mut app, vec![], false);
    }
    assert_eq!(app.views[0].pb.frame, f, "still paused");
    let_go(&ctx, &mut app, b.center() + up * 40.0);
    assert_eq!(app.history.actions[n..], ["Frame", "Frame"], "playing and dragging = one action");
    back(&mut app);
    // Shift: 10 frames a point; the ends hold.
    let b = hot();
    press_and_move(&ctx, &mut app, b.center(), b.center() - up * 8.0, true);
    assert_eq!(app.views[0].pb.frame, 1420);
    move_to(&ctx, &mut app, b.center() - up * 8.0, b.center() - right * 200.0, true);
    assert_eq!(app.views[0].pb.frame, 0, "stops at the first frame");
    move_to(&ctx, &mut app, b.center() - right * 200.0, b.center() + up * 400.0, true);
    assert_eq!(app.views[0].pb.frame, 2999, "stops at the last frame");
    let_go(&ctx, &mut app, b.center() + up * 400.0);
    // A click without a drag types; Enter goes there, Esc does not.
    tap(&ctx, &mut app, hot().center());
    assert!(ctx.wants_keyboard_input(), "a click types");
    type_over(&ctx, &mut app, "2345");
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Enter)]);
    frame_with(&ctx, &mut app, vec![]);
    assert_eq!(app.views[0].pb.frame, 2345);
    assert!(!ctx.wants_keyboard_input());
    tap(&ctx, &mut app, hot().center());
    type_over(&ctx, &mut app, "7");
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    frame_with(&ctx, &mut app, vec![]);
    assert_eq!(app.views[0].pb.frame, 2345, "Esc: never mind");
}

#[test]
fn a_note_is_written_after_a_double_click_saved_with_enter_and_undone_with_another_line() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("tab_note");
    let dir = _dir_guard.to_path_buf();
    two_comments_on_disk(&dir);
    let mut app = comments_tab_app(&ctx, &dir, false);
    let text = |app: &TakViewerApp, id| app.views[0].comments.list.get(id).unwrap().text.clone();
    // A single click on the Comment cell is a row click (no box).
    let [_, _, cell, _] = cells_of(&ctx, &mut app, 1);
    tap(&ctx, &mut app, cell);
    assert!(app.comment_edit.is_none() && picked(&app) == Some(1));
    // A double click opens the note box with the keyboard.
    double_click(&ctx, &mut app, cell);
    frame_with(&ctx, &mut app, vec![]);
    assert!(app.comment_edit.is_some() && ctx.wants_keyboard_input(), "the note box has the keys");
    // App keys do nothing while it does (M, Space, →, V, Ctrl+Z, Ctrl+Y).
    app.views[0].range = Some((1, 2));
    app.quiet();
    let before = (app.views[0].pb.frame, app.views[0].pb.playing, app.views[0].range, ids(&app), app.history.actions.len());
    for (m, k) in [(Modifiers::NONE, Key::M), (Modifiers::NONE, Key::Space), (Modifiers::NONE, Key::ArrowRight), (Modifiers::NONE, Key::V), (ctrl(), Key::Z), (ctrl(), Key::Y)] {
        run_frame(&ctx, &mut app, &[(m, k)]);
    }
    assert_eq!((app.views[0].pb.frame, app.views[0].pb.playing, app.views[0].range, ids(&app), app.history.actions.len()), before, "no app key fired");
    assert!(app.hold.is_none());
    // Type (pasted line break, comma, quotes, Korean), Enter: saved as one line.
    frame_with(&ctx, &mut app, vec![egui::Event::Text("교정, \"swap\"\nnext".into())]);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Enter)]);
    frame_with(&ctx, &mut app, vec![]);
    assert!(app.comment_edit.is_none() && !ctx.wants_keyboard_input());
    assert_eq!(text(&app, 1), "교정, \"swap\" next");
    assert_eq!(app.views[0].range, Some((1, 2)), "the range stays");
    assert_eq!(app.history.kinds().last().map(String::as_str), Some("Comment"));
    // Esc in the box only cancels it: no line, no action, the range stays.
    let [_, _, cell2, _] = cells_of(&ctx, &mut app, 2);
    double_click(&ctx, &mut app, cell2);
    let kinds_after_click = app.history.actions.clone();
    frame_with(&ctx, &mut app, vec![egui::Event::Text("drop me".into())]);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    frame_with(&ctx, &mut app, vec![]);
    assert!(app.comment_edit.is_none());
    assert_eq!((text(&app, 2), app.views[0].range), (String::new(), Some((1, 2))), "cancelled, and Esc did not clear the range");
    assert_eq!(app.history.actions, kinds_after_click, "the cancelled note is no action");
    // Undo / redo of the note: an edit line each (old text / new text).
    for _ in 0..10 {
        if text(&app, 1).is_empty() {
            break;
        }
        undo_key(&ctx, &mut app);
    }
    assert_eq!(text(&app, 1), "");
    assert!(note(&app).contains("Comment 1 edited"), "{}", note(&app));
    redo_key(&ctx, &mut app);
    assert_eq!((text(&app, 1), note(&app).as_str()), ("교정, \"swap\" next".to_owned(), "Redo · Comment 1 edited"));
    file_matches_memory(&ctx, &mut app, &dir);
    let lines: Vec<(String, String)> = file_events(&dir).iter().map(|e| (format!("{} {}", e.kind.as_str(), e.id), e.text.clone())).collect();
    let want = |k: &str, t: &str| (k.to_owned(), t.to_owned());
    assert_eq!(lines, vec![want("add 1", ""), want("add 2", ""), want("edit 1", "교정, \"swap\" next"), want("edit 1", ""), want("edit 1", "교정, \"swap\" next")]);
}

#[test]
fn nothing_is_editable_where_comments_cannot_be_written_and_the_reason_is_shown() {
    let ctx = egui::Context::default();
    // A command run, and a file in the repository's input/ folder.
    let _dir_guard = comment_dir("tab_off");
    let dir = _dir_guard.to_path_buf();
    two_comments_on_disk(&dir);
    let _root_guard = comment_dir("tab_off_repo");
    let root = _root_guard.to_path_buf();
    std::fs::create_dir_all(root.join("apps")).unwrap();
    std::fs::create_dir_all(root.join("input").join("raw")).unwrap();
    std::fs::write(root.join("AGENTS.md"), "x").unwrap();
    std::fs::write(root.join("apps").join("AGENTS.md"), "x").unwrap();
    // (`comments::append` refuses input/: the test copies the file there itself.)
    std::fs::copy(dir.join("a.takm"), root.join("input").join("raw").join("a.takm")).unwrap();
    for (folder, command_run) in [(dir.clone(), true), (root.join("input").join("raw"), false)] {
        let before = std::fs::read(folder.join("a.takm")).unwrap();
        let mut app = comments_tab_app(&ctx, &folder, command_run);
        let why = app.comment_writable(0).expect_err("cannot be written");
        let out = frame_with(&ctx, &mut app, vec![]);
        assert_eq!(text_rects(&out, &format!("고칠 수 없어요: {why} · Double-click # to jump")).len(), 1, "the reason, as a line in the tab");
        let cells = cells_of(&ctx, &mut app, 1);
        for at in &cells[..3] {
            double_click(&ctx, &mut app, *at);
            assert!(app.comment_edit.is_none(), "no edit");
        }
        assert_eq!((app.views[0].pb.frame, picked(&app)), (0, Some(1)), "a click still selects, a cell double clicked does not move");
        let number = comment_list::id_point(row_of(&ctx, &mut app, 1));
        double_click(&ctx, &mut app, number);
        assert_eq!((app.views[0].pb.frame, picked(&app)), (3, Some(1)), "`#` double clicked still goes there");
        let [.., del2] = cells_of(&ctx, &mut app, 2);
        for d in [cells[3], del2] {
            tap(&ctx, &mut app, d);
        }
        assert_eq!(ids(&app), vec![1, 2], "nothing deleted");
        assert!(app.comments.writer.is_none());
        assert_eq!(std::fs::read(folder.join("a.takm")).unwrap(), before, "nothing written");
    }
}

#[test]
fn the_tab_has_no_hover_texts_and_fits_a_narrow_place() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("tab_narrow");
    let dir = _dir_guard.to_path_buf();
    two_comments_on_disk(&dir);
    let mut app = comments_tab_app(&ctx, &dir, false);
    // Under the mouse on every cell and column name: no tooltip is shown.
    let [m, f, t, d] = cells_of(&ctx, &mut app, 1);
    let ty = comment_list::type_point(row_of(&ctx, &mut app, 1));
    let h = header(&ctx, &mut app, "Markers");
    let th = header(&ctx, &mut app, "Type");
    for at in [m, f, t, d, h, ty, th] {
        frame_with(&ctx, &mut app, vec![egui::Event::PointerMoved(at)]);
        for _ in 0..3 {
            let out = frame_with(&ctx, &mut app, vec![]);
            let _ = out;
            let tip = ctx.memory(|m| m.areas().visible_layer_ids().iter().any(|l| l.order == egui::Order::Tooltip));
            assert!(!tip, "no hover text at {at:?}");
        }
    }
    // ~380 pt: the lines at the top fit on one line and five-digit frames fit their boxes.
    let width = |s: &str, size: f32| ctx.fonts(|f| f.layout_no_wrap(s.to_owned(), egui::FontId::proportional(size), egui::Color32::WHITE).size().x);
    for field in [Field::Markers, Field::Frames, Field::Text, Field::Type] {
        for (edit, picked) in [(Some((2000, field)), None), (None, Some(2000)), (None, None)] {
            let (line, _) = comment_list::top_line(edit, picked, &Ok(()));
            assert!(width(&line, comment_list::LINE_FONT) + 12.0 <= 380.0, "{line}: {}", width(&line, comment_list::LINE_FONT));
        }
    }
    let row = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(380.0, comment_list::ROW_H));
    let [s, e, note] = comment_list::box_rects(row);
    for r in [s, e] {
        assert!(width("99999", comment_list::FRAME_FONT) + 6.0 <= r.width(), "a five-digit frame fits: {r:?}");
    }
    assert!(note.width() >= 60.0 && note.right() <= 380.0 - 20.0, "the note box and the ✕: {note:?}");
    // The Type column (type-combo): its name when sorted fits, and each current name fits its
    // box before the ▼.
    let cell = comment_list::type_cell(row);
    assert!(width("Type ▼", 12.5) + 6.0 <= cell.width(), "Type ▼ fits: {}", cell.width());
    let tbox = comment_list::type_box_of(row);
    for s in comments::TYPES.iter().copied().chain(["—", "Needs visual check", "Marker swap", "Keep this only"]) {
        assert!(width(s, 9.0) + 4.0 + 13.0 <= tbox.width(), "{s} fits the Type box: {}", tbox.width());
    }
    // The type list: its items have no hover text either, and the list fits ~380 pt.
    let ty = comment_list::type_point(row_of(&ctx, &mut app, 1));
    tap(&ctx, &mut app, ty);
    frame_with(&ctx, &mut app, vec![]);
    let items = app.type_items.clone();
    assert_eq!(items.len(), comments::TYPES.len() + 1, "the list is open");
    for (_, r) in items {
        frame_with(&ctx, &mut app, vec![egui::Event::PointerMoved(r.center())]);
        for _ in 0..3 {
            frame_with(&ctx, &mut app, vec![]);
            assert!(!ctx.memory(|m| m.areas().visible_layer_ids().iter().any(|l| l.order == egui::Order::Tooltip)), "no hover text on an item");
        }
    }
    let name_w = comment_list::type_choices(&tak_core::comment_types::TypeList::default()).map(|v| width(comment_list::item_name(v), 12.5)).fold(0.0, f32::max);
    let size = comment_list::list_size(name_w, comments::TYPES.len());
    let room = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(380.0, 300.0));
    let at = comment_list::list_place(tbox.translate(egui::vec2(0.0, 100.0)), size, room);
    assert!(room.contains_rect(at) && size.x <= 200.0, "the list fits a 380 pt pane: {at:?}");
}

#[test]
fn a_new_comment_scrolls_into_the_long_list_and_only_rows_on_screen_are_drawn() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("tab_long");
    let dir = _dir_guard.to_path_buf();
    let mut app = comments_tab_app(&ctx, &dir, false);
    assert!(text_rects(&frame_with(&ctx, &mut app, vec![]), "No Comments yet. Press M to add one.").len() == 1, "empty: one line");
    // 2,000 comments in memory (as if read from the file).
    let mut list = comments::Comments::default();
    for id in 1..=2000u64 {
        let c = Comment { id, markers: vec!["M".into()], start: id as i64 % 9, end: id as i64 % 9, comment_type: String::new(), type_meaning: None, text: format!("note {id}") };
        list.apply(&Event::of(EventKind::Add, &c, "t".into(), "a.tak|0".into()));
    }
    app.views[0].comments.list = list;
    // The fixture above is deliberately in-memory only, so supply its corresponding range.
    app.views[0].comments.id_pool = Some(2001..=3000);
    let out = frame_with(&ctx, &mut app, vec![]);
    let place = place_of(&app, Pane::Comments);
    let drawn = (1..=2000).filter(|k| text_rects(&out, &format!("note {k}")).iter().any(|t| place.contains(t.center()))).count();
    assert!(drawn > 3 && drawn < 80, "only the rows on screen: {drawn}");
    // A Type box (here `—`, no type) only in the rows on screen (type-combo).
    let boxes = text_rects(&out, "—").iter().filter(|t| place.contains(t.center())).count();
    assert!(boxes >= drawn && boxes <= drawn + 2, "a box per row drawn: {boxes} for {drawn}");
    let builds = app.comment_order.builds;
    // A row selected and its marker cell edited: still no sorting while nothing changes.
    let [markers, ..] = cells_of(&ctx, &mut app, 2);
    double_click(&ctx, &mut app, markers);
    assert!(app.comment_edit.is_some());
    for _ in 0..5 {
        frame_with(&ctx, &mut app, vec![]);
    }
    assert_eq!(app.comment_order.builds, builds, "no sorting while nothing changes");
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    // M: comment 2001, and the list shows it.
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::M)]);
    frame_with(&ctx, &mut app, vec![]);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(text_rects(&out, "2001").iter().any(|t| place.contains(t.center())), "scrolled to the new comment");
    until_saved(&ctx, &mut app);
}
