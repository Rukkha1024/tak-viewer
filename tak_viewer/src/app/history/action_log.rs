//! Record committed viewer actions and bounded gesture pairs through the background writer.

use super::action_log_writer::{io_reason, ResultMessage, Writer, CLOSE_WAIT};
pub(in crate::app) use super::action_log_writer::{PathSample, Request};
use crate::model::action_source::{unknown_source, ActionSource};
use crate::app::*;
use crate::ui::action_queue::{clear_ui_queue, drain_ui_queue, path_text, start_ui_queue, UiAction};
use serde_json::{json, Value};
mod edit;
mod panels;
mod state;
mod path;
#[cfg(test)]
mod recovery;
#[cfg(test)]
mod embedded_tests;
#[cfg(test)]
mod widget_routes;

/// For `platform/update.rs` until its window moves to `ui/`. Everyone else calls `ui/action_queue.rs`.
pub(crate) fn ui_action(ctx: &egui::Context, response: Option<&egui::Response>, kind: &'static str, text: &'static str, details: impl FnOnce() -> Value) {
    let source = response.map_or_else(|| crate::ui::action_queue::window_close_source(ctx),
        |r| crate::ui::action_queue::widget_source(r, crate::model::action_source::Via::Button));
    crate::ui::action_queue::ui_action_from(ctx, source, kind, text, details);
}

#[derive(Default)]
pub(in crate::app) struct ActionLog {
    pub(in crate::app) command_started: bool,
    pub(in crate::app) agent_request: Option<Request>,
    pub(in crate::app) replay_rows: std::cell::Cell<u64>,
    pub(in crate::app) save_previews: Vec<(Request, std::sync::mpsc::Receiver<bool>)>,
    agent_motion: BTreeMap<(usize, MotionKind), (Option<layout_tabs::TabId>, usize, ActionSource)>,
    pub(in crate::app) held: Option<Box<super::undo::Base>>,
    pub(in crate::app) origins: std::collections::HashMap<super::undo::SourceKey, super::undo::Origin>,
    current: Option<ActionSource>,
    pub(in crate::app) tab_source: Option<(u8, ActionSource)>,
    zoom_key: Option<ActionSource>,
    separator: Option<(usize, usize, ActionSource)>,
    pub(in crate::app) exit_source: Option<ActionSource>,
    pub(in crate::app) drawn: [Option<scene::Drawn>; MAX_VIEWS],
    screen: Option<std::sync::Arc<state::Screen>>,
    pointer: path::Pointer,
    queue_ctx: Option<egui::Context>,
    writer: Option<Writer>,
    closing: Vec<Writer>,
    pub(in crate::app) note: Option<(String, f64)>,
    pub(in crate::app) converting: Option<PathBuf>,
    pub(in crate::app) owner: Option<PathBuf>,
    switched_file: bool,
    pub(in crate::app) recordings: super::watch::Recordings,
    pub(in crate::app) keys: Vec<String>,
    sequence: u64,
    gestures: BTreeMap<(usize, MotionKind), Gesture>,
    motion_sources: BTreeMap<(usize, MotionKind), ActionSource>,
    tab_wheel: bool,
    ended: BTreeMap<(usize, MotionKind), (u64, ActionSource)>,
    tracked: BTreeSet<(usize, MotionKind)>,
    notices: BTreeMap<&'static str, String>,
    previous: [Option<Motion>; MAX_VIEWS],
    tick_frames: [Option<i64>; MAX_VIEWS],
    stops: [Option<(ActionSource, &'static str)>; MAX_VIEWS],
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

// Adding an action also needs a source in cli-coverage.csv.
#[cfg(test)]
const _: fn(MotionKind) = |action| match action {
    MotionKind::Playback { .. } | MotionKind::Scrub { .. } | MotionKind::Step { .. }
    | MotionKind::Camera { .. } | MotionKind::Range { .. } | MotionKind::WorkingRange { .. }
    | MotionKind::GraphTime { .. } | MotionKind::GraphValue { .. } | MotionKind::GraphScroll { .. } => (),
};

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
pub(in crate::app) enum Measure {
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

#[derive(Clone, Copy, PartialEq)]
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
    source: ActionSource,
    id: u64,
    file_id: usize,
    name: &'static str,
    site: Value,
    before: Measure,
    after: Measure,
    release: Release,
}

#[derive(Clone, Copy)]
pub(in crate::app) enum Release {
    Playback,
    Pointer,
    Key(Key),
    Wheel(f64),
}

impl ActionLog {
    /// One frame may contain a key on one control and a drag in a different view.
    pub(in crate::app) fn mark_motion(&mut self, slot: usize, part: &str, source: ActionSource) {
        if !self.on() { return; }
        let kind = match part {
            "camera" => MotionKind::Camera,
            "frame" => MotionKind::Scrub,
            "playback" => MotionKind::Playback,
            "range" => MotionKind::Range,
            "working_range" => MotionKind::WorkingRange,
            "graph_time" => MotionKind::GraphTime,
            "graph_value" => MotionKind::GraphValue,
            "graph_scroll" => MotionKind::GraphScroll,
            _ => return,
        };
        self.motion_sources.insert((slot, kind), source);
    }

    pub(in crate::app) fn on(&self) -> bool {
        self.writer.is_some()
    }

    pub(in crate::app) fn elapsed(&self) -> Option<Duration> {
        self.writer.as_ref().and_then(Writer::elapsed)
    }

    pub(in crate::app) fn pending(&self) -> bool {
        self.on() || !self.closing.is_empty()
    }

    pub(in crate::app) fn emit(&self, source: ActionSource, kind: &'static str, text: impl Into<String>, details: Value) {
        if let Some(writer) = &self.writer {
            writer.emit(source, kind, text, details);
        }
    }

    // Input from the drawing frame belongs to a person, never the live command.
    fn keys_for(&self, source: ActionSource) -> &[String] {
        if source.without_cause() == ActionSource::agent() { &[] } else { &self.keys }
    }

    fn active_agent_request(&self, source: ActionSource) -> Option<&Request> {
        self.agent_request.as_ref().filter(|ticket| self.result_source(ticket) == source)
    }

    /// Even when off or overloaded keep the origin, with no link to a missing line.
    pub(in crate::app) fn request(&self, source: ActionSource, kind: &'static str, text: &'static str,
        details: impl FnOnce() -> Value) -> Option<Request> {
        if let Some(ticket) = self.active_agent_request(source) { return Some(ticket.clone()); }
        match &self.writer {
            Some(writer) => writer.request(source, kind, text, details()),
            None => Some(Request::detached(source)),
        }
    }

    pub(in crate::app) fn result_source(&self, request: &Request) -> ActionSource {
        self.writer.as_ref().map_or_else(|| request.source(), |writer| writer.result_source(request))
    }

    /// Results inherit the request source and cause within the original recording.
    pub(in crate::app) fn result(&self, request: &Request, kind: &'static str, text: &'static str,
        details: impl FnOnce() -> Value) {
        if let Some(writer) = &self.writer {
            writer.emit(self.result_source(request), kind, text, details());
        }
    }

    /// Check before comparing the next drawn frame. Only a queued full snapshot clears this.
    pub(in crate::app) fn needs_full_state(&self) -> bool {
        self.writer.as_ref().is_some_and(Writer::needs_full)
    }

    /// Supply an object of absolute fields. Capture shared data lazily, serialize on the writer.
    pub(in crate::app) fn state<F>(&self, source: ActionSource, full: bool, capture: impl FnOnce() -> F)
    where F: FnOnce() -> Value + Send + 'static {
        if let Some(writer) = &self.writer {
            if !full || writer.retry_delay().is_none() {
                writer.state_line(source, full, capture());
            }
        }
    }

    /// Supply one drawn sample. Use gesture_source for the opening source and id.
    pub(in crate::app) fn path(&self, sample: impl FnOnce() -> (ActionSource, PathSample)) {
        if let Some(writer) = &self.writer {
            let (source, value) = sample();
            writer.sample(source, value);
        }
    }

    /// During a gesture, use its original source even if the input changed.
    pub(in crate::app) fn gesture_source(&self, key: (usize, MotionKind)) -> Option<(u64, &ActionSource)> {
        self.gestures.get(&key).map(|g| (g.id, &g.source))
    }

    pub(in crate::app) fn tracks(&self, slot: usize, kind: MotionKind) -> bool {
        self.tracked.contains(&(slot, kind))
    }

    pub(in crate::app) fn playback_moved(&self, slot: usize) -> bool {
        let key = (slot, MotionKind::Playback);
        self.gestures.contains_key(&key) || self.ended.contains_key(&key)
    }

    pub(in crate::app) fn covers_frame(&self, slot: usize, after: i64) -> bool {
        self.tick_frames[slot] == Some(after) || self.tracks(slot, MotionKind::Scrub)
            || self.tracked.iter().any(|&(s, motion)| s == slot && matches!(motion, MotionKind::Step(_)))
    }

    /// Begin with a release condition or continue an open gesture. Only the first source sticks.
    pub(in crate::app) fn change(
        &mut self,
        source: ActionSource,
        slot: usize,
        file_id: usize,
        kind: MotionKind,
        site: impl FnOnce() -> Value,
        before: Measure,
        after: Measure,
        release: Option<Release>,
    ) {
        if !self.on() { return; }
        if self.gestures.get(&(slot, kind)).is_some_and(|g| {
            g.file_id != file_id || source.changes_origin(g.source)
                || release.is_some_and(|next| match (g.release, next) {
                    (Release::Key(a), Release::Key(b)) => a != b,
                    (a, b) => std::mem::discriminant(&a) != std::mem::discriminant(&b),
                })
        }) {
            self.end((slot, kind));
        }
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
                source.clone(),
                kind.kinds().0,
                text,
                json!({"gesture": id, "context": site, "before": before.json(), "keys": self.keys_for(source), "key": key}),
            );
            self.gestures.insert(
                (slot, kind),
                Gesture {
                    source,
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

    pub(in crate::app) fn playback_edit(&mut self, slot: usize, source: ActionSource) {
        if self.on() && self.gestures.contains_key(&(slot, MotionKind::Playback)) {
            self.stops[slot] = Some((source, "edit"));
        }
    }

    /// End once, keeping the original source and latest absolute value.
    pub(in crate::app) fn end(&mut self, key: (usize, MotionKind)) {
        if let Some(g) = self.gestures.remove(&key) {
            self.ended.insert(key, (g.id, g.source.clone()));
            let step = match g.release { Release::Key(key) => Some(key.name()), _ => None };
            let text = match (step, g.before, g.after) {
                (Some(key), Measure::Frame(before), Measure::Frame(after)) => format!("{key}: frames {before} → {after}"),
                _ => format!("{} ended", g.name),
            };
            let mut details = json!({
                "gesture": g.id, "context": g.site, "before": g.before.json(), "after": g.after.json(),
                "keys": self.keys_for(g.source), "key": step,
            });
            if key.1 == MotionKind::Playback {
                let (stopper, reason) = self.stops[key.0].take().unwrap_or_else(|| (unknown_source(), "unknown"));
                details["stopper"] = json!(stopper);
                details["reason"] = json!(reason);
            }
            self.emit(g.source, key.1.kinds().1, text, details);
            self.tracked.insert(key);
        }
    }

    /// A marker save rebinds the view to the resolved path of the same file.
    pub(in crate::app) fn records(&self, path: Option<&Path>) -> bool {
        let resolved = self.writer.as_ref().and_then(Writer::resolved).map(PathBuf::as_path);
        self.owner.as_deref().zip(path).is_some_and(|(p, q)| super::action_log_writer::same_take(p, resolved, q))
    }

    #[cfg(test)]
    pub(in crate::app) fn test_limit(&self, bytes: usize) { self.writer.as_ref().unwrap().test_limit(bytes); }

    pub(in crate::app) fn finishing_paths(&self) -> impl Iterator<Item = &PathBuf> {
        self.closing.iter().flat_map(|w| [w.owner(), w.resolved()]).flatten()
    }

    /// Recordings not finished yet. Their rows in the file look cut off.
    pub(in crate::app) fn running_ids(&self) -> Vec<String> {
        self.writer.iter().chain(&self.closing).filter_map(Writer::id).collect()
    }

    pub(in crate::app) fn trouble(&self) -> Option<String> {
        self.writer.iter().chain(&self.closing).find_map(Writer::trouble)
    }

    pub(in crate::app) fn stop(&mut self) {
        self.command_started = false;
        self.owner = None;
        if let Some(ctx) = self.queue_ctx.take() { clear_ui_queue(&ctx); }
        let last = self.screen.take();
        let keys: Vec<_> = self.gestures.keys().copied().collect();
        for key in keys {
            if key.1 == MotionKind::Playback {
                self.stops[key.0] = Some((ActionSource::program(), "recording"));
            }
            self.end(key);
        }
        if let Some(mut writer) = self.writer.take() {
            if let Some(screen) = last {
                writer.final_state(move || screen.json());
            }
            writer.stop_from(self.current.unwrap_or_else(ActionSource::program));
            self.closing.push(writer);
        }
        self.held = None;
        self.origins.clear();
        self.stops.fill(None);
        self.keys.clear();
        self.ended.clear();
        self.motion_sources.clear();
        self.agent_motion.clear();
        self.tab_wheel = false;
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
    pub(in crate::app) fn action_source(&self) -> ActionSource {
        self.action_log.current.unwrap_or_else(ActionSource::program)
    }

    /// Scope one dispatch, including nested callbacks. Never carry it to the next widget.
    pub(in crate::app) fn with_source<T>(&mut self, source: ActionSource, run: impl FnOnce(&mut Self) -> T) -> T {
        let previous = self.action_log.current.replace(source);
        let result = run(self);
        self.action_log.current = previous;
        result
    }

    pub(in crate::app) fn action_request(&self, kind: &'static str, text: &'static str,
        details: impl FnOnce() -> Value) -> Request {
        let source = self.action_source();
        self.action_log.request(source, kind, text, || json!({
            "context": context(self.view(), self.active, self.layout_tabs.active_id()),
            "keys": self.action_log.keys_for(source), "data": details(),
        })).unwrap_or_else(|| Request::detached(source))
    }

    pub(in crate::app) fn result_source(&self, request: &Request) -> ActionSource {
        self.action_log.result_source(request)
    }

    pub(in crate::app) fn with_result<T>(&mut self, request: &Request, run: impl FnOnce(&mut Self) -> T) -> T {
        self.with_source(self.result_source(request), run)
    }

    pub(in crate::app) fn toggle_action_log(&mut self, ctx: &egui::Context) {
        if self.action_log.on() {
            self.prepare_log_stop();
            self.action_log.emit(
                self.action_source(),
                "menu",
                "Record my actions",
                json!({"menu": "View", "checked": false}),
            );
            self.action_log.stop();
        } else {
            self.start_action_log(ctx);
            self.action_log.emit(
                self.action_source(),
                "menu",
                "Record my actions",
                json!({"menu": "View", "checked": true}),
            );
        }
    }

    pub(crate) fn start_action_log(&mut self, ctx: &egui::Context) {
        if self.action_log.pending() || self.action_log.converting.is_some() {
            self.action_log.note = Some(("이전 녹화 준비나 저장이 끝나면 다시 눌러 주세요.".into(), ctx.input(|i| i.time)));
            return;
        }
        let now = ctx.input(|i| i.time);
        self.action_log.command_started = false;
        let Some(path) = self.view().path().filter(|_| self.view().data.is_some()).map(Path::to_owned) else {
            self.action_log.note = Some(("먼저 파일을 열어 주세요.".into(), now));
            return;
        };
        if remote_ui::is_remote_key(&path) {
            self.action_log.note = Some(("서버 파일에는 녹화할 수 없어요.".into(), now));
            return;
        }
        if !tak_core::takm::is_takm_path(&path) {
            if self.takm_job.is_some() || self.takm_batch.is_some() {
                self.action_log.note = Some(("파일 변환이 끝나면 다시 눌러 주세요.".into(), now));
                return;
            }
            self.action_log.converting = Some(path.clone());
            self.save_takm(ctx, path);
            if self.takm_job.is_none() { self.action_log.converting = None; }
            return;
        }
        self.record_in(ctx, path);
    }

    pub(in crate::app) fn record_in(&mut self, ctx: &egui::Context, path: PathBuf) {
        let source = self.action_source();
        let Some(data) = self.live_views().find(|v| v.path() == Some(path.as_path())).and_then(|v| v.data.clone()) else {
            self.action_log.note = Some(("녹화할 파일이 닫혔어요.".into(), ctx.input(|i| i.time)));
            return;
        };
        let stamp = self.live_views().find(|v| v.path() == Some(path.as_path())).and_then(|v| v.source_stamp.clone());
        self.start_action_log_with(ctx, |_, snapshot| Writer::start(ctx, source, Some(path.clone()), move || {
            let mut details = snapshot();
            details["marker_digest"] = json!(crate::model::action_replay::take_digest(&data.take));
            details
        }).inspect(|writer| {
            if let Some(stamp) = stamp { writer.track_source(stamp); }
        }));
        if self.action_log.on() { self.action_log.owner = Some(path); }
    }

    #[cfg(test)]
    pub(in crate::app) fn start_test_action_log(&mut self, ctx: &egui::Context, base: PathBuf) {
        let source = self.action_source();
        self.start_action_log_with(ctx, |_, snapshot| Ok(Writer::test_start_from(base, source, snapshot)));
    }

    #[cfg(test)]
    pub(in crate::app) fn assert_one_menu_click(&mut self) {
        let log = self.finish_action_log().unwrap().unwrap();
        let mut output = Vec::new();
        assert_eq!(crate::command::read_actions::run_to(
            &[log.display().to_string(), "--counts".into(), "--json".into()], &mut output), 0);
        let counts: Value = serde_json::from_slice(&output).unwrap();
        let items = counts["items"].as_array().unwrap();
        assert_eq!(items.iter().map(|r| r["mouse"].as_u64().unwrap()).sum::<u64>(), 1, "{items:?}");
    }

    fn start_action_log_with(
        &mut self, ctx: &egui::Context,
        start: impl FnOnce(Option<PathBuf>, Box<dyn FnOnce() -> Value + Send>) -> std::io::Result<Writer>,
    ) {
        self.clear_history_sources();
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
                    files.push((file.to_owned(), layout.id, slot + 1, None));
                }
                for index in 0..views::OVERLAY_LIMIT {
                    if let Some(file) = view.overlay_path_at(index) {
                        files.push((file.to_owned(), layout.id, slot + 1, Some(index + 1)));
                    }
                }
            }
        }
        self.action_log.drawn.fill(None);
        let view = self.view();
        let screen = std::sync::Arc::new(state::Screen::capture(self, ctx));
        let initial = screen.clone();
        let name = self.layout_tabs.tabs().iter().find(|t| Some(t.id) == tab).map(|t| t.name.clone());
        let active = self.active + 1;
        let frame = view.path().map(|_| view.pb.frame);
        let camera = view.cam;
        let data = view.data.clone();
        let indices = view.ordered_selection();
        let primary = view.primary;
        let comment = view.picked;
        let comments = view.comment_selection.shared_ranks();
        let snapshot = Box::new(move || {
            let marker = |i: usize| data.as_ref()?.markers.get(i).map(|m| &m.name);
            let files = files.into_iter().map(|(file, id, slot, overlay)| {
                let mut f = json!({"file":path_text(&file), "layout_tab":id, "view":slot});
                if let Some(index) = overlay { f["overlay"] = json!(index); }
                f
            }).collect::<Vec<_>>();
            json!({
                "state":initial.json(), "version":crate::platform::version::VERSION, "open_files":files,
                "layout_tab":tab, "layout_name":name, "active_view":active, "frame":frame,
                "camera":camera_json(camera), "selection":{
                    "markers":indices.iter().copied().filter_map(marker).collect::<Vec<_>>(),
                    "indices":indices, "primary":primary.and_then(marker),
                    "comment":comment, "comments":comments.keys().collect::<Vec<_>>(),
                }
            })
        });
        match start(first, snapshot) {
            Ok(writer) => {
                self.action_log.screen = Some(screen);
                self.action_log.pointer = Default::default();
                self.action_log.queue_ctx = Some(ctx.clone());
                self.action_log.recordings.saved = None;
                self.action_log.recordings.settling = None;
                self.action_log.recordings.previous = None;
                self.action_log.writer = Some(writer);
                self.action_log.note = None;
                start_ui_queue(ctx);
                crate::model::action_source::PanelDraw::recording(ctx, true);
            }
            Err(error) => {
                self.action_log.note = Some((
                    format!("행동 기록을 시작할 수 없어요. {}", io_reason(&error)),
                    ctx.input(|i| i.time),
                ))
            }
        }
    }

    fn prepare_log_stop(&mut self) {
        if let Some(ctx) = self.action_log.queue_ctx.clone() {
            self.drain_actions(&ctx);
            // Ending gestures can overflow even when no earlier sample was lost.
            self.action_log.screen = Some(std::sync::Arc::new(state::Screen::capture(self, &ctx)));
        }
    }

    pub(crate) fn finish_action_log(&mut self) -> Result<Option<PathBuf>, String> {
        self.prepare_log_stop();
        self.end_recorded_edits();
        let source = self.action_log.exit_source.take().unwrap_or_else(|| self.action_source());
        self.log_action_from(source, "window_exit", "Closed viewer window", || Value::Null);
        self.action_log.finish()
    }

    pub(in crate::app) fn log_action(
        &self,
        kind: &'static str,
        text: impl Into<String>,
        details: impl FnOnce() -> Value,
    ) {
        self.log_action_from(self.action_source(), kind, text, details);
    }

    pub(in crate::app) fn log_action_from(
        &self, source: ActionSource, kind: &'static str, text: impl Into<String>, details: impl FnOnce() -> Value,
    ) {
        if self.action_log.on() && self.action_log.active_agent_request(source).is_none() {
            self.action_log.emit(
                source,
                kind,
                text,
                json!({
                    "context": context(self.view(), self.active, self.layout_tabs.active_id()),
                    "keys": self.action_log.keys_for(source), "data": details(),
                }),
            );
        }
    }

    pub(in crate::app) fn log_menu(&self, menu: &str, item: &str) {
        self.log_action("menu", item, || json!({"menu": menu, "item": item}));
    }

    pub(in crate::app) fn log_box_close(&self, ctx: &egui::Context, name: &'static str) {
        if self.action_log.on() {
            self.log_action_from(crate::ui::action_queue::window_close_source(ctx), "window_close",
                "Closed window", || json!({"window":name}));
        }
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
        &self, source: ActionSource, kind: &'static str, text: impl Into<String>, details: impl FnOnce() -> Value + Send + 'static,
    ) {
        if self.action_log.active_agent_request(source).is_some() { return; }
        if let Some(writer) = &self.action_log.writer {
            let site = context(self.view(), self.active, self.layout_tabs.active_id());
            let keys = self.action_log.keys_for(source).to_vec();
            writer.emit_deferred(source, kind, text, move || json!({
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
                self.log_action_from(ActionSource::program(),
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

    // Window commands run before frame_begin clears the input from the previous draw.
    pub(in crate::app) fn queue_agent_motion(&mut self, source: ActionSource) {
        for (&key, &owner) in &self.action_log.motion_sources {
            if source == owner {
                let target = (self.layout_tabs.active_id(), self.views[key.0].file_id, source);
                self.action_log.agent_motion.insert(key, target);
            }
        }
    }

    pub(in crate::app) fn log_frame_begin(&mut self, ctx: &egui::Context) {
        if !self.action_log.pending() {
            return;
        }
        if self.action_log.owner.is_some() && self.action_log.writer.as_ref().is_some_and(|w| w.resolved().is_some()) {
            if !self.layout_tabs.tabs().iter().any(|tab| {
                tab.layout.as_ref().map_or(&self.views, |r| &r.views).iter().any(|v| self.action_log.records(v.path()))
            }) {
                self.action_log.switched_file = true;
                self.action_log.stop();
            }
        }
        self.action_log.poll(ctx.input(|i| i.time));
        if !self.action_log.on() {
            clear_ui_queue(ctx);
            return;
        }
        self.action_log.tracked.clear();
        if ctx.output(|o| o.num_completed_passes == 0) {
            self.action_log.ended.clear();
            self.action_log.motion_sources.clear();
            self.action_log.tab_wheel = false;
        }
        for (key, (tab, file, source)) in std::mem::take(&mut self.action_log.agent_motion) {
            if tab == self.layout_tabs.active_id() && self.views[key.0].file_id == file {
                self.action_log.motion_sources.insert(key, source);
            }
        }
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
                self.action_log.stops[slot] = Some((ActionSource::program(), "file"));
                self.action_log.end(key);
            }
            if view.pb.playing && view.data.is_some() {
                let frame = Measure::Frame(view.pb.frame);
                let source = self.action_log.gestures.get(&key).map(|g| g.source)
                    .or_else(|| self.action_log.motion_sources.get(&key).copied())
                    .unwrap_or_else(ActionSource::program);
                self.action_log.change(
                    source,
                    slot,
                    view.file_id,
                    key.1,
                    || context(view, slot, tab),
                    frame,
                    frame,
                    Some(Release::Playback),
                );
            } else if self.action_log.gestures.contains_key(&key) {
                // The pair keeps the initiator. A separate pause names the control that stopped it.
                let pause = self.action_log.motion_sources.get(&key).copied();
                if let Some(source) = pause.or_else(|| self.action_log.motion_sources.get(&(slot, MotionKind::Scrub)).copied()) {
                    self.action_log.stops[slot].get_or_insert((source, "control"));
                    self.action_log.emit(source, "playback_pause", "Paused playback",
                        json!({"context":context(view, slot, tab),"frame":view.pb.frame,"pause_requested":pause.is_some()}));
                }
                if let Some(gesture) = self.action_log.gestures.get_mut(&key) {
                    gesture.after = Measure::Frame(view.pb.frame);
                }
                self.action_log.end(key);
            }
        }
        // Keep the visible timer current during idle scenes.
        ctx.request_repaint_after(Duration::from_secs(1));
    }

    pub(in crate::app) fn log_playback_tick(&mut self, slot: usize, before: i64, (playing, wraps): (bool, u64)) {
        if !self.action_log.on() { return; }
        let view = &self.views[slot];
        let after = view.pb.frame;
        if playing && (wraps != view.pb.wraps || !view.pb.playing) {
            if !view.pb.playing && self.action_log.gestures.contains_key(&(slot, MotionKind::Playback)) {
                self.action_log.stops[slot] = Some((ActionSource::program(), "end"));
            }
            let (kind, text) = if view.pb.playing { ("playback_wrap", "Playback wrapped") }
                else { ("playback_stop", "Playback reached the end") };
            self.action_log.emit(ActionSource::program(), kind, text, json!({
                "context": context(view, slot, self.layout_tabs.active_id()), "before":before, "after":after, "wraps":view.pb.wraps
            }));
        }
        if before != after {
            self.action_log.tick_frames[slot] = Some(after);
            if let Some(motion) = self.action_log.previous[slot].as_mut().filter(|m| m.id == view.file_id) {
                if motion.frame == before { motion.frame = after; }
            }
        }
    }

    pub(in crate::app) fn log_step_key(&mut self, slot: usize, key: Key, before: i64, source: ActionSource) {
        let view = &self.views[slot];
        let after = view.pb.frame;
        if !self.action_log.on() || before == after { return; }
        let tab = self.layout_tabs.active_id();
        self.action_log.mark_motion(slot, "frame", source);
        self.action_log.change(source, slot, view.file_id, MotionKind::Step(key), || context(view, slot, tab),
            Measure::Frame(before), Measure::Frame(after), Some(Release::Key(key)));
    }

    fn drain_actions(&mut self, ctx: &egui::Context) {
        let tab = self.layout_tabs.active_id();
        for action in drain_ui_queue(ctx) {
            match action {
                UiAction::Event(kind, text, details, source) => self.log_action_from(source, kind, text, || details),
                UiAction::ViewSource { slot, part, control, source } => {
                    self.action_log.mark_motion(slot, part, source);
                    if let Some(control) = control {
                        self.remember_frame_source(slot, control, source);
                    } else {
                        let target = if part == "working_range" { "playback_controls" } else { part };
                        self.remember_view_source(slot, target, source);
                    }
                }
                UiAction::Seek { slot, before, after, control, drag, source } => {
                    // Both branches below already write the seek, even during playback.
                    self.remember_logged_source(slot, "frame", source);
                    let view = &self.views[slot];
                    let site = || {
                        let mut site = context(view, slot, tab);
                        site["control"] = json!(control);
                        site
                    };
                    if drag {
                        self.action_log.change(source, slot, view.file_id, MotionKind::Scrub, site,
                            Measure::Frame(before), Measure::Frame(after), Some(Release::Pointer));
                    } else {
                        self.action_log.emit(source, "frame", format!("{control}: go to frame {after}"), json!({
                            "context": site(), "before": before, "after": after, "keys": self.action_log.keys_for(source),
                        }));
                        self.action_log.tracked.insert((slot, MotionKind::Scrub));
                    }
                }
            }
        }
    }

    pub(in crate::app) fn log_frame_end(&mut self, ctx: &egui::Context) {
        if !self.action_log.on() {
            return;
        }
        self.action_log.tab_wheel |= self.layout_strip.wheel.moved_by_wheel;
        self.drain_actions(ctx);
        self.record_separator(ctx);
        if let Some((_, _, source)) = self.action_log.separator {
            self.remember_app_source("layout", source);
        }
        if self.capture.is_none() && !self.history.quiet_all {
            self.log_playback_edges(ctx);
            self.log_motion(ctx);
        }
        self.log_playback_edges(ctx);
        self.log_window_geometry(ctx);
        self.log_visible_notices(ctx.input(|i| i.time));
        self.action_log.record_pointer(ctx);
        if !ctx.will_discard() { self.record_screen(ctx); }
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
                    self.log_action_from(unknown_source(),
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
        let (now, down, wheel) = ctx.input(|i| {
            (
                i.time,
                i.pointer.any_down(),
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
                let source = self.action_log.motion_sources.get(&key).copied()
                    .or_else(|| self.action_log.gestures.get(&key).map(|g| g.source));
                let Some(source) = source else { continue };
                if !source.pointer_motion() {
                    self.action_log.end(key);
                }
                if source.pointer_motion() && (release.is_some() || self.action_log.gestures.contains_key(&key)) {
                    self.action_log
                        .change(source, slot, view.file_id, kind, site, before, after, release);
                } else if matches!(kind, MotionKind::GraphTime | MotionKind::GraphValue)
                {
                    self.action_log.emit(source, kind.kinds().2, kind.name(), json!({
                        "context": site(), "before": before.json(), "after": after.json(), "keys": self.action_log.keys_for(source),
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
    fn ordered_paths_state_and_request_results() {
        let temp = tak_core::test_support::TempDir::new("action_format_two");
        let mut log = ActionLog::default();
        log.writer = Some(Writer::test_start(temp.join("record")));
        let ticket = log.request(ActionSource::shortcut("C"), "edit_request", "Fill",
            || json!({"request":{"method":"Cubic"}})).unwrap();
        let sample = |yaw| {
            log.path(|| {
                let mut values = [0.; 16];
                values[0] = yaw;
                (ActionSource::program(), PathSample { gesture: 3, view: 1, what: "camera", fields: &["yaw"], values, changed: 1 })
            });
        };
        for i in 0..17 { sample(i as f64); }
        log.state(ActionSource::program(), false, || || json!({"frame": 8}));
        log.result(&ticket, "edit_result", "Accepted", || json!({"accepted": true}));
        sample(18.);
        let path = log.finish().unwrap().unwrap();
        let rows: Vec<Value> = std::fs::read_to_string(path).unwrap().lines()
            .map(|s| serde_json::from_str(s).unwrap()).collect();
        assert_eq!(rows[0]["details"]["format"], 2);
        assert_eq!(rows[0]["seq"], 1);
        let mut seq = 1;
        for row in &rows {
            assert_eq!(row["seq"], seq);
            assert!(row["source"].is_object());
            if row["kind"] == "path" {
                let samples = row["details"]["samples"].as_array().unwrap();
                assert_eq!(row["details"]["fields"], json!(["seq","ms","yaw"]));
                assert_eq!(samples[0][1], row["elapsed_ms"]);
                for sample in samples {
                    assert_eq!(sample[0], seq);
                    seq += 1;
                }
            } else {
                seq += 1;
            }
        }
        assert_eq!(rows[2]["details"]["samples"].as_array().unwrap().len(), 15);
        assert_eq!(rows[3]["details"]["samples"][1][2], 16);
        assert_eq!(rows[4]["details"], json!({"full":false,"frame":8}));
        assert_eq!(rows[5]["source"]["cause"], rows[1]["seq"]);
        assert_eq!(rows[5]["source"]["shortcut"], "C");
        assert_eq!(rows[6]["details"]["samples"][0][2], 18);
        assert_eq!(rows[7]["kind"], "stop");
        assert_eq!(rows[7]["details"]["line_count"], rows.len());
        println!("{}", rows[5]);
        log.writer = Some(Writer::test_start(temp.join("next")));
        log.result(&ticket, "late", "Late", || json!({}));
        let lines = std::fs::read_to_string(log.finish().unwrap().unwrap()).unwrap();
        let late = serde_json::from_str::<Value>(lines.lines().nth(1).unwrap()).unwrap();
        assert_eq!(late["kind"], "late");
        assert_eq!(late["source"]["shortcut"], "C");
        assert!(late["source"]["cause"].is_null());
    }

    #[test]
    fn off_skips_capture_and_queue_work() {
        let mut log = ActionLog::default();
        assert!(!log.needs_full_state());
        log.path(|| panic!("sample built"));
        log.state::<fn() -> Value>(unknown_source(), true, || panic!("snapshot captured"));
        assert!(log.request(unknown_source(), "edit_request", "Edit", || panic!("request built")).is_some());
        log.change(unknown_source(), 0, 1, MotionKind::Scrub, || panic!("context built"),
            Measure::Frame(1), Measure::Frame(2), Some(Release::Pointer));
        assert_eq!(log.sequence, 0);
        assert!(log.gestures.is_empty());
        assert!(log.finish().unwrap().is_none());
    }

    #[test]
    fn gesture_frames_merge_and_stop_closes_open_gestures() {
        let temp = tak_core::test_support::TempDir::new("action_gesture");
        let mut log = ActionLog::default();
        log.writer = Some(Writer::test_start(temp.join("record")));
        for frame in 2..15 {
            log.change(
                if frame == 2 { ActionSource::shortcut("C") } else { unknown_source() },
                0,
                23,
                MotionKind::Scrub,
                || json!({"view": 1}),
                Measure::Frame(frame - 1),
                Measure::Frame(frame),
                Some(Release::Pointer),
            );
        }
        assert_eq!(log.gesture_source((0, MotionKind::Scrub)).unwrap().1, &ActionSource::shortcut("C"));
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
        assert_eq!(lines[1]["source"]["shortcut"], "C");
        assert_eq!(lines[1]["source"], lines[2]["source"]);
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
    fn agent_seek_before_draw_does_not_claim_the_next_playback_sample() {
        let temp = tak_core::test_support::TempDir::new("action_live_seek");
        let ctx = egui::Context::default();
        let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
        let (_tx, rx) = std::sync::mpsc::channel();
        app.views[0].show(views::sample_data("seek.tak", &["M"]), rx, 1, 1.0, 0.0);
        app.views[0].pb.playing = true;
        app.start_test_action_log(&ctx, temp.join("record"));
        let person = ActionSource::shortcut("Space");
        app.action_log.mark_motion(0, "playback", person);
        app.log_playback_edges(&ctx);
        app.action_log.keys.push("Space".into());
        let request = app.with_source(ActionSource::agent(), |a| a.action_request("agent", "Seek", || json!({})));
        let source = app.result_source(&request);
        app.views[0].pb.frame = 5;
        app.remember_logged_source(0, "frame", source);
        app.queue_agent_motion(source);
        app.log_frame_begin(&ctx);
        app.log_frame_end(&ctx);
        app.log_frame_begin(&ctx);
        app.views[0].pb.frame = 6;
        app.log_frame_end(&ctx);
        let rows: Vec<Value> = std::fs::read_to_string(app.finish_action_log().unwrap().unwrap()).unwrap()
            .lines().map(|s| serde_json::from_str(s).unwrap()).collect();
        let command = rows.iter().find(|r| r["kind"] == "agent").unwrap();
        assert_eq!(command["details"]["keys"], json!([]));
        let seek = rows.iter().find(|r| r["details"]["what"] == "scrub").unwrap();
        assert_eq!(seek["source"], json!(source));
        assert_eq!(seek["source"]["cause"], command["seq"]);
        let playing = rows.iter().find(|r| r["details"]["what"] == "playback").unwrap();
        assert_eq!(playing["source"], json!(person));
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
        assert_eq!(frames(app.action_log.finish().unwrap().unwrap()), [(2, 5), (5, 7)]);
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
