use crate::app::*;
use super::support::*;
use super::close_wait_until as wait;
use super::take_progress::wait_for_progress;
use crate::storage::take_progress::{Pick, State, Target};
use tak_core::tak::Uid;
use tak_core::test_support::TempDir;

mod edit_again;

// Save As gives an open file a new name. Every step of `docs/behavior_undo.md`, table "Steps",
// still finds its file afterwards, for undo and redo, and the steps of other files stay theirs.

/// `<dir>/<name>`: a synthetic recording with the markers A and B.
pub(super) fn recording(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    let bytes = tak_core::sample_tak::sample_tak_for_label_assignments();
    if name.ends_with(".tak") {
        std::fs::write(&path, bytes).unwrap();
    } else {
        tak_core::takm::write(&mut std::fs::File::create(&path).unwrap(), &bytes, "synthetic.tak", "").unwrap();
    }
    path
}

pub(super) fn settle(ctx: &egui::Context, app: &mut TakViewerApp) {
    wait(ctx, app, |app| (0..MAX_VIEWS).all(|slot| {
        let view = &app.views[slot];
        !view.busy() && !app.marker_job_running(slot) && !app.marker_saving(slot) && view.edit_refresh.is_none() && view.comments.pending == 0
    }));
}

pub(super) fn open_at(ctx: &egui::Context, app: &mut TakViewerApp, slot: usize, path: &Path) {
    if slot > 0 && !app.open_views().contains(&slot) { dock::add_view(&mut app.dock, slot as u8, dock::NOMINAL_AREA); }
    app.open_in(ctx, slot, path.to_path_buf());
    wait(ctx, app, |app| app.views[slot].path() == Some(path) && !app.views[slot].busy());
    if tak_core::takm::is_takm_path(path) { wait_comment_ids(ctx, app, slot); }
    app.observe(true);
}

/// One name for one file: on Windows a saved file goes by its long name, `\\?\C:\…`.
fn real(path: &Path) -> PathBuf { std::fs::canonicalize(path).unwrap_or_else(|_| path.into()) }

fn shown(app: &TakViewerApp, slot: usize) -> PathBuf { real(app.views[slot].path().unwrap()) }

/// Save As works with an unsaved marker edit only.
fn save_as(ctx: &egui::Context, app: &mut TakViewerApp, slot: usize, to: &Path) {
    settle(ctx, app);
    let chosen = to.to_path_buf();
    app.save_markers_to(ctx, slot, Some(move |_: &TakViewerApp, _: usize| Some(chosen)), false);
    settle(ctx, app);
    assert_eq!(shown(app, slot), real(to), "{:?} {:?}", app.notice, app.takm_note);
    assert!(!app.views[slot].marker_dirty());
}

/// What a person made in the file of view `slot`: every marker with its label and where it is in
/// each frame, every Comment. Read from what is shown: the document behind it is loaded with the
/// first edit only.
type Content = (Vec<(String, Option<(Uid, i32)>, Vec<Option<[u32; 3]>>)>, Vec<Comment>);

fn content(app: &TakViewerApp, slot: usize) -> Content {
    let view = &app.views[slot];
    let data = view.data.as_ref().unwrap();
    let markers = data.markers.iter().map(|m| (m.name.clone(), m.parent.zip(m.slot), (data.start_frame..=data.end_frame)
        .map(|frame| m.position(frame).map(|at| [at.x, at.y, at.z].map(f32::to_bits))).collect()));
    let mut comments = view.comments.list.list().to_vec();
    comments.sort_by_key(|c| c.id);
    (markers.collect(), comments)
}

/// Take the first marker out of one frame.
pub(super) fn cut(ctx: &egui::Context, app: &mut TakViewerApp, slot: usize, frame: i64) {
    app.views[slot].select(0, false);
    app.views[slot].set_range(frame, frame);
    app.observe(true);
    app.delete_selected(ctx, slot);
}

fn undo(ctx: &egui::Context, app: &mut TakViewerApp, redo: bool) {
    if redo { redo_key(ctx, app); } else { undo_key(ctx, app); }
    settle(ctx, app);
}

fn newest(app: &TakViewerApp, slot: usize) -> Comment {
    app.views[slot].comments.list.list().iter().max_by_key(|c| c.id).unwrap().clone()
}

#[test]
fn every_step_of_a_file_is_undone_and_redone_after_save_as() {
    let ctx = egui::Context::default();
    let dir = TempDir::new("undo_save_as_steps");
    let (a, b) = (recording(&dir, "a.takm"), recording(&dir, "b.takm"));
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    open_at(&ctx, &mut app, 0, &a);
    open_at(&ctx, &mut app, 1, &b);
    assert!(app.history.undo.is_empty());
    let both = |app: &TakViewerApp| [content(app, 0), content(app, 1)];
    type Step = fn(&egui::Context, &mut TakViewerApp);
    let steps: [(&str, Step); 10] = [
        ("Comment in a", |c, a| a.add_comment(c, 0, vec!["A".into()], 2, 3)),
        ("Comment in b", |c, a| a.add_comment(c, 1, vec!["B".into()], 4, 4)),
        ("edit in b", |c, a| cut(c, a, 1, 1)),
        ("edit in a", |c, a| cut(c, a, 0, 3)),
        ("text in a", |c, a| { let now = newest(a, 0); a.edit_comment(c, 0, Comment { text: "look".into(), ..now }); }),
        ("second Comment in a", |c, a| a.add_comment(c, 0, vec!["B".into()], 5, 6)),
        ("edit in a again", |c, a| cut(c, a, 0, 4)),
        ("Comment of b deleted", |c, a| { let id = newest(a, 1).id; a.delete_comment(c, 1, id); }),
        ("both Comments of a deleted", |c, a| { let ids: Vec<_> = a.views[0].comments.list.list().iter().map(|c| c.id).collect(); a.delete_comments(c, 0, &ids, false); }),
        ("last edit in b", |c, a| cut(c, a, 1, 2)),
    ];
    let mut seen = vec![both(&app)];
    for (what, step) in steps {
        let count = app.history.undo.len();
        step(&ctx, &mut app);
        settle(&ctx, &mut app);
        assert_eq!(app.history.undo.len(), count + 1, "{what}: {:?}", app.history.kinds());
        seen.push(both(&app));
        assert_ne!(seen[count], seen[count + 1], "{what}");
    }
    let last = steps.len();
    let walk = |app: &mut TakViewerApp, from: usize, to: usize, when: &str| {
        let redo = to > from;
        let mut at = from;
        while at != to {
            undo(&ctx, app, redo);
            let what = steps[if redo { at } else { at - 1 }].0;
            at = if redo { at + 1 } else { at - 1 };
            assert!(both(app) == seen[at], "{when}, {what}, redo {redo}: {}", note(app));
            assert!(!note(app).contains("skipped"), "{when}, {what}: {}", note(app));
            assert_eq!(steps_left(app), (at, last - at), "{when}, {what}");
        }
    };
    walk(&mut app, last, 5, "before");
    // Steps on both sides of the history, and an own step between those of the other file.
    let c = dir.join("c.takm");
    save_as(&ctx, &mut app, 0, &c);
    assert!(both(&app) == seen[5], "saving changes no content");
    walk(&mut app, 5, last, "saved once");
    walk(&mut app, last, 0, "saved once");
    // A second new name, and the other file gets one too.
    let (d, e) = (dir.join("d.takm"), dir.join("e.takm"));
    walk(&mut app, 0, 4, "saved once");
    save_as(&ctx, &mut app, 0, &d);
    save_as(&ctx, &mut app, 1, &e);
    walk(&mut app, 4, 0, "saved twice");
    walk(&mut app, 0, last, "saved twice");
    assert_eq!([0, 1].map(|slot| shown(&app, slot)), [real(&d), real(&e)]);
    let files: BTreeSet<_> = app.history.undo.iter().flatten().map(|part| match part {
        undo::Part::View { part, .. } => match &**part {
            undo::Part::Comment { file, .. } | undo::Part::MarkerEdit { file, .. } | undo::Part::Selection { file, .. } => real(file),
            _ => panic!("another kind of part"),
        },
        _ => panic!("a part without its view"),
    }).collect();
    assert_eq!(files, BTreeSet::from([real(&d), real(&e)]), "no step keeps an old name");
}

fn steps_left(app: &TakViewerApp) -> (usize, usize) { (app.history.undo.len(), app.history.redo.len()) }

/// The frame and the picks a Comment change made come back with it, also under the new name.
#[test]
fn a_comment_brings_its_frame_and_selection_back_after_save_as() {
    let ctx = egui::Context::default();
    let dir = TempDir::new("undo_save_as_companions");
    let (a, b) = (recording(&dir, "a.takm"), recording(&dir, "b.takm"));
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    open_at(&ctx, &mut app, 0, &a);
    open_at(&ctx, &mut app, 1, &b);
    app.views[0].pb.set_frame(2, 0.0);
    app.views[0].set_range(2, 4);
    app.observe(true);
    app.add_comment(&ctx, 0, vec!["A".into()], 2, 4);
    settle(&ctx, &mut app);
    let first = newest(&app, 0);
    // A frame box dragged from 2 to 7: the frame belongs to the change of the Comment.
    app.views[0].pb.set_frame(7, 0.0);
    app.edit_comment(&ctx, 0, Comment { end: 7, ..first.clone() });
    settle(&ctx, &mut app);
    cut(&ctx, &mut app, 0, 3);
    settle(&ctx, &mut app);
    assert_eq!(app.history.kinds(), ["Comment+Selection", "Comment+Frame", "MarkerEdit"]);
    save_as(&ctx, &mut app, 0, &dir.join("c.takm"));
    undo(&ctx, &mut app, false);
    for _ in 0..2 {
        app.views[0].pb.set_frame(9, 0.0);
        undo(&ctx, &mut app, false);
        assert_eq!((app.views[0].pb.frame, newest(&app, 0).end), (2, 4), "{}", note(&app));
        undo(&ctx, &mut app, false);
        assert_eq!((app.views[0].picked, app.views[0].range), (None, Some((2, 4))), "{}", note(&app));
        assert!(app.views[0].comments.list.is_empty());
        undo(&ctx, &mut app, true);
        assert_eq!((app.views[0].picked, app.views[0].range), (Some(first.id), None), "{}", note(&app));
        undo(&ctx, &mut app, true);
        assert_eq!((app.views[0].pb.frame, newest(&app, 0).end), (7, 7), "{}", note(&app));
    }
    assert_eq!(app.views[1].pb.frame, app.views[1].pb.first, "the other file stays");
}

/// The old name is free again after Save As. A file opened under it is another file.
#[test]
fn a_file_opened_again_under_the_old_name_keeps_its_own_steps() {
    let ctx = egui::Context::default();
    let dir = TempDir::new("undo_save_as_old_name");
    let a = recording(&dir, "a.takm");
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    open_at(&ctx, &mut app, 0, &a);
    let start = content(&app, 0);
    app.add_comment(&ctx, 0, vec!["A".into()], 2, 3);
    settle(&ctx, &mut app);
    let commented = content(&app, 0);
    cut(&ctx, &mut app, 0, 3);
    settle(&ctx, &mut app);
    let c = dir.join("c.takm");
    save_as(&ctx, &mut app, 0, &c);
    let saved = content(&app, 0);
    open_at(&ctx, &mut app, 1, &a);
    assert!(!app.views[0].shares_document(&app.views[1]));
    let old = content(&app, 1);
    cut(&ctx, &mut app, 1, 5);
    settle(&ctx, &mut app);
    app.add_comment(&ctx, 1, vec!["B".into()], 6, 6);
    settle(&ctx, &mut app);
    let changed = content(&app, 1);
    assert_eq!(app.history.undo.len(), 4);
    for (redo, wanted) in [(false, [&saved, &old]), (true, [&saved, &changed])] {
        for _ in 0..2 { undo(&ctx, &mut app, redo); }
        assert!([content(&app, 0), content(&app, 1)] == wanted.map(Clone::clone), "redo {redo}: {}", note(&app));
    }
    for _ in 0..3 { undo(&ctx, &mut app, false); }
    assert!(content(&app, 0) == commented && content(&app, 1) == old, "{}", note(&app));
    undo(&ctx, &mut app, false);
    assert!(content(&app, 0) == start && content(&app, 1) == old, "{}", note(&app));
    for _ in 0..4 { undo(&ctx, &mut app, true); }
    assert!(content(&app, 0) == saved && content(&app, 1) == changed, "{}", note(&app));
}

/// The file is left in a background tab only, after it got its new name in another tab. Its newest
/// step is still the first to go.
fn newest_step_of_a_background_tab(switched: bool, saved: Option<&str>) {
    let at = format!("switched to TAKM {switched}, saved as {saved:?}");
    let ctx = egui::Context::default();
    let dir = TempDir::new("undo_save_as_background");
    let (a, b) = (recording(&dir, if switched { "a.tak" } else { "a.takm" }), recording(&dir, "b.takm"));
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    open_at(&ctx, &mut app, 0, &a);
    let first = app.layout_tabs.active_id().unwrap();
    let second = app.new_layout_tab();
    open_at(&ctx, &mut app, 0, &a);
    if switched {
        app.save_takm(&ctx, a.clone());
        wait(&ctx, &mut app, |app| app.takm_job.is_none());
        settle(&ctx, &mut app);
        assert_eq!(app.views[0].path(), Some(dir.join("a.takm").as_path()), "{at}: {:?}", app.takm_note);
    }
    cut(&ctx, &mut app, 0, 3);
    settle(&ctx, &mut app);
    app.switch_layout_tab(first);
    settle(&ctx, &mut app);
    wait_comment_ids(&ctx, &mut app, 0);
    app.add_comment(&ctx, 0, vec!["A".into()], 2, 3);
    settle(&ctx, &mut app);
    app.switch_layout_tab(second);
    settle(&ctx, &mut app);
    let edited = content(&app, 0);
    match saved {
        Some("a.takm") => {
            app.save_markers(&ctx, 0, false, false);
            settle(&ctx, &mut app);
            assert!(!app.views[0].marker_dirty(), "{at}: {:?} {:?}", app.notice, app.takm_note);
        }
        Some(name) => save_as(&ctx, &mut app, 0, &dir.join(name)),
        None => {}
    }
    let third = app.new_layout_tab();
    open_at(&ctx, &mut app, 0, &b);
    app.close_layout_tab(second);
    assert!(app.dirty_prompt.is_none(), "{at}");
    let left = app.history.undo.len();
    for round in 0..2 {
        app.switch_layout_tab(third);
        settle(&ctx, &mut app);
        undo(&ctx, &mut app, false);
        assert_eq!(app.history.undo.len(), left - 1, "{at}, round {round}");
        assert!(note(&app).starts_with("Undo · Comment 1 removed"), "{at}, round {round}: {}", note(&app));
        assert_eq!(app.layout_tabs.active_id(), Some(first), "{at}, round {round}: its tab comes to the front");
        assert!(content(&app, 0) == (edited.0.clone(), vec![]), "{at}, round {round}");
        // The tab in front now knows the new name. Redo from the other tab looks it up again.
        app.switch_layout_tab(third);
        settle(&ctx, &mut app);
        undo(&ctx, &mut app, true);
        assert!(note(&app).starts_with("Redo · Comment 1 added"), "{at}, round {round}: {}", note(&app));
        assert_eq!(app.layout_tabs.active_id(), Some(first), "{at}, round {round}");
        assert!(content(&app, 0) == edited, "{at}, round {round}");
    }
}

#[test]
fn a_step_finds_its_file_in_a_background_tab_after_save_as_elsewhere() { newest_step_of_a_background_tab(false, Some("c.takm")); }

#[test]
fn a_step_finds_its_file_in_a_background_tab_after_the_switch_to_takm_elsewhere() { newest_step_of_a_background_tab(true, None); }

#[test]
fn a_step_finds_its_file_in_a_background_tab_after_the_switch_and_save_as_elsewhere() { newest_step_of_a_background_tab(true, Some("c.takm")); }

/// Saved under its own name. On Windows that changes the name too, to the long one.
#[test]
fn a_step_finds_its_file_in_a_background_tab_after_a_save_elsewhere() { newest_step_of_a_background_tab(false, Some("a.takm")); }

/// Redo asks for the file in the background too, before any undo has shown its tab.
#[test]
fn redo_finds_its_file_in_a_background_tab_after_save_as_elsewhere() {
    let ctx = egui::Context::default();
    let dir = TempDir::new("undo_save_as_background_redo");
    let (a, b) = (recording(&dir, "a.takm"), recording(&dir, "b.takm"));
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    open_at(&ctx, &mut app, 0, &a);
    let first = app.layout_tabs.active_id().unwrap();
    let second = app.new_layout_tab();
    open_at(&ctx, &mut app, 0, &a);
    cut(&ctx, &mut app, 0, 3);
    settle(&ctx, &mut app);
    app.add_comment(&ctx, 0, vec!["A".into()], 2, 3);
    settle(&ctx, &mut app);
    let commented = content(&app, 0);
    undo(&ctx, &mut app, false);
    save_as(&ctx, &mut app, 0, &dir.join("c.takm"));
    let third = app.new_layout_tab();
    open_at(&ctx, &mut app, 0, &b);
    app.close_layout_tab(second);
    assert_eq!((app.layout_tabs.active_id(), steps_left(&app)), (Some(third), (1, 1)));
    undo(&ctx, &mut app, true);
    assert!(note(&app).starts_with("Redo · Comment 1 added"), "{}", note(&app));
    assert_eq!((app.layout_tabs.active_id(), steps_left(&app)), (Some(first), (2, 0)));
    assert!(content(&app, 0) == commented);
}

/// How often one Ctrl+Z or Ctrl+Y asks the disk which file a name means.
fn asked(ctx: &egui::Context, app: &mut TakViewerApp, redo: bool) -> usize {
    settle(ctx, app);
    layout_controller::reset_identity_fallbacks();
    app.undo_redo(ctx, redo);
    let count = layout_controller::identity_fallbacks();
    settle(ctx, app);
    count
}

/// The disk is asked on the drawing thread: once for each closed file, however many steps it has.
#[test]
fn a_key_press_asks_the_disk_once_for_each_closed_file() {
    let ctx = egui::Context::default();
    let dir = TempDir::new("undo_save_as_asks");
    let files = ["a.takm", "b.takm", "c.takm"].map(|name| recording(&dir, name));
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    for (slot, file) in files.iter().enumerate() { open_at(&ctx, &mut app, slot, file); }
    cut(&ctx, &mut app, 1, 3);
    settle(&ctx, &mut app);
    let comment = |id, text: &str| Comment { id, markers: vec![], start: 1, end: 2, comment_type: String::new(), type_meaning: None, text: text.into() };
    for id in 0..40 {
        for slot in [0, 2] { app.push_comment(slot, Change::Edited { before: comment(id, "old"), after: comment(id, "new") }, None); }
    }
    assert_eq!(app.history.undo.len(), 81);
    for slot in [0, 2] { app.close_view(slot); }
    frame_with(&ctx, &mut app, vec![]);
    assert_eq!(asked(&ctx, &mut app, false), 2);
    assert!(note(&app).starts_with("Undo · Delete"), "{}", note(&app));
    assert_eq!(asked(&ctx, &mut app, false), 2, "nothing is left but closed files");
    assert!(note(&app).starts_with("c.takm 파일이 닫혀 있어요."), "{}", note(&app));
    // The same steps on the other side.
    let closed = std::mem::take(&mut app.history.undo);
    app.history.redo.extend(closed);
    assert_eq!(asked(&ctx, &mut app, true), 2);
    assert!(note(&app).starts_with("Redo · Delete"), "{}", note(&app));
    assert_eq!(asked(&ctx, &mut app, true), 2);
    assert!(note(&app).starts_with("c.takm 파일이 닫혀 있어요."), "{}", note(&app));
}

/// Files found by their name are never looked up, also not under a new name or in a background tab.
#[test]
fn steps_of_open_files_never_ask_the_disk() {
    let ctx = egui::Context::default();
    let dir = TempDir::new("undo_save_as_asks_nothing");
    let (a, b) = (recording(&dir, "a.takm"), recording(&dir, "b.takm"));
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    open_at(&ctx, &mut app, 0, &a);
    open_at(&ctx, &mut app, 1, &b);
    app.add_comment(&ctx, 0, vec!["A".into()], 2, 3);
    settle(&ctx, &mut app);
    for (slot, frame) in [(1, 1), (0, 3), (1, 2), (0, 4)] {
        cut(&ctx, &mut app, slot, frame);
        settle(&ctx, &mut app);
    }
    save_as(&ctx, &mut app, 0, &dir.join("c.takm"));
    let first = app.layout_tabs.active_id().unwrap();
    let second = app.new_layout_tab();
    for redo in [false, true] {
        for step in 0..5 {
            app.switch_layout_tab(second);
            assert_eq!(asked(&ctx, &mut app, redo), 0, "redo {redo}, step {step}: {}", note(&app));
            assert_eq!(app.layout_tabs.active_id(), Some(first), "redo {redo}, step {step}: {}", note(&app));
        }
        assert_eq!(steps_left(&app), if redo { (5, 0) } else { (0, 5) });
    }
}

/// A tab in the background still has the old name of its file. Another file that is now under that
/// name, closed again, is not taken for it.
#[test]
fn a_closed_file_under_an_old_name_is_not_the_one_that_was_renamed() {
    let ctx = egui::Context::default();
    let dir = TempDir::new("undo_save_as_two_files");
    let a = recording(&dir, "a.takm");
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    open_at(&ctx, &mut app, 0, &a);
    app.new_layout_tab();
    open_at(&ctx, &mut app, 0, &a);
    cut(&ctx, &mut app, 0, 3);
    settle(&ctx, &mut app);
    save_as(&ctx, &mut app, 0, &dir.join("c.takm"));
    open_at(&ctx, &mut app, 1, &a);
    assert!(!app.views[0].shares_document(&app.views[1]));
    app.add_comment(&ctx, 1, vec!["B".into()], 6, 6);
    settle(&ctx, &mut app);
    app.close_view(1);
    frame_with(&ctx, &mut app, vec![]);
    assert_eq!(asked(&ctx, &mut app, false), 1);
    assert!(note(&app).starts_with("Undo · Delete"), "{}", note(&app));
    assert!(!note(&app).contains("skipped"), "{}", note(&app));
    assert_eq!(steps_left(&app), (1, 1), "the Comment waits for its own file");
    open_at(&ctx, &mut app, 1, &a);
    assert_eq!(app.views[1].comments.list.len(), 1);
    undo(&ctx, &mut app, false);
    assert!(note(&app).starts_with("Undo · Comment 1 removed"), "{}", note(&app));
    assert!(app.views[1].comments.list.is_empty());
}

/// Saved under a new name, closed, and opened again by the name a person sees. That name can be
/// spelled in another way than the saved one: a linked folder, or on Windows the long name.
fn closed_and_opened_again(dir: &Path, out: &Path) {
    let ctx = egui::Context::default();
    let (a, b) = (recording(dir, "a.takm"), recording(dir, "b.takm"));
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    open_at(&ctx, &mut app, 0, &a);
    open_at(&ctx, &mut app, 1, &b);
    cut(&ctx, &mut app, 0, 3);
    settle(&ctx, &mut app);
    app.add_comment(&ctx, 0, vec!["A".into()], 2, 3);
    settle(&ctx, &mut app);
    save_as(&ctx, &mut app, 0, out);
    app.close_view(0);
    frame_with(&ctx, &mut app, vec![]);
    assert_eq!(asked(&ctx, &mut app, false), 1);
    assert!(note(&app).starts_with("c.takm 파일이 닫혀 있어요."), "{}", note(&app));
    if !app.open_views().contains(&0) { dock::add_view(&mut app.dock, 0, dock::NOMINAL_AREA); }
    open_at(&ctx, &mut app, 0, out);
    for round in 0..2 {
        // The steps take the spelling shown now, so the second key press asks nothing.
        assert!(asked(&ctx, &mut app, false) <= usize::from(round == 0));
        assert!(note(&app).starts_with("Undo · Comment 1 removed"), "{}", note(&app));
        assert!(app.views[0].comments.list.is_empty());
        assert_eq!(asked(&ctx, &mut app, true), 0);
        assert!(note(&app).starts_with("Redo · Comment 1 added"), "{}", note(&app));
        assert_eq!(app.views[0].comments.list.len(), 1);
    }
}

/// A Comment follows the file when only a hidden tab has reopened it through another path.
#[test]
fn undo_finds_a_reopened_file_under_another_spelling_in_a_hidden_tab() {
    let ctx = egui::Context::default();
    let dir = TempDir::new("undo_hidden_spelling");
    let a = recording(&dir, "a.takm");
    let b = recording(&dir, "b.takm");
    let sub = dir.join("sub");
    std::fs::create_dir(&sub).unwrap();
    let alias = sub.join("..").join("a.takm");
    assert_ne!(a, alias);
    assert_eq!(real(&a), real(&alias));
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    open_at(&ctx, &mut app, 0, &a);
    open_at(&ctx, &mut app, 1, &b);
    app.add_comment(&ctx, 0, vec!["A".into()], 2, 3);
    settle(&ctx, &mut app);
    let comment = newest(&app, 0);
    app.close_view(0);
    frame_with(&ctx, &mut app, vec![]);
    let owner = app.new_layout_tab();
    open_at(&ctx, &mut app, 0, &alias);
    assert_eq!(newest(&app, 0), comment);
    let front = app.new_layout_tab();
    open_at(&ctx, &mut app, 0, &b);
    assert_eq!(app.layout_tabs.active_id(), Some(front));
    assert_eq!(steps_left(&app), (1, 0));
    undo(&ctx, &mut app, false);
    assert_eq!(app.layout_tabs.active_id(), Some(owner), "{}", note(&app));
    assert_eq!(app.views[0].path(), Some(alias.as_path()));
    assert!(app.views[0].comments.list.is_empty());
    assert_eq!(steps_left(&app), (0, 1));
    undo(&ctx, &mut app, true);
    assert_eq!(app.layout_tabs.active_id(), Some(owner));
    assert_eq!(newest(&app, 0), comment);
    assert_eq!(steps_left(&app), (1, 0));
}

#[test]
fn a_file_closed_and_opened_again_after_save_as_is_still_found() {
    let dir = TempDir::new("undo_save_as_again");
    closed_and_opened_again(&dir, &dir.join("c.takm"));
}

#[cfg(unix)]
#[test]
fn a_file_opened_again_through_a_linked_folder_is_still_found() {
    let dir = TempDir::new("undo_save_as_link");
    std::fs::create_dir(dir.join("real")).unwrap();
    std::os::unix::fs::symlink(dir.join("real"), dir.join("link")).unwrap();
    closed_and_opened_again(&dir, &dir.join("link").join("c.takm"));
}

/// The TAKM a TAK was switched to gets a new name: Ctrl+Z shows the TAK, Ctrl+Y the new name.
#[test]
fn a_conversion_is_undone_and_redone_after_save_as() {
    let ctx = egui::Context::default();
    let dir = TempDir::new("undo_save_as_conversion");
    let (tak, b) = (recording(&dir, "a.tak"), recording(&dir, "b.takm"));
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    open_at(&ctx, &mut app, 0, &tak);
    open_at(&ctx, &mut app, 1, &b);
    app.save_takm(&ctx, tak.clone());
    wait(&ctx, &mut app, |app| app.takm_job.is_none());
    settle(&ctx, &mut app);
    assert_eq!(app.views[0].path(), Some(dir.join("a.takm").as_path()), "{:?} {:?}", app.notice, app.takm_note);
    assert_eq!(app.history.kinds(), ["TakmSwitch"]);
    let plain = content(&app, 0);
    cut(&ctx, &mut app, 0, 3);
    settle(&ctx, &mut app);
    let edited = content(&app, 0);
    let c = dir.join("c.takm");
    save_as(&ctx, &mut app, 0, &c);
    // The edit is taken back and saved too: nothing unsaved is left to ask about.
    undo(&ctx, &mut app, false);
    assert!(content(&app, 0) == plain, "{}", note(&app));
    app.save_markers(&ctx, 0, false, false);
    settle(&ctx, &mut app);
    assert!(!app.views[0].marker_dirty(), "{:?} {:?}", app.notice, app.takm_note);
    for _ in 0..2 {
        undo(&ctx, &mut app, false);
        assert_eq!(app.views[0].path(), Some(tak.as_path()), "{} {:?}", note(&app), app.notice);
        undo(&ctx, &mut app, true);
        assert_eq!(shown(&app, 0), real(&c), "{} {:?}", note(&app), app.notice);
        assert!(content(&app, 0) == plain);
        undo(&ctx, &mut app, true);
        assert!(content(&app, 0) == edited, "{}", note(&app));
        undo(&ctx, &mut app, false);
        assert!(content(&app, 0) == plain, "{}", note(&app));
    }
    assert_eq!(app.views[1].path(), Some(b.as_path()));
}

/// A progress pick was written into the old file. That file is still there and gets it back;
/// the new one keeps the progress it was saved with.
#[test]
fn a_progress_pick_goes_back_in_the_file_it_was_made_in() {
    let ctx = egui::Context::default();
    let dir = TempDir::new("undo_save_as_progress");
    let a = recording(&dir, "a.takm");
    let progress = |path: &Path| tak_core::tak::read_take(path).unwrap().meta("Progress").map(str::to_owned);
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    open_at(&ctx, &mut app, 0, &a);
    let before = progress(&a);
    let state = before.as_deref().map(|text| text.parse().unwrap());
    app.pick_progress(&ctx, Pick { target: Target::Local(a.clone()), before: State(state), after: State(Some(3)), stamp: None });
    wait_for_progress(&ctx, &mut app, &a);
    settle(&ctx, &mut app);
    cut(&ctx, &mut app, 0, 3);
    let c = dir.join("c.takm");
    save_as(&ctx, &mut app, 0, &c);
    undo(&ctx, &mut app, false);
    for (redo, wanted) in [(false, before.as_deref()), (true, Some("3")), (false, before.as_deref())] {
        app.undo_redo(&ctx, redo);
        wait_for_progress(&ctx, &mut app, &a);
        assert_eq!((progress(&a).as_deref(), progress(&c).as_deref()), (wanted, Some("3")), "{}", note(&app));
        assert_eq!(app.views[0].take_progress(), Some(State(Some(3))), "what is shown is the new file");
    }
}
