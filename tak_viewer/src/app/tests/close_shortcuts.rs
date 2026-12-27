use crate::app::*;
use super::support::*;

#[test]
fn ctrl_w_closes_the_focused_view_and_panel_focus_uses_the_last_chosen_view() {
    let ctx = egui::Context::default();
    let mut app = two_views(&ctx);
    app.activate(0);
    // Dock focus can change before the next drawing pass synchronizes `active`.
    dock::focus_view(&mut app.dock, 1);
    run_frame(&ctx, &mut app, &[(ctrl(), Key::W)]);
    assert_eq!(app.open_views(), vec![0]);
    assert_eq!(app.views[0].path(), Some(Path::new("a.tak")));
    assert!(app.views[1].target().is_none());
    assert_eq!(app.active, 0);

    let ctx = egui::Context::default();
    let mut app = two_views(&ctx);
    let tab = view_tab(&ctx, &app, 1);
    click_at(&ctx, &mut app, tab.left_center() + egui::vec2(20.0, 0.0));
    assert_eq!(app.active, 1, "clicking a 3D tab chooses it");
    let (surface, node, tab) = app.dock.find_tab(&Pane::Explorer).unwrap();
    app.dock.set_active_tab((surface, node, tab));
    app.dock.set_focused_node_and_surface((surface, node));
    run_frame(&ctx, &mut app, &[(ctrl(), Key::W)]);
    assert_eq!(app.open_views(), vec![0], "panel focus keeps the last chosen 3D view");
    // The final view closes through the same shortcut.
    run_frame(&ctx, &mut app, &[(ctrl(), Key::W)]);
    assert!(app.views[0].path().is_none());
    assert!(app.open_views().is_empty());
}

#[test]
fn ctrl_w_close_and_reopen_restore_the_view_spot_range_and_overlay_and_close_is_one_action() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("ctrl_w_undo");
    let dir = _dir_guard.to_path_buf();
    let (mut app, files) = editors_app(&ctx, &dir);
    app.activate(0);
    app.views[0].pb.set_frame(6, 0.0);
    app.views[0].select(1, false);
    app.views[0].range = Some((2, 7));
    app.views[0].shown = [false, true, true];
    app.views[0].cam.yaw += 0.4;
    let yaw = app.views[0].cam.yaw;
    let data = app.views[0].data.clone().unwrap();
    let document = app.views[0].edit_document.clone().unwrap();
    let file_id = app.views[0].file_id;
    let overlay_data = app.views[0].overlays[0].as_ref().unwrap().data.clone();
    let overlay_document = app.views[0].overlay_owner().unwrap().edit_document.clone().unwrap();
    frame_with(&ctx, &mut app, vec![]);
    let before = app.history.actions.len();
    run_frame(&ctx, &mut app, &[(ctrl(), Key::W)]);
    assert_eq!(app.open_views(), vec![1]);
    assert_eq!(app.file_count(), 1);
    assert!(app.views[0].target().is_none() && app.views[0].overlay_target().is_none());
    assert_eq!(app.history.actions[before..], ["Layout"]);
    reopen_key(&ctx, &mut app);
    assert_eq!(app.open_views(), vec![0, 1]);
    assert_eq!(app.active, 0);
    assert_eq!(app.views[0].target(), Some(files[0].as_path()));
    assert_eq!(app.views[0].overlay_target(), Some(files[1].as_path()));
    assert!(app.views[0].loading.is_none() && app.views[0].overlay_loads[0].is_none(),
        "reopening restores both live files without starting another read");
    assert_eq!(app.views[0].file_id, file_id);
    assert!(std::sync::Arc::ptr_eq(&data, app.views[0].data.as_ref().unwrap()));
    assert!(std::sync::Arc::ptr_eq(&document, app.views[0].edit_document.as_ref().unwrap()));
    assert!(std::sync::Arc::ptr_eq(&overlay_data, &app.views[0].overlays[0].as_ref().unwrap().data),
        "reopening retains the same overlay without another read");
    assert!(std::sync::Arc::ptr_eq(&overlay_document,
        app.views[0].overlay_owner().unwrap().edit_document.as_ref().unwrap()));
    assert_eq!(app.views[0].pb.frame, 6);
    assert_eq!(app.views[0].range, Some((2, 7)));
    assert_eq!(app.views[0].primary, Some(1));
    assert_eq!(app.views[0].shown, [false, true, true]);
    assert_eq!(app.views[0].cam.yaw, yaw);
    run_frame(&ctx, &mut app, &[(ctrl(), Key::W)]);
    assert_eq!(app.open_views(), vec![1]);
    assert_eq!(app.file_count(), 1);
}

#[test]
fn ctrl_w_respects_exact_modifiers_text_popup_comment_edit_and_held_m() {
    let ctx = egui::Context::default();
    let mut app = two_views(&ctx);
    app.activate(1);
    for modifiers in [Modifiers::NONE, Modifiers::SHIFT, Modifiers::ALT,
        Modifiers { shift: true, ..ctrl() }, Modifiers { alt: true, ..ctrl() },
        Modifiers { shift: true, alt: true, ..ctrl() },
        Modifiers { command: true, mac_cmd: true, ..Modifiers::NONE },
        Modifiers { mac_cmd: true, ..ctrl() }]
    {
        run_frame(&ctx, &mut app, &[(modifiers, Key::W)]);
        assert_eq!(app.open_views(), vec![0, 1], "{modifiers:?}");
    }
    ctx.memory_mut(|m| m.open_popup(egui::Id::new("ctrl_w_popup")));
    run_frame(&ctx, &mut app, &[(ctrl(), Key::W)]);
    assert_eq!(app.open_views(), vec![0, 1]);
    ctx.memory_mut(|m| m.close_popup());
    key_down(&ctx, &mut app, Key::M);
    assert!(app.hold.is_none(), "TAK cannot start a Comment hold");
    run_frame(&ctx, &mut app, &[(ctrl(), Key::W)]);
    assert_eq!(app.open_views(), vec![0, 1], "physical M still has priority");
    key_up(&ctx, &mut app, Key::M);
    app.hold = Some(Hold { source: crate::model::action_source::ActionSource::shortcut("M"), slot: 1, file_id: app.views[1].file_id, start: 0, markers: vec![], wraps: 0 });
    run_frame(&ctx, &mut app, &[(ctrl(), Key::W)]);
    assert_eq!(app.open_views(), vec![0, 1]);
    assert!(app.hold.is_some());
    app.hold = None;
    let comment = Comment { id: 1, markers: vec![], start: 0, end: 1, comment_type: String::new(), type_meaning: None, text: String::new() };
    app.views[1].comments.list.apply(&Event::of(EventKind::Add, &comment, "t".into(), "b.tak|0".into()));
    app.comment_edit = Some(comment_list::Edit::new(1, app.views[1].file_id, &comment, 1, comment_list::Field::Markers, app.views[1].selection()));
    run_frame(&ctx, &mut app, &[(ctrl(), Key::W)]);
    assert_eq!(app.open_views(), vec![0, 1]);
    app.comment_edit = None;
    app.open_path_dialog();
    frame_with(&ctx, &mut app, vec![]);
    assert!(ctx.wants_keyboard_input());
    run_frame(&ctx, &mut app, &[(ctrl(), Key::W)]);
    assert_eq!(app.open_views(), vec![0, 1]);
    assert!(app.path_input.is_some());
}

#[test]
fn ctrl_w_with_no_3d_view_does_nothing_and_can_close_a_loading_view() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.dock = DockState::new(vec![Pane::Explorer]);
    let _ = ctx.run(egui::RawInput { events: vec![key_event(Key::W, true, ctrl())], ..Default::default() }, |ctx| app.handle_keys(ctx, 0.0));
    assert!(app.open_views().is_empty());
    let ctx = egui::Context::default();
    let mut app = two_views(&ctx);
    app.hold_loads = true;
    app.activate(1);
    app.open_in(&ctx, 1, "loading.tak".into());
    // No marker data is needed to close a tab whose file is still loading.
    drop_later(app.views[1].data.take());
    run_frame(&ctx, &mut app, &[(ctrl(), Key::W)]);
    assert_eq!(app.open_views(), vec![0]);
    assert!(app.views[1].loading.is_none());
}

#[test]
fn ctrl_w_pending_or_failed_comments_use_the_existing_close_dialog() {
    for pending in [true, false] {
        let ctx = egui::Context::default();
        let mut app = two_views(&ctx);
        app.activate(1);
        if pending { app.views[1].comments.pending = 1; }
        else { app.views[1].comments.failed = Some("write failed".into()); }
        let before = app.history.actions.len();
        run_frame(&ctx, &mut app, &[(ctrl(), Key::W)]);
        assert!(app.dirty_prompt.is_some(), "pending={pending}");
        assert_eq!(app.open_views(), vec![0, 1]);
        assert_eq!(app.views[1].path(), Some(Path::new("b.tak")));
        assert_eq!(app.history.actions.len(), before, "a blocked close is not an action");
    }
}
