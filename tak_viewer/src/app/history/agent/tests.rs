use super::*;
use crate::app::{dock, egui, views};
use crate::model::action_source::{By, Via};
use crate::platform::control::{Inbox, Kind};

fn send(app: &mut TakViewerApp, ctx: &egui::Context, mut request: Request) -> Result<Value, String> {
    request.prepare();
    let id = request.id.as_deref().unwrap();
    let source = app.action_source();
    let response = app.agent_request(id, request.kind(), &request, 0., ctx);
    assert_eq!(source, app.action_source());
    assert!(app.action_log.agent_request.is_none());
    response
}

fn rows(app: &mut TakViewerApp) -> Vec<Value> {
    let path = app.finish_action_log().unwrap().unwrap();
    let content = std::fs::read_to_string(path).unwrap();
    assert!(!content.contains("private-draft"));
    content.lines().map(|line| serde_json::from_str(line).unwrap()).collect()
}

fn sample(ctx: &egui::Context) -> TakViewerApp {
    let mut app = TakViewerApp::build(ctx, None, vec![], None, None);
    app.window.settings_read_only = true;
    app.window.control = Some(Inbox::isolated_for_static_test());
    app.dock = dock::default_layout_for(&[0]);
    let (_, rx) = std::sync::mpsc::channel();
    app.views[0].show(views::sample_data("agent.takm", &["A", "B"]), rx, 1, 1., 0.);
    app.views[0].fresh = false;
    app.views[0].fit_pending = false;
    app.observe(false);
    app
}

#[test]
fn one_command_per_request_even_when_playing_or_blocked_by_drag_or_typing() {
    let temp = tak_core::test_support::TempDir::new("agent_origins");
    let mouse = ActionSource::user(By::Mouse, Some(Via::Scene));
    let keyboard = ActionSource::user(By::Keyboard, Some(Via::TextField));
    for typing in [true, false] {
        let ctx = egui::Context::default();
        let mut app = sample(&ctx);
        app.start_test_action_log(&ctx, temp.join(if typing { "type" } else { "drag" }));
        app.views[0].pb.playing = true;
        app.action_log.mark_motion(0, "playback", mouse);
        app.log_playback_edges(&ctx);
        let human = if typing { keyboard } else { mouse };
        let mut input = egui::RawInput::default();
        if !typing {
            input.events.push(egui::Event::PointerButton {
                pos: egui::pos2(10., 20.), button: egui::PointerButton::Primary,
                pressed: true, modifiers: Default::default(),
            });
            input.events.push(egui::Event::PointerMoved(egui::pos2(40., 50.)));
        }
        let _ = ctx.run(input, |ctx| {
            if typing {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let mut draft = String::from("private-draft");
                    ui.text_edit_singleline(&mut draft).request_focus();
                });
                assert!(app.typing(ctx));
            } else {
                app.views[0].cam.orbit(5., 8.);
                app.remember_view_source(0, "camera", mouse);
                assert!(ctx.input(|i| i.pointer.any_down()));
            }
            let reason = app.live_busy(ctx).unwrap();
            app.action_log.keys = vec!["private-draft".into()];
            app.with_source(human, |app| {
                send(app, ctx, Request::default()).unwrap();
                let mut cached = Request { frame: Some(5), lookup: true, ..Default::default() };
                cached.prepare();
                app.agent_request(cached.id.as_deref().unwrap(), Kind::Read, &cached, 0., ctx).unwrap();
                for raw in [
                    json!({"frame":5}), json!({"tab":1}), json!({"set":"playing=off"}),
                    json!({"set":"names=on"}), json!({"edit":[]}), json!({"save":true}),
                    json!({"undo":true}), json!({"redo":true}), json!({"open":"a.takm"}), json!({"close":true})
                ] {
                    assert_eq!(send(app, ctx, serde_json::from_str(&raw.to_string()).unwrap()).unwrap_err(), reason);
                }
                app.action_log.keys.clear();
                app.log_action("human", "Human action", || Value::Null);
            });
        });
        assert!(app.views[0].pb.playing);
        app.observe(true);
        let logged = rows(&mut app);
        assert_eq!(logged.iter().filter(|v| v["kind"] == "agent").count(), 10);
        let mut refused = 0;
        for line in logged {
            if line["kind"] == "agent" {
                assert_eq!(line["source"], json!(ActionSource::agent()));
                assert_eq!(line["details"]["keys"], json!([]));
            } else if line["kind"] == "agent_result" {
                refused += 1;
                assert_eq!(line["source"]["actor"], "agent");
                assert!(line.to_string().contains("\"ok\":false"), "{line}");
                assert!(!line.to_string().contains("private-draft"), "{line}");
            } else {
                assert_ne!(line["source"]["actor"], "agent", "{line}");
                if line["kind"] == "human" { assert_eq!(line["source"], json!(human)); }
            }
        }
        assert_eq!(refused, 10);
    }
}

#[test]
fn combined_switch_seek_select_and_range_is_one_action() {
    let temp = tak_core::test_support::TempDir::new("agent_actions");
    let ctx = egui::Context::default();
    let mut app = sample(&ctx);
    let tab = app.layout_tabs.active_id().unwrap();
    app.new_layout_tab();
    app.start_test_action_log(&ctx, temp.join("agent"));
    send(&mut app, &ctx, Request {
        tab_id: Some(tab), frame: Some(5), select: Some("B".into()), range: Some([2, 6]), ..Default::default()
    }).unwrap();
    app.observe(true);
    assert_eq!(app.views[0].pb.frame, 5);
    assert_eq!(app.views[0].primary, Some(1));
    for value in ["playing=on", "speed=2", "orbit=5,8", "names=on"] {
        send(&mut app, &ctx, Request { set: Some(value.into()), ..Default::default() }).unwrap();
        app.observe(true);
    }
    send(&mut app, &ctx, Request { clear_range: true, ..Default::default() }).unwrap();
    app.observe(true);
    let logged = rows(&mut app);
    assert_eq!(logged.iter().filter(|v| v["kind"] == "agent").count(), 6);
    assert!(!logged.iter().any(|v| matches!(v["kind"].as_str(),
        Some("tab_switch" | "frame" | "selection" | "range" | "camera" | "speed" | "options"))), "{logged:?}");
}

#[test]
fn delayed_open_edit_history_and_save_keep_the_request_not_the_polling_input() {
    use std::time::{Duration, Instant};
    use tak_core::c3d::{Options, Source, Taken};
    let dir = tak_core::test_support::TempDir::new("agent_jobs");
    let seed = dir.join("seed.bin");
    let path = dir.join("walk.c3d");
    std::fs::write(&seed, tak_core::sample_tak::sample_tak_for_label_walk()).unwrap();
    Source::read(&seed).unwrap().save(&Options::default(), &path, Taken::Refuse).unwrap();
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.window.control = Some(Inbox::isolated_for_static_test());
    app.window.settings_read_only = true;
    app.start_test_action_log(&ctx, dir.join("recording"));
    let human = ActionSource::user(By::Mouse, Some(Via::Scene));
    for raw in [
        json!({"open":path}),
        json!({"edit":[{"op":"delete","tracks":["A"],"range":[1,1]}]}),
        json!({"undo":true}), json!({"redo":true}), json!({"save":true,"dry_run":true}),
        json!({"save":true}), json!({"close":true}),
    ] {
        let response = send(&mut app, &ctx, serde_json::from_str(&raw.to_string()).unwrap())
            .unwrap_or_else(|e| panic!("{raw}: {e}"));
        let began = Instant::now();
        let mut job = response["job"].as_str();
        loop {
            assert!(began.elapsed() < Duration::from_secs(60), "{raw}: {:?}", app.live_busy(&ctx));
            app.with_source(human, |app| {
                app.poll_live_open(&ctx);
                let _ = ctx.run(egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600., 960.))),
                    focused: true, ..Default::default()
                }, |ctx| app.frame(ctx));
            });
            if let Some(row) = job.and_then(|id| app.window.control.as_ref().unwrap().static_test_result(id)) {
                row.unwrap_or_else(|e| panic!("{raw}: {e}"));
                job = None;
            }
            if job.is_none() && (raw["close"] == true || (app.view().data.is_some()
                && app.view().loading.is_none() && app.live_busy(&ctx).is_none())) { break; }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    let logged = rows(&mut app);
    let requests: Vec<_> = logged.iter().filter(|v| v["kind"] == "agent").collect();
    assert_eq!(requests.len(), 7);
    for (index, kind) in [(0, "agent_result"), (1, "edit_result"), (4, "agent_result"), (5, "save_complete")] {
        assert!(logged.iter().any(|line| line["kind"] == kind && line["source"]["actor"] == "agent"
            && line["source"]["cause"] == requests[index]["seq"]), "missing {kind} for {index}: {logged:?}");
    }
}
