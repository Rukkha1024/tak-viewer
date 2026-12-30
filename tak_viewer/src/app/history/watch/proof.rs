use super::*;
use crate::{headless, soft_render};
use egui::{Pos2, Rect, Vec2};
use std::time::Instant;
mod storage_tests;
mod bar_tests;
mod anatomy_list;
mod delete_tests;
mod final_store;
mod last;

#[test]
fn last3_record_assignment_changes() {
    use crate::model::activity::{Assignment, DeviceSignature};
    let root = TempDir::new("replay_map");
    let dir = root.join("w");
    takes(&dir);
    let file = "000001_tsta_motion.takm";
    std::fs::copy(dir.join("d.takm"), dir.join(file)).unwrap();
    let mut run = begin(&dir, file);
    let ctx = run.ctx.clone();
    let data = run.app.view().data.as_ref().unwrap();
    let (device, signature) = (0..data.devices.len()).find_map(|i| Some((i, DeviceSignature::of(data, i)?))).unwrap();
    let title = data.devices[device].title.clone();
    let rows = |id: &str| vec![Assignment { channel: 0, structure_id: id.into() }];
    let set = |run: &mut Run, id: &str, name: &str| {
        run.app.settings.emg_bindings.save(signature.clone(), Some("TSTA"), rows(id)).unwrap();
        run.app.settings.channel_names.entry(title.clone()).or_default().insert(0, name.into());
    };
    run.app.settings.emg_bindings.save(signature.clone(), Some("TSTB"), rows("soleus_l")).unwrap();
    set(&mut run, "soleus_r", "SOL");
    run.app.settings.scene.anatomy_display.emg_colors = true;
    run.app.settings.scene.anatomy_display.joint_bars = true;
    run.app.toggle_action_log(&ctx);
    steps(&mut run, 5);
    let start = run.app.recorded_seq();
    set(&mut run, "erector_spinae_lumbar_l", "ESL");
    steps(&mut run, 5);
    let changed = run.app.recorded_seq();
    run.app.settings.scene.anatomy_display.emg_colors = false;
    run.app.settings.scene.anatomy_display.joint_bars = false;
    steps(&mut run, 5);
    let off = run.app.recorded_seq();
    run.app.settings.scene.anatomy_display.joint_bars = true;
    run.app.settings.scene.anatomy_display.emg_colors = true;
    run.app.settings.scene.anatomy_display.xray = true;
    steps(&mut run, 5);
    run.app.toggle_action_log(&ctx);
    let path = finish(&mut run);
    if let Some(out) = std::env::args().find(|s| s.ends_with("/new_recording")) {
        std::fs::create_dir_all(&out).unwrap();
        std::fs::copy(&path, Path::new(&out).join("new.takm")).unwrap();
    }
    let before = run.app.settings.emg_bindings.clone();
    // The copy has another directory and person key. Restore only the recorded effective rows.
    let moved = root.join("000002_tstc_moved.takm");
    std::fs::copy(&path, &moved).unwrap();
    let mut show = Show::new(Recording::load(&moved, None).unwrap(), [1600., 1062.], 1.);
    for (seq, target) in [
        (start, Some(("soleus_r", "SOL"))),
        (changed, Some(("erector_spinae_lumbar_l", "ESL"))),
        (off, None),
        (start, Some(("soleus_r", "SOL"))),
        (changed, Some(("erector_spinae_lumbar_l", "ESL"))),
    ] {
        let ms = show.p.film.time_of(seq);
        let map = &show.p.film.seek(ms)["panels"]["emg_map"];
        let raw = map.to_string();
        assert!(!raw.contains("TSTA") && !raw.contains("TSTB") && !raw.contains("soleus_l"));
        show.to(ms);
        assert!(show.p.app.no_persist && show.p.app.window.settings_read_only);
        let s = &show.p.app.settings;
        assert_eq!(s.scene.anatomy_display.joint_bars, seq != off);
        assert_eq!(s.scene.anatomy_display.emg_colors, target.is_some());
        if let Some((id, name)) = target {
            assert_eq!(s.emg_bindings.get(&signature, None), rows(id), "at {ms} ms");
            assert_eq!(s.channel_names[&title][&0], name);
        } else {
            assert!(s.emg_bindings.0.is_empty() && s.channel_names.is_empty());
        }
    }
    drop(show);
    assert_eq!(run.app.settings.emg_bindings, before);
    assert_eq!(run.app.settings.channel_names[&title][&0], "ESL");
}

#[cfg(all(test, feature = "private-tests"))]
mod private_tests;

#[test]
#[ignore = "requires a legacy recording ending in old.takm"]
fn last3_134() {
    let old = std::env::args().find(|s| s.ends_with("old.takm")).unwrap();
    let r = Recording::load(Path::new(&old), None).unwrap();
    assert_eq!(r.timeline.rows.len(), 8);
    let mut show = Show::new(r, [1600., 1062.], 1.);
    let ms = show.p.film.duration;
    for t in [ms, 0, ms] {
        show.to(t);
        let a = &show.p.app.settings;
        let d = &a.scene.anatomy_display;
        assert!(a.emg_bindings.0.is_empty() && !d.emg_colors && !d.joint_bars);
        if t == ms {
            assert!(d.xray);
        }
    }
}

#[test]
#[ignore = "writes a synthetic recording for compatibility tests"]
fn last3_emit_old() {
    let root = TempDir::new("r134");
    let dir = root.join("w");
    takes(&dir);
    let out = std::env::args().find(|s| s.ends_with("replay134")).unwrap();
    std::fs::create_dir_all(&out).unwrap();
    let mut run = begin(&dir, "d.takm");
    let ctx = run.ctx.clone();
    run.app.toggle_action_log(&ctx);
    steps(&mut run, 4);
    run.app.show_settings = true;
    run.app.settings.channel_names.entry("Old-device".into()).or_default().insert(0, "L".into());
    run.app.observe(true);
    steps(&mut run, 5);
    run.app.show_settings = false;
    run.app.set_panel_open(Pane::Anatomy, true);
    run.app.settings.scene.anatomy_display.xray = true;
    run.app.observe(true);
    steps(&mut run, 6);
    let frame = run.app.view().pb.frame;
    run.app.toggle_action_log(&ctx);
    let path = finish(&mut run);
    drop(run);
    let recording = Recording::load(&path, None).unwrap();
    println!("OLD rows={} frame={frame}", recording.timeline.rows.len());
    std::fs::copy(&path, Path::new(&out).join("old.takm")).unwrap();
}

#[test]
fn recording_embedded_save_watch() {
    for side in [false,true] {
        let root = TempDir::new("embedded_watch");
        let dir = root.join("w");
        takes(&dir);
        let mut run = begin(&dir, "a.takm");
        let ctx = run.ctx.clone();
        if side {
            run.app.open_side(&ctx, dir.join("b.takm"));
            steps(&mut run, 6);
            run.app.activate(0);
        }
        run.app.toggle_action_log(&ctx);
        steps(&mut run, 3);
        let mut expected = vec![moment(&mut run, "start", false).state.1[0].clone()];
        if !side {
            let deadline = Instant::now()+Duration::from_secs(15);
            // A row becomes readable before sync and publication of the new stamp.
            let path = dir.join("a.takm");
            let stamp = run.app.views[0].source_stamp.as_ref().unwrap();
            while tak_core::takm::actions::list(&path).unwrap_or_default().is_empty()
                || stamp.lock().unwrap().as_ref().map(|(_,len,time)| (*len,*time)) != tak_core::file_stamp::at(&path).ok() {
                assert!(Instant::now()<deadline);
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        assign(&mut run, 0, 0, 1);
        assert!(run.app.views[0].marker_dirty(),"side {side} {:?}, stamp {:?}, file {:?}",
            run.app.takm_note,run.app.views[0].source_stamp,tak_core::file_stamp::at(&dir.join("a.takm")));
        expected.push(moment(&mut run, "assign", false).state.1[0].clone());
        for redo in [false,true] {
            undo(&mut run, redo);
            expected.push(moment(&mut run, "history", false).state.1[0].clone());
        }
        if side {
            run.app.activate(1);
            assign(&mut run, 1, 0, 1);
            run.app.activate(0);
        }
        for pressed in [true,false] {
            run.frame(vec![egui::Event::Key { key: egui::Key::S, physical_key: Some(egui::Key::S),
                pressed, repeat:false, modifiers:mods(1) }],mods(1),1./60.);
        }
        for _ in 0..100 {
            steps(&mut run, 3);
            if !run.app.marker_saving(0) { break; }
        }
        assert!(!run.app.views[0].marker_dirty());
        run.app.toggle_action_log(&ctx);
        let path = finish(&mut run);
        drop(run);
        let r = Recording::load(&path,None).unwrap();
        assert_eq!(r.edits.len(),1,"side {side} {} {:?} {:?}",r.warning,r.timeline.first_edit,
            r.timeline.rows.iter().map(|(_,row)|(&row["kind"],&row["details"]["status"])).collect::<Vec<_>>());
        let images = &r.edits[&path];
        assert_eq!(images.len(),expected.len());
        for ((_,image),hash) in images.iter().zip(expected) {
            assert_eq!(hash,crate::model::action_replay::marker_digest(image.take.trajectories.iter()
                .map(|t|Some((t.name.as_str(),t.frames.iter().copied().zip(t.xyz.iter().copied()))))));
        }
        assert!(r.warning.is_empty(),"{}", r.warning);
        assert_eq!(r.timeline.first_edit.is_some(),side);
        if side {
            assert!(r.timeline.rows.iter().any(|(_,row)|row["details"]["data"]["parts"].to_string().contains("other file 1")));
            assert_eq!(r.timeline.rows.iter().flat_map(|(_,row)|edit::watch::changes(row)).count(),3);
        }
        println!("embedded side={side} verified {} states",images.len());
        let states = images.clone();
        let mut show = Show::new(r,[1600.,1062.],1.);
        for (ms,image) in states {
            show.to(ms);
            let shown = &show.p.app.views[0].data.as_ref().unwrap().take;
            assert_eq!(crate::model::action_replay::take_digest(shown),crate::model::action_replay::take_digest(&image.take));
        }
    }
}

#[cfg(target_os="macos")]
mod picture_bench;
#[cfg(target_os="macos")]
mod joined;
#[cfg(target_os="macos")]
mod review_gl;
mod review;
mod flow;
mod draft;
mod edges;

fn render(ctx: &egui::Context, textures: &mut soft_render::Textures, start: Instant,
          replay: bool, mut draw: impl FnMut(&egui::Context)) -> egui::ColorImage {
    let size = [1200, if replay { 760 + 70 + 32 } else { 760 }];
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(size[0] as f32, size[1] as f32));
    let output = ctx.run(headless::frame_input(screen, start, vec![]), |ctx| draw(ctx));
    textures.set(&output.textures_delta);
    let ppp = output.pixels_per_point;
    let primitives = ctx.tessellate(output.shapes, ppp);
    let image = soft_render::paint(&primitives, textures, size, ppp, headless::CLEAR);
    textures.free(&output.textures_delta);
    image
}

fn save(path: &Path, image: &egui::ColorImage) {
    let bytes = image.pixels.iter().flat_map(|c| c.to_array()).collect::<Vec<_>>();
    capture::write_png(path, image.size, png::ColorType::Rgba, &bytes).unwrap();
}

fn stamp(app: &TakViewerApp) -> serde_json::Value {
    let v = app.view();
    let mut nodes: Vec<_> = app.dock.main_surface().iter().map(|node| match node {
        egui_dock::Node::Leaf { tabs, active, .. } => format!("{tabs:?}/{}", active.0),
        egui_dock::Node::Horizontal { fraction, .. } => format!("H{fraction:.4}"),
        egui_dock::Node::Vertical { fraction, .. } => format!("V{fraction:.4}"),
        _ => String::new(),
    }).collect();
    // Tree storage grows in powers of two. Only trailing unused slots have no position.
    while nodes.last().is_some_and(String::is_empty) { nodes.pop(); }
    serde_json::json!([action_log::camera_json(v.cam), v.pb.frame, v.selected, v.primary, nodes])
}

#[test]
#[ignore = "pass a TAKM copy and {out}/proof as extra filters"]
fn watch_proof() {
    let args = || std::env::args_os().map(PathBuf::from);
    let out = args().find(|p| p.is_absolute() && p.ends_with("proof")).unwrap();
    let take = args().find(|p| tak_core::takm::is_takm_path(p)).unwrap();
    std::fs::create_dir_all(&out).unwrap();
    let start = Instant::now();
    let ctx = egui::Context::default();
    let mut textures = soft_render::Textures::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![take.clone()], None, None);
    for _ in 0..100 {
        render(&ctx, &mut textures, start, false, |c| app.frame(c));
        if app.view().data.is_some() && !app.view().busy() { break; }
    }
    assert!(app.view().data.is_some());
    app.start_test_action_log(&ctx, out.join("script"));
    let mut frames = Vec::new();
    for i in 0..8 {
        let v = app.view_mut();
        v.cam.orbit(27., 6.);
        v.pb.frame = v.pb.clamp(v.pb.first + i*3);
        v.select(i as usize % v.data.as_ref().unwrap().markers.len(), false);
        if i == 4 { app.show_pane(Pane::Selected); }
        let source = crate::model::action_source::ActionSource::agent();
        for part in ["frame", "camera", "selection"] { app.remember_view_source(app.active, part, source); }
        app.log_action_from(source, "selection", "Marker selected", || serde_json::Value::Null);
        let image = render(&ctx, &mut textures, start, false, |c| app.frame(c));
        frames.push((app.recorded_seq(), stamp(&app), image));
    }
    let log = app.finish_action_log().unwrap().unwrap();
    let ctx = egui::Context::default();
    let mut textures = soft_render::Textures::default();
    let mut player = Player::new(&ctx, Recording::load(&log, Some(take.clone())).unwrap());
    player.playing = false;
    for _ in 0..100 {
        render(&ctx, &mut textures, start, true, |c| player.draw(c));
        if player.app.view().data.is_some() && !player.app.view().busy() { break; }
    }
    let mut sheet = egui::ColorImage::new([1200, 8*431], egui::Color32::BLACK);
    for (i, (seq, expected, original)) in frames.iter().enumerate() {
        player.at = player.film.time_of(*seq) as f64;
        let replay = render(&ctx, &mut textures, start, true, |c| player.draw(c));
        if i == 3 { save(&out.join("player.png"), &replay); }
        for (side, image) in [original, &replay].iter().enumerate() {
            for y in 0..image.height()/2 {
                for x in 0..600 { sheet[(side*600+x, i*431+y)] = image[(x*2,y*2)]; }
            }
        }
        assert_eq!(stamp(&player.app), *expected, "draw {i}");
        assert!(!player.app.action_log.on());
        assert!(player.app.no_persist);
        assert!(player.app.window.settings_read_only);
    }
    let times:Vec<_>=frames.iter().map(|f|player.film.time_of(f.0) as f64).collect();
    let (a,b)=(times[2],times[4]);
    assert!(player.studio.cut(a) && player.studio.cut(b));
    assert!(player.studio.remove_clip(1));
    assert!(player.studio.set_speed(0,2.));
    for (i,(_,expected,_)) in frames.iter().enumerate() {
        if (2..4).contains(&i) {continue;}
        let elapsed=if i<2 {times[i]/2.} else {a/2.+times[i]-b};
        player.at=player.studio.advance(0.,elapsed,1.);
        assert_eq!(player.at,times[i]);
        render(&ctx,&mut textures,start,true,|c|player.draw(c));
        assert_eq!(stamp(&player.app),*expected,"edited draw {i}");
    }
    println!("Matched all six retained draws after removal and 2x");
    save(&out.join("side_by_side.png"), &sheet);
    println!("Matched all {} draws", frames.len());
    if let Some(log) = args().find(|p| p.extension().is_some_and(|ext| ext == "jsonl")) {
        let mut recording = Recording::load(&log, Some(take)).unwrap();
        assert_eq!(recording.timeline.duration, 11652);
        assert!(!recording.warning.is_empty());
        assert_eq!(recording.timeline.seek(0)["views"][0]["frame"], 1943);
        player.film = recording.timeline;
        player.files = recording.files;
        player.edits.clear();
        player.warning = recording.warning;
        let mut worst = Duration::ZERO;
        for i in 0..=728 {
            player.at = (i*16) as f64;
            let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1200.,862.));
            let input = headless::frame_input(screen, start, vec![]);
            let t = Instant::now();
            let output = ctx.run(input, |c| player.draw(c));
            let _ = ctx.tessellate(output.shapes, output.pixels_per_point);
            worst = worst.max(t.elapsed());
        }
        println!("v0.129.0 replay 729 draws, max {worst:?}");
    }
}

#[test]
fn vy1_lists_and_digest() {
    let root = TempDir::new("lists");
    let dir = root.join("w");
    takes(&dir);
    let mut run = begin(&dir, "a.takm");
    let state = json!({"panels":{
        "marker_order":[["B","A"],{"s":["B"]}],
        "comment_sort":"Frames", "comment_descending":true,
        "explorer":{"roots":[[dir,"Session"]],"collapsed":true,"editors_collapsed":true,
            "editors":[[1,0,0,dir.join("a.takm")]]}
    }});
    restore::apply(&run.ctx, &mut run.app, &state, &mut Value::Null, &Default::default(), 0);
    assert_eq!(run.app.settings.marker_order, ["B","A"]);
    assert_eq!(run.app.settings.marker_orders["s"], ["B"]);
    assert!(run.app.comment_sort.desc);
    assert_eq!(run.app.comment_sort.key, comment_list::SortKey::Frames);
    assert_eq!(run.app.workspace.name_of(&dir), Some("Session"));
    assert!(run.app.explorer.folds().1 && run.app.explorer.editors_collapsed);
    assert_eq!(run.app.editor_selection.selected.len(), 1);
    assert_eq!(restore::missing(&state), ["folder contents"]);
    let digest = |name: &str, frame, x| crate::model::action_replay::marker_digest(
        [Some((name, [(frame,[x,0.,0.])].into_iter()))]);
    let base = digest("a",1,0.);
    assert_ne!(base,digest("b",1,0.));
    assert_ne!(base,digest("a",2,0.));
    assert_ne!(base,digest("a",1,0.001));
}

#[test]
fn vy1_filter_picture() {
    let root = TempDir::new("vy1"); let dir = root.join("w"); takes(&dir);
    let mut run = begin(&dir, "d.takm");
    run.app.set_graph_float(false); run.app.show_pane(Pane::Graph);
    let d = run.app.views[0].data.clone().unwrap();
    let mut layout = crate::model::graph_cells::Layout::channels();
    layout.fill_grid(&d, 0);
    run.app.views[0].graph.layout = Some(layout);
    steps(&mut run, 10);
    run.app.start_test_action_log(&run.ctx.clone(), root.join("log")); steps(&mut run, 2);
    let mut all = vec![moment(&mut run, "raw", true)];
    { let f = run.app.views[0].filters.clone(); let mut f = f.lock().unwrap(); f.devices.entry(0).or_default().settings =
        crate::model::device_filter::Settings { enabled: true, show_raw: false, steps: vec![tak_core::signal::Step::Demean, tak_core::signal::Step::Rectify] }; }
    for _ in 0..40 { std::thread::sleep(Duration::from_millis(5)); steps(&mut run, 1); }
    all.push(moment(&mut run, "filtered", true));
    let log = finish(&mut run);
    let mut show = Show::new(Recording::load(&log, None).unwrap(), [1600., 960. + 102.], 1.);
    let channels = |app: &TakViewerApp| {
        let filters = app.views[0].filters.lock().unwrap();
        let output = filters.devices.get(&0)?.display().output?;
        Some(output.channels.iter().map(|c| c.runs.clone()).collect::<Vec<_>>())
    };
    let expected = channels(&run.app).unwrap();
    assert!(!expected.is_empty());
    for i in [1, 0, 1] {
        show.to(show.p.film.time_of(all[i].seq));
        for _ in 0..100 {
            if channels(&show.p.app).is_some() == (i == 1) { break; }
            std::thread::sleep(Duration::from_millis(2));
            show.draw(1. / 60.);
        }
        assert_eq!(channels(&show.p.app), (i == 1).then(|| expected.clone()));
    }
}

#[test]
fn vy1_edit_chain() {
    let root = TempDir::new("chain");
    let dir = root.join("w");
    takes(&dir);
    let mut run = begin(&dir, "a.takm");
    let ctx = run.ctx.clone();
    run.app.start_test_action_log(&ctx, root.join("log"));
    steps(&mut run, 3);
    let mut points = vec![moment(&mut run,"start",false)];
    for method in ["linear","linear","smooth","delete","pattern","unlabel","refuse"] {
        run.app.views[0].select(0, false);
        run.app.views[0].range = if method == "delete" { Some((5,6)) } else { None };
        if method == "refuse" { run.app.views[0].selected.clear(); }
        edit::watch::test_edit(&mut run.app, &ctx, method);
        steps(&mut run, 5);
        points.push(moment(&mut run,method,false));
    }
    let log = finish(&mut run);
    let recording = Recording::load(&log,None).unwrap();
    let results: Vec<_> = recording.timeline.rows.iter().filter(|(_,r)| r["kind"] == "edit_result")
        .map(|(_,r)| &r["details"]).collect();
    assert!(results.iter().any(|r| r["changed"] == false), "{results:?}");
    assert!(results.iter().any(|r| r["accepted"] == false), "{results:?}");
    assert!(recording.timeline.first_edit.is_none(), "{results:?}");
    assert!(recording.edits.values().next().unwrap().len() >= 4);
    compare(&log,&points,4,false);
}

#[test]
#[ignore = "pass a TAKM copy and {out}/proof as extra filters"]
fn watch_edit_proof() {
    let args = || std::env::args_os().map(PathBuf::from);
    let out = args().find(|p| p.is_absolute() && p.ends_with("proof")).unwrap();
    let take = args().find(|p| tak_core::takm::is_takm_path(p)).unwrap();
    let before = tak_core::file_stamp::at(&take).unwrap();
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![take.clone()], None, None);
    let start = Instant::now();
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1400.,840.));
    let draw = |app: &mut TakViewerApp| {
        let _ = ctx.run(headless::frame_input(screen,start,vec![]), |c| app.frame(c));
        assert!(start.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(4));
    };
    while app.view().data.is_none() || app.view().busy() { draw(&mut app); }
    app.view_mut().pb.set_frame(21,0.);
    draw(&mut app);
    let markers = &app.view().data.as_ref().unwrap().markers;
    let mut named = markers.iter().enumerate().filter_map(|(i,m)| {
        Some((i,m.uid,tak_core::edit::LabelKey {parent:m.parent?,slot:m.slot?}))
    });
    let (i,uid,_) = named.find(|(i,_,_)| markers[*i].present(21)).unwrap();
    let (_,_,target) = named.next().unwrap();
    app.start_test_action_log(&ctx, out.join("edits"));
    app.view_mut().select(i,false);
    draw(&mut app);
    app.assign_point_label(&ctx,app.active,uid,target,true);
    while app.marker_job_running(app.active) || app.view().edit_refresh.is_some() { draw(&mut app); }
    draw(&mut app);
    let log = app.finish_action_log().unwrap().unwrap();
    let r = Recording::load(&log, None).unwrap();
    assert_eq!(r.warning, "");
    assert_eq!(r.edits.values().next().unwrap().len(), 2);
    let displayed = |d: &tak_core::view_data::ViewData| d.markers.iter()
        .map(|m| (m.name.clone(),m.position(21).map(|p| [p.x,p.y,p.z]))).collect::<Vec<_>>();
    assert_eq!(displayed(&r.edits.values().next().unwrap()[1].1), displayed(app.view().data.as_ref().unwrap()));
    assert_eq!(before, tak_core::file_stamp::at(&take).unwrap());
    let altered = std::fs::read_to_string(&log).unwrap().replacen(&format!("\"size\":{}",before.0), "\"size\":1", 1);
    let other = out.join("changed.jsonl");
    std::fs::write(&other, altered).unwrap();
    let r = Recording::load(&other, None).unwrap();
    assert!(r.warning.is_empty() && !r.edits.is_empty() && r.timeline.first_edit.is_none());
}

use crate::app::tests::action_paired::{mods, Rng, Run};
use tak_core::test_support::TempDir;
use serde_json::{Value, json};
use std::time::Duration;

fn picture(app: &TakViewerApp, ctx: &egui::Context) -> (Value, Value) {
    let mut screens = vec![];
    let mut markers = vec![];
    for slot in app.open_views() {
        let v = &app.views[slot];
        let Some(d) = &v.data else { continue };
        let mut cam = v.cam;
        if let Some(t) = v.follow_target.filter(|_| cam.follow) { cam.pivot = t; }
        cam.follow = false;
        screens.push(json!([slot, v.path(), action_log::camera_json(cam), v.pb.frame, v.range, v.primary,
            v.ordered_selection(), v.graph.layout, v.graph.zoom_scales(), graph::tracks::zoom_extent(ctx, v.file_id)
                .unwrap_or((v.pb.first as f64 - 0.5, v.pb.last as f64 + 0.5))]));
        markers.push(crate::model::action_replay::marker_digest(d.take.trajectories.iter()
            .map(|t| Some((t.name.as_str(), t.frames.iter().copied().zip(t.xyz.iter().copied()))))));
    }
    (json!([app.active, stamp(app)[4], screens]), json!(markers))
}

struct Moment { step: String, seq: u64, state: (Value, Value) }
fn moment(run: &mut Run, step: &str, _: bool) -> Moment {
    // Focus can update the next camera after the scene was painted.
    let mut state = picture(&run.app, &run.ctx);
    let drawn = run.app.recorded_state();
    for screen in state.0[2].as_array_mut().unwrap() {
        let view = &drawn["views"][screen[0].as_u64().unwrap() as usize];
        let mut camera = view["camera"].clone();
        camera["pivot"] = camera["center"].clone();
        camera["follow"] = false.into();
        for k in ["center","rect","scale"] { camera.as_object_mut().unwrap().remove(k); }
        screen[2] = camera;
        screen[3] = view["frame"].clone();
    }
    let m = Moment { step: step.into(), seq: run.app.recorded_seq(), state };
    std::thread::sleep(Duration::from_millis(3));
    m
}
struct Show { ctx: egui::Context, p: Player, t: f64, tex: soft_render::Textures, size: [f32; 2], ppp: f32 }

impl Show {
    fn new(r: Recording, size: [f32; 2], ppp: f32) -> Self {
        let ctx = egui::Context::default();
        let mut p = Player::new(&ctx, r);
        p.playing = false;
        Show { ctx, p, t: 0., tex: Default::default(), size, ppp }
    }
    fn draw(&mut self, dt: f64) -> egui::FullOutput {
        self.t += dt;
        let mut raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, self.size.into())),
            focused: true, time: Some(self.t), ..Default::default() };
        raw.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(self.ppp);
        let out = self.ctx.run(raw, |c| self.p.draw(c));
        self.tex.set(&out.textures_delta);
        out
    }
    fn to(&mut self, ms: u64) -> egui::FullOutput {
        self.p.at = ms as f64;
        let mut calm = 0;
        for _ in 0..3000 {
            let out = self.draw(1. / 60.);
            if self.p.app.views.iter().any(|v| v.busy()) { calm = 0; std::thread::sleep(Duration::from_millis(1)); } else { calm += 1; }
            if calm >= 5 { return out; }
        }
        panic!("stuck at {ms}")
    }
}
fn takes(dir: &Path) {
    use tak_core::sample_tak as s;
    std::fs::create_dir_all(dir).unwrap();
    for (name, bytes) in [("a.takm", s::sample_tak_for_label_walk()), ("b.takm", s::sample_tak_for_legs()), ("d.takm", s::sample_tak_with_devices())] {
        tak_core::takm::write(&mut std::fs::File::create(dir.join(name)).unwrap(), &bytes, "synthetic.tak", "").unwrap();
    }
}

fn begin(dir: &Path, first: &str) -> Run {
    let ctx = egui::Context::default();
    let app = TakViewerApp::build(&ctx, None, vec![dir.join(first)], None, None);
    let mut run = Run { ctx, app, t: 10. };
    for _ in 0..3 { run.frame(vec![], mods(0), 0.); }
    run.settle(mods(0));
    for _ in 0..5 { run.frame(vec![], mods(0), 1. / 60.); }
    run.app.quiet();
    run
}

fn finish(run: &mut Run) -> PathBuf { run.app.finish_action_log().unwrap().unwrap() }

#[test]
fn z3_discard() {
    for embedded in [false,true] { discard_session(embedded); }
}

fn discard_session(embedded: bool) {
    let root = TempDir::new("discard");
    let dir = root.join("w");
    takes(&dir);
    let mut run = begin(&dir, "a.takm");
    let ctx = run.ctx.clone();
    run.app.open_side(&ctx, dir.join("b.takm"));
    run.settle(mods(0));
    run.app.activate(0);
    if embedded { run.app.toggle_action_log(&ctx); }
    else { run.app.start_test_action_log(&ctx, root.join("log")); }
    steps(&mut run, 3);
    assign(&mut run, 0, 0, 1);
    assert!(run.app.discard_editor_work(&ctx, 0));
    steps(&mut run, 5);
    run.app.close_view(0);
    // Closing the recording owner stops its writer. Collect the result before polling.
    let saved = embedded.then(|| finish(&mut run));
    steps(&mut run, 5);
    run.app.open_side(&ctx, dir.join("a.takm"));
    run.settle(mods(0));
    steps(&mut run, 5);
    let log = saved.unwrap_or_else(||finish(&mut run));
    let r = Recording::load(&log, None).unwrap();
    if embedded {
        let row = &r.timeline.rows.iter().find(|(_,r)| r["kind"]=="marker_discard").unwrap().1;
        assert_eq!(row["details"]["data"]["file"],"this file");
        assert_eq!(row["details"]["data"]["saved"].as_str().unwrap().len(),64);
        let part = r.timeline.rows.iter().flat_map(|(_,r)|edit::watch::changes(r)).next().unwrap();
        assert!(part["marker_start"]["delta"][0].as_array().unwrap().iter().take(2)
            .any(|track|track["label"][0].is_array() && track["label"][1].is_number()));
        assert!(r.timeline.rows.iter().any(|(_,r)|r["details"]["marker_sha256"].is_string()));
    }
    assert!(r.warning.is_empty(), "{}", r.warning);
    let images = r.edits.values().next().unwrap();
    assert_eq!(images.len(), 3);
    let displayed = |d: &tak_core::view_data::ViewData| d.markers.iter().map(|m|
        (m.uid,m.name.clone(),m.parent,m.slot,(0..=100).map(|f| m.position(f)).collect::<Vec<_>>())
    ).collect::<Vec<_>>();
    let before = displayed(&images[0].1);
    assert_ne!(before, displayed(&images[1].1));
    assert_eq!(before, displayed(&images[2].1));
    assert_eq!(images[0].1.take.trajectories[0].xyz, images[2].1.take.trajectories[0].xyz);
    let path = dir.join("a.takm");
    let data = tak_core::view_data::ViewData::build(tak_core::tak::read_take(&path).unwrap());
    run.app.views[1].overlays[0] = Some(crate::model::views::Overlay::from_data(path,data));
    for i in [1,2,0,1] {
        let (ms,image) = &images[i];
        let fresh = tak_core::view_data::ViewData::build(image.take.clone());
        restore::apply(&ctx,&mut run.app,&json!({}),&mut Value::Null,&r.edits,*ms);
        assert_eq!(displayed(&run.app.views[1].overlays[0].as_ref().unwrap().data), displayed(&fresh));
    }
    assert!(r.timeline.rows.iter().any(|(_,r)| r["kind"] == "marker_discard"));
}

#[test]
fn z3_gap_without_edits() {
    let root = TempDir::new("gap");
    let path = root.join("log");
    std::fs::write(&path, concat!(
        r#"{"seq":1,"elapsed_ms":0,"kind":"start","details":{"format":2,"state":{}}}"#, "\n",
        r#"{"seq":3,"elapsed_ms":50,"kind":"state","details":{"full":true,"state":{}}}"#, "\n"
    )).unwrap();
    let mut film = Timeline::read(&path).unwrap();
    restore::pictures(&mut film, &Default::default(), &Default::default(), &mut String::new());
    assert_eq!(film.first_edit, Some(50));
}

#[cfg(target_os = "linux")]
fn vz_peak() -> u64 { std::fs::read_to_string("/proc/self/status").unwrap().lines().find(|l| l.starts_with("VmHWM")).unwrap().split_whitespace().nth(1).unwrap().parse::<u64>().unwrap() / 1024 }

/// Two hours at 60 draws a second. `tabs` open layout tabs, `views` playing with the camera following.
#[cfg(target_os = "linux")]
fn vz_long(tag: &str, tabs: usize, two: bool, sets: u64) -> (u64, f32) {
    use std::io::Write;
    let root = TempDir::new("vz"); let dir = root.join("w"); takes(&dir);
    let mut run = begin(&dir, "a.takm");
    let c = run.ctx.clone();
    if two { run.app.open_side(&c, dir.join("b.takm")); run.settle(mods(0)); }
    for _ in 1..tabs { run.app.new_layout_tab(); run.app.open_side(&c, dir.join("a.takm")); run.settle(mods(0)); steps(&mut run, 2); }
    run.app.start_test_action_log(&c, root.join("log")); steps(&mut run, 3);
    let log = finish(&mut run); drop(run);
    let first = std::fs::read_to_string(&log).unwrap().lines().next().unwrap().to_owned();
    let state = first.len();
    let p = root.join("long.jsonl");
    let mut f = std::io::BufWriter::new(std::fs::File::create(&p).unwrap());
    writeln!(f, "{first}").unwrap();
    let mut seq = 2u64;
    let total = 120 * 3600u64;
    let mut frame = 0;
    let all = ["yaw","pitch","distance","fov_y","px","py","pz","cx","cy","cz","scale"];
    while frame < total {
        let n = 15.min(total - frame);
        let mut groups: Vec<(&str, u64, Vec<&str>)> = vec![("playback", 1, vec!["frame"]), ("pointer", 0, vec!["x","y","shape","buttons"])];
        // Which camera columns moved differs from batch to batch.
        let mask = (frame / 15) % sets.max(1) + 1;
        let cam: Vec<&str> = if sets > 0 { all.iter().enumerate().filter(|(i,_)| ((mask * 2654435761) >> 7) >> i & 1 == 1).map(|(_,k)| *k).collect() } else { vec!["yaw"] };
        let cam = if cam.is_empty() { vec!["yaw"] } else { cam };
        groups.push(("camera", 1, cam.clone()));
        if two { groups.push(("playback", 2, vec!["frame"])); groups.push(("camera", 2, cam)); }
        let g = groups.len() as u64;
        for (k, (what, view, cols)) in groups.iter().enumerate() {
            let mut fields = vec!["seq","ms"]; fields.extend(cols);
            let samples: Vec<Value> = (0..n).map(|i| { let mut r = vec![json!(seq + i*g + k as u64), json!((frame+i)*1000/60)];
                for c in cols { r.push(if *c == "frame" { json!((frame+i) % 12) } else if ["shape","buttons"].contains(c) { json!(0) } else { json!((frame+i) as f64 * 0.0137) }); } Value::Array(r) }).collect();
            writeln!(f, "{}", json!({"kind":"path","seq":seq + k as u64,"elapsed_ms":frame*1000/60,"text":"[mouse]","local_time":"2026-12-27T15:00:00.000+09:00","window":1,
                "source":{"actor":"user","by":"mouse","via":"scene","shortcut":null,"cause":null},"details":{"gesture":1,"view":view,"what":what,"fields":fields,"samples":samples}})).unwrap();
        }
        seq += g * n; frame += n;
    }
    drop(f);
    let size = p.metadata().unwrap().len() / 1_000_000;
    let before = rss();
    std::fs::write("/proc/self/clear_refs", "5").unwrap();
    let t = Instant::now();
    let r = Recording::load(&p, None).unwrap();
    let s = t.elapsed().as_secs_f32();
    let (peak, after) = (vz_peak().saturating_sub(before), rss().saturating_sub(before));
    println!("VZ LONG {tag}: state {state} bytes, log {size} MB, {} samples, read {s:.1} s, added at peak {peak} MB, after {after} MB", r.timeline.count());
    (peak, s)
}
#[test]
#[ignore = "long"]
#[cfg(target_os = "linux")]
fn z3_long() {
    let (peak, seconds) = vz_long("2 views, 60 camera column sets, 8 tabs", 8, true, 60);
    assert!(peak < 300 && seconds < 3.);
}

#[test]
fn joint_scale_replay_seeks_between_auto_pending_manual_and_legacy() {
    let root = TempDir::new("joint_scale");
    let dir = root.join("w");
    takes(&dir);
    let mut run = begin(&dir, "a.takm");
    let mut previous = Value::Null;
    for (choice, step, expected) in [
        (Some(0), Some(400), Some(400)), (Some(0), None, Some(0)),
        (Some(200), None, None), (Some(0), Some(1600), Some(1600)),
        (None, None, None), (Some(0), Some(400), Some(400)),
    ] {
        let mut display = json!({"joint_bars":true});
        if let Some(n) = choice { display["joint_scale"] = json!(n); }
        let mut state = json!({"panels":{"scene":{"anatomy_display":display}}});
        if choice.is_some() { state["panels"]["joint_auto_step"] = json!(step); }
        restore::apply(&run.ctx, &mut run.app, &state, &mut previous, &Default::default(), 0);
        let shown = &run.app.settings.scene.anatomy_display;
        assert!(shown.joint_bars);
        assert_eq!(shown.joint_scale, choice.unwrap_or(800));
        assert_eq!(shown.replay_step, expected);
    }
}

#[test]
fn ticked_force_plates_come_back_by_their_place_in_the_file() {
    use crate::model::plates::tests::{step, ticks, walk};
    let root = TempDir::new("ticks");
    let dir = root.join("w");
    takes(&dir);
    let mut run = begin(&dir, "a.takm");
    run.app.views[0].data = Some(std::sync::Arc::new(walk("a.takm", &step())));
    let mut previous = Value::Null;
    for (devices, names) in [(json!([[0, 1]]), &["Left", "Right"][..]), (json!([[1]]), &["Right"]), (json!([[7]]), &[]), (Value::Null, &[])] {
        restore::apply(&run.ctx, &mut run.app, &json!({"panels":{"combined_plates":devices}}), &mut previous, &Default::default(), 0);
        assert_eq!(run.app.settings.combined_plates, ticks(names), "{devices}");
    }
}

#[test]
fn z3_windows_and_bones() {
    let root = TempDir::new("bones");
    let dir = root.join("w");
    takes(&dir);
    let mut run = begin(&dir, "a.takm");
    let mut previous = Value::Null;
    for ids in [vec![1usize, 4], vec![], vec![2]] {
        let state = json!({"panels":{"anatomy_hidden":ids, "anatomy_stretch":!ids.is_empty()}});
        restore::apply(&run.ctx, &mut run.app, &state, &mut previous, &Default::default(), 0);
        let display = &run.app.settings.scene.anatomy_display;
        assert_eq!(display.stretch, !ids.is_empty());
        assert_eq!(*display.hidden, ids.into_iter().collect());
    }
    // Older versions had a button for it. The body is blue as it was then, the panel has nothing about it.
    let texts = |run: &mut Run| {
        let mut out = Default::default();
        for _ in 0..4 { out = run.ctx.clone().run(Default::default(), |ctx| run.app.frame(ctx)); }
        out.shapes.iter().filter_map(|s| match &s.shape { egui::Shape::Text(t) => Some(t.galley.text().to_owned()), _ => None }).collect::<Vec<_>>()
    };
    run.app.show_pane(Pane::Anatomy);
    for stretch in [true, false] {
        restore::apply(&run.ctx, &mut run.app, &json!({"panels":{"anatomy_stretch":stretch}}), &mut previous, &Default::default(), 0);
        assert_eq!(run.app.settings.scene.anatomy_display.stretch, stretch);
        run.app.show_pane(Pane::Anatomy);
        let texts = texts(&mut run);
        assert!(texts.iter().any(|t| t == "X-ray") && texts.iter().all(|t| !t.contains("Stretch")), "{texts:?}");
    }
    // Several chosen muscles, and the one row and side of older recordings, once the body is there.
    let model = std::sync::Arc::new(tak_core::anatomy::Model::bundled().unwrap());
    let renderer = crate::anatomy::Renderer::new(model.clone());
    let catalog = &renderer.catalog;
    let index = |id: &str| catalog.index(id).unwrap();
    let soleus = catalog.leaf(index("soleus_r")).unwrap();
    for (panels, wanted) in [(json!({"anatomy_picks":[index("soleus_r"), index("sacrum")]}), "soleus_r,sacrum"),
        (json!({"anatomy_pick":[soleus, 1]}), "soleus_r"), (json!({"anatomy_pick":[soleus, null]}), "soleus"),
        (json!({"anatomy_pick":null}), ""), (json!({}), "")] {
        restore::apply(&run.ctx, &mut run.app, &json!({"panels":panels}), &mut previous, &Default::default(), 0);
        run.app.settings.scene.anatomy = true;
        run.app.anatomy.panel.file_id = Some(run.app.views[run.app.active].file_id);
        run.app.anatomy.panel.chosen = catalog.choice("vastus_lateralis");
        let v = &mut run.app.views[run.app.active];
        let mut scene = crate::anatomy::SceneFrame::sample(v.file_id, v.pb.frame);
        (scene.original, scene.renderer) = (crate::anatomy::Frame::new(&model, scene.frame.pose.clone()), renderer.clone());
        v.anatomy = Some(scene);
        run.app.anatomy.driver = Some(crate::anatomy::driver::Driver::with_lines(v, vec![]));
        let _ = run.ctx.clone().run(Default::default(), |ctx| run.app.update_anatomy(ctx));
        assert_eq!(run.app.anatomy.panel.chosen, if wanted.is_empty() { Default::default() } else { catalog.choice(wanted) }, "{wanted}");
    }
    for key in ["about", "updates", "captures_saved", "notice", "error", "scene_marker_menu",
                "explorer_menu", "capturing", "c3d"] {
        assert!(restore::missing(&json!({"panels":{"windows":{(key):true}}})).contains(&"open window or menu"));
    }
}

#[test]
fn z3_legacy_reopen() {
    let rows = vec![
        (0,json!({"kind":"start","details":{"state":{"views":[{"file":{"path":"a","unsaved":true}}]}}})),
        (1,json!({"kind":"state","details":{"full":true,"views":[]}})),
        (2,json!({"kind":"state","details":{"full":true,"views":[{"file":{"path":"a"}}]}})),
    ];
    assert_eq!(edit::watch::uncertain_reopen("a", &rows), Some(2));
    let reload = vec![
        (0,json!({"kind":"start","details":{"state":{"views":[{"file":{"path":"a","file_id":1,"unsaved":true}}]}}})),
        (3,json!({"kind":"state","details":{"full":true,"views":[{"file":{"path":"a","file_id":2}}]}})),
    ];
    assert_eq!(edit::watch::uncertain_reopen("a", &reload), Some(3));
    let mut saved = reload.clone();
    saved.insert(1,(1,json!({"kind":"save_complete","details":{"context":{"file":"a"}}})));
    assert_eq!(edit::watch::reopen_after_edits("a",&saved,true),None);
    assert_eq!(edit::watch::reopen_after_edits("a",&saved,false),Some(3));
    saved.insert(2,(2,reload[0].1.clone()));
    assert_eq!(edit::watch::reopen_after_edits("a",&saved,true),Some(3));
    let mut tab = rows.clone();
    tab[0].1["details"]["state"]["views"][0]["file"]["file_id"] = json!(7);
    tab[2].1["details"]["views"][0]["file"]["file_id"] = json!(7);
    assert_eq!(edit::watch::uncertain_reopen("a", &tab), None);
    let mut shared = vec![tab[0].clone()];
    shared.push((1,json!({"kind":"file_open","details":{"data":{"parts":[{"kind":"file_open",
        "data":{"before":{"files":[]},"after":{"files":["a"]}}}]}}})));
    shared.push((2,json!({"kind":"state","details":{"full":true,"views":[{"file":{"path":"a","file_id":8}}],
        "hidden_views":[{"views":[{"file":{"path":"a","file_id":7}}]}]}})));
    assert_eq!(edit::watch::uncertain_reopen("a", &shared), None);
}

/// Random real input. mode 0 view only, 1 marker edits without saving, 2 everything.
fn session(seed: u64, mode: u8, steps: usize, dir: &Path) -> (PathBuf, Vec<Moment>) {
    takes(dir);
    let mut run = begin(dir, "a.takm");
    run.app.workspace.add_root(dir.to_path_buf());
    for _ in 0..30 { std::thread::sleep(Duration::from_millis(3)); run.frame(vec![], mods(0), 0.); }
    if seed % 3 == 0 { run.app.show_pane(Pane::Comments); }
    if seed % 3 == 1 { run.app.show_pane(Pane::Graph); }
    run.app.views[0].select(0, false);
    run.frame(vec![], mods(0), 1. / 60.);
    run.app.quiet();
    run.app.start_test_action_log(&run.ctx.clone(), dir.with_extension("log"));
    run.frame(vec![], mods(0), 1. / 60.);
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    let mut moments = vec![moment(&mut run, "start", true)];
    let mut i = 0;
    while i < steps {
        if i == steps / 4 && mode != 3 { let c = run.ctx.clone(); run.app.open_side(&c, dir.join("d.takm")); run.settle(mods(0)); }
        if i == steps / 2 && mode != 3 { let c = run.ctx.clone(); run.app.new_layout_tab(); run.app.open_side(&c, dir.join("b.takm")); run.settle(mods(0)); }
        let (frames, name) = run.action(&mut rng);
        let word = name.split(' ').next().unwrap();
        let ok = match mode {
            0 => matches!(word, "view" | "marker" | "wheel" | "click"),
            3 => matches!(word, "edit" | "history" | "marker") && !name.contains("Key M") && !name.contains("edit M ") && !name.contains("edit K") && !name.contains("edit T") || (word == "view" && !name.contains("Page") && !name.contains(" T m") && !name.contains("W m") && !name.contains("Tab") && !name.contains("F2")),
            1 => !matches!(word, "save" | "held" | "right" | "type" | "two") && !name.contains("Key M") && !name.contains(" M ") && !name.contains(" K ") && !name.contains(" T "),
            _ => true,
        };
        if !ok { continue; }
        i += 1;
        for (e, m) in frames {
            run.frame(e, mods(m), 1. / 60.); run.settle(mods(m));
            if rng.next(4) == 0 { moments.push(moment(&mut run, &name, false)); }
        }
        for _ in 0..22 { run.frame(vec![], mods(0), 1. / 60.); }
        run.settle(mods(0));
        run.frame(vec![], mods(0), 1. / 60.);
        moments.push(moment(&mut run, &name, i % 12 == 0));
    }
    (finish(&mut run), moments)
}

fn shuffled(n: usize, seed: u64) -> Vec<usize> {
    let mut rng = Rng(seed | 1);
    let mut v: Vec<_> = (0..n).collect();
    for i in (1..n).rev() { v.swap(i, rng.next(i + 1)); }
    v
}

fn say(text: impl AsRef<str>) { println!("VY {}", text.as_ref()); }

fn steps(run: &mut Run, n: usize) { for _ in 0..n { run.frame(vec![], mods(0), 1. / 60.); } if run.app.no_persist { std::thread::sleep(Duration::from_millis(5)); return; } run.settle(mods(0)); std::thread::sleep(Duration::from_millis(3)); }

/// Assign the label of the second marker to the first one, like the scene click does.
fn assign(run: &mut Run, slot: usize, from: usize, to: usize) {
    let d = run.app.views[slot].data.clone().unwrap();
    let key = |i: usize| tak_core::edit::LabelKey { parent: d.markers[i].parent.unwrap(), slot: d.markers[i].slot.unwrap() };
    let c = run.ctx.clone();
    run.app.assign_point_label(&c, slot, d.markers[from].uid, key(to), true);
    for _ in 0..400 {
        run.frame(vec![], mods(0), 1. / 60.);
        if !run.app.marker_job_running(slot) && run.app.views[slot].edit_refresh.is_none() { break; }
        std::thread::sleep(Duration::from_millis(1));
    }
    steps(run, 3);
}

fn undo(run: &mut Run, redo: bool) { let c = run.ctx.clone(); run.app.undo_redo(&c, redo); steps(run, 5); }

/// Every device, several step kinds, forward and back.
#[test]
fn vz1_filters_all_devices() {
    let root = TempDir::new("vz"); let dir = root.join("w"); takes(&dir);
    let mut run = begin(&dir, "d.takm");
    let c = run.ctx.clone();
    let n = run.app.views[0].data.as_ref().unwrap().devices.len();
    run.app.start_test_action_log(&c, root.join("log")); steps(&mut run, 3);
    use tak_core::signal::Step;
    let kinds = [vec![Step::Demean, Step::Rectify], vec![Step::MovingRms { window_ms: 33.3 }],
        vec![Step::LowPass { cutoff_hz: 6.123456789, order: 4, zero_phase: true }, Step::Demean],
        vec![Step::BandStop { low_hz: 49.1, high_hz: 50.9, order: 2, zero_phase: false }]];
    let get = |app: &TakViewerApp| { let f = app.views[0].filters.lock().unwrap();
        let mut v: Vec<_> = f.devices.iter().filter(|(_,d)| d.settings != Default::default()).map(|(i,d)| (*i, format!("{:?}", d.settings))).collect(); v.sort(); v };
    let mut all = vec![];
    for i in 0..n.max(1) * 2 {
        { let f = run.app.views[0].filters.clone(); let mut f = f.lock().unwrap();
          f.devices.entry(i % n.max(1)).or_default().settings = crate::model::device_filter::Settings { enabled: i % 3 != 2, show_raw: i % 2 == 0, steps: kinds[i % 4].clone() }; }
        steps(&mut run, 3);
        all.push((run.app.recorded_seq(), get(&run.app))); std::thread::sleep(Duration::from_millis(4));
    }
    let log = finish(&mut run);
    assert!(n > 1);
    let mut show = Show::new(Recording::load(&log, None).unwrap(), [1600.,960.+102.], 1.);
    for i in (0..all.len()).chain((0..all.len()).rev()) {
        let ms = show.p.film.time_of(all[i].0); show.to(ms);
        assert_eq!(get(&show.p.app), all[i].1, "{i}");
    }
}

#[test]
fn z4_no_live_folders() {
    let root = TempDir::new("folders");
    let dir = root.join("w");
    takes(&dir);
    let mut run = begin(&dir,"a.takm");
    run.app.workspace.add_root(dir.clone());
    run.app.show_pane(Pane::Explorer);
    steps(&mut run,10);
    run.app.start_test_action_log(&run.ctx.clone(),root.join("log"));
    steps(&mut run,5);
    let log = finish(&mut run);
    // The live recorder only includes roots scrolled into view.
    let text = std::fs::read_to_string(&log).unwrap();
    std::fs::write(&log,text.replace("\"roots\":[]",&format!("\"roots\":[[{},null]]",json!(dir)))).unwrap();
    let mut show = Show::new(Recording::load(&log,None).unwrap(), [1600.,960.+102.],1.);
    show.to(show.p.film.duration);
    assert!(show.p.missing.contains(&"folder contents"));
    let _ = egui::Context::default().run(Default::default(), |c| show.p.edit_frame(c,None,0.));
    println!("FOLDER {}", show.p.editor.notice);
    assert!(show.p.editor.notice.contains("화면에서 빠진 항목: "));
    assert!(show.p.editor.notice.contains("폴더 내용"));
    let w = &show.p.app.workspace;
    assert!(w.roots().is_empty() && w.listing(&dir).is_none() && !w.is_loading());
}

#[test]
fn z4_warnings_and_gap() {
    let state = json!({"dock":[{},{}],"panels":{"windows":{"settings":true},
        "filters":[{"2":{"enabled":true,"steps":[{"method":"unknown"}]}}]}});
    assert_eq!(restore::missing(&state), ["device filter","separate panels","open window or menu"]);
    let root = TempDir::new("lost");
    let path = root.join("log");
    std::fs::write(&path, concat!(
        r#"{"seq":1,"elapsed_ms":0,"kind":"start","details":{"format":2,"state":{"a":1}}}"#, "\n",
        r#"{"seq":3,"elapsed_ms":20,"kind":"state","details":{"state":{"a":2}}}"#, "\n",
        r#"{"seq":4,"elapsed_ms":50,"kind":"state","details":{"full":true,"state":{"a":3}}}"#, "\n",
        r#"{"seq":5,"elapsed_ms":60,"kind":"stop"}"#
    )).unwrap();
    let mut r = Recording::load(&path,None).unwrap();
    assert_eq!(r.warning, " Missing recording rows. Marker edits not shown from the first gap.");
    for ms in [0,19,20,35,49,50,60,49,19] {
        r.timeline.seek(ms);
        assert_eq!(r.timeline.known, !(20..50).contains(&ms), "{ms}");
    }
}

fn compare(log: &Path, moments: &[Moment], count: usize, changed: bool) {
    let recording = Recording::load(log, None).unwrap();
    let changes = recording.timeline.rows.iter().flat_map(|(_,r)| edit::watch::changes(r)).count();
    let shown: usize = recording.edits.values().map(|i| i.len()-1).sum();
    println!("shown {shown}/{changes}, warning {}", recording.warning);
    assert_eq!((shown,changes), (count,count));
    assert_eq!(recording.warning, if changed { FILE_CHANGED } else { "" });
    assert_eq!(recording.timeline.first_edit, None);
    let mut linear = Timeline::read(log).unwrap();
    let mut jumps = Timeline::read(log).unwrap();
    let mut rng = Rng(77);
    let mut times: Vec<_> = (0..800).map(|_| rng.next(linear.duration as usize + 1) as u64).collect();
    times.sort_unstable();
    let states: Vec<_> = times.iter().map(|&ms| linear.seek(ms).clone()).collect();
    for i in shuffled(times.len(), 99) {
        assert_eq!(jumps.seek(times[i]), &states[i], "jump at {}", times[i]);
    }
    let mut show = Show::new(recording, [1600.,960. + 102.], 1.);
    for i in (0..moments.len()).chain(shuffled(moments.len(), 18)) {
        let m = &moments[i];
        let ms = show.p.film.time_of(m.seq);
        show.to(ms);
        assert!(show.p.film.known);
        let seen = picture(&show.p.app, &show.ctx);
        assert_eq!(seen.0, m.state.0, "{i} {}", m.step);
        assert_eq!(seen.1, m.state.1, "{i} {}", m.step);
    }
}
#[test]
fn vy1_short() {
    let root = TempDir::new("short");
    let (log, moments) = session(1, 0, 12, &root.join("w"));
    compare(&log, &moments, 0, false);
}
fn check_seed(seed: u64) {
    for mode in [2,1,3,0] {
        let root = TempDir::new("random");
        let (log, moments) = session(seed, mode, 90, &root.join("w"));
        println!("mode {mode} seed {seed}");
        let counts = [[0,0,0,1],[27,9,9,10],[14,15,0,18],[28,22,19,17]];
        compare(&log, &moments, counts[mode as usize][seed as usize-1], mode == 2 && seed >= 3);
    }
}
#[test]
#[ignore = "four long input groups"]
fn vy1_sessions_1() { check_seed(1); }
#[test]
#[ignore = "four long input groups"]
fn vy1_sessions_2() { check_seed(2); }
#[test]
#[ignore = "four long input groups"]
fn vy1_sessions_3() { check_seed(3); }
#[test]
#[ignore = "four long input groups"]
fn vy1_sessions_4() { check_seed(4); }
#[test]
fn vy1_label_undo_redo() {
    let root = TempDir::new("label");
    let dir = root.join("w");
    takes(&dir);
    let mut run = begin(&dir, "a.takm");
    run.app.start_test_action_log(&run.ctx.clone(), root.join("log"));
    steps(&mut run, 3);
    let mut all = vec![moment(&mut run, "start", false)];
    assign(&mut run, 0, 0, 1);
    all.push(moment(&mut run, "label", false));
    undo(&mut run, false);
    all.push(moment(&mut run, "undo", false));
    undo(&mut run, true);
    all.push(moment(&mut run, "redo", false));
    let log = finish(&mut run);
    let mut rows: Vec<Value> = std::fs::read_to_string(&log).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(Recording::load(&log,None).unwrap().edits.values().next().map(Vec::len), Some(4));
    compare(&log,&all,3,false);
    assert_eq!(rows.last().unwrap()["kind"], "stop");
    let cut = root.join("cut");
    std::fs::write(&cut,rows[..rows.len()-1].iter().map(Value::to_string).collect::<Vec<_>>().join("\n")).unwrap();
    let partial = Recording::load(&cut,None).unwrap();
    assert_eq!(partial.warning,"녹화 끝이 잘렸어요. 남은 부분만 볼 수 있어요.");
    assert_eq!(partial.edits.values().next().unwrap().len(),4);
    let mut warned = Recording::load(&log, None).unwrap();
    warned.warning = "Other take changed".into();
    let mut show = Show::new(warned, [1600.,960.+102.], 1.);
    let ms = show.p.film.time_of(all[1].seq);
    show.to(ms);
    assert!(!show.p.app.views[0].selected.is_empty());
    assert_eq!(picture(&show.p.app,&show.ctx),all[1].state);
    let result = rows.iter_mut().find(|r| r["kind"] == "edit_result").unwrap();
    assert_eq!(result["details"]["marker_sha256"].as_str().unwrap().len(),64);
    result["details"]["marker_sha256"] = json!("bad");
    std::fs::write(&log, rows.iter().map(Value::to_string).collect::<Vec<_>>().join("\n")).unwrap();
    assert!(Recording::load(&log,None).unwrap().edits.is_empty());
    let write = |rows: &[Value]| {
        std::fs::write(&log, rows.iter().map(Value::to_string).collect::<Vec<_>>().join("\n")).unwrap();
        Recording::load(&log,None).unwrap()
    };
    rows.iter_mut().find(|r| r["kind"] == "edit_result").unwrap()["details"].as_object_mut().unwrap().remove("marker_sha256");
    assert!(!write(&rows).edits.is_empty());
    let version = std::mem::replace(&mut rows[0]["details"]["version"], json!("other"));
    assert!(write(&rows).edits.is_empty());
    rows[0]["details"]["version"] = version;
    rows.retain(|r| r["kind"] != "undo");
    let prefix = write(&rows);
    assert_eq!(prefix.edits.values().next().unwrap().len(),2);
    assert_eq!(prefix.timeline.first_edit,Some(prefix.timeline.dropped.unwrap().0));
    assert_eq!(prefix.warning," Missing recording rows. Marker edits not shown from the first gap.");
}

#[test]
fn z2_reopen() {
    for kind in ["save", "save_as", "save_then_edit", "save_then_undo", "unsaved_undo"] {
        let root = TempDir::new(kind);
        let dir = root.join("w");
        takes(&dir);
        let mut run = begin(&dir, "a.takm");
        let ctx = run.ctx.clone();
        if kind == "unsaved_undo" {
            assign(&mut run, 0, 0, 1);
        }
        run.app.start_test_action_log(&ctx, root.join("log"));
        steps(&mut run, 3);
        let mut moments = vec![moment(&mut run, "start", false)];
        if kind == "unsaved_undo" {
            undo(&mut run, false);
        } else {
            assign(&mut run, 0, 0, 1);
        }
        moments.push(moment(&mut run, "first", false));
        let saved = dir.join(if kind == "save_as" { "copy.takm" } else { "a.takm" });
        if kind == "save_as" {
            run.app
                .save_markers_to(&ctx, 0, Some(|_: &TakViewerApp, _: usize| Some(saved.clone())), false);
        } else if kind != "unsaved_undo" {
            run.app.save_markers(&ctx, 0, false, false);
        }
        for _ in 0..100 {
            steps(&mut run, 3);
            if !run.app.marker_saving(0) {
                break;
            }
        }
        assert!(!run.app.marker_saving(0));
        assert!(saved.is_file());
        if kind == "save_then_undo" {
            undo(&mut run, false);
        }
        if kind == "save_then_edit" {
            run.app.views[0].select(1, false);
            run.app.views[0].range = Some((5, 6));
            edit::watch::test_edit(&mut run.app, &ctx, "delete");
            steps(&mut run, 8);
        }
        moments.push(moment(&mut run, "end", false));
        let log = finish(&mut run);
        drop(run);
        let recording = Recording::load(&log, Some(saved.clone())).unwrap();
        let images = &recording.edits[&saved];
        println!("Z2 {kind} shown={} warning={}", images.len() - 1, recording.warning);
        assert_eq!(images.len(), if kind.starts_with("save_then") { 3 } else { 2 });
        assert!(recording.warning.is_empty() && recording.timeline.first_edit.is_none());
        for (image, m) in images.iter().zip(&moments) {
            let hash = crate::model::action_replay::marker_digest(
                image
                    .1
                    .take
                    .trajectories
                    .iter()
                    .map(|t| Some((t.name.as_str(), t.frames.iter().copied().zip(t.xyz.iter().copied())))),
            );
            assert_eq!(m.state.1[0], hash, "{kind}");
        }
        if kind == "save" {
            let mut take = tak_core::tak::read_take(&saved).unwrap();
            let name = saved.to_str().unwrap();
            let rows = &recording.timeline.rows;
            let (base, missing) = edit::watch::restore_start(&take, name, rows).unwrap();
            assert!(missing.is_empty());
            let mut extra = take.trajectories[0].clone();
            extra.uid = [77; 16];
            extra.name = "added later".into();
            take.trajectories.push(extra);
            let (without, missing) = edit::watch::restore_start(&take, name, rows).unwrap();
            assert!(missing.is_empty());
            assert_eq!(without.trajectories.len(), base.trajectories.len());
            let untouched = take
                .trajectories
                .iter_mut()
                .find(|t| {
                    !rows
                        .iter()
                        .flat_map(|(_, r)| edit::watch::changes(r))
                        .flat_map(|p| p["change"]["changes"].as_array().unwrap())
                        .any(|c| c["uid"] == tak_core::tak::uid_hex(&t.uid))
                })
                .unwrap();
            let old = std::mem::replace(&mut untouched.name, "renamed later".into());
            let (partial, missing) = edit::watch::restore_start(&take, name, rows).unwrap();
            assert_eq!(missing, [old]);
            assert_eq!(partial.trajectories.len() + 1, base.trajectories.len());
            // Edit an untouched track in a separate session and save over the file.
            let mut later = begin(&dir, "a.takm");
            let uid = take.trajectories.iter().find(|t| t.name == "renamed later").unwrap().uid;
            let data = later.app.views[0].data.as_ref().unwrap();
            let index = data.markers.iter().position(|m| m.uid == uid).unwrap();
            later.app.views[0].select(index, false);
            let ctx = later.ctx.clone();
            edit::watch::test_edit(&mut later.app, &ctx, "delete");
            steps(&mut later, 12);
            later.app.save_markers(&ctx, 0, false, false);
            for _ in 0..100 {
                steps(&mut later, 3);
                if !later.app.marker_saving(0) { break; }
            }
            drop(later);
            let after = Recording::load(&log, None).unwrap();
            assert!(after.warning.contains(&missing[0]), "{}", after.warning);
            let images = &after.edits[&saved];
            assert_eq!(images.len(), 2);
            for (_, image) in images {
                assert!(image.take.trajectories.iter().find(|t| t.uid == uid).unwrap().frames.is_empty());
            }
        }
    }
}

#[test]
fn vy1_two_files_and_save() {
    let root = TempDir::new("two");
    let dir = root.join("w");
    takes(&dir);
    let mut run = begin(&dir, "a.takm");
    let ctx = run.ctx.clone();
    let a = dir.join("a.takm");
    let b = dir.join("b.takm");
    run.app.open_side(&ctx, b.clone());
    steps(&mut run, 5);
    run.app.activate(0);
    run.app.start_test_action_log(&ctx, root.join("log"));
    steps(&mut run, 3);
    let mut points = vec![moment(&mut run, "start", false)];
    assign(&mut run, 0, 0, 1);
    points.push(moment(&mut run, "a", false));
    run.app.activate(1);
    assign(&mut run, 1, 0, 1);
    points.push(moment(&mut run, "b", false));
    let log = finish(&mut run);
    assert_eq!(Recording::load(&log, None).unwrap().edits.len(), 2);
    compare(&log, &points, 2, false);
    // Reopen both files after replacing the original markers of A.
    run.app.activate(0);
    run.app.save_markers(&ctx, 0, false, false);
    steps(&mut run, 10);
    let after = Recording::load(&log, None).unwrap();
    assert!(after.warning.is_empty());
    assert!(after.edits.contains_key(&a));
    assert!(after.edits.contains_key(&b));
    drop(run);
    compare(&log, &points, 2, false);
    // Damage B only. A must still play every recorded selection and edit in either direction.
    let mut rows: Vec<Value> = std::fs::read_to_string(&log).unwrap().lines()
        .map(|line| serde_json::from_str(line).unwrap()).collect();
    rows.iter_mut().rev().find(|r| r["kind"] == "edit_result").unwrap()["details"]["marker_sha256"] = json!("bad");
    std::fs::write(&log,rows.iter().map(Value::to_string).collect::<Vec<_>>().join("\n")).unwrap();
    let partial = Recording::load(&log,None).unwrap();
    assert_eq!(partial.warning," Unverified marker edits: b.takm");
    assert_eq!(partial.edits.len(),1);
    assert_eq!(partial.edits[&a].len(),2);
    let mut show = Show::new(partial,[1600.,960.+102.],1.);
    for i in [2,0,1,2] {
        let m = &points[i];
        show.to(show.p.film.time_of(m.seq));
        let seen = picture(&show.p.app,&show.ctx);
        assert_eq!(seen.0,m.state.0);
        assert_eq!(seen.1[0],m.state.1[0]);
    }
}

fn rss() -> u64 { std::fs::read_to_string("/proc/self/status").ok().and_then(|s| s.lines().find(|l| l.starts_with("VmRSS"))?.split_whitespace().nth(1)?.parse().ok()).unwrap_or(0) / 1024 }

/// Two hours of recorded playback with camera turns, 60 draws a second.
#[test]
#[ignore = "two hour synthetic recording"]
fn vy1_long() {
    use std::io::Write;
    let root = TempDir::new("vy1"); let dir = root.join("w"); takes(&dir);
    let mut run = begin(&dir, "a.takm");
    run.app.start_test_action_log(&run.ctx.clone(), root.join("log")); steps(&mut run, 3);
    let log = finish(&mut run); drop(run);
    let text = std::fs::read_to_string(&log).unwrap();
    let first = text.lines().next().unwrap();
    for minutes in [10u64, 120] {
        let p = root.join(format!("long{minutes}.jsonl"));
        let mut f = std::io::BufWriter::new(std::fs::File::create(&p).unwrap());
        writeln!(f, "{first}").unwrap();
        let mut seq = 2u64; let mut frame = 0u64; let total = minutes * 3600;
        while frame < total {
            let n = 15.min(total - frame);
            let row = |what: &str, fields: &[&str], s: Vec<Value>, seq: u64| serde_json::json!({"kind":"path","seq":seq,"elapsed_ms":frame*1000/60,"text":"[mouse]","local_time":"2026-12-27T15:00:00.000+09:00","window":1,
                "source":{"actor":"user","by":"mouse","via":"scene","shortcut":null,"cause":null},"details":{"gesture":1,"view":1,"what":what,"fields":fields,"samples":s}});
            writeln!(f, "{}", row("playback", &["seq","ms","frame"], (0..n).map(|i| serde_json::json!([seq+3*i, (frame+i)*1000/60, (frame+i)%12])).collect(), seq)).unwrap();
            writeln!(f, "{}", row("camera", &["seq","ms","yaw"], (0..n).map(|i| serde_json::json!([seq+3*i+1, (frame+i)*1000/60, (frame+i) as f64*0.01])).collect(), seq+1)).unwrap();
            writeln!(f, "{}", row("pointer", &["seq","ms","x","y","shape","buttons"], (0..n).map(|i| json!([seq+3*i+2,(frame+i)*1000/60,(frame+i)%900,200,0,1])).collect(),seq+2)).unwrap();
            seq += 3*n; frame += n;
        }
        drop(f);
        let size = p.metadata().unwrap().len() / 1_000_000;
        let (m0, t0) = (rss(), Instant::now());
        let r = Recording::load(&p, None).unwrap();
        let elapsed = t0.elapsed();
        let extra = rss().saturating_sub(m0);
        assert_eq!(r.timeline.count() as u64, 1 + total * 3);
        assert!(extra < 300, "{extra} MiB");
        assert!(elapsed < Duration::from_secs(3), "{elapsed:?}");
        say(format!("LONG {minutes} min: log {size} MB, {} rows, read {:.1} s, memory {} → {} MB", r.timeline.count(), t0.elapsed().as_secs_f32(), m0, rss()));
        assert_eq!(r.timeline.pointer_at(1000).buttons, 1);
        let mut show = Show::new(r, [1600., 960. + 102.], 1.);
        show.to(0);
        let mut rng = Rng(5);
        let end = show.p.film.duration as usize;
        let mut worst = (Duration::ZERO, Duration::ZERO);
        for _ in 0..200 { show.p.at = rng.next(end) as f64; let t = Instant::now(); show.draw(1. / 60.); worst.0 = worst.0.max(t.elapsed()); let t = Instant::now(); show.p.film.seek(rng.next(end) as u64); worst.1 = worst.1.max(t.elapsed()); }
        show.p.playing = true; assert!(show.p.studio.set_speed(0,4.)); let mut play = Duration::ZERO;
        for _ in 0..600 { let t = Instant::now(); show.p.at=show.p.studio.advance(show.p.at,1000./60.,1.); show.draw(1. / 60.); play = play.max(t.elapsed()); }
        let t = Instant::now(); drop(show);
        say(format!("LONG {minutes} min: worst jump draw {:?}, worst jump fold {:?}, worst 4x draw {play:?}, close {:?}", worst.0, worst.1, t.elapsed()));
    }
}
