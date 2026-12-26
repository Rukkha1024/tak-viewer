//! Point queries against the person's drawn anatomy. Coordinates are metres.

use super::{
    joint_width::{nearest_on_triangle, posed_vertex},
    math::V,
    Model, Pose,
};
use std::{collections::BTreeMap, ops::Range};

const LINE_LIMIT: f64 = 0.021;
const LINE_LIMIT_SQUARED: f64 = LINE_LIMIT * LINE_LIMIT;
const LEAF_TRIANGLES: usize = 20;

#[derive(Clone, Copy)]
struct Bounds {
    low: [f64; 3],
    high: [f64; 3],
}

impl Bounds {
    fn point(point: V) -> Self {
        Self { low: point.0, high: point.0 }
    }

    fn union(self, other: Self) -> Self {
        Self {
            low: std::array::from_fn(|i| self.low[i].min(other.low[i])),
            high: std::array::from_fn(|i| self.high[i].max(other.high[i])),
        }
    }

    fn posed(self, transform: [[f32; 4]; 3]) -> Self {
        let centre = (V(self.low) + V(self.high)) * 0.5;
        let radius = (V(self.high) - V(self.low)) * 0.5;
        let mut out = Self::point(V::ZERO);
        for (i, [x, y, z, t]) in transform.into_iter().enumerate() {
            let axis = V::from([x, y, z]);
            let middle = axis.dot(centre) + f64::from(t);
            let half = V(axis.0.map(f64::abs)).dot(radius);
            out.low[i] = middle - half;
            out.high[i] = middle + half;
        }
        out
    }

    fn distance2(self, point: V) -> f64 {
        (0..3).map(|i| (point.0[i] - point.0[i].clamp(self.low[i], self.high[i])).powi(2)).sum()
    }

    fn intersects_ray(self, from: V, direction: V) -> bool {
        let mut enter = 0_f64;
        let mut exit = f64::INFINITY;
        for i in 0..3 {
            let a = (self.low[i] - from.0[i]) / direction.0[i];
            let b = (self.high[i] - from.0[i]) / direction.0[i];
            enter = enter.max(a.min(b));
            exit = exit.min(a.max(b));
        }
        enter <= exit
    }
}

struct Triangle {
    vertices: [u32; 3],
    middle: V,
}

struct Node {
    // A skinned vertex is a weighted sum of these joint contributions.
    joint_bounds: Vec<(u16, Bounds)>,
    children: Result<[usize; 2], Range<usize>>,
}

/// A hierarchy of rest triangles. Pose bounds and triangle vertices are evaluated on demand.
pub struct Surface {
    triangles: Vec<Triangle>,
    nodes: Vec<Node>,
}

#[derive(Clone, Copy)]
struct Cached<T> {
    frame: u64,
    value: T,
}

/// Reuse the storage across poses. Only visited bounds and vertices are transformed.
pub struct Sampler<'a> {
    surface: &'a Surface,
    model: &'a Model,
    frame: u64,
    bounds: Vec<Cached<Bounds>>,
    vertices: Vec<Cached<Option<V>>>,
}

#[derive(Clone, Debug)]
pub struct Line {
    pub name: String,
    pub marker: [f64; 3],
    pub surface: [f64; 3],
    pub usual_end: [f64; 3],
}

impl Surface {
    pub fn new(model: &Model, lower_only: bool) -> Self {
        let mut triangles: Vec<_> = model.indices.chunks_exact(3).filter_map(|row| {
            let face: [u32; 3] = row.try_into().ok()?;
            let [a, b, c] = face.map(|i| &model.vertices[i as usize]);
            if lower_only && !model.lower_cells[a.structure as usize] {
                return None;
            }
            let middle = (V::from(a.position) + V::from(b.position) + V::from(c.position)) / 3.;
            Some(Triangle { vertices: face, middle })
        }).collect();
        let mut nodes = Vec::new();
        if !triangles.is_empty() {
            build(model, &mut triangles, 0, &mut nodes);
        }
        Self { triangles, nodes }
    }

    pub fn lines(&self, model: &Model, pose: &Pose, markers: &BTreeMap<String, [f64; 3]>,
                 body_scale: f64) -> Vec<Line> {
        self.sampler(model).lines(pose, markers, body_scale)
    }

    pub fn sampler<'a>(&'a self, model: &'a Model) -> Sampler<'a> {
        Sampler {
            surface: self,
            model,
            frame: 0,
            bounds: vec![Cached { frame: 0, value: Bounds::point(V::ZERO) }; self.nodes.len()],
            vertices: vec![Cached { frame: 0, value: None }; model.vertices.len()],
        }
    }
}

impl Sampler<'_> {
    pub fn lines(&mut self, pose: &Pose, markers: &BTreeMap<String, [f64; 3]>,
                 body_scale: f64) -> Vec<Line> {
        let Some(root) = self.surface.nodes.len().checked_sub(1) else { return Vec::new() };
        if !pose.visible.iter().any(|&visible| visible) {
            return Vec::new();
        }
        self.frame += 1;
        let mut query = Query {
            surface: self.surface, model: self.model, pose, frame: self.frame,
            bounds: &mut self.bounds, vertices: &mut self.vertices,
        };
        markers.iter().filter_map(|(name, &point)| {
            let layer = usual_layer(name, body_scale)?;
            let marker = V(point);
            if !marker.finite() { return None; }
            let mut best = (f64::INFINITY, V::ZERO);
            query.nearest(root, marker, &mut best);
            let (squared, surface) = best;
            if !squared.is_finite() || squared <= LINE_LIMIT_SQUARED
                || (query.bounds(root).distance2(marker) == 0.
                    && query.crossings(root, marker, V([1., 0.372, 0.163])) > 0)
            {
                return None;
            }
            let usual_end = surface + (marker - surface) * (layer / squared.sqrt()).clamp(0., 1.);
            Some(Line { name: name.clone(), marker: point, surface: surface.0, usual_end: usual_end.0 })
        }).collect()
    }
}

fn build(model: &Model, faces: &mut [Triangle], first: usize, nodes: &mut Vec<Node>) -> usize {
    let mut bounds = BTreeMap::new();
    let children = if faces.len() <= LEAF_TRIANGLES {
        for tri in faces.iter() {
            for index in tri.vertices {
                let v = &model.vertices[index as usize];
                for (joint, _) in v.joints.into_iter().zip(v.weights).filter(|(_, w)| *w > 0.) {
                    include(&mut bounds, joint, Bounds::point(V::from(v.position)));
                }
            }
        }
        Err(first..first + faces.len())
    } else {
        let span = faces.iter().map(|face| Bounds::point(face.middle)).reduce(Bounds::union).unwrap();
        let axis = (0..3).max_by(|&a, &b| {
            (span.high[a] - span.low[a]).total_cmp(&(span.high[b] - span.low[b]))
        }).unwrap();
        let n = faces.len() / 2;
        faces.select_nth_unstable_by(n, |a, b| a.middle.0[axis].total_cmp(&b.middle.0[axis]));
        let (left, right) = faces.split_at_mut(n);
        let children = [build(model, left, first, nodes), build(model, right, first + n, nodes)];
        for i in children {
            for &(joint, range) in &nodes[i].joint_bounds {
                include(&mut bounds, joint, range);
            }
        }
        Ok(children)
    };
    let index = nodes.len();
    nodes.push(Node { joint_bounds: bounds.into_iter().collect(), children });
    index
}

fn include(bounds: &mut BTreeMap<u16, Bounds>, joint: u16, range: Bounds) {
    bounds.entry(joint).and_modify(|other| *other = other.union(range)).or_insert(range);
}

struct Query<'a> {
    surface: &'a Surface,
    model: &'a Model,
    pose: &'a Pose,
    frame: u64,
    bounds: &'a mut [Cached<Bounds>],
    vertices: &'a mut [Cached<Option<V>>],
}

impl Query<'_> {
    fn bounds(&mut self, node: usize) -> Bounds {
        let entry = &mut self.bounds[node];
        if entry.frame != self.frame {
            let value = self.surface.nodes[node].joint_bounds.iter().map(|&(joint, rest)| {
                rest.posed(self.pose.matrices[usize::from(joint)])
            }).reduce(Bounds::union).unwrap();
            *entry = Cached { frame: self.frame, value };
        }
        entry.value
    }

    fn triangle(&mut self, index: usize) -> Option<[V; 3]> {
        let [a, b, c] = self.surface.triangles[index].vertices.map(|i| {
            let i = i as usize;
            let entry = &mut self.vertices[i];
            if entry.frame != self.frame {
                let value = posed_vertex(&self.model.vertices[i], self.pose);
                *entry = Cached { frame: self.frame, value };
            }
            entry.value
        });
        Some([a?, b?, c?])
    }

    fn nearest(&mut self, index: usize, point: V, best: &mut (f64, V)) {
        if best.0 <= LINE_LIMIT_SQUARED || self.bounds(index).distance2(point) > best.0 + 1e-7 {
            return;
        }
        match self.surface.nodes[index].children.clone() {
            Ok([a, b]) => {
                let near_a = self.bounds(a).distance2(point);
                let near_b = self.bounds(b).distance2(point);
                let [near, far] = if near_a <= near_b { [a, b] } else { [b, a] };
                self.nearest(near, point, best);
                self.nearest(far, point, best);
            }
            Err(range) => {
                for tri in range.filter_map(|i| self.triangle(i)) {
                    let place = nearest_on_triangle(point, tri);
                    let delta = point - place;
                    let squared = delta.dot(delta);
                    if squared < best.0 { *best = (squared, place); }
                    if squared <= LINE_LIMIT_SQUARED { break; }
                }
            }
        }
    }

    fn crossings(&mut self, index: usize, point: V, direction: V) -> i32 {
        if !self.bounds(index).intersects_ray(point, direction) { return 0; }
        match self.surface.nodes[index].children.clone() {
            Ok([a, b]) => self.crossings(a, point, direction) + self.crossings(b, point, direction),
            Err(range) => range.filter_map(|i| self.triangle(i))
                .map(|tri| crossing(point, direction, tri)).sum(),
        }
    }
}

fn crossing(origin: V, direction: V, [a, b, c]: [V; 3]) -> i32 {
    let ab = b - a;
    let ac = c - a;
    let p = direction.cross(ac);
    let det = ab.dot(p);
    if det.abs() < 1e-12 { return 0; }
    let at = origin - a;
    let u = at.dot(p) / det;
    let q = at.cross(ab);
    let v = direction.dot(q) / det;
    if u < 0. || v < 0. || u + v > 1. || ac.dot(q) / det <= 0. { return 0; }
    if det < 0. { 1 } else { -1 }
}

fn usual_layer(name: &str, body: f64) -> Option<f64> {
    let key = name.strip_prefix(['L', 'R']).filter(|_| name != "RBAK").unwrap_or(name);
    Some(match key {
        "ASI" | "SHO" => 0.016,
        "PSI" => 0.055,
        "T10" | "RBAK" => 0.032,
        "STRN" => 0.022,
        "C7" => 0.020,
        "CLAV" => 0.015,
        "FHD" | "BHD" | "FIN" | "HEE" | "TOE" => 0.010,
        "KNE" => 0.019 - 0.00325 * body,
        "ANK" => 0.015,
        "ELB" => 0.0115,
        "WRA" => 0.014 - 0.00567 * body,
        "WRB" => 0.014 - 0.00248 * body,
        "THI" | "TIB" | "UPA" | "FRM" => 0.012,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gap_line_uses_the_posed_surface_and_exact_threshold() {
        let mut model = Model::bundled().unwrap();
        let prototype = model.vertices[0];
        model.vertices = [[-0.1, -0.1, 0.], [0.1, -0.1, 0.], [0., 0.1, 0.]]
            .into_iter().map(|position| super::super::Vertex {
                position,
                joints: [0; 4],
                weights: [1., 0., 0., 0.],
                ..prototype
            }).collect();
        model.indices = vec![0, 1, 2];
        let surface = Surface::new(&model, false);
        let mut pose = Pose::rest(&model);
        pose.matrices[0][2][3] = 0.125;
        let markers = BTreeMap::from([
            ("C7".into(), [0., 0., 0.150]),
            ("CLAV".into(), [0., 0., 0.145]),
            ("Other".into(), [0., 0., 0.170]),
        ]);
        let lines = surface.lines(&model, &pose, &markers, 1.);
        let [line] = lines.as_slice() else { panic!("expected one line, got {lines:?}") };
        assert_eq!(line.name, "C7");
        assert_eq!(line.surface, [0., 0., 0.125]);
        assert!((line.usual_end[2] - 0.145).abs() < 1e-12);
        pose.visible[0] = false;
        assert!(surface.lines(&model, &pose, &markers, 1.).is_empty());
    }

    #[test]
    fn crossing_distinguishes_entering_and_leaving() {
        let face = [V([-1., -1., 0.]), V([1., -1., 0.]), V([0., 1., 0.])];
        let start = V([0., 0., -1.]);
        let up = V([0., 0., 1.]);
        assert_eq!(crossing(start, up, face), 1);
        assert_eq!(crossing(start, up, [face[1], face[0], face[2]]), -1);
        assert_eq!(crossing(start, -up, face), 0);
    }
}
