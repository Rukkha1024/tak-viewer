use super::*;
use std::sync::mpsc::channel;
use tak_core::edit::{AffectedFrames, DocumentInput, EditError, EditResult, EditSelection, LabelKey, RawSample, RawTrack, RecordBytes, TrackChange};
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

#[test]
fn z2_log_dispatch() {
    let root = tak_core::test_support::TempDir::new("dispatch");
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    show(&mut app, 0, "test.takm", 1);
    let parts = [Part::MarkerEdit {
        file: "test.takm".into(), patch: prepare(&app, 0, 9.), by_command: false,
    }];
    let measure = |app: &mut TakViewerApp| {
        let mut times = Vec::new();
        for _ in 0..256 {
            let start = std::time::Instant::now();
            app.log_parts(&parts, None, false);
            times.push(start.elapsed().as_nanos());
        }
        times.sort_unstable();
        [times[128], times[243]]
    };
    let off = measure(&mut app);
    app.start_test_action_log(&ctx, root.join("log"));
    let on = measure(&mut app);
    let path = app.finish_action_log().unwrap().unwrap();
    assert_eq!(std::fs::read_to_string(path).unwrap().matches("\"marker_start\"").count(), 256);
    println!("Z2 history dispatch ns median/p95 off={off:?} on={on:?}");
}

fn another_tab(app: &mut TakViewerApp) -> layout_tabs::TabId {
    let before = app.layout_tabs.active_id().unwrap();
    let id = app.layout_tabs.add(Some(LayoutRuntime::default()));
    app.layout_tabs.activate(before);
    assert!(app.switch_layout_tab_internal(id));
    id
}

/// Close the file in slot 0 of `tab` the way OPEN EDITORS does.
fn close_batch(ctx: &egui::Context, app: &mut TakViewerApp, tab: layout_tabs::TabId) {
    let row = app.editor_rows().into_iter().find(|row| row.tab_id == tab && row.slot == 0).unwrap();
    app.begin_editor_batch(ctx, BTreeSet::from([row]));
    assert!(app.dirty_prompt.is_none());
}

#[test]
fn command_marker_commit_requires_explicit_remote_write_probe(){
    for remote in [false,true] {for enabled in [false,true] {
        let ctx=egui::Context::default();let mut app=app(&ctx);
        let location=crate::storage::ssh::RemoteLocation{host:"test-host".into(),path:"/a.tak".into()};
        let key=location.memory_key();
        show(&mut app,0,if remote {key.to_str().unwrap()} else {"local.tak"},1);
        if remote {app.views[0].remote=Some(location);}
        app.set_command_run();app.remote.write_probe=enabled;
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
fn a_batch_reopened_in_another_slot_rereads_the_file_and_restores_document_and_view_state() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    let tab = app.layout_tabs.active_id().unwrap();
    let temp_guard = tak_core::test_support::TempDir::new("tak_reopen_moved_batch");
    let path = temp_guard.join("fixture.tak");
    std::fs::write(&path, b"fixture").unwrap();
    let text = path.to_string_lossy().into_owned();
    show(&mut app, 0, &text, 1);
    dock::add_view(&mut app.dock, 1, dock::NOMINAL_AREA);
    show(&mut app, 1, "kept.tak", 2);
    app.views[0].pb.set_frame(7, 0.0);
    app.views[0].cam.yaw += 0.5;
    app.views[0].select(0, false);
    app.views[0].range = Some((2, 6));
    let camera = app.views[0].cam;
    let document = app.views[0].edit_document.clone().unwrap();
    let meta = std::fs::metadata(&path).unwrap();
    let stamp = Arc::new(std::sync::Mutex::new(Some((path.clone(), meta.len(), Some(meta.modified().unwrap())))));
    app.views[0].source_stamp = Some(stamp.clone());
    app.observe(false);
    close_batch(&ctx, &mut app, tab);
    assert_eq!(app.open_views(), [1]);
    // The closed view belongs to slot 0. Another file there sends the batch to a free slot.
    dock::add_view(&mut app.dock, 0, dock::NOMINAL_AREA);
    show(&mut app, 0, "later.tak", 3);
    app.observe(false);
    app.hold_loads = true;
    app.next_file_id = 50;
    app.reopen_layout_item_with_context(&ctx);
    assert_eq!(app.open_views(), [0, 1, 2]);
    let view = &mut app.views[2];
    view.source_stamp = Some(stamp);
    let tx = view.held.take().unwrap();
    tx.send(crate::model::views::LoadMsg::Markers(Ok((crate::model::views::sample_data(&text, &["M"]), vec![])))).unwrap();
    app.poll_loads(&ctx);
    app.views[2].fit_pending = false;
    app.views[2].fresh = false;
    app.observe(false);
    assert!(Arc::ptr_eq(app.views[2].edit_document.as_ref().unwrap(), &document));
    assert_eq!(app.views[2].pb.frame, 7);
    assert_eq!(app.views[2].cam, camera);
    assert_eq!(app.views[2].range, Some((2, 6)));
    assert_eq!(app.views[2].primary, Some(0));
    assert_eq!(app.views[0].path(), Some(Path::new("later.tak")));
    assert!(app.history.undo.is_empty());
    std::fs::remove_file(path).unwrap();
}

#[test]
fn a_batch_reopened_at_the_file_cap_stays_recent_and_keeps_live_documents() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    let first = app.layout_tabs.active_id().unwrap();
    let temp_guard = tak_core::test_support::TempDir::new("tak_reopen_capped_batch");
    let path = temp_guard.join("fixture.tak");
    std::fs::write(&path, b"fixture").unwrap();
    show(&mut app, 0, &path.to_string_lossy(), 1);
    another_tab(&mut app);
    app.observe(false);
    close_batch(&ctx, &mut app, first);
    assert!(app.layout_tabs.tab(first).is_none());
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
    app.reopen_layout_item_with_context(&ctx);
    assert!(app.notice.as_ref().is_some_and(|s| s.contains("30개까지")));
    assert_eq!(app.layout_tabs.tabs().len(), tab_count);
    assert_eq!(app.layout_tabs.active_id(), active);
    assert!(app.layout_tabs.tab(first).is_none());
    assert_eq!(app.layout_tabs.closed_len(), 1);
    assert!(app.layout_tabs.has_closed_tab(first));
    assert_eq!(app.open_views(), [0, 1]);
    assert!(app.open_views().iter().all(|&slot| app.views[slot].data.is_some()));
    std::fs::remove_file(path).unwrap();
}

#[test]
fn a_batch_without_its_closed_tab_reuses_a_hidden_shared_source_and_restores_the_view_immediately() {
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
    close_batch(&ctx, &mut app, first);
    let archive = app.editor_batch.archives.values().next().unwrap().clone();
    drop_later(app.layout_tabs.take_closed_tab(first));
    app.hold_loads = true;
    assert!(app.restore_editor_batch(&ctx, &archive, true));
    assert_eq!(app.layout_tabs.active_id(), Some(first));
    assert_eq!(app.views[0].pb.frame, 7);
    assert_eq!(app.views[0].cam, camera);
    assert_eq!(app.views[0].range, Some((2, 6)));
    assert_eq!(app.views[0].primary, Some(1));
    assert_eq!(app.views[0].armed_label, Some(LabelKey { parent: [8; 16], slot: 2 }));
    assert!(Arc::ptr_eq(app.views[0].data.as_ref().unwrap(), &data));
    assert!(Arc::ptr_eq(app.views[0].edit_document.as_ref().unwrap(), &document));
    assert!(app.views[0].held.is_none());
    assert!(app.views[0].restore.spot.is_none());
    assert!(!app.views[0].fit_pending);
    let other = &app.layout_tabs.tab(second).unwrap().layout.as_ref().unwrap().views[0];
    assert_eq!(other.pb.frame, 3);
    assert_eq!(other.range, Some((0, 1)));
    assert_eq!(other.primary, Some(0));
}

#[test]
fn v2_join_12_batch_restore_from_hidden_tab_rejects_reused_uid_after_parent_change() {
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    let first = app.layout_tabs.active_id().unwrap();
    let path = "replaced_heel.takm";
    show_names(&mut app, 0, path, 1, &["Heel", "Heel"]);
    app.views[0].select(1, false);
    app.views[0].link_labeling_to_scene(true);
    let second = another_tab(&mut app);
    dock::add_view(&mut app.dock, 0, dock::NOMINAL_AREA);
    show_names(&mut app, 0, path, 2, &["Heel", "Heel"]);
    Arc::make_mut(app.views[0].data.as_mut().unwrap()).markers[1].parent = Some([77; 16]);
    app.switch_layout_tab_internal(first);
    app.observe(false);
    close_batch(&ctx, &mut app, first);
    let archive = app.editor_batch.archives.values().next().unwrap().clone();
    drop_later(app.layout_tabs.take_closed_tab(first));
    app.hold_loads = true;
    assert!(app.restore_editor_batch(&ctx, &archive, true));
    let view = &app.views[0];
    assert_eq!(app.layout_tabs.active_id(), Some(first));
    assert!(view.shares_document(&app.layout_tabs.tab(second).unwrap().layout.as_ref().unwrap().views[0]));
    assert!(view.pick_warning && view.selected.is_empty() && view.primary.is_none());
    assert_eq!(view.labels.linked_pick.track, None);
    assert!(view.edit_selection_state().selected.is_empty());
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
fn a_tab_rename_replays_by_id_and_a_tab_move_is_no_step() {
    use layout_tabs::TabAction;
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    let first = app.layout_tabs.active_id().unwrap();
    let second = another_tab(&mut app);
    let third = another_tab(&mut app);
    app.observe(false);
    let name = app.layout_tabs.tab(first).unwrap().name.clone();
    app.layout_strip_action(&ctx, TabAction::Rename { id: first, name: "walk".into() });
    app.layout_strip_action(&ctx, TabAction::Move { id: third, to_index: 0 });
    assert_eq!(app.history.actions, ["TabRename", "TabMove"]);
    assert_eq!(app.history.kinds(), ["TabRename"]);
    let order = |app: &TakViewerApp| app.layout_tabs.tabs().iter().map(|tab| tab.id).collect::<Vec<_>>();
    app.undo_redo(&ctx, false);
    assert_eq!(app.layout_tabs.tab(first).unwrap().name, name);
    assert_eq!(order(&app), [third, first, second]);
    app.undo_redo(&ctx, true);
    assert_eq!(app.layout_tabs.tab(first).unwrap().name, "walk");
    assert_eq!(order(&app), [third, first, second]);
    assert_eq!(app.history.kinds(), ["TabRename"]);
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

/// A Comment changed in another window: its step goes with the frame and the selection beside it.
#[test]
fn a_comment_changed_elsewhere_leaves_no_step_behind() {
    let comment = |id, text: &str| Comment { id, markers: vec![], start: 1, end: 2, comment_type: String::new(), type_meaning: None, text: text.into() };
    for undone in [false, true] {
        let ctx = egui::Context::default();
        let mut app = app(&ctx);
        let first = app.layout_tabs.active_id().unwrap();
        let second = another_tab(&mut app);
        app.switch_layout_tab_internal(first);
        show_names(&mut app, 0, "a.tak", 1, &["M", "N"]);
        app.observe(false);
        let name = app.layout_tabs.tab(first).unwrap().name.clone();
        app.layout_strip_action(&ctx, layout_tabs::TabAction::Rename { id: first, name: "walk".into() });
        app.push_comment(0, Change::Edited { before: comment(4, "kept"), after: comment(4, "kept too") }, None);
        app.views[0].select(1, false);
        app.views[0].pb.set_frame(7, 0.0);
        app.push_comment(0, Change::Edited { before: comment(5, "old"), after: comment(5, "new") }, None);
        assert_eq!(app.history.kinds(), ["TabRename", "Comment", "Comment+Frame+Selection"]);
        if undone {
            let step = app.history.undo.pop().unwrap();
            app.history.redo.push(step);
        }
        app.history.forget_comment(Path::new("a.tak"), 5);
        assert_eq!(app.history.kinds(), ["TabRename", "Comment"], "undone {undone}");
        assert!(app.history.redo.is_empty(), "undone {undone}");
        app.history.forget_comment(Path::new("a.tak"), 4);
        // Ctrl+Z in another tab goes on with the step before them and moves nothing.
        app.switch_layout_tab_internal(second);
        app.observe(false);
        app.undo_redo(&ctx, false);
        assert_eq!(app.layout_tabs.tab(first).unwrap().name, name);
        assert_eq!(app.layout_tabs.active_id(), Some(second));
        let shown = &app.layout_tabs.tab(first).unwrap().layout.as_ref().unwrap().views[0];
        assert_eq!((shown.pb.frame, shown.primary), (7, Some(1)));
    }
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
    app.views[0].restore.edit_document = Some(session);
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

/// Nothing of a selection is forgotten: a change of any part goes with the Comment made beside it,
/// both sides whole, and is seen once.
#[test]
fn every_part_of_a_selection_is_recorded_once() {
    type Pick = fn(&mut View);
    let changes: [(&str, Pick); 8] = [
        ("markers", |v| { v.selected.remove(&0); }),
        ("order", |v| v.selection_order = vec![1, 0, 2]),
        ("primary", |v| v.primary = None),
        ("Comment", |v| v.picked = Some(4)),
        ("Comments", |v| v.comment_selection.single(4)),
        ("list anchors", |v| { v.labels.list_selection[0].apply(&[[1; 16], [2; 16]], &[], Some([2; 16]), panels::SelectionGesture::Plain); }),
        ("armed label", |v| v.armed_label = Some(LabelKey { parent: [8; 16], slot: 2 })),
        ("linked pick", |v| v.labels.linked_pick = panels::LinkedLabelPick { asset: None, track: Some([3; 16]) }),
    ];
    let comment = |text: &str| Comment { id: 4, markers: vec![], start: 1, end: 2, comment_type: String::new(), type_meaning: None, text: text.into() };
    for (what, change) in changes {
        let ctx = egui::Context::default();
        let mut app = app(&ctx);
        show_names(&mut app, 0, "a.tak", 1, &["M", "N", "O"]);
        app.views[0].select_many(vec![0, 1, 2], None, false);
        app.observe(false);
        let before = app.views[0].selection();
        // The marker edit of a Comment is a draft: not seen before it ends.
        app.comment_edit = Some(crate::ui::comment_list::Edit::new(0, 1, &comment("old"), 1, crate::ui::comment_list::Field::Markers, before.clone()));
        change(&mut app.views[0]);
        let after = app.views[0].selection();
        assert_ne!(before, after, "{what}");
        app.observe(true);
        assert!(app.history.actions.is_empty(), "{what}: {:?}", app.history.actions);
        app.comment_edit = None;
        app.push_comment(0, Change::Edited { before: comment("old"), after: comment("new") }, None);
        assert_eq!(app.history.kinds(), ["Comment+Selection"], "{what}");
        let Part::Selection { before: from, after: to, .. } = app.history.undo[0][1].inner() else { panic!("{what}") };
        assert_eq!((from, to), (&before, &after), "{what}");
        app.observe(true);
        assert_eq!(app.history.actions.len(), 1, "{what} is seen once");
        // Without a Comment it is an action for the log, once.
        app.views[0].set_selection(before);
        app.observe(true);
        app.observe(true);
        assert_eq!(app.history.actions, ["Comment+Selection", "Selection"], "{what}");
        assert_eq!(app.history.kinds(), ["Comment+Selection"], "{what}");
    }
}

/// A replayed action whose writing ends later: it changes sides, wherever it stands by then. An
/// undone one below a newer change goes, as a new change clears redo.
#[test]
fn an_action_replayed_in_the_background_changes_sides_when_it_ends() {
    use crate::storage::take_progress::{Pick, State, Target};
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    let pick = Pick { target: Target::Local("a.takm".into()), before: State(None), after: State(Some(2)), stamp: None };
    let types = app.comment_types.types.clone();
    let types = crate::model::comment_types::Change { before: types.clone(), after: types };
    let newer = || vec![Part::TabRename { id: 1, before: "a".into(), after: "b".into() }];
    for redo in [false, true] {
        for progress in [false, true] {
            let step = || vec![if progress { Part::Progress(pick.clone()) } else { Part::CommentTypes(types.clone()) }];
            let name = if progress { "Progress" } else { "Comment types" };
            for (what, from, left, moved) in [
                ("newest", vec![step()], vec![], true),
                ("below a newer one", vec![newer(), step(), newer()], vec!["TabRename", "TabRename"], redo),
                ("gone", vec![newer()], vec!["TabRename"], false),
            ] {
                app.history = History::default();
                app.history.merge_open = true;
                if redo { app.history.redo = from; } else { app.history.undo = from; }
                if progress {
                    let mut done = pick.clone();
                    if !redo { std::mem::swap(&mut done.before, &mut done.after); }
                    app.finish_progress_history(done, Some(redo), 0.0);
                } else {
                    app.finish_comment_types_history(types.clone(), Some((types.clone(), redo)), 0.0);
                }
                let undo = app.history.kinds();
                std::mem::swap(&mut app.history.undo, &mut app.history.redo);
                let redone = app.history.kinds();
                let (from, to) = if redo { (redone, undo) } else { (undo, redone) };
                let wanted = if moved { vec![name] } else { vec![] };
                assert!(from == left && to == wanted, "{name}, {what}, redo {redo}: {from:?}, {to:?}");
                assert_eq!(app.history.merge_open, !progress, "{name}, {what}, redo {redo}");
            }
        }
    }
}

/// `docs/behavior_undo.md`, "Replay and status": what cannot go back is skipped and said, the step
/// before it is taken.
#[test]
fn a_tab_whose_old_name_is_taken_keeps_its_new_one_and_the_step_before_is_undone() {
    use layout_tabs::TabAction;
    let ctx = egui::Context::default();
    let mut app = app(&ctx);
    let first = app.layout_tabs.active_id().unwrap();
    app.observe(false);
    app.settings.marker_order = vec!["M".into()];
    app.observe(true);
    let old = app.layout_tabs.tab(first).unwrap().name.clone();
    app.layout_strip_action(&ctx, TabAction::Rename { id: first, name: "walk".into() });
    let second = app.new_layout_tab();
    assert_eq!(app.layout_tabs.tab(second).unwrap().name, old, "a new tab takes the free name");
    assert_eq!(app.history.kinds(), ["Options", "TabRename"]);
    app.undo_redo(&ctx, false);
    let note = app.history.note.as_ref().unwrap().0.clone();
    assert_eq!((app.layout_tabs.tab(first).unwrap().name.as_str(), app.layout_tabs.tab(second).unwrap().name.as_str()), ("walk", old.as_str()));
    assert!(app.settings.marker_order.is_empty(), "{note}");
    assert_eq!(note, "Undo · Marker order · 1 skipped");
    // The same for redo, and with nothing else to do.
    app.history = History::default();
    app.observe(false);
    app.layout_strip_action(&ctx, TabAction::Rename { id: first, name: "tab2".into() });
    app.undo_redo(&ctx, false);
    assert_eq!(app.layout_tabs.tab(first).unwrap().name, "walk");
    let third = app.new_layout_tab();
    assert_eq!(app.layout_tabs.tab(third).unwrap().name, "tab2");
    app.undo_redo(&ctx, true);
    assert_eq!(app.layout_tabs.tab(first).unwrap().name, "walk");
    assert_eq!(app.history.note.as_ref().unwrap().0, "Redo · 1 skipped");
}
