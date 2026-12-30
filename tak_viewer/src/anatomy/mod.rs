//! Shared anatomy scene input, projection, depth drawing and picking.
mod cpu;
pub(crate) mod bars;
mod muscle;
pub(crate) mod notes;
pub(crate) mod driver;
pub(crate) mod panel;
mod gpu;
mod look;
pub(crate) mod offscreen;
pub(crate) mod probe;
mod tests;

use crate::model::activity::Activity;
use crate::model::camera::{View, NEAR};
use crate::platform::bench_timing::ms_since;
use eframe::egui::{self, ColorImage, Pos2, Rect};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex, PoisonError,
};
use tak_core::anatomy::{back::Strength, Layer, Model, Pose, Vertex};
use tak_core::geom::{v3, Vec3};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Solid,
    Xray,
}

const LIGHT_CPU_MOTION: bool = cfg!(windows);

/// The isolated probe can request a sample count. 0 leaves the normal ones.
static PROBE_SAMPLES: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
fn samples(normal: u8) -> u8 {
    match PROBE_SAMPLES.load(Ordering::Relaxed) {
        0 => normal,
        n => n,
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Paint {
    /// sRGB and shading strength. Visibility is separate from shading.
    pub rgba: [f32; 4],
    pub visible: bool,
    pub selected: bool,
    /// What EMG Colors shows here. A pick covers it.
    pub signal: muscle::Signal,
}

#[derive(Clone)]
pub struct Frame {
    pub pose: Arc<Pose>,
    /// One entry per Model::structures, in that order.
    pub paint: Arc<[Paint]>,
    pub mode: Mode,
    pub layer_visible: [bool; 4],
    pub lower_only: bool,
    /// Stretch intensity before copying it to surface fascia.
    pub direct_stretch: Arc<[f32]>,
}

#[derive(Clone, Copy)]
struct Surface {
    color: [f32; 4],
    layer: Layer,
    solid: bool,
    /// Above 0: share of own light on a muscle with a signal. Below 0: slanted lines on one without.
    finish: f32,
    /// Three strengths of the long back muscle. Color and finish then change along it, pixel by pixel.
    places: Option<[Strength; 3]>,
}

impl Surface {
    /// Some pixels ask for their place on the body at rest.
    fn needs_rest(&self) -> bool { self.finish < 0. || self.places.is_some() }
}

impl Frame {
    /// EMG Colors shows something on this body.
    pub(crate) fn signals(&self) -> bool {
        self.paint.iter().any(|p| p.signal != muscle::Signal::Off && !p.selected)
    }
    pub fn new(model: &Model, pose: Arc<Pose>) -> Self {
        Self {
            pose,
            paint: default_paint(model),
            mode: Mode::Solid,
            layer_visible: [true; 4],
            lower_only: false,
            direct_stretch: Arc::from([]),
        }
    }
}

fn default_paint(model: &Model) -> Arc<[Paint]> {
        model
            .structures
            .iter()
            .map(|s| {
                let rgb = model.default_colors[s.layer as usize].map(|c| c as f32 / 255.);
                Paint {
                    rgba: [rgb[0], rgb[1], rgb[2], 1.],
                    visible: true,
                    selected: false,
                    signal: Default::default(),
                }
            })
            .collect::<Vec<_>>()
            .into()
}

impl Frame {
    fn surface(&self, model: &Model, cell: u16) -> Option<Surface> {
        let index = model.cells.get(cell as usize).copied().flatten()?;
        let paint = self.paint.get(index)?;
        let layer = model.structures[index].layer;
        if !self.layer_visible[layer as usize]
            || (self.lower_only && !model.lower_cells[cell as usize])
            || (self.mode == Mode::Xray && model.filler_cells[cell as usize])
        {
            return None;
        }
        // A cover shows a picked structure below it, never a signal below it.
        let picked = if self.mode != Mode::Solid { None } else {
            model.patch_deep[cell as usize].iter().filter_map(|&i| self.paint.get(i)).find(|p| p.selected && p.visible)
        };
        let from = picked.unwrap_or(paint);
        // Inherit the pick color without undoing the cover's reduced shading.
        let mut color = from.rgba;
        color[3] = color[3].min(paint.rgba[3]);
        let solid = paint.selected || (self.mode == Mode::Xray && paint.rgba[3] < 1.);
        if self.mode == Mode::Xray && solid {
            color[3] = model.shown_alone;
        }
        paint.visible.then(|| Surface {
            color,
            layer,
            solid,
            finish: muscle::finish(from, layer == Layer::Muscles && !model.filler_cells[cell as usize]),
            places: muscle::places(from),
        })
    }
}

#[derive(Clone, Copy)]
struct Pass {
    layer: Option<Layer>,
    xray: bool,
}

impl Pass {
    fn accepts(self, surface: Surface) -> bool {
        match self.layer {
            Some(layer) => surface.layer == layer && !surface.solid,
            None => !self.xray || surface.solid || surface.layer == Layer::Bones,
        }
    }
}

fn passes(mode: Mode) -> impl Iterator<Item = Pass> {
    let xray = mode == Mode::Xray;
    [
        None,
        Some(Layer::Muscles),
        Some(Layer::Connective),
        Some(Layer::Shell),
    ]
    .into_iter()
    .take(if xray { 4 } else { 1 })
    .map(move |layer| Pass { layer, xray })
}

#[derive(Clone, Copy, PartialEq)]
struct Projection {
    rows: [[f32; 4]; 4],
    /// Right, up and towards the camera.
    axes: [Vec3; 3],
    eye: Vec3,
    orthographic: bool,
    /// Metres per pixel, multiplied by physical image height (per metre of distance in perspective).
    pixel_height: f32,
}

impl Projection {
    fn new(view: &View, rect: Rect) -> Self {
        let row = |axis: Vec3, scale: f32, offset: f32| {
            [
                axis.x * scale,
                axis.y * scale,
                axis.z * scale,
                offset - axis.dot(view.eye) * scale,
            ]
        };
        let sx = 2. * view.focal_px / rect.width();
        let sy = 2. * view.focal_px / rect.height();
        let rows = if let Some(distance) = view.orthographic_distance() {
            [
                row(view.right, sx / distance, 0.),
                row(view.up, sy / distance, 0.),
                row(view.forward, 1. / 4096., 0.),
                [0., 0., 0., 1.],
            ]
        } else {
            let far = 4096.;
            [
                row(view.right, sx, 0.),
                row(view.up, sy, 0.),
                row(
                    view.forward,
                    (far + NEAR) / (far - NEAR),
                    -2. * far * NEAR / (far - NEAR),
                ),
                row(view.forward, 1., 0.),
            ]
        };
        Self {
            rows,
            axes: [view.right, view.up, view.forward * -1.],
            eye: view.eye,
            orthographic: view.orthographic_distance().is_some(),
            pixel_height: rect.height() / view.focal_px * view.orthographic_distance().unwrap_or(1.),
        }
    }
    fn clip(self, p: Vec3) -> [f32; 4] {
        self.rows
            .map(|r| r[0] * p.x + r[1] * p.y + r[2] * p.z + r[3])
    }
    fn metres_per_pixel(self, p: Vec3, height: f32) -> f32 {
        let distance = if self.orthographic { 1. } else { (self.eye - p).dot(self.axes[2]) };
        self.pixel_height * distance / height
    }
}

fn skin(v: &Vertex, pose: &Pose) -> Option<(Vec3, Vec3)> {
    let mut p = [0.; 3];
    let mut n = [0.; 3];
    for (j, w) in v.joints.into_iter().zip(v.weights) {
        if w <= 0. {
            continue;
        }
        if !*pose.visible.get(j as usize)? {
            return None;
        }
        let m = &pose.matrices[j as usize];
        for k in 0..3 {
            let r = m[k];
            p[k] += w * (r[0] * v.position[0] + r[1] * v.position[1] + r[2] * v.position[2] + r[3]);
            n[k] += w * (r[0] * v.normal[0] + r[1] * v.normal[1] + r[2] * v.normal[2]);
        }
    }
    Some((Vec3::from_arr(p), Vec3::from_arr(n)))
}

pub struct Renderer {
    picker: cpu::Picker,
    contacts: std::sync::OnceLock<Vec<Vec<usize>>>,
    #[cfg(windows)]
    join: Mutex<gpu::Join>,
    /// The first try to get the card, or the refusal before a later one.
    #[cfg(windows)]
    asked: Mutex<Option<std::time::Instant>>,
    // Only the UI touches the front. The worker never acquires this mutex.
    front: Mutex<Option<cpu::Front>>,
    four_views: AtomicBool,
    stage: gpu::Stage,
    pub model: Arc<Model>,
    pub catalog: panel::Catalog,
    pub default_paint: Arc<[Paint]>,
    gpu: Mutex<Option<gpu::Gpu>>,
    repaint: Mutex<Option<egui::Context>>,
    timings: Option<Arc<Mutex<Vec<gpu::Timing>>>>,
}

/// The scene owner publishes the new pose only for the matching displayed file/frame.
pub struct SceneFrame {
    pub file_id: usize,
    pub frame_index: i64,
    pub renderer: Arc<Renderer>,
    pub frame: Frame,
    pub original: Frame,
    pub activity: Activity,
    /// Leg points of the frames around this one, for the joint bars.
    pub legs: bars::Track,
    pub decoration: Decoration,
    pub pick_name: Option<String>,
}

pub(crate) type Decoration = Option<(panel::Display, panel::Chosen, Option<panel::JointFocus>,
    crate::model::activity::Generation)>;
pub(crate) use cpu::{nearby, Status};
#[cfg(windows)]
pub(crate) use gpu::device_started;

impl SceneFrame {

    #[cfg(all(test, feature = "private-tests"))]
    pub(crate) fn review2_back(&self, ctx:&egui::Context, side:usize) -> Option<(i64, Activity)> {
        let (n,act)=self.drawn(ctx);
        let front=self.renderer.front.lock().unwrap();
        let (file,real,frame)=front.as_ref()?.review2_image(ctx)?;
        assert_eq!((file,real),(self.file_id,n));
        let back=self.renderer.catalog.index(["erector_spinae_l","erector_spinae_r"][side]).unwrap();
        assert_eq!(frame.paint[back].signal,muscle::Signal::Places(act.back(side)));
        Some((n,act))
    }
    /// Two crossing triangles as the anatomy of this file and frame.
    #[cfg(test)]
    pub(crate) fn sample(file_id: usize, frame_index: i64) -> Self {
        let (renderer, frame) = tests::crossing();
        Self { file_id, frame_index, renderer, original: frame.clone(), frame, activity: Default::default(),
            legs: Default::default(), decoration: None, pick_name: None }
    }

    #[cfg(windows)]
    pub(crate) fn join_card(&self, ctx: &egui::Context, view: View, rect: Rect, four_views: bool) {
        if !probe::DIRECT.load(Ordering::Relaxed) {
            self.renderer.four_views.store(four_views, Ordering::Relaxed);
            gpu::Join::go_on(&self.renderer, ctx, &self.frame, view, rect);
        }
    }

    pub(crate) fn pick_live(&self, view: &View, rect: Rect, at: Pos2) -> Option<&str> {
        let front = self.renderer.front.try_lock().ok()?;
        let cell = front.as_ref()?.hit(rect, at, Projection::new(view,rect))? as usize;
        let model = &self.renderer.model;
        if model.filler_cells[cell] || self.frame.surface(model, cell as u16).is_none() { return None; }
        Some(&model.structures[model.cells[cell]?].id)
    }

    pub(crate) fn paint_live(&self, painter: &egui::Painter, view: &View, rect: Rect,
        frame: i64, rate: f64, revision: Option<tak_core::edit::Revision>, moving: bool, export: bool) -> bool {
        if !rect.is_positive() || !self.frame.pose.matches(&self.renderer.model) { return false; }
        let Ok(mut slot) = self.renderer.front.try_lock() else { return false; };
        let front = slot.get_or_insert_with(|| cpu::Front::new(self.renderer.model.clone()));
        #[cfg(any(windows,target_os="macos"))]
        if !export && probe::DIRECT.load(Ordering::Relaxed) {
            if !front.direct(self.frame_index,frame,rate,moving) { return false; }
            front.status.exact = false;
            self.renderer.paint_layer(painter, &self.frame, view, rect, !moving);
            return true;
        }
        #[cfg(windows)]
        let mut hold = false;
        #[cfg(windows)]
        if !export && !cpu_capture(painter.ctx()) {
            let (ready, card) = match &mut *lock(&self.renderer.gpu) {
                Some(g) => {
                    g.rest(moving);
                    let able = g.can_draw(&self.frame);
                    hold = able && front.status.direct && front.status.shown;
                    (g.ready_for(moving) && able, g.moves() && able)
                }
                None => (false, gpu::Join::expected(&self.renderer, painter.ctx())),
            };
            if ready && front.direct(self.frame_index, frame, rate, moving) {
                front.status.exact = false;
                self.renderer.paint_layer(painter, &self.frame, view, rect, !moving);
                return true;
            }
            front.bridging = card;
        }
        let drawn = front.draw(self, painter, view, rect, frame, rate, revision, moving, export);
        // The card hands over. Its picture stays until the other painter has one.
        #[cfg(windows)]
        if !drawn && hold && front.hold(self.frame_index, frame, rate, moving) {
            front.status.exact = false;
            self.renderer.paint_layer(painter, &self.frame, view, rect, !moving);
            return true;
        }
        drawn
    }

    pub(crate) fn painter_stopped(&self) -> bool {
        self.renderer.front.try_lock().is_ok_and(|f| f.as_ref().is_some_and(cpu::Front::stopped))
    }

    /// The frame of the body that this pass painted, with its joint speeds and muscle strengths. A
    /// picture from the worker can be some frames older than this scene. Ask after the 3D view.
    pub(crate) fn drawn(&self, ctx: &egui::Context) -> (i64, Activity) {
        let front = self.renderer.front.try_lock().ok();
        match front.as_ref().and_then(|front| front.as_ref()?.painted(ctx)) {
            Some((frame, activity)) if frame != self.frame_index => (frame, activity.clone()),
            _ => (self.frame_index, self.activity.clone()),
        }
    }

    /// As if a picture of an earlier pose were on screen.
    #[cfg(test)]
    pub(crate) fn show_late(&self, age_ms: f64) {
        let mut slot = self.renderer.front.lock().unwrap();
        let front = slot.get_or_insert_with(|| cpu::Front::new(self.renderer.model.clone()));
        front.status = Status::default();
        (front.status.shown, front.status.age_ms) = (true, age_ms);
    }

    pub(crate) fn status(&self) -> Status {
        self.renderer.front.try_lock().ok().and_then(|f| f.as_ref().map(|p| p.status)).unwrap_or_default()
    }
}

/// A crash that poisoned a lock leaves whole objects behind.
fn lock<T>(slot: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    slot.lock().unwrap_or_else(PoisonError::into_inner)
}

static RETIRED: Mutex<Vec<gpu::Gpu>> = Mutex::new(Vec::new());
static RETIRE_PENDING: AtomicBool = AtomicBool::new(false);

fn retire(gpu: gpu::Gpu) {
    lock(&RETIRED).push(gpu);
    RETIRE_PENDING.store(true, Ordering::Release);
}

impl Drop for Renderer {
    /// This also runs while a crash takes the window down. A second panic would then end the program on the
    /// spot, before anything else is cleaned up. So locks that the crash poisoned are taken all the same:
    /// their contents are only handed on. The graphics objects still wait for their own context.
    fn drop(&mut self) {
        if let Some(gpu) = self.gpu.get_mut().unwrap_or_else(PoisonError::into_inner).take() {
            retire(gpu);
            if let Some(ctx) = self.repaint.get_mut().unwrap_or_else(PoisonError::into_inner).take() {
                ctx.request_repaint();
            }
        }
    }
}

/// Queue GL deletion on the current context even if the source pane was closed or hidden.
pub fn retire_gpu(ctx: &egui::Context) {
    if !RETIRE_PENDING.load(Ordering::Acquire) {
        return;
    }
    let painter = ctx.layer_painter(egui::LayerId::background());
    painter.add(egui::PaintCallback {
        rect: Rect::from_min_size(Pos2::ZERO, egui::vec2(1., 1.)),
        callback: Arc::new(eframe::egui_glow::CallbackFn::new(|_, painter| {
            let gl = painter.gl();
            let mut retired = RETIRED.lock().unwrap_or_else(PoisonError::into_inner);
            let mut i = 0;
            while i < retired.len() {
                if retired[i].belongs_to(gl) {
                    // SAFETY: the window paints with this context current, and these objects belong to it.
                    unsafe {
                        retired.swap_remove(i).destroy(gl);
                    }
                } else {
                    i += 1;
                }
            }
            RETIRE_PENDING.store(!retired.is_empty(), Ordering::Release);
        })),
    });
}

// Built once on the calibration worker. Patch cells belong to their covering structure.
fn rest_contacts(model: &Model) -> Vec<Vec<usize>> {
    use std::collections::{HashMap, HashSet};
    const STEP: f32 = 0.005;
    let mut grid = HashMap::<[i32; 3], Vec<(usize, [f32; 3])>>::new();
    let mut contacts = vec![HashSet::new(); model.structures.len()];
    for vertex in &model.vertices {
        let Some(i) = model.cells[vertex.structure as usize] else { continue };
        let p = vertex.position;
        let key = p.map(|v| (v / STEP).floor() as i32);
        let [x, y, z] = key;
        for a in x-1..=x+1 {
            for b in y-1..=y+1 {
                for c in z-1..=z+1 {
                    let Some(bucket) = grid.get(&[a, b, c]) else { continue };
                    for &(j, q) in bucket {
                        if i == j { continue; }
                        let d2 = (p[0]-q[0]).powi(2) + (p[1]-q[1]).powi(2) + (p[2]-q[2]).powi(2);
                        if d2 <= STEP * STEP {
                            contacts[i].insert(j);
                            contacts[j].insert(i);
                        }
                    }
                }
            }
        }
        grid.entry(key).or_default().push((i, p));
    }
    contacts.into_iter().map(|set| set.into_iter().collect()).collect()
}

impl Renderer {
    pub fn new(model: Arc<Model>) -> Arc<Self> {
        Self::with_timings(model, None)
    }
    fn with_timings(model: Arc<Model>, timings: Option<Arc<Mutex<Vec<gpu::Timing>>>>) -> Arc<Self> {
        Self::prepare(model, timings, |_| {})
    }
    fn prepare(model: Arc<Model>, timings: Option<Arc<Mutex<Vec<gpu::Timing>>>>,
               start_device: impl FnOnce(&Arc<Self>)) -> Arc<Self> {
        let renderer = Arc::new(Self {
            picker: cpu::Picker::new(&model),
            contacts: Default::default(),
            #[cfg(windows)]
            join: Mutex::default(),
            #[cfg(windows)]
            asked: Mutex::default(),
            front: Mutex::new(None),
            four_views: AtomicBool::new(false),
            stage: gpu::Stage::Complete,
            catalog: panel::Catalog::new(&model),
            default_paint: default_paint(&model),
            model,
            gpu: Mutex::new(None),
            repaint: Mutex::new(None),
            timings,
        });
        // The graphics card needs geometry and pose only. Scene publication
        // still waits here for the table used by hide and selection.
        start_device(&renderer);
        renderer.contacts.get_or_init(|| rest_contacts(&renderer.model));
        renderer
    }
    fn neighbors(&self, cell: usize) -> Option<&Vec<usize>> {
        self.contacts.get()?.get(cell)
    }
    pub fn pick(&self, frame: &Frame, view: &View, rect: Rect, pointer: Pos2) -> Option<&str> {
        if !rect.contains(pointer) || !frame.pose.matches(&self.model) {
            return None;
        }
        let projection = Projection::new(view, rect);
        let pixel = [pointer.x - rect.left(), pointer.y - rect.top()];
        let hit = self.picker.pick(
            &self.model,
            frame,
            projection,
            [rect.width(), rect.height()],
            pixel,
        )?;
        let index = self.model.cells[hit as usize]?;
        Some(&self.model.structures[index].id)
    }
    pub fn image(&self, frame: &Frame, view: &View, rect: Rect, size: [usize; 2]) -> ColorImage {
        cpu::image(&self.model, frame, Projection::new(view, rect), size)
    }
    pub fn paint(
        self: &Arc<Self>,
        painter: &egui::Painter,
        frame: &Frame,
        view: &View,
        rect: Rect,
    ) {
        self.paint_layer(painter, frame, view, rect, true);
    }
    fn paint_layer(self: &Arc<Self>, painter: &egui::Painter, frame: &Frame, view: &View, rect: Rect, multisample: bool) {
        if !rect.is_positive() || !frame.pose.matches(&self.model) {
            return;
        }
        let able = !self.gpu.try_lock().is_ok_and(|g| g.as_ref().is_some_and(|g| !g.can_draw(frame)));
        if cpu_capture(painter.ctx()) || !able {
            let ppp = painter.ctx().pixels_per_point();
            let size = [
                (rect.width() * ppp).round().max(1.) as usize,
                (rect.height() * ppp).round().max(1.) as usize,
            ];
            let texture = painter.ctx().load_texture(
                "anatomy",
                self.image(frame, view, rect, size),
                egui::TextureOptions::NEAREST,
            );
            painter.image(
                texture.id(),
                rect,
                Rect::from_min_max(egui::pos2(0., 0.), egui::pos2(1., 1.)),
                egui::Color32::WHITE,
            );
            return;
        }
        {
            let mut repaint = self.repaint.lock().unwrap_or_else(PoisonError::into_inner);
            if repaint.is_none() {
                *repaint = Some(painter.ctx().clone());
            }
        }
        let renderer = self.clone();
        let frame = frame.clone();
        let projection = Projection::new(view, rect);
        painter.add(egui::PaintCallback {
            rect,
            callback: Arc::new(eframe::egui_glow::CallbackFn::new(move |info, painter| {
                let gl = painter.gl();
                #[cfg(windows)]
                let size = info.viewport_in_pixels();
                // A crash inside `gpu.paint` leaves whole objects, at worst one target fewer.
                let mut gpu = renderer.gpu.lock().unwrap_or_else(PoisonError::into_inner);
                // The old names cannot be drawn or freed on another context.
                // Let the next frame use the worker while the new context is tested.
                if gpu.as_ref().is_some_and(|g| !g.belongs_to(gl)) {
                    retire(gpu.take().unwrap());
                    if let Ok(mut front) = renderer.front.try_lock() {
                        if let Some(f) = front.as_mut() { f.status = Status::default(); }
                    }
                    #[cfg(windows)]
                    {
                        *lock(&renderer.join) = gpu::Join::default();
                        *lock(&renderer.asked) = None;
                    }
                    if let Some(ctx) = renderer.repaint.lock().unwrap_or_else(PoisonError::into_inner).as_ref() {
                        ctx.request_repaint();
                    }
                    return;
                }
                let mut timing = renderer.timings.as_ref().map(|_| gpu::Timing::default());
                if gpu.is_none() {
                    let start = timing.as_ref().map(|_| std::time::Instant::now());
                    // SAFETY: the window paints with this context current.
                    match unsafe { gpu::Gpu::new(gl, &renderer.model, renderer.stage) } {
                        Ok(created) => *gpu = Some(created),
                        Err(error) => {
                            eprintln!("Anatomy graphics: {error}");
                            return;
                        }
                    }
                    if let (Some(timing), Some(start)) = (&mut timing, start) {
                        timing.built = true;
                        timing.build_ms = ms_since(start);
                    }
                }
                if let Some(gpu) = gpu.as_mut() {
                    // SAFETY: as above. All panes of a window share its one context.
                    unsafe {
                        let timed = !multisample && gpu.start_clock(gl);
                        gpu.paint(gl, &renderer.model, &frame, projection, info, multisample, timing.as_mut());
                        if timed { gpu.stop_clock(gl); }
                    }
                    if let Ok(mut slot) = renderer.front.try_lock() {
                        if let Some(front) = slot.as_mut().filter(|p| p.status.direct) {
                            front.status.shown = gpu.presented.is_some();
                            front.status.samples = gpu.presented.unwrap_or(0);
                            // Four where the driver gives no eight.
                            front.status.exact = multisample && front.status.age_frames == 0
                                && gpu.presented >= Some(gpu.rest_samples().min(4)) && gpu.refine_after().is_none();
                        }
                    }
                    // The device just turned out to lack the program. The next picture comes from the processor.
                    let delay = if gpu.can_draw(&frame) { gpu.refine_after() } else { Some(Default::default()) };
                    if let Some(delay) = delay {
                        if let Some(ctx) = renderer.repaint.lock().unwrap_or_else(PoisonError::into_inner).as_ref() {
                            ctx.request_repaint_after(delay);
                        }
                    }
                }
                // SAFETY: as above.
                #[cfg(windows)]
                if size.width_px > 0 && size.height_px > 0 && gpu.as_ref().is_some_and(|g| unsafe { g.failed(gl, &frame) }) {
                    retire(gpu.take().unwrap());
                    *lock(&renderer.join) = gpu::Join::Refused(std::time::Instant::now());
                    if let Some(ctx) = lock(&renderer.repaint).as_ref() { ctx.request_repaint(); }
                }
                if let (Some(timings), Some(timing)) = (&renderer.timings, timing) {
                    timings.lock().unwrap().push(timing);
                }
            })),
        });
    }
}

pub fn cpu_capture(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(egui::Id::new("anatomy.cpu"))).unwrap_or(false)
}

pub fn use_cpu(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::new("anatomy.cpu"), true));
}
