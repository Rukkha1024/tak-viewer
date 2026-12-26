use crate::app::*;
use super::support::*;

#[test]
fn a_views_own_bar_moves_only_that_view_and_its_name_tag_closes_it() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    dock::add_view(&mut app.dock, 1, dock::NOMINAL_AREA);
    for (k, name) in [(0, "a.tak"), (1, "b.tak")] {
        let (_tx, rx) = std::sync::mpsc::channel();
        app.views[k].show(views::sample_data(name, &["M"]), rx, 10 + k, 1.0, 0.0);
    }
    app.activate(0);
    frame_with(&ctx, &mut app, vec![]);
    frame_with(&ctx, &mut app, vec![]);
    // Two views side by side: narrow bars, the rightmost button is ⋯.
    let r = app.views[1].scene_rect;
    assert!(!panels::deck_is_wide(r.width()), "{r:?}");
    let dots = egui::pos2(r.right() - 6.0 - 15.0, r.bottom() + panels::TRANSPORT_TOP + 12.0);
    let out = click_at(&ctx, &mut app, dots);
    assert_eq!(app.active, 1, "pressing a view's bar chooses that view");
    let end = text_rects(&out, "⏭  Last Frame");
    assert_eq!(end.len(), 1, "⋯ opens its menu");
    click_at(&ctx, &mut app, end[0].center());
    assert_eq!(app.views[1].pb.frame, 9, "끝 in view 1's menu goes to its last frame");
    assert_eq!(app.views[0].pb.frame, 0, "view 0 does not move");
    assert!(app.views[1].pb.looping, "playback always loops");

    // The name tag's ✕ (where egui_dock's close button is under it) closes the view.
    let place = place_of(&app, Pane::View(1));
    let out = frame_with(&ctx, &mut app, vec![]);
    let name = text_rects(&out, "b.tak").into_iter().find(|t| place.contains(t.center()) && t.center().y < place.top() + dock::TAB_H);
    let name = name.expect("view 1's name tag is painted at the top of its place");
    let tab_right = 2.0 * name.center().x - place.left() + 24.0;
    click_at(&ctx, &mut app, egui::pos2(tab_right - 12.0, place.top() + dock::TAB_H / 2.0));
    assert_eq!(dock::views(&app.dock), vec![0], "✕ on the name tag closed view 1");
}

#[test]
fn a_view_dragged_onto_the_layout_tab_row_becomes_its_own_new_tab() {
    let ctx = egui::Context::default();
    let mut app = two_views(&ctx);
    let first = app.layout_tabs.active_id().unwrap();
    let tabs_before = app.layout_tabs.tabs().len();
    app.views[1].pb.set_frame(6, 0.0);
    let data = app.views[1].data.clone().unwrap();
    let tab = view_tab(&ctx, &app, 1);
    let out = frame_with(&ctx, &mut app, vec![]);
    let name = text_rects(&out, "b.tak").into_iter().find(|t| tab.contains(t.center())).expect("name tag painted");
    let strip = dock::layout_strip_rect(&app.dock).expect("the tab row is drawn");
    drag(&ctx, &mut app, name.center(), strip.center());
    frame_with(&ctx, &mut app, vec![]);
    frame_with(&ctx, &mut app, vec![]);
    assert_eq!(app.layout_tabs.tabs().len(), tabs_before + 1, "a new layout tab");
    let second = app.layout_tabs.active_id().unwrap();
    assert_ne!(second, first, "the new tab is shown");
    assert_eq!(app.open_views().len(), 1, "the new tab holds just that one view");
    let k = app.open_views()[0];
    assert_eq!(app.views[k].target(), Some(Path::new("b.tak")));
    assert!(std::sync::Arc::ptr_eq(&data, app.views[k].data.as_ref().unwrap()), "same loaded file, no reread");
    assert_eq!(app.views[k].pb.frame, 6, "the view keeps its frame");
    // v0.80.3 put the view into the tab row's own place as a second tab, 0 px high (gone).
    let (s, n, _) = app.dock.find_tab(&Pane::LayoutTabs).unwrap();
    assert_eq!(app.dock[s][n].tabs().unwrap(), &[Pane::LayoutTabs], "the tab row holds no view");
    assert!(dock::layout_strip_rect(&app.dock).is_some_and(|r| r.height() < dock::TAB_H * 2.0), "the tab row keeps one row");
    let hidden = app.layout_tabs.tab(first).unwrap().layout.as_ref().unwrap();
    assert_eq!(hidden.views.iter().filter_map(View::target).collect::<Vec<_>>(), vec![Path::new("a.tak")], "the view moved out of the first tab");
    assert!(app.history.undo.is_empty(), "moving a view is no undo step");
}

#[test]
fn a_tab_s_only_view_or_a_side_panel_dropped_on_the_tab_row_stays_where_it_was() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    let (_tx, rx) = std::sync::mpsc::channel();
    app.views[0].show(views::sample_data("a.tak", &["M"]), rx, 10, 1.0, 0.0);
    frame_with(&ctx, &mut app, vec![]);
    frame_with(&ctx, &mut app, vec![]);
    let tabs_before = app.layout_tabs.tabs().len();
    let layout = dock::editor_layout(&app.dock);
    let tab = view_tab_response(&ctx, &app, 0).rect;
    let out = frame_with(&ctx, &mut app, vec![]);
    let name = text_rects(&out, "a.tak").into_iter().find(|t| tab.contains(t.center())).expect("name tag painted");
    let strip = dock::layout_strip_rect(&app.dock).unwrap();
    drag(&ctx, &mut app, name.center(), strip.center());
    frame_with(&ctx, &mut app, vec![]);
    assert_eq!(app.layout_tabs.tabs().len(), tabs_before, "it already is a one-view tab");
    assert_eq!(app.open_views(), vec![0]);
    assert!(dock::has(&app.dock, Pane::View(0)));
    assert_eq!(dock::editor_layout(&app.dock), layout);
    let (s, n, _) = app.dock.find_tab(&Pane::LayoutTabs).unwrap();
    assert_eq!(app.dock[s][n].tabs().unwrap(), &[Pane::LayoutTabs]);
    assert!(dock::layout_strip_rect(&app.dock).is_some_and(|r| r.height() < dock::TAB_H * 2.0));
    // A side panel (Labeling) let go over the tab row also stays in its place.
    let (s, n, t) = app.dock.find_tab(&Pane::Labeling).expect("Labeling is docked");
    let id = egui::Id::new("panes").with((s, "surface")).with((n, "node")).with((t.0, "tab"));
    let labeling = ctx.read_response(id).expect("the Labeling tab was drawn").rect;
    let before = app.dock.find_tab(&Pane::Labeling);
    drag(&ctx, &mut app, labeling.center(), strip.center());
    frame_with(&ctx, &mut app, vec![]);
    assert_eq!(app.dock.find_tab(&Pane::Labeling), before);
    assert_eq!(app.layout_tabs.tabs().len(), tabs_before);
    let (s, n, _) = app.dock.find_tab(&Pane::LayoutTabs).unwrap();
    assert_eq!(app.dock[s][n].tabs().unwrap(), &[Pane::LayoutTabs]);
}
