use crate::app::*;
use super::support::*;

/// The painted range box of the band strip (its faint orange fill), if any.
fn range_box(out: &egui::FullOutput) -> Option<egui::Rect> {
    fn walk(shape: &egui::Shape, found: &mut Option<egui::Rect>) {
        match shape {
            egui::Shape::Rect(r) if r.fill == theme::RANGE.gamma_multiply(0.18) => *found = Some(r.rect),
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, found)),
            _ => {}
        }
    }
    let mut found = None;
    out.shapes.iter().for_each(|s| walk(&s.shape, &mut found));
    found
}

#[test]
fn holding_m_while_the_frame_moves_saves_that_range_with_the_markers_selected_at_key_down() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("hold");
    let dir = _dir_guard.to_path_buf();
    let mut app = comment_app(&ctx, &dir, false);
    app.views[0].select(0, false);
    app.views[0].select(1, true);
    app.views[0].pb.set_frame(2, 0.0);
    key_down(&ctx, &mut app, Key::M);
    assert_eq!(app.hold.as_ref().map(|h| (h.start, h.markers.clone())), Some((2, vec!["M".to_owned(), "N".to_owned()])));
    assert!(app.views[0].comments.list.is_empty(), "nothing yet while M is down");
    // Anything that moves the frame: arrow keys, Space (M does not touch playback), the seek zone.
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::ArrowRight)]);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Space)]);
    assert!(app.views[0].pb.playing, "Space still plays while M is down");
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Space)]);
    assert!(!app.views[0].pb.playing);
    let bar = Bar::of(&app, 0);
    drag(&ctx, &mut app, bar.seek(1.0), bar.seek(7.0));
    assert_eq!(app.views[0].pb.frame, 7);
    // The band shows the held range from the start to the current frame (no range was picked).
    let out = frame_with(&ctx, &mut app, vec![]);
    let shown = range_box(&out).expect("the held range is drawn");
    assert!((shown.left() - bar.band(2.0).x).abs() < 2.0 && (shown.right() - bar.band(7.0).x).abs() < 2.0, "{shown:?}");
    assert_eq!(app.views[0].range, None, "the picked range is not touched");
    // The selection changes while M is down: the markers at key down count.
    app.views[0].select(1, false);
    key_up(&ctx, &mut app, Key::M);
    assert!(app.hold.is_none());
    let c = app.views[0].comments.list.list().to_vec();
    assert_eq!((c.len(), c[0].start, c[0].end, c[0].markers.clone()), (1, 2, 7, vec!["M".to_owned(), "N".to_owned()]));
    assert_eq!(app.views[0].selected, BTreeSet::from([1]), "the selection stays as it is");
    assert!(range_box(&frame_with(&ctx, &mut app, vec![])).is_none(), "no range drawn after the save");
    // Let go before the start: the range is put in order.
    app.views[0].pb.set_frame(6, 0.0);
    key_down(&ctx, &mut app, Key::M);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::ArrowDown)]);
    assert_eq!(app.views[0].pb.frame, 0);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::ArrowRight)]);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::ArrowRight)]);
    key_up(&ctx, &mut app, Key::M);
    assert_eq!(spans(&app), vec![(1, 2, 7), (2, 2, 6)]);
    until_saved(&ctx, &mut app);
    let ev = file_events(&dir);
    assert_eq!(ev.iter().map(|e| (e.kind, e.id, e.start, e.end)).collect::<Vec<_>>(), vec![(comments::Kind::Add, 1, 2, 7), (comments::Kind::Add, 2, 2, 6)]);
    assert_eq!(ev[1].markers, vec!["N".to_owned()]);
}

#[test]
fn auto_repeat_while_m_is_down_neither_starts_nor_ends_anything() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("repeat");
    let dir = _dir_guard.to_path_buf();
    let mut app = comment_app(&ctx, &dir, false);
    app.views[0].select(0, false);
    app.views[0].pb.set_frame(2, 0.0);
    key_down(&ctx, &mut app, Key::M);
    for f in 3..=5 {
        app.views[0].pb.set_frame(f, 0.0);
        // The OS repeats the press while the key is held: egui marks it as a repeat.
        key_down(&ctx, &mut app, Key::M);
        assert_eq!(app.hold.as_ref().map(|h| h.start), Some(2), "a repeat does not start again");
        assert!(app.views[0].comments.list.is_empty(), "a repeat does not save");
    }
    key_up(&ctx, &mut app, Key::M);
    assert_eq!(spans(&app), vec![(1, 2, 5)], "one comment");
    // A new real press after the release starts a new one.
    key_down(&ctx, &mut app, Key::M);
    assert!(app.hold.is_some());
    key_up(&ctx, &mut app, Key::M);
    assert_eq!(spans(&app), vec![(1, 2, 5), (2, 5, 5)]);
    until_saved(&ctx, &mut app);
}

#[test]
fn a_short_press_is_the_v0_14_comment_and_a_held_range_beats_a_picked_one() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("short");
    let dir = _dir_guard.to_path_buf();
    let mut app = comment_app(&ctx, &dir, false);
    app.views[0].select(0, false);
    // Down and up at the same frame (in two frames): no range = that frame.
    app.views[0].pb.set_frame(4, 0.0);
    key_down(&ctx, &mut app, Key::M);
    key_up(&ctx, &mut app, Key::M);
    assert_eq!(spans(&app), vec![(1, 4, 4)]);
    // With a picked range: that range, and it is cleared.
    app.views[0].range = Some((1, 3));
    key_down(&ctx, &mut app, Key::M);
    key_up(&ctx, &mut app, Key::M);
    assert_eq!(spans(&app)[1], (2, 1, 3));
    assert_eq!(app.views[0].range, None);
    // A picked range, but the frame moved while M was down: the held range wins.
    app.views[0].range = Some((1, 2));
    key_down(&ctx, &mut app, Key::M);
    let out = frame_with(&ctx, &mut app, vec![]);
    let bar = Bar::of(&app, 0);
    let shown = range_box(&out).expect("a range is drawn");
    assert!((shown.center().x - bar.band(4.0).x).abs() < 3.0, "the held one (frame 4), not the picked 1–2: {shown:?}");
    app.views[0].pb.set_frame(8, 0.0);
    key_up(&ctx, &mut app, Key::M);
    assert_eq!(spans(&app)[2], (3, 4, 8));
    assert_eq!(app.views[0].range, None, "the earlier range is dropped");
    until_saved(&ctx, &mut app);
    assert_eq!(file_events(&dir).len(), 3);
}

#[test]
fn a_wrap_past_the_last_frame_closes_the_held_range_there_and_the_later_release_adds_nothing() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("wrap");
    let dir = _dir_guard.to_path_buf();
    let mut app = comment_app(&ctx, &dir, false);
    app.views[0].select(0, false);
    app.views[0].pb.set_frame(6, 0.0);
    key_down(&ctx, &mut app, Key::M);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Space)]);
    // Frames of 1/60 s at 100 frames/s: the 10-frame file wraps within a few frames.
    for _ in 0..30 {
        if app.hold.is_none() {
            break;
        }
        frame_with(&ctx, &mut app, vec![]);
    }
    assert!(app.hold.is_none(), "the hold ended at the wrap");
    assert_eq!(spans(&app), vec![(1, 6, 9)], "saved at once: start .. last frame");
    assert!(app.views[0].pb.playing, "playback goes on");
    // Holding on (repeats too) and letting go later add nothing.
    for _ in 0..5 {
        key_down(&ctx, &mut app, Key::M);
    }
    key_up(&ctx, &mut app, Key::M);
    assert_eq!(spans(&app).len(), 1);
    // Space at the last frame starts again from the first: also a wrap.
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Space)]);
    app.views[0].pb.set_frame(9, 0.0);
    key_down(&ctx, &mut app, Key::M);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Space)]);
    assert_eq!(spans(&app)[1], (2, 9, 9));
    key_up(&ctx, &mut app, Key::M);
    assert_eq!(spans(&app).len(), 2);
    until_saved(&ctx, &mut app);
    assert_eq!(file_events(&dir).len(), 2);
}

#[test]
fn esc_focus_loss_another_view_or_another_file_cancel_a_hold() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("cancel");
    let dir = _dir_guard.to_path_buf();
    let mut app = comment_app(&ctx, &dir, false);
    app.views[0].select(0, false);
    let start = |app: &mut TakViewerApp| {
        app.views[0].pb.set_frame(2, 0.0);
        key_down(&ctx, app, Key::M);
        assert!(app.hold.is_some());
        app.views[0].pb.set_frame(5, 0.0);
    };
    // Esc: no comment; the Esc is used up (the range and the selection stay).
    app.views[0].range = Some((1, 3));
    start(&mut app);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    assert!(app.hold.is_none());
    assert_eq!((app.views[0].range, app.views[0].primary), (Some((1, 3)), Some(0)), "Esc only cancelled");
    key_up(&ctx, &mut app, Key::M);
    assert!(app.views[0].comments.list.is_empty());
    app.views[0].range = None;
    // The window loses focus (its fake key-up comes in the same frame): cancelled.
    start(&mut app);
    frame_with(&ctx, &mut app, vec![egui::Event::WindowFocused(false), key_event(Key::M, false, Modifiers::NONE)]);
    assert!(app.hold.is_none() && app.views[0].comments.list.is_empty());
    start(&mut app);
    let screen = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1600.0, 960.0));
    let _ = ctx.run(egui::RawInput { screen_rect: Some(screen), focused: false, ..Default::default() }, |ctx| app.frame(ctx));
    assert!(app.hold.is_none(), "an unfocused window cancels too");
    key_up(&ctx, &mut app, Key::M);
    assert!(app.views[0].comments.list.is_empty());
    // Another view becomes the active one.
    dock::add_view(&mut app.dock, 1, dock::NOMINAL_AREA);
    let (_tx, rx) = std::sync::mpsc::channel();
    app.views[1].show(views::sample_data("b.tak", &["M"]), rx, 30, 1.0, 0.0);
    app.activate(0);
    frame_with(&ctx, &mut app, vec![]);
    start(&mut app);
    app.activate(1);
    frame_with(&ctx, &mut app, vec![]);
    app.activate(0);
    key_up(&ctx, &mut app, Key::M);
    assert!(app.views[0].comments.list.is_empty() && app.views[1].comments.list.is_empty());
    // Another file in the view (here the same one read again: a new file_id).
    start(&mut app);
    let (_tx, rx) = std::sync::mpsc::channel();
    app.views[0].show(views::sample_data(dir.join("a.takm").to_str().unwrap(), &["M", "N"]), rx, 31, 1.0, 0.0);
    app.views[0].comments.take_load(load_c(&dir.join("a.takm")));
    key_up(&ctx, &mut app, Key::M);
    assert!(app.hold.is_none() && app.views[0].comments.list.is_empty());
    assert!(app.comments.writer.is_none(), "nothing was ever sent");
    assert!(no_events(&dir.join("a.takm")));
}

#[test]
fn m_does_nothing_in_a_text_field_or_in_a_command_run() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("hold_none");
    let dir = _dir_guard.to_path_buf();
    let mut app = comment_app(&ctx, &dir, false);
    // (Since v0.15.2 no marker selected is no reason any more: `comments_without_a_marker_…`.)
    // A text field has the keyboard (path dialog): M is a letter there.
    app.views[0].select(0, false);
    app.open_path_dialog();
    frame_with(&ctx, &mut app, vec![]);
    frame_with(&ctx, &mut app, vec![]);
    assert!(ctx.wants_keyboard_input(), "the path field has focus");
    key_down(&ctx, &mut app, Key::M);
    assert!(app.hold.is_none());
    key_up(&ctx, &mut app, Key::M);
    assert!(app.views[0].comments.list.is_empty());
    assert!(no_events(&dir.join("a.takm")));
    // A command run: nothing written.
    two_comments_on_disk(&dir);
    let before = std::fs::read(dir.join("a.takm")).unwrap();
    let mut app = comment_app(&ctx, &dir, true);
    app.views[0].select(0, false);
    key_down(&ctx, &mut app, Key::M);
    app.views[0].pb.set_frame(5, 0.0);
    key_up(&ctx, &mut app, Key::M);
    run_frame(&ctx, &mut app, &[(ctrl(), Key::Z)]);
    let at = Bar::of(&app, 0).band(4.6);
    right_click_at(&ctx, &mut app, at);
    assert_eq!(ids(&app), vec![1, 2]);
    assert!(app.comments.writer.is_none());
    assert_eq!(std::fs::read(dir.join("a.takm")).unwrap(), before);
}
