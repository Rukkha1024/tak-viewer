use super::*;
use eframe::egui::{Event, PointerButton, Pos2, Rect, Shape};
use tak_core::edit::{EditDocument, PreparedInput, RawSample, RawTrack};

mod save_during_edit;

#[test]
fn markersets_move_menu_and_delete_each_undo_once() {
    let ctx = egui::Context::default();
    ctx.style_mut(|s| s.animation_time = 0.0);
    let (_dir, mut app) = fixture_from(&ctx, tak_core::sample_tak::sample_tak_for_definitions());
    app.show_pane(Pane::Markersets);
    for _ in 0..4 { frame_with(&ctx, &mut app, vec![]); }
    app.quiet();
    for (item, position) in [
        ("Move To Bottom", Some(2)), ("Move Up", Some(1)),
        ("Move To Top", Some(0)), ("Move Down", Some(1)), ("Delete", None),
    ] {
        let index = |a: &TakViewerApp| a.views[0].data.as_ref().unwrap().take.label_groups[0]
            .labels.iter().position(|r| r.0 == "Empty");
        let before = index(&app);
        let n = steps(&app, 0).0;
        let at = menu_item(&frame_with(&ctx, &mut app, vec![]), "Empty").center();
        frame_with(&ctx, &mut app, vec![Event::PointerMoved(at)]);
        for pressed in [true, false] {
            frame_with(&ctx, &mut app, vec![Event::PointerButton {
                pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE,
            }]);
        }
        frame_with(&ctx, &mut app, vec![]);
        let action = menu_item(&frame_with(&ctx, &mut app, vec![]), item).center();
        click_at(&ctx, &mut app, action);
        wait(&ctx, &mut app, |a| !a.marker_job_running(0) && a.views[0].edit_refresh.is_none());
        assert_eq!(index(&app), position, "{item}: {:?}", app.takm_note);
        assert_eq!(steps(&app, 0).0, n + 1);
        undo_key(&ctx, &mut app);
        wait(&ctx, &mut app, |a| a.views[0].edit_refresh.is_none());
        assert_eq!(index(&app), before);
        redo_key(&ctx, &mut app);
        wait(&ctx, &mut app, |a| a.views[0].edit_refresh.is_none());
        assert_eq!(index(&app), position);
    }
}


pub(super) fn menu_item(output: &egui::FullOutput, name: &str) -> Rect {
    fn find(shape: &Shape, name: &str) -> Option<Rect> {
        match shape {
            Shape::Text(text) if text.galley.text() == name => {
                Some(Rect::from_min_size(text.pos, text.galley.size()))
            }
            Shape::Vec(items) => items.iter().find_map(|shape| find(shape, name)),
            _ => None,
        }
    }
    output
        .shapes
        .iter()
        .rev()
        .find_map(|shape| find(&shape.shape, name))
        .unwrap_or_else(|| panic!("missing menu item {name}"))
}

pub(super) fn open(ctx: &egui::Context, app: &mut TakViewerApp, at: Pos2) -> egui::FullOutput {
    let button = |pressed| Event::PointerButton {
        pos: at,
        button: PointerButton::Secondary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    frame_with(ctx, app, vec![Event::PointerMoved(at)]);
    frame_with(ctx, app, vec![button(true)]);
    frame_with(ctx, app, vec![button(false)]);
    assert!(app.scene_marker_menu.is_open());
    frame_with(ctx, app, vec![])
}

pub(super) fn hover(ctx: &egui::Context, app: &mut TakViewerApp, at: Pos2) -> egui::FullOutput {
    frame_with(ctx, app, vec![Event::PointerMoved(at)]);
    frame_with(ctx, app, vec![])
}

fn sample(track: &RawTrack, frame: u32) -> Option<RawSample> {
    track
        .samples
        .iter()
        .find(|sample| sample.frame() == frame)
        .copied()
}

fn read_saved(path: PathBuf) -> DocumentSnapshot {
    let (prepared, _) = PreparedInput::read_from_path(&path).unwrap();
    let mut document = EditDocument::unloaded(path);
    document
        .install_prepared(document.revision(), prepared)
        .unwrap();
    document.snapshot()
}

fn assert_same_tracks(left: &DocumentSnapshot, right: &DocumentSnapshot) {
    assert_eq!(left.tracks().count(), right.tracks().count());
    for track in left.tracks() {
        let other = right.track(&track.uid).expect("same UID");
        assert_eq!(track.label, other.label);
        assert_eq!(track.samples, other.samples, "exact 16-byte samples");
    }
}

fn save_and_read(
    ctx: &egui::Context,
    app: &mut TakViewerApp,
    path: PathBuf,
) -> DocumentSnapshot {
    app.save_markers(ctx, 0, false, false);
    wait(ctx, app, |app| !app.marker_saving(0));
    assert!(!app.views[0].marker_dirty(), "{:?}", app.takm_note);
    read_saved(path)
}

#[test]
fn free_row_remove_marker_immediate_and_undo() {
    let ctx = egui::Context::default();
    let (dir, mut app) = fixture_from(&ctx, tak_core::sample_tak::sample_tak_for_label_walk());
    let before = read_saved(dir.join("labels.takm"));
    app.views[0].range = None;
    app.views[0].select(6, false);
    app.quiet();
    app.labeling_action(&ctx, 0, crate::ui::labeling::LabelingAction::RemoveMarker);
    assert!(app.marker_job_running(0));
    wait(&ctx, &mut app, |app| !app.marker_job_running(0));
    let edited = snapshot(&app);
    let track = edited.track(&[7; 16]).unwrap();
    assert_eq!(track.samples.len(), 12);
    assert!(sample(track, 5).is_none());
    undo_key(&ctx, &mut app);
    wait(&ctx, &mut app, |app| app.views[0].edit_refresh.is_none());
    assert_same_tracks(&snapshot(&app), &before);
}

#[test]
fn ranged_delete_immediate_and_undo() {
    check_immediate_delete(Some((3, 7)));
}

#[test]
fn whole_take_delete_immediate_and_undo() {
    check_immediate_delete(None);
}

fn check_immediate_delete(range: Option<(i64, i64)>) {
    let ctx = egui::Context::default();
    let (dir, mut app) = fixture(&ctx);
    app.views[0].range = range;
    app.views[0].select(0, false);
    app.views[0].select(1, true);
    app.quiet();
    let before = read_saved(dir.join("labels.takm"));
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Delete)]);
    assert!(app.marker_job_running(0), "Delete should start without confirmation");
    wait(&ctx, &mut app, |app| !app.marker_job_running(0));
    let edited = snapshot(&app);
    for uid in [A, B] {
        let original = before.track(&uid).unwrap();
        let track = edited.track(&uid).unwrap();
        assert_eq!(track.label, original.label);
        let kept = original.samples.iter().filter(|s| {
            range.is_some_and(|(first, last)| !(first..=last).contains(&i64::from(s.frame())))
        });
        assert!(track.samples.iter().eq(kept));
    }
    undo_key(&ctx, &mut app);
    wait(&ctx, &mut app, |app| app.views[0].edit_refresh.is_none());
    assert_same_tracks(&snapshot(&app), &before);
}

// Motive live2 §5, shots 35, 37 and 39. Test actual nested menus.

// Live2 §6 shots 107–117. Both toolbar buttons act on the same split.
fn check_merge(ctx: &egui::Context, app: &mut TakViewerApp, named: Uid) {
    let settled = |app: &TakViewerApp| !app.marker_job_running(0) && app.views[0].edit_refresh.is_none();
    let split = snapshot(app);
    let free = *split.track_order().last().unwrap();
    let mut expected = split.track(&named).unwrap().samples.to_vec();
    expected.extend_from_slice(&split.track(&free).unwrap().samples);
    expected.sort_by_key(|s| s.frame());
    app.set_graph_float(false);
    set_graph(app, graph::tracks::Layout::Tracks);
    app.views[0].range = None;
    for (button, dest, source) in [("Merge Up", named, free), ("Merge Down", free, named)] {
        for (uid, additive) in [(free, false), (named, true)] {
            let idx = app.views[0].data.as_ref().unwrap().markers.iter().position(|m| m.uid == uid).unwrap();
            app.views[0].select(idx, additive);
        }
        app.quiet();
        frame_with(ctx, app, vec![]);
        let out = frame_with(ctx, app, vec![]);
        let before = steps(app, 0).0;
        click_at(ctx, app, menu_item(&out, button).center());
        wait(ctx, app, settled);
        assert_eq!(steps(app, 0), (before + 1, 0), "{button} {:?}", app.takm_note);
        let merged = snapshot(app);
        assert_eq!(merged.track(&dest).unwrap().samples.as_ref(), expected);
        assert!(merged.track(&source).is_none_or(|t| t.samples.is_empty()));
        assert_eq!(app.views[0].edit_selection_state().order, [dest]);
        undo_key(ctx, app);
        wait(ctx, app, settled);
        assert_same_tracks(&snapshot(app), &split);
        assert_eq!(app.views[0].edit_selection_state().order, [free, named]);
    }
}

#[test]
fn edit1214_live2_section6_merge_and_undo() {
    let ctx = egui::Context::default();
    let (_dir, mut app) = fixture(&ctx);
    app.marker_ui[0].labeling.fragment = false;
    app.unlabel_selected(&ctx, 0);
    wait(&ctx, &mut app, |app| !app.marker_job_running(0));
    check_merge(&ctx, &mut app, A);
    // Live2 §6 did not test bounds or collisions. Preserve both records on overlap.
    let split = snapshot(&app);
    let free = *split.track_order().last().unwrap();
    let frame = split.track(&free).unwrap().samples[0].frame();
    app.views[0].set_range(frame.into(), frame.into());
    app.merge_selected_tracks(&ctx, 0, true);
    wait(&ctx, &mut app, |app| !app.marker_job_running(0));
    let partial = snapshot(&app);
    assert_eq!(sample(partial.track(&A).unwrap(), frame), sample(split.track(&free).unwrap(), frame));
    assert_eq!(partial.track(&free).unwrap().samples.len() + 1, split.track(&free).unwrap().samples.len());
    let mut selection = app.views[0].edit_selection_state();
    selection.order = vec![B, free];
    selection.selected = [B, free].into();
    selection.primary = Some(free);
    let editor = tak_core::edit::label::LabelEditor::new();
    assert!(matches!(tak_core::edit::label::merge_tracks(&editor, &split, selection, B, None, true),
        Err(tak_core::edit::EditError::Other(msg)) if msg.contains("겹쳐")));
}

#[test]
fn live3_named_merge() {
    check_named_merge(tak_core::sample_tak::sample_tak_for_label_assignments(), false);
}


fn check_named_merge(bytes: Vec<u8>, survey: bool) {
    let ctx = egui::Context::default();
    let (dir, mut app) = fixture_from(&ctx, bytes);
    let markers = &app.views[0].data.as_ref().unwrap().markers;
    let index = |uid, name| markers.iter().position(|m|
        if survey { m.name == name } else { m.uid == uid }).unwrap();
    let (top, bottom) = (index(A, "CLAV"), index(B, "STRN"));
    assert!(top < bottom);
    let (upper, lower) = (markers[top].uid, markers[bottom].uid);
    let original = read_saved(dir.join("labels.takm"));
    if survey {
        assert_eq!(original.track(&upper).unwrap().samples.len(), 1937);
        assert_eq!(original.track(&lower).unwrap().samples.len(), 1959);
    }
    app.set_graph_float(false);
    set_graph(&mut app, graph::tracks::Layout::Tracks);
    app.views[0].armed_label = None;
    let settled = |app: &TakViewerApp| !app.marker_job_running(0) && app.views[0].edit_refresh.is_none();
    for (first, second, bounded) in [(top, bottom, false), (bottom, top, false), (top, bottom, true)] {
        for (button, keep, release) in [("Merge Up", upper, lower), ("Merge Down", lower, upper)] {
            let view = &mut app.views[0];
            view.range = None;
            if bounded {
                if survey { view.set_range(0, 1); } else { view.set_range(3, 7); }
            }
            view.pb.set_frame(if survey { 0 } else { 5 }, 0.0);
            view.select(first, false);
            view.select(second, true);
            let picks = view.edit_selection_state();
            app.quiet();
            frame_with(&ctx, &mut app, vec![]);
            let out = frame_with(&ctx, &mut app, vec![]);
            let before = steps(&app, 0).0;
            click_at(&ctx, &mut app, menu_item(&out, button).center());
            wait(&ctx, &mut app, settled);
            assert_eq!(steps(&app, 0), (before + 1, 0), "{button} {:?}", app.takm_note);
            let merged = snapshot(&app);
            let src = original.track(&release).unwrap();
            let dest = original.track(&keep).unwrap();
            let mut expected = dest.samples.to_vec();
            let mut outside = Vec::new();
            let mut overlaps = Vec::new();
            for &s in src.samples.iter() {
                let inside = if survey { s.frame() <= 1 } else { (3..=7).contains(&s.frame()) };
                if bounded && !inside { outside.push(s); }
                // Live3 §6 inferred XYZ policy. Keep destination bytes on collision.
                else if sample(dest, s.frame()).is_some() { overlaps.push(s); }
                else { expected.push(s); }
            }
            expected.sort_by_key(|s| s.frame());
            assert!(!overlaps.is_empty());
            if survey && bounded { assert_eq!(overlaps.len(), 1); }
            let free = merged.tracks().find(|t| t.name == format!("FKA-{}", src.name)).unwrap();
            assert!(free.label.is_none());
            assert_eq!(free.samples.as_ref(), overlaps);
            assert_eq!(merged.track(&release).unwrap().samples.as_ref(), outside);
            assert_eq!(merged.track(&keep).unwrap().samples.as_ref(), expected);
            assert_eq!(app.views[0].edit_selection_state().order, [keep]);
            undo_key(&ctx, &mut app);
            wait(&ctx, &mut app, settled);
            assert_same_tracks(&snapshot(&app), &original);
            assert_eq!(app.views[0].edit_selection_state().order, picks.order);
            assert_eq!(app.views[0].edit_selection_state().primary, picks.primary);
            if bounded && keep == lower {
                redo_key(&ctx, &mut app);
                wait(&ctx, &mut app, settled);
                assert_same_tracks(&snapshot(&app), &merged);
                let saved = save_and_read(&ctx, &mut app, dir.join("labels.takm"));
                assert_same_tracks(&saved, &merged);
            }
        }
    }
}

// Motive live2 §2, shots 45–53 and 63. Only edit a temporary TAKM.

// Motive live2 §2, shots 56, 71 and 77. Pick B before A despite UID order.
#[test]
fn live2_release_order_suffix_and_relabel() {
    let ctx = egui::Context::default();
    let (dir, mut app) = fixture(&ctx);
    app.marker_ui[0].labeling.fragment = false;
    let names = |doc: &DocumentSnapshot| doc.track_order().iter()
        .filter_map(|id| doc.track(id)).filter(|t| t.label.is_none())
        .map(|t| t.name.clone()).collect::<Vec<_>>();
    app.views[0].select(1, false);
    app.views[0].select(0, true);
    app.unlabel_selected(&ctx, 0);
    wait(&ctx, &mut app, |app| !app.marker_job_running(0));
    let first = snapshot(&app);
    assert_eq!(names(&first), ["FKA-B", "FKA-A"]);
    app.views[0].set_range(8, 9);
    app.views[0].pb.set_frame(8, 0.0);
    app.views[0].select(1, false);
    app.unlabel_selected(&ctx, 0);
    wait(&ctx, &mut app, |app| !app.marker_job_running(0));
    let second = snapshot(&app);
    assert_eq!(names(&second), ["FKA-B", "FKA-A", "FKA-B (2)"]);
    app.assign_label_to_point(&ctx, 0, *second.track_order().last().unwrap(), KEY_B);
    wait(&ctx, &mut app, |app| !app.marker_job_running(0));
    assert_eq!(names(&snapshot(&app)), names(&first));
    undo_key(&ctx, &mut app);
    wait(&ctx, &mut app, |app| app.views[0].edit_refresh.is_none());
    assert_eq!(names(&snapshot(&app)), names(&second));
    let saved = save_and_read(&ctx, &mut app, dir.join("labels.takm"));
    assert_eq!(names(&saved), names(&second));
    assert_same_tracks(&saved, &second);
}

pub(super) fn label_pane(ctx: &egui::Context, app: &mut TakViewerApp, width: f32, events: Vec<Event>) -> egui::FullOutput {
    ctx.run(egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(width, 900.0))),
        events, ..Default::default()
    }, |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| app.labeling_tab(ui));
    })
}


#[test]
fn select_stage_free_center() {
    let ctx = egui::Context::default();
    let (_dir, mut app) = fixture(&ctx);
    app.label_sample(&ctx, 0, B);
    wait(&ctx, &mut app, |a| !a.marker_job_running(0) && a.views[0].edit_refresh.is_none());
    check_center(&ctx, &mut app, "FKA-B");
}


#[test]
fn select_stage_named_center() {
    let ctx = egui::Context::default();
    let (_dir, mut app) = fixture(&ctx);
    check_center(&ctx, &mut app, "B");
}

fn check_center(ctx: &egui::Context, app: &mut TakViewerApp, name: &str) {
    let at = menu_item(&label_pane(ctx, app, 440., vec![]), name).center();
    label_pane(ctx, app, 440., vec![Event::PointerMoved(at)]);
    app.views[0].cam.pivot.x = 42.;
    for _ in 0..2 {
        for pressed in [true, false] {
            label_pane(ctx, app, 440., vec![Event::PointerButton {
                pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE,
            }]);
        }
    }
    let view = &app.views[0];
    let marker = &view.data.as_ref().unwrap().markers[view.primary.unwrap()];
    assert_eq!(marker.name, name);
    let point = marker.position(view.pb.frame).unwrap();
    assert!((view.cam.pivot.x - point.x).abs() < 1e-5);
    assert!((view.cam.pivot.y - point.y).abs() < 1e-5);
    assert!((view.cam.pivot.z - point.z).abs() < 1e-5);
}

// Motive live2 §3. Click B with A armed. Preserve displaced A bytes under FKA-B.
#[test]
fn live2_collision_uses_clicked_name() {
    let ctx = egui::Context::default();
    let (dir, mut app) = fixture(&ctx);
    app.marker_ui[0].labeling.fragment = false;
    let original = read_saved(dir.join("labels.takm"));
    app.label_sample(&ctx, 0, B);
    wait(&ctx, &mut app, |app| !app.marker_job_running(0));
    let edited = save_and_read(&ctx, &mut app, dir.join("labels.takm"));
    let free = edited.tracks().find(|t| t.label.is_none()).unwrap();
    assert_eq!(free.name, "FKA-B");
    for f in 2..=8 {
        let a = sample(original.track(&A).unwrap(), f);
        let b = sample(original.track(&B).unwrap(), f);
        let moved = (3..=7).contains(&f) && b.is_some();
        assert_eq!(sample(edited.track(&A).unwrap(), f), if moved { b } else { a });
        assert_eq!(sample(edited.track(&B).unwrap(), f), if moved { None } else { b });
        assert_eq!(sample(free, f), if moved { a } else { None });
    }
}

#[test]
fn live2_named_point_menu_disables_label_and_omits_remove() {
    let ctx = egui::Context::default();
    let (_dir, mut app) = fixture(&ctx);
    app.settings.graph_float = false;
    frame_with(&ctx, &mut app, vec![]);
    let point = marker_on_screen(&app, 0);
    let output = open(&ctx, &mut app, point);
    let label = menu_item(&output, "Label Marker");
    assert!(menu_item(&output, "Marker Info").top() < label.top());
    assert!(label.top() < menu_item(&output, "Unlabel Marker(s)").top());
    assert!(text_rects(&output, "Remove Marker").is_empty());
    let hover = hover(&ctx, &mut app, label.center());
    assert_eq!(text_rects(&hover, "A").len(), text_rects(&output, "A").len());
    assert!(!app.views[0].marker_dirty());
}

enum LabelClick { Named, Free, FreeMenu }

#[test]
fn free_click_and_menu_cross_both_breaks_but_named_click_stops() {
    check_broken_track(LabelClick::Named, None, true, &[5]);
    check_broken_track(LabelClick::Free, None, true, &[4, 5, 17, 18]);
    check_broken_track(LabelClick::FreeMenu, None, true, &[4, 5, 17, 18]);
}

#[test]
fn yellow_and_direction_still_clip_free_tracks() {
    check_broken_track(LabelClick::Free, Some((5, 17)), true, &[5, 17]);
    check_broken_track(LabelClick::Free, None, false, &[5, 17, 18]);
}

fn check_broken_track(click: LabelClick, range: Option<(i64, i64)>, backward: bool, moved: &[u32]) {
    let ctx = egui::Context::default();
    // Click frame 5. A 100 mm jump precedes it and 11 missing frames follow it.
    let bytes = tak_core::sample_tak::sample_full_body_tak(19, |name, frame| {
        if name != "LKNE" { return Some([500., 1000., 0.]); }
        match frame {
            4 => Some([100., 1000., 0.]),
            5 | 17 | 18 => Some([0., 1000., 0.]),
            _ => None,
        }
    });
    let (dir, mut app) = fixture_from(&ctx, bytes);
    app.settings.graph_float = false;
    app.settings.scene.unlabeled = true;
    let settled = |a: &TakViewerApp| !a.marker_job_running(0) && a.views[0].edit_refresh.is_none();
    let free = !matches!(click, LabelClick::Named);
    let before = if free {
        let knee = app.views[0].data.as_ref().unwrap().markers.iter().position(|m| m.name == "LKNE").unwrap();
        app.views[0].select(knee, false);
        app.views[0].set_range(0, 18);
        app.unlabel_selected(&ctx, 0);
        wait(&ctx, &mut app, settled);
        snapshot(&app)
    } else {
        read_saved(dir.join("labels.takm"))
    };
    let view = &mut app.views[0];
    let markers = &view.data.as_ref().unwrap().markers;
    let name = if free { "FKA-LKNE" } else { "LKNE" };
    let index = markers.iter().position(|m| m.name == name).unwrap();
    let source = before.track(&markers[index].uid).unwrap();
    let target = markers.iter().find(|m| m.name == "RKNE").unwrap();
    let dest = target.uid;
    view.armed_label = Some(LabelKey { parent: target.parent.unwrap(), slot: target.slot.unwrap() });
    view.cam.pivot = markers[index].position(5).unwrap();
    view.cam.distance = 1.;
    view.select(index, false);
    view.range = range;
    app.marker_ui[0].labeling.backward = backward;
    idle(&ctx, &mut app);
    assert!(app.marker_ui[0].labeling.fragment);
    let count = steps(&app, 0).0;
    let point = marker_on_screen(&app, index);
    if matches!(click, LabelClick::FreeMenu) {
        let root = open(&ctx, &mut app, point);
        let labels = hover(&ctx, &mut app, menu_item(&root, "Label Marker").center());
        let group = menu_item(&labels, "Sample person").center();
        hover(&ctx, &mut app, group);
        let names = hover(&ctx, &mut app, group);
        click_at(&ctx, &mut app, menu_item(&names, "RKNE").center());
    } else {
        click_at(&ctx, &mut app, point);
    }
    wait(&ctx, &mut app, settled);
    assert_eq!(steps(&app, 0), (count + 1, 0), "{:?}", app.takm_note);
    assert!(app.marker_ui[0].labeling.fragment);
    let after = snapshot(&app);
    let displaced = after.tracks().find(|t| before.track(&t.uid).is_none()).unwrap();
    assert!(displaced.label.is_none());
    for frame in 0..=18 {
        let assign = moved.contains(&frame);
        let expected = if assign { source } else { before.track(&dest).unwrap() };
        assert_eq!(sample(after.track(&dest).unwrap(), frame), sample(expected, frame), "{name} at {frame}");
        assert_eq!(sample(displaced, frame), if assign { sample(before.track(&dest).unwrap(), frame) } else { None });
        let kept = after.track(&source.uid).and_then(|t| sample(t, frame));
        assert_eq!(kept, if assign { None } else { sample(source, frame) });
    }
    undo_key(&ctx, &mut app);
    wait(&ctx, &mut app, settled);
    assert_same_tracks(&snapshot(&app), &before);
}

#[test]
fn marker_menu_label_matches_quicklabel_bytes_and_keeps_the_armed_label() {
    let ctx = egui::Context::default();
    let (dir, mut app) = fixture_from(&ctx, tak_core::sample_tak::sample_tak_for_label_walk());
    assert!(app.marker_ui[0].labeling.fragment);
    app.settings.scene.unlabeled = true;
    app.settings.graph_float = false;
    let path = dir.join("labels.takm");
    let original = read_saved(path.clone());
    app.views[0].select(6, false);
    app.views[0].cam.pivot = app.views[0].data.as_ref().unwrap().markers[6].position(5).unwrap();
    app.views[0].armed_label = Some(KEY_B);
    frame_with(&ctx, &mut app, vec![]);
    app.quiet();

    let before_count = steps(&app, 0).0;
    let before_selection = app.views[0].edit_selection_state();
    let point = marker_on_screen(&app, 6);
    let output = open(&ctx, &mut app, point);
    assert_eq!(app.views[0].edit_selection_state(), before_selection);
    menu_item(&output, "Selected Markers (1)");

    let submenu = hover(&ctx, &mut app, menu_item(&output, "Label Marker").center());
    let destination = menu_item(&submenu, "A").center();
    app.start_test_action_log(&ctx, dir.join("label_log"));
    click_at(&ctx, &mut app, destination);
    app.assert_one_menu_click();
    wait(&ctx, &mut app, |app| !app.marker_job_running(0));
    assert_eq!(steps(&app, 0), (before_count + 1, 0), "{:?}", app.takm_note);
    let edited = snapshot(&app);
    let after_selection = app.views[0].edit_selection_state();
    assert_eq!(app.views[0].armed_label, Some(KEY_B));

    let source = original.track(&[7; 16]).unwrap();
    let target = original.track(&A).unwrap();
    let displaced = edited.tracks().find(|track| track.label.is_none() && sample(track, 5).is_some()).unwrap();
    for frame in [3, 5, 7] {
        assert_eq!(
            sample(edited.track(&A).unwrap(), frame),
            sample(source, frame)
        );
        assert_eq!(sample(displaced, frame), sample(target, frame));
    }
    assert_eq!(sample(edited.track(&A).unwrap(), 4), sample(source, 4));
    assert_eq!(sample(edited.track(&[7; 16]).unwrap(), 8), sample(source, 8));
    undo_key(&ctx, &mut app);
    wait(&ctx, &mut app, |app| app.views[0].edit_refresh.is_none());
    assert_same_tracks(&snapshot(&app), &original);
    assert_eq!(app.views[0].edit_selection_state(), before_selection);
    redo_key(&ctx, &mut app);
    wait(&ctx, &mut app, |app| app.views[0].edit_refresh.is_none());
    assert_same_tracks(&snapshot(&app), &edited);
    assert_eq!(app.views[0].edit_selection_state(), after_selection);
    assert_same_tracks(&save_and_read(&ctx, &mut app, path), &edited);

    let quick_ctx = egui::Context::default();
    let (_dir, mut quick) = fixture_from(&quick_ctx, tak_core::sample_tak::sample_tak_for_label_walk());
    quick.marker_ui[0].labeling.fragment = false;
    quick.settings.scene.unlabeled = true;
    quick.settings.graph_float = false;
    quick.views[0].cam.pivot = quick.views[0].data.as_ref().unwrap().markers[6].position(5).unwrap();
    frame_with(&quick_ctx, &mut quick, vec![]);
    let point = marker_on_screen(&quick, 6);
    click_at(&quick_ctx, &mut quick, point);
    wait(&quick_ctx, &mut quick, |app| !app.marker_job_running(0));
    let quick_edit = snapshot(&quick);
    for uid in [A, [7; 16]] {
        assert_eq!(
            edited.track(&uid).unwrap().samples,
            quick_edit.track(&uid).unwrap().samples
        );
    }
    assert_eq!(
        displaced.samples,
        quick_edit
            .tracks()
            .find(|t| t.label.is_none() && sample(t, 5).is_some())
            .unwrap()
            .samples
    );
    assert_eq!(quick.views[0].armed_label, Some(KEY_B));
}

#[test]
fn marker_menu_unlabels_the_named_selection_and_reopens_exact_samples() {
    let ctx = egui::Context::default();
    let (dir, mut app) = fixture(&ctx);
    app.marker_ui[0].labeling.fragment = false;
    app.settings.graph_float = false;
    let path = dir.join("labels.takm");
    app.views[0].select(1, true);
    frame_with(&ctx, &mut app, vec![]);
    app.quiet();
    let before = app.views[0].edit_selection_state();
    let point = marker_on_screen(&app, 0);
    let output = open(&ctx, &mut app, point);
    assert_eq!(app.views[0].edit_selection_state(), before);
    menu_item(&output, "Selected Markers (2)");

    let info = hover(&ctx, &mut app, menu_item(&output, "Marker Info").center());
    menu_item(&info, &format!("Distance  {}", app.views[0].measurement(true).unwrap().text()));
    let p = app.views[0].data.as_ref().unwrap().markers[1]
        .position(5)
        .unwrap();
    menu_item(&info, &format!("X  {:.2} mm", p.x * 1000.0));
    menu_item(&info, &format!("Y  {:.2} mm", p.y * 1000.0));
    menu_item(&info, &format!("Z  {:.2} mm", p.z * 1000.0));
    let undo = steps(&app, 0).0;
    let unlabel = menu_item(&output, "Unlabel Marker(s)").center();
    hover(&ctx, &mut app, unlabel);
    app.start_test_action_log(&ctx, dir.join("unlabel_log"));
    click_at(&ctx, &mut app, unlabel);
    app.assert_one_menu_click();
    wait(&ctx, &mut app, |app| !app.marker_job_running(0));
    // Fully labeled file: Unlabel copies a labeled marker record (no Unlabeled donor needed).
    assert_eq!(steps(&app, 0), (undo + 1, 0), "{:?}", app.takm_note);
    assert!(snapshot(&app).tracks().any(|t| t.label.is_none()));
    undo_key(&ctx, &mut app);
    wait(&ctx, &mut app, |app| app.views[0].edit_refresh.is_none());
    assert!(snapshot(&app).tracks().all(|t| t.label.is_some()));

    // Keep both named points at frame 5, and create an Unlabeled point at frame 3.
    app.views[0].set_range(3, 3);
    app.assign_label_to_point(&ctx, 0, B, KEY_A);
    wait(&ctx, &mut app, |app| !app.marker_job_running(0));
    let original = save_and_read(&ctx, &mut app, path.clone());
    assert_eq!(
        original
            .tracks()
            .filter(|track| track.label.is_none())
            .count(),
        1
    );
    app.views[0].set_range(3, 7);
    app.views[0].select_many(vec![0, 1], Some(1), false);
    frame_with(&ctx, &mut app, vec![]);
    app.quiet();
    let before = app.views[0].edit_selection_state();
    let undo = steps(&app, 0).0;
    let point = marker_on_screen(&app, 0);
    let output = open(&ctx, &mut app, point);
    click_at(
        &ctx,
        &mut app,
        menu_item(&output, "Unlabel Marker(s)").center(),
    );
    wait(&ctx, &mut app, |app| !app.marker_job_running(0));
    let edited = snapshot(&app);
    assert_eq!(steps(&app, 0), (undo + 1, 0), "{:?}", app.takm_note);
    for uid in [A, B] {
        let track = original.track(&uid).unwrap();
        for sample in track
            .samples
            .iter()
            .filter(|sample| (3..=7).contains(&sample.frame()))
        {
            assert_eq!(
                self::sample(edited.track(&uid).unwrap(), sample.frame()),
                None
            );
            assert!(edited
                .tracks()
                .any(|t| t.label.is_none() && t.samples.contains(sample)));
        }
    }
    undo_key(&ctx, &mut app);
    wait(&ctx, &mut app, |app| app.views[0].edit_refresh.is_none());
    assert_same_tracks(&snapshot(&app), &original);
    assert_eq!(app.views[0].edit_selection_state(), before);
    redo_key(&ctx, &mut app);
    wait(&ctx, &mut app, |app| app.views[0].edit_refresh.is_none());
    assert_same_tracks(&snapshot(&app), &edited);
    assert_same_tracks(&save_and_read(&ctx, &mut app, path), &edited);
}

#[test]
fn marker_menu_unlabel_uses_the_right_clicked_view_and_ignores_popup_undo() {
    let ctx = egui::Context::default();
    let (dir, mut app) = fixture(&ctx);
    app.settings.graph_float = false;
    let path = dir.join("other.takm");
    std::fs::copy(dir.join("labels.takm"), &path).unwrap();
    dock::add_view(&mut app.dock, 1, dock::NOMINAL_AREA);
    app.open_in(&ctx, 1, path);
    wait(&ctx, &mut app, |app| {
        app.views[1].data.is_some() && !app.views[1].busy()
    });
    app.activate(0);
    app.views[1].pb.set_frame(5, 0.0);
    frame_with(&ctx, &mut app, vec![]);
    app.quiet();
    app.settings.channel_names.insert("EMG".into(), [(0, "L TA".into())].into());
    app.observe(true);
    let view = &app.views[1];
    let xyz = view.data.as_ref().unwrap().markers[1].position(5).unwrap();
    let point = view.cam.view(view.scene_rect).project(xyz).unwrap().0;
    assert_eq!(markers_at(&app, 1, point), Some(1));
    let output = open(&ctx, &mut app, point);
    menu_item(&output, "Selected Markers (1)");
    assert_eq!(app.views[1].primary, Some(1));
    undo_key(&ctx, &mut app);
    assert_eq!(steps(&app, 1), (1, 0));
    assert_eq!(app.views[1].primary, Some(1));
    assert!(app.scene_marker_menu.is_open());

    app.active = 0;
    click_at(&ctx, &mut app, menu_item(&output, "Unlabel Marker(s)").center());
    wait(&ctx, &mut app, |app| !app.marker_job_running(1));
    assert!(app.views[1].marker_dirty(), "{:?}", app.takm_note);
    assert!(!app.views[0].marker_dirty());
    assert!(!app.views[1].data.as_ref().unwrap().markers[1].present(5));
    assert!(app.views[0].data.as_ref().unwrap().markers[1].present(5));
}
