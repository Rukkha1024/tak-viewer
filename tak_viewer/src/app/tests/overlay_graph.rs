use crate::app::*;
use super::support::*;

#[test]
fn the_graph_draws_the_laid_over_files_marker_of_the_same_name_dashed_on_one_scale() {
    let ctx = egui::Context::default();
    let _dir_guard = comment_dir("pair_graph");
    let dir = _dir_guard.to_path_buf();
    let (mut app, f) = pair_app(&ctx, &dir);
    // GRAPH alone below the view: closing it gives the view its size back.
    dock::graph_below(&mut app.dock);
    app.set_graph_float(true);
    let n = marker_index(&app, "N");
    app.views[0].select(n, false);
    wait_marker_graph(&ctx, &mut app, 0);
    assert!(app.views[0].graph_rect.is_some(), "the graph floats");
    // Compare the cached redraws after installing each configuration.
    frame_with(&ctx, &mut app, vec![]);
    // Without an overlay: solid lines only, no legend.
    let alone = app.views[0].lanes.drew().clone();
    assert_eq!((alone.solid, alone.dashed, alone.legend), (3, 0, false));
    assert!((alone.ranges[0].0 - 100.0).abs() < 1e-3 && alone.ranges[0].0 == alone.ranges[0].1, "x of N = 0.1 m: {:?}", alone.ranges[0]);
    assert!(app.views[0].lanes.pair_now().is_none());

    // b.tak laid over: N of b dashed in the same lanes, one range over both.
    lay_over(&ctx, &mut app, &f[1]);
    overlay_arrive_as(&ctx, &mut app, 0, pair_take(&f[1], &["M", "N", "U"], true));
    wait_marker_graph(&ctx, &mut app, 0);
    let pair = app.views[0].lanes.pair_now().expect("a second file");
    assert_eq!(pair.lanes.len(), 3);
    let frames = |run: &Vec<[f64; 2]>| (run[0][0], run.last().unwrap()[0]);
    assert_eq!(pair.lanes[0].runs.iter().map(frames).collect::<Vec<_>>(), vec![(0.0, 3.0), (6.0, 9.0)], "its gap breaks the dashed line");
    let both = app.views[0].lanes.drew().clone();
    assert_eq!((both.solid, both.dashed, both.legend), (3, 6, true));
    assert!(both.dashes > 6, "drawn as dashes: {}", both.dashes);
    let (lo, hi) = both.ranges[0];
    assert!((lo - 100.0).abs() < 1e-3 && (hi - 150.0).abs() < 1e-3, "x covers both files: {lo} {hi}");
    let builds = (app.views[0].lanes.builds, app.views[0].lanes.pair_builds);
    assert_eq!(builds.1, 1);

    // Key 2 hides the dashed line, key 1 the solid one; the range never moves.
    for (key, shown, solid, dashed) in [(Key::Num2, [true, false, true], 3, 0), (Key::Num1, [false, false, true], 0, 0), (Key::Num2, [false, true, true], 0, 6), (Key::Num1, [true, true, true], 3, 6)] {
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, key)]);
        wait_marker_graph(&ctx, &mut app, 0);
        let d = app.views[0].lanes.drew().clone();
        assert_eq!((app.views[0].shown, d.solid, d.dashed, d.legend), (shown, solid, dashed, true), "{key:?}");
        assert_eq!(d.ranges, both.ranges, "same scale shown or hidden ({shown:?})");
    }
    assert_eq!((app.views[0].lanes.builds, app.views[0].lanes.pair_builds), builds, "nothing built again for frames or hide / show");

    // The GRAPH pane draws the same.
    app.set_graph_float(false);
    wait_marker_graph(&ctx, &mut app, 0);
    let pane = marker_curves(&app, 0).drew().clone();
    assert!(dock::has(&app.dock, Pane::Graph) && app.views[0].graph_rect.is_none());
    assert_eq!((pane.solid, pane.dashed, pane.legend, pane.ranges), (3, 6, true, both.ranges.clone()));
    app.set_graph_float(true);
    wait_marker_graph(&ctx, &mut app, 0);

    // M is the same in both files: dashed under the solid line.
    app.views[0].select(marker_index(&app, "M"), false);
    wait_marker_graph(&ctx, &mut app, 0);
    let m = app.views[0].lanes.drew().clone();
    assert_eq!((m.solid, m.dashed, m.legend, m.ranges[0]), (3, 3, true, (0.0, 0.0)), "x of M = 0 in both");
    // Q is not in b, U is unlabeled: nothing extra, the graph as without an overlay.
    for name in ["Q", "U"] {
        app.views[0].select(marker_index(&app, name), false);
        wait_marker_graph(&ctx, &mut app, 0);
        let d = app.views[0].lanes.drew().clone();
        assert!(app.views[0].lanes.pair_now().is_some_and(|p| p.lanes.is_empty()), "{name}");
        assert_eq!((d.solid, d.dashed, d.legend), (3, 0, false), "{name}");
    }
    // Taken off: N's graph exactly as before the overlay.
    app.views[0].select(n, false);
    wait_marker_graph(&ctx, &mut app, 0);
    app.overlay_off(0);
    wait_marker_graph(&ctx, &mut app, 0);
    frame_with(&ctx, &mut app, vec![]);
    assert!(app.views[0].lanes.pair_now().is_none());
    assert_eq!(*app.views[0].lanes.drew(), alone);
}
