pub mod cells;
pub mod float;

use super::theme;
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Id, Pos2, Rect, Sense, Shape, Stroke, Ui, Vec2};

pub(crate) mod tracks;
pub(crate) mod conveniences;

#[derive(Clone)]
pub struct Lane {
    /// Short label drawn as the faded watermark (e.g. "X").
    pub letter: String,
    pub color: Color32,
    /// Runs of (frame, value) without gaps.
    pub runs: std::sync::Arc<Vec<Vec<[f64; 2]>>>,
    pub unit: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Key<'a> {
    pub name: &'a str,
    /// Its name's color: tracked or not at the current frame, as the one marker's name.
    pub name_color: Color32,
}

/// A curve of a marker graph (v0.29.0 hover): the marker, as its place in the graph (0 = the
/// marker whose lanes `show` gets, k = the k-th of `Drawn::more`), and whether it is the curve
/// of the file laid over the view (dashed) rather than the view's own file (solid).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Curve {
    pub marker: usize,
    pub file_slot: usize,
}

/// Width of a curve (points) and of a one-sample dot's radius.
pub const LINE_W: f32 = 1.4;
const DOT_R: f32 = 1.5;
pub const HOVER_W: f32 = 2.0 * LINE_W;
const HOVER_DOT_R: f32 = 2.0 * DOT_R;
pub const HOVER_LIGHTEN: f32 = 0.3;
/// The hit rule (orchestrator's choice, user not asked yet): a curve is under the mouse when it
/// passes within this many points (vertically) of the pointer at the pointer's x, in the lane
/// under the pointer; the nearest wins, ties go to the earlier marker.
pub const HOVER_REACH: f32 = 5.0;
/// Half the width (points) around the pointer's x in which a curve's points count (a thinned
/// column is `COLUMN_W` wide, so a steep stroke is found over its whole height).
const HOVER_HALF_W: f32 = COLUMN_W / 2.0;
/// The hovered marker's name next to the pointer (Figma mockup ①, box removed by the user):
/// 11 pt, light (`theme::HUD_TEXT` = #e8e8e8), its top-left this far from the pointer tip; to the
/// left / above the pointer where it would leave the lanes.
pub const HOVER_FONT: f32 = 11.0;
pub const HOVER_TEXT_AT: Vec2 = vec2(14.0, 16.0);
const HOVER_TEXT_FLIP: Vec2 = vec2(6.0, 4.0);
/// `--hover` (agent pictures) and `--bench-hover`: the pointer put this far right of the
/// current-frame line, on the marker's own curve in the Y lane.
pub const FORCED_HOVER_DX: f32 = 12.0;

#[derive(Clone, Copy, Debug, Default)]
struct ViewRange {
    lo: f64,
    hi: f64,
}

pub(crate) fn action_log_extent(ctx: &egui::Context, id: Id) -> Option<(f64, f64)> {
    ctx.data(|data| data.get_temp::<ViewRange>(id))
        .map(|range| (range.lo, range.hi))
}

impl ViewRange {
    fn full(first: i64, last: i64) -> Self {
        Self { lo: first as f64 - 0.5, hi: last as f64 + 0.5 }
    }

    fn load(ui: &Ui, id: Id, full: Self) -> Self {
        ui.data(|d| d.get_temp::<Self>(id))
            .filter(|vr| vr.hi > vr.lo && vr.lo >= full.lo - 1.0 && vr.hi <= full.hi + 1.0)
            .unwrap_or(full)
    }

    fn x(self, plot: Rect, frame: f64) -> f32 {
        plot.left() + ((frame - self.lo) / (self.hi - self.lo)) as f32 * plot.width()
    }

    fn at(self, plot: Rect, x: f32) -> f64 {
        self.lo + ((x - plot.left()) / plot.width()) as f64 * (self.hi - self.lo)
    }

    fn navigate(&mut self, full: Self, plot: Rect, zoom: Option<(f32, f32)>, pan: f32) {
        if plot.width() <= 0.0 { return; }
        if let Some((x, scroll)) = zoom {
            let center = self.at(plot, x);
            let k = (-scroll as f64 * 0.002).exp();
            let max_span = full.hi - full.lo;
            let span = ((self.hi - self.lo) * k).clamp(10.0_f64.min(max_span), max_span);
            let t = (center - self.lo) / (self.hi - self.lo);
            self.lo = center - t * span;
            self.hi = self.lo + span;
        }
        let df = -(pan / plot.width()) as f64 * (self.hi - self.lo);
        self.lo += df;
        self.hi += df;
        let span = self.hi - self.lo;
        if self.lo < full.lo {
            self.lo = full.lo;
            self.hi = self.lo + span;
        }
        if self.hi > full.hi {
            self.hi = full.hi;
            self.lo = (self.hi - span).max(full.lo);
        }
    }
}

impl ViewRange {
    fn has(self, frame: i64) -> bool {
        (self.lo..=self.hi).contains(&(frame as f64))
    }

    /// After a zoom from `before`: shift just enough to keep a frame that was in view.
    fn hold(&mut self, before: Self, frame: i64) {
        if !before.has(frame) { return; }
        let (span, frame) = (self.hi - self.lo, frame as f64);
        if frame - 0.5 < self.lo {
            self.lo = frame - 0.5;
        } else if frame + 0.5 > self.hi {
            self.lo = frame + 0.5 - span;
        } else {
            return;
        }
        self.hi = self.lo + span;
    }

    /// Whole frames in view.
    fn frames(self) -> (i64, i64) {
        (self.lo.ceil() as i64, self.hi.floor() as i64)
    }
}

/// A frame that left the extent comes back this far inside, on the side it came from.
const PAGE_INSET: f64 = 0.1;

/// Keep the current frame in the shared extent. Only a change of `frame` moves the extent, by a
/// page, so playback rebuilds the curves once per page. Panning or fitting may leave the frame.
pub(crate) fn follow(ctx: &egui::Context, extent: Id, (first, last): (i64, i64), frame: i64) {
    let seen = extent.with("followed_frame");
    let before: Option<i64> = ctx.data(|d| d.get_temp(seen));
    if before == Some(frame) { return; }
    ctx.data_mut(|d| d.insert_temp(seen, frame));
    if before.is_none() { return; }
    let full = ViewRange::full(first, last);
    let Some(vr) = ctx.data(|d| d.get_temp::<ViewRange>(extent)).filter(|vr| vr.hi > vr.lo && !vr.has(frame)) else { return };
    let span = vr.hi - vr.lo;
    let inset = if frame as f64 > vr.hi { PAGE_INSET } else { 1.0 - PAGE_INSET };
    let lo = (frame as f64 - inset * span).min(full.hi - span).max(full.lo);
    ctx.data_mut(|d| d.insert_temp(extent, ViewRange { lo, hi: lo + span }));
}

pub const NAV_H: f32 = 18.0;

/// Right-aligned texts in a row; how far left they reach. None = no room.
pub(crate) fn row_values(painter: &egui::Painter, row: Rect, parts: &Parts) -> Option<f32> {
    let texts = value_galleys(painter, parts);
    let width = values_width(&texts);
    if texts.is_empty() || width > row.width() { return None; }
    let left = row.right() - width;
    let mut x = left;
    for (text, color) in texts {
        let next = x + text.size().x + VALUE_GAP;
        painter.galley(pos2(x, row.center().y - text.size().y / 2.0), text, color);
        x = next;
    }
    Some(left)
}

/// GRAPH pane: axis letter and smallest / largest value left of the plot, when the pane is wide
/// enough. Narrower panes give the whole width to the curves.
const GUTTER_W: f32 = 64.0;
const GUTTER_MIN_PANE_W: f32 = 250.0;
/// Lanes lower than this show no smallest / largest value, lower than the second no unit there.
const GUTTER_VALUES_H: f32 = 28.0;
const GUTTER_UNIT_H: f32 = 44.0;
/// Red bar at the bottom of a pane's plot where a marker has no sample.
const GAP_BAR_H: f32 = 5.0;

/// Where one graph is: gutter, plot and the frame strip under it.
#[derive(Clone, Copy)]
pub(crate) struct Place {
    rect: Rect,
    /// `rect`, or the full future plot while the curves are being prepared.
    hit: Rect,
    plot: Rect,
    nav: Rect,
    gutter: f32,
    lane_h: f32,
    lanes: usize,
    /// Edit flags without their frame number.
    small_flags: bool,
}

/// A GRAPH grid narrower than this has edit flags without numbers.
const NUMBER_FLAGS_MIN_W: f32 = 280.0;

/// Gutter of a GRAPH column.
pub(crate) fn gutter(column_w: f32) -> f32 {
    if column_w >= GUTTER_MIN_PANE_W { GUTTER_W } else { 0.0 }
}

impl Place {
    /// Plot of one GRAPH cell. The grid owns the frame strip (`strip`).
    pub(crate) fn cell(rect: Rect, gutter: f32, lanes: usize) -> Self {
        let plot = Rect::from_min_max(rect.min + vec2(gutter, 0.0), rect.max);
        let nav = Rect::from_min_max(plot.left_bottom(), plot.right_bottom());
        Self { rect, hit: rect, plot, nav, gutter, lane_h: rect.height() / lanes.max(1) as f32, lanes, small_flags: false }
    }

    /// Frame strip under the grid. Count the gutter and scrollbar in the flag width budget.
    pub(crate) fn strip(rect: Rect, gutter: f32, grid_w: f32) -> Self {
        let nav = Rect::from_min_max(rect.min + vec2(gutter, 0.0), rect.max);
        let plot = Rect::from_min_max(nav.left_top(), nav.right_top());
        Self { rect, hit: rect, plot, nav, gutter, lane_h: 0.0, lanes: 0, small_flags: grid_w < NUMBER_FLAGS_MIN_W }
    }

    fn is_strip(&self) -> bool {
        self.lanes == 0 && !self.plot.is_positive() && self.nav.is_positive()
    }

    pub(crate) fn plot(&self) -> Rect { self.plot }
    pub(crate) fn gutter(&self) -> f32 { self.gutter }

    fn new(rect: Rect, lanes: usize, lane_h: f32, gutter: f32, pending_plot_height: f32) -> Self {
        let plot = Rect::from_min_max(rect.min + vec2(gutter, 0.0), pos2(rect.right(), rect.bottom() - NAV_H));
        // Register the full hit area in the same pass that displays the pending graph.
        let hit = if lanes == 0 {
            Rect::from_min_max(rect.min, rect.max + vec2(0.0, pending_plot_height))
        } else { rect };
        Self { rect, hit, plot, nav: Rect::from_min_max(plot.left_bottom(), rect.max), gutter, lane_h, lanes, small_flags: false }
    }

    fn lane(&self, li: usize) -> Rect {
        Rect::from_min_size(pos2(self.plot.left(), self.plot.top() + li as f32 * self.lane_h), vec2(self.plot.width(), self.lane_h))
    }
}

/// Decimals for values of a lane that spans `lo..hi`.
fn decimals((lo, hi): (f64, f64)) -> usize {
    if hi - lo < 1.0 { 2 } else { 1 }
}

fn value_text(value: f64, decimals: usize, unit: &str) -> String {
    let gap = if matches!(unit, "" | "°") { "" } else { " " };
    format!("{value:.decimals$}{gap}{unit}")
}

/// The recorded sample at `frame`, not a thinned point. None in a gap.
fn sample_at(runs: &[Vec<[f64; 2]>], frame: i64) -> Option<f64> {
    let frame = frame as f64;
    let run = runs.get(runs.partition_point(|run| run.last().is_none_or(|p| p[0] < frame)))?;
    let point = run.get(run.partition_point(|p| p[0] < frame))?;
    (point[0] == frame && point[1].is_finite()).then_some(point[1])
}

/// How a graph is painted: solid in a pane, or see-through when it floats over a 3D view
/// (`ui/graph/float.rs`).
#[derive(Clone, Copy)]
pub struct Look {
    pub bg: Color32,
    pub nav_bg: Color32,
    pub watermark: Color32,
    /// Min / max value texts at the left of each lane.
    pub values: bool,
    /// Width kept free at the top-left corner (the floating graph's name tag): the first
    /// lane's max text starts right of it.
    pub tag_w: f32,
    /// Something drawn over the graph's top-left corner that keeps the mouse there (the 3D
    /// view's own name tag over a floating graph): the graph does not take it there.
    /// `Rect::NOTHING` = none.
    pub keep_out: Rect,
    /// Plot height for pointer input while marker topology is pending. Paint stays unchanged.
    pub pending_plot_height: f32,
    /// Inclusive edit range shared with the timeline; absent for other graph types.
    pub selection: Option<(i64, i64)>,
}

impl Look {
    /// In a pane (GRAPH, devices): Motive Graph View colors.
    pub fn pane() -> Look {
        Look { bg: theme::GRAPH_BG, nav_bg: theme::NAV_BG, watermark: theme::GRAPH_WATERMARK, values: true, tag_w: 0.0, keep_out: Rect::NOTHING, pending_plot_height: 0.0, selection: None }
    }
}

/// A Comment's frames in a marker graph (Comment plan step 6): a pale orange band behind the
/// curves, across the lanes, for each Comment that names the graphed marker
/// (`panels::SpanCache`). Display only: no click, no hover text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: i64,
    pub end: i64,
    /// The selected Comment (`View::picked`): a little stronger, with an orange edge line.
    pub picked: bool,
}

/// A one-frame Comment is still this wide (points), around its frame.
pub const SPAN_MIN_W: f32 = 2.0;
/// Fill of a Comment's band (`theme::COMMENT` #ff9800, about 16 % / 28 % opaque, premultiplied)
/// and the edge line of the selected one.
pub const SPAN_FILL: Color32 = Color32::from_rgba_premultiplied(40, 24, 0, 40);
pub const SPAN_FILL_PICKED: Color32 = Color32::from_rgba_premultiplied(72, 43, 0, 72);
pub const SPAN_EDGE: Color32 = theme::COMMENT;
/// Band of a turn in the COM cell: the gray of an unlit list button. No hue, so it is neither the
/// yellow edit range nor an orange Comment.
pub const TURN_FILL: Color32 = Color32::from_gray(48);

/// x of a Comment's band in a plot from `left` over `width` showing frames `lo..hi` (a frame
/// `f` covers `f − 0.5 .. f + 0.5`): at least `SPAN_MIN_W` wide around its middle. None when it
/// is outside the frames in view.
fn span_x(s: &Span, lo: f64, hi: f64, left: f32, width: f32) -> Option<(f32, f32)> {
    let (a, b) = (s.start as f64 - 0.5, s.end as f64 + 0.5);
    if b < lo || a > hi {
        return None;
    }
    let x = |f: f64| left + ((f - lo) / (hi - lo)) as f32 * width;
    let (x0, x1) = (x(a), x(b));
    Some(if x1 - x0 < SPAN_MIN_W {
        let m = (x0 + x1) / 2.0;
        (m - SPAN_MIN_W / 2.0, m + SPAN_MIN_W / 2.0)
    } else {
        (x0, x1)
    })
}

/// Paint the Comment bands over the lanes' area `plot` (before the lanes, so behind the grid
/// and the curves): the others first, the selected one last with an edge line at both ends.
fn paint_spans(painter: &egui::Painter, plot: Rect, lo: f64, hi: f64, spans: &[Span]) {
    let clipped = painter.with_clip_rect(plot);
    for picked in [false, true] {
        for s in spans.iter().filter(|s| s.picked == picked) {
            let Some((x0, x1)) = span_x(s, lo, hi, plot.left(), plot.width()) else { continue };
            let r = Rect::from_min_max(pos2(x0, plot.top()), pos2(x1, plot.bottom()));
            clipped.rect_filled(r, 0.0, if picked { SPAN_FILL_PICKED } else { SPAN_FILL });
            if picked {
                for x in [x0 + 0.5, x1 - 0.5] {
                    clipped.line_segment([pos2(x, plot.top()), pos2(x, plot.bottom())], Stroke::new(1.0_f32, SPAN_EDGE));
                }
            }
        }
    }
}

fn paint_selection(painter: &egui::Painter, plot: Rect, lo: f64, hi: f64, range: Option<(i64, i64)>) {
    let Some((start, end)) = range else { return };
    let selection = Span { start, end, picked: false };
    let Some((left, right)) = span_x(&selection, lo, hi, plot.left(), plot.width()) else { return };
    let painter = painter.with_clip_rect(plot);
    painter.rect_filled(Rect::from_min_max(pos2(left, plot.top()), pos2(right, plot.bottom())), 0.0, theme::RANGE.gamma_multiply(0.12));
    for x in [left, right] {
        painter.extend(Shape::dashed_line(&[pos2(x, plot.top()), pos2(x, plot.bottom())], Stroke::new(1.0, theme::RANGE), 4.0, 2.0));
    }
}

/// The parts of `r` that `hole` leaves free, for a `hole` that covers the top-left corner of
/// `r` (the 3D view's name tag over a floating graph): right of it and below it (the two
/// overlap). `[r, NOTHING]` when the hole misses `r`.
pub fn around(r: Rect, hole: Rect) -> [Rect; 2] {
    if !r.intersect(hole).is_positive() {
        return [r, Rect::NOTHING];
    }
    [Rect::from_min_max(pos2(hole.right(), r.top()), r.max), Rect::from_min_max(pos2(r.left(), hole.bottom()), r.max)]
}

fn nice_step(span: f64, target: f64) -> f64 {
    let raw = (span / target.max(1.0)).max(1.0);
    let mag = 10f64.powf(raw.log10().floor());
    for k in [1.0, 2.0, 5.0, 10.0] {
        if k * mag >= raw {
            return k * mag;
        }
    }
    10.0 * mag
}

/// One lane as it is drawn: min / max over the frames in view and its lines thinned out to
/// at most four points per pixel column, in (frame, value).
#[derive(Clone)]
struct DrawnLane {
    lo: f64,
    hi: f64,
    runs: std::sync::Arc<Vec<Vec<[f64; 2]>>>,
}

/// Frame range in view (bits of lo, hi) and the number of columns `thin` worked for.
type ThinKey = (u64, u64, usize);

/// One more marker's lanes as drawn (`thin`, v0.27.0) and the range and width they were thinned
/// for: thinned again when they changed, as far as the frame's work allows (`spend`); until then
/// the curve is drawn as thinned before (None = not yet: not drawn yet).
#[derive(Default)]
struct Thinned {
    key: Option<ThinKey>,
    lanes: Vec<DrawnLane>,
}

/// One worker prepares every curve of a device graph together, so faint raw extrema and
/// processed overlays never enter the ordinary marker path's UI thinning loop.
struct BackgroundPrepared {
    lanes: Vec<DrawnLane>,
    pair_lanes: Vec<DrawnLane>,
    more_lanes: Vec<Thinned>,
    more_pair_lanes: Vec<Thinned>,
    third_lanes: Vec<Thinned>,
}

/// One lane's complete curves: compact solid points first, then a mesh for one marker when
/// its later-frame promotion is allowed; dots and dashed meshes retain painter order.
/// Shapes are rebuilt only when their inputs (`ShapesKey`) change.
struct LaneShapes {
    key: ShapesKey,
    /// Frames these curves cover: more than `key.x` in a GRAPH pane (`Flow`).
    reach: Reach,
    shapes: std::sync::Arc<Vec<Shape>>,
    /// Not all that was asked for fitted in the memory budget: enough while this many frames are
    /// left ahead. Else unlimited.
    spare: f64,
    held: Held,
    /// Left and right end of each shape, when some lie outside the view (`tile`). Else empty.
    ends: std::sync::Arc<Vec<(f32, f32)>>,
    stream: Option<ShapeStream>,
    /// A complete compact single-marker lane may become a mesh after this application frame.
    promote_after: Option<u64>,
    #[cfg(test)]
    drew: Drew,
}

impl LaneShapes {
    /// Promote only cached screen points; no trajectory samples or hover shapes are revisited.
    fn promote(&mut self) {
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
    fn tile(&mut self, most: f32) {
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
const PICTURE_MEMORY: usize = 256_000_000;
/// The shapes and the two frame copies of one picture (`stream`). A picture too large for that
/// inside its share has no copies ready: its pieces are one view wide and the one or two on screen
/// are copied when painted.
const PICTURE_COPIES: usize = 3;
/// Bytes of a line's mesh per point: four vertices and six triangles.
const POINT_BYTES: f64 = 152.0;

static PICTURES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static PICTURES_PEAK: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Most bytes all prepared pictures had at one time, with their frame copies (benches).
pub(crate) fn picture_memory_peak() -> usize { PICTURES_PEAK.load(std::sync::atomic::Ordering::Relaxed) }

/// Bytes counted while a picture lives.
#[derive(Default)]
struct Held(usize);
impl Held {
    fn new(bytes: usize) -> Self {
        let all = PICTURES.fetch_add(bytes, std::sync::atomic::Ordering::Relaxed) + bytes;
        PICTURES_PEAK.fetch_max(all, std::sync::atomic::Ordering::Relaxed);
        Self(bytes)
    }
}
impl Drop for Held {
    fn drop(&mut self) { PICTURES.fetch_sub(self.0, std::sync::atomic::Ordering::Relaxed); }
}

fn shape_bytes(shapes: &[Shape]) -> usize {
    shapes.iter().map(|shape| match shape {
        Shape::Mesh(mesh) => mesh.vertices.len() * std::mem::size_of::<egui::epaint::Vertex>() + mesh.indices.len() * 4,
        Shape::Path(path) => path.points.len() * 8,
        _ => 0,
    }).sum()
}

/// How much of `reach` fits in `bytes` for a picture of these curves (dashed or not):
/// the view `x` whole, then ahead of it, then behind. Paused (`speed` 0): both sides alike.
fn affordable(curves: &[(&DrawnLane, bool)], map: &Map, x: Reach, reach: Reach, speed: f64, bytes: f64) -> Reach {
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
struct ShapeStream {
    tx: std::sync::mpsc::SyncSender<Vec<Shape>>,
    rx: std::sync::mpsc::Receiver<Vec<Shape>>,
}
impl LaneShapes {
    fn stream(&mut self) {
        let (tx, rx) = std::sync::mpsc::sync_channel(2);
        for _ in 0..2 { let _ = tx.send(self.shapes.as_ref().clone()); }
        self.stream = Some(ShapeStream { tx, rx });
    }
    fn paint(&mut self, painter: &egui::Painter, remap: Option<Remap>) {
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
                crate::platform::work_queue::geometry(move || { let _ = tx.send(source.as_ref().clone()); });
                painter.extend(shapes.into_iter().enumerate().filter(|(at, _)| on_screen(*at)).map(|(_, shape)| transform(shape)));
                return;
            }
        }
        // Complete identical geometry remains visible if a background copy is late.
        let _timing = crate::platform::bench_timing::enabled().then(|| crate::platform::bench_timing::span("graph.stream_fallback_copy"));
        painter.extend(self.shapes.iter().enumerate().filter(|(at, _)| on_screen(*at)).map(|(_, shape)| transform(shape.clone())));
    }
}

/// Moves a prepared picture to the axes shown now: `origin` goes to `to`, then scaled around it.
#[derive(Clone, Copy)]
struct Remap {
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
struct ShapesKey {
    /// `Drawn::background_generation`: the curves themselves. A picture of other ones is never shown.
    data: u64,
    /// `Drawn::version`: the thinned points.
    version: u64,
    lane: Rect,
    /// Frames in view and the lane's value range (with its padding and the legend strip).
    x: (f64, f64),
    y: (f64, f64, f32),
    shown: [bool; 3],
    /// What the cached/promoted triangles depend on too (`curve_shapes`).
    clip: Rect,
    pixels_per_point: f32,
    options: egui::epaint::TessellationOptions,
    /// Multiple tinted curves retain paths so egui applies tint before AA tessellation.
    untinted: bool,
}

impl ShapesKey {
    fn same_except_value(&self, other: &Self) -> bool {
        Self { y: other.y, ..self.clone() } == *other && self.y.2 == other.y.2
    }

    /// Same curves and painter; only the axes or the thinned points differ. Such a picture can
    /// stand in, moved by `remap`, until the exact one is ready.
    fn same_except_axes(&self, other: &Self) -> bool {
        Self { version: other.version, x: other.x, y: other.y, ..self.clone() } == *other
    }

    /// Same picture, slid along the time axis.
    fn same_scale(&self, other: &Self) -> bool {
        let (a, b) = (self.x.1 - self.x.0, other.x.1 - other.x.0);
        (a - b).abs() <= a.abs() * 1e-9 && self.y == other.y && self.same_except_axes(other)
    }

    /// Put this picture under `target`'s frames and values, so a curve is never at a wrong time.
    /// Stroke widths, joins and dash lengths are approximate until the exact mesh is installed.
    fn remap(&self, target: &Self) -> Option<Remap> {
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

type FontAtlas = egui::epaint::mutex::Mutex<egui::epaint::TextureAtlas>;

#[derive(Clone, PartialEq)]
struct DecorationGeometry {
    rect: Rect,
    clip: Rect,
    /// Preserve the original plot arithmetic even for fractional floating-graph rectangles.
    plot_x: (f32, f32),
    frames: (u64, u64),
    pixels_per_point: f32,
    options: egui::epaint::TessellationOptions,
}

impl DecorationGeometry {
    fn x(&self, frame: f64) -> f32 {
        let (lo, hi) = (f64::from_bits(self.frames.0), f64::from_bits(self.frames.1));
        self.plot_x.0 + ((frame - lo) / (hi - lo)) as f32 * self.plot_x.1
    }

    fn ticks(&self) -> Vec<f64> {
        let (lo, hi) = (f64::from_bits(self.frames.0), f64::from_bits(self.frames.1));
        let step = nice_step(hi - lo, (self.plot_x.1 / 80.0) as f64);
        let mut ticks = Vec::new();
        let first = (lo / step).ceil() * step;
        let mut t = if first == 0.0 { 0.0 } else { first };
        while t <= hi { ticks.push(t); t += step; }
        ticks
    }
}

#[derive(Clone, PartialEq)]
struct LaneDecorationKey {
    geometry: DecorationGeometry,
    index: usize,
    lane_h: f32,
    range: (u64, u64),
    values: bool,
    tag_w: f32,
    watermark: Color32,
    /// Width of the gutter left of the lane (0 = letter and values lie on the plot) and the
    /// color of its letter.
    gutter: f32,
    color: Color32,
}

struct LaneDecoration {
    key: LaneDecorationKey,
    letter: String,
    unit: &'static str,
    shapes: Vec<Shape>,
}

#[derive(Clone, PartialEq)]
struct NavDecorationKey {
    geometry: DecorationGeometry,
    bg: Color32,
    /// Shift the last frame number left instead of cutting it at the edge.
    whole_labels: bool,
    /// The grid-wide strip can start flush against the pane edge.
    inset_first: bool,
}

struct NavDecoration {
    key: NavDecorationKey,
    background: Shape,
    ticks: Vec<Shape>,
}

/// Raw, untinted shapes: the current Painter applies disabled/fade/opacity exactly once.
/// A Weak retains only atlas identity, preventing address reuse without retaining its image.
#[derive(Default)]
struct Decorations {
    atlas: std::sync::Weak<FontAtlas>,
    lanes: Vec<Option<LaneDecoration>>,
    nav: Option<NavDecoration>,
    #[cfg(test)]
    force_uncached: bool,
    #[cfg(test)]
    builds: usize,
}

fn decoration_text(shapes: &mut Vec<Shape>, painter: &egui::Painter, pos: Pos2, anchor: Align2, text: impl ToString, font: FontId, color: Color32) {
    let galley = painter.layout_no_wrap(text.to_string(), font, color);
    if !galley.is_empty() {
        let rect = anchor.anchor_size(pos, galley.size());
        shapes.push(Shape::galley(rect.min, galley, color));
    }
}

fn lane_decoration(painter: &egui::Painter, key: &LaneDecorationKey, lane: &Lane) -> Vec<Shape> {
    let mut shapes = Vec::new();
    let lr = key.geometry.rect;
    if key.index > 0 { shapes.push(Shape::line_segment([lr.left_top() - vec2(key.gutter, 0.0), lr.right_top()], Stroke::new(1.0_f32, theme::GRAPH_SEP))); }
    if key.gutter > 0.0 {
        // A channel name can be longer than the gutter.
        let mut job = egui::text::LayoutJob::simple(lane.letter.clone(), FontId::proportional(13.0), key.color, key.gutter - 8.0);
        job.wrap.max_rows = 1;
        job.wrap.break_anywhere = true;
        let galley = painter.layout_job(job);
        if !galley.is_empty() {
            let at = Align2::LEFT_CENTER.anchor_size(lr.left_center() + vec2(4.0 - key.gutter, 0.0), galley.size()).min;
            shapes.push(Shape::galley(at, galley, key.color));
        }
    } else {
        let letter_x = if key.index == 0 && key.tag_w > 0.0 && key.lane_h < 48.0 { key.tag_w + 12.0 } else { 18.0 };
        decoration_text(&mut shapes, painter, lr.left_center() + vec2(letter_x, 0.0), Align2::LEFT_CENTER,
            &lane.letter, FontId::proportional((key.lane_h * 0.72).min(72.0)), key.watermark);
    }
    // Keep compact segments, rather than expanded triangles: tint must precede egui's
    // antialiasing exactly as in the uncached painter, including disabled panels.
    for tk in key.geometry.ticks() {
        let x = key.geometry.x(tk);
        shapes.extend(Shape::dashed_line(&[pos2(x, lr.top()), pos2(x, lr.bottom())], Stroke::new(1.0_f32, theme::GRAPH_GRID), 2.0, 3.0));
    }
    let (lo, hi) = (f64::from_bits(key.range.0), f64::from_bits(key.range.1));
    if lo.is_finite() && key.values && key.gutter > 0.0 {
        if key.lane_h >= GUTTER_VALUES_H {
            let font = FontId::proportional(10.0);
            let digits = decimals((lo, hi));
            let mut unit = if key.lane_h >= GUTTER_UNIT_H { lane.unit } else { "" };
            let width = |unit: &str| [lo, hi].map(|v| painter.layout_no_wrap(value_text(v, digits, unit), font.clone(), theme::TEXT_DIM).size().x)
                .into_iter().fold(0.0, f32::max);
            if width(unit) > key.gutter - 8.0 { unit = ""; }
            for (at, anchor, value) in [(lr.left_top() + vec2(-6.0, 2.0), Align2::RIGHT_TOP, hi), (lr.left_bottom() + vec2(-6.0, -2.0), Align2::RIGHT_BOTTOM, lo)] {
                decoration_text(&mut shapes, painter, at, anchor, value_text(value, digits, unit), font.clone(), theme::TEXT_DIM);
            }
        }
    } else if lo.is_finite() && key.values {
        let font = FontId::proportional(11.0);
        let top = if key.index == 0 && key.tag_w > 0.0 { vec2(key.tag_w + 6.0, 6.0) } else { vec2(4.0, 2.0) };
        decoration_text(&mut shapes, painter, lr.left_top() + top, Align2::LEFT_TOP, format!("{hi:.2} {}", lane.unit), font.clone(), theme::TEXT_DIM);
        decoration_text(&mut shapes, painter, lr.left_bottom() + vec2(4.0, -2.0), Align2::LEFT_BOTTOM, format!("{lo:.2} {}", lane.unit), font, theme::TEXT_DIM);
    }
    shapes
}

impl Decorations {
    fn begin(&mut self, ui: &Ui) {
        let atlas = ui.fonts(|fonts| std::sync::Arc::downgrade(&fonts.texture_atlas()));
        let reset = !self.atlas.ptr_eq(&atlas);
        #[cfg(test)] let reset = reset || self.force_uncached;
        if reset { self.lanes.clear(); self.nav = None; self.atlas = atlas; }
    }

    fn paint_lane(&mut self, painter: &egui::Painter, key: LaneDecorationKey, lane: &Lane) {
        let index = key.index;
        if self.lanes.len() <= index { self.lanes.resize_with(index + 1, || None); }
        if !self.lanes[index].as_ref().is_some_and(|cached| cached.key == key && cached.letter == lane.letter && cached.unit == lane.unit) {
            let shapes = lane_decoration(painter, &key, lane);
            self.lanes[index] = Some(LaneDecoration { key, letter: lane.letter.clone(), unit: lane.unit, shapes });
            #[cfg(test)] { self.builds += 1; }
        }
        painter.extend(self.lanes[index].as_ref().unwrap().shapes.iter().cloned());
    }

    fn prepare_nav(&mut self, painter: &egui::Painter, key: NavDecorationKey) {
        if self.nav.as_ref().is_some_and(|cached| cached.key == key) { return; }
        let nav = key.geometry.rect;
        let background = Shape::rect_filled(nav, 0.0, key.bg);
        let mut ticks = Vec::new();
        for tk in key.geometry.ticks() {
            let x = key.geometry.x(tk);
            ticks.push(Shape::line_segment([pos2(x, nav.top()), pos2(x, nav.top() + 4.0)], Stroke::new(1.0_f32, theme::TEXT_DIM)));
            let galley = painter.layout_no_wrap(format!("{tk:.0}"), FontId::monospace(10.0), theme::TEXT);
            let mut at = Align2::CENTER_CENTER.anchor_size(pos2(x, nav.center().y + 1.0), galley.size()).min;
            if key.whole_labels { at.x = at.x.min(nav.right() - 2.0 - galley.size().x); }
            if key.inset_first { at.x = at.x.max(nav.left() + 2.0); }
            ticks.push(Shape::galley(at, galley, theme::TEXT));
        }
        self.nav = Some(NavDecoration { key, background, ticks });
        #[cfg(test)] { self.builds += 1; }
    }
}

/// The hovered marker's curve in one lane, thick and lighter (v0.29.0), painted over the lane's
/// own shapes (which stay as they are: hovering never makes them again). Kept while the same
/// curve is hovered over the same lane, and after the mouse leaves, so hovering in and out
/// again costs nothing; another curve makes only this one lane's one curve again.
struct HoverShapes {
    curve: Curve,
    lane: LaneShapes,
}

struct HoverJob {
    key: ShapesKey,
    curve: Curve,
    result: std::sync::mpsc::Receiver<HoverShapes>,
}

fn build_hover(key: ShapesKey, curve: Curve, data: &DrawnLane, color: Color32, map: Map) -> HoverShapes {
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
struct Map {
    left: f32,
    width: f32,
    lo: f64,
    hi: f64,
    bottom: f32,
    /// Height the values use (the lane less its padding and the legend strip).
    span: f32,
    ylo: f64,
    yhi: f64,
}

impl Map {
    fn x(&self, f: f64) -> f32 {
        self.left + ((f - self.lo) / (self.hi - self.lo)) as f32 * self.width
    }

    fn frame(&self, x: f32) -> f64 {
        self.lo + ((x - self.left) / self.width) as f64 * (self.hi - self.lo)
    }

    fn y(&self, v: f64) -> f32 {
        self.bottom - 3.0 - ((v - self.ylo) / (self.yhi - self.ylo)) as f32 * self.span
    }
}

/// One lane as the hover hit test sees it: its rectangle, where its frames and values are, and
/// the curves drawn in it (as thinned for the screen: what is on screen, not the file's samples),
/// in the graph's marker order, each marker's own curve before its laid-over one.
struct HitLane<'a> {
    rect: Rect,
    map: Map,
    curves: Vec<(Curve, &'a DrawnLane)>,
}

/// Top and bottom (y, points) of the curve `d` between frames `fa ..= fb` (`fa` ≤ `fb`), as
/// drawn: its points there and the line where it crosses `fa` and `fb`. None where it is not
/// drawn (outside its runs, in a gap). Halving into the runs and the points: a few steps per
/// curve, whatever the file length.
fn span_at(d: &DrawnLane, fa: f64, fb: f64, map: &Map) -> Option<(f32, f32)> {
    let mut out: Option<(f32, f32)> = None;
    let mut add = |v: f64| {
        let y = map.y(v);
        out = Some(out.map_or((y, y), |(a, b)| (a.min(y), b.max(y))));
    };
    let first = d.runs.partition_point(|r| r.last().is_some_and(|p| p[0] < fa));
    for run in d.runs[first..].iter().take_while(|r| r.first().is_some_and(|p| p[0] <= fb)) {
        let a = run.partition_point(|p| p[0] < fa);
        let b = run.partition_point(|p| p[0] <= fb);
        for p in &run[a..b] {
            add(p[1]);
        }
        // Where the line between two points crosses the window's edges.
        let at = |f: f64, k: usize| {
            let (p, q) = (run[k - 1], run[k]);
            p[1] + (q[1] - p[1]) * (f - p[0]) / (q[0] - p[0])
        };
        if a > 0 && a < run.len() {
            add(at(fa, a));
        }
        if b > 0 && b < run.len() {
            add(at(fb, b));
        }
    }
    out
}

/// The curve under the pointer `p` (v0.29.0 hover): in the lane under it, the curve that passes
/// nearest to it vertically at its x, if within `HOVER_REACH`; of curves equally near, the one
/// first in `curves` (the earlier marker, its own curve before its laid-over one). None outside
/// every lane or when no curve is that near. Looks only at the pointer's x of each curve.
fn hit(lanes: &[HitLane<'_>], p: Pos2) -> Option<Curve> {
    let lane = lanes.iter().find(|l| l.rect.contains(p))?;
    let (fa, fb) = (lane.map.frame(p.x - HOVER_HALF_W), lane.map.frame(p.x + HOVER_HALF_W));
    let mut best: Option<(f32, Curve)> = None;
    for &(curve, d) in &lane.curves {
        let Some((top, bottom)) = span_at(d, fa, fb, &lane.map) else { continue };
        let dist = if p.y < top {
            top - p.y
        } else if p.y > bottom {
            p.y - bottom
        } else {
            0.0
        };
        if dist <= HOVER_REACH && best.map_or(true, |(b, _)| dist < b) {
            best = Some((dist, curve));
        }
    }
    best.map(|(_, c)| c)
}

/// Top-left of the hovered marker's name (`size`) for the pointer `p`: `HOVER_TEXT_AT` right of
/// and below it, to the left of it / above it where the name would leave `inside` (the lanes),
/// and never outside `inside` (a name wider than the graph starts at its left).
fn hover_text_at(p: Pos2, size: Vec2, inside: Rect) -> Pos2 {
    let mut at = p + HOVER_TEXT_AT;
    if at.x + size.x > inside.right() - 2.0 {
        at.x = p.x - HOVER_TEXT_FLIP.x - size.x;
    }
    if at.y + size.y > inside.bottom() - 2.0 {
        at.y = p.y - HOVER_TEXT_FLIP.y - size.y;
    }
    pos2(at.x.min(inside.right() - 2.0 - size.x).max(inside.left() + 2.0), at.y.min(inside.bottom() - 2.0 - size.y).max(inside.top() + 2.0))
}

//// Samples of graph work one frame may do (v0.27.0 speed fix, "a frame never over 16 ms"):
/// building a marker's lanes from the file (`panels::LaneCache`) and thinning them for a new
/// range or width (`show`) each cost the marker's samples, about 11 ns a sample each (measured,
/// 122 MB file, 21 708 frames). With 8 markers in each of 4 graphs everything at once took 23 ms
/// in the frame after the selection; now what does not fit comes in the next frames (a frame or
/// a few later). Initial marker and forceplate thinning shares this limit across views and
/// sizing passes; screenshots and captures use no limit.
pub const FRAME_WORK: usize = 128_000;

/// The graph work of the current frame (`WORK`).
#[derive(Clone, Copy)]
struct Work {
    /// The frame (`start_frame`): egui may run the app twice for one frame (a pass whose picture
    /// is thrown away, `Context::request_discard`); both passes share the frame's budget.
    frame: u64,
    /// Samples still allowed (None = no limit: outside `TakViewerApp::frame`, e.g. tests that
    /// draw a graph once).
    left: Option<usize>,
    /// What `left` was at the end of the last pass of the frame.
    kept: Option<usize>,
    /// Work that may wait was done in this frame (`spend`).
    some_done: bool,
    /// Work was put off in this frame, and in the frame before.
    put_off: bool,
    put_off_before: bool,
    mesh_promoted: bool,
    active: bool,
    started: Option<std::time::Instant>,
    /// The lane whose finished mesh goes on screen in this frame, and the one that waits longest
    /// for the next (`claim_geometry_publication`).
    turn: Option<LaneId>,
    next: Option<(f64, LaneId)>,
    /// Lanes drawn in this pass, and in the last pass of the frame before.
    lanes: usize,
    lanes_before: usize,
}

/// One lane of one `Drawn`.
type LaneId = (u64, usize);

/// Tells the graphs on screen apart.
struct DrawnId(u64);
impl Default for DrawnId {
    fn default() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        Self(NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
    }
}

thread_local! {
    static WORK: std::cell::Cell<Work> =
        const { std::cell::Cell::new(Work { frame: u64::MAX, left: None, kept: None, some_done: false, put_off: false, put_off_before: false, mesh_promoted: false, active: false, started: None, turn: None, next: None, lanes: 0, lanes_before: 0 }) };
}

/// Start of a pass of the app's frame `frame` (the input time's bits: the same for the passes of
/// one frame): `budget` samples of graph work allowed in the frame (`FRAME_WORK`; None = no
/// limit). Returns whether work was put off in the frame before, i.e. a graph drawn then was not
/// complete yet (`--screenshot` waits for that).
pub fn start_frame(frame: u64, budget: Option<usize>) -> bool {
    WORK.with(|w| {
        let mut work = w.get();
        if work.frame == frame {
            work.left = work.kept;
            work.lanes = 0;
        } else {
            work = Work { frame, left: budget, kept: budget, some_done: false, put_off: false, put_off_before: work.put_off, mesh_promoted: false, active: true, started: Some(std::time::Instant::now()), turn: work.next.map(|(_, lane)| lane), next: None, lanes: 0, lanes_before: work.lanes };
        }
        work.active = true;
        w.set(work);
        work.put_off_before
    })
}

/// End of a pass of the app's frame: no limit outside it (what is left is kept for another pass
/// of the same frame).
pub fn end_frame() {
    WORK.with(|w| {
        let work = w.get();
        w.set(Work { kept: work.left, left: None, active: false, ..work });
    });
}

/// A lane without a curve goes before one that waited this much longer, seconds.
const BLANK_FIRST: f64 = 1.0;

/// May `lane` put its finished mesh on screen in this frame? One lane per application frame, over
/// all views and passes. The turn goes to the lane that waited longest `since` (seconds), one that
/// shows no curve (`blank`) first: in drawing order the last cells would never get one while
/// playback turns pages. The lane was chosen in the frame before, from those refused then; with
/// none waiting the first to ask gets it, within the first 4 ms of the frame. Putting a mesh on
/// screen only swaps pointers, all work is on workers.
fn claim_geometry_publication(lane: LaneId, since: f64, blank: bool) -> bool {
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
fn picture_share() -> f64 {
    let lanes = WORK.with(|cell| { let work = cell.get(); work.lanes.max(work.lanes_before) }).max(1);
    // Two pictures of a lane at most: the one on screen and the next, waiting for its turn.
    (PICTURE_MEMORY / 2 / lanes) as f64
}

/// Time of this application frame, seconds.
fn frame_time() -> f64 {
    WORK.with(|cell| f64::from_bits(cell.get().frame)).max(0.0)
}

fn mark_geometry_published() {
    WORK.with(|cell| {
        let mut work = cell.get();
        if work.active { work.mesh_promoted = true; cell.set(work); }
    });
}

fn mark_geometry_pending() {
    WORK.with(|cell| {
        let mut work = cell.get();
        if work.active { work.put_off = true; cell.set(work); }
    });
}

fn claim_mesh_promotion(created: u64) -> bool {
    WORK.with(|cell| {
        let mut work = cell.get();
        if work.frame == created || work.mesh_promoted { return false; }
        work.mesh_promoted = true;
        cell.set(work);
        true
    })
}

/// May graph work of `cost` samples be done now? `must`: done anyway (counted), for the first
/// marker of a graph. Work that may wait: yes when it fits in what is left of the frame's budget,
/// and the first such work of a frame always (so one marker longer than the budget is still done,
/// one per frame); no = put off to the next frame.
pub fn spend(cost: usize, must: bool) -> bool {
    WORK.with(|w| {
        let mut work = w.get();
        let Some(left) = work.left else { return true };
        let ok = must || cost <= left || !work.some_done;
        if ok {
            work.left = Some(left.saturating_sub(cost));
            work.some_done |= !must;
        } else {
            work.put_off = true;
        }
        w.set(work);
        ok
    })
}
/// Samples `thin` goes through for `lanes` in view `vr` (the cost of thinning them, `spend`).
fn thin_cost(lanes: &[Lane], vr: &ViewRange) -> usize {
    // Counted as a marker's samples, as building its lanes: one lane's (X, Y and Z have the same).
    lanes.first().map_or(0, |l| l.runs.iter().map(|run| in_view(run, vr).len()).sum())
}

/// What `show` worked out for the same lanes, frame range and width, kept by the caller
/// between frames: going through every sample happens once, not every frame, so the work of
/// one frame does not grow with the file length (several graphs can be on screen, one per
/// 3D view). Use a new `Drawn` when the lanes change.
#[derive(Default)]
pub struct Drawn {
    id: DrawnId,
    /// Frames the lanes below cover, and what the running job will.
    reach: Reach,
    pending_reach: Reach,
    /// Per lane, smallest and largest value in view, for this view and `version`.
    bounds: Option<((u64, u64), u64, Vec<(f64, f64)>)>,
    /// Per lane, since when its picture is not the one to show.
    waiting: Vec<Option<f64>>,
    /// Per lane, how often it was painted and what it showed (`Presence`).
    pub(crate) presence: Vec<Presence>,
    /// Device graphs share source runs and thin them on a worker, including zoom/resize.
    background: bool,
    background_rx: Option<(ThinKey, u64, std::sync::mpsc::Receiver<BackgroundPrepared>)>,
    background_generation: u64,
    /// Frame range in view and the number of columns of the lanes below.
    key: Option<ThinKey>,
    lanes: Vec<DrawnLane>,
    /// A second file laid over the view (plan step 9), set by the caller (`set_pair`): its
    /// curves are drawn dashed in the same lanes.
    pair: Option<Pair>,
    /// Its lanes as drawn (`thin`), worked out with `lanes`; empty when it has none.
    pair_lanes: Vec<DrawnLane>,
    /// Tests: what the last `show` painted.
    #[cfg(test)]
    pub drew: Drew,
    #[cfg(test)]
    pub(crate) complete_pass: Option<u64>,
    /// v0.27.0: the other markers of a graph of several (after the one whose lanes are passed to
    /// `show`), each its lanes (X, Y, Z; in the lanes' colours since v0.29.0) (`set_more`).
    /// Empty = one marker.
    more: Vec<Vec<Lane>>,
    /// Their laid-over file's marker of the same name, dashed, in the same order (`set_more_pairs`;
    /// an empty list = that marker has none).
    more_pairs: Vec<Vec<Lane>>,
    third: Vec<Vec<Lane>>,
    /// Both as drawn (`thin`), each marker thinned on its own, a few per frame (`Thinned`).
    more_lanes: Vec<Thinned>,
    more_pair_lanes: Vec<Thinned>,
    third_lanes: Vec<Thinned>,
    marker_slots: Option<[bool; 3]>,
    /// Counts every change of the thinned points (`ShapesKey::version`).
    version: u64,
    /// Per lane, its curves as painted (`LaneShapes`).
    shapes: Vec<Option<LaneShapes>>,
    mesh_rx: Vec<Option<(ShapesKey, std::sync::mpsc::Receiver<LaneShapes>)>>,
    /// Finished, waiting for its turn on screen.
    mesh_ready: Vec<Option<LaneShapes>>,
    decorations: Decorations,
    #[cfg(test)]
    force_immediate_mesh: bool,
    #[cfg(test)]
    force_worker_mesh: bool,
    /// v0.29.0 hover: the graphed markers' names in graph order (`set_names`; a marker graph).
    /// Empty = no hover (force plate and device graphs).
    names: Vec<String>,
    /// `--hover` / `--bench-hover` (agent only): as if the pointer were on this marker's own
    /// curve in the Y lane, `FORCED_HOVER_DX` right of the current-frame line.
    hover_force: Option<usize>,
    /// The curve hovered in the last `show` (a repaint is asked for only when it changes).
    hovered: Option<Curve>,
    /// Place of the marker whose value a pane writes at the current frame (`names` order), and
    /// whether its three axes are three curves of the one lane.
    value_marker: usize,
    axes_in_one_lane: bool,
    /// A device cell: which curve set (0 = the lanes given to `paint`, k = `more[k - 1]`) is the
    /// signal itself. The others are its raw curve and envelopes: no hover, no value.
    signal: Option<usize>,
    /// Per lane, the hovered curve drawn thick (`HoverShapes`).
    hover_shapes: Vec<Option<HoverShapes>>,
    hover_jobs: Vec<Option<HoverJob>>,
}

/// The second file laid over a view, for the graph of the selected marker (plan step 9,
/// "겹쳐 보기"): its marker of the same name is drawn as a dashed line of the lane's color under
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
    /// Comment bands given to `show` (step 6).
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
    maps: Vec<Option<Map>>,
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
    fn add(&mut self, lane: &Drew) {
        self.solid += lane.solid;
        self.dashed += lane.dashed;
        self.dashes += lane.dashes;
        self.colors.push(lane.colors.first().cloned().unwrap_or_default());
        self.dash_colors.push(lane.dash_colors.first().cloned().unwrap_or_default());
    }
}

impl Drawn {
    /// Initial marker / plate graphs share the same per-frame budget as later curves.
    /// The frame budget survives egui sizing passes, so opening several graphs cannot repeat it.
    fn prepare_primary(&mut self, lanes: &[Lane], vr: ViewRange, cols: usize, key: ThinKey) -> bool {
        if self.key == Some(key) && self.lanes.len() == lanes.len() { return true; }
        let cost = |source: &[Lane]| source.iter().map(|lane| lane.runs.iter().map(|run| in_view(run, &vr).len()).sum::<usize>()).sum::<usize>();
        if !spend(cost(lanes) + self.pair.as_ref().map_or(0, |pair| cost(&pair.lanes)), false) { return false; }
        self.lanes = lanes.iter().map(|lane| thin(lane, &vr, cols)).collect();
        self.pair_lanes = self.pair.as_ref().map_or_else(Vec::new, |pair| pair.lanes.iter().map(|lane| thin(lane, &vr, cols)).collect());
        self.key = Some(key);
        self.version += 1;
        true
    }

    /// Not on screen in this frame. Its pictures count in the memory budget; the ones larger than a
    /// lane's share go, and so does what is on its way.
    pub fn rest(&mut self) {
        let kept = self.shapes.iter().flatten().count();
        if kept == 0 && self.mesh_rx.is_empty() && self.mesh_ready.is_empty() { return; }
        WORK.with(|cell| { let mut work = cell.get(); work.lanes += kept; cell.set(work); });
        let share = picture_share();
        for picture in &mut self.shapes {
            if picture.as_ref().is_some_and(|p| p.held.0 as f64 > share) { crate::model::views::drop_later(picture.take()); }
        }
        if self.mesh_ready.iter().any(Option::is_some) { crate::model::views::drop_later(Some(std::mem::take(&mut self.mesh_ready))); }
        if self.mesh_rx.iter().any(Option::is_some) { crate::model::views::drop_later(Some(std::mem::take(&mut self.mesh_rx))); }
        self.waiting.clear();
    }

    /// Tests: bytes of its pictures.
    #[cfg(test)]
    pub(crate) fn held(&self) -> usize { self.shapes.iter().chain(&self.mesh_ready).flatten().map(|p| p.held.0).sum() }

    pub fn background() -> Self { Self { background: true, ..Self::default() } }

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
        crate::model::views::drop_later(Some(std::mem::replace(self, new)));
    }

    fn prepare_background(&mut self, lanes: &[Lane], key: ThinKey, wide: Wide, ctx: &egui::Context) {
        if let Some((pending_key, pending_generation, rx)) = &self.background_rx {
            match rx.try_recv() {
                Ok(prepared) => {
                    let (prepared_key, prepared_generation) = (*pending_key, *pending_generation);
                    self.background_rx = None;
                    // A result for an extent that moved on is still these curves, and newer than what
                    // is on screen: a long pan fills in as it goes. The next job follows below.
                    if prepared_generation == self.background_generation {
                        let retired = (
                            std::mem::replace(&mut self.lanes, prepared.lanes),
                            std::mem::replace(&mut self.pair_lanes, prepared.pair_lanes),
                            std::mem::replace(&mut self.more_lanes, prepared.more_lanes),
                            std::mem::replace(&mut self.more_pair_lanes, prepared.more_pair_lanes),
                            std::mem::replace(&mut self.third_lanes, prepared.third_lanes),
                        );
                        crate::model::views::drop_later(Some(retired));
                        self.key = Some(prepared_key);
                        self.reach = self.pending_reach;
                        self.version += 1;
                    } else { crate::model::views::drop_later(Some(prepared)); }
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.background_rx = None,
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        // While playing, curves for the same scale serve until less than a page of them is left.
        let serves = wide.playing && self.key.is_some_and(|had| same_columns(had, key)) && wide.enough(self.reach, f64::INFINITY);
        if self.key != Some(key) && !serves && self.background_rx.is_none() {
            let (vr, cols) = (wide.range, wide.cols);
            self.pending_reach = (vr.lo, vr.hi);
            // Lane copies share Arc-backed samples. The UI visits curve descriptors only;
            // all sample scanning, including extrema and overlays, happens on this worker.
            let source = lanes.to_vec();
            let sources = (self.pair.clone(), self.more.clone(), self.more_pairs.clone(), self.third.clone());
            let wake = ctx.clone();
            let (tx, rx) = std::sync::mpsc::channel();
            self.background_rx = Some((key, self.background_generation, rx));
            std::thread::spawn(move || {
                let all = |sources: &[Vec<Lane>]| sources.iter().map(|lanes| Thinned {
                    key: Some(key), lanes: lanes.iter().map(|lane| thin(lane, &vr, cols)).collect(),
                }).collect();
                let result = BackgroundPrepared {
                    lanes: source.iter().map(|lane| thin(lane, &vr, cols)).collect(),
                    pair_lanes: sources.0.as_ref().map_or_else(Vec::new, |pair| pair.lanes.iter().map(|lane| thin(lane, &vr, cols)).collect()),
                    more_lanes: all(&sources.1),
                    more_pair_lanes: all(&sources.2),
                    third_lanes: all(&sources.3),
                };
                let _ = tx.send(result);
                wake.request_repaint();
            });
        }
    }

    /// The curves given to this graph changed: whatever was made from the ones before goes, also
    /// what a worker still makes.
    fn invalidate_background_source(&mut self) {
        self.background_generation = self.background_generation.wrapping_add(1);
        self.hovered = None;
        self.bounds = None;
        for list in [&mut self.shapes, &mut self.mesh_ready] {
            if !list.is_empty() { crate::model::views::drop_later(Some(std::mem::take(list))); }
        }
        if !self.mesh_rx.is_empty() { crate::model::views::drop_later(Some(std::mem::take(&mut self.mesh_rx))); }
        if !self.hover_shapes.is_empty() { crate::model::views::drop_later(Some((std::mem::take(&mut self.hover_shapes), std::mem::take(&mut self.hover_jobs)))); }
        self.waiting.clear();
        if self.background {
            self.key = None;
            self.lanes.clear();
            self.pair_lanes.clear();
        }
    }

    pub fn enable_background(&mut self) { self.background = true; self.key = None; }

    pub fn background_pending(&self) -> bool {
        self.background && (self.background_rx.is_some() || self.key.is_none() || self.mesh_rx.iter().any(Option::is_some) || self.mesh_ready.iter().any(Option::is_some))
    }

    /// The second file laid over the view (None = none); what was worked out is done again.
    pub fn set_pair(&mut self, pair: Option<Pair>) {
        self.invalidate_background_source();
        self.pair = pair;
        self.key = None;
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

    /// One more marker's lanes, after those given (`panels::LaneCache` builds them a few per
    /// frame); thinned and drawn from the next `show` on.
    pub fn push_more(&mut self, lanes: Vec<Lane>) {
        self.invalidate_background_source();
        self.more.push(lanes);
        self.more_lanes.push(Thinned::default());
    }

    /// v0.27.0: their laid-over file's lanes (`Drawn::more_pairs`).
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
    /// over a curve). Set by the marker graph's cache (`panels::LaneCache`) only: a graph without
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

    /// Something is not drawn as it will be: a marker's lanes not thinned for the range and
    /// width of the last `show` yet (put off by `spend`).
    #[cfg(test)]
    pub fn pending(&self) -> bool {
        self.more_lanes.iter().chain(&self.more_pair_lanes).any(|t| t.key != self.key)
    }

    #[cfg(test)]
    pub(crate) fn background_state(&self) -> String {
        let job = self.background_rx.as_ref().map(|(key, generation, _)| (key, generation));
        format!("thinning generation={}, job={job:?}, installed={:?}, mesh jobs={}, painted pass={:?}",
            self.background_generation, self.key,
            self.mesh_rx.iter().filter(|job| job.is_some()).count(), self.complete_pass)
    }
}

/// Dashed line of the second file (plan step 9): dash and gap along the line, in points.
const DASH: f32 = 6.0;
const DASH_GAP: f32 = 4.0;
/// Height kept free at the top of the first lane for the legend (`legend`) when the second
/// file's curves are drawn: the curves stay below it.
const LEGEND_H: f32 = 13.0;

/// The dashes of the line through `pts`: pieces `dash` long with `gap` between them, measured
/// along the line (a dash goes on around a corner), each piece a polyline.
fn dashes(pts: &[Pos2], dash: f32, gap: f32) -> Vec<Vec<Pos2>> {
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

/// Legend of the two line styles at the top right of the first lane `lr` (in the strip kept
/// free for it): a short solid line and `1`, a short dashed line and `2`, the numbers of the
/// name tags. A hidden file's part is dim, like its name tag. Shapes and two digits, no hover.
fn legend_rect(lr: Rect, count: usize) -> Rect {
    const SAMPLE: f32 = 18.0;
    let w = 8.0 + count as f32 * (SAMPLE + 4.0 + 7.0) + count.saturating_sub(1) as f32 * 10.0;
    Rect::from_min_size(pos2(lr.right() - w - 4.0, lr.top() + 1.0), vec2(w, LEGEND_H - 2.0))
}

fn legend(painter: &egui::Painter, lr: Rect, shown: [bool; 3], present: [bool; 2]) -> Rect {
    const SAMPLE: f32 = 18.0;
    let font = FontId::proportional(11.0);
    let r = legend_rect(lr, 1 + present.iter().filter(|&&has| has).count());
    painter.rect_filled(r, 2.0, Color32::from_black_alpha(120));
    let y = r.center().y;
    let mut x = r.left() + 4.0;
    for (i, on) in shown.into_iter().enumerate() {
        if i > 0 && !present[i - 1] { continue; }
        let color = if i == 0 { theme::TEXT } else { theme::OVERLAY_COLORS[i - 1] };
        let color = if on { color } else { color.gamma_multiply(0.35) };
        let stroke = Stroke::new(1.4_f32, color);
        let line = [pos2(x, y), pos2(x + SAMPLE, y)];
        if i == 0 {
            painter.line_segment(line, stroke);
        } else {
            for piece in dashes(&line, 5.0, 3.0) {
                painter.add(Shape::line(piece, stroke));
            }
        }
        painter.text(pos2(x + SAMPLE + 4.0, y), Align2::LEFT_CENTER, (i + 1).to_string(), font.clone(), color);
        x += SAMPLE + 4.0 + 7.0 + 10.0;
    }
    r
}

/// Width of one column of `thin`, in points: the lines are drawn 1.4 wide, so two samples
/// closer than this cannot be told apart, and making the triangles of a line is the
/// expensive part of a frame with four graphs on screen.
const COLUMN_W: f32 = 2.0;

/// Thin a lane out for a plot `cols` columns wide: of the samples that fall into one column
/// only the first, the lowest, the highest and the last are kept (in time order), so a spike
/// is never dropped. Share columns across runs to bound the number of points even for dense
/// gaps. Keep each point's original run to avoid joining across gaps.
fn thin(lane: &Lane, vr: &ViewRange, cols: usize) -> DrawnLane {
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
        for p in in_view(run, vr) {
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
    fn between(&self, reach: Reach) -> DrawnLane {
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

/// Gap ranges are sorted and merged. Keep exact marks at ordinary density. For
/// subpixel gaps, draw their covered columns without scanning all of the ranges.
fn nav_gap_spans(gaps: &[(i64, i64)], vr: ViewRange, plot: Rect, mut emit: impl FnMut(f32, f32)) {
    let from = gaps.partition_point(|&(_, end)| (end as f64 + 0.5) < vr.lo);
    let to = gaps.partition_point(|&(start, _)| (start as f64 - 0.5) <= vr.hi);
    let gaps = &gaps[from..to.max(from)];
    let columns = plot.width().ceil().max(1.0) as usize;
    let x = |f: f64| plot.left() + ((f - vr.lo) / (vr.hi - vr.lo)) as f32 * plot.width();
    let left = |start: i64| x((start as f64 - 0.5).max(vr.lo));
    let right = |start, end: i64| x((end as f64 + 0.5).min(vr.hi)).max(left(start) + 1.0);
    if gaps.len() <= columns {
        for &(start, end) in gaps { emit(left(start), right(start, end)); }
        return;
    }
    let mut filled = None;
    for column in 0..columns {
        let pixel = plot.left() + column as f32;
        let i = gaps.partition_point(|&(start, end)| right(start, end) <= pixel);
        if gaps.get(i).is_some_and(|&(start, _)| left(start) < pixel + 1.0) {
            filled.get_or_insert(pixel);
        } else if let Some(start) = filled.take() {
            emit(start, pixel);
        }
    }
    if let Some(start) = filled { emit(start, plot.right()); }
}

/// One lane's curves (`LaneShapes`): the second file's dashed curves first (the marker's, then the
/// other markers'), then the solid ones on top, each in its marker's color, a run of one point as
/// a dot. Also what they are (`Drew`, for tests). The dashes (thousands of little lines with 8
/// markers) are made into triangles here, once, with egui's own tessellator and settings
/// (`tess`, the lane's clip rect). `mesh_single` requests the prior single-marker mesh form;
/// otherwise solid Shape::line points are complete immediately and can be promoted later.
/// `w` / `dot`: line width and one-sample dot radius (`LINE_W`, or `HOVER_W` for a hovered curve).
#[allow(clippy::too_many_arguments)]
fn curve_shapes<'a>(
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

/// Returns a frame to jump to when the user clicked / dragged in the graph. Devices and 3D
/// overlays retain scrubbing; the GRAPH panel opts into `show_select` instead.
/// `cache`: see `Drawn` (None = worked out again every frame). `spans`: Comment bands behind
/// the lanes (`Span`; empty = none, the graph as before step 6).
#[allow(clippy::too_many_arguments)]
pub fn show(
    ui: &mut Ui,
    id: Id,
    lanes: &[Lane],
    first: i64,
    last: i64,
    frame: i64,
    gaps: &[(i64, i64)],
    lane_h: f32,
    look: &Look,
    cache: Option<&mut Drawn>,
    spans: &[Span],
) -> Option<i64> {
    show_one(ui, id, lanes, (first, last), frame, gaps, lane_h, look, cache, spans, None, None)
}

/// GRAPH panel, including its detached window: a click moves the frame; a primary drag
/// starting in the plot beyond 4 pt selects an inclusive edit range. The bottom navigation
/// strip still scrubs. The caller owns the same range as the playback band.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub fn show_select(
    ui: &mut Ui,
    id: Id,
    lanes: &[Lane],
    first: i64,
    last: i64,
    frame: i64,
    gaps: &[(i64, i64)],
    lane_h: f32,
    look: &Look,
    cache: Option<&mut Drawn>,
    spans: &[Span],
    range: &mut Option<(i64, i64)>,
    value_zoom: Option<&mut conveniences::ValueZoom>,
) -> Option<i64> {
    show_one(ui, id, lanes, (first, last), frame, gaps, lane_h, look, cache, spans, Some(range), value_zoom)
}

#[derive(Clone, Copy, Default)]
struct FlagDrag {
    end: bool,
    offset: f32,
}

// Keep labels independently reachable even for a one-frame range at either edge.
fn flags(nav: Rect, small: bool, vr: ViewRange, (a, b): (i64, i64)) -> [(f32, Rect); 2] {
    let start = vr.x(nav, a as f64);
    let end = vr.x(nav, b as f64);
    let text_w = if small { 0.0 } else { 7.0 * a.to_string().len().max(b.to_string().len()) as f32 };
    let width = (8.0 + text_w).min((nav.width() / 2.0 - 0.01).max(0.0));
    let split = ((start + end) * 0.5).clamp(nav.left() + width, nav.right() - width);
    let height = if small { 10.0 } else { nav.height() - 3.0 };
    let label = |left| Rect::from_min_size(pos2(left, nav.top() + 3.0), vec2(width, height));
    [(start, label((start - width / 2.0).clamp(nav.left(), (split - width).max(nav.left())))),
     (end, label((end - width / 2.0).clamp(split, (nav.right() - width).max(split))))]
}

fn paint_flags(painter: &egui::Painter, nav: Rect, small: bool, vr: ViewRange, range: Option<(i64, i64)>) {
    let Some((a, b)) = range.filter(|_| nav.width() >= 2.0) else { return };
    let painter = painter.with_clip_rect(nav);
    let ends = flags(nav, small, vr, (a, b));
    let shade = Rect::from_min_max(pos2(ends[0].0, nav.top()), pos2(ends[1].0, nav.bottom())).intersect(nav);
    if shade.is_positive() {
        painter.rect_filled(shade, 0.0, theme::RANGE.gamma_multiply(0.25));
    }
    for ((x, rect), frame) in ends.into_iter().zip([a, b]) {
        if !(nav.left()..=nav.right()).contains(&x) { continue; }
        let tip = pos2(x, nav.top());
        painter.add(Shape::convex_polygon(vec![tip, rect.right_top(), rect.left_top()], theme::RANGE, Stroke::NONE));
        painter.rect_filled(rect.shrink2(vec2(0.5, 0.0)), 2.0, theme::RANGE);
        if small { continue; }
        painter.text(rect.center(), Align2::CENTER_CENTER, frame.to_string(), FontId::monospace(11.0), Color32::BLACK);
    }
}

fn drag_flag(ui: &Ui, resp: &egui::Response, nav: Rect, small: bool, vr: ViewRange, full: ViewRange, range: &mut Option<(i64, i64)>) -> bool {
    let id = resp.id.with("edit_flag");
    let mut drag = ui.data_mut(|d| d.remove_temp::<FlagDrag>(id));
    let Some((a, b)) = *range else { return false };
    if !ui.is_enabled() || nav.width() < 2.0 || !nav.is_positive() { return false; }
    let (pressed, down, released, origin, pointer) = ui.input(|i| {
        let p = &i.pointer;
        (p.primary_pressed(), p.primary_down(), p.primary_released(), p.press_origin(), p.interact_pos())
    });
    if pressed { drag = None; }
    if let Some(p) = origin.or(pointer).filter(|p| nav.contains(*p)) {
        let ends = flags(nav, small, vr, (a, b));
        let hit = ends.iter().enumerate()
            .filter(|(_, (x, rect))| (nav.left()..=nav.right()).contains(x)
                && (rect.contains(p) || (*x - p.x).abs() <= 4.0))
            .min_by_key(|(_, (x, rect))| {
                let distance = (x - p.x).abs();
                (distance > 4.0, distance as i32, !rect.contains(p))
            });
        if let Some((index, (x, _))) = hit {
            if resp.hovered() { ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal); }
            if pressed && resp.is_pointer_button_down_on() {
                drag = Some(FlagDrag { end: index == 1, offset: p.x - x });
            }
        }
    }
    let Some(drag) = drag.filter(|_| down || released) else { return false };
    if let Some(p) = pointer {
        let f = vr.at(nav, p.x - drag.offset).round().clamp(full.lo.ceil(), full.hi.floor()) as i64;
        *range = Some(if drag.end { (a, f.max(a)) } else { (f.min(b), b) });
    }
    if down { ui.data_mut(|d| d.insert_temp(id, drag)); }
    true
}

// Choose once, so a small wobble never zooms the other axis.
fn time_drag(ui: &Ui, id: Id, origin: Pos2, resp: &egui::Response) -> bool {
    let key = id.with("zoom_time");
    let delta = resp.interact_pointer_pos().unwrap_or(origin) - origin;
    let started = resp.drag_started();
    ui.data_mut(|d| {
        if started {
            d.insert_temp(key, delta.x.abs() > delta.y.abs());
        }
        d.get_temp(key).unwrap_or(delta.x.abs() > delta.y.abs())
    })
}

const RANGE_DRAG_THRESHOLD: f32 = 4.0;

#[derive(Clone, Copy)]
enum RangeDragAxis {
    Any,
    Horizontal,
}

#[derive(Clone, Copy)]
struct RangeDrag {
    origin: Pos2,
    first: i64,
    selecting: bool,
}

/// Track the press ourselves: egui's click/drag threshold is independent of GRAPH's 4 pt
/// rule. Once a drag crosses the threshold it remains a selection even if it returns to
/// the press. Only events between its press and release count; the release owns the final
/// endpoint. Egui does not own a complete press/move/release within one frame, so those
/// unrecognized gestures stay ignored rather than bypassing popup / widget precedence.
#[allow(clippy::too_many_arguments)]
fn select_drag(ui: &mut Ui, resp: &egui::Response, id: Id, plot: Rect, axis: RangeDragAxis, frame_at: impl Fn(f32) -> i64, first: i64, last: i64, range: &mut Option<(i64, i64)>) -> (bool, bool) {
    let id = id.with("range_drag");
    if !ui.is_enabled() {
        ui.data_mut(|data| { data.remove::<RangeDrag>(id); });
        return (false, false);
    }
    let mut drag: Option<RangeDrag> = ui.data(|d| d.get_temp(id));
    // The panel may have been hidden when the button was released. A later pointer move
    // must not resume the abandoned gesture when the panel is shown again.
    if !ui.input(|i| i.pointer.primary_down() || i.pointer.primary_released()) {
        drag = None;
    }
    let owns_press = resp.is_pointer_button_down_on() || resp.clicked_by(egui::PointerButton::Primary) || resp.drag_stopped_by(egui::PointerButton::Primary);
    let mut range_press = drag.is_some();
    let mut selecting = drag.is_some_and(|d| d.selecting);
    let down = ui.input(|i| {
        for event in &i.events {
            match event {
                egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, .. } => {
                    drag = (owns_press && plot.contains(*pos)).then(|| RangeDrag { origin: *pos, first: frame_at(pos.x), selecting: false });
                    range_press |= drag.is_some();
                }
                egui::Event::PointerMoved(pos) | egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, .. } => {
                    if let Some(drag) = &mut drag {
                        let distance = match axis {
                            RangeDragAxis::Any => drag.origin.distance(*pos),
                            RangeDragAxis::Horizontal => (pos.x - drag.origin.x).abs(),
                        };
                        drag.selecting |= distance > RANGE_DRAG_THRESHOLD;
                        selecting |= drag.selecting;
                        if drag.selecting {
                            *range = Some(super::panels::ordered_range(drag.first, frame_at(pos.x), first, last));
                        }
                    }
                    if matches!(event, egui::Event::PointerButton { .. }) { drag = None; }
                }
                _ => {}
            }
        }
        i.pointer.primary_down()
    });
    ui.data_mut(|d| {
        if let Some(drag) = drag.filter(|_| down) {
            d.insert_temp(id, drag);
        } else {
            d.remove::<RangeDrag>(id);
        }
    });
    (range_press, selecting)
}

/// One graph with its own extent. `range`: Some = a GRAPH pane (selects, keeps the frame in view,
/// shows values), None = a floating graph or a device cell (scrubs).
#[allow(clippy::too_many_arguments)]
fn show_one(
    ui: &mut Ui,
    id: Id,
    lanes: &[Lane],
    (first, last): (i64, i64),
    frame: i64,
    gaps: &[(i64, i64)],
    lane_h: f32,
    look: &Look,
    cache: Option<&mut Drawn>,
    spans: &[Span],
    mut range: Option<&mut Option<(i64, i64)>>,
    mut value_zoom: Option<&mut conveniences::ValueZoom>,
) -> Option<i64> {
    let pane = range.is_some();
    let width = ui.available_width();
    let gutter = if pane && width >= GUTTER_MIN_PANE_W { GUTTER_W } else { 0.0 };
    let (rect, _) = ui.allocate_exact_size(vec2(width, lanes.len() as f32 * lane_h + NAV_H), Sense::hover());
    let place = Place::new(rect, lanes.len(), lane_h, gutter, look.pending_plot_height);
    let input = input(ui, id, id, &place, look.keep_out, (first, last), pane.then_some(frame), range.as_deref_mut(), value_zoom.as_deref_mut());
    if pane { follow(ui.ctx(), id, (first, last), frame); }
    paint(ui, &place, &input, cache, &Picture {
        flow: None,
        extent: id, take: (first, last), frame, lanes, gaps, turns: &[], look, spans,
        range: range.map(|range| *range), zoom: value_zoom.as_deref(), value_outside: false,
    });
    input.goto
}

/// What the pointer did in one graph (`input`), for its `paint` in the same pass.
pub(crate) struct Input {
    /// Frame to jump to.
    pub goto: Option<i64>,
    pub resp: egui::Response,
    value_drag_lane: Option<usize>,
}

/// Mouse on one graph: updates the extent, the yellow range and the value zoom, paints nothing.
/// `extent`: key of the time extent, may be shared. `cell`: key of this graph's own drags.
/// `hold`: the current frame, when zooming must not push it out and scrubbing ends at the edges.
#[allow(clippy::too_many_arguments)]
pub(crate) fn input(
    ui: &mut Ui,
    extent: Id,
    cell: Id,
    place: &Place,
    keep_out: Rect,
    (first, last): (i64, i64),
    hold: Option<i64>,
    range: Option<&mut Option<(i64, i64)>>,
    value_zoom: Option<&mut conveniences::ValueZoom>,
) -> Input {
    let full = ViewRange::full(first, last);
    let mut vr = ViewRange::load(ui, extent, full);
    let Place { rect, hit, plot, nav, lane_h, lanes, .. } = *place;
    let [main, below] = around(Rect::from_min_max(pos2(plot.left(), hit.top()), hit.max), keep_out);
    let mut resp = ui.interact(main, cell.with("plot"), Sense::click_and_drag());
    if below.is_positive() {
        resp = resp.union(ui.interact(below, cell.with("plot_below"), Sense::click_and_drag()));
    }
    let f_of = |x: f32, vr: &ViewRange| vr.at(plot, x);

    // Option reserves the press for panning, including its release frame.
    let navigation = super::input::primary_navigation(ui, &resp);
    let mut goto = None;
    let zoom = resp.hover_pos().and_then(|p| {
        let scroll = super::input::zoom_scroll(ui);
        (scroll != 0.0).then_some((p.x, scroll))
    });
    let panning = resp.dragged_by(egui::PointerButton::Middle)
        || (navigation.is_some() && resp.dragged_by(egui::PointerButton::Primary));
    let pan = if panning { resp.drag_delta().x } else { 0.0 };
    let zoom_time = |vr: &mut ViewRange, x: f32, scroll: f32| {
        let before = *vr;
        vr.navigate(full, plot, Some((x, scroll)), 0.0);
        if let Some(frame) = hold { vr.hold(before, frame); }
    };
    if let Some((x, scroll)) = zoom { zoom_time(&mut vr, x, scroll); }
    vr.navigate(full, plot, None, pan);
    let mut value_drag_lane = None;
    let zoom_drag = ui.is_enabled() && resp.dragged_by(egui::PointerButton::Secondary)
        && ui.input(|i| i.modifiers.is_none()) && !crate::app::input::key_focus::keys_blocked(ui.ctx());
    if zoom_drag && place.is_strip() {
        if let Some(origin) = ui.input(|i| i.pointer.press_origin()).filter(|p| nav.contains(*p)) {
            if time_drag(ui, cell, origin, &resp) { zoom_time(&mut vr, origin.x, resp.drag_delta().x * 6.0); }
        }
    } else if let Some(zoom) = value_zoom.filter(|_| zoom_drag) {
        if let Some(origin) = ui.input(|i| i.pointer.press_origin()).filter(|p| plot.contains(*p)) {
            let lane = ((origin.y - plot.top()) / lane_h) as usize;
            if lane < lanes {
                if time_drag(ui, cell, origin, &resp) {
                    zoom_time(&mut vr, origin.x, resp.drag_delta().x * 6.0);
                } else {
                    zoom.drag(lane, resp.drag_delta().y);
                    value_drag_lane = Some(lane);
                }
            }
        }
    }
    let (range_press, selecting) = range.map_or((false, false), |range| {
        if navigation.is_some() {
            ui.data_mut(|data| data.remove::<RangeDrag>(cell.with("range_drag")));
            return (false, false);
        }
        if drag_flag(ui, &resp, nav, place.small_flags, vr, full, range) { return (true, true); }
        // The empty panel still paints its navigation strip at the top. That strip scrubs.
        let input_plot = if lanes == 0 && nav.is_positive() {
            Rect::from_min_max(pos2(plot.left(), rect.bottom()), hit.right_bottom() - vec2(0.0, NAV_H))
        } else { plot };
        select_drag(ui, &resp, cell, input_plot, RangeDragAxis::Any, |x| f_of(x, &vr).round().clamp(first as f64, last as f64) as i64, first, last, range)
    });
    if navigation.is_none() && !selecting && resp.double_clicked() {
        vr = full;
    } else if navigation.is_none() && !selecting && (resp.clicked_by(egui::PointerButton::Primary) || (!range_press && resp.dragged_by(egui::PointerButton::Primary))) {
        if let Some(p) = resp.interact_pointer_pos() {
            goto = Some(scrub(f_of(p.x, &vr), vr, (first, last), hold.is_some()));
        }
    }
    ui.data_mut(|d| d.insert_temp(extent, vr));
    Input { goto, resp, value_drag_lane }
}

/// Frame under a scrubbing pointer. `inside`: stop at the edge of the extent. Beyond it the page
/// would turn on every frame the button is held, and run to the end of the take.
fn scrub(at: f64, vr: ViewRange, (first, last): (i64, i64), inside: bool) -> i64 {
    let frame = at.round().clamp(first as f64, last as f64) as i64;
    let (a, b) = vr.frames();
    if inside && a <= b { frame.clamp(a, b) } else { frame }
}

/// What `paint` draws in a `Place`.
pub(crate) struct Picture<'a> {
    pub extent: Id,
    /// First and last frame of the take.
    pub take: (i64, i64),
    pub frame: i64,
    pub lanes: &'a [Lane],
    pub gaps: &'a [(i64, i64)],
    /// First and last frame of the turns of a walk (COM cell): a gray band behind the curves.
    pub turns: &'a [(i64, i64)],
    pub look: &'a Look,
    pub spans: &'a [Span],
    /// Some = a GRAPH pane, with its yellow range: flags, values at the current frame, gap bar in
    /// the plot. None = a floating graph or device cell: `Look::selection`, gaps in the strip.
    pub range: Option<Option<(i64, i64)>>,
    pub zoom: Option<&'a conveniences::ValueZoom>,
    /// One lane: `paint` returns its value at the current frame instead of writing it, for the
    /// row above the plot.
    pub value_outside: bool,
    /// Some = a GRAPH pane whose curves are prepared beyond the view.
    pub flow: Option<Flow>,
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
struct Wide {
    range: ViewRange,
    cols: usize,
    /// Frames per second now, negative backwards.
    speed: f64,
    playing: bool,
    /// The view inside the take, the ends of the take, and how many frames prepared curves must
    /// hold ahead of the view while playing, else new ones are made.
    view: Reach,
    ends: Reach,
    soon: f64,
}
impl Wide {
    fn exactly(vr: ViewRange, cols: usize) -> Self {
        Self { range: vr, cols, speed: 0.0, playing: false, view: (vr.lo, vr.hi), ends: (vr.lo, vr.hi), soon: 0.0 }
    }
    /// Two seconds on both sides: arrow keys and a pan stay inside, and playback starts with them.
    /// While playing, a page and 4 s ahead, made again when less than a page and 2.5 s of it is
    /// left. A lane's picture then lasts while 48 lanes (16 cells of X, Y, Z) have their turns, one
    /// per frame of the app, twice over: once until it is shown, once until the next replaces it.
    fn new(vr: ViewRange, cols: usize, flow: Flow, take: (i64, i64)) -> Self {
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
    fn enough(&self, reach: Reach, spare: f64) -> bool {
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
fn covered(reach: Reach, vr: &ViewRange, take: (i64, i64)) -> f64 {
    let (lo, hi) = (vr.lo.max(take.0 as f64), vr.hi.min(take.1 as f64));
    if hi <= lo { return 1.0; }
    ((reach.1.min(hi) - reach.0.max(lo)) / (hi - lo)).clamp(0.0, 1.0)
}

/// Texts with their colors, left to right.
pub(crate) type Parts = Vec<(String, Color32)>;

/// Paint one graph with the extent as `input` and `follow` left it.
pub(crate) fn paint(ui: &mut Ui, place: &Place, input: &Input, cache: Option<&mut Drawn>, picture: &Picture) -> Parts {
    let &Picture { extent, take: (first, last), frame, lanes, gaps, turns, look, spans, range, zoom: value_zoom, value_outside, flow } = picture;
    let vr = ViewRange::load(ui, extent, ViewRange::full(first, last));
    let &Place { rect, plot, nav, gutter, lane_h, .. } = place;
    let &Input { ref resp, value_drag_lane, .. } = input;
    let x_of = |f: f64, vr: &ViewRange| vr.x(plot, f);

    // egui can measure a newly opened graph in a pass whose paint output is discarded.
    // Keep its allocation, interaction state and legend's key boundary, but do not build
    // thinned curves, meshes, text or decorations that the retained pass may replace.
    if ui.is_sizing_pass() || !ui.is_visible() || ui.ctx().will_discard() {
        let with_legend = cache.as_ref().is_some_and(|drawn|
            drawn.pair.as_ref().is_some_and(|pair| !pair.lanes.is_empty())
                || drawn.more_pairs.iter().chain(&drawn.third).any(|lanes| !lanes.is_empty()));
        if with_legend && !lanes.is_empty() {
            let rect = legend_rect(Rect::from_min_size(plot.min, vec2(plot.width(), lane_h)), 3);
            crate::app::input::key_focus::region(ui, rect, crate::app::input::key_focus::Target::Blocked);
        }
        return Parts::new();
    }

    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, look.bg);
    for &(start, end) in turns {
        if let Some((left, right)) = span_x(&Span { start, end, picked: false }, vr.lo, vr.hi, plot.left(), plot.width()) {
            painter.with_clip_rect(plot).rect_filled(Rect::from_x_y_ranges(left..=right, plot.y_range()), 0.0, TURN_FILL);
        }
    }
    paint_spans(&painter, plot, vr.lo, vr.hi, spans);
    paint_selection(&painter, plot, vr.lo, vr.hi, range.unwrap_or(look.selection));

    let cols = (plot.width() / COLUMN_W).round().max(25.0) as usize;
    let key = (vr.lo.to_bits(), vr.hi.to_bits(), cols);
    let mut fresh = Drawn::default();
    let drawn = cache.unwrap_or(&mut fresh);
    drawn.decorations.begin(ui);
    WORK.with(|cell| { let mut work = cell.get(); work.lanes += lanes.len(); cell.set(work); });
    let wide = flow.map_or(Wide::exactly(vr, cols), |flow| Wide::new(vr, cols, flow, (first, last)));
    if !drawn.background { drawn.reach = (vr.lo, vr.hi); }
    if drawn.background {
        drawn.prepare_background(lanes, key, wide, ui.ctx());
    } else if !drawn.prepare_primary(lanes, vr, cols, key) {
        ui.ctx().request_repaint();
    }
    // v0.27.0: the other markers of a graph of several, and their dashed lanes, as far as the
    // frame's work allows (`spend`), each marker with its dashed lanes; the others in the next
    // frames (drawn as thinned before, or not yet).
    if !drawn.background {
        let mut put_off = false;
        for k in 0..drawn.more_lanes.len().max(drawn.more_pair_lanes.len()) {
            for (all, thinned) in [(&drawn.more, &mut drawn.more_lanes), (&drawn.more_pairs, &mut drawn.more_pair_lanes)] {
                let (Some(m), Some(t)) = (all.get(k), thinned.get_mut(k)) else { continue };
                if t.key != Some(key) && !put_off {
                    if spend(thin_cost(m, &vr), false) {
                        *t = Thinned { key: Some(key), lanes: m.iter().map(|l| thin(l, &vr, cols)).collect() };
                        drawn.version += 1;
                    } else {
                        put_off = true;
                    }
                }
            }
        }
    }
    // Plan step 9: the second file's dashed lines, and which files are shown.
    let shown = drawn.marker_slots.unwrap_or_else(|| {
        let [a, b] = drawn.pair.as_ref().map_or([true, false], |p| p.shown);
        [a, b, false]
    });
    let [show_first, show_second, show_third] = shown;
    let present = [
        !drawn.pair_lanes.is_empty() || drawn.more_pair_lanes.iter().any(|m| !m.lanes.is_empty()),
        drawn.third_lanes.iter().any(|m| !m.lanes.is_empty()),
    ];
    let with_legend = present[0] || present[1];
    #[cfg(test)]
    let mut drew = Drew { legend: with_legend, bands: spans.len(), ..Drew::default() };
    drawn.shapes.resize_with(lanes.len(), || None);
    drawn.hover_shapes.resize_with(lanes.len(), || None);
    drawn.hover_jobs.resize_with(lanes.len(), || None);
    let (pixels_per_point, options) = (ui.ctx().pixels_per_point(), ui.ctx().tessellation_options(|o| *o));
    let decoration_geometry = |rect| DecorationGeometry {
        rect, clip: painter.clip_rect(), plot_x: (plot.left(), plot.width()),
        frames: (vr.lo.to_bits(), vr.hi.to_bits()), pixels_per_point, options,
    };

    // Each lane's place, its value range and where its frames and values are on screen (`Map`),
    // worked out before painting: the hover (v0.29.0) needs them first.
    let lane_rect = |li: usize| place.lane(li);
    let view = (vr.lo.to_bits(), vr.hi.to_bits());
    if !drawn.bounds.as_ref().is_some_and(|(at, version, all)| (*at, *version, all.len()) == (view, drawn.version, drawn.lanes.len())) {
        let all = (0..drawn.lanes.len()).map(|li| lane_range(drawn, li, &vr)).collect();
        drawn.bounds = Some((view, drawn.version, all));
    }
    let bounds = &drawn.bounds.as_ref().unwrap().2;
    let ranges: Vec<(f64, f64)> = (0..lanes.len().min(drawn.lanes.len())).map(|li| {
        let bounds = bounds[li];
        value_zoom.map_or(bounds, |zoom| zoom.bounds(li, bounds))
    }).collect();
    let maps: Vec<Option<Map>> = ranges
        .iter()
        .enumerate()
        .map(|(li, &(lo, hi))| {
            let lr = lane_rect(li);
            let keep = if li == 0 && with_legend { LEGEND_H.min(lr.height() * 0.3) } else { 0.0 };
            // Playing through a gap: the curve behind it is prepared on the scale of what comes.
            let (lo, hi) = if !lo.is_finite() && wide.playing && drawn.background { (drawn.lanes[li].lo, drawn.lanes[li].hi) } else { (lo, hi) };
            let pad = ((hi - lo) * 0.08).max(1e-6);
            lo.is_finite().then_some(Map { left: plot.left(), width: plot.width(), lo: vr.lo, hi: vr.hi, bottom: lr.bottom(), span: lr.height() - 6.0 - keep, ylo: lo - pad, yhi: hi + pad })
        })
        .collect();

    // v0.29.0: the curve under the mouse, in a marker graph (it has the markers' names). Only the
    // pointer's place: no click or drag is taken, and none while a mouse button is down or
    // something is being dragged (scrubbing, the floating graph moved or resized).
    let pointer = if drawn.names.is_empty() {
        None
    } else if let Some(k) = drawn.hover_force {
        forced_pointer(drawn, &maps, k, frame, plot)
    } else if ui.input(|i| i.pointer.any_down()) || ui.ctx().dragged_id().is_some() {
        None
    } else {
        resp.hover_pos()
    };
    let hovered = pointer.and_then(|p| {
        let hit_lanes: Vec<HitLane> = maps
            .iter()
            .enumerate()
            .filter_map(|(li, m)| {
                let rect = lane_rect(li);
                // Only the lane under the pointer is looked into (a few curves, not every lane).
                let curves = if rect.contains(p) { curves_in(drawn, li, shown) } else { Vec::new() };
                Some(HitLane { rect, map: (*m)?, curves })
            })
            .collect();
        // A forced hover is of its marker even where another curve lies on the same spot (a
        // real pointer there would get the earlier marker).
        drawn.hover_force.map(|k| Curve { marker: k, file_slot: 0 }).or_else(|| hit(&hit_lanes, p))
    });
    // A repaint only when what is hovered changes (the mouse moving repaints anyway).
    if hovered != drawn.hovered {
        drawn.hovered = hovered;
        ui.ctx().request_repaint();
    }

    for (li, (lane, thinned)) in lanes.iter().zip(&drawn.lanes).enumerate() {
        let lr = lane_rect(li);
        let second_color = |default| if drawn.marker_slots.is_some() { theme::OVERLAY_COLORS[0] } else { default };
        let dashed_curves = || {
            let second = drawn.pair_lanes.get(li).map(|d| (d, second_color(lane.color))).into_iter()
                .chain(drawn.more_pair_lanes.iter().zip(&drawn.more).filter_map(|(p, m)| {
                    Some((p.lanes.get(li)?, second_color(m.get(li)?.color)))
                })).filter(|_| show_second);
            let third = drawn.third_lanes.iter().filter_map(|t| t.lanes.get(li))
                .map(|lane| (lane, theme::OVERLAY_COLORS[1])).filter(|_| show_third);
            second.chain(third)
        };
        let (lo, hi) = ranges[li];
        // The signal's color, not that of the faint raw curve under it.
        let letter_color = drawn.signal.and_then(|k| curve_color(drawn, lanes, k, li)).unwrap_or(lane.color);
        drawn.decorations.paint_lane(&painter, LaneDecorationKey {
            geometry: decoration_geometry(lr), index: li, lane_h,
            range: (lo.to_bits(), hi.to_bits()), values: look.values && (range.is_none() || gutter > 0.0),
            tag_w: look.tag_w, watermark: look.watermark, gutter, color: letter_color,
        }, lane);
        #[cfg(test)]
        drew.ranges.push((lo, hi));
        let Some(map) = maps[li] else {
            // Nothing in view and none coming: a picture still on its way is not waited for.
            crate::model::views::drop_later(drawn.mesh_rx.get_mut(li).and_then(Option::take));
            crate::model::views::drop_later(drawn.mesh_ready.get_mut(li).and_then(Option::take));
            if let Some(waiting) = drawn.waiting.get_mut(li) { *waiting = None; }
            #[cfg(test)]
            drew.add(&Drew::default());
            continue;
        };
        let (ylo, yhi) = (map.ylo, map.yhi);
        let keep = if li == 0 && with_legend { LEGEND_H.min(lr.height() * 0.3) } else { 0.0 };
        let lane_painter = painter.with_clip_rect(lr);
        // Tint before tessellation can round AA colours differently from tinting an existing
        // mesh. Such painters retain the prior immediate single-marker mesh representation.
        let untinted = ui.is_enabled() && lane_painter.opacity() == 1.0;
        let immediate_mesh = !untinted;
        #[cfg(test)] let immediate_mesh = immediate_mesh || drawn.force_immediate_mesh;
        let shapes_key = ShapesKey {
            data: drawn.background_generation,
            version: drawn.version,
            lane: lr,
            x: (vr.lo, vr.hi),
            y: (ylo, yhi, keep),
            shown,
            clip: lane_painter.clip_rect(),
            pixels_per_point,
            options,
            untinted,
        };
        // During a value drag, keep one mesh request for this time extent and lane layout.
        // Each pointer step transforms the prepared picture instead of replacing its job.
        let mut mesh_key = shapes_key.clone();
        if value_drag_lane == Some(li) {
            let pending = drawn.mesh_rx.get(li).and_then(Option::as_ref).map(|(key, _)| key);
            let prepared = drawn.shapes[li].as_ref().map(|shapes| &shapes.key);
            if let Some(key) = pending.into_iter().chain(prepared).find(|key| key.same_except_value(&shapes_key)) {
                mesh_key.y = key.y;
            }
        }
        let worker_mesh = untinted && !cfg!(test);
        #[cfg(test)] let worker_mesh = worker_mesh || (untinted && drawn.force_worker_mesh);
        if drawn.mesh_rx.len() <= li { drawn.mesh_rx.resize_with(li + 1, || None); }
        if drawn.mesh_ready.len() <= li { drawn.mesh_ready.resize_with(li + 1, || None); }
        if worker_mesh {
            // The picture on screen will do: exact, or while playing only slid along the time axis
            // with enough of it left ahead.
            let serves = |m: &LaneShapes| m.key == mesh_key || (wide.playing && m.key.same_scale(&mesh_key) && wide.enough(m.reach, m.spare));
            let cover = |reach| covered(reach, &vr, (first, last));
            let had = drawn.shapes[li].as_ref().filter(|m| m.key == mesh_key || m.key.same_except_axes(&mesh_key)).map_or(0.0, |m| cover(m.reach));
            let done = drawn.shapes[li].as_ref().is_some_and(serves);
            drawn.waiting.resize(drawn.waiting.len().max(li + 1), None);
            if done { drawn.waiting[li] = None; } else { drawn.waiting[li].get_or_insert_with(frame_time); }
            // A picture on its way for other axes only is newer than the one on screen: keep it, so
            // a long pan or zoom fills in as it goes. The exact one is asked for after it.
            if drawn.mesh_rx[li].as_ref().is_some_and(|(key, _)| *key != mesh_key && (done || !key.same_except_axes(&mesh_key))) {
                let _span = crate::platform::bench_timing::span("graph.discard_worker_mesh");
                crate::model::views::drop_later(drawn.mesh_rx[li].take());
            }
            if let Some((_, rx)) = &drawn.mesh_rx[li] {
                match rx.try_recv() {
                    Ok(ready) => { drawn.mesh_ready[li] = Some(ready); drawn.mesh_rx[li] = None; }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => drawn.mesh_rx[li] = None,
                    Err(std::sync::mpsc::TryRecvError::Empty) => {}
                }
            }
            // Finished, but not newer than what is shown, or for other curves.
            if drawn.mesh_ready[li].as_ref().is_some_and(|m| m.key != mesh_key && (done || !m.key.same_except_axes(&mesh_key) || cover(m.reach) < had)) {
                crate::model::views::drop_later(drawn.mesh_ready[li].take());
            }
            if drawn.mesh_ready[li].is_some() && claim_geometry_publication((drawn.id.0, li), drawn.waiting[li].unwrap_or_default(), had < 0.5) {
                mark_geometry_published();
                let _timing = crate::platform::bench_timing::span("graph.install_worker_mesh");
                crate::model::views::drop_later(std::mem::replace(&mut drawn.shapes[li], drawn.mesh_ready[li].take()));
                // Its turn is over, also when the view has moved on since: the wait starts again.
                drawn.waiting[li] = None;
            }
            // Newer curves are on their way and this picture still covers the view: one job, not two.
            let soon = drawn.background_rx.is_some() && had >= 1.0;
            if !drawn.shapes[li].as_ref().is_some_and(serves) && drawn.mesh_rx[li].is_none() && drawn.mesh_ready[li].is_none() && !soon {
                let _span = crate::platform::bench_timing::span("graph.queue_worker_mesh");
                let dashed: Vec<_> = dashed_curves().map(|(lane, color)| (lane.clone(), color)).collect();
                let solid: Vec<_> = std::iter::once((thinned.clone(),lane.color))
                    .chain(drawn.more_lanes.iter().zip(&drawn.more).filter_map(|(p,m)| Some((p.lanes.get(li)?.clone(),m.get(li)?.color))))
                    .filter(|_|show_first).collect();
                let key = mesh_key.clone();
                let reach = drawn.reach;
                let (speed, share, key_x) = (wide.speed, picture_share(), key.x);
                let map = Map { ylo: key.y.0, yhi: key.y.1, ..map };
                let (tx,rx) = std::sync::mpsc::channel();
                let wake = ui.ctx().clone();
                drawn.mesh_rx[li] = Some((key.clone(),rx));
                crate::platform::work_queue::geometry(move || {
                    // Curves beyond the view are wanted here.
                    let options = egui::epaint::TessellationOptions { coarse_tessellation_culling: key.options.coarse_tessellation_culling && reach == key.x, ..key.options };
                    let mut tess = egui::epaint::Tessellator::new(key.pixels_per_point,options,[1,1],vec![]);
                    tess.set_clip_rect(key.clip);
                    let (mut reach, mut spare, mut dashed, mut solid) = (reach, f64::INFINITY, dashed, solid);
                    if reach != key.x {
                        let curves: Vec<_> = dashed.iter().map(|(d, _)| (d, true)).chain(solid.iter().map(|(d, _)| (d, false))).collect();
                        let fits = affordable(&curves, &map, key.x, reach, speed, share);
                        if fits != reach {
                            for (curve, _) in dashed.iter_mut().chain(&mut solid) { *curve = curve.between(fits); }
                            spare = 0.7 * if speed < 0.0 { key.x.0 - fits.0 } else { fits.1 - key.x.1 };
                            reach = fits;
                        }
                    }
                    let (shapes,_drew) = curve_shapes(&mut tess, dashed.iter().map(|(d,c)|(d,*c)),solid.iter().map(|(d,c)|(d,*c)), |f|map.x(f), |v|map.y(v),LINE_W,DOT_R,true);
                    let mut ready = LaneShapes {key,reach,spare,held:Default::default(),shapes:std::sync::Arc::new(shapes),ends:Default::default(),stream:None,promote_after:None, #[cfg(test)] drew:_drew};
                    ready.promote();
                    let bytes = shape_bytes(&ready.shapes);
                    let copies = reach == key_x || (bytes * PICTURE_COPIES) as f64 <= share;
                    ready.tile(if copies { 8.0 } else { f32::INFINITY });
                    ready.held = Held::new(if copies { bytes * PICTURE_COPIES } else { bytes });
                    if copies { ready.stream(); }
                    let _ = tx.send(ready); wake.request_repaint();
                });
            }
            if drawn.mesh_rx[li].is_some() || drawn.mesh_ready[li].is_some() {
                mark_geometry_pending();
                ui.ctx().request_repaint();
            }
        }
        if !worker_mesh && drawn.shapes[li].as_ref().map(|m| &m.key) != Some(&mesh_key) {
            // The second file's curves first, dashed, so the first file's solid lines are on
            // top: the (first) marker's, then the other markers' of a graph of several
            // (v0.27.0), all in the lane's color (v0.29.0; v0.27.0 had a color per marker).
            let dashed = dashed_curves();
            let more_solid = drawn.more_lanes.iter().zip(&drawn.more).filter_map(|(t, m)| Some((t.lanes.get(li)?, m.get(li)?.color)));
            let solid = std::iter::once((thinned, lane.color)).chain(more_solid).filter(|_| show_first);
            // The dashes' triangles as egui makes them for this lane (`curve_shapes`).
            let mut tess = egui::epaint::Tessellator::new(pixels_per_point, options, [1, 1], vec![]);
            tess.set_clip_rect(shapes_key.clip);
            let mesh_map = Map { ylo: mesh_key.y.0, yhi: mesh_key.y.1, ..map };
            let (shapes, _lane_drew) = curve_shapes(&mut tess, dashed, solid, |f| x_of(f, &vr), |v| mesh_map.y(v), LINE_W, DOT_R, immediate_mesh);
            let promote_after = (!immediate_mesh
                && shapes.iter().any(|shape| matches!(shape, Shape::Path(_))))
                .then(|| WORK.with(|work| work.get().frame));
            drawn.shapes[li] = Some(LaneShapes {
                key: mesh_key,
                reach: drawn.reach,
                spare: f64::INFINITY,
                held: Default::default(),
                shapes: std::sync::Arc::new(shapes),
                ends: Default::default(),
                stream: None,
                promote_after,
                #[cfg(test)]
                drew: _lane_drew,
            });
            #[cfg(test)]
            {
                drew.remade += 1;
            }
        }
        if let Some(cached) = drawn.shapes[li].as_mut() {
            if let Some(created) = cached.promote_after {
                if immediate_mesh || claim_mesh_promotion(created) { cached.promote(); }
                else { ui.ctx().request_repaint(); }
            }
        }
        // A gap has no curve to miss.
        if ranges[li].0.is_finite() {
            if drawn.presence.len() <= li { drawn.presence.resize(li + 1, Presence::default()); }
            let seen = &mut drawn.presence[li];
            match drawn.shapes[li].as_ref().filter(|m| m.key.same_except_axes(&shapes_key)).map(|m| (m.key == shapes_key, covered(m.reach, &vr, (first, last)))) {
                Some((true, _)) => seen.exact += 1,
                Some((_, share)) if share >= 0.99 => seen.moved += 1,
                Some((_, share)) if share > 0.0 => seen.part += 1,
                _ => seen.none += 1,
            }
        }
        if let Some(m) = &mut drawn.shapes[li] {
            let remap = m.key.remap(&shapes_key);
            let _preview = remap.map(|_| crate::platform::bench_timing::span(if m.key.same_except_value(&shapes_key) {
                "graph.preview_value_zoom"
            } else { "graph.curve_extent_pending" }));
            let mut span=crate::platform::bench_timing::span("graph.publish_shapes");
            span.counts(||(m.shapes.iter().map(|s|if let Shape::Path(p)=s{p.points.len()}else{0}).sum(),m.shapes.iter().map(|s|if let Shape::Mesh(m)=s{m.vertices.len()}else{0}).sum()));
            m.paint(&lane_painter, remap);
            #[cfg(test)]
            drew.add(&m.drew);
        }
        // One hover job per lane. A late result for a changed pointer or zoom is discarded.
        let Some(c) = hovered else { continue };
        let matches = |h: &HoverShapes| h.curve == c && h.lane.key == shapes_key;
        if let Some(job) = &drawn.hover_jobs[li] {
            match job.result.try_recv() {
                Ok(ready) => {
                    if job.curve == c && job.key == shapes_key {
                        crate::model::views::drop_later(drawn.hover_shapes[li].replace(ready));
                    } else { crate::model::views::drop_later(Some(ready)); }
                    drawn.hover_jobs[li] = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => drawn.hover_jobs[li] = None,
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        if drawn.hover_jobs[li].is_none() && !drawn.hover_shapes[li].as_ref().is_some_and(matches) {
            let data = curves_in(drawn, li, shown).into_iter().find(|(x, _)| *x == c).and_then(|(_, d)| {
                let color = if drawn.marker_slots.is_some() && c.file_slot > 0 { theme::OVERLAY_COLORS[c.file_slot - 1] }
                    else { curve_color(drawn, lanes, c.marker, li)? };
                Some((d.clone(), theme::lerp(color, Color32::WHITE, HOVER_LIGHTEN)))
            });
            #[cfg(test)]
            {
                drew.hover_made += 1;
            }
            if let Some((data, light)) = data {
                let key = shapes_key.clone();
                if cfg!(test) {
                    drawn.hover_shapes[li] = Some(build_hover(key, c, &data, light, map));
                } else {
                    let (tx, result) = std::sync::mpsc::channel();
                    let wake = ui.ctx().clone();
                    drawn.hover_jobs[li] = Some(HoverJob { key: key.clone(), curve: c, result });
                    crate::platform::work_queue::geometry(move || {
                        let mut ready = build_hover(key, c, &data, light, map);
                        ready.lane.promote();
                        ready.lane.stream();
                        let _ = tx.send(ready);
                        wake.request_repaint();
                    });
                }
            }
        }
        if let Some(h) = drawn.hover_shapes[li].as_mut().filter(|h| matches(h)) {
            h.lane.paint(&lane_painter, None);
            #[cfg(test)]
            {
                drew.hover_lanes += 1;
            }
        }
    }

    // Frame bar with gap marks and tick labels. A pane marks gaps in the plot instead:
    // there the flags do not cover them.
    if nav.is_positive() {
        paint_nav_ground(&painter, place, &mut drawn.decorations, decoration_geometry(nav), look.nav_bg, false);
    }
    let gap_y = if range.is_none() { (nav.top() + 2.0)..=(nav.bottom() - 2.0) }
        else { (plot.bottom() - GAP_BAR_H).max(plot.top())..=plot.bottom() };
    nav_gap_spans(gaps, vr, plot, |left, right| {
        painter.rect_filled(Rect::from_x_y_ranges(left..=right, gap_y.clone()), 0.0, theme::NAV_GAP);
    });
    if nav.is_positive() {
        paint_nav_ticks(&painter, place, &drawn.decorations, vr, range.flatten());
    }
    let cx = x_of(frame as f64, &vr);
    if cx >= plot.left() && cx <= plot.right() {
        painter.line_segment([pos2(cx, rect.top()), pos2(cx, nav.top())], Stroke::new(1.0_f32, theme::GRAPH_CURSOR));
    }
    let mut outside = Parts::new();
    if range.is_some() {
        for (li, lane) in lanes.iter().enumerate() {
            let digits = ranges.get(li).map_or(1, |&range| decimals(range));
            let top = if li == 0 && with_legend { LEGEND_H } else { 0.0 };
            let row = Rect::from_min_max(lane_rect(li).min + vec2(0.0, top), lane_rect(li).max);
            let parts = values_at(drawn, lanes, li, frame, digits, lane.unit, show_first);
            if value_outside && lanes.len() == 1 {
                #[cfg(test)]
                drew.values.push(parts.iter().map(|(text, _)| text.clone()).collect());
                outside = parts;
                continue;
            }
            let _parts = paint_values(&painter.with_clip_rect(row), row, look.bg, &parts);
            #[cfg(test)]
            drew.values.push(_parts);
        }
    }
    // Plan step 9: which line is which file, over everything (only with the dashed curves).
    if with_legend && !lanes.is_empty() {
        let legend_rect = legend(&painter, Rect::from_min_size(plot.min, vec2(plot.width(), lane_h)), shown, present);
        crate::app::input::key_focus::region(ui, legend_rect, crate::app::input::key_focus::Target::Blocked);
    }
    // v0.29.0: the hovered marker's name next to the pointer, plain small text (no box: the
    // user's edit of mockup ①), `· 2` for the laid-over file's curve; inside the lanes.
    if let (Some(c), Some(p)) = (hovered, pointer) {
        if let Some(name) = drawn.names.get(if drawn.signal.is_some() { 0 } else { c.marker }) {
            let name = if c.file_slot > 0 { format!("{name} · {}", c.file_slot + 1) } else { name.clone() };
            // Value and frame of the sample under the pointer.
            let value = (0..lanes.len()).find(|&li| lane_rect(li).contains(p)).and_then(|li| {
                let (_, curve) = curves_in(drawn, li, shown).into_iter().find(|(x, _)| *x == c)?;
                let [frame, value] = hover_sample(curve, p, &maps[li]?)?;
                Some(format!("  {} · {frame:.0}", value_text(value, decimals(ranges[li]), lanes[li].unit)))
            }).unwrap_or_default();
            let galley = painter.layout_no_wrap(format!("{name}{value}"), FontId::proportional(HOVER_FONT), theme::HUD_TEXT);
            let at = hover_text_at(p, galley.size(), plot);
            #[cfg(test)]
            {
                drew.hover_text = Some((name, Rect::from_min_size(at, galley.size())));
                drew.hover_value = value;
            }
            painter.galley(at, galley, theme::HUD_TEXT);
        }
    }
    #[cfg(test)]
    {
        drew.hovered = hovered;
        drew.maps = maps;
        drawn.drew = drew;
        drawn.complete_pass = (!lanes.is_empty() && drawn.key == Some(key)
            && !drawn.pending() && drawn.background_rx.is_none()
            && drawn.mesh_rx.iter().all(Option::is_none) && drawn.mesh_ready.iter().all(Option::is_none))
            .then(|| ui.ctx().cumulative_pass_nr());
    }
    outside
}

fn paint_nav_ground(painter: &egui::Painter, place: &Place, decorations: &mut Decorations, geometry: DecorationGeometry, bg: Color32, inset_first: bool) {
    let Place { rect, nav, gutter, .. } = *place;
    decorations.prepare_nav(painter, NavDecorationKey { geometry, bg, whole_labels: gutter > 0.0 || place.is_strip(), inset_first });
    painter.add(decorations.nav.as_ref().unwrap().background.clone());
    if gutter > 0.0 {
        painter.rect_filled(Rect::from_min_max(pos2(rect.left(), nav.top()), nav.left_bottom()), 0.0, bg);
    }
}

fn paint_nav_ticks(painter: &egui::Painter, place: &Place, decorations: &Decorations, vr: ViewRange, range: Option<(i64, i64)>) {
    let Place { nav, small_flags, .. } = *place;
    // No half-covered frame number beside a flag.
    let flagged = range.filter(|_| nav.width() >= 2.0).map(|range| flags(nav, small_flags, vr, range));
    let covered = |shape: &Shape| matches!(shape, Shape::Text(_)) && flagged.iter().flatten().any(|&(x, flag)|
        (nav.left()..=nav.right()).contains(&x) && shape.visual_bounding_rect().intersects(flag));
    painter.extend(decorations.nav.as_ref().unwrap().ticks.iter().filter(|shape| !covered(shape)).cloned());
    paint_flags(painter, nav, small_flags, vr, range);
}

/// The grid's frame strip. Rebuild its texts only when they change.
#[derive(Default)]
pub(crate) struct Strip(Decorations);

impl Strip {
    pub(crate) fn paint(&mut self, ui: &Ui, place: &Place, extent: Id, (first, last): (i64, i64), range: Option<(i64, i64)>, cursor: Option<i64>) {
        if ui.is_sizing_pass() || !ui.is_visible() || ui.ctx().will_discard() || !place.nav.is_positive() { return; }
        let vr = ViewRange::load(ui, extent, ViewRange::full(first, last));
        let painter = ui.painter_at(place.rect);
        self.0.begin(ui);
        let geometry = DecorationGeometry {
            rect: place.nav, clip: painter.clip_rect(), plot_x: (place.nav.left(), place.nav.width()),
            frames: (vr.lo.to_bits(), vr.hi.to_bits()), pixels_per_point: ui.ctx().pixels_per_point(),
            options: ui.ctx().tessellation_options(|o| *o),
        };
        paint_nav_ground(&painter, place, &mut self.0, geometry, theme::NAV_BG, cursor.is_some());
        // In a multi-column grid the cell playheads no longer line up with the strip.
        if let Some(frame) = cursor.filter(|&f| vr.has(f)) {
            let x = vr.x(place.nav, frame as f64);
            painter.vline(x, place.nav.y_range(), Stroke::new(1.0_f32, theme::GRAPH_CURSOR));
        }
        paint_nav_ticks(&painter, place, &self.0, vr, range);
    }
}

/// Texts of lane `li` at the current frame, left to right: the picked marker's recorded value, `—`
/// in a gap. Its name goes first when there are several markers. Combined: three values, each
/// with its axis letter and in its color.
fn values_at(drawn: &Drawn, lanes: &[Lane], li: usize, frame: i64, digits: usize, unit: &str, own_shown: bool) -> Vec<(String, Color32)> {
    let lane = |curve: usize| if curve == 0 { lanes.get(li) } else { drawn.more.get(curve - 1)?.get(li) };
    let value = |curve: usize, unit: &str| Some(match sample_at(&lane(curve)?.runs, frame) {
        Some(value) => value_text(value, digits, unit),
        None => "—".to_owned(),
    });
    let per_marker = if drawn.axes_in_one_lane { 3 } else { 1 };
    let first = drawn.signal.unwrap_or(drawn.value_marker * per_marker);
    let mut parts = Vec::new();
    if drawn.axes_in_one_lane {
        // The letters also tell which color is which axis, so they stay for a hidden file.
        for (k, axis) in ["X", "Y", "Z"].into_iter().enumerate() {
            let Some(color) = lane(first + k).map(|lane| lane.color) else { continue };
            let value = value(first + k, "").filter(|_| own_shown).unwrap_or_default();
            parts.push((format!("{axis} {value}").trim_end().to_owned(), color));
        }
        if own_shown { parts.push((unit.to_owned(), theme::TEXT)); }
    } else if own_shown {
        parts.extend(value(first, unit).map(|text| (text, theme::TEXT)));
    }
    if own_shown && !parts.is_empty() && drawn.names.len() > per_marker {
        if let Some(name) = drawn.names.get(first) { parts.insert(0, (name.clone(), theme::TEXT_DIM)); }
    }
    parts
}

const VALUE_GAP: f32 = 7.0;

fn value_galleys(painter: &egui::Painter, parts: &[(String, Color32)]) -> Vec<(std::sync::Arc<egui::Galley>, Color32)> {
    parts.iter().filter(|(text, _)| !text.is_empty())
        .map(|(text, color)| (painter.layout_no_wrap(text.clone(), FontId::proportional(HOVER_FONT), *color), *color)).collect()
}

fn values_width(texts: &[(std::sync::Arc<egui::Galley>, Color32)]) -> f32 {
    texts.iter().map(|(text, _)| text.size().x + VALUE_GAP).sum::<f32>() - VALUE_GAP
}

/// Right-aligned at the top of `row`, on a dim patch so a curve does not run through the digits.
fn paint_values(painter: &egui::Painter, row: Rect, bg: Color32, parts: &[(String, Color32)]) -> Vec<String> {
    let texts = value_galleys(painter, parts);
    let width = values_width(&texts);
    if texts.is_empty() || width + 12.0 > row.width() { return Vec::new(); }
    let mut at = pos2(row.right() - 6.0 - width, row.top() + 2.0);
    let height = texts.iter().map(|(text, _)| text.size().y).fold(0.0, f32::max);
    painter.rect_filled(Rect::from_min_size(at, vec2(width, height)).expand2(vec2(3.0, 0.0)), 2.0, bg.gamma_multiply(0.75));
    let mut shown = Vec::new();
    for (text, color) in texts {
        let next = at.x + text.size().x + VALUE_GAP;
        shown.push(text.text().to_owned());
        painter.galley(at, text, color);
        at.x = next;
    }
    shown
}

/// The sample a pointer on the curve means: of those in its pixel column the one nearest in
/// height (a spike, not its neighbor), else the nearest in time. Thinning keeps recorded samples
/// unchanged, so this is a recorded value.
fn hover_sample(d: &DrawnLane, p: Pos2, map: &Map) -> Option<[f64; 2]> {
    let (fa, fb) = (map.frame(p.x - HOVER_HALF_W), map.frame(p.x + HOVER_HALF_W));
    let runs = &d.runs[d.runs.partition_point(|run| run.last().is_some_and(|q| q[0] < fa))..];
    let runs = || runs.iter().take_while(|run| run.first().is_some_and(|q| q[0] <= fb));
    let height = |q: &[f64; 2]| (map.y(q[1]) - p.y).abs();
    let at = map.frame(p.x);
    let time = |q: &[f64; 2]| (q[0] - at).abs();
    let inside = runs().flat_map(|run| &run[run.partition_point(|q| q[0] < fa)..run.partition_point(|q| q[0] <= fb)])
        .min_by(|a, b| height(a).total_cmp(&height(b)).then(time(a).total_cmp(&time(b))));
    inside.or_else(|| {
        runs().flat_map(|run| {
            let next = run.partition_point(|q| q[0] < fa);
            &run[next.saturating_sub(1)..(next + 1).min(run.len())]
        }).min_by(|a, b| time(a).total_cmp(&time(b)))
    }).copied()
}

/// Value range of lane `li` (before its padding): one over every curve drawn in it, both files
/// (plan step 9) and every marker of a graph of several (v0.27.0), shown or not.
fn lane_range(drawn: &Drawn, li: usize, vr: &ViewRange) -> (f64, f64) {
    let own = drawn.lanes.get(li).into_iter().chain(drawn.pair_lanes.get(li));
    let others = drawn.more_lanes.iter().chain(&drawn.more_pair_lanes).chain(&drawn.third_lanes).filter_map(|m| m.lanes.get(li));
    let wide = drawn.reach.0 < vr.lo || drawn.reach.1 > vr.hi;
    own.chain(others).map(|d| if drawn.background && wide { d.bounds_in(vr) } else { (d.lo, d.hi) })
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), (a, b)| (lo.min(a), hi.max(b)))
}

/// The curves drawn in lane `li` (v0.29.0 hover), in graph order, each marker's own curve
/// (`shown[0]`) before its laid-over one (`shown[1]`). A marker whose lanes are not built or
/// not thinned yet (put off to a later frame) has none.
fn curves_in(d: &Drawn, li: usize, shown: [bool; 3]) -> Vec<(Curve, &DrawnLane)> {
    let mut out = Vec::new();
    let sets = d.signal.map_or(0..d.names.len(), |k| k..k + 1);
    for k in sets {
        let (own, over) = if k == 0 {
            (d.lanes.get(li), d.pair_lanes.get(li))
        } else {
            (d.more_lanes.get(k - 1).and_then(|t| t.lanes.get(li)), d.more_pair_lanes.get(k - 1).and_then(|t| t.lanes.get(li)))
        };
        let third = d.third_lanes.get(k).and_then(|t| t.lanes.get(li));
        for (file_slot, (lane, on)) in [own, over, third].into_iter().zip(shown).enumerate() {
            if let (Some(lane), true) = (lane, on) {
                out.push((Curve { marker: k, file_slot }, lane));
            }
        }
    }
    out
}

/// Color of marker `k`'s curves in lane `li` (both files): the lane's.
fn curve_color(d: &Drawn, lanes: &[Lane], k: usize, li: usize) -> Option<Color32> {
    if k == 0 {
        lanes.get(li).map(|l| l.color)
    } else {
        d.more.get(k - 1)?.get(li).map(|l| l.color)
    }
}

/// `--hover` / `--bench-hover`: where the pointer is put for marker `k` (`Drawn::hover_force`):
/// on its own curve in the Y lane (the middle one), `FORCED_HOVER_DX` right of the
/// current-frame line. None when that curve is not drawn there.
fn forced_pointer(drawn: &Drawn, maps: &[Option<Map>], k: usize, frame: i64, plot: Rect) -> Option<Pos2> {
    let li = 1.min(maps.len().checked_sub(1)?);
    let m = maps[li]?;
    let x = (m.x(frame as f64) + FORCED_HOVER_DX).clamp(plot.left() + 1.0, plot.right() - 1.0);
    let (_, own) = curves_in(drawn, li, [true, false, false]).into_iter().find(|(c, _)| c.marker == k)?;
    let (top, bottom) = span_at(own, m.frame(x - HOVER_HALF_W), m.frame(x + HOVER_HALF_W), &m)?;
    Some(pos2(x, (top + bottom) / 2.0))
}

#[cfg(test)]
mod tests;
