//! Reconstruct screen: OPEN EDITORS row, Shift+R, confirm window, undo, save and pictures.
use crate::app::*;
use crate::app::edit::ReconstructPoints;
use super::support::*;
use super::take_progress::wait_for_progress;
use crate::storage::take_progress::{Pick, Stamp, State, Target};
use base64::Engine as _;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tak_core::edit::{EditDocument, LabelKey, ReconstructInput, ReconstructRefusal, ReconstructTrack};
use tak_core::tak::MarkerKind;
use tak_core::view_data::{ColorSource, ViewData};
use crate::ui::labeling::LabelingAction;
use crate::ui::theme;

/// A synthetic source: two tracks from the open document, keyed by its file name.
fn synthetic_load(document: &EditDocument, _: &AtomicBool) -> Result<ReconstructInput, ReconstructRefusal> {
    let second = document.source_path().file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with('b'));
    let (first, next) = if second { ([71; 16], [73; 16]) } else { ([70; 16], [72; 16]) };
    Ok(ReconstructInput {
        first_frame: 0,
        last_frame: 299,
        frame_rate: Some(100.0),
        tracks: vec![
            ReconstructTrack { number: Some("7".into()), uid: Some(first),
                frames: vec![0, 1, 2],
                positions: vec![[1.0, 2.0, 3.0], [1.5, 2.5, 3.5], [2.0, 3.0, 4.0]] },
            ReconstructTrack { number: None, uid: Some(next),
                frames: vec![0, 1],
                positions: vec![[4.0, 5.0, 6.0], [4.5, 5.5, 6.5]] },
        ],
    })
}

/// A wider synthetic source for the after-command picture.
fn picture_load(_: &EditDocument, _: &AtomicBool) -> Result<ReconstructInput, ReconstructRefusal> {
    let tracks = (0..42u8).map(|i| {
        let a = f32::from(i) / 42.0 * std::f32::consts::TAU;
        let positions = (0..5).map(|f| {
            let step = f as f32 * 0.01;
            [a.cos() * (0.45 + step), 0.5 + f32::from(i % 7) * 0.16 + step, a.sin() * (0.45 + step)]
        }).collect();
        ReconstructTrack { number: None, uid: Some([i + 20; 16]), frames: vec![0, 1, 2, 3, 4], positions }
    }).collect();
    Ok(ReconstructInput { first_frame: 0, last_frame: 19, frame_rate: Some(100.0), tracks })
}

fn always_available(_: &ViewData) -> bool { true }

const SYNTHETIC: ReconstructPoints = ReconstructPoints { available: always_available, load: synthetic_load };
const PICTURE: ReconstructPoints = ReconstructPoints { available: always_available, load: picture_load };

fn view_loaded(app: &TakViewerApp, slot: usize, path: &Path) -> bool {
    let view = &app.views[slot];
    view.path() == Some(path) && view.data.is_some() && !view.busy() && view.analog_rx.is_none()
        && !view.data.as_ref().unwrap().is_preview()
        && !view.data.as_ref().unwrap().analog_pending && view.edit_document.is_some()
        && !app.marker_job_running(slot) && view.edit_refresh.is_none()
}

fn wait_loaded(ctx: &egui::Context, app: &mut TakViewerApp, slot: usize, path: &Path) {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        frame_with(ctx, app, vec![]);
        if view_loaded(app, slot, path) { return; }
        assert!(Instant::now() < deadline, "load timed out: {:?} {:?}", app.error, app.takm_note);
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn open_loaded(ctx: &egui::Context, app: &mut TakViewerApp, slot: usize, path: &Path) {
    app.open_in(ctx, slot, path.to_path_buf());
    wait_loaded(ctx, app, slot, path);
}

fn wait_marker_idle(ctx: &egui::Context, app: &mut TakViewerApp, slot: usize) {
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut calm = 0;
    loop {
        frame_with(ctx, app, vec![]);
        if !app.marker_job_running(slot) && app.views[slot].edit_refresh.is_none() {
            calm += 1;
            if calm >= 2 { return; }
        } else { calm = 0; }
        assert!(Instant::now() < deadline, "marker job timed out: {:?}", app.takm_note);
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn marker_names(app: &TakViewerApp, slot: usize) -> Vec<String> {
    app.views[slot].data.as_ref().unwrap().markers.iter().map(|m| m.name.clone()).collect()
}

fn click_word(ctx: &egui::Context, app: &mut TakViewerApp, out: &egui::FullOutput, word: &str) {
    let at = text_rects(out, word).into_iter().max_by(|a, b| a.center().y.total_cmp(&b.center().y))
        .unwrap_or_else(|| panic!("missing {word}")).center();
    click_at(ctx, app, at);
}

fn wait_saved(ctx: &egui::Context, app: &mut TakViewerApp, slot: usize) {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        frame_with(ctx, app, vec![]);
        if !app.marker_saving(slot) && !app.views[slot].marker_dirty() { return; }
        assert!(Instant::now() < deadline, "save timed out: {:?}", app.takm_note);
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The view shows this very file. A save reports the resolved path, which on Windows may name another drive.
fn shows_file(app: &TakViewerApp, slot: usize, path: &Path) -> bool {
    app.views[slot].path().and_then(|p| p.canonicalize().ok()) == path.canonicalize().ok()
}

fn right_click_row(ctx: &egui::Context, app: &mut TakViewerApp, name: &str) -> egui::FullOutput {
    let at = editor_at(ctx, app, name);
    right_click_at(ctx, app, at)
}

fn add_workspace(ctx: &egui::Context, app: &mut TakViewerApp, dir: &Path) {
    assert!(app.open_workspace(dir.to_path_buf()));
    let deadline = Instant::now() + Duration::from_secs(30);
    while app.workspace.is_loading() {
        frame_with(ctx, app, vec![]);
        assert!(Instant::now() < deadline, "workspace listing timed out");
        std::thread::sleep(Duration::from_millis(2));
    }
    frame_with(ctx, app, vec![]);
}

fn confirm_is_open(out: &egui::FullOutput, name: &str) -> bool {
    !text_rects(out, "Reconstruct").is_empty()
        && !text_rects(out, &format!("Reconstruct {name}?")).is_empty()
        && !text_rects(out, "Replaces all points and removes all names. Ctrl+Z brings them back.").is_empty()
        && !text_rects(out, "Cancel").is_empty()
}

#[test]
fn reconstruct_menu_row_follows_source_and_keeps_order() {
    let ctx = egui::Context::default();
    let dir = comment_dir("reconstruct_menu");
    let path = dir.join("a.takm");
    make_takm(&path);
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    add_workspace(&ctx, &mut app, &dir);
    open_loaded(&ctx, &mut app, 0, &path);
    // Without a source the row is absent and the other rows keep their order.
    let menu = right_click_row(&ctx, &mut app, "a.takm");
    assert!(text_rects(&menu, "Reconstruct").is_empty());
    assert!(text_rects(&menu, "Shift+R").is_empty());
    let y = |menu: &egui::FullOutput, word: &str| text_rects(menu, word).first().unwrap_or_else(|| panic!("missing {word}")).center().y;
    assert!(y(&menu, "Export to C3D…") < y(&menu, "Show in WORKSPACE"));
    assert!(y(&menu, "Show in WORKSPACE") < y(&menu, "Show in File Explorer"));
    assert!(y(&menu, "Show in File Explorer") < y(&menu, "Copy Path"));
    // Without a source Shift+R does nothing either.
    let before = marker_names(&app, 0);
    run_frame(&ctx, &mut app, &[(Modifiers::SHIFT, Key::R)]);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(!confirm_is_open(&out, "a.takm"));
    assert_eq!(marker_names(&app, 0), before);
    assert!(!app.marker_job_running(0));
    // With a source: one new row after Export to C3D…, key at the right, no other row moves.
    app.set_reconstruct_points(SYNTHETIC);
    let menu = right_click_row(&ctx, &mut app, "a.takm");
    let row = text_rects(&menu, "Reconstruct");
    let key = text_rects(&menu, "Shift+R");
    assert_eq!((row.len(), key.len()), (1, 1));
    let row = row[0];
    let key = key[0];
    assert!(y(&menu, "Export to C3D…") < row.center().y && row.center().y < y(&menu, "Show in WORKSPACE"));
    assert!((key.center().y - row.center().y).abs() < 2.0 && key.left() > row.left());
    assert!(y(&menu, "Show in WORKSPACE") < y(&menu, "Show in File Explorer"));
}

#[test]
fn reconstruct_key_opens_confirm_and_cancel_or_escape_changes_nothing() {
    let ctx = egui::Context::default();
    let dir = comment_dir("reconstruct_confirm");
    let path = dir.join("a.takm");
    make_takm(&path);
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    open_loaded(&ctx, &mut app, 0, &path);
    app.set_reconstruct_points(SYNTHETIC);
    let rows = crate::app::input::hotkeys::shortcuts(&app.comment_types.types, &app.settings.comment_hotkeys, "Reconstruct");
    assert!(rows.as_array().unwrap().iter().any(|r| r["command"] == "Reconstruct" && r["value"] == "Shift+R"), "{rows}");
    let before = marker_names(&app, 0);
    let undo_before = app.history.undo.len();
    // Shift+R asks first.
    run_frame(&ctx, &mut app, &[(Modifiers::SHIFT, Key::R)]);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(confirm_is_open(&out, "a.takm"), "note={:?}", app.takm_note);
    assert_eq!(marker_names(&app, 0), before);
    assert_eq!(app.history.undo.len(), undo_before);
    // Cancel changes nothing and leaves no undo step.
    click_word(&ctx, &mut app, &out, "Cancel");
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(!confirm_is_open(&out, "a.takm"));
    assert_eq!(marker_names(&app, 0), before);
    assert_eq!(app.history.undo.len(), undo_before);
    assert!(!app.marker_job_running(0));
    // Esc is Cancel.
    run_frame(&ctx, &mut app, &[(Modifiers::SHIFT, Key::R)]);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(confirm_is_open(&out, "a.takm"));
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(!confirm_is_open(&out, "a.takm"));
    assert_eq!(marker_names(&app, 0), before);
    assert_eq!(app.history.undo.len(), undo_before);
    assert!(!app.marker_job_running(0));
}

#[test]
fn reconstruct_key_does_nothing_in_text_field_or_while_unsaved_changes_asks() {
    let ctx = egui::Context::default();
    let dir = comment_dir("reconstruct_blocked");
    let path = dir.join("a.takm");
    make_takm(&path);
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    open_loaded(&ctx, &mut app, 0, &path);
    app.set_reconstruct_points(SYNTHETIC);
    let before = marker_names(&app, 0);
    // A focused text field owns the keys.
    let field = ctx.read_response(crate::ui::playback::frame_box_id(0).with("hot")).unwrap().rect;
    click_at(&ctx, &mut app, field.center());
    assert!(app.typing(&ctx));
    run_frame(&ctx, &mut app, &[(Modifiers::SHIFT, Key::R)]);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(!confirm_is_open(&out, "a.takm"));
    assert_eq!(marker_names(&app, 0), before);
    assert!(!app.marker_job_running(0));
    // Unsaved changes ask first: Shift+R waits.
    let center = app.views[0].scene_rect.center();
    click_at(&ctx, &mut app, center);
    app.views[0].select(0, false);
    app.delete_selected(&ctx, 0);
    wait_marker_idle(&ctx, &mut app, 0);
    assert!(app.views[0].marker_dirty(), "note={:?}", app.takm_note);
    run_frame(&ctx, &mut app, &[(ctrl(), Key::W)]);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(app.dirty_prompt.is_some(), "note={:?}", app.takm_note);
    assert!(!text_rects(&out, "Cancel").is_empty());
    run_frame(&ctx, &mut app, &[(Modifiers::SHIFT, Key::R)]);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(!confirm_is_open(&out, "a.takm"));
    assert!(app.dirty_prompt.is_some());
}

#[test]
fn reconstruct_confirm_one_undo_step_undo_redo_save_reopen_and_keeps_progress_comments() {
    let ctx = egui::Context::default();
    let dir = comment_dir("reconstruct_flow");
    let path = dir.join("a.takm");
    make_takm(&path);
    typed_on_disk(&dir, &[(1, 1, "Range OK")]);
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.pick_progress(&ctx, Pick { target: Target::Local(path.clone()), before: State(None), after: State(Some(2)), stamp: Some(Stamp::at(&path).unwrap()) });
    wait_for_progress(&ctx, &mut app, &path);
    open_loaded(&ctx, &mut app, 0, &path);
    app.set_reconstruct_points(SYNTHETIC);
    assert_eq!(app.views[0].take_progress(), Some(State(Some(2))));
    assert_eq!(app.views[0].comments.list.get(1).map(|c| c.comment_type.as_str()), Some("Range OK"));
    let before = marker_names(&app, 0);
    let undo_before = app.history.undo.len();
    run_frame(&ctx, &mut app, &[(Modifiers::SHIFT, Key::R)]);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(confirm_is_open(&out, "a.takm"));
    click_word(&ctx, &mut app, &out, "Reconstruct");
    wait_marker_idle(&ctx, &mut app, 0);
    let after = marker_names(&app, 0);
    assert_eq!(after, ["Unlabeled 7", "Unlabeled 1"], "note={:?}", app.takm_note);
    assert_eq!(app.history.undo.len(), undo_before + 1, "one undo step");
    assert!(app.views[0].marker_dirty());
    assert_eq!(app.takm_note.as_ref().map(|n| n.0.as_str()), Some("Reconstructed · Ctrl+Z"));
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(!text_rects(&out, "Reconstructed · Ctrl+Z").is_empty());
    assert_eq!(app.views[0].take_progress(), Some(State(Some(2))));
    assert_eq!(app.views[0].comments.list.get(1).map(|c| c.comment_type.as_str()), Some("Range OK"));
    // Undo restores names, redo repeats the reconstruction.
    run_frame(&ctx, &mut app, &[(ctrl(), Key::Z)]);
    wait_marker_idle(&ctx, &mut app, 0);
    assert_eq!(marker_names(&app, 0), before);
    run_frame(&ctx, &mut app, &[(ctrl(), Key::Y)]);
    wait_marker_idle(&ctx, &mut app, 0);
    assert_eq!(marker_names(&app, 0), after);
    // Save and reopen keep the points, Progress and Comments.
    app.save_markers(&ctx, 0, false, false);
    wait_saved(&ctx, &mut app, 0);
    assert_eq!(tak_core::tak::read_take(&path).unwrap().meta("Progress"), Some("2"));
    app.close_view(0);
    open_loaded(&ctx, &mut app, 0, &path);
    assert_eq!(marker_names(&app, 0), after);
    assert_eq!(app.views[0].take_progress(), Some(State(Some(2))));
    assert_eq!(app.views[0].comments.list.get(1).map(|c| c.comment_type.as_str()), Some("Range OK"));
    let events = tak_core::takm::read_comments(&path).unwrap().events;
    assert_eq!(events.len(), 1);
}

#[test]
fn reconstruct_two_views_changes_only_the_addressed_one() {
    let ctx = egui::Context::default();
    let dir = comment_dir("reconstruct_two_views");
    let a = dir.join("a.takm");
    let b = dir.join("b.takm");
    make_takm(&a);
    make_takm(&b);
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    open_loaded(&ctx, &mut app, 0, &a);
    app.open_side(&ctx, b.clone());
    wait_loaded(&ctx, &mut app, 1, &b);
    app.set_reconstruct_points(SYNTHETIC);
    let a_before = marker_names(&app, 0);
    // Shift+R acts on the active view (view 1, b.takm).
    run_frame(&ctx, &mut app, &[(Modifiers::SHIFT, Key::R)]);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(confirm_is_open(&out, "b.takm"));
    click_word(&ctx, &mut app, &out, "Reconstruct");
    wait_marker_idle(&ctx, &mut app, 1);
    assert_eq!(marker_names(&app, 0), a_before, "view 0 stays");
    assert_eq!(marker_names(&app, 1), ["Unlabeled 7", "Unlabeled 1"]);
    assert_eq!(app.views[1].data.as_ref().unwrap().markers.iter().map(|m| m.uid).collect::<Vec<_>>(), [[71; 16], [73; 16]]);
    // The OPEN EDITORS menu row acts on the right-clicked view (view 0, a.takm), while view 1 is active.
    let menu = right_click_row(&ctx, &mut app, "a.takm");
    assert!(!text_rects(&menu, "Reconstruct").is_empty());
    click_word(&ctx, &mut app, &menu, "Reconstruct");
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(confirm_is_open(&out, "a.takm"));
    click_word(&ctx, &mut app, &out, "Reconstruct");
    wait_marker_idle(&ctx, &mut app, 0);
    assert_eq!(marker_names(&app, 0), ["Unlabeled 7", "Unlabeled 1"]);
    assert_eq!(app.views[0].data.as_ref().unwrap().markers.iter().map(|m| m.uid).collect::<Vec<_>>(), [[70; 16], [72; 16]]);
    assert_eq!(marker_names(&app, 1), ["Unlabeled 7", "Unlabeled 1"], "view 1 keeps its earlier reconstruction");
}

/// A synthetic take whose marker sets declare names through LabelGroup tables, like real files.
fn declared_sets_takm(dir: &Path) -> PathBuf {
    let tak = dir.join("sets.tak");
    std::fs::write(&tak, tak_core::sample_tak::sample_duplicate_labels()).unwrap();
    tak_core::takm::convert(&tak, None).unwrap().out
}

fn pane_list(app: &mut TakViewerApp, slot: usize) -> Vec<(String, Vec<(String, f32)>)> {
    app.refresh_marker_ui(slot);
    app.marker_ui[slot].labeling.groups.iter()
        .map(|group| (group.title.clone(), group.labels.iter().map(|row| (row.name.clone(), row.fill_pct)).collect()))
        .collect()
}

fn names_only(list: &[(String, Vec<(String, f32)>)]) -> Vec<(String, Vec<String>)> {
    list.iter().map(|(title, rows)| (title.clone(), rows.iter().map(|(name, _)| name.clone()).collect())).collect()
}

type GroupState = Vec<(tak_core::tak::Uid, String, Vec<(String, u32)>, Vec<(u32, [u32; 3])>)>;

fn group_state(groups: &[tak_core::tak::LabelGroup]) -> GroupState {
    groups.iter().map(|g| (g.uid, g.name.clone(), g.labels.clone(),
        g.member_rgb.iter().map(|&(slot, rgb)| (slot, rgb.map(f32::to_bits))).collect())).collect()
}

static AVAILABLE_CALLS: AtomicUsize = AtomicUsize::new(0);
static LOAD_CALLS: AtomicUsize = AtomicUsize::new(0);
static LOAD_THREAD: Mutex<Option<std::thread::ThreadId>> = Mutex::new(None);

fn counted_available(_: &ViewData) -> bool {
    AVAILABLE_CALLS.fetch_add(1, Ordering::SeqCst);
    true
}

fn counted_load(document: &EditDocument, _: &AtomicBool) -> Result<ReconstructInput, ReconstructRefusal> {
    LOAD_CALLS.fetch_add(1, Ordering::SeqCst);
    *LOAD_THREAD.lock().unwrap() = Some(std::thread::current().id());
    synthetic_load(document, &AtomicBool::new(false))
}

const COUNTED: ReconstructPoints = ReconstructPoints { available: counted_available, load: counted_load };

fn failing_load(_: &EditDocument, _: &AtomicBool) -> Result<ReconstructInput, ReconstructRefusal> {
    Err(ReconstructRefusal::RawRead("test".into()))
}

const FAILING: ReconstructPoints = ReconstructPoints { available: always_available, load: failing_load };

#[test]
fn reconstruct_keeps_declared_label_group_names_through_undo_redo_save_reopen() {
    let ctx = egui::Context::default();
    let dir = comment_dir("reconstruct_label_groups");
    let path = declared_sets_takm(&dir);
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    open_loaded(&ctx, &mut app, 0, &path);
    app.set_reconstruct_points(SYNTHETIC);
    frame_with(&ctx, &mut app, vec![]);
    let groups_before = app.views[0].data.as_ref().unwrap().take.label_groups.clone();
    assert_eq!(groups_before.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["Set", "Set"]);
    assert_eq!(groups_before[0].labels, vec![("Empty".to_string(), 0), ("Heel".to_string(), 1)]);
    assert_eq!(groups_before[1].labels, vec![("Empty".to_string(), 0), ("Spare".to_string(), 1), ("Heel".to_string(), 2)]);
    let heel_color = app.views[0].data.as_ref().unwrap().markers.iter()
        .find(|m| m.name == "Heel" && m.parent == Some(groups_before[0].uid))
        .map(|m| theme::color(m.color)).expect("first set Heel track");
    let list_before = pane_list(&mut app, 0);
    assert_eq!(list_before.iter().map(|(title, _)| title.as_str()).collect::<Vec<_>>(), ["Set", "Set"]);
    assert!(list_before.iter().flat_map(|(_, rows)| rows).any(|(_, pct)| *pct > 0.0), "recorded Heel tracks before: {list_before:?}");
    let undo_before = app.history.undo.len();
    run_frame(&ctx, &mut app, &[(Modifiers::SHIFT, Key::R)]);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(confirm_is_open(&out, "sets.takm"));
    click_word(&ctx, &mut app, &out, "Reconstruct");
    wait_marker_idle(&ctx, &mut app, 0);
    assert_eq!(app.history.undo.len(), undo_before + 1);
    let groups_after = app.views[0].data.as_ref().unwrap().take.label_groups.clone();
    assert_eq!(group_state(&groups_after), group_state(&groups_before), "set rows, names, order and member colors stay");
    let list_after = pane_list(&mut app, 0);
    assert_eq!(names_only(&list_after), names_only(&list_before), "same set rows, names and order");
    assert!(list_after.iter().flat_map(|(_, rows)| rows).all(|(_, pct)| *pct == 0.0), "each 0%: {list_after:?}");
    run_frame(&ctx, &mut app, &[(ctrl(), Key::Z)]);
    wait_marker_idle(&ctx, &mut app, 0);
    let list_undo = pane_list(&mut app, 0);
    assert_eq!(names_only(&list_undo), names_only(&list_after), "undo list");
    run_frame(&ctx, &mut app, &[(ctrl(), Key::Y)]);
    wait_marker_idle(&ctx, &mut app, 0);
    let list_redo = pane_list(&mut app, 0);
    assert_eq!(list_redo, list_after, "redo list");
    app.save_markers(&ctx, 0, false, false);
    wait_saved(&ctx, &mut app, 0);
    app.close_view(0);
    open_loaded(&ctx, &mut app, 0, &path);
    frame_with(&ctx, &mut app, vec![]);
    let list_reopen = pane_list(&mut app, 0);
    assert_eq!(list_reopen, list_after, "reopen list");
    assert_eq!(group_state(&app.views[0].data.as_ref().unwrap().take.label_groups), group_state(&groups_before));
    let free = app.views[0].data.as_ref().unwrap().markers.iter()
        .position(|m| m.kind == MarkerKind::Unlabeled && m.n_samples > 0).expect("free track");
    app.views[0].select(free, false);
    app.views[0].pb.set_frame(0, 0.0);
    let expected_color = theme::color(ColorSource::File(groups_before[1].member_rgb[1].1));
    app.labeling_action(&ctx, 0, LabelingAction::LabelMarker(LabelKey { parent: groups_before[1].uid, slot: 1 }));
    wait_marker_idle(&ctx, &mut app, 0);
    frame_with(&ctx, &mut app, vec![]);
    let marker = app.views[0].data.as_ref().unwrap().markers.iter()
        .find(|m| m.name == "Spare" && m.parent == Some(groups_before[1].uid)).expect("labelled free track");
    assert_eq!(marker.kind, MarkerKind::OtherParent);
    assert_eq!(theme::color(marker.color), expected_color, "same color as the set");
    assert_eq!(expected_color, heel_color, "slot 1 keeps the color seen before");
    assert!(app.marker_ui[0].labeling.groups.iter().flat_map(|g| &g.labels).any(|row| row.name == "Spare" && row.track_uid.is_some()), "pane links the labelled track");
}

#[test]
fn reconstruct_question_stays_on_one_line_and_unsaved_changes_is_unchanged() {
    let ctx = egui::Context::default();
    let dir = comment_dir("reconstruct_question_width");
    let path = dir.join("a.takm");
    make_takm(&path);
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    open_loaded(&ctx, &mut app, 0, &path);
    app.set_reconstruct_points(SYNTHETIC);
    run_frame(&ctx, &mut app, &[(Modifiers::SHIFT, Key::R)]);
    let out = frame_with(&ctx, &mut app, vec![]);
    const LINE: &str = "Replaces all points and removes all names. Ctrl+Z brings them back.";
    let lines = text_rects(&out, LINE);
    let window = ctx.memory(|m| m.area_rect(egui::Id::new("Reconstruct")).expect("question window"));
    let title = text_rects(&out, "Reconstruct a.takm?")[0];
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    frame_with(&ctx, &mut app, vec![]);
    let center = app.views[0].scene_rect.center();
    click_at(&ctx, &mut app, center);
    app.views[0].select(0, false);
    app.delete_selected(&ctx, 0);
    wait_marker_idle(&ctx, &mut app, 0);
    run_frame(&ctx, &mut app, &[(ctrl(), Key::W)]);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(app.dirty_prompt.is_some(), "note={:?}", app.takm_note);
    let unsaved = ctx.memory(|m| m.area_rect(egui::Id::new("Unsaved changes")).expect("unsaved window"));
    let first = text_rects(&out, "Save changes to a.takm?");
    let second = text_rects(&out, "Discard drops edits. Any save in progress may finish.");
    assert_eq!(lines.len(), 1, "question line must not wrap");
    assert!(lines[0].left() >= window.left() && lines[0].right() <= window.right(), "window grows with text: {window:?} vs {:?}", lines[0]);
    assert!(window.width() >= lines[0].width() + 8.0, "window fits the line: {window:?} vs {:?}", lines[0]);
    assert!(lines[0].height() <= title.height() * 1.5, "single line height: {:?} vs {:?}", lines[0], title);
    assert_eq!(first.len(), 1, "Unsaved changes first line");
    assert_eq!(second.len(), 1, "Unsaved changes second line");
    assert!(first[0].height() <= title.height() * 1.5 && second[0].height() <= title.height() * 1.5, "Unsaved changes stays on its lines");
    assert!((unsaved.width() - (second[0].width() + 12.0)).abs() < 2.0, "Unsaved changes fits its own text: {unsaved:?} {:?}", second[0]);
    assert!(unsaved.width() < window.width(), "the question grows past Unsaved changes");
}

#[test]
fn reconstruct_source_is_loaded_only_on_the_button_and_not_on_the_drawing_thread() {
    AVAILABLE_CALLS.store(0, Ordering::SeqCst);
    LOAD_CALLS.store(0, Ordering::SeqCst);
    *LOAD_THREAD.lock().unwrap() = None;
    let ui_thread = std::thread::current().id();
    let ctx = egui::Context::default();
    let dir = comment_dir("reconstruct_source");
    let path = dir.join("a.takm");
    make_takm(&path);
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    open_loaded(&ctx, &mut app, 0, &path);
    // The default source is not available.
    assert!(!app.reconstruct_available(0), "default source is not available");
    let menu = right_click_row(&ctx, &mut app, "a.takm");
    assert!(text_rects(&menu, "Reconstruct").is_empty());
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    frame_with(&ctx, &mut app, vec![]);
    app.set_reconstruct_points(COUNTED);
    let menu = right_click_row(&ctx, &mut app, "a.takm");
    assert!(!text_rects(&menu, "Reconstruct").is_empty());
    assert_eq!(LOAD_CALLS.load(Ordering::SeqCst), 0, "menu row must not load points");
    assert!(AVAILABLE_CALLS.load(Ordering::SeqCst) > 0, "menu row asks availability");
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    frame_with(&ctx, &mut app, vec![]);
    run_frame(&ctx, &mut app, &[(Modifiers::SHIFT, Key::R)]);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(confirm_is_open(&out, "a.takm"));
    assert_eq!(LOAD_CALLS.load(Ordering::SeqCst), 0, "question must not load points");
    click_word(&ctx, &mut app, &out, "Reconstruct");
    wait_marker_idle(&ctx, &mut app, 0);
    assert_eq!(LOAD_CALLS.load(Ordering::SeqCst), 1, "one load on the button");
    assert_ne!(LOAD_THREAD.lock().unwrap().unwrap(), ui_thread, "load runs on the worker");
    assert_eq!(marker_names(&app, 0), ["Unlabeled 7", "Unlabeled 1"]);
    // A load error goes to the status line; the document and undo stay as they were.
    let names = marker_names(&app, 0);
    let undo = app.history.undo.len();
    app.set_reconstruct_points(FAILING);
    run_frame(&ctx, &mut app, &[(Modifiers::SHIFT, Key::R)]);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(confirm_is_open(&out, "a.takm"));
    click_word(&ctx, &mut app, &out, "Reconstruct");
    wait_marker_idle(&ctx, &mut app, 0);
    let expected = ReconstructRefusal::RawRead("test".into()).to_string();
    assert_eq!(app.takm_note.as_ref().map(|n| n.0.as_str()), Some(expected.as_str()));
    assert_eq!(marker_names(&app, 0), names);
    assert_eq!(app.history.undo.len(), undo);
}

#[test]
fn reconstruct_question_stops_hotkey_key_recording() {
    let ctx = egui::Context::default();
    let dir = comment_dir("reconstruct_hotkey_guard");
    let path = dir.join("a.takm");
    make_takm(&path);
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    open_loaded(&ctx, &mut app, 0, &path);
    app.set_reconstruct_points(SYNTHETIC);
    app.hotkey_window.open();
    for _ in 0..2 { frame_with(&ctx, &mut app, vec![]); }
    let out = frame_with(&ctx, &mut app, vec![]);
    let row = text_rects(&out, "Add Comment: File bad").into_iter().max_by(|a, b| a.center().y.total_cmp(&b.center().y)).expect("hotkey row");
    click_at(&ctx, &mut app, row.center());
    click_at(&ctx, &mut app, row.center());
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(!text_rects(&out, "Press desired key combination and then press ENTER.").is_empty(), "capture open");
    let menu = right_click_row(&ctx, &mut app, "a.takm");
    click_word(&ctx, &mut app, &menu, "Reconstruct");
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(confirm_is_open(&out, "a.takm"), "note={:?}", app.takm_note);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::F12)]);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(confirm_is_open(&out, "a.takm"));
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(!confirm_is_open(&out, "a.takm"));
    let capture = ctx.memory(|m| m.area_rect(egui::Id::new("hotkey_capture"))).expect("capture overlay");
    let taken = text_rects(&out, "F12").into_iter().filter(|r| capture.contains(r.center())).count();
    assert_eq!(taken, 0, "question stops shortcut key recording");
}

/// A compact file's Reconstruct source is the first points kept in its saved file.
#[test]
fn reconstruct_compact_file_loads_saved_first_points() {
    let ctx = egui::Context::default();
    let dir = comment_dir("reconstruct_compact_first_points");
    let tak = dir.join("c.tak");
    std::fs::write(&tak, tak_core::sample_tak::sample_full_body_tak(120,
        |name, _| Some(tak_core::sample_tak::standing_marker(name, 0.0)))).unwrap();
    let path = tak_core::takm::convert(&tak, None).unwrap().out;
    let (first, _) = tak_core::takm::first_points(&path, &AtomicBool::new(false)).unwrap()
        .expect("compact conversion writes first points");
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    add_workspace(&ctx, &mut app, &dir);
    open_loaded(&ctx, &mut app, 0, &path);
    assert!(app.views[0].data.as_ref().unwrap().first_points.is_some(), "staged and exact views keep first-points facts");
    let menu = right_click_row(&ctx, &mut app, "c.takm");
    assert!(!text_rects(&menu, "Reconstruct").is_empty());
    assert!(!text_rects(&menu, "Shift+R").is_empty());
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    frame_with(&ctx, &mut app, vec![]);
    // Change the points in memory so Reconstruct has something to restore from the saved file.
    let center = app.views[0].scene_rect.center();
    click_at(&ctx, &mut app, center);
    app.views[0].select(0, false);
    app.delete_selected(&ctx, 0);
    wait_marker_idle(&ctx, &mut app, 0);
    assert!(app.views[0].marker_dirty(), "note={:?}", app.takm_note);
    let undo_before = app.history.undo.len();
    let menu = right_click_row(&ctx, &mut app, "c.takm*");
    assert!(!text_rects(&menu, "Reconstruct").is_empty(), "the row stays live after an edit");
    click_word(&ctx, &mut app, &menu, "Reconstruct");
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(confirm_is_open(&out, "c.takm"), "note={:?}", app.takm_note);
    click_word(&ctx, &mut app, &out, "Reconstruct");
    wait_marker_idle(&ctx, &mut app, 0);
    assert_eq!(app.takm_note.as_ref().map(|n| n.0.as_str()), Some("Reconstructed · Ctrl+Z"));
    assert_eq!(app.history.undo.len(), undo_before + 1, "one undo step");
    let mut expected: Vec<_> = first.tracks.iter()
        .map(|track| (track.uid.unwrap(), track.frames.clone(), track.positions.clone())).collect();
    expected.sort_by_key(|track| track.0);
    let mut restored: Vec<_> = app.views[0].data.as_ref().unwrap().take.trajectories.iter()
        .map(|track| (track.uid, track.frames.to_vec(), track.xyz.to_vec())).collect();
    restored.sort_by_key(|track| track.0);
    assert_eq!(restored, expected, "Reconstruct loads the saved first points");
}

/// First-points facts in memory make the row live; a saved file without them is refused.
#[test]
fn reconstruct_row_uses_first_points_facts_and_refuses_missing_saved_points() {
    let ctx = egui::Context::default();
    let dir = comment_dir("reconstruct_first_points_facts");
    let path = dir.join("a.takm");
    make_takm(&path);
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    add_workspace(&ctx, &mut app, &dir);
    open_loaded(&ctx, &mut app, 0, &path);
    assert!(!app.reconstruct_available(0), "ordinary files have no first-points facts");
    let facts = tak_core::takm::FirstPoints { origin: tak_core::takm::FirstPointsOrigin::Imported, bytes: 1 };
    let data = (**app.views[0].data.as_ref().unwrap()).clone().with_first_points(Some(facts));
    app.views[0].data = Some(std::sync::Arc::new(data));
    assert!(app.reconstruct_available(0), "memory facts make the row live");
    let menu = right_click_row(&ctx, &mut app, "a.takm");
    assert!(!text_rects(&menu, "Reconstruct").is_empty());
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    frame_with(&ctx, &mut app, vec![]);
    let before = marker_names(&app, 0);
    let undo_before = app.history.undo.len();
    run_frame(&ctx, &mut app, &[(Modifiers::SHIFT, Key::R)]);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(confirm_is_open(&out, "a.takm"), "note={:?}", app.takm_note);
    click_word(&ctx, &mut app, &out, "Reconstruct");
    wait_marker_idle(&ctx, &mut app, 0);
    let expected = ReconstructRefusal::UnsupportedOpen.to_string();
    assert_eq!(app.takm_note.as_ref().map(|n| n.0.as_str()), Some(expected.as_str()));
    assert_eq!(marker_names(&app, 0), before);
    assert_eq!(app.history.undo.len(), undo_before);
}

/// A compact file's first pose or sparse preview keeps first-points facts, but only exact
/// motion may make the menu row and Shift+R live.
#[test]
fn reconstruct_row_and_key_wait_for_exact_motion() {
    let ctx = egui::Context::default();
    let dir = comment_dir("reconstruct_exact_motion");
    let tak = dir.join("c.tak");
    std::fs::write(&tak, tak_core::sample_tak::sample_full_body_tak(120,
        |name, _| Some(tak_core::sample_tak::standing_marker(name, 0.0)))).unwrap();
    let path = tak_core::takm::convert(&tak, None).unwrap().out;
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    add_workspace(&ctx, &mut app, &dir);
    open_loaded(&ctx, &mut app, 0, &path);
    let exact = (**app.views[0].data.as_ref().unwrap()).clone();
    assert!(app.reconstruct_available(0), "exact compact motion has first-points facts");
    // While only a still or sparse preview is shown, the row and key stay quiet.
    for still in [true, false] {
        let preview = preview_with_first_points(&exact, still);
        app.views[0].data = Some(std::sync::Arc::new(preview));
        assert!(!app.reconstruct_available(0), "still={still} has no exact motion to edit");
        let menu = right_click_row(&ctx, &mut app, "c.takm");
        assert!(text_rects(&menu, "Reconstruct").is_empty(), "still={still}");
        assert!(text_rects(&menu, "Shift+R").is_empty(), "still={still}");
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
        frame_with(&ctx, &mut app, vec![]);
        run_frame(&ctx, &mut app, &[(Modifiers::SHIFT, Key::R)]);
        let out = frame_with(&ctx, &mut app, vec![]);
        assert!(!confirm_is_open(&out, "c.takm"), "still={still} note={:?}", app.takm_note);
    }
    // Exact motion replaces the preview: the row and Shift+R go live and ask.
    app.views[0].data = Some(std::sync::Arc::new(exact));
    assert!(app.reconstruct_available(0), "exact motion makes the row live");
    let menu = right_click_row(&ctx, &mut app, "c.takm");
    assert!(!text_rects(&menu, "Reconstruct").is_empty());
    assert!(!text_rects(&menu, "Shift+R").is_empty());
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    frame_with(&ctx, &mut app, vec![]);
    run_frame(&ctx, &mut app, &[(Modifiers::SHIFT, Key::R)]);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(confirm_is_open(&out, "c.takm"), "note={:?}", app.takm_note);
}

/// A still or sparse preview of `exact` with its compact first-points facts kept.
fn preview_with_first_points(exact: &ViewData, still: bool) -> ViewData {
    let facts = exact.first_points.expect("compact open keeps first-points facts");
    let mut take = exact.take.clone();
    let (start, end) = (take.start_frame, take.end_frame);
    for track in &mut take.trajectories {
        if track.frames.is_empty() { continue; }
        let last = track.frames.len() - 1;
        let keep: Vec<usize> = if still || last == 0 { vec![0] } else { vec![0, last] };
        let frames: Vec<u32> = keep.iter().map(|&i| track.frames[i]).collect();
        let xyz: Vec<[f32; 3]> = keep.iter().map(|&i| track.xyz[i]).collect();
        track.frames = frames.into();
        track.xyz = xyz.into();
    }
    let runs = vec![vec![(start, end)]; take.trajectories.len()];
    let data = ViewData::build_local_preview(take, start, runs, still).with_first_points(Some(facts));
    assert!(data.is_preview() && data.is_first_pose() == still && data.first_points.is_some());
    data
}

/// Sorted (uid, frames, xyz) for every marker track of a take.
fn take_points(take: &tak_core::tak::Take) -> Vec<(tak_core::tak::Uid, Vec<u32>, Vec<[f32; 3]>)> {
    let mut tracks: Vec<_> = take.trajectories.iter()
        .map(|track| (track.uid, track.frames.to_vec(), track.xyz.to_vec())).collect();
    tracks.sort_by_key(|track| track.0);
    tracks
}

/// Sorted (uid, frames, xyz) of first points read from a compact file.
fn first_points_of(input: &ReconstructInput) -> Vec<(tak_core::tak::Uid, Vec<u32>, Vec<[f32; 3]>)> {
    let mut tracks: Vec<_> = input.tracks.iter()
        .map(|track| (track.uid.unwrap(), track.frames.clone(), track.positions.clone())).collect();
    tracks.sort_by_key(|track| track.0);
    tracks
}

/// A compact `.takm` written by Save from an edited TAK makes Reconstruct live without
/// reopening; Reconstruct restores the edited points saved at conversion, not the source TAK.
#[test]
fn reconstruct_is_live_after_saving_an_edited_tak_as_takm() {
    let ctx = egui::Context::default();
    let dir = comment_dir("reconstruct_after_save_takm");
    let tak = dir.join("take.tak");
    std::fs::write(&tak, tak_core::sample_tak::sample_full_body_tak(120,
        |name, _| Some(tak_core::sample_tak::standing_marker(name, 0.0)))).unwrap();
    let source = tak_core::tak::read_take(&tak).unwrap();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    add_workspace(&ctx, &mut app, &dir);
    open_loaded(&ctx, &mut app, 0, &tak);
    assert!(!app.reconstruct_available(0), "a TAK has no first points before saving");
    let center = app.views[0].scene_rect.center();
    click_at(&ctx, &mut app, center);
    app.views[0].select(0, false);
    app.delete_selected(&ctx, 0);
    wait_marker_idle(&ctx, &mut app, 0);
    assert!(app.views[0].marker_dirty(), "note={:?}", app.takm_note);
    let edited = take_points(&app.views[0].data.as_ref().unwrap().take);
    assert_ne!(edited, take_points(&source), "the edit changed the points");
    app.save_markers(&ctx, 0, false, false);
    wait_saved(&ctx, &mut app, 0);
    let saved = dir.join("take.takm");
    assert!(shows_file(&app, 0, &saved), "path={:?} note={:?}", app.views[0].path(), app.takm_note);
    assert!(saved.is_file());
    let (first, origin) = tak_core::takm::first_points(&saved, &AtomicBool::new(false)).unwrap()
        .expect("conversion writes compact first points");
    assert_eq!(origin, tak_core::takm::FirstPointsOrigin::Imported);
    assert_eq!(first_points_of(&first), edited, "first points are the edited points at conversion");
    assert!(app.reconstruct_available(0), "Reconstruct is live after saving without reopening");
    let menu = right_click_row(&ctx, &mut app, "take.takm");
    assert!(!text_rects(&menu, "Reconstruct").is_empty());
    assert!(!text_rects(&menu, "Shift+R").is_empty());
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    frame_with(&ctx, &mut app, vec![]);
    // A mistake after the save: change another track, then Reconstruct restores the saved points.
    click_at(&ctx, &mut app, center);
    app.views[0].select(1, false);
    app.delete_selected(&ctx, 0);
    wait_marker_idle(&ctx, &mut app, 0);
    assert!(app.views[0].marker_dirty(), "note={:?}", app.takm_note);
    assert_ne!(take_points(&app.views[0].data.as_ref().unwrap().take), first_points_of(&first));
    run_frame(&ctx, &mut app, &[(Modifiers::SHIFT, Key::R)]);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(confirm_is_open(&out, "take.takm"), "note={:?}", app.takm_note);
    click_word(&ctx, &mut app, &out, "Reconstruct");
    wait_marker_idle(&ctx, &mut app, 0);
    assert_eq!(app.takm_note.as_ref().map(|n| n.0.as_str()), Some("Reconstructed · Ctrl+Z"));
    assert_eq!(take_points(&app.views[0].data.as_ref().unwrap().take), first_points_of(&first),
        "Reconstruct restores the saved first points");
}

/// The window's own Save as .takm conversion makes Reconstruct live without reopening.
#[test]
fn reconstruct_is_live_after_converting_a_tak_with_the_window_action() {
    let ctx = egui::Context::default();
    let dir = comment_dir("reconstruct_after_convert_action");
    let tak = dir.join("take.tak");
    std::fs::write(&tak, tak_core::sample_tak::sample_full_body_tak(120,
        |name, _| Some(tak_core::sample_tak::standing_marker(name, 0.0)))).unwrap();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    add_workspace(&ctx, &mut app, &dir);
    open_loaded(&ctx, &mut app, 0, &tak);
    assert!(!app.reconstruct_available(0), "a TAK has no first points before conversion");
    app.save_takm(&ctx, tak.clone());
    let saved = dir.join("take.takm");
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        frame_with(&ctx, &mut app, vec![]);
        if app.takm_job.is_none() && app.views[0].path() == Some(saved.as_path()) { break; }
        assert!(Instant::now() < deadline, "conversion timed out: note={:?}", app.takm_note);
        std::thread::sleep(Duration::from_millis(2));
    }
    wait_loaded(&ctx, &mut app, 0, &saved);
    let (first, origin) = tak_core::takm::first_points(&saved, &AtomicBool::new(false)).unwrap()
        .expect("conversion writes compact first points");
    assert_eq!(origin, tak_core::takm::FirstPointsOrigin::Imported);
    assert!(app.reconstruct_available(0), "Reconstruct is live after the window conversion");
    let menu = right_click_row(&ctx, &mut app, "take.takm");
    assert!(!text_rects(&menu, "Reconstruct").is_empty());
    assert!(!text_rects(&menu, "Shift+R").is_empty());
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    frame_with(&ctx, &mut app, vec![]);
    let center = app.views[0].scene_rect.center();
    click_at(&ctx, &mut app, center);
    app.views[0].select(0, false);
    app.delete_selected(&ctx, 0);
    wait_marker_idle(&ctx, &mut app, 0);
    assert_ne!(take_points(&app.views[0].data.as_ref().unwrap().take), first_points_of(&first));
    run_frame(&ctx, &mut app, &[(Modifiers::SHIFT, Key::R)]);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(confirm_is_open(&out, "take.takm"), "note={:?}", app.takm_note);
    click_word(&ctx, &mut app, &out, "Reconstruct");
    wait_marker_idle(&ctx, &mut app, 0);
    assert_eq!(take_points(&app.views[0].data.as_ref().unwrap().take), first_points_of(&first),
        "Reconstruct restores the converted file's first points");
}

/// Save As from a compact `.takm` keeps Reconstruct live and keeps the first points.
#[test]
fn reconstruct_stays_live_after_compact_takm_save_as() {
    let ctx = egui::Context::default();
    let dir = comment_dir("reconstruct_compact_save_as");
    let tak = dir.join("c.tak");
    std::fs::write(&tak, tak_core::sample_tak::sample_full_body_tak(120,
        |name, _| Some(tak_core::sample_tak::standing_marker(name, 0.0)))).unwrap();
    let compact = tak_core::takm::convert(&tak, None).unwrap().out;
    let (first, _) = tak_core::takm::first_points(&compact, &AtomicBool::new(false)).unwrap()
        .expect("compact conversion writes first points");
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    add_workspace(&ctx, &mut app, &dir);
    open_loaded(&ctx, &mut app, 0, &compact);
    assert!(app.reconstruct_available(0), "compact open is live");
    let center = app.views[0].scene_rect.center();
    click_at(&ctx, &mut app, center);
    app.views[0].select(0, false);
    app.delete_selected(&ctx, 0);
    wait_marker_idle(&ctx, &mut app, 0);
    let copy = dir.join("copy.takm");
    app.save_markers_to(&ctx, 0, Some(|_: &TakViewerApp, _: usize| Some(copy.clone())), false);
    wait_saved(&ctx, &mut app, 0);
    assert!(shows_file(&app, 0, &copy), "path={:?} note={:?}", app.views[0].path(), app.takm_note);
    assert!(app.reconstruct_available(0), "compact Save As keeps Reconstruct live");
    let menu = right_click_row(&ctx, &mut app, "copy.takm");
    assert!(!text_rects(&menu, "Reconstruct").is_empty());
    assert!(!text_rects(&menu, "Shift+R").is_empty());
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    frame_with(&ctx, &mut app, vec![]);
    let (saved_first, _) = tak_core::takm::first_points(&copy, &AtomicBool::new(false)).unwrap()
        .expect("compact Save As keeps first points");
    assert_eq!(first_points_of(&saved_first), first_points_of(&first));
    run_frame(&ctx, &mut app, &[(Modifiers::SHIFT, Key::R)]);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(confirm_is_open(&out, "copy.takm"), "note={:?}", app.takm_note);
    click_word(&ctx, &mut app, &out, "Reconstruct");
    wait_marker_idle(&ctx, &mut app, 0);
    assert_eq!(take_points(&app.views[0].data.as_ref().unwrap().take), first_points_of(&first),
        "Reconstruct restores the compact file's first points after Save As");
}

/// An ordinary `.takm` has no first points, so Reconstruct stays unavailable after saving in place
/// and after Save As.
#[test]
fn reconstruct_stays_unavailable_for_ordinary_takm_saved_in_place_and_save_as() {
    let ctx = egui::Context::default();
    let dir = comment_dir("reconstruct_ordinary_save");
    let path = dir.join("a.takm");
    make_takm(&path);
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    add_workspace(&ctx, &mut app, &dir);
    open_loaded(&ctx, &mut app, 0, &path);
    assert!(!app.reconstruct_available(0), "ordinary TAKM has no first points");
    let center = app.views[0].scene_rect.center();
    click_at(&ctx, &mut app, center);
    app.views[0].select(0, false);
    app.delete_selected(&ctx, 0);
    wait_marker_idle(&ctx, &mut app, 0);
    assert!(app.views[0].marker_dirty(), "note={:?}", app.takm_note);
    app.save_markers(&ctx, 0, false, false);
    wait_saved(&ctx, &mut app, 0);
    assert!(shows_file(&app, 0, &path), "path={:?} note={:?}", app.views[0].path(), app.takm_note);
    assert!(!app.reconstruct_available(0), "ordinary TAKM saved in place stays unavailable");
    let menu = right_click_row(&ctx, &mut app, "a.takm");
    assert!(text_rects(&menu, "Reconstruct").is_empty());
    assert!(text_rects(&menu, "Shift+R").is_empty());
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    frame_with(&ctx, &mut app, vec![]);
    run_frame(&ctx, &mut app, &[(Modifiers::SHIFT, Key::R)]);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(!confirm_is_open(&out, "a.takm"));
    let copy = dir.join("copy.takm");
    app.save_markers_to(&ctx, 0, Some(|_: &TakViewerApp, _: usize| Some(copy.clone())), false);
    wait_saved(&ctx, &mut app, 0);
    assert!(shows_file(&app, 0, &copy), "path={:?} note={:?}", app.views[0].path(), app.takm_note);
    assert!(copy.is_file());
    assert!(tak_core::takm::first_points(&copy, &AtomicBool::new(false)).unwrap().is_none());
    assert!(!app.reconstruct_available(0), "ordinary TAKM Save As stays unavailable");
}

/// Server files stay unavailable even when their open data has first points.
#[test]
fn reconstruct_stays_unavailable_for_server_files() {
    let ctx = egui::Context::default();
    let dir = comment_dir("reconstruct_server_unavailable");
    let tak = dir.join("c.tak");
    std::fs::write(&tak, tak_core::sample_tak::sample_full_body_tak(120,
        |name, _| Some(tak_core::sample_tak::standing_marker(name, 0.0)))).unwrap();
    let compact = tak_core::takm::convert(&tak, None).unwrap().out;
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    add_workspace(&ctx, &mut app, &dir);
    open_loaded(&ctx, &mut app, 0, &compact);
    assert!(app.reconstruct_available(0), "the local compact file is live");
    app.views[0].remote = Some(crate::storage::ssh::RemoteLocation {
        host: "server".into(), path: "/remote/c.takm".into(),
    });
    assert!(!app.reconstruct_available(0), "server files stay unavailable");
    let before = marker_names(&app, 0);
    run_frame(&ctx, &mut app, &[(Modifiers::SHIFT, Key::R)]);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(!confirm_is_open(&out, "c.takm"), "note={:?}", app.takm_note);
    assert_eq!(marker_names(&app, 0), before);
    assert!(!app.marker_job_running(0));
}

/// When the test runs with the picture marker, write each frame and print its PNG as base64.
fn emit_picture(ctx: &egui::Context, app: &mut TakViewerApp, marker: &Option<PathBuf>, name: &str) {
    if marker.is_none() { return; }
    let dir = std::env::temp_dir().join("tak_viewer_b3_pictures");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    save_window_picture(ctx, app, &path);
    let bytes = std::fs::read(&path).unwrap();
    println!("B3_PICTURE {name} {}", base64::engine::general_purpose::STANDARD.encode(bytes));
}

#[test]
fn reconstruct_screen_pictures() {
    let marker = std::env::args_os().map(PathBuf::from).find(|p| p.ends_with("b3-pictures"));
    let ctx = egui::Context::default();
    ctx.style_mut(|s| s.animation_time = 0.0);
    let dir = comment_dir("reconstruct_pictures");
    let path = declared_sets_takm(&dir);
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.set_reconstruct_points(PICTURE);
    add_workspace(&ctx, &mut app, &dir);
    app.open_in(&ctx, 0, path.clone());
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        frame_with(&ctx, &mut app, vec![]);
        if view_loaded(&app, 0, &path) { break; }
        assert!(Instant::now() < deadline, "picture load timed out: {:?}", app.error);
        std::thread::sleep(Duration::from_millis(2));
    }
    for _ in 0..2 { frame_with(&ctx, &mut app, vec![]); }
    // The OPEN EDITORS menu with the new row.
    let at = editor_at(&ctx, &mut app, "sets.takm");
    let out = right_click_at(&ctx, &mut app, at);
    assert!(!text_rects(&out, "Reconstruct").is_empty());
    assert!(!text_rects(&out, "Shift+R").is_empty());
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    frame_with(&ctx, &mut app, vec![]);
    // The confirm window before the command.
    run_frame(&ctx, &mut app, &[(Modifiers::SHIFT, Key::R)]);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(confirm_is_open(&out, "sets.takm"), "note={:?}", app.takm_note);
    emit_picture(&ctx, &mut app, &marker, "question.png");
    // After Reconstruct, with the status line and the declared names.
    click_word(&ctx, &mut app, &out, "Reconstruct");
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        frame_with(&ctx, &mut app, vec![]);
        if !app.marker_job_running(0) && app.views[0].edit_refresh.is_none() { break; }
        assert!(Instant::now() < deadline, "picture reconstruct timed out: {:?}", app.takm_note);
        std::thread::sleep(Duration::from_millis(2));
    }
    let out = frame_with(&ctx, &mut app, vec![]);
    assert_eq!(app.takm_note.as_ref().map(|n| n.0.as_str()), Some("Reconstructed · Ctrl+Z"));
    assert!(!text_rects(&out, "Reconstructed · Ctrl+Z").is_empty());
    assert!(marker_names(&app, 0).iter().all(|n| n.starts_with("Unlabeled ")));
    assert!(!text_rects(&out, "Empty").is_empty() && !text_rects(&out, "Heel").is_empty()
        && !text_rects(&out, "Spare").is_empty(), "declared names stay after Reconstruct");
    assert!(!text_rects(&out, "0 / 5 at frame 0").is_empty(), "declared name count stays");
    emit_picture(&ctx, &mut app, &marker, "after.png");
}

/// `cargo test … reconstruct_pictures_of_a_real_take -- --ignored TAKE.takm '{out}/reconstruct_pictures'`
#[test]
#[ignore = "writes pictures"]
fn reconstruct_pictures_of_a_real_take() {
    let Some(source) = std::env::args().find(|a| a.ends_with(".takm")).map(PathBuf::from) else { return };
    let Some(out_dir) = std::env::args().find(|a| a.ends_with("reconstruct_pictures") && a.contains('/')).map(PathBuf::from) else { return };
    std::fs::create_dir_all(&out_dir).unwrap();
    let dir = comment_dir("reconstruct_pictures");
    let path = dir.join("take.takm");
    std::fs::copy(&source, &path).unwrap();
    let ctx = egui::Context::default();
    ctx.style_mut(|s| s.animation_time = 0.0);
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    theme::install_fonts(&ctx);
    theme::apply(&ctx);
    add_workspace(&ctx, &mut app, &dir);
    open_loaded(&ctx, &mut app, 0, &path);
    save_window_picture(&ctx, &mut app, &out_dir.join("1_open.png"));
    let menu = right_click_row(&ctx, &mut app, "take.takm");
    assert!(!text_rects(&menu, "Reconstruct").is_empty());
    save_window_picture(&ctx, &mut app, &out_dir.join("2_menu.png"));
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    frame_with(&ctx, &mut app, vec![]);
    run_frame(&ctx, &mut app, &[(Modifiers::SHIFT, Key::R)]);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(confirm_is_open(&out, "take.takm"), "note={:?}", app.takm_note);
    save_window_picture(&ctx, &mut app, &out_dir.join("3_confirm.png"));
    let out = frame_with(&ctx, &mut app, vec![]);
    click_word(&ctx, &mut app, &out, "Reconstruct");
    wait_marker_idle(&ctx, &mut app, 0);
    assert_eq!(app.takm_note.as_ref().map(|n| n.0.as_str()), Some("Reconstructed · Ctrl+Z"));
    save_window_picture(&ctx, &mut app, &out_dir.join("4_after.png"));
}
