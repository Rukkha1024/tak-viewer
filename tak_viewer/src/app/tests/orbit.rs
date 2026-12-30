use crate::app::*;
use super::support::*;

#[test]
fn orbit_consumes_each_move_keeps_other_pane_and_releases() {
    let ctx = egui::Context::default();
    let mut app = two_views(&ctx);
    let at = app.views[0].scene_rect.center();
    let before = app.views[0].cam;
    let other = app.views[1].cam;
    let button = |pos, pressed| egui::Event::PointerButton {
        pos, button: egui::PointerButton::Secondary, pressed, modifiers: Modifiers::NONE,
    };
    frame_with(&ctx, &mut app, vec![egui::Event::PointerMoved(at), button(at, true)]);
    for dx in [2., 4., 8., 10., 12., 10., 8., 6.] {
        let output = frame_with(&ctx, &mut app, vec![egui::Event::PointerMoved(at + egui::vec2(dx, 0.))]);
        if dx >= 6. {
            assert!((app.views[0].cam.yaw - (before.yaw - dx * crate::model::camera::ORBIT_SPEED)).abs() < 1e-5);
            assert!(!text_rects(&output, "b.tak").is_empty());
        }
        assert_eq!(app.views[1].cam, other);
    }
    let end = at + egui::vec2(6., 0.);
    frame_with(&ctx, &mut app, vec![button(end, false)]);
    let held = app.views[0].cam;
    frame_with(&ctx, &mut app, vec![egui::Event::PointerMoved(at)]);
    assert_eq!(held, app.views[0].cam);
    assert_eq!(app.views[1].cam, other);
}

#[test]
fn marker_gap_lines_turn_with_the_view() {
    let ctx = egui::Context::default();
    let mut app = two_views(&ctx);
    app.settings.scene.anatomy = true;
    let v = &mut app.views[0];
    let marker = v.data.as_ref().unwrap().markers[0].position(v.pb.frame).unwrap();
    let above = |m: f64| [marker.x as f64, marker.y as f64 + m, marker.z as f64];
    v.anatomy = Some(crate::anatomy::SceneFrame::sample(v.file_id, v.pb.frame));
    app.anatomy.driver = Some(crate::anatomy::driver::Driver::with_lines(v, vec![tak_core::anatomy::gap::Line {
        name: "M".into(), marker: above(0.), surface: above(0.2), usual_end: above(0.1),
    }]));
    // The marker's end of the line, only where the marker itself is now.
    let attached = |app: &TakViewerApp, out: &egui::FullOutput| {
        let v = &app.views[0];
        let (at, _) = v.cam.view(v.scene_rect).project(marker).unwrap();
        let ends: Vec<_> = out.shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::LineSegment { points, stroke }
                if stroke.color == egui::epaint::ColorMode::Solid(egui::Color32::from_rgb(234, 163, 56)) => Some(points[1]),
            _ => None,
        }).collect();
        assert!(ends.iter().all(|end| end.distance(at) < 0.1), "line at {ends:?}, marker at {at:?}");
        ends.len()
    };
    // A frame without the pose worker, which would look for a static of this made-up take.
    let frame = |app: &mut TakViewerApp, events| {
        for state in &mut app.marker_ui { state.pattern_painted_file = None; }
        frame_with(&ctx, app, events)
    };
    // The lines are still being worked out when the turn starts.
    let mut late = None;
    app.anatomy.driver.as_mut().unwrap().swap_lines(&mut late);
    let first = frame(&mut app, vec![]);
    assert_eq!(attached(&app, &first), 0, "no picture of the body yet, no lines to it");
    let start = Instant::now();
    while !app.views[0].anatomy.as_ref().unwrap().status().exact {
        assert!(start.elapsed().as_secs() < 20, "the anatomy never came");
        std::thread::sleep(std::time::Duration::from_millis(2));
        frame(&mut app, vec![]);
    }
    let at = app.views[0].scene_rect.center();
    let before = app.views[0].cam;
    frame(&mut app, vec![egui::Event::PointerMoved(at), egui::Event::PointerButton {
        pos: at, button: egui::PointerButton::Secondary, pressed: true, modifiers: Modifiers::NONE,
    }]);
    for i in 1..=5 {
        frame(&mut app, vec![egui::Event::PointerMoved(at - egui::vec2(8. * i as f32, 0.))]);
    }
    assert!(app.orbit.is_none(), "drawing the scene alone never asks for the late lines");
    app.anatomy.driver.as_mut().unwrap().swap_lines(&mut late);
    let mut turned = 0;
    for i in 1..=30 {
        let out = frame(&mut app, vec![egui::Event::PointerMoved(at + egui::vec2(8. * i as f32, 0.))]);
        turned += attached(&app, &out);
    }
    assert!(app.orbit.is_some() && app.views[0].cam != before);
    assert!(turned >= 25, "lines in {turned} of 30 turned pictures");
}

#[test]
fn marker_gap_lines_stay_away_from_a_body_far_behind() {
    let ctx = egui::Context::default();
    let mut app = two_views(&ctx);
    app.settings.scene.anatomy = true;
    for state in &mut app.marker_ui { state.pattern_painted_file = None; }
    frame_with(&ctx, &mut app, vec![]);
    let v = &mut app.views[0];
    let (frame, rect) = (v.pb.frame, v.scene_rect);
    let marker = v.data.as_ref().unwrap().markers[0].position(frame).unwrap();
    let above = |m: f64| [marker.x as f64, marker.y as f64 + m, marker.z as f64];
    let scene = crate::anatomy::SceneFrame::sample(v.file_id, frame);
    app.anatomy.driver = Some(crate::anatomy::driver::Driver::with_lines(v, vec![tak_core::anatomy::gap::Line {
        name: "M".into(), marker: above(0.), surface: above(0.2), usual_end: above(0.1),
    }]));
    v.anatomy = Some(scene);
    let lines = [0., 100., 110., 500.].map(|age_ms| {
        app.views[0].anatomy.as_ref().unwrap().show_late(age_ms);
        let out = ctx.run(egui::RawInput { screen_rect: Some(ctx.screen_rect()), ..Default::default() }, |ctx| {
            crate::app::scene_tab::draw_marker_gaps(app.anatomy.driver.as_ref(), &app.views[0], &app.settings.scene,
                frame, None, rect, false, &ctx.layer_painter(egui::LayerId::background()));
        });
        out.shapes.iter().filter(|s| matches!(&s.shape, egui::Shape::LineSegment { stroke, .. }
            if stroke.color == egui::epaint::ColorMode::Solid(egui::Color32::from_rgb(234, 163, 56)))).count()
    });
    assert_eq!(lines, [1, 1, 0, 0]);
}

#[test]
fn playback_can_start_during_an_orbit() {
    let ctx = egui::Context::default();
    let mut app = two_views(&ctx);
    let pos = app.views[0].scene_rect.center();
    frame_with(&ctx,&mut app,vec![egui::Event::PointerMoved(pos), egui::Event::PointerButton {
        pos, button: egui::PointerButton::Secondary, pressed: true, modifiers: Modifiers::NONE,
    }]);
    frame_with(&ctx,&mut app,vec![egui::Event::PointerMoved(pos + egui::vec2(8.,0.))]);
    assert!(app.orbit.is_some());
    let now = ctx.input(|i| i.time);
    app.views[0].pb.play(now);
    for i in 1..=3 {
        frame_with(&ctx,&mut app,vec![egui::Event::PointerMoved(pos + egui::vec2(8.+i as f32,0.))]);
    }
    assert!(app.orbit.is_none());
    assert_ne!(app.views[0].pb.frame, app.views[0].pb.first);
}
