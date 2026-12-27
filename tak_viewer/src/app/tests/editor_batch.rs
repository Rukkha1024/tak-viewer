use crate::app::*;
use super::support::*;

// Exercise the existing real frame/load/undo fixtures.

#[test]
fn editor_batch_close_is_one_action_and_reopens_as_one_recent_item() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("editor_batch_close");
    let dir = _dir_guard.to_path_buf();
    let (mut app, files) = editors_app(&ctx, &dir);
    app.views[0].pb.set_frame(6, 0.0);
    app.views[0].select(1, false);
    app.views[0].range = Some((2, 7));
    app.views[0].labels.list_selection[0].anchor = Some([2; 16]);
    let anchors = app.views[0].labels.list_selection.clone();
    app.views[0].shown = [false, true, true];
    app.select_all_editors();
    let selection = app.editor_selection.clone();
    let layout = dock::shape(&app.dock);
    let before = app.history.actions.len();
    app.close_selected_editors(&ctx);
    assert!(app.open_views().is_empty());
    assert_eq!(app.history.actions[before..], ["Layout", "TabLifecycle", "EditorBatch"], "its closes, then one close action including the list selection");
    reopen_key(&ctx, &mut app);
    arrive_all(&ctx, &mut app);
    if app.views[0].overlay_loads[0].is_some() { overlay_arrive(&ctx, &mut app, 0); }
    assert_eq!(app.open_views().len(), 2);
    assert_eq!(app.views[0].pb.frame, 6);
    assert_eq!(app.views[0].primary, Some(1));
    assert_eq!(app.views[0].range, Some((2, 7)));
    assert_eq!(app.views[0].labels.list_selection, anchors);
    assert_eq!(app.views[0].overlay_target(), Some(files[1].as_path()));
    assert_eq!(app.views[0].shown, [false, true, true]);
    assert_eq!(app.editor_selection, selection);
    assert_eq!(dock::shape(&app.dock), layout);
    app.close_selected_editors(&ctx);
    assert!(app.open_views().is_empty());
    run_frame(&ctx, &mut app, &[(Modifiers { ctrl: true, shift: true, ..Modifiers::NONE }, Key::T)]);
    arrive_all(&ctx, &mut app);
    if app.views[0].overlay_loads[0].is_some() { overlay_arrive(&ctx, &mut app, 0); }
    assert_eq!(app.open_views().len(), 2);
    assert_eq!(app.editor_selection, selection);
    assert_eq!(app.views[0].labels.list_selection, anchors);
    let reopened = app.history.actions.len();
    app.reopen_editor_batch(&ctx);
    assert_eq!(app.history.actions.len(), reopened, "the whole batch occupied only one recent entry");
}

#[test]
fn editor_batch_overlay_only_keeps_both_base_views_and_restores_with_one_reopen() {
    use crate::ui::explorer::open_editors::EditorAction;
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("editor_batch_overlay");
    let dir = _dir_guard.to_path_buf();
    let (mut app, files) = editors_app(&ctx, &dir);
    let id = app.editor_rows().into_iter().find(|id| id.file_slot > 0).unwrap();
    let shown = app.views[0].shown;
    app.editor_action(&ctx, EditorAction::Select { id: id.clone(), ctrl: true, shift: false });
    assert_eq!(app.views[0].shown, shown, "modified selection must not toggle visibility");
    let before = app.history.actions.len();
    app.close_selected_editors(&ctx);
    assert_eq!(app.open_views().len(), 2);
    assert!(app.views[0].overlay_target().is_none());
    assert_eq!(app.history.actions[before..], ["Layout", "EditorBatch"]);
    reopen_key(&ctx, &mut app);
    if app.views[0].overlay_loads[0].is_some() { overlay_arrive(&ctx, &mut app, 0); }
    assert_eq!(app.views[0].overlay_target(), Some(files[1].as_path()));
    assert!(app.editor_selection.selected.contains(&id));
}

#[test]
fn editor_batch_discard_then_cancel_preserves_all_views_and_both_pending_documents() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("editor_batch_cancel");
    let dir = _dir_guard.to_path_buf();
    let (mut app, _) = editors_app(&ctx, &dir);
    for slot in [0, 1] { app.views[slot].comments.failed = Some(format!("unsaved-{slot}")); }
    app.select_all_editors();
    let before = app.history.actions.len();
    app.close_selected_editors(&ctx);
    assert!(app.dirty_prompt.is_some());
    app.discard_pending_transition(&ctx);
    assert!(app.dirty_prompt.is_some(), "second document must still ask");
    assert_eq!(app.views[0].comments.failed.as_deref(), Some("unsaved-0"), "first Discard is only staged");
    frame_with(&ctx, &mut app, vec![]);
    let out = frame_with(&ctx, &mut app, vec![]);
    let cancel = text_rects(&out, "Cancel")[0].center();
    click_at(&ctx, &mut app, cancel);
    assert!(app.dirty_prompt.is_none());
    assert_eq!(app.open_views().len(), 2);
    assert_eq!(app.views[0].comments.failed.as_deref(), Some("unsaved-0"));
    assert_eq!(app.views[1].comments.failed.as_deref(), Some("unsaved-1"));
    assert_eq!(app.history.actions.len(), before, "cancel creates no close action");
    // A new request must ask again; a cancelled staged discard is never reused.
    app.close_selected_editors(&ctx);
    app.discard_pending_transition(&ctx);
    assert!(app.dirty_prompt.is_some());
    app.discard_pending_transition(&ctx);
    assert!(app.open_views().is_empty());
    assert_eq!(app.history.actions[before..], ["Layout", "TabLifecycle", "EditorBatch"]);
    reopen_key(&ctx, &mut app);
    arrive_all(&ctx, &mut app);
    if app.views[0].overlay_loads[0].is_some() { overlay_arrive(&ctx, &mut app, 0); }
    assert!(app.views[0].comments.failed.is_none(), "discarded edits stay discarded after reopening");
    assert!(app.views[1].comments.failed.is_none());
}

#[test]
fn editor_batch_reopen_uses_free_slots_and_preserves_a_file_opened_later() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("editor_batch_reopen_later");
    let dir = _dir_guard.to_path_buf();
    let (mut app, _) = editors_app(&ctx, &dir);
    app.select_all_editors();
    app.close_selected_editors(&ctx);
    let later = dir.join("later.tak");
    std::fs::write(&later, b"held test file").unwrap();
    app.open(&ctx, later.clone());
    arrive_all(&ctx, &mut app);
    dock::hide(&mut app.dock, Pane::Labeling);
    assert!(app.dock.find_tab(&Pane::Labeling).is_none());
    app.reopen_editor_batch(&ctx);
    assert!(app.dock.find_tab(&Pane::Labeling).is_none(), "reopening tab layouts preserves current shared side panels");
    arrive_all(&ctx, &mut app);
    let rows = app.editor_rows();
    let overlay = rows.iter().find(|row| row.file_slot > 0).expect("the original overlay occurrence is restored");
    assert_eq!(app.layout_tabs.active_id(), Some(overlay.tab_id));
    if app.views[overlay.slot].overlay_loads[0].is_some() { overlay_arrive(&ctx, &mut app, overlay.slot); }
    assert!(app.views[overlay.slot].overlay_target().is_some());
    assert_eq!(rows.len(), 4, "two original base views, their overlay, and the later file");
    assert_eq!(app.open_views().len(), 2, "the original two-view tab is restored separately");
    let later_row = rows.iter().find(|row| row.path == later && row.file_slot == 0).expect("the later file keeps its own tab/view occurrence");
    assert_ne!(later_row.tab_id, overlay.tab_id);
    assert_eq!(app.editor_selection.selected.len(), 3);
}

/// What the user sees again in a view that comes back.
#[derive(Debug, PartialEq)]
struct Seen {
    frame: i64,
    yaw: f32,
    selected: Vec<usize>,
    range: Option<(i64, i64)>,
    playback: tak_core::playback::PlaybackControls,
    comment: Option<u64>,
    comments: Vec<u64>,
    anchors: [crate::ui::panels::ListSelectionState; 2],
    linked: crate::ui::panels::LinkedLabelPick,
}

fn seen(view: &View) -> Seen {
    Seen {
        frame: view.pb.frame, yaw: view.cam.yaw, selected: view.ordered_selection(), range: view.range,
        playback: view.pb.controls(), comment: view.picked, comments: view.comment_selection.ids().collect(),
        anchors: view.labels.list_selection.clone(), linked: view.labels.linked_pick,
    }
}

/// `a.takm` twice and `b.tak`, each view of `a.takm` with a state of its own. Both are closed together, a later
/// file takes the first place, so the batch comes back in other places and must read the file again.
fn one_file_twice_reopened(ctx: &egui::Context, dir: &Path) -> (TakViewerApp, [Seen; 2]) {
    comments_on_disk(dir, &[(1, &["M"], 1, 2), (2, &["N"], 3, 4)]);
    let (mut app, files) = overlay_app(ctx, dir, &["a.takm", "b.tak", "c.tak"]);
    app.open_side(ctx, files[0].clone());
    app.open_side(ctx, files[1].clone());
    frame_with(ctx, &mut app, vec![]);
    arrive_all(ctx, &mut app);
    assert_eq!(app.views.each_ref().map(|view| view.path().map(Path::to_path_buf)),
        [Some(files[0].clone()), Some(files[0].clone()), Some(files[1].clone()), None]);
    let states = [0, 1].map(|slot| {
        let view = &mut app.views[slot];
        view.select(1 - slot, false);
        view.picked = Some(1 + slot as u64);
        view.comment_selection.single(1 + slot as u64);
        view.pb.set_working_range(slot as i64, 8, 0.0);
        view.pb.set_frame(5 + slot as i64, 0.0);
        view.range = Some((2, 6 + slot as i64));
        view.cam.yaw = 0.5 + slot as f32;
        view.labels.list_selection[slot].anchor = Some([1 + slot as u8; 16]);
        view.labels.linked_pick = crate::ui::panels::LinkedLabelPick { asset: None, track: Some([2 - slot as u8; 16]) };
        seen(view)
    });
    assert_ne!(states[0], states[1]);
    app.observe(false);
    for row in app.editor_rows().into_iter().filter(|row| row.path == files[0]) { app.editor_selection.selected.insert(row); }
    assert_eq!(app.editor_selection.selected.len(), 2);
    app.close_selected_editors(ctx);
    assert_eq!(app.open_views(), [2]);
    app.open_side(ctx, files[2].clone());
    frame_with(ctx, &mut app, vec![]);
    arrive_all(ctx, &mut app);
    app.reopen_layout_item_with_context(ctx);
    assert_eq!(app.views[1].loading.as_ref().map(|(path, _)| path), Some(&files[0]), "one view reads, {:?}", app.notice);
    assert_eq!(app.views[3].waiting_shared_path(), Some(files[0].as_path()), "the other waits for it");
    (app, states)
}

#[test]
fn a_batch_brings_back_both_views_of_one_file_as_they_were() {
    let ctx = egui::Context::default();
    let dir = comment_dir("editor_batch_same_file");
    let (mut app, states) = one_file_twice_reopened(&ctx, &dir);
    arrive(&ctx, &mut app, 1);
    assert_eq!([1, 3].map(|slot| seen(&app.views[slot])), states);
}

#[test]
fn a_batch_closed_on_the_first_pose_keeps_its_state_in_another_slot() {
    let ctx = egui::Context::default();
    let dir = comment_dir("editor_batch_first_pose");
    let (mut app, files) = overlay_app(&ctx, &dir, &["a.takm", "b.takm", "c.takm", "d.takm"]);
    app.open_side(&ctx, files[2].clone());
    arrive_all(&ctx, &mut app);
    app.activate(0);
    app.open(&ctx, files[1].clone());
    let take = views::sample_take(files[1].to_str().unwrap(), &["M", "N"]);
    app.views[0].hold_stage(tak_core::view_data::ViewData::build_ssh_first_pose(take, 0));
    frame_with(&ctx, &mut app, vec![]);
    let view = &mut app.views[0];
    assert!(view.local_stage_visible() && view.loading.is_some());
    view.select(1, false);
    view.range = Some((2, 7));
    view.pb.set_working_range(0, 8, 0.0);
    view.cam.yaw += 0.7;
    view.labels.list_selection[0].anchor = Some([1; 16]);
    view.labels.linked_pick.track = Some([2; 16]);
    let expected = seen(view);
    app.observe(false);
    for row in app.editor_rows().into_iter().filter(|row| row.path == files[1]) { app.editor_selection.selected.insert(row); }
    app.close_selected_editors(&ctx);
    app.open_side(&ctx, files[3].clone());
    arrive_all(&ctx, &mut app);
    app.reopen_layout_item_with_context(&ctx);
    let slot = app.views.iter().position(|view| view.target() == Some(&files[1])).unwrap();
    assert_ne!(slot, 0);
    arrive(&ctx, &mut app, slot);
    assert_eq!(seen(&app.views[slot]), expected);
}

#[test]
fn a_file_closed_while_it_is_read_takes_nothing_from_the_one_shown_before() {
    let ctx = egui::Context::default();
    let dir = comment_dir("editor_batch_unread");
    comments_on_disk(&dir, &[(1, &["M"], 1, 2)]);
    std::fs::copy(dir.join("a.takm"), dir.join("b.takm")).unwrap();
    let (mut app, files) = overlay_app(&ctx, &dir, &["a.takm", "b.takm", "c.tak", "d.tak"]);
    app.open_side(&ctx, files[2].clone());
    frame_with(&ctx, &mut app, vec![]);
    arrive_all(&ctx, &mut app);
    let view = &mut app.views[0];
    view.picked = Some(1);
    view.comment_selection.single(1);
    view.labels.list_selection[0].anchor = Some([1; 16]);
    view.labels.linked_pick.track = Some([1; 16]);
    app.activate(0);
    app.open(&ctx, files[1].clone());
    assert!(app.views[0].loading.is_some() && app.views[0].path() == Some(&files[0]));
    app.observe(false);
    for row in app.editor_rows().into_iter().filter(|row| row.path == files[1]) { app.editor_selection.selected.insert(row); }
    app.close_selected_editors(&ctx);
    app.open_side(&ctx, files[3].clone());
    frame_with(&ctx, &mut app, vec![]);
    arrive_all(&ctx, &mut app);
    app.reopen_layout_item_with_context(&ctx);
    let slot = (0..MAX_VIEWS).find(|&slot| app.views[slot].target() == Some(&files[1])).unwrap_or_else(|| panic!("{:?}", app.notice));
    arrive(&ctx, &mut app, slot);
    let seen = seen(&app.views[slot]);
    assert_eq!((seen.comment, seen.comments, seen.anchors, seen.linked), (None, vec![], Default::default(), Default::default()));
}

/// The view that reads closes first: the waiting one reads the file itself, or is closed and opened once more.
#[test]
fn a_view_that_waited_for_another_reader_comes_back_as_it_was() {
    for closed_again in [false, true] {
        let ctx = egui::Context::default();
        let dir = comment_dir("editor_batch_waiter");
        let (mut app, [_, state]) = one_file_twice_reopened(&ctx, &dir);
        app.close_view(1);
        frame_with(&ctx, &mut app, vec![]);
        assert!(app.views[3].loading.is_some(), "the read goes on for the view that waited");
        if closed_again {
            app.close_view(3);
            app.reopen_layout_item_with_context(&ctx);
            frame_with(&ctx, &mut app, vec![]);
        }
        arrive(&ctx, &mut app, 3);
        assert_eq!(seen(&app.views[3]), state, "closed_again={closed_again}");
    }
}

#[test]
fn editor_batch_hidden_tabs_keep_duplicate_file_occurrences_and_one_recent_entry() {
    let ctx = egui::Context::default();
    let mut app = one_view(&ctx);
    let first = app.layout_tabs.active_id().unwrap();
    app.views[0].pb.set_frame(2, 0.0);
    app.views[0].range = Some((1, 3));
    app.views[0].labels.list_selection[0].anchor = Some([1; 16]);
    let second = app.new_layout_tab();
    app.open(&ctx, PathBuf::from("a.tak"));
    app.views[0].pb.set_frame(7, 0.0);
    app.views[0].range = Some((5, 8));
    let document = app.views[0].edit_document.as_ref().unwrap().clone();
    app.observe(false);
    app.select_all_editors();
    assert_eq!(app.editor_selection.selected.len(), 2);
    let selected = app.editor_selection.clone();
    let before = app.history.actions.len();
    app.close_selected_editors(&ctx);
    assert!(app.layout_tabs.tabs().is_empty());
    assert_eq!(app.history.actions[before..], ["TabLifecycle", "TabLifecycle", "EditorBatch"]);
    assert!(matches!(app.layout_tabs.last_closed(), Some(layout_tabs::ClosedItem::Batch { .. })));
    app.reopen_layout_item_with_context(&ctx);
    assert_eq!(app.layout_tabs.tabs().len(), 2);
    assert_eq!(app.editor_selection, selected);
    assert_eq!(app.layout_tabs.active_id(), Some(second));
    assert_eq!(app.views[0].pb.frame, 7);
    assert_eq!(app.views[0].range, Some((5, 8)));
    assert!(std::sync::Arc::ptr_eq(&document, app.views[0].edit_document.as_ref().unwrap()));
    app.switch_layout_tab_internal(first);
    assert_eq!(app.views[0].pb.frame, 2);
    assert_eq!(app.views[0].range, Some((1, 3)));
    assert_eq!(app.views[0].labels.list_selection[0].anchor, Some([1; 16]));
    app.switch_layout_tab_internal(second);
    app.observe(false);
    app.select_all_editors();
    app.close_selected_editors(&ctx);
    assert!(app.layout_tabs.tabs().is_empty());
    let recent = app.layout_tabs.closed_len();
    app.reopen_layout_item_with_context(&ctx);
    assert_eq!(app.layout_tabs.tabs().len(), 2);
    assert_eq!(app.editor_selection.selected.len(), 2);
    assert_eq!(app.layout_tabs.closed_len(), recent - 1);
}

#[test]
fn editor_batch_cancel_in_hidden_tab_restores_origin_and_keeps_all_occurrences() {
    let ctx = egui::Context::default();
    let mut app = two_views(&ctx);
    let first = app.layout_tabs.active_id().unwrap();
    app.views[0].comments.failed = Some("first unsaved".into());
    app.views[0].publish_shared_file();
    let second = app.new_layout_tab();
    let (_tx, rx) = std::sync::mpsc::channel();
    app.views[0].show(views::sample_data("c.tak", &["M"]), rx, 50, 1.0, 0.0);
    dock::set_editor_layout(&mut app.dock, &dock::EditorLayout::Leaf { slots: vec![0], active: 0 });
    app.views[0].comments.failed = Some("second unsaved".into());
    app.views[0].publish_shared_file();
    app.observe(false);
    app.select_all_editors();
    assert_eq!(app.editor_rows().len(), 3);
    let before = app.history.actions.len();
    app.close_selected_editors(&ctx);
    assert_eq!(app.layout_tabs.active_id(), Some(first));
    app.discard_pending_transition(&ctx);
    assert_eq!(app.layout_tabs.active_id(), Some(second));
    assert!(app.dirty_prompt.is_some());
    app.cancel_dirty_transition(&ctx);
    assert_eq!(app.layout_tabs.active_id(), Some(second));
    assert_eq!(app.layout_tabs.tabs().len(), 2);
    assert_eq!(app.editor_rows().len(), 3);
    assert_eq!(app.history.actions.len(), before);
    assert_eq!(app.views[0].comments.failed.as_deref(), Some("second unsaved"));
    let hidden = app.layout_tabs.tab(first).unwrap().layout.as_ref().unwrap();
    assert_eq!(hidden.views[0].comments.failed.as_deref(), Some("first unsaved"));
}

pub(super) fn editor_batch_prepare_dirty(app: &mut TakViewerApp, slot: usize) {
    let input = views::sample_document(&app.views[slot].data.as_ref().unwrap().take);
    let mut document = app.views[slot].edit_document.as_ref().unwrap().lock().unwrap();
    let revision = document.revision();
    document.install_input(revision, input).unwrap();
    drop(document);
    app.views[slot].select(0, false);
    let snapshot = app.views[slot].edit_document.as_ref().unwrap().lock().unwrap().snapshot();
    let patch = tak_core::edit::delete::delete_samples(&snapshot, &tak_core::edit::delete::DeleteRequest {
        selection: app.views[slot].edit_selection_state(), range: None, current_frame: 0,
    }).unwrap().patch.unwrap();
    app.commit_marker_edit(slot, std::sync::Arc::new(patch)).unwrap();
}

#[test]
fn editor_batch_overlay_final_dirty_reference_prompts_before_unloading() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("editor_batch_dirty_overlay");
    let (mut app, files) = overlay_app(&ctx, &_dir_guard, &["source.tak", "host.tak"]);
    editor_batch_prepare_dirty(&mut app, 0);
    let document = app.views[0].edit_document.as_ref().unwrap().clone();
    let path = app.views[0].shared_target().unwrap();
    let (_tx, rx) = std::sync::mpsc::channel();
    app.views[1].show(views::sample_data(files[1].to_str().unwrap(), &["M", "N"]), rx, 20, 1.0, 0.0);
    dock::set_editor_layout(&mut app.dock, &dock::EditorLayout::Leaf { slots: vec![0, 1], active: 0 });
    app.start_overlay(&ctx, 1, path, false);
    app.poll_overlays(&ctx);
    assert_eq!(app.views[0].document_id(), app.views[1].overlay_document_id());
    app.close_view(0);
    assert!(app.dirty_prompt.is_none());
    app.observe(false);
    let row = app.editor_rows().into_iter().find(|row| row.file_slot > 0).unwrap();
    app.editor_selection.selected.insert(row.clone());
    app.close_selected_editors(&ctx);
    assert!(app.dirty_prompt.is_some());
    assert_eq!(app.overlay_prompt(), Some((1, 0)));
    assert!(app.views[1].overlay_target().is_some());
    app.cancel_dirty_transition(&ctx);
    assert!(app.views[1].overlay_target().is_some());
    assert!(document.lock().unwrap().is_dirty());
    app.close_selected_editors(&ctx);
    app.with_overlay_owner(&ctx, 1, |app| app.discard_pending_transition(&ctx));
    assert!(app.dirty_prompt.is_none());
    assert!(app.views[1].overlay_target().is_none());
    assert!(!document.lock().unwrap().is_dirty());
    app.reopen_layout_item_with_context(&ctx);
    assert_eq!(app.views[1].overlay_target(), Some(files[0].as_path()));
    if app.views[1].overlay_loads[0].is_some() { overlay_arrive(&ctx, &mut app, 1); }
    assert_eq!(app.views[1].overlay_target(), Some(files[0].as_path()));
    assert!(!document.lock().unwrap().is_dirty(), "discarded edits stay discarded after reopening");
}


#[test]
fn editor_batch_failed_primary_alias_refuses_every_close_before_any_clean_row() {
    let ctx = egui::Context::default();
    let mut app = two_views(&ctx);
    let first = app.layout_tabs.active_id().unwrap();
    app.views[0].comments.failed = Some("writer failed".into());
    app.views[0].publish_shared_file();
    let shared_document = app.views[0].document_id();
    let second = app.new_layout_tab();
    app.open(&ctx, PathBuf::from("a.tak"));
    assert_eq!(app.views[0].document_id(), shared_document);
    let rows = app.editor_rows();
    assert_eq!(rows.len(), 3);
    let removed: Vec<_> = rows.iter().filter(|row| row.tab_id == first).cloned().collect();
    assert_eq!(removed.len(), 2, "one clean row and one failed writer alias are selected");
    app.editor_selection.all(&removed);
    app.observe(false);
    let before = app.history.actions.len();
    let recent = app.layout_tabs.closed_len();
    let selection = app.editor_selection.clone();
    app.close_selected_editors(&ctx);
    assert!(app.dirty_prompt.is_none(), "refuse before collecting any document decision");
    assert_eq!(app.layout_tabs.active_id(), Some(second));
    assert_eq!(app.editor_rows(), rows, "no clean row or failed alias may close");
    assert_eq!(app.editor_selection, selection);
    assert_eq!(app.history.actions.len(), before, "refused batch adds no close action");
    assert_eq!(app.layout_tabs.closed_len(), recent);
    assert!(app.notice.as_deref().is_some_and(|reason| reason.contains("Comment 저장") && reason.contains("닫지 않았어요")));
    let hidden = app.layout_tabs.tab(first).unwrap().layout.as_ref().unwrap();
    assert_eq!(hidden.views[0].comments.failed.as_deref(), Some("writer failed"));
    assert!(hidden.views[1].target().is_some(), "the selected clean row is still open");
}


#[test]
fn editor_batch_repeated_reopen_restores_tab_order_with_shared_overlays() {
    // Tabs in the order they were made, then in a strip order set by hand.
    for (case, order) in [("tabs 1, 2", &[1, 2][..]), ("tabs 3, 2, 1", &[3, 2, 1])] {
        let ctx = egui::Context::default();
        let _dir_guard = comment_dir(&format!("editor_batch_{case}"));
        let (mut app, files) = editors_app(&ctx, &_dir_guard);
        let base_document = app.views[0].document_id();
        let overlay_document = app.views[0].overlay_document_id();
        assert!(base_document.is_some() && overlay_document.is_some(), "{case}");
        let mut tabs = vec![app.layout_tabs.active_id().unwrap()];
        while tabs.len() < order.len() {
            tabs.push(app.new_layout_tab());
            app.open(&ctx, files[0].clone());
            assert!(app.views[0].data.is_some(), "{case}: the repeated primary shares its loaded document");
            app.start_overlay(&ctx, 0, files[1].clone(), false);
            app.poll_overlays(&ctx);
            assert_eq!(app.views[0].document_id(), base_document, "{case}");
            assert_eq!(app.views[0].overlay_document_id(), overlay_document, "{case}");
        }
        let tab_order: Vec<_> = order.iter().map(|n| tabs[n - 1]).collect();
        if order.len() == 3 {
            for (at, &tab) in tab_order[..2].iter().enumerate() { app.layout_tabs.move_tab(tab, at); }
            app.observe(false);
        }
        let ids = |app: &TakViewerApp| app.layout_tabs.tabs().iter().map(|tab| tab.id).collect::<Vec<_>>();
        assert_eq!(ids(&app), tab_order, "{case}");
        let rows = app.editor_rows();
        assert_eq!(rows.len(), 2 * order.len() + 1, "{case}");
        assert_eq!(rows.iter().filter(|row| row.file_slot > 0).count(), order.len(), "{case}");
        app.select_all_editors();
        let selection = app.editor_selection.clone();
        for round in ["first", "second"] {
            app.close_selected_editors(&ctx);
            assert!(app.layout_tabs.tabs().is_empty(), "{case}, {round} close");
            let recent = app.layout_tabs.closed_len();
            app.reopen_layout_item_with_context(&ctx);
            assert_eq!(ids(&app), tab_order, "{case}, {round} reopen: strip order");
            assert_eq!(app.editor_rows(), rows, "{case}, {round} reopen: OPEN EDITORS keeps the tab/view/overlay row order");
            assert_eq!(app.editor_selection, selection, "{case}, {round} reopen");
            assert_eq!(app.layout_tabs.active_id(), tabs.last().copied(), "{case}, {round} reopen");
            assert_eq!(app.views[0].document_id(), base_document, "{case}, {round} reopen");
            assert_eq!(app.views[0].overlay_document_id(), overlay_document, "{case}, {round} reopen");
            let hidden_first = app.layout_tabs.tab(tabs[0]).unwrap().layout.as_ref().unwrap();
            assert_eq!(hidden_first.views[0].overlay_document_id(), overlay_document, "{case}, {round} reopen");
            assert_eq!(app.layout_tabs.closed_len(), recent - 1, "{case}, {round} reopen: the ordered tabs are one recent item");
        }
    }
}


fn editor_batch_reopen_preflight_fixture(ctx: &egui::Context) -> (
    tak_core::test_support::TempDir, TakViewerApp, Vec<PathBuf>, u64, u64, u64,
) {
    let guard = comment_dir("editor_batch_reopen_readiness");
    let (mut app, files) = overlay_app(ctx, &guard, &["ready_a.tak", "wait_b.tak"]);
    let first = app.layout_tabs.active_id().unwrap();
    let second = app.new_layout_tab();
    app.open(ctx, files[1].clone());
    arrive(ctx, &mut app, 0);
    app.observe(false);
    app.select_all_editors();
    app.close_selected_editors(ctx);
    assert!(app.layout_tabs.tabs().is_empty());
    let batch = match app.layout_tabs.last_closed().unwrap() {
        layout_tabs::ClosedItem::Batch { id, .. } => *id,
        _ => panic!("two tab closes must stay one recent batch"),
    };
    (guard, app, files, first, second, batch)
}

#[test]
fn editor_batch_reopen_preflight_keeps_entire_batch_while_later_source_load_is_held() {
    let ctx = egui::Context::default();
    let (_guard, mut app, files, first, second, batch) = editor_batch_reopen_preflight_fixture(&ctx);
    let loading_tab = app.new_layout_tab();
    app.open(&ctx, files[1].clone());
    assert!(app.views[0].loading.is_some());
    assert!(app.views[0].held.is_some(), "the fresh B reader is deliberately held");
    let rows_before = app.editor_rows();
    let history_before = app.history.actions.len();
    let recent_before = app.layout_tabs.closed_len();
    let selected_before = app.editor_selection.clone();
    app.reopen_layout_item_with_context(&ctx);
    assert_eq!(app.layout_tabs.tabs().iter().map(|tab| tab.id).collect::<Vec<_>>(), vec![loading_tab],
        "a later source refusal must not restore the ready A tab first");
    assert_eq!(app.editor_rows(), rows_before);
    assert_eq!(app.editor_selection, selected_before);
    assert_eq!(app.history.actions.len(), history_before);
    assert_eq!(app.layout_tabs.closed_len(), recent_before);
    assert!(matches!(app.layout_tabs.last_closed(), Some(layout_tabs::ClosedItem::Batch { id, .. }) if *id == batch));
    assert!(app.layout_tabs.has_closed_tab(first) && app.layout_tabs.has_closed_tab(second));
    assert!(app.notice.is_some());
    arrive(&ctx, &mut app, 0);
    let fresh_b = app.views[0].edit_document.as_ref().unwrap().clone();
    let ready_history = app.history.actions.len();
    app.reopen_layout_item_with_context(&ctx);
    assert_eq!(app.layout_tabs.tabs().iter().map(|tab| tab.id).collect::<Vec<_>>(), vec![first, second, loading_tab]);
    assert_eq!(app.editor_rows().len(), 3);
    assert_eq!(app.layout_tabs.closed_len(), recent_before - 1);
    assert_eq!(app.history.actions.len(), ready_history + 1, "one retry restores one complete batch action after the fresh load is recorded");
    assert_eq!(app.history.actions.last().map(String::as_str), Some("EditorBatch"));
    assert!(std::sync::Arc::ptr_eq(&fresh_b, app.views[0].edit_document.as_ref().unwrap()), "restored B adopts the completed live document");
}

#[test]
fn editor_batch_reopen_preflight_keeps_entire_batch_when_later_document_cannot_adopt() {
    let ctx = egui::Context::default();
    let (_guard, mut app, files, first, second, batch) = editor_batch_reopen_preflight_fixture(&ctx);
    let live_tab = app.new_layout_tab();
    let (_tx, rx) = std::sync::mpsc::channel();
    app.views[0].show(views::sample_data(files[1].to_str().unwrap(), &["M", "N"]), rx, 902, 1.0, 0.0);
    app.ensure_open_view(0);
    let fresh_b = app.views[0].edit_document.as_ref().unwrap().clone();
    let closed_b = app.layout_tabs.closed_items_mut().find_map(|item| match item {
        layout_tabs::ClosedItem::Tab(closed) if closed.tab.id == second => closed.tab.layout.as_mut().map(|runtime| &mut runtime.views[0]),
        _ => None,
    }).unwrap();
    assert!(!std::sync::Arc::ptr_eq(&fresh_b, closed_b.edit_document.as_ref().unwrap()));
    closed_b.comments.failed = Some("retained B writer has not recovered".into());
    app.observe(false);
    let rows_before = app.editor_rows();
    let history_before = app.history.actions.len();
    let recent_before = app.layout_tabs.closed_len();
    app.reopen_layout_item_with_context(&ctx);
    assert_eq!(app.layout_tabs.tabs().iter().map(|tab| tab.id).collect::<Vec<_>>(), vec![live_tab]);
    assert_eq!(app.editor_rows(), rows_before);
    assert_eq!(app.history.actions.len(), history_before);
    assert_eq!(app.layout_tabs.closed_len(), recent_before);
    assert!(matches!(app.layout_tabs.last_closed(), Some(layout_tabs::ClosedItem::Batch { id, .. }) if *id == batch));
    assert!(app.layout_tabs.has_closed_tab(first) && app.layout_tabs.has_closed_tab(second));
    let closed_b = app.layout_tabs.closed_items_mut().find_map(|item| match item {
        layout_tabs::ClosedItem::Tab(closed) if closed.tab.id == second => closed.tab.layout.as_mut().map(|runtime| &mut runtime.views[0]),
        _ => None,
    }).unwrap();
    assert_eq!(closed_b.comments.failed.as_deref(), Some("retained B writer has not recovered"));
    closed_b.comments.failed = None;
    app.reopen_layout_item_with_context(&ctx);
    assert_eq!(app.layout_tabs.tabs().iter().map(|tab| tab.id).collect::<Vec<_>>(), vec![first, second, live_tab]);
    assert_eq!(app.editor_rows().len(), 3);
    assert_eq!(app.layout_tabs.closed_len(), recent_before - 1);
    assert_eq!(app.history.actions.len(), history_before + 1);
    assert!(std::sync::Arc::ptr_eq(&fresh_b, app.views[0].edit_document.as_ref().unwrap()));
}
