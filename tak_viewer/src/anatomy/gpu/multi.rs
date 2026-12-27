//! Scratch renderbuffers share a depth test across X-ray passes. Stencil
//! marks the winning samples for each veil before a single color resolve.
use super::*;

pub(super) struct Multi {
    pub(super) count: u8,
    pub(super) fbo: Option<glow::Framebuffer>,
    color: glow::Renderbuffer,
    depth: glow::Renderbuffer,
}

impl Multi {
    pub(super) unsafe fn create(gl: &glow::Context, [w, h]: [i32; 2], count: u8) -> Option<Self> {
        let color = gl.create_renderbuffer().ok()?;
        let Ok(depth) = gl.create_renderbuffer() else {
            gl.delete_renderbuffer(color);
            return None;
        };
        let mut result = Self {
            count,
            fbo: None,
            color,
            depth,
        };
        for (buffer, format) in [(color, glow::RGBA8), (depth, glow::DEPTH24_STENCIL8)] {
            gl.bind_renderbuffer(glow::RENDERBUFFER, Some(buffer));
            gl.renderbuffer_storage_multisample(glow::RENDERBUFFER, count as i32, format, w, h);
        }
        let complete = result.attach(gl);
        if gl.get_error() != glow::NO_ERROR || !complete {
            result.destroy(gl);
            return None;
        }
        Some(result)
    }

    // A framebuffer name belongs only to the context that created it.
    pub(super) unsafe fn attach(&mut self, gl: &glow::Context) -> bool {
        let Ok(fbo) = gl.create_framebuffer() else {
            return false;
        };
        self.fbo = Some(fbo);
        gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(fbo));
        for (which, buffer) in [
            (glow::COLOR_ATTACHMENT0, self.color),
            (glow::DEPTH_STENCIL_ATTACHMENT, self.depth),
        ] {
            gl.framebuffer_renderbuffer(glow::DRAW_FRAMEBUFFER, which, glow::RENDERBUFFER, Some(buffer));
        }
        gl.check_framebuffer_status(glow::DRAW_FRAMEBUFFER) == glow::FRAMEBUFFER_COMPLETE
            && gl.get_parameter_i32(glow::SAMPLES) == i32::from(self.count)
    }

    pub(super) unsafe fn destroy(self, gl: &glow::Context) {
        if let Some(fbo) = self.fbo {
            gl.delete_framebuffer(fbo);
        }
        gl.delete_renderbuffer(self.color);
        gl.delete_renderbuffer(self.depth);
    }
}

impl Target {
    pub(super) unsafe fn attach_samples(&mut self, gl: &glow::Context) {
        for slot in [&mut self.multi, &mut self.spare] {
            if let Some(mut m) = slot.take() {
                if m.attach(gl) {
                    *slot = Some(m);
                } else {
                    self.limit = self.limit.min(m.count - 1);
                    m.destroy(gl);
                }
            }
        }
    }

    pub(super) unsafe fn sampling(&mut self, gl: &glow::Context, requested: u8) -> u8 {
        if requested < 4 {
            return requested;
        }
        let count = if self.limit == 0 {
            self.limit = gl.get_parameter_i32(glow::MAX_SAMPLES).clamp(1, 8) as u8;
            self.limit
        } else {
            self.limit
        };
        if requested > count {
            return 2;
        }
        if self.multi.as_ref().is_some_and(|m| m.count == requested) {
            return requested;
        }
        // Never time framebuffer allocation when alternating four and eight samples.
        if self.spare.as_ref().is_some_and(|m| m.count == requested) {
            std::mem::swap(&mut self.multi, &mut self.spare);
            return requested;
        }
        let next = Multi::create(gl, self.size, requested);
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.fbo));
        if let Some(next) = next {
            if let Some(old) = self.multi.replace(next) {
                if let Some(stale) = self.spare.replace(old) { stale.destroy(gl); }
            }
            requested
        } else {
            self.limit = requested - 1;
            2
        }
    }
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn unsupported_sample_count_keeps_the_filter_target() {
    let ctx = offscreen::Context::new([32, 32]).unwrap();
    // SAFETY: a current context owns this test target for its entire lifetime.
    unsafe {
        let mut target = Target::new(&ctx.gl).unwrap();
        assert!(target.bind(&ctx.gl, [32, 32]));
        assert_eq!(target.sampling(&ctx.gl, 255), 2);
        assert!(target.multi.is_none());
        assert!(target.bind(&ctx.gl, [32, 32]));
        assert_eq!(
            ctx.gl.check_framebuffer_status(glow::FRAMEBUFFER),
            glow::FRAMEBUFFER_COMPLETE
        );
        target.destroy(&ctx.gl);
    }
}

#[test]
fn v1_resize_retries_sampling() {
    let ctx = offscreen::Context::new([32, 32]).unwrap();
    // SAFETY: the context stays current through cleanup.
    unsafe {
        let mut t = Target::new(&ctx.gl).unwrap();
        assert!(t.bind(&ctx.gl, [32, 32]));
        t.limit = 1;
        assert!(t.bind(&ctx.gl, [16, 16]));
        let count = t.sampling(&ctx.gl, 4);
        t.destroy(&ctx.gl);
        assert_eq!(count, 4);
    }
}

#[test]
fn v1_device_rejects_actual_sample_mismatch() {
    let ctx = offscreen::Context::new([32, 32]).unwrap();
    // SAFETY: both renderbuffers belong to this current context.
    unsafe {
        let gl = &ctx.gl;
        let mut m = Multi::create(gl, [32, 32], 4).unwrap();
        gl.delete_framebuffer(m.fbo.take().unwrap());
        m.count = 8; // Simulate a driver that supplied four when asked for eight.
        let accepted = m.attach(gl);
        m.destroy(gl);
        assert!(!accepted);
    }
}

#[test]
fn v1_device_failed_copy_repaints_before_caching() {
    let ctx = offscreen::Context::new([64, 64]).unwrap();
    let (renderer, mut frame) = super::super::tests::crossing();
    let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(64.,64.));
    let projection = Projection::new(&crate::model::camera::Camera::default().view(rect),rect);
    let info = || PaintCallbackInfo { viewport:rect, clip_rect:rect, pixels_per_point:1., screen_size_px:[64,64] };
    // SAFETY: replace only the private multisample framebuffer in this context.
    unsafe {
        let gl = &ctx.gl;
        let mut gpu = Gpu::new(gl, &renderer.model, Stage::Complete).unwrap();
        gpu.paint(gl,&renderer.model,&frame,projection,info(),true,None);
        let t = &mut gpu.targets[0].1;
        let m = t.multi.as_mut().unwrap();
        gl.delete_framebuffer(m.fbo.replace(gl.create_framebuffer().unwrap()).unwrap());
        Arc::make_mut(&mut frame.paint)[0].visible = false;
        gpu.paint(gl,&renderer.model,&frame,projection,info(),true,None);
        let picture = gpu.targets[0].1.picture.as_ref().unwrap();
        let fresh = picture.samples == 2 && Arc::ptr_eq(&picture.paint,&frame.paint);
        gpu.destroy(gl);
        assert!(fresh, "failed copy marked the old color current");
    }
}

#[test]
fn eight_sample_motion_is_also_an_exact_rest_picture() {
    let ctx = offscreen::Context::new([64,64]).unwrap();
    let (renderer, _) = super::super::tests::crossing();
    // SAFETY: create and release the program in the same private context.
    unsafe {
        let mut gpu = Gpu::new(&ctx.gl, &renderer.model, Stage::Complete).unwrap();
        gpu.motion_samples = [8, 2];
        assert_eq!(gpu.rest_samples(Mode::Solid), 8);
        assert_eq!(gpu.rest_samples(Mode::Xray), 4);
        gpu.plain_xray = true;
        let (_, mut frame) = super::super::tests::crossing();
        frame.mode = Mode::Xray;
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(64.,64.));
        let projection = Projection::new(&crate::model::camera::Camera::default().view(rect),rect);
        for (rest, expected) in [(false, 1), (true, 4)] {
            let info = PaintCallbackInfo { viewport: rect, clip_rect: rect, pixels_per_point: 1., screen_size_px: [64,64] };
            gpu.paint(&ctx.gl, &renderer.model, &frame, projection, info, rest, None);
            assert_eq!(gpu.presented, Some(expected));
        }
        gpu.destroy(&ctx.gl);
    }
}

#[test]
fn v1_settle_blends_only_the_identical_pose() {
    let ctx = offscreen::Context::new([64,64]).unwrap();
    let (renderer, frame) = super::super::tests::crossing();
    let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(64.,64.));
    let projection = Projection::new(&crate::model::camera::Camera::default().view(rect),rect);
    let info = || PaintCallbackInfo { viewport:rect, clip_rect:rect, pixels_per_point:1., screen_size_px:[64,64] };
    // SAFETY: the target and its context stay together throughout the test.
    unsafe {
        let gl = &ctx.gl;
        let mut gpu = Gpu::new(gl, &renderer.model, Stage::Complete).unwrap();
        gpu.paint(gl,&renderer.model,&frame,projection,info(),false,None);
        gpu.shared = true;
        gpu.cost = (1., [64,64]);
        gpu.paint(gl,&renderer.model,&frame,projection,info(),true,None);
        assert!(gpu.targets[0].1.picture.as_ref().unwrap().fade.is_some());
        let mut changed = frame.clone();
        changed.pose = Arc::new((*frame.pose).clone());
        gpu.paint(gl,&renderer.model,&changed,projection,info(),true,None);
        assert!(gpu.targets[0].1.picture.as_ref().unwrap().fade.is_none());
        assert_eq!(gl.get_error(),glow::NO_ERROR);
        gpu.destroy(gl);
    }
}
