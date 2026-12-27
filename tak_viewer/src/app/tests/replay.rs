use super::graph_cells::cells_app;
use super::support::{frame_with, key_event, set_graph, Bar};
use crate::app::*;
use crate::model::action_replay::{Replay, Through};
use crate::model::camera::Preset;
use egui::{vec2, Event as Input, PointerButton, Pos2};
use serde_json::Value;
use tak_core::test_support::TempDir;

fn button(pos: Pos2, button: PointerButton, pressed: bool) -> Input {
    Input::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE }
}

struct Script {
    app: TakViewerApp,
    ctx: egui::Context,
    recording: bool,
    frames: Vec<(u64, Value)>,
    steps: Vec<Vec<String>>,
}

impl Script {
    fn draw(&mut self, events: Vec<Input>) {
        frame_with(&self.ctx, &mut self.app, events);
        self.steps.push(self.app.history.kinds());
        if !self.recording {
            return;
        }
        let state = self.app.recorded_state();
        let app = &self.app;
        assert_eq!(state["pixels_per_point"], serde_json::json!(self.ctx.pixels_per_point()));
        assert_eq!(state["hidden"], serde_json::json!(app.hidden));
        assert_eq!(state["tabs"].as_array().unwrap().len(), app.layout_tabs.tabs().len());
        for (i, t) in app.layout_tabs.tabs().iter().enumerate() {
            assert_eq!(state["tabs"][i][1], t.name);
        }
        let panels = &state["panels"];
        assert_eq!(panels["scene"], serde_json::json!(app.settings.scene));
        assert_eq!(panels["windows"]["settings"], app.show_settings);
        assert_eq!(panels["windows"]["controls"], app.show_help);
        assert_eq!(panels["windows"]["unsaved"], app.dirty_prompt.is_some());
        assert_eq!(panels["quick_label"], app.labeling_mode == crate::ui::labeling::LabelingMode::QuickLabel);
        for (i,surface) in app.dock.iter_surfaces().enumerate() {
            for (n,node) in surface.node_tree().into_iter().flat_map(|t| t.iter()).enumerate() {
                if let egui_dock::Node::Horizontal { fraction, .. } = node {
                    assert_eq!(state["dock"][i]["nodes"][n]["Horizontal"], serde_json::json!(fraction));
                }
            }
        }
        for slot in self.app.open_views() {
            let view = &self.app.views[slot];
            if view.data.is_none() {
                continue;
            };
            let row = &state["views"][slot];
            assert_eq!(row["cursor"], view.pb.frame);
            let painted = self.ctx.data(|d| d.get_temp::<i64>(egui::Id::new(("painted_frame", slot))));
            assert_eq!(row["frame"], painted.unwrap_or_else(|| view.data.as_ref().unwrap().display_frame(view.pb.frame)));
            assert_eq!(row["playing"], view.pb.playing);
            assert_eq!(row["range"], serde_json::json!(view.range));
            assert_eq!(row["working_range"], serde_json::json!(view.pb.working_range()));
            assert_eq!(row["list_scroll"], serde_json::json!(view.graph.list_scroll));
            assert_eq!(row["speed"], serde_json::json!(view.pb.speed));
            assert_eq!(row["primary"], serde_json::json!(view.primary));
            assert_eq!(row["selected"], serde_json::json!(view.selected));
            assert_eq!(row["shown"], serde_json::json!(view.shown));
            assert_eq!(row["plate"], serde_json::json!(view.plate));
            assert_eq!(row["armed"], serde_json::json!(view.armed_label.map(|k| (k.parent, k.slot))));
            assert_eq!(row["graph"], serde_json::json!(view.graph.layout));
            assert_eq!(row["file"]["unsaved"], view.unsaved());
            let cam = &row["camera"];
            let c = view.cam;
            assert_eq!(cam["preset"], c.preset.label());
            assert_eq!(cam["follow"], c.follow);
            for (key, expected) in [
                ("yaw", c.yaw),
                ("pitch", c.pitch),
                ("distance", c.distance),
                ("fov_y", c.fov_y),
                ("scale", c.view(view.scene_rect).focal_px),
            ] {
                assert_eq!(cam[key].as_f64().unwrap() as f32, expected, "{slot} {key}");
            }
            let center = view.follow_target.filter(|_| c.follow).unwrap_or(c.pivot);
            let r = view.scene_rect;
            for (name, values) in [
                ("pivot", &[c.pivot.x, c.pivot.y, c.pivot.z][..]),
                ("center", &[center.x, center.y, center.z][..]),
                ("rect", &[r.left(), r.top(), r.right(), r.bottom()][..]),
            ] {
                for (i, &expected) in values.iter().enumerate() {
                    assert_eq!(cam[name][i].as_f64().unwrap() as f32, expected, "{slot} {name}[{i}]");
                }
            }
        }
        self.frames.push((self.app.recorded_seq(), state));
    }

    fn drag(&mut self, from: Pos2, to: Pos2, which: PointerButton) {
        self.draw(vec![Input::PointerMoved(from)]);
        self.draw(vec![button(from, which, true)]);
        for i in 1..=8 {
            self.draw(vec![Input::PointerMoved(from.lerp(to, i as f32 / 8.0))]);
        }
        self.draw(vec![button(to, which, false)]);
        self.draw(vec![]);
    }

    fn verify_frames(&mut self) -> Vec<Value> {
        let path = self.app.finish_action_log().unwrap().unwrap();
        let text = std::fs::read_to_string(path).unwrap();
        let rows: Vec<Value> = text.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
        assert_eq!(rows.last().unwrap()["details"]["dropped"], 0);
        for (i, (seq, state)) in self.frames.iter().enumerate() {
            let mut actual = Replay::default();
            for line in &rows {
                actual.push(line, Through::Sequence(*seq));
            }
            assert_eq!(&actual.state, state, "draw {i} through sequence {seq}");
        }
        rows
    }

    fn verify(&mut self) {
        let rows = self.verify_frames();
        let paths = rows.iter().filter(|r| r["kind"] == "path").collect::<Vec<_>>();
        for what in ["camera", "playback", "scrub", "step", "range", "working_range", "graph_time", "graph_value"]
        {
            assert!(paths.iter().any(|r| r["details"]["what"] == what), "missing {what}");
        }
        println!("Compared {} draws, {} lines. {}", self.frames.len(), rows.len(), paths[0]);
    }
}

fn run_script(recording: bool) -> Vec<Vec<String>> {
    let temp = TempDir::new("replay");
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    if recording {
        app.start_test_action_log(&ctx, temp.join("log"));
    }
    let mut run = Script { app, ctx, recording, frames: Vec::new(), steps: Vec::new() };
    run.draw(vec![]);
    run.app.settings.channel_names.entry("EMG".into()).or_default().insert(0, "Left".into());
    run.draw(vec![]);
    assert_eq!(run.app.history.kinds().len(), 1);
    let center = run.app.view().scene_rect.center();
    let initial = run.app.view().cam;
    run.drag(center, center + vec2(72., 25.), PointerButton::Secondary);
    assert_ne!(run.app.view().cam.yaw, initial.yaw);
    run.drag(center, center - vec2(43., 12.), PointerButton::Middle);
    assert_ne!(run.app.view().cam.pivot, initial.pivot);
    run.draw(vec![
        Input::PointerMoved(center),
        Input::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0., 48.), modifiers: Modifiers::NONE },
    ]);
    assert_ne!(run.app.view().cam.distance, initial.distance);
    for preset in [Preset::Front, Preset::Top, Preset::Perspective] {
        run.app.view_mut().cam.preset = preset;
        run.draw(vec![]);
    }
    run.app.view_mut().toggle_follow();
    run.app.view_mut().pb.rate = 60.0;
    run.draw(vec![]);
    let start = run.app.view().follow_target.unwrap();
    let now = run.ctx.input(|i| i.time);
    run.app.view_mut().pb.play(now);
    for _ in 0..4 {
        run.draw(vec![]);
    }
    assert_ne!(run.app.view().follow_target, Some(start));
    let now = run.ctx.input(|i| i.time);
    run.app.view_mut().pb.set_speed(2.0, now);
    for _ in 0..4 {
        run.draw(vec![]);
    }
    run.app.view_mut().pb.pause();
    run.draw(vec![]);
    let bar = Bar::of(&run.app, 0);
    run.drag(bar.seek(7.), bar.seek(1.), PointerButton::Primary);
    assert_eq!(run.app.view().pb.frame, 1);
    for repeat in [false, true, true] {
        run.draw(vec![Input::Key {
            key: Key::ArrowRight,
            physical_key: None,
            modifiers: Modifiers::NONE,
            pressed: true,
            repeat,
        }]);
    }
    run.draw(vec![key_event(Key::ArrowRight, false, Modifiers::NONE)]);
    assert_eq!(run.app.view().pb.frame, 4);
    run.drag(bar.band(2.), bar.band(7.), PointerButton::Primary);
    assert_eq!(run.app.view().range, Some((2, 7)));
    let handle = |f| bar.band(f) + vec2(0., playback::BAND_H / 2. + 4.5);
    run.drag(handle(0.), handle(2.), PointerButton::Primary);
    assert_eq!(run.app.view().pb.working_range(), (2, 9));
    set_graph(&mut run.app, graph::tracks::Layout::Channels);
    run.draw(vec![]);
    let view = run.app.view();
    graph::tracks::set_zoom(&run.ctx, view.file_id, (3, 6), view.data.as_ref().unwrap());
    run.app.view_mut().graph.zoom_mut(0).unwrap().drag(0, -40.0);
    run.draw(vec![]);
    for share in [0.63, 0.71] {
        let egui_dock::Node::Horizontal { fraction, .. } =
            &mut run.app.dock.main_surface_mut()[egui_dock::NodeIndex::root()]
        else {
            panic!()
        };
        *fraction = share;
        run.draw(vec![]);
    }
    run.app.settings.scene.names = !run.app.settings.scene.names;
    run.app.settings.scene.grid = !run.app.settings.scene.grid;
    run.draw(vec![]);
    let first = run.app.layout_tabs.active_id().unwrap();
    run.app.new_layout_tab();
    run.draw(vec![]);
    run.app.switch_layout_tab(first);
    run.draw(vec![]);
    run.app.hold_loads = true;
    run.app.open_side(&run.ctx, "second.takm".into());
    run.draw(vec![]);
    let data = views::sample_data("second.takm", &["K"]);
    run.app.views[1].held.take().unwrap().send(views::LoadMsg::Markers(Ok((data, vec![])))).unwrap();
    run.draw(vec![]);
    assert!(run.app.views[1].data.is_some());
    assert_eq!(run.app.active, 1);
    run.app.close_view(1);
    run.draw(vec![]);
    assert_eq!(run.app.open_views(), [0]);
    run.app.undo_redo(&run.ctx, false);
    run.draw(vec![]);
    assert!(!run.app.settings.channel_names.contains_key("EMG"));
    run.app.undo_redo(&run.ctx, true);
    run.draw(vec![]);
    assert_eq!(run.app.settings.channel_names["EMG"][&0], "Left");
    if recording {
        run.verify();
    }
    run.steps
}

#[test]
fn replay_unknown_until_full_then_stop_inside_group() {
    use serde_json::json;
    let mut replay = Replay::default();
    let delta = json!({"kind":"state","seq":5,"details":{"full":false,
        "state":{"views":{"0":{"playing":true}},"panels":{"quick_label":true}}}});
    replay.push(&delta, Through::Sequence(5));
    assert!(replay.state.is_null());
    let full = json!({"kind":"state","seq":6,"details":{"full":true,
        "state":{"views":[{"frame":1,"cursor":1}],"panels":{"other":true}}}});
    replay.push(&full, Through::Sequence(6));
    let path = json!({"kind":"path","seq":7,"details":{"view":1,"what":"playback","samples":[
        {"seq":7,"ms":20,"frame":2,"cursor":4},{"seq":8,"ms":20,"frame":3,"cursor":5}
    ]}});
    replay.push(&path, Through::Sequence(7));
    assert_eq!(replay.state["views"][0]["frame"], 2);
    assert_eq!(replay.state["views"][0]["cursor"], 4);
    let mut delta = delta;
    delta["seq"] = json!(9);
    replay = Replay::default();
    replay.push(&full, Through::Sequence(9));
    replay.push(&path, Through::Sequence(9));
    replay.push(&delta, Through::Sequence(9));
    assert_eq!(replay.state, json!({"views":[{"frame":3,"cursor":5,"playing":true}],
        "panels":{"other":true,"quick_label":true}}));
}

#[test]
fn replay_private_lists_and_number_focus() {
    use crate::model::action_source::PanelDraw;
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    let dir = TempDir::new("private_lists");
    app.remote.manager.add_host("SECRETHOST");
    app.remote.manager.collapsed = true;
    let home = dir.join("SECRETFOLDER");
    std::fs::create_dir_all(&home).unwrap();
    app.workspace.add_root(home);
    app.marker_ui[0].tools.max_frequency = "7.25".into();
    app.marker_ui[0].tools.max_gap = "47".into();
    app.start_test_action_log(&ctx, dir.join("log"));
    app.path_input = Some("SECRETINPUT".into());
    for _ in 0..2 { frame_with(&ctx,&mut app,vec![]); }
    let state = app.recorded_state();
    assert_eq!(state["panels"]["tools"][0]["max_gap"], 47);
    assert_eq!(state["panels"]["tools"][0]["max_frequency"], 7.25);
    assert!(state["panels"]["explorer"]["host_count"].as_u64().unwrap() > 0);
    assert!(state["panels"]["explorer"]["root_count"].as_u64().unwrap() > 0);
    assert!(!PanelDraw::shown(&ctx, ("number",true)));
    let text = std::fs::read_to_string(app.finish_action_log().unwrap().unwrap()).unwrap();
    assert!(!text.contains("SECRET"));
}

#[test]
fn replay_non_default_controls() {
    use serde_json::json;
    let ctx = egui::Context::default();
    let temp = TempDir::new("replay_controls");
    let mut app = cells_app(&ctx, false);
    app.start_test_action_log(&ctx, temp.join("log"));
    let mut run = Script { app, ctx, recording: true, frames: vec![], steps: vec![] };
    run.ctx.set_zoom_factor(1.25);
    run.app.toggle_side(Side::Left);
    run.app.show_settings = true;
    run.app.show_help = true;
    run.app.labeling_mode = crate::ui::labeling::LabelingMode::QuickLabel;
    run.app.settings.marker_orders.insert("test".into(), vec!["B".into(), "A".into()]);
    run.app.views[0].labels.collapsed.insert(7);
    run.app.views[0].plate = Some(1);
    run.app.views[0].armed_label = Some(tak_core::edit::LabelKey {parent:[7;16],slot:1});
    run.app.views[0].shown = [true,false,true];
    run.app.views[0].select(1, false);
    run.draw(vec![]);
    let state = &run.frames.last().unwrap().1;
    assert_eq!(state["panels"]["marker_order"][1]["test"], json!(["B","A"]));
    assert!(state["views"][0]["group_folds"].as_array().unwrap().contains(&json!(7)));
    assert_eq!(state["views"][0]["plate"], 1);
    assert_eq!(state["views"][0]["armed"], json!([vec![7;16],1]));
    assert_eq!(state["views"][0]["selected"], json!([1]));
    assert_eq!(state["views"][0]["shown"], json!([true,false,true]));
    assert_eq!(state["panels"]["quick_label"], true);
    assert_eq!(state["panels"]["windows"]["settings"], true);
    assert_eq!(state["panels"]["windows"]["controls"], true);
    assert_ne!(state["hidden"], json!(dock::Hidden::default()));
    run.app.show_settings = false;
    run.app.show_help = false;
    run.draw(vec![]);
    run.verify_frames();
}

#[test]
fn replay_remote_comment_tracks_title_star() {
    let ctx = egui::Context::default();
    let temp = TempDir::new("replay_remote");
    let (mut app, _) = super::support::editors_app(&ctx, temp.as_ref());
    app.views[0].remote = Some(crate::storage::ssh::RemoteLocation {
        host: "lab-server".into(), path: "/sample.takm".into(),
    });
    app.start_test_action_log(&ctx, temp.join("log"));
    let mut run = Script { app, ctx, recording: true, frames: vec![], steps: vec![] };
    for (pending, failed) in [(1, false), (0, true), (0, false)] {
        run.app.views[0].comments.pending = pending;
        run.app.views[0].comments.failed = failed.then(|| "write failed".into());
        run.draw(vec![]);
        assert_eq!(run.frames.last().unwrap().1["views"][0]["file"]["unsaved"], pending > 0 || failed);
    }
    run.verify_frames();
}

#[test]
fn replay_dirty_exit_and_worker_state() {
    let ctx = egui::Context::default();
    let temp = TempDir::new("replay_dirty");
    let (mut app, _) = super::support::editors_app(&ctx, temp.as_ref());
    app.start_test_action_log(&ctx, temp.join("log"));
    super::editor_batch::editor_batch_prepare_dirty(&mut app, 0);
    app.close_view(0);
    let mut run = Script { app, ctx, recording: true, frames: vec![], steps: vec![] };
    run.draw(vec![]);
    let state = &run.frames.last().unwrap().1;
    assert_eq!(state["views"][0]["file"]["unsaved"], true);
    assert_eq!(state["panels"]["windows"]["unsaved"], true);
    run.verify_frames();
}

#[test]
fn replay_each_draw_and_keep_undo_steps() {
    assert_eq!(run_script(false), run_script(true));
}

#[test]
fn replay_discards_the_sizing_pass() {
    let temp = TempDir::new("replay_sizing");
    let ctx = egui::Context::default();
    let mut app = cells_app(&ctx, false);
    app.start_test_action_log(&ctx, temp.join("log"));
    frame_with(&ctx, &mut app, vec![]);
    let mut pass = 0;
    let mut raw = egui::RawInput { screen_rect: Some(ctx.screen_rect()), ..Default::default() };
    eframe::App::raw_input_hook(&mut app, &ctx, &mut raw);
    let _ = ctx.run(raw, |ctx| {
        pass += 1;
        if pass == 1 {
            ctx.request_discard("simulate sizing");
        }
        app.view_mut().cam.yaw += 0.125;
        app.frame(ctx);
    });
    assert_eq!(pass, 2);
    let log = std::fs::read_to_string(app.finish_action_log().unwrap().unwrap()).unwrap();
    let rows: Vec<Value> = log.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
    let samples: usize = rows
        .iter()
        .filter(|r| r["kind"] == "path" && r["details"]["what"] == "camera")
        .map(|r| r["details"]["samples"].as_array().unwrap().len())
        .sum();
    assert_eq!(samples, 1);
}

#[test]
#[ignore = "synthetic by default, optional TAKM copy as an extra test filter"]
fn replay_panel_bench() {
    let temp = TempDir::new("panel_bench");
    for what in ["scroll", "splitter"] {
        for on in [false,true] {
            let ctx = egui::Context::default();
            let mut app = cells_app(&ctx, false);
            let first = app.layout_tabs.active_id().unwrap();
            for _ in 1..30 { app.layout_tabs.add(None); }
            app.layout_tabs.activate(first);
            for _ in 0..5 { frame_with(&ctx, &mut app, vec![]); }
            let at = if what == "scroll" {
                app.layout_strip.wheel.center().unwrap()
            } else {
                let egui_dock::Node::Horizontal {rect, fraction} = &app.dock.main_surface()[egui_dock::NodeIndex::root()] else { panic!() };
                egui::pos2(rect.left() + rect.width() * fraction, rect.center().y)
            };
            frame_with(&ctx, &mut app, vec![Input::PointerMoved(at)]);
            if on { app.start_test_action_log(&ctx, temp.join(what)); }
            if what == "splitter" {
                frame_with(&ctx, &mut app, vec![button(at, PointerButton::Primary, true)]);
            }
            let mut times = vec![];
            let mut expected = vec![];
            for i in 1..=600_i32 {
                let event = if what == "scroll" {
                    Input::MouseWheel { unit: egui::MouseWheelUnit::Point,
                        delta:vec2(0., if (i-1)%80 < 40 {-4.} else {4.}), modifiers:Modifiers::NONE }
                } else {
                    Input::PointerMoved(at + vec2(40. - (i*2%80 - 40).abs() as f32,0.))
                };
                let start = Instant::now();
                let out = frame_with(&ctx, &mut app, vec![event]);
                let _mesh = ctx.tessellate(out.shapes, out.pixels_per_point);
                times.push(start.elapsed().as_secs_f64()*1000.);
                if on {
                    let egui_dock::Node::Horizontal {fraction,..} = &app.dock.main_surface()[egui_dock::NodeIndex::root()] else {panic!()};
                    expected.push((app.recorded_seq(), *fraction, app.layout_strip.action_state().2));
                }
            }
            if what == "splitter" { frame_with(&ctx,&mut app,vec![button(at,PointerButton::Primary,false)]); }
            times.sort_by(f64::total_cmp);
            println!("{what} recording={on} draws=600 median_ms={:.4} worst_ms={:.4}",times[299],times[599]);
            if !on { continue; }
            let log = std::fs::read_to_string(app.finish_action_log().unwrap().unwrap()).unwrap();
            let rows:Vec<Value> = log.lines().map(|s|serde_json::from_str(s).unwrap()).collect();
            let paths:Vec<_> = rows.iter().filter(|r| r["details"]["what"] == what).collect();
            let samples:usize = paths.iter().map(|r| r["details"]["samples"].as_array().unwrap().len()).sum();
            println!("{what} bytes={} paths={} samples={samples} states={}", log.len(),paths.len(),rows.iter().filter(|r|r["kind"]=="state").count());
            assert!(samples > 500);
            assert_eq!(rows.last().unwrap()["details"]["dropped"],0);
            for (seq,fraction,offset) in expected {
                let mut replay = Replay::default();
                for line in &rows {
                    replay.push(line, Through::Sequence(seq));
                    if line["seq"].as_u64().unwrap() > seq { break; }
                }
                replay.finish(Through::Sequence(seq));
                assert_eq!(replay.state["strip"][2], serde_json::json!(offset));
                assert_eq!(replay.state["dock"][0]["nodes"][0]["Horizontal"], serde_json::json!(fraction));
            }
        }
    }
}

#[test]
#[ignore = "synthetic by default, optional TAKM copy as an extra test filter"]
fn replay_moving_camera_bench() {
    let path = std::env::args_os().map(PathBuf::from).find(|p| tak_core::takm::is_takm_path(p));
    let data =
        std::sync::Arc::new(path.map_or_else(|| crate::model::graph_cells::tests::gait(),
            |p| tak_core::view_data::ViewData::build(tak_core::takm::read_take(&p).unwrap())));
    assert!(!data.markers.is_empty());
    let temp = TempDir::new("replay_bench");
    for (n, moving) in [(1, 1), (4, 1), (4, 4)] {
        for recording in [false, true] {
            let ctx = egui::Context::default();
            let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
            for k in 0..n {
                if k > 0 {
                    dock::add_view(&mut app.dock, k as u8, dock::NOMINAL_AREA);
                }
                let (_tx, rx) = std::sync::mpsc::channel();
                app.views[k].show_shared(data.clone(), rx, 10 + k, 1.0, 0.0);
            }
            app.activate(0);
            for _ in 0..20 {
                frame_with(&ctx, &mut app, vec![]);
            }
            assert_eq!(app.open_views().len(), n);
            if recording {
                app.start_test_action_log(&ctx, temp.join(format!("log{n}-{moving}")));
            }
            let at = app.view().scene_rect.center();
            let pointer = |pos, down| button(pos, PointerButton::Secondary, down);
            frame_with(&ctx, &mut app, vec![Input::PointerMoved(at), pointer(at, true)]);
            let mut pos = at + vec2(-40., 0.);
            frame_with(&ctx, &mut app, vec![Input::PointerMoved(pos)]);
            let mut times = Vec::with_capacity(600);
            for i in 1..=600_i32 {
                let last_x = pos.x;
                pos = at + vec2(40. - (i * 4 % 160 - 80).abs() as f32, 0.);
                let before = app.view().cam.yaw;
                let begin = Instant::now();
                // One real egui drag. Mirror the same delta on the other cameras.
                // The single-scene fast path intentionally reuses all other paint lists.
                if moving > 1 { app.orbit = None; }
                for view in &mut app.views[1..moving] {
                    view.cam.orbit(pos.x - last_x, 0.);
                }
                let out = frame_with(&ctx, &mut app, vec![Input::PointerMoved(pos)]);
                let _mesh = ctx.tessellate(out.shapes, out.pixels_per_point);
                times.push(begin.elapsed().as_secs_f64() * 1000.);
                assert_ne!(before, app.view().cam.yaw, "motion stopped at draw {i}");
            }
            frame_with(&ctx, &mut app, vec![pointer(pos, false)]);
            let mut bytes = 0;
            if recording {
                let log = std::fs::read_to_string(app.finish_action_log().unwrap().unwrap()).unwrap();
                let rows: Vec<Value> = log.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
                assert_eq!(rows.last().unwrap()["details"]["dropped"], 0);
                for view in 1..=moving {
                    let samples: usize = rows
                        .iter()
                        .filter(|r| r["kind"] == "path" && r["details"]["what"] == "camera"
                            && r["details"]["view"] == view)
                        .map(|r| r["details"]["samples"].as_array().unwrap().len())
                        .sum();
                    assert!(samples >= 600, "view {view} has {samples} samples");
                }
                bytes = log.len();
            }
            times.sort_by(f64::total_cmp);
            println!("views={n} moving={moving} recording={recording} draws=600 median_ms={:.4} worst_ms={:.4} bytes={bytes} bytes_per_minute_at_60_hz={}",
                (times[299] + times[300]) / 2., times[599], bytes * 6);
        }
    }
}
