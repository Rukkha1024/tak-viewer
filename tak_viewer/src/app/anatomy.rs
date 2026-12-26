use super::*;
use crate::anatomy::{driver, panel};

impl TakViewerApp {
    pub(super) fn update_anatomy(&mut self, ctx: &egui::Context) {
        if !self.settings.scene.anatomy {
            if let Some(mut driver) = self.anatomy_driver.take() {
                driver.cancel();
                views::drop_later(Some(driver));
                for view in &mut self.views {
                    views::drop_later(view.anatomy.take());
                    view.graph.joint_focus = None;
                }
                self.set_anatomy_joint_focus(None);
            }
            self.anatomy_panel.pick = None;
            return;
        }
        let active = self.active;
        let file_id = self.views[active].file_id;
        if self.anatomy_panel.file_id != Some(file_id) {
            self.anatomy_panel = panel::Panel::default();
            self.anatomy_panel.file_id = Some(file_id);
            self.anatomy_panel.search = driver::search().unwrap_or_default().to_owned();
            let focus = self.views[active].graph.joint_focus.map(panel::JointFocus::from_graph).or_else(driver::joint);
            if let Some(focus) = &focus {
                self.views[active].graph.joint_focus = focus.graph_joint();
            }
            self.set_anatomy_joint_focus(focus);
            self.anatomy_cli_pick = driver::pick().map(str::to_owned);
        }
        let graph_focus = self.views[active].graph.joint_focus;
        if self.anatomy_panel.joint.as_ref().and_then(panel::JointFocus::graph_joint) != graph_focus {
            self.set_anatomy_joint_focus(graph_focus.map(panel::JointFocus::from_graph));
        }
        for (slot, view) in self.views.iter_mut().enumerate() {
            if slot != active { views::drop_later(view.anatomy.take()); }
        }
        let open = self.views.each_ref().map(|view| view.file_id);
        let driver = self.anatomy_driver.get_or_insert_with(Default::default);
        driver.retain_takes(&open);
        let Some(data) = self.views[active].data.as_ref() else { return };
        let lookup = self.angles.static_lookup(&data.take, self.views[active].remote.is_some());
        driver.update(&mut self.views[active], ctx, lookup, self.settings.scene.anatomy_display.gap_lines);
        let Some(scene) = &mut self.views[active].anatomy else { return };
        if scene.decoration.is_none() && self.anatomy_cli_expand {
            if let Some(name) = driver::expand() {
                self.anatomy_panel.expand_named(&scene.renderer.catalog, name);
            }
            self.anatomy_cli_expand = false;
        }
        if let Some(ids) = self.anatomy_cli_hide.take() {
            self.settings.scene.anatomy_display.hide_ids(&scene.renderer.catalog, ids);
        }
        if let Some(id) = self.anatomy_cli_pick.take() {
            let catalog = &scene.renderer.catalog;
            if let Some(pick) = catalog.index(&id).and_then(|index| catalog.structure_pick(index)) {
                self.anatomy_panel.reveal(&scene.renderer.catalog, pick);
            }
        }
        let key = (self.settings.scene.anatomy_display.clone(), self.anatomy_panel.pick, self.anatomy_panel.joint.clone());
        if scene.decoration.as_ref() != Some(&key) {
            scene.frame = panel::decorate(&scene.renderer, &scene.original, &key.0, key.1, key.2.as_ref());
            scene.pick_name = key.1.and_then(|pick| scene.renderer.catalog.rows.get(pick.row)).map(|row| row.name.clone());
            scene.decoration = Some(key);
            ctx.request_repaint();
        }
    }

    pub(super) fn anatomy_tab(&mut self, ui: &mut egui::Ui) {
        let v = &self.views[self.active];
        let scene = v.anatomy.as_ref().filter(|a| a.file_id == v.file_id);
        let error = self.anatomy_driver.as_ref().and_then(|d| d.error.as_deref());
        let notes = self.anatomy_driver.as_ref().and_then(|d| d.notes_for(v));
        let before = (self.settings.scene.anatomy, self.settings.scene.anatomy_display.clone(), self.anatomy_panel.pick);
        if self.anatomy_panel.show(ui, &mut self.settings.scene.anatomy, &mut self.settings.scene.anatomy_display,
            scene, error, notes, v.data.is_some()) {
            let file = rfd::FileDialog::new().add_filter("Take", &["tak", "takm"]).pick_file();
            if let Some(path) = file {
                self.choose_body_static(self.active, path);
                ui.ctx().request_repaint();
            }
        }
        if before != (self.settings.scene.anatomy, self.settings.scene.anatomy_display.clone(), self.anatomy_panel.pick) {
            ui.ctx().request_repaint();
        }
    }

    /// The graph and anatomy must use the same chosen standing recording.
    pub(super) fn choose_body_static(&mut self, slot: usize, path: PathBuf) {
        let Some(data) = &self.views[slot].data else { return; };
        self.angles.choose_static(&data.take.path, path);
        if slot == self.active && self.settings.scene.anatomy {
            if let Some(mut driver) = self.anatomy_driver.take() {
                driver.cancel();
                views::drop_later(Some(driver));
            }
            views::drop_later(self.views[slot].anatomy.take());
            self.anatomy_panel.pick = None;
        }
    }

    /// Connection point for Biomech joint selection. Pass atlas joint names for the
    /// reference and moving segments, or None when joint selection is cleared.
    pub(super) fn set_anatomy_joint_focus(&mut self, focus: Option<panel::JointFocus>) {
        self.anatomy_panel.joint = focus;
    }

    pub(super) fn anatomy_about(&mut self, ctx: &egui::Context) {
        let mut open = self.show_anatomy_about;
        let mut close = false;
        egui::Window::new("About TAK Viewer").open(&mut open).collapsible(false)
            .default_pos(ctx.screen_rect().center()).pivot(egui::Align2::CENTER_CENTER)
            .constrain_to(self.dock_area.shrink(8.))
            .default_width(720.).show(ctx, |ui| {
                ui.label(format!("TAK Viewer v{}", crate::platform::version::VERSION));
                ui.add_space(8.);
                ui.label(RichText::new("Third-party assets").color(theme::ACCENT));
                ui.separator();
                egui::Grid::new("anatomy_credits").num_columns(2).spacing([12., 8.]).show(ui, |ui| {
                    ui.label("Body model");
                    ui.label("human-muscle-rig 1.1.0 · muscles, bones, tendons and fasciae, head");
                    ui.end_row();
                    ui.label("Credit");
                    ui.add(egui::Label::new(tak_core::anatomy::ATTRIBUTION).wrap());
                    ui.end_row();
                    ui.label("Changes");
                    ui.label("Resized per segment and posed to motion capture.");
                    ui.end_row();
                    ui.label("License");
                    ui.hyperlink_to("CC BY 4.0", "https://creativecommons.org/licenses/by/4.0/");
                    ui.end_row();
                });
                ui.separator();
                ui.label(RichText::new("A general body shape fitted to this take. These are not this person's own muscles or bones.").weak());
                ui.horizontal(|ui| {
                    close = ui.button("Close").clicked();
                    if ui.button("Copy Credit").clicked() {
                        ui.ctx().output_mut(|out| out.copied_text = tak_core::anatomy::ATTRIBUTION.to_owned());
                    }
                });
            });
        self.show_anatomy_about = open && !close;
    }
}
