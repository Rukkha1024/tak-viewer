use crate::app::*;
use super::support::*;

#[test]
fn arrive_waits_for_comments_after_the_staged_markers_are_already_visible() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("staged_comments_arrive");
    let dir = _dir_guard.to_path_buf();
    two_comments_on_disk(&dir);
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    let path = dir.join("a.takm");
    let (_, markers) = std::sync::mpsc::channel();
    app.views[0].show(views::sample_data(path.to_str().unwrap(), &["M", "N"]), markers, 1, 1.0, 0.0);
    let comments = load_c(&path);
    let (tx, rx) = std::sync::mpsc::channel();
    app.views[0].comments_rx = Some(rx);
    let sender = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        tx.send(comments).unwrap();
    });
    arrive(&ctx, &mut app, 0);
    sender.join().unwrap();
    assert_eq!(ids(&app), vec![1, 2]);
    assert!(app.views[0].comments_rx.is_none());
    drop(app);
}

#[test]
fn a_step_of_a_file_waits_until_the_file_is_open_and_read_again() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("undo_open");
    let dir = _dir_guard.to_path_buf();
    two_comments_on_disk(&dir);
    let f = take_files(&dir, &["a.takm", "b.takm"]);
    let (a, b) = (f[0].clone(), f[1].clone());
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.hold_loads = true;
    frame_with(&ctx, &mut app, vec![]);
    app.open(&ctx, a.clone());
    frame_with(&ctx, &mut app, vec![]);
    arrive(&ctx, &mut app, 0);
    assert_eq!((app.views[0].path(), ids(&app)), (Some(a.as_path()), vec![1, 2]));
    // Actions on a.tak: frame, selection, a comment (written to its file).
    for _ in 0..3 {
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::ArrowRight)]);
    }
    label_click(&mut app, 0, false);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::M)]);
    until_saved(&ctx, &mut app);
    assert_eq!(ids(&app), vec![1, 2, 3]);
    // b.tak in the same view.
    app.open(&ctx, b.clone());
    frame_with(&ctx, &mut app, vec![]);
    arrive(&ctx, &mut app, 0);
    assert_eq!((app.views[0].path(), ids(&app)), (Some(b.as_path()), vec![]));
    // (Since v0.17.1 a new comment is selected in the same action: Comment+Selection.)
    assert_eq!(app.history.actions, vec!["Layout", "Frame", "Frame", "Frame", "Selection", "Comment+Selection", "Layout"]);
    assert_eq!(app.history.kinds(), vec!["Comment+Selection"]);
    // No view shows a.takm: Ctrl+Z says so and drops nothing.
    undo_key(&ctx, &mut app);
    assert_eq!((app.views[0].path(), steps(&app, 0)), (Some(b.as_path()), (1, 0)));
    assert_eq!(note(&app), concat!("a.takm 파일이 닫혀 있어요. ", command_key!(), "+Shift+T로 다시 연 뒤 해 주세요."));
    // Open again: while it is read, Ctrl+Z waits and drops nothing.
    app.open(&ctx, a.clone());
    undo_key(&ctx, &mut app);
    assert_eq!((note(&app).as_str(), steps(&app, 0)), ("a.takm 파일을 다 읽은 뒤 다시 해 주세요.", (1, 0)));
    arrive(&ctx, &mut app, 0);
    // Back at its remembered spot, its comments read again from the file (same ids).
    assert_eq!((app.views[0].pb.frame, sel(&app), ids(&app)), (3, (vec![0], Some(0)), vec![1, 2, 3]));
    assert_eq!(steps(&app, 0), (1, 0), "showing it again is no step");
    undo_key(&ctx, &mut app);
    assert_eq!((ids(&app), note(&app).as_str()), (vec![1, 2], "Undo · Comment 3 removed"));
    until_saved(&ctx, &mut app);
    assert!(app.comments.failed.is_empty(), "the undo event must be saved");
    // And forward again.
    redo_key(&ctx, &mut app);
    assert_eq!(steps(&app, 0), (1, 0));
    assert_eq!((app.views[0].pb.frame, sel(&app), ids(&app)), (3, (vec![0], Some(0)), vec![1, 2, 3]));
    until_saved(&ctx, &mut app);
    assert!(app.comments.failed.is_empty(), "the redo event must be saved");
    let kinds: Vec<String> = file_events(&dir).iter().map(|e| format!("{} {}", e.kind.as_str(), e.id)).collect();
    assert_eq!(kinds, vec!["add 1", "add 2", "add 3", "delete 3", "add 3"]);
}

#[test]
fn opens_and_closes_are_one_action_each_keep_four_views_at_most_and_share_repeated_files() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("undo_views");
    let dir = _dir_guard.to_path_buf();
    let f = take_files(&dir, &["a.tak", "b.tak", "c.tak", "d.tak", "e.tak"]);
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.hold_loads = true;
    frame_with(&ctx, &mut app, vec![]);
    let check = |app: &TakViewerApp| {
        let open = app.open_views();
        let files: Vec<&Path> = open.iter().filter_map(|&k| app.views[k].target()).collect();
        assert!(open.len() <= MAX_VIEWS, "{open:?} {files:?}");
        for &a in &open {
            for &b in &open {
                if a < b && app.views[a].path().is_some() && app.views[a].path() == app.views[b].path() {
                    assert!(app.views[a].shares_document(&app.views[b]));
                }
            }
        }
    };
    for p in &f[..4] {
        app.open_side(&ctx, p.clone());
        frame_with(&ctx, &mut app, vec![]);
        arrive_all(&ctx, &mut app);
    }
    assert_eq!(app.open_views(), vec![0, 1, 2, 3]);
    // Close d's view, show d in view 0 instead of a, then e in a new view.
    app.close_view(3);
    frame_with(&ctx, &mut app, vec![]);
    app.activate(0);
    app.open(&ctx, f[3].clone());
    frame_with(&ctx, &mut app, vec![]);
    arrive_all(&ctx, &mut app);
    app.open_side(&ctx, f[4].clone());
    frame_with(&ctx, &mut app, vec![]);
    arrive_all(&ctx, &mut app);
    let end: Vec<Option<PathBuf>> = (0..MAX_VIEWS).map(|k| app.views[k].target().map(Path::to_path_buf)).collect();
    assert_eq!(end, vec![Some(f[3].clone()), Some(f[1].clone()), Some(f[2].clone()), Some(f[4].clone())]);
    check(&app);
    assert_eq!((app.history.actions.len(), steps(&app, 0)), (7, (0, 0)), "{:?}", app.history.actions);
}

#[test]
fn command_runs_record_no_action() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("undo_command_run");
    let dir = _dir_guard.to_path_buf();
    let mut app = comment_app(&ctx, &dir, true);
    for _ in 0..3 {
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::ArrowRight)]);
    }
    label_click(&mut app, 1, false);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::V)]);
    app.settings.scene.grid = !app.settings.scene.grid;
    run_frame(&ctx, &mut app, &[(ctrl(), Key::B)]);
    assert!(app.history.actions.is_empty());
    undo_key(&ctx, &mut app);
    assert_eq!((app.views[0].pb.frame, sel(&app).0, app.views[0].range), (3, vec![1], Some((3, 3))), "nothing undone");
}
