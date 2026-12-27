//! Pictures for `--screenshot`, `--capture` and the capture menu, taken over several frames.
use super::*;
use crate::pictures::capture::{FrameSpec, ViewPreset};
use crate::pictures::pixels;

/// Windows, scroll bars and highlights fade by the clock, so a picture would show how fast the
/// computer was. For commands only: the window of a person keeps its fades.
fn finish_fades_at_once(ctx: &egui::Context) {
    ctx.style_mut(|style| style.animation_time = 0.0);
}

#[derive(PartialEq)]
struct ShotView {
    file: usize,
    frame: i64,
    camera: Camera,
    rect: egui::Rect,
    scale: f32,
    size: [usize; 2],
    body: bool,
    activity: crate::model::activity::Generation,
}

#[derive(Default)]
pub(super) struct Readback {
    expected: Option<ShotView>,
    pub painted: Option<u64>,
    attempts: u8,
    sent: u64,
}

const SAVE_FAILED: &str = "캡처 그림 저장 작업이 멈췄어요.";

impl TakViewerApp {
    fn shot_view(&self, ctx: &egui::Context) -> ShotView {
        let v = self.view();
        let scale = ctx.pixels_per_point();
        let size = ctx.screen_rect().size();
        ShotView {
            file: v.file_id, frame: v.pb.frame, camera: v.cam, rect: v.scene_rect, scale,
            size: [size.x, size.y].map(|n| (n * scale).round() as usize),
            activity: v.anatomy.as_ref().map(|a| a.activity.generation).unwrap_or_default(),
            body: self.settings.scene.anatomy && (v.shown[0] || !v.has_overlays())
                && v.anatomy.as_ref().is_some_and(|a| a.frame.layer_visible.iter().any(|&on| on)),
        }
    }

    fn request_picture(&mut self, ctx: &egui::Context) {
        let mut view = self.shot_view(ctx);
        if let Some(first) = &self.readback.expected {
            // A resize can change framing. Never silently change the subject or drop its body.
            view.file = first.file;
            view.frame = first.frame;
            view.body = first.body;
            if first.rect == view.rect { view.camera = first.camera; }
        }
        self.readback.expected = Some(view);
        self.readback.painted = None;
        self.readback.sent = ctx.cumulative_pass_nr();
        self.readback.attempts += 1;
        ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot);
    }

    // The window reads a subsequent paint. Headless reads the requesting paint.
    fn accept_picture(&mut self, ctx: &egui::Context, size: [usize; 2]) -> bool {
        let actual = self.shot_view(ctx);
        let valid = self.readback.expected.as_ref() == Some(&actual) && size == actual.size
            && (!actual.body || (self.readback.painted == ctx.cumulative_pass_nr().checked_sub(1)
                && !self.waiting_for_anatomy_picture(ctx) && !self.body_painter_stopped(ctx)));
        if valid { self.readback = Readback::default(); }
        valid
    }

    fn picture_expired(&self, ctx: &egui::Context) -> bool {
        ctx.cumulative_pass_nr().saturating_sub(self.readback.sent) > 4
    }

    fn body_painter_stopped(&self, ctx: &egui::Context) -> bool {
        self.settings.scene.anatomy && !crate::anatomy::cpu_capture(ctx)
            && self.view().anatomy.as_ref().is_some_and(|a| a.painter_stopped())
    }

    fn activity_picture_error(&self) -> Option<String> {
        if crate::anatomy::driver::emg_map().is_none() { return None; }
        let scene = self.view().anatomy.as_ref()?;
        if scene.file_id != self.view().file_id || scene.activity.pending { return None; }
        scene.activity.error.as_deref().map(str::to_owned)
    }

    fn waiting_for_anatomy_picture(&self, ctx: &egui::Context) -> bool {
        if !self.settings.scene.anatomy { return false; }
        let v = self.view();
        let display = &self.settings.scene.anatomy_display;
        if (display.joint_bars || display.emg_colors) && v.anatomy.as_ref().is_some_and(|a| a.activity.pending) {
            return true;
        }
        let lines = display.gap_lines && display.layers.iter().any(|&on| on);
        if !self.anatomy.driver.as_ref().is_some_and(|d| d.ready(v) && (!lines || d.gaps_ready(v))) { return true; }
        if display.joint_bars && v.anatomy.as_ref().is_some_and(|a| !a.legs.ready_for_file(a.frame_index)) { return true; }
        !crate::anatomy::cpu_capture(ctx) && (v.shown[0] || !v.has_overlays())
            && v.anatomy.as_ref().is_some_and(|a| a.frame.layer_visible.iter().any(|&on| on) && !a.status().exact)
    }

    /// `--screenshot`: go to frame, select marker, wait a few frames, capture, save, close.
    pub(super) fn drive_auto_shot(&mut self, ctx: &egui::Context, now: f64) {
        let Some(auto) = self.auto.clone() else { return };
        if let Some(e) = &self.error {
            eprintln!("screenshot: load failed: {e}");
            self.finish_command(ctx, false);
            return;
        }
        let shot_image = ctx.input(|i| pixels::first_screenshot(&i.raw.events));
        if auto.stage >= 7 && (shot_image.as_ref().is_some_and(|img| !self.accept_picture(ctx, img.size))
            || (shot_image.is_none() && self.picture_expired(ctx))) {
            self.shot_regions = None;
            if self.readback.attempts >= 3 {
                eprintln!("{SAVE_FAILED}");
                self.finish_command(ctx, false);
            } else {
                self.auto.as_mut().unwrap().stage = 6;
                ctx.request_repaint();
            }
            return;
        }
        if let (Some(img), true) = (shot_image, auto.stage >= 7) {
            let regions = self.shot_regions.take().unwrap_or_default();
            let ppp = ctx.pixels_per_point();
            self.command_output = Some(work_queue::spawn(ctx, move || {
                crate::pictures::shot_output::write(&auto, &img, ppp, regions)
            }));
            return;
        }
        if auto.stage == 0 { finish_fades_at_once(ctx); }
        // Pictures are taken with every view's file and force plates loaded, and every graph
        // complete (its lanes come one per frame).
        let open = self.open_views();
        let settings_only = auto.comment_types && open.iter().all(|&k| self.views[k].target().is_none());
        let waiting = open.iter().any(|&k| self.views[k].busy()) || (self.view().data.is_none() && !settings_only) || self.graph_put_off;
        let processing_wait=auto.stage>0 && open.iter().any(|&k|{
            let v=&self.views[k]; v.analog_work_pending() || (v.emg_requested && v.data.as_ref().is_some_and(|d|d.emg_pending))
                || v.lanes.preparing() || v.graph.preparing() || v.filters.lock().unwrap().devices.values().any(|device|device.pending())
        });
        if self.body_painter_stopped(ctx) {
            eprintln!("그림 저장 작업이 멈췄어요.");
            self.finish_command(ctx, false);
            return;
        }
        if let Some(reason) = self.activity_picture_error() {
            eprintln!("{reason}");
            self.finish_command(ctx, false);
            return;
        }
        let anatomy_wait = auto.stage > 0 && self.waiting_for_anatomy_picture(ctx);
        if waiting || processing_wait || anatomy_wait || (auto.stage > 0 && self.body_waiting())
            || self.workspace.is_loading() || self.explorer.progress.has_work()
            || self.c3d_window.as_ref().is_some_and(|window| window.view.browser.is_waiting())
        {
            ctx.request_repaint();
            return;
        }
        let mut next = auto.clone();
        match auto.stage {
            0 => {
                let mut show_devices=false;
                for &k in &open { if let Some(data) = &self.views[k].data { crate::model::graph_cells::apply_names(data,&mut self.settings.channel_names); } show_devices |= crate::model::device_filter::apply_probe(&mut self.views[k],ctx,true);show_devices |= crate::model::graph_cells::apply_probe(&mut self.views[k]);}
                // `--graph-cells` shows the devices itself.
                show_devices &= crate::model::graph_cells::GRAPH_PROBE.get().is_none();
                if show_devices{
                    // Agent picture: a wide GRAPH, so each complete filter sentence and graph
                    // can be inspected in one image.
                    self.graph_for_devices();
                }
                if auto.c3d_export {
                    if let Some(path) = self.current_path().map(Path::to_path_buf) { self.open_c3d_export(ctx, vec![path]); }
                }
                self.open_c3d_sample(ctx);
                // `--frame` / `--select` / `--plate` / `--range` apply to every view (several
                // files compared side by side).
                for &k in &open {
                    let v = &mut self.views[k];
                    // `--pick-comment` (v0.17.1): as a click on its band block (= since v0.27.3 a
                    // double click on the `#` of its row: selected, first frame, its markers);
                    // `--frame` still wins.
                    if let Some(id) = auto.pick_comment {
                        v.goto_comment(id, now);
                    }
                    if let Some(f) = auto.frame {
                        v.pb.set_frame(f, now);
                    }
                    if let Some((a, b)) = auto.range {
                        v.set_range(a, b);
                    }
                    if let Some((a, b)) = auto.working_range {
                        v.pb.set_working_range(a, b, now);
                    }
                    if auto.reverse_playing {
                        v.pb.set_reverse(true, now);
                        v.pb.play(now);
                    }
                    // `--select A,B,C` (v0.27.0, agent pictures): several markers, the last one
                    // found the primary (as Ctrl+click one after another).
                    if let Some(shot::ShotSelection::Names(names)) = &auto.select {
                        window_command::select_markers(v, Some(names));
                    }
                    if let Some(preset) = auto.scene_view {
                        v.cam.preset = preset;
                    }
                    if self.settings.scene.anatomy {
                        if let Some(bounds)=v.data.as_ref().and_then(|data| capture::fit_bounds(data,v.pb.frame,capture::Fit::Frame,&[])) {
                            let aspect=v.scene_rect.width()/v.scene_rect.height().max(1.0);
                            v.cam.frame_box(bounds.0,bounds.1,aspect.max(0.1));
                            v.fit_pending=false;
                        }
                    }
                    v.cam.follow = auto.scene_follow;
                    v.link_labeling_to_scene(auto.labeling_link);
                    if let Some(want) = &auto.plate {
                        if let Some(p) = v.data.as_ref().and_then(|d| shot::find_plate(&d.plates, want)) {
                            v.plate = Some(p);
                        }
                    }
                    // `--hover NAME` (v0.29.0, agent pictures): the marker graph drawn as if the
                    // mouse were on that graphed marker's curve.
                    if let (Some(want), Some(d), Some(p)) = (&auto.hover, v.data.as_ref(), v.primary) {
                        let (graphed, _) = graph::lanes::graphed(d, &v.selected, p);
                        v.lanes.hover_at = graphed.iter().position(|&m| d.markers[m].name == *want);
                        v.graph.hover = d.markers.iter().position(|m| m.name == *want);
                        if v.lanes.hover_at.is_none() && v.graph.hover.is_none() {
                            eprintln!("--hover: '{want}' is not among the graphed markers");
                        }
                    }
                    // `--hide 1|2`: that file's markers hidden where a file is laid over.
                    if v.has_overlays() {
                        for &h in &auto.hide {
                            if h == 0 || v.overlays[h - 1].is_some() { v.shown[h] = false; }
                        }
                    }
                }
                if auto.comments {
                    self.show_pane(Pane::Comments);
                }
                if auto.edit_tools { self.show_pane(Pane::EditTools); }
                if auto.labeling_link {
                    self.settings.labeling_link = true;
                    self.show_pane(Pane::Labeling);
                }
                if let Some(order) = &auto.output.marker_order {
                    let names = order.names.clone();
                    use crate::pictures::shot_output::MarkerOrderPane;
                    let pane = order.pane;
                    self.refresh_marker_ui(self.active);
                    self.settings.marker_order.clear();
                    self.settings.marker_orders = crate::model::marker_order::preview(
                        &self.marker_ui[self.active].labeling.groups, &names,
                    );
                    if pane == MarkerOrderPane::Settings {
                        self.show_settings = true;
                    } else {
                        for pane in [Pane::Labeling, Pane::EditTools, Pane::Selected, Pane::Graph, Pane::Comments] {
                            dock::hide(&mut self.dock, pane);
                        }
                        self.dock.main_surface_mut().split_right(egui_dock::NodeIndex::root(), 0.67, vec![Pane::Labeling, Pane::EditTools]);
                        if pane == MarkerOrderPane::Off {
                            self.show_pane(Pane::Labeling);
                        } else {
                            self.start_labeling_reorder();
                        }
                    }
                }
                if auto.edit_pattern { self.select_pattern_for_capture(self.active); }
                if auto.edit_layout != 0 {
                    dock::hide(&mut self.dock, Pane::Selected);
                    if let Some(loc) = self.dock.find_tab(&Pane::EditTools) {
                        self.dock.remove_tab(loc);
                    }
                    if auto.edit_layout == 2 {
                        self.set_graph_float(false);
                        if let Some((node, _)) = self.dock.main_surface().find_tab(&Pane::Labeling) {
                            self.dock.main_surface_mut().split_below(node, 0.55, vec![Pane::EditTools]);
                        }
                    } else if auto.edit_layout == 3 {
                        self.settings.graph_float = false;
                        dock::hide(&mut self.dock, Pane::Graph);
                        if let Some((node, _)) = self.dock.main_surface().find_tab(&Pane::View(self.active as u8)) {
                            let [_, graph] = self.dock.main_surface_mut().split_below(node, 0.58, vec![Pane::Graph]);
                            self.dock.main_surface_mut().split_above(graph, 0.32, vec![Pane::EditTools]);
                        }
                    }
                }
                // `--edit-comment` (agent pictures): the edit of that cell shown in the active
                // view. A command run writes nothing, so it is only looked at.
                if let Some((id, field)) = auto.edit_comment {
                    let v = &self.views[self.active];
                    if let Some(c) = v.comments.list.get(id) {
                        self.comment_edit = Some(comment_list::Edit::new(self.active, v.file_id, c, v.comments.list.number(id), field, v.selection()));
                    }
                }
                // `--type-strip` (agent pictures): the strip of that comment shown as
                // right after it was made; only looked at.
                if let Some(id) = auto.type_strip {
                    let slot = self.active;
                    let file_id = self.views[slot].file_id;
                    if self.views[slot].comments.list.get(id).is_some() {
                        let number = self.views[slot].comments.list.number(id);
                        self.type_strip = Some(TypeStrip { slot, file_id, id, number, rect: egui::Rect::NOTHING, note: None, #[cfg(test)] buttons: Vec::new(), shot: true });
                    }
                }
                if auto.menu_capture {
                    self.start_menu_capture();
                }
                if auto.output.overlay_picks {
                    self.pick_views_for_shot(&open);
                }
                self.apply_graph_probe(ctx);
                // Text drawn while several files load depends on timing and decides where later
                // glyphs sit in the font atlas, which moves edge pixels of text by 1/255. Now that
                // every file is in, the atlas is made again (plain fonts for one frame, then ours),
                // so the same command always gives the same picture.
                ctx.set_fonts(egui::FontDefinitions::default());
                next.stage = 1;
            }
            1 => {
                theme::install_fonts(ctx);
                if auto.select == Some(shot::ShotSelection::Visible) {
                    for &slot in &open {
                        input::key_focus::select_visible(&mut self.views[slot], &self.settings.scene);
                    }
                }
                next.stage = 2;
            }
            2..=5 => next.stage += 1,
            // Verification of the menu capture: wait until it has finished.
            6 if self.capture.is_some() => {}
            6 if self.drive_label_shot(ctx) => {}
            6 if self.wait_for_scene_menu_shot(ctx) => {}
            6 => {
                if crate::ui::explorer::menu::preview_missing(ctx) {
                    eprintln!("screenshot: 탐색기에서 지정한 행을 찾지 못했어요.");
                    self.finish_command(ctx, false);
                    return;
                }
                if auto.output.needs_regions() || auto.output.size.is_some() {
                    self.shot_regions = Some(crate::pictures::shot_output::Regions::begin(ctx.pixels_per_point()));
                }
                self.request_picture(ctx);
                next.stage = 7;
            }
            _ => {}
        }
        self.auto = Some(next);
        ctx.request_repaint();
    }

    /// Menu "화면 캡처 저장": current frame from the current angle + top, side, front.
    pub(super) fn start_menu_capture(&mut self) {
        if self.view().remote.is_some() {
            self.notice = Some("원격 파일의 캡처 저장은 아직 지원하지 않아요.".into());
            return;
        }
        let Some(d) = &self.view().data else { return };
        if self.capture.is_some() {
            return;
        }
        let mut run = CaptureRun::new(CapturePlan {
            tak: d.take.path.clone(),
            out: None,
            frames: FrameSpec::List(vec![self.view().pb.frame]),
            views: vec![ViewPreset::Current, ViewPreset::Top, ViewPreset::Side, ViewPreset::Front],
            select: vec![],
            fit: Fit::Frame,
            names: self.settings.scene.names,
            trail: None,
            full_ui: false,
            sheet: true,
            size: [0.0, 0.0],
            exit_when_done: false,
        });
        run.request = self.action_request("capture_request", "Save Captures", || serde_json::Value::Null);
        self.capture = Some(run);
        self.readback = Readback::default();
    }

    fn finish_command(&mut self, ctx: &egui::Context, success: bool) {
        self.failed = !success;
        if let Some(result) = &self.native_command_result {
            result.set(Some(success));
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    pub(super) fn poll_command_output(&mut self, ctx: &egui::Context) -> bool {
        use std::sync::mpsc::TryRecvError;
        let Some(worker) = &self.command_output else { return false };
        let result = match worker.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return true,
            Err(TryRecvError::Disconnected) => Err("그림 저장 작업이 멈췄어요.".into()),
        };
        if let Err(error) = &result {
            eprintln!("{error}");
        }
        self.command_output = None;
        self.finish_command(ctx, result.is_ok());
        true
    }

    fn restore_capture(&mut self, run: &CaptureRun, now: f64) {
        self.history.quiet_all = true;
        let v = self.view_mut();
        if let Some(c) = run.restore_cam {
            v.cam = c;
        }
        if let Some(f) = run.restore_frame {
            v.pb.set_frame(f, now);
        }
    }

    fn fail_capture(&mut self, ctx: &egui::Context, run: &CaptureRun, msg: String) {
        self.restore_capture(run, ctx.input(|i| i.time));
        ctx.request_repaint();
        self.readback = Readback::default();
        self.action_log.result(&run.request, "capture", "Could not save captures", ||
            serde_json::json!({"saved":false, "reason":msg}));
        if run.plan.exit_when_done {
            eprintln!("capture: {msg}");
            self.finish_command(ctx, false);
        } else {
            self.error = Some(format!("캡처하지 못했어요.\n\n{msg}"));
        }
    }

    /// `--capture` / menu capture, one shot per (frame, view); see `capture.rs`.
    pub(super) fn drive_capture(&mut self, ctx: &egui::Context, now: f64) {
        let Some(mut run) = self.capture.take() else { return };
        if let Some(pending) = run.pending_image.take() {
            use std::sync::mpsc::TryRecvError;
            let result = match pending.result.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => {
                    run.pending_image = Some(pending);
                    self.capture = Some(run);
                    return;
                }
                Err(TryRecvError::Disconnected) => Err("캡처 그림 저장 작업이 멈췄어요.".into()),
            };
            run.image_result(result, pending.record);
        }
        if run.plan.exit_when_done {
            if let Some(e) = self.error.clone() {
                let reason = if run.plan.exit_when_done { format!("load failed: {e}") } else { format!("파일을 읽지 못했어요. {e}") };
                self.fail_capture(ctx, &run, reason);
                return;
            }
        }
        if self.view().data.is_none() || self.view().loading.is_some() {
            if run.plan.exit_when_done {
                self.capture = Some(run);
                ctx.request_repaint();
            }
            return;
        }
        if self.view().analog_rx.is_some() {
            // Wait for force plates / EMG so captures show them.
            self.capture = Some(run);
            ctx.request_repaint();
            return;
        }
        let shot_image = ctx.input(|i| pixels::first_screenshot(&i.raw.events));
        if run.stage == 5 {
            let received = shot_image.is_some();
            if let Some(img) = shot_image.filter(|img| self.accept_picture(ctx, img.size)) {
                self.store_capture_shot(ctx, &mut run, img);
                run.index += 1;
                run.stage = 0;
                if run.pending_image.is_some() {
                    self.capture = Some(run);
                    return;
                }
            } else if received || self.picture_expired(ctx) {
                if self.readback.attempts >= 3 {
                    self.fail_capture(ctx, &run, SAVE_FAILED.into());
                    return;
                }
                run.stage = 0;
            }
        }
        if !run.started {
            if run.plan.exit_when_done { finish_fades_at_once(ctx); }
            if let Err(msg) = self.start_capture(&mut run) {
                self.fail_capture(ctx, &run, msg);
                return;
            }
            self.capture = Some(run);
            ctx.request_repaint();
            return;
        }
        if self.body_painter_stopped(ctx) {
            self.fail_capture(ctx, &run, "캡처 그림 저장 작업이 멈췄어요.".into());
            return;
        }
        if let Some(reason) = self.activity_picture_error() {
            self.fail_capture(ctx, &run, reason);
            return;
        }
        if self.body_waiting_for(self.active) || (run.stage > 0 && self.waiting_for_anatomy_picture(ctx)) {
            self.capture = Some(run);
            ctx.request_repaint();
            return;
        }
        if run.index >= run.shots.len() {
            self.finish_capture(ctx, run, now);
            return;
        }
        match run.stage {
            0 => {
                self.setup_capture_shot(&run, now);
                run.stage = 1;
            }
            1..=3 => run.stage += 1,
            4 => {
                self.request_picture(ctx);
                run.stage = 5;
            }
            _ => {}
        }
        self.capture = Some(run);
        ctx.request_repaint();
    }

    fn start_capture(&mut self, run: &mut CaptureRun) -> Result<(), String> {
        let slot = self.active;
        let d = self.views[slot].data.as_ref().ok_or("파일이 없어요")?;
        run.started = true;
        run.tak_before = capture::stat_key(&d.take.path);
        let tak = capture::absolute(&d.take.path);
        let out = match &run.plan.out {
            Some(o) => {
                // A folder the caller chose is used as given (may already exist).
                let out = capture::absolute(&workspace::resolve_path(&o.to_string_lossy()));
                capture::check_out_dir(&out, &tak)?;
                std::fs::create_dir_all(&out).map_err(|e| format!("폴더를 만들 수 없어요: {} ({e})", out.display()))?;
                out
            }
            None => {
                // Default folder: always a new one, even when another viewer captures the
                // same file in the same second.
                let base = capture::default_out_dir(&tak, &capture::local_stamp())?;
                capture::check_out_dir(&base, &tak)?;
                capture::new_dir(&base)?
            }
        };
        run.out_dir = Some(out);
        if run.plan.exit_when_done {
            let mut found = BTreeSet::new();
            let mut last = None;
            for name in &run.plan.select {
                match d.markers.iter().position(|m| &m.name == name) {
                    Some(i) => {
                        found.insert(i);
                        last = Some(i);
                    }
                    None => run.notes.push(format!("No marker named {name}")),
                }
            }
            let v = &mut self.views[slot];
            v.selected = found;
            v.primary = last;
            let s = &mut self.settings;
            s.scene.names = run.plan.names;
            if let Some(n) = run.plan.trail {
                s.scene.history = true;
                s.scene.trail_frames = n;
                s.scene.trail_all = true;
            }
            if run.plan.full_ui {
                // GRAPH waiting behind Explorer does not take its place in the picture.
                if !dock::graph_in_front(&self.dock) { dock::hide(&mut self.dock, Pane::Graph); }
                dock::hide(&mut self.dock, Pane::Explorer);
            } else {
                self.dock = dock::scene_only(slot as u8);
            }
        }
        // The 3D view must be on screen to be captured.
        dock::focus_view(&mut self.dock, slot as u8);
        let v = &self.views[slot];
        let Some(d) = &v.data else { return Err("파일이 없어요".into()) };
        run.selected = v.selected.iter().copied().collect();
        run.restore_cam = Some(v.cam);
        run.restore_frame = Some(v.pb.frame);
        let (first, last) = (d.start_frame, d.end_frame);
        run.plan_shots(first, last);
        if run.shots.is_empty() {
            return Err("찍을 프레임이 없어요(--frames 범위 확인)".into());
        }
        Ok(())
    }

    fn setup_capture_shot(&mut self, run: &CaptureRun, now: f64) {
        let (frame, view) = run.shots[run.index];
        let v = &mut self.views[self.active];
        v.pb.playing = false;
        v.pb.set_frame(frame, now);
        let Some(d) = &v.data else { return };
        let aspect = v.scene_rect.width() / v.scene_rect.height().max(1.0);
        let bounds = capture::fit_bounds(d, frame, run.plan.fit, &run.selected);
        let cam = &mut v.cam;
        cam.preset = crate::model::camera::Preset::Perspective;
        match view.angles(capture::walk_along_x(d)) {
            Some((yaw, pitch, fov)) => {
                cam.yaw = yaw;
                cam.pitch = pitch;
                cam.fov_y = fov;
                if let Some((lo, hi)) = bounds {
                    cam.fit_box(lo, hi, aspect);
                }
            }
            None if view == ViewPreset::Persp => {
                cam.fov_y = Camera::default().fov_y;
                if let Some((lo, hi)) = bounds {
                    cam.frame_box(lo, hi, aspect);
                }
            }
            None => {
                if let Some(c) = run.restore_cam {
                    *cam = c;
                    if !run.plan.exit_when_done && cam.follow {
                        cam.pivot = v.follow_target.unwrap_or(cam.pivot);
                    }
                }
            }
        }
    }

    fn store_capture_shot(&mut self, ctx: &egui::Context, run: &mut CaptureRun, img: std::sync::Arc<egui::ColorImage>) {
        let [w, h] = img.size;
        let crop = (!run.plan.full_ui).then(|| {
            // Keep the 3D view only.
            let ppp = ctx.pixels_per_point();
            let r = self.view().scene_rect;
            let px = |v: f32| (v * ppp).round().max(0.0) as usize;
            [px(r.min.x), px(r.min.y), px(r.width()), px(r.height())]
        });
        let (Some((frame, view)), Some(out)) = (run.shots.get(run.index).copied(), run.out_dir.clone()) else { return };
        let name = run.file_name(frame, view);
        let v = self.view();
        let record = v.data.as_ref().map(|d| capture::shot_record(d, frame, view, &name, &v.cam, &run.selected));
        let command = run.plan.exit_when_done;
        let save = move || {
            let mut image = capture::Image { w, h, rgba: pixels::rgba_bytes(&img) };
            if let Some([x, y, w, h]) = crop {
                image = image.crop(x, y, w, h);
            }
            capture::save_image(&out.join(name), &image, command)?;
            Ok(image.shrink(capture::SHEET_CELL_W))
        };
        if command {
            run.pending_image = Some(capture::PendingImage { record, result: work_queue::spawn(ctx, save) });
        } else {
            run.image_result(save(), record);
        }
    }

    fn finish_capture(&mut self, ctx: &egui::Context, mut run: CaptureRun, now: f64) {
        self.restore_capture(&run, now);
        let data = self.view().data.clone();
        if run.plan.exit_when_done {
            self.command_output = Some(work_queue::spawn(ctx, move || {
                let d = data.ok_or("캡처한 파일을 찾지 못했어요.")?;
                for line in run.finish(&d, workspace::to_wsl_path(&capture::absolute(&d.take.path))) {
                    println!("{line}");
                }
                if run.output_failed || run.records.len() != run.shots.len() {
                    return Err("캡처 파일을 모두 저장하지 못했어요.".into());
                }
                Ok(())
            }));
            return;
        }
        let lines = match data {
            Some(d) => run.finish(&d, workspace::to_wsl_path(&capture::absolute(&d.take.path))),
            None => vec![],
        };
        self.log_action_from(self.result_source(&run.request), "capture", "Finished saving captures", || serde_json::json!({
            "folder": run.out_dir.as_deref().map(action_queue::path_text), "saved": !run.output_failed, "pictures": run.records.len(),
        }));
        self.capture_done = Some((run.out_dir.clone(), lines));
    }
}
