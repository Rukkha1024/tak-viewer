use crate::app::*;
use super::{graph_cells::*, graph_home::{restarted, settle}, support::*};
use crate::model::{graph_cells::{Cell, CopView}, plates::tests::{step, ticks, walk}};

fn open(ctx: &egui::Context, app: &mut TakViewerApp, name: &str, file_id: usize, plates: &[usize]) {
    let (_tx, rx) = std::sync::mpsc::channel();
    let all = step();
    let data = walk(name, &plates.iter().map(|&k| all[k]).collect::<Vec<_>>());
    app.views[0].show(data, rx, file_id, 1.0, 0.0);
    settle(ctx, app);
}

fn graph_app(ctx: &egui::Context, app: &mut TakViewerApp) {
    app.set_graph_float(false);
    dock::hide(&mut app.dock, Pane::Graph);
    app.dock.main_surface_mut().split_right(egui_dock::NodeIndex::root(), 0.55, vec![Pane::Graph]);
    app.views[0].graph.list_open = true;
    settle(ctx, app);
}

/// The box at the right end of the row of this plate.
fn tick(ctx: &egui::Context, app: &mut TakViewerApp, name: &str) {
    let out = frame_with(ctx, app, vec![]);
    let row = cells_texts(app, &out, name)[0].center().y;
    let pane = cells_pane(app);
    let at = out.shapes.iter().find_map(|s| match &s.shape {
        egui::Shape::Rect(r) if r.rect.size() == egui::vec2(11.0, 11.0) && (r.rect.center().y - row).abs() < 4.0 && pane.contains(r.rect.center()) => Some(r.rect.center()),
        _ => None,
    }).expect("a tick box");
    click_at(ctx, app, at);
}

#[test]
fn ticks_and_cells_stay_for_the_next_file_and_the_next_start() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    open(&ctx, &mut app, "one.takm", 10, &[0, 1]);
    graph_app(&ctx, &mut app);
    app.history.actions.clear();
    tick(&ctx, &mut app, "Left");
    let out = frame_with(&ctx, &mut app, vec![]);
    assert_eq!(cells_texts(&app, &out, "Choose one more plate").len(), 1);
    tick(&ctx, &mut app, "Right");
    assert_eq!(app.settings.combined_plates, ticks(&["Left", "Right"]));
    cells_click(&ctx, &mut app, "Combined 1+2", None);
    cells_click(&ctx, &mut app, "Combined 1+2", Some("COP"));
    let last = cells_filled(&app).len() - 1;
    cells_edit(&mut app, crate::ui::graph::cells::Edit::Cop(last, CopView::Floor));
    settle(&ctx, &mut app);
    let cells = cells_filled(&app);
    assert!(matches!(cells[..], [Cell::Selected { .. }, Cell::PlateSum { .. }, Cell::Cop { device: None, view: CopView::Floor }]), "{cells:?}");
    assert_eq!(app.history.actions, ["GraphCells"; 3], "the cells are logged");
    assert!(app.history.kinds().is_empty(), "ticks and cells are no undo steps: {:?}", app.history.kinds());

    // `Combined` alone: a file without the second plate cannot show it.
    cells_edit(&mut app, crate::ui::graph::cells::Edit::Close(0));
    settle(&ctx, &mut app);
    let start = cells_filled(&app);
    app.views[0].graph.reset();
    open(&ctx, &mut app, "two.takm", 11, &[0]);
    assert!(matches!(cells_filled(&app)[..], [Cell::Selected { .. }]));
    assert_eq!(app.settings.combined_plates, ticks(&["Left", "Right"]), "the missing plate stays ticked");

    // The next file with both plates, and the next start of the app.
    app.views[0].graph.reset();
    open(&ctx, &mut app, "three.takm", 12, &[0, 1]);
    assert_eq!(cells_filled(&app), start);
    let (ctx, mut again) = restarted(&mut app);
    again.views[0].graph.reset();
    open(&ctx, &mut again, "four.takm", 13, &[1, 0]);
    graph_app(&ctx, &mut again);
    assert_eq!(cells_filled(&again), start);
    let out = frame_with(&ctx, &mut again, vec![]);
    assert!(cells_texts(&again, &out, "Combined 1+2").len() >= 2, "the row and the cell");
    tick(&ctx, &mut again, "Left");
    assert_eq!(again.settings.combined_plates, ticks(&["Right"]));
}
