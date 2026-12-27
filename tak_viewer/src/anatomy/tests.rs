use super::*;
use crate::model::camera::{Camera, Preset};
use eframe::egui::{pos2, vec2, Color32, RawInput};
use tak_core::anatomy::{Joint, Structure};

#[test]
fn anatomy_vertices_depend_on_matrices_and_rest_mesh() {
    let model = Model::bundled().unwrap();
    let mut pose = Pose::rest(&model);
    let draw = |pose: &Pose| model.vertices.iter().map(|v| skin(v, pose).unwrap().0).collect::<Vec<_>>();
    let before = draw(&pose);
    assert_eq!(before.len(), model.vertices.len());
    assert_eq!(before, draw(&pose));

    // Every layer responds to a matrix change, including connective and head surfaces.
    for matrix in &mut pose.matrices {
        matrix[0][3] += 0.25;
    }
    let translated = draw(&pose);
    for (a, b) in before.into_iter().zip(translated) {
        assert!((b.x - a.x - 0.25).abs() < 1e-5);
    }
}

#[test]
fn anatomy_panel_groups_search_sides_and_click_cycle() {
    let model = tak_core::anatomy::Model::bundled().unwrap();
    let catalog = super::panel::Catalog::new(&model);
    let left = model.structures.iter().position(|s| s.name == "Rectus femoris" && s.side == "left").unwrap();
    let leaf = catalog.leaf(left).unwrap();
    let group = catalog.parent(leaf).unwrap();
    let first = catalog.cycle(None, left).unwrap();
    assert_eq!(first.row, group);
    let second = catalog.cycle(Some(first), left).unwrap();
    assert_eq!(second.row, leaf);
    assert_eq!(catalog.cycle(Some(second), left), None);
    assert!(catalog.matches(leaf, "RECTUS"));
    assert!(!catalog.matches(leaf, "no-match-123"));
    assert_eq!(catalog.rows[leaf].sides[0].len(), 1);
    assert_eq!(catalog.rows[leaf].sides[1].len(), 1);
}

#[test]
fn anatomy_old_settings_and_preferences() {
    let old: crate::ui::scene::SceneOptions = ron::from_str("(sticks:false)").unwrap();
    assert!(!old.anatomy && !old.sticks);
    assert_eq!(old.anatomy_display.layers, [true; 4]);
    assert!(old.anatomy_display.gap_lines);
    let mut options = old;
    options.anatomy = true;
    options.anatomy_display.layers[2] = false;
    options.anatomy_display.xray = true;
    options.anatomy_display.joint_bars = true;
    options.anatomy_display.emg_colors = true;
    options.anatomy_display.gap_lines = false;
    let restored: crate::ui::scene::SceneOptions = ron::from_str(&ron::to_string(&options).unwrap()).unwrap();
    assert_eq!(options, restored);
    Arc::make_mut(&mut options.anatomy_display.hidden).insert(5);
    let saved = ron::to_string(&options).unwrap();
    assert_eq!(saved, ron::to_string(&restored).unwrap());
    let loaded: crate::ui::scene::SceneOptions = ron::from_str(&saved).unwrap();
    assert!(loaded.anatomy_display.hidden.is_empty());
    let old_pane: crate::ui::dock::Pane = ron::from_str("Labeling").unwrap();
    assert_eq!(old_pane, crate::ui::dock::Pane::Labeling);
    let pane: crate::ui::dock::Pane = ron::from_str("Anatomy").unwrap();
    assert_eq!(pane, crate::ui::dock::Pane::Anatomy);
}

#[test]
fn joint_selection_hides_soft_layers_and_tints_the_two_bones() {
    let model = Arc::new(tak_core::anatomy::Model::bundled().unwrap());
    let renderer = Renderer::new(model.clone());
    let original = Frame::new(&model, Arc::new(Pose::rest(&model)));
    let focus = super::panel::JointFocus { reference: "pelvis".into(), moving: "thigh_l".into() };
    let mut display = panel::Display::default();
    display.hide_ids(&renderer.catalog, "hip_bone_l,femur_l");
    let frame = panel::decorate(&renderer, &original, &display, None, Some(&focus));
    assert_eq!(frame.layer_visible, [false, true, false, false]);
    let index = |id: &str| model.structures.iter().position(|s| s.id == id).unwrap();
    assert_eq!(frame.paint[index("hip_bone_l")].rgba, [1., 212./255., 132./255., 1.]);
    let femur = index("femur_l");
    assert!(frame.paint[femur].visible && frame.paint[index("hip_bone_l")].visible);
    let restored = panel::decorate(&renderer, &original, &display, None, None);
    assert!(!restored.paint[femur].visible && !restored.paint[index("hip_bone_l")].visible);
    assert_eq!(frame.paint[femur].rgba, [216./255., 137./255., 50./255., 1.]);
    assert!(!frame.paint[index("lumbar_vertebrae")].selected, "pelvis focus must not tint the spine");
    assert_eq!(original.layer_visible, [true; 4]);
}

#[test]
fn anatomy_columns_keep_their_right_edge_at_every_indent() {
    for width in [228., 360.] {
        let rect = egui::Rect::from_min_size(pos2(1200., 200.), vec2(width, 20.));
        let columns = panel::side_columns(rect);
        assert_eq!(columns[1].right(), rect.right());
        assert_eq!(columns[0].right(), columns[1].left());
        assert_eq!(columns[0].width(), 36.);
        for depth in 0..3 {
            let (eye, caret, name) = panel::name_columns(rect, depth);
            assert_eq!(eye.left(), rect.left());
            assert_eq!(eye.width(), 20.);
            assert!(eye.right() <= caret.left() && caret.right() <= name.left());
            assert!(name.width() > 0.);
            assert_eq!(name.right(), columns[0].left());
        }
    }
}

#[test]
fn anatomy_selection_changes_only_requested_side_and_stretch_values_are_signed() {
    let model = Arc::new(tak_core::anatomy::Model::bundled().unwrap());
    let renderer = Renderer::new(model.clone());
    let original = Frame::new(&model, Arc::new(Pose::rest(&model)));
    let index = model.structures.iter().position(|s| s.name == "Rectus femoris" && s.side == "left").unwrap();
    let row = renderer.catalog.leaf(index).unwrap();
    let pick = super::panel::Pick { row, side: Some(0) };
    let frame = super::panel::decorate(&renderer, &original, &Default::default(), Some(pick), None);
    assert!(frame.paint[index].selected);
    assert!(renderer.catalog.rows[row].sides[1].iter().all(|&i| !frame.paint[i].selected));
    let mut values = vec![None; model.structures.len()];
    values[index] = Some(-3.5);
    let rows = renderer.catalog.values(&values);
    assert_eq!(rows[row], [Some(-3.5), None]);
    assert_eq!(rows[renderer.catalog.parent(row).unwrap()], [Some(-3.5), None]);
}

pub(super) fn crossing() -> (Arc<Renderer>, Frame) {
    let mut vertices = Vec::new();
    for (cell, slope) in [(0, 1.), (1, -1.)] {
        for [x, y, z] in [[-1., -0.7, 0.5], [1., -0.7, -0.5], [0., 1., 0.]] {
            vertices.push(Vertex {
                position: [x, y, z * slope],
                normal: [0.6, 1., 2.4],
                structure: cell,
                open: 1.,
                seam: 0.03,
                firm: 1.,
                part: 1,
                inner_thigh: [0.; 2],
                level: 0.,
                joints: [0; 4],
                weights: [1., 0., 0., 0.],
            });
        }
    }
    let structures = ["red", "blue"]
        .into_iter()
        .enumerate()
        .map(|(cell, id)| Structure {
            id: id.into(),
            name: id.into(),
            group: "test".into(),
            layer: Layer::Muscles,
            side: "midline".into(),
            cell: cell as u16,
            joints: vec![0],
            attachments: vec![],
            surface: vec![],
        })
        .collect();
    let model = Arc::new(Model {
        vertices,
        indices: vec![0, 1, 2, 3, 4, 5],
        lighter: Vec::new(),
        structures,
        joints: vec![Joint {
            name: "root".into(),
            parent: None,
            position: [0.; 3],
            helper: None,
        }],
        cells: vec![Some(0), Some(1)],
        lower_cells: vec![true, false],
        patch_deep: vec![vec![], vec![]],
        default_colors: [[150, 152, 158], [232, 226, 205], [196, 198, 202], [150, 152, 158]],
        shown_alone: 0.48,
        filler_cells: vec![false; 2],
        capsules: vec![],
        blades: vec![],
        head_fit_triangles: vec![],
    });
    let frame = Frame {
        pose: Arc::new(Pose::rest(&model)),
        paint: vec![
            Paint {
                rgba: [1., 0., 0., 1.],
                visible: true,
                selected: false,
                signal: Default::default(),
            },
            Paint {
                rgba: [0., 0., 1., 1.],
                visible: true,
                selected: false,
                signal: Default::default(),
            },
        ]
        .into(),
        mode: Mode::Solid,
        layer_visible: [true; 4],
        lower_only: false,
        row_values: Arc::from([]),
        direct_stretch: Arc::from([]),
    };
    (Renderer::new(model), frame)
}

fn camera(preset: Preset) -> Camera {
    Camera {
        pivot: v3(0., 0., 0.),
        distance: 3.,
        yaw: 0.,
        pitch: 0.,
        preset,
        ..Camera::default()
    }
}

pub(super) fn draw(
    ctx: &egui::Context,
    renderer: &Arc<Renderer>,
    frame: &Frame,
) -> egui::FullOutput {
    draw_with(ctx, renderer, frame, |_| {})
}

fn draw_with(ctx: &egui::Context, renderer: &Arc<Renderer>, frame: &Frame,
             extra: impl Fn(&egui::Painter)) -> egui::FullOutput {
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(320., 160.));
    let mut raw = RawInput {
        screen_rect: Some(rect),
        ..RawInput::default()
    };
    raw.viewports
        .entry(egui::ViewportId::ROOT)
        .or_default()
        .native_pixels_per_point = Some(2.);
    ctx.run(raw, |ctx| {
        let painter = ctx.layer_painter(egui::LayerId::background());
        for (i, preset) in [Preset::Perspective, Preset::Front].into_iter().enumerate() {
            let pane = Rect::from_min_size(pos2(i as f32 * 160., 0.), vec2(160., 160.));
            let view = camera(preset).view(pane);
            // Leave a five-point strip at the far edge, proving callback clipping.
            let painter = painter.with_clip_rect(pane.shrink(5.));
            renderer.paint(&painter, frame, &view, pane);
            painter.circle_filled(pane.center(), 6., Color32::GREEN);
            assert_eq!(
                renderer.pick(frame, &view, pane, pane.center() + vec2(-20., 10.)),
                Some("red")
            );
            assert_eq!(
                renderer.pick(frame, &view, pane, pane.center() + vec2(20., 10.)),
                Some("blue")
            );
            assert_eq!(renderer.pick(frame, &view, pane, pane.left_top()), None);
            let marker = crate::ui::scene::Projected {
                marker: 7,
                pos: pane.center(),
                depth: 100.,
                radius: 6.,
            };
            assert_eq!(crate::ui::scene::pick(&[marker], pane.center()), Some(7));
        }
        extra(&painter);
    })
}

#[cfg(all(test, any(windows, target_os = "macos")))]
mod picture_test;

pub(super) fn verify(image: &ColorImage) {
    assert_eq!(image.size, [640, 320]);
    for x in [0, 320] {
        let pixel = |a: usize, b: usize| image.pixels[b * 640 + x + a];
        let left = pixel(120, 180);
        let right = pixel(200, 180);
        assert!(left.r() > 125 && left.r() > left.b().saturating_add(100), "left {left:?}");
        assert!(right.b() > 125 && right.b() > right.r().saturating_add(100), "right {right:?}");
        assert!(pixel(160, 160).g() > 240);
        assert_eq!(pixel(4, 160), Color32::BLACK);
    }
}

#[test]
fn crossing_triangles_depth_clip_pick_headless_2x() {
    let (renderer, frame) = crossing();
    let ctx = egui::Context::default();
    use_cpu(&ctx);
    let output = draw(&ctx, &renderer, &frame);
    let mut textures = crate::pictures::soft_render::Textures::default();
    textures.set(&output.textures_delta);
    let primitives = ctx.tessellate(output.shapes, output.pixels_per_point);
    let image = crate::pictures::soft_render::paint(&primitives, &textures, [640, 320], 2., Color32::BLACK);
    verify(&image);
}

#[cfg(target_os = "macos")]
#[test]
fn crossing_triangles_depth_clip_pick_gl_2x() {
    let (renderer, frame) = crossing();
    let mut gl = offscreen::Context::new([640, 320]).expect("CGL test context");
    let ctx = egui::Context::default();
    let output = draw(&ctx, &renderer, &frame);
    gl.draw(&ctx, output);
    let image = gl.image();
    verify(&image);
    // A blue or red face on black must have a band of fractional coverage.
    let edge = image.pixels.iter().filter(|p| (6..100).contains(&p.r().max(p.b())) && p.g() < 6);
    assert!(edge.count() > 80);
    if let Some(gpu) = renderer.gpu.lock().unwrap().take() {
        unsafe {
            gpu.destroy(&gl.gl);
        }
    };
}

#[test]
fn a_crash_while_drawing_is_not_followed_by_a_second_one_from_the_dropped_body() {
    let (renderer, _) = crossing();
    // The drawing thread owns the last body: it is dropped while the crash is on its way out.
    let crash = std::thread::spawn(move || {
        let _drawing = renderer.gpu.lock();
        panic!("planted crash");
    });
    assert!(crash.join().is_err());
}

/// After a crash too, the graphics objects of a dropped body wait for the context that made them.
#[cfg(target_os = "macos")]
#[test]
fn a_body_dropped_after_a_crash_is_cleared_in_its_own_context() {
    use eframe::glow::{HasContext, NativeBuffer, NativeProgram, NativeTexture};
    let (renderer, frame) = crossing();
    let mut gl = offscreen::Context::new([640, 320]).expect("CGL test context");
    let objects = |gl: &offscreen::Context| (1..2000).filter_map(std::num::NonZeroU32::new).map(|n| unsafe {
        [gl.gl.is_program(NativeProgram(n)), gl.gl.is_buffer(NativeBuffer(n)), gl.gl.is_texture(NativeTexture(n))]
            .into_iter().filter(|&made| made).count()
    }).sum::<usize>();
    let ctx = egui::Context::default();
    // The first empty picture makes the font texture of the window itself.
    let empty = ctx.run(RawInput::default(), |ctx| { ctx.debug_painter().text(Pos2::ZERO, egui::Align2::LEFT_TOP, "a", egui::FontId::default(), Color32::WHITE); });
    gl.draw(&ctx, empty);
    let before = objects(&gl);
    let output = draw(&ctx, &renderer, &frame);
    gl.draw(&ctx, output);
    let drawn = objects(&gl);
    assert!(drawn > before);
    std::thread::scope(|s| {
        for lock in 0..3 {
            let renderer = &renderer;
            assert!(s.spawn(move || {
                let _gpu = (lock == 0).then(|| renderer.gpu.lock());
                let _repaint = (lock == 1).then(|| renderer.repaint.lock());
                let _retired = (lock == 2).then(|| RETIRED.lock());
                panic!("planted crash");
            }).join().is_err());
        }
    });
    assert!(renderer.gpu.is_poisoned() && renderer.repaint.is_poisoned() && RETIRED.is_poisoned());
    let own = |gl: &offscreen::Context| RETIRED.lock().unwrap_or_else(std::sync::PoisonError::into_inner).iter().filter(|gpu| gpu.belongs_to(&gl.gl)).count();
    assert!(!ctx.has_requested_repaint());
    // This thread has no context, so it may only hand the objects on and wake the window.
    std::thread::spawn(move || drop(renderer)).join().unwrap();
    assert!(ctx.has_requested_repaint());
    assert_eq!((own(&gl), objects(&gl)), (1, drawn));
    let output = ctx.run(RawInput::default(), retire_gpu);
    gl.draw(&ctx, output);
    assert_eq!((own(&gl), objects(&gl)), (0, before));
}

#[cfg(target_os = "macos")]
#[test]
fn anatomy_wider_rest_surface_is_drawn_and_picked_in_both_panes() {
    let (original, frame) = crossing();
    let mut model = (*original.model).clone();
    for vertex in &mut model.vertices {
        vertex.position[0] *= 1.6;
    }
    let renderer = Renderer::new(Arc::new(model));
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(320., 160.));
    let ctx = egui::Context::default();
    let mut pixels = Vec::new();
    let out = ctx.run(RawInput { screen_rect: Some(rect), ..Default::default() }, |ctx| {
        let painter = ctx.layer_painter(egui::LayerId::background());
        for x in [0., 160.] {
            let pane = Rect::from_min_size(pos2(x, 0.), vec2(160., 160.));
            let view = camera(Preset::Front).view(pane);
            let point = view.project(v3(-1.13, -0.63, 0.)).unwrap().0;
            assert_eq!(original.pick(&frame, &view, pane, point), None);
            assert_eq!(renderer.pick(&frame, &view, pane, point), Some("red"));
            renderer.paint(&painter.with_clip_rect(pane), &frame, &view, pane);
            pixels.push(point);
        }
    });
    let mut gl = offscreen::Context::new([320, 160]).expect("CGL test context");
    gl.draw(&ctx, out);
    let image = gl.image();
    for point in pixels {
        let pixel = image.pixels[point.y as usize * 320 + point.x as usize];
        assert!(pixel.r() > 125 && pixel.r() > pixel.b().saturating_add(100), "{pixel:?}");
    }
    if let Some(gpu) = renderer.gpu.lock().unwrap().take() {
        unsafe { gpu.destroy(&gl.gl); }
    };
}

#[test]
fn v1_no_tab_count_or_zero_delta_switch() {
    let (r, _) = crossing();
    let mut front = cpu::Front::new(r.model.clone());
    assert!(!front.use_native(false, true));
    assert!(!front.use_native(true, true)); // Held, no delta, device now ready.
    assert!(front.use_native(true, false));
    assert!(front.use_native(true, true));
    assert!(!front.use_native(false, true));
    assert!(!front.use_native(true, true));
}

#[test]
fn v1_relative_cost_rejects_even_below_eight_ms() {
    assert_eq!(gpu::budget::same_frame([3., 6., 6.]), 1);
    assert_eq!(gpu::budget::same_frame([3., 3.1, 3.2]), 4);
    assert_eq!(gpu::budget::same_frame([8., 8.1, 8.2]), 1);
    assert_eq!(gpu::budget::same_frame([10., 11., 12.]), 0);
}

#[test]
fn v1_worker_retries_after_panic() {
    let mut fail = true;
    let worker = cpu::Latest::start(move |n: usize, retry| {
        assert!(!std::mem::take(&mut fail), "injected helper failure");
        assert!(retry);
        n
    });
    while !worker.offer(42) { std::thread::yield_now(); }
    let start = std::time::Instant::now();
    while worker.take() != Some(42) {
        assert!(start.elapsed().as_secs() < 2, "lost pending picture");
        std::thread::yield_now();
    }
}

#[test]
fn full_resolution_sampling_has_no_window_size_rule() {
    assert_eq!(gpu::budget::same_frame([5., 5.5, 5.5]), 1);
    assert_eq!(gpu::budget::same_frame([5., 5.4, 5.5]), 2);
    assert_eq!(gpu::budget::same_frame([5., 5.4, f64::INFINITY]), 2);
}

#[test]
fn sloped_body_has_partial_coverage_and_preserves_center_picks() {
    let (renderer, frame) = crossing();
    let pane = Rect::from_min_size(Pos2::ZERO, vec2(160., 160.));
    let view = camera(Preset::Front).view(pane);
    let picture = renderer.image(&frame, &view, pane, [160, 160]);
    let mut inside = 0;
    let mut outside = 0;
    for (i, p) in picture.pixels.iter().enumerate() {
        if (1..255).contains(&p.a()) {
            assert!(p.r().max(p.g()).max(p.b()) <= p.a());
            let pos = pos2((i % 160) as f32 + 0.5, (i / 160) as f32 + 0.5);
            let hit = renderer.pick(&frame, &view, pane, pos);
            // A subpixel sliver can hit the center with less than half coverage.
            if let Some(part) = hit {
                inside += 1;
                assert_eq!(part, if pos.x < 80. { "red" } else { "blue" });
            } else {
                outside += 1;
            }
        }
    }
    assert!(inside > 40 && outside > 40, "{inside} inside, {outside} outside");
}

#[test]
fn eye_hides_front_pixels_and_pick_and_show_all_restores_exact_image() {
    let (mut renderer, original) = crossing();
    // Use the fixture’s distinct red and blue materials as the atlas defaults.
    Arc::get_mut(&mut renderer).unwrap().default_paint = original.paint.clone();
    let pane = Rect::from_min_size(Pos2::ZERO, vec2(160., 160.));
    let view = camera(Preset::Front).view(pane);
    let point = pane.center() + vec2(-20., 10.);
    let pixels = |frame: &Frame| renderer.image(frame, &view, pane, [160, 160]).pixels;
    let mut display = panel::Display::default();
    let reference = pixels(&original);
    assert_eq!(reference, pixels(&panel::decorate(&renderer, &original, &display, None, None)));
    display.hide_ids(&renderer.catalog, "red");
    let pick = renderer.catalog.structure_pick(0);
    let hidden = panel::decorate(&renderer, &original, &display, pick, None);
    assert!(hidden.surface(&renderer.model, 0).is_none());
    assert_eq!(renderer.pick(&hidden, &view, pane, point), Some("blue"));
    let pixel = pixels(&hidden)[90 * 160 + 60];
    assert!(pixel.b() > pixel.r());
    assert_eq!(hidden.paint[1].rgba[3], renderer.model.shown_alone);
    display.layers[0] = false;
    let off = panel::decorate(&renderer, &original, &display, pick, None);
    assert!(off.surface(&renderer.model, 1).is_none());
    display.layers[0] = true;
    display.xray = true;
    let xray = panel::decorate(&renderer, &original, &display, pick, None);
    assert!(!xray.paint[0].visible);
    assert_eq!(xray.paint[1].rgba[3], 1.);
    display.xray = false;
    display.show_all();
    assert_eq!(reference, pixels(&panel::decorate(&renderer, &original, &display, None, None)));
}

#[test]
fn hidden_pick_cannot_tint_cover_and_uncovered_oblique_uses_reduced_shade() {
    let model = Arc::new(Model::bundled().unwrap());
    let renderer = Renderer::new(model.clone());
    let mut original = Frame::new(&model, Arc::new(Pose::rest(&model)));
    let index = |id| renderer.catalog.index(id).unwrap();
    let deep = index("erector_spinae_l");
    let cover = index("thoracolumbar_fascia_l");
    let mut stretch = vec![0.; model.structures.len()];
    stretch[deep] = 1.;
    original.direct_stretch = stretch.into();
    driver::solid_stretch(&mut original, &model, &renderer.catalog);
    assert_ne!(original.paint[cover].rgba, renderer.default_paint[cover].rgba);
    let mut display = panel::Display { stretch: true, ..Default::default() };
    display.hide_ids(&renderer.catalog, "erector_spinae_l,external_oblique_l");
    let frame = panel::decorate(&renderer, &original, &display, renderer.catalog.structure_pick(deep), None);
    assert!(!frame.paint[deep].selected);
    assert_eq!(frame.paint[cover].rgba[..3], renderer.default_paint[cover].rgba[..3]);
    assert_eq!(frame.paint[index("internal_oblique_l")].rgba[3], model.shown_alone);
    for (cell, under) in model.patch_deep.iter().enumerate() {
        if under.contains(&deep) {
            if let Some(surface) = frame.surface(&model, cell as u16) {
                assert_eq!(surface.color[..3], renderer.default_paint[model.cells[cell].unwrap()].rgba[..3]);
            }
        }
    }
}

#[test]
fn visibility_xray_and_pose_change_pick() {
    let (renderer, mut frame) = crossing();
    let pane = Rect::from_min_size(Pos2::ZERO, vec2(160., 160.));
    let view = camera(Preset::Front).view(pane);
    let point = pane.center() + vec2(-20., 10.);
    assert_eq!(renderer.pick(&frame, &view, pane, point), Some("red"));
    frame.layer_visible[Layer::Muscles as usize] = false;
    assert_eq!(renderer.pick(&frame, &view, pane, point), None);
    frame.layer_visible[Layer::Muscles as usize] = true;
    frame.lower_only = true;
    assert_eq!(renderer.pick(&frame, &view, pane, point), Some("red"));
    assert_eq!(
        renderer.pick(&frame, &view, pane, pane.center() + vec2(20., 10.)),
        Some("red")
    );
    frame.lower_only = false;
    let mut paint = frame.paint.to_vec();
    paint[0].visible = false;
    frame.paint = paint.clone().into();
    assert_eq!(renderer.pick(&frame, &view, pane, point), Some("blue"));
    paint[0].visible = true;
    frame.paint = paint.into();
    frame.mode = Mode::Xray;
    let image = renderer.image(&frame, &view, pane, [160, 160]);
    let pixel = image.pixels[90 * 160 + 60];
    assert!((17..=22).contains(&pixel.a()), "one soft-layer veil {pixel:?}");
    let mut pose = (*frame.pose).clone();
    pose.visible[0] = false;
    frame.pose = Arc::new(pose);
    assert_eq!(renderer.pick(&frame, &view, pane, point), None);
}

#[test]
fn filler_is_drawn_only_in_solid_and_never_picked() {
    let (renderer, mut frame) = crossing();
    let mut model = (*renderer.model).clone();
    model.filler_cells[0] = true;
    let renderer = Renderer::new(Arc::new(model));
    let pane = Rect::from_min_size(Pos2::ZERO, vec2(160., 160.));
    let view = camera(Preset::Front).view(pane);
    let point = pane.center() + vec2(-20., 10.);
    let pixel = 90 * 160 + 60;
    assert_eq!(renderer.pick(&frame, &view, pane, point), Some("blue"));
    assert!(renderer.image(&frame, &view, pane, [160, 160]).pixels[pixel].r() > 125);
    frame.mode = Mode::Xray;
    assert!(frame.surface(&renderer.model, 0).is_none());
}

#[test]
fn neck_filler_goes_with_the_neck_muscles_before_it() {
    let model = Arc::new(Model::bundled().unwrap());
    let renderer = Renderer::new(model.clone());
    let original = Frame::new(&model, Arc::new(Pose::rest(&model)));
    let visible = |ids: &str| {
        let mut display = panel::Display::default();
        display.hide_ids(&renderer.catalog, ids);
        let frame = panel::decorate(&renderer, &original, &display, None, None);
        ["neck_filler_r", "neck_filler_l", "filler_r"].map(|id| {
            frame.paint[model.structures.iter().position(|s| s.id == id).unwrap()].visible
        })
    };
    assert_eq!(visible("rectus_femoris,clavicle,pectoralis_major_clavicular"), [true; 3]);
    assert_eq!(visible("scalenes_r"), [false, true, true]);
    assert_eq!(visible("trapezius_upper,levator_scapulae"), [false, false, true]);
}

#[cfg(target_os = "macos")]
#[test]
fn anatomy_look_cpu_gl_agree() {
    use tak_core::anatomy::Capsule;
    let (renderer, mut frame) = crossing();
    let mut model = (*renderer.model).clone();
    for (i, vertex) in model.vertices.iter_mut().enumerate() {
        vertex.open = [0.2, 0.95, 0.65][i % 3];
        vertex.seam = [-0.006, 0.006, 0.001][i % 3];
        vertex.firm = [0.3, 1., 0.7][i % 3];
    }
    model.joints.extend([
        Joint { name: "occluder_start".into(), parent: Some(0), position: [-0.7, -0.4, 0.8], helper: None },
        Joint { name: "occluder_end".into(), parent: Some(0), position: [0.7, -0.4, 0.8], helper: None },
    ]);
    model.capsules.push(Capsule { start: 1, end: 2, first: 0., last: 1., radius: 0.4, part: 2 });
    let renderer = Renderer::new(Arc::new(model));
    frame.pose = Arc::new(Pose::rest(&renderer.model));
    let mut gl = offscreen::Context::new([640, 320]).expect("CGL shader test context");
    for mode in [Mode::Solid, Mode::Xray] {
        frame.mode = mode;
        Arc::make_mut(&mut frame.paint)[0].selected = mode == Mode::Xray;
        let ctx = egui::Context::default();
        use_cpu(&ctx);
        let output = draw(&ctx, &renderer, &frame);
        let mut textures = crate::pictures::soft_render::Textures::default();
        textures.set(&output.textures_delta);
        let primitives = ctx.tessellate(output.shapes, output.pixels_per_point);
        let cpu = crate::pictures::soft_render::paint(&primitives, &textures, [640, 320], 2., Color32::BLACK);
        let ctx = egui::Context::default();
        gl.draw(&ctx, draw(&ctx, &renderer, &frame));
        let gpu = gl.image();
        let mut checked = 0;
        let mut worst = 0;
        // Interior points from both sides of both projections. Avoid triangle crossing and outer edges.
        for offset in [0, 320] {
            for x in [112, 120, 128, 192, 200, 208] {
                for y in [174, 180, 186] {
                    let i = y * 640 + offset + x;
                    let a = cpu.pixels[i];
                    let b = gpu.pixels[i];
                    assert_ne!(a, Color32::BLACK);
                    assert_ne!(b, Color32::BLACK);
                    let delta = a.to_array().into_iter().zip(b.to_array()).map(|(a,b)| a.abs_diff(b)).max().unwrap();
                    worst = worst.max(delta);
                    checked += 1;
                }
            }
        }
        println!("Anatomy look {mode:?}: {checked} interior samples; max channel delta {worst}/255");
        assert!(worst <= 4, "{mode:?}: channel delta {worst}/255");
    }
    if let Some(gpu) = renderer.gpu.lock().unwrap().take() {
        unsafe { gpu.destroy(&gl.gl); }
    };
}

/// Rest must meet the full surface gate at every distance, even on a slow device.
#[cfg(target_os = "macos")]
#[test]
fn lighter_lists_look_like_the_full_surface() {
    let light = Arc::new(Model::bundled().unwrap());
    let mut full = (*light).clone();
    full.lighter.clear();
    let full = Arc::new(full);
    let mut frame = Frame::new(&light, Arc::new(Pose::rest(&light)));
    let mut seen = std::collections::BTreeSet::new();
    for (size, distance) in [([800, 480], 2.8), ([1600, 960], 2.8), ([800, 480], 6.), ([1600, 960], 0.6)] {
        let mut gl = offscreen::Context::new(size).expect("CGL level test context");
        let pane = Rect::from_min_size(Pos2::ZERO, vec2(size[0] as f32, size[1] as f32));
        for preset in [Preset::Front, Preset::Back, Preset::Right, Preset::Perspective] {
            let camera = Camera { pivot: v3(0., 0.9, 0.), distance, ..camera(preset) };
            for mode in [Mode::Solid, Mode::Xray] {
                frame.mode = mode;
                // Compare the same sample pattern on both sides. The GPU may
                // expose only four samples while the CPU resolves eight.
                for software in [false,true] {
                    let mut level = 0;
                    let [a, b] = [&full, &light].map(|model| {
                        let timings = Arc::new(Mutex::new(Vec::new()));
                        let renderer = Renderer::with_timings(model.clone(), Some(timings.clone()));
                        let ctx = egui::Context::default();
                        if software { use_cpu(&ctx); }
                        let interactive = software && !model.lighter.is_empty();
                        let scene = SceneFrame {
                            renderer: renderer.clone(), file_id: 1, frame_index: 0, frame: frame.clone(),
                            original: frame.clone(), activity: Default::default(), legs: Default::default(), decoration: None, pick_name: None,
                        };
                        let start = std::time::Instant::now();
                        loop {
                            let input = egui::RawInput { screen_rect: Some(pane), ..Default::default() };
                            let output = ctx.run(input, |ctx| {
                                let painter = ctx.layer_painter(egui::LayerId::background());
                                if interactive {
                                    scene.paint_live(&painter, &camera.view(pane), pane, 0, 100., None, false, false);
                                } else {
                                    renderer.paint(&painter, &frame, &camera.view(pane), pane);
                                }
                            });
                            gl.draw(&ctx, output);
                            if !interactive || scene.status().exact { break; }
                            assert!(start.elapsed().as_secs() < 10, "worker picture did not arrive");
                            std::thread::sleep(std::time::Duration::from_millis(1));
                        }
                        if !software { level = timings.lock().unwrap()[0].level; }
                        if interactive { assert!(scene.status().exact); }
                        let image = gl.image();
                        if let Some(gpu) = renderer.gpu.lock().unwrap().take() {
                            unsafe { gpu.destroy(&gl.gl) };
                        }
                        image
                    });
                    seen.insert(level);
                    let (mut both, mut either, mut sum, mut far) = (0usize, 0usize, 0f64, 0usize);
                    for (p, q) in a.pixels.iter().zip(&b.pixels) {
                        let (on_a, on_b) = (*p != Color32::BLACK, *q != Color32::BLACK);
                        either += usize::from(on_a || on_b);
                        if on_a && on_b {
                            both += 1;
                            let delta = p.to_array()[..3].iter().zip(&q.to_array()[..3]).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
                            sum += delta as f64;
                            far += usize::from(delta > 40);
                        }
                    }
                    let (outline, mean, far) = (both as f64 / either as f64, sum / both as f64, far as f64 / both as f64);
                    println!("level {level} {size:?} {distance} m {preset:?} {mode:?}: outline {:.3} %, mean {mean:.2}/255, over 40: {:.3} %",
                        outline * 100., far * 100.);
                    if let Ok(out) = std::env::var("ANATOMY_LEVEL_PICTURES") {
                        for (name, image) in [("full", &a), ("light", &b)] {
                            let rgba: Vec<u8> = image.pixels.iter().flat_map(|p| p.to_array()).collect();
                            let file = format!("{out}/{}x{}_{distance}_{preset:?}_{mode:?}_{software}_{name}.png", size[0], size[1]);
                            crate::pictures::shot::save_png(std::path::Path::new(&file), size[0], size[1], &rgba).unwrap();
                        }
                    }
                    assert!(outline > 0.99 && mean <= 2.5, "level {level} {preset:?} {mode:?}: outline {outline}, mean {mean}");
                }
            }
        }
    }
    assert_eq!(seen, [0].into_iter().collect(), "no motion list may survive at rest");
}

#[test]
fn moving_picture_fits_a_widened_body_as_well() {
    // The lists drawn while something moves were made on the atlas body. Joint widths and calf
    // depth of a person change the rest shape under them.
    let atlas = Model::bundled().unwrap();
    let mut wide = atlas.clone();
    for v in &mut wide.vertices {
        v.position[0] *= 1.2;
        v.position[2] *= 1.2;
    }
    let size = [400, 480];
    let pane = Rect::from_min_size(Pos2::ZERO, vec2(size[0] as f32, size[1] as f32));
    for preset in [Preset::Front, Preset::Right] {
        let projection = Projection::new(&Camera { pivot: v3(0., 0.9, 0.), distance: 2.8, ..camera(preset) }.view(pane), pane);
        let [normal, widened] = [&atlas, &wide].map(|full| {
            let mut light = full.clone();
            light.indices = light.lighter.last().unwrap().indices.clone();
            // Compare the same center samples as before fractional coverage.
            let [a, b] = [full, &light].map(|model| {
                cpu::center_hits(model, &Frame::new(model, Arc::new(Pose::rest(model))), projection, size)
            });
            let count = |test: fn(bool, bool) -> bool| a.iter().zip(&b)
                .filter(|(a, b)| test(a.is_some(), b.is_some())).count() as f64;
            count(|a, b| a && b) / count(|a, b| a || b)
        });
        println!("moving outline {preset:?}: atlas {normal:.4}, widened {widened:.4}");
        assert!(normal > 0.95 && widened > normal - 0.005, "{preset:?}: atlas {normal}, widened {widened}");
    }
}

#[test]
fn motion_budget_and_idle_refinement() {
    use super::gpu::Motion;
    use std::time::{Duration, Instant};
    let mut motion = Motion::default();
    let t = Instant::now();
    assert_eq!(motion.detail(t, false), 0);
    motion.record(Duration::from_millis(6));
    assert_eq!(motion.detail(t, true), 2);
    motion.record(Duration::from_micros(1));
    assert_eq!(motion.detail(t + Duration::from_millis(20), true), 2);
    assert_eq!(motion.detail(t + Duration::from_millis(75), false), 2);
    assert_eq!(motion.detail(t + Duration::from_millis(101), false), 0);
    assert_eq!(motion.detail(t + Duration::from_millis(102), false), 0);
}

#[test]
fn device_can_start_before_contacts_but_visible_scene_has_them() {
    let (reference, _) = crossing();
    let mut early = None;
    let renderer = Renderer::prepare(reference.model.clone(), None, |r| {
        assert!(r.contacts.get().is_none());
        early = Some(Arc::downgrade(r));
    });
    assert!(Arc::ptr_eq(&early.unwrap().upgrade().unwrap(), &renderer));
    assert_eq!(renderer.contacts.get().unwrap().len(), renderer.model.structures.len());
}

#[test]
fn device_startup_never_queues_old_views_or_holds_the_front() {
    use std::sync::mpsc;
    use std::time::Duration;
    let (release, blocked) = mpsc::channel();
    let (sent, received) = mpsc::channel();
    let worker = cpu::Latest::with_setup(move || blocked.recv().unwrap(), move |i: usize| {
        sent.send(i).unwrap();
    });
    for i in 1..=300 {
        assert!(worker.offer(i));
        assert!(worker.take().is_none());
    }
    release.send(()).unwrap();
    assert_eq!(received.recv_timeout(Duration::from_secs(2)).unwrap(), 300);
}

#[test]
fn stalled_painter_never_owns_the_front_or_shutdown() {
    use std::sync::mpsc;
    use std::time::Duration;
    let (entered, started) = mpsc::channel();
    let (release, wait) = mpsc::channel();
    let (done, stopped) = mpsc::channel();
    let worker = cpu::Latest::start(move |i: usize, _| {
        entered.send(i).unwrap();
        wait.recv().unwrap();
        i
    });
    assert!(worker.offer(1));
    assert_eq!(started.recv_timeout(Duration::from_secs(5)).unwrap(), 1);
    std::thread::spawn(move || {
        for i in 2..=301 {
            assert!(worker.offer(i));
            assert!(worker.take().is_none());
        }
        drop(worker);
        done.send(()).unwrap();
    });
    stopped.recv_timeout(Duration::from_secs(2)).expect("front waited on a stalled painter");
    release.send(()).unwrap();
}

#[test]
fn missing_background_result_keeps_the_marker_scene_pixel_identical() {
    use crate::ui::scene::{self, Layers, SceneOptions};
    let (renderer, frame) = crossing();
    let (release, hold) = std::sync::mpsc::channel();
    *renderer.front.lock().unwrap() = Some(cpu::Front::stalled(renderer.model.clone(),hold));
    let layer = SceneFrame { renderer, file_id: 1, frame_index: 0, original: frame.clone(),
        frame, activity: Default::default(), legs: Default::default(), decoration: None, pick_name: None };
    let data = crate::model::views::sample_data("scene.tak", &["M", "N"]);
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(640.,480.));
    let render = |enabled: bool, dx: f32| {
        let ctx = egui::Context::default();
        let mut camera = Camera::default();
        camera.orbit(dx,0.);
        let out = ctx.run(RawInput { screen_rect: Some(rect), ..Default::default() }, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                scene::show(ui, rect, Rect::NOTHING, vec2(0.,0.), &[], Some(&data), 0,
                    &mut camera, &SceneOptions::default(), &Default::default(), None, None,
                    None, None, false, None,
                    Layers { anatomy: enabled.then_some(&layer), ..Default::default() }, None);
            });
        });
        let mut textures = crate::pictures::soft_render::Textures::default();
        textures.set(&out.textures_delta);
        let shapes = ctx.tessellate(out.shapes, out.pixels_per_point);
        crate::pictures::soft_render::paint(&shapes,&textures,[640,480],1.,Color32::BLACK)
    };
    for dx in [0., 2., 4.] {
        assert!(render(true,dx).pixels == render(false,dx).pixels);
        assert!(!layer.status().shown);
    }
    drop(layer);
    drop(release);
}

#[test]
fn a_prepared_surface_keeps_a_late_pose_without_claiming_an_exact_capture() {
    let (renderer, _) = crossing();
    let mut front = cpu::Front::new(renderer.model.clone());
    assert!(front.direct(439, 440, 100., true));
    assert!(front.status.shown && front.status.direct);
    assert!(!front.status.exact);
    assert_eq!(front.status.age_frames, 1);
    assert_eq!(front.status.age_ms, 10.);
    assert!(!front.direct(439, 440, 100., false));
    assert!(!front.direct(439, 450, 100., true));
    assert!(front.direct(450, 450, 100., false));
    assert!(front.status.exact && front.status.age_ms == 0.);
}

#[test]
fn a_late_picture_needs_the_same_file_and_nearby_pose() {
    assert!(cpu::nearby(7, 30, 7, 40, 100.));
    assert!(cpu::nearby(7, 40, 7, 30, 100.));
    assert!(!cpu::nearby(7, 29, 7, 40, 100.));
    assert!(!cpu::nearby(8, 40, 7, 40, 100.));
    assert!(!cpu::nearby(7, 39, 7, 40, 0.));
}

#[test]
fn a_device_draws_in_the_windows_frame_when_its_usual_time_fits() {
    let cost = |groups: &[&[f64]]| gpu::frame_cost(&groups.iter().map(|g| g.to_vec()).collect::<Vec<_>>());
    // A GTX 1050: whole body, then zoomed in. One sample was disturbed by other work.
    assert_eq!(cost(&[&[1.4, 1.2, 1.3], &[2.5, 12., 2.7]]), Some(2.7));
    assert_eq!(cost(&[&[1.4, 1.2, 1.3], &[8.5, 9., 8.8]]), None, "too slow when zoomed in");
    assert_eq!(cost(&[]), None);
    assert_eq!(cost(&[&[1.], &[]]), None);
    assert_eq!(cost(&[&[0.]]), None);
    let waits: Vec<_> = (1..10).map_while(gpu::retry_after).map(|t| t.as_secs()).collect();
    assert_eq!(waits, [1, 1, 1, 1, 10, 20, 40]);
    // The window grew after the measurement.
    assert!(gpu::fits_size(3.4, [800, 800], [400, 300]) && gpu::fits_size(3.4, [800, 800], [1600, 800]));
    assert!(!gpu::fits_size(3.4, [800, 800], [1600, 1600]) && !gpu::fits_size(1., [800, 800], [0, 800]));
}

#[test]
fn capture_always_draws_the_requested_pose_and_camera() {
    let (renderer, frame) = crossing();
    let ctx = egui::Context::default();
    use_cpu(&ctx);
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(160., 160.));
    let view = camera(Preset::Perspective).view(rect);
    let mut changed = frame.clone();
    Arc::make_mut(&mut changed.pose).matrices[0][0][3] += 0.25;
    let mut textures = crate::pictures::soft_render::Textures::default();
    let mut previous = None;
    for current in [&frame, &changed] {
        let output = ctx.run(RawInput { screen_rect: Some(rect), ..Default::default() }, |ctx| {
            renderer.paint(&ctx.layer_painter(egui::LayerId::background()), current, &view, rect);
        });
        textures.set(&output.textures_delta);
        let primitives = ctx.tessellate(output.shapes, output.pixels_per_point);
        let actual = crate::pictures::soft_render::paint(&primitives, &textures, [160,160], 1., Color32::BLACK);
        let expected = renderer.image(current, &view, rect, [160,160]);
        let opaque = expected.pixels.iter().filter(|p| p.a() == 255).count();
        assert!(opaque > 0);
        assert!(actual.pixels.iter().zip(&expected.pixels)
            .filter(|(_, p)| p.a() == 255).all(|(a, b)| a == b));
        if let Some(old) = previous { assert!(actual.pixels != old); }
        previous = Some(actual.pixels);
    }
}
