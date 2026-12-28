use crate::app::*;
use super::support::*;
use super::{close_wait_until, wait_for_close_edit};
use super::close_wait_until as wait;
use crate::model::label_increment::IncrementMode;
use crate::ui::labeling::LabelingMode;
use tak_core::edit::{DocumentSnapshot, LabelKey};
use tak_core::tak::Uid;
use tak_core::test_support::TempDir;

const A: Uid = [1; 16];
const B: Uid = [2; 16];
const KEY_A: LabelKey = key(1);
const KEY_B: LabelKey = key(2);

const fn key(slot: i32) -> LabelKey {
    LabelKey { parent: [90; 16], slot }
}

mod additional_shots;
mod scene_marker_menu;
mod quicklabel_mode;
mod panel_undo;
mod ux_fixes;
mod daily_ux;

fn names_picture(ctx: &egui::Context, app: &mut TakViewerApp, item: &str) {
    if let Some(path) = std::env::args_os().map(PathBuf::from).find(|p| p.ends_with("names-pictures")) {
        for _ in 0..5 { frame_with(ctx, app, vec![]); }
        save_window_picture(ctx, app, &path.with_file_name(format!("{item}.png")));
    }
}

fn double_name_take() -> Vec<u8> {
    let mut bytes = tak_core::sample_tak::sample_tak_for_label_assignments();
    let token = b"\"\0B\0\"\0";
    let at = bytes.windows(token.len()).position(|s| s == token).unwrap();
    bytes[at + 2] = b'A';
    bytes
}

#[test]
fn v2c_12_second_marker_survives_settings_and_file_list_reopen() {
    let ctx = egui::Context::default();
    let (_dir, mut app) = fixture_as_opened(&ctx, double_name_take());
    let view = &mut app.views[0];
    view.select(1, false);
    let data = view.data.as_ref().unwrap();
    assert_eq!(data.markers[0].name, data.markers[1].name);
    let uid = data.markers[1].uid;
    let spot = view.spot().unwrap();
    let path = PathBuf::from(&spot.path);
    let mut settings = Settings::default();
    views::remember(&mut settings.file_memory, spot);
    let text = ron::to_string(&settings).unwrap();
    let loaded: Settings = ron::from_str(&text).unwrap();
    view.clear_selection();
    view.apply_spot(views::recall(&loaded.file_memory, &path).unwrap(), 0.);
    names_picture(&ctx, &mut app, "12");
    let view = &app.views[0];
    assert_eq!(view.primary, Some(1));
    assert_eq!(view.data.as_ref().unwrap().markers[view.primary.unwrap()].uid, uid);
}

#[test]
fn v2c_12_reopen_from_list_links_the_right_column_and_rejects_a_changed_c3d() {
    use tak_core::c3d::{NameSyntax, Options, Source, Taken};
    use crate::model::graph_cells::{marker_cell, Layout};
    let ctx = egui::Context::default();
    let (dir, mut app) = fixture_as_opened(&ctx, double_name_take());
    app.settings.labeling_link = true;
    let seed = dir.join("labels.takm");
    let path = dir.join("same.c3d");
    let options = Options { names: NameSyntax::Marker, ..Default::default() };
    Source::read(&seed).unwrap().save(&options, &path, Taken::Refuse).unwrap();
    let reopen = |app: &mut TakViewerApp, p: &Path| {
        app.open_in(&ctx, 0, p.to_owned());
        wait(&ctx, app, |a| a.views[0].path() == Some(p) && !a.views[0].busy());
        frame_with(&ctx, app, vec![]);
    };
    app.views[0].select(1, false);
    reopen(&mut app, &path);
    let data = app.views[0].data.clone().unwrap();
    assert_eq!(data.markers[0].name, data.markers[1].name);
    assert_eq!(data.markers[0].slot, data.markers[1].slot);
    let pin = Layout::stacked(vec![marker_cell(&data, 1, Default::default()).unwrap()]).remembered(&data, None);
    app.views[0].select(1, false);
    app.close_view(0);
    reopen(&mut app, &seed);
    assert_eq!(app.views[0].primary, Some(1));
    reopen(&mut app, &path);
    let v = &app.views[0];
    assert_eq!(v.primary, Some(1));
    assert_eq!(v.labels.linked_pick.track, Some(data.markers[1].uid));
    assert_eq!(pin.cells[0].as_ref().unwrap().marker(v.data.as_ref().unwrap()), Some(1));
    reopen(&mut app, &seed);
    let mut bytes = std::fs::read(&path).unwrap();
    let offset = (u16::from_le_bytes([bytes[16], bytes[17]]) as usize - 1) * 512;
    bytes[offset] ^= 1;
    std::fs::write(&path, bytes).unwrap();
    reopen(&mut app, &path);
    let v = &app.views[0];
    assert!(v.selected.is_empty() && v.primary.is_none());
    assert_eq!(v.labels.linked_pick.track, None);
    let changed = v.data.as_ref().unwrap();
    assert_eq!(pin.cells[0].as_ref().unwrap().marker(changed), None);
    assert_eq!(tak_core::view_data::same_name(&data, 1, changed), None);
    assert_eq!(app.takm_note.take().unwrap().0, views::UNCERTAIN_PICK);
    frame_with(&ctx, &mut app, vec![]);
    assert!(app.takm_note.is_none());
}

#[test]
fn v2_join_12_closed_tab_and_file_list_reject_moved_duplicate_c3d_columns() {
    use crate::model::graph_cells::{marker_cell, Layout};
    use tak_core::c3d::{NameSyntax, Options, Source, Taken};
    let ctx = egui::Context::default();
    let (dir, mut app) = fixture_as_opened(&ctx, double_name_take());
    app.settings.labeling_link = true;
    let path = dir.join("moved.c3d");
    let options = Options { names: NameSyntax::Marker, ..Default::default() };
    Source::read(&dir.join("labels.takm")).unwrap().save(&options, &path, Taken::Refuse).unwrap();
    let open = |app: &mut TakViewerApp| {
        app.open_in(&ctx, 0, path.clone());
        wait(&ctx, app, |a| a.views[0].path() == Some(path.as_path()) && !a.views[0].busy());
        frame_with(&ctx, app, vec![]);
    };
    open(&mut app);
    let old_tab = app.layout_tabs.active_id();
    let old = app.views[0].data.clone().unwrap();
    assert_eq!(old.markers[0].name, old.markers[1].name);
    assert_ne!(&old.take.trajectories[0].frames[..], &old.take.trajectories[1].frames[..]);
    app.views[0].select(1, false);
    app.views[0].link_labeling_to_scene(true);
    app.toggle_graph_lock(0);
    assert!(app.views[0].graph_view.lock.is_some());
    app.views[0].graph.layout = Some(Layout::stacked(vec![marker_cell(&old, 1, Default::default()).unwrap()]));
    app.close_view(0);

    // Two 16-byte points, no analog samples. Swap the actual columns, preserving their equal names.
    let mut bytes = std::fs::read(&path).unwrap();
    let start = (u16::from_le_bytes([bytes[16], bytes[17]]) as usize - 1) * 512;
    for row in bytes[start..].as_chunks_mut::<32>().0.iter_mut().take((old.end_frame - old.start_frame + 1) as usize) { row.rotate_left(16); }
    std::fs::write(&path, bytes).unwrap();
    open(&mut app);
    let fresh = app.views[0].data.as_ref().unwrap();
    assert_eq!(&fresh.take.trajectories[0].frames[..], &old.take.trajectories[1].frames[..]);
    assert!(app.views[0].selected.is_empty());
    assert_eq!(app.views[0].labels.linked_pick.track, None);
    assert_eq!(app.takm_note.take().unwrap().0, views::UNCERTAIN_PICK);
    app.reopen_layout_item_with_context(&ctx);
    assert_eq!(app.layout_tabs.active_id(), old_tab);
    frame_with(&ctx, &mut app, vec![]);
    let view = &app.views[0];
    assert!(view.selected.is_empty() && view.primary.is_none());
    assert_eq!(view.labels.linked_pick.track, None);
    assert!(view.graph_view.lock.is_none());
    let pin = view.graph.layout.as_ref().unwrap().cells[0].as_ref().unwrap();
    assert_eq!(pin.marker(view.data.as_ref().unwrap()), None);
    assert_eq!(app.takm_note.take().unwrap().0, views::UNCERTAIN_PICK);
}

#[test]
fn markersets_old_layout_and_new_tab_read_back() {
    assert_eq!(ron::from_str::<Pane>("Labeling").unwrap(), Pane::Labeling);
    assert_eq!(ron::from_str::<Pane>("Markersets").unwrap(), Pane::Markersets);
}

#[test]
fn markersets_actions_refresh_and_undo_once() {
    use tak_core::edit::DefinitionEdit::*;
    let ctx = egui::Context::default();
    let (_dir, mut app) = fixture_from(&ctx, tak_core::sample_tak::sample_tak_for_definitions());
    let names = |app: &mut TakViewerApp| {
        app.refresh_marker_ui(0);
        app.marker_ui[0].labeling.groups.iter().flat_map(|g| &g.labels)
            .map(|r| r.name.clone()).collect::<Vec<_>>()
    };
    for (slot, action, expected) in [
        (0, Rename("New".into()), vec!["New","A","B"]),
        (1, Rename("Left".into()), vec!["New","Left","B"]),
        (1, MoveTo(0), vec!["Left","New","B"]),
        (0, MoveTo(2), vec!["New","B","Left"]),
        (2, Delete, vec!["New","B"]),
    ] {
        let prev = names(&mut app);
        let n = steps(&app,0).0;
        app.change_definition(&ctx,0,key(slot),action);
        wait(&ctx,&mut app,|a| !a.marker_job_running(0) && a.views[0].edit_refresh.is_none());
        assert_eq!(names(&mut app),expected);
        assert_eq!(steps(&app,0).0,n+1);
        undo_key(&ctx,&mut app);
        wait(&ctx,&mut app,|a| a.views[0].edit_refresh.is_none());
        assert_eq!(names(&mut app),prev);
        redo_key(&ctx,&mut app);
        wait(&ctx,&mut app,|a| a.views[0].edit_refresh.is_none());
        assert_eq!(names(&mut app),expected);
    }
}

fn fixture_from(ctx: &egui::Context, bytes: Vec<u8>) -> (TempDir, TakViewerApp) {
    let (dir, mut app) = fixture_as_opened(ctx, bytes);
    app.labeling_mode = LabelingMode::QuickLabel;
    (dir, app)
}

pub(super) fn fixture(ctx: &egui::Context) -> (TempDir, TakViewerApp) {
    fixture_from(ctx, tak_core::sample_tak::sample_tak_for_label_assignments())
}

/// The state a user gets after opening the file, before touching QuickLabel.
fn fixture_as_opened(ctx: &egui::Context, bytes: Vec<u8>) -> (TempDir, TakViewerApp) {
    let dir = TempDir::new("tak_viewer_label_assign");
    let path = dir.join("labels.takm");
    tak_core::takm::write(
        &mut std::fs::File::create(&path).unwrap(),
        &bytes,
        "synthetic.tak",
        "",
    )
    .unwrap();
    let mut app = TakViewerApp::build(ctx, None, vec![path.clone()], None, None);
    wait(ctx, &mut app, |app| {
        app.views[0].path() == Some(path.as_path()) && !app.views[0].busy()
    });
    let view = &mut app.views[0];
    view.pb.set_frame(5, 0.0);
    view.set_range(3, 7);
    view.armed_label = Some(KEY_A);
    view.select(0, false);
    frame_with(ctx, &mut app, vec![]);
    app.quiet();
    (dir, app)
}

fn snapshot(app: &TakViewerApp) -> DocumentSnapshot {
    app.views[0]
        .edit_document
        .as_ref()
        .unwrap()
        .lock()
        .unwrap()
        .snapshot()
}

#[test]
fn fresh_app_starts_with_fragment_spike() {
    let ctx = egui::Context::default();
    let (_dir, mut app) = fixture_as_opened(&ctx, tak_core::sample_tak::sample_tak_for_label_assignments());
    app.refresh_marker_ui(0);
    let state = &app.marker_ui[0].labeling;
    assert_eq!((state.fragment, state.spike_limit, state.gap_limit), (true, 45, 10));
}

// Click LKNE at frame 5. Only the first two samples should move to RKNE.
fn check_fragment_click(samples: [(u32, f32); 3]) {
    let ctx = egui::Context::default();
    // Use millimetre-sized coordinates so the 45.0 boundary is exact.
    let bytes = tak_core::sample_tak::sample_full_body_tak(samples[2].0 + 1, |name, frame| {
        if name == "LKNE" {
            let &(_, x) = samples.iter().find(|(f, _)| *f == frame)?;
            Some([x, 1000., 0.])
        } else {
            Some([500., 1000., 0.])
        }
    });
    let (_dir, mut app) = fixture_from(&ctx, bytes);
    let view = &mut app.views[0];
    let markers = &view.data.as_ref().unwrap().markers;
    let index = markers.iter().position(|m| m.name == "LKNE").unwrap();
    let source = markers[index].uid;
    let target = markers.iter().find(|m| m.name == "RKNE").unwrap();
    view.armed_label = Some(LabelKey { parent: target.parent.unwrap(), slot: target.slot.unwrap() });
    let dest = target.uid;
    view.cam.pivot = markers[index].position(5).unwrap();
    view.cam.distance = 1.;
    view.range = None;
    idle(&ctx, &mut app);
    let point = marker_on_screen(&app, index);
    click_at(&ctx, &mut app, point);
    wait(&ctx, &mut app, |app| !app.marker_job_running(0));
    let edited = snapshot(&app);
    let kept = &edited.track(&source).unwrap().samples;
    assert_eq!(kept.len(), 1, "{:?}", app.takm_note);
    assert_eq!((kept[0].frame(), kept[0].xyz()[0]), samples[2]);
    let assigned = &edited.track(&dest).unwrap().samples;
    for (frame, x) in samples[..2].iter().copied() {
        assert_eq!(assigned[frame as usize].xyz(), [x, 1000., 0.]);
    }
    assert_eq!(assigned[samples[2].0 as usize].xyz(), [500., 1000., 0.]);
}

#[test]
fn default_click_passes_45_mm_and_stops_before_45_1() {
    check_fragment_click([(5, 0.), (6, 45.), (7, 90.1)]);
}

#[test]
fn default_click_passes_10_missing_frames_and_stops_before_11() {
    check_fragment_click([(5, 0.), (16, 0.), (28, 0.)]);
}

#[test]
fn replay_edit_routes() {
    use serde_json::Value;
    let ctx = egui::Context::default();
    let (dir, mut app) = fixture(&ctx);
    app.marker_ui[0].labeling.fragment = false;
    app.start_test_action_log(&ctx, dir.join("label"));
    let at = marker_on_screen(&app, 1);
    click_at(&ctx, &mut app, at);
    wait(&ctx, &mut app, |a| !a.marker_job_running(0));
    undo_key(&ctx, &mut app);
    wait(&ctx, &mut app, |a| a.views[0].edit_refresh.is_none());
    redo_key(&ctx, &mut app);
    wait(&ctx, &mut app, |a| a.views[0].edit_refresh.is_none());
    let read = |app: &mut TakViewerApp| -> Vec<Value> {
        let path = app.finish_action_log().unwrap().unwrap();
        std::fs::read_to_string(path).unwrap().lines().map(|s| serde_json::from_str(s).unwrap()).collect()
    };
    let rows = read(&mut app);
    let check = |rows: &[Value], kind: &str, by: &str| {
        let routes: Vec<_> = rows.iter().map(|v| (&v["kind"], &v["source"]["by"])).collect();
        assert!(rows.iter().any(|v| v["kind"] == kind && v["source"]["by"] == by), "{kind} {routes:?}");
    };
    for kind in ["edit_request", "edit_result"] { check(&rows, kind, "mouse"); }
    for kind in ["undo", "redo"] { check(&rows, kind, "keyboard"); }
    for (key, modifiers, method) in [(Key::C, Modifiers::NONE, "Cubic"), (Key::D, Modifiers::SHIFT, "unlabel"),
                                     (Key::Delete, Modifiers::NONE, "delete")] {
        let (dir, mut app) = fixture_from(&ctx, tak_core::sample_tak::sample_tak_for_label_walk());
        app.marker_ui[0].labeling.fragment = false;
        app.start_test_action_log(&ctx, dir.join("edits"));
        run_frame(&ctx, &mut app, &[(modifiers,key)]);
        wait(&ctx, &mut app, |a| !a.marker_job_running(0) && a.views[0].edit_refresh.is_none());
        if key == Key::C {
            run_frame(&ctx, &mut app, &[(ctrl(), Key::S)]);
            wait(&ctx, &mut app, |a| !a.marker_saving(0) && a.views[0].edit_refresh.is_none());
        }
        let rows = read(&mut app);
        check(&rows, "edit_request", "keyboard");
        let request = rows.iter().find(|v| v["kind"] == "edit_request").unwrap();
        assert_eq!(request["details"]["request"]["method"], method);
        assert_eq!(request["source"]["via"], "shortcut");
        let result = rows.iter().find(|v| v["kind"] == "edit_result").unwrap();
        assert_eq!(result["source"]["cause"], request["seq"]);
        assert_eq!(result["details"]["changed"], true, "{method} {result}");
        if key == Key::C {
            check(&rows, "save", "keyboard");
            check(&rows, "save_complete", "keyboard");
        }
    }
    let dir = comment_dir("replay_comment");
    let mut app = comment_app(&ctx, dir.as_ref(), false);
    app.start_test_action_log(&ctx, dir.join("comment"));
    app.views[0].select(0, false);
    key_down(&ctx, &mut app, Key::M);
    key_up(&ctx, &mut app, Key::M);
    until_saved(&ctx, &mut app);
    check(&read(&mut app), "comment_add", "keyboard");
}

#[test]
fn named_scene_click_is_one_edit_and_undo_redo_restore_view_state() {
    let ctx = egui::Context::default();
    let (_dir, mut app) = fixture(&ctx);
    app.marker_ui[0].labeling.fragment = false;
    let before = app.views[0].edit_selection_state();
    let undo_count = steps(&app, 0).0;
    let old_b = marker_on_screen(&app, 1);
    click_at(&ctx, &mut app, old_b);
    wait(&ctx, &mut app, |app| !app.marker_job_running(0));
    assert_eq!(steps(&app, 0), (undo_count + 1, 0), "{:?}", app.takm_note);
    assert_eq!(app.views[0].armed_label, Some(KEY_B));
    let after = app.views[0].edit_selection_state();
    let edited = snapshot(&app);
    let displaced = edited.tracks().find(|track| track.label.is_none()).unwrap();
    let uid = displaced.uid;
    assert_eq!(displaced.samples.len(), 3);
    assert_eq!(app.views[0].primary, Some(1), "collision keeps clicked B in the readout");
    assert!(app
        .takm_note
        .as_ref()
        .unwrap()
        .0
        .contains("3 to Unlabeled"));

    undo_key(&ctx, &mut app);
    wait(&ctx, &mut app, |app| app.views[0].edit_refresh.is_none());
    let original = snapshot(&app);
    assert!(original.track(&uid).is_none());
    assert_eq!(app.views[0].edit_selection_state(), before);
    for (from, to) in [(A, uid), (B, A)] {
        for sample in edited
            .track(&to)
            .unwrap()
            .samples
            .iter()
            .filter(|s| [3, 5, 7].contains(&s.frame()))
        {
            assert!(original.track(&from).unwrap().samples.contains(sample));
        }
    }

    redo_key(&ctx, &mut app);
    wait(&ctx, &mut app, |app| app.views[0].edit_refresh.is_none());
    assert_eq!(app.views[0].edit_selection_state(), after);
    assert_eq!(snapshot(&app).track(&uid), edited.track(&uid));
    assert_eq!(steps(&app, 0), (undo_count + 1, 0));
}

#[test]
fn yellow_overrides_fragment_for_label_and_unlabel_until_cleared() {
    for (release, yellow) in [(false, true), (true, true), (false, false), (true, false)] {
        let ctx = egui::Context::default();
        let (_dir, mut app) = fixture(&ctx);
        if !yellow {
            app.views[0].range = None;
        }
        let state = &mut app.marker_ui[0].labeling;
        assert_eq!((state.fragment, state.spike_limit, state.gap_limit), (true, 45, 10));
        state.gap_limit = 0;
        let before = steps(&app, 0).0;
        if release {
            app.unlabel_selected(&ctx, 0);
        } else {
            let b = marker_on_screen(&app, 1);
            click_at(&ctx, &mut app, b);
        }
        wait(&ctx, &mut app, |app| !app.marker_job_running(0));
        assert_eq!(steps(&app, 0).0, before + 1, "{:?}", app.takm_note);
        // A lacks frame 6, B lacks frame 4. Anchor 5, yellow 3..7.
        let source = if release { A } else { B };
        let edited = snapshot(&app);
        let kept: Vec<_> = edited.track(&source).unwrap().samples.iter().map(|s| s.frame()).collect();
        if yellow {
            assert_eq!(kept, [0, 1, 2, 8, 9, 10, 11, 12]);
        } else {
            assert_eq!(kept, if release { (7..=12).collect::<Vec<_>>() } else { (0..4).collect() });
        }
        undo_key(&ctx, &mut app);
        wait(&ctx, &mut app, |app| app.views[0].edit_refresh.is_none());
        assert_eq!(snapshot(&app).track(&source).unwrap().samples.len(), 12);
    }
}

#[test]
fn selected_all_without_yellow_moves_the_whole_track() {
    let ctx = egui::Context::default();
    let (_dir, mut app) = fixture(&ctx);
    app.views[0].range = None;
    app.marker_ui[0].labeling.fragment = false;
    app.marker_ui[0].labeling.gap_limit = 0;
    let point = marker_on_screen(&app, 1);
    click_at(&ctx, &mut app, point);
    wait(&ctx, &mut app, |app| !app.marker_job_running(0));
    let edited = snapshot(&app);
    assert!(edited.track(&B).unwrap().samples.is_empty());
    assert_eq!(edited.track(&A).unwrap().samples.len(), 13);
}

#[test]
fn same_label_click_advances_as_one_action_and_no_document_edit() {
    let ctx = egui::Context::default();
    let (_dir, mut app) = fixture(&ctx);
    let before = app.views[0].edit_selection_state();
    let revision = snapshot(&app).revision();
    let acts = app.history.actions.len();
    let point = marker_on_screen(&app, 0);
    click_at(&ctx, &mut app, point);
    assert_eq!(app.takm_note.as_ref().unwrap().0, "Label · A · already set");
    let mut after = before.clone();
    after.armed_label = Some(KEY_B);
    assert_eq!(app.views[0].edit_selection_state(), after);
    assert_eq!((app.history.actions.len(), steps(&app, 0)), (acts + 1, (0, 0)));
    assert_eq!(snapshot(&app).revision(), revision);
    assert!(!snapshot(&app).is_loaded(), "confirmation needs no edit preparation");
    assert!(!app.views[0].marker_dirty());
    assert!(!app.marker_job_running(0));
}

#[test]
fn same_label_next_missing_skips_present_labels() {
    let ctx = egui::Context::default();
    let (_dir, mut app) = fixture_from(&ctx, tak_core::sample_tak::sample_tak_for_label_walk());
    app.settings.labeling_increment = IncrementMode::NextMissing;
    app.views[0].pb.set_frame(8, 0.0);
    app.views[0].set_range(8, 8);
    frame_with(&ctx, &mut app, vec![]);
    app.quiet();
    let data = app.views[0].data.as_ref().unwrap();
    assert!(data.markers[1].present(8));
    assert!(!data.markers[2].present(8));
    let point = marker_on_screen(&app, 0);
    click_at(&ctx, &mut app, point);
    assert_eq!(app.views[0].armed_label, Some(key(3)));
    assert!(!app.views[0].marker_dirty());
}

#[test]
fn same_label_stay_and_last_row_keep_the_label_without_history() {
    for (mode, at, key, status) in [
        (IncrementMode::Stay, 0, KEY_A, "Label · A · already set"),
        (IncrementMode::Next, 1, KEY_B, "Label · B · already set · No next label"),
        (IncrementMode::NextMissing, 0, KEY_A, "Label · A · already set · No next label"),
    ] {
        let ctx = egui::Context::default();
        let (_dir, mut app) = fixture(&ctx);
        app.settings.labeling_increment = mode;
        app.views[0].armed_label = Some(key);
        app.observe(false);
        let acts = app.history.actions.len();
        let point = marker_on_screen(&app, at);
        click_at(&ctx, &mut app, point);
        assert_eq!(app.takm_note.as_ref().unwrap().0, status);
        assert_eq!(app.views[0].armed_label, Some(key));
        assert_eq!(app.history.actions.len(), acts);
        assert!(!app.views[0].marker_dirty());
    }
}

#[test]
fn same_label_hidden_target_starts_before_first_visible_row() {
    let ctx = egui::Context::default();
    let (_dir, mut app) = fixture(&ctx);
    app.views[0].labels.filter = "A".into();
    app.views[0].armed_label = Some(KEY_B);
    app.refresh_marker_ui(0);
    assert_eq!(crate::ui::labeling::visible_labels(&app.marker_ui[0].labeling), [KEY_A]);
    app.observe(false);
    let point = marker_on_screen(&app, 1);
    click_at(&ctx, &mut app, point);
    assert_eq!(app.views[0].armed_label, Some(KEY_A));
    assert!(!app.views[0].marker_dirty());
}

#[test]
fn same_label_confirms_only_when_a_point_exists_in_scope() {
    for (fragment, range, forward, expected, status) in [
        (false, (6, 6), true, KEY_A, "선택한 범위에 바꿀 점이 없어요."),
        (false, (7, 7), false, KEY_A, "선택한 범위에 바꿀 점이 없어요."),
        (false, (7, 7), true, KEY_B, "Label · A · already set"),
        (true, (6, 6), true, KEY_A, "선택한 범위에 바꿀 점이 없어요."),
        (true, (7, 7), false, KEY_A, "선택한 범위에 바꿀 점이 없어요."),
        (true, (7, 7), true, KEY_B, "Label · A · already set"),
    ] {
        let ctx = egui::Context::default();
        let (_dir, mut app) = fixture(&ctx);
        app.marker_ui[0].labeling.fragment = fragment;
        app.marker_ui[0].labeling.forward = forward;
        app.views[0].set_range(range.0, range.1);
        app.observe(false);
        let count = app.history.actions.len();
        let point = marker_on_screen(&app, 0);
        click_at(&ctx, &mut app, point);
        assert_eq!(app.takm_note.as_ref().unwrap().0, status);
        assert_eq!(app.views[0].armed_label, Some(expected));
        assert_eq!(app.history.actions.len(), count + usize::from(expected != KEY_A));
        assert!(!snapshot(&app).is_loaded());
        assert!(!app.views[0].marker_dirty());
    }
}

#[test]
fn five_scene_clicks_reach_sixth_label_with_three_document_edits() {
    let ctx = egui::Context::default();
    let (_dir, mut app) = fixture_from(&ctx, tak_core::sample_tak::sample_tak_for_label_walk());
    app.settings.graph_float = false;
    let clicked_position = |app: &TakViewerApp, marker: usize| {
        app.views[0].data.as_ref().unwrap().markers[marker].position(5).unwrap()
    };
    // Assign C's point to B, then assign the displaced B point to C.
    let positions = [0, 2, 1, 3, 6].map(|marker| clicked_position(&app, marker));
    // Frame both ends of the fixture, including the farthest Unlabeled point.
    let view = &mut app.views[0];
    view.cam.frame_box(positions[0], positions[4], view.scene_rect.aspect_ratio());
    frame_with(&ctx, &mut app, vec![]);
    app.quiet();
    let acts = app.history.actions.len();
    let edits = [false, true, true, false, true];
    let mut revisions = vec![snapshot(&app).revision()];
    for (index, position) in positions.into_iter().enumerate() {
        idle(&ctx, &mut app);
        assert_eq!(app.views[0].armed_label, Some(key(index as i32 + 1)));
        let data = app.views[0].data.as_ref().unwrap();
        let marker = data.markers.iter().position(|m| m.position(5) == Some(position)).unwrap();
        let point = marker_on_screen(&app, marker);
        assert!(app.views[0].scene_rect.contains(point), "click {} is outside 3D", index + 1);
        click_at(&ctx, &mut app, point);
        if edits[index] {
            wait_for_close_edit(&ctx, &mut app, revisions[index]);
        }
        assert_eq!(app.views[0].armed_label, Some(key(index as i32 + 2)), "{:?}", app.takm_note);
        assert_eq!(app.history.actions.len(), acts + index + 1);
        revisions.push(snapshot(&app).revision());
    }
    for (pair, edited) in revisions.windows(2).zip(edits) {
        assert_eq!(pair[0] != pair[1], edited);
    }
    assert_eq!(app.history.kinds(), ["MarkerEdit"; 3]);
    // Undo the three edits. Each must be one history entry, with its armed row.
    for index in (0..5).rev().filter(|&index| edits[index]) {
        undo_key(&ctx, &mut app);
        close_wait_until(&ctx, &mut app, |app| {
            let view = &app.views[0];
            view.data.as_ref().unwrap().edit_revision == Some(revisions[index])
                && view.edit_refresh.is_none()
        });
        assert_eq!(app.views[0].armed_label, Some(key(index as i32 + 1)));
        assert_eq!(snapshot(&app).revision(), revisions[index]);
    }
    assert!(!app.views[0].marker_dirty());
}

#[test]
fn select_mode_and_modifier_clicks_only_select() {
    for (mode, modifiers) in [
        (LabelingMode::Select, Modifiers::NONE),
        (LabelingMode::QuickLabel, Modifiers::SHIFT),
        (LabelingMode::QuickLabel, ctrl()),
        (LabelingMode::QuickLabel, Modifiers::ALT),
    ] {
        let ctx = egui::Context::default();
        let (_dir, mut app) = fixture(&ctx);
        app.labeling_mode = mode;
        let point = marker_on_screen(&app, 1);
        click_with(&ctx, &mut app, point, modifiers);
        assert_eq!(app.views[0].armed_label, Some(KEY_A));
        assert_eq!(app.views[0].primary, Some(1));
        assert!(!snapshot(&app).is_loaded());
        assert!(!app.marker_job_running(0));
    }
}
