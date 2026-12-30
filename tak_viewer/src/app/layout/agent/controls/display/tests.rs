use super::*;
use crate::app::{egui, views};
use serde_json::json;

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
    let uid = tak_core::tak::uid_hex(&app.views[0].data.as_ref().unwrap().markers[1].uid);
    app.display_control("cell", &format!("1,uid:{uid}")).unwrap();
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
fn live_graph_joint_swap_and_plate_lanes() {
    let mut app = sample();
    app.display_control("graph", "joints").unwrap();
    let before = app.views[0].graph.layout.clone().unwrap();
    assert_eq!(before.cells.len(), 6);
    app.display_control("swap", "1,6").unwrap();
    assert_eq!(app.views[0].graph.layout.as_ref().unwrap().cells[5], before.cells[0]);
    assert!(app.display_control("lanes", "1,Fx").is_err());
    app.display_control("graph", "plates").unwrap();
    app.display_control("lanes", "1,Fx,Fz").unwrap();
    assert!(matches!(&app.views[0].graph.layout.as_ref().unwrap().cells[0],
        Some(Cell::Plate { lanes, .. }) if lanes.0 == 5));
    assert!(app.display_control("lanes", "1,unknown").is_err());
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

fn with_body() -> TakViewerApp {
    let mut app = sample();
    app.settings.scene.anatomy = true;
    let view = &mut app.views[0];
    let mut scene = crate::anatomy::SceneFrame::sample(view.file_id, 0);
    scene.renderer = crate::anatomy::Renderer::new(std::sync::Arc::new(tak_core::anatomy::Model::bundled().unwrap()));
    view.anatomy = Some(scene);
    app
}

#[test]
fn d9_anatomy_state_distinguishes_sides_and_reports_ids() {
    let mut app = with_body();
    let ctx = egui::Context::default();
    for (id, side) in [("soleus_l", json!(0)), ("soleus_r", json!(1)), ("sacrum", json!(2)), ("soleus", json!(null))] {
        app.display_control("pick", id).unwrap();
        let state = app.control_display(&ctx);
        assert_eq!(state["pick_side"], side, "{id}");
        assert!(state["pick"].is_u64());
        assert_eq!(state["hidden_ids"], json!([]));
    }
}

/// The answer comes before the next frame and says what that frame shows.
#[test]
fn the_first_answer_after_the_body_is_off_has_no_choice() {
    let mut app = with_body();
    app.anatomy.driver = Some(crate::anatomy::driver::Driver::with_lines(&app.views[0], vec![]));
    let ctx = egui::Context::default();
    let mut display = |setting: &str| {
        let mut request = crate::platform::control::Request { set: Some(setting.into()), ..Default::default() };
        request.prepare();
        app.agent_request(request.id.as_deref().unwrap(), request.kind(), &request, 0., &ctx).unwrap()["display"].clone()
    };
    let on = display("pick=soleus_l,gluteus_maximus_r");
    assert_eq!((&on["pick_ids"], &on["anatomy_ready"]), (&json!(["gluteus_maximus_r", "soleus_l"]), &json!(true)));
    let off = display("anatomy=off");
    assert_eq!((&off["pick_ids"], &off["checks"], &off["pick"], &off["anatomy_ready"]), (&json!([]), &json!([]), &json!(null), &json!(false)));
}

/// The state names every row that the choice touches, so a command sees what list and body show.
#[test]
fn anatomy_state_says_how_much_of_each_row_is_chosen() {
    let ctx = egui::Context::default();
    assert_eq!(sample().control_display(&ctx)["checks"], json!([]), "no body yet");
    let mut app = with_body();
    assert_eq!(app.control_display(&ctx)["checks"], json!([]), "nothing chosen");
    app.display_control("pick", "rectus_femoris_r").unwrap();
    let state = app.control_display(&ctx);
    let rows: Vec<_> = state["checks"].as_array().unwrap().iter()
        .map(|r| (r["name"].as_str().unwrap(), r["left"].as_str().unwrap(), r["right"].as_str().unwrap(), r["middle"].as_str().unwrap())).collect();
    assert_eq!(rows, [("Lower body", "none", "part", "none"), ("Quads", "none", "part", "none"), ("Rectus femoris", "none", "all", "none")]);
    assert_eq!(state["checks"][2]["row"], state["pick"]);
}

#[test]
fn pick_takes_one_muscle_or_a_list() {
    let mut app = with_body();
    let ctx = egui::Context::default();
    let picked = |app: &TakViewerApp| { let state = app.control_display(&ctx); (state["pick_ids"].clone(), state["pick"].is_null()) };
    app.display_control("pick", "rectus_femoris_r").unwrap();
    assert_eq!(picked(&app), (json!(["rectus_femoris_r"]), false));
    app.display_control("pick", "rectus_femoris_r,vastus_lateralis_l,tibialis_anterior").unwrap();
    let several = json!(["rectus_femoris_r", "tibialis_anterior_l", "tibialis_anterior_r", "vastus_lateralis_l"]);
    assert_eq!(picked(&app), (several.clone(), true), "no single row");
    assert!(app.display_control("pick", "soleus_r,no_such_part").is_err());
    assert_eq!(picked(&app).0, several, "a wrong list changes nothing");
    app.display_control("pick", "none").unwrap();
    assert_eq!(picked(&app).0, json!([]));
}

#[test]
fn live_plate_ticks_cells_and_views() {
    let mut app = sample();
    let (_, rx) = std::sync::mpsc::channel();
    app.views[0].show(crate::model::plates::tests::walk("steps.takm", &crate::model::plates::tests::step()), rx, 2, 1., 0.);
    app.settings.combined_plates = crate::model::plates::tests::ticks(&["Elsewhere"]);
    app.display_control("graph", "channels").unwrap();
    app.display_control("combine", "2,1").unwrap();
    assert_eq!(app.settings.combined_plates, crate::model::plates::tests::ticks(&["Elsewhere", "Left", "Right"]));
    assert_eq!(app.combined_numbers(), [1, 2]);
    for bad in ["1,3", "0", "1,1", "Left"] { assert!(app.display_control("combine", bad).is_err(), "{bad}"); }
    app.display_control("shape", "2,2").unwrap();
    for (at, word) in ["plates", "plates:2", "cop:floor", "cop:0"].iter().enumerate() { app.display_control("cell", &format!("{},{word}", at + 1)).unwrap(); }
    app.display_control("cop", "3,time").unwrap();
    app.display_control("cop", "4,floor").unwrap();
    let floors: Vec<_> = app.views[0].graph.layout.as_ref().unwrap().cells.iter().flatten().map(Cell::is_floor).collect();
    assert_eq!(floors, [false, false, false, true]);
    for (name, bad) in [("cop", "1,floor"), ("cop", "3,map"), ("cop", "9,time"), ("cell", "1,cop:7")] { assert!(app.display_control(name, bad).is_err(), "{name}={bad}"); }
    app.display_control("combine", "none").unwrap();
    assert_eq!(app.settings.combined_plates, crate::model::plates::tests::ticks(&["Elsewhere"]));
}
