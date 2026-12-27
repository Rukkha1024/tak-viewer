use super::*;
use crate::app::{egui, views};

fn sample() -> TakViewerApp {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    let (_, rx) = std::sync::mpsc::channel();
    let data = views::sample_with_plates("test.takm", &["Heel", "Heel", "Toe"]);
    app.views[0].show(data, rx, 1, 1., 0.);
    app
}

#[test]
fn d9_ambiguous_cell_requires_unique_marker() {
    let mut app = sample();
    app.display_control("graph", "channels").unwrap();
    let before = app.views[0].graph.layout.clone();
    assert!(app.display_control("cell", "1,Heel").unwrap_err().contains("Heel"));
    assert_eq!(before, app.views[0].graph.layout);
    app.display_control("cell", "1,Toe").unwrap();
}

#[test]
fn d9_tracks_have_no_value_lanes() {
    let mut app = sample();
    app.set_graph_float(false);
    app.display_control("graph", "tracks").unwrap();
    assert!(app.display_control("values", "1,6,20").is_err());
    assert!(app.display_control("values", "2").is_err());
    assert!(!app.views[0].graph.zoomed());
}

#[test]
fn d9_empty_cells_and_single_cell_enlarge_refuse() {
    let mut app = sample();
    app.display_control("graph", "channels").unwrap();
    app.display_control("shape", "1,2").unwrap();
    assert!(app.display_control("enlarge", "1").is_err());
    assert!(app.display_control("cell", "2,close").is_err());
    app.display_control("cell", "2,Toe").unwrap();
    app.display_control("enlarge", "1").unwrap();
    assert_eq!(app.views[0].graph.enlarged, Some(0));
}

#[test]
fn d9_plate_lines_require_offered_channels() {
    let mut app = sample();
    assert!(app.display_control("lines", "Fx").is_err());
    app.display_control("plate", "2").unwrap();
    assert!(app.display_control("lines", "Fx,Mz").is_err());
    app.display_control("lines", "Fx,Fz").unwrap();
}

#[test]
fn d9_joint_needs_model() {
    let mut app = sample();
    assert!(app.display_control("joint", "pelvis,thigh_l").is_err());
    assert!(app.views[0].graph.joint_focus.is_none());
}

#[test]
fn d9_anatomy_state_distinguishes_sides_and_reports_ids() {
    let mut app = sample();
    let ctx = egui::Context::default();
    for side in [0,1] {
        app.anatomy.panel.pick = Some(crate::anatomy::panel::Pick {row:4,side:Some(side)});
        let state = app.control_display(&ctx);
        assert_eq!(state["pick_side"], side);
        assert_eq!(state["hidden_ids"], serde_json::json!([]));
    }
}
