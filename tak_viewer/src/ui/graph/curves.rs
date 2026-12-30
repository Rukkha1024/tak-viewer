//! Curves of one graph on their way to the screen: samples thinned on a worker, lane pictures made on
//! workers, and the turn of each finished picture, one lane per application frame.
use super::{decorations::Decorations, Curve, Lane, ViewRange, HOVER_DOT_R, HOVER_W, LINE_W};
use eframe::egui::{self, pos2, vec2, Color32, Pos2, Rect, Shape, Stroke, Vec2};

/// One lane as it is drawn: min / max over the frames in view and its lines thinned out to
/// at most four points per pixel column, in (frame, value).
#[derive(Clone)]
pub(super) struct DrawnLane {
    pub(super) lo: f64,
    pub(super) hi: f64,
    pub(super) runs: std::sync::Arc<Vec<Vec<[f64; 2]>>>,
}

/// Frame range in view (bits of lo, hi) and the number of columns `thin` worked for.
type ThinKey = (u64, u64, usize);

/// One more marker's lanes as drawn (`thin`, v0.27.0). Empty until the worker has them.
#[derive(Default)]
pub(super) struct Thinned {
    pub(super) lanes: Vec<DrawnLane>,
}

/// One worker prepares every curve of a graph together: all markers, faint raw extrema, laid-over
/// files and processed curves.
pub(super) struct BackgroundPrepared {
    pub(super) lanes: Vec<DrawnLane>,
    pub(super) pair_lanes: Vec<DrawnLane>,
    pub(super) more_lanes: Vec<Thinned>,
    pub(super) more_pair_lanes: Vec<Thinned>,
    pub(super) third_lanes: Vec<Thinned>,
}

/// The curves of one graph as its worker gets them.
struct Sources {
    lanes: Vec<Lane>,
    pair: Option<Pair>,
    more: Vec<Vec<Lane>>,
    more_pairs: Vec<Vec<Lane>>,
    third: Vec<Vec<Lane>>,
}

impl Sources {
    /// The worker's whole job.
    fn thin(&self, vr: &ViewRange, cols: usize) -> BackgroundPrepared {
        let one = |lanes: &[Lane]| lanes.iter().map(|lane| thin(lane, vr, cols)).collect::<Vec<_>>();
        let all = |sources: &[Vec<Lane>]| sources.iter().map(|lanes| Thinned { lanes: one(lanes) }).collect();
        BackgroundPrepared {
            lanes: one(&self.lanes),
            pair_lanes: self.pair.as_ref().map_or_else(Vec::new, |pair| one(&pair.lanes)),
            more_lanes: all(&self.more),
            more_pair_lanes: all(&self.more_pairs),
            third_lanes: all(&self.third),
        }
    }
}

/// One lane's complete curves: compact solid points first, then a mesh for one marker when
/// its later-frame promotion is allowed; dots and dashed meshes retain painter order.
/// Shapes are rebuilt only when their inputs (`ShapesKey`) change.
pub(super) struct LaneShapes {
    pub(super) key: ShapesKey,
    /// Frames these curves cover: more than `key.x` in a GRAPH pane (`Flow`).
    pub(super) reach: Reach,
    pub(super) shapes: std::sync::Arc<Vec<Shape>>,
    /// Not all that was asked for fitted in the memory budget: enough while this many frames are
    /// left ahead. Else unlimited.
    pub(super) spare: f64,
    pub(super) held: Held,
    /// Left and right end of each shape, when some lie outside the view (`tile`). Else empty.
    pub(super) ends: std::sync::Arc<Vec<(f32, f32)>>,
    pub(super) stream: Option<ShapeStream>,
    /// A complete compact single-marker lane may become a mesh after this application frame.
    pub(super) promote_after: Option<u64>,
    #[cfg(test)]
    pub(super) drew: Drew,
}

impl LaneShapes {
    /// Promote only cached screen points; no trajectory samples or hover shapes are revisited.
    pub(super) fn promote(&mut self) {
        let _span=crate::platform::bench_timing::span("graph.mesh_promote");
        let options = egui::epaint::TessellationOptions { coarse_tessellation_culling: self.key.options.coarse_tessellation_culling && self.reach == self.key.x, ..self.key.options };
        let mut tess = egui::epaint::Tessellator::new(self.key.pixels_per_point, options, [1, 1], vec![]);
        tess.set_clip_rect(self.key.clip);
        let mut mesh = egui::Mesh::default();
        let mut promoted = Vec::with_capacity(self.shapes.len());
        let flush = |mesh: &mut egui::Mesh, shapes: &mut Vec<Shape>| {
            if !mesh.is_empty() { shapes.push(Shape::mesh(std::mem::take(mesh))); }
        };
        for shape in std::sync::Arc::unwrap_or_clone(std::mem::take(&mut self.shapes)) {
            match shape {
                Shape::Path(path) => tess.tessellate_shape(Shape::Path(path), &mut mesh),
                other => { flush(&mut mesh, &mut promoted); promoted.push(other); }
            }
        }
        flush(&mut mesh, &mut promoted);
        self.shapes = std::sync::Arc::new(promoted);
        self.promote_after = None;
    }
}

impl LaneShapes {
    /// Cut meshes that go far beyond the view into pieces, so a frame pays only for what it shows.
    /// The triangles stay the same: pieces share no triangle and leave no seam.
    /// `most`: about how many pieces.
    pub(super) fn tile(&mut self, most: f32) {
        let lane = self.key.lane;
        let ends = |shape: &Shape| { let r = shape.visual_bounding_rect(); (r.left(), r.right()) };
        let (left, right) = self.shapes.iter().map(&ends).fold((lane.left(), lane.right()), |(a, b), (l, r)| (a.min(l), b.max(r)));
        if right - left < lane.width() * 1.5 { return; }
        let width = lane.width().max((right - left) / most);
        let mut tiles = Vec::new();
        for shape in std::sync::Arc::unwrap_or_clone(std::mem::take(&mut self.shapes)) {
            let Shape::Mesh(mesh) = shape else { tiles.push(shape); continue };
            let mut pieces: std::collections::BTreeMap<i32, (egui::Mesh, std::collections::HashMap<u32, u32>)> = Default::default();
            for triangle in mesh.indices.chunks_exact(3) {
                let x = triangle.iter().map(|&i| mesh.vertices[i as usize].pos.x).fold(f32::INFINITY, f32::min);
                let (piece, known) = pieces.entry(((x - lane.left()) / width).floor() as i32).or_default();
                for &i in triangle {
                    let at = *known.entry(i).or_insert_with(|| {
                        piece.vertices.push(mesh.vertices[i as usize]);
                        piece.vertices.len() as u32 - 1
                    });
                    piece.indices.push(at);
                }
            }
            tiles.extend(pieces.into_values().map(|(piece, _)| Shape::mesh(piece)));
        }
        self.ends = std::sync::Arc::new(tiles.iter().map(ends).collect());
        self.shapes = std::sync::Arc::new(tiles);
    }
}

/// Memory for the prepared pictures of all lanes on screen, every view and laid-over file, bytes.
/// Past it less is made ahead of the view; the view itself is always whole.
pub(super) const PICTURE_MEMORY: usize = 256_000_000;
/// The shapes and the two frame copies of one picture (`stream`). A picture too large for that
/// inside its share has no copies ready: its pieces are one view wide and the one or two on screen
/// are copied when painted.
pub(super) const PICTURE_COPIES: usize = 3;
/// Bytes of a line's mesh per point: four vertices and six triangles.
const POINT_BYTES: f64 = 152.0;

static PICTURES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static PICTURES_PEAK: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Most bytes all prepared pictures had at one time, with their frame copies (benches).
pub(crate) fn picture_memory_peak() -> usize { PICTURES_PEAK.load(std::sync::atomic::Ordering::Relaxed) }

/// Bytes counted while a picture lives.
#[derive(Default)]
pub(super) struct Held(usize);
impl Held {
    pub(super) fn new(bytes: usize) -> Self {
        let all = PICTURES.fetch_add(bytes, std::sync::atomic::Ordering::Relaxed) + bytes;
        PICTURES_PEAK.fetch_max(all, std::sync::atomic::Ordering::Relaxed);
        Self(bytes)
    }
}
impl Drop for Held {
    fn drop(&mut self) { PICTURES.fetch_sub(self.0, std::sync::atomic::Ordering::Relaxed); }
}

pub(super) fn shape_bytes(shapes: &[Shape]) -> usize {
    shapes.iter().map(|shape| match shape {
        Shape::Mesh(mesh) => mesh.vertices.len() * std::mem::size_of::<egui::epaint::Vertex>() + mesh.indices.len() * 4,
        Shape::Path(path) => path.points.len() * 8,
        _ => 0,
    }).sum()
}

/// How much of `reach` fits in `bytes` for a picture of these curves (dashed or not):
/// the view `x` whole, then ahead of it, then behind. Paused (`speed` 0): both sides alike.
pub(super) fn affordable(curves: &[(&DrawnLane, bool)], map: &Map, x: Reach, reach: Reach, speed: f64, bytes: f64) -> Reach {
    const PARTS: usize = 128;
    let part = (reach.1 - reach.0) / PARTS as f64;
    if part <= 0.0 { return reach; }
    let at = |frame: f64| (((frame - reach.0) / part).max(0.0) as usize).min(PARTS - 1);
    let mut cost = [0.0; PARTS];
    for &(curve, dashed) in curves {
        for run in curve.runs.iter() {
            for (i, p) in run.iter().enumerate() {
                // A dash and its gap are 10 pt of the line, with two ends of its own.
                let dashes = if dashed && i > 0 {
                    let from = pos2(map.x(run[i - 1][0]), map.y(run[i - 1][1]));
                    f64::from(from.distance(pos2(map.x(p[0]), map.y(p[1]))) / (DASH + DASH_GAP)) * 2.0
                } else { 0.0 };
                cost[at(p[0])] += (1.0 + dashes) * POINT_BYTES;
            }
        }
    }
    if cost.iter().sum::<f64>() <= bytes { return reach; }
    let view = (at(x.0), at(x.1));
    let (mut first, mut last) = view;
    let mut left = bytes - cost[first..=last].iter().sum::<f64>();
    let (mut back, mut fore) = (true, true);
    while back || fore {
        let forward = fore && (!back || speed > 0.0 || speed == 0.0 && last - view.1 <= view.0 - first);
        let next = if forward { last + 1 } else { first.wrapping_sub(1) };
        let fits = next < PARTS && cost[next] <= left;
        if fits { left -= cost[next]; if forward { last = next } else { first = next } }
        else if forward { fore = false } else { back = false }
    }
    let edge = |i: usize| reach.0 + part * i as f64;
    (if first == 0 { reach.0 } else { edge(first).min(x.0) }, if last == PARTS - 1 { reach.1 } else { edge(last + 1).max(x.1) })
}

/// Epaint owns mesh buffers. Prepare two exact frame copies ahead, then move them
/// into the painter; cloning the cached mesh on the UI would copy megabytes per frame.
pub(super) struct ShapeStream {
    tx: std::sync::mpsc::SyncSender<Vec<Shape>>,
    rx: std::sync::mpsc::Receiver<Vec<Shape>>,
}
impl LaneShapes {
    pub(super) fn stream(&mut self) {
        let (tx, rx) = std::sync::mpsc::sync_channel(2);
        #[cfg(test)]
        samples_read::copies(2);
        for _ in 0..2 { let _ = tx.send(self.shapes.as_ref().clone()); }
        self.stream = Some(ShapeStream { tx, rx });
    }
    pub(super) fn paint(&mut self, painter: &egui::Painter, remap: Option<Remap>) {
        let transform = |mut shape| {
            if let Some(remap) = remap {
                match &mut shape {
                    Shape::Mesh(mesh) => mesh.vertices.iter_mut().for_each(|v| remap.apply(&mut v.pos)),
                    Shape::Path(path) => path.points.iter_mut().for_each(|p| remap.apply(p)),
                    Shape::Circle(dot) => remap.apply(&mut dot.center),
                    _ => {}
                }
            }
            shape
        };
        let lane = self.key.lane;
        let ends = self.ends.clone();
        let on_screen = |at: usize| ends.get(at).is_none_or(|&(left, right)| {
            let x = |x: f32| remap.map_or(x, |r| r.to.x + (x - r.origin.x) * r.scale.x);
            x(right) >= lane.left() - 2.0 && x(left) <= lane.right() + 2.0
        });
        if let Some(stream) = &self.stream {
            if let Ok(shapes) = stream.rx.try_recv() {
                let source = self.shapes.clone();
                let tx = stream.tx.clone();
                crate::platform::work_queue::geometry(move || {
                    #[cfg(test)]
                    samples_read::copies(1);
                    let _ = tx.send(source.as_ref().clone());
                });
                painter.extend(shapes.into_iter().enumerate().filter(|(at, _)| on_screen(*at)).map(|(_, shape)| transform(shape)));
                return;
            }
        }
        // Complete identical geometry remains visible if a background copy is late.
        #[cfg(test)]
        if !self.shapes.is_empty() && (0..self.shapes.len()).all(on_screen) {
            samples_read::copies(1);
        }
        let _timing = crate::platform::bench_timing::enabled().then(|| crate::platform::bench_timing::span("graph.stream_fallback_copy"));
        painter.extend(self.shapes.iter().enumerate().filter(|(at, _)| on_screen(*at)).map(|(_, shape)| transform(shape.clone())));
    }
}

/// Moves a prepared picture to the axes shown now: `origin` goes to `to`, then scaled around it.
#[derive(Clone, Copy)]
pub(super) struct Remap {
    origin: Pos2,
    to: Pos2,
    scale: Vec2,
}

impl Remap {
    fn apply(&self, p: &mut Pos2) {
        *p = self.to + (*p - self.origin) * self.scale;
    }
}

/// What a lane's painted curves depend on (`LaneShapes`).
#[derive(Clone, PartialEq)]
pub(super) struct ShapesKey {
    /// `Drawn::background_generation`: the curves themselves. A picture of other ones is never shown.
    pub(super) data: u64,
    /// `Drawn::version`: the thinned points.
    pub(super) version: u64,
    pub(super) lane: Rect,
    /// Frames in view and the lane's value range (with its padding and the legend strip).
    pub(super) x: (f64, f64),
    pub(super) y: (f64, f64, f32),
    pub(super) shown: [bool; 3],
    /// What the cached/promoted triangles depend on too (`curve_shapes`).
    pub(super) clip: Rect,
    pub(super) pixels_per_point: f32,
    pub(super) options: egui::epaint::TessellationOptions,
    /// Multiple tinted curves retain paths so egui applies tint before AA tessellation.
    pub(super) untinted: bool,
}

impl ShapesKey {
    pub(super) fn same_except_value(&self, other: &Self) -> bool {
        Self { y: other.y, ..self.clone() } == *other && self.y.2 == other.y.2
    }

    /// Same curves and painter; only the axes or the thinned points differ. Such a picture can
    /// stand in, moved by `remap`, until the exact one is ready.
    pub(super) fn same_except_axes(&self, other: &Self) -> bool {
        Self { version: other.version, x: other.x, y: other.y, ..self.clone() } == *other
    }

    /// Same picture, slid along the time axis.
    pub(super) fn same_scale(&self, other: &Self) -> bool {
        let (a, b) = (self.x.1 - self.x.0, other.x.1 - other.x.0);
        (a - b).abs() <= a.abs() * 1e-9 && self.y == other.y && self.same_except_axes(other)
    }

    /// Put this picture under `target`'s frames and values, so a curve is never at a wrong time.
    /// Stroke widths, joins and dash lengths are approximate until the exact mesh is installed.
    pub(super) fn remap(&self, target: &Self) -> Option<Remap> {
        if (self.lane, self.x, self.y) == (target.lane, target.x, target.y) { return None; }
        let map = |key: &Self| {
            let (ylo, yhi, keep) = key.y;
            Map { left: key.lane.left(), width: key.lane.width(), lo: key.x.0, hi: key.x.1,
                bottom: key.lane.bottom(), span: key.lane.height() - 6.0 - keep, ylo, yhi }
        };
        let (from, to) = (map(self), map(target));
        let scale = vec2(
            ((from.hi - from.lo) / (to.hi - to.lo)) as f32 * (to.width / from.width),
            ((from.yhi - from.ylo) / (to.yhi - to.ylo)) as f32 * (to.span / from.span),
        );
        Some(Remap {
            origin: pos2(from.left, from.bottom - 3.0),
            to: pos2(to.x(from.lo), to.y(from.ylo)),
            scale,
        }).filter(|r| r.scale.is_finite() && r.to.is_finite())
    }
}

/// The hovered marker's curve in one lane, thick and lighter (v0.29.0), painted over the lane's
/// own shapes (which stay as they are: hovering never makes them again). Kept while the same
/// curve is hovered over the same lane, and after the mouse leaves, so hovering in and out
/// again costs nothing; another curve makes only this one lane's one curve again.
pub(super) struct HoverShapes {
    pub(super) curve: Curve,
    pub(super) lane: LaneShapes,
}

pub(super) struct HoverJob {
    pub(super) key: ShapesKey,
    pub(super) curve: Curve,
    pub(super) result: std::sync::mpsc::Receiver<HoverShapes>,
}

pub(super) fn build_hover(key: ShapesKey, curve: Curve, data: &DrawnLane, color: Color32, map: Map) -> HoverShapes {
    let mut tess = egui::epaint::Tessellator::new(key.pixels_per_point, key.options, [1, 1], vec![]);
    tess.set_clip_rect(key.clip);
    let one = std::iter::once((data, color));
    let none = std::iter::empty();
    let (shapes, _drew) = if curve.file_slot > 0 {
        curve_shapes(&mut tess, one, none, |f| map.x(f), |v| map.y(v), HOVER_W, HOVER_DOT_R, false)
    } else {
        curve_shapes(&mut tess, none, one, |f| map.x(f), |v| map.y(v), HOVER_W, HOVER_DOT_R, false)
    };
    HoverShapes { curve, lane: LaneShapes {
        reach: key.x, spare: f64::INFINITY, held: Default::default(), ends: Default::default(), key, shapes: std::sync::Arc::new(shapes), stream: None, promote_after: None,
        #[cfg(test)] drew: _drew,
    } }
}

/// Where a lane's frames and values are on screen (as `show` draws them), for the hover hit
/// test (`hit`) and the hovered curve.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Map {
    pub(super) left: f32,
    pub(super) width: f32,
    pub(super) lo: f64,
    pub(super) hi: f64,
    pub(super) bottom: f32,
    /// Height the values use (the lane less its padding and the legend strip).
    pub(super) span: f32,
    pub(super) ylo: f64,
    pub(super) yhi: f64,
}

impl Map {
    pub(super) fn x(&self, f: f64) -> f32 {
        self.left + ((f - self.lo) / (self.hi - self.lo)) as f32 * self.width
    }

    pub(super) fn frame(&self, x: f32) -> f64 {
        self.lo + ((x - self.left) / self.width) as f64 * (self.hi - self.lo)
    }

    pub(super) fn y(&self, v: f64) -> f32 {
        self.bottom - 3.0 - ((v - self.ylo) / (self.yhi - self.ylo)) as f32 * self.span
    }
}

/// What the graphs did in the current frame (`WORK`). Samples are gone through on workers only: a
/// frame puts finished pictures on screen, one lane at most (`claim_geometry_publication`).
#[derive(Clone, Copy)]
pub(super) struct Work {
    /// The frame (`start_frame`): egui may run the app twice for one frame (a pass whose picture
    /// is thrown away, `Context::request_discard`); both passes share the frame's one lane.
    pub(super) frame: u64,
    /// Work was put off in this frame, and in the frame before.
    put_off: bool,
    put_off_before: bool,
    mesh_promoted: bool,
    active: bool,
    pub(super) started: Option<std::time::Instant>,
    /// The lane whose finished mesh goes on screen in this frame, and the one that waits longest
    /// for the next (`claim_geometry_publication`).
    turn: Option<LaneId>,
    next: Option<(f64, LaneId)>,
    /// Lanes drawn in this pass, and in the last pass of the frame before.
    pub(super) lanes: usize,
    lanes_before: usize,
}

/// One lane of one `Drawn`.
type LaneId = (u64, usize);

/// Tells the graphs on screen apart.
pub(super) struct DrawnId(pub(super) u64);
impl Default for DrawnId {
    fn default() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        Self(NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
    }
}

thread_local! {
    pub(super) static WORK: std::cell::Cell<Work> =
        const { std::cell::Cell::new(Work { frame: u64::MAX, put_off: false, put_off_before: false, mesh_promoted: false, active: false, started: None, turn: None, next: None, lanes: 0, lanes_before: 0 }) };
}

/// Tests: samples of the file gone through on this thread (`thin`, `lanes::marker_lanes`), so one
/// can tell that the window's thread went through none.
#[cfg(test)]
pub(crate) mod samples_read {
    thread_local! {
        static READ: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        static COPIES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    pub(super) fn copies(n: usize) { COPIES.with(|count| count.set(count.get() + n)); }
    pub(crate) fn take_copies() -> usize { COPIES.with(|count| count.replace(0)) }

    pub(crate) fn add(samples: usize) {
        READ.with(|read| read.set(read.get() + samples));
    }

    /// Since the last call.
    pub(crate) fn take() -> usize {
        READ.with(|read| read.replace(0))
    }
}

/// Start of a pass of the app's frame `frame` (the input time's bits: the same for the passes of
/// one frame). Returns whether work was put off in the frame before, i.e. a graph drawn then was
/// not complete yet (`--screenshot` waits for that).
pub fn start_frame(frame: u64) -> bool {
    WORK.with(|w| {
        let mut work = w.get();
        if work.frame == frame {
            work.lanes = 0;
        } else {
            work = Work { frame, put_off: false, put_off_before: work.put_off, mesh_promoted: false, active: true, started: Some(std::time::Instant::now()), turn: work.next.map(|(_, lane)| lane), next: None, lanes: 0, lanes_before: work.lanes };
        }
        work.active = true;
        w.set(work);
        work.put_off_before
    })
}

/// End of a pass of the app's frame: outside it lanes do not take turns.
pub fn end_frame() {
    WORK.with(|w| w.set(Work { active: false, ..w.get() }));
}

/// A lane without a curve goes before one that waited this much longer, seconds.
const BLANK_FIRST: f64 = 1.0;

/// May `lane` put its finished mesh on screen in this frame? One lane per application frame, over
/// all views and passes. The turn goes to the lane that waited longest `since` (seconds), one that
/// shows no curve (`blank`) first: in drawing order the last cells would never get one while
/// playback turns pages. The lane was chosen in the frame before, from those refused then; with
/// none waiting the first to ask gets it, within the first 4 ms of the frame. Putting a mesh on
/// screen only swaps pointers, all work is on workers.
pub(super) fn claim_geometry_publication(lane: LaneId, since: f64, blank: bool) -> bool {
    WORK.with(|cell| {
        let mut work = cell.get();
        if !work.active { return true; }
        let free = match work.turn {
            Some(turn) => turn == lane,
            None => work.started.is_none_or(|start| start.elapsed().as_secs_f64() < 0.004),
        };
        if !work.mesh_promoted && free { return true; }
        let score = if blank { since - BLANK_FIRST } else { since };
        if work.next.is_none_or(|(best, _)| score < best) { work.next = Some((score, lane)); }
        cell.set(work);
        false
    })
}

/// Bytes one picture of one lane may have (`PICTURE_MEMORY`).
pub(super) fn picture_share() -> f64 {
    let lanes = WORK.with(|cell| { let work = cell.get(); work.lanes.max(work.lanes_before) }).max(1);
    // Two pictures of a lane at most: the one on screen and the next, waiting for its turn.
    (PICTURE_MEMORY / 2 / lanes) as f64
}

/// Time of this application frame, seconds.
pub(super) fn frame_time() -> f64 {
    WORK.with(|cell| f64::from_bits(cell.get().frame)).max(0.0)
}

pub(super) fn mark_geometry_published() {
    WORK.with(|cell| {
        let mut work = cell.get();
        if work.active { work.mesh_promoted = true; cell.set(work); }
    });
}

pub(super) fn mark_geometry_pending() {
    WORK.with(|cell| {
        let mut work = cell.get();
        if work.active { work.put_off = true; cell.set(work); }
    });
}

pub(super) fn claim_mesh_promotion(created: u64) -> bool {
    WORK.with(|cell| {
        let mut work = cell.get();
        if work.frame == created || work.mesh_promoted { return false; }
        work.mesh_promoted = true;
        cell.set(work);
        true
    })
}

/// What `show` worked out for the same lanes, frame range and width, kept by the caller
/// between frames: going through every sample happens once, not every frame, so the work of
/// one frame does not grow with the file length (several graphs can be on screen, one per
/// 3D view). Use a new `Drawn` when the lanes change.
#[derive(Default)]
pub struct Drawn {
    pub(super) id: DrawnId,
    /// Frames the lanes below cover, and what the running job will.
    pub(super) reach: Reach,
    pub(super) pending_reach: Reach,
    /// Per lane, smallest and largest value in view, for this view and `version`.
    pub(super) bounds: Option<((u64, u64), u64, Vec<(f64, f64)>)>,
    /// Per lane, since when its picture is not the one to show.
    pub(super) waiting: Vec<Option<f64>>,
    /// Per lane, how often it was painted and what it showed (`Presence`).
    pub(crate) presence: Vec<Presence>,
    /// The worker's running job: every curve of the graph is thinned there, also for zoom / resize.
    pub(super) background_rx: Option<(ThinKey, u64, std::sync::mpsc::Receiver<BackgroundPrepared>)>,
    pub(super) background_generation: u64,
    /// Frame range in view and the number of columns of the lanes below.
    pub(super) key: Option<ThinKey>,
    pub(super) lanes: Vec<DrawnLane>,
    /// A second file laid over the view, set by the caller (`set_pair`): its
    /// curves are drawn dashed in the same lanes.
    pub(super) pair: Option<Pair>,
    /// Its lanes as drawn (`thin`), worked out with `lanes`; empty when it has none.
    pub(super) pair_lanes: Vec<DrawnLane>,
    /// Tests: what the last `show` painted.
    #[cfg(test)]
    pub drew: Drew,
    #[cfg(test)]
    pub(crate) complete_pass: Option<u64>,
    /// v0.27.0: the other markers of a graph of several (after the one whose lanes are passed to
    /// `show`), each its lanes (X, Y, Z; in the lanes' colours since v0.29.0) (`set_more`).
    /// Empty = one marker.
    pub(super) more: Vec<Vec<Lane>>,
    /// Their laid-over file's marker of the same name, dashed, in the same order (`set_more_pairs`;
    /// an empty list = that marker has none).
    pub(super) more_pairs: Vec<Vec<Lane>>,
    pub(super) third: Vec<Vec<Lane>>,
    /// Both as drawn (`Thinned`).
    pub(super) more_lanes: Vec<Thinned>,
    pub(super) more_pair_lanes: Vec<Thinned>,
    pub(super) third_lanes: Vec<Thinned>,
    pub(super) marker_slots: Option<[bool; 3]>,
    /// Counts every change of the thinned points (`ShapesKey::version`).
    pub(super) version: u64,
    /// Per lane, its curves as painted (`LaneShapes`).
    pub(super) shapes: Vec<Option<LaneShapes>>,
    pub(super) mesh_rx: Vec<Option<(ShapesKey, std::sync::mpsc::Receiver<LaneShapes>)>>,
    /// Finished, waiting for its turn on screen.
    pub(super) mesh_ready: Vec<Option<LaneShapes>>,
    pub(super) decorations: Decorations,
    #[cfg(test)]
    pub(super) force_immediate_mesh: bool,
    #[cfg(test)]
    pub(super) force_worker_mesh: bool,
    #[cfg(test)]
    pub(super) inline: bool,
    /// v0.29.0 hover: the graphed markers' names in graph order (`set_names`; a marker graph).
    /// Empty = no hover (force plate and device graphs).
    pub(super) names: Vec<String>,
    /// `--hover` / `--bench-hover` (agent only): as if the pointer were on this marker's own
    /// curve in the Y lane, `FORCED_HOVER_DX` right of the current-frame line.
    pub(super) hover_force: Option<usize>,
    /// The curve hovered in the last `show` (a repaint is asked for only when it changes).
    pub(super) hovered: Option<Curve>,
    /// Place of the marker whose value a pane writes at the current frame (`names` order), and
    /// whether its three axes are three curves of the one lane.
    pub(super) value_marker: usize,
    pub(super) axes_in_one_lane: bool,
    /// A device cell: which curve set (0 = the lanes given to `paint`, k = `more[k - 1]`) is the
    /// signal itself. The others are its raw curve and envelopes: no hover, no value.
    pub(super) signal: Option<usize>,
    /// Color of each lane's letter when it is not the curve's. Else empty.
    pub(super) letter_colors: Vec<Color32>,
    /// Per lane, the hovered curve drawn thick (`HoverShapes`).
    pub(super) hover_shapes: Vec<Option<HoverShapes>>,
    pub(super) hover_jobs: Vec<Option<HoverJob>>,
}

/// The second file laid over a view, for the graph of the selected marker
/// ("겹쳐 보기"): its marker of the same name is drawn as a dashed line of the lane's color under
/// the first file's solid line. Each lane's vertical range covers both curves whether they are
/// shown or hidden, so hiding one (name tag 1 / 2, key 1 / 2) does not move the other.
#[derive(Clone, Default)]
pub struct Pair {
    /// The second file's lanes, in the order of the first file's (X, Y, Z), frames counted as
    /// the first file's; empty when it has no marker of that name (nothing extra is drawn).
    pub lanes: Vec<Lane>,
    /// Shown: [first file (solid), second file (dashed)].
    pub shown: [bool; 2],
}

/// Tests: what one `show` painted.
#[derive(Default, Debug, Clone, PartialEq)]
#[cfg_attr(not(test), allow(dead_code))]
pub struct Drew {
    /// Runs drawn solid (first file) and dashed (second file), over all lanes.
    pub solid: usize,
    pub dashed: usize,
    /// Dash pieces drawn.
    pub dashes: usize,
    pub legend: bool,
    /// Per lane: the value range the lane is scaled to (before its padding).
    pub ranges: Vec<(f64, f64)>,
    /// v0.27.0, per lane: the color of each marker's solid curve and of each dashed one drawn.
    pub colors: Vec<Vec<Color32>>,
    pub dash_colors: Vec<Vec<Color32>>,
    /// Comment bands given to `show`.
    pub bands: usize,
    /// Lanes whose curves were made again in this `show` (`LaneShapes`).
    pub remade: usize,
    /// v0.29.0 hover: the curve under the pointer, the lanes it is drawn thick in, the lanes whose
    /// thick curve was made again in this `show` (`HoverShapes`), and the name painted (its text
    /// and rectangle).
    pub hovered: Option<Curve>,
    pub hover_lanes: usize,
    pub hover_made: usize,
    /// Its name, and the rectangle of the whole text; `hover_value` = the rest of it.
    pub hover_text: Option<(String, Rect)>,
    pub hover_value: String,
    /// Per lane, where its frames and values are on screen (tests put the pointer on a curve).
    pub(super) maps: Vec<Option<Map>>,
    /// Pane: per lane, the texts at its top right.
    pub values: Vec<Vec<String>>,
}

#[cfg(test)]
impl Drew {
    /// Tests: where value `v` at frame `f` is on screen in lane `li`, as drawn (to put the
    /// pointer on a curve).
    pub fn point(&self, li: usize, f: f64, v: f64) -> Option<Pos2> {
        let m = self.maps.get(li).copied().flatten()?;
        Some(pos2(m.x(f), m.y(v)))
    }

    /// Add one lane's counts (`LaneShapes::drew`) to the graph's.
    pub(super) fn add(&mut self, lane: &Drew) {
        self.solid += lane.solid;
        self.dashed += lane.dashed;
        self.dashes += lane.dashes;
        self.colors.push(lane.colors.first().cloned().unwrap_or_default());
        self.dash_colors.push(lane.dash_colors.first().cloned().unwrap_or_default());
    }
}

impl Drawn {
    /// Not on screen in this frame. Its pictures count in the memory budget; the ones larger than a
    /// lane's share go, and so does what is on its way.
    pub fn rest(&mut self) {
        let kept = self.shapes.iter().flatten().count();
        if kept == 0 && self.mesh_rx.is_empty() && self.mesh_ready.is_empty() { return; }
        WORK.with(|cell| { let mut work = cell.get(); work.lanes += kept; cell.set(work); });
        let share = picture_share();
        for picture in &mut self.shapes {
            if picture.as_ref().is_some_and(|p| p.held.0 as f64 > share) { crate::platform::work_queue::drop_later(picture.take()); }
        }
        if self.mesh_ready.iter().any(Option::is_some) { crate::platform::work_queue::drop_later(Some(std::mem::take(&mut self.mesh_ready))); }
        if self.mesh_rx.iter().any(Option::is_some) { crate::platform::work_queue::drop_later(Some(std::mem::take(&mut self.mesh_rx))); }
        self.waiting.clear();
    }

    /// Tests: bytes of its pictures.
    #[cfg(test)]
    pub(crate) fn held(&self) -> usize { self.shapes.iter().chain(&self.mesh_ready).flatten().map(|p| p.held.0).sum() }

    /// Tests: curves thinned on the spot by the worker's own code, so one frame draws the graph.
    #[cfg(test)]
    pub(crate) fn inline() -> Self { Self { inline: true, ..Self::default() } }

    #[cfg(test)]
    pub(crate) fn probe_pictures(&self) -> usize { self.shapes.iter().flatten().count() }
    /// Probe: finished pictures come from the worker, as in the app.
    #[cfg(test)]
    pub(crate) fn probe_worker(&mut self) { self.force_worker_mesh = true; }

    /// Other curves in the same place: a new filter result, another line. Nothing made from the old
    /// ones stays on screen, so a curve never stands under the name of another filter. Fixed parts
    /// (grid, letters) are the same as before.
    pub fn retarget_background(&mut self, mut new: Drawn) {
        new.decorations = std::mem::take(&mut self.decorations);
        new.presence = std::mem::take(&mut self.presence);
        #[cfg(test)] { new.force_worker_mesh = self.force_worker_mesh; }
        crate::platform::work_queue::drop_later(Some(std::mem::replace(self, new)));
    }

    /// Curves for this view, from a worker. Without lanes (the marker worker is still busy) there is
    /// nothing to prepare: no worker, nothing waited for.
    pub(super) fn prepare_background(&mut self, lanes: &[Lane], key: ThinKey, wide: Wide, ctx: &egui::Context) {
        self.install_background();
        if lanes.is_empty() {
            self.key = Some(key);
            return;
        }
        // While playing, curves for the same scale serve until less than a page of them is left.
        let serves = wide.playing && self.key.is_some_and(|had| same_columns(had, key)) && wide.enough(self.reach, f64::INFINITY);
        if self.key != Some(key) && !serves && self.background_rx.is_none() {
            let (vr, cols) = (wide.range, wide.cols);
            self.pending_reach = (vr.lo, vr.hi);
            // Lane copies share Arc-backed samples. The UI visits curve descriptors only;
            // all sample scanning, including extrema and overlays, happens on this worker.
            let sources = Sources { lanes: lanes.to_vec(), pair: self.pair.clone(), more: self.more.clone(), more_pairs: self.more_pairs.clone(), third: self.third.clone() };
            let (tx, rx) = std::sync::mpsc::channel();
            self.background_rx = Some((key, self.background_generation, rx));
            #[cfg(test)]
            if self.inline {
                let _ = tx.send(sources.thin(&vr, cols));
                return self.install_background();
            }
            let wake = ctx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(sources.thin(&vr, cols));
                wake.request_repaint();
            });
        }
    }

    /// The worker's finished curves, if they are here.
    fn install_background(&mut self) {
        let Some((pending_key, pending_generation, rx)) = &self.background_rx else { return };
        match rx.try_recv() {
            Ok(prepared) => {
                let (prepared_key, prepared_generation) = (*pending_key, *pending_generation);
                self.background_rx = None;
                // A result for an extent that moved on is still these curves, and newer than what
                // is on screen: a long pan fills in as it goes. The next job follows.
                if prepared_generation == self.background_generation {
                    let retired = (
                        std::mem::replace(&mut self.lanes, prepared.lanes),
                        std::mem::replace(&mut self.pair_lanes, prepared.pair_lanes),
                        std::mem::replace(&mut self.more_lanes, prepared.more_lanes),
                        std::mem::replace(&mut self.more_pair_lanes, prepared.more_pair_lanes),
                        std::mem::replace(&mut self.third_lanes, prepared.third_lanes),
                    );
                    crate::platform::work_queue::drop_later(Some(retired));
                    self.key = Some(prepared_key);
                    self.reach = self.pending_reach;
                    self.version += 1;
                } else { crate::platform::work_queue::drop_later(Some(prepared)); }
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => self.background_rx = None,
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
        }
    }

    /// The curves given to this graph changed: whatever was made from the ones before goes, also
    /// what a worker still makes.
    fn invalidate_background_source(&mut self) {
        self.background_generation = self.background_generation.wrapping_add(1);
        self.hovered = None;
        self.bounds = None;
        for list in [&mut self.shapes, &mut self.mesh_ready] {
            if !list.is_empty() { crate::platform::work_queue::drop_later(Some(std::mem::take(list))); }
        }
        if !self.mesh_rx.is_empty() { crate::platform::work_queue::drop_later(Some(std::mem::take(&mut self.mesh_rx))); }
        if !self.hover_shapes.is_empty() { crate::platform::work_queue::drop_later(Some((std::mem::take(&mut self.hover_shapes), std::mem::take(&mut self.hover_jobs)))); }
        self.waiting.clear();
        self.key = None;
        self.lanes.clear();
        self.pair_lanes.clear();
    }

    pub fn background_pending(&self) -> bool {
        self.background_rx.is_some() || self.key.is_none() || self.mesh_rx.iter().any(Option::is_some) || self.mesh_ready.iter().any(Option::is_some)
    }

    /// The second file laid over the view (None = none); what was worked out is done again.
    pub fn set_pair(&mut self, pair: Option<Pair>) {
        self.invalidate_background_source();
        self.pair = pair;
    }

    pub fn set_marker_overlays(&mut self, third: Vec<Vec<Lane>>) {
        self.third = third;
        self.invalidate_background_source();
    }

    pub fn set_file_slots(&mut self, shown: [bool; 3]) {
        self.marker_slots = Some(shown);
        self.set_shown([shown[0], shown[1]]);
    }

    /// Which of the two files are shown now (cheap, every frame).
    pub fn set_shown(&mut self, shown: [bool; 2]) {
        if let Some(p) = &mut self.pair {
            p.shown = shown;
        }
    }

    /// Tests: the second file's lanes and shown state.
    #[cfg(test)]
    pub fn pair(&self) -> Option<&Pair> {
        self.pair.as_ref()
    }

    /// v0.27.0: the other markers' lanes of a graph of several (`Drawn::more`).
    #[cfg(test)]
    pub fn set_more(&mut self, more: Vec<Vec<Lane>>) {
        self.invalidate_background_source();
        self.more_lanes = more.iter().map(|_| Thinned::default()).collect();
        self.more = more;
        self.version += 1;
    }

    /// One more marker's lanes, after those given; drawn once the worker has thinned them.
    pub fn push_more(&mut self, lanes: Vec<Lane>) {
        self.invalidate_background_source();
        self.more.push(lanes);
        self.more_lanes.push(Thinned::default());
    }

    /// v0.27.0: their laid-over file's lanes (`Drawn::more_pairs`).
    #[cfg(test)]
    pub fn set_more_pairs(&mut self, pairs: Vec<Vec<Lane>>) {
        self.invalidate_background_source();
        self.more_pair_lanes = pairs.iter().map(|_| Thinned::default()).collect();
        self.more_pairs = pairs;
        self.version += 1;
    }

    /// The laid-over file's lanes of the next marker (`push_more`).
    pub fn push_more_pair(&mut self, lanes: Vec<Lane>) {
        self.invalidate_background_source();
        self.more_pairs.push(lanes);
        self.more_pair_lanes.push(Thinned::default());
    }

    /// v0.29.0: the graphed markers' names, in graph order (the name painted next to the pointer
    /// over a curve). Set by the marker graph's cache (`lanes::LaneCache`) only: a graph without
    /// names has no hover.
    pub fn set_names(&mut self, names: Vec<String>) {
        self.names = names;
    }

    /// Name of a device cell's one signal.
    pub fn set_signal_name(&mut self, name: &str) {
        if self.names.len() != 1 || self.names[0] != name { self.names = vec![name.to_owned()]; }
    }

    /// Which curve set is that signal (`Drawn::signal`).
    pub fn set_signal(&mut self, curve: usize) {
        self.signal = Some(curve);
    }

    /// Lane letters in other colors than their curves.
    pub fn set_letter_colors(&mut self, colors: Vec<Color32>) {
        self.letter_colors = colors;
    }

    /// The marker (its place in `names`' markers) whose value a pane shows at the current frame.
    pub fn set_value_marker(&mut self, marker: usize, axes_in_one_lane: bool) {
        self.value_marker = marker;
        self.axes_in_one_lane = axes_in_one_lane;
    }

    /// `--hover` / `--bench-hover` (agent only): draw the graph as if the pointer were on marker
    /// `k`'s own curve (graph order) in the Y lane, a little right of the current-frame line.
    pub fn set_hover_force(&mut self, k: Option<usize>) {
        self.hover_force = k;
    }

    /// How many more markers' lanes (`set_more` / `push_more`) are here (tests).
    #[cfg(test)]
    pub fn more_len(&self) -> usize {
        self.more.len()
    }

    #[cfg(test)]
    pub(crate) fn background_state(&self) -> String {
        let job = self.background_rx.as_ref().map(|(key, generation, _)| (key, generation));
        format!("thinning generation={}, job={job:?}, installed={:?}, mesh jobs={}, painted pass={:?}",
            self.background_generation, self.key,
            self.mesh_rx.iter().filter(|job| job.is_some()).count(), self.complete_pass)
    }
}

/// Dashed line of the second file: dash and gap along the line, in points.
const DASH: f32 = 6.0;
const DASH_GAP: f32 = 4.0;

/// The dashes of the line through `pts`: pieces `dash` long with `gap` between them, measured
/// along the line (a dash goes on around a corner), each piece a polyline.
pub(super) fn dashes(pts: &[Pos2], dash: f32, gap: f32) -> Vec<Vec<Pos2>> {
    let mut out = Vec::new();
    let Some(&first) = pts.first() else { return out };
    let mut piece = vec![first];
    // On a dash, and how far the current dash or gap still goes.
    let (mut on, mut left) = (true, dash);
    for w in pts.windows(2) {
        let (mut a, b) = (w[0], w[1]);
        let mut len = a.distance(b);
        while len > left {
            let p = a + (b - a) * (left / len);
            if on {
                piece.push(p);
                out.push(std::mem::take(&mut piece));
            } else {
                piece.push(p);
            }
            len -= left;
            a = p;
            on = !on;
            left = if on { dash } else { gap };
        }
        left -= len;
        if on {
            piece.push(b);
        } else {
            piece.clear();
        }
    }
    if on && piece.len() > 1 {
        out.push(piece);
    }
    out
}

/// Width of one column of `thin`, in points: the lines are drawn 1.4 wide, so two samples
/// closer than this cannot be told apart, and making the triangles of a line is the
/// expensive part of a frame with four graphs on screen.
pub(super) const COLUMN_W: f32 = 2.0;

/// Thin a lane out for a plot `cols` columns wide: of the samples that fall into one column
/// only the first, the lowest, the highest and the last are kept (in time order), so a spike
/// is never dropped. Share columns across runs to bound the number of points even for dense
/// gaps. Keep each point's original run to avoid joining across gaps.
pub(super) fn thin(lane: &Lane, vr: &ViewRange, cols: usize) -> DrawnLane {
    let mut span=crate::platform::bench_timing::span("graph.decimate");span.counts(||(lane.runs.iter().map(Vec::len).sum(),0));
    // (column, first, lowest, highest, last)
    type Sample = (usize, [f64; 2]);
    type Column = (i64, Sample, Sample, Sample, Sample);
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    let per_frame = cols.max(1) as f64 / (vr.hi - vr.lo);
    let mut runs: Vec<Vec<[f64; 2]>> = Vec::new();
    let mut last_run = None;
    let mut flush = |(_, first, min, max, last): Column| {
        let (a, b) = if min.1[0] <= max.1[0] { (min, max) } else { (max, min) };
        for (run, point) in [first, a, b, last] {
            if last_run != Some(run) {
                runs.push(Vec::new());
                last_run = Some(run);
            }
            let out = runs.last_mut().expect("sample has a run");
            if out.last().is_none_or(|p| p[0] < point[0]) { out.push(point); }
        }
    };
    let mut cur: Option<Column> = None;
    for (run_id, run) in lane.runs.iter().enumerate() {
        let seen = in_view(run, vr);
        #[cfg(test)]
        samples_read::add(seen.len());
        for p in seen {
            if p[0] < vr.lo - 1.0 || p[0] > vr.hi + 1.0 || !p[1].is_finite() {
                continue;
            }
            if p[0] >= vr.lo && p[0] <= vr.hi {
                lo = lo.min(p[1]);
                hi = hi.max(p[1]);
            }
            let col = (((p[0] - vr.lo) * per_frame).floor() as i64).clamp(-1, cols as i64);
            let sample = (run_id, *p);
            match &mut cur {
                Some((c, _, min, max, last)) if *c == col => {
                    if p[1] < min.1[1] {
                        *min = sample;
                    }
                    if p[1] > max.1[1] {
                        *max = sample;
                    }
                    *last = sample;
                }
                _ => {
                    if let Some(done) = cur.take() { flush(done); }
                    cur = Some((col, sample, sample, sample, sample));
                }
            }
        }
    }
    if let Some(done) = cur { flush(done); }
    DrawnLane { lo, hi, runs: runs.into() }
}

/// The points of a run (frames in increasing order) that `thin` looks at: frames in view and one
/// frame on each side. Found by halving, so a zoomed-in graph does not go through the whole file.
impl DrawnLane {
    /// Its points in `reach`, and the next one on both sides so the line goes on to the edge.
    pub(super) fn between(&self, reach: Reach) -> DrawnLane {
        let runs: Vec<Vec<[f64; 2]>> = self.runs.iter().filter_map(|run| {
            let (a, b) = (run.partition_point(|p| p[0] < reach.0), run.partition_point(|p| p[0] <= reach.1));
            let (a, b) = if a == b { (a, b) } else { (a.saturating_sub(1), (b + 1).min(run.len())) };
            (a < b).then(|| run[a..b].to_vec())
        }).collect();
        DrawnLane { lo: self.lo, hi: self.hi, runs: runs.into() }
    }

    /// Smallest and largest value between the ends of `vr`: every column kept both of its own.
    fn bounds_in(&self, vr: &ViewRange) -> (f64, f64) {
        self.runs.iter().flat_map(|run| {
            let (a, b) = (run.partition_point(|p| p[0] < vr.lo), run.partition_point(|p| p[0] <= vr.hi));
            &run[a..b.max(a)]
        }).fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| (lo.min(p[1]), hi.max(p[1])))
    }
}

fn in_view<'a>(run: &'a [[f64; 2]], vr: &ViewRange) -> &'a [[f64; 2]] {
    let a = run.partition_point(|p| p[0] < vr.lo - 1.0);
    let b = run.partition_point(|p| p[0] <= vr.hi + 1.0);
    &run[a..b.max(a)]
}

/// One lane's curves (`LaneShapes`): the second file's dashed curves first (the marker's, then the
/// other markers'), then the solid ones on top, each in its marker's color, a run of one point as
/// a dot. Also what they are (`Drew`, for tests). The dashes (thousands of little lines with 8
/// markers) are made into triangles here, once, with egui's own tessellator and settings
/// (`tess`, the lane's clip rect). `mesh_single` requests the prior single-marker mesh form;
/// otherwise solid Shape::line points are complete immediately and can be promoted later.
/// `w` / `dot`: line width and one-sample dot radius (`LINE_W`, or `HOVER_W` for a hovered curve).
#[allow(clippy::too_many_arguments)]
pub(super) fn curve_shapes<'a>(
    tess: &mut egui::epaint::Tessellator,
    dashed: impl Iterator<Item = (&'a DrawnLane, Color32)>,
    solid: impl Iterator<Item = (&'a DrawnLane, Color32)>,
    x_of: impl Fn(f64) -> f32,
    y_of: impl Fn(f64) -> f32,
    w: f32,
    dot: f32,
    mesh_single: bool,
) -> (Vec<Shape>, Drew) {
    let _span=crate::platform::bench_timing::span("graph.build_shapes");
    let mut shapes: Vec<Shape> = Vec::new();
    let mut drew = Drew { colors: vec![vec![]], dash_colors: vec![vec![]], ..Drew::default() };
    let mut mesh = egui::Mesh::default();
    let flush = |mesh: &mut egui::Mesh, shapes: &mut Vec<Shape>| {
        if !mesh.is_empty() {
            shapes.push(Shape::mesh(std::mem::take(mesh)));
        }
    };
    for (d, color) in dashed {
        if !d.runs.is_empty() {
            drew.dash_colors[0].push(color);
        }
        for run in d.runs.iter() {
            let pts: Vec<Pos2> = run.iter().map(|p| pos2(x_of(p[0]), y_of(p[1]))).collect();
            drew.dashed += 1;
            if pts.len() == 1 {
                flush(&mut mesh, &mut shapes);
                shapes.push(Shape::circle_filled(pts[0], dot, color));
                continue;
            }
            for piece in dashes(&pts, DASH, DASH_GAP) {
                drew.dashes += 1;
                tess.tessellate_shape(Shape::line(piece, Stroke::new(w, color)), &mut mesh);
            }
        }
    }
    flush(&mut mesh, &mut shapes);
    let solid: Vec<_> = solid.collect();
    let single_solid = mesh_single && w == LINE_W && solid.iter().filter(|(lane, _)| !lane.runs.is_empty()).count() == 1;
    for (t, color) in solid {
        if !t.runs.is_empty() {
            drew.colors[0].push(color);
        }
        for run in t.runs.iter() {
            drew.solid += 1;
            let pts: Vec<Pos2> = run.iter().map(|p| pos2(x_of(p[0]), y_of(p[1]))).collect();
            if pts.len() == 1 {
                flush(&mut mesh, &mut shapes);
                shapes.push(Shape::circle_filled(pts[0], dot, color));
            } else if single_solid {
                tess.tessellate_shape(Shape::line(pts, Stroke::new(w, color)), &mut mesh);
            } else { shapes.push(Shape::line(pts, Stroke::new(w, color))); }
        }
    }
    flush(&mut mesh, &mut shapes);
    (shapes, drew)
}

/// How the current frame moves, for preparing curves before a page of them is needed.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Flow {
    /// Frames per second at the chosen speed, at least those of real time.
    pub rate: f64,
    /// Frames per second of playback now, negative backwards, 0 = paused.
    pub speed: f64,
}

/// First and last frame of prepared curves.
type Reach = (f64, f64);

/// What to thin for a view: the view itself, or in a pane more on both sides.
#[derive(Clone, Copy)]
pub(super) struct Wide {
    pub(super) range: ViewRange,
    pub(super) cols: usize,
    /// Frames per second now, negative backwards.
    pub(super) speed: f64,
    pub(super) playing: bool,
    /// The view inside the take, the ends of the take, and how many frames prepared curves must
    /// hold ahead of the view while playing, else new ones are made.
    view: Reach,
    ends: Reach,
    soon: f64,
}
impl Wide {
    pub(super) fn exactly(vr: ViewRange, cols: usize) -> Self {
        Self { range: vr, cols, speed: 0.0, playing: false, view: (vr.lo, vr.hi), ends: (vr.lo, vr.hi), soon: 0.0 }
    }
    /// Two seconds on both sides: arrow keys and a pan stay inside, and playback starts with them.
    /// While playing, a page and 4 s ahead, made again when less than a page and 2.5 s of it is
    /// left. A lane's picture then lasts while 48 lanes (16 cells of X, Y, Z) have their turns, one
    /// per frame of the app, twice over: once until it is shown, once until the next replaces it.
    pub(super) fn new(vr: ViewRange, cols: usize, flow: Flow, take: (i64, i64)) -> Self {
        let width = vr.hi - vr.lo;
        let column = width / cols as f64;
        let rest = 2.0 * flow.rate.max(1.0);
        let ahead = width + 4.0 * flow.speed.abs();
        let (back, fore) = if flow.speed > 0.0 { (rest, ahead.max(rest)) } else if flow.speed < 0.0 { (ahead.max(rest), rest) } else { (rest, rest) };
        // Whole columns, so the ones in view are the same as without the rest.
        let (first, last) = (take.0 as f64 - 1.0, take.1 as f64 + 1.0);
        let columns = |frames: f64| (frames.max(0.0) / column).ceil();
        let (left, right) = (columns(back.min(vr.lo - first)), columns(fore.min(last - vr.hi)));
        let soon = 0.9 * width + 2.5 * flow.speed.abs();
        Self {
            range: ViewRange { lo: vr.lo - left * column, hi: vr.hi + right * column },
            cols: cols + left as usize + right as usize,
            speed: flow.speed,
            playing: flow.speed != 0.0,
            view: (vr.lo.max(first), vr.hi.min(last)),
            ends: (first, last),
            soon,
        }
    }
    /// `spare`: less than `soon` will do (`LaneShapes::spare`).
    pub(super) fn enough(&self, reach: Reach, spare: f64) -> bool {
        let soon = self.soon.min(spare);
        let lo = if self.speed < 0.0 { (self.view.0 - soon).max(self.ends.0) } else { self.view.0 };
        let hi = if self.speed > 0.0 { (self.view.1 + soon).min(self.ends.1) } else { self.view.1 };
        reach.0 <= lo && reach.1 >= hi
    }
}

/// The same frames per column.
fn same_columns(a: ThinKey, b: ThinKey) -> bool {
    let per = |(lo, hi, cols): ThinKey| (f64::from_bits(hi) - f64::from_bits(lo)) / cols as f64;
    (per(a) - per(b)).abs() <= per(a).abs() * 1e-9
}

/// How often a lane was painted with the exact picture, with an older one moved into place that
/// still covers the view, with one that covers a part, and with nothing in view.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Presence {
    pub exact: u32,
    pub moved: u32,
    pub part: u32,
    pub none: u32,
}

/// Share of the view (inside the take) that `reach` covers.
pub(super) fn covered(reach: Reach, vr: &ViewRange, take: (i64, i64)) -> f64 {
    let (lo, hi) = (vr.lo.max(take.0 as f64), vr.hi.min(take.1 as f64));
    if hi <= lo { return 1.0; }
    ((reach.1.min(hi) - reach.0.max(lo)) / (hi - lo)).clamp(0.0, 1.0)
}

/// Value range of lane `li` (before its padding): one over every curve drawn in it, both files
/// and every marker of a graph of several (v0.27.0), shown or not.
pub(super) fn lane_range(drawn: &Drawn, li: usize, vr: &ViewRange) -> (f64, f64) {
    let own = drawn.lanes.get(li).into_iter().chain(drawn.pair_lanes.get(li));
    let others = drawn.more_lanes.iter().chain(&drawn.more_pair_lanes).chain(&drawn.third_lanes).filter_map(|m| m.lanes.get(li));
    let wide = drawn.reach.0 < vr.lo || drawn.reach.1 > vr.hi;
    own.chain(others).map(|d| if wide { d.bounds_in(vr) } else { (d.lo, d.hi) })
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), (a, b)| (lo.min(a), hi.max(b)))
}

/// Color of marker `k`'s curves in lane `li` (both files): the lane's.
pub(super) fn curve_color(d: &Drawn, lanes: &[Lane], k: usize, li: usize) -> Option<Color32> {
    if k == 0 {
        lanes.get(li).map(|l| l.color)
    } else {
        d.more.get(k - 1)?.get(li).map(|l| l.color)
    }
}
