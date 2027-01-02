//! The app side of the GRAPH pane: what it shows and saves, its lock, the `F` keys and the cells the
//! next file starts with.
use crate::ui::graph::cells as graph_cells;
use crate::model::action_source::unknown_source;
use crate::app::{exact_key, graph, key_focus, undo, Action, Key, TakViewerApp, View};
use eframe::egui::{self, Ui};
use graph::{conveniences::LockedSelection, tracks};

impl TakViewerApp {
    pub(in crate::app) fn graph_tab(&mut self, ui: &mut Ui) -> Option<Action> {
        let slot = self.active;
        let view = &mut self.views[slot];
        let data = view.data.clone()?;
        if data.is_preview() {
            ui.label(view.preview_graph_status());
            return None;
        }
        let selection = current_graph_selection(view);
        let offered = selection.0.clone();
        let graphed = match &view.graph_view.lock {
            Some(lock) => lock.shown(&data, &mut view.tracks, ui, view.file_id),
            None => selection,
        };
        // Only the open list shows them.
        let missing = Self::angle_input(view, &self.marker_ui[slot], false).filter(|_| view.graph.list_open)
            .and_then(|input| self.angles.missing(slot, &input));
        let settings = &self.settings;
        let before_focus = view.graph.joint_focus;
        let auto_dir = settings.com_auto_dir || crate::model::body::com::command_auto_dir();
        let out = graph_cells::show(ui, &mut view.graph, graph_cells::Pane {
            slot,
            file_id: view.file_id,
            data: &data,
            flow: playback_flow(&view.pb),
            frame: view.pb.frame,
            selected: &view.selected,
            primary: view.primary,
            graphed,
            offered,
            locked: view.graph_view.lock.is_some(),
            overlays: view.overlays.each_ref().map(|o| o.as_ref().map(|o| (o.path.as_path(), &o.data))),
            shown: view.shown,
            comments: &view.comments.list,
            picked: view.picked,
            range: &mut view.range,
            tracks: &mut view.tracks,
            chosen_plate: view.plate,
            emg_failure: view.emg_failure.as_deref(),
            com: self.com.curves(slot, view.file_id, view.pb.frame, auto_dir),
            auto_dir,
            joints: self.angles.joints(slot, view.file_id),
            missing,
            focus_joints: settings.scene.anatomy,
            filters: &view.filters,
            ticks: &settings.combined_plates,
            minimum_force: settings.scene.minimum_force,
            names: &settings.channel_names,
            recording: self.action_log.on(),
            enabled: self.hold.is_none() && self.comment_edit.is_none(),
            start: &|| settings.graph_start(),
            presets: &|| settings.graph_layouts(),
        });
        let source = out.action_source.unwrap_or_else(unknown_source);
        let edited = out.edit.is_some();
        if let Some(edit) = out.edit {
            view.graph.apply(&data, edit);
            self.action_log.mark_motion(slot, "graph_time", source);
        }
        if out.fit {
            fit_graph(view, ui.ctx(), false);
            self.action_log.mark_motion(slot, "graph_time", source);
            self.action_log.mark_motion(slot, "graph_value", source);
        }
        let changed_focus = (before_focus != view.graph.joint_focus).then_some(view.graph.joint_focus);
        let mut note = view.graph.note.take().map(|note| match note {
            graph_cells::Note::Changed(text) | graph_cells::Note::Refused(text) => text.to_owned(),
        });
        if edited { self.remember_view_source(slot, "graph_cells", source); }
        match &out.action {
            Some(Action::GotoFrame(_)) => self.remember_frame_source(slot, "Graph", source),
            Some(Action::GraphOver3d) => {
                self.remember_app_source("layout", source);
                self.remember_app_source("options", source);
            }
            Some(Action::ChoosePlate(_)) => self.remember_view_source(slot, "plate", source),
            None => {}
        }
        if let Some(preset) = out.preset {
            self.remember_app_source("options", source);
            note = Some(format!(concat!("{} · ", command_key!(), "+Z to undo"), self.settings.change_graph_layouts(preset)));
        }
        if let Some(text) = note {
            self.history.note = Some((text, ui.input(|i| i.time)));
        }
        if out.toggle_lock {
            self.with_source(source, |app| app.toggle_graph_lock(slot));
        }
        if let Some(up) = out.merge {
            self.with_source(source, |app| app.merge_selected_tracks(ui.ctx(), slot, up));
        }
        if let Some(click) = out.click {
            self.graph_row_click(slot, click);
            self.remember_view_source(slot, "selection", source);
        }
        if let Some(on) = out.auto_dir {
            self.settings.com_auto_dir = on;
            self.remember_app_source("options", source);
            ui.ctx().request_repaint();
        }
        if let Some((device, on)) = out.combine {
            let ticks = &mut self.settings.combined_plates;
            if on { ticks.insert(device); } else { ticks.remove(&device); }
            self.remember_app_source("options", source);
            ui.ctx().request_repaint();
        }
        if out.pick_static {
            self.with_source(source, |app| app.pick_static(slot));
            ui.ctx().request_repaint();
        }
        if let Some(focus) = changed_focus {
            self.set_anatomy_joint_focus(focus.map(crate::anatomy::panel::JointFocus::from_graph));
            ui.ctx().request_repaint();
        }
        out.action
    }

    /// A marker renamed after its cell was made: remembered under its new name. COM lanes picked
    /// before their result came: remembered with the axis that named them. Every frame, while
    /// the file is still open: the next one may replace it at any time.
    pub(in crate::app) fn refresh_graph_start(&mut self) {
        let Some(source) = &mut self.graph_source else { return };
        let Some(view) = self.views.iter().find(|v| v.file_id == source.file_id) else { return };
        let Some(data) = &view.data else { return };
        let front = view.graph.front;
        // Saving an edited C3D publishes new column identities at the same edit revision.
        let image = std::sync::Arc::as_ptr(data) as usize;
        if (data.edit_revision, front, image) == (source.revision, source.front, source.image) { return; }
        source.image = image;
        (source.revision, source.front) = (data.edit_revision, front);
        // Reopening a retained tab can have rebound its pins to a fresh document.
        if let Some(layout) = &view.graph.layout {
            self.settings.graph_start = Some(layout.remembered(data, front));
        }
    }

    /// Esc: the enlarged cell of the clicked GRAPH goes back among the others.
    pub(in crate::app) fn shrink_graph_cell(&mut self, ctx: &egui::Context) -> bool {
        let Some(slot) = key_focus::target(ctx).graph() else { return false };
        let shrunk = self.comment_edit.is_none() && self.views[slot].graph.enlarged.take().is_some();
        if shrunk { self.remember_view_source(slot, "graph_cells", self.action_source()); }
        shrunk
    }

    pub(in crate::app) fn toggle_graph_lock(&mut self, slot: usize) {
        let view = &mut self.views[slot];
        let Some(data) = &view.data else { return };
        let before = view.graph_view.lock.take();
        if before.is_none() {
            let (shown, total) = current_graph_selection(view);
            if shown.is_empty() {
                return;
            }
            view.graph_view.lock = Some(LockedSelection::new(data, &shown, total));
        }
        if !self.no_persist {
            let action = undo::Part::GraphLock {
                file: data.take.path.clone(),
                before,
                after: view.graph_view.lock.clone(),
            };
            self.push_history(vec![self.view_undo_part(slot, action)]);
        }
    }

    pub(in crate::app) fn graph_fit_keys(&mut self, ctx: &egui::Context) {
        if key_focus::keys_blocked(ctx) || self.capture.is_some() || self.dirty_prompt.is_some()
            || self.hold.is_some() || self.comment_edit.is_some() {
            return;
        }
        let whole = exact_key(ctx, Key::F, false, true, false);
        let selected = exact_key(ctx, Key::F, false, false, false);
        let Some(stroke) = whole.or(selected) else { return };
        let source = stroke.source();
        let target = key_focus::target(ctx);
        if let Some(slot) = target.graph() {
            if self.view().data.is_none() { return; }
            fit_graph(&mut self.views[slot], ctx, whole.is_some());
            self.action_log.mark_motion(slot, "graph_time", source);
            self.action_log.mark_motion(slot, "graph_value", source);
            return;
        }
        let now = ctx.input(|input| input.time);
        // Plain F after a click or drag in the yellow band wins over the pointer place.
        if selected.is_some() {
            if let Some(slot) = target.playback_band() {
                if let Some(range) = self.views[slot].range {
                    self.set_working_range_action(slot, range, now, source);
                    return;
                }
            }
        }
        let pointer = ctx.input(|input| input.pointer.hover_pos());
        let bar = pointer.and_then(|p| self.open_views().into_iter().find(|&slot| {
            let view = &self.views[slot];
            view.data.is_some() && ctx.data(|d| d.get_temp::<egui::Rect>(crate::ui::playback::deck_rect_id(slot)))
                .is_some_and(|rect| rect.contains(p))
        }));
        if let Some(slot) = bar {
            if whole.is_some() {
                let bounds = { let pb = &self.views[slot].pb; (pb.first, pb.last) };
                self.set_working_range_action(slot, bounds, now, source);
            } else if let Some(range) = self.views[slot].range {
                self.set_working_range_action(slot, range, now, source);
            }
            return;
        }
        if self.view().data.is_none() { return; }
        let slot = pointer.and_then(|p| self.open_views().into_iter().find(|&slot| {
            let view = &self.views[slot];
            view.scene_rect.contains(p) && !view.graph_rect.is_some_and(|r| r.contains(p))
                && !view.plate_rect.is_some_and(|r| r.contains(p))
        }));
        if let Some(slot) = slot {
            if whole.is_some() { self.fit_view_from(slot, source); } else {
                self.views[slot].focus_selected();
                self.remember_view_source(slot, "camera", source);
            }
            ctx.request_repaint();
        }
    }

    pub(in crate::app) fn apply_graph_convenience_probe(&mut self, ctx: &egui::Context, probe: &tracks::Probe) {
        let view = self.view_mut();
        if probe.fit_range {
            fit_graph(view, ctx, false);
        }
        if probe.magnification != 1.0 { view.graph.magnify(probe.magnification); }
        let Some(names) = &probe.lock else { return };
        let selected: std::collections::BTreeSet<_> = view.named_picks(names).into_iter().collect();
        let Some(data) = &view.data else { return };
        if let Some(&first) = selected.first() {
            let (shown, total) = graph::lanes::graphed(data, &selected, first);
            view.graph_view.lock = Some(LockedSelection::new(data, &shown, total));
        } else {
            eprintln!("--graph-lock: 이 파일에서 지정한 마커를 찾지 못했어요.");
        }
    }
}

/// The view that last chose `Settings::graph_start` and the state of its names.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct GraphSource {
    file_id: usize,
    image: usize,
    revision: Option<tak_core::edit::Revision>,
    front: Option<tak_core::biomech::direction::Horizontal>,
}

/// The next file opens with this view's cells.
pub(in crate::app) fn remember(settings: &mut crate::app::Settings, source: &mut Option<GraphSource>, view: &View) {
    (settings.graph_start, *source) = (None, None);
    if let (Some(layout), Some(data)) = (&view.graph.layout, &view.data) {
        let front = view.graph.front;
        settings.graph_start = Some(layout.remembered(data, front));
        *source = Some(GraphSource { file_id: view.file_id, image: std::sync::Arc::as_ptr(data) as usize,
            revision: data.edit_revision, front });
    }
}

fn current_graph_selection(view: &View) -> (Vec<usize>, usize) {
    view.data.as_ref().zip(view.primary)
        .filter(|(data, marker)| *marker < data.markers.len())
        .map_or_else(|| (Vec::new(), 0), |(data, marker)| graph::lanes::graphed(data, &view.selected, marker))
}

/// Markers whose curves this cell shows. A cell that follows the selection stands for all of it,
/// also for the ones past the eight it has room for. Rows of Tracks too: they are marked there,
/// and a click on one selects it.
pub(in crate::app) fn cell_markers(view: &View, cell: &crate::model::graph_cells::Cell) -> Option<std::collections::BTreeSet<usize>> {
    use crate::model::graph_cells::Cell;
    let data = view.data.as_ref()?;
    Some(match cell {
        Cell::Selected { .. } | Cell::Combined => match &view.graph_view.lock {
            Some(lock) => lock.now(data).into_iter().collect(),
            None => view.selected.clone(),
        },
        cell @ Cell::Marker { .. } => std::iter::once(cell.marker(data)?).collect(),
        Cell::Tracks => view.selected.clone(),
        _ => Default::default(),
    })
}

fn playback_flow(pb: &tak_core::playback::Playback) -> crate::ui::graph::Flow {
    let speed = pb.rate * pb.speed * if pb.controls().reverse() { -1.0 } else { 1.0 };
    crate::ui::graph::Flow { rate: pb.rate * pb.speed.max(1.0), speed: if pb.playing { speed } else { 0.0 } }
}

/// Playback stays in the fitted range too, as in Motive (user). The frame and the yellow range stay.
pub(in crate::app) fn fit_graph(view: &mut View, ctx: &egui::Context, whole: bool) {
    let Some(data) = &view.data else { return };
    let range = if whole { Some((data.start_frame, data.end_frame)) } else { view.range };
    if let Some(range) = range { fit_graph_range(view, ctx, range); }
}

/// GRAPH time and the green working range take these frames.
pub(in crate::app) fn fit_graph_range(view: &mut View, ctx: &egui::Context, range: (i64, i64)) {
    let Some(data) = &view.data else { return };
    tracks::set_zoom(ctx, view.file_id, range, data);
    view.pb.set_working_range(range.0, range.1, ctx.input(|input| input.time));
    view.graph.reset_zoom();
    ctx.request_repaint();
}

impl crate::app::Settings {
    /// Save (the same name is replaced) or delete a layout. Returns the words for the status bar.
    pub(crate) fn change_graph_layouts(&mut self, preset: graph_cells::Preset) -> &'static str {
        let layouts = self.graph_layouts_mut();
        match preset {
            graph_cells::Preset::Save(mut layout) => {
                layout.chosen = true;
                layouts.retain(|l| l.name != layout.name);
                layouts.push(layout.by_name());
                "Layout saved"
            }
            graph_cells::Preset::Delete(at) => {
                if at < layouts.len() { layouts.remove(at); }
                "Layout deleted"
            }
        }
    }
}
