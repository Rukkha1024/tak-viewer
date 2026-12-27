use crate::app::*;
use super::support::*;

#[test]
fn action_log_records_headless_camera_playback_seeks_held_key_and_search() {
    use serde_json::Value;
    let ctx = egui::Context::default();
    let temp = tak_core::test_support::TempDir::new("action_log_headless");
    let mut app = one_view(&ctx);
    app.workspace.add_root(temp.as_ref().to_path_buf());
    app.explorer.set_folds(&mut app.workspace, Default::default(), false);
    app.start_test_action_log(&ctx, temp.join("record"));
    frame_with(&ctx, &mut app, vec![]);
    let camera_before = app.view().cam;
    let from = app.view().scene_rect.center();
    drag_with(&ctx, &mut app, from, from + egui::vec2(75.0, 30.0), egui::PointerButton::Secondary);
    assert_ne!(app.view().cam, camera_before);

    // Leave playback running long enough to move the controls without clock drift.
    app.view_mut().pb.rate = 0.5;
    key_down(&ctx, &mut app, Key::Space);
    key_up(&ctx, &mut app, Key::Space);
    assert!(app.view().pb.playing);
    let bar = Bar::of(&app, 0);
    click_at(&ctx, &mut app, bar.seek(4.0));
    assert_eq!(app.view().pb.frame, 4);
    drag(&ctx, &mut app, bar.seek(1.0), bar.seek(5.0));
    assert_eq!(app.view().pb.frame, 5);
    let field = ctx.read_response(playback::frame_box_id(0).with("hot")).unwrap().rect;
    click_at(&ctx, &mut app, field.center());
    frame_with(&ctx, &mut app, vec![egui::Event::Text("3".into())]);
    key_down(&ctx, &mut app, Key::Enter);
    key_up(&ctx, &mut app, Key::Enter);
    assert_eq!(app.view().pb.frame, 3);
    assert!(app.view().pb.playing);

    key_down(&ctx, &mut app, Key::ArrowRight);
    let playback_end = app.view().pb.frame;
    assert_eq!(playback_end, 4);
    assert!(!app.view().pb.playing);
    for _ in 0..3 {
        let mut repeat = key_event(Key::ArrowRight, true, Modifiers::NONE);
        if let egui::Event::Key { repeat, .. } = &mut repeat { *repeat = true; }
        frame_with(&ctx, &mut app, vec![repeat]);
    }
    key_up(&ctx, &mut app, Key::ArrowRight);
    assert_eq!(app.view().pb.frame, 7);

    // Playback ticks that end a non-looping run update only the playback pair.
    app.view_mut().pb.rate = 100.0;
    app.view_mut().pb.looping = false;
    key_down(&ctx, &mut app, Key::Space);
    key_up(&ctx, &mut app, Key::Space);
    for _ in 0..8 { frame_with(&ctx, &mut app, vec![]); }
    assert_eq!(app.view().pb.frame, 9);
    assert!(!app.view().pb.playing);

    let ui = frame_with(&ctx, &mut app, vec![]);
    let find = text_rects(&ui, "Find Files")[0].center();
    click_at(&ctx, &mut app, find);
    frame_with(&ctx, &mut app, vec![egui::Event::Paste("committed marker search".into())]);
    key_down(&ctx, &mut app, Key::Enter);
    key_up(&ctx, &mut app, Key::Enter);
    assert_eq!(app.explorer.filter, "committed marker search");
    app.view_mut().select(0, false);
    frame_with(&ctx, &mut app, vec![]);
    dock::hide(&mut app.dock, Pane::Explorer);
    frame_with(&ctx, &mut app, vec![]);
    let path = app.finish_action_log().unwrap().unwrap();
    super::shortcut_routes::check_reader(&path);
    let lines: Vec<Value> = std::fs::read_to_string(path).unwrap().lines()
        .map(|line| serde_json::from_str(line).unwrap()).collect();
    let of_kind = |kind: &str| lines.iter().filter(|line| line["kind"] == kind).collect::<Vec<_>>();
    let pair = |start: &str, end: &str| {
        let (a, b) = (of_kind(start), of_kind(end));
        assert_eq!(a.len(), 1, "{start}: {lines:?}");
        assert_eq!(b.len(), 1, "{end}: {lines:?}");
        assert_eq!(a[0]["details"]["gesture"], b[0]["details"]["gesture"]);
        assert_ne!(b[0]["details"]["before"], b[0]["details"]["after"]);
        b[0]
    };
    let camera = pair("camera_start", "camera_end");
    assert_eq!(camera["source"]["by"], "mouse");
    assert_eq!(camera["source"]["via"], "scene");
    for (kind, by, via) in [
        ("playback_start", "keyboard", "shortcut"),
        ("step_start", "keyboard", "shortcut"),
        ("scrub_start", "mouse", "timeline"),
        ("scrub_end", "mouse", "timeline"),
    ] {
        let rows = of_kind(kind);
        assert!(!rows.is_empty());
        for row in rows {
            assert_eq!(row["source"]["by"], by, "{row}");
            assert_eq!(row["source"]["via"], via, "{row}");
        }
    }
    assert_eq!(of_kind("playback_stop")[0]["source"]["actor"], "program");
    assert_eq!(pair("scrub_start", "scrub_end")["details"]["after"], 5);
    let step = pair("step_start", "step_end");
    assert_eq!(step["details"]["key"], "Right");
    assert_eq!(step["details"]["before"], 3);
    assert_eq!(step["details"]["after"], 7);
    assert_eq!(of_kind("playback_start").len(), 2);
    assert_eq!(of_kind("playback_end").iter().map(|l| l["details"]["after"].as_i64().unwrap()).collect::<Vec<_>>(),
        [playback_end, 9]);
    let frames = of_kind("frame");
    assert_eq!(frames.len(), 2, "{frames:?}");
    assert_eq!(frames[0]["details"]["context"]["control"], "Timeline");
    assert_eq!(frames[0]["details"]["after"], 4);
    assert_eq!(frames[1]["details"]["context"]["control"], "Frame field");
    assert_eq!(frames[1]["details"]["after"], 3);
    assert_eq!(frames[0]["source"]["by"], "mouse");
    assert_eq!(frames[1]["source"]["by"], "keyboard");
    assert_eq!(frames[1]["source"]["via"], "text_field");
    assert_eq!(of_kind("search")[0]["details"]["data"]["query"], "committed marker search");
    let selection = of_kind("selection");
    assert!(selection.iter().any(|l| l["text"].as_str().unwrap().contains("markers M (1)")));
    let layouts = of_kind("panel_layout");
    let closed = layouts.iter().find(|l| l["text"].as_str().unwrap().contains("Closed EXPLORER")).unwrap();
    let changed = &closed["details"]["data"]["parts"][0]["data"];
    assert_ne!(changed["before"], changed["after"]);
}

#[test]
fn action_log_deferred_fit_keeps_request_during_unrelated_step_and_reports_wrap() {
    use crate::model::action_source::{ActionSource, By, Via};
    let ctx = egui::Context::default();
    let mut app = one_view(&ctx);
    let temp = tak_core::test_support::TempDir::new("deferred_fit");
    app.start_test_action_log(&ctx, temp.join("actions"));
    app.with_source(ActionSource::user(By::Mouse, Some(Via::Menu)), |app| app.fit_all());
    key_down(&ctx, &mut app, Key::ArrowRight);
    key_up(&ctx, &mut app, Key::ArrowRight);
    let now = ctx.input(|input| input.time);
    let pb = &mut app.views[0].pb;
    pb.rate = 1200.;
    pb.looping = true;
    pb.play(now);
    frame_with(&ctx, &mut app, vec![]);
    let log = std::fs::read_to_string(app.finish_action_log().unwrap().unwrap()).unwrap();
    let rows: Vec<serde_json::Value> = log.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
    let row = |kind: &str| rows.iter().find(|line| line["kind"] == kind).unwrap_or_else(|| panic!("missing {kind} in {log}"));
    assert_eq!(row("fit_view")["source"]["cause"], row("fit_request")["seq"]);
    assert_eq!(row("fit_view")["source"]["via"], "menu");
    assert_eq!(row("fit_view")["source"]["by"], "mouse");
    assert_eq!(row("step_start")["source"]["by"], "keyboard");
    assert_eq!(row("playback_wrap")["source"]["actor"], "program");
}

#[test]
fn a_drag_in_the_band_strip_picks_a_range_and_leaves_the_frame() {
    let ctx = egui::Context::default();
    let mut app = one_view(&ctx);
    app.views[0].pb.set_frame(5, 0.0);
    let bar = Bar::of(&app, 0);
    drag(&ctx, &mut app, bar.band(2.0), bar.band(7.0));
    assert_eq!(app.views[0].range, Some((2, 7)), "from the frame under the press to the frame under the pointer");
    assert_eq!(app.views[0].pb.frame, 5, "the band strip does not move the frame");
    // Backwards: kept in ascending order (a new drag replaces the range).
    drag(&ctx, &mut app, bar.band(8.0), bar.band(3.0));
    assert_eq!(app.views[0].range, Some((3, 8)));
    // Past the ends: clamped to the file's first / last frame.
    drag(&ctx, &mut app, bar.band(6.0), egui::pos2(bar.left + bar.width + 40.0, bar.band_y));
    assert_eq!(app.views[0].range, Some((6, 9)));
    drag(&ctx, &mut app, bar.band(4.0), egui::pos2(bar.left - 30.0, bar.band_y));
    assert_eq!(app.views[0].range, Some((0, 4)));
    assert_eq!(app.views[0].pb.frame, 5);
    // A plain click in the band strip clears the range; the frame still stays.
    click_at(&ctx, &mut app, bar.band(6.0));
    assert_eq!(app.views[0].range, None);
    assert_eq!(app.views[0].pb.frame, 5);
}

#[test]
fn the_seek_zone_moves_the_frame_and_leaves_the_range() {
    let ctx = egui::Context::default();
    let mut app = one_view(&ctx);
    app.views[0].range = Some((2, 7));
    let bar = Bar::of(&app, 0);
    drag(&ctx, &mut app, bar.seek(1.0), bar.seek(8.0));
    assert_eq!(app.views[0].pb.frame, 8, "a drag in the seek zone moves the frame");
    assert_eq!(app.views[0].range, Some((2, 7)), "and does not change the range");
    click_at(&ctx, &mut app, bar.seek(4.0));
    assert_eq!(app.views[0].pb.frame, 4, "a click there goes to that frame");
    assert_eq!(app.views[0].range, Some((2, 7)));
    // Both ends of the seek zone.
    click_at(&ctx, &mut app, bar.seek(0.0));
    assert_eq!(app.views[0].pb.frame, 0);
    click_at(&ctx, &mut app, bar.seek(9.0));
    assert_eq!(app.views[0].pb.frame, 9);
    assert_eq!(app.views[0].range, Some((2, 7)));
}

#[test]
fn pressing_either_zone_of_a_bar_chooses_that_view_and_moves_only_it() {
    let ctx = egui::Context::default();
    let mut app = two_views(&ctx);
    app.activate(0);
    frame_with(&ctx, &mut app, vec![]);
    let bar = Bar::of(&app, 1);
    click_at(&ctx, &mut app, bar.band(3.0));
    assert_eq!(app.active, 1, "a press in the band strip chooses the view");
    app.activate(0);
    frame_with(&ctx, &mut app, vec![]);
    drag(&ctx, &mut app, bar.band(2.0), bar.band(6.0));
    assert_eq!(app.active, 1);
    assert_eq!((app.views[1].range, app.views[0].range), (Some((2, 6)), None), "the range is that view's own");
    app.activate(0);
    frame_with(&ctx, &mut app, vec![]);
    click_at(&ctx, &mut app, bar.seek(7.0));
    assert_eq!(app.active, 1, "a press in the seek zone chooses the view");
    assert_eq!((app.views[1].pb.frame, app.views[0].pb.frame), (7, 0));
}

// Motive live2 §2, shots 47–49, 53, 58 and 63.
#[test]
fn live2_gap_keys_replace_range_skip_current_and_clear_at_end() {
    let ctx = egui::Context::default();
    let mut app = one_view(&ctx);
    let view = &mut app.views[0];
    view.select(0, false);
    view.pb.set_frame(0, 0.0);
    view.range = Some((0, 1));
    std::sync::Arc::make_mut(view.data.as_mut().unwrap()).markers[0].gaps = vec![(1, 2), (4, 7)];
    app.quiet();
    let state = |app: &TakViewerApp| (app.views[0].pb.frame, app.views[0].range);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Z)]);
    assert_eq!(state(&app), (1, Some((1, 2))));
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Z)]);
    assert_eq!(state(&app), (5, Some((4, 7))));
    run_frame(&ctx, &mut app, &[(Modifiers::SHIFT, Key::Z)]);
    assert_eq!(state(&app), (1, Some((1, 2))));
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Z)]);
    assert_eq!(state(&app), (5, Some((4, 7))));
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Z)]);
    assert_eq!(state(&app), (5, None));
}

#[test]
fn edit_range_keys_set_the_range_ends_at_the_current_frame() {
    let ctx = egui::Context::default();
    let mut app = one_view(&ctx);
    let key = |k| [(Modifiers::NONE, k)];
    let at = |app: &mut TakViewerApp, f: i64, k: Key| {
        app.views[0].pb.set_frame(f, 0.0);
        run_frame(&ctx, app, &key(k));
        app.views[0].range
    };
    // No range yet: B (or V) makes a one-frame range at the current frame.
    assert_eq!(at(&mut app, 4, Key::B), Some((4, 4)));
    assert_eq!(at(&mut app, 7, Key::B), Some((4, 7)), "B = end here");
    assert_eq!(at(&mut app, 2, Key::B), Some((2, 4)), "an end before the start: swapped");
    assert_eq!(at(&mut app, 3, Key::V), Some((3, 4)), "V = start here");
    assert_eq!(at(&mut app, 8, Key::V), Some((4, 8)), "a start after the end: swapped");
    app.views[0].range = None;
    assert_eq!(at(&mut app, 6, Key::V), Some((6, 6)));
    assert_eq!(app.views[0].pb.frame, 6, "the keys do not move the frame");
}

#[test]
fn esc_clears_the_range_first_then_the_selection() {
    let ctx = egui::Context::default();
    let mut app = one_view(&ctx);
    app.views[0].select(1, false);
    app.views[0].range = Some((2, 5));
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    assert_eq!(app.views[0].range, None, "the first Esc clears the range");
    assert_eq!(app.views[0].primary, Some(1), "and keeps the selection");
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    assert_eq!(app.views[0].primary, None, "with no range Esc clears the selection, as before");
    assert!(app.views[0].selected.is_empty());
}
