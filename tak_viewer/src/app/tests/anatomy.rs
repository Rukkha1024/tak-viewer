use crate::app::*;
use super::support::*;
use super::close_wait_until;

#[test]
fn v2_capture_resize() {
    use crate::anatomy::{driver::Driver, SceneFrame};
    let ctx = egui::Context::default();
    let mut app = views_with_plates(&ctx, 1);
    app.settings.scene.anatomy = true;
    let v = &mut app.views[0];
    v.anatomy = Some(SceneFrame::sample(v.file_id, v.pb.frame));
    app.anatomy.driver = Some(Driver::with_lines(v, vec![]));
    let dir = tak_core::test_support::TempDir::new("v2_capture");
    app.start_menu_capture();
    let run = app.capture.as_mut().unwrap();
    run.plan.out = Some(dir.to_path_buf());
    let start = Instant::now();
    let mut requested = false;
    let mut replies = 0;
    let mut textures = crate::pictures::soft_render::Textures::default();
    loop {
        let size = if requested || replies > 0 { [630, 410] } else { [480, 360] };
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(size[0] as f32, size[1] as f32));
        let output = ctx.run(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ctx| {
            app.drive_capture(ctx, start.elapsed().as_secs_f64());
            egui::CentralPanel::default().show(ctx, |ui| app.scene_tab(ui, 0, false, None));
        });
        textures.set(&output.textures_delta);
        let scene = app.views[0].anatomy.as_ref().unwrap();
        if requested {
            let status = scene.status();
            let prim = ctx.tessellate(output.shapes, output.pixels_per_point);
            let image = crate::pictures::soft_render::paint(&prim, &textures, size, 1., egui::Color32::BLACK);
            let event = egui::Event::Screenshot { viewport_id: egui::ViewportId::ROOT, image: std::sync::Arc::new(image) };
            let _ = ctx.run(egui::RawInput { screen_rect: Some(screen), events: vec![event], ..Default::default() },
                |ctx| app.drive_capture(ctx, start.elapsed().as_secs_f64()));
            let run = app.capture.as_ref().unwrap();
            replies += 1;
            if replies == 1 {
                assert_eq!(run.records.len(), 0, "resized response was saved");
                assert_eq!(run.index, 0);
                assert_eq!(std::fs::read_dir(&*dir).unwrap().count(), 0);
            } else {
                assert!(status.shown && status.exact && !run.output_failed);
                assert_eq!(run.records.len(), 1);
                break;
            }
        }
        requested = output.viewport_output.values().any(|out| out.commands.iter().any(|c| matches!(c, egui::ViewportCommand::Screenshot)));
        assert!(start.elapsed() < Duration::from_secs(6));
        std::thread::sleep(Duration::from_millis(3));
    }
}

#[test]
fn v2_capture_rejects_three_stale_replies() {
    let ctx = egui::Context::default();
    let mut app = views_with_plates(&ctx, 1);
    let dir = tak_core::test_support::TempDir::new("stale_capture");
    app.start_menu_capture();
    app.capture.as_mut().unwrap().plan.out = Some(dir.to_path_buf());
    let mut replies = 0;
    for _ in 0..40 {
        let mut raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(480., 360.))),
            ..Default::default()
        };
        if app.capture.as_ref().unwrap().stage == 5 {
            let v = &mut app.views[0];
            match replies {
                0 => v.cam.orbit(15., 0.),
                1 => v.pb.frame += 1,
                _ => {}
            }
            let size = if replies < 2 { [480, 360] } else { [481, 360] };
            let image = egui::ColorImage::new(size, egui::Color32::BLACK);
            raw.events.push(egui::Event::Screenshot { viewport_id: egui::ViewportId::ROOT, image: image.into() });
            replies += 1;
        }
        let _ = ctx.run(raw, |ctx| app.drive_capture(ctx, 1.));
        if app.capture.is_none() { break; }
    }
    assert_eq!(replies, 3);
    assert!(app.capture.is_none() && app.error.is_some());
    assert_eq!(std::fs::read_dir(&*dir).unwrap().count(), 0);
}

#[test]
fn v2_painter_failure() {
    let ctx = egui::Context::default();
    let mut app = views_with_plates(&ctx, 1);
    app.settings.scene.anatomy = true;
    let v = &mut app.views[0];
    v.anatomy = Some(crate::anatomy::SceneFrame::sample(v.file_id, v.pb.frame));
    app.anatomy.driver = Some(crate::anatomy::driver::Driver::with_lines(v, vec![]));
    let (camera, frame) = (v.cam, v.pb.frame);
    let dir = tak_core::test_support::TempDir::new("stopped_capture");
    app.start_menu_capture();
    let run = app.capture.as_mut().unwrap();
    run.plan.views = vec![crate::pictures::capture::ViewPreset::Top];
    run.plan.out = Some(dir.to_path_buf());
    let draw = |app: &mut TakViewerApp| {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(480., 360.))),
            ..Default::default()
        };
        let _ = ctx.run(raw, |ctx| {
            app.drive_capture(ctx, 1.);
            egui::CentralPanel::default().show(ctx, |ui| app.scene_tab(ui, 0, false, None));
        });
    };
    let start = Instant::now();
    while app.capture.as_ref().unwrap().stage == 0 {
        assert!(start.elapsed() < Duration::from_secs(5));
        draw(&mut app);
    }
    assert_ne!(app.views[0].cam, camera);
    app.views[0].anatomy.as_ref().unwrap().stop_for_test();
    app.views[0].pb.frame += 1;
    draw(&mut app);
    assert!(app.capture.is_none() && app.error.is_some());
    assert_eq!((app.views[0].cam, app.views[0].pb.frame), (camera, frame));
    while !app.views[0].anatomy.as_ref().unwrap().status().exact {
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(4));
        draw(&mut app);
    }
    app.views[0].anatomy.as_ref().unwrap().stop_for_test();
    draw(&mut app);
    assert!(app.views[0].anatomy.as_ref().unwrap().painter_stopped());
}

#[test]
fn v2_drag_after_loss() {
    for lost in [vec![egui::Event::PointerGone, egui::Event::WindowFocused(false)],
                 vec![egui::Event::WindowFocused(false)], vec![egui::Event::PointerGone]] {
        check_drag_loss(lost);
    }
}

fn check_drag_loss(lost: Vec<egui::Event>) {
    use egui::{Event, PointerButton};
    let ctx = egui::Context::default();
    let mut app = two_views(&ctx);
    app.settings.scene.anatomy = true;
    let v = &mut app.views[0];
    v.anatomy = Some(crate::anatomy::SceneFrame::sample(v.file_id, v.pb.frame));
    app.anatomy.driver = Some(crate::anatomy::driver::Driver::with_lines(v, vec![]));
    let at = app.views[0].scene_rect.center();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600., 960.));
    let draw = |app: &mut TakViewerApp, events, focused| {
        for s in &mut app.marker_ui { s.pattern_painted_file = None; }
        let mut raw = egui::RawInput { screen_rect: Some(screen), focused, events, ..Default::default() };
        eframe::App::raw_input_hook(app, &ctx, &mut raw);
        let _ = ctx.run(raw, |ctx| app.frame(ctx));
    };
    let press = Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed: true, modifiers: Modifiers::NONE };
    let moved = |x| Event::PointerMoved(at + egui::vec2(x, 0.));
    draw(&mut app, vec![moved(0.), press.clone()], true);
    draw(&mut app, vec![moved(24.)], true);
    // Windows capture supplies a move beyond the client area even after CursorLeft.
    draw(&mut app, vec![Event::PointerGone, moved(2000.)], true);
    draw(&mut app, vec![moved(30.)], true);
    let back = app.views[0].cam.yaw;
    draw(&mut app, vec![moved(44.)], true);
    assert_ne!(back, app.views[0].cam.yaw);
    let focused = !lost.contains(&Event::WindowFocused(false));
    draw(&mut app, lost, focused);
    draw(&mut app, vec![Event::WindowFocused(true), moved(0.)], true);
    let yaw = app.views[0].cam.yaw;
    draw(&mut app, vec![moved(11.)], true);
    assert_eq!(yaw, app.views[0].cam.yaw);
    let start = Instant::now();
    while !app.views[0].anatomy.as_ref().unwrap().status().exact {
        assert!(start.elapsed() < Duration::from_secs(4));
        std::thread::sleep(Duration::from_millis(5));
        draw(&mut app, vec![], true);
    }
    draw(&mut app, vec![moved(0.), press], true);
    draw(&mut app, vec![moved(24.)], true);
    assert_ne!(yaw, app.views[0].cam.yaw);
}

#[test]
fn joint_bars_switch_without_a_new_picture_of_the_body() {
    let ctx = egui::Context::default();
    let mut app = views_with_plates(&ctx, 1);
    app.settings.scene.anatomy = true;
    let v = &mut app.views[0];
    v.anatomy = Some(crate::anatomy::SceneFrame::sample(v.file_id, v.pb.frame));
    let mut look = |on| {
        app.settings.scene.anatomy_display.joint_bars = on;
        // A driver of its own each time: it would soon report that there is no static.
        app.anatomy.driver = Some(crate::anatomy::driver::Driver::with_lines(&app.views[0], vec![]));
        let _ = ctx.run(Default::default(), |ctx| app.update_anatomy(ctx));
        let scene = app.views[0].anatomy.as_ref().unwrap();
        (scene.frame.paint.clone(), scene.decoration.clone())
    };
    let before = look(false);
    for on in [true, false] {
        let after = look(on);
        assert!(after.1.is_some() && std::sync::Arc::ptr_eq(&before.0, &after.0) && before.1 == after.1, "{on}");
    }
}

/// The user asked for no lines about the body, neither in the panel nor over the 3D view.
#[test]
fn the_window_writes_no_reason_for_a_missing_or_half_body() {
    let texts = |out: &egui::FullOutput| out.shapes.iter().filter_map(|s| match &s.shape {
        egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
        _ => None,
    }).collect::<Vec<_>>();
    let ctx = egui::Context::default();
    let mut app = views_with_plates(&ctx, 1);
    app.dock = egui_dock::DockState::new(vec![Pane::View(0)]);
    app.dock.main_surface_mut().split(egui_dock::NodeIndex::root(), egui_dock::Split::Left, 0.3, egui_dock::Node::leaf(Pane::Anatomy));
    for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
    // This synthetic view has no Comment reader. Finish its empty read before
    // comparing the whole window, even when the pose worker takes over 0.3 s.
    app.views[0].comments.target = Some(Ok("a.takm".into()));
    // The recording count arrives independently on a background queue.
    close_wait_until(&ctx, &mut app, |a| a.shown_recordings(ctx.input(|i| i.time)).in_bar());
    let plain = texts(&frame_with(&ctx, &mut app, vec![]));
    for label in ["Comments 0", "Recordings 0"] {
        assert!(plain.iter().any(|s| s == label), "{plain:?}");
    }
    // Cross the late Comment threshold even on a fast test machine.
    for _ in 0..20 { frame_with(&ctx, &mut app, vec![]); }
    app.settings.scene.anatomy = true;
    close_wait_until(&ctx, &mut app, |a| a.anatomy.driver.as_ref().is_some_and(|d| d.error.is_some()));
    for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
    // The scale of the marker graph can come after the first pictures.
    let new = |now: Vec<String>| now.into_iter().filter(|t| !plain.contains(t) && !t.ends_with(" mm")).collect::<Vec<_>>();
    assert_eq!(new(texts(&frame_with(&ctx, &mut app, vec![]))), ["Pick Static…"]);
    // Only legs, without the pose worker.
    let v = &mut app.views[0];
    let mut scene = crate::anatomy::SceneFrame::sample(v.file_id, v.pb.frame);
    scene.frame.lower_only = true;
    v.anatomy = Some(scene);
    app.anatomy.driver = Some(crate::anatomy::driver::Driver::with_lines(&app.views[0], vec![]));
    let mut last = vec![];
    for _ in 0..3 {
        for s in &mut app.marker_ui { s.pattern_painted_file = None; }
        last = texts(&frame_with(&ctx, &mut app, vec![]));
    }
    let hangul = |t: &String| t.chars().any(|c| ('가'..='힣').contains(&c));
    assert!(last.iter().any(|t| t == "Name") && !last.iter().any(hangul), "{last:?}");
}

/// Its percentages belong to the picture that the 3D view paints in the same pass.
#[test]
fn the_anatomy_pane_is_filled_after_the_3d_view_wherever_it_stands() {
    let texts = |out: &egui::FullOutput| out.shapes.iter().filter_map(|s| match &s.shape {
        egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
        _ => None,
    }).collect::<Vec<_>>();
    for split in [egui_dock::Split::Left, egui_dock::Split::Right, egui_dock::Split::Above] {
        let ctx = egui::Context::default();
        let mut app = views_with_plates(&ctx, 1);
        app.dock = egui_dock::DockState::new(vec![Pane::View(0)]);
        app.dock.main_surface_mut().split(egui_dock::NodeIndex::root(), split, 0.3, egui_dock::Node::leaf(Pane::Anatomy));
        for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
        let texts = texts(&frame_with(&ctx, &mut app, vec![]));
        let place = |what: &str| texts.iter().position(|t| t == what).unwrap_or_else(|| panic!("no {what} in {texts:?}"));
        assert!(place(app.views[0].cam.preset.label()) < place("Show in 3D"), "{split:?}: {texts:?}");
    }
}

fn pane_texts(out: &egui::FullOutput, place: egui::Rect, text: &str) -> Vec<egui::Rect> {
    text_rects(out, text).into_iter().filter(|r| place.contains(r.center())).collect()
}

#[test]
fn anatomy_static_row_shows_only_a_hand_pick_on_error_and_none_when_off() {
    let ctx = egui::Context::default();
    let mut app = views_with_plates(&ctx, 1);
    app.settings.scene.anatomy = true;
    app.dock = egui_dock::DockState::new(vec![Pane::View(0)]);
    app.dock.main_surface_mut().split(egui_dock::NodeIndex::root(), egui_dock::Split::Left, 0.3, egui_dock::Node::leaf(Pane::Anatomy));
    close_wait_until(&ctx, &mut app, |a| a.anatomy.driver.as_ref().is_some_and(|d| d.error.is_some()));
    let out = frame_with(&ctx, &mut app, vec![]);
    let place = app.anatomy.panel_rect.expect("the Anatomy panel is drawn");
    assert!(pane_texts(&out, place, "Static").is_empty() && pane_texts(&out, place, "×").is_empty());
    assert_eq!(pane_texts(&out, place, "Pick Static…").len(), 1);
    let picked = std::path::PathBuf::from("000001_tsta_gone.tak");
    app.choose_body_static(0, picked.clone());
    close_wait_until(&ctx, &mut app, |a| a.anatomy.driver.as_ref().is_some_and(|d| d.error.is_some()));
    let out = frame_with(&ctx, &mut app, vec![]);
    let place = app.anatomy.panel_rect.expect("the Anatomy panel is drawn");
    let name = pane_texts(&out, place, "000001_tsta_gone.tak");
    let pick = pane_texts(&out, place, "Pick Static…");
    assert_eq!((pane_texts(&out, place, "Static").len(), name.len(), pane_texts(&out, place, "×").len(), pick.len()), (1, 1, 1, 1));
    assert!(name[0].bottom() < pick[0].top(), "the row stays above Pick Static…");
    app.settings.scene.anatomy = false;
    let out = frame_with(&ctx, &mut app, vec![]);
    let place = app.anatomy.panel_rect.expect("the Anatomy panel is drawn");
    assert!(pane_texts(&out, place, "Static").is_empty() && pane_texts(&out, place, "000001_tsta_gone.tak").is_empty()
        && pane_texts(&out, place, "×").is_empty(), "anatomy off hides the row");
}

/// The synthetic body has no bones to draw, so both statics end in a reason. A failed pick must still be clearable.
#[test]
fn clearing_a_hand_pick_returns_to_the_automatic_static() {
    use tak_core::sample_tak::{sample_full_body_static, sample_full_body_tak, standing_marker};
    let dir = tak_core::test_support::TempDir::new("anatomy_static_row");
    let ctx = egui::Context::default();
    let walk = dir.join("000001_tsta_walk.tak");
    std::fs::write(&walk, sample_full_body_tak(2, |name, _| Some(standing_marker(name, 0.)))).unwrap();
    std::fs::write(dir.join("000001_tsta_static.tak"), sample_full_body_static()).unwrap();
    let walk = tak_core::takm::convert(&walk, None).unwrap().out;
    let mut app = TakViewerApp::build(&ctx, None, vec![walk], None, None);
    close_wait_until(&ctx, &mut app, |a| a.views[0].data.as_ref().is_some_and(|d| !d.is_first_pose() && !d.is_preview()) && !a.views[0].busy());
    app.settings.scene.anatomy = true;
    app.dock = egui_dock::DockState::new(vec![Pane::View(0)]);
    app.dock.main_surface_mut().split(egui_dock::NodeIndex::root(), egui_dock::Split::Left, 0.3, egui_dock::Node::leaf(Pane::Anatomy));
    let used = |a: &TakViewerApp| {
        let take = &a.views[0].data.as_ref().unwrap().take;
        a.angles.static_lookup(take, false).resolve(take).unwrap()
    };
    let failed = |a: &TakViewerApp| a.anatomy.driver.as_ref().is_some_and(|d| d.error.is_some());
    close_wait_until(&ctx, &mut app, failed);
    assert!(used(&app).ends_with("000001_tsta_static.tak"));
    let out = frame_with(&ctx, &mut app, vec![]);
    let place = app.anatomy.panel_rect.expect("the Anatomy panel is drawn");
    assert_eq!((pane_texts(&out, place, "Static").len(), pane_texts(&out, place, "×").len()), (0, 0));
    let elsewhere = tak_core::test_support::TempDir::new("anatomy_static_pick");
    let picked = elsewhere.join("000001_tstb_pick.tak");
    std::fs::write(&picked, sample_full_body_static()).unwrap();
    app.choose_body_static(0, picked.clone());
    assert_eq!(used(&app), picked);
    close_wait_until(&ctx, &mut app, failed);
    let out = frame_with(&ctx, &mut app, vec![]);
    let place = app.anatomy.panel_rect.expect("the Anatomy panel is drawn");
    let clear = pane_texts(&out, place, "×");
    assert_eq!((pane_texts(&out, place, "000001_tstb_pick.tak").len(), clear.len()), (1, 1));
    assert_eq!(app.settings.static_picks.len(), 1);
    click_at(&ctx, &mut app, clear[0].center());
    assert!(app.settings.static_picks.is_empty(), "× forgets the pick");
    assert!(used(&app).ends_with("000001_tsta_static.tak"), "× goes back to automatic");
    let out = frame_with(&ctx, &mut app, vec![]);
    let place = app.anatomy.panel_rect.expect("the Anatomy panel is drawn");
    assert_eq!((pane_texts(&out, place, "000001_tstb_pick.tak").len(), pane_texts(&out, place, "×").len()), (0, 0));
}

#[test]
fn anatomy_static_row_follows_the_active_view() {
    let ctx = egui::Context::default();
    let mut app = views_with_plates(&ctx, 2);
    app.settings.scene.anatomy = true;
    app.activate(0);
    app.show_pane(Pane::Anatomy);
    app.angles.choose_static(std::path::Path::new("a.tak"), std::path::PathBuf::from("a_pick.tak"));
    app.angles.choose_static(std::path::Path::new("b.tak"), std::path::PathBuf::from("b_pick.tak"));
    let out = frame_with(&ctx, &mut app, vec![]);
    let place = app.anatomy.panel_rect.expect("the Anatomy panel is drawn");
    assert_eq!((pane_texts(&out, place, "a_pick.tak").len(), pane_texts(&out, place, "b_pick.tak").len()), (1, 0));
    app.activate(1);
    let out = frame_with(&ctx, &mut app, vec![]);
    let place = app.anatomy.panel_rect.expect("the Anatomy panel is drawn");
    assert_eq!((pane_texts(&out, place, "a_pick.tak").len(), pane_texts(&out, place, "b_pick.tak").len()), (0, 1));
}

#[test]
fn exiting_the_app_cancels_the_parked_anatomy_job() {
    let mut app = window_app();
    let (driver, stopped) = crate::anatomy::driver::Driver::parked_job();
    app.anatomy.driver = Some(driver);
    assert!(matches!(stopped.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty)));
    drop(app);
    stopped.recv_timeout(Duration::from_secs(10)).expect("exit must cancel and wake the pose worker");
}

#[test]
#[ignore = "requires a real converted walk and same-day static as test arguments"]
fn anatomy_real_edit_and_jump() {
    let paths: Vec<PathBuf> = std::env::args().filter(|arg| arg.ends_with(".takm")).map(PathBuf::from).collect();
    assert_eq!(paths.len(), 2, "pass walking and static TAKM");
    let source = std::fs::read(&paths[0]).unwrap();
    let scratch = tak_core::test_support::TempDir::new("anatomy_real_edit");
    let disposable = scratch.join(paths[0].file_name().unwrap());
    std::fs::write(&disposable, &source).unwrap();
    let ctx = egui::Context::default();
    // Real marker edits are disabled during read-only command runs. Open a
    // disposable copy in normal window mode and never invoke Save.
    let mut app = TakViewerApp::build(&ctx, None, vec![disposable.clone()], None, None);
    close_wait_until(&ctx, &mut app, |a| a.views[0].data.is_some() && !a.views[0].busy());
    let frame = 418;
    assert!(app.views[0].pb.first <= frame && frame < app.views[0].pb.last);
    app.views[0].pb.set_frame(frame, 0.);
    app.settings.scene.anatomy = true;
    app.show_pane(Pane::Anatomy);
    app.anatomy.panel.file_id = Some(app.views[0].file_id);
    app.choose_body_static(0, paths[1].clone());
    let ready = |a: &TakViewerApp| {
        a.anatomy.driver.as_ref().is_some_and(|d| d.ready(&a.views[0]))
            && !a.marker_job_running(0) && a.views[0].edit_refresh.is_none()
    };
    close_wait_until(&ctx, &mut app, ready);
    let pose = |a: &TakViewerApp| {
        let v = &a.views[0];
        let anatomy = v.anatomy.as_ref().expect("anatomy ready");
        assert_eq!(anatomy.frame_index, v.pb.frame);
        anatomy.frame.pose.matrices.clone()
    };
    let initial = pose(&app);
    // Exercise the actual panel cells, then the scene's marker-first pointer route.
    let out = frame_with(&ctx, &mut app, vec![]);
    let glutes = text_rects(&out, "Glutes")[0];
    click_at(&ctx, &mut app, glutes.center());
    let single = |app: &TakViewerApp| app.views[0].anatomy.as_ref().unwrap().renderer.catalog.single(&app.anatomy.panel.chosen);
    let (row, side) = single(&app).expect("the name chooses");
    assert_eq!(side, None, "both sides");
    let out = frame_with(&ctx, &mut app, vec![]);
    // The box stands under the letter of the head line.
    let letter = text_rects(&out, "R")[0];
    click_at(&ctx, &mut app, egui::pos2(letter.left() + 4., glutes.center().y));
    assert_eq!(single(&app), Some((row, Some(0))), "the right side taken away");
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    assert!(app.anatomy.panel.chosen.is_empty());
    let (point, muscle, marker_point, marker_index) = {
        let v = &app.views[0];
        let rect = v.scene_rect;
        let camera = v.cam.view(rect);
        let projected = scene::project_markers(&camera, v.data.as_ref().unwrap(), frame, &app.settings.scene, &v.selected);
        let bounds = egui::Rect::from_points(&projected.iter().map(|p| p.pos).collect::<Vec<_>>());
        let anatomy = v.anatomy.as_ref().unwrap();
        let mut hit = None;
        'points: for y in [0.45, 0.35, 0.55, 0.25, 0.65, 0.75] {
            for x in [0.5, 0.4, 0.6, 0.3, 0.7] {
                let point = egui::pos2(bounds.left() + bounds.width()*x, bounds.top() + bounds.height()*y);
                if scene::pick(&projected, point).is_none() {
                    if let Some(id) = anatomy.renderer.pick(&anatomy.frame, &camera, rect, point) {
                        let index = anatomy.renderer.catalog.index(id).unwrap();
                        hit = Some((point, index));
                        break 'points;
                    }
                }
            }
        }
        let (point, index) = hit.expect("a real visible anatomy surface away from markers");
        let muscle: std::collections::BTreeSet<_> = anatomy.renderer.catalog.muscle(index).unwrap().1.into_iter().collect();
        let marker = projected.iter().find(|p| rect.contains(p.pos)).unwrap();
        (point, muscle, marker.pos, scene::pick(&projected, marker.pos).unwrap())
    };
    click_at(&ctx, &mut app, point);
    assert_eq!(app.anatomy.panel.chosen.iter().collect::<std::collections::BTreeSet<_>>(), muscle, "a real scene click chooses one muscle");
    let scene = app.views[0].anatomy.as_ref().unwrap();
    assert_eq!(scene.pick_name.as_deref(), Some(scene.renderer.catalog.rows[single(&app).unwrap().0].name.as_str()));
    assert!(muscle.iter().all(|&i| scene.frame.paint[i].rgba[..3] == crate::anatomy::panel::BLUE));
    click_at(&ctx, &mut app, point);
    assert!(app.anatomy.panel.chosen.is_empty(), "the second real scene click clears");
    click_at(&ctx, &mut app, marker_point);
    assert!(app.views[0].selected.contains(&marker_index), "marker priority");
    assert!(app.anatomy.panel.chosen.is_empty());
    app.views[0].clear_selection();
    println!("anatomy real panel name and box, Esc, two scene clicks and marker priority passed");
    app.show_pane(Pane::Graph);
    app.views[0].graph.layout = Some(crate::model::graph_cells::Layout::stacked(vec![
        crate::model::graph_cells::Cell::Joint { joint: crate::model::graph_cells::Joint::Hip, side: crate::model::graph_cells::Side::L },
    ]));
    for _ in 0..4 { frame_with(&ctx, &mut app, vec![]); }
    let out = frame_with(&ctx, &mut app, vec![]);
    let hip = text_rects(&out, "L Hip")[0].center();
    let out = click_at(&ctx, &mut app, hip);
    let scene = app.views[0].anatomy.as_ref().unwrap();
    let index = |id: &str| scene.renderer.model.structures.iter().position(|s| s.id == id).unwrap();
    assert_eq!(scene.frame.layer_visible, [false, true, false, false]);
    assert_eq!(scene.frame.paint[index("hip_bone_l")].rgba, [1., 212./255., 132./255., 1.]);
    assert_eq!(scene.frame.paint[index("femur_l")].rgba, [216./255., 137./255., 50./255., 1.]);
    assert!(!scene.frame.paint[index("lumbar_vertebrae")].selected);
    let hip = text_rects(&out, "L Hip")[0].center();
    click_at(&ctx, &mut app, hip);
    let scene = app.views[0].anatomy.as_ref().unwrap();
    assert_eq!(scene.frame.layer_visible, [true; 4]);
    assert!(app.anatomy.panel.joint.is_none());
    assert!(app.views[1].anatomy.is_none());
    println!("angle graph click tints pelvis and left thigh; second click restores layers");
    let far = app.views[0].pb.last - 20;
    assert!((far - frame).abs() > 96);
    let start = Instant::now();
    app.views[0].pb.set_frame(far, 0.);
    close_wait_until(&ctx, &mut app, ready);
    let _ = pose(&app);
    println!("anatomy jump {frame} -> {far}: {:.2} ms", start.elapsed().as_secs_f64()*1000.);
    app.views[0].pb.set_frame(frame, 0.);
    close_wait_until(&ctx, &mut app, ready);
    assert_eq!(pose(&app), initial, "returning to the same frame reproduces its pose");
    let index = app.views[0].data.as_ref().unwrap().markers.iter().position(|m| m.name == "LASI").unwrap();
    app.views[0].select(index, false);
    app.views[0].set_range(frame, frame);
    frame_with(&ctx, &mut app, vec![]);
    app.marker_ui[0].labeling.fragment = false;
    app.quiet();
    app.history.undo.clear();
    let revision = app.views[0].data.as_ref().unwrap().edit_revision;
    app.unlabel_selected(&ctx, 0);
    assert!(app.marker_job_running(0), "edit refused: {:?}", app.takm_note);
    close_wait_until(&ctx, &mut app, |a| a.views[0].data.as_ref().unwrap().edit_revision != revision && ready(a));
    let edited = pose(&app);
    assert_eq!(edited.len(), initial.len());
    undo_key(&ctx, &mut app);
    close_wait_until(&ctx, &mut app, ready);
    assert_eq!(pose(&app), initial, "marker undo restores the original pose");
    // Move both front/back pairs between their declared labels in one edit.
    // The real application path must publish the new head for the same frame.
    use std::sync::Arc;
    use tak_core::edit::{AffectedFrames, EditPatch, EditResult, RawSample, TrackChange};
    let snapshot = app.views[0].edit_document.as_ref().unwrap().lock().unwrap().snapshot();
    let number = u32::try_from(frame).unwrap();
    let track = |name| {
        let before = snapshot.tracks().find(|t| t.name == name && t.label.is_some()).unwrap().clone();
        let index = before.samples.binary_search_by_key(&number, |s| s.frame()).unwrap();
        (before, index)
    };
    let mut changes = Vec::new();
    for (front, back) in [("LFHD", "LBHD"), ("RFHD", "RBHD")] {
        let (a, i) = track(front);
        let (b, j) = track(back);
        for (before, index, point) in [
            (a.clone(), i, b.samples[j].xyz()),
            (b, j, a.samples[i].xyz()),
        ] {
            let mut after = (*before).clone();
            Arc::make_mut(&mut after.samples)[index] = RawSample::new(number, point);
            changes.push(TrackChange { uid: before.uid, before: Some(before), after: Some(Arc::new(after)) });
        }
    }
    let selection = app.views[0].edit_selection_state();
    let result = EditResult { tracks: changes.len(), samples: changes.len(), ..Default::default() };
    let patch = EditPatch::prepare(&snapshot, changes, selection.clone(), selection,
        AffectedFrames { first: number, last: number }, result).unwrap();
    let head = app.views[0].anatomy.as_ref().unwrap().renderer.model.joints.iter()
        .position(|j| j.name == "head").unwrap();
    app.commit_marker_edit(0, Arc::new(patch)).unwrap();
    close_wait_until(&ctx, &mut app, ready);
    let renamed = pose(&app);
    let trace: f32 = renamed[head].iter().zip(initial[head]).map(|(a, b)| {
        a[..3].iter().zip(&b[..3]).map(|(x, y)| x * y).sum::<f32>()
    }).sum();
    assert!(trace < 0., "front/back name exchange must turn the head over");
    assert_eq!(app.views[0].pb.frame, frame);
    undo_key(&ctx, &mut app);
    close_wait_until(&ctx, &mut app, ready);
    assert_eq!(pose(&app), initial, "one undo restores the original head and all other bones");
    assert!(app.settings.scene.anatomy);
    assert_eq!(std::fs::read(&paths[0]).unwrap(), source, "inspection did not write the take");
    assert_eq!(std::fs::read(&disposable).unwrap(), source, "the edit stayed in memory");
    println!("anatomy head relabel and single undo restored {} matrices on the same frame; source bytes unchanged", initial.len());
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "requires a real converted walk and same-day static as test arguments"]
fn anatomy_real_gpu_timing() {
    *crate::anatomy::driver::POSE_TRACE.lock().unwrap() = Some(Vec::new());
    *crate::anatomy::driver::GAP_TRACE.lock().unwrap() = Some(Vec::new());
    let paths: Vec<PathBuf> = std::env::args().filter(|arg| arg.ends_with(".takm")).map(PathBuf::from).collect();
    assert!(matches!(paths.len(), 2 | 5), "pass the primary walking/static pair and optionally three more walking takes");
    let mut takes = vec![paths[0].clone()];
    takes.extend(paths[2..].iter().cloned());
    let panes = takes.len();
    let ctx = egui::Context::default();
    let mut gl = crate::anatomy::offscreen::Context::new([1600, 960]).unwrap();
    let start = Instant::now();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600., 960.));
    let mut app = TakViewerApp::build(&ctx, None, takes, None, None);
    app.set_command_run();
    let mut draw = |app: &mut TakViewerApp| {
        let output = ctx.run(crate::command::headless::frame_input(screen, start, vec![]), |ctx| app.frame(ctx));
        gl.draw(&ctx, output);
    };
    let began = Instant::now();
    while app.views.iter().take(panes).any(|view| view.data.is_none() || view.busy()) {
        draw(&mut app);
        assert!(began.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(1));
    }
    app.active = 0;
    println!("GPU actual app {panes} pane(s) files ready {:.2} ms", began.elapsed().as_secs_f64()*1000.);
    app.choose_body_static(0, paths[1].clone());
    for mode in ["off", "solid", "xray"] {
        app.settings.scene.anatomy = mode != "off";
        app.settings.scene.anatomy_display.xray = mode == "xray";
        if mode != "off" {
            app.show_pane(Pane::Anatomy);
            app.anatomy.panel.file_id = Some(app.views[0].file_id);
        }
        for view in app.views.iter_mut().take(panes) {
            view.pb.set_frame(380.clamp(view.pb.first, view.pb.last), 0.);
        }
        let began = Instant::now();
        let mut first_use_max = 0_f64;
        loop {
            let at = Instant::now();
            draw(&mut app);
            first_use_max = first_use_max.max(at.elapsed().as_secs_f64() * 1000.);
            if mode == "off" || app.views[0].anatomy.as_ref().is_some_and(|a| a.frame_index == 380) { break; }
            assert!(began.elapsed() < Duration::from_secs(5), "{:?}", app.anatomy.driver.as_ref().and_then(|d| d.error.as_ref()));
            std::thread::sleep(Duration::from_millis(1));
        }
        println!("GPU actual app {panes} pane(s) {mode} first ready {:.2} ms, largest draw {:.2} ms",
            began.elapsed().as_secs_f64() * 1000., first_use_max);
        // The bounded pose cache can hold this whole frame range. Warm its first horizon.
        std::thread::sleep(Duration::from_millis(220));
        let mut times = Vec::new();
        let mut ready = 0;
        for frame in 380_i64..451 {
            for view in app.views.iter_mut().take(panes) {
                view.pb.set_frame(frame.clamp(view.pb.first, view.pb.last), 0.);
            }
            let at = Instant::now();
            draw(&mut app);
            times.push(at.elapsed().as_secs_f64()*1000.);
            if app.views[0].anatomy.as_ref().is_some_and(|a| a.frame_index == frame) { ready += 1; }
            else if mode != "off" { println!("GPU pose missed {panes} {mode} {frame}"); }
        }
        println!("GPU actual app {panes} pane(s) {mode}: {} frames ready={ready}, mean {:.2} ms, max {:.2} ms",
            times.len(), times.iter().sum::<f64>()/times.len() as f64, times.iter().copied().fold(0., f64::max));
    }
    println!("pose_trace columns=frame,fit_ms,finish_ms,pack_ms,gap_ms,publish_ms,park_ms");
    for row in crate::anatomy::driver::POSE_TRACE.lock().unwrap().take().unwrap() {
        println!("pose_trace {row:?}");
    }
    for row in crate::anatomy::driver::GAP_TRACE.lock().unwrap().take().unwrap() {
        println!("gap_trace {row:?}");
    }
}
