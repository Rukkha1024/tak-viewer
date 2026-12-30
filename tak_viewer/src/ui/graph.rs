//! Motive Graph View look: stacked lanes (X red / Y green / Z blue), big faded lane letter,
//! auto-extent min/max labels, dotted frame grid, white cursor, frame bar with dark-red gap
//! marks. Wheel = zoom frames, middle drag = pan, double click = full range. Left click goes
//! to a frame; left drag picks an edit range in GRAPH, and scrubs in devices / 3D overlays.
//!
//! One pass = `input` (updates the extent), `follow` (keeps the current frame in it), `paint`.
//! Graphs that share an extent run `input` for all, then `follow`, then `paint` for all, so
//! none of them paints an older extent. `show` / `show_select` do the three for one graph.
//!
//! Marker graph of several markers (v0.27.0): every marker in the same lanes. Since v0.29.0 all of
//! them in the lane's colour (X red, Y green, Z blue, as one marker), and the mouse over a curve
//! (`hit`) draws that marker's curves again thicker and a little lighter in every lane and
//! paints its name next to the pointer as plain small text, no box. Display only: no click, nothing saved, nothing to undo.
pub mod cells;
pub(crate) mod conveniences;
mod curves;
mod decorations;
pub mod float;
mod hover;
pub mod lanes;
pub(crate) mod tracks;

pub use self::curves::{end_frame, start_frame, Drawn, Pair};
pub(super) use self::decorations::frame_step;
#[cfg(test)]
pub use self::curves::Drew;
#[cfg(test)]
pub(crate) use self::curves::samples_read;
pub(crate) use self::curves::{picture_memory_peak, Flow, Presence};

use self::curves::{
    affordable, build_hover, claim_geometry_publication, claim_mesh_promotion, covered, curve_color, curve_shapes, dashes,
    frame_time, lane_range, mark_geometry_pending, mark_geometry_published, picture_share, shape_bytes, Held, HoverJob,
    HoverShapes, LaneShapes, Map, ShapesKey, Wide, COLUMN_W, PICTURE_COPIES, WORK,
};
use self::decorations::{DecorationGeometry, Decorations, LaneDecorationKey, NavDecorationKey};
use self::hover::{curves_in, forced_pointer, hit, hover_sample, hover_text_at, HitLane, HOVER_FONT};
use super::theme;
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Id, Pos2, Rect, Sense, Shape, Stroke, Ui};

// For the tests below this module.
#[cfg(test)]
use self::{
    curves::{thin, BackgroundPrepared, DrawnLane, Thinned, PICTURE_MEMORY},
    decorations::nice_step,
    hover::{FORCED_HOVER_DX, HOVER_REACH, HOVER_TEXT_AT},
};

#[derive(Clone)]
pub struct Lane {
    /// Short label drawn as the faded watermark (e.g. "X").
    pub letter: String,
    pub color: Color32,
    /// Runs of (frame, value) without gaps.
    pub runs: std::sync::Arc<Vec<Vec<[f64; 2]>>>,
    pub unit: &'static str,
}

/// One marker of a graph of several markers: its name, for the list of names in the name tag
/// (floating graph) or the row under the graph (GRAPH pane). No colour of its own (every marker's
/// curves are in the lane's colour), so the names are written plainly, `LASI · LKNE · RKNE`; which
/// curve is which marker shows when the mouse is over it (`hit`).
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
/// A hovered marker's curves: twice as wide as the others (Figma: 1.5 → 3 pt; the app draws 1.4,
/// so 2.8) and its colour this far toward white.
pub const HOVER_W: f32 = 2.0 * LINE_W;
const HOVER_DOT_R: f32 = 2.0 * DOT_R;
pub const HOVER_LIGHTEN: f32 = 0.3;

#[derive(Clone, Copy, Debug, Default)]
struct ViewRange {
    lo: f64,
    hi: f64,
}

pub(crate) fn restore_extent(ctx: &egui::Context, id: Id, extent: Option<(f64, f64)>) {
    ctx.data_mut(|data| match extent {
        Some((lo, hi)) if lo < hi => data.insert_temp(id, ViewRange { lo, hi }),
        _ => { data.remove::<ViewRange>(id); }
    });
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

fn sample_text(drawn: &Drawn, value: f64, digits: usize, unit: &str, hover: bool) -> String {
    if drawn.signal.is_none() && !drawn.names.is_empty() && (hover || digits == 2) {
        // Undo the lane's f64 scale for display only. Capture starts with f32 metres.
        let mm = tak_core::view_data::capture_mm((value / 1000.0) as f32);
        value_text(mm, 2, unit)
    } else {
        value_text(value, digits, unit)
    }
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

/// A Comment's frames in a marker graph: a pale orange band behind the
/// curves, across the lanes, for each Comment that names the graphed marker
/// (`lanes::SpanCache`). Display only: no click, no hover text.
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

/// Height kept free at the top of the first lane for the legend (`legend`) when the second
/// file's curves are drawn: the curves stay below it.
const LEGEND_H: f32 = 13.0;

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

/// Returns a frame to jump to when the user clicked / dragged in the graph. Devices and 3D
/// overlays retain scrubbing; the GRAPH panel opts into `show_select` instead.
/// `drawn`: see `Drawn`. `spans`: Comment bands behind
/// the lanes (`Span`; empty = none).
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
    drawn: &mut Drawn,
    spans: &[Span],
) -> Option<i64> {
    show_one(ui, id, lanes, (first, last), frame, gaps, lane_h, look, drawn, spans, None, None)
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
    drawn: &mut Drawn,
    spans: &[Span],
    range: &mut Option<(i64, i64)>,
    value_zoom: Option<&mut conveniences::ValueZoom>,
) -> Option<i64> {
    show_one(ui, id, lanes, (first, last), frame, gaps, lane_h, look, drawn, spans, Some(range), value_zoom)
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
                            *range = Some(tak_core::frame_ranges::ordered_range(drag.first, frame_at(pos.x), first, last));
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
    drawn: &mut Drawn,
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
    paint(ui, &place, &input, drawn, &Picture {
        flow: None,
        extent: id, take: (first, last), frame, lanes, gaps: &[gaps], turns: &[], look, spans,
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

// egui counts clicks across widgets. Each plot and the time strip own their own pair,
// even when they share an extent. A click elsewhere breaks the pair.
fn reset_click(ui: &Ui, cell: Id, resp: &egui::Response, can_seek: bool, nav: Rect) -> bool {
    if !ui.input(|i| i.pointer.any_click()) { return false; }
    let key = cell.with(("time_click", ui.ctx().viewport_id()));
    let previous = ui.data_mut(|d| d.remove_temp::<(f64, Pos2, bool)>(key));
    if !can_seek || !resp.clicked_by(egui::PointerButton::Primary) { return false; }
    let Some(pos) = resp.interact_pointer_pos() else { return false };
    let now = ui.input(|i| i.time);
    // Floating graphs use one response for both the plot and its strip.
    let strip = nav.is_positive() && nav.contains(pos);
    let paired = previous.is_some_and(|(time, at, was_strip)| strip == was_strip && ui.ctx().options(|o| {
        now - time < o.input_options.max_double_click_delay && at.distance(pos) <= o.input_options.max_click_dist
    }));
    if !paired { ui.data_mut(|d| d.insert_temp(key, (now, pos, strip))); }
    paired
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
        && ui.input(|i| i.modifiers.is_none()) && !crate::ui::key_focus::keys_blocked(ui.ctx());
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
    let can_seek = navigation.is_none() && !selecting;
    if reset_click(ui, cell, &resp, can_seek, nav) {
        vr = full;
    } else if can_seek && (resp.clicked_by(egui::PointerButton::Primary) || (!range_press && resp.dragged_by(egui::PointerButton::Primary))) {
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
    /// Each sorted list paints into the same opaque band. Keep the work bounded by plot width.
    pub gaps: &'a [&'a [(i64, i64)]],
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

/// Texts with their colors, left to right.
pub(crate) type Parts = Vec<(String, Color32)>;

/// Paint one graph with the extent as `input` and `follow` left it.
pub(crate) fn paint(ui: &mut Ui, place: &Place, input: &Input, drawn: &mut Drawn, picture: &Picture) -> Parts {
    let &Picture { extent, take: (first, last), frame, lanes, gaps, turns, look, spans, range, zoom: value_zoom, value_outside, flow } = picture;
    let vr = ViewRange::load(ui, extent, ViewRange::full(first, last));
    let &Place { rect, plot, nav, gutter, lane_h, .. } = place;
    let &Input { ref resp, value_drag_lane, .. } = input;
    let x_of = |f: f64, vr: &ViewRange| vr.x(plot, f);

    // egui can measure a newly opened graph in a pass whose paint output is discarded.
    // Keep its allocation, interaction state and legend's key boundary, but do not build
    // thinned curves, meshes, text or decorations that the retained pass may replace.
    if ui.is_sizing_pass() || !ui.is_visible() || ui.ctx().will_discard() {
        let with_legend = drawn.pair.as_ref().is_some_and(|pair| !pair.lanes.is_empty())
            || drawn.more_pairs.iter().chain(&drawn.third).any(|lanes| !lanes.is_empty());
        if with_legend && !lanes.is_empty() {
            let rect = legend_rect(Rect::from_min_size(plot.min, vec2(plot.width(), lane_h)), 3);
            crate::ui::key_focus::region(ui, rect, crate::ui::key_focus::Target::Blocked);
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
    drawn.decorations.begin(ui);
    WORK.with(|cell| { let mut work = cell.get(); work.lanes += lanes.len(); cell.set(work); });
    let wide = flow.map_or(Wide::exactly(vr, cols), |flow| Wide::new(vr, cols, flow, (first, last)));
    drawn.prepare_background(lanes, key, wide, ui.ctx());
    // The second file's dashed lines, and which files are shown.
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
            let (lo, hi) = if !lo.is_finite() && wide.playing { (drawn.lanes[li].lo, drawn.lanes[li].hi) } else { (lo, hi) };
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
        let letter_color = drawn.letter_colors.get(li).copied().or_else(|| drawn.signal.and_then(|k| curve_color(drawn, lanes, k, li))).unwrap_or(lane.color);
        drawn.decorations.paint_lane(&painter, LaneDecorationKey {
            geometry: decoration_geometry(lr), index: li, lane_h,
            range: (lo.to_bits(), hi.to_bits()), values: look.values && (range.is_none() || gutter > 0.0),
            tag_w: look.tag_w, watermark: look.watermark, gutter, color: letter_color,
        }, lane);
        #[cfg(test)]
        drew.ranges.push((lo, hi));
        let Some(map) = maps[li] else {
            // Nothing in view and none coming: a picture still on its way is not waited for.
            crate::platform::work_queue::drop_later(drawn.mesh_rx.get_mut(li).and_then(Option::take));
            crate::platform::work_queue::drop_later(drawn.mesh_ready.get_mut(li).and_then(Option::take));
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
                crate::platform::work_queue::drop_later(drawn.mesh_rx[li].take());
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
                crate::platform::work_queue::drop_later(drawn.mesh_ready[li].take());
            }
            if drawn.mesh_ready[li].is_some() && claim_geometry_publication((drawn.id.0, li), drawn.waiting[li].unwrap_or_default(), had < 0.5) {
                mark_geometry_published();
                let _timing = crate::platform::bench_timing::span("graph.install_worker_mesh");
                crate::platform::work_queue::drop_later(std::mem::replace(&mut drawn.shapes[li], drawn.mesh_ready[li].take()));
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
                        crate::platform::work_queue::drop_later(drawn.hover_shapes[li].replace(ready));
                    } else { crate::platform::work_queue::drop_later(Some(ready)); }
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
    for &list in gaps {
        if list.is_empty() { continue; }
        nav_gap_spans(list, vr, plot, |left, right| {
            painter.rect_filled(Rect::from_x_y_ranges(left..=right, gap_y.clone()), 0.0, theme::NAV_GAP);
        });
    }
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
    // Which line is which file, over everything (only with the dashed curves).
    if with_legend && !lanes.is_empty() {
        let legend_rect = legend(&painter, Rect::from_min_size(plot.min, vec2(plot.width(), lane_h)), shown, present);
        crate::ui::key_focus::region(ui, legend_rect, crate::ui::key_focus::Target::Blocked);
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
                Some(format!("  {} · {frame:.0}", sample_text(drawn, value, decimals(ranges[li]), lanes[li].unit, true)))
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
            && drawn.background_rx.is_none()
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
        Some(value) => sample_text(drawn, value, digits, unit, false),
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

#[cfg(test)]
mod tests;
