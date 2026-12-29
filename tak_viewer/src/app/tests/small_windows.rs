//! Order of the app's own windows inside one frame. Every step here is one egui pass, so a
//! window that comes a frame earlier or later than today fails.
use crate::app::*;
use super::support::*;

const WINDOWS: [(&str, egui::Order, &str); 10] = [
    ("Error", egui::Order::Tooltip, "파일을 열 수 없어요"),
    ("Warnings", egui::Order::Middle, "읽기 경고"),
    ("Path", egui::Order::Middle, "경로로 열기"),
    ("Captures", egui::Order::Middle, "캡처를 저장했어요"),
    ("Notice", egui::Order::Tooltip, "알림"),
    ("Hotkey", egui::Order::Middle, "Hotkey"),
    ("C3D", egui::Order::Middle, "c3d export"),
    ("Settings", egui::Order::Middle, "설정"),
    ("Help", egui::Order::Middle, "Controls"),
    ("About", egui::Order::Middle, "About TAK Viewer"),
];

fn layer(name: &str) -> egui::LayerId {
    let (_, order, id) = WINDOWS.into_iter().find(|w| w.0 == name).unwrap();
    egui::LayerId::new(order, egui::Id::new(id))
}

fn single_pass_app(ctx: &egui::Context) -> TakViewerApp {
    let app = one_view(ctx);
    ctx.options_mut(|o| o.max_passes = std::num::NonZeroUsize::MIN);
    app
}

/// One pass and the windows drawn in it.
fn pass(ctx: &egui::Context, app: &mut TakViewerApp, events: Vec<egui::Event>) -> Vec<&'static str> {
    frame_with(ctx, app, events);
    WINDOWS.iter().map(|w| w.0).filter(|name| ctx.memory(|m| m.areas().visible_last_frame(&layer(name)))).collect()
}

fn press(key: Key, modifiers: Modifiers) -> Vec<egui::Event> {
    [true, false].map(|pressed| key_event(key, pressed, modifiers)).to_vec()
}

/// Windows of the pass in which the mouse button goes up on `text`, and of the next pass.
fn click_text(ctx: &egui::Context, app: &mut TakViewerApp, text: &str) -> [Vec<&'static str>; 2] {
    let at = text_rects(&frame_with(ctx, app, vec![]), text)[0].center();
    click_point(ctx, app, at)
}

fn click_point(ctx: &egui::Context, app: &mut TakViewerApp, at: egui::Pos2) -> [Vec<&'static str>; 2] {
    let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    frame_with(ctx, app, vec![egui::Event::PointerMoved(at)]);
    frame_with(ctx, app, vec![button(true)]);
    [pass(ctx, app, vec![button(false)]), pass(ctx, app, vec![])]
}

#[test]
fn small_windows_are_drawn_in_a_fixed_order() {
    let ctx = egui::Context::default();
    let mut app = single_pass_app(&ctx);
    app.anatomy.show_about = true;
    app.show_help = true;
    app.show_settings = true;
    app.open_c3d_export(&ctx, vec![PathBuf::from("/no-such-folder/walk.takm")]);
    app.hotkey_window.open();
    app.notice = Some("text".into());
    app.capture_done = Some((None, vec!["one".into()]));
    app.open_path_dialog();
    app.show_warnings = true;
    app.error = Some("text".into());
    assert_eq!(pass(&ctx, &mut app, vec![]), WINDOWS.map(|w| w.0), "all of them in one pass");
    // egui lists new windows of one level in the order they were drawn.
    let drawn: Vec<_> = ctx.memory(|m| m.layer_ids().collect());
    let names = |order| drawn.iter().filter(|l| l.order == order)
        .filter_map(|l| WINDOWS.iter().map(|w| w.0).find(|name| layer(name) == *l)).collect::<Vec<_>>();
    assert_eq!(names(egui::Order::Middle), ["Warnings", "Path", "Captures", "Hotkey", "C3D", "Settings", "Help", "About"]);
    assert_eq!(names(egui::Order::Tooltip), ["Error", "Notice"]);
}

#[test]
fn hotkey_back_shows_settings_in_the_same_frame() {
    let ctx = egui::Context::default();
    let mut app = single_pass_app(&ctx);
    app.hotkey_window.open();
    idle(&ctx, &mut app);
    let seen = click_text(&ctx, &mut app, "< Settings");
    assert_eq!(seen, [vec!["Hotkey", "Settings"], vec!["Settings"]]);
    assert!(!app.hotkey_window.open && app.show_settings);
}

#[test]
fn settings_menu_draws_the_closing_hotkey_window_once_more() {
    // The menu closes Hotkey before the windows are drawn: they follow the value from the
    // start of the frame, not the new one.
    let ctx = egui::Context::default();
    let mut app = single_pass_app(&ctx);
    app.hotkey_window.open();
    idle(&ctx, &mut app);
    click_text(&ctx, &mut app, "View");
    let seen = click_text(&ctx, &mut app, "Settings…");
    assert_eq!(seen, [vec!["Hotkey", "Settings"], vec!["Settings"]]);
}

#[test]
fn force_plate_settings_clicks_and_menu_share_one_switch() {
    let ctx = egui::Context::default();
    let mut app = single_pass_app(&ctx);
    app.show_settings = true;
    idle(&ctx, &mut app);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert_eq!(text_rects(&out, "No force plates in this file").len(), 1);
    assert!(text_rects(&out, "Show plates").is_empty());
    let (_tx, rx) = std::sync::mpsc::channel();
    app.views[0].show(views::sample_with_plates("b.tak", &["M"]), rx, 11, 1.0, 0.0);
    idle(&ctx, &mut app);
    for name in ["Plate light", "Force arrow", "Plate numbers", "Show plates"] {
        click_text(&ctx, &mut app, name);
    }
    let off = app.settings.scene.clone();
    assert!(off.plate_light && !off.force_arrow && !off.plate_numbers && !off.plates);
    for name in ["Plate light", "Force arrow", "Plate numbers"] {
        click_text(&ctx, &mut app, name);
    }
    type_plate_value(&ctx, &mut app, "Arrow size", "4");
    assert_eq!(app.settings.scene, off);
    app.show_settings = false;
    idle(&ctx, &mut app);
    click_text(&ctx, &mut app, "View");
    click_text(&ctx, &mut app, "Force plate");
    assert!(app.settings.scene.plates);
    pass(&ctx, &mut app, press(Key::Escape, Modifiers::NONE));
    app.show_settings = true;
    idle(&ctx, &mut app);
    click_text(&ctx, &mut app, "Show plates");
    assert_eq!(app.settings.scene, off);
}

fn type_plate_value(ctx: &egui::Context, app: &mut TakViewerApp, label: &str, text: &str) {
    let at = text_rects(&frame_with(ctx, app, vec![]), label)[0].left_center() + egui::vec2(150.0, 0.0);
    click_point(ctx, app, at);
    pass(ctx, app, press(Key::A, ctrl()));
    if text.is_empty() {
        pass(ctx, app, press(Key::Backspace, Modifiers::NONE));
    } else {
        pass(ctx, app, vec![egui::Event::Text(text.into())]);
    }
    pass(ctx, app, press(Key::Enter, Modifiers::NONE));
}

#[test]
fn force_plate_boxes_use_file_values_until_typed_and_after_clear() {
    let ctx = egui::Context::default();
    let mut app = single_pass_app(&ctx);
    let mut data = views::sample_with_plates("b.tak", &["M"]);
    data.plates[0].arrow_size = 2.0;
    for p in &mut data.plates { p.minimum_force = 13.25; }
    let (_tx, rx) = std::sync::mpsc::channel();
    app.views[0].show(data, rx, 11, 1.0, 0.0);
    app.show_settings = true;
    idle(&ctx, &mut app);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert!(!text_rects(&out, "Mixed").is_empty());
    assert!(!text_rects(&out, "13.25").is_empty());
    for name in ["Arrow size", "Minimum force"] {
        let value = |app: &TakViewerApp| if name == "Arrow size" { app.settings.scene.arrow_size } else { app.settings.scene.minimum_force };
        assert_eq!(value(&app), None);
        type_plate_value(&ctx, &mut app, name, "0.25");
        assert_eq!(value(&app), Some(0.25));
        if name == "Arrow size" {
            type_plate_value(&ctx, &mut app, name, "1000.5");
            assert_eq!(value(&app), Some(0.25));
        }
        for bad in ["-1", "NaN", "inf", "wrong"] {
            type_plate_value(&ctx, &mut app, name, bad);
            assert_eq!(value(&app), Some(0.25));
        }
        type_plate_value(&ctx, &mut app, name, "");
        assert_eq!(value(&app), None);
    }
}

#[test]
fn force_plate_loading_allows_numbers_and_visibility_only() {
    let ctx = egui::Context::default();
    let mut app = single_pass_app(&ctx);
    let mut data = views::sample_with_plates("b.tak", &["M"]);
    data.analog_pending = true;
    let (_tx, rx) = std::sync::mpsc::channel();
    app.views[0].show(data, rx, 11, 1.0, 0.0);
    app.show_settings = true;
    idle(&ctx, &mut app);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert_eq!(text_rects(&out, "Loading force data…").len(), 1);
    for name in ["Plate light", "Force arrow", "Plate numbers"] {
        click_text(&ctx, &mut app, name);
    }
    type_plate_value(&ctx, &mut app, "Minimum force", "50");
    let scene = &app.settings.scene;
    assert!(!scene.plate_light && scene.force_arrow && !scene.plate_numbers && scene.minimum_force.is_none());
}

#[test]
fn settings_shows_hotkey_only_in_the_next_frame() {
    let ctx = egui::Context::default();
    let mut app = single_pass_app(&ctx);
    app.show_settings = true;
    idle(&ctx, &mut app);
    let seen = click_text(&ctx, &mut app, "Hotkey…");
    assert_eq!(seen, [vec!["Settings"], vec!["Hotkey"]]);
    assert!(app.hotkey_window.open && !app.show_settings);
}

/// Ctrl+L, the path, Enter. Returns the windows of the Enter pass and of the next one.
fn type_path(ctx: &egui::Context, app: &mut TakViewerApp, path: &Path, name: &str) -> [Vec<&'static str>; 2] {
    assert_eq!(pass(ctx, app, press(Key::L, ctrl())), ["Path"], "the key opens it in its own frame");
    app.path_name = name.into();
    pass(ctx, app, vec![egui::Event::Text(path.to_string_lossy().into_owned())]);
    assert_eq!(app.path_input.as_deref(), path.to_str(), "the path box has the keyboard");
    let entered = pass(ctx, app, press(Key::Enter, Modifiers::NONE));
    assert!(app.path_input.is_none());
    if name.is_empty() && !path.exists() {
        assert!(app.error.is_some(), "known in the Enter frame");
    }
    [entered, pass(ctx, app, vec![])]
}

#[test]
fn typed_path_opens_in_the_enter_frame_and_an_error_shows_in_the_next() {
    let ctx = egui::Context::default();
    let dir = comment_dir("small_windows_typed");
    let file = dir.join("open.takm");
    std::fs::write(&file, b"held test file").unwrap();
    let mut app = single_pass_app(&ctx);
    app.hold_loads = true;

    assert_eq!(type_path(&ctx, &mut app, &dir.join("missing.takm"), ""), [vec!["Path"], vec!["Error"]]);
    app.error = None;

    assert_eq!(type_path(&ctx, &mut app, &dir, "Lab"), [vec!["Path"], vec![]]);
    assert_eq!(app.workspace.name_of(&dir), Some("Lab"));
    assert!(app.path_name.is_empty());

    assert_eq!(pass(&ctx, &mut app, press(Key::L, ctrl())), ["Path"]);
    pass(&ctx, &mut app, vec![egui::Event::Text(file.to_string_lossy().into_owned())]);
    let before = app.history.actions.len();
    assert_eq!(pass(&ctx, &mut app, press(Key::Enter, Modifiers::NONE)), ["Path"]);
    assert_eq!(app.views[0].target(), Some(file.as_path()), "opened in the Enter frame");
    assert_eq!(app.history.actions.len(), before + 1, "and seen by undo in the same frame");
    assert_eq!(pass(&ctx, &mut app, vec![]), [""; 0]);
}

#[test]
fn unsaved_question_locks_the_small_windows_and_escape_gives_them_back() {
    let dir = comment_dir("small_windows_locked");
    let file = dir.join("open.takm");
    std::fs::write(&file, b"held test file").unwrap();
    for (window, button) in [("Path", "Open"), ("Hotkey", "< Settings"), ("Settings", "Hotkey…")] {
        let ctx = egui::Context::default();
        let mut app = single_pass_app(&ctx);
        app.hold_loads = true;
        match window {
            "Path" => {
                app.open_path_dialog();
                app.path_input = Some(file.to_string_lossy().into_owned());
            }
            "Hotkey" => app.hotkey_window.open(),
            _ => app.show_settings = true,
        }
        app.views[0].comments.failed = Some("test write failure".into());
        idle(&ctx, &mut app);
        app.request_exit(&ctx);
        assert!(app.dirty_prompt.is_some(), "{window}");
        idle(&ctx, &mut app);
        let state = |a: &TakViewerApp| (a.path_input.clone(), a.hotkey_window.open, a.show_settings, a.views[0].target().map(Path::to_path_buf));
        let before = state(&app);
        let at = text_rects(&frame_with(&ctx, &mut app, vec![]), button)[0].center();
        assert_eq!(ctx.layer_id_at(at), Some(layer(window)), "{window}: the button is not covered");
        assert_eq!(click_point(&ctx, &mut app, at), [vec![window], vec![window]]);
        pass(&ctx, &mut app, press(Key::Enter, Modifiers::NONE));
        assert!(app.dirty_prompt.is_some(), "{window}");
        assert_eq!(state(&app), before, "{window}: locked");

        assert_eq!(pass(&ctx, &mut app, press(Key::Escape, Modifiers::NONE)), [window], "Escape answers the question only");
        assert!(app.dirty_prompt.is_none() && !app.exit_approved, "{window}");
        assert_eq!(state(&app), before);
        idle(&ctx, &mut app);
        // The same click works again. Opening a file asks about the unsaved view once more.
        click_point(&ctx, &mut app, at);
        assert_ne!((state(&app), app.dirty_prompt.is_some()), (before, false), "{window}: unlocked");
    }
}

#[test]
fn escape_closes_before_drawing_and_is_used_up_after_it() {
    let ctx = egui::Context::default();
    let mut app = single_pass_app(&ctx);
    let scene = empty_3d(&app);
    click_at(&ctx, &mut app, scene);
    app.views[0].set_range(3, 7);
    app.show_settings = true;
    pass(&ctx, &mut app, vec![]);
    app.notice = Some("text".into());
    idle(&ctx, &mut app);
    assert_eq!(pass(&ctx, &mut app, vec![]), ["Notice", "Settings"]);
    let mut escape = || (pass(&ctx, &mut app, press(Key::Escape, Modifiers::NONE)), app.views[0].range);
    assert_eq!(escape(), (vec!["Settings"], Some((3, 7))));
    assert_eq!(escape(), (vec![], Some((3, 7))));
    assert_eq!(escape(), (vec![], None), "no window left: the range");

    pass(&ctx, &mut app, press(Key::L, ctrl()));
    assert_eq!(pass(&ctx, &mut app, press(Key::Escape, Modifiers::NONE)), [""; 0], "the focused path box does not keep it");
    assert!(app.path_input.is_none());
}

/// `--crop-panel Settings` and the regions file of a picture need the window of the frame that is taken.
#[test]
fn the_settings_window_is_among_the_regions_of_its_picture() {
    let ctx = egui::Context::default();
    let mut app = single_pass_app(&ctx);
    app.show_settings = true;
    app.shot_regions = Some(crate::pictures::shot_output::Regions::begin(1.0));
    assert_eq!(pass(&ctx, &mut app, vec![]), ["Settings"]);
    let regions = app.shot_regions.as_ref().unwrap();
    let drawn = regions.rect("Settings").expect("the window is in the regions");
    assert!(drawn.is_positive());
    // The regions belong to that frame only.
    app.show_settings = false;
    pass(&ctx, &mut app, vec![]);
    assert_eq!(app.shot_regions.as_ref().unwrap().rect("Settings"), Some(drawn));
}
