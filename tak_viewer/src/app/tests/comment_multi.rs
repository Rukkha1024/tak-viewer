use crate::app::*;
use super::support::*;

#[cfg(all(test, feature = "private-tests"))]
mod private_tests;

pub(super) fn multi_drain(ctx: &egui::Context, app: &mut TakViewerApp) {
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    while app.comments.outstanding > 0 {
        app.poll_comment_writes(ctx);
        if app.comments.outstanding == 0 { break; }
        watchdog.pause(|| format!("Comment writer did not finish. Outstanding={}, queued={}, registration={}, error={:?}",
            app.comments.outstanding, app.comments.waiting.len(), app.comments.writer_start.is_some(), app.comments.writer_start_error));
    }
}
fn multi_frame(ctx: &egui::Context, app: &mut TakViewerApp, modifiers: Modifiers, events: Vec<egui::Event>) -> egui::FullOutput {
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 960.0));
    ctx.run(egui::RawInput { screen_rect: Some(screen), focused: true, modifiers, events, ..Default::default() }, |ctx| app.frame(ctx))
}
pub(super) fn multi_click(ctx: &egui::Context, app: &mut TakViewerApp, id: u64, modifiers: Modifiers, cell: usize) {
    let at = cells_of(ctx, app, id)[cell];
    idle(ctx, app);
    let b = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers };
    multi_frame(ctx, app, modifiers, vec![egui::Event::PointerMoved(at), b(true), b(false)]);
}
pub(super) fn multi_ids(app: &TakViewerApp) -> Vec<u64> { app.views[0].comment_selection.ids().collect() }
pub(super) fn multi_app(ctx: &egui::Context, name: &str) -> (tak_core::test_support::TempDir, TakViewerApp) {
    let dir = tak_core::test_support::TempDir::new(&format!("tak_viewer_comments_{name}"));
    comments_on_disk(&dir, &[(1, &["M"], 4, 5), (2, &["N"], 1, 2), (3, &["O"], 7, 8), (4, &["M"], 2, 3), (5, &[], 6, 7)]);
    let app = comments_tab_app(ctx, &dir, false);
    (dir, app)
}
#[test]
fn multicomment_shift_ctrl_sort_and_one_undo_redo() {
    let ctx = egui::Context::default();
    let (dir, mut app) = multi_app(&ctx, "multi_undo");
    multi_click(&ctx, &mut app, 2, Modifiers::NONE, 2);
    multi_click(&ctx, &mut app, 4, Modifiers::SHIFT, 2);
    assert_eq!(multi_ids(&app), vec![2, 3, 4]);
    assert_eq!(picked(&app), Some(4));
    let prior = app.views[0].selection();
    let old = app.history.actions.len();
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Delete)]);
    assert_eq!(app.views[0].comments.list.len(), 2);
    assert!(multi_ids(&app).is_empty());
    assert_eq!((app.history.actions.len(), app.history.undo.len()), (old + 1, 1));
    assert!(!app.marker_job_running(0));
    run_frame(&ctx, &mut app, &[(ctrl(), Key::Z)]);
    assert_eq!(app.views[0].comments.list.len(), 5);
    assert_eq!(app.views[0].selection(), prior);
    run_frame(&ctx, &mut app, &[(ctrl(), Key::Y)]);
    assert_eq!(app.views[0].comments.list.len(), 2);
    multi_drain(&ctx, &mut app);
    let parsed = tail_read(&dir.join("a.takm")).unwrap().unwrap();
    assert_eq!(parsed.comments().list().iter().map(|c| c.id).collect::<Vec<_>>(), vec![1, 5]);
    assert_eq!(parsed.events.len(), 14);
}
#[test]
fn multicomment_modifiers_win_over_cross_and_type_and_single_cross_keeps_others() {
    let ctx = egui::Context::default();
    let (_dir, mut app) = multi_app(&ctx, "multi_cells");
    multi_click(&ctx, &mut app, 1, Modifiers::NONE, 2);
    multi_click(&ctx, &mut app, 3, ctrl(), 3);
    assert_eq!(multi_ids(&app), vec![1, 3]);
    assert_eq!(app.views[0].comments.list.len(), 5);
    assert!(app.comment_edit.is_none());
    let at = comment_list::type_point(row_of(&ctx, &mut app, 4));
    idle(&ctx, &mut app);
    let b = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: ctrl() };
    multi_frame(&ctx, &mut app, ctrl(), vec![egui::Event::PointerMoved(at), b(true), b(false)]);
    assert_eq!(multi_ids(&app), vec![1, 3, 4]);
    assert!(app.comment_edit.is_none());
    multi_click(&ctx, &mut app, 4, Modifiers::NONE, 3);
    assert_eq!(multi_ids(&app), vec![1, 3]);
    assert_eq!(picked(&app), Some(3));
}
#[test]
fn multicomment_all_focus_escape_keeps_range_and_marker_pick_clears() {
    let ctx = egui::Context::default();
    let (_dir, mut app) = multi_app(&ctx, "multi_focus");
    multi_click(&ctx, &mut app, 2, Modifiers::NONE, 2);
    run_frame(&ctx, &mut app, &[(ctrl(), Key::A)]);
    assert_eq!(multi_ids(&app), vec![1, 2, 3, 4, 5]);
    assert_eq!(picked(&app), Some(2));
    app.views[0].range = Some((1, 7));
    let all = app.views[0].selection();
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    assert!(multi_ids(&app).is_empty());
    assert!(app.views[0].selected.is_empty());
    assert_eq!(app.views[0].range, Some((1, 7)));
    run_frame(&ctx, &mut app, &[(ctrl(), Key::Z)]);
    assert!(multi_ids(&app).is_empty(), "it stays");
    app.views[0].set_selection(all.clone());
    app.observe_frame(&ctx);
    assert_eq!(multi_ids(&app).len(), 5);
    app.views[0].select(2, false);
    app.observe_frame(&ctx);
    assert!(multi_ids(&app).is_empty());
    assert_eq!(picked(&app), None);
    app.views[0].set_selection(all);
    let at = place_of(&app, Pane::Explorer).center();
    tap(&ctx, &mut app, at);
    let previous = multi_ids(&app);
    run_frame(&ctx, &mut app, &[(ctrl(), Key::A)]);
    assert_eq!(multi_ids(&app), previous);
}
#[test]
fn multicomment_readonly_saving_and_write_failure_are_honest() {
    let ctx = egui::Context::default();
    let (dir, mut app) = multi_app(&ctx, "multi_refusal");
    app.comment_gesture(0, 1, false, false);
    app.comment_gesture(0, 3, true, false);
    let before = app.views[0].selection();
    app.views[0].comments.target = Some(Err("읽기 전용".into()));
    app.delete_comments(&ctx, 0, &[1, 3], false);
    assert_eq!(app.views[0].comments.list.len(), 5);
    assert_eq!(app.views[0].selection(), before);
    assert!(takm_note(&app).contains("읽기 전용"));
    app.views[0].comments.target = Some(Ok(dir.join("missing").join("a.takm")));
    app.delete_comments(&ctx, 0, &[1, 3], false);
    multi_drain(&ctx, &mut app);
    app.poll_comment_writes(&ctx);
    assert!(app.views[0].comments.failed.is_some());
    assert_eq!(tail_read(&dir.join("a.takm")).unwrap().unwrap().comments().len(), 5);
}



#[test]
fn multicomment_conflict_reloads_all_batch_rows_without_partial_delete() {
    let ctx = egui::Context::default();
    let (dir, mut app) = multi_app(&ctx, "multi_conflict");
    let path = dir.join("a.takm");
    app.comment_gesture(0, 1, false, false);
    app.comment_gesture(0, 3, true, false);
    let prior = app.views[0].selection();
    let mut changed = comment(&app, 3);
    changed.text = "Changed by another window".into();
    let event = Event::of(EventKind::Edit, &changed, "t".into(), takm_label(&path));
    tak_core::takm::append_events(&path, &[event]).unwrap();
    let before_bytes = std::fs::read(&path).unwrap();
    app.delete_comments(&ctx, 0, &[1, 3], false);
    assert_eq!(app.views[0].comments.list.len(), 3);
    multi_drain(&ctx, &mut app);
    assert_eq!(app.views[0].comments.list.len(), 5);
    assert_eq!(comment(&app, 3), changed);
    assert!(app.views[0].comments.list.get(1).is_some());
    assert_eq!(app.views[0].selection(), prior);
    assert_eq!(std::fs::read(&path).unwrap(), before_bytes);
    assert!(app.comments.failed.is_empty());
    assert!(app.views[0].comments.failed.is_none());
    assert!(!app.history.kinds().iter().any(|kind| kind.contains("Comment")), "conflicting batch must not remain replayable");
}

/// Two rows of a batch met a change of another window, and the file could not be read again. Then
/// nothing was reloaded, whatever words the reason has.
#[test]
fn a_conflict_without_a_new_reading_does_not_say_reloaded() {
    let row = |text: &str| Comment { id: 7, markers: vec!["M".into()], start: 1, end: 2,
        comment_type: String::new(), type_meaning: None, text: text.into() };
    let conflict = tak_core::takm::CommentConflict { id: 7, latest: Some(row("theirs")) };
    let say = |reload_failed: bool, reason: &str, mine: &str| {
        let event = Event { expected: Some(row("before")), ..Event::of(EventKind::Edit, &row(mine), "t".into(), "a".into()) };
        crate::app::comment::conflict_message(&comments::Done {
            tag: 1, path: "a.takm".into(), event, result: Err(reason.into()), conflict: Some(conflict.clone()),
            batch_latest: None, reload_failed, cancelled: false, source_stamp: None,
        }, &conflict, 3)
    };
    let today = "Comment changed in another window; 저장된 Comment를 다시 읽지 못했어요: gone";
    assert_eq!(say(true, today, "mine"), format!("{today}\nNot saved: mine"));
    assert_eq!(say(true, "other words", "theirs"), "other words");
    assert_eq!(say(false, "Comment changed in another window", "mine"), "Comment 3 changed in another window · reloaded\nNot saved: mine");
    assert_eq!(say(false, today, "before"), "Comment 3 changed in another window · reloaded");
}



