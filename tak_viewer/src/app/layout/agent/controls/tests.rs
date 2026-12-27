use super::*;
use crate::app::views;

fn sample(ctx: &egui::Context) -> TakViewerApp {
    let mut app = TakViewerApp::build(ctx, None, vec![], None, None);
    app.window.settings_read_only = true;
    app.dock = dock::default_layout_for(&[0]);
    let (_, rx) = std::sync::mpsc::channel();
    app.views[0].show(views::sample_data("test.takm", &["Heel","Heel","Toe"]), rx, 1, 1., 0.);
    app
}

#[test]
fn d9_fixed_history() {
    let ctx = egui::Context::default();
    let mut app = sample(&ctx);
    for s in ["trail=1","trail-all=on"] {
        assert!(app.apply_control(s, &Request::default(), 0., &ctx).is_err());
    }
    app.apply_control("history=off", &Request::default(), 0., &ctx).unwrap();
    assert!(!app.settings.scene.history);
}

#[test]
fn d9_follow_pivot_after_seek() {
    let ctx = egui::Context::default();
    let mut app = sample(&ctx);
    app.views[0].select(2, false);
    app.views[0].toggle_follow();
    let state = app.live_view(&Request { frame: Some(5), ..Default::default() }, 0., &ctx).unwrap();
    let p = app.views[0].update_follow_target().unwrap();
    assert_eq!(state["camera"]["pivot"], json!([p.x,p.y,p.z]));
}

#[test]
fn d9_fit_missing_selection() {
    let ctx = egui::Context::default();
    let mut app = sample(&ctx);
    app.views[0].selected.insert(99);
    assert!(app.apply_control("fit=selection", &Request::default(), 0., &ctx).is_err());
}

#[test]
fn d9_visible_selection_refreshes_linked_labeling() {
    let ctx = egui::Context::default();
    let mut app = sample(&ctx);
    app.settings.labeling_link = true;
    app.settings.scene.unlabeled = true;
    let v = &mut app.views[0];
    v.scene_rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800., 600.));
    app.apply_control("select=visible", &Request::default(), 0., &ctx).unwrap();
    let v = &app.views[0];
    let marker = v.primary.unwrap();
    assert_eq!(v.labels.linked_pick.track, Some(v.data.as_ref().unwrap().markers[marker].uid));
}

#[test]
fn d9_panel_button() {
    let ctx = egui::Context::default();
    let mut app = sample(&ctx);
    app.apply_control("panel=anatomy,on", &Request::default(), 0., &ctx).unwrap();
    assert!(app.settings.scene.anatomy);
}

#[test]
fn d9_ambiguous_selection() {
    let ctx = egui::Context::default();
    let mut app = sample(&ctx);
    let err = app.live_view(&Request { select: Some("Heel".into()), ..Default::default() }, 0., &ctx).unwrap_err();
    assert!(err.contains("Heel") && err.contains("0101") && err.contains("0202"));
}

#[test]
fn d9_no_pan_while_following() {
    let ctx = egui::Context::default();
    let mut app = sample(&ctx);
    let v = &mut app.views[0];
    v.scene_rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400., 400.));
    v.select(2,false);
    v.toggle_follow();
    v.update_follow_target();
    assert!(app.apply_control("pan=10,20", &Request::default(), 0., &ctx).is_err());
}
