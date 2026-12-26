use crate::app::*;
use super::support::*;

#[test]
fn settings_from_before_the_plate_graph_still_load() {
    // v0.10.0 text: no plate_boxes, remembered spots without a plate.
    let mut v = View::default();
    let (_tx, rx) = std::sync::mpsc::channel();
    v.show(views::sample_data("a.tak", &["M"]), rx, 1, 1.0, 0.0);
    let s = Settings { workspace_roots: vec![r"C:\data".into()], file_memory: vec![v.spot().unwrap()], ..Settings::default() };
    let text = ron::to_string(&s).unwrap();
    assert!(text.contains(",plate:None"), "{text}");
    let text = text.replace(",plate:None", "");
    let at = text.find("plate_boxes:").expect("plate_boxes is saved");
    let old = format!("{})", text[..at].trim_end_matches(','));
    assert!(!old.contains("plate_boxes") && !old.contains("plate:") && old.contains("graph_boxes"), "{old}");
    let mut back: Settings = ron::from_str(&old).expect("v0.10.0 settings still load");
    back.migrate();
    assert_eq!(back.workspace_roots, s.workspace_roots, "saved folders kept");
    assert_eq!(back.file_memory, s.file_memory, "spots kept");
    assert_eq!(back.plate_boxes, vec![GraphBox::default(); MAX_VIEWS]);
}

#[test]
fn layout_and_hidden_panes_come_back_as_saved() {
    let mut app = window_app();
    dock::hide(&mut app.dock, Pane::Devices);
    app.toggle_side(Side::Right);
    assert!(!dock::has(&app.dock, Pane::Labeling));
    app.sync_settings();
    let text = ron::to_string(&app.settings).unwrap();
    let mut back: Settings = ron::from_str(&text).unwrap();
    let (dock, mut hidden) = back.take_layout();
    assert!(!dock::has(&dock, Pane::Labeling) && !dock::has(&dock, Pane::Devices), "a layout of this version is used as saved");
    assert_eq!(hidden, app.hidden);
    let mut dock = dock;
    dock::toggle_side(&mut dock, &mut hidden, dock::NOMINAL_AREA, Side::Right);
    assert!(dock::has(&dock, Pane::Labeling) && dock::has(&dock, Pane::Comments), "the toggle brings them back from the saved panel data");
    // The menu shows a hidden pane right away; it is then no longer the toggle's.
    app.show_pane(Pane::Labeling);
    assert!(dock::has(&app.dock, Pane::Labeling));
    app.toggle_side(Side::Right);
    app.toggle_side(Side::Right);
    assert!(dock::has(&app.dock, Pane::Labeling) && dock::has(&app.dock, Pane::Comments), "no pane is lost or doubled");
    assert_eq!(app.active, 0);
}

#[test]
fn version_two_layout_migrates_label_tabs_without_resetting_custom_panes() {
    let mut layout = dock::v6_layout();
    let (surface, node, _) = layout.find_tab(&Pane::Labeling).unwrap();
    if let egui_dock::Node::Leaf { tabs, active, .. } = &mut layout[surface][node] {
        *tabs = vec![Pane::Labels];
        *active = egui_dock::TabIndex(0);
    }
    dock::graph_below(&mut layout);
    let mut settings = Settings { layout: Some(layout), layout_version: 2, ..Settings::default() };
    let (layout, _) = settings.take_layout();
    assert!(dock::has(&layout, Pane::Graph));
    assert!(dock::has(&layout, Pane::Labeling) && dock::has(&layout, Pane::EditTools));
    assert!(!dock::has(&layout, Pane::Labels));
    let a = layout.find_tab(&Pane::Labeling).unwrap();
    let b = layout.find_tab(&Pane::EditTools).unwrap();
    assert_eq!((a.0, a.1), (b.0, b.1));
}

#[test]
fn saved_label_panels_merge_before_validation_and_keep_files_and_floating_placement() {
    let mut layout = DockState::new(vec![Pane::View(1), Pane::View(3), Pane::Labels, Pane::Graph]);
    let window = layout.add_window(vec![Pane::Labeling, Pane::EditTools, Pane::Labeling]);
    layout.get_window_state_mut(window).unwrap().set_position(egui::pos2(120.0, 140.0)).set_size(egui::vec2(390.0, 620.0));
    let window_state = ron::to_string(layout.get_window_state(window).unwrap()).unwrap();
    let files = vec![(1, "first.takm".to_owned()), (3, "second.tak".to_owned())];
    let settings = Settings { layout: Some(layout), layout_version: 3, views: files.clone(), active_view: 3, ..Settings::default() };
    let saved = ron::to_string(&settings).unwrap();
    let mut back: Settings = ron::from_str(&saved).unwrap();
    let (mut layout, hidden) = back.take_layout();
    assert_eq!(dock::views(&layout), vec![1, 3], "merge happens before duplicate validation can reset the layout");
    assert_eq!(back.views, files);
    assert_eq!(back.active_view, 3);
    assert!(dock::has(&layout, Pane::Graph));
    assert!(!back.graph_float);
    assert!(!dock::has(&layout, Pane::Labels));
    assert_eq!(layout.iter_all_tabs().filter(|(_, pane)| **pane == Pane::Labeling).count(), 1);
    assert_eq!(layout.find_tab(&Pane::Labeling).unwrap().0, window);
    assert_eq!(ron::to_string(layout.get_window_state(window).unwrap()).unwrap(), window_state);
    assert_eq!(hidden, dock::Hidden::default());
}

#[test]
fn saved_layout_without_either_marker_panel_stays_closed() {
    for version in 0..=3 {
        let layout = dock::scene_only(2);
        let settings = Settings { layout: Some(layout), layout_version: version, ..Settings::default() };
        let mut back: Settings = ron::from_str(&ron::to_string(&settings).unwrap()).unwrap();
        let (layout, hidden) = back.take_layout();
        assert_eq!(dock::views(&layout), vec![2]);
        assert!(!dock::has(&layout, Pane::Labels) && !dock::has(&layout, Pane::Labeling), "the marker list stays closed in version {version}");
        assert_eq!(dock::has(&layout, Pane::EditTools), version < 3, "older layouts gain only Edit Tools");
        assert_eq!(hidden, dock::Hidden::default());
    }
}

#[test]
fn serialized_version_one_labels_layout_migrates_without_resetting_its_arrangement() {
    let mut layout = DockState::new(vec![Pane::View(1), Pane::View(3)]);
    let [_, labels] = layout.main_surface_mut().split_left(egui_dock::NodeIndex::root(), 0.27, vec![Pane::Labels, Pane::Devices]);
    layout.set_active_tab((egui_dock::SurfaceIndex::main(), labels, egui_dock::TabIndex(1)));
    dock::graph_below(&mut layout);
    let mut expected = layout.clone();
    if let egui_dock::Node::Leaf { tabs, active, .. } = &mut expected.main_surface_mut()[labels] {
        *tabs = vec![Pane::Labeling, Pane::EditTools];
        *active = egui_dock::TabIndex(1);
    }
    let settings = Settings { layout: Some(layout), layout_version: 1, ..Settings::default() };
    let saved = ron::to_string(&settings).unwrap();
    assert!(saved.contains("Labels") && !saved.contains("Labeling") && !saved.contains("EditTools"));
    let mut back: Settings = ron::from_str(&saved).unwrap();
    let (layout, hidden) = back.take_layout();
    assert_eq!(dock::views(&layout), vec![1, 3]);
    assert_eq!(dock::shape(&layout), dock::shape(&expected), "split shares, tab positions and unrelated panes stay");
    assert_eq!(layout.find_tab(&Pane::Labeling).unwrap().1, labels);
    assert!(!dock::has(&layout, Pane::Labels));
    assert!(!back.graph_float, "the saved Graph pane stays open");
    assert_eq!(hidden, dock::Hidden::default());
}

#[test]
fn marker_panel_migration_is_no_action_and_the_layout_keeps_one_panel() {
    let ctx = egui::Context::default();
    let mut layout = dock::default_layout();
    layout.add_window(vec![Pane::Labels]);
    let settings = Settings { layout: Some(layout), layout_version: 3, ..Settings::default() };
    let mut storage = FileLike::default();
    eframe::set_value(&mut storage, eframe::APP_KEY, &settings);
    let mut app = TakViewerApp::build(&ctx, Some(&storage), vec![], None, None);
    frame_with(&ctx, &mut app, vec![]);
    assert!(app.history.actions.is_empty(), "startup migration adds no history action");
    let check = |app: &TakViewerApp| {
        let visible = app.dock.iter_all_tabs().map(|(_, pane)| *pane);
        let hidden = [&app.hidden.left, &app.hidden.bottom, &app.hidden.right].into_iter().flatten()
            .flat_map(|stash| &stash.leaves).flat_map(|leaf| leaf.tabs.iter().copied());
        let panes: Vec<Pane> = visible.chain(hidden).collect();
        assert!(!panes.contains(&Pane::Labels));
        assert_eq!(panes.iter().filter(|p| **p == Pane::Labeling).count(), 1);
    };
    check(&app);
    app.toggle_side(Side::Right);
    app.observe(true);
    assert_eq!(app.history.actions, vec!["Layout"]);
    assert!(!dock::has(&app.dock, Pane::Labeling));
    check(&app);
    app.show_pane(Pane::Labeling);
    app.observe(true);
    assert!(dock::has(&app.dock, Pane::Labeling));
    check(&app);
}
