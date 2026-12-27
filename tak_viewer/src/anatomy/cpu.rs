use super::*;
use super::look::Sample;
use eframe::egui::Color32;

#[derive(Clone, Copy)]
struct Clip {
    p: [f32; 4],
    sample: Sample,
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
}

impl Vertices {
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
        let mut update = |i: usize| {
            let entry = &mut self.values[i];
            if skin_needed {
                let v = &model.vertices[i];
                *entry = skin(v, pose).map(|(p, n)| Clip {
                    p: [0.; 4],
                    sample: Sample {
                        position: p,
                        normal: n,
                        open: v.open,
                        seam: v.seam,
                        firm: v.firm,
                        near: look::contact(p, n, v.part, &capsules),
                    },
                });
            }
            if let Some(v) = entry {
                v.p = projection.clip(v.sample.position);
            }
        };
        if let Some(indices) = used {
            for &i in indices {
                update(i);
            }
        } else {
            for i in 0..model.vertices.len() {
                update(i);
            }
        }
        self.full = used.is_none() || (!changed && self.full);
        self.pose = Some(pose.clone());
    }
}

struct Raster {
    // View size and sampled rectangle, in pixels. Picking samples just one point.
    view: [f32; 2],
    origin: [f32; 2],
    size: [usize; 2],
    depth: Vec<f32>,
    hits: Vec<Option<u16>>,
    color: Vec<[f32; 4]>,
    layer: Vec<Option<[f32; 4]>>,
}

impl Raster {
    fn new(view: [f32; 2], origin: [f32; 2], size: [usize; 2]) -> Self {
        let count = size[0] * size[1];
        Self {
            view,
            origin,
            size,
            depth: vec![f32::INFINITY; count],
            hits: vec![None; count],
            color: vec![[0.; 4]; count],
            layer: vec![None; count],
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
                self.layer[i] = Some(look::shade(surface, sample, slope, projection, self.view[1], veil));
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
        cache.project(model, &frame.pose, projection, picking, light.map(|l| l.1));
        let vertices = &cache.values;
        let surfaces: Vec<_> = (0..model.cells.len())
            .map(|i| {
                if picking && model.filler_cells[i] {
                    None
                } else {
                    frame.surface(model, i as u16)
                }
            })
            .collect();
        for pass in passes(frame.mode) {
            for tri in light
                .map_or(&model.indices[..], |(indices, _)| indices)
                .chunks_exact(3)
            {
                let [a, b, c] = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
                let cell = model.vertices[a].structure;
                let Some(surface) = surfaces[cell as usize].filter(|s| pass.accepts(*s)) else {
                    continue;
                };
                if let (Some(a), Some(b), Some(c)) = (vertices[a], vertices[b], vertices[c]) {
                    let slope = if picking {
                        0.
                    } else {
                        look::slope([a.sample, b.sample, c.sample])
                    };
                    clipped([a, b, c], |t| {
                        self.triangle(t, surface, cell, pass.layer.is_some(), projection, slope, picking)
                    });
                }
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
    raster.render(model, frame, projection, false);
    raster.into_image()
}

impl Raster {
    fn into_image(self) -> ColorImage {
        let byte = |x: f32| (x.clamp(0., 1.) * 255.).round() as u8;
        ColorImage {
            size: self.size,
            pixels: self
                .color
                .into_iter()
                .map(|c| Color32::from_rgba_premultiplied(byte(c[0]), byte(c[1]), byte(c[2]), byte(c[3])))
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
                let Some(surface) = frame.surface(model, cell) else {
                    continue;
                };
                if let (Some(a), Some(b), Some(c)) = (sample(tri[0]), sample(tri[1]), sample(tri[2])) {
                    clipped([a, b, c], |t| {
                        raster.triangle(t, surface, cell, false, projection, 0., true)
                    });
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
    thread: std::thread::Thread,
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
    pub(super) fn start(paint: impl FnMut(I) -> O + Send + 'static) -> Self {
        Self::with_setup(|| {}, paint)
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
                background_priority();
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
            thread: handle.thread().clone(),
        }
    }

    pub(super) fn offer(&self, request: I) -> bool {
        let Ok(mut slots) = self.slots.try_lock() else {
            return false;
        };
        let old = slots.0.replace(request);
        drop(slots);
        self.thread.unpark();
        drop(old);
        true
    }

    pub(super) fn take(&self) -> Option<O> {
        self.slots.try_lock().ok()?.1.take()
    }
}

impl<I, O> Drop for Latest<I, O> {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.thread.unpark();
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

type Decoration = Option<(panel::Display, Option<panel::Pick>, Option<panel::JointFocus>)>;

#[derive(Clone)]
struct Request {
    file: usize,
    revision: Option<Revision>,
    index: i64,
    frame: Frame,
    style: Decoration,
    size: [usize; 2],
    view: View,
    rect: Rect,
    projection: Projection,
    reduced: bool,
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
        let mut occupied = vec![false; nx * ny];
        for (i, z) in raster.depth.iter().enumerate() {
            if z.is_finite() {
                occupied[(i / width / step) * nx + (i % width / step)] = true;
            }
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
                let uv = egui::pos2(x as f32 / width as f32, y as f32 / height as f32);
                let p = if z.is_finite() {
                    world(x as f32, y as f32, z)
                } else {
                    view.eye + view.forward
                };
                points.push((p, uv));
                if ix == 0 || iy == 0 || !occupied[(iy - 1) * nx + ix - 1] {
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
        .map(|v| if request.reduced { v.div_ceil(2) } else { v });
    let [x0, y0, x1, y1] = gpu::coverage(
        boxes,
        &request.frame.pose,
        request.projection,
        [w as i32, h as i32],
    );
    let size = [(x1 - x0).max(1) as usize, (y1 - y0).max(1) as usize];
    let mut raster = Raster::new([w as f32, h as f32], [x0 as f32, h as f32 - y1 as f32], size);
    let light = request.reduced.then(|| model.lighter.last()).flatten();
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
    pub bytes: usize,
}

/// The view counts as moving this long after a change. Quick wheel notches come 40 ms apart. A
/// slow exact picture started between two of them would hold up the next moving one.
const STILL: Duration = Duration::from_millis(80);

pub(super) struct Front {
    worker: Latest<Request, Answer>,
    pending: Option<Request>,
    ready: Option<Answer>,
    texture: Option<egui::TextureHandle>,
    last_move: Option<Instant>,
    reduce: bool,
    seq: u64,
    pub status: Status,
}

impl Front {
    #[cfg(test)]
    pub(super) fn stalled(model: Arc<Model>, wait: std::sync::mpsc::Receiver<()>) -> Self {
        let mut front = Self::new(model.clone());
        front.worker = Latest::start(move |request| {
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

    #[cfg(any(windows, test))]
    pub fn direct(&mut self, pose: i64, current: i64, rate: f64, moving: bool) -> bool {
        if pose != current && (!moving || !recent_pose(pose, current, rate)) {
            return false;
        }
        // A later pick must use the current pose, never an older software depth map.
        self.ready = None;
        self.seq += 1;
        self.status = Status {
            shown: true,
            direct: true,
            exact: pose == current,
            age_frames: pose.abs_diff(current),
            age_ms: if pose == current { 0. } else { pose.abs_diff(current) as f64 * 1000. / rate },
            sequence: self.seq,
            ..Status::default()
        };
        self.last_move = None;
        self.pending = None;
        true
    }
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
        let worker = Latest::start(move |request| {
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
            background_image(&model, boxes, used, &mut cache, request)
        });
        Self {
            worker,
            pending: None,
            ready: None,
            texture: None,
            last_move: None,
            reduce: false,
            seq: 0,
            status: Status::default(),
        }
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
    ) -> bool {
        let ppp = painter.ctx().pixels_per_point();
        let mut wanted = Request {
            file: scene.file_id,
            revision,
            index: scene.frame_index,
            frame: scene.frame.clone(),
            style: scene.decoration.clone(),
            view: *view,
            rect,
            projection: Projection::new(view, rect),
            size: [rect.width(), rect.height()].map(|v| (v * ppp).round().max(1.) as usize),
            reduced: false,
            sequence: self.seq + 1,
        };
        let now = Instant::now();
        let changed = self.pending.as_ref().is_some_and(|p| {
            p.same_scene(&wanted) && (p.projection != wanted.projection || p.index != wanted.index)
        });
        if playing || changed {
            self.last_move = Some(now);
        }
        let moving = self
            .last_move
            .is_some_and(|t| now.duration_since(t) < STILL);
        if !moving {
            self.last_move = None;
        }
        if let Some(done) = self.worker.take() {
            let req = &done.request;
            if req.same_scene(&wanted)
                && (req.exact(&wanted)
                    || (moving
                        && nearby(req.file, req.index, wanted.file, index, rate)
                        && (req.index != wanted.index
                            || (req.same_pose(&wanted)
                                && Arc::ptr_eq(&req.frame.paint, &wanted.frame.paint)))))
            {
                if !req.reduced && (!moving || self.ready.is_none()) {
                    self.reduce = done.elapsed > Duration::from_millis(2);
                }
                let sampling = if req.reduced {
                    egui::TextureOptions::LINEAR
                } else {
                    egui::TextureOptions::NEAREST
                };
                match &mut self.texture {
                    Some(texture) if texture.size() == done.image.size => {
                        texture.set_partial([0, 0], done.image.clone(), sampling)
                    }
                    Some(texture) => texture.set(done.image.clone(), sampling),
                    None => {
                        self.texture = Some(painter.ctx().load_texture(
                            "anatomy layer",
                            done.image.clone(),
                            sampling,
                        ))
                    }
                }
                self.ready = Some(done);
            }
        }
        wanted.reduced = moving && self.reduce;
        if !self
            .pending
            .as_ref()
            .is_some_and(|p| p.exact(&wanted) && p.reduced == wanted.reduced)
        {
            if self.worker.offer(wanted.clone()) {
                self.seq += 1;
                self.pending = Some(wanted.clone());
            }
        }
        let exact = self
            .ready
            .as_ref()
            .is_some_and(|a| !a.request.reduced && a.request.exact(&wanted) && a.request.index == index);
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
            || !nearby(req.file, req.index, wanted.file, index, rate)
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
            bytes: answer.image.pixels.len() * 4 + std::mem::size_of_val(&answer.hits[..]),
        };
        true
    }
}
