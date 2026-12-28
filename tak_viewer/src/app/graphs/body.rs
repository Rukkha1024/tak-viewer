//! Center of mass and joint angle values for the views, and choosing a static file.
use crate::app::*;

impl TakViewerApp {
    /// What the body values of a view are computed from: its data and the Skeleton shown in Labeling.
    fn body_input<'a>(view: &'a View, marker_ui: &marker_edit::MarkerUi) -> Option<(&'a std::sync::Arc<tak_core::view_data::ViewData>, Option<tak_core::tak::Uid>)> {
        let data = view.data.as_ref()?;
        if data.is_first_pose() || data.is_preview() {
            return None;
        }
        Some((data, (data.take.assets.len() > 1).then(|| marker_ui.labeling.shown_asset()).flatten()))
    }

    fn com_input<'a>(view: &'a View, marker_ui: &marker_edit::MarkerUi) -> Option<crate::model::body::com::Input<'a>> {
        let (data, selected) = Self::body_input(view, marker_ui)?;
        Some(crate::model::body::com::Input { file: view.file_id, data, selected })
    }

    pub(in crate::app) fn angle_input<'a>(view: &'a View, marker_ui: &marker_edit::MarkerUi, bars: bool) -> Option<crate::model::body::angles::Input<'a>> {
        let (data, selected) = Self::body_input(view, marker_ui)?;
        let selected = if bars && data.take.assets.len() > 1 {
            match view.chosen_skeleton() {
                Some(name) => crate::model::activity::skeleton(&data.take, name).ok(),
                None => selected,
            }
        } else { selected };
        Some(crate::model::body::angles::Input { bars, file: view.file_id, data, selected, remote: view.remote.is_some() })
    }

    /// The 3D ball of this view needs a result.
    fn com_ball_wanted(scene: &SceneOptions, view: &View) -> bool {
        scene.center_of_mass && (view.shown[0] || !view.has_overlays())
    }

    /// One COM result for the ball and the GRAPH cell of a view, and its joint angles. What is not
    /// on screen is not computed.
    pub(in crate::app) fn update_body_values(&mut self, ctx: &egui::Context) {
        let ball_on = self.settings.scene.center_of_mass;
        let com_on = ball_on || self.views.iter().any(|view| view.graph.com_shown);
        let angles_on = self.views.iter().any(|view| view.graph.angles_shown);
        let display = &self.settings.scene.anatomy_display;
        let activity = self.settings.scene.anatomy && (display.joint_bars || display.emg_colors);
        let shown = if (com_on || angles_on || activity) && !ctx.input(|input| input.viewport().minimized.unwrap_or(false)) {
            dock::shown_tabs(&self.dock)
        } else {
            Vec::new()
        };
        let in_3d = |slot: usize| shown.contains(&Pane::View(slot as u8));
        let painted = |slot: usize| self.marker_ui[slot].pattern_painted_file == Some(self.views[slot].file_id);
        // The markers of a view on screen come first for a cell too.
        let cell_due = |slot: usize| !shown.is_empty() && (painted(slot) || !in_3d(slot) || !self.views[slot].shown[0]);
        // An edit on its way: its own data comes in a moment.
        let current = |slot: usize, data: &tak_core::view_data::ViewData| self.views[slot].edit_refresh.is_none_or(|revision| data.edit_revision == Some(revision));
        let com = std::array::from_fn(|slot| {
            let view = &self.views[slot];
            let ball = in_3d(slot) && painted(slot) && Self::com_ball_wanted(&self.settings.scene, view);
            (ball || view.graph.com_shown && cell_due(slot)).then(|| Self::com_input(view, &self.marker_ui[slot])).flatten()
                .filter(|input| current(slot, input.data))
        });
        let slot = self.active;
        let visible = activity && in_3d(slot) && painted(slot)
            && (self.views[slot].shown[0] || !self.views[slot].has_overlays());
        let angles = std::array::from_fn(|slot| {
            let view = &self.views[slot];
            let bars = slot == self.active && visible && display.joint_bars;
            (bars || view.graph.angles_shown && cell_due(slot)).then(|| Self::angle_input(view, &self.marker_ui[slot], bars)).flatten()
                .filter(|input| current(slot, input.data))
        });
        self.com.update(ctx, com_on, com);
        self.angles.update(ctx, angles, display.joint_scale == 0 && display.replay_step.is_none());
        let view = &mut self.views[slot];
        let explicit = crate::anatomy::driver::emg_map();
        let data = view.data.as_ref().filter(|d| visible && display.emg_colors && !d.is_preview() && !d.is_first_pose());
        if self.anatomy.signals.update(ctx, data.map(|d| (view.file_id, d)), &self.settings.emg_bindings,
            explicit, view.emg_failure.as_deref()) && !view.emg_requested {
            view.graph.request_emg = true;
            ctx.request_repaint();
        }
        if self.no_persist && explicit.is_some() {
            if let Some(data) = data {
                self.settings.emg_bindings = self.anatomy.signals.display_bindings(data);
            }
        }
    }

    pub(in crate::app) fn body_waiting_for(&self, slot: usize) -> bool {
        let (view, ui) = (&self.views[slot], &self.marker_ui[slot]);
        let late = |data: &tak_core::view_data::ViewData| view.edit_refresh.is_some_and(|revision| data.edit_revision != Some(revision));
        let com = Self::com_ball_wanted(&self.settings.scene, view) || view.graph.com_shown;
        let body = slot == self.active && self.settings.scene.anatomy
            && (view.shown[0] || !view.has_overlays()) && ui.pattern_painted_file == Some(view.file_id)
            && dock::shown_tabs(&self.dock).contains(&Pane::View(slot as u8));
        let bars = body && self.settings.scene.anatomy_display.joint_bars;
        com && Self::com_input(view, ui).is_some_and(|input| late(input.data) || !self.com.ready(slot, &input))
            || (bars || view.graph.angles_shown) && Self::angle_input(view, ui, bars).is_some_and(|input| late(input.data) || !self.angles.ready(slot, &input))
            || body && self.settings.scene.anatomy_display.emg_colors && self.anatomy.signals.pending
    }

    /// A body value on screen is still being computed.
    pub(crate) fn body_waiting(&self) -> bool {
        let graph = &self.views[self.active].graph;
        dock::shown_tabs(&self.dock).iter().any(|pane| matches!(pane, Pane::View(slot) if self.body_waiting_for(usize::from(*slot))))
            || (graph.com_shown || graph.angles_shown) && self.body_waiting_for(self.active)
    }

    /// `Pick Static…` of a joint-angle cell.
    pub(super) fn pick_static(&mut self, slot: usize) {
        let Some(take) = self.views[slot].data.as_ref().map(|data| data.take.path.clone()) else { return };
        let mut dialog = rfd::FileDialog::new();
        for (name, exts) in crate::app::files::open::STATIC_FILTERS {
            dialog = dialog.add_filter(name, exts);
        }
        if let Some(folder) = take.parent().filter(|_| self.views[slot].remote.is_none()) {
            dialog = dialog.set_directory(folder);
        }
        if let Some(still) = self.ask_for_static(dialog) {
            self.choose_body_static(slot, still);
        }
    }

    #[cfg(not(test))]
    fn ask_for_static(&mut self, dialog: rfd::FileDialog) -> Option<PathBuf> {
        dialog.pick_file()
    }

    /// No system dialog in a test.
    #[cfg(test)]
    fn ask_for_static(&mut self, _dialog: rfd::FileDialog) -> Option<PathBuf> {
        self.test_static_answer.take()
    }
}
