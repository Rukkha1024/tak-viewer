use crate::app::*;
use super::support::*;

#[test]
fn graph_floats_over_its_view_takes_the_mouse_and_goes_back_to_the_panel() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.set_graph_float(true);
    let (_tx, rx) = std::sync::mpsc::channel();
    app.views[0].show(views::sample_data("a.tak", &["M"]), rx, 10, 1.0, 0.0);
    frame_with(&ctx, &mut app, vec![]);
    frame_with(&ctx, &mut app, vec![]);
    assert_eq!(app.views[0].graph_rect, None, "no marker selected: no graph");
    let whole = app.views[0].scene_rect;
    assert!(whole.bottom() > 850.0, "nothing below the 3D but its playback bar: {whole:?}");
    let release = app.views[0].lanes.hold_marker_topology();
    app.views[0].select(0, false);
    frame_with(&ctx, &mut app, vec![]);
    let g = app.views[0].graph_rect.expect("a selected marker's graph floats over the 3D");
    assert!(app.views[0].scene_rect == whole && whole.contains_rect(g), "the 3D keeps its size, the graph is inside it: {g:?} in {whole:?}");
    assert!((g.bottom() - (whole.bottom() - 6.0)).abs() < 0.5 && (g.width() - (whole.width() - 12.0)).abs() < 0.5, "first place: along the bottom, as wide as the view");
    assert!(app.views[0].lanes.marker_topology_pending());
    // A click inside the graph goes to that frame; the 3D under it does not get the click
    // (a click on empty 3D would clear the selection).
    click_at(&ctx, &mut app, egui::pos2(g.right() - 12.0, g.center().y - 10.0));
    assert_eq!(app.views[0].pb.frame, 9, "click near the right end of the graph: last frame");
    assert_eq!(app.views[0].primary, Some(0), "the selection is kept");
    assert!(app.views[0].lanes.marker_topology_pending(), "the click sought before topology arrived");
    release.send(()).unwrap();
    wait_marker_graph(&ctx, &mut app, 0);
    idle(&ctx, &mut app);
    app.views[0].pb.set_frame(0, 0.0);
    click_at(&ctx, &mut app, egui::pos2(g.right() - 12.0, g.center().y - 10.0));
    assert_eq!(app.views[0].pb.frame, 9, "the same click seeks to the same frame after topology");
    assert_eq!(app.views[0].primary, Some(0));
    // Folded: only the name tag is left, the graph itself is gone.
    app.settings.graph_boxes[0].collapsed = true;
    frame_with(&ctx, &mut app, vec![]);
    assert_eq!(app.views[0].graph_rect, None);
    app.settings.graph_boxes[0].collapsed = false;
    // GRAPH below the view: the 3D gets lower, nothing floats.
    dock::graph_below(&mut app.dock);
    app.set_graph_float(false);
    frame_with(&ctx, &mut app, vec![]);
    frame_with(&ctx, &mut app, vec![]);
    assert!(dock::has(&app.dock, Pane::Graph) && app.views[0].graph_rect.is_none());
    assert!(app.views[0].scene_rect.bottom() < whole.bottom() - 100.0, "{:?}", app.views[0].scene_rect);
    // "Float Graph" in the pane, alone in its place: it closes and the graph floats where it was.
    app.apply(Some(Action::GraphOver3d), 0.0);
    frame_with(&ctx, &mut app, vec![]);
    frame_with(&ctx, &mut app, vec![]);
    assert!(!dock::has(&app.dock, Pane::Graph) && app.settings.graph_float);
    assert_eq!(app.views[0].graph_rect, Some(g));
    // The graph pane opened some other way (Ctrl+J): the graph is there, not floating.
    app.show_pane(Pane::Graph);
    frame_with(&ctx, &mut app, vec![]);
    assert!(app.views[0].graph_rect.is_none());
}

#[test]
fn floating_graph_resizes_by_its_corner_moves_by_its_tag_and_its_buttons_fold_it_and_send_it_to_the_pane() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.set_graph_float(true);
    let (_tx, rx) = std::sync::mpsc::channel();
    app.views[0].show(views::sample_data("a.tak", &["M"]), rx, 10, 1.0, 0.0);
    app.views[0].select(0, false);
    wait_marker_graph(&ctx, &mut app, 0);
    // The graph lives in the whole 3D as drawn (the view is alone: no tab row).
    let area = app.views[0].scene_rect;
    let view_tag = view_tab(&ctx, &app, 0);
    let name_w = marker_name_w(&ctx);
    let points = |app: &TakViewerApp| graph_float::test_points(Kind::Marker, &app.settings.graph_boxes[0], area, view_tag, name_w);
    let near = |a: egui::Rect, b: egui::Rect| (a.min - b.min).length() < 1.0 && (a.max - b.max).length() < 1.0;
    let cam = (app.views[0].cam.yaw, app.views[0].cam.pitch);
    let g = app.views[0].graph_rect.expect("the graph floats");

    // Lower-right corner: 400 narrower, 20 lower in height; the top-left corner stays.
    drag(&ctx, &mut app, g.max - egui::vec2(3.0, 3.0), g.max - egui::vec2(403.0, 23.0));
    let small = app.views[0].graph_rect.unwrap();
    assert!(near(small, egui::Rect::from_min_max(g.min, g.max - egui::vec2(400.0, 20.0))), "{small:?} from {g:?}");

    // The name tag drags the graph: it follows the mouse exactly.
    let tag = points(&app)[0];
    drag(&ctx, &mut app, tag, tag + egui::vec2(150.0, -200.0));
    let moved = app.views[0].graph_rect.unwrap();
    assert!(near(moved, small.translate(egui::vec2(150.0, -200.0))), "{moved:?} from {small:?}");
    assert!(area.contains_rect(moved));
    assert_eq!(app.views[0].primary, Some(0), "the 3D under the graph got no click or box selection");
    assert_eq!((app.views[0].cam.yaw, app.views[0].cam.pitch), cam);

    // ▼ folds it to the tag, which stays where it is; ▲ unfolds it there again.
    let fold = points(&app)[2];
    click_at(&ctx, &mut app, fold);
    assert!(app.settings.graph_boxes[0].collapsed && app.views[0].graph_rect.is_none());
    assert!((points(&app)[0] - (tag + egui::vec2(150.0, -200.0))).length() < 1.0, "the folded tag is where the tag was");
    // Folded, the tag is dragged the same way, also to where the open graph would not fit.
    let folded = points(&app)[0];
    drag(&ctx, &mut app, folded, area.max - egui::vec2(120.0, 30.0));
    assert!((points(&app)[0] - (area.max - egui::vec2(120.0, 30.0))).length() < 1.0);
    let unfold = points(&app)[2];
    click_at(&ctx, &mut app, unfold);
    let reopened = app.views[0].graph_rect.expect("unfolded");
    assert!(reopened.size() == moved.size() && area.contains_rect(reopened), "{reopened:?}");

    // The other button sends the graph to the GRAPH pane below the view.
    let to_pane = points(&app)[1];
    click_at(&ctx, &mut app, to_pane);
    frame_with(&ctx, &mut app, vec![]);
    assert!(dock::has(&app.dock, Pane::Graph) && !app.settings.graph_float && app.views[0].graph_rect.is_none());
    // Place, size and folded state are saved with the settings.
    app.sync_settings();
    let back: Settings = ron::from_str(&ron::to_string(&app.settings).unwrap()).unwrap();
    assert_eq!(back.graph_boxes, app.settings.graph_boxes);
    assert!(back.graph_boxes[0].pos.is_some() && back.graph_boxes[0].size.is_some());
}

#[test]
fn the_graph_goes_up_into_the_tab_row_of_a_view_alone_and_works_there() {
    // A view alone has no tab row: its 3D reaches the top of its place and the graph may go
    // there too, right of the name tag.
    let ctx = egui::Context::default();
    let (mut app, tab) = one_view_with_graph(&ctx);
    let whole = app.views[0].scene_rect;
    let row_bottom = whole.top() + dock::TAB_H;
    assert!((tab.top() - whole.top()).abs() < 0.5, "the 3D is drawn up over the tab row: {tab:?} in {whole:?}");
    let name_w = marker_name_w(&ctx);
    let points = |app: &TakViewerApp| graph_float::test_points(Kind::Marker, &app.settings.graph_boxes[0], whole, tab, name_w);
    // Smaller, then dragged by its tag to the top, right of the view's name tag.
    app.settings.graph_boxes[0].size = Some([400.0, 120.0]);
    frame_with(&ctx, &mut app, vec![]);
    let before = app.views[0].graph_rect.expect("the graph floats");
    let grip = points(&app)[0];
    let to = egui::pos2(tab.right() + 300.0, 1.0);
    drag(&ctx, &mut app, grip, to);
    let g = app.views[0].graph_rect.unwrap();
    assert!((g.top() - (whole.top() + 6.0)).abs() < 0.5, "as high as the 3D goes: in the tab row: {g:?} in {whole:?}");
    assert!((g.left() - (before.left() + to.x - grip.x)).abs() < 0.5 && g.left() > tab.right(), "beside the name tag, where it was let go: {g:?}");
    assert_eq!(g.size(), before.size());
    frame_with(&ctx, &mut app, vec![]);
    frame_with(&ctx, &mut app, vec![]);
    assert_eq!(app.views[0].graph_rect, Some(g), "it stays there");
    assert!(points(&app)[0].y < row_bottom, "its own tag is in the row too");

    // Inside the graph, in the tab row: a click goes to that frame (the 3D under it and the
    // dock do not take it: a click on empty 3D would clear the selection).
    let at = egui::pos2(g.right() - 12.0, g.top() + 14.0);
    assert!(at.y < row_bottom);
    click_at(&ctx, &mut app, at);
    assert_eq!(app.views[0].pb.frame, 9, "click near the right end of the graph: last frame");
    assert_eq!(app.views[0].primary, Some(0));
    // Wheel there zooms the graph, not the 3D.
    let dist = app.views[0].cam.distance;
    let wheel = egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, 50.0), modifiers: Modifiers::NONE };
    frame_with(&ctx, &mut app, vec![egui::Event::PointerMoved(at), wheel]);
    assert_eq!(app.views[0].cam.distance, dist, "the 3D under the graph does not zoom");
    // Its top edge in the row resizes it (the row is inside its area): drag it down 40.
    let edge = egui::pos2(g.center().x, g.top());
    drag(&ctx, &mut app, edge, edge + egui::vec2(0.0, 40.0));
    let r = app.views[0].graph_rect.unwrap();
    assert!((r.top() - (g.top() + 40.0)).abs() < 0.5 && (r.bottom() - g.bottom()).abs() < 0.5, "{r:?} from {g:?}");
    // Folded in the row: its tag stays there.
    app.settings.graph_boxes[0].collapsed = true;
    frame_with(&ctx, &mut app, vec![]);
    let folded = points(&app)[0];
    drag(&ctx, &mut app, folded, egui::pos2(whole.right() - 60.0, whole.top()));
    assert!(points(&app)[0].y < row_bottom, "the folded tag goes into the row too: {:?}", points(&app)[0]);

    // The default (wide) graph pushed all the way up goes under the name tag; its own tag
    // stays clear of the view's name tag, just below it, and still moves the graph.
    app.settings.graph_boxes[0] = graph_float::GraphBox::default();
    frame_with(&ctx, &mut app, vec![]);
    let wide = app.views[0].graph_rect.unwrap();
    let grip = points(&app)[0];
    drag(&ctx, &mut app, grip, egui::pos2(grip.x, 1.0));
    let up = app.views[0].graph_rect.unwrap();
    assert!((up.top() - (whole.top() + 6.0)).abs() < 0.5 && up.size() == wide.size(), "{up:?}");
    assert!(up.intersects(tab), "under the name tag");
    let own = points(&app)[0];
    assert!(!tab.expand(2.0).contains(own) && own.y > tab.bottom() && own.y < tab.bottom() + 20.0, "its tag right below the name tag: {own:?} vs {tab:?}");
    drag(&ctx, &mut app, own, own + egui::vec2(0.0, 100.0));
    assert!((app.views[0].graph_rect.unwrap().top() - (up.top() + 100.0)).abs() < 0.5, "the moved tag still drags the graph");
}

#[test]
fn the_3d_takes_the_mouse_in_the_tab_row_right_of_the_name_tag() {
    let ctx = egui::Context::default();
    let (mut app, tab) = one_view_with_graph(&ctx);
    let whole = app.views[0].scene_rect;
    let row = egui::pos2(tab.right() + 200.0, whole.top() + dock::TAB_H / 2.0);
    assert!(app.views[0].graph_rect.is_some_and(|g| !g.contains(row)), "the graph is along the bottom");
    // Left click on empty 3D in the row clears the selection (as below the row).
    click_at(&ctx, &mut app, row);
    assert_eq!(app.views[0].primary, None);
    // A left drag from the row down over every marker: box selection.
    let shown = {
        let v = &app.views[0];
        let d = v.data.as_ref().unwrap();
        scene::project_markers(&v.cam.view(v.scene_rect), d, v.pb.frame, &app.settings.scene, &v.selected)
    };
    assert_eq!(shown.len(), 2, "both sample markers are on screen");
    let (lo, hi) = shown.iter().fold((whole.max, whole.min), |(lo, hi), p| (lo.min(p.pos), hi.max(p.pos)));
    let start = egui::pos2((hi.x + 10.0).max(tab.right() + 10.0), row.y);
    assert!(start.x < whole.right() && lo.y > whole.top() + dock::TAB_H, "markers below the row: {lo:?} {hi:?}");
    drag(&ctx, &mut app, start, egui::pos2(lo.x - 10.0, hi.y + 10.0));
    assert_eq!(app.views[0].selected.len(), 2, "box selection started in the row");
    // On the name tag the 3D does not take the mouse: a click there (egui_dock's tab) keeps
    // the selection (a click on empty 3D would clear it).
    click_at(&ctx, &mut app, tab.center());
    assert_eq!(app.views[0].selected.len(), 2, "click on the name tag at {tab:?} in {whole:?}, now at {:?}", view_tab(&ctx, &app, 0));
    // Right drag = orbit.
    let cam = (app.views[0].cam.yaw, app.views[0].cam.pitch);
    drag_with(&ctx, &mut app, row, row + egui::vec2(120.0, 60.0), egui::PointerButton::Secondary);
    assert!(app.views[0].cam.yaw != cam.0 && app.views[0].cam.pitch != cam.1, "the 3D turned");
    // Wheel = zoom.
    let dist = app.views[0].cam.distance;
    let wheel = egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, 50.0), modifiers: Modifiers::NONE };
    frame_with(&ctx, &mut app, vec![egui::Event::PointerMoved(row), wheel]);
    assert!(app.views[0].cam.distance < dist, "the 3D zoomed in");
}

#[test]
fn the_name_tag_keeps_its_drag_close_and_click_with_a_graph_parked_under_it() {
    let ctx = egui::Context::default();
    let mut app = two_views(&ctx);
    app.set_graph_float(true);
    app.views[1].select(0, false);
    app.views[1].pb.set_frame(5, 0.0);
    app.activate(0);
    // View 1's graph (as wide as the view) parked at the very top: under its name tag.
    app.settings.graph_boxes[1].pos = Some([0.0, 0.0]);
    frame_with(&ctx, &mut app, vec![]);
    frame_with(&ctx, &mut app, vec![]);
    let tab = view_tab(&ctx, &app, 1);
    let close = egui::pos2(tab.right() - 12.0, tab.center().y);
    let g = app.views[1].graph_rect.expect("view 1's graph floats");
    assert!(g.contains(tab.center()) && g.contains(close), "the graph is under the name tag: {g:?} {tab:?}");
    let frame = app.views[1].pb.frame;
    let gbox = app.settings.graph_boxes[1];
    // The name tag is painted over the graph (after it).
    let out = frame_with(&ctx, &mut app, vec![]);
    let name = text_rects(&out, "b.tak").into_iter().find(|t| tab.contains(t.center())).expect("name tag painted");
    let last_name = out.shapes.iter().rposition(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "b.tak")).unwrap();
    let graph_tag = out.shapes.iter().rposition(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "M" && g.contains(t.pos))).expect("the graph's tag is painted");
    assert!(last_name > graph_tag, "the name tag is on top of the graph");
    // The mouse on the name (and on its ✕) is the tab's, not the graph's.
    for p in [name.center(), close] {
        frame_with(&ctx, &mut app, vec![egui::Event::PointerMoved(p)]);
        frame_with(&ctx, &mut app, vec![]);
        assert!(view_tab_response(&ctx, &app, 1).hovered(), "egui hit-tests the tab at {p:?}");
    }
    // Click on the name: view 1 becomes the chosen one; the graph under it got nothing.
    click_at(&ctx, &mut app, name.center());
    assert_eq!(app.active, 1);
    assert_eq!(app.dock.find_active_focused().map(|(_, t)| *t), Some(Pane::View(1)), "egui_dock's tab took the click");
    assert_eq!((app.views[1].pb.frame, app.settings.graph_boxes[1]), (frame, gbox), "the graph under the tag did not take the click");
    // Drag the name tag near the left edge of view 0: view 1 moves there (v0.9.0).
    let p0 = place_of(&app, Pane::View(0));
    drag(&ctx, &mut app, name.center(), egui::pos2(p0.left() + 0.08 * p0.width(), p0.center().y));
    frame_with(&ctx, &mut app, vec![]);
    let (r0, r1) = (place_of(&app, Pane::View(0)), place_of(&app, Pane::View(1)));
    assert!(r1.right() <= r0.left() + 1.0, "view 1 moved left of view 0: {r0:?} {r1:?}");
    assert_eq!((app.views[1].pb.frame, app.settings.graph_boxes[1]), (frame, gbox), "the graph did not move or scrub");
    // ✕ on the name tag (egui_dock's close button under it) closes view 1.
    frame_with(&ctx, &mut app, vec![]);
    let tab = view_tab(&ctx, &app, 1);
    let close = egui::pos2(tab.right() - 12.0, tab.center().y);
    assert!(app.views[1].graph_rect.is_some_and(|g| g.contains(close)), "✕ still over the graph");
    click_at(&ctx, &mut app, close);
    assert_eq!(dock::views(&app.dock), vec![0], "✕ on the name tag closed view 1");
}

#[test]
fn a_view_tabbed_with_a_pane_keeps_its_graph_below_the_tab_row() {
    let ctx = egui::Context::default();
    let (mut app, _) = one_view_with_graph(&ctx);
    let loc = app.dock.find_tab(&Pane::Labeling).unwrap();
    app.dock.remove_tab(loc);
    let (node, _) = app.dock.main_surface().find_tab(&Pane::View(0)).unwrap();
    if let egui_dock::Node::Leaf { tabs, .. } = &mut app.dock.main_surface_mut()[node] {
        tabs.push(Pane::Labeling);
    }
    app.settings.graph_boxes[0].size = Some([400.0, 120.0]);
    frame_with(&ctx, &mut app, vec![]);
    frame_with(&ctx, &mut app, vec![]);
    let place = place_of(&app, Pane::View(0));
    let whole = app.views[0].scene_rect;
    assert!((whole.top() - (place.top() + dock::TAB_H)).abs() < 0.5, "tab row kept: {whole:?} in {place:?}");
    // Dragged by its tag far up: it stops below the tab row.
    let points = |app: &TakViewerApp| graph_float::test_points(Kind::Marker, &app.settings.graph_boxes[0], whole, egui::Rect::NOTHING, marker_name_w(&ctx));
    let grip = points(&app)[0];
    drag(&ctx, &mut app, grip, grip + egui::vec2(100.0, -2000.0));
    let g = app.views[0].graph_rect.unwrap();
    assert!((g.top() - (whole.top() + 6.0)).abs() < 0.5, "as high as it goes: below the tab row: {g:?} in {place:?}");
    frame_with(&ctx, &mut app, vec![]);
    assert_eq!(app.views[0].graph_rect, Some(g));
    // A right drag in the tab row is not the 3D's.
    let cam = (app.views[0].cam.yaw, app.views[0].cam.pitch);
    let row = egui::pos2(place.right() - 40.0, place.top() + dock::TAB_H / 2.0);
    drag_with(&ctx, &mut app, row, row + egui::vec2(120.0, 60.0), egui::PointerButton::Secondary);
    assert_eq!((app.views[0].cam.yaw, app.views[0].cam.pitch), cam);
}
