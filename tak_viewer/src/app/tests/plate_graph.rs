use crate::app::*;
use super::support::*;

#[test]
fn hidden_force_plates_do_not_catch_clicks() {
    let ctx = egui::Context::default();
    let mut app = views_with_plates(&ctx, 1);
    let at = plate_middle(&app, 0, 0);
    app.settings.scene.plates = false;
    click_at(&ctx, &mut app, at);
    assert_eq!(app.views[0].plate, None);
    idle(&ctx, &mut app);
    app.settings.scene.plates = true;
    let at = plate_middle(&app, 0, 0);
    click_at(&ctx, &mut app, at);
    assert_eq!(app.views[0].plate, Some(0));
}

#[test]
fn a_click_on_a_plate_chooses_it_keeps_the_markers_and_floats_its_fz_over_that_view_only() {
    // One force plate is chosen at a time, so its graph floats like the marker graph.
    let ctx = egui::Context::default();
    let mut app = views_with_plates(&ctx, 2);
    assert!(app.views[0].graph_rect.is_some() && app.views[0].plate_rect.is_none(), "no plate chosen: no plate graph");
    let p1 = plate_middle(&app, 0, 0);
    click_at(&ctx, &mut app, p1);
    assert_eq!(app.views[0].plate, Some(0), "the click chose P1");
    assert_eq!((app.views[0].primary, app.views[0].selected.len()), (Some(0), 1), "the marker selection stays");
    assert_eq!(app.views[1].plate, None, "the other view has its own choice");
    // Both graphs float over view 0, each in its own place: the plate's along the top just
    // below the tab-row strip, the marker's along the bottom. None over view 1.
    let (whole, g, p) = (app.views[0].scene_rect, app.views[0].graph_rect.unwrap(), app.views[0].plate_rect.expect("P1's Fz floats"));
    assert!((p.top() - (whole.top() + dock::TAB_H)).abs() < 0.5 && (p.width() - (whole.width() - 12.0)).abs() < 0.5, "{p:?} in {whole:?}");
    assert!(p.bottom() < g.top() && whole.contains_rect(p), "{p:?} {g:?}");
    assert!(app.views[1].plate_rect.is_none() && app.views[1].graph_rect.is_some());
    let tags: Vec<egui::Rect> = text_rects(&frame_with(&ctx, &mut app, vec![]), "P1");
    assert!(tags.iter().any(|t| p.contains(t.center())), "■ P1 name tag on the plate graph");
    // A click inside it goes to that frame in that view only (after the double-click time:
    // a double click shows the whole range instead).
    idle(&ctx, &mut app);
    click_at(&ctx, &mut app, egui::pos2(p.right() - 12.0, p.center().y));
    assert_eq!((app.views[0].pb.frame, app.views[1].pb.frame), (9, 0));
    assert_eq!((app.views[0].plate, app.views[0].primary), (Some(0), Some(0)));
    // P1 again: un-chosen, markers still selected.
    click_at(&ctx, &mut app, p1);
    assert_eq!((app.views[0].plate, app.views[0].primary), (None, Some(0)));
    assert!(app.views[0].plate_rect.is_none());
    // Chosen again, then a click on empty 3D: the markers go, the plate stays.
    click_at(&ctx, &mut app, p1);
    let empty = egui::pos2(whole.left() + 20.0, whole.center().y);
    assert!(markers_at(&app, 0, empty).is_none() && scene::pick_plate(&plate_quads(&app, 0), empty).is_none());
    click_at(&ctx, &mut app, empty);
    assert_eq!((app.views[0].plate, app.views[0].primary), (Some(0), None));
    // Ctrl+click on the plate does not choose it (Ctrl-click is for markers).
    let ctrl = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
    let button = |pressed| egui::Event::PointerButton { pos: p1, button: egui::PointerButton::Primary, pressed, modifiers: ctrl };
    let with_ctrl = |events| egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 960.0))), focused: true, modifiers: ctrl, events, ..Default::default() };
    for events in [vec![egui::Event::PointerMoved(p1)], vec![button(true)], vec![button(false)], vec![]] {
        let _ = ctx.run(with_ctrl(events), |ctx| app.frame(ctx));
    }
    assert_eq!(app.views[0].plate, Some(0));
}

#[test]
fn the_plate_graph_moves_by_its_tag_resizes_folds_and_its_x_closes_it() {
    let ctx = egui::Context::default();
    let mut app = views_with_plates(&ctx, 1);
    app.views[0].plate = Some(0);
    frame_with(&ctx, &mut app, vec![]);
    frame_with(&ctx, &mut app, vec![]);
    let area = app.views[0].scene_rect;
    let tab = view_tab(&ctx, &app, 0);
    let w = name_w(&ctx, "P1");
    let points = |app: &TakViewerApp| graph_float::test_points(P1_FORCES, &app.settings.plate_boxes[0], area, tab, w);
    let near = |a: egui::Rect, b: egui::Rect| (a.min - b.min).length() < 1.0 && (a.max - b.max).length() < 1.0;
    let g = app.views[0].plate_rect.expect("P1's graph floats");
    let marker = app.views[0].graph_rect.expect("the marker graph floats too");
    assert!(points(&app)[0].y > tab.bottom(), "its tag is clear of the file name tag");

    // Lower-right corner: 300 narrower, 40 higher; the top-left corner stays.
    drag(&ctx, &mut app, g.max - egui::vec2(3.0, 3.0), g.max + egui::vec2(-303.0, 37.0));
    let r = app.views[0].plate_rect.unwrap();
    assert!(near(r, egui::Rect::from_min_max(g.min, g.max + egui::vec2(-300.0, 40.0))), "{r:?} from {g:?}");
    // The tag moves it, exactly with the mouse.
    let tag = points(&app)[0];
    drag(&ctx, &mut app, tag, tag + egui::vec2(100.0, 150.0));
    let moved = app.views[0].plate_rect.unwrap();
    assert!(near(moved, r.translate(egui::vec2(100.0, 150.0))), "{moved:?} from {r:?}");
    assert_eq!(app.views[0].graph_rect, Some(marker), "the marker graph keeps its own box");
    assert_eq!(app.settings.graph_boxes[0], GraphBox::default());
    // ▼ folds it to its tag, ▲ opens it there again.
    let fold = points(&app)[2];
    click_at(&ctx, &mut app, fold);
    assert!(app.settings.plate_boxes[0].collapsed && app.views[0].plate_rect.is_none() && app.views[0].plate == Some(0));
    let unfold = points(&app)[2];
    click_at(&ctx, &mut app, unfold);
    assert_eq!(app.views[0].plate_rect, Some(moved));
    // The lanes (Fx, Fy, Fz) were made once each, not again on every frame.
    assert_eq!(app.views[0].plate_lanes.builds, 3);
    // ✕: the plate is no longer chosen; the marker and its graph stay.
    let close = points(&app)[3];
    click_at(&ctx, &mut app, close);
    assert_eq!((app.views[0].plate, app.views[0].primary), (None, Some(0)));
    assert!(app.views[0].plate_rect.is_none() && app.views[0].graph_rect.is_some());
    // Place and size are saved with the settings.
    app.sync_settings();
    let back: Settings = ron::from_str(&ron::to_string(&app.settings).unwrap()).unwrap();
    assert_eq!(back.plate_boxes, app.settings.plate_boxes);
    assert!(back.plate_boxes[0].pos.is_some() && back.plate_boxes[0].size.is_some());
}

/// P1's graph with the first choice of lanes: Fx · Fy · Fz of six (`views::sample_with_plates`).
const P1_FORCES: Kind = Kind::Plate { shown: LaneSet(0b000_111), offer: LaneSet(0b111_111) };

/// Where the open "줄" list painted the lane `name` (None while the list is closed): below
/// its header "보일 줄" and right of where the graph paints its big lane letters.
fn list_item(out: &egui::FullOutput, name: &str) -> Option<egui::Rect> {
    let head = text_rects(out, "Graph Lanes").into_iter().next()?;
    text_rects(out, name).into_iter().find(|r| r.left() > head.left() && r.top() > head.bottom())
}

/// Big lane letters the graph `r` painted (at its left edge, not the "줄" list's), top to
/// bottom.
fn lane_letters(out: &egui::FullOutput, r: egui::Rect) -> Vec<&'static str> {
    // The big faded lane letters (a low first lane has its letter right of the name tag),
    // not the same names in the "줄" list: told apart by the faded color.
    fn walk(shape: &egui::Shape, r: egui::Rect, found: &mut Vec<(f32, &'static str)>) {
        match shape {
            egui::Shape::Text(t) => {
                let faded = t.galley.job.sections.first().is_some_and(|s| s.format.color == egui::Color32::from_white_alpha(22));
                let name = graph_float::PLATE_LANES.iter().map(|&(name, _)| name).find(|name| t.galley.text() == *name);
                let rect = egui::Rect::from_min_size(t.pos, t.galley.size());
                if let Some(name) = name.filter(|_| faded && r.contains(rect.center())) {
                    found.push((rect.top(), name));
                }
            }
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, r, found)),
            _ => {}
        }
    }
    let mut found: Vec<(f32, &'static str)> = vec![];
    out.shapes.iter().for_each(|s| walk(&s.shape, r, &mut found));
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found.into_iter().map(|f| f.1).collect()
}

/// One view with P1 chosen (its graph floats) at frame 5, the graph `size` big at its first
/// place. Returns the app and the view's tab.
fn plate_graph_at_frame_5(ctx: &egui::Context, size: Option<[f32; 2]>) -> (TakViewerApp, egui::Rect) {
    let mut app = views_with_plates(ctx, 1);
    app.views[0].plate = Some(0);
    app.views[0].pb.set_frame(5, 0.0);
    app.settings.plate_boxes[0].size = size;
    frame_with(ctx, &mut app, vec![]);
    frame_with(ctx, &mut app, vec![]);
    let tab = view_tab(ctx, &app, 0);
    (app, tab)
}

#[test]
fn the_plate_graph_shows_fx_fy_fz_and_its_lane_list_adds_and_removes_lanes_at_once() {
    // Fx, Fy and Fz first. A list of six check boxes adds Mx, My and Mz.
    let ctx = egui::Context::default();
    // Low graph: the lower half of the list lies over the 3D, the upper half over the graph.
    let (mut app, tab) = plate_graph_at_frame_5(&ctx, Some([600.0, 100.0]));
    let area = app.views[0].scene_rect;
    let w = name_w(&ctx, "P1");
    let points = graph_float::test_points(P1_FORCES, &app.settings.plate_boxes[0], area, tab, w);
    let g = app.views[0].plate_rect.expect("P1's graph floats");
    let out = frame_with(&ctx, &mut app, vec![]);
    assert_eq!(lane_letters(&out, g), ["Fx", "Fy", "Fz"], "first choice: the forces, top to bottom");
    assert!(list_item(&out, "Mx").is_none(), "the list is closed");
    let unmoved = |app: &TakViewerApp| {
        assert_eq!((app.views[0].pb.frame, app.views[0].primary, app.views[0].plate), (5, Some(0), Some(0)), "the graph and the 3D under the list got nothing");
        assert_eq!(app.views[0].plate_rect, Some(g), "the graph stays where it is, as high as it is");
    };
    // "줄" opens the list right under it: six lanes, those shown checked.
    let out = click_at(&ctx, &mut app, points[1]);
    let head = text_rects(&out, "Graph Lanes");
    assert_eq!(head.len(), 1, "the list is open");
    assert!((head[0].left() - points[1].x).abs() < 30.0 && head[0].top() > points[1].y, "right under the button: {head:?}");
    let items: Vec<egui::Rect> = graph_float::PLATE_LANES.iter().map(|l| list_item(&out, l.0).expect("every lane is in the list")).collect();
    assert!(items.windows(2).all(|w| w[0].top() < w[1].top()), "Fx … Mz top to bottom");
    assert!(items[5].center().y > g.bottom() && items[0].center().y < g.bottom(), "test set-up: the list reaches over the 3D");
    unmoved(&app);
    // Clicks on the list itself, not on a check box (its header over the graph, the divider
    // over the 3D), stay on the list: nothing under it moves, the list stays open.
    let divider = egui::pos2(items[2].center().x, (items[2].bottom() + items[3].top()) / 2.0);
    assert!(g.contains(head[0].center()) && !g.contains(divider), "test set-up");
    click_at(&ctx, &mut app, head[0].center());
    let out = click_at(&ctx, &mut app, divider);
    unmoved(&app);
    assert!(list_item(&out, "Mx").is_some(), "the list stays open");
    assert_eq!(app.settings.plate_channels[0], LaneSet::default());
    // Mx (over the 3D) checked: a lane more, at once; the list stays open.
    let out = click_at(&ctx, &mut app, items[3].center());
    assert_eq!(app.settings.plate_channels[0], LaneSet(0b001_111));
    assert_eq!(lane_letters(&out, g), ["Fx", "Fy", "Fz", "Mx"]);
    assert!(list_item(&out, "Mx").is_some(), "still open");
    assert!(!text_rects(&out, "Lanes").is_empty(), "the buttons stay while the list is open, the mouse on the list");
    unmoved(&app);
    // Fy (over the graph) unchecked: away.
    let out = click_at(&ctx, &mut app, items[1].center());
    assert_eq!(lane_letters(&out, g), ["Fx", "Fz", "Mx"]);
    unmoved(&app);
    // Down to Fz alone; Fz then cannot be unchecked.
    click_at(&ctx, &mut app, items[0].center());
    click_at(&ctx, &mut app, items[3].center());
    assert_eq!(app.settings.plate_channels[0], LaneSet::only(2));
    let out = click_at(&ctx, &mut app, items[2].center());
    assert_eq!(app.settings.plate_channels[0], LaneSet::only(2), "the last lane stays");
    assert_eq!(lane_letters(&out, g), ["Fz"]);
    unmoved(&app);
    assert_eq!(app.views[0].plate_lanes.builds, 4, "Fx Fy Fz once, Mx once: nothing built again");
    // Esc closes the list only (the marker selection stays).
    let esc = egui::Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
    frame_with(&ctx, &mut app, vec![esc]);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(list_item(&out, "Mx").is_none(), "Esc closed the list");
    unmoved(&app);
    // Open again; a click elsewhere (here: the graph, which goes to that frame) closes it.
    let out = click_at(&ctx, &mut app, points[1]);
    assert!(list_item(&out, "Mx").is_some());
    idle(&ctx, &mut app);
    let out = click_at(&ctx, &mut app, egui::pos2(g.right() - 12.0, g.center().y));
    assert!(list_item(&out, "Mx").is_none(), "a click elsewhere closed the list");
    assert_eq!(app.views[0].pb.frame, 9, "that click went to the graph");
}

#[test]
fn the_plate_graph_keeps_its_height_when_lanes_change_and_grows_only_to_the_smallest() {
    let ctx = egui::Context::default();
    let (mut app, tab) = plate_graph_at_frame_5(&ctx, Some([600.0, 100.0]));
    let area = app.views[0].scene_rect;
    let points = graph_float::test_points(P1_FORCES, &app.settings.plate_boxes[0], area, tab, name_w(&ctx, "P1"));
    let g = app.views[0].plate_rect.unwrap();
    assert_eq!(g.height(), 100.0);
    let out = click_at(&ctx, &mut app, points[1]);
    let item = |name| list_item(&out, name).expect("in the list").center();
    let (mx, my, mz) = (item("Mx"), item("My"), item("Mz"));
    // Four and five lanes fit in 100: the height stays, the lanes share it.
    click_at(&ctx, &mut app, mx);
    click_at(&ctx, &mut app, my);
    assert_eq!((app.views[0].plate_rect, app.settings.plate_boxes[0].size), (Some(g), Some([600.0, 100.0])));
    // Six lanes need more: it grows to their smallest height, the top stays.
    click_at(&ctx, &mut app, mz);
    let six = app.views[0].plate_rect.unwrap();
    assert!(six.height() > 100.0 && six.min == g.min, "{six:?}");
    assert_eq!(app.settings.plate_boxes[0].size, Some([600.0, six.height()]));
    // Back to five: it keeps that height.
    click_at(&ctx, &mut app, mz);
    assert_eq!(app.views[0].plate_rect, Some(six));
    // Never resized (first size): the same first height for one lane and for three.
    app.settings.plate_boxes[0] = GraphBox::default();
    app.settings.plate_channels[0] = LaneSet::default();
    frame_with(&ctx, &mut app, vec![]);
    let three = app.views[0].plate_rect.unwrap();
    app.settings.plate_channels[0] = LaneSet::only(2);
    frame_with(&ctx, &mut app, vec![]);
    assert_eq!(app.views[0].plate_rect, Some(three));
    assert_eq!(three.height(), app.views[0].graph_rect.unwrap().height(), "as high as the marker graph's first height");
}

#[test]
fn the_chosen_lanes_belong_to_their_view_and_are_saved_with_the_settings() {
    let ctx = egui::Context::default();
    let mut app = views_with_plates(&ctx, 2);
    for v in &mut app.views[..2] {
        v.plate = Some(0);
    }
    frame_with(&ctx, &mut app, vec![]);
    frame_with(&ctx, &mut app, vec![]);
    let area = app.views[0].scene_rect;
    let points = graph_float::test_points(P1_FORCES, &app.settings.plate_boxes[0], area, view_tab(&ctx, &app, 0), name_w(&ctx, "P1"));
    let out = click_at(&ctx, &mut app, points[1]);
    let mx = list_item(&out, "Mx").expect("view 0's list").center();
    let out = click_at(&ctx, &mut app, mx);
    assert_eq!(app.settings.plate_channels[..2], [LaneSet(0b001_111), LaneSet::default()], "view 0 only");
    assert_eq!(lane_letters(&out, app.views[0].plate_rect.unwrap()), ["Fx", "Fy", "Fz", "Mx"]);
    assert_eq!(lane_letters(&out, app.views[1].plate_rect.unwrap()), ["Fx", "Fy", "Fz"]);
    app.sync_settings();
    let back: Settings = ron::from_str(&ron::to_string(&app.settings).unwrap()).unwrap();
    assert_eq!(back.plate_channels, app.settings.plate_channels);
    let esc = egui::Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
    frame_with(&ctx, &mut app, vec![esc]);
    // Another file in view 0 (still a plate chosen): the same lanes.
    let (_tx, rx) = std::sync::mpsc::channel();
    app.views[0].show(views::sample_with_plates("c.tak", &["M"]), rx, 30, 1.0, 0.0);
    app.views[0].plate = Some(0);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(list_item(&out, "Mx").is_none(), "the list was closed");
    assert_eq!(lane_letters(&out, app.views[0].plate_rect.unwrap()), ["Fx", "Fy", "Fz", "Mx"]);
    // A plate whose device has three channels shows what it has, and its list offers only those.
    app.views[0].plate = Some(1);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert_eq!(lane_letters(&out, app.views[0].plate_rect.unwrap()), ["Fx", "Fy", "Fz"]);
    let p2 = graph_float::test_points(P1_FORCES, &app.settings.plate_boxes[0], area, view_tab(&ctx, &app, 0), name_w(&ctx, "P2"));
    let out = click_at(&ctx, &mut app, p2[1]);
    assert!(list_item(&out, "Fz").is_some() && list_item(&out, "Mx").is_none(), "its list offers Fx Fy Fz only");
    assert_eq!(app.settings.plate_channels[0], LaneSet(0b001_111), "what view 0 wants stays for a plate with moments");
}

#[test]
fn settings_from_before_the_plate_lanes_still_load() {
    // v0.11.0 text: no plate_channels.
    let s = Settings { workspace_roots: vec![r"C:\data".into()], ..Settings::default() };
    let text = ron::to_string(&s).unwrap();
    let at = text.find(",plate_channels:").expect("plate_channels is saved");
    let old = format!("{})", &text[..at]);
    assert!(!old.contains("plate_channels") && old.contains("plate_boxes"), "{old}");
    let mut back: Settings = ron::from_str(&old).expect("v0.11.0 settings still load");
    back.migrate();
    assert_eq!(back.workspace_roots, s.workspace_roots, "saved folders kept");
    assert_eq!(back.plate_channels, vec![LaneSet::default(); MAX_VIEWS], "Fx · Fy · Fz in every view");
    // A short list from a hand-edited file: every view slot gets one.
    let mut short: Settings = ron::from_str(&format!("{},plate_channels:[40])", &text[..at])).unwrap();
    short.migrate();
    assert_eq!(short.plate_channels, [LaneSet(40), LaneSet::default(), LaneSet::default(), LaneSet::default()]);
}

#[test]
fn the_graph_list_3d_button_chooses_the_plate_for_the_active_view() {
    let ctx = egui::Context::default();
    let mut app = views_with_plates(&ctx, 2);
    app.activate(1);
    app.views[1].graph.list_open = true;
    app.set_graph_float(false);
    for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
    let place = place_of(&app, Pane::Graph);
    let buttons = |app: &mut TakViewerApp| {
        let mut b: Vec<egui::Rect> = text_rects(&frame_with(&ctx, app, vec![]), "3D").into_iter().filter(|r| place.contains(r.center())).collect();
        b.sort_by(|x, y| x.top().total_cmp(&y.top()));
        b
    };
    let b = buttons(&mut app);
    assert_eq!(b.len(), 2, "one per plate: {b:?}");
    click_at(&ctx, &mut app, b[1].center());
    assert_eq!((app.views[1].plate, app.views[0].plate), (Some(1), None), "P2 for the active view only");
    assert!(app.views[1].plate_rect.is_some() && app.views[0].plate_rect.is_none());
    assert_eq!(app.active, 1);
    // Pressed again: un-chosen.
    let again = buttons(&mut app)[1].center();
    click_at(&ctx, &mut app, again);
    assert_eq!(app.views[1].plate, None);
}
