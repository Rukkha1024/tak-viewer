use crate::app::*;
use super::support::*;
use super::graph_selection::graph_selection_fill_rects;

#[test]
fn playback_working_range_handle_drag_sorts_and_clamps_as_one_action() {
    let ctx = egui::Context::default();
    let mut app = one_view(&ctx);
    app.views[0].pb.set_working_range(2, 6, 0.0);
    app.views[0].pb.set_frame(9, 0.0);
    app.views[0].set_range(1, 4);
    app.quiet();
    frame_with(&ctx, &mut app, vec![]);
    let bar = Bar::of(&app, 0);
    let handle = |frame| bar.band(frame) + egui::vec2(0.0, playback::BAND_H / 2.0 + 4.5);

    drag(&ctx, &mut app, handle(2.0), handle(12.0));
    assert_eq!(app.views[0].pb.working_range(), (6, 9));
    assert_eq!(app.views[0].range, Some((1, 4)));
    assert_eq!(app.views[0].pb.frame, 9);
    assert_eq!(app.history.actions, ["PlaybackControls"]);

    drag(&ctx, &mut app, handle(9.0), handle(-3.0));
    assert_eq!(app.views[0].pb.working_range(), (0, 6));
}

#[test]
fn playback_brackets_swap_bounds_without_changing_the_edit_range_or_frame() {
    let ctx = egui::Context::default();
    let mut app = one_view(&ctx);
    app.views[0].pb.set_working_range(2, 6, 0.0);
    app.views[0].set_range(1, 4);
    app.views[0].pb.set_frame(9, 0.0);
    app.quiet();

    key_down(&ctx, &mut app, Key::OpenBracket);
    assert_eq!(app.views[0].pb.working_range(), (6, 9));
    key_down(&ctx, &mut app, Key::OpenBracket);
    assert_eq!(app.views[0].pb.working_range(), (6, 9), "ignore OS repeats");
    key_up(&ctx, &mut app, Key::OpenBracket);
    app.views[0].pb.set_frame(0, 0.0);
    app.quiet();
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::CloseBracket)]);
    assert_eq!(app.views[0].pb.working_range(), (0, 6));
    assert_eq!(app.views[0].pb.frame, 0);
    assert_eq!(app.views[0].range, Some((1, 4)));
    assert_eq!(app.history.actions, ["PlaybackControls", "PlaybackControls"]);
}

#[test]
fn playback_brackets_make_one_action_per_press_in_the_same_ui_frame() {
    let ctx = egui::Context::default();
    let mut app = one_view(&ctx);
    app.views[0].pb.set_working_range(2, 8, 0.0);
    app.views[0].pb.set_frame(6, 0.0);
    app.quiet();
    run_frame(
        &ctx,
        &mut app,
        &[(Modifiers::NONE, Key::OpenBracket), (Modifiers::NONE, Key::CloseBracket)],
    );
    assert_eq!(app.views[0].pb.working_range(), (6, 6));
    assert_eq!(app.history.actions, ["PlaybackControls", "PlaybackControls"]);
}

#[test]
fn playback_working_range_reset_keys_are_exact_and_follow_input_priority() {
    let ctx = egui::Context::default();
    let mut app = one_view(&ctx);
    let shift = Modifiers {
        shift: true,
        ..Modifiers::NONE
    };
    app.views[0].pb.set_working_range(2, 8, 0.0);
    app.views[0].pb.set_frame(3, 0.0);
    app.quiet();

    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::V)]);
    assert_eq!(app.views[0].range, Some((3, 3)));
    assert_eq!(app.views[0].pb.working_range(), (2, 8));
    run_frame(
        &ctx,
        &mut app,
        &[(
            Modifiers {
                shift: true,
                ..ctrl()
            },
            Key::OpenBracket,
        )],
    );
    assert_eq!(app.views[0].pb.working_range(), (2, 8));
    key_down(&ctx, &mut app, Key::M);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::OpenBracket)]);
    run_frame(&ctx, &mut app, &[(shift, Key::OpenBracket)]);
    assert_eq!(app.views[0].pb.working_range(), (2, 8));
    key_up(&ctx, &mut app, Key::M);

    for key in [Key::OpenBracket, Key::CloseBracket] {
        run_frame(&ctx, &mut app, &[(shift, key)]);
        assert_eq!(app.views[0].pb.working_range(), (0, 9));
        assert_eq!(app.views[0].range, Some((3, 3)));
        app.views[0].pb.set_working_range(2, 8, 0.0);
        app.quiet();
    }
}

#[test]
fn playback_working_range_controls_commit_and_cancel() {
    let ctx = egui::Context::default();
    let mut app = one_view(&ctx);
    app.views[0].pb.set_working_range(2, 5, 0.0);
    app.views[0].set_range(1, 3);
    app.quiet();
    let find = |app: &mut TakViewerApp, text: &str| {
        let screen = app.views[0].scene_rect;
        let out = frame_with(&ctx, app, vec![]);
        text_rects(&out, text)
            .into_iter()
            .find(|r| {
                r.center().y > screen.bottom() + playback::TRANSPORT_TOP
                    && screen.left() < r.center().x
                    && r.center().x < screen.right()
            })
            .unwrap()
            .center()
    };
    let type_start = |app: &mut TakViewerApp, text: &str| {
        let value = app.views[0].pb.working_range().0.to_string();
        let start = find(app, &value);
        click_at(&ctx, app, start);
        assert!(app.typing(&ctx));
        frame_with(&ctx, app, vec![egui::Event::Text(text.into())]);
    };

    type_start(&mut app, "8");
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Enter)]);
    assert_eq!(app.views[0].pb.working_range(), (2, 5));
    assert!(takm_note(&app).contains("재생 구간의 시작은 끝보다 뒤에 올 수 없어요."));
    assert!(app.history.actions.is_empty());

    type_start(&mut app, "4");
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    assert_eq!(app.views[0].pb.working_range(), (2, 5));
    assert_eq!(app.views[0].range, Some((1, 3)));

    type_start(&mut app, "4");
    run_frame(
        &ctx,
        &mut app,
        &[(
            Modifiers {
                shift: true,
                ..Modifiers::NONE
            },
            Key::CloseBracket,
        )],
    );
    assert_eq!(app.views[0].pb.working_range(), (2, 5));
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Enter)]);
    assert_eq!(app.views[0].pb.working_range(), (4, 5));

    type_start(&mut app, "3");
    let blank = app.views[0].scene_rect.center();
    click_at(&ctx, &mut app, blank);
    assert_eq!(
        app.views[0].pb.working_range(),
        (3, 5),
        "outside click commits"
    );

    let reverse = find(&mut app, "Reverse");
    click_at(&ctx, &mut app, reverse);
    assert!(app.views[0].pb.reverse());

    let reset = find(&mut app, "Reset");
    click_at(&ctx, &mut app, reset);
    assert_eq!(app.views[0].pb.working_range(), (0, 9));
    assert!(app.views[0].pb.reverse());
}

#[test]
fn playback_working_range_is_shared_by_overlay_and_reset_on_new_file() {
    let ctx = egui::Context::default();
    let dir = comment_dir("working_range_overlay");
    for name in ["a.takm", "b.takm"] {
        working_range_takm(&dir.join(name));
    }
    let (mut app, files) = overlay_app(&ctx, &dir, &["a.takm", "b.takm"]);
    app.views[0].pb.set_working_range(3, 5, 0.0);
    app.views[0].pb.set_reverse(true, 0.0);
    lay_over(&ctx, &mut app, &files[1]);
    overlay_arrive(&ctx, &mut app, 0);
    assert_eq!(app.views[0].pb.working_range(), (3, 5));
    let pb = &mut app.views[0].pb;
    pb.set_frame(3, 0.0);
    pb.play(0.0);
    assert_eq!(app.views[0].overlay_frame(), Some(5));
    app.views[0].pb.tick(0.025);
    assert_eq!(app.views[0].overlay_frame(), Some(3));
    app.views[0].pb.tick(0.035);
    assert_eq!(app.views[0].overlay_frame(), Some(5));

    let (_, rx) = std::sync::mpsc::channel();
    app.views[0].show(views::sample_data("new.takm", &["M"]), rx, 55, 1.0, 0.0);
    assert_eq!(app.views[0].pb.working_range(), (0, 9));
    assert!(!app.views[0].pb.reverse());
}

fn working_range_takm(path: &Path) -> Vec<u8> {
    let mut bytes = Vec::new();
    tak_core::takm::write(
        &mut bytes,
        &tak_core::sample_tak::sample_tak(),
        "sample.tak",
        "test",
    )
    .unwrap();
    std::fs::write(path, &bytes).unwrap();
    bytes
}

#[test]
fn playback_working_range_held_comment_closes_at_reverse_boundary_and_reopens() {
    let ctx = egui::Context::default();
    let dir = comment_dir("working_range_hold");
    let file = dir.join("a.takm");
    let original = working_range_takm(&file);
    let mut app = comment_app(&ctx, &dir, false);
    app.views[0].pb.set_working_range(2, 7, 0.0);
    app.views[0].pb.set_reverse(true, 0.0);
    app.views[0].pb.set_frame(4, 0.0);
    app.views[0].select(0, false);
    key_down(&ctx, &mut app, Key::M);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Space)]);
    for _ in 0..20 {
        if app.hold.is_none() {
            break;
        }
        frame_with(&ctx, &mut app, vec![]);
    }
    key_up(&ctx, &mut app, Key::M);
    assert_eq!(spans(&app), [(1, 2, 4)]);
    assert!(app.views[0].pb.playing);
    until_saved(&ctx, &mut app);
    let saved = std::fs::read(&file).unwrap();
    assert_eq!(&saved[..original.len()], original.as_slice());
    drop(app);
    let reopened = comment_app(&egui::Context::default(), &dir, true);
    assert_eq!(spans(&reopened), [(1, 2, 4)]);
    assert_eq!(reopened.views[0].pb.working_range(), (0, 9));
    assert!(!reopened.views[0].pb.reverse());
}

#[test]
fn playback_working_range_screenshot_options_keep_edit_selection_separate() {
    let args = [
        "--screenshot",
        "out.png",
        "--working-range",
        "800-200",
        "--range",
        "400-500",
        "--reverse-playing",
        "sample.takm",
    ]
    .map(str::to_owned);
    let (auto, files) = shot::parse(&args);
    let auto = auto.unwrap();
    assert_eq!(auto.range, Some((400, 500)));
    assert_eq!(auto.working_range, Some((800, 200)));
    assert!(auto.reverse_playing);
    assert_eq!(files, ["sample.takm"]);
}

#[test]
fn tracks_can_seek_and_set_edit_range_outside_the_working_range() {
    let ctx = egui::Context::default();
    let mut app = one_view(&ctx);
    app.set_graph_float(false);
    set_graph(&mut app, graph::tracks::Layout::Tracks);
    app.views[0].data.as_ref().unwrap().prepare_marker_order();
    app.views[0].pb.set_working_range(2, 5, 0.0);
    app.views[0].pb.set_frame(3, 0.0);
    app.quiet();
    for _ in 0..3 {
        frame_with(&ctx, &mut app, vec![]);
    }
    let out = frame_with(&ctx, &mut app, vec![]);
    let green = egui::Color32::from_rgb(0x48, 0xb4, 0x67);
    let row = graph_selection_fill_rects(&out, green)[0];
    let body = graph_selection_fill_rects(&out, theme::GRAPH_BG)
        .into_iter()
        .find(|rect| rect.contains(row.center()))
        .unwrap();
    let band = graph_selection_fill_rects(&out, theme::BAND_BG)
        .into_iter()
        .find(|rect| (rect.left() - row.left()).abs() < 1.0 && rect.top() > body.bottom())
        .unwrap();
    let x = |frame: f32| band.left() + band.width() * (frame + 0.5) / 10.0;

    drag(&ctx, &mut app, egui::pos2(x(7.0), band.center().y), egui::pos2(x(9.0), band.center().y));
    click_at(&ctx, &mut app, egui::pos2(x(8.0), band.top() - graph::NAV_H / 2.0));
    let view = &app.views[0];
    assert_eq!(view.range, Some((7, 9)));
    assert_eq!(view.pb.frame, 8);
    assert_eq!(view.pb.working_range(), (2, 5));
}

#[test]
fn wide_deck_keeps_working_bounds_on_the_transport_row() {
    let ctx = egui::Context::default();
    let mut app = one_view(&ctx);
    app.views[0].pb = tak_core::playback::Playback::new(0, 12_901, 100.0);
    app.views[0].pb.set_frame(2_600, 0.0);
    app.views[0].pb.set_working_range(1_800, 3_400, 0.0);
    let out = frame_with(&ctx, &mut app, vec![]);
    let bounds = text_rects(&out, "Working Range")[0];
    let reverse = text_rects(&out, "Reverse")[0];
    assert!((bounds.center().y - reverse.center().y).abs() < 3.0);
    assert!(bounds.left() > reverse.right());
    let reset = text_rects(&out, "Reset")[0];
    let comment = text_rects(&out, "Comment")[0];
    assert!(reset.right() < comment.left(), "reset {reset:?}, Comment {comment:?}");
    assert!(comment.right() < app.views[0].scene_rect.right());
    click_at(&ctx, &mut app, reset.center());
    assert_eq!(app.views[0].pb.working_range(), (0, 12_901));
}

// ───────────── F over the playback bar sets the green working range ─────────────

fn f_bar_setup(ctx: &egui::Context, working: (i64, i64)) -> TakViewerApp {
    let mut app = one_view(ctx);
    app.views[0].pb.set_working_range(working.0, working.1, 0.0);
    app.quiet();
    app
}

fn bar_pointer(ctx: &egui::Context, app: &mut TakViewerApp, at: egui::Pos2) {
    frame_with(ctx, app, vec![egui::Event::PointerMoved(at)]);
}

#[test]
fn f_after_band_drag_sets_the_working_range_to_the_yellow_range() {
    let ctx = egui::Context::default();
    let mut app = f_bar_setup(&ctx, (0, 9));
    app.views[0].pb.set_frame(8, 0.0);
    app.views[0].select(0, false);
    app.quiet();
    let bar = Bar::of(&app, 0);
    drag(&ctx, &mut app, bar.band(2.0), bar.band(6.0));
    assert_eq!(app.views[0].range, Some((2, 6)));
    let camera = app.views[0].cam;
    let zoom = app.views[0].graph.zoom_scales();
    let extent = graph::tracks::zoom_extent(&ctx, app.views[0].file_id);
    let actions = app.history.actions.len();
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::F)]);
    let view = &app.views[0];
    assert_eq!(view.pb.working_range(), (2, 6), "F after a band drag limits playback to the yellow range");
    assert_eq!(view.range, Some((2, 6)), "yellow range stays");
    assert_eq!(view.pb.frame, 8, "frame stays");
    assert_eq!(view.cam, camera, "camera stays");
    assert_eq!(view.graph.zoom_scales(), zoom, "value zoom stays");
    assert_eq!(graph::tracks::zoom_extent(&ctx, view.file_id), extent, "graph extent stays");
    assert!(view.selected.contains(&0), "marker selection stays");
    assert_eq!(app.history.actions[actions..], ["PlaybackControls"]);
}

#[test]
fn f_after_band_drag_works_with_pointer_over_the_3d_view_and_keeps_camera() {
    let ctx = egui::Context::default();
    let mut app = f_bar_setup(&ctx, (0, 9));
    app.views[0].select(0, false);
    app.quiet();
    let bar = Bar::of(&app, 0);
    drag(&ctx, &mut app, bar.band(2.0), bar.band(6.0));
    let at = app.views[0].scene_rect.left_center() + egui::vec2(20.0, 0.0);
    bar_pointer(&ctx, &mut app, at);
    let camera = app.views[0].cam;
    let zoom = app.views[0].graph.zoom_scales();
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::F)]);
    assert_eq!(app.views[0].pb.working_range(), (2, 6), "last click in the band wins over the pointer");
    assert_eq!(app.views[0].cam, camera, "the 3D camera stays");
    assert_eq!(app.views[0].graph.zoom_scales(), zoom);
    assert_eq!(app.views[0].range, Some((2, 6)));
}

#[test]
fn f_over_the_playback_bar_uses_the_range_from_v_and_b() {
    let ctx = egui::Context::default();
    let mut app = f_bar_setup(&ctx, (0, 9));
    app.views[0].pb.set_frame(2, 0.0);
    app.quiet();
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::V)]);
    app.views[0].pb.set_frame(6, 0.0);
    app.quiet();
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::B)]);
    assert_eq!(app.views[0].range, Some((2, 6)));
    let bar = Bar::of(&app, 0);
    bar_pointer(&ctx, &mut app, bar.seek(5.0));
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::F)]);
    assert_eq!(app.views[0].pb.working_range(), (2, 6), "pointer over the bar uses the yellow range");
    assert_eq!(app.views[0].range, Some((2, 6)));
    assert_eq!(app.views[0].pb.frame, 6);
}

#[test]
fn shift_f_over_the_playback_bar_sets_the_whole_file() {
    for yellow in [Some((2, 6)), None] {
        let ctx = egui::Context::default();
        let mut app = f_bar_setup(&ctx, (3, 5));
        app.views[0].range = yellow;
        app.views[0].pb.set_frame(8, 0.0);
        app.quiet();
        let camera = app.views[0].cam;
        let bar = Bar::of(&app, 0);
        bar_pointer(&ctx, &mut app, bar.seek(4.0));
        run_frame(&ctx, &mut app, &[(Modifiers::SHIFT, Key::F)]);
        let view = &app.views[0];
        assert_eq!(view.pb.working_range(), (0, 9), "yellow {yellow:?}");
        assert_eq!(view.range, yellow);
        assert_eq!(view.pb.frame, 8);
        assert_eq!(view.cam, camera, "Shift+F over the bar fits no camera");
        assert_eq!(app.history.actions.last().map(String::as_str), Some("PlaybackControls"));
    }
}

#[test]
fn f_over_the_playback_bar_without_a_yellow_range_does_nothing() {
    let ctx = egui::Context::default();
    let mut app = f_bar_setup(&ctx, (3, 5));
    let dir = comment_dir("f_bar_no_range");
    app.start_test_action_log(&ctx, dir.join("record"));
    frame_with(&ctx, &mut app, vec![]);
    let bar = Bar::of(&app, 0);
    bar_pointer(&ctx, &mut app, bar.seek(4.0));
    let actions = app.history.actions.len();
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::F)]);
    assert_eq!(app.views[0].pb.working_range(), (3, 5));
    assert_eq!(app.views[0].range, None);
    assert_eq!(app.history.actions.len(), actions, "no action without a range");
    let path = app.finish_action_log().unwrap().unwrap();
    let rows: Vec<serde_json::Value> = std::fs::read_to_string(path).unwrap()
        .lines().map(|line| serde_json::from_str(line).unwrap()).collect();
    assert!(rows.iter().all(|r| r["kind"] != "playback_controls" && r["source"]["shortcut"] != "F"),
        "no working range row and no F row: {rows:?}");
}

#[test]
fn f_after_a_click_in_the_3d_view_keeps_the_range_and_fits_the_camera() {
    let ctx = egui::Context::default();
    let mut app = f_bar_setup(&ctx, (2, 5));
    let bar = Bar::of(&app, 0);
    drag(&ctx, &mut app, bar.band(2.0), bar.band(6.0));
    let at = marker_on_screen(&app, 0);
    click_at(&ctx, &mut app, at);
    assert_eq!(key_focus::target(&ctx), key_focus::Target::Scene(0));
    app.views[0].cam.pivot = v3(9.0, 9.0, 9.0);
    app.views[0].cam.distance *= 2.0;
    app.quiet();
    let camera = app.views[0].cam;
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::F)]);
    assert_ne!(app.views[0].cam, camera, "F over 3D fits the selection as today");
    assert_eq!(app.views[0].range, Some((2, 6)), "yellow range stays");
    assert_eq!(app.views[0].pb.working_range(), (2, 5), "working range stays");
}

#[test]
fn f_over_the_3d_view_after_a_timeline_click_fits_the_camera_as_before() {
    let ctx = egui::Context::default();
    let mut app = f_bar_setup(&ctx, (2, 5));
    app.views[0].select(0, false);
    app.views[0].range = Some((3, 4));
    app.views[0].cam.pivot = v3(9.0, 9.0, 9.0);
    app.views[0].cam.distance *= 2.0;
    app.quiet();
    let bar = Bar::of(&app, 0);
    click_at(&ctx, &mut app, bar.seek(4.0));
    assert_eq!(app.views[0].pb.frame, 4);
    let at = app.views[0].scene_rect.left_center() + egui::vec2(20.0, 0.0);
    bar_pointer(&ctx, &mut app, at);
    let camera = app.views[0].cam;
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::F)]);
    assert_ne!(app.views[0].cam, camera, "F over 3D fits the selection as today");
    assert_eq!(app.views[0].pb.working_range(), (2, 5));
    assert_eq!(app.views[0].range, Some((3, 4)));
    let camera = app.views[0].cam;
    run_frame(&ctx, &mut app, &[(Modifiers::SHIFT, Key::F)]);
    frame_with(&ctx, &mut app, vec![]);
    frame_with(&ctx, &mut app, vec![]);
    assert_ne!(app.views[0].cam, camera, "Shift+F over 3D fits all as today");
    assert_eq!(app.views[0].pb.working_range(), (2, 5), "working range stays");
    assert_eq!(app.views[0].range, Some((3, 4)));
}

#[test]
fn playback_after_f_over_the_band_stays_inside_forward_and_reverse() {
    let ctx = egui::Context::default();
    let mut app = f_bar_setup(&ctx, (0, 9));
    let bar = Bar::of(&app, 0);
    drag(&ctx, &mut app, bar.band(2.0), bar.band(6.0));
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::F)]);
    assert_eq!(app.views[0].pb.working_range(), (2, 6));
    app.views[0].pb.rate = 50.0;

    app.views[0].pb.set_frame(2, 0.0);
    app.quiet();
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Space)]);
    assert!(app.views[0].pb.playing);
    let mut seen = Vec::new();
    for _ in 0..30 {
        frame_with(&ctx, &mut app, vec![]);
        seen.push(app.views[0].pb.frame);
    }
    assert!(seen.iter().all(|f| (2..=6).contains(f)), "forward stayed inside: {seen:?}");
    assert!(seen.contains(&6) && seen.contains(&2), "forward looped inside: {seen:?}");

    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Space)]);
    assert!(!app.views[0].pb.playing);
    app.views[0].pb.set_reverse(true, 0.0);
    app.views[0].pb.set_frame(6, 0.0);
    app.quiet();
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Space)]);
    assert!(app.views[0].pb.playing);
    let mut seen = Vec::new();
    for _ in 0..30 {
        frame_with(&ctx, &mut app, vec![]);
        seen.push(app.views[0].pb.frame);
    }
    assert!(seen.iter().all(|f| (2..=6).contains(f)), "reverse stayed inside: {seen:?}");
    assert!(seen.contains(&2) && seen.contains(&6), "reverse looped inside: {seen:?}");
}

#[test]
fn f_over_the_band_undo_and_redo_match_the_bracket_keys() {
    let ctx = egui::Context::default();
    let mut app = f_bar_setup(&ctx, (0, 9));
    let bar = Bar::of(&app, 0);
    drag(&ctx, &mut app, bar.band(2.0), bar.band(6.0));
    let before = app.history.actions.len();
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::F)]);
    assert_eq!(app.views[0].pb.working_range(), (2, 6));
    assert_eq!(app.history.actions[before..], ["PlaybackControls"], "one recorded action like the bracket keys");
    let before_steps = steps(&app, 0);
    undo_key(&ctx, &mut app);
    assert_eq!(app.views[0].pb.working_range(), (2, 6), "working range is a view action, like the bracket keys");
    assert_eq!(app.views[0].range, Some((2, 6)));
    redo_key(&ctx, &mut app);
    assert_eq!(app.views[0].pb.working_range(), (2, 6));
    assert_eq!(app.views[0].range, Some((2, 6)));
    assert_eq!(steps(&app, 0), before_steps);
}

#[test]
fn f_over_the_band_logs_the_f_key() {
    let ctx = egui::Context::default();
    let mut app = f_bar_setup(&ctx, (0, 9));
    let dir = comment_dir("f_bar_log");
    app.start_test_action_log(&ctx, dir.join("record"));
    frame_with(&ctx, &mut app, vec![]);
    let bar = Bar::of(&app, 0);
    drag(&ctx, &mut app, bar.band(2.0), bar.band(6.0));
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::F)]);
    assert_eq!(app.views[0].pb.working_range(), (2, 6));
    let path = app.finish_action_log().unwrap().unwrap();
    let rows: Vec<serde_json::Value> = std::fs::read_to_string(path).unwrap()
        .lines().map(|line| serde_json::from_str(line).unwrap()).collect();
    let row = rows.iter().find(|r| r["kind"] == "playback_controls").expect("working range row");
    assert_eq!(row["source"]["shortcut"], "F");
    assert_eq!(row["source"]["by"], "keyboard");
    assert_eq!(row["source"]["via"], "shortcut");
}

#[test]
fn f_over_one_playback_bar_changes_only_that_view() {
    let ctx = egui::Context::default();
    let mut app = two_views(&ctx);
    app.views[0].range = Some((0, 1));
    app.views[1].range = Some((4, 6));
    app.views[0].pb.set_working_range(0, 9, 0.0);
    app.views[1].pb.set_working_range(0, 9, 0.0);
    app.quiet();
    let at = Bar::of(&app, 1).seek(5.0);
    bar_pointer(&ctx, &mut app, at);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::F)]);
    assert_eq!(app.views[1].pb.working_range(), (4, 6));
    assert_eq!(app.views[0].pb.working_range(), (0, 9), "the other view stays");
    let bar = Bar::of(&app, 0);
    drag(&ctx, &mut app, bar.band(1.0), bar.band(2.0));
    assert_eq!(app.views[0].range, Some((1, 2)));
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::F)]);
    assert_eq!(app.views[0].pb.working_range(), (1, 2));
    assert_eq!(app.views[1].pb.working_range(), (4, 6), "the other view stays");
}

#[test]
fn delete_and_escape_after_a_band_drag_keep_their_old_behaviour() {
    let ctx = egui::Context::default();
    let mut app = one_view(&ctx);
    app.views[0].select(0, false);
    app.quiet();
    let bar = Bar::of(&app, 0);
    drag(&ctx, &mut app, bar.band(2.0), bar.band(6.0));
    assert_eq!(key_focus::target(&ctx), key_focus::Target::PlaybackBand(0));
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Delete)]);
    assert!(app.marker_job_running(0), "Delete after a band drag still removes selected samples");

    let ctx = egui::Context::default();
    let mut app = one_view(&ctx);
    app.views[0].select(0, false);
    app.quiet();
    let bar = Bar::of(&app, 0);
    drag(&ctx, &mut app, bar.band(2.0), bar.band(6.0));
    assert_eq!(app.views[0].range, Some((2, 6)));
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    assert_eq!(app.views[0].range, None, "Esc clears the yellow range first");
    assert!(app.views[0].selected.contains(&0), "marker selection stays");
}
