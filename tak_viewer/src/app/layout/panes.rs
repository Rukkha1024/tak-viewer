//! Showing and hiding panes and sides, and what a hidden layout tab keeps.
use crate::app::*;

/// Hidden tabs own live views, not copies of the underlying file data.
pub(in crate::app) struct LayoutRuntime {
    pub(in crate::app) views: [View; MAX_VIEWS],
    pub(in crate::app) marker_ui: [marker_edit::MarkerUi; MAX_VIEWS],
    pub(in crate::app) layout: dock::EditorLayout,
    pub(in crate::app) active: usize,
    pub(in crate::app) graph_boxes: Vec<GraphBox>,
    pub(in crate::app) plate_boxes: Vec<GraphBox>,
    pub(in crate::app) plate_channels: Vec<LaneSet>,
}

/// A recently closed view retains its controls and any unfinished worker. Shared files still
/// point at one document and one underlying data buffer.
pub(in crate::app) struct ClosedLayoutView {
    pub(in crate::app) view: View,
    pub(in crate::app) marker_ui: marker_edit::MarkerUi,
    pub(in crate::app) slot: usize,
    pub(in crate::app) layout: dock::EditorLayout,
}

impl Default for LayoutRuntime {
    fn default() -> Self {
        Self {
            views: std::array::from_fn(|_| View::default()),
            marker_ui: std::array::from_fn(|_| marker_edit::MarkerUi::default()),
            layout: dock::EditorLayout::Empty,
            active: 0,
            graph_boxes: vec![GraphBox::default(); MAX_VIEWS],
            plate_boxes: vec![GraphBox::default(); MAX_VIEWS],
            plate_channels: vec![LaneSet::default(); MAX_VIEWS],
        }
    }
}

/// Every view slot has a place for each floating graph, however many an older file kept.
pub(in crate::app) fn fit_graph_places(boxes: &mut Vec<GraphBox>, plate_boxes: &mut Vec<GraphBox>, plate_channels: &mut Vec<LaneSet>) {
    boxes.resize(MAX_VIEWS, GraphBox::default());
    plate_boxes.resize(MAX_VIEWS, GraphBox::default());
    plate_channels.resize(MAX_VIEWS, LaneSet::default());
}

impl TakViewerApp {
    /// Show a pane (top bar, a folder was added): at its first place unless it is open.
    /// It opens where it was closed or hidden. GRAPH the first time beside EXPLORER.
    pub(in crate::app) fn show_pane(&mut self, pane: Pane) {
        self.settings.panel_places.get_or_insert_default().open(&mut self.dock, &mut self.hidden, pane, self.dock_area);
        self.activate(self.active);
        // A tab of the active 3D view's own place: that view came to the front just now.
        if let Some(at) = self.dock.find_tab(&pane) { self.dock.set_active_tab(at); }
    }

    pub(in crate::app) fn start_labeling_reorder(&mut self) {
        self.show_pane(Pane::Labeling);
        if let Some((surface, node, _)) = self.dock.find_tab(&Pane::Labeling) {
            self.dock.set_focused_node_and_surface((surface, node));
        }
        self.log_action("label_reorder", "Started label order editing", || serde_json::json!({"enabled": true}));
        self.labeling_reorder = true;
    }

    /// Close a pane (top bar).
    pub(in crate::app) fn hide_pane(&mut self, pane: Pane) {
        let before = self.dock.clone();
        dock::hide(&mut self.dock, pane);
        self.panels_closed(&before);
    }

    /// Panels were closed since `before`: remember where, and leave the others where they are.
    pub(in crate::app) fn panels_closed(&mut self, before: &DockState<Pane>) {
        self.settings.panel_places.get_or_insert_default().closed(before, &mut self.dock, &mut self.hidden, self.dock_area);
    }

    /// Where the selected marker's graph is: floating over the 3D views (GRAPH goes behind the
    /// other tabs of its place, or closes when it is alone there) or in GRAPH, brought to the front.
    pub(in crate::app) fn set_graph_float(&mut self, float: bool) {
        self.settings.graph_float = float;
        if !float {
            self.show_pane(Pane::Graph);
        } else if dock::has(&self.dock, Pane::Graph) && !dock::put_graph_behind(&mut self.dock) {
            self.hide_pane(Pane::Graph);
        }
    }

    /// The graph is in one place: it floats only while GRAPH is not in front.
    pub(in crate::app) fn graph_floats(&self) -> bool {
        self.settings.graph_float && !dock::graph_in_front(&self.dock)
    }

    /// Side toggle (menu bar buttons, Ctrl+B / Ctrl+J / Ctrl+Alt+B): hide everything docked on
    /// that side of the 3D views, or bring it back. The active view keeps the keyboard.
    pub(in crate::app) fn toggle_side(&mut self, side: Side) {
        self.remember_app_source("layout", self.action_source());
        let nothing = !dock::side_open(&self.dock, self.dock_area, side) && self.hidden.is_empty(side);
        // Only closed panels of that side: they come back where they were closed.
        let closed: Vec<Pane> = self.settings.panel_places.iter().filter(|_| nothing).flat_map(|p| p.closed_on(side))
            .filter(|p| dock::brings(&self.dock, &self.hidden, side).contains(p)).collect();
        for pane in &closed { self.show_pane(*pane); }
        if closed.is_empty() { dock::toggle_side(&mut self.dock, &mut self.hidden, self.dock_area, side); }
        self.activate(self.active);
    }
}
