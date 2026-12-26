use crate::ui::graph::cells as graph_cells;
use crate::app::{dock::Pane, exact_key, graph, key_focus, panels, undo, Action, Key, TakViewerApp, View};
use eframe::egui::{self, Ui};
use graph::{
    conveniences::{self, LockedSelection},
    tracks::{self, Layout},
};

impl TakViewerApp {
    pub(crate) fn bench_graph_pane(&mut self, ctx: &egui::Context, layout: Layout, detached: bool, window: [usize; 2], count: usize, pan: bool) -> Option<usize> {
        let view = &mut self.views[self.active];
        let data = view.data.as_ref()?;
        let mut markers: Vec<_> = data.groups.iter().flat_map(|g| g.members.iter().copied()).take(count).collect();
        if count == 1 && !data.markers.is_empty() {
            markers = vec![0];
        }
        if markers.len() != count { return None; }
        let file_id = view.file_id;
        if pan {
            let quarter = (data.end_frame - data.start_frame) / 4;
            tracks::set_zoom(ctx, file_id, (data.start_frame + quarter, data.end_frame - quarter), data);
        }
        view.select_many(markers, None, false);
        view.primary = view.selected.first().copied();
        view.graph.layout = Some(crate::model::graph_cells::Layout::of(layout));
        if let (Some(probe), Some(data)) = (crate::model::graph_cells::GRAPH_PROBE.get(), view.data.clone()) {
            view.graph.apply_probe(probe, &data);
        }
        self.set_graph_float(false);
        if detached {
            crate::app::dock::hide(&mut self.dock, Pane::Graph);
            let surface = self.dock.add_window(vec![Pane::Graph]);
            self.dock.get_window_state_mut(surface).unwrap()
                .set_position(egui::pos2(365.0, 325.0))
                .set_size(egui::vec2(window[0] as f32 - 750.0, window[1] as f32 - 580.0).max(egui::vec2(850.0, 380.0)));
        }
        Some(file_id)
    }

    pub(crate) fn bench_first_frame(&self) -> Option<i64> {
        self.view().data.as_ref().map(|data| data.start_frame)
    }

    pub(crate) fn bench_graph_zoom(&mut self) -> conveniences::ValueZoom {
        self.view_mut().graph.zoom_mut(0).map(|zoom| zoom.clone()).unwrap_or_default()
    }

    pub(crate) fn bench_run(&mut self, speed: f64, now: f64) {
        let pb = &mut self.view_mut().pb;
        pb.set_speed(speed, now);
        pb.play(now);
    }

    pub(crate) fn bench_pause(&mut self) { self.view_mut().pb.pause(); }

    pub(crate) fn bench_presence(&mut self) -> Vec<(usize, Vec<crate::ui::graph::Presence>)> {
        self.view_mut().graph.take_presence()
    }

    pub(crate) fn bench_graph_ready(&self) -> bool {
        let view = self.view();
        // An EMG cell counts once its samples are read.
        let reading = view.data.as_ref().is_some_and(|data| data.emg_pending)
            && view.graph.layout.iter().flat_map(|l| l.cells.iter().flatten()).any(|c| matches!(c, crate::model::graph_cells::Cell::Channel { .. } | crate::model::graph_cells::Cell::ChannelIndex { .. }));
        !reading && !view.graph.preparing() && !self.graph_put_off
    }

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
            focus_joints: settings.scene.anatomy,
            filters: &view.filters,
            names: &settings.channel_names,
            recording: self.action_log.on(),
            enabled: self.hold.is_none() && self.comment_edit.is_none(),
            start: &|| settings.graph_start(),
            presets: &|| settings.graph_layouts(),
        });
        if let Some(edit) = out.edit {
            view.graph.apply(&data, edit);
        }
        if out.fit {
            fit_graph(view, ui.ctx(), false);
        }
        let changed_focus = (before_focus != view.graph.joint_focus).then_some(view.graph.joint_focus);
        let mut note = view.graph.note.take().map(|note| match note {
            graph_cells::Note::Changed(text) | graph_cells::Note::Refused(text) => text.to_owned(),
        });
        if let Some(preset) = out.preset {
            note = Some(format!("{} · Ctrl+Z to undo", self.settings.change_graph_layouts(preset)));
        }
        if let Some(text) = note {
            self.history.note = Some((text, ui.input(|i| i.time)));
        }
        if out.toggle_lock {
            self.toggle_graph_lock(slot);
        }
        if let Some(up) = out.merge {
            self.merge_selected_tracks(ui.ctx(), slot, up);
        }
        if let Some(click) = out.click {
            self.graph_row_click(slot, click);
        }
        if let Some(on) = out.auto_dir {
            self.settings.com_auto_dir = on;
            ui.ctx().request_repaint();
        }
        if out.pick_static {
            self.pick_static(slot);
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
        if (data.edit_revision, front) == (source.revision, source.front) { return; }
        (source.revision, source.front) = (data.edit_revision, front);
        self.settings.graph_start = Some(source.layout.remembered(data, front));
    }

    /// Esc: the enlarged cell of the clicked GRAPH goes back among the others.
    pub(in crate::app) fn shrink_graph_cell(&mut self, ctx: &egui::Context) -> bool {
        let Some(slot) = key_focus::target(ctx).graph() else { return false };
        self.comment_edit.is_none() && self.views[slot].graph.enlarged.take().is_some()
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
            || self.hold.is_some() || self.comment_edit.is_some() || self.view().data.is_none() {
            return;
        }
        let whole = exact_key(ctx, Key::F, false, true, false);
        let selected = exact_key(ctx, Key::F, false, false, false);
        if !(whole || selected) {
            return;
        }
        if let Some(slot) = key_focus::target(ctx).graph() {
            fit_graph(&mut self.views[slot], ctx, whole);
            return;
        }
        let pointer = ctx.input(|input| input.pointer.hover_pos());
        let slot = pointer.and_then(|p| self.open_views().into_iter().find(|&slot| {
            let view = &self.views[slot];
            view.scene_rect.contains(p) && !view.graph_rect.is_some_and(|r| r.contains(p))
                && !view.plate_rect.is_some_and(|r| r.contains(p))
        }));
        if let Some(slot) = slot {
            let view = &mut self.views[slot];
            if whole { view.fit_pending = true; } else { view.focus_selected(); }
            ctx.request_repaint();
        }
    }

    pub(in crate::app) fn apply_graph_convenience_probe(&mut self, ctx: &egui::Context, probe: &tracks::Probe) {
        let view = self.view_mut();
        if probe.fit_range {
            fit_graph(view, ctx, false);
        }
        if probe.magnification != 1.0 { view.graph.magnify(probe.magnification); }
        let (Some(names), Some(data)) = (&probe.lock, &view.data) else { return };
        let selected: std::collections::BTreeSet<_> = names.split(',').map(str::trim)
            .filter_map(|name| data.markers.iter().position(|m| m.name == name)).collect();
        if let Some(&first) = selected.first() {
            let (shown, total) = panels::graphed(data, &selected, first);
            view.graph_view.lock = Some(LockedSelection::new(data, &shown, total));
        } else {
            eprintln!("--graph-lock: 이 파일에서 지정한 마커를 찾지 못했어요.");
        }
    }
}

/// Where `Settings::graph_start` came from: file, the cells with their UIDs, and the names' state.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct GraphSource {
    file_id: usize,
    layout: crate::model::graph_cells::Layout,
    revision: Option<tak_core::edit::Revision>,
    front: Option<tak_core::biomech::direction::Horizontal>,
}
pub(in crate::app) type Remembered = (Option<crate::model::graph_cells::Layout>, Option<GraphSource>);

/// The next file opens with this view's cells. Returns what was remembered before.
pub(in crate::app) fn remember(settings: &mut crate::app::Settings, source: &mut Option<GraphSource>, view: &View) -> Remembered {
    let before = (settings.graph_start.take(), source.take());
    if let (Some(layout), Some(data)) = (&view.graph.layout, &view.data) {
        let front = view.graph.front;
        settings.graph_start = Some(layout.remembered(data, front));
        *source = Some(GraphSource { file_id: view.file_id, layout: layout.clone(), revision: data.edit_revision, front });
    }
    before
}

fn current_graph_selection(view: &View) -> (Vec<usize>, usize) {
    view.data.as_ref().zip(view.primary)
        .filter(|(data, marker)| *marker < data.markers.len())
        .map_or_else(|| (Vec::new(), 0), |(data, marker)| panels::graphed(data, &view.selected, marker))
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
fn fit_graph(view: &mut View, ctx: &egui::Context, whole: bool) {
    let Some(data) = &view.data else { return };
    let range = if whole { Some((data.start_frame, data.end_frame)) } else { view.range };
    if let Some(range) = range {
        tracks::set_zoom(ctx, view.file_id, range, data);
        view.pb.set_working_range(range.0, range.1, ctx.input(|input| input.time));
        view.graph.reset_zoom();
        ctx.request_repaint();
    }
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
