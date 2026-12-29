use crate::app::*;
use super::support::*;
use super::{close_wait_until, wait_for_close_edit};

fn os_drop_input(ctx: &egui::Context, app: &mut TakViewerApp, position: Option<egui::Pos2>, paths: &[PathBuf], drop: bool) -> egui::FullOutput {
    let mut raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 960.0))),
        focused: true,
        ..Default::default()
    };
    if let Some(p) = position { raw.events.push(egui::Event::PointerMoved(p)); }
    if drop { raw.dropped_files = paths.iter().map(|p| egui::DroppedFile { path: Some(p.clone()), ..Default::default() }).collect(); }
    else { raw.hovered_files = paths.iter().map(|p| egui::HoveredFile { path: Some(p.clone()), ..Default::default() }).collect(); }
    eframe::App::raw_input_hook(app, ctx, &mut raw);
    ctx.run(raw, |ctx| app.frame(ctx))
}

#[test]
fn desktop_raw_input_edge_batch_is_equal_split_and_one_action() {
    use dock::DropZone::*;
    for zone in [Left, Right, Above, Below] {
        for n in [1, 2, 3] {
            let ctx = egui::Context::default();
            let mut app = one_view(&ctx);
            app.hold_loads = true;
            frame_with(&ctx, &mut app, vec![]);
            let r = place_of(&app, Pane::View(0));
            let p = match zone {
                Left => egui::pos2(r.left()+3.0,r.center().y), Right => egui::pos2(r.right()-3.0,r.center().y),
                Above => egui::pos2(r.center().x,r.top()+3.0), Below => egui::pos2(r.center().x,r.bottom()-3.0), _ => unreachable!(),
            };
            let paths: Vec<_> = (0..n).map(|i| PathBuf::from(format!("no_such_dir_tak_viewer_test/drop_{i}.takm"))).collect();
            let seen = app.history.seen;
            os_drop_input(&ctx,&mut app,Some(p),&paths,false);
            assert_eq!(app.open_views().len(),1,"hover never opens a file");
            // No pointer movement on Drop (Windows OLE behavior); use tracked position.
            os_drop_input(&ctx,&mut app,None,&paths,true);
            assert_eq!(app.open_views().len(),1+n);
            assert_eq!(app.history.seen,seen+1,"one batch, one action");
            let rects = dock::view_rects(&app.dock,dock::NOMINAL_AREA);
            let rect = |slot| rects.iter().find(|(s,_)| *s == slot).unwrap().1;
            let areas: Vec<_> = (1..=n).map(|slot| rect(slot as u8).area()).collect();
            assert!(areas.iter().all(|a| (*a-areas[0]).abs()<1.0),"equal cells: {rects:?}");
            for (i,path) in paths.iter().enumerate() {
                assert_eq!(app.views[i+1].target(),Some(path.as_path()));
                let added = rect((i+1) as u8); let original = rect(0);
                assert!(match zone { Left=>added.right()<=original.left()+0.5,Right=>added.left()>=original.right()-0.5,Above=>added.bottom()<=original.top()+0.5,Below=>added.top()>=original.bottom()-0.5,_=>false });
            }
        }
    }
}

#[test]
fn desktop_strip_creates_one_tab_for_the_whole_batch_as_one_action() {
    let ctx = egui::Context::default(); let mut app = one_view(&ctx); app.hold_loads=true;
    frame_with(&ctx,&mut app,vec![]);
    let tabs=app.layout_tabs.tabs().len(); let seen=app.history.seen;
    let p=dock::layout_strip_rect(&app.dock).unwrap().center();
    let paths=vec![PathBuf::from("drop_a.TAK"),PathBuf::from("drop_b.TaKm")];
    os_drop_input(&ctx,&mut app,Some(p),&paths,false);
    os_drop_input(&ctx,&mut app,None,&paths,true);
    assert_eq!(app.layout_tabs.tabs().len(),tabs+1); assert_eq!(app.open_views(),vec![0,1]);
    assert_eq!(app.history.seen,seen+1);
    assert_eq!(app.views[1].target(),Some(paths[1].as_path()));
}

#[test]
fn desktop_center_refuses_batch_and_single_replacement_obeys_dirty_gate() {
    let ctx=egui::Context::default(); let mut app=one_view(&ctx); app.hold_loads=true;
    let _dir=comment_dir("desktop_center_undo");
    let fixtures=take_files(&_dir,&["before.tak","drop_a.tak","drop_b.takm"]);
    let (_,rx)=std::sync::mpsc::channel();
    app.views[0].show(views::sample_data(&fixtures[0].to_string_lossy(), &["M","N"]),rx,11,1.0,0.0);
    app.observe(false);
    frame_with(&ctx,&mut app,vec![]); let p=app.views[0].scene_rect.center(); let before=fixtures[0].clone();
    let paths=fixtures[1..].to_vec(); let seen=app.history.seen;
    os_drop_input(&ctx,&mut app,Some(p),&paths,true);
    assert_eq!(app.views[0].target(),Some(before.as_path())); assert_eq!(app.history.seen,seen); assert!(app.notice.as_ref().unwrap().contains("가장자리"));
    app.notice=None;
    os_drop_input(&ctx,&mut app,Some(p),&paths[..1],true);
    assert_eq!(app.open_views(),vec![0]); assert_eq!(app.views[0].target(),Some(paths[0].as_path())); assert_eq!(app.history.seen,seen+1);
}

#[test]
fn desktop_full_layout_refuses_edge_atomically_but_center_still_works() {
    use crate::platform::desktop_drop::Target;
    let ctx=egui::Context::default(); let mut app=one_view(&ctx); app.hold_loads=true;
    for i in 1..4 { app.open_side(&ctx,PathBuf::from(format!("full_{i}.tak"))); }
    frame_with(&ctx,&mut app,vec![]); let r=place_of(&app,Pane::View(0)); let p=egui::pos2(r.right()-2.0,r.center().y);
    let path=vec![PathBuf::from("fifth.takm")]; let seen=app.history.seen;
    assert_eq!(app.desktop_refusal(Target::View(0,dock::DropZone::Right),&path,None),Some(desktop_drop::Refusal::Views));
    os_drop_input(&ctx,&mut app,Some(p),&path,true);
    assert_eq!(app.open_views().len(),4); assert_eq!(app.history.seen,seen); assert!(app.notice.is_some());
    app.notice=None; let center=app.views[0].scene_rect.center();
    os_drop_input(&ctx,&mut app,Some(center),&path,true);
    assert_eq!(app.views[0].target(),Some(path[0].as_path())); assert_eq!(app.open_views().len(),4);
}

#[test]
fn desktop_file_cap_counts_hidden_tabs_and_pending_and_refuses_entire_batch() {
    use crate::platform::desktop_drop::Target;
    let ctx=egui::Context::default(); let mut app=one_view(&ctx); app.hold_loads=true;
    for i in 1..MAX_OPEN_FILES - 1 {
        if i%MAX_VIEWS==0 { app.new_layout_tab(); }
        app.open_side(&ctx,PathBuf::from(format!("cap_{i}.tak")));
    }
    let last = vec![PathBuf::from("source_30.tak")];
    assert_eq!(app.desktop_refusal(Target::NewTab, &last, None), None);
    app.desktop_drop_files(&ctx, Target::NewTab, last);
    assert_eq!(app.open_file_identities(None).len(), MAX_OPEN_FILES);
    frame_with(&ctx,&mut app,vec![]); let count=app.layout_tabs.tabs().len(); let seen=app.history.seen;
    let paths=vec![PathBuf::from("source_31.tak"),PathBuf::from("source_32.takm")];
    assert_eq!(app.desktop_refusal(Target::NewTab,&paths[..1],None),Some(desktop_drop::Refusal::Files));
    assert_eq!(app.desktop_refusal(Target::NewTab,&paths,None),Some(desktop_drop::Refusal::Files));
    let file_id = app.next_file_id;
    app.desktop_drop_files(&ctx,Target::NewTab,paths);
    assert_eq!(app.next_file_id, file_id);
    assert_eq!(app.layout_tabs.tabs().len(),count); assert_eq!(app.history.seen,seen); assert!(app.notice.as_ref().unwrap().contains("30개까지"));
    let repeated=vec![app.views[app.active].target().unwrap().to_path_buf()];
    assert_eq!(app.desktop_refusal(Target::NewTab,&repeated,None),None);
    app.notice=None; app.desktop_drop_files(&ctx,Target::NewTab,repeated);
    assert_eq!(app.layout_tabs.tabs().len(),count+1,"same document in another tab is allowed");
}

#[test]
fn desktop_ignores_other_files_and_hover_cancel_clears_preview() {
    let ctx=egui::Context::default(); let mut app=one_view(&ctx); app.hold_loads=true;
    frame_with(&ctx,&mut app,vec![]); let r=place_of(&app,Pane::View(0)); let p=egui::pos2(r.right()-2.0,r.center().y);
    let path=vec![PathBuf::from("hover.tak")];
    os_drop_input(&ctx,&mut app,Some(p),&path,false); assert!(!app.desktop_hover.paths.is_empty());
    os_drop_input(&ctx,&mut app,None,&[],false); assert!(app.desktop_hover.paths.is_empty()); assert!(app.desktop_hover.position.is_none());
    let old=app.views[0].target().unwrap().to_path_buf(); let seen=app.history.seen;
    os_drop_input(&ctx,&mut app,Some(p),&[PathBuf::from("notes.txt")],true);
    assert_eq!(app.views[0].target(),Some(old.as_path())); assert_eq!(app.history.seen,seen);
}

#[test]
fn desktop_folder_drop_keeps_workspace_and_non_take_files_do_not_consume_a_view() {
    let ctx=egui::Context::default(); let mut app=one_view(&ctx); app.hold_loads=true;
    let _dir=comment_dir("desktop_drop_folder"); let dir=_dir.to_path_buf();
    frame_with(&ctx,&mut app,vec![]); let p=app.views[0].scene_rect.center();
    let incoming=dir.join("chosen.TAKM");
    os_drop_input(&ctx,&mut app,Some(p),&[dir.clone(),dir.join("ignored.txt"),incoming.clone()],true);
    assert!(app.workspace.roots().contains(&dir));
    assert_eq!(app.views[0].target(),Some(incoming.as_path())); assert_eq!(app.open_views(),vec![0]);
}

#[test]
fn desktop_center_dirty_last_reference_cancel_preserves_edits_and_file() {
    let ctx=egui::Context::default(); let _dir=comment_dir("desktop_drop_dirty");
    let source=_dir.join("source.takm"); make_takm(&source);
    let mut app=TakViewerApp::build(&ctx,None,vec![],None,None);
    app.open(&ctx,source.clone());
    close_wait_until(&ctx,&mut app,|a| a.views[0].data.is_some() && !a.views[0].busy());
    app.views[0].select(0,false); app.views[0].pb.frame=10;
    let before=app.views[0].edit_document.as_ref().unwrap().lock().unwrap().revision();
    app.delete_selected(&ctx,0);
    wait_for_close_edit(&ctx,&mut app,before);
    assert!(app.views[0].marker_dirty());
    let p=app.views[0].scene_rect.center(); let destination=_dir.join("replacement.takm"); let seen=app.history.seen;
    os_drop_input(&ctx,&mut app,Some(p),&[destination],true);
    assert!(app.dirty_prompt.is_some()); assert_eq!(app.views[0].target(),Some(source.as_path()));
    let out=frame_with(&ctx,&mut app,vec![]); let cancel=text_rects(&out,"Cancel")[0].center();
    click_at(&ctx,&mut app,cancel);
    assert!(app.dirty_prompt.is_none()); assert!(app.views[0].marker_dirty()); assert_eq!(app.views[0].target(),Some(source.as_path())); assert_eq!(app.history.seen,seen);
}

fn anatomy_panel(ctx: &egui::Context, app: &mut TakViewerApp) -> egui::Rect {
    app.show_pane(Pane::Anatomy);
    frame_with(ctx, app, vec![]);
    app.anatomy.panel_rect.expect("the Anatomy panel is drawn")
}

#[test]
fn desktop_file_dropped_on_the_anatomy_panel_sets_the_static_and_opens_nothing() {
    let ctx = egui::Context::default();
    let mut app = one_view(&ctx);
    let panel = anatomy_panel(&ctx, &mut app);
    let still = PathBuf::from("chosen_static.tak");
    let out = os_drop_input(&ctx, &mut app, Some(panel.center()), &[still.clone()], false);
    assert!(filled(&out, theme::DROP_FILL).iter().any(|r| r.contains(panel.center())), "blue preview over the panel");
    os_drop_input(&ctx, &mut app, Some(panel.center()), &[still.clone()], true);
    assert_eq!(app.angles.picked_static(Path::new("a.tak")).as_deref(), Some(&still));
    assert_eq!(app.open_views(), vec![0]);
    assert_eq!(app.views[0].target(), Some(Path::new("a.tak")));
    assert!(app.notice.is_none());
}

#[test]
fn desktop_static_drop_on_a_dirty_take_asks_nothing_and_keeps_the_file() {
    let ctx = egui::Context::default();
    let _dir = comment_dir("desktop_drop_static_dirty");
    let source = _dir.join("source.takm");
    make_takm(&source);
    let still = _dir.join("chosen_static.takm");
    make_takm(&still);
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    anatomy_panel(&ctx, &mut app);
    app.open(&ctx, source.clone());
    close_wait_until(&ctx, &mut app, |a| a.views[0].data.is_some() && !a.views[0].busy());
    app.views[0].select(0, false);
    app.views[0].pb.frame = 10;
    let before = app.views[0].edit_document.as_ref().unwrap().lock().unwrap().revision();
    app.delete_selected(&ctx, 0);
    wait_for_close_edit(&ctx, &mut app, before);
    assert!(app.views[0].marker_dirty());
    frame_with(&ctx, &mut app, vec![]);
    let panel = app.anatomy.panel_rect.expect("the Anatomy panel is still drawn");
    let seen = app.history.seen;
    os_drop_input(&ctx, &mut app, Some(panel.center()), &[still.clone()], true);
    assert!(app.dirty_prompt.is_none(), "choosing a static asks nothing");
    assert!(app.views[0].marker_dirty());
    assert_eq!(app.views[0].target(), Some(source.as_path()));
    assert_eq!(app.open_views(), vec![0]);
    assert_eq!(app.angles.picked_static(&source).as_deref(), Some(&still));
    assert_eq!(app.history.seen, seen, "choosing a static is no undo step");
}

#[test]
fn desktop_two_files_on_the_anatomy_panel_choose_no_static() {
    let ctx = egui::Context::default();
    let mut app = one_view(&ctx);
    let panel = anatomy_panel(&ctx, &mut app);
    let paths = [PathBuf::from("one.tak"), PathBuf::from("two.takm")];
    os_drop_input(&ctx, &mut app, Some(panel.center()), &paths, true);
    assert_eq!(app.notice.as_deref(), Some("static은 파일 하나만 놓아 주세요."));
    assert!(app.angles.picked_static(Path::new("a.tak")).is_none());
    assert_eq!(app.views[0].target(), Some(Path::new("a.tak")));
    assert_eq!(app.open_views(), vec![0]);
}

#[test]
fn desktop_drop_where_a_hidden_anatomy_panel_was_keeps_the_old_target() {
    let ctx = egui::Context::default();
    let mut app = one_view(&ctx);
    app.hold_loads = true;
    let panel = anatomy_panel(&ctx, &mut app);
    app.hide_pane(Pane::Anatomy);
    frame_with(&ctx, &mut app, vec![]);
    assert!(app.anatomy.panel_rect.is_none(), "a hidden panel is forgotten");
    let path = PathBuf::from("after_hide.tak");
    os_drop_input(&ctx, &mut app, Some(panel.center()), &[path.clone()], true);
    assert_eq!(app.views[0].target(), Some(path.as_path()));
    assert!(app.angles.picked_static(Path::new("a.tak")).is_none());
}

#[test]
fn desktop_static_drop_without_a_loaded_take_shows_a_notice() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    let panel = anatomy_panel(&ctx, &mut app);
    assert!(app.views[0].data.is_none());
    let path = PathBuf::from("no_take.tak");
    os_drop_input(&ctx, &mut app, Some(panel.center()), &[path], true);
    assert_eq!(app.notice.as_deref(), Some("먼저 걷기 파일을 열어 주세요."));
    assert!(app.views[0].data.is_none());
    assert_eq!(app.views[0].target(), None);
    assert_eq!(app.open_views(), vec![0]);
}
