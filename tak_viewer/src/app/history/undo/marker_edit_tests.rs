use super::*;
use std::sync::mpsc::channel;
use tak_core::edit::{AffectedFrames, DocumentInput, EditResult, EditSelection, LabelKey, RawSample, RawTrack, RecordBytes, TrackChange};
use tak_core::view_data::ViewData;

fn show(app: &mut TakViewerApp, slot: usize, path: &str, id: usize) {
    show_names(app, slot, path, id, &["M"]);
}
fn show_names(app: &mut TakViewerApp, slot: usize, path: &str, id: usize, names: &[&str]) {
    let (_tx, rx) = channel();
    app.views[slot].show(crate::model::views::sample_data(path, names), rx, id, 1.0, 0.0);
    app.views[slot].fresh = false;
    app.views[slot].fit_pending = false;
    let view = &app.views[slot];
    let input = crate::model::views::sample_document(&view.data.as_ref().unwrap().take);
    let mut doc = view.edit_document.as_ref().unwrap().lock().unwrap();
    let revision = doc.revision();
    doc.install_input(revision, input).unwrap();
}
fn prepare(app: &TakViewerApp, slot: usize, value: f32) -> Arc<EditPatch> {
    let snapshot = app.views[slot].edit_document.as_ref().unwrap().lock().unwrap().snapshot();
    let uid = [1; 16];
    let before = snapshot.track(&uid).unwrap().clone();
    let mut after = (*before).clone();
    let mut samples = after.samples.to_vec();
    samples[0] = RawSample::new(0, [value, 1.0, 0.0]);
    after.samples = samples.into();
    let mut selected = EditSelection::default();
    selected.selected.insert(uid);
    selected.primary = Some(uid);
    selected.armed_label = Some(LabelKey { parent: [8; 16], slot: 2 });
    Arc::new(EditPatch::prepare(&snapshot, vec![TrackChange { uid, before: Some(before), after: Some(Arc::new(after)) }], EditSelection::default(), selected, AffectedFrames { first: 0, last: 0 }, EditResult { tracks: 1, samples: 1, message: "Label M".into(), ..EditResult::default() }).unwrap())
}
fn app(ctx: &egui::Context) -> TakViewerApp { TakViewerApp::build(ctx, None, vec![], None, None) }

fn shared_view(app: &mut TakViewerApp, from: usize, to: usize, id: usize) {
    let shared = app.views[from].shared_file().unwrap();
    app.views[to].show_shared_file(shared, id, 1.0, 0.0);
    app.views[to].fresh = false;
    app.views[to].fit_pending = false;
}

fn another_tab(app: &mut TakViewerApp) -> layout_tabs::TabId {
    let before = app.layout_tabs.active_id().unwrap();
    let id = app.layout_tabs.add(Some(LayoutRuntime::default()));
    app.layout_tabs.activate(before);
    assert!(app.switch_layout_tab_internal(id));
    id
}

#[test]
fn command_marker_commit_requires_explicit_remote_write_probe(){
    for remote in [false,true] {for enabled in [false,true] {
        let ctx=egui::Context::default();let mut app=app(&ctx);
        let location=crate::storage::ssh::RemoteLocation{host:"test-host".into(),path:"/a.tak".into()};
        let key=location.memory_key();
        show(&mut app,0,if remote {key.to_str().unwrap()} else {"local.tak"},1);
        if remote {app.views[0].remote=Some(location);}
        app.set_command_run();app.remote_write_probe=enabled;
        let patch=prepare(&app,0,9.0);let written=patch.after_revision();
        let result=app.commit_marker_edit(0,patch);
        assert_eq!(result.is_ok(),remote&&enabled,"remote={remote}, explicit={enabled}");
        assert_eq!(app.views[0].marker_dirty(),remote&&enabled);
        if remote&&enabled {
            assert_eq!(app.views[0].edit_document.as_ref().unwrap().lock().unwrap().revision(),written);
            assert_eq!(app.history.undo.len(),1);
        } else {assert!(app.history.undo.is_empty());}
    }}
}

#[test]
fn consecutive_tab_switches_merge_and_returning_to_the_start_removes_the_action() {
    let mut history = History::default();
    history.push(vec![Part::TabSwitch { before: 1, after: 2 }]);
    history.push(vec![Part::TabSwitch { before: 2, after: 3 }]);
    assert!(matches!(history.undo.as_slice(), [action] if matches!(action.as_slice(), [Part::TabSwitch { before: 1, after: 3 }])));
    history.push(vec![Part::TabSwitch { before: 3, after: 1 }]);
    assert!(history.undo.is_empty());
}

#[test]
fn tab_create_close_and_reopen_replay_stable_ids_and_active_tab() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    let first = app.layout_tabs.active_id().unwrap();
    app.observe(false);
    let second = another_tab(&mut app);
    app.observe(false);
    app.history.push(vec![Part::TabLifecycle {
        id: second, before_open: false, after_open: true,
        before_active: Some(first), after_active: Some(second),
        snapshot: app.tab_undo_snapshot(second).unwrap(),
    }]);
    app.undo_redo(&ctx, false);
    assert!(app.layout_tabs.tab(second).is_none());
    assert_eq!(app.layout_tabs.active_id(), Some(first));
    assert_eq!(app.history.redo.len(), 1);
    let mut closed = app.layout_tabs.take_closed_tab(second).unwrap();
    closed.tab.layout.as_mut().unwrap().views[0].pb.playing = true;
    drop_later(app.layout_tabs.remember_closed(layout_tabs::ClosedItem::Tab(closed)));
    app.undo_redo(&ctx, true);
    assert!(app.layout_tabs.tab(second).is_some());
    assert_eq!(app.layout_tabs.active_id(), Some(second));
    assert!(!app.views[0].pb.playing);
    assert_eq!(app.history.kinds(), ["TabLifecycle"]);
}

#[test]
fn app_tab_undo_survives_more_than_twenty_closes_independently_of_the_reopen_menu() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    let mut ids = vec![app.layout_tabs.active_id().unwrap()];
    for _ in 0..24 { ids.push(another_tab(&mut app)); }
    app.observe(false);
    for &id in &ids {
        app.switch_layout_tab_internal(id);
        app.observe(false);
        let snapshot = app.tab_undo_snapshot(id).unwrap();
        assert!(app.close_layout_tab_internal(id));
        app.observe(false);
        app.history.push(vec![Part::TabLifecycle {
            id, before_open: true, after_open: false,
            before_active: Some(id), after_active: app.layout_tabs.active_id(), snapshot,
        }]);
    }
    assert_eq!(app.layout_tabs.closed_len(), layout_tabs::MAX_CLOSED);
    assert!(app.layout_tabs.tabs().is_empty());
    for &id in ids.iter().rev() {
        app.undo_redo(&ctx, false);
        assert_eq!(app.layout_tabs.active_id(), Some(id));
        assert!(app.layout_tabs.tab(id).is_some());
    }
    assert_eq!(app.layout_tabs.tabs().iter().map(|tab| tab.id).collect::<Vec<_>>(), ids);
    assert!(app.history.undo.is_empty());
    assert_eq!(app.history.redo.len(), ids.len());
    for _ in &ids { app.undo_redo(&ctx, true); }
    assert!(app.layout_tabs.tabs().is_empty());
    for _ in &ids { app.undo_redo(&ctx, false); }
    assert_eq!(app.layout_tabs.tabs().iter().map(|tab| tab.id).collect::<Vec<_>>(), ids);
    assert!(app.history.undo.is_empty());
}

#[test]
fn evicted_tab_undo_rereads_paths_and_restores_document_and_per_view_state() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    let first = app.layout_tabs.active_id().unwrap();
    let temp_guard = tak_core::test_support::TempDir::new("tak_undo_evicted_tab");
    let path = temp_guard.join("fixture.tak");
    std::fs::write(&path, b"fixture").unwrap();
    let text = path.to_string_lossy().into_owned();
    show(&mut app, 0, &text, 1);
    app.views[0].pb.set_frame(7, 0.0);
    app.views[0].cam.yaw += 0.5;
    app.views[0].select(0, false);
    app.views[0].range = Some((2, 6));
    let camera = app.views[0].cam;
    let document = app.views[0].edit_document.clone().unwrap();
    let meta = std::fs::metadata(&path).unwrap();
    let stamp = Arc::new(std::sync::Mutex::new(Some((path.clone(), meta.len(), Some(meta.modified().unwrap())))));
    app.views[0].source_stamp = Some(stamp.clone());
    let anchor = another_tab(&mut app);
    app.switch_layout_tab_internal(first);
    app.observe(false);
    let snapshot = app.tab_undo_snapshot(first).unwrap();
    assert!(app.close_layout_tab_internal(first));
    app.observe(false);
    app.history.push(vec![Part::TabLifecycle {
        id: first, before_open: true, after_open: false,
        before_active: Some(first), after_active: Some(anchor), snapshot,
    }]);
    for _ in 0..=layout_tabs::MAX_CLOSED {
        let id = another_tab(&mut app);
        app.observe(false);
        let snapshot = app.tab_undo_snapshot(id).unwrap();
        assert!(app.close_layout_tab_internal(id));
        app.observe(false);
        app.history.push(vec![Part::TabLifecycle {
            id, before_open: true, after_open: false,
            before_active: Some(id), after_active: app.layout_tabs.active_id(), snapshot,
        }]);
    }
    assert!(!app.layout_tabs.has_closed_tab(first));
    for _ in 0..=layout_tabs::MAX_CLOSED { app.undo_redo(&ctx, false); }
    app.hold_loads = true;
    app.next_file_id = 50;
    app.undo_redo(&ctx, false);
    assert_eq!(app.layout_tabs.active_id(), Some(first));
    app.views[0].source_stamp = Some(stamp);
    let tx = app.views[0].held.take().unwrap();
    tx.send(crate::model::views::LoadMsg::Markers(Ok((crate::model::views::sample_data(&text, &["M"]), vec![])))).unwrap();
    app.poll_loads(&ctx);
    app.views[0].fit_pending = false;
    app.views[0].fresh = false;
    app.observe(false);
    assert!(Arc::ptr_eq(app.views[0].edit_document.as_ref().unwrap(), &document));
    assert_eq!(app.views[0].pb.frame, 7);
    assert_eq!(app.views[0].cam, camera);
    assert_eq!(app.views[0].range, Some((2, 6)));
    assert_eq!(app.views[0].primary, Some(0));
    assert!(app.history.undo.is_empty());
    std::fs::remove_file(path).unwrap();
}

#[test]
fn evicted_tab_undo_at_the_file_cap_keeps_the_action_and_live_documents() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    let first = app.layout_tabs.active_id().unwrap();
    let temp_guard = tak_core::test_support::TempDir::new("tak_undo_capped_tab");
    let path = temp_guard.join("fixture.tak");
    std::fs::write(&path, b"fixture").unwrap();
    show(&mut app, 0, &path.to_string_lossy(), 1);
    let anchor = another_tab(&mut app);
    app.switch_layout_tab_internal(first);
    app.observe(false);
    let snapshot = app.tab_undo_snapshot(first).unwrap();
    assert!(app.close_layout_tab_internal(first));
    drop_later(app.layout_tabs.take_closed_tab(first));
    app.observe(false);
    app.history.push(vec![Part::TabLifecycle {
        id: first, before_open: true, after_open: false,
        before_active: Some(first), after_active: Some(anchor), snapshot,
    }]);
    for start in (0..MAX_OPEN_FILES).step_by(MAX_VIEWS) {
        if start > 0 { another_tab(&mut app); }
        for slot in 0..(MAX_OPEN_FILES - start).min(MAX_VIEWS) {
            if !app.open_views().contains(&slot) { dock::add_view(&mut app.dock, slot as u8, dock::NOMINAL_AREA); }
            let index = start + slot;
            show(&mut app, slot, &format!("live_cap_fixture_{index}.tak"), 100 + index);
        }
        app.observe(false);
    }
    let active = app.layout_tabs.active_id();
    let tab_count = app.layout_tabs.tabs().len();
    assert_eq!(app.open_file_identities(None).len(), MAX_OPEN_FILES);
    app.undo_redo(&ctx, false);
    assert_eq!(app.layout_tabs.tabs().len(), tab_count);
    assert_eq!(app.layout_tabs.active_id(), active);
    assert!(app.layout_tabs.tab(first).is_none());
    assert_eq!(app.history.undo.len(), 1);
    assert!(app.history.redo.is_empty());
    assert_eq!(app.open_views(), [0, 1]);
    assert!(app.open_views().iter().all(|&slot| app.views[slot].data.is_some()));
    std::fs::remove_file(path).unwrap();
}

#[test]
fn evicted_tab_undo_reuses_a_hidden_shared_source_and_applies_view_restore_immediately() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    let first = app.layout_tabs.active_id().unwrap();
    show_names(&mut app, 0, "shared_tab_restore_fixture.tak", 1, &["A", "B"]);
    app.views[0].pb.set_frame(7, 0.0);
    app.views[0].cam.yaw += 0.5;
    app.views[0].select(1, false);
    app.views[0].armed_label = Some(LabelKey { parent: [8; 16], slot: 2 });
    app.views[0].range = Some((2, 6));
    let camera = app.views[0].cam;
    let shared = app.views[0].shared_file().unwrap();
    let document = app.views[0].edit_document.clone().unwrap();
    let second = another_tab(&mut app);
    dock::add_view(&mut app.dock, 0, dock::NOMINAL_AREA);
    app.views[0].show_shared_file(shared, 2, 1.0, 0.0);
    app.views[0].fresh = false;
    app.views[0].fit_pending = false;
    app.views[0].pb.set_frame(3, 0.0);
    app.views[0].select(0, false);
    app.views[0].range = Some((0, 1));
    let data = app.views[0].data.clone().unwrap();
    app.switch_layout_tab_internal(first);
    app.observe(false);
    let snapshot = app.tab_undo_snapshot(first).unwrap();
    assert!(app.close_layout_tab_internal(first));
    drop_later(app.layout_tabs.take_closed_tab(first));
    app.observe(false);
    app.history.push(vec![Part::TabLifecycle {
        id: first, before_open: true, after_open: false,
        before_active: Some(first), after_active: Some(second), snapshot,
    }]);
    app.hold_loads = true;
    app.undo_redo(&ctx, false);
    assert_eq!(app.layout_tabs.active_id(), Some(first));
    assert_eq!(app.views[0].pb.frame, 7);
    assert_eq!(app.views[0].cam, camera);
    assert_eq!(app.views[0].range, Some((2, 6)));
    assert_eq!(app.views[0].primary, Some(1));
    assert_eq!(app.views[0].armed_label, Some(LabelKey { parent: [8; 16], slot: 2 }));
    assert!(Arc::ptr_eq(app.views[0].data.as_ref().unwrap(), &data));
    assert!(Arc::ptr_eq(app.views[0].edit_document.as_ref().unwrap(), &document));
    assert!(app.views[0].held.is_none());
    assert!(app.views[0].restore.is_none());
    assert!(!app.views[0].fit_pending);
    let other = &app.layout_tabs.tab(second).unwrap().layout.as_ref().unwrap().views[0];
    assert_eq!(other.pb.frame, 3);
    assert_eq!(other.range, Some((0, 1)));
    assert_eq!(other.primary, Some(0));
}

#[test]
fn undoing_tab_creation_cannot_drop_its_only_dirty_document_or_pop_the_action() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    let first = app.layout_tabs.active_id().unwrap();
    let second = another_tab(&mut app);
    dock::add_view(&mut app.dock, 0, dock::NOMINAL_AREA);
    show(&mut app, 0, "dirty.tak", 1);
    app.observe(false);
    app.commit_marker_edit(0, prepare(&app, 0, 8.0)).unwrap();
    app.history.push(vec![Part::TabLifecycle {
        id: second, before_open: false, after_open: true,
        before_active: Some(first), after_active: Some(second),
        snapshot: app.tab_undo_snapshot(second).unwrap(),
    }]);
    let count = app.history.undo.len();
    app.undo_redo(&ctx, false);
    assert!(app.dirty_prompt.is_some());
    assert_eq!(app.history.undo.len(), count);
    assert!(app.history.redo.is_empty());
    assert!(app.layout_tabs.tab(second).is_some());
    assert!(app.views[0].marker_dirty());
}

#[test]
fn tab_lifecycle_can_close_a_dirty_duplicate_when_another_tab_keeps_the_document() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    let first = app.layout_tabs.active_id().unwrap();
    show(&mut app, 0, "shared.tak", 1);
    app.observe(false);
    app.commit_marker_edit(0, prepare(&app, 0, 8.0)).unwrap();
    let shared = app.views[0].shared_file().unwrap();
    let second = another_tab(&mut app);
    dock::add_view(&mut app.dock, 0, dock::NOMINAL_AREA);
    app.views[0].show_shared_file(shared, 2, 1.0, 0.0);
    app.views[0].fresh = false;
    app.views[0].fit_pending = false;
    app.observe(false);
    app.history.push(vec![Part::TabLifecycle {
        id: second, before_open: false, after_open: true,
        before_active: Some(first), after_active: Some(second),
        snapshot: app.tab_undo_snapshot(second).unwrap(),
    }]);
    app.undo_redo(&ctx, false);
    assert!(app.dirty_prompt.is_none());
    assert!(app.layout_tabs.tab(second).is_none());
    assert_eq!(app.layout_tabs.active_id(), Some(first));
    assert!(app.views[0].marker_dirty());
    assert_eq!(app.history.kinds(), ["MarkerEdit"]);
}

#[test]
fn shared_marker_undo_falls_back_by_document_without_changing_the_surviving_views_selection() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    let first = app.layout_tabs.active_id().unwrap();
    show_names(&mut app, 0, "shared.tak", 1, &["A", "B"]);
    app.observe(false);
    let patch = prepare(&app, 0, 8.0);
    app.commit_marker_edit(0, patch.clone()).unwrap();
    let shared = app.views[0].shared_file().unwrap();
    let second = another_tab(&mut app);
    dock::add_view(&mut app.dock, 0, dock::NOMINAL_AREA);
    app.views[0].show_shared_file(shared, 2, 1.0, 0.0);
    app.views[0].fresh = false;
    app.views[0].fit_pending = false;
    app.views[0].select(1, false);
    app.views[0].range = Some((4, 6));
    let selection = app.views[0].selection();
    assert!(app.close_layout_tab_internal(first));
    app.observe(false);
    app.undo_redo(&ctx, false);
    assert_eq!(app.layout_tabs.active_id(), Some(second));
    assert_eq!(app.views[0].edit_document.as_ref().unwrap().lock().unwrap().revision(), patch.before_revision());
    assert_eq!(app.views[0].selection(), selection);
    assert_eq!(app.views[0].range, Some((4, 6)));
    app.undo_redo(&ctx, true);
    assert_eq!(app.views[0].edit_document.as_ref().unwrap().lock().unwrap().revision(), patch.after_revision());
    assert_eq!(app.views[0].selection(), selection);
}

#[test]
fn tab_rename_and_move_use_ids_and_replay_without_extra_actions() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    let first = app.layout_tabs.active_id().unwrap();
    let second = another_tab(&mut app);
    let third = another_tab(&mut app);
    app.observe(false);
    app.layout_tabs.rename(first, "walk").unwrap();
    app.history.push(vec![Part::TabRename { id: first, before: "tab1".into(), after: "walk".into() }]);
    assert!(app.layout_tabs.move_tab(third, 0));
    app.history.push(vec![Part::TabMove { id: third, before: 2, after: 0 }]);
    app.undo_redo(&ctx, false);
    assert_eq!(app.layout_tabs.tabs().iter().map(|tab| tab.id).collect::<Vec<_>>(), [first, second, third]);
    app.undo_redo(&ctx, false);
    assert_eq!(app.layout_tabs.tab(first).unwrap().name, "tab1");
    app.undo_redo(&ctx, true);
    app.undo_redo(&ctx, true);
    assert_eq!(app.layout_tabs.tab(first).unwrap().name, "walk");
    assert_eq!(app.layout_tabs.tabs()[0].id, third);
    assert_eq!(app.history.kinds(), ["TabRename", "TabMove"]);
    assert_eq!(app.layout_tabs.active_id(), Some(third));
}

#[test]
fn pattern_fill_is_one_undo_step_and_keeps_selection_order() {
    use tak_core::edit::fill::{FillMethod, FillRequest, FillScope, NumericalFill};
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    let mut take = crate::model::views::sample_take("pattern.tak", &["Target A", "Target B", "Reference"]);
    for track in &mut take.trajectories[..2] {
        for index in [5, 4] {
            track.frames.remove(index);
            track.xyz.remove(index);
        }
    }
    let (_tx, rx) = channel();
    app.views[0].show(ViewData::build(take.clone()), rx, 1, 1.0, 0.0);
    app.views[0].fresh = false;
    app.views[0].fit_pending = false;
    let tracks = take.trajectories.iter().map(|t| RawTrack {
        uid: t.uid, name: t.name.clone(), label: None,
        records: RecordBytes { node: Arc::from([1]), translation_header: Arc::from([2]), serialization_verified: true },
        samples: t.frames.iter().zip(&t.xyz).map(|(&f, &xyz)| RawSample::new(f, xyz)).collect::<Vec<_>>().into(),
    }).collect();
    let input = DocumentInput { streams: Vec::new().into(), nodes_prefix: Arc::from([]), channels_prefix: Arc::from([]), tracks, labels: Vec::new(), first_frame: 0, last_frame: 9 };
    {
        let mut doc = app.views[0].edit_document.as_ref().unwrap().lock().unwrap();
        let revision = doc.revision();
        let prepared = tak_core::edit::PreparedInput::new(input).unwrap()
            .with_pattern_source(take.frame_rate, Vec::new());
        doc.install_prepared(revision, prepared).unwrap();
    }
    app.views[0].select(1, false);
    app.views[0].select(0, true);
    let selection = app.views[0].selection();
    app.observe(false);
    let before = app.views[0].edit_document.as_ref().unwrap().lock().unwrap().snapshot();
    let request = FillRequest::for_scope(&before, FillMethod::PatternBased, FillScope::Selected, Some((4, 5)), 75, app.views[0].edit_selection_state()).unwrap();
    let patch = Arc::new(NumericalFill.fill_detailed(&before, &request).unwrap().patch.unwrap());
    assert_eq!(patch.result.tracks, 2);
    app.commit_marker_edit(0, patch.clone()).unwrap();
    assert_eq!(app.history.kinds(), vec!["MarkerEdit"]);
    assert_eq!(app.views[0].selection(), selection);
    assert_eq!(app.views[0].edit_document.as_ref().unwrap().lock().unwrap().snapshot().track(&[1; 16]).unwrap().samples.len(), 10);
    assert_eq!(app.views[0].edit_document.as_ref().unwrap().lock().unwrap().snapshot().track(&[2; 16]).unwrap().samples.len(), 10);
    app.undo_redo(&ctx, false);
    assert_eq!(app.views[0].selection(), selection);
    assert_eq!(app.views[0].edit_document.as_ref().unwrap().lock().unwrap().snapshot().track(&[1; 16]).unwrap().samples.len(), 8);
    assert_eq!(app.views[0].edit_document.as_ref().unwrap().lock().unwrap().snapshot().track(&[2; 16]).unwrap().samples.len(), 8);
    app.undo_redo(&ctx, true);
    assert_eq!(app.views[0].selection(), selection);
    assert_eq!(app.views[0].edit_document.as_ref().unwrap().lock().unwrap().snapshot().track(&[1; 16]).unwrap().samples.len(), 10);
}

#[test]
fn dirty_close_replace_and_exit_leave_the_document_open_until_a_choice() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    show(&mut app, 0, "a.tak", 1);
    app.observe(false);
    app.commit_marker_edit(0, prepare(&app, 0, 2.0)).unwrap();
    assert!(app.view_label(0, &[0]).unwrap().ends_with('*'));
    assert!(app.editor_groups(&[0])[0].entries[0].dirty);
    app.close_editor(0);
    assert!(app.dirty_prompt.is_some());
    assert_eq!(app.views[0].path(), Some(Path::new("a.tak")));
    app.dirty_prompt = None;
    app.open_in(&ctx, 0, "b.tak".into());
    assert!(app.dirty_prompt.is_some());
    assert!(app.views[0].loading.is_none());
    app.dirty_prompt = None;
    app.request_exit(&ctx);
    assert!(app.dirty_prompt.is_some());
    assert!(!app.exit_approved);
    assert!(app.views[0].marker_dirty());
    app.dirty_prompt = None;
    let mut raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 960.0))), focused: true, ..Default::default() };
    raw.viewports.entry(egui::ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
    let output = ctx.run(raw, |ctx| app.frame(ctx));
    assert!(output.viewport_output.get(&egui::ViewportId::ROOT).unwrap().commands.iter().any(|command| matches!(command, egui::ViewportCommand::CancelClose)));
    assert!(app.dirty_prompt.is_some(), "window close is cancelled until the choice");
}

#[test]
fn ctrl_w_dirty_marker_close_waits_for_the_existing_save_discard_cancel_choice() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    dock::add_view(&mut app.dock, 1, dock::NOMINAL_AREA);
    show(&mut app, 0, "a.tak", 1);
    show(&mut app, 1, "b.tak", 2);
    app.activate(1);
    app.observe(false);
    app.commit_marker_edit(1, prepare(&app, 1, 2.0)).unwrap();
    let before = app.history.actions.len();
    let event = egui::Event::Key { key: Key::W, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers { ctrl: true, command: true, ..Modifiers::NONE } };
    let _ = ctx.run(egui::RawInput { events: vec![event], ..Default::default() }, |ctx| app.handle_keys(ctx, 0.0));
    assert!(app.dirty_prompt.is_some());
    assert_eq!(app.open_views(), vec![0, 1]);
    assert!(app.views[1].marker_dirty());
    assert_eq!(app.history.actions.len(), before, "opening the close dialog is not an action");
    app.discard_pending_transition(&ctx);
    assert!(app.dirty_prompt.is_none());
    assert_eq!(app.open_views(), vec![0]);
    assert!(app.views[1].target().is_none());
    assert_eq!(app.views[0].path(), Some(Path::new("a.tak")));
}

#[test]
fn undo_of_a_layout_cannot_remove_an_unsaved_document() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    show(&mut app, 0, "a.tak", 1);
    app.observe(false);
    app.commit_marker_edit(0, prepare(&app, 0, 2.0)).unwrap();
    let after = app.layout_now(std::array::from_fn(|k| app.views[k].range));
    let mut before = after.clone();
    before.files[0] = None;
    before.documents[0] = None;
    app.history.push(vec![Part::Layout { before: Box::new(before), after: Box::new(after) }]);
    let count = app.history.undo.len();
    app.undo_redo(&ctx, false);
    assert!(app.dirty_prompt.is_some());
    assert_eq!(app.history.undo.len(), count);
    assert_eq!(app.views[0].path(), Some(Path::new("a.tak")));
}

#[test]
fn stale_worker_patch_is_retired_off_the_ui_thread() {
    use std::sync::mpsc;
    use std::time::Duration;
    struct BlockRetirement(mpsc::Receiver<()>);
    impl Drop for BlockRetirement {
        fn drop(&mut self) { let _ = self.0.recv_timeout(Duration::from_secs(5)); }
    }
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    show(&mut app, 0, "a.tak", 1);
    app.observe(false);
    let stale = prepare(&app, 0, 2.0);
    let weak = Arc::downgrade(&stale);
    app.commit_marker_edit(0, prepare(&app, 0, 3.0)).unwrap();
    let (release, wait) = mpsc::channel();
    crate::platform::work_queue::retire(BlockRetirement(wait));
    assert_eq!(app.commit_marker_edit(0, stale), Err(EditError::StaleRevision));
    assert_eq!(app.history.kinds(), vec!["MarkerEdit"]);
    assert!(weak.upgrade().is_some(), "rejected patch must wait on the retirement queue");
    drop(release);
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    while weak.upgrade().is_some() { watchdog.pause(|| "stale patch retirement".into()); }
}

#[test]
fn marker_edits_across_two_files_follow_global_order_and_savepoint() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    show(&mut app, 0, "a.tak", 1);
    show(&mut app, 1, "b.tak", 2);
    app.observe(false);
    let a = prepare(&app, 0, 2.0);
    app.commit_marker_edit(0, a.clone()).unwrap();
    {
        let mut doc = app.views[0].edit_document.as_ref().unwrap().lock().unwrap();
        let saved = doc.snapshot();
        doc.mark_saved(&saved, "a.takm".into()).unwrap();
    }
    let b = prepare(&app, 1, 3.0);
    app.commit_marker_edit(1, b.clone()).unwrap();
    assert_eq!(app.history.kinds(), vec!["MarkerEdit", "MarkerEdit"]);
    app.undo_redo(&ctx, false);
    assert_eq!(app.views[1].edit_document.as_ref().unwrap().lock().unwrap().revision(), b.before_revision());
    app.undo_redo(&ctx, false);
    assert!(app.views[0].edit_document.as_ref().unwrap().lock().unwrap().is_dirty());
    app.undo_redo(&ctx, true);
    assert!(!app.views[0].edit_document.as_ref().unwrap().lock().unwrap().is_dirty());
    app.undo_redo(&ctx, true);
    assert_eq!(app.views[1].edit_document.as_ref().unwrap().lock().unwrap().revision(), b.after_revision());
    assert!(app.commit_marker_edit(0, a).is_err(), "stale job must not create a history action");
    assert_eq!(app.history.kinds(), vec!["MarkerEdit", "MarkerEdit"]);
}

#[test]
fn a_reopened_file_keeps_its_document_and_its_edit_can_be_undone() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    dock::add_view(&mut app.dock, 1, dock::NOMINAL_AREA);
    show(&mut app, 0, "saved_close.takm", 1);
    show(&mut app, 1, "kept_close.tak", 2);
    app.observe(false);
    let patch = prepare(&app, 0, 5.0);
    app.commit_marker_edit(0, patch.clone()).unwrap();
    let identity = patch.document_id();
    let edited = app.views[0].data.as_ref().unwrap().rebuild_markers(&patch.after_snapshot()).unwrap();
    app.views[0].publish_edited_view(edited).unwrap();
    // Simulate the completed save state, then use the real close path. A cleared
    // synthetic view has no worker stamp and cannot prove a disk fallback is fresh.
    {
        let mut document = app.views[0].edit_document.as_ref().unwrap().lock().unwrap();
        let saved = document.snapshot();
        document.mark_saved(&saved, "saved_close.takm".into()).unwrap();
    }
    assert!(!app.views[0].marker_dirty());
    app.close_view(0);
    app.observe(true);
    assert_eq!(app.history.kinds(), vec!["MarkerEdit"], "closing a view is no step");
    assert_eq!(app.layout_tabs.closed_len(), 1);
    app.reopen_layout_item();
    assert_eq!(app.layout_tabs.closed_len(), 0);
    assert!(app.views[0].loading.is_none());
    assert_eq!(app.views[0].edit_document.as_ref().unwrap().lock().unwrap().id(), identity);
    assert_eq!(app.views[0].data.as_ref().unwrap().edit_revision, Some(patch.after_revision()));
    assert_eq!(app.views[0].selected.iter().copied().collect::<Vec<_>>(), vec![0]);
    assert_eq!(app.views[0].armed_label, Some(LabelKey { parent: [8; 16], slot: 2 }));
    assert!(!app.views[0].marker_dirty());
    app.undo_redo(&ctx, false);
    assert_eq!(app.views[0].edit_document.as_ref().unwrap().lock().unwrap().revision(), patch.before_revision());
    assert!(app.views[0].marker_dirty(), "undoing the saved edit keeps the original savepoint");
}

#[test]
fn saved_revision_survives_the_global_five_hundred_action_cap() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    show(&mut app, 0, "a.tak", 1);
    app.observe(false);
    for n in 0..510 {
        let patch = prepare(&app, 0, n as f32 + 10.0);
        app.commit_marker_edit(0, patch).unwrap();
        if n == 9 {
            let mut doc = app.views[0].edit_document.as_ref().unwrap().lock().unwrap();
            let saved = doc.snapshot();
            doc.mark_saved(&saved, "a.takm".into()).unwrap();
        }
    }
    assert_eq!(app.history.undo.len(), MAX_UNDO);
    for _ in 0..MAX_UNDO { app.undo_redo(&ctx, false); }
    let doc = app.views[0].edit_document.as_ref().unwrap().lock().unwrap();
    assert!(!doc.is_dirty(), "saved revision survives history eviction");
    assert_eq!(app.history.redo.len(), MAX_UNDO);
}

#[test]
fn discard_keeps_other_files_history_and_the_saved_ancestor() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    show(&mut app, 0, "a.tak", 1);
    show(&mut app, 1, "b.tak", 2);
    app.observe(false);
    let saved_patch = prepare(&app, 0, 2.0);
    app.commit_marker_edit(0, saved_patch.clone()).unwrap();
    {
        let mut doc = app.views[0].edit_document.as_ref().unwrap().lock().unwrap();
        let saved = doc.snapshot();
        doc.mark_saved(&saved, "a.takm".into()).unwrap();
    }
    let discarded = prepare(&app, 0, 3.0);
    app.commit_marker_edit(0, discarded).unwrap();
    let other = prepare(&app, 1, 4.0);
    app.commit_marker_edit(1, other.clone()).unwrap();
    app.discard_marker_edits(0).unwrap();
    assert_eq!(app.history.kinds(), vec!["MarkerEdit", "MarkerEdit"]);
    assert!(!app.views[0].edit_document.as_ref().unwrap().lock().unwrap().is_dirty());
    app.undo_redo(&ctx, false);
    assert_eq!(app.views[1].edit_document.as_ref().unwrap().lock().unwrap().revision(), other.before_revision());
    app.undo_redo(&ctx, false);
    assert_eq!(app.views[0].edit_document.as_ref().unwrap().lock().unwrap().revision(), saved_patch.before_revision());
}

#[test]
fn reopening_the_original_after_save_requests_the_saved_marker_state() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    show(&mut app, 0, "a.tak", 1);
    app.observe(false);
    let patch = prepare(&app, 0, 2.0);
    app.commit_marker_edit(0, patch.clone()).unwrap();
    let session = app.views[0].edit_document.as_ref().unwrap().clone();
    {
        let mut doc = session.lock().unwrap();
        let saved = doc.snapshot();
        doc.mark_saved(&saved, "a.takm".into()).unwrap();
    }
    drop(app.views[0].clear());
    app.views[0].restore_edit_document = Some(session);
    let (_tx, rx) = channel();
    app.views[0].show(crate::model::views::sample_data("a.tak", &["M"]), rx, 2, 1.0, 0.0);
    assert_eq!(app.views[0].edit_refresh, Some(patch.after_revision()));
    assert!(!app.views[0].edit_document.as_ref().unwrap().lock().unwrap().is_dirty());
}

#[test]
fn stale_refresh_is_rejected_and_matching_refresh_updates_values_and_selection() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    show(&mut app, 0, "a.tak", 1);
    app.observe(false);
    let first = prepare(&app, 0, 2.0);
    app.commit_marker_edit(0, first.clone()).unwrap();
    let old = app.views[0].edit_refresh_snapshot().unwrap();
    let second = prepare(&app, 0, 3.0);
    app.commit_marker_edit(0, second).unwrap();
    let old_view = ViewData::rebuild_edited(crate::model::views::sample_take("a.tak", &["M"]), &old).unwrap();
    assert!(matches!(app.publish_marker_view(0, old_view), Err(EditError::StaleRevision)));
    let latest = app.views[0].edit_refresh_snapshot().unwrap();
    let wrong_file = ViewData::rebuild_edited(crate::model::views::sample_take("b.tak", &["M"]), &latest).unwrap();
    assert!(matches!(app.publish_marker_view(0, wrong_file), Err(EditError::WrongDocument)));
    let new_view = ViewData::rebuild_edited(crate::model::views::sample_take("a.tak", &["M"]), &latest).unwrap();
    app.publish_marker_view(0, new_view).unwrap();
    assert_eq!(app.views[0].data.as_ref().unwrap().markers[0].position(0).unwrap().x, 3.0);
    assert_eq!(app.views[0].selected.iter().copied().collect::<Vec<_>>(), vec![0]);
    assert_eq!(app.views[0].armed_label, Some(LabelKey { parent: [8; 16], slot: 2 }));
    assert_eq!(app.views[0].edit_refresh, None);
}

#[test]
fn later_user_selection_survives_delayed_refresh_and_is_no_step() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    show_names(&mut app, 0, "a.tak", 1, &["M", "N"]);
    app.observe(false);
    let patch = prepare(&app, 0, 3.0);
    app.commit_marker_edit(0, patch).unwrap();
    let snapshot = app.views[0].edit_refresh_snapshot().unwrap();
    app.views[0].select(1, false);
    let rebuilt = ViewData::rebuild_edited(crate::model::views::sample_take("a.tak", &["M", "N"]), &snapshot).unwrap();
    app.publish_marker_view(0, rebuilt).unwrap();
    assert_eq!(app.views[0].selected.iter().copied().collect::<Vec<_>>(), vec![1]);
    assert_eq!(app.history.kinds(), vec!["MarkerEdit"]);
}
