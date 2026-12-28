//! Screen-parallel gauges beside the legs, trunk and neck.
//! Placement tests compare the bars with reference positions for a synthetic walk.
use super::{egui, Model, Pose, Rect, SceneFrame, Vec3, View};
use crate::model::activity::JOINTS;
use eframe::egui::{pos2, vec2, Color32, Pos2, Shape, Stroke};
use std::f32::consts::{FRAC_PI_2, PI};
use std::sync::{atomic::{AtomicBool, AtomicI64, Ordering}, Arc, Mutex, OnceLock, PoisonError};
use tak_core::geom::v3;

/// Seconds. A bar follows its joint, the choice of side follows the body.
const CALM: f64 = 0.11;
const TURN: f64 = 0.3;
const TRAVEL: f64 = 0.45;
const STEPS: [f64; 7] = [-2., -1.3, -0.65, 0., 0.65, 1.3, 2.];
/// Free strip above the bars and at the other edges (points).
const TOP: f32 = 48.;
const EDGE: f32 = 5.;
/// Thickness of the leg at hip, knee, ankle and toe tip (m). A bar keeps clear of both legs.
const THICK: [f32; 4] = [0.13, 0.075, 0.06, 0.03];
/// Pelvis, then left hip, knee, ankle and toe tip, then the right ones.
const NAMES: [&str; 9] = ["pelvis", "thigh_l", "shin_l", "foot_l", "toes_l", "thigh_r", "shin_r", "foot_r", "toes_r"];

const LINE: Color32 = Color32::from_rgb(0xf3, 0xf0, 0xe6);
const EMPTY: Color32 = Color32::from_rgb(0xa3, 0xa2, 0x9a);
const WORD: Color32 = Color32::from_rgb(0xcf, 0xcd, 0xc3);
const BACK: Color32 = Color32::from_rgb(0x14, 0x14, 0x14);

/// Points on screen.
struct Size { long: f32, thick: f32, gap: f32, apart: f32, dot: f32, word: f32, lift: f32, named: bool }
const LARGE: Size = Size { long: 124., thick: 12., gap: 14., apart: 40., dot: 3.2, word: 13., lift: 7., named: true };
const SMALL: Size = Size { long: 50., thick: 7., gap: 7., apart: 14., dot: 2.2, word: 11., lift: 4., named: false };

impl Size {
    /// Several 3D views share the window: each gets the small bars without names.
    fn of(rect: Rect) -> &'static Self {
        if rect.width() < 560. || rect.height() < 480. { &SMALL } else { &LARGE }
    }
}

type Body = [Vec3; 9];
const MISSING: Vec3 = v3(f32::NAN, f32::NAN, f32::NAN);
const NONE: i64 = i64::MIN;

struct Points {
    first: i64,
    rate: f64,
    rest: [(usize, Vec3); 9],
    /// Written once by the pose threads. A take of 35,000 frames needs 4 MB.
    slots: Box<[OnceLock<Body>]>,
}

/// Nothing is made before the bars are on screen, and nothing stays when they are switched off.
enum State {
    Off,
    /// The next free pose thread makes the points.
    Asked,
    Making,
    /// None for a body without legs.
    Ready(Option<Arc<Points>>),
}

struct Shared {
    state: Mutex<State>,
    /// The drawn frame whose neighbours are still missing.
    wanted: AtomicI64,
    /// A picture for a file waits for them.
    urgent: AtomicBool,
}

/// Leg points of the whole take. The bars follow the movement around the drawn frame, so that they
/// neither tremble nor jump.
#[derive(Clone, Default)]
pub struct Track(Option<Arc<Shared>>, Option<u16>);

/// The draft rounds halves up.
fn round(x: f64) -> i64 { (x + 0.5).floor() as i64 }

fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let x = ((x - a) / (b - a)).clamp(0., 1.);
    x * x * (3. - 2. * x)
}

impl Points {
    fn new(model: &Model, first: i64, count: usize, rate: f64) -> Option<Self> {
        let mut rest = [(0, MISSING); 9];
        for (point, name) in rest.iter_mut().zip(NAMES) {
            let joint = model.joints.iter().position(|j| j.name == name)?;
            *point = (joint, Vec3::from_arr(model.joints[joint].position));
        }
        // The foremost point that the toes carry alone.
        for toe in [4, 8] {
            let joint = rest[toe].0;
            let tip = model.vertices.iter().filter(|v| v.joints.into_iter().zip(v.weights)
                .any(|(j, w)| j as usize == joint && w > 58000. / 65535.))
                .max_by(|a, b| a.position[2].total_cmp(&b.position[2]));
            if let Some(tip) = tip { rest[toe].1 = Vec3::from_arr(tip.position); }
        }
        Some(Self { first, rate: tak_core::playback::valid_rate(rate), rest,
            slots: (0..count).map(|_| OnceLock::new()).collect() })
    }

    fn put(&self, frame: i64, pose: &Pose) {
        let Some(slot) = self.slots.get(frame.wrapping_sub(self.first) as usize) else { return };
        slot.get_or_init(|| self.rest.map(|(joint, p)| {
            if !pose.visible.get(joint).is_some_and(|&v| v) { return MISSING; }
            let m = &pose.matrices[joint];
            let row = |k: usize| m[k][0] * p.x + m[k][1] * p.y + m[k][2] * p.z + m[k][3];
            v3(row(0), row(1), row(2))
        }));
    }
}

impl Track {
    /// Installed once before drawing, so every pane sees the same completed step.
    pub(crate) fn auto_step(&self) -> Option<u16> { self.1 }

    pub(crate) fn set_auto_step(&mut self, step: Option<u16>) { self.1 = step; }

    /// Zero selects this take's automatic step. Never substitute a manual step while waiting.
    pub(crate) fn step(&self, choice: u16) -> Option<u16> {
        if choice == 0 { self.auto_step() } else { Some(choice) }
    }

    pub(super) fn off() -> Self { Self::with(State::Off) }

    fn with(state: State) -> Self {
        Self(Some(Arc::new(Shared { state: Mutex::new(state), wanted: AtomicI64::new(NONE), urgent: AtomicBool::new(false) })), None)
    }

    fn points(&self) -> Option<Arc<Points>> {
        match &*self.0.as_ref()?.lock() { State::Ready(points) => points.clone(), _ => None }
    }

    /// Joint Bars is off.
    pub(crate) fn release(&self) {
        let Some(shared) = &self.0 else { return };
        let mut state = shared.lock();
        if matches!(*state, State::Off) { return; }
        shared.wanted.store(NONE, Ordering::Relaxed);
        shared.urgent.store(false, Ordering::Relaxed);
        crate::platform::work_queue::drop_later(Some(std::mem::replace(&mut *state, State::Off)));
    }

    /// Makes the points when the bars were just switched on, from the poses that are already there:
    /// first those around the drawn frame. False when there is nothing to do.
    pub(super) fn make<'a>(&self, model: &Model, first: i64, count: usize, rate: f64,
        pose: impl Fn(i64) -> Option<&'a Pose>) -> bool {
        let Some(shared) = &self.0 else { return false };
        match &mut *shared.lock() { state @ State::Asked => *state = State::Making, _ => return false }
        let points = Points::new(model, first, count, rate).map(Arc::new);
        let fill = |frames: &mut dyn Iterator<Item = i64>| if let Some(points) = &points {
            for i in frames { if let Some(pose) = pose(i) { points.put(i, pose); } }
        };
        let wanted = shared.wanted.load(Ordering::Relaxed);
        if let Some(points) = points.as_ref().filter(|_| wanted != NONE) { fill(&mut points.missing(wanted)); }
        match &mut *shared.lock() { state @ State::Making => *state = State::Ready(points.clone()), _ => return true }
        fill(&mut (first..first + count as i64));
        true
    }

    pub(super) fn put(&self, frame: i64, pose: &Pose) {
        if let Some(points) = self.points() { points.put(frame, pose); }
    }

    /// The next pose that the bars on screen need, nearest first. Without `all` only the six
    /// moments that carry most of the place, so that poses for jumps are not held up.
    pub(super) fn next(&self, all: bool, claimed: impl Fn(i64) -> bool) -> Option<i64> {
        let shared = self.0.as_ref()?;
        let frame = shared.wanted.load(Ordering::Relaxed);
        if frame == NONE { return None; }
        let points = self.points()?;
        if all || shared.urgent.load(Ordering::Relaxed) { return points.missing(frame).find(|&i| !claimed(i)); }
        STEPS.iter().map(|q| frame + round(q * CALM * points.rate)).find(|&i| points.empty(i) && !claimed(i))
    }

    /// Every pose that decides the place of the bars is there. Asks for them when not.
    fn settled(&self, frame: i64) -> bool {
        let Some(shared) = &self.0 else { return true };
        let points = match &mut *shared.lock() {
            State::Ready(points) => Some(points.clone()),
            state => { if matches!(state, State::Off) { *state = State::Asked; } None }
        };
        let done = points.is_some_and(|points| points.is_none_or(|points| points.missing(frame).next().is_none()));
        shared.wanted.store(if done { NONE } else { frame }, Ordering::Relaxed);
        if done { shared.urgent.store(false, Ordering::Relaxed); }
        done
    }

    /// The same for a picture that goes into a file. It gets these poses before all others.
    pub(crate) fn ready_for_file(&self, frame: i64) -> bool {
        let done = self.settled(frame);
        if let Some(shared) = self.0.as_ref().filter(|_| !done) { shared.urgent.store(true, Ordering::Relaxed); }
        done
    }

    fn support(&self, frame: i64) -> Option<Support> { self.points()?.support(frame) }
}

impl Shared {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> { self.state.lock().unwrap_or_else(PoisonError::into_inner) }
}

impl Points {
    fn missing(&self, frame: i64) -> impl Iterator<Item = i64> + '_ {
        let reach = round(2. * CALM * self.rate) + round(2.5 * TURN * self.rate);
        (0..=reach).flat_map(move |d| [frame - d, frame + d])
            .filter(|&i| self.empty(i))
    }

    fn empty(&self, frame: i64) -> bool {
        self.slots.get(frame.wrapping_sub(self.first) as usize).is_some_and(|slot| slot.get().is_none())
    }

    /// Counted from the first frame. A pose still being worked out is filled in from its neighbours.
    fn at(&self, index: i64) -> Body {
        let get = |i: i64| usize::try_from(i).ok().and_then(|i| self.slots.get(i)?.get());
        if let Some(body) = get(index) { return *body; }
        let step = ((self.rate / 10.) as i64).max(1);
        let near = |way: i64| (1..=step).find_map(|d| get(index + way * d).map(|body| (d as f32, body)));
        match (near(-1), near(1)) {
            (Some((a, before)), Some((b, after))) =>
                std::array::from_fn(|k| before[k] + (after[k] - before[k]) * (a / (a + b))),
            (Some((_, body)), None) | (None, Some((_, body))) => *body,
            (None, None) => [MISSING; 9],
        }
    }

    fn support(&self, frame: i64) -> Option<Support> {
        let index = frame - self.first;
        let end = self.slots.len() as i64 - 1;
        if !(0..=end).contains(&index) { return None; }
        // Direction from the right to the left hip on the floor, averaged over time.
        let across = |at: i64| {
            let mut sum = [0_f32; 2];
            for q in (-10..=10).map(|q| f64::from(q) * 0.25) {
                let p = self.at(round(at as f64 + q * TURN * self.rate).clamp(0, end));
                let d = p[1] - p[5];
                let w = (-q * q / 2.).exp() as f32;
                if d.is_finite() { sum = [sum[0] + w * d.x, sum[1] + w * d.z]; }
            }
            let long = sum[0].hypot(sum[1]);
            if long > 0. { sum.map(|x| x / long) } else { sum }
        };
        // The pelvis on the floor without its bobbing and swaying.
        let travel = |at: i64| {
            let reach = round(self.rate * TRAVEL).max(1);
            let (mut sum, mut all) = (v3(0., 0., 0.), 0.);
            for k in -reach..=reach {
                let p = self.at((at + k).clamp(0, end))[0];
                let w = (-4. * (k * k) as f64 / (reach * reach) as f64).exp() as f32;
                if p.is_finite() { sum = sum + v3(p.x, 0., p.z) * w; all += w; }
            }
            if all > 0. { sum * (1. / all) } else { sum }
        };
        let (here, now) = (self.at(index), travel(index));
        let taps = STEPS.map(|q| {
            let at = index + round(q * CALM * self.rate);
            if !(0..=end).contains(&at) { return None; }
            // Both legs at another moment, as if the body stood where it stands now.
            let (body, shift) = (self.at(at), now - travel(at));
            Some(Tap { weight: (-q * q / 2.).exp() as f32, across: across(at),
                legs: [1, 5].map(|k| std::array::from_fn(|j| body[k + j] + shift)) })
        });
        Some(Support { here, across: across(index), middle: v3(now.x, here[0].y, now.z), taps })
    }
}

struct Tap { weight: f32, across: [f32; 2], legs: [[Vec3; 4]; 2] }

/// The movement around one frame, before any camera.
struct Support { here: Body, across: [f32; 2], middle: Vec3, taps: [Option<Tap>; 7] }

/// A leg on screen, with points between the joints and the thickness there.
struct Leg { joints: [Pos2; 4], round: [(Pos2, f32); 10] }

impl Leg {
    fn new(view: &View, points: [Vec3; 4]) -> Option<Self> {
        if !points.iter().all(|p| p.is_finite()) { return None; }
        let seen = points.map(|p| view.project(p).map(|p| p.0));
        // Close to the body a part can lie behind the camera. There the leg ends where it passes the camera.
        let passes = |front: usize, behind: usize| Some(view.project_segment(points[front], points[behind])?.1);
        let mut joints = [Pos2::ZERO; 4];
        for (k, joint) in joints.iter_mut().enumerate() {
            *joint = seen[k].or_else(|| (0..k).rev().find(|&i| seen[i].is_some()).and_then(|i| passes(i, i + 1)))
                .or_else(|| (k + 1..4).find(|&i| seen[i].is_some()).and_then(|i| passes(i, i - 1)))?;
        }
        Some(Self { joints, round: std::array::from_fn(|i| {
            let (k, t) = (i / 3, (i % 3) as f32 / 3.);
            let next = (k + 1).min(3);
            (joints[k].lerp(joints[next], t), THICK[k] + t * (THICK[next] - THICK[k]))
        }) })
    }
}

#[derive(Clone, Copy)]
struct Place {
    joint: Pos2,
    /// Where the thin line meets the bar.
    end: Pos2,
    /// Middle of the bar.
    at: Pos2,
    /// 1 fills to the right, -1 to the left, away from the body.
    side: f32,
    /// 0 solid line, 1 dashed: the farther leg.
    hidden: f32,
    /// 0 to 1. A bar fades away while its joint leaves the picture.
    shown: f32,
}

/// Points on screen per metre at the body.
fn scale(view: &View, support: &Support) -> f32 {
    view.focal_px / view.orthographic_distance().unwrap_or_else(|| (support.middle - view.eye).dot(view.forward))
}

fn places(support: &Support, view: &View, metre: f32, rect: Rect, size: &Size) -> [Option<Place>; 6] {
    let Size { long, thick, gap, apart, .. } = *size;
    #[derive(Clone, Copy, Default)]
    struct Sum { at: egui::Vec2, way: egui::Vec2, side: f32, weight: f32 }
    let mut sums = [Sum::default(); 6];
    for tap in support.taps.iter().flatten() {
        // Seen from the front the left leg is on the right of the picture, from behind on the left.
        // In between, at 112 to 128° from the front, the left bars pass above and the right bars
        // below their joints.
        let facing = tap.across[0] * view.right.x + tap.across[1] * view.right.z;
        let glide = PI * smooth(112., 128., facing.clamp(-1., 1.).acos().to_degrees());
        let legs = tap.legs.map(|points| Leg::new(view, points));
        for (i, sum) in sums.iter_mut().enumerate() {
            let (left, level) = (i < 3, i % 3);
            let Some(own) = &legs[usize::from(!left)] else { continue };
            let (joint, hip, ankle) = (own.joints[level], own.joints[0], own.joints[2]);
            // A raised leg turns the offset: beside a hanging leg, above or below a level one.
            let lean = (hip.x - ankle.x).atan2((ankle.y - hip.y).max(0.) + 0.12 * metre).to_degrees();
            let angle = if left { 0. } else { PI } + glide - lean.signum() * FRAC_PI_2 * smooth(38., 72., lean.abs());
            let way = vec2(angle.cos(), -angle.sin());
            let own_thick = THICK[level] * metre;
            let mut clear = own_thick;
            for (p, r) in legs.iter().flatten().flat_map(|leg| leg.round) {
                let out = (p.x - joint.x) * way.x.signum() + r * metre;
                if out > clear {
                    clear = clear.max(out * (1. - smooth(0.05 * metre, 0.17 * metre, (p.y - joint.y).abs())));
                }
            }
            let offset = vec2(way.x * (clear + gap + long / 2.), way.y * (own_thick + gap + thick / 2.));
            sum.at += (joint.to_vec2() + offset) * tap.weight;
            sum.way += way * tap.weight;
            sum.side += tap.weight * if left { glide.cos() } else { -glide.cos() };
            sum.weight += tap.weight;
        }
    }
    let mut bars = sums.map(|s| (s.weight > 0.).then(|| {
        let at = (s.at / s.weight).to_pos2();
        let at = pos2(
            at.x.max(rect.left() + long / 2. + EDGE).min(rect.right() - long / 2. - EDGE),
            at.y.max(rect.top() + TOP + thick).min(rect.bottom() - thick - EDGE),
        );
        (at, s.way / s.weight, s.side / s.weight)
    }));
    // Bars of one leg make room for each other: the upper joint's bar gives way upward, the lower
    // one's downward.
    for (a, b) in [(0, 1), (1, 2), (0, 2), (3, 4), (4, 5), (3, 5)] {
        let (Some((p, p_way, _)), Some((q, q_way, _))) = (bars[a], bars[b]) else { continue };
        let push = (apart - (q.y - p.y)).max(0.) * (1. - smooth(long - 4., long + 14., (p.x - q.x).abs()));
        let up = (1. - (p_way.y + q_way.y) / 2.) / 2.;
        bars[a].as_mut().unwrap().0.y -= push * up;
        bars[b].as_mut().unwrap().0.y += push * (1. - up);
    }
    let deep = -(support.across[0] * view.forward.x + support.across[1] * view.forward.z); // > 0: the left leg is nearer
    std::array::from_fn(|i| {
        let (at, way, side) = bars[i]?;
        let (joint, _) = view.project(support.here[if i < 3 { 1 + i } else { 2 + i }])?;
        // A joint outside the picture has no bar. Those of the others stay where they are: the
        // places above count all joints. Over the last points to the edge the bar fades.
        let inside = (joint.x - rect.left()).min(rect.right() - joint.x).min(joint.y - rect.top()).min(rect.bottom() - joint.y);
        let shown = smooth(0., 2. * thick, inside);
        if shown <= 0. { return None; }
        Some(Place { joint, end: at - vec2(way.x * long, way.y * thick) / 2., at, side, shown,
            hidden: smooth(0.35, 0.6, if i < 3 { -deep } else { deep }) })
    })
}

/// Where the white part starts and how long it is. It fills away from the body.
fn filled(side: f32, speed: f32, size: &Size, full: f32) -> (f32, f32) {
    let long = size.long * (speed / full).min(1.);
    ((1. - side) / 2. * (size.long - long), long)
}

/// The text over a bar. Small bars carry only a speed that does not fit them.
fn word(joint: usize, speed: f32, size: &Size, full: f32) -> String {
    if !speed.is_finite() || (!size.named && speed <= full) { return String::new(); }
    let over = if speed > full { "+" } else { "" };
    let value = format!("{over}{}°/s", (speed / 10.).round() * 10.);
    if !size.named { return value; }
    if joint >= 6 { return format!("{} {value}", JOINTS[joint]); }
    let (side, name) = JOINTS[joint].split_at(1);
    format!("{side} {name} {value}")
}

/// `at` is the middle of the base line. With `edge` the letters get a dark rim.
fn text(painter: &egui::Painter, shapes: &mut Vec<Shape>, at: Pos2, text: &str, size: f32, color: Color32, edge: bool) {
    let galley = painter.layout_no_wrap(text.to_owned(), egui::FontId::proportional(size), color);
    let Some(base) = galley.rows.first().and_then(|row| row.glyphs.first()).map(|glyph| glyph.pos.y) else { return };
    let ppp = painter.ctx().pixels_per_point();
    let snap = |x: f32| (x * ppp).round() / ppp;
    let corner = pos2(snap(at.x - galley.size().x / 2.), snap(at.y - base));
    if edge {
        let (far, slant) = (snap(1.5), (1.5 * 0.707 * ppp).round().max(1.) / ppp);
        for (x, y) in [(far, 0.), (-far, 0.), (0., far), (0., -far), (slant, slant), (slant, -slant), (-slant, slant), (-slant, -slant)] {
            shapes.push(egui::epaint::TextShape::new(corner + vec2(x, y), galley.clone(), BACK).with_override_text_color(BACK).into());
        }
    }
    shapes.push(Shape::galley(corner, galley, color));
}

/// Keep both gauges in one column. Prefer the right, and keep that pane's last side
/// until the column no longer fits. A few points of extra room prevent oscillation.
fn upper(joints: [Option<Pos2>; 2], legs: &[Option<Place>; 6], rect: Rect, metre: f32, size: &Size,
    markers: impl Iterator<Item = (Pos2, f32)> + Clone, previous: Option<f32>) -> [Option<Place>; 2] {
    let Some(first) = joints.into_iter().flatten().next() else { return [None; 2] };
    let Size { long, thick, gap, apart, .. } = *size;
    let top = rect.top() + TOP + thick;
    let bottom = rect.bottom() - thick - EDGE;
    let row = |i: usize| joints[i].unwrap_or(first).y - [0.7, 1.7][i] * gap;
    let column = |side: f32| {
        // In outward coordinates the two pane edges have the same meaning on either side.
        let outside = joints.iter().flatten().map(|p| side * p.x).fold(f32::NEG_INFINITY, f32::max);
        let edge = if side > 0. { rect.right() } else { -rect.left() } - EDGE - long;
        let clearance = (0.3 * metre).max(gap * 4.);
        let mut start = (outside + clearance + gap).min(edge);
        let room = edge - outside - 4. * gap;
        // Each shift can meet another leg or marker. Refit both rows at the new
        // column. Move only outward, at least one gap per pass, up to the edge.
        loop {
            let mut ys = [row(0).max(top + apart).min(bottom), row(1).max(top).min(bottom)];
            let mut required = start;
            for leg in legs.iter().flatten() {
                let dx = (side * leg.at.x - start - long / 2.).abs();
                let limit = leg.at.y - apart + smooth(long + 4., long + gap, dx) * rect.height();
                ys[0] = ys[0].min(limit).max(top + apart);
                if limit < top + apart && dx < long + 4. {
                    required = required.max(side * leg.at.x + long / 2. + gap);
                }
            }
            // Lift the leader over a marker when there is space. Near the
            // anatomical endpoint the marker takes priority over the line.
            for i in 0..2 {
                if i == 1 { ys[1] = ys[1].min(ys[0] - apart); }
                let Some(joint) = joints[i] else { continue };
                let width = side * start - joint.x;
                let floor = if i == 0 { top + apart } else { top };
                let mut lifted = ys[i];
                for (p, radius) in markers.clone() {
                    let t = (p.x - joint.x) / width;
                    if !(0.2..=1.).contains(&t) { continue; }
                    let y = joint.y + (ys[i] - joint.y) * t;
                    let pad = radius + 2.;
                    if (p.y - y).abs() < pad {
                        lifted = lifted.min(joint.y + (p.y - pad - joint.y) / t);
                    }
                }
                ys[i] = lifted.max(ys[i] - 1.5 * gap).max(floor);
            }
            let label = if size.named { size.lift + size.word } else { 0. };
            for (p, radius) in markers.clone() {
                let x = side * p.x;
                let pad = radius + 4.;
                if x + pad <= start || x - pad >= start + long { continue; }
                if ys.iter().any(|y| p.y >= y - thick / 2. - label - pad && p.y <= y + thick / 2. + pad) {
                    required = required.max(x + pad);
                }
            }
            if required <= start { return (room, start, ys); }
            if required > edge { return (room.min(edge - required), start, ys); }
            start = required.max(start + gap).min(edge);
        }
    };
    let side = previous.unwrap_or(1.);
    let (room, start, ys) = column(side);
    let (side, start, ys) = if room < 0. {
        let (other, x, y) = column(-side);
        if other >= gap || (previous.is_none() && other > room) { (-side, x, y) } else { (side, start, ys) }
    } else { (side, start, ys) };
    std::array::from_fn(|i| {
        let joint = joints[i]?;
        let end = pos2(side * start, ys[i]);
        Some(Place { joint, end, at: end + vec2(side * long / 2., 0.), side, hidden: 0., shown: 1. })
    })
}

/// Belongs to the body that was really drawn. Shapes only, so a click goes to the scene.
pub(crate) fn paint(painter: &egui::Painter, view: &View, rect: Rect, scene: &SceneFrame,
    pane: egui::Id, choice: u16, markers: impl Iterator<Item = (Pos2, f32)> + Clone) {
    let Some(full) = scene.legs.step(choice) else { return };
    let (frame, activity) = scene.drawn(painter.ctx());
    if !scene.legs.settled(frame) {
        painter.ctx().request_repaint_after(std::time::Duration::from_millis(30));
    }
    let Some(support) = scene.legs.support(frame) else { return };
    let metre = scale(view, &support);
    if !metre.is_finite() || metre <= 0. { return; }
    let size = Size::of(rect);
    // The picture on screen can be from before the speeds were there.
    if activity.generation.speeds != scene.activity.generation.speeds { return; }
    let mut legs = places(&support, view, metre, rect, size);
    // A pending body picture must never keep a reading across a new gap.
    let valid = |i: usize| activity.speeds[i].is_finite() && scene.activity.speeds[i].is_finite();
    for (i, place) in legs.iter_mut().enumerate() {
        if !valid(i) { *place = None; }
    }
    let joints = std::array::from_fn(|i| {
        if !valid(6 + i) || !Vec3::from_arr(scene.activity.anchors[i]).is_finite() { return None; }
        let (at, _) = view.project(Vec3::from_arr(activity.anchors[i]))?;
        rect.contains(at).then_some(at)
    });
    let id = pane.with(("joint_bars_side", scene.file_id));
    let previous = painter.ctx().data(|d| d.get_temp::<f32>(id));
    let pair = upper(joints, &legs, rect, metre, size, markers, previous);
    if let Some(place) = pair.iter().flatten().next() {
        painter.ctx().data_mut(|d| d.insert_temp(id, place.side));
    }
    let mut shapes = Vec::with_capacity(160);
    for (i, place) in legs.into_iter().chain(pair).enumerate() {
        let Some(place) = place else { continue };
        gauge(painter, &mut shapes, i, place, activity.speeds[i], size, f32::from(full));
        let mut painter = painter.clone();
        painter.multiply_opacity(place.shown);
        painter.extend(shapes.drain(..));
    }
}

fn gauge(painter: &egui::Painter, shapes: &mut Vec<Shape>, joint: usize, place: Place, speed: f32, size: &Size, full: f32) {
    let line = [place.joint, place.end];
    shapes.push(Shape::line_segment(line, Stroke::new(3.4_f32, BACK.gamma_multiply(0.55))));
    let stroke = Stroke::new(1.2_f32, LINE);
    if place.hidden > 0. {
        Shape::dashed_line_many(&line, stroke, 6. - 2.5 * place.hidden, 3.5 * place.hidden, shapes);
    } else {
        shapes.push(Shape::line_segment(line, stroke));
    }
    shapes.push(Shape::circle_filled(place.joint, size.dot, LINE));
    shapes.push(Shape::circle_stroke(place.joint, size.dot, Stroke::new(1_f32, BACK)));

    let bar = Rect::from_center_size(place.at, vec2(size.long, size.thick));
    shapes.push(egui::epaint::RectShape::new(bar.expand(1.5), 1.5, BACK.gamma_multiply(0.85), Stroke::new(1_f32, EMPTY)).into());
    let (start, long) = filled(place.side, speed, size, full);
    if long > 0. {
        shapes.push(Shape::rect_filled(Rect::from_min_size(bar.min + vec2(start, 0.), vec2(long, size.thick)), 0., Color32::WHITE));
    }
    for (from, to) in [(bar.top() - 1., bar.top() + 1.5), (bar.bottom() + 1., bar.bottom() - 1.5)] {
        shapes.push(Shape::line_segment([pos2(place.at.x, from), pos2(place.at.x, to)], Stroke::new(1_f32, EMPTY)));
    }
    let word = word(joint, speed, size, full);
    if !word.is_empty() { text(painter, shapes, pos2(place.at.x, bar.top() - size.lift), &word, size.word, WORD, true); }
}

#[cfg(test)]
mod tests;
