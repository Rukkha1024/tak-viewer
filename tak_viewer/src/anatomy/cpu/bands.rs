//! Depth first, in disjoint horizontal strips. Keep screen coordinates in
//! whole-raster space so strip boundaries never change edge rounding.
use super::*;

const ROWS: usize = 16;
const NONE: u32 = u32::MAX;

#[derive(Clone, Copy)]
struct Screen {
    q: [f32; 4],
    outside: u8,
}

fn to_screen(p: [f32; 4], view: [f32; 2], origin: [f32; 2]) -> [f32; 4] {
    let w = p[3].recip();
    [
        (p[0] * w + 1.) * view[0] * 0.5 - origin[0],
        (1. - p[1] * w) * view[1] * 0.5 - origin[1],
        p[2] * w,
        w,
    ]
}

fn edge(a: [f32; 4], b: [f32; 4], x: f32, y: f32) -> f32 {
    (b[0] - a[0]) * (y - a[1]) - (b[1] - a[1]) * (x - a[0])
}

fn bounds(q: [[f32; 4]; 3], axis: usize, end: usize) -> std::ops::Range<usize> {
    let [a, b, c] = q.map(|p| p[axis]);
    a.min(b).min(c).floor() as usize..(a.max(b).max(c).ceil() as usize).min(end)
}

#[derive(Clone, Copy)]
struct Winner {
    offset: u32,
    b: f32,
    c: f32,
}

struct Strip<'a> {
    first: usize,
    width: usize,
    depth: &'a mut [f32],
    hits: &'a mut [Option<u16>],
    layer: &'a mut [Option<[f32; 4]>],
    winners: Vec<Winner>,
}

impl Strip<'_> {
    fn cover(
        &mut self,
        q: [[f32; 4]; 3],
        cell: u16,
        offset: u32,
        mut clipped_color: impl FnMut([f32; 3]) -> [f32; 4],
    ) {
        let area = edge(q[0], q[1], q[2][0], q[2][1]);
        if area.abs() < 1e-10 || !area.is_finite() {
            return;
        }
        let samples = |axis: usize, end: usize| {
            let mut r = bounds(q, axis, end);
            // Keep the original range for slivers and for samples near an
            // edge. The barycentric test accepts weights down to -1e-6.
            if area.abs() > 0.01 {
                let [a, b, c] = q.map(|p| p[axis]);
                let lo = a.min(b).min(c);
                let hi = a.max(b).max(c);
                let margin = 0.01 + (hi - lo) * 0.00001;
                if lo > r.start as f32 + 0.5 + margin {
                    r.start += 1;
                }
                if hi < r.end as f32 - 0.5 - margin {
                    r.end = r.end.saturating_sub(1);
                }
            }
            r
        };
        let xs = samples(0, self.width);
        let ys = samples(1, self.first + self.depth.len() / self.width);
        if xs.is_empty() || ys.is_empty() {
            return;
        }
        for y in ys.start.max(self.first)..ys.end {
            let row = (y - self.first) * self.width;
            for x in xs.clone() {
                let (sx, sy) = (x as f32 + 0.5, y as f32 + 0.5);
                let b = edge(q[2], q[0], sx, sy) / area;
                let c = edge(q[0], q[1], sx, sy) / area;
                let a = 1. - b - c;
                if a < -1e-6 || b < -1e-6 || c < -1e-6 {
                    continue;
                }
                let z = a * q[0][2] + b * q[1][2] + c * q[2][2];
                let i = row + x;
                if z >= self.depth[i] {
                    continue;
                }
                self.depth[i] = z;
                self.hits[i] = Some(cell);
                self.winners[i] = Winner { offset, b, c };
                // A clipped fan has interpolated vertices valid only here.
                if offset == NONE {
                    self.layer[i] = Some(clipped_color([a, b, c]));
                }
            }
        }
    }
}

fn shade(
    v: [Clip; 3],
    weights: [f32; 3],
    surface: &look::Lighting,
    slope: f32,
    projection: Projection,
    view: [f32; 2],
    veil: bool,
) -> [f32; 4] {
    let w = std::array::from_fn::<_, 3, _>(|k| weights[k] * v[k].p[3].recip());
    let sum = w.iter().sum::<f32>();
    let sample = Sample::mix(v.map(|v| v.sample), w.map(|w| w / sum));
    let rest = if surface.surface.needs_rest() { rest_at(v, weights, view) } else { Rest::default() };
    look::shade_lit(surface, sample, slope, rest, projection, view[1], veil)
}

pub(super) struct Bins {
    screen: Vec<Screen>,
    strips: Vec<Vec<[Vec<u32>; 4]>>,
}

fn indices_at(indices: &[u32], offset: u32) -> [usize; 3] {
    let i = offset as usize;
    [
        indices[i] as usize,
        indices[i + 1] as usize,
        indices[i + 2] as usize,
    ]
}

impl Bins {
    pub(super) fn new(
        raster: &Raster,
        vertices: &[Option<Clip>],
        indices: &[u32],
        model: &Model,
        layers: &[Option<usize>],
        workers: usize,
    ) -> Self {
        let screen: Vec<_> = vertices
            .iter()
            .map(|v| {
                let Some(v) = v else {
                    return Screen {
                        q: [0.; 4],
                        outside: 255,
                    };
                };
                let mut outside = 0;
                for plane in 0..6 {
                    if distance(v.p, plane) < 0. {
                        outside |= 1 << plane;
                    }
                }
                Screen {
                    q: to_screen(v.p, raster.view, raster.origin),
                    outside,
                }
            })
            .collect();
        let height = raster.size[1];
        // Consecutive index ranges preserve the first triangle on a depth tie.
        let count = if indices.len() > 100_000 { workers } else { 1 };
        let block = (indices.len() / 3).div_ceil(count);
        let mut strips = vec![vec![<[Vec<u32>; 4]>::default(); height.div_ceil(ROWS)]; count];
        tak_core::for_each_cpu(
            strips.iter_mut().enumerate(),
            count,
            background_priority,
            |(chunk, strips)| {
                let first = chunk * block;
                for (id, tri) in indices.chunks_exact(3).enumerate().skip(first).take(block) {
                    let cell = model.vertices[tri[0] as usize].structure;
                    let Some(pass) = layers[cell as usize] else {
                        continue;
                    };
                    let [a, b, c] = [
                        screen[tri[0] as usize],
                        screen[tri[1] as usize],
                        screen[tri[2] as usize],
                    ];
                    let mask = a.outside | b.outside | c.outside;
                    if mask == 255 || a.outside & b.outside & c.outside != 0 {
                        continue;
                    }
                    // Only the near plane can put a vertex behind the eye. Clip
                    // partial triangles once here to bound every generated vertex.
                    let ys = if mask == 0 {
                        bounds([a.q, b.q, c.q], 1, height)
                    } else {
                        let mut range = height..0;
                        let v = indices_at(indices, (id * 3) as u32).map(|i| vertices[i].unwrap());
                        clipped(v, |t| {
                            let y = bounds(t.map(|v| to_screen(v.p, raster.view, raster.origin)), 1, height);
                            range.start = range.start.min(y.start);
                            range.end = range.end.max(y.end);
                        });
                        range
                    };
                    if ys.start < ys.end {
                        for strip in &mut strips[ys.start / ROWS..ys.end.div_ceil(ROWS)] {
                            strip[pass].push((id * 3) as u32);
                        }
                    }
                }
            },
        );
        Self { screen, strips }
    }

    pub(super) fn draw(
        &self,
        raster: &mut Raster,
        model: &Model,
        indices: &[u32],
        cache: &Vertices,
        surfaces: &[Option<look::Lighting>],
        index: usize,
        pass: Pass,
        projection: Projection,
        picking: bool,
    ) {
        let width = raster.size[0];
        let (view, origin) = (raster.view, raster.origin);
        let count = ROWS * width;
        let rows = raster
            .depth
            .chunks_mut(count)
            .zip(raster.hits.chunks_mut(count))
            .zip(raster.layer.chunks_mut(count))
            .enumerate();
        let veil = pass.layer.is_some();
        tak_core::for_each_cpu(
            rows,
            cache.width(),
            background_priority,
            |(row, ((depth, hits), layer))| {
                if self.strips.iter().all(|part| part[row][index].is_empty()) {
                    return;
                }
                let winners = vec![
                    Winner {
                        offset: NONE,
                        b: 0.,
                        c: 0.
                    };
                    depth.len()
                ];
                let mut strip = Strip {
                    first: row * ROWS,
                    width,
                    depth,
                    hits,
                    layer,
                    winners,
                };
                for &offset in self.strips.iter().flat_map(|part| &part[row][index]) {
                    let ids = indices_at(indices, offset);
                    let cell = model.vertices[ids[0]].structure;
                    let p = ids.map(|i| self.screen[i]);
                    if p.iter().all(|v| v.outside == 0) {
                        strip.cover(p.map(|v| v.q), cell, offset, |_| unreachable!());
                    } else {
                        let surface = surfaces[cell as usize].as_ref().unwrap();
                        let v = ids.map(|i| cache.values[i].unwrap());
                        let slope = if veil {
                            0.
                        } else {
                            look::slope(v.map(|v| v.sample))
                        };
                        clipped(v, |t| {
                            let q = t.map(|v| to_screen(v.p, view, origin));
                            strip.cover(q, cell, NONE, |w| {
                                if picking {
                                    [0.; 4]
                                } else {
                                    shade(t, w, surface, slope, projection, view, veil)
                                }
                            });
                        });
                    }
                }
                if picking {
                    return;
                }
                for (i, &Winner { offset, b, c }) in strip.winners.iter().enumerate() {
                    if offset == NONE {
                        continue;
                    }
                    let v = indices_at(indices, offset).map(|j| cache.values[j].unwrap());
                    let surface = surfaces[strip.hits[i].unwrap() as usize].as_ref().unwrap();
                    let slope = if veil {
                        0.
                    } else {
                        look::slope(v.map(|v| v.sample))
                    };
                    strip.layer[i] = Some(shade(
                        v,
                        [1. - b - c, b, c],
                        surface,
                        slope,
                        projection,
                        view,
                        veil,
                    ));
                }
            },
        );
    }
}
