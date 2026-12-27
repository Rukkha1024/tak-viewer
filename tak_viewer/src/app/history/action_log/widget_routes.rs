//! Route checks use egui's real focus, press, release and commit events.
use super::*;
use crate::model::action_source::{By, Via};
use crate::ui::graph;
use crate::ui::action_queue::{graph_pointer, ui_action_from, text_source, widget_source};
use egui::{Event, Key, Modifiers, PointerButton, Pos2, RawInput, vec2};

fn key(key: Key, pressed: bool) -> Event {
    Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }
}

fn pointer(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }
}

#[test]
fn pointer_evidence() {
    let temp = tak_core::test_support::TempDir::new("pointer_evidence");
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.start_test_action_log(&ctx, temp.join("record"));
    let at = egui::pos2(80.4, 91.7);
    let rect = egui::Rect::from_center_size(at, vec2(80., 24.));
    for (events, icon) in [
        (vec![Event::PointerMoved(at)], egui::CursorIcon::Default),
        (vec![], egui::CursorIcon::PointingHand),
        (vec![pointer(at,true)], egui::CursorIcon::PointingHand),
        (vec![pointer(at,false)], egui::CursorIcon::PointingHand),
        (vec![Event::PointerGone], egui::CursorIcon::Default),
    ] {
        let _ = ctx.run(RawInput { events, ..Default::default() }, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let response = ui.put(rect, egui::Button::new("Test"));
                if response.clicked() {
                    let src = widget_source(&response, Via::Button);
                    assert!(json!(src)["rect"].is_array());
                    app.action_log.emit(src, "test_click", "Clicked", Value::Null);
                    let scene = ActionSource::user(By::Mouse, Some(Via::Scene)).scene(ctx, false);
                    assert_eq!(json!(scene)["pos"], json!([80,92]));
                    assert!(json!(Request::detached(scene).source()).get("pos").is_none());
                }
            });
            ctx.set_cursor_icon(icon);
            app.action_log.record_pointer(ctx);
        });
    }
    let saved = app.finish_action_log().unwrap().unwrap();
    let log = std::fs::read_to_string(saved).unwrap();
    let mut samples = vec![];
    let mut clicks = 0;
    for line in log.lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        if row["kind"] == "test_click" { clicks += 1; }
        else if row["details"]["what"] == "pointer" {
            samples.extend(row["details"]["samples"].as_array().unwrap().iter().cloned());
        } else { continue; }
        println!("{line}");
    }
    assert_eq!(clicks, 1);
    assert_eq!(samples.len(), 5);
    assert_eq!(samples[1][4], 4);
    assert_eq!(samples[2][5], 1);
    assert_eq!(samples[3][5], 0);
    assert!(samples[4][2].is_null());
}

#[test]
fn real_widget_routes_reach_the_recording() {
    let temp = tak_core::test_support::TempDir::new("widget_routes");
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.start_test_action_log(&ctx, temp.join("record"));
    let mut field = String::new();
    let mut request = None;
    let mut clicked = egui::Rect::NOTHING;
    let mut field_rect = egui::Rect::NOTHING;
    let mut frame = |events: Vec<Event>| {
        let mut centers = [Pos2::ZERO; 3];
        let _ = ctx.run(RawInput { events, ..Default::default() }, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let button = graph::conveniences::fit_button(ui, true, Via::Button);
                centers[0] = button.rect.center();
                if button.clicked() {
                    let source = widget_source(&button, Via::Button);
                    if button.clicked_by(PointerButton::Primary) {
                        clicked = button.rect;
                        request = app.action_log.request(source, "test_request", "Request", || Value::Null);
                    }
                }
                let edit = ui.text_edit_singleline(&mut field);
                centers[1] = edit.rect.center();
                if edit.lost_focus() {
                    field_rect = edit.rect;
                    ui_action_from(ctx, text_source(&edit), "test_field", "Committed", || Value::Null);
                }
                let (rect, _) = ui.allocate_exact_size(vec2(300.0, 80.0), egui::Sense::hover());
                centers[2] = rect.center();
                let extent = ui.id().with("test_graph");
                let before = graph::action_log_extent(ctx, extent);
                let place = graph::Place::cell(rect, 0.0, 1);
                graph::input(ui, extent, extent, &place, egui::Rect::NOTHING, (1, 3000), Some(1500), None, None);
                let after = graph::action_log_extent(ctx, extent);
                if before.is_some() && before != after {
                    ui_action_from(ctx, graph_pointer(), "test_wheel", "Zoom", || json!({"extent":after}));
                }
                if ui.input(|i| i.key_pressed(Key::F3)) {
                    ui_action_from(ctx, ActionSource::shortcut("F3"), "test_key", "Function", || Value::Null);
                }
                if ui.input(|i| i.key_pressed(Key::F4)) {
                    app.action_log.result(request.as_ref().unwrap(), "test_result", "Completed", || Value::Null);
                }
            });
            app.drain_actions(ctx);
        });
        centers
    };
    let [button, edit, plot] = frame(vec![]);
    frame(vec![key(Key::Tab, true)]);
    frame(vec![key(Key::Tab, false)]);
    frame(vec![key(Key::Enter, true)]);
    frame(vec![key(Key::Enter, false)]);
    frame(vec![key(Key::Space, true)]);
    frame(vec![key(Key::Space, false)]);
    frame(vec![Event::PointerMoved(button), pointer(button, true)]);
    frame(vec![pointer(button, false), key(Key::F3, true)]);
    frame(vec![key(Key::F3, false), key(Key::F4, true)]);
    frame(vec![key(Key::F4, false), Event::PointerMoved(plot)]);
    frame(vec![Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, 10.0), modifiers: Modifiers::NONE,
    }]);
    for enter in [true, false] {
        frame(vec![Event::PointerMoved(edit), pointer(edit, true)]);
        frame(vec![pointer(edit, false)]);
        frame(vec![Event::Text("do not log raw input".into())]);
        if enter {
            frame(vec![key(Key::Enter, true)]);
            frame(vec![key(Key::Enter, false)]);
        } else {
            let away = edit + vec2(0.0, 100.0);
            frame(vec![Event::PointerMoved(away), pointer(away, true)]);
            frame(vec![pointer(away, false)]);
        }
    }
    let saved = app.finish_action_log().unwrap().unwrap();
    let log = std::fs::read_to_string(saved).unwrap();
    assert!(!log.contains("do not log raw input"));
    let rows: Vec<Value> = log.lines().map(|s| serde_json::from_str::<Value>(s).unwrap())
        .filter(|v| v["kind"] == "graph_time" || v["kind"].as_str().unwrap().starts_with("test_")).collect();
    assert!(clicked.is_positive() && field_rect.is_positive());
    let mouse = ActionSource::user(By::Mouse, Some(Via::Button)).widget(clicked);
    let expected = [
        ("graph_time", ActionSource::user(By::Keyboard, Some(Via::Button))),
        ("graph_time", ActionSource::user(By::Keyboard, Some(Via::Button))),
        ("test_request", mouse),
        ("graph_time", mouse),
        ("test_key", ActionSource::shortcut("F3")),
        ("test_result", mouse.caused_by(rows.iter().find(|v| v["kind"] == "test_request").unwrap()["seq"].as_u64().unwrap())),
        ("test_wheel", ActionSource::user(By::Mouse, Some(Via::Graph))),
        ("test_field", ActionSource::user(By::Keyboard, Some(Via::TextField))),
        ("test_field", ActionSource::user(By::Mouse, Some(Via::TextField)).widget(field_rect)),
    ];
    assert_eq!(rows.len(), expected.len(), "{log}");
    for (line, (kind, source)) in rows.iter().zip(expected) {
        assert_eq!(line["kind"], kind, "{log}");
        assert_eq!(line["source"], json!(source), "{log}");
    }
}
