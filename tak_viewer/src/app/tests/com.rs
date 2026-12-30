use crate::app::*;
use super::support::*;
use super::graph_cells::{cells_click, cells_edit, cells_filled, cells_layout, cells_pane, cells_plot, cells_press, cells_texts};
use crate::model::graph_cells::{self as cell_model, Axes, Cell};

#[test]
fn com_display_setting_is_one_action_and_an_old_settings_file_loads() {
    let old: Settings =
        ron::from_str("(scene:(marker_colors:false,grid:false),workspace_roots:[\"existing\"])")
            .unwrap();
    assert!(!old.scene.center_of_mass);
    assert!(!old.scene.marker_colors && !old.scene.grid);
    assert_eq!(old.workspace_roots, ["existing"]);
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    view_action(
        &ctx,
        &mut app,
        "COM",
        |_, app| app.settings.scene.center_of_mass = true,
        |app| app.settings.scene.center_of_mass,
    );
    let saved: Settings = ron::from_str(&ron::to_string(&app.settings).unwrap()).unwrap();
    assert!(saved.scene.center_of_mass);
}

/// A TAK converted to `.takm` and opened as a user opens it: the real reader, no handed-in data.
pub(super) fn open_converted(ctx: &egui::Context, dir: &Path, name: &str, tak: Vec<u8>) -> (TakViewerApp, PathBuf) {
    let source = dir.join(format!("{name}.tak"));
    std::fs::write(&source, tak).unwrap();
    let path = tak_core::takm::convert(&source, None).unwrap().out;
    let mut app = TakViewerApp::build(ctx, None, vec![path.clone()], None, None);
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    while app.views[0].busy() || app.views[0].data.as_ref().is_none_or(|d| d.is_first_pose() || d.is_preview()) {
        frame_with(ctx, &mut app, vec![]);
        watchdog.pause(|| format!("{} is not open", path.display()));
    }
    for _ in 0..3 { frame_with(ctx, &mut app, vec![]); }
    (app, path)
}

/// A person who stands still and faces `heading` (degrees from file +Z towards +X).
fn open_person(ctx: &egui::Context, dir: &Path, heading: f32) -> (TakViewerApp, PathBuf) {
    use tak_core::sample_tak::{sample_full_body_tak, standing_marker};
    open_converted(ctx, dir, "person", sample_full_body_tak(120, |name, _| Some(standing_marker(name, heading))))
}

fn com_balls(out: &egui::FullOutput) -> Vec<egui::Pos2> {
    painted(out).iter().filter_map(|shape| match shape {
        egui::Shape::Circle(c) if c.stroke.color == egui::Color32::from_rgb(255, 154, 60) && c.fill.a() == 128 => Some(c.center),
        _ => None,
    }).collect()
}

fn wait_com(ctx: &egui::Context, app: &mut TakViewerApp) -> egui::FullOutput {
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    loop {
        let out = frame_with(ctx, app, vec![]);
        if !app.body_waiting() { return out; }
        watchdog.pause(|| "COM result".into());
    }
}

#[test]
fn com_ball_does_not_enter_selection_count_labeling_or_take_data() {
    let dir = tak_core::test_support::TempDir::new("tak_viewer_com_paint");
    let ctx = egui::Context::default();
    let (mut app, path) = open_person(&ctx, &dir, 30.0);
    let source = std::fs::read(&path).unwrap();
    // Near enough that no marker is under the ball.
    app.views[0].cam.distance *= 0.5;
    let before = frame_with(&ctx, &mut app, vec![]);
    assert!(com_balls(&before).is_empty() && app.com.idle(), "off: no ball, no work");
    app.settings.scene.center_of_mass = true;
    wait_com(&ctx, &mut app);
    let after = frame_with(&ctx, &mut app, vec![]);

    // The worker's own result, drawn where it is in space.
    let view = &app.views[0];
    let Some(crate::model::body::com::Frame::Position { center: world, .. }) = app.com.frame(0, view.file_id, view.pb.frame) else {
        panic!("a whole body has a center of mass")
    };
    assert!((0.9..1.2).contains(&world.y), "{world:?}");
    let projected = view.cam.view(view.scene_rect);
    let center = projected.project(world).unwrap().0;
    let balls = com_balls(&after);
    assert_eq!(balls.len(), 1);
    assert!(balls[0].distance(center) < 0.5, "{balls:?} {center:?}");

    // Not a marker: the same count on screen, in the data and in Labeling.
    let data = view.data.clone().unwrap();
    let count = data.markers.iter().filter(|m| m.present(view.pb.frame)).count();
    assert_eq!(count, 40);
    let shown = |out: &egui::FullOutput| text_rects(out, &format!("{count} Markers"));
    assert!(!shown(&before).is_empty());
    assert_eq!(shown(&before), shown(&after));
    assert_eq!(data.markers.len(), tak_core::tak::read_take(&path).unwrap().trajectories.len());
    data.prepare_marker_order();
    assert_eq!(data.marker_order_handle().get().unwrap().indices.len(), data.markers.len());

    // Neither a click nor a box takes it. A real marker is taken, so the click works.
    let place = |marker: usize| {
        let track = &data.take.trajectories[data.markers[marker].traj];
        projected.project(tak_core::geom::Vec3::from_arr(track.xyz[0])).map(|(at, _)| at)
    };
    // Behind the camera = nowhere near.
    let gap = |marker: usize| place(marker).map_or(f32::INFINITY, |at| at.distance(center));
    let nearest = (0..data.markers.len()).min_by(|&a, &b| gap(a).total_cmp(&gap(b))).unwrap();
    assert!(gap(nearest) > 20.0, "a marker lies {} px from the ball, so this test would prove nothing", gap(nearest));
    click_at(&ctx, &mut app, place(nearest).unwrap());
    assert_eq!(app.views[0].selected, [nearest].into());
    app.views[0].clear_selection();
    click_at(&ctx, &mut app, center);
    assert!(app.views[0].selected.is_empty(), "COM cannot be picked");
    drag(&ctx, &mut app, center - egui::vec2(8.0, 8.0), center + egui::vec2(8.0, 8.0));
    assert!(app.views[0].selected.is_empty(), "COM cannot be box selected");

    app.save_markers(&ctx, 0, false, false);
    assert!(!app.views[0].marker_dirty());
    assert_eq!(std::fs::read(&path).unwrap(), source);
}

#[test]
fn com_reports_no_usable_skeleton_in_the_scene() {
    use crate::model::body::com::Reason;
    use tak_core::biomech::display_com::Unavailable;
    let dir = tak_core::test_support::TempDir::new("tak_viewer_com_reason");
    let ctx = egui::Context::default();
    let (mut app, _) = open_converted(&ctx, &dir, "000001_tsta_walk", tak_core::sample_tak::sample_tak_for_label_walk());
    app.settings.scene.center_of_mass = true;
    wait_com(&ctx, &mut app);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert_eq!(text_rects(&out, Reason::Skeleton(Unavailable::NoSkeleton).text()).len(), 1);
    assert!(com_balls(&out).is_empty());
}

// ── Center of Mass in GRAPH ──

fn com_graph_app(ctx: &egui::Context, dir: &Path, heading: f32) -> TakViewerApp {
    let (mut app, _) = open_person(ctx, dir, heading);
    app.set_graph_float(false);
    dock::hide(&mut app.dock, Pane::Graph);
    app.dock.main_surface_mut().split_right(egui_dock::NodeIndex::root(), 0.55, vec![Pane::Graph]);
    app.views[0].graph.list_open = true;
    for _ in 0..4 { frame_with(ctx, &mut app, vec![]); }
    app.quiet();
    app.history.actions.clear();
    app
}

fn wait_com_curves(ctx: &egui::Context, app: &mut TakViewerApp, at: usize) -> egui::FullOutput {
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    loop {
        let out = frame_with(ctx, app, vec![]);
        let graph = &app.views[0].graph;
        if !graph.preparing() && graph.curves_drew(at).is_some_and(|(_, drew)| drew.solid > 0) { return out; }
        watchdog.pause(|| "COM curves".into());
    }
}

#[test]
fn a_com_cell_alone_starts_the_worker_and_neither_starts_none() {
    let dir = tak_core::test_support::TempDir::new("tak_viewer_com_cell");
    let ctx = egui::Context::default();
    let mut app = com_graph_app(&ctx, &dir, 90.0);
    for _ in 0..5 { frame_with(&ctx, &mut app, vec![]); }
    assert!(app.com.idle(), "ball off, no cell: an open list computes nothing");
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(cells_texts(&app, &out, "AP").is_empty());
    cells_click(&ctx, &mut app, "Center of Mass", None);
    let out = wait_com_curves(&ctx, &mut app, 1);
    assert!(com_balls(&out).is_empty(), "the ball stays off");
    // Letters of the cell and of the list row.
    for name in ["AP", "ML", "UD"] { assert_eq!(cells_texts(&app, &out, name).len(), 2, "{name}"); }

    // The values are those of the ball, in the marker graph's millimetres.
    let view = &app.views[0];
    let Some(crate::model::body::com::Frame::Position { center, .. }) = app.com.frame(0, view.file_id, view.pb.frame) else { panic!("COM") };
    let (curves, drew) = view.graph.curves_drew(1).unwrap();
    let shown = |v: f32| format!("{:.2} mm", f64::from(v) * 1000.0);
    assert_eq!(drew.values, [[shown(center.x)], [shown(-center.z)], [shown(center.y)]]);
    assert_eq!(curves.lanes.each_ref().map(|lane| lane.runs.iter().map(Vec::len).collect::<Vec<_>>()), [[120], [120], [120]]);

    // The ball uses the same result, and the cell stays when it goes.
    let before = curves.clone();
    app.settings.scene.center_of_mass = true;
    let out = frame_with(&ctx, &mut app, vec![]);
    assert_eq!(com_balls(&out).len(), 1, "at once, without another calculation");
    app.settings.scene.center_of_mass = false;
    let out = wait_com_curves(&ctx, &mut app, 1);
    assert!(com_balls(&out).is_empty());
    assert!(std::sync::Arc::ptr_eq(&before, app.views[0].graph.curves_drew(1).unwrap().0));
}

#[test]
fn the_com_cell_follows_the_walking_direction_or_the_c3d_signs() {
    use tak_core::sample_tak::{sample_full_body_tak, standing_marker};
    // 200 frames towards file +Z (C3D -Y), a turn on the spot, 200 frames back.
    let walker = sample_full_body_tak(460, |name, frame| {
        let f = frame as f32;
        let [x, y, z] = standing_marker(name, (f - 200.0).clamp(0.0, 60.0) * 3.0);
        Some([x, y, z + 0.005 * (f.min(200.0) - (f - 260.0).max(0.0))])
    });
    let dir = tak_core::test_support::TempDir::new("tak_viewer_com_walk");
    let ctx = egui::Context::default();
    let (mut app, _) = open_converted(&ctx, &dir, "walk", walker);
    app.set_graph_float(false);
    dock::hide(&mut app.dock, Pane::Graph);
    app.dock.main_surface_mut().split_right(egui_dock::NodeIndex::root(), 0.55, vec![Pane::Graph]);
    app.views[0].graph.list_open = true;
    for _ in 0..4 { frame_with(&ctx, &mut app, vec![]); }
    let words = "auto dir";
    let out = frame_with(&ctx, &mut app, vec![]);
    assert_eq!(cells_texts(&app, &out, words).len(), 1, "always with the Body group");
    cells_click(&ctx, &mut app, "Center of Mass", None);
    let out = wait_com_curves(&ctx, &mut app, 1);
    assert_eq!(cells_texts(&app, &out, words).len(), 1);
    let ends = |app: &TakViewerApp| {
        let (curves, _) = app.views[0].graph.curves_drew(1).unwrap();
        let ap: Vec<bool> = curves.lanes[0].runs.iter().map(|run| run.last().unwrap()[1] > run[0][1] + 900.0).collect();
        (ap, curves.turns.len(), curves.lanes[2].runs.len())
    };
    assert!(!app.settings.com_auto_dir, "off until the user turns it on");
    assert_eq!(ends(&app), (vec![false], 0, 1), "one line there and back");
    let ball = |app: &TakViewerApp| match app.com.frame(0, app.views[0].file_id, 300) { Some(crate::model::body::com::Frame::Position { center, .. }) => center, _ => panic!("COM") };
    let before = ball(&app);
    cells_press(&ctx, &mut app, &out, words);
    assert!(app.settings.com_auto_dir);
    let out = wait_com_curves(&ctx, &mut app, 1);
    assert_eq!(ends(&app), (vec![true, true], 1, 1), "forward is up both ways, one band");
    assert_eq!(cells_texts(&app, &out, words).len(), 2, "the button, and the tag in the cell");
    app.views[0].graph.list_open = false;
    frame_with(&ctx, &mut app, vec![]);
    let out = wait_com_curves(&ctx, &mut app, 1);
    assert_eq!(cells_texts(&app, &out, words).len(), 1, "the tag stays with the list closed");
    app.views[0].graph.list_open = true;
    frame_with(&ctx, &mut app, vec![]);
    assert_eq!(ball(&app), before);
    let saved: Settings = ron::from_str(&ron::to_string(&app.settings).unwrap()).unwrap();
    assert!(saved.com_auto_dir);
    cells_click(&ctx, &mut app, "Body", Some(words));
    assert!(!app.settings.com_auto_dir);
    let out = wait_com_curves(&ctx, &mut app, 1);
    assert_eq!((ends(&app), cells_texts(&app, &out, words).len()), ((vec![false], 0, 1), 1));
}

/// Whichever way a balance take faces, the choice leaves it alone.
#[test]
fn a_take_that_faces_one_way_is_the_same_with_the_choice_on() {
    for heading in [90.0, -90.0, 0.0, 180.0] {
        let dir = tak_core::test_support::TempDir::new("tak_viewer_com_one_way");
        let ctx = egui::Context::default();
        let mut app = com_graph_app(&ctx, &dir, heading);
        cells_click(&ctx, &mut app, "Center of Mass", None);
        wait_com_curves(&ctx, &mut app, 1);
        let off = app.views[0].graph.curves_drew(1).unwrap().0.clone();
        app.settings.com_auto_dir = true;
        frame_with(&ctx, &mut app, vec![]);
        let out = wait_com_curves(&ctx, &mut app, 1);
        assert!(std::sync::Arc::ptr_eq(&off, app.views[0].graph.curves_drew(1).unwrap().0), "{heading}");
        assert_eq!(cells_texts(&app, &out, "auto dir").len(), 1, "{heading}: the button, no tag");
    }
}

#[test]
fn a_com_cell_out_of_sight_asks_for_no_work() {
    use crate::ui::graph::cells::Edit;
    let dir = tak_core::test_support::TempDir::new("tak_viewer_com_unseen");
    let ctx = egui::Context::default();
    let mut app = com_graph_app(&ctx, &dir, 0.0);
    cells_edit(&mut app, Edit::Enlarge(Some(0)));
    let mut layout = cells_layout(&app);
    layout.add(Cell::com(Axes::default(), None)).unwrap();
    app.views[0].graph.layout = Some(layout);
    for _ in 0..5 { frame_with(&ctx, &mut app, vec![]); }
    assert!(!app.views[0].graph.com_shown && app.com.idle(), "behind an enlarged cell");
    dock::hide(&mut app.dock, Pane::Graph);
    cells_edit(&mut app, Edit::Enlarge(None));
    for _ in 0..5 { frame_with(&ctx, &mut app, vec![]); }
    assert!(!app.views[0].graph.com_shown && app.com.idle(), "GRAPH closed");
    app.dock.main_surface_mut().split_right(egui_dock::NodeIndex::root(), 0.55, vec![Pane::Graph]);
    wait_com_curves(&ctx, &mut app, 1);
    assert!(app.views[0].graph.com_shown && !app.com.idle());
}

#[test]
fn com_lanes_are_picked_by_name_and_share_seek_range_and_zoom() {
    let dir = tak_core::test_support::TempDir::new("tak_viewer_com_lanes");
    let ctx = egui::Context::default();
    // Facing file Z: AP is file Z.
    let mut app = com_graph_app(&ctx, &dir, 0.0);
    // The letters have no names before the first result. Y is the lane that will be called UD.
    cells_click(&ctx, &mut app, "Center of Mass", Some("Y"));
    let out = wait_com_curves(&ctx, &mut app, 1);
    assert_eq!(cells_filled(&app)[1], Cell::com(Axes::only(1), None));
    assert_eq!(cells_texts(&app, &out, "UD").len(), 2, "list letter and cell name");
    cells_click(&ctx, &mut app, "Center of Mass", Some("AP"));
    wait_com_curves(&ctx, &mut app, 2);
    let (curves, drew) = app.views[0].graph.curves_drew(2).unwrap();
    assert_eq!((curves.lanes[0].letter, &drew.colors), ("AP", &vec![vec![theme::AXIS_Z]]));
    assert_eq!(app.history.actions, ["GraphCells", "GraphCells"]);

    // Click seeks, drag sets the one yellow range, a wheel moves every cell. Not within 0.3 s of the click in
    // the list, which would make it a double click: 20 frames of 1/60 s, however soon the curves came.
    for _ in 0..20 { frame_with(&ctx, &mut app, vec![]); }
    let plot = cells_plot(&ctx, &app, 1);
    let x = |frame: f32| plot.left() + plot.width() * (frame + 0.5) / 120.0;
    click_at(&ctx, &mut app, egui::pos2(x(80.0), plot.center().y));
    assert_eq!(app.views[0].pb.frame, 80);
    drag(&ctx, &mut app, egui::pos2(x(20.0), plot.center().y), egui::pos2(x(60.0), plot.center().y));
    assert_eq!((app.views[0].range, app.views[0].pb.frame), (Some((20, 60)), 80));
    let extent = |app: &TakViewerApp| graph::tracks::zoom_extent(&ctx, app.views[0].file_id).unwrap();
    let whole = extent(&app);
    frame_with(&ctx, &mut app, vec![egui::Event::PointerMoved(plot.center())]);
    frame_with(&ctx, &mut app, vec![egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, 100.0), modifiers: Modifiers::NONE }]);
    assert!(extent(&app).1 - extent(&app).0 < whole.1 - whole.0);

    // Pressing Delete over it never deletes marker samples.
    let samples = app.views[0].data.as_ref().unwrap().take.trajectories.iter().map(|t| t.frames.len()).sum::<usize>();
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Delete)]);
    frame_with(&ctx, &mut app, vec![]);
    assert!(!app.views[0].marker_dirty());
    assert_eq!(app.views[0].data.as_ref().unwrap().take.trajectories.iter().map(|t| t.frames.len()).sum::<usize>(), samples);
}

/// A file that opens with a COM cell shows its markers first.
#[test]
fn a_start_with_a_com_cell_paints_markers_before_it_computes() {
    use tak_core::sample_tak::{sample_full_body_tak, standing_marker};
    let dir = tak_core::test_support::TempDir::new("tak_viewer_com_start");
    let source = dir.join("person.tak");
    std::fs::write(&source, sample_full_body_tak(120, |name, _| Some(standing_marker(name, 0.0)))).unwrap();
    let path = tak_core::takm::convert(&source, None).unwrap().out;
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.settings.graph_start = Some(cell_model::Layout::stacked(vec![Cell::com(Axes::default(), None)]));
    app.set_graph_float(false);
    dock::hide(&mut app.dock, Pane::Graph);
    app.dock.main_surface_mut().split_right(egui_dock::NodeIndex::root(), 0.55, vec![Pane::Graph]);
    app.open(&ctx, path);
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    loop {
        let painted = app.marker_ui[0].pattern_painted_file.is_some();
        frame_with(&ctx, &mut app, vec![]);
        assert!(painted || app.com.idle(), "no work before the first marker paint");
        if app.views[0].graph.curves_drew(0).is_some_and(|(_, drew)| drew.solid > 0) { break; }
        watchdog.pause(|| "COM cell of a new file".into());
    }
    assert_eq!(cells_filled(&app), [Cell::com(Axes::default(), None)]);
}

/// Picked as `X`, shown as `AP` a moment later, and kept as AP for the next file.
#[test]
fn the_next_file_opens_with_the_lane_the_name_said() {
    use tak_core::biomech::direction::Horizontal;
    let dir = tak_core::test_support::TempDir::new("tak_viewer_com_next");
    let ctx = egui::Context::default();
    let mut app = com_graph_app(&ctx, &dir, 90.0);
    cells_click(&ctx, &mut app, "Center of Mass", Some("X"));
    let out = wait_com_curves(&ctx, &mut app, 1);
    assert_eq!(cells_texts(&app, &out, "AP").len(), 2);
    frame_with(&ctx, &mut app, vec![]);
    let kept = app.settings.graph_start().cells.into_iter().flatten().nth(1).unwrap();
    assert_eq!(kept, Cell::com(Axes::only(0), Some(Horizontal::X)));
    assert_eq!(kept.com_axes(Some(Horizontal::Z)), Axes::only(2), "file Z is AP in a gait take");
}

// ── Joint angles in GRAPH ──

/// Walk of 000002_tsta facing file +Z, with its left knee bending from frame 0 to 119.
fn bending_walk() -> Vec<u8> {
    use tak_core::sample_tak::{sample_full_body_tak, standing_marker};
    sample_full_body_tak(120, |name, frame| {
        let [side, up, front] = standing_marker(name, 0.0);
        if !matches!(name, "LTIB" | "LANK" | "LHEE" | "LTOE") { return Some([side, up, front]); }
        let (sin, cos) = (frame as f32 * 0.5).to_radians().sin_cos();
        let (up, front) = (up - 0.50, front - 0.01);
        Some([side, 0.50 + up * cos - front * sin, 0.01 + front * cos + up * sin])
    })
}

/// The walk open with GRAPH beside it, and its static in the same folder when asked for.
fn angle_app(ctx: &egui::Context, dir: &Path, with_static: bool) -> TakViewerApp {
    if with_static {
        std::fs::write(dir.join("000002_tsta_static.tak"), tak_core::sample_tak::sample_full_body_static()).unwrap();
    }
    angle_app_with(ctx, dir, bending_walk())
}

fn angle_app_with(ctx: &egui::Context, dir: &Path, walk: Vec<u8>) -> TakViewerApp {
    let (mut app, _) = open_converted(ctx, dir, "000002_tsta_walk", walk);
    app.set_graph_float(false);
    dock::hide(&mut app.dock, Pane::Graph);
    app.dock.main_surface_mut().split_right(egui_dock::NodeIndex::root(), 0.30, vec![Pane::Graph]);
    app.views[0].graph.list_open = true;
    for _ in 0..4 { frame_with(ctx, &mut app, vec![]); }
    app.quiet();
    app
}

/// Until nothing in Body is being computed. The last frame.
fn wait_angles(ctx: &egui::Context, app: &mut TakViewerApp) -> egui::FullOutput {
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    loop {
        let out = frame_with(ctx, app, vec![]);
        if app.views[0].graph.angles_shown && !app.body_waiting() && !app.views[0].graph.preparing() { return frame_with(ctx, app, vec![]); }
        watchdog.pause(|| "joint angles".into());
        drop(out);
    }
}

#[test]
fn fill_grid_finds_the_static_of_the_day_and_draws_six_joints() {
    let dir = tak_core::test_support::TempDir::new("tak_viewer_angles");
    let ctx = egui::Context::default();
    let mut app = angle_app(&ctx, &dir, true);
    for _ in 0..5 { frame_with(&ctx, &mut app, vec![]); }
    assert!(app.angles.idle() && app.com.idle(), "an open list computes nothing");
    cells_edit(&mut app, crate::ui::graph::cells::Edit::FillJoints);
    app.views[0].pb.frame = 100;
    let out = wait_angles(&ctx, &mut app);
    assert!(app.com.idle(), "angles need no center of mass");
    assert_eq!(cells_layout(&app).cells.iter().flatten().map(|cell| cell.saved_name()).collect::<Vec<_>>(),
        ["L Hip", "L Knee", "L Ankle", "R Hip", "R Knee", "R Ankle"]);
    let value = |at: usize, lane: usize| {
        let text = app.views[0].graph.curves_drew(at).unwrap().1.values[lane][0].clone();
        text.strip_suffix('°').unwrap_or_else(|| panic!("{text}")).replace('−', "-").parse::<f64>().unwrap()
    };
    // Bent by 50 degrees at frame 100, against the right knee that stands still.
    assert!((value(1, 0) - value(4, 0) - 50.0).abs() < 0.5, "{} {}", value(1, 0), value(4, 0));
    assert!(text_rects(&out, "Pick Static…").is_empty());
    // Nothing on screen says which way X, Y and Z point.
    for word in ["AP", "ML", "UD"] { assert_eq!(cells_texts(&app, &out, word).len(), 0, "{word}"); }
    let before = cells_layout(&app).clone();
    assert!(!app.settings.scene.anatomy);
    click_at(&ctx, &mut app, text_rects(&out, "L Hip")[0].center());
    assert_eq!(cells_layout(&app), before);
    assert!(app.views[0].graph.joint_focus.is_none() && app.anatomy.panel.joint.is_none());
}

#[test]
fn without_a_static_a_cell_says_so_and_a_picked_one_serves_the_whole_day() {
    use crate::model::graph_cells::{Joint, Side};
    let dir = tak_core::test_support::TempDir::new("tak_viewer_angles_pick");
    let elsewhere = tak_core::test_support::TempDir::new("tak_viewer_angles_pick_static");
    let ctx = egui::Context::default();
    let mut app = angle_app(&ctx, &dir, false);
    app.views[0].graph.layout = Some(cell_model::Layout::stacked(vec![Cell::com(Axes::default(), None), Cell::Joint { joint: Joint::Hip, side: Side::L }]));
    let out = wait_angles(&ctx, &mut app);
    assert_eq!(text_rects(&out, "같은 날 static 파일이 없어 각도를 계산할 수 없어요.").len(), 1);
    assert!(app.views[0].graph.curves_drew(0).is_some_and(|(_, drew)| drew.solid > 0), "the center of mass needs no static");
    // Closing the dialog without a file changes nothing.
    let link = text_rects(&out, "Pick Static…")[0].center();
    click_at(&ctx, &mut app, link);
    let out = wait_angles(&ctx, &mut app);
    assert_eq!(text_rects(&out, "Pick Static…").len(), 1);

    let still = elsewhere.join("000002_tsta_static.tak");
    std::fs::write(&still, tak_core::sample_tak::sample_full_body_static()).unwrap();
    app.test_static_answer = Some(still);
    click_at(&ctx, &mut app, link);
    let out = wait_angles(&ctx, &mut app);
    assert!(app.test_static_answer.is_none(), "the link asked");
    assert!(text_rects(&out, "Pick Static…").is_empty());
    assert!(app.views[0].graph.curves_drew(1).is_some_and(|(_, drew)| drew.solid > 0));

    // Another take of that person and day in the folder needs no second pick.
    let second = dir.join("000002_tsta_walk_2.tak");
    std::fs::write(&second, bending_walk()).unwrap();
    app.open(&ctx, tak_core::takm::convert(&second, None).unwrap().out);
    app.views[0].graph.layout = Some(cell_model::Layout::stacked(vec![Cell::Joint { joint: Joint::Hip, side: Side::R }]));
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    while !app.views[0].path().is_some_and(|path| path.ends_with("000002_tsta_walk_2.takm")) || app.views[0].busy() {
        frame_with(&ctx, &mut app, vec![]);
        watchdog.pause(|| "the second take".into());
    }
    let out = wait_angles(&ctx, &mut app);
    assert!(text_rects(&out, "Pick Static…").is_empty());
}

#[test]
fn an_angle_cell_out_of_sight_asks_for_no_work_and_a_com_cell_asks_for_no_angles() {
    use crate::model::graph_cells::{Joint, Side};
    let dir = tak_core::test_support::TempDir::new("tak_viewer_angles_unseen");
    let ctx = egui::Context::default();
    let mut app = angle_app(&ctx, &dir, true);
    let knee = Cell::Joint { joint: Joint::Knee, side: Side::L };
    app.views[0].graph.layout = Some(cell_model::Layout::stacked(vec![Cell::com(Axes::default(), None), knee]));
    cells_edit(&mut app, crate::ui::graph::cells::Edit::Enlarge(Some(0)));
    wait_com_curves(&ctx, &mut app, 0);
    for _ in 0..5 { frame_with(&ctx, &mut app, vec![]); }
    assert!(!app.views[0].graph.angles_shown && app.angles.idle(), "behind an enlarged cell");
    cells_edit(&mut app, crate::ui::graph::cells::Edit::Enlarge(None));
    wait_angles(&ctx, &mut app);
    assert!(!app.angles.idle());
    dock::hide(&mut app.dock, Pane::Graph);
    frame_with(&ctx, &mut app, vec![]);
    assert!(!app.views[0].graph.angles_shown, "GRAPH closed");
}

/// A person who stands still, the left heel hidden on frames 50..=59 and the left toe on 55..=69.
fn walk_with_a_hidden_foot() -> Vec<u8> {
    use tak_core::sample_tak::{sample_full_body_tak, standing_marker};
    sample_full_body_tak(120, |name, frame| {
        let hidden = matches!((name, frame), ("LHEE", 50..=59) | ("LTOE", 55..=69));
        (!hidden).then(|| standing_marker(name, 0.0))
    })
}

/// Letters of the list's amber buttons, top to bottom.
fn amber(app: &TakViewerApp, out: &egui::FullOutput) -> Vec<(&'static str, egui::Rect)> {
    let pane = cells_pane(app);
    let mut found: Vec<_> = out.shapes.iter().filter_map(|shape| match &shape.shape {
        egui::Shape::Rect(r) if r.fill == theme::WARN && pane.contains(r.rect.center()) => Some(r.rect),
        _ => None,
    }).map(|edge| {
        let letter = ["L", "R"].into_iter().find(|letter| text_rects(out, letter).iter().any(|text| edge.contains(text.center())));
        (letter.expect("a letter in the amber edge"), edge)
    }).collect();
    found.sort_by(|a, b| a.1.top().total_cmp(&b.1.top()));
    found
}

#[test]
fn a_joint_without_its_markers_turns_amber_and_names_them() {
    use crate::model::graph_cells::{Joint, Side};
    let dir = tak_core::test_support::TempDir::new("tak_viewer_angles_missing");
    let ctx = egui::Context::default();
    std::fs::write(dir.join("000002_tsta_static.tak"), tak_core::sample_tak::sample_full_body_static()).unwrap();
    let mut app = angle_app_with(&ctx, &dir, walk_with_a_hidden_foot());
    app.views[0].pb.frame = 57;
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(amber(&app, &out).is_empty() && app.angles.idle(), "the color alone starts no calculation");

    cells_edit(&mut app, crate::ui::graph::cells::Edit::Click(Cell::Joint { joint: Joint::Knee, side: Side::R }));
    let out = wait_angles(&ctx, &mut app);
    let ankle = cells_texts(&app, &out, "Ankle")[0];
    let [("L", button)] = amber(&app, &out)[..] else { panic!("the left ankle alone: {:?}", amber(&app, &out)) };
    assert!((button.center().y - ankle.center().y).abs() < 2.0, "{button:?} {ankle:?}");

    ctx.style_mut(|s| { s.interaction.tooltip_delay = 0.0; s.interaction.show_tooltips_only_when_still = false; });
    let about = "Left foot relative to left shank · order X-Y-Z · deg\nAdd this cell";
    for (frame, names) in [(45, None), (52, Some("LHEE")), (57, Some("LHEE, LTOE")), (65, Some("LTOE")), (70, None)] {
        app.views[0].pb.frame = frame;
        for _ in 0..3 { frame_with(&ctx, &mut app, vec![egui::Event::PointerMoved(button.center())]); }
        let out = frame_with(&ctx, &mut app, vec![]);
        assert_eq!(amber(&app, &out).iter().map(|(_, edge)| *edge).collect::<Vec<_>>(), names.map(|_| button).into_iter().collect::<Vec<_>>(), "{frame}");
        let text = names.map_or(about.to_owned(), |names| format!("L Ankle · Frame {frame} · Missing {names}\n{about}"));
        assert_eq!(text_rects(&out, &text).len(), 1, "{frame}: {text}");
    }
}
