use super::*;

#[test]
fn four_tabbed_files_share_one_visible_view() {
    let mut tabs = DockState::new((0..4).map(Pane::View).collect());
    assert_eq!(visible_view_count(&tabs), 1);
    tabs.main_surface_mut().split_right(NodeIndex::root(), 0.5, vec![Pane::Graph]);
    assert_eq!(visible_view_count(&tabs), 1);
    assert_eq!(visible_view_count(&default_layout_for(&[0, 1, 2, 3])), 4);
}

#[test]
fn editor_layout_round_trip_keeps_split_and_the_surrounding_panels() {
    let original = default_layout_for(&[0, 1, 2]);
    let layout = editor_layout(&original);
    let mut another = default_layout_for(&[3]);
    show(&mut another, Pane::Graph);
    set_editor_layout(&mut another, &layout);
    assert_eq!(editor_layout(&another), layout);
    assert_eq!(views(&another), vec![0, 1, 2]);
    for pane in [Pane::Explorer, Pane::Labeling, Pane::EditTools, Pane::Comments, Pane::Graph] {
        assert!(has(&another, pane), "panel {pane:?} must remain");
    }
    set_editor_layout(&mut another, &EditorLayout::Empty);
    assert!(views(&another).is_empty());
    assert!(has(&another, Pane::Empty));
    assert!(has(&another, Pane::Graph));
}

#[test]
fn editor_layout_keeps_views_that_share_a_leaf() {
    let mut original = default_layout_for(&[0]);
    let (node, _) = original.main_surface().find_tab(&Pane::View(0)).unwrap();
    if let Node::Leaf { tabs, active, .. } = &mut original.main_surface_mut()[node] {
        tabs.push(Pane::View(2));
        *active = TabIndex(1);
    }
    let layout = editor_layout(&original);
    let mut another = default_layout_for(&[1]);
    set_editor_layout(&mut another, &layout);
    assert_eq!(editor_layout(&another), layout);
    assert_eq!(views(&another), vec![0, 2]);
}

fn order(p: &Pane) -> usize {
    match p {
        Pane::View(k) => usize::from(*k),
        other => 10 + Pane::PANELS.iter().position(|q| q == other).unwrap_or(9),
    }
}

fn tabs(d: &DockState<Pane>) -> Vec<Pane> {
    let mut v: Vec<Pane> = d.iter_all_tabs().map(|(_, t)| *t).collect();
    v.sort_by_key(order);
    v
}

fn all(views: &[u8]) -> Vec<Pane> {
    views.iter().map(|&k| Pane::View(k)).chain(Pane::PANELS).filter(|p| !matches!(p, Pane::Selected | Pane::Markersets | Pane::Anatomy)).collect()
}

#[test]
fn the_comments_pane_opens_as_a_tab_next_to_the_selected_marker_and_reads_back() {
    let mut d = v6_layout();
    assert!(!has(&d, Pane::Comments), "not in the first arrangement");
    show(&mut d, Pane::Comments);
    let s = d.main_surface();
    let (node, _) = s.find_tab(&Pane::Selected).unwrap();
    assert_eq!(s[node].tabs(), Some([Pane::Selected, Pane::Comments].as_slice()), "a tab of the selected marker's place, in front");
    assert!(matches!(&s[node], Node::Leaf { active, .. } if active.0 == 1), "shown in front");
    let text = ron::to_string(&d).unwrap();
    let back: DockState<Pane> = ron::from_str(&text).unwrap();
    assert!(has(&back, Pane::Comments) && tabs(&back) == tabs(&d));
    // Toggling the right side hides it with its place and brings it back.
    let mut hidden = Hidden::default();
    toggle_side(&mut d, &mut hidden, NOMINAL_AREA, Side::Right);
    assert!(!has(&d, Pane::Comments));
    toggle_side(&mut d, &mut hidden, NOMINAL_AREA, Side::Right);
    assert!(has(&d, Pane::Comments));
}

/// Rectangle of the place a pane is in.
fn rect_of(d: &DockState<Pane>, pane: Pane) -> Rect {
    let s = d.main_surface();
    let (node, _) = s.find_tab(&pane).expect("pane is in the main window");
    leaf_rects(s, NOMINAL_AREA).into_iter().find(|(n, _)| *n == node).unwrap().1
}

#[test]
fn a_dropped_file_goes_into_the_middle_or_beside_on_that_side() {
    let r = Rect::from_min_size(pos2(100.0, 50.0), egui::vec2(400.0, 300.0));
    let at = |fx: f32, fy: f32| drop_zone(r, r.lerp_inside(egui::vec2(fx, fy)));
    assert_eq!(at(0.5, 0.5), DropZone::Center);
    assert_eq!(at(0.3, 0.7), DropZone::Center);
    assert_eq!(at(0.05, 0.5), DropZone::Left);
    assert_eq!(at(0.1, 0.2), DropZone::Left, "corner: the nearer edge along the diagonal");
    assert_eq!(at(0.95, 0.4), DropZone::Right);
    assert_eq!(at(0.5, 0.05), DropZone::Above);
    assert_eq!(at(0.6, 0.97), DropZone::Below);
    assert_eq!(drop_preview(r, DropZone::Center), r);
    assert_eq!(drop_preview(r, DropZone::Left), Rect::from_min_max(r.min, pos2(300.0, 350.0)));
    assert_eq!(drop_preview(r, DropZone::Below), Rect::from_min_max(pos2(100.0, 200.0), r.max));
}

#[test]
fn a_view_dropped_beside_another_takes_half_of_its_place_on_that_side() {
    for zone in [DropZone::Left, DropZone::Right, DropZone::Above, DropZone::Below] {
        let mut d = default_layout_for(&[0]);
        assert!(add_view_at(&mut d, 1, 0, zone));
        let v = view_rects(&d, NOMINAL_AREA);
        assert_eq!(v.len(), 2);
        let (r0, r1) = (v[0].1, v[1].1);
        let ok = match zone {
            DropZone::Left => r1.right() <= r0.left() + 0.5 && (r1.top() - r0.top()).abs() < 0.5,
            DropZone::Right => r1.left() >= r0.right() - 0.5 && (r1.top() - r0.top()).abs() < 0.5,
            DropZone::Above => r1.bottom() <= r0.top() + 0.5 && (r1.left() - r0.left()).abs() < 0.5,
            DropZone::Below => r1.top() >= r0.bottom() - 0.5 && (r1.left() - r0.left()).abs() < 0.5,
            DropZone::Center => false,
        };
        assert!(ok, "{zone:?}: {r0:?} {r1:?}");
        assert!((r0.area() - r1.area()).abs() < 2.0, "{zone:?}: halves");
        assert_eq!(d.find_active_focused().map(|(_, t)| *t), Some(Pane::View(1)));
        assert!(!add_view_at(&mut d, 1, 0, DropZone::Left), "a view already shown is not added again");
    }
    let mut d = default_layout_for(&[0]);
    assert!(!add_view_at(&mut d, 1, 0, DropZone::Center));
    assert!(!add_view_at(&mut d, 1, 3, DropZone::Left), "no such view");
    assert_eq!(views(&d), vec![0]);
}

#[test]
fn only_a_view_alone_in_its_place_gets_a_name_tag() {
    let mut views = lone_views(&default_layout_for(&[0, 1, 2]));
    views.sort();
    assert_eq!(views, vec![0, 1, 2], "every view of the first arrangement is alone");
    assert_eq!(lone_views(&scene_only(3)), vec![3]);
    // A pane dragged into a view's place: that place keeps its tab row.
    let shared = DockState::new(vec![Pane::View(0), Pane::Labels]);
    assert!(lone_views(&shared).is_empty());
}

#[test]
fn default_layout_has_every_pane_once_and_3d_in_main_window() {
    let mut d = default_layout();
    assert_eq!(tabs(&d), all(&[0]));
    assert!(has(&d, Pane::Graph) && graph_in_front(&d), "GRAPH is shown under Explorer");
    assert!(d.find_main_surface_tab(&Pane::View(0)).is_some());
    assert_eq!(d.find_active_focused().map(|(_, t)| *t), Some(Pane::View(0)));
}

#[test]
fn default_layout_is_the_vs_code_arrangement() {
    let d = default_layout();
    let view = rect_of(&d, Pane::View(0));
    let (explorer, graph) = (rect_of(&d, Pane::Explorer), rect_of(&d, Pane::Graph));
    let (labels, edit, comments) = (rect_of(&d, Pane::Labeling), rect_of(&d, Pane::EditTools), rect_of(&d, Pane::Comments));
    assert_eq!(explorer.bottom(), graph.top());
    assert_eq!(explorer.union(graph).right(), view.left());
    assert_eq!(labels.right(), edit.left());
    let upper_right = labels.union(edit);
    assert_eq!((upper_right.left(), upper_right.bottom(), upper_right.right()), (comments.left(), comments.top(), comments.right()));
    assert_eq!(labels.left(), view.right());
    for (actual, expected) in [
        (explorer.width(), NOMINAL_AREA.width() * 703.0 / 3840.0),
        (explorer.height(), NOMINAL_AREA.height() * 0.5),
        (comments.width(), NOMINAL_AREA.width() * 941.0 / 3840.0),
        (labels.width(), comments.width() * 517.0 / 941.0),
        (labels.height(), NOMINAL_AREA.height() * 1412.0 / 1998.0),
    ] { assert!((actual - expected).abs() < 0.001, "{actual} vs {expected}"); }
    assert!(!has(&d, Pane::Devices) && !Pane::PANELS.contains(&Pane::Devices), "Devices is part of GRAPH");
    assert_eq!(view.height(), NOMINAL_AREA.height(), "nothing below the 3D view: it is as high as the window");
    assert!(side_open(&d, NOMINAL_AREA, Side::Left) && side_open(&d, NOMINAL_AREA, Side::Right) && !side_open(&d, NOMINAL_AREA, Side::Bottom));
    // GRAPH below the views, as older versions had it.
    let mut d = d;
    graph_below(&mut d);
    let (view, graph) = (rect_of(&d, Pane::View(0)), rect_of(&d, Pane::Graph));
    assert!(graph.top() >= view.bottom() - 0.5 && graph.left() == view.left() && graph.right() == view.right(), "panel below the views only");
    assert!(side_open(&d, NOMINAL_AREA, Side::Bottom));
}

#[test]
fn sanitize_repairs_missing_3d_and_duplicates() {
    let no_scene = DockState::new(vec![Pane::Labels]);
    assert_eq!(tabs(&sanitize(no_scene)), all(&[0]));
    let twice = DockState::new(vec![Pane::View(0), Pane::Labels, Pane::Labels]);
    assert_eq!(tabs(&sanitize(twice)), all(&[0]));
    let mut floating_scene = DockState::new(vec![Pane::Labels]);
    floating_scene.add_window(vec![Pane::View(0)]);
    assert_eq!(tabs(&sanitize(floating_scene)), all(&[0]));
    let too_big = DockState::new(vec![Pane::View(MAX_VIEWS as u8)]);
    assert_eq!(tabs(&sanitize(too_big)), all(&[0]));
    let small = DockState::new(vec![Pane::View(2), Pane::Labels]);
    assert_eq!(tabs(&sanitize(small)), vec![Pane::View(2), Pane::Labels], "a valid custom layout is kept");
}

#[test]
fn hide_and_show_panes() {
    let mut d = default_layout();
    hide(&mut d, Pane::View(0));
    assert!(has(&d, Pane::View(0)), "3D view is not closed from the menu");
    for p in Pane::PANELS {
        hide(&mut d, p);
        assert!(!has(&d, p));
    }
    assert_eq!(tabs(&d), vec![Pane::View(0)]);
    show(&mut d, Pane::Labeling);
    show(&mut d, Pane::Comments);
    show(&mut d, Pane::Explorer);
    show(&mut d, Pane::Explorer);
    assert_eq!(tabs(&d), vec![Pane::View(0), Pane::Explorer, Pane::Labeling, Pane::Comments]);
    assert!(rect_of(&d, Pane::Comments).top() >= rect_of(&d, Pane::Labeling).bottom() - 0.5, "comments comes back on the right, below Labeling");
    show(&mut d, Pane::Graph);
    let view = rect_of(&d, Pane::View(0));
    assert!(rect_of(&d, Pane::Graph) == rect_of(&d, Pane::Explorer) && (rect_of(&d, Pane::Graph).right() - view.left()).abs() < 0.5, "GRAPH comes back beside Explorer");
    show(&mut d, Pane::Selected);
    assert_eq!(rect_of(&d, Pane::Selected), rect_of(&d, Pane::Comments), "next to comments, as a tab");
    assert!(rect_of(&d, Pane::Selected).top() >= rect_of(&d, Pane::Labeling).bottom() - 0.5);
}

/// Centers of the view rectangles, as (column, row) on a 2×2 grid of the 3D area.
fn grid(d: &DockState<Pane>) -> Vec<(u8, u8, u8)> {
    let rects = view_rects(d, NOMINAL_AREA);
    let (l, r) = rects.iter().fold((f32::MAX, f32::MIN), |(l, r), (_, x)| (l.min(x.left()), r.max(x.right())));
    let (t, b) = rects.iter().fold((f32::MAX, f32::MIN), |(t, b), (_, x)| (t.min(x.top()), b.max(x.bottom())));
    let mid = pos2((l + r) / 2.0, (t + b) / 2.0);
    rects.iter().map(|(k, x)| (*k, u8::from(x.center().x > mid.x), u8::from(x.center().y > mid.y))).collect()
}

fn two_by_two(mut d: DockState<Pane>, area: Rect) {
    add_view(&mut d, 1, area);
    assert_eq!(views(&d), vec![0, 1]);
    let r = view_rects(&d, area);
    assert!((r[0].1.height() - r[1].1.height()).abs() < 1.0 && r[0].1.right() <= r[1].1.left() + 0.5, "side by side: {r:?}");
    add_view(&mut d, 2, area);
    add_view(&mut d, 3, area);
    let r = view_rects(&d, area);
    let areas: Vec<f32> = r.iter().map(|(_, r)| r.area()).collect();
    assert!(areas.iter().all(|a| (a - areas[0]).abs() < 1.0), "four equal views: {r:?}");
    assert!(r[2].1.top() >= r[0].1.bottom() - 0.5 && r[3].1.top() >= r[1].1.bottom() - 0.5, "2×2: {r:?}");
}

#[test]
fn views_split_one_two_three_then_two_by_two() {
    let mut d = default_layout();
    add_view(&mut d, 1, NOMINAL_AREA);
    add_view(&mut d, 2, NOMINAL_AREA);
    add_view(&mut d, 3, NOMINAL_AREA);
    assert_eq!(grid(&d), vec![(0, 0, 0), (1, 1, 0), (2, 0, 1), (3, 1, 1)], "2×2");
    assert_eq!(free_slot(&d), None);
    assert_eq!(tabs(&d), all(&[0, 1, 2, 3]), "side panes stay");
    assert_eq!(d.find_active_focused().map(|(_, t)| *t), Some(Pane::View(3)), "new view has the focus");
    // The same on a full-HD window, with the graph panel below the views and without it,
    // and without any side pane (a wide, low view area).
    let wide = Rect::from_min_max(pos2(0.0, 24.0), pos2(1920.0, 920.0));
    two_by_two(default_layout(), NOMINAL_AREA);
    two_by_two(default_layout(), wide);
    let mut with_panel = default_layout();
    graph_below(&mut with_panel);
    two_by_two(with_panel.clone(), NOMINAL_AREA);
    two_by_two(with_panel, wide);
    two_by_two(scene_only(0), wide);
}

#[test]
fn closing_a_view_lets_the_neighbour_fill_and_the_last_leaves_an_empty_editor() {
    let mut d = default_layout();
    add_view(&mut d, 1, NOMINAL_AREA);
    let one = view_rects(&default_layout(), NOMINAL_AREA)[0].1;
    remove_view(&mut d, 0);
    assert_eq!(views(&d), vec![1]);
    let left = view_rects(&d, NOMINAL_AREA)[0].1;
    assert!((left.area() - one.area()).abs() < 1.0, "view 1 now fills the place of both");
    remove_view(&mut d, 1);
    assert!(views(&d).is_empty(), "last view closes");
    assert_eq!(free_slot(&d), Some(0));
    assert!(has(&d, Pane::Empty));
    assert_eq!(rect_of(&d, Pane::Empty), left, "the editor keeps its place");
    let saved = sanitize(d.clone());
    assert!(views(&saved).is_empty());
    assert!(has(&saved, Pane::Empty));
    add_view(&mut d, 2, NOMINAL_AREA);
    assert_eq!(tabs(&d), all(&[2]), "a fresh open uses the default layout");
}

#[test]
fn default_layout_for_several_views_and_focus() {
    let mut d = default_layout_for(&[1, 3]);
    assert_eq!(views(&d), vec![1, 3]);
    assert_eq!(tabs(&d), all(&[1, 3]));
    assert_eq!(d.find_active_focused().map(|(_, t)| *t), Some(Pane::View(1)));
    focus_view(&mut d, 3);
    assert_eq!(d.find_active_focused().map(|(_, t)| *t), Some(Pane::View(3)));
}

fn close(a: Rect, b: Rect) -> bool {
    (a.min - b.min).length() < 1.0 && (a.max - b.max).length() < 1.0
}

#[test]
fn toggles_hide_a_whole_side_and_bring_it_back_where_it_was() {
    let mut d = default_layout();
    graph_below(&mut d);
    add_view(&mut d, 1, NOMINAL_AREA);
    let before: Vec<(Pane, Rect)> = tabs(&d).into_iter().map(|p| (p, rect_of(&d, p))).collect();
    let mut hidden = Hidden::default();
    for (side, gone) in [(Side::Left, vec![Pane::Explorer]), (Side::Bottom, vec![Pane::Graph]), (Side::Right, vec![Pane::Labeling, Pane::EditTools, Pane::Comments])] {
        toggle_side(&mut d, &mut hidden, NOMINAL_AREA, side);
        assert!(!side_open(&d, NOMINAL_AREA, side));
        assert!(gone.iter().all(|p| !has(&d, *p)), "{side:?} panes are off the screen");
        assert_eq!(hidden.panes().filter(|p| gone.contains(p)).count(), gone.len(), "and remembered");
        assert_eq!(views(&d), vec![0, 1], "3D views stay");
    }
    assert_eq!(tabs(&d), vec![Pane::View(0), Pane::View(1)]);
    let both = view_rects(&d, NOMINAL_AREA);
    assert!(close(both[0].1.union(both[1].1), NOMINAL_AREA), "the views fill the window");
    // Back in another order: every pane returns to its old rectangle.
    for side in [Side::Right, Side::Left, Side::Bottom] {
        toggle_side(&mut d, &mut hidden, NOMINAL_AREA, side);
        assert!(side_open(&d, NOMINAL_AREA, side));
    }
    assert_eq!(hidden, Hidden::default());
    for (p, r) in before {
        assert!(close(rect_of(&d, p), r), "{p:?}: {:?} != {r:?}", rect_of(&d, p));
    }
    let s = d.main_surface();
    let (node, _) = s.find_tab(&Pane::Comments).unwrap();
    assert_eq!(s[node].tabs(), Some([Pane::Comments].as_slice()), "tab order kept");
}

#[test]
fn toggle_follows_dragged_panes_and_keeps_the_shown_tab() {
    // Labeling dragged to the left under Explorer; comments is the shown tab of its place.
    let mut d = v6_layout();
    hide(&mut d, Pane::Labeling);
    let (node, _) = d.main_surface().find_tab(&Pane::Explorer).unwrap();
    d.main_surface_mut().split_below(node, 0.5, vec![Pane::Labeling]);
    show(&mut d, Pane::Comments);
    let loc = d.find_tab(&Pane::Comments).unwrap();
    d.set_active_tab(loc);
    let mut hidden = Hidden::default();
    toggle_side(&mut d, &mut hidden, NOMINAL_AREA, Side::Left);
    assert!(!has(&d, Pane::Explorer) && !has(&d, Pane::Labeling), "the toggle takes what is on that side now");
    assert!(has(&d, Pane::Selected));
    toggle_side(&mut d, &mut hidden, NOMINAL_AREA, Side::Left);
    assert!(rect_of(&d, Pane::Labeling).top() >= rect_of(&d, Pane::Explorer).bottom() - 0.5);
    assert!(rect_of(&d, Pane::Labeling).right() <= rect_of(&d, Pane::View(0)).left() + 0.5);
    toggle_side(&mut d, &mut hidden, NOMINAL_AREA, Side::Right);
    assert!(!has(&d, Pane::Comments) && !has(&d, Pane::Selected));
    toggle_side(&mut d, &mut hidden, NOMINAL_AREA, Side::Right);
    let s = d.main_surface();
    let (node, _) = s.find_tab(&Pane::Comments).unwrap();
    assert!(matches!(&s[node], Node::Leaf { active, .. } if active.0 == 1), "comments is still the shown tab");
}

#[test]
fn toggle_on_an_empty_side_brings_its_own_panes_and_leaves_windows_alone() {
    let mut d = default_layout();
    for p in Pane::PANELS {
        hide(&mut d, p);
    }
    d.add_window(vec![Pane::Devices]);
    let mut hidden = Hidden::default();
    toggle_side(&mut d, &mut hidden, NOMINAL_AREA, Side::Bottom);
    assert!(has(&d, Pane::Graph) && side_open(&d, NOMINAL_AREA, Side::Bottom));
    assert!(d.find_main_surface_tab(&Pane::Devices).is_none(), "the floating devices window is not moved");
    toggle_side(&mut d, &mut hidden, NOMINAL_AREA, Side::Bottom);
    assert!(!has(&d, Pane::Graph) && has(&d, Pane::Devices), "a toggle never hides a floating window");
    toggle_side(&mut d, &mut hidden, NOMINAL_AREA, Side::Right);
    assert!(has(&d, Pane::Labeling) && has(&d, Pane::Selected));
    assert!(rect_of(&d, Pane::Selected).top() >= rect_of(&d, Pane::Labeling).bottom() - 0.5, "Labeling on top, the selected marker below it");
    assert_eq!(rect_of(&d, Pane::Labeling), rect_of(&d, Pane::EditTools), "the toggle restores one pair of editing tabs");
    assert!(!has(&d, Pane::Labels), "side toggles never recreate the legacy panel");
    // A pane shown from the menu is no longer hidden; a hidden pane is never doubled.
    hidden.forget(Pane::Graph);
    assert_eq!(hidden, Hidden::default());
    let mut twice = Hidden { left: Some(Stash { share: 0.2, leaves: vec![StashLeaf { tabs: vec![Pane::Labeling, Pane::Explorer, Pane::View(1)], active: 2, size: 1.0 }], arrangement: None }), ..Hidden::default() };
    twice.bottom = Some(Stash { share: 0.2, leaves: vec![StashLeaf { tabs: vec![Pane::Explorer], active: 0, size: 1.0 }], arrangement: None });
    twice.clean(&d);
    assert_eq!(twice.panes().collect::<Vec<_>>(), vec![Pane::Explorer], "on screen (Labels), 3D view and the second copy are dropped");
    assert!(twice.bottom.is_none());
}

/// In-memory stand-in for eframe's settings file (same RON encoding as the app).
#[derive(Default)]
pub(crate) struct MemStorage(pub HashMap<String, String>);

impl eframe::Storage for MemStorage {
    fn get_string(&self, key: &str) -> Option<String> {
        self.0.get(key).cloned()
    }
    fn set_string(&mut self, key: &str, value: String) {
        self.0.insert(key.to_owned(), value);
    }
    fn flush(&mut self) {}
}

#[test]
fn layout_survives_save_and_load() {
    let mut d = default_layout();
    add_view(&mut d, 2, NOMINAL_AREA);
    hide(&mut d, Pane::Selected);
    d.add_window(vec![Pane::Selected]);
    let mut st = MemStorage::default();
    eframe::set_value(&mut st, "layout", &d);
    let back: DockState<Pane> = eframe::get_value(&st, "layout").expect("layout reads back");
    let mut want = all(&[0, 2]);
    want.push(Pane::Selected);
    want.sort_by_key(order);
    assert_eq!(tabs(&back), want);
    assert!(back.find_main_surface_tab(&Pane::Selected).is_none(), "floating window kept");
    let mut st2 = MemStorage::default();
    eframe::set_value(&mut st2, "layout", &sanitize(back));
    assert_eq!(st2.0["layout"], st.0["layout"]);
}

#[test]
fn hidden_panes_survive_save_and_load() {
    let mut d = default_layout();
    let mut hidden = Hidden::default();
    toggle_side(&mut d, &mut hidden, NOMINAL_AREA, Side::Right);
    let text = ron::to_string(&hidden).unwrap();
    let back: Hidden = ron::from_str(&text).unwrap();
    assert_eq!(back, hidden);
    let empty: Hidden = ron::from_str("()").unwrap();
    assert_eq!(empty, Hidden::default());
}

fn assert_single_labeling(dock: &DockState<Pane>, hidden: &Hidden) {
    let panes: Vec<Pane> = dock.iter_all_tabs().map(|(_, p)| *p).chain(hidden.panes()).collect();
    assert_eq!(panes.iter().filter(|p| **p == Pane::Labeling).count(), 1, "{panes:?}");
    assert!(!panes.contains(&Pane::Labels), "legacy panel is removed: {panes:?}");
}

#[test]
fn legacy_label_panel_is_renamed_in_its_docked_or_floating_place() {
    for floating in [false, true] {
        let mut d = DockState::new(vec![Pane::View(2)]);
        if floating {
            let window = d.add_window(vec![Pane::Labels, Pane::Devices]);
            d.get_window_state_mut(window).unwrap().set_position(pos2(92.0, 84.0)).set_size(egui::vec2(330.0, 510.0));
            d.set_active_tab((window, NodeIndex::root(), TabIndex(1)));
        } else {
            d.main_surface_mut().split_left(NodeIndex::root(), 0.28, vec![Pane::Labels, Pane::Devices]);
        }
        let saved = ron::to_string(&d).unwrap();
        let expected = saved.replace("Labels", "Labeling");
        d = ron::from_str(&saved).unwrap();
        let mut hidden = Hidden::default();
        merge_label_panels(&mut d, &mut hidden);
        assert_single_labeling(&d, &hidden);
        assert_eq!(ron::to_string(&d).unwrap(), expected, "only the pane name changes, floating={floating}");
        merge_label_panels(&mut d, &mut hidden);
        assert_eq!(ron::to_string(&d).unwrap(), expected, "migration is idempotent");
    }
}

#[test]
fn existing_floating_labeling_wins_over_legacy_and_duplicate_panels() {
    let mut d = DockState::new(vec![Pane::View(1), Pane::Labels, Pane::Graph]);
    let retained = d.add_window(vec![Pane::Labeling, Pane::EditTools]);
    d.get_window_state_mut(retained).unwrap().set_position(pos2(80.0, 90.0)).set_size(egui::vec2(320.0, 490.0));
    let window = ron::to_string(&d[retained]).unwrap();
    let place = ron::to_string(d.get_window_state(retained).unwrap()).unwrap();
    d.add_window(vec![Pane::Labeling]);
    let mut hidden = Hidden {
        left: Some(Stash { share: 0.2, leaves: vec![StashLeaf { tabs: vec![Pane::Labels, Pane::Labeling, Pane::Comments], active: 2, size: 400.0 }], arrangement: None }),
        ..Hidden::default()
    };
    merge_label_panels(&mut d, &mut hidden);
    let d = sanitize(d);
    assert_single_labeling(&d, &hidden);
    assert_eq!(views(&d), vec![1], "duplicates do not reset the custom layout");
    assert_eq!(d.find_tab(&Pane::Labeling).unwrap().0, retained);
    assert_eq!(ron::to_string(&d[retained]).unwrap(), window, "the editing tabs stay together");
    let mut d = d;
    assert_eq!(ron::to_string(d.get_window_state(retained).unwrap()).unwrap(), place, "floating position and size stay");
    assert!(has(&d, Pane::Graph));
    assert_eq!(hidden.left.as_ref().unwrap().leaves[0].tabs, vec![Pane::Comments]);
}

#[test]
fn hidden_labeling_wins_over_a_visible_legacy_panel_and_keeps_active_tabs() {
    let mut d = DockState::new(vec![Pane::View(3), Pane::Labels, Pane::Devices]);
    let stash = Stash { share: 0.34, leaves: vec![StashLeaf { tabs: vec![Pane::Labels, Pane::Selected, Pane::Labeling, Pane::Comments], active: 1, size: 360.0 }], arrangement: None };
    let mut hidden = Hidden { left: Some(stash), ..Hidden::default() };
    merge_label_panels(&mut d, &mut hidden);
    hidden.clean(&d);
    assert_single_labeling(&d, &hidden);
    assert!(!has(&d, Pane::Labeling), "the existing panel stays hidden on its own side");
    let stash = hidden.left.as_ref().unwrap();
    assert_eq!(stash.share, 0.34);
    assert_eq!(stash.leaves[0], StashLeaf { tabs: vec![Pane::Selected, Pane::Labeling, Pane::Comments], active: 0, size: 360.0 });
    toggle_side(&mut d, &mut hidden, NOMINAL_AREA, Side::Left);
    assert_single_labeling(&d, &hidden);
    let (surface, node, _) = d.find_tab(&Pane::Labeling).unwrap();
    assert!(matches!(&d[surface][node], Node::Leaf { tabs, active, .. } if tabs[active.0] == Pane::Selected));
    assert!(rect_of(&d, Pane::Labeling).right() <= rect_of(&d, Pane::View(3)).left() + 0.5);
}

#[test]
fn legacy_hidden_label_panel_keeps_its_side_and_version_two_adds_tools_once() {
    let mut d = scene_only(2);
    let stash = Stash { share: 0.29, leaves: vec![StashLeaf { tabs: vec![Pane::Labels, Pane::Devices], active: 1, size: 480.0 }], arrangement: None };
    let mut hidden = Hidden { right: Some(stash), ..Hidden::default() };
    hidden = ron::from_str(&ron::to_string(&hidden).unwrap()).unwrap();
    migrate_labeling(&mut d, &mut hidden);
    assert_single_labeling(&d, &hidden);
    assert_eq!(hidden.right.as_ref().unwrap().leaves[0], StashLeaf { tabs: vec![Pane::Labeling, Pane::EditTools, Pane::Devices], active: 2, size: 480.0 });
    let before = hidden.clone();
    migrate_labeling(&mut d, &mut hidden);
    assert_eq!(hidden, before, "a repeated migration does not add another Edit Tools tab");
    toggle_side(&mut d, &mut hidden, NOMINAL_AREA, Side::Right);
    assert_single_labeling(&d, &hidden);
    let (surface, node, _) = d.find_tab(&Pane::Labeling).unwrap();
    assert!(matches!(&d[surface][node], Node::Leaf { tabs, active, .. } if tabs[active.0] == Pane::Devices));
}

#[test]
fn marker_panel_merge_keeps_closed_panels_closed_and_panels_list_has_one_name() {
    let mut d = scene_only(1);
    let mut hidden = Hidden::default();
    let before = ron::to_string(&d).unwrap();
    merge_label_panels(&mut d, &mut hidden);
    assert_eq!(ron::to_string(&d).unwrap(), before);
    assert_eq!(hidden, Hidden::default());
    assert!(!Pane::PANELS.contains(&Pane::Labels));
    assert_eq!(Pane::PANELS.iter().filter(|p| p.title() == "Labeling").count(), 1);
}

#[test]
fn layout_saved_before_several_views_reads_its_3d_view_as_view_0() {
    let mut st = MemStorage::default();
    eframe::set_value(&mut st, "layout", &default_layout());
    let old = st.0["layout"].replace("View(0)", "Scene");
    assert!(old.contains("Scene") && !old.contains("View("), "old text: {old}");
    st.0.insert("layout".into(), old);
    let back: DockState<Pane> = eframe::get_value(&st, "layout").expect("old layout still reads");
    assert_eq!(tabs(&sanitize(back)), all(&[0]));
}

#[test]
fn layout_saved_before_the_graph_pane_still_reads() {
    // v0.6.0 layout text: no Graph pane anywhere.
    let mut d = default_layout();
    hide(&mut d, Pane::Graph);
    let mut st = MemStorage::default();
    eframe::set_value(&mut st, "layout", &d);
    assert!(!st.0["layout"].contains("Graph"));
    let back: DockState<Pane> = eframe::get_value(&st, "layout").expect("v0.6.0 layout still reads");
    assert!(!has(&sanitize(back), Pane::Graph));
}

#[test]
fn views_are_numbered_in_reading_order_not_by_slot() {
    // View 1 dropped left of view 0, view 2 below view 0, view 3 tabbed with view 2.
    let mut d = default_layout();
    assert!(add_view_at(&mut d, 1, 0, DropZone::Left));
    assert!(add_view_at(&mut d, 2, 0, DropZone::Below));
    let (node, _) = d.main_surface().find_tab(&Pane::View(2)).unwrap();
    d.main_surface_mut()[node].append_tab(Pane::View(3));
    assert_eq!(views(&d), vec![0, 1, 2, 3]);
    assert_eq!(views_reading_order(&d), vec![1, 0, 2, 3], "top row left to right, then the row below, tabs in tab order");
    assert_eq!(views_reading_order(&default_layout()), vec![0]);
}

/// The × of a shown tab is two paths on purpose: scene tests count white line segments as sticks.
#[test]
fn tab_rows_draw_their_lines_underline_and_close_mark() {
    let tab = Rect::from_min_max(pos2(10.25, 0.0), pos2(90.5, TAB_H));
    let grey = Stroke::new(1.0_f32, theme::TAB_LINE);
    let edges = [
        egui::Shape::hline(tab.x_range(), 29.5, grey),
        egui::Shape::vline(90.0, 8.0..=22.0, grey),
    ];
    let underline = |bottom: f32| egui::Shape::rect_filled(
        Rect::from_min_max(pos2(10.25, bottom - 3.0), pos2(90.5, bottom)), 0.0, theme::TAB_UNDERLINE);
    let white = Stroke::new(1.0_f32, theme::TAB_TEXT_ACTIVE);
    let close = [
        egui::Shape::line(vec![pos2(74.0, 10.5), pos2(83.0, 19.5)], white),
        egui::Shape::line(vec![pos2(83.0, 10.5), pos2(74.0, 19.5)], white),
    ];
    let file = |shown, closeable| theme::drawn(|ui| paint_file_tab_edge(ui.painter(), tab, shown, closeable));
    let title = |shown, closeable| theme::drawn(|ui| paint_pane_title_edge(ui.painter(), tab, shown, closeable));
    assert_eq!(file(false, true), edges);
    assert_eq!(file(true, false), [&edges[..], &[underline(29.0)]].concat());
    assert_eq!(file(true, true), [&edges[..], &[underline(29.0)], &close].concat());
    assert_eq!(title(false, true), []);
    assert_eq!(title(true, true), [&[underline(30.0)][..], &close].concat());
    let row_line = theme::drawn(|ui| paint_file_row_line(ui.painter(), tab.translate(egui::vec2(0.0, TAB_H))));
    assert_eq!(row_line, edges[..1]);
}

#[test]
fn a_name_tag_over_the_3d_draws_its_close_mark_as_line_segments() {
    let tag = ViewTag { rect: Rect::from_min_max(pos2(10.25, 0.0), pos2(90.5, TAB_H)), label: "walk".into(), hovered: false, dragged: false };
    let marks = |chosen, closeable| -> Vec<egui::Shape> {
        theme::drawn(|ui| paint_view_tag(ui, ui.painter(), &tag, chosen, closeable)).into_iter()
            .filter(|shape| matches!(shape, egui::Shape::LineSegment { .. })).collect()
    };
    for (chosen, color) in [(true, theme::TAB_TEXT_ACTIVE), (false, theme::TAB_TEXT_DIM)] {
        let stroke = Stroke::new(1.0_f32, color);
        assert_eq!(marks(chosen, true), [
            egui::Shape::line_segment([pos2(74.0, 10.5), pos2(83.0, 19.5)], stroke),
            egui::Shape::line_segment([pos2(83.0, 10.5), pos2(74.0, 19.5)], stroke),
        ]);
        assert_eq!(marks(chosen, false), []);
    }
}
