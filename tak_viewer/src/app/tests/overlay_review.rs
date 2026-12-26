#[test]
fn overlay_review_move_transfers_dirty_and_loading_overlays_on_undo_and_redo() {
    let ctx = egui::Context::default();
    let dir = comment_dir("overlay_review_move");
    let (mut app, paths) = overlay_app(&ctx, &dir.to_path_buf(), &["base.tak", "host.tak", "pending.tak", "dirty.tak"]);
    app.open_side(&ctx, paths[1].clone());
    arrive_all(&ctx, &mut app);
    let original = app.layout_tabs.active_id().unwrap();
    app.start_overlay_at(&ctx, 1, 1, paths[3].clone(), false);
    overlay_arrive_at(&ctx, &mut app, 1, 1, overlay_take(&paths[3], 9, 100.0));
    app.with_overlay_owner_at(&ctx, 1, 1, |app| editor_batch_prepare_dirty(app, 1));
    let document = app.views[1].overlays[1].as_ref().unwrap().document_id();
    app.start_overlay_at(&ctx, 1, 0, paths[2].clone(), false);
    app.observe(false);
    app.move_view_to_new_tab(&ctx, 1);
    assert!(app.dirty_prompt.is_none(), "moving a live owner is not a close");
    let destination = app.layout_tabs.active_id().unwrap();
    assert_ne!(destination, original);
    let assert_owner = |app: &TakViewerApp| {
        let view = app.view();
        assert_eq!(view.overlays[1].as_ref().unwrap().document_id(), document);
        assert!(view.overlays[1].as_ref().unwrap().marker_dirty());
        assert_eq!(view.overlay_reading_paths().next(), Some(paths[2].as_path()));
    };
    assert_owner(&app);
    app.undo_redo(&ctx, false);
    assert_eq!(app.layout_tabs.active_id(), Some(original));
    assert_owner(&app);
    app.undo_redo(&ctx, false);
    assert!(app.layout_tabs.tab(destination).is_none());
    app.undo_redo(&ctx, true);
    app.undo_redo(&ctx, true);
    assert_eq!(app.layout_tabs.active_id(), Some(destination));
    assert_owner(&app);
}

#[test]
fn overlay_review_recent_batch_refuses_a_duplicate_in_another_slot() {
    let ctx = egui::Context::default();
    let dir = comment_dir("overlay_review_duplicate");
    let (mut app, paths) = overlay_app(&ctx, &dir.to_path_buf(), &["a.tak", "b.tak", "c.tak"]);
    for (index, path) in paths[1..].iter().enumerate() {
        lay_over(&ctx, &mut app, path);
        overlay_arrive_at(&ctx, &mut app, 0, index, overlay_take(path, 9, 100.0));
    }
    let row = app.editor_rows().into_iter().find(|row| row.file_slot == 2).unwrap();
    app.begin_editor_batch(&ctx, [row].into(), None);
    app.name_tag_click(0, 1, true);
    lay_over(&ctx, &mut app, &paths[2]);
    overlay_arrive(&ctx, &mut app, 0);
    let before = steps(&app, 0);
    app.reopen_editor_batch(&ctx);
    assert_eq!(app.views[0].overlay_path_at(0), Some(paths[2].as_path()));
    assert!(app.views[0].overlay_target_at(1).is_none());
    assert_eq!(steps(&app, 0), before);
    assert!(matches!(app.layout_tabs.last_closed(), Some(layout_tabs::ClosedItem::Batch { .. })));
}

#[test]
fn overlay_review_undo_releases_replaced_pending_reservation_at_the_cap() {
    let ctx = egui::Context::default();
    let dir = comment_dir("overlay_review_cap");
    let names: Vec<_> = (0..31).map(|i| format!("{i}.tak")).collect();
    let names: Vec<_> = names.iter().map(String::as_str).collect();
    let (mut app, paths) = overlay_app(&ctx, &dir.to_path_buf(), &names);
    let host = app.layout_tabs.active_id().unwrap();
    for group in paths[3..30].chunks(MAX_VIEWS) {
        app.new_layout_tab();
        for path in group { app.open_side(&ctx, path.clone()); }
    }
    app.switch_layout_tab(host);
    for (index, path) in paths[1..3].iter().enumerate() {
        lay_over(&ctx, &mut app, path);
        overlay_arrive_at(&ctx, &mut app, 0, index, overlay_take(path, 9, 100.0));
    }
    app.overlay_off_at(0, 1);
    app.observe(true);
    app.overlay_on(&ctx, paths[30].clone());
    assert_eq!(app.open_file_identities(None).len(), MAX_OPEN_FILES);
    app.undo_redo(&ctx, false);
    assert_eq!(app.views[0].overlay_target_at(1), Some(paths[2].as_path()));
    assert_eq!(app.open_file_identities(None).len(), MAX_OPEN_FILES);
    assert_eq!(steps(&app, 0).1, 1);

    // A pending read in another tab cannot release its reservation for this action.
    app.undo_redo(&ctx, true);
    let other = app.layout_tabs.tabs().iter().find(|tab| tab.id != host).unwrap().id;
    app.switch_layout_tab_internal(other);
    app.start_overlay_at(&ctx, 0, 0, paths[30].clone(), false);
    app.switch_layout_tab_internal(host);
    app.observe(false);
    let before = steps(&app, 0);
    app.undo_redo(&ctx, false);
    assert_eq!(steps(&app, 0), before);
    assert!(app.history.note.as_ref().unwrap().0.contains("30개"));
    assert!(app.views[0].overlay_target_at(1).is_none());
    let other = app.layout_tabs.tab(other).unwrap().layout.as_ref().unwrap();
    assert_eq!(other.views[0].overlay_reading_path_at(0), Some(paths[30].as_path()));
}

#[test]
fn overlay_review_undo_visibility_keeps_the_other_slots_pending_reader() {
    let ctx = egui::Context::default();
    let dir = comment_dir("overlay_review_visibility");
    let (mut app, paths) = overlay_app(&ctx, &dir.to_path_buf(), &["a.tak", "b.tak", "c.tak"]);
    lay_over(&ctx, &mut app, &paths[1]);
    overlay_arrive(&ctx, &mut app, 0);
    app.overlay_on(&ctx, paths[2].clone());
    app.name_tag_click(0, 1, false);
    app.observe(true);
    app.undo_redo(&ctx, false);
    assert!(app.views[0].shown[1]);
    assert_eq!(app.views[0].overlay_reading_paths().next(), Some(paths[2].as_path()));
    overlay_arrive_at(&ctx, &mut app, 0, 1, overlay_take(&paths[2], 9, 100.0));
    assert_eq!(app.views[0].overlay_path_at(1), Some(paths[2].as_path()));
}

#[test]
fn overlay_review_cancelled_overlay_promotes_waiting_primary() {
    let ctx = egui::Context::default();
    let dir = comment_dir("overlay_review_promote");
    let (mut app, paths) = overlay_app(&ctx, &dir.to_path_buf(), &["a.tak", "b.tak", "c.tak"]);
    lay_over(&ctx, &mut app, &paths[1]);
    overlay_arrive(&ctx, &mut app, 0);
    app.overlay_on(&ctx, paths[2].clone());
    app.open_side(&ctx, paths[2].clone());
    assert_eq!(app.views[1].waiting_shared_path(), Some(paths[2].as_path()));
    let tab = app.layout_tabs.active_id().unwrap();
    app.editor_action(&ctx, crate::ui::explorer::open_editors::EditorAction::OverlayOff(tab, 0, 1));
    frame_with(&ctx, &mut app, vec![]);
    assert!(app.views[1].waiting_shared_path().is_none());
    assert_eq!(app.views[1].loading.as_ref().map(|(p, _)| p), Some(&paths[2]));
    arrive(&ctx, &mut app, 1);
    assert_eq!(app.views[1].path(), Some(paths[2].as_path()));
}

#[test]
fn overlay_review_escape_leaves_picks_to_popup_then_consumes_the_next_press() {
    let ctx = egui::Context::default();
    let mut app = two_views(&ctx);
    app.pick_views_for_shot(&[0, 1]);
    app.views[app.active].range = Some((2, 5));
    ctx.memory_mut(|m| m.open_popup(egui::Id::new("overlay_review_popup")));
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    assert_eq!(app.view_pick_order(1), Some(2));
    assert_eq!(app.view().range, Some((2, 5)));
    ctx.memory_mut(|m| m.close_popup());
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    assert_eq!(app.view_pick_order(1), None);
    assert_eq!(app.view().range, Some((2, 5)));
}
