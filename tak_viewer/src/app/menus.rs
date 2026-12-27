//! Menu bar with the side toggles, and the status bar.
use super::*;
use crate::model::action_source::Via;
use crate::ui::action_queue::widget_source;
use super::comment::SAVED_NOTE_S;

/// Height of the status bar at the bottom of the window.
const STATUS_H: f32 = 22.0;

/// One text left of the recordings in the status bar.
struct Left { item: &'static str, text: String, strong: bool, room: f32, cut: bool }

/// Make the texts fit while the recordings keep their place. New texts wait, the state of Comments
/// goes before their number, then the texts from the left end in `…`.
fn shorten(left: &mut Vec<Left>, space: f32, comments: &str, wide: &dyn Fn(&str) -> f32) {
    let over = |left: &[Left]| left.iter().map(|l| l.room + 16.0).sum::<f32>() - space;
    if over(left) > 0.5 { left.retain(|l| l.item != "update"); }
    if over(left) > 0.5 {
        if let Some(l) = left.iter_mut().find(|l| l.item == "comments" && l.text.len() > comments.len()) {
            l.text = if l.strong { format!("⚠ {comments}") } else { comments.to_owned() };
            l.room = wide(&l.text);
        }
    }
    for n in 0..left.len() {
        let more = over(left);
        if more <= 0.5 { return; }
        let less = more.min(left[n].room - 30.0);
        if less > 0.0 { left[n].room -= less; left[n].cut = true; }
    }
    while over(left) > 0.5 { left.pop(); }
}
/// Most that a note keeps free by taking the place of the file name and numbers.
const NOTE_ROOM: f32 = 240.0;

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
    pub(super) fn reset_panel_layout(&mut self) {
        self.settings.reset_panels(&mut self.dock, &mut self.hidden);
        self.settings.graph_float = true;
        self.activate(self.active);
    }
    pub(super) fn update_preview(&self) -> Option<crate::platform::update::Preview> {
        self.auto.as_ref().and_then(|shot| shot.output.update_preview)
    }

    pub(super) fn menu_bar(&mut self, ctx: &egui::Context) {
        let frame = egui::Frame::side_top_panel(&ctx.style()).fill(theme::MENU_BG);
        egui::TopBottomPanel::top("menu").frame(frame).show(ctx, |ui| {
            if self.dirty_prompt.is_some() { ui.disable(); }
            egui::menu::bar(ui, |ui| {
                ui.menu_button("File", |ui| {
                    crate::model::action_source::PanelDraw::menu(ctx, "File");
                    let command = |mac, other| if cfg!(target_os = "macos") { mac } else { other };
                    let item = ui.button(command("Open File… (Cmd+O)", "Open File… (Ctrl+O)"));
                    if item.clicked() {
                        self.with_source(widget_source(&item, Via::Menu), |app| {
                            app.log_menu("File", "Open File…");
                            ui.close_menu();
                            app.pick_file(ctx, false);
                        });
                    }
                    let item = ui
                        .button(format!("Open Beside… (Max {MAX_VIEWS})"))
                        .on_hover_text("Ctrl+Enter in Explorer opens beside. Ctrl+click only picks files.");
                    if item.clicked() {
                        self.with_source(widget_source(&item, Via::Menu), |app| {
                            ui.close_menu();
                            app.log_menu("File", "Open Beside…");
                            app.pick_file(ctx, true);
                        });
                    }
                    let item = ui
                        .add_enabled(!self.workspace.is_full(), egui::Button::new(format!("{} · Max {MAX_ROOTS}", command("Add Folder… (Cmd+Shift+O)", "Add Folder… (Ctrl+Shift+O)"))))
                        .on_disabled_hover_text(format!("저장 폴더 {MAX_ROOTS}개가 다 찼어요. Explorer에서 ✕로 하나 빼세요."));
                    if item.clicked() {
                        self.with_source(widget_source(&item, Via::Menu), |app| {
                            ui.close_menu();
                            app.log_menu("File", "Add Folder…");
                            app.pick_folder();
                        });
                    }
                    let item = ui.button(command("Open by Path… (Cmd+L)", "Open by Path… (Ctrl+L)"));
                    if item.clicked() {
                        self.with_source(widget_source(&item, Via::Menu), |app| {
                            app.log_menu("File", "Open by Path…");
                            ui.close_menu();
                            app.open_path_dialog();
                        });
                    }
                    let item = ui.add_enabled(self.view().data.is_some(), egui::Button::new(command("Save (Cmd+S)", "Save (Ctrl+S)")));
                    if item.clicked() {
                        self.with_source(widget_source(&item, Via::Menu), |app| {
                            app.log_menu("File", "Save");
                            ui.close_menu();
                            app.save_markers(ctx, app.active, false, false);
                        });
                    }
                    let item = ui.add_enabled(self.view().data.is_some(), egui::Button::new("Save As…"));
                    if item.clicked() {
                        self.with_source(widget_source(&item, Via::Menu), |app| {
                            app.log_menu("File", "Save As…");
                            ui.close_menu();
                            app.save_markers(ctx, app.active, true, false);
                        });
                    }
                    // The active view's TAK as `.takm` (dim, with the reason).
                    if !self.current_path().is_some_and(tak_core::c3d::command::is_c3d) {
                        let takm = self.takm_allowed(self.current_path());
                        let item = ui.add_enabled(takm.is_ok(), egui::Button::new("Save as .takm"));
                        if item.clicked() {
                            self.with_source(widget_source(&item, Via::Menu), |app| {
                                app.log_menu("File", "Save as .takm");
                                ui.close_menu();
                                if let Ok(t) = takm.clone() {
                                    app.save_takm(ctx, t);
                                }
                            });
                        }
                        if let Err(why) = &takm {
                            self.log_notice("File menu", Some(why));
                            ui.label(RichText::new(why).size(11.5).color(theme::TEXT_DIM));
                        }
                    }
                    let file = self.view().path().filter(|_| self.view().data.is_some() && self.view().remote.is_none()).map(Path::to_path_buf);
                    let item = ui.add_enabled(file.is_some(), egui::Button::new("Export to C3D…"));
                    if item.clicked() {
                        self.with_source(widget_source(&item, Via::Menu), |app| {
                            app.log_menu("File", "Export to C3D…");
                            ui.close_menu();
                            app.open_c3d_export(ctx, file.into_iter().collect());
                        });
                    }
                    ui.separator();
                    ui.menu_button("Recent Folders", |ui| {
                        crate::model::action_source::PanelDraw::menu(ctx, "File / Recent Folders");
                        if self.settings.recent_workspaces.is_empty() {
                            ui.label("None");
                        }
                        for r in self.settings.recent_workspaces.clone() {
                            let item = ui.button(&r).on_hover_text("Add to Workspace");
                            if item.clicked() {
                                self.with_source(widget_source(&item, Via::Menu), |app| {
                                    app.log_menu("File → Recent Folders", &r);
                                    ui.close_menu();
                                    app.open_workspace(PathBuf::from(r));
                                });
                            }
                        }
                    });
                    ui.menu_button("Recent Files", |ui| {
                        crate::model::action_source::PanelDraw::menu(ctx, "File / Recent Files");
                        if self.settings.recent.is_empty() {
                            ui.label("None");
                        }
                        for r in self.settings.recent.clone() {
                            let item = ui.button(&r);
                            if item.clicked() {
                                self.with_source(widget_source(&item, Via::Menu), |app| {
                                    app.log_menu("File → Recent Files", &r);
                                    ui.close_menu();
                                    app.open(ctx, PathBuf::from(r));
                                });
                            }
                        }
                    });
                    let item = ui
                        .add_enabled(self.view().data.is_some() && self.capture.is_none(), egui::Button::new(command("Save Captures (Cmd+Shift+S)", "Save Captures (Ctrl+Shift+S)")))
                        .on_hover_text("Save images to experiments/tak_captures/.");
                    if item.clicked() {
                        self.with_source(widget_source(&item, Via::Menu), |app| {
                            ui.close_menu();
                            app.log_menu("File", "Save Captures");
                            app.start_menu_capture();
                        });
                    }
                    if let Some(p) = self.current_path().and_then(workspace::to_wsl_path) {
                        let item = ui.button("Copy WSL Path").on_hover_text(&p);
                        if item.clicked() {
                            self.with_source(widget_source(&item, Via::Menu), |app| {
                                app.log_menu("File", "Copy WSL Path");
                                ui.close_menu();
                                ctx.output_mut(|o| o.copied_text = p);
                            });
                        }
                    }
                    ui.separator();
                    let item = ui.button("Exit");
                    if item.clicked() {
                        self.with_source(widget_source(&item, Via::Menu), |app| {
                            app.log_menu("File", "Exit");
                            app.action_log.exit_source = Some(app.action_source());
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        });
                    }
                });
                let view_menu = ui.menu_button("View", |ui| {
                    crate::model::action_source::PanelDraw::menu(ctx, "View");
                    ui.spacing_mut().item_spacing.y = 3.0;
                    let watch = ui.button("Watch a recording…");
                    if watch.clicked() {
                        self.log_action_from(widget_source(&watch, Via::Menu), "menu", "Watch a recording", || serde_json::json!({"menu": "View"}));
                        self.action_log.recordings.open(ctx);
                        ui.close_menu();
                    }
                    let mut recording = self.action_log.elapsed().is_some();
                    let item = ui.checkbox(&mut recording, action_log_writer::LABEL);
                    if item.changed() {
                        self.with_source(widget_source(&item, Via::Menu), |app| {
                            app.toggle_action_log(ctx);
                        });
                    }
                    ui.separator();
                    ui.label(RichText::new("Panel Groups").color(theme::TEXT_DIM));
                    for (side, label) in SIDE_TOGGLES {
                        let mut on = dock::side_open(&self.dock, self.dock_area, side);
                        let item = ui.checkbox(&mut on, label);
                        if item.changed() {
                            self.with_source(widget_source(&item, Via::Menu), |app| {
                                app.log_menu("View", label);
                                app.toggle_side(side);
                            });
                        }
                    }
                    ui.separator();
                    ui.label(RichText::new("Layout").color(theme::TEXT_DIM));
                    let mut float = self.graph_floats();
                    let item = ui.checkbox(&mut float, "Float Graph").on_hover_text("Turn off to use the Graph panel.");
                    if item.changed() {
                        self.with_source(widget_source(&item, Via::Menu), |app| {
                            app.log_menu("View", "Float Graph");
                            app.remember_app_source("layout", app.action_source());
                            app.remember_app_source("options", app.action_source());
                            app.set_graph_float(float);
                        });
                    }
                    let item = ui.button("Reset Layout");
                    if item.clicked() {
                        self.with_source(widget_source(&item, Via::Menu), |app| {
                            app.log_menu("View", "Reset Layout");
                            app.remember_app_source("layout", app.action_source());
                            app.remember_app_source("options", app.action_source());
                            ui.close_menu();
                            app.reset_panel_layout();
                        });
                    }
                    ui.separator();
                    ui.label(RichText::new("3D View").color(theme::TEXT_DIM));
                    self.camera_menu(ui);
                    let mut changed = None;
                    let mut option = |ui: &mut egui::Ui, value: &mut bool, name: &'static str| {
                        let response = ui.checkbox(value, name);
                        if response.changed() {
                            let source = widget_source(&response, Via::Menu);
                            changed = Some(source);
                            action_queue::ui_action_from(ui.ctx(), source, "menu", name,
                                || serde_json::json!({"menu":"View", "checked":*value}));
                            ui.ctx().request_repaint();
                        }
                    };
                    let s = &mut self.settings.scene;
                    option(ui, &mut s.grid, "Floor Grid");
                    option(ui, &mut s.axes, "Origin Axes");
                    option(ui, &mut s.names, "Marker Names (L)");
                    option(ui, &mut s.unlabeled, "Unlabeled Markers");
                    option(ui, &mut s.sticks, "Marker Sticks");
                    ui.add_enabled_ui(s.sticks, |ui| option(ui, &mut s.standard_sticks, "  Use Standard Sticks"));
                    option(ui, &mut s.plates, "Force plate");
                    option(ui, &mut s.asset_names, "Asset Names");
                    option(ui, &mut s.history, "Marker Trails (250 Frames)");
                    option(ui, &mut s.measurements, "Distance / Angle");
                    option(ui, &mut s.marker_colors, "Marker Colors");
                    option(ui, &mut s.center_of_mass, "Center of Mass (COM)");
                    option(ui, &mut s.anatomy, "Anatomy");
                    if let Some(source) = changed { self.remember_app_source("options", source); }
                    ui.separator();
                    let item = ui.button("Fit View (Shift+F)");
                    if item.clicked() {
                        self.with_source(widget_source(&item, Via::Menu), |app| {
                            app.log_menu("View", "Fit View (Shift+F)");
                            ui.close_menu();
                            app.fit_all();
                        });
                    }
                    ui.separator();
                    let item = ui.button("Settings…");
                    if item.clicked() {
                        self.with_source(widget_source(&item, Via::Menu), |app| {
                            app.log_menu("View", "Settings…");
                            ui.close_menu();
                            app.hotkey_window.close();
                            app.show_settings = true;
                        });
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
                if menu.open { crate::model::action_source::PanelDraw::menu(ctx, "Help"); }
                if let Some(item) = menu.source.as_ref() {
                    self.with_source(widget_source(item, Via::Menu), |app| {
                        if menu.controls { app.log_menu("Help", "Controls"); app.show_help = true; }
                        if menu.check { app.log_menu("Help", "Check for Updates"); app.updater.open(ctx); }
                        if menu.about { app.log_menu("Help", "About"); app.anatomy.show_about = true; }
                    });
                }
                self.panel_bar(ui);
                // Side toggles at the right end (VS Code layout controls): left, bottom, right.
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(4.0);
                    for (side, label) in SIDE_TOGGLES.into_iter().rev() {
                        let on = dock::side_open(&self.dock, self.dock_area, side);
                        let tip = format!("{label}\n{}", if on { "Click to hide." } else { "Click to show." });
                        let item = side_toggle(ui, side, on).on_hover_text(tip);
                        if item.clicked() && self.capture.is_none() {
                            self.with_source(widget_source(&item, Via::Button), |app| app.toggle_side(side));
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
        let mut open_comments = None;
        let footer = egui::TopBottomPanel::bottom("status").exact_height(STATUS_H).frame(frame).show(ctx, |ui| {
            if self.dirty_prompt.is_some() { ui.disable(); }
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                let text = |s: String| RichText::new(s).size(12.0).color(theme::STATUS_TEXT);
                // In a narrow window the file name and numbers go first, then warnings and Comments,
                // last the recordings. Nothing is cut or drawn over the version.
                let end = ui.max_rect().right();
                let version = format!("TAK Viewer v{}", crate::platform::version::VERSION);
                let wide = |ui: &egui::Ui, s: &str| ui.painter().layout_no_wrap(s.to_owned(), egui::FontId::proportional(12.0), theme::STATUS_TEXT).size().x + 16.0;
                let painter = ui.painter().clone();
                let wide_text = move |s: &str| painter.layout_no_wrap(s.to_owned(), egui::FontId::proportional(12.0), theme::STATUS_TEXT).size().x;
                let warnings = self.views[self.active].data.as_ref().filter(|d| !d.take.warnings.is_empty())
                    .map(|d| format!("⚠ Warnings {}", d.take.warnings.len()));
                let comments = self.comment_status(self.active, now);
                let room = |ui: &egui::Ui, s: &Option<String>| s.as_ref().map_or(0.0, |s| wide(ui, s));
                let comment_text = comments.as_ref().map(|(s, _, warn)| if *warn { format!("⚠ {s}") } else { s.clone() });
                let recording_note = self.recording_note();
                let notes = [
                    recording_note.as_ref().filter(|n| now - n.1 < history::watch::bar::SAVED_S),
                    self.takm_note.as_ref().filter(|n| now - n.1 < takm_save::NOTE_S),
                    self.ssh_note.as_ref().filter(|n| now - n.1 < 8.0),
                ];
                let note_room = notes.iter().flatten().map(|n| wide(ui, &n.0).min(NOTE_ROOM)).fold(0.0, f32::max);
                let mut shown = self.shown_recordings(now);
                // A normal file has both at once. Comments that take longer get a word in their place.
                let comment_text = match self.comments_late(now).filter(|_| shown.in_bar()) {
                    None => comment_text,
                    Some(wait) if wait > 0.0 => {
                        shown.leave_bar();
                        ctx.request_repaint_after(Duration::from_secs_f64(wait + 0.01));
                        None
                    }
                    Some(_) => Some("Comments …".to_owned()),
                };
                let here = shown.in_bar();
                let held = self.held_place(ctx, ui.max_rect(), end).filter(|_| here);
                let recordings = self.recording_room(ui, &shown);
                let after_warnings = recordings + note_room + room(ui, &comment_text);
                let keep = after_warnings + room(ui, &warnings);
                let used = (ui.cursor().left() + keep).max(held.map_or(0.0, |x| x + recordings + note_room));
                let version_room = if used + wide(ui, &version) <= end { wide(ui, &version) } else { 0.0 };
                let right = end - version_room;
                // A note takes the space that is left. egui shows a cut one in full on hover.
                let note_label = |ui: &mut egui::Ui, s: &str, strong: bool| {
                    let room = right - ui.cursor().left();
                    if room < 40.0 { return None; }
                    let line = if strong { text(s.to_owned()).strong() } else { text(s.to_owned()) };
                    Some(ui.scope(|ui| {
                        ui.set_max_width(room);
                        ui.add(egui::Label::new(line).truncate())
                    }).inner)
                };
                // What stands left of the recordings, chosen before it is drawn.
                let start = ui.cursor().left();
                let mut left: Vec<Left> = Vec::new();
                let mut x = start;
                let mut add = |ui: &egui::Ui, item: &'static str, s: String, strong: bool, keep: f32| {
                    let w = wide(ui, &s);
                    if x + w + keep <= right { x += w; left.push(Left { item, text: s, strong, room: w - 16.0, cut: false }); }
                };
                if self.updater.updating(self.update_preview()) { add(ui, "update", "Updating…".into(), true, keep); }
                let mut tips = String::new();
                let elsewhere = !here && self.ssh_status(ui);
                if let Some(note) = self.remote.manager.progress_note().filter(|_| here) {
                    add(ui, "", note, true, f32::NEG_INFINITY);
                    add(ui, "", "Esc to cancel".into(), false, f32::NEG_INFINITY);
                } else if !elsewhere {
                    match &self.views[self.active].data {
                        Some(d) => {
                            let open = self.open_views();
                            add(ui, "name", self.view_label(self.active, &open).unwrap_or_else(|| d.file_name()), true, keep);
                            if let Some(state) = self.view().take_progress() { add(ui, "", state.label().into_owned(), false, keep); }
                            add(ui, "", format!("{} Hz", tak_core::summary::rate_text(d.take.frame_rate)), false, keep);
                            if (d.unit_scale - 1.0).abs() > f32::EPSILON { add(ui, "", "Scale: mm to m".into(), false, keep); }
                            if let Some(s) = warnings { add(ui, "warnings", s, true, after_warnings); }
                            // Comments of this file, and how saving them went.
                            if let Some(s) = comment_text {
                                let warn = comments.as_ref().is_some_and(|c| c.2);
                                tips = comments.map_or("Comment를 읽는 중이에요.".into(), |c| c.1);
                                add(ui, "comments", s, warn, recordings + if warn { 0.0 } else { note_room });
                            }
                            if let Some(t) = self.views[self.active].comments.saved_at {
                                if now - t < SAVED_NOTE_S {
                                    ctx.request_repaint_after(Duration::from_secs_f64(SAVED_NOTE_S - (now - t) + 0.05));
                                }
                            }
                        }
                        None => add(ui, "", "Open a take to see its details.".into(), false, keep),
                    }
                }
                if let Some(held) = held { shorten(&mut left, held - start, &format!("Comments {}", self.views[self.active].comments.list.len()), &wide_text); }
                for Left { item, text: s, strong, room, cut } in left {
                    let line = if strong { text(s).strong() } else { text(s) };
                    let label = egui::Label::new(line);
                    let click = matches!(item, "warnings" | "comments");
                    let label = if click { label.sense(egui::Sense::click()) } else { label };
                    let drawn = if cut { ui.scope(|ui| { ui.set_max_width(room); ui.add(label.truncate()) }).inner } else { ui.add(label) };
                    if !click { continue; }
                    let tip = if item == "warnings" { "Show read warnings".into() } else { format!("{tips}\nClick to show Comments.") };
                    let drawn = drawn.on_hover_text(tip).on_hover_cursor(egui::CursorIcon::PointingHand);
                    if !drawn.clicked() { continue; }
                    let source = widget_source(&drawn, Via::Button);
                    if item == "warnings" {
                        self.log_action_from(source, "warnings", "Show read warnings", || serde_json::Value::Null);
                        show_warnings = true;
                    } else {
                        self.log_action_from(source, "comments", "Show Comments", || serde_json::Value::Null);
                        open_comments = Some(source);
                    }
                }
                if let Some(held) = held { ui.add_space(held - ui.cursor().left()); }
                self.recording_buttons(ui, &shown, right, now);
                if let Some((note, since)) = &recording_note {
                    let left = history::watch::bar::SAVED_S - (now - since);
                    if left > 0.0 {
                        note_label(ui, note, true);
                        ctx.request_repaint_after(Duration::from_secs_f64(left + 0.05));
                    }
                }
                if let Some((note, t)) = &self.history.note {
                    if now - t < CHANGE_NOTE_S {
                        note_label(ui, note, false);
                        ctx.request_repaint_after(Duration::from_secs_f64(CHANGE_NOTE_S - (now - t) + 0.05));
                    }
                }
                if let Some(status) = self.view().preview_status() {
                    note_label(ui, status, true);
                }
                if let Some((note, t)) = &self.ssh_note {
                    if now - t < 8.0 && self.view().remote_warning.as_ref() != Some(note) {
                        note_label(ui, note, true);
                        ctx.request_repaint_after(Duration::from_secs_f64(8.0 - (now - t) + 0.05));
                    }
                }
                // "`.takm`으로 저장" running, then its result; or why a TAK takes no Comment.
                if let Some(w) = self.takm_working().or_else(|| self.c3d_working()) {
                    note_label(ui, &w, true);
                } else if let Some((note, t)) = &self.takm_note {
                    if now - t < takm_save::NOTE_S {
                        let line = note_label(ui, note, true);
                        if let Some((line, (_, detail))) = line.zip(self.note_detail.as_ref().filter(|(of, _)| of == note)) {
                            line.on_hover_text(detail);
                        }
                        ctx.request_repaint_after(Duration::from_secs_f64(takm_save::NOTE_S - (now - t) + 0.05));
                    }
                }
                if let Some(status) = self.pattern_status() {
                    note_label(ui, status, false);
                }
                // Why a file could not be laid over a view, for a few seconds.
                if let Some((note, t)) = &self.overlay_note {
                    if now - t < overlay::NOTE_S {
                        note_label(ui, note, true);
                        ctx.request_repaint_after(Duration::from_secs_f64(overlay::NOTE_S - (now - t) + 0.05));
                    }
                }
                if version_room > 0.0 && ui.cursor().left() - 16.0 <= right {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.label(text(version)));
                }
            });
        });
        if let Some(regions) = &mut self.shot_regions {
            regions.record("footer", footer.response.rect);
        }
        self.recording_list(ctx, footer.response.rect);
        let requested = ctx.data_mut(|d| d.remove_temp::<bool>(egui::Id::new("ssh_open_comments"))).unwrap_or(false);
        if let Some(source) = open_comments.or_else(|| requested.then(|| self.action_source())) {
            self.remember_app_source("layout", source);
            self.with_source(source, |app| app.show_pane(Pane::Comments));
        }
        if show_warnings {
            self.show_warnings = true;
        }
    }
}
