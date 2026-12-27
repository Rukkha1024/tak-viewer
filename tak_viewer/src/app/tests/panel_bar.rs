use crate::app::*;
use super::support::*;
use super::graph_home::{click_title, front, near, settle, start_with_v6_panels, started_with};

// The seven panel buttons of the top bar: their looks, a press in each state, the shorter View
// menu, and the bar in the narrowest window with the recording sign.

pub(super) const PANEL_BUTTONS: [(Pane, &str); 8] = [
    (Pane::Explorer, "Explorer"), (Pane::Labeling, "Labeling"), (Pane::Markersets, "Markersets"),
    (Pane::EditTools, "Edit Tools"), (Pane::Selected, "Marker Info"), (Pane::Comments, "Comments"),
    (Pane::Graph, "Graph"),
    (Pane::Anatomy, "Anatomy"),
];
pub(super) const BAR_H: f32 = 24.0;

fn wide_frame(ctx: &egui::Context, app: &mut TakViewerApp, width: f32, events: Vec<egui::Event>) -> egui::FullOutput {
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 600.0));
    let mut raw = egui::RawInput { screen_rect: Some(screen), focused: true, events, ..Default::default() };
    eframe::App::raw_input_hook(app, ctx, &mut raw);
    ctx.run(raw, |ctx| app.frame(ctx))
}

/// Every text painted in the top bar, left to right.
fn bar_texts(out: &egui::FullOutput) -> Vec<(String, egui::Rect)> {
    fn walk(shape: &egui::Shape, found: &mut Vec<(String, egui::Rect)>) {
        match shape {
            egui::Shape::Text(t) if t.pos.y < BAR_H => found.push((t.galley.text().to_owned(), egui::Rect::from_min_size(t.pos, t.galley.size()))),
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, found)),
            _ => {}
        }
    }
    let mut found = vec![];
    out.shapes.iter().for_each(|s| walk(&s.shape, &mut found));
    found.sort_by(|a, b| a.1.left().total_cmp(&b.1.left()));
    found
}

fn bar_button(out: &egui::FullOutput, name: &str) -> egui::Rect {
    let found: Vec<_> = bar_texts(out).into_iter().filter(|(text, _)| text == name).collect();
    assert_eq!(found.len(), 1, "one {name} button in the top bar");
    found[0].1
}

/// (filled, outlined): the box painted around a button's name.
fn bar_look(out: &egui::FullOutput, name: &str) -> (bool, bool) {
    let text = bar_button(out, name);
    let mut look = (false, false);
    for s in &out.shapes {
        if let egui::Shape::Rect(r) = &s.shape {
            if r.rect.contains_rect(text.shrink(1.0)) && r.rect.width() < text.width() + 20.0 {
                look.0 |= r.fill != egui::Color32::TRANSPARENT;
                look.1 |= r.stroke.width > 0.0 && r.stroke.color != egui::Color32::TRANSPARENT;
            }
        }
    }
    look
}

/// The window outlines at the right end of the bar (left, bottom, right side).
fn side_icons(out: &egui::FullOutput) -> Vec<egui::Rect> {
    out.shapes.iter().filter_map(|s| match &s.shape {
        egui::Shape::Rect(r) if r.rect.bottom() < BAR_H && r.rect.size() == egui::vec2(15.0, 12.0) && r.stroke.width > 0.0 => Some(r.rect),
        _ => None,
    }).collect()
}

pub(super) fn press_bar(ctx: &egui::Context, app: &mut TakViewerApp, name: &str) {
    idle(ctx, app);
    let out = frame_with(ctx, app, vec![]);
    click_at(ctx, app, bar_button(&out, name).center());
    // Away from the button: its look below is not the pointed-at one.
    frame_with(ctx, app, vec![egui::Event::PointerMoved(egui::pos2(800.0, 400.0))]);
    settle(ctx, app);
}

const IN_FRONT: (bool, bool) = (true, false);
const BEHIND: (bool, bool) = (false, true);
const CLOSED: (bool, bool) = (false, false);

#[test]
fn the_top_bar_has_seven_panel_buttons_with_three_looks() {
    let ctx = egui::Context::default();
    let mut app = started_with(&ctx, "()");
    let out = frame_with(&ctx, &mut app, vec![]);
    let names: Vec<String> = bar_texts(&out).into_iter().map(|(text, _)| text).collect();
    assert_eq!(names, ["File", "View", "Help", "Explorer", "Labeling", "Markersets", "Edit Tools", "Marker Info", "Comments", "Graph", "Anatomy"]);
    let looks = PANEL_BUTTONS.map(|(_, name)| bar_look(&out, name));
    assert_eq!(looks, [IN_FRONT, IN_FRONT, CLOSED, IN_FRONT, CLOSED, IN_FRONT, IN_FRONT, CLOSED]);
    assert_eq!(side_icons(&out).len(), 3, "the side icons stay");
    assert!(near(app.dock_area.top(), BAR_H), "the bar is as high as before: {:?}", app.dock_area);
}

#[test]
fn a_panel_button_shows_a_closed_or_covered_panel_and_closes_the_one_in_front() {
    for (pane, name) in PANEL_BUTTONS {
        let ctx = egui::Context::default();
        let mut app = start_with_v6_panels(&ctx);
        let look = |app: &mut TakViewerApp| bar_look(&frame_with(&ctx, app, vec![]), name);
        if front(&app, pane) { press_bar(&ctx, &mut app, name); }
        // Closed, or a tab behind another one (Edit Tools, Graph): a press shows it.
        let covered = dock::has(&app.dock, pane);
        assert_eq!(covered, matches!(pane, Pane::EditTools | Pane::Graph), "{name}");
        assert_eq!(look(&mut app), if covered { BEHIND } else { CLOSED }, "{name}");
        app.quiet();
        app.history.actions.clear();
        press_bar(&ctx, &mut app, name);
        assert!(front(&app, pane), "{name} comes to the front");
        assert_eq!(look(&mut app), IN_FRONT, "{name}");
        assert_eq!(app.history.actions.len(), 1, "{name}: {:?}", app.history.actions);
        // In front: a press closes it.
        press_bar(&ctx, &mut app, name);
        assert!(!dock::has(&app.dock, pane), "{name} closes");
        assert_eq!(look(&mut app), CLOSED, "{name}");
        press_bar(&ctx, &mut app, name);
        assert!(front(&app, pane), "{name} opens again");
    }
}

#[test]
fn panel_buttons_keep_their_source_on_display_changes() {
    use super::shortcut_routes::{finish, record};
    for (name, field) in [("Anatomy", "scene"), ("Graph", "graph_float")] {
        let ctx = egui::Context::default();
        let mut app = start_with_v6_panels(&ctx);
        app.set_graph_float(true);
        app.quiet();
        let _log = record(&ctx, &mut app, "route_panel_button");
        press_bar(&ctx, &mut app, name);
        let rows = finish(&mut app, false);
        let menu = rows.iter().find(|row| row["kind"] == "menu" && row["details"]["data"]["item"] == name).unwrap();
        assert_eq!(menu["source"]["by"], "mouse");
        assert_eq!(menu["source"]["via"], "button");
        let change = rows.iter().find(|row| row["details"]["data"]["parts"].as_array()
            .is_some_and(|parts| parts.iter().any(|part| !part["data"]["after"][field].is_null()))).unwrap();
        assert_eq!(change["source"], menu["source"]);
    }
}

#[test]
fn panel_drag_keeps_the_mouse_on_drop() {
    use super::shortcut_routes::{finish, record};
    let ctx = egui::Context::default();
    let mut app = started_with(&ctx, "()");
    let _log = record(&ctx, &mut app, "route_panel_drag");
    let out = frame_with(&ctx, &mut app, vec![]);
    let title = text_rects(&out, Pane::Explorer.title()).into_iter().find(|r| r.top() > BAR_H).unwrap();
    drag(&ctx, &mut app, title.center(), egui::pos2(731., 127.));
    settle(&ctx, &mut app);
    let rows = finish(&mut app, false);
    let moved = rows.iter().find(|row| row["kind"] == "panel_layout").unwrap();
    assert_eq!(moved["source"]["by"], "mouse");
    assert_eq!(moved["source"]["via"], "panel");
}

#[test]
fn a_panel_button_follows_tabs_and_hidden_sides() {
    let ctx = egui::Context::default();
    let mut app = start_with_v6_panels(&ctx);
    click_title(&ctx, &mut app, "Edit Tools");
    let out = frame_with(&ctx, &mut app, vec![]);
    assert_eq!((bar_look(&out, "Labeling"), bar_look(&out, "Edit Tools")), (BEHIND, IN_FRONT));
    press_bar(&ctx, &mut app, "Labeling");
    assert!(front(&app, Pane::Labeling) && dock::has(&app.dock, Pane::EditTools), "covered: comes forward, nothing closes");
    app.toggle_side(Side::Left);
    settle(&ctx, &mut app);
    let out = frame_with(&ctx, &mut app, vec![]);
    assert_eq!((bar_look(&out, "Explorer"), bar_look(&out, "Graph")), (CLOSED, CLOSED));
    press_bar(&ctx, &mut app, "Explorer");
    assert!(front(&app, Pane::Explorer));
}

#[test]
fn the_view_menu_no_longer_lists_the_seven_panels() {
    let expected = [
        "Record my actions",
        "Panel Groups", "Left Panels (Ctrl+B)", "Bottom Panels (Ctrl+J)", "Right Panels (Ctrl+Alt+B)",
        "Layout", "Float Graph", "Reset Layout",
        "3D View", "View Direction", "Follow Selected (G)", "Floor Grid", "Origin Axes", "Marker Names (L)", "Unlabeled Markers",
        "Marker Sticks", "  Use Standard Sticks", "Force plate", "Asset Names", "Marker Trails (250 Frames)", "Distance / Angle",
        "Marker Colors", "Center of Mass (COM)", "Anatomy",
        "Fit View (Shift+F)", "Settings…",
    ];
    for replay in 0..20 {
        let ctx = egui::Context::default();
        let mut app = started_with(&ctx, "()");
        // On alternating runs, paint Marker Info's empty state before the
        // click and its selected-marker grid when the menu is open.
        let change_selection = replay % 2 == 1;
        if change_selection { app.views[0].clear_selection(); }
        let before = frame_with(&ctx, &mut app, vec![]);
        if change_selection { app.views[0].select(0, false); }
        let out = click_at(&ctx, &mut app, text_rects(&before, "View")[0].center());
        // The menu is painted last, starting with its unique recording item.
        // Other docked panes can paint different numbers of texts between frames.
        let texts = all_texts(&out);
        let first = texts.iter().position(|t| t == "Record my actions").expect("View menu opened");
        let rows: Vec<_> = texts[first..].iter().map(String::as_str).filter(|&t| t != "⏵").collect();
        assert_eq!(rows, expected, "replay {}: 23 rows and three headings", replay + 1);
        if replay == 0 && std::env::var_os("TAK_PANEL_BAR_CAPTURE").is_some() {
            theme::install_fonts(&ctx);
            std::thread::sleep(Duration::from_millis(200)); // the menu fades in
            for _ in 0..12 { frame_with(&ctx, &mut app, vec![]); }
            bar_capture(&ctx, &frame_with(&ctx, &mut app, vec![]), 1600.0, 960.0, "view_menu");
        }
    }
    println!("20 fresh View menu replays passed, including 10 with a Marker Info selection change");
}

fn all_texts(out: &egui::FullOutput) -> Vec<String> {
    fn walk(shape: &egui::Shape, found: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(t) => found.push(t.galley.text().to_owned()),
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, found)),
            _ => {}
        }
    }
    let mut found = vec![];
    out.shapes.iter().for_each(|s| walk(&s.shape, &mut found));
    found
}

#[test]
fn the_top_bar_fits_the_narrowest_window_while_recording() {
    let ctx = egui::Context::default();
    let temp = tak_core::test_support::TempDir::new("panel_bar_recording");
    let mut app = started_with(&ctx, "()");
    theme::install_fonts(&ctx);
    // 900 = the smallest window. 600 = that window at 150 % egui zoom (Ctrl and +).
    for (width, recording) in [(900.0, false), (900.0, true), (600.0, true), (1600.0, true)] {
        if recording && !app.action_log.on() {
            app.start_test_action_log(&ctx, temp.join("record"));
            assert!((0..200).any(|_| {
                std::thread::sleep(Duration::from_millis(5));
                app.action_log.elapsed().is_some()
            }), "recording started");
        }
        for _ in 0..3 { wide_frame(&ctx, &mut app, width, vec![]); }
        let out = wide_frame(&ctx, &mut app, width, vec![]);
        let texts = bar_texts(&out);
        let icons = side_icons(&out);
        assert_eq!(icons.len(), 3, "{width}");
        let mut right = 0.0;
        for (text, rect) in &texts {
            assert!(rect.left() >= right, "{width}: {text} overlaps the item before it");
            right = rect.right();
        }
        let first_icon = icons.iter().map(|r| r.left()).fold(f32::INFINITY, f32::min);
        assert!(right < first_icon && icons.iter().all(|r| r.right() <= width), "{width}: {right} {first_icon}");
        if recording { bar_capture(&ctx, &out, width, 600.0, "recording"); }
        let shown = PANEL_BUTTONS.iter().filter(|(_, name)| texts.iter().any(|(text, _)| text == name)).count();
        assert_eq!(texts.iter().any(|(text, _)| text.starts_with('●')), recording, "{width}");
        let dots = texts.iter().find(|(text, _)| text == "···");
        if width >= 1600.0 {
            assert_eq!((shown, dots.is_none()), (8, true), "{width}: {texts:?}");
        } else if width >= 900.0 {
            assert!(shown >= 7 && (shown == 8) == dots.is_none(), "{width}: {texts:?}");
        } else {
            // No room: the last ones wait in the ··· menu and work there.
            let at = dots.expect("··· holds the rest").1.center();
            assert!(shown < 7);
            let press = |at, pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            let click = |app: &mut TakViewerApp, at| {
                for events in [vec![egui::Event::PointerMoved(at)], vec![press(at, true)], vec![press(at, false)]] { wide_frame(&ctx, app, width, events); }
                wide_frame(&ctx, app, width, vec![])
            };
            app.hide_pane(Pane::Comments);
            let menu = click(&mut app, at);
            assert!(!dock::has(&app.dock, Pane::Comments));
            click(&mut app, text_rects(&menu, "Comments").last().expect("Comments is in the menu").center());
            assert!(front(&app, Pane::Comments));
        }
    }
}

/// Optional picture of the bar while recording or of the open View menu, for a look by eye. Normal tests write nothing.
fn bar_capture(ctx: &egui::Context, out: &egui::FullOutput, width: f32, height: f32, name: &str) {
    let Some(dir) = std::env::var_os("TAK_PANEL_BAR_CAPTURE") else { return };
    // A fresh context would have no font texture yet: hand over the whole atlas.
    let mut textures = crate::pictures::soft_render::Textures::default();
    let atlas = ctx.fonts(|f| f.image());
    textures.set(&egui::TexturesDelta { set: vec![(egui::TextureId::default(), egui::epaint::ImageDelta::full(atlas, egui::TextureOptions::LINEAR))], free: vec![] });
    let size = [width as usize, height as usize];
    let image = crate::pictures::soft_render::paint(&ctx.tessellate(out.shapes.clone(), 1.0), &textures, size, 1.0, egui::Color32::from_rgb(25, 25, 25));
    let rgba: Vec<u8> = image.pixels.iter().flat_map(|p| p.to_array()).collect();
    crate::pictures::shot::save_png(&PathBuf::from(dir).join(format!("{name}_{width}.png")), size[0], size[1], &rgba).unwrap();
}
