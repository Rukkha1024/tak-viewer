use super::Lane;
use crate::model::action_source::Via;
use crate::ui::action_queue::{ui_action_from, widget_source};
use eframe::egui::{self, Ui};
use tak_core::tak::Uid;
use tak_core::view_data::ViewData;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ValueZoom([f64; MAX_LANES]);

/// Lanes of one graph: a force plate has six.
pub(crate) const MAX_LANES: usize = 6;

impl Default for ValueZoom {
    fn default() -> Self {
        Self([1.0; MAX_LANES])
    }
}

impl ValueZoom {
    pub(crate) fn restore(&mut self, scales: [f64; MAX_LANES]) {
        self.0 = scales.map(|s| s.clamp(1.0 / 64.0, 64.0));
    }

    pub(crate) fn drag(&mut self, lane: usize, dy: f32) {
        if let Some(scale) = self.0.get_mut(lane).filter(|_| dy.is_finite()) {
            *scale = (*scale * (f64::from(dy) * 0.012).exp()).clamp(1.0 / 64.0, 64.0);
        }
    }

    pub(crate) fn bounds(&self, lane: usize, (lo, hi): (f64, f64)) -> (f64, f64) {
        let scale = self.0.get(lane).copied().unwrap_or(1.0);
        if scale == 1.0 || !lo.is_finite() {
            return (lo, hi);
        }
        let center = lo.midpoint(hi);
        let half = ((hi - lo) * 0.5).max(1e-6) * scale;
        (center - half, center + half)
    }

    pub(crate) fn magnify(&mut self, by: f64) {
        self.0.fill(by.recip().clamp(1.0 / 64.0, 64.0));
    }

    pub(crate) fn is_auto(&self) -> bool {
        *self == Self::default()
    }

    /// One per lane, 1 = automatic. For the action log.
    pub(crate) fn scales(&self) -> [f64; MAX_LANES] {
        self.0
    }

    /// The same lines keep their zoom when a cell shows others. `from`, `to`: line of each lane.
    pub(crate) fn follow_lines(&mut self, from: &[usize], to: &[usize]) {
        let old = self.0;
        self.0 = std::array::from_fn(|lane| {
            let line = to.get(lane);
            line.and_then(|line| from.iter().position(|l| l == line)).and_then(|at| old.get(at).copied()).unwrap_or(1.0)
        });
    }
}

#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct LockedSelection {
    markers: Vec<(usize, Uid)>,
    total: usize,
}

impl LockedSelection {
    pub(crate) fn new(data: &ViewData, shown: &[usize], total: usize) -> Self {
        Self { markers: shown.iter().map(|&i| (i, data.markers[i].uid)).collect(), total }
    }

    /// The locked markers of this file as it is now, looked up by UID.
    pub(crate) fn now(&self, data: &ViewData) -> Vec<usize> {
        self.markers.iter().filter_map(|(_, uid)| data.markers.iter().position(|m| m.uid == *uid)).collect()
    }

    /// A retained lock can follow the same points into a freshly read document.
    pub(crate) fn rebound(&self, old: &ViewData, data: &ViewData) -> Option<Self> {
        use crate::model::views::MarkerIdentity;
        let keys: Vec<_> = self.now(old).into_iter().map(|i| MarkerIdentity::of(old, &old.markers[i])).collect();
        let shown = MarkerIdentity::resolve(data, &keys);
        (shown.len() == self.markers.len()).then(|| Self::new(data, &shown, self.total))
    }

    pub(crate) fn shown(
        &self, data: &std::sync::Arc<ViewData>, tracks: &mut super::tracks::State, ui: &Ui,
        file_id: usize,
    ) -> (Vec<usize>, usize) {
        let matches = |&(i, uid): &(usize, Uid)| data.markers.get(i).is_some_and(|m| m.uid == uid);
        if self.markers.iter().all(matches) {
            return (self.markers.iter().map(|&(i, _)| i).collect(), self.total);
        }
        tracks.prepare(data, file_id, ui);
        let order = tracks.order(data);
        let shown: Vec<_> = self.markers.iter().filter_map(|entry @ &(i, uid)| {
            if matches(entry) { Some(i) } else { order?.marker_by_uid.get(&uid).copied() }
        }).collect();
        let omitted = self.total - self.markers.len();
        let total = shown.len() + omitted;
        (shown, total)
    }
}

/// Of one view: its GRAPH cells that follow the selection stay on these markers.
#[derive(Default)]
pub(crate) struct State {
    pub(crate) lock: Option<LockedSelection>,
}

/// Keep sample storage and curve colors. The painter takes one primary lane and
/// further curve sets, each contributing at the same lane index.
pub(in crate::ui) fn combine(sets: impl IntoIterator<Item = Vec<Lane>>) -> impl Iterator<Item = Vec<Lane>> {
    sets.into_iter().flat_map(|lanes| {
        let mut lanes = lanes.into_iter();
        std::array::from_fn::<_, 3, _>(|_| lanes.next().into_iter().collect())
    })
}

pub(crate) fn fit_button(ui: &mut Ui, has_range: bool, via: Via) -> egui::Response {
    let response = ui.add_enabled(has_range, egui::Button::new("Zoom Fit").small())
        .on_hover_text("Fit yellow range (F) · Full take (Shift+F)");
    if response.clicked() {
        ui_action_from(ui.ctx(), widget_source(&response, via), "graph_time", "Zoom Fit", || serde_json::Value::Null);
    }
    response
}

pub(crate) fn auto_button(ui: &mut Ui, zoomed: bool, before: impl FnOnce() -> serde_json::Value, via: Via) -> egui::Response {
    let response = ui.add_enabled(zoomed, egui::Button::new("Auto Extents").small())
        .on_hover_text("Reset value zoom");
    if response.clicked() {
        ui_action_from(ui.ctx(), widget_source(&response, via), "graph_value", "Auto Extents", || serde_json::json!({"before": before()}));
    }
    response
}

pub(crate) fn lock_button(ui: &mut Ui, locked: bool, available: bool) -> egui::Response {
    ui.add_enabled(available || locked, egui::Button::new("Lock Selection").small().selected(locked))
        .on_hover_text("Pin graph markers · Click again to unpin")
}

#[cfg(test)]
mod tests;
