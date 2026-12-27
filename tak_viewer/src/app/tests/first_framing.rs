//! First visit: the view fits what is shown first, then once more when the full motion replaces
//! a local preview. A view moved by hand and a remembered view stay as they are.
use crate::app::*;
use super::support::*;
use super::graph_convenience::graph_convenience_tap;
use crate::model::camera::Preset;
use tak_core::view_data::ViewData;

/// Markers "M" and "N" walk 4.5 m along z in frames 0–9. Only `frames` have arrived.
fn walk(path: &str, frames: &[u32]) -> tak_core::tak::Take {
    let mut take = views::sample_take(path, &["M", "N"]);
    for track in &mut take.trajectories {
        track.xyz = frames.iter().map(|&f| {
            let [x, y, _] = track.xyz[f as usize];
            [x, y, f as f32 * 0.5]
        }).collect();
        track.frames = frames.iter().copied().collect();
    }
    take
}

fn still(path: &str) -> ViewData {
    ViewData::build_local_preview(walk(path, &[0]), 0, vec![vec![(0, 9)]; 2], true)
}

fn sparse(path: &str) -> ViewData {
    ViewData::build_local_preview(walk(path, &[0, 8]), 0, vec![vec![(0, 9)]; 2], false)
}

fn full(path: &str) -> ViewData {
    ViewData::build(walk(path, &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9]))
}

const FILES: [&str; 2] = ["a.takm", "b.takm"];

/// Two views side by side, each reading its own file for the first time.
fn opening(ctx: &egui::Context, auto: Option<AutoShot>) -> TakViewerApp {
    let mut app = TakViewerApp::build(ctx, None, vec![], auto, None);
    dock::add_view(&mut app.dock, 1, dock::NOMINAL_AREA);
    for (view, path) in app.views.iter_mut().zip(FILES) {
        view.hold_load(path.into(), None);
    }
    frame_with(ctx, &mut app, vec![]);
    app
}

/// A preview of both files arrives and is drawn.
fn preview(ctx: &egui::Context, app: &mut TakViewerApp, data: fn(&str) -> ViewData) {
    for (view, path) in app.views.iter_mut().zip(FILES) {
        view.hold_stage(data(path));
    }
    frame_with(ctx, app, vec![]);
    assert!(app.views[..2].iter().all(|v| v.local_stage_visible()));
}

/// The full motion of both files arrives and is drawn, in one frame.
fn arrive(ctx: &egui::Context, app: &mut TakViewerApp) {
    arrive_with(ctx, app, full);
}

fn arrive_with(ctx: &egui::Context, app: &mut TakViewerApp, data: fn(&str) -> ViewData) {
    for (view, path) in app.views.iter().zip(FILES) {
        view.held.as_ref().unwrap().send(views::LoadMsg::Markers(Ok((data(path), vec![])))).unwrap();
    }
    frame_with(ctx, app, vec![]);
    assert!(app.views[..2].iter().all(|v| v.loading.is_none() && !v.data.as_ref().unwrap().is_preview()));
}

fn cams(app: &TakViewerApp) -> [Camera; 2] {
    [app.views[0].cam, app.views[1].cam]
}

/// The cameras when the full motion is the first thing shown.
fn whole() -> [Camera; 2] {
    whole_of(full)
}

fn whole_of(data: fn(&str) -> ViewData) -> [Camera; 2] {
    let ctx = egui::Context::default();
    let mut app = opening(&ctx, None);
    arrive_with(&ctx, &mut app, data);
    cams(&app)
}

fn all_in_the_picture(view: &View) -> bool {
    let shown = view.cam.view(view.scene_rect);
    view.data.as_ref().unwrap().markers.iter().all(|marker| (0..10).all(|frame| {
        shown.project(marker.position(frame).unwrap()).is_some_and(|(at, _)| view.scene_rect.contains(at))
    }))
}

#[test]
fn both_arrival_orders_end_in_the_same_view_of_the_whole_motion() {
    let whole = whole();
    for previews in [&[still as fn(&str) -> ViewData][..], &[still, sparse]] {
        let ctx = egui::Context::default();
        let mut app = opening(&ctx, None);
        for &data in previews {
            preview(&ctx, &mut app, data);
        }
        assert_ne!(cams(&app)[0], whole[0], "the quick preview is framed for itself");
        let actions = app.history.actions.clone();
        arrive(&ctx, &mut app);
        assert_eq!(cams(&app), whole, "the frame that shows the full motion holds all of it");
        assert!(app.views[..2].iter().all(all_in_the_picture));
        idle(&ctx, &mut app);
        assert_eq!(app.history.actions, actions, "nothing for Ctrl+Z");
    }
}

/// The unit is estimated from what has arrived. The still and the preview can disagree: the
/// camera is then scaled with the data, which is no move by hand.
#[test]
fn a_unit_that_changes_during_the_preview_is_no_move() {
    fn high(path: &str, frames: &[u32]) -> tak_core::tak::Take {
        let mut take = walk(path, frames);
        for track in &mut take.trajectories {
            track.kind = tak_core::tak::MarkerKind::Template;
            track.xyz = track.frames.iter().zip(track.xyz.iter())
                .map(|(&f, &[x, y, z])| [x, if f == 0 { 60.0 } else { y }, z]).collect();
        }
        take
    }
    let all: fn(&str) -> ViewData = |path| ViewData::build(high(path, &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9]));
    let ctx = egui::Context::default();
    let mut app = opening(&ctx, None);
    preview(&ctx, &mut app, |path| ViewData::build_local_preview(high(path, &[0]), 0, vec![vec![(0, 9)]; 2], true));
    let unit = app.views[0].data.as_ref().unwrap().unit_scale;
    preview(&ctx, &mut app, |path| ViewData::build_local_preview(high(path, &[8]), 0, vec![vec![(0, 9)]; 2], false));
    assert_ne!(app.views[0].data.as_ref().unwrap().unit_scale, unit);
    arrive_with(&ctx, &mut app, all);
    assert_eq!(cams(&app), whole_of(all));
}

#[test]
fn a_view_moved_by_hand_during_the_preview_stays() {
    type ByHand = fn(&egui::Context, &mut TakViewerApp);
    let whole = whole();
    let moves: [(&str, ByHand); 7] = [
        ("orbit", |ctx, app| {
            let at = app.views[0].scene_rect.center();
            drag_with(ctx, app, at, at + egui::vec2(60.0, 20.0), egui::PointerButton::Secondary);
        }),
        ("pan", |ctx, app| {
            let at = app.views[0].scene_rect.center();
            drag_with(ctx, app, at, at + egui::vec2(60.0, 20.0), egui::PointerButton::Middle);
        }),
        ("wheel", |ctx, app| {
            let at = app.views[0].scene_rect.center();
            frame_with(ctx, app, vec![egui::Event::PointerMoved(at), egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, 50.0), modifiers: Modifiers::NONE,
            }]);
            idle(ctx, app);
        }),
        ("double click on a marker", |ctx, app| {
            let at = dot_on_screen(app, 0, 0);
            double_click(ctx, app, at);
        }),
        ("F", |ctx, app| {
            app.views[0].select(0, false);
            let at = app.views[0].scene_rect.left_center() + egui::vec2(20.0, 0.0);
            frame_with(ctx, app, vec![egui::Event::PointerMoved(at)]);
            graph_convenience_tap(ctx, app, Key::F, Modifiers::NONE);
        }),
        // The last two are set directly: View Direction is off and Ctrl+Z waits while a file loads.
        ("preset view", |_, app| app.views[0].cam.preset = Preset::Top),
        ("view put back by undo or a layout", |_, app| {
            let view = &mut app.views[0];
            let mut spot = view.spot().unwrap();
            (spot.yaw, spot.distance) = (view.cam.yaw + 0.4, view.cam.distance);
            view.apply_spot(&spot, 0.0);
        }),
    ];
    for (name, by_hand) in moves {
        let ctx = egui::Context::default();
        let mut app = opening(&ctx, None);
        preview(&ctx, &mut app, still);
        let quick = cams(&app);
        by_hand(&ctx, &mut app);
        let moved = app.views[0].cam;
        assert_ne!(moved, quick[0], "{name} moves the view");
        preview(&ctx, &mut app, sparse);
        arrive(&ctx, &mut app);
        idle(&ctx, &mut app);
        assert_eq!(app.views[0].cam, moved, "{name} is kept");
        assert_eq!(app.views[1].cam, whole[1], "{name} in one view, the other still gets its whole motion");
    }
}

#[test]
fn a_remembered_view_is_never_framed_again() {
    let whole = whole();
    for turned in [0.4, 0.0] {
        let ctx = egui::Context::default();
        let mut app = opening(&ctx, None);
        preview(&ctx, &mut app, still);
        // Remembered turned, and once just as the still is framed (older versions saved that too).
        let mut spot = app.views[0].spot().unwrap();
        let cam = app.views[0].cam;
        let remembered = Camera { yaw: cam.yaw + turned, ..cam };
        (spot.yaw, spot.distance) = (remembered.yaw, remembered.distance);
        app.views[0].hold_load(FILES[0].into(), Some(spot));
        preview(&ctx, &mut app, still);
        preview(&ctx, &mut app, sparse);
        arrive(&ctx, &mut app);
        idle(&ctx, &mut app);
        assert_eq!(app.views[0].cam, remembered);
        assert_eq!(app.views[1].cam, whole[1], "a first visit beside it gets its whole motion");
    }
}

#[test]
fn shift_f_during_the_preview_ends_in_the_whole_motion() {
    let whole = whole();
    let ctx = egui::Context::default();
    let mut app = opening(&ctx, None);
    preview(&ctx, &mut app, still);
    let quick = cams(&app);
    let at = app.views[0].scene_rect.center();
    drag_with(&ctx, &mut app, at, at + egui::vec2(60.0, 20.0), egui::PointerButton::Secondary);
    assert_ne!(cams(&app)[0], quick[0]);
    graph_convenience_tap(&ctx, &mut app, Key::F, Modifiers::SHIFT);
    frame_with(&ctx, &mut app, vec![]);
    assert_eq!(cams(&app), quick, "all that has arrived so far");
    arrive(&ctx, &mut app);
    assert_eq!(cams(&app), whole);
}

#[test]
fn the_view_is_framed_again_only_once() {
    let ctx = egui::Context::default();
    let mut app = opening(&ctx, None);
    preview(&ctx, &mut app, still);
    preview(&ctx, &mut app, sparse);
    arrive(&ctx, &mut app);
    assert_eq!(cams(&app), whole());
    app.views[0].cam.yaw += 0.5;
    let kept = cams(&app);

    // Processing and saving publish new data for the shown file.
    for (view, path) in app.views.iter_mut().zip(FILES) {
        view.install_remote_saved(std::sync::Arc::new(ViewData::build(walk(path, &[0, 1, 2]))));
    }
    idle(&ctx, &mut app);
    assert_eq!(cams(&app), kept, "new data");

    let tab = app.layout_tabs.active_id().unwrap();
    app.new_layout_tab();
    idle(&ctx, &mut app);
    app.switch_layout_tab(tab);
    idle(&ctx, &mut app);
    assert_eq!(cams(&app), kept, "another tab and back");

    for (view, path) in app.views.iter_mut().zip(FILES) {
        let spot = view.spot();
        view.hold_load(path.into(), spot);
    }
    preview(&ctx, &mut app, still);
    preview(&ctx, &mut app, sparse);
    arrive(&ctx, &mut app);
    idle(&ctx, &mut app);
    assert_eq!(cams(&app), kept, "the same files read again");
}

#[test]
fn a_tab_left_during_the_preview_comes_back_with_the_whole_motion() {
    let ctx = egui::Context::default();
    let mut app = opening(&ctx, None);
    preview(&ctx, &mut app, still);
    let tab = app.layout_tabs.active_id().unwrap();
    let held = [0, 1].map(|k| app.views[k].held.clone().unwrap());
    app.new_layout_tab();
    frame_with(&ctx, &mut app, vec![]);
    for (held, path) in held.iter().zip(FILES) {
        held.send(views::LoadMsg::Markers(Ok((full(path), vec![])))).unwrap();
    }
    idle(&ctx, &mut app);
    app.switch_layout_tab(tab);
    frame_with(&ctx, &mut app, vec![]);
    assert_eq!(cams(&app), whole());
    idle(&ctx, &mut app);
    assert!(!app.history.actions.iter().any(|kind| kind.contains("Camera")), "nothing of it for Ctrl+Z");
}

/// Server rule (`docs/behavior_ssh.md`): the camera stays through both swaps. The full motion
/// can come many seconds after the first pose there.
#[test]
fn a_local_preview_is_framed_again_and_a_server_preview_is_not() {
    let ctx = egui::Context::default();
    let mut app = opening(&ctx, None);
    preview(&ctx, &mut app, still);
    let quick = cams(&app);
    // As the server events do it: shown once, then replaced in place.
    app.views[1].cancel_load();
    let (_tx, rx) = std::sync::mpsc::channel();
    app.views[1].show(still(FILES[1]), rx, 77, 1.0, 0.0);
    frame_with(&ctx, &mut app, vec![]);
    for data in [sparse, full] {
        app.views[1].install_remote_saved(std::sync::Arc::new(data(FILES[1])));
        idle(&ctx, &mut app);
        assert_eq!(app.views[1].cam, quick[1]);
    }
    app.views[0].held.as_ref().unwrap().send(views::LoadMsg::Markers(Ok((full(FILES[0]), vec![])))).unwrap();
    idle(&ctx, &mut app);
    assert_eq!(app.views[0].cam, whole()[0]);
}

#[test]
fn a_command_screenshot_is_taken_after_the_whole_motion_is_framed() {
    let auto = crate::pictures::shot::parse(&["--screenshot", "first.png", "--frame", "9"].map(String::from)).0;
    let ctx = egui::Context::default();
    let mut app = opening(&ctx, auto);
    let takes_picture = |out: &egui::FullOutput| out.viewport_output.values()
        .any(|viewport| viewport.commands.iter().any(|c| matches!(c, egui::ViewportCommand::Screenshot)));
    preview(&ctx, &mut app, still);
    for _ in 0..20 {
        assert!(!takes_picture(&frame_with(&ctx, &mut app, vec![])), "no picture of a preview");
    }
    arrive(&ctx, &mut app);
    assert!((0..20).any(|_| takes_picture(&frame_with(&ctx, &mut app, vec![]))));
    assert_eq!(app.views[0].pb.frame, 9);
    assert_eq!(cams(&app), whole());
}

/// One view with a folder of files, reading the first one for the first time. Its still is drawn.
fn first_still(ctx: &egui::Context, files: &[PathBuf]) -> TakViewerApp {
    let mut app = TakViewerApp::build(ctx, None, vec![], None, None);
    app.hold_loads = true;
    frame_with(ctx, &mut app, vec![]);
    app.open(ctx, files[0].clone());
    preview_in(ctx, &mut app, still);
    app
}

/// A preview of the file the active view reads arrives and is drawn.
fn preview_in(ctx: &egui::Context, app: &mut TakViewerApp, data: fn(&str) -> ViewData) {
    let view = app.view_mut();
    let path = view.loading.as_ref().expect("a file is being read").0.clone();
    view.hold_stage(data(path.to_str().unwrap()));
    frame_with(ctx, app, vec![]);
    assert!(app.view().local_stage_visible());
}

/// The full motion of the file the active view reads arrives and is drawn.
fn arrive_in(ctx: &egui::Context, app: &mut TakViewerApp) {
    let view = app.view();
    let path = &view.loading.as_ref().expect("a file is being read").0;
    view.held.as_ref().unwrap().send(views::LoadMsg::Markers(Ok((full(path.to_str().unwrap()), vec![])))).unwrap();
    frame_with(ctx, app, vec![]);
    assert!(app.view().loading.is_none());
}

/// The first file is being read again in the active view: its three steps arrive.
fn read_again(ctx: &egui::Context, app: &mut TakViewerApp, files: &[PathBuf]) {
    assert_eq!(app.view().target(), Some(files[0].as_path()));
    preview_in(ctx, app, still);
    preview_in(ctx, app, sparse);
    arrive_in(ctx, app);
}

/// Shift+F has nothing to add.
fn shows_the_whole_motion(ctx: &egui::Context, app: &mut TakViewerApp) -> bool {
    let cam = app.view().cam;
    app.fit_all();
    frame_with(ctx, app, vec![]);
    app.view().cam == cam
}

/// The app is closed and started again. Its first tab's file is read by the test, from the
/// position the app gave it.
fn restart(app: &mut TakViewerApp) -> (egui::Context, TakViewerApp) {
    let (ctx, mut again) = start_again(app);
    let first = again.layout_tabs.tabs()[0].id;
    again.switch_layout_tab_internal(first);
    read_by_the_test(again.view_mut());
    frame_with(&ctx, &mut again, vec![]);
    (ctx, again)
}

/// Started again with the first tab behind another one: its file is read there, never drawn.
fn restart_behind(app: &mut TakViewerApp, arrives: bool) -> TakViewerApp {
    let (ctx, mut again) = start_again(app);
    assert_ne!(again.layout_tabs.active_id(), Some(again.layout_tabs.tabs()[0].id));
    let view = &mut again.layout_tabs.tabs_mut()[0].layout.as_mut().unwrap().views[0];
    read_by_the_test(view);
    if arrives { send_all(view); }
    idle(&ctx, &mut again);
    let view = &again.layout_tabs.tabs()[0].layout.as_ref().unwrap().views[0];
    assert_eq!((view.loading.is_none(), view.data.is_some()), (arrives, arrives));
    again
}

fn start_again(app: &mut TakViewerApp) -> (egui::Context, TakViewerApp) {
    let mut storage = FileLike::default();
    eframe::App::save(app, &mut storage);
    let ctx = egui::Context::default();
    let mut again = TakViewerApp::build(&ctx, Some(&storage), vec![], None, None);
    again.hold_loads = true;
    (ctx, again)
}

fn read_by_the_test(view: &mut View) {
    let (path, spot) = (view.target().unwrap().to_path_buf(), view.restore.spot.take());
    view.hold_load(path, spot);
}

/// The full motion is ready. The next frame takes it.
fn send_all(view: &View) {
    let path = view.target().unwrap().to_str().unwrap();
    view.held.as_ref().unwrap().send(views::LoadMsg::Markers(Ok((full(path), vec![])))).unwrap();
}

/// Leave the first file in the active view and come back to it, until it is being read again.
type Return = fn(&egui::Context, &mut TakViewerApp, &[PathBuf]);

const NEXT_FILE: (&str, Return) = ("next file and back", |ctx, app, files| {
    app.open(ctx, files[1].clone());
    frame_with(ctx, app, vec![]);
    app.open(ctx, files[0].clone());
});
/// The still stays on screen while the second file is read. The third one replaces that read.
const TWO_FILES_ON: (&str, Return) = ("two files on and back", |ctx, app, files| {
    for file in [1, 2, 0] {
        app.open(ctx, files[file].clone());
        frame_with(ctx, app, vec![]);
    }
});
const CLOSE_VIEW: (&str, Return) = ("view closed, opened again", |ctx, app, files| {
    app.open_side(ctx, files[1].clone());
    arrive_in(ctx, app);
    app.close_view(0);
    frame_with(ctx, app, vec![]);
    app.open(ctx, files[0].clone());
});

#[test]
fn a_file_left_during_its_preview_is_a_first_visit_again() {
    let ways: [(&str, Return); 7] = [
        NEXT_FILE,
        TWO_FILES_ON,
        CLOSE_VIEW,
        ("Shift+F while the next file is read", |ctx, app, files| {
            app.open(ctx, files[1].clone());
            app.fit_all();
            frame_with(ctx, app, vec![]);
            app.open(ctx, files[2].clone());
            app.open(ctx, files[0].clone());
        }),
        ("next file read, opened again", |ctx, app, files| {
            app.open(ctx, files[1].clone());
            arrive_in(ctx, app);
            app.open(ctx, files[0].clone());
        }),
        ("view closed and Ctrl+Shift+T", |ctx, app, files| {
            app.open_side(ctx, files[1].clone());
            arrive_in(ctx, app);
            app.close_view(0);
            frame_with(ctx, app, vec![]);
            reopen_key(ctx, app);
            app.activate(0);
            // Ctrl+Shift+T alone leaves the view waiting (as in `arrive` of `support.rs`).
            app.promote_shared_waiter(ctx, &files[0]);
            frame_with(ctx, app, vec![]);
        }),
        ("full motion unreadable, opened again", |ctx, app, files| {
            app.view().held.as_ref().unwrap().send(views::LoadMsg::Markers(Err("damaged".into()))).unwrap();
            frame_with(ctx, app, vec![]);
            assert!(app.view().loading.is_none() && app.view().local_stage_incomplete());
            app.open(ctx, files[0].clone());
        }),
    ];
    for (name, leave_and_return) in ways {
        let ctx = egui::Context::default();
        let dir = comment_dir("left_during_preview");
        let files = take_files(&dir, &["a.takm", "b.takm", "c.takm"]);
        let mut app = first_still(&ctx, &files);
        let narrow = app.view().cam;
        leave_and_return(&ctx, &mut app, &files);
        read_again(&ctx, &mut app, &files);
        assert_ne!(app.view().cam, narrow, "{name}");
        assert!(shows_the_whole_motion(&ctx, &mut app), "{name}");
        // Seen whole, it is remembered like any other file.
        let seen = app.view().cam.distance;
        app.open(&ctx, files[2].clone());
        assert_eq!(views::recall(&app.settings.file_memory, &files[0]).map(|spot| spot.distance), Some(seen), "{name}");
    }
}

#[test]
fn an_app_closed_during_a_preview_starts_with_a_first_visit() {
    for hidden in [false, true] {
        let ctx = egui::Context::default();
        let dir = comment_dir("closed_during_preview");
        let files = take_files(&dir, &["a.takm"]);
        let mut app = first_still(&ctx, &files);
        let narrow = app.view().cam;
        if hidden {
            // The full motion arrives behind another tab, and nobody looks at it any more.
            let held = app.view().held.clone().unwrap();
            app.new_layout_tab();
            held.send(views::LoadMsg::Markers(Ok((full(files[0].to_str().unwrap()), vec![])))).unwrap();
            idle(&ctx, &mut app);
        }
        let (ctx, mut again) = restart(&mut app);
        read_again(&ctx, &mut again, &files);
        assert_ne!(again.view().cam, narrow, "hidden {hidden}");
        assert!(shows_the_whole_motion(&ctx, &mut again), "hidden {hidden}");
    }
}

/// Only the camera is unknown after an untouched preview.
#[test]
fn frame_and_markers_of_an_untouched_preview_are_remembered() {
    let ctx = egui::Context::default();
    let dir = comment_dir("untouched_preview");
    let files = take_files(&dir, &["a.takm", "b.takm", "c.takm"]);
    let mut app = first_still(&ctx, &files);
    preview_in(&ctx, &mut app, sparse);
    app.view_mut().pb.set_frame(6, 0.0);
    app.view_mut().select(1, false);
    frame_with(&ctx, &mut app, vec![]);
    (NEXT_FILE.1)(&ctx, &mut app, &files);
    read_again(&ctx, &mut app, &files);
    assert!(shows_the_whole_motion(&ctx, &mut app));
    assert_eq!((app.view().pb.frame, app.view().primary), (6, Some(1)));
}

#[test]
fn a_file_left_after_a_move_by_hand_keeps_that_view() {
    for (name, leave_and_return) in [NEXT_FILE, TWO_FILES_ON, CLOSE_VIEW] {
        for moved in [true, false] {
            let ctx = egui::Context::default();
            let dir = comment_dir("moved_during_preview");
            let files = take_files(&dir, &["a.takm", "b.takm", "c.takm"]);
            let mut app = first_still(&ctx, &files);
            if moved {
                let at = app.view().scene_rect.center();
                drag_with(&ctx, &mut app, at, at + egui::vec2(60.0, 20.0), egui::PointerButton::Secondary);
            }
            let left = app.view().cam;
            leave_and_return(&ctx, &mut app, &files);
            read_again(&ctx, &mut app, &files);
            assert_eq!(app.view().cam == left, moved, "{name}, moved {moved}");
        }
    }
    let ctx = egui::Context::default();
    let dir = comment_dir("moved_then_closed");
    let files = take_files(&dir, &["a.takm"]);
    let mut app = first_still(&ctx, &files);
    app.view_mut().cam.yaw += 0.4;
    let left = app.view().cam;
    let (ctx, mut again) = restart(&mut app);
    read_again(&ctx, &mut again, &files);
    assert_eq!(again.view().cam, left, "app closed");
}

#[test]
fn an_older_remembered_view_survives_a_preview_left_untouched() {
    for closed in [false, true] {
        let ctx = egui::Context::default();
        let dir = comment_dir("older_view");
        let files = take_files(&dir, &["a.takm", "b.takm", "c.takm"]);
        let mut app = first_still(&ctx, &files);
        arrive_in(&ctx, &mut app);
        app.view_mut().cam.yaw += 0.4;
        let older = app.view().cam;
        (NEXT_FILE.1)(&ctx, &mut app, &files);
        preview_in(&ctx, &mut app, still);
        assert_eq!(app.view().cam, older);
        // Shift+F puts the automatic fit of the still over it. Then the file is left at once.
        app.fit_all();
        frame_with(&ctx, &mut app, vec![]);
        assert_ne!(app.view().cam, older);
        let (ctx, mut app) = if closed { restart(&mut app) } else {
            (TWO_FILES_ON.1)(&ctx, &mut app, &files);
            (ctx, app)
        };
        read_again(&ctx, &mut app, &files);
        assert_eq!(app.view().cam, older, "app closed {closed}");
    }
}

// ───── A remembered view is a view of that file ─────

fn empty_app(ctx: &egui::Context) -> TakViewerApp {
    let mut app = TakViewerApp::build(ctx, None, vec![], None, None);
    app.hold_loads = true;
    frame_with(ctx, &mut app, vec![]);
    app
}

/// All of a file is seen, then its view is turned and put on a frame.
fn look_at(ctx: &egui::Context, app: &mut TakViewerApp, file: &Path, turn: f32, frame: i64) -> (Camera, i64) {
    app.open(ctx, file.to_path_buf());
    arrive_in(ctx, app);
    let view = app.view_mut();
    view.cam.yaw += turn;
    view.pb.set_frame(frame, 0.0);
    view.select(1, false);
    frame_with(ctx, app, vec![]);
    looking(app)
}

fn looking(app: &TakViewerApp) -> (Camera, i64) {
    (app.view().cam, app.view().pb.frame)
}

#[test]
fn an_app_closed_while_the_next_file_is_read_keeps_each_file_its_own_view() {
    for seen_before in [false, true] {
        for steps in [&[1][..], &[2, 1]] {
            let ctx = egui::Context::default();
            let dir = comment_dir("closed_while_reading");
            let files = take_files(&dir, &["a.takm", "b.takm", "c.takm"]);
            let mut app = empty_app(&ctx);
            let of_b = seen_before.then(|| look_at(&ctx, &mut app, &files[1], 0.2, 3));
            let of_a = look_at(&ctx, &mut app, &files[0], 0.4, 7);
            for &next in steps {
                app.open(&ctx, files[next].clone());
                frame_with(&ctx, &mut app, vec![]);
            }
            assert_eq!(app.view().path(), Some(files[0].as_path()), "the first file is still on screen");
            let name = format!("seen before {seen_before}, steps {steps:?}");
            app.sync_settings();
            let saved = &app.settings.layout_tabs.as_ref().unwrap()[0].views[0];
            assert_eq!(saved.spot.as_ref().map(|spot| (&spot.path, spot.frame)), of_b.map(|(_, frame)| (&saved.path, frame)), "stored, {name}");
            let (ctx, mut again) = restart(&mut app);
            assert_eq!(again.view().target(), Some(files[1].as_path()));
            arrive_in(&ctx, &mut again);
            if let Some(of_b) = of_b {
                assert_eq!(looking(&again), of_b, "{name}");
            } else {
                assert_eq!((again.view().pb.frame, again.view().primary), (0, None), "{name}");
                assert!(shows_the_whole_motion(&ctx, &mut again), "{name}");
            }
            again.open(&ctx, files[0].clone());
            arrive_in(&ctx, &mut again);
            assert_eq!(looking(&again), of_a, "the file on screen, {name}");
        }
    }
}

#[test]
fn a_file_that_cannot_be_read_leaves_the_one_on_screen_its_own_view() {
    let ctx = egui::Context::default();
    let dir = comment_dir("next_unreadable");
    let files = take_files(&dir, &["a.takm", "b.takm"]);
    let mut app = empty_app(&ctx);
    look_at(&ctx, &mut app, &files[1], 0.2, 3);
    let of_a = look_at(&ctx, &mut app, &files[0], 0.4, 7);
    app.open(&ctx, files[1].clone());
    app.view().held.as_ref().unwrap().send(views::LoadMsg::Markers(Err("damaged".into()))).unwrap();
    frame_with(&ctx, &mut app, vec![]);
    app.sync_settings();
    let saved = &app.settings.layout_tabs.as_ref().unwrap()[0].views[0];
    assert_eq!(saved.spot.as_ref().map(|spot| (&spot.path, spot.frame)), Some((&saved.path, of_a.1)), "the tab's own position");
    let (ctx, mut again) = restart(&mut app);
    assert_eq!(again.view().target(), Some(files[0].as_path()));
    arrive_in(&ctx, &mut again);
    assert_eq!(looking(&again), of_a);
}

/// Versions before this rule saved a file being read with the position of the file before it.
#[test]
fn a_saved_position_of_another_file_is_not_used() {
    for seen_before in [false, true] {
        let ctx = egui::Context::default();
        let dir = comment_dir("saved_for_another");
        let files = take_files(&dir, &["a.takm", "b.takm"]);
        let mut app = empty_app(&ctx);
        let of_b = seen_before.then(|| look_at(&ctx, &mut app, &files[1], 0.2, 3));
        look_at(&ctx, &mut app, &files[0], 0.4, 7);
        app.sync_settings();
        let mut settings = app.settings.clone();
        settings.layout_tabs.as_mut().unwrap()[0].views[0].path = files[1].to_string_lossy().into_owned();
        let mut storage = FileLike::default();
        eframe::set_value(&mut storage, eframe::APP_KEY, &settings);
        let again = TakViewerApp::build(&ctx, Some(&storage), vec![], None, None);
        assert_eq!(again.view().target(), Some(files[1].as_path()));
        assert_eq!(again.view().restore.spot.as_ref().map(|spot| (spot.path.as_str(), spot.frame)),
            of_b.map(|(_, frame)| (files[1].to_str().unwrap(), frame)), "seen before {seen_before}");
    }
}

#[test]
fn a_file_loaded_but_never_drawn_is_a_first_visit_again() {
    // Behind another tab.
    let ctx = egui::Context::default();
    let dir = comment_dir("never_drawn");
    let files = take_files(&dir, &["a.takm", "b.takm"]);
    let mut app = empty_app(&ctx);
    app.open(&ctx, files[0].clone());
    send_all(app.view());
    app.new_layout_tab();
    idle(&ctx, &mut app);
    let (ctx, mut again) = restart(&mut app);
    arrive_in(&ctx, &mut again);
    assert!(shows_the_whole_motion(&ctx, &mut again), "behind another tab");

    // Behind another view of the same place.
    let ctx = egui::Context::default();
    let mut app = empty_app(&ctx);
    app.open(&ctx, files[0].clone());
    arrive_in(&ctx, &mut app);
    app.open_side(&ctx, files[1].clone());
    dock::set_editor_layout(&mut app.dock, &dock::EditorLayout::Leaf { slots: vec![0, 1], active: 0 });
    app.activate(0);
    send_all(&app.views[1]);
    idle(&ctx, &mut app);
    assert!(app.views[1].data.is_some() && app.views[1].fit_pending, "loaded, not drawn");
    app.sync_settings();
    assert_eq!(views::recall(&app.settings.file_memory, &files[1]).map(|spot| spot.distance), Some(0.0));
}

#[test]
fn a_missing_camera_stays_missing_until_the_file_is_drawn() {
    for arrives in [true, false] {
        let ctx = egui::Context::default();
        let dir = comment_dir("two_restarts");
        let files = take_files(&dir, &["a.takm"]);
        let mut app = first_still(&ctx, &files);
        app.new_layout_tab();
        idle(&ctx, &mut app);
        let mut behind = restart_behind(&mut app, arrives);
        let (ctx, mut again) = restart(&mut behind);
        read_again(&ctx, &mut again, &files);
        assert!(shows_the_whole_motion(&ctx, &mut again), "arrives behind the other tab {arrives}");
    }
}

/// Two tabs show one file. One was turned, the other never drawn whole: it has a frame and
/// markers of its own but no camera.
#[test]
fn a_tab_without_a_camera_keeps_its_frame_and_takes_the_older_camera() {
    let ctx = egui::Context::default();
    let dir = comment_dir("tab_without_camera");
    let files = take_files(&dir, &["a.takm"]);
    let mut app = first_still(&ctx, &files);
    preview_in(&ctx, &mut app, sparse);
    app.view_mut().pb.set_frame(3, 0.0);
    app.view_mut().select(0, false);
    frame_with(&ctx, &mut app, vec![]);
    send_all(app.view());
    app.new_layout_tab();
    idle(&ctx, &mut app);
    app.open(&ctx, files[0].clone());
    frame_with(&ctx, &mut app, vec![]);
    let view = app.view_mut();
    view.cam.yaw += 0.4;
    view.pb.set_frame(7, 0.0);
    view.select(1, false);
    frame_with(&ctx, &mut app, vec![]);
    let turned = looking(&app);
    // Closed twice: the first time without looking at the first tab.
    let mut behind = restart_behind(&mut app, true);
    assert_eq!(views::recall(&behind.settings.file_memory, &files[0]).map(|spot| (spot.yaw, spot.distance, spot.frame)),
        Some((turned.0.yaw, turned.0.distance, turned.1)), "the older view itself is not touched");
    let (ctx, mut again) = restart(&mut behind);
    arrive_in(&ctx, &mut again);
    assert_eq!(looking(&again), (turned.0, 3));
    assert_eq!(again.view().primary, Some(0));
}

/// Nothing to fit: the camera on screen is still the one of the file before it.
#[test]
fn a_file_without_positions_does_not_remember_the_camera_of_the_file_before_it() {
    for moved in [false, true] {
        let ctx = egui::Context::default();
        let dir = comment_dir("no_positions");
        let files = take_files(&dir, &["a.takm", "b.takm"]);
        let mut app = empty_app(&ctx);
        look_at(&ctx, &mut app, &files[0], 0.4, 7);
        app.open(&ctx, files[1].clone());
        let empty = ViewData::build(walk(files[1].to_str().unwrap(), &[]));
        assert!(empty.bounds.is_none());
        app.view().held.as_ref().unwrap().send(views::LoadMsg::Markers(Ok((empty, vec![])))).unwrap();
        frame_with(&ctx, &mut app, vec![]);
        if moved { app.view_mut().cam.yaw += 0.4; }
        app.open(&ctx, files[0].clone());
        let spot = views::recall(&app.settings.file_memory, &files[1]).unwrap();
        assert_eq!(spot.distance > 0.0, moved, "moved by hand {moved}");
    }
}

/// The step between the still and the full motion: more of the motion, not all of it.
#[test]
fn the_sparse_preview_counts_as_a_preview() {
    let ctx = egui::Context::default();
    let mut app = opening(&ctx, None);
    preview(&ctx, &mut app, still);
    let quick = cams(&app);
    preview(&ctx, &mut app, sparse);
    assert_eq!(cams(&app), quick, "it does not move the view");
    app.activate(0);
    app.fit_all();
    frame_with(&ctx, &mut app, vec![]);
    assert_ne!(cams(&app)[0], quick[0], "Shift+F fits what has arrived");
    assert_eq!(app.views[0].spot().unwrap().distance, 0.0, "and that is not remembered");
    arrive(&ctx, &mut app);
    assert_eq!(cams(&app), whole());
}

/// Server rule (`docs/behavior_ssh.md`): the first camera stays, also when the read broke off
/// and the file is opened again.
#[test]
fn a_server_file_opened_again_after_a_break_is_not_framed_again() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    let server = app.remote.manager.fake_open_list();
    let location = crate::storage::ssh::RemoteLocation { host: "CHO_workstation".into(), path: "/data/a.takm".into() };
    let key = location.memory_key();
    app.open_remote_in(&ctx, 0, location.clone(), false);
    app.remote.manager.fake_marker_reply(server.opened().0, location.clone(), still(key.to_str().unwrap()));
    frame_with(&ctx, &mut app, vec![]);
    let quick = app.view().cam;
    assert!(app.view().remote.is_some() && app.view().is_ssh_preview());
    assert_eq!(app.view().spot().unwrap().distance, quick.distance);
    app.view_mut().remote_warning = Some("lost".into());
    app.open_remote_in(&ctx, 0, location.clone(), false);
    assert!(server.analog_released().is_some(), "the broken read is let go");
    app.remote.manager.fake_marker_reply(server.opened().0, location, full(key.to_str().unwrap()));
    idle(&ctx, &mut app);
    assert!(!app.view().is_ssh_preview() && app.view().remote.is_some());
    assert_eq!(app.view().cam, quick);
}

/// The next server file is still being read when the view is closed. Brought back, it is a first
/// visit, not the view of the file that was on screen.
#[test]
fn a_server_file_closed_while_it_is_read_does_not_take_the_view_before_it() {
    let at = |path: &str| crate::storage::ssh::RemoteLocation { host: "CHO_workstation".into(), path: path.into() };
    for before_is_local in [false, true] {
        let ctx = egui::Context::default();
        let dir = comment_dir("server_closed");
        let files = take_files(&dir, &["a.takm"]);
        let mut app = empty_app(&ctx);
        let server = app.remote.manager.fake_open_list();
        let next = at("/data/b.takm");
        let of_a = if before_is_local { look_at(&ctx, &mut app, &files[0], 0.4, 7) } else {
            let first = at("/data/a.takm");
            app.open_remote_in(&ctx, 0, first.clone(), false);
            let key = first.memory_key();
            app.remote.manager.fake_marker_reply(server.opened().0, first, full(key.to_str().unwrap()));
            frame_with(&ctx, &mut app, vec![]);
            let view = app.view_mut();
            view.cam.yaw += 0.4;
            view.pb.set_frame(7, 0.0);
            view.select(1, false);
            frame_with(&ctx, &mut app, vec![]);
            looking(&app)
        };
        app.open_remote_in(&ctx, 0, next.clone(), false);
        server.opened();
        frame_with(&ctx, &mut app, vec![]);
        assert_eq!(looking(&app), of_a, "the file before it is still on screen");
        app.close_view(0);
        frame_with(&ctx, &mut app, vec![]);
        assert!(server.analog_released().is_some(), "the read is let go");
        app.reopen_layout_item_with_context(&ctx);
        assert_eq!(app.view().target(), Some(next.memory_key().as_path()));
        frame_with(&ctx, &mut app, vec![]);
        let key = next.memory_key();
        app.remote.manager.fake_marker_reply(server.opened().0, next, full(key.to_str().unwrap()));
        frame_with(&ctx, &mut app, vec![]);
        assert_eq!(app.view().path(), Some(key.as_path()));
        let name = format!("local file before it {before_is_local}");
        assert_eq!((app.view().pb.frame, app.view().primary), (0, None), "{name}");
        assert!(shows_the_whole_motion(&ctx, &mut app), "{name}");
    }
}

/// A batch goes to another slot when its own is taken, and its file is read again or shared. The
/// view of `a` in it had no camera of its own, but the file has an older view.
#[test]
fn a_batch_reopened_without_a_camera_takes_the_older_view_of_the_file() {
    for open_elsewhere in [false, true] {
        let ctx = egui::Context::default();
        let dir = comment_dir("batch_without_camera");
        let files = take_files(&dir, &["a.takm", "b.takm", "c.takm"]);
        let mut app = empty_app(&ctx);
        let older = look_at(&ctx, &mut app, &files[0], 0.4, 7).0;
        app.open(&ctx, files[1].clone());
        arrive_in(&ctx, &mut app);
        // Shift+F during the preview, then the full motion cannot be read.
        app.open(&ctx, files[0].clone());
        preview_in(&ctx, &mut app, still);
        app.fit_all();
        preview_in(&ctx, &mut app, sparse);
        app.view().held.as_ref().unwrap().send(views::LoadMsg::Markers(Err("damaged".into()))).unwrap();
        frame_with(&ctx, &mut app, vec![]);
        app.view_mut().pb.set_frame(3, 0.0);
        app.view_mut().select(0, false);
        frame_with(&ctx, &mut app, vec![]);
        assert_eq!(app.view().spot().unwrap().distance, 0.0);
        let tab = app.layout_tabs.active_id().unwrap();
        if open_elsewhere {
            app.new_layout_tab();
            app.open(&ctx, files[0].clone());
            arrive_in(&ctx, &mut app);
            assert_eq!(app.view().cam, older);
            app.switch_layout_tab_internal(tab);
        }
        app.open_side(&ctx, files[1].clone());
        arrive_in(&ctx, &mut app);
        let row = app.editor_rows().into_iter().find(|row| row.tab_id == tab && row.slot == 0).unwrap();
        app.begin_editor_batch(&ctx, BTreeSet::from([row]));
        assert_eq!(app.open_views(), [1]);
        app.open_side(&ctx, files[2].clone());
        arrive_in(&ctx, &mut app);
        assert_eq!(app.views[0].path(), Some(files[2].as_path()));
        reopen_key(&ctx, &mut app);
        assert_eq!(app.open_views(), [0, 1, 2]);
        app.activate(2);
        assert_eq!((app.view().target(), app.view().loading.is_none()), (Some(files[0].as_path()), open_elsewhere));
        if !open_elsewhere { arrive_in(&ctx, &mut app); }
        frame_with(&ctx, &mut app, vec![]);
        assert_eq!(looking(&app), (older, 3), "open elsewhere {open_elsewhere}");
        assert_eq!(app.view().primary, Some(0));
    }
}

/// Turned during the preview, closed with the view or with its whole tab, then Ctrl+Shift+T.
#[test]
fn a_view_moved_during_the_preview_comes_back_after_it_was_closed() {
    for whole_tab in [false, true] {
        for moved in [true, false] {
            let ctx = egui::Context::default();
            let dir = comment_dir("moved_and_reopened");
            let files = take_files(&dir, &["a.takm", "b.takm"]);
            let mut app = first_still(&ctx, &files);
            if moved {
                let at = app.view().scene_rect.center();
                drag_with(&ctx, &mut app, at, at + egui::vec2(60.0, 20.0), egui::PointerButton::Secondary);
            }
            preview_in(&ctx, &mut app, sparse);
            app.view_mut().pb.set_frame(6, 0.0);
            app.view_mut().select(1, false);
            frame_with(&ctx, &mut app, vec![]);
            let left = app.view().cam;
            if !whole_tab {
                app.open_side(&ctx, files[1].clone());
                arrive_in(&ctx, &mut app);
            }
            app.close_view(0);
            assert_eq!(app.layout_tabs.tabs().is_empty(), whole_tab);
            frame_with(&ctx, &mut app, vec![]);
            reopen_key(&ctx, &mut app);
            app.activate(0);
            app.promote_shared_waiter(&ctx, &files[0]);
            frame_with(&ctx, &mut app, vec![]);
            read_again(&ctx, &mut app, &files);
            let name = format!("whole tab {whole_tab}, moved {moved}");
            if moved { assert_eq!(app.view().cam, left, "{name}"); } else { assert!(shows_the_whole_motion(&ctx, &mut app), "{name}"); }
            assert_eq!((app.view().pb.frame, app.view().primary), (6, Some(1)), "{name}");
        }
    }
}

/// Plate `P1` was chosen in the tab, `P2` in the file's older view, which gives only its camera.
#[test]
fn a_tab_without_a_camera_keeps_its_own_plate() {
    let ctx = egui::Context::default();
    let dir = comment_dir("own_plate");
    let files = take_files(&dir, &["a.takm"]);
    let mut app = empty_app(&ctx);
    let older = look_at(&ctx, &mut app, &files[0], 0.4, 7).0;
    app.sync_settings();
    let mut settings = app.settings.clone();
    settings.file_memory[0].plate = Some("P2".into());
    let own = settings.layout_tabs.as_mut().unwrap()[0].views[0].spot.as_mut().unwrap();
    (own.distance, own.frame, own.plate) = (0.0, 3, Some("P1".into()));
    let mut storage = FileLike::default();
    eframe::set_value(&mut storage, eframe::APP_KEY, &settings);
    let mut again = TakViewerApp::build(&ctx, Some(&storage), vec![], None, None);
    again.hold_loads = true;
    read_by_the_test(again.view_mut());
    let data = views::sample_with_plates(files[0].to_str().unwrap(), &["M", "N"]);
    again.view().held.as_ref().unwrap().send(views::LoadMsg::Markers(Ok((data, vec![])))).unwrap();
    frame_with(&ctx, &mut again, vec![]);
    let view = again.view();
    let plate = view.plate.map(|plate| view.data.as_ref().unwrap().plates[plate].name.as_str());
    assert_eq!((plate, looking(&again)), (Some("P1"), (older, 3)));
}

/// Nothing to fit: Shift+F changes nothing, and the view turned by hand is remembered.
#[test]
fn shift_f_without_positions_keeps_a_view_turned_by_hand() {
    let turn = |ctx: &egui::Context, app: &mut TakViewerApp| {
        let at = app.view().scene_rect.center();
        drag_with(ctx, app, at, at + egui::vec2(60.0, 20.0), egui::PointerButton::Secondary);
        app.view().cam
    };
    for (seen_before, by_menu) in [(false, false), (true, false), (false, true)] {
        let ctx = egui::Context::default();
        let dir = comment_dir("no_positions_shift_f");
        let files = take_files(&dir, &["a.takm", "b.takm"]);
        let mut app = empty_app(&ctx);
        let read = |app: &mut TakViewerApp| {
            app.open(&ctx, files[1].clone());
            let empty = ViewData::build(walk(files[1].to_str().unwrap(), &[]));
            app.view().held.as_ref().unwrap().send(views::LoadMsg::Markers(Ok((empty, vec![])))).unwrap();
            frame_with(&ctx, app, vec![]);
        };
        read(&mut app);
        if seen_before {
            app.view_mut().cam.yaw += 0.2;
            look_at(&ctx, &mut app, &files[0], 0.4, 7);
            read(&mut app);
        }
        let turned = turn(&ctx, &mut app);
        if by_menu { app.fit_all(); } else { graph_convenience_tap(&ctx, &mut app, Key::F, Modifiers::SHIFT); }
        frame_with(&ctx, &mut app, vec![]);
        assert_eq!(app.view().cam, turned, "nothing to fit");
        app.open(&ctx, files[0].clone());
        let spot = views::recall(&app.settings.file_memory, &files[1]).unwrap();
        assert_eq!((spot.yaw, spot.distance), (turned.yaw, turned.distance), "seen before {seen_before}, by menu {by_menu}");
    }
    // A preview without positions: the full motion is still to come, and Shift+F asks for it.
    let ctx = egui::Context::default();
    let dir = comment_dir("no_positions_yet");
    let files = take_files(&dir, &["a.takm"]);
    let mut app = empty_app(&ctx);
    app.open(&ctx, files[0].clone());
    preview_in(&ctx, &mut app, |path| ViewData::build_local_preview(walk(path, &[]), 0, vec![vec![(0, 9)]; 2], true));
    assert!(app.view().data.as_ref().unwrap().bounds.is_none());
    turn(&ctx, &mut app);
    graph_convenience_tap(&ctx, &mut app, Key::F, Modifiers::SHIFT);
    frame_with(&ctx, &mut app, vec![]);
    arrive_in(&ctx, &mut app);
    assert!(shows_the_whole_motion(&ctx, &mut app));
}
