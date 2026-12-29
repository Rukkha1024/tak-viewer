use crate::app::*;
use super::support::*;
use super::window_launch::startup_tab;
use eframe::{App, Storage};
use crate::command::window::StartupView;

#[test]
fn personal_eight_groups_through_window() {
    use serde_json::{json, Value};
    let root = tak_core::test_support::TempDir::new("personal_eight");
    let path = root.join("app.ron");
    let row = root.join("row.json");
    let call = |op: &str, group: &str, request: Value| {
        std::fs::write(&row, request.to_string()).unwrap();
        let args = [op.into(), group.into(), "--from".into(), row.display().to_string()];
        crate::command::settings::execute(&root, &args).unwrap_or_else(|_| panic!("{op} {group}"))["result"].clone()
    };
    let device = json!({"name":"demo","channels":[{"name":"1","kind":"analog","dim":1,"slots":10,"rate_millihz":1000000}]});
    let layout = json!({"name":"pair","rows":1,"cols":2,"cells":["Combined","Tracks"],"chosen":true});
    let mut swapped = layout.clone();
    swapped["cells"] = json!(["Tracks","Combined"]);
    let rows = [
        ("folder",json!(root.display().to_string()),json!("first"),json!("second")),
        ("channel",json!(["demo",0]),json!("TA"),json!("TB")),
        ("emg",json!([device,null]),json!([{"channel":0,"structure_id":"tibialis_anterior_r"}]),json!([])),
        ("layout",json!("pair"),layout.clone(),swapped.clone()),
        ("start",json!("graph"),layout,swapped),
        ("hotkey",json!("Range OK"),json!("F9"),json!("F10")),
        ("server",json!("demo"),json!({"platform":"linux","python":"python3"}),json!({"platform":"linux","python":"python"})),
        ("order",json!("extra"),json!(["A"]),json!(["B"])),
    ];
    for (group,key,before,_) in &rows {
        call("set",group,json!({"key":key,"value":before}));
    }
    let mut storage = FileLike::default();
    storage.kv = ron::de::from_bytes(&std::fs::read(&path).unwrap()).unwrap();
    let mut app = TakViewerApp::build(&egui::Context::default(), Some(&storage), vec![], None, None);
    assert_eq!(app.workspace.name_of(&root), Some("first"));
    app.workspace.set_name(&root,"second");
    let s = &mut app.settings;
    assert_eq!(s.channel_names["demo"][&0],"TA");
    crate::ui::channel_table::set_short_name(s.channel_names.get_mut("demo").unwrap(),0,"TB");
    let signature = serde_json::from_value(device).unwrap();
    assert_eq!(json!(s.emg_bindings.get(&signature,None)), rows[2].2);
    s.emg_bindings.save(signature,None,vec![]).unwrap();
    assert_eq!(json!(s.graph_layouts()[0]),rows[3].2);
    s.graph_layouts_mut()[0].cells.swap(0,1);
    assert_eq!(json!(s.graph_start()),rows[4].2);
    s.graph_start.as_mut().unwrap().cells.swap(0,1);
    assert_eq!(s.comment_hotkeys["Range OK"],"F9");
    s.comment_hotkeys.insert("Range OK".into(),"F10".into());
    assert_eq!(app.remote.manager.python_settings["demo"].explicit.as_deref(),Some("python3"));
    app.remote.manager.add_host("demo");
    app.remote.manager.set_python("demo","python").unwrap();
    assert_eq!(s.marker_order_for("extra"),["A"]);
    s.marker_orders.insert("extra".into(),vec!["B".into()]);
    app.save(&mut storage);
    storage.flush();
    assert_eq!(storage.writes,1);
    std::fs::write(&path,ron::to_string(&storage.kv).unwrap()).unwrap();
    for (group,key,_,after) in rows {
        assert_eq!(call("get",group,json!({"key":key})),after,"{group}");
    }
    call("set","order",json!({"key":"extra","value":["C"]}));
}

#[test]
fn v2a_15_unreadable_settings_cannot_be_saved_without_a_copy() {
    let mut storage = FileLike::default();
    storage.kv.insert(eframe::APP_KEY.into(), "(speed:invalid".into());
    let mut app = TakViewerApp::build(&egui::Context::default(), Some(&storage), vec![], None, None);
    assert_eq!(app.settings.speed, Settings::default().speed);
    // Closing a normal window calls save even with periodic saves disabled.
    app.save(&mut storage);
    storage.flush();
    assert_eq!(storage.writes, 0, "closing must preserve the unreadable settings");
    assert_eq!(storage.kv[eframe::APP_KEY], "(speed:invalid");
    assert!(!app.persist_egui_memory());
    assert_eq!(app.auto_save_interval(), Duration::MAX);
}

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
    app.start_test_action_log(&ctx, dir.join("settings_log"));
    click(&mut app, "Save", 0);
    wait(&mut app);
    let path = app.finish_action_log().unwrap().unwrap();
    let rows: Vec<_> = std::fs::read_to_string(path).unwrap().lines()
        .map(|s| serde_json::from_str::<serde_json::Value>(s).unwrap()).collect();
    let request = rows.iter().find(|r| r["kind"] == "comment_types_request").unwrap();
    assert_eq!(request["source"]["by"], "mouse");
    assert_eq!(request["source"]["via"], "button");
    for kind in ["comment_types_saved", "comment_types"] {
        let result = rows.iter().find(|r| r["kind"] == kind).unwrap();
        assert_eq!(result["source"]["by"], "mouse");
        assert_eq!(result["source"]["cause"], request["seq"]);
    }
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

fn settings_options(path: &Path, persist_window: bool) -> eframe::NativeOptions {
    eframe::NativeOptions { persistence_path: Some(path.to_owned()), persist_window, ..Default::default() }
}

#[test]
fn bundle1_actions_15_damaged_settings_log_one_notice_and_preserve_the_original() {
    use crate::app::settings::SettingsFile;
    for blocked in [false, true] {
        let ctx = egui::Context::default();
        let dir = tak_core::test_support::TempDir::new("bundle1_settings");
        let path = dir.join("app.ron");
        let broken = "(speed:invalid,private_field:DO_NOT_RECORD";
        let bytes = ron::to_string(&BTreeMap::from([(eframe::APP_KEY, broken)])).unwrap();
        std::fs::write(&path, &bytes).unwrap();
        if blocked { std::fs::hard_link(&path, dir.join("other")).unwrap(); }
        let mut options = settings_options(&path, true);
        let checked = TakViewerApp::prepare_settings_copy(&mut options);
        let retained = match &checked {
            Ok(Some(SettingsFile::Copied(copy))) if !blocked => copy.clone(),
            Err(original) if blocked => original.clone(),
            _ => panic!("unexpected settings recovery, blocked={blocked}"),
        };
        let mut storage = FileLike::default();
        storage.kv.insert(eframe::APP_KEY.into(), broken.into());
        let mut app = TakViewerApp::build_checked(&ctx, Some(&storage), vec![], None, None, None, checked);
        let message = app.notice.clone().unwrap();
        assert!(message.contains(&retained.display().to_string()));
        assert!(message.contains(if blocked { "저장하지 않아요" } else { "복사했어요" }));
        let _log = super::shortcut_routes::record(&ctx, &mut app, "bundle1_settings_log");
        for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
        assert!(app.notice.is_none());
        app.save(&mut storage);
        storage.flush();
        assert_eq!(storage.writes, if blocked { 0 } else { 1 });
        let rows = super::shortcut_routes::finish(&mut app, false);
        let notices = rows.iter().filter(|r| r["kind"] == "notice" && r["details"]["data"]["channel"] == "notice")
            .collect::<Vec<_>>();
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0]["details"]["data"]["notice"], message);
        assert_eq!(notices[0]["source"]["actor"], "program");
        let dismissals = rows.iter().filter(|r| r["kind"] == "escape" && r["details"]["data"]["window"] == "Notice")
            .collect::<Vec<_>>();
        assert_eq!(dismissals.len(), 1);
        assert_eq!(dismissals[0]["source"]["shortcut"], Key::Escape.name());
        assert!(!serde_json::to_string(&rows).unwrap().contains("DO_NOT_RECORD"));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        assert_eq!(std::fs::read_to_string(retained).unwrap(), bytes);
        assert_eq!(std::fs::read_to_string(path).unwrap(), bytes);
    }
}

#[test]
fn v2a_15_damaged_settings_get_one_exact_copy_before_saving() {
    use crate::app::settings::SettingsFile;
    let broken_app = ron::to_string(&BTreeMap::from([
        (eframe::APP_KEY, "(speed:invalid"), ("other", "이 값도 보관"),
    ])).unwrap();
    for bytes in [b"".as_slice(), b"\xff{", br#"{"window":"old"}"#, broken_app.as_bytes()] {
        let dir = tak_core::test_support::TempDir::new("settings_copy");
        let path = dir.join("app.ron");
        std::fs::write(&path, bytes).unwrap();
        let mut options = settings_options(&path, true);
        let checked = TakViewerApp::prepare_settings_copy(&mut options);
        let Ok(Some(SettingsFile::Copied(copy))) = &checked else { panic!("missing copy of {bytes:?}") };
        assert_eq!(copy.parent(), Some(dir.as_path()));
        assert_eq!(std::fs::read(copy).unwrap(), bytes);
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        let name = copy.file_name().unwrap().to_str().unwrap();
        let time = name.strip_prefix("app_").unwrap().strip_suffix(".ron").unwrap();
        let (day, clock) = time.trim_end_matches('Z').split_once('-').unwrap();
        assert_eq!((day.len(), clock.len()), (8, 6));
        assert!(day.bytes().chain(clock.bytes()).all(|b| b.is_ascii_digit()));
        assert!(options.persist_window);
        assert_eq!(options.persistence_path.as_ref(), Some(&path));
        let location = copy.display().to_string();
        let mut storage = FileLike::default();
        storage.kv.extend(ron::de::from_bytes::<BTreeMap<String, String>>(bytes).unwrap_or_default());
        let mut app = TakViewerApp::build_checked(
            &egui::Context::default(), Some(&storage), vec![], None, None, None, checked,
        );
        assert_eq!(app.settings.speed, Settings::default().speed);
        let notice = app.notice.take().unwrap();
        assert!(notice.contains("복사했어요") && notice.contains(&location), "{notice}");
        assert_eq!(app.auto_save_interval(), AUTO_SAVE);
        for _ in 0..2 {
            app.save(&mut storage);
            storage.flush();
        }
        assert_eq!(storage.writes, 2);
        assert!(eframe::get_value::<Settings>(&storage, eframe::APP_KEY).is_some());
        assert!(app.notice.is_none());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        assert_eq!(std::fs::read(location).unwrap(), bytes);
    }
}

#[test]
fn v2a_15_same_second_does_not_replace_an_earlier_copy() {
    let dir = tak_core::test_support::TempDir::new("settings_same_second");
    let path = dir.join("app.ron");
    let copy = |bytes: &[u8]| crate::app::settings::copy_settings(&path, bytes, "20261227-094000").unwrap();
    let before = copy(b"before");
    let after = copy(b"after");
    assert_eq!(after, dir.join("app_20261227-094000_2.ron"));
    assert_eq!(std::fs::read(before).unwrap(), b"before");
    assert_eq!(std::fs::read(after).unwrap(), b"after");
}

#[test]
fn v2a_15_failure_disables_native_window_and_app_writes_through_exit() {
    let dir = tak_core::test_support::TempDir::new("settings_unavailable");
    let path = dir.join("app.ron");
    let other = dir.join("other");
    std::fs::write(&other, b"do not change").unwrap();
    std::fs::hard_link(&other, &path).unwrap();
    let mut options = settings_options(&path, true);
    let checked = TakViewerApp::prepare_settings_copy(&mut options);
    assert_eq!(checked.as_ref().err(), Some(&path));
    assert!(!options.persist_window, "eframe saves geometry before App::save");
    assert_eq!(options.persistence_path, Some(PathBuf::new()), "None would use personal settings");
    let mut app = TakViewerApp::build_checked(&egui::Context::default(), None, vec![], None, None, None, checked);
    assert!(!app.window.settings_read_only && !app.no_persist, "normal window still permits edits");
    let notice = app.notice.take().unwrap();
    assert!(notice.contains("저장하지 않아요") && notice.contains(&path.display().to_string()));
    let mut storage = FileLike::default();
    for other_open in [true, false] {
        app.set_registration(None, other_open);
        assert!(!app.persist_egui_memory());
        assert_eq!(app.auto_save_interval(), Duration::MAX);
        app.save(&mut storage);
        storage.flush();
    }
    assert_eq!(storage.writes, 0);
    assert!(app.notice.is_none());
    assert_eq!(std::fs::read(path).unwrap(), b"do not change");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
}

#[test]
fn v2a_15_first_start_old_settings_and_read_only_runs_make_no_copy() {
    let dir = tak_core::test_support::TempDir::new("settings_normal");
    let path = dir.join("app.ron");
    let mut options = settings_options(&path, true);
    let launch = |options: &mut eframe::NativeOptions| {
        let checked = TakViewerApp::prepare_settings_copy(options);
        TakViewerApp::build_checked(&egui::Context::default(), None, vec![], None, None, None, checked)
    };
    let fresh = launch(&mut options);
    assert!(fresh.notice.is_none() && fresh.persist_egui_memory());
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    let old = ron::to_string(&BTreeMap::from([(eframe::APP_KEY, "(speed:0.75,)")])).unwrap();
    std::fs::write(&path, old.as_bytes()).unwrap();
    let loaded = launch(&mut options);
    assert_eq!(loaded.settings.speed, 0.75);
    assert!(loaded.notice.is_none() && loaded.persist_egui_memory());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), old);
    std::fs::write(&path, b"broken").unwrap();
    let mut read_only = settings_options(&path, false);
    assert!(matches!(TakViewerApp::prepare_settings_copy(&mut read_only), Ok(None)));
    assert_eq!(read_only.persistence_path.as_ref(), Some(&path));
    assert_eq!(std::fs::read(path).unwrap(), b"broken");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
}

#[test]
fn static_pick_is_remembered_in_settings_and_cleared_back_to_auto() {
    let ctx = egui::Context::default();
    let dir = tak_core::test_support::TempDir::new("static_pick_settings");
    let files = take_files(&dir, &["000001_tsta_walk.takm", "000001_tsta_static.takm"]);
    let (walk, still) = (&files[0], &files[1]);
    let walk_bytes = std::fs::read(walk).unwrap();
    let still_bytes = std::fs::read(still).unwrap();
    let walk_text = walk.to_str().unwrap();
    let key = crate::model::body::angles::person_key(walk);
    let still_text = still.to_string_lossy().into_owned();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    let (_tx, rx) = std::sync::mpsc::channel();
    app.views[0].show(views::sample_data(walk_text, &["M"]), rx, 10, 1.0, 0.0);
    app.choose_body_static(0, still.clone());
    assert_eq!(app.settings.static_picks.get(&key), Some(&still_text));
    assert_eq!(app.angles.picked_static(walk).as_deref(), Some(still));
    let text = ron::to_string(&app.settings).unwrap();
    let mut storage = FileLike::default();
    app.save(&mut storage);
    storage.flush();
    let saved: Settings = eframe::get_value(&storage, eframe::APP_KEY).unwrap();
    assert_eq!(saved.static_picks.get(&key), Some(&still_text));
    let mut restored = FileLike::default();
    restored.set_string(eframe::APP_KEY, text);
    let mut next = TakViewerApp::build(&ctx, Some(&restored), vec![], None, None);
    assert_eq!(next.settings.static_picks.get(&key), Some(&still_text));
    assert_eq!(next.angles.picked_static(walk).as_deref(), Some(still));
    let (_tx, rx) = std::sync::mpsc::channel();
    next.views[0].show(views::sample_data(walk_text, &["M"]), rx, 10, 1.0, 0.0);
    next.clear_body_static(0);
    assert!(next.settings.static_picks.is_empty());
    assert!(next.angles.picked_static(walk).is_none());
    let mut after = FileLike::default();
    next.save(&mut after);
    after.flush();
    let saved_after: Settings = eframe::get_value(&after, eframe::APP_KEY).unwrap();
    assert!(saved_after.static_picks.is_empty());
    assert_eq!(std::fs::read(walk).unwrap(), walk_bytes, "no take write");
    assert_eq!(std::fs::read(still).unwrap(), still_bytes, "no take write");
}

#[test]
fn screenshots_bench_and_command_runs_ignore_remembered_picks() {
    let ctx = egui::Context::default();
    let mut settings = Settings::default();
    settings.static_picks.insert("a.tak".into(), "/s/remembered.takm".into());
    let mut storage = FileLike::default();
    storage.set_string(eframe::APP_KEY, ron::to_string(&settings).unwrap());
    let normal = TakViewerApp::build(&ctx, Some(&storage), vec![], None, None);
    assert!(normal.angles.picked_static(Path::new("a.tak")).is_some());
    let mut bench = TakViewerApp::build(&ctx, Some(&storage), vec![], None, None);
    bench.set_command_run();
    assert!(bench.angles.picked_static(Path::new("a.tak")).is_none());
    assert!(bench.settings.static_picks.is_empty());
    let dir = tak_core::test_support::TempDir::new("static_pick_shot");
    let copy = dir.join("copy.ron");
    let text = ron::to_string(&BTreeMap::from([(eframe::APP_KEY, ron::to_string(&settings).unwrap())])).unwrap();
    std::fs::write(&copy, text).unwrap();
    let args = ["--screenshot", "out.png", "--settings-file", copy.to_str().unwrap()].map(String::from);
    let (auto, _) = crate::pictures::shot::parse_command(&args).unwrap();
    let shot = TakViewerApp::build(&ctx, None, vec![], auto, None);
    assert!(shot.angles.picked_static(Path::new("a.tak")).is_none());
    assert!(shot.settings.static_picks.is_empty());
}
