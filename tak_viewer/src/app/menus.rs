//! Menu bar with the side toggles, and the status bar.
use super::*;
use super::comment::SAVED_NOTE_S;

/// Height of the status bar at the bottom of the window.
const STATUS_H: f32 = 22.0;
/// Kept free for the version text at its right end.
const VERSION_ROOM: f32 = 130.0;

/// The note after a delete, undo or redo stays this long in the status bar (seconds).
pub(super) const CHANGE_NOTE_S: f64 = 4.0;

/// The side toggles in screen order, with their menu text.
const SIDE_TOGGLES: [(Side, &str); 3] =
    [(Side::Left, "Left Panels (Ctrl+B)"), (Side::Bottom, "Bottom Panels (Ctrl+J)"), (Side::Right, "Right Panels (Ctrl+Alt+B)")];

/// Toggle button of one side (VS Code layout control): a small window outline whose left /
/// bottom / right part is filled while panes are docked on that side.
fn side_toggle(ui: &mut egui::Ui, side: Side, on: bool) -> egui::Response {
    use egui::{pos2, Rect, Stroke};
    let (r, resp) = ui.allocate_exact_size(egui::vec2(26.0, 20.0), egui::Sense::click());
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(r, 3.0, egui::Color32::from_white_alpha(28));
    }
    let b = Rect::from_center_size(r.center(), egui::vec2(15.0, 12.0));
    let color = if on { theme::TAB_TEXT_ACTIVE } else { theme::TAB_TEXT_DIM };
    let part = match side {
        Side::Left => Rect::from_min_max(b.min, pos2(b.left() + 5.0, b.bottom())),
        Side::Right => Rect::from_min_max(pos2(b.right() - 5.0, b.top()), b.max),
        Side::Bottom => Rect::from_min_max(pos2(b.left(), b.bottom() - 4.5), b.max),
    };
    if on {
        p.rect_filled(part, 1.0, color);
    } else {
        let edge = match side {
            Side::Left => [part.right_top(), part.right_bottom()],
            Side::Right => [part.left_top(), part.left_bottom()],
            Side::Bottom => [part.left_top(), part.right_top()],
        };
        p.line_segment(edge, Stroke::new(1.0_f32, color));
    }
    p.rect_stroke(b, 1.5, Stroke::new(1.0_f32, color));
    resp
}

impl TakViewerApp {
    pub(super) fn update_preview(&self) -> Option<crate::platform::update::Preview> {
        self.auto.as_ref().and_then(|shot| shot.output.update_preview)
    }

    pub(super) fn menu_bar(&mut self, ctx: &egui::Context) {
        let frame = egui::Frame::side_top_panel(&ctx.style()).fill(theme::MENU_BG);
        egui::TopBottomPanel::top("menu").frame(frame).show(ctx, |ui| {
            if self.dirty_prompt.is_some() { ui.disable(); }
            egui::menu::bar(ui, |ui| {
                ui.menu_button("File", |ui| {
                    let command = |mac, other| if cfg!(target_os = "macos") { mac } else { other };
                    if ui.button(command("Open File… (Cmd+O)", "Open File… (Ctrl+O)")).clicked() {
                        self.log_menu("File", "Open File…");
                        ui.close_menu();
                        self.pick_file(ctx, false);
                    }
                    if ui
                        .button(format!("Open Beside… (Max {MAX_VIEWS})"))
                        .on_hover_text("Ctrl+Enter in Explorer opens beside. Ctrl+click only picks files.")
                        .clicked()
                    {
                        ui.close_menu();
                        self.log_menu("File", "Open Beside…");
                        self.pick_file(ctx, true);
                    }
                    if ui
                        .add_enabled(!self.workspace.is_full(), egui::Button::new(format!("{} · Max {MAX_ROOTS}", command("Add Folder… (Cmd+Shift+O)", "Add Folder… (Ctrl+Shift+O)"))))
                        .on_disabled_hover_text(format!("저장 폴더 {MAX_ROOTS}개가 다 찼어요. Explorer에서 ✕로 하나 빼세요."))
                        .clicked()
                    {
                        ui.close_menu();
                        self.log_menu("File", "Add Folder…");
                        self.pick_folder();
                    }
                    if ui.button(command("Open by Path… (Cmd+L)", "Open by Path… (Ctrl+L)")).clicked() {
                        self.log_menu("File", "Open by Path…");
                        ui.close_menu();
                        self.open_path_dialog();
                    }
                    if ui.add_enabled(self.view().data.is_some(), egui::Button::new(command("Save (Cmd+S)", "Save (Ctrl+S)"))).clicked() {
                        self.log_menu("File", "Save");
                        ui.close_menu();
                        self.save_markers(ctx, self.active, false, false);
                    }
                    if ui.add_enabled(self.view().data.is_some(), egui::Button::new("Save As…")).clicked() {
                        self.log_menu("File", "Save As…");
                        ui.close_menu();
                        self.save_markers(ctx, self.active, true, false);
                    }
                    // `.takm` step ③: the active view's TAK as `.takm` (dim, with the reason).
                    if !self.current_path().is_some_and(tak_core::c3d::command::is_c3d) {
                        let takm = self.takm_allowed(self.current_path());
                        if ui.add_enabled(takm.is_ok(), egui::Button::new("Save as .takm")).clicked() {
                            self.log_menu("File", "Save as .takm");
                            ui.close_menu();
                            if let Ok(t) = takm.clone() {
                                self.save_takm(ctx, t);
                            }
                        }
                        if let Err(why) = &takm {
                            self.log_notice("File menu", Some(why));
                            ui.label(RichText::new(why).size(11.5).color(theme::TEXT_DIM));
                        }
                    }
                    let file = self.view().path().filter(|_| self.view().data.is_some() && self.view().remote.is_none()).map(Path::to_path_buf);
                    if ui.add_enabled(file.is_some(), egui::Button::new("Export to C3D…")).clicked() {
                        self.log_menu("File", "Export to C3D…");
                        ui.close_menu();
                        self.open_c3d_export(ctx, file.into_iter().collect());
                    }
                    ui.separator();
                    ui.menu_button("Recent Folders", |ui| {
                        if self.settings.recent_workspaces.is_empty() {
                            ui.label("None");
                        }
                        for r in self.settings.recent_workspaces.clone() {
                            if ui.button(&r).on_hover_text("Add to Workspace").clicked() {
                                self.log_menu("File → Recent Folders", &r);
                                ui.close_menu();
                                self.open_workspace(PathBuf::from(r));
                            }
                        }
                    });
                    ui.menu_button("Recent Files", |ui| {
                        if self.settings.recent.is_empty() {
                            ui.label("None");
                        }
                        for r in self.settings.recent.clone() {
                            if ui.button(&r).clicked() {
                                self.log_menu("File → Recent Files", &r);
                                ui.close_menu();
                                self.open(ctx, PathBuf::from(r));
                            }
                        }
                    });
                    if ui
                        .add_enabled(self.view().data.is_some() && self.capture.is_none(), egui::Button::new(command("Save Captures (Cmd+Shift+S)", "Save Captures (Ctrl+Shift+S)")))
                        .on_hover_text("Save images to experiments/tak_captures/.")
                        .clicked()
                    {
                        ui.close_menu();
                        self.log_menu("File", "Save Captures");
                        self.start_menu_capture();
                    }
                    if let Some(p) = self.current_path().and_then(workspace::to_wsl_path) {
                        if ui.button("Copy WSL Path").on_hover_text(&p).clicked() {
                            self.log_menu("File", "Copy WSL Path");
                            ui.close_menu();
                            ctx.output_mut(|o| o.copied_text = p);
                        }
                    }
                    ui.separator();
                    if ui.button("Exit").clicked() {
                        self.log_menu("File", "Exit");
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });
                let view_menu = ui.menu_button("View", |ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    let mut recording = self.action_log.elapsed().is_some();
                    if ui.checkbox(&mut recording, action_log_writer::LABEL).changed() {
                        self.toggle_action_log(ctx);
                    }
                    ui.separator();
                    ui.label(RichText::new("Panel Groups").color(theme::TEXT_DIM));
                    for (side, label) in SIDE_TOGGLES {
                        let mut on = dock::side_open(&self.dock, self.dock_area, side);
                        if ui.checkbox(&mut on, label).changed() {
                            self.log_menu("View", label);
                            self.toggle_side(side);
                        }
                    }
                    ui.separator();
                    ui.label(RichText::new("Layout").color(theme::TEXT_DIM));
                    let mut float = self.graph_floats();
                    if ui.checkbox(&mut float, "Float Graph").on_hover_text("Turn off to use the Graph panel.").changed() {
                        self.log_menu("View", "Float Graph");
                        self.set_graph_float(float);
                    }
                    if ui.button("Reset Layout").clicked() {
                        self.log_menu("View", "Reset Layout");
                        ui.close_menu();
                        self.settings.reset_panels(&mut self.dock, &mut self.hidden);
                        self.settings.graph_float = true;
                        self.activate(self.active);
                    }
                    ui.separator();
                    ui.label(RichText::new("3D View").color(theme::TEXT_DIM));
                    self.camera_menu(ui);
                    let s = &mut self.settings.scene;
                    ui.checkbox(&mut s.grid, "Floor Grid");
                    ui.checkbox(&mut s.axes, "Origin Axes");
                    ui.checkbox(&mut s.names, "Marker Names (L)");
                    ui.checkbox(&mut s.unlabeled, "Unlabeled Markers");
                    ui.checkbox(&mut s.sticks, "Marker Sticks");
                    ui.add_enabled_ui(s.sticks, |ui| ui.checkbox(&mut s.standard_sticks, "  Use Standard Sticks"));
                    ui.checkbox(&mut s.plates, "Force plate");
                    ui.checkbox(&mut s.asset_names, "Asset Names");
                    ui.checkbox(&mut s.history, "Marker Trails (250 Frames)");
                    ui.checkbox(&mut s.measurements, "Distance / Angle");
                    ui.checkbox(&mut s.marker_colors, "Marker Colors");
                    if ui.checkbox(&mut s.center_of_mass, "Center of Mass (COM)").changed() {
                        ui.ctx().request_repaint();
                    }
                    ui.checkbox(&mut s.anatomy, "Anatomy");
                    ui.separator();
                    if ui.button("Fit View (Shift+F)").clicked() {
                        self.log_menu("View", "Fit View (Shift+F)");
                        ui.close_menu();
                        self.fit_all();
                    }
                    ui.separator();
                    if ui.button("Settings…").clicked() {
                        self.log_menu("View", "Settings…");
                        ui.close_menu();
                        self.hotkey_window.close();
                        self.show_settings = true;
                    }
                });
                if self.no_persist && crate::anatomy::driver::view_menu_open() {
                    let mut bar = egui::menu::BarState::load(ui.ctx(), ui.id());
                    if bar.as_ref().is_none_or(|root| root.id != view_menu.response.id) {
                        let position = view_menu.response.rect.left_bottom() + egui::vec2(0., ui.spacing().menu_spacing);
                        **bar = Some(egui::menu::MenuRoot::new(position, view_menu.response.id));
                        bar.store(ui.ctx(), ui.id());
                        ui.ctx().request_repaint();
                    }
                }
                let update_preview = self.update_preview();
                let menu = crate::platform::update::help_menu(ui, !self.no_persist, update_preview);
                if menu.controls { self.log_menu("Help", "Controls"); self.show_help = true; }
                if menu.check { self.log_menu("Help", "Check for Updates"); self.updater.open(ctx); }
                if menu.about { self.show_anatomy_about = true; }
                self.panel_bar(ui);
                // Side toggles at the right end (VS Code layout controls): left, bottom, right.
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(4.0);
                    for (side, label) in SIDE_TOGGLES.into_iter().rev() {
                        let on = dock::side_open(&self.dock, self.dock_area, side);
                        let tip = format!("{label}\n{}", if on { "Click to hide." } else { "Click to show." });
                        if side_toggle(ui, side, on).on_hover_text(tip).clicked() && self.capture.is_none() {
                            self.toggle_side(side);
                        }
                    }
                });
            });
        });
    }

    /// Bottom line of the window (VS Code status bar): the active view's file, its Progress,
    /// frame rate, the unit note and the read warnings.
    pub(super) fn status_bar(&mut self, ctx: &egui::Context) {
        self.pending_graph_refusal = None;
        let now = ctx.input(|i| i.time);
        let frame = egui::Frame::none().fill(theme::STATUS_BG).inner_margin(egui::Margin::symmetric(10.0, 0.0));
        let mut show_warnings = false;
        let mut open_comments = false;
        let footer = egui::TopBottomPanel::bottom("status").exact_height(STATUS_H).frame(frame).show(ctx, |ui| {
            if self.dirty_prompt.is_some() { ui.disable(); }
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                let text = |s: String| RichText::new(s).size(12.0).color(theme::STATUS_TEXT);
                if let Some((note, since)) = &self.action_log.note {
                    const NOTE_S: f64 = 12.0;
                    if now - since < NOTE_S {
                        ui.label(text(note.clone()).strong()).on_hover_text(note);
                        ctx.request_repaint_after(Duration::from_secs_f64(NOTE_S - (now - since) + 0.05));
                    }
                }
                if self.updater.updating(self.update_preview()) {
                    ui.label(text("Updating…".into()).strong());
                }
                if !self.ssh_status(ui) {
                match &self.views[self.active].data {
                    Some(d) => {
                        let open = self.open_views();
                        ui.label(text(self.view_label(self.active, &open).unwrap_or_else(|| d.file_name())).strong());
                        if let Some(state) = self.view().take_progress() {
                            ui.label(text(state.label().into_owned()));
                        }
                        ui.label(text(format!("{} Hz", tak_core::summary::rate_text(d.take.frame_rate))));
                        if (d.unit_scale - 1.0).abs() > f32::EPSILON {
                            ui.label(text("Scale: mm to m".to_owned()));
                        }
                        if !d.take.warnings.is_empty() {
                            let warn = egui::Label::new(text(format!("⚠ Warnings {}", d.take.warnings.len())).strong()).sense(egui::Sense::click());
                            if ui.add(warn).on_hover_text("Show read warnings").on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                show_warnings = true;
                            }
                        }
                        // Comments of this file, and how saving them went.
                        if let Some((s, tip, warn)) = self.comment_status(self.active, now) {
                            let label = if warn { text(format!("⚠ {s}")).strong() } else { text(s) };
                            let item = ui.add(egui::Label::new(label).sense(egui::Sense::click())).on_hover_text(format!("{tip}\nClick to show Comments.")).on_hover_cursor(egui::CursorIcon::PointingHand);
                            if item.clicked() {
                                open_comments = true;
                            }
                        }
                        if let Some(t) = self.views[self.active].comments.saved_at {
                            if now - t < SAVED_NOTE_S {
                                ctx.request_repaint_after(Duration::from_secs_f64(SAVED_NOTE_S - (now - t) + 0.05));
                            }
                        }
                    }
                    None => {
                        ui.label(text("Open a take to see its details.".to_owned()));
                    }
                }
                }
                if let Some((note, t)) = &self.history.note {
                    if now - t < CHANGE_NOTE_S {
                        ui.label(text(note.clone()));
                        ctx.request_repaint_after(Duration::from_secs_f64(CHANGE_NOTE_S - (now - t) + 0.05));
                    }
                }
                if let Some(status) = self.view().preview_status() {
                    ui.label(text(status.to_owned()).strong());
                }
                if let Some((note, t)) = &self.ssh_note {
                    if now - t < 8.0 && self.view().remote_warning.as_ref() != Some(note) {
                        ui.label(text(note.clone()).strong());
                        ctx.request_repaint_after(Duration::from_secs_f64(8.0 - (now - t) + 0.05));
                    }
                }
                // "`.takm`으로 저장" running, then its result; or why a TAK takes no Comment.
                if let Some(w) = self.takm_working().or_else(|| self.c3d_working()) {
                    ui.label(text(w).strong());
                } else if let Some((note, t)) = &self.takm_note {
                    if now - t < takm_save::NOTE_S {
                        // Ends before the version text. egui shows a cut line in full on hover.
                        let room = (ui.available_width() - VERSION_ROOM).max(80.0);
                        let line = ui.scope(|ui| {
                            ui.set_max_width(room);
                            ui.add(egui::Label::new(text(note.clone()).strong()).truncate())
                        }).inner;
                        if let Some((_, detail)) = self.note_detail.as_ref().filter(|(of, _)| of == note) {
                            line.on_hover_text(detail);
                        }
                        ctx.request_repaint_after(Duration::from_secs_f64(takm_save::NOTE_S - (now - t) + 0.05));
                    }
                }
                if let Some(status) = self.pattern_status() {
                    ui.label(text(status.to_owned()));
                }
                // Why a file could not be laid over a view (plan step 7), for a few seconds.
                if let Some((note, t)) = &self.overlay_note {
                    if now - t < overlay::NOTE_S {
                        ui.label(text(note.clone()).strong());
                        ctx.request_repaint_after(Duration::from_secs_f64(overlay::NOTE_S - (now - t) + 0.05));
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(text(format!("TAK Viewer v{}", crate::platform::version::VERSION)));
                });
            });
        });
        if let Some(regions) = &mut self.shot_regions {
            regions.record("footer", footer.response.rect);
        }
        open_comments |= ctx.data_mut(|d| d.remove_temp::<bool>(egui::Id::new("ssh_open_comments"))).unwrap_or(false);
        if open_comments {
            self.show_pane(Pane::Comments);
        }
        if show_warnings {
            self.show_warnings = true;
        }
    }
}
