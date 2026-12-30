//! Private replay context. The window owns the registered texture until shutdown.
use eframe::{
    egui::{self, vec2, Rect, Vec2},
    egui_glow,
    glow::{self, HasContext},
};
use std::sync::Arc;

fn frame(ctx: &egui::Context, raw: egui::RawInput, mut draw: impl FnMut(&egui::Context)) -> egui::FullOutput {
    ctx.run(raw, |c| {
        draw(c);
        crate::anatomy::retire_gpu(c);
    })
}

#[test]
fn replay_refreshes_scene_every_frame() {
    let ctx = egui::Context::default();
    for color in [egui::Color32::RED, egui::Color32::GREEN] {
        let out = frame(&ctx, Default::default(), |c| {
            c.debug_painter().circle_filled(egui::pos2(20.,20.), 5., color);
        });
        assert!(out.shapes.iter().any(|s| matches!(&s.shape,egui::Shape::Circle(c) if c.fill==color)));
    }
}

/// The player draws the body in its private context. The card has to be known there.
#[cfg(windows)]
#[test]
fn the_private_context_is_asked_for_a_card() {
    let mut window = crate::anatomy::offscreen::Context::new([64, 64]).unwrap();
    let outer = egui::Context::default();
    let mut picture = Picture::new(&outer, window.gl.clone(), |t| window.painter.register_native_texture(t)).unwrap();
    // The test machine draws with the processor, so the answer is no.
    let card = picture.ctx.data(|d| d.get_temp::<bool>(egui::Id::new("anatomy.card")));
    picture.destroy();
    assert_eq!(card, Some(false));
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
    logical: Vec2,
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
        // The player draws the body in this context, not in the one of the window.
        #[cfg(windows)]
        crate::anatomy::device_started(&ctx, &gl);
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
            logical: Vec2::ZERO,
        })
    }

    /// Draw one moment. `inner` is the window rectangle that the recording holds for it.
    pub fn paint(&mut self, inner: &serde_json::Value, draw: impl FnMut(&egui::Context)) -> Result<(), String> {
        let _state = State::save(&self.gl);
        let side = |i: usize, fallback: f64| inner[i].as_f64().filter(|v| *v > 0.).unwrap_or(fallback) as f32;
        let size = vec2(side(2, 1200.), side(3, 760.));
        self.logical = size;
        // Density and allocation depend only on the recorded window.
        let scale = 2.5_f32.min((4096. / size.max_elem()).max(1.));
        let mut raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
            time: Some(self.start.elapsed().as_secs_f64()),
            ..Default::default()
        };
        raw.viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .native_pixels_per_point = Some(scale / self.ctx.zoom_factor());
        let target = [size.x * scale, size.y * scale].map(|n| n.round() as u32);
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
            gl.disable(glow::SCISSOR_TEST);
            gl.clear_color(0., 0., 0., 1.);
            gl.clear(glow::COLOR_BUFFER_BIT);
        }
        let out = frame(&self.ctx, raw, draw);
        let shapes = self.ctx.tessellate(out.shapes, out.pixels_per_point);
        self.painter.paint_and_update_textures(
            target,
            out.pixels_per_point,
            &shapes,
            &out.textures_delta,
        );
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
