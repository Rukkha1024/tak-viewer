use crate::app::*;
use super::support::*;
use super::hidden_work::hidden_work_write_emg;

#[test]
fn channel_name_enter_and_blur_each_record_one_committed_app_action() {
    let ctx=egui::Context::default(); let mut app=views_with_plates(&ctx,1);
    let mut take=views::sample_data("names.tak", &["M"]).take;
    take.analog.push(tak_core::tak::AnalogDevice {channels:(0..2).map(|i|tak_core::tak::AnalogChannel {
        name:format!("AnalogChannel{i}"),kind:"Analog".into(),dim:1,frames:vec![].into(),values:vec![].into(),
    }).collect()});
    let data=tak_core::view_data::ViewData::build(take); let device=data.devices[0].title.clone();
    app.views[0].data=Some(std::sync::Arc::new(data)); app.views[0].graph.layout=Some(crate::model::graph_cells::Layout::default());
    app.settings.channel_names.insert(device.clone(),[(0,"Before0".into()),(1,"Before1".into())].into());
    app.show_settings=true;
    for _ in 0..3 {frame_with(&ctx,&mut app,vec![]);} app.observe(false);
    let n=app.history.undo.len();
    let replace=|app:&mut TakViewerApp,old:&str,new:&str| {
        let out=frame_with(&ctx,app,vec![]); let p=text_rects(&out,old)[0].center(); click_at(&ctx,app,p);
        frame_with(&ctx,app,vec![egui::Event::Key{key:Key::A,physical_key:None,pressed:true,repeat:false,modifiers:ctrl()},egui::Event::Text(new.into())]);
    };
    replace(&mut app,"Before0","L TA");
    assert_eq!(app.settings.channel_names[&device][&0],"Before0","typing is draft only");
    run_frame(&ctx,&mut app,&[(Modifiers::NONE,Key::Enter)]);
    assert_eq!(app.settings.channel_names[&device][&0],"L TA"); assert_eq!(app.history.undo.len(),n+1);
    replace(&mut app,"Before1","R TA");
    let out=frame_with(&ctx,&mut app,vec![]);let p=text_rects(&out,"L TA")[0].center();click_at(&ctx,&mut app,p);
    assert_eq!(app.settings.channel_names[&device][&1],"R TA"); assert_eq!(app.history.undo.len(),n+2,"blur into another text field commits separately");
    app.undo_redo(&ctx,false); assert_eq!(app.settings.channel_names[&device][&1],"Before1");
    app.undo_redo(&ctx,false); assert_eq!(app.settings.channel_names[&device][&0],"Before0");
    app.undo_redo(&ctx,true); assert_eq!(app.settings.channel_names[&device][&0],"L TA");
}

#[test]
fn v036_settings_text_with_legacy_named_layout_loads_without_preference_loss() {
    let text=r#"(graph_opacity:37,workspace_roots:["C:\\Lab"],device_layouts:[(name:"EMG",rows:2,cols:2,cells:[Some(Channel(device:"아날로그 장치 1",channel:"AnalogChannel0")),None,None,None])])"#;
    let settings:Settings=ron::from_str(text).unwrap();
    assert_eq!(settings.graph_opacity,37); assert_eq!(settings.workspace_roots,vec!["C:\\Lab"]);
    assert!(settings.channel_names.is_empty());
    let mut data=views::sample_data("a", &["M"]);
    data.take.analog.push(tak_core::tak::AnalogDevice { channels:vec![tak_core::tak::AnalogChannel {
        name:"AnalogChannel0".into(),kind:"Analog".into(),dim:1,frames:vec![].into(),values:vec![].into(),
    }] });
    data=tak_core::view_data::ViewData::build(data.take);
    assert_eq!(settings.device_layouts[0].cells[0].as_ref().unwrap().resolve(&data),Some((0,vec![0])));
    let mut changed=settings.clone(); changed.channel_names.entry("아날로그 장치 1".into()).or_default().insert(0,"L TA".into());
    let copy:Settings=ron::from_str(&ron::to_string(&changed).unwrap()).unwrap();
    assert_eq!(copy.channel_names,changed.channel_names);
    assert_eq!(copy.device_layouts[0].cells[0].as_ref().unwrap().resolve(&data),Some((0,vec![0])));
}

#[test]
fn synthetic_lazy_file_close_reopen_preserves_jobs_before_and_during_emg_read() {
    let dir = comment_dir("lazy_close");
    let path = dir.join("emg.takm");
    hidden_work_write_emg(&path, 0, &[1.0, 2.0, 3.0]);
    check_lazy_file_close_reopen(&path);
}

#[test]
#[ignore = "needs input/static/000000_S01_static.tak"]
fn actual_lazy_file_close_reopen_preserves_jobs_before_and_during_emg_read() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../input/static/000000_S01_static.tak");
    assert!(path.is_file(), "missing recording {}", path.display());
    check_lazy_file_close_reopen(&path);
}

/// Close and reopen before and during the EMG read, then once more: same file, data and document, one read.
fn check_lazy_file_close_reopen(path: &Path) {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    let ready = |app: &mut TakViewerApp| {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            frame_with(&ctx, app, vec![]);
            if app.views[0].data.is_some() && app.views[0].loading.is_none() && !app.views[0].analog_work_pending() { break; }
            assert!(Instant::now() < deadline, "file must reopen without forcing EMG");
            std::thread::sleep(Duration::from_millis(1));
        }
        frame_with(&ctx, app, vec![]);
        assert!(app.views[0].data.as_ref().unwrap().emg_pending && !app.views[0].emg_requested);
    };
    app.open(&ctx, path.to_path_buf()); ready(&mut app);
    let first_id = app.views[0].file_id;
    let first_data = app.views[0].data.clone().unwrap();
    let document = app.views[0].edit_document.clone().unwrap();
    app.close_view(0); frame_with(&ctx, &mut app, vec![]);
    assert!(app.open_views().is_empty() && app.views[0].data.is_none());
    app.reopen_layout_item(); ready(&mut app);
    assert_eq!(app.views[0].file_id, first_id, "reopening retains the same view and reader");
    assert!(std::sync::Arc::ptr_eq(&first_data, app.views[0].data.as_ref().unwrap()),
        "reopening keeps the loaded marker and forceplate data");
    assert!(std::sync::Arc::ptr_eq(&document, app.views[0].edit_document.as_ref().unwrap()));
    app.views[0].graph.request_emg = true;
    app.views[0].request_emg(&ctx);
    assert!(app.views[0].emg_requested && app.views[0].emg_rx.is_some());
    app.close_view(0); frame_with(&ctx, &mut app, vec![]);
    app.reopen_layout_item();
    let data = app.views[0].data.as_ref().unwrap();
    assert!(std::sync::Arc::ptr_eq(&first_data, data) && data.emg_pending && app.views[0].emg_rx.is_some(),
        "reopening returns the same data, still waiting on the receiver of the first read");
    frame_with(&ctx, &mut app, vec![]);
    assert_eq!(app.views[0].file_id, first_id);
    assert!(std::sync::Arc::ptr_eq(&document, app.views[0].edit_document.as_ref().unwrap()));
    assert!(app.views[0].emg_requested || !app.views[0].data.as_ref().unwrap().emg_pending,
        "the in-flight read must survive closing and reopening");
    app.close_view(0); frame_with(&ctx, &mut app, vec![]);
    assert!(app.views[0].data.is_none(), "the same restored file closes again");
    app.reopen_layout_item();
    frame_with(&ctx, &mut app, vec![]);
    assert_eq!(app.views[0].file_id, first_id);
    assert!(std::sync::Arc::ptr_eq(&document, app.views[0].edit_document.as_ref().unwrap()));
    app.views[0].graph.request_emg = true;
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        frame_with(&ctx, &mut app, vec![]);
        if !app.views[0].data.as_ref().unwrap().emg_pending { break; }
        assert!(Instant::now() < deadline, "restored file must still load EMG on access");
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(app.views[0].load_steps.iter().filter(|(stage, _)| *stage == "emg").count(), 1);
}

#[test]
fn bench_state_retains_lazy_emg_failure_after_loading_finishes() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    let mut data = views::sample_data("failed_emg.tak", &["M"]);
    data.emg_pending = true;
    let (_tx, rx) = std::sync::mpsc::channel();
    app.views[0].show(data, rx, 17, 1.0, 0.0);
    app.views[0].emg_requested = true;
    let (tx, rx) = std::sync::mpsc::channel();
    app.views[0].emg_rx = Some((17, rx));
    tx.send(views::LoadMsg::Analog(Err("TAK changed during marker extraction".into()), 1.0)).unwrap();
    app.views[0].poll_analog();
    assert!(!app.bench_emg_pending(), "a completed failure is no longer pending");
    let state = app.bench_state();
    assert_eq!(state.views.len(), 1);
    assert!(!state.views[0].lazy_analog);
    assert!(state.views[0].emg_failure.as_ref().is_some_and(|error| error.contains("TAK changed")),
        "the benchmark must distinguish successful completion from a failed lazy read");
    assert!(state.views[0].file.ends_with("failed_emg.tak"));
}
