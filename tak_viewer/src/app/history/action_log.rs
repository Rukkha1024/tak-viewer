//! Record committed viewer actions and bounded gesture pairs through the background writer.

use super::action_log_writer::{io_reason, ResultMessage, Writer, CLOSE_WAIT};
use crate::app::*;
use crate::ui::action_queue::{clear_ui_queue, drain_ui_queue, path_text, start_ui_queue, UiAction};
use serde_json::{json, Value};

/// For `platform/update.rs` until its window moves to `ui/`. Everyone else calls `ui/action_queue.rs`.
pub(crate) fn ui_action(ctx: &egui::Context, kind: &'static str, text: &'static str, details: impl FnOnce() -> Value) {
    crate::ui::action_queue::ui_action(ctx, kind, text, details);
}

#[derive(Default)]
pub(in crate::app) struct ActionLog {
    writer: Option<Writer>,
    closing: Vec<Writer>,
    pub(in crate::app) note: Option<(String, f64)>,
    pub(in crate::app) keys: Vec<String>,
    sequence: u64,
    gestures: BTreeMap<(usize, MotionKind), Gesture>,
    tracked: BTreeSet<(usize, MotionKind)>,
    notices: BTreeMap<&'static str, String>,
    previous: [Option<Motion>; MAX_VIEWS],
    tick_frames: [Option<i64>; MAX_VIEWS],
    pub(in crate::app) private_save_notice: Option<(String, f64)>,
    window: Option<egui::Rect>,
    window_pending: Option<(egui::Rect, f64)>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::app) enum MotionKind {
    Playback,
    Scrub,
    Step(Key),
    Camera,
    Range,
    WorkingRange,
    GraphTime,
    GraphValue,
    GraphScroll,
}

impl MotionKind {
    fn name(self) -> &'static str {
        match self {
            Self::Playback => "Playback",
            Self::Scrub => "Scrub",
            Self::Step(_) => "Step",
            Self::Camera => "Camera",
            Self::Range => "Frame range",
            Self::WorkingRange => "Working range",
            Self::GraphTime => "Graph time view",
            Self::GraphValue => "Graph value zoom",
            Self::GraphScroll => "Graph Tracks scroll",
        }
    }

    fn kinds(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Playback => ("playback_start", "playback_end", "playback"),
            Self::Scrub => ("scrub_start", "scrub_end", "frame"),
            Self::Step(_) => ("step_start", "step_end", "frame"),
            Self::Camera => ("camera_start", "camera_end", "camera"),
            Self::Range => ("range_start", "range_end", "range"),
            Self::WorkingRange => ("working_range_start", "working_range_end", "working_range"),
            Self::GraphTime => ("graph_time_start", "graph_time_end", "graph_time"),
            Self::GraphValue => ("graph_value_start", "graph_value_end", "graph_value"),
            Self::GraphScroll => ("graph_scroll_start", "graph_scroll_end", "graph_scroll"),
        }
    }
}

/// Value zoom of each lane of each GRAPH cell.
type CellScales = [[f64; graph::conveniences::MAX_LANES]; crate::model::graph_cells::MAX_CELLS];

#[derive(Clone, Copy, PartialEq)]
enum Measure {
    Frame(i64),
    Camera(Camera),
    Range(Option<(i64, i64)>),
    GraphTime([Option<(f64, f64)>; 4]),
    GraphValue(CellScales),
    GraphScroll(f32),
}

impl Measure {
    fn json(self) -> Value {
        match self {
            Self::Frame(frame) => json!(frame),
            Self::Camera(camera) => camera_json(camera),
            Self::Range(bounds) => json!(bounds),
            Self::GraphTime(extents) => json!({"tracks": extents[0], "channels": extents[1],
                "floating_marker": extents[2], "floating_plate": extents[3]}),
            // Zoomed cells only: place in reading order from 1, scale of each lane.
            Self::GraphValue(cells) => json!({"cells": cells.iter().enumerate()
                .filter(|(_, scales)| scales.iter().any(|s| *s != 1.0))
                .map(|(at, scales)| json!({"cell": at + 1, "scales": scales})).collect::<Vec<_>>()}),
            Self::GraphScroll(offset) => json!(offset),
        }
    }
}

#[derive(Clone, Copy)]
struct Motion {
    id: usize,
    frame: i64,
    camera: Camera,
    range: views::Range,
    working: (i64, i64),
    graph_time: [Option<(f64, f64)>; 4],
    graph_value: CellScales,
    graph_scroll: (f32, Option<usize>),
}

impl Motion {
    fn of(ctx: &egui::Context, view: &View) -> Option<Self> {
        view.data.as_ref()?;
        Some(Self {
            id: view.file_id,
            frame: view.pb.frame,
            camera: view.cam,
            range: view.range,
            working: view.pb.working_range(),
            graph_time: [
                crate::ui::graph::tracks::zoom_extent(ctx, view.file_id),
                graph::action_log_extent(ctx, graph::tracks::graph_id(view.file_id)),
                graph::action_log_extent(ctx, egui::Id::new(("sel_graph", view.file_id))),
                view.plate.and_then(|plate| {
                    graph::action_log_extent(
                        ctx,
                        egui::Id::new(("plate_graph", view.file_id, plate)),
                    )
                }),
            ],
            graph_value: view.graph.zoom_scales(),
            graph_scroll: (view.tracks.scroll_offset(), view.primary),
        })
    }
}

impl Drop for ActionLog {
    fn drop(&mut self) {
        if self.pending() {
            let _ = self.finish();
        }
    }
}

struct Gesture {
    id: u64,
    file_id: usize,
    name: &'static str,
    site: Value,
    before: Measure,
    after: Measure,
    release: Release,
}

#[derive(Clone, Copy)]
enum Release {
    Playback,
    Pointer,
    Key(Key),
    Wheel(f64),
}

impl ActionLog {
    pub(in crate::app) fn on(&self) -> bool {
        self.writer.is_some()
    }

    pub(in crate::app) fn elapsed(&self) -> Option<Duration> {
        self.writer.as_ref().and_then(Writer::elapsed)
    }

    fn pending(&self) -> bool {
        self.on() || !self.closing.is_empty()
    }

    pub(in crate::app) fn emit(&self, kind: &'static str, text: impl Into<String>, details: Value) {
        if let Some(writer) = &self.writer {
            writer.emit(kind, text, details);
        }
    }

    pub(in crate::app) fn tracks(&self, slot: usize, kind: MotionKind) -> bool {
        self.tracked.contains(&(slot, kind))
    }

    pub(in crate::app) fn covers_frame(&self, slot: usize, after: i64) -> bool {
        self.tick_frames[slot] == Some(after) || self.tracks(slot, MotionKind::Scrub)
            || self.tracked.iter().any(|&(s, motion)| s == slot && matches!(motion, MotionKind::Step(_)))
    }

    fn change(
        &mut self,
        slot: usize,
        file_id: usize,
        kind: MotionKind,
        site: impl FnOnce() -> Value,
        before: Measure,
        after: Measure,
        release: Option<Release>,
    ) {
        if let Some(gesture) = self.gestures.get_mut(&(slot, kind)) {
            gesture.after = after;
            if let (Release::Wheel(_), Some(Release::Wheel(deadline))) = (gesture.release, release)
            {
                gesture.release = Release::Wheel(deadline);
            }
            self.tracked.insert((slot, kind));
        } else if let Some(release) = release {
            self.sequence += 1;
            let (id, site) = (self.sequence, site());
            let name = match (before, after) {
                (Measure::Camera(a), Measure::Camera(b))
                    if a.yaw != b.yaw || a.pitch != b.pitch =>
                {
                    "Camera orbit"
                }
                (Measure::Camera(a), Measure::Camera(b)) if a.distance != b.distance => {
                    "Camera zoom"
                }
                (Measure::Camera(_), Measure::Camera(_)) => "Camera pan",
                _ if matches!(kind, MotionKind::Step(_)) => "Frame step",
                _ => kind.name(),
            };
            let key = match release { Release::Key(key) => Some(key.name()), _ => None };
            let text = key.map_or_else(|| format!("{name} started"), |key| format!("{key}: frame step started"));
            self.emit(
                kind.kinds().0,
                text,
                json!({"gesture": id, "context": site, "before": before.json(), "keys": self.keys, "key": key}),
            );
            self.gestures.insert(
                (slot, kind),
                Gesture {
                    id,
                    file_id,
                    name,
                    site,
                    before,
                    after,
                    release,
                },
            );
            self.tracked.insert((slot, kind));
        }
    }

    fn end(&mut self, key: (usize, MotionKind)) {
        if let Some(g) = self.gestures.remove(&key) {
            let step = match g.release { Release::Key(key) => Some(key.name()), _ => None };
            let text = match (step, g.before, g.after) {
                (Some(key), Measure::Frame(before), Measure::Frame(after)) => format!("{key}: frames {before} → {after}"),
                _ => format!("{} ended", g.name),
            };
            self.emit(key.1.kinds().1, text, json!({
                "gesture": g.id, "context": g.site, "before": g.before.json(), "after": g.after.json(),
                "keys": self.keys, "key": step,
            }));
            self.tracked.insert(key);
        }
    }

    fn stop(&mut self) {
        let keys: Vec<_> = self.gestures.keys().copied().collect();
        for key in keys {
            self.end(key);
        }
        if let Some(mut writer) = self.writer.take() {
            writer.stop();
            self.closing.push(writer);
        }
        self.keys.clear();
        self.notices.clear();
        self.tracked.clear();
        self.previous.fill(None);
        self.tick_frames.fill(None);
        self.window = None;
        self.window_pending = None;
    }

    pub(in crate::app) fn finish(&mut self) -> Result<Option<PathBuf>, String> {
        self.stop();
        let mut result = Ok(None);
        let deadline = Instant::now() + CLOSE_WAIT;
        for mut writer in std::mem::take(&mut self.closing) {
            match writer.finish(deadline) {
                ResultMessage::Saved(path) if result.is_ok() => result = Ok(Some(path)),
                ResultMessage::Saved(_) => {}
                ResultMessage::Failed(why) => result = Err(why),
            }
        }
        result
    }

    fn poll(&mut self, now: f64) {
        let mut saved = None;
        let mut failed = None;
        let mut receive = |outcome| match outcome {
            ResultMessage::Saved(path) => saved = Some(path),
            ResultMessage::Failed(why) => failed = Some(why),
        };
        if let Some(outcome) = self.writer.as_ref().and_then(Writer::result) {
            self.writer = None;
            self.stop();
            receive(outcome);
        }
        self.closing.retain(|writer| {
            if let Some(outcome) = writer.result() {
                receive(outcome);
                false
            } else {
                true
            }
        });
        if let Some(note) = failed.map(|why| format!("행동 기록을 저장할 수 없어요. {why}"))
            .or_else(|| saved.map(|path| format!("Actions saved: {}", path.display()))) {
            self.note = Some((note, now));
        }
    }
}

pub(in crate::app) fn camera_json(camera: Camera) -> Value {
    json!({"preset": format!("{:?}", camera.preset), "follow": camera.follow,
        "pivot": [camera.pivot.x, camera.pivot.y, camera.pivot.z], "yaw": camera.yaw,
        "pitch": camera.pitch, "distance": camera.distance, "fov_y": camera.fov_y})
}

pub(in crate::app) fn selection_json(view: &View, selection: &views::Selection) -> Value {
    let marker = |i: usize| {
        view.data
            .as_ref()
            .and_then(|d| d.markers.get(i))
            .map(|m| &m.name)
    };
    json!({
        "markers": selection.order.iter().filter_map(|&i| marker(i)).collect::<Vec<_>>(),
        "indices": selection.order, "primary": selection.primary.and_then(marker),
        "comment": selection.comment, "comments": selection.comments.ids().collect::<Vec<_>>(),
    })
}

fn context(view: &View, slot: usize, tab: Option<u64>) -> Value {
    json!({"view": slot + 1, "layout_tab": tab, "file": view.target().map(path_text), "frame": view.pb.frame})
}

impl TakViewerApp {
    pub(in crate::app) fn toggle_action_log(&mut self, ctx: &egui::Context) {
        if self.action_log.on() {
            self.action_log.emit(
                "menu",
                "Record my actions",
                json!({"menu": "View", "checked": false}),
            );
            self.action_log.stop();
            clear_ui_queue(ctx);
        } else {
            self.start_action_log(ctx);
            self.action_log.emit(
                "menu",
                "Record my actions",
                json!({"menu": "View", "checked": true}),
            );
        }
    }

    pub(crate) fn start_action_log(&mut self, ctx: &egui::Context) {
        self.start_action_log_with(ctx, |first, snapshot| Writer::start(ctx, first, snapshot));
    }

    #[cfg(test)]
    pub(in crate::app) fn start_test_action_log(&mut self, ctx: &egui::Context, base: PathBuf) {
        self.start_action_log_with(ctx, |_, snapshot| Ok(Writer::test_start_with_snapshot(base, snapshot)));
    }

    fn start_action_log_with(
        &mut self, ctx: &egui::Context,
        start: impl FnOnce(Option<PathBuf>, Value) -> std::io::Result<Writer>,
    ) {
        let tab = self.layout_tabs.active_id();
        let mut first = None;
        let mut files = Vec::new();
        for layout in self.layout_tabs.tabs() {
            let views = layout
                .layout
                .as_ref()
                .map_or(&self.views, |runtime| &runtime.views);
            for (slot, view) in views.iter().enumerate() {
                if let Some(file) = view.target() {
                    if first.is_none() {
                        first = Some(file.to_path_buf());
                    }
                    files.push(json!({"file": path_text(file), "layout_tab": layout.id, "view": slot + 1}));
                }
                for index in 0..views::OVERLAY_LIMIT {
                    if let Some(file) = view.overlay_path_at(index) {
                        files.push(json!({"file": path_text(file), "layout_tab": layout.id, "view": slot + 1, "overlay": index + 1}));
                    }
                }
            }
        }
        let view = self.view();
        let snapshot = json!({
            "version": crate::platform::version::VERSION, "open_files": files,
            "layout_tab": tab, "layout_name": self.layout_tabs.tabs().iter()
                .find(|t| Some(t.id) == tab).map(|t| &t.name),
            "active_view": self.active + 1, "frame": view.path().map(|_| view.pb.frame),
            "selection": selection_json(view, &view.selection()), "camera": camera_json(view.cam),
        });
        match start(first, snapshot) {
            Ok(writer) => {
                self.action_log.writer = Some(writer);
                self.action_log.note = None;
                start_ui_queue(ctx);
            }
            Err(error) => {
                self.action_log.note = Some((
                    format!("행동 기록을 시작할 수 없어요. {}", io_reason(&error)),
                    ctx.input(|i| i.time),
                ))
            }
        }
    }

    pub(crate) fn finish_action_log(&mut self) -> Result<Option<PathBuf>, String> {
        self.log_action("window_exit", "Closed viewer window", || Value::Null);
        self.action_log.finish()
    }

    pub(in crate::app) fn log_action(
        &self,
        kind: &'static str,
        text: impl Into<String>,
        details: impl FnOnce() -> Value,
    ) {
        if self.action_log.on() {
            self.action_log.emit(
                kind,
                text,
                json!({
                    "context": context(self.view(), self.active, self.layout_tabs.active_id()),
                    "keys": self.action_log.keys, "data": details(),
                }),
            );
        }
    }

    pub(in crate::app) fn log_menu(&self, menu: &str, item: &str) {
        self.log_action("menu", item, || json!({"menu": menu, "item": item}));
    }

    pub(in crate::app) fn log_ssh_failure(&self, host: &str, action: &str, diagnostic: &str) {
        if !self.action_log.on() { return; }
        let reason = Self::ssh_reason(diagnostic);
        self.log_action("notice", format!("{host} · {action} · {reason}"), ||
            json!({"channel": "ssh", "host": host, "action": action, "reason": reason}));
    }

    pub(in crate::app) fn ssh_failure_note(&mut self, host: &str, action: &str, reason: &str, text: String, now: f64) {
        self.log_ssh_failure(host, action, reason);
        self.action_log.private_save_notice = Some((text.clone(), now));
        self.takm_note = Some((text, now));
    }
    pub(in crate::app) fn ssh_reason(diagnostic: &str) -> &'static str {
        let lower = diagnostic.to_ascii_lowercase();
        if lower.contains("source_changed") || lower.contains("원본이 바뀌") {
            "서버의 원본이 바뀌었어요."
        } else if lower.contains("codec_unavailable") || lower.contains("압축 패키지") {
            "서버에 압축 패키지가 없어요."
        } else if lower.contains("permission denied") || lower.contains("접근 권한") {
            "접근 권한이 없어요."
        } else if lower.contains("not found") || lower.contains("no such file") {
            "서버에서 경로를 찾지 못했어요."
        } else if lower.contains("timed out") || lower.contains("timeout") {
            "서버 응답이 늦어 연결을 마쳤어요."
        } else if lower.contains("connect") || lower.contains("연결") {
            "서버에 연결할 수 없어요."
        } else {
            "서버에서 작업을 마치지 못했어요."
        }
    }

    pub(in crate::app) fn log_deferred_action(
        &self, kind: &'static str, text: impl Into<String>, details: impl FnOnce() -> Value + Send + 'static,
    ) {
        if let Some(writer) = &self.action_log.writer {
            let site = context(self.view(), self.active, self.layout_tabs.active_id());
            let keys = self.action_log.keys.clone();
            writer.emit_deferred(kind, text, move || json!({
                "context": site, "keys": keys, "data": details(),
            }));
        }
    }

    pub(in crate::app) fn log_notice(&mut self, channel: &'static str, message: Option<&str>) {
        if !self.action_log.on() {
            return;
        }
        if let Some(message) = message {
            if self
                .action_log
                .notices
                .get(channel)
                .is_none_or(|old| old != message)
            {
                self.log_action(
                    "notice",
                    message,
                    || json!({"channel": channel, "notice": message}),
                );
                self.action_log.notices.insert(channel, message.into());
            }
        } else {
            self.action_log.notices.remove(channel);
        }
    }

    pub(in crate::app) fn log_frame_begin(&mut self, ctx: &egui::Context) {
        if !self.action_log.pending() {
            return;
        }
        self.action_log.poll(ctx.input(|i| i.time));
        if !self.action_log.on() {
            clear_ui_queue(ctx);
            return;
        }
        self.action_log.tracked.clear();
        self.action_log.tick_frames.fill(None);
        self.action_log.keys =
            if self.typing(ctx) || self.hotkey_window.open || self.dirty_prompt.is_some() {
                Vec::new()
            } else {
                ctx.input(|input| {
                    hotkeys::action_log_keys(&input.events, &self.settings.comment_hotkeys)
                })
            };
        self.action_log.previous = std::array::from_fn(|slot| Motion::of(ctx, &self.views[slot]));
    }

    pub(in crate::app) fn log_playback_edges(&mut self, ctx: &egui::Context) {
        if !self.action_log.on() || self.capture.is_some() {
            return;
        }
        let tab = self.layout_tabs.active_id();
        for (slot, view) in self.views.iter().enumerate() {
            let key = (slot, MotionKind::Playback);
            if self
                .action_log
                .gestures
                .get(&key)
                .is_some_and(|gesture| gesture.file_id != view.file_id)
            {
                self.action_log.end(key);
            }
            if view.pb.playing && view.data.is_some() {
                let frame = Measure::Frame(view.pb.frame);
                self.action_log.change(
                    slot,
                    view.file_id,
                    key.1,
                    || context(view, slot, tab),
                    frame,
                    frame,
                    Some(Release::Playback),
                );
            } else if self.action_log.gestures.contains_key(&key) {
                if let Some(gesture) = self.action_log.gestures.get_mut(&key) {
                    gesture.after = Measure::Frame(view.pb.frame);
                }
                self.action_log.end(key);
            }
        }
        // Keep the visible timer current during idle scenes.
        ctx.request_repaint_after(Duration::from_secs(1));
    }

    pub(in crate::app) fn log_playback_tick(&mut self, slot: usize, before: i64) {
        if !self.action_log.on() { return; }
        let view = &self.views[slot];
        let after = view.pb.frame;
        if before != after {
            self.action_log.tick_frames[slot] = Some(after);
            if let Some(motion) = self.action_log.previous[slot].as_mut().filter(|m| m.id == view.file_id) {
                if motion.frame == before { motion.frame = after; }
            }
        }
    }

    pub(in crate::app) fn log_step_key(&mut self, slot: usize, key: Key, before: i64) {
        let view = &self.views[slot];
        let after = view.pb.frame;
        if !self.action_log.on() || before == after { return; }
        let tab = self.layout_tabs.active_id();
        self.action_log.change(slot, view.file_id, MotionKind::Step(key), || context(view, slot, tab),
            Measure::Frame(before), Measure::Frame(after), Some(Release::Key(key)));
    }

    pub(in crate::app) fn log_frame_end(&mut self, ctx: &egui::Context) {
        if !self.action_log.on() {
            return;
        }
        let tab = self.layout_tabs.active_id();
        for action in drain_ui_queue(ctx) {
            match action {
                UiAction::Event(kind, text, details) => self.log_action(kind, text, || details),
                UiAction::Seek { slot, before, after, control, drag } => {
                    let view = &self.views[slot];
                    let site = || {
                        let mut site = context(view, slot, tab);
                        site["control"] = json!(control);
                        site
                    };
                    if drag {
                        self.action_log.change(slot, view.file_id, MotionKind::Scrub, site,
                            Measure::Frame(before), Measure::Frame(after), Some(Release::Pointer));
                    } else {
                        self.action_log.emit("frame", format!("{control}: go to frame {after}"), json!({
                            "context": site(), "before": before, "after": after, "keys": self.action_log.keys,
                        }));
                        self.action_log.tracked.insert((slot, MotionKind::Scrub));
                    }
                }
            }
        }
        if self.capture.is_none() && !self.history.quiet_all {
            self.log_playback_edges(ctx);
            self.log_motion(ctx);
        }
        self.log_playback_edges(ctx);
        self.log_window_geometry(ctx);
        self.log_visible_notices(ctx.input(|i| i.time));
    }

    fn log_window_geometry(&mut self, ctx: &egui::Context) {
        let Some((rect, now)) = ctx.input(|i| i.viewport().outer_rect.map(|rect| (rect, i.time)))
        else {
            return;
        };
        let Some(last) = self.action_log.window.replace(rect) else {
            return;
        };
        if rect != last {
            let before = self
                .action_log
                .window_pending
                .map_or(last, |(before, _)| before);
            self.action_log.window_pending = Some((before, now + 0.24));
        }
        if let Some((before, due)) = self.action_log.window_pending {
            if now < due {
                ctx.request_repaint_after(Duration::from_secs_f64(due - now));
            } else {
                self.action_log.window_pending = None;
                if before != rect {
                    let rect_json = |r: egui::Rect| {
                        json!({"x": r.min.x, "y": r.min.y,
                        "width": r.width(), "height": r.height()})
                    };
                    self.log_action(
                        "window_geometry",
                        "Moved or resized viewer window",
                        || json!({"before": rect_json(before), "after": rect_json(rect)}),
                    );
                }
            }
        }
    }

    fn log_visible_notices(&mut self, now: f64) {
        let comment_notice = self.comment_status(self.active, now).and_then(|(text, _, warn)| {
            warn.then(|| format!("⚠ {text}"))
        });
        let notices = [
            ("notice", self.notice.clone()),
            ("error", self.error.clone()),
            (
                "history",
                self.history
                    .note
                    .as_ref()
                    .filter(|(_, t)| now - t < CHANGE_NOTE_S)
                    .map(|(s, _)| s.clone()),
            ),
            (
                "save",
                self.takm_note
                    .as_ref()
                    .filter(|(_, t)| now - t < takm_save::NOTE_S)
                    .filter(|note| Some(*note) != self.action_log.private_save_notice.as_ref())
                    .filter(|note| self.action_log.private_save_notice.as_ref() != Some(*note))
                    .map(|(s, _)| s.clone()),
            ),
            (
                "overlay",
                self.overlay_note
                    .as_ref()
                    .filter(|(_, t)| now - t < overlay::NOTE_S)
                    .map(|(s, _)| s.clone()),
            ),
            ("pattern", self.pattern_status().map(str::to_owned)),
            ("preview", self.view().preview_status().map(str::to_owned)),
            ("comment", comment_notice),
        ];
        for (channel, message) in notices {
            self.log_notice(channel, message.as_deref());
        }
    }

    fn log_motion(&mut self, ctx: &egui::Context) {
        let (now, down, released, wheel) = ctx.input(|i| {
            (
                i.time,
                i.pointer.any_down(),
                i.pointer.any_released(),
                i.raw_scroll_delta != egui::Vec2::ZERO
                    || i.smooth_scroll_delta.length_sq() > 0.04
                    || i.zoom_delta() != 1.0,
            )
        });
        let tab = self.layout_tabs.active_id();
        let release = if down {
            Some(Release::Pointer)
        } else if wheel {
            Some(Release::Wheel(now + 0.24))
        } else {
            None
        };
        for (slot, view) in self.views.iter().enumerate() {
            let Some(new) = Motion::of(ctx, view) else {
                continue;
            };
            let Some(old) = self.action_log.previous[slot].filter(|old| old.id == new.id) else {
                continue;
            };
            let site = || context(view, slot, tab);
            let (mut a, mut b) = (old.camera, new.camera);
            if a.follow && b.follow {
                a.pivot = b.pivot;
            }
            // Avoid treating a preset switch or follow toggle as a drag.
            if a.preset != b.preset || a.follow != b.follow {
                b = a;
            }
            for (kind, before, after) in [
                (
                    MotionKind::Scrub,
                    Measure::Frame(old.frame),
                    Measure::Frame(new.frame),
                ),
                (MotionKind::Camera, Measure::Camera(a), Measure::Camera(b)),
                (
                    MotionKind::Range,
                    Measure::Range(old.range),
                    Measure::Range(new.range),
                ),
                (
                    MotionKind::WorkingRange,
                    Measure::Range(Some(old.working)),
                    Measure::Range(Some(new.working)),
                ),
                (
                    MotionKind::GraphTime,
                    Measure::GraphTime(old.graph_time),
                    Measure::GraphTime(new.graph_time),
                ),
                (
                    MotionKind::GraphValue,
                    Measure::GraphValue(old.graph_value),
                    Measure::GraphValue(new.graph_value),
                ),
                (
                    MotionKind::GraphScroll,
                    Measure::GraphScroll(old.graph_scroll.0),
                    Measure::GraphScroll(new.graph_scroll.0),
                ),
            ] {
                if before == after || (kind == MotionKind::Scrub && self.action_log.covers_frame(slot, new.frame)) {
                    continue;
                }
                if kind == MotionKind::GraphScroll && old.graph_scroll.1 != new.graph_scroll.1 {
                    continue;
                }
                let key = (slot, kind);
                if release.is_some() || self.action_log.gestures.contains_key(&key) {
                    self.action_log
                        .change(slot, view.file_id, kind, site, before, after, release);
                } else if matches!(kind, MotionKind::GraphTime | MotionKind::GraphValue)
                    && (released || !self.action_log.keys.is_empty())
                {
                    self.action_log.emit(kind.kinds().2, kind.name(), json!({
                        "context": site(), "before": before.json(), "after": after.json(), "keys": self.action_log.keys,
                    }));
                }
            }
        }
        let ended: Vec<_> = self
            .action_log
            .gestures
            .iter()
            .filter_map(|(key, gesture)| {
                if self.views[key.0].file_id != gesture.file_id {
                    return Some(*key);
                }
                match gesture.release {
                    Release::Pointer if !down => Some(*key),
                    Release::Key(k) if !ctx.input(|input| input.focused && input.key_down(k)) => Some(*key),
                    Release::Wheel(deadline) if now >= deadline => Some(*key),
                    Release::Wheel(deadline) => {
                        ctx.request_repaint_after(Duration::from_secs_f64(
                            (deadline - now).max(0.001),
                        ));
                        None
                    }
                    _ => None,
                }
            })
            .collect();
        for key in ended {
            self.action_log.end(key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn non_utf8_take_path_is_lossy_in_snapshot_context_and_history() {
        use std::os::unix::ffi::OsStringExt;
        let dir = tak_core::test_support::TempDir::new("action_invalid_utf8");
        let ctx = egui::Context::default();
        let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
        let path = PathBuf::from(std::ffi::OsString::from_vec(b"walk-\xff.tak".to_vec()));
        let mut take = views::sample_take("walk.tak", &["M"]);
        take.path = path.clone();
        let (_tx, rx) = std::sync::mpsc::channel();
        app.views[0].show(tak_core::view_data::ViewData::build(take), rx, 1, 1.0, 0.0);
        app.start_test_action_log(&ctx, dir.join("record"));
        app.push_history(vec![undo::Part::Frame { file: path, before: 0, after: 1 }]);
        let saved = app.finish_action_log().unwrap().unwrap();
        let lines: Vec<Value> = std::fs::read_to_string(saved).unwrap().lines()
            .map(|line| serde_json::from_str(line).unwrap()).collect();
        assert_eq!(lines[0]["details"]["open_files"][0]["file"], "walk-�.tak");
        assert_eq!(lines[1]["details"]["context"]["file"], "walk-�.tak");
        assert_eq!(lines[1]["details"]["data"]["parts"][0]["data"]["file"], "walk-�.tak");
    }

    #[test]
    fn failure_notice_wins_when_previous_recording_finishes_in_same_poll() {
        let mut log = ActionLog::default();
        log.writer = Some(Writer::test_completed(ResultMessage::Failed("저장 공간이 부족해요.".into())));
        log.closing.push(Writer::test_completed(ResultMessage::Saved("older/actions.jsonl".into())));
        log.poll(1.0);
        assert!(!log.pending());
        assert_eq!(log.note.as_ref().unwrap().0, "행동 기록을 저장할 수 없어요. 저장 공간이 부족해요.");
    }

    #[test]
    fn gesture_frames_merge_and_stop_closes_open_gestures() {
        let temp = tak_core::test_support::TempDir::new("action_gesture");
        let mut log = ActionLog::default();
        log.writer = Some(Writer::test_start(temp.join("record")));
        for frame in 2..15 {
            log.change(
                0,
                23,
                MotionKind::Scrub,
                || json!({"view": 1}),
                Measure::Frame(frame - 1),
                Measure::Frame(frame),
                Some(Release::Pointer),
            );
        }
        let path = log.finish().unwrap().unwrap();
        let lines: Vec<Value> = std::fs::read_to_string(path)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let kinds: Vec<_> = lines
            .iter()
            .map(|line| line["kind"].as_str().unwrap())
            .collect();
        assert_eq!(kinds, ["start", "scrub_start", "scrub_end", "stop"]);
        assert_eq!(lines[2]["details"]["before"], 1);
        assert_eq!(lines[2]["details"]["after"], 14);
        assert_eq!(
            lines[1]["details"]["gesture"],
            lines[2]["details"]["gesture"]
        );
    }

    #[test]
    fn records_only_shortcut_names_and_keeps_text_and_paste_private() {
        let ctx = egui::Context::default();
        let key = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        let secret = "Synthetic-secret-1234";
        let events = vec![
            egui::Event::Text(secret.into()),
            egui::Event::Paste(secret.into()),
            key(Key::P),
            key(Key::ArrowRight),
        ];
        assert_eq!(
            hotkeys::action_log_keys(&events, &BTreeMap::new()),
            ["Right"]
        );
        let app = TakViewerApp::build(&ctx, None, vec![], None, None);
        assert!(!app.action_log.on());
        app.log_action("off", "Off", || panic!("built details with recording off"));
        crate::ui::action_queue::ui_action(&ctx, "off", "Off", || {
            panic!("built UI details with recording off")
        });
    }

    #[test]
    fn a_seek_is_written_once_and_never_after_a_stop() {
        let temp = tak_core::test_support::TempDir::new("action_seek_once");
        let ctx = egui::Context::default();
        let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
        let (_tx, rx) = std::sync::mpsc::channel();
        app.views[0].show(views::sample_data("seek.tak", &["M"]), rx, 1, 1.0, 0.0);
        let seek = |before, after| action_queue::ui_seek(&ctx, 0, before, after, "Timeline", false);
        let frames = |path: PathBuf| -> Vec<(i64, i64)> {
            std::fs::read_to_string(path).unwrap().lines().map(|line| serde_json::from_str::<Value>(line).unwrap())
                .filter(|line| line["kind"] == "frame")
                .map(|line| (line["details"]["before"].as_i64().unwrap(), line["details"]["after"].as_i64().unwrap())).collect()
        };
        seek(1, 2); // Not recording yet.
        app.start_test_action_log(&ctx, temp.join("first"));
        seek(2, 5);
        app.log_frame_end(&ctx);
        app.log_frame_end(&ctx);
        seek(5, 7); // Still waiting when the recording stops.
        app.toggle_action_log(&ctx);
        assert_eq!(frames(app.action_log.finish().unwrap().unwrap()), [(2, 5)]);
        seek(7, 9);
        assert!(action_queue::drain_ui_queue(&ctx).is_empty(), "the stop empties and closes the queue");
        app.start_test_action_log(&ctx, temp.join("second"));
        app.log_frame_end(&ctx);
        assert_eq!(frames(app.action_log.finish().unwrap().unwrap()), []);
    }

    #[test]
    fn committed_undo_parts_are_logged_before_history_merges() {
        use undo::Part;
        let temp = tak_core::test_support::TempDir::new("action_coverage");
        let ctx = egui::Context::default();
        let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
        app.action_log.writer = Some(Writer::test_start(temp.join("record")));
        let file = PathBuf::from("test.tak");
        for frame in 2..4 {
            app.push_history(vec![Part::Frame {
                file: file.clone(),
                before: frame - 1,
                after: frame,
            }]);
        }
        let comment = Comment {
            id: 7,
            markers: vec!["LKNE".into()],
            start: 3,
            end: 4,
            comment_type: String::new(),
            type_meaning: None,
            text: "여기 확인".into(),
        };
        app.push_history(vec![Part::Comment {
            file,
            change: Change::Added(comment),
            cleared: None,
        }]);
        assert_eq!(app.history.actions, ["Frame", "Frame", "Comment"]);
        assert_eq!(app.history.kinds(), ["Comment"]);
        let path = app.action_log.finish().unwrap().unwrap();
        let lines: Vec<Value> = std::fs::read_to_string(path)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(lines[1]["kind"], "frame");
        assert_eq!(lines[2]["kind"], "frame");
        assert_eq!(lines[3]["kind"], "comment_add");
        assert_eq!(
            lines[3]["details"]["data"]["parts"][0]["data"]["change"]["after"]["text"],
            "여기 확인"
        );
    }
}
