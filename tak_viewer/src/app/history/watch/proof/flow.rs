//! Release review, part B. What a person sees after recording into the TAKM itself.
use super::*;
use crate::model::action_source::{By, Via};
use super::final_store::wait;
use crate::app::tests::action_paired::Rng;

/// Every way in, and the words on the screen.
#[test]
fn flow_one_save() {
    let root = TempDir::new("one_save"); let dir = root.join("w"); takes(&dir);
    let mut run = begin(&dir,"a.takm");
    let ctx = run.ctx.clone();
    run.app.toggle_action_log(&ctx);
    steps(&mut run,4);
    assign(&mut run,0,0,1);
    let file = find(&mut run,"File").unwrap();
    click(&mut run,file);
    let save = find(&mut run, if cfg!(target_os="macos") {"Save (Cmd+S)"} else {"Save (Ctrl+S)"}).unwrap();
    click(&mut run,save);
    assert!(!run.app.views[0].marker_dirty());
    tap(&mut run, egui::Key::S, 1);
    let path = finish(&mut run);
    let mut output = Vec::new();
    assert_eq!(crate::command::read_actions::run_to(&[path.display().to_string(),"--counts".into()], &mut output),0);
    println!("SAVE COUNTS\n{}END COUNTS", String::from_utf8_lossy(&output));
    let mut recording = Recording::load(&path,None).unwrap();
    for (_,row) in &recording.timeline.rows {
        if !matches!(row["kind"].as_str(),Some("path"|"state"|"start")) {
            println!("ROW {} {} {} {}",row["seq"],row["kind"],row["source"],row["text"]);
        }
    }
    println!("REOPEN {:?}",recording.warning);
    assert!(recording.warning.is_empty());
    // Windows can give the saved view a new ID. Exercise the real checksums and save context.
    let timeline = &mut recording.timeline;
    let end = timeline.rows.last().unwrap().0 + 1;
    timeline.rows.push((end,json!({"kind":"state","details":{"full":true,"views":[]}})));
    timeline.rows.push((end+1,json!({"kind":"state","details":{"full":true,
        "views":[{"file":{"path":"this file","file_id":99999}}]}})));
    assert!(edit::watch::uncertain_reopen("this file",&timeline.rows).is_some());
    timeline.first_edit = Some(0);
    restore::pictures(timeline,&recording.files,&Default::default(),&mut recording.warning);
    assert!(recording.warning.is_empty(),"{}",recording.warning);
    let mut counts=Vec::new();
    crate::command::read_actions::run_to(&[path.display().to_string(),"--counts".into(),"--json".into()],&mut counts);
    let rows:Value=serde_json::from_slice(&counts).unwrap();
    let saves=rows["items"].as_array().unwrap().iter().filter(|r|r["function"].as_str().unwrap().starts_with("Save"));
    for key in ["mouse","shortcut"] { assert_eq!(saves.clone().map(|r|r[key].as_u64().unwrap()).sum::<u64>(),1); }
}

#[test]
fn flow_count_inputs() {
    use egui::Key;
    let root = TempDir::new("inputs");
    let mut failed = Vec::new();
    let keys = [(Key::Z,1),(Key::Y,1),(Key::Z,3),(Key::Z,5),(Key::C,0),(Key::C,2),
        (Key::X,0),(Key::X,2),(Key::X,5),(Key::D,2),(Key::Delete,0),(Key::F,2),(Key::M,0),(Key::L,0)];
    for (i,(key,m)) in keys.into_iter().chain([(Key::S,0);3]).enumerate() {
        let dir=root.join(i.to_string());
        takes(&dir);
        let mut run=begin(&dir,"a.takm");
        let ctx=run.ctx.clone();
        run.app.views[0].select(0,false);
        run.app.views[0].range=Some((1,8));
        steps(&mut run,3);
        run.app.start_test_action_log(&ctx,dir.join("log"));
        let (label,route) = if i<keys.len() {
            if key==Key::F {
                let centre=run.app.views[0].scene_rect.center();
                run.frame(vec![egui::Event::PointerMoved(centre)],mods(0),1./60.);
            }
            tap(&mut run,key,m);
            (format!("{key:?}/{m}"),"shortcut")
        } else {
            let (menu,item)=[("File","Save As…"),("View","Fit View (Shift+F)"),("File","Export to C3D…")][i-keys.len()];
            ctx.data_mut(|d|d.insert_temp(egui::Id::new("test_save_as_choice"),dir.join("copy.takm")));
            let at=find(&mut run,menu).unwrap(); click(&mut run,at);
            let at=find(&mut run,item).unwrap(); click(&mut run,at);
            (item.to_string(),"mouse")
        };
        let log=finish(&mut run);
        let mut out=Vec::new();
        assert_eq!(crate::command::read_actions::run_to(&[log.display().to_string(),"--counts".into(),"--json".into()],&mut out),0);
        let rows:Value=serde_json::from_slice(&out).unwrap();
        let rows=rows["items"].as_array().unwrap();
        let count=rows.iter().map(|r|r[route].as_u64().unwrap()).sum::<u64>();
        println!("INPUT {label} {route} {count} {:?}",rows.iter().filter(|r|r[route]!=0).map(|r|&r["function"]).collect::<Vec<_>>());
        if count!=1 {failed.push(label);}
    }
    assert!(failed.is_empty(),"{failed:?}");
}

#[test]
#[ignore = "synthetic late worker guard"]
fn late_workers_flow() {
    flow_words();
}

#[test]
fn flow_words() {
    let root = TempDir::new("flow"); let dir = root.join("w"); takes(&dir);
    // nothing open
    let ctx = egui::Context::default();
    let app = TakViewerApp::build(&ctx, None, vec![], None, None);
    let mut run = Run { ctx: ctx.clone(), app, t: 10. };
    steps(&mut run, 3);
    run.app.toggle_action_log(&ctx);
    println!("FLOW start with nothing open: {:?}, on {}", run.app.action_log.note.as_ref().map(|n| &n.0), run.app.action_log.on());
    let look = |run: &mut Run, what: &str| {
        let c = run.ctx.clone();
        run.app.action_log.recordings.list.root = Some(root.join("logs"));
        run.app.action_log.recordings.open(&c);
        assert!(wait(run, what, |a| a.action_log.recordings.list.logs.is_some() && (a.view().path().is_none() || a.active_rows().is_some())));
        run.frame(vec![], mods(0), 1. / 60.);
        let words = texts(&run.frame(vec![], mods(0), 1. / 60.));
        let shown: Vec<_> = words.iter().filter(|w| ["Watch a rec", "Choose", "recordings", "Recording ", "여기에 녹화", " · "].iter().any(|k| w.contains(k))).cloned().collect();
        println!("FLOW list, {what}: {shown:?}");
        shown
    };
    let empty = look(&mut run, "nothing open");
    // two recordings in one take
    let mut run = begin(&dir, "a.takm");
    let c = run.ctx.clone();
    for _ in 0..2 {
        run.app.toggle_action_log(&c); steps(&mut run, 4);
        run.app.toggle_action_log(&c);
        assert!(wait(&mut run, "stop", |a| {
            let list = &a.action_log.recordings;
            list.saved.is_some() && list.settling.is_none() && a.newest_recording().is_some()
        }));
        let words = texts(&run.frame(vec![], mods(0), 1. / 60.));
        println!("FLOW after stop: note {:?}, Watch button {}", run.app.action_log.note.as_ref().map(|n| &n.0), words.iter().any(|w| w == "Watch"));
        assert!(words.iter().any(|w|w == "Watch"));
        run.app.action_log.recordings.saved = None;
    }
    let two = look(&mut run, "a.takm with two recordings");
    drop(run);
    // the original .tak of a recorded take is open
    std::fs::write(dir.join("walk.tak"), tak_core::sample_tak::sample_tak_for_label_walk()).unwrap();
    let mut run = begin(&dir, "walk.tak");
    let c = run.ctx.clone();
    run.app.toggle_action_log(&c);
    assert!(wait(&mut run, "convert", |a| a.action_log.on()));
    println!("FLOW start on a .tak: on {}, open file {:?}, notes {:?} {:?}", run.app.action_log.on(), run.app.view().path().and_then(Path::file_name), run.app.action_log.note, run.app.takm_note);
    steps(&mut run, 3); finish(&mut run); drop(run);
    let mut run = begin(&dir, "walk.tak");
    let tak = look(&mut run, "walk.tak open, recording in walk.takm");
    assert!(empty.iter().any(|w|w.contains("여기에 녹화")));
    assert!(two.iter().any(|w|w.contains("Recording 2")));
    assert!(tak.iter().any(|w|w.contains("Recording 1")));
}

fn key(k: egui::Key, down: bool, m: u8) -> egui::Event {
    egui::Event::Key { key: k, physical_key: Some(k), pressed: down, repeat: false, modifiers: mods(m) }
}
fn tap(run: &mut Run, k: egui::Key, m: u8) {
    run.frame(vec![key(k, true, m)], mods(m), 1. / 60.);
    run.frame(vec![key(k, false, m)], mods(m), 1. / 60.);
    steps(run, 3);
}
fn click(run: &mut Run, at: Pos2) {
    for down in [true, false] {
        run.frame(vec![egui::Event::PointerMoved(at), egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: down, modifiers: mods(0) }], mods(0), 1. / 60.);
    }
    for _ in 0..25 { run.frame(vec![], mods(0), 1. / 60.); }
    steps(run, 2);
}
/// Where a text stands on the screen now.
fn find(run: &mut Run, text: &str) -> Option<Pos2> {
    fn walk(s: &egui::Shape, text: &str, out: &mut Vec<Pos2>) {
        match s {
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, text, out)),
            egui::Shape::Text(t) if t.galley.text() == text => out.push(t.visual_bounding_rect().center()),
            _ => {}
        }
    }
    let out = run.frame(vec![], mods(0), 1. / 60.);
    let mut found = vec![];
    for s in &out.shapes { walk(&s.shape, text, &mut found); }
    found.first().copied()
}
fn texts(out: &egui::FullOutput) -> Vec<String> {
    fn walk(s: &egui::Shape, out: &mut Vec<String>) {
        match s {
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
            egui::Shape::Text(t) => out.push(t.galley.text().to_owned()),
            _ => {}
        }
    }
    let mut v = vec![];
    for s in &out.shapes { walk(&s.shape, &mut v); }
    v
}
fn list(s: &Studio) -> Vec<(u64, String)> {
    s.actions().iter().map(|a| (a.seq, format!("{:?} | {} | {}", a.who, a.keys, a.caption))).collect()
}
/// Raw rows of the same session through both readers.
fn both(path: &Path, log: &Path) -> (Recording, Recording) {
    let raw = std::fs::read(log).unwrap();
    let old = Recording::load(log, None).unwrap();
    action_log_writer::embed_test_session(path, &raw);
    let counts = |file: &Path| {
        let mut out = vec![];
        assert_eq!(crate::command::read_actions::run_to(
            &[file.display().to_string(), "--counts".into(), "--json".into()], &mut out),0);
        String::from_utf8(out).unwrap()
    };
    assert_eq!(counts(log),counts(path));
    (old, Recording::load(path, None).unwrap())
}

fn note(show: &mut Show) {
    let _ = egui::Context::default().run(egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1400., 910.))), ..Default::default() }, |c| show.p.edit_frame(c, None, 0.));
}

/// Clicks and keys of an ordinary session. The caption must say what was done.
#[test]
fn flow_captions() {
    let root = TempDir::new("flow"); let dir = root.join("w"); takes(&dir);
    let mut run = begin(&dir, "a.takm");
    let ctx = run.ctx.clone();
    run.app.start_test_action_log(&ctx, root.join("log"));
    steps(&mut run, 3);
    for (menu, item) in [("View", "Float Graph"), ("View", "Reset Layout"), ("Help", "Controls")] {
        let at = find(&mut run, menu).unwrap(); click(&mut run, at);
        match find(&mut run, item) { Some(p) => click(&mut run, p), None => println!("FLOW no item {item}") }
        tap(&mut run, egui::Key::Escape, 0);
    }
    for name in ["Graph", "Anatomy", "Comments"] {
        if let Some(p) = find(&mut run, name) { click(&mut run, p); }
    }
    for (k, m) in [(egui::Key::Space, 0), (egui::Key::Space, 0), (egui::Key::ArrowRight, 0), (egui::Key::G, 0), (egui::Key::F, 2), (egui::Key::V, 0), (egui::Key::B, 0), (egui::Key::A, 1), (egui::Key::T, 1)] { tap(&mut run, k, m); }
    run.app.log_action_from(ActionSource::user(By::Keyboard, Some(Via::Panel)), "search", "Committed marker search", || json!({"query":"LASI"}));
    run.app.with_source(ActionSource::agent(), |a| { a.action_request("agent", "Requested window command", || json!({"command":"undo"})); });
    run.app.with_source(ActionSource::agent(), |a| { a.action_request("agent", "Requested window command", || json!({"command":"save"})); });
    steps(&mut run, 3);
    let log = finish(&mut run); drop(run);
    let (old, new) = both(&dir.join("a.takm"), &log);
    let (a, b) = (list(&old.studio), list(&new.studio));
    let mut bad = 0;
    for ((s, x), (_, y)) in a.iter().zip(&b) {
        let same = x == y; bad += usize::from(!same);
        println!("FLOW {s:4} {} {x}   ->   {y}", if same { "same" } else { "LOST" });
    }
    println!("FLOW {bad} of {} captions lost their words in the TAKM", a.len());
    let mut counts = Vec::new();
    for log in [&log, &dir.join("a.takm")] {
        for flags in [vec!["--counts"], vec![]] {
            let mut out = vec![];
            let count = !flags.is_empty();
            assert_eq!(crate::command::read_actions::run_to(&std::iter::once(log.to_string_lossy().into_owned()).chain(flags.into_iter().map(String::from)).collect::<Vec<_>>(), &mut out),0);
            if count { counts.push(out.clone()); }
            println!("FLOW read-actions {}\n{}", log.extension().unwrap().to_string_lossy(), String::from_utf8_lossy(&out));
        }
    }
    assert_eq!(counts[0], counts[1]);
    assert_eq!(a.len(), b.len());
    assert_eq!(bad, 0);
}

/// Random real input. Every caption, source, target and pick through both readers.
#[test]
fn flow_captions_random() {
    let (mut all, mut lost, mut who, mut target) = (0, 0, 0, 0);
    let mut kinds: BTreeMap<String, (String, usize)> = BTreeMap::new();
    for seed in 1..=4 {
        let root = TempDir::new("flow"); let dir = root.join("w");
        let (log, _) = session(seed, 0, 60, &dir);
        let path = dir.join("a.takm");
        let raw = std::fs::read_to_string(&log).unwrap();
        let (body, last) = raw.trim_end().rsplit_once('\n').unwrap();
        let mut stop: Value = serde_json::from_str(last).unwrap();
        assert_eq!(stop["kind"], "stop");
        let seq = stop["seq"].as_u64().unwrap();
        let ms = stop["elapsed_ms"].as_u64().unwrap();
        let edit = json!({"kind":"edit_request","seq":seq,"elapsed_ms":ms,"text":"Smooth All Tracks [mouse]",
            "source":{"actor":"user","by":"mouse","via":"button"},
            "details":{"context":{"file":path},"request":{"method":"smooth","scope":{"markers":["X".repeat(150000)]}}}});
        stop["seq"] = json!(seq+1);
        stop["details"]["line_count"] = json!(body.lines().count()+2);
        std::fs::write(&log,format!("{body}\n{edit}\n{stop}\n")).unwrap();
        let (old, new) = both(&path, &log);
        let raw = tak_core::takm::actions::read(&path,new.id.as_ref().unwrap()).unwrap();
        assert!(String::from_utf8_lossy(&raw).matches("marker_part").count() >= 3);
        assert_eq!(new.studio.actions().iter().filter(|a|a.seq==seq).count(),1);
        let render = |file:&Path, flags:&str| {
            let mut out = Vec::new();
            let mut args = vec![file.display().to_string()];
            args.extend(flags.split_whitespace().map(str::to_owned));
            assert_eq!(crate::command::read_actions::run_to(&args,&mut out),0);
            String::from_utf8(out).unwrap()
        };
        for flags in ["", "--counts", "--all", "--json", "--all --json"] {
            let a = render(&log, flags);
            let b = render(&path, flags);
            assert!(!b.contains("marker_part"));
            if flags.contains("--json") {
                let edits = |text:&str| serde_json::from_str::<Value>(text).unwrap()["items"].as_array().unwrap()
                    .iter().filter(|r| r["seq"] == seq).cloned().collect::<Vec<_>>();
                let mut expected = edits(&a);
                assert_eq!(expected.len(),1);
                expected[0]["details"]["context"]["file"] = json!("this file");
                assert_eq!(edits(&b),expected);
            } else if flags=="--counts" { assert_eq!(a,b); }
            else { assert_eq!(a.lines().count(), b.lines().count()); }
        }
        let flags = format!("--at {ms} --json");
        let at = |file:&Path| serde_json::from_str::<Value>(&render(file,&flags)).unwrap();
        let (a,b) = (at(&log),at(&path));
        assert_eq!(a["known"],b["known"]);
        assert_eq!(a["state"]["active_view"],b["state"]["active_view"]);
        assert_eq!(old.studio.actions().len(), new.studio.actions().len());
        for (a, b) in old.studio.actions().iter().zip(new.studio.actions()) {
            all += 1;
            who += usize::from(a.who != b.who || a.keys != b.keys);
            target += usize::from(a.target != b.target);
            // Names of another take stay out of this file.
            if a.caption != b.caption && !(b.caption == "Picked a marker" && a.caption.starts_with("Picked ")) { lost += 1; kinds.entry(format!("{} -> {}", a.caption, b.caption)).or_insert((format!("{:?} {}", a.who, a.keys), 0)).1 += 1; }
        }
    }
    for (k, (w, n)) in &kinds { println!("FLOW {n:3}x {w} : {k}"); }
    println!("FLOW random: {lost} of {all} captions differ, {who} sources, {target} targets");
    assert_eq!((lost, who, target), (0, 0, 0));
}

/// The replayed window must look like the recorded one, or say what is missing.
#[test]
fn flow_embedded_screen() {
    let mut failures = vec![];
    for embedded in [false, true] {
        let root = TempDir::new("flow"); let dir = root.join("w"); takes(&dir);
        let mut run = begin(&dir, "d.takm");
        let ctx = run.ctx.clone();
        run.app.set_graph_float(false);
        run.app.show_pane(Pane::Graph);
        steps(&mut run, 5);
        if embedded { run.app.toggle_action_log(&ctx); } else { run.app.start_test_action_log(&ctx, root.join("log")); }
        steps(&mut run, 3);
        run.app.show_pane(Pane::EditTools);
        run.app.show_pane(Pane::Markersets);
        run.app.settings.scene.anatomy_display.xray = true;
        run.app.settings.scene.anatomy_display.stretch = true;
        run.app.settings.scene.anatomy_display.hidden = std::sync::Arc::new([1,3,7].into_iter().collect());
        run.app.comment_sort.key = comment_list::SortKey::Frames;
        run.app.comment_sort.desc = true;
        run.app.settings.scene.sticks = false; run.app.settings.scene.names = true; run.app.settings.scene.grid = false; run.app.settings.scene.plates = false;
        run.app.settings.scene.plate_light = true;
        run.app.settings.scene.force_arrow = false;
        run.app.settings.scene.plate_numbers = false;
        run.app.settings.scene.arrow_size = Some(0.25);
        run.app.settings.scene.minimum_force = Some(27.0);
        let d = run.app.views[0].data.clone().unwrap();
        let mut layout = crate::model::graph_cells::Layout::channels();
        layout.fill_grid(&d, 0);
        layout.add(crate::model::graph_cells::Cell::Cop { device: None, view: crate::model::graph_cells::CopView::Floor }).unwrap();
        run.app.views[0].graph.layout = Some(layout);
        { let f = run.app.views[0].filters.clone(); let mut f = f.lock().unwrap(); f.devices.entry(0).or_default().settings =
            crate::model::device_filter::Settings { enabled: true, show_raw: false, steps: vec![tak_core::signal::Step::Demean, tak_core::signal::Step::Rectify] }; }
        for _ in 0..20 { std::thread::sleep(Duration::from_millis(5)); steps(&mut run, 1); }
        let proof = std::env::args_os().map(PathBuf::from).find(|p| p.ends_with("proof"));
        let which = if embedded { "TAKM" } else { "old log" };
        // The painter starts without the letters that the window already sent, so draw the same window with a fresh zoom.
        let shot = |ctx: &egui::Context, size: [usize; 2], name: &str, draw: &mut dyn FnMut(&egui::Context)| {
            let Some(dir) = &proof else { return };
            std::fs::create_dir_all(dir).unwrap();
            let mut tex = soft_render::Textures::default();
            ctx.set_pixels_per_point(1.001);
            let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(size[0] as f32, size[1] as f32));
            for i in 0..3 {
                let out = ctx.run(egui::RawInput { screen_rect: Some(screen), focused: true, ..Default::default() }, |c| draw(c));
                tex.set(&out.textures_delta);
                if i == 2 { let ppp = out.pixels_per_point; save(&dir.join(format!("{which} {name}.png")), &soft_render::paint(&ctx.tessellate(out.shapes, ppp), &tex, size, ppp, headless::CLEAR)); }
            }
        };
        let want = (stamp(&run.app)[4].clone(), run.app.settings.scene.clone(), run.app.views[0].graph.layout.clone());
        let filter = |app: &TakViewerApp| app.views[0].filters.lock().unwrap().devices.get(&0).is_some_and(|d| d.settings.enabled);
        let on = filter(&run.app);
        let log = finish(&mut run);
        shot(&ctx, [1600, 960], "recorded", &mut |c| run.app.frame(c));
        let r = Recording::load(&log, None).unwrap();
        let end = r.timeline.duration;
        let mut show = Show::new(r, [1600., 960. + 102.], 1.);
        show.to(end);
        let c = show.ctx.clone();
        shot(&c, [1600, 1062], "replayed", &mut |c| show.p.draw(c));
        note(&mut show);
        let app = &show.p.app;
        assert_eq!(app.settings.scene.anatomy_display, want.1.anatomy_display);
        assert!(app.settings.scene.plate_light);
        assert!(!app.settings.scene.force_arrow && !app.settings.scene.plate_numbers);
        assert_eq!(app.settings.scene.arrow_size, Some(0.25));
        assert_eq!(app.settings.scene.minimum_force, Some(27.0));
        assert!(app.views[0].graph.layout.as_ref().unwrap().cells.iter().flatten().any(|cell| cell.is_floor()));
        assert_eq!(app.comment_sort.key, comment_list::SortKey::Frames);
        assert!(app.comment_sort.desc);
        let got = (stamp(app)[4].clone(), app.settings.scene.clone(), app.views[0].graph.layout.clone());
        let s = |x: &crate::app::SceneOptions| format!("sticks {} names {} grid {} plates {}", x.sticks, x.names, x.grid, x.plates);
        println!("FLOW {which}: notice {:?}", show.p.editor.notice);
        println!("FLOW {which}: panels\n  recorded {}\n  replayed {}", want.0, got.0);
        println!("FLOW {which}: 3D recorded {} / replayed {}", s(&want.1), s(&got.1));
        println!("FLOW {which}: graph cells same {}", want.2 == got.2);
        println!("FLOW {which}: filter recorded {on} replayed {}", filter(app));
        for (name, ok) in [("panels", want.0 == got.0), ("3D options", s(&want.1) == s(&got.1)), ("graph cells", want.2 == got.2), ("filter", on == filter(app))] {
            if !ok { failures.push(format!("{which} {name}")); }
        }
    }
    println!("FLOW wrong: {failures:?}");
    assert!(failures.is_empty());
}

/// A second take beside the recorded one.
#[test]
fn flow_second_take() {
    let root = TempDir::new("flow"); let dir = root.join("w"); takes(&dir);
    let mut run = begin(&dir, "a.takm");
    let ctx = run.ctx.clone();
    run.app.open_side(&ctx, dir.join("b.takm")); run.settle(mods(0)); steps(&mut run, 4);
    run.app.activate(0);
    run.app.toggle_action_log(&ctx);
    steps(&mut run, 4);
    let mut grid = crate::model::graph_cells::Layout::default();
    grid.cells = vec![Some(crate::model::graph_cells::Cell::Channel {
        device:"private_device".into(),channel:"private_channel".into()
    })];
    run.app.views[1].graph.layout = Some(grid);
    steps(&mut run, 4);
    run.app.toggle_action_log(&ctx);
    let log = finish(&mut run);
    let r = Recording::load(&log, None).unwrap();
    assert!(!r.timeline.rows.iter().any(|(_,row)|row.to_string().contains("private_")));
    let mut show = Show::new(r, [1600., 1062.], 1.);
    show.to(show.p.film.duration);
    note(&mut show);
    println!("FLOW recorded files {:?}", run.app.views.iter().map(|v| v.data.is_some()).collect::<Vec<_>>());
    println!("FLOW replayed files {:?}", show.p.app.views.iter().map(|v| v.data.is_some()).collect::<Vec<_>>());
    println!("FLOW notice {:?}", show.p.editor.notice);
    assert!(show.p.editor.notice.contains("다른 촬영 파일의 그래프"), "{}", show.p.editor.notice);
    let shown = show.p.app.views[1].data.is_some();
    assert!(shown || show.p.editor.notice.contains("other file 1"), "the other take is an empty view, and nothing says so");
}

#[test]
fn flow_click_picks() {
    let root = TempDir::new("click_picks");
    let path = root.join("picks.takm");
    tak_core::takm::write(&mut std::fs::File::create(&path).unwrap(),
        &tak_core::sample_tak::sample_tak_for_label_assignments(), "synthetic.tak", "").unwrap();
    let mut run = begin(&root,"picks.takm");
    run.app.show_pane(Pane::Labeling);
    run.app.settings.scene.names = false;
    steps(&mut run,6);
    run.app.start_test_action_log(&run.ctx.clone(),root.join("log"));
    let mut expected = vec![];
    for list in [false,true,false,true] {
        let v = &run.app.views[0];
        let data = v.data.clone().unwrap();
        let pos = if list {
            find(&mut run,"A").expect("marker row")
        } else {
            v.cam.view(v.scene_rect).project(data.markers[1].position(v.pb.frame).unwrap()).unwrap().0
        };
        click(&mut run,pos);
        let picked = run.app.views[0].ordered_selection();
        assert_eq!(picked, if list { vec![0] } else { vec![1] });
        expected.push(format!("Picked {}",data.markers[picked[0]].name));
    }
    let log = finish(&mut run);
    let (old,new) = both(&path,&log);
    for r in [old,new] {
        for (_,row) in r.timeline.rows.iter().filter(|(_,r)|r["kind"]=="selection") {
            let part = &row["details"]["data"]["parts"][0]["data"];
            let after = &part.get("data").unwrap_or(part)["change"]["after"];
            assert_eq!(after["indices"].as_array().unwrap().len(),1);
            assert!(after["markers"][0].is_string());
        }
        let got:Vec<_> = r.studio.actions().iter().filter(|a|a.caption.starts_with("Picked "))
            .map(|a|a.caption.clone()).collect();
        assert_eq!(got,expected);
    }
}

/// The person picks a marker, stops, then labels it otherwise and saves. The next day the caption.
#[test]
fn flow_pick_name_after_later_edit() {
    let root = TempDir::new("flow"); let dir = root.join("w"); takes(&dir);
    let mut run = begin(&dir, "a.takm");
    let ctx = run.ctx.clone();
    run.app.toggle_action_log(&ctx);
    steps(&mut run, 3);
    run.app.views[0].select(0, false);
    run.app.remember_view_source(0, "selection", ActionSource::user(By::Mouse, Some(Via::Scene)));
    steps(&mut run, 4);
    let names = |run: &Run| run.app.views[0].data.as_ref().unwrap().markers.iter().map(|m| m.name.clone()).collect::<Vec<_>>();
    let then = names(&run);
    run.app.toggle_action_log(&ctx);
    let log = finish(&mut run); drop(run);
    let before = list(&Recording::load(&log, None).unwrap().studio);
    let mut run = begin(&dir, "a.takm");
    let ctx = run.ctx.clone();
    assign(&mut run, 0, 0, 1);
    let now = names(&run);
    run.app.save_markers(&ctx, 0, false, false);
    for _ in 0..200 { steps(&mut run, 3); if !run.app.marker_saving(0) { break; } }
    assert!(!run.app.views[0].marker_dirty());
    drop(run);
    let r = Recording::load(&log, None).unwrap();
    let after = list(&r.studio);
    println!("FLOW markers then {then:?}\nFLOW markers now {now:?}\nFLOW captions same day {before:?}\nFLOW captions next day {after:?}\nFLOW warning {:?}", r.warning);
    let right = format!("Picked {}", then[0]);
    assert!(before.iter().any(|(_, c)| c.ends_with(&right)));
    assert!(!after.iter().any(|(_, c)| c.contains("Picked") && !c.ends_with(&right)), "a name that was not on the screen");
}

/// The user's own recording of v0.129.0, stored in a take of the same length of marker list.
#[test]
#[ignore = "put user_actions.jsonl into tests/flow_user.jsonl and pass a TAKM copy"]
fn flow_user_recording() {
    let args = || std::env::args_os().map(PathBuf::from);
    let raw = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/flow_user.jsonl")).unwrap();
    let root = TempDir::new("flow"); let take = root.join("take.takm");
    std::fs::copy(args().find(|p| tak_core::takm::is_takm_path(p)).unwrap(), &take).unwrap();
    let first: Value = serde_json::from_str(raw.lines().next().unwrap()).unwrap();
    let was = first["details"]["state"]["views"][0]["file"]["path"].as_str().unwrap().to_owned();
    fn rename(v: &mut Value, was: &str, now: &str) {
        match v {
            Value::String(s) if s == was => *s = now.to_owned(),
            Value::Array(a) => a.iter_mut().for_each(|v| rename(v, was, now)),
            Value::Object(o) => o.values_mut().for_each(|v| rename(v, was, now)),
            _ => {}
        }
    }
    let text: String = raw.lines().map(|l| { let mut v: Value = serde_json::from_str(l).unwrap(); rename(&mut v, &was, take.to_str().unwrap()); format!("{v}\n") }).collect();
    let log = root.join("actions.jsonl"); std::fs::write(&log, text).unwrap();
    let (old, new) = both(&take, &log);
    let mut opposite = 0;
    for (a, b) in old.studio.actions().iter().zip(new.studio.actions()) {
        let state = |s: &str| s.starts_with("Picked");
        opposite += usize::from(a.caption != b.caption && state(&a.caption) != state(&b.caption));
        println!("FLOW user {:5.0} ms  {}  ->  {}", a.start, a.caption, b.caption);
    }
    println!("FLOW user: {opposite} captions say the opposite, old log estimated arrow {}", old.timeline.pointer_at(3000).estimated);
    let mut show = Show::new(Recording::load(&log, None).unwrap(), [1920., 1017. + 102.], 1.);
    show.to(3600); note(&mut show);
    let early = show.p.editor.notice.clone();
    show.p.studio.cut(4000.); note(&mut show);
    println!("FLOW old log notice before {early:?}, after the first cut {:?}", show.p.editor.notice);
    assert!(!early.contains(NOT_KEPT) && show.p.editor.notice.contains(NOT_KEPT));
    assert_eq!(opposite, 0);
}

/// Sources and signs the present tests leave open: typed text, unknown, estimated arrow, agent sign.
#[test]
fn flow_signs() {
    use crate::model::action_studio::Who;
    let root = TempDir::new("flow");
    let start = json!({"kind":"start","seq":1,"elapsed_ms":0,"details":{"format":2,"state":{"inner":[0.,0.,1200.,760.],"views":[],"active_view":1}}});
    let src = [json!({"actor":"user","by":"keyboard","via":"text_field"}), json!({"actor":"unknown","by":"unknown"}), json!({"actor":"agent","by":"command"}), json!({"actor":"user","by":"mouse"})];
    let mut rows = vec![start];
    for (i, s) in src.iter().enumerate() { rows.push(json!({"kind":"search","seq":i+2,"elapsed_ms":1000+i*3000,"text":"same words","source":s,"details":{}})); }
    rows.push(json!({"kind":"stop","seq":6,"elapsed_ms":14000,"details":{}}));
    let p = root.join("actions.jsonl"); std::fs::write(&p, rows.iter().map(Value::to_string).collect::<Vec<_>>().join("\n")).unwrap();
    let r = Recording::load(&p, None).unwrap();
    let who: Vec<_> = r.studio.actions().iter().map(|a| (a.who, a.keys.clone())).collect();
    assert_eq!(who, [(Who::Shortcut, "Keyboard".into()), (Who::Other, String::new()), (Who::Agent, String::new()), (Who::Mouse, String::new())]);
    let mut show = Show::new(r, [1200., 862.], 1.);
    let mut signs = vec![];
    for i in 0..4 {
        show.p.at = 1500. + i as f64 * 3000.;
        let out = egui::Context::default().run(egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1400., 910.))), ..Default::default() }, |c| show.p.edit_frame(c, None, 0.));
        if i == 0 { assert!(texts(&out).iter().any(|t| t == "Cursor position is estimated."), "{:?}", texts(&out)); }
        signs.push(out.shapes.iter().filter(|s| s.clip_rect.height() < 59. && s.clip_rect.top() > 400. && s.clip_rect.top() < 620.).map(|s| format!("{:?}", s.shape)).collect::<Vec<_>>());
    }
    for a in 0..4 { assert!(!signs[a].is_empty()); for b in 0..a { assert_ne!(signs[a], signs[b], "{a} and {b} look the same"); } }
}

/// Several takes, a resized window, picks, a jump back, then a cut and a speed, all on the recording in the TAKM.
#[test]
fn flow_combination() {
    let root = TempDir::new("flow"); let dir = root.join("w"); takes(&dir);
    let ctx = egui::Context::default();
    let app = TakViewerApp::build(&ctx, None, vec![dir.join("a.takm")], None, None);
    let mut run = Run { ctx: ctx.clone(), app, t: 10. };
    let draw = |run: &mut Run, w: f32, h: f32, n: usize| for _ in 0..n {
        run.t += 1. / 60.;
        let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(w, h))), focused: true, time: Some(run.t), ..Default::default() };
        let _ = run.ctx.run(raw, |c| run.app.frame(c));
        std::thread::sleep(Duration::from_millis(2));
    };
    draw(&mut run, 1600., 960., 5); run.settle(mods(0));
    run.app.open_side(&ctx, dir.join("b.takm")); run.settle(mods(0));
    run.app.activate(0);
    draw(&mut run, 1600., 960., 10);
    run.app.toggle_action_log(&ctx);
    draw(&mut run, 1600., 960., 5);
    let mut rng = Rng(77);
    let mut want: Vec<(usize, String, [f64; 2], [f64; 2])> = vec![];
    for i in 0..10 {
        let (w, h) = if i < 5 { (1600., 960.) } else { (1100., 700.) };
        let slot = i % 2;
        run.app.activate(slot);
        draw(&mut run, w, h, 4);
        let v = &run.app.views[slot];
        let d = v.data.clone().unwrap();
        let seen: Vec<_> = (0..d.markers.len()).filter_map(|k| {
            let p = v.cam.view(v.scene_rect).project(d.markers[k].position(d.display_frame(v.pb.frame))?)?.0;
            (v.scene_rect.contains(p) && !v.selected.contains(&k)).then_some((k, p))
        }).collect();
        if seen.is_empty() { continue; }
        let (k, p) = seen[rng.next(seen.len())];
        run.app.views[slot].select(k, false);
        run.app.remember_view_source(slot, "selection", ActionSource::user(By::Mouse, Some(Via::Scene)));
        draw(&mut run, w, h, 4);
        std::thread::sleep(Duration::from_millis(30));
        want.push((slot, d.markers[k].name.clone(), [p.x as f64, p.y as f64], [w as f64, h as f64]));
    }
    run.app.toggle_action_log(&ctx);
    let log = finish(&mut run); drop(run);
    let r = Recording::load(&log, None).unwrap();
    let picks: Vec<_> = r.studio.actions().iter().filter(|a| a.who == crate::model::action_studio::Who::Mouse && a.caption != "Record my actions").map(|a| (a.start, a.caption.clone(), a.target)).collect();
    let mut wrong = 0;
    println!("FLOW editor size {:?}, picks {} recorded {}", r.studio.size(), want.len(), picks.len());
    for (n, (slot, name, at, win)) in want.iter().enumerate() {
        let Some((t, cap, target)) = picks.get(n) else { wrong += 1; println!("FLOW pick {n} missing"); continue };
        let size = r.studio.size();
        let fit = [at[0] * size[0] / win[0], at[1] * size[1] / win[1]];
        let near = target.is_some_and(|p| (p[0] - fit[0]).abs() < 3. && (p[1] - fit[1]).abs() < 3.);
        let ok = if *slot == 0 { *cap == format!("Picked {name}") && near } else { cap == "Picked a marker" }; // names of another take stay out of this file
        wrong += usize::from(!ok);
        println!("FLOW pick {n} view {} t {t:.0} real {name} at {fit:.0?} shown {cap:?} at {target:.0?} {}", slot + 1, if ok { "ok" } else { "WRONG" });
    }
    // forward, back, forward: the same moment must be the same picture, also after a cut and a speed.
    let mut show = Show::new(r, [1600., 1062.], 1.);
    let times: Vec<_> = picks.iter().map(|p| p.0 as u64 + 5).collect();
    let mut first = vec![];
    for &t in &times { show.to(t); first.push(picture(&show.p.app, &show.ctx)); }
    let mid = (times[2] + times[3]) as f64 / 2.;
    assert!(show.p.studio.cut(mid)); assert!(show.p.studio.set_speed(0, 2.));
    let mut jumps = 0;
    for i in [7usize, 1, 4, 0, 9, 3, 2, 8] {
        if i >= times.len() { continue; }
        let t = times[i] as f64;
        let at = show.p.studio.recorded_at(show.p.studio.output_at(t));
        show.to(at as u64);
        if picture(&show.p.app, &show.ctx) != first[i] { jumps += 1; println!("FLOW moment {i} differs after a jump"); }
    }
    println!("FLOW combination: {wrong} wrong picks, {jumps} moments that differ after jumps");
    assert_eq!((wrong, jumps), (0, 0));
}
