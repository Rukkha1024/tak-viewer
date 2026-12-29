use crate::app::*;
use super::support::*;
use super::close_wait_until;

#[test]
fn a_name_tag_dropped_near_a_side_of_another_view_goes_there() {
    // VS Code way: let go near the left edge of view 0 (not on a small button).
    let ctx = egui::Context::default();
    let mut app = two_views(&ctx);
    let p0 = place_of(&app, Pane::View(0));
    let p1 = place_of(&app, Pane::View(1));
    let from = text_in(&ctx, &mut app, "b.tak", egui::Rect::from_min_size(p1.min, egui::vec2(p1.width(), dock::TAB_H)));
    drag(&ctx, &mut app, from, egui::pos2(p0.left() + 0.08 * p0.width(), p0.center().y));
    frame_with(&ctx, &mut app, vec![]);
    let (r0, r1) = (place_of(&app, Pane::View(0)), place_of(&app, Pane::View(1)));
    assert!(r1.right() <= r0.left() + 1.0, "view 1 moved left of view 0: {r0:?} {r1:?}");
}

#[test]
fn an_explorer_file_dropped_on_a_view_opens_there_or_beside_it() {
    use crate::storage::workspace::{Listing, WsFile};
    let dir = PathBuf::from("no_such_dir_tak_viewer_test");
    let file = |name: &str| WsFile { path: dir.join(name), name: name.into(), size: 0, modified: None };
    let with_folder = |ctx: &egui::Context| {
        let mut app = two_views(ctx);
        let listing = Listing::Ready { dirs: vec![], files: vec![file("z.tak"), file("y.tak")] };
        app.workspace = Workspace::from_listings(vec![dir.clone()], std::collections::HashMap::from([(dir.clone(), listing)]));
        app.explorer.expand(&mut app.workspace, &dir);
        frame_with(ctx, &mut app, vec![]);
        app
    };
    // Near the right edge of view 0: a new view between view 0 and view 1.
    let ctx = egui::Context::default();
    let mut app = with_folder(&ctx);
    let explorer = place_of(&app, Pane::Explorer);
    let p0 = place_of(&app, Pane::View(0));
    let from = text_in(&ctx, &mut app, "z.tak", explorer);
    drag(&ctx, &mut app, from, egui::pos2(p0.right() - 0.06 * p0.width(), p0.center().y));
    let mut shown = dock::views(&app.dock);
    shown.sort();
    assert_eq!(shown, vec![0, 1, 2], "a third view");
    assert_eq!(app.views[2].target(), Some(dir.join("z.tak").as_path()));
    assert_eq!(app.active, 2);
    let rects = dock::view_rects(&app.dock, dock::NOMINAL_AREA);
    let r = |k: u8| rects.iter().find(|(v, _)| *v == k).unwrap().1;
    assert!(r(2).left() >= r(0).right() - 0.5 && r(2).right() <= r(1).left() + 0.5, "right of view 0, left of view 1: {rects:?}");
    assert!(egui::DragAndDrop::payload::<explorer::FileDrag>(&ctx).is_none(), "drag over");

    // In the middle of view 1: view 1 shows the file, no new view.
    let ctx = egui::Context::default();
    let mut app = with_folder(&ctx);
    let explorer = place_of(&app, Pane::Explorer);
    let p1 = place_of(&app, Pane::View(1));
    let from = text_in(&ctx, &mut app, "y.tak", explorer);
    drag(&ctx, &mut app, from, p1.center());
    let mut shown = dock::views(&app.dock);
    shown.sort();
    assert_eq!(shown, vec![0, 1]);
    assert_eq!(app.views[1].target(), Some(dir.join("y.tak").as_path()));
    assert_eq!(app.views[0].path(), Some(Path::new("a.tak")), "view 0 keeps its file");
    assert_eq!(app.active, 1);
}

/// One view (a.tak) with the Anatomy panel shown and an Explorer row "z.tak".
fn explorer_with_anatomy(ctx: &egui::Context) -> (TakViewerApp, PathBuf) {
    use crate::storage::workspace::{Listing, WsFile};
    let dir = PathBuf::from("no_such_dir_tak_viewer_test");
    let file = |name: &str| WsFile { path: dir.join(name), name: name.into(), size: 0, modified: None };
    let mut app = one_view(ctx);
    app.show_pane(Pane::Anatomy);
    let listing = Listing::Ready { dirs: vec![], files: vec![file("z.tak")] };
    app.workspace = Workspace::from_listings(vec![dir.clone()], std::collections::HashMap::from([(dir.clone(), listing)]));
    app.explorer.expand(&mut app.workspace, &dir);
    frame_with(ctx, &mut app, vec![]);
    (app, dir)
}

#[test]
fn an_explorer_file_dropped_on_the_anatomy_panel_chooses_the_static_and_opens_nothing() {
    let ctx = egui::Context::default();
    let (mut app, dir) = explorer_with_anatomy(&ctx);
    let explorer = place_of(&app, Pane::Explorer);
    let panel = app.anatomy.panel_rect.expect("the Anatomy panel is drawn");
    let from = text_in(&ctx, &mut app, "z.tak", explorer);
    drag(&ctx, &mut app, from, panel.center());
    let still = dir.join("z.tak");
    assert_eq!(app.angles.picked_static(Path::new("a.tak")).as_deref(), Some(&still));
    assert_eq!(app.open_views(), vec![0]);
    assert_eq!(app.views[0].target(), Some(Path::new("a.tak")));
    assert!(egui::DragAndDrop::payload::<explorer::FileDrag>(&ctx).is_none(), "drag over");
}

#[test]
fn an_explorer_file_dropped_on_a_view_still_opens_while_anatomy_is_shown() {
    let ctx = egui::Context::default();
    let (mut app, dir) = explorer_with_anatomy(&ctx);
    let explorer = place_of(&app, Pane::Explorer);
    let view = place_of(&app, Pane::View(0));
    let from = text_in(&ctx, &mut app, "z.tak", explorer);
    drag(&ctx, &mut app, from, view.center());
    assert_eq!(app.views[0].target(), Some(dir.join("z.tak").as_path()));
    assert!(app.angles.picked_static(Path::new("a.tak")).is_none());
    assert!(egui::DragAndDrop::payload::<explorer::FileDrag>(&ctx).is_none(), "drag over");
}

// ── `.takm` in the window (sub-task 2): every place that opens a `.tak` opens a `.takm` too ──

/// A folder (not under any repo's `input/`) with a TAK, its `.takm`, another `.takm` in
/// capitals and files the viewer does not open. Contents are not real takes: the tests hand
/// the view a sample (`takm_arrive`).
fn takm_dir(name: &str) -> (tak_core::test_support::TempDir, Vec<PathBuf>) {
    let dir = tak_core::test_support::TempDir::new(&format!("tak_viewer_takm_{name}"));
    let f = take_files(&dir, &["a.tak", "a.takm", "b.TAKM", "notes.md", "a.takm.part"]);
    (dir, f)
}

/// View `k`'s held load gets its markers (a sample, 10 frames) and two frames run.
fn takm_arrive(ctx: &egui::Context, app: &mut TakViewerApp, k: usize) {
    let p = app.views[k].loading.as_ref().expect("a file is being read").0.clone();
    let tx = app.views[k].held.take().expect("a held load (`hold_loads`)");
    tx.send(views::LoadMsg::Markers(Ok((views::sample_data(p.to_str().unwrap(), &["M", "N"]), vec![])))).unwrap();
    frame_with(ctx, app, vec![]);
    frame_with(ctx, app, vec![]);
}

#[test]
fn the_explorer_lists_takm_next_to_tak_opens_it_by_click_and_page_keys_step_over_both() {
    let ctx = egui::Context::default();
    let (_dir_guard, f) = takm_dir("explorer");
    let dir = _dir_guard.to_path_buf();
    let (tak, takm, big) = (f[0].clone(), f[1].clone(), f[2].clone());
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.hold_loads = true;
    frame_with(&ctx, &mut app, vec![]);
    assert!(app.open_workspace(dir.clone()));
    until_listed(&ctx, &mut app);
    // Both kinds as rows with their full names; other endings not listed.
    let explorer = place_of(&app, Pane::Explorer);
    let out = frame_with(&ctx, &mut app, vec![]);
    for name in ["a.tak", "a.takm", "b.TAKM"] {
        assert!(text_rects(&out, name).iter().any(|r| explorer.contains(r.center())), "{name} listed");
    }
    for name in ["notes.md", "a.takm.part"] {
        assert!(text_rects(&out, name).is_empty(), "{name} not listed");
    }
    let names: Vec<&str> = app.workspace.siblings(&tak).unwrap().iter().map(|w| w.name.as_str()).collect();
    assert_eq!(names, vec!["a.tak", "a.takm", "b.TAKM"], "name order");
    // A click on the .takm row opens it in the active view.
    let at = text_in(&ctx, &mut app, "a.takm", explorer);
    click_at(&ctx, &mut app, at);
    assert_eq!(app.views[0].target(), Some(takm.as_path()));
    takm_arrive(&ctx, &mut app, 0);
    assert_eq!(app.views[0].path(), Some(takm.as_path()));
    // PageDown / PageUp step over both kinds in name order, and stop at the ends.
    for (key, want) in [(Key::PageDown, &big), (Key::PageDown, &big), (Key::PageUp, &takm), (Key::PageUp, &tak), (Key::PageUp, &tak)] {
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, key)]);
        if app.views[0].loading.is_some() {
            takm_arrive(&ctx, &mut app, 0);
        }
        assert_eq!(app.views[0].path(), Some(want.as_path()), "{key:?}");
    }
    // The TAK and its .takm are two files; another reference opens in the active view.
    app.open_side(&ctx, takm.clone());
    frame_with(&ctx, &mut app, vec![]);
    takm_arrive(&ctx, &mut app, 1);
    assert_eq!((app.views[0].path(), app.views[1].path()), (Some(tak.as_path()), Some(takm.as_path())));
    app.activate(0);
    app.open(&ctx, takm.clone());
    assert_eq!((app.active, app.open_views()), (0, vec![0, 1]));
    assert_eq!((app.views[0].path(), app.views[1].path()), (Some(takm.as_path()), Some(takm.as_path())));
    assert_eq!(app.views[0].document_id(), app.views[1].document_id());
    assert!(std::sync::Arc::ptr_eq(app.views[0].data.as_ref().unwrap(), app.views[1].data.as_ref().unwrap()));
}

#[test]
fn a_takm_dropped_from_the_desktop_opens_and_its_tak_beside_it() {
    let ctx = egui::Context::default();
    let (_dir_guard, f) = takm_dir("drop");
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.hold_loads = true;
    frame_with(&ctx, &mut app, vec![]);
    let screen = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1600.0, 960.0));
    let dropped = [&f[1], &f[0]].map(|p| egui::DroppedFile { path: Some(p.clone()), ..Default::default() }).to_vec();
    let _ = ctx.run(egui::RawInput { screen_rect: Some(screen), focused: true, dropped_files: dropped, ..Default::default() }, |ctx| app.frame(ctx));
    frame_with(&ctx, &mut app, vec![]);
    assert_eq!(app.open_views(), vec![0, 1]);
    assert_eq!((app.views[0].target(), app.views[1].target()), (Some(f[1].as_path()), Some(f[0].as_path())), "first dropped: the .takm, next to it the .tak");
}

#[test]
fn a_takm_lays_over_its_tak_and_a_tak_over_a_takm() {
    let ctx = egui::Context::default();
    let (_dir_guard, f) = takm_dir("overlay");
    let (tak, takm) = (f[0].clone(), f[1].clone());
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.hold_loads = true;
    frame_with(&ctx, &mut app, vec![]);
    app.open(&ctx, tak.clone());
    frame_with(&ctx, &mut app, vec![]);
    takm_arrive(&ctx, &mut app, 0);
    lay_over(&ctx, &mut app, &takm);
    overlay_arrive(&ctx, &mut app, 0);
    assert_eq!((app.views[0].path(), app.views[0].overlay_path()), (Some(tak.as_path()), Some(takm.as_path())));
    // The other way round: the .takm shown, the TAK laid over it.
    app.open(&ctx, f[2].clone());
    frame_with(&ctx, &mut app, vec![]);
    takm_arrive(&ctx, &mut app, 0);
    lay_over(&ctx, &mut app, &tak);
    overlay_arrive(&ctx, &mut app, 0);
    assert_eq!((app.views[0].path(), app.views[0].overlay_path()), (Some(f[2].as_path()), Some(tak.as_path())));
}

#[test]
fn v2c_12_old_settings_do_not_guess_a_duplicate_or_lose_the_folder() {
    let text = r#"(workspace_roots:["/walk"],file_memory:[(path:"same.takm",frame:3,
        pivot:(0.0,0.0,0.0),yaw:0.0,pitch:0.0,distance:2.0,fov_y:0.7,
        selected:["Heel"],primary:Some("Heel"))])"#;
    let settings: Settings = ron::from_str(text).unwrap();
    assert_eq!(settings.workspace_roots.len(), 1);
    let mut view = View::default();
    view.restore.spot = views::recall(&settings.file_memory, Path::new("same.takm")).cloned();
    view.show(views::sample_data("same.takm", &["Heel", "Heel"]), std::sync::mpsc::channel().1, 1, 1., 0.);
    assert_eq!(view.pb.frame, 3);
    assert!(view.pick_warning && view.primary.is_none() && view.selected.is_empty());
}

#[test]
fn saved_views_and_spots_of_takm_files_come_back() {
    let (_dir_guard, f) = takm_dir("restore");
    let (tak, takm) = (f[0].clone(), f[1].clone());
    let mut layout = dock::default_layout();
    dock::add_view(&mut layout, 1, dock::NOMINAL_AREA);
    let spot = views::Spot {
        path: takm.to_string_lossy().into(),
        frame: 4,
        pivot: [0.0; 3],
        yaw: 0.0,
        pitch: 0.0,
        distance: 2.0,
        fov_y: 0.7,
        camera_mode: Default::default(),
        selected: vec!["M".into()],
        identities: vec![],
        primary: Some("M".into()),
        plate: None,
    };
    let s = Settings {
        layout: Some(layout),
        views: vec![(0, tak.to_string_lossy().into()), (1, takm.to_string_lossy().into())],
        active_view: 1,
        file_memory: vec![spot.clone()],
        ..Settings::default()
    };
    let mut st = FileLike::default();
    eframe::set_value(&mut st, eframe::APP_KEY, &s);
    let app = TakViewerApp::build(&egui::Context::default(), Some(&st), vec![], None, None);
    assert_eq!(app.open_views(), vec![0, 1]);
    assert_eq!((app.views[0].target(), app.views[1].target()), (Some(tak.as_path()), Some(takm.as_path())));
    assert_eq!(app.views[1].restore.spot.as_ref(), Some(&spot), "the .takm goes back to its remembered spot");
    assert!(app.views[0].restore.spot.is_none(), "the TAK has its own spot (none here)");
    assert_eq!(app.active, 1);
}

#[test]
fn the_open_dialog_shows_three_kinds_first_then_each_alone() {
    assert_eq!(OPEN_FILTERS[3].1, &["c3d"][..]);
    assert!(crate::platform::desktop_drop::supported(Path::new("walk.C3D")));
    assert!(!crate::platform::desktop_drop::supported(Path::new("walk.c3d.part")));
    assert_eq!(OPEN_FILTERS[0].1, &["tak", "takm", "c3d"][..]);
    assert_eq!((OPEN_FILTERS[1].1, OPEN_FILTERS[2].1, OPEN_FILTERS[4].1), (&["tak"][..], &["takm"][..], &["*"][..]));
    assert!(OPEN_FILTERS[0].0.contains(".tak") && OPEN_FILTERS[0].0.contains(".takm"), "the kinds are written in the filter name");
}

#[test]
fn settings_with_the_old_loop_option_still_load() {
    // Up to v0.7.0 the settings kept the loop checkbox (gone: playback always loops).
    let text = ron::to_string(&Settings::default()).unwrap();
    let old = text.replacen("speed:", "looping:false,speed:", 1);
    assert!(old.contains("looping:false,speed:"), "{old}");
    let back: Settings = ron::from_str(&old).expect("settings with the loop option still load");
    assert_eq!(back.speed, 1.0);
    assert!(!ron::to_string(&back).unwrap().contains("looping"));
}

#[test]
fn open_beside_fills_four_views_and_a_repeat_opens_in_the_active_view() {
    let ctx = egui::Context::default();
    let mut app = window_app();
    app.hold_loads = true;
    app.open_side(&ctx, missing(0));
    assert_eq!(app.open_views(), vec![0], "the first file goes into the empty view");
    for k in 1..4 {
        app.open_side(&ctx, missing(k));
    }
    assert_eq!(app.open_views(), vec![0, 1, 2, 3]);
    assert_eq!(app.active, 3, "the new view is the active one");
    app.open_side(&ctx, missing(4));
    assert_eq!(app.open_views().len(), MAX_VIEWS);
    assert!(app.notice.as_deref().is_some_and(|n| n.contains("4개까지")));
    app.open(&ctx, missing(1));
    assert_eq!(app.active, 3);
    assert_eq!(app.views[3].waiting_shared_path(), Some(missing(1).as_path()), "a repeat uses the existing read");
    app.open(&ctx, missing(9));
    assert_eq!(app.views[3].target(), Some(missing(9).as_path()), "a click replaces the active view's file");
    app.close_view(3);
    assert_eq!(app.open_views(), vec![0, 1, 2]);
    assert!(app.views[3].target().is_none());
    assert!(app.open_views().contains(&app.active));
}

#[test]
fn replaced_file_is_remembered_and_comes_back_to_its_spot() {
    let ctx = egui::Context::default();
    let mut app = window_app();
    let v = &mut app.views[0];
    v.data = Some(std::sync::Arc::new(views::sample_data("a.tak", &["LKNE", "RKNE"])));
    v.pb = tak_core::playback::Playback::new(0, 9, 100.0);
    v.pb.set_frame(3, 0.0);
    v.select(1, false);
    v.cam.distance = 2.0;
    app.open(&ctx, PathBuf::from("b.tak"));
    let spot = views::recall(&app.settings.file_memory, Path::new("a.tak")).cloned().expect("a.tak remembered");
    assert_eq!((spot.frame, spot.distance), (3, 2.0));
    assert_eq!(spot.selected, vec!["RKNE".to_owned()]);
    app.open(&ctx, PathBuf::from("a.tak"));
    assert_eq!(app.view().restore.spot.as_ref(), Some(&spot), "reading a.tak again goes back there");
    // Saving keeps the views and the active one.
    app.sync_settings();
    assert_eq!(app.settings.views, vec![(0, "a.tak".to_owned())]);
    assert_eq!(app.settings.active_view, 0);
}

#[test]
fn command_line_runs_do_not_use_or_fill_the_memory() {
    let ctx = egui::Context::default();
    let shot = AutoShot { out: PathBuf::from("x.png"), output: Default::default(), frame: None, select: None, plate: None, range: None, working_range: None, reverse_playing: false, menu_capture: false, edit_tools: false, edit_pattern: false, edit_layout: 0, labeling_link: false, comments: false, pick_comment: None, edit_comment: None, comment_types: false, c3d_export: false, type_strip: None, overlays: vec![], hide: vec![], hover: None, scene_view: None, scene_follow: false, stage: 0 };
    let mut app = TakViewerApp::build(&ctx, None, vec![], Some(shot), None);
    app.settings.file_memory = vec![views::Spot {
        path: "a.tak".into(),
        frame: 5,
        pivot: [0.0; 3],
        yaw: 0.0,
        pitch: 0.0,
        distance: 3.0,
        fov_y: 0.7,
        camera_mode: Default::default(),
        selected: vec![],
        identities: vec![],
        primary: None,
        plate: None,
    }];
    app.views[0].data = Some(std::sync::Arc::new(views::sample_data("b.tak", &["X"])));
    app.open(&ctx, PathBuf::from("a.tak"));
    assert!(app.view().restore.spot.is_none());
    assert_eq!(app.settings.file_memory.len(), 1, "b.tak not remembered");
}

#[test]
fn saved_views_open_again_and_missing_files_leave_no_empty_view() {
    let _temp = tak_core::test_support::TempDir::new("tak_viewer_views");
    let dir = _temp.to_path_buf();
    std::fs::create_dir_all(&dir).unwrap();
    let (a, b) = (dir.join("a.takm"), dir.join("b.tak"));
    std::fs::write(&a, b"not a take").unwrap();
    std::fs::write(&b, b"not a take").unwrap();
    let mut layout = dock::default_layout();
    for k in 1..4 {
        dock::add_view(&mut layout, k, dock::NOMINAL_AREA);
    }
    let s = Settings {
        layout: Some(layout),
        views: vec![(0, a.to_string_lossy().into()), (2, dir.join("gone.tak").to_string_lossy().into()), (3, b.to_string_lossy().into())],
        active_view: 2,
        ..Settings::default()
    };
    let mut st = FileLike::default();
    eframe::set_value(&mut st, eframe::APP_KEY, &s);
    let app = TakViewerApp::build(&egui::Context::default(), Some(&st), vec![], None, None);
    assert_eq!(app.open_views(), vec![0, 3], "views 1 (empty) and 2 (file gone) are not made");
    assert_eq!(app.views[0].target(), Some(a.as_path()));
    assert_eq!(app.views[3].target(), Some(b.as_path()));
    assert_eq!(app.active, 0, "the active view's file was gone");
}

#[test]
fn settings_with_layout_round_trip() {
    let mut s = Settings { workspace_roots: vec!["a".into()], ..Settings::default() };
    s.workspace_names.insert("a".into(), "보행 10명".into());
    s.layout = Some(dock::default_layout());
    let text = ron::to_string(&s).unwrap();
    let back: Settings = ron::from_str(&text).unwrap();
    assert_eq!(back.workspace_roots, s.workspace_roots);
    assert_eq!(back.workspace_names, s.workspace_names);
    assert_eq!(ron::to_string(&back).unwrap(), text);
}

#[test]
fn a_file_that_must_be_read_whole_says_so() {
    let ctx = egui::Context::default();
    let dir = tak_core::test_support::TempDir::new("read_whole");
    let warning = "장치를 확실히 나누지 못해 아날로그를 모두 읽어요: 파일 구조를 안전하게 나누어 읽을 수 없어요";
    for (name, bytes, whole) in [("whole.tak", tak_core::sample_tak::sample_tak_with_devices(), true),
        ("parts.tak", tak_core::sample_tak::sample_tak(), false)] {
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
        app.open_in(&ctx, 0, path.clone());
        close_wait_until(&ctx, &mut app, |app| app.views[0].path() == Some(&path) && !app.views[0].busy());
        let warnings = &app.views[0].data.as_ref().unwrap().take.warnings;
        assert_eq!(warnings.iter().any(|text| text == warning), whole, "{name}: {warnings:?}");
    }
}
