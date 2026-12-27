//! The app's own small windows: errors, notices, Open by Path, Hotkey, Settings, Help, updates.
use super::*;
use crate::model::action_source::Via;
use crate::ui::action_queue::{widget_source, text_source};

impl TakViewerApp {
    /// Called once by `frame`, after the panes and before the picture regions are frozen.
    /// `hotkey_open` is the value from the start of the frame. Do not read the field again here:
    /// Hotkey → Settings shows in the same frame, Settings → Hotkey only in the next.
    pub(super) fn small_windows(&mut self, ctx: &egui::Context, area: egui::Rect, hotkey_open: bool) -> Option<egui::Response> {
        if let Some(e) = self.error.clone() {
            let mut open = true;
            egui::Window::new("파일을 열 수 없어요").open(&mut open).order(egui::Order::Tooltip).pivot(egui::Align2::CENTER_CENTER).default_pos(ctx.screen_rect().center()).collapsible(false).show(ctx, |ui| {
                ui.label(e);
            });
            if !open {
                self.log_box_close(ctx, "Open error");
                self.error = None;
            }
        }
        if self.show_warnings {
            let mut open = true;
            egui::Window::new("Read Warnings").id(egui::Id::new("읽기 경고")).open(&mut open).default_width(520.0).show(ctx, |ui| {
                if let Some(d) = &self.views[self.active].data {
                    egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                        for w in &d.take.warnings {
                            ui.label(w);
                        }
                    });
                }
            });
            if !open { self.log_box_close(ctx, "Read Warnings"); }
            self.show_warnings = open;
        }
        if let Some(mut text) = self.path_input.take() {
            let mut open = true;
            let mut submit = None;
            let locked = self.dirty_prompt.is_some();
            let (focus, name) = (&mut self.path_focus, &mut self.path_name);
            egui::Window::new("Open by Path").id(egui::Id::new("경로로 열기")).open(&mut open).collapsible(false).default_width(620.0).show(ctx, |ui| {
                if locked { ui.disable(); }
                let (instruction, example) = if cfg!(target_os = "macos") {
                    ("Paste a file or folder path.", "Example: /Users/your-name/Documents/session.takm")
                } else {
                    ("Paste a file or folder path. WSL paths work too.",
                    "Example: /home/user/workspace/tak-viewer · /mnt/c/Users/User/… · \\\\wsl.localhost\\Ubuntu\\… · C:\\…")
                };
                ui.label(instruction);
                ui.label(RichText::new(example).small().color(theme::TEXT_DIM));
                let resp = ui.add(egui::TextEdit::singleline(&mut text).desired_width(f32::INFINITY));
                if !locked && std::mem::take(focus) {
                    resp.request_focus();
                }
                let enter = |ui: &egui::Ui| ui.input(|i| i.key_pressed(Key::Enter));
                if resp.lost_focus() && enter(ui) {
                    submit = Some(text_source(&resp));
                }
                if !text.trim().is_empty() {
                    let p = workspace::resolve_path(&text);
                    let (kind, color) = if p.is_dir() {
                        ("Folder · Add to Workspace", theme::LABEL_TRACKED)
                    } else if p.is_file() {
                        ("File · Open now", theme::LABEL_TRACKED)
                    } else {
                        ("찾을 수 없어요", theme::WARN)
                    };
                    ui.label(RichText::new(format!("{}  ({kind})", p.display())).color(color));
                    if p.is_dir() {
                        // Optional display name for the saved folder (the folder keeps its name).
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label("Display Name (Optional)");
                            let r = ui.add(egui::TextEdit::singleline(name).hint_text(workspace::folder_name(&p)).desired_width(280.0));
                            if r.lost_focus() && enter(ui) {
                                submit = Some(text_source(&r));
                            }
                        });
                        ui.label(
                            RichText::new("Leave blank to use the folder name. Use the pencil to rename it later.")
                                .small()
                                .color(theme::TEXT_DIM),
                        );
                    }
                }
                ui.horizontal(|ui| {
                    let button = ui.button("Open");
                    if button.clicked() {
                        submit = Some(widget_source(&button, Via::Button));
                    }
                });
            });
            if let Some(source) = submit.filter(|_| !text.trim().is_empty()) {
                self.log_action_from(source, "path_submit", "Open by Path", || serde_json::Value::Null);
                let p = workspace::resolve_path(&text);
                if p.is_dir() {
                    let name = std::mem::take(&mut self.path_name);
                    if self.with_source(source, |app| app.open_workspace(p.clone())) && !name.trim().is_empty() {
                        self.workspace.set_name(&p, &name);
                    }
                } else if p.exists() {
                    self.with_source(source, |app| app.open_any(ctx, p));
                } else {
                    self.error = Some(format!("경로를 찾을 수 없어요:\n{}", p.display()));
                }
            } else if open {
                self.path_input = Some(text);
            } else { self.log_box_close(ctx, "Open by Path"); }
        }
        if let Some((dir, lines)) = self.capture_done.clone() {
            let mut open = true;
            egui::Window::new("Captures Saved").id(egui::Id::new("캡처를 저장했어요")).open(&mut open).collapsible(false).default_width(560.0).show(ctx, |ui| {
                for l in &lines {
                    ui.label(l);
                }
                if let Some(dir) = &dir {
                    ui.horizontal(|ui| {
                        let button = ui.button("Open Folder");
                        if button.clicked() {
                            self.log_action_from(widget_source(&button, Via::Button), "capture_open_folder", "Opened capture folder", ||
                                serde_json::json!({"folder": action_queue::path_text(dir)}));
                            #[cfg(target_os = "macos")]
                            match std::process::Command::new("/usr/bin/open").arg(dir).spawn() {
                                Ok(mut child) => {
                                    std::thread::spawn(move || {
                                        let _ = child.wait();
                                    });
                                }
                                Err(error) => self.notice = Some(format!("캡처 폴더를 열 수 없어요. {error}")),
                            }
                            #[cfg(not(target_os = "macos"))]
                            let _ = std::process::Command::new("explorer").arg(dir).spawn();
                        }
                        if let Some(w) = workspace::to_wsl_path(dir) {
                            let button = ui.button("Copy WSL Path");
                            if button.clicked() {
                                self.log_action_from(widget_source(&button, Via::Button), "copy_path", "Copy WSL Path", || serde_json::Value::Null);
                                ctx.output_mut(|o| o.copied_text = w);
                            }
                        }
                    });
                }
            });
            if !open {
                self.log_box_close(ctx, "Captures Saved");
                self.capture_done = None;
            }
        }
        if let Some(msg) = self.notice.clone() {
            let mut open = true;
            egui::Window::new("Notice").id(egui::Id::new("알림")).open(&mut open).order(egui::Order::Tooltip).pivot(egui::Align2::CENTER_CENTER).default_pos(ctx.screen_rect().center()).collapsible(false).default_width(460.0).show(ctx, |ui| {
                ui.label(msg);
            });
            if !open {
                self.log_box_close(ctx, "Notice");
                self.notice = None;
            }
        }
        if hotkey_open {
            let locked = self.dirty_prompt.is_some();
            let can_edit = eframe::App::persist_egui_memory(self);
            let before = self.action_log.on().then(|| self.settings.comment_hotkeys.clone());
            self.show_settings |= self.hotkey_window.show(
                ctx, area, &self.comment_types.types, &mut self.settings.comment_hotkeys, can_edit, locked,
            );
            if let Some(before) = before.filter(|before| before != &self.settings.comment_hotkeys) {
                self.log_action_from(self.hotkey_window.binding_source(), "hotkey_settings", "Changed Comment shortcuts",
                    || serde_json::json!({"before": before, "after": self.settings.comment_hotkeys}));
            }
        }
        self.show_c3d_export(ctx, area);
        if self.show_settings {
            let names_before = self.settings.channel_names.clone();
            let can_reset_order = !self.settings.marker_orders.is_empty() || !self.settings.marker_order.is_empty();
            let order_summary = if self.view().data.is_some() {
                self.refresh_marker_ui(self.active);
                crate::model::marker_order::summary(&self.marker_ui[self.active].labeling.groups, &self.settings)
            } else {
                Vec::new()
            };
            let mut marker_order_action = None;
            let mut open = true;
            let mut hotkey_opened = None;
            let mut channel_catalog = BTreeMap::<String, (String, usize)>::new();
            for data in self.live_views().filter_map(|view| view.data.as_ref()) {
                for (index, device) in data.devices.iter().enumerate().filter(|(_, device)| device.plate.is_none()) {
                    let entry = channel_catalog.entry(device.title.clone()).or_insert_with(|| {
                        let name = data.take.device_names.get(index).and_then(Option::as_ref);
                        let caption = name.cloned().unwrap_or_else(|| format!("Analog device {}", index + 1));
                        (caption, 0)
                    });
                    entry.1 = entry.1.max(device.channels.len());
                }
            }
            let order_preview = self.auto.as_ref()
                .and_then(|shot| shot.output.marker_order.as_ref())
                .is_some_and(|order| order.pane == crate::pictures::shot_output::MarkerOrderPane::Settings);
            let window = egui::Window::new("Settings").id(egui::Id::new("설정")).open(&mut open)
                .fade_in(!order_preview)
                .collapsible(false).resizable(false).default_width(500.0)
                .default_pos(egui::pos2((area.center().x - 250.0).max(area.left()), area.top() + 42.0))
                .vscroll(true).show(ctx, |ui| {
                if self.dirty_prompt.is_some() { ui.disable(); }
                ui.horizontal_wrapped(|ui| {
                    let button = ui.button("Hotkey…");
                    if button.clicked() { hotkey_opened = Some(widget_source(&button, Via::Button)); }
                    ui.label(RichText::new("Open keyboard shortcuts for Comment types and viewer.").size(11.0).color(theme::TEXT_DIM));
                });
                ui.separator();
                ui.label(RichText::new("Floating Graphs").color(theme::TEXT_DIM));
                ui.horizontal(|ui| {
                    ui.label("Graph Background");
                    let slider = ui.add(egui::Slider::new(&mut self.settings.graph_opacity, 0..=100).suffix(" %"));
                    if slider.changed() {
                        let source = if slider.dragged() || slider.clicked() { widget_source(&slider, Via::Panel) } else { text_source(&slider) };
                        self.log_action_from(source, "graph_opacity", "Graph Background", || serde_json::json!({"opacity":self.settings.graph_opacity}));
                    }
                });
                ui.label(RichText::new("0% is clear. 100% hides what is behind. Click the number to type.").small().color(theme::TEXT_DIM));
                ui.add_space(4.0);
                let reset = ui.button(format!("Reset ({}%)", graph_float::DEFAULT_OPACITY));
                if reset.clicked() {
                    self.log_action_from(widget_source(&reset, Via::Button), "graph_opacity", "Reset Graph Background", || serde_json::json!({"opacity":graph_float::DEFAULT_OPACITY}));
                    self.settings.graph_opacity = graph_float::DEFAULT_OPACITY;
                }
                self.show_comment_type_settings(ui);
                if let Some(source) = crate::ui::channel_names::show(ui, channel_catalog, &mut self.settings.channel_names) {
                    self.remember_app_source("options", source);
                }
                marker_order_action = crate::ui::marker_order::show(ui, &order_summary, can_reset_order);
                if order_preview {
                    ui.scroll_to_cursor_animation(Some(egui::Align::BOTTOM), egui::style::ScrollAnimation::none());
                }
            });
            if !open { self.log_box_close(ctx, "Settings"); }
            if let (Some(window), Some(regions)) = (window, &mut self.shot_regions) {
                regions.record("Settings", window.response.rect);
            }
            if names_before != self.settings.channel_names { self.observe(true); }
            match marker_order_action {
                Some((crate::ui::marker_order::Action::GoToLabeling, source)) => {
                    self.remember_app_source("layout", source);
                    self.with_source(source, |app| app.start_labeling_reorder());
                    open = false;
                }
                Some((crate::ui::marker_order::Action::UseFileOrder, source)) => self.with_source(source, |app| app.clear_marker_orders()),
                None => {}
            }
            if let Some(source) = hotkey_opened {
                self.with_source(source, |app| app.log_menu("Settings", "Hotkey…"));
                self.hotkey_window.open();
                self.hold = None;
                open = false;
            }
            if !open { self.close_comment_type_settings(); }
            self.show_settings = open;
        }
        if self.show_help {
            crate::ui::help_window::show(ctx, &mut self.show_help, area);
            if !self.show_help { self.log_box_close(ctx, "Controls"); }
        }
        if self.anatomy.show_about { self.anatomy_about(ctx); }
        let update_preview = self.update_preview();
        let can_restart = self.dirty_prompt.is_none() && self.progress_job.is_none();
        self.updater.show(ctx, self.window.others_open, can_restart, update_preview)
    }
}
