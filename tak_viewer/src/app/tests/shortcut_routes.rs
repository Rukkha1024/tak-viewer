//! Exercise the actual egui dispatcher and inspect the saved action stream.
use super::{graph_cells::cells_app, support::*};
use crate::app::*;
use crate::app::hotkeys::Stroke;
use egui::{Event as Input, PointerButton};
use serde_json::Value;
use tak_core::test_support::TempDir;

pub(super) fn record(ctx: &egui::Context, app: &mut TakViewerApp, name: &str) -> TempDir {
    let dir = TempDir::new(name);
    app.start_test_action_log(ctx, dir.join("record"));
    frame_with(ctx, app, vec![]);
    dir
}

pub(super) fn check_reader(path: &std::path::Path) {
    // Direct stdout writes would mix the report with the release test inventory.
    let mut args = vec![path.to_str().unwrap().to_owned()];
    for expected in ["Playback started", "Start playback"] {
        let mut output = Vec::new();
        assert_eq!(crate::command::read_actions::run_to(&args, &mut output), 0);
        assert!(String::from_utf8(output).unwrap().contains(expected));
        args.push("--counts".into());
    }
}

pub(super) fn finish(app: &mut TakViewerApp, cli: bool) -> Vec<Value> {
    let path = app.finish_action_log().unwrap().unwrap();
    if cli { check_reader(&path); }
    let rows: Vec<Value> = std::fs::read_to_string(path).unwrap().lines()
        .map(|line| serde_json::from_str(line).unwrap()).collect();
    assert_eq!(rows.last().unwrap()["details"]["dropped"], 0);
    rows
}

pub(super) fn keys(rows: &[Value], expected: &[(Modifiers, Key)]) {
    for &(mods, key) in expected {
        let stroke = Stroke::new(key, mods).to_string();
        assert!(rows.iter().any(|r| r["source"]["by"] == "keyboard" && r["source"]["via"] == "shortcut"
            && r["source"]["shortcut"] == stroke), "missing {stroke}, got {:?}", rows.iter()
            .map(|r| (&r["kind"], &r["source"])).collect::<Vec<_>>());
    }
}

pub(super) fn click_text(ctx: &egui::Context, app: &mut TakViewerApp, text: &str) {
    let out = frame_with(ctx, app, vec![]);
    let at = text_rects(&out, text).into_iter().next().unwrap_or_else(|| panic!("missing {text}")).center();
    click_at(ctx, app, at);
}

#[test]
fn playback_by_key_and_button_and_shortcut_during_orbit() {
    let ctx = egui::Context::default();
    let mut app = one_view(&ctx);
    app.view_mut().pb.rate = 0.5;
    let _log = record(&ctx, &mut app, "route_playback");
    let from = app.view().scene_rect.center();
    let to = from + egui::vec2(55., 20.);
    let orbit = |pos, pressed| Input::PointerButton {
        pos, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE,
    };
    frame_with(&ctx, &mut app, vec![Input::PointerMoved(from)]);
    frame_with(&ctx, &mut app, vec![orbit(from, true)]);
    frame_with(&ctx, &mut app, vec![Input::PointerMoved(from.lerp(to, 0.5))]);
    frame_with(&ctx, &mut app, vec![Input::PointerMoved(to), key_event(Key::Space, true, Modifiers::NONE)]);
    frame_with(&ctx, &mut app, vec![orbit(to, false), key_event(Key::Space, false, Modifiers::NONE)]);
    assert!(app.view().pb.playing);
    key_down(&ctx, &mut app, Key::ArrowRight);
    key_down(&ctx, &mut app, Key::ArrowRight);
    key_up(&ctx, &mut app, Key::ArrowRight);
    assert_eq!(app.view().pb.frame, 2);
    assert!(!app.view().pb.playing);
    click_text(&ctx, &mut app, "▶|");
    assert_eq!(app.view().pb.frame, 3);
    let play = |ctx: &egui::Context, app: &mut TakViewerApp, label| {
        let out = frame_with(ctx, app, vec![]);
        let at = text_rects(&out, label).into_iter().find(|r| r.top() > app.view().scene_rect.bottom()).unwrap();
        click_at(ctx, app, at.center());
    };
    play(&ctx, &mut app, "▶");
    assert!(app.view().pb.playing);
    play(&ctx, &mut app, "⏸");
    let rows = finish(&mut app, true);
    let stops: Vec<_> = rows.iter().filter(|r| r["kind"] == "playback_end").collect();
    assert_eq!(stops[0]["source"]["shortcut"], "Space");
    assert_eq!(stops[0]["details"]["stopper"]["shortcut"], "Right");
    assert_eq!(stops[1]["details"]["stopper"]["by"], "mouse");
    keys(&rows, &[(Modifiers::NONE, Key::Space), (Modifiers::NONE, Key::ArrowRight)]);
    for (kind, by) in [("camera_start", "mouse"), ("step_end", "keyboard"),
        ("playback_start", "mouse"), ("playback_start", "keyboard")] {
        assert!(rows.iter().any(|r| r["kind"] == kind && r["source"]["by"] == by), "{kind} {by}");
    }
}

#[test]
fn pause_does_not_repeat_an_earlier_seek() {
    for seek in ["none", "timeline", "text_field"] {
        let ctx = egui::Context::default();
        let mut app = one_view(&ctx);
        app.view_mut().pb.rate = 6.;
        let _log = record(&ctx, &mut app, "pause_seek");
        let bar = Bar::of(&app, 0);
        key_down(&ctx, &mut app, Key::Space);
        key_up(&ctx, &mut app, Key::Space);
        if seek == "timeline" {
            click_at(&ctx, &mut app, bar.seek(4.));
        } else if seek == "text_field" {
            let field = ctx.read_response(playback::frame_box_id(0).with("hot")).unwrap().rect;
            click_at(&ctx, &mut app, field.center());
            frame_with(&ctx, &mut app, vec![Input::Text("3".into())]);
            key_down(&ctx, &mut app, Key::Enter);
            key_up(&ctx, &mut app, Key::Enter);
        }
        for _ in 0..21 { frame_with(&ctx, &mut app, vec![]); }
        assert!(app.view().pb.playing);
        if seek == "text_field" {
            let out = frame_with(&ctx, &mut app, vec![]);
            let at = text_rects(&out, "⏸").into_iter().find(|r| r.top() > bar.seek_y).unwrap();
            click_at(&ctx, &mut app, at.center());
        } else {
            key_down(&ctx, &mut app, Key::Space);
            key_up(&ctx, &mut app, Key::Space);
        }
        assert!(!app.view().pb.playing);
        let rows = finish(&mut app, false);
        let frames: Vec<_> = rows.iter().filter(|r| r["kind"] == "frame").collect();
        assert_eq!(frames.len(), usize::from(seek != "none"), "{seek} {frames:?}");
        if let Some(row) = frames.first() { assert_eq!(row["source"]["via"], seek); }
        let pause = rows.iter().find(|r| r["kind"] == "playback_pause").unwrap();
        assert_eq!(pause["source"]["by"], if seek == "text_field" { "mouse" } else { "keyboard" });
        println!("{seek} {}", pause["text"]);
    }
}

#[test]
fn held_arrows_keep_comment_type_changes_in_one_undo_step() {
    for recording in [false, true] {
        let ctx = egui::Context::default();
        let dir = comment_dir("merge_held");
        let mut app = comment_app(&ctx, &dir, false);
        app.settings.comment_hotkeys.insert("Range OK".into(), "Alt+K".into());
        let at = empty_3d(&app);
        click_at(&ctx, &mut app, at);
        let _log = recording.then(|| record(&ctx, &mut app, "merge_log"));
        run_frame(&ctx, &mut app, &[(Modifiers::ALT, Key::K)]);
        let id = ids(&app)[0];
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::T)]);
        assert_eq!(type_of(&app, id), "Range bad");
        let middle = |pressed| Input::PointerButton {
            pos: at, button: PointerButton::Middle, pressed, modifiers: Modifiers::NONE,
        };
        frame_with(&ctx, &mut app, vec![middle(true)]);
        for key in [Key::ArrowRight, Key::ArrowLeft] {
            run_frame(&ctx, &mut app, &[(Modifiers::NONE, key)]);
        }
        frame_with(&ctx, &mut app, vec![middle(false)]);
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::T)]);
        assert_eq!(type_of(&app, id), "File OK");
        assert_eq!(app.history.undo.len(), 2);
        undo_key(&ctx, &mut app);
        assert_eq!(type_of(&app, id), "Range OK");
        redo_key(&ctx, &mut app);
        assert_eq!(type_of(&app, id), "File OK");
        until_saved(&ctx, &mut app);
        if recording { finish(&mut app, false); }
    }
}

#[test]
fn held_button_keeps_key_selection_and_range_separate() {
    let ctx = egui::Context::default();
    let mut app = one_view(&ctx);
    let _log = record(&ctx, &mut app, "held_selection");
    let center = empty_3d(&app);
    click_at(&ctx, &mut app, center);
    idle(&ctx, &mut app);
    let before = app.history.kinds();
    let at = marker_on_screen(&app, 0);
    let button = |pos, button, pressed| Input::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE };
    frame_with(&ctx, &mut app, vec![Input::PointerMoved(at)]);
    frame_with(&ctx, &mut app, vec![button(at, PointerButton::Primary, true)]);
    run_frame(&ctx, &mut app, &[(ctrl(), Key::A)]);
    frame_with(&ctx, &mut app, vec![button(at, PointerButton::Primary, false)]);
    idle(&ctx, &mut app);
    frame_with(&ctx, &mut app, vec![Input::PointerMoved(center)]);
    frame_with(&ctx, &mut app, vec![button(center, PointerButton::Secondary, true)]);
    let to = center + egui::vec2(40., 0.);
    frame_with(&ctx, &mut app, vec![Input::PointerMoved(to)]);
    for key in [Key::ArrowRight, Key::V] {
        key_down(&ctx, &mut app, key);
        key_up(&ctx, &mut app, key);
    }
    frame_with(&ctx, &mut app, vec![button(to, PointerButton::Secondary, false)]);
    assert_eq!(before, app.history.kinds());
    let rows = finish(&mut app, false);
    let selected: Vec<_> = rows.iter().filter(|r| r["kind"] == "selection").collect();
    assert_eq!(selected.len(), 2, "{selected:?}");
    assert_eq!(selected[0]["source"]["shortcut"], "Ctrl+A");
    assert_eq!(selected[1]["source"]["by"], "mouse");
    assert!(rows.iter().any(|r| r["kind"] == "range" && r["source"]["shortcut"] == "V"));
    assert!(rows.iter().any(|r| r["kind"] == "step_end"));
    assert!(!rows.iter().any(|r| r["kind"] == "frame"));
}

#[test]
fn simultaneous_keys_keep_their_own_strokes_and_text_focus_blocks_shortcuts() {
    let ctx = egui::Context::default();
    let mut app = one_view(&ctx);
    app.view_mut().pb.set_frame(4, 0.);
    let _log = record(&ctx, &mut app, "route_keys");
    let both = [(Modifiers::NONE, Key::L), (Modifiers::NONE, Key::OpenBracket)];
    run_frame(&ctx, &mut app, &both);
    let range = [(Modifiers::SHIFT, Key::V), (Modifiers::NONE, Key::Escape)];
    for key in range { run_frame(&ctx, &mut app, &[key]); }
    super::graph_home::view_menu(&ctx, &mut app, "Marker Names (L)");
    let field = ctx.read_response(playback::frame_box_id(0).with("hot")).unwrap().rect;
    click_at(&ctx, &mut app, field.center());
    assert!(app.typing(&ctx));
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Space)]);
    assert!(!app.view().pb.playing);
    let rows = finish(&mut app, false);
    keys(&rows, &both);
    keys(&rows, &range);
    assert!(rows.iter().any(|r| r["kind"] == "menu" && r["source"]["by"] == "mouse" && r["source"]["via"] == "menu"));
    assert!(!rows.iter().any(|r| r["source"]["shortcut"] == "Space"));
}

#[test]
fn tabs_keep_ctrl_tab_before_the_raw_hook_rewrites_it() {
    let ctx = egui::Context::default();
    let mut app = one_view(&ctx);
    let _log = record(&ctx, &mut app, "route_tabs");
    super::graph_home::view_menu(&ctx, &mut app, "Left Panels (Ctrl+B)");
    let controls = [(ctrl(), Key::B), (ctrl(), Key::T), (ctrl(), Key::Tab), (Modifiers::NONE, Key::F2)];
    for key in &controls[..3] { run_frame(&ctx, &mut app, &[*key]); }
    click_text(&ctx, &mut app, "tab2");
    run_frame(&ctx, &mut app, &[controls[3]]);
    let rows = finish(&mut app, false);
    keys(&rows, &controls);
    assert!(rows.iter().any(|r| r["source"]["shortcut"] == "Ctrl+Tab"));
    assert!(!rows.iter().any(|r| r["source"]["shortcut"] == "Ctrl+PageDown"));
}

#[test]
fn comment_on_release_and_changed_binding_reach_history() {
    let ctx = egui::Context::default();
    let dir = comment_dir("route_comments");
    let mut app = comment_app(&ctx, &dir, false);
    let at = empty_3d(&app);
    click_at(&ctx, &mut app, at);
    let _log = record(&ctx, &mut app, "route_comment_log");
    key_down(&ctx, &mut app, Key::M);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::ArrowRight)]);
    key_up(&ctx, &mut app, Key::M);
    assert_eq!(ids(&app).len(), 1);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::T)]);
    undo_key(&ctx, &mut app);
    redo_key(&ctx, &mut app);
    for key in [Key::K, Key::H] {
        app.settings.comment_hotkeys.insert("Range OK".into(), Stroke::new(key, Modifiers::ALT).to_string());
        run_frame(&ctx, &mut app, &[(Modifiers::ALT, key)]);
    }
    until_saved(&ctx, &mut app);
    let rows = finish(&mut app, false);
    keys(&rows, &[(Modifiers::NONE, Key::M), (Modifiers::NONE, Key::T), (ctrl(), Key::Z),
        (ctrl(), Key::Y), (Modifiers::ALT, Key::K), (Modifiers::ALT, Key::H)]);
}

#[test]
fn marker_jobs_keep_their_shortcut_when_another_key_arrives() {
    for (mods, key) in [(Modifiers::SHIFT, Key::D), (Modifiers::NONE, Key::Delete),
        (Modifiers::NONE, Key::C), (Modifiers::NONE, Key::X)] {
        let ctx = egui::Context::default();
        let (_dir, mut app) = walk(&ctx, Pane::Labeling);
        let _log = record(&ctx, &mut app, "route_jobs");
        run_frame(&ctx, &mut app, &[(mods, key)]);
        if key == Key::C {
            assert!(app.marker_job_running(0));
            run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::L)]);
        }
        super::close_wait_until(&ctx, &mut app, |a| !a.marker_job_running(0) && a.views[0].edit_refresh.is_none());
        if key == Key::C {
            run_frame(&ctx, &mut app, &[(ctrl(), Key::S)]);
            super::close_wait_until(&ctx, &mut app, |a| !a.marker_saving(0));
        }
        let rows = finish(&mut app, false);
        keys(&rows, &[(mods, key)]);
        if key == Key::C { keys(&rows, &[(Modifiers::NONE, Key::L), (ctrl(), Key::S)]); }
        assert!(rows.iter().any(|r| r["kind"] == "edit_request"
            && r["source"]["shortcut"] == Stroke::new(key, mods).to_string()), "{key:?}");
    }
}

fn walk(ctx: &egui::Context, pane: Pane) -> (TempDir, TakViewerApp) {
    let dir = TempDir::new("route_walk");
    let (mut app, _) = super::com::open_converted(ctx, &dir, "walk", tak_core::sample_tak::sample_tak_for_label_walk());
    use_v6_panels(&mut app);
    app.settings.graph_float = false;
    let tab = app.dock.find_tab(&pane).unwrap();
    app.dock.set_active_tab(tab);
    app.views[0].pb.set_frame(5, 0.);
    app.views[0].set_range(3, 7);
    app.views[0].select(0, false);
    app.marker_ui[0].labeling.fragment = false;
    for _ in 0..3 { frame_with(ctx, &mut app, vec![]); }
    app.quiet();
    (dir, app)
}

#[test]
fn label_selection_mode_and_reorder() {
    let ctx = egui::Context::default();
    let (_dir, mut app) = walk(&ctx, Pane::Labeling);
    let _log = record(&ctx, &mut app, "route_label");
    click_text(&ctx, &mut app, "QuickLabel  Q");
    let taps = [(Modifiers::NONE, Key::Q), (Modifiers::NONE, Key::S), (Modifiers::NONE, Key::Escape)];
    for tap in taps[..2].iter() { run_frame(&ctx, &mut app, &[*tap]); }
    click_text(&ctx, &mut app, "Reorder: Off");
    assert!(app.labeling_reorder);
    run_frame(&ctx, &mut app, &[taps[2]]);
    let rows = finish(&mut app, false);
    keys(&rows, &taps);
    assert!(rows.iter().any(|r| r["source"]["by"] == "mouse" && r["source"]["via"] == "button"));
    assert!(rows.iter().any(|r| r["kind"] == "label_reorder" && r["source"]["shortcut"] == Key::Escape.name()));
}

#[test]
fn button_edits_and_save_menu() {
    for (pane, button, method) in [(Pane::EditTools, "Fill Selected", "Cubic"),
        (Pane::Labeling, "Unlabel  Shift+D", "unlabel"), (Pane::EditTools, "Smooth Selection", "smooth")] {
        let ctx = egui::Context::default();
        let (_dir, mut app) = walk(&ctx, pane);
        let _log = record(&ctx, &mut app, "route_button");
        click_text(&ctx, &mut app, button);
        super::close_wait_until(&ctx, &mut app, |a| !a.marker_job_running(0) && a.views[0].edit_refresh.is_none());
        if method == "Cubic" {
            run_frame(&ctx, &mut app, &[(ctrl(), Key::W)]);
            assert!(app.dirty_prompt.is_some());
            run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
            assert!(app.dirty_prompt.is_none());
            click_text(&ctx, &mut app, "File");
            click_text(&ctx, &mut app, if cfg!(target_os = "macos") { "Save (Cmd+S)" } else { "Save (Ctrl+S)" });
            super::close_wait_until(&ctx, &mut app, |a| !a.marker_saving(0));
        }
        let rows = finish(&mut app, false);
        assert!(rows.iter().any(|r| r["kind"] == "edit_request" && r["source"]["by"] == "mouse"
            && r["source"]["via"] == "button" && r["details"]["request"]["method"] == method), "{button}");
        if method == "Cubic" {
            keys(&rows, &[(Modifiers::NONE, Key::Escape)]);
            assert!(rows.iter().any(|r| r["kind"] == "save" && r["source"]["via"] == "menu" && r["source"]["by"] == "mouse"));
        }
    }
}

#[test]
fn comment_button_and_delete_key() {
    let ctx = egui::Context::default();
    let (_dir, mut app) = super::comment_multi::multi_app(&ctx, "route_delete");
    let _log = record(&ctx, &mut app, "route_comment_button");
    let out = frame_with(&ctx, &mut app, vec![]);
    let at = text_rects(&out, "Comment").into_iter().find(|r| r.top() > app.views[0].scene_rect.bottom()).unwrap();
    click_at(&ctx, &mut app, at.center());
    assert_eq!(ids(&app).len(), 6);
    let at = strip_button(&ctx, &mut app, 0);
    tap(&ctx, &mut app, at);
    super::comment_multi::multi_click(&ctx, &mut app, 2, Modifiers::NONE, 2);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Delete)]);
    assert!(!ids(&app).contains(&2));
    let del = cells_of(&ctx, &mut app, 1)[3];
    tap(&ctx, &mut app, del);
    assert!(!ids(&app).contains(&1));
    until_saved(&ctx, &mut app);
    let rows = finish(&mut app, false);
    keys(&rows, &[(Modifiers::NONE, Key::Delete)]);
    assert!(rows.iter().any(|r| r["source"]["by"] == "mouse" && r["source"]["via"] == "button"));
}

#[test]
fn select_scene_seek_gap_and_capture() {
    let ctx = egui::Context::default();
    let mut app = one_view(&ctx);
    app.settings.scene.unlabeled = true;
    let mut take = views::sample_take("gap.tak", &["M", "N"]);
    take.trajectories[0].frames.remove(4);
    take.trajectories[0].xyz.remove(4);
    let (_tx, rx) = std::sync::mpsc::channel();
    app.views[0].show(tak_core::view_data::ViewData::build(take), rx, 12, 1., 0.);
    let _log = record(&ctx, &mut app, "route_scene");
    let at = empty_3d(&app);
    click_at(&ctx, &mut app, at);
    let taps = [(ctrl(), Key::A), (Modifiers::NONE, Key::Z), (ctrl() | Modifiers::SHIFT, Key::S)];
    for tap in taps { run_frame(&ctx, &mut app, &[tap]); }
    assert_eq!(app.view().range, Some((4, 4)));
    keys(&finish(&mut app, false), &taps);
}

#[test]
fn graph_fit_and_return_from_enlarged_cell() {
    use super::graph_cells::{cells_texts, cells_plot};
    use crate::model::graph_cells::{self, Cell, Axes};
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    let channel = graph_cells::channel(app.views[0].data.as_ref().unwrap(), 2, 0).unwrap();
    app.views[0].graph.layout = Some(graph_cells::Layout::stacked(vec![Cell::Selected { axes: Axes::default() }, channel]));
    app.views[0].set_range(2, 6);
    for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
    let _log = record(&ctx, &mut app, "route_graph");
    let plot = cells_plot(&ctx, &app, 1);
    frame_with(&ctx, &mut app, vec![Input::PointerMoved(plot.center())]);
    let out = frame_with(&ctx, &mut app, vec![]);
    let cross = *cells_texts(&app, &out, "×").iter().max_by(|a, b| a.top().total_cmp(&b.top())).unwrap();
    click_at(&ctx, &mut app, cross.center() + egui::vec2(20., 0.));
    assert_eq!(app.views[0].graph.enlarged, Some(1));
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    assert_eq!(app.views[0].graph.enlarged, None);
    let at = cells_plot(&ctx, &app, 0).center();
    click_at(&ctx, &mut app, at);
    app.views[0].set_range(2, 6);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::F)]);
    frame_with(&ctx, &mut app, vec![]);
    app.views[0].set_range(3, 5);
    click_text(&ctx, &mut app, "Zoom Fit");
    let rows = finish(&mut app, false);
    keys(&rows, &[(Modifiers::NONE, Key::Escape), (Modifiers::NONE, Key::F)]);
    assert!(rows.iter().any(|r| r["kind"] == "graph_time" && r["source"]["by"] == "mouse"));
}

#[test]
fn overlay_key_tag_and_escape() {
    let ctx = egui::Context::default();
    let dir = comment_dir("route_overlay");
    let (mut app, files) = overlay_app(&ctx, &dir, &["a.tak", "b.tak"]);
    lay_over(&ctx, &mut app, &files[1]);
    overlay_arrive(&ctx, &mut app, 0);
    let _log = record(&ctx, &mut app, "route_overlay_log");
    click_text(&ctx, &mut app, "1 a.tak");
    assert!(!app.views[0].shown[0]);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Num1)]);
    assert!(app.views[0].shown[0]);
    let layers = [(Modifiers::NONE, Key::Num1), (Modifiers::NONE, Key::Num2)];
    run_frame(&ctx, &mut app, &layers);
    let ranges = [(Modifiers::NONE, Key::V), (Modifiers::NONE, Key::B)];
    run_frame(&ctx, &mut app, &ranges);
    let rows = finish(&mut app, false);
    keys(&rows, &layers);
    keys(&rows, &ranges);
    assert_eq!(rows.iter().filter(|r| r["kind"] == "range").count(), 2);

    let ctx = egui::Context::default();
    let mut app = two_views(&ctx);
    let _log = record(&ctx, &mut app, "route_tag_escape");
    let out = frame_with(&ctx, &mut app, vec![]);
    let tag = text_rects(&out, "b.tak").into_iter().find(|r| app.views[1].scene_rect.contains(r.center())).unwrap();
    click_with(&ctx, &mut app, tag.center(), Modifiers::CTRL);
    assert_eq!(app.view_pick_order(1), Some(1));
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    assert_eq!(app.view_pick_order(1), None);
    keys(&finish(&mut app, false), &[(Modifiers::NONE, Key::Escape)]);
}

#[test]
fn mouse_tab_creation_rename_and_close() {
    let ctx = egui::Context::default();
    let mut app = one_view(&ctx);
    let _log = record(&ctx, &mut app, "route_mouse_tabs");
    let out = frame_with(&ctx, &mut app, vec![]);
    let label = text_rects(&out, "tab1")[0];
    // Default tab width 112, label inset 10, then a 34-point plus button.
    click_at(&ctx, &mut app, egui::pos2(label.left() + 119., label.center().y));
    assert_eq!(app.layout_tabs.tabs().len(), 2);
    click_text(&ctx, &mut app, "tab1");
    let out = frame_with(&ctx, &mut app, vec![]);
    right_click_at(&ctx, &mut app, text_rects(&out, "tab1")[0].center());
    click_text(&ctx, &mut app, "Rename");
    assert!(app.layout_strip.is_renaming());
    type_over(&ctx, &mut app, "First");
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Enter)]);
    assert_eq!(app.layout_tabs.tabs()[0].name, "First");
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::F2)]);
    frame_with(&ctx, &mut app, vec![]);
    type_over(&ctx, &mut app, "Again");
    click_at(&ctx, &mut app, egui::pos2(800., 10.));
    assert_eq!(app.layout_tabs.tabs()[0].name, "Again");
    let tab = view_tab_response(&ctx, &app, 0).rect;
    click_at(&ctx, &mut app, egui::pos2(tab.right() - 13., tab.center().y));
    assert_eq!(app.layout_tabs.tabs().len(), 1);
    assert_eq!(app.layout_tabs.tabs()[0].name, "tab2");
    assert_eq!(app.file_count(), 0);
    let rows = finish(&mut app, false);
    for by in ["mouse", "keyboard"] {
        assert!(rows.iter().any(|r| r["kind"] == "tab_rename_start" && r["source"]["by"] == by));
        assert!(rows.iter().any(|r| r["source"]["via"] == "text_field" && r["source"]["by"] == by));
    }
}

#[test]
fn mouse_capture_and_working_reset() {
    let ctx = egui::Context::default();
    let mut app = one_view(&ctx);
    let _log = record(&ctx, &mut app, "route_mouse_capture");
    app.views[0].pb.set_frame(4, 0.);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::OpenBracket)]);
    assert_eq!(app.view().pb.working_range(), (4, 9));
    click_text(&ctx, &mut app, "Reset");
    assert_eq!(app.view().pb.working_range(), (0, 9));
    click_text(&ctx, &mut app, "File");
    let command = if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" };
    click_text(&ctx, &mut app, &format!("Save Captures ({command}+Shift+S)"));
    let rows = finish(&mut app, false);
    assert!(rows.iter().any(|r| r["kind"] == "capture_request" && r["source"]["by"] == "mouse"));
    keys(&rows, &[(Modifiers::NONE, Key::OpenBracket)]);
}

#[test]
fn remove_unlabeled_marker_from_list_and_cancel_close() {
    let ctx = egui::Context::default();
    let (_dir, mut app) = walk(&ctx, Pane::Labeling);
    let _log = record(&ctx, &mut app, "route_mouse_delete");
    let out = frame_with(&ctx, &mut app, vec![]);
    let name = &app.marker_ui[0].labeling.unlabeled[0].name;
    let pane = place_of(&app, Pane::Labeling);
    let label = [name.as_str(), name.trim_start_matches("Unlabeled ")].into_iter()
        .flat_map(|name| text_rects(&out, name)).find(|r| pane.contains(r.center())).unwrap();
    right_click_at(&ctx, &mut app, label.center());
    click_text(&ctx, &mut app, "Remove Marker");
    super::close_wait_until(&ctx, &mut app, |a| !a.marker_job_running(0) && a.views[0].edit_refresh.is_none());
    run_frame(&ctx, &mut app, &[(ctrl(), Key::W)]);
    assert!(app.dirty_prompt.is_some());
    click_text(&ctx, &mut app, "Cancel");
    assert!(app.dirty_prompt.is_none());
    let rows = finish(&mut app, false);
    assert!(rows.iter().any(|r| r["kind"] == "edit_request" && r["source"]["by"] == "mouse"
        && r["source"]["via"] == "context_menu" && r["details"]["request"]["method"] == "delete"));
    assert!(rows.iter().any(|r| r["details"]["data"]["item"] == "Cancel" && r["source"]["by"] == "mouse"));
}
