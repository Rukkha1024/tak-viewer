//! Private replay context. The window owns the registered texture until shutdown.
use crate::model::action_studio::{Studio, View};
use eframe::{
    egui::{self, pos2, vec2, Rect, Vec2},
    egui_glow,
    glow::{self, HasContext},
};
use std::sync::Arc;

// A stationary camera still needs a new scene at every timestamp.
fn frame(ctx: &egui::Context, raw: egui::RawInput, still: bool, outer: &egui::Context,
         mut draw: impl FnMut(&egui::Context)) -> egui::FullOutput {
    if !still { outer.request_repaint(); }
    ctx.run(raw, |c| {
        draw(c);
        crate::anatomy::retire_gpu(c);
    })
}

#[test]
fn replay_stationary_camera_refreshes_scene() {
    let ctx = egui::Context::default();
    for (still, color) in [(false, egui::Color32::RED), (true, egui::Color32::GREEN)] {
        let out = frame(&ctx, Default::default(), still, &ctx, |c| {
            c.debug_painter().circle_filled(pos2(20.,20.), 5., color);
        });
        assert!(out.shapes.iter().any(|s| matches!(&s.shape,egui::Shape::Circle(c) if c.fill==color)));
    }
}

pub(super) struct Picture {
    pub ctx: egui::Context,
    gl: Arc<glow::Context>,
    painter: egui_glow::Painter,
    target: glow::Framebuffer,
    color: glow::Texture,
    texture: egui::TextureId,
    size: [u32; 2],
    start: std::time::Instant,
    last: Option<View>,
    pub studio: Studio,
    logical: Vec2,
    pub editor: bool,
    pub overview: bool,
    pub pad: Option<Rect>,
}

impl Picture {
    pub fn new(
        outer: &egui::Context,
        gl: Arc<glow::Context>,
        register: impl FnOnce(glow::Texture) -> egui::TextureId,
    ) -> Result<Self, String> {
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(true);
        let wake = outer.clone();
        ctx.set_request_repaint_callback(move |r| wake.request_repaint_after(r.delay));
        let _state = State::save(&gl);
        let mut painter =
            egui_glow::Painter::new(gl.clone(), "", None, false).map_err(|e| e.to_string())?;
        // SAFETY: created and painted on the window thread with its context current.
        let (target, color) = unsafe {
            let target = gl.create_framebuffer().inspect_err(|_| painter.destroy())?;
            let color = gl.create_texture().inspect_err(|_| {
                gl.delete_framebuffer(target);
                painter.destroy();
            })?;
            gl.bind_texture(glow::TEXTURE_2D, Some(color));
            for k in [glow::TEXTURE_MIN_FILTER, glow::TEXTURE_MAG_FILTER] {
                gl.tex_parameter_i32(glow::TEXTURE_2D, k, glow::LINEAR as i32);
            }
            for k in [glow::TEXTURE_WRAP_S, glow::TEXTURE_WRAP_T] {
                gl.tex_parameter_i32(glow::TEXTURE_2D, k, glow::CLAMP_TO_EDGE as i32);
            }
            (target, color)
        };
        Ok(Self {
            ctx,
            gl,
            painter,
            target,
            color,
            texture: register(color),
            size: [0; 2],
            start: std::time::Instant::now(),
            last: None,
            studio: Studio::new(vec![], 2000., [1.; 2]),
            logical: Vec2::ZERO,
            editor: false,
            overview: false,
            pad: None,
        })
    }

    pub fn view(&mut self, inner: &serde_json::Value, at: f64) -> View {
        let dim = |i: usize, fallback: f64| {
            inner[i].as_f64().filter(|v| *v > 0.).unwrap_or(fallback) as f32
        };
        let size = vec2(dim(2, 1200.), dim(3, 760.));
        if size != self.logical {
            self.logical = size;
            self.studio = Studio::new(vec![], 2000., [size.x as f64, size.y as f64]);
            self.studio.add_zoom(200.);
        }
        self.studio.zoom_at(at)
    }

    pub fn paint(
        &mut self,
        outer: &egui::Context,
        view: View,
        anatomy: bool,
        draw: impl FnMut(&egui::Context),
    ) -> Result<(), String> {
        let _state = State::save(&self.gl);
        let size = self.logical;
        let still = self.last == Some(view);
        self.last = Some(view);
        let scale = if still && !anatomy {
            view.scale as f32
        } else {
            1.
        };
        // Density and allocation depend only on the recorded window.
        let scale = if self.editor {
            2.5_f32.min((4096. / size.max_elem()).max(1.))
        } else { scale };
        let region = crop(size, view);
        let origin = if !self.editor && scale > 1. {
            region.min
        } else {
            egui::Pos2::ZERO
        };
        let mut raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
            time: Some(self.start.elapsed().as_secs_f64()),
            ..Default::default()
        };
        raw.viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .native_pixels_per_point = Some(scale / self.ctx.zoom_factor());
        let pixels = if self.editor { size * scale } else { size };
        let mut target = [pixels.x.round() as u32, pixels.y.round() as u32];
        // Reserve a narrow strip below the picture for the fixed-area pad.
        let small = (224. / pixels.x).min(124. / pixels.y).min(1.);
        let extra = (pixels.y * small).ceil() as u32;
        if self.editor {
            target[1] += extra;
            self.pad = Some(Rect {
                min: pos2(0., extra as f32 / target[1] as f32),
                max: pos2(small, 0.),
            });
        }
        let gl = &self.gl;
        // SAFETY: same context as new. State restores both framebuffer bindings on early return.
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.target));
            if target != self.size {
                let limit = gl.get_parameter_i32(glow::MAX_TEXTURE_SIZE) as u32;
                if target.iter().any(|n| *n == 0 || *n > limit) {
                    return Err("Recording size unsupported".into());
                }
                gl.bind_texture(glow::TEXTURE_2D, Some(self.color));
                let format = if gl.supported_extensions().iter().any(|s| s.contains("sRGB")) {
                    glow::SRGB8_ALPHA8
                } else {
                    glow::RGBA8
                };
                gl.tex_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    format as i32,
                    target[0] as i32,
                    target[1] as i32,
                    0,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    None,
                );
                gl.framebuffer_texture_2d(
                    glow::FRAMEBUFFER,
                    glow::COLOR_ATTACHMENT0,
                    glow::TEXTURE_2D,
                    Some(self.color),
                    0,
                );
                if gl.check_framebuffer_status(glow::FRAMEBUFFER) != glow::FRAMEBUFFER_COMPLETE {
                    return Err("Replay picture unavailable".into());
                }
                self.size = target;
            }
            gl.disable(glow::FRAMEBUFFER_SRGB);
            if self.editor {
                gl.enable(glow::SCISSOR_TEST);
                let min = region.min * scale;
                let max = region.max * scale;
                gl.scissor(min.x.floor() as i32 - 2, target[1] as i32 - max.y.ceil() as i32 - 2,
                    (max.x-min.x).ceil() as i32 + 5, (max.y-min.y).ceil() as i32 + 5);
            } else { gl.disable(glow::SCISSOR_TEST); }
            gl.clear_color(0., 0., 0., 1.);
            gl.clear(glow::COLOR_BUFFER_BIT);
            gl.disable(glow::SCISSOR_TEST);
        }
        let out = frame(&self.ctx, raw, still, outer, draw);
        let mut shapes = self.ctx.tessellate(out.shapes, out.pixels_per_point);
        if self.editor {
            let visible = region.expand(2. / scale).intersect(Rect::from_min_size(egui::Pos2::ZERO,size));
            let n = shapes.len();
            if self.overview {
                let offset = vec2(0., pixels.y.round()/scale);
                let map = |r: Rect| Rect::from_min_max(r.min * small + offset, r.max * small + offset);
                for i in 0..n {
                    let mut tile = shapes[i].clone();
                    tile.clip_rect = map(tile.clip_rect.intersect(Rect::from_min_size(egui::Pos2::ZERO,size)));
                    match &mut tile.primitive {
                        egui::epaint::Primitive::Mesh(m) => for v in &mut m.vertices { v.pos = v.pos * small + offset; },
                        egui::epaint::Primitive::Callback(c) => c.rect = map(c.rect),
                    }
                    shapes.push(tile);
                }
            }
            for s in &mut shapes[..n] { s.clip_rect = s.clip_rect.intersect(visible); }
            shapes.retain(|s| s.clip_rect.is_positive());
        }
        if !self.editor && scale > 1. {
            for s in &mut shapes {
                s.clip_rect = s.clip_rect.translate(-origin.to_vec2());
                match &mut s.primitive {
                    egui::epaint::Primitive::Mesh(m) => m.translate(-origin.to_vec2()),
                    egui::epaint::Primitive::Callback(c) => {
                        c.rect = c.rect.translate(-origin.to_vec2())
                    }
                }
            }
        }
        self.painter.paint_and_update_textures(
            target,
            out.pixels_per_point,
            &shapes,
            &out.textures_delta,
        );
        let uv = if scale > 1. {
            Rect::from_min_max(pos2(0., 0.), pos2(1., 1.))
        } else {
            Rect::from_min_max(
                (region.min.to_vec2() / size).to_pos2(),
                (region.max.to_vec2() / size).to_pos2(),
            )
        };
        if !self.editor { show(outer, size, self.texture, uv); }
        Ok(())
    }
    pub fn size(&self) -> [f64; 2] { [self.logical.x as f64, self.logical.y as f64] }
    pub fn id(&self) -> egui::TextureId { self.texture }
    pub fn destroy(&mut self) {
        self.painter.destroy();
        // SAFETY: called on exit before the native window releases GL.
        unsafe {
            self.gl.delete_framebuffer(self.target);
        }
    }
}

fn crop(size: Vec2, view: View) -> Rect {
    Rect::from_center_size(
        pos2(view.centre[0] as f32, view.centre[1] as f32),
        size / view.scale as f32,
    )
}

fn show(ctx: &egui::Context, size: Vec2, id: egui::TextureId, uv: Rect) {
    let area = ctx.available_rect();
    let rect = Rect::from_center_size(area.center(), size * (area.size() / size).min_elem());
    let flipped = Rect {
        min: pos2(uv.left(), 1. - uv.top()),
        max: pos2(uv.right(), 1. - uv.bottom()),
    };
    ctx.layer_painter(egui::LayerId::background())
        .with_clip_rect(area)
        .image(id, rect, flipped, egui::Color32::WHITE);
}

struct State {
    restore: Option<Box<dyn FnOnce()>>,
}
impl State {
    fn save(gl: &Arc<glow::Context>) -> Self {
        let g = gl.clone();
        // SAFETY: guard never escapes the current update on the GL thread.
        unsafe {
            let read = g.get_parameter_framebuffer(glow::READ_FRAMEBUFFER_BINDING);
            let draw = g.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING);
            let mut viewport = [0; 4];
            let mut clip = [0; 4];
            let mut clear = [0.; 4];
            g.get_parameter_i32_slice(glow::VIEWPORT, &mut viewport);
            g.get_parameter_i32_slice(glow::SCISSOR_BOX, &mut clip);
            g.get_parameter_f32_slice(glow::COLOR_CLEAR_VALUE, &mut clear);
            let flags = [
                glow::SCISSOR_TEST,
                glow::FRAMEBUFFER_SRGB,
                glow::BLEND,
                glow::DEPTH_TEST,
                glow::CULL_FACE,
            ]
            .map(|k| (k, g.is_enabled(k)));
            let [a, b, c, d, e, f] = [
                glow::BLEND_SRC_RGB,
                glow::BLEND_DST_RGB,
                glow::BLEND_SRC_ALPHA,
                glow::BLEND_DST_ALPHA,
                glow::BLEND_EQUATION_RGB,
                glow::BLEND_EQUATION_ALPHA,
            ]
            .map(|k| g.get_parameter_i32(k) as u32);
            let unit = g.get_parameter_i32(glow::ACTIVE_TEXTURE) as u32;
            g.active_texture(glow::TEXTURE0);
            let tex = g.get_parameter_texture(glow::TEXTURE_BINDING_2D);
            let vao = g.get_parameter_vertex_array(glow::VERTEX_ARRAY_BINDING);
            let program = g.get_parameter_program(glow::CURRENT_PROGRAM);
            let buffer = g.get_parameter_buffer(glow::ARRAY_BUFFER_BINDING);
            let rb = g.get_parameter_renderbuffer(glow::RENDERBUFFER_BINDING);
            let unpack = g.get_parameter_i32(glow::UNPACK_ALIGNMENT);
            let [r, green, blue, alpha] = g.get_parameter_bool_array::<4>(glow::COLOR_WRITEMASK);
            let depth = g.get_parameter_bool(glow::DEPTH_WRITEMASK);
            Self {
                restore: Some(Box::new(move || {
                    g.color_mask(r, green, blue, alpha);
                    g.depth_mask(depth);
                    g.bind_framebuffer(glow::READ_FRAMEBUFFER, read);
                    g.bind_framebuffer(glow::DRAW_FRAMEBUFFER, draw);
                    g.viewport(viewport[0], viewport[1], viewport[2], viewport[3]);
                    g.scissor(clip[0], clip[1], clip[2], clip[3]);
                    g.clear_color(clear[0], clear[1], clear[2], clear[3]);
                    g.blend_func_separate(a, b, c, d);
                    g.blend_equation_separate(e, f);
                    for (k, v) in flags {
                        if v {
                            g.enable(k);
                        } else {
                            g.disable(k);
                        }
                    }
                    g.active_texture(glow::TEXTURE0);
                    g.bind_texture(glow::TEXTURE_2D, tex);
                    g.active_texture(unit);
                    g.bind_vertex_array(vao);
                    g.use_program(program);
                    g.bind_buffer(glow::ARRAY_BUFFER, buffer);
                    g.bind_renderbuffer(glow::RENDERBUFFER, rb);
                    g.pixel_store_i32(glow::UNPACK_ALIGNMENT, unpack);
                })),
            }
        }
    }
}
impl Drop for State {
    fn drop(&mut self) {
        if let Some(f) = self.restore.take() {
            f();
        }
    }
}
