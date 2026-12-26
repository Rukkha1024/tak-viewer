// The GRAPH pane's cells, worked with real input events on the real pane.
use crate::model::graph_cells::{self as cell_model, Axes, Cell};

/// LHEE, RHEE, LTOE, RANK in a set, one Unlabeled, two force plates, one device of 16 channels.
fn cells_app(ctx: &egui::Context, detached: bool) -> TakViewerApp {
    let mut app = TakViewerApp::build(ctx, None, vec![], None, None);
    let (_tx, rx) = std::sync::mpsc::channel();
    let mut data = cell_model::tests::gait();
    data.take.path = "walk.takm".into();
    app.views[0].show(data, rx, 10, 1.0, 0.0);
    app.views[0].select(0, false);
    app.views[0].pb.set_frame(5, 0.0);
    app.set_graph_float(false);
    if detached {
        dock::hide(&mut app.dock, Pane::Graph);
        let window = app.dock.add_window(vec![Pane::Graph]);
        app.dock.get_window_state_mut(window).unwrap()
            .set_position(egui::pos2(300.0, 100.0)).set_size(egui::vec2(800.0, 600.0));
    } else {
        // A tall pane, as beside the 3D.
        dock::hide(&mut app.dock, Pane::Graph);
        app.dock.main_surface_mut().split_right(egui_dock::NodeIndex::root(), 0.55, vec![Pane::Graph]);
    }
    for _ in 0..4 { frame_with(ctx, &mut app, vec![]); }
    app.quiet();
    app.history.undo.clear();
    app.history.redo.clear();
    app
}

fn cells_pane(app: &TakViewerApp) -> egui::Rect {
    let (surface, node, _) = app.dock.find_tab(&Pane::Graph).unwrap();
    app.dock[surface][node].rect().unwrap()
}

fn cells_layout(app: &TakViewerApp) -> cell_model::Layout {
    app.views[0].graph.layout.clone().expect("a decided arrangement")
}

fn cells_filled(app: &TakViewerApp) -> Vec<Cell> {
    cells_layout(app).cells.into_iter().flatten().collect()
}

fn cells_edit(app: &mut TakViewerApp, edit: crate::ui::graph::cells::Edit) {
    let data = app.views[0].data.clone().unwrap();
    app.views[0].graph.apply(&data, edit);
}

/// Places of a text in the GRAPH pane, top to bottom.
fn cells_texts(app: &TakViewerApp, out: &egui::FullOutput, text: &str) -> Vec<egui::Rect> {
    let pane = cells_pane(app);
    let mut found: Vec<_> = text_rects(out, text).into_iter().filter(|r| pane.contains(r.center())).collect();
    found.sort_by(|a, b| a.top().total_cmp(&b.top()).then(a.left().total_cmp(&b.left())));
    found
}

/// Click the first of these texts in the GRAPH pane.
fn cells_press(ctx: &egui::Context, app: &mut TakViewerApp, out: &egui::FullOutput, text: &str) -> egui::FullOutput {
    let at = cells_texts(app, out, text).first().unwrap_or_else(|| panic!("{text} in GRAPH")).center();
    click_at(ctx, app, at)
}

/// A button of the list row called `name`; the name itself with `None`.
fn cells_control(app: &TakViewerApp, out: &egui::FullOutput, name: &str, letter: Option<&str>) -> egui::Pos2 {
    let row = cells_texts(app, out, name).into_iter().min_by(|a, b| a.left().total_cmp(&b.left())).unwrap_or_else(|| panic!("list row {name}"));
    let Some(letter) = letter else { return row.center() };
    cells_texts(app, out, letter).into_iter().find(|r| (r.center().y - row.center().y).abs() < 4.0)
        .unwrap_or_else(|| panic!("{letter} in row {name}")).center()
}

fn cells_click(ctx: &egui::Context, app: &mut TakViewerApp, name: &str, letter: Option<&str>) -> egui::FullOutput {
    let out = frame_with(ctx, app, vec![]);
    let at = cells_control(app, &out, name, letter);
    click_at(ctx, app, at)
}

fn cells_open_list(ctx: &egui::Context, app: &mut TakViewerApp) {
    let out = frame_with(ctx, app, vec![]);
    let arrow = cells_texts(app, &out, "▶")[0].center();
    click_at(ctx, app, arrow);
    assert!(app.views[0].graph.list_open);
}

/// Plot of a cell, as its input saw it last.
fn cells_plot(ctx: &egui::Context, app: &TakViewerApp, at: usize) -> egui::Rect {
    let extent = graph::tracks::graph_id(app.views[0].file_id);
    let id = if at == 0 { extent } else { extent.with(("cell", at)) };
    ctx.read_response(id.with("plot")).unwrap_or_else(|| panic!("plot of cell {at}")).rect
}

fn cells_from(app: &TakViewerApp, make: impl Fn(&tak_core::view_data::ViewData) -> Vec<Cell>) -> Vec<Cell> {
    make(app.views[0].data.as_ref().unwrap())
}

#[test]
fn graph_opens_with_one_cell_that_follows_the_selection_and_is_no_action() {
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    assert_eq!(cells_layout(&app), cell_model::Layout::channels());
    let out = frame_with(&ctx, &mut app, vec![]);
    assert_eq!(cells_texts(&app, &out, "1×1").len(), 1);
    assert_eq!(steps(&app, 0), (0, 0));
    assert_eq!(cells_texts(&app, &out, "Selected · LHEE").len(), 1);
    app.views[0].select(1, true);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert_eq!(cells_texts(&app, &out, "Selected · LHEE · RHEE").len(), 1);
}

#[test]
fn click_on_a_lit_control_equals_close_and_is_one_undo() {
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    cells_open_list(&ctx, &mut app);
    for (name, letter) in [("LHEE", None), ("LHEE", Some("Y")), ("P1", None), ("P1", Some("Fz")), ("AnalogChannel3", None), ("Combined", None), ("Tracks", None),
        ("Center of Mass", None), ("Center of Mass", Some("Z")), ("Hip", Some("L")), ("Ankle", Some("R"))] {
        let n = app.history.undo.len();
        let before = cells_layout(&app);
        cells_click(&ctx, &mut app, name, letter);
        let added = cells_layout(&app);
        assert_eq!(added.cells.iter().flatten().count(), 2, "{name} {letter:?} adds one cell");
        assert_eq!(app.history.undo.len(), n + 1);
        // The same click again: the cell goes, as with ×.
        cells_click(&ctx, &mut app, name, letter);
        let clicked = cells_layout(&app);
        assert_eq!(clicked, before, "{name} {letter:?}");
        assert_eq!(app.history.undo.len(), n + 2);
        undo_key(&ctx, &mut app);
        assert_eq!(cells_layout(&app), added);
        let out = frame_with(&ctx, &mut app, vec![]);
        let cross = *cells_texts(&app, &out, "×").iter().max_by(|a, b| a.top().total_cmp(&b.top())).unwrap();
        click_at(&ctx, &mut app, cross.center());
        assert_eq!(cells_layout(&app), clicked, "× on {name} {letter:?}");
        assert_eq!(app.history.undo.len(), n + 2);
        for _ in 0..2 { undo_key(&ctx, &mut app); }
        assert_eq!(cells_layout(&app), before);
        app.quiet();
        app.history.undo.clear();
    }
    // The name of a joint stands for both sides, and is one step too.
    let before = cells_layout(&app);
    for (left, steps) in [(3, 1), (1, 2)] {
        cells_click(&ctx, &mut app, "Knee", None);
        assert_eq!((cells_filled(&app).len(), app.history.undo.len()), (left, steps));
    }
    for _ in 0..2 { undo_key(&ctx, &mut app); }
    assert_eq!(cells_layout(&app), before);
    assert!(app.history.kinds().is_empty());
}

#[test]
fn letters_of_the_selected_row_switch_its_lines() {
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    cells_open_list(&ctx, &mut app);
    app.views[0].graph.zoom_mut(0).unwrap().drag(1, -40.0);
    let zoom_y = app.views[0].graph.zoom_scales()[0][1];
    cells_click(&ctx, &mut app, "Selected", Some("X"));
    let yz = Cell::Selected { axes: Axes::default().toggled(0).unwrap() };
    assert_eq!(cells_filled(&app), std::slice::from_ref(&yz));
    assert_eq!(app.views[0].graph.zoom_scales()[0][..2], [zoom_y, 1.0], "the zoom stays with the Y line");
    wait_marker_graph(&ctx, &mut app, 0);
    assert_eq!(marker_curves(&app, 0).drew().colors, [vec![theme::AXIS_Y], vec![theme::AXIS_Z]]);
    cells_click(&ctx, &mut app, "Selected", Some("Z"));
    let out = cells_click(&ctx, &mut app, "Selected", Some("Y"));
    assert!(cells_filled(&app).is_empty(), "no line left: no cell");
    assert_eq!(cells_texts(&app, &out, "Click a name in the list (▶) or drag it here.").len(), 1);
    cells_click(&ctx, &mut app, "Selected", Some("Y"));
    assert_eq!(cells_filled(&app), [Cell::Selected { axes: Axes::only(1) }]);
    let kinds: Vec<_> = app.history.kinds().into_iter().filter(|k| k == "GraphCells").collect();
    assert_eq!(kinds.len(), 5, "list, three letters off, one on");
    undo_key(&ctx, &mut app);
    assert!(cells_filled(&app).is_empty());
}

#[test]
fn one_drag_in_an_emg_cell_sets_the_range_seen_in_every_cell_and_is_one_undo() {
    for detached in [false, true] {
        let ctx = egui::Context::default();
        let mut app = cells_app(&ctx, detached);
        let cells = cells_from(&app, |d| vec![Cell::Selected { axes: Axes::default() }, cell_model::channel(d, 0, 2).unwrap(),
            cell_model::channel(d, 2, 0).unwrap(), cell_model::channel(d, 2, 1).unwrap()]);
        app.views[0].graph.layout = Some(cell_model::Layout::stacked(cells));
        app.quiet();
        for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
        let emg = cells_plot(&ctx, &app, 2);
        let x = |frame: f32| emg.left() + emg.width() * (frame + 0.5) / 10.0;
        let (from, to) = (egui::pos2(x(2.0), emg.center().y), egui::pos2(x(7.0), emg.center().y));
        let frame = app.views[0].pb.frame;
        drag(&ctx, &mut app, from, to);
        assert_eq!((app.views[0].range, app.views[0].pb.frame), (Some((2, 7)), frame), "detached {detached}: selects, does not seek");
        assert_eq!(app.history.kinds(), ["Range"]);
        let out = frame_with(&ctx, &mut app, vec![]);
        let pane = cells_pane(&app);
        let fills = graph_selection_fill_rects(&out, theme::RANGE.gamma_multiply(0.12)).into_iter().filter(|r| pane.contains(r.center())).count();
        assert_eq!(fills, 4, "the one yellow range in every cell");
        undo_key(&ctx, &mut app);
        assert_eq!(app.views[0].range, None);
        // A click there still seeks.
        click_at(&ctx, &mut app, egui::pos2(x(8.0), emg.center().y));
        assert_eq!((app.views[0].pb.frame, app.views[0].range), (8, None));
        // The force plate cell too.
        let plate = cells_plot(&ctx, &app, 1);
        let y = plate.center().y;
        drag(&ctx, &mut app, egui::pos2(x(6.0), y), egui::pos2(x(3.0), y));
        assert_eq!(app.views[0].range, Some((3, 6)));
    }
}

#[test]
fn one_strip_seeks_scrubs_and_moves_flags_across_columns() {
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    let cells = cells_from(&app, |d| (0..16).map(|ci| cell_model::channel(d, 2, ci).unwrap()).collect());
    app.views[0].graph.layout = Some(cell_model::Layout::stacked(cells));
    for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
    let (first, last) = (cells_plot(&ctx, &app, 0), cells_plot(&ctx, &app, 15));
    let at = |f: f32| egui::pos2(first.left() + (last.right() - first.left()) * (f + 0.5) / 10.0,
        last.bottom() + graph::NAV_H / 2.0);
    click_at(&ctx, &mut app, at(8.0));
    assert_eq!(app.views[0].pb.frame, 8);
    drag(&ctx, &mut app, at(1.0), at(6.0));
    assert_eq!((app.views[0].pb.frame, app.views[0].range), (6, None));
    app.views[0].set_range(2, 8);
    frame_with(&ctx, &mut app, vec![]);
    drag(&ctx, &mut app, at(2.0), at(5.0));
    assert_eq!((app.views[0].pb.frame, app.views[0].range), (6, Some((5, 8))));
    undo_key(&ctx, &mut app);
    assert_eq!(app.views[0].range, Some((2, 8)));
}

#[test]
fn one_strip_navigates_across_the_column_gap() {
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    let mut layout = cell_model::Layout::default();
    layout.cells[0] = Some(Cell::Combined);
    layout.cells[1] = Some(Cell::Selected { axes: Axes::default() });
    app.views[0].graph.layout = Some(layout);
    for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
    let first = cells_plot(&ctx, &app, 0);
    let at = egui::pos2(first.right() + 2.0, cells_pane(&app).bottom() - 8.0);
    let id = app.views[0].file_id;
    let data = app.views[0].data.clone().unwrap();
    let close = || graph::tracks::set_zoom(&ctx, id, (3, 6), &data);
    let extent = || graph::tracks::zoom_extent(&ctx, id).unwrap();
    close();
    frame_with(&ctx, &mut app, vec![egui::Event::PointerMoved(at)]);
    frame_with(&ctx, &mut app, vec![egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -100.0), modifiers: Modifiers::NONE }]);
    assert_eq!(extent(), (-0.5, 9.5));
    close();
    drag_with(&ctx, &mut app, at, at + egui::vec2(40.0, 0.0), egui::PointerButton::Middle);
    assert!(extent().0 < 2.5 && extent().1 < 6.5);
    double_click(&ctx, &mut app, at);
    assert_eq!(extent(), (-0.5, 9.5));
    close();
    drag_with(&ctx, &mut app, at, at - egui::vec2(40.0, 0.0), egui::PointerButton::Secondary);
    assert_eq!(extent(), (-0.5, 9.5));
}

#[test]
fn wheel_in_one_cell_moves_all_cells_in_the_same_pass() {
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    let cells = cells_from(&app, |d| vec![Cell::Selected { axes: Axes::only(1) }, cell_model::channel(d, 0, 2).unwrap(), cell_model::channel(d, 2, 0).unwrap()]);
    app.views[0].graph.layout = Some(cell_model::Layout::stacked(cells));
    for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
    let cursors = |out: &egui::FullOutput, app: &TakViewerApp| {
        let pane = cells_pane(app);
        out.shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::LineSegment { points: [a, b], stroke } if stroke.color == egui::epaint::ColorMode::Solid(theme::GRAPH_CURSOR).into()
                && a.x == b.x && pane.contains(*a) => Some(a.x),
            _ => None,
        }).collect::<Vec<_>>()
    };
    // Ten frames in all is the closest zoom, so start closer and zoom out.
    let id = app.views[0].file_id;
    graph::tracks::set_zoom(&ctx, id, (4, 7), app.views[0].data.as_ref().unwrap());
    let last = cells_plot(&ctx, &app, 2);
    let at = egui::pos2(last.left() + 5.0, last.center().y);
    let out = frame_with(&ctx, &mut app, vec![egui::Event::PointerMoved(at)]);
    let before = cursors(&out, &app);
    assert_eq!(before.len(), 3, "one white line per cell");
    let out = frame_with(&ctx, &mut app, vec![egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, -100.0), modifiers: Modifiers::NONE }]);
    let after = cursors(&out, &app);
    assert_eq!(after.len(), 3);
    assert_ne!(after[0], before[0], "zoomed");
    assert!(after.iter().all(|x| *x == after[0]), "the wheel in the last cell moves the first in the same pass: {after:?}");
}

#[test]
fn f_and_auto_extents_cover_all_cells() {
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    let cells = cells_from(&app, |d| vec![Cell::Selected { axes: Axes::default() }, cell_model::channel(d, 2, 0).unwrap()]);
    app.views[0].graph.layout = Some(cell_model::Layout::stacked(cells));
    app.views[0].set_range(3, 5);
    for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
    let zoom_all = |app: &mut TakViewerApp| for at in 0..2 { app.views[0].graph.zoom_mut(at).unwrap().drag(0, -30.0); };
    zoom_all(&mut app);
    let out = frame_with(&ctx, &mut app, vec![]);
    cells_press(&ctx, &mut app, &out, "Auto Extents");
    assert!(!app.views[0].graph.zoomed());
    zoom_all(&mut app);
    // F after a click on an EMG cell.
    let emg = cells_plot(&ctx, &app, 1).center();
    click_at(&ctx, &mut app, emg);
    assert_eq!(key_focus::target(&ctx), key_focus::Target::GraphCell(0, 1));
    graph_convenience_tap(&ctx, &mut app, Key::F, Modifiers::NONE);
    let id = app.views[0].file_id;
    assert_eq!(graph::tracks::zoom_extent(&ctx, id), Some((2.5, 5.5)));
    assert!(!app.views[0].graph.zoomed());
    graph_convenience_tap(&ctx, &mut app, Key::F, Modifiers::SHIFT);
    assert_eq!(graph::tracks::zoom_extent(&ctx, id), Some((-0.5, 9.5)));
    // And after a toolbar button.
    let out = frame_with(&ctx, &mut app, vec![]);
    cells_press(&ctx, &mut app, &out, "Zoom Fit");
    graph_convenience_tap(&ctx, &mut app, Key::F, Modifiers::SHIFT);
    assert_eq!(graph::tracks::zoom_extent(&ctx, id), Some((-0.5, 9.5)));
}

#[test]
fn delete_after_clicking_an_emg_cell_or_the_list_removes_no_samples() {
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    cells_open_list(&ctx, &mut app);
    let cells = cells_from(&app, |d| vec![Cell::Selected { axes: Axes::default() }, cell_model::items(d, 0)[0].clone(), cell_model::channel(d, 2, 0).unwrap()]);
    app.views[0].graph.layout = Some(cell_model::Layout::stacked(cells));
    for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
    app.views[0].set_range(2, 4);
    let out = frame_with(&ctx, &mut app, vec![]);
    let marker = cells_plot(&ctx, &app, 0).center();
    let list = cells_texts(&app, &out, "Markers")[0].center();
    let tool = cells_texts(&app, &out, "Zoom Fit")[0].center();
    let strip = {
        let strip = graph_selection_fill_rects(&out, theme::NAV_BG).into_iter()
            .find(|r| (r.height() - graph::NAV_H).abs() < 0.01 && cells_pane(&app).contains(r.center())).unwrap();
        strip.left_center() + egui::vec2(4.0, 0.0)
    };
    let chip = cells_texts(&app, &out, "Selected · LHEE")[0].center();
    for (what, at) in [("plate", cells_plot(&ctx, &app, 1).center()), ("EMG", cells_plot(&ctx, &app, 2).center()),
        ("list", list), ("toolbar", tool), ("strip", strip), ("chip", chip)] {
        let mut events = delete_focus_click(at);
        events.push(delete_focus_event());
        frame_with(&ctx, &mut app, events);
        frame_with(&ctx, &mut app, vec![delete_focus_event()]);
        assert!(!app.marker_job_running(0), "Delete after a click on {what}");
        assert_eq!(app.views[0].selected, BTreeSet::from([0]));
        frame_with(&ctx, &mut app, vec![key_event(Key::Delete, false, Modifiers::NONE)]);
    }
    // The marker curves keep it.
    let mut events = delete_focus_click(marker);
    events.push(delete_focus_event());
    frame_with(&ctx, &mut app, events);
    assert!(app.marker_job_running(0), "Delete after a click on the marker's curves");
}

#[test]
fn esc_closes_menu_then_filter_then_enlarged_and_keeps_the_range() {
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    let cells = cells_from(&app, |d| vec![Cell::Selected { axes: Axes::default() }, cell_model::channel(d, 2, 0).unwrap()]);
    app.views[0].graph.layout = Some(cell_model::Layout::stacked(cells));
    app.views[0].set_range(2, 6);
    for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
    let esc = |app: &mut TakViewerApp| {
        frame_with(&ctx, app, vec![key_event(Key::Escape, true, Modifiers::NONE)]);
        frame_with(&ctx, app, vec![key_event(Key::Escape, false, Modifiers::NONE)]);
        for _ in 0..2 { frame_with(&ctx, app, vec![]); }
    };
    // Enlarge the EMG cell with its icon, then the filter from its chip row, then the menu.
    let plot = cells_plot(&ctx, &app, 1);
    frame_with(&ctx, &mut app, vec![egui::Event::PointerMoved(plot.center())]);
    let out = frame_with(&ctx, &mut app, vec![]);
    let cross = *cells_texts(&app, &out, "×").iter().max_by(|a, b| a.top().total_cmp(&b.top())).unwrap();
    click_at(&ctx, &mut app, cross.center() + egui::vec2(20.0, 0.0));
    assert_eq!(app.views[0].graph.enlarged, Some(1));
    let plot = cells_plot(&ctx, &app, 1);
    frame_with(&ctx, &mut app, vec![egui::Event::PointerMoved(plot.center())]);
    let out = frame_with(&ctx, &mut app, vec![]);
    cells_press(&ctx, &mut app, &out, "Filter");
    let shown = |app: &mut TakViewerApp, text: &str| !text_rects(&frame_with(&ctx, app, vec![]), text).is_empty();
    assert!(shown(&mut app, "Show raw"), "the filter box");
    let out = frame_with(&ctx, &mut app, vec![]);
    cells_press(&ctx, &mut app, &out, "2×1");
    assert!(shown(&mut app, "+ Save layout") && shown(&mut app, "Show raw"));

    esc(&mut app);
    assert!(!shown(&mut app, "+ Save layout"), "first the menu");
    assert!(shown(&mut app, "Show raw"));
    assert_eq!((app.views[0].graph.enlarged, app.views[0].range), (Some(1), Some((2, 6))));
    // A list inside the box goes before the box.
    let out = frame_with(&ctx, &mut app, vec![]);
    click_at(&ctx, &mut app, text_rects(&out, "+ Add")[0].center());
    assert!(shown(&mut app, "Low-pass"));
    esc(&mut app);
    assert!(!shown(&mut app, "Low-pass") && shown(&mut app, "Show raw"), "the list of filters, not the box");
    esc(&mut app);
    assert!(!shown(&mut app, "Show raw"), "then the filter box");
    assert_eq!((app.views[0].graph.enlarged, app.views[0].range), (Some(1), Some((2, 6))));
    // The clicks were in the box and its list: the keys are still GRAPH's. Esc shrinks the cell,
    // the next one is for the range.
    esc(&mut app);
    assert_eq!((app.views[0].graph.enlarged, app.views[0].range), (None, Some((2, 6))));
    esc(&mut app);
    assert_eq!(app.views[0].range, None);
}

#[test]
fn esc_after_a_click_in_the_filter_box_shrinks_the_cell_and_keeps_the_range() {
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    let cells = cells_from(&app, |d| vec![Cell::Selected { axes: Axes::default() }, cell_model::channel(d, 2, 0).unwrap()]);
    app.views[0].graph.layout = Some(cell_model::Layout::stacked(cells));
    app.views[0].graph.enlarged = Some(1);
    app.views[0].set_range(2, 6);
    for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
    let plot = cells_plot(&ctx, &app, 1);
    frame_with(&ctx, &mut app, vec![egui::Event::PointerMoved(plot.center())]);
    let out = frame_with(&ctx, &mut app, vec![]);
    cells_press(&ctx, &mut app, &out, "Filter");
    let out = frame_with(&ctx, &mut app, vec![]);
    click_at(&ctx, &mut app, text_rects(&out, "Show raw")[0].center());
    let state = |app: &TakViewerApp| (app.views[0].graph.enlarged, app.views[0].range);
    for want in [(Some(1), Some((2, 6))), (None, Some((2, 6))), (None, None)] {
        frame_with(&ctx, &mut app, vec![key_event(Key::Escape, true, Modifiers::NONE)]);
        frame_with(&ctx, &mut app, vec![key_event(Key::Escape, false, Modifiers::NONE)]);
        assert_eq!(state(&app), want, "box, then cell, then range");
    }
}

/// GRAPH beside EXPLORER: its menu cannot close itself once the other tab is in front.
#[test]
fn a_menu_of_graph_closes_when_another_tab_covers_it() {
    for button in ["1×1", "Lanes", "Merge"] {
        let ctx = egui::Context::default();
        let mut app = cells_app(&ctx, false);
        dock::hide(&mut app.dock, Pane::Graph);
        let (surface, node, _) = app.dock.find_tab(&Pane::Explorer).unwrap();
        app.dock[surface][node].append_tab(Pane::Graph);
        let cells = cells_from(&app, |d| vec![if button == "Merge" { Cell::Tracks } else { cell_model::items(d, 0)[0].clone() }]);
        let mut layout = cell_model::Layout::stacked(cells);
        // Columns narrow enough for the one `Merge` button.
        if button == "Merge" { layout.reshape(1, 4); }
        app.views[0].graph.layout = Some(layout);
        for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
        if button == "Lanes" {
            let plot = cells_plot(&ctx, &app, 0);
            frame_with(&ctx, &mut app, vec![egui::Event::PointerMoved(plot.center())]);
        }
        let out = frame_with(&ctx, &mut app, vec![]);
        cells_press(&ctx, &mut app, &out, button);
        frame_with(&ctx, &mut app, vec![]);
        assert!(ctx.memory(|m| m.any_popup_open()), "{button}");
        let (surface, node, tab) = app.dock.find_tab(&Pane::Explorer).unwrap();
        app.dock.set_active_tab((surface, node, tab));
        for _ in 0..2 { frame_with(&ctx, &mut app, vec![]); }
        assert!(!ctx.memory(|m| m.any_popup_open()), "{button}");
        let before = app.views[0].pb.frame;
        frame_with(&ctx, &mut app, vec![key_event(Key::ArrowRight, true, Modifiers::NONE)]);
        assert_eq!(app.views[0].pb.frame, before + 1, "{button}");
    }
}

#[test]
fn benches_wait_for_the_samples_of_a_numbered_channel() {
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    let mut data = cell_model::tests::gait();
    data.emg_pending = true;
    app.views[0].data = Some(std::sync::Arc::new(data));
    app.views[0].graph.layout = Some(cell_model::Layout::stacked(vec![Cell::Selected { axes: Axes::default() }, Cell::ChannelIndex { device: "EMG".into(), index: 0 }]));
    app.graph_put_off = false;
    assert!(!app.bench_graph_ready());
}

#[test]
fn list_and_hidden_graph_never_request_emg_and_a_visible_emg_cell_does() {
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    let mut data = cell_model::tests::gait();
    data.emg_pending = true;
    let data = std::sync::Arc::new(data);
    app.views[0].data = Some(data.clone());
    let asked = |app: &mut TakViewerApp| {
        let mut asked = false;
        for _ in 0..4 {
            app.views[0].graph.request_emg = false;
            frame_with(&ctx, app, vec![]);
            asked |= app.views[0].graph.request_emg;
        }
        asked
    };
    cells_open_list(&ctx, &mut app);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(!cells_texts(&app, &out, "AnalogChannel3").is_empty(), "the list names the channels");
    assert!(!asked(&mut app), "the list reads names only");
    let emg = cell_model::channel(&data, 2, 0).unwrap();
    let selected = Cell::Selected { axes: Axes::default() };
    app.views[0].graph.layout = Some(cell_model::Layout::stacked(vec![selected, emg]));
    // GRAPH behind another tab.
    dock::hide(&mut app.dock, Pane::Graph);
    assert!(!asked(&mut app), "GRAPH is closed");
    app.dock.main_surface_mut().split_right(egui_dock::NodeIndex::root(), 0.55, vec![Pane::Graph, Pane::Comments]);
    let (surface, node, tab) = app.dock.find_tab(&Pane::Comments).unwrap();
    app.dock.set_active_tab((surface, node, tab));
    assert!(!asked(&mut app), "GRAPH is behind another tab");
    let (surface, node, tab) = app.dock.find_tab(&Pane::Graph).unwrap();
    app.dock.set_active_tab((surface, node, tab));
    app.views[0].graph.enlarged = Some(0);
    assert!(!asked(&mut app), "the EMG cell is behind the enlarged one");
    app.views[0].graph.enlarged = None;
    assert!(asked(&mut app), "a visible EMG cell");
    let out = frame_with(&ctx, &mut app, vec![]);
    assert_eq!(cells_texts(&app, &out, "Loading EMG…").len(), 1);
}

#[test]
fn enlarged_cell_stops_work_in_the_others() {
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    let cells = cells_from(&app, |d| vec![Cell::Selected { axes: Axes::default() }, cell_model::marker_cell(d, 1, Axes::default()).unwrap()]);
    app.views[0].graph.layout = Some(cell_model::Layout::stacked(cells));
    app.views[0].graph.enlarged = Some(1);
    for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
    let builds = |app: &TakViewerApp, at| app.views[0].graph.markers(at).unwrap().builds;
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    while app.views[0].graph.preparing() {
        frame_with(&ctx, &mut app, vec![]);
        watchdog.pause(|| "enlarged cell".into());
    }
    let before = builds(&app, 0);
    // Another selection: the hidden Selected cell prepares nothing for it.
    app.views[0].select(2, false);
    for _ in 0..20 { frame_with(&ctx, &mut app, vec![]); }
    assert_eq!(builds(&app, 0), before);
    assert_eq!(builds(&app, 1), 1);
    assert!(!app.views[0].graph.preparing(), "waiting for a hidden cell would never end");
    app.views[0].graph.enlarged = None;
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    while builds(&app, 0) == before {
        frame_with(&ctx, &mut app, vec![]);
        watchdog.pause(|| "Selected cell again".into());
    }
    assert_eq!(builds(&app, 1), 1, "the other keeps its curves");
}

#[test]
fn closing_a_cell_keeps_curves_and_zoom_of_the_ones_below() {
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    let cells = cells_from(&app, |d| (0..4).map(|m| cell_model::marker_cell(d, m, Axes::only(1)).unwrap()).collect());
    app.views[0].graph.layout = Some(cell_model::Layout::stacked(cells));
    let settle = |app: &mut TakViewerApp| {
        let watchdog = crate::platform::work_queue::TestWatchdog::new();
        frame_with(&ctx, app, vec![]);
        while app.views[0].graph.preparing() {
            frame_with(&ctx, app, vec![]);
            watchdog.pause(|| "cells".into());
        }
    };
    settle(&mut app);
    app.views[0].graph.zoom_mut(3).unwrap().drag(0, -30.0);
    let zoom = app.views[0].graph.zoom_scales()[3];
    cells_edit(&mut app, crate::ui::graph::cells::Edit::Close(1));
    settle(&mut app);
    assert_eq!(app.views[0].graph.zoom_scales()[2], zoom, "RANK moved up with its zoom");
    // A fifth cell opens the second column: places change, curves stay.
    for channel in 0..2 {
        let cell = cell_model::channel(app.views[0].data.as_ref().unwrap(), 2, channel).unwrap();
        cells_edit(&mut app, crate::ui::graph::cells::Edit::Click(cell));
    }
    settle(&mut app);
    let layout = cells_layout(&app);
    assert_eq!((layout.rows, layout.cols), (4, 2));
    assert_eq!(app.views[0].graph.zoom_scales()[4], zoom);
    for at in [0, 2, 4] { assert_eq!(app.views[0].graph.markers(at).unwrap().builds, 1, "cell {at} was not prepared again"); }
}

#[test]
fn every_arrangement_action_undoes_and_redoes_per_view() {
    use crate::ui::graph::cells::Edit;
    let ctx = egui::Context::default();
    let mut app = views_with_plates(&ctx, 2);
    app.set_graph_float(false);
    app.activate(1);
    for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
    app.activate(0);
    for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
    app.quiet();
    let other = app.views[1].graph.arrangement();
    let data = app.views[0].data.clone().unwrap();
    let plate = cell_model::items(&data, 0)[0].clone();
    let lane = cell_model::channel(&data, 1, 2).unwrap();
    let state = |a: &TakViewerApp| a.views[0].graph.arrangement();
    let mut one = |what: &str, edit: Edit| round_trip(&ctx, &mut app, what, |_, a| cells_edit(a, edit), state, "Undo · Graph cells");
    one("name", Edit::Click(plate.clone()));
    one("letter", Edit::Click(lane.clone()));
    one("lines", Edit::Click(Cell::Selected { axes: Axes::only(0) }));
    one("enlarge", Edit::Enlarge(Some(1)));
    one("shrink", Edit::Enlarge(None));
    one("list", Edit::List(true));
    one("shape", Edit::Reshape(2, 2));
    one("move", Edit::Move(0, 3));
    one("swap", Edit::Move(1, 3));
    one("replace", Edit::Drop(3, vec![lane.clone()]));
    one("place", Edit::Drop(0, vec![Cell::Tracks]));
    one("plate lines", Edit::Lanes(2, crate::ui::graph::float::LaneSet(0b101)));
    one("close", Edit::Close(3));
    one("ready layout", Edit::Load(cell_model::Layout::plates(&data)));
    one("fill", Edit::Fill(0));
    let _ = one;
    let presets = |a: &TakViewerApp| a.settings.graph_layouts();
    let mut named = cell_model::Layout::plates(&data);
    named.name = "Plates".into();
    round_trip(&ctx, &mut app, "save layout", |_, a| { a.settings.change_graph_layouts(crate::ui::graph::cells::Preset::Save(named)); }, presets, "Undo · Saved layouts");
    round_trip(&ctx, &mut app, "load layout", |_, a| { let next = a.settings.graph_layouts()[0].loaded(&data); cells_edit(a, Edit::Load(next)); }, state, "Undo · Graph cells");
    round_trip(&ctx, &mut app, "delete layout", |_, a| { a.settings.change_graph_layouts(crate::ui::graph::cells::Preset::Delete(0)); }, presets, "Undo · Saved layouts");
    assert_eq!(app.views[1].graph.arrangement(), other, "the other view has its own");
    assert_eq!(app.settings.graph_start.as_ref(), app.views[0].graph.layout.as_ref(), "the next file opens like this");
}

#[test]
fn save_layout_in_the_shape_menu_and_load_it_again() {
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    app.settings.device_layouts.push(cell_model::Layout { name: "Old".into(), ..Default::default() });
    app.quiet();
    let out = frame_with(&ctx, &mut app, vec![]);
    let shape = cells_texts(&app, &out, "1×1")[0].center();
    let out = click_at(&ctx, &mut app, shape);
    assert_eq!(text_rects(&out, "1 row × 1 column").len(), 1);
    assert_eq!(text_rects(&out, "Old").len(), 1, "layouts of the earlier Devices pane are here");
    // The square of the second row, third column.
    let label = text_rects(&out, "1 row × 1 column")[0];
    let square = egui::pos2(label.left() + 2.0 * 25.0 + 10.0, label.top() - 4.0 * 18.0 + 18.0 + 5.0);
    let out = frame_with(&ctx, &mut app, vec![egui::Event::PointerMoved(square)]);
    let _ = out;
    let out = frame_with(&ctx, &mut app, vec![]);
    assert_eq!(text_rects(&out, "2 rows × 3 columns").len(), 1);
    click_at(&ctx, &mut app, square);
    let layout = cells_layout(&app);
    assert_eq!((layout.rows, layout.cols, layout.chosen), (2, 3, true));
    let out = click_at(&ctx, &mut app, shape);
    let out = click_at(&ctx, &mut app, text_rects(&out, "+ Save layout")[0].center());
    let _ = out;
    frame_with(&ctx, &mut app, vec![egui::Event::Text("Heel".into())]);
    let out = frame_with(&ctx, &mut app, vec![]);
    click_at(&ctx, &mut app, text_rects(&out, "Save")[0].center());
    assert_eq!(app.settings.graph_layouts().iter().map(|l| l.name.clone()).collect::<Vec<_>>(), ["Old", "Heel"]);
    assert_eq!(app.settings.device_layouts.len(), 1, "older versions read their own list");
    cells_edit(&mut app, crate::ui::graph::cells::Edit::Load(cell_model::Layout::channels()));
    frame_with(&ctx, &mut app, vec![]);
    let out = click_at(&ctx, &mut app, shape);
    click_at(&ctx, &mut app, text_rects(&out, "Heel")[0].center());
    assert_eq!(cells_layout(&app).cols, 3);
    // ×, and undo brings it back.
    let out = click_at(&ctx, &mut app, shape);
    let heel = text_rects(&out, "Heel")[0];
    let cross = text_rects(&out, "×").into_iter().find(|r| (r.center().y - heel.center().y).abs() < 3.0).unwrap();
    click_at(&ctx, &mut app, cross.center());
    assert_eq!(app.settings.graph_layouts().len(), 1);
    frame_with(&ctx, &mut app, vec![key_event(Key::Escape, true, Modifiers::NONE)]);
    frame_with(&ctx, &mut app, vec![key_event(Key::Escape, false, Modifiers::NONE)]);
    for _ in 0..2 { frame_with(&ctx, &mut app, vec![]); }
    undo_key(&ctx, &mut app);
    assert_eq!(app.settings.graph_layouts().len(), 2);
}

#[test]
fn a_name_dragged_onto_a_cell_replaces_it_and_chips_swap() {
    let ctx = egui::Context::default();
    for detached in [false, true] {
        let mut app = cells_app(&ctx, detached);
        cells_open_list(&ctx, &mut app);
        let cells = cells_from(&app, |d| vec![Cell::Selected { axes: Axes::default() }, cell_model::items(d, 0)[0].clone()]);
        let mut layout = cell_model::Layout::stacked(cells.clone());
        layout.reshape(2, 2);
        app.views[0].graph.layout = Some(layout);
        app.quiet();
        app.history.undo.clear();
        for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
        let out = frame_with(&ctx, &mut app, vec![]);
        let from = cells_control(&app, &out, "AnalogChannel1", None);
        let to = cells_plot(&ctx, &app, 0).center();
        let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        let carry = |app: &mut TakViewerApp, from: egui::Pos2, to: egui::Pos2| {
            frame_with(&ctx, app, vec![egui::Event::PointerMoved(from)]);
            frame_with(&ctx, app, vec![button(from, true)]);
            frame_with(&ctx, app, vec![egui::Event::PointerMoved(from + egui::vec2(12.0, 0.0))]);
            frame_with(&ctx, app, vec![egui::Event::PointerMoved(to)]);
            let preview = frame_with(&ctx, app, vec![]);
            frame_with(&ctx, app, vec![button(to, false)]);
            frame_with(&ctx, app, vec![]);
            preview
        };
        let frame = app.views[0].pb.frame;
        let preview = carry(&mut app, from, to);
        assert_eq!(text_rects(&preview, "Replace: Selected").len(), 1);
        let emg = cell_model::channel(app.views[0].data.as_ref().unwrap(), 2, 1);
        assert_eq!(cells_layout(&app).cells, [emg.clone(), Some(cells[1].clone()), None, None]);
        assert_eq!((app.views[0].pb.frame, app.views[0].range), (frame, None), "a drop neither seeks nor selects");
        assert_eq!(app.history.kinds(), ["GraphCells"]);
        // Chip onto the other cell, then into an empty one.
        let chip = |app: &mut TakViewerApp, name: &str| {
            let out = frame_with(&ctx, app, vec![]);
            cells_texts(app, &out, name).into_iter().max_by(|a, b| a.left().total_cmp(&b.left())).unwrap().center()
        };
        let (from, to) = (chip(&mut app, "P1"), cells_plot(&ctx, &app, 0).center());
        let preview = carry(&mut app, from, to);
        assert_eq!(text_rects(&preview, "Swap").len(), 1);
        assert_eq!(cells_layout(&app).cells, [Some(cells[1].clone()), emg.clone(), None, None]);
        let (from, to) = (chip(&mut app, "AnalogChannel1"), cells_plot(&ctx, &app, 1).center() + egui::vec2(0.0, cells_plot(&ctx, &app, 1).height() + 30.0));
        carry(&mut app, from, to);
        assert_eq!(cells_layout(&app).cells, [Some(cells[1].clone()), None, None, emg]);
        for _ in 0..3 { undo_key(&ctx, &mut app); }
        assert_eq!(cells_layout(&app).cells, [Some(cells[0].clone()), Some(cells[1].clone()), None, None]);
    }
}

#[test]
fn merge_up_down_work_from_the_tracks_cell() {
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    set_graph(&mut app, graph::tracks::Layout::Tracks);
    app.views[0].data.as_ref().unwrap().prepare_marker_order();
    for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
    let out = frame_with(&ctx, &mut app, vec![]);
    assert_eq!((cells_texts(&app, &out, "Merge Up").len(), cells_texts(&app, &out, "Merge Down").len()), (1, 1));
    cells_press(&ctx, &mut app, &out, "Merge Up");
    assert!(!app.marker_job_running(0), "one row selected: nothing to merge");
    app.views[0].select(1, true);
    let out = frame_with(&ctx, &mut app, vec![]);
    let at = cells_texts(&app, &out, "Merge Up")[0].center();
    frame_with(&ctx, &mut app, delete_focus_click(at));
    assert!(app.marker_job_running(0) || app.history.kinds().iter().any(|k| k == "MarkerEdit"));
}

#[test]
fn plate_and_emg_cells_name_the_value_under_the_pointer_and_at_the_frame() {
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    let cells = cells_from(&app, |d| vec![cell_model::items(d, 0)[0].clone(), cell_model::channel(d, 2, 3).unwrap()]);
    app.views[0].graph.layout = Some(cell_model::Layout::stacked(cells));
    app.views[0].pb.set_frame(3, 0.0);
    let settle = |app: &mut TakViewerApp| {
        let watchdog = crate::platform::work_queue::TestWatchdog::new();
        frame_with(&ctx, app, vec![]);
        while app.views[0].graph.preparing() {
            frame_with(&ctx, app, vec![]);
            watchdog.pause(|| "device cells".into());
        }
        frame_with(&ctx, app, vec![]);
    };
    settle(&mut app);
    let data = app.views[0].data.clone().unwrap();
    let sample = |di: usize, ci: usize, frame: usize| f64::from(data.devices[di].channels[ci].per_frame[frame]);
    let plate = app.views[0].graph.device_drew(0).unwrap().clone();
    assert_eq!(plate.values, (0..3).map(|ci| vec![format!("{:.1}", sample(0, ci, 3))]).collect::<Vec<_>>());
    let p = plate.point(0, 6.0, sample(0, 0, 6)).unwrap();
    frame_with(&ctx, &mut app, vec![egui::Event::PointerMoved(p)]);
    settle(&mut app);
    let drew = app.views[0].graph.device_drew(0).unwrap();
    assert_eq!(drew.hover_text.as_ref().map(|t| t.0.as_str()), Some("P1"));
    assert_eq!(drew.hover_value, format!("  {:.1} · 6", sample(0, 0, 6)));
    // Fz has no sample at frame 4: a dash, no neighbor.
    app.views[0].pb.set_frame(4, 0.0);
    settle(&mut app);
    assert_eq!(app.views[0].graph.device_drew(0).unwrap().values[2], ["—"]);
}

#[test]
fn a_file_without_the_plates_opens_with_the_selected_markers_and_keeps_the_choice() {
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    let plate = cells_from(&app, |d| cell_model::items(d, 0))[0].clone();
    cells_edit(&mut app, crate::ui::graph::cells::Edit::Click(plate));
    frame_with(&ctx, &mut app, vec![]);
    let mine = app.settings.graph_start.clone().expect("remembered");
    assert_eq!(mine, cells_layout(&app));
    let (_tx, rx) = std::sync::mpsc::channel();
    app.views[0].show(views::sample_data("no_plates.tak", &["A", "B"]), rx, 20, 1.0, 0.0);
    for _ in 0..4 { frame_with(&ctx, &mut app, vec![]); }
    assert_eq!(cells_layout(&app), cell_model::Layout::channels());
    assert_eq!(app.settings.graph_start.as_ref(), Some(&mine), "opening a file is no choice");
    let (_tx, rx) = std::sync::mpsc::channel();
    app.views[0].show(cell_model::tests::gait(), rx, 30, 1.0, 0.0);
    for _ in 0..4 { frame_with(&ctx, &mut app, vec![]); }
    assert_eq!(cells_layout(&app), mine);
}

#[test]
fn toolbar_items_without_room_move_into_the_menu_and_work_there() {
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, true);
    let (surface, _, _) = app.dock.find_tab(&Pane::Graph).unwrap();
    app.dock.get_window_state_mut(surface).unwrap().set_size(egui::vec2(304.0, 500.0));
    app.views[0].set_range(3, 5);
    for _ in 0..4 { frame_with(&ctx, &mut app, vec![]); }
    let out = frame_with(&ctx, &mut app, vec![]);
    let pane = cells_pane(&app);
    assert!(pane.width() < 330.0, "{pane:?}");
    assert_eq!(cells_texts(&app, &out, "Float Graph").len(), 1);
    assert!(cells_texts(&app, &out, "Lock Selection").is_empty());
    let out = cells_press(&ctx, &mut app, &out, "···");
    click_at(&ctx, &mut app, text_rects(&out, "Lock Selection")[0].center());
    assert!(app.views[0].graph_view.lock.is_some());
}

#[test]
fn comment_bands_are_the_same_in_every_cell() {
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    let cells = cells_from(&app, |d| vec![cell_model::marker_cell(d, 1, Axes::only(1)).unwrap(), cell_model::channel(d, 2, 0).unwrap()]);
    app.views[0].graph.layout = Some(cell_model::Layout::stacked(cells));
    let comment = |id, marker: &str, start, end| tak_core::comments::Event {
        time: String::new(), kind: tak_core::comments::Kind::Add, id, markers: vec![marker.into()], start, end,
        comment_type: String::new(), text: String::new(), shown_a: "1".into(), shown_b: String::new(), file_a: String::new(),
        file_b: String::new(), shown_c: String::new(), file_c: String::new(), operation: None, expected: None,
    };
    app.views[0].comments.list = tak_core::comments::Comments::from_events(&[comment(1, "RHEE", 2, 4), comment(2, "LHEE", 5, 6)]);
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    frame_with(&ctx, &mut app, vec![]);
    while app.views[0].graph.preparing() {
        frame_with(&ctx, &mut app, vec![]);
        watchdog.pause(|| "cells".into());
    }
    frame_with(&ctx, &mut app, vec![]);
    let bands = [app.views[0].graph.markers(0).unwrap().drew().bands, app.views[0].graph.device_drew(1).unwrap().bands];
    assert_eq!(bands, [1, 1], "the Comment of the marker shown, also over EMG");
}

#[test]
fn dragging_the_emg_title_carries_every_channel() {
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    cells_open_list(&ctx, &mut app);
    let plate = cells_from(&app, |d| cell_model::items(d, 0))[0].clone();
    let mut layout = cell_model::Layout::stacked(vec![Cell::Selected { axes: Axes::default() }, plate.clone()]);
    layout.reshape(2, 2);
    app.views[0].graph.layout = Some(layout);
    app.quiet();
    app.history.undo.clear();
    for _ in 0..2 { frame_with(&ctx, &mut app, vec![]); }
    let out = frame_with(&ctx, &mut app, vec![]);
    let from = cells_control(&app, &out, "EMG", None);
    let to = cells_plot(&ctx, &app, 0).center();
    let n = app.history.undo.len();
    drag(&ctx, &mut app, from, to);
    for _ in 0..2 { frame_with(&ctx, &mut app, vec![]); }
    let emg = |ci| cell_model::channel(app.views[0].data.as_ref().unwrap(), 2, ci);
    assert_eq!(cells_layout(&app).cells, [emg(0), Some(plate), emg(1), emg(2)], "the target, then empty cells only");
    assert_eq!(app.history.undo.len(), n + 1);
}

// From the data review of the merged GRAPH.
#[test]
fn delete_in_a_fixed_cell_must_not_touch_another_marker() {
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    let cells = cells_from(&app, |d| vec![cell_model::marker_cell(d, 0, Axes::default()).unwrap()]);
    app.views[0].graph.layout = Some(cell_model::Layout::stacked(cells));
    app.views[0].select(1, false); // RHEE selected, only LHEE is drawn
    for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
    let at = cells_plot(&ctx, &app, 0).center();
    let mut events = delete_focus_click(at);
    events.push(delete_focus_event());
    frame_with(&ctx, &mut app, events);
    assert!(!app.marker_job_running(0), "Delete runs on RHEE, which no cell shows");
}

#[test]
fn undo_of_a_list_toggle_keeps_the_remembered_arrangement() {
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    let plate = cells_from(&app, |d| cell_model::items(d, 0))[0].clone();
    cells_edit(&mut app, crate::ui::graph::cells::Edit::Click(plate));
    frame_with(&ctx, &mut app, vec![]);
    let mine = app.settings.graph_start.clone().unwrap();
    let (_tx, rx) = std::sync::mpsc::channel();
    app.views[0].show(views::sample_data("no_plates.tak", &["A", "B"]), rx, 20, 1.0, 0.0);
    for _ in 0..4 { frame_with(&ctx, &mut app, vec![]); }
    assert_eq!(app.settings.graph_start.as_ref(), Some(&mine));
    cells_edit(&mut app, crate::ui::graph::cells::Edit::List(true));
    frame_with(&ctx, &mut app, vec![]);
    assert_eq!(app.settings.graph_start.as_ref(), Some(&mine), "list toggle");
    undo_key(&ctx, &mut app);
    assert_eq!(app.settings.graph_start.as_ref(), Some(&mine), "undo of the list toggle");
}

#[test]
fn a_fixed_cell_from_another_file_goes_by_name_not_uid() {
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    let lhee = cells_from(&app, |d| vec![cell_model::marker_cell(d, 0, Axes::default()).unwrap()])[0].clone();
    cells_edit(&mut app, crate::ui::graph::cells::Edit::Click(lhee));
    frame_with(&ctx, &mut app, vec![]);
    // The same track is named RHEE in the next file, and LHEE is another track.
    let mut take = cell_model::tests::gait().take;
    take.path = "copy.takm".into();
    let (a, b) = (take.trajectories[0].uid, take.trajectories[1].uid);
    take.trajectories[0].uid = b;
    take.trajectories[1].uid = a;
    let (_tx, rx) = std::sync::mpsc::channel();
    app.views[0].show(tak_core::view_data::ViewData::build(take), rx, 30, 1.0, 0.0);
    for _ in 0..4 { frame_with(&ctx, &mut app, vec![]); }
    let names: Vec<_> = cells_filled(&app).iter().map(|c| c.saved_name().to_owned()).collect();
    assert_eq!(names, ["Selected", "LHEE"]);
}

struct Dice(u64);
impl Dice {
    fn n(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17;
        (self.0 >> 16) as usize % n
    }
}

#[test]
fn random_arrangement_edits_mixed_with_range_and_selection_undo_exactly() {
    use crate::ui::graph::cells::Edit;
    for seed in 1..=300u64 {
        let mut r = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let ctx = egui::Context::default();
        let mut app = cells_app(&ctx, seed % 2 == 0);
        let data = app.views[0].data.clone().unwrap();
        let some = |r: &mut Dice| match r.n(7) {
            0 => Cell::Selected { axes: if r.n(2) == 0 { Axes::default() } else { Axes::only(r.n(3)) } },
            1 => { let axes = if r.n(2) == 0 { Axes::default() } else { Axes::only(r.n(3)) }; cell_model::marker_cell(&data, r.n(5), axes).unwrap() }
            2 => Cell::Combined,
            3 => Cell::Tracks,
            4 => cell_model::items(&data, r.n(2))[0].clone(),
            5 => cell_model::channel(&data, r.n(2), r.n(3)).unwrap(),
            _ => cell_model::channel(&data, 2, r.n(16)).unwrap(),
        };
        let state = |a: &TakViewerApp| (a.views[0].graph.arrangement(), a.views[0].range, a.views[0].selected.clone());
        let mut trail = vec![state(&app)];
        for step in 0..30 {
            match r.n(13) {
                0..=2 => { let c = some(&mut r); cells_edit(&mut app, Edit::Click(c)); }
                3 => cells_edit(&mut app, Edit::Close(r.n(16))),
                4 => cells_edit(&mut app, Edit::Reshape(r.n(4) + 1, r.n(4) + 1)),
                5 => { let items: Vec<_> = if r.n(3) == 0 { cell_model::items(&data, 2) } else { vec![some(&mut r)] }; cells_edit(&mut app, Edit::Drop(r.n(16), items)); }
                6 => cells_edit(&mut app, Edit::Move(r.n(16), r.n(16))),
                7 => { let filled = app.views[0].graph.layout.as_ref().unwrap().cells.iter().position(Option::is_some); cells_edit(&mut app, Edit::Enlarge(filled)); }
                8 => { let open = app.views[0].graph.list_open; cells_edit(&mut app, Edit::List(!open)); }
                9 => cells_edit(&mut app, Edit::Fill(2)),
                10 => { let l = cell_model::Layout::plates(&data); cells_edit(&mut app, Edit::Load(l)); }
                11 => { let a = r.n(9) as i64; app.views[0].set_range(a, a + 1); }
                _ => { let m = r.n(4); app.views[0].select(m, false); }
            }
            let n = app.history.undo.len();
            let now = state(&app);
            for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
            assert_eq!(state(&app), now, "seed {seed} step {step}: drawing changes nothing");
            let layout = app.views[0].graph.layout.as_ref().unwrap();
            assert_eq!(layout.cells.len(), layout.rows * layout.cols);
            assert!(layout.cells.iter().flatten().filter(|c| **c == Cell::Tracks).count() < 2, "seed {seed}");
            let changed = &now != trail.last().unwrap();
            assert_eq!(app.history.undo.len(), n + usize::from(changed), "seed {seed} step {step}: {:?}", app.history.kinds());
            if changed { trail.push(now); }
        }
        for want in trail.iter().rev().skip(1) {
            undo_key(&ctx, &mut app);
            frame_with(&ctx, &mut app, vec![]);
            assert_eq!(&state(&app), want, "seed {seed} undo");
        }
        assert!(app.history.undo.is_empty());
        for want in trail.iter().skip(1) {
            redo_key(&ctx, &mut app);
            frame_with(&ctx, &mut app, vec![]);
            assert_eq!(&state(&app), want, "seed {seed} redo");
        }
    }
}

#[test]
fn random_docks_survive_the_devices_merge() {
    use egui_dock::NodeIndex;
    for seed in 1..=4000u64 {
        let mut r = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let mut d = dock::default_layout();
        for p in Pane::PANELS { dock::hide(&mut d, p); }
        if r.n(3) == 0 { dock::add_view(&mut d, 1, dock::NOMINAL_AREA); }
        let mut panes = vec![Pane::Explorer, Pane::Labeling, Pane::Markersets, Pane::EditTools, Pane::Selected, Pane::Comments, Pane::Graph, Pane::Devices];
        panes.retain(|p| *p == Pane::Devices || r.n(3) != 0);
        let mut placed: Vec<Pane> = vec![];
        while !panes.is_empty() {
            let p = panes.remove(r.n(panes.len()));
            let share = 0.15 + r.n(70) as f32 / 100.0;
            let at = if placed.is_empty() || r.n(3) == 0 { None } else { d.find_main_surface_tab(&placed[r.n(placed.len())]) };
            match (r.n(6), at) {
                (0, _) => { d.add_window(vec![p]); }
                (1 | 2, Some((node, _))) => d.main_surface_mut()[node].append_tab(p),
                (3, Some((node, _))) => { d.main_surface_mut().split_below(node, share, vec![p]); }
                (_, Some((node, _))) => { d.main_surface_mut().split_right(node, share, vec![p]); }
                (3, None) => { d.main_surface_mut().split_below(NodeIndex::root(), share, vec![p]); }
                (4, None) => { d.main_surface_mut().split_right(NodeIndex::root(), share, vec![p]); }
                (_, None) => { d.main_surface_mut().split_left(NodeIndex::root(), share, vec![p]); }
            }
            placed.push(p);
        }
        let mut hidden = dock::Hidden::default();
        for side in [Side::Left, Side::Bottom, Side::Right] {
            if r.n(2) == 0 && dock::side_open(&d, dock::NOMINAL_AREA, side) { dock::toggle_side(&mut d, &mut hidden, dock::NOMINAL_AREA, side); }
        }
        let list = |d: &DockState<Pane>, h: &dock::Hidden| { let mut v: Vec<String> = d.iter_all_tabs().map(|(_, p)| *p).chain(h.panes()).map(|p| format!("{p:?}")).collect(); v.sort(); v };
        let mut want: Vec<_> = list(&d, &hidden).into_iter().filter(|p| p != "Devices" && p != "Graph").collect();
        let had_graph = placed.contains(&Pane::Graph);
        let mut s = Settings { layout: Some(d), hidden, layout_version: 4, workspace_roots: vec!["/x".into()], ..Settings::default() };
        s = ron::from_str(&ron::to_string(&s).unwrap()).unwrap();
        let (d1, h1) = s.take_layout();
        let got = list(&d1, &h1);
        assert!(got.iter().filter(|p| *p == "Graph").count() <= 1, "seed {seed}");
        assert!(!had_graph || got.contains(&"Graph".to_owned()), "seed {seed}: GRAPH lost");
        let mut rest: Vec<_> = got.iter().filter(|p| *p != "Graph").cloned().collect();
        rest.sort(); want.sort();
        assert_eq!(rest, want, "seed {seed}");
        // Saved and started again: the same.
        let place = s.panel_places.clone();
        let float = s.graph_float;
        s.layout = Some(d1.clone()); s.hidden = h1.clone();
        let mut s2: Settings = ron::from_str(&ron::to_string(&s).unwrap()).unwrap();
        let (d2, h2) = s2.take_layout();
        assert_eq!((dock::shape(&d2), &h2, &s2.panel_places, s2.graph_float), (dock::shape(&d1), &h1, &place, float), "seed {seed}: second start");
        // Every hidden side comes back with its panels.
        let (mut d3, mut h3) = (d2, h2);
        for side in [Side::Left, Side::Bottom, Side::Right] {
            if h3.slot(side).is_some() { dock::toggle_side(&mut d3, &mut h3, dock::NOMINAL_AREA, side); }
        }
        assert_eq!(list(&d3, &h3), got, "seed {seed}: shown again");
        // GRAPH closed and opened keeps the others.
        let (before, mut places) = (d3.clone(), dock::Places::default());
        dock::hide(&mut d3, Pane::Graph);
        places.closed(&before, &mut d3, &mut h3, dock::NOMINAL_AREA);
        let text = ron::to_string(&places).unwrap();
        let mut back: dock::Places = ron::from_str(&text).unwrap_or_else(|e| panic!("seed {seed}: {e} {text}"));
        back.open(&mut d3, &mut h3, Pane::Graph, dock::NOMINAL_AREA);
        let mut again: Vec<_> = list(&d3, &h3).into_iter().filter(|p| p != "Graph").collect();
        again.sort();
        assert_eq!(again, want, "seed {seed}: GRAPH reopened");
    }
}


#[test]
fn a_held_m_leaves_the_cells_alone() {
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    let plate = cells_from(&app, |d| cell_model::items(d, 0))[0].clone();
    cells_edit(&mut app, crate::ui::graph::cells::Edit::Click(plate));
    let out = frame_with(&ctx, &mut app, vec![]);
    let before = cells_layout(&app);
    let cross = cells_texts(&app, &out, "×")[0].center();
    let view = &app.views[0];
    app.hold = Some(Hold { slot: 0, file_id: view.file_id, start: 0, markers: vec![], wraps: view.pb.wraps });
    click_at(&ctx, &mut app, cross);
    assert!(app.hold.is_some());
    assert_eq!(cells_layout(&app), before);
}

/// Every key that edits samples or writes a Comment, after a click in each kind of cell.
#[test]
fn edit_keys_after_a_click_in_a_cell_need_exactly_its_markers_selected() {
    let keys = [
        ("Delete", Key::Delete, Modifiers::NONE), ("Unlabel", Key::D, Modifiers::SHIFT),
        ("Fill", Key::C, Modifiers::NONE), ("Fill", Key::C, Modifiers::SHIFT),
        ("Smooth", Key::X, Modifiers::NONE), ("Smooth", Key::X, Modifiers::SHIFT),
        ("Smooth", Key::X, Modifiers { alt: true, ..ctrl() }), ("Comment", Key::M, Modifiers::NONE),
    ];
    for same_frame in [false, true] {
        for (name, key, modifiers) in keys {
            // Cell 0 = LHEE, 1 = RHEE, 2 = EMG. RHEE is selected.
            for (at, refused) in [(0, true), (1, false), (2, true)] {
                let ctx = egui::Context::default();
                let mut app = cells_app(&ctx, false);
                let cells = cells_from(&app, |d| vec![cell_model::marker_cell(d, 0, Axes::default()).unwrap(),
                    cell_model::marker_cell(d, 1, Axes::only(1)).unwrap(), cell_model::channel(d, 2, 0).unwrap()]);
                app.views[0].graph.layout = Some(cell_model::Layout::stacked(cells));
                app.views[0].select(1, false);
                for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
                let mut events = delete_focus_click(cells_plot(&ctx, &app, at).center());
                if !same_frame { frame_with(&ctx, &mut app, std::mem::take(&mut events)); }
                app.takm_note = None;
                events.push(key_event(key, true, modifiers));
                frame_with(&ctx, &mut app, events);
                let what = format!("{name} {key:?} {modifiers:?} in cell {at}, same frame {same_frame}");
                let note = app.takm_note.as_ref().map(|(text, _)| text.clone()).unwrap_or_default();
                assert_eq!(note == format!("{name} · 선택한 마커: RHEE. 누른 그래프의 마커와 달라서 바꾸지 않았어요."), refused, "{what}: {note}");
                if refused {
                    assert!(!app.marker_job_running(0) && app.hold.is_none(), "{what}");
                    assert!(!app.history.kinds().iter().any(|k| k.contains("Marker") || k.contains("Comment")), "{what}: {:?}", app.history.kinds());
                } else {
                    assert!(!note.contains("바꾸지 않았어요."), "{what}: {note}");
                }
                assert_eq!(app.views[0].selected, BTreeSet::from([1]), "{what}: a click in a cell selects nothing");
            }
        }
    }
}

#[test]
fn click_and_fill_refuse_before_the_cell_is_built() {
    let ctx = egui::Context::default();
    let dir = tak_core::test_support::TempDir::new("edit_refusal_before_graph");
    let (mut app, _) = open_converted(&ctx, &dir, "synthetic", tak_core::sample_tak::sample_tak_for_label_walk());
    app.set_graph_float(false);
    dock::hide(&mut app.dock, Pane::Graph);
    app.dock.main_surface_mut().split_right(egui_dock::NodeIndex::root(), 0.55, vec![Pane::Graph]);
    let data = app.views[0].data.as_ref().unwrap();
    let selected = data.markers.iter().position(|m| m.name == "A").unwrap();
    let shown = data.markers.iter().position(|m| m.name == "B").unwrap();
    let layout = cells_markers(&app, &[shown]);
    app.views[0].graph.layout = Some(layout.clone());
    app.views[0].select(selected, false);
    app.views[0].set_range(2, 10);
    for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
    let at = cells_plot(&ctx, &app, 0).center();

    // The pointer hits the previous frame's cell before this frame has built its runtime.
    app.views[0].graph.reset();
    app.views[0].graph.layout = Some(layout);
    assert!(app.views[0].graph.drawn_cell(0).is_none());
    assert!(app.views[0].data.as_ref().unwrap().markers[selected].position(6).is_none());
    let mut events = delete_focus_click(at);
    events.push(key_event(Key::C, true, Modifiers::NONE));
    frame_with(&ctx, &mut app, events);
    let note = app.takm_note.clone();
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    while app.marker_job_running(0) {
        frame_with(&ctx, &mut app, vec![]);
        watchdog.pause(|| "Fill job did not settle".into());
    }
    assert_eq!(app.views[0].data.as_ref().unwrap().markers[selected].position(6), None,
        "C filled the hidden marker's gap after a GRAPH click without a cell runtime; note: {note:?}");
    assert!(note.is_some_and(|(text, _)| text.contains("바꾸지 않았어요.")));

    // Delete runs after drawing. Even if A's cell now occupies B's old place, this press
    // was on B. With the range at frame 5, an escaped Delete would remove A's point.
    frame_with(&ctx, &mut app, vec![key_event(Key::C, false, Modifiers::NONE)]);
    app.views[0].graph.layout = Some(cells_markers(&app, &[selected]));
    app.views[0].set_range(5, 5);
    let before = app.views[0].data.as_ref().unwrap().markers[selected].position(5).unwrap();
    let mut events = delete_focus_click(at);
    events.push(delete_focus_event());
    frame_with(&ctx, &mut app, events);
    assert!(!app.marker_job_running(0), "Delete started on the replacement cell");
    assert_eq!(app.views[0].data.as_ref().unwrap().markers[selected].position(5), Some(before));
    assert!(app.takm_note.as_ref().is_some_and(|(text, _)| text.contains("확인할 수 없어 바꾸지 않았어요.")));
}

#[test]
fn a_refused_delete_stays_visible_when_an_earlier_delete_finishes() {
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    let dir = tak_core::test_support::TempDir::new("edit_refusal_absent_source");
    let path = dir.join("synthetic.takm");
    let (_tx, rx) = std::sync::mpsc::channel();
    app.views[0].show(views::sample_data(path.to_str().unwrap(), &["A", "B"]), rx, 40, 1.0, 0.0);
    app.views[0].select_many(vec![0, 1], Some(0), false);
    app.views[0].graph.layout = Some(cell_model::Layout::channels());
    for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
    let mut events = delete_focus_click(cells_plot(&ctx, &app, 0).center());
    events.push(delete_focus_event());
    frame_with(&ctx, &mut app, events);
    let publish = app.marker_ui[0].hold_preparation_reply();
    frame_with(&ctx, &mut app, vec![key_event(Key::Delete, false, Modifiers::NONE)]);

    let before = app.views[0].data.clone().unwrap();
    app.views[0].graph.layout = Some(cells_markers(&app, &[0]));
    for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
    let mut events = delete_focus_click(cells_plot(&ctx, &app, 0).center());
    events.push(delete_focus_event());
    frame_with(&ctx, &mut app, events);
    let refusal = app.takm_note.as_ref().unwrap().0.clone();
    assert!(refusal.contains("누른 그래프의 마커와 달라서"));
    assert!(!app.marker_job_running(0));
    publish(&mut app.marker_ui[0]);
    let out = frame_with(&ctx, &mut app, vec![key_event(Key::Delete, false, Modifiers::NONE)]);
    for (a, b) in before.markers.iter().zip(&app.views[0].data.as_ref().unwrap().markers) {
        for frame in before.start_frame..=before.end_frame {
            assert_eq!(a.position(frame), b.position(frame));
        }
    }
    assert!(!app.marker_job_running(0));
    assert!(!text_rects(&out, &refusal).is_empty(), "status note after key release: {:?}", app.takm_note);
}

#[test]
fn a_locked_or_fixed_cell_refuses_edits_of_other_markers() {
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    let refused = |app: &mut TakViewerApp| {
        app.takm_note = None;
        for _ in 0..3 { frame_with(&ctx, app, vec![]); }
        let mut events = delete_focus_click(cells_plot(&ctx, app, 0).center());
        events.push(delete_focus_event());
        frame_with(&ctx, app, events);
        frame_with(&ctx, app, vec![key_event(Key::Delete, false, Modifiers::NONE)]);
        app.takm_note.as_ref().is_some_and(|(note, _)| note.contains("누른 그래프의 마커와 달라서"))
    };
    // Locked on LHEE, RHEE picked elsewhere.
    app.toggle_graph_lock(0);
    app.views[0].select(1, false);
    assert!(refused(&mut app));
    app.toggle_graph_lock(0);
    // Ten selected, eight drawn.
    let (_tx, rx) = std::sync::mpsc::channel();
    let names: Vec<String> = (0..10).map(|i| format!("M{i}")).collect();
    let mut data = views::sample_data("ten.takm", &names.iter().map(String::as_str).collect::<Vec<_>>());
    data.take.path = "ten.takm".into();
    app.views[0].show(data, rx, 40, 1.0, 0.0);
    app.views[0].select_many((0..10).collect(), Some(0), false);
    app.views[0].graph.layout = Some(cell_model::Layout::channels());
    assert!(!refused(&mut app), "a cell that follows the selection stands for all ten");
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    while app.marker_job_running(0) {
        frame_with(&ctx, &mut app, vec![]);
        watchdog.pause(|| "the allowed Delete did not settle".into());
    }
    let cell = cells_from(&app, |d| vec![cell_model::marker_cell(d, 0, Axes::default()).unwrap()]);
    app.views[0].graph.layout = Some(cell_model::Layout::stacked(cell));
    assert!(refused(&mut app), "a fixed cell shows one");
    // Nothing selected, a named cell clicked.
    let cell = cells_from(&app, |d| vec![cell_model::marker_cell(d, 0, Axes::default()).unwrap()]);
    app.views[0].graph.layout = Some(cell_model::Layout::stacked(cell));
    app.views[0].clear_selection();
    assert!(refused(&mut app));
}

#[test]
fn a_comment_type_key_needs_the_clicked_cells_marker_selected() {
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    let cells = cells_from(&app, |d| vec![cell_model::marker_cell(d, 0, Axes::default()).unwrap()]);
    app.views[0].graph.layout = Some(cell_model::Layout::stacked(cells));
    app.views[0].select(1, false);
    for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
    let at = cells_plot(&ctx, &app, 0).center();
    click_at(&ctx, &mut app, at);
    assert_eq!(key_focus::target(&ctx), key_focus::Target::Graph(0, 0));
    assert!(app.edit_key_refused(&ctx, "Comment"), "what the Comment type keys ask");
    app.views[0].select(0, false);
    assert!(!app.edit_key_refused(&ctx, "Comment"));
}

/// The same walk again: LHEE and RHEE changed UIDs.
fn swapped_gait() -> tak_core::view_data::ViewData {
    let mut take = cell_model::tests::gait().take;
    take.path = "copy.takm".into();
    let (a, b) = (take.trajectories[0].uid, take.trajectories[1].uid);
    take.trajectories[0].uid = b;
    take.trajectories[1].uid = a;
    tak_core::view_data::ViewData::build(take)
}

#[test]
fn a_preset_saved_in_this_run_goes_by_name_in_another_file() {
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    let data = app.views[0].data.clone().unwrap();
    let mut layout = cell_model::Layout::stacked(vec![cell_model::marker_cell(&data, 0, Axes::default()).unwrap()]);
    layout.name = "Heel".into();
    app.settings.change_graph_layouts(crate::ui::graph::cells::Preset::Save(layout.clone()));
    let other = swapped_gait();
    for preset in [&layout, &app.settings.graph_layouts()[0]] {
        let loaded = preset.loaded(&other);
        let cell = loaded.cells[0].as_ref().unwrap();
        assert_eq!((cell.saved_name(), cell.marker(&other).map(|m| other.markers[m].name.as_str())), ("LHEE", Some("LHEE")));
    }
}

#[test]
fn a_doubled_name_stays_unresolved_and_says_so() {
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    let mut layout = cell_model::Layout::stacked(cells_from(&app, |d| vec![cell_model::marker_cell(d, 0, Axes::default()).unwrap()]));
    layout.name = "Heel".into();
    let mut take = cell_model::tests::gait().take;
    take.path = "double.takm".into();
    take.trajectories[1].name = take.trajectories[0].name.clone();
    let other = tak_core::view_data::ViewData::build(take);
    let loaded = layout.loaded(&other);
    let (_tx, rx) = std::sync::mpsc::channel();
    app.views[0].show(other, rx, 50, 1.0, 0.0);
    frame_with(&ctx, &mut app, vec![]);
    cells_edit(&mut app, crate::ui::graph::cells::Edit::Load(loaded));
    for _ in 0..2 { frame_with(&ctx, &mut app, vec![]); }
    let out = frame_with(&ctx, &mut app, vec![]);
    assert_eq!(cells_texts(&app, &out, "Several markers have this name").len(), 1);
}

#[test]
fn the_remembered_arrangement_follows_a_rename_and_undo_gives_back_the_one_before() {
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    let earlier = cell_model::Layout::of(graph::tracks::Layout::Combined);
    app.settings.graph_start = Some(earlier.clone());
    let heel = cells_from(&app, |d| vec![cell_model::marker_cell(d, 0, Axes::default()).unwrap()])[0].clone();
    cells_edit(&mut app, crate::ui::graph::cells::Edit::Click(heel));
    frame_with(&ctx, &mut app, vec![]);
    let names = |app: &TakViewerApp| app.settings.graph_start().cells.iter().flatten().map(|c| c.saved_name().to_owned()).collect::<Vec<_>>();
    assert_eq!(names(&app), ["Selected", "LHEE"]);
    assert!(app.settings.graph_start().cells.iter().flatten().all(|c| !matches!(c, Cell::Marker { uid: Some(_), .. })), "no UID leaves the file");
    // Renamed by an edit: a new revision with the same UID.
    let mut take = app.views[0].data.as_ref().unwrap().take.clone();
    take.trajectories[0].name = "L_HEEL".into();
    let mut data = tak_core::view_data::ViewData::build(take);
    let document = tak_core::edit::EditDocument::unloaded("another.takm".into());
    data.edit_revision = Some(document.revision());
    assert_ne!(data.edit_revision, app.views[0].data.as_ref().unwrap().edit_revision);
    app.views[0].data = Some(std::sync::Arc::new(data));
    app.sync_settings();
    assert_eq!(names(&app), ["Selected", "L_HEEL"]);
    let again: Settings = ron::from_str(&ron::to_string(&app.settings).unwrap()).unwrap();
    assert!(cell_model::Layout::first(&again.graph_start(), app.views[0].data.as_ref().unwrap()).unwrap().cells.len() == 2, "opens with both cells after a restart");
    undo_key(&ctx, &mut app);
    assert_eq!(app.settings.graph_start.as_ref(), Some(&earlier));
    redo_key(&ctx, &mut app);
    assert_eq!(names(&app), ["Selected", "L_HEEL"]);
}

#[test]
fn odd_settings_text_costs_only_its_own_value() {
    for extra in [
        r#"graph_layouts:Some(["garbage","(","(name:\"A\",rows:0,cols:99,cells:[])"])"#,
        r#"graph_layouts:Some([])"#,
        r#"graph_start:Some("(name:\"\",rows:1,cols:1,cells:[Some(Marker(name:\"X\"))])")"#,
        r#"graph_start:Some(Later(3)),graph_place:None"#,
        r#"graph_start:None,graph_layouts:None"#,
        r#"graph_place:Some("Later(3)")"#,
        r#"graph_place:Some("Window(mates:[Later],rect:3)")"#,
        // Not saved like this, still no reason to lose the rest.
        r#"graph_place:Some(Later(3))"#,
        r#"graph_place:Some(Later)"#,
        r#"graph_place:Some(Window(mates:[Comments],rect:(min:(x:inf,y:NaN),max:(x:-inf,y:0.0))))"#,
        r#"graph_place:Some(7)"#,
        r#"graph_place:Later(a:1,b:[2,"c"])"#,
        r#"panel_places:Some("([(Explorer,Later(3))])")"#,
        r#"panel_places:Some("([(LaterPanel,Docked(side:Left,share:0.2,whole:Editor))])")"#,
        r#"panel_places:Later(a:1)"#,
    ] {
        let text = format!(r#"(graph_opacity:37,{extra},workspace_roots:["/example"])"#);
        let mut s: Settings = ron::from_str(&text).unwrap_or_else(|e| panic!("{extra}: whole file lost: {e}"));
        s.migrate();
        assert_eq!((s.workspace_roots.as_slice(), s.graph_opacity), (&["/example".to_owned()][..], 37), "{extra}");
        assert_eq!(s.graph_place, None, "{extra}");
        s.take_layout();
        s.graph_start().normalize();
    }
    let place = Some(dock::PanelPlace::BesideExplorer);
    let s = Settings { graph_place: place.clone(), ..Settings::default() };
    let text = ron::to_string(&s).unwrap();
    assert!(text.contains(r#"graph_place:Some("BesideExplorer")"#), "{text}");
    assert_eq!(ron::from_str::<Settings>(&text).unwrap().graph_place, place);
}

fn cells_markers(app: &TakViewerApp, markers: &[usize]) -> cell_model::Layout {
    cell_model::Layout::stacked(cells_from(app, |d| markers.iter().map(|&m| cell_model::marker_cell(d, m, Axes::default()).unwrap()).collect()))
}
/// Did the key start work on markers or a Comment? The refusal note otherwise.
fn cells_key(ctx: &egui::Context, app: &mut TakViewerApp, key: Key, modifiers: Modifiers) -> Result<(), String> {
    app.takm_note = None;
    let log = app.history.undo.len();
    frame_with(ctx, app, vec![key_event(key, true, modifiers)]);
    let note = app.takm_note.as_ref().map(|(n, _)| n.clone()).unwrap_or_default();
    let ran = app.marker_job_running(0) || app.hold.is_some() || app.history.undo.len() > log || !note.contains("누른 그래프의 마커와 달라서");
    frame_with(ctx, app, vec![key_event(key, false, modifiers)]);
    if ran { Ok(()) } else { Err(note) }
}
fn cells_delete_runs(ctx: &egui::Context, app: &mut TakViewerApp) -> bool {
    app.takm_note = None;
    frame_with(ctx, app, vec![delete_focus_event()]);
    app.marker_job_running(0)
}

/// Click LHEE's curve (RHEE selected), then the cell at that place becomes another one by undo.
#[test]
fn undo_puts_another_cell_under_the_clicked_place() {
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    app.views[0].select(1, false);
    app.views[0].graph.layout = Some(cells_markers(&app, &[1]));
    app.quiet();
    let lhee = cells_markers(&app, &[0]).cells[0].clone().unwrap();
    cells_edit(&mut app, crate::ui::graph::cells::Edit::Drop(0, vec![lhee]));
    for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
    let at = cells_plot(&ctx, &app, 0).center();
    click_at(&ctx, &mut app, at);
    assert!(!cells_delete_runs(&ctx, &mut app), "LHEE clicked, RHEE selected: refused");
    frame_with(&ctx, &mut app, vec![key_event(Key::Delete, false, Modifiers::NONE)]);
    undo_key(&ctx, &mut app);
    frame_with(&ctx, &mut app, vec![]);
    assert!(!cells_delete_runs(&ctx, &mut app), "Delete ran on RHEE; the user's last click was on LHEE's curve");
}

/// × on the LHEE cell: RHEE's cell moves up to its place, without the click.
#[test]
fn closing_a_cell_gives_its_click_to_no_other() {
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    app.views[0].graph.layout = Some(cells_markers(&app, &[0, 1]));
    app.views[0].select(1, false);
    for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
    let out = frame_with(&ctx, &mut app, vec![]);
    let cross = cells_texts(&app, &out, "×")[0].center();
    click_at(&ctx, &mut app, cross);
    frame_with(&ctx, &mut app, vec![]);
    assert_eq!(key_focus::target(&ctx), key_focus::Target::GraphTools(0));
    assert!(!cells_delete_runs(&ctx, &mut app));
    assert!(app.takm_note.as_ref().is_some_and(|(note, _)| note.contains("지우지 않았어요")), "Delete says why");
}

/// Whatever takes the place of the clicked cell does not get its click, and the cell itself keeps it
/// when it only moved.
#[test]
fn the_click_stays_with_its_cell_through_every_arrangement_change() {
    use crate::ui::graph::cells::Edit;
    use key_focus::Target::{Graph, GraphTools};
    let load = |app: &TakViewerApp, markers: &[usize]| Edit::Load(cells_markers(app, markers));
    // Cells LHEE, RHEE, LTOE. RHEE's curve is clicked and selected.
    type Change = Box<dyn Fn(&TakViewerApp) -> Edit>;
    let changes: Vec<(&str, Change, key_focus::Target)> = vec![
        ("swap with the first", Box::new(|_| Edit::Move(1, 0)), Graph(0, 0)),
        ("another two swapped", Box::new(|_| Edit::Move(0, 2)), Graph(0, 1)),
        ("the first closed", Box::new(|_| Edit::Close(0)), Graph(0, 0)),
        ("itself closed", Box::new(|_| Edit::Close(1)), GraphTools(0)),
        ("replaced", Box::new(move |app| Edit::Drop(1, vec![cells_markers(app, &[3]).cells[0].clone().unwrap()])), GraphTools(0)),
        ("a shape without room for it", Box::new(|_| Edit::Reshape(1, 1)), GraphTools(0)),
        ("another shape", Box::new(|_| Edit::Reshape(2, 2)), Graph(0, 1)),
        ("Fill grid", Box::new(|_| Edit::Fill(2)), GraphTools(0)),
        ("a saved layout without it", Box::new(move |app| load(app, &[0, 2])), GraphTools(0)),
        ("a saved layout with it elsewhere", Box::new(move |app| load(app, &[1, 0])), Graph(0, 0)),
    ];
    for (name, change, want) in changes {
        let ctx = egui::Context::default();
        let mut app = cells_app(&ctx, false);
        app.views[0].graph.layout = Some(cells_markers(&app, &[0, 1, 2]));
        app.views[0].select(1, false);
        app.quiet();
        app.history.undo.clear();
        for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
        let plot = cells_plot(&ctx, &app, 1).center();
        click_at(&ctx, &mut app, plot);
        assert_eq!(key_focus::target(&ctx), Graph(0, 1), "{name}");
        let edit = change(&app);
        cells_edit(&mut app, edit);
        for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
        assert_eq!(key_focus::target(&ctx), want, "{name}");
        assert!(!app.edit_key_refused(&ctx, "Fill"), "{name}: RHEE clicked and selected");
        // Back and forth: a cell that comes back is not clicked again by itself.
        let undone = if want == GraphTools(0) { want } else { Graph(0, 1) };
        undo_key(&ctx, &mut app);
        for _ in 0..2 { frame_with(&ctx, &mut app, vec![]); }
        assert_eq!(key_focus::target(&ctx), undone, "{name}, undo");
        redo_key(&ctx, &mut app);
        for _ in 0..2 { frame_with(&ctx, &mut app, vec![]); }
        assert_eq!(key_focus::target(&ctx), want, "{name}, redo");
        assert!(!app.edit_key_refused(&ctx, "Fill"), "{name}, redo");
    }
}

/// Another file in the view, opened without a click: does the old click still arm Delete?
#[test]
fn file_switch_with_a_clicked_cell() {
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    let at = cells_plot(&ctx, &app, 0).center();
    click_at(&ctx, &mut app, at);
    let (_tx, rx) = std::sync::mpsc::channel();
    let mut data = cell_model::tests::gait();
    data.take.path = "other.takm".into();
    app.views[0].show(data, rx, 77, 1.0, 0.0);
    for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
    assert_eq!(key_focus::target(&ctx), key_focus::Target::GraphTools(0));
    app.views[0].select(0, false);
    assert!(!cells_delete_runs(&ctx, &mut app));
}

/// Today's single graph: everything the graph follows, clicked and edited.
#[test]
fn the_selected_cell_takes_edits_of_its_own_selection() {
    let mut refused = vec![];
    for detached in [false, true] {
        for count in [1usize, 2, 8, 9, 40] {
            for (name, key, modifiers) in [("Delete", Key::Delete, Modifiers::NONE), ("Unlabel", Key::D, Modifiers::SHIFT), ("Fill", Key::C, Modifiers::NONE),
                ("Smooth all", Key::X, Modifiers { alt: true, ..ctrl() }), ("Comment", Key::M, Modifiers::NONE)] {
                let ctx = egui::Context::default();
                let mut app = cells_app(&ctx, detached);
                let (_tx, rx) = std::sync::mpsc::channel();
                let names: Vec<String> = (0..count).map(|i| format!("M{i}")).collect();
                app.views[0].show(views::sample_data("many.takm", &names.iter().map(String::as_str).collect::<Vec<_>>()), rx, 40, 1.0, 0.0);
                app.views[0].select_many((0..count).collect(), Some(0), false);
                for _ in 0..4 { frame_with(&ctx, &mut app, vec![]); }
                let at = cells_plot(&ctx, &app, 0).center();
                click_at(&ctx, &mut app, at);
                assert_eq!(app.views[0].selected.len(), count);
                if let Err(note) = cells_key(&ctx, &mut app, key, modifiers) { refused.push(format!("detached {detached}, {count} selected, {name}: {note}")); }
            }
        }
    }
    assert!(refused.is_empty(), "{refused:#?}");
}

/// After a click in a plate cell the way back must not cost the selection.
#[test]
fn other_places_free_the_keys() {
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    let cells = cells_from(&app, |d| vec![cell_model::items(d, 0)[0].clone()]);
    app.views[0].graph.layout = Some(cell_model::Layout::stacked(cells));
    app.views[0].select_many(vec![0, 1], Some(0), false);
    for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
    let plot = cells_plot(&ctx, &app, 0).center();
    let scene = app.views[0].scene_rect;
    let view = place_of(&app, Pane::View(0));
    let graph = cells_pane(&app);
    for (name, at) in [("3D empty corner", scene.left_top() + egui::vec2(6.0, scene.height() * 0.5)), ("bar under the 3D", egui::pos2(view.center().x, view.bottom() - 12.0)),
        ("GRAPH strip", egui::pos2(plot.x, graph.bottom() - 8.0)), ("GRAPH toolbar", egui::pos2(graph.right() - 6.0, graph.top() + dock::TAB_H + 8.0))] {
        app.views[0].select_many(vec![0, 1], Some(0), false);
        click_at(&ctx, &mut app, plot);
        assert!(app.edit_key_refused(&ctx, "Fill"), "{name}: plate cell refuses");
        click_at(&ctx, &mut app, at);
        // The strip leaves the clicked cell as it was.
        assert_eq!(app.edit_key_refused(&ctx, "Fill"), name == "GRAPH strip" && !app.views[0].selected.is_empty(), "{name}");
    }
}

/// Two views: a cell clicked in one, the other made active, keys then.
#[test]
fn two_views_and_keys() {
    let ctx = egui::Context::default();
    let mut app = two_views(&ctx);
    app.set_graph_float(false);
    dock::hide(&mut app.dock, Pane::Graph);
    app.dock.main_surface_mut().split_right(egui_dock::NodeIndex::root(), 0.55, vec![Pane::Graph]);
    app.activate(0);
    for k in 0..2 { app.views[k].select(0, false); }
    for _ in 0..4 { frame_with(&ctx, &mut app, vec![]); }
    let at = cells_plot(&ctx, &app, 0).center();
    click_at(&ctx, &mut app, at);
    let before = key_focus::target(&ctx);
    app.activate(1);
    // The very next key, before anything is drawn for the other view.
    frame_with(&ctx, &mut app, vec![delete_focus_event()]);
    assert_eq!(before, key_focus::Target::Graph(0, 0));
    assert!(!app.marker_ui[0].has_marker_job() && !app.marker_ui[1].has_marker_job());
}

/// A rename, then the next file in the same view before any save of the settings.
#[test]
fn a_rename_is_remembered_when_the_next_file_opens() {
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    let heel = cells_markers(&app, &[0]).cells[0].clone().unwrap();
    cells_edit(&mut app, crate::ui::graph::cells::Edit::Click(heel));
    frame_with(&ctx, &mut app, vec![]);
    let mut take = app.views[0].data.as_ref().unwrap().take.clone();
    take.trajectories[0].name = "L_HEEL".into();
    let mut data = tak_core::view_data::ViewData::build(take.clone());
    data.edit_revision = Some(tak_core::edit::EditDocument::unloaded("another.takm".into()).revision());
    app.views[0].data = Some(std::sync::Arc::new(data));
    for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
    // The next file has the new name too.
    take.path = "next.takm".into();
    let (_tx, rx) = std::sync::mpsc::channel();
    app.views[0].show(tak_core::view_data::ViewData::build(take), rx, 78, 1.0, 0.0);
    for _ in 0..4 { frame_with(&ctx, &mut app, vec![]); }
    let names: Vec<_> = cells_filled(&app).iter().map(|c| c.saved_name().to_owned()).collect();
    app.sync_settings();
    assert_eq!(names, ["Selected", "L_HEEL"]);
}

/// The other way round: LHEE's chip dragged onto RHEE's cell. RHEE is selected.
#[test]
fn a_moved_chip_keeps_the_marker_it_names() {
    for (chip, refused) in [("LHEE", true), ("RHEE", false)] {
        let ctx = egui::Context::default();
        let mut app = cells_app(&ctx, false);
        app.views[0].graph.layout = Some(cells_markers(&app, &[0, 1]));
        app.views[0].select(1, false);
        for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
        let out = frame_with(&ctx, &mut app, vec![]);
        let from = cells_texts(&app, &out, chip)[0].center();
        let to = cells_plot(&ctx, &app, usize::from(chip == "LHEE")).center();
        drag(&ctx, &mut app, from, to);
        frame_with(&ctx, &mut app, vec![]);
        assert_eq!(app.edit_key_refused(&ctx, "Smooth"), refused, "{chip} dragged, RHEE selected");
    }
}

/// Random clicks, arrangement edits, undo, redo, selection, file switch. The keys are refused exactly
/// when the clicked cell is still there and shows other markers than the selected ones.
#[test]
fn the_click_stays_with_its_cell_through_random_changes() {
    use crate::ui::graph::cells::Edit;
    let (mut on_cell, mut refusals, mut gone) = (0, 0, 0);
    for seed in 1..=150u64 {
        let mut r = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let ctx = egui::Context::default();
        let mut app = cells_app(&ctx, seed % 3 == 0);
        let data = app.views[0].data.clone().unwrap();
        let some = |r: &mut Dice| match r.n(7) {
            0 => Cell::Selected { axes: Axes::default() },
            1 | 2 | 3 => cell_model::marker_cell(&data, r.n(4), if r.n(3) == 0 { Axes::only(r.n(3)) } else { Axes::default() }).unwrap(),
            4 => Cell::Combined,
            5 => cell_model::items(&data, r.n(2))[0].clone(),
            _ => cell_model::channel(&data, 2, r.n(16)).unwrap(),
        };
        let mut clicked: Option<Cell> = None;
        let mut trail = vec![];
        for step in 0..40 {
            let what = r.n(14);
            match what {
                0..=2 => {
                    let cells = cells_layout(&app).cells;
                    let at = r.n(cells.len());
                    if let (Some(cell), Some(plot)) = (cells[at].clone(), ctx.read_response({ let e = graph::tracks::graph_id(app.views[0].file_id); if at == 0 { e } else { e.with(("cell", at)) } }.with("plot"))) {
                        for _ in 0..2 { frame_with(&ctx, &mut app, vec![]); }
                        if app.views[0].graph.enlarged.is_none() && plot.rect.width() > 4.0 && plot.rect.height() > 4.0 {
                            click_at(&ctx, &mut app, plot.rect.center());
                            if matches!(key_focus::target(&ctx).cell(), Some((0, a)) if a == at) { clicked = Some(cell); trail.push(format!("click {at}")); } else { clicked = None; }
                        }
                    }
                }
                3 => { let c = some(&mut r); cells_edit(&mut app, Edit::Click(c)); }
                4 => cells_edit(&mut app, Edit::Close(r.n(6))),
                5 => cells_edit(&mut app, Edit::Move(r.n(6), r.n(6))),
                6 => { let c = some(&mut r); cells_edit(&mut app, Edit::Drop(r.n(6), vec![c])); }
                7 => cells_edit(&mut app, Edit::Reshape(r.n(3) + 1, r.n(3) + 1)),
                8 => { undo_key(&ctx, &mut app); }
                9 => { redo_key(&ctx, &mut app); }
                10 if r.n(4) == 0 => cells_edit(&mut app, Edit::Fill(2)),
                _ => { let m = r.n(4); app.views[0].select(m, r.n(3) == 0); }
            }
            trail.push(format!("{what}"));
            for _ in 0..2 { frame_with(&ctx, &mut app, vec![]); }
            let refused = app.edit_key_refused(&ctx, "Fill");
            let selected = app.views[0].selected.clone();
            match key_focus::target(&ctx).cell() {
                Some((0, at)) => {
                    let now = cells_layout(&app).cells[at].clone().expect("a cell there");
                    let want = clicked.clone().unwrap_or_else(|| panic!("seed {seed} step {step}: focus on {at} without a click: {trail:?}"));
                    let same = match (&now, &want) { (Cell::Marker { name: a, .. }, Cell::Marker { name: b, .. }) => a == b, (Cell::Plate { device: a, .. }, Cell::Plate { device: b, .. }) => a == b, (Cell::Selected { .. }, Cell::Selected { .. }) => true, _ => now == want };
                    assert!(same, "seed {seed} step {step}: clicked {want:?}, focus is on {now:?}: {trail:?}");
                    let shown = match &now { Cell::Marker { .. } => now.marker(&data).into_iter().collect(), Cell::Selected { .. } | Cell::Combined => selected.clone(), _ => BTreeSet::new() };
                    assert_eq!(refused, shown != selected, "seed {seed} step {step}: {now:?} selected {selected:?}: {trail:?}");
                    on_cell += 1; refusals += usize::from(refused);
                }
                _ => { if clicked.take().is_some() { gone += 1; } assert!(!refused, "seed {seed} step {step}: refused without a clicked cell"); }
            }
        }
    }
    assert!(on_cell > 1000 && refusals > 500 && gone > 50, "{on_cell} {refusals} {gone}");
}

/// LHEE clicked, RHEE selected, the LHEE cell undone: what do the other edit keys do then?
#[test]
fn other_keys_after_the_clicked_cell_is_gone() {
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    app.views[0].select(1, false);
    app.views[0].graph.layout = Some(cells_markers(&app, &[1]));
    app.quiet();
    let lhee = cells_markers(&app, &[0]).cells[0].clone().unwrap();
    cells_edit(&mut app, crate::ui::graph::cells::Edit::Drop(0, vec![lhee]));
    for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
    let at = cells_plot(&ctx, &app, 0).center();
    click_at(&ctx, &mut app, at);
    undo_key(&ctx, &mut app);
    assert_eq!(key_focus::target(&ctx), key_focus::Target::GraphTools(0));
    assert!(!app.edit_key_refused(&ctx, "Fill"));
    assert!(!cells_delete_runs(&ctx, &mut app));
}

/// Range drag, flag drag or click on the time strip, then Delete. The strip leaves the clicked cell
/// as it was; with none clicked it stands for the cell that follows the selection.
#[test]
fn a_press_on_the_strip_never_allows_more_than_the_clicked_cell() {
    let layouts = |app: &TakViewerApp| {
        let fixed = |m| cells_from(app, |d| vec![cell_model::marker_cell(d, m, Axes::default()).unwrap()])[0].clone();
        let selected = Cell::Selected { axes: Axes::default() };
        let devices = cells_from(app, |d| vec![cell_model::items(d, 0)[0].clone(), cell_model::channel(d, 2, 0).unwrap()]);
        // RHEE is selected. Cells, the one clicked before, does Delete act?
        vec![
            ("Selected, none clicked", vec![selected.clone()], None, true),
            ("Combined, none clicked", vec![Cell::Combined], None, true),
            ("Selected below another marker, none clicked", vec![fixed(0), selected.clone()], None, true),
            ("another marker clicked", vec![fixed(0), selected.clone()], Some(0), false),
            ("Selected clicked", vec![fixed(0), selected.clone()], Some(1), true),
            ("its own marker clicked", vec![fixed(1), fixed(0)], Some(0), true),
            ("EMG clicked, Selected beside it", vec![devices[1].clone(), selected], Some(0), false),
            ("another marker only, none clicked", vec![fixed(0)], None, false),
            ("plate and EMG, none clicked", devices.clone(), None, false),
            ("plate and EMG, plate clicked", devices, Some(0), false),
        ]
    };
    let count = layouts(&cells_app(&egui::Context::default(), false)).len();
    for case in 0..count {
        for (how, toolbar_between) in [("click", false), ("flag", false), ("flag", true)] {
            let ctx = egui::Context::default();
            let mut app = cells_app(&ctx, false);
            let (name, cells, clicked, acts) = layouts(&app).swap_remove(case);
            let shown = cells.len();
            app.views[0].select(1, false);
            app.views[0].graph.layout = Some(cell_model::Layout::stacked(cells));
            for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
            if let Some(at) = clicked {
                let plot = cells_plot(&ctx, &app, at);
                drag(&ctx, &mut app, plot.center() - egui::vec2(60.0, 0.0), plot.center() + egui::vec2(60.0, 0.0));
            } else {
                app.views[0].set_range(2, 6);
                // The keys are somewhere else.
                let explorer = place_of(&app, Pane::Explorer);
                click_at(&ctx, &mut app, egui::pos2(explorer.center().x, explorer.bottom() - 20.0));
            }
            assert!(app.views[0].range.is_some(), "{name}");
            frame_with(&ctx, &mut app, vec![]);
            let pane = cells_pane(&app);
            if toolbar_between { click_at(&ctx, &mut app, egui::pos2(pane.right() - 6.0, pane.top() + dock::TAB_H + 8.0)); }
            app.views[0].select(1, false);
            let y = pane.bottom() - 8.0;
            let x = |app: &TakViewerApp, frame: i64| {
                let plot = cells_plot(&ctx, app, shown - 1);
                let extent = graph::tracks::zoom_extent(&ctx, app.views[0].file_id).unwrap_or((-0.5, 9.5));
                plot.left() + ((frame as f64 - extent.0) / (extent.1 - extent.0)) as f32 * plot.width()
            };
            let before = app.views[0].range.unwrap();
            if how == "flag" {
                let (from, to) = (x(&app, before.0), x(&app, before.0 + 1));
                drag(&ctx, &mut app, egui::pos2(from, y), egui::pos2(to, y));
                assert_ne!(app.views[0].range, Some(before), "{name}: the flag moved");
            } else {
                let at = egui::pos2(x(&app, (before.0 + before.1) / 2), y);
                click_at(&ctx, &mut app, at);
            }
            app.takm_note = None;
            assert_eq!(cells_delete_runs(&ctx, &mut app), acts, "{name}, {how}, toolbar {toolbar_between}: focus {:?}", key_focus::target(&ctx));
            if !acts { assert!(app.takm_note.as_ref().is_some_and(|(n, _)| n.contains("않았어요")), "{name}, {how}: a note"); }
        }
    }
}
