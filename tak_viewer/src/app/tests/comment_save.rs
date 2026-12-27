use crate::app::*;
use super::support::*;
#[cfg(unix)]
use super::comment_multi::multi_drain;

#[test]
fn comment_overlay_labels_survive_growing_journals_and_batch_undo() {
    let ctx = egui::Context::default();
    let dir = comment_dir("overlay_journals");
    let mut app = comment_app(&ctx, &dir, false);
    let [a, b, c] = ["a.takm", "b.takm", "c.takm"].map(|name| dir.join(name));
    make_v1_takm(&b);
    make_takm(&c);
    let labels = [&a, &b, &c].map(|path| takm_label(path));
    for id in 1..=2 {
        for (slot, path) in [&b, &c].into_iter().enumerate() {
            let old = if id == 1 { "legacy".to_owned() }
                else { comments::file_label(path, std::fs::metadata(path).unwrap().len()) };
            let row = Comment { id, markers: vec![], start: 1, end: 1, comment_type: String::new(), type_meaning: None, text: old.clone() };
            tail_append(path, &[Event::of(EventKind::Add, &row, "t".into(), old.clone())]).unwrap();
            let parsed = tak_core::takm::read_comments(path).unwrap();
            assert_eq!(parsed.events.last().unwrap().file_a, old);
            assert_eq!(parsed.comments().get(id), Some(&row));
            let mut take = overlay_take(path, 9, 100.0);
            take.file_size = std::fs::metadata(path).unwrap().len();
            let mut overlay = views::Overlay::from_data(path.clone(), tak_core::view_data::ViewData::build(take));
            overlay.owner_mut().comments.take_load(load_c(path));
            overlay.owner_mut().publish_shared_file();
            app.views[0].overlays[slot] = Some(overlay);
        }
        app.add_comment(&ctx, 0, vec![], 1, 1);
        until_saved(&ctx, &mut app);
    }
    app.delete_comments(&ctx, 0, &[1, 2], false);
    until_saved(&ctx, &mut app);
    undo_key(&ctx, &mut app);
    until_saved(&ctx, &mut app);
    let events = file_events(&dir);
    assert_eq!(events.iter().map(|e| e.id).collect::<Vec<_>>(), [1, 2, 1, 2, 1, 2]);
    for e in events { assert_eq!([e.file_a, e.file_b, e.file_c], labels); }
}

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
    assert_eq!(app.comments.failed.len(), 2);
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
            app.comments.outstanding, app.comments.failed.len(), app.dirty_prompt.is_some(), app.takm_note));
    }
    assert!(app.views[0].data.is_none(), "successful retry closes the view");
    assert!(app.comments.failed.is_empty());
    let parsed = tak_core::takm::read_comments(&path).unwrap();
    assert_eq!(parsed.events.iter().map(|e| e.markers.clone()).collect::<Vec<_>>(), vec![vec!["M"], vec!["N"]]);
}

#[test]
fn a_comment_that_cannot_be_written_stops_only_the_save_of_its_own_file() {
    use super::undo_save_as::{cut, open_at, recording, settle};
    let ctx = egui::Context::default();
    let dir = comment_dir("other_file_saves");
    let (a, b, c) = (recording(&dir, "a.takm"), recording(&dir, "b.takm"), dir.join("c.takm"));
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    open_at(&ctx, &mut app, 0, &a);
    open_at(&ctx, &mut app, 1, &b);
    cut(&ctx, &mut app, 0, 1);
    settle(&ctx, &mut app);
    let kept = std::fs::read(&a).unwrap();
    std::fs::remove_file(&a).unwrap();
    app.add_comment(&ctx, 0, vec!["A".into()], 1, 2);
    until_saved(&ctx, &mut app);
    assert!(app.views[0].comments.failed.is_some() && app.comments.failed.len() == 1);

    // The other file saves, under its own name and under a new one.
    let before = std::fs::read(&b).unwrap();
    cut(&ctx, &mut app, 1, 1);
    settle(&ctx, &mut app);
    app.save_markers(&ctx, 1, false, false);
    settle(&ctx, &mut app);
    assert!(!app.views[1].marker_dirty(), "{:?} {:?}", app.notice, app.takm_note);
    assert_ne!(std::fs::read(&b).unwrap(), before);
    cut(&ctx, &mut app, 1, 2);
    settle(&ctx, &mut app);
    let chosen = c.clone();
    app.save_markers_to(&ctx, 1, Some(move |_: &TakViewerApp, _: usize| Some(chosen)), false);
    settle(&ctx, &mut app);
    assert!(!app.views[1].marker_dirty() && c.is_file(), "{:?} {:?}", app.notice, app.takm_note);
    assert_eq!(app.notice, None);

    // Its own file does not, also when the Comment is still on its way as the save starts and the
    // file is back on the disk. The reason is the Comment, not the file.
    std::fs::write(&a, &kept).unwrap();
    assert!(app.views[0].marker_dirty() && app.comments.failed.len() == 1);
    app.save_markers(&ctx, 0, false, false);
    assert!(app.takm_note.as_ref().unwrap().0.starts_with("Comment 저장에 실패해"));
    app.comments.failed.clear();
    app.views[0].comments.failed = None;
    app.save_markers(&ctx, 0, false, false);
    settle(&ctx, &mut app);
    let notice = app.notice.take().unwrap();
    assert!(notice.starts_with("저장하지 못했어요. 편집 내용은 아직 남아 있어요.\n") && notice.contains("a.takm: "), "{notice}");
    assert!(app.views[0].marker_dirty());
    assert!(std::fs::read(&a).unwrap() == kept);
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
    assert_eq!(app.comments.failed.len(), 1);
    std::fs::write(&path, original).unwrap();
    app.close_editor(0);
    assert!(app.dirty_prompt.is_some());
    app.discard_pending_transition(&ctx);
    assert!(app.views[0].data.is_none());
    assert!(app.comments.failed.is_empty());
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
    assert!(b.comments.failed.is_empty());
    c.delete_comment(&ctx, 0, id);
    until_saved(&ctx, &mut c);
    assert_eq!(c.views[0].comments.list.get(id), Some(&updated));
    assert_eq!(tak_core::takm::read_comments(&dir.join("a.takm")).unwrap().comments().get(id), Some(&updated));
}

/// Another program holds the write lock of this file: its Comments wait.
#[cfg(unix)]
fn hold_write_lock(path: &Path) -> std::fs::File {
    use sha2::{Digest, Sha256};
    let canonical = std::fs::canonicalize(path).unwrap();
    let key = format!("{:x}", Sha256::digest(canonical.as_os_str().as_encoded_bytes()));
    let lock = std::fs::OpenOptions::new().read(true).write(true).open(tak_core::test_support::coordination_root().join(format!(".tak_viewer_{key}.lock"))).unwrap();
    lock.lock().unwrap();
    lock
}

#[cfg(unix)]
#[test]
fn a_saved_comment_does_not_start_the_ten_seconds_of_the_next_one() {
    let ctx = egui::Context::default();
    let dir = comment_dir("close_question_clock");
    let mut app = comment_app(&ctx, &dir, false);
    app.add_comment(&ctx, 0, vec![], 1, 1);
    // Sent long ago, and saved.
    app.views[0].comments.pending_since = Some(Instant::now() - Duration::from_secs(11));
    until_saved(&ctx, &mut app);
    let lock = hold_write_lock(&dir.join("a.takm"));
    app.add_comment(&ctx, 0, vec![], 2, 2);
    app.close_editor(0);
    // The question waits 0.3 s for a write that usually ends by itself.
    std::thread::sleep(Duration::from_millis(320));
    frame_with(&ctx, &mut app, vec![]);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(!text_rects(&out, "Waiting for Comment writes…").is_empty());
    assert!(text_rects(&out, "Still saving after 10 seconds.").is_empty(), "the Comment that waits is new");
    drop(lock);
    until_saved(&ctx, &mut app);
}

#[cfg(unix)]
#[test]
fn held_lock_shows_stall_and_allows_cancel_then_exit_discard() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("held_lock_discard");
    let dir = _dir_guard.to_path_buf();
    let mut app = comment_app(&ctx, &dir, false);
    app.ensure_comment_writer(&ctx);
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    while app.comments.writer_start.is_some() {
        app.poll_comment_writes(&ctx);
        if app.comments.writer_start.is_none() { break; }
        watchdog.pause(|| format!("Comment writer registration pending. Error: {:?}", app.comments.writer_start_error));
    }
    assert!(app.comments.writer_start.is_none());
    let path = dir.join("a.takm");
    let lock = hold_write_lock(&path);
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
    assert_eq!(app.comments.outstanding, 0);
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
