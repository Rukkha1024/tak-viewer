use crate::app::*;
use super::support::*;

// ───────────── `.takm` step ③: Comments in the `.takm`, none on a TAK, save as `.takm` ─────────────

/// The bytes of a file (compared whole: same content).
fn sha(path: &Path) -> Vec<u8> {
    std::fs::read(path).unwrap()
}

/// Frames until the `.takm` conversion has finished.
fn until_converted(ctx: &egui::Context, app: &mut TakViewerApp) {
    // A conversion may wait for the shared Comment writer's disk barrier. Keep its
    // completion wait independent of the functional frame count and latency checks.
    let started = Instant::now();
    let deadline = started + Duration::from_secs(60);
    loop {
        frame_with(ctx, app, vec![]);
        if app.takm_job.is_none() {
            return;
        }
        assert!(Instant::now() < deadline,
            "conversion not finished after {:?}: working={:?}, note={:?}, error={:?}, notice={:?}, outstanding_comments={}",
            started.elapsed(), app.takm_working(), app.takm_note, app.error, app.notice, app.comments.outstanding);
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// `<dir>/a.tak` (a real TAK: the sample) with `a.comments.csv` beside it (comments 1, 2 and
/// a cut-off third line), opened in view 0 (held load, markers M and N).
fn tak_app(ctx: &egui::Context, dir: &Path) -> (TakViewerApp, PathBuf) {
    let tak = dir.join("a.tak");
    std::fs::write(&tak, tak_core::sample_tak::sample_tak()).unwrap();
    two_comments_on_disk(dir);
    let mut csv = Vec::new();
    for (k, e) in tail_read(&dir.join("a.takm")).unwrap().unwrap().events.iter().enumerate() {
        if k == 0 {
            csv.extend(comments::header_line().as_bytes());
        }
        csv.extend(comments::encode(e).as_bytes());
    }
    csv.extend(b"2026-11-13T14:05:09+09:00,add,3,M,1,");
    std::fs::remove_file(dir.join("a.takm")).unwrap();
    std::fs::write(dir.join("a.comments.csv"), csv).unwrap();
    let mut app = TakViewerApp::build(ctx, None, vec![], None, None);
    app.hold_loads = true;
    frame_with(ctx, &mut app, vec![]);
    app.open(ctx, tak.clone());
    frame_with(ctx, &mut app, vec![]);
    arrive(ctx, &mut app, 0);
    (app, tak)
}

#[test]
fn comments_on_a_takm_go_into_its_tail_with_undo_and_redo_and_read_back_the_same() {
    let dir = comment_dir("takm_v2_tail");
    let path = dir.join("a.takm");
    make_takm(&path);
    assert!(std::fs::read(&path).unwrap().starts_with(b"takm.json\0"), "layout 2 fixture");
    comment_tail_roundtrip(&dir);
}

#[test]
fn comments_on_a_v1_takm_go_into_its_csv_tail_with_undo_and_redo() {
    let dir = comment_dir("takm_v1_tail");
    let path = dir.join("a.takm");
    make_v1_takm(&path);
    let original = std::fs::read(&path).unwrap();
    comment_tail_roundtrip(&dir);
    assert!(std::fs::read(path).unwrap().starts_with(&original), "layout 1 appends to the raw CSV");
}

fn comment_tail_roundtrip(dir: &Path) {
    let ctx = egui::Context::default();
    let mut app = comment_app(&ctx, dir, false);
    let takm = dir.join("a.takm");
    let fixed = fixed_part(&takm);
    // Add (M twice), type (T on the new comment), note, delete, undo, redo.
    app.views[0].select(0, false);
    app.views[0].range = Some((2, 5));
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::M)]);
    app.views[0].pb.set_frame(7, 0.0);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::M)]);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::T)]);
    let mut two = app.views[0].comments.list.get(2).cloned().unwrap();
    assert_eq!(two.comment_type, comments::TYPES[0]);
    two.text = "흔들림".into();
    assert!(app.edit_comment(&ctx, 0, two));
    frame_with(&ctx, &mut app, vec![]);
    app.delete_comment(&ctx, 0, 1);
    frame_with(&ctx, &mut app, vec![]);
    undo_key(&ctx, &mut app);
    assert_eq!(ids(&app), vec![1, 2]);
    redo_key(&ctx, &mut app);
    assert_eq!(ids(&app), vec![2]);
    until_saved(&ctx, &mut app);
    // Every change is a line in the tail; the fixed part is untouched; no CSV.
    let ev = file_events(dir);
    let kinds: Vec<(&str, u64)> = ev.iter().map(|e| (e.kind.as_str(), e.id)).collect();
    assert_eq!(kinds, vec![("add", 1), ("add", 2), ("edit", 2), ("edit", 2), ("delete", 1), ("add", 1), ("delete", 1)]);
    let label = takm_label(&takm);
    assert!(ev.iter().all(|e| e.file_a == label), "file_a = name|fixed length");
    assert_fixed_part_preserved(&takm, &fixed);
    assert!(!dir.join("a.comments.csv").exists());
    // Read again (as an open does): the same list.
    let again = views::CommentsLoad::read(&takm).parsed.unwrap().comments();
    assert_eq!(again.list(), app.views[0].comments.list.list());
    assert_eq!(app.views[0].comments.list.get(2).map(|c| (c.comment_type.as_str(), c.text.as_str())), Some((comments::TYPES[0], "흔들림")));
}

#[test]
fn a_comment_csv_next_to_a_takm_is_neither_read_nor_written() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("takm_csv_beside");
    let dir = _dir_guard.to_path_buf();
    two_comments_on_disk(&dir);
    std::fs::write(dir.join("a.comments.csv"), tak_core::takm::read_tail_text(&dir.join("a.takm")).unwrap()).unwrap();
    std::fs::remove_file(dir.join("a.takm")).unwrap();
    let before = std::fs::read(dir.join("a.comments.csv")).unwrap();
    let mut app = comment_app(&ctx, &dir, false);
    assert!(app.views[0].comments.list.is_empty(), "the CSV is not read");
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::M)]);
    until_saved(&ctx, &mut app);
    assert_eq!(ids(&app), vec![1]);
    assert_eq!(std::fs::read(dir.join("a.comments.csv")).unwrap(), before, "nor written");
    assert_eq!(file_events(&dir).len(), 1, "the comment is in the .takm");
}

#[test]
fn a_tak_has_no_comments_and_m_the_button_and_t_write_nothing_and_say_why() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("tak_no_comments");
    let dir = _dir_guard.to_path_buf();
    let (mut app, tak) = tak_app(&ctx, &dir);
    let csv = std::fs::read(dir.join("a.comments.csv")).unwrap();
    let tak_sha = sha(&tak);
    assert!(app.views[0].comments.list.is_empty(), "its CSV is not read: no blocks on the band");
    assert_eq!(app.comment_writable(0).unwrap_err(), views::TAK_NO_COMMENTS);
    // M (tap and hold), the Comment button (dim, still says why), T.
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::M)]);
    assert_eq!(takm_note(&app), views::TAK_NO_COMMENTS);
    app.takm_note = None;
    key_down(&ctx, &mut app, Key::M);
    app.views[0].pb.set_frame(5, 0.0);
    key_up(&ctx, &mut app, Key::M);
    assert!(app.hold.is_none());
    assert_eq!(takm_note(&app), views::TAK_NO_COMMENTS);
    let out = frame_with(&ctx, &mut app, vec![]);
    let pane = place_of(&app, Pane::Comments);
    let reasons = text_rects(&out, views::TAK_NO_COMMENTS);
    assert_eq!(reasons.iter().filter(|r| r.center().y > app.dock_area.bottom()).count(), 1, "the status bar says why");
    assert_eq!(reasons.iter().filter(|r| pane.contains(r.center())).count(), 1, "the pane also says why");
    assert_eq!(reasons.len(), 2);
    app.takm_note = None;
    let button = text_rects(&out, "Comment")[0];
    click_at(&ctx, &mut app, button.center());
    assert_eq!(takm_note(&app), views::TAK_NO_COMMENTS);
    app.takm_note = None;
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::T)]);
    assert_eq!(takm_note(&app), views::TAK_NO_COMMENTS);
    app.takm_note = None;
    // The range on the band strip works as before.
    app.views[0].pb.set_frame(2, 0.0);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::V)]);
    app.views[0].pb.set_frame(6, 0.0);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::B)]);
    assert_eq!(app.views[0].range, Some((2, 6)));
    // The COMMENTS pane: the reason and the button, no list.
    app.show_pane(Pane::Comments);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert_eq!(text_rects(&out, views::TAK_NO_COMMENTS).len(), 1, "in the pane");
    assert_eq!(text_rects(&out, "Save as .takm").len(), 1);
    assert!(text_rects(&out, "No Comments yet. Press M to add one.").is_empty());
    // Nothing written anywhere.
    frame_with(&ctx, &mut app, vec![]);
    assert!(app.views[0].comments.list.is_empty() && app.comments.writer.is_none());
    assert_eq!(std::fs::read(dir.join("a.comments.csv")).unwrap(), csv);
    assert!(!dir.join("a.takm").exists());
    assert_eq!(sha(&tak), tak_sha);
}

#[test]
fn the_comments_pane_button_saves_the_tak_as_takm_without_blocking_and_the_view_switches_keeping_its_place() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("takm_save_pane");
    let dir = _dir_guard.to_path_buf();
    let (mut app, tak) = tak_app(&ctx, &dir);
    let (csv, tak_sha, tak_meta) = (sha(&dir.join("a.comments.csv")), sha(&tak), std::fs::metadata(&tak).unwrap());
    // Where the view is: frame, camera, selection, range.
    app.views[0].pb.set_frame(5, 0.0);
    label_click(&mut app, 1, false);
    app.views[0].range = Some((2, 7));
    app.views[0].cam.yaw += 0.5;
    let cam = app.views[0].cam.yaw;
    app.show_pane(Pane::Comments);
    let out = frame_with(&ctx, &mut app, vec![]);
    let button = text_rects(&out, "Save as .takm")[0];
    // The conversion thread waits until the test lets it go: frames go on meanwhile.
    let (go, gate) = std::sync::mpsc::channel();
    app.takm_gate = Some(gate);
    let out = click_at(&ctx, &mut app, button.center());
    assert!(app.takm_job.is_some() && !dir.join("a.takm").exists());
    assert_eq!(text_rects(&out, "Saving a.tak as .takm…").len(), 2, "the status bar and the pane say it is working");
    for _ in 0..5 {
        frame_with(&ctx, &mut app, vec![]);
    }
    assert!(app.takm_job.is_some(), "frames went on while it waited");
    go.send(()).unwrap();
    until_converted(&ctx, &mut app);
    let line = takm_note(&app);
    assert!(line.starts_with("Saved a.takm · ") && line.contains(" MB → ") && line.contains("Added 2 Comments from CSV"), "{line}");
    // The view reads the .takm at the same place, with the CSV's comments.
    assert_eq!(app.views[0].target(), Some(dir.join("a.takm").as_path()));
    arrive(&ctx, &mut app, 0);
    let v = &app.views[0];
    assert_eq!((v.pb.frame, v.cam.yaw, v.range), (5, cam, Some((2, 7))));
    assert_eq!(sel(&app), (vec![1], Some(1)));
    assert_eq!(ids(&app), vec![1, 2]);
    // TAK and CSV untouched; the new file holds the two comment lines.
    let meta = std::fs::metadata(&tak).unwrap();
    assert_eq!((sha(&tak), meta.len(), meta.modified().unwrap()), (tak_sha, tak_meta.len(), tak_meta.modified().unwrap()));
    assert_eq!(sha(&dir.join("a.comments.csv")), csv);
    assert_eq!(file_events(&dir).len(), 2);
    // M works at once.
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::M)]);
    until_saved(&ctx, &mut app);
    assert_eq!(file_events(&dir).len(), 3);
    // Ctrl+Z: the comment, then the switch (the TAK again at its place; the .takm stays).
    undo_key(&ctx, &mut app);
    until_saved(&ctx, &mut app);
    assert!(app.comments.failed.is_empty(), "the undo event must be saved before switching files");
    undo_key(&ctx, &mut app);
    assert_eq!((app.views[0].target(), note(&app).as_str()), (Some(tak.as_path()), "Undo · Open a.tak"));
    arrive(&ctx, &mut app, 0);
    assert_eq!((app.views[0].pb.frame, app.views[0].range), (5, Some((2, 7))));
    assert!(dir.join("a.takm").exists());
    until_saved(&ctx, &mut app);
}

#[test]
fn the_file_menu_item_is_dim_with_its_reason_and_saves_the_active_tak() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("takm_save_menu");
    let dir = _dir_guard.to_path_buf();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.hold_loads = true;
    let out = frame_with(&ctx, &mut app, vec![]);
    let out = click_at(&ctx, &mut app, text_rects(&out, "File")[0].center());
    assert_eq!(text_rects(&out, "지금 화면에 TAK를 열면 쓸 수 있어요.").len(), 1, "dim, the reason under it");
    click_at(&ctx, &mut app, text_rects(&out, "Save as .takm")[0].center());
    assert!(app.takm_job.is_none());
    let tak = dir.join("a.tak");
    std::fs::write(&tak, tak_core::sample_tak::sample_tak()).unwrap();
    app.open(&ctx, tak.clone());
    frame_with(&ctx, &mut app, vec![]);
    arrive(&ctx, &mut app, 0);
    // (The menu may still be open after the click on the dim item.)
    let mut out = frame_with(&ctx, &mut app, vec![]);
    if text_rects(&out, "Save as .takm").is_empty() {
        out = click_at(&ctx, &mut app, text_rects(&out, "File")[0].center());
    }
    assert!(text_rects(&out, "지금 화면에 TAK를 열면 쓸 수 있어요.").is_empty());
    click_at(&ctx, &mut app, text_rects(&out, "Save as .takm")[0].center());
    until_converted(&ctx, &mut app);
    assert_eq!(app.views[0].target(), Some(dir.join("a.takm").as_path()));
    arrive(&ctx, &mut app, 0);
    // On a .takm the item is dim and says why.
    let out = frame_with(&ctx, &mut app, vec![]);
    let out = click_at(&ctx, &mut app, text_rects(&out, "File")[0].center());
    assert_eq!(text_rects(&out, "지금 화면의 파일이 TAK가 아니에요(이미 .takm).").len(), 1);
}

#[test]
fn the_explorer_menu_saves_a_tak_no_view_shows_and_lists_its_folder_again() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("takm_save_explorer");
    let dir = _dir_guard.to_path_buf();
    let tak = dir.join("b.tak");
    std::fs::write(&tak, tak_core::sample_tak::sample_tak()).unwrap();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.hold_loads = true;
    app.open_workspace(dir.clone());
    // The folder is listed (background), then the file's row is right-clicked.
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    let row = loop {
        let out = frame_with(&ctx, &mut app, vec![]);
        if let Some(r) = text_rects(&out, "b.tak").first() {
            break Some(*r);
        }
        watchdog.pause(|| format!("file row missing for {tak:?}. Listing pending: {}", app.workspace.is_loading()));
    };
    let out = right_click_at(&ctx, &mut app, row.expect("the file row").center());
    click_at(&ctx, &mut app, text_rects(&out, "Save as .takm")[0].center());
    until_converted(&ctx, &mut app);
    assert!(takm_note(&app).starts_with("Saved b.takm"), "{}", takm_note(&app));
    assert!(dir.join("b.takm").exists());
    assert_eq!(app.views[0].target(), None, "converted only: no view showed it");
    assert!(app.workspace.listing(&dir).is_some(), "its folder is read again");
}

#[test]
fn an_existing_takm_is_opened_not_overwritten() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("takm_exists");
    let dir = _dir_guard.to_path_buf();
    let (mut app, tak) = tak_app(&ctx, &dir);
    two_comments_on_disk(&dir);
    let before = std::fs::read(dir.join("a.takm")).unwrap();
    app.save_takm(&ctx, tak.clone());
    until_converted(&ctx, &mut app);
    assert_eq!(takm_note(&app), "Opened existing a.takm.");
    assert_eq!(std::fs::read(dir.join("a.takm")).unwrap(), before);
    assert_eq!(app.views[0].target(), Some(dir.join("a.takm").as_path()));
    arrive(&ctx, &mut app, 0);
    assert_eq!(ids(&app), vec![1, 2], "its own comments");
}

#[test]
fn no_takm_is_made_under_input_or_in_a_command_run() {
    let ctx = egui::Context::default();
    let _root_guard = comment_dir("takm_input");
    let root = _root_guard.to_path_buf();
    std::fs::create_dir_all(root.join("apps")).unwrap();
    std::fs::create_dir_all(root.join("input").join("raw")).unwrap();
    std::fs::write(root.join("AGENTS.md"), "x").unwrap();
    std::fs::write(root.join("apps").join("AGENTS.md"), "x").unwrap();
    let tak = root.join("input").join("raw").join("a.tak");
    std::fs::write(&tak, tak_core::sample_tak::sample_tak()).unwrap();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.save_takm(&ctx, tak.clone());
    until_converted(&ctx, &mut app);
    assert!(takm_note(&app).contains("input/ 폴더 안이라 .takm을 만들지 않아요"), "{}", takm_note(&app));
    assert!(!root.join("input").join("raw").join("a.takm").exists());
    // A command run converts nothing.
    let other = root.join("a.tak");
    std::fs::write(&other, tak_core::sample_tak::sample_tak()).unwrap();
    app.set_command_run();
    app.save_takm(&ctx, other);
    assert!(app.takm_job.is_none());
    assert_eq!(takm_note(&app), "명령 실행은 파일을 만들지 않아요.");
    assert!(!root.join("a.takm").exists());
}
