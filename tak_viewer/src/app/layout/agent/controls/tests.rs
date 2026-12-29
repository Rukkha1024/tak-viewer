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
fn force_plate_commands_share_the_scene_and_clear_overrides() {
    let ctx = egui::Context::default();
    let mut app = sample(&ctx);
    let list = catalog();
    for setting in ["plates=off", "plate-light=on", "force-arrow=off", "plate-numbers=off",
                    "arrow-size=0.25", "minimum-force=0"] {
        let key = setting_name(setting).unwrap();
        assert!(list["on_off"].as_array().unwrap().iter().any(|name| name == key)
            || list["values"][key].is_string());
        app.apply_control(setting, &Request::default(), 0., &ctx).unwrap();
    }
    let state = app.control_display(&ctx);
    let scene = &state["scene"];
    assert_eq!(scene["plates"], false);
    assert_eq!(scene["plate_light"], true);
    assert_eq!(scene["force_arrow"], false);
    assert_eq!(scene["plate_numbers"], false);
    assert_eq!(scene["arrow_size"], 0.25);
    assert_eq!(scene["minimum_force"], 0.0);
    for bad in ["plate-light=no", "arrow-size=inf", "minimum-force=-1", "arrow-size=NaN", "arrow-size=1001"] {
        assert!(app.apply_control(bad, &Request::default(), 0., &ctx).is_err());
        assert_eq!(&app.control_display(&ctx)["scene"], scene);
    }
    for clear in ["arrow-size=file", "minimum-force="] {
        app.apply_control(clear, &Request::default(), 0., &ctx).unwrap();
    }
    assert_eq!((app.settings.scene.arrow_size, app.settings.scene.minimum_force), (None, None));
}

#[test]
fn force_plate_picture_options_apply_to_capture_and_screenshot() {
    use crate::pictures::{capture, shot};
    let args = |s: &str| s.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
    let flags = "--plate-light on --plates off --plate-numbers off --force-arrow off --arrow-size 0 --minimum-force 5";
    let capture = capture::parse(&args(&format!("--capture test.takm {flags}"))).unwrap().unwrap();
    let (shot, paths) = shot::parse_command(&args(&format!("--screenshot a.png --plate-settings {flags} test.takm"))).unwrap();
    assert_eq!(paths, ["test.takm"]);
    for (shot, plan) in [(shot, None), (None, Some(capture))] {
        let settings_open = shot.is_some();
        let app = TakViewerApp::build(&egui::Context::default(), None, vec![], shot, plan);
        assert_eq!(app.show_settings, settings_open);
        let scene = &app.settings.scene;
        assert!(scene.plate_light && !scene.plates && !scene.plate_numbers && !scene.force_arrow);
        assert_eq!((scene.arrow_size, scene.minimum_force), (Some(0.), Some(5.)));
    }
    for bad in ["--plate-light", "--plates maybe", "--arrow-size -2", "--arrow-size 1001", "--minimum-force NaN"] {
        assert!(shot::parse_command(&args(&format!("--screenshot a.png {bad}"))).is_err());
        assert!(capture::parse(&args(&format!("--capture test.takm {bad}"))).is_err());
    }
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
