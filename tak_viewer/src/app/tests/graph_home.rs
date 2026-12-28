use crate::app::*;
use super::support::*;
use super::panel_bar::press_bar;
use eframe::Storage;

// GRAPH beside EXPLORER: the start arrangement, where GRAPH opens again, what older settings
// keep, and when the graph floats over the 3D. All sizes at the test window's 1600 points.

/// Settings files as v0.98.1, v0.99.0 and v0.100.0 wrote them (same five arrangements each), and
/// the panels of a real user's v0.98 file.
const OLD_SETTINGS: [(&str, &str); 16] = [
    ("v0.98.1 first", include_str!("old_settings/v0981_first.ron")),
    ("v0.98.1 side_by_side", include_str!("old_settings/v0981_side_by_side.ron")),
    ("v0.98.1 windows", include_str!("old_settings/v0981_windows.ron")),
    ("v0.98.1 hidden_sides", include_str!("old_settings/v0981_hidden_sides.ron")),
    ("v0.98.1 graph_behind_explorer", include_str!("old_settings/v0981_graph_behind_explorer.ron")),
    ("v0.99.0 first", include_str!("old_settings/v0990_first.ron")),
    ("v0.99.0 side_by_side", include_str!("old_settings/v0990_side_by_side.ron")),
    ("v0.99.0 windows", include_str!("old_settings/v0990_windows.ron")),
    ("v0.99.0 hidden_sides", include_str!("old_settings/v0990_hidden_sides.ron")),
    ("v0.99.0 graph_behind_explorer", include_str!("old_settings/v0990_graph_behind_explorer.ron")),
    ("v0.100.0 first", include_str!("old_settings/v01000_first.ron")),
    ("v0.100.0 side_by_side", include_str!("old_settings/v01000_side_by_side.ron")),
    ("v0.100.0 windows", include_str!("old_settings/v01000_windows.ron")),
    ("v0.100.0 hidden_sides", include_str!("old_settings/v01000_hidden_sides.ron")),
    ("v0.100.0 graph_behind_explorer", include_str!("old_settings/v01000_graph_behind_explorer.ron")),
    ("user panels", include_str!("old_settings/v0980_user_panels.ron")),
];

#[test]
fn personal_old_settings_advice() {
    use std::fs;
    use tak_core::cli_args::CommandError;
    let dir = tak_core::test_support::TempDir::new("old_advice");
    let path = dir.join("app.ron");
    let row = dir.join("row.json");
    fs::write(&row, r#"{"key":"extra","value":["A"]}"#).unwrap();
    let args = ["set".into(),"order".into(),"--from".into(),row.display().to_string()];
    let extra = ("beside",include_str!("old_settings/v01010_graph_beside_3d.ron"));
    for (name,text) in OLD_SETTINGS.into_iter().chain([extra]) {
        let before = ron::to_string(&std::collections::BTreeMap::from([(eframe::APP_KEY,text)])).unwrap();
        fs::write(&path,&before).unwrap();
        let result = crate::command::settings::execute(&dir,&args);
        if matches!(name,"user panels" | "beside") {
            assert!(result.is_ok(),"{name}");
        } else {
            let Err(CommandError::Failure(error)) = result else { panic!("{name}") };
            assert!(error.contains("열었다가 닫고 다시"),"{name} {error}");
            assert_eq!(fs::read_to_string(&path).unwrap(),before);
        }
    }
}

pub(super) fn old_settings(name: &str) -> &'static str {
    OLD_SETTINGS.iter().find(|(n, _)| *n == name).unwrap().1
}

/// A fresh app with one take and a selected marker. Nonempty settings supply a panel fixture
/// for tests of older layouts within a run. Test actual startup separately.
pub(super) fn started_with(ctx: &egui::Context, settings: &str) -> TakViewerApp {
    let mut storage = FileLike::default();
    storage.set_string(eframe::APP_KEY, settings.to_owned());
    let mut app = TakViewerApp::build(ctx, Some(&storage), vec![], None, None);
    if settings != "()" {
        let mut fixture: Settings = ron::from_str(settings).unwrap();
        (app.dock, app.hidden) = fixture.take_layout();
        app.settings.panel_places = fixture.panel_places;
        app.settings.graph_float = fixture.graph_float;
        dock::ensure_layout_strip(&mut app.dock, 0);
    }
    // These settings name no file, so the start leaves the editor empty: the view goes back in.
    if dock::views(&app.dock).is_empty() {
        dock::set_editor_layout(&mut app.dock, &dock::EditorLayout::Leaf { slots: vec![0], active: 0 });
    }
    let (_tx, rx) = std::sync::mpsc::channel();
    app.views[0].show(views::sample_data("a.tak", &["M", "N"]), rx, 10, 1.0, 0.0);
    app.views[0].select(0, false);
    settle(ctx, &mut app);
    app
}

pub(super) fn restarted(app: &mut TakViewerApp) -> (egui::Context, TakViewerApp) {
    app.sync_settings();
    let ctx = egui::Context::default();
    let again = started_with(&ctx, &ron::to_string(&app.settings).unwrap());
    (ctx, again)
}

pub(super) fn start_with_v6_panels(ctx: &egui::Context) -> TakViewerApp {
    let settings = Settings { layout_version: 6, layout: Some(dock::v6_layout()), ..Settings::default() };
    started_with(ctx, &ron::to_string(&settings).unwrap())
}

pub(super) fn settle(ctx: &egui::Context, app: &mut TakViewerApp) {
    for _ in 0..3 { frame_with(ctx, app, vec![]); }
}

/// Click a panel's title (its dock tab).
pub(super) fn click_title(ctx: &egui::Context, app: &mut TakViewerApp, title: &str) {
    idle(ctx, app);
    let out = frame_with(ctx, app, vec![]);
    let at = text_rects(&out, title).into_iter().min_by(|a, b| a.top().total_cmp(&b.top())).unwrap_or_else(|| panic!("{title} is drawn"));
    click_at(ctx, app, at.center());
    settle(ctx, app);
}

pub(super) fn view_menu(ctx: &egui::Context, app: &mut TakViewerApp, item: &str) {
    idle(ctx, app);
    let out = frame_with(ctx, app, vec![]);
    let out = click_at(ctx, app, text_rects(&out, "View")[0].center());
    // The menu is painted last, over panel texts of the same name.
    let at = text_rects(&out, item).last().unwrap_or_else(|| panic!("no {item} in the View menu")).center();
    click_at(ctx, app, at);
    // The menu stays open after a check box: a click on the empty top bar (between the panel
    // buttons and the side icons) closes it.
    click_at(ctx, app, egui::pos2(800.0, 10.0));
    settle(ctx, app);
}

pub(super) fn near(a: f32, b: f32) -> bool { (a - b).abs() <= 2.0 }

fn box_shown(app: &TakViewerApp) -> bool { app.views[0].graph_rect.is_some() }

pub(super) fn front(app: &TakViewerApp, pane: Pane) -> bool {
    app.dock.find_tab(&pane).is_some_and(|(s, n, t)| matches!(&app.dock[s][n], egui_dock::Node::Leaf { active, .. } if *active == t))
}

fn close_graph_tab(ctx: &egui::Context, app: &mut TakViewerApp) {
    idle(ctx, app);
    let out = frame_with(ctx, app, vec![]);
    let title = text_rects(&out, "GRAPH")[0];
    click_at(ctx, app, egui::pos2(title.right() + 20.0, title.center().y));
    settle(ctx, app);
    assert!(!dock::has(&app.dock, Pane::Graph), "× closes GRAPH");
}

#[test]
fn fresh_layout_shows_graph_below_explorer_and_reopens_at_the_same_width() {
    let ctx = egui::Context::default();
    let mut app = started_with(&ctx, "()");
    let explorer = place_of(&app, Pane::Explorer);
    let graph = place_of(&app, Pane::Graph);
    let labels = place_of(&app, Pane::Labeling);
    let scene = app.views[0].scene_rect;
    assert!(front(&app, Pane::Explorer) && front(&app, Pane::Graph) && !box_shown(&app));
    assert!(near(explorer.bottom(), graph.top()) && near(graph.width(), 1600.0 * 703.0 / 3840.0));
    let shape = dock::shape(&app.dock);
    app.quiet();
    let acts = app.history.actions.len();
    press_bar(&ctx, &mut app, "Graph");
    assert!(!dock::has(&app.dock, Pane::Graph));
    assert_eq!(app.views[0].scene_rect, scene);
    press_bar(&ctx, &mut app, "Graph");
    assert!(front(&app, Pane::Graph));
    assert_eq!(dock::shape(&app.dock), shape);
    assert_eq!(place_of(&app, Pane::Graph), graph);
    assert_eq!(place_of(&app, Pane::Labeling), labels);
    assert_eq!(app.history.actions.len(), acts + 2);
}

#[test]
fn starting_column_of_a_v6_panel_fixture_still_widens_on_first_look() {
    let ctx = egui::Context::default();
    let mut app = start_with_v6_panels(&ctx);
    assert!(front(&app, Pane::Explorer) && !front(&app, Pane::Graph));
    let right = place_of(&app, Pane::Labeling);
    app.quiet();
    let actions = app.history.actions.len();
    click_title(&ctx, &mut app, "GRAPH");
    assert!(near(place_of(&app, Pane::Graph).width(), 480.0));
    assert!(near(place_of(&app, Pane::Labeling).left(), right.left()));
    assert!(near(app.views[0].scene_rect.height(), 772.0) && near(app.views[0].scene_rect.width(), 730.0));
    assert_eq!(app.history.actions.len(), actions + 1);
    let shape = dock::shape(&app.dock);
    click_title(&ctx, &mut app, "EXPLORER");
    assert!(near(place_of(&app, Pane::Explorer).width(), 480.0));
    click_title(&ctx, &mut app, "GRAPH");
    assert_eq!(dock::shape(&app.dock), shape);
}

#[test]
fn a_start_column_sized_by_hand_keeps_its_size_when_graph_is_clicked() {
    let ctx = egui::Context::default();
    let mut app = start_with_v6_panels(&ctx);
    let edge = place_of(&app, Pane::Explorer).right() + 0.5;
    drag(&ctx, &mut app, egui::pos2(edge, 500.0), egui::pos2(edge + 40.0, 500.0));
    settle(&ctx, &mut app);
    let width = place_of(&app, Pane::Explorer).width();
    assert!(width > 330.0, "{width}");
    click_title(&ctx, &mut app, "GRAPH");
    assert!(front(&app, Pane::Graph) && place_of(&app, Pane::Graph).width() == width);
}

#[test]
fn version_four_docks_load_with_every_split_unchanged() {
    for (name, text) in OLD_SETTINGS {
        assert!(text.contains("layout_version:4,") && !text.contains("graph_place"), "{name}");
        let saved: Settings = ron::from_str(text).unwrap_or_else(|e| panic!("{name}: {e}"));
        let mut layout = saved.layout.clone().unwrap();
        let mut loading = saved.clone();
        let (dock, hidden) = loading.take_layout();
        layout.translations = dock.translations.clone();
        // Devices is the one panel that goes; without GRAPH anywhere its tab waits behind EXPLORER.
        if dock::has(&layout, Pane::Devices) {
            dock::hide(&mut layout, Pane::Devices);
            if !dock::has(&layout, Pane::Graph) {
                let (node, _) = layout.main_surface().find_tab(&Pane::Explorer).unwrap();
                if let egui_dock::Node::Leaf { tabs, .. } = &mut layout.main_surface_mut()[node] { tabs.push(Pane::Graph); }
            }
        }
        assert_eq!(ron::to_string(&dock).unwrap(), ron::to_string(&layout).unwrap(), "{name}: every panel and window as read");
        assert_eq!(hidden, saved.hidden, "{name}");
        assert_eq!(loading.graph_float, saved.graph_float, "{name}");
        assert_eq!(loading.layout_version, dock::LAYOUT_VERSION);
        // Drawn, saved and started again.
        let ctx = egui::Context::default();
        let mut app = started_with(&ctx, text);
        for round in 0..2 {
            assert_eq!(dock::shape(&app.dock), dock::shape(&layout), "{name}, start {round}");
            assert_eq!(app.hidden, saved.hidden, "{name}, start {round}");
            assert!(app.history.actions.is_empty(), "{name}: {:?}", app.history.actions);
            app = restarted(&mut app).1;
        }
        for (side, stash) in [(Side::Right, &saved.hidden.right), (Side::Bottom, &saved.hidden.bottom)] {
            if stash.is_some() { app.toggle_side(side); }
        }
        if name.ends_with("hidden_sides") {
            let whole = old_settings(&name.replace("hidden_sides", "side_by_side"));
            let whole: Settings = ron::from_str(whole).unwrap();
            // Older versions did not remember the splits of a hidden side.
            if name.starts_with("v0.100") {
                assert_eq!(dock::shape(&app.dock), dock::shape(&whole.layout.unwrap()), "{name}: hidden sides come back");
            }
            assert_eq!(app.hidden, dock::Hidden::default());
        }
    }
}

#[test]
fn a_graph_tab_of_an_older_layout_changes_no_size_when_clicked() {
    let ctx = egui::Context::default();
    let mut app = started_with(&ctx, old_settings("v0.100.0 graph_behind_explorer"));
    let scene = app.views[0].scene_rect;
    click_title(&ctx, &mut app, "GRAPH");
    assert!(front(&app, Pane::Graph));
    assert_eq!(app.views[0].scene_rect, scene);
}

#[test]
fn opening_graph_widens_a_narrow_explorer_column_once() {
    let ctx = egui::Context::default();
    let mut app = started_with(&ctx, old_settings("v0.100.0 first"));
    assert!(front(&app, Pane::Explorer) && front(&app, Pane::Selected) && !dock::has(&app.dock, Pane::Devices));
    let right = place_of(&app, Pane::Labeling);
    app.quiet();
    let n = app.history.actions.len();
    press_bar(&ctx, &mut app, "Graph");
    let graph = place_of(&app, Pane::Graph);
    assert!(front(&app, Pane::Graph) && graph == place_of(&app, Pane::Explorer) && near(graph.width(), 480.0), "{graph:?}");
    assert!(near(place_of(&app, Pane::Labeling).left(), right.left()));
    assert_eq!(app.history.actions.len(), n + 1, "{:?}", app.history.actions);
    // Made narrower by hand with GRAPH open: that is its width from now on.
    let edge = place_of(&app, Pane::Graph).right() + 0.5;
    drag(&ctx, &mut app, egui::pos2(edge, 500.0), egui::pos2(edge - 100.0, 500.0));
    settle(&ctx, &mut app);
    let width = place_of(&app, Pane::Graph).width();
    assert!(width < 400.0, "{width}");
    close_graph_tab(&ctx, &mut app);
    press_bar(&ctx, &mut app, "Graph");
    assert!(near(place_of(&app, Pane::Graph).width(), width));
}

#[test]
fn the_tab_put_in_for_devices_widens_on_its_first_look_only() {
    let ctx = egui::Context::default();
    let mut app = started_with(&ctx, old_settings("v0.100.0 first"));
    let scene = app.views[0].scene_rect;
    assert!(near(scene.width(), 906.0) && box_shown(&app), "nothing smaller, the box stays: {scene:?}");
    // Not looked at yet: closing it or a restart leaves the first look for later.
    app = restarted(&mut app).1;
    close_graph_tab(&ctx, &mut app);
    let (ctx, mut app) = restarted(&mut app);
    press_bar(&ctx, &mut app, "Graph");
    assert!(near(place_of(&app, Pane::Graph).width(), 480.0));

    let ctx = egui::Context::default();
    let mut app = started_with(&ctx, old_settings("v0.100.0 first"));
    app.quiet();
    let n = app.history.actions.len();
    click_title(&ctx, &mut app, "GRAPH");
    assert!(near(place_of(&app, Pane::Graph).width(), 480.0));
    assert_eq!(app.history.actions.len(), n + 1, "{:?}", app.history.actions);
    // After the first look the size is the user's.
    let edge = place_of(&app, Pane::Graph).right() + 0.5;
    drag(&ctx, &mut app, egui::pos2(edge, 500.0), egui::pos2(edge - 100.0, 500.0));
    settle(&ctx, &mut app);
    let width = place_of(&app, Pane::Graph).width();
    click_title(&ctx, &mut app, "EXPLORER");
    click_title(&ctx, &mut app, "GRAPH");
    assert_eq!(place_of(&app, Pane::Graph).width(), width);
}

#[test]
fn opening_graph_in_the_users_own_panels_takes_room_from_the_3d_only() {
    let mut settings: Settings = ron::from_str(old_settings("user panels")).unwrap();
    let (mut dock, _) = settings.take_layout();
    let area = egui::Rect::from_min_max(egui::pos2(0.0, 24.0), egui::pos2(2752.0, 1066.8));
    let widths = |d: &DockState<Pane>| {
        fn walk(d: &DockState<Pane>, at: egui_dock::NodeIndex, w: f32, out: &mut Vec<(Pane, f32)>) {
            match &d.main_surface()[at] {
                egui_dock::Node::Horizontal { fraction, .. } => { walk(d, at.left(), w * fraction, out); walk(d, at.right(), w * (1.0 - fraction), out); }
                egui_dock::Node::Vertical { .. } => { walk(d, at.left(), w, out); walk(d, at.right(), w, out); }
                node => out.extend(node.tabs().unwrap_or_default().iter().map(|p| (*p, w))),
            }
        }
        let mut out = vec![];
        walk(d, egui_dock::NodeIndex::root(), 2752.0, &mut out);
        out.into_iter().collect::<std::collections::HashMap<_, _>>()
    };
    let before = widths(&dock);
    dock::Places::default().open(&mut dock, &mut dock::Hidden::default(), Pane::Graph, area);
    let after = widths(&dock);
    assert!((after[&Pane::Explorer] - 480.0).abs() < 0.1 && after[&Pane::Graph] == after[&Pane::Explorer]);
    for pane in [Pane::Labeling, Pane::EditTools] { assert!((after[&pane] - before[&pane]).abs() < 0.1, "{pane:?}"); }
    let given = 480.0 - before[&Pane::Explorer];
    assert!((before[&Pane::View(0)] - after[&Pane::View(0)] - given).abs() < 0.1);
}

#[test]
fn graph_reopens_where_it_was_closed() {
    type Move = fn(&mut DockState<Pane>);
    let left: Move = |_| {};
    let bottom: Move = |d| {
        let (node, _) = d.main_surface().find_tab(&Pane::View(0)).unwrap();
        d.main_surface_mut().split_below(node, 0.6, vec![Pane::Graph]);
    };
    let right: Move = |d| {
        let (node, _) = d.main_surface().find_tab(&Pane::Labeling).unwrap();
        d.main_surface_mut().split_below(node, 0.35, vec![Pane::Graph]);
    };
    let right_tab: Move = |d| {
        let (node, _) = d.main_surface().find_tab(&Pane::Comments).unwrap();
        d.main_surface_mut()[node].insert_tab(egui_dock::TabIndex(1), Pane::Graph);
        if let egui_dock::Node::Leaf { active, .. } = &mut d.main_surface_mut()[node] { *active = egui_dock::TabIndex(1); }
    };
    let window: Move = |d| {
        let w = d.add_window(vec![Pane::Graph]);
        d.get_window_state_mut(w).unwrap().set_position(egui::pos2(500.0, 200.0)).set_size(egui::vec2(600.0, 400.0));
    };
    type Close = fn(&egui::Context, &mut TakViewerApp);
    let by_x: Close = |c, a| close_graph_tab(c, a);
    let by_button: Close = |c, a| press_bar(c, a, "Graph");
    for (name, place) in [("left", left), ("bottom", bottom), ("right", right), ("right tab", right_tab), ("window", window)] {
        for (how, close) in [("x", by_x), ("button", by_button)] {
            for restart in [false, true] {
                let at = format!("{name}, closed by {how}, restart {restart}");
                let mut ctx = egui::Context::default();
                let mut app = started_with(&ctx, "()");
                app.set_graph_float(false);
                if name != "left" {
                    dock::hide(&mut app.dock, Pane::Graph);
                    place(&mut app.dock);
                }
                settle(&ctx, &mut app);
                app.quiet();
                let rect = |app: &TakViewerApp| {
                    let (s, n, _) = app.dock.find_tab(&Pane::Graph).unwrap();
                    (s, app.dock[s][n].rect().unwrap())
                };
                let (shape, before) = (dock::shape(&app.dock), rect(&app));
                close(&ctx, &mut app);
                assert!(!dock::has(&app.dock, Pane::Graph), "{at}");
                if restart { (ctx, app) = restarted(&mut app); }
                press_bar(&ctx, &mut app, "Graph");
                assert!(front(&app, Pane::Graph), "{at}");
                let after = rect(&app);
                assert_eq!(after.0, before.0, "{at}");
                assert!((after.1.min - before.1.min).length() <= 2.0 && (after.1.max - before.1.max).length() <= 2.0, "{at}: {after:?} != {before:?}");
                if name != "window" { assert_eq!(dock::shape(&app.dock), shape, "{at}: every split and tab order"); }
            }
        }
    }
}

#[test]
fn graph_hidden_with_a_side_opens_from_its_button_on_that_side() {
    let ctx = egui::Context::default();
    let mut app = started_with(&ctx, old_settings("v0.100.0 hidden_sides"));
    let mut whole: Settings = ron::from_str(old_settings("v0.100.0 side_by_side")).unwrap();
    let (whole, _) = whole.take_layout();
    press_bar(&ctx, &mut app, "Graph");
    assert!(app.hidden.bottom.is_none() && app.hidden.right.is_some());
    assert!(dock::side_open(&app.dock, app.dock_area, Side::Bottom));
    app.toggle_side(Side::Right);
    assert_eq!(dock::shape(&app.dock), dock::shape(&whole));
}

#[test]
fn graph_goes_to_its_old_side_when_the_other_panels_changed() {
    let ctx = egui::Context::default();
    let mut app = started_with(&ctx, old_settings("v0.100.0 side_by_side"));
    let before = place_of(&app, Pane::Graph);
    app.show_pane(Pane::Graph);
    app.hide_pane(Pane::Graph);
    // Labeling goes under EXPLORER: the window is another one now.
    app.hide_pane(Pane::Labeling);
    let (node, _) = app.dock.main_surface().find_tab(&Pane::Explorer).unwrap();
    app.dock.main_surface_mut().split_below(node, 0.5, vec![Pane::Labeling]);
    settle(&ctx, &mut app);
    app.set_graph_float(false);
    settle(&ctx, &mut app);
    let after = place_of(&app, Pane::Graph);
    assert!(near(after.height(), before.height()) && near(after.left(), app.views[0].scene_rect.left()), "{after:?} {before:?}");
    // Its old tab neighbours, wherever they are now.
    let mut app = start_with_v6_panels(&ctx);
    app.set_graph_float(false);
    app.hide_pane(Pane::Graph);
    app.hide_pane(Pane::Explorer);
    let (node, _) = app.dock.main_surface().find_tab(&Pane::Labeling).unwrap();
    app.dock.main_surface_mut().split_below(node, 0.5, vec![Pane::Explorer]);
    settle(&ctx, &mut app);
    let scene = app.views[0].scene_rect;
    app.set_graph_float(false);
    settle(&ctx, &mut app);
    assert_eq!(place_of(&app, Pane::Graph), place_of(&app, Pane::Explorer));
    assert_eq!(app.views[0].scene_rect, scene, "a tab on the right changes no size");
}

#[test]
fn graph_comes_back_to_its_place_and_reset_layout_forgets_it() {
    let ctx = egui::Context::default();
    let mut app = started_with(&ctx, old_settings("v0.100.0 side_by_side"));
    let shape = dock::shape(&app.dock);
    close_graph_tab(&ctx, &mut app);
    let place = app.settings.panel_places.clone();
    assert!(place.as_ref().is_some_and(|p| p.get(Pane::Graph).is_some()));
    press_bar(&ctx, &mut app, "Graph");
    assert_eq!(dock::shape(&app.dock), shape);
    close_graph_tab(&ctx, &mut app);
    assert_eq!(app.settings.panel_places, place);
    app.settings.label_split = 0.41;
    view_menu(&ctx, &mut app, "Reset Layout");
    assert!(app.settings.panel_places.is_none() && app.settings.graph_float);
    assert_eq!(app.settings.label_split, crate::ui::labeling::DEFAULT_SPLIT);
    assert!(near(place_of(&app, Pane::Explorer).width(), 1600.0 * 703.0 / 3840.0));
    assert!(front(&app, Pane::Graph) && !box_shown(&app));
}

#[test]
fn box_shows_while_explorer_is_in_front_and_hides_while_graph_is() {
    let ctx = egui::Context::default();
    let mut app = start_with_v6_panels(&ctx);
    assert!(app.settings.graph_float && box_shown(&app), "the old tab fixture starts with the box");
    click_title(&ctx, &mut app, "GRAPH");
    assert!(!box_shown(&app));
    let (_, mut again) = restarted(&mut app);
    assert!(front(&again, Pane::Graph) && !box_shown(&again) && again.settings.graph_float, "restart with GRAPH in front");
    let ctx = egui::Context::default();
    settle(&ctx, &mut again);
    let mut app = again;
    click_title(&ctx, &mut app, "EXPLORER");
    assert!(box_shown(&app));
    let (_, again) = restarted(&mut app);
    assert!(dock::has(&again.dock, Pane::Graph) && box_shown(&again), "restart with EXPLORER in front");
    // Hidden with its side, or closed: not in front, so the box is there.
    click_title(&ctx, &mut app, "GRAPH");
    app.toggle_side(Side::Left);
    settle(&ctx, &mut app);
    assert!(box_shown(&app));
    app.toggle_side(Side::Left);
    settle(&ctx, &mut app);
    assert!(!box_shown(&app));
}

#[test]
fn the_top_bar_opens_and_closes_graph_and_the_view_menu_floats_it() {
    let ctx = egui::Context::default();
    let mut app = start_with_v6_panels(&ctx);
    press_bar(&ctx, &mut app, "Graph");
    assert!(front(&app, Pane::Graph) && !app.settings.graph_float, "behind EXPLORER: the button shows it");
    click_title(&ctx, &mut app, "EXPLORER");
    assert!(!box_shown(&app), "the panel was chosen, so no box");
    view_menu(&ctx, &mut app, "Float Graph");
    assert!(box_shown(&app) && front(&app, Pane::Explorer) && dock::has(&app.dock, Pane::Graph));
    click_title(&ctx, &mut app, "GRAPH");
    view_menu(&ctx, &mut app, "Float Graph");
    assert!(box_shown(&app) && front(&app, Pane::Explorer), "in front with the box on: floats at once");
    view_menu(&ctx, &mut app, "Float Graph");
    assert!(!box_shown(&app) && front(&app, Pane::Graph));
    press_bar(&ctx, &mut app, "Graph");
    assert!(!dock::has(&app.dock, Pane::Graph));
}

#[test]
fn float_graph_button_during_dock_drawing_adds_one_action() {
    for alone in [false, true] {
        let ctx = egui::Context::default();
        let mut app = if alone { started_with(&ctx, old_settings("v0.100.0 side_by_side")) } else { start_with_v6_panels(&ctx) };
        app.set_graph_float(false);
        settle(&ctx, &mut app);
        app.quiet();
        app.history.actions.clear();
        let place = place_of(&app, Pane::Graph);
        let out = frame_with(&ctx, &mut app, vec![]);
        let button = text_rects(&out, "Float Graph").into_iter().find(|r| place.contains(r.center())).unwrap();
        click_at(&ctx, &mut app, button.center());
        idle(&ctx, &mut app);
        assert!(app.settings.graph_float && box_shown(&app));
        assert_eq!(dock::has(&app.dock, Pane::Graph), !alone, "closes only when it has no tab neighbour");
        assert_eq!(app.history.actions.len(), 1, "{:?}", app.history.actions);
    }
}

#[test]
fn ctrl_j_and_ctrl_b_open_no_second_graph_and_nothing_uninvited() {
    let ctx = egui::Context::default();
    // GRAPH is a tab on the left: nothing for the bottom.
    let mut app = started_with(&ctx, "()");
    let shape = dock::shape(&app.dock);
    app.toggle_side(Side::Bottom);
    assert_eq!(dock::shape(&app.dock), shape);
    // An older layout without GRAPH: Ctrl+J opens it below, as before.
    let mut app = started_with(&ctx, old_settings("user panels"));
    app.toggle_side(Side::Bottom);
    settle(&ctx, &mut app);
    assert!(place_of(&app, Pane::Graph).top() > app.views[0].scene_rect.bottom() - 1.0);
    // Ctrl+B with nothing on the left brings EXPLORER only.
    let mut app = started_with(&ctx, old_settings("user panels"));
    app.hide_pane(Pane::Explorer);
    app.toggle_side(Side::Left);
    assert!(dock::has(&app.dock, Pane::Explorer) && !dock::has(&app.dock, Pane::Graph));
}

#[test]
fn older_versions_read_settings_with_a_remembered_graph_place() {
    /// v0.100.0 has no such field and passes it over.
    #[derive(serde::Deserialize)]
    #[serde(default)]
    struct Old { layout: Option<DockState<Pane>>, layout_version: u32, graph_float: bool, workspace_roots: Vec<String> }
    impl Default for Old {
        fn default() -> Self { Old { layout: None, layout_version: 0, graph_float: true, workspace_roots: vec![] } }
    }
    let ctx = egui::Context::default();
    let mut app = started_with(&ctx, old_settings("v0.100.0 side_by_side"));
    app.hide_pane(Pane::Graph);
    app.sync_settings();
    app.settings.workspace_roots = vec!["my-folder".into()];
    let text = ron::to_string(&app.settings).unwrap();
    assert!(text.contains("graph_place"));
    let old: Old = ron::from_str(&text).unwrap();
    assert_eq!((old.workspace_roots, old.layout_version, old.graph_float), (vec!["my-folder".to_owned()], dock::LAYOUT_VERSION, false));
    assert_eq!(dock::shape(&old.layout.unwrap()), dock::shape(&app.dock));
}
