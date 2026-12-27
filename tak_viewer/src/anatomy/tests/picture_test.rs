//! Verify the inner and outer painters on one native context.
use super::*;
use eframe::{
    egui_glow,
    glow::{self, HasContext},
};

fn label(p: &egui::Painter, at: Pos2, text: &str) {
    p.text(
        at,
        egui::Align2::LEFT_TOP,
        text,
        egui::FontId::proportional(15.),
        Color32::WHITE,
    );
}

#[test]
fn replay_picture_proof() {
    let (renderer, frame) = crossing();
    let mut window = offscreen::Context::new([1000, 390]).unwrap();
    let gl = window.gl.clone();
    let inner = egui::Context::default();
    let outer = egui::Context::default();
    for ctx in [&inner, &outer] {
        crate::ui::theme::install_fonts(ctx);
    }
    let mut brush = egui_glow::Painter::new(gl.clone(), "", None, false).unwrap();
    let output = draw_with(&inner, &renderer, &frame, |p| {
        label(p, pos2(6., 4.), "안쪽");
        p.rect_filled(
            Rect::from_min_size(pos2(280., 6.), vec2(28., 12.)),
            0.,
            Color32::from_gray(128),
        );
    });
    // SAFETY: the test owns the current context and both targets on this thread.
    let mut target = unsafe { gpu::Target::new(&gl).unwrap() };
    let id = window.painter.register_native_texture(target.color);
    unsafe {
        assert!(target.bind(&gl, [640, 320]));
        // The outer painter samples sRGB textures and converts them back to gamma.
        gl.bind_texture(glow::TEXTURE_2D, Some(target.color));
        gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            glow::SRGB8_ALPHA8 as i32,
            640,
            320,
            0,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            None,
        );
        gl.disable(glow::FRAMEBUFFER_SRGB);
        gl.disable(glow::SCISSOR_TEST);
        gl.clear_color(0., 0., 0., 1.);
        gl.clear(glow::COLOR_BUFFER_BIT);
    }
    let shapes = inner.tessellate(output.shapes, output.pixels_per_point);
    brush.paint_and_update_textures([640, 320], 2., &shapes, &output.textures_delta);
    let raw = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000., 390.))),
        ..Default::default()
    };
    let out = outer.run(raw, |ctx| {
        let p = ctx.layer_painter(egui::LayerId::background());
        p.image(
            id,
            Rect::from_min_size(Pos2::ZERO, vec2(640., 320.)),
            Rect {
                min: pos2(0., 1.),
                max: pos2(1., 0.),
            },
            Color32::WHITE,
        );
        let clip = Rect::from_min_size(pos2(660., 0.), vec2(320., 320.));
        p.with_clip_rect(clip).image(
            id,
            Rect::from_min_size(pos2(20., -480.), vec2(2560., 1280.)),
            Rect {
                min: pos2(0., 1.),
                max: pos2(1., 0.),
            },
            Color32::WHITE,
        );
        label(&p, pos2(12., 338.), "바깥쪽   1×");
        label(&p, pos2(660., 338.), "오른쪽 절반   4×");
        p.rect_filled(
            Rect::from_min_size(pos2(560., 340.), vec2(56., 24.)),
            0.,
            Color32::from_gray(128),
        );
    });
    window.draw(&outer, out);
    let image = window.image();
    brush.destroy();
    // SAFETY: the outer painter owns color. Release only the other two handles.
    unsafe {
        gl.delete_framebuffer(target.fbo);
        gl.delete_renderbuffer(target.depth);
        renderer
            .gpu
            .lock()
            .unwrap()
            .take()
            .expect("direct model callback")
            .destroy(&gl);
    }
    if let Some(path) = std::env::args_os()
        .map(std::path::PathBuf::from)
        .find(|p| p.is_absolute() && p.ends_with("proof.png"))
    {
        let bytes: Vec<_> = image.pixels.iter().flat_map(|c| c.to_array()).collect();
        crate::pictures::capture::write_png(&path, image.size, png::ColorType::Rgba, &bytes)
            .unwrap();
    }
    let at = |x: usize, y: usize| image.pixels[y * 1000 + x];
    verify(&ColorImage {
        size: [640, 320],
        pixels: image
            .pixels
            .chunks_exact(1000)
            .take(320)
            .flat_map(|row| row[..640].iter().copied())
            .collect(),
    });
    assert_eq!(at(580, 24), Color32::from_gray(128));
    assert_eq!(at(580, 350), at(580, 24));
    assert_eq!(at(659, 160), Color32::BLACK);
    assert_eq!(at(660, 160), Color32::GREEN);
    assert_eq!(at(820, 240), at(200, 180));
    assert_eq!(at(980, 240), Color32::BLACK);
    assert!((10..65).any(|x| (8..40).any(|y| at(x, y).g() > 200)));
    assert!((12..55).any(|x| (338..360).any(|y| at(x, y).g() > 200)));
}
