//! Headless marker edits, queued requests and transitions through local save completion.
use super::*;

fn after_delete(ctx: &egui::Context) -> (TempDir, TakViewerApp) {
    let (dir, mut app) = fixture(ctx);
    app.views[0].select(0, false);
    app.delete_selected(ctx, 0);
    wait(ctx, &mut app, |a| !a.marker_job_running(0));
    assert!(app.views[0].marker_dirty());
    (dir, app)
}

fn saving_fixture(ctx: &egui::Context) -> (TempDir, TakViewerApp) {
    let (dir, mut app) = after_delete(ctx);
    app.save_markers(ctx, 0, false, false);
    assert!(app.marker_saving(0));
    (dir, app)
}

#[test]
fn saving_next_edit_survives_and_undo_reaches_disk() {
    let ctx = egui::Context::default();
    let (dir, mut app) = saving_fixture(&ctx);
    let b = snapshot(&app);
    app.views[0].select(1, false);
    app.delete_selected(&ctx, 0);
    assert!(app.marker_job_running(0));
    wait(&ctx, &mut app, |a| !a.marker_job_running(0) && !a.marker_saving(0));
    assert_same_tracks(&read_saved(dir.join("labels.takm")), &b);
    assert!(app.views[0].marker_dirty());
    app.undo_redo(&ctx, false);
    assert!(!app.views[0].marker_dirty());
}

#[test]
fn saving_undo_and_repeat_writes_original() {
    let ctx = egui::Context::default();
    let (dir, mut app) = saving_fixture(&ctx);
    let path = dir.join("labels.takm");
    let original = read_saved(path.clone());
    app.poll_marker_saves(&ctx);
    app.undo_redo(&ctx, false);
    assert!(!app.views[0].marker_dirty());
    for _ in 0..3 { app.save_markers(&ctx, 0, false, false); }
    wait(&ctx, &mut app, |a| !a.marker_saving(0));
    assert_same_tracks(&read_saved(path), &original);
    assert!(!app.views[0].marker_dirty());
}

#[test]
fn saving_same_revision_twice_keeps_the_first_published_file() {
    let ctx = egui::Context::default();
    let (dir, mut app) = saving_fixture(&ctx);
    let path = dir.join("labels.takm");
    let (sent, first) = std::sync::mpsc::channel();
    crate::app::tests::after_publication(&path, move |dst| {
        sent.send(same_file::Handle::from_path(dst).unwrap()).unwrap();
    });
    app.save_markers(&ctx, 0, false, false);
    wait(&ctx, &mut app, |a| !a.marker_saving(0));
    assert!(!app.views[0].unsaved() && app.notice.is_none());
    assert_eq!(first.try_recv().unwrap(), same_file::Handle::from_path(&path).unwrap());
    assert_same_tracks(&read_saved(path), &snapshot(&app));
}

#[test]
fn saving_failed_copy_never_redirects_a_repeat_to_the_source() {
    let ctx = egui::Context::default();
    let (dir, mut app) = after_delete(&ctx);
    let source = dir.join("labels.takm");
    let before = std::fs::read(&source).unwrap();
    let blocked = dir.join("occupied.takm");
    std::fs::write(&blocked, b"unrelated").unwrap();
    app.save_markers_to(&ctx, 0, Some(|_: &TakViewerApp, _: usize| Some(blocked.clone())), false);
    assert!(app.marker_saving(0));
    app.save_markers(&ctx, 0, false, false);
    wait(&ctx, &mut app, |a| !a.marker_saving(0));
    assert!(app.notice.is_some() && app.views[0].marker_dirty());
    assert_eq!(std::fs::read(&source).unwrap(), before);
    assert_eq!(std::fs::read(&blocked).unwrap(), b"unrelated");
}

#[test]
fn saving_external_change_keeps_later_edit() {
    let ctx = egui::Context::default();
    let (dir, mut app) = saving_fixture(&ctx);
    let path = dir.join("labels.takm");
    std::fs::write(&path, b"external").unwrap();
    app.views[0].select(1, false);
    app.delete_selected(&ctx, 0);
    assert!(app.marker_job_running(0));
    wait(&ctx, &mut app, |a| !a.marker_saving(0) && !a.marker_job_running(0));
    assert!(app.notice.is_some() && app.views[0].marker_dirty());
    assert_eq!(std::fs::read(path).unwrap(), b"external");
}

#[test]
fn saving_as_after_undo_pins_the_requested_revision_even_after_redo() {
    let ctx = egui::Context::default();
    let (dir, mut app) = saving_fixture(&ctx);
    let path = dir.join("labels.takm");
    let original = read_saved(path.clone());
    let edited = snapshot(&app);
    app.undo_redo(&ctx, false);
    let copy = dir.join("another.takm");
    app.save_markers_to(&ctx, 0, Some(|_: &TakViewerApp, _: usize| Some(copy.clone())), false);
    app.undo_redo(&ctx, true);
    wait(&ctx, &mut app, |a| !a.marker_saving(0) && a.views[0].edit_refresh.is_none());
    assert_same_tracks(&read_saved(path), &edited);
    assert_same_tracks(&read_saved(copy.clone()), &original);
    assert_same_tracks(&snapshot(&app), &edited);
    assert!(TakViewerApp::same_local_path(app.views[0].path().unwrap(), &copy));
    assert!(app.views[0].marker_dirty());
    undo_key(&ctx, &mut app);
    wait(&ctx, &mut app, |a| a.views[0].edit_refresh.is_none());
    assert!(TakViewerApp::same_local_path(app.views[0].path().unwrap(), &copy));
    assert_same_tracks(&snapshot(&app), &original);
    assert!(!app.views[0].marker_dirty());
}

#[test]
fn saving_exit_waits_for_the_last_requested_write() {
    let ctx = egui::Context::default();
    let (dir, mut app) = saving_fixture(&ctx);
    let path = dir.join("labels.takm");
    let original = read_saved(path.clone());
    app.undo_redo(&ctx, false);
    app.save_markers(&ctx, 0, false, false);
    app.request_exit(&ctx);
    assert!(!app.exit_approved);
    wait(&ctx, &mut app, |a| !a.marker_saving(0));
    assert_same_tracks(&read_saved(path), &original);
    assert!(app.exit_approved);
}

#[test]
fn saving_close_finishes_without_another_question() {
    let ctx = egui::Context::default();
    let (dir, mut app) = saving_fixture(&ctx);
    let edited = snapshot(&app);
    app.close_view(0);
    assert!(app.dirty_prompt.as_ref().unwrap().saving && app.views[0].data.is_some());
    wait(&ctx, &mut app, |a| !a.marker_saving(0));
    assert!(app.dirty_prompt.is_none() && app.views[0].data.is_none());
    assert_same_tracks(&read_saved(dir.join("labels.takm")), &edited);
}

#[test]
fn saving_ctrl_s_next_frame_undo_then_redo_after_completion() {
    let ctx = egui::Context::default();
    let (dir, mut app) = after_delete(&ctx);
    let path = dir.join("labels.takm");
    let original = read_saved(path.clone());
    let edited = snapshot(&app);
    let lock = tak_core::takm::lock_path(&path).unwrap();
    run_frame(&ctx, &mut app, &[(ctrl(), Key::S)]);
    assert!(app.marker_saving(0) && app.views[0].unsaved());
    undo_key(&ctx, &mut app);
    assert_same_tracks(&snapshot(&app), &original);
    wait(&ctx, &mut app, |a| a.save_destination_reserved(&path) && a.views[0].edit_refresh.is_none());
    assert_same_tracks(&read_saved(path.clone()), &original);
    assert!(!takm_note(&app).starts_with("Save · labels.takm"));
    drop(lock);
    wait(&ctx, &mut app, |a| !a.marker_saving(0) && a.views[0].edit_refresh.is_none());
    assert_same_tracks(&read_saved(path), &edited);
    assert_same_tracks(&snapshot(&app), &original);
    assert!(app.views[0].unsaved());
    assert!(!takm_note(&app).starts_with("Save · labels.takm"));
    redo_key(&ctx, &mut app);
    wait(&ctx, &mut app, |a| a.views[0].edit_refresh.is_none());
    assert_same_tracks(&snapshot(&app), &edited);
    assert!(!app.views[0].unsaved());
}

#[test]
fn saving_close_and_exit_still_ask_about_a_newer_edit() {
    for exit in [false, true] {
        let ctx = egui::Context::default();
        let (dir, mut app) = saving_fixture(&ctx);
        let path = dir.join("labels.takm");
        let lock = tak_core::takm::lock_path(&path).unwrap();
        let saving = snapshot(&app);
        app.views[0].select(1, false);
        app.delete_selected(&ctx, 0);
        assert!(app.marker_job_running(0));
        wait_for_close_edit(&ctx, &mut app, saving.revision());
        let newer = snapshot(&app);
        if exit { app.request_exit(&ctx); } else { app.close_view(0); }
        assert!(app.dirty_prompt.as_ref().unwrap().saving && !app.exit_approved);
        drop(lock);
        wait(&ctx, &mut app, |a| !a.marker_saving(0));
        assert!(!app.dirty_prompt.as_ref().unwrap().saving && !app.exit_approved);
        assert!(app.views[0].unsaved());
        assert_same_tracks(&snapshot(&app), &newer);
        assert_same_tracks(&read_saved(path), &saving);
    }
}

#[test]
fn saving_hidden_owner_takes_save_as_from_the_visible_copy() {
    let ctx = egui::Context::default();
    let (dir, mut app) = saving_fixture(&ctx);
    let path = dir.join("labels.takm");
    let copy = dir.join("another.takm");
    let edited = snapshot(&app);
    let owner = app.layout_tabs.active_id().unwrap();
    let shared = app.views[0].shared_file().unwrap();
    let front = next_empty_tab(&mut app);
    app.dock = dock::default_layout_for(&[0]);
    app.next_file_id += 1;
    app.views[0].show_shared_file(shared, app.next_file_id, 1., 0.);
    assert!(app.marker_saving(0));
    app.save_markers_to(&ctx, 0, Some(|_: &TakViewerApp, _: usize| Some(copy.clone())), false);
    wait(&ctx, &mut app, |a| !a.marker_saving(0));
    assert_eq!(app.layout_tabs.active_id(), Some(front));
    assert!(TakViewerApp::same_local_path(app.views[0].path().unwrap(), &copy));
    assert!(!app.views[0].unsaved());
    assert!(app.switch_layout_tab_internal(owner));
    assert!(TakViewerApp::same_local_path(app.views[0].path().unwrap(), &copy));
    assert_same_tracks(&read_saved(path), &edited);
    assert_same_tracks(&read_saved(copy), &edited);
}

#[test]
fn saving_blocks_explorer_progress_and_comments_until_the_file_is_ready() {
    use crate::storage::file_ops::Op;
    use crate::storage::take_progress::{saved, Pick, State, Target};
    let ctx = egui::Context::default();
    let (dir, mut app) = after_delete(&ctx);
    let source = dir.join("labels.takm");
    let copy = dir.join("another.takm");
    std::fs::copy(&source, &copy).unwrap();
    wait_comment_ids(&ctx, &mut app, 0);
    let lock = tak_core::takm::lock_path(&copy).unwrap();
    app.save_markers_to(&ctx, 0, Some(|_: &TakViewerApp, _: usize| Some(copy.clone())), false);
    wait(&ctx, &mut app, |a| a.save_destination_reserved(&copy));
    for file in [&source, &copy] {
        let from = file.canonicalize().unwrap();
        assert!(!app.file_op(&ctx, Op::Rename { from: from.clone(), name: "moved".into() }));
        let before = saved(&tak_core::tak::read_take(file).unwrap()).unwrap();
        app.pick_progress(&ctx, Pick { target: Target::Local(from), before, after: State(Some(4)), stamp: None });
        assert!(app.progress_job.is_none());
        assert!(takm_note(&app).contains("진행 중인 작업"));
    }
    app.make_comment(&ctx, 0);
    assert!(app.views[0].comments.list.is_empty());
    assert_eq!(app.comments.outstanding, 0);
    drop(lock);
    wait(&ctx, &mut app, |a| !a.marker_saving(0));
    assert!(TakViewerApp::same_local_path(app.views[0].path().unwrap(), &copy));
    assert!(!app.views[0].unsaved());
    assert_same_tracks(&read_saved(copy.clone()), &snapshot(&app));
    wait_comment_ids(&ctx, &mut app, 0);
    app.make_comment(&ctx, 0);
    until_saved(&ctx, &mut app);
    assert_eq!(tak_core::takm::read_comments(&copy).unwrap().comments().len(), 1);
    assert!(tak_core::takm::read_comments(&source).unwrap().comments().is_empty());
}

#[test]
fn saving_offline_server_keeps_pending_comments_out_of_the_local_queue() {
    let ctx = egui::Context::default();
    let (dir, mut app) = after_delete(&ctx);
    let path = dir.join("labels.takm");
    let before = std::fs::read(&path).unwrap();
    wait_comment_ids(&ctx, &mut app, 0);
    app.views[0].remote = Some(crate::storage::ssh::RemoteLocation {
        host: "offline-test".into(), path: "/data/labels.tak".into(),
    });
    app.views[0].publish_shared_file();
    app.make_comment(&ctx, 0);
    assert_eq!(app.views[0].comments.pending, 1);
    app.save_markers_to(&ctx, 0, Some(|_: &TakViewerApp, _: usize| panic!("local Save As")), false);
    assert!(app.views[0].comments.failed.is_some());
    assert!(app.views[0].marker_dirty());
    assert_eq!(app.views[0].comments.pending, 1);
    assert_eq!(app.views[0].comments.list.len(), 1);
    assert!(!app.marker_saving(0) && !app.remote.manager.workers_running());
    assert_eq!(std::fs::read(path).unwrap(), before);
}
