use crate::app::*;
use super::support::*;

#[test]
fn settings_saved_before_the_comments_pane_still_load_with_folders_and_layout() {
    // v0.16.0 text: no COMMENTS pane in the layout (it is not in the first arrangement).
    let mut layout = dock::default_layout();
    dock::add_view(&mut layout, 1, dock::NOMINAL_AREA);
    let s = Settings { workspace_roots: vec![r"C:\data".into()], layout: Some(layout), layout_version: dock::LAYOUT_VERSION, ..Settings::default() };
    let text = ron::to_string(&s).unwrap();
    assert!(!text.contains("Comments") && !text.contains("Devices"), "{text}");
    let mut st = FileLike::default();
    eframe::set_value(&mut st, eframe::APP_KEY, &s);
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, Some(&st), vec![], None, None);
    app.hold_loads = true;
    assert_eq!(app.workspace.roots(), &[PathBuf::from(r"C:\data")], "saved folders kept");
    for pane in [Pane::Explorer, Pane::Graph, Pane::Labeling, Pane::EditTools, Pane::Selected] {
        assert!(dock::has(&app.dock, pane), "layout kept: {pane:?}");
    }
    assert!(!dock::has(&app.dock, Pane::Comments));
    // Opened from the menu: a tab next to the selected marker; saved and read back.
    app.show_pane(Pane::Comments);
    app.sync_settings();
    let again: Settings = ron::from_str(&ron::to_string(&app.settings).unwrap()).unwrap();
    assert!(dock::has(again.layout.as_ref().unwrap(), Pane::Comments));
    // The four-view limit and shared-file rule do not depend on the new pane.
    for k in 1..6 {
        app.open_side(&ctx, missing(k));
    }
    assert_eq!(app.open_views().len(), MAX_VIEWS);
    app.open(&ctx, missing(2));
    let files: Vec<_> = app.open_views().iter().filter_map(|&k| app.views[k].target().map(Path::to_path_buf)).collect();
    assert_eq!(files.len(), 4);
    assert_eq!(files.iter().filter(|path| **path == missing(2)).count(), 2, "the same file may occupy two views");
}

#[test]
fn command_runs_read_comment_files_but_never_write_them() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("command_run");
    let dir = _dir_guard.to_path_buf();
    two_comments_on_disk(&dir);
    let before = std::fs::read(dir.join("a.takm")).unwrap();
    let mut app = comment_app(&ctx, &dir, true);
    assert_eq!(ids(&app), vec![1, 2], "read, so --screenshot shows the blocks");
    app.views[0].select(0, false);
    assert!(app.comment_ready(0).unwrap_err().contains("명령 실행"));
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::M)]);
    app.delete_comment(&ctx, 0, 1);
    frame_with(&ctx, &mut app, vec![]);
    assert_eq!(ids(&app), vec![1, 2]);
    assert!(app.comment_writer.is_none());
    assert_eq!(std::fs::read(dir.join("a.takm")).unwrap(), before);
    // A screenshot run is a command run too.
    let shot = AutoShot { out: PathBuf::from("x.png"), output: Default::default(), frame: None, select: None, plate: None, range: None, working_range: None, reverse_playing: false, menu_capture: false, edit_tools: false, edit_pattern: false, edit_layout: 0, labeling_link: false, comments: false, pick_comment: None, edit_comment: None, comment_types: false, c3d_export: false, type_strip: None, overlays: vec![], hide: vec![], hover: None, scene_view: None, scene_follow: false, stage: 0 };
    assert!(TakViewerApp::build(&ctx, None, vec![], Some(shot), None).no_persist);
}

#[test]
fn the_status_bar_counts_comments_and_says_when_a_save_failed() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("status");
    let dir = _dir_guard.to_path_buf();
    two_comments_on_disk(&dir);
    let mut app = comment_app(&ctx, &dir, false);
    let now = || ctx.input(|i| i.time);
    assert_eq!(app.comment_status(0, now()).map(|s| s.0), Some("Comments 2".to_owned()));
    let out = frame_with(&ctx, &mut app, vec![]);
    assert_eq!(text_rects(&out, "Comments 2").len(), 1, "painted in the status bar");
    // A write not confirmed yet.
    app.views[0].comments.pending = 1;
    assert_eq!(app.comment_status(0, now()).map(|s| s.0), Some("Comments 2 · saving…".to_owned()));
    app.views[0].comments.pending = 0;
    // Saving fails (the folder is gone): the comment stays, the status bar says so.
    app.views[0].comments.target = Some(Ok(dir.join("gone").join("a.takm")));
    app.views[0].select(0, false);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::M)]);
    until_saved(&ctx, &mut app);
    let (text, tip, warn) = app.comment_status(0, now()).unwrap();
    assert_eq!((text.as_str(), warn), ("Comments 3 · 저장 못 함", true));
    assert!(tip.contains("저장하지 못했어요"), "{tip}");
    assert_eq!(ids(&app), vec![1, 2, 3], "the comment stays on screen");
    let out = frame_with(&ctx, &mut app, vec![]);
    assert_eq!(text_rects(&out, "⚠ Comments 3 · 저장 못 함").len(), 1);
    // While the comment file is read there is no item yet.
    app.views[0].comments.target = None;
    assert!(app.comment_status(0, now()).is_none());
}

#[test]
fn the_block_layout_is_made_again_only_when_the_comments_change() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("layout");
    let dir = _dir_guard.to_path_buf();
    two_comments_on_disk(&dir);
    let mut app = comment_app(&ctx, &dir, false);
    let builds = app.views[0].comments.blocks.builds;
    assert!(builds >= 1);
    for _ in 0..10 {
        frame_with(&ctx, &mut app, vec![]);
    }
    app.views[0].pb.set_frame(5, 0.0);
    frame_with(&ctx, &mut app, vec![]);
    assert_eq!(app.views[0].comments.blocks.builds, builds, "frames and a frame change reuse it");
    app.views[0].select(0, false);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::M)]);
    until_saved(&ctx, &mut app);
    assert_eq!(app.views[0].comments.blocks.builds, builds + 1, "a new comment: once more");
}
