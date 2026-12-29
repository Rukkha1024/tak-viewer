//! 3D Perspective view in the Motive 3 style: black background, white/grey floor grid,
//! constraint-colored markers (14 mm), marker sticks, asset name pills, cyan primary /
//! yellow secondary selection, selected-marker history trail, Motive HUD
//! ("Perspective", marker count, frame readout, axis triad).
//! Mouse (Motive): left click = select, left drag = box select (Ctrl adds), right drag =
//! orbit, middle drag = pan, wheel = zoom. A left click on a force plate (no marker there)
//! chooses / un-chooses that plate for its floating graph (`ui/graph/float.rs`).
pub mod measurement;

use super::input::{self, PrimaryNavigation};
use super::theme;
use crate::ui::scene::measurement::Measurement;
use crate::model::camera::{Camera, Preset, View};
use crate::model::body::com::Frame as ComFrame;
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, PointerButton, Pos2, Rect, Sense, Shape, Stroke, Ui};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use tak_core::geom::{v3, Vec3};
use tak_core::playback::{seconds, valid_rate};
use tak_core::tak::MarkerKind;
use tak_core::view_data::{GroupKind, ViewData};

/// Settings default marker size 14 mm -> radius 7 mm.
pub const MARKER_RADIUS_M: f32 = 0.007;
const COM_RADIUS_M: f32 = 0.035;
pub const PICK_MIN_PX: f32 = 7.0;
/// Settings default History Length 250 frames.
pub const HISTORY_FRAMES: i64 = 250;
const TRAIL_MARKER_LIMIT: usize = 8;
/// Height of the strip along the bottom of the 3D where the HUD is (axis, frame, marker count).
const HUD_BAND: f32 = 64.0;

impl SceneOptions {
    /// An empty box restores the value from each plate.
    pub(crate) fn parse_plate_value(text: &str, size: bool) -> Result<Option<f32>, String> {
        let text = text.trim();
        if text.is_empty() { return Ok(None); }
        let n = text.parse::<f64>().ok().filter(|n| (0.0..=f64::from(f32::MAX)).contains(n))
            .ok_or_else(|| "0 이상의 유한한 숫자를 써 주세요.".to_owned())?;
        if size && n > 1000.0 {
            return Err("화살표 크기는 1000 이하로 입력해 주세요.".into());
        }
        Ok(Some(n as f32))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SceneOptions {
    pub anatomy: bool,
    pub anatomy_display: crate::anatomy::panel::Display,
    pub grid: bool,
    pub axes: bool,
    pub names: bool,
    pub unlabeled: bool,
    pub sticks: bool,
    /// Draw the standard sticks of the marker set when the file stores none.
    pub standard_sticks: bool,
    pub plates: bool,
    pub plate_light: bool,
    pub force_arrow: bool,
    pub plate_numbers: bool,
    pub arrow_size: Option<f32>,
    pub minimum_force: Option<f32>,
    pub bones: bool,
    pub asset_names: bool,
    pub history: bool,
    pub marker_colors: bool,
    pub center_of_mass: bool,
    pub measurements: bool,
    /// History trail length in frames (Motive default 250).
    pub trail_frames: i64,
    /// Trail for every selected marker instead of the primary one only (captures).
    pub trail_all: bool,
}

impl Default for SceneOptions {
    fn default() -> Self {
        SceneOptions {
            anatomy: false,
            anatomy_display: Default::default(),
            grid: true,
            axes: true,
            names: false,
            unlabeled: true,
            sticks: true,
            standard_sticks: true,
            plates: true,
            plate_light: false,
            force_arrow: true,
            plate_numbers: true,
            arrow_size: None,
            minimum_force: None,
            bones: true,
            asset_names: true,
            history: true,
            marker_colors: true,
            center_of_mass: false,
            measurements: true,
            trail_frames: HISTORY_FRAMES,
            trail_all: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MarkerClick {
    #[default]
    Plain,
    Toggle,
    Add,
    Inspect,
    Ignore,
}

fn marker_click(modifiers: egui::Modifiers) -> MarkerClick {
    match (modifiers.ctrl || modifiers.command, modifiers.shift, modifiers.alt) {
        (false, false, false) => MarkerClick::Plain,
        (true, false, false) => MarkerClick::Toggle,
        (false, true, false) => MarkerClick::Add,
        (false, false, true) => MarkerClick::Inspect,
        _ => MarkerClick::Ignore,
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Drawn {
    pub camera: Camera,
    pub center: Vec3,
    pub rect: Rect,
    pub scale: f32,
    pub frame: i64,
}

#[derive(Default)]
pub struct SceneOutput {
    pub body_drawn: bool,
    pub(crate) drawn: Option<Drawn>,
    /// Drag owner and start of this view in the layer's paint list.
    pub orbit: Option<(egui::Id, usize)>,
    /// Left click without drag: Some(marker) or None (empty space).
    pub clicked: Option<Option<usize>>,
    pub marker_click: MarkerClick,
    /// Left drag finished: markers inside the box and the primary one (nearest to where
    /// the mouse was let go).
    pub box_selected: Option<(Vec<usize>, Option<usize>)>,
    /// Ctrl held for a box selection: add instead of replacing.
    pub ctrl: bool,
    pub double_clicked: Option<usize>,
    /// Right-click point: select it only if it is not already selected.
    pub context_clicked: Option<usize>,
    pub marker_menu: Option<egui::Response>,
    /// Left click without Ctrl on no marker but inside this force plate (as drawn): choose or
    /// un-choose it. `clicked` is then `Some(None)`; the marker selection stays.
    pub plate: Option<usize>,
    /// Visible anatomy structure ID, after marker priority.
    /// The clicked structure, and whether it adds to the chosen ones (Ctrl).
    pub anatomy_pick: Option<(String, bool)>,
}

fn com_ball(view: &View, center: Vec3) -> Option<(Pos2, f32, f32)> {
    let (pos, depth) = view.project(center)?;
    Some((pos, depth, view.radius_px(COM_RADIUS_M, depth)))
}

fn com_stroke(painter: &egui::Painter, view: &View, center: Vec3, floor_y: f32, ball: Option<(Pos2, f32, f32)>) {
    let floor = v3(center.x, floor_y, center.z);
    if let Some((mut start, end)) = view.project_segment(center, floor) {
        let delta = end - start;
        let length = delta.length();
        let inset = ball.map_or(0.0, |(_, _, radius)| radius);
        if length > inset {
            start += delta * (inset / length);
            painter.line_segment([start, end], Stroke::new(1.25, Color32::from_rgba_unmultiplied(255, 154, 60, 191)));
        }
    }
    if let Some((dot, _)) = view.project(floor) {
        painter.circle_filled(dot, 4.0, Color32::from_rgb(255, 154, 60));
    }
}

fn paint_com_ball(painter: &egui::Painter, (pos, _, radius): (Pos2, f32, f32)) {
    painter.circle(pos, radius, Color32::from_rgba_unmultiplied(255, 154, 60, 128),
        Stroke::new(1.5, Color32::from_rgb(255, 154, 60)));
}

/// Box selection: markers whose drawn center lies inside the box from `from` to `to`
/// (either drag direction), in index order, plus the one nearest to `to` (primary).
pub fn pick_in_box(projected: &[Projected], from: Pos2, to: Pos2) -> (Vec<usize>, Option<usize>) {
    let rect = Rect::from_two_pos(from, to);
    let inside: Vec<&Projected> = projected.iter().filter(|p| rect.contains(p.pos)).collect();
    let primary = inside
        .iter()
        .min_by(|a, b| a.pos.distance(to).partial_cmp(&b.pos.distance(to)).unwrap_or(std::cmp::Ordering::Equal))
        .map(|p| p.marker);
    let mut markers: Vec<usize> = inside.iter().map(|p| p.marker).collect();
    markers.sort_unstable();
    (markers, primary)
}

/// A left drag shorter than this (both ways) counts as a click (long press without moving).
const BOX_MIN_PX: f32 = 3.0;

pub struct Projected {
    pub marker: usize,
    pub pos: Pos2,
    pub depth: f32,
    pub radius: f32,
}

/// Marker under `pointer`: nearest projected center within its radius (min PICK_MIN_PX);
/// ties -> nearer to the camera.
pub fn pick(projected: &[Projected], pointer: Pos2) -> Option<usize> {
    let mut best: Option<(f32, f32, usize)> = None;
    for p in projected {
        let d = p.pos.distance(pointer);
        if d <= p.radius.max(PICK_MIN_PX) {
            let better = match best {
                None => true,
                Some((bd, bz, _)) => d < bd - 0.5 || ((d - bd).abs() <= 0.5 && p.depth < bz),
            };
            if better {
                best = Some((d, p.depth, p.marker));
            }
        }
    }
    best.map(|(_, _, m)| m)
}

pub fn project_markers(view: &View, data: &ViewData, frame: i64, opts: &SceneOptions, selected: &BTreeSet<usize>) -> Vec<Projected> {
    let mut out = Vec::new();
    for (i, m) in data.markers.iter().enumerate() {
        if m.kind == MarkerKind::Unlabeled && !opts.unlabeled && !selected.contains(&i) {
            continue;
        }
        if let Some(p) = m.position(frame) {
            if let Some((pos, depth)) = view.project(p) {
                let radius = view.radius_px(MARKER_RADIUS_M, depth).clamp(2.2, 40.0);
                out.push(Projected { marker: i, pos, depth, radius });
            }
        }
    }
    out
}

fn line3(painter: &egui::Painter, view: &View, a: Vec3, b: Vec3, stroke: Stroke) {
    if let Some((pa, pb)) = view.project_segment(a, b) {
        painter.line_segment([pa, pb], stroke);
    }
}

/// Floor grid on y = 0: Motive default 6 m x 6 m, widened to cover the take.
/// Strong lines every 1 m, faint subdivisions every 0.25 m.
fn grid(painter: &egui::Painter, view: &View, bounds: Option<(Vec3, Vec3)>) {
    let (mut lo_x, mut hi_x, mut lo_z, mut hi_z) = (-3.0f32, 3.0f32, -3.0f32, 3.0f32);
    if let Some((lo, hi)) = bounds {
        lo_x = lo_x.min((lo.x - 1.0).floor());
        hi_x = hi_x.max((hi.x + 1.0).ceil());
        lo_z = lo_z.min((lo.z - 1.0).floor());
        hi_z = hi_z.max((hi.z + 1.0).ceil());
    }
    let (lo_x, hi_x, lo_z, hi_z) = (lo_x.max(-40.0), hi_x.min(40.0), lo_z.max(-40.0), hi_z.min(40.0));
    let minor = Stroke::new(1.0_f32, theme::GRID_MINOR);
    let major = Stroke::new(1.0_f32, theme::GRID_MAJOR);
    for pass_major in [false, true] {
        let mut k = 0;
        loop {
            let x = lo_x + k as f32 * 0.25;
            if x > hi_x + 1e-3 {
                break;
            }
            let is_major = k % 4 == 0;
            if is_major == pass_major {
                line3(painter, view, v3(x, 0.0, lo_z), v3(x, 0.0, hi_z), if is_major { major } else { minor });
            }
            k += 1;
        }
        let mut k = 0;
        loop {
            let z = lo_z + k as f32 * 0.25;
            if z > hi_z + 1e-3 {
                break;
            }
            let is_major = k % 4 == 0;
            if is_major == pass_major {
                line3(painter, view, v3(lo_x, 0.0, z), v3(hi_x, 0.0, z), if is_major { major } else { minor });
            }
            k += 1;
        }
    }
}

fn axes(painter: &egui::Painter, view: &View) {
    let o = v3(0.0, 0.0, 0.0);
    line3(painter, view, o, v3(0.5, 0.0, 0.0), Stroke::new(2.0_f32, theme::AXIS_X));
    line3(painter, view, o, v3(0.0, 0.5, 0.0), Stroke::new(2.0_f32, theme::AXIS_Y));
    line3(painter, view, o, v3(0.0, 0.0, 0.5), Stroke::new(2.0_f32, theme::AXIS_Z));
}

/// HUD coordinate axis, lower-left (Motive default on). `bottom` = lower edge it sits on.
fn gizmo(painter: &egui::Painter, view: &View, rect: Rect, bottom: f32) {
    let origin = pos2(rect.left() + 34.0, bottom - 30.0);
    let len = 20.0;
    let mut axes = [
        (v3(1.0, 0.0, 0.0), theme::AXIS_X, "X"),
        (v3(0.0, 1.0, 0.0), theme::AXIS_Y, "Y"),
        (v3(0.0, 0.0, 1.0), theme::AXIS_Z, "Z"),
    ]
    .map(|(d, c, n)| (view.gizmo_dir(d), c, n));
    axes.sort_by(|a, b| b.0 .2.partial_cmp(&a.0 .2).unwrap_or(std::cmp::Ordering::Equal));
    for ((x, y, _), color, name) in axes {
        let tip = origin + vec2(x, y) * len;
        painter.line_segment([origin, tip], Stroke::new(1.5_f32, color));
        painter.text(origin + vec2(x, y) * (len + 7.0), Align2::CENTER_CENTER, name, FontId::proportional(10.0), color);
    }
}

/// A force plate as drawn on screen (all four corners in front of the camera).
pub struct PlateQuad {
    pub plate: usize,
    pub corners: [Pos2; 4],
}

/// The plate whose drawn quad holds `pointer` (the first one when quads overlap on screen).
pub fn pick_plate(quads: &[PlateQuad], pointer: Pos2) -> Option<usize> {
    let inside = |c: &[Pos2; 4]| {
        // Convex quad: the point is on the same side of all four edges.
        let side = |k: usize| (c[(k + 1) % 4] - c[k]).x * (pointer - c[k]).y - (c[(k + 1) % 4] - c[k]).y * (pointer - c[k]).x;
        let s = [side(0), side(1), side(2), side(3)];
        // Two triangles give the signed area. An edge-on plate has no interior.
        let area = |a: Pos2, b: Pos2| {
            let (a, b) = (a - c[0], b - c[0]);
            a.x * b.y - a.y * b.x
        };
        if area(c[1], c[2]) + area(c[2], c[3]) == 0.0 {
            return false;
        }
        s.iter().all(|&v| v >= 0.0) || s.iter().all(|&v| v <= 0.0)
    };
    quads.iter().find(|q| inside(&q.corners)).map(|q| q.plate)
}

#[cfg(test)]
fn plate_digit_extent(number: u32) -> (f32, f32) {
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
    let view = Camera { preset: Preset::Top, distance: 2.0, pivot: Vec3::default(), ..Camera::default() }.view(rect);
    let corners = [v3(-0.2,0.0,-0.3), v3(0.2,0.0,-0.3), v3(0.2,0.0,0.3), v3(-0.2,0.0,0.3)];
    let out = egui::Context::default().run(egui::RawInput { screen_rect: Some(rect), ..Default::default() }, |ctx| {
        plate_number(&ctx.layer_painter(egui::LayerId::background()), &view, corners, number);
    });
    let mut bounds = Rect::NOTHING;
    for item in out.shapes { bounds = bounds.union(item.shape.visual_bounding_rect()); }
    let scale = view.project(v3(1.,0.,0.)).unwrap().0.x - rect.center().x;
    ((bounds.left() - rect.center().x) / scale, (bounds.right() - rect.center().x) / scale)
}

#[test]
fn plate_number_one_has_no_wide_foot() {
    let (left, right) = plate_digit_extent(1);
    assert!(left < 0.0 && right > 0.0 && right - left < 0.11, "{left} {right}");
}

#[test]
fn plate_number_two_keeps_bend_close_to_center() {
    let (left, right) = plate_digit_extent(2);
    assert!(left < 0.0 && right > 0.0 && right < 0.08, "{left} {right}");
}

/// Project every point so digits stay on the plate.
fn plate_number(painter: &egui::Painter, view: &View, c: [Vec3; 4], number: u32) {
    // Each row joins the two edges of the stroke in the plate plane, in tenths
    // of a grid step. Project both edges so a low camera foreshortens the ink.
    const ONE: &[[i8; 4]] = &[
        [-28,-43,-24,-31], [2,-75,2,-56], [14,-75,2,-56], [14,75,2,75],
    ];
    const TWO: &[[i8; 4]] = &[
        [-34,-41,-22,-40], [-33,-55,-20,-51], [-28,-70,-16,-60],
        [-19,-80,-9,-66], [-8,-85,-4,-69], [3,-85,3,-69],
        [15,-82,11,-65], [24,-74,17,-60], [30,-63,20,-54],
        [33,-52,21,-48], [33,-40,21,-40], [31,-26,17,-25],
        [27,-14,12,-15], [19,0,1,0], [7,18,-12,18],
        [-5,34,-23,34], [-14,46,-30,46], [-19,58,-34,58],
        [-19,58,-34,75], [33,58,33,75],
    ];
    const DIGITS: [&[(u8, u8)]; 10] = [
        &[(3,0),(5,1),(6,3),(6,7),(5,9),(3,10),(1,9),(0,7),(0,3),(1,1),(3,0)],
        &[], &[], // ONE and TWO use paired edges.
        &[(0,1),(3,0),(5,1),(6,2),(6,3),(5,4),(3,5),(5,6),(6,7),(6,8),(5,9),(3,10),(0,9)],
        &[(5,10),(5,0),(0,7),(6,7)],
        &[(6,0),(1,0),(0,5),(3,4),(5,5),(6,6),(6,8),(5,9),(3,10),(0,9)],
        &[(5,0),(3,0),(1,2),(0,5),(0,8),(2,10),(4,10),(6,8),(6,6),(4,4),(2,4),(0,6)],
        &[(0,0),(6,0),(2,10)],
        &[(3,5),(1,4),(0,3),(0,2),(2,0),(4,0),(6,2),(6,3),(5,4),(3,5),(1,6),(0,7),(0,8),(2,10),(4,10),(6,8),(6,7),(5,6),(3,5)],
        &[(1,10),(3,10),(5,8),(6,5),(6,2),(4,0),(2,0),(0,2),(0,4),(2,6),(4,6),(6,4)],
    ];
    let center = (c[0] + c[1] + c[2] + c[3]) * 0.25;
    let Some((_, depth)) = view.project(center) else { return };
    let mut across = c[2] - c[3];
    let mut down = c[2] - c[1];
    if across.x < 0.0 { across = across * -1.0; }
    if across.cross(down).y > 0.0 { down = down * -1.0; }
    let digits = number.to_string();
    let width = 10.0 * digits.len() as f32 - 4.0;
    let unit = (across.length() * 0.70 / width).min(down.length() * 0.40 / 10.0);
    let thickness = view.radius_px(unit * 1.25, depth);
    if !thickness.is_finite() || thickness < 0.5 { return; }
    let dx = across.normalized() * unit;
    let dy = down.normalized() * unit;
    let stroke = Stroke::new(thickness, Color32::from_white_alpha(175));
    for (i, ch) in digits.bytes().enumerate() {
        let x0 = i as f32 * 10.0 - width * 0.5;
        let point = |(x, y): (u8, u8)| center + dx * (x0 + x as f32) + dy * (y as f32 - 5.0);
        if matches!(ch, b'1' | b'2') {
            let rows = if ch == b'1' { ONE } else { TWO };
            let mut mesh = egui::Mesh::default();
            for &[x, y, u, v] in rows {
                for (a, b) in [(x, y), (u, v)] {
                    let p = center + dx * (x0 + 3.0 + a as f32 * 0.1) + dy * (b as f32 * 0.1);
                    let Some((pos, _)) = view.project(p) else { return };
                    if !pos.is_finite() { return; }
                    let n = mesh.vertices.len() as u32;
                    mesh.colored_vertex(pos, stroke.color);
                    if n >= 2 { mesh.add_triangle(n - 2, n - 1, n); }
                }
            }
            painter.add(Shape::mesh(mesh));
            continue;
        }
        for pair in DIGITS[(ch - b'0') as usize].windows(2) {
            line3(painter, view, point(pair[0]), point(pair[1]), stroke);
        }
    }
}

#[cfg(test)]
fn check_long_force_arrow(camera: Camera, end: Vec3) {
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
    let view = camera.view(rect);
    let out = egui::Context::default().run(egui::RawInput { screen_rect: Some(rect), ..Default::default() }, |ctx| {
        force_arrow(&ctx.layer_painter(egui::LayerId::background()), &view, camera.pivot, end);
    });
    let Some(Shape::LineSegment { points, .. }) = out.shapes.first().map(|s| &s.shape) else { panic!("missing shaft") };
    assert!(points.iter().all(|&p| rect.contains(p)), "{points:?}");
    assert!(points[1].y.abs() < 0.01, "shaft should reach upper edge");
    assert_eq!(out.shapes.len(), 1, "cone outside view");
}

#[test]
fn force_arrow_large_file_scale_reaches_view_edge() {
    let camera = Camera { preset: crate::model::camera::Preset::Front, ..Camera::default() };
    check_long_force_arrow(camera, v3(0.0, 1e20, 0.0));
}

#[test]
fn force_arrow_crossing_eye_stays_finite_and_clipped() {
    let camera = Camera { pivot: v3(0.0, 0.0, 0.0), yaw: 0.0, pitch: 0.0, distance: 1.0, ..Camera::default() };
    check_long_force_arrow(camera, v3(0.0, 1e8, 1e8));
}

/// Clip before dividing by depth. Keep both interpolation weights independent:
/// for a very long shaft one weight rounds to 1 while the other still matters.
fn arrow_shaft(view: &View, rect: Rect, start: Vec3, base: Vec3) -> Option<[Pos2; 2]> {
    let focal = f64::from(view.focal_px);
    let [mut a, mut b] = [start, base].map(|p| {
        let c = view.to_camera(p);
        [f64::from(c.x) * focal, -f64::from(c.y) * focal, f64::from(view.orthographic_distance().unwrap_or(c.z))]
    });
    if !rect.is_positive() || !a.iter().chain(&b).all(|v| v.is_finite()) { return None; }
    let lo = rect.min - view.center;
    let hi = rect.max - view.center;
    let distances = |[x, y, z]: [f64; 3]| [
        z - f64::from(crate::model::camera::NEAR),
        x - f64::from(lo.x) * z, f64::from(hi.x) * z - x,
        y - f64::from(lo.y) * z, f64::from(hi.y) * z - y,
    ];
    for plane in 0..5 {
        let da = distances(a)[plane];
        let db = distances(b)[plane];
        if da < 0.0 && db < 0.0 { return None; }
        if da >= 0.0 && db >= 0.0 { continue; }
        let hit = std::array::from_fn(|i| (da * b[i] - db * a[i]) / (da - db));
        if da < 0.0 { a = hit; } else { b = hit; }
    }
    Some([a, b].map(|[x, y, z]| {
        let p = view.center + vec2((x / z) as f32, (y / z) as f32);
        pos2(p.x.clamp(rect.left(), rect.right()), p.y.clamp(rect.top(), rect.bottom()))
    }))
}

/// The force ends at the center of the cone. Shorten the cone for very small forces.
fn force_arrow(painter: &egui::Painter, view: &View, start: Vec3, center: Vec3) {
    let delta = center - start;
    let length = f64::from(delta.x).hypot(f64::from(delta.y)).hypot(f64::from(delta.z));
    if !length.is_finite() || length <= 0.0 { return; }
    let axis = Vec3::from_arr([delta.x, delta.y, delta.z].map(|v| (f64::from(v) / length) as f32));
    let half = (0.05_f64.min(length * 0.5)) as f32;
    let base = center - axis * half;
    let color = Color32::from_rgb(248, 64, 63);
    let rect = painter.clip_rect();
    if let Some(points) = arrow_shaft(view, rect, start, base) {
        painter.line_segment(points, Stroke::new(1.6_f32, color));
    }
    let side = if axis.dot(view.right).abs() < 0.9 { view.right } else { view.up };
    let u = axis.cross(side).normalized() * (half * 0.6);
    let v = axis.cross(u);
    let Some((tip, _)) = view.project(center + axis * half) else { return };
    if !tip.is_finite() { return; }
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(tip, color);
    const SIDES: u32 = 16;
    for i in 0..SIDES {
        let (s, c) = (std::f32::consts::TAU * i as f32 / SIDES as f32).sin_cos();
        let Some((rim, _)) = view.project(base + u * c + v * s) else { return };
        if !rim.is_finite() { return; }
        mesh.colored_vertex(rim, color);
        mesh.add_triangle(0, i + 1, (i + 1) % SIDES + 1);
    }
    if rect.intersects(mesh.calc_bounds()) {
        painter.add(Shape::mesh(mesh));
    }
}

/// Force plates on the floor (optional fill with |Fz|), the chosen one with a bright edge.
/// Returns the plates as drawn (for clicks).
fn plates(painter: &egui::Painter, view: &View, data: &ViewData, frame: i64, chosen: Option<usize>, opts: &SceneOptions) -> Vec<PlateQuad> {
    // One scale for all plates, so an idle plate's noise never looks like contact.
    let global_max = if opts.plate_light {
        data.plates.iter().map(|p| p.fz_abs_max).fold(0.0f32, f32::max)
    } else { 0.0 };
    let mut quads = Vec::new();
    for (pi, p) in data.plates.iter().enumerate() {
        let mut t = 0.0;
        let idx = frame - data.start_frame;
        if global_max > 0.0 && idx >= 0 && (idx as usize) < p.fz.len() {
            let v = p.fz[idx as usize];
            if v.is_finite() {
                t = (v.abs() / global_max).clamp(0.0, 1.0);
            }
        }
        let projected: Vec<Option<(Pos2, f32)>> = p.corners.iter().map(|c| view.project(*c)).collect();
        if projected.iter().all(|x| x.is_some()) {
            let pts: Vec<Pos2> = projected.iter().map(|x| x.unwrap().0).collect();
            quads.push(PlateQuad { plate: pi, corners: [pts[0], pts[1], pts[2], pts[3]] });
            let fill = if t > 0.05 {
                let a = theme::PLATE_ACTIVE;
                Color32::from_rgba_unmultiplied(a.r(), a.g(), a.b(), (50.0 + 150.0 * t) as u8)
            } else {
                theme::PLATE_FILL
            };
            painter.add(Shape::convex_polygon(pts, fill, Stroke::NONE));
            if opts.plate_numbers {
                plate_number(painter, view, p.corners, p.number);
            }
        }
        for k in 0..4 {
            line3(painter, view, p.corners[k], p.corners[(k + 1) % 4], Stroke::new(1.5_f32, theme::PLATE_EDGE));
        }
    }
    // Last, so a neighbour's edge never covers it.
    if let Some(p) = chosen.and_then(|c| data.plates.get(c)) {
        for k in 0..4 {
            line3(painter, view, p.corners[k], p.corners[(k + 1) % 4], Stroke::new(3.0_f32, theme::PLATE_CHOSEN));
        }
    }
    if opts.force_arrow && !data.analog_pending && frame >= data.start_frame {
        let idx = (frame - data.start_frame) as usize;
        for p in &data.plates {
            if let Some((start, center)) = p.arrow(idx, opts.arrow_size, opts.minimum_force) {
                force_arrow(painter, view, start, center);
            }
        }
    }
    quads
}

fn sticks(painter: &egui::Painter, view: &View, data: &ViewData, frame: i64, standard: bool, opacity: f32) {
    sticks_in(painter, view, data, frame, standard, None, opacity);
}

/// The sticks of `data` at `frame`; a stick whose end marker is missing is not drawn. `one` =
/// one stroke for all of them (the thin lines of a laid-over file), else each in
/// its own color.
fn sticks_in(painter: &egui::Painter, view: &View, data: &ViewData, frame: i64, standard: bool, one: Option<Stroke>, opacity: f32) {
    for s in data.sticks.iter().filter(|s| standard || !s.standard) {
        let a = s.a.iter().find_map(|&m| data.markers[m].position(frame));
        let b = s.b.iter().find_map(|&m| data.markers[m].position(frame));
        if let (Some(a), Some(b)) = (a, b) {
            let mut stroke = one.unwrap_or_else(|| Stroke::new(1.6_f32, theme::color(s.color)));
            if opacity < 1. { stroke.color = stroke.color.gamma_multiply(opacity); }
            line3(painter, view, a, b, stroke);
        }
    }
}

/// Line width of the laid-over files' sticks (points).
pub const OVERLAY_STICK_W: f32 = 1.0;

fn history(painter: &egui::Painter, view: &View, data: &ViewData, m: usize, frame: i64, length: i64) {
    let length = length.max(1);
    let from = (frame - length).max(data.start_frame);
    let mut prev: Option<Vec3> = None;
    for f in from..=frame {
        let cur = data.markers[m].position(f);
        if let (Some(a), Some(b)) = (prev, cur) {
            let t = (f - from) as f32 / length as f32;
            line3(painter, view, a, b, Stroke::new(1.5_f32, theme::SELECT_SECONDARY.gamma_multiply(0.25 + 0.75 * t)));
        }
        prev = cur;
    }
}

/// A marker: one flat circle in its color, no dark rim and no highlight.
fn marker_dot(painter: &egui::Painter, center: Pos2, r: f32, color: Color32) {
    painter.circle_filled(center, r, color);
}

fn name_tag(painter: &egui::Painter, at: Pos2, text: &str, color: Color32, size: f32) {
    let galley = painter.layout_no_wrap(text.to_owned(), FontId::proportional(size), color);
    let rect = Rect::from_min_size(at, galley.size()).expand2(vec2(3.0, 1.0));
    painter.rect_filled(rect, 2.0, theme::NAME_TAG_BG);
    painter.galley(at, galley, color);
}

/// Asset name pill above the skeleton (Motive "Skeleton 1" label).
fn asset_pill(painter: &egui::Painter, center: Pos2, text: &str) {
    let galley = painter.layout_no_wrap(text.to_owned(), FontId::proportional(12.5), theme::ASSET_TAG_TEXT);
    let size = galley.size();
    let rect = Rect::from_center_size(center, size + vec2(14.0, 6.0));
    painter.rect_filled(rect, 4.0, theme::ASSET_TAG_BG);
    painter.galley(rect.center() - size * 0.5, galley, theme::ASSET_TAG_TEXT);
}

/// What is drawn of a view's own file and of the files laid over it.
#[derive(Clone, Copy)]
pub struct Layers<'a> {
    pub recording: bool,
    pub playing: bool,
    pub export: bool,
    /// The view's own file: its markers (and sticks, trail, names, asset tags) are drawn.
    pub own: bool,
    pub anatomy: Option<&'a crate::anatomy::SceneFrame>,
    /// The laid-over files shown, each with its frame: markers as rings, sticks as thin lines.
    pub overlays: [Option<(&'a ViewData, i64)>; 2],
}

impl Default for Layers<'_> {
    fn default() -> Self {
        Layers { own: true, overlays: [None; 2], anatomy: None, playing: false, export: false, recording: false }
    }
}

/// A marker of a file laid over the view: a ring, same radius as a dot.
fn overlay_ring(painter: &egui::Painter, center: Pos2, r: f32, color: Color32) {
    painter.circle_stroke(center, r, Stroke::new(OVERLAY_RING_W, color));
}

/// Line width of an overlay ring (points).
pub const OVERLAY_RING_W: f32 = 1.5;

fn trail_markers(selected: &BTreeSet<usize>) -> impl Iterator<Item = usize> + '_ {
    selected.iter().copied().take(TRAIL_MARKER_LIMIT)
}

fn show_marker_name(names: bool, selected: bool, labeled: bool, hovered: bool) -> bool {
    hovered || (names && (selected || labeled))
}

/// Draw the 3D into `rect` and take the mouse in the space `ui` has left and in `row`. `rect`
/// may reach above that space (a view alone in its place is drawn over its tab row,
/// `TakViewerApp::scene_tab`); `row` = the part of that tab row right of the name tag, where
/// the 3D takes the mouse too (`Rect::NOTHING` = none; the tab under the name tag keeps its own).
/// `tag` = size of the name tag at its top-left corner, kept free of HUD text (zero = none).
/// `covers` = the open floating graphs over this 3D (`ui/graph/float.rs`): HUD items at the
/// bottom that one would hide are drawn just above it. `plate` = the chosen force plate
/// (bright edge). `layers` = whether this file's markers are shown (hidden ones are not drawn and
/// cannot be clicked: no sticks, trail, names or asset tags either) and the files laid over it, at
/// their frames: markers as rings and thin sticks under this file's, the first white, the second
/// red (`theme::OVERLAY_COLORS`). Display only, never clicked.
#[allow(clippy::too_many_arguments)]
pub fn show(
    ui: &mut Ui,
    rect: Rect,
    row: Rect,
    tag: egui::Vec2,
    covers: &[Rect],
    data: Option<&ViewData>,
    frame: i64,
    cam: &mut Camera,
    opts: &SceneOptions,
    selected: &BTreeSet<usize>,
    primary: Option<usize>,
    measurement: Option<Measurement>,
    plate: Option<usize>,
    capture_label: Option<&str>,
    legacy_capture: bool,
    follow_target: Option<Vec3>,
    layers: Layers,
    com: Option<ComFrame>,
) -> SceneOutput {
    let (_, mut response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
    if row.is_positive() {
        // Own child ui: egui clips the mouse to the ui's clip rect, which ends below the row.
        let mut row_ui = ui.new_child(egui::UiBuilder::new().max_rect(row));
        row_ui.set_clip_rect(row);
        response = response.union(row_ui.interact(row, response.id.with("tab_row"), Sense::click_and_drag()));
    }
    show_response(ui, response, rect, tag, covers, data, frame, cam, opts, selected,
        primary, measurement, plate, capture_label, legacy_capture, follow_target, layers, com)
}

pub(crate) fn show_response(
    ui: &mut Ui, response: egui::Response, rect: Rect, tag: egui::Vec2, covers: &[Rect],
    data: Option<&ViewData>, frame: i64, cam: &mut Camera, opts: &SceneOptions,
    selected: &BTreeSet<usize>, primary: Option<usize>, measurement: Option<Measurement>,
    plate: Option<usize>, capture_label: Option<&str>, legacy_capture: bool,
    follow_target: Option<Vec3>, layers: Layers, com: Option<ComFrame>,
) -> SceneOutput {
    let mut out = SceneOutput::default();

    // Mouse (Motive): left click / left drag box = select markers, right drag = orbit
    // around the pivot, middle drag = pan, wheel = zoom.
    let delta = response.drag_delta();
    let navigation = input::primary_navigation(ui, &response);
    let primary_drag = response.dragged_by(PointerButton::Primary);
    let orbit = response.dragged_by(PointerButton::Secondary) || (primary_drag && navigation == Some(PrimaryNavigation::Orbit));
    // egui waits until it can distinguish a drag from a click. Include the first
    // few points when the drag starts, and never integrate a second time on a sizing pass.
    let delta = if ui.ctx().output(|o| o.num_completed_passes > 0) {
        egui::Vec2::ZERO
    } else if orbit && response.drag_started() {
        ui.input(|i| i.pointer.interact_pos().zip(i.pointer.press_origin()))
            .map_or(delta, |(pos, origin)| pos - origin)
    } else { delta };
    if response.dragged_by(PointerButton::Secondary) {
        let start = ui.ctx().graphics(|g| g.get(ui.layer_id()).map_or(0, |l| l.next_idx().0));
        out.orbit = ui.ctx().dragged_id().map(|id| (id, start));
    }
    if orbit && delta != egui::Vec2::ZERO {
        cam.orbit(delta.x, delta.y);
    }
    let box_id = response.id.with("box_select");
    if navigation.is_none() && response.drag_started_by(PointerButton::Primary) {
        let start = ui.input(|i| i.pointer.press_origin()).or(response.interact_pointer_pos());
        ui.data_mut(|d| d.insert_temp(box_id, start));
    }
    let box_start: Option<Pos2> = ui.data(|d| d.get_temp::<Option<Pos2>>(box_id)).flatten();
    let box_end = response.interact_pointer_pos().or_else(|| ui.input(|i| i.pointer.latest_pos()));
    let box_drag = match (box_start, box_end) {
        (Some(a), Some(b)) if navigation.is_none() && (primary_drag || response.drag_stopped_by(PointerButton::Primary)) => Some((a, b)),
        _ => None,
    };
    let box_done = response.drag_stopped_by(PointerButton::Primary);
    let box_active = response.dragged_by(PointerButton::Primary) || response.drag_started_by(PointerButton::Primary);
    if navigation.is_some() || box_done || !box_active {
        ui.data_mut(|d| d.remove::<Option<Pos2>>(box_id));
    }
    let pan = response.dragged_by(PointerButton::Middle) || (primary_drag && navigation == Some(PrimaryNavigation::Pan));
    if pan && follow_target.is_none() {
        cam.pan(delta.x, delta.y, rect);
    }
    if response.hovered() {
        let scroll = input::zoom_scroll(ui);
        if scroll != 0.0 {
            cam.zoom(scroll);
        }
    }

    // Own clip rect: `rect` can be taller than the space this ui was given.
    let mut painter = ui.painter().clone();
    painter.set_clip_rect(rect);
    painter.rect_filled(rect, 0.0, theme::VIEW_BG);
    let mut display_camera = *cam;
    display_camera.pivot = follow_target.unwrap_or(cam.pivot);
    let view = display_camera.view(rect);
    if layers.recording {
        out.drawn = Some(Drawn { camera: *cam, center: display_camera.pivot, rect, scale: view.focal_px, frame });
    }
    if opts.grid {
        grid(&painter, &view, data.and_then(|d| d.bounds));
    }
    if opts.axes {
        axes(&painter, &view);
    }
    // Camera label beside the file tags when it fits, otherwise on the next line.
    let (hud_x, hud_y, note_y) = if tag.x <= 0.0 {
        (10.0, 8.0, 26.0)
    } else if rect.width() - tag.x < 108.0 {
        (10.0, tag.y + 4.0, tag.y + 22.0)
    } else {
        (tag.x + 10.0, (tag.y - 13.0) / 2.0, tag.y + 4.0)
    };
    let hud_label = capture_label.unwrap_or_else(|| cam.preset.label());
    painter.text(rect.left_top() + vec2(hud_x, hud_y), Align2::LEFT_TOP, hud_label, FontId::proportional(13.0), theme::HUD_TEXT);
    let show_follow = cam.follow && capture_label.is_none();
    if show_follow {
        painter.text(rect.left_top() + vec2(10.0, note_y), Align2::LEFT_TOP, "Follow Selected", FontId::proportional(12.0), theme::ACCENT);
    }

    let Some(data) = data else {
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            "Use File → Open File, or drop a take here.",
            FontId::proportional(18.0),
            theme::TEXT_DIM,
        );
        gizmo(&painter, &view, rect, rect.bottom());
        return out;
    };

    // Plates hidden in the menu cannot be clicked either.
    let plate_quads = if opts.plates { plates(&painter, &view, data, frame, plate, opts) } else { Vec::new() };
    // This file's markers hidden (name tag 1 / key 1): nothing of them is drawn or clicked.
    let own = layers.own;
    let requested = layers.anatomy.filter(|a| own && a.frame.layer_visible.iter().any(|&visible| visible));
    let anatomy = requested.filter(|layer| {
        if layers.export && crate::anatomy::cpu_capture(painter.ctx()) {
            layer.renderer.paint(&painter, &layer.frame, &view, rect);
            true
        } else {
            // A held drag can have zero delta for many frames.
            let held = response.is_pointer_button_down_on() && ui.input(|i|
                i.pointer.secondary_down() || i.pointer.button_down(PointerButton::Middle));
            let moving = !layers.export && (layers.playing || layer.frame_index != frame || orbit || pan || held);
            layer.paint_live(&painter, &view, rect, frame, data.take.frame_rate, data.edit_revision, moving, layers.export)
        }
    });
    out.body_drawn = anatomy.is_some();
    let mut projected = if own { project_markers(&view, data, frame, opts, selected) } else { Vec::new() };
    if opts.anatomy_display.joint_bars {
        if let Some(scene) = anatomy.filter(|s| s.decoration.as_ref().is_some_and(|d| d.2.is_none())) {
            let _span = crate::platform::bench_timing::span("scene.joint_bars");
            crate::anatomy::bars::paint(&painter, &view, rect, scene, response.id, opts.anatomy_display.joint_scale,
                projected.iter().map(|m| (m.pos, m.radius)));
        }
    }
    let stick_opacity = if anatomy.is_some() { 0.35 } else { 1. };
    // The laid-over files' sticks, thin, under everything of this file.
    if opts.sticks {
        for ((od, of), color) in layers.overlays.into_iter().zip(theme::OVERLAY_COLORS)
            .filter_map(|(source, color)| source.map(|source| (source, color))) {
            sticks_in(&painter, &view, od, of, opts.standard_sticks, Some(Stroke::new(OVERLAY_STICK_W, color)), stick_opacity);
        }
    }
    if own && opts.sticks {
        sticks(&painter, &view, data, frame, opts.standard_sticks, stick_opacity);
        if opts.standard_sticks && data.sticks.iter().any(|s| s.standard) {
            painter.text(
                rect.left_top() + vec2(10.0, note_y + if show_follow { 16.0 } else { 0.0 }),
                Align2::LEFT_TOP,
                "Showing standard sticks (Conventional Full Body 39).",
                FontId::proportional(12.0),
                theme::TEXT_DIM,
            );
        }
    }
    if own && opts.history {
        if !legacy_capture {
            for m in trail_markers(selected) {
                history(&painter, &view, data, m, frame, HISTORY_FRAMES);
            }
        } else if opts.trail_all {
            for &m in selected {
                history(&painter, &view, data, m, frame, opts.trail_frames);
            }
        } else if let Some(m) = primary {
            history(&painter, &view, data, m, frame, opts.trail_frames);
        }
    }

    projected.sort_by(|a, b| b.depth.partial_cmp(&a.depth).unwrap_or(std::cmp::Ordering::Equal));
    let mut ball = if let Some(ComFrame::Position { center, floor_y }) = com {
        let ball = com_ball(&view, center);
        com_stroke(&painter, &view, center, floor_y, ball);
        ball
    } else {
        None
    };
    for p in &projected {
        if ball.is_some_and(|(_, depth, _)| depth >= p.depth) {
            paint_com_ball(&painter, ball.take().expect("COM ball"));
        }
        let m = &data.markers[p.marker];
        let color = if opts.marker_colors || m.kind == MarkerKind::Unlabeled { theme::color(m.color) } else { theme::LABELED_DEFAULT };
        marker_dot(&painter, p.pos, p.radius, color);
        if Some(p.marker) == primary {
            painter.circle_stroke(p.pos, p.radius + 3.0, Stroke::new(2.0_f32, theme::SELECT_PRIMARY));
        } else if selected.contains(&p.marker) {
            painter.circle_stroke(p.pos, p.radius + 3.0, Stroke::new(2.0_f32, theme::SELECT_SECONDARY));
        }
    }
    if let Some(ball) = ball {
        paint_com_ball(&painter, ball);
    }
    // The laid-over file: white rings over the dots (a marker in the same place in both files is
    // a dot with a white edge; one that differs stands apart). Not in `projected`: never clicked.
    for ((od, of), color) in layers.overlays.into_iter().zip(theme::OVERLAY_COLORS)
        .filter_map(|(source, color)| source.map(|source| (source, color))) {
        for p in project_markers(&view, od, of, opts, &BTreeSet::new()) {
            overlay_ring(&painter, p.pos, p.radius, color);
        }
    }

    if own && opts.asset_names {
        for (gi, g) in data.groups.iter().enumerate() {
            if g.kind != GroupKind::AssetTemplate {
                continue;
            }
            let Some(ai) = g.asset else { continue };
            let anchor = if matches!(cam.preset, Preset::Top | Preset::Bottom) {
                // World Y projects into depth here. Put the pill above the points on screen.
                let bounds = g.members.iter().filter_map(|&m| {
                    view.project(data.markers[m].position(frame)?).map(|(pos, _)| pos)
                }).fold(Rect::NOTHING, |bounds, pos| bounds.union(Rect::from_min_max(pos, pos)));
                (bounds.min.x <= bounds.max.x).then(|| pos2(bounds.center().x, bounds.top() - 18.0))
            } else {
                data.asset_anchor(gi, frame).and_then(|(c, top)| {
                    view.project(v3(c.x, top + 0.22, c.z)).map(|(pos, _)| pos)
                })
            };
            if let Some(mut pos) = anchor {
                if tag.x > 0.0 && pos.x <= rect.left() + tag.x + 8.0 {
                    pos.y = pos.y.max(rect.top() + tag.y + 12.0);
                }
                asset_pill(&painter, pos, &data.take.assets[ai].name);
            }
        }
    }

    let hover_pos = if orbit || pan { None } else { response.hover_pos() };
    let hover = hover_pos
        .filter(|p| legacy_capture || !covers.iter().any(|cover| cover.contains(*p)))
        .and_then(|p| pick(&projected, p));
    if let Some(layer) = anatomy.filter(|_| hover.is_none()) {
        if let Some(pointer) = hover_pos.filter(|p| !covers.iter().any(|cover| cover.contains(*p))) {
            if let Some(name) = &layer.pick_name {
                name_tag(&painter, pointer + vec2(10., -7.), name, theme::HUD_TEXT, 13.);
            }
        }
    }
    for p in &projected {
        let m = &data.markers[p.marker];
        let labeled = !matches!(data.groups[m.group].kind, GroupKind::Unlabeled);
        let sel = selected.contains(&p.marker);
        if show_marker_name(opts.names, sel, labeled, Some(p.marker) == hover) || (legacy_capture && sel) {
            let color = if Some(p.marker) == primary {
                theme::SELECT_PRIMARY
            } else if sel {
                theme::SELECT_SECONDARY
            } else {
                theme::HUD_TEXT
            };
            name_tag(&painter, p.pos + vec2(p.radius + 4.0, -7.0), &m.name, color, if sel { 13.0 } else { 11.5 });
        }
    }
    if let Some(measurement) = measurement.filter(|_| own) {
        let _span = crate::platform::bench_timing::span("scene.measurement_paint");
        measurement.paint(&painter, &view);
    }

    if let Some(ComFrame::Unavailable(reason)) = com {
        let notes_above = u8::from(show_follow) + u8::from(own && opts.sticks
            && opts.standard_sticks && data.sticks.iter().any(|stick| stick.standard));
        let pos = rect.left_top() + vec2(10.0, note_y + 16.0 * f32::from(notes_above));
        let font = FontId::proportional(12.0);
        painter.text(pos, Align2::LEFT_TOP, reason.text(), font, Color32::from_gray(140));
    }

    // Left drag: selection box (translucent fill + outline) while dragging.
    if let Some((a, b)) = box_drag {
        let r = Rect::from_two_pos(a, b);
        painter.rect_filled(r, 0.0, theme::BOX_SELECT_FILL);
        painter.rect_stroke(r, 0.0, Stroke::new(1.0_f32, theme::BOX_SELECT_EDGE));
    }

    let gesture = ui.input(|i| marker_click(i.modifiers));
    // A covering graph owns clicks even before egui has registered its latest geometry.
    let scene_pointer = response.interact_pointer_pos()
        .filter(|p| !covers.iter().any(|cover| cover.contains(*p)));
    // A plain click may pick a plate when there is no marker underneath.
    let mut click = |at: Pos2| {
        if gesture == MarkerClick::Ignore { return; }
        let marker = pick(&projected, at);
        if marker.is_none() && matches!(gesture, MarkerClick::Plain | MarkerClick::Toggle) {
            let hit = anatomy.and_then(|layer| layer.pick_live(&view, rect, at)).or_else(|| {
                let layer = requested.filter(|a| a.frame_index == frame && !layers.playing)?;
                layer.renderer.pick(&layer.frame, &view, rect, at)
            });
            if let Some(id) = hit {
                out.anatomy_pick = Some((id.to_owned(), gesture == MarkerClick::Toggle));
                return;
            }
        }
        out.clicked = Some(marker);
        out.marker_click = gesture;
        out.plate = if marker.is_none() && gesture == MarkerClick::Plain { pick_plate(&plate_quads, at) } else { None };
    };
    if response.clicked() {
        if let Some(pointer) = scene_pointer {
            click(pointer);
        }
    }
    if let (true, Some((a, b))) = (box_done, box_drag) {
        if (b.x - a.x).abs() < BOX_MIN_PX && (b.y - a.y).abs() < BOX_MIN_PX {
            click(b);
        } else if matches!(gesture, MarkerClick::Plain | MarkerClick::Toggle) {
            out.box_selected = Some(pick_in_box(&projected, a, b));
            out.ctrl = gesture == MarkerClick::Toggle;
        }
    }
    if navigation.is_none() && gesture == MarkerClick::Plain && response.double_clicked() {
        if let Some(pointer) = scene_pointer {
            out.double_clicked = pick(&projected, pointer);
        }
    }
    if response.secondary_clicked() {
        out.context_clicked = scene_pointer.and_then(|p| pick(&projected, p));
    }
    out.marker_menu = own.then_some(response);

    // HUD: axis triad (lower-left), marker details (lower-right), frame readout (bottom center).
    // An item between x0 and x1 sits on the bottom edge, or just above the floating graphs
    // that cover its place (and leave room above).
    let bottom_at = |x0: f32, x1: f32| {
        covers
            .iter()
            .filter(|c| c.bottom() > rect.bottom() - HUD_BAND && c.left() < x1 && c.right() > x0 && c.top() - rect.top() > 2.0 * HUD_BAND)
            .map(|c| c.top() - 2.0)
            .fold(rect.bottom(), f32::min)
    };
    gizmo(&painter, &view, rect, bottom_at(rect.left(), rect.left() + 70.0));
    let shown = data.markers.iter().filter(|m| m.present(frame)).count();
    let selected_here = selected.iter()
        .filter(|&&i| data.markers.get(i).is_some_and(|m| m.present(frame)))
        .count();
    let right = pos2(rect.right(), bottom_at(rect.right() - 160.0, rect.right()));
    // live2 §5. Track identity survives gaps even when the present count is zero.
    if let Some(marker) = primary.filter(|i| own && selected.contains(i)).and_then(|i| data.markers.get(i)) {
        painter.text(
            right + vec2(-10.0, -44.0), Align2::RIGHT_BOTTOM, &marker.name,
            FontId::proportional(13.0), theme::HUD_TEXT,
        );
    }
    painter.text(
        right + vec2(-10.0, -26.0),
        Align2::RIGHT_BOTTOM,
        format!("{shown} Markers"),
        FontId::proportional(13.0),
        theme::HUD_TEXT,
    );
    painter.text(
        right + vec2(-10.0, -8.0),
        Align2::RIGHT_BOTTOM,
        format!("{selected_here} Selected"),
        FontId::proportional(13.0),
        theme::HUD_TEXT,
    );
    let secs = seconds(frame, data.start_frame, valid_rate(data.take.frame_rate));
    let mid = pos2(rect.center().x, bottom_at(rect.center().x - 60.0, rect.center().x + 60.0));
    painter.text(
        mid + vec2(0.0, -10.0),
        Align2::CENTER_BOTTOM,
        format!("{frame}"),
        FontId::proportional(28.0),
        theme::HUD_TEXT,
    );
    painter.text(
        mid + vec2(0.0, -44.0),
        Align2::CENTER_BOTTOM,
        format!("{:02}:{:06.3}", (secs / 60.0).floor() as i64, secs % 60.0),
        FontId::monospace(12.0),
        theme::TEXT_DIM,
    );
    out
}

#[cfg(test)]
mod mode_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn proj(marker: usize, x: f32, y: f32, depth: f32, radius: f32) -> Projected {
        Projected { marker, pos: pos2(x, y), depth, radius }
    }

    #[test]
    fn pick_nearest_within_radius() {
        let ps = vec![proj(0, 100.0, 100.0, 5.0, 6.0), proj(1, 112.0, 100.0, 5.0, 6.0)];
        assert_eq!(pick(&ps, pos2(103.0, 100.0)), Some(0));
        assert_eq!(pick(&ps, pos2(110.0, 101.0)), Some(1));
        assert_eq!(pick(&ps, pos2(150.0, 150.0)), None);
    }

    #[test]
    fn pick_prefers_front_marker_on_overlap() {
        let ps = vec![proj(0, 100.0, 100.0, 9.0, 8.0), proj(1, 100.0, 100.0, 3.0, 8.0)];
        assert_eq!(pick(&ps, pos2(101.0, 100.0)), Some(1));
    }

    #[test]
    fn box_takes_markers_inside_in_either_drag_direction() {
        let ps = vec![
            proj(0, 10.0, 10.0, 5.0, 4.0),
            proj(3, 50.0, 40.0, 5.0, 4.0),
            proj(1, 90.0, 80.0, 5.0, 4.0),
            proj(2, 200.0, 200.0, 5.0, 4.0),
        ];
        let (m, primary) = pick_in_box(&ps, pos2(0.0, 0.0), pos2(100.0, 100.0));
        assert_eq!(m, vec![0, 1, 3]);
        assert_eq!(primary, Some(1), "nearest to where the mouse was let go");
        let (m, primary) = pick_in_box(&ps, pos2(100.0, 100.0), pos2(0.0, 0.0));
        assert_eq!(m, vec![0, 1, 3]);
        assert_eq!(primary, Some(0));
    }

    #[test]
    fn box_edges_count_and_outside_does_not() {
        let ps = vec![proj(5, 100.0, 50.0, 5.0, 4.0), proj(6, 100.5, 50.0, 5.0, 4.0)];
        let (m, _) = pick_in_box(&ps, pos2(0.0, 0.0), pos2(100.0, 50.0));
        assert_eq!(m, vec![5]);
        let (m, primary) = pick_in_box(&ps, pos2(300.0, 300.0), pos2(400.0, 400.0));
        assert!(m.is_empty());
        assert_eq!(primary, None);
    }

    #[test]
    fn pick_small_markers_use_min_radius() {
        let ps = vec![proj(4, 50.0, 50.0, 40.0, 2.0)];
        assert_eq!(pick(&ps, pos2(55.0, 50.0)), Some(4));
    }

    #[test]
    fn click_on_projected_marker_selects_it_and_behind_camera_is_never_projected() {
        let cam = Camera::default();
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0));
        let view = cam.view(rect);
        let front = cam.pivot;
        let behind = view.eye - view.forward * 2.0;
        assert!(view.project(behind).is_none());
        let (pos, depth) = view.project(front).unwrap();
        let ps = vec![Projected { marker: 7, pos, depth, radius: view.radius_px(MARKER_RADIUS_M, depth) }];
        assert_eq!(pick(&ps, pos), Some(7));
    }

    #[test]
    fn com_radius_uses_true_scale_at_two_distances() {
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
        let mut camera = Camera::default();
        let mut radius = Vec::new();
        for distance in [1.25, 10.0] {
            camera.distance = distance;
            let (_, _, projected) = com_ball(&camera.view(rect), camera.pivot).unwrap();
            let expected = 0.035 * rect.height() / (2.0 * (camera.fov_y / 2.0).tan() * distance);
            assert!((projected - expected).abs() < 0.001);
            radius.push(projected);
        }
        assert!((radius[0] / radius[1] - 8.0).abs() < 0.001);
    }

    #[test]
    fn time_over_the_scene_is_minutes_and_thousandths_from_the_first_frame() {
        let clock = |rate: f64, start: i64, frame: i64| {
            let ctx = egui::Context::default();
            theme::apply(&ctx);
            let mut take = crate::model::views::sample_take("scene.tak", &["M"]);
            (take.frame_rate, take.start_frame) = (rate, start);
            let data = ViewData::build(take);
            let out = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let rect = ui.max_rect();
                    show(ui, rect, Rect::NOTHING, vec2(0.0, 0.0), &[], Some(&data), frame, &mut Camera::default(),
                        &SceneOptions::default(), &BTreeSet::new(), None, None, None, None, false, None, Layers::default(), None);
                });
            });
            let is_clock = |text: &str| text.len() == 9 && text.as_bytes()[2] == b':' && text.as_bytes()[5] == b'.';
            out.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if is_clock(&text.galley.job.text) => Some(text.galley.job.text.clone()),
                _ => None,
            }).expect("the time is on screen")
        };
        assert_eq!((clock(100.0, 0, 0), clock(100.0, 0, 9)), ("00:00.000".into(), "00:00.090".into()));
        assert_eq!((clock(120.0, 0, 7), clock(0.1, 0, 9)), ("00:00.058".into(), "01:30.000".into()));
        assert_eq!(clock(100.0, -5, 2), "00:00.070");
        for unknown in [0.0, -120.0, f64::NAN, f64::INFINITY] {
            assert_eq!(clock(unknown, 0, 7), "00:00.070", "{unknown}");
        }
    }

    #[test]
    fn right_click_point_passes_the_context_target_to_the_app() {
        use eframe::egui::{Event, Modifiers, RawInput};
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let data = crate::model::views::sample_data("scene.tak", &["M"]);
        let selected = BTreeSet::from([0]);
        let state = std::cell::RefCell::new((Camera::default(), Rect::NOTHING, SceneOutput::default()));
        let render = |events: Vec<Event>| {
            ctx.run(RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))), events, ..Default::default() }, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let mut state = state.borrow_mut();
                    state.1 = ui.max_rect();
                    let rect = state.1;
                    state.2 = show(ui, rect, Rect::NOTHING, vec2(0.0, 0.0), &[], Some(&data), 0, &mut state.0,
                        &SceneOptions::default(), &selected, Some(0), None, None, None, false, None, Layers::default(), None);
                });
            })
        };
        render(vec![]);
        let at = { let state = state.borrow(); project_markers(&state.0.view(state.1), &data, 0, &SceneOptions::default(), &selected)[0].pos };
        let event = |pressed| Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
        render(vec![Event::PointerMoved(at)]);
        render(vec![event(true)]);
        render(vec![event(false)]);
        assert_eq!(state.borrow().2.context_clicked, Some(0));
        assert!(state.borrow().2.marker_menu.as_ref().unwrap().secondary_clicked());
    }
}
