//! Ctrl+S checks the file even when the last saved revision is on screen.
use super::*;
use crate::app::tests::after_publication;

fn r1_ctrl_s(ctx: &egui::Context, app: &mut TakViewerApp) {
    app.notice = None;
    app.takm_note = None;
    press_with(ctx, app, Key::S);
    wait(ctx, app, |a| !a.marker_saving(0) && a.views[0].edit_refresh.is_none());
}

fn r1_saved(ctx: &egui::Context) -> (TempDir, PathBuf, TakViewerApp, Vec<u8>) {
    let (dir, path, mut app) = edited_file(ctx, false);
    let before = std::fs::read(&path).unwrap();
    r1_ctrl_s(ctx, &mut app);
    assert!(!app.views[0].marker_dirty(), "{:?}", app.notice);
    assert_ne!(std::fs::read(&path).unwrap(), before);
    (dir, path, app, before)
}

fn r1_clean_conflict(what: &str) {
    let ctx = egui::Context::default();
    let (dir, path, mut app, before) = r1_saved(&ctx);
    match what {
        "deleted" => std::fs::remove_file(&path).unwrap(),
        "progress" => {
            tak_core::edit::save::save_progress(&path, None, Some(4), None, None).unwrap();
        }
        "replaced" => {
            let replacement = dir.join("replacement.takm");
            std::fs::write(&replacement, before).unwrap();
            std::fs::rename(replacement, &path).unwrap();
        }
        "changed" => {
            let meta = std::fs::metadata(&path).unwrap();
            let mut bytes = std::fs::read(&path).unwrap();
            bytes[0] ^= 1;
            std::fs::write(&path, bytes).unwrap();
            std::fs::File::options().write(true).open(&path).unwrap()
                .set_modified(meta.modified().unwrap()).unwrap();
        }
        "redo" => {
            undo_key(&ctx, &mut app);
            wait(&ctx, &mut app, |a| a.views[0].edit_refresh.is_none());
            assert!(app.views[0].marker_dirty());
            redo_key(&ctx, &mut app);
            wait(&ctx, &mut app, |a| a.views[0].edit_refresh.is_none());
            std::fs::remove_file(&path).unwrap();
        }
        _ => unreachable!(),
    }
    let external = std::fs::read(&path).ok();
    assert!(!app.views[0].marker_dirty());
    r1_ctrl_s(&ctx, &mut app);
    assert_eq!(std::fs::read(&path).ok(), external);
    assert!(app.notice.as_deref().is_some_and(|s| s.contains("Save As")),
            "{what}: Ctrl+S silently left a clean document with no matching file: {:?} {:?}", app.notice, app.takm_note);
}

#[test]
fn r1_clean_deleted() { r1_clean_conflict("deleted"); }
#[test]
fn r1_clean_replaced() { r1_clean_conflict("replaced"); }
#[test]
fn r1_clean_progress() { r1_clean_conflict("progress"); }
#[test]
fn r1_clean_changed_same_stamp() { r1_clean_conflict("changed"); }
#[test]
fn r1_clean_redo() { r1_clean_conflict("redo"); }

#[test]
fn r1_failed_save_then_undo() {
    let ctx = egui::Context::default();
    let (_dir, path, mut app) = edited_file(&ctx, false);
    std::fs::remove_file(&path).unwrap();
    r1_ctrl_s(&ctx, &mut app);
    assert!(app.views[0].marker_dirty() && app.notice.is_some());
    app.notice = None;
    undo_key(&ctx, &mut app);
    wait(&ctx, &mut app, |a| a.views[0].edit_refresh.is_none());
    assert!(!app.views[0].marker_dirty());
    r1_ctrl_s(&ctx, &mut app);
    assert!(app.notice.as_deref().is_some_and(|s| s.contains("Save As")));
}

#[test]
fn r1_clean_external_comment() {
    let ctx = egui::Context::default();
    let (dir, path, mut app, _) = r1_saved(&ctx);
    let mut other = TakViewerApp::build(&ctx, None, vec![path.clone()], None, None);
    wait(&ctx, &mut other, |a| a.views[0].path() == Some(path.as_path()) && !a.views[0].busy());
    wait_comment_ids(&ctx, &mut other, 0);
    other.add_comment(&ctx, 0, vec!["B".into()], 2, 3);
    until_saved(&ctx, &mut other);
    drop(other);
    assert_eq!(tak_core::takm::read_comments(&path).unwrap().comments().len(), 1);
    r1_ctrl_s(&ctx, &mut app);
    assert_eq!(tak_core::takm::read_comments(&path).unwrap().comments().len(), 1);
    let shown = app.views[0].comments.list.len();
    std::fs::remove_file(&path).unwrap();
    let out = dir.join("recovered.takm");
    save_as(&ctx, &mut app, out.clone());
    let recovered = tak_core::takm::read_comments(&out).unwrap().comments().len();
    assert_eq!((shown, recovered), (1, 1), "other window's saved Comment was missed");
}

#[test]
fn r1_clean_pending_and_failed() {
    let ctx = egui::Context::default();
    let (dir, path, mut app, _) = r1_saved(&ctx);
    wait_comment_ids(&ctx, &mut app, 0);
    let lock = tak_core::takm::lock_path(&path).unwrap();
    app.add_comment(&ctx, 0, vec!["A".into()], 2, 3);
    assert_eq!(app.views[0].comments.pending, 1);
    app.save_markers(&ctx, 0, false, false);
    assert!(app.marker_saving(0));
    drop(lock);
    wait(&ctx, &mut app, |a| !a.marker_saving(0) && a.views[0].comments.pending == 0);
    assert_eq!(tak_core::takm::read_comments(&path).unwrap().comments().len(), 1);
    wait_comment_ids(&ctx, &mut app, 0);
    std::fs::remove_file(&path).unwrap();
    app.add_comment(&ctx, 0, vec!["B".into()], 4, 5);
    until_saved(&ctx, &mut app);
    assert!(app.views[0].comments.failed.is_some());
    r1_ctrl_s(&ctx, &mut app);
    assert!(app.takm_note.as_ref().is_some_and(|s| s.0.contains("Save As")));
    let out = dir.join("rescue.takm");
    save_as(&ctx, &mut app, out.clone());
    assert_eq!(tak_core::takm::read_comments(&out).unwrap().comments().len(), 2);
}

#[test]
fn saving_queued_rescue_after_pending_comment_failure() {
    let ctx = egui::Context::default();
    let (dir, path, mut app) = edited_file(&ctx, false);
    wait_comment_ids(&ctx, &mut app, 0);
    let lock = tak_core::takm::lock_path(&path).unwrap();
    app.add_comment(&ctx, 0, vec!["B".into()], 2, 3);
    assert_eq!(app.views[0].comments.pending, 1);
    app.save_markers(&ctx, 0, false, false);
    assert!(app.marker_saving(0));
    let out = dir.join("rescue.takm");
    app.save_markers_to(&ctx, 0, Some(|_: &TakViewerApp, _: usize| Some(out.clone())), false);
    std::fs::remove_file(&path).unwrap();
    drop(lock);
    wait(&ctx, &mut app, |a| !a.marker_saving(0) && a.comments.outstanding == 0);
    assert!(out.exists(), "waiting save lost the explicit rescue request after Comment failure");
    let comments = tak_core::takm::read_comments(&out).unwrap().comments();
    assert_eq!(comments.len(), 1);
    assert_eq!(comments.list()[0].markers, ["B"]);
    assert!(!app.views[0].unsaved() && app.views[0].comments.failed.is_none());
    assert!(!path.exists());
}

#[test]
fn r1_exit_while_save_waits_for_comment() {
    let ctx = egui::Context::default();
    let (_dir, path, mut app) = edited_file(&ctx, false);
    let lock = tak_core::takm::lock_path(&path).unwrap();
    app.add_comment(&ctx, 0, vec!["B".into()], 2, 3);
    app.save_markers(&ctx, 0, false, false);
    assert!(app.marker_saving(0));
    for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
    app.request_exit(&ctx);
    assert!(!app.exit_approved && app.dirty_prompt.is_some());
    drop(lock);
    wait(&ctx, &mut app, |a| !a.marker_saving(0) && a.comments.outstanding == 0);
    assert_eq!(tak_core::takm::read_comments(&path).unwrap().comments().len(), 1);
    assert!(!app.views[0].marker_dirty(), "{:?}", app.notice);
}

fn r1_event(path: &Path, text: &str) -> tak_core::comments::Event {
    tak_core::comments::Event {
        time: "2026-12-01T00:00:00+00:00".into(), kind: tak_core::comments::Kind::Add, id: 9012,
        markers: vec!["B".into()], start: 2, end: 3, comment_type: String::new(), text: text.into(),
        shown_a: "1".into(), shown_b: String::new(),
        file_a: tak_core::comments::file_label(path, tak_core::takm::fixed_len(path).unwrap()),
        file_b: String::new(), shown_c: String::new(), file_c: String::new(),
        operation: Some(tak_core::comments::new_operation_token()), expected: None,
    }
}

// Run after the core has returned and released its locks, before the worker
// reloads Comments. This writer can take the same lock as a second viewer.
#[test]
fn r1_replaced_after_publish() {
    let ctx = egui::Context::default();
    let (dir, path, mut app) = edited_file(&ctx, false);
    let edited_count = snapshot(&app).tracks().find(|t| t.name == "A").unwrap().samples.len();
    app.add_comment(&ctx, 0, vec!["A".into()], 3, 4);
    until_saved(&ctx, &mut app);
    assert_eq!(tak_core::takm::read_comments(&path).unwrap().comments().len(), 1);
    let other = dir.join("different.takm");
    tak_core::takm::write(&mut std::fs::File::create(&other).unwrap(),
        &tak_core::sample_tak::sample_tak(), "different.tak", "test").unwrap();
    tak_core::takm::append_events(&other, &[r1_event(&other, "other recording")]).unwrap();
    let external = std::fs::read(&other).unwrap();
    after_publication(&path, move |dst| {
        let _guard = tak_core::takm::lock_path(dst).unwrap();
        assert_eq!(first_marker_samples(dst), edited_count);
        std::fs::rename(other, dst).unwrap();
    });
    r1_ctrl_s(&ctx, &mut app);
    assert_eq!(std::fs::read(&path).unwrap(), external);
    let out = dir.join("rescued.takm");
    save_as(&ctx, &mut app, out.clone());
    assert_eq!(std::fs::read(&path).unwrap(), external);
    if out.exists() {
        assert_eq!(first_marker_samples(&out), edited_count);
        let list = tak_core::takm::read_comments(&out).unwrap().comments();
        assert_eq!(list.len(), 1);
        assert_eq!(list.list()[0].markers, ["A"], "foreign Comment displaced the original");
    } else {
        assert!(app.notice.is_some());
    }
}

#[test]
fn r1_comment_after_publish_then_rescue() {
    let ctx = egui::Context::default();
    let (dir, path, mut app) = edited_file(&ctx, false);
    after_publication(&path, |dst| {
        tak_core::takm::append_events(dst, &[r1_event(dst, "late")]).unwrap();
    });
    r1_ctrl_s(&ctx, &mut app);
    assert_eq!(app.views[0].comments.list.len(), 1);
    let recorded = tak_core::takm::read_comments(&path).unwrap().events;
    assert_eq!(recorded.len(), 1);
    std::fs::remove_file(&path).unwrap();
    let out = dir.join("rescued.takm");
    save_as(&ctx, &mut app, out.clone());
    let restored = tak_core::takm::read_comments(&out).unwrap().events;
    assert_eq!(restored, recorded, "the original Comment time and file identity must survive");
}
