use crate::app::*;
use super::support::*;
use super::hidden_work::hidden_work_write_emg;
use crate::ui::channel_table::side_cell;
#[cfg(all(test, feature = "private-tests"))]
mod private_tests;

#[test]
fn last3_app_undo_blank() {
    use crate::model::activity::{Assignment, DeviceSignature};
    let mut results = vec![];
    for close in [false, true] {
        for side in ["L", "R"] {
            let ctx = egui::Context::default();
            ctx.style_mut(|s| s.animation_time = 0.);
            let mut a = views_with_plates(&ctx, 2);
            a.views[0].data = Some(emg_box_file("000001_tsta_x.takm", 16));
            a.views[1].data = Some(emg_box_file("000002_tstb_x.takm", 16));
            let sig = DeviceSignature::of(a.views[0].data.as_ref().unwrap(), 0).unwrap();
            let before = vec![
                Assignment { channel: 1, structure_id: "soleus_l".into() },
                Assignment { channel: 2, structure_id: "tibialis_anterior_r".into() },
            ];
            a.settings.emg_bindings.save(sig.clone(), None, before.clone()).unwrap();
            let settle = |a: &mut TakViewerApp| {
                for _ in 0..6 {
                    frame_with(&ctx, a, vec![]);
                }
            };
            a.show_settings = true;
            settle(&mut a);
            a.observe(false);
            side_for_all(&ctx, &mut a, side);
            settle(&mut a);
            assert_ne!(a.settings.emg_bindings.get(&sig, Some("TSTA")), before);
            run_frame(&ctx, &mut a, &[(ctrl(), Key::Z)]);
            settle(&mut a);
            assert_eq!(a.settings.emg_bindings.get(&sig, Some("TSTA")), before);
            if close {
                run_frame(&ctx, &mut a, &[(Modifiers::NONE, Key::Escape)]);
                settle(&mut a);
                assert!(!a.show_settings);
                a.activate(1);
                settle(&mut a);
                a.activate(0);
                settle(&mut a);
                a.show_settings = true;
                settle(&mut a);
            }
            focus_muscle(&ctx, 0);
            settle(&mut a);
            frame_with(&ctx, &mut a, vec![egui::Event::Text("rec fem".into())]);
            run_frame(&ctx, &mut a, &[(Modifiers::NONE, Key::Enter)]);
            settle(&mut a);
            assert_eq!(a.settings.emg_bindings.get(&sig, Some("TSTB")), before);
            let rows = a.settings.emg_bindings.get(&sig, Some("TSTA"));
            assert_eq!(rows, before);
            results.push(rows);
        }
    }
    assert_eq!(results[0], results[1], "same visible table after Ctrl+Z");
    assert_eq!(results[2], results[3], "same visible table after Esc and a pane roundtrip");
}

#[test]
fn last3_no_code_close() {
    use crate::model::activity::{Assignment, DeviceSignature};
    let ctx = egui::Context::default();
    ctx.style_mut(|s| s.animation_time = 0.);
    let mut a = views_with_plates(&ctx, 2);
    a.views[0].data = Some(emg_box_file("unknown.takm", 16));
    a.views[1].data = Some(emg_box_file("000002_tstb_x.takm", 16));
    let sig = DeviceSignature::of(a.views[0].data.as_ref().unwrap(), 0).unwrap();
    let before = vec![Assignment { channel: 0, structure_id: "soleus_r".into() }];
    a.settings.emg_bindings.save(sig.clone(), None, before.clone()).unwrap();
    let settle = |a: &mut TakViewerApp| {
        for _ in 0..6 {
            frame_with(&ctx, a, vec![]);
        }
    };
    a.show_settings = true;
    settle(&mut a);
    a.observe(false);
    let at = text_rects(&frame_with(&ctx, &mut a, vec![]), "Everyone")[0].center();
    click_at(&ctx, &mut a, at);
    settle(&mut a);
    side_for_all(&ctx, &mut a, "L");
    settle(&mut a);
    assert_ne!(a.settings.emg_bindings.get(&sig, None), before);
    run_frame(&ctx, &mut a, &[(Modifiers::NONE, Key::Escape)]);
    settle(&mut a);
    assert!(!a.show_settings);
    a.activate(1);
    settle(&mut a);
    a.undo_redo(&ctx, false);
    settle(&mut a);
    assert_eq!(a.settings.emg_bindings.get(&sig, None), before);
    a.activate(0);
    a.show_settings = true;
    settle(&mut a);
    for redo in [true, false, true, false] {
        a.undo_redo(&ctx, redo);
        settle(&mut a);
        let locked = a.settings.emg_bindings.clone();
        side_for_all(&ctx, &mut a, if redo { "R" } else { "L" });
        assert_eq!(a.settings.emg_bindings, locked);
    }
}

#[test]
fn review2_duplicate_disables_all() {
    use crate::model::activity::{Assignment,DeviceSignature,Bindings,reader};
    let mut take=emg_box_file("000000_tsta_x.takm",8).take.clone();
    take.analog.push(emg_box_file("000000_tsta_x.takm",16).take.analog[0].clone());
    take.device_names.push(take.device_names[0].clone());
    let data=tak_core::view_data::ViewData::build(take);
    let mut bindings=Bindings::default();
    let s=DeviceSignature::of(&data,0).unwrap();
    let b=DeviceSignature::of(&data,1).unwrap();
    let row=|channel:usize,id:&str| Assignment {channel,structure_id:id.to_owned()};
    bindings.save(s.clone(),Some("TSTA"),vec![row(0,"soleus_l")]).unwrap();
    bindings.save(b.clone(),None,vec![row(0,"soleus_r"),row(1,"rectus_femoris_r")]).unwrap();
    assert_eq!(reader::resolve(&data,&bindings,None).unwrap().len(),3);
    bindings.save(b,None,vec![row(0,"soleus_l"),row(1,"rectus_femoris_l")]).unwrap();
    assert!(reader::resolve(&data,&bindings,None).is_ok(),"{}",reader::resolve(&data,&bindings,None).err().unwrap());
}

#[test]
fn review2_press_during_load() {
    use crate::model::activity::{Assignment,DeviceSignature};
    let ctx = egui::Context::default();
    ctx.style_mut(|s| s.animation_time = 0.);
    let mut a=views_with_plates(&ctx,1);
    a.views[0].data=Some(emg_box_file("000000_tsta_x.takm",8));
    let next="000000_tstb_x.takm";
    let sig=DeviceSignature::of(a.views[0].data.as_ref().unwrap(),0).unwrap();
    let rows=vec![Assignment {channel:0,structure_id:"soleus_r".into()}];
    a.settings.emg_bindings.save(sig.clone(),None,rows.clone()).unwrap();
    a.show_settings=true;
    for _ in 0..8 {frame_with(&ctx,&mut a,vec![]);}
    a.hold_loads=true;
    a.open(&ctx,PathBuf::from(next));
    assert!(a.views[0].loading.is_some());
    let out=frame_with(&ctx,&mut a,vec![]);
    assert_eq!(a.anatomy.emg.person.as_deref(),Some("TSTA"));
    let all=text_rects(&out,"Short name")[0];
    let p=text_rects(&out,"L").into_iter().find(|r|(r.center().y-all.center().y).abs()<4. && r.left()>all.left()).unwrap().center();
    let button=|pressed|egui::Event::PointerButton{pos:p,button:egui::PointerButton::Primary,pressed,modifiers:Modifiers::NONE};
    frame_with(&ctx,&mut a,vec![egui::Event::PointerMoved(p)]);
    frame_with(&ctx,&mut a,vec![button(true)]);
    let tx=a.views[0].held.take().unwrap();
    tx.send(views::LoadMsg::Markers(Ok((std::sync::Arc::try_unwrap(emg_box_file(next,8)).ok().unwrap(),vec![])))).unwrap();
    frame_with(&ctx,&mut a,vec![button(false)]);
    frame_with(&ctx,&mut a,vec![]);
    assert_eq!(a.anatomy.emg.person.as_deref(),Some("TSTB"));
    assert_eq!(a.settings.emg_bindings.get(&sig,Some("TSTB")),rows,"press in AA, release in BB");
}


#[test]
fn review2_enable_after_first_paint() {
    let ctx = egui::Context::default();
    let mut a = emg_box_app(&ctx);
    a.settings.scene.anatomy = false;
    for _ in 0..6 { frame_with(&ctx, &mut a, vec![]); }
    assert_eq!(a.anatomy.emg.channels(), 16);
    a.settings.scene.anatomy = true;
    a.show_pane(Pane::Anatomy);
    for _ in 0..8 { frame_with(&ctx, &mut a, vec![]); }
    let out = frame_with(&ctx, &mut a, vec![]);
    assert_eq!(a.anatomy.panel.channels.count, 16);
    assert_eq!(text_rects(&out, "EMG Colors").len(), 1);
}

#[test]
fn review2_undo_person_across_panes() {
    use crate::model::activity::{Assignment, DeviceSignature};
    let ctx = egui::Context::default();
    ctx.style_mut(|s| s.animation_time = 0.);
    let mut a = views_with_plates(&ctx, 3);
    for (i, name) in ["000000_tsta_x.takm","000000_tstb_x.takm","000000_tstc_x.takm"].into_iter().enumerate() {
        a.views[i].data = Some(emg_box_file(name, 8));
    }
    let sig = DeviceSignature::of(a.views[0].data.as_ref().unwrap(),0).unwrap();
    a.settings.emg_bindings.save(sig.clone(), None, vec![Assignment {channel:0,structure_id:"soleus_r".into()}]).unwrap();
    a.show_settings = true;
    let settle = |a:&mut TakViewerApp| for _ in 0..6 {frame_with(&ctx,a,vec![]);};
    settle(&mut a);
    a.observe(false);
    let mut states = vec![a.settings.emg_bindings.clone()];
    for i in [1,0,2] {
        a.active = i;
        settle(&mut a);
        side_for_all(&ctx,&mut a,"L");
        states.push(a.settings.emg_bindings.clone());
        assert_eq!(states.last().unwrap().people(&sig).count(),states.len()-1);
    }
    for (redo, index, pane) in [(false,2,1),(false,1,2),(true,2,1),(false,1,2),(false,0,0),(true,1,0),(true,2,2),(true,3,1)] {
        a.active = pane;
        settle(&mut a);
        a.undo_redo(&ctx,redo);
        settle(&mut a);
        assert_eq!(a.settings.emg_bindings,states[index],"redo {redo}, pane {pane}, state {index}");
        let text = ron::to_string(&a.settings).unwrap();
        let again: Settings = ron::from_str(&text).unwrap();
        assert_eq!(again.emg_bindings,states[index]);
    }
}

#[test]
fn review2_anonymous_undo_first_overwrites() {
    use crate::model::activity::{Assignment,DeviceSignature};
    let ctx = egui::Context::default();
    ctx.style_mut(|s| s.animation_time = 0.);
    let mut a = views_with_plates(&ctx, 2);
    a.views[0].data = Some(emg_box_file("000000_tsta_x.takm",8));
    a.views[1].data = Some(emg_box_file("other.takm",8));
    let sig = DeviceSignature::of(a.views[0].data.as_ref().unwrap(),0).unwrap();
    a.show_settings = true;
    let settle = |a:&mut TakViewerApp| for _ in 0..6 {frame_with(&ctx,a,vec![]);};
    settle(&mut a);
    a.observe(false);
    let rows = vec![Assignment {channel:0,structure_id:"soleus_r".into()}];
    side_for_all(&ctx,&mut a,"R");
    focus_muscle(&ctx, 0);
    frame_with(&ctx,&mut a,vec![]);
    frame_with(&ctx,&mut a,vec![egui::Event::Text("sole".into())]);
    run_frame(&ctx,&mut a,&[(Modifiers::NONE,Key::Enter)]);
    assert_eq!(a.settings.emg_bindings.get(&sig,None),rows);
    a.undo_redo(&ctx,false);
    assert!(a.settings.emg_bindings.0.is_empty());
    a.activate(1);
    settle(&mut a);
    a.undo_redo(&ctx,true);
    settle(&mut a);
    assert_eq!(a.settings.emg_bindings.get(&sig,None),rows);
    assert!(a.anatomy.emg.person.is_none());
    side_for_all(&ctx,&mut a,"L");
    assert_eq!(a.settings.emg_bindings.get(&sig,None),rows,"no explicit click on Everyone");
}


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
#[ignore = "needs TAK_SELECTIVE_TEST_FILE, a TAK with EMG"]
fn actual_lazy_file_close_reopen_preserves_jobs_before_and_during_emg_read() {
    check_lazy_file_close_reopen(&tak_core::test_support::recording());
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

fn emg_box_file(name: &str, channels: usize) -> std::sync::Arc<tak_core::view_data::ViewData> {
    let mut take = views::sample_data(name, &["M"]).take;
    take.analog.push(tak_core::tak::AnalogDevice { channels: (0..channels).map(|i| tak_core::tak::AnalogChannel {
        name: format!("AnalogChannel{i}"), kind: "Analog".into(), dim: 1, frames: vec![].into(), values: vec![].into(),
    }).collect() });
    take.device_names.push(Some("EMG box".into()));
    std::sync::Arc::new(tak_core::view_data::ViewData::build(take))
}

/// A 16-channel EMG box in a file whose name carries a person.
fn emg_box_app(ctx: &egui::Context) -> TakViewerApp {
    let mut app = views_with_plates(ctx, 1);
    app.views[0].data = Some(emg_box_file("000001_tsta_balance.tak", 16));
    app.settings.scene.anatomy = true;
    app
}

/// The keyboard goes to the muscle of this row.
fn focus_muscle(ctx: &egui::Context, ch: usize) {
    let id = crate::ui::channel_table::muscle_field(ctx, ch);
    ctx.memory_mut(|m| m.request_focus(id));
}

/// The button in the head line that sets the side of every row.
fn side_for_all(ctx: &egui::Context, app: &mut TakViewerApp, side: &str) {
    let out = frame_with(ctx, app, vec![]);
    let all = text_rects(&out, "Short name")[0];
    let at = text_rects(&out, side).into_iter().find(|r| (r.center().y - all.center().y).abs() < 4.0 && r.left() > all.left()).unwrap();
    click_at(ctx, app, at.center());
    assert_eq!(text_rects(&frame_with(ctx, app, vec![]), "Short name")[0], all, "a click moves no row under the mouse");
}

/// The owner goes with the file on screen, also when it came and went while Settings was closed.
#[test]
fn a_file_of_the_next_person_ends_the_first_table_while_settings_is_closed() {
    let ctx = egui::Context::default();
    ctx.style_mut(|s| s.animation_time = 0.0);
    let mut app = emg_box_app(&ctx);
    let (first, second) = (app.views[0].data.clone(), emg_box_file("000002_tstb_balance.tak", 16));
    let settings = |app: &mut TakViewerApp, open: bool| {
        app.show_settings = open;
        for _ in 0..4 { frame_with(&ctx, app, vec![]); }
    };
    // The lit button above the rows, by its place in the table's state.
    let owner = |app: &mut TakViewerApp| { frame_with(&ctx, app, vec![]); crate::ui::channel_table::owner_shown(&ctx) };
    settings(&mut app, true);
    side_for_all(&ctx, &mut app, "R");
    let title = first.as_ref().unwrap().devices[0].title.clone();
    focus_muscle(&ctx, 3);
    frame_with(&ctx, &mut app, vec![]);
    frame_with(&ctx, &mut app, vec![egui::Event::Text("sole".into())]);
    app.observe(false);
    let undo = app.history.undo.len();
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Enter)]);
    assert_eq!(app.history.undo.len(), undo + 1);
    let device = app.anatomy.emg.devices[0].1.clone();
    let muscle = |app: &TakViewerApp, who| app.settings.emg_bindings.get(&device, who).first().map(|a| a.structure_id.clone());
    settings(&mut app, false);
    settings(&mut app, true);
    assert_eq!(owner(&mut app), Some("Everyone"), "looking at the body in between is still the first time");
    settings(&mut app, false);
    app.views[0].data = Some(second);
    frame_with(&ctx, &mut app, vec![]);
    assert_eq!(app.anatomy.panel.channels.used, [0, 1], "in use for the next person at once");
    app.views[0].data = first;
    frame_with(&ctx, &mut app, vec![]);
    settings(&mut app, true);
    assert_eq!(owner(&mut app), Some("This person"));
    side_for_all(&ctx, &mut app, "L");
    assert_eq!((muscle(&app, Some("TSTA")).as_deref(), muscle(&app, Some("TSTB")).as_deref()), (Some("soleus_l"), Some("soleus_r")));
    assert_eq!((app.history.undo.len(), app.anatomy.panel.channels.used), (undo + 2, [1, 0]));
    app.undo_redo(&ctx, false);
    assert_eq!(muscle(&app, Some("TSTA")).as_deref(), Some("soleus_r"));
}

/// What the panel offers for EMG in this picture must be true for the file on screen. Not a frame later, in this one.
fn check_emg_line(app: &TakViewerApp, out: &egui::FullOutput, when: &str) {
    if text_rects(out, "EMG Colors").is_empty() { return; }
    let view = &app.views[app.active];
    let has = view.data.as_ref().is_some_and(|d| (0..d.devices.len()).any(|i| crate::model::activity::DeviceSignature::of(d, i).is_some()));
    let done = view.data.as_ref().is_some_and(|d| !d.analog_pending && !d.is_preview() && !d.is_first_pose());
    assert_eq!(app.anatomy.panel.channels.count > 0, has, "{when}: EMG in the file {has}, read {done}");
    if has && app.settings.scene.anatomy && view.anatomy.is_some() { assert!(!text_rects(out, "Channels…").is_empty(), "{when}: no link"); }
}

fn orders<T: Copy>(rest: &[T]) -> Vec<Vec<T>> {
    if rest.is_empty() { return vec![vec![]]; }
    (0..rest.len()).flat_map(|i| {
        let mut others = rest.to_vec();
        let first = others.remove(i);
        orders(&others).into_iter().map(move |mut o| { o.insert(0, first); o })
    }).collect()
}

#[test]
fn the_panel_knows_the_devices_in_every_order() {
    #[derive(Clone, Copy, Debug)]
    enum Step { File, Body, Pane, Second, Settings }
    use Step::*;
    for order in orders(&[File, Body, Pane, Second, Settings]) {
        let ctx = egui::Context::default();
        ctx.style_mut(|s| s.animation_time = 0.0);
        let mut app = views_with_plates(&ctx, 2);
        app.settings.scene.anatomy = false;
        let look = |app: &mut TakViewerApp, step: &dyn std::fmt::Debug| for n in 0..3 {
            let out = frame_with(&ctx, app, vec![]);
            check_emg_line(app, &out, &format!("{order:?}, {n} after {step:?}"));
        };
        look(&mut app, &"start");
        for step in &order {
            match step {
                File => app.views[0].data = Some(emg_box_file("000001_tsta_balance.tak", 16)),
                Body => app.settings.scene.anatomy = true,
                Pane => { app.show_pane(crate::app::Pane::Anatomy); }
                Second => { app.activate(1); look(&mut app, &"the other pane"); app.activate(0); }
                Settings => { app.show_settings = true; look(&mut app, step); app.show_settings = false; }
            }
            look(&mut app, step);
        }
        assert_eq!(app.anatomy.panel.channels.count, 16, "{order:?}");
        let out = frame_with(&ctx, &mut app, vec![]);
        assert!(!text_rects(&out, "EMG Colors").is_empty(), "{order:?}: the panel is drawn");
    }
}

/// A file read to its end between press and release, or while a name is typed.
#[test]
fn a_name_typed_while_the_next_file_loads_reaches_neither_the_table_nor_a_hotkey() {
    let ctx = egui::Context::default();
    ctx.style_mut(|s| s.animation_time = 0.0);
    let mut app = views_with_plates(&ctx, 1);
    app.views[0].data = Some(emg_box_file("000001_tsta_balance.takm", 16));
    let device = crate::model::activity::DeviceSignature::of(app.views[0].data.as_ref().unwrap(), 0).unwrap();
    let rows = vec![crate::model::activity::Assignment { channel: 0, structure_id: "soleus_r".into() }];
    app.settings.emg_bindings.save(device, None, rows).unwrap();
    app.show_settings = true;
    for _ in 0..6 { frame_with(&ctx, &mut app, vec![]); }
    app.hold_loads = true;
    app.open(&ctx, PathBuf::from("000002_tstb_balance.takm"));
    focus_muscle(&ctx, 0);
    frame_with(&ctx, &mut app, vec![]);
    frame_with(&ctx, &mut app, vec![egui::Event::Text("tib a".into())]);
    app.observe(false);
    let before = (app.settings.emg_bindings.clone(), app.settings.channel_names.clone(), app.history.undo.len());
    let next = std::sync::Arc::try_unwrap(emg_box_file("000002_tstb_balance.takm", 16)).ok().unwrap();
    app.views[0].held.take().unwrap().send(views::LoadMsg::Markers(Ok((next, vec![])))).unwrap();
    let frame = |app: &TakViewerApp| (app.views[0].pb.frame, app.views[0].pb.playing, app.views[0].selected.clone(), app.hold.is_some());
    let mut state = None;
    for key in [Key::N, Key::T, Key::Enter, Key::U, Key::Space, Key::Q, Key::M] {
        let text = if key == Key::Enter { vec![] } else { vec![egui::Event::Text(key.name().to_lowercase())] };
        for pressed in [true, false] {
            frame_with(&ctx, &mut app, [vec![key_event(key, pressed, Modifiers::NONE)], if pressed { text.clone() } else { vec![] }].concat());
        }
        assert_eq!(app.anatomy.emg.person.as_deref(), Some("TSTB"));
        assert_eq!(state.get_or_insert_with(|| frame(&app)), &frame(&app), "{key:?} did something to the new file");
        assert!(app.show_settings && app.comment_edit.is_none());
    }
    app.observe(false);
    assert_eq!((app.settings.emg_bindings.clone(), app.settings.channel_names.clone(), app.history.undo.len()), before);
}

/// Two panes with a device of the same name: the table has the rows of the active one.
#[test]
fn the_table_follows_the_active_pane_when_devices_share_a_name() {
    let ctx = egui::Context::default();
    ctx.style_mut(|s| s.animation_time = 0.0);
    let mut app = views_with_plates(&ctx, 2);
    app.views[0].data = Some(emg_box_file("000001_tsta_balance.tak", 8));
    app.views[1].data = Some(emg_box_file("000001_tsta_walk.tak", 16));
    app.show_settings = true;
    for (active, channels) in [(0, 8), (1, 16), (0, 8)] {
        app.active = active;
        for _ in 0..4 { frame_with(&ctx, &mut app, vec![]); }
        assert_eq!(app.active, active);
        assert_eq!(app.anatomy.emg.devices[0].1.channels.len(), channels);
        let last = crate::ui::channel_table::muscle_field(&ctx, channels - 1);
        ctx.memory_mut(|m| m.request_focus(last));
        frame_with(&ctx, &mut app, vec![]);
        frame_with(&ctx, &mut app, vec![]);
        assert_eq!(ctx.memory(|m| m.focused()), Some(last), "row {}", channels - 1);
        focus_muscle(&ctx, channels);
        for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
        assert_eq!(ctx.memory(|m| m.focused()), None, "no row {channels}");
    }
}

const SAMPLE: [(&str, &str); 16] = [("TA", "tib"), ("EHL", "ext hal"), ("MG", "gas"), ("SOL", "sole"), ("PL", "fib"), ("RF", "rec"),
    ("VL", "vas"), ("ST", "semit"), ("RA", "rec"), ("EO", "ext ob"), ("IO", "int ob"), ("SCM", "ster"), ("GM", "glu"),
    ("ESC", "ere n"), ("EST", "ere up"), ("ESL", "ere")];

/// Everyone's row that a person's own row hides stays away after every press, and Undo and Redo restore all of it.
#[test]
fn presses_for_one_person_undo_and_redo_exactly() {
    use crate::model::activity::Assignment;
    let ctx = egui::Context::default();
    ctx.style_mut(|s| s.animation_time = 0.0);
    let mut app = emg_box_app(&ctx);
    for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
    let device = app.anatomy.emg.devices[0].1.as_ref().clone();
    let who = app.anatomy.emg.person.clone();
    let row = |channel, id: &str| Assignment { channel, structure_id: id.into() };
    app.settings.emg_bindings.save(device.clone(), who.as_deref(), vec![row(0, "soleus_l")]).unwrap();
    app.settings.emg_bindings.save(device.clone(), None, vec![row(1, "soleus_l")]).unwrap();
    ctx.data_mut(|d| d.insert_temp(egui::Id::new(crate::anatomy::panel::OPEN_CHANNELS), 3_u8));
    app.show_settings = true;
    for _ in 0..6 { frame_with(&ctx, &mut app, vec![]); }
    app.observe(false);
    let start = app.settings.emg_bindings.clone();
    let rows = |app: &TakViewerApp| app.settings.emg_bindings.get(&device, who.as_deref());
    assert_eq!(rows(&app), [row(0, "soleus_l")]);
    let typed = |app: &mut TakViewerApp, text: &str| {
        focus_muscle(&ctx, 0);
        frame_with(&ctx, app, vec![]);
        if text.is_empty() { run_frame(&ctx, app, &[(Modifiers::NONE, Key::Delete)]); }
        else { frame_with(&ctx, app, vec![egui::Event::Text(text.into())]); }
        run_frame(&ctx, app, &[(Modifiers::NONE, Key::Enter)]);
        run_frame(&ctx, app, &[(Modifiers::NONE, Key::Escape)]);
    };
    for (press, wanted) in [("head", vec![row(0, "soleus_r")]), ("letter", vec![row(0, "soleus_r")]),
        ("muscle", vec![row(0, "gluteus_maximus_l")]), ("clear", vec![]), ("Reset", vec![row(1, "soleus_l")])] {
        match press {
            "head" => side_for_all(&ctx, &mut app, "R"),
            "letter" => {
                frame_with(&ctx, &mut app, vec![]);
                click_at(&ctx, &mut app, side_cell(&ctx, 0, 1).center());
            }
            "muscle" => typed(&mut app, "gluteus max"),
            "clear" => typed(&mut app, ""),
            _ => {
                // Not the one of the time bar.
                let out = frame_with(&ctx, &mut app, vec![]);
                let head = text_rects(&out, "Short name")[0];
                let reset = text_rects(&out, "Reset").into_iter().find(|r| r.top() > head.bottom() && r.left() < head.left()).unwrap();
                click_at(&ctx, &mut app, reset.center());
            }
        }
        frame_with(&ctx, &mut app, vec![]);
        app.observe(false);
        let after = app.settings.emg_bindings.clone();
        assert_eq!(rows(&app), wanted, "{press}");
        app.undo_redo(&ctx, false);
        frame_with(&ctx, &mut app, vec![]);
        assert_eq!(app.settings.emg_bindings, start, "{press}: Undo");
        app.undo_redo(&ctx, true);
        frame_with(&ctx, &mut app, vec![]);
        assert_eq!(app.settings.emg_bindings, after, "{press}: Redo");
        app.undo_redo(&ctx, false);
        frame_with(&ctx, &mut app, vec![]);
    }
}

/// The table in Settings with a file on screen, the keyboard in the first muscle, nothing playing.
fn table_with_file(ctx: &egui::Context) -> TakViewerApp {
    ctx.style_mut(|s| s.animation_time = 0.0);
    let mut app = views_with_plates(ctx, 1);
    app.views[0].data = Some(emg_box_file("000001_tsta_balance.tak", 16));
    app.views[0].pb.pause();
    app.views[0].pb.set_frame(4, 0.0);
    app.show_settings = true;
    ctx.data_mut(|d| d.insert_temp(egui::Id::new(crate::anatomy::panel::OPEN_CHANNELS), 3_u8));
    for _ in 0..8 { frame_with(ctx, &mut app, vec![]); }
    app.observe(false);
    app
}

/// As from a keyboard: the letter of a key comes with it.
fn typed_key(ctx: &egui::Context, app: &mut TakViewerApp, key: Key) {
    let letter = match key { Key::Space => Some(" ".to_owned()), _ => Some(key.name().to_lowercase()).filter(|n| n.len() == 1) };
    let down = std::iter::once(key_event(key, true, Modifiers::NONE)).chain(letter.map(egui::Event::Text)).collect();
    for events in [down, vec![key_event(key, false, Modifiers::NONE)]] { frame_with(ctx, app, events); }
}

/// Space checks the box and plays nothing, arrows move the keyboard and not the picture, letters do nothing at all.
#[test]
fn the_viewers_own_keys_stay_out_while_a_box_has_the_keyboard() {
    let ctx = egui::Context::default();
    let mut app = table_with_file(&ctx);
    let device = app.anatomy.emg.devices[0].1.clone();
    let rows = |app: &TakViewerApp| app.settings.emg_bindings.get(&device, None).into_iter().map(|a| (a.channel, a.structure_id)).collect::<Vec<_>>();
    let left = vec![(0, "tibialis_anterior_l".to_owned())];
    let on_box = |ctx: &egui::Context| (0..2).find(|side| ctx.memory(|m| m.focused()).and_then(|id| ctx.read_response(id))
        .is_some_and(|r| r.rect == side_cell(ctx, 0, *side)));
    frame_with(&ctx, &mut app, vec![egui::Event::Text("tib".into())]);
    typed_key(&ctx, &mut app, Key::Tab);
    assert_eq!((on_box(&ctx), rows(&app)), (Some(0), vec![]));
    let undo = app.history.undo.len();
    typed_key(&ctx, &mut app, Key::Space);
    assert_eq!((rows(&app), app.views[0].pb.playing, app.views[0].pb.frame), (left.clone(), false, 4));
    app.observe(false);
    assert_eq!(app.history.undo.len(), undo + 1);

    let look = |app: &TakViewerApp| {
        let v = &app.views[0];
        format!("{:?}", (v.pb.playing, v.pb.frame, v.range, &v.selected, app.settings.scene.names, app.hold.is_some(), app.comment_edit.is_some(),
            v.data.as_ref().map(|d| std::sync::Arc::as_ptr(d)), rows(app), app.history.undo.len(), v.cam.yaw, v.cam.follow))
    };
    let before = look(&app);
    typed_key(&ctx, &mut app, Key::ArrowRight);
    assert_eq!((on_box(&ctx), look(&app)), (Some(1), before.clone()));
    typed_key(&ctx, &mut app, Key::ArrowLeft);
    assert_eq!((on_box(&ctx), look(&app)), (Some(0), before.clone()));
    for key in [Key::Home, Key::End, Key::Enter, Key::A, Key::B, Key::C, Key::D, Key::F, Key::G, Key::L, Key::M, Key::Q, Key::S, Key::T, Key::V, Key::X,
        Key::Z, Key::Delete] {
        typed_key(&ctx, &mut app, key);
        assert_eq!((on_box(&ctx), look(&app)), (Some(0), before.clone()), "{key:?}");
    }
    // Ctrl+Z still undoes what Space did.
    run_frame(&ctx, &mut app, &[(ctrl(), Key::Z)]);
    assert!(rows(&app).is_empty());
    // A press elsewhere takes the keyboard from the box, and Space plays again.
    let title = text_rects(&frame_with(&ctx, &mut app, vec![]), "Settings")[0].center();
    click_at(&ctx, &mut app, title);
    assert_eq!(on_box(&ctx), None);
    typed_key(&ctx, &mut app, Key::Space);
    assert!(app.views[0].pb.playing);
}

/// The same line holds for every control of Settings. Buttons of the panes leave plain keys to the player, as before.
#[test]
fn only_controls_in_settings_keep_plain_keys() {
    let ctx = egui::Context::default();
    let mut app = table_with_file(&ctx);
    let mut seen = std::collections::HashSet::new();
    // Down from the last row, then up from the first one to the top of Settings and on into the panes.
    for (from, step, count) in [(15, Modifiers::NONE, 12), (0, Modifiers::SHIFT, 90)] {
        focus_muscle(&ctx, from);
        for _ in 0..count {
            for pressed in [true, false] { frame_with(&ctx, &mut app, vec![key_event(Key::Tab, pressed, step)]); }
            let Some(id) = ctx.memory(|m| m.focused()) else { continue };
            if crate::ui::key_focus::text_input_focused(&ctx) || ctx.memory(|m| m.any_popup_open()) { continue; }
            // End goes the same way as Space. It presses no button and does not move the keyboard.
            let own = ctx.read_response(id).unwrap().layer_id.id == egui::Id::new("설정");
            app.views[0].pb.set_frame(4, 0.0);
            frame_with(&ctx, &mut app, vec![key_event(Key::End, true, Modifiers::NONE)]);
            assert_eq!(app.views[0].pb.frame, if own { 4 } else { 9 }, "in Settings {own}: {:?}", ctx.read_response(id).map(|r| r.rect));
            seen.insert((own, id));
        }
    }
    let count = |own| seen.iter().filter(|s| s.0 == own).count();
    assert!(count(true) >= 10 && count(false) >= 5, "{} in Settings, {} in the panes", count(true), count(false));
}

/// The panel's link leads into the table, and the panel counts what the table holds.
#[test]
fn channels_link_opens_the_table_ready_to_type() {
    let ctx = egui::Context::default();
    ctx.style_mut(|s| s.animation_time = 0.0);
    let mut app = emg_box_app(&ctx);
    frame_with(&ctx, &mut app, vec![]);
    assert_eq!(app.anatomy.panel.channels, crate::anatomy::panel::Channels { count: 16, used: [0, 0] });
    ctx.data_mut(|d| d.insert_temp(egui::Id::new(crate::anatomy::panel::OPEN_CHANNELS), 3_u8));
    app.show_settings = true;
    for _ in 0..6 { frame_with(&ctx, &mut app, vec![]); }
    let field = |ch| crate::ui::channel_table::muscle_field(&ctx, ch);
    assert_eq!(ctx.memory(|m| m.focused()), Some(field(0)));
    let out = frame_with(&ctx, &mut app, vec![]);
    let all = text_rects(&out, "Short name")[0];
    let r = text_rects(&out, "R").into_iter().find(|r| (r.center().y - all.center().y).abs() < 4.0).unwrap().center();
    click_at(&ctx, &mut app, r);
    focus_muscle(&ctx, 0);
    frame_with(&ctx, &mut app, vec![]);
    let last = text_rects(&frame_with(&ctx, &mut app, vec![]), "15")[0];
    assert!(last.bottom() < 960.0, "all sixteen rows are in the window: {last:?}");
    for (_, typed) in SAMPLE {
        frame_with(&ctx, &mut app, vec![egui::Event::Text(typed.into())]);
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Enter)]);
    }
    frame_with(&ctx, &mut app, vec![]);
    assert_eq!(app.anatomy.panel.channels, crate::anatomy::panel::Channels { count: 16, used: [0, 16] });
    // Esc in a field ends the typing, the next one closes the window.
    focus_muscle(&ctx, 2);
    frame_with(&ctx, &mut app, vec![]);
    frame_with(&ctx, &mut app, vec![egui::Event::Text("tib".into())]);
    for open in [true, false] {
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
        frame_with(&ctx, &mut app, vec![]);
        assert_eq!(app.show_settings, open);
    }
    assert_eq!(app.anatomy.panel.channels.used, [0, 16]);
}

/// `cargo test … channel_table_pictures -- --ignored '{out}/channel_table_pictures'`
#[test]
#[ignore = "writes pictures"]
fn channel_table_pictures() {
    let Some(dir) = std::env::args().find(|a| a.ends_with("channel_table_pictures") && a.contains('/')).map(PathBuf::from) else { return };
    std::fs::create_dir_all(&dir).unwrap();
    let ctx = egui::Context::default();
    ctx.style_mut(|s| s.animation_time = 0.0);
    let mut app = emg_box_app(&ctx);
    theme::install_fonts(&ctx);
    theme::apply(&ctx);
    app.show_pane(Pane::Anatomy);
    ctx.data_mut(|d| d.insert_temp(egui::Id::new(crate::anatomy::panel::OPEN_CHANNELS), 3_u8));
    app.show_settings = true;
    for _ in 0..6 { frame_with(&ctx, &mut app, vec![]); }
    save_window_picture(&ctx, &mut app, &dir.join("1_empty.png"));
    let field = |ch| crate::ui::channel_table::muscle_field(&ctx, ch);
    let title = app.views[0].data.as_ref().unwrap().devices[0].title.clone();
    let names = |count| SAMPLE.iter().enumerate().take(count).map(|(i, l)| (i, l.0.to_owned())).collect();
    app.settings.channel_names.insert(title.clone(), names(8));
    for (ch, (_, typed)) in SAMPLE.iter().enumerate() {
        focus_muscle(&ctx, ch);
        frame_with(&ctx, &mut app, vec![]);
        frame_with(&ctx, &mut app, vec![egui::Event::Text(typed.to_string())]);
        if ch == 4 || ch == 13 { save_window_picture(&ctx, &mut app, &dir.join(format!("2_typing_{ch}.png"))); }
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Enter)]);
        if ch != 7 { continue; }
        // Six rows have their side, two not yet.
        for ch in 0..6 {
            frame_with(&ctx, &mut app, vec![]);
            click_at(&ctx, &mut app, side_cell(&ctx, ch, 1).center());
        }
        frame_with(&ctx, &mut app, vec![egui::Event::PointerGone]);
        save_window_picture(&ctx, &mut app, &dir.join("3_half.png"));
        app.settings.channel_names.insert(title.clone(), names(16));
    }
    focus_muscle(&ctx, 13);
    frame_with(&ctx, &mut app, vec![]);
    frame_with(&ctx, &mut app, vec![egui::Event::Text("esc".into())]);
    save_window_picture(&ctx, &mut app, &dir.join("4_short_name.png"));
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Escape)]);
    let out = frame_with(&ctx, &mut app, vec![]);
    let all = text_rects(&out, "Short name")[0];
    let r = text_rects(&out, "R").into_iter().find(|r| (r.center().y - all.center().y).abs() < 4.0).unwrap().center();
    click_at(&ctx, &mut app, r);
    save_window_picture(&ctx, &mut app, &dir.join("5_done.png"));
    // The next person had the electrodes on the left leg.
    app.views[0].data = Some(emg_box_file("000002_tstb_balance.tak", 16));
    frame_with(&ctx, &mut app, vec![]);
    save_window_picture(&ctx, &mut app, &dir.join("6_next_person.png"));
    // One electrode was on the other leg.
    frame_with(&ctx, &mut app, vec![]);
    click_at(&ctx, &mut app, side_cell(&ctx, 3, 0).center());
    save_window_picture(&ctx, &mut app, &dir.join("7_one_row.png"));
    let everyone = text_rects(&frame_with(&ctx, &mut app, vec![]), "Everyone")[0].center();
    click_at(&ctx, &mut app, everyone);
    save_window_picture(&ctx, &mut app, &dir.join("8_everyone.png"));
    app.views[0].data = Some(emg_box_file("balance.tak", 16));
    for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
    save_window_picture(&ctx, &mut app, &dir.join("9_no_person_code.png"));
    // Two devices of one name in one file, and the same muscle on both.
    let mut take = emg_box_file("000002_tstb_balance.tak", 16).take.clone();
    take.analog.push(emg_box_file("000002_tstb_balance.tak", 8).take.analog[0].clone());
    take.device_names.push(take.device_names[0].clone());
    app.views[0].data = Some(std::sync::Arc::new(tak_core::view_data::ViewData::build(take)));
    let small = crate::model::activity::DeviceSignature::of(app.views[0].data.as_ref().unwrap(), 1).unwrap();
    app.settings.emg_bindings.save(small, Some("TSTB"), vec![crate::model::activity::Assignment { channel: 2, structure_id: "vastus_lateralis_r".into() }]).unwrap();
    for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
    save_window_picture(&ctx, &mut app, &dir.join("10_two_devices.png"));
    // Another file came while a name was typed.
    focus_muscle(&ctx, 5);
    frame_with(&ctx, &mut app, vec![]);
    frame_with(&ctx, &mut app, vec![egui::Event::Text("vas".into())]);
    app.views[0].data = Some(emg_box_file("000001_tsta_balance.tak", 16));
    for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
    save_window_picture(&ctx, &mut app, &dir.join("11_other_file.png"));
}
