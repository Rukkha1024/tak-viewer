// Included in app::tests to exercise the actual docked / detached panes, playback band,
// per-view range and undo history with the same input events as a person.
fn graph_selection_setup(ctx: &egui::Context, detached: bool) -> TakViewerApp {
    let mut app = one_view(ctx);
    app.views[0].select(0, false);
    app.views[0].select(1, true);
    app.views[0].pb.set_frame(5, 0.0);
    app.set_graph_float(false);
    if detached {
        dock::hide(&mut app.dock, Pane::Graph);
        let window = app.dock.add_window(vec![Pane::Graph]);
        app.dock.get_window_state_mut(window).unwrap()
            .set_position(egui::pos2(300.0, 150.0))
            .set_size(egui::vec2(800.0, 400.0));
    }
    wait_marker_graph(ctx, &mut app, 0);
    app.quiet();
    app.history.undo.clear();
    app.history.redo.clear();
    app
}

fn graph_selection_point(app: &TakViewerApp, frame: f64) -> egui::Pos2 {
    let d = marker_curves(app, 0).drew();
    let (lo, hi) = d.ranges[1];
    d.point(1, frame, (lo + hi) / 2.0).unwrap()
}

fn graph_selection_primary(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE }
}

fn graph_selection_fill_rects(out: &egui::FullOutput, fill: egui::Color32) -> Vec<egui::Rect> {
    out.shapes.iter().filter_map(|s| match &s.shape {
        egui::Shape::Rect(r) if r.fill == fill => Some(r.rect),
        _ => None,
    }).collect()
}

/// Optional review artifact from an actual GRAPH drag. Normal test runs never write files.
fn graph_selection_capture(ctx: &egui::Context, app: &mut TakViewerApp, env: &str) {
    let Some(path) = std::env::var_os(env) else { return };
    ctx.set_fonts(egui::FontDefinitions::default());
    frame_with(ctx, app, vec![]);
    theme::install_fonts(ctx);
    let out = frame_with(ctx, app, vec![]);
    let mut textures = crate::pictures::soft_render::Textures::default();
    textures.set(&out.textures_delta);
    let ppp = out.pixels_per_point;
    let size = [(1600.0 * ppp).round() as usize, (960.0 * ppp).round() as usize];
    let primitives = ctx.tessellate(out.shapes, ppp);
    let image = crate::pictures::soft_render::paint(&primitives, &textures, size, ppp, egui::Color32::from_rgb(25, 25, 25));
    let rgba: Vec<u8> = image.pixels.iter().flat_map(|p| p.to_array()).collect();
    crate::pictures::shot::save_png(std::path::Path::new(&path), size[0], size[1], &rgba).unwrap();
}

#[test]
fn graph_ruler_flag_drag_is_one_range_action_in_each_layout() {
    use graph::tracks::Layout;
    for layout in [Layout::Channels, Layout::Combined, Layout::Tracks] {
        let ctx = egui::Context::default();
        let mut app = graph_selection_setup(&ctx, false);
        set_graph(&mut app, layout);
        app.views[0].range = Some((2, 6));
        app.quiet();
        // Pending curves use a temporary ruler above the plot. Locate the final ruler.
        if layout == Layout::Tracks {
            app.views[0].data.as_ref().unwrap().prepare_marker_order();
        } else {
            wait_marker_graph(&ctx, &mut app, 0);
        }
        frame_with(&ctx, &mut app, vec![]);
        let out = frame_with(&ctx, &mut app, vec![]);
        let shade = graph_selection_fill_rects(&out, theme::RANGE.gamma_multiply(0.25))
            .into_iter().max_by(|a,b| a.bottom().total_cmp(&b.bottom())).expect("yellow ruler");
        let from = shade.left_center();
        assert!(app.history.kinds().is_empty(), "unexpected history before {layout:?} drag");
        drag(&ctx, &mut app, from, shade.center());
        assert_eq!((app.views[0].range, app.views[0].pb.frame), (Some((4, 6)), 5), "{layout:?}");
        assert_eq!(app.history.kinds(), vec!["Range"]);
        undo_key(&ctx, &mut app);
        assert_eq!(app.views[0].range, Some((2, 6)));
        redo_key(&ctx, &mut app);
        assert_eq!(app.views[0].range, Some((4, 6)));
    }
}

#[test]
fn graph_hint_names_flags_and_both_zoom_axes() {
    let ctx = egui::Context::default();
    let mut app = graph_selection_setup(&ctx, false);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(text_rects(&out, "V/B flags · Right drag ↔ time ↕ values").is_empty(), "no line of its own");
    // It is the hover text of the frame strip.
    let strip = graph_selection_fill_rects(&out, theme::NAV_BG).into_iter()
        .find(|r| (r.height() - graph::NAV_H).abs() < 0.01 && place_of(&app, Pane::Graph).contains(r.center())).expect("frame strip");
    frame_with(&ctx, &mut app, vec![egui::Event::PointerMoved(strip.center())]);
    let mut out = frame_with(&ctx, &mut app, vec![]);
    for step in 1..10 {
        let mut raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1600.0, 960.0))), focused: true, time: Some(10.0 + step as f64), ..Default::default() };
        eframe::App::raw_input_hook(&mut app, &ctx, &mut raw);
        out = ctx.run(raw, |ctx| app.frame(ctx));
    }
    assert_eq!(text_rects(&out, "V/B flags · Right drag ↔ time ↕ values").len(), 1);
}

#[test]
fn graph_selection_docked_drag_is_live_shared_with_band_and_one_undo_action() {
    let ctx = egui::Context::default();
    let mut app = graph_selection_setup(&ctx, false);
    app.views[0].range = Some((1, 3));
    app.quiet();
    let selected = app.views[0].ordered_selection();
    let (from, to) = (graph_selection_point(&app, 7.0), graph_selection_point(&app, 2.0));
    frame_with(&ctx, &mut app, vec![egui::Event::PointerMoved(from)]);
    frame_with(&ctx, &mut app, vec![graph_selection_primary(from, true)]);
    assert_eq!((app.views[0].range, app.views[0].pb.frame), (Some((1, 3)), 5));
    frame_with(&ctx, &mut app, vec![egui::Event::PointerMoved(to)]);
    assert_eq!((app.views[0].range, app.views[0].pb.frame), (Some((2, 7)), 5), "range is live while the mouse is still held");
    assert_eq!(steps(&app, 0), (0, 0), "no intermediate undo actions while dragging");
    let live = frame_with(&ctx, &mut app, vec![]);
    assert_eq!(graph_selection_fill_rects(&live, theme::RANGE.gamma_multiply(0.12)).len(), 1, "one shared range across all graph lanes");
    assert_eq!(graph_selection_fill_rects(&live, theme::RANGE.gamma_multiply(0.18)).len(), 1, "the same live range is also in the playback band");
    frame_with(&ctx, &mut app, vec![graph_selection_primary(to, false)]);
    assert_eq!(app.history.kinds(), vec!["Range"], "release records just the range, no frame or marker movement");
    assert_eq!(app.views[0].ordered_selection(), selected, "multi-marker selection remains intact");
    assert_eq!(marker_curves(&app, 0).drew().solid, 6, "both selected markers remain in all three lanes");
    graph_selection_capture(&ctx, &mut app, "TAK_GRAPH_SELECTION_CAPTURE");
    undo_key(&ctx, &mut app);
    assert_eq!((app.views[0].range, app.views[0].pb.frame), (Some((1, 3)), 5));
    redo_key(&ctx, &mut app);
    assert_eq!((app.views[0].range, app.views[0].pb.frame), (Some((2, 7)), 5));

    let band_ctx = egui::Context::default();
    let mut band = graph_selection_setup(&band_ctx, false);
    let bar = Bar::of(&band, 0);
    drag(&band_ctx, &mut band, bar.band(7.0), bar.band(2.0));
    assert_eq!((band.views[0].range, band.views[0].pb.frame), (app.views[0].range, 5), "band and GRAPH choose identical inclusive ranges");
    assert_eq!(band.history.kinds(), vec!["Range"]);

    let (from, to) = (graph_selection_point(&app, 4.0), graph_selection_point(&app, 8.0));
    drag(&ctx, &mut app, from, to);
    assert_eq!((app.views[0].range, app.views[0].pb.frame), (Some((4, 8)), 5));
    assert_eq!(app.history.kinds(), vec!["Range", "Range"], "separate drags remain separate undo actions");
    undo_key(&ctx, &mut app);
    assert_eq!(app.views[0].range, Some((2, 7)));
}

#[test]
fn graph_selection_detached_graph_uses_the_same_range_click_and_undo_behavior() {
    let ctx = egui::Context::default();
    let mut app = graph_selection_setup(&ctx, true);
    assert!(app.dock.main_surface().find_tab(&Pane::Graph).is_none(), "GRAPH is detached");
    assert!(app.views[0].graph_rect.is_none(), "this is the detached GRAPH panel, not a 3D overlay");
    let (from, to) = (graph_selection_point(&app, 2.0), graph_selection_point(&app, 7.0));
    drag(&ctx, &mut app, from, to);
    assert_eq!((app.views[0].range, app.views[0].pb.frame), (Some((2, 7)), 5));
    assert_eq!(app.history.kinds(), vec!["Range"]);
    undo_key(&ctx, &mut app);
    assert_eq!((app.views[0].range, app.views[0].pb.frame), (None, 5));
    redo_key(&ctx, &mut app);
    assert_eq!(app.views[0].range, Some((2, 7)));
    idle(&ctx, &mut app);
    let p = graph_selection_point(&app, 3.0);
    click_at(&ctx, &mut app, p);
    assert_eq!((app.views[0].range, app.views[0].pb.frame), (Some((2, 7)), 3), "plain click still seeks without clearing the selection");
}

#[test]
fn graph_selection_keeps_3d_overlay_drag_as_frame_scrubbing() {
    let ctx = egui::Context::default();
    let (mut app, _) = one_view_with_graph(&ctx);
    app.views[0].range = Some((1, 3));
    app.views[0].pb.set_frame(5, 0.0);
    wait_marker_graph(&ctx, &mut app, 0);
    app.quiet();
    app.history.undo.clear();
    app.history.redo.clear();
    let (from, to) = (graph_selection_point(&app, 2.0), graph_selection_point(&app, 7.0));
    drag(&ctx, &mut app, from, to);
    assert_eq!((app.views[0].range, app.views[0].pb.frame), (Some((1, 3)), 7), "graph_float.rs retains frame scrubbing");
    assert_eq!(app.history.kinds(), vec!["Frame"]);
    undo_key(&ctx, &mut app);
    assert_eq!((app.views[0].range, app.views[0].pb.frame), (Some((1, 3)), 5));
}

#[test]
fn graph_selection_floating_plot_scrubs_live_while_topology_is_held() {
    let ctx = egui::Context::default();
    let mut app = one_view(&ctx);
    let release = app.views[0].lanes.hold_marker_topology();
    app.views[0].select(0, false);
    frame_with(&ctx, &mut app, vec![]);
    let rect = app.views[0].graph_rect.unwrap();
    assert!(app.views[0].lanes.marker_topology_pending());
    let x = |frame| tracks_frame_x(rect, 0, 9, frame);
    let at = |frame| egui::pos2(x(frame), rect.center().y);
    let from = at(2);
    frame_with(&ctx, &mut app, vec![egui::Event::PointerMoved(from), graph_selection_primary(from, true)]);
    for frame in [6, 8] {
        frame_with(&ctx, &mut app, vec![egui::Event::PointerMoved(at(frame))]);
        assert_eq!(app.views[0].pb.frame, frame, "scrub while the mouse is still held");
        assert_eq!(app.views[0].range, None);
        assert_eq!(app.views[0].primary, Some(0));
    }
    frame_with(&ctx, &mut app, vec![graph_selection_primary(at(8), false)]);

    // The navigation strip still paints at the top while the lanes are absent.
    click_at(&ctx, &mut app, egui::pos2(x(4), rect.top() + graph::NAV_H * 0.5));
    assert_eq!(app.views[0].pb.frame, 4);
    idle(&ctx, &mut app);

    let area = app.views[0].scene_rect;
    let view_tag = view_tab(&ctx, &app, 0);
    let name_w = marker_name_w(&ctx);
    let points = |app: &TakViewerApp| graph_float::test_points(
        Kind::Marker, &app.settings.graph_boxes[0], area, view_tag, name_w,
    );
    let tag = points(&app)[0];
    click_at(&ctx, &mut app, tag);
    assert_eq!(app.views[0].pb.frame, 4, "the tag keeps its click");
    assert_eq!(app.views[0].graph_rect, Some(rect));
    idle(&ctx, &mut app);
    drag(&ctx, &mut app, tag, tag + egui::vec2(0.0, -50.0));
    let moved = app.views[0].graph_rect.unwrap();
    assert!((moved.min - rect.min - egui::vec2(0.0, -50.0)).length() < 0.5);
    assert_eq!(app.views[0].pb.frame, 4, "moving the tag doesn't scrub");
    let fold = points(&app)[2];
    click_at(&ctx, &mut app, fold);
    assert!(app.settings.graph_boxes[0].collapsed && app.views[0].graph_rect.is_none());
    idle(&ctx, &mut app);
    let unfold = points(&app)[2];
    click_at(&ctx, &mut app, unfold);
    assert!(app.views[0].graph_rect.is_some());
    let to_panel = points(&app)[1];
    click_at(&ctx, &mut app, to_panel);
    assert!(!app.settings.graph_float && dock::has(&app.dock, Pane::Graph));
    assert_eq!((app.views[0].pb.frame, app.views[0].primary), (4, Some(0)));
    release.send(()).unwrap();
    wait_marker_graph(&ctx, &mut app, 0);
}

#[test]
fn graph_selection_panel_input_works_while_topology_is_held() {
    use graph::tracks::Layout;
    for detached in [false, true] {
        for layout in [Layout::Channels, Layout::Combined] {
            let ctx = egui::Context::default();
            let mut app = one_view(&ctx);
            app.set_graph_float(false);
            set_graph(&mut app, layout);
            if detached {
                dock::hide(&mut app.dock, Pane::Graph);
                let window = app.dock.add_window(vec![Pane::Graph]);
                app.dock.get_window_state_mut(window).unwrap()
                    .set_position(egui::pos2(300.0, 150.0))
                    .set_size(egui::vec2(800.0, 400.0));
            }
            // Register the panel before the selection that opens the plot.
            frame_with(&ctx, &mut app, vec![]);
            let release = app.views[0].graph.hold_marker_topology();
            app.views[0].select(0, false);
            let out = frame_with(&ctx, &mut app, vec![]);
            assert!(marker_curves(&app, 0).marker_topology_pending());
            let nav = graph_selection_fill_rects(&out, theme::NAV_BG).into_iter()
                .filter(|rect| (rect.height() - graph::NAV_H).abs() < 0.01).max_by(|a, b| a.width().total_cmp(&b.width()))
                .expect("the GRAPH frame strip is painted");
            let chip = text_rects(&out, if layout == Layout::Combined { "Combined · M" } else { "Selected · M" })[0];
            let x = |frame| tracks_frame_x(nav, 0, 9, frame);
            let point = |frame| egui::pos2(x(frame), chip.bottom() + 12.0);
            let click = point(9);

            frame_with(&ctx, &mut app, vec![egui::Event::PointerMoved(click), graph_selection_primary(click, true)]);
            frame_with(&ctx, &mut app, vec![graph_selection_primary(click, false)]);
            assert_eq!((app.views[0].pb.frame, app.views[0].primary), (9, Some(0)), "{layout:?}, detached={detached}");
            drag(&ctx, &mut app, egui::pos2(x(3), nav.center().y), egui::pos2(x(5), nav.center().y));
            assert_eq!((app.views[0].pb.frame, app.views[0].range), (5, None));
            click_at(&ctx, &mut app, chip.center());
            assert_eq!(app.views[0].pb.frame, 5, "the cell's name keeps its click");
            drag(&ctx, &mut app, point(2), point(7));
            assert_eq!((app.views[0].range, app.views[0].pb.frame), (Some((2, 7)), 5));
            assert!(marker_curves(&app, 0).marker_topology_pending());
            release.send(()).unwrap();
            wait_marker_graph(&ctx, &mut app, 0);
            click_at(&ctx, &mut app, click);
            assert_eq!((app.views[0].pb.frame, app.views[0].primary), (9, Some(0)));
        }
    }
}

#[test]
fn adjust_the_flag_under_the_graph_then_delete() {
    for (name, how) in [("flag dragged", 0), ("ruler clicked", 1), ("curve clicked", 2), ("range dragged in plot", 3)] {
        let ctx = egui::Context::default();
        let mut app = graph_selection_setup(&ctx, false);
        app.views[0].range = Some((2, 6));
        frame_with(&ctx, &mut app, vec![]);
        let out = frame_with(&ctx, &mut app, vec![]);
        let shade = graph_selection_fill_rects(&out, theme::RANGE.gamma_multiply(0.25)).into_iter().max_by(|a,b| a.bottom().total_cmp(&b.bottom())).expect("yellow ruler");
        let y = graph_selection_point(&app, 5.0);
        match how {
            0 => drag(&ctx, &mut app, shade.left_center(), shade.center()),
            1 => { click_at(&ctx, &mut app, shade.center()); }
            2 => { click_at(&ctx, &mut app, y); }
            _ => { let (a, b) = (graph_selection_point(&app, 7.0), graph_selection_point(&app, 3.0)); drag(&ctx, &mut app, a, b); }
        }
        let range = app.views[0].range;
        app.takm_note = None;
        frame_with(&ctx, &mut app, vec![key_event(Key::Delete, true, Modifiers::NONE)]);
        let ran = app.marker_job_running(0) || app.takm_note.as_ref().is_some_and(|(n, _)| !n.contains("지우지 않았어요"));
        assert!(ran && range.is_some(), "{name}: focus {:?}, range {range:?}, note {:?}", key_focus::target(&ctx), app.takm_note);
    }
}
