use crate::app::*;
use super::support::*;
use super::graph_selection::{graph_selection_point, graph_selection_setup};
use super::key_focus::delete_focus_click;

pub(super) fn graph_convenience_tap(ctx: &egui::Context, app: &mut TakViewerApp, key: Key, modifiers: Modifiers) {
    frame_with(ctx, app, vec![key_event(key, true, modifiers), key_event(key, false, modifiers)]);
}

#[test]
fn graph_fit_uses_last_clicked_plot_and_exact_keys() {
    use graph::tracks::{zoom_extent, Layout};
    for (layout, detached) in [(Layout::Channels, false), (Layout::Combined, true), (Layout::Tracks, false)] {
        let ctx = egui::Context::default();
        let mut app = graph_selection_setup(&ctx, detached);
        set_graph(&mut app, layout);
        let id = app.views[0].file_id;
        let shot = frame_with(&ctx, &mut app, vec![]);
        if layout == Layout::Combined {
            assert_eq!(text_rects(&shot, "Combined · M · N").len(), 1);
        }
        let (surface, node, _) = app.dock.find_tab(&Pane::Graph).unwrap();
        let plot = app.dock[surface][node].rect().unwrap().center();
        let full = Some((-0.5, 9.5));
        app.views[0].set_range(3, 5);
        frame_with(&ctx, &mut app, vec![egui::Event::PointerMoved(plot)]);
        graph_convenience_tap(&ctx, &mut app, Key::F, Modifiers::NONE);
        assert_eq!(zoom_extent(&ctx, id), full, "{layout:?} hover cannot claim F");
        assert_eq!(app.views[0].pb.working_range(), (0, 9));
        let mut click = delete_focus_click(plot);
        click.push(key_event(Key::F, true, Modifiers::NONE));
        click.push(key_event(Key::F, false, Modifiers::NONE));
        frame_with(&ctx, &mut app, click);
        assert_eq!(key_focus::target(&ctx), key_focus::Target::Graph(0, 0));
        assert_eq!(zoom_extent(&ctx, id), Some((2.5, 5.5)));
        assert_eq!(app.views[0].pb.working_range(), (3, 5), "playback stays in the fitted range, as in Motive");

        let scene = app.views[0].scene_rect.left_center() + egui::vec2(20.0, 0.0);
        frame_with(&ctx, &mut app, vec![egui::Event::PointerMoved(scene)]);
        let camera = app.views[0].cam;
        let ctrl_shift = Modifiers::SHIFT | Modifiers::CTRL;
        graph_convenience_tap(&ctx, &mut app, Key::F, ctrl_shift);
        assert_eq!(zoom_extent(&ctx, id), Some((2.5, 5.5)));
        app.views[0].range = None;
        graph_convenience_tap(&ctx, &mut app, Key::F, Modifiers::NONE);
        assert_eq!(zoom_extent(&ctx, id), Some((2.5, 5.5)), "no edit range");
        assert_eq!(app.views[0].pb.working_range(), (3, 5), "no edit range");

        app.views[0].graph.zoom_mut(0).unwrap().magnify(4.0);
        let frame = app.views[0].pb.frame;
        frame_with(&ctx, &mut app, vec![key_event(Key::M, true, Modifiers::NONE),
            key_event(Key::F, true, Modifiers::SHIFT), key_event(Key::F, false, Modifiers::SHIFT)]);
        assert_eq!(zoom_extent(&ctx, id), Some((2.5, 5.5)), "held M owns input");
        frame_with(&ctx, &mut app, vec![key_event(Key::Escape, true, Modifiers::NONE),
            key_event(Key::M, false, Modifiers::NONE)]);
        graph_convenience_tap(&ctx, &mut app, Key::F, Modifiers::SHIFT);
        assert_eq!(zoom_extent(&ctx, id), full);
        assert_eq!(app.views[0].pb.working_range(), (0, 9));
        assert_eq!(app.views[0].cam, camera, "leaving the graph with the pointer keeps its focus");
        assert_eq!(app.views[0].pb.frame, frame);
        assert!(!app.views[0].graph.zoomed());
    }
}

#[test]
fn f_in_a_graph_limits_playback_and_leaves_the_frame_and_the_yellow_range() {
    let ctx = egui::Context::default();
    let mut app = graph_selection_setup(&ctx, false);
    app.views[0].set_range(3, 5);
    app.views[0].pb.set_frame(8, 0.0);
    app.quiet();
    frame_with(&ctx, &mut app, vec![]);
    let graph = place_of(&app, Pane::Graph).center();
    click_at(&ctx, &mut app, graph);
    app.views[0].pb.set_frame(8, 0.0);
    app.quiet();
    let before = app.history.actions.len();
    graph_convenience_tap(&ctx, &mut app, Key::F, Modifiers::NONE);
    let view = &app.views[0];
    assert_eq!((view.pb.working_range(), view.range, view.pb.frame), ((3, 5), Some((3, 5)), 8));
    assert_eq!(app.history.actions[before..], ["PlaybackControls"]);
    app.views[0].pb.set_frame(0, 0.0);
    assert_eq!(app.views[0].pb.frame, 0, "a frame outside can still be looked at");
    app.quiet();
    let before = app.history.actions.len();
    graph_convenience_tap(&ctx, &mut app, Key::F, Modifiers::SHIFT);
    let view = &app.views[0];
    assert_eq!((view.pb.working_range(), view.range, view.pb.frame), ((0, 9), Some((3, 5)), 0));
    assert_eq!(app.history.actions[before..], ["PlaybackControls"]);
}

#[test]
fn graph_lock_button_captures_selection_and_stays_after_ctrl_z() {
    let ctx = egui::Context::default();
    let mut app = graph_selection_setup(&ctx, false);
    app.views[0].clear_selection();
    click_graph_tool(&ctx, &mut app, "Lock Selection");
    assert!(app.views[0].graph_view.lock.is_none(), "empty selection cannot lock");

    app.views[0].select(0, false);
    frame_with(&ctx, &mut app, vec![]);
    click_graph_tool(&ctx, &mut app, "Lock Selection");
    assert!(app.views[0].graph_view.lock.is_some());
    assert_eq!(app.history.actions.last().map(String::as_str), Some("GraphLock"));
    app.views[0].select(1, false);
    app.quiet();
    let out = frame_with(&ctx, &mut app, vec![]);
    let graph = place_of(&app, Pane::Graph);
    let (first, second) = {
        let data = app.views[0].data.as_ref().unwrap();
        (data.markers[0].name.clone(), data.markers[1].name.clone())
    };
    let shown = |out: &egui::FullOutput, name: &str| text_rects(out, &format!("Selected · {name}")).iter().any(|r| graph.contains(r.center()));
    assert!(shown(&out, &first) && !shown(&out, &second));
    graph_convenience_tap(&ctx, &mut app, Key::Z, ctrl());
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(shown(&out, &first) && !shown(&out, &second), "the lock is no undo step");

    click_graph_tool(&ctx, &mut app, "Lock Selection");
    assert!(app.views[0].graph_view.lock.is_none(), "second click follows the scene again");
    click_graph_tool(&ctx, &mut app, "Lock Selection");
    assert!(app.views[0].graph_view.lock.is_some());
    app.views[0].graph.zoom_mut(0).unwrap().magnify(8.0);
    let (_tx, rx) = std::sync::mpsc::channel();
    app.views[0].show(views::sample_data("new-graph-file.tak", &["A", "B"]), rx, 100, 1.0, 0.0);
    assert!(app.views[0].graph_view.lock.is_none());
    assert!(!app.views[0].graph.zoomed());
}

/// Narrow GRAPH puts some of its tools in the toolbar's overflow menu.
fn click_graph_tool(ctx: &egui::Context, app: &mut TakViewerApp, name: &str) {
    idle(ctx, app);
    let mut out = frame_with(ctx, app, vec![]);
    if text_rects(&out, name).is_empty() {
        let graph = place_of(app, Pane::Graph);
        let overflow = text_rects(&out, "···").into_iter().find(|r| graph.contains(r.center())).unwrap();
        out = click_at(ctx, app, overflow.center());
    }
    let buttons = text_rects(&out, name);
    assert_eq!(buttons.len(), 1, "the graph toolbar or menu shows {name} once");
    click_at(ctx, app, buttons[0].center());
}

#[test]
fn combined_layout_reads_and_writes_through_settings() {
    use crate::model::graph_cells::Layout as Cells;
    let ctx = egui::Context::default();
    let mut app = graph_selection_setup(&ctx, false);
    let combined = Cells::of(graph::tracks::Layout::Combined);
    set_graph(&mut app, graph::tracks::Layout::Combined);
    frame_with(&ctx, &mut app, vec![]);
    let saved = ron::from_str::<Settings>(&ron::to_string(&app.settings).unwrap()).unwrap();
    assert_eq!(saved.graph_start(), combined, "the next file opens with it");
    assert_eq!((app.views[0].graph.layout.clone(), app.settings.graph_start()), (Some(combined.clone()), combined));
}

#[test]
fn graph_value_drag_changes_only_the_pressed_lane_and_toolbar_resets_it() {
    let ctx = egui::Context::default();
    let mut app = graph_selection_setup(&ctx, false);
    let before = marker_curves(&app, 0).drew().ranges.clone();
    let at = graph_selection_point(&app, 5.0);
    let down = |pos, pressed| egui::Event::PointerButton {
        pos, pressed, button: egui::PointerButton::Secondary, modifiers: Modifiers::NONE,
    };
    frame_with(&ctx, &mut app, vec![egui::Event::PointerMoved(at), down(at, true)]);
    let source_builds = marker_curves(&app, 0).builds;
    let mut above = at;
    let mut last_range = before[1];
    for dy in [22.0, 13.0, -5.0] {
        above.y -= dy;
        frame_with(&ctx, &mut app, vec![egui::Event::PointerMoved(above)]);
        let drew = marker_curves(&app, 0).drew();
        assert_ne!(drew.ranges[1], last_range, "every move changes the live value extent");
        assert_eq!(drew.remade, 0, "drag reuses the prepared curve shapes");
        assert_eq!(marker_curves(&app, 0).builds, source_builds);
        last_range = drew.ranges[1];
    }
    frame_with(&ctx, &mut app, vec![down(above, false)]);
    assert_eq!(marker_curves(&app, 0).drew().remade, 1, "release prepares exact shapes once for the dragged lane");
    let after = &marker_curves(&app, 0).drew().ranges;
    assert_eq!(after[0], before[0]);
    assert_eq!(after[2], before[2]);
    assert_ne!(after[1], before[1]);
    assert_eq!(app.views[0].range, None);
    click_graph_tool(&ctx, &mut app, "Auto Extents");
    assert_eq!(marker_curves(&app, 0).drew().ranges, before);
    assert!(!app.views[0].graph.zoomed());
    assert_eq!(marker_curves(&app, 0).builds, source_builds, "reset reuses the source curves");

    app.views[0].set_range(4, 4);
    click_graph_tool(&ctx, &mut app, "Zoom Fit");
    assert_eq!(graph::tracks::zoom_extent(&ctx, app.views[0].file_id), Some((3.5, 4.5)));
    assert_eq!(app.views[0].range, Some((4, 4)));
}

#[test]
fn graph_tracks_wheel_scrolls_rows_without_changing_time_extent() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    let names: Vec<_> = (0..80).map(|i| format!("Track {i:02}")).collect();
    let refs: Vec<_> = names.iter().map(String::as_str).collect();
    let (_tx, rx) = std::sync::mpsc::channel();
    app.views[0].show(views::sample_data("scroll.tak", &refs), rx, 10, 1.0, 0.0);
    set_graph(&mut app, graph::tracks::Layout::Tracks);
    app.set_graph_float(false);
    let file_id = app.views[0].file_id;
    let plot = graph::tracks::graph_id(file_id).with("tracks_body");
    let release = app.views[0].tracks.hold_marker_order();
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    // Labeling can paint the same name before Tracks receives its order.
    loop {
        let out = frame_with(&ctx, &mut app, vec![]);
        if let Some(response) = ctx.read_response(plot) {
            let names_in_window = text_rects(&out, &names[0]);
            if !names_in_window.is_empty() {
                assert!(names_in_window.iter().all(|rect| !response.interact_rect.contains(rect.center())));
                assert_eq!(app.views[0].tracks.scroll_pass.unwrap().rows, 0);
                assert!(!text_rects(&out, "Loading tracks…").is_empty());
                break;
            }
        }
        watchdog.pause(|| format!("Tracks order held: {:?}", app.views[0].tracks.scroll_pass));
    }
    release.send(()).unwrap();

    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    let body = loop {
        let out = frame_with(&ctx, &mut app, vec![]);
        if let Some(response) = ctx.read_response(plot) {
            let body = response.interact_rect;
            if app.views[0].tracks.scroll_pass.is_some_and(|pass| pass.rows == names.len())
                && text_rects(&out, &names[0]).iter().any(|rect| body.contains(rect.center()))
            {
                break body;
            }
        }
        watchdog.pause(|| format!("Tracks order for file {file_id}: {:?}", app.views[0].tracks.scroll_pass));
    };
    let extent = graph::tracks::zoom_extent(&ctx, file_id);
    let wheel_points = 620.0;
    frame_with(&ctx, &mut app, vec![
        egui::Event::PointerMoved(body.center()),
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -wheel_points),
            modifiers: Modifiers::NONE,
        },
    ]);
    let first_scroll = app.views[0].tracks.scroll_pass.unwrap();
    assert!(first_scroll.committed_offset > 0.0,
        "the first wheel over painted Tracks rows must move them: {first_scroll:?}");
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    let out = loop {
        let out = frame_with(&ctx, &mut app, vec![]);
        let pass = app.views[0].tracks.scroll_pass.unwrap();
        // egui applies smoothed wheel input after laying out this pass's viewport.
        if (pass.committed_offset - wheel_points).abs() < 0.01
            && pass.painted_offset == pass.committed_offset
        {
            break out;
        }
        watchdog.pause(|| format!("Tracks wheel {wheel_points} pt for file {file_id}: {pass:?}"));
    };
    let later_row_visible = |out: &egui::FullOutput| names[20..].iter().any(|name|
        text_rects(out, name).iter().any(|rect| body.contains(rect.center())));
    assert!(text_rects(&out, &names[0]).iter().all(|rect| !body.contains(rect.center())));
    assert!(later_row_visible(&out));
    assert_eq!(graph::tracks::zoom_extent(&ctx, file_id), extent);
}

#[test]
fn tracks_toolbar_shows_zoom_fit_in_both_graph_positions() {
    for detached in [false, true] {
        let ctx = egui::Context::default();
        let mut app = graph_selection_setup(&ctx, detached);
        set_graph(&mut app, graph::tracks::Layout::Tracks);
        app.views[0].set_range(3, 5);
        let out = frame_with(&ctx, &mut app, vec![]);
        assert_eq!(text_rects(&out, "Zoom Fit").len(), 1, "detached {detached}");
    }
}

#[test]
fn graph_fit_keeps_orthographic_camera_and_scene_fit_keeps_graph_extent() {
    let ctx = egui::Context::default();
    let mut app = graph_selection_setup(&ctx, false);
    let view = &mut app.views[0];
    view.cam.preset = crate::model::camera::Preset::Top;
    view.cam.distance = 20.0;
    view.pb.set_working_range(0, 2, 0.0);
    view.set_range(3, 5);
    let id = view.file_id;
    frame_with(&ctx, &mut app, vec![]);

    let camera = app.views[0].cam;
    let graph = place_of(&app, Pane::Graph).center();
    click_at(&ctx, &mut app, graph);
    graph_convenience_tap(&ctx, &mut app, Key::F, Modifiers::NONE);
    assert_eq!(app.views[0].cam, camera);
    let extent = graph::tracks::zoom_extent(&ctx, id);
    assert_eq!(extent, Some((2.5, 5.5)));
    assert_eq!(app.views[0].pb.working_range(), (3, 5));

    let scene = app.views[0].scene_rect.left_center() + egui::vec2(20.0, 0.0);
    click_at(&ctx, &mut app, scene);
    graph_convenience_tap(&ctx, &mut app, Key::F, Modifiers::SHIFT);
    frame_with(&ctx, &mut app, vec![]);
    assert_eq!(app.views[0].cam.preset, crate::model::camera::Preset::Top);
    assert_ne!(app.views[0].cam.distance, camera.distance);
    assert_eq!(graph::tracks::zoom_extent(&ctx, id), extent);
    assert_eq!(app.views[0].pb.working_range(), (3, 5), "F and Shift+F in the 3D view leave it");
}
