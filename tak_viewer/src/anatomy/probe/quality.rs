//! Marker-fitted panes without overlays. Same camera framing as a screenshot.
use super::*;

fn over_gray(p: Color32) -> [u8; 3] {
    let [r, g, b, a] = p.to_array();
    [r, g, b].map(|c| c.saturating_add(((28 * (255 - a as u16) + 127) / 255) as u8))
}

pub(super) fn run(out: &Path, args: &[String]) -> Result<(), String> {
    use tak_core::{anatomy::take, tak, view_data::ViewData};
    if args.len() != 3 {
        return Err("samples STATIC TAKE FRAME".into());
    }
    let index = args[2].parse::<i64>().map_err(|e| e.to_string())?;
    let take = tak::read_take(Path::new(&args[1])).map_err(|e| e.to_string())?;
    let prepared = take::prepare(&take, Some(Path::new(&args[0])), None, None, || false)?;
    if index < prepared.first || index - prepared.first >= prepared.frames.len() as i64 {
        return Err(format!("Frame {index} outside take. Use {} to {}.", prepared.first, prepared.first + prepared.frames.len() as i64 - 1));
    }
    let data = ViewData::build(take);
    let model = &prepared.calibration.subject.model;
    let renderer = Renderer::new(model.clone());
    let frame = driver::complete(&prepared, index, &renderer.catalog);
    let mut lo = v3(f32::INFINITY, 0., f32::INFINITY);
    let mut hi = v3(f32::NEG_INFINITY, 0., f32::NEG_INFINITY);
    for p in data.markers.iter().filter_map(|m| m.position(index)) {
        lo = v3(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
        hi = v3(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
    }
    let mut camera = Camera::default();
    let [w, h] = [914usize, 799];
    camera.frame_box(
        lo - v3(0.15, 0., 0.15),
        hi + v3(0.15, 0.15, 0.15),
        w as f32 / h as f32,
    );
    let pane = Rect::from_min_size(Pos2::ZERO, vec2(w as f32, h as f32));
    let view = camera.view(pane);
    let proj = Projection::new(&view, pane);
    let fingers: Vec<_> = model
        .cells
        .iter()
        .map(|c| {
            c.is_some_and(|i| {
                model.structures[i].joints.iter().any(|j| {
                    matches!(
                        model.joints[*j as usize].name.split('_').next(),
                        Some("index" | "middle" | "ring" | "little" | "thumb")
                    )
                })
            })
        })
        .collect();
    let mut rows = Vec::new();
    for (name, count, k) in [
        ("ref", 1, 4),
        ("old", 1, 1),
        ("filter", 2, 1),
        ("cpu4", 4, 1),
        ("cpu8", 8, 1),
    ] {
        let start = Instant::now();
        let (raw, ids) = cpu::diagnostic(model, &frame, proj, [w * k, h * k], count);
        let ms = start.elapsed().as_secs_f64() * 1000.;
        rows.push(serde_json::json!({"name":name,"ms":ms}));
        let mut image = ColorImage::new([w, h], Color32::BLACK);
        let mut mask = image.clone();
        for y in 0..h {
            for x in 0..w {
                let base = (y * w * k + x) * k;
                let mut sum = [0usize; 3];
                let (mut edge, mut finger) = (false, false);
                for dy in 0..k {
                    for dx in 0..k {
                        let i = base + dy * w * k + dx;
                        let rgb = over_gray(raw.pixels[i]);
                        for j in 0..3 {
                            sum[j] += rgb[j] as usize;
                        }
                        edge |= ids[i] != ids[base];
                        finger |= ids[i].is_some_and(|id| fingers[id as usize]);
                    }
                }
                let [r, g, b] = sum.map(|c| ((c + k * k / 2) / (k * k)) as u8);
                image.pixels[y * w + x] = Color32::from_rgb(r, g, b);
                mask.pixels[y * w + x] = Color32::from_rgb(255 * edge as u8, 255 * finger as u8, 0);
            }
        }
        save(out, &format!("{name}.png"), &image)?;
        if k == 4 {
            save(out, "borders.png", &mask)?;
        }
    }
    #[cfg(any(windows, target_os = "macos"))]
    {
        use eframe::glow::{self, HasContext};
        let mut gl = offscreen::Context::new([w, h])?;
        // SAFETY: the private context stays current for this diagnostic.
        let decision = unsafe {
            let mut trial = gpu::Gpu::new(&gl.gl, model, gpu::Stage::Complete)?;
            let close = View { focal_px: view.focal_px * 3., ..view };
            let result = trial.calibrate(&gl.gl, model, frame.clone(),
                [proj, Projection::new(&close, pane)], [w,h], None, || false);
            trial.destroy(&gl.gl);
            result
        };
        std::fs::write(out.join("device-choice.json"), decision.unwrap().1.to_string()).map_err(|e| e.to_string())?;
        let ctx = egui::Context::default();
        for count in [1, 2, 4, 8] {
            PROBE_SAMPLES.store(count, Ordering::Relaxed);
            SERVED.store(0, Ordering::Relaxed);
            let mut frames = vec![];
            for _ in 0..6 {
                let mut f = frame.clone();
                f.pose = Arc::new((*f.pose).clone());
                let start = Instant::now();
                let output = ctx.run(raw(pane, 1.), |ctx| {
                    let painter = ctx.layer_painter(egui::LayerId::background());
                    painter.rect_filled(pane, 0., Color32::from_gray(28));
                    renderer.paint(&painter, &f, &view, pane);
                });
                gl.draw(&ctx, output);
                frames.push(start.elapsed().as_secs_f64() * 1000.);
            }
            let actual = SERVED.load(Ordering::Relaxed);
            let error = unsafe { gl.gl.get_error() };
            if error != glow::NO_ERROR || actual == 0 {
                return Err(format!("GPU {count} failed {error}"));
            }
            save(out, &format!("gpu{count}.png"), &gl.image())?;
            rows.push(serde_json::json!({"name":format!("gpu{count}"),"actual":actual,"frames":frames}));
        }
        gpu_destroy(&renderer, &gl);
        PROBE_SAMPLES.store(0, Ordering::Relaxed);
    }
    std::fs::write(out.join("samples.json"), serde_json::to_vec(&rows).unwrap())
        .map_err(|e| e.to_string())?;
    Ok(())
}
