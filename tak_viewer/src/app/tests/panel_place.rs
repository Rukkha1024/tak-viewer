use crate::app::*;
use super::support::*;
use super::graph_home::{front, near, old_settings, restarted, settle, started_with, view_menu};
use super::panel_bar::{BAR_H, PANEL_BUTTONS, press_bar};

// A panel closed in any way opens again where it was: same splits, same sizes, same tab order,
// whatever else was closed meanwhile. For all seven panels, in several arrangements.

/// Panels of a v0.101.0 window: EXPLORER | tab row over (closed GRAPH | 3D) | Labeling | Edit Tools.
const GRAPH_BESIDE_3D: &str = include_str!("old_settings/v01010_graph_beside_3d.ron");

fn arrangements() -> [(&'static str, &'static str); 3] {
    [("own", GRAPH_BESIDE_3D), ("start", "()"), ("side by side", old_settings("v0.100.0 side_by_side"))]
}

/// Arrangement and "all open" of one test. The two longest checks run as six tests side by side; every pass opens its
/// own app. A new arrangement does not compile here until it has its two passes. Add their tests below as well.
fn passes() -> [((&'static str, &'static str), bool); 6] {
    let [own, start, side_by_side] = arrangements();
    [(own, false), (own, true), (start, false), (start, true), (side_by_side, false), (side_by_side, true)]
}

type ClosePanel = fn(&egui::Context, &mut TakViewerApp, Pane, &str);

/// The top-bar button. A panel behind another tab comes to the front first.
fn by_button(ctx: &egui::Context, app: &mut TakViewerApp, pane: Pane, name: &str) {
    if !front(app, pane) { press_bar(ctx, app, name); }
    press_bar(ctx, app, name);
}

/// The × at the right end of the panel's title.
fn by_cross(ctx: &egui::Context, app: &mut TakViewerApp, pane: Pane, _: &str) {
    idle(ctx, app);
    let out = frame_with(ctx, app, vec![]);
    let title = text_rects(&out, pane.title()).into_iter().filter(|r| r.top() > BAR_H).min_by(|a, b| a.top().total_cmp(&b.top())).unwrap();
    click_at(ctx, app, egui::pos2(title.right() + 20.0, title.center().y));
    settle(ctx, app);
}

fn opened(settings: &str, all: bool) -> (egui::Context, TakViewerApp) {
    let ctx = egui::Context::default();
    let mut app = started_with(&ctx, settings);
    if all {
        for (pane, name) in PANEL_BUTTONS { if !front(&app, pane) { press_bar(&ctx, &mut app, name); } }
    }
    app.quiet();
    app.history.actions.clear();
    (ctx, app)
}

/// Each panel's rectangle and its tabs. The front tab changes: an opened panel comes to the front.
fn picture(app: &TakViewerApp) -> Vec<(Pane, egui::Rect, Vec<Pane>)> {
    PANEL_BUTTONS.iter().filter_map(|(pane, _)| {
        let (s, n, _) = app.dock.find_tab(pane)?;
        Some((*pane, app.dock[s][n].rect().unwrap(), app.dock[s][n].tabs().unwrap().to_vec()))
    }).collect()
}

#[track_caller]
fn assert_same_places(now: &TakViewerApp, before: &[(Pane, egui::Rect, Vec<Pane>)], at: &str) {
    let now = picture(now);
    assert_eq!(now.iter().map(|p| (p.0, &p.2)).collect::<Vec<_>>(), before.iter().map(|p| (p.0, &p.2)).collect::<Vec<_>>(), "{at}: tabs");
    for ((pane, a, _), (_, b, _)) in now.iter().zip(before) {
        assert!((a.min - b.min).length() <= 1.0 && (a.max - b.max).length() <= 1.0, "{at}: {pane:?} {a:?}, was {b:?}");
    }
}

#[test]
fn explorer_and_graph_buttons_in_turn_leave_the_left_side_as_it_was() {
    for (which, settings) in arrangements() {
        let (ctx, mut app) = opened(settings, false);
        let explorer = place_of(&app, Pane::Explorer);
        let strip = dock::layout_strip_rect(&app.dock).unwrap();
        if !front(&app, Pane::Graph) { press_bar(&ctx, &mut app, "Graph"); }
        let with_graph = picture(&app);
        // GRAPH, EXPLORER, EXPLORER.
        by_button(&ctx, &mut app, Pane::Explorer, "Explorer");
        assert!(!dock::has(&app.dock, Pane::Explorer));
        press_bar(&ctx, &mut app, "Explorer");
        assert_same_places(&app, &with_graph, &format!("{which}: Graph, Explorer, Explorer"));
        // EXPLORER, GRAPH, EXPLORER.
        let (ctx, mut app) = opened(settings, false);
        by_button(&ctx, &mut app, Pane::Explorer, "Explorer");
        press_bar(&ctx, &mut app, "Graph");
        press_bar(&ctx, &mut app, "Explorer");
        if which == "own" {
            assert_same_places(&app, &with_graph, "own: Explorer, Graph, Explorer");
            assert_eq!(place_of(&app, Pane::Explorer), explorer);
            assert_eq!(dock::layout_strip_rect(&app.dock).unwrap(), strip, "the tab row stays over the 3D");
        }
    }
}

#[test]
fn startup_panes_return_to_their_tab_mates_and_side_splits() {
    let (ctx, mut app) = opened("()", false);
    let start = picture(&app);
    for side in [Side::Right, Side::Left] { app.toggle_side(side); }
    assert!(picture(&app).is_empty());
    for side in [Side::Right, Side::Left] { app.toggle_side(side); }
    settle(&ctx, &mut app);
    assert_same_places(&app, &start, "side round trip");
    for (pane, name, mate) in [
        (Pane::Selected, "Marker Info", Pane::Comments),
        (Pane::Markersets, "Markersets", Pane::Labeling),
        (Pane::Anatomy, "Anatomy", Pane::EditTools),
    ] {
        assert!(!dock::has(&app.dock, pane));
        press_bar(&ctx, &mut app, name);
        assert!(front(&app, pane));
        assert_eq!(place_of(&app, pane), place_of(&app, mate));
        let with_pane = picture(&app);
        press_bar(&ctx, &mut app, name);
        assert!(!dock::has(&app.dock, pane));
        press_bar(&ctx, &mut app, name);
        assert!(front(&app, pane));
        assert_same_places(&app, &with_pane, name);
    }
}

#[test]
fn each_panel_opens_again_where_it_was_closed() {
    for (which, settings) in arrangements() {
        for all in [false, true] {
            for (pane, name) in PANEL_BUTTONS {
                for (how, close) in [("button", by_button as ClosePanel), ("x", by_cross)] {
                    for restart in [false, true] {
                        let at = format!("{which}, all open {all}: {name} by {how}, restart {restart}");
                        let (mut ctx, mut app) = opened(settings, all);
                        if !dock::has(&app.dock, pane) { continue; }
                        if !front(&app, pane) { press_bar(&ctx, &mut app, name); }
                        let (before, shape) = (picture(&app), dock::shape(&app.dock));
                        close(&ctx, &mut app, pane, name);
                        assert!(!dock::has(&app.dock, pane), "{at}: closed");
                        if restart { (ctx, app) = restarted(&mut app); }
                        press_bar(&ctx, &mut app, name);
                        assert!(front(&app, pane), "{at}: in front");
                        assert_same_places(&app, &before, &at);
                        assert_eq!(dock::shape(&app.dock), shape, "{at}: every split");
                    }
                }
            }
        }
    }
}

fn close_together_and_reopen(pass: usize) {
    let ((which, settings), all) = passes()[pass];
    let sets: [&[usize]; 7] = [&[0, 6], &[1, 3], &[0, 1], &[4, 5], &[1, 2, 3], &[0, 3, 5, 6], &[0, 1, 2, 3, 4, 5, 6]];
    for set in sets {
        let (ctx, mut app) = opened(settings, all);
        let set: Vec<_> = set.iter().map(|k| PANEL_BUTTONS[*k]).filter(|(pane, _)| dock::has(&app.dock, *pane)).collect();
        if set.is_empty() { continue; }
        for (pane, name) in &set { if !front(&app, *pane) { press_bar(&ctx, &mut app, name); } }
        let before = picture(&app);
        let n = set.len();
        for close in 0..n {
            for open in 0..n {
                for back in [false, true] {
                    let order = |from: usize, back: bool| (0..n).map(|k| set[(from + if back { n - k } else { k }) % n]).collect::<Vec<_>>();
                    let (closing, opening) = (order(close, false), order(open, back));
                    for (pane, name) in &closing { by_button(&ctx, &mut app, *pane, name); assert!(!dock::has(&app.dock, *pane)); }
                    for (_, name) in &opening { press_bar(&ctx, &mut app, name); }
                    let names = |o: &[(Pane, &str)]| o.iter().map(|p| p.1.to_owned()).collect::<Vec<_>>().join(", ");
                    assert_same_places(&app, &before, &format!("{which}, all open {all}: closed {}; opened {}", names(&closing), names(&opening)));
                }
            }
        }
    }
}

mod panels_closed_together_come_back_in_any_order {
    #[test]
    fn own() { super::close_together_and_reopen(0); }
    #[test]
    fn own_all_open() { super::close_together_and_reopen(1); }
    #[test]
    fn start() { super::close_together_and_reopen(2); }
    #[test]
    fn start_all_open() { super::close_together_and_reopen(3); }
    #[test]
    fn side_by_side() { super::close_together_and_reopen(4); }
    #[test]
    fn side_by_side_all_open() { super::close_together_and_reopen(5); }
}

#[test]
fn other_panels_keep_their_width_while_explorer_is_closed() {
    for (which, settings) in arrangements() {
        let (ctx, mut app) = opened(settings, false);
        let right: Vec<_> = picture(&app).into_iter().filter(|p| p.1.left() > app.views[0].scene_rect.right() - 1.0).collect();
        assert!(!right.is_empty());
        let scene = app.views[0].scene_rect;
        by_button(&ctx, &mut app, Pane::Explorer, "Explorer");
        if dock::has(&app.dock, Pane::Graph) && place_of(&app, Pane::Graph).right() < scene.left() + 1.0 { by_button(&ctx, &mut app, Pane::Graph, "Graph"); }
        for (pane, rect, _) in right { let now = place_of(&app, pane); assert!(near(now.left(), rect.left()) && near(now.width(), rect.width()), "{which}: {pane:?} {now:?}, was {rect:?}"); }
        assert!(app.views[0].scene_rect.left() < 2.0, "{which}: the 3D takes the room");
    }
}

#[test]
fn a_size_changed_while_a_panel_is_closed_stays() {
    let (ctx, mut app) = opened("()", false);
    by_button(&ctx, &mut app, Pane::Explorer, "Explorer");
    by_button(&ctx, &mut app, Pane::Graph, "Graph");
    let edge = place_of(&app, Pane::Labeling).left() - 0.5;
    drag(&ctx, &mut app, egui::pos2(edge, 500.0), egui::pos2(edge - 60.0, 500.0));
    settle(&ctx, &mut app);
    let labeling = place_of(&app, Pane::Labeling);
    assert!(labeling.left() < edge - 40.0);
    // Closed and opened itself, then EXPLORER back: still the new width.
    for name in ["Labeling", "Labeling", "Explorer"] { press_bar(&ctx, &mut app, name); }
    let now = place_of(&app, Pane::Labeling);
    assert!(near(now.left(), labeling.left()) && near(now.width(), labeling.width()), "{now:?}, was {labeling:?}");
    assert!(near(place_of(&app, Pane::Explorer).width(), 1600.0 * 703.0 / 3840.0), "{:?}", place_of(&app, Pane::Explorer));
}

#[test]
fn one_close_or_one_open_is_one_action() {
    for (which, settings) in arrangements() {
        for (pane, name) in PANEL_BUTTONS {
            for (how, close) in [("button", by_button as ClosePanel), ("x", by_cross)] {
                let (ctx, mut app) = opened(settings, true);
                if !front(&app, pane) { press_bar(&ctx, &mut app, name); }
                app.quiet();
                app.history.actions.clear();
                let at = format!("{which}: {name} by {how}");
                let open = dock::shape(&app.dock);
                close(&ctx, &mut app, pane, name);
                assert_eq!(app.history.actions.len(), 1, "{at}: {:?}", app.history.actions);
                press_bar(&ctx, &mut app, name);
                assert_eq!(app.history.actions.len(), 2, "{at}: {:?}", app.history.actions);
                assert_eq!(dock::shape(&app.dock), open, "{at}: opened again");
            }
        }
    }
}

/// Every panel once at most, no empty place, the tab row once.
#[track_caller]
fn assert_whole(app: &TakViewerApp, at: &str) {
    let tabs: Vec<Pane> = app.dock.iter_all_tabs().map(|(_, t)| *t).collect();
    for (pane, _) in PANEL_BUTTONS { assert!(tabs.iter().filter(|p| **p == pane).count() <= 1, "{at}: {pane:?} twice"); }
    assert_eq!(tabs.iter().filter(|p| **p == Pane::LayoutTabs).count(), 1, "{at}");
    for surface in app.dock.iter_surfaces() {
        for node in surface.iter_nodes() {
            if let Some(tabs) = node.tabs() { assert!(!tabs.is_empty(), "{at}: an empty place"); }
            if let Some(r) = node.rect().filter(|_| node.is_leaf()) { assert!(r.width() > 20.0 && r.height() > 10.0, "{at}: {:?} {r:?}", node.tabs()); }
        }
    }
}

#[test]
fn a_panel_opens_near_its_old_neighbours_after_the_others_changed() {
    // Comments never open before comes in while Labeling is closed: Labeling still goes left of Edit Tools.
    let (ctx, mut app) = opened(GRAPH_BESIDE_3D, false);
    let labeling = place_of(&app, Pane::Labeling);
    for name in ["Labeling", "Comments", "Labeling"] { press_bar(&ctx, &mut app, name); }
    let (now, tools) = (place_of(&app, Pane::Labeling), place_of(&app, Pane::EditTools));
    assert!(near(now.left(), labeling.left()) && near(now.width(), labeling.width()) && near(tools.left(), now.right()), "{now:?} {tools:?}, was {labeling:?}");
    assert_whole(&app, "Comments opened meanwhile");
    // Its neighbour moved away: EXPLORER still stands left of the 3D and of the tab row.
    let (ctx, mut app) = opened(GRAPH_BESIDE_3D, false);
    let explorer = place_of(&app, Pane::Explorer);
    press_bar(&ctx, &mut app, "Explorer");
    app.hide_pane(Pane::Labeling);
    let (node, _) = app.dock.main_surface().find_tab(&Pane::View(0)).unwrap();
    app.dock.main_surface_mut().split_below(node, 0.7, vec![Pane::Labeling]);
    settle(&ctx, &mut app);
    press_bar(&ctx, &mut app, "Explorer");
    let now = place_of(&app, Pane::Explorer);
    assert!(near(now.left(), 0.0) && near(now.top(), explorer.top()), "{now:?}, was {explorer:?}");
    assert!(dock::layout_strip_rect(&app.dock).unwrap().left() >= now.right() - 1.0, "the tab row stays right of it");
    assert_whole(&app, "Labeling moved below the 3D");
    // Its tab neighbour in another place: beside it there, in the old order.
    let (ctx, mut app) = opened(old_settings("v0.100.0 first"), false);
    press_bar(&ctx, &mut app, "Labeling");
    let loc = app.dock.find_tab(&Pane::EditTools).unwrap();
    app.dock.remove_tab(loc);
    let (node, _) = app.dock.main_surface().find_tab(&Pane::View(0)).unwrap();
    app.dock.main_surface_mut().split_below(node, 0.6, vec![Pane::EditTools]);
    settle(&ctx, &mut app);
    press_bar(&ctx, &mut app, "Labeling");
    let (s, n, _) = app.dock.find_tab(&Pane::Labeling).unwrap();
    assert_eq!(app.dock[s][n].tabs().unwrap(), &[Pane::Labeling, Pane::EditTools]);
    assert_whole(&app, "Edit Tools moved below the 3D");
}

#[test]
fn panels_in_a_window_and_in_a_3d_place_open_there_again() {
    let (ctx, mut app) = opened("()", false);
    for pane in [Pane::Labeling, Pane::EditTools, Pane::Selected] { dock::hide(&mut app.dock, pane); }
    let w = app.dock.add_window(vec![Pane::Labeling, Pane::EditTools]);
    app.dock.get_window_state_mut(w).unwrap().set_position(egui::pos2(500.0, 200.0)).set_size(egui::vec2(500.0, 400.0));
    app.dock[w].split_right(egui_dock::NodeIndex::root(), 0.6, vec![Pane::Selected]);
    settle(&ctx, &mut app);
    let before = picture(&app);
    for order in [[1, 3, 4], [4, 1, 3], [3, 4, 1]] {
        for k in order { let (pane, name) = PANEL_BUTTONS[k]; by_button(&ctx, &mut app, pane, name); }
        for k in [order[1], order[2], order[0]] { press_bar(&ctx, &mut app, PANEL_BUTTONS[k].1); }
        settle(&ctx, &mut app);
        let now = picture(&app);
        for (a, b) in now.iter().zip(&before) {
            assert_eq!((a.0, &a.2), (b.0, &b.2), "{order:?}");
            assert!((a.1.min - b.1.min).length() <= 3.0 && (a.1.size() - b.1.size()).length() <= 3.0, "{order:?}: {a:?}, was {b:?}");
        }
    }
    // A tab of the 3D's own place.
    let (ctx, mut app) = opened("()", false);
    dock::hide(&mut app.dock, Pane::Selected);
    let (node, _) = app.dock.main_surface().find_tab(&Pane::View(0)).unwrap();
    app.dock.main_surface_mut()[node].insert_tab(egui_dock::TabIndex(0), Pane::Selected);
    settle(&ctx, &mut app);
    if !front(&app, Pane::Selected) { press_bar(&ctx, &mut app, "Marker Info"); }
    let before = picture(&app);
    press_bar(&ctx, &mut app, "Marker Info");
    assert!(!dock::has(&app.dock, Pane::Selected));
    let (ctx, mut app) = restarted(&mut app);
    press_bar(&ctx, &mut app, "Marker Info");
    assert_same_places(&app, &before, "tab of the 3D place");
    assert!(front(&app, Pane::Selected));
}

#[test]
fn side_icons_and_closed_panels_do_not_disturb_each_other() {
    for (which, settings) in arrangements() {
        for side in [Side::Left, Side::Right] {
            for (pane, name) in [(Pane::Explorer, "Explorer"), (Pane::Labeling, "Labeling"), (Pane::EditTools, "Edit Tools")] {
                // Close, hide, open, show and the other ways round.
                for order in ["choS", "hcSo", "hcoS", "chSo"] {
                    let (ctx, mut app) = opened(settings, false);
                    if !front(&app, pane) { press_bar(&ctx, &mut app, name); }
                    let before = picture(&app);
                    let at = format!("{which}: {name}, {side:?}, {order}");
                    let mut gone = false;
                    for step in order.chars() {
                        match step {
                            // Already away with its side: nothing to close.
                            'c' => if dock::has(&app.dock, pane) { by_button(&ctx, &mut app, pane, name); gone = true; },
                            'o' => if gone { press_bar(&ctx, &mut app, name) },
                            // The side was only this panel: the icon has nothing to hide.
                            _ if step == 'h' && !dock::side_open(&app.dock, app.dock_area, side) => { gone = false; break; }
                            _ => {
                                app.toggle_side(side);
                                // With a panel opened there meanwhile the icon puts that one away too, as before.
                                if step == 'S' && !dock::side_open(&app.dock, app.dock_area, side) { app.toggle_side(side); }
                                settle(&ctx, &mut app);
                            }
                        }
                    }
                    if gone || order.starts_with('h') { assert_same_places(&app, &before, &at); }
                    assert_whole(&app, &at);
                }
            }
        }
    }
    // The left icon with EXPLORER closed brings it back to its place, as its button does.
    let (ctx, mut app) = opened(GRAPH_BESIDE_3D, false);
    let before = picture(&app);
    press_bar(&ctx, &mut app, "Explorer");
    app.toggle_side(Side::Left);
    settle(&ctx, &mut app);
    assert_same_places(&app, &before, "left icon");
}

#[test]
fn reset_layout_forgets_the_closed_places() {
    let (ctx, mut app) = opened(GRAPH_BESIDE_3D, false);
    for name in ["Explorer", "Labeling"] { press_bar(&ctx, &mut app, name); }
    view_menu(&ctx, &mut app, "Reset Layout");
    let fresh = opened("()", false).1;
    assert_eq!(dock::shape(&app.dock), dock::shape(&fresh.dock));
    let before = picture(&app);
    for name in ["Explorer", "Explorer", "Labeling", "Labeling"] { press_bar(&ctx, &mut app, name); }
    assert_same_places(&app, &before, "after Reset Layout");
}

fn mix_and_return(pass: usize) {
    let ((which, settings), all) = passes()[pass];
    for seed in 0..40u64 {
        let mut x = seed * 2 + 1;
        let mut roll = |n: u64| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; x % n };
        let (mut ctx, mut app) = opened(settings, all);
        let mine: Vec<_> = PANEL_BUTTONS.into_iter().filter(|(p, _)| dock::has(&app.dock, *p)).collect();
        // GRAPH's first look widens its start column: done before.
        if dock::has(&app.dock, Pane::Graph) && !front(&app, Pane::Graph) { press_bar(&ctx, &mut app, "Graph"); }
        let before = picture(&app);
        let mut did = vec![];
        for _ in 0..12 {
            let k = roll(10);
            let (pane, name) = mine[roll(mine.len() as u64) as usize];
            match k {
                0..=6 => { did.push(name.to_owned()); press_bar(&ctx, &mut app, name); }
                7 if dock::has(&app.dock, pane) => { did.push(format!("{name} x")); by_cross(&ctx, &mut app, pane, name); }
                8 => { did.push("undo".into()); undo_key(&ctx, &mut app); settle(&ctx, &mut app); }
                9 => { did.push("restart".into()); (ctx, app) = restarted(&mut app); }
                _ => {}
            }
            assert_whole(&app, &format!("{which} {all} {seed}: {did:?}"));
        }
        for (pane, name) in &mine { if !dock::has(&app.dock, *pane) { press_bar(&ctx, &mut app, name); } }
        assert_same_places(&app, &before, &format!("{which} {all} {seed}: {did:?}"));
        // With the side icons too: nothing lost, doubled or empty.
        for _ in 0..12 {
            let side = [Side::Left, Side::Bottom, Side::Right][roll(3) as usize];
            let (_, name) = PANEL_BUTTONS[roll(7) as usize];
            if roll(3) == 0 { did.push(format!("{side:?}")); app.toggle_side(side); settle(&ctx, &mut app); } else { did.push(name.into()); press_bar(&ctx, &mut app, name); }
            assert_whole(&app, &format!("{which} {all} {seed}: {did:?}"));
            let away: Vec<Pane> = app.hidden.panes().collect();
            assert!(away.iter().all(|p| !dock::has(&app.dock, *p)), "{which} {all} {seed}: {did:?}: shown and hidden");
        }
    }
}

mod any_mix_of_buttons_icons_undo_and_restarts_ends_in_the_first_arrangement {
    #[test]
    fn own() { super::mix_and_return(0); }
    #[test]
    fn own_all_open() { super::mix_and_return(1); }
    #[test]
    fn start() { super::mix_and_return(2); }
    #[test]
    fn start_all_open() { super::mix_and_return(3); }
    #[test]
    fn side_by_side() { super::mix_and_return(4); }
    #[test]
    fn side_by_side_all_open() { super::mix_and_return(5); }
}

/// Settings of v0.101.0 to v0.104.0 know GRAPH's place only; those versions read the new file too.
#[test]
fn older_and_newer_versions_read_each_others_closed_places() {
    #[derive(serde::Deserialize, Debug, PartialEq)]
    enum OldPlace {
        Docked { side: Side, share: f32, whole: dock::Place },
        Window { mates: Vec<Pane>, rect: egui::Rect },
        BesideExplorer,
    }
    #[derive(Default, serde::Deserialize)]
    #[serde(default)]
    struct Old { layout_version: u32, workspace_roots: Vec<String>, #[serde(with = "crate::model::graph_cells::value_text")] graph_place: Option<OldPlace>, layout: Option<DockState<Pane>> }

    // GRAPH closed by v0.101.0 beside the 3D opens there.
    let (ctx, mut app) = opened(GRAPH_BESIDE_3D, false);
    let explorer = place_of(&app, Pane::Explorer);
    press_bar(&ctx, &mut app, "Graph");
    assert!(near(place_of(&app, Pane::Graph).left(), explorer.right()) && place_of(&app, Pane::Explorer) == explorer);
    let open = picture(&app);
    for name in ["Labeling", "Graph", "Explorer"] { press_bar(&ctx, &mut app, name); }
    app.sync_settings();
    app.settings.workspace_roots = vec!["my-folder".into()];
    let text = ron::to_string(&app.settings).unwrap();
    let old: Old = ron::from_str(&text).unwrap();
    assert_eq!((old.layout_version, old.workspace_roots), (dock::LAYOUT_VERSION, vec!["my-folder".to_owned()]));
    assert_eq!(dock::shape(&old.layout.unwrap()), dock::shape(&app.dock));
    assert!(matches!(old.graph_place, Some(OldPlace::Docked { side: Side::Left, .. })), "{:?}", old.graph_place);
    // Back from such a version, which drops what it does not know: GRAPH still has its place.
    let at = text.find("panel_places:Some(").unwrap();
    let end = at + text[at..].find("\"),").unwrap() + 3;
    let dropped = format!("{}{}", &text[..at], &text[end..]);
    assert!(!dropped.contains("panel_places"));
    let (ctx, mut app) = opened(&dropped, false);
    press_bar(&ctx, &mut app, "Graph");
    assert!(near(place_of(&app, Pane::Graph).width(), open.iter().find(|p| p.0 == Pane::Graph).unwrap().1.width()));
    assert_whole(&app, "after an older version");
    // GRAPH in a window: one more field than those versions know.
    let (ctx, mut app) = opened("()", false);
    dock::hide(&mut app.dock, Pane::Graph);
    let w = app.dock.add_window(vec![Pane::Graph]);
    app.dock.get_window_state_mut(w).unwrap().set_position(egui::pos2(500.0, 200.0)).set_size(egui::vec2(600.0, 400.0));
    settle(&ctx, &mut app);
    press_bar(&ctx, &mut app, "Graph");
    app.sync_settings();
    let old: Old = ron::from_str(&ron::to_string(&app.settings).unwrap()).unwrap();
    assert!(matches!(old.graph_place, Some(OldPlace::Window { .. })), "{:?}", old.graph_place);
}

#[test]
fn damaged_closed_places_open_the_panel_anyway() {
    for text in [
        "([(Explorer,Docked(side:Left,share:NaN,whole:Split(across:true,fraction:NaN,parts:(Tabs(tabs:[Explorer],active:9),Editor)))),(Explorer,BesideExplorer)])",
        "([(Explorer,Docked(side:Left,share:-3.0,whole:Tabs(tabs:[View(0),LayoutTabs,Graph],active:0)))])",
        "([(Explorer,Docked(side:Right,share:inf,whole:Editor)),(Labeling,Docked(side:Left,share:0.2,whole:Editor))])",
        "([(Explorer,Window(mates:[],rect:(min:(x:NaN,y:0.0),max:(x:0.0,y:0.0)))),(View(0),BesideExplorer),(Devices,BesideExplorer)])",
        "([(Explorer,WithView(slot:200,at:99))])",
        "([(Explorer,BesideExplorer)])",
    ] {
        let settings = format!("{},panel_places:Some({text:?}))", GRAPH_BESIDE_3D.trim_end().strip_suffix(')').unwrap());
        let ctx = egui::Context::default();
        let mut parsed: Settings = ron::from_str(&settings).unwrap();
        let mut places = parsed.panel_places.take().unwrap_or_else(|| panic!("not read: {text}"));
        let mut app = started_with(&ctx, GRAPH_BESIDE_3D);
        dock::hide(&mut app.dock, Pane::Explorer);
        places.clean(&app.dock, &app.hidden);
        app.settings.panel_places = Some(places);
        settle(&ctx, &mut app);
        press_bar(&ctx, &mut app, "Explorer");
        assert!(front(&app, Pane::Explorer), "{text}");
        assert_whole(&app, text);
    }
}
