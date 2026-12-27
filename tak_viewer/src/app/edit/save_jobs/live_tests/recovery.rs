use super::*;

fn shared_edit(ctx: &egui::Context, dir: &Path) -> TakViewerApp {
    let mut app = prepared(ctx, dir);
    app.dock = dock::default_layout_for(&[0, 1]);
    let shared = app.views[0].shared_file().unwrap();
    app.views[1].show_shared_file(shared, 99, 1., 0.);
    wait_for(ctx, &mut app, |a| a.comment_ready(0).is_ok() && a.comment_ready(1).is_ok());
    assert!(app.views[0].shares_document(&app.views[1]));
    app
}

#[test]
fn shared_save_waits_for_own_comment_then_writes_both_changes() {
    for save_as in [false, true] {
        let ctx = egui::Context::default();
        let dir = TempDir::new("shared_wait");
        let mut app = shared_edit(&ctx, &dir);
        app.add_comment(&ctx, 0, vec!["A".into()], 1, 1);
        assert_eq!(app.views[1].comment_write_state().0, 1);
        let out = dir.join(if save_as { "copy.takm" } else { "source.takm" });
        app.save_markers_to(&ctx, 0, save_as.then_some(|_: &TakViewerApp, _: usize| Some(out.clone())), false);
        app.poll_marker_saves(&ctx);
        assert!(matches!(&app.marker_ui[0].save, Some(SaveJob::Waiting(_))), "{:?}", app.takm_note);
        wait_for(&ctx, &mut app, |a| !a.marker_saving(0));
        assert!(!app.views[0].marker_dirty(), "{:?}", app.takm_note);
        // Windows shows the resolved path after a save.
        let shown = app.views[0].path().unwrap();
        assert!(TakViewerApp::same_local_path(shown, &out), "{shown:?} != {out:?}");
        let parsed = tak_core::takm::read_comments(&out).unwrap();
        assert_eq!(parsed.comments().list().len(), 1);
        assert_eq!(parsed.comments().list()[0].markers, vec!["A"]);
    }
}

#[test]
fn shared_save_blocks_second_writer_until_its_reply() {
    let ctx = egui::Context::default();
    let dir = TempDir::new("shared_other");
    let mut app = shared_edit(&ctx, &dir);
    app.add_comment(&ctx, 1, vec!["A".into()], 1, 1);
    assert_eq!(app.views[0].comment_write_state().0, 1);
    app.save_markers(&ctx, 0, false, false);
    assert!(!app.marker_saving(0));
    assert!(app.takm_note.as_ref().unwrap().0.contains("2번 화면"));
    assert!(app.save_comment_conflict(1, true).is_none());
    wait_for(&ctx, &mut app, |a| a.comments.outstanding == 0);
    assert!(app.save_comment_conflict(0, false).is_none());
}

#[test]
fn shared_save_as_names_second_writer_after_real_failure() {
    let ctx = egui::Context::default();
    let dir = TempDir::new("shared_failed");
    let mut app = shared_edit(&ctx, &dir);
    std::fs::remove_file(dir.join("source.takm")).unwrap();
    app.add_comment(&ctx, 1, vec!["A".into()], 1, 1);
    wait_for(&ctx, &mut app, |a| a.comments.outstanding == 0);
    assert_eq!(app.comments.failed[0].0, app.views[1].file_id);
    let out = dir.join("copy.takm");
    app.save_markers_to(&ctx, 0, Some(|_: &TakViewerApp, _: usize| Some(out.clone())), false);
    assert!(!app.marker_saving(0));
    assert!(!out.exists());
    assert!(app.takm_note.as_ref().unwrap().0.contains("2번 화면"));
    assert!(app.save_comment_conflict(1, true).is_none());
}

fn failed_owner(ctx: &egui::Context, dir: &Path) -> TakViewerApp {
    let mut app = prepared(ctx, dir);
    let comment = Comment {
        id: 1025, markers: vec!["A".into()], start: 2, end: 2,
        comment_type: String::new(), type_meaning: None, text: "keep".into(),
    };
    let path = dir.join("source.takm");
    let event = Event::of(EventKind::Add, &comment, "t".into(), "source.takm|0".into());
    let owner = &mut app.views[0];
    owner.comments.list.apply(&event);
    owner.comments.failed = Some("writer failed".into());
    app.comments.failed.push((owner.file_id, path, event));
    let shared = owner.shared_file().unwrap();
    owner.publish_shared_file();
    app.new_layout_tab();
    app.dock = dock::default_layout_for(&[0]);
    app.views[0].show_shared_file(shared, 99, 1., 0.);
    assert!(app.views[0].comments.failed.is_some());
    app
}

#[test]
fn review_d7c_save_as_names_the_comment_owner() {
    let ctx = egui::Context::default();
    let dir = TempDir::new("comment_owner");
    let mut app = failed_owner(&ctx, &dir);
    app.save_markers_to(&ctx, 0, Some(|_: &TakViewerApp, _: usize| Some(dir.join("bad.takm"))), false);
    assert!(!app.marker_saving(0));
    let note = &app.takm_note.as_ref().unwrap().0;
    assert!(note.contains("1번 탭") && note.contains("1번 화면") && note.contains("댓글"), "{note}");
}

#[test]
fn review_d7c_second_hand_save_as_after_owner_recovers() {
    let ctx = egui::Context::default();
    let dir = TempDir::new("second_save");
    let mut app = failed_owner(&ctx, &dir);
    let id = app.layout_tabs.tabs()[0].id;
    assert!(app.switch_layout_tab_internal(id));
    for name in ["recovered.takm", "again.takm"] {
        let output = dir.join(name);
        app.save_markers_to(&ctx, 0, Some(|_: &TakViewerApp, _: usize| Some(output.clone())), false);
        assert!(app.marker_saving(0), "{name} {:?}", app.takm_note);
        wait_for(&ctx, &mut app, |a| !a.marker_saving(0));
        assert!(app.comments.failed.is_empty(), "{name} {:?}", app.takm_note);
        let comments = tak_core::takm::read_comments(&output).unwrap().comments();
        assert_eq!(comments.get(1025).unwrap().text, "keep");
    }
}
