//! One frame of the window: order of polling, keys, bars, docked panes and floating windows.
use super::*;
use crate::model::action_source::{ActionSource, By, Via};
use crate::ui::action_queue::widget_source;
use egui_dock::DockArea;

pub(super) fn layout_strip_layer() -> egui::LayerId {
    // Dock chrome belongs below every floating window, even when a tab gets focus.
    egui::LayerId::new(egui::Order::Background, egui::Id::new("whole_layout_strip"))
}

/// Draws each pane inside its dock tab (the layout itself is in `ui/dock.rs`).
struct Tabs<'a> {
    title_family: egui::FontFamily,
    app: &'a mut TakViewerApp,
    ssh_actions: Vec<(crate::model::action_source::ActionSource, crate::storage::ssh::SshAction)>,
    action: Option<Action>,
    ws_action: Option<(crate::model::action_source::ActionSource, WsAction)>,
    /// View pressed this frame (becomes the active one).
    pressed_view: Option<usize>,
    /// View whose tab ✕ was pressed this frame.
    closed_view: Option<usize>,
    /// Slots of the views on screen (the layout itself is out of the app while drawing).
    open: Vec<usize>,
    /// Views alone in their place: drawn over their tab row, the tab as a name tag.
    lone: [bool; MAX_VIEWS],
    /// Where egui_dock put those views' tabs this frame (`on_tab_button`, before the view).
    tags: [Option<dock::ViewTag>; MAX_VIEWS],
    /// The tab shown in each place, read before drawing: these get the underline.
    shown: Vec<Pane>,
    /// The views on screen in reading order (OPEN EDITORS groups) and what a click there asked.
    order: Vec<usize>,
    ed_action: Option<(crate::model::action_source::ActionSource, crate::ui::explorer::open_editors::EditorAction)>,
    /// The place of the anatomy pane. It is filled after all 3D views: its numbers belong to the
    /// picture that they paint.
    anatomy: Option<egui::Ui>,
}

impl Tabs<'_> {
    /// A 3D view's tab text: its file name ("…" while reading).
    fn view_title(&self, k: usize) -> Option<String> {
        let label = self.app.file_title(k, &self.open, true)?;
        Some(if self.app.views[k].loading.is_some() { format!("{label} …") } else { label })
    }
}

/// What a pane of the active view says before its file is read.
fn no_take(ui: &mut egui::Ui) {
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        ui.label(RichText::new("Open a take to start.").color(theme::TEXT_DIM));
    });
}

impl egui_dock::TabViewer for Tabs<'_> {
    type Tab = Pane;

    /// A 3D view's tab shows its file name ("…" while reading).
    fn title(&mut self, tab: &mut Pane) -> egui::WidgetText {
        let Pane::View(k) = *tab else { return RichText::new(tab.title()).family(self.title_family.clone()).size(11.5).into() };
        self.view_title(usize::from(k)).unwrap_or_else(|| tab.title().to_owned()).into()
    }

    fn id(&mut self, tab: &mut Pane) -> egui::Id {
        egui::Id::new(("pane", *tab))
    }

    fn ui(&mut self, ui: &mut egui::Ui, tab: &mut Pane) {
        let app = &mut *self.app;
        if let Some(regions) = &mut app.shot_regions {
            if Pane::PANELS.contains(tab) {
                let name = if *tab == Pane::Selected { "Selected Marker" } else { tab.title() };
                regions.record(name, ui.available_rect_before_wrap().intersect(ui.clip_rect()));
            }
        }
        let _span=crate::platform::bench_timing::span_view(match *tab {
            Pane::View(_) => "3D 화면",
            Pane::Selected => "선택 마커",
            _ => tab.title(),
        },Some(if let Pane::View(k)=*tab{usize::from(k)}else{app.active}));
        if app.dirty_prompt.is_some() { ui.disable(); }
        let key_target = match *tab {
            Pane::View(slot) => key_focus::Target::Markers(usize::from(slot)),
            Pane::Graph => key_focus::Target::GraphTools(app.active),
            Pane::Comments => key_focus::Target::Comments,
            _ => key_focus::Target::Blocked,
        };
        key_focus::region(ui, ui.available_rect_before_wrap(), key_target);
        if *tab == Pane::Anatomy {
            self.anatomy = Some(ui.new_child(egui::UiBuilder::new()));
            return;
        }
        if self.open.is_empty() && !matches!(tab, Pane::Empty | Pane::LayoutTabs | Pane::Explorer) {
            crate::ui::empty::panel(ui, *tab);
            return;
        }
        match tab {
            Pane::LayoutTabs => {}
            Pane::Empty => {
                let body = ui.available_rect_before_wrap();
                let rect = egui::Rect::from_min_max(body.min - egui::vec2(0.0, dock::TAB_H), body.max);
                crate::ui::empty::editor_at(ui, rect);
                if let Some(file) = egui::DragAndDrop::payload::<explorer::FileDrag>(ui.ctx()) {
                    let hovered = ui.ctx().pointer_hover_pos().is_some_and(|p| rect.contains(p)
                        && ui.ctx().layer_id_at(p).map_or(true, |layer| layer == ui.layer_id()));
                    if hovered {
                        ui.painter().rect_filled(rect, 0.0, theme::DROP_FILL);
                        ui.painter().rect_stroke(rect.shrink(1.0), 0.0, egui::Stroke::new(1.5, theme::ACTIVE_VIEW));
                        if ui.input(|i| i.pointer.any_released()) {
                            app.file_drop = Some((app.active, dock::DropZone::Center, file.0.clone()));
                        }
                    }
                }
            }
            Pane::View(k) => {
                let k = usize::from(*k);
                if !self.lone[k] {
                    // File tab row: its bottom line runs past the last tab to the row's end.
                    let body = ui.max_rect();
                    let mut row = ui.painter().clone();
                    row.set_clip_rect(egui::Rect::from_min_max(egui::pos2(body.left(), body.top() - 1.0), egui::pos2(body.right(), body.top())));
                    dock::paint_file_row_line(&row, body);
                }
                let tag = self.tags[k].take();
                if app.scene_tab(ui, k, self.open.len() > 1, tag) {
                    self.pressed_view = Some(k);
                }
            }
            Pane::Explorer => {
                // OPEN EDITORS on top (`ui/explorer/open_editors.rs`), the WORKSPACE tree under it.
                let groups = app.editor_groups(&self.order);
                app.editor_selection.retain(&crate::ui::explorer::open_editors::displayed_rows(&groups));
                if let Some(a) = crate::ui::explorer::open_editors::show(ui, &groups, app.workspace.is_full(), &mut app.explorer.editors_collapsed, &app.editor_selection, &mut app.explorer.folder_source) {
                    self.ed_action = Some(a);
                }
                let current = app.view().remote.as_ref().and_then(|l| app.workspace.key_for_remote(l)).or_else(|| app.view().target().map(Path::to_path_buf));
                // Other open files: the other views' files and every laid-over file.
                let mut others: Vec<PathBuf> = self
                    .open
                    .iter()
                    .copied()
                    .filter(|&k| k != app.active)
                    .filter_map(|k| app.views[k].remote.as_ref().and_then(|l| app.workspace.key_for_remote(l)).or_else(|| app.views[k].target().map(Path::to_path_buf)))
                    .collect();
                others.extend(self.open.iter().flat_map(|&k| app.views[k].overlay_paths().map(Path::to_path_buf).collect::<Vec<_>>()));
                let revealing = app.explorer.reveal.is_some().then(|| app.explorer.folds().0.clone());
                let open_files = app.open_file_paths();
                let scoped = app.folder_find.as_ref().map(|f| explorer::ScopedRows { dir: &f.dir,
                    needle: &f.needle, found: &f.found, running: app.folder_find_running(), capped: f.cut });
                let options = explorer::MenuOptions {
                    overlay: app.view().data.is_some(),
                    beside: self.open.len() < MAX_VIEWS,
                    open_files: &open_files,
                    scoped,
                };
                // WORKSPACE keeps its existing height when short; a long tree reserves room
                // for the SSH section, so all three section headers remain reachable.
                let available = ui.available_height();
                let reserve = crate::ui::explorer::ssh::desired_height(&app.remote.manager).min((available * 0.7).max(22.0));
                let workspace_h = (available - reserve).max(26.0);
                let max = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(ui.available_width(), workspace_h));
                ui.allocate_new_ui(egui::UiBuilder::new().max_rect(max), |ui| {
                    if let Some(a) = explorer::show(ui, &mut app.workspace, current.as_deref(), &others, &mut app.explorer, &mut app.remote.manager, options) {
                        self.ws_action = Some(a);
                    }
                });
                if let Some(source) = app.explorer.folder_source.take() { app.remember_app_source("folders", source); }
                self.ssh_actions = app.ssh_section(ui);
                // Folders the Explorer expanded to show the open file are no action of their own
                // (a folder added in the same frame still is).
                if let Some(before) = revealing.filter(|_| app.explorer.reveal.is_none()) {
                    let added: Vec<PathBuf> = app.explorer.folds().0.difference(&before).cloned().collect();
                    app.history.absorb_expanded(added);
                }
            }
            Pane::Comments => {
                // Leave enough room for the toolbar and list inside a short dock.
                if ui.available_height() < 200. {
                    egui::ScrollArea::vertical().id_salt("compact_comments").show(ui, |ui| {
                        ui.set_height(200.);
                        app.comments_tab(ui);
                    });
                } else {
                    app.comments_tab(ui);
                }
            }
            Pane::Markersets => {
                app.markersets_tab(ui);
            }
            Pane::Labels | Pane::Labeling => {
                app.labeling_tab(ui);
            }
            Pane::EditTools => {
                app.edit_tools_tab(ui);
            }
            Pane::Selected => {
                let v = &app.views[app.active];
                let Some(d) = &v.data else { no_take(ui); return };
                ui.add_space(4.0);
                let action = panels::selected_pane(ui, d, v.pb.frame, &v.selected, v.primary, v.measurement(app.settings.scene.measurements));
                if action.is_some() {
                    self.action = action;
                }
            }
            Pane::Graph => {
                if app.view().data.is_none() { no_take(ui); return }
                // `--device-pane-size`: only this much of the pane.
                let action = if let Some(size) = crate::model::graph_cells::PROBE.get().and_then(|p| p.pane) {
                    let rect = egui::Rect::from_min_size(ui.cursor().min, size.into());
                    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(rect), |ui| app.graph_tab(ui)).inner
                } else {
                    app.graph_tab(ui)
                };
                if action.is_some() {
                    self.action = action;
                }
            }
            // Only in saved layouts of older versions, `ui/dock/devices.rs` takes it out.
            Pane::Devices => if app.view().data.is_none() { no_take(ui) },
            // Drawn above, also without an open file.
            Pane::Anatomy => {}
        }
    }

    /// Every 3D view can close; the empty editor is a permanent layout placeholder.
    fn closeable(&mut self, tab: &mut Pane) -> bool {
        self.app.dirty_prompt.is_none() && !matches!(tab, Pane::Empty | Pane::LayoutTabs)
    }

    fn on_close(&mut self, tab: &mut Pane) -> bool {
        if self.app.dirty_prompt.is_some() { return false; }
        if let Pane::View(k) = tab {
            // The app closes it after drawing (remember spot, free the file).
            self.closed_view = Some(usize::from(*k));
            return false;
        }
        true
    }

    /// 3D views stay in the main window.
    fn allowed_in_windows(&self, tab: &mut Pane) -> bool {
        !matches!(tab, Pane::View(_) | Pane::Empty | Pane::LayoutTabs)
    }

    /// 3D view and Explorer paint their own background.
    fn clear_background(&self, tab: &Pane) -> bool {
        !matches!(tab, Pane::View(_) | Pane::Empty | Pane::Explorer)
    }

    /// 3D views have file tabs (the active view's is bright), the other panes a plain title.
    /// 3D view and Explorer fill their tab edge to edge (no margin).
    fn tab_style_override(&self, tab: &Pane, global: &egui_dock::TabStyle) -> Option<egui_dock::TabStyle> {
        let mut s = match tab {
            Pane::View(k) => dock::view_tab_style(global, usize::from(*k) == self.app.active),
            _ => dock::panel_tab_style(global),
        };
        if matches!(tab, Pane::View(_) | Pane::Empty | Pane::Explorer) {
            s.tab_body.inner_margin = egui::Margin::ZERO;
        }
        Some(s)
    }

    /// A view alone in its place keeps where its tab is (the view paints it as a name tag).
    /// Other tabs: underline under the shown tab of each place, dividers and bottom line in file
    /// tab rows.
    fn on_tab_button(&mut self, tab: &mut Pane, response: &egui::Response) {
        if response.clicked() || response.dragged() {
            let source = widget_source(response, Via::Panel);
            self.app.remember_app_source("layout", source);
            if let Pane::View(k) = *tab { self.app.action_log.tab_source = Some((k, source)); }
        }
        let shown = self.shown.contains(tab);
        let closeable = self.closeable(tab);
        // Clipped to the visible part of the tab (the row scrolls when tabs do not fit).
        let edge = response.ctx.layer_painter(response.layer_id).with_clip_rect(response.interact_rect);
        let Pane::View(k) = *tab else {
            if Pane::PANELS.contains(tab) {
                dock::paint_pane_title_edge(&edge, response.rect, shown, closeable);
            }
            return;
        };
        let k = usize::from(k);
        self.app.view_tag_input(k, response);
        self.app.record_overlay_menu_shot(k, response.rect.center());
        if self.lone[k] {
            let label = self.view_title(k).unwrap_or_else(|| tab.title().to_owned());
            self.tags[k] = Some(dock::ViewTag { rect: response.rect, label, hovered: response.hovered(), dragged: response.dragged() });
        } else {
            dock::paint_file_tab_edge(&edge, response.rect, shown, closeable);
        }
        if !self.lone[k] {
            if let Some(order) = self.app.view_pick_order(k) {
                dock::paint_view_pick(&response.ctx.layer_painter(response.layer_id), response.rect, order);
            }
        }
    }

    fn context_menu(&mut self, ui: &mut egui::Ui, tab: &mut Pane,
        _surface: egui_dock::SurfaceIndex, _node: egui_dock::NodeIndex) {
        if let Pane::View(slot) = *tab {
            self.app.view_overlay_menu(ui, usize::from(slot));
        }
    }

    fn scroll_bars(&self, tab: &Pane) -> [bool; 2] {
        match tab {
            Pane::Selected => [false, true],
            _ => [false, false],
        }
    }
}

/// Ends the graphs' part of a frame (`graph::end_frame`) however `frame` returns.
struct GraphFrame;

impl Drop for GraphFrame {
    fn drop(&mut self) {
        graph::end_frame();
    }
}

impl TakViewerApp {
    /// One UI frame. Called by the window backend (`eframe::App::update`) and by `--headless`.
    pub fn frame(&mut self, ctx: &egui::Context) {
        #[cfg(test)]
        crate::platform::work_queue::late::frame(ctx, || self.active_recordings().is_some_and(|r| !r.is_empty()));
        #[cfg(windows)]
        let anatomy_start = std::time::Instant::now();
        self.action_log.tab_source = None;
        self.log_frame_begin(ctx);
        if self.orbit_frame(ctx) {
            self.log_frame_end(ctx);
            return;
        }
        if self.action_log.on() { self.action_log.drawn.fill(None); }
        self.orbit = None;
        if self.updater.poll() {
            self.exit_approved = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if self.updater.restarting() {
            if ctx.input(|i| i.viewport().close_requested()) {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
            let _ = self.updater.show(ctx, self.window.others_open, false, None);
            return;
        }
        // A subsequent frame starts only after the preceding frame was handed to the
        // renderer. A repeated sizing pass instead replaces the previous pass's candidates.
        if ctx.output(|output| output.num_completed_passes == 0) {
            for paint in self.painted_markers.drain(..) {
                if let Some(request) = paint.finish() { self.remote.manager.markers_painted(request); }
            }
        } else {
            self.painted_markers.clear();
        }
        self.route_escape(ctx);
        self.poll_comment_types(ctx);
        // Clip rectangles still constrain every painter. Avoid rescanning all vertices of
        // already-built graph meshes in egui's additional coarse tessellation culling.
        ctx.tessellation_options_mut(|options| options.coarse_tessellation_culling = false);
        for (slot, view) in self.views.iter_mut().enumerate() {
            view.comment_marker_draft = self.comment_edit.as_ref().is_some_and(|edit|
                edit.field == Field::Markers && edit.slot == slot && edit.file_id == view.file_id);
        }
        let initial_focus = match self.dock.find_active_focused().map(|(_, pane)| *pane) {
            Some(Pane::View(slot)) => key_focus::Target::Scene(usize::from(slot)),
            Some(Pane::Graph) => key_focus::Target::Markers(self.active),
            Some(Pane::Comments) => key_focus::Target::Comments,
            _ => key_focus::Target::Blocked,
        };
        let hotkey_open = self.hotkey_window.open;
        if hotkey_open && self.dirty_prompt.is_none() {
            self.hotkey_window.read_keys(ctx);
        }
        key_focus::begin_frame(ctx, hotkey_open || self.capture.is_some() || self.dirty_prompt.is_some()
            || self.hold.is_some() || self.comment_edit.is_some() || self.typing(ctx) || self.layout_strip.is_renaming()
            || self.c3d_window.is_some() || self.scene_marker_menu.is_open(), initial_focus);
        if ctx.input(|i| i.pointer.any_pressed()) {
            self.remember_graph_press(ctx);
        }
        let now = ctx.input(|i| i.time);
        self.layout_time = now;
        if !self.no_persist && !self.exit_approved && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            let source = self.action_log.exit_source.take().unwrap_or(ActionSource::user(By::Unknown, Some(Via::Window)));
            self.with_source(source, |app| app.request_exit(ctx));
        }
        // All graphs share one new lane picture per frame, also over its passes (they have the same
        // input time), until `GraphFrame` ends it.
        self.graph_put_off = graph::start_frame(now.to_bits());
        let _graph_frame = GraphFrame;
        self.watch_other_windows(ctx);

        if ctx.input(|i| !i.raw.hovered_files.is_empty() || !i.raw.dropped_files.is_empty())
            || !self.desktop_hover.paths.is_empty() || self.desktop_hover.position.is_some() {
            self.with_source(ActionSource::user(By::Mouse, Some(Via::FileDrop)), |app| app.read_desktop_drop(ctx));
        }
        let global_keys = !hotkey_open && !self.typing(ctx) && self.dirty_prompt.is_none() && self.hold.is_none() && self.comment_edit.is_none()
            && self.capture.is_none() && !self.scene_marker_menu.is_open()
            && !crate::ui::explorer::menu::is_open(ctx)
            && !ctx.input(|input| input.key_down(Key::M)) && !ctx.memory(|m| m.any_popup_open());
        if let Some(stroke) = global_keys.then(|| exact_key(ctx, Key::O, true, true, false)).flatten() {
            self.with_source(stroke.source(), |app| app.pick_folder());
        }
        if let Some(stroke) = global_keys.then(|| exact_key(ctx, Key::O, true, false, false)).flatten() {
            self.with_source(stroke.source(), |app| app.pick_file(ctx, false));
        }
        if let Some(stroke) = global_keys.then(|| exact_key(ctx, Key::L, true, false, false)).flatten() {
            self.with_source(stroke.source(), |app| app.open_path_dialog());
        }
        let tab_keys = global_keys;
        if let Some(stroke) = tab_keys.then(|| exact_key(ctx, Key::T, true, true, false)).flatten() { self.with_source(stroke.source(), |app| app.reopen_layout_item_with_context(ctx)); }
        if let Some(stroke) = tab_keys.then(|| exact_key(ctx, Key::T, true, false, false)).flatten() { self.with_source(stroke.source(), |app| app.new_layout_tab()); }
        if let Some(stroke) = tab_keys.then(|| exact_key(ctx, Key::Tab, true, true, false).or_else(|| exact_key(ctx, Key::PageUp, true, false, false))).flatten() {
            self.with_source(stroke.source(), |app| app.step_layout_tab(-1));
        }
        if let Some(stroke) = tab_keys.then(|| exact_key(ctx, Key::Tab, true, false, false).or_else(|| exact_key(ctx, Key::PageDown, true, false, false))).flatten() {
            self.with_source(stroke.source(), |app| app.step_layout_tab(1));
        }
        if let Some(stroke) = (tab_keys && key_focus::target(ctx) != key_focus::Target::Workspace
            && !ctx.input(|i| i.pointer.any_pressed())).then(|| exact_key(ctx, Key::F2, false, false, false)).flatten() {
            if let Some(id) = self.layout_tabs.active_id() { if self.layout_strip.begin_rename(&self.layout_tabs, id) {
                self.log_action_from(stroke.source(), "tab_rename_start", "Rename layout tab", || serde_json::json!({"id":id}));
            } }
        }
        // Side toggles (VS Code keys). Ctrl+Alt+B first: Ctrl+B also matches it.
        for (key, alt, side) in [(Key::B, true, Side::Right), (Key::B, false, Side::Left), (Key::J, false, Side::Bottom)] {
            if let Some(stroke) = global_keys.then(|| exact_key(ctx, key, true, false, alt)).flatten() {
                self.with_source(stroke.source(), |app| app.toggle_side(side));
            }
        }
        if global_keys {
            if let Some(stroke) = exact_key(ctx, Key::PageDown, false, false, false) {
                self.with_source(stroke.source(), |app| app.step_file(ctx, 1));
            }
            if let Some(stroke) = exact_key(ctx, Key::PageUp, false, false, false) {
                self.with_source(stroke.source(), |app| app.step_file(ctx, -1));
            }
        }

        // Folder listings finished? Changes the folder watcher found on disk swap in here too;
        // then the watcher gets the folders shown expanded (only when they changed) and whether
        // the window is minimized (no re-reading then; egui `None` = not minimized).
        self.workspace.poll();
        self.workspace.poll_remote(&mut self.remote.manager);
        if self.workspace.is_watching() {
            let minimized = ctx.input(|i| i.viewport().minimized).unwrap_or(false);
            self.workspace.set_minimized(minimized);
            explorer::keep_watch(&mut self.explorer, &mut self.workspace);
        }
        if self.workspace.is_loading() || self.remote.manager.is_busy() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }

        if let Some(stroke) = (!hotkey_open && self.labeling_reorder && self.dirty_prompt.is_none() && self.hold.is_none()
            && self.comment_edit.is_none() && !self.scene_marker_menu.is_open()).then(|| exact_key(ctx, Key::Escape, false, false, false)).flatten()
        {
            self.log_action_from(stroke.source(), "label_reorder", "Finished label order editing", || serde_json::json!({"enabled": false}));
            self.labeling_reorder = false;
            ctx.memory_mut(|memory| memory.close_popup());
            egui::DragAndDrop::clear_payload(ctx);
        } else if let Some(stroke) = (!hotkey_open && self.remote.manager.is_busy() && !matches!(key_focus::target(ctx), key_focus::Target::Workspace | key_focus::Target::Editors)).then(|| loose_key(ctx, Key::Escape)).flatten() {
            self.log_action_from(stroke.source(), "ssh", "Canceled SSH work", || serde_json::json!({"command": "Cancel"}));
            self.remote.manager.cancel_all();
        }
        // Background loads: markers ready? Then force plates / EMG.
        self.start_next_launch_tab(ctx);
        self.poll_loads(ctx);
        self.prune_view_picks();
        for path in std::mem::take(&mut self.pending_shared_promotions) { self.promote_shared_waiter(ctx, &path); }
        self.poll_hidden_file_work(ctx);
        self.poll_marker_jobs(ctx);
        if ctx.output(|output| output.num_completed_passes == 0) {
            self.advance_pattern_preparation(ctx);
        }
        self.poll_marker_saves(ctx);
        self.poll_overlay_marker_work(ctx);
        self.poll_hidden_marker_work(ctx);
        for slot in self.open_views() { self.views[slot].sync_shared(); }
        self.apply_startup_views(now);
        self.update_body_values(ctx);

        self.apply_ssh_demo(ctx);
        if !self.poll_command_output(ctx) {
            self.drive_auto_shot(ctx, now);
            self.drive_capture(ctx, now);
        }
        self.explorer.progress.begin_frame();
        self.remote.manager.begin_progress_frame();
        self.poll_explorer_progress(ctx);
        if let Some(note) = self.pending_graph_refusal.take() {
            self.takm_note = Some(note);
        }
        // A cell edit of the COMMENTS pane first (its Enter / Esc), then `M` held (comment while
        // watching): its Esc and its key-up come before the rest.
        // The type strip closes on the next action elsewhere (it uses nothing up).
        self.type_strip_input(ctx);
        if !hotkey_open {
            if self.capture.is_none() {
                self.comment_edit_keys(ctx);
            }
            self.handle_hold(ctx);
            if self.capture.is_none() {
                self.handle_keys(ctx, now);
            }
        }
        if let Some(stroke) = global_keys.then(|| exact_key(ctx, Key::S, true, true, false)).flatten() {
            self.with_source(stroke.source(), |app| app.start_menu_capture());
        }
        self.log_playback_edges(ctx);
        // A reverse-playback screenshot holds its initial frame for a repeatable picture.
        if !self.auto.as_ref().is_some_and(|shot| shot.reverse_playing && shot.stage > 0) {
            // Every view plays on its own (no frame matching between views).
            for k in self.open_views() {
                let pb = &mut self.views[k].pb;
                let before = pb.frame;
                let was_playing = (pb.playing, pb.wraps);
                if pb.tick(now) || pb.playing {
                    ctx.request_repaint();
                }
                self.log_playback_tick(k, before, was_playing);
            }
        }
        self.close_hold_on_wrap(ctx);
        if (self.settings.scene.anatomy && (self.auto.is_some() || self.capture.is_some()
            || self.marker_ui[self.active].pattern_painted_file == Some(self.views[self.active].file_id)))
            || (!self.settings.scene.anatomy && self.anatomy.driver.is_some()) {
            self.update_anatomy(ctx);
            #[cfg(windows)]
            if self.auto.is_none() && self.capture.is_none() && self.settings.scene.anatomy {
                let v = self.view();
                if let Some(scene) = &v.anatomy {
                    scene.measure_device(ctx, v.cam.view(v.scene_rect), v.scene_rect, anatomy_start,
                        dock::visible_view_count(&self.dock) >= 4);
                } else if let Some(driver) = &self.anatomy.driver {
                    driver.prime_device(v, ctx, anatomy_start);
                }
            }
        }
        self.settings.speed = self.view().pb.speed;
        // Keys above may have changed the cells or the names in them.
        self.settle_cell_focus(ctx, false);
        self.refresh_graph_start();
        self.dirty_dialog(ctx);

        self.give_escape(ctx);
        self.menu_bar(ctx);
        self.status_bar(ctx);

        if self.capture.is_none() && !dock::has(&self.dock, Pane::LayoutTabs) {
            dock::ensure_layout_strip(&mut self.dock, self.active as u8);
        }
        dock::size_layout_strip(&mut self.dock);

        // Panes (Explorer, 3D views, Labels, graph, devices): tabs that can be dragged anywhere.
        // A copy is drawn so the tabs can use the rest of the app. `self.dock` keeps the real
        // panels meanwhile: a click in a panel records undo steps right away, and those compare
        // and store the layout. It takes the drawn copy (tab moves, sizes) afterwards.
        let open = self.open_views();
        // Only views drawn this frame have a place on screen (a view behind another tab has none).
        for (slot, v) in self.views.iter_mut().enumerate() {
            v.scene_rect = egui::Rect::NOTHING;
            ctx.data_mut(|d| d.remove::<egui::Rect>(crate::ui::playback::deck_rect_id(slot)));
            v.graph_rect = None;
            v.plate_rect = None;
        }
        self.anatomy.panel_rect = None;
        let mut lone = [false; MAX_VIEWS];
        for k in dock::lone_views(&self.dock) {
            if let Some(l) = lone.get_mut(usize::from(k)) {
                *l = true;
            }
        }
        let order = dock::views_reading_order(&self.dock).into_iter().map(usize::from).collect();
        // A dock tab let go over the layout tab row (whole_layout_strip) is no dock move. Keep the
        // layout as it was before egui_dock moves the pane, then a 3D view becomes its own tab.
        if let Some(pane) = ctx.dragged_id().and_then(|id| dock::dragged_pane(&self.dock, id)) {
            self.dock_drag = Some(pane);
        }
        let strip_drop = dock::layout_strip_rect(&self.dock).filter(|strip| ctx.input(|i| i.pointer.any_released()
            && i.pointer.interact_pos().is_some_and(|p| strip.contains(p))));
        let dock_before = strip_drop.and(self.dock_drag).map(|pane| (pane, self.dock.clone()));
        let mut dock_state = self.dock.clone();
        let style = dock::style(&ctx.style());
        let dock_enabled = self.dirty_prompt.is_none();
        let shown = dock::shown_tabs(&dock_state);
        let mut tabs = Tabs { title_family: theme::title_family(ctx), app: self, ssh_actions: Vec::new(), action: None, ws_action: None, pressed_view: None, closed_view: None, open, lone, tags: Default::default(), shown, order, ed_action: None, anatomy: None };
        let area = egui::CentralPanel::default()
            .frame(egui::Frame::none())
            .show(ctx, |ui| {
                if !dock_enabled { ui.disable(); }
                let _span=crate::platform::bench_timing::span("egui.dock_layout");
                DockArea::new(&mut dock_state)
                    .id(egui::Id::new("panes"))
                    .style(style)
                    .show_add_buttons(false)
                    .show_window_close_buttons(dock_enabled)
                    .show_inside(ui, &mut tabs);
                if let Some(mut ui) = tabs.anatomy.take() {
                    let _span = crate::platform::bench_timing::span_view(Pane::Anatomy.title(), Some(tabs.app.active));
                    tabs.app.anatomy_tab(&mut ui);
                }
            })
            .response
            .rect;
        let (action, ws_action) = (tabs.action.take(), tabs.ws_action.take());
        let (pressed_view, closed_view) = (tabs.pressed_view, tabs.closed_view);
        let ed_action = tabs.ed_action.take();
        let ssh_actions = std::mem::take(&mut tabs.ssh_actions);
        // GRAPH left the screen, or shows another view, with a menu open: nothing would close it,
        // and an open menu keeps every key.
        let graph_drawn = (0..MAX_VIEWS).find(|&k| !self.views[k].graph.hidden(ctx));
        if std::mem::replace(&mut self.graph_drawn, graph_drawn).is_some_and(|was| Some(was) != graph_drawn) {
            ctx.memory_mut(|memory| memory.close_popup());
        }
        for view in &mut self.views {
            if view.graph.hidden(ctx) { view.graph.off_screen(); }
        }
        let graph_was_front = dock::graph_in_front(&self.dock);
        let drawn = std::mem::replace(&mut self.dock, dock_state);
        if !dock::shown_tabs(&self.dock).contains(&Pane::Anatomy) {
            self.anatomy.panel_rect = None;
        }
        self.dock_area = area;
        // egui_dock may skip the moving tab's button on drop. Match the actual moved pane.
        if let Some(pane) = self.dock_drag.filter(|_| self.action_log.on() && dock_before.is_none() && ctx.input(|i| i.pointer.primary_released())) {
            if drawn.find_tab(&pane) != self.dock.find_tab(&pane) {
                self.remember_app_source("layout", ActionSource::user(By::Mouse, Some(Via::Panel)));
            }
        }
        // Closed by their × (or their window's), or from the tab's menu.
        if dock_before.is_none() && Pane::PANELS.iter().any(|p| dock::has(&drawn, *p) && !dock::has(&self.dock, *p)) {
            let source = action_queue::window_close_source(ctx);
            self.remember_app_source("layout", source);
            self.with_source(source, |app| app.panels_closed(&drawn));
        }
        // Its tab clicked: room for it, and the floating graph goes or comes.
        if dock::graph_in_front(&self.dock) != graph_was_front {
            let places = self.settings.panel_places.get_or_insert_default();
            dock::widen_first_look(&mut self.dock, places.get(Pane::Graph), area);
            if !graph_was_front && places.get(Pane::Graph) == Some(&dock::PanelPlace::BesideExplorer) { places.take(Pane::Graph); }
            ctx.request_repaint();
        }
        let mut view_to_new_tab = None;
        if let Some((pane, before)) = dock_before {
            self.dock = before;
            if let Pane::View(k) = pane { view_to_new_tab = Some(usize::from(k)); }
        }
        if !ctx.input(|i| i.pointer.any_down()) { self.dock_drag = None; }
        if let Some(rect) = dock::layout_strip_rect(&self.dock).filter(|_| self.capture.is_none()) {
            if let Some(regions) = &mut self.shot_regions {
                regions.record("Layout Tabs", rect);
            }
            let strip = layout_strip_layer();
            let actions = egui::Area::new(strip.id)
                // Command screenshots need the final tab colors even on a fast first load.
                .fade_in(self.auto.is_none())
                .order(strip.order)
                .fixed_pos(rect.min)
                .show(ctx, |ui| {
                    ui.set_min_width(rect.width());
                    ui.set_max_width(rect.width());
                    key_focus::region(ui, rect, key_focus::Target::Blocked);
                    let rename_shortcut = key_focus::target(ctx) != key_focus::Target::Workspace
                        && !ctx.input(|i| i.pointer.any_pressed()) && !crate::ui::explorer::menu::is_open(ctx);
                    ui.add_enabled_ui(self.dirty_prompt.is_none(), |ui|
                        self.layout_strip.show_sourced(ui, &self.layout_tabs, rename_shortcut)).inner
                }).inner;
            for (action, source) in actions { self.with_source(source, |app| app.layout_strip_action(ctx, action)); }
        } else {
            self.layout_strip.wheel.clear_region();
        }
        // A click on a view's tab or inside a view makes it the active one.
        let focused = self.dock.find_active_focused().map(|(_, t)| *t);
        if self.dirty_prompt.is_none() && focused != self.focused_tab {
            self.focused_tab = focused;
            if let Some(Pane::View(k)) = focused {
                let source = self.action_log.tab_source.filter(|(view, _)| *view == k).map(|(_, source)| source)
                    .or_else(|| (pressed_view == Some(usize::from(k))).then(|| ActionSource::user(By::Mouse, Some(Via::Scene)).scene(ctx, true)))
                    .unwrap_or_else(ActionSource::program);
                self.with_source(source, |app| app.activate(usize::from(k)));
            }
        }
        if let Some(k) = pressed_view.filter(|_| self.dirty_prompt.is_none()) {
            if k != self.active {
                self.with_source(ActionSource::user(By::Mouse, Some(Via::Scene)).scene(ctx, true), |app| app.activate(k));
            }
        }
        if let Some(k) = closed_view {
            let source = action_queue::window_close_source(ctx);
            self.with_source(source, |app| app.close_view(k));
        }
        if let Some(k) = view_to_new_tab {
            self.with_source(ActionSource::user(By::Mouse, Some(Via::Panel)), |app| app.move_view_to_new_tab(k));
        }
        if std::mem::take(&mut self.graph_to_panel) {
            self.set_graph_float(false);
        }
        self.after_comments_tab(now, ctx);
        // A type clicked on the strip: that type for its comment, and the strip closes.
        if let Some((t, source)) = self.strip_pick.take() {
            // Kept open while its text is being typed.
            let strip = if self.strip_writing() { self.type_strip.clone() } else { self.type_strip.take() };
            if let Some(s) = strip.filter(|s| !s.shot) {
                if self.views[s.slot].file_id == s.file_id {
                    self.with_source(source, |app| app.set_comment_type(ctx, s.slot, s.id, &t));
                }
            }
        }
        if self.type_strip.as_ref().and_then(|s| s.note.as_ref()).is_some_and(|n| n.store) {
            self.finish_strip_note(ctx);
        }
        let deck_action = self.deck_action.take().filter(|_| self.dirty_prompt.is_none());
        match deck_action {
            Some((slot, DeckAction::MakeComment, source)) => self.with_source(source, |app| app.make_comment(ctx, slot)),
            Some((slot, DeckAction::DeleteComment(id), source)) => self.with_source(source, |app| app.delete_comment(ctx, slot, id)),
            Some((_, DeckAction::GotoComment(_), _)) | None => {}
        }
        self.apply(action, now);
        if let Some((slot, uid)) = self.marker_click.take().filter(|_| self.dirty_prompt.is_none()) { self.with_source(ActionSource::user(By::Mouse, Some(Via::Scene)).scene(ctx, false), |app| app.label_sample(ctx, slot, uid)); }
        self.apply_scene_marker_menu(ctx);
        if let Some((source, a)) = ws_action {
            self.with_source(source, |app| app.explorer_action(ctx, a));
        }
        if let Some((source, a)) = ed_action {
            self.with_source(source, |app| app.editor_action(ctx, a));
        }
        let probe_row = self.remote.probe_row.take();
        for (source, action) in ssh_actions.into_iter().chain(probe_row.map(|a| (crate::model::action_source::ActionSource::program(), a))) {
            self.with_source(source, |app| app.remote_action(ctx, action));
        }
        // A name tag of a laid-over view clicked: hide / show, ✕ = take it off.
        // (The press on the tag chose its view above, `pressed_view`.)
        if let Some(source) = self.apply_view_overlays.take() {
            self.with_source(source, |app| app.lay_picked_views(ctx));
        }
        if let Some((slot, which, close, source)) = self.overlay_click.take() {
            self.with_source(source, |app| app.name_tag_click(slot, which, close));
        }
        // Explorer file being dragged: its name follows the pointer.
        if let (Some(file), Some(p)) = (egui::DragAndDrop::payload::<explorer::FileDrag>(ctx), ctx.pointer_hover_pos()) {
            let name = file.0.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("file_drag")));
            let galley = painter.layout_no_wrap(name, egui::FontId::proportional(13.0), theme::TEXT);
            let r = egui::Rect::from_min_size(p + egui::vec2(14.0, 10.0), galley.size() + egui::vec2(16.0, 8.0));
            painter.rect_filled(r, 4.0, theme::PANEL_BG);
            painter.rect_stroke(r, 4.0, egui::Stroke::new(1.0_f32, theme::ACTIVE_VIEW));
            painter.galley(r.min + egui::vec2(8.0, 4.0), galley, theme::TEXT);
        }
        if let Some((slot, zone, path)) = self.file_drop.take() {
            egui::DragAndDrop::clear_payload(ctx);
            self.with_source(ActionSource::user(By::Mouse, Some(Via::FileDrop)), |app| app.drop_file(ctx, slot, zone, path));
        }
        let label = self.view().data.as_ref().and_then(|_| self.view_label(self.active, &self.open_views()));
        let title = crate::platform::version::window_title(label.as_deref());
        if title != self.window.title_shown {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.window.title_shown = title;
        }

        let restart = self.small_windows(ctx, area, hotkey_open);
        if !self.desktop_hover.paths.is_empty() { self.paint_desktop_drop(ctx); }
        if let Some(regions) = &mut self.shot_regions {
            regions.freeze();
        }
        // Current click geometry and higher-priority widgets settle before destructive keys.
        self.end_escape(ctx);
        key_focus::finish_frame(ctx);
        self.settle_cell_focus(ctx, true);
        self.comment_type_hotkey(ctx);
        self.graph_fit_keys(ctx);
        self.comment_list_keys(ctx);
        self.editor_list_keys(ctx);
        self.workspace_list_keys(ctx);
        let focus = key_focus::target(ctx);
        if let Some(stroke) = (tab_keys && focus != key_focus::Target::Workspace && !key_focus::keys_blocked(ctx)).then(|| exact_key(ctx, Key::F2, false, false, false)).flatten() {
            if let Some(id) = self.layout_tabs.active_id() { if self.layout_strip.begin_rename(&self.layout_tabs, id) {
                self.log_action_from(stroke.source(), "tab_rename_start", "Rename layout tab", || serde_json::json!({"id":id}));
            } }
        }
        if let Some(stroke) = (global_keys && focus != key_focus::Target::Editors && !key_focus::keys_blocked(ctx)
            && self.view().data.is_some() && self.dirty_prompt.is_none() && self.hold.is_none() && self.comment_edit.is_none()).then(|| exact_key(ctx, Key::S, true, false, false)).flatten() {
            self.with_source(stroke.source(), |app| app.save_markers(ctx, app.active, false, false));
        }
        self.marker_focus_keys(ctx);
        self.follow_scene_key(ctx);
        // Last: what a person changed this frame becomes an undo action (`app/history/undo.rs`).
        self.log_frame_end(ctx);
        // Record Restart on the clicked tab before exit checks can reveal a hidden edit.
        if let Some(button) = restart {
            if self.dirty_prompt.is_some() {
                self.updater.cancel_restart();
            } else {
                self.with_source(widget_source(&button, Via::Button), |app| app.request_exit(ctx));
            }
        }
        self.observe_frame(ctx);
        self.suspend_pattern_build_if_busy();
        let local_progress = self.explorer.progress.has_work();
        if local_progress || self.remote.manager.progress_visible() {
            let minimized = ctx.input(|input| input.viewport().minimized).unwrap_or(false);
            let opening = self.views.iter().any(|v| v.loading.is_some() || v.overlay_loading()
                || v.waiting_shared_path().is_some()) || self.hidden_file_work_pending();
            if local_progress {
                self.explorer.progress.finish_frame(ctx, minimized || opening);
            }
            self.remote.manager.finish_progress_frame(minimized || opening);
        }
        self.finish_launch_frame(ctx);
        self.poll_recordings(ctx);
        self.publish_window(ctx);
        if !self.painted_markers.is_empty() { ctx.request_repaint(); }
        if let Some(drag) = self.orbit.as_mut() {
            if self.views.iter().any(|v| v.pb.playing || v.loading.is_some() || v.edit_refresh.is_some()
                || v.overlay_loading() || v.analog_rx.is_some())
                || ctx.will_discard() || self.active != drag.slot {
                self.orbit = None;
            } else {
                drag.capture(ctx);
            }
        }
    }
}
