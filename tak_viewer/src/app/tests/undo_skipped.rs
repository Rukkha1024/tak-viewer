use crate::app::*;
use super::support::*;
use crate::storage::file_ops::Op;
use crate::storage::take_progress::{Pick, State, Target};
use layout_tabs::TabAction;
use tak_core::test_support::TempDir;

// `docs/behavior_undo.md`, "Replay and status": what cannot go back is skipped and said, the step
// before it is taken. Here that step is done by a worker, on the disk.

fn wait(ctx: &egui::Context, app: &mut TakViewerApp) {
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    frame_with(ctx, app, vec![]);
    while app.file_working() || app.progress_job.is_some() || app.progress_batch.is_some() {
        watchdog.pause(|| format!("a worker: {:?} {:?}", app.takm_note, app.history.note));
        frame_with(ctx, app, vec![]);
    }
}

fn replay(ctx: &egui::Context, app: &mut TakViewerApp, redo: bool) -> String {
    app.history.note = None;
    app.undo_redo(ctx, redo);
    wait(ctx, app);
    note(app)
}

/// `act` makes one step of `kind`. A tab rename that can no longer be replayed, because a new tab
/// took the name, comes before it: first for Ctrl+Z, then in another window for Ctrl+Y.
fn the_step_behind_a_lost_tab_name_is_replayed(
    kind: &str, words: [&str; 2], act: impl Fn(&egui::Context, &mut TakViewerApp), changed: impl Fn() -> bool,
) {
    let ctx = egui::Context::default();
    let start = || {
        let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
        frame_with(&ctx, &mut app, vec![]);
        let first = app.layout_tabs.active_id().unwrap();
        (app, first)
    };
    let name = |app: &TakViewerApp, id| app.layout_tabs.tab(id).unwrap().name.clone();
    let sides = |app: &TakViewerApp| (app.history.undo.len(), app.history.redo.len());
    let act = |app: &mut TakViewerApp| { act(&ctx, app); wait(&ctx, app); };

    let (mut app, first) = start();
    act(&mut app);
    assert!(changed(), "{:?}", app.takm_note);
    let old = name(&app, first);
    app.layout_strip_action(&ctx, TabAction::Rename { id: first, name: "tab2".into() });
    let second = app.new_layout_tab();
    assert_eq!(name(&app, second), old, "a new tab takes the free name");
    assert_eq!(app.history.kinds(), [kind, "TabRename"]);
    let said = replay(&ctx, &mut app, false);
    assert!(!changed(), "the disk is as it was after Undo: {said}");
    assert_eq!(said, format!("Undo · {} · 1 skipped", words[0]));
    assert_eq!(sides(&app), (0, 1));
    assert_eq!((name(&app, first).as_str(), name(&app, second)), ("tab2", old));
    // The way back, with nothing to skip.
    let said = replay(&ctx, &mut app, true);
    assert!(changed(), "{said}");
    assert_eq!((said, sides(&app)), (format!("Redo · {}", words[1]), (1, 0)));
    let said = replay(&ctx, &mut app, false);
    assert!(!changed(), "{said}");
    assert_eq!(said, format!("Undo · {}", words[0]), "said once only");

    let (mut app, first) = start();
    let old = name(&app, first);
    app.layout_strip_action(&ctx, TabAction::Rename { id: first, name: "tab2".into() });
    act(&mut app);
    for _ in 0..2 { replay(&ctx, &mut app, false); }
    assert!(!changed());
    assert_eq!((name(&app, first), sides(&app)), (old.clone(), (0, 2)));
    let second = app.new_layout_tab();
    assert_eq!(name(&app, second), "tab2");
    let said = replay(&ctx, &mut app, true);
    assert!(changed(), "done again: {said}");
    assert_eq!(said, format!("Redo · {} · 1 skipped", words[1]));
    assert_eq!((name(&app, first), sides(&app)), (old, (1, 0)));
}

#[test]
fn comment_type_replay_counts_skipped_steps_in_both_directions() {
    use crate::model::comment_types::{read, Change};
    use tak_core::comment_types::{Definition, TypeList};
    let dir = TempDir::new("skipped_types");
    let path = dir.join("types.json");
    let after = TypeList::validate(vec![Definition { name: "Feet".into(), meaning: "Check feet".into() }]).unwrap();
    std::fs::write(&path, serde_json::to_vec(&after).unwrap()).unwrap();
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.use_comment_types(Some(path.clone()), &ctx, false);
    super::close_wait_until(&ctx, &mut app, |app| app.comment_types.ready());
    let change = Change { before: TypeList::default(), after: after.clone() };
    app.finish_comment_types_history(change, None, 0.0);
    for (redo, word) in [(false, "Undo"), (true, "Redo")] {
        skip_two_renames(&mut app, redo);
        app.undo_redo(&ctx, redo);
        super::close_wait_until(&ctx, &mut app, |app| !app.comment_types_saving());
        assert_eq!(read(Some(&path)).types == after, redo);
        assert_eq!(note(&app), format!("{word} · Comment types · 2 skipped"));
    }
}

fn skip_two_renames(app: &mut TakViewerApp, redo: bool) {
    let stack = if redo { &mut app.history.redo } else { &mut app.history.undo };
    for id in [1001, 1002] {
        stack.push(vec![undo::Part::TabRename { id, before: "A".into(), after: "B".into() }]);
    }
}

#[test]
fn conversion_replay_counts_skipped_steps_in_both_directions() {
    use super::undo_save_as::{open_at, recording, settle};
    let ctx = egui::Context::default();
    let dir = TempDir::new("skipped_conversion");
    let source = recording(&dir, "a.tak");
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    open_at(&ctx, &mut app, 0, &source);
    app.save_takm(&ctx, source);
    super::close_wait_until(&ctx, &mut app, |app| app.takm_job.is_none());
    settle(&ctx, &mut app);
    assert_eq!(app.history.kinds(), ["TakmSwitch"]);
    for (redo, word, name) in [(false, "Undo", "a.tak"), (true, "Redo", "a.takm")] {
        skip_two_renames(&mut app, redo);
        let said = replay(&ctx, &mut app, redo);
        assert_eq!(app.views[0].path(), Some(dir.join(name).as_path()));
        assert_eq!(said, format!("{word} · Open {name} · 2 skipped"));
    }
}

#[test]
fn a_file_rename_behind_a_lost_tab_name_is_undone_and_redone_on_the_disk() {
    let dir = TempDir::new("undo_skipped_file");
    let (a, b) = (dir.join("a.takm"), dir.join("b.takm"));
    std::fs::write(&a, b"takm bytes").unwrap();
    the_step_behind_a_lost_tab_name_is_replayed("Files", ["Renamed b.takm to a.takm", "Renamed a.takm to b.takm"],
        |ctx, app| { app.file_op(ctx, Op::Rename { from: a.clone(), name: "b".into() }); },
        || { assert_ne!(a.exists(), b.exists()); b.exists() });
}

fn progress_of(path: &Path) -> Option<String> {
    tak_core::tak::read_take(path).unwrap().meta("Progress").map(str::to_owned)
}

fn labeled(path: &Path) -> Pick {
    Pick { target: Target::Local(path.to_path_buf()), before: State(None), after: State(Some(4)), stamp: None }
}

#[test]
fn a_progress_pick_behind_a_lost_tab_name_is_undone_and_redone_in_the_file() {
    let dir = TempDir::new("undo_skipped_progress");
    let file = dir.join("a.takm");
    make_takm(&file);
    let start = progress_of(&file);
    the_step_behind_a_lost_tab_name_is_replayed("Progress", ["Empty", "Labeled"],
        |ctx, app| app.pick_progress(ctx, labeled(&file)),
        || { let now = progress_of(&file); assert!(now == start || now.as_deref() == Some("4"), "{now:?}"); now != start });
}

#[test]
fn progress_of_many_files_behind_a_lost_tab_name_is_undone_and_redone_in_all() {
    let dir = TempDir::new("undo_skipped_progress_many");
    let files = ["a.takm", "b.takm"].map(|name| dir.join(name));
    for file in &files { make_takm(file); }
    let start = progress_of(&files[0]);
    the_step_behind_a_lost_tab_name_is_replayed("Progress+Progress", ["Empty · 2 files", "Labeled · 2 files"],
        |ctx, app| app.set_progress_many(ctx, files.iter().map(|file| labeled(file)).collect()),
        || {
            let now = files.each_ref().map(|file| progress_of(file));
            assert_eq!(now[0], now[1], "both or none");
            now[0] != start
        });
}
