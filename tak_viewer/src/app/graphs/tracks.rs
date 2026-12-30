use crate::app::{graph::tracks, TakViewerApp, View};
use eframe::egui;

impl TakViewerApp {
    /// A click on a Tracks row.
    pub(in crate::app) fn graph_row_click(&mut self, slot: usize, click: tracks::Click) {
        let view = &mut self.views[slot];
        let Some(data) = &view.data else { return };
        let current = view.ordered_selection();
        if let Some(selection) = view.tracks.select(data, &current, click) {
            select_rows(view, selection);
        }
    }

    /// `--graph-layout`, `--graph-cells` and the options that go with them.
    pub(crate) fn apply_graph_probe(&mut self, ctx: &egui::Context) {
        let cells = crate::model::graph_cells::GRAPH_PROBE.get();
        let probe = tracks::PROBE.get();
        if probe.is_none() && cells.is_none() {
            return;
        }
        self.set_graph_float(false);
        let view = self.view_mut();
        if let Some(probe) = probe {
            view.graph.layout = Some(crate::model::graph_cells::Layout::of(probe.layout));
            if let (Some(zoom), Some(data)) = (probe.zoom, &view.data) {
                tracks::set_zoom(ctx, view.file_id, zoom, data);
            }
        }
        if let (Some(cells), Some(data)) = (cells, view.data.clone()) {
            view.graph.apply_probe(cells, &data);
            self.apply_combine_probe(cells, &data);
        }
        if let Some(probe) = probe {
            self.apply_graph_convenience_probe(ctx, probe);
        }
    }
}

impl TakViewerApp {
    /// `--combine`. Never written to the settings file: pictures and benches save nothing.
    pub(in crate::app) fn apply_combine_probe(&mut self, probe: &crate::model::graph_cells::GraphProbe, data: &tak_core::view_data::ViewData) {
        match probe.ticks(data) {
            Some(Ok(ticks)) => self.settings.combined_plates = ticks,
            Some(Err(why)) => eprintln!("--combine: {why}"),
            None => {}
        }
    }
}

fn select_rows(view: &mut View, selected: Vec<usize>) {
    view.clear_selection();
    view.primary = selected.last().copied();
    view.selected = selected.iter().copied().collect();
    view.selection_order = selected;
    view.labels.scroll_to = view.primary;
}
