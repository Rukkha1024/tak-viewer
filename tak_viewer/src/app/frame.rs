//! One frame of the window: order of polling, keys, bars, docked panes and floating windows.
use super::*;
use egui_dock::DockArea;

/// Draws each pane inside its dock tab (the layout itself is in `ui/dock.rs`).
struct Tabs<'a> {
    title_family: egui::FontFamily,
    app: &'a mut TakViewerApp,
    ssh_actions: Vec<crate::storage::ssh::SshAction>,
    action: Option<Action>,
    ws_action: Option<WsAction>,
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
    ed_action: Option<crate::ui::explorer::open_editors::EditorAction>,
}

impl Tabs<'_> {
    /// A 3D view's tab text: its file name ("…" while reading).
    fn view_title(&self, k: usize) -> Option<String> {
        let label = self.app.view_label(k, &self.open)?;
        Some(if self.app.views[k].loading.is_some() { format!("{label} …") } else { label })
    }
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
            app.anatomy_tab(ui);
            return;
        }
        if self.open.is_empty() && !matches!(tab, Pane::Empty | Pane::LayoutTabs | Pane::Explorer) {
            crate::ui::empty::panel(ui, *tab);
            return;
        }
        match tab {
            Pane::LayoutTabs => return,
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
                return;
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
                return;
            }
            Pane::Explorer => {
                // OPEN EDITORS on top (`ui/explorer/open_editors.rs`), the WORKSPACE tree under it.
                let groups = app.editor_groups(&self.order);
                app.editor_selection.retain(&crate::ui::explorer::open_editors::displayed_rows(&groups));
                if let Some(a) = crate::ui::explorer::open_editors::show(ui, &groups, app.workspace.is_full(), &mut app.explorer.editors_collapsed, &app.editor_selection) {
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
                let open_files: Vec<_> = groups.iter().flat_map(|g| &g.entries).map(|e| e.path.clone()).collect();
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
                let reserve = crate::ui::explorer::ssh::desired_height(&app.ssh).min((available * 0.7).max(22.0));
                let workspace_h = (available - reserve).max(26.0);
                let max = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(ui.available_width(), workspace_h));
                ui.allocate_new_ui(egui::UiBuilder::new().max_rect(max), |ui| {
                    if let Some(a) = explorer::show(ui, &mut app.workspace, current.as_deref(), &others, &mut app.explorer, &mut app.ssh, options) {
                        self.ws_action = Some(a);
                    }
                });
                self.ssh_actions = app.ssh_section(ui);
                // Folders the Explorer expanded to show the open file are no action of their own
                // (a folder added in the same frame still is).
                if let Some(before) = revealing.filter(|_| app.explorer.reveal.is_none()) {
                    let added: Vec<PathBuf> = app.explorer.folds().0.difference(&before).cloned().collect();
                    app.history.absorb_expanded(added);
                }
                return;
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
                return;
            }
            Pane::Markersets => {
                app.markersets_tab(ui);
                return;
            }
            Pane::Labels | Pane::Labeling => {
                app.labeling_tab(ui);
                return;
            }
            Pane::EditTools => {
                app.edit_tools_tab(ui);
                return;
            }
            _ => {}
        }
        let v = &mut app.views[app.active];
        let Some(d) = &v.data else {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                ui.label(RichText::new("Open a take to start.").color(theme::TEXT_DIM));
            });
            return;
        };
        let frame = v.pb.frame;
        let action = match tab {
            Pane::Selected => {
                ui.add_space(4.0);
                panels::selected_pane(ui, d, frame, &v.selected, v.primary, v.measurement(app.settings.scene.measurements))
            }
            Pane::Graph => {
                // `--device-pane-size`: only this much of the pane.
                let action = if let Some(size) = crate::model::graph_cells::PROBE.get().and_then(|p| p.pane) {
                    let rect = egui::Rect::from_min_size(ui.cursor().min, size.into());
                    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(rect), |ui| app.graph_tab(ui)).inner
                } else {
                    app.graph_tab(ui)
                };
                if let Some(action) = action {
                    self.action = Some(action);
                }
                return;
            }
            Pane::Empty | Pane::LayoutTabs | Pane::View(_) | Pane::Explorer | Pane::Comments | Pane::Labels | Pane::Labeling | Pane::Markersets | Pane::EditTools | Pane::Devices | Pane::Anatomy => None,
        };
        if action.is_some() {
            self.action = action;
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

    fn on_tab_button(&mut self, tab: &mut Pane, response: &egui::Response) {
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
        self.log_frame_begin(ctx);
        if self.orbit_frame(ctx) {
            self.log_frame_end(ctx);
            return;
        }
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
            self.updater.show(ctx, self.others_open, false, None);
            return;
        }
        // A subsequent frame starts only after the preceding frame was handed to the
        // renderer. A repeated sizing pass instead replaces the previous pass's candidates.
        if ctx.output(|output| output.num_completed_passes == 0) {
            for paint in self.painted_markers.drain(..) {
                if let Some(request) = paint.finish() { self.ssh.markers_painted(request); }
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
            self.request_exit(ctx);
        }
        // All graphs share one new lane picture per frame, also over its passes (they have the same
        // input time), until `GraphFrame` ends it.
        self.graph_put_off = graph::start_frame(now.to_bits());
        let _graph_frame = GraphFrame;
        self.watch_other_windows(ctx);

        if ctx.input(|i| !i.raw.hovered_files.is_empty() || !i.raw.dropped_files.is_empty())
            || !self.desktop_hover.paths.is_empty() || self.desktop_hover.position.is_some() {
            self.read_desktop_drop(ctx);
        }
        let global_keys = !hotkey_open && !self.typing(ctx) && self.dirty_prompt.is_none() && self.hold.is_none() && self.comment_edit.is_none()
            && self.capture.is_none() && !self.scene_marker_menu.is_open()
            && !crate::ui::explorer::menu::is_open(ctx)
            && !ctx.input(|input| input.key_down(Key::M)) && !ctx.memory(|m| m.any_popup_open());
        if global_keys && exact_key(ctx, Key::O, true, true, false) {
            self.pick_folder();
        }
        if global_keys && exact_key(ctx, Key::O, true, false, false) {
            self.pick_file(ctx, false);
        }
        if global_keys && exact_key(ctx, Key::L, true, false, false) {
            self.open_path_dialog();
        }
        let tab_keys = global_keys && self.capture.is_none();
        if tab_keys && exact_key(ctx, Key::T, true, true, false) { self.reopen_layout_item_with_context(ctx); }
        if tab_keys && exact_key(ctx, Key::T, true, false, false) { self.new_layout_tab(); }
        if tab_keys && (exact_key(ctx, Key::Tab, true, true, false) || exact_key(ctx, Key::PageUp, true, false, false)) {
            self.step_layout_tab(-1);
        }
        if tab_keys && (exact_key(ctx, Key::Tab, true, false, false) || exact_key(ctx, Key::PageDown, true, false, false)) {
            self.step_layout_tab(1);
        }
        if tab_keys && key_focus::target(ctx) != key_focus::Target::Workspace
            && !ctx.input(|i| i.pointer.any_pressed()) && exact_key(ctx, Key::F2, false, false, false) {
            if let Some(id) = self.layout_tabs.active_id() { self.layout_strip.begin_rename(&self.layout_tabs, id); }
        }
        // Side toggles (VS Code keys). Ctrl+Alt+B first: Ctrl+B also matches it.
        for (key, alt, side) in [(Key::B, true, Side::Right), (Key::B, false, Side::Left), (Key::J, false, Side::Bottom)] {
            if global_keys && exact_key(ctx, key, true, false, alt) && self.capture.is_none() {
                self.toggle_side(side);
            }
        }
        if global_keys {
            if exact_key(ctx, Key::PageDown, false, false, false) {
                self.step_file(ctx, 1);
            }
            if exact_key(ctx, Key::PageUp, false, false, false) {
                self.step_file(ctx, -1);
            }
        }

        // Folder listings finished? Changes the folder watcher found on disk swap in here too;
        // then the watcher gets the folders shown expanded (only when they changed) and whether
        // the window is minimized (no re-reading then; egui `None` = not minimized).
        self.workspace.poll();
        self.workspace.poll_remote(&mut self.ssh);
        if self.workspace.is_watching() {
            let minimized = ctx.input(|i| i.viewport().minimized).unwrap_or(false);
            self.workspace.set_minimized(minimized);
            explorer::keep_watch(&mut self.explorer, &mut self.workspace);
        }
        if self.workspace.is_loading() || self.ssh.is_busy() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }

        if !hotkey_open && self.labeling_reorder && self.dirty_prompt.is_none() && self.hold.is_none()
            && self.comment_edit.is_none() && !self.scene_marker_menu.is_open()
            && exact_key(ctx, Key::Escape, false, false, false)
        {
            self.log_action("label_reorder", "Finished label order editing", || serde_json::json!({"enabled": false}));
            self.labeling_reorder = false;
            ctx.memory_mut(|memory| memory.close_popup());
            egui::DragAndDrop::clear_payload(ctx);
        } else if !hotkey_open && self.ssh.is_busy() && !matches!(key_focus::target(ctx), key_focus::Target::Workspace | key_focus::Target::Editors)
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.log_action("ssh", "Canceled SSH work", || serde_json::json!({"command": "Cancel"}));
            self.ssh.cancel_all();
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
        self.poll_exit_wait(ctx);
        self.update_body_values(ctx);

        self.apply_ssh_demo(ctx);
        if !self.poll_command_output(ctx) {
            self.drive_auto_shot(ctx, now);
            self.drive_capture(ctx, now);
        }
        self.explorer.progress.begin_frame();
        self.ssh.begin_progress_frame();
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
        if global_keys && exact_key(ctx, Key::S, true, true, false) {
            self.start_menu_capture();
        }
        self.log_playback_edges(ctx);
        // A reverse-playback screenshot holds its initial frame for a repeatable picture.
        if !self.auto.as_ref().is_some_and(|shot| shot.reverse_playing && shot.stage > 0) {
            // Every view plays on its own (no frame matching between views).
            for k in self.open_views() {
                let pb = &mut self.views[k].pb;
                let before = pb.frame;
                if pb.tick(now) || pb.playing {
                    ctx.request_repaint();
                }
                self.log_playback_tick(k, before);
            }
        }
        self.close_hold_on_wrap(ctx);
        if (self.settings.scene.anatomy && (self.auto.is_some() || self.capture.is_some()
            || self.marker_ui[self.active].pattern_painted_file == Some(self.views[self.active].file_id)))
            || (!self.settings.scene.anatomy && self.anatomy_driver.is_some()) {
            self.update_anatomy(ctx);
            #[cfg(windows)]
            if self.auto.is_none() && self.capture.is_none() && self.settings.scene.anatomy {
                let v = self.view();
                if let Some(scene) = &v.anatomy {
                    scene.measure_device(ctx, v.cam.view(v.scene_rect), v.scene_rect);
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
        for v in &mut self.views {
            v.scene_rect = egui::Rect::NOTHING;
            v.graph_rect = None;
            v.plate_rect = None;
        }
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
        let mut tabs = Tabs { title_family: theme::title_family(ctx), app: self, ssh_actions: Vec::new(), action: None, ws_action: None, pressed_view: None, closed_view: None, open, lone, tags: Default::default(), shown, order, ed_action: None };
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
        self.dock_area = area;
        // Closed by their × (or their window's), or from the tab's menu.
        if dock_before.is_none() && Pane::PANELS.iter().any(|p| dock::has(&drawn, *p) && !dock::has(&self.dock, *p)) {
            self.panels_closed(&drawn);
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
            let actions = egui::Area::new(egui::Id::new("whole_layout_strip"))
                // Command screenshots need the final tab colors even on a fast first load.
                .fade_in(self.auto.is_none())
                .order(egui::Order::Foreground)
                .fixed_pos(rect.min)
                .show(ctx, |ui| {
                    ui.set_min_width(rect.width());
                    ui.set_max_width(rect.width());
                    key_focus::region(ui, rect, key_focus::Target::Blocked);
                    let rename_shortcut = key_focus::target(ctx) != key_focus::Target::Workspace
                        && !ctx.input(|i| i.pointer.any_pressed()) && !crate::ui::explorer::menu::is_open(ctx);
                    ui.add_enabled_ui(self.dirty_prompt.is_none(), |ui|
                        self.layout_strip.show(ui, &self.layout_tabs, rename_shortcut)).inner
                }).inner;
            for action in actions { self.layout_strip_action(ctx, action); }
        } else {
            self.layout_strip.wheel.clear_region();
        }
        // A click on a view's tab or inside a view makes it the active one.
        let focused = self.dock.find_active_focused().map(|(_, t)| *t);
        if self.dirty_prompt.is_none() && focused != self.focused_tab {
            self.focused_tab = focused;
            if let Some(Pane::View(k)) = focused {
                self.activate(usize::from(k));
            }
        }
        if let Some(k) = pressed_view.filter(|_| self.dirty_prompt.is_none()) {
            if k != self.active {
                self.activate(k);
            }
        }
        if let Some(k) = closed_view {
            self.close_view(k);
        }
        if let Some(k) = view_to_new_tab {
            self.move_view_to_new_tab(ctx, k);
        }
        if std::mem::take(&mut self.graph_to_panel) {
            self.set_graph_float(false);
        }
        self.after_comments_tab(now, ctx);
        // A type clicked on the strip: that type for its comment, and the strip closes.
        if let Some(t) = self.strip_pick.take() {
            // Kept open while its text is being typed.
            let strip = if self.strip_writing() { self.type_strip.clone() } else { self.type_strip.take() };
            if let Some(s) = strip.filter(|s| !s.shot) {
                if self.views[s.slot].file_id == s.file_id {
                    self.set_comment_type(ctx, s.slot, s.id, &t);
                }
            }
        }
        if self.type_strip.as_ref().and_then(|s| s.note.as_ref()).is_some_and(|n| n.store) {
            self.finish_strip_note(ctx);
        }
        let deck_action = self.deck_action.take().filter(|_| self.dirty_prompt.is_none());
        match deck_action {
            Some((slot, DeckAction::MakeComment)) => self.make_comment(ctx, slot),
            Some((slot, DeckAction::DeleteComment(id))) => self.delete_comment(ctx, slot, id),
            Some((_, DeckAction::GotoComment(_))) | None => {}
        }
        self.apply(action, now);
        if let Some((slot, uid)) = self.marker_click.take().filter(|_| self.dirty_prompt.is_none()) { self.label_sample(ctx, slot, uid); }
        self.apply_scene_marker_menu(ctx);
        if let Some(a) = ws_action {
            self.explorer_action(ctx, a);
        }
        if let Some(a) = ed_action {
            self.editor_action(ctx, a);
        }
        let probe_row = self.ssh_probe_row.take();
        for action in ssh_actions.into_iter().chain(probe_row) {
            self.remote_action(ctx, action);
        }
        // A name tag of a laid-over view clicked (plan step 7): hide / show, ✕ = take it off.
        // (The press on the tag chose its view above, `pressed_view`.)
        if std::mem::take(&mut self.apply_view_overlays) { self.lay_picked_views(ctx); }
        if let Some((slot, which, close)) = self.overlay_click.take() {
            self.name_tag_click(slot, which, close);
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
            self.drop_file(ctx, slot, zone, path);
        }
        let label = self.view().data.as_ref().and_then(|_| self.view_label(self.active, &self.open_views()));
        let title = crate::platform::version::window_title(label.as_deref());
        if title != self.title_shown {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title_shown = title;
        }

        if let Some(e) = self.error.clone() {
            let mut open = true;
            egui::Window::new("파일을 열 수 없어요").open(&mut open).order(egui::Order::Tooltip).pivot(egui::Align2::CENTER_CENTER).default_pos(ctx.screen_rect().center()).collapsible(false).show(ctx, |ui| {
                ui.label(e);
            });
            if !open {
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
            self.show_warnings = open;
        }
        if let Some(mut text) = self.path_input.take() {
            let mut open = true;
            let mut submit = false;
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
                    submit = true;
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
                                submit = true;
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
                    if ui.button("Open").clicked() {
                        submit = true;
                    }
                });
            });
            if submit && !text.trim().is_empty() {
                let p = workspace::resolve_path(&text);
                if p.is_dir() {
                    let name = std::mem::take(&mut self.path_name);
                    if self.open_workspace(p.clone()) && !name.trim().is_empty() {
                        self.workspace.set_name(&p, &name);
                    }
                } else if p.exists() {
                    self.open_any(ctx, p);
                } else {
                    self.error = Some(format!("경로를 찾을 수 없어요:\n{}", p.display()));
                }
            } else if open {
                self.path_input = Some(text);
            }
        }
        if let Some((dir, lines)) = self.capture_done.clone() {
            let mut open = true;
            egui::Window::new("Captures Saved").id(egui::Id::new("캡처를 저장했어요")).open(&mut open).collapsible(false).default_width(560.0).show(ctx, |ui| {
                for l in &lines {
                    ui.label(l);
                }
                if let Some(dir) = &dir {
                    ui.horizontal(|ui| {
                        if ui.button("Open Folder").clicked() {
                            self.log_action("capture_open_folder", "Opened capture folder", ||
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
                            if ui.button("Copy WSL Path").clicked() {
                                ctx.output_mut(|o| o.copied_text = w);
                            }
                        }
                    });
                }
            });
            if !open {
                self.capture_done = None;
            }
        }
        if let Some(msg) = self.notice.clone() {
            let mut open = true;
            egui::Window::new("Notice").id(egui::Id::new("알림")).open(&mut open).order(egui::Order::Tooltip).pivot(egui::Align2::CENTER_CENTER).default_pos(ctx.screen_rect().center()).collapsible(false).default_width(460.0).show(ctx, |ui| {
                ui.label(msg);
            });
            if !open {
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
                self.log_action("hotkey_settings", "Changed Comment shortcuts",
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
            let mut hotkey_opened = false;
            let mut channel_catalog = BTreeMap::<String, (String, usize)>::new();
            let all_views = self.views.iter().chain(
                self.layout_tabs.tabs().iter().filter_map(|tab| tab.layout.as_ref()).flat_map(|layout| layout.views.iter()),
            );
            for data in all_views.filter_map(|view| view.data.as_ref()) {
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
                    hotkey_opened = ui.button("Hotkey…").clicked();
                    ui.label(RichText::new("Open keyboard shortcuts for Comment types and viewer.").size(11.0).color(theme::TEXT_DIM));
                });
                ui.separator();
                ui.label(RichText::new("Floating Graphs").color(theme::TEXT_DIM));
                ui.horizontal(|ui| {
                    ui.label("Graph Background");
                    ui.add(egui::Slider::new(&mut self.settings.graph_opacity, 0..=100).suffix(" %"));
                });
                ui.label(RichText::new("0% is clear. 100% hides what is behind. Click the number to type.").small().color(theme::TEXT_DIM));
                ui.add_space(4.0);
                if ui.button(format!("Reset ({}%)", graph_float::DEFAULT_OPACITY)).clicked() {
                    self.settings.graph_opacity = graph_float::DEFAULT_OPACITY;
                }
                self.show_comment_type_settings(ui);
                crate::ui::channel_names::show(ui, channel_catalog, &mut self.settings.channel_names);
                marker_order_action = crate::ui::marker_order::show(ui, &order_summary, can_reset_order);
                if order_preview {
                    ui.scroll_to_cursor_animation(Some(egui::Align::BOTTOM), egui::style::ScrollAnimation::none());
                }
            });
            if let (Some(window), Some(regions)) = (window, &mut self.shot_regions) {
                regions.record("Settings", window.response.rect);
            }
            if names_before != self.settings.channel_names { self.observe(true); }
            match marker_order_action {
                Some(crate::ui::marker_order::Action::GoToLabeling) => {
                    self.start_labeling_reorder();
                    open = false;
                }
                Some(crate::ui::marker_order::Action::UseFileOrder) => self.clear_marker_orders(),
                None => {}
            }
            if hotkey_opened {
                self.log_menu("Settings", "Hotkey…");
                self.hotkey_window.open();
                self.hold = None;
                open = false;
            }
            if !open { self.close_comment_type_settings(); }
            self.show_settings = open;
        }
        if self.show_help {
            crate::ui::help_window::show(ctx, &mut self.show_help, area);
        }
        if self.show_anatomy_about { self.anatomy_about(ctx); }
        let update_preview = self.update_preview();
        let can_restart = self.dirty_prompt.is_none() && self.progress_job.is_none();
        if self.updater.show(ctx, self.others_open, can_restart, update_preview) {
            self.request_exit(ctx);
        }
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
        if tab_keys && focus != key_focus::Target::Workspace && !key_focus::keys_blocked(ctx)
            && exact_key(ctx, Key::F2, false, false, false) {
            if let Some(id) = self.layout_tabs.active_id() { self.layout_strip.begin_rename(&self.layout_tabs, id); }
        }
        if global_keys && focus != key_focus::Target::Editors && !key_focus::keys_blocked(ctx)
            && self.view().data.is_some() && self.dirty_prompt.is_none() && self.hold.is_none() && self.comment_edit.is_none()
            && exact_key(ctx, Key::S, true, false, false) {
            self.save_markers(ctx, self.active, false, false);
        }
        self.marker_focus_keys(ctx);
        self.follow_scene_key(ctx);
        // Last: what a person changed this frame becomes an undo action (`app/history/undo.rs`).
        self.log_frame_end(ctx);
        self.observe_frame(ctx);
        self.suspend_pattern_build_if_busy();
        let local_progress = self.explorer.progress.has_work();
        if local_progress || self.ssh.progress_visible() {
            let minimized = ctx.input(|input| input.viewport().minimized).unwrap_or(false);
            let opening = self.views.iter().any(|v| v.loading.is_some() || v.overlay_loading()
                || v.waiting_shared_path().is_some()) || self.hidden_file_work_pending();
            if local_progress {
                self.explorer.progress.finish_frame(ctx, minimized || opening);
            }
            self.ssh.finish_progress_frame(minimized || opening);
        }
        self.finish_launch_frame(ctx);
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
