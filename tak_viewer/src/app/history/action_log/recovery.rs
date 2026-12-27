//! Exercise the real writer with a delayed first line and across recording boundaries.
use super::*;
use crate::model::action_source::{By, Via};
use std::sync::mpsc;
use tak_core::test_support::TempDir;

fn read(log: &mut ActionLog) -> Vec<Value> {
    let path = log.finish().unwrap().unwrap();
    std::fs::read_to_string(path).unwrap().lines()
        .map(|line| serde_json::from_str(line).unwrap()).collect()
}

#[test]
fn recording_boundaries_remember_each_menu_device_or_automatic_start_and_stop() {
    let temp = TempDir::new("action_boundaries");
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    let mouse = ActionSource::user(By::Mouse, Some(Via::Menu));
    let key = ActionSource::user(By::Keyboard, Some(Via::Menu));
    app.with_source(mouse, |app| app.start_test_action_log(&ctx, temp.join("menu")));
    app.with_source(key, |app| app.toggle_action_log(&ctx));
    let rows = read(&mut app.action_log);
    assert_eq!(rows[0]["source"], json!(mouse));
    assert_eq!(rows.last().unwrap()["source"], json!(key));
    app.start_test_action_log(&ctx, temp.join("auto"));
    let rows = read(&mut app.action_log);
    assert_eq!(rows[0]["source"], json!(ActionSource::program()));
    assert_eq!(rows.last().unwrap()["source"], json!(ActionSource::program()));
}

#[test]
fn detached_requests_and_non_object_state_survive() {
    let temp = TempDir::new("action_detached");
    let mut log = ActionLog::default();
    fn copy_only<T: Copy>(value: T) -> T { value }
    let source = copy_only(ActionSource::shortcut("Ctrl+Shift+K"));
    let ticket = log.request(source, "request", "Fill", || panic!("off")).unwrap();
    log.writer = Some(Writer::test_start(temp.join("record")));
    log.state(ActionSource::program(), true, || || json!([1]));
    log.result(&ticket, "result", "Accepted", || json!({}));
    let rows = read(&mut log);
    assert_eq!(rows[1]["details"], json!({"full":true, "state":[1]}));
    assert_eq!(rows[2]["kind"], "result");
    assert_eq!(rows[2]["source"], json!(source));
}

#[test]
fn second_gesture_has_its_own_origin_release_and_file() {
    let temp = TempDir::new("action_second");
    let mut log = ActionLog::default();
    log.writer = Some(Writer::test_start(temp.join("record")));
    let mouse = ActionSource::user(By::Mouse, Some(Via::Scene));
    let key = ActionSource::user(By::Keyboard, Some(Via::Scene));
    let camera = |yaw| Measure::Camera(Camera { yaw, ..Camera::default() });
    for (i, (actor, file, release)) in [
        (mouse, 1, Release::Wheel(0.24)),
        (ActionSource::agent(), 1, Release::Wheel(0.3)),
        (mouse, 1, Release::Wheel(1.24)),
        (mouse, 1, Release::Pointer),
        (mouse, 2, Release::Pointer),
        (key, 2, Release::Pointer),
    ].into_iter().enumerate() {
        log.change(actor, 0, file, MotionKind::Camera, || json!({"file":file}),
            camera(i as f32), camera(i as f32 + 1.), Some(release));
    }
    let rows = read(&mut log);
    assert_eq!(rows.len(), 14);
    for (i, pair) in rows[1..13].chunks_exact(2).enumerate() {
        assert_eq!(pair[0]["kind"], "camera_start");
        assert_eq!(pair[1]["kind"], "camera_end");
        assert_eq!(pair[0]["source"], pair[1]["source"]);
        assert_eq!(pair[1]["details"]["after"]["yaw"].as_f64(), Some(i as f64 + 1.));
    }
    assert_eq!(rows[3]["source"]["actor"], "agent");
    assert_eq!(rows[9]["details"]["context"]["file"], 2);
    assert_eq!(rows[11]["source"]["by"], "keyboard");
}

#[test]
fn stop_repairs_full_queue_and_full_state_retries_are_paced() {
    let temp = TempDir::new("action_repair");
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    let (release, wait) = mpsc::channel();
    app.start_action_log_with(&ctx, |_, snapshot| {
        Ok(Writer::test_start_with_snapshot(temp.join("record"), move || {
            wait.recv().unwrap();
            snapshot()
        }))
    });
    app.views[0].cam.yaw = 9.;
    let log = &app.action_log;
    for _ in 0..1100 { log.emit(ActionSource::program(), "event", "Event", Value::Null); }
    assert!(log.needs_full_state());
    let ticket = log.request(ActionSource::agent(), "request", "Fill", || json!({})).unwrap();
    assert_eq!(log.result_source(&ticket), ActionSource::agent());
    log.state(ActionSource::program(), true, || || json!({}));
    let seq = app.recorded_seq();
    for _ in 0..100 {
        log.state::<fn() -> Value>(ActionSource::program(), true, || panic!("retried immediately"));
    }
    assert_eq!(app.recorded_seq(), seq);
    app.toggle_action_log(&ctx);
    release.send(()).unwrap();
    let rows = read(&mut app.action_log);
    let state = &rows[rows.len() - 2];
    assert_eq!(state["kind"], "state");
    assert_eq!(state["source"], json!(ActionSource::program()));
    assert_eq!(state["details"]["full"], true);
    assert_eq!(state["details"]["views"][0]["camera"]["yaw"].as_f64(), Some(9.));
    let stop = rows.last().unwrap();
    assert_eq!(stop["kind"], "stop");
    assert_eq!(stop["details"]["dropped"], stop["seq"].as_u64().unwrap() - rows.len() as u64);
}
