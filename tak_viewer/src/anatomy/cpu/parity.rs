use super::*;
use crate::model::camera::Camera;

// Compare the final pixel, including its depth and cell, with the original
// immediate shader. This covers ties, the perspective divide and pass order.
fn reference(model: &Model, frame: &Frame, projection: Projection, raster: &mut Raster) {
    let mut cache = Vertices {
        workers: 1,
        ..Default::default()
    };
    cache.project(model, &frame.pose, projection, false, None);
    for pass in passes(frame.mode) {
        for tri in model.indices.chunks_exact(3) {
            let cell = model.vertices[tri[0] as usize].structure;
            let Some(surface) = frame.surface(model, cell).filter(|s| pass.accepts(*s)) else {
                continue;
            };
            let get = |i: usize| cache.values[tri[i] as usize];
            if let (Some(a), Some(b), Some(c)) = (get(0), get(1), get(2)) {
                let slope = look::slope([a.sample, b.sample, c.sample]);
                clipped([a, b, c], |t| {
                    raster.triangle(t, surface, cell, pass.layer.is_some(), projection, slope, false);
                });
            }
        }
        for (dest, layer) in raster.color.iter_mut().zip(&mut raster.layer) {
            if let Some(src) = layer.take() {
                for k in 0..4 {
                    dest[k] = src[k] + dest[k] * (1. - src[3]);
                }
            }
        }
    }
}

#[test]
fn moving_atlas_preserves_pixel_depth_and_pick_at_every_width() {
    let model = Model::bundled().unwrap();
    let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(317., 249.));
    let mut pose = Pose::rest(&model);
    for matrix in &mut pose.matrices {
        matrix[0][3] += 0.013;
    }
    let mut frame = Frame::new(&model, Arc::new(pose));
    for mode in [Mode::Solid, Mode::Xray] {
        frame.mode = mode;
        let mut view = Camera::default().view(rect);
        if mode == Mode::Xray {
            view.focal_px *= 3.;
            // As a chosen muscle.
            let paint = &mut Arc::make_mut(&mut frame.paint)[0];
            paint.selected = true;
            paint.rgba[..3].copy_from_slice(&crate::anatomy::panel::BLUE);
        }
        // Own light and slanted lines take the same path in every painter.
        for (i, paint) in Arc::make_mut(&mut frame.paint).iter_mut().enumerate() {
            use crate::anatomy::muscle::Signal::*;
            let places = Places([Strength::Value(0.9), Strength::Missing, Strength::Value(0.1)]);
            paint.signal = [Off, NoElectrode, Gap, Value(0.4), places][i % 5];
        }
        let projection = Projection::new(&view, rect);
        let new = || {
            let mut raster = Raster::new([317., 249.], [9., 5.], [301, 239]);
            raster.smooth = false; // The scalar reference samples centers only.
            raster
        };
        let mut expected = new();
        reference(&model, &frame, projection, &mut expected);
        assert!(expected.hits.iter().any(Option::is_some));
        for workers in [1, 4, 8] {
            let mut actual = new();
            let mut cache = Vertices {
                workers,
                ..Default::default()
            };
            actual.render_list(&model, &frame, projection, false, None, &mut cache);
            assert_eq!(expected.hits, actual.hits);
            assert_eq!(expected.depth, actual.depth);
            assert_eq!(expected.color, actual.color);
        }
    }
}

#[test]
fn filtered_and_sampled_strips_match_single_worker_including_partial_last_row() {
    let (renderer, mut frame) = super::super::tests::crossing();
    let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(161., 157.));
    let projection = Projection::new(&Camera::default().view(rect), rect);
    for mode in [Mode::Solid, Mode::Xray] {
        frame.mode = mode;
        for samples in [2, 4, 8] {
            let render = |workers| {
                let mut raster = Raster::new([161., 157.], [0.; 2], [161, 157]);
                raster.samples = samples;
                raster.smooth = samples == 2;
                let mut cache = Vertices { workers, ..Default::default() };
                raster.render_list(&renderer.model, &frame, projection, false, None, &mut cache);
                raster
            };
            let expected = render(1);
            assert!(expected.hits.iter().any(Option::is_some));
            for workers in [2, 4, 8] {
                let actual = render(workers);
                assert_eq!(actual.hits, expected.hits);
                assert_eq!(actual.depth, expected.depth);
                assert_eq!(actual.color, expected.color);
            }
        }
    }
}

#[test]
fn windows_light_does_not_spawn_helpers_or_limit_later_full_pictures() {
    use Detail::*;
    assert_eq!(Light.workers(true, false), 1);
    assert_eq!(Light.workers(false, false), 0);
    for level in [Half, ThreeQuarters, Full] {
        assert_eq!(level.workers(true, false), 0);
        assert_eq!(level.workers(true, true), 1);
    }
}

#[test]
fn preview_uses_completed_cost_and_keeps_the_full_mesh_when_possible() {
    use Detail::*;
    let mut preview = Preview::default();
    let fast = Duration::from_millis(3);
    preview.record(Light, Duration::from_millis(8));
    for _ in 0..47 { preview.record(Light, fast); }
    assert_eq!(preview.level, Light); // A fast median hides the one slow reply.
    for (from, to) in [(Light,Half), (Half,ThreeQuarters), (ThreeQuarters,Full)] {
        for _ in 0..47 { preview.record(from, fast); }
        assert_eq!(preview.level, from);
        preview.record(from, fast);
        assert_eq!(preview.level, to);
    }
    preview.record(Full, Duration::from_millis(21));
    assert_eq!(preview.level, ThreeQuarters);
    preview.record(Full, LIMIT + Duration::from_nanos(1));
    assert_eq!(preview.level, Light);
    for _ in 0..95 { preview.record(Light, fast); }
    assert_eq!(preview.level, Light);
    preview.record(Light, fast);
    assert_eq!(preview.level, Half);
    assert_eq!(
        [Full, ThreeQuarters, Half, Light].map(|d| d.size(101)),
        [101, 76, 51, 51]
    );
}

#[test]
fn a_veil_becoming_solid_refreshes_contact_on_the_same_pose() {
    let model = Model::bundled().unwrap();
    let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(240., 180.));
    let projection = Projection::new(&Camera::default().view(rect), rect);
    let mut frame = Frame::new(&model, Arc::new(Pose::rest(&model)));
    frame.mode = Mode::Xray;
    let mut cache = Vertices::default();
    let render = |frame: &Frame, cache: &mut Vertices| {
        let mut raster = Raster::new([240., 180.], [0.; 2], [240, 180]);
        raster.render_list(&model, frame, projection, false, None, cache);
        raster
    };
    let before = render(&frame, &mut cache);
    let old = cache.contact.clone();
    for paint in Arc::make_mut(&mut frame.paint) {
        paint.selected = true;
    }
    let after = render(&frame, &mut cache);
    let fresh = render(&frame, &mut Vertices::default());
    assert_ne!(old, cache.contact);
    assert_ne!(before.color, after.color);
    assert_eq!(after.color, fresh.color);
    assert_eq!(after.depth, fresh.depth);
    assert_eq!(after.hits, fresh.hits);
}

#[test]
fn thin_depth_sample_keeps_all_four_corners_on_their_camera_rays() {
    let (_, frame) = super::super::tests::crossing();
    let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(560., 207.));
    let view = Camera::default().view(rect);
    let projection = Projection::new(&view, rect);
    let request = Request {
        file: 1, revision: None, index: 0, activity: Default::default(), frame, style: None, size: [560, 207],
        view, rect, projection, detail: Detail::Full, samples: 1, sequence: 0,
    };
    let mut raster = Raster::new([560., 207.], [0.; 2], request.size);
    // The last row is only seven pixels tall. None of the 1/5/10/20
    // pixel probes about its corners reach this center sample.
    let p = projection.clip(view.eye + view.forward * 3.);
    raster.depth[203 * 560 + 45] = p[2] / p[3];
    let grid = Grid::new(&request, &raster);
    assert_eq!(grid.triangles.len(), 6);
    assert_eq!(grid.checks.len(), 1);
    raster.depth[203 * 560 + 49] = p[2] / p[3];
    raster.color[203 * 560 + 50] = [0.1; 4];
    assert_eq!(Grid::new(&request, &raster).triangles.len(), 12);
    assert_eq!(raster.hits[203 * 560 + 50], None);
    for &i in &grid.triangles {
        let (point, uv) = grid.points[i as usize];
        let expected = egui::pos2(uv.x * 560., uv.y * 207.);
        assert!(view.project(point).unwrap().0.distance(expected) < 0.01);
    }
}
