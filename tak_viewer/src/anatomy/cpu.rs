mod coverage;
use super::*;
use super::look::{Rest, Sample};
use eframe::egui::Color32;

#[cfg(test)]
impl SceneFrame {
    pub(crate) fn stop_for_test(&self) {
        let mut slot = self.renderer.front.lock().unwrap();
        let front = slot.as_mut().unwrap();
        front.worker = Latest::start(|_: Request, _| panic!("injected paint failure"));
        let request = front.pending.clone().unwrap();
        let start = Instant::now();
        while !front.worker.thread.is_finished() {
            assert!(start.elapsed() < Duration::from_secs(3));
            front.worker.offer(request.clone());
            std::thread::yield_now();
        }
        assert!(!front.worker.offer(request));
    }
}

mod bands;
#[cfg(test)]
mod parity;

#[derive(Clone, Copy)]
struct Clip {
    p: [f32; 4],
    sample: Sample,
    /// Position across the slanted lines and height along the back, both at rest.
    rest: [f32; 2],
}

/// The place of one pixel on the body at rest. `step` is what `fwidth` gives.
fn rest_at(v: [Clip; 3], weights: [f32; 3], view: [f32; 2]) -> Rest {
    let w = v.map(|v| v.p[3].recip());
    let x: [f32; 3] = std::array::from_fn(|k| v[k].p[0] * w[k] * view[0] * 0.5);
    let y: [f32; 3] = std::array::from_fn(|k| -v[k].p[1] * w[k] * view[1] * 0.5);
    let area = (x[1] - x[0]) * (y[2] - y[0]) - (y[1] - y[0]) * (x[2] - x[0]);
    let share: [f32; 3] = std::array::from_fn(|k| weights[k] * w[k]);
    let sum = share.iter().sum::<f32>();
    let [line, level] = std::array::from_fn(|i| (0..3).map(|k| share[k] * v[k].rest[i]).sum::<f32>() / sum);
    // Turn of each weight per pixel to the right and down.
    let turn = |c: &[f32; 3]| (0..3).map(|k| (c[(k + 1) % 3] - c[(k + 2) % 3]) * w[k] * (v[k].rest[0] - line)).sum::<f32>();
    let step = (turn(&y).abs() + turn(&x).abs()) / (area * sum).abs().max(1e-20);
    Rest { line, step, level }
}

fn distance(p: [f32; 4], plane: usize) -> f32 {
    let axis = plane / 2;
    p[3] + if plane % 2 == 0 { p[axis] } else { -p[axis] }
}

fn intersection(a: Clip, b: Clip, da: f32, db: f32) -> Clip {
    let t = da / (da - db);
    Clip {
        p: std::array::from_fn(|k| a.p[k] + t * (b.p[k] - a.p[k])),
        sample: Sample::mix([a.sample, b.sample, b.sample], [1. - t, t, 0.]),
        rest: std::array::from_fn(|k| a.rest[k] + t * (b.rest[k] - a.rest[k])),
    }
}

fn clipped(triangle: [Clip; 3], mut draw: impl FnMut([Clip; 3])) {
    if (0..6).all(|plane| triangle.iter().all(|v| distance(v.p, plane) >= 0.)) {
        draw(triangle);
        return;
    }
    // A convex triangle clipped by the six homogeneous planes has at most nine vertices.
    let mut a = Vec::from(triangle);
    let mut b = Vec::with_capacity(10);
    for plane in 0..6 {
        let Some(mut previous) = a.last().copied() else {
            return;
        };
        for &current in &a {
            let da = distance(previous.p, plane);
            let db = distance(current.p, plane);
            if (da >= 0.) != (db >= 0.) {
                b.push(intersection(previous, current, da, db));
            }
            if db >= 0. {
                b.push(current);
            }
            previous = current;
        }
        std::mem::swap(&mut a, &mut b);
        b.clear();
    }
    for i in 1..a.len().saturating_sub(1) {
        draw([a[0], a[i], a[i + 1]]);
    }
}

#[derive(Default)]
struct Vertices {
    values: Vec<Option<Clip>>,
    pose: Option<Arc<Pose>>,
    full: bool,
    contact: Vec<bool>,
    workers: usize,
}

impl Vertices {
    fn width(&self) -> usize {
        let available = std::thread::available_parallelism().map_or(1, |n| n.get());
        if self.workers == 0 {
            available.saturating_sub(1).clamp(1, 4)
        } else {
            self.workers.min(available)
        }
    }

    fn project(
        &mut self,
        model: &Model,
        pose: &Arc<Pose>,
        projection: Projection,
        picking: bool,
        used: Option<&[usize]>,
    ) {
        let changed = !self.pose.as_ref().is_some_and(|p| Arc::ptr_eq(p, pose));
        let skin_needed = changed || (!self.full && used.is_none());
        let capsules = if picking || !skin_needed {
            Vec::new()
        } else {
            look::capsules(model, pose)
        };
        self.values.resize(model.vertices.len(), None);
        let contact = &self.contact;
        let update = |i: usize, entry: &mut Option<Clip>| {
            if skin_needed {
                let v = &model.vertices[i];
                *entry = skin(v, pose).map(|(p, n)| Clip {
                    p: [0.; 4],
                    rest: [look::line_at(v.position), v.level],
                    sample: Sample {
                        position: p,
                        normal: n,
                        open: v.open,
                        seam: v.seam,
                        firm: v.firm,
                        near: if contact.is_empty() || contact[v.structure as usize] {
                            look::contact(p, n, v.part, &capsules)
                        } else {
                            1.
                        },
                    },
                });
            }
            if let Some(v) = entry {
                v.p = projection.clip(v.sample.position);
            }
        };
        const BLOCK: usize = 2048;
        let width = if skin_needed && !picking { self.width() } else { 1 };
        tak_core::for_each_cpu(
            self.values.chunks_mut(BLOCK).enumerate(),
            width,
            background_priority,
            |(block, entries)| {
                let first = block * BLOCK;
                if let Some(indices) = used {
                    // Sorted, unique indices of the reduced mesh.
                    let start = indices.partition_point(|&i| i < first);
                    for &i in &indices[start..] {
                        let Some(entry) = entries.get_mut(i - first) else { break };
                        update(i, entry);
                    }
                } else {
                    for (offset, entry) in entries.iter_mut().enumerate() {
                        update(first + offset, entry);
                    }
                }
            },
        );
        self.full = used.is_none() || (!changed && self.full);
        self.pose = Some(pose.clone());
    }
}

// A step ends where the next pair along its edge is on the same surface.
// Exchange 1/16 with the opposite pixel per end, in both directions. At 45°
// two neighbors with two ends each give 1/4 coverage. Straight runs stay sharp.
fn edge_color(layer: &[Option<[f32; 4]>], hits: &[Option<u16>], i: usize, width: usize) -> [f32; 4] {
    // The opaque pass runs first. Later passes see only the veil of this
    // layer, independently of what was in the depth buffer before it.
    let tag = |j: usize| if hits.is_empty() { layer[j].map(|_| 0) } else { hits[j] };
    let center = layer[i].unwrap_or_default();
    let mut color = center;
    if i < width || i + width >= layer.len() {
        return color;
    }
    if [i - 1, i + 1, i - width, i + width].iter().all(|&j| tag(j) == tag(i)) {
        return color;
    }
    if i % width == 0 || i % width == width - 1 {
        return color;
    }
    for (j, step) in [(i - 1, width), (i + 1, width), (i - width, 1), (i + width, 1)] {
        if tag(i) != tag(j) {
            let other = layer[j].unwrap_or_default();
            let ends = u8::from(tag(i - step) == tag(j - step))
                + u8::from(tag(i + step) == tag(j + step));
            for k in 0..4 {
                color[k] += (other[k] - center[k]) * (ends as f32 / 16.);
            }
        }
    }
    color
}

struct Raster {
    // View size and sampled rectangle, in pixels. Picking samples just one point.
    view: [f32; 2],
    origin: [f32; 2],
    size: [usize; 2],
    depth: Vec<f32>,
    // Sparse off-center coverage by strip, used for reprojection only.
    slivers: Vec<Vec<(usize, f32)>>,
    hits: Vec<Option<u16>>,
    color: Vec<[f32; 4]>,
    layer: Vec<Option<[f32; 4]>>,
    smooth: bool,
    samples: u8,
}

impl Raster {
    fn new(view: [f32; 2], origin: [f32; 2], size: [usize; 2]) -> Self {
        let count = size[0] * size[1];
        Self {
            view,
            origin,
            size,
            slivers: Vec::new(),
            depth: vec![f32::INFINITY; count],
            hits: vec![None; count],
            color: vec![[0.; 4]; count],
            layer: vec![None; count],
            smooth: true,
            samples: 1,
        }
    }
    fn triangle(&mut self, v: [Clip; 3], surface: Surface, cell: u16, veil: bool,
        projection: Projection, slope: f32, picking: bool) {
        let q = v.map(|v| {
            let w = v.p[3].recip();
            [
                (v.p[0] * w + 1.) * self.view[0] * 0.5 - self.origin[0],
                (1. - v.p[1] * w) * self.view[1] * 0.5 - self.origin[1],
                v.p[2] * w,
                w,
            ]
        });
        let edge = |a: [f32; 4], b: [f32; 4], x: f32, y: f32| {
            (b[0] - a[0]) * (y - a[1]) - (b[1] - a[1]) * (x - a[0])
        };
        let area = edge(q[0], q[1], q[2][0], q[2][1]);
        if area.abs() < 1e-10 || !area.is_finite() {
            return;
        }
        let bounds = |i: usize| {
            (
                q.iter()
                    .map(|p| p[i])
                    .fold(f32::INFINITY, f32::min)
                    .floor()
                    .max(0.) as usize,
                (q.iter()
                    .map(|p| p[i])
                    .fold(f32::NEG_INFINITY, f32::max)
                    .ceil()
                    .max(0.) as usize)
                    .min(self.size[i]),
            )
        };
        let (x0, x1) = bounds(0);
        let (y0, y1) = bounds(1);
        for y in y0..y1 {
            for x in x0..x1 {
                let (sx, sy) = (x as f32 + 0.5, y as f32 + 0.5);
                let b = edge(q[2], q[0], sx, sy) / area;
                let c = edge(q[0], q[1], sx, sy) / area;
                let weights = [1. - b - c, b, c];
                if weights.iter().any(|w| *w < -1e-6) {
                    continue;
                }
                let z = (0..3).map(|k| weights[k] * q[k][2]).sum::<f32>();
                let i = y * self.size[0] + x;
                if z >= self.depth[i] {
                    continue;
                }
                self.depth[i] = z;
                self.hits[i] = Some(cell);
                if picking {
                    continue;
                }
                let w = std::array::from_fn::<_, 3, _>(|k| weights[k] * q[k][3]);
                let sum = w.iter().sum::<f32>();
                let sample = Sample::mix(v.map(|v| v.sample), w.map(|w| w / sum));
                let rest = if surface.needs_rest() { rest_at(v, weights, self.view) } else { Rest::default() };
                self.layer[i] = Some(look::shade(surface, sample, slope, rest, projection, self.view[1], veil));
            }
        }
    }
    fn render(&mut self, model: &Model, frame: &Frame, projection: Projection, picking: bool) {
        self.render_list(model, frame, projection, picking, None, &mut Vertices::default());
    }
    fn render_list(
        &mut self,
        model: &Model,
        frame: &Frame,
        projection: Projection,
        picking: bool,
        light: Option<(&[u32], &[usize])>,
        cache: &mut Vertices,
    ) {
        if !frame.pose.matches(model) {
            return;
        }
        let surfaces: Vec<_> = (0..model.cells.len())
            .map(|i| {
                if picking && model.filler_cells[i] {
                    None
                } else {
                    frame.surface(model, i as u16).map(|s| look::lighting(s, projection))
                }
            })
            .collect();
        // An X-ray veil never uses contact shade. A palette change can
        // make a veil solid while the pose stays fixed.
        let layers: Vec<_> = surfaces.iter().map(|s| {
            s.as_ref().and_then(|s| passes(frame.mode).position(|p| p.accepts(s.surface)))
        }).collect();
        let contact: Vec<_> = layers.iter().map(|&p| p == Some(0)).collect();
        if cache.contact != contact {
            cache.contact = contact;
            cache.pose = None;
        }
        cache.project(model, &frame.pose, projection, picking, light.map(|l| l.1));
        if self.size.contains(&0) {
            return;
        }
        let indices = light.map_or(&model.indices[..], |(indices, _)| indices);
        if self.samples >= 4 && !picking {
            let paint: Vec<_> = surfaces.iter().map(|s| s.map(|lit| lit.surface)).collect();
            coverage::draw(self, cache.width(), &cache.values, indices, model, &paint, frame, projection);
            return;
        }
        let bins = bands::Bins::new(self, &cache.values, indices, model, &layers, cache.width());
        for (index, pass) in passes(frame.mode).enumerate() {
            if self.smooth && pass.layer.is_some() {
                self.layer.fill(None);
            }
            bins.draw(self, model, indices, cache, &surfaces, index, pass, projection, picking);
            if self.smooth {
                let hits = if pass.layer.is_none() { self.hits.as_slice() } else { &[] };
                let width = self.size[0];
                let layer = &self.layer;
                let rows = self.color.chunks_mut(width * 16).enumerate();
                tak_core::for_each_cpu(rows, cache.width(), background_priority, |(block, pixels)| {
                    let start = block * width * 16;
                    // The edge stencil reaches across horizontal strip boundaries.
                    let from = start.saturating_sub(width);
                    let to = (start + pixels.len() + width).min(layer.len());
                    if !layer[from..to].iter().any(Option::is_some) {
                        return;
                    }
                    for (offset, dest) in pixels.iter_mut().enumerate() {
                        let src = edge_color(layer, hits, start + offset, width);
                        if src[3] > 0. {
                            for k in 0..4 {
                                dest[k] = src[k] + dest[k] * (1. - src[3]);
                            }
                        }
                    }
                });
                continue;
            }
            for (dest, layer) in self.color.iter_mut().zip(&mut self.layer) {
                if let Some(src) = layer.take() {
                    for k in 0..4 {
                        dest[k] = src[k] + dest[k] * (1. - src[3]);
                    }
                }
            }
        }
    }
}

pub(super) fn image(
    model: &Model,
    frame: &Frame,
    projection: Projection,
    size: [usize; 2],
) -> ColorImage {
    let mut raster = Raster::new([size[0] as f32, size[1] as f32], [0., 0.], size);
    raster.samples = samples(8);
    raster.smooth = raster.samples == 2;
    raster.render(model, frame, projection, false);
    raster.into_image()
}

pub(super) fn diagnostic(model: &Model, frame: &Frame, projection: Projection, size: [usize;2],
    count: u8) -> (ColorImage, Vec<Option<u16>>) {
    let mut raster = Raster::new(size.map(|v| v as f32), [0.;2], size);
    raster.samples = count;
    raster.smooth = count == 2;
    raster.render(model, frame, projection, false);
    let hits = std::mem::take(&mut raster.hits);
    (raster.into_image(), hits)
}

#[cfg(test)]
pub(super) fn center_hits(model: &Model, frame: &Frame, projection: Projection, size: [usize; 2]) -> Vec<Option<u16>> {
    let mut raster = Raster::new(size.map(|n| n as f32), [0.; 2], size);
    raster.smooth = false;
    raster.render(model, frame, projection, false);
    raster.hits
}

#[cfg(test)]
#[test]
fn processor_fallback_keeps_depth_hits_and_xray_interiors() {
    use crate::model::camera::{Camera, Preset};
    let (renderer, mut frame) = super::tests::crossing();
    let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(160., 160.));
    let camera = Camera { pivot: v3(0., 0., 0.), distance: 3., yaw: 0., pitch: 0.,
        preset: Preset::Front, ..Camera::default() };
    let projection = Projection::new(&camera.view(rect), rect);
    for mode in [Mode::Solid, Mode::Xray] {
        frame.mode = mode;
        Arc::make_mut(&mut frame.paint)[0].selected = mode == Mode::Xray;
        let render = |smooth| {
            let mut r = Raster::new([160.; 2], [0.; 2], [160; 2]);
            r.smooth = smooth;
            r.render(&renderer.model, &frame, projection, false);
            r
        };
        let center = render(false);
        let smooth = render(true);
        assert_eq!(smooth.hits, center.hits);
        assert_eq!(smooth.depth, center.depth);
        let mut changed = 0;
        for i in 161..center.color.len() - 161 {
            if center.color[i] != smooth.color[i] {
                changed += 1;
                assert!([i - 1, i + 1, i - 160, i + 160].iter()
                    .any(|&j| center.hits[i] != center.hits[j]));
            }
        }
        assert!(changed > 80);
        for count in [4, 8] {
            let mut sampled = Raster::new([160.;2], [0.;2], [160;2]);
            sampled.samples = count;
            sampled.render(&renderer.model, &frame, projection, false);
            assert_eq!(sampled.hits, center.hits);
            assert_eq!(sampled.depth, center.depth);
            assert_eq!(sampled.color[90*160+60], center.color[90*160+60]);
        }
    }
}

#[cfg(test)]
#[test]
fn opaque_structure_steps_mix_but_a_painted_seam_does_not() {
    let mut layer = [Some([0., 0., 0., 1.]); 49];
    let mut tags = [Some(0); 49];
    for i in 0..49 {
        if i % 7 > i / 7 {
            layer[i] = Some([1.; 4]);
            tags[i] = Some(1);
        }
    }
    assert_eq!(edge_color(&layer, &tags, 24, 7), [0.25, 0.25, 0.25, 1.]);
    assert_eq!(edge_color(&layer, &tags, 25, 7), [0.75, 0.75, 0.75, 1.]);
    tags.fill(Some(0));
    for (i, color) in layer.iter().enumerate() {
        assert_eq!(edge_color(&layer, &tags, i, 7), color.unwrap());
    }
}

#[cfg(test)]
#[test]
fn corner_conserves_premultiplied_coverage_on_dark_and_light() {
    let mut layer = vec![None; 49];
    for i in [16, 17, 23, 24, 30, 31, 32] {
        layer[i] = Some([0.25, 0.125, 0., 0.25]);
    }
    for background in [0., 0.5, 1.] {
        let over = |c: [f32; 4]| c[0] + background * (1. - c[3]);
        let mut sum = 0.;
        for i in 0..49 {
            let c = edge_color(&layer, &[], i, 7);
            assert_eq!(c, [c[3], c[3] * 0.5, 0., c[3]]);
            sum += over(c) - over(layer[i].unwrap_or_default());
        }
        assert_eq!(sum, 0.);
    }
}

impl Raster {
    fn into_image(self) -> ColorImage {
        let byte = |x: f32| (x.clamp(0., 1.) * 255.).round() as u8;
        ColorImage {
            size: self.size,
            pixels: self
                .color
                .into_iter()
                .map(|c| {
                    if c == [0.; 4] {
                        Color32::TRANSPARENT
                    } else {
                        Color32::from_rgba_premultiplied(byte(c[0]), byte(c[1]), byte(c[2]), byte(c[3]))
                    }
                })
                .collect(),
        }
    }
}

// A click during a palette change can precede the next color image. Test only
// blocks crossed by its ray. All bounds are built once on the pose worker.
struct Block {
    lo: [f32; 3],
    hi: [f32; 3],
    joints: Vec<usize>,
}
pub(super) struct Picker(Vec<Block>);
const BLOCK: usize = 3 * 32;

impl Picker {
    pub fn new(model: &Model) -> Self {
        Self(
            model
                .indices
                .chunks(BLOCK)
                .map(|indices| {
                    let mut b = Block {
                        lo: [f32::INFINITY; 3],
                        hi: [f32::NEG_INFINITY; 3],
                        joints: Vec::new(),
                    };
                    let mut mask = 0u128;
                    for &i in indices {
                        let v = &model.vertices[i as usize];
                        for k in 0..3 {
                            b.lo[k] = b.lo[k].min(v.position[k]);
                            b.hi[k] = b.hi[k].max(v.position[k]);
                        }
                        for (j, w) in v.joints.into_iter().zip(v.weights) {
                            if w > 0. && j < 128 {
                                mask |= 1u128 << j;
                            }
                        }
                    }
                    while mask != 0 {
                        b.joints.push(mask.trailing_zeros() as usize);
                        mask &= mask - 1;
                    }
                    b
                })
                .collect(),
        )
    }

    pub fn pick(
        &self,
        model: &Model,
        frame: &Frame,
        projection: Projection,
        size: [f32; 2],
        point: [f32; 2],
    ) -> Option<u16> {
        // Two world planes through the ray. Transform their equations back to
        // each joint's rest space. A convex blend cannot cross either plane if
        // every influence places the whole block on the same side.
        let ray = [2. * point[0] / size[0] - 1., 1. - 2. * point[1] / size[1]];
        let planes: Vec<[[f32; 4]; 2]> = frame
            .pose
            .matrices
            .iter()
            .map(|matrix| {
                std::array::from_fn(|k| {
                    let [x, y, z, d] =
                        std::array::from_fn(|i| projection.rows[k][i] - ray[k] * projection.rows[3][i]);
                    std::array::from_fn(|i| {
                        x * matrix[0][i] + y * matrix[1][i] + z * matrix[2][i] + if i == 3 { d } else { 0. }
                    })
                })
            })
            .collect();
        let mut raster = Raster::new(size, [point[0] - 0.5, point[1] - 0.5], [1, 1]);
        let sample = |i: u32| {
            let v = &model.vertices[i as usize];
            let (p, n) = skin(v, &frame.pose)?;
            Some(Clip {
                p: projection.clip(p),
                rest: [0.; 2],
                sample: Sample {
                    position: p,
                    normal: n,
                    open: v.open,
                    seam: v.seam,
                    firm: v.firm,
                    near: 1.,
                },
            })
        };
        // Match the painter's layer order on an exact depth tie.
        for pass in passes(frame.mode) {
            for (b, indices) in self.0.iter().zip(model.indices.chunks(BLOCK)) {
                let crosses = (0..2).all(|k| {
                    let mut lo = f32::INFINITY;
                    let mut hi = f32::NEG_INFINITY;
                    for &j in &b.joints {
                        let a = planes[j][k];
                        let (mut low, mut high) = (a[3], a[3]);
                        for i in 0..3 {
                            let (x, y) = (a[i] * b.lo[i], a[i] * b.hi[i]);
                            low += x.min(y);
                            high += x.max(y);
                        }
                        lo = lo.min(low);
                        hi = hi.max(high);
                    }
                    lo <= 1e-5 && hi >= -1e-5
                });
                if !crosses {
                    continue;
                }
                for tri in indices.chunks_exact(3) {
                    let cell = model.vertices[tri[0] as usize].structure;
                    if model.filler_cells[cell as usize] {
                        continue;
                    }
                    let Some(surface) = frame.surface(model, cell).filter(|s| pass.accepts(*s)) else {
                        continue;
                    };
                    if let (Some(a), Some(b), Some(c)) = (sample(tri[0]), sample(tri[1]), sample(tri[2])) {
                        clipped([a, b, c], |t| {
                            raster.triangle(t, surface, cell, false, projection, 0., true)
                        });
                    }
                }
            }
        }
        raster.hits[0]
    }
}

// One replaceable input and one replaceable result. The painter holds neither
// lock while computing, waking egui or releasing an old image.
pub(super) struct Latest<I, O> {
    slots: Arc<Mutex<(Option<I>, Option<O>)>>,
    stop: Arc<AtomicBool>,
    thread: std::thread::JoinHandle<()>,
}

pub(super) fn background_priority() {
    // SAFETY: names this thread alone. A refusal leaves its priority.
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
        };
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
    // SAFETY: the declaration is the one of pthread/qos.h, and the call changes this thread alone.
    #[cfg(target_os = "macos")]
    unsafe {
        extern "C" {
            fn pthread_set_qos_class_self_np(class: u32, relative_priority: i32) -> i32;
        }
        pthread_set_qos_class_self_np(0x11, 0); // QOS_CLASS_UTILITY
    }
    // SAFETY: takes a number and touches no memory.
    #[cfg(target_os = "linux")]
    unsafe {
        libc::nice(5);
    }
}

impl<I: Send + 'static, O: Send + 'static> Latest<I, O> {
    pub(super) fn start(mut paint: impl FnMut(I, bool) -> O + Send + 'static) -> Self
    where I: Clone {
        Self::with_setup(background_priority, move |request: I| {
            // A scoped helper panic propagates to this owner after all strips stop.
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| paint(request.clone(), false)))
                .unwrap_or_else(|_| paint(request, true))
        })
    }

    pub(super) fn with_setup(
        setup: impl FnOnce() + Send + 'static,
        mut paint: impl FnMut(I) -> O + Send + 'static,
    ) -> Self {
        let slots = Arc::new(Mutex::new((None, None)));
        let stop = Arc::new(AtomicBool::new(false));
        let (shared, cancelled) = (slots.clone(), stop.clone());
        let handle = std::thread::Builder::new()
            .name("anatomy paint".into())
            .spawn(move || {
                setup();
                while !cancelled.load(Ordering::Acquire) {
                    let next = shared.lock().unwrap().0.take();
                    if let Some(request) = next {
                        let output = paint(request);
                        let old = shared.lock().unwrap().1.replace(output);
                        drop(old);
                    } else {
                        std::thread::park();
                    }
                }
            })
            .expect("anatomy paint thread");
        Self {
            slots,
            stop,
            thread: handle,
        }
    }

    pub(super) fn offer(&self, request: I) -> bool {
        if self.stopped() { return false; }
        let Ok(mut slots) = self.slots.try_lock() else {
            return false;
        };
        let old = slots.0.replace(request);
        drop(slots);
        self.thread.thread().unpark();
        drop(old);
        true
    }

    pub(super) fn stopped(&self) -> bool { self.thread.is_finished() }

    pub(super) fn take(&self) -> Option<O> {
        self.slots.try_lock().ok()?.1.take()
    }
}

impl<I, O> Drop for Latest<I, O> {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.thread.thread().unpark();
    }
}

pub(crate) fn nearby(file: usize, pose: i64, wanted: usize, current: i64, rate: f64) -> bool {
    file == wanted && recent_pose(pose, current, rate)
}

fn recent_pose(pose: i64, current: i64, rate: f64) -> bool {
    pose == current || (rate.is_finite() && rate > 0. && pose.abs_diff(current) as f64 * 10. <= rate)
}

use std::time::{Duration, Instant};
use tak_core::edit::Revision;


const LIMIT: Duration = Duration::from_millis(30);

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
enum Detail {
    Full,
    ThreeQuarters,
    Half,
    Light,
}

impl Detail {
    fn workers(self, windows: bool, retry: bool) -> usize {
        // Zero lets Vertices::width use the available parallel budget.
        usize::from(retry || (windows && self == Self::Light))
    }

    fn size(self, n: usize) -> usize {
        match self {
            Self::Full => n,
            Self::ThreeQuarters => n - n / 4,
            Self::Half | Self::Light => n.div_ceil(2),
        }
    }

}

struct Preview {
    level: Detail,
    replies: u16,
    peak: Duration,
    recovering: bool,
}

impl Default for Preview {
    fn default() -> Self {
        Self { level: Detail::Light, replies: 0, peak: Duration::ZERO, recovering: false }
    }
}

impl Status {
    /// The shown body is at most 100 ms behind. Lines of the present frame still fit it.
    pub fn near(&self) -> bool { self.shown && self.age_ms <= 100. }
}

impl Preview {
    fn record(&mut self, level: Detail, elapsed: Duration) {
        use Detail::*;
        // A queued picture at the previous level cannot promote the new level.
        if elapsed > LIMIT {
            *self = Self { recovering: true, ..Self::default() };
            return;
        }
        if level != self.level { return; }
        let budget = Duration::from_millis(20);
        if elapsed > budget {
            self.level = match level { Full => ThreeQuarters, ThreeQuarters => Half, _ => Light };
            self.replies = 0;
            self.peak = Duration::ZERO;
            return;
        }
        if level == Full { return; }
        self.peak = self.peak.max(elapsed);
        self.replies += 1;
        if self.replies < if self.recovering { 96 } else { 48 } { return; }
        // The light mesh saves triangle work too. Do not predict it by pixel area.
        self.level = match level {
            Light if self.peak * 4 <= budget => Half,
            Half if self.peak * 9 <= budget * 4 => ThreeQuarters,
            ThreeQuarters if self.peak * 16 <= budget * 9 => Full,
            _ => level,
        };
        if self.level != level { self.recovering = false; }
        self.replies = 0;
        self.peak = Duration::ZERO;
    }
}

#[derive(Clone)]
struct Request {
    file: usize,
    revision: Option<Revision>,
    index: i64,
    activity: Activity,
    frame: Frame,
    style: Decoration,
    size: [usize; 2],
    view: View,
    rect: Rect,
    projection: Projection,
    detail: Detail,
    samples: u8,
    sequence: u64,
}

impl Request {
    fn same_scene(&self, next: &Self) -> bool {
        self.file == next.file
            && self.revision == next.revision
            && self.style == next.style
            && self.frame.mode == next.frame.mode
            && self.frame.lower_only == next.frame.lower_only
            && self.frame.layer_visible == next.frame.layer_visible
            && self.size == next.size
    }
    fn same_pose(&self, next: &Self) -> bool {
        self.index == next.index && Arc::ptr_eq(&self.frame.pose, &next.frame.pose)
    }
    fn exact(&self, next: &Self) -> bool {
        self.same_scene(next)
            && self.same_pose(next)
            && self.projection == next.projection
            && Arc::ptr_eq(&self.frame.paint, &next.frame.paint)
    }
}

struct Answer {
    request: Request,
    image: Arc<ColorImage>,
    midpoint: Option<Arc<ColorImage>>,
    hits: Vec<Option<u16>>,
    uv_rect: Rect,
    grid: Grid,
    elapsed: Duration,
}

// Camera-space Z at the front surface, sampled on a regular grid. A cell
// keeps its corners in world space so a new camera can move it immediately.
struct Grid {
    points: Vec<(Vec3, Pos2)>,
    triangles: Vec<u32>,
    checks: Vec<(Vec3, [usize; 2])>,
}

impl Grid {
    fn new(request: &Request, raster: &Raster) -> Self {
        let [width, height] = raster.size;
        let step = ((width.max(height) + 55) / 56).max(4);
        let nx = width.div_ceil(step);
        let ny = height.div_ceil(step);
        let mut points = Vec::with_capacity((nx + 1) * (ny + 1));
        let mut triangles = Vec::new();
        let mut checks = Vec::new();
        let view = request.view;
        let world = |x: f32, y: f32, z: f32| {
            let dz = if view.ortho_distance.is_some() {
                z * 4096.
            } else {
                2. * NEAR * 4096. / (4096. + NEAR - z * (4096. - NEAR))
            };
            let px = (x + raster.origin[0]) / raster.view[0] - 0.5;
            let py = 0.5 - (y + raster.origin[1]) / raster.view[1];
            let d = view.ortho_distance.unwrap_or(dz) / view.focal_px;
            view.eye
                + view.forward * dz
                + view.right * (px * request.rect.width() * d)
                + view.up * (py * request.rect.height() * d)
        };
        let depth = |x: usize, y: usize| raster.depth[y.min(height - 1) * width + x.min(width - 1)];
        let mut occupied = vec![f32::INFINITY; nx * ny];
        for (y, row) in raster.depth.chunks_exact(width).enumerate() {
            let cells = &mut occupied[y / step * nx..][..nx];
            for (cell, samples) in cells.iter_mut().zip(row.chunks(step)) {
                if !cell.is_finite() {
                    if let Some(&z) = samples.iter().find(|z| z.is_finite()) {
                        *cell = z;
                    }
                }
            }
        }
        // The filter can carry color one pixel over a grid boundary.
        // Only an empty cell next to an occupied cell can need this.
        if raster.smooth {
            for i in 0..occupied.len() {
                if occupied[i].is_finite() { continue; }
                let (x, y) = (i % nx * step, i / nx * step);
                let (r, b) = ((x + step).min(width), (y + step).min(height));
                let edge = |p: usize, d: usize| {
                    let z = raster.depth[d];
                    (z.is_finite() && raster.color[p][3] > 0.).then_some(z)
                };
                let mut z = None;
                if x > 0 && occupied[i-1].is_finite() {
                    z = (y..b).find_map(|v| edge(v*width+x, v*width+x-1));
                }
                if z.is_none() && r < width && occupied[i+1].is_finite() {
                    z = (y..b).find_map(|v| edge(v*width+r-1, v*width+r));
                }
                if z.is_none() && y > 0 && occupied[i-nx].is_finite() {
                    z = (x..r).find_map(|u| edge(y*width+u, (y-1)*width+u));
                }
                if z.is_none() && b < height && occupied[i+nx].is_finite() {
                    z = (x..r).find_map(|u| edge((b-1)*width+u, b*width+u));
                }
                if let Some(z) = z { occupied[i] = z; }
            }
        }
        for &(i, z) in raster.slivers.iter().flatten() {
            let cell = &mut occupied[(i / width / step) * nx + i % width / step];
            if !cell.is_finite() { *cell = z; }
        }
        for iy in 0..=ny {
            for ix in 0..=nx {
                let (x, y) = ((ix * step).min(width), (iy * step).min(height));
                let mut z = depth(x, y);
                // Extend depth through transparent borders. No extra color is drawn there.
                if !z.is_finite() {
                    'search: for d in [1, step / 2, step, step * 2] {
                        for sy in [y.saturating_sub(d), y, y + d] {
                            for sx in [x.saturating_sub(d), x, x + d] {
                                z = depth(sx, sy);
                                if z.is_finite() {
                                    break 'search;
                                }
                            }
                        }
                    }
                }
                // Thin features may fall between every border probe. Preserve
                // the corner's ray instead of moving it to the image center.
                if !z.is_finite() {
                    'corner: for cy in iy.saturating_sub(1)..=iy.min(ny - 1) {
                        for cx in ix.saturating_sub(1)..=ix.min(nx - 1) {
                            z = occupied[cy * nx + cx];
                            if z.is_finite() {
                                break 'corner;
                            }
                        }
                    }
                }
                let uv = egui::pos2(x as f32 / width as f32, y as f32 / height as f32);
                let p = if z.is_finite() {
                    world(x as f32, y as f32, z)
                } else {
                    view.eye + view.forward
                };
                points.push((p, uv));
                if ix == 0 || iy == 0 || !occupied[(iy - 1) * nx + ix - 1].is_finite() {
                    continue;
                }
                let end = points.len() - 1;
                let a = end - nx - 2;
                triangles.extend([
                    a as u32,
                    (a + 1) as u32,
                    end as u32,
                    a as u32,
                    end as u32,
                    (end - 1) as u32,
                ]);
                let mx = (x + (ix - 1) * step) as f32 * 0.5;
                let my = (y + (iy - 1) * step) as f32 * 0.5;
                let mid = depth(mx as usize, my as usize);
                if mid.is_finite() {
                    checks.push((world(mx, my, mid), [a, end]));
                }
            }
        }
        Self {
            points,
            triangles,
            checks,
        }
    }

    fn paint(&self, painter: &egui::Painter, view: &View, texture: egui::TextureId) -> Option<f32> {
        let mut mesh = egui::Mesh::with_texture(texture);
        mesh.vertices.reserve(self.points.len());
        for &(point, uv) in &self.points {
            mesh.vertices.push(egui::epaint::Vertex {
                pos: view.project(point)?.0,
                uv,
                color: Color32::WHITE,
            });
        }
        let mut worst = 0.0_f32;
        for &(world, [a, b]) in &self.checks {
            let estimate = mesh.vertices[a].pos.lerp(mesh.vertices[b].pos, 0.5);
            worst = worst.max(estimate.distance(view.project(world)?.0));
        }
        mesh.indices.clone_from(&self.triangles);
        painter.add(egui::Shape::mesh(mesh));
        Some(worst * painter.ctx().pixels_per_point())
    }
}

fn background_image(
    model: &Model,
    boxes: &[gpu::JointBox],
    used: &[usize],
    cache: &mut Vertices,
    request: Request,
) -> Answer {
    let began = Instant::now();
    let [w, h] = request
        .size
        .map(|v| request.detail.size(v));
    let [x0, y0, x1, y1] = gpu::coverage(
        boxes,
        &request.frame.pose,
        request.projection,
        [w as i32, h as i32],
    );
    let size = [(x1 - x0).max(1) as usize, (y1 - y0).max(1) as usize];
    let mut raster = Raster::new([w as f32, h as f32], [x0 as f32, h as f32 - y1 as f32], size);
    raster.samples = request.samples;
    raster.smooth = raster.samples == 2;
    let light = (request.detail == Detail::Light).then(|| model.lighter.last()).flatten();
    raster.render_list(
        model,
        &request.frame,
        request.projection,
        false,
        light.map(|l| (&l.indices[..], used)),
        cache,
    );
    let grid = Grid::new(&request, &raster);
    let uv_rect = Rect::from_min_max(
        egui::pos2(raster.origin[0] / w as f32, raster.origin[1] / h as f32),
        egui::pos2(
            (raster.origin[0] + size[0] as f32) / w as f32,
            (raster.origin[1] + size[1] as f32) / h as f32,
        ),
    );
    let hits = std::mem::take(&mut raster.hits);
    let image = Arc::new(raster.into_image());
    Answer {
        request,
        image,
        midpoint: None,
        hits,
        grid,
        uv_rect,
        elapsed: began.elapsed(),
    }
}

#[derive(Clone, Copy, Debug, Default, serde::Serialize)]
pub(crate) struct Status {
    pub direct: bool,
    pub shown: bool,
    pub exact: bool,
    pub sequence: u64,
    pub age_frames: u64,
    pub age_ms: f64,
    pub camera_steps: u64,
    pub deviation_px: f32,
    pub worker_ms: f64,
    /// Samples a pixel of the shown picture, 2 for the boundary filter.
    pub samples: u8,
    detail: Option<Detail>,
    pub bytes: usize,
}

/// The view counts as moving this long after a change. Quick wheel notches come 40 ms apart. A
/// slow exact picture started between two of them would hold up the next moving one.
const STILL: Duration = Duration::from_millis(80);

pub(super) struct Front {
    worker: Latest<Request, Answer>,
    restarted: bool,
    pending: Option<Request>,
    ready: Option<Answer>,
    texture: Option<egui::TextureHandle>,
    last_move: Option<Instant>,
    refining: bool,
    motion: Preview,
    seq: u64,
    /// The pass of the window that `status` tells about.
    pass: u64,
    pub status: Status,
    /// The graphics card paints this body now or very soon. Until then only full pictures, up to half a second late.
    pub bridging: bool,
}

impl Front {

    #[cfg(all(test, feature = "private-tests"))]
    pub(super) fn review2_image(&self, ctx:&egui::Context) -> Option<(usize,i64,&Frame)> {
        self.painted(ctx)?;
        let req=&self.ready.as_ref()?.request;
        Some((req.file,req.index,&req.frame))
    }
    #[cfg(test)]
    pub(super) fn stalled(model: Arc<Model>, wait: std::sync::mpsc::Receiver<()>) -> Self {
        let mut front = Self::new(model.clone());
        front.worker = Latest::start(move |request, _| {
            let _ = wait.recv();
            background_image(
                &model,
                &gpu::joint_boxes(&model),
                &[],
                &mut Vertices::default(),
                request,
            )
        });
        front
    }

    #[cfg(any(windows, target_os="macos", test))]
    pub fn direct(&mut self, pose: i64, current: i64, rate: f64, moving: bool) -> bool {
        if !self.hold(pose, current, rate, moving) { return false; }
        self.last_move = None;
        self.pending = None;
        true
    }

    /// The device paints this pass, and the picture that this painter works on still counts.
    #[cfg(any(windows, target_os="macos", test))]
    pub fn hold(&mut self, pose: i64, current: i64, rate: f64, moving: bool) -> bool {
        if pose != current && (!moving || !recent_pose(pose, current, rate)) {
            return false;
        }
        // A later pick must use the current pose, never an older software depth map.
        self.ready = None;
        self.seq += 1;
        self.status = Status {
            shown: true,
            direct: true,
            exact: pose == current && !moving,
            age_frames: pose.abs_diff(current),
            age_ms: if pose == current { 0. } else { pose.abs_diff(current) as f64 * 1000. / rate },
            sequence: self.seq,
            ..Status::default()
        };
        true
    }
    pub(super) fn stopped(&self) -> bool { self.worker.stopped() }

    // Selection reads the last visible depth pass. Never reskin the atlas on a click.
    pub fn hit(&self, rect: Rect, at: Pos2, projection: Projection) -> Option<u16> {
        let answer = self.ready.as_ref()?;
        if !self.status.shown || answer.request.projection != projection {
            return None;
        }
        let uv = egui::pos2(
            (at.x - rect.left()) / rect.width(),
            (at.y - rect.top()) / rect.height(),
        );
        let bounds = answer.uv_rect;
        if !bounds.contains(uv) {
            return None;
        }
        let [w, h] = answer.image.size;
        let x = ((uv.x - bounds.left()) / bounds.width() * w as f32) as usize;
        let y = ((uv.y - bounds.top()) / bounds.height() * h as f32) as usize;
        answer.hits[y.min(h - 1) * w + x.min(w - 1)]
    }

    pub fn new(model: Arc<Model>) -> Self {
        let mut prepared = None;
        let mut cache = Vertices::default();
        let mut previous: Option<(Request, std::sync::Weak<ColorImage>)> = None;
        let worker = Latest::start(move |request: Request, retry| {
            if retry {
                cache = Vertices::default();
            }
            cache.workers = request.detail.workers(cfg!(windows), retry);
            let (boxes, used) = prepared.get_or_insert_with(|| {
                let mut used = vec![false; model.vertices.len()];
                if let Some(light) = model.lighter.last() {
                    for &i in &light.indices {
                        used[i as usize] = true;
                    }
                }
                let indices = used
                    .into_iter()
                    .enumerate()
                    .filter_map(|(i, yes)| yes.then_some(i))
                    .collect::<Vec<_>>();
                (gpu::joint_boxes(&model), indices)
            });
            let mut answer = background_image(&model, boxes, used, &mut cache, request);
            // Ease only the sampling change. Never mix poses or camera positions.
            let next = &answer.request;
            if next.samples == 8 {
                if let Some((last, weak)) = previous.take() {
                    if last.exact(next) {
                        if let Some(old) = weak.upgrade().filter(|p| p.size == answer.image.size) {
                            let mut mid = (*answer.image).clone();
                            for (x, y) in mid.pixels.iter_mut().zip(&old.pixels) {
                                let channel = |k: usize| ((x[k] as u16 + y[k] as u16) / 2) as u8;
                                *x = Color32::from_rgba_premultiplied(channel(0), channel(1), channel(2), channel(3));
                            }
                            answer.midpoint = Some(Arc::new(mid));
                        }
                    }
                }
            } else if next.samples == 2 && next.detail == Detail::Full {
                previous = Some((next.clone(), Arc::downgrade(&answer.image)));
            }
            answer
        });
        Self {
            worker,
            restarted: false,
            pending: None,
            ready: None,
            texture: None,
            last_move: None,
            refining: false,
            motion: Preview::default(),
            seq: 0,
            pass: 0,
            status: Status::default(),
            bridging: false,
        }
    }

    /// Frame and values of the worker's picture that this pass painted.
    pub fn painted(&self, ctx: &egui::Context) -> Option<(i64, &Activity)> {
        let now = self.status.shown && !self.status.direct && self.pass == ctx.cumulative_pass_nr();
        self.ready.as_ref().filter(|_| now).map(|a| (a.request.index, &a.request.activity))
    }

    pub fn draw(
        &mut self,
        scene: &SceneFrame,
        painter: &egui::Painter,
        view: &View,
        rect: Rect,
        index: i64,
        rate: f64,
        revision: Option<Revision>,
        playing: bool,
        export: bool,
    ) -> bool {
        if self.stopped() {
            // The capture owner must see the failure before a replacement accepts work.
            if export || self.restarted {
                self.status = Status::default();
                return false;
            }
            *self = Self::new(scene.renderer.model.clone());
            self.restarted = true;
        }
        self.pass = painter.ctx().cumulative_pass_nr();
        let ppp = painter.ctx().pixels_per_point();
        let mut wanted = Request {
            file: scene.file_id,
            revision,
            index: scene.frame_index,
            activity: scene.activity.clone(),
            frame: scene.frame.clone(),
            style: scene.decoration.clone(),
            view: *view,
            rect,
            projection: Projection::new(view, rect),
            size: [rect.width(), rect.height()].map(|v| (v * ppp).round().max(1.) as usize),
            detail: Detail::Full,
            samples: samples(8),
            sequence: self.seq + 1,
        };
        let now = Instant::now();
        let changed = self.pending.as_ref().is_some_and(|p| {
            p.same_scene(&wanted) && (p.projection != wanted.projection || p.index != wanted.index)
        });
        if export {
            self.last_move = None;
        } else if playing || changed {
            self.last_move = Some(now);
        }
        let moving = self
            .last_move
            .is_some_and(|t| now.duration_since(t) < STILL);
        let plain = LIGHT_CPU_MOTION && !self.bridging && scene.renderer.four_views.load(Ordering::Relaxed);
        if moving {
            wanted.samples = samples(if plain { 1 } else { 2 });
        } else {
            self.last_move = None;
        }
        // A picture may be 100 ms late, 500 ms while it bridges. A blinking body is worse than a late one.
        let reach = if self.bridging { rate * 5. } else { rate };
        if std::mem::take(&mut self.refining) {
            if let (Some(texture), Some(answer)) = (&mut self.texture, &self.ready) {
                texture.set_partial([0, 0], answer.image.clone(), egui::TextureOptions::NEAREST);
            }
        }
        if let Some(mut done) = self.worker.take() {
            let req = &done.request;
            // A slow picture can be too old to show. Its cost still counts.
            if moving && req.samples == wanted.samples && req.same_scene(&wanted) {
                self.motion.record(req.detail, done.elapsed);
            }
            if req.same_scene(&wanted)
                && (req.exact(&wanted)
                    || (moving
                        && nearby(req.file, req.index, wanted.file, index, reach)
                        && (req.index != wanted.index
                            || (req.same_pose(&wanted)
                                && Arc::ptr_eq(&req.frame.paint, &wanted.frame.paint)))))
            {
                let sampling = if req.detail != Detail::Full {
                    egui::TextureOptions::LINEAR
                } else {
                    egui::TextureOptions::NEAREST
                };
                let image = if !moving && !export { done.midpoint.take() } else { None };
                self.refining = image.is_some();
                let image = image.unwrap_or_else(|| done.image.clone());
                match &mut self.texture {
                    Some(texture) if texture.size() == done.image.size => {
                        texture.set_partial([0, 0], image, sampling)
                    }
                    Some(texture) => texture.set(image, sampling),
                    None => {
                        self.texture = Some(painter.ctx().load_texture(
                            "anatomy layer",
                            image,
                            sampling,
                        ))
                    }
                }
                self.ready = Some(done);
            }
        }
        if self.pending.as_ref().is_some_and(|p| !p.same_scene(&wanted)) {
            self.motion = Preview::default();
        }
        if moving && !self.bridging { wanted.detail = if plain { Detail::Light } else { self.motion.level }; }
        if !self
            .pending
            .as_ref()
            .is_some_and(|p| p.exact(&wanted) && p.detail == wanted.detail && p.samples == wanted.samples)
        {
            if self.worker.offer(wanted.clone()) {
                self.seq += 1;
                self.pending = Some(wanted.clone());
            }
        }
        let exact = !self.refining && (!moving || PROBE_SAMPLES.load(Ordering::Relaxed) != 0) && self
            .ready
            .as_ref()
            .is_some_and(|a| a.request.detail == Detail::Full && a.request.samples == wanted.samples && a.request.exact(&wanted) && a.request.index == index);
        if !exact {
            painter.ctx().request_repaint_after(Duration::from_millis(4));
        }
        if moving && !playing {
            painter.ctx().request_repaint_after(STILL);
        }
        self.status = Status::default();
        let (Some(answer), Some(texture)) = (&self.ready, &self.texture) else {
            return false;
        };
        let req = &answer.request;
        if !req.same_scene(&wanted)
            || !nearby(req.file, req.index, wanted.file, index, reach)
            || (!moving && (req.index != index || !req.same_pose(&wanted)))
            || (req.index == wanted.index
                && (!req.same_pose(&wanted) || !Arc::ptr_eq(&req.frame.paint, &wanted.frame.paint)))
        {
            return false;
        }
        let deviation = if req.projection == wanted.projection {
            let to_screen =
                egui::emath::RectTransform::from_to(Rect::from_min_max(Pos2::ZERO, egui::pos2(1., 1.)), rect);
            let bounds = to_screen.transform_rect(answer.uv_rect);
            painter.image(
                texture.id(),
                bounds,
                Rect::from_min_max(Pos2::ZERO, egui::pos2(1., 1.)),
                Color32::WHITE,
            );
            0.
        } else {
            let Some(error) = answer.grid.paint(painter, view, texture.id()) else {
                return false;
            };
            error
        };
        let age = index.abs_diff(req.index);
        self.status = Status {
            direct: false,
            shown: true,
            exact,
            sequence: req.sequence,
            age_frames: age,
            age_ms: age as f64 * 1000. / rate.max(1.),
            camera_steps: self.seq.saturating_sub(req.sequence),
            deviation_px: deviation,
            worker_ms: answer.elapsed.as_secs_f64() * 1000.,
            samples: req.samples,
            detail: Some(req.detail),
            bytes: answer.image.pixels.len() * 4 + std::mem::size_of_val(&answer.hits[..]),
        };
        true
    }
}
