//! Off-screen atlas and app diagnostics. Only motion and app tests read takes.
use super::*;
mod quality;
pub(super) mod paired;
#[cfg(any(windows,target_os="macos"))]
pub(super) static DIRECT: AtomicBool = AtomicBool::new(false);
use crate::app::TakViewerApp as PairedApp;
fn paired_app(ctx: &egui::Context) -> PairedApp {
    crate::app::TakViewerApp::build(ctx,None,vec![],None,None)
}
pub(super) static SERVED: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
use crate::model::camera::{Camera, Preset};
use crate::platform::bench_timing::{ms_since, nearest_rank};
use eframe::egui::{pos2, vec2, Color32, RawInput, Stroke};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Instant,
};

fn directory(path: &str) -> Result<PathBuf, String> {
    let out = crate::command::check::diagnostic_output_dir(Path::new(path))?;
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    Ok(out)
}

fn save(out: &Path, name: &str, image: &ColorImage) -> Result<(), String> {
    let rgba: Vec<_> = image
        .pixels
        .iter()
        .flat_map(|p| p.to_srgba_unmultiplied())
        .collect();
    crate::pictures::shot::save_png(&out.join(name), image.size[0], image.size[1], &rgba)
        .map_err(|e| e.to_string())
}

fn cpu_output(ctx: &egui::Context, output: egui::FullOutput, size: [usize; 2]) -> ColorImage {
    let mut textures = crate::pictures::soft_render::Textures::default();
    textures.set(&output.textures_delta);
    let primitives = ctx.tessellate(output.shapes, output.pixels_per_point);
    crate::pictures::soft_render::paint(
        &primitives,
        &textures,
        size,
        output.pixels_per_point,
        Color32::BLACK,
    )
}

#[derive(Deserialize)]
struct ReferenceCamera {
    eye: Option<[f32; 3]>,
    pivot: [f32; 3],
    forward: [f32; 3],
    right: [f32; 3],
    up: [f32; 3],
    focal_px: f32,
    center_px: [f32; 2],
    ortho_distance: Option<f32>,
}

impl ReferenceCamera {
    fn view(&self) -> View {
        View {
            eye: Vec3::from_arr(self.eye.unwrap_or(self.pivot)),
            forward: Vec3::from_arr(self.forward),
            right: Vec3::from_arr(self.right),
            up: Vec3::from_arr(self.up),
            focal_px: self.focal_px,
            center: pos2(self.center_px[0], self.center_px[1]),
            ortho_distance: self.ortho_distance,
        }
    }
}

#[derive(Deserialize)]
struct Reference {
    poses: BTreeMap<String, Pose>,
    cameras: BTreeMap<String, ReferenceCamera>,
}

fn raw(rect: Rect, scale: f32) -> RawInput {
    let mut raw = RawInput {
        screen_rect: Some(rect),
        ..Default::default()
    };
    raw.viewports
        .entry(egui::ViewportId::ROOT)
        .or_default()
        .native_pixels_per_point = Some(scale);
    raw
}

fn atlas_scene(
    ctx: &egui::Context,
    rect: Rect,
    panes: usize,
    anatomy: Option<(&Arc<Renderer>, &Frame)>,
) {
    atlas_turn(ctx, rect, panes, anatomy, 0.);
}

fn atlas_turn(
    ctx: &egui::Context, rect: Rect, panes: usize,
    anatomy: Option<(&Arc<Renderer>, &Frame)>, dx: f32,
) {
    let root = ctx.layer_painter(egui::LayerId::background());
    let columns = if panes == 4 { 2 } else { 1 };
    let size = rect.size() / columns as f32;
    for i in 0..panes {
        let start = rect.min + vec2((i % columns) as f32 * size.x, (i / columns) as f32 * size.y);
        let pane = Rect::from_min_size(start, size);
        let painter = root.with_clip_rect(pane);
        painter.rect_filled(pane, 0., Color32::from_gray(28));
        let mut camera = Camera {
            pivot: v3(0., 0.9, 0.),
            distance: 2.8,
            yaw: 0.35,
            pitch: 0.2,
            preset: [
                Preset::Perspective,
                Preset::Front,
                Preset::Left,
                Preset::Back,
            ][i],
            ..Camera::default()
        };
        if i == 0 { camera.orbit(dx, 0.); }
        let view = camera.view(pane);
        for k in -12..=12 {
            let t = k as f32 * 0.25;
            for (a, b) in [
                (v3(t, 0., -3.), v3(t, 0., 3.)),
                (v3(-3., 0., t), v3(3., 0., t)),
            ] {
                if let Some((a, b)) = view.project_segment(a, b) {
                    painter.line_segment([a, b], Stroke::new(1.0_f32, Color32::from_gray(70)));
                }
            }
        }
        if let Some((renderer, frame)) = anatomy {
            renderer.paint(&painter, frame, &view, pane);
        }
        let markers: Vec<_> = (0..39)
            .filter_map(|i| {
                let y = 0.05 + 1.65 * (i as f32 / 38.);
                view.project(v3(0.14 * ((i % 3) as f32 - 1.), y, 0.1))
                    .map(|(p, _)| p)
            })
            .collect();
        let color = Color32::from_rgb(150, 210, 220);
        let opacity = if anatomy.is_some() { 0.35 } else { 1. };
        for pair in markers.windows(2) {
            painter.line_segment(
                [pair[0], pair[1]],
                Stroke::new(1.0_f32, color.gamma_multiply(opacity)),
            );
        }
        for p in markers {
            painter.circle_filled(p, 3., color);
        }
    }
}

#[test]
fn frame_stats_keep_first_last_and_unsorted_neighbors() {
    let mut samples = vec![3.; 300];
    samples[0] = 23.;
    samples[1] = 1.;
    samples[283..298].fill(6.);
    samples[299] = 18.;
    let stats = frame_stats(&samples);
    assert_eq!(stats["frames"], 300);
    assert_eq!(stats["max_ms"], 23.);
    assert_eq!(stats["p95_ms"], 6.);
    assert_eq!(stats["p99_ms"], 6.);
    assert_eq!(stats["neighbor_ms"], 22.);
    assert_eq!(stats["ms"][299], 18.);
}

fn frame_stats(times: &[f64]) -> serde_json::Value {
    let mut sorted = times.to_vec();
    sorted.sort_by(f64::total_cmp);
    let n = sorted.len();
    let step = times.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0., f64::max);
    serde_json::json!({"frames": n, "mean_ms": times.iter().sum::<f64>() / n as f64,
        "p95_ms": nearest_rank(&sorted, 95), "p99_ms": nearest_rank(&sorted, 99), "max_ms": sorted[n-1],
        "neighbor_ms": step, "ms": times})
}

#[test]
fn summary_p95_is_the_57th_of_60_frames() {
    let falling: Vec<f64> = (1..=60).rev().map(f64::from).collect();
    let stats = summary(&falling);
    assert_eq!(stats["p95_ms"], 57.);
    assert_eq!(stats["max_ms"], 60.);
}

fn summary(times: &[f64]) -> serde_json::Value {
    let mut sorted = times.to_vec();
    sorted.sort_by(f64::total_cmp);
    serde_json::json!({"frames":sorted.len(),"mean_ms":sorted.iter().sum::<f64>()/sorted.len() as f64,
        "p95_ms":nearest_rank(&sorted, 95),"max_ms":sorted[sorted.len()-1]})
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn four_panes_upload_only_changed_shared_data() {
    let mut gl = offscreen::Context::new([1600, 960]).unwrap();
    let ctx = egui::Context::default();
    let logical = Rect::from_min_size(Pos2::ZERO, vec2(1600., 960.));
    let model = Arc::new(Model::bundled().unwrap());
    let timings = Arc::new(Mutex::new(Vec::new()));
    let renderer = Renderer::with_timings(model.clone(), Some(timings.clone()));
    let mut frame = Frame::new(&model, Arc::new(Pose::rest(&model)));
    for i in 0..3 {
        if i == 2 {
            Arc::make_mut(&mut frame.pose).matrices[0][0][3] += 0.01;
        }
        let output = ctx.run(raw(logical, 1.), |ctx| atlas_scene(ctx, logical, 4, Some((&renderer, &frame))));
        gl.draw(&ctx, output);
        let panes = std::mem::take(&mut *timings.lock().unwrap());
        assert_eq!(panes.len(), 4);
        assert_eq!(panes.iter().filter(|p| p.built).count(), usize::from(i == 0));
        assert_eq!(panes.iter().filter(|p| p.target_allocated).count(), if i == 0 { 4 } else { 0 });
        assert_eq!(panes.iter().filter(|p| p.pose_uploaded).count(), usize::from(i != 1));
        assert_eq!(panes.iter().filter(|p| p.palette_uploaded).count(), usize::from(i == 0));
        assert!(panes.iter().all(|p| p.draw_calls > 0));
        println!("frame {} {}", i + 1, serde_json::to_string(&panes).unwrap());
    }
    gpu_destroy(&renderer, &gl);
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn cached_panes_keep_each_layer_and_only_turn_the_first() {
    let mut gl = offscreen::Context::new([1600, 960]).unwrap();
    let ctx = egui::Context::default();
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(1600., 960.));
    let model = Arc::new(Model::bundled().unwrap());
    let timings = Arc::new(Mutex::new(Vec::new()));
    let renderer = Renderer::with_timings(model.clone(), Some(timings.clone()));
    let mut frame = Frame::new(&model, Arc::new(Pose::rest(&model)));
    for mode in [Mode::Solid, Mode::Xray] {
        frame.mode = mode;
        let mut original = None;
        for (i, expected) in [0, 4, 3, 0, 0, 0, 0].into_iter().enumerate() {
            match i {
                3 => frame.layer_visible[0] = false,
                4 => frame.lower_only = !frame.lower_only,
                5 => Arc::make_mut(&mut frame.paint)[0].visible = false,
                6 => Arc::make_mut(&mut frame.pose).matrices[0][0][3] += 0.003,
                _ => {}
            }
            let output = ctx.run(raw(rect, 1.), |ctx| {
                atlas_turn(ctx, rect, 4, Some((&renderer, &frame)), if i >= 2 { 2. } else { 0. });
            });
            gl.draw(&ctx, output);
            let panes = std::mem::take(&mut *timings.lock().unwrap());
            assert_eq!(panes.len(), 4);
            assert_eq!(panes.iter().filter(|p| p.reused).count(), expected, "{mode:?} frame {i}");
            if i == 0 { original = Some(gl.image()); }
            if i == 1 { assert_eq!(original.as_ref().unwrap().pixels, gl.image().pixels); }
        }
        frame.layer_visible = [true; 4];
    }
    gpu_destroy(&renderer, &gl);
}

#[cfg(any(windows, target_os = "macos"))]
fn gpu_destroy(renderer: &Renderer, gl: &offscreen::Context) {
    if let Some(gpu) = renderer.gpu.lock().unwrap().take() {
        // SAFETY: the caller drew this body in `gl`, which is still current.
        unsafe {
            gpu.destroy(&gl.gl);
        }
    }
}

fn render_reference(out: &Path, source: &Path) -> Result<(), String> {
    let reference: Reference = serde_json::from_slice(
        &std::fs::read(source.join("reference.json")).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let model = Arc::new(Model::from_bytes(
        &std::fs::read(source.join("sized.bin")).map_err(|e| e.to_string())?,
    )?);
    let renderer = Renderer::new(model.clone());
    let logical = Rect::from_min_size(Pos2::ZERO, vec2(624., 807.));
    let size = [1248, 1614];
    #[cfg(target_os = "macos")]
    let mut gpu = offscreen::Context::new(size)
        .map_err(|e| eprintln!("{e}"))
        .ok();
    for (key, camera) in [
        ("380", "main"),
        ("418", "main"),
        ("450", "main"),
        ("418", "front"),
        ("418", "side"),
    ] {
        let frame = Frame::new(&model, Arc::new(reference.poses[key].clone()));
        let view = reference.cameras[camera].view();
        let image = renderer.image(&frame, &view, logical, size);
        save(out, &format!("{key}_{camera}_cpu.png"), &image)?;
        #[cfg(target_os = "macos")]
        if let Some(gl) = &mut gpu {
            let ctx = egui::Context::default();
            let output = ctx.run(raw(logical, 2.), |ctx| {
                renderer.paint(
                    &ctx.layer_painter(egui::LayerId::background()),
                    &frame,
                    &view,
                    logical,
                )
            });
            gl.draw(&ctx, output);
            save(out, &format!("{key}_{camera}_gl.png"), &gl.image())?;
        }
        if key == "418" && camera == "main" {
            let mut lower = frame.clone();
            lower.lower_only = true;
            save(
                out,
                "418_main_lower_cpu.png",
                &renderer.image(&lower, &view, logical, size),
            )?;
            #[cfg(target_os = "macos")]
            if let Some(gl) = &mut gpu {
                let ctx = egui::Context::default();
                let output = ctx.run(raw(logical, 2.), |ctx| {
                    renderer.paint(
                        &ctx.layer_painter(egui::LayerId::background()),
                        &lower,
                        &view,
                        logical,
                    )
                });
                gl.draw(&ctx, output);
                save(out, "418_main_lower_gl.png", &gl.image())?;
            }
            let mut xray = frame.clone();
            xray.mode = Mode::Xray;
            let mut paint = xray.paint.to_vec();
            for (structure, p) in model.structures.iter().zip(&mut paint) {
                if structure.id == "rectus_femoris_r" {
                    p.selected = true;
                    p.rgba = [super::panel::BLUE[0], super::panel::BLUE[1], super::panel::BLUE[2], 1.];
                }
            }
            xray.paint = paint.into();
            save(
                out,
                "418_main_xray_cpu.png",
                &renderer.image(&xray, &view, logical, size),
            )?;
            #[cfg(target_os = "macos")]
            if let Some(gl) = &mut gpu {
                let ctx = egui::Context::default();
                let output = ctx.run(raw(logical, 2.), |ctx| {
                    renderer.paint(
                        &ctx.layer_painter(egui::LayerId::background()),
                        &xray,
                        &view,
                        logical,
                    )
                });
                gl.draw(&ctx, output);
                save(out, "418_main_xray_gl.png", &gl.image())?;
            }
        }
    }
    #[cfg(target_os = "macos")]
    if let Some(gl) = &gpu {
        gpu_destroy(&renderer, gl);
    }
    Ok(())
}

#[cfg(any(windows, target_os = "macos"))]
mod bench {
    use super::*;
    use eframe::{glow::{self, HasContext}, App};
    use gpu::Stage;
    use serde_json::{json, Value};

    const SIZE: [usize; 2] = [1600, 960];
    const MOVES: usize = 300;
    const LONG: usize = 3200;

    fn screen() -> Rect {
        Rect::from_min_size(Pos2::ZERO, vec2(SIZE[0] as f32, SIZE[1] as f32))
    }

    /// Physical size and scale of the app's window: `TAK_ANATOMY_PROBE_SIZE=3840x2160@2`.
    fn window_size(text: Option<&str>) -> Result<([usize; 2], f32), String> {
        let Some(text) = text else { return Ok((SIZE, 1.)) };
        tak_core::cli_args::scaled_size(text)
            .filter(|(size, scale)| size.iter().all(|&n: &usize| (200..=8192).contains(&n)) && (0.5..=4.).contains(scale))
            .ok_or_else(|| format!("Expected TAK_ANATOMY_PROBE_SIZE=WIDTHxHEIGHT@SCALE, got {text}"))
    }

    /// One wheel notch every 40 ms: 15 closer, 15 back.
    fn notch(i: usize) -> Option<f32> {
        (i % 4 == 1).then(|| if (i / 4) % 30 < 15 { 1. } else { -1. })
    }

    #[test]
    fn window_size_and_wheel_steps() {
        assert_eq!(window_size(None), Ok((SIZE, 1.)));
        assert_eq!(window_size(Some("3840x2160@1.5")), Ok(([3840, 2160], 1.5)));
        assert_eq!(window_size(Some("1920x1080")), Ok(([1920, 1080], 1.)));
        for bad in ["1920", "0x0", "1920x1080@9", "ax b"] { assert!(window_size(Some(bad)).is_err(), "{bad}"); }
        let steps: Vec<_> = (1..=120).filter_map(notch).collect();
        assert_eq!((steps.len(), steps.iter().sum::<f32>()), (30, 0.));
    }

    fn row(out: &Path, name: &str, value: &Value) -> Result<(), String> {
        std::fs::write(out.join(format!("{name}.json")), serde_json::to_vec(value).unwrap())
            .map_err(|e| e.to_string())
    }

    fn turn(i: usize) -> f32 {
        let x = i as i32 % 80;
        (40 - 2 * (x - 40).abs()) as f32
    }

    #[test]
    fn two_points_per_move_including_reversals() {
        assert!((1..=MOVES).all(|i| (turn(i) - turn(i-1)).abs() == 2.));
    }

    fn scene(
        gl: &mut offscreen::Context, out: &Path, model: &Arc<Model>, panes: usize,
        mode: Mode, action: &str, stage: Stage, profile: bool,
    ) -> Result<Value, String> {
        let ctx = egui::Context::default();
        let mut renderer = Renderer::new(model.clone());
        Arc::get_mut(&mut renderer).unwrap().stage = stage;
        let mut frame = Frame::new(model, Arc::new(Pose::rest(model)));
        frame.mode = mode;
        // SAFETY: `gl` is the one context of this thread and stays current.
        let query = unsafe {
            let g = &gl.gl;
            if profile && (g.version().major >= 4 || g.supported_extensions().contains("GL_ARB_timer_query")) {
                Some(g.create_query()?)
            } else { None }
        };
        let mut device = Vec::new();
        let mut wall = Vec::new();
        let mut ui = Vec::new();
        let n = if profile { 40 } else { MOVES };
        let mut first = 0.;
        for i in 0..=n {
            let start = Instant::now();
            if action != "drag" && i != 0 {
                let mut pose = (*frame.pose).clone();
                for m in &mut pose.matrices {
                    m[0][3] = (i as f32 * 0.1).sin() * 0.01;
                }
                frame.pose = Arc::new(pose);
            }
            let dx = if action == "play" { 0. } else { turn(i) - turn(0) };
            let output = ctx.run(raw(screen(), 1.), |ctx| {
                atlas_turn(ctx, screen(), panes, (stage != Stage::Off).then_some((&renderer, &frame)), dx);
            });
            let submitted = ms_since(start);
            // SAFETY: made in this context.
            if let Some(q) = query { unsafe { gl.gl.begin_query(glow::TIME_ELAPSED, q); } }
            gl.draw(&ctx, output);
            if query.is_some() {
                // SAFETY: the query began above.
                unsafe {
                    gl.gl.end_query(glow::TIME_ELAPSED);
                    gl.gl.finish();
                }
            }
            let elapsed = ms_since(start);
            if i == 0 {
                first = elapsed;
            } else {
                wall.push(elapsed);
                ui.push(submitted);
                if let Some(q) = query {
                    // SAFETY: made in this context, and it has ended.
                    let ns = unsafe { gl.gl.get_query_parameter_u32(q, glow::QUERY_RESULT) };
                    device.push(f64::from(ns) / 1e6);
                }
            }
        }
        // SAFETY: made in this context, not used again.
        if let Some(q) = query { unsafe { gl.gl.delete_query(q); } }
        let mut stats = frame_stats(&wall);
        stats["ui"] = frame_stats(&ui);
        stats["first_ms"] = json!(first);
        if !device.is_empty() { stats["timer"] = frame_stats(&device); }
        let key = format!("{panes}-{mode:?}-{action}-{stage:?}");
        if !profile && action != "play" {
            save(out, &format!("{key}.png"), &gl.image())?;
        }
        if stage != Stage::Off && renderer.gpu.lock().unwrap().is_none() {
            return Err(format!("{key} missing anatomy program"));
        }
        gpu_destroy(&renderer, gl);
        // SAFETY: `gl` is still current.
        let error = unsafe { gl.gl.get_error() };
        if error != glow::NO_ERROR { return Err(format!("{key} GL error {error:#x}")); }
        println!("{key} mean {} p95 {} p99 {} max {} neighbor {} ms",
            stats["mean_ms"], stats["p95_ms"], stats["p99_ms"], stats["max_ms"], stats["neighbor_ms"]);
        stats["case"] = json!(key);
        Ok(stats)
    }

    fn drag(gl: &mut offscreen::Context, out: &Path, args: &[String], xray: bool) -> Result<Value, String> {
        use egui::{Event, PointerButton};
        if !matches!(args.len(), 2 | 5) {
            return Err("drag STATIC TAKE [TAKE TAKE TAKE]".into());
        }
        let paths: Vec<_> = args.iter().map(|s| crate::storage::workspace::resolve_path(s)).collect();
        let ctx = egui::Context::default();
        #[cfg(windows)]
        device_started(&ctx, &gl.gl);
        let mut app = crate::app::TakViewerApp::build(&ctx, None, vec![], None, None);
        app.set_command_run();
        let clock = Instant::now();
        let mut run = |app: &mut crate::app::TakViewerApp, events| {
            let mut input = raw(screen(), 1.);
            input.time = Some(clock.elapsed().as_secs_f64());
            input.events = events;
            app.raw_input_hook(&ctx, &mut input);
            let output = ctx.run(input, |ctx| {
                app.frame(ctx);
                retire_gpu(ctx);
            });
            gl.draw(&ctx, output);
        };
        for _ in 0..3 { run(&mut app, vec![]); }
        let open = Instant::now();
        app.bench_open(&ctx, &paths[1..]);
        loop {
            run(&mut app, vec![]);
            let state = app.bench_state();
            if let Some(error) = state.error { return Err(error); }
            if state.loaded && state.markers_shown && state.views.len() == paths.len()-1 { break; }
            if open.elapsed().as_secs() > 60 { return Err("Missing marker frame or pane".into()); }
        }
        let open_ms = ms_since(open);
        let start = Instant::now();
        app.bench_drag_panels(paths[0].clone(), xray);
        let rect = loop {
            run(&mut app, vec![]);
            if let Some((rect, _)) = app.bench_drag_state()? { break rect; }
            if start.elapsed().as_secs() > 60 { return Err("Missing anatomy pose".into()); }
        };
        let first = ms_since(start);
        let from = rect.center();
        let button = |pos, pressed| Event::PointerButton {
            button: PointerButton::Secondary, pos, pressed, modifiers: Default::default(),
        };
        run(&mut app, vec![Event::PointerMoved(from), button(from, true)]);
        // Cross the drag threshold once. All subsequent moves count, including reversals.
        let pos = |i| from + vec2(8. + turn(i) - turn(0), 0.);
        run(&mut app, vec![Event::PointerMoved(pos(0))]);
        let mut expected = app.bench_drag_state()?.ok_or("No drag pose")?.1;
        let mut times = Vec::with_capacity(MOVES);
        let mut yaw = Vec::with_capacity(MOVES);
        let mut misses = 0;
        for i in 1..=MOVES {
            let start = Instant::now();
            run(&mut app, vec![Event::PointerMoved(pos(i))]);
            times.push(ms_since(start));
            let camera = app.bench_drag_state()?.ok_or("Lost drag pose")?.1;
            expected.orbit(pos(i).x - pos(i-1).x, 0.);
            misses += usize::from((camera.yaw - expected.yaw).abs() > 0.00001);
            yaw.push(camera.yaw);
            expected = camera;
        }
        run(&mut app, vec![button(pos(MOVES), false)]);
        let mode = if xray { "Xray" } else { "Solid" };
        let key = format!("app-{}-{mode}", paths.len()-1);
        save(out, &format!("{key}.png"), &gl.image())?;
        let mut stats = frame_stats(&times);
        println!("{key} mean {} p95 {} p99 {} max {} neighbor {} ms, {misses} missed",
            stats["mean_ms"], stats["p95_ms"], stats["p99_ms"], stats["max_ms"], stats["neighbor_ms"]);
        stats["case"] = json!(key);
        stats["yaw"] = json!(yaw);
        stats["misses"] = json!(misses);
        stats["open_ms"] = json!(open_ms);
        stats["first_ms"] = json!(first);
        Ok(stats)
    }

    fn app_case(
        gl: &mut offscreen::Context, out: &Path, paths: &[PathBuf],
        action: &str, mode: &str, pace: bool, size: [usize; 2], scale: f32,
    ) -> Result<Value, String> {
        use egui::{Event, PointerButton};
        use std::time::Duration;
        let enabled = mode != "off";
        let turns = matches!(action, "drag" | "both" | "long");
        let plays = matches!(action, "play" | "both" | "zoomplay" | "long");
        let moves = if action == "long" { LONG } else { MOVES };
        let zooms = matches!(action, "zoom" | "zoomplay");
        let window = Rect::from_min_size(Pos2::ZERO, vec2(size[0] as f32, size[1] as f32) / scale);
        let ctx = egui::Context::default();
        #[cfg(windows)]
        device_started(&ctx, &gl.gl);
        let mut app = crate::app::TakViewerApp::build(&ctx, None, vec![], None, None);
        app.set_command_run();
        let clock = Instant::now();
        let run = |gl: &mut offscreen::Context, app: &mut crate::app::TakViewerApp, events| {
            let start = Instant::now();
            let mut input = raw(window, scale);
            input.time = Some(clock.elapsed().as_secs_f64());
            input.events = events;
            app.raw_input_hook(&ctx, &mut input);
            let output = ctx.run(input, |ctx| {
                app.frame(ctx);
                retire_gpu(ctx);
            });
            gl.draw(&ctx, output);
            ms_since(start)
        };
        let startup: Vec<_> = (0..3).map(|_| run(gl, &mut app, vec![])).collect();
        // Measure opening with anatomy requested, then a separate off-to-on switch.
        app.bench_anatomy_enabled(enabled);
        let open = Instant::now();
        app.bench_open(&ctx, &paths[1..]);
        let mut opening = Vec::new();
        loop {
            opening.push(run(gl, &mut app, vec![]));
            let state = app.bench_state();
            if let Some(error) = state.error { return Err(error); }
            if state.markers_shown && state.views.len() == paths.len()-1 { break; }
            if open.elapsed().as_secs() > 60 { return Err("Missing marker frame or pane".into()); }
        }
        let open_ms = ms_since(open);
        app.bench_anatomy_enabled(false);
        while !app.bench_state().loaded || app.bench_state().analog_pending {
            run(gl, &mut app, vec![]);
            if open.elapsed().as_secs() > 60 { return Err("Incomplete open".into()); }
        }
        app.bench_drag_panels(paths[0].clone(), mode=="xray");
        app.bench_anatomy_graph(clock.elapsed().as_secs_f64());
        app.bench_anatomy_enabled(false);
        for _ in 0..4 { run(gl, &mut app, vec![]); }
        let start = Instant::now();
        app.bench_anatomy_enabled(enabled);
        let mut switching = Vec::new();
        let phase = std::env::var("TAK_ANATOMY_PROBE_START").unwrap_or_default();
        let join = matches!(phase.as_str(), "join" | "play-now");
        let mut shown = None;
        let mut direct = None;
        let mut stopped = None;
        let mut visible = Vec::new();
        loop {
            switching.push(run(gl, &mut app, vec![]));
            let (_,_,status) = app.bench_anatomy_frame()?;
            if enabled && (join || phase == "ready" || phase == "first") {
                let now = ms_since(start);
                visible.push((now, status, app.bench_frame_index()));
                if status.shown && shown.is_none() {
                    shown = Some(now);
                    if phase == "play-now" { app.bench_anatomy_play(true, clock.elapsed().as_secs_f64()); }
                }
                if status.shown && status.direct && direct.is_none() { direct = Some(now); }
                if phase == "play-now" && stopped.is_none() && shown.is_some_and(|t| now-t >= 1000.) {
                    app.bench_anatomy_play(false, clock.elapsed().as_secs_f64());
                    stopped = Some(now);
                }
                if join && ((direct.is_some() && (phase == "join" || stopped.is_some())) || now > 6000.) {
                    return Ok(json!({"case":phase,"first_ms":shown,"direct_ms":direct,"stop_ms":stopped,
                        "trace":visible,"frames_ms":switching,"misses":0}));
                }
                if phase == "first" && shown.is_some() { break; }
                if phase == "ready" && status.direct && status.exact { break; }
                if now > 6000. { return Err(format!("No {phase} frame")); }
                std::thread::sleep(Duration::from_millis(2));
                continue;
            }
            if !enabled || status.exact { break; }
            if start.elapsed().as_secs() > 10 { return Err("Missing exact first anatomy".into()); }
        }
        let first = ms_since(start);
        let (rect,_,_) = app.bench_anatomy_frame()?;
        let from = rect.center();
        let button = |pos, pressed| Event::PointerButton {
            button: PointerButton::Secondary, pos, pressed, modifiers: Default::default(),
        };
        let pos = |i| from + vec2(8. + turn(i) - turn(0), 0.);
        let mut engage = Vec::new();
        if turns {
            engage.push(run(gl, &mut app, vec![Event::PointerMoved(from), button(from, true)]));
            engage.push(run(gl, &mut app, vec![Event::PointerMoved(pos(0))]));
        }
        if zooms { engage.push(run(gl, &mut app, vec![Event::PointerMoved(from)])); }
        let (_,mut expected,_) = app.bench_anatomy_frame()?;
        let mut times = Vec::with_capacity(moves);
        let mut samples = Vec::with_capacity(moves);
        let mut stamps = Vec::with_capacity(moves);
        let mut indices = Vec::with_capacity(moves);
        let mut misses = 0;
        let mut distinct = 0;
        let mut lines = 0;
        let mut lags = Vec::with_capacity(moves);
        let mut last = 0;
        let origin = Instant::now();
        if plays { app.bench_anatomy_play(true,clock.elapsed().as_secs_f64()); }
        for i in 1..=moves {
            if pace {
                let due = origin + Duration::from_millis(i as u64 * 10);
                if let Some(wait) = due.checked_duration_since(Instant::now()) {
                    std::thread::sleep(wait);
                }
            }
            let wheel = notch(i).filter(|_| zooms);
            let events = if turns {
                vec![Event::PointerMoved(pos(i))]
            } else if let Some(y) = wheel {
                vec![Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: vec2(0., y), modifiers: Default::default() }]
            } else {
                vec![]
            };
            times.push(run(gl, &mut app,events));
            stamps.push(ms_since(origin));
            indices.push(app.bench_frame_index());
            let (_,camera,status) = app.bench_anatomy_frame()?;
            if turns { expected.orbit(pos(i).x - pos(i-1).x, 0.); }
            misses += usize::from((camera.yaw-expected.yaw).abs() > 0.00001);
            // Every notch must be in the very next picture.
            misses += usize::from(wheel.is_some_and(|y| (expected.distance - camera.distance) * y <= 0.));
            expected = camera;
            if status.shown && status.sequence != last {
                last = status.sequence;
                distinct += 1;
            }
            samples.push(status);
            lags.push(app.bench_pose_lag().filter(|_| enabled && status.shown));
            lines += usize::from(enabled && app.bench_gap_lines_ready());
        }
        let seconds = origin.elapsed().as_secs_f64();
        let key = format!("app-{}-{mode}-{action}",paths.len()-1);
        let motion = gl.image();
        // Readback is separate from the timed sequence. Measure settling from last change.
        let settle = origin + Duration::from_secs_f64(seconds);
        if plays { app.bench_anatomy_play(false,clock.elapsed().as_secs_f64()); }
        let mut released = Vec::new();
        let mut visible_on_release = Vec::new();
        loop {
            let events = if turns && released.is_empty() { vec![button(pos(moves), false)] } else { vec![] };
            released.push(run(gl, &mut app,events));
            let state = app.bench_anatomy_frame()?.2;
            visible_on_release.push(state.shown);
            if !enabled || state.exact { break; }
            if settle.elapsed().as_secs() > 10 { return Err(format!("{key} did not settle")); }
        }
        let settle_ms = ms_since(settle);
        if enabled {
            save(out, &format!("{key}-moving.png"), &motion)?;
            save(out, &format!("{key}-rest.png"), &gl.image())?;
        }
        let mut result = frame_stats(&times);
        result["case"] = json!(key);
        result["open_ms"] = json!(open_ms);
        result["startup_ms"] = json!(startup);
        result["visible_on_release"] = json!(visible_on_release);
        result["open_frames"] = json!(opening);
        result["first_ms"] = json!(first);
        if !phase.is_empty() {
            result["body_first_ms"] = json!(shown);
            result["body_direct_ms"] = json!(direct);
        }
        result["switch"] = frame_stats(&switching);
        result["engage"] = json!(engage);
        result["released"] = frame_stats(&released);
        result["settle_ms"] = json!(settle_ms);
        result["timestamps_ms"] = json!(stamps);
        result["frame_indices"] = json!(indices);
        result["advances"] = json!(indices.windows(2).filter(|w| w[0] != w[1]).count());
        result["misses"] = json!(misses);
        result["shown"] = json!(samples.iter().filter(|s| s.shown).count());
        result["current"] = json!(samples.iter().filter(|s| s.exact).count());
        result["direct"] = json!(samples.iter().filter(|s| s.direct).count());
        result["paint_hz"] = json!(distinct as f64 / seconds);
        result["age_frames"] = json!(samples.iter().map(|s| s.age_frames).max());
        result["age_ms"] = json!(samples.iter().map(|s| s.age_ms).fold(0., f64::max));
        result["camera_steps"] = json!(samples.iter().map(|s| s.camera_steps).max());
        result["max_px"] = json!(samples.iter().map(|s| s.deviation_px).fold(0., f32::max));
        result["samples"] = json!(samples);
        result["gap_lines_ready"] = json!(lines);
        // Frame of the shown body, ankle and wrist markers off by mm, any marker off by mm.
        result["pose_lag"] = json!(lags);
        println!("{key} mean {} max {} step {} missed {misses} shown {} rate {} settle {settle_ms:.2}",
            result["mean_ms"],result["max_ms"],result["neighbor_ms"],result["shown"],result["paint_hz"]);
        Ok(result)
    }

    /// The frame of picture `i` of a way through the take, 100 pictures a second.
    fn way(name: &str, i: i64, first: i64, last: i64) -> Option<i64> {
        let (all, middle) = (last - first, first + (last - first) / 2);
        match name {
            // Drag the time bar over the whole take in 2 s, and back.
            "sweep" if i < 400 => Some(first + all * (if i < 200 { i } else { 399 - i }) / 199),
            // Shake it around one place, 3 s to each side at the most.
            "shake" if i < 400 => Some(middle + ((i as f64 / 16.).sin() * 300.) as i64),
            // Hold an arrow key: 30 steps a second.
            "hold" if i < 300 => Some(middle + i * 3 / 10),
            _ => None,
        }
    }

    #[test]
    fn ways_stay_in_the_take_and_end() {
        for name in ["sweep", "shake", "hold"] {
            let frames: Vec<_> = (0..1000).map_while(|i| way(name, i, 5, 4766)).collect();
            assert!(frames.iter().all(|f| (5..=4766).contains(f)) && frames.len() < 1000, "{name}");
        }
        assert_eq!((way("sweep", 0, 5, 4766), way("sweep", 199, 5, 4766)), (Some(5), Some(4766)));
    }

    /// Far jumps, drags of the time bar and fast playback: is the body there with the markers?
    /// `fresh` starts right after the first body, otherwise after poses for the whole take.
    fn seek_case(gl: &mut offscreen::Context, paths: &[PathBuf], names: &[&str], fresh: bool,
        size: [usize; 2], scale: f32) -> Result<Vec<Value>, String> {
        use std::time::Duration;
        let window = Rect::from_min_size(Pos2::ZERO, vec2(size[0] as f32, size[1] as f32) / scale);
        let ctx = egui::Context::default();
        #[cfg(windows)]
        device_started(&ctx, &gl.gl);
        let mut app = crate::app::TakViewerApp::build(&ctx, None, vec![], None, None);
        app.set_command_run();
        let clock = Instant::now();
        let mut due = Instant::now();
        // One picture each 10 ms at the most. Returns its end and its own time.
        let mut run = |app: &mut crate::app::TakViewerApp| {
            if let Some(wait) = due.checked_duration_since(Instant::now()) { std::thread::sleep(wait); }
            due = Instant::now() + Duration::from_millis(10);
            let start = Instant::now();
            let mut input = raw(window, scale);
            input.time = Some(clock.elapsed().as_secs_f64());
            app.raw_input_hook(&ctx, &mut input);
            let output = ctx.run(input, |ctx| {
                app.frame(ctx);
                retire_gpu(ctx);
            });
            gl.draw(&ctx, output);
            ms_since(start)
        };
        run(&mut app);
        app.bench_open(&ctx, &paths[1..]);
        let open = Instant::now();
        while !app.bench_state().loaded || app.bench_state().analog_pending {
            run(&mut app);
            if open.elapsed().as_secs() > 60 { return Err("Incomplete open".into()); }
        }
        app.bench_drag_panels(paths[0].clone(), false);
        let start = Instant::now();
        while !app.bench_anatomy_frame()?.2.exact {
            run(&mut app);
            if start.elapsed().as_secs() > 20 { return Err("Missing first anatomy".into()); }
        }
        // The window's first trials of the graphics card belong to the opening.
        while !fresh && (!app.bench_poses_kept().0 || start.elapsed().as_secs() < 6) {
            run(&mut app);
            if start.elapsed().as_secs() > 90 { return Err("Poses are still missing".into()); }
        }
        let filled_ms = ms_since(start);
        let (first, last) = app.bench_frames();
        let mut results = Vec::new();
        for &name in names {
            let (mut times, mut late, mut gone) = (Vec::new(), Vec::new(), 0);
            let (mut shown, mut exact, mut never) = (Vec::new(), Vec::new(), 0);
            let mut note = |app: &crate::app::TakViewerApp, ms: f64| -> Result<bool, String> {
                times.push(ms);
                let status = app.bench_anatomy_frame()?.2;
                if status.shown { late.push(status.age_frames) } else { gone += 1 }
                Ok(status.shown)
            };
            if name == "jump" {
                let mut random = 12345_u64;
                for _ in 0..if fresh { 12 } else { 60 } {
                    random = random.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                    let frame = first + ((random >> 33) as i64) % (last - first + 1);
                    app.bench_seek(frame, clock.elapsed().as_secs_f64());
                    let (mut seen, mut done) = (None, None);
                    let mut spent = 0.;
                    for picture in 0..25 {
                        let ms = run(&mut app);
                        // Later pictures follow 10 ms apart, or later when one took longer.
                        spent = if picture == 0 { ms } else { f64::max(spent + ms, picture as f64 * 10. + ms) };
                        if note(&app, ms)? && seen.is_none() { seen = Some((picture, spent)); }
                        if done.is_none() && app.bench_anatomy_frame()?.2.exact { done = Some((picture, spent)); }
                    }
                    never += usize::from(seen.is_none());
                    shown.extend(seen);
                    exact.extend(done);
                }
            } else if let Some(speed) = name.strip_suffix('x') {
                let back = speed.strip_prefix('-');
                let speed: f64 = back.unwrap_or(speed).parse().map_err(|_| "speed")?;
                app.bench_seek(first + (last - first) / 2, clock.elapsed().as_secs_f64());
                app.bench_speed(speed, back.is_some(), clock.elapsed().as_secs_f64());
                for _ in 0..300 { let ms = run(&mut app); note(&app, ms)?; }
                app.bench_speed(1., false, clock.elapsed().as_secs_f64());
                app.bench_anatomy_play(false, clock.elapsed().as_secs_f64());
            } else {
                for i in 0.. {
                    let Some(frame) = way(name, i, first, last) else { break };
                    app.bench_seek(frame, clock.elapsed().as_secs_f64());
                    let ms = run(&mut app);
                    note(&app, ms)?;
                }
            }
            let mut result = frame_stats(&times);
            result["case"] = json!(format!("{}-{}-{name}", paths.len() - 1, if fresh { "fresh" } else { "filled" }));
            result["pictures"] = json!(times.len());
            result["gone"] = json!(gone);
            result["late"] = json!(late);
            result["shown_after"] = json!(shown);
            result["exact_after"] = json!(exact);
            result["never"] = json!(never);
            result["filled_ms"] = json!(filled_ms);
            result["kept"] = json!(app.bench_poses_kept().1);
            println!("{} pictures {} gone {gone} max {}", result["case"], times.len(), result["max_ms"]);
            results.push(result);
        }
        Ok(results)
    }

    fn look(gl: &mut offscreen::Context, out: &Path, model: &Arc<Model>) -> Result<(), String> {
        let mut full = (**model).clone();
        full.lighter.clear();
        let mut frame = Frame::new(model, Arc::new(Pose::rest(model)));
        for (name, source) in [("full", Arc::new(full)), ("rest", model.clone())] {
            let renderer = Renderer::new(source.clone());
            let ctx = egui::Context::default();
            for panes in [1, 4] {
                for mode in [Mode::Solid, Mode::Xray] {
                    frame.mode = mode;
                    let scenes: Vec<_> = (0..panes).map(|i| SceneFrame {
                        renderer: Renderer::new(source.clone()), frame: frame.clone(), original: frame.clone(),
                        file_id: i, frame_index: 0, activity: Default::default(), legs: Default::default(), decoration: None, pick_name: None,
                    }).collect();
                    let start = Instant::now();
                    loop {
                    let output = ctx.run(raw(screen(), 1.), |ctx| {
                        let painter = ctx.layer_painter(egui::LayerId::background());
                        let columns = if panes == 4 { 2 } else { 1 };
                        let size = screen().size() / columns as f32;
                        for i in 0..panes {
                            let origin = pos2((i % columns) as f32 * size.x, (i / columns) as f32 * size.y);
                            let rect = Rect::from_min_size(origin, size);
                            let camera = Camera {
                                distance: 2.8, yaw: 0.35, pitch: 0.2,
                                preset: [Preset::Perspective, Preset::Front, Preset::Left, Preset::Back][i],
                                ..Default::default()
                            };
                            let painter = painter.with_clip_rect(rect);
                            if name == "full" {
                                renderer.paint(&painter, &frame, &camera.view(rect), rect);
                            } else {
                                scenes[i].paint_live(&painter, &camera.view(rect), rect, 0, 100., None, false, false);
                            }
                        }
                    });
                    gl.draw(&ctx, output);
                    if name == "full" || scenes.iter().all(|s| s.status().exact) { break; }
                    if start.elapsed().as_secs() > 10 { return Err("Missing worker picture".into()); }
                    std::thread::sleep(std::time::Duration::from_millis(1));
                    }
                    let image = gl.image();
                    if image.pixels.iter().all(|p| *p == Color32::BLACK) {
                        return Err("Empty anatomy target".into());
                    }
                    save(out, &format!("{name}-{panes}-{mode:?}.png"), &image)?;
                }
            }
            gpu_destroy(&renderer, gl);
        }
        Ok(())
    }

    pub(super) fn measure(out: &Path, args: &[String]) -> Result<(), String> {
        let cold = Instant::now();
        let app = matches!(args[0].as_str(), "app" | "stress" | "view" | "long" | "seek");
        let (size, scale) = window_size(std::env::var("TAK_ANATOMY_PROBE_SIZE").ok().filter(|_| app).as_deref())?;
        let mut gl = offscreen::Context::new(size)?;
        // SAFETY: `gl` was just made and is current.
        let device = unsafe { gl.gl.get_parameter_string(glow::RENDERER) };
        // SAFETY: as above.
        let version = unsafe { gl.gl.get_parameter_string(glow::VERSION) };
        row(out, "device", &json!({"renderer": device, "version": version, "size": size, "scale": scale,
            "context_ms": ms_since(cold)}))?;
        let mut cases = Vec::new();
        if app {
            if !matches!(args.len(), 3 | 6) { return Err("app STATIC|- TAKE [TAKE TAKE TAKE]".into()); }
            let paths: Vec<_> = args[1..].iter().map(|arg| crate::storage::workspace::resolve_path(arg)).collect();
            if args[0] == "seek" {
                for names in [&["jump"][..], &["sweep"], &["8x"]] {
                    cases.extend(seek_case(&mut gl, &paths, names, true, size, scale)?);
                    row(out, "timing", &json!(cases))?;
                }
                let names = ["jump", "sweep", "shake", "hold", "2x", "4x", "8x", "-1x", "-8x"];
                cases.extend(seek_case(&mut gl, &paths, &names, false, size, scale)?);
                return row(out, "timing", &json!(cases));
            }
            // `view`: turning and wheel zoom, paused and while playing.
            if args[0] == "app" && matches!(std::env::var("TAK_ANATOMY_PROBE_START").as_deref(), Ok("join" | "play-now")) {
                let trace = app_case(&mut gl, out, &paths, "play", "solid", true, size, scale)?;
                return row(out, "timing", &json!([trace]));
            }
            // `long`: turning for 32 s of playback, longer than any store of poses made ahead.
            let actions: &[&str] = match args[0].as_str() {
                "view" => &["drag", "zoom", "both", "zoomplay"],
                "long" => &["long"],
                _ => &["drag", "play", "both"],
            };
            for &action in actions {
                // A take without a static (`-`) has no body to draw.
                let modes: &[&str] = if args[1] == "-" { &["off"] } else if action == "long" { &["solid"] } else { &["off", "solid", "xray"] };
                for &mode in modes {
                    cases.push(app_case(&mut gl,out,&paths,action,mode,args[0]!="stress",size,scale)?);
                    row(out,"timing",&json!(cases))?;
                }
            }
            if cases.iter().any(|case| case["misses"] != 0) { return Err("Lost camera moves".into()); }
            if cases.iter().any(|case| case["case"].as_str().is_some_and(|k|
                !k.ends_with("drag") && !k.ends_with("zoom") && case["advances"] == 0)) {
                return Err("Playback did not advance".into());
            }
            return Ok(());
        }
        if args[0] == "drag" {
            for xray in [false, true] {
                cases.push(drag(&mut gl, out, &args[1..], xray)?);
                row(out, "timing", &json!(cases))?;
            }
            if cases.iter().any(|case| case["misses"] != 0) { return Err("Lost drag moves".into()); }
            return Ok(());
        }
        let model = Arc::new(Model::bundled()?);
        if args[0] == "look" { return look(&mut gl, out, &model); }
        let profile = args[0] == "profile";
        for panes in [1, 4] {
            if profile && panes == 1 { continue; }
            for mode in [Mode::Solid, Mode::Xray] {
                let mut record = |action, stage| -> Result<(), String> {
                    cases.push(scene(&mut gl, out, &model, panes, mode, action, stage, profile)?);
                    row(out, "timing", &json!(cases))
                };
                if profile {
                    for stage in [Stage::Complete, Stage::NoBlend, Stage::Flat, Stage::VertexOnly,
                                  Stage::TargetsOnly, Stage::SkinOnly, Stage::Off] {
                        record("play", stage)?;
                    }
                } else {
                    for action in ["play", "drag", "both"] {
                        record(action, Stage::Complete)?;
                    }
                }
            }
        }
        Ok(())
    }
}

pub(crate) fn parse_output(args: &[String]) -> Result<&str, String> {
    let out = args.first().ok_or("Anatomy probe needs output directory")?;
    if args.get(1).is_some_and(|arg| arg=="motion") {
        if args.len()<5 || !args[2..4].iter().all(|p|tak_core::takm::is_takm_path(Path::new(p))) {
            return Err("Motion requires WALK.takm STATIC.takm FIRST:LAST [FIRST:LAST …]".into());
        }
        for interval in args[4..].iter().filter(|a| !a.starts_with("--")) {
            tak_core::frame_ranges::parse_colon(interval).ok_or("Use FIRST:LAST")?;
        }
    }
    Ok(out)
}

pub fn run(args: &[String]) -> Result<(), String> {
    let out = directory(parse_output(args)?)?;
    if args.get(1).is_some_and(|s| s == "paired") { return paired::run(&out,&args[2..]); }
    if args.get(1).is_some_and(|s| s == "samples") {
        if args.len()==5 { return quality::run(&out,&args[2..]); }
        if args.len()<5 || (args.len()-2)%3!=0 {return Err("samples STATIC TAKE FRAME".into());}
        for (i,case) in args[2..].chunks_exact(3).enumerate() {
            let dir = out.join(format!("frame{i}"));
            std::fs::create_dir(&dir).map_err(|e| e.to_string())?;
            quality::run(&dir,case)?;
        }
        return Ok(());
    }
    #[cfg(any(windows, target_os = "macos"))]
    if matches!(args.get(1).map(String::as_str), Some("bench" | "profile" | "drag" | "look" | "app" | "stress" | "view" | "long" | "seek")) {
        return bench::measure(&out, &args[1..]);
    }
    if args.get(1).is_some_and(|arg| arg == "motion") {
        #[cfg(target_os = "macos")]
        return motion(&out, &args[2..]);
        #[cfg(not(target_os = "macos"))]
        return Err("Motion readback requires macOS".into());
    }
    let (cross, cross_frame) = tests::crossing();
    let ctx = egui::Context::default();
    use_cpu(&ctx);
    let image = cpu_output(&ctx, tests::draw(&ctx, &cross, &cross_frame), [640, 320]);
    tests::verify(&image);
    save(&out, "crossing_cpu.png", &image)?;
    #[cfg(target_os = "macos")]
    if let Ok(mut gl) = offscreen::Context::new([640, 320]) {
        let ctx = egui::Context::default();
        gl.draw(&ctx, tests::draw(&ctx, &cross, &cross_frame));
        let image = gl.image();
        tests::verify(&image);
        save(&out, "crossing_gl.png", &image)?;
        gpu_destroy(&cross, &gl);
    }
    let started = Instant::now();
    let model = Arc::new(Model::bundled()?);
    let load_ms = ms_since(started);
    let renderer = Renderer::new(model.clone());
    let frame = Frame::new(&model, Arc::new(Pose::rest(&model)));
    let logical = Rect::from_min_size(Pos2::ZERO, vec2(624., 807.));
    let camera = Camera {
        pivot: v3(0., 0.9, 0.),
        distance: 2.8,
        ..Camera::default()
    };
    save(
        &out,
        "rest_cpu.png",
        &renderer.image(&frame, &camera.view(logical), logical, [1248, 1614]),
    )?;
    #[cfg(target_os = "macos")]
    if let Ok(mut gl) = offscreen::Context::new([1248, 1614]) {
        let ctx = egui::Context::default();
        let output = ctx.run(raw(logical, 2.), |ctx| {
            renderer.paint(
                &ctx.layer_painter(egui::LayerId::background()),
                &frame,
                &camera.view(logical),
                logical,
            )
        });
        gl.draw(&ctx, output);
        save(&out, "rest_gl.png", &gl.image())?;
        gpu_destroy(&renderer, &gl);
    }
    let mut rows: Vec<serde_json::Value> = Vec::new();
    #[cfg(target_os = "macos")]
    if let Ok(mut gl) = offscreen::Context::new([3200, 1920]) {
        let logical = Rect::from_min_size(Pos2::ZERO, vec2(1600., 960.));
        for panes in [1, 4] {
            for mode in ["off", "solid", "xray"] {
                let ctx = egui::Context::default();
                let mut frame = frame.clone();
                frame.mode = if mode == "xray" {
                    Mode::Xray
                } else {
                    Mode::Solid
                };
                let mut times = Vec::new();
                for i in 0..65 {
                    if mode != "off" {
                        let mut pose = (*frame.pose).clone();
                        for m in &mut pose.matrices {
                            m[0][3] = (i as f32 * 0.1).sin() * 0.01;
                        }
                        frame.pose = Arc::new(pose);
                    }
                    let start = Instant::now();
                    let output = ctx.run(raw(logical, 2.), |ctx| {
                        atlas_scene(
                            ctx,
                            logical,
                            panes,
                            (mode != "off").then_some((&renderer, &frame)),
                        )
                    });
                    gl.draw(&ctx, output);
                    if i >= 5 {
                        times.push(ms_since(start));
                    }
                }
                let stats = summary(&times);
                println!("anatomy {panes} {mode} {stats}");
                rows.push(serde_json::json!({"panes":panes,"mode":mode,"timing":stats}));
                save(&out, &format!("bench_{panes}_{mode}.png"), &gl.image())?;
                if mode != "off" {
                    gpu_destroy(&renderer, &gl);
                }
            }
        }
    }
    let receipt = serde_json::json!({"physical_px":[3200,1920],"load_ms":load_ms,
        "vertices":model.vertices.len(),"triangles":model.indices.len()/3,"joints":model.joints.len(),"structures":model.structures.len(),"measurements":rows});
    std::fs::write(
        out.join("timing.json"),
        serde_json::to_vec_pretty(&receipt).unwrap(),
    )
    .map_err(|e| e.to_string())?;
    if let Some(source) = args.get(1) {
        render_reference(&out, Path::new(source))?;
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn motion_bounds(spec: &str, first: i64, count: usize) -> Result<(i64, i64), String> {
    let (a, b) = spec.split_once(':').ok_or("Use FIRST:LAST")?;
    let a: i64 = a.parse().map_err(|_| "Invalid first frame")?;
    let b: i64 = b.parse().map_err(|_| "Invalid last frame")?;
    if a < first || b < a || b.checked_sub(first).is_none_or(|i| i as usize >= count) {
        return Err(format!("Motion interval {spec} outside the recording. Use {first} to {}.", first + count as i64 - 1));
    }
    Ok((a, b))
}

#[cfg(target_os = "macos")]
fn motion_presets(front: Vec3) -> [Preset; 3] {
    if front.x.abs() > front.z.abs() {
        if front.x >= 0. { [Preset::Left, Preset::Front, Preset::Right] }
        else { [Preset::Right, Preset::Back, Preset::Left] }
    } else if front.z >= 0. { [Preset::Back, Preset::Left, Preset::Front] }
    else { [Preset::Front, Preset::Right, Preset::Back] }
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn anatomy_motion_interval_and_camera_direction() {
    assert_eq!(motion_bounds("7:11", 5, 10).unwrap(), (7, 11));
    for bad in ["4:11", "7:15", "11:7", "7", "a:11"] {
        assert!(motion_bounds(bad, 5, 10).is_err());
    }
    assert_eq!(motion_presets(v3(1., 0., 0.)), [Preset::Left, Preset::Front, Preset::Right]);
    assert_eq!(motion_presets(v3(0., 0., -1.)), [Preset::Front, Preset::Right, Preset::Back]);
}

/// Exchange sample assignments between existing labels at one frame.
#[cfg(target_os = "macos")]
fn exchange_points(take: &mut tak_core::tak::Take, number: i64, pairs: &str) -> Result<(), String> {
    use tak_core::tak::MarkerKind;
    let number = u32::try_from(number).map_err(|e| e.to_string())?;
    for pair in pairs.split(',').filter(|pair| !pair.is_empty()) {
        let (a, b) = pair.split_once('=').ok_or("Use marker=marker")?;
        let locate = |name| {
            let mut responses = take.trajectories.iter().enumerate()
                .filter(|(_, t)| t.kind == MarkerKind::Template && t.name == name);
            let (index, track) = responses.next().ok_or_else(|| format!("No marker {name}. See trajectories[].name in --dump FILE OUT.json"))?;
            if responses.next().is_some() { return Err(format!("Ambiguous marker {name}")); }
            Ok((index, track.frames.binary_search(&number).ok()))
        };
        let (a, i) = locate(a)?;
        let (b, j) = locate(b)?;
        let value = |track: usize, at: Option<usize>| at.map(|i| take.trajectories[track].xyz[i]);
        let (old_a, old_b) = (value(a, i), value(b, j));
        for (track, at, point) in [(a, i, old_b), (b, j, old_a)] {
            let t = &mut take.trajectories[track];
            let mut frames = t.frames.to_vec();
            let mut xyz = t.xyz.to_vec();
            match (at, point) {
                (Some(i), Some(p)) => xyz[i] = p,
                (Some(i), None) => {
                    frames.remove(i);
                    xyz.remove(i);
                }
                (None, Some(p)) => {
                    let i = frames.partition_point(|&f| f < number);
                    frames.insert(i, number);
                    xyz.insert(i, p);
                }
                (None, None) => continue,
            }
            t.frames = frames.into();
            t.xyz = xyz.into();
        }
    }
    Ok(())
}

/// Exercise fitted frames in the shared GL renderer with fixed interval cameras.
#[cfg(target_os = "macos")]
fn motion(out: &Path, args: &[String]) -> Result<(), String> {
    use tak_core::{anatomy::take, tak::{self, MarkerKind}, view_data::ViewData};
    if args.len() < 3 || !args[..2].iter().all(|p| tak_core::takm::is_takm_path(Path::new(p))) {
        return Err("Motion requires WALK.takm STATIC.takm FIRST:LAST [FIRST:LAST …]".into());
    }
    let mut walk = tak::read_take(Path::new(&args[0])).map_err(|e| e.to_string())?;
    let still = Path::new(&args[1]);
    let variants = args[2..].iter().filter_map(|arg| arg.strip_prefix("--exchange="));
    let control = args[2..].iter().find_map(|arg| arg.strip_prefix("--control="));
    let diagnostic = variants.clone().next().is_some() || control.is_some();
    if let Some(pairs) = control {
        let (first, last) = motion_bounds(&args[2], walk.start_frame, walk.frame_count())?;
        if first != last { return Err("A control requires a single frame".into()); }
        exchange_points(&mut walk, first, pairs)?;
    }
    let control = take::prepare(&walk, Some(still), None, None, || false)?;
    let control_data = ViewData::build(walk.clone());
    let subject = &control.calibration.subject;
    let renderer = Renderer::new(subject.model.clone());
    let size = [1920, 640];
    let logical = Rect::from_min_size(Pos2::ZERO, vec2(1920., 640.));
    let mut gl = offscreen::Context::new(size)?;
    let ctx = egui::Context::default();
    let mut intervals = Vec::new();
    let mut receipts = Vec::new();
    for spec in args[2..].iter().filter(|arg| !arg.starts_with("--")) {
        let (first, last) = motion_bounds(spec, control.first, control.frames.len())?;
        let mut min = v3(f32::INFINITY, 0., f32::INFINITY);
        let mut max = v3(f32::NEG_INFINITY, 0., f32::NEG_INFINITY);
        let points = control_data.markers.iter().filter(|m| m.kind == MarkerKind::Template);
        for marker in points {
            for f in first..=last {
                if let Some(p) = marker.position(f).filter(|p| p.is_finite()) {
                    min = v3(min.x.min(p.x), min.y.min(p.y), min.z.min(p.z));
                    max = v3(max.x.max(p.x), max.y.max(p.y), max.z.max(p.z));
                }
            }
        }
        if !min.is_finite() || !max.is_finite() { return Err("No template markers in interval".into()); }
        min = min - v3(0.14, 0.04, 0.14);
        max = max + v3(0.14, 0.17, 0.14);
        let sample = &control.frames[(first - control.first) as usize];
        let marker = |name| sample.markers.get(name).map(|p| Vec3::from_arr(p.map(|v| v as f32)));
        let front = match (marker("LASI"), marker("RASI"), marker("LPSI"), marker("RPSI")) {
            (Some(a), Some(b), Some(c), Some(d)) => a + b - c - d,
            _ => v3(0., 0., 1.),
        };
        let cameras = motion_presets(front).map(|preset| {
            let mut camera = Camera { preset, ..Camera::default() };
            camera.fit_box(min, max, 1.);
            camera
        });
        let mut cases = vec![("baseline", "")];
        for variant in variants.clone() {
            let (name, pairs) = variant.split_once(':').ok_or("Use exchange NAME:MARKER=MARKER")?;
            if first != last || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') || name.is_empty() {
                return Err("An exchange needs a single frame and an alphanumeric name".into());
            }
            cases.push((name, pairs));
        }
        for (name, pairs) in cases {
            let (edited_prepared, edited_data);
            let (prepared, data) = if pairs.is_empty() {
                (&control, &control_data)
            } else {
                let mut edited = walk.clone();
                exchange_points(&mut edited, first, pairs)?;
                edited_prepared = take::prepare(&edited, Some(still), None, Some(control.calibration.clone()), || false)?;
                edited_data = ViewData::build(edited);
                (&edited_prepared, &edited_data)
            };
            let mut counts = Vec::new();
            let exchanged: Vec<_> = pairs.split([',', '=']).filter(|n| !n.is_empty()).collect();
            for frame_index in (first..=last).step_by(2) {
                let frame = super::driver::complete(prepared, frame_index, &renderer.catalog);
                let n = frame.pose.visible.iter().filter(|&&v| v).count();
                counts.push(serde_json::json!({"frame": frame_index, "visible_joints": n}));
                if diagnostic {
                    let i = (frame_index - prepared.first) as usize;
                    let fitted = subject.pose(&prepared.frames[i]);
                    let observed: std::collections::BTreeMap<_, _> = data.markers.iter()
                        .filter(|m| m.kind == MarkerKind::Template)
                        .filter_map(|m| {
                            let p = m.position(frame_index)?;
                            Some((&m.name, [p.x, p.y, p.z]))
                        })
                        .collect();
                    receipts.push(serde_json::json!({"case":name,"pairs":pairs,"frame":frame_index,
                        "sample":prepared.frames[i],"pose":fitted.pose,"places":fitted.places,
                        "observed":observed,
                        "foot_points":subject.foot_check_points(&fitted)}));
                }
                let output = ctx.run(raw(logical, 1.), |ctx| {
                    let root = ctx.layer_painter(egui::LayerId::background());
                    for (i, camera) in cameras.iter().enumerate() {
                        let pane = Rect::from_min_size(pos2(i as f32 * 640., 0.), vec2(640., 640.));
                        let painter = root.with_clip_rect(pane);
                        painter.rect_filled(pane, 0., Color32::from_gray(28));
                        let view = camera.view(pane);
                        let center = v3(camera.pivot.x, 0., camera.pivot.z);
                        let origin = center - view.right * center.dot(view.right);
                        // A world-anchored floor and quarter-metre ticks show any foot sliding.
                        let radius = camera.distance * (camera.fov_y * 0.5).tan();
                        let along = center.dot(view.right);
                        for tick in ((along - radius) * 4.).floor() as i32..=((along + radius) * 4.).ceil() as i32 {
                            let p = origin + view.right * (tick as f32 * 0.25);
                            if let Some((a, b)) = view.project_segment(p, p + v3(0., 0.025, 0.)) {
                                painter.line_segment([a, b], Stroke::new(1.0_f32, Color32::from_gray(80)));
                            }
                        }
                        if let Some((a, b)) = view.project_segment(center - view.right * radius, center + view.right * radius) {
                            painter.line_segment([a, b], Stroke::new(1.0_f32, Color32::from_gray(80)));
                        }
                        renderer.paint(&painter, &frame, &view, pane);
                        for stick in &data.sticks {
                            let a = stick.a.iter().find_map(|&m| data.markers[m].position(frame_index));
                            let b = stick.b.iter().find_map(|&m| data.markers[m].position(frame_index));
                            if let (Some(a), Some(b)) = (a, b) {
                                if let Some((a, b)) = view.project_segment(a, b) {
                                    painter.line_segment([a, b], Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(180, 220, 230, 75)));
                                }
                            }
                        }
                        for marker in data.markers.iter().filter(|m| m.kind == MarkerKind::Template) {
                            if let Some((p, _)) = marker.position(frame_index).and_then(|p| view.project(p)) {
                                let is_head = diagnostic && ["LFHD", "RFHD", "LBHD", "RBHD"].contains(&marker.name.as_str());
                                let moved = exchanged.contains(&marker.name.as_str());
                                let color = if is_head && marker.name.ends_with("FHD") { Color32::YELLOW }
                                    else if is_head { Color32::LIGHT_BLUE }
                                    else if moved { Color32::YELLOW }
                                    else { Color32::from_rgba_unmultiplied(180, 220, 230, 170) };
                                painter.circle_filled(p, if is_head || moved { 3. } else { 2. }, color);
                                if moved && !is_head {
                                    painter.text(p + vec2(4., -3.), egui::Align2::LEFT_BOTTOM,
                                        &marker.name, egui::FontId::proportional(11.), color);
                                }
                            }
                        }
                        painter.text(pane.left_top() + vec2(10., 10.), egui::Align2::LEFT_TOP,
                            format!("{}  |  {}", ["Back", "Side", "Front"][i], frame_index),
                            egui::FontId::proportional(15.), Color32::LIGHT_GRAY);
                    }
                });
                gl.draw(&ctx, output);
                let file = if diagnostic { format!("{name}.png") } else { format!("f{frame_index:06}.png") };
                save(out, &file, &gl.image())?;
            }
            intervals.push(serde_json::json!({"first": first, "last": last, "frames": counts}));
        }
    }
    gpu_destroy(&renderer, &gl);
    if diagnostic {
        let joints: Vec<_> = subject.model.joints.iter().map(|j| &j.name).collect();
        let result = serde_json::json!({"cases":receipts,"joints":joints,
            "standing":subject.standing_sample(),"standing_pose":subject.standing_pose().pose,
            "head_attachments":subject.head_check_points()});
        std::fs::write(out.join("exchanges.json"), serde_json::to_vec(&result).unwrap()).map_err(|e| e.to_string())?;
    }
    std::fs::write(out.join("motion.json"), serde_json::to_vec_pretty(&intervals).unwrap())
        .map_err(|e| e.to_string())
}

struct Window {
    out: PathBuf,
    panes: usize,
    state: Option<(Arc<Renderer>, Frame)>,
    last: Option<Instant>,
    times: Vec<WindowFrame>,
    gpu_timings: Arc<Mutex<Vec<gpu::Timing>>>,
    paint_end: Arc<Mutex<Option<Instant>>>,
    pose_copy_ms: f64,
    update_ms: f64,
    count: usize,
}

#[derive(serde::Serialize)]
struct WindowFrame {
    frame: usize,
    elapsed_ms: f64,
    pose_copy_ms: f64,
    update_ms: f64,
    paint_end_ms: Option<f64>,
    post_draw_to_next_update_ms: Option<f64>,
    panes: Vec<gpu::Timing>,
}

impl Window {
    fn write_timing(&self) {
        let timed: Vec<_> = self.times.iter().filter(|row| (10..130).contains(&row.frame))
            .map(|row| row.elapsed_ms).collect();
        if timed.is_empty() { return; }
        let mut stats = summary(&timed);
        let first = |test: fn(&gpu::Timing) -> bool| self.times.iter()
            .find(|row| row.panes.iter().any(test)).map(|row| row.frame);
        stats["first_use"] = serde_json::json!({
            "program_buffer_and_texture_build_frame": first(|pane| pane.built),
            "first_target_allocation_frame": first(|pane| pane.target_allocated),
            "first_pose_upload_frame": first(|pane| pane.pose_uploaded),
            "first_palette_upload_frame": first(|pane| pane.palette_uploaded),
        });
        stats["timed_frames"] = serde_json::json!([10, 129]);
        stats["trace"] = serde_json::json!(&self.times);
        if let Err(error) = std::fs::write(self.out.join("window_timing.json"),
            serde_json::to_vec_pretty(&stats).unwrap()) {
            eprintln!("Anatomy timing: {error}");
        }
    }
}

impl eframe::App for Window {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        let now = Instant::now();
        if let Some(last) = self.last.replace(now) {
            let end = self.paint_end.lock().unwrap().take();
            self.times.push(WindowFrame {
                frame: self.count,
                elapsed_ms: now.duration_since(last).as_secs_f64() * 1000.,
                pose_copy_ms: self.pose_copy_ms,
                update_ms: self.update_ms,
                paint_end_ms: end.map(|end| end.saturating_duration_since(last).as_secs_f64() * 1000.),
                post_draw_to_next_update_ms: end.map(|end| now.saturating_duration_since(end).as_secs_f64() * 1000.),
                panes: std::mem::take(&mut *self.gpu_timings.lock().unwrap()),
            });
        }
        self.count += 1;
        let copy_start = Instant::now();
        if let Some((_, frame)) = &mut self.state {
            let mut pose = (*frame.pose).clone();
            for m in &mut pose.matrices {
                m[0][3] = (self.count as f32 * 0.1).sin() * 0.01;
            }
            frame.pose = Arc::new(pose);
        }
        self.pose_copy_ms = ms_since(copy_start);
        atlas_scene(
            ctx,
            ctx.screen_rect(),
            self.panes,
            self.state.as_ref().map(|(r, f)| (r, f)),
        );
        let paint_end = self.paint_end.clone();
        ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("anatomy_timing_end")))
            .add(egui::PaintCallback {
                rect: ctx.screen_rect(),
                callback: Arc::new(eframe::egui_glow::CallbackFn::new(move |_, _| {
                    *paint_end.lock().unwrap() = Some(Instant::now());
                })),
            });
        self.update_ms = ms_since(now);
        if self.count == 130 {
            self.write_timing();
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot);
        }
        let image = ctx.input(|i| {
            i.events.iter().find_map(|event| match event {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        if let Some(image) = image {
            if let Err(error) = save(&self.out, "window.png", &image) {
                eprintln!("{error}");
            }
            self.write_timing();
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        ctx.request_repaint();
    }
    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        if let (Some((r, _)), Some(gl)) = (&self.state, gl) {
            if let Some(gpu) = r.gpu.lock().unwrap().take() {
                // SAFETY: eframe calls this with the context of the window current, the one that drew the body.
                unsafe {
                    gpu.destroy(gl);
                }
            }
        }
    }
}

pub(crate) fn valid_window(args: &[String]) -> bool {
    args.len() == 3 && matches!(args[1].as_str(), "1" | "4")
        && matches!(args[2].as_str(), "off" | "solid" | "xray")
}

pub fn window(args: &[String]) -> eframe::Result<()> {
    if !valid_window(args)
    {
        super::super::cli_exit(2, "--anatomy-window OUT 1|4 off|solid|xray");
    }
    let out = directory(&args[0]).unwrap_or_else(|e| super::super::cli_exit(2, &e));
    let panes = args[1].parse().unwrap();
    let gpu_timings = Arc::new(Mutex::new(Vec::new()));
    let state = (args[2] != "off").then(|| {
        let model = Arc::new(Model::bundled().unwrap_or_else(|e| super::super::cli_exit(1, &e)));
        let mut frame = Frame::new(&model, Arc::new(Pose::rest(&model)));
        if args[2] == "xray" {
            frame.mode = Mode::Xray;
        }
        (Renderer::with_timings(model, Some(gpu_timings.clone())), frame)
    });
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1600., 960.]),
        vsync: false,
        ..Default::default()
    };
    eframe::run_native(
        "Anatomy diagnostic",
        options,
        Box::new(move |_| {
            Ok(Box::new(Window {
                out,
                panes,
                state,
                last: None,
                times: Vec::new(),
                gpu_timings,
                paint_end: Arc::new(Mutex::new(None)),
                pose_copy_ms: 0.,
                update_ms: 0.,
                count: 0,
            }))
        }),
    )
}
