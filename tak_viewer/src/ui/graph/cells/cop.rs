//! Center-of-pressure cells: their `Time | Floor` switch, and the floor seen from above with the
//! plates of the cell. The map has no time axis and takes no mouse. Its place depends on the plates
//! and the whole take only, so nothing jumps while playing or zooming.
//!
//! A worker makes the path of the frames in view. Until it is there, the last path of the same values
//! stays. Grid, plates and texts are kept as shapes; per frame only the dot and its values are new.
use super::{small_button, Body, Pane, Shown, State, AXES};
use crate::model::{
    action_source::{ActionSource, Via},
    graph_cells::CopView,
    plates::{self, Loads},
};
use crate::platform::work_queue;
use crate::ui::{
    action_queue::widget_source,
    graph::{self, decorations, ViewRange},
    key_focus::{self, Target},
    theme,
};
use eframe::egui::{
    self, epaint::{TessellationOptions, Tessellator}, pos2, vec2, Align2, Color32, FontId, Id, Mesh, Pos2, Rect, Sense, Shape, Stroke, Ui,
};
use std::sync::{mpsc, Arc};

/// A COP cell narrower than this has a short name and `▼` for its switch.
pub(super) const NARROW_W: f32 = 200.0;
const PART_W: f32 = 30.0;
pub(super) const SWITCH_W: f32 = 2.0 * PART_W;
/// Grid lines are at least this far apart.
const GRID_W: f64 = 44.0;
/// Most points of a drawn path. A longer one is thinned more.
const MAX_POINTS: usize = 4000;

// ───────────────────────────── Switch ─────────────────────────────

pub(super) enum Choice {
    View(CopView),
    Enlarge(bool),
}

/// `Time | Floor`. Returns the other one when it was clicked.
pub(super) fn switch(ui: &Ui, id: Id, rect: Rect, view: CopView) -> Option<(Choice, ActionSource)> {
    let mut chosen = None;
    for (k, part) in CopView::ALL.into_iter().enumerate() {
        let rect = Rect::from_center_size(pos2(rect.left() + (k as f32 + 0.5) * PART_W, rect.center().y), vec2(PART_W, 13.0));
        let response = ui.interact(rect, id.with(part.name()), Sense::click()).on_hover_text(match part {
            CopView::Time => "X and Y over time",
            CopView::Floor => "Path on the floor, seen from above",
        });
        let on = part == view;
        let (fill, color) = match (on, response.hovered()) {
            (true, _) => (theme::ACTIVE_VIEW, Color32::WHITE),
            (_, true) => (Color32::from_gray(70), theme::TEXT),
            _ => (Color32::from_gray(48), theme::TEXT_DIM),
        };
        let round = egui::Rounding { nw: 2.0, sw: 2.0, ..Default::default() };
        let round = if k == 0 { round } else { egui::Rounding { ne: 2.0, se: 2.0, ..Default::default() } };
        ui.painter().rect_filled(rect, round, fill);
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, part.name(), FontId::proportional(9.5), color);
        if response.clicked() && !on { chosen = Some((Choice::View(part), widget_source(&response, Via::Button))); }
    }
    chosen
}

/// The same behind `▼`, with what else has no room in a narrow cell.
/// `enlarged`: whether this cell is, when there are others.
pub(super) fn menu(ui: &Ui, st: &mut State, p: &Pane<'_>, id: Id, rect: Rect, view: CopView, enlarged: Option<bool>) -> Option<(Choice, ActionSource)> {
    let list = id.with("cop_view");
    let rect = Rect::from_center_size(rect.center(), vec2(rect.width(), 13.0));
    let button = small_button(ui, rect, id.with("cop_view_button"), "", false).on_hover_text("Time or Floor");
    theme::triangle(ui.painter(), rect.center(), theme::Arrow::Down, theme::TEXT);
    st.menus.push(list);
    if button.clicked() { ui.memory_mut(|m| m.toggle_popup(list)); }
    egui::popup::popup_below_widget(ui, list, &button, egui::popup::PopupCloseBehavior::CloseOnClick, |ui| {
        ui.set_min_width(64.0);
        let mut chosen = None;
        for part in CopView::ALL {
            let choice = ui.selectable_label(part == view, part.name());
            if choice.clicked() && part != view { chosen = Some((Choice::View(part), widget_source(&choice, Via::Menu))); }
        }
        if let Some(enlarged) = enlarged {
            let choice = ui.selectable_label(enlarged, "Enlarge");
            if choice.clicked() { chosen = Some((Choice::Enlarge(!enlarged), widget_source(&choice, Via::Menu))); }
        }
        key_focus::region(ui, ui.min_rect().expand(8.0), Target::GraphTools(p.slot));
        chosen
    }).flatten()
}

// ───────────────────────────── Floor ─────────────────────────────

type Corners = [[f64; 2]; 4];

/// Millimetres on the floor to the screen, one scale for both directions.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Fit {
    center: [f64; 2],
    /// Points per millimetre.
    scale: f64,
    middle: Pos2,
}
impl Fit {
    /// The plates and the center of pressure of the whole take, in the middle of `free`. Far from the
    /// plates it means nothing (hardly any force): the map grows by the size of the plates at most.
    fn new(free: Rect, plates: &[(u32, Corners)], reach: Option<[[f64; 2]; 2]>) -> Self {
        let corners = || plates.iter().flat_map(|(_, corners)| corners);
        let mut low = [0, 1].map(|k| corners().map(|c| c[k]).fold(f64::INFINITY, f64::min));
        let mut high = [0, 1].map(|k| corners().map(|c| c[k]).fold(f64::NEG_INFINITY, f64::max));
        let room = (high[0] - low[0]).max(high[1] - low[1]);
        if let Some([least, most]) = reach {
            let (from, to) = (low, high);
            for k in 0..2 {
                low[k] = from[k].min(least[k].max(from[k] - room));
                high[k] = to[k].max(most[k].min(to[k] + room));
            }
        }
        let fits = |size: f32, k: usize| f64::from(size.max(1.0)) / (high[k] - low[k]).max(1.0);
        Self { center: [0, 1].map(|k| (low[k] + high[k]) / 2.0), scale: fits(free.width(), 0).min(fits(free.height(), 1)), middle: free.center() }
    }
    fn at(&self, [x, y]: [f64; 2]) -> Pos2 {
        self.middle + vec2(((x - self.center[0]) * self.scale) as f32, ((self.center[1] - y) * self.scale) as f32)
    }
    /// Millimetres between `from` and `to` at round numbers, with their place in points.
    fn steps(&self, k: usize, from: f32, to: f32) -> Vec<(f64, f32)> {
        let step = decorations::nice_step(GRID_W / self.scale, 1.0);
        let place = |value: f64| if k == 0 { self.at([value, 0.0]).x } else { self.at([0.0, value]).y };
        let half = f64::from(to - from) / self.scale;
        let around = self.center[k] / step;
        let count = (half / step).ceil() + 1.0;
        (0..=2 * count as i64).map(|n| (around.round() - count + n as f64) * step)
            .map(|value| (value + 0.0, place(value))).filter(|(_, at)| (from..=to).contains(at)).collect()
    }
}

/// Room of the map in a cell: grid numbers and units left and below, values above.
struct Room {
    wide: bool,
    free: Rect,
}
impl Room {
    fn new(body: Rect) -> Self {
        let wide = graph::gutter(body.width()) > 0.0;
        let (min, max, margin) = if wide { (vec2(42.0, 22.0), vec2(4.0, 18.0), 8.0) } else { (vec2(3.0, 34.0), vec2(3.0, 4.0), 3.0) };
        Self { wide, free: Rect::from_min_max(body.min + min, body.max - max).shrink(margin) }
    }
}

#[derive(Clone, PartialEq)]
struct FixedKey {
    body: Rect,
    fit: Fit,
    plates: Vec<(u32, Corners)>,
    pixels_per_point: f32,
}

/// What the path depends on. `loads` is held: no other values get the same address.
#[derive(Clone)]
struct PathKey {
    loads: Arc<Loads>,
    frames: (i64, i64),
    fit: Fit,
    color: Color32,
    wide: bool,
    pixels_per_point: f32,
}
impl PathKey {
    fn same_values(&self, other: &Self) -> bool { Arc::ptr_eq(&self.loads, &other.loads) && self.color == other.color }
    fn same(&self, other: &Self) -> bool {
        self.same_values(other) && (self.frames, self.fit, self.wide, self.pixels_per_point) == (other.frames, other.fit, other.wide, other.pixels_per_point)
    }

    /// Lines of the frames in view: a new one after each gap. Points closer than the eye sees are
    /// left out, and short lines on a spot that has one. Never more than `MAX_POINTS`, however
    /// long the take is and however often the load comes and goes.
    fn lines(&self) -> Vec<Vec<Pos2>> {
        let mut apart = 0.3;
        loop {
            let mut lines: Vec<Vec<Pos2>> = Vec::new();
            let (mut open, mut last) = (false, None);
            for frame in self.frames.0..=self.frames.1 {
                let Some(at) = self.loads.cop_at(frame).map(|cop| self.fit.at(cop)) else {
                    if let (Some(line), Some(end)) = (lines.last_mut(), last.take()) { line.push(end); }
                    open = false;
                    continue;
                };
                if !std::mem::replace(&mut open, true) { lines.push(vec![at]); continue; }
                let line = lines.last_mut().expect("opened above");
                // The end of a line is always drawn.
                if line.last().is_some_and(|p| p.distance(at) < apart) { last = Some(at); } else { line.push(at); last = None; }
            }
            if let (Some(line), Some(end)) = (lines.last_mut(), last) { line.push(end); }
            let mut taken = std::collections::HashSet::new();
            lines.retain(|line| {
                let spot = [line[0].x, line[0].y].map(|at| (at / apart).floor() as i64);
                taken.insert(spot) || line.iter().any(|at| at.distance(line[0]) >= apart)
            });
            if lines.iter().map(Vec::len).sum::<usize>() <= MAX_POINTS { return lines; }
            apart *= 2.0;
        }
    }

    fn mesh(&self, options: TessellationOptions) -> Mesh {
        let mut tessellator = Tessellator::new(self.pixels_per_point, options, [1, 1], vec![]);
        let mut mesh = Mesh::default();
        let width = if self.wide { 1.6_f32 } else { 1.2 };
        for line in self.lines() {
            let shape = if let [dot] = line[..] { Shape::circle_filled(dot, width, self.color) } else { Shape::line(line, Stroke::new(width, self.color)) };
            tessellator.tessellate_shape(shape, &mut mesh);
        }
        mesh
    }
}

#[derive(Default)]
pub(super) struct FloorMap {
    atlas: std::sync::Weak<decorations::FontAtlas>,
    /// Under the path, and the numbers of the plates over it.
    fixed: Option<(FixedKey, [Vec<Shape>; 2])>,
    path: Option<(PathKey, Mesh)>,
    job: Option<(PathKey, mpsc::Receiver<Mesh>)>,
    /// The path on screen is not the one asked for.
    waiting: bool,
    #[cfg(test)]
    pub(super) builds: usize,
}

impl FloorMap {
    pub(super) fn preparing(&self) -> bool { self.waiting }

    /// The cell shows a text instead: no path is wanted.
    pub(super) fn clear(&mut self) {
        work_queue::drop_later(self.path.take());
        (self.job, self.waiting) = (None, false);
    }

    /// Asks for the path of `key` and takes what is ready. One job at a time.
    fn prepare(&mut self, ctx: &egui::Context, key: PathKey) {
        if self.path.as_ref().is_some_and(|(had, _)| !had.same_values(&key)) { work_queue::drop_later(self.path.take()); }
        match self.job.as_ref().map(|(_, job)| job.try_recv()) {
            Some(Ok(mesh)) => {
                let made = self.job.take().expect("answered").0;
                if made.same_values(&key) { work_queue::drop_later(self.path.replace((made, mesh))); }
            }
            Some(Err(mpsc::TryRecvError::Disconnected)) => self.job = None,
            _ => {}
        }
        self.waiting = !self.path.as_ref().is_some_and(|(had, _)| had.same(&key));
        if self.waiting && self.job.is_none() {
            let (tx, rx) = mpsc::channel();
            let (asked, options, wake) = (key.clone(), ctx.tessellation_options(|o| *o), ctx.clone());
            work_queue::geometry(move || { work_queue::answer(&tx, &wake, key.mesh(options)); });
            self.job = Some((asked, rx));
        }
    }

    /// The path, moved to `fit` while its cell changes its size.
    fn moved(&self, fit: Fit) -> Option<Mesh> {
        let (key, mesh) = self.path.as_ref()?;
        let mut mesh = mesh.clone();
        if key.fit != fit {
            let grow = (fit.scale / key.fit.scale) as f32;
            let from = key.fit.at(fit.center);
            for vertex in &mut mesh.vertices { vertex.pos = fit.middle + (vertex.pos - from) * grow; }
        }
        Some(mesh)
    }
}

/// Grid, plates and the names of the axes, then the numbers of the plates.
fn fixed(painter: &egui::Painter, key: &FixedKey, room: &Room) -> [Vec<Shape>; 2] {
    let (body, fit) = (key.body, &key.fit);
    let (mut shapes, mut over) = (Vec::new(), Vec::new());
    let text = |at: Pos2, anchor: Align2, text: String, font: FontId, color: Color32| {
        let galley = painter.layout_no_wrap(text, font, color);
        Shape::galley(anchor.anchor_size(at, galley.size()).min, galley, color)
    };
    let small = || FontId::proportional(10.0);
    let (left, bottom) = if room.wide { (body.left() + 36.0, body.bottom() - 16.0) } else { (body.left(), body.bottom()) };
    let mut grid = Mesh::default();
    let mut dashes = |from: Pos2, along: egui::Vec2, length: f32| {
        let across = vec2(along.y, along.x);
        for at in (0..length.max(0.0) as usize).step_by(5) {
            let start = from + along * at as f32;
            grid.add_colored_rect(Rect::from_two_pos(start - across * 0.5, start + along * 2.0 + across * 0.5), theme::FLOOR_GRID);
        }
    };
    let middle = |at: f32| (at * key.pixels_per_point).floor() / key.pixels_per_point + 0.5 / key.pixels_per_point;
    let mut numbers = Vec::new();
    for (value, x) in fit.steps(0, if room.wide { left + 5.0 } else { left }, body.right() - if room.wide { 4.0 } else { 0.0 }) {
        dashes(pos2(middle(x), body.top()), vec2(0.0, 1.0), bottom - body.top());
        if room.wide && x < body.right() - 48.0 { numbers.push(text(pos2(x, body.bottom() - 2.0), Align2::CENTER_BOTTOM, format!("{value:.0}"), small(), theme::TEXT_DIM)); }
    }
    let (top, low) = if room.wide { (body.top() + 24.0, body.bottom() - 24.0) } else { (body.top(), body.bottom()) };
    for (value, y) in fit.steps(1, top, low) {
        dashes(pos2(left, middle(y)), vec2(1.0, 0.0), body.right() - left);
        if room.wide { numbers.push(text(pos2(body.left() + 33.0, y), Align2::RIGHT_CENTER, format!("{value:.0}"), small(), theme::TEXT_DIM)); }
    }
    shapes.push(Shape::mesh(grid));
    if room.wide {
        shapes.push(text(pos2(body.left() + 4.0, body.top() + 4.0), Align2::LEFT_TOP, "Y mm".into(), small(), AXES[1].1));
        shapes.push(text(body.right_bottom() - vec2(4.0, 2.0), Align2::RIGHT_BOTTOM, "X mm".into(), small(), AXES[0].1));
    }
    shapes.append(&mut numbers);
    let bold = FontId::new(if room.wide { 16.0 } else { 12.0 }, theme::title_family(painter.ctx()));
    for (number, corners) in &key.plates {
        let points = corners.map(|corner| fit.at(corner));
        let center = points.iter().fold(egui::Vec2::ZERO, |sum, p| sum + p.to_vec2()) / 4.0;
        shapes.push(Shape::convex_polygon(points.to_vec(), theme::FLOOR_PLATE_FILL, Stroke::new(1.0_f32, theme::FLOOR_PLATE_EDGE)));
        over.push(text(center.to_pos2(), Align2::CENTER_CENTER, number.to_string(), bold.clone(), theme::FLOOR_NUMBER));
    }
    [shapes, over]
}

impl State {
    /// The floor map of a visible cell.
    pub(super) fn paint_floor(&mut self, ui: &Ui, s: &Shown<'_>, loads: &Arc<Loads>, p: &Pane<'_>, extent: Id) {
        let (Some(Body::Floor(map)), Some(of)) = (self.runtimes[s.at].as_mut().map(|r| &mut r.body), &s.plates) else { return };
        if ui.is_sizing_pass() || !ui.is_visible() || ui.ctx().will_discard() { return; }
        let _timing = crate::platform::bench_timing::enabled().then(|| crate::platform::bench_timing::span("graph_cells.floor"));
        let body = s.body();
        let painter = ui.painter_at(body);
        painter.rect_filled(body, 0.0, theme::GRAPH_BG);
        let room = Room::new(body);
        let plates: Vec<_> = of.devices.iter().filter_map(|&di| plates::plate(p.data, di)).map(|plate| (plate.number, plates::outline(plate))).collect();
        let fit = Fit::new(room.free, &plates, loads.reach);
        let pixels_per_point = ui.ctx().pixels_per_point();

        let atlas = ui.fonts(|fonts| Arc::downgrade(&fonts.texture_atlas()));
        if !map.atlas.ptr_eq(&atlas) { (map.atlas, map.fixed) = (atlas, None); }
        let key = FixedKey { body, fit, plates, pixels_per_point };
        if map.fixed.as_ref().is_none_or(|(had, _)| *had != key) {
            let shapes = fixed(&painter, &key, &room);
            map.fixed = Some((key, shapes));
            #[cfg(test)] { map.builds += 1; }
        }
        let paint_fixed = |map: &FloorMap, over: usize| painter.extend(map.fixed.iter().flat_map(|(_, shapes)| shapes[over].iter().cloned()));
        paint_fixed(map, 0);

        // One plate: blue, as Fz of its cell.
        let color = if s.cell.device().is_some() { theme::AXIS_Z } else { theme::PLATE_SUM };
        let view = ViewRange::load(ui, extent, ViewRange::full(p.data.start_frame, p.data.end_frame));
        let frames = ((view.lo.ceil() as i64).max(p.data.start_frame), (view.hi.floor() as i64).min(p.data.end_frame));
        map.prepare(ui.ctx(), PathKey { loads: loads.clone(), frames, fit, color, wide: room.wide, pixels_per_point });
        if let Some(mesh) = map.moved(fit) { painter.add(Shape::mesh(mesh)); }
        paint_fixed(map, 1);

        let now = loads.cop_at(p.frame);
        if let Some(cop) = now {
            let (radius, edge) = if room.wide { (3.6, 1.5_f32) } else { (2.6, 1.0) };
            painter.circle(fit.at(cop), radius, color, Stroke::new(edge, Color32::WHITE));
        }
        let value = |k: usize| (format!("{} {}", AXES[k].0, now.map_or_else(|| "—".to_owned(), |cop| format!("{:.1}", cop[k]))), AXES[k].1);
        let bg = theme::GRAPH_BG.gamma_multiply(0.9);
        if room.wide {
            graph::paint_values(&painter, body.translate(vec2(0.0, 1.0)), bg, &[value(0), value(1), ("mm".to_owned(), theme::TEXT)]);
        } else {
            for k in 0..2 { graph::paint_values(&painter, body.translate(vec2(4.0, 14.0 * k as f32)), bg, &[value(k)]); }
        }
    }
}

#[cfg(test)]
mod tests;
