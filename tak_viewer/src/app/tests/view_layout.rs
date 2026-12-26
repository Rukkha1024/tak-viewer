use crate::app::*;
use super::support::*;

#[test]
fn notice_draws_above_the_layout_tabs_in_the_middle_of_the_screen() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    run_frame(&ctx, &mut app, &[]);
    app.notice = Some("test notice".into());
    for _ in 0..3 {
        run_frame(&ctx, &mut app, &[]);
    }
    let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("알림"));
    let rect = ctx.memory(|m| m.area_rect(layer.id)).expect("notice window drawn");
    assert!(ctx.memory(|m| m.areas().visible_layer_ids().contains(&layer)), "notice on the top layer");
    assert!((rect.center().x - 800.0).abs() < 1.0 && (rect.center().y - 480.0).abs() < 1.0, "{rect:?}");
    if let Some(strip) = dock::layout_strip_rect(&app.dock) {
        assert!(!strip.intersects(rect), "strip {strip:?} notice {rect:?}");
    }
}

#[test]
fn toggle_keys_hide_and_restore_the_sides_on_the_drawn_screen() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    // Panes on all three sides: the graph is in its pane below the view.
    dock::graph_below(&mut app.dock);
    app.set_graph_float(false);
    let ctrl = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
    let ctrl_alt = Modifiers { alt: true, ..ctrl };
    // Where the 3D view is drawn after a key press (one more frame lets the layout settle).
    let view_after = |app: &mut TakViewerApp, keys: &[(Modifiers, Key)]| {
        run_frame(&ctx, app, keys);
        run_frame(&ctx, app, &[]);
        app.views[0].scene_rect
    };
    view_after(&mut app, &[]);
    let all = view_after(&mut app, &[]);
    assert!(all.left() > 250.0 && all.right() < 1300.0 && all.bottom() < 700.0, "panes on three sides: {all:?}");
    let no_left = view_after(&mut app, &[(ctrl, Key::B)]);
    assert!(no_left.left() < 1.0 && (no_left.bottom() - all.bottom()).abs() < 1.0, "Ctrl+B hides the left side only: {no_left:?}");
    assert!(!dock::has(&app.dock, Pane::Explorer) && dock::has(&app.dock, Pane::Labeling));
    let no_right = view_after(&mut app, &[(ctrl_alt, Key::B)]);
    assert!(no_right.left() < 1.0 && no_right.right() > 1599.0, "Ctrl+Alt+B hides the right side, not the left again: {no_right:?}");
    let alone = view_after(&mut app, &[(ctrl, Key::J)]);
    assert!(alone.bottom() > 850.0 && alone.width() > 1599.0, "Ctrl+J hides the bottom panel: {alone:?}");
    assert_eq!(dock::views(&app.dock).len() + app.hidden.left.iter().chain(&app.hidden.bottom).chain(&app.hidden.right).count(), 4, "three sides are remembered");
    // The same keys bring every side back to where it was.
    view_after(&mut app, &[(ctrl_alt, Key::B)]);
    view_after(&mut app, &[(ctrl, Key::B)]);
    let back = view_after(&mut app, &[(ctrl, Key::J)]);
    assert!((back.min - all.min).length() < 1.5 && (back.max - all.max).length() < 1.5, "{back:?} != {all:?}");
    assert_eq!(app.hidden, dock::Hidden::default());
    assert_eq!(app.active, 0);
    assert_eq!(app.dock.find_active_focused().map(|(_, t)| *t), Some(Pane::View(0)), "the 3D view keeps the keyboard");
}

#[test]
fn a_view_behind_another_tab_has_no_place_on_screen() {
    // A dropped file goes to the view under the mouse: a hidden view must not be found.
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    dock::add_view(&mut app.dock, 1, dock::NOMINAL_AREA);
    run_frame(&ctx, &mut app, &[]);
    run_frame(&ctx, &mut app, &[]);
    assert!(app.views[0].scene_rect.is_positive() && app.views[1].scene_rect.is_positive());
    // Drag view 1's tab onto view 0's tab row: view 0 stays the shown tab.
    let loc = app.dock.find_tab(&Pane::View(1)).unwrap();
    app.dock.remove_tab(loc);
    let (node, _) = app.dock.main_surface().find_tab(&Pane::View(0)).unwrap();
    if let egui_dock::Node::Leaf { tabs, .. } = &mut app.dock.main_surface_mut()[node] {
        tabs.push(Pane::View(1));
    }
    run_frame(&ctx, &mut app, &[]);
    run_frame(&ctx, &mut app, &[]);
    assert!(app.views[0].scene_rect.is_positive());
    assert!(!app.views[1].scene_rect.is_positive(), "{:?}", app.views[1].scene_rect);
}

#[test]
fn a_view_alone_covers_its_tab_row_and_has_its_own_bar() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    dock::add_view(&mut app.dock, 1, dock::NOMINAL_AREA);
    run_frame(&ctx, &mut app, &[]);
    run_frame(&ctx, &mut app, &[]);
    for k in [0, 1] {
        let (place, r) = (place_of(&app, Pane::View(k as u8)), app.views[k].scene_rect);
        assert!((r.top() - place.top()).abs() < 0.5, "view {k}: 3D up to the top of its place (name tag, no tab row): {r:?} in {place:?}");
        assert!((place.bottom() - r.bottom() - playback::DECK_H).abs() < 0.5, "view {k}: its playback bar under it: {r:?} in {place:?}");
    }
    // A pane tabbed together with view 0: that place keeps its tab row.
    let loc = app.dock.find_tab(&Pane::Labeling).unwrap();
    app.dock.remove_tab(loc);
    let (node, _) = app.dock.main_surface().find_tab(&Pane::View(0)).unwrap();
    if let egui_dock::Node::Leaf { tabs, .. } = &mut app.dock.main_surface_mut()[node] {
        tabs.push(Pane::Labeling);
    }
    run_frame(&ctx, &mut app, &[]);
    run_frame(&ctx, &mut app, &[]);
    let (place, r) = (place_of(&app, Pane::View(0)), app.views[0].scene_rect);
    assert!((r.top() - place.top() - dock::TAB_H).abs() < 0.5, "tab row kept: {r:?} in {place:?}");
    let r1 = app.views[1].scene_rect;
    assert!((r1.top() - place_of(&app, Pane::View(1)).top()).abs() < 0.5, "the other view is still alone");
}
