use super::*;
use crate::app::{dock, egui, views};

fn pair(ctx: &egui::Context) -> TakViewerApp {
    let mut app = TakViewerApp::build(ctx, None, vec![], None, None);
    app.window.settings_read_only = true;
    app.dock = dock::default_layout_for(&[0, 1]);
    for (slot, path) in ["A.takm", "B.takm"].into_iter().enumerate() {
        let (_, rx) = std::sync::mpsc::channel();
        app.views[slot].show(views::sample_data(path, &["M"]), rx, slot + 1, 1., 0.);
    }
    app.active = 0;
    app
}

#[test]
fn d9_tab_comment_token_excludes_every_inside_alias() {
    let ctx = egui::Context::default();
    let mut app = pair(&ctx);
    let a = app.layout_tabs.active_id().unwrap();
    let shared = app.views[0].shared_file().unwrap();
    app.views[1].show_shared_file(shared.clone(), 3, 1., 0.);
    let b = app.new_layout_tab();
    app.dock = dock::default_layout_for(&[0]);
    app.views[0].show_shared_file(shared, 4, 1., 0.);
    app.switch_layout_tab(a);
    app.views[0].comments.pending = 1;
    let token = app.tab_discard_token().unwrap();
    let _removed = app.layout_tabs.take_tab(b).unwrap();
    assert!(app.check_tab_removal(&Request { discard: Some(token), ..Default::default() }).is_err());
}

#[test]
fn d9_batch_closes_and_overlay_tokens() {
    let ctx = egui::Context::default();
    for action in ["others", "saved", "all"] {
        let mut app = pair(&ctx);
        let mut req = Request { set: Some(format!("close={action}")), ..Default::default() };
        req.prepare();
        app.agent_request(req.id.as_deref().unwrap(), req.kind(), &req, 0., &ctx).unwrap();
        assert_eq!(app.editor_rows().len(), usize::from(action == "others"));
    }
    let mut app = pair(&ctx);
    let shared = app.views[1].shared_file().unwrap();
    app.views[0].overlays[0] = Some(views::Overlay::from_shared(shared).unwrap());
    app.views[0].overlays[0].as_mut().unwrap().owner_mut().comments.pending = 1;
    let state = app.live_view(&Request::default(), 0., &ctx).unwrap();
    assert!(state["overlay_tokens"]["2"].is_string());
    assert_ne!(state["overlay_tokens"]["2"], state["discard_token"]);
    assert_ne!(state["overlay_tokens"]["2"], state["overlay_tokens"]["all"]);
    assert_ne!(state["close_tokens"]["all"], state["exit_discard_token"]);
}
