use crate::app::*;
use super::support::*;
use super::window_launch::startup_tab;
use eframe::{App, Storage};
use crate::command::window::StartupView;

#[test]
fn every_window_save_writes_the_file_even_without_changes() {
    // The last window to close must overwrite what another window saved before.
    let mut app = window_app();
    let mut st = FileLike::default();
    for _ in 0..3 {
        app.save(&mut st);
        st.flush();
    }
    assert_eq!(st.writes, 3);
    assert!(st.kv.contains_key(eframe::APP_KEY));
}

#[test]
fn november_orders_migrate_on_load_and_save() {
    let names = |s: &str| s.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
    let set = "LASI RASI LPSI RPSI CLAV T10 STRN RBAK C7 LFHD RFHD LBHD RBHD LSHO LELB LUPA LFRM LFIN LWRB LWRA RSHO RELB RUPA RFRM RFIN RWRB RWRA LKNE LTHI LANK LTIB LTOE LHEE RKNE RTHI RANK RTIB RTOE RHEE";
    let extra = "LUArm_3 RUArm_3 LShin_3 LFoot_3 LFoot_4 RShin_3 RFoot_3 RFoot_4";
    let mut s = Settings { marker_order: names(&format!("{set} {extra}")), ..Default::default() };
    let scope = "set:Conventional Full Body (39)";
    s.marker_orders.insert(scope.into(), names(set));
    s.marker_orders.insert("extra".into(), names("LUArm_3 RUArm_3 LShin_3 LFoot_3 RShin_3 RFoot_3"));
    s.marker_orders.insert("labels:Addtional_mark...".into(), names(set));
    let mut storage = FileLike::default();
    eframe::set_value(&mut storage, eframe::APP_KEY, &s);
    let mut app = TakViewerApp::build(&egui::Context::default(), Some(&storage), vec![], None, None);
    app.save(&mut storage);
    let saved: Settings = eframe::get_value(&storage, eframe::APP_KEY).unwrap();
    assert!(saved.marker_order.is_empty());
    assert_eq!(saved.marker_orders.len(), 1);
    assert_eq!(saved.marker_orders["labels:Addtional_mark..."], names(set));
    s.marker_order.swap(0, 1);
    for order in s.marker_orders.values_mut() { order.swap(0, 1); }
    let before = s.clone();
    s.migrate();
    for (i, key) in crate::model::marker_order::SIDES.iter().enumerate() {
        assert_eq!(s.marker_orders[*key], before.marker_orders[scope].iter()
            .filter(|n| crate::model::marker_order::side(n) == i).cloned().collect::<Vec<_>>());
    }
    assert_eq!(s.marker_orders["extra"], before.marker_orders["extra"]);
    assert_eq!(s.marker_order, before.marker_order);
}

#[test]
fn screenshot_reads_settings_copy_without_saving() {
    let scratch = tak_core::test_support::TempDir::new("viewer-copy");
    let path = scratch.join("app.ron");
    let input = ron::to_string(&BTreeMap::from([(eframe::APP_KEY, r#"(speed:0.75,views:[(0,"ignored.takm")])"#)])).unwrap();
    std::fs::write(&path, &input).unwrap();
    let args = ["--screenshot", "out.png", "--settings-file", path.to_str().unwrap()].map(String::from);
    let (auto, _) = crate::pictures::shot::parse_command(&args).unwrap();
    let mut app = TakViewerApp::build(&egui::Context::default(), None, vec![], auto, None);
    let mut st = FileLike::default();
    app.save(&mut st);
    assert!(st.kv.is_empty());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), input);
    assert!(app.views.iter().all(|view| view.target().is_none()));
    assert!(app.settings.workspace_roots.is_empty());
    assert_eq!(app.settings.speed, 0.75);
}

#[test]
fn command_line_runs_leave_the_settings_file_alone() {
    let shot = AutoShot { out: PathBuf::from("x.png"), output: Default::default(), frame: None, select: None, plate: None, range: None, working_range: None, reverse_playing: false, menu_capture: false, edit_tools: false, edit_pattern: false, edit_layout: 0, labeling_link: false, comments: false, pick_comment: None, edit_comment: None, comment_types: false, c3d_export: false, type_strip: None, overlays: vec![], hide: vec![], hover: None, scene_view: None, scene_follow: false, stage: 0 };
    let mut app = TakViewerApp::build(&egui::Context::default(), None, vec![], Some(shot), None);
    let mut st = FileLike::default();
    app.save(&mut st);
    st.flush();
    assert_eq!(st.writes, 0);
    assert!(st.kv.is_empty());
    assert!(!app.persist_egui_memory());
    assert_eq!(app.auto_save_interval(), Duration::MAX);
}

#[test]
fn only_window_saves_and_undoes_the_type_list_without_writing_app_ron() {
    use crate::model::comment_types;
    let dir = tak_core::test_support::TempDir::new("only_type_settings");
    let ron_path = dir.join("app.ron");
    let types_path = comment_types::path(Some(dir.as_ref())).unwrap();
    let mut storage = FileLike::default();
    let saved = ron::to_string(&Settings::default()).unwrap();
    storage.set_string(eframe::APP_KEY, saved.clone());
    storage.flush();
    std::fs::write(&ron_path, saved.as_bytes()).unwrap();
    let ctx = egui::Context::default();
    let files = take_files(&dir, &["review.tak"]);
    let tab = startup_tab("Review", &files, StartupView::default());
    let mut app = TakViewerApp::build_window(&ctx, Some(&storage), vec![], None, None, Some(vec![tab]));
    app.use_comment_types(Some(types_path.clone()), &ctx, false);
    let wait = |app: &mut TakViewerApp| {
        let limit = Instant::now() + Duration::from_secs(30);
        while !app.comment_types.ready() || app.comment_types_saving() {
            assert!(Instant::now() < limit, "settings worker did not finish");
            frame_with(&ctx, app, vec![]);
            std::thread::yield_now();
        }
    };
    wait(&mut app);
    assert!(app.window.settings_read_only && !types_path.exists());
    app.show_settings = true;
    frame_with(&ctx, &mut app, vec![]);
    let click = |app: &mut TakViewerApp, name: &str, index: usize| {
        let out = frame_with(&ctx, app, vec![]);
        let at = text_rects(&out, name).get(index).unwrap_or_else(|| panic!("{name} {index} not drawn")).center();
        click_at(&ctx, app, at);
    };
    click(&mut app, "Add type", 0);
    click(&mut app, "Name", 1);
    frame_with(&ctx, &mut app, vec![egui::Event::Text("Feet OK".into())]);
    click(&mut app, "Meaning", 1);
    frame_with(&ctx, &mut app, vec![egui::Event::Text("두 발이 정상이에요.".into())]);
    click(&mut app, "↑", 4);
    click(&mut app, "Remove", 0);
    click(&mut app, "Range bad", 0);
    run_frame(&ctx, &mut app, &[(ctrl(), Key::A)]);
    frame_with(&ctx, &mut app, vec![egui::Event::Text("Range bad X".into())]);
    assert!(!types_path.exists(), "draft changes stay in memory");
    click(&mut app, "Save", 0);
    wait(&mut app);
    let custom = comment_types::read(Some(&types_path)).types;
    assert_eq!(custom.names().collect::<Vec<_>>(), ["Range OK", "Range bad X", "Feet OK", "File OK"]);
    assert_eq!(custom.meaning("Feet OK"), Some("두 발이 정상이에요."));
    app.show_settings = false;
    assert_eq!(app.history.kinds().last().map(String::as_str), Some("Comment types"));
    undo_key(&ctx, &mut app);
    wait(&mut app);
    assert_eq!(comment_types::read(Some(&types_path)).types, Default::default());
    redo_key(&ctx, &mut app);
    wait(&mut app);
    assert_eq!(comment_types::read(Some(&types_path)).types, custom);
    app.save(&mut storage);
    storage.flush();
    assert_eq!(storage.writes, 1);
    assert_eq!(storage.get_string(eframe::APP_KEY).as_deref(), Some(saved.as_str()));
    assert_eq!(std::fs::read(ron_path).unwrap(), saved.as_bytes());
}

#[test]
fn periodic_save_only_while_no_other_window_is_open() {
    let mut app = window_app();
    assert!(app.persist_egui_memory());
    assert_eq!(app.auto_save_interval(), AUTO_SAVE);
    app.set_registration(None, true);
    assert_eq!(app.auto_save_interval(), Duration::MAX);
    assert!(app.window.shift_on_open, "a window opened next to another moves aside once");
    app.set_registration(None, false);
    assert_eq!(app.auto_save_interval(), AUTO_SAVE);
}

#[test]
fn old_settings_move_the_one_folder_into_saved_folders() {
    let old = r#"(pane_labels: true, pane_selected: false, pane_devices: true, pane_workspace: true, workspace_right: true,
            recent: [], workspace: Some("C:\\data\\gait"), recent_workspaces: ["C:\\data\\gait"], speed: 1.0, looping: true)"#;
    let mut s: Settings = ron::from_str(old).expect("old settings still load");
    s.migrate();
    assert_eq!(s.workspace_roots, vec![r"C:\data\gait".to_owned()]);
    assert_eq!(s.workspace_open, s.workspace_roots);
    assert!(s.workspace.is_none());
    assert!(s.layout.is_none(), "old settings get the default layout");
    let again = ron::to_string(&s).unwrap();
    assert!(!again.contains("workspace:"), "old field is not written back: {again}");
}

#[test]
fn migrate_keeps_existing_saved_folders() {
    let mut s = Settings { workspace: Some("old".into()), workspace_roots: vec!["a".into(), "b".into()], ..Settings::default() };
    s.migrate();
    assert_eq!(s.workspace_roots, vec!["a".to_owned(), "b".to_owned()]);
    assert!(s.workspace.is_none());
}

#[test]
fn settings_from_before_several_views_still_load() {
    let mut s = Settings { workspace_roots: vec![r"C:\data".into()], ..Settings::default() };
    s.layout = Some(dock::default_layout());
    let text = ron::to_string(&s).unwrap();
    let new_fields = ["views:[],", "active_view:0,", "file_memory:[],"];
    assert!(new_fields.iter().all(|f| text.contains(f)), "{text}");
    let old = new_fields.iter().fold(text, |t, f| t.replace(f, "")).replace("View(0)", "Scene");
    let back: Settings = ron::from_str(&old).expect("v0.5.0 settings still load");
    assert_eq!(back.workspace_roots, s.workspace_roots, "saved folders kept");
    assert_eq!(dock::views(&dock::sanitize(back.layout.unwrap())), vec![0]);
    assert!(back.views.is_empty() && back.file_memory.is_empty());
}

#[test]
fn marker_list_split_survives_settings_and_old_docks_keep_their_fraction() {
    let mut legacy: Settings = ron::from_str("(layout_version:3,)").unwrap();
    assert_eq!(legacy.label_split, crate::ui::labeling::DEFAULT_SPLIT);
    legacy.label_split = 0.39;
    let restored: Settings = ron::from_str(&ron::to_string(&legacy).unwrap()).unwrap();
    assert_eq!(restored.label_split, 0.39);
    assert!(dock::default_layout().main_surface().iter().any(|node|
        matches!(node, egui_dock::Node::Vertical { fraction, .. } if (*fraction - 1412.0 / 1998.0).abs() < 0.001)));
    let mut saved = dock::v6_layout();
    let (surface, node, _) = saved.find_tab(&Pane::Selected).unwrap();
    let parent = node.parent().unwrap();
    let egui_dock::Node::Vertical { fraction, .. } = &mut saved[surface][parent] else { panic!() };
    *fraction = 0.67;
    legacy.layout = Some(saved);
    let (kept, _) = legacy.take_layout();
    assert!(matches!(kept[surface][parent], egui_dock::Node::Vertical { fraction, .. } if fraction == 0.67));
}

#[test]
fn settings_from_before_the_toggles_keep_their_arrangement_and_views() {
    // v0.6.0 text: no layout_version / hidden, no Graph pane, three 3D views.
    let mut layout = dock::default_layout();
    dock::hide(&mut layout, Pane::Graph);
    dock::add_view(&mut layout, 1, dock::NOMINAL_AREA);
    dock::add_view(&mut layout, 3, dock::NOMINAL_AREA);
    let s = Settings { workspace_roots: vec![r"C:\data".into()], layout: Some(layout), ..Settings::default() };
    let text = ron::to_string(&s).unwrap();
    let new_fields = ["layout_version:0,", "hidden:(left:None,bottom:None,right:None),"];
    assert!(new_fields.iter().all(|f| text.contains(f)), "{text}");
    let old = new_fields.iter().fold(text, |t, f| t.replace(f, ""));
    assert!(!old.contains("Graph"));
    let mut back: Settings = ron::from_str(&old).expect("v0.6.0 settings still load");
    assert_eq!(back.workspace_roots, s.workspace_roots, "saved folders kept");
    let (dock, hidden) = back.take_layout();
    assert_eq!(dock::views(&dock), vec![0, 1, 3], "the 3D views stay");
    assert!(!dock::has(&dock, Pane::Graph) && !dock::has(&dock, Pane::Devices), "new first arrangement: no graph pane, the graph floats");
    assert!(back.graph_float);
    assert_eq!(hidden, dock::Hidden::default());
    assert_eq!(back.layout_version, dock::LAYOUT_VERSION);
}

#[test]
fn settings_from_before_the_floating_graph_keep_hidden_panes_and_views() {
    // v0.9.0 text: the graph pane below two 3D views, hidden by the bottom toggle, and
    // none of the floating-graph settings.
    let mut layout = dock::default_layout_for(&[0, 2]);
    dock::graph_below(&mut layout);
    let mut hidden = dock::Hidden::default();
    dock::toggle_side(&mut layout, &mut hidden, dock::NOMINAL_AREA, Side::Bottom);
    let saved_hidden = hidden.clone();
    let s = Settings { workspace_roots: vec![r"C:\data".into()], layout: Some(layout), layout_version: 1, hidden, ..Settings::default() };
    let text = ron::to_string(&s).unwrap();
    let new_fields = ["graph_float:true,", "graph_opacity:60,"];
    assert!(new_fields.iter().all(|f| text.contains(f)) && text.contains("layout_version:1,"), "{text}");
    let at = text.find("graph_boxes:").expect("graph_boxes is saved");
    let old = new_fields.iter().fold(text[..at].to_owned(), |t, f| t.replace(f, ""));
    let old = format!("{})", old.trim_end_matches(','));
    assert!(!old.contains("graph_") && old.contains("Graph"), "{old}");
    let mut back: Settings = ron::from_str(&old).expect("v0.9.0 settings still load");
    back.migrate();
    assert_eq!(back.workspace_roots, s.workspace_roots, "saved folders kept");
    assert_eq!((back.graph_float, back.graph_opacity), (true, graph_float::DEFAULT_OPACITY));
    assert_eq!(back.graph_boxes, vec![GraphBox::default(); MAX_VIEWS]);
    let (dock, hidden) = back.take_layout();
    assert_eq!(dock::views(&dock), vec![0, 2], "the 3D views stay");
    assert!(!dock::has(&dock, Pane::Graph) && !dock::has(&dock, Pane::Devices) && back.graph_float);
    assert_eq!(hidden, saved_hidden, "the hidden bottom panel keeps its saved placement");
    // From then on the layout is used as saved: a graph pane brought back stays a pane.
    let mut dock = dock;
    dock::graph_below(&mut dock);
    let mut again = Settings { layout: Some(dock), layout_version: 4, ..back.clone() };
    let (dock, _) = again.take_layout();
    assert!(dock::has(&dock, Pane::Graph) && !again.graph_float, "graph in its pane, not floating");
}
