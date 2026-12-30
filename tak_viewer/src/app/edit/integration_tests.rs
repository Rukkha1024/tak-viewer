use super::*;
use super::actions::{increment_order, visible_labels};
#[cfg(windows)]
use super::pattern::{guard_pattern_source, is_wsl_share, PatternState};
use super::run::EditDone;
use super::save_jobs::{SaveFailure, SaveIntent, SaveMessage, Saved};
use crate::app::tests::{next_empty_tab, wait_for_exact_motion};
mod timing_probe;
#[cfg(all(test, feature = "private-tests"))]
mod private_tests;
use std::time::{Duration, Instant};

pub(super) fn step(ctx: &egui::Context, app: &mut TakViewerApp, elapsed: f64) {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1600.0, 960.0),
        )),
        time: Some(elapsed),
        focused: true,
        ..Default::default()
    };
    let _ = ctx.run(input, |ctx| app.frame(ctx));
}

pub(super) fn wait_for(
    ctx: &egui::Context,
    app: &mut TakViewerApp,
    predicate: impl Fn(&TakViewerApp) -> bool,
) {
    let began = Instant::now();
    while !predicate(app) {
        assert!(
            began.elapsed() < Duration::from_secs(60),
            "timed out: {:?}",
            app.takm_note
        );
        step(ctx, app, began.elapsed().as_secs_f64());
        std::thread::sleep(Duration::from_millis(5));
    }
}

pub(super) fn settled(app: &TakViewerApp) -> bool {
    app.marker_ui[0].job.is_none() && app.views[0].edit_refresh.is_none()
}

#[test]
fn c3d_failed_save_retains_edits() { c3d_return("changed"); }
#[test]
fn c3d_undo_follows_save_as() { c3d_return("save_as_undo"); }
#[test]
fn c3d_rename_after_save_is_refused() { c3d_return("rename"); }
#[test]
fn c3d_save_as_cannot_adopt_a_new_file_while_queued() { c3d_return("occupied"); }
#[test]
fn c3d_save_as_cannot_adopt_an_identical_replacement() { c3d_return("replaced"); }
#[test]
fn c3d_save_as_protects_a_dirty_hidden_tab() { c3d_return("busy"); }

#[test]
fn c3d_reopen_after_edit() { c3d_return("edit"); }

#[test]
fn c3d_reopen_after_copy() { c3d_return("copy"); }

#[test]
fn c3d_history_return() { c3d_return("undo"); }

#[test]
fn c3d_overlay_reopen_split() { c3d_return("overlay"); }

#[test]
fn c3d_shared_tabs() { c3d_return("tabs"); }

#[test]
fn c3d_restore_views() { c3d_return("restore"); }

#[test]
fn c3d_prepare_reports_wrong_document() { c3d_return("wrong"); }

#[test]
fn c3d_refuses_definition_loss_before_edit() { c3d_return("definition"); }

#[test]
fn c3d_archive_undo() { c3d_return("archive_edit"); }
#[test]
fn c3d_archive_overlay() { c3d_return("archive_overlay"); }
#[test]
fn c3d_archive_tabs() { c3d_return("archive_tabs"); }
#[test]
fn c3d_archive_save_as() { c3d_return("archive_save_as_undo"); }

fn c3d_return(mode: &str) {
    use tak_core::c3d::{Options, Source, Taken};
    let dir = tak_core::test_support::TempDir::new(mode);
    let seed = dir.join("synthetic.bin");
    let source = dir.join("walk.c3d");
    let host = dir.join("host.c3d");
    std::fs::write(&seed, tak_core::sample_tak::sample_tak_for_label_walk()).unwrap();
    Source::read(&seed).unwrap().save(&Options::default(), &source, Taken::Refuse).unwrap();
    let embedded = mode.starts_with("archive_");
    let mode = mode.strip_prefix("archive_").unwrap_or(mode);
    let source = if embedded { tak_core::takm::convert(&source, None).unwrap().out } else { source };
    let output = source.clone();
    let host = if embedded && mode == "save_as_undo" { host.with_extension("takm") } else { host };
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.open_in(&ctx, 0, source.clone());
    wait_for(&ctx, &mut app, |a| a.views[0].data.is_some());
    let delete = |app: &mut TakViewerApp, frame| {
        app.views[0].select(0, false);
        app.views[0].pb.frame = frame;
        app.views[0].range = Some((frame, frame));
        app.delete_selected(&ctx, 0);
        wait_for(&ctx, app, settled);
    };
    let first_open = std::fs::read(&source).unwrap();
    if mode == "wrong" {
        let other = dir.join("other.c3d");
        std::fs::copy(&source, &other).unwrap();
        *app.views[0].data.as_ref().unwrap().c3d.as_ref().unwrap().lock().unwrap() =
            tak_core::c3d::open(&other).unwrap();
        delete(&mut app, 1);
        assert!(app.takm_note.as_ref().unwrap().0.contains("적용할 수 없어요"));
        return;
    }
    if mode == "definition" {
        let key = LabelKey { parent: [90; 16], slot: 0 };
        for action in [DefinitionEdit::MoveTo(1), DefinitionEdit::Rename("New ".into())] {
            app.change_definition(&ctx, 0, key, action);
            assert!(settled(&app) && app.takm_note.as_ref().unwrap().0.contains("C3D"));
        }
        return;
    }
    if mode == "overlay" {
        app.views[0].select(0, false);
        app.views[0].pb.frame = 1;
        app.views[0].range = Some((1, 1));
        app.refresh_marker_ui(0);
        app.marker_ui[0].labeling.fragment = false;
        app.unlabel_selected(&ctx, 0);
        wait_for(&ctx, &mut app, settled);
        assert!(app.views[0].marker_dirty());
    } else if mode != "copy" { delete(&mut app, 1); assert!(app.views[0].marker_dirty()); }
    if mode == "save_as_undo" {
        app.save_markers_to(&ctx, 0, Some(|_: &TakViewerApp, _: usize| Some(host.clone())), false);
        wait_for(&ctx, &mut app, |a| !a.marker_saving(0));
        assert_eq!(app.views[0].path(), Some(host.as_path()));
        assert!(!app.views[0].marker_dirty());
        let saved = std::fs::read(&host).unwrap();
        assert!(!tak_core::c3d::read(&host).unwrap().trajectories[0].frames.contains(&1));
        app.undo_redo(&ctx, false);
        wait_for(&ctx, &mut app, settled);
        assert!(app.views[0].marker_dirty());
        assert_eq!(app.views[0].path(), Some(host.as_path()));
        assert!(app.views[0].data.as_ref().unwrap().markers[0].present(1));
        assert_eq!(std::fs::read(&host).unwrap(), saved);
        assert_eq!(std::fs::read(&source).unwrap(), first_open);
        app.save_markers(&ctx, 0, false, false);
        wait_for(&ctx, &mut app, |a| !a.marker_saving(0));
        assert!(!app.views[0].marker_dirty());
        assert!(tak_core::c3d::read(&host).unwrap().trajectories[0].frames.contains(&1));
        assert_eq!(std::fs::read(&source).unwrap(), first_open);
        return;
    }
    if matches!(mode, "occupied" | "replaced") {
        if mode == "replaced" { std::fs::copy(&source, &host).unwrap(); }
        app.save_markers_to(&ctx, 0, Some(|_: &TakViewerApp, _: usize| Some(host.clone())), false);
        assert!(app.marker_saving(0));
        if mode == "replaced" { std::fs::rename(&host, dir.join("confirmed.c3d")).unwrap(); }
        std::fs::copy(&source, &host).unwrap();
        wait_for(&ctx, &mut app, |a| !a.marker_saving(0));
        assert!(app.views[0].marker_dirty());
        assert_eq!(app.views[0].path(), Some(source.as_path()));
        assert_eq!(std::fs::read(&host).unwrap(), first_open);
        return;
    }
    if mode == "busy" {
        std::fs::copy(&source, &host).unwrap();
        app.new_layout_tab();
        app.open(&ctx, host.clone());
        wait_for(&ctx, &mut app, |a| a.views[0].path() == Some(host.as_path()) && settled(a));
        delete(&mut app, 2);
        app.save_markers_to(&ctx, 0, Some(|_: &TakViewerApp, _: usize| Some(source.clone())), false);
        wait_for(&ctx, &mut app, |a| !a.marker_saving(0));
        assert_eq!(app.views[0].path(), Some(host.as_path()));
        assert!(app.views[0].marker_dirty());
        assert_eq!(std::fs::read(&source).unwrap(), first_open);
        assert_eq!(std::fs::read(&host).unwrap(), first_open);
        return;
    }
    if mode == "changed" {
        std::fs::write(&source, b"external").unwrap();
        app.save_markers(&ctx, 0, false, false);
        wait_for(&ctx, &mut app, |a| !a.marker_saving(0));
        assert!(app.views[0].marker_dirty());
        assert!(app.takm_note.as_ref().unwrap().0.contains("Save As"));
        assert_eq!(std::fs::read(&source).unwrap(), b"external");
        app.save_markers_to(&ctx, 0, Some(|_: &TakViewerApp, _: usize| Some(host.clone())), false);
        wait_for(&ctx, &mut app, |a| !a.marker_saving(0));
        assert_eq!(app.views[0].path(), Some(host.as_path()));
        assert!(!app.views[0].marker_dirty());
        assert!(!tak_core::c3d::read(&host).unwrap().trajectories[0].frames.contains(&1));
        assert_eq!(std::fs::read(&source).unwrap(), b"external");
        return;
    }
    app.save_markers(&ctx, 0, false, false);
    wait_for(&ctx, &mut app, |a| !a.marker_saving(0));
    assert_eq!(app.views[0].path(), Some(output.as_path()));
    if mode == "rename" {
        use crate::storage::file_ops::Op;
        assert!(!app.views[0].marker_dirty());
        let saved = std::fs::read(&source).unwrap();
        app.file_op(&ctx, Op::Rename { from: source.clone(), name: "renamed".into() });
        wait_for(&ctx, &mut app, |a| !a.file_working());
        assert_eq!(app.takm_note.as_ref().unwrap().0, "열려 있는 파일은 닫은 뒤 해 주세요: walk.c3d");
        assert_eq!(std::fs::read(&source).unwrap(), saved);
        assert!(!dir.join("renamed.c3d").exists());
        return;
    }
    let session = app.views[0].document_id();
    if mode == "overlay" {
        let added = app.views[0].data.as_ref().unwrap().markers.last().unwrap().uid;
        Source::read(&seed).unwrap().save(&Options::default(), &host, Taken::Refuse).unwrap();
        app.close_layout_tab(app.layout_tabs.active_id().unwrap());
        app.open(&ctx, host.clone());
        wait_for(&ctx, &mut app, |a| a.views[0].path() == Some(host.as_path()) && !a.views[0].busy());
        app.start_overlay(&ctx, 0, output.clone(), false);
        wait_for(&ctx, &mut app, |a| a.views[0].has_overlays());
        app.new_layout_tab();
        app.open(&ctx, output.clone());
        wait_for(&ctx, &mut app, |a| a.views[0].data.is_some() && settled(a));
        let index = app.views[0].data.as_ref().unwrap().markers.iter().position(|m| m.uid == added).unwrap();
        app.views[0].select(index, false);
        app.views[0].range = Some((1, 1));
        app.views[0].pb.frame = 1;
        app.delete_selected(&ctx, 0);
        wait_for(&ctx, &mut app, settled);
        assert!(app.views[0].marker_dirty(), "{:?}", app.takm_note);
        app.save_markers(&ctx, 0, false, false);
        wait_for(&ctx, &mut app, |a| !a.marker_saving(0));
        assert_eq!(tak_core::c3d::read(&output).unwrap().trajectories.len(),
                   tak_core::c3d::read(&host).unwrap().trajectories.len());
        return;
    }
    if mode == "tabs" {
        app.new_layout_tab();
        app.open(&ctx, output.clone());
    } else if mode == "restore" {
        app = TakViewerApp::build(&ctx, None, vec![], None, None);
        app.settings.views = vec![(0, output.to_string_lossy().into_owned())];
        app.restore_views(&ctx);
    } else if mode == "undo" {
        let other = dir.join("other.c3d");
        std::fs::copy(&source, &other).unwrap();
        app.observe(false);
        app.open_in(&ctx, 0, other.clone());
        app.observe(true);
        wait_for(&ctx, &mut app, |a| a.views[0].path() == Some(other.as_path()) && !a.views[0].busy());
        // File replacement is not a content action (behavior_undo.md).
        app.undo_redo(&ctx, false);
        assert_eq!(app.views[0].target(), Some(other.as_path()));
        assert!(!app.views[0].marker_dirty());
        assert_eq!(std::fs::read(&other).unwrap(), std::fs::read(&source).unwrap());
        app.open(&ctx, output.clone());
    } else {
        app.close_layout_tab(app.layout_tabs.active_id().unwrap());
        let recent = PathBuf::from(&app.settings.recent[0]);
        assert_eq!(recent, output);
        app.open(&ctx, recent);
    }
    wait_for(&ctx, &mut app, |a| a.views[0].path() == Some(output.as_path()) && settled(a));
    if mode == "tabs" { assert_eq!(session, app.views[0].document_id()); }
    if mode == "edit" {
        assert_eq!(session, app.views[0].document_id());
        let saved = std::fs::read(&output).unwrap();
        app.undo_redo(&ctx, false);
        wait_for(&ctx, &mut app, settled);
        assert!(app.views[0].marker_dirty());
        assert!(app.views[0].data.as_ref().unwrap().markers[0].present(1));
        assert_eq!(std::fs::read(&output).unwrap(), saved);
        app.save_markers(&ctx, 0, false, false);
        wait_for(&ctx, &mut app, |a| !a.marker_saving(0));
        assert_eq!(std::fs::read(&output).unwrap(), first_open);
        app.undo_redo(&ctx, true);
        wait_for(&ctx, &mut app, settled);
        assert!(app.views[0].marker_dirty());
    }
    delete(&mut app, 2);
    assert!(app.views[0].marker_dirty(), "{:?}", app.takm_note);
    app.save_markers(&ctx, 0, false, false);
    wait_for(&ctx, &mut app, |a| !a.marker_saving(0));
    assert!(!app.views[0].marker_dirty(), "{:?}", app.takm_note);
    let data = tak_core::c3d::read(&output).unwrap();
    assert!(!data.trajectories[0].frames.contains(&2));
    assert_eq!(data.trajectories[0].frames.contains(&1), mode == "copy");
    let copy = if embedded { "copy.takm" } else { "copy.c3d" };
    app.save_markers_to(&ctx, 0, Some(|_: &TakViewerApp, _: usize| Some(dir.join(copy))), false);
    wait_for(&ctx, &mut app, |a| !a.marker_saving(0));
    assert_eq!(std::fs::read(dir.join(copy)).unwrap(), std::fs::read(output).unwrap());
}

#[test]
fn c3d_window_edit_save_and_undo() {
    use tak_core::c3d::{Options, Source, Taken};
    let dir = tak_core::test_support::TempDir::new("c3d_window");
    let seed = dir.join("synthetic.bin");
    let source = dir.join("walk.C3D");
    let occupied = dir.join("other.c3d");
    let output = source.clone();
    std::fs::write(&seed, tak_core::sample_tak::sample_tak_for_label_walk()).unwrap();
    Source::read(&seed).unwrap().save(&Options::default(), &source, Taken::Refuse).unwrap();
    std::fs::write(&occupied, b"taken").unwrap();
    let original = std::fs::read(&source).unwrap();
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.open_in(&ctx, 0, source.clone());
    wait_for(&ctx, &mut app, |a| a.views[0].data.is_some());
    assert_eq!(app.comment_writable(0).unwrap_err(), "C3D에는 Comment를 달 수 없어요. 같은 촬영의 TAKM을 열면 달 수 있어요.");
    assert!(app.views[0].analog_fallback.is_none());
    app.save_markers(&ctx, 0, false, false);
    wait_for(&ctx, &mut app, |a| !a.marker_saving(0));
    assert_eq!(app.views[0].path(), Some(output.as_path()), "{:?}", app.takm_note);
    assert_eq!(std::fs::read(&output).unwrap(), original);
    let data = app.views[0].data.as_ref().unwrap();
    let (index, frame) = data.markers.iter().enumerate().find_map(|(i, m)|
        m.segments.first().map(|s| (i, s.0))).unwrap();
    app.views[0].select(index, false);
    app.views[0].pb.frame = frame;
    app.views[0].range = Some((frame, frame));
    app.delete_selected(&ctx, 0);
    wait_for(&ctx, &mut app, settled);
    assert!(app.views[0].marker_dirty(), "{:?}", app.takm_note);
    app.save_markers(&ctx, 0, false, false);
    wait_for(&ctx, &mut app, |a| !a.marker_saving(0));
    assert_eq!(app.views[0].path(), Some(output.as_path()), "{:?}", app.takm_note);
    let changed = std::fs::read(&output).unwrap();
    assert_ne!(changed, original);
    assert!(!app.views[0].marker_dirty());
    app.undo_redo(&ctx, false);
    wait_for(&ctx, &mut app, settled);
    assert!(app.views[0].marker_dirty());
    assert_eq!(std::fs::read(&output).unwrap(), changed);
    app.save_markers(&ctx, 0, false, false);
    wait_for(&ctx, &mut app, |a| !a.marker_saving(0));
    assert_eq!(std::fs::read(&output).unwrap(), original);
    assert_eq!(std::fs::read(&source).unwrap(), original);
    assert_eq!(std::fs::read(&occupied).unwrap(), b"taken");
    app.undo_redo(&ctx, true);
    wait_for(&ctx, &mut app, settled);
    assert!(app.views[0].marker_dirty());
}

#[test]
fn free_list_clicks_keep_scroll() {
    let ctx = egui::Context::default();
    let mut app = labeling_app(&ctx);
    let mut take = views::sample_take("free.tak", &["A", "B", "C"]);
    for tr in &mut take.trajectories { tr.kind = MarkerKind::Unlabeled; }
    let (_tx, rx) = mpsc::channel();
    app.views[0].show(ViewData::build(take), rx, 11, 1.0, 0.0);
    app.refresh_marker_ui(0);
    let list = MarkerList::Unlabeled;
    let ids = app.marker_ui[0].labeling.track_order(list);
    for (i, gesture) in [(0, SelectionGesture::Plain), (1, SelectionGesture::Toggle),
        (2, SelectionGesture::Range { additive: false })] {
        let action = if i == 0 { LabelingAction::SelectUnlabeled { uid: ids[i], additive: false } }
            else { LabelingAction::SelectTracks { list, uid: Some(ids[i]), gesture } };
        app.labeling_action(&ctx, 0, action);
        assert_eq!(app.views[0].primary, Some(i));
        assert_eq!(app.views[0].labels.scroll_to, None);
    }
}

// live2 §5. Missing free point replaces both named selections.
#[test]
fn live2_pointer_free_readout() {
    let ctx = egui::Context::default();
    let mut app = labeling_app(&ctx);
    app.settings.graph_float = false;
    app.settings.scene.names = false;
    let mut take = views::sample_take("gap.tak", &["CLAV", "C7", "Unlabeled 5151"]);
    let free = &mut take.trajectories[2];
    free.kind = MarkerKind::Unlabeled;
    free.frames.remove(1);
    free.xyz.remove(1);
    let uid = free.uid;
    let (_tx, rx) = mpsc::channel();
    app.views[0].show(ViewData::build(take), rx, 11, 1.0, 0.0);
    app.views[0].select(0, false);
    app.views[0].select(1, true);
    app.views[0].pb.frame = 1;
    app.labeling_action(&ctx, 0, LabelingAction::SetMode(LabelingMode::Select));
    app.labeling_action(&ctx, 0, LabelingAction::SelectUnlabeled { uid, additive: false });
    assert_eq!(app.views[0].selected.len(), 1);
    for (frame, count) in [(1, "0 Selected"), (2, "1 Selected")] {
        app.views[0].pb.frame = frame;
        let text = motive_scene_text(&mut app, &ctx);
        assert!(text.iter().any(|s| s == count));
        assert!(text.iter().any(|s| s == "Unlabeled 5151"), "{text:?}");
    }
}

fn motive_scene_text(app: &mut TakViewerApp, ctx: &egui::Context) -> Vec<String> {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 600.0))),
        events: vec![egui::Event::PointerMoved(egui::pos2(120.0, 100.0))],
        ..Default::default()
    };
    let output = ctx.run(input, |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| app.scene_tab(ui, 0, false, None));
    });
    output.shapes.iter().filter_map(|s| match &s.shape {
        egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
        _ => None,
    }).collect()
}

#[test]
fn motive_quicklabel_pointer_ignores_marker_names() {
    let ctx = egui::Context::default();
    let mut app = labeling_app(&ctx);
    app.settings.scene.names = false;
    app.labeling_mode = LabelingMode::QuickLabel;
    app.views[0].armed_label = Some(LabelKey { parent: [7; 16], slot: 1 });
    assert!(motive_scene_text(&mut app, &ctx).iter().any(|s| s == "A"));
    app.views[0].armed_label = None;
    assert!(!motive_scene_text(&mut app, &ctx).iter().any(|s| s == "A"));
}

#[test]
fn motive_hud_counts_only_present_selection() {
    let ctx = egui::Context::default();
    let mut app = labeling_app(&ctx);
    let mut take = views::sample_take("gap.tak", &["CLAV"]);
    take.trajectories[0].frames.remove(1);
    take.trajectories[0].xyz.remove(1);
    let (_tx, rx) = mpsc::channel();
    app.views[0].show(ViewData::build(take), rx, 11, 1.0, 0.0);
    app.views[0].select(0, false);
    app.views[0].pb.frame = 1;
    let text = motive_scene_text(&mut app, &ctx);
    assert!(text.iter().any(|s| s == "0 Markers"), "{text:?}");
    assert!(text.iter().any(|s| s == "0 Selected"), "{text:?}");
    app.views[0].pb.frame = 2;
    assert!(motive_scene_text(&mut app, &ctx).iter().any(|s| s == "1 Selected"));
}

// Live2 §9. No substitute calculation for the unavailable model.
#[test]
fn edit1214_model_shortcut_keeps_document_and_plain_copy() {
    let ctx = egui::Context::default();
    let mut app = labeling_app(&ctx);
    let modifiers = Modifiers { command: true, ctrl: true, shift: true, ..Modifiers::NONE };
    for event in [egui::Event::Copy, egui::Event::Key {
        key: Key::C, physical_key: None, pressed: true, repeat: false, modifiers,
    }] {
        app.takm_note = None;
        let _ = ctx.run(egui::RawInput { modifiers, events: vec![event], ..Default::default() }, |ctx| {
            app.marker_keys(ctx);
        });
        assert_eq!(app.takm_note.as_ref().unwrap().0, edit_tools::MODEL_UNAVAILABLE);
        assert!(!app.marker_job_running(0));
    }
    let _ = ctx.run(egui::RawInput {
        modifiers: Modifiers { shift: false, ..modifiers },
        events: vec![egui::Event::Copy], ..Default::default()
    }, |ctx| {
        app.marker_keys(ctx);
        assert!(ctx.input(|i| i.events.contains(&egui::Event::Copy)));
    });
}

#[test]
// live2 §9
fn q_and_d_toggle_and_shift_d_preserves_mode() {
    let ctx = egui::Context::default();
    let mut app = labeling_app(&ctx);
    use LabelingMode::{QuickLabel, Select};
    for (key, modifiers, expected) in [
        (Key::D, Modifiers::SHIFT, Select),
        (Key::D, Modifiers::NONE, QuickLabel),
        (Key::D, Modifiers::SHIFT, QuickLabel),
        (Key::D, Modifiers::NONE, Select),
        (Key::Q, Modifiers::NONE, QuickLabel),
        (Key::Q, Modifiers::NONE, Select),
        (Key::D, Modifiers::SHIFT, Select),
        (Key::D, Modifiers::NONE, QuickLabel),
    ] {
        let event = egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
        let _ = ctx.run(egui::RawInput { events: vec![event], modifiers, ..Default::default() }, |ctx| app.marker_keys(ctx));
        assert_eq!(app.labeling_mode, expected, "{key:?} {modifiers:?}");
    }
}

fn labeling_data(path: &str) -> tak_core::view_data::ViewData {
    let mut take = views::sample_take(path, &["A", "B", "Extra", "Unlabeled 4"]);
    for (i, track) in take.trajectories[..3].iter_mut().enumerate() {
        track.kind = MarkerKind::OtherParent;
        track.parent_uid = Some(if i < 2 { [7; 16] } else { [8; 16] });
        track.slot = Some(i as i32 + 1);
    }
    tak_core::view_data::ViewData::build(take)
}

fn labeling_app(ctx: &egui::Context) -> TakViewerApp {
    let mut app = TakViewerApp::build(ctx, None, vec![], None, None);
    let (_tx, rx) = mpsc::channel();
    app.views[0].show(labeling_data("labeling.tak"), rx, 10, 1.0, 0.0);
    app.views[0].fresh = false;
    app.views[0].fit_pending = false;
    app.refresh_marker_ui(0);
    app.observe(false);
    app
}

#[test]
fn range_panel_follows_timeline_and_restores_limits() {
    let ctx = egui::Context::default();
    let mut app = labeling_app(&ctx);
    app.labeling_action(&ctx, 0, LabelingAction::SetSpikeLimit(145));
    app.labeling_action(&ctx, 0, LabelingAction::SetGapLimit(110));
    for fragment in [false, true] {
        app.labeling_action(&ctx, 0, LabelingAction::SetFragment(fragment));
        for range in [Some((300, 900)), Some((500, 500)), None] {
            app.views[0].range = range;
            app.refresh_marker_ui(0);
            let state = &app.marker_ui[0].labeling;
            assert_eq!(state.yellow_range, range);
            assert_eq!((state.fragment, state.spike_limit, state.gap_limit), (fragment, 145, 110));
        }
    }
}

#[test]
fn marker_refresh_without_undo_blocks_edit_tools_and_labeling_with_a_neutral_message() {
    let ctx = egui::Context::default();
    let mut app = labeling_app(&ctx);
    app.no_persist = false;
    assert!(app.history.undo.is_empty());
    assert_eq!(app.pattern_status(), None);
    let revision = app.views[0].edit_document.as_ref().unwrap().lock().unwrap().revision();
    app.views[0].edit_refresh = Some(revision);
    app.refresh_marker_ui(0);
    let wait = Some("마커 화면을 갱신 중이에요. 끝나면 다시 눌러 주세요.");
    assert_eq!(app.pattern_status(), wait);
    assert_eq!(app.marker_command_block(0, false), wait);
    assert_eq!(app.marker_ui[0].labeling.blocked_reason.as_deref(), wait);
    assert_eq!(app.marker_ui[0].tools.fill_reason_for(edit_tools::FillScope::SelectedRange, FillMethod::PatternBased), wait);
    assert_eq!(app.marker_ui[0].tools.smooth_reason(edit_tools::SmoothScope::SelectedRange), wait);
}

pub(super) fn prepared_app(ctx: &egui::Context) -> TakViewerApp {
    let app = labeling_app(ctx);
    let input = views::sample_document(&app.views[0].data.as_ref().unwrap().take);
    {
        let mut document = app.views[0].edit_document.as_ref().unwrap().lock().unwrap();
        let revision = document.revision();
        document.install_input(revision, input).unwrap();
    }
    app
}

#[test]
#[cfg(windows)]
fn native_first_pattern_press_holds_the_verified_file_until_publication() {
    let dir = tak_core::test_support::TempDir::new("verified_pattern_press");
    let path = dir.join("take.tak");
    std::fs::write(&path, tak_core::sample_tak::sample_tak_for_label_walk()).unwrap();
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.open_in(&ctx, 0, path.clone());
    wait_for(&ctx, &mut app, |a| a.views[0].data.as_ref().is_some_and(|v| !v.is_preview() && !v.analog_pending)
        && a.views[0].analog_rx.is_none());
    let index = app.views[0].data.as_ref().unwrap().markers.iter().position(|m| m.name == "A").unwrap();
    app.views[0].select(index, false);
    app.fill_markers(&ctx, 0, edit_tools::FillScope::SelectedTracksAllFrames, FillMethod::PatternBased);
    let Some(MarkerJob::Edit { document, selection, rx }) = app.marker_ui[0].job.take() else {
        panic!("first press did not start: {:?}", app.takm_note)
    };
    let done = rx.recv_timeout(Duration::from_secs(30)).unwrap().unwrap();
    let write = || std::fs::OpenOptions::new().write(true).open(&path);
    assert_eq!(write().unwrap_err().raw_os_error(), Some(32));
    let (tx, rx) = mpsc::channel();
    tx.send(Ok(done)).ok().unwrap();
    app.marker_ui[0].job = Some(MarkerJob::Edit { document, selection, rx });
    app.poll_marker_jobs(&ctx);
    assert!(app.views[0].edit_document.as_ref().unwrap().lock().unwrap().snapshot().is_loaded());
    let writer = write().unwrap();
    assert!(guard_pattern_source(&path, false).is_err());
    drop(writer);
}

#[cfg(windows)]
fn check_changed_source_after_pattern_preparation(dir: &Path, wsl: bool) {
    use std::io::{Seek, SeekFrom, Write};

    let path = dir.join("take.tak");
    assert_eq!(is_wsl_share(&path), wsl);
    let bytes = tak_core::sample_tak::sample_tak_for_label_walk();
    std::fs::write(&path, &bytes).unwrap();
    let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
    let (input, _) = PreparedInput::read_from_path(&path).unwrap();
    let mut source = tak_core::edit::EditDocument::unloaded(path.clone());
    source.install_prepared(source.revision(), input).unwrap();
    let snapshot = source.snapshot();
    let (offset, byte) = snapshot.tracks().flat_map(|track| track.samples.iter()).find_map(|sample| {
        let mut hits = bytes.windows(16).enumerate().filter(|(_, bytes)| *bytes == sample.0);
        let (offset, _) = hits.next()?;
        hits.next().is_none().then_some((offset + 4, sample.0[4]))
    }).expect("fixture has an identifiable marker sample");

    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.open_in(&ctx, 0, path.clone());
    wait_for(&ctx, &mut app, |a| {
        a.views[0].data.as_ref().is_some_and(|v| !v.is_preview() && !v.analog_pending)
            && a.views[0].analog_rx.is_none()
    });
    let data = app.views[0].data.clone().unwrap();
    let index = data.markers.iter().position(|m| m.name == "A").unwrap();
    app.views[0].select(index, false);
    app.observe(true);
    app.marker_ui[0].pattern_painted_file = Some(app.views[0].file_id);
    let started = Instant::now();
    while app.prepare_pattern(&ctx, 0, &[], true).is_none() {
        assert!(started.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(2));
    }
    let Some((_, PatternState::Ready(ready))) = &app.pattern_cache.0 else { panic!("fixture did not prepare"); };
    assert!(ready.raw.as_ref().is_some_and(|raw| raw.content.is_some()));
    if wsl {
        assert!(ready.source.as_ref().is_some_and(|stamp| stamp.changed.0 > 0));
    }
    let document = app.views[0].edit_document.clone().unwrap();
    let revision = document.lock().unwrap().revision();
    let undo = app.history.undo.len();

    let mut writer = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    writer.seek(SeekFrom::Start(offset as u64)).unwrap();
    writer.write_all(&[byte ^ 1]).unwrap();
    drop(writer);
    std::fs::OpenOptions::new().write(true).open(&path).unwrap()
        .set_times(std::fs::FileTimes::new().set_modified(modified)).unwrap();
    assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), modified);

    app.fill_markers(&ctx, 0, edit_tools::FillScope::SelectedTracksAllFrames, FillMethod::PatternBased);
    wait_for(&ctx, &mut app, settled);
    assert_eq!(app.takm_note.as_ref().unwrap().0, edit_error(EditError::FileChangedOnDisk));
    assert!(Arc::ptr_eq(&data, app.views[0].data.as_ref().unwrap()));
    assert_eq!(document.lock().unwrap().revision(), revision);
    assert!(!document.lock().unwrap().snapshot().is_loaded());
    assert!(!app.views[0].marker_dirty());
    assert_eq!(app.history.undo.len(), undo);
}

#[cfg(windows)]
#[test]
fn prepared_pattern_refuses_a_changed_windows_local_take() {
    let dir = tak_core::test_support::TempDir::new("changed_native_pattern");
    check_changed_source_after_pattern_preparation(&dir, false);
}

#[cfg(windows)]
#[test]
#[ignore = "requires an explicit Windows-accessible WSL scratch directory"]
fn prepared_pattern_refuses_a_changed_wsl_take() {
    let directory = PathBuf::from(std::env::var_os("TAK_WSL_PATTERN_TEST_DIR")
        .expect("set TAK_WSL_PATTERN_TEST_DIR to the approved scratch directory"));
    let dir = tak_core::test_support::TempDir::new_in(&directory, "changed_wsl_pattern");
    check_changed_source_after_pattern_preparation(&dir, true);
}

#[cfg(windows)]
#[test]
fn first_pattern_press_refuses_an_open_writer_cold_and_prepared() {
    for prepared in [false, true] {
        let dir = tak_core::test_support::TempDir::new("pattern_refuses_writer");
        let path = dir.join("take.tak");
        std::fs::write(&path, tak_core::sample_tak::sample_tak_for_label_walk()).unwrap();
        let ctx = egui::Context::default();
        let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
        app.open_in(&ctx, 0, path.clone());
        wait_for(&ctx, &mut app, |a| {
            a.views[0].data.as_ref().is_some_and(|v| !v.is_preview() && !v.analog_pending)
                && a.views[0].analog_rx.is_none()
        });
        let view = &app.views[0];
        let data = view.data.clone().unwrap();
        let index = data.markers.iter().position(|m| m.name == "A").unwrap();
        app.views[0].select(index, false);
        app.observe(true);
        if prepared {
            app.marker_ui[0].pattern_painted_file = Some(app.views[0].file_id);
            let started = Instant::now();
            while app.prepare_pattern(&ctx, 0, &[], true).is_none() {
                assert!(started.elapsed() < Duration::from_secs(10));
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        let ready = matches!(&app.pattern_cache.0, Some((_, PatternState::Ready(_))));
        assert_eq!(ready, prepared);
        let document = app.views[0].edit_document.clone().unwrap();
        let revision = document.lock().unwrap().revision();
        assert!(!document.lock().unwrap().snapshot().is_loaded());
        let undo = app.history.undo.len();
        let writer = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        let press = |app: &mut TakViewerApp| {
            app.fill_markers(&ctx, 0, edit_tools::FillScope::SelectedTracksAllFrames, FillMethod::PatternBased);
            assert!(matches!(app.marker_ui[0].job, Some(MarkerJob::Edit { .. })));
            wait_for(&ctx, app, settled);
        };
        press(&mut app);
        assert_eq!(
            app.takm_note.as_ref().unwrap().0,
            "다른 프로그램에서 원본을 쓰고 있어요. 쓰기가 끝난 뒤 다시 눌러 주세요."
        );
        assert!(Arc::ptr_eq(&data, app.views[0].data.as_ref().unwrap()));
        assert!(Arc::ptr_eq(&document, app.views[0].edit_document.as_ref().unwrap()));
        assert_eq!(document.lock().unwrap().revision(), revision);
        assert!(!document.lock().unwrap().snapshot().is_loaded());
        assert!(!app.views[0].marker_dirty());
        assert_eq!(app.history.undo.len(), undo);

        drop(writer);
        press(&mut app);
        assert!(app.views[0].marker_dirty(), "{:?}", app.takm_note);
        assert_eq!(app.history.undo.len(), undo + 1);
    }
}

#[cfg(windows)]
#[test]
fn first_pattern_takm_check_serializes_comment_writers_and_releases_the_file_first() {
    let dir = tak_core::test_support::TempDir::new("pattern_archive_writer");
    let source = dir.join("take.tak");
    std::fs::write(&source, tak_core::sample_tak::sample_tak()).unwrap();
    let path = tak_core::takm::convert(&source, None).unwrap().out;
    let guard = guard_pattern_source(&path, false).unwrap();
    assert_eq!(std::fs::OpenOptions::new().write(true).open(&path).unwrap_err().raw_os_error(), Some(32));
    let (start, started) = mpsc::channel();
    let (done, result) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        start.send(()).unwrap();
        let _lock = tak_core::takm::lock_path(&path).unwrap();
        done.send(std::fs::OpenOptions::new().append(true).open(path).is_ok()).unwrap();
    });
    started.recv().unwrap();
    assert!(result.recv_timeout(Duration::from_millis(50)).is_err());
    drop(guard);
    assert!(result.recv_timeout(Duration::from_secs(10)).unwrap());
    worker.join().unwrap();
}

#[test]
#[ignore = "requires the staged R01i review streams"]
fn pattern_review_publishes_frozen_coordinates_and_a_current_status() {
    use crate::pictures::soft_render::{self, Textures};
    use tak_core::edit::PreparedInput;

    #[derive(serde::Deserialize)]
    struct Oracle {
        uid: Uid,
        first: u32,
        last: u32,
        xyz: Vec<[f64; 3]>,
    }

    let dir = PathBuf::from(std::env::var_os("TAK_PATTERN_REVIEW_DIR").expect("set TAK_PATTERN_REVIEW_DIR to a writable staged review directory"));
    let read = |name: &str| std::fs::read(dir.join(name)).unwrap();
    let oracle: Oracle = serde_json::from_slice(&read("oracle.json")).unwrap();
    let meta = read("meta.bin");
    let mut baseline = None;
    for name in ["clean", "case", "slash", "bar", "partial-record"] {
        for warm in [false, true] {
            let nodes = read(&format!("{name}.nodes"));
            let channels = read(&format!("{name}.channels"));
            let (input, take) = PreparedInput::read_from_streams(
                Path::new("pattern-review.takm"), nodes.len() + channels.len(), &nodes, &channels, &meta,
                Vec::new(),
            ).unwrap();
            let ctx = egui::Context::default();
            let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
            let (_, rx) = mpsc::channel();
            app.views[0].show(ViewData::build(take), rx, 10, 1.0, 0.0);
            app.views[0].fresh = false;
            let document = app.views[0].edit_document.as_ref().unwrap().clone();
            let id = {
                let mut document = document.lock().unwrap();
                let revision = document.revision();
                document.install_prepared(revision, input).unwrap();
                document.id()
            };
            app.install_remote_marker_session(id, Arc::new(CreationStreams::from_streams(nodes, channels)));
            let index = app.views[0].data.as_ref().unwrap().markers.iter()
                .position(|marker| marker.uid == oracle.uid).unwrap();
            app.views[0].select(index, false);
            app.views[0].range = Some((i64::from(oracle.first), i64::from(oracle.last)));
            app.apply_panel_setting(0, &PanelSetting::Interpolation(FillMethod::PatternBased));
            app.views[0].pb.set_frame(i64::from((oracle.first + oracle.last) / 2), 0.0);
            app.observe(false);
            let mut textures = Textures::default();
            let mut paint = |app: &mut TakViewerApp, label: Option<&str>, time: f64| {
                let size = [1600, 960];
                let out = ctx.run(egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO, egui::vec2(size[0] as f32, size[1] as f32))),
                    time: Some(time), focused: true, ..Default::default()
                }, |ctx| app.frame(ctx));
                textures.set(&out.textures_delta);
                if let Some(label) = label {
                    let primitives = ctx.tessellate(out.shapes, out.pixels_per_point);
                    let image = soft_render::paint(&primitives, &textures, size, out.pixels_per_point, crate::command::headless::CLEAR);
                    let rgba: Vec<_> = image.pixels.iter().flat_map(|pixel| pixel.to_array()).collect();
                    crate::pictures::shot::save_png(&dir.join(format!("{name}-{label}.png")), size[0], size[1], &rgba).unwrap();
                }
                textures.free(&out.textures_delta);
            };
            let capture = !warm && name == "partial-record";
            if capture { paint(&mut app, Some("before"), 0.0); }
            if warm {
                app.marker_ui[0].pattern_painted_file = Some(10);
                let started = Instant::now();
                while app.prepare_pattern(&ctx, 0, &[], true).is_none() {
                    assert!(started.elapsed() < Duration::from_secs(10));
                    std::thread::sleep(Duration::from_millis(2));
                }
            } else {
                app.pattern_cache.clear();
            }
            app.tools_action(&ctx, 0, EditToolsAction::Fill(edit_tools::FillScope::SelectedRange));
            assert!(app.marker_job_running(0), "{name}: {:?}", app.takm_note);
            if capture {
                let started = Instant::now();
                while !settled(&app) {
                    assert!(started.elapsed() < Duration::from_secs(10));
                    paint(&mut app, None, started.elapsed().as_secs_f64());
                    std::thread::sleep(Duration::from_millis(2));
                }
            } else {
                wait_for(&ctx, &mut app, settled);
            }
            let status = &app.takm_note.as_ref().unwrap().0;
            let marker = &app.views[0].data.as_ref().unwrap().markers[app.views[0].primary.unwrap()].name;
            assert_eq!(status, &format!("Pattern Based · {marker} · 점 1501개 채움 · 빈 구간 0개 남음 · 긴 구간 보정으로 오차 추정을 표시하지 않은 구간 1개"));
            let snapshot = document.lock().unwrap().snapshot();
            let samples = &snapshot.track(&oracle.uid).unwrap().samples;
            let view = app.views[0].data.as_ref().unwrap();
            let shown = view.take.trajectories.iter().find(|track| track.uid == oracle.uid).unwrap();
            let mut max_mm: f64 = 0.0;
            let mut bits = Vec::new();
            for (index, expected) in oracle.xyz.iter().enumerate() {
                let frame = oracle.first + index as u32;
                let sample = samples[samples.binary_search_by_key(&frame, |s| s.frame()).unwrap()];
                let xyz = sample.xyz();
                assert!(xyz.iter().all(|x| x.is_finite()));
                assert_eq!(shown.xyz[shown.frames.binary_search(&frame).unwrap()], xyz);
                let delta = (0..3).map(|axis| (f64::from(xyz[axis]) - expected[axis]).powi(2)).sum::<f64>();
                max_mm = max_mm.max(delta.sqrt() * 1000.0);
                bits.push(xyz.map(f32::to_bits));
            }
            assert!(samples.windows(2).all(|pair| pair[0].frame() < pair[1].frame()));
            assert!(max_mm < 0.01, "{name}: {max_mm} mm");
            assert_eq!(baseline.get_or_insert_with(|| bits.clone()), &bits);
            println!("{name} prepared={warm} samples={} max_mm={max_mm:.9} {status}", bits.len());
            if capture {
                paint(&mut app, Some("after"), 1.0);
            }
        }
    }
}

pub(super) fn dirty_prepared_app(ctx: &egui::Context) -> TakViewerApp {
    let mut app = prepared_app(ctx);
    app.views[0].select(0, false);
    let before = app.views[0].edit_document.as_ref().unwrap().lock().unwrap().snapshot();
    let patch = delete_samples(&before, &DeleteRequest {
        selection: app.views[0].edit_selection_state(), range: None, current_frame: 0,
    }).unwrap().patch.unwrap();
    app.commit_marker_edit(0, Arc::new(patch)).unwrap();
    let snapshot = app.views[0].edit_document.as_ref().unwrap().lock().unwrap().snapshot();
    let updated = app.views[0].data.as_ref().unwrap().rebuild_markers(&snapshot).unwrap();
    app.publish_marker_view(0, updated).unwrap();
    app
}

pub(super) fn add_overlay_host(ctx: &egui::Context, app: &mut TakViewerApp) {
    let path = app.views[0].shared_target().unwrap();
    let mut data = (**app.views[0].data.as_ref().unwrap()).clone();
    data.take.path = "host.tak".into();
    let (_, rx) = mpsc::channel();
    app.views[1].show(data, rx, 12, 1.0, 0.0);
    app.views[1].fresh = false;
    app.views[1].fit_pending = false;
    dock::set_editor_layout(&mut app.dock, &dock::EditorLayout::Leaf { slots: vec![0, 1], active: 0 });
    app.start_overlay(ctx, 1, path, false);
    app.poll_overlays(ctx);
    assert_eq!(app.views[0].document_id(), app.views[1].overlay_document_id());
    app.observe(false);
}

#[test]
fn dirty_shared_overlay_last_reference_cancel_and_discard() {
    let ctx = egui::Context::default();
    let mut app = dirty_prepared_app(&ctx);
    add_overlay_host(&ctx, &mut app);
    let document = app.views[0].edit_document.as_ref().unwrap().clone();
    app.close_view(0);
    assert!(app.dirty_prompt.is_none(), "the surviving overlay retains dirty edits");
    assert!(document.lock().unwrap().is_dirty());
    app.observe(true);
    let before = app.history.actions.len();
    app.overlay_off(1);
    assert!(app.dirty_prompt.is_some());
    assert_eq!(app.history.actions.len(), before);
    assert_eq!(app.views[1].path(), Some(Path::new("host.tak")), "the dialog never replaces the displayed host");
    app.cancel_dirty_transition(&ctx);
    assert!(app.views[1].overlays[0].is_some());
    assert!(document.lock().unwrap().is_dirty());
    app.overlay_off(1);
    app.discard_pending_transition(&ctx);
    assert!(app.dirty_prompt.is_none());
    assert!(app.views[1].overlays[0].is_none());
    assert!(!document.lock().unwrap().is_dirty());

}

#[test]
fn dirty_shared_overlay_replacement_and_host_replacement_close_wait_for_choice() {
    let ctx = egui::Context::default();
    for operation in 0..3 {
        let mut app = dirty_prepared_app(&ctx);
        add_overlay_host(&ctx, &mut app);
        app.close_view(0);
        app.observe(true);
        app.hold_loads = true;
        match operation {
            0 => app.start_overlay(&ctx, 1, "next.tak".into(), false),
            1 => app.open_in(&ctx, 1, "next.tak".into()),
            _ => app.close_view(1),
        }
        assert!(app.dirty_prompt.is_some(), "operation={operation}");
        assert!(app.views[1].overlays[0].as_ref().unwrap().marker_dirty());
        app.cancel_dirty_transition(&ctx);
        assert_eq!(app.views[1].path(), Some(Path::new("host.tak")));
        assert!(app.views[1].overlays[0].as_ref().unwrap().marker_dirty());
    }
}

#[test]
fn dirty_shared_overlay_remote_replacement_checks_overlay_even_when_primary_is_shared() {
    let ctx = egui::Context::default();
    let mut app = dirty_prepared_app(&ctx);
    add_overlay_host(&ctx, &mut app);
    app.close_view(0);
    let shared_host = app.views[1].shared_file().unwrap();
    app.views[2].show_shared_file(shared_host, 50, 1.0, 0.0);
    dock::set_editor_layout(&mut app.dock, &dock::EditorLayout::Leaf { slots: vec![1, 2], active: 1 });
    app.observe(false);
    assert!(app.file_has_other_view(1, Path::new("host.tak")));
    app.open_remote_in(&ctx, 1, crate::storage::ssh::RemoteLocation { host: "test.invalid".into(), path: "/next.tak".into() }, false);
    assert!(app.dirty_prompt.is_some());
    assert!(!app.remote.manager.is_busy(), "dirty checking runs before any remote request");
    assert_eq!(app.views[1].path(), Some(Path::new("host.tak")));
    assert!(app.views[1].overlays[0].as_ref().unwrap().marker_dirty());
    app.cancel_dirty_transition(&ctx);
    assert!(app.views[1].overlays[0].as_ref().unwrap().marker_dirty());
}

#[test]
fn dirty_shared_overlay_tab_batch_prompts_each_document_and_cancel_preserves_remaining() {
    let ctx = egui::Context::default();
    let mut app = dirty_prepared_app(&ctx);
    add_overlay_host(&ctx, &mut app);
    app.close_view(0);
    let overlay_doc = app.views[1].overlay_owner().unwrap().edit_document.as_ref().unwrap().clone();
    // Make the host independently dirty using the same prepared marker records.
    let prepared = prepared_app(&ctx);
    app.views[1].edit_document = prepared.views[0].edit_document.clone();
    let before = app.views[1].edit_document.as_ref().unwrap().lock().unwrap().snapshot();
    app.views[1].select(0, false);
    let patch = delete_samples(&before, &DeleteRequest { selection: app.views[1].edit_selection_state(), range: None, current_frame: 0 }).unwrap().patch.unwrap();
    app.views[1].apply_marker_patch(&patch, true).unwrap();
    app.views[1].publish_shared_file();
    let host_doc = app.views[1].edit_document.as_ref().unwrap().clone();
    let tab = app.layout_tabs.active_id().unwrap();
    app.close_layout_tab(tab);
    assert!(app.dirty_prompt.is_some());
    app.discard_pending_transition(&ctx);
    assert!(app.dirty_prompt.is_some(), "one discarded document must not close the other dirty document");
    assert!(!host_doc.lock().unwrap().is_dirty());
    assert!(overlay_doc.lock().unwrap().is_dirty());
    app.cancel_dirty_transition(&ctx);
    assert!(app.layout_tabs.tab(tab).is_some());
    assert!(app.views[1].overlays[0].is_some());
    assert!(overlay_doc.lock().unwrap().is_dirty());
    app.close_layout_tab(tab);
    app.discard_pending_transition(&ctx);
    assert!(app.layout_tabs.tab(tab).is_none());
    assert!(!overlay_doc.lock().unwrap().is_dirty());
}

#[test]
fn inactive_tab_close_is_one_action_and_cancel_restores_original_active_tab() {
    let ctx = egui::Context::default();
    let mut app = dirty_prepared_app(&ctx);
    let dirty_tab = app.layout_tabs.active_id().unwrap();
    let original = next_empty_tab(&mut app);
    app.ensure_open_view(0);
    app.views[0].show(views::sample_data("visible.tak", &["M"]), mpsc::channel().1, 23, 1.0, 0.0);
    app.observe(false);
    let before = app.history.actions.len();
    app.close_layout_tab(dirty_tab);
    assert!(app.dirty_prompt.is_some());
    app.cancel_dirty_transition(&ctx);
    assert_eq!(app.layout_tabs.active_id(), Some(original));
    assert_eq!(app.history.actions.len(), before);
    app.close_layout_tab(dirty_tab);
    app.discard_pending_transition(&ctx);
    assert_eq!(app.layout_tabs.active_id(), Some(original));
    assert_eq!(app.history.actions[before..], ["TabLifecycle"]);
    assert!(app.layout_tabs.tab(dirty_tab).is_none());
    assert_eq!(app.layout_tabs.active_id(), Some(original));
}

/// Real viewer path: unlabel then Ctrl+S, then unlabel and Save in the close prompt.
/// Run with TAK_LOCAL_SAVE_PROBE set to a scratch TAKM copy (for example one on Z:).
#[test]
#[ignore = "needs TAK_LOCAL_SAVE_PROBE pointing to a disposable TAKM copy"]
fn local_unlabel_ctrl_s_and_close_prompt_save_reach_disk() {
    let path = PathBuf::from(std::env::var_os("TAK_LOCAL_SAVE_PROBE").expect("set TAK_LOCAL_SAVE_PROBE to a disposable TAKM copy"));
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.open_in(&ctx, 0, path.clone());
    wait_for_exact_motion(&ctx, &mut app, 0);
    wait_for(&ctx, &mut app, settled);
    for round in 0..2 {
        let before = FileVersion::capture(&path).unwrap();
        app.active = 0;
        app.ssh_probe_unlabel(&ctx).unwrap();
        wait_for(&ctx, &mut app, settled);
        assert!(app.views[0].marker_dirty(), "unlabel did nothing: {:?}", app.takm_note);
        if round == 0 {
            app.save_markers(&ctx, 0, false, false);
        } else {
            app.close_view(0);
            assert!(app.dirty_prompt.is_some());
            app.save_markers(&ctx, 0, false, true);
        }
        wait_for(&ctx, &mut app, |app| !app.marker_saving(0));
        eprintln!("round {round} note: {:?}", app.takm_note);
        assert_ne!(FileVersion::capture(&path).unwrap(), before, "round {round} save left the file unchanged: {:?}", app.takm_note);
        if round == 0 { assert!(!app.views[0].marker_dirty(), "{:?}", app.takm_note); }
        else { assert!(app.views[0].data.is_none(), "close after save: {:?}", app.takm_note); }
    }
}

#[test]
fn saved_deferred_emg_error_reaches_closed_primary_and_overlay_aliases() {
    let ctx = egui::Context::default();
    let mut app = prepared_app(&ctx);
    add_overlay_host(&ctx, &mut app);
    let document = app.views[0].document_id().unwrap();
    let tab = app.layout_tabs.active_id().unwrap();
    app.views[0].data.as_mut().map(|data| Arc::make_mut(data).emg_pending = true);
    app.close_layout_tab(tab);
    assert!(app.dirty_prompt.is_none());
    // A new visible alias receives the save completion while old aliases are closed.
    let shared = app.layout_tabs.closed_items_mut().find_map(|item| {
        let layout_tabs::ClosedItem::Tab(closed) = item else { return None };
        closed.tab.layout.as_mut()?.views[0].shared_file()
    }).unwrap();
    app.ensure_open_view(0);
    app.views[0].show_shared_file(shared, 44, 1.0, 0.0);
    assert_eq!(app.install_saved_deferred_emg(0, document, Err("descriptor refresh failed".into())), Some("descriptor refresh failed".into()));
    let closed = app.layout_tabs.closed_items().find_map(|item| {
        let layout_tabs::ClosedItem::Tab(closed) = item else { return None }; closed.tab.layout.as_ref()
    }).unwrap();
    assert_eq!(closed.views[0].emg_failure.as_deref(), Some("descriptor refresh failed"));
    assert!(closed.views[0].emg_requested);
    assert_eq!(closed.views[1].overlay_owner().unwrap().emg_failure.as_deref(), Some("descriptor refresh failed"));
    assert!(closed.views[1].overlay_owner().unwrap().emg_requested);
}

/// After a marker save the saving view alone reads the EMG, wherever else the file is shown. When
/// that read could not be prepared, every view of the file says so and the save warns.
#[test]
fn after_a_save_the_saving_view_reads_the_emg_and_every_view_hears_of_a_failure() {
    let ctx = egui::Context::default();
    let dir = tak_core::test_support::TempDir::new("save_emg_everywhere");
    let path = dir.join("emg.takm");
    crate::app::tests::hidden_work_write_emg(&path, 0, &[1.0, 2.0]);
    let job = || tak_core::tak::fast_read::read_take_fast(&path, false).unwrap().analog.unwrap().split().1.unwrap();
    let mut app = prepared_app(&ctx);
    app.views[0].analog_rx = None;
    Arc::make_mut(app.views[0].data.as_mut().unwrap()).emg_pending = true;
    add_overlay_host(&ctx, &mut app);
    let document = app.views[0].document_id().unwrap();
    let shared = app.views[0].shared_file().unwrap();
    // Closed alone, closed with its tab, behind another tab, and the saving view in place 2.
    app.views[2].show_shared_file(shared.clone(), 50, 1.0, 0.0);
    dock::add_view(&mut app.dock, 2, dock::NOMINAL_AREA);
    app.close_view(2);
    let active = app.layout_tabs.active_id().unwrap();
    let hidden = next_empty_tab(&mut app);
    app.ensure_open_view(0);
    app.views[0].show_shared_file(shared.clone(), 51, 1.0, 0.0);
    let closed = next_empty_tab(&mut app);
    app.ensure_open_view(3);
    app.views[3].show_shared_file(shared.clone(), 52, 1.0, 0.0);
    app.close_layout_tab(closed);
    app.switch_layout_tab_internal(active);
    app.views[2].show_shared_file(shared, 53, 1.0, 0.0);
    dock::add_view(&mut app.dock, 2, dock::NOMINAL_AREA);
    assert!(app.dirty_prompt.is_none() && app.notice.is_none(), "{:?}", app.notice);

    app.views[0].install_deferred_emg_reader(job());
    assert!(app.views[0].owns_shared_file_work());
    assert_eq!(app.install_saved_deferred_emg(2, document, Ok(Some(job()))), None);
    let everyone = |app: &TakViewerApp, wanted: &dyn Fn(&View) -> bool| -> Vec<bool> {
        let hidden = &app.layout_tabs.tab(hidden).unwrap().layout.as_ref().unwrap().views[0];
        let mut seen: Vec<_> = [&app.views[0], app.views[1].overlay_owner().unwrap(), &app.views[2], hidden].map(wanted).into();
        for item in app.layout_tabs.closed_items() {
            seen.push(match item {
                layout_tabs::ClosedItem::View { view, .. } => wanted(&view.view),
                layout_tabs::ClosedItem::Tab(closed) => wanted(&closed.tab.layout.as_ref().unwrap().views[3]),
                layout_tabs::ClosedItem::Batch { .. } => unreachable!(),
            });
        }
        seen
    };
    assert_eq!(everyone(&app, &View::owns_shared_file_work), [false, false, true, false, false, false]);

    let why = "descriptor refresh failed";
    assert_eq!(app.install_saved_deferred_emg(2, document, Err(why.into())).as_deref(), Some(why));
    assert_eq!(everyone(&app, &|view| view.emg_requested && view.emg_failure.as_deref() == Some(why)), [true; 6]);
    assert_eq!(everyone(&app, &View::owns_shared_file_work), [false; 6], "no reader with old places stays");
    assert_eq!(app.views[1].emg_failure, None, "the file under the laid-over one is another file");
}

#[test]
fn inactive_tab_close_waiting_for_shared_comment_restores_origin_without_a_dialog() {
    let ctx = egui::Context::default();
    let mut app = dirty_prepared_app(&ctx);
    let closing = app.layout_tabs.active_id().unwrap();
    let shared = app.views[0].shared_file().unwrap();
    app.views[0].comments.pending = 1;
    let original = next_empty_tab(&mut app);
    app.ensure_open_view(0);
    app.views[0].show_shared_file(shared, 24, 1.0, 0.0);
    app.observe(false);
    let before = app.history.actions.len();
    app.close_layout_tab(closing);
    assert!(app.dirty_prompt.is_none());
    assert!(app.notice.is_some());
    assert_eq!(app.layout_tabs.active_id(), Some(original));
    assert!(app.tab_close_origin.is_none());
    assert!(app.layout_tabs.tab(closing).is_some());
    assert_eq!(app.history.actions.len(), before);
}

#[test]
fn dirty_shared_overlay_completed_edit_worker_can_undo_and_redo_without_a_primary() {
    let ctx = egui::Context::default();
    let mut app = dirty_prepared_app(&ctx);
    add_overlay_host(&ctx, &mut app);
    let before = app.views[0].edit_document.as_ref().unwrap().lock().unwrap().snapshot();
    let selection = app.views[0].edit_selection_state();
    let patch = delete_samples(&before, &DeleteRequest { selection: selection.clone(), range: Some((1, 1)), current_frame: 1 }).unwrap().patch.unwrap();
    let after = patch.after_snapshot();
    let rebuilt = app.views[0].data.as_ref().unwrap().rebuild_markers(&after).unwrap();
    let (tx, rx) = mpsc::channel();
    app.marker_ui[0].job = Some(MarkerJob::Edit { document: before.document_id(), selection, rx });
    app.close_view(0);
    assert!(app.dirty_prompt.is_none());
    app.observe(true);
    tx.send(Ok(EditDone { patch: Some(patch), view: Some(rebuilt), message: "completed after close".into(), detail: String::new(), live: None, prepared: None, reuse_pattern: None, #[cfg(windows)] source_guard: None })).unwrap_or_else(|_| panic!("edit worker was lost"));
    app.poll_overlay_marker_work(&ctx);
    let session = app.views[1].overlay_owner().unwrap().edit_document.as_ref().unwrap().clone();
    assert_eq!(session.lock().unwrap().revision(), after.revision());
    app.undo_redo(&ctx, false);
    assert_eq!(session.lock().unwrap().revision(), before.revision());
    assert_eq!(app.views[1].path(), Some(Path::new("host.tak")));
    wait_for(&ctx, &mut app, |app| app.overlay_marker_ui.is_empty());
    app.undo_redo(&ctx, true);
    assert_eq!(session.lock().unwrap().revision(), after.revision());
    assert_eq!(app.views[1].path(), Some(Path::new("host.tak")));
}

#[test]
fn dirty_shared_overlay_discard_from_primary_alias_cancels_the_overlay_save_worker() {
    let ctx = egui::Context::default();
    let mut app = dirty_prepared_app(&ctx);
    add_overlay_host(&ctx, &mut app);
    let document = app.views[0].document_id().unwrap();
    let shared = app.views[0].shared_file().unwrap();
    let cancelled = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (_tx, rx) = mpsc::channel();
    app.marker_ui[0].save = Some(SaveJob::Running { request: test_save_request(), document, close_after: false, rx, reserved: None, cancelled: cancelled.clone() });
    app.close_view(0);
    assert!(app.overlay_marker_ui.contains_key(&document));
    app.views[0].show_shared_file(shared, 71, 1.0, 0.0);
    dock::set_editor_layout(&mut app.dock, &dock::EditorLayout::Leaf { slots: vec![0, 1], active: 0 });
    app.request_exit(&ctx);
    assert_eq!(app.dirty_prompt.as_ref().unwrap().slot, 0);
    app.discard_pending_transition(&ctx);
    assert!(cancelled.load(std::sync::atomic::Ordering::Acquire));
    assert!(!app.overlay_marker_ui.contains_key(&document));
    assert!(!app.views[0].marker_dirty());
    assert!(app.exit_approved);
}

#[test]
fn dirty_shared_overlay_worker_handoff_and_failed_save_keep_the_last_reference() {
    let ctx = egui::Context::default();
    let mut app = dirty_prepared_app(&ctx);
    add_overlay_host(&ctx, &mut app);
    let document = app.views[0].document_id().unwrap();
    let (tx, rx) = mpsc::channel();
    app.marker_ui[0].save = Some(SaveJob::Running {
        request: test_save_request(),
        document, close_after: false, rx, reserved: Some("reserved_overlay.takm".into()),
        cancelled: Arc::new(std::sync::atomic::AtomicBool::new(false)),
    });
    app.marker_ui[0].save_started = Some(Instant::now());
    let (_analog_tx, analog_rx) = mpsc::channel();
    let (_emg_tx, emg_rx) = mpsc::channel();
    app.views[0].analog_rx = Some((app.views[0].file_id, analog_rx));
    app.views[0].emg_rx = Some((app.views[0].file_id, emg_rx));
    app.close_view(0);
    assert!(app.dirty_prompt.is_none());
    assert!(!app.marker_ui[0].has_pending_work());
    assert!(app.overlay_marker_ui.get(&document).is_some_and(MarkerUi::has_save));
    assert!(app.save_destination_reserved(Path::new("reserved_overlay.takm")));
    app.overlay_off(1);
    assert!(app.dirty_prompt.as_ref().unwrap().saving);
    let owner = app.views[1].overlay_owner().unwrap();
    assert_eq!(owner.analog_rx.as_ref().unwrap().0, owner.file_id);
    assert_eq!(owner.emg_rx.as_ref().unwrap().0, owner.file_id);
    tx.send(SaveMessage::Done(Err(SaveFailure::Other("overlay write failed".into())))).unwrap_or_else(|_| panic!("save worker was lost"));
    app.poll_overlay_marker_work(&ctx);
    assert!(!app.dirty_prompt.as_ref().unwrap().saving);
    assert!(!app.save_destination_reserved(Path::new("reserved_overlay.takm")));
    assert!(app.views[1].overlays[0].as_ref().unwrap().marker_dirty());
    app.cancel_dirty_transition(&ctx);
    assert!(app.views[1].overlays[0].is_some());
    app.overlay_off(1);
    app.discard_pending_transition(&ctx);
    assert!(app.views[1].overlays[0].is_none());
    assert!(app.overlay_marker_ui.is_empty());
}

#[test]
#[ignore = "needs TAK_OVERLAY_E2E_DIR for scratch output and TAK_SELECTIVE_TEST_FILE"]
fn dirty_shared_overlay_save_actual_file_and_source_stamp() {
    let dir = PathBuf::from(std::env::var_os("TAK_OVERLAY_E2E_DIR").expect("set TAK_OVERLAY_E2E_DIR to a fresh directory"));
    std::fs::create_dir_all(&dir).unwrap();
    let original = tak_core::test_support::recording();
    let source_meta = std::fs::metadata(&original).unwrap();
    let source = tak_core::takm::convert(&original, Some(&dir)).unwrap().out;
    let destination = source.clone();
    let before_save = FileVersion::capture(&source).unwrap();
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.open_in(&ctx, 0, source.clone());
    wait_for_exact_motion(&ctx, &mut app, 0);
    wait_for(&ctx, &mut app, settled);
    let marker = app.views[0].data.as_ref().unwrap().markers.iter().position(|marker| marker.kind != MarkerKind::Unlabeled
        && marker.segments.iter().any(|&(first, last)| first <= 100 && last >= 120)).unwrap();
    let uid = app.views[0].data.as_ref().unwrap().markers[marker].uid;
    app.views[0].select(marker, false);
    app.views[0].range = Some((100, 120));
    app.delete_selected(&ctx, 0);
    wait_for(&ctx, &mut app, settled);
    assert!(app.views[0].marker_dirty());
    let expected = app.views[0].edit_document.as_ref().unwrap().lock().unwrap().snapshot();
    let document = app.views[0].edit_document.as_ref().unwrap().clone();
    let stamp = app.views[0].source_stamp.as_ref().unwrap().clone();
    add_overlay_host(&ctx, &mut app);
    assert!(Arc::ptr_eq(&stamp, app.views[1].overlay_owner().unwrap().source_stamp.as_ref().unwrap()));
    app.close_view(0);
    assert!(app.dirty_prompt.is_none());
    app.overlay_off(1);
    assert!(app.dirty_prompt.is_some());
    app.cancel_dirty_transition(&ctx);
    assert!(document.lock().unwrap().is_dirty());
    assert_eq!(FileVersion::capture(&source).unwrap(), before_save, "Cancel leaves the temporary TAKM untouched");
    app.overlay_off(1);
    app.save_markers(&ctx, 1, false, true);
    wait_for(&ctx, &mut app, |app| app.dirty_prompt.is_none());
    assert!(app.views[1].overlays[0].is_none(), "Save completes the originally requested overlay removal");
    assert!(destination.is_file(), "save failed: {:?}", app.takm_note);
    assert!(!document.lock().unwrap().is_dirty());
    let (prepared, _) = PreparedInput::read_from_path(&destination).unwrap();
    let mut reopened = tak_core::edit::EditDocument::unloaded(destination.clone());
    reopened.install_prepared(reopened.revision(), prepared).unwrap();
    assert_eq!(reopened.snapshot().track(&uid).unwrap().samples, expected.track(&uid).unwrap().samples);
    let actual_stamp = stamp.lock().unwrap().clone().unwrap();
    assert!(TakViewerApp::same_local_path(&actual_stamp.0, &destination));
    let meta = std::fs::metadata(&destination).unwrap();
    assert_eq!(actual_stamp.1, meta.len());
    assert_eq!(actual_stamp.2, meta.modified().ok());
    let after = std::fs::metadata(&original).unwrap();
    assert_eq!(after.len(), source_meta.len());
    assert_eq!(after.modified().ok(), source_meta.modified().ok());
    println!("shared overlay Save/Cancel fixture: {}", destination.display());
}

#[test]
fn shared_hidden_save_progresses_through_exit_prompt_and_returns_to_visible_tab() {
    let ctx = egui::Context::default();
    let mut app = prepared_app(&ctx);
    let source_tab = app.layout_tabs.active_id().unwrap();
    app.views[0].select(0, false);
    let before = app.views[0].edit_document.as_ref().unwrap().lock().unwrap().snapshot();
    let patch = delete_samples(&before, &DeleteRequest {
        selection: app.views[0].edit_selection_state(), range: None, current_frame: 0,
    }).unwrap().patch.unwrap();
    app.views[0].apply_marker_patch(&patch, true).unwrap();
    let snapshot = app.views[0].edit_document.as_ref().unwrap().lock().unwrap().snapshot();
    let updated = app.views[0].data.as_ref().unwrap().rebuild_markers(&snapshot).unwrap();
    app.views[0].publish_edited_view(updated).unwrap();
    let document = snapshot.document_id();
    let shared = app.views[0].shared_file().unwrap();
    let (tx, rx) = mpsc::channel();
    app.marker_ui[0].save = Some(SaveJob::Running {
        request: test_save_request(),
        document, close_after: false, rx, reserved: None,
        cancelled: Arc::new(std::sync::atomic::AtomicBool::new(false)),
    });
    app.marker_ui[0].save_started = Some(Instant::now());
    let visible_tab = next_empty_tab(&mut app);
    app.ensure_open_view(0);
    app.views[0].show_shared_file(shared, 11, 1.0, 0.0);
    app.refresh_marker_ui(0);
    app.request_exit(&ctx);
    assert!(app.dirty_prompt.as_ref().unwrap().saving);
    assert!(matches!(app.dirty_prompt.as_ref().unwrap().transition, PendingTransition::Exit));
    app.poll_hidden_marker_work(&ctx);
    assert_eq!(app.layout_tabs.active_id(), Some(visible_tab));
    assert!(app.dirty_prompt.as_ref().unwrap().saving, "an incomplete worker must keep the original exit prompt");
    assert!(!app.exit_approved);
    assert!(app.layout_tabs.tab(source_tab).unwrap().layout.as_ref().unwrap().marker_ui[0].has_save());

    let destination = std::env::temp_dir().join(format!("hidden_save_result_{}_{}.takm", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    let mut saved_view = app.views[0].data.as_ref().unwrap().rebuild_markers(&snapshot).unwrap();
    saved_view.take.path = destination.clone();
    tx.send(SaveMessage::Done(Ok(Saved { rescue: None, progress: None,
        destination: destination.clone(), fixed_len: 0,
            version: Some(FileVersion::capture(&destination).unwrap()),
        snapshot, view: saved_view,
        comments: views::CommentsLoad { target: Ok(destination.clone()), parsed: None, label: None },
        source_stamp: (destination.clone(), 0, None),
        deferred_emg: Ok(None),
    }))).unwrap_or_else(|_| panic!("hidden save receiver disappeared"));
    app.poll_hidden_marker_work(&ctx);
    assert_eq!(app.layout_tabs.active_id(), Some(visible_tab));
    assert_eq!(app.views[0].path(), Some(destination.as_path()));
    assert!(!app.views[0].marker_dirty());
    assert!(!app.marker_saving(0));
    assert!(app.exit_approved, "the original exit transition completes after returning to its tab");
    assert!(app.dirty_prompt.is_none());
}

#[test]
fn shared_save_waits_for_sibling_analog_in_active_hidden_primary_and_overlay_owners() {
    for hidden in [false, true] {
        for overlay in [false, true] {
            let ctx = egui::Context::default();
            let mut app = prepared_app(&ctx);
            Arc::get_mut(app.views[0].data.as_mut().unwrap()).unwrap().emg_pending = true;
            let target = app.views[0].data.as_ref().unwrap().analog_target();
            let (tx, rx) = mpsc::channel();
            app.views[0].emg_rx = Some((app.views[0].file_id, rx));
            app.views[0].emg_requested = true;
            let shared = app.views[0].shared_file().unwrap();
            if overlay {
                dock::add_view(&mut app.dock, 1, dock::NOMINAL_AREA);
                let (_tx, rx) = mpsc::channel();
                app.views[1].show(views::sample_data("carrier.tak", &["M"]), rx, 12, 1.0, 0.0);
                app.views[1].start_shared_overlay(0, "labeling.tak".into(), shared.clone(), false);
                let (_, result, _) = app.views[1].poll_overlay().unwrap();
                app.views[1].overlays[0] = Some(result.unwrap());
                let mut source = std::mem::take(&mut app.views[0]);
                assert!(source.transfer_primary_work_to_overlay(&mut app.views[1]));
                drop_later(source.clear());
            }
            let slot = if hidden { next_empty_tab(&mut app); 0 } else { 2 };
            app.ensure_open_view(slot);
            if !app.open_views().contains(&slot) { dock::add_view(&mut app.dock, slot as u8, dock::NOMINAL_AREA); }
            app.views[slot].show_shared_file(shared, 13, 1.0, 0.0);
            app.refresh_marker_ui(slot);
            assert!(!app.views[slot].analog_work_pending(), "the save view owns no analog worker");
            assert!(!app.views[slot].data.as_ref().unwrap().analog_pending, "only deferred EMG is running");
            let snapshot = app.views[slot].edit_document.as_ref().unwrap().lock().unwrap().snapshot();
            app.marker_ui[slot].save = Some(SaveJob::Waiting(SaveIntent { request: test_save_request(), snapshot, target_check: None, destination: None, choice: None, close_after: false }));
            app.comments.writer_start = None;
            app.comments.writer_start_error = Some("passed analog barrier".into());
            app.poll_marker_saves(&ctx);
            assert!(matches!(app.marker_ui[slot].save, Some(SaveJob::Waiting(_))), "hidden={hidden}, overlay={overlay}");
            tx.send(views::LoadMsg::Analog(Ok(tak_core::view_data::AnalogPart::prepare_selected(
                vec![], None, &target, vec![], false,
            )), 1.0)).unwrap();
            let deadline = Instant::now() + Duration::from_secs(2);
            while app.document_analog_work_pending(slot) {
                for view in &mut app.views { view.poll_analog(); view.poll_overlay_file_work_gated(&ctx, |_| false); }
                app.poll_hidden_file_work(&ctx);
                assert!(Instant::now() < deadline, "hidden={hidden}, overlay={overlay}");
                std::thread::yield_now();
            }
            app.poll_marker_saves(&ctx);
            assert!(app.marker_ui[slot].save.is_none(), "the save proceeds after analog completes: hidden={hidden}, overlay={overlay}, registration={}, pending={}, note={:?}", app.comments.writer_start.is_some(), app.document_analog_work_pending(slot), app.takm_note);
            assert!(app.takm_note.as_ref().unwrap().0.contains("passed analog barrier"));
        }
    }
}

#[test]
#[ignore = "needs TAK_SAVE_EMG_E2E_SOURCE with deferred EMG and fresh TAK_SAVE_EMG_E2E_DIR"]
fn real_takm_overwrite_refreshes_shared_deferred_emg_without_loading_samples() {
    let original = PathBuf::from(std::env::var_os("TAK_SAVE_EMG_E2E_SOURCE").expect("set TAK_SAVE_EMG_E2E_SOURCE"));
    let dir = PathBuf::from(std::env::var_os("TAK_SAVE_EMG_E2E_DIR").expect("set a fresh TAK_SAVE_EMG_E2E_DIR"));
    assert!(!dir.exists() || std::fs::read_dir(&dir).unwrap().next().is_none(), "use a fresh output directory");
    let source_before = std::fs::metadata(&original).unwrap();
    let converted = tak_core::takm::convert(&original, Some(&dir)).unwrap();
    let output = converted.out;
    let old_fixed = tak_core::takm::read_index_path(&output).unwrap().fixed_len;
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.open_in(&ctx, 0, output.clone());
    wait_for(&ctx, &mut app, |app| app.views[0].data.is_some() && !app.views[0].file_work_pending());
    let source_tab = app.layout_tabs.active_id().unwrap();
    let nonplate: Vec<_> = app.views[0].data.as_ref().unwrap().devices.iter().enumerate()
        .filter_map(|(index, device)| device.plate.is_none().then_some(index)).collect();
    assert!(!nonplate.is_empty());
    let deferred_empty = |view: &View| view.data.as_ref().is_some_and(|data| data.emg_pending
        && nonplate.iter().all(|&device| data.take.analog[device].channels.iter().all(|channel| channel.values.is_empty())));
    assert!(deferred_empty(&app.views[0]), "EMG must remain deferred at open");
    let shared = app.views[0].shared_file().unwrap();
    let saving_tab = next_empty_tab(&mut app);
    app.ensure_open_view(0);
    app.views[0].show_shared_file(shared, app.next_file_id + 1, 1.0, 0.0);
    app.next_file_id += 1;
    app.refresh_marker_ui(0);
    let marker = app.views[0].data.as_ref().unwrap().markers.iter().position(|marker| marker.n_samples > 100).unwrap();
    app.views[0].select(marker, false);
    app.views[0].range = Some((app.views[0].pb.first, app.views[0].pb.last));
    app.delete_selected(&ctx, 0);
    wait_for(&ctx, &mut app, settled);
    assert!(app.views[0].marker_dirty());
    app.save_markers(&ctx, 0, false, false);
    wait_for(&ctx, &mut app, |app| !app.marker_saving(0));
    assert!(!app.views[0].marker_dirty(), "save failed: {:?}", app.takm_note);
    assert!(app.views[0].emg_failure.is_none(), "deferred metadata refresh failed: {:?}", app.views[0].emg_failure);
    assert!(deferred_empty(&app.views[0]), "save must refresh descriptors without loading EMG samples");
    assert!(tak_core::takm::read_index_path(&output).unwrap().fixed_len < old_fixed,
        "the overwritten file must actually relocate/shrink its streams");
    let expected = tak_core::tak::read_take(&output).unwrap();
    assert!(nonplate.iter().any(|&device| expected.analog[device].channels.iter().any(|channel| !channel.values.is_empty())));
    app.switch_layout_tab_internal(source_tab);
    assert!(deferred_empty(&app.views[0]));
    app.views[0].graph.request_emg = true;
    app.views[0].request_emg(&ctx);
    wait_for(&ctx, &mut app, |app| app.views[0].data.as_ref().is_some_and(|data| !data.emg_pending)
        || app.views[0].emg_failure.is_some());
    assert!(app.views[0].emg_failure.is_none(), "old deferred offsets were used: {:?}", app.views[0].emg_failure);
    let actual = app.views[0].data.as_ref().unwrap();
    assert!(!actual.emg_pending);
    for &device in &nonplate {
        assert_eq!(actual.take.analog[device].channels.len(), expected.analog[device].channels.len());
        for (actual, expected) in actual.take.analog[device].channels.iter().zip(&expected.analog[device].channels) {
            assert_eq!(actual.frames, expected.frames);
            assert_eq!(actual.values.iter().map(|value| value.to_bits()).collect::<Vec<_>>(), expected.values.iter().map(|value| value.to_bits()).collect::<Vec<_>>());
        }
    }
    let hidden = &app.layout_tabs.tab(saving_tab).unwrap().layout.as_ref().unwrap().views[0];
    assert!(Arc::ptr_eq(app.views[0].data.as_ref().unwrap(), hidden.data.as_ref().unwrap()));
    let source_after = std::fs::metadata(&original).unwrap();
    assert_eq!((source_before.len(), source_before.modified().unwrap()), (source_after.len(), source_after.modified().unwrap()));
    println!("post-save deferred EMG fixture: {}", output.display());
}

#[test]
fn shared_documents_block_parallel_workers_but_allow_their_own_save_path() {
    let ctx = egui::Context::default();
    let mut app = labeling_app(&ctx);
    let shared = app.views[0].shared_file().unwrap();
    app.views[1].show_shared_file(shared, 11, 1.0, 0.0);
    dock::add_view(&mut app.dock, 1, dock::NOMINAL_AREA);
    assert!(!app.save_destination_open_elsewhere(0, Path::new("labeling.tak")),
        "another view of the same document is the same save destination");
    let document = app.views[0].edit_document.as_ref().unwrap().lock().unwrap();
    let (id, revision) = (document.id(), document.revision());
    drop(document);
    let (_job_tx, job_rx) = mpsc::channel();
    app.marker_ui[0].job = Some(MarkerJob::Refresh { document: id, revision, rx: job_rx });
    assert!(app.marker_job_running(1));
    assert!(!app.quick_label_available(&ctx, 1));
    app.refresh_marker_ui(1);
    assert!(app.marker_ui[1].labeling.blocked_reason.is_some());
    app.marker_ui[0].job = None;
    let (_save_tx, save_rx) = mpsc::channel();
    app.marker_ui[0].save = Some(SaveJob::Running {
        request: test_save_request(),
        document: id, close_after: false, rx: save_rx, reserved: None,
        cancelled: Arc::new(std::sync::atomic::AtomicBool::new(false)),
    });
    assert!(app.marker_saving(1));
    assert!(app.quick_label_available(&ctx, 1), "a local save owns a snapshot, not the editor");
    app.marker_ui[0].save = None;
    let (_tx, rx) = mpsc::channel();
    app.views[2].show(labeling_data("labeling.tak"), rx, 12, 1.0, 0.0);
    dock::add_view(&mut app.dock, 2, dock::NOMINAL_AREA);
    assert!(!app.views[0].shares_document(&app.views[2]));
    assert!(app.save_destination_open_elsewhere(0, Path::new("labeling.tak")),
        "an independently loaded document must still block replacement");
    assert!(!app.marker_job_running(2));
    assert!(!app.marker_saving(2));
}

#[test]
fn transferring_marker_workers_keeps_receiver_settings_and_rebinds_poll_identity() {
    let mut source = MarkerUi::default();
    let mut target = MarkerUi::default();
    target.labeling.fragment = false;
    target.tools.max_gap = "17".into();
    let document = tak_core::edit::EditDocument::unloaded("move.tak".into());
    let (_tx, rx) = mpsc::channel();
    source.job = Some(MarkerJob::Refresh { document: document.id(), revision: document.revision(), rx });
    assert!(source.transfer_work_to(&mut target, 81));
    assert!(!source.has_pending_work());
    assert!(target.has_marker_job());
    assert_eq!(target.file_id, 81);
    assert!(!target.labeling.fragment);
    assert_eq!(target.tools.max_gap, "17");
    assert!(target.detached_job_selection);
}

#[test]
fn merged_panel_selection_keeps_click_order_primary_and_armed_label() {
    let ctx = egui::Context::default();
    let mut app = labeling_app(&ctx);
    let choose = |app: &mut TakViewerApp, index: usize, additive| {
        let marker = &app.views[0].data.as_ref().unwrap().markers[index];
        let action = LabelingAction::SelectLabel {
            key: marker.parent.zip(marker.slot).map(|(parent, slot)| LabelKey { parent, slot }),
            track_uid: Some(marker.uid), additive,
        };
        app.labeling_action(&ctx, 0, action);
        app.observe(true);
    };
    choose(&mut app, 1, false);
    let armed = app.views[0].armed_label;
    choose(&mut app, 0, true);
    assert_eq!(app.views[0].ordered_selection(), [1, 0]);
    assert_eq!(app.views[0].primary, Some(0), "last click is the Pattern target");
    assert_eq!(app.views[0].armed_label, armed, "modifier selection keeps the QuickLabel target");
    choose(&mut app, 0, true);
    assert_eq!(app.views[0].ordered_selection(), [1]);
    assert_eq!(app.views[0].primary, Some(1));
}

#[test]
fn labeling_modifier_range_keeps_quicklabel_target_and_is_one_selection_action() {
    let ctx = egui::Context::default();
    let mut app = labeling_app(&ctx);
    let order = app.marker_ui[0].labeling.track_order(MarkerList::Named);
    let row = app.marker_ui[0].labeling.groups.iter().flat_map(|g| &g.labels).find(|row| row.track_uid == Some(order[0])).unwrap();
    app.labeling_action(&ctx, 0, LabelingAction::SelectLabel { key: row.key, track_uid: row.track_uid, additive: false });
    app.observe(true);
    let armed = app.views[0].armed_label;
    let revision = app.views[0].edit_document.as_ref().unwrap().lock().unwrap().revision();
    let count = app.history.actions.len();
    app.labeling_action(&ctx, 0, LabelingAction::SelectTracks { list: MarkerList::Named, uid: order.last().copied(), gesture: SelectionGesture::Range { additive: false } });
    app.observe(true);
    assert_eq!(app.history.actions.len(), count + 1, "one range gesture is one action");
    assert_eq!(app.views[0].selected.len(), order.len());
    let primary = app.views[0].primary.unwrap();
    assert_eq!(app.views[0].data.as_ref().unwrap().markers[primary].uid, *order.last().unwrap());
    assert_eq!(app.views[0].armed_label, armed, "modifier selection never arms a new label");
    assert_eq!(app.views[0].edit_document.as_ref().unwrap().lock().unwrap().revision(), revision, "selection never applies labeling");
}

#[test]
fn intervening_3d_clicks_end_ctrl_shift_range_even_if_the_selected_set_returns() {
    let ctx = egui::Context::default();
    let mut app = labeling_app(&ctx);
    let named = app.marker_ui[0].labeling.track_order(MarkerList::Named);
    app.labeling_action(&ctx, 0, LabelingAction::SelectTracks { list: MarkerList::Named, uid: Some(named[0]), gesture: SelectionGesture::Plain });
    app.labeling_action(&ctx, 0, LabelingAction::SelectTracks { list: MarkerList::Named, uid: Some(named[2]), gesture: SelectionGesture::Range { additive: true } });
    let unlabeled = app.marker_ui[0].labeling.track_order(MarkerList::Unlabeled)[0];
    let index = app.views[0].data.as_ref().unwrap().markers.iter().position(|m| m.uid == unlabeled).unwrap();
    app.views[0].select(index, true);
    app.views[0].select(index, true);
    app.labeling_action(&ctx, 0, LabelingAction::SelectTracks { list: MarkerList::Named, uid: Some(named[1]), gesture: SelectionGesture::Range { additive: true } });
    assert_eq!(app.views[0].selected.len(), named.len(), "previous completed range is now part of the union baseline");
    let primary = app.views[0].primary.unwrap();
    assert_eq!(app.views[0].data.as_ref().unwrap().markers[primary].uid, named[1]);
}

#[test]
fn labeling_select_all_is_scoped_to_its_list_and_keeps_only_an_included_primary() {
    let ctx = egui::Context::default();
    let mut app = labeling_app(&ctx);
    let named = app.marker_ui[0].labeling.track_order(MarkerList::Named);
    let unlabeled = app.marker_ui[0].labeling.track_order(MarkerList::Unlabeled);
    assert_eq!(unlabeled.len(), 1);
    let select = |app: &mut TakViewerApp, list, uid, gesture| {
        app.labeling_action(&ctx, 0, LabelingAction::SelectTracks { list, uid: Some(uid), gesture });
        app.observe(true);
    };
    select(&mut app, MarkerList::Named, named[1], SelectionGesture::Plain);
    select(&mut app, MarkerList::Unlabeled, unlabeled[0], SelectionGesture::Toggle);
    assert_eq!(app.views[0].labels.list_selection[0].anchor, Some(named[1]));
    assert_eq!(app.views[0].labels.list_selection[1].anchor, Some(unlabeled[0]));
    select(&mut app, MarkerList::Named, named[2], SelectionGesture::Range { additive: false });
    assert_eq!(app.views[0].selected.len(), 2);
    app.labeling_select_all(&ctx, 0, MarkerList::Named);
    let primary_uid = |app: &TakViewerApp| app.views[0].primary.map(|i| app.views[0].data.as_ref().unwrap().markers[i].uid);
    assert_eq!(primary_uid(&app), Some(named[2]), "included primary stays Pattern target");
    assert_eq!(app.views[0].selected.len(), named.len());
    app.labeling_select_all(&ctx, 0, MarkerList::Unlabeled);
    assert_eq!(primary_uid(&app), Some(unlabeled[0]));
    assert_eq!(app.views[0].selected.len(), unlabeled.len());
    app.labeling_select_all(&ctx, 0, MarkerList::Named);
    assert_eq!(primary_uid(&app), Some(named[0]), "primary outside this list falls back to its first row");
}

#[test]
fn labeling_multiselect_excludes_tracks_empty_throughout_the_take_without_changing_plain_click() {
    let ctx = egui::Context::default();
    let mut app = labeling_app(&ctx);
    let empty = app.marker_ui[0].labeling.track_order(MarkerList::Named)[0];
    let data = app.views[0].data.as_mut().unwrap();
    let data = std::sync::Arc::make_mut(data);
    let index = data.markers.iter().position(|m| m.uid == empty).unwrap();
    data.markers[index].n_samples = 0;
    app.refresh_marker_ui(0);
    let row = app.marker_ui[0].labeling.groups.iter().flat_map(|g| &g.labels).find(|row| row.track_uid == Some(empty)).unwrap();
    let key = row.key;
    assert!(!row.has_samples);
    app.labeling_action(&ctx, 0, LabelingAction::SelectLabel { key, track_uid: Some(empty), additive: false });
    assert_eq!(app.views[0].primary, Some(index), "plain click retains its established behavior");
    assert_eq!(app.views[0].armed_label, key);
    app.labeling_select_all(&ctx, 0, MarkerList::Named);
    assert!(!app.views[0].selected.contains(&index));
    let before = app.views[0].selection();
    app.labeling_action(&ctx, 0, LabelingAction::SelectTracks { list: MarkerList::Named, uid: Some(empty), gesture: SelectionGesture::Toggle });
    assert_eq!(app.views[0].selection(), before);
}

#[test]
fn merged_panel_folds_are_one_action_and_survive_a_reordered_view_rebuild() {
    let ctx = egui::Context::default();
    let mut app = labeling_app(&ctx);
    app.labeling_action(&ctx, 0, LabelingAction::ToggleGroup(0));
    assert!(app.views[0].labels.collapsed.contains(&0));
    assert!(app.marker_ui[0].labeling.groups[0].collapsed);
    assert_eq!(app.history.actions.len(), 1, "one shared fold action");
    app.labeling_action(&ctx, 0, LabelingAction::SetFilter("Extra".into()));
    app.refresh_marker_ui(0);
    app.observe(true);
    assert_eq!(app.history.actions.len(), 1, "search is not an action");
    let revision = app.views[0].edit_document.as_ref().unwrap().lock().unwrap().revision();
    let mut rebuilt = labeling_data("labeling.tak");
    rebuilt.groups.swap(0, 1);
    for (group, entry) in rebuilt.groups.iter().enumerate() {
        for &index in &entry.members { rebuilt.markers[index].group = group; }
    }
    rebuilt.edit_revision = Some(revision);
    app.views[0].edit_refresh = Some(revision);
    app.views[0].publish_edited_view(rebuilt).unwrap();
    app.refresh_marker_ui(0);
    app.observe(true);
    assert!(app.views[0].labels.collapsed.contains(&1));
    assert!(!app.views[0].labels.collapsed.contains(&0));
    assert_eq!(app.history.actions.len(), 1, "automatic reordering is not another fold action");
    assert_eq!(app.views[0].labels.filter, "Extra");
    assert!(app.marker_ui[0].labeling.groups[1].collapsed);
}

#[test]
fn pane1214_last_arrow_probe33() {
    let ctx = egui::Context::default();
    let mut app = labeling_app(&ctx);
    for (action, expected) in [
        (LabelingAction::SetBackward(false), (false, true)),
        (LabelingAction::SetForward(false), (true, false)),
        (LabelingAction::SetBackward(false), (false, true)),
        (LabelingAction::SetForward(false), (true, false)),
        (LabelingAction::SetBackward(true), (true, false)),
        (LabelingAction::SetForward(true), (true, true)),
    ] {
        app.labeling_action(&ctx, 0, action);
        let state = &app.marker_ui[0].labeling;
        assert_eq!((state.backward, state.forward), expected);
    }
}

#[test]
fn hidden_armed_label_enters_filtered_results_at_each_end_and_increments_to_first() {
    let ctx = egui::Context::default();
    let mut app = labeling_app(&ctx);
    let keys: Vec<_> = app.marker_ui[0].labeling.groups.iter().flat_map(|g| &g.labels).filter_map(|row| row.key).collect();
    let hidden = keys[2];
    let hidden_group = app.marker_ui[0].labeling.groups[1].id;
    app.views[0].labels.collapsed.insert(hidden_group as usize);
    for forward in [true, false] {
        app.views[0].armed_label = Some(hidden);
        let _ = ctx.run(egui::RawInput {
            events: vec![egui::Event::Key {
                key: if forward { Key::S } else { Key::A }, physical_key: None,
                pressed: true, repeat: false, modifiers: Modifiers::NONE,
            }],
            ..Default::default()
        }, |ctx| app.marker_keys(ctx));
        assert_eq!(app.views[0].armed_label, Some(keys[if forward { 0 } else { 1 }]));
    }
    let ui = &mut app.marker_ui[0].labeling;
    ui.asset_filter = None;
    ui.filter = "B".into();
    assert_eq!(increment_order(ui, hidden, None), [hidden, keys[1]]);
    assert_eq!(tak_core::edit::label::next_label_in_order(&increment_order(ui, hidden, None), hidden).unwrap(), Some(keys[1]));
    ui.filter = "no match".into();
    assert_eq!(tak_core::edit::label::next_label_in_order(&increment_order(ui, hidden, None), hidden).unwrap(), None);
}

#[test]
fn declaration_only_group_fold_survives_first_track_appearance_and_disappearance() {
    let ctx = egui::Context::default();
    let make = |actual: bool| {
        let mut take = views::sample_take("declarations.tak", &["Unlabeled 1"]);
        take.label_groups.push(tak_core::tak::LabelGroup {
            uid: [7; 16], name: "Labels".into(), labels: vec![("A".into(), 1), ("B".into(), 2)], member_rgb: vec![],
        });
        if actual {
            let mut track = take.trajectories[0].clone();
            track.uid = [2; 16]; track.name = "A".into(); track.kind = MarkerKind::OtherParent;
            track.parent_uid = Some([7; 16]); track.slot = Some(1);
            take.trajectories.push(track);
        }
        tak_core::view_data::ViewData::build(take)
    };
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    let (_tx, rx) = mpsc::channel();
    app.views[0].show(make(false), rx, 10, 1.0, 0.0);
    app.views[0].fresh = false;
    app.views[0].fit_pending = false;
    app.refresh_marker_ui(0);
    app.observe(false);
    let id = app.marker_ui[0].labeling.groups[0].id;
    assert_eq!(app.marker_ui[0].labeling.groups.len(), 1);
    assert_eq!(app.marker_ui[0].labeling.groups[0].labels.len(), 2);
    app.labeling_action(&ctx, 0, LabelingAction::ToggleGroup(id));
    assert_eq!(app.history.actions.len(), 1);
    for actual in [true, false, true] {
        let revision = app.views[0].edit_document.as_ref().unwrap().lock().unwrap().revision();
        let mut rebuilt = make(actual);
        rebuilt.edit_revision = Some(revision);
        app.views[0].edit_refresh = Some(revision);
        app.views[0].publish_edited_view(rebuilt).unwrap();
        app.refresh_marker_ui(0);
        app.observe(true);
        assert_eq!(app.history.actions.len(), 1, "appearance/disappearance adds no folding action");
        assert_eq!(app.marker_ui[0].labeling.groups.len(), 1);
        assert!(app.marker_ui[0].labeling.groups[0].collapsed);
    }
}

#[test]
fn missing_primary_declarations_stay_out_of_the_assets_extra_marker_group() {
    let ctx = egui::Context::default();
    let mut take = views::sample_take("extra_only.tak", &["Extra"]);
    take.assets.push(tak_core::tak::SkeletonAsset {
        uid: [7; 16], name: "Asset".into(), markerset_name: None,
        model: Some(tak_core::tak::SkeletonModel { inventory: vec![], serialization_version: 1, template_code: 1, joints: vec![],
            constraints: vec![tak_core::tak::Constraint { joint_id: 0, slot_raw: 1, slot: 1, name: "Primary".into(), local: [0.0; 3], enabled: true, primary: true }] }),
        slot_comparison_model: None,
        sticks: vec![], marker_colors: vec![],
    });
    let track = &mut take.trajectories[0];
    track.kind = MarkerKind::SkeletonExtra; track.asset_uid = Some([7; 16]);
    track.parent_uid = Some([7; 16]); track.slot = Some(-1);
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    let (_tx, rx) = mpsc::channel();
    app.views[0].show(tak_core::view_data::ViewData::build(take), rx, 10, 1.0, 0.0);
    app.refresh_marker_ui(0);
    let groups = &app.marker_ui[0].labeling.groups;
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].labels.iter().map(|row| row.name.as_str()).collect::<Vec<_>>(), ["Primary"]);
    assert_eq!(groups[1].labels.iter().map(|row| row.name.as_str()).collect::<Vec<_>>(), ["Extra"]);
    assert!(groups[1].title.ends_with("Extra Markers"));
}

fn order_take(path: &str, asset: Option<&str>, id: u8, local: &str, shared_a: &str, shared_b: &str) -> tak_core::tak::Take {
    let mut take = views::sample_take(path, &["A", "B", "C7", "D", "E", "F", "T10", shared_b, "LG-A", "LG-B", "Other"]);
    let constraint = |name: &str, slot: i32| tak_core::tak::Constraint {
        joint_id: 0, slot_raw: slot as u32, slot, name: name.into(), local: [0.0; 3], enabled: true, primary: true,
    };
    let uid = [id; 16];
    let label_parent = [20; 16];
    take.assets.push(tak_core::tak::SkeletonAsset {
        uid, name: format!("Asset {id}"), markerset_name: asset.map(str::to_owned),
        model: Some(tak_core::tak::SkeletonModel { inventory: vec![], serialization_version: 1, template_code: 1, joints: vec![],
            constraints: vec![
                constraint("A", 1), constraint("B", 2), constraint("C7", 3), constraint("D", 4),
                constraint("E", 5), constraint("F", 6), constraint("T10", 7),
                constraint(local, -1), constraint(shared_a, -2),
            ] }),
        slot_comparison_model: None,
        sticks: vec![], marker_colors: vec![],
    });
    take.label_groups.push(tak_core::tak::LabelGroup {
        uid: label_parent, name: "Custom".into(),
        labels: vec![("LG-A".into(), 1), ("LG-B".into(), 2)], member_rgb: vec![],
    });
    for (index, track) in take.trajectories.iter_mut().enumerate() {
        let (kind, parent, slot) = match index {
            0..=6 => (MarkerKind::Template, uid, index as i32 + 1),
            7 => (MarkerKind::SkeletonExtra, uid, -3),
            8..=9 => (MarkerKind::OtherParent, label_parent, index as i32 - 7),
            _ => (MarkerKind::OtherParent, [21; 16], 1),
        };
        track.kind = kind;
        track.asset_uid = (parent == uid).then_some(uid);
        track.parent_uid = Some(parent);
        track.slot = Some(slot);
    }
    take
}

// live2 §1. Extra slots interleave with template slots, including trackless names.
#[test]
fn live2_definition_reset_interleaves_scopes() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    let mut take = order_take("order.tak", None, 11, "Local", "A2", "B2");
    take.assets[0].model.as_mut().unwrap().inventory = vec![3, -1, 1, 2, -2, 4, 5, 6, 7];
    app.settings.marker_orders.insert("set:Asset 11".into(), vec!["A".into()]);
    show_order_take(&mut app, 0, take);
    let slots = |app: &TakViewerApp| visible_labels(&app.marker_ui[0].labeling)
        .into_iter().filter(|k| k.parent == [11; 16]).map(|k| k.slot).collect::<Vec<_>>();
    assert_eq!(slots(&app), [1, -1, 3, 2, -2, 4, 5, 6, 7, -3]);
    app.labeling_action(&ctx, 0, LabelingAction::SortColumn(None));
    assert_eq!(slots(&app), [3, -1, 1, 2, -2, 4, 5, 6, 7, -3]);
    assert_eq!(app.settings.marker_orders.len(), 1);
}

#[test]
fn conventional_columns_migrate_move_and_reset() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.settings = ron::from_str(r#"(marker_orders: {"set:Conventional Full Body (39)": ["T10","RBAK","CLAV","C7"]})"#).unwrap();
    app.settings.migrate();
    let [left, right] = marker_order::SIDES;
    assert_eq!(app.settings.marker_orders[left], ["T10","RBAK","C7"]);
    assert_eq!(app.settings.marker_orders[right], ["CLAV"]);
    let mut take = order_take("order.takm", Some("Conventional Full Body (39)"), 11, "Local", "RExtra", "B2");
    take.assets[0].model.as_mut().unwrap().inventory = vec![1,2,3,4,5,6,7,-1,-2];
    show_order_take(&mut app, 0, take);
    let parent = [11;16];
    let drag = |app: &mut TakViewerApp, name: &str, side, before: Option<&str>| {
        app.labeling_action(&ctx, 0, LabelingAction::MoveColumn {
            parent, name: name.into(), side, before: before.map(str::to_owned),
        });
        app.refresh_marker_ui(0);
    };
    drag(&mut app, "C7", 1, Some("RExtra"));
    assert_eq!(app.settings.marker_orders[right], ["CLAV","C7","RExtra"]);
    assert!(app.settings.marker_orders[left].contains(&"RBAK".to_owned()));
    drag(&mut app, "RExtra", 0, None);
    assert_eq!(app.settings.marker_orders[left].last().unwrap(), "RExtra");
    drag(&mut app, "Local", 0, Some("T10"));
    let mut copy: Settings = ron::from_str(&ron::to_string(&app.settings).unwrap()).unwrap();
    copy.migrate();
    assert_eq!(copy.marker_orders, app.settings.marker_orders);
    let pane = &mut app.marker_ui[0].labeling;
    pane.filter = "nonsense".into();
    pane.coverage_sort = [Some(true), None];
    let slots = pane.conventional_slots(parent).unwrap();
    let inventory = [1,2,3,4,5,6,7,-1,-2];
    assert_eq!(markersets::display_slots(pane, parent, &inventory).as_ref(), &[-1,7,1,2,4,5,6,-2,3]);
    assert_eq!(markersets::display_slots(pane, [99;16], &inventory).as_ref(), &inventory);
    assert_eq!(slots[0], -1);
    assert_eq!(slots.last(), Some(&3));
    crate::app::edit::scene_menu::check_columns(pane, app.views[0].data.as_ref().unwrap(), &slots);
    app.labeling_action(&ctx, 0, LabelingAction::UseFileOrder);
    assert!(!app.settings.marker_orders.contains_key(left));
    assert!(!app.settings.marker_orders.contains_key(right));
}

#[test]
fn use_file_order_restores_conventional_layout() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    let take = order_take("order.takm", Some("Conventional Full Body (39)"), 11, "Local", "A2", "B2");
    app.settings.marker_orders.insert("set:Conventional Full Body (39)".into(), vec!["T10".into()]);
    show_order_take(&mut app, 0, take);
    let slots = |app: &TakViewerApp| visible_labels(&app.marker_ui[0].labeling)
        .into_iter().filter(|k| k.parent == [11; 16]).map(|k| k.slot).collect::<Vec<_>>();
    assert_eq!(slots(&app)[0], 7);
    app.labeling_action(&ctx, 0, LabelingAction::UseFileOrder);
    app.refresh_marker_ui(0);
    assert_eq!(&slots(&app)[..2], &[3, 7]);
    app.settings.marker_order = vec!["LG-B".into()];
    app.refresh_marker_ui(0);
    assert_eq!(&slots(&app)[..2], &[3, 7]);
}


// live2 §1, shots 06–07 and 33. FKA names already supplied by fixture.
#[test]
fn unlinked_list_click_keeps_all_and_free_order() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    let mut take = order_take("order.tak", None, 11, "Local", "A2", "B2");
    let free = views::sample_take("free.tak", &["FKA-Z", "Unlabeled 5009", "FKA-A"]);
    take.trajectories.extend(free.trajectories);
    show_order_take(&mut app, 0, take);
    let pane = &app.marker_ui[0].labeling;
    assert_eq!(pane.assets[0].name, "Custom");
    let row = &scope_rows(&app, 0, "set:Asset 11").labels[0];
    let key = row.key;
    app.labeling_action(&ctx, 0, LabelingAction::SelectLabel { key, track_uid: row.track_uid, additive: false });
    let pane = &app.marker_ui[0].labeling;
    assert_eq!(pane.shown_asset(), None);
    assert!(visible_labels(pane).iter().any(|k| k.parent != key.unwrap().parent));
    assert_eq!(pane.unlabeled.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["Unlabeled 5009", "FKA-Z", "FKA-A"]);
}

fn show_order_take(app: &mut TakViewerApp, slot: usize, take: tak_core::tak::Take) {
    let (_tx, rx) = mpsc::channel();
    app.views[slot].show(tak_core::view_data::ViewData::build(take), rx, slot + 10, 1.0, 0.0);
    app.refresh_marker_ui(slot);
}

fn scope_rows<'a>(app: &'a TakViewerApp, slot: usize, scope: &str) -> &'a LabelGroup {
    app.marker_ui[slot].labeling.groups.iter()
        .find(|group| group.order_scope.as_deref() == Some(scope)).unwrap()
}

fn scope_names<'a>(app: &'a TakViewerApp, slot: usize, scope: &str) -> Vec<&'a str> {
    scope_rows(app, slot, scope).labels.iter().map(|row| row.name.as_str()).collect()
}

fn move_order_row(app: &mut TakViewerApp, ctx: &egui::Context, scope: &str, source: usize, boundary: usize) {
    app.refresh_marker_ui(0);
    let group = scope_rows(app, 0, scope).id;
    app.labeling_action(ctx, 0, LabelingAction::MoveLabel { group, source, boundary });
    app.refresh_marker_ui(0);
}

#[test]
fn drops_share_marker_sets_and_extras_and_count_only_moved_rows() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    let set = "set:Conventional Full Body (39)";
    let same_set = "set:conventional full body (39)";
    let different_set = "set:Other set";
    let file_order = ["A", "B", "C7", "D", "E", "F", "T10"];
    show_order_take(&mut app, 0, order_take("first.tak", Some("Conventional Full Body (39)"), 11, "Local 1", "Shared A", "Shared B"));
    show_order_take(&mut app, 1, order_take("second.tak", Some("conventional full body (39)"), 12, "Local 2", "shared a", "shared b"));
    let mut third = order_take("third.tak", Some("Other set"), 13, "Local 3", "Shared A", "Shared B");
    let mut shared_b = third.assets[0].model.as_ref().unwrap().constraints.last().unwrap().clone();
    shared_b.name = third.trajectories.remove(7).name;
    shared_b.slot = -3;
    shared_b.slot_raw = -3_i32 as u32;
    third.assets[0].model.as_mut().unwrap().constraints.push(shared_b);
    show_order_take(&mut app, 2, third);
    app.observe(false);

    let before = app.history.pushed;
    move_order_row(&mut app, &ctx, set, 2, 0);
    move_order_row(&mut app, &ctx, set, 6, 1);
    assert_eq!(app.history.pushed, before + 2);
    assert_eq!(app.settings.marker_orders.len(), 1);
    for slot in [1, 2] { app.refresh_marker_ui(slot); }
    let order = ["C7", "T10", "A", "B", "D", "E", "F"];
    assert_eq!(scope_names(&app, 0, set), order);
    assert_eq!(scope_names(&app, 1, same_set), order);
    assert_eq!(scope_names(&app, 2, different_set), file_order);
    let moved: Vec<_> = scope_rows(&app, 0, set).labels.iter()
        .filter(|row| row.moved).map(|row| row.name.as_str()).collect();
    assert_eq!(moved, ["C7", "T10"]);
    assert_eq!(marker_order::summary(&app.marker_ui[0].labeling.groups, &app.settings),
        ["Conventional Full Body (39): 2 moved names", "Extra: file order", "Custom: file order"]);

    let history_key = |app: &mut TakViewerApp, key| {
        let modifiers = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
        let _ = ctx.run(egui::RawInput {
            modifiers,
            events: vec![egui::Event::Key {
                key, physical_key: None, pressed: true, repeat: false, modifiers,
            }],
            ..Default::default()
        }, |ctx| app.undo_keys(ctx));
        app.refresh_marker_ui(0);
    };
    history_key(&mut app, Key::Z);
    assert_eq!(scope_names(&app, 0, set), ["C7", "A", "B", "D", "E", "F", "T10"]);
    history_key(&mut app, Key::Y);
    assert_eq!(scope_names(&app, 0, set), order);

    move_order_row(&mut app, &ctx, "extra", 2, 0);
    for slot in [1, 2] { app.refresh_marker_ui(slot); }
    assert_eq!(scope_names(&app, 0, "extra"), ["Shared B", "Local 1", "Shared A"]);
    assert_eq!(scope_names(&app, 1, "extra"), ["shared b", "shared a", "Local 2"]);
    assert_eq!(scope_names(&app, 2, "extra"), ["Shared B", "Shared A", "Local 3"]);
    assert_eq!(scope_names(&app, 2, different_set), file_order);

    move_order_row(&mut app, &ctx, "labels:Custom", 1, 0);
    app.refresh_marker_ui(1);
    assert_eq!(scope_names(&app, 1, "labels:Custom"), ["LG-B", "LG-A"]);
    let other = app.marker_ui[0].labeling.groups.iter().find(|g| g.title.starts_with("Other Group")).unwrap();
    assert!(other.order_scope.is_none());

    // Selecting the asset resets its set and the shared extras. The LabelGroup is hidden.
    app.marker_ui[0].labeling.asset_filter = Some([11; 16]);
    let saved = app.settings.marker_orders.clone();
    let before = app.history.pushed;
    app.labeling_action(&ctx, 0, LabelingAction::UseFileOrder);
    assert_eq!(app.history.pushed, before + 1);
    assert_eq!(app.settings.marker_orders.keys().map(String::as_str).collect::<Vec<_>>(), ["labels:Custom"]);
    app.refresh_marker_ui(0);
    assert_eq!(scope_names(&app, 0, set), file_order);
    app.undo_redo(&ctx, false);
    assert_eq!(app.settings.marker_orders, saved);
    app.undo_redo(&ctx, true);
    assert_eq!(app.settings.marker_orders.keys().map(String::as_str).collect::<Vec<_>>(), ["labels:Custom"]);

    let before = app.history.pushed;
    app.labeling_action(&ctx, 0, LabelingAction::AddOpenNames);
    assert_eq!(app.history.pushed, before + 1);
    assert_eq!(app.settings.marker_orders[set], file_order);
    assert_eq!(app.settings.marker_orders[different_set], file_order);
    assert_eq!(app.settings.marker_orders["extra"], ["Local 1", "Shared A", "Shared B", "Local 2", "Local 3"]);
    assert_eq!(app.settings.marker_orders["labels:Custom"], ["LG-B", "LG-A"]);
    app.labeling_action(&ctx, 0, LabelingAction::AddOpenNames);
    assert_eq!(app.history.pushed, before + 1);
}

#[test]
fn settings_saved_before_scoped_order_still_load() {
    let oldest: Settings = ron::from_str(r#"(workspace_roots: ["C:/takes"], graph_opacity: 40, labeling_link: true)"#).unwrap();
    assert_eq!(oldest.workspace_roots, ["C:/takes"]);
    assert_eq!(oldest.graph_opacity, 40);
    assert!(oldest.labeling_link);
    assert!(oldest.marker_order.is_empty());
    assert!(oldest.marker_orders.is_empty());

    let old: Settings = ron::from_str(r#"(workspace_roots: ["C:/takes"], marker_order: [" T10 ", "", "c7", "C7"])"#).unwrap();
    assert_eq!(old.marker_order_for("set:Example"), [" T10 ", "", "c7", "C7"]);
    assert_eq!(old.marker_order_for("extra"), old.marker_order.as_slice());
    assert!(old.marker_orders.is_empty());
}

#[test]
fn scoped_settings_migrate_and_keep_legacy_fallback_until_global_reset() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.settings = ron::from_str(r#"(workspace_roots: ["C:/takes"], marker_order: [" T10 ", "c7", "C7", ""], marker_orders: {"labels:Custom": [" LG-B ", "", "lg-b"]})"#).unwrap();
    app.settings.migrate();
    assert_eq!(app.settings.marker_order, ["T10", "c7"]);
    assert_eq!(app.settings.marker_orders["labels:Custom"], ["LG-B"]);
    show_order_take(&mut app, 0, order_take("old.tak", None, 11, "Local", "Shared A", "Shared B"));
    assert_eq!(&scope_names(&app, 0, "set:Asset 11")[..2], ["T10", "C7"]);
    app.observe(false);

    move_order_row(&mut app, &ctx, "set:Asset 11", 0, 0);
    assert_eq!(&scope_names(&app, 0, "set:Asset 11")[..3], ["A", "T10", "C7"]);
    assert_eq!(app.settings.marker_order_for("set:Other asset"), ["T10", "c7"]);
    app.marker_ui[0].labeling.asset_filter = Some([11; 16]);
    app.labeling_action(&ctx, 0, LabelingAction::UseFileOrder);
    assert!(app.settings.marker_orders["set:Asset 11"].is_empty());
    assert!(app.settings.marker_orders["extra"].is_empty());
    assert_eq!(app.settings.marker_orders["labels:Custom"], ["LG-B"]);

    let mut reloaded: Settings = ron::from_str(&ron::to_string(&app.settings).unwrap()).unwrap();
    reloaded.migrate();
    assert!(reloaded.marker_order_for("set:asset 11").is_empty());
    assert_eq!(reloaded.marker_order_for("set:Other asset"), ["T10", "c7"]);
    assert_eq!(reloaded.workspace_roots, ["C:/takes"]);

    let before = app.history.pushed;
    app.clear_marker_orders();
    assert_eq!(app.history.pushed, before + 1);
    assert!(app.settings.marker_order.is_empty());
    assert!(app.settings.marker_orders.is_empty());
    app.undo_redo(&ctx, false);
    assert_eq!(app.settings.marker_orders, reloaded.marker_orders);
    assert_eq!(app.settings.marker_order, reloaded.marker_order);
    app.undo_redo(&ctx, true);
    assert!(app.settings.marker_order.is_empty());
    assert!(app.settings.marker_orders.is_empty());
}

#[test]
fn merged_panel_uses_view_selection_scroll_and_resets_for_a_new_file() {
    let ctx = egui::Context::default();
    let mut app = labeling_app(&ctx);
    app.views[0].labels.filter = "A".into();
    app.views[0].labels.collapsed.insert(0);
    app.labeling_mode = LabelingMode::QuickLabel;
    app.refresh_marker_ui(0);
    assert_eq!(app.marker_ui[0].labeling.filter, "A");
    assert!(app.marker_ui[0].labeling.groups[0].collapsed);
    for index in [2, 3] {
        app.views[0].select(index, false);
        assert_eq!(app.views[0].labels.scroll_to, Some(index));
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| app.labeling_tab(ui));
        });
        assert_eq!(app.views[0].labels.scroll_to, None);
        assert_eq!(app.marker_ui[0].labeling.scroll_to_track, None, "one-shot scroll consumed");
    }
    let (_tx, rx) = mpsc::channel();
    app.views[0].show(labeling_data("new.tak"), rx, 11, 1.0, 0.0);
    app.refresh_marker_ui(0);
    assert!(app.views[0].labels.filter.is_empty());
    assert!(!app.views[0].labels.collapsed.contains(&0));
    assert!(app.marker_ui[0].labeling.filter.is_empty());
    assert_eq!(app.marker_ui[0].labeling.mode, LabelingMode::QuickLabel, "the window keeps the last choice");
    assert!(app.views[0].labels.collapsed.contains(&2), "unlabeled retains its default fold");
}

#[test]
fn panel_settings_are_one_action_each_and_stay_after_ctrl_z() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    let (_tx, rx) = mpsc::channel();
    app.views[0].show(views::sample_data("settings.tak", &["M"]), rx, 10, 1.0, 0.0);
    app.views[0].fresh = false;
    app.views[0].fit_pending = false;
    app.refresh_marker_ui(0);
    app.observe(false);
    let changes = [
        PanelSetting::Directions(false, true),
        PanelSetting::Fragment(false),
        PanelSetting::SpikeLimit(40),
        PanelSetting::GapLimit(8),
        PanelSetting::Asset(Some([3; 16])),
        PanelSetting::Interpolation(FillMethod::PatternBased),
        PanelSetting::MaxGap("70".into()),
        PanelSetting::MaxFrequency("5".into()),
    ];
    for value in changes {
        let count = app.history.actions.len();
        app.change_panel_setting(0, value.clone());
        assert_eq!(app.history.actions.len(), count + 1, "{value:?}");
        app.undo_redo(&ctx, false);
        assert_eq!(app.panel_setting(0, &value), value);
    }
    app.change_panel_setting(0, PanelSetting::MaxGap("7".into()));
    app.change_panel_setting(0, PanelSetting::MaxGap("71".into()));
    assert_eq!(app.marker_ui[0].tools.max_gap, "71");
}

#[test]
fn first_job_blocks_close_replace_and_exit_until_a_choice() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    let (_tx, rx) = mpsc::channel();
    app.views[0].show(views::sample_data("pending.tak", &["M"]), rx, 10, 1.0, 0.0);
    let document = app.views[0].edit_document.as_ref().unwrap().lock().unwrap();
    let (id, revision) = (document.id(), document.revision());
    drop(document);
    let (_job_tx, job_rx) = mpsc::channel();
    app.marker_ui[0].job = Some(MarkerJob::Refresh {
        document: id,
        revision,
        rx: job_rx,
    });
    assert!(!app.quick_label_available(&ctx, 0));
    app.close_editor(0);
    assert!(app.dirty_prompt.is_some());
    app.dirty_prompt = None;
    app.open_in(&ctx, 0, "other.tak".into());
    assert!(app.dirty_prompt.is_some());
    assert!(app.views[0].loading.is_none());
    app.dirty_prompt = None;
    app.request_exit(&ctx);
    assert!(app.dirty_prompt.is_some());
    assert!(!app.exit_approved);
    app.discard_pending_transition(&ctx);
    assert!(app.marker_ui[0].job.is_none());
    assert!(app.exit_approved);
    let popup = egui::Id::new("phase4b_popup");
    ctx.memory_mut(|memory| memory.open_popup(popup));
    assert!(!app.quick_label_available(&ctx, 0));
    ctx.memory_mut(|memory| memory.close_popup());
}

#[test]
fn ctrl_w_waits_for_a_running_marker_job_then_discard_closes_its_view() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    dock::add_view(&mut app.dock, 1, dock::NOMINAL_AREA);
    let (_tx, rx) = mpsc::channel();
    app.views[1].show(views::sample_data("pending.tak", &["M"]), rx, 10, 1.0, 0.0);
    app.activate(1);
    let document = app.views[1].edit_document.as_ref().unwrap().lock().unwrap();
    let (id, revision) = (document.id(), document.revision());
    drop(document);
    let (_job_tx, job_rx) = mpsc::channel();
    app.marker_ui[1].job = Some(MarkerJob::Refresh { document: id, revision, rx: job_rx });
    let event = egui::Event::Key { key: Key::W, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers { ctrl: true, command: true, ..Modifiers::NONE } };
    let _ = ctx.run(egui::RawInput { events: vec![event], ..Default::default() }, |ctx| app.handle_keys(ctx, 0.0));
    assert_eq!(app.dirty_prompt.as_ref().unwrap().slot, 1);
    assert!(matches!(app.dirty_prompt.as_ref().unwrap().transition, PendingTransition::CloseView { slot: 1 }));
    assert_eq!(app.open_views(), vec![0, 1]);
    assert!(app.marker_ui[1].job.is_some());
    app.discard_pending_transition(&ctx);
    assert_eq!(app.open_views(), vec![0]);
    assert!(app.marker_ui[1].job.is_none());
    assert!(app.views[1].target().is_none());
}

#[test]
fn editor_batch_earlier_save_completion_cannot_resolve_the_next_prompt() {
    let ctx = egui::Context::default();
    let mut app = labeling_app(&ctx);
    dock::add_view(&mut app.dock, 1, app.dock_area);
    let (_unused, rx) = mpsc::channel();
    app.views[1].show(labeling_data("second.tak"), rx, 11, 1.0, 0.0);
    app.views[1].comments.failed = Some("second unsaved".into());
    // A real Save worker can only succeed after loading editable source records.
    // Supply the same synthetic marker samples as the displayed take before snapshotting.
    use tak_core::edit::{DocumentInput, RawSample, RawTrack, RecordBytes};
    let take = &app.views[0].data.as_ref().unwrap().take;
    let tracks = take.trajectories.iter().map(|track| RawTrack {
        uid: track.uid,
        name: track.name.clone(),
        label: track.parent_uid.zip(track.slot).map(|(parent, slot)| LabelKey { parent, slot }),
        records: RecordBytes { node: Arc::from([]), translation_header: Arc::from([]), serialization_verified: false },
        samples: track.frames.iter().zip(&track.xyz).map(|(&frame, &xyz)| RawSample::new(frame, xyz)).collect::<Vec<_>>().into(),
    }).collect();
    let prepared = PreparedInput::new(DocumentInput {
        streams: Arc::from([]), nodes_prefix: Arc::from([]), channels_prefix: Arc::from([]),
        tracks, labels: Vec::new(), first_frame: take.start_frame as u32, last_frame: take.end_frame as u32,
    }).unwrap();
    assert!(prepared.matches_shown_take(take));
    let snapshot = {
        let mut document = app.views[0].edit_document.as_ref().unwrap().lock().unwrap();
        let revision = document.revision();
        document.install_prepared(revision, prepared).unwrap();
        document.snapshot()
    };
    assert!(snapshot.is_loaded());
    let (tx, rx) = mpsc::channel();
    app.marker_ui[0].save = Some(SaveJob::Running {
        request: test_save_request(),
        document: snapshot.document_id(), close_after: true, rx, reserved: None,
        cancelled: Arc::new(std::sync::atomic::AtomicBool::new(false)),
    });
    app.select_all_editors();
    app.close_selected_editors(&ctx);
    app.discard_pending_transition(&ctx);
    assert_eq!(app.dirty_prompt.as_ref().unwrap().slot, 1);
    // The Save outcome is a deterministic worker completion; no file write is done here.
    let destination = std::env::temp_dir().join(format!("editor_batch_saved_{}.takm", std::process::id()));
    let mut saved_view = labeling_data(destination.to_str().unwrap());
    saved_view.edit_revision = Some(snapshot.revision());
    let saved = Saved { rescue: None, progress: None,
        destination: destination.clone(), fixed_len: 0, version: Some(FileVersion::capture(&destination).unwrap()),
        snapshot,
        view: saved_view,
        comments: views::CommentsLoad { target: Err("test completion".into()), parsed: None, label: None },
        deferred_emg: Ok(None),
        source_stamp: (destination.clone(), 0, None),
    };
    tx.send(SaveMessage::Done(Ok(saved))).unwrap_or_else(|_| panic!("save receiver disappeared"));
    app.poll_marker_saves(&ctx);
    assert_eq!(app.open_views().len(), 2);
    assert_eq!(app.dirty_prompt.as_ref().unwrap().slot, 1, "slot 0's completed Save cannot answer slot 1");
    assert_eq!(app.views[0].path(), Some(destination.as_path()), "{:?}", app.takm_note);
    app.dirty_prompt = None;
    app.cancel_editor_batch();
    assert_eq!(app.views[0].path(), Some(destination.as_path()), "a later Cancel preserves successful Save state");
    assert_eq!(app.open_views().len(), 2);
}

#[test]
fn editor_batch_save_failure_keeps_every_selected_view_open() {
    let ctx = egui::Context::default();
    let mut app = labeling_app(&ctx);
    dock::add_view(&mut app.dock, 1, app.dock_area);
    let (_tx, rx) = mpsc::channel();
    app.views[1].show(labeling_data("second.tak"), rx, 11, 1.0, 0.0);
    app.views[1].fresh = false;
    app.views[1].fit_pending = false;
    let id = app.views[0].edit_document.as_ref().unwrap().lock().unwrap().id();
    let (tx, rx) = mpsc::channel();
    app.marker_ui[0].save = Some(SaveJob::Running {
        request: test_save_request(),
        document: id, close_after: true, rx, reserved: None,
        cancelled: Arc::new(std::sync::atomic::AtomicBool::new(false)),
    });
    app.select_all_editors();
    app.close_selected_editors(&ctx);
    assert!(matches!(app.dirty_prompt.as_ref().unwrap().transition, PendingTransition::EditorBatch));
    tx.send(SaveMessage::Done(Err(SaveFailure::Other("batch write failure".into())))).unwrap_or_else(|_| panic!("save receiver disappeared"));
    app.poll_marker_saves(&ctx);
    assert_eq!(app.open_views().len(), 2);
    assert!(!app.marker_saving(0));
    assert!(!app.dirty_prompt.as_ref().unwrap().saving);
    assert!(app.takm_note.as_ref().unwrap().0.contains("batch write failure"));
    assert_eq!(app.editor_selection.selected.len(), 2);
}

#[test]
fn last_close_waits_for_save_completion_and_failure_keeps_the_view_open() {
    let ctx = egui::Context::default();
    let mut app = labeling_app(&ctx);
    let id = app.views[0].edit_document.as_ref().unwrap().lock().unwrap().id();
    let (tx, rx) = mpsc::channel();
    app.marker_ui[0].save = Some(SaveJob::Running {
        request: test_save_request(),
        document: id, close_after: true, rx, reserved: None,
        cancelled: Arc::new(std::sync::atomic::AtomicBool::new(false)),
    });
    app.close_view(0);
    assert!(app.dirty_prompt.as_ref().unwrap().saving);
    for _ in 0..3 { app.poll_marker_saves(&ctx); }
    assert_eq!(app.open_views(), vec![0]);
    assert!(app.marker_saving(0), "an incomplete worker result cannot close the view");
    tx.send(SaveMessage::Done(Err(SaveFailure::Other("test write failure".into())))).unwrap_or_else(|_| panic!("save receiver disappeared"));
    app.poll_marker_saves(&ctx);
    assert_eq!(app.open_views(), vec![0]);
    assert!(app.views[0].data.is_some());
    assert!(!app.marker_saving(0));
    assert!(!app.dirty_prompt.as_ref().unwrap().saving);
    assert!(app.takm_note.as_ref().unwrap().0.contains("test write failure"));
    let notice = app.notice.as_deref().expect("a failed save opens Notice");
    assert!(notice.starts_with("저장하지 못했어요.") && notice.contains("test write failure"), "{notice}");
}

#[test]
fn empty_unlabeled_tracks_are_hidden_from_the_labeling_list() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    let mut take = views::sample_take("empty.tak", &["Unlabeled 1", "Unlabeled 2"]);
    take.trajectories[0].frames.clear();
    take.trajectories[0].xyz.clear();
    let (_tx, rx) = mpsc::channel();
    app.views[0].show(tak_core::view_data::ViewData::build(take), rx, 10, 1.0, 0.0);
    app.refresh_marker_ui(0);
    assert_eq!(
        app.marker_ui[0]
            .labeling
            .unlabeled
            .iter()
            .map(|row| row.name.as_str())
            .collect::<Vec<_>>(),
        vec!["Unlabeled 2"]
    );
}

#[test]
fn save_reservation_checks_current_views_and_blocks_later_opens() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    dock::add_view(&mut app.dock, 1, dock::NOMINAL_AREA);
    let (_tx, rx) = mpsc::channel();
    app.views[0].show(views::sample_data("source.tak", &["M"]), rx, 10, 1.0, 0.0);
    let document = app.views[0]
        .edit_document
        .as_ref()
        .unwrap()
        .lock()
        .unwrap()
        .id();
    let target = std::env::temp_dir().join(format!("phase4b_view_{}.takm", std::process::id()));
    let (tx, rx) = mpsc::channel();
    app.marker_ui[0].save = Some(SaveJob::Running {
        request: test_save_request(),
        document,
        close_after: false,
        rx,
        reserved: None,
        cancelled: Arc::new(std::sync::atomic::AtomicBool::new(false)),
    });
    let (_load_tx, load_rx) = mpsc::channel();
    app.views[1].show(
        views::sample_data(target.to_str().unwrap(), &["N"]),
        load_rx,
        11,
        1.0,
        0.0,
    );
    let (answer, result) = mpsc::channel();
    tx.send(SaveMessage::Reserve(target.clone(), answer))
        .unwrap();
    app.poll_marker_saves(&ctx);
    assert!(
        !result.recv().unwrap(),
        "a view opened after save started blocks replacement"
    );
    drop(app.views[1].clear());
    let (answer, result) = mpsc::channel();
    tx.send(SaveMessage::Reserve(target.clone(), answer))
        .unwrap();
    app.poll_marker_saves(&ctx);
    assert!(result.recv().unwrap());
    assert!(app.save_destination_reserved(&target));
    app.hold_loads = true;
    app.open_in(&ctx, 1, target.clone());
    assert!(
        app.views[1].loading.is_none(),
        "reserved destination cannot be opened while saving"
    );
    app.start_overlay(&ctx, 1, target, false);
    assert!(app.views[1].overlay_target().is_none());
}

#[test]
fn exact_shortcuts_do_not_alias_shift_or_alt() {
    let ctx = egui::Context::default();
    let ctrl_alt = Modifiers {
        ctrl: true,
        command: true,
        alt: true,
        ..Modifiers::NONE
    };
    let events = [
        (Modifiers::SHIFT, Key::C),
        (ctrl_alt, Key::Z),
        (Modifiers::SHIFT, Key::OpenBracket),
    ]
    .into_iter()
    .map(|(modifiers, key)| egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    })
    .collect();
    let input = egui::RawInput {
        events,
        ..Default::default()
    };
    let _ = ctx.run(input, |ctx| {
        assert!(exact_key(ctx, Key::C, false, false, false).is_none());
        assert!(exact_key(ctx, Key::C, false, true, false).is_some());
        assert!(exact_key(ctx, Key::Z, false, false, false).is_none());
        assert!(exact_key(ctx, Key::Z, true, false, true).is_some());
        assert!(exact_key(ctx, Key::OpenBracket, false, false, false).is_none());
    });
}

#[test]
fn delete_key_respects_comment_context_modifiers_and_hold() {
    fn app(ctx: &egui::Context) -> TakViewerApp {
        let mut app = TakViewerApp::build(ctx, None, vec![], None, None);
        let (_tx, rx) = mpsc::channel();
        app.views[0].show(views::sample_data("delete-key.tak", &["M"]), rx, 10, 1.0, 0.0);
        app.views[0].select(0, false);
        app
    }
    fn press(ctx: &egui::Context, app: &mut TakViewerApp, modifiers: Modifiers) {
        let event = egui::Event::Key { key: Key::Delete, physical_key: None, pressed: true, repeat: false, modifiers };
        let target = if app.dock.find_active_focused().is_some_and(|(_, pane)| *pane == Pane::Comments) {
            key_focus::Target::Comments
        } else { key_focus::Target::Markers(app.active) };
        let at = egui::pos2(20.0, 20.0);
        let events = vec![egui::Event::PointerMoved(at),
            egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers }, event];
        let _ = ctx.run(egui::RawInput { screen_rect: Some(dock::NOMINAL_AREA), events, ..Default::default() }, |ctx| {
            key_focus::begin_frame(ctx, app.hold.is_some() || app.comment_edit.is_some(), target);
            app.handle_keys(ctx, 0.0);
            egui::CentralPanel::default().show(ctx, |ui| key_focus::region(ui, ui.available_rect_before_wrap(), target));
            key_focus::finish_frame(ctx);
            app.marker_focus_keys(ctx);
        });
    }
    let ctx = egui::Context::default();
    let mut selected_comment = app(&ctx);
    selected_comment.views[0].picked = Some(4);
    press(&ctx, &mut selected_comment, Modifiers::NONE);
    assert!(selected_comment.marker_ui[0].job.is_none());
    assert_eq!(selected_comment.views[0].picked, Some(4));

    let mut focused_comments = app(&ctx);
    dock::show(&mut focused_comments.dock, Pane::Comments);
    let (surface, node, tab) = focused_comments.dock.find_tab(&Pane::Comments).unwrap();
    focused_comments.dock.set_active_tab((surface, node, tab));
    focused_comments.dock.set_focused_node_and_surface((surface, node));
    press(&ctx, &mut focused_comments, Modifiers::NONE);
    assert!(focused_comments.marker_ui[0].job.is_none());

    let mut held = app(&ctx);
    held.hold = Some(Hold { source: crate::model::action_source::ActionSource::shortcut("M"), slot: 0, file_id: 10, start: 0, markers: vec![], wraps: 0 });
    press(&ctx, &mut held, Modifiers::NONE);
    assert!(held.marker_ui[0].job.is_none());
    let mut modified = app(&ctx);
    press(&ctx, &mut modified, Modifiers::SHIFT);
    assert!(modified.marker_ui[0].job.is_none());

    let popup_ctx = egui::Context::default();
    let mut popup = app(&popup_ctx);
    popup_ctx.memory_mut(|memory| memory.open_popup(egui::Id::new("delete_guard_popup")));
    press(&popup_ctx, &mut popup, Modifiers::NONE);
    assert!(popup.marker_ui[0].job.is_none());

    let typing_ctx = egui::Context::default();
    let mut typing = app(&typing_ctx);
    let mut text = String::from("keep text");
    let _ = typing_ctx.run(egui::RawInput::default(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| { ui.text_edit_singleline(&mut text).request_focus(); });
    });
    assert!(typing_ctx.wants_keyboard_input());
    press(&typing_ctx, &mut typing, Modifiers::NONE);
    assert!(typing.marker_ui[0].job.is_none());

    let mut editing = app(&ctx);
    let comment = Comment { id: 4, markers: vec![], start: 0, end: 1, comment_type: String::new(), type_meaning: None, text: "draft".into() };
    editing.comment_edit = Some(comment_list::Edit::new(0, 10, &comment, 1, Field::Markers, editing.views[0].selection()));
    press(&ctx, &mut editing, Modifiers::NONE);
    assert!(editing.marker_ui[0].job.is_none());
    assert!(editing.comment_edit.is_some());

    let mut normal = app(&ctx);
    press(&ctx, &mut normal, Modifiers::NONE);
    assert!(normal.marker_job_running(0));
}


#[test]
fn shift_c_uses_all_active_view_targets_even_with_cubic_selected() {
    use tak_core::edit::{DocumentInput, RawSample, RawTrack, RecordBytes};

    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    for (slot, names) in [(0, ["A", "B", "C"]), (1, ["X", "Y", "Z"])] {
        let (_tx, rx) = mpsc::channel();
        let mut take = views::sample_take(if slot == 0 { "a.tak" } else { "b.tak" }, &names);
        take.end_frame = 99;
        let tracks = take.trajectories.iter_mut().enumerate().map(|(index, track)| {
            let samples: Vec<_> = (0..100).filter(|frame| {
                index == 1 || !((32..=34).contains(frame) || (60..=61).contains(frame))
            }).map(|frame| RawSample::new(frame, [index as f32 * 0.1, 1.0, frame as f32 * 0.001])).collect();
            track.frames = samples.iter().map(|sample| sample.frame()).collect();
            track.xyz = samples.iter().map(|sample| sample.xyz()).collect();
            RawTrack { uid: track.uid, name: track.name.clone(), label: None, samples: samples.into(),
                records: RecordBytes { node: Arc::from([]), translation_header: Arc::from([]), serialization_verified: true } }
        }).collect();
        app.views[slot].show(ViewData::build(take), rx, slot + 1, 1.0, 0.0);
        app.views[slot].range = Some((32, 34));
        let document = app.views[slot].edit_document.as_ref().unwrap().clone();
        let mut document = document.lock().unwrap();
        let revision = document.revision();
        let input = PreparedInput::new(DocumentInput {
            streams: Arc::from([]), nodes_prefix: Arc::from([]), channels_prefix: Arc::from([]),
            tracks, labels: Vec::new(), first_frame: 0, last_frame: 99,
        }).unwrap().with_pattern_source(100.0, Vec::new());
        document.install_prepared(revision, input).unwrap();
        app.install_remote_marker_session(document.id(), Arc::new(CreationStreams::from_streams(Vec::new(), Vec::new())));
    }
    app.views[0].select(0, false);
    app.views[0].select(1, true);
    app.views[1].select(2, false);
    app.views[1].select(0, true);
    app.views[1].select(1, true);
    app.views[1].select(1, true); // removing the newest returns to index 0
    dock::set_editor_layout(&mut app.dock, &dock::EditorLayout::Leaf { slots: vec![0, 1], active: 1 });
    app.active = 1;
    app.refresh_marker_ui(1);
    assert_eq!(app.marker_ui[1].tools.interpolation, FillMethod::Cubic);
    let expected = app.views[1].edit_selection_state();
    let event = egui::Event::Key { key: Key::C, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::SHIFT };
    let input = egui::RawInput { events: vec![event], ..Default::default() };
    let _ = ctx.run(input, |ctx| app.marker_keys(ctx));
    match &app.marker_ui[1].job {
        Some(MarkerJob::Edit { selection, .. }) => {
            assert_eq!(*selection, expected);
            assert_eq!(selection.order.last().copied(), selection.primary);
            assert_eq!(selection.primary, Some(app.views[1].data.as_ref().unwrap().markers[0].uid));
        }
        _ => panic!("Shift+C did not start the active view's Pattern fill: {:?}", app.takm_note),
    }
    assert!(app.marker_ui[0].job.is_none());
    assert_eq!(app.views[0].primary, Some(1));
    wait_for(&ctx, &mut app, |app| app.marker_ui[1].job.is_none());
    assert!(app.takm_note.as_ref().unwrap().0.starts_with("Pattern Based"));
    for uid in expected.selected {
        let document = app.views[1].edit_document.as_ref().unwrap().lock().unwrap().snapshot();
        let samples = &document.track(&uid).unwrap().samples;
        for frame in 32..=34 {
            assert!(samples.binary_search_by_key(&frame, |sample| sample.frame()).is_ok());
        }
        for frame in 60..=61 {
            assert!(samples.binary_search_by_key(&frame, |sample| sample.frame()).is_err());
        }
    }
}

#[test]
fn gap_search_uses_all_selected_tracks_and_the_nearest_strict_boundary() {
    let mut take = views::sample_take("gaps.tak", &["M", "N"]);
    for (index, gap) in [(0, 6..=7), (1, 3..=4)] {
        let t = &mut take.trajectories[index];
        let keep: Vec<_> = (0..t.frames.len())
            .filter(|&i| !gap.contains(&t.frames[i]))
            .collect();
        t.xyz = keep.iter().map(|&i| t.xyz[i]).collect();
        t.frames = keep.iter().map(|&i| t.frames[i]).collect();
    }
    let (_tx, rx) = mpsc::channel();
    let mut view = View::default();
    view.show(tak_core::view_data::ViewData::build(take), rx, 1, 1.0, 0.0);
    view.select_many(vec![0, 1], Some(0), false);
    view.pb.frame = 2;
    assert_eq!(view.next_selected_gap(true), Some((3, 4)));
    view.pb.frame = 3;
    assert_eq!(view.next_selected_gap(true), Some((6, 7)));
    view.pb.frame = 6;
    assert_eq!(view.next_selected_gap(false), Some((3, 4)));
    view.pb.frame = 8;
    assert_eq!(view.next_selected_gap(false), Some((6, 7)));
    view.pb.frame = 7;
    assert_eq!(view.next_selected_gap(false), Some((3, 4)));
}

#[test]
fn fit_selected_includes_every_visible_selected_point() {
    let mut take = views::sample_take("fit.tak", &["M", "N"]);
    for xyz in &mut take.trajectories[0].xyz {
        *xyz = [0.0, 1.0, 0.0];
    }
    for xyz in &mut take.trajectories[1].xyz {
        *xyz = [10.0, 1.0, 0.0];
    }
    let (_tx, rx) = mpsc::channel();
    let mut view = View::default();
    view.show(tak_core::view_data::ViewData::build(take), rx, 1, 1.0, 0.0);
    view.select_many(vec![0, 1], Some(0), false);
    view.scene_rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
    view.focus_selected();
    assert!((view.cam.pivot.x - 5.0).abs() < 1e-4);
    assert!(view.cam.distance > 5.0);
}

#[test]
fn delete_focus_ctrl_a_then_delete_in_one_frame_queues_the_expanded_named_selection() {
    fn frame(ctx: &egui::Context, app: &mut TakViewerApp, events: Vec<egui::Event>) -> egui::FullOutput {
        ctx.run(egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO,
            egui::vec2(1600.0, 960.0))), focused: true, events, ..Default::default() }, |ctx| app.frame(ctx))
    }
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    let mut take = views::sample_take("combined-list-keys.tak", &["A", "B", "U1", "U2"]);
    for (index, track) in take.trajectories[..2].iter_mut().enumerate() {
        track.kind = MarkerKind::OtherParent;
        track.parent_uid = Some([7; 16]);
        track.slot = Some(index as i32 + 1);
    }
    let (_tx, rx) = mpsc::channel();
    app.views[0].show(tak_core::view_data::ViewData::build(take), rx, 10, 1.0, 0.0);
    let mut out = frame(&ctx, &mut app, vec![]);
    for _ in 0..3 { out = frame(&ctx, &mut app, vec![]); }
    let at = out.shapes.iter().find_map(|shape| match &shape.shape {
        egui::Shape::Text(text) if text.galley.text() == "A" => Some(text.pos + text.galley.size() * 0.5),
        _ => None,
    }).expect("named list row A");
    let button = |pressed| egui::Event::PointerButton { pos: at,
        button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    frame(&ctx, &mut app, vec![egui::Event::PointerMoved(at)]);
    frame(&ctx, &mut app, vec![button(true)]);
    frame(&ctx, &mut app, vec![button(false)]);
    assert_eq!(app.views[0].selected.len(), 1);
    let control = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
    let key = |key, modifiers| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
    frame(&ctx, &mut app, vec![key(Key::A, control), key(Key::Delete, Modifiers::NONE)]);
    let expected = std::collections::BTreeSet::from([[1; 16], [2; 16]]);
    assert_eq!(app.views[0].edit_selection_state().selected, expected);
    match &app.marker_ui[0].job {
        Some(MarkerJob::Prepare { command, .. }) => {
            let MarkerCommand::Delete(request) = &**command else { panic!("expected Delete") };
            assert_eq!(request.selection.selected, expected,
                "Delete must capture the Ctrl+A selection from this same App frame");
        }
        _ => panic!("Delete was not queued: {:?}", app.takm_note),
    }
}

fn test_save_request() -> history::action_log::Request {
    history::action_log::Request::detached(crate::model::action_source::ActionSource::program())
}

#[test]
fn reconstruct_worker_undo_redo_drawing_and_cancel() {
    let dir = tak_core::test_support::TempDir::new("reconstruct_viewer");
    let open_tak = dir.join("open.tak");
    let raw_tak = dir.join("raw.tak");
    std::fs::write(&open_tak, tak_core::sample_tak::sample_full_body_tak(20,
        |name, _| Some(tak_core::sample_tak::standing_marker(name, 0.0)))).unwrap();
    std::fs::write(&raw_tak, tak_core::sample_tak::sample_additional_sets(&["Set"])).unwrap();
    let open_takm = tak_core::takm::convert(&open_tak, Some(&dir)).unwrap().out;
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.open_in(&ctx, 0, open_takm.clone());
    wait_for_exact_motion(&ctx, &mut app, 0);
    wait_for(&ctx, &mut app, settled);
    let open_names: Vec<String> = app.views[0].data.as_ref().unwrap().markers.iter().map(|m| m.name.clone()).collect();
    assert!(open_names.iter().any(|name| name == "LASI"), "{open_names:?}");
    app.start_marker_reconstruct(&ctx, 0, raw_tak.clone());
    wait_for(&ctx, &mut app, settled);
    let note = app.takm_note.clone();
    let raw_names: Vec<String> = app.views[0].data.as_ref().unwrap().markers.iter().map(|m| m.name.clone()).collect();
    assert!(app.views[0].data.as_ref().unwrap().markers.iter().all(|m| m.kind == MarkerKind::Unlabeled), "note={note:?}");
    assert!(raw_names.iter().any(|name| name == "Unlabeled 1"), "{raw_names:?}");
    assert!(raw_names.iter().any(|name| name == "Unlabeled 5009"), "{raw_names:?}");
    assert!(app.views[0].marker_dirty());
    assert_eq!(app.history.undo.len(), 1);
    app.undo_redo(&ctx, false);
    wait_for(&ctx, &mut app, settled);
    let undone: Vec<String> = app.views[0].data.as_ref().unwrap().markers.iter().map(|m| m.name.clone()).collect();
    assert_eq!(undone, open_names, "undo restores names and tracks");
    app.undo_redo(&ctx, true);
    wait_for(&ctx, &mut app, settled);
    let redone: Vec<String> = app.views[0].data.as_ref().unwrap().markers.iter().map(|m| m.name.clone()).collect();
    assert_eq!(redone, raw_names, "redo repeats the raw state");
    app.save_markers(&ctx, 0, false, false);
    wait_for(&ctx, &mut app, |a| !a.marker_saving(0));
    assert!(!app.views[0].marker_dirty());
    let saved = tak_core::takm::read_take(&open_takm).unwrap();
    assert_eq!(saved.trajectories.len(), raw_names.len());
    assert!(saved.trajectories.iter().all(|t| t.kind == MarkerKind::Unlabeled));
    // Cancel while the worker is busy leaves document, history and drawing unchanged.
    app.undo_redo(&ctx, false);
    wait_for(&ctx, &mut app, settled);
    let before_cancel: Vec<String> = app.views[0].data.as_ref().unwrap().markers.iter().map(|m| m.name.clone()).collect();
    let undo_len = app.history.undo.len();
    app.start_marker_reconstruct(&ctx, 0, raw_tak);
    app.cancel_pending_marker_job(0);
    wait_for(&ctx, &mut app, settled);
    let after_cancel: Vec<String> = app.views[0].data.as_ref().unwrap().markers.iter().map(|m| m.name.clone()).collect();
    assert_eq!(after_cancel, before_cancel);
    assert_eq!(app.history.undo.len(), undo_len);
}

#[test]
fn reconstruct_worker_takes_in_memory_input() {
    use tak_core::edit::{ReconstructInput, ReconstructTrack};
    let dir = tak_core::test_support::TempDir::new("reconstruct_memory");
    let open_tak = dir.join("open.tak");
    std::fs::write(&open_tak, tak_core::sample_tak::sample_full_body_tak(20,
        |name, _| Some(tak_core::sample_tak::standing_marker(name, 0.0)))).unwrap();
    let open_takm = tak_core::takm::convert(&open_tak, Some(&dir)).unwrap().out;
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.open_in(&ctx, 0, open_takm);
    wait_for_exact_motion(&ctx, &mut app, 0);
    wait_for(&ctx, &mut app, settled);
    let open_names: Vec<String> = app.views[0].data.as_ref().unwrap().markers.iter().map(|m| m.name.clone()).collect();
    assert!(open_names.iter().any(|name| name == "LASI"), "{open_names:?}");
    let input = ReconstructInput {
        first_frame: 0, last_frame: 19, frame_rate: Some(100.0),
        tracks: vec![
            ReconstructTrack { number: Some("5".into()), uid: Some([50; 16]),
                frames: vec![2, 3, 4],
                positions: vec![[1.0, 2.0, 3.0], [1.5, 2.5, 3.5], [2.0, 3.0, 4.0]] },
            ReconstructTrack { number: None, uid: Some([51; 16]),
                frames: vec![0, 1],
                positions: vec![[4.0, 5.0, 6.0], [4.5, 5.5, 6.5]] },
        ],
    };
    app.start_marker_reconstruct(&ctx, 0, input);
    wait_for(&ctx, &mut app, settled);
    let note = app.takm_note.clone();
    let markers = &app.views[0].data.as_ref().unwrap().markers;
    let raw_names: Vec<String> = markers.iter().map(|m| m.name.clone()).collect();
    assert_eq!(raw_names, ["Unlabeled 5", "Unlabeled 1"], "note={note:?}");
    assert!(markers.iter().all(|m| m.kind == MarkerKind::Unlabeled), "note={note:?}");
    assert_eq!(markers.iter().map(|m| m.uid).collect::<Vec<_>>(), [[50; 16], [51; 16]]);
    assert!(markers[0].present(2) && markers[0].present(4) && !markers[0].present(0));
    assert!(markers[1].present(0) && markers[1].present(1) && !markers[1].present(2));
    assert!(app.views[0].marker_dirty());
    assert_eq!(app.history.undo.len(), 1);
    app.undo_redo(&ctx, false);
    wait_for(&ctx, &mut app, settled);
    let undone: Vec<String> = app.views[0].data.as_ref().unwrap().markers.iter().map(|m| m.name.clone()).collect();
    assert_eq!(undone, open_names, "undo restores names and tracks");
    app.undo_redo(&ctx, true);
    wait_for(&ctx, &mut app, settled);
    let redone: Vec<String> = app.views[0].data.as_ref().unwrap().markers.iter().map(|m| m.name.clone()).collect();
    assert_eq!(redone, raw_names, "redo repeats the in-memory state");
}
