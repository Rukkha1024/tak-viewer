//! A 3D view: scene, floating graphs, playback bar and the cheap repaint during a paused orbit.
use super::*;
use crate::ui::playback::CommentBar;
use crate::model::action_source::{ActionSource, By, Via, unknown_source};
use crate::model::views::FitTo;

// During a paused right drag only one scene changes. Keep the rest of the paint
// lists, including shapes in front of that scene (tags, graphs, and selection border).
pub(super) struct OrbitFrame {
    pub(super) slot: usize,
    owner: egui::Id,
    layer: egui::LayerId,
    scene: std::ops::Range<usize>,
    screen: egui::Rect,
    scale: f32,
    rect: egui::Rect,
    tag: egui::Vec2,
    covers: Vec<egui::Rect>,
    background: Option<egui::layers::GraphicLayers>,
    foreground: Vec<egui::epaint::ClippedShape>,
}

impl OrbitFrame {
    pub(super) fn capture(&mut self, ctx: &egui::Context) {
        let mut layers = ctx.graphics(Clone::clone);
        let list = layers.entry(self.layer);
        let original = std::mem::take(list);
        for (i, item) in original.all_entries().enumerate() {
            if i < self.scene.start {
                list.add(item.clip_rect, item.shape.clone());
            } else if i >= self.scene.end {
                self.foreground.push(item.clone());
            }
        }
        self.background = Some(layers);
    }

    fn accepts(&self, ctx: &egui::Context) -> bool {
        ctx.is_being_dragged(self.owner) && ctx.pixels_per_point() == self.scale
            && ctx.screen_rect() == self.screen && ctx.input(|input| {
                input.focused && !input.viewport().close_requested()
                    && input.pointer.secondary_down()
                    && !input.pointer.primary_down() && !input.pointer.middle_down()
                    && !input.events.is_empty() && input.events.iter().all(|event| {
                        matches!(event, egui::Event::PointerMoved(_) | egui::Event::MouseMoved(_))
                    })
            })
    }
}

/// Lines from markers to the body surface. They belong to the turning scene, and stay away while
/// the anatomy picture is not on screen or far behind this frame.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_marker_gaps(driver: Option<&crate::anatomy::driver::Driver>, v: &View, opts: &scene::SceneOptions,
    frame: i64, follow: Option<tak_core::geom::Vec3>, rect: egui::Rect, export: bool, painter: &egui::Painter) {
    if !opts.anatomy || !opts.anatomy_display.gap_lines || !v.anatomy.as_ref().is_some_and(|scene| {
        scene.frame.layer_visible.iter().any(|&layer| layer) && scene.frame_index == frame
            && (export || scene.status().near())
    }) { return; }
    let Some(driver) = driver else { return };
    let mut camera = v.cam;
    camera.pivot = follow.unwrap_or(camera.pivot);
    driver.draw_gaps(v, frame, &camera.view(rect), &painter.with_clip_rect(rect));
}

impl TakViewerApp {
    /// Motive Shift+F: zoom to fit all (applied when the 3D view size is known).
    pub(super) fn fit_all(&mut self) {
        self.fit_view_from(self.active, self.action_source());
    }

    pub(super) fn fit_view_from(&mut self, slot: usize, source: ActionSource) {
        let view = &mut self.views[slot];
        view.fit_all();
        if view.fit_pending {
            view.fit_source = self.action_log.request(source, "fit_request", "Fit whole view",
                || serde_json::json!({"view":slot+1,"file_id":view.file_id}));
        }
    }

    /// One 3D view tab: the 3D (framing, picking, click / box selection, click on a force plate)
    /// with its own playback bar under it and, floating over the 3D (`ui/graph/float.rs`), the
    /// selected marker's X / Y / Z graph (not while the graph is in the GRAPH pane) and the
    /// chosen plate's graph (the lanes Fx … Mz chosen for this view slot, once the forces are
    /// in). With `tag` (a view alone in its place)
    /// the 3D also covers the tab row and the tab is painted on it as a name tag; the real tab
    /// underneath still takes the drag, ✕ and click, the rest of the row is 3D (mouse and
    /// floating graphs) like the space below it.
    /// Pressing anywhere in it makes it the active view; with several views the
    /// active one has a blue edge around the 3D and its bar.
    pub(super) fn scene_tab(&mut self, ui: &mut egui::Ui, slot: usize, several: bool, tag: Option<dock::ViewTag>) -> bool {
        let body = ui.available_rect_before_wrap();
        let deck_top = (body.bottom() - playback::deck_height(body.width(), &self.views[slot].pb)).max(body.top());
        let deck_rect = egui::Rect::from_min_max(egui::pos2(body.left(), deck_top), body.max);
        let top = if tag.is_some() { body.top() - dock::TAB_H } else { body.top() };
        // The 3D on screen. It takes the mouse below the tab row (`input`) and in the row right
        // of the name tag (`row`); on the name tag the tab under it keeps the mouse.
        let rect = egui::Rect::from_min_max(egui::pos2(body.left(), top), egui::pos2(body.right(), deck_top));
        let rect = self.views[slot].watch_aspect.map_or(rect, |aspect| {
            let height = rect.height().min(rect.width() / aspect);
            egui::Rect::from_center_size(rect.center(), egui::vec2(height * aspect, height))
        });
        if let Some(regions) = &mut self.shot_regions {
            regions.record(format!("3D view {}", slot + 1), rect);
            regions.record(format!("timeline {}", slot + 1), deck_rect);
            if slot == self.active {
                regions.record("timeline", deck_rect);
            }
        }
        let input = egui::Rect::from_min_max(body.min, rect.max);
        let name_tag = tag.as_ref().map_or(egui::Rect::NOTHING, |t| t.rect);
        let row = tag.as_ref().map_or(egui::Rect::NOTHING, |t| egui::Rect::from_min_max(egui::pos2(t.rect.right(), rect.top()), egui::pos2(rect.right(), body.top())));
        let whole = rect.union(deck_rect);
        let capturing = self.capture.is_some();
        // Pictures show the 3D only: no name tag or blue edge while capturing.
        let tag = tag.filter(|t| !capturing && !t.dragged);
        let mut tag_size = tag.as_ref().map_or(egui::Vec2::ZERO, |t| t.rect.max - rect.min);
        // A file laid over this view: name tags 1 / 2 next to the file name tag (not
        // in pictures of a capture). The HUD and the floating graphs' tags keep clear of them.
        let overlay_tags = if capturing { None } else { self.overlay_tags(ui.ctx(), slot, rect, tag.as_ref().map(|t| t.rect)) };
        let mut name_tag = name_tag;
        if let Some(t) = &overlay_tags {
            tag_size = tag_size.max(t.area().max - rect.min);
            name_tag = if name_tag.is_positive() { name_tag.union(t.area()) } else { t.area() };
        }
        key_focus::region(ui, input, key_focus::Target::Scene(slot));
        key_focus::region(ui, row, key_focus::Target::Scene(slot));
        key_focus::region(ui, name_tag, key_focus::Target::Blocked);
        let chosen = several && slot == self.active && !capturing;
        let hud = self.capture.as_ref().filter(|_| slot == self.active).map(|c| c.hud_label());
        let legacy_capture = self.capture.as_ref().is_some_and(|c| c.plan.exit_when_done);
        let now = ui.input(|i| i.time);
        let make = self.comment_ready(slot);
        let can_delete = self.comment_target(slot).is_some();
        let held = self.hold.as_ref().filter(|h| h.slot == slot).map(|h| h.start);
        let editing = self.comment_edit.is_some();
        let working_enabled = !editing && self.hold.is_none() && !ui.input(|i| i.key_down(Key::M))
            && !capturing && self.dirty_prompt.is_none();
        let draft = self.frames_draft(slot);
        // The type strip of a comment just made in this view (not in pictures of a capture).
        let file_now = self.views[slot].file_id;
        let strip = self.type_strip.as_ref().filter(|s| s.slot == slot && s.file_id == file_now && !capturing).map(|s| {
            let buttons = playback::type_strip_rects(ui.ctx(), deck_rect, &self.comment_types.types);
            let note = playback::strip_note_rect(ui.ctx(), deck_rect, &buttons, s.note.is_some());
            (s.id, buttons, note)
        });
        let quick_available = self.quick_label_available(ui.ctx(), slot);
        let float = self.graph_floats() && !capturing;
        let mouse = ActionSource::user(By::Mouse, Some(Via::Scene));
        let mut camera_source = None;
        let v = &mut self.views[slot];
        if v.fit_pending {
            let fit_to = std::mem::take(&mut v.fit_to);
            if let Some((lo, hi)) = v.data.as_ref().and_then(|d| d.bounds) {
                let aspect = rect.width() / rect.height().max(1.0);
                // The whole take sets the side to look from. A closer fit moves in from there.
                v.cam.frame_box(v3(lo.x, 0.0_f32.min(lo.y), lo.z), hi, aspect);
                let closer = match fit_to {
                    FitTo::Take => None,
                    FitTo::Selected => v.selected_bounds(),
                    FitTo::Segment => v.segment_bounds().or_else(|| {
                        capture::fit_bounds(v.data.as_deref()?, v.pb.frame, Fit::Frame, &[])
                    }),
                };
                if let Some((lo, hi)) = closer { v.cam.fit_box(lo, hi, aspect); }
                if self.action_log.on() {
                    let source = v.fit_source.as_ref().map_or_else(ActionSource::program, |ticket| self.action_log.result_source(ticket));
                    self.action_log.emit(source, "fit_view", "Framed view",
                        serde_json::json!({"view":slot+1,"file_id":v.file_id,"camera":action_log::camera_json(v.cam)}));
                    camera_source = Some(source);
                }
            }
            v.fit_pending = false;
            v.preview_fit = (v.remote.is_none() && v.data.as_ref().is_some_and(|d| d.is_preview() || d.bounds.is_none())).then_some(v.cam);
            if v.preview_fit.is_none() { v.fit_source = None; }
        }
        v.scene_rect = rect;
        ui.ctx().data_mut(|d| d.insert_temp(playback::deck_rect_id(slot), deck_rect));
        // A press on this view (3D, bar or name tag), not on a menu or list popped over it.
        let press = ui.input(|i| if i.pointer.any_pressed() { i.pointer.press_origin() } else { None });
        let pressed = press.is_some_and(|p| whole.contains(p) && ui.ctx().layer_id_at(p).map_or(true, |l| l == ui.layer_id()));
        let scene_opts = &self.settings.scene;
        // The selected marker's graph and the chosen plate's graph float over this 3D (not in
        // pictures), anywhere in the 3D as drawn (tab row too, under the name tag).
        let gbox = &self.settings.graph_boxes[slot];
        let pbox = &self.settings.plate_boxes[slot];
        let pset = &self.settings.plate_channels[slot];
        let graph_marker = v.data.as_ref().and_then(|d| v.primary.filter(|m| float && *m < d.markers.len()));
        // No plate graph (and no note) while the forces are still loading. Its lanes: those
        // chosen for this view slot that the plate's device has.
        let graph_plate = v.data.as_ref().and_then(|d| {
            let pi = v.plate.filter(|p| !capturing && !d.is_preview() && !d.analog_pending && *p < d.plates.len())?;
            let offer = graph::lanes::plate_offer(d, pi);
            Some((pi, Kind::Plate { shown: pset.shown(offer), offer }))
        });
        v.graph_rect = graph_marker.filter(|_| !gbox.collapsed).map(|_| graph_float::open_rect(Kind::Marker, gbox, rect));
        v.plate_rect = graph_plate.filter(|_| !pbox.collapsed).map(|(_, kind)| graph_float::open_rect(kind, pbox, rect));
        let strip_rect = strip.as_ref().map(|(_, b, note)| playback::type_strip_rect(b).union(playback::type_strip_rect(&[*note])));
        let covers: Vec<egui::Rect> = v.graph_rect.into_iter().chain(v.plate_rect).chain(strip_rect).collect();
        // Whose markers are drawn (the laid-over file at the same place from the
        // first frame, `View::overlay_frame`).
        let follow_target = if capturing { None } else { v.update_follow_target() };
        let overlay_frames = std::array::from_fn::<_, { views::OVERLAY_LIMIT }, _>(|i| v.overlay_frame_at(i));
        let export = capturing || self.auto.is_some();
        let layers = scene::Layers {
            recording: self.action_log.on(),
            playing: v.pb.playing,
            export,
            own: v.shown[0] || !v.has_overlays(),
            anatomy: v.anatomy.as_ref().filter(|a| scene_opts.anatomy && a.file_id == v.file_id && {
                let index = v.data.as_ref().map_or(v.pb.frame, |d| d.display_frame(v.pb.frame));
                // A jump shows the nearest pose at once. The exact one follows. Files get only that.
                a.frame_index == index || (!export &&
                    crate::anatomy::nearby(a.file_id, a.frame_index, v.file_id, index, v.pb.rate))
            }),
            overlays: std::array::from_fn(|i| {
                let (o, f) = v.overlays[i].as_ref().zip(overlay_frames[i])?;
                v.shown[i + 1].then_some((o.data.as_ref(), f))
            }),
        };
        let own_shown = layers.own && v.data.is_some();
        let overlay_shown = layers.overlays.iter().any(Option::is_some) && v.data.is_some();
        let measurement = v.measurement(layers.own && scene_opts.measurements && !v.is_ssh_preview());
        let display_frame = v.data.as_ref().map_or(v.pb.frame, |data| data.display_frame(v.pb.frame));
        // The timeline below can move the cursor after this scene has painted.
        #[cfg(test)]
        ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new(("painted_frame", slot)), display_frame));
        let com = (scene_opts.center_of_mass && own_shown).then(|| self.com.frame(slot, v.file_id, display_frame)).flatten();
        for &cover in &covers {
            key_focus::region(ui, cover, key_focus::Target::Markers(slot));
        }
        let camera_before = self.action_log.on().then(|| v.cam);
        let out = ui
            .allocate_new_ui(egui::UiBuilder::new().max_rect(input), |ui| {
                let _span=crate::platform::bench_timing::span_view("scene.build",Some(slot));
                scene::show(ui, rect, row, tag_size, &covers, v.data.as_deref(), display_frame, &mut v.cam, scene_opts, &v.selected, v.primary, measurement, v.plate, hud.as_deref(), legacy_capture, follow_target, layers, com)
            })
            .inner;
        if (export || self.live_picture.is_some()) && slot == self.active && out.body_drawn && ui.is_visible() && !ui.is_sizing_pass() {
            self.readback.painted = Some(ui.ctx().cumulative_pass_nr());
        }
        if self.action_log.on() { self.action_log.drawn[slot] = out.drawn; }
        if camera_before.is_some_and(|before| before != v.cam) { camera_source = Some(mouse); }
        let mouse = if self.action_log.on() && (out.clicked.is_some() || out.double_clicked.is_some()
            || out.context_clicked.is_some() || out.anatomy_pick.is_some() || out.plate.is_some()) {
            mouse.scene(ui.ctx(), false)
        } else { mouse };
        if own_shown {
            draw_marker_gaps(self.anatomy.driver.as_ref(), v, scene_opts, display_frame, follow_target, rect, export, ui.painter());
        }
        if let Some((owner, start)) = out.orbit.filter(|_| slot == self.active && !capturing
            && !v.has_overlays() && v.data.is_some() && !v.cam.follow
            && self.dirty_prompt.is_none() && self.auto.is_none()
            // The other panes stay as they are during the drag, also the numbers that belong to this picture.
            && (!scene_opts.anatomy || layers.anatomy.is_some_and(|a| a.drawn(ui.ctx()).0 == display_frame))
            // Drawing the scene alone does not ask for a pose or lines that are still being worked out.
            && !(scene_opts.anatomy && self.anatomy.driver.as_ref().is_some_and(|d|
                !d.ready(v) || (scene_opts.anatomy_display.gap_lines && !d.gaps_ready(v))))) {
            let end = ui.ctx().graphics(|g| g.get(ui.layer_id()).map_or(start, |l| l.next_idx().0));
            self.orbit = Some(OrbitFrame {
                slot, owner, layer: ui.layer_id(), scene: start..end, rect, tag: tag_size,
                screen: ui.ctx().screen_rect(), scale: ui.ctx().pixels_per_point(),
                covers: covers.clone(), background: None, foreground: Vec::new(),
            });
        }
        if (own_shown || overlay_shown) && !ui.is_sizing_pass() && ui.is_visible()
            && rect.intersect(ui.clip_rect()).is_positive()
            && !ui.input(|input| input.viewport().minimized.unwrap_or(false))
        {
            if own_shown && self.marker_ui[slot].pattern_painted_file != Some(v.file_id) {
                self.marker_ui[slot].pattern_painted_file = Some(v.file_id);
                ui.ctx().request_repaint();
            }
            if let Some(paint) = own_shown.then(|| v.pending_first_paint()).flatten() {
                self.painted_markers.push(paint);
            }
            for (i, overlay) in v.overlays.iter().enumerate() {
                if let Some(paint) = overlay.as_ref().filter(|_| v.shown[i + 1]).and_then(|o| o.owner().pending_first_paint()) {
                    self.painted_markers.push(paint);
                }
            }
        }
        let quick = quick_available && !self.labeling_reorder && self.labeling_mode == crate::ui::labeling::LabelingMode::QuickLabel && v.armed_label.is_some();
        if let Some(response) = out.marker_menu {
            self.draw_scene_marker_menu(slot, &response, out.context_clicked);
        }
        use scene::MarkerClick::{Add, Inspect, Plain, Toggle};
        let v = &mut self.views[slot];
        if let Some((id, add)) = out.anatomy_pick {
            if let Some(anatomy) = &v.anatomy {
                self.anatomy.panel.click(&anatomy.renderer.catalog, &id, add);
                if self.action_log.on() {
                    self.action_log.emit(mouse, "anatomy_pick", "Picked anatomy structure", serde_json::json!({"view":slot+1,"id":id,"count":self.anatomy.panel.chosen.iter().count()}));
                }
                ui.ctx().request_repaint();
            }
        }
        let quick_edit = quick && (out.clicked.flatten().is_some() || out.double_clicked.is_some())
            && ui.input(|input| input.modifiers == Modifiers::NONE) && !key_focus::keys_blocked(ui.ctx());
        let quick_click = out.clicked.flatten().filter(|_| quick_edit);
        let selection_click = match (out.clicked, out.marker_click) {
            (Some(Some(_)), Plain | Inspect | Toggle) => quick_click.is_none(),
            (Some(Some(index)), Add) => !v.selected.contains(&index),
            (Some(None), Plain) => out.plate.is_none(),
            _ => false,
        };
        let scene_selection = (out.context_clicked.is_some() && self.scene_marker_menu.is_open())
            || selection_click || out.box_selected.is_some()
            || (out.double_clicked.is_some() && !quick_edit);
        if let Some(index) = quick_click.filter(|_| out.double_clicked.is_none()) {
            if let Some(marker) = v.data.as_ref().and_then(|data| data.markers.get(index)) { self.marker_click = Some((slot, marker.uid)); }
        }
        match (out.clicked.filter(|_| quick_click.is_none()), out.plate, out.marker_click) {
            (Some(Some(m)), _, Plain | Inspect) => v.select(m, false),
            (Some(Some(m)), _, Toggle) => v.select(m, true),
            (Some(Some(m)), _, Add) if !v.selected.contains(&m) => v.select(m, true),
            // On a plate: choose / un-choose it; the marker selection stays (both graphs can be up).
            (Some(None), Some(p), Plain) => v.toggle_plate(p),
            (Some(None), None, Plain) => v.clear_selection(),
            _ => {}
        }
        if let Some((markers, primary)) = out.box_selected {
            v.select_many(markers, primary, out.ctrl);
        }
        if let Some(m) = out.double_clicked.filter(|_| !quick_edit) {
            v.select(m, false);
            v.focus_selected();
            camera_source = Some(mouse);
        }
        if scene_selection && !editing && self.hold.is_none() {
            v.link_labeling_to_scene(self.settings.labeling_link);
        }
        if quick {
            if let (Some(key), Some(pointer)) = (v.armed_label, ui.ctx().pointer_hover_pos().filter(|p| rect.contains(*p))) {
                if let Some(name) = self.marker_ui[slot].labeling.groups.iter().flat_map(|g| &g.labels).find(|row| row.key == Some(key)).map(|row| &row.name) {
                    ui.painter().text(pointer + egui::vec2(14.0, 16.0), egui::Align2::LEFT_TOP, name, egui::FontId::proportional(12.0), theme::ACCENT);
                }
            }
        }
        if let Some((path, _)) = v.loading.as_ref().filter(|_| !v.local_stage_visible()) {
            // Reading a file into this view: a small note in its middle.
            let name = path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let box_rect = egui::Rect::from_center_size(rect.center(), egui::vec2(rect.width().min(360.0), 34.0));
            ui.painter().rect_filled(box_rect, 4.0, theme::PANEL_BG);
            let spin = egui::Rect::from_center_size(box_rect.left_center() + egui::vec2(18.0, 0.0), egui::vec2(16.0, 16.0));
            ui.put(spin, egui::Spinner::new());
            ui.painter().with_clip_rect(box_rect).text(
                box_rect.left_center() + egui::vec2(34.0, 0.0),
                egui::Align2::LEFT_CENTER,
                format!("Loading {name}…"),
                egui::FontId::proportional(14.0),
                theme::TEXT,
            );
        }
        let bar = CommentBar { list: &v.comments.list, blocks: &mut v.comments.blocks, make, can_delete, held, picked: v.picked, draft };
        // (Undo: a band drag, like any drag, is one action when the mouse is let go, `app/history/undo.rs`.)
        let deck = playback::deck(ui, deck_rect, slot, v.data.as_deref(), &mut v.pb, &mut v.range, v.primary, &mut v.heat, v.file_id, now, bar, working_enabled);
        if let Some(reason) = deck.working_range_error {
            self.takm_note = Some((reason.into(), now));
        }
        let deck_source = deck.action_source.unwrap_or_else(unknown_source);
        let goto_comment = matches!(deck.action, Some(DeckAction::GotoComment(_)));
        match deck.action {
            // During an edit of the COMMENTS pane a block click only moves the frame (the
            // selection is the edit's).
            Some(DeckAction::GotoComment(id)) if editing => {
                if let Some(c) = v.comments.list.get(id) {
                    v.pb.playing = false;
                    v.pb.set_frame(c.start, now);
                }
            }
            Some(DeckAction::GotoComment(id)) => {
                v.goto_comment(id, now);
                self.comment_scroll = Some((v.file_id, id));
            }
            Some(other) => self.deck_action = Some((slot, other, deck_source)),
            None => {}
        }
        // Last, so they are on top of the 3D for the mouse and no other widget's id moves (the
        // plate graph after the marker graph: on top where they overlap). Own child ui each,
        // whose clip rect holds the tab row (egui clips the mouse to the clip rect).
        let opacity = self.settings.graph_opacity;
        let gbox = &mut self.settings.graph_boxes[slot];
        let pbox = &mut self.settings.plate_boxes[slot];
        let pset = &mut self.settings.plate_channels[slot];
        let frame = v.pb.frame;
        let mut goto = None;
        let mut graph_options = None;
        let mut panel_source = None;
        let mut plate_closed = None;
        if v.is_ssh_preview() {
            if let Some(area) = v.graph_rect {
                let paint = ui.painter().with_clip_rect(rect);
                paint.rect_filled(area, 3.0, theme::PANEL_BG);
                paint.text(area.center(), egui::Align2::CENTER_CENTER, v.preview_graph_status(),
                    egui::FontId::proportional(13.0), theme::TEXT_DIM);
            }
        } else if let (Some(mi), Some(d)) = (graph_marker, v.data.as_ref()) {
            let m = &d.markers[mi];
            // v0.27.0: every selected marker (up to `graph::lanes::GRAPH_MAX`) in the same lanes.
            let (graphed, total) = graph::lanes::graphed(d, &v.selected, mi);
            // The file laid over the view, dashed in the same lanes.
            v.lanes.prepare_arc(d, v.file_id, &graphed, v.overlays.each_ref().map(|o| o.as_ref().map(|o| (o.path.as_path(), &o.data))), v.shown, ui.ctx(), false);
            let (lanes, gaps, drawn) = v.lanes.get();
            let names: Vec<&str> = graphed.iter().map(|&k| d.markers[k].name.as_str()).collect();
            let spans = v.comments.spans.get_many(&v.comments.list, v.file_id, &names, v.picked);
            let keys = graph::lanes::graph_keys(d, &graphed, frame);
            let g = graph_float::Graph {
                badge: None,
                name: &m.name,
                name_color: if m.present(frame) { theme::LABEL_TRACKED } else { theme::LABEL_UNTRACKED },
                mark: theme::color(m.color),
                lanes,
                drawn,
                gaps,
                plot_id: egui::Id::new(("sel_graph", v.file_id)),
                first: d.start_frame,
                last: d.end_frame,
                frame,
                selection: v.range,
                spans,
                keys: &keys,
                left_out: total - graphed.len(),
            };
            let mut over_row = ui.new_child(egui::UiBuilder::new().max_rect(rect));
            over_row.set_clip_rect(rect);
            let id = g.plot_id;
            let before = self.action_log.on().then(|| graph::action_log_extent(ui.ctx(), id)).flatten();
            let out = graph_float::show(&mut over_row, rect, name_tag, slot, Kind::Marker, gbox, opacity, g);
            if before.is_some() && before != graph::action_log_extent(ui.ctx(), id) {
                self.action_log.mark_motion(slot, "graph_time", ActionSource::user(By::Mouse, Some(Via::Graph)));
            }
            graph_options = out.source;
            if out.to_panel { panel_source = out.source; }
            goto = out.goto;
            self.graph_to_panel |= out.to_panel;
        }
        if let (Some((pi, kind @ Kind::Plate { shown, .. })), Some(d)) = (graph_plate, v.data.as_ref()) {
            let display = if let Some(di)=d.devices.iter().position(|device|device.plate==Some(pi)) {
                let mut filters=v.filters.lock().unwrap();let filter=filters.devices.entry(di).or_default();filter.update(d,di,ui.ctx());filter.display()
            } else {crate::model::device_filter::Display::default()};
            let (lanes, gaps, drawn) = v.plate_lanes.get_processed(d, v.file_id, pi, shown, &display);
            let g = graph_float::Graph {
                badge: display.output.as_ref().map(|o|o.badge.as_str()),
                name: &d.plates[pi].name,
                name_color: theme::LABEL_TRACKED,
                mark: theme::PLATE_CHOSEN,
                lanes,
                drawn,
                gaps,
                plot_id: egui::Id::new(("plate_graph", v.file_id, pi)),
                first: d.start_frame,
                last: d.end_frame,
                frame,
                selection: None,
                spans: &[],
                keys: &[],
                left_out: 0,
            };
            let mut over_row = ui.new_child(egui::UiBuilder::new().id_salt("plate_float").max_rect(rect));
            over_row.set_clip_rect(rect);
            let id = g.plot_id;
            let before = self.action_log.on().then(|| graph::action_log_extent(ui.ctx(), id)).flatten();
            let out = graph_float::show(&mut over_row, rect, name_tag, slot, kind, pbox, opacity, g);
            if before.is_some() && before != graph::action_log_extent(ui.ctx(), id) {
                self.action_log.mark_motion(slot, "graph_time", ActionSource::user(By::Mouse, Some(Via::Graph)));
            }
            graph_options = out.source.or(graph_options);
            goto = goto.or(out.goto);
            if out.close {
                v.plate = None;
                plate_closed = out.source;
            }
            if let Some(chosen) = out.lanes {
                *pset = chosen;
            }
        }
        if let Some(f) = goto {
            v.pb.playing = false;
            v.pb.set_frame(f, now);
        }
        // The type strip, over the 3D above the bar (after the graphs: on top for the mouse;
        // nothing moves for it).
        if let (Some((id, buttons, note)), Some(r)) = (strip, strip_rect) {
            key_focus::region(ui, r, key_focus::Target::Blocked);
            let type_now = v.comments.list.get(id).map(|c| c.comment_type.clone()).unwrap_or_default();
            let mut child = ui.new_child(egui::UiBuilder::new().id_salt(("type_strip", slot)).max_rect(r));
            if let Some((t, source)) = playback::type_strip(&mut child, r, &buttons, &type_now, &self.comment_types.types) {
                self.strip_pick = Some((t.to_owned(), source));
            }
            if let Some(s) = self.type_strip.as_mut() {
                let typing = s.note.as_mut().map(|note| (&mut note.text, !note.store));
                if playback::strip_note(&mut child, note, (file_now, id), typing) && !s.shot {
                    s.note = Some(Default::default());
                }
                s.rect = r;
                #[cfg(test)]
                { s.buttons = buttons; }
            }
        }
        // Name tag and blue edge may reach over the tab row: own clip rect. Painted after the
        // floating graphs, so the name tag is on top of them.
        let mut over = ui.painter().clone();
        over.set_clip_rect(whole);
        // An Explorer file dragged over this view: where it would go; let go = open it there.
        if let Some(file) = egui::DragAndDrop::payload::<explorer::FileDrag>(ui.ctx()) {
            let at = ui.ctx().pointer_hover_pos().filter(|&p| whole.contains(p) && ui.ctx().layer_id_at(p).map_or(true, |l| l == ui.layer_id()));
            if let Some(p) = at {
                let zone = dock::drop_zone(whole, p);
                let r = dock::drop_preview(whole, zone);
                over.rect_filled(r, 0.0, theme::DROP_FILL);
                over.rect_stroke(r.shrink(1.0), 0.0, egui::Stroke::new(1.5_f32, theme::ACTIVE_VIEW));
                if ui.input(|i| i.pointer.any_released()) {
                    self.file_drop = Some((slot, zone, file.0.clone()));
                }
            }
        }
        if let Some(source) = camera_source { self.remember_view_source(slot, "camera", source); }
        if scene_selection { self.remember_view_source(slot, "selection", mouse); }
        if out.plate.is_some() { self.remember_view_source(slot, "plate", mouse); }
        if let Some(source) = plate_closed { self.remember_view_source(slot, "plate", source); }
        if let Some(source) = graph_options { self.remember_app_source("options", source); }
        if let Some(source) = panel_source { self.remember_app_source("layout", source); }
        if goto_comment {
            self.remember_view_source(slot, "selection", deck_source);
            self.remember_view_source(slot, "frame", deck_source);
        }
        if goto.is_some() { self.remember_view_source(slot, "frame", ActionSource::user(By::Mouse, Some(Via::Graph))); }
        if let Some(t) = &tag {
            dock::paint_view_tag(ui, &over, t, chosen, true);
            if let Some(order) = self.view_pick_order(slot) { dock::paint_view_pick(&over, t.rect, order); }
        }
        if let Some(t) = &overlay_tags {
            self.overlay_tags_ui(ui, &over, slot, rect, t);
        }
        if chosen {
            over.rect_stroke(whole.shrink(1.0), 0.0, egui::Stroke::new(2.0_f32, theme::ACTIVE_VIEW));
        }
        pressed
    }

    pub(super) fn orbit_frame(&mut self, ctx: &egui::Context) -> bool {
        let Some(drag) = self.orbit.as_ref() else { return false; };
        if drag.slot != self.active || self.views.iter().any(|v| v.pb.playing)
            || !drag.accepts(ctx) { return false; }
        let Some(background) = &drag.background else { return false; };
        let slot = drag.slot;
        let view = &mut self.views[slot];
        let Some(data) = view.data.as_deref() else { return false; };
        let frame = data.display_frame(view.pb.frame);
        #[cfg(test)]
        ctx.data_mut(|d| d.insert_temp(egui::Id::new(("painted_frame", slot)), frame));
        let scene = &self.settings.scene;
        let measurement = view.measurement(scene.measurements && !view.is_ssh_preview());
        let layers = scene::Layers {
            recording: self.action_log.on(),
            anatomy: view.anatomy.as_ref().filter(|a| scene.anatomy && a.file_id == view.file_id
                && a.frame_index == frame),
            ..Default::default()
        };
        let com = scene.center_of_mass.then(|| self.com.frame(slot, view.file_id, frame)).flatten();
        ctx.graphics_mut(|layers| *layers = background.clone());
        // Replaying the paint lists skips Area::show. Keep all visible areas
        // together so egui preserves their order and does not restart their fades.
        ctx.memory_mut(|memory| {
            for layer in memory.areas().visible_layer_ids() {
                memory.areas_mut().move_to_top(layer);
            }
        });
        let mut ui = egui::Ui::new(ctx.clone(), drag.layer, drag.owner.with("orbit"),
            egui::UiBuilder::new().max_rect(drag.rect));
        let response = ui.interact(drag.rect, drag.owner, egui::Sense::click_and_drag());
        let out = scene::show_response(&mut ui, response, drag.rect, drag.tag, &drag.covers,
            Some(data), frame, &mut view.cam, scene, &view.selected, view.primary, measurement,
            view.plate, None, false, None, layers, com);
        if self.action_log.on() { self.action_log.drawn[slot] = out.drawn; }
        draw_marker_gaps(self.anatomy.driver.as_ref(), view, scene, frame, None, drag.rect, false, ui.painter());
        ctx.graphics_mut(|layers| {
            let list = layers.entry(drag.layer);
            for item in &drag.foreground { list.add(item.clip_rect, item.shape.clone()); }
        });
        self.remember_view_source(slot, "camera", ActionSource::user(By::Mouse, Some(Via::Scene)));
        true
    }
}
