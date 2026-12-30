//! Native glow callback. Private layer textures and depth per pane.
//!
//! # Safety
//! What every `unsafe fn` here asks of its caller: the context of `gl` is current on this thread, and the
//! objects of `self` were made in it or in a context that shares its objects.
use super::*;
use crate::platform::bench_timing::ms_since;
mod multi;
mod budget;
mod shaders;
use shaders::*;
use eframe::egui::PaintCallbackInfo;
use eframe::glow::{self, HasContext};
use std::time::{Duration, Instant};

/// Stage removal is only selected by the off-screen probe.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Stage {
    #[default]
    Complete,
    NoBlend,
    Flat,
    VertexOnly,
    TargetsOnly,
    SkinOnly,
    Off,
}

#[derive(Default, serde::Serialize)]
pub(super) struct Timing {
    pub build_ms: f64,
    pub built: bool,
    pub target_ms: f64,
    pub target_allocated: bool,
    pub upload_ms: f64,
    pub pose_uploaded: bool,
    pub palette_uploaded: bool,
    pub draw_ms: f64,
    pub draw_calls: usize,
    pub reused: bool,
    pub detail: u8,
    /// 0 = every triangle, higher = lighter lists.
    pub level: usize,
}

fn bytes<T>(data: &[T]) -> &[u8] {
    // SAFETY: all callers pass plain f32 or u32 values. Those have no padding, and the length is their own.
    unsafe { std::slice::from_raw_parts(data.as_ptr().cast(), std::mem::size_of_val(data)) }
}

unsafe fn color_texture(gl: &glow::Context) -> Result<glow::Texture, String> {
    let result = texture(gl)?;
    for filter in [glow::TEXTURE_MIN_FILTER, glow::TEXTURE_MAG_FILTER] {
        gl.tex_parameter_i32(glow::TEXTURE_2D, filter, glow::LINEAR as i32);
    }
    Ok(result)
}

unsafe fn texture(gl: &glow::Context) -> Result<glow::Texture, String> {
    let tex = gl.create_texture()?;
    gl.bind_texture(glow::TEXTURE_2D, Some(tex));
    for param in [glow::TEXTURE_MIN_FILTER, glow::TEXTURE_MAG_FILTER] {
        gl.tex_parameter_i32(glow::TEXTURE_2D, param, glow::NEAREST as i32);
    }
    for param in [glow::TEXTURE_WRAP_S, glow::TEXTURE_WRAP_T] {
        gl.tex_parameter_i32(glow::TEXTURE_2D, param, glow::CLAMP_TO_EDGE as i32);
    }
    Ok(tex)
}

/// Room for a color picture of this size in the texture bound now.
unsafe fn color_storage(gl: &glow::Context, [w, h]: [i32; 2]) {
    gl.tex_image_2d(glow::TEXTURE_2D, 0, glow::RGBA8 as i32, w, h, 0, glow::RGBA,
        glow::UNSIGNED_BYTE, None);
}

/// What the window had bound before a picture, to put back after it.
struct Outside {
    draw: Option<glow::Framebuffer>,
    read: Option<glow::Framebuffer>,
    srgb: bool,
}

impl Outside {
    unsafe fn read(gl: &glow::Context) -> Self {
        Self {
            draw: gl.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING),
            read: gl.get_parameter_framebuffer(glow::READ_FRAMEBUFFER_BINDING),
            srgb: gl.is_enabled(glow::FRAMEBUFFER_SRGB),
        }
    }

    unsafe fn restore(&self, gl: &glow::Context) {
        gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, self.draw);
        gl.bind_framebuffer(glow::READ_FRAMEBUFFER, self.read);
        self.restore_srgb(gl);
    }

    unsafe fn restore_srgb(&self, gl: &glow::Context) {
        if self.srgb {
            gl.enable(glow::FRAMEBUFFER_SRGB);
        }
    }
}

pub(super) struct Target {
    pub fbo: glow::Framebuffer,
    pub color: glow::Texture,
    // X-ray layers are retained separately to preserve the original blend order.
    soft: Vec<glow::Texture>,
    picture: Option<Picture>,
    multi: Option<multi::Multi>,
    limit: u8,
    motion: Motion,
    pub(super) depth: glow::Renderbuffer,
    size: [i32; 2],
}

impl Target {
    pub unsafe fn new(gl: &glow::Context) -> Result<Self, String> {
        Ok(Self {
            fbo: gl.create_framebuffer()?,
            color: color_texture(gl)?,
            soft: Vec::new(),
            picture: None,
            multi: None,
            limit: 0,
            motion: Motion::default(),
            depth: gl.create_renderbuffer()?,
            size: [0; 2],
        })
    }
    pub unsafe fn bind(&mut self, gl: &glow::Context, size: [i32; 2]) -> bool {
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.fbo));
        if self.size != size {
            if let Some(old) = self.multi.take() { old.destroy(gl); }
            self.picture = None;
            self.limit = 0;
            let [w, h] = size;
            gl.bind_texture(glow::TEXTURE_2D, Some(self.color));
            color_storage(gl, size);
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(self.color),
                0,
            );
            gl.bind_renderbuffer(glow::RENDERBUFFER, Some(self.depth));
            for &layer in &self.soft {
                gl.bind_texture(glow::TEXTURE_2D, Some(layer));
                color_storage(gl, size);
            }
            gl.renderbuffer_storage(glow::RENDERBUFFER, glow::DEPTH_COMPONENT24, w, h);
            gl.framebuffer_renderbuffer(
                glow::FRAMEBUFFER,
                glow::DEPTH_ATTACHMENT,
                glow::RENDERBUFFER,
                Some(self.depth),
            );
            if gl.check_framebuffer_status(glow::FRAMEBUFFER) != glow::FRAMEBUFFER_COMPLETE {
                return false;
            }
            self.size = size;
        }
        true
    }
    unsafe fn layer(&mut self, gl: &glow::Context, index: usize) -> Result<(), String> {
        while self.soft.len() < index {
            let tex = color_texture(gl)?;
            color_storage(gl, self.size);
            self.soft.push(tex);
            gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0 + self.soft.len() as u32,
                glow::TEXTURE_2D, Some(tex), 0);
        }
        gl.draw_buffer(glow::COLOR_ATTACHMENT0 + index as u32);
        Ok(())
    }

    pub unsafe fn destroy(self, gl: &glow::Context) {
        if let Some(multi) = self.multi { multi.destroy(gl); }
        for t in self.soft { gl.delete_texture(t); }
        gl.delete_framebuffer(self.fbo);
        gl.delete_texture(self.color);
        gl.delete_renderbuffer(self.depth);
    }
}

const REFINE: Duration = Duration::from_millis(80);

#[derive(Default)]
pub(super) struct Motion {
    measured: u8,
    active: Option<(u8, Instant)>,
}

impl Motion {
    pub(super) fn record(&mut self, elapsed: Duration) {
        self.measured = if elapsed >= Duration::from_millis(2) {
            2
        } else if elapsed >= Duration::from_micros(300) {
            1
        } else {
            0
        };
    }

    pub(super) fn detail(&mut self, now: Instant, moving: bool) -> u8 {
        if moving {
            let budget = self.active.map_or(self.measured, |a| a.0);
            self.active = Some((budget, now + REFINE));
        } else if self.active.is_some_and(|(_, deadline)| now >= deadline) {
            self.active = None;
        }
        self.active.map_or(0, |a| a.0)
    }
}

struct Picture {
    pose: Arc<Pose>,
    paint: Arc<[Paint]>,
    layers: [bool; 4],
    lower: bool,
    mode: Mode,
    projection: Projection,
    detail: u8,
    samples: u8,
    level: usize,
    bounds: [i32; 4],
    passes: u8,
}

impl Picture {
    fn same_style(&self, frame: &Frame) -> bool {
        self.layers == frame.layer_visible && self.lower == frame.lower_only && self.mode == frame.mode
    }

    fn moving(&self, frame: &Frame, projection: Projection) -> bool {
        !Arc::ptr_eq(&self.pose, &frame.pose) || self.projection != projection
    }
}

// The positive skin weights form a convex combination. Each transformed vertex lies
// inside the projected hull of the boxes of all joints that can contribute to it.
#[derive(Clone, Copy)]
pub(super) struct JointBox {
    lo: [f32; 3],
    hi: [f32; 3],
}

pub(super) fn joint_boxes(model: &Model) -> Vec<JointBox> {
    let mut boxes = vec![
        JointBox {
            lo: [f32::INFINITY; 3],
            hi: [f32::NEG_INFINITY; 3]
        };
        model.joints.len()
    ];
    for v in &model.vertices {
        for (j, weight) in v.joints.into_iter().zip(v.weights) {
            if weight <= 0. {
                continue;
            }
            let b = &mut boxes[j as usize];
            for k in 0..3 {
                b.lo[k] = b.lo[k].min(v.position[k]);
                b.hi[k] = b.hi[k].max(v.position[k]);
            }
        }
    }
    boxes
}

pub(super) fn coverage(boxes: &[JointBox], pose: &Pose, proj: Projection, [w, h]: [i32; 2]) -> [i32; 4] {
    let mut lo = [1.0_f32; 2];
    let mut hi = [-1.0_f32; 2];
    for (b, matrix) in boxes.iter().zip(&pose.matrices) {
        if !b.lo[0].is_finite() {
            continue;
        }
        for i in 0..8 {
            let [x, y, z] = std::array::from_fn(|k| if i & (1 << k) == 0 { b.lo[k] } else { b.hi[k] });
            let c = proj.clip(Vec3::from_arr(
                matrix.map(|r| x * r[0] + y * r[1] + z * r[2] + r[3]),
            ));
            if c[3] <= NEAR || !c[3].is_finite() {
                return [0, 0, w, h];
            }
            for k in 0..2 {
                let v = c[k] / c[3];
                lo[k] = lo[k].min(v);
                hi[k] = hi[k].max(v);
            }
        }
    }
    let bound =
        |v: f32, size: i32, pad: f32| ((v + 1.) * 0.5 * size as f32 + pad).clamp(0., size as f32) as i32;
    [
        bound(lo[0], w, -3.),
        bound(lo[1], h, -3.),
        bound(hi[0], w, 4.),
        bound(hi[1], h, 4.),
    ]
}

struct Level {
    error: f32,
    /// Every vertex this list uses stands before this place.
    vertices: i32,
    /// Layer, byte offset and count of each run in the index buffer.
    ranges: Vec<(Layer, i32, i32)>,
    /// The same triangles by cell. The atlas keeps those of a cell together.
    cells: Vec<(u16, i32, i32)>,
}

impl Level {
    /// Runs of triangles of the wanted cells, neighbors joined.
    fn only(&self, wanted: &[bool]) -> Vec<(i32, i32)> {
        let mut runs: Vec<(i32, i32)> = Vec::new();
        for &(cell, offset, count) in self.cells.iter().filter(|r| wanted[r.0 as usize]) {
            match runs.last_mut() {
                Some(last) if last.0 + last.1 * 4 == offset => last.1 += count,
                _ => runs.push((offset, count)),
            }
        }
        runs
    }
}

/// Floats kept per vertex by the skin pass: position, normal, contact shade, missing joints.
const POSED: i32 = 8;

#[cfg(windows)]
type DeviceJob = Box<dyn FnOnce() + Send>;
#[cfg(windows)]
static DEVICE: std::sync::OnceLock<cpu::Latest<DeviceJob, ()>> = std::sync::OnceLock::new();

/// OpenGL that draws with the processor, by its own name.
#[cfg(any(windows, test))]
pub(super) fn software(renderer: &str) -> bool {
    let name = renderer.to_ascii_lowercase();
    ["llvmpipe", "softpipe", "swiftshader", "gdi generic", "basic render"].iter().any(|part| name.contains(part))
}

/// Whether a graphics card paints the body in the frame of this context. Missing where nobody asked.
#[cfg(windows)]
const CARD: &str = "anatomy.card";

/// Called for every egui context that shows a body, with the context of its window current.
#[cfg(windows)]
pub(crate) fn device_started(ctx: &egui::Context, gl: &glow::Context) {
    // SAFETY: only asks for a name. The context is current.
    let card = !software(&unsafe { gl.get_parameter_string(glow::RENDERER) });
    if card { use_card(ctx); } else { ctx.data_mut(|d| d.insert_temp(egui::Id::new(CARD), false)); }
}

#[cfg(windows)]
pub(super) fn use_card(ctx: &egui::Context) {
    DEVICE.get_or_init(|| cpu::Latest::with_setup(offscreen::enter_driver, |job: DeviceJob| job()));
    ctx.data_mut(|d| d.insert_temp(egui::Id::new(CARD), true));
}

#[cfg(windows)]
pub(super) fn on_card(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(egui::Id::new(CARD))).unwrap_or(false)
        && DEVICE.get().is_some_and(|device| !device.stopped())
}

/// The way to the first direct picture. The worker opens an empty context, the window links it to its own,
/// the worker builds everything in it.
#[cfg(windows)]
#[derive(Default)]
pub(super) enum Join {
    #[default]
    Open,
    Linking(offscreen::Connection),
    Building,
    /// The driver refused. The other painter goes on alone and this asks again after a while.
    Refused(Instant),
}

/// So long full pictures bridge to a card that may come, and so long a refusal stands before the next try.
#[cfg(windows)]
pub(super) const WAIT: Duration = Duration::from_secs(10);

#[cfg(windows)]
impl Join {
    /// The card may come any moment. After a refusal or a long wait the other painter works as without a card.
    pub fn expected(renderer: &Renderer, ctx: &egui::Context) -> bool {
        on_card(ctx) && !matches!(*lock(&renderer.join), Self::Refused(_))
            && lock(&renderer.asked).is_none_or(|at| at.elapsed() < WAIT)
    }

    /// Every pass until the direct picture is there. Never waits for the worker.
    pub fn go_on(renderer: &Arc<Renderer>, ctx: &egui::Context, frame: &Frame, view: View, rect: Rect) {
        if !on_card(ctx) || !rect.is_positive() || lock(&renderer.gpu).is_some() { return; }
        lock(&renderer.asked).get_or_insert_with(Instant::now);
        match &mut *lock(&renderer.join) {
            Self::Building => return,
            Self::Refused(at) if at.elapsed() < WAIT => return,
            join @ Self::Refused(_) => {
                if let Self::Refused(at) = *join { *lock(&renderer.asked) = Some(at); }
                *join = Self::Open;
            }
            Self::Open | Self::Linking(_) => {}
        }
        let r = renderer.clone();
        let frame = frame.clone();
        let wake = ctx.clone();
        ctx.layer_painter(egui::LayerId::background()).add(egui::PaintCallback {
            rect,
            callback: Arc::new(eframe::egui_glow::CallbackFn::new(move |info, painter| {
                let mut join = lock(&r.join);
                match &*join {
                    Self::Linking(link) => {
                        // The worker left before the link when another body took its turn. Ask again.
                        match link.poll() {
                            Some(true) => *join = Self::Building,
                            Some(false) => { *join = Self::Open; wake.request_repaint(); }
                            None => {}
                        }
                        return;
                    }
                    Self::Building | Self::Refused(_) => return,
                    Self::Open => {}
                }
                let vp = info.viewport_in_pixels();
                let size = [vp.width_px, vp.height_px].map(|n| n.max(1) as usize);
                let Some((link, share)) = offscreen::current(wake.clone()) else { return };
                let (model, weak, wake) = (r.model.clone(), Arc::downgrade(&r), wake.clone());
                let owner = painter.gl().as_ref() as *const _ as usize;
                let projection = Projection::new(&view, rect);
                let frame = frame.clone();
                let job = move || {
                    if weak.strong_count() == 0 { return; }
                    // SAFETY: `prepare` makes its own context current on this thread and draws only there.
                    let made = unsafe { Gpu::prepare(share, owner, &model, frame, projection, size) };
                    match (weak.upgrade(), made) {
                        (Some(renderer), Ok(gpu)) => *lock(&renderer.gpu) = Some(gpu),
                        (None, Ok(gpu)) => retire(gpu),
                        // Nobody looked at this body for a while. It asks again when it is back.
                        (Some(renderer), Err(error)) if error == offscreen::LEFT => *lock(&renderer.join) = Self::Open,
                        (Some(renderer), Err(error)) => {
                            eprintln!("Anatomy preparation: {error}");
                            *lock(&renderer.join) = Self::Refused(Instant::now());
                        }
                        (None, Err(_)) => {}
                    }
                    wake.request_repaint();
                };
                if DEVICE.get().is_some_and(|device| device.offer(Box::new(job))) { *join = Self::Linking(link); }
            })),
        });
    }
}

pub(super) struct Gpu {
    /// Samples a pixel while the body moves: 8 or 4, or 2 for the boundary filter. 0 leaves it to the other painter.
    motion_samples: u8,
    /// What the driver gave at first, the last step down from it, and whether the body stood in the last pass.
    #[cfg(windows)]
    given: u8,
    #[cfg(windows)]
    stepped: Option<Instant>,
    #[cfg(windows)]
    rested: bool,
    /// The card's own clock for moving pictures, whether its answer is under way, and what the answers say.
    clock: Option<glow::Query>,
    timing: bool,
    pace: budget::Pace,
    /// The last picture was drawn anew.
    fresh: bool,
    pub(super) presented: Option<u8>,
    shared: bool,
    needs_bind: bool,
    stage: Stage,
    boxes: Vec<JointBox>,
    refine: Option<Instant>,
    owner: usize,
    /// Moves the vertices once per pose into `posed`.
    skin: glow::Program,
    /// Drawing programs: all joints seen, and with joints missing.
    draw: [glow::Program; 2],
    /// The same with own light and slanted lines. Made on the first picture that needs them.
    signal: Option<Result<[glow::Program; 2], ()>>,
    /// The palette in use has such a cell.
    signals: bool,
    /// Cells of the solid X-ray pass in that palette: bones and structures shown alone.
    alone: Vec<bool>,
    composite: glow::Program,
    skin_vao: glow::VertexArray,
    draw_vao: glow::VertexArray,
    buffers: [glow::Buffer; 3],
    posed: glow::Buffer,
    /// The full triangle list first, then lighter ones.
    levels: Vec<Level>,
    /// Vertices already moved to the current pose. They stand in the order of `levels`, coarse first.
    moved: i32,
    pose: glow::Texture,
    palette: glow::Texture,
    targets: Vec<([i32; 2], Target)>,
    last_pose: Option<Arc<Pose>>,
    gaps: bool,
    last_paint: Option<(Arc<[Paint]>, [bool; 4], bool, Mode)>,
}

unsafe fn attributes(gl: &glow::Context, first: u32, counts: &[i32]) {
    let stride = counts.iter().sum::<i32>() * 4;
    let mut start = 0;
    for (i, &count) in counts.iter().enumerate() {
        let slot = first + i as u32;
        gl.enable_vertex_attrib_array(slot);
        gl.vertex_attrib_pointer_f32(slot, count, glow::FLOAT, false, stride, start);
        start += count * 4;
    }
}

/// The vertex array of the skin pass over the vertices at rest. `fill` uploads them, before the layout.
unsafe fn skin_layout(gl: &glow::Context, array: glow::VertexArray, rest: glow::Buffer, fill: impl FnOnce()) {
    gl.bind_vertex_array(Some(array));
    gl.bind_buffer(glow::ARRAY_BUFFER, Some(rest));
    fill();
    attributes(gl, 0, &[3, 3, 1, 4, 4]);
}

/// The vertex array of the drawing: the moved vertices, how each one looks, and the triangle lists.
/// The index buffer stays bound.
unsafe fn draw_layout(
    gl: &glow::Context, array: glow::VertexArray, [posed, look, index]: [glow::Buffer; 3],
    fill_posed: impl FnOnce(), fill_look: impl FnOnce(),
) {
    gl.bind_vertex_array(Some(array));
    gl.bind_buffer(glow::ARRAY_BUFFER, Some(posed));
    fill_posed();
    attributes(gl, 0, &[3, 3, 2]);
    gl.bind_buffer(glow::ARRAY_BUFFER, Some(look));
    fill_look();
    attributes(gl, 3, &[4, 2]);
    gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(index));
}

impl Gpu {
    pub(super) fn rest_samples(&self) -> u8 {
        samples(self.motion_samples.max(4))
    }

    #[cfg(windows)]
    unsafe fn prepare(share: offscreen::Share, owner: usize, model: &Model, mut frame: Frame,
        projection: Projection, size: [usize; 2]) -> Result<Self, String> {
        let device = offscreen::Context::sharing(size, Some(share))?;
        let gl = &device.gl;
        let mut gpu = Self::new(gl, model, Stage::Complete)?;
        gpu.motion_samples = 8;
        // The driver finishes its programs with the first drawings. Keep them off the window's thread.
        frame.layer_visible = [true; 4];
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(size[0] as f32, size[1] as f32));
        for mode in [Mode::Solid, Mode::Xray] {
            frame.mode = mode;
            let info = PaintCallbackInfo { viewport: rect, clip_rect: rect,
                pixels_per_point: 1., screen_size_px: size.map(|n| n as u32) };
            gpu.paint(gl, model, &frame, projection, info, false, None);
        }
        gl.finish();
        let Some(given) = gpu.presented.filter(|_| gl.get_error() == glow::NO_ERROR) else {
            gpu.destroy(gl);
            return Err("No body picture from this driver".into());
        };
        (gpu.motion_samples, gpu.given) = (given, given);
        // Programs, buffers, textures and renderbuffers belong to the share group.
        // VAOs and FBO names are local and die with the preparation context.
        gpu.owner = owner;
        gpu.shared = true;
        gpu.needs_bind = true;
        let target = &mut gpu.targets[0].1;
        target.picture = None;
        if let Some(fbo) = target.multi.as_mut().and_then(|m| m.fbo.take()) { gl.delete_framebuffer(fbo); }
        Ok(gpu)
    }

    #[cfg(windows)]
    pub fn ready_for(&self, moving: bool) -> bool {
        // Rest needs real samples. With the filter alone the other painter shows it.
        self.shared && (self.motion_samples >= 4 || (moving && self.motion_samples == 2))
    }

    /// The last paint gave no body, for lack of memory for example. The other painter has to take over.
    #[cfg(windows)]
    pub unsafe fn failed(&self, gl: &glow::Context, frame: &Frame) -> bool {
        let failed = self.shared && self.presented.is_none() && self.can_draw(frame);
        if failed { gl.get_error(); } // Of this picture, not of the next one.
        failed
    }

    /// The card keeps its part of the moving picture.
    #[cfg(windows)]
    pub fn moves(&self) -> bool { self.motion_samples > 0 }

    /// Every pass, whoever paints. What the clock said before a rest proves nothing for the next motion.
    /// A standing window may not paint for long, so the first moving pass after a rest looks again.
    #[cfg(windows)]
    pub fn rest(&mut self, moving: bool) {
        let rested = std::mem::replace(&mut self.rested, !moving);
        if moving && !rested { return; }
        self.pace = Default::default();
        // Another program may have kept the card busy. A card that is slow itself steps down again.
        if self.stepped.is_some_and(|at| at.elapsed() >= budget::AGAIN) {
            (self.motion_samples, self.stepped) = (self.given, None);
        }
    }

    /// Before a moving picture. The card times one after the other, itself. True when it times this one.
    pub unsafe fn start_clock(&mut self, gl: &glow::Context) -> bool {
        let Some(query) = self.clock else { return false };
        if self.timing {
            if gl.get_query_parameter_u32(query, glow::QUERY_RESULT_AVAILABLE) == 0 { return false; }
            self.timing = false;
            let ms = f64::from(gl.get_query_parameter_u32(query, glow::QUERY_RESULT)) / 1e6;
            self.answered(ms);
        }
        gl.begin_query(glow::TIME_ELAPSED, query);
        true
    }

    fn answered(&mut self, ms: f64) {
        if !self.pace.too_slow(ms) { return; }
        self.motion_samples = match self.motion_samples { 8 => 4, 4 => 2, _ => 0 };
        #[cfg(windows)]
        { self.stepped = Some(Instant::now()); }
    }

    pub unsafe fn stop_clock(&mut self, gl: &glow::Context) {
        gl.end_query(glow::TIME_ELAPSED);
        self.timing = self.fresh;
    }

    unsafe fn bind_shared(&mut self, gl: &glow::Context) -> Result<(), String> {
        let [rest, look, index] = self.buffers;
        let skin = gl.create_vertex_array()?;
        let draw = gl.create_vertex_array()?;
        let fbo = gl.create_framebuffer()?;
        // The buffers were filled in the context that prepared them.
        skin_layout(gl, skin, rest, || ());
        draw_layout(gl, draw, [self.posed, look, index], || (), || ());
        let target = &mut self.targets[0].1;
        let previous = gl.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING);
        gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(fbo));
        for (i, &color) in std::iter::once(&target.color).chain(&target.soft).enumerate() {
            gl.framebuffer_texture_2d(
                glow::DRAW_FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0 + i as u32,
                glow::TEXTURE_2D,
                Some(color),
                0,
            );
        }
        gl.framebuffer_renderbuffer(
            glow::DRAW_FRAMEBUFFER,
            glow::DEPTH_ATTACHMENT,
            glow::RENDERBUFFER,
            Some(target.depth),
        );
        target.attach_samples(gl);
        gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, previous);
        target.fbo = fbo;
        self.skin_vao = skin;
        self.draw_vao = draw;
        if gl.version().major >= 4 || gl.supported_extensions().contains("GL_ARB_timer_query") {
            self.clock = gl.create_query().ok();
        }
        self.needs_bind = false;
        Ok(())
    }

    pub unsafe fn new(gl: &glow::Context, model: &Model, stage: Stage) -> Result<Self, String> {
        let active = gl.get_parameter_i32(glow::ACTIVE_TEXTURE);
        gl.active_texture(glow::TEXTURE0);
        let skin = program(
            gl,
            include_str!("skin.vert"),
            "#version 150\nvoid main(){}",
            &["position", "normal", "part", "joints", "weights"],
            &["s_position", "s_normal", "s_near_missing"],
        )?;
        // A program that fails takes the others with it. The next try makes all of them again.
        let draw = draw_programs(gl, stage == Stage::Flat, false).inspect_err(|_| gl.delete_program(skin))?;
        let composite = program(gl, COMPOSITE_VERTEX, COMPOSITE_FRAGMENT, &[], &[])
            .inspect_err(|_| [skin, draw[0], draw[1]].into_iter().for_each(|p| gl.delete_program(p)))?;
        let [rest, look, index, posed] =
            [gl.create_buffer()?, gl.create_buffer()?, gl.create_buffer()?, gl.create_buffer()?];
        let lists: Vec<(f32, &[u32])> = std::iter::once((0., &model.indices[..]))
            .chain(model.lighter.iter().map(|list| (list.error, &list.indices[..])))
            .collect();
        // Vertices of the coarsest list come first. A small pane then moves only those.
        let mut slot = vec![u32::MAX; model.vertices.len()];
        let mut order = Vec::with_capacity(model.vertices.len());
        let mut levels = Vec::new();
        for (error, list) in lists.iter().rev() {
            for &i in *list {
                if slot[i as usize] == u32::MAX {
                    slot[i as usize] = order.len() as u32;
                    order.push(&model.vertices[i as usize]);
                }
            }
            levels.push(Level { error: *error, vertices: order.len() as i32, ranges: Vec::new(), cells: Vec::new() });
        }
        levels.reverse();

        let skin_vao = gl.create_vertex_array()?;
        let mut data: Vec<f32> = Vec::with_capacity(order.len() * 15);
        for v in &order {
            data.extend(v.position);
            data.extend(v.normal);
            data.push(v.part as f32);
            data.extend(v.joints.map(|i| i as f32));
            data.extend(v.weights);
        }
        let fill = |data: &[f32]| gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes(data), glow::STATIC_DRAW);
        skin_layout(gl, skin_vao, rest, || fill(&data));

        let draw_vao = gl.create_vertex_array()?;
        data.clear();
        for v in &order {
            data.extend([v.open, v.seam, v.firm, v.structure as f32, look::line_at(v.position), v.level]);
        }
        let room = order.len() as i32 * POSED * 4;
        draw_layout(gl, draw_vao, [posed, look, index],
            || gl.buffer_data_size(glow::ARRAY_BUFFER, room, glow::DYNAMIC_COPY), || fill(&data));
        let mut indices: Vec<u32> = Vec::with_capacity(lists.iter().map(|(_, list)| list.len()).sum());
        for (level, (_, list)) in levels.iter_mut().zip(&lists) {
            for tri in list.chunks_exact(3) {
                let cell = model.vertices[tri[0] as usize].structure as usize;
                let layer = model.structures[model.cells[cell].unwrap()].layer;
                if let Some(last) = level.cells.last_mut().filter(|r| r.0 as usize == cell) {
                    last.2 += 3;
                } else {
                    level.cells.push((cell as u16, (indices.len() * 4) as i32, 3));
                }
                if let Some(last) = level.ranges.last_mut().filter(|r| r.0 == layer) {
                    last.2 += 3;
                } else {
                    level.ranges.push((layer, (indices.len() * 4) as i32, 3));
                }
                indices.extend(tri.iter().map(|&i| slot[i as usize]));
            }
        }
        gl.buffer_data_u8_slice(glow::ELEMENT_ARRAY_BUFFER, bytes(&indices), glow::STATIC_DRAW);
        let pose = texture(gl)?;
        gl.tex_image_2d(glow::TEXTURE_2D, 0, glow::RGBA32F as i32, 4,
            model.joints.len() as i32, 0, glow::RGBA, glow::FLOAT, None);
        let palette = texture(gl)?;
        gl.tex_image_2d(glow::TEXTURE_2D, 0, glow::RGBA32F as i32, 2,
            model.cells.len() as i32, 0, glow::RGBA, glow::FLOAT, None);
        gl.active_texture(active as u32);
        Ok(Self {
            shared: false,
            motion_samples: 2,
            #[cfg(windows)]
            given: 2,
            #[cfg(windows)]
            stepped: None,
            #[cfg(windows)]
            rested: false,
            clock: None,
            timing: false,
            pace: Default::default(),
            fresh: false,
            presented: None,
            needs_bind: false,
            stage,
            boxes: joint_boxes(model),
            refine: None,
            owner: gl as *const _ as usize,
            skin,
            draw,
            signal: None,
            signals: false,
            alone: Vec::new(),
            composite,
            skin_vao,
            draw_vao,
            buffers: [rest, look, index],
            posed,
            levels,
            moved: 0,
            pose,
            palette,
            targets: Vec::new(),
            last_pose: None,
            gaps: false,
            last_paint: None,
        })
    }

    /// Hands over a new pose. `move_vertices` then moves as many vertices as a pane needs.
    unsafe fn set_pose(&mut self, gl: &glow::Context, model: &Model, pose: &Arc<Pose>) {
        let rows: Vec<f32> = pose
            .matrices
            .iter()
            .zip(&pose.visible)
            .flat_map(|(m, v)| {
                [m[0], m[1], m[2], [if *v { 1. } else { 0. }, 0., 0., 0.]]
                    .into_iter()
                    .flatten()
            })
            .collect();
        gl.active_texture(glow::TEXTURE0);
        gl.bind_texture(glow::TEXTURE_2D, Some(self.pose));
        gl.tex_sub_image_2d(glow::TEXTURE_2D, 0, 0, 0, 4, model.joints.len() as i32, glow::RGBA,
            glow::FLOAT, glow::PixelUnpackData::Slice(bytes(&rows)));
        let (mut from, mut to) = (Vec::with_capacity(36), Vec::with_capacity(36));
        for c in look::capsules(model, pose) {
            from.extend([c.start.x, c.start.y, c.start.z, c.radius]);
            to.extend([c.end.x, c.end.y, c.end.z, c.part as f32]);
        }
        gl.use_program(Some(self.skin));
        let u = |name| gl.get_uniform_location(self.skin, name);
        gl.uniform_1_i32(u("pose_tex").as_ref(), 0);
        gl.uniform_1_i32(u("capsule_count").as_ref(), (from.len() / 4) as i32);
        if !from.is_empty() {
            gl.uniform_4_f32_slice(u("capsule_from[0]").as_ref(), &from);
            gl.uniform_4_f32_slice(u("capsule_to[0]").as_ref(), &to);
        }
        // GPU commands on the same context consume the preceding pose in order.
        // Reuse the worker's allocation rather than replacing storage during motion.
        self.moved = 0;
        self.gaps = pose.visible.iter().any(|v| !v);
        self.last_pose = Some(pose.clone());
    }

    /// Moves the vertices up to `count` once per pose and keeps them for all panes.
    unsafe fn move_vertices(&mut self, gl: &glow::Context, count: i32) {
        if count <= self.moved {
            return;
        }
        gl.use_program(Some(self.skin));
        gl.active_texture(glow::TEXTURE0);
        gl.bind_texture(glow::TEXTURE_2D, Some(self.pose));
        gl.bind_vertex_array(Some(self.skin_vao));
        gl.bind_buffer(glow::ARRAY_BUFFER, None);
        let bytes = POSED * 4;
        gl.bind_buffer_range(glow::TRANSFORM_FEEDBACK_BUFFER, 0, Some(self.posed),
            self.moved * bytes, (count - self.moved) * bytes);
        gl.enable(glow::RASTERIZER_DISCARD);
        gl.begin_transform_feedback(glow::POINTS);
        gl.draw_arrays(glow::POINTS, self.moved, count - self.moved);
        gl.end_transform_feedback();
        gl.disable(glow::RASTERIZER_DISCARD);
        gl.bind_buffer_base(glow::TRANSFORM_FEEDBACK_BUFFER, 0, None);
        self.moved = count;
    }

    /// False once this device failed to build the program for EMG Colors and the body needs it. The ordinary
    /// program would read the three strengths of the back muscle as a color. The processor paints instead.
    pub fn can_draw(&self, frame: &Frame) -> bool {
        self.signal != Some(Err(())) || !frame.signals()
    }

    /// Builds the program for EMG Colors when a body needs it for the first time.
    unsafe fn prepare_signals(&mut self, gl: &glow::Context, frame: &Frame) -> bool {
        if self.signal.is_none() && self.stage != Stage::Flat && frame.signals() {
            self.signal = Some(draw_programs(gl, false, true)
                .map_err(|error| eprintln!("Anatomy signal shader: {error}")));
        }
        self.can_draw(frame)
    }

    fn programs(&self) -> [glow::Program; 2] {
        match self.signal {
            Some(Ok(signal)) if self.signals => signal,
            _ => self.draw,
        }
    }

    #[cfg(test)]
    pub fn fail_signals(&mut self) { self.signal = Some(Err(())); }

    pub fn refine_after(&self) -> Option<Duration> {
        self.refine
            .map(|deadline| deadline.saturating_duration_since(Instant::now()))
    }

    // Preserve the full list when still. Bound the error even for motion close-ups.
    fn level(&self, model: &Model, pose: &Pose, projection: &Projection, height: i32, detail: u8) -> usize {
        if detail == 0 {
            return 0;
        }
        let mut pixel = projection.pixel_height / height as f32;
        if !projection.orthographic {
            let near = (0..model.joints.len())
                .filter_map(|j| look::joint(model, pose, j))
                .map(|p| (projection.eye - p).dot(projection.axes[2]))
                .fold(f32::INFINITY, f32::min);
            // Flesh reaches up to 0.2 m past the joints.
            pixel *= if near.is_finite() {
                (near - 0.2).max(0.)
            } else {
                0.
            };
        }
        let stray = if detail == 2 { 3. } else { 1. };
        self.levels
            .iter()
            .rposition(|level| level.error <= stray * pixel)
            .unwrap_or(0)
    }

    pub fn belongs_to(&self, gl: &glow::Context) -> bool {
        self.owner == gl as *const _ as usize
    }

    pub unsafe fn paint(
        &mut self,
        gl: &glow::Context,
        model: &Model,
        frame: &Frame,
        projection: Projection,
        info: PaintCallbackInfo,
        multisample: bool,
        mut timing: Option<&mut Timing>,
    ) {
        self.presented = None;
        self.fresh = false;
        let viewport = info.viewport_in_pixels();
        let clip = info.clip_rect_in_pixels();
        let size = [viewport.width_px, viewport.height_px];
        if size.iter().any(|&v| v <= 0) || model.joints.is_empty() || model.cells.is_empty() {
            return;
        }
        let target_start = timing.as_ref().map(|_| Instant::now());
        if self.shared {
            if !self.belongs_to(gl) {
                return;
            }
            if self.needs_bind && self.bind_shared(gl).is_err() {
                return;
            }
            // Missing after a target that failed. Then a new one is made below.
            if let Some(first) = self.targets.first_mut() { first.0 = [viewport.left_px, viewport.from_bottom_px]; }
        }
        // Nothing of the device has changed yet. Rather no body in this one picture than a wrong color.
        if !self.prepare_signals(gl, frame) { return; }
        let outside = Outside::read(gl);
        gl.disable(glow::FRAMEBUFFER_SRGB);
        gl.active_texture(glow::TEXTURE0);
        let origin = [viewport.left_px, viewport.from_bottom_px];
        let mut target = if let Some(i) = self.targets.iter().position(|(p, _)| *p == origin) {
            self.targets.remove(i).1
        } else if self.targets.len() == 4 {
            self.targets.remove(0).1
        } else {
            match Target::new(gl) {
                Ok(target) => target,
                Err(error) => {
                    eprintln!("Anatomy framebuffer: {error}");
                    outside.restore_srgb(gl);
                    return;
                }
            }
        };
        self.refine = None;
        let now = Instant::now();
        let target_allocated = target.size != size;
        let previous = target
            .picture
            .as_ref()
            .filter(|p| !target_allocated && p.same_style(frame));
        let moving = previous.is_some_and(|p| p.moving(frame, projection));
        if previous.is_none() || (!moving && previous.is_some_and(|p| !Arc::ptr_eq(&p.paint, &frame.paint))) {
            target.motion.active = None;
        }
        let detail = if self.shared || PROBE_SAMPLES.load(Ordering::Relaxed) != 0 {
            0
        } else {
            target.motion.detail(now, moving)
        };
        if detail > 0 {
            self.refine = target.motion.active.map(|a| a.1);
        }
        let inner = if detail == 2 {
            size.map(|v| (v + 1) / 2)
        } else {
            size
        };
        if !target.bind(gl, size) {
            outside.restore(gl);
            target.destroy(gl);
            return;
        }
        let requested = if inner == size && self.stage == Stage::Complete {
            if multisample { self.rest_samples() } else { samples(self.motion_samples.max(2)) }
        } else {
            1
        };
        let count = target.sampling(gl, requested);
        let smooth = count == 2;
        let ms = if count >= 4 { target.multi.as_ref().and_then(|m| m.fbo) } else { None };
        let reused = target.picture.as_ref().is_some_and(|p| !moving && p.same_style(frame)
            && p.detail == detail && p.samples == count && Arc::ptr_eq(&p.paint, &frame.paint));
        if let (Some(timing), Some(start)) = (timing.as_deref_mut(), target_start) {
            timing.reused = reused;
            timing.detail = detail;
            timing.target_allocated = target_allocated;
            timing.target_ms = ms_since(start);
        }
        let mut draw_start = timing.as_ref().map(|_| Instant::now());
        if !reused {
            let upload_start = draw_start;
            // All panes showing the same frame share one upload. Arc identity is safe because
            // the retained Arc keeps the data immutable until the next upload.
            if !self
                .last_pose
                .as_ref()
                .is_some_and(|p| Arc::ptr_eq(p, &frame.pose))
            {
                self.set_pose(gl, model, &frame.pose);
                if let Some(timing) = timing.as_deref_mut() {
                    timing.pose_uploaded = true;
                }
            }
            if !self.last_paint.as_ref().is_some_and(|(p, l, lower, mode)| {
                Arc::ptr_eq(p, &frame.paint)
                    && *l == frame.layer_visible
                    && *lower == frame.lower_only
                    && *mode == frame.mode
            }) {
                let palette: Vec<f32> = (0..model.cells.len())
                    .flat_map(|cell| {
                        if let Some(s) = frame.surface(model, cell as u16) {
                            let (color, finish) = muscle::texel(&s);
                            [
                                color,
                                [s.layer as u8 as f32, if s.solid { 1. } else { 0. }, 1., finish],
                            ]
                            .into_iter()
                            .flatten()
                        } else {
                            [[0.; 4]; 2].into_iter().flatten()
                        }
                    })
                    .collect();
                self.signals = palette.chunks_exact(8).any(|cell| cell[7] != 0.);
                // The same test as in draw.vert.
                self.alone = palette.chunks_exact(8)
                    .map(|cell| cell[6] >= 0.5 && (cell[5] > 0.5 || cell[4] as i32 == Layer::Bones as i32)).collect();
                gl.active_texture(glow::TEXTURE1);
                gl.bind_texture(glow::TEXTURE_2D, Some(self.palette));
                gl.tex_sub_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    0,
                    0,
                    2,
                    model.cells.len() as i32,
                    glow::RGBA,
                    glow::FLOAT,
                    glow::PixelUnpackData::Slice(bytes(&palette)),
                );
                if let Some(timing) = timing.as_deref_mut() {
                    timing.palette_uploaded = true;
                }
                self.last_paint = Some((
                    frame.paint.clone(),
                    frame.layer_visible,
                    frame.lower_only,
                    frame.mode,
                ));
            }
            let level = self.level(model, &frame.pose, &projection, size[1], detail);
            self.move_vertices(gl, self.levels[level].vertices);
            if let (Some(timing), Some(start)) = (timing.as_deref_mut(), upload_start) {
                timing.level = level;
                timing.upload_ms = ms_since(start);
            }
            draw_start = timing.as_ref().map(|_| Instant::now());
            gl.disable(glow::SCISSOR_TEST);
            let restore_ms = ms.is_some() && !gl.is_enabled(glow::MULTISAMPLE);
            if restore_ms { gl.enable(glow::MULTISAMPLE); }
            if ms.is_some() {
                gl.bind_framebuffer(glow::FRAMEBUFFER,ms);
                gl.clear_color(0., 0., 0., 0.);
                gl.clear(glow::COLOR_BUFFER_BIT);
            }
            gl.depth_mask(true);
            gl.clear_depth_f32(1.);
            gl.clear(glow::DEPTH_BUFFER_BIT);
            gl.bind_vertex_array(Some(self.draw_vao));
            let draw = self.programs()[self.gaps as usize];
            let mut opaque_layers = frame.layer_visible;
            if frame.mode == Mode::Xray {
                opaque_layers = [false; 4];
                opaque_layers[Layer::Bones as usize] = frame.layer_visible[Layer::Bones as usize];
                for (s, p) in model.structures.iter().zip(frame.paint.iter()) {
                    if p.visible && (p.selected || p.rgba[3] < 1.) && frame.layer_visible[s.layer as usize] {
                        opaque_layers[s.layer as usize] = true;
                    }
                }
            }
            let bounds = coverage(&self.boxes, &frame.pose, projection, size);
            let mut mask = 0;
            for (index, pass) in passes(frame.mode).enumerate() {
                if self.stage == Stage::SkinOnly {
                    break;
                }
                let active = match pass.layer {
                    Some(layer) => {
                        let mut active = [false; 4];
                        active[layer as usize] = frame.layer_visible[layer as usize];
                        active
                    }
                    None => opaque_layers,
                };
                if !active.iter().any(|v| *v) {
                    continue;
                }
                if ms.is_none() {
                    if target.layer(gl, index).is_err() {
                        outside.restore(gl);
                        target.destroy(gl);
                        return;
                    }
                    mask |= 1 << index;
                }
                gl.viewport(0, 0, inner[0], inner[1]);
                gl.disable(glow::SCISSOR_TEST);
                gl.disable(glow::BLEND);
                gl.disable(glow::CULL_FACE);
                gl.enable(glow::DEPTH_TEST);
                gl.depth_func(glow::LESS);
                if ms.is_none() {
                    gl.clear_color(0., 0., 0., 0.);
                    gl.clear(glow::COLOR_BUFFER_BIT);
                }
                gl.use_program(Some(draw));
                gl.active_texture(glow::TEXTURE1);
                gl.bind_texture(glow::TEXTURE_2D, Some(self.palette));
                let u = |name| gl.get_uniform_location(draw, name);
                gl.uniform_1_i32(u("palette_tex").as_ref(), 1);
                gl.uniform_4_f32_slice(u("camera[0]").as_ref(), &projection.rows.concat());
                let axes = projection.axes.map(|v| [v.x, v.y, v.z]).concat();
                gl.uniform_3_f32_slice(u("camera_axes[0]").as_ref(), &axes);
                let eye = projection.eye;
                gl.uniform_3_f32(u("eye").as_ref(), eye.x, eye.y, eye.z);
                gl.uniform_1_f32(u("pixel").as_ref(), projection.pixel_height / inner[1] as f32);
                gl.uniform_1_i32(u("ortho").as_ref(), projection.orthographic as i32);
                gl.uniform_1_i32(u("tag_cells").as_ref(), smooth as i32);
                gl.uniform_1_i32(u("xray").as_ref(), pass.xray as i32);
                gl.uniform_1_i32(u("layer_pass").as_ref(), pass.layer.map_or(-1, |l| l as i32));
                if self.stage == Stage::VertexOnly {
                    gl.enable(glow::RASTERIZER_DISCARD);
                }
                // The solid pass of X-ray shows bones and a few structures. Send no triangle of the others.
                let runs = if pass.xray && pass.layer.is_none() {
                    self.levels[level].only(&self.alone)
                } else {
                    self.levels[level].ranges.iter().filter(|r| active[r.0 as usize]).map(|r| (r.1, r.2)).collect()
                };
                let mut draw_layer = || {
                    for &(offset, count) in &runs {
                        if self.stage == Stage::TargetsOnly { break; }
                        gl.draw_elements(glow::TRIANGLES, count, glow::UNSIGNED_INT, offset);
                        if let Some(timing) = timing.as_deref_mut() { timing.draw_calls += 1; }
                    }
                };
                if ms.is_some() && pass.layer.is_some() {
                    // Keep only samples nearer than all previous layers. Consume
                    // the stencil on the first equal-depth winner, even on ties.
                    gl.enable(glow::STENCIL_TEST);
                    gl.stencil_mask(0xff);
                    gl.clear_stencil(0);
                    gl.clear(glow::STENCIL_BUFFER_BIT);
                    gl.stencil_func(glow::ALWAYS, 1, 0xff);
                    gl.stencil_op(glow::KEEP, glow::KEEP, glow::REPLACE);
                    gl.color_mask(false, false, false, false);
                    draw_layer();
                    gl.color_mask(true, true, true, true);
                    gl.depth_func(glow::EQUAL);
                    gl.stencil_func(glow::EQUAL, 1, 0xff);
                    gl.stencil_op(glow::KEEP, glow::KEEP, glow::ZERO);
                    gl.enable(glow::BLEND);
                    gl.blend_equation(glow::FUNC_ADD);
                    gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
                    draw_layer();
                    gl.disable(glow::STENCIL_TEST);
                    gl.disable(glow::BLEND);
                } else {
                    draw_layer();
                }
                if self.stage == Stage::VertexOnly { gl.disable(glow::RASTERIZER_DISCARD); }
            }
            if restore_ms { gl.disable(glow::MULTISAMPLE); }
            if ms.is_some() {
                // Resolve the combined premultiplied colors once.
                gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(target.fbo));
                gl.draw_buffer(glow::COLOR_ATTACHMENT0);
                let [x, y, right, top] = bounds;
                if right > x && top > y {
                    gl.blit_framebuffer(x, y, right, top, x, y, right, top,
                        glow::COLOR_BUFFER_BIT, glow::NEAREST);
                }
                if gl.get_error() != glow::NO_ERROR {
                    target.limit = 1;
                    target.picture = None;
                    outside.restore(gl);
                    self.targets.push((origin, target));
                    // Retry this frame without multisampling. Never cache stale color.
                    return self.paint(gl, model, frame, projection, info, multisample, timing);
                }
                mask = 1;
            }
            target.picture = Some(Picture {
                pose: frame.pose.clone(),
                paint: frame.paint.clone(),
                projection,
                layers: frame.layer_visible,
                lower: frame.lower_only,
                mode: frame.mode,
                detail,
                samples: count,
                level,
                passes: mask,
                bounds,
            });
        }
        let picture = target.picture.as_ref().unwrap();
        if let Some(t) = timing.as_deref_mut() {
            t.level = picture.level;
        }
        let [x0, y0, x1, y1] = picture.bounds;
        let x = (origin[0] + x0).max(clip.left_px);
        let y = (origin[1] + y0).max(clip.from_bottom_px);
        let w = (origin[0] + x1).min(clip.left_px + clip.width_px) - x;
        let h = (origin[1] + y1).min(clip.from_bottom_px + clip.height_px) - y;
        if w > 0 && h > 0 && self.stage != Stage::NoBlend {
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, outside.draw);
            gl.viewport(viewport.left_px, viewport.from_bottom_px, size[0], size[1]);
            gl.scissor(x, y, w, h);
            gl.bind_vertex_array(Some(self.draw_vao));
            gl.enable(glow::SCISSOR_TEST);
            gl.disable(glow::DEPTH_TEST);
            gl.enable(glow::BLEND);
            gl.blend_equation(glow::FUNC_ADD);
            gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
            gl.use_program(Some(self.composite));
            gl.active_texture(glow::TEXTURE0);
            let [sx, sy] = size.map(|v| 1. / v as f32);
            let [u, v] = [inner[0] as f32 * sx, inner[1] as f32 * sy];
            gl.uniform_4_f32(
                gl.get_uniform_location(self.composite, "extent").as_ref(),
                u,
                v,
                u - sx * 0.5,
                v - sy * 0.5,
            );
            gl.uniform_1_i32(gl.get_uniform_location(self.composite, "image_tex").as_ref(), 0);
            let edge_mode = gl.get_uniform_location(self.composite, "edge_mode");
            for (i, &color) in std::iter::once(&target.color).chain(&target.soft).enumerate() {
                if picture.passes & (1 << i) == 0 {
                    continue;
                }
                gl.bind_texture(glow::TEXTURE_2D, Some(color));
                gl.uniform_1_i32(edge_mode.as_ref(), if !smooth { 0 } else if i == 0 { 1 } else { 2 });
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
                if let Some(timing) = timing.as_deref_mut() {
                    timing.draw_calls += 1;
                }
            }
        }
        outside.restore(gl);
        if PROBE_SAMPLES.load(Ordering::Relaxed) != 0 {
            probe::SERVED.store(count, Ordering::Relaxed);
            probe::paired::FRESH.store(!reused, Ordering::Relaxed);
            probe::paired::ISSUED.store(w > 0 && h > 0, Ordering::Relaxed);
        }
        self.presented = Some(count);
        self.fresh = !reused;
        if !reused && detail == 0 {
            target.motion.record(now.elapsed());
        }
        self.targets.push((origin, target));
        if let (Some(timing), Some(start)) = (timing, draw_start) {
            timing.draw_ms = ms_since(start);
        }
    }

    pub unsafe fn destroy(self, gl: &glow::Context) {
        for (_, target) in self.targets {
            if self.needs_bind {
                if let Some(m) = target.multi { m.destroy(gl); }
                for t in target.soft {
                    gl.delete_texture(t);
                }
                gl.delete_texture(target.color);
                gl.delete_renderbuffer(target.depth);
            } else {
                target.destroy(gl);
            }
        }
        gl.delete_texture(self.pose);
        gl.delete_texture(self.palette);
        for buffer in self.buffers.into_iter().chain([self.posed]) {
            gl.delete_buffer(buffer);
        }
        if !self.needs_bind {
            gl.delete_vertex_array(self.skin_vao);
            gl.delete_vertex_array(self.draw_vao);
        }
        gl.delete_program(self.skin);
        for program in self.draw.into_iter().chain(self.signal.and_then(Result::ok).into_iter().flatten()) {
            gl.delete_program(program);
        }
        gl.delete_program(self.composite);
        if let Some(query) = self.clock { gl.delete_query(query); }
    }
}
