use super::*;
use crate::anatomy::{driver, panel};
use crate::model::action_source::{ActionSource, By, Via};

/// The Anatomy list in a recording, applied once the body is there.
pub(super) struct Recorded {
    pub(super) picks: Picks,
    /// Older recordings have none.
    pub(super) list: Option<panel::Listed>,
}

pub(super) enum Picks {
    Parts(Vec<usize>),
    /// Older recordings: one row of the list and one side or all of it.
    Row(usize, Option<usize>),
}

impl TakViewerApp {
    pub(super) fn update_anatomy(&mut self, ctx: &egui::Context) {
        if !self.settings.scene.anatomy { return self.take_body_away(); }
        let active = self.active;
        let file_id = self.views[active].file_id;
        if self.anatomy.panel.file_id != Some(file_id) {
            self.anatomy.panel = panel::Panel::default();
            self.anatomy.panel.file_id = Some(file_id);
            self.anatomy.panel.search = driver::search().unwrap_or_default().to_owned();
            let focus = self.views[active].graph.joint_focus.map(panel::JointFocus::from_graph).or_else(driver::joint);
            if let Some(focus) = &focus {
                self.views[active].graph.joint_focus = focus.graph_joint();
            }
            self.set_anatomy_joint_focus(focus);
            self.anatomy.cli_pick = driver::pick().map(str::to_owned);
        }
        let graph_focus = self.views[active].graph.joint_focus;
        if self.anatomy.panel.joint.as_ref().and_then(panel::JointFocus::graph_joint) != graph_focus {
            self.set_anatomy_joint_focus(graph_focus.map(panel::JointFocus::from_graph));
        }
        for (slot, view) in self.views.iter_mut().enumerate() {
            if slot != active { drop_later(view.anatomy.take()); }
        }
        let open = self.views.each_ref().map(|view| view.file_id);
        let driver = self.anatomy.driver.get_or_insert_with(Default::default);
        driver.retain_takes(&open);
        let Some(data) = self.views[active].data.as_ref() else { return };
        let lookup = self.angles.static_lookup(&data.take, self.views[active].remote.is_some());
        driver.update(&mut self.views[active], ctx, lookup, self.settings.scene.anatomy_display.gap_lines);
        let v = &self.views[active];
        let display = &self.settings.scene.anatomy_display;
        let Some(pose) = &v.anatomy else { return };
        let mut activity = if display.emg_colors && v.data.as_ref().is_some_and(|data|
            self.anatomy.signals.matches(v.file_id, data, &self.settings.emg_bindings)) {
            self.anatomy.signals.snapshot(pose.frame_index, &pose.renderer.model, &pose.renderer.catalog)
        } else { Default::default() };
        let mut step = display.replay_step.filter(|&value| value != 0);
        if display.joint_bars {
            if let Some(input) = Self::angle_input(v, &self.marker_ui[active], true) {
                if display.replay_step.is_none() {
                    step = self.angles.auto_step(active, &input);
                    if display.joint_scale == 0 && !self.angles.ready(active, &input) {
                        activity.pending = true;
                    }
                }
                match self.angles.speeds(active, &input, pose.frame_index) {
                    Some(Ok((generation, values, anchors))) => {
                        activity.generation.speeds = generation;
                        activity.speeds = values;
                        activity.anchors = anchors;
                    }
                    Some(Err(reason)) => {
                        step = None;
                        activity.error = Some(reason.into());
                    }
                    None => activity.pending = true,
                }
            }
        }
        let Some(scene) = &mut self.views[active].anatomy else { return };
        scene.activity = activity;
        scene.legs.set_auto_step(step);
        if !display.joint_bars { scene.legs.release(); }
        if scene.decoration.is_none() && self.anatomy.cli_expand {
            if let Some(name) = driver::expand() {
                self.anatomy.panel.expand_named(&scene.renderer.catalog, name);
            }
            self.anatomy.cli_expand = false;
        }
        if let Some(ids) = self.anatomy.cli_hide.take() {
            self.settings.scene.anatomy_display.hide_ids(&scene.renderer.catalog, ids);
        }
        if let Some(id) = self.anatomy.cli_pick.take() {
            // `take_args` refuses unknown names before any file opens.
            let _ = self.anatomy.panel.choose_ids(&scene.renderer.catalog, &id);
        }
        if let Some(recorded) = self.anatomy.recorded.take() {
            let catalog = &scene.renderer.catalog;
            self.anatomy.panel.chosen.only(match recorded.picks {
                Picks::Parts(parts) => parts,
                Picks::Row(row, side) => catalog.parts(row, side),
            });
            self.anatomy.panel.set_list(catalog, recorded.list);
        }
        let mut key = (self.settings.scene.anatomy_display.clone(), self.anatomy.panel.chosen.clone(),
            self.anatomy.panel.joint.clone(), scene.activity.generation);
        // Bars and speeds lie over the body. A new key would take the body away until its next picture.
        (key.0.joint_bars, key.3.speeds) = Default::default();
        (key.0.joint_scale, key.0.replay_step) = Default::default();
        if scene.decoration.as_ref() != Some(&key) {
            scene.frame = panel::decorate_activity(&scene.renderer, &scene.original, &key.0, &key.1,
                key.2.as_ref(), &scene.activity);
            scene.pick_name = scene.renderer.catalog.chosen_name(&key.1);
            scene.decoration = Some(key);
            ctx.request_repaint();
        }
    }

    /// After Show in 3D went off.
    pub(super) fn take_body_away(&mut self) {
        if let Some(mut driver) = self.anatomy.driver.take() {
            driver.cancel();
            drop_later(Some(driver));
            for view in &mut self.views {
                drop_later(view.anatomy.take());
                view.graph.joint_focus = None;
            }
            self.set_anatomy_joint_focus(None);
        }
        self.anatomy.panel.chosen = Default::default();
    }

    pub(super) fn anatomy_tab(&mut self, ui: &mut egui::Ui) {
        use crate::ui::action_queue::{text_source, ui_action_from, widget_source};
        use panel::PanelEvent;
        let rect = ui.max_rect();
        self.anatomy.panel_rect = Some(rect);
        let mut options = None;
        let mut choose = None;
        let mut clear_static = None;
        let mut channels = false;
        self.anatomy.panel.channels = self.emg_channels(ui.ctx());
        self.anatomy.panel.replay = self.anatomy.replay;
        self.anatomy.panel.bold = theme::title_family(ui.ctx());
        let v = &self.views[self.active];
        let scene = v.anatomy.as_ref().filter(|a| a.file_id == v.file_id);
        let error = self.anatomy.driver.as_ref().and_then(|d| d.error.as_deref());
        let picked = v.data.as_ref().and_then(|data| self.angles.picked_static(&data.take.path));
        let clearable = v.data.as_ref().is_some_and(|data| self.angles.can_clear_static(&data.take.path));
        let known = if v.data.is_some() { self.anatomy.driver.as_ref().and_then(|d| d.static_info(v)) } else { None };
        let (driver_path, differs): (Option<PathBuf>, bool) = known.map_or((None, false), |(path, differs)| (Some(path.to_path_buf()), differs));
        let manual = picked.is_some();
        let static_row = panel::StaticRow {
            path: picked.as_deref().cloned().or(driver_path),
            manual,
            differs: manual && differs,
            clear: manual && clearable,
        };
        let before = (self.settings.scene.anatomy, self.settings.scene.anatomy_display.clone(), self.anatomy.panel.chosen.clone());
        if self.anatomy.panel.show(ui, &mut self.settings.scene.anatomy, &mut self.settings.scene.anatomy_display,
            scene, error, v.data.is_some(), &static_row, |event, response| {
                let ctx = &response.ctx;
                match event {
                    PanelEvent::Channels => channels = true,
                    PanelEvent::Display => options = Some(widget_source(response, Via::Button)),
                    PanelEvent::Static => choose = Some(widget_source(response, Via::Button)),
                    PanelEvent::StaticAuto => clear_static = Some(widget_source(response, Via::Button)),
                    PanelEvent::Search { active } => {
                        let source = if response.clicked() { widget_source(response, Via::Button) } else { text_source(response) };
                        ui_action_from(ctx, source, "anatomy_search", "Applied anatomy search", || serde_json::json!({"active":active}));
                    }
                    PanelEvent::Expand { row, expanded } =>
                        ui_action_from(ctx, widget_source(response, Via::List), "anatomy_expand", "Changed anatomy list", ||
                            serde_json::json!({"row":row, "expanded":expanded})),
                    PanelEvent::Select { row, side, chosen } =>
                        ui_action_from(ctx, widget_source(response, Via::List), "anatomy_pick", "Picked anatomy part", ||
                            serde_json::json!({"row":row, "side":side, "enabled":chosen})),
                }
            }) {
            let local = self.views[self.active].remote.is_none();
            let folder = self.views[self.active].data.as_ref().filter(|_| local)
                .and_then(|data| data.take.path.parent())
                .filter(|folder| !folder.as_os_str().is_empty())
                .map(|folder| folder.to_path_buf());
            let mut dialog = rfd::FileDialog::new().add_filter("Take", &["tak", "takm"]);
            if let Some(folder) = folder { dialog = dialog.set_directory(folder); }
            let file = dialog.pick_file();
            if let Some(path) = file {
                self.with_source(choose.expect("static link clicked"), |app| app.choose_body_static(app.active, path));
                ui.ctx().request_repaint();
            }
        }
        if let Some(source) = clear_static {
            self.with_source(source, |app| app.clear_body_static(app.active));
            ui.ctx().request_repaint();
        }
        if channels { self.show_settings = true; }
        if let Some(source) = options { self.remember_app_source("options", source); }
        if before != (self.settings.scene.anatomy, self.settings.scene.anatomy_display.clone(), self.anatomy.panel.chosen.clone()) {
            ui.ctx().request_repaint();
        }
        if let Some(file) = egui::DragAndDrop::payload::<explorer::FileDrag>(ui.ctx()) {
            let hovered = ui.ctx().pointer_hover_pos().is_some_and(|p| rect.contains(p)
                && ui.ctx().layer_id_at(p).map_or(true, |layer| layer == ui.layer_id()));
            if hovered {
                ui.painter().rect_filled(rect, 0.0, theme::DROP_FILL);
                ui.painter().rect_stroke(rect.shrink(1.0), 0.0, egui::Stroke::new(1.5_f32, theme::ACTIVE_VIEW));
                if ui.input(|i| i.pointer.any_released()) {
                    self.drop_static(ui.ctx(), vec![file.0.clone()]);
                }
            }
        }
    }

    /// A take file dropped on the Anatomy panel picks the active take's static.
    pub(super) fn drop_static(&mut self, ctx: &egui::Context, paths: Vec<PathBuf>) {
        egui::DragAndDrop::clear_payload(ctx);
        ctx.request_repaint();
        let mut takes = paths.into_iter().filter(|p| crate::platform::desktop_drop::supported(p));
        let Some(path) = takes.next() else { return; };
        if self.views[self.active].data.is_none() {
            self.notice = Some("먼저 걷기 파일을 열어 주세요.".into());
            return;
        }
        if takes.next().is_some() {
            self.notice = Some("static은 파일 하나만 놓아 주세요.".into());
            return;
        }
        self.with_source(ActionSource::user(By::Mouse, Some(Via::FileDrop)), |app| {
            app.choose_body_static(app.active, path);
        });
    }

    /// The graph and anatomy must use the same chosen standing recording.
    pub(super) fn choose_body_static(&mut self, slot: usize, path: PathBuf) {
        let Some(data) = &self.views[slot].data else { return; };
        self.log_action("static_pick", "Picked a static", || serde_json::json!({
            "view": slot + 1, "file":action_queue::path_text(&data.take.path), "static":action_queue::path_text(&path),
        }));
        if !self.no_persist { self.settings.remember_static_pick(&data.take.path, &path); }
        self.angles.choose_static(&data.take.path, path);
        self.restart_body_model(slot);
    }

    /// Forgets a remembered static pick and searches again.
    pub(super) fn clear_body_static(&mut self, slot: usize) {
        let Some(data) = &self.views[slot].data else { return; };
        self.log_action("static_auto", "Cleared static pick", || serde_json::json!({
            "view": slot + 1, "file": action_queue::path_text(&data.take.path), "static": null,
        }));
        if !self.no_persist { self.settings.forget_static_pick(&data.take.path); }
        self.angles.clear_static(&data.take.path);
        self.restart_body_model(slot);
    }

    pub(super) fn restart_body_model(&mut self, slot: usize) {
        if slot == self.active && self.settings.scene.anatomy {
            if let Some(mut driver) = self.anatomy.driver.take() {
                driver.cancel();
                drop_later(Some(driver));
            }
            drop_later(self.views[slot].anatomy.take());
            self.anatomy.panel.chosen = Default::default();
        }
    }

    /// Connection point for Biomech joint selection. Pass atlas joint names for the
    /// reference and moving segments, or None when joint selection is cleared.
    pub(super) fn set_anatomy_joint_focus(&mut self, focus: Option<panel::JointFocus>) {
        self.anatomy.panel.joint = focus;
    }

    pub(super) fn anatomy_about(&mut self, ctx: &egui::Context) {
        let mut open = self.anatomy.show_about;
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
                    // Keep the URL separate from adjacent source paths in the executable.
                    static LICENSE: &std::ffi::CStr = c"https://creativecommons.org/licenses/by/4.0/";
                    ui.hyperlink_to("CC BY 4.0", LICENSE.to_str().unwrap());
                    ui.end_row();
                });
                ui.separator();
                ui.label(RichText::new("A general body shape fitted to this take. These are not this person's own muscles or bones.").weak());
                ui.horizontal(|ui| {
                    let done = ui.button("Close");
                    close = done.clicked();
                    if close {
                        crate::ui::action_queue::ui_action_from(ui.ctx(), crate::ui::action_queue::widget_source(&done, crate::model::action_source::Via::Button),
                            "window_close", "Close About", || serde_json::Value::Null);
                    }
                    let copy = ui.button("Copy Credit");
                    if copy.clicked() {
                        crate::ui::action_queue::ui_action_from(ui.ctx(), crate::ui::action_queue::widget_source(&copy, crate::model::action_source::Via::Button),
                            "copy_credit", "Copy Credit", || serde_json::Value::Null);
                        ui.ctx().output_mut(|out| out.copied_text = tak_core::anatomy::ATTRIBUTION.to_owned());
                    }
                });
            });
        if !open { self.log_box_close(ctx, "About"); }
        self.anatomy.show_about = open && !close;
    }
}
