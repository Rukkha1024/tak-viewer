use crate::app::*;
use super::support::*;

#[test]
fn capture_takes_precedence_over_path_and_tab_shortcuts() {
    let ctx = egui::Context::default();
    let mut app = views_with_plates(&ctx, 1);
    // Keep capture waiting for the outstanding force data during these key presses.
    let (_tx, rx) = std::sync::mpsc::channel();
    app.views[0].analog_rx = Some((app.views[0].file_id, rx));
    app.start_menu_capture();
    assert!(app.capture.is_some());
    let tab = app.layout_tabs.active_id();
    let count = app.layout_tabs.tabs().len();
    run_frame(&ctx, &mut app, &[(ctrl(), Key::L)]);
    assert!(app.capture.is_some());
    assert!(app.path_input.is_none(), "capture must not open the path dialog");
    run_frame(&ctx, &mut app, &[(ctrl(), Key::T)]);
    assert_eq!(app.layout_tabs.active_id(), tab);
    assert_eq!(app.layout_tabs.tabs().len(), count);
}

/// Fades follow the clock, so a picture taken by a command would not be the same twice.
#[test]
fn a_picture_command_shows_no_half_finished_fade_and_a_person_keeps_them() {
    let fades = |ctx: &egui::Context| ctx.style().animation_time > 0.0;
    for command in [false, true] {
        let dir = comment_dir("capture_fades");
        let ctx = egui::Context::default();
        let mut app = views_with_plates(&ctx, 1);
        app.start_menu_capture();
        let plan = &mut app.capture.as_mut().unwrap().plan;
        (plan.exit_when_done, plan.out) = (command, Some(dir.to_path_buf()));
        for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
        assert!(app.capture.as_ref().is_some_and(|run| run.started));
        assert_eq!(fades(&ctx), !command, "capture by a command: {command}");
    }
    let ctx = egui::Context::default();
    let args = ["--screenshot", "out.png"].map(String::from);
    let (auto, _) = crate::pictures::shot::parse_command(&args).unwrap();
    let mut app = TakViewerApp::build(&ctx, None, vec![], auto, None);
    assert!(fades(&ctx));
    frame_with(&ctx, &mut app, vec![]);
    assert!(!fades(&ctx), "off while the files are still read: nothing starts to fade");
}

#[test]
fn no_floating_graph_while_capturing() {
    // Pictures show the 3D only.
    let ctx = egui::Context::default();
    let mut app = views_with_plates(&ctx, 1);
    app.views[0].plate = Some(0);
    frame_with(&ctx, &mut app, vec![]);
    assert!(app.views[0].graph_rect.is_some() && app.views[0].plate_rect.is_some());
    // A menu capture waiting for this view's forces: nothing is saved yet.
    let (_tx, rx) = std::sync::mpsc::channel();
    app.views[0].analog_rx = Some((app.views[0].file_id, rx));
    app.start_menu_capture();
    frame_with(&ctx, &mut app, vec![]);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(app.capture.is_some());
    assert!(app.views[0].graph_rect.is_none() && app.views[0].plate_rect.is_none());
    assert!(text_rects(&out, "P1").is_empty(), "no plate graph name tag painted");
    app.capture = None;
    app.views[0].analog_rx = None;
    frame_with(&ctx, &mut app, vec![]);
    assert!(app.views[0].graph_rect.is_some() && app.views[0].plate_rect.is_some());
}

#[test]
fn no_plate_graph_while_the_forces_load() {
    let ctx = egui::Context::default();
    let mut app = views_with_plates(&ctx, 1);
    app.views[0].plate = Some(0);
    std::sync::Arc::make_mut(app.views[0].data.as_mut().unwrap()).analog_pending = true;
    frame_with(&ctx, &mut app, vec![]);
    assert!(app.views[0].plate_rect.is_none() && app.views[0].graph_rect.is_some());
    assert_eq!(app.views[0].plate_lanes.builds, 0, "no lane made from forces not read yet");
    std::sync::Arc::make_mut(app.views[0].data.as_mut().unwrap()).analog_pending = false;
    frame_with(&ctx, &mut app, vec![]);
    assert!(app.views[0].plate_rect.is_some());
}

#[test]
fn screenshot_plate_argument_chooses_that_plate_in_every_view() {
    let ctx = egui::Context::default();
    let shot = AutoShot { out: PathBuf::from("x.png"), output: Default::default(), frame: None, select: None, plate: Some("P2".into()), range: None, working_range: None, reverse_playing: false, menu_capture: false, edit_tools: false, edit_pattern: false, edit_layout: 0, labeling_link: false, comments: false, pick_comment: None, edit_comment: None, comment_types: false, c3d_export: false, type_strip: None, overlays: vec![], hide: vec![], hover: None, scene_view: None, scene_follow: false, stage: 0 };
    let mut app = TakViewerApp::build(&ctx, None, vec![], Some(shot), None);
    dock::add_view(&mut app.dock, 1, dock::NOMINAL_AREA);
    for (k, name) in [(0, "a.tak"), (1, "b.tak")] {
        let (_tx, rx) = std::sync::mpsc::channel();
        app.views[k].show(views::sample_with_plates(name, &["M"]), rx, 10 + k, 1.0, 0.0);
    }
    frame_with(&ctx, &mut app, vec![]);
    frame_with(&ctx, &mut app, vec![]);
    assert_eq!((app.views[0].plate, app.views[1].plate), (Some(1), Some(1)));
    assert!(app.views[0].plate_rect.is_some() && app.views[1].plate_rect.is_some());
}
