//! Native glow callback. Private layer textures and depth per pane.
//!
//! # Safety
//! What every `unsafe fn` here asks of its caller: the context of `gl` is current on this thread, and the
//! objects of `self` were made in it or in a context that shares its objects.
use super::*;
use crate::platform::bench_timing::ms_since;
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

pub(super) unsafe fn program(
    gl: &glow::Context,
    vertex: &str,
    fragment: &str,
    attrs: &[&str],
    kept: &[&str],
) -> Result<glow::Program, String> {
    let program = gl.create_program()?;
    for (kind, source) in [
        (glow::VERTEX_SHADER, vertex),
        (glow::FRAGMENT_SHADER, fragment),
    ] {
        let shader = gl.create_shader(kind)?;
        gl.shader_source(shader, source);
        gl.compile_shader(shader);
        if !gl.get_shader_compile_status(shader) {
            let error = gl.get_shader_info_log(shader);
            gl.delete_shader(shader);
            gl.delete_program(program);
            return Err(error);
        }
        gl.attach_shader(program, shader);
        gl.delete_shader(shader);
    }
    for (i, attr) in attrs.iter().enumerate() {
        gl.bind_attrib_location(program, i as u32, attr);
    }
    if !kept.is_empty() {
        gl.transform_feedback_varyings(program, kept, glow::INTERLEAVED_ATTRIBS);
    }
    gl.link_program(program);
    if !gl.get_program_link_status(program) {
        let error = gl.get_program_info_log(program);
        gl.delete_program(program);
        return Err(error);
    }
    Ok(program)
}

const COMPOSITE_VERTEX: &str = "#version 150\nout vec2 uv;\nvoid main(){vec2 p=vec2((gl_VertexID<<1)&2,gl_VertexID&2); uv=p; gl_Position=vec4(p*2.0-1.0,0,1);}";
const COMPOSITE_FRAGMENT: &str = "#version 150
uniform sampler2D image_tex;
uniform vec4 extent;
in vec2 uv;
out vec4 color;
void main(){ color=texture(image_tex,min(uv*extent.xy,extent.zw)); }";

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
            motion: Motion::default(),
            depth: gl.create_renderbuffer()?,
            size: [0; 2],
        })
    }
    pub unsafe fn bind(&mut self, gl: &glow::Context, size: [i32; 2]) -> bool {
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.fbo));
        if self.size != size {
            self.picture = None;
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
}

/// Floats kept per vertex by the skin pass: position, normal, contact shade, missing joints.
const POSED: i32 = 8;

/// The longest drawing that still goes into the window's own frame. The rest of the app takes
/// 2 to 4 ms on a lab computer, so even then a frame stays within 16 ms and the body never trails
/// the markers. A GTX 1050 takes 1 to 5 ms, slowest right after a rest.
pub(super) const SAME_FRAME_MS: f64 = 8.;

/// Time of one body picture from groups of equal drawings, None when it does not fit the frame.
/// The middle time of the slowest group counts. One disturbed sample proves nothing.
#[cfg(any(windows, test))]
pub(super) fn frame_cost(groups: &[Vec<f64>]) -> Option<f64> {
    let mut cost: f64 = 0.;
    for group in groups {
        let mut ms = group.clone();
        ms.sort_by(f64::total_cmp);
        cost = cost.max(*ms.get(ms.len() / 2).filter(|&&v| v > 0.)?);
    }
    (cost > 0. && cost <= SAME_FRAME_MS).then_some(cost)
}

/// A larger pane has more pixels to fill. Scale the measured time with the area.
pub(super) fn fits_size(cost: f64, measured: [i32; 2], size: [i32; 2]) -> bool {
    let area = |s: [i32; 2]| s[0] as f64 * s[1] as f64;
    size.iter().all(|&v| v > 0) && cost * (area(size) / area(measured).max(1.)).max(1.) <= SAME_FRAME_MS
}

#[cfg(windows)]
type DeviceJob = Box<dyn FnOnce() + Send>;
#[cfg(windows)]
static DEVICE: std::sync::OnceLock<cpu::Latest<DeviceJob, ()>> = std::sync::OnceLock::new();

#[cfg(windows)]
pub(crate) fn device_started() {
    DEVICE.get_or_init(|| cpu::Latest::with_setup(offscreen::enter_driver, |job: DeviceJob| job()));
}

#[cfg(windows)]
#[derive(Default)]
pub(super) struct Trial {
    timer: Option<glow::Query>,
    connection: Option<offscreen::Connection>,
    recording: bool,
    started: bool,
    /// A busy moment can hide a fast device. Try five times, a second apart, then three times more,
    /// further and further apart.
    tries: u8,
    last: Option<Instant>,
}

/// The wait before the next trial, None after the last one.
#[cfg(any(windows, test))]
pub(super) fn retry_after(tries: u8) -> Option<Duration> {
    Some(Duration::from_secs(match tries { 0..5 => 1, 5 => 10, 6 => 20, 7 => 40, _ => return None }))
}

#[cfg(windows)]
impl Trial {
    // The two callbacks bracket the ordinary UI. Read only an already available
    // result on a later frame. Software rendering can finish here without ever
    // creating another device context.
    pub fn measure(renderer: &Arc<Renderer>, ctx: &egui::Context, frame: &Frame, view: View, rect: Rect) {
        let Ok(mut t) = renderer.trial.try_lock() else { return };
        if !rect.is_positive() {
            return;
        }
        if t.started {
            let Some(wait) = retry_after(t.tries) else { return };
            if t.connection.is_some() || t.last.is_some_and(|at| at.elapsed() < wait)
                || !renderer.gpu.try_lock().is_ok_and(|gpu| gpu.is_none())
            {
                return;
            }
            t.started = false;
        }
        if t.last.is_none_or(|at| at.elapsed() >= Duration::from_secs(1)) {
            t.tries += 1;
            t.last = Some(Instant::now());
        }
        drop(t);
        let r = renderer.clone();
        let sample = frame.clone();
        let wake = ctx.clone();
        ctx.layer_painter(egui::LayerId::background())
            .add(egui::PaintCallback {
                rect,
                callback: Arc::new(eframe::egui_glow::CallbackFn::new(move |info, painter| {
                    let gl = painter.gl();
                    let Ok(mut t) = r.trial.try_lock() else {
                        return;
                    };
                    if t.started {
                        return;
                    }
                    if let Some(link) = &t.connection {
                        if link.poll() {
                            t.connection = None;
                            t.started = true;
                        }
                        return;
                    }
                    // SAFETY: the window paints with this context current. The query was made in it too.
                    unsafe {
                        if let Some(q) = t.timer {
                            if gl.get_query_parameter_u32(q, glow::QUERY_RESULT_AVAILABLE) == 0 {
                                return;
                            }
                            let ms = gl.get_query_parameter_u32(q, glow::QUERY_RESULT) as f64 / 1e6;
                            gl.delete_query(q);
                            t.timer = None;
                            t.started = true;
                            if frame_cost(&[vec![ms]]).is_none() {
                                return;
                            }
                            let Some((link, share)) = offscreen::current(wake.clone()) else {
                                return;
                            };
                            let vp = info.viewport_in_pixels();
                            let size = [vp.width_px as usize, vp.height_px as usize];
                            if size.contains(&0) {
                                return;
                            }
                            let frame = sample.clone();
                            let model = r.model.clone();
                            let owner = gl.as_ref() as *const _ as usize;
                            let weak = Arc::downgrade(&r);
                            let ctx = wake.clone();
                            t.connection = Some(link);
                            t.started = false;
                            let Some(device) = DEVICE.get() else {
                                t.connection = None;
                                t.started = true;
                                return;
                            };
                            device.offer(Box::new(move || {
                                if weak.strong_count() == 0 {
                                    return;
                                }
                                // Zoomed in, the body fills the pane.
                                let close = View { focal_px: view.focal_px * 3., ..view };
                                let views = [view, close].map(|v| Projection::new(&v, rect));
                                let result = Gpu::prepare(share, owner, &model, frame, views, size, weak);
                                if let Err(e) = result {
                                    eprintln!("Anatomy preparation: {e}");
                                }
                                ctx.request_repaint();
                            }));
                        } else if gl.version().major >= 4
                            || gl.supported_extensions().contains("GL_ARB_timer_query")
                        {
                            let Ok(q) = gl.create_query() else {
                                t.started = true;
                                return;
                            };
                            gl.begin_query(glow::TIME_ELAPSED, q);
                            t.timer = Some(q);
                            t.recording = true;
                        } else {
                            t.started = true;
                        }
                    }
                })),
            });
        let r = renderer.clone();
        ctx.debug_painter().add(egui::PaintCallback {
            rect,
            callback: Arc::new(eframe::egui_glow::CallbackFn::new(move |_, painter| {
                let mut t = r.trial.lock().unwrap();
                if std::mem::take(&mut t.recording) {
                    // SAFETY: same context and same picture as the query that began above.
                    unsafe {
                        painter.gl().end_query(glow::TIME_ELAPSED);
                    }
                }
            })),
        });
    }
}

pub(super) struct Gpu {
    shared: bool,
    /// Measured time of one picture and the pane size it was measured at.
    cost: (f64, [i32; 2]),
    needs_bind: bool,
    stage: Stage,
    boxes: Vec<JointBox>,
    refine: Option<Instant>,
    owner: usize,
    /// Moves the vertices once per pose into `posed`.
    skin: glow::Program,
    /// Drawing programs: all joints seen, and with joints missing.
    draw: [glow::Program; 2],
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
    attributes(gl, 3, &[4]);
    gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(index));
}

impl Gpu {
    #[cfg(windows)]
    unsafe fn prepare(
        share: offscreen::Share,
        owner: usize,
        model: &Model,
        mut frame: Frame,
        views: [Projection; 2],
        size: [usize; 2],
        weak: std::sync::Weak<Renderer>,
    ) -> Result<(), String> {
        let device = offscreen::Context::sharing(size, Some(share))?;
        let gl = &device.gl;
        let mut gpu = Self::new(gl, model, Stage::Complete)?;
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(size[0] as f32, size[1] as f32));
        let mut times = Vec::with_capacity(4);
        frame.layer_visible = [true; 4];
        for mode in [Mode::Solid, Mode::Xray] {
            frame.mode = mode;
            for (projection, i) in views.into_iter().flat_map(|v| (0..4).map(move |i| (v, i))) {
                if weak.strong_count() == 0 {
                    gpu.destroy(gl);
                    return Ok(());
                }
                frame.pose = Arc::new((*frame.pose).clone());
                // Exercise the full upload and draw without reusing a previous pane.
                if let Some((_, target)) = gpu.targets.first_mut() {
                    target.picture = None;
                    target.motion = Motion::default();
                }
                let info = PaintCallbackInfo {
                    viewport: rect,
                    clip_rect: rect,
                    pixels_per_point: 1.,
                    screen_size_px: size.map(|n| n as u32),
                };
                let start = Instant::now();
                gpu.paint(gl, model, &frame, projection, info, None);
                gl.finish();
                if i == 0 {
                    times.push(Vec::with_capacity(3));
                } else {
                    times.last_mut().unwrap().push(ms_since(start));
                }
            }
        }
        let error = gl.get_error();
        let cost = frame_cost(&times).filter(|_| {
            error == glow::NO_ERROR && gpu.targets.first().is_some_and(|(_, target)| target.soft.len() == 3)
        });
        if std::env::args_os().any(|arg| arg == "--anatomy-probe") {
            let answer = if cost.is_some() { "accepted" } else { "declined" };
            eprintln!("Anatomy preparation {answer}: GL {error}, ms {times:.2?}");
        }
        let Some(cost) = cost else {
            gpu.destroy(gl);
            return Ok(());
        };
        gpu.cost = (cost, size.map(|n| n as i32));
        let Some(renderer) = weak.upgrade() else {
            gpu.destroy(gl);
            return Ok(());
        };
        let Ok(mut slot) = renderer.gpu.try_lock() else {
            gpu.destroy(gl);
            return Ok(());
        };
        if slot.is_some() {
            gpu.destroy(gl);
            return Ok(());
        }
        // Programs, buffers, textures and renderbuffers belong to the share group.
        // VAOs and FBO names are local and die with the preparation context.
        gpu.owner = owner;
        gpu.shared = true;
        gpu.needs_bind = true;
        gpu.targets[0].1.picture = None;
        *slot = Some(gpu);
        Ok(())
    }

    pub fn prepared(&self, size: [i32; 2]) -> bool {
        self.shared && !self.targets.is_empty() && fits_size(self.cost.0, self.cost.1, size)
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
        gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, previous);
        target.fbo = fbo;
        self.skin_vao = skin;
        self.draw_vao = draw;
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
        let variant = |gaps: bool| {
            let define = |source: &str| {
                source.replacen("#version 150\n", if gaps { "#version 150\n#define GAPS\n" } else { "#version 150\n" }, 1)
            };
            let fragment = if stage == Stage::Flat {
                "#version 150\nout vec4 color; void main(){color=vec4(1.0);}"
            } else { include_str!("skin.frag") };
            program(gl, &define(include_str!("draw.vert")), &define(fragment),
                &["position", "normal", "near_missing", "look_cell"], &[])
        };
        let draw = [variant(false)?, variant(true)?];
        let composite = program(gl, COMPOSITE_VERTEX, COMPOSITE_FRAGMENT, &[], &[])?;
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
            levels.push(Level { error: *error, vertices: order.len() as i32, ranges: Vec::new() });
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
            data.extend([v.open, v.seam, v.firm, v.structure as f32]);
        }
        let room = order.len() as i32 * POSED * 4;
        draw_layout(gl, draw_vao, [posed, look, index],
            || gl.buffer_data_size(glow::ARRAY_BUFFER, room, glow::DYNAMIC_COPY), || fill(&data));
        let mut indices: Vec<u32> = Vec::with_capacity(lists.iter().map(|(_, list)| list.len()).sum());
        for (level, (_, list)) in levels.iter_mut().zip(&lists) {
            for tri in list.chunks_exact(3) {
                let cell = model.vertices[tri[0] as usize].structure as usize;
                let layer = model.structures[model.cells[cell].unwrap()].layer;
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
            cost: (0., [0; 2]),
            needs_bind: false,
            stage,
            boxes: joint_boxes(model),
            refine: None,
            owner: gl as *const _ as usize,
            skin,
            draw,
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
        mut timing: Option<&mut Timing>,
    ) {
        let viewport = info.viewport_in_pixels();
        let clip = info.clip_rect_in_pixels();
        let size = [viewport.width_px, viewport.height_px];
        if size.iter().any(|&v| v <= 0) || model.joints.is_empty() || model.cells.is_empty() {
            return;
        }
        let target_start = timing.as_ref().map(|_| Instant::now());
        if self.shared {
            if !self.prepared(size) || !self.belongs_to(gl) {
                return;
            }
            if self.needs_bind && self.bind_shared(gl).is_err() {
                return;
            }
            self.targets[0].0 = [viewport.left_px, viewport.from_bottom_px];
        }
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
        let detail = if self.shared {
            0
        } else {
            target.motion.detail(now, moving)
        };
        if detail > 0 {
            self.refine = target.motion.active.map(|a| a.1);
        }
        let reused =
            previous.is_some_and(|p| !moving && p.detail == detail && Arc::ptr_eq(&p.paint, &frame.paint));
        let inner = if detail == 2 {
            size.map(|v| (v + 1) / 2)
        } else {
            size
        };
        if !reused && !target.bind(gl, size) {
            outside.restore(gl);
            target.destroy(gl);
            return;
        }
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
                            [
                                s.color,
                                [s.layer as u8 as f32, if s.solid { 1. } else { 0. }, 1., 0.],
                            ]
                            .into_iter()
                            .flatten()
                        } else {
                            [[0.; 4]; 2].into_iter().flatten()
                        }
                    })
                    .collect();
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
            gl.depth_mask(true);
            gl.clear_depth_f32(1.);
            gl.clear(glow::DEPTH_BUFFER_BIT);
            gl.bind_vertex_array(Some(self.draw_vao));
            let draw = self.draw[self.gaps as usize];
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
                if target.layer(gl, index).is_err() {
                    outside.restore(gl);
                    target.destroy(gl);
                    return;
                }
                mask |= 1 << index;
                gl.viewport(0, 0, inner[0], inner[1]);
                gl.disable(glow::SCISSOR_TEST);
                gl.disable(glow::BLEND);
                gl.disable(glow::CULL_FACE);
                gl.enable(glow::DEPTH_TEST);
                gl.depth_func(glow::LESS);
                gl.clear_color(0., 0., 0., 0.);
                gl.clear(glow::COLOR_BUFFER_BIT);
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
                gl.uniform_1_i32(u("xray").as_ref(), pass.xray as i32);
                gl.uniform_1_i32(u("layer_pass").as_ref(), pass.layer.map_or(-1, |l| l as i32));
                if self.stage == Stage::VertexOnly {
                    gl.enable(glow::RASTERIZER_DISCARD);
                }
                for &(layer, offset, count) in &self.levels[level].ranges {
                    if self.stage == Stage::TargetsOnly {
                        break;
                    }
                    if active[layer as usize] {
                        gl.draw_elements(glow::TRIANGLES, count, glow::UNSIGNED_INT, offset);
                        if let Some(timing) = timing.as_deref_mut() {
                            timing.draw_calls += 1;
                        }
                    }
                }

                if self.stage == Stage::VertexOnly {
                    gl.disable(glow::RASTERIZER_DISCARD);
                }
            }
            target.picture = Some(Picture {
                pose: frame.pose.clone(),
                paint: frame.paint.clone(),
                projection,
                layers: frame.layer_visible,
                lower: frame.lower_only,
                mode: frame.mode,
                detail,
                level,
                passes: mask,
                bounds: coverage(&self.boxes, &frame.pose, projection, size),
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
            for (i, &color) in std::iter::once(&target.color).chain(&target.soft).enumerate() {
                if picture.passes & (1 << i) == 0 {
                    continue;
                }
                gl.bind_texture(glow::TEXTURE_2D, Some(color));
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
                if let Some(timing) = timing.as_deref_mut() {
                    timing.draw_calls += 1;
                }
            }
        }
        outside.restore(gl);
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
        for program in self.draw {
            gl.delete_program(program);
        }
        gl.delete_program(self.composite);
    }
}
