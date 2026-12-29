use super::*;
use crate::model::camera::Preset;

#[test]
fn plate_reader_order_paints_one_head_above_loaded_plate() {
    let dir = tak_core::test_support::TempDir::new("plate_paint");
    let path = dir.join("pair.tak");
    std::fs::write(&path, tak_core::sample_tak::reversed_plate_take(false)).unwrap();
    let data = ViewData::build(tak_core::tak::read_take(&path).unwrap());
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
    let view = Camera { preset: Preset::Front, distance: 3.0, ..Camera::default() }.view(rect);
    let out = egui::Context::default().run(egui::RawInput { screen_rect: Some(rect), ..Default::default() }, |ctx| {
        let painter = ctx.layer_painter(egui::LayerId::background());
        let opts = SceneOptions { plate_light: true, ..Default::default() };
        plates(&painter, &view, &data, 0, Some(1), &opts);
    });
    let heads: Vec<_> = out.shapes.iter().filter_map(|item| match &item.shape {
        Shape::Mesh(m) => m.vertices.first().filter(|v| v.color == Color32::from_rgb(248,64,63)).map(|v| v.pos),
        _ => None,
    }).collect();
    assert_eq!(heads.len(), 1);
    assert!(heads[0].distance(view.project(v3(-0.4,0.55,0.0)).unwrap().0) < 0.01);
    let fills: Vec<_> = out.shapes.iter().filter_map(|item| match &item.shape {
        Shape::Path(p) => Some(p.fill), _ => None,
    }).collect();
    assert_ne!(fills[0], theme::PLATE_FILL);
    assert_eq!(fills[1], theme::PLATE_FILL);
}

#[test]
fn force_plate_light_changes_only_loaded_fill_and_numbers_need_no_signal() {
    let mut data = crate::model::views::sample_with_plates("in-memory", &["a"]);
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
    let view = Camera { preset: Preset::Top, distance: 2.0, ..Camera::default() }.view(rect);
    let draw = |data: &ViewData, frame, light, numbers| {
        let opts = SceneOptions { plate_light: light, plate_numbers: numbers, ..Default::default() };
        let out = egui::Context::default().run(egui::RawInput { screen_rect: Some(rect), ..Default::default() }, |ctx| {
            let painter = ctx.layer_painter(egui::LayerId::background());
            assert_eq!(plates(&painter, &view, data, frame, Some(0), &opts).len(), 2);
        });
        let mut fills = Vec::new();
        let mut lines = Vec::new();
        for item in out.shapes {
            match item.shape {
                Shape::Path(path) => fills.push(path.fill),
                Shape::Mesh(mesh) => lines.push(mesh.vertices[0].color),
                Shape::LineSegment { stroke, .. } => {
                    if let egui::epaint::ColorMode::Solid(color) = stroke.color { lines.push(color); }
                }
                _ => {}
            }
        }
        (fills, lines)
    };
    let (idle, edges) = draw(&data, 0, false, false);
    assert_eq!(idle, [theme::PLATE_FILL; 2]);
    assert_eq!(edges.iter().filter(|&&c| c == theme::PLATE_CHOSEN).count(), 4);
    assert_eq!(edges.iter().filter(|&&c| c == theme::PLATE_EDGE).count(), 8);
    let (lit, same_edges) = draw(&data, 0, true, false);
    assert_ne!(lit[0], idle[0]);
    assert_eq!(lit[1], idle[1]);
    assert_eq!(same_edges, edges);
    assert_eq!(draw(&data, 4, true, false).0, idle);
    data.analog_pending = true;
    data.plates.iter_mut().for_each(|plate| plate.fz = Default::default());
    assert!(draw(&data, 0, false, true).1.len() > edges.len());
}

#[test]
fn force_arrow_shaft_starts_at_pressure_center_and_cone_straddles_endpoint() {
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
    let view = Camera { preset: Preset::Front, distance: 2.0, ..Camera::default() }.view(rect);
    let start = v3(0.1, 0.4, 0.0);
    let end = v3(0.1, 1.2, 0.0);
    let out = egui::Context::default().run(egui::RawInput { screen_rect: Some(rect), ..Default::default() }, |ctx| {
        force_arrow(&ctx.layer_painter(egui::LayerId::background()), &view, start, end);
    });
    let Shape::LineSegment { points, .. } = &out.shapes[0].shape else { panic!("missing shaft") };
    let Shape::Mesh(mesh) = &out.shapes[1].shape else { panic!("missing cone") };
    assert_eq!(points[0], view.project(start).unwrap().0);
    let center = view.project(end).unwrap().0;
    assert!(mesh.vertices[0].pos.y < center.y && center.y < points[1].y);
    assert!(points[1].lerp(mesh.vertices[0].pos, 0.5).distance(center) < 0.001);
}

#[test]
fn orthographic_picking_and_box_selection_use_projected_points_and_depth() {
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
    let mut cam = Camera { preset: Preset::Front, ..Camera::default() };
    let positions = [v3(0.0, 1.0, 6.0), v3(0.0, 1.0, -6.0), v3(0.2, 1.2, 0.0)];
    for (preset, nearest) in [(Preset::Front, 0), (Preset::Back, 1)] {
        cam.preset = preset;
        let view = cam.view(rect);
        let projected: Vec<_> = positions.iter().enumerate().map(|(marker, &position)| {
            let (pos, depth) = view.project(position).unwrap();
            Projected { marker, pos, depth, radius: view.radius_px(MARKER_RADIUS_M, depth) }
        }).collect();
        assert_eq!(projected[0].pos, projected[1].pos);
        assert_eq!(pick(&projected, projected[0].pos), Some(nearest));
        let at = projected[2].pos;
        assert_eq!(pick_in_box(&projected, at - vec2(3.0, 3.0), at + vec2(3.0, 3.0)), (vec![2], Some(2)));
    }
}

#[test]
fn orthographic_plate_pick_rejects_edge_on_quads() {
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
    let corners = [v3(-1.0, 0.0, -1.0), v3(1.0, 0.0, -1.0), v3(1.0, 0.0, 1.0), v3(-1.0, 0.0, 1.0)];
    for (preset, hit) in [(Preset::Top, Some(9)), (Preset::Bottom, Some(9)), (Preset::Front, None)] {
        let cam = Camera { preset, ..Camera::default() };
        let view = cam.view(rect);
        let quad = PlateQuad { plate: 9, corners: corners.map(|p| view.project(p).unwrap().0) };
        assert_eq!(pick_plate(&[quad], view.project(v3(0.0, 0.0, 0.0)).unwrap().0), hit);
    }
}

#[test]
fn scene_modes_bound_trails_and_hide_selected_names_unless_hovered() {
    let selected: BTreeSet<_> = (0..100).rev().map(|m| m * 2).collect();
    assert_eq!(trail_markers(&selected).collect::<Vec<_>>(), [0, 2, 4, 6, 8, 10, 12, 14]);
    assert_eq!(TRAIL_MARKER_LIMIT as i64 * HISTORY_FRAMES, 2_000);
    for (selected, labeled) in [(false, false), (false, true), (true, false), (true, true)] {
        assert!(!show_marker_name(false, selected, labeled, false));
        assert!(show_marker_name(false, selected, labeled, true));
        assert_eq!(show_marker_name(true, selected, labeled, false), selected || labeled);
        assert!(show_marker_name(true, selected, labeled, true));
    }
}

#[test]
fn scene_modes_full_trail_geometry_stays_bounded_on_a_long_take() {
    let mut take = crate::model::views::sample_take("in-memory", &["a", "b", "c", "d", "e", "f", "g", "h", "i"]);
    take.end_frame = 1_000;
    for (m, trajectory) in take.trajectories.iter_mut().enumerate() {
        trajectory.frames = (0..=1_000).collect();
        trajectory.xyz = (0..=1_000).map(|f| [m as f32 / 10.0, 1.0, f as f32 / 1_000.0]).collect();
    }
    let data = ViewData::build(take);
    let ctx = egui::Context::default();
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
    let view = Camera::default().view(rect);
    let selected = (0..9).collect();
    let first_frame = 980;
    let started = std::time::Instant::now();
    for frame in first_frame..=data.end_frame {
        let out = ctx.run(egui::RawInput { screen_rect: Some(rect), ..Default::default() }, |ctx| {
            let painter = ctx.layer_painter(egui::LayerId::background());
            for marker in trail_markers(&selected) {
                history(&painter, &view, &data, marker, frame, HISTORY_FRAMES);
            }
        });
        let segments = out.shapes.iter().filter(|s| matches!(&s.shape, Shape::LineSegment { .. })).count();
        assert_eq!(segments, 2_000);
        let _ = ctx.tessellate(out.shapes, out.pixels_per_point);
    }
    let frames = data.end_frame - first_frame + 1;
    println!("full trails: {frames} frames × 2,000 segments, CPU build+tessellate avg {:.3} ms",
        started.elapsed().as_secs_f64() * 1_000.0 / frames as f64);
}
