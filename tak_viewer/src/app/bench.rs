//! What `--bench` and the anatomy probe read and drive in the app.
use super::*;
use crate::ui::graph::{conveniences, tracks::{self, Layout}};

impl TakViewerApp {
    pub(crate) fn bench_com_times(&self) -> Vec<(usize, Duration)> {
        self.open_views().into_iter().filter_map(|slot| self.com.elapsed(slot).map(|time| (slot + 1, time))).collect()
    }

    pub(crate) fn bench_angle_times(&self) -> Vec<(usize, Duration)> {
        self.open_views().into_iter().filter_map(|slot| self.angles.elapsed(slot).map(|time| (slot + 1, time))).collect()
    }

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
        if let (Some(probe), Some(data)) = (crate::model::graph_cells::GRAPH_PROBE.get(), self.view().data.clone()) {
            self.apply_combine_probe(probe, &data);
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
}

/// `--bench` (`headless.rs`): load state and timing of each view, read-only.
pub struct BenchState {
    /// Exact markers of every file have arrived.
    pub loaded: bool,
    /// Every file has drawn markers, possibly from a progressive local open.
    pub markers_shown: bool,
    /// Force plates / EMG still coming in some view.
    pub analog_pending: bool,
    /// A file to lay over a view still coming.
    pub overlay_pending: bool,
    pub error: Option<String>,
    pub views: Vec<BenchView>,
}

pub struct BenchView {
    pub file: String,
    /// ms from the open to markers on screen / force plates attached.
    pub markers_ms: Option<f64>,
    pub analog_ms: Option<f64>,
    pub lazy_analog: bool,
    /// A requested lazy read can finish with an error even after pending becomes false.
    pub emg_failure: Option<String>,
    pub fallback: Option<String>,
    /// Step times of the open in ms (container, channels, markers, view, analog).
    pub steps: Vec<(&'static str, f64)>,
    /// The file laid over this view and ms from asking until it was on screen.
    pub overlays: Vec<(String, Option<f64>)>,
}

impl TakViewerApp {
    pub fn bench_workspace_count(&self, folder: &Path) -> Option<Result<usize, &str>> {
        match self.workspace.listing(folder)? {
            workspace::Listing::Ready { files, .. } => Some(Ok(files.len())),
            workspace::Listing::Failed(error) => Some(Err(error)),
            workspace::Listing::Loading => None,
        }
    }

    pub fn bench_state(&self) -> BenchState {
        let open = self.open_views();
        let views = open
            .iter()
            .map(|&k| {
                let v = &self.views[k];
                BenchView {
                    file: v.target().map(|p| p.display().to_string()).unwrap_or_default(),
                    markers_ms: v.markers_ms,
                    analog_ms: v.analog_ms,
                    lazy_analog: v.data.as_ref().is_some_and(|d| d.emg_pending),
                    emg_failure: v.emg_failure.clone(),
                    fallback: v.analog_fallback.clone(),
                    steps: v.load_steps.clone(),
                    overlays: (0..views::OVERLAY_LIMIT).filter_map(|i| v.overlay_target_at(i).map(|p| (p.display().to_string(), v.overlay_ms[i]))).collect(),
                }
            })
            .collect();
        BenchState {
            loaded: open.iter().all(|&k| self.views[k].data.is_some() && self.views[k].loading.is_none()),
            markers_shown: open.iter().all(|&k| {
                let view = &self.views[k];
                view.data.is_some() && (view.loading.is_none() || view.local_stage_visible())
                    && view.scene_rect.is_positive()
            }),
            analog_pending: open.iter().any(|&k| self.views[k].analog_rx.is_some() || self.views[k].data.as_ref().is_some_and(|d| d.analog_pending)),
            overlay_pending: open.iter().any(|&k| self.views[k].overlay_loading()),
            error: self.error.clone(),
            views,
        }
    }

    /// Open files the way the Explorer does: the first with a click, the others with
    /// Ctrl+click (next to it).
    pub fn bench_open(&mut self, ctx: &egui::Context, files: &[PathBuf]) {
        for (k, f) in files.iter().enumerate() {
            if k == 0 {
                self.open(ctx, f.clone());
            } else {
                self.open_side(ctx, f.clone());
            }
        }
    }

    pub(crate) fn bench_drag_panels(&mut self, static_path: PathBuf, xray: bool) {
        for pane in Pane::PANELS {
            self.show_pane(pane);
        }
        self.settings.scene.anatomy = true;
        self.settings.scene.anatomy_display.xray = xray;
        self.anatomy.panel.file_id = Some(self.views[self.active].file_id);
        self.choose_body_static(self.active, static_path);
    }

    pub(crate) fn bench_anatomy_enabled(&mut self, enabled: bool) {
        self.settings.scene.anatomy = enabled;
    }

    pub(crate) fn bench_anatomy_play(&mut self, playing: bool, now: f64) {
        for k in self.open_views() {
            if playing { self.views[k].pb.play(now); } else { self.views[k].pb.pause(); }
        }
    }

    pub(crate) fn bench_frame_index(&self) -> i64 { self.view().pb.frame }

    pub(crate) fn bench_body(&self) -> Option<&crate::anatomy::SceneFrame> {
        self.view().anatomy.as_ref()
    }

    pub(crate) fn bench_camera(&mut self, cam: Camera) {
        self.views[self.active].cam = cam;
    }

    pub(crate) fn bench_anatomy_graph(&mut self, now: f64) {
        for slot in self.open_views() {
            let v = &mut self.views[slot];
            v.pb.set_frame(v.pb.first + 400.min((v.pb.last - v.pb.first) / 2), now);
            if v.data.as_ref().is_some_and(|d| !d.markers.is_empty()) { v.select(0, false); }
        }
    }

    pub(crate) fn bench_anatomy_frame(&self) -> Result<(egui::Rect, Camera, crate::anatomy::Status), String> {
        if let Some(error) = self.anatomy.driver.as_ref().and_then(|d| d.error.as_ref()) {
            return Err(error.clone());
        }
        let v = self.view();
        let status = v.anatomy.as_ref().filter(|a| self.settings.scene.anatomy
            && crate::anatomy::nearby(a.file_id, a.frame_index, v.file_id, v.pb.frame, v.pb.rate))
            .map(|a| a.status()).unwrap_or_default();
        Ok((v.scene_rect, v.cam, status))
    }

    /// Go to a frame the way the time bar does.
    #[cfg(any(windows, target_os = "macos"))]
    pub(crate) fn bench_seek(&mut self, frame: i64, now: f64) {
        let v = &mut self.views[self.active];
        v.pb.playing = false;
        v.pb.set_frame(frame, now);
    }

    #[cfg(any(windows, target_os = "macos"))]
    pub(crate) fn bench_speed(&mut self, speed: f64, reverse: bool, now: f64) {
        let pb = &mut self.views[self.active].pb;
        pb.set_speed(speed, now);
        pb.set_reverse(reverse, now);
        pb.play(now);
    }

    #[cfg(any(windows, target_os = "macos"))]
    pub(crate) fn bench_frames(&self) -> (i64, i64) { (self.view().pb.first, self.view().pb.last) }

    /// Poses for the whole take, a few a second, are there. How many are kept.
    #[cfg(any(windows, target_os = "macos"))]
    pub(crate) fn bench_poses_kept(&self) -> (bool, usize) {
        self.anatomy.driver.as_ref().map_or((false, 0), |d| d.kept())
    }

    /// The frame of the shown body, and how far the ankle and wrist markers (then any marker) are
    /// from where they were in that frame, in mm.
    #[cfg(any(windows, target_os = "macos"))]
    pub(crate) fn bench_pose_lag(&self) -> Option<(i64, f32, f32)> {
        let v = self.view();
        let (body, data) = (v.anatomy.as_ref()?, v.data.as_ref()?);
        let (mut limbs, mut any) = (0_f32, 0_f32);
        for m in data.markers.iter().filter(|m| m.kind != tak_core::tak::MarkerKind::Unlabeled) {
            let (Some(a), Some(b)) = (m.position(v.pb.frame), m.position(body.frame_index)) else { continue };
            let mm = (a - b).length() * 1000.;
            any = any.max(mm);
            let name = m.name.to_ascii_lowercase();
            if name.contains("ank") || name.contains("wr") { limbs = limbs.max(mm); }
        }
        Some((body.frame_index, limbs, any))
    }

    #[cfg(any(windows, target_os = "macos"))]
    pub(crate) fn bench_gap_lines_ready(&self) -> bool {
        self.anatomy.driver.as_ref().is_some_and(|d| d.error.is_none() && d.gaps_ready(self.view()))
    }

    #[cfg(any(windows, target_os = "macos"))]
    pub(crate) fn bench_drag_state(&self) -> Result<Option<(egui::Rect, Camera)>, String> {
        if let Some(error) = self.anatomy.driver.as_ref().and_then(|d| d.error.as_ref()) {
            return Err(error.clone());
        }
        let v = self.view();
        Ok(v.anatomy.as_ref().filter(|a| a.file_id == v.file_id && a.frame_index == v.pb.frame)
            .map(|_| (v.scene_rect, v.cam)))
    }

    /// Start playing every view from its first frame (it loops), with its first marker selected
    /// (trail, name tag and the marker graph floating over each view are drawn too) and, when
    /// the file has force plates, its first plate chosen (plate graph floating too), for the
    /// per-frame time. Returns how many views have a plate chosen.
    pub fn bench_play(&mut self, now: f64) -> usize {
        self.suspend_pattern_build();
        let mut plates = 0;
        for k in self.open_views() {
            let v = &mut self.views[k];
            crate::model::device_filter::apply_probe(v,&egui::Context::default(),false);
            crate::model::graph_cells::apply_probe(v);
            if let Some(data) = &v.data { crate::model::graph_cells::apply_names(data,&mut self.settings.channel_names); }
            if v.data.as_ref().is_some_and(|d| !d.markers.is_empty()) {
                v.select(0, false);
            }
            // `--bench-select N` (v0.27.0): the first N markers of the LABELS list instead.
            let n = crate::command::headless::BENCH_SELECT.load(std::sync::atomic::Ordering::Relaxed);
            if n > 1 {
                let first: Vec<usize> = v.data.as_ref().map_or_else(Vec::new, |d| d.groups.iter().flat_map(|g| g.members.iter().copied()).take(n).collect());
                v.select_many(first, None, false);
                v.primary = v.selected.iter().next().copied();
            }
            if v.data.as_ref().is_some_and(|d| !d.plates.is_empty()) {
                v.plate = Some(0);
                plates += 1;
            }
            let pb = &mut v.pb;
            pb.set_frame(pb.first, now);
            pb.play(now);
        }
        if crate::model::graph_cells::PROBE.get().is_some_and(|p| p.size.is_some()) {
            self.graph_for_devices();
        }
        plates
    }

    pub(crate) fn bench_start_pattern_preparation(
        &mut self,
        ctx: &egui::Context,
        trace: Option<crate::platform::bench_timing::PatternTrace>,
    ) -> bool {
        self.bench_pattern_trace = trace;
        self.prepare_pattern(ctx, self.active, &[], true);
        self.bench_pattern_trace = None;
        self.pattern_preparation_started()
    }

    /// `--device-*` options: GRAPH alone beside the 3D. With `--device-grid` it takes most of the
    /// window, so benchmarks of the earlier Devices pane stay comparable.
    pub(super) fn graph_for_devices(&mut self) {
        let grid = crate::model::graph_cells::PROBE.get().is_some_and(|p| p.size.is_some());
        self.settings.graph_float = false;
        for pane in [Pane::Labeling, Pane::EditTools, Pane::Selected, Pane::Graph] { dock::hide(&mut self.dock, pane); }
        if grid { dock::hide(&mut self.dock, Pane::Explorer); }
        self.dock.main_surface_mut().split_right(egui_dock::NodeIndex::root(), if grid { 0.16 } else { 0.64 }, vec![Pane::Graph]);
    }

    /// Show force plates and EMG in GRAPH and trigger the ordinary lazy path while timing.
    pub fn bench_emg(&mut self, ctx: &egui::Context) -> usize {
        if !dock::has(&self.dock, Pane::Graph) || crate::model::graph_cells::PROBE.get().is_none_or(|p| p.size.is_none()) {
            self.set_graph_float(false);
        }
        let mut count = 0;
        for slot in self.open_views() {
            let view = &mut self.views[slot];
            crate::model::device_filter::apply_probe(view, ctx, false);
            let Some(data) = view.data.clone().filter(|d| d.devices.iter().any(|device| device.plate.is_none())) else { continue };
            view.graph.layout = Some(crate::model::graph_cells::Layout::default_for(&data));
            view.graph.request_emg = true;
            view.request_emg(ctx);
            count += 1;
        }
        count
    }

    pub fn bench_emg_pending(&self) -> bool {
        self.open_views().into_iter().any(|slot| {
            let view = &self.views[slot];
            (view.emg_requested && view.data.as_ref().is_some_and(|d| d.emg_pending))
                || view.analog_work_pending() || view.lanes.preparing() || view.graph.preparing()
                || view.filters.lock().unwrap().devices.values().any(|device|device.pending())
        })
    }

    /// Graph cells prepared, and those of them with a completed filter result.
    pub fn bench_graph_cells(&self) -> (usize, usize) {
        self.views[self.active].graph.ready_cells()
    }

    /// `--bench-hover` (v0.29.0): before playing frame `i`, every view's marker graph hovered as if
    /// the mouse were on the curve of its graphed marker `(i / 2) % (n + 1)` (`n` = off every
    /// curve): another curve, or none, every second frame.
    pub fn bench_hover(&mut self, i: usize) {
        for k in self.open_views() {
            let v = &mut self.views[k];
            let n = match (v.data.as_ref(), v.primary) {
                (Some(d), Some(p)) => graph::lanes::graphed(d, &v.selected, p).0.len(),
                _ => 0,
            };
            let at = (i / 2) % (n + 1);
            v.lanes.hover_at = (at < n).then_some(at);
            v.graph.hover = v.data.as_ref().zip(v.primary).and_then(|(d, p)| graph::lanes::graphed(d, &v.selected, p).0.get(at).copied());
        }
    }
}
