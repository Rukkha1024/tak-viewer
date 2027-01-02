//! `--only --span`: windows that open on the frames to judge.
use super::support::*;
use super::window_launch::{launch_state, startup_tab};
use crate::app::*;
use crate::command::window::{Span, StartupFile, StartupView};
use crate::model::views::FitTo;
use crate::platform::instances::LoadState;
use eframe::{App, Storage};
use tak_core::geom::Vec3;
use tak_core::view_data::{ColorSource, StickView, ViewData};

const LEG: [(&str, [f32; 3]); 6] = [
    ("HEAD", [0.0, 1.7, 0.0]), ("THI", [0.0, 0.8, 0.0]), ("KNE", [0.0, 0.5, 0.0]),
    ("ANK", [0.0, 0.1, 0.0]), ("HEE", [0.0, 0.05, -0.05]), ("TOE", [0.0, 0.03, 0.15]),
];
const HEE: usize = 4;

/// A leg walking 5 m along z on frames 0 to 999, each marker joined to the next one.
/// HEE is missing on `gap`.
fn leg(path: &Path, gap: std::ops::Range<u32>, sticks: bool) -> ViewData {
    let mut take = views::sample_take(path.to_str().unwrap(), &LEG.map(|(name, _)| name));
    take.end_frame = 999;
    for (k, track) in take.trajectories.iter_mut().enumerate() {
        track.frames = (0..1000).filter(|f| k != HEE || !gap.contains(f)).collect();
        track.xyz = track.frames.iter().map(|&f| {
            let [x, y, z] = LEG[k].1;
            [x, y, z + f as f32 * 0.005]
        }).collect();
    }
    let mut data = ViewData::build(take);
    if sticks {
        data.sticks = (1..LEG.len()).map(|k| StickView {
            a: vec![k - 1], b: vec![k], color: ColorSource::File([1.0; 3]), standard: false,
        }).collect();
    }
    data
}

fn give(view: &mut View, data: ViewData) {
    view.held.as_ref().expect("a held read").send(views::LoadMsg::Markers(Ok((data, vec![])))).unwrap();
}

fn span(first: i64, last: i64, select: &str) -> StartupView {
    StartupView { span: Span::Frames(first, last), select: Some(select.into()), ..Default::default() }
}

fn launch(ctx: &egui::Context, storage: Option<&dyn Storage>, tabs: Vec<StartupTab>) -> TakViewerApp {
    TakViewerApp::build_window(ctx, storage, vec![], None, None, Some(tabs))
}

fn hidden(app: &mut TakViewerApp, tab: usize) -> &mut View {
    let id = app.layout_tabs.tabs()[tab].id;
    &mut app.layout_tabs.tab_mut(id).unwrap().layout.as_mut().unwrap().views[0]
}

/// The take as the window showed it before spans: whole, with the person's own choices.
fn personal() -> (Settings, FileLike) {
    let mut settings = Settings { speed: 1.5, ..Default::default() };
    let scene = &mut settings.scene;
    (scene.names, scene.sticks, scene.history, scene.anatomy, scene.measurements) = (true, false, true, true, true);
    let mut storage = FileLike::default();
    eframe::set_value(&mut storage, eframe::APP_KEY, &settings);
    storage.flush();
    (settings, storage)
}

fn switches(app: &TakViewerApp) -> [bool; 5] {
    let s = &app.settings.scene;
    [s.names, s.sticks, s.history, s.anatomy, s.measurements]
}

/// The camera looks at the foot and shank at `frame`, from nearby.
fn looks_at_the_foot(view: &View, frame: i64) {
    let pivot = view.cam.pivot;
    let z = frame as f32 * 0.005;
    assert!(pivot.y < 0.5 && (pivot.z - z).abs() < 0.2, "pivot {pivot:?}, foot at z {z}");
    assert!((1.0..2.0).contains(&view.cam.distance), "distance {}", view.cam.distance);
    assert!(!view.cam.follow && view.cam.preset == crate::model::camera::Preset::Perspective);
}

#[test]
fn span_tabs_are_ready_to_judge_also_while_hidden() {
    let ctx = egui::Context::default();
    let dir = tak_core::test_support::TempDir::new("tak_span_tabs");
    let files = take_files(&dir, &["one.takm", "two.takm"]);
    let (mut settings, mut storage) = personal();
    // The person last left the second take from above, following a marker.
    settings.file_memory = vec![Spot {
        path: files[1].to_string_lossy().into_owned(), frame: 3, pivot: [9.0; 3], yaw: 0.3, pitch: 0.2,
        distance: 7.0, fov_y: 0.9, camera_mode: (crate::model::camera::Preset::Top, true),
        selected: vec!["HEAD".into()], primary: Some("HEAD".into()), identities: vec![], plate: None,
    }];
    eframe::set_value(&mut storage, eframe::APP_KEY, &settings);
    storage.flush();
    let (saved, writes) = (storage.kv.clone(), storage.writes);
    let mut app = launch(&ctx, Some(&storage), vec![
        startup_tab("One", &files[..1], span(440, 460, "HEE")),
        startup_tab("Two", &files[1..], span(5, 25, "HEE,TOE")),
    ]);
    give(&mut app.views[0], leg(&files[0], 440..461, true));
    for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
    assert_eq!(launch_state(&app, 0, 0), Some(LoadState::Ready));
    assert_eq!(switches(&app), [false, true, false, false, false]);
    let view = &app.views[0];
    assert_eq!((view.range, view.pb.working_range()), (Some((440, 460)), (340, 560)));
    assert_eq!((view.pb.frame, view.pb.playing, view.pb.speed), (450, false, 0.5));
    assert_eq!(graph::tracks::zoom_extent(&ctx, view.file_id), Some((339.5, 560.5)));
    looks_at_the_foot(view, 450);

    let two = hidden(&mut app, 1);
    give(two, leg(&files[1], 0..0, true));
    for _ in 0..2 { frame_with(&ctx, &mut app, vec![]); }
    assert_eq!(launch_state(&app, 1, 0), Some(LoadState::Ready));
    let id = app.layout_tabs.tabs()[1].id;
    app.switch_layout_tab_internal(id);
    frame_with(&ctx, &mut app, vec![]);
    let view = &app.views[0];
    assert_eq!((view.range, view.pb.working_range()), (Some((5, 25)), (0, 125)), "green stops at the first frame");
    assert_eq!((view.pb.frame, view.pb.playing, view.pb.speed), (15, false, 0.5));
    assert_eq!(graph::tracks::zoom_extent(&ctx, view.file_id), Some((-0.5, 125.5)));
    looks_at_the_foot(view, 15);
    let first_look = view.cam;
    for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
    assert_eq!(app.views[0].cam, first_look, "the first picture of a hidden tab is the final one");
    assert!(app.history.actions.is_empty(), "opening adds no undo step");

    app.save(&mut storage);
    storage.flush();
    assert_eq!((&storage.kv, storage.writes), (&saved, writes), "the person's settings stay");
}

#[test]
fn a_window_of_whole_takes_keeps_the_personal_view() {
    let ctx = egui::Context::default();
    let dir = tak_core::test_support::TempDir::new("tak_span_all");
    let files = take_files(&dir, &["one.takm"]);
    let (_, storage) = personal();
    let all = StartupView { select: Some("HEE".into()), ..Default::default() };
    let mut app = launch(&ctx, Some(&storage), vec![startup_tab("One", &files, all)]);
    give(&mut app.views[0], leg(&files[0], 0..0, true));
    for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
    assert_eq!(switches(&app), [true, false, true, true, true]);
    let view = &app.views[0];
    assert_eq!((view.range, view.pb.working_range(), view.pb.frame, view.pb.speed), (None, (0, 999), 0, 1.5));
    assert!(view.cam.distance > 3.0, "the whole take is framed");
}

#[test]
fn a_mixed_window_shares_the_scene_switches_and_keeps_whole_takes_whole() {
    let ctx = egui::Context::default();
    let dir = tak_core::test_support::TempDir::new("tak_span_mixed");
    let files = take_files(&dir, &["one.takm", "two.takm"]);
    let (_, storage) = personal();
    let mut app = launch(&ctx, Some(&storage), vec![
        startup_tab("Part", &files[..1], span(440, 460, "HEE")),
        startup_tab("Whole", &files[1..], StartupView::default()),
    ]);
    give(&mut app.views[0], leg(&files[0], 0..0, true));
    for _ in 0..2 { frame_with(&ctx, &mut app, vec![]); }
    give(hidden(&mut app, 1), leg(&files[1], 0..0, true));
    for _ in 0..2 { frame_with(&ctx, &mut app, vec![]); }
    let id = app.layout_tabs.tabs()[1].id;
    app.switch_layout_tab_internal(id);
    frame_with(&ctx, &mut app, vec![]);
    assert_eq!(switches(&app), [false, true, false, false, false], "one span tab sets them for the window");
    let view = &app.views[0];
    assert_eq!((view.range, view.pb.working_range(), view.pb.frame), (None, (0, 999), 0));
    assert_eq!(view.pb.speed, 1.5, "the speed of a span tab stays in that tab");
    assert!(view.cam.distance > 3.0, "the whole take is framed");
}

#[test]
fn a_span_outside_the_take_fails_the_launch_and_shows_the_whole_take() {
    let ctx = egui::Context::default();
    let dir = tak_core::test_support::TempDir::new("tak_span_outside");
    let files = take_files(&dir, &["one.takm", "raw.takm"]);
    let mut tab = startup_tab("One", &files[..1], span(990, 1010, "HEE"));
    tab.overlays = vec![StartupFile { path: files[1].clone(), identity: tak_core::takm::canonical_target(&files[1]).unwrap() }];
    let mut app = launch(&ctx, None, vec![tab]);
    give(&mut app.views[0], leg(&files[0], 0..0, true));
    for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
    let entry = &app.window_loads().tabs[0].views[0];
    assert_eq!(entry.state, Some(LoadState::Failed));
    let why = entry.error.as_deref().unwrap();
    assert!(why.contains("990-1010") && why.contains("0~999"), "{why}");
    let view = &app.views[0];
    assert_eq!((view.range, view.pb.working_range(), view.pb.frame), (None, (0, 999), 0));
    assert!(view.data.is_some() && view.cam.distance > 3.0);
    // The file itself is open, so the file laid over it still loads.
    overlay_arrive_at(&ctx, &mut app, 0, 0, {
        let mut take = overlay_take(&files[1], 999, 100.0);
        take.trajectories.truncate(1);
        take
    });
    assert_eq!(app.window_loads().tabs[0].views[0].overlay_loads[0].state, LoadState::Ready);
}

#[test]
fn fit_selection_sent_before_the_first_picture_is_kept() {
    let ctx = egui::Context::default();
    let dir = tak_core::test_support::TempDir::new("tak_span_fit");
    let files = take_files(&dir, &["one.takm", "two.takm"]);
    let whole = |name: &str, file: &PathBuf| startup_tab(name, std::slice::from_ref(file), StartupView::default());
    let mut app = launch(&ctx, None, vec![whole("One", &files[0]), whole("Two", &files[1])]);
    give(&mut app.views[0], leg(&files[0], 0..0, true));
    for _ in 0..2 { frame_with(&ctx, &mut app, vec![]); }
    give(hidden(&mut app, 1), leg(&files[1], 0..0, true));
    for _ in 0..2 { frame_with(&ctx, &mut app, vec![]); }
    let mut send = |app: &mut TakViewerApp, request: crate::platform::control::Request| {
        let mut request = request;
        request.prepare();
        app.agent_request(request.id.as_deref().unwrap(), request.kind(), &request, 0., &ctx)
    };
    send(&mut app, crate::platform::control::Request {
        tab: Some(2), frame: Some(600), select: Some("HEE,KNE".into()), ..Default::default()
    }).unwrap();
    assert!(app.views[0].fit_pending, "this tab was never drawn");
    send(&mut app, crate::platform::control::Request { set: Some("fit=selection".into()), ..Default::default() }).unwrap();
    frame_with(&ctx, &mut app, vec![]);
    let early = app.views[0].cam;
    looks_at_the_foot(&app.views[0], 600);
    // Sent again after the picture it gives the same camera.
    send(&mut app, crate::platform::control::Request { set: Some("fit=selection".into()), ..Default::default() }).unwrap();
    frame_with(&ctx, &mut app, vec![]);
    let late = app.views[0].cam;
    assert!((early.distance - late.distance).abs() < 1e-3 && (early.pivot - late.pivot).length() < 1e-3, "{early:?} {late:?}");
    send(&mut app, crate::platform::control::Request { set: Some("fit=all".into()), ..Default::default() }).unwrap();
    frame_with(&ctx, &mut app, vec![]);
    assert!(app.views[0].cam.distance > 3.0, "the whole take again");
}

fn inside((lo, hi): (Vec3, Vec3), [x, y, z]: [f32; 3]) -> bool {
    lo.x <= x && x <= hi.x && lo.y <= y && y <= hi.y && lo.z <= z && z <= hi.z
}

#[test]
fn a_close_fit_takes_in_the_connected_segment_even_without_the_marker() {
    let show = |gap, sticks| {
        let mut view = View::default();
        let (_, rx) = std::sync::mpsc::channel();
        view.show(leg(Path::new("leg.takm"), gap, sticks), rx, 1, 1.0, 0.0);
        view.select(HEE, false);
        view
    };
    for gap in [0..0, 0..50] {
        let bounds = show(gap.clone(), true).segment_bounds().expect("neighbors of the heel");
        for (name, at) in LEG {
            let near = !matches!(name, "HEAD" | "THI") && (name != "HEE" || gap.is_empty());
            assert!(!near || inside(bounds, at), "{name} {bounds:?}");
        }
        assert!(!inside(bounds, LEG[0].1), "the head is no part of the foot");
    }
    // Alone in the file: room around the point, never a picture of one dot.
    let (lo, hi) = show(0..0, false).segment_bounds().unwrap();
    assert!((hi - lo).length() > 0.4);
    assert!(show(0..50, false).segment_bounds().is_none(), "nothing of it is there");

    // Then the body at that frame is framed, not the whole walk.
    let ctx = egui::Context::default();
    let mut app = one_view(&ctx);
    let (_, rx) = std::sync::mpsc::channel();
    app.views[0].show(leg(Path::new("leg.takm"), 0..50, false), rx, 77, 1.0, 0.0);
    app.views[0].select(HEE, false);
    app.views[0].fit_to = FitTo::Segment;
    frame_with(&ctx, &mut app, vec![]);
    let cam = app.views[0].cam;
    assert!(cam.pivot.z.abs() < 0.3 && cam.distance < 4.0, "{cam:?}");
    assert_eq!(app.views[0].fit_to, FitTo::Take, "used once");
}
