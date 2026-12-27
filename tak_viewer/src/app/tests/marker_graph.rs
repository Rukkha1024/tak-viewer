use crate::app::*;
use super::support::*;

// ───────────── v0.27.0: every selected marker in the X / Y / Z graph ─────────────

#[test]
fn every_selected_marker_is_in_the_graph_lanes_in_the_lane_colors_with_overlay_bands_and_both_places() {
    // Every marker's curve in its lane's colour, X red, Y green, Z blue, solid and dashed.
    let lane_colors = |n: usize| vec![vec![theme::AXIS_X; n], vec![theme::AXIS_Y; n], vec![theme::AXIS_Z; n]];
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("multi_graph");
    let dir = _dir_guard.to_path_buf();
    let (mut app, f) = pair_app_named(&ctx, &dir, "a.takm");
    app.set_graph_float(true);
    wait_comment_ids(&ctx, &mut app, 0);
    let (m, n, q) = (marker_index(&app, "M"), marker_index(&app, "N"), marker_index(&app, "Q"));
    let drawn_graph = |app: &mut TakViewerApp| {
        wait_marker_graph(&ctx, app, 0);
        frame_with(&ctx, app, vec![]);
        marker_curves(app, 0).drew().clone()
    };
    // One marker: X red, Y green, Z blue, as before.
    app.views[0].select(n, false);
    let one = drawn_graph(&mut app);
    assert_eq!((one.solid, one.colors.clone()), (3, vec![vec![theme::AXIS_X], vec![theme::AXIS_Y], vec![theme::AXIS_Z]]));
    // Ctrl+click Q, then M: three curves in every lane (LABELS order M, N, Q whatever the
    // clicks), all in the lane's colour; one range over all (x of M, N, Q = 0, 100, 300 mm).
    app.views[0].select(q, true);
    app.views[0].select(m, true);
    let three = drawn_graph(&mut app);
    assert!(app.views[0].graph_rect.is_some(), "the graph floats");
    assert_eq!(three.colors, lane_colors(3));
    assert_eq!((three.solid, three.dashed, three.legend), (9, 0, false));
    let near = |(lo, hi): (f64, f64), want: (f64, f64)| (lo - want.0).abs() < 1e-3 && (hi - want.1).abs() < 1e-3;
    assert!(near(three.ranges[0], (0.0, 300.0)), "{:?}", three.ranges[0]);
    assert_eq!(app.views[0].primary, Some(m), "the other panes keep following the last one clicked");
    let builds = (app.views[0].lanes.builds, app.views[0].comments.spans.builds);
    for _ in 0..5 {
        frame_with(&ctx, &mut app, vec![]);
    }
    assert_eq!((app.views[0].lanes.builds, app.views[0].comments.spans.builds), builds, "nothing built again frame by frame");
    // Taking M away keeps N and Q's lanes; back to N alone: exactly as before.
    app.views[0].select(m, true);
    assert_eq!(drawn_graph(&mut app).colors, lane_colors(2));
    app.views[0].select(n, false);
    assert_eq!(drawn_graph(&mut app), one);

    // Comment bands: one for each Comment naming any graphed marker, once each.
    app.views[0].select(m, false);
    app.views[0].select(n, true);
    app.views[0].select(q, true);
    app.add_comment(&ctx, 0, vec!["N".into(), "Q".into()], 2, 4);
    app.add_comment(&ctx, 0, vec!["U".into()], 5, 6);
    app.add_comment(&ctx, 0, vec!["M".into()], 7, 7);
    assert_eq!(drawn_graph(&mut app).bands, 2, "N+Q once, M once, U is not graphed");

    // b.tak laid over: M and N of b dashed in the lanes' colours (Q is not in b); keys 1 / 2.
    lay_over(&ctx, &mut app, &f[1]);
    overlay_arrive_as(&ctx, &mut app, 0, pair_take(&f[1], &["M", "N", "U"], true));
    let both = drawn_graph(&mut app);
    assert_eq!(both.dash_colors, vec![vec![theme::OVERLAY_COLORS[0]; 2]; 3]);
    assert_eq!(both.colors, three.colors);
    assert!(both.legend && both.dashed > 0);
    assert!(near(both.ranges[0], (0.0, 300.0)), "x of N in b (150 mm) is inside: {:?}", both.ranges[0]);
    for (key, shown) in [(Key::Num2, [true, false, true]), (Key::Num1, [false, false, true]), (Key::Num2, [false, true, true]), (Key::Num1, [true, true, true])] {
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, key)]);
        let d = drawn_graph(&mut app);
        assert_eq!(app.views[0].shown, shown);
        assert_eq!((d.colors.iter().all(Vec::is_empty), d.dash_colors.iter().all(Vec::is_empty)), (!shown[0], !shown[1]), "{key:?}");
        assert_eq!(d.ranges, both.ranges, "the range does not jump ({shown:?})");
    }

    // The GRAPH pane draws the same.
    app.set_graph_float(false);
    let pane = drawn_graph(&mut app);
    assert!(dock::has(&app.dock, Pane::Graph) && app.views[0].graph_rect.is_none());
    assert_eq!((pane.colors, pane.dash_colors, pane.ranges, pane.bands), (both.colors, both.dash_colors, both.ranges, 2));

    // v0.29.0 hover: the mouse over N's curve (x of N = 100 mm, lane X) in the GRAPH pane and
    // in the floating graph: N thick in the three lanes and its name by the pointer. Display
    // only: no action to undo, the frame and the selection stay.
    let x_of_n = 100.0;
    for float in [false, true] {
        app.set_graph_float(float);
        let before = drawn_graph(&mut app);
        let (acts, frame, selected) = (app.history.actions.len(), app.views[0].pb.frame, app.views[0].selected.clone());
        let f = app.views[0].pb.frame as f64 + 0.3;
        let p = before.point(0, f, x_of_n).expect("lane X drawn");
        frame_with(&ctx, &mut app, vec![egui::Event::PointerMoved(p)]);
        let h = drawn_graph(&mut app);
        assert_eq!((h.hovered, h.hover_lanes), (Some(graph::Curve { marker: 1, file_slot: 0 }), 3), "float {float}");
        assert_eq!(h.hover_text.map(|t| t.0).as_deref(), Some("N"), "float {float}");
        assert_eq!((h.colors, h.ranges), (before.colors.clone(), before.ranges.clone()), "nothing else changes");
        assert_eq!((app.history.actions.len(), app.views[0].pb.frame, &app.views[0].selected), (acts, frame, &selected), "float {float}");
        frame_with(&ctx, &mut app, vec![egui::Event::PointerGone]);
        assert_eq!(drawn_graph(&mut app).hovered, None);
    }
    // `--hover N` / `--bench-hover` (agent only): the same without a mouse.
    app.views[0].lanes.hover_at = Some(1);
    let h = drawn_graph(&mut app);
    assert_eq!((h.hovered.map(|c| c.marker), h.hover_text.map(|t| t.0)), (Some(1), Some("N".to_string())));
    app.views[0].lanes.hover_at = None;
    // `--bench-hover`: another curve (or none) every second frame, M, N, Q, none, M …
    let at: Vec<Option<usize>> = (0..10).map(|i| {
        app.bench_hover(i);
        app.views[0].lanes.hover_at
    }).collect();
    assert_eq!(at, [Some(0), Some(0), Some(1), Some(1), Some(2), Some(2), None, None, Some(0), Some(0)]);
    app.views[0].lanes.hover_at = None;
}

#[test]
fn a_box_of_twelve_markers_draws_the_first_eight_in_labels_order() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("multi_graph_limit");
    let dir = _dir_guard.to_path_buf();
    let f = take_files(&dir, &["a.tak"]);
    let names: Vec<String> = (0..12).map(|k| format!("P{k}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.hold_loads = true;
    frame_with(&ctx, &mut app, vec![]);
    app.open(&ctx, f[0].clone());
    frame_with(&ctx, &mut app, vec![]);
    let tx = app.views[0].held.take().expect("a held load (`hold_loads`)");
    tx.send(views::LoadMsg::Markers(Ok((tak_core::view_data::ViewData::build(pair_take(&f[0], &names, false)), vec![])))).unwrap();
    frame_with(&ctx, &mut app, vec![]);
    app.views[0].select_many((0..12).collect(), Some(11), false);
    for float in [true, false] {
        app.set_graph_float(float);
        wait_marker_graph(&ctx, &mut app, 0);
        let d = marker_curves(&app, 0).drew().clone();
        assert_eq!(d.colors, vec![vec![theme::AXIS_X; 8], vec![theme::AXIS_Y; 8], vec![theme::AXIS_Z; 8]], "float {float}");
        let (lo, hi) = d.ranges[0];
        assert!(lo.abs() < 1e-3 && (hi - 700.0).abs() < 1e-3, "P0 … P7 (x = 0 … 700 mm), not P8 … P11: {lo} {hi}");
    }
    let v = &app.views[0];
    let (graphed, total) = graph::lanes::graphed(v.data.as_ref().unwrap(), &v.selected, 11);
    assert_eq!((graphed, total), ((0..8).collect::<Vec<_>>(), 12));
}
