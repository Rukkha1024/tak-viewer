//! Fixed parts of a graph: grid lines, lane letters, smallest and largest values, frame numbers. Kept
//! as shapes and made again only when they change.
use super::{decimals, value_text, Lane};
use crate::ui::theme;
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Pos2, Rect, Shape, Stroke, Ui};

/// Lanes lower than this show no smallest / largest value, lower than the second no unit there.
const GUTTER_VALUES_H: f32 = 28.0;
const GUTTER_UNIT_H: f32 = 44.0;

pub(in crate::ui) fn frame_step(span: f64, width: f32) -> f64 {
    nice_step(span, f64::from(width / 80.0))
}

pub(super) fn nice_step(span: f64, target: f64) -> f64 {
    let raw = (span / target.max(1.0)).max(1.0);
    let mag = 10f64.powf(raw.log10().floor());
    for k in [1.0, 2.0, 5.0, 10.0] {
        if k * mag >= raw {
            return k * mag;
        }
    }
    10.0 * mag
}

pub(super) type FontAtlas = egui::epaint::mutex::Mutex<egui::epaint::TextureAtlas>;

#[derive(Clone, PartialEq)]
pub(super) struct DecorationGeometry {
    pub(super) rect: Rect,
    pub(super) clip: Rect,
    /// Preserve the original plot arithmetic even for fractional floating-graph rectangles.
    pub(super) plot_x: (f32, f32),
    pub(super) frames: (u64, u64),
    pub(super) pixels_per_point: f32,
    pub(super) options: egui::epaint::TessellationOptions,
}

impl DecorationGeometry {
    fn x(&self, frame: f64) -> f32 {
        let (lo, hi) = (f64::from_bits(self.frames.0), f64::from_bits(self.frames.1));
        self.plot_x.0 + ((frame - lo) / (hi - lo)) as f32 * self.plot_x.1
    }

    fn ticks(&self) -> Vec<f64> {
        let (lo, hi) = (f64::from_bits(self.frames.0), f64::from_bits(self.frames.1));
        let step = frame_step(hi - lo, self.plot_x.1);
        let mut ticks = Vec::new();
        let first = (lo / step).ceil() * step;
        let mut t = if first == 0.0 { 0.0 } else { first };
        while t <= hi { ticks.push(t); t += step; }
        ticks
    }
}

#[derive(Clone, PartialEq)]
pub(super) struct LaneDecorationKey {
    pub(super) geometry: DecorationGeometry,
    pub(super) index: usize,
    pub(super) lane_h: f32,
    pub(super) range: (u64, u64),
    pub(super) values: bool,
    pub(super) tag_w: f32,
    pub(super) watermark: Color32,
    /// Width of the gutter left of the lane (0 = letter and values lie on the plot) and the
    /// color of its letter.
    pub(super) gutter: f32,
    pub(super) color: Color32,
}

pub(super) struct LaneDecoration {
    pub(super) key: LaneDecorationKey,
    letter: String,
    unit: &'static str,
    shapes: Vec<Shape>,
}

#[derive(Clone, PartialEq)]
pub(super) struct NavDecorationKey {
    pub(super) geometry: DecorationGeometry,
    pub(super) bg: Color32,
    /// Shift the last frame number left instead of cutting it at the edge.
    pub(super) whole_labels: bool,
    /// The grid-wide strip can start flush against the pane edge.
    pub(super) inset_first: bool,
}

pub(super) struct NavDecoration {
    key: NavDecorationKey,
    pub(super) background: Shape,
    pub(super) ticks: Vec<Shape>,
}

/// Raw, untinted shapes: the current Painter applies disabled/fade/opacity exactly once.
/// A Weak retains only atlas identity, preventing address reuse without retaining its image.
#[derive(Default)]
pub(super) struct Decorations {
    pub(super) atlas: std::sync::Weak<FontAtlas>,
    pub(super) lanes: Vec<Option<LaneDecoration>>,
    pub(super) nav: Option<NavDecoration>,
    #[cfg(test)]
    pub(super) force_uncached: bool,
    #[cfg(test)]
    pub(super) builds: usize,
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
        let job = egui::text::LayoutJob::simple(lane.letter.clone(), FontId::proportional(13.0), key.color, f32::INFINITY);
        let galley = painter.layout_job(theme::one_line(job, key.gutter - 8.0));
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
    if !lo.is_finite() || !key.values { return shapes; }
    let digits = decimals((lo, hi));
    if key.gutter > 0.0 {
        if key.lane_h >= GUTTER_VALUES_H {
            let font = FontId::proportional(10.0);
            let mut unit = if key.lane_h >= GUTTER_UNIT_H { lane.unit } else { "" };
            let width = |unit: &str| [lo, hi].map(|v| painter.layout_no_wrap(value_text(v, digits, unit), font.clone(), theme::TEXT_DIM).size().x)
                .into_iter().fold(0.0, f32::max);
            if width(unit) > key.gutter - 8.0 { unit = ""; }
            for (at, anchor, value) in [(lr.left_top() + vec2(-6.0, 2.0), Align2::RIGHT_TOP, hi), (lr.left_bottom() + vec2(-6.0, -2.0), Align2::RIGHT_BOTTOM, lo)] {
                decoration_text(&mut shapes, painter, at, anchor, value_text(value, digits, unit), font.clone(), theme::TEXT_DIM);
            }
        }
    } else {
        let font = FontId::proportional(11.0);
        let top = if key.index == 0 && key.tag_w > 0.0 { vec2(key.tag_w + 6.0, 6.0) } else { vec2(4.0, 2.0) };
        decoration_text(&mut shapes, painter, lr.left_top() + top, Align2::LEFT_TOP, value_text(hi, digits, lane.unit), font.clone(), theme::TEXT_DIM);
        decoration_text(&mut shapes, painter, lr.left_bottom() + vec2(4.0, -2.0), Align2::LEFT_BOTTOM, value_text(lo, digits, lane.unit), font, theme::TEXT_DIM);
    }
    shapes
}

impl Decorations {
    pub(super) fn begin(&mut self, ui: &Ui) {
        let atlas = ui.fonts(|fonts| std::sync::Arc::downgrade(&fonts.texture_atlas()));
        let reset = !self.atlas.ptr_eq(&atlas);
        #[cfg(test)] let reset = reset || self.force_uncached;
        if reset { self.lanes.clear(); self.nav = None; self.atlas = atlas; }
    }

    pub(super) fn paint_lane(&mut self, painter: &egui::Painter, key: LaneDecorationKey, lane: &Lane) {
        let index = key.index;
        if self.lanes.len() <= index { self.lanes.resize_with(index + 1, || None); }
        if !self.lanes[index].as_ref().is_some_and(|cached| cached.key == key && cached.letter == lane.letter && cached.unit == lane.unit) {
            let shapes = lane_decoration(painter, &key, lane);
            self.lanes[index] = Some(LaneDecoration { key, letter: lane.letter.clone(), unit: lane.unit, shapes });
            #[cfg(test)] { self.builds += 1; }
        }
        painter.extend(self.lanes[index].as_ref().unwrap().shapes.iter().cloned());
    }

    pub(super) fn prepare_nav(&mut self, painter: &egui::Painter, key: NavDecorationKey) {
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

#[cfg(test)]
#[test]
fn shown_07_same_value_labels_inside_and_outside_the_plot() {
    let ctx = egui::Context::default();
    let _ = ctx.run(Default::default(), |ctx| {
        let painter = ctx.debug_painter();
        let rect = Rect::from_min_size(pos2(90., 0.), vec2(700., 100.));
        let geometry = DecorationGeometry {
            rect, clip: rect, plot_x: (90., 700.), frames: (0f64.to_bits(), 1696f64.to_bits()),
            pixels_per_point: 1., options: Default::default(),
        };
        let lane = Lane { letter: "Fx".into(), color: Color32::WHITE, runs: Default::default(), unit: "" };
        for gutter in [0., 90.] {
            for (lo, want) in [(-24.87_f64, "49.8"), (48.75, "49.8"), (49.0, "49.75")] {
                let key = LaneDecorationKey {
                    geometry: geometry.clone(), index: 0, lane_h: 100., range: (lo.to_bits(), 49.75f64.to_bits()),
                    values: true, tag_w: 0., watermark: Color32::WHITE, gutter, color: Color32::WHITE,
                };
                let labels: Vec<_> = lane_decoration(&painter, &key, &lane).into_iter().filter_map(|s|
                    if let Shape::Text(t) = s { Some(t.galley.text().trim().to_owned()) } else { None }).collect();
                assert!(labels.iter().any(|s| s == want), "gutter {gutter}, expected {want}, got {labels:?}");
            }
        }
    });
}
