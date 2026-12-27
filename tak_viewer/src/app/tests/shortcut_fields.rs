//! A focused field commits through its own control, without a shortcut stroke.
use super::{graph_cells::{cells_app, cells_texts}, shortcut_routes::{click_text, finish, record}, support::*};
use crate::app::*;

fn check(app: &mut TakViewerApp, keyboard: &str, mouse: &str) {
    let rows = finish(app, false);
    for (by, via) in [("keyboard", keyboard), ("mouse", mouse)] {
        assert!(rows.iter().any(|r| r["source"]["by"] == by && r["source"]["via"] == via
            && r["source"]["shortcut"].is_null()), "{by} {via} {:?}", rows.iter()
                .map(|r| (&r["kind"], &r["source"])).collect::<Vec<_>>());
    }
}

fn commit(ctx: &egui::Context, app: &mut TakViewerApp, enter: bool) {
    if enter {
        run_frame(ctx, app, &[(Modifiers::NONE, Key::Enter)]);
    } else {
        let at = app.view().scene_rect.center();
        click_at(ctx, app, at);
    }
    frame_with(ctx, app, vec![]);
}

#[test]
fn frame_and_work_range_commit_by_enter_or_click() {
    for work in [false, true] {
        let ctx = egui::Context::default();
        let mut app = one_view(&ctx);
        if work { app.views[0].pb.set_working_range(2, 5, 0.0); }
        let _log = record(&ctx, &mut app, "route_transport_field");
        for (value, enter) in [(4, true), (3, false)] {
            let at = if work {
                let scene = app.view().scene_rect;
                let out = frame_with(&ctx, &mut app, vec![]);
                let old = app.view().pb.working_range().0.to_string();
                text_rects(&out, &old).into_iter().find(|r|
                    r.center().y > scene.bottom() + playback::TRANSPORT_TOP
                    && scene.x_range().contains(r.center().x)).unwrap().center()
            } else {
                ctx.read_response(playback::frame_box_id(0).with("hot")).unwrap().rect.center()
            };
            click_at(&ctx, &mut app, at);
            frame_with(&ctx, &mut app, vec![egui::Event::Text(value.to_string())]);
            commit(&ctx, &mut app, enter);
            let pb = &app.view().pb;
            assert_eq!(if work { pb.working_range().0 } else { pb.frame }, value);
        }
        check(&mut app, "text_field", "text_field");
    }
}

#[test]
fn comment_removed_during_edit_is_cancelled_by_program() {
    let ctx = egui::Context::default();
    let dir = comment_dir("route_comment_removed");
    two_comments_on_disk(&dir);
    let mut app = comments_tab_app(&ctx, &dir, false);
    let _log = record(&ctx, &mut app, "route_comment_removed_log");
    let [_, _, cell, _] = cells_of(&ctx, &mut app, 1);
    double_click(&ctx, &mut app, cell);
    frame_with(&ctx, &mut app, vec![]);
    assert!(app.comment_edit.is_some());
    app.views[0].comments.take_load(views::CommentsLoad::read(&dir.join("none.takm")));
    frame_with(&ctx, &mut app, vec![]);
    assert!(app.comment_edit.is_none());
    let rows = finish(&mut app, false);
    let cancel = rows.iter().find(|row| row["kind"] == "comment_edit_cancel").unwrap();
    assert_eq!(cancel["source"]["actor"], "program");
    assert!(cancel["source"]["by"].is_null() && cancel["source"]["shortcut"].is_null());
}

#[test]
fn comment_strip_commit_by_enter_or_click() {
    let ctx = egui::Context::default();
    let dir = comment_dir("route_strip");
    let mut app = comment_app(&ctx, &dir, false);
    let _log = record(&ctx, &mut app, "route_strip_log");
    for (id, enter) in [(1, true), (2, false)] {
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::M)]);
        run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Enter)]);
        assert!(app.strip_writing());
        frame_with(&ctx, &mut app, vec![egui::Event::Text("note".into())]);
        commit(&ctx, &mut app, enter);
        until_saved(&ctx, &mut app);
        assert_eq!(app.view().comments.list.get(id).unwrap().text, "note");
    }
    check(&mut app, "text_field", "text_field");
}

#[test]
fn clear_binding_by_delete_or_context_menu() {
    let ctx = egui::Context::default();
    let dir = comment_dir("route_clear");
    let mut app = comment_app(&ctx, &dir, false);
    app.settings.comment_hotkeys.insert("Range OK".into(), "Alt+K".into());
    app.settings.comment_hotkeys.insert("Range bad".into(), "Alt+Shift+K".into());
    app.hotkey_window.open();
    let _log = record(&ctx, &mut app, "route_clear_log");
    click_text(&ctx, &mut app, "Add Comment: Range OK");
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::Delete)]);
    let out = frame_with(&ctx, &mut app, vec![]);
    let at = text_rects(&out, "Add Comment: Range bad")[0].center();
    right_click_at(&ctx, &mut app, at);
    click_text(&ctx, &mut app, "Clear");
    for name in ["Range OK", "Range bad"] { assert_eq!(app.settings.comment_hotkeys[name], ""); }
    check(&mut app, "list", "context_menu");
}

#[test]
fn graph_layout_commit_by_enter_or_button() {
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    let _log = record(&ctx, &mut app, "route_preset");
    for (name, enter) in [("Heel", true), ("Toe", false)] {
        let out = frame_with(&ctx, &mut app, vec![]);
        let shape = cells_texts(&app, &out, "1×1")[0].center();
        let out = click_at(&ctx, &mut app, shape);
        click_at(&ctx, &mut app, text_rects(&out, "+ Save layout")[0].center());
        frame_with(&ctx, &mut app, vec![egui::Event::Text(name.into())]);
        if enter { commit(&ctx, &mut app, true); } else { click_text(&ctx, &mut app, "Save"); }
        assert!(app.settings.graph_layouts().iter().any(|layout| layout.name == name));
    }
    check(&mut app, "text_field", "button");
}

#[test]
fn channel_name_commit_by_enter_or_click() {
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
    let _log = record(&ctx, &mut app, "route_channel_names");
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
    check(&mut app, "text_field", "text_field");
}

#[test]
fn markerset_move_by_menu_and_rename_by_enter() {
    let ctx = egui::Context::default();
    ctx.style_mut(|s| s.animation_time = 0.0);
    let dir = comment_dir("route_markerset");
    let (mut app, _) = super::com::open_converted(&ctx, &dir, "definitions",
        tak_core::sample_tak::sample_tak_for_definitions());
    app.show_pane(Pane::Markersets);
    for _ in 0..4 { frame_with(&ctx, &mut app, vec![]); }
    app.quiet();
    let _log = record(&ctx, &mut app, "route_markerset_log");
    for command in ["Move To Bottom", "Rename"] {
        let out = frame_with(&ctx, &mut app, vec![]);
        let at = text_rects(&out, "Empty").last().unwrap().center();
        right_click_at(&ctx, &mut app, at);
        frame_with(&ctx, &mut app, vec![]);
        click_text(&ctx, &mut app, command);
        if command == "Rename" {
            for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
            frame_with(&ctx, &mut app, vec![egui::Event::Text("NewMarker".into())]);
            commit(&ctx, &mut app, true);
        }
        super::close_wait_until(&ctx, &mut app, |a| !a.marker_job_running(0) && a.views[0].edit_refresh.is_none());
        let labels = &app.views[0].data.as_ref().unwrap().take.label_groups[0].labels;
        assert_eq!(labels[2].0, if command == "Rename" { "NewMarker" } else { "Empty" });
    }
    check(&mut app, "text_field", "context_menu");
}
