use crate::app::*;
use super::support::*;
use super::key_focus::{delete_focus_app, delete_focus_click, delete_focus_event};

#[test]
fn merged_layout_rename_keeps_delete_away_from_marker_keys() {
    let ctx = egui::Context::default();
    let mut app = delete_focus_app(&ctx);
    run_frame(&ctx, &mut app, &[(Modifiers::NONE, Key::F2)]);
    assert!(app.layout_strip.is_renaming());
    frame_with(&ctx, &mut app, vec![delete_focus_event()]);
    assert!(!app.marker_job_running(0));
    assert_eq!(app.views[0].selected, BTreeSet::from([0]));
}

#[test]
fn merged_nonmarker_floating_forceplate_plot_blocks_delete() {
    let ctx = egui::Context::default();
    let mut app = views_with_plates(&ctx, 1);
    app.views[0].plate = Some(0);
    for _ in 0..3 { frame_with(&ctx, &mut app, vec![]); }
    let at = app.views[0].plate_rect.expect("forceplate graph").center();
    let mut events = delete_focus_click(at);
    events.push(delete_focus_event());
    frame_with(&ctx, &mut app, events);
    assert!(!app.marker_job_running(0), "forceplate plot Delete leaked to markers");
    assert_eq!(key_focus::target(&ctx), key_focus::Target::Blocked);
}
