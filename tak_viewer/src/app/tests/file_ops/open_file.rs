use super::*;
use super::super::{close_wait_until, wait_for_close_edit};
use crate::app::history::undo::Part;
use crate::storage::file_ops::Op;
use std::fs;

const REFUSAL: &str = "열려 있는 파일은 닫은 뒤 해 주세요: a.takm";

/// WORKSPACE keeps this spelling. Save rebinds the view to the real folder or Windows long path.
fn listed_file(d: &HomeDir) -> PathBuf {
    let root = d.0.join("real");
    fs::create_dir_all(root.join("takes")).unwrap();
    #[cfg(unix)]
    let root = {
        let link = d.0.join("link");
        std::os::unix::fs::symlink(root, &link).unwrap();
        link
    };
    let path = root.join("takes").join("a.takm");
    make_takm(&path);
    path
}

fn open_and_save(ctx: &egui::Context, app: &mut TakViewerApp, listed: &Path) {
    app.open_in(ctx, 0, listed.to_owned());
    close_wait_until(ctx, app, |app| app.views[0].path() == Some(listed) && !app.views[0].busy());
    wait_comment_ids(ctx, app, 0);
    app.views[0].select(0, false);
    app.views[0].pb.frame = 10;
    app.observe(true);
    let before = app.views[0].edit_document.as_ref().unwrap().lock().unwrap().revision();
    app.delete_selected(ctx, 0);
    wait_for_close_edit(ctx, app, before);
    assert!(app.views[0].marker_dirty());
    app.save_markers(ctx, 0, false, false);
    assert!(app.marker_saving(0), "{}", takm_note(app));
    assert!(!app.file_op(ctx, Op::Rename { from: listed.to_owned(), name: "busy".into() }));
    assert_eq!(takm_note(app), REFUSAL);
    close_wait_until(ctx, app, |app| !app.marker_saving(0));
    assert!(!app.views[0].marker_dirty(), "{}", takm_note(app));
    let saved = app.views[0].path().unwrap();
    assert_ne!(listed, saved);
    assert_eq!(saved, fs::canonicalize(listed).unwrap());
    #[cfg(windows)]
    assert!(saved.to_string_lossy().starts_with(r"\\?\"));
}

fn refuse_after_save(case: &str, folder: bool, operation: impl FnOnce(PathBuf, PathBuf) -> Op) {
    let ctx = egui::Context::default();
    let d = HomeDir::new(case);
    let listed = listed_file(&d);
    let dest = d.0.join("out");
    fs::create_dir(&dest).unwrap();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    open_and_save(&ctx, &mut app, &listed);
    let before = fs::read(&listed).unwrap();
    let actions = app.history.kinds();
    let target = if folder { listed.parent().unwrap().to_owned() } else { listed.clone() };
    let op = operation(target, dest.clone());
    let trash = matches!(op, Op::Trash { .. });
    app.file_op(&ctx, op);
    until_files_done(&ctx, &mut app);
    let message = takm_note(&app);
    let changed = !listed.exists();
    // Even a broken guard on the base must leave no test file in the system trash.
    if changed && trash {
        undo_key(&ctx, &mut app);
        until_files_done(&ctx, &mut app);
        assert!(listed.is_file(), "restore test file");
    }
    assert_eq!(message, REFUSAL, "source disappeared = {changed}");
    assert!(!changed && fs::read(&listed).unwrap() == before);
    assert_eq!(fs::read_dir(&dest).unwrap().count(), 0);
    assert_eq!(fs::read_dir(listed.parent().unwrap()).unwrap().count(), 1);
    assert_eq!(app.history.kinds(), actions);
}

fn rename(from: PathBuf, _: PathBuf) -> Op { Op::Rename { from, name: "b".into() } }
fn move_to(path: PathBuf, dest: PathBuf) -> Op { Op::Paste { sources: vec![path], dest, cut: true } }
fn trash(path: PathBuf, _: PathBuf) -> Op { Op::Trash { paths: vec![path] } }

#[test]
fn s4f_saved_rename() { refuse_after_save("saved_rename", false, rename); }
#[test]
fn s4f_saved_move() { refuse_after_save("saved_move", false, move_to); }
#[test]
fn s4f_saved_trash() { refuse_after_save("saved_trash", false, trash); }
#[test]
fn s4f_saved_folder_rename() { refuse_after_save("saved_folder_rename", true, rename); }
#[test]
fn s4f_saved_folder_move() { refuse_after_save("saved_folder_move", true, move_to); }
#[test]
fn s4f_saved_folder_trash() { refuse_after_save("saved_folder_trash", true, trash); }

#[test]
fn s4f_batch_checks_the_last_file_before_moving_the_first() {
    let ctx = egui::Context::default();
    let d = HomeDir::new("saved_batch");
    let listed = listed_file(&d);
    let first = listed.with_file_name("first.takm");
    make_takm(&first);
    let dest = d.0.join("out");
    fs::create_dir(&dest).unwrap();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    open_and_save(&ctx, &mut app, &listed);
    let sources = vec![first.clone(), listed.clone()];
    app.explorer.clipboard = Some(explorer::Clipboard { paths: sources.clone(), cut: true });
    app.file_op(&ctx, Op::Paste { sources, dest: dest.clone(), cut: true });
    until_files_done(&ctx, &mut app);
    assert_eq!(takm_note(&app), REFUSAL);
    assert!(first.exists() && listed.exists() && app.explorer.clipboard.is_some());
    assert_eq!(fs::read_dir(dest).unwrap().count(), 0);
}

#[test]
fn s4f_undo_rename_of_saved_file_in_hidden_tab_stays_available() {
    let ctx = egui::Context::default();
    let d = HomeDir::new("saved_replay");
    let listed = listed_file(&d);
    let original = listed.with_file_name("original.takm");
    fs::rename(&listed, &original).unwrap();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    frame_with(&ctx, &mut app, vec![]);
    app.file_op(&ctx, Op::Rename { from: original.clone(), name: "a".into() });
    until_files_done(&ctx, &mut app);
    let [Part::Files(change)] = app.history.undo.last().unwrap().as_slice() else { panic!("rename") };
    let change = change.clone();
    open_and_save(&ctx, &mut app, &listed);
    next_empty_tab(&mut app);
    let before = app.history.kinds();
    app.replay_file_change(&ctx, change, false);
    until_files_done(&ctx, &mut app);
    assert_eq!(note(&app), REFUSAL);
    assert!(listed.is_file() && !original.exists());
    assert_eq!(app.history.kinds(), before);
}

#[test]
fn s4f_busy_progress_through_workspace_name_after_save() {
    use crate::storage::take_progress::{saved, Pick, State, Target};
    let ctx = egui::Context::default();
    let d = HomeDir::new("saved_progress");
    let listed = listed_file(&d);
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    open_and_save(&ctx, &mut app, &listed);
    let before = saved(&tak_core::tak::read_take(&listed).unwrap()).unwrap();
    let bytes = fs::read(&listed).unwrap();
    app.views[0].comments.pending = 1;
    app.views[0].publish_shared_file();
    app.pick_progress(&ctx, Pick { target: Target::Local(listed.clone()), before, after: State(Some(3)), stamp: None });
    close_wait_until(&ctx, &mut app, |app| app.progress_job.is_none());
    app.views[0].comments.pending = 0;
    assert_eq!(saved(&tak_core::tak::read_take(&listed).unwrap()), Some(before));
    assert_eq!(takm_note(&app), "진행 중인 작업이 끝난 뒤 진행 상태를 바꿔 주세요.");
    assert!(fs::read(&listed).unwrap() == bytes);
}

#[test]
fn s4f_overlay_counts_until_its_tab_is_closed() {
    let ctx = egui::Context::default();
    let d = HomeDir::new("saved_overlay");
    let listed = listed_file(&d);
    let real = fs::canonicalize(&listed).unwrap();
    let primary = d.0.join("primary.takm");
    make_takm(&primary);
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.open_in(&ctx, 0, primary);
    close_wait_until(&ctx, &mut app, |app| app.views[0].data.is_some() && !app.views[0].busy());
    app.overlay_on(&ctx, listed.clone());
    close_wait_until(&ctx, &mut app, |app| !app.views[0].overlay_loading());
    assert!(app.views[0].has_overlays(), "{:?}", app.overlay_note);
    let tab = app.layout_tabs.active_id().unwrap();
    let change = || Op::Rename { from: real.clone(), name: "b".into() };
    app.file_op(&ctx, change());
    until_files_done(&ctx, &mut app);
    assert_eq!(takm_note(&app), REFUSAL);
    assert!(listed.exists());
    app.close_layout_tab(tab);
    assert!(app.editor_rows().is_empty() && app.layout_tabs.closed_items().next().is_some());
    app.file_op(&ctx, change());
    until_files_done(&ctx, &mut app);
    assert!(listed.with_file_name("b.takm").is_file(), "{}", takm_note(&app));
}

#[test]
fn s4f_redo_cannot_move_a_file_open_under_its_other_name() {
    let ctx = egui::Context::default();
    let d = HomeDir::new("saved_redo");
    let listed = listed_file(&d);
    let dest = d.0.join("out");
    fs::create_dir(&dest).unwrap();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    frame_with(&ctx, &mut app, vec![]);
    app.file_op(&ctx, move_to(listed.clone(), dest.clone()));
    until_files_done(&ctx, &mut app);
    undo_key(&ctx, &mut app);
    until_files_done(&ctx, &mut app);
    let real = fs::canonicalize(&listed).unwrap();
    app.open_in(&ctx, 0, real.clone());
    close_wait_until(&ctx, &mut app, |app| app.views[0].path() == Some(&real) && !app.views[0].busy());
    let before = app.history.redo.len();
    assert_ne!(before, 0);
    redo_key(&ctx, &mut app);
    until_files_done(&ctx, &mut app);
    assert_eq!(note(&app), REFUSAL);
    assert_eq!(app.history.redo.len(), before);
    let copy = dest.join("a.takm");
    assert!(listed.exists() && !copy.exists());
    app.file_op(&ctx, Op::Paste { sources: vec![listed.clone()], dest, cut: false });
    until_files_done(&ctx, &mut app);
    assert!(fs::read(copy).unwrap() == fs::read(listed).unwrap());
}

#[test]
fn s4f_progress_and_undo_update_the_saved_view_and_the_file_together() {
    use crate::storage::take_progress::{saved, Pick, State, Target};
    let ctx = egui::Context::default();
    let d = HomeDir::new("saved_progress_history");
    let listed = listed_file(&d);
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    open_and_save(&ctx, &mut app, &listed);
    let disk = || saved(&tak_core::tak::read_take(&listed).unwrap());
    let before = disk().unwrap();
    let after = State(Some(3));
    app.pick_progress(&ctx, Pick { target: Target::Local(listed.clone()), before, after, stamp: None });
    close_wait_until(&ctx, &mut app, |app| app.progress_job.is_none());
    assert_eq!((disk(), app.views[0].take_progress()), (Some(after), Some(after)));
    undo_key(&ctx, &mut app);
    close_wait_until(&ctx, &mut app, |app| app.progress_job.is_none());
    assert_eq!((disk(), app.views[0].take_progress()), (Some(before), Some(before)));
}
