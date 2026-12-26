use crate::app::*;
use super::support::*;
#[cfg(unix)]
use super::comment_multi::multi_drain;

#[test]
fn failed_comments_block_every_close_path_and_retry_in_order() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("failed_retry_close");
    let dir = _dir_guard.to_path_buf();
    let mut app = comment_app(&ctx, &dir, false);
    let path = dir.join("a.takm");
    let original = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    app.add_comment(&ctx, 0, vec!["M".into()], 1, 1);
    app.add_comment(&ctx, 0, vec!["N".into()], 2, 2);
    until_saved(&ctx, &mut app);
    assert_eq!(app.comment_failed.len(), 2);
    assert!(app.views[0].comments.failed.is_some());
    app.close_editor(0);
    assert!(app.dirty_prompt.is_some());
    app.dirty_prompt = None;
    app.open_in(&ctx, 0, dir.join("other.tak"));
    assert!(app.dirty_prompt.is_some());
    assert!(app.views[0].loading.is_none());
    app.dirty_prompt = None;
    app.request_exit(&ctx);
    assert!(app.dirty_prompt.is_some());
    assert!(!app.exit_approved);
    app.dirty_prompt = None;
    app.views[0].comments.pending = 1;
    app.close_editor(0);
    assert!(app.dirty_prompt.is_some());
    app.dirty_prompt = None;
    app.views[0].comments.pending = 0;
    std::fs::write(&path, original).unwrap();
    app.close_editor(0);
    app.retry_comments_and_transition(&ctx, 0);
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    while app.views[0].data.is_some() {
        frame_with(&ctx, &mut app, vec![]);
        if app.views[0].data.is_none() { break; }
        watchdog.pause(|| format!("Comment retry did not close the view. Outstanding={}, failed={}, prompt={}, note={:?}",
            app.comment_outstanding, app.comment_failed.len(), app.dirty_prompt.is_some(), app.takm_note));
    }
    assert!(app.views[0].data.is_none(), "successful retry closes the view");
    assert!(app.comment_failed.is_empty());
    let parsed = tak_core::takm::read_comments(&path).unwrap();
    assert_eq!(parsed.events.iter().map(|e| e.markers.clone()).collect::<Vec<_>>(), vec![vec!["M"], vec!["N"]]);
}

#[test]
fn pending_comments_block_tab_close_replacement_and_exit() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("pending_comment_close");
    let dir = _dir_guard.to_path_buf();
    let mut app = comment_app(&ctx, &dir, false);
    app.views[0].comments.pending = 1;
    app.close_view(0);
    assert!(app.dirty_prompt.is_some());
    app.dirty_prompt = None;
    app.open_in(&ctx, 0, dir.join("other.tak"));
    assert!(app.dirty_prompt.is_some());
    assert!(app.views[0].loading.is_none());
    app.dirty_prompt = None;
    app.request_exit(&ctx);
    assert!(app.dirty_prompt.is_some());
    assert!(!app.exit_approved);
    app.dirty_prompt = None;
    app.views[0].comments.pending = 0;
}

#[test]
fn failed_comment_can_be_discarded_after_write_finishes() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("failed_comment_discard");
    let dir = _dir_guard.to_path_buf();
    let mut app = comment_app(&ctx, &dir, false);
    let path = dir.join("a.takm");
    let original = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    app.add_comment(&ctx, 0, vec!["M".into()], 1, 1);
    until_saved(&ctx, &mut app);
    assert_eq!(app.comment_failed.len(), 1);
    std::fs::write(&path, original).unwrap();
    app.close_editor(0);
    assert!(app.dirty_prompt.is_some());
    app.discard_pending_transition(&ctx);
    assert!(app.views[0].data.is_none());
    assert!(app.comment_failed.is_empty());
    assert!(tak_core::takm::read_comments(&path).unwrap().events.is_empty());
}

#[test]
fn failed_id_reservation_can_retry_on_create_and_visible_retry() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("id_reservation_retry");
    let dir = _dir_guard.to_path_buf();
    let mut app = comment_app(&ctx, &dir, false);
    for use_create in [true, false] {
        app.views[0].comments.id_pool = None;
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(Err("injected reservation failure".into())).unwrap();
        app.views[0].comments.id_rx = Some(rx);
        app.poll_comment_ids(&ctx);
        assert!(app.views[0].comments.id_error.is_some());
        if use_create { app.make_comment(&ctx, 0); }
        else {
            app.show_pane(Pane::Comments);
            let out = frame_with(&ctx, &mut app, vec![]);
            let retry = text_rects(&out, "Retry Comment IDs")[0].center();
            click_at(&ctx, &mut app, retry);
        }
        wait_comment_ids(&ctx, &mut app, 0);
        assert!(app.views[0].comments.id_error.is_none());
    }
    app.make_comment(&ctx, 0);
    until_saved(&ctx, &mut app);
    assert_eq!(tak_core::takm::read_comments(&dir.join("a.takm")).unwrap().comments().len(), 1);
}

#[test]
fn command_comment_appears_after_closing_and_opening_the_file_again() {
    let ctx = egui::Context::default();
    let dir = comment_dir("command_comment_reopen");
    let path = dir.join("a.takm");
    let mut app = comment_app(&ctx, &dir, false);
    let report = tak_core::comment_command::add(
        &path,
        br#"[{"markers":[],"start":3,"end":5,"text":"from command"}]"#,
        Default::default(),
        capture::local_iso_time,
    ).unwrap();
    let report = serde_json::to_value(report).unwrap();
    let command_id = report["added"][0]["id"].as_u64().unwrap();
    assert_eq!(command_id, 1025);
    frame_with(&ctx, &mut app, vec![]);
    assert!(ids(&app).is_empty());

    app.add_comment(&ctx, 0, vec![], 7, 7);
    until_saved(&ctx, &mut app);
    assert_eq!(ids(&app), [1]);
    app.close_view(0);
    app.open(&ctx, path);
    let deadline = Instant::now() + Duration::from_secs(60);
    while app.views[0].comments.list.get(command_id).is_none() {
        assert!(Instant::now() < deadline, "reopen did not reload Comments: {:?}", app.error);
        frame_with(&ctx, &mut app, vec![]);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(ids(&app), [1, command_id]);
    wait_comment_ids(&ctx, &mut app, 0);
}

#[test]
fn stale_other_window_edit_and_delete_reload_the_latest_comment() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("stale_window_reload");
    let dir = _dir_guard.to_path_buf();
    let mut a = comment_app(&ctx, &dir, false);
    a.add_comment(&ctx, 0, vec!["M".into()], 1, 1);
    until_saved(&ctx, &mut a);
    let id = a.views[0].comments.list.list()[0].id;
    let mut b = comment_app(&ctx, &dir, false);
    let mut c = comment_app(&ctx, &dir, false);
    let mut updated = a.views[0].comments.list.get(id).unwrap().clone();
    updated.text = "A text".into();
    assert!(a.edit_comment(&ctx, 0, updated.clone()));
    until_saved(&ctx, &mut a);
    let mut stale = b.views[0].comments.list.get(id).unwrap().clone();
    stale.markers = vec!["N".into()];
    assert!(b.edit_comment(&ctx, 0, stale));
    until_saved(&ctx, &mut b);
    assert_eq!(b.views[0].comments.list.get(id), Some(&updated));
    assert_eq!(b.notice.as_deref(), Some(format!("Comment {id} changed in another window · reloaded").as_str()));
    assert!(b.comment_failed.is_empty());
    c.delete_comment(&ctx, 0, id);
    until_saved(&ctx, &mut c);
    assert_eq!(c.views[0].comments.list.get(id), Some(&updated));
    assert_eq!(tak_core::takm::read_comments(&dir.join("a.takm")).unwrap().comments().get(id), Some(&updated));
}

#[cfg(unix)]
#[test]
fn held_lock_shows_stall_and_allows_cancel_then_exit_discard() {
    use sha2::{Digest, Sha256};
    use std::fs::OpenOptions;
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("held_lock_discard");
    let dir = _dir_guard.to_path_buf();
    let mut app = comment_app(&ctx, &dir, false);
    app.ensure_comment_writer(&ctx);
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    while app.comment_registration.is_some() {
        app.poll_comment_writes(&ctx);
        if app.comment_registration.is_none() { break; }
        watchdog.pause(|| format!("Comment writer registration pending. Error: {:?}", app.comment_registration_error));
    }
    assert!(app.comment_registration.is_none());
    let path = dir.join("a.takm");
    let canonical = std::fs::canonicalize(&path).unwrap();
    let key = format!("{:x}", Sha256::digest(canonical.as_os_str().as_encoded_bytes()));
    let lock = OpenOptions::new().read(true).write(true).open(tak_core::test_support::coordination_root().join(format!(".tak_viewer_{key}.lock"))).unwrap();
    lock.lock().unwrap();
    app.add_comment(&ctx, 0, vec![], 1, 1);
    assert_eq!(app.views[0].comments.pending, 1);
    app.close_editor(0);
    assert!(app.dirty_prompt.is_some());
    app.retry_comments_and_transition(&ctx, 0);
    if std::env::var_os("TAK_FIX2_REAL_WAIT").is_some() {
        std::thread::sleep(Duration::from_millis(10_100));
    } else {
        app.dirty_prompt.as_mut().unwrap().started = Instant::now() - Duration::from_secs(11);
    }
    frame_with(&ctx, &mut app, vec![]);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(!text_rects(&out, "Still saving after 10 seconds.").is_empty());
    assert!(!text_rects(&out, "Discard drops edits. Any save in progress may finish.").is_empty());
    let cancel = text_rects(&out, "Cancel")[0].center();
    click_at(&ctx, &mut app, cancel);
    assert!(app.dirty_prompt.is_none());
    app.request_exit(&ctx);
    // The question waits 0.3 s for a write that usually ends by itself.
    std::thread::sleep(Duration::from_millis(320));
    frame_with(&ctx, &mut app, vec![]);
    let out = frame_with(&ctx, &mut app, vec![]);
    let discard = text_rects(&out, "Discard")[0].center();
    click_at(&ctx, &mut app, discard);
    assert!(app.exit_approved, "exit must not wait for the held lock; prompt={} pending={}", app.dirty_prompt.is_some(), app.views[0].comments.pending);
    drop(lock);
    multi_drain(&ctx, &mut app);
    assert_eq!(app.comment_outstanding, 0);
    assert!(tak_core::takm::read_comments(&path).unwrap().events.is_empty());
}

#[test]
fn legacy_duplicate_ids_are_read_but_not_edited_ambiguously() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("legacy_duplicate");
    let dir = _dir_guard.to_path_buf();
    let path = dir.join("a.takm");
    let a = Comment { id: 1, markers: vec!["M".into()], start: 0, end: 0, comment_type: String::new(), type_meaning: None, text: String::new() };
    let b = Comment { markers: vec!["N".into()], ..a.clone() };
    tail_append(&path, &[Event::of(EventKind::Add, &a, "t".into(), String::new()), Event::of(EventKind::Add, &b, "t".into(), String::new())]).unwrap();
    let mut app = comment_app(&ctx, &dir, false);
    assert_eq!(app.views[0].comments.list.len(), 2);
    assert!(!app.set_comment_type(&ctx, 0, 1, "File bad"));
    assert_eq!(app.views[0].comments.list.len(), 2);
    assert!(app.notice.as_deref().is_some_and(|text| text.contains("Comment 번호가 겹쳐서")));
}
